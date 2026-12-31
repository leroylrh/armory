//! YunX 下载工作区原生桥：解析下载、分享会话、收藏、账号平台与网盘文件管理。

use super::{arg_bool, arg_i64, arg_s, entry_from_json, entry_to_json, Service};
use armory_core::{drive, video, weblogin, yunx};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn compose_cookie(raw: &str, required: &[&str], any_of: &[&str], keep: &[&str]) -> Option<String> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, String> = HashMap::new();
    for part in raw.split(';') {
        let part = part.trim();
        let Some((k, v)) = part.split_once('=') else { continue };
        let name = k.trim();
        let val = v.trim();
        if name.is_empty() || val.is_empty() {
            continue;
        }
        if !keep.is_empty() && !keep.contains(&name) {
            continue;
        }
        if !map.contains_key(name) {
            order.push(name.to_string());
        }
        map.insert(name.to_string(), val.to_string());
    }
    let has = |k: &str| map.get(k).map(|v| !v.is_empty()).unwrap_or(false);
    let required_ok = !required.is_empty() && required.iter().all(|k| has(k));
    let any_ok = !any_of.is_empty() && any_of.iter().any(|k| has(k));
    if !required_ok && !any_ok {
        return None;
    }
    let joined = order
        .iter()
        .filter_map(|k| map.get(k).map(|v| format!("{}={}", k, v)))
        .collect::<Vec<_>>()
        .join("; ");
    if joined.is_empty() { None } else { Some(joined) }
}

fn plat_key_of(pl: yunx::Platform) -> String {
    let k = drive::key_of(pl);
    if k.is_empty() {
        // 非 drive 平台（如磁力 / 直链等）回退名称
        format!("{:?}", pl).to_ascii_lowercase()
    } else {
        k.to_string()
    }
}

fn fav_to_json(f: &yunx::FavItem) -> Value {
    json!({
        "url": f.url,
        "title": f.title,
        "platform": f.platform,
        "passcode": f.passcode,
        "time": f.time,
    })
}

fn info_to_json(i: &drive::AccountInfo) -> Value {
    json!({
        "valid": i.valid,
        "nickname": i.nickname,
        "account": i.account,
        "used": i.used,
        "total": i.total,
        "err": i.err,
    })
}

fn is_video_acct_key(key: &str) -> bool {
    matches!(key, video::COOKIE_BILIBILI | video::COOKIE_XHS | video::COOKIE_PIXIV)
}

fn account_json(key: &str, a: &yunx::PanAccount, is_primary: bool, info: Option<&Value>, invalid_hint: bool) -> Value {
    let is_vid = is_video_acct_key(key);
    let dn = a.display_name();
    let cached_nick = info
        .and_then(|i| i.get("nickname").and_then(|x| x.as_str()))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let cached_acc = info
        .and_then(|i| i.get("account").and_then(|x| x.as_str()))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let name = if !dn.is_empty() {
        if !is_vid && a.remark.trim().is_empty() && a.nickname.trim().is_empty() {
            drive::mask_account(&dn)
        } else {
            dn
        }
    } else if !cached_nick.is_empty() {
        cached_nick.clone()
    } else if !cached_acc.is_empty() {
        if is_vid { cached_acc.clone() } else { drive::mask_account(&cached_acc) }
    } else {
        "已登录账号".to_string()
    };
    let nick_out = if !a.nickname.trim().is_empty() {
        a.nickname.trim().to_string()
    } else {
        cached_nick
    };
    let acc = info
        .and_then(|i| i.get("account").and_then(|x| x.as_str()))
        .filter(|s| !s.is_empty())
        .unwrap_or(if a.account.trim().is_empty() { cached_acc.as_str() } else { a.account.as_str() })
        .to_string();
    let acct_txt = if acc.trim().is_empty() || (acc.starts_with("http://") || acc.starts_with("https://")) {
        String::new()
    } else if is_vid {
        if acc.trim() == name || name == "已登录账号" { String::new() } else { format!("ID {}", acc.trim()) }
    } else {
        format!("· {}", drive::mask_account(&acc))
    };
    let invalid = info.and_then(|i| i.get("valid")).and_then(|v| v.as_bool()).map(|v| !v).unwrap_or(false);
    let _ = invalid_hint;
    json!({
        "id": a.id,
        "name": name,
        "nick_name": nick_out,
        "acct_text": acct_txt,
        "is_primary": is_primary,
        "via_label": a.via_label(),
        "login_time": if a.login_at > 0 { super::format_ts(a.login_at) } else { String::new() },
        "info": info,
        "invalid": invalid,
    })
}

