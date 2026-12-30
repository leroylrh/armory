//! 本机软件原生桥：已安装应用扫描合并、链接编辑与主页/GitHub 自动发现。

use super::{arg_bool, arg_s, Service};
use armory_core::android_apps::{self, AndroidApp};
use serde_json::{json, Value};
use std::sync::mpsc::TryRecvError;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn entry_json(e: &AndroidApp) -> Value {
    let home = e.homepage.trim();
    let has_home = !home.is_empty() && home != android_apps::default_homepage(&e.package, e.system);
    let gh = e.github.trim();
    let has_gh = !gh.is_empty() && gh.contains("github.com/") && !gh.contains("/search");
    json!({
        "package": e.package,
        "name": e.name,
        "version": e.version,
        "system": e.system,
        "installed": e.installed,
        "homepage": e.homepage,
        "github": e.github,
        "has_home": has_home,
        "has_gh": has_gh,
    })
}

pub fn build_list_json() -> Value {
    let file = android_apps::load();
    let entries: Vec<Value> = file.entries.iter().map(entry_json).collect();
    let total = file.entries.len();
    let installed = file.entries.iter().filter(|e| e.installed).count();
    let user_n = file.entries.iter().filter(|e| !e.system).count();
    let sys_n = file.entries.iter().filter(|e| e.system).count();
    let pending_discover = file.entries.iter().filter(|e| {
        e.installed && !e.system && !e.manual_links && !e.auto_checked
            && !(android_apps::has_real_homepage(e) && !e.github.trim().is_empty())
    }).count();
    json!({
        "entries": entries,
        "total": total,
        "installed": installed,
        "user_n": user_n,
        "sys_n": sys_n,
        "pending_discover": pending_discover,
    })
}

pub fn handle(svc: &Arc<Service>, action: &str, a: &Value) -> Option<Result<Value, String>> {
    if !matches!(action, "local.list" | "local.scan" | "local.set_links" | "local.discover" | "local.rediscover") {
        return None;
    }
    Some(match action {
        "local.rediscover" => {
            let pkg = arg_s(a, "package");
            rediscover_one(&pkg)
        }
        "local.list" => Ok(build_list_json()),
        "local.scan" => {
            match crate::list_installed_apps() {
                Ok(disc) => {
                    let prev = android_apps::load();
                    let merged = android_apps::merge_scan(&disc, prev);
                    android_apps::save(&merged);
                    let mut out = build_list_json();
                    out["scanned_now"] = Value::Bool(true);
                    Ok(out)
                }
                Err(e) => Err(format!("读取已安装应用失败：{}", e)),
            }
        }
        "local.set_links" => {
            let pkg = arg_s(a, "package");
            let home = arg_s(a, "homepage");
            let gh = arg_s(a, "github");
            if android_apps::set_links(pkg, home, gh) {
                Ok(json!({"msg": "已保存链接", "list": build_list_json()}))
            } else {
                Err("未找到对应应用，请刷新列表后重试".into())
            }
        }
        "local.discover" => {
            let force = arg_bool(a, "force", false);
            run_discovery(svc, force)
        }
        _ => Err("未知本机软件操作".to_string()),
    })
}

/// 单应用「重新查找主页 / GitHub」：同步调用一次查询（在 Rust 异步工作线程执行），只补缺/刷新链接并立即返回最新列表。
fn rediscover_one(pkg: &str) -> Result<Value, String> {
    let pkg = pkg.trim().to_string();
    if pkg.is_empty() {
        return Err("缺少应用包名".into());
    }
    let file = android_apps::load();
    let target = file
        .entries
        .iter()
        .find(|e| e.package == pkg)
        .cloned()
        .ok_or_else(|| "未找到对应应用，请刷新列表后重试".to_string())?;

    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .build();
    let token = crate::settings::active().github_token.trim().to_string();
    let outcome = android_apps::github_lookup(&agent, &target.package, &target.name, &token);
    let guess = match outcome {
        android_apps::LookupOutcome::Found(g) => g,
        android_apps::LookupOutcome::NotFound => armory_core::android_apps::LinkGuess::default(),
        android_apps::LookupOutcome::RateLimited { .. } => {
            return Err("GitHub 接口请求受限，请约 1 分钟后再试".into());
        }
        android_apps::LookupOutcome::Failed => {
            return Err("无法访问 GitHub，请检查网络后重试".into());
        }
    };

    let mut f = android_apps::load();
    let mut changed = false;
    if let Some(e) = f.entries.iter_mut().find(|e| e.package == pkg) {
        let gh = guess.github.trim().to_string();
        let gh_home = guess.homepage.trim().to_string();
        let github_fallback = !gh.is_empty() && (gh_home.is_empty() || gh_home == gh);
        let home_cand = if github_fallback { gh.clone() } else { gh_home };

        let had_home = android_apps::has_real_homepage(e);
        let had_gh = !e.github.trim().is_empty() && e.github.contains("github.com/") && !e.github.contains("/search");

        if !had_home && !home_cand.is_empty() {
            e.homepage = home_cand;
            e.auto_homepage = e.homepage.clone();
            changed = true;
        }
        if !had_gh && !gh.is_empty() && gh.contains("github.com/") {
            e.github = gh;
            e.auto_github = e.github.clone();
            changed = true;
        }
        if !e.manual_links {
            e.auto_checked = true;
        }
        let updated = e.clone();
        android_apps::save(&f);

        let now_home = android_apps::has_real_homepage(&updated);
        let now_gh = updated.github.contains("github.com/") && !updated.github.contains("/search");
        let msg = if (!had_home && now_home) && (!had_gh && now_gh) {
            "已找到并补充主页和 GitHub 链接".to_string()
        } else if !had_home && now_home {
            "已找到并补充主页链接".to_string()
        } else if !had_gh && now_gh {
            "已找到并补充 GitHub 链接".to_string()
        } else if now_home && now_gh {
            "主页与 GitHub 链接已齐全".to_string()
        } else {
            "已重新查找，暂未找到更多可用链接".to_string()
        };
        return Ok(json!({
            "msg": msg,
            "changed": changed,
            "entry": entry_json(&updated),
            "list": build_list_json(),
        }));
    }
    Err("未找到对应应用，请刷新列表后重试".into())
}

