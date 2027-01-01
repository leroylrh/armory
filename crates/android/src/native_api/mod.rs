//! 原生 Android View UI（Java Activity）与 `armory-core` 之间的 JNI 桥。
//!
//! 架构：普通 `MainActivity`（原生 View）通过 `System.loadLibrary("armory_android")` 加载本库，
//! 通过 `RustBridge.nativeInit / nativeCall / nativeAsync` 调用。网络与长耗时操作走 `nativeAsync`
//! 后台线程，Java 端定时 `call("tick")` 拉取完成的异步结果、下载进度、提示与分享文本。

mod komi_api;
mod local_api;
mod settings_api;
mod tasks_api;
mod yunx_api;

use armory_core::{drive, komi};
use jni::objects::{GlobalRef, JClass, JObject, JString};
use jni::sys::{jobject, jstring, JavaVM as RawJavaVM};
use jni::{JNIEnv, JavaVM};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub struct Service {
    pub tasks: tasks_api::TaskManager,
    pub finished: Mutex<HashMap<String, Value>>,
    pub op_seq: AtomicU64,
    pub notices: Mutex<Vec<String>>,
    pub share_sessions: Mutex<HashMap<String, drive::ShareCtx>>,
    pub session_seq: AtomicU64,
    pub pan_infos: Mutex<HashMap<String, Value>>,
    /// 网页登录会话：平台 key、展示名、是否仍在跟踪、取消标志
    pub web_login: Mutex<(String, String, bool, Arc<std::sync::atomic::AtomicBool>)>,
    pub upload: Mutex<Value>,
    pub upload_cancel: Mutex<Arc<std::sync::atomic::AtomicBool>>,
    pub discover: Mutex<Value>,
    pub auto_resume_done: std::sync::atomic::AtomicBool,
    /// 本机软件 GitHub 更新检查结果：包名 -> {latest, tag, url}
    pub local_updates: Mutex<HashMap<String, Value>>,
    pub local_update: Mutex<Value>,
}

static SERVICE: OnceLock<Arc<Service>> = OnceLock::new();
static GLOBAL_ACTIVITY: Mutex<Option<GlobalRef>> = Mutex::new(None);

impl Service {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            tasks: tasks_api::TaskManager::new(),
            finished: Mutex::new(HashMap::new()),
            op_seq: AtomicU64::new(1),
            notices: Mutex::new(Vec::new()),
            share_sessions: Mutex::new(HashMap::new()),
            session_seq: AtomicU64::new(1),
            pan_infos: Mutex::new(
                std::fs::read_to_string(armory_core::util::appdata_dir().join("pan_infos_cache.json"))
                    .ok()
                    .and_then(|s| serde_json::from_str::<HashMap<String, Value>>(&s).ok())
                    .unwrap_or_default(),
            ),
            web_login: Mutex::new((String::new(), String::new(), false, Arc::new(std::sync::atomic::AtomicBool::new(false)))),
            upload: Mutex::new(json!({"running": false, "tasks": [], "note": ""})),
            upload_cancel: Mutex::new(Arc::new(std::sync::atomic::AtomicBool::new(false))),
            discover: Mutex::new(json!({"running": false, "done": 0, "total": 0, "found": 0, "note": ""})),
            auto_resume_done: std::sync::atomic::AtomicBool::new(false),
            local_updates: Mutex::new(HashMap::new()),
            local_update: Mutex::new(json!({"running": false, "checked": 0, "updates": 0, "msg": ""})),
        })
    }

    pub fn push_notice(&self, msg: impl Into<String>) {
        let m = msg.into();
        if m.trim().is_empty() {
            return;
        }
        if let Ok(mut g) = self.notices.lock() {
            g.push(m);
            if g.len() > 12 {
                let drop_n = g.len() - 12;
                g.drain(0..drop_n);
            }
        }
    }

    pub fn put_finished(&self, id: &str, tag: &str, res: Result<Value, String>) {
        let val = match res {
            Ok(d) => json!({"tag": tag, "ok": true, "data": d, "error": ""}),
            Err(e) => json!({"tag": tag, "ok": false, "data": Value::Null, "error": e}),
        };
        if let Ok(mut g) = self.finished.lock() {
            if g.len() > 200 {
                // 防御性上限（正常每 300ms 被 Java tick 消费清空）
                g.clear();
            }
            g.insert(id.to_string(), val);
        }
    }

    pub fn start_async(self: &Arc<Self>, tag: String, action: String, args: Value) -> String {
        let seq = self.op_seq.fetch_add(1, Ordering::Relaxed);
        let id = format!("op{}", seq);
        let id_clone = id.clone();
        let svc = Arc::clone(self);
        std::thread::Builder::new()
            .name(format!("armory-{}", tag.chars().take(18).collect::<String>()))
            .spawn(move || {
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    dispatch_checked(&svc, &action, &args)
                }))
                .unwrap_or_else(|_| Err("操作中断：内部异常".to_string()));
                svc.put_finished(&id_clone, &tag, res);
            })
            .map_err(|e| format!("后台线程启动失败：{}", e))
            .ok();
        id
    }

    pub fn tick(&self, seen_rev: u64) -> Value {
        // 应用启动后首次 tick：若开启「自动恢复下载」，自动继续上次意外中断（非手动暂停）的下载任务
        if self.auto_resume_done
            .compare_exchange(false, true, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst)
            .is_ok()
        {
            let s = crate::settings::load();
            if s.auto_resume_download {
                let n = self.tasks.auto_resume_interrupted();
                if n > 0 {
                    self.push_notice(format!("已自动恢复 {} 个上次中断的下载任务", n));
                }
            }
        }
        let ops_map = self.finished.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default();
        let notices = self.notices.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default();
        let share_text = crate::take_shared_text()
            .or_else(|| crate::poll_shared_text())
            .unwrap_or_default();
        let (tasks_val, rev, running) = self.tasks.tick_snapshot(seen_rev);
        let mut out = json!({
            "ops": ops_map,
            "notices": notices,
            "share_text": share_text,
            "tasks_rev": rev,
            "running_tasks": running,
            "uploads": self.upload.lock().map(|g| g.clone()).unwrap_or_else(|_| json!({})),
            "discover": self.discover.lock().map(|g| g.clone()).unwrap_or_else(|_| json!({})),
            "local_update": self.local_update.lock().map(|g| g.clone()).unwrap_or_else(|_| json!({})),
        });
        if let Some(arr) = tasks_val {
            out["tasks"] = arr;
        }
        out
    }
}