fn build_accounts_json(svc: &Service) -> Value {
    let login = yunx::load_login();
    let pan_infos = svc.pan_infos.lock().map(|g| g.clone()).unwrap_or_default();
    let active_web_key = svc.web_login.lock().map(|g| if g.2 { g.0.clone() } else { String::new() }).unwrap_or_default();

    let build_section = |plats: Vec<yunx::AccountPlatform>, is_video: bool| -> (Vec<Value>, usize) {
        let mut cards = Vec::new();
        let mut logged_n = 0usize;
        for p in plats {
            let key = p.key;
            let logged = login.logged_in(key);
            if logged {
                logged_n += 1;
            }
            let pl = drive::platform_of_key(key);
            let can_drive = !is_video && pl.map(drive::is_drive_platform).unwrap_or(false);
            let web_supported = weblogin::spec_for(key).is_some();
            let pwd_supported = pl.map(drive::supports_password_login).unwrap_or(false) || key == "webdav";
            let accounts = login.accounts_of(key);
            let primary_id = login.primary_id(key);
            let side_by_side = accounts.len() > 1 && login.side_by_side(key);
            let desc = if is_video {
                "自动获取登录 Cookie"
            } else if pwd_supported && web_supported {
                "支持账号密码或网页登录"
            } else if web_supported {
                "登录后自动获取登录态"
            } else if key == "webdav" {
                "填写地址与账号密码"
            } else if pwd_supported {
                "使用官方账号密码登录"
            } else {
                "登录后自动获取登录态"
            };

            let mut a_items = Vec::new();
            for a in &accounts {
                let is_p = a.id == primary_id;
                let info = pan_infos.get(&a.id);
                a_items.push(account_json(key, a, is_p, info, false));
            }
            let primary_val = a_items.first().cloned().unwrap_or(Value::Null);
            cards.push(json!({
                "key": key,
                "label": p.label,
                "web": p.web,
                "hint": p.hint,
                "desc": desc,
                "embed": p.embed,
                "is_video": is_video,
                "logged": logged,
                "can_drive": can_drive,
                "supports_upload": !is_video && pl.map(drive::supports_upload).unwrap_or(false),
                "web_supported": web_supported,
                "pwd_supported": pwd_supported,
                "account_count": accounts.len(),
                "side_by_side": side_by_side,
                "web_active": active_web_key == key,
                "primary": primary_val,
                "accounts": a_items,
            }));
        }
        // 已有登录凭据的账号（包括已失效的）排在未登录平台前面，组内保持原有平台顺序
        cards.sort_by_key(|c| if c.get("logged").and_then(|v| v.as_bool()).unwrap_or(false) { 0 } else { 1 });
        (cards, logged_n)
    };

    let (pan_cards, pan_logged) = build_section(yunx::account_platforms().to_vec(), false);
    let (video_cards, video_logged) = build_section(yunx::video_account_platforms().to_vec(), true);
    let pan_total = pan_cards.len();
    let video_total = video_cards.len();
    json!({
        "pan": pan_cards,
        "video": video_cards,
        "pan_logged": pan_logged,
        "pan_total": pan_total,
        "video_logged": video_logged,
        "video_total": video_total,
        "web_active_key": active_web_key,
    })
}

