//! 本机软件原生桥：已安装应用扫描合并、链接编辑与主页/GitHub 自动发现、本机应用 GitHub 更新提示。

use super::{arg_bool, arg_s, Service};
use armory_core::android_apps::{self, AndroidApp, LinkGuess, LookupOutcome};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};
use std::sync::Arc;
use std::time::Duration;

/// 串行化对 android_apps.json 的读改写（网络请求在锁外执行，仅写结果时短暂持有）
static FILE_LOCK: Mutex<()> = Mutex::new(());

fn file_guard() -> MutexGuard<'static, ()> {
    FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn entry_has_gh(e: &AndroidApp) -> bool {
    !e.github.trim().is_empty() && e.github.contains("github.com/") && !e.github.contains("/search")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn entry_json(svc: &Service, e: &AndroidApp, upd_cache: &HashMap<String, Value>) -> Value {
    let _ = svc;
    let home = e.homepage.trim();
    let has_home = !home.is_empty() && home != android_apps::default_homepage(&e.package, e.system);
    let gh = e.github.trim();
    let has_gh = entry_has_gh(e);
    let upd = upd_cache.get(&e.package).filter(|u| {
        if !e.installed {
            return false;
        }
        let cv = u.get("checked_ver").and_then(|x| x.as_str()).unwrap_or("");
        // 本机版本已变化（用户已升级到新版本）时，旧的更新提示自动失效
        cv.is_empty() || cv == e.version.trim()
    });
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
        "update_avail": upd.is_some(),
        "latest_version": upd.and_then(|v| v.get("latest")).and_then(|x| x.as_str()).unwrap_or(""),
        "release_url": upd.and_then(|v| v.get("url")).and_then(|x| x.as_str()).unwrap_or(""),
        // 直装安装包信息：GitHub Release 的 .apk 资产，或官网下载页里找到的 .apk 直链；找不到时为空，界面回退打开发布页
        "apk_url": upd.and_then(|v| v.get("apk_url")).and_then(|x| x.as_str()).unwrap_or(""),
        "apk_name": upd.and_then(|v| v.get("apk_name")).and_then(|x| x.as_str()).unwrap_or(""),
    })
}

fn upd_cache_file() -> std::path::PathBuf {
    armory_core::util::appdata_dir().join("local_app_updates.json")
}

fn load_upd_cache_map() -> HashMap<String, Value> {
    std::fs::read_to_string(upd_cache_file())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("items").cloned())
        .and_then(|it| serde_json::from_value::<HashMap<String, Value>>(it).ok())
        .unwrap_or_default()
}

static UPD_MAP: std::sync::OnceLock<Mutex<HashMap<String, Value>>> = std::sync::OnceLock::new();
static UPD_SAVE_LOCK: Mutex<()> = Mutex::new(());
static STARTUP_UPD_KICKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn upd_map() -> &'static Mutex<HashMap<String, Value>> {
    UPD_MAP.get_or_init(|| Mutex::new(load_upd_cache_map()))
}

fn last_auto_upd_ms() -> i64 {
    std::fs::read_to_string(upd_cache_file())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("last_auto_ms").and_then(|x| x.as_i64()))
        .unwrap_or(0)
}

fn save_upd_cache(stamp_auto: bool) {
    let Ok(_g) = UPD_SAVE_LOCK.lock() else { return };
    let items: HashMap<String, Value> = upd_map().lock().map(|m| m.clone()).unwrap_or_default();
    let last_ms = if stamp_auto { now_ms() } else { last_auto_upd_ms() };
    let p = upd_cache_file();
    let _ = std::fs::create_dir_all(armory_core::util::appdata_dir());
    let tmp = p.with_extension("json.tmp");
    if let Ok(s) = serde_json::to_string_pretty(&json!({"last_auto_ms": last_ms, "items": items})) {
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

/// 本机软件列表首次加载后：24 小时内未检查过时，延迟 6 秒在后台静默自动检查一次已关联应用的新版本
fn maybe_auto_check_updates(svc: &Arc<Service>) {
    use std::sync::atomic::Ordering;
    if STARTUP_UPD_KICKED.swap(true, Ordering::SeqCst) {
        return;
    }
    if now_ms() - last_auto_upd_ms() < 24 * 3600 * 1000 {
        return;
    }
    let svc_bg = svc.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(6));
        let _ = start_update_check(&svc_bg, false);
    });
}

pub fn build_list_json(svc: &Service) -> Value {
    let file = android_apps::load();
    let upd_cache = upd_map().lock().map(|m| m.clone()).unwrap_or_default();
    let mut update_n = 0usize;
    let entries: Vec<Value> = file.entries.iter().map(|e| {
        let v = entry_json(svc, e, &upd_cache);
        if v.get("update_avail").and_then(|x| x.as_bool()).unwrap_or(false) {
            update_n += 1;
        }
        v
    }).collect();
    let total = file.entries.len();
    let installed = file.entries.iter().filter(|e| e.installed).count();
    let user_n = file.entries.iter().filter(|e| !e.system).count();
    let sys_n = file.entries.iter().filter(|e| e.system).count();
    let has_home_n = file.entries.iter().filter(|e| {
        android_apps::has_real_homepage(e) && !e.homepage.to_ascii_lowercase().contains("github.com/")
    }).count();
    let has_gh_n = file.entries.iter().filter(|e| entry_has_gh(e)).count();
    let pending_discover = file.entries.iter().filter(|e| {
        e.installed && !e.manual_links
            && (!e.auto_checked || file.disc_rev < android_apps::DISC_REV)
            && (!android_apps::has_real_homepage(e) || (!e.system && !entry_has_gh(e)))
    }).count();
    let upd_st = svc.local_update.lock().map(|g| g.clone()).unwrap_or_else(|_| json!({}));
    json!({
        "entries": entries,
        "total": total,
        "installed": installed,
        "user_n": user_n,
        "sys_n": sys_n,
        "has_home_n": has_home_n,
        "has_gh_n": has_gh_n,
        "update_n": update_n,
        "pending_discover": pending_discover,
        "update_running": upd_st.get("running").and_then(|x| x.as_bool()).unwrap_or(false),
        "upd_checked": upd_st.get("checked").and_then(|x| x.as_u64()).unwrap_or(0),
        "upd_total": upd_st.get("total").and_then(|x| x.as_u64()).unwrap_or(0),
        "upd_manual": upd_st.get("manual").and_then(|x| x.as_bool()).unwrap_or(false),
        "upd_skipped": upd_st.get("skipped").and_then(|x| x.as_u64()).unwrap_or(0),
        "upd_summary": upd_st.get("msg").and_then(|x| x.as_str()).unwrap_or(""),
    })
}