pub fn service() -> Option<&'static Arc<Service>> {
    SERVICE.get()
}

pub fn arg_s<'a>(a: &'a Value, k: &str) -> &'a str {
    a.get(k).and_then(|v| v.as_str()).unwrap_or("")
}

pub fn arg_i64(a: &Value, k: &str, def: i64) -> i64 {
    a.get(k).and_then(|v| v.as_i64()).unwrap_or(def)
}

pub fn arg_u64(a: &Value, k: &str, def: u64) -> u64 {
    a.get(k).and_then(|v| v.as_u64()).unwrap_or(def)
}

pub fn arg_bool(a: &Value, k: &str, def: bool) -> bool {
    a.get(k).and_then(|v| v.as_bool()).unwrap_or(def)
}

pub fn repo_to_json(r: &komi::Repo) -> Value {
    json!({
        "id": r.id,
        "full_name": r.full_name,
        "name": r.name,
        "description": r.description,
        "html_url": r.html_url,
        "stars": r.stars,
        "language": r.language,
        "topics": r.topics,
        "topic_codes": r.topic_codes,
        "pushed_at": r.pushed_at,
        "owner_avatar": r.owner_avatar,
    })
}

pub fn repo_from_json(v: &Value) -> komi::Repo {
    komi::Repo {
        id: v.get("id").and_then(|x| x.as_u64()).unwrap_or(0),
        full_name: arg_s(v, "full_name").to_string(),
        name: arg_s(v, "name").to_string(),
        description: arg_s(v, "description").to_string(),
        html_url: arg_s(v, "html_url").to_string(),
        stars: v.get("stars").and_then(|x| x.as_u64()).unwrap_or(0),
        language: arg_s(v, "language").to_string(),
        topics: v.get("topics")
            .and_then(|x| x.as_array())
            .map(|arr| arr.iter().filter_map(|s| s.as_str().map(|x| x.to_string())).collect())
            .unwrap_or_default(),
        topic_codes: v.get("topic_codes")
            .and_then(|x| x.as_array())
            .map(|arr| arr.iter().filter_map(|s| s.as_str().map(|x| x.to_string())).collect())
            .unwrap_or_default(),
        pushed_at: arg_s(v, "pushed_at").to_string(),
        owner_avatar: arg_s(v, "owner_avatar").to_string(),
    }
}

