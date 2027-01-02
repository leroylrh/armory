//! Komi Store 原生桥：复用 `armory-core::komi` 与 `komi.json` 收藏/翻译缓存。

use super::{arg_bool, arg_i64, arg_s, repo_from_json, repo_to_json, release_to_json, Service};
use armory_core::komi;
use serde_json::{json, Value};
use std::sync::Arc;

fn has_cjk(s: &str) -> bool {
    komi::mostly_cjk(s)
}

fn tr_prefix(kind: u8) -> &'static str {
    match kind {
        0 => "desc",
        1 => "readme",
        _ => "release",
    }
}

fn platform_by_label(s: &str) -> komi::FeedPlatform {
    komi::FeedPlatform::ALL
        .iter()
        .copied()
        .find(|p| p.label() == s)
        .unwrap_or(komi::FeedPlatform::All)
}

fn category_by_label(s: &str) -> komi::FeedCategory {
    komi::FeedCategory::ALL
        .iter()
        .copied()
        .find(|c| c.label() == s)
        .unwrap_or(komi::FeedCategory::All)
}

fn chart_by_label(s: &str) -> komi::RankChart {
    komi::RankChart::from_key(s)
        .or_else(|| komi::RankChart::ALL.iter().copied().find(|c| c.label() == s))
        .unwrap_or(komi::RankChart::Trending)
}

fn store_translation(kind: u8, key: &str, zh: &str) {
    let mut f = komi::load();
    match kind {
        0 => {
            f.translations.insert(key.to_string(), zh.to_string());
        }
        1 => {
            f.readme_translations.insert(key.to_string(), zh.to_string());
        }
        _ => {
            f.release_translations.insert(key.to_string(), zh.to_string());
        }
    }
    komi::save(&f);
}

fn translate_one(kind: u8, key: &str, text: &str, auto: bool) -> Result<Value, String> {
    let text = text.trim().to_string();
    let skip = |msg: &str| json!({"zh": "", "skipped": true, "key": key, "kind": kind, "message": msg});
    if text.is_empty() {
        return if auto {
            Ok(skip(""))
        } else {
            Err("没有可翻译的内容".into())
        };
    }
    if has_cjk(&text) {
        return if auto {
            Ok(skip(""))
        } else {
            Ok(skip("内容已包含中文，无需翻译"))
        };
    }
    let scope = if kind == 0 { "desc" } else { "md" };
    let cache = komi::load_tr_cache();
    if let Some(zh) = cache.get(&komi::tr_key(scope, &text)).cloned() {
        store_translation(kind, key, &zh);
        return Ok(json!({"zh": zh, "key": key, "kind": kind, "from_cache": true}));
    }
    let f = komi::load();
    if f.translate_paused_until > komi::unix_now() {
        let msg = "翻译服务今日额度已用完，约 24 小时后恢复；已缓存的译文仍可使用";
        return if auto { Ok(skip(msg)) } else { Err(msg.into()) };
    }

    let ag = komi::agent();
    let res = match kind {
        0 => komi::translate(&ag, &text),
        1 => komi::translate_readme(&ag, &text),
        _ => komi::translate_release(&ag, &text),
    };
    match res {
        Ok(zh) => {
            let mut cache = komi::load_tr_cache();
            cache.insert(komi::tr_key(scope, &text), zh.clone());
            komi::save_tr_cache(&cache);
            store_translation(kind, key, &zh);
            Ok(json!({"zh": zh, "key": key, "kind": kind}))
        }
        Err(e) => {
            let mut f = komi::load();
            if komi::is_quota_error(&e) {
                f.translate_paused_until = komi::unix_now() + 24 * 3600;
                komi::save(&f);
            } else if komi::is_rate_error(&e) {
                f.translate_paused_until = komi::unix_now() + 60;
                komi::save(&f);
            }
            Err(format!("翻译失败：{}", e))
        }
    }
}

