//! 系统分享 Intent 接收（仅 Android）。
//!
//! 场景：用户在 B 站 / 抖音 / 小红书等 App 里「分享 → 藏器」，或浏览器「用其他应用打开」链接。
//! - 冷启动：`android_main` 读取当前 Activity 的 Intent
//! - 热启动（应用已在后台）：`MainActivity.onNewIntent`（Java 壳）把新 Intent 写回 `setIntent()`，
//!   这里每 500ms 轮询 `Activity.getIntent()`，发现文本变化就当成新的分享
//!
//! 支持：`ACTION_SEND` + `text/plain` 读 `Intent.EXTRA_TEXT`；`ACTION_VIEW` + http/https 读 `Intent.getData()`。

use jni::objects::{JObject, JString, JValueOwned};
use jni::sys::{jobject, JavaVM as RawJavaVM};
use jni::JavaVM;
use std::sync::{Mutex, OnceLock};
use winit::platform::android::activity::AndroidApp;

static SHARED_TEXT: OnceLock<Mutex<Option<String>>> = OnceLock::new();
/// (JavaVM 指针, Activity jobject 指针)
static TARGET: OnceLock<(usize, usize)> = OnceLock::new();
static JNI_TARGET: Mutex<Option<(usize, usize)>> = Mutex::new(None);

/// 普通 Activity（非 NativeActivity）通过 `System.loadLibrary` 加载后注入 JavaVM / Activity 全局引用。
pub fn set_jni_target(vm: usize, act: usize) {
    if let Ok(mut g) = JNI_TARGET.lock() {
        *g = Some((vm, act));
    }
}
/// 已经消费过的 Intent 文本，用于判断是否来了新分享
static LAST_SEEN: OnceLock<Mutex<String>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<String>> {
    SHARED_TEXT.get_or_init(|| Mutex::new(None))
}

fn last_seen() -> &'static Mutex<String> {
    LAST_SEEN.get_or_init(|| Mutex::new(String::new()))
}

/// 当前 Activity 的 (JavaVM 指针, jobject 指针)，供其他 JNI 模块复用
pub fn target() -> Option<(usize, usize)> {
    if let Ok(g) = JNI_TARGET.lock() {
        if let Some(t) = *g {
            return Some(t);
        }
    }
    TARGET.get().copied()
}

/// 记录当前 Activity，供 UI 线程轮询 Intent；同时读取启动时的分享文本
pub fn init(app: &AndroidApp) -> Option<String> {
    let vm = app.vm_as_ptr();
    let act = app.activity_as_ptr();
    let _ = TARGET.set((vm as usize, act as usize));
    let text = read_intent_text(vm, act);
    if let Some(t) = &text {
        *last_seen().lock().unwrap_or_else(|e| e.into_inner()) = t.clone();
    }
    alog(vm, &format!("init shared={:?}", text.as_deref().map(|s| s.chars().take(40).collect::<String>())));
    text
}

/// 存入待消费的分享文本
pub fn store_shared_text(text: Option<String>) {
    let mut g = slot().lock().unwrap_or_else(|e| e.into_inner());
    *g = text;
}

/// 取出启动时暂存的分享文本（消费一次）
pub fn take_shared_text() -> Option<String> {
    slot().lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// 轮询当前 Activity 的 Intent，发现新的分享文本则返回（并记为已消费）
pub fn poll_shared_text() -> Option<String> {
    let (vm, activity) = *TARGET.get()?;
    let text = read_intent_text(vm as *mut _, activity as *mut _)?;
    let mut last = last_seen().lock().unwrap_or_else(|e| e.into_inner());
    if *last != text {
        *last = text.clone();
        alog(vm as *mut _, &format!("new share detected: {}", text.chars().take(60).collect::<String>()));
        Some(text)
    } else {
        None
    }
}

fn read_intent_text(vm_ptr: *mut std::ffi::c_void, activity_ptr: *mut std::ffi::c_void) -> Option<String> {
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let activity = unsafe { JObject::from_raw(activity_ptr as jobject) };
    match read_from_activity(&mut env, &activity) {
        Ok(v) => v,
        Err(e) => {
            let _ = env.exception_clear();
            alog(vm_ptr, &format!("read intent failed: {}", e));
            None
        }
    }
}

fn read_from_activity(env: &mut jni::JNIEnv<'_>, activity: &JObject<'_>) -> jni::errors::Result<Option<String>> {
    // Intent intent = activity.getIntent();
    let intent = env.call_method(activity, "getIntent", "()Landroid/content/Intent;", &[])?.l()?;
    if intent.is_null() {
        return Ok(None);
    }

    // String action = intent.getAction();
    let action_obj = env.call_method(&intent, "getAction", "()Ljava/lang/String;", &[])?.l()?;
    let action = if action_obj.is_null() {
        String::new()
    } else {
        let js = unsafe { JString::from_raw(action_obj.into_raw()) };
        let s = env.get_string(&js)?.to_string_lossy().into_owned();
        let _ = env.delete_local_ref(js);
        s
    };

    match action.as_str() {
        "android.intent.action.SEND" => {
            let key = env.new_string("android.intent.extra.TEXT")?;
            let val: JValueOwned = env.call_method(
                &intent,
                "getStringExtra",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[(&key).into()],
            )?;
            let obj = val.l()?;
            let _ = env.delete_local_ref(key);
            let _ = env.delete_local_ref(intent);
            Ok(non_empty(jstring_to_string(env, obj)?))
        }
        "android.intent.action.VIEW" => {
            // Uri uri = intent.getData(); String url = uri == null ? null : uri.toString();
            let uri = env.call_method(&intent, "getData", "()Landroid/net/Uri;", &[])?.l()?;
            let _ = env.delete_local_ref(intent);
            if uri.is_null() {
                return Ok(None);
            }
            let s_obj = env.call_method(&uri, "toString", "()Ljava/lang/String;", &[])?.l()?;
            let _ = env.delete_local_ref(uri);
            Ok(non_empty(jstring_to_string(env, s_obj)?))
        }
        _ => {
            let _ = env.delete_local_ref(intent);
            Ok(None)
        }
    }
}

fn jstring_to_string(env: &mut jni::JNIEnv<'_>, obj: JObject<'_>) -> jni::errors::Result<String> {
    if obj.is_null() {
        return Ok(String::new());
    }
    let js = unsafe { JString::from_raw(obj.into_raw()) };
    let s = env.get_string(&js)?.to_string_lossy().into_owned();
    let _ = env.delete_local_ref(js);
    Ok(s)
}

fn non_empty(s: String) -> Option<String> {
    let s = s.trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// 写 logcat（tag: ArmoryShare），便于真机排查分享/Intent 问题
fn alog(vm_ptr: *mut std::ffi::c_void, msg: &str) {
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }) else { return };
    let Ok(mut env) = vm.attach_current_thread() else { return };
    let _ = env.exception_clear();
    let res = (|| -> jni::errors::Result<()> {
        let tag = env.new_string("ArmoryShare")?;
        let text = env.new_string(msg)?;
        env.call_static_method(
            "android/util/Log",
            "i",
            "(Ljava/lang/String;Ljava/lang/String;)I",
            &[(&tag).into(), (&text).into()],
        )?;
        let _ = env.delete_local_ref(tag);
        let _ = env.delete_local_ref(text);
        Ok(())
    })();
    let _ = res;
}