pub fn release_to_json(r: &komi::Release) -> Value {
    let assets: Vec<Value> = r.assets.iter().map(|a| json!({
        "name": a.name,
        "url": a.url,
        "size": a.size,
    })).collect();
    json!({
        "tag": r.tag,
        "name": r.name,
        "ver": r.display_ver(),
        "published_at": r.published_at,
        "html_url": r.html_url,
        "body": r.body,
        "assets": assets,
    })
}

pub fn entry_to_json(e: &drive::Entry) -> Value {
    json!({
        "id": e.id,
        "parent": e.parent,
        "name": e.name,
        "size": e.size,
        "is_dir": e.is_dir,
        "previewable": !e.is_dir && drive::is_previewable(&e.name),
        "token": e.token,
        "mtime": e.mtime,
        "mtime_text": if e.mtime > 0 { format_ts(e.mtime) } else { String::new() },
    })
}

pub fn entry_from_json(v: &Value) -> drive::Entry {
    drive::Entry {
        id: arg_s(v, "id").to_string(),
        parent: arg_s(v, "parent").to_string(),
        name: arg_s(v, "name").to_string(),
        size: v.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
        is_dir: arg_bool(v, "is_dir", false),
        token: arg_s(v, "token").to_string(),
        mtime: v.get("mtime").and_then(|x| x.as_i64()).unwrap_or(0),
    }
}

pub fn format_ts(ms_or_s: i64) -> String {
    let secs = if ms_or_s > 10_000_000_000 { ms_or_s / 1000 } else { ms_or_s };
    if secs <= 0 {
        return String::new();
    }
    crate::ui::fmt_local_time(secs as u64)
}

pub fn format_size(n: u64) -> String {
    armory_core::util::fmt_bytes(n)
}

/// dispatch 后检查是否有本地同步数据被写入；有则安排防抖 8 秒自动同步。
/// sync.* / settings.* 接口自身已有调度逻辑（且应用远端数据也会写盘），跳过避免重复调度。
fn dispatch_checked(svc: &Arc<Service>, action: &str, a: &Value) -> Result<Value, String> {
    let r = dispatch(svc, action, a);
    if r.is_ok()
        && !action.starts_with("sync.")
        && !action.starts_with("settings.")
        && armory_core::sync::take_data_touched()
    {
        settings_api::poke_data_sync();
    }
    r
}

fn dispatch(svc: &Arc<Service>, action: &str, a: &Value) -> Result<Value, String> {
    if let Some(r) = tasks_api::handle(svc, action, a) {
        return r;
    }
    if let Some(r) = komi_api::handle(svc, action, a) {
        return r;
    }
    if let Some(r) = yunx_api::handle(svc, action, a) {
        return r;
    }
    if let Some(r) = local_api::handle(svc, action, a) {
        return r;
    }
    if let Some(r) = settings_api::handle(svc, action, a) {
        return r;
    }
    match action {
        "tick" => Ok(svc.tick(arg_u64(a, "tasks_rev", 0))),
        "share.push" => {
            let t = arg_s(a, "text").trim().to_string();
            if !t.is_empty() {
                crate::store_shared_text(Some(t));
            }
            Ok(Value::Null)
        }
        "clipboard.get" => Ok(Value::String(crate::clipboard_text())),
        "clipboard.detect" => {
            let raw = arg_s(a, "text");
            let t = raw.trim();
            if t.len() < 8 || t.len() > 1500 {
                return Ok(json!({"supported": false}));
            }
            if let Some(p) = armory_core::yunx::clipboard_candidate(t) {
                return Ok(json!({
                    "supported": true,
                    "kind": "链接分享",
                    "url": p.url,
                    "passcode": p.passcode,
                }));
            }
            if let Some(v) = armory_core::video::detect_link(t) {
                return Ok(json!({
                    "supported": true,
                    "kind": "视频解析",
                    "url": v.url,
                    "passcode": "",
                }));
            }
            Ok(json!({"supported": false}))
        }
        "sys.open_url" => {
            crate::open_url(arg_s(a, "url"))?;
            Ok(Value::Null)
        }
        "sys.copy" => {
            crate::copy_text(arg_s(a, "text"))?;
            Ok(Value::Null)
        }
        "sys.open_downloads_dir" => {
            crate::open_downloads_dir()?;
            Ok(Value::Null)
        }
        _ => Err(format!("未知接口：{}", action)),
    }
}