pub fn handle(svc: &Arc<Service>, action: &str, a: &Value) -> Option<Result<Value, String>> {
    if !matches!(
        action,
        "local.list" | "local.scan" | "local.set_links" | "local.discover" | "local.rediscover" | "local.check_updates" | "local.update_status"
    ) {
        return None;
    }
    Some(match action {
        "local.rediscover" => {
            let pkg = arg_s(a, "package");
            rediscover_one(svc, &pkg)
        }
        "local.list" => {
            let v = build_list_json(svc);
            maybe_auto_check_updates(svc);
            Ok(v)
        }
        "local.scan" => {
            match crate::list_installed_apps() {
                Ok(disc) => {
                    let _g = file_guard();
                    let prev = android_apps::load();
                    let merged = android_apps::merge_scan(&disc, prev);
                    android_apps::save(&merged);
                    drop(_g);
                    Ok(build_list_json(svc))
                }
                Err(e) => Err(format!("读取已安装应用失败：{}", e)),
            }
        }
        "local.set_links" => {
            let pkg = arg_s(a, "package");
            let home = arg_s(a, "homepage");
            let gh = arg_s(a, "github");
            let _g = file_guard();
            if android_apps::set_links(pkg, home, gh) {
                drop(_g);
                Ok(json!({"msg": "已保存链接", "list": build_list_json(svc)}))
            } else {
                Err("未找到对应应用，请刷新列表后重试".into())
            }
        }
        "local.discover" => {
            let force = arg_bool(a, "force", false);
            start_discovery(svc, force)
        }
        "local.check_updates" => {
            let manual = arg_bool(a, "manual", true);
            start_update_check(svc, manual)
        }
        "local.update_status" => Ok(build_update_status_json(svc)),
        _ => Err("未知本机软件操作".to_string()),
    })
}

