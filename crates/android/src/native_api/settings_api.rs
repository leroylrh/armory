//! 设置 / 权限 / 同步备份 / 版本更新原生桥。

use super::{arg_s, Service};
use armory_core::{model::Settings, sync};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

static STARTUP_AUTO_SYNC_KICKED: AtomicBool = AtomicBool::new(false);
static AUTO_SYNC_GEN: AtomicU64 = AtomicU64::new(0);
static AUTO_SYNC_RUNNING: AtomicBool = AtomicBool::new(false);
static SYNC_MUTEX: OnceLock<Mutex<()>> = OnceLock::new();

fn sync_mutex() -> &'static Mutex<()> {
    SYNC_MUTEX.get_or_init(|| Mutex::new(()))
}

fn sync_cfg_signature(s: &Settings) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}",
        s.sync_kind, s.sync_folder, s.sync_webdav_url, s.sync_webdav_user, s.sync_webdav_pass, s.sync_password
    )
}

/// 自动同步调度：延迟 delay_secs 秒后在后台线程执行；期间再次调度会合并（防抖），同一时刻只跑一个同步任务
fn schedule_auto_sync(delay_secs: u64) {
    let gen = AUTO_SYNC_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(delay_secs));
        if AUTO_SYNC_GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        if AUTO_SYNC_RUNNING.swap(true, Ordering::SeqCst) {
            return;
        }
        let _guard = sync_mutex().lock();
        let s = crate::settings::load();
        let cfg = sync::SyncConfig::from_settings(&s);
        if s.sync_auto && cfg.is_configured() && !(cfg.kind == "folder" && !crate::has_all_files_permission()) {
            crate::settings::set_active(&s);
            match sync::sync_now(&cfg) {
                Ok(r) => crate::back_toast(&format!("自动同步完成：{}", r.summary())),
                Err(e) => crate::back_toast(&format!("自动同步失败：{}", e)),
            }
        }
        drop(_guard);
        AUTO_SYNC_RUNNING.store(false, Ordering::SeqCst);
    });
}

fn permissions_json() -> Value {
    json!({
        "install": crate::has_install_permission(),
        "notify_applicable": crate::notification_permission_applicable(),
        "notify": crate::has_notification_permission(),
        "all_files": crate::has_all_files_permission(),
        "battery": crate::is_ignoring_battery_optimizations(),
        "storage_path": crate::settings::load().download_dir,
    })
}

pub fn settings_payload() -> Value {
    let s = crate::settings::load();
    let cfg = sync::SyncConfig::from_settings(&s);
    let last_sync = sync::last_summary(&cfg);
    let eff_dir = armory_core::util::downloads_dir().to_string_lossy().to_string();
    let auto_dir = armory_core::util::default_downloads_dir().to_string_lossy().to_string();
    let _ = &s;
    json!({
        "settings": serde_json::to_value(&s).unwrap_or(Value::Null),
        "meta": {
            "version": crate::VERSION,
            "default_mirrors": armory_core::model::DEFAULT_MIRRORS,
            "releases_url": crate::selfupdate::releases_page_url(),
            "repo_url": crate::settings::REPO_URL,
            "effective_download_dir": eff_dir,
            "auto_download_dir": auto_dir,
            "permissions": permissions_json(),
            "last_sync": last_sync,
        }
    })
}