fn parse_input(text: &str) -> Result<Value, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("请输入或粘贴分享链接、直链或视频链接".into());
    }
    if let Some(link) = video::detect_link(text) {
        let vkey = match format!("{:?}", link.platform).as_str() {
            "Bilibili" => "video_bilibili",
            "Douyin" => "video_douyin",
            "Kuaishou" => "video_kuaishou",
            "Weibo" => "video_weibo",
            "AcFun" => "video_acfun",
            "Xhs" => "video_xhs",
            "Pixiv" => "video_pixiv",
            _ => "",
        };
        let cookie = if vkey.is_empty() { String::new() } else { yunx::load_login().get(vkey) };
        let r = video::parse_with_cookie(&link, &cookie)?;
        let p_dbg = format!("{:?}", r.platform);
        let p_label = match p_dbg.as_str() {
            "Bilibili" => "哔哩哔哩",
            "Douyin" => "抖音",
            "Kuaishou" => "快手",
            "Weibo" => "微博",
            "AcFun" => "AcFun",
            "Xhs" => "小红书",
            "Pixiv" => "Pixiv",
            other => other,
        };
        let medias: Vec<Value> = r.medias.iter().map(|m| {
            let headers: Vec<Value> = m.headers.iter().map(|(k, v)| json!([k, v])).collect();
            json!({
                "url": m.url,
                "is_image": matches!(m.kind, video::MediaKind::Image),
                "kind_label": if matches!(m.kind, video::MediaKind::Image) { "图片" } else { "视频" },
                "file_name": m.file_name,
                "size": m.size,
                "size_text": if m.size > 0 { super::format_size(m.size as u64) } else { String::new() },
                "quality": m.quality,
                "headers": headers,
                "is_hls": m.is_hls,
            })
        }).collect();
        return Ok(json!({
            "type": "video",
            "platform_label": p_label,
            "title": r.title,
            "author": r.author,
            "cover": r.cover,
            "text": r.text,
            "url": r.url,
            "notice": r.notice,
            "medias": medias,
        }));
    }

    let p = yunx::detect(text);
    match p.platform {
        yunx::Platform::Direct | yunx::Platform::GitHub => {
            let raw = p.url.split(&['?', '#'][..]).next().unwrap_or(&p.url).rsplit('/').next().unwrap_or("download.bin");
            Ok(json!({
                "type": "direct",
                "platform_label": p.platform.label(),
                "url": p.url,
                "name": super::tasks_api::percent_decode(raw),
            }))
        }
        yunx::Platform::Magnet => Err("暂不支持磁力链接解析下载".into()),
        plat if drive::supports_share(plat) => {
            let (ctx, files) = drive::share_parse(plat, text)?;
            let arr: Vec<Value> = files.iter().map(entry_to_json).collect();
            Ok(json!({
                "type": "share",
                "platform": plat_key_of(plat),
                "platform_label": plat.label(),
                "url": p.url,
                "passcode": p.passcode,
                "files": arr,
            }))
        }
        _ => Err(format!("暂不支持{}链接解析", p.platform.label())),
    }
}