pub fn handle(_svc: &Arc<Service>, action: &str, a: &Value) -> Option<Result<Value, String>> {
    if !action.starts_with("komi.") {
        return None;
    }
    Some(match action {
        "komi.filters" => {
            let plats: Vec<Value> = komi::FeedPlatform::ALL.iter().map(|p| Value::String(p.label().into())).collect();
            let cats: Vec<Value> = komi::FeedCategory::ALL.iter().map(|c| Value::String(c.label().into())).collect();
            let charts: Vec<Value> = komi::RankChart::ALL.iter().map(|c| json!({"label": c.label(), "rule": c.rule()})).collect();
            Ok(json!({
                "platforms": plats,
                "categories": cats,
                "charts": charts,
                "default_platform": komi::current_platform(),
            }))
        }
        "komi.feed" => {
            let ag = komi::agent();
            let token = crate::settings::active().github_token;
            let kind = komi::QueryKind::from_key(arg_s(a, "kind"));
            let skill_category = komi::SkillCategory::from_label(&arg_s(a, "skillCategory"));
            let platform = platform_by_label(arg_s(a, "platform"));
            let category = category_by_label(arg_s(a, "category"));
            let query = arg_s(a, "query").trim().to_string();
            let page = arg_i64(a, "page", 1).max(1) as usize;
            let res = if query.is_empty() {
                komi::feed_page_for(&ag, kind, platform, category, skill_category, &token, page)
            } else {
                komi::keyword_search_page_for(&ag, kind, skill_category, &query, platform, &token, page)
            };
            res.map(|(repos, more)| {
                json!({
                    "repos": repos.iter().map(repo_to_json).collect::<Vec<_>>(),
                    "has_more": more,
                    "page": page,
                })
            })
        }
        "komi.rank" => {
            let ag = komi::agent();
            let token = crate::settings::active().github_token;
            let kind = komi::QueryKind::from_key(arg_s(a, "kind"));
            let skill_category = komi::SkillCategory::from_label(&arg_s(a, "skillCategory"));
            let chart = chart_by_label(arg_s(a, "chart"));
            let platform = platform_by_label(arg_s(a, "platform"));
            let page = arg_i64(a, "page", 1).max(1) as usize;
            komi::rank_page_for(&ag, kind, chart, platform, skill_category, &token, page).map(|(repos, more)| {
                json!({
                    "repos": repos.iter().map(repo_to_json).collect::<Vec<_>>(),
                    "has_more": more,
                    "page": page,
                })
            })
        }
        "komi.user" => {
            let ag = komi::agent();
            let token = crate::settings::active().github_token.trim().to_string();
            if token.is_empty() {
                Err("需要 GitHub 令牌：请在「我的 · 星标 / 仓库」填写 GitHub 令牌".into())
            } else {
                let page = arg_i64(a, "page", 1).max(1) as usize;
                let res = if arg_s(a, "kind") == "repos" {
                    komi::user_repos(&ag, &token, page)
                } else {
                    komi::user_starred(&ag, &token, page)
                };
                res.map(|(repos, more)| {
                    json!({
                        "repos": repos.iter().map(repo_to_json).collect::<Vec<_>>(),
                        "has_more": more,
                        "page": page,
                    })
                })
            }
        }
        "komi.local_lists" => {
            let f = komi::load();
            let favs: Vec<Value> = f.favorites.iter().map(repo_to_json).collect();
            let inst: Vec<Value> = f.installed.iter().map(|i| {
                let oa = f.favorites.iter().find(|r| r.full_name.eq_ignore_ascii_case(&i.full_name)).map(|r| r.owner_avatar.clone()).unwrap_or_default();
                json!({
                    "full_name": i.full_name,
                    "name": i.name,
                    "version": i.version,
                    "asset": i.asset,
                    "path": i.path,
                    "time": i.time,
                    "owner_avatar": oa,
                })
            }).collect();
            let token_set = !crate::settings::active().github_token.trim().is_empty();
            Ok(json!({"favorites": favs, "installed": inst, "token_set": token_set}))
        }
        "komi.fav_toggle" => {
            let repo = repo_from_json(a.get("repo").unwrap_or(&Value::Null));
            if repo.full_name.is_empty() {
                Err("缺少仓库信息".into())
            } else {
                let mut f = komi::load();
                let existed = f.favorites.iter().any(|r| r.full_name.eq_ignore_ascii_case(&repo.full_name));
                if existed {
                    f.favorites.retain(|r| !r.full_name.eq_ignore_ascii_case(&repo.full_name));
                } else {
                    f.favorites.insert(0, repo);
                }
                komi::save(&f);
                let favs: Vec<Value> = f.favorites.iter().map(repo_to_json).collect();
                Ok(json!({"faved": !existed, "favorites": favs}))
            }
        }
        "komi.repo_info" => {
            let full = arg_s(a, "full_name").trim().to_string();
            if full.is_empty() {
                Err("缺少仓库名".into())
            } else {
                let token = crate::settings::active().github_token.trim().to_string();
                komi::repo_info(&komi::agent(), &full, &token).map(|r| repo_to_json(&r))
            }
        }
        "komi.detail" => {
            let full = arg_s(a, "full_name").trim().to_string();
            let force = arg_bool(a, "force", false);
            if full.is_empty() {
                Err("缺少仓库名".into())
            } else {
                let key = full.to_lowercase();
                let mut cache = detail_cache_load_all();
                if !force {
                    if let Some(ent) = cache.get(&key) {
                        if let Some(cached_data) = ent.get("data").cloned() {
                            let has_rel = cached_data.get("release").map(|r| !r.is_null()).unwrap_or(false);
                            let cached_md = cached_data.get("readme").and_then(|s| s.as_str()).unwrap_or("");
                            let md_zh_checked = cached_data.get("readme_checked_zh").and_then(|v| v.as_bool()).unwrap_or(false);
                            // 旧版缓存只查过根目录 README。算法升级后要求缓存带 readme_search_ver >= 2，
                            // 已是中文的缓存无需重拉；旧缓存里的英文 README 重拉一次，以便命中 i18n/README.zh-CN.md 等子目录中文版。
                            let zh_search_ver = cached_data.get("readme_search_ver").and_then(|v| v.as_u64()).unwrap_or(0);
                            let md_ok = komi::mostly_cjk(cached_md)
                                || (zh_search_ver >= 2 && md_zh_checked);
                            if has_rel && md_ok {
                                return Some(Ok(detail_cache_merge_local(cached_data, &full, true, false, String::new())));
                            }
                        }
                    }
                }
                let token = crate::settings::active().github_token.trim().to_string();
                let ag = komi::agent();
                // Release 与 README 并发拉取（对齐原版首次加载并存的区块独立结果）
                let (res, readme_res, starred) = std::thread::scope(|s| {
                    let h_rel = s.spawn(|| {
                        komi::releases(&ag, &full, &token, 1).and_then(|mut v| {
                            v.drain(..).next().ok_or_else(|| "该仓库还没有发布任何 Release".to_string())
                        })
                    });
                    let h_md = s.spawn(|| komi::fetch_readme(&ag, &full, &token));
                    let star = if token.is_empty() { false } else { komi::star_status(&ag, &full, &token).unwrap_or(false) };
                    let r = h_rel.join().unwrap_or_else(|_| Err("读取 Release 线程异常".to_string()));
                    let md = h_md.join().unwrap_or_else(|_| Err("读取 README 线程异常".to_string()));
                    (r, md, star)
                });
                let f = komi::load();
                let desc_zh = f.translations.get(&full).cloned().unwrap_or_default();
                let readme_zh = f.readme_translations.get(&full).cloned().unwrap_or_default();
                let installed_ver = f.installed.iter().find(|i| i.full_name.eq_ignore_ascii_case(&full)).map(|i| i.version.clone()).unwrap_or_default();
                let installed_apk = f.installed.iter().find(|i| i.full_name.eq_ignore_ascii_case(&full)).map(|i| i.path.clone()).unwrap_or_default();
                let readme_str = readme_res.unwrap_or_default();
                let rel_err_str = res.as_ref().err().cloned().unwrap_or_default();
                let cacheable = res.is_ok() || !readme_str.trim().is_empty();
                let mut built = match &res {
                    Ok(rel) => {
                        let release_zh = f.release_translations.get(&format!("{}@{}", full, rel.display_ver())).cloned().unwrap_or_default();
                        let rec_idx = komi::pick_android_asset(&rel.assets);
                        let mut assets = Vec::new();
                        for (idx, asst) in rel.assets.iter().enumerate() {
                            assets.push(json!({
                                "name": asst.name,
                                "url": asst.url,
                                "size": asst.size,
                                "recommended": Some(idx) == rec_idx,
                            }));
                        }
                        let mut release_val = release_to_json(&rel);
                        release_val["assets"] = Value::Array(assets);
                        let ver_key = format!("{}@{}", full, rel.display_ver());
                        json!({
                            "release": release_val,
                            "release_err": "",
                            "readme": readme_str,
                            "starred": starred,
                            "desc_zh": desc_zh,
                            "release_zh": release_zh,
                            "readme_zh": readme_zh,
                            "release_tr_key": ver_key,
                            "installed_version": installed_ver,
                            "installed_apk": installed_apk,
                            "readme_checked_zh": true,
                            "readme_search_ver": 2,
                            "plat": komi::current_platform(),
                        })
                    }
                    Err(_) => json!({
                        "release": Value::Null,
                        "release_err": rel_err_str,
                        "readme": readme_str,
                        "starred": starred,
                        "desc_zh": desc_zh,
                        "release_zh": "",
                        "readme_zh": readme_zh,
                        "release_tr_key": full,
                        "installed_version": installed_ver,
                            "installed_apk": installed_apk,
                        "readme_checked_zh": true,
                        "readme_search_ver": 2,
                        "plat": komi::current_platform(),
                    }),
                };

                if cacheable {
                    let mut to_cache = built.clone();
                    if let Some(rd) = to_cache.get("readme").and_then(|v| v.as_str()) {
                        if rd.chars().count() > 120_000 {
                            to_cache["readme"] = json!(rd.chars().take(120_000).collect::<String>());
                        }
                    }
                    cache.insert(key, json!({ "ts": komi::unix_now(), "data": to_cache }));
                    // 最多保留 60 个仓库详情缓存，超出按最旧时间淘汰
                    while cache.len() > 60 {
                        let oldest_key = cache.iter()
                            .min_by_key(|(_, v)| v.get("ts").and_then(|t| t.as_u64()).unwrap_or(0))
                            .map(|(k, _)| k.clone());
                        match oldest_key { Some(ok) => { cache.remove(&ok); } None => break }
                    }
                    detail_cache_save_all(&cache);
                    built["from_cache"] = json!(false);
                    Ok(built)
                } else if let Some(old) = cache.get(&key).and_then(|ent| ent.get("data").cloned()) {
                    // 手动刷新时网络失败：保留并显示原有缓存内容，不覆盖缓存
                    Ok(detail_cache_merge_local(old, &full, true, force, rel_err_str))
                } else {
                    built["from_cache"] = json!(false);
                    Ok(built)
                }
            }
        }
        "komi.desc_translations" => {
            let f = komi::load();
            let mut m = serde_json::Map::new();
            for (k, v) in &f.translations {
                if !v.trim().is_empty() {
                    m.insert(k.clone(), Value::String(v.clone()));
                }
            }
            Ok(Value::Object(m))
        }
        "komi.translate" => {
            let kind = arg_i64(a, "kind", 0).clamp(0, 2) as u8;
            let key = arg_s(a, "key").to_string();
            let text = arg_s(a, "text").to_string();
            let auto = arg_bool(a, "auto", false);
            translate_one(kind, &key, &text, auto)
        }
        "komi.star_toggle" => {
            let full = arg_s(a, "full_name").trim().to_string();
            let token = crate::settings::active().github_token.trim().to_string();
            if token.is_empty() {
                Err("需要 GitHub 令牌：请在「我的 · 星标 / 仓库」填写 GitHub 令牌".into())
            } else if full.is_empty() {
                Err("缺少仓库名".into())
            } else {
                let target = !arg_bool(a, "starred", false);
                let ag = komi::agent();
                komi::set_star(&ag, &full, &token, target).map(|_| json!({"starred": target}))
            }
        }
        "komi.reinstall" => {
            let full = arg_s(a, "full_name").trim().to_string();
            let name = arg_s(a, "name").trim().to_string();
            let token = crate::settings::active().github_token.trim().to_string();
            let ag = komi::agent();
            match komi::latest_release(&ag, &full, &token).ok() {
                Some(rel) => match komi::pick_android_asset(&rel.assets) {
                    Some(idx) => {
                        let asst = &rel.assets[idx];
                        let meta = Some((full.clone(), if name.is_empty() { full.clone() } else { name }, rel.display_ver()));
                        _svc.tasks.add_asset(&asst.name, &asst.url, meta).map(|id| json!({"id": id, "asset": asst.name}))
                    }
                    None => Err("该仓库最新 Release 没有 Android 安装包".into()),
                },
                None => Err("未找到该仓库的 Release 版本".into()),
            }
        }
        "komi.set_abis" => {
            let mut out = Vec::new();
            if let Some(arr) = a.get("abis").and_then(|v| v.as_array()) {
                for v in arr {
                    if let Some(s) = v.as_str() {
                        if !s.trim().is_empty() {
                            out.push(s.trim().to_string());
                        }
                    }
                }
            }
            komi::set_android_abis(out);
            Ok(json!({"ok": true}))
        }
        "komi.save_token" => {
            let mut s = crate::settings::load();
            s.github_token = arg_s(a, "token").trim().to_string();
            crate::settings::save_to_disk(&mut s);
            Ok(json!({"saved": true}))
        }
        _ => return None,
    })
}