/// 轻量更新检查状态查询（供页面静默轮询进度，不序列化全部应用列表）
fn build_update_status_json(svc: &Service) -> Value {
    let st = svc.local_update.lock().map(|g| g.clone()).unwrap_or_else(|_| json!({}));
    let running = st.get("running").and_then(|x| x.as_bool()).unwrap_or(false);
    if running {
        return json!({
            "running": true,
            "checked": st.get("checked").and_then(|x| x.as_u64()).unwrap_or(0),
            "total": st.get("total").and_then(|x| x.as_u64()).unwrap_or(0),
            "updates": st.get("updates").and_then(|x| x.as_u64()).unwrap_or(0),
            "manual": st.get("manual").and_then(|x| x.as_bool()).unwrap_or(false),
            "msg": ""
        });
    }
    // 完成后按本机当前版本精确过滤持久化缓存，并生成通知预览文案
    let file = android_apps::load();
    let map = upd_map().lock().map(|m| m.clone()).unwrap_or_default();
    let mut rows: Vec<(String, String, String)> = Vec::new();
    for e in file.entries.iter() {
        if !e.installed { continue; }
        if let Some(u) = map.get(&e.package) {
            let cv = u.get("checked_ver").and_then(|x| x.as_str()).unwrap_or("");
            if cv.is_empty() || cv == e.version.trim() {
                let latest = u.get("latest").and_then(|x| x.as_str()).unwrap_or("").to_string();
                if !latest.is_empty() {
                    rows.push((e.name.clone(), e.version.trim().to_string(), latest));
                }
            }
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let mut preview = Vec::new();
    for (name, lv, rv) in rows.iter().take(12) {
        preview.push(format!("{} {} → {}", name, lv, rv));
    }
    json!({
        "running": false,
        "checked": st.get("checked").and_then(|x| x.as_u64()).unwrap_or(0),
        "total": st.get("total").and_then(|x| x.as_u64()).unwrap_or(0),
        "updates": rows.len(),
        "manual": st.get("manual").and_then(|x| x.as_bool()).unwrap_or(false),
        "skipped": st.get("skipped").and_then(|x| x.as_u64()).unwrap_or(0),
        "msg": st.get("msg").and_then(|x| x.as_str()).unwrap_or(""),
        "preview": preview,
    })
}

fn set_progress(svc: &Arc<Service>, running: bool, done: usize, total: usize, found: usize) {
    if let Ok(mut d) = svc.discover.lock() {
        *d = json!({
            "running": running,
            "done": done,
            "total": total,
            "found": found,
            "note": "",
        });
    }
}

struct DiscTask {
    package: String,
    name: String,
    system: bool,
    need_home: bool,
    need_gh: bool,
}

fn apply_bing_home_to_file(svc: &Arc<Service>, package: &str, url: &str) -> bool {
    let _g = file_guard();
    let mut f = android_apps::load();
    let mut changed = false;
    for e in f.entries.iter_mut() {
        if e.package == package && e.installed && !e.manual_links && !android_apps::has_real_homepage(e) {
            let placeholder = android_apps::default_homepage(&e.package, e.system);
            let cur = e.homepage.trim().to_string();
            let writable = cur.is_empty() || cur == placeholder || (!e.auto_homepage.is_empty() && cur == e.auto_homepage);
            if writable || e.system {
                e.homepage = url.to_string();
                e.auto_homepage = url.to_string();
                changed = true;
            }
        }
    }
    if changed {
        android_apps::save(&f);
    }
    changed
}

/// 用 GitHub 结果校准自动挖来的网页主页（不覆盖用户手动链接）：
/// - 仓库明确声明了独立官网 → 若当前是自动挖来的其他主页则换成仓库声明的官网；
/// - 仓库未声明官网（homepage 与 GitHub 相同）→ 当前自动挖来的网页主页若未被项目 README 提及，则回退为 GitHub 仓库地址。
fn reconcile_auto_home_with_github(agent: &ureq::Agent, package: &str, guess: &LinkGuess) {
    let gh = guess.github.trim().to_string();
    if gh.is_empty() {
        return;
    }
    let gh_home = guess.homepage.trim().to_string();
    let github_fallback = gh_home.is_empty() || gh_home == gh || gh_home.contains("github.com/");
    let cur_auto_home = {
        let _g = file_guard();
        let f = android_apps::load();
        f.entries.iter().find(|e| e.package == package).and_then(|e| {
            if e.manual_links {
                return None;
            }
            let cur = e.homepage.trim();
            if cur.is_empty() || cur == gh || cur == gh_home || cur != e.auto_homepage.trim() {
                return None;
            }
            if android_apps::has_real_homepage(e) { Some(cur.to_string()) } else { None }
        })
    };
    let Some(cur_home) = cur_auto_home else { return };

    let target_home: Option<String> = if !github_fallback {
        Some(gh_home)
    } else if android_apps::homepage_corroborated_by_readme(agent, &gh, &cur_home) {
        None
    } else {
        Some(gh)
    };

    if let Some(next_home) = target_home {
        let _g = file_guard();
        let mut f = android_apps::load();
        let mut changed = false;
        for e in f.entries.iter_mut() {
            if e.package == package
                && !e.manual_links
                && e.homepage.trim() == cur_home
                && e.homepage.trim() == e.auto_homepage.trim()
            {
                e.homepage = next_home.clone();
                e.auto_homepage = next_home.clone();
                changed = true;
                break;
            }
        }
        if changed {
            android_apps::save(&f);
        }
    }
}

fn apply_github_guess_to_file(svc: &Arc<Service>, package: &str, guess: &LinkGuess) -> (bool, bool) {
    let _g = file_guard();
    let mut f = android_apps::load();
    let mut found_home = false;
    let mut found_gh = false;
    for e in f.entries.iter_mut() {
        if e.package == package {
            let had_home = android_apps::has_real_homepage(e);
            let had_gh = entry_has_gh(e);
            let _ = android_apps::apply_auto_guess(e, guess);
            found_home = !had_home && android_apps::has_real_homepage(e);
            found_gh = !had_gh && entry_has_gh(e);
            if guess != &LinkGuess::default() || found_home || found_gh {
                android_apps::save(&f);
            }
            break;
        }
    }
    (found_home, found_gh)
}

/// 手动重查前清掉不可信自动官网（云厂商产品页误配 + 短英文缩写标签旧宽松规则误挖的官网），不动手动官网
fn reset_untrusted_auto_home(package: &str) -> bool {
    let _g = file_guard();
    let mut f = android_apps::load();
    let mut changed = false;
    for e in f.entries.iter_mut() {
        let auto_short = android_apps::has_real_homepage(e)
            && !e.auto_homepage.is_empty()
            && e.homepage.trim() == e.auto_homepage.trim()
            && android_apps::is_short_ascii_label(&e.name);
        if e.package == package && !e.manual_links && (android_apps::is_untrusted_home_url(&e.homepage) || auto_short) {
            e.homepage = android_apps::default_homepage(&e.package, e.system);
            e.auto_homepage = String::new();
            changed = true;
            break;
        }
    }
    if changed {
        android_apps::save(&f);
    }
    changed
}

/// 后台自动补全缺失的主页 / GitHub（立即返回，后台分阶段执行：先网页挖主页，再保守挖 GitHub）
fn start_discovery(svc: &Arc<Service>, force: bool) -> Result<Value, String> {
    if let Ok(d) = svc.discover.lock() {
        if d.get("running").and_then(|v| v.as_bool()).unwrap_or(false) {
            return Err("主页 / GitHub 查找正在进行中，请稍候".into());
        }
    }

    let tasks: Vec<DiscTask> = {
        let _g = file_guard();
        let f = android_apps::load();
        f.entries.iter()
            .filter(|e| {
                e.installed && !e.manual_links
                    && (force || !e.auto_checked || f.disc_rev < android_apps::DISC_REV)
            })
            .map(|e| DiscTask {
                package: e.package.clone(),
                name: e.name.clone(),
                system: e.system,
                need_home: !android_apps::has_real_homepage(e)
                    || (force && !e.manual_links && (android_apps::is_untrusted_home_url(&e.homepage)
                        || (!e.auto_homepage.is_empty() && e.homepage.trim() == e.auto_homepage.trim() && android_apps::is_short_ascii_label(&e.name)))),
                need_gh: !e.system && !entry_has_gh(e),
            })
            .filter(|t| t.need_home || t.need_gh)
            .collect()
    };

    let total = tasks.len();
    if total == 0 && !force {
        {
            let _g = file_guard();
            let mut f = android_apps::load();
            f.disc_rev = android_apps::DISC_REV;
            android_apps::save(&f);
        }
        set_progress(svc, false, 0, 0, 0);
        return Ok(json!({"started": false, "done": 0, "found": 0}));
    }

    set_progress(svc, true, 0, total.max(1), 0);
    let svc_bg = svc.clone();
    std::thread::spawn(move || {
        run_discovery_worker(svc_bg, tasks, force);
    });

    Ok(json!({"started": true, "total": total}))
}

fn run_discovery_worker(svc: Arc<Service>, tasks: Vec<DiscTask>, reconcile_existing: bool) {
    if reconcile_existing {
        for t in tasks.iter() {
            reset_untrusted_auto_home(&t.package);
        }
    }
    let web_agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(12))
        .build();
    let gh_agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .build();
    let token = crate::settings::active().github_token.trim().to_string();
    let gh_interval = if token.is_empty() {
        Duration::from_millis(6300)
    } else {
        Duration::from_millis(2150)
    };

    let mut home_tried: HashSet<String> = HashSet::new();
    let mut gh_done: HashSet<String> = HashSet::new();
    let mut found_links = 0usize;
    let task_total = tasks.len();
    let mut web_req_index = 0usize;
    let mut consec_web_err = 0usize;
    let mut web_aborted = false;

    // 第一阶段：网页官网主页挖掘（Bing），对中英文商业 / 开源应用都有效，国内可直连
    for t in tasks.iter().filter(|t| t.need_home) {
        if web_aborted {
            break;
        }
        if web_req_index > 0 {
            std::thread::sleep(Duration::from_millis(1200));
        }
        web_req_index += 1;
        match android_apps::web_homepage_lookup(&web_agent, &t.package, &t.name) {
            Ok(opt) => {
                consec_web_err = 0;
                home_tried.insert(t.package.clone());
                if let Some(url) = opt {
                    if apply_bing_home_to_file(&svc, &t.package, &url) {
                        found_links += 1;
                    }
                }
            }
            Err(_) => {
                // 网络请求异常（不记为已查完），连续失败 4 次视为当前网络不可达网页搜索，及时止损
                consec_web_err += 1;
                if consec_web_err >= 4 {
                    web_aborted = true;
                } else {
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        }
        set_progress(&svc, true, web_req_index.min(task_total), task_total, found_links);
    }

    // 第二阶段：GitHub 仓库保守挖掘（按接口限流间隔串行；单条失败只跳过该条不中断整批）
    let mut gh_net_used = false;
    let mut consec_fail = 0usize;
    let mut gh_aborted = false;
    for t in tasks.iter().filter(|t| t.need_gh && !t.system) {
        if gh_aborted {
            break;
        }
        if !android_apps::lookup_uses_network(&t.package, &t.name) {
            gh_done.insert(t.package.clone());
            continue;
        }
        if gh_net_used {
            std::thread::sleep(gh_interval);
        }
        gh_net_used = true;

        let mut attempts = 0u8;
        loop {
            attempts += 1;
            match android_apps::github_lookup(&gh_agent, &t.package, &t.name, &token) {
                LookupOutcome::Found(g) => {
                    let (fh, fg) = apply_github_guess_to_file(&svc, &t.package, &g);
                    if fh {
                        found_links += 1;
                    }
                    if fg {
                        found_links += 1;
                    }
                    reconcile_auto_home_with_github(&gh_agent, &t.package, &g);
                    // 若 Bing 阶段因网络失败没查过主页且 GitHub 只给了仓库兜底主页，仍需保留未查完状态
                    gh_done.insert(t.package.clone());
                    consec_fail = 0;
                    break;
                }
                LookupOutcome::NotFound => {
                    gh_done.insert(t.package.clone());
                    consec_fail = 0;
                    break;
                }
                LookupOutcome::RateLimited { retry_after_secs } => {
                    if attempts >= 3 {
                        // 限流重试耗尽：本条不标已查完，稍后重新打开应用可续查
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(retry_after_secs.clamp(2, 65)));
                }
                LookupOutcome::Failed => {
                    if attempts == 1 {
                        std::thread::sleep(Duration::from_secs(4));
                        continue;
                    }
                    consec_fail += 1;
                    if consec_fail >= 3 {
                        // 连续 3 条网络不可达 GitHub：停止剩余 GitHub 查询，保留未查标记下次继续
                        gh_aborted = true;
                    }
                    break;
                }
            }
        }
        set_progress(&svc, true, task_total, task_total, found_links);
    }

    // 收尾：只有本项需要的查询都实际完成（非网络中断跳过）才标 auto_checked，未完成的下次自动接着查
    {
        let _g = file_guard();
        let mut f = android_apps::load();
        // 以任务集合精确更新
        let task_map: HashMap<&str, bool> = tasks.iter().map(|t| {
            let home_ok = !t.need_home || home_tried.contains(&t.package);
            let gh_ok = !t.need_gh || t.system || gh_done.contains(&t.package);
            (t.package.as_str(), home_ok && gh_ok)
        }).collect();
        for e in f.entries.iter_mut() {
            if let Some(fully) = task_map.get(e.package.as_str()) {
                if !e.manual_links && *fully {
                    e.auto_checked = true;
                }
            }
        }
        f.disc_rev = android_apps::DISC_REV;
        android_apps::save(&f);
    }
    // 手动重查额外收尾：已有 GitHub 但残留自动挖来的网页主页（如 hakimi.ai 同名误配），README 未提及则回退为 GitHub
    if reconcile_existing {
        let pkgs: Vec<String> = {
            let _g = file_guard();
            let f = android_apps::load();
            f.entries.iter().filter(|e| {
                e.installed && !e.manual_links && entry_has_gh(e) && android_apps::has_real_homepage(e)
            }).map(|e| e.package.clone()).collect()
        };
        for pkg in pkgs {
            prune_uncorroborated_auto_home_by_gh(&gh_agent, &pkg);
        }
    }
    set_progress(&svc, false, task_total, task_total, found_links);
}

/// 不重新搜 GitHub，直接用条目已有的 GitHub 仓库 README 校验现有自动主页是否被引用；未提及则回退为 GitHub 地址。
fn prune_uncorroborated_auto_home_by_gh(agent: &ureq::Agent, package: &str) -> bool {
    let candidate = {
        let _g = file_guard();
        let f = android_apps::load();
        f.entries.iter().find(|e| e.package == package).and_then(|e| {
            if e.manual_links || !entry_has_gh(e) || !android_apps::has_real_homepage(e) {
                return None;
            }
            let cur = e.homepage.trim();
            if cur.contains("github.com/") || cur != e.auto_homepage.trim() {
                return None;
            }
            Some((e.github.trim().to_string(), cur.to_string()))
        })
    };
    let Some((gh, home)) = candidate else { return false };
    if android_apps::homepage_corroborated_by_readme(agent, &gh, &home) {
        return false;
    }
    let _g = file_guard();
    let mut f = android_apps::load();
    let mut changed = false;
    for e in f.entries.iter_mut() {
        if e.package == package && !e.manual_links && e.homepage.trim() == home && e.homepage.trim() == e.auto_homepage.trim() {
            e.homepage = gh.clone();
            e.auto_homepage = gh.clone();
            changed = true;
            break;
        }
    }
    if changed {
        android_apps::save(&f);
    }
    changed
}

/// 从 GitHub 地址提取 owner/repo（与 Java 卡片 parseGithubRepoName 逻辑一致，兼容尾斜杠与子路径）
fn github_full_name(url: &str) -> String {
    let u = url.trim();
    let lower = u.to_ascii_lowercase();
    let Some(idx) = lower.find("github.com/") else { return String::new() };
    let mut rest = u[idx + "github.com/".len()..].to_string();
    for sep in ['?', '#'] {
        if let Some(p) = rest.find(sep) {
            rest.truncate(p);
        }
    }
    while rest.starts_with('/') {
        rest.remove(0);
    }
    let segs: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() < 2 {
        return String::new();
    }
    let owner_l = segs[0].to_ascii_lowercase();
    if matches!(owner_l.as_str(), "search" | "topics" | "orgs" | "features" | "about" | "marketplace" | "pricing" | "login") {
        return String::new();
    }
    let mut repo = segs[1].to_string();
    if repo.ends_with(".git") {
        repo.truncate(repo.len().saturating_sub(4));
    }
    if repo.is_empty() || repo.eq_ignore_ascii_case("releases") {
        return String::new();
    }
    format!("{}/{}", segs[0], repo)
}

fn github_repo_of_entry(e: &AndroidApp) -> String {
    let a = github_full_name(&e.github);
    if !a.is_empty() {
        return a;
    }
    if e.homepage.to_ascii_lowercase().contains("github.com/") {
        return github_full_name(&e.homepage);
    }
    String::new()
}

fn first_version_token(s: &str) -> Option<(String, Vec<u64>)> {
    let re = regex::Regex::new(r"\d+(?:\.\d+)*").ok()?;
    let m = re.find(s)?;
    let raw = m.as_str().to_string();
    let nums: Vec<u64> = raw.split('.').filter_map(|p| p.parse::<u64>().ok()).collect();
    if nums.is_empty() {
        None
    } else {
        Some((raw, nums))
    }
}

fn version_gt(remote: &[u64], local: &[u64]) -> bool {
    let n = remote.len().max(local.len());
    for i in 0..n {
        let r = remote.get(i).copied().unwrap_or(0);
        let l = local.get(i).copied().unwrap_or(0);
        if r != l {
            return r > l;
        }
    }
    false
}

fn is_date_like_mismatch(remote: &[u64], local: &[u64]) -> bool {
    // 避免把日期型 tag（2026.1）与语义化版本（3.9.5）硬比造成误报
    remote.first().copied().unwrap_or(0) >= 2000 && local.first().copied().unwrap_or(0) < 100
}

#[derive(Clone)]
struct UpdCand {
    pkg: String,
    local_ver: String,
    repo: String,
    home: String,
}

/// 后台检查已安装 Android 应用更新：有 GitHub 仓库优先查 Release；无仓库 / 无 Release / GitHub 查询失败时，
/// 从官网（主页）页面提取最新版本号比对。结果写入 local_updates，卡片与「可更新」筛选读取。
fn host_of_url(u: &str) -> String {
    let rest = u.split_once("://").map(|x| x.1).unwrap_or(u);
    let authority = rest.split('/').next().unwrap_or("").to_ascii_lowercase();
    let h = authority.split(':').next().unwrap_or("").to_string();
    h.strip_prefix("www.").unwrap_or(&h).to_string()
}

fn resolve_url(base: &str, href: &str) -> String {
    let h = href.trim().split('#').next().unwrap_or("").trim().to_string();
    if h.is_empty() || h.starts_with("javascript:") || h.starts_with("mailto:") {
        return String::new();
    }
    if h.starts_with("http://") || h.starts_with("https://") {
        return h;
    }
    let scheme = base.split_once("://").map(|x| x.0).unwrap_or("https");
    let rest = base.split_once("://").map(|x| x.1).unwrap_or(base);
    let authority = rest.split('/').next().unwrap_or("");
    if h.starts_with("//") {
        return format!("{}:{}", scheme, h);
    }
    if h.starts_with('/') {
        return format!("{}://{}{}", scheme, authority, h);
    }
    let (authority, path_part) = rest.split_once('/').unwrap_or((rest, ""));
    if authority.is_empty() {
        return String::new();
    }
    let base_dir = path_part.rfind('/').map(|i| &path_part[..i + 1]).unwrap_or("");
    if base_dir.is_empty() {
        format!("{}://{}/{}", scheme, authority, h)
    } else {
        format!("{}://{}{}{}", scheme, authority, base_dir, h)
    }
}

/// 从官网首页提取「下载」子页面链接（最多 2 个，同域名且非二进制直链）
fn find_download_page_urls(home: &str, html: &str) -> Vec<String> {
    let home_host = host_of_url(home);
    if home_host.is_empty() {
        return Vec::new();
    }
    let Ok(re) = regex::Regex::new(r#"(?is)<a\b[^>]*href\s*=\s*["']([^"']+)["'][^>]*>(.*?)</a>"#) else { return Vec::new() };
    let tag_re = regex::Regex::new(r"(?s)<[^>]+>").ok();
    let mut scored: Vec<(i32, String)> = Vec::new();
    for cap in re.captures_iter(html) {
        let href = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let hl = href.to_ascii_lowercase();
        if [".apk", ".zip", ".exe", ".dmg", ".msi", ".pkg", ".deb", ".rpm", ".ipa", ".tar.gz"].iter().any(|ext| hl.ends_with(ext)) {
            continue;
        }
        if hl.contains("/releases/download/") {
            continue;
        }
        let raw_txt = cap.get(2).map(|m| m.as_str()).unwrap_or("");
        let txt = tag_re.as_ref().map(|r| r.replace_all(raw_txt, " ").to_ascii_lowercase()).unwrap_or_else(|| raw_txt.to_ascii_lowercase());
        let mut score = 0;
        if txt.contains("下载") || txt.contains("download") {
            score += 10;
        }
        if hl.contains("download") || hl.contains("/down") {
            score += 8;
        }
        if txt.contains("安卓") || txt.contains("android") || hl.contains("android") {
            score += 4;
        }
        if score < 8 {
            continue;
        }
        let full = resolve_url(home, href);
        if full.is_empty() || host_of_url(&full) != home_host {
            continue;
        }
        if !scored.iter().any(|(_, u)| u == &full) {
            scored.push((score, full));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(2).map(|(_, u)| u).collect()
}

/// 本机应用批量更新检查的并发线程数（GitHub Release 与官网页面并发拉取）
const UPD_THREADS: usize = 8;

fn start_update_check(svc: &Arc<Service>, manual: bool) -> Result<Value, String> {
    {
        let st = svc.local_update.lock().map_err(|_| "更新检查状态锁异常")?;
        if st.get("running").and_then(|v| v.as_bool()).unwrap_or(false) {
            return Err("正在检查更新，请稍候".into());
        }
    }

    let (candidates, installed_total): (Vec<UpdCand>, usize) = {
        let f = android_apps::load();
        let inst_total = f.entries.iter().filter(|e| e.installed && !e.version.trim().is_empty()).count();
        let list = f.entries.iter()
            .filter(|e| e.installed && !e.version.trim().is_empty())
            .filter_map(|e| {
                let full = github_repo_of_entry(e);
                let home = e.homepage.trim().to_string();
                let def = android_apps::default_homepage(&e.package, e.system);
                let home_usable = !home.is_empty()
                    && home != def
                    && !home.to_ascii_lowercase().contains("github.com/")
                    && !android_apps::is_untrusted_home_url(&home);
                if full.is_empty() && !home_usable {
                    None
                } else {
                    Some(UpdCand {
                        pkg: e.package.clone(),
                        local_ver: e.version.clone(),
                        repo: full,
                        home: if home_usable { home } else { String::new() },
                    })
                }
            })
            .collect();
        (list, inst_total)
    };

    let cand_total = candidates.len();
    let skipped_n = installed_total.saturating_sub(cand_total);
    if let Ok(mut st) = svc.local_update.lock() {
        *st = json!({
            "running": true, "checked": 0, "total": cand_total, "updates": 0, "msg": "", "manual": manual, "skipped": skipped_n
        });
    }

    if cand_total == 0 {
        if manual {
            save_upd_cache(true);
        }
        if let Ok(mut st) = svc.local_update.lock() {
            *st = json!({
                "running": false, "checked": 0, "total": 0, "updates": 0, "manual": manual, "skipped": skipped_n,
                "msg": format!("暂无已关联官网或 GitHub 的已安装应用（共 {} 个已安装未关联链接）。点「重新扫描」补全链接或手动填写后，才能检查新版本", skipped_n)
            });
        }
        return Ok(json!({"started": false, "total": 0}));
    }

    let svc_bg = svc.clone();
    std::thread::spawn(move || {
        let total = candidates.len();
        let token = crate::settings::active().github_token.trim().to_string();
        let gh_agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(15))
            .build();
        let web_agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(8))
            .timeout_read(Duration::from_secs(12))
            .user_agent("Mozilla/5.0 (Linux; Android 13) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0 Mobile Safari/537.36")
            .redirects(5)
            .build();

        let cands = std::sync::Arc::new(candidates);
        let next_idx = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let done_n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let fail_n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let gh_upd_n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let home_upd_n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let first_err: std::sync::Arc<std::sync::Mutex<String>> = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let token = std::sync::Arc::new(token);

        let mut handles = Vec::new();
        for _ in 0..UPD_THREADS {
            let cands = cands.clone();
            let next_idx = next_idx.clone();
            let done_n = done_n.clone();
            let fail_n = fail_n.clone();
            let gh_upd_n = gh_upd_n.clone();
            let home_upd_n = home_upd_n.clone();
            let first_err = first_err.clone();
            let token = token.clone();
            let svc_w = svc_bg.clone();
            let gh_agent = gh_agent.clone();
            let web_agent = web_agent.clone();

            handles.push(std::thread::spawn(move || {
                use std::io::Read;
                use std::sync::atomic::Ordering;

                let ver_gt_local = |ver_str: &str, local: &str| -> bool {
                    match (first_version_token(ver_str), first_version_token(local)) {
                        (Some((_, rv)), Some((_, lv))) => !is_date_like_mismatch(&rv, &lv) && version_gt(&rv, &lv),
                        _ => false,
                    }
                };
                let fetch_html = |url: &str| -> Result<String, String> {
                    web_agent.get(url).call().map(|resp| {
                        let mut buf = Vec::with_capacity(65536);
                        let _ = resp.into_reader().take(800_000).read_to_end(&mut buf);
                        String::from_utf8_lossy(&buf).to_string()
                    }).map_err(|e| e.to_string())
                };

                loop {
                    let i = next_idx.fetch_add(1, Ordering::Relaxed);
                    if i >= cands.len() {
                        break;
                    }
                    let c = &cands[i];
                    let mut found: Option<Value> = None;
                    let mut gh_ok = false;
                    let mut last_err = String::new();

                    // 1) GitHub Release（优先级最高，版本号规整可靠）；有 .apk 资产时顺带记下直装链接
                    if !c.repo.is_empty() {
                        match armory_core::komi::latest_release(&gh_agent, &c.repo, &token) {
                            Ok(rel) => {
                                gh_ok = true;
                                let tag = rel.tag.trim().to_string();
                                if let Some((raw, _)) = first_version_token(&tag) {
                                    if ver_gt_local(&tag, &c.local_ver) {
                                        let url = if rel.html_url.trim().is_empty() {
                                            format!("https://github.com/{}/releases", c.repo)
                                        } else {
                                            rel.html_url.clone()
                                        };
                                        let mut item = json!({"latest": raw, "tag": tag, "url": url, "src": "github"});
                                        if let Some(a) = android_apps::pick_apk_asset(&rel.assets) {
                                            if let Some(obj) = item.as_object_mut() {
                                                obj.insert("apk_url".into(), json!(a.url));
                                                obj.insert("apk_name".into(), json!(a.name));
                                            }
                                        }
                                        found = Some(item);
                                    }
                                }
                            }
                            Err(e) => {
                                last_err = e;
                            }
                        }
                    }

                    // 2) 官网网页提取版本号：GitHub 未检出更新时也兜底；先看首页，再跟进首页里的「下载」子页面；
                    //    同时在首页与下载页里找 .apk 直链，作为「更新」按钮的直接下载安装包
                    if found.is_none() && !c.home.is_empty() {
                        match fetch_html(&c.home) {
                            Ok(html) => {
                                let mut ver_hit: Option<(String, String)> = None;
                                let mut apk_hit: Option<(String, String)> = android_apps::find_apk_link(&c.home, &html);
                                if let Some(ver) = armory_core::android_apps::official_latest_version(&html, &c.local_ver) {
                                    if ver_gt_local(&ver, &c.local_ver) {
                                        ver_hit = Some((ver, c.home.clone()));
                                    }
                                }
                                if ver_hit.is_none() || apk_hit.is_none() {
                                    for page_url in find_download_page_urls(&c.home, &html) {
                                        if let Ok(page_html) = fetch_html(&page_url) {
                                            if apk_hit.is_none() {
                                                apk_hit = android_apps::find_apk_link(&page_url, &page_html);
                                            }
                                            if ver_hit.is_none() {
                                                if let Some(ver) = armory_core::android_apps::official_latest_version(&page_html, &c.local_ver) {
                                                    if ver_gt_local(&ver, &c.local_ver) {
                                                        ver_hit = Some((ver, page_url.clone()));
                                                    }
                                                }
                                            }
                                            if ver_hit.is_some() && apk_hit.is_some() {
                                                break;
                                            }
                                        }
                                    }
                                }
                                if let Some((ver, page_url)) = ver_hit {
                                    let mut item = json!({"latest": ver, "tag": ver, "url": page_url, "src": "homepage"});
                                    if let Some((apk_url, apk_name)) = apk_hit {
                                        if let Some(obj) = item.as_object_mut() {
                                            obj.insert("apk_url".into(), json!(apk_url));
                                            obj.insert("apk_name".into(), json!(apk_name));
                                        }
                                    }
                                    found = Some(item);
                                }
                            }
                            Err(e) => {
                                last_err = format!("{}（官网 {}）", e.chars().take(50).collect::<String>(), c.home);
                            }
                        }
                    }

                    let src_is_gh = found.as_ref().and_then(|v| v.get("src")).and_then(|s| s.as_str()) == Some("github");
                    let src_is_home = found.as_ref().and_then(|v| v.get("src")).and_then(|s| s.as_str()) == Some("homepage");
                    let checked_ok = found.is_some() || gh_ok || last_err.is_empty();
                    // 写入持久化更新缓存：检出更新则更新该包记录；正常查到无更新则清除旧记录；网络失败保留旧缓存不误删
                    if let Ok(mut m) = upd_map().lock() {
                        if let Some(ref mut u) = found {
                            if let Some(obj) = u.as_object_mut() {
                                obj.insert("checked_ver".into(), json!(c.local_ver));
                            }
                            m.insert(c.pkg.clone(), u.clone());
                        } else if checked_ok {
                            m.remove(&c.pkg);
                        }
                    }
                    if let Some(ref u) = found {
                        if let Ok(mut m) = svc_w.local_updates.lock() {
                            m.insert(c.pkg.clone(), u.clone());
                        }
                        if src_is_gh {
                            gh_upd_n.fetch_add(1, Ordering::Relaxed);
                        } else if src_is_home {
                            home_upd_n.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    if !checked_ok {
                        fail_n.fetch_add(1, Ordering::Relaxed);
                        if let Ok(mut fe) = first_err.lock() {
                            if fe.is_empty() {
                                *fe = last_err;
                            }
                        }
                    }

                    let checked = done_n.fetch_add(1, Ordering::Relaxed) + 1;
                    let updates_now = upd_map().lock().map(|m| m.len()).unwrap_or(0);
                    if let Ok(mut st) = svc_w.local_update.lock() {
                        *st = json!({
                            "running": true, "checked": checked, "total": total,
                            "updates": updates_now, "msg": "", "manual": manual, "skipped": skipped_n
                        });
                    }
                }
            }));
        }
        for h in handles {
            let _ = h.join();
        }

        // 持久化到 local_app_updates.json（手动或自动检查都刷新最近检查时间，避免紧接着重复后台联网）
        save_upd_cache(true);

        let u = upd_map().lock().map(|m| {
            // 统计只计当前本机版本仍匹配的缓存记录（m 内已按 checked_ver 清理，此处直接用长度与卡片计数一致）
            m.len()
        }).unwrap_or(0);
        let fail_count = fail_n.load(std::sync::atomic::Ordering::Relaxed);
        let gh_cnt = gh_upd_n.load(std::sync::atomic::Ordering::Relaxed);
        let home_cnt = home_upd_n.load(std::sync::atomic::Ordering::Relaxed);
        let first_err = first_err.lock().map(|s| s.clone()).unwrap_or_default();
        let src_part = if gh_cnt > 0 && home_cnt > 0 {
            format!("（GitHub {} 个、官网 {} 个）", gh_cnt, home_cnt)
        } else if gh_cnt > 0 {
            String::new()
        } else if home_cnt > 0 {
            "（来自官网版本）".to_string()
        } else {
            String::new()
        };
        let mut tail = String::new();
        if fail_count > 0 {
            tail.push_str(&format!("，{} 个网络查询失败", fail_count));
        }
        if skipped_n > 0 {
            tail.push_str(&format!("；{} 个未关联官网/GitHub 未检查（可点重新扫描补全）", skipped_n));
        }
        let msg = if u > 0 {
            format!("发现 {} 个应用有新版本{}{}", u, src_part, if fail_count > 0 || skipped_n > 0 { tail.clone() } else { String::new() })
        } else if fail_count > 0 && fail_count >= total {
            format!("更新检查失败：{}{}", if first_err.is_empty() { "网络请求异常".into() } else { first_err }, if skipped_n > 0 { format!("；另有 {} 个应用未关联链接未检查", skipped_n) } else { String::new() })
        } else {
            format!("已检查 {} 个关联应用，暂未发现新版本{}", total - fail_count, tail)
        };
        if let Ok(mut st) = svc_bg.local_update.lock() {
            *st = json!({
                "running": false, "checked": total, "total": total, "updates": u,
                "ok_count": total - fail_count, "fail_count": fail_count, "skipped": skipped_n,
                "manual": manual, "msg": msg
            });
        }
    });

    Ok(json!({"started": true, "total": cand_total}))
}

/// 单应用「重新查找主页 / GitHub」：同步调用一次查询（在 Rust 异步工作线程执行），补主页与 GitHub 并返回最新列表。
fn rediscover_one(svc: &Arc<Service>, pkg: &str) -> Result<Value, String> {
    let pkg = pkg.trim().to_string();
    if pkg.is_empty() {
        return Err("缺少应用包名".into());
    }
    let target = {
        let _g = file_guard();
        let file = android_apps::load();
        file.entries.iter().find(|e| e.package == pkg).cloned()
    }.ok_or_else(|| "未找到对应应用，请刷新列表后重试".to_string())?;

    let gh_agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).build();
    let token = crate::settings::active().github_token.trim().to_string();
    let mut gh_err_note = "";

    let outcome = android_apps::github_lookup(&gh_agent, &target.package, &target.name, &token);
    let mut found_guess_for_reconcile: Option<LinkGuess> = None;
    let guess = match outcome {
        LookupOutcome::Found(g) => {
            found_guess_for_reconcile = Some(g.clone());
            g
        }
        LookupOutcome::NotFound => LinkGuess::default(),
        LookupOutcome::RateLimited { .. } => {
            gh_err_note = "GitHub 请求受限，稍后可再试";
            LinkGuess::default()
        }
        LookupOutcome::Failed => {
            gh_err_note = "无法访问 GitHub，已改用网页搜索找主页";
            LinkGuess::default()
        }
    };

    let mut web_home_found = false;
    let mut web_err = false;
    {
        reset_untrusted_auto_home(&pkg);
        let cur_home_missing = {
            let _g = file_guard();
            let f = android_apps::load();
            f.entries.iter().find(|e| e.package == pkg)
                .map(|e| !android_apps::has_real_homepage(e))
                .unwrap_or(false)
        };
        if cur_home_missing {
            let web_agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(12)).build();
            match android_apps::web_homepage_lookup(&web_agent, &target.package, &target.name) {
                Ok(Some(home)) => {
                    if apply_bing_home_to_file(svc, &pkg, &home) {
                        web_home_found = true;
                    }
                }
                Ok(None) => {}
                Err(_) => {
                    web_err = true;
                }
            }
        }
    }

    if let Some(g) = &found_guess_for_reconcile {
        reconcile_auto_home_with_github(&gh_agent, &pkg, g);
    }

    let updated: Option<AndroidApp> = {
        let _g = file_guard();
        let mut f = android_apps::load();
        let mut updated_opt = None;
        if let Some(e) = f.entries.iter_mut().find(|e| e.package == pkg) {
            let had_gh = entry_has_gh(e);
            let gh = guess.github.trim();
            if !had_gh && !gh.is_empty() && gh.contains("github.com/") {
                e.github = gh.to_string();
                e.auto_github = e.github.clone();
            }
            // 若 GitHub 仓库给了独立官网主页且当前仍无真实官网，补入
            let gh_home = guess.homepage.trim();
            if !android_apps::has_real_homepage(e)
                && !gh_home.is_empty()
                && !gh_home.contains("github.com/")
            {
                e.homepage = gh_home.to_string();
                e.auto_homepage = e.homepage.clone();
            }
            if !e.manual_links {
                e.auto_checked = true;
            }
            updated_opt = Some(e.clone());
        }
        if updated_opt.is_some() {
            android_apps::save(&f);
        }
        updated_opt
    };

    let updated = updated.ok_or_else(|| "未找到对应应用，请刷新列表后重试".to_string())?;
    let now_home = android_apps::has_real_homepage(&updated);
    let now_gh = entry_has_gh(&updated);
    let msg = if now_home && now_gh {
        if web_home_found {
            "已找到官网主页与 GitHub 链接".to_string()
        } else {
            "已找到主页与 GitHub 链接".to_string()
        }
    } else if now_home {
        if web_home_found {
            format!("已找到官网主页{}", if gh_err_note.is_empty() { "（未找到对应 GitHub）" } else { "" })
        } else {
            "已找到官网主页，暂未找到 GitHub".to_string()
        }
    } else if now_gh {
        format!("已找到 GitHub（未找到独立官网主页）{}", if web_err { "；网页搜索暂时不可用" } else { "" })
    } else if !gh_err_note.is_empty() {
        format!("暂未找到链接（{}）", gh_err_note)
    } else if web_err {
        "暂未找到官网主页（网页搜索网络异常），可稍后再试".to_string()
    } else {
        "已重新查找，暂未找到可用官网主页或 GitHub".to_string()
    };

    Ok(json!({
        "msg": msg,
        "entry": entry_json(svc, &updated, &upd_map().lock().map(|m| m.clone()).unwrap_or_default()),
        "list": build_list_json(svc),
    }))
}