pub fn handle(svc: &Arc<Service>, action: &str, a: &Value) -> Option<Result<Value, String>> {
    // 前缀允许的能力分发
    let is_known = matches!(
        action,
        "yunx.parse"
            | "yunx.share_list"
            | "yunx.share_download"
            | "yunx.share_save"
            | "yunx.favs"
            | "yunx.fav_toggle"
            | "yunx.fav_remove"
            | "accounts.list"
            | "accounts.refresh"
            | "accounts.login_web"
            | "accounts.web_cancel"
            | "accounts.login_password"
            | "accounts.login_cookie"
            | "accounts.manage"
            | "drive.list"
            | "drive.download"
            | "drive.op"
            | "drive.move_dirs"
            | "drive.preview"
            | "drive.upload_pick_start"
            | "drive.upload_cancel"
            | "files.pick_open"
            | "files.pick_wait"
    );
    if !is_known {
        return None;
    }
    let svc = Arc::clone(svc);
    Some(match action {
        "yunx.parse" => {
            let ctx = &svc;
            parse_input_and_store(ctx, arg_s(a, "text"))
        }
        "yunx.share_list" => {
            let sid = arg_s(a, "session_id").to_string();
            let dir = arg_s(a, "dir_id").to_string();
            let mut cx = svc.share_sessions.lock().ok().and_then(|g| g.get(&sid).cloned());
            match cx.take() {
                Some(mut c) => {
                    let res = drive::share_list(&mut c, &dir);
                    if let Ok(mut g) = svc.share_sessions.lock() {
                        g.insert(sid, c);
                    }
                    res.map(|files| json!({"files": files.iter().map(entry_to_json).collect::<Vec<_>>() }))
                }
                None => Err("分享会话已失效，请重新解析分享链接".into()),
            }
        }
        "yunx.share_download" => {
            let sid = arg_s(a, "session_id");
            let cx = svc.share_sessions.lock().ok().and_then(|g| g.get(sid).cloned());
            match cx {
                Some(c) => {
                    let entries: Vec<drive::Entry> = a.get("entries").and_then(|v| v.as_array()).map(|arr| arr.iter().map(entry_from_json).collect()).unwrap_or_default();
                    if entries.is_empty() {
                        Err("请先选择要下载的文件".into())
                    } else {
                        let (n, skipped) = svc.tasks.add_share_entries(&c, &entries);
                        Ok(json!({"count": n, "skipped": skipped}))
                    }
                }
                None => Err("分享会话已失效，请重新解析分享链接".into()),
            }
        }
        "yunx.share_save" => {
            let sid = arg_s(a, "session_id");
            let cx = svc.share_sessions.lock().ok().and_then(|g| g.get(sid).cloned());
            match cx {
                Some(c) => {
                    let entries: Vec<drive::Entry> = a.get("entries").and_then(|v| v.as_array()).map(|arr| arr.iter().map(entry_from_json).collect()).unwrap_or_default();
                    drive::share_save(&c, &entries, "").map(|_| json!({"msg": "已转存到我的网盘（根目录）"}))
                }
                None => Err("分享会话已失效，请重新解析分享链接".into()),
            }
        }
        "yunx.favs" => {
            let favs: Vec<Value> = yunx::load_favs().iter().map(fav_to_json).collect();
            Ok(json!({"favs": favs}))
        }
        "yunx.fav_toggle" => {
            let input = arg_s(a, "text");
            let mut favs = yunx::load_favs();
            let Some(item) = yunx::make_fav(input, arg_s(a, "title")) else {
                return Some(Err("未识别到可收藏的链接".into()));
            };
            let existed = favs.iter().any(|f| f.url == item.url);
            if existed {
                favs.retain(|f| f.url != item.url);
            } else {
                favs.insert(0, item);
            }
            yunx::save_favs(&favs);
            Ok(json!({"faved": !existed, "favs": favs.iter().map(fav_to_json).collect::<Vec<_>>() }))
        }
        "yunx.fav_remove" => {
            let url = arg_s(a, "url");
            let mut favs = yunx::load_favs();
            favs.retain(|f| f.url != url);
            yunx::save_favs(&favs);
            Ok(json!({"favs": favs.iter().map(fav_to_json).collect::<Vec<_>>() }))
        }
        "accounts.list" => Ok(build_accounts_json(&svc)),
        "accounts.refresh" => {
            let filter_key = arg_s(a, "key").to_string();
            let login = yunx::load_login();
            let video_keys: Vec<&'static str> = yunx::video_account_platforms().into_iter().map(|p| p.key).collect();
            let mut targets: Vec<(String, String, Option<yunx::Platform>, String)> = Vec::new();
            for p in yunx::account_platforms().into_iter().chain(yunx::video_account_platforms()) {
                if !filter_key.is_empty() && filter_key != p.key {
                    continue;
                }
                let pl = drive::platform_of_key(p.key).filter(|x| drive::is_drive_platform(*x));
                if pl.is_none() && !video_keys.contains(&p.key) {
                    continue;
                }
                for acc in login.accounts_of(p.key) {
                    targets.push((p.key.to_string(), acc.id.clone(), pl, acc.cookie.clone()));
                }
            }
            let mut updated = 0usize;
            let mut meta_updates: Vec<(String, String, String, String)> = Vec::new();
            for (key, id, pl_opt, cred) in targets {
                if cred.trim().is_empty() {
                    continue;
                }
                let mut info = match pl_opt {
                    Some(pl) => drive::account_info(pl, &cred),
                    None => video::account_info(&key, &cred),
                };
                if let Some(pl) = pl_opt {
                    if info.valid == Some(true) && info.total.unwrap_or(0) == 0 && drive::supports_quota_info(pl) {
                        std::thread::sleep(Duration::from_millis(1200));
                        let again = drive::account_info(pl, &cred);
                        if again.used.is_some() || again.total.unwrap_or(0) > 0 {
                            info = drive::AccountInfo {
                                nickname: if again.nickname.is_empty() { info.nickname } else { again.nickname },
                                account: if again.account.is_empty() { info.account } else { again.account },
                                ..again
                            };
                        }
                    }
                }
                if !info.nickname.is_empty() || !info.account.is_empty() {
                    meta_updates.push((key, id.clone(), info.nickname.clone(), info.account.clone()));
                }
                if let Ok(mut g) = svc.pan_infos.lock() {
                    g.insert(id, info_to_json(&info));
                    if let Ok(txt) = serde_json::to_string(&*g) {
                        let _ = std::fs::write(armory_core::util::appdata_dir().join("pan_infos_cache.json"), txt);
                    }
                }
                updated += 1;
            }
            if !meta_updates.is_empty() {
                let mut l2 = yunx::load_login();
                for (k, id, nick, acc) in meta_updates {
                    l2.update_meta(&k, &id, &nick, &acc);
                }
                yunx::save_login(&l2);
            }
            Ok(json!({"updated": updated}))
        }
        "accounts.login_web" => {
            let key = arg_s(a, "key").to_string();
            let new_account = arg_bool(a, "new_account", false);
            accounts_login_web(&svc, &key, new_account)
        }
        "accounts.web_cancel" => {
            if let Ok(g) = svc.web_login.lock() {
                if g.2 {
                    g.3.store(true, Ordering::Relaxed);
                }
            }
            crate::web_login_close();
            Ok(json!({"cancelled": true}))
        }
        "accounts.login_password" => login_password_action(a),
        "accounts.login_cookie" => {
            let key = arg_s(a, "key").to_string();
            let cookie = arg_s(a, "cookie").replace(['\r', '\n'], " ").trim().to_string();
            let new_account = arg_bool(a, "new_account", false);
            if cookie.is_empty() {
                Err("请粘贴 Cookie 或凭证".into())
            } else {
                let mut login = yunx::load_login();
                let id = login.add_account(&key, &cookie, new_account, "cookie", "");
                if is_video_acct_key(&key) {
                    fetch_video_info_sync(&svc, &key, &id, &cookie, &mut login);
                }
                yunx::save_login(&login);
                Ok(json!({"msg": "已保存凭证"}))
            }
        }
        "accounts.manage" => {
            let key = arg_s(a, "key").to_string();
            let id = arg_s(a, "id").to_string();
            let op = arg_s(a, "op").to_string();
            let val = arg_s(a, "value").to_string();
            let mut login = yunx::load_login();
            match op.as_str() {
                "set_primary" => {
                    if login.set_primary(&key, &id) {
                        yunx::save_login(&login);
                    }
                }
                "rename" => {
                    if login.rename(&key, &id, &val) {
                        yunx::save_login(&login);
                    }
                }
                "remove" => {
                    if login.remove_account(&key, &id) {
                        yunx::save_login(&login);
                        if let Ok(mut g) = svc.pan_infos.lock() {
                            g.remove(&id);
                            if let Ok(txt) = serde_json::to_string(&*g) {
                                let _ = std::fs::write(armory_core::util::appdata_dir().join("pan_infos_cache.json"), txt);
                            }
                        }
                    }
                }
                "side_by_side" => {
                    login.set_side_by_side(&key, arg_bool(a, "on", true));
                    yunx::save_login(&login);
                }
                _ => return Some(Err(format!("未知账号操作：{}", op))),
            }
            Ok(build_accounts_json(&svc))
        }
        "drive.list" => {
            let pkey = arg_s(a, "platform").to_string();
            let pl = drive::platform_of_key(&pkey).ok_or_else(|| "未知网盘平台".to_string());
            yunx::load_login();
            match pl {
                Ok(pl) => {
                    let dir = arg_s(a, "dir_id").to_string();
                    drive::drive_list(pl, &dir).map(|files| json!({
                        "files": files.iter().map(entry_to_json).collect::<Vec<_>>(),
                        "platform": pkey,
                        "platform_label": pl.label(),
                        "supports_upload": drive::supports_upload(pl),
                        "supports_share": drive::supports_share(pl),
                    }))
                }
                Err(e) => Err(e),
            }
        }
        "drive.download" => {
            let pkey = arg_s(a, "platform").to_string();
            let pl = drive::platform_of_key(&pkey).ok_or_else(|| "未知网盘平台".to_string());
            match pl {
                Ok(pl) => {
                    let entries: Vec<drive::Entry> = a.get("entries").and_then(|v| v.as_array()).map(|arr| arr.iter().map(entry_from_json).collect()).unwrap_or_default();
                    if entries.is_empty() {
                        Err("请先选择要下载的文件".into())
                    } else {
                        let (added, errs, skipped) = svc.tasks.add_drive_entries(pl, &entries);
                        if added == 0 && errs > 0 && skipped == 0 {
                            Err("文件夹内没有可下载的文件或目录读取失败".into())
                        } else {
                            Ok(json!({"count": added, "skipped": skipped}))
                        }
                    }
                }
                Err(e) => Err(e),
            }
        }
        "drive.move_dirs" => {
            let pkey = arg_s(a, "platform").to_string();
            let dir = arg_s(a, "dir_id").to_string();
            match drive::platform_of_key(&pkey) {
                Some(pl) => drive::drive_list(pl, &dir).map(|files| {
                    let dirs: Vec<Value> = files.iter().filter(|f| f.is_dir).map(entry_to_json).collect();
                    json!({"dirs": dirs})
                }),
                None => Err("未知平台".into()),
            }
        }
        "drive.op" => drive_op(arg_s(a, "op"), a),
        "drive.preview" => {
            let pkey = arg_s(a, "platform").to_string();
            let pl = drive::platform_of_key(&pkey).ok_or_else(|| "未知网盘平台".to_string());
            match pl {
                Ok(pl) => {
                    let e = entry_from_json(a.get("entry").unwrap_or(&Value::Null));
                    let dir = armory_core::util::appdata_dir().join("preview_cache");
                    let path = dir.join(crate::ui::safe_file_name(&e.name));
                    drive::drive_preview_fetch(pl, &e, &path).and_then(|_| {
                        crate::open_preview_file(&path, &e.name)?;
                        Ok(json!({"opened": true}))
                    })
                }
                Err(e) => Err(e),
            }
        }
        "files.pick_open" => crate::pick_files_open().map(|_| json!({"opened": true})),
        "files.pick_wait" => {
            let grace = Instant::now();
            loop {
                let running = crate::pick_files_running();
                if !running {
                    if grace.elapsed() < Duration::from_millis(1500) {
                        std::thread::sleep(Duration::from_millis(150));
                        continue;
                    }
                    break;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
            crate::pick_files_take().map(|paths| json!({"paths": paths}))
        }
        "drive.upload_pick_start" => {
            let pkey = arg_s(a, "platform").to_string();
            let dir_id = arg_s(a, "dir_id").to_string();
            drive_upload_picked(&svc, &pkey, &dir_id)
        }
        "drive.upload_cancel" => {
            if let Ok(g) = svc.upload_cancel.lock() {
                g.store(true, Ordering::Relaxed);
            }
            Ok(json!({"cancelled": true}))
        }
        _ => Err(format!("未知 YunX 接口：{}", action)),
    })
}

fn login_password_action(a: &Value) -> Result<Value, String> {
    let svc_key = arg_s(a, "key").to_string();
    let user = arg_s(a, "user").trim().to_string();
    let pass = arg_s(a, "pass").to_string();
    let url = arg_s(a, "url").to_string();
    let name = arg_s(a, "name").to_string();
    let new_account = arg_bool(a, "new_account", false);
    let cred = if svc_key == "webdav" {
        drive::webdav_config_named(&url, &user, &pass, &name)?
    } else {
        let pl = drive::platform_of_key(&svc_key).ok_or_else(|| "未知平台".to_string())?;
        drive::login_password(pl, &user, &pass)?
    };
    let info_opt = if let Some(pl) = drive::platform_of_key(&svc_key) {
        let inf = drive::account_info(pl, &cred);
        if inf.valid == Some(false) {
            let e = if inf.err.trim().is_empty() { "登录失败，请检查地址、账号或密码".to_string() } else { format!("登录失败：{}", inf.err) };
            return Err(e);
        }
        Some(inf)
    } else {
        None
    };
    let mut login = yunx::load_login();
    let id = login.add_account(&svc_key, &cred, new_account, "password", &user);
    yunx::save_login(&login);
    if let Some(info) = info_opt {
        if !info.nickname.is_empty() || !info.account.is_empty() {
            login.update_meta(&svc_key, &id, &info.nickname, &info.account);
            yunx::save_login(&login);
        }
    }
    Ok(json!({"msg": "登录成功"}))
}

fn fetch_video_info_sync(svc: &Service, key: &str, id: &str, cookie: &str, login: &mut yunx::PanLogin) {
    if !is_video_acct_key(key) {
        return;
    }
    let info = video::account_info(key, cookie);
    if !info.nickname.is_empty() || !info.account.is_empty() {
        login.update_meta(key, id, &info.nickname, &info.account);
    }
    if let Ok(mut g) = svc.pan_infos.lock() {
        g.insert(id.to_string(), info_to_json(&info));
        if let Ok(txt) = serde_json::to_string(&*g) {
            let _ = std::fs::write(armory_core::util::appdata_dir().join("pan_infos_cache.json"), txt);
        }
    }
}

fn parse_input_and_store(svc: &Arc<Service>, text: &str) -> Result<Value, String> {
    // 先解析得到结果（分享类型在 parse_input 里不带 ctx，所以在这里直接处理分享以保存会话）
    let text = text.trim();
    if text.is_empty() {
        return Err("请输入或粘贴分享链接、直链或视频链接".into());
    }
    if let Some(link) = video::detect_link(text) {
        return parse_input(text);
    }
    let p = yunx::detect(text);
    if drive::supports_share(p.platform) {
        let (ctx, files) = drive::share_parse(p.platform, text)?;
        let sid = format!("sh{}", svc.session_seq.fetch_add(1, Ordering::Relaxed));
        let arr: Vec<Value> = files.iter().map(entry_to_json).collect();
        if let Ok(mut g) = svc.share_sessions.lock() {
            g.insert(sid.clone(), ctx);
        }
        return Ok(json!({
            "type": "share",
            "session_id": sid,
            "platform": plat_key_of(p.platform),
            "platform_label": p.platform.label(),
            "url": p.url,
            "passcode": p.passcode,
            "files": arr,
        }));
    }
    parse_input(text)
}

fn accounts_login_web(svc: &Arc<Service>, key: &str, new_account: bool) -> Result<Value, String> {
    let Some(spec) = weblogin::spec_for(key) else {
        return Err("该平台暂不支持网页登录".into());
    };
    let label = spec.label.to_string();
    let cancel_flag = {
        let mut st = svc.web_login.lock().map_err(|_| "登录状态锁异常".to_string())?;
        if st.2 {
            return Err("当前已有登录窗口，请先完成或取消".into());
        }
        let flag = Arc::new(AtomicBool::new(false));
        *st = (key.to_string(), label.clone(), true, Arc::clone(&flag));
        flag
    };
    let reset_state = || {
        if let Ok(mut st) = svc.web_login.lock() {
            st.2 = false;
            st.0.clear();
        }
    };
    let spec_url = spec.url;
    if let Err(e) = crate::web_login_open(key, spec_url) {
        reset_state();
        return Err(e);
    }

    let started = Instant::now();
    let mut result: Result<Value, String> = Err("已取消登录".into());
    loop {
        std::thread::sleep(Duration::from_millis(350));
        if flag_cancelled(&cancel_flag) {
            crate::web_login_close();
            result = Err("已取消登录".into());
            break;
        }
        if started.elapsed() > Duration::from_secs(600) {
            crate::web_login_close();
            result = Err("登录超时，已关闭窗口".into());
            break;
        }
        let running = crate::web_login_running();
        if !running {
            if started.elapsed() < Duration::from_millis(1500) {
                continue;
            }
            result = Err(format!("已取消 {} 网页登录", label));
            break;
        }
        let cred = match &spec.probe {
            weblogin::Probe::Cookies { domains, required, any_of, keep } => {
                let mut urls: Vec<String> = vec![spec_url.to_string()];
                for d in domains.iter() {
                    urls.push(format!("https://{}/", d));
                }
                let raw = crate::web_login_cookies(&urls);
                compose_cookie(&raw, required, any_of, keep)
            }
            weblogin::Probe::Script { parse, .. } => {
                let raw = crate::web_login_script_raw();
                parse(&raw)
            }
        };
        if let Some(cred) = cred {
            let mut login = yunx::load_login();
            let id = login.add_account(key, &cred, new_account, "web", "");
            if is_video_acct_key(key) {
                fetch_video_info_sync(svc, key, &id, &cred, &mut login);
            }
            yunx::save_login(&login);
            crate::web_login_close();
            result = Ok(json!({
                "key": key,
                "label": label,
                "account_id": id,
                "msg": format!("已通过网页登录获取 {} 登录信息并保存", label),
            }));
            break;
        }
    }
    reset_state();
    result
}

fn flag_cancelled(f: &Arc<AtomicBool>) -> bool {
    f.load(Ordering::Relaxed)
}

fn drive_op(op: &str, a: &Value) -> Result<Value, String> {
    let pkey = arg_s(a, "platform").to_string();
    let pl = drive::platform_of_key(&pkey).ok_or_else(|| "未知网盘平台".to_string())?;
    yunx::load_login();
    match op {
        "mkdir" => {
            let parent = arg_s(a, "parent");
            let name = arg_s(a, "name");
            drive::drive_mkdir(pl, parent, name)?;
            Ok(json!({"msg": "已新建文件夹"}))
        }
        "rename" => {
            let e = entry_from_json(a.get("entry").unwrap_or(&Value::Null));
            let name = arg_s(a, "name");
            drive::drive_rename(pl, &e, name)?;
            Ok(json!({"msg": "已重命名"}))
        }
        "delete" => {
            let entries: Vec<drive::Entry> = a.get("entries").and_then(|v| v.as_array()).map(|arr| arr.iter().map(entry_from_json).collect()).unwrap_or_default();
            if entries.is_empty() {
                return Err("请先选择要删除的文件".into());
            }
            for e in &entries {
                drive::drive_delete(pl, e)?;
            }
            Ok(json!({"msg": format!("已删除 {} 项", entries.len())}))
        }
        "move" => {
            let entries: Vec<drive::Entry> = a.get("entries").and_then(|v| v.as_array()).map(|arr| arr.iter().map(entry_from_json).collect()).unwrap_or_default();
            let dest = arg_s(a, "dest");
            drive::drive_move(pl, &entries, dest)?;
            Ok(json!({"msg": "已移动"}))
        }
        "share" => {
            let entries: Vec<drive::Entry> = a.get("entries").and_then(|v| v.as_array()).map(|arr| arr.iter().map(entry_from_json).collect()).unwrap_or_default();
            let days = arg_i64(a, "period_days", 0).max(0) as u32;
            let out = drive::drive_share(pl, &entries, days)?;
            let text = if out.pwd.trim().is_empty() { out.url.clone() } else { format!("{} 提取码：{}", out.url, out.pwd) };
            Ok(json!({"url": out.url, "pwd": out.pwd, "period_days": out.period_days, "text": text}))
        }
        _ => Err(format!("未知网盘操作：{}", op)),
    }
}

fn drive_upload_picked(svc: &Arc<Service>, pkey: &str, dir_id: &str) -> Result<Value, String> {
    let pl = drive::platform_of_key(pkey).ok_or_else(|| "未知网盘平台".to_string())?;
    if !drive::supports_upload(pl) {
        return Err(format!("{}暂不支持上传", pl.label()));
    }
    // 等待系统文件选择器关闭
    let grace = Instant::now();
    loop {
        let running = crate::pick_files_running();
        if !running {
            if grace.elapsed() < Duration::from_millis(1500) {
                std::thread::sleep(Duration::from_millis(150));
                continue;
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let paths = crate::pick_files_take()?;
    if paths.is_empty() {
        if let Ok(mut u) = svc.upload.lock() {
            *u = json!({"running": false, "tasks": [], "note": ""});
        }
        return Ok(json!({"cancelled": true, "msg": "已取消选择文件"}));
    }

    let cancel = {
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut g) = svc.upload_cancel.lock() {
            *g = Arc::clone(&flag);
        }
        flag
    };

    let items_meta: Vec<Value> = paths.iter().map(|p| {
        let path = std::path::PathBuf::from(p);
        let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "文件".into());
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        json!({"name": name, "size": size, "sent": 0, "status": "等待上传", "fraction": 0.0})
    }).collect();
    if let Ok(mut u) = svc.upload.lock() {
        *u = json!({"running": true, "tasks": items_meta, "note": "准备上传…"});
    }

    let mut ok = 0usize;
    let mut fail = 0usize;
    let mut canceled_any = false;
    for (i, p) in paths.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            canceled_any = true;
            break;
        }
        let path = std::path::PathBuf::from(p);
        let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let total = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if let Ok(mut u) = svc.upload.lock() {
            if let Some(item) = u.get_mut("tasks").and_then(|t| t.get_mut(i)) {
                item["status"] = Value::String("上传中".into());
            }
        }
        let mut last_emit = Instant::now() - Duration::from_millis(200);
        let svc_c = Arc::clone(svc);
        let cancel_c = Arc::clone(&cancel);
        let res = drive::drive_upload(
            pl,
            dir_id,
            &path,
            &name,
            &mut |sent| {
                if last_emit.elapsed() >= Duration::from_millis(120) || (total > 0 && sent >= total) {
                    last_emit = Instant::now();
                    if let Ok(mut u) = svc_c.upload.lock() {
                        if let Some(item) = u.get_mut("tasks").and_then(|t| t.get_mut(i)) {
                            item["sent"] = json!(sent);
                            item["fraction"] = json!(if total > 0 { (sent as f64 / total as f64).min(1.0) } else { 0.0 });
                            item["status"] = Value::String(format!("{} / {}", super::format_size(sent), super::format_size(total)));
                        }
                    }
                }
            },
            &|| cancel_c.load(Ordering::Relaxed),
        );
        if let Ok(mut u) = svc.upload.lock() {
            if let Some(item) = u.get_mut("tasks").and_then(|t| t.get_mut(i)) {
                item["status"] = Value::String(match &res {
                    Ok(()) => "已完成".to_string(),
                    Err(e) if e == drive::UPLOAD_CANCELED => "已取消".to_string(),
                    Err(e) => format!("失败：{}", e),
                });
                if res.is_ok() {
                    item["fraction"] = json!(1.0);
                }
            }
        }
        match &res {
            Ok(()) => ok += 1,
            Err(e) if e == drive::UPLOAD_CANCELED => {
                canceled_any = true;
            }
            Err(_) => fail += 1,
        }
    }
    let note = format!("上传完成：成功 {} · 失败 {}{}", ok, fail, if canceled_any { " · 部分已取消" } else { "" });
    if let Ok(mut u) = svc.upload.lock() {
        (*u)["running"] = Value::Bool(false);
        (*u)["note"] = Value::String(note.clone());
    }
    Ok(json!({"ok": ok, "fail": fail, "cancelled": canceled_any, "msg": note}))
}