fn jstring_to_string(env: &mut JNIEnv<'_>, js: &JString<'_>) -> String {
    env.get_string(js).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn string_to_jstring(env: &JNIEnv<'_>, s: &str) -> jstring {
    match env.new_string(s) {
        Ok(js) => {
            let o: JObject<'_> = js.into();
            o.into_raw() as jstring
        }
        Err(_) => std::ptr::null_mut(),
    }
}

/// 在调用后清理可能残留的 JNI 未决异常，避免 Java 侧收到意外异常崩溃
fn clear_pending_exception(env: &mut JNIEnv<'_>) {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_luoronghui_armory_RustBridge_nativeInit(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    activity: JObject<'_>,
    files_dir: JString<'_>,
    ext_dir: JString<'_>,
    share_text: JString<'_>,
) -> jstring {
    clear_pending_exception(&mut env);
    let files = jstring_to_string(&mut env, &files_dir);
    let ext = jstring_to_string(&mut env, &ext_dir);
    if files.trim().is_empty() {
        return string_to_jstring(&env, "内部数据目录为空");
    }
    let files_path = PathBuf::from(&files);
    armory_core::util::set_appdata_dir(files_path.join("armory"));
    if !ext.trim().is_empty() {
        armory_core::util::set_default_downloads_dir(PathBuf::from(&ext).join("Download"));
    } else {
        armory_core::util::set_default_downloads_dir(files_path.join("Download"));
    }

    let vm_ptr: usize = match env.get_java_vm() {
        Ok(vm) => vm.get_java_vm_pointer() as usize,
        Err(e) => return string_to_jstring(&env, &format!("获取 JavaVM 失败：{}", e)),
    };
    if !activity.is_null() {
        match env.new_global_ref(&activity) {
            Ok(gref) => {
                let gptr = gref.as_raw() as usize;
                crate::share::set_jni_target(vm_ptr, gptr);
                if let Ok(mut slot) = GLOBAL_ACTIVITY.lock() {
                    *slot = Some(gref);
                }
            }
            Err(e) => return string_to_jstring(&env, &format!("保持 Activity 引用失败：{}", e)),
        }
    }
    clear_pending_exception(&mut env);

    // 初始化全局生效设置与任务恢复
    let st = crate::settings::load();
    crate::settings::set_active(&st);
    if SERVICE.get().is_none() {
        let svc = Service::new();
        let _ = SERVICE.set(svc);
    }
    let text = jstring_to_string(&mut env, &share_text).trim().to_string();
    if !text.is_empty() {
        crate::store_shared_text(Some(text));
    }
    string_to_jstring(&env, "")
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_luoronghui_armory_RustBridge_nativeCall(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    action: JString<'_>,
    args_json: JString<'_>,
) -> jstring {
    clear_pending_exception(&mut env);
    let action_s = jstring_to_string(&mut env, &action);
    let args_s = jstring_to_string(&mut env, &args_json);
    let args: Value = serde_json::from_str(&args_s).unwrap_or_else(|_| json!({}));
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match service() {
        Some(svc) => dispatch_checked(svc, &action_s, &args),
        None => Err("核心服务尚未初始化".to_string()),
    }))
    .unwrap_or_else(|_| Err("内部异常中断".to_string()));
    clear_pending_exception(&mut env);
    let envelope = match res {
        Ok(d) => json!({"ok": true, "data": d, "error": ""}),
        Err(e) => json!({"ok": false, "data": Value::Null, "error": e}),
    };
    string_to_jstring(&env, &envelope.to_string())
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_luoronghui_armory_RustBridge_nativeAsync(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    tag: JString<'_>,
    action: JString<'_>,
    args_json: JString<'_>,
) -> jstring {
    clear_pending_exception(&mut env);
    let tag_s = jstring_to_string(&mut env, &tag);
    let action_s = jstring_to_string(&mut env, &action);
    let args_s = jstring_to_string(&mut env, &args_json);
    let args: Value = serde_json::from_str(&args_s).unwrap_or_else(|_| json!({}));
    let id = match service() {
        Some(svc) => svc.start_async(tag_s, action_s, args),
        None => String::new(),
    };
    clear_pending_exception(&mut env);
    string_to_jstring(&env, &id)
}

/// 供后台线程短暂休眠检查取消的辅助函数
#[allow(dead_code)]
pub fn sleep_short(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[allow(dead_code)]
pub fn _unused_type_keep(_: RawJavaVM, _: jobject, _: Duration) {}