fn set_progress(svc: &Arc<Service>, running: bool, done: usize, total: usize, found: usize, note: &str) {
    if let Ok(mut d) = svc.discover.lock() {
        *d = json!({
            "running": running,
            "done": done,
            "total": total,
            "found": found,
            "note": note,
        });
    }
}

fn run_discovery(svc: &Arc<Service>, force: bool) -> Result<Value, String> {
    {
        let d = svc.discover.lock().map_err(|_| "发现进度锁异常")?;
        if d.get("running").and_then(|v| v.as_bool()).unwrap_or(false) {
            return Err("主页 / GitHub 自动发现正在进行中".into());
        }
    }
    set_progress(svc, true, 0, 0, 0, "正在整理待检查应用…");
    let file = android_apps::load();
    let mut complete = Vec::new();
    let mut tasks = Vec::new();
    for e in &file.entries {
        if !e.installed || e.system || e.manual_links || (e.auto_checked && !force) {
            continue;
        }
        if android_apps::has_real_homepage(e) && !e.github.trim().is_empty() {
            complete.push(e.package.clone());
        } else {
            tasks.push(crate::linkdiscover::Task { package: e.package.clone(), name: e.name.clone() });
        }
    }
    if !complete.is_empty() {
        let mut f = android_apps::load();
        let mut dirty = false;
        for e in f.entries.iter_mut() {
            if complete.contains(&e.package) && !e.auto_checked {
                e.auto_checked = true;
                dirty = true;
            }
        }
        if dirty {
            android_apps::save(&f);
        }
    }

    let total = tasks.len();
    if total == 0 {
        set_progress(svc, false, 0, 0, 0, "");
        return Ok(json!({"done": 0, "found": 0, "msg": "链接已是最新"}));
    }

    let token = crate::settings::active().github_token.trim().to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || crate::linkdiscover::run(tasks, token, tx, eframe::egui::Context::default()));

    set_progress(svc, true, 0, total, 0, "正在后台查找主页与 GitHub（串行限速防限流）…");
    let mut done = 0usize;
    let mut found = 0usize;
    let mut disconnected = false;
    let start = Instant::now();
    loop {
        match rx.try_recv() {
            Ok(crate::linkdiscover::Msg::Item { package, guess, checked }) => {
                done += 1;
                if !guess.is_empty() {
                    found += 1;
                }
                let mut f = android_apps::load();
                if let Some(e) = f.entries.iter_mut().find(|e| e.package == package) {
                    if android_apps::apply_auto_result(e, &guess, checked) {
                        android_apps::save(&f);
                    }
                }
                set_progress(svc, true, done, total, found, &format!("正在查找主页 / GitHub：{}/{}", done, total));
            }
            Ok(crate::linkdiscover::Msg::Failed(reason)) => {
                set_progress(svc, true, done, total, found, &reason);
            }
            Err(TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(TryRecvError::Disconnected) => {
                disconnected = true;
                break;
            }
        }
        // 无链接的应用较多时给用户充分时间；上限 20 分钟兜底退出防卡死
        if start.elapsed() > Duration::from_secs(1200) {
            break;
        }
    }
    if !disconnected {
        // 全部完成
    }
    let note = format!("链接自动发现完成：检查 {} 个 · 新找到 {} 个", done, found);
    set_progress(svc, false, done, total, found, "");
    Ok(json!({"done": done, "found": found, "msg": note}))
}