pub fn handle(svc: &Arc<Service>, action: &str, a: &Value) -> Option<Result<Value, String>> {
    let _ = svc;
    if !matches!(
        action,
        "settings.get"
            | "settings.save"
            | "settings.apply"
            | "settings.permissions"
            | "permissions.request"
            | "sync.now"
            | "sync.test"
            | "sync.export"
            | "sync.import"
            | "settings.check_update"
            | "settings.probe_mirrors"
    ) {
        return None;
    }
    Some(match action {
        "settings.probe_mirrors" => {
            let mut list: Vec<String> = Vec::new();
            if let Some(arr) = a.get("mirrors").and_then(|v| v.as_array()) {
                for x in arr {
                    if let Some(s) = x.as_str() {
                        let t = s.trim().to_string();
                        if !t.is_empty() && !list.contains(&t) {
                            list.push(t);
                        }
                    }
                }
            } else {
                list = crate::settings::load().active_mirrors();
            }
            // 每通道独立硬超时（总时长 9s 封顶），并发测速全部镜像 + 直连 github.com，保证约 10 秒内必出逐项结果
            use std::io::Read;
            let agent = std::sync::Arc::new(
                ureq::AgentBuilder::new()
                    .timeout_connect(std::time::Duration::from_secs(4))
                    .timeout(std::time::Duration::from_secs(9))
                    .user_agent("Armory/1.0 (Android)")
                    .build(),
            );
            let mut targets: Vec<(String, String)> = list
                .iter()
                .map(|m| {
                    let p = m.trim().trim_end_matches('/').to_string();
                    (p.clone(), format!("{}/{}", p, armory_core::download::TEST_URL))
                })
                .filter(|(p, _)| !p.is_empty())
                .collect();
            targets.push((
                "直连 github.com".to_string(),
                armory_core::download::TEST_URL.to_string(),
            ));
            let mut handles = Vec::new();
            for (label, url) in targets {
                let ag = agent.clone();
                handles.push(std::thread::spawn(move || {
                    let t0 = std::time::Instant::now();
                    let res = ag.get(&url).set("Range", "bytes=0-65535").call();
                    match res {
                        Ok(resp) => {
                            let mut buf = Vec::with_capacity(65536);
                            let n = resp.into_reader().take(65536).read_to_end(&mut buf).unwrap_or(0);
                            let secs = t0.elapsed().as_secs_f64().max(0.001);
                            if n == 0 {
                                (label, false, t0.elapsed().as_millis() as u64, 0.0f64, "空响应".to_string())
                            } else {
                                (label, true, t0.elapsed().as_millis() as u64, n as f64 / secs, String::new())
                            }
                        }
                        Err(ureq::Error::Status(code, _)) if code == 416 => {
                            (label, true, t0.elapsed().as_millis() as u64, 1024.0f64, String::new())
                        }
                        Err(ureq::Error::Status(code, _)) => {
                            (label, false, t0.elapsed().as_millis() as u64, 0.0f64, format!("HTTP {}", code))
                        }
                        Err(e) => {
                            let raw = e.to_string();
                            let low = raw.to_lowercase();
                            let short = if low.contains("timed out") || low.contains("timeout") {
                                "超时".to_string()
                            } else if low.contains("dns") || low.contains("resolve") {
                                "DNS 失败".to_string()
                            } else {
                                let tail = raw.rsplit_once(": ").map(|(_, t)| t).unwrap_or(&raw).trim();
                                tail.chars().take(18).collect::<String>()
                            };
                            (label, false, t0.elapsed().as_millis() as u64, 0.0f64, short)
                        }
                    }
                }));
            }
            let mut rows: Vec<(String, bool, u64, f64, String)> =
                handles.into_iter().filter_map(|h| h.join().ok()).collect();
            rows.sort_by(|a, b| match (a.1, b.1) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                (true, true) => b.3.partial_cmp(&a.3).unwrap_or(std::cmp::Ordering::Equal),
                _ => a.2.cmp(&b.2),
            });
            let items: Vec<Value> = rows
                .iter()
                .map(|r| {
                    json!({
                        "label": r.0,
                        "ok": r.1,
                        "ms": r.2,
                        "bps": r.3,
                        "speed_text": if r.1 { armory_core::util::fmt_speed(r.3) } else { String::new() },
                        "err": r.4,
                    })
                })
                .collect();
            Ok(json!({ "items": items, "timeout": false }))
        }
        "settings.get" => {
            // 原生 Java 壳没有跑旧 egui 帧循环，这里补启动一次自动同步：首次读取设置时安排 5 秒后执行
            if !STARTUP_AUTO_SYNC_KICKED.swap(true, Ordering::SeqCst) {
                let s = crate::settings::load();
                let cfg = sync::SyncConfig::from_settings(&s);
                if s.sync_auto && cfg.is_configured() {
                    schedule_auto_sync(5);
                }
            }
            Ok(settings_payload())
        }
        "settings.apply" => Ok(settings_payload()),
        "settings.save" => {
            let val = a.get("settings").cloned().ok_or_else(|| "缺少设置数据".to_string());
            match val {
                Ok(v) => match serde_json::from_value::<Settings>(v) {
                    Ok(mut s) => {
                        let old_sig = sync_cfg_signature(&crate::settings::load());
                        crate::settings::save_to_disk(&mut s);
                        if s.sync_auto && sync_cfg_signature(&s) != old_sig {
                            // 同步相关配置修改后防抖 8 秒自动同步一次
                            schedule_auto_sync(8);
                        }
                        Ok(settings_payload())
                    }
                    Err(e) => Err(format!("设置数据格式错误：{}", e)),
                },
                Err(e) => Err(e),
            }
        }
        "settings.permissions" => Ok(permissions_json()),
        "permissions.request" => {
            let kind = arg_s(a, "kind");
            match kind {
                "install" => { crate::request_install_permission(); Ok(json!({"ok": true})) }
                "notify" => { crate::request_notification_permission(); Ok(json!({"ok": true})) }
                "all_files" => { crate::request_all_files_permission(); Ok(json!({"ok": true})) }
                "battery" => { crate::request_ignore_battery_optimizations(); Ok(json!({"ok": true})) }
                _ => Err(format!("未知权限类型：{}", kind)),
            }
        }
        "sync.now" => {
            // 手动同步与排队的自动同步去重，并与执行中的同步串行互斥
            AUTO_SYNC_GEN.fetch_add(1, Ordering::SeqCst);
            let s = crate::settings::load();
            crate::settings::set_active(&s);
            let cfg = sync::SyncConfig::from_settings(&s);
            let _guard = sync_mutex().lock();
            sync::sync_now(&cfg).map(|r| json!({"msg": r.summary(), "last_sync": sync::last_summary(&cfg)}))
        }
        "sync.test" => {
            let s = crate::settings::load();
            let cfg = sync::SyncConfig::from_settings(&s);
            sync::test_target(&cfg).map(|msg| json!({"msg": if msg.trim().is_empty() { "连接测试成功".to_string() } else { msg }}))
        }
        "sync.export" => {
            let s = crate::settings::load();
            if s.sync_password.trim().is_empty() {
                Err("请先填写加密密码：导出文件会使用该密码加密保存".into())
            } else {
                let custom = arg_s(a, "folder").trim().to_string();
                let folder: PathBuf = if custom.is_empty() {
                    armory_core::util::appdata_dir().join("exports")
                } else {
                    PathBuf::from(custom)
                };
                sync::export_to_folder(&folder, &s.sync_password)
                    .map(|r| json!({"msg": format!("{}（目录：{}）", r.summary(), folder.display()), "folder": folder.to_string_lossy()}))
            }
        }
        "sync.import" => {
            let s = crate::settings::load();
            if s.sync_password.trim().is_empty() {
                Err("请先填写加密密码（需与导出时一致）".into())
            } else {
                let p = arg_s(a, "path");
                if p.trim().is_empty() {
                    Err("未选择备份文件".into())
                } else {
                    sync::import_file(Path::new(p), &s.sync_password).map(|r| json!({"msg": r.summary()}))
                }
            }
        }
        "settings.check_update" => {
            let s = crate::settings::load();
            match crate::selfupdate::check_latest(&s.gitee_token) {
                Ok(info) => {
                    let newer = crate::selfupdate::is_newer(&info.version, crate::VERSION);
                    let asset = crate::selfupdate::pick_asset(&info.assets);
                    let body = crate::selfupdate::release_notes_of(&info.body);
                    Ok(json!({
                        "version": info.version,
                        "tag": info.tag,
                        "name": info.name,
                        "current": crate::VERSION,
                        "is_newer": newer,
                        "body": if body.trim().is_empty() { crate::selfupdate::md_preview(&info.body) } else { body },
                        "html_url": info.html_url,
                        "asset_name": asset.map(|x| x.name.clone()).unwrap_or_default(),
                        "asset_url": asset.map(|x| x.url.clone()).unwrap_or_default(),
                        "asset_size": asset.map(|x| x.size).unwrap_or(0),
                    }))
                }
                Err(e) => Err(e),
            }
        }
        _ => Err(format!("未知设置接口：{}", action)),
    })
}