fn detail_cache_path() -> std::path::PathBuf {
    armory_core::util::appdata_dir().join("komi_detail_cache.json")
}

fn detail_cache_load_all() -> serde_json::Map<String, Value> {
    std::fs::read_to_string(detail_cache_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn detail_cache_save_all(map: &serde_json::Map<String, Value>) {
    if let Ok(s) = serde_json::to_string(map) {
        let _ = std::fs::write(detail_cache_path(), s);
    }
}

/// 从本地详情缓存返回数据时，把本地已变更的安装版本、简介/正文/README 译文与缓存标记实时叠加进去。
fn detail_cache_merge_local(mut d: Value, full: &str, from_cache: bool, refresh_failed: bool, err: String) -> Value {
    let f = komi::load();
    if let Some(obj) = d.as_object_mut() {
        obj.insert("from_cache".into(), json!(from_cache));
        obj.insert("refresh_failed".into(), json!(refresh_failed));
        obj.insert("desc_zh".into(), json!(f.translations.get(full).cloned().unwrap_or_default()));
        obj.insert("readme_zh".into(), json!(f.readme_translations.get(full).cloned().unwrap_or_default()));
        let tag = obj.get("release").and_then(|r| r.get("tag")).and_then(|t| t.as_str()).unwrap_or("").to_string();
        let ver_key = if tag.is_empty() { full.to_string() } else { format!("{}@{}", full, tag) };
        obj.insert("release_tr_key".into(), json!(ver_key));
        let rel_zh = obj.get("release").and_then(|r| r.get("ver")).and_then(|t| t.as_str())
            .and_then(|v| f.release_translations.get(&format!("{}@{}", full, v)))
            .or_else(|| f.release_translations.get(&ver_key))
            .cloned().unwrap_or_default();
        obj.insert("release_zh".into(), json!(rel_zh));
        obj.insert("installed_version".into(), json!(f.installed.iter().find(|i| i.full_name.eq_ignore_ascii_case(full)).map(|i| i.version.clone()).unwrap_or_default()));
        obj.insert("installed_apk".into(), json!(f.installed.iter().find(|i| i.full_name.eq_ignore_ascii_case(full)).map(|i| i.path.clone()).unwrap_or_default()));
        if refresh_failed { obj.insert("release_err".into(), json!(err)); }
    }
    d
}
