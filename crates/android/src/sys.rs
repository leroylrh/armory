//! Android 平台能力（JNI）：下载期间持有 PARTIAL_WAKE_LOCK、下载完成后发布到系统「下载」目录。
//!
//! 仅 Android 目标编译；非 Android 目标由 lib.rs 提供空实现，方便桌面预览。

use crate::share;
use jni::objects::{GlobalRef, JByteArray, JObject, JString, JValue};
use jni::sys::{jobject, JavaVM as RawJavaVM};
use jni::JavaVM;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;

static WAKE: Mutex<WakeState> = Mutex::new(WakeState { count: 0, lock: None });

struct WakeState {
    count: usize,
    lock: Option<GlobalRef>,
}

/// 下载线程启动时调用；第一个下载时才真正申请 WakeLock
pub fn wakelock_acquire() {
    let mut g = WAKE.lock().unwrap_or_else(|e| e.into_inner());
    g.count += 1;
    if g.lock.is_some() {
        return;
    }
    match create_wakelock() {
        Ok(l) => {
            with_attached_env(|env| {
                let _ = env.call_method(l.as_obj(), "acquire", "()V", &[]);
            });
            g.lock = Some(l);
        }
        Err(_) => {
            g.count = g.count.saturating_sub(1);
        }
    }
}

/// 下载线程结束（成功 / 失败 / 取消）时调用；计数归零后释放 WakeLock
pub fn wakelock_release() {
    let to_release = {
        let mut g = WAKE.lock().unwrap_or_else(|e| e.into_inner());
        if g.count == 0 {
            return;
        }
        g.count -= 1;
        if g.count == 0 {
            g.lock.take()
        } else {
            None
        }
    };
    if let Some(l) = to_release {
        with_attached_env(|env| {
            let _ = env.call_method(l.as_obj(), "release", "()V", &[]);
        });
    }
}

/// 临时附加当前线程到 JavaVM 并执行闭包；结束后清掉可能挂起的 Java 异常
fn with_attached_env(f: impl FnOnce(&mut jni::JNIEnv)) {
    let Some((vm, _)) = share::target() else {
        return;
    };
    if let Ok(vm) = unsafe { JavaVM::from_raw(vm as *mut RawJavaVM) } {
        let attached = vm.attach_current_thread();
        if let Ok(mut env) = attached {
            f(&mut env);
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
        }
    }
}

/// 取走系统返回键事件（有返回键按下返回 true）
pub fn take_back_pressed() -> bool {
    let Some((_, act)) = share::target() else {
        return false;
    };
    let mut out = false;
    with_attached_env(|env| {
        let activity = unsafe { JObject::from_raw(act as jobject) };
        if let Ok(v) = env.call_method(&activity, "takeBackPressed", "()Z", &[]) {
            out = v.z().unwrap_or(false);
        }
    });
    out
}

/// 弹系统 Toast，提示当前返回操作的结果
pub fn back_toast(msg: &str) {
    let Some((_, act)) = share::target() else {
        return;
    };
    with_attached_env(|env| {
        let activity = unsafe { JObject::from_raw(act as jobject) };
        if let Ok(s) = env.new_string(msg) {
            let _ = env.call_method(
                &activity,
                "armoryShowToast",
                "(Ljava/lang/String;)V",
                &[(&s).into()],
            );
        }
    });
}

/// 退出应用（主页面再次按返回时调用）
pub fn exit_app() {
    let Some((_, act)) = share::target() else {
        return;
    };
    with_attached_env(|env| {
        let activity = unsafe { JObject::from_raw(act as jobject) };
        let _ = env.call_method(&activity, "armoryExit", "()V", &[]);
    });
}

fn create_wakelock() -> Result<GlobalRef, ()> {
    let (vm, act) = share::target().ok_or(())?;
    let vm = unsafe { JavaVM::from_raw(vm as *mut RawJavaVM) }.map_err(|_| ())?;
    let mut env = vm.attach_current_thread().map_err(|_| ())?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res = (|| -> jni::errors::Result<GlobalRef> {
        let svc_name = env.new_string("power")?;
        let pm = env
            .call_method(
                &activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[(&svc_name).into()],
            )?
            .l()?;
        let _ = env.delete_local_ref(svc_name);
        let tag = env.new_string("Armory:download")?;
        // PowerManager.PARTIAL_WAKE_LOCK = 1
        let lock = env
            .call_method(
                &pm,
                "newWakeLock",
                "(ILjava/lang/String;)Landroid/os/PowerManager$WakeLock;",
                &[JValue::Int(1), (&tag).into()],
            )?
            .l()?;
        let _ = env.delete_local_ref(tag);
        let _ = env.delete_local_ref(pm);
        if lock.is_null() {
            return Err(jni::errors::Error::NullPtr("wakelock"));
        }
        // 不可重入计数，避免重复 acquire 叠加
        let _ = env.call_method(&lock, "setReferenceCounted", "(Z)V", &[JValue::Bool(0)]);
        let g = env.new_global_ref(&lock)?;
        let _ = env.delete_local_ref(lock);
        Ok(g)
    })();
    if res.is_err() {
        let _ = env.exception_clear();
    }
    res.map_err(|_| ())
}

/// 把应用专属目录里的文件发布到系统公共「下载」目录：Download/Armory/<display_name>。
/// 成功返回 "Download/Armory/<名字>"；会保留源文件，由调用方决定是否删除。
pub fn publish_to_downloads(src: &Path, display_name: &str) -> Result<String, String> {
    publish_to_downloads_uri(src, display_name).map(|(label, _)| label)
}

/// 同 `publish_to_downloads`，额外返回 content:// URI（用于调起系统安装器安装 APK）。
/// 固定保存到公共「下载/armory」（用户口径 Downloads/armory）：
/// 优先直写公共文件目录（车机文件管理器直接可见），失败回退 MediaStore，再失败落应用外部目录。
pub fn publish_to_downloads_uri(src: &Path, display_name: &str) -> Result<(String, String), String> {
    let (vm_ptr, act) = share::target().ok_or_else(|| "未初始化 Android 环境".to_string())?;
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.map_err(|e| format!("JavaVM: {}", e))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("attach: {}", e))?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res = (|| -> jni::errors::Result<(String, String)> {
        let src_s = env.new_string(src.to_string_lossy().to_string())?;
        let name = env.new_string(display_name)?;
        let out = env.call_method(
            &activity,
            "publishArmoryFile",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[(&src_s).into(), (&name).into()],
        )?;
        let _ = env.delete_local_ref(src_s);
        let _ = env.delete_local_ref(name);
        let out = out.l()?;
        if out.is_null() {
            return Err(jni::errors::Error::NullPtr("publishArmoryFile"));
        }
        let js = unsafe { JString::from_raw(out.into_raw()) };
        let text = env.get_string(&js)?.to_string_lossy().into_owned();
        let _ = env.delete_local_ref(js);
        match text.split_once('\n') {
            Some((label, uri)) if !uri.is_empty() => Ok((label.to_string(), uri.to_string())),
            _ => Err(jni::errors::Error::NullPtr("publishArmoryFile result")),
        }
    })();
    match res {
        Ok(v) => Ok(v),
        Err(e) => {
            let text = take_exception_text(&mut env);
            Err(match text {
                Some(t) if !t.is_empty() => format!("保存到系统下载目录失败: {}", t),
                _ => format!("保存到系统下载目录失败: {}", e),
            })
        }
    }
}

/// 把预览缓存文件发布到系统下载目录下的隐藏缓存子目录，返回 content:// URI（用于 ACTION_VIEW 预览）
pub fn publish_preview_uri(src: &Path, display_name: &str) -> Result<(String, String), String> {
    let (vm_ptr, act) = share::target().ok_or_else(|| "未初始化 Android 环境".to_string())?;
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.map_err(|e| format!("JavaVM: {}", e))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("attach: {}", e))?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res = publish_inner(&mut env, &activity, src, display_name, "Download/Armory/Preview", None);
    match res {
        Ok(v) => Ok(v),
        Err(e) => {
            let text = take_exception_text(&mut env);
            Err(match text {
                Some(t) if !t.is_empty() => format!("保存预览文件失败: {}", t),
                _ => format!("保存预览文件失败: {}", e),
            })
        }
    }
}

/// 删除下载完成时发布到公共「下载/armory」的文件（`uri` 为发布时记录的 content:// URI）：
/// 直写公共目录 / 应用外部目录的文件按路径删除，MediaStore 写入的条目走 ContentResolver 删除；
/// 文件已不在（用户自己删过）视为成功。
pub fn delete_published_file(uri: &str) -> Result<(), String> {
    if uri.trim().is_empty() {
        return Ok(());
    }
    let (vm_ptr, act) = share::target().ok_or_else(|| "未初始化 Android 环境".to_string())?;
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.map_err(|e| format!("JavaVM: {}", e))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("attach: {}", e))?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res: jni::errors::Result<()> = (|| {
        let u = env.new_string(uri)?;
        let _r = env.call_method(
            &activity,
            "deleteArmoryFile",
            "(Ljava/lang/String;)V",
            &[(&u).into()],
        )?;
        let _ = env.delete_local_ref(u);
        Ok(())
    })();
    if let Err(e) = res {
        let text = take_exception_text(&mut env);
        return Err(match text {
            Some(t) if !t.is_empty() => t,
            _ => format!("删除已下载文件失败: {}", e),
        });
    }
    Ok(())
}

/// 判断下载完成时发布到公共「下载/armory」的文件是否还在（`uri` 为发布时记录的 content:// URI）。
/// 未初始化 Android 环境或 JNI 调用异常时偏向返回 true，避免把仍存在的文件误判为已丢失。
pub fn published_file_exists(uri: &str) -> bool {
    if uri.trim().is_empty() {
        return false;
    }
    let Some((vm_ptr, act)) = share::target() else {
        return true;
    };
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }) else {
        return true;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return true;
    };
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res: jni::errors::Result<bool> = (|| {
        let u = env.new_string(uri)?;
        let r = env.call_method(
            &activity,
            "armoryFileExists",
            "(Ljava/lang/String;)Z",
            &[(&u).into()],
        )?;
        let _ = env.delete_local_ref(u);
        Ok(r.z().unwrap_or(true))
    })();
    match res {
        Ok(v) => v,
        Err(_) => {
            let _ = take_exception_text(&mut env);
            true
        }
    }
}

/// 用系统文件管理器打开公共「下载/Armory」目录（不存在时回退到「下载」）
pub fn open_downloads_dir() -> Result<(), String> {
    let (vm_ptr, act) = share::target().ok_or_else(|| "未初始化 Android 环境".to_string())?;
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.map_err(|e| format!("JavaVM: {}", e))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("attach: {}", e))?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let uris = [
        "content://com.android.externalstorage.documents/document/primary%3ADownload%2Farmory",
        "content://com.android.externalstorage.documents/document/primary%3ADownload",
    ];
    let comps: [Option<(&str, &str)>; 3] = [
        None,
        Some(("com.google.android.documentsui", "com.android.documentsui.files.FilesActivity")),
        Some(("com.android.documentsui", "com.android.documentsui.files.FilesActivity")),
    ];
    for uri in uris {
        for comp in comps {
            let res = open_folder_inner(&mut env, &activity, uri, comp);
            if res.is_ok() {
                return Ok(());
            }
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
        }
    }
    Err("未找到可打开下载目录的文件管理器".into())
}

fn open_folder_inner(
    env: &mut jni::JNIEnv<'_>,
    activity: &JObject<'_>,
    uri: &str,
    component: Option<(&str, &str)>,
) -> jni::errors::Result<()> {
    let uri_str = env.new_string(uri)?;
    let parsed = env
        .call_static_method(
            "android/net/Uri",
            "parse",
            "(Ljava/lang/String;)Landroid/net/Uri;",
            &[(&uri_str).into()],
        )?
        .l()?;
    let _ = env.delete_local_ref(uri_str);
    let action = env.new_string("android.intent.action.VIEW")?;
    let mime = env.new_string("resource/folder")?;
    let intent = env.new_object("android/content/Intent", "()V", &[])?;
    env.call_method(
        &intent,
        "setAction",
        "(Ljava/lang/String;)Landroid/content/Intent;",
        &[(&action).into()],
    )?;
    env.call_method(
        &intent,
        "setDataAndType",
        "(Landroid/net/Uri;Ljava/lang/String;)Landroid/content/Intent;",
        &[(&parsed).into(), (&mime).into()],
    )?;
    env.call_method(
        &intent,
        "addFlags",
        "(I)Landroid/content/Intent;",
        &[JValue::Int(1 | 0x1000_0000)],
    )?;
    if let Some((pkg, cls)) = component {
        let p = env.new_string(pkg)?;
        let c = env.new_string(cls)?;
        env.call_method(
            &intent,
            "setClassName",
            "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
            &[(&p).into(), (&c).into()],
        )?;
        let _ = env.delete_local_ref(p);
        let _ = env.delete_local_ref(c);
    }
    env.call_method(
        activity,
        "startActivity",
        "(Landroid/content/Intent;)V",
        &[(&intent).into()],
    )?;
    let _ = env.delete_local_ref(parsed);
    let _ = env.delete_local_ref(action);
    let _ = env.delete_local_ref(mime);
    let _ = env.delete_local_ref(intent);
    Ok(())
}

/// 用系统默认程序打开 content:// URI（预览图片 / 视频 / 文档等）
pub fn open_file_uri(uri: &str, mime: &str) -> Result<(), String> {
    let (vm_ptr, act) = share::target().ok_or_else(|| "未初始化 Android 环境".to_string())?;
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.map_err(|e| format!("JavaVM: {}", e))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("attach: {}", e))?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res = open_uri_inner(&mut env, &activity, uri, mime);
    if let Err(e) = res {
        let ex = take_exception_text(&mut env);
        return Err(match ex {
            Some(t) if !t.is_empty() => format!("打开预览失败：{}", t),
            _ => format!("打开预览失败：{}", e),
        });
    }
    Ok(())
}

/// 拷贝文本到系统剪贴板
pub fn copy_text(text: &str) -> Result<(), String> {
    let (vm_ptr, act) = share::target().ok_or_else(|| "未初始化 Android 环境".to_string())?;
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.map_err(|e| format!("JavaVM: {}", e))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("attach: {}", e))?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res: jni::errors::Result<()> = (|| {
        let label = env.new_string("Armory")?;
        let body = env.new_string(text)?;
        let clip = env
            .call_static_method(
                "android/content/ClipData",
                "newPlainText",
                "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;",
                &[(&label).into(), (&body).into()],
            )?
            .l()?;
        let svc_name = env.new_string("clipboard")?;
        let cm = env
            .call_method(
                activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[(&svc_name).into()],
            )?
            .l()?;
        env.call_method(&cm, "setPrimaryClip", "(Landroid/content/ClipData;)V", &[(&clip).into()])?;
        let _ = env.delete_local_ref(label);
        let _ = env.delete_local_ref(body);
        let _ = env.delete_local_ref(clip);
        let _ = env.delete_local_ref(svc_name);
        let _ = env.delete_local_ref(cm);
        Ok(())
    })();
    if let Err(e) = res {
        let ex = take_exception_text(&mut env);
        return Err(ex.unwrap_or_else(|| format!("复制失败：{}", e)));
    }
    Ok(())
}

/// 读取系统剪贴板文本（仅前台窗口可读；无内容或系统限制时返回空串）
pub fn clipboard_text() -> String {
    let Some((vm_ptr, act)) = share::target() else {
        return String::new();
    };
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }) else {
        return String::new();
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return String::new();
    };
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res: jni::errors::Result<String> = (|| {
        let svc_name = env.new_string("clipboard")?;
        let cm = env
            .call_method(
                activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[(&svc_name).into()],
            )?
            .l()?;
        let _ = env.delete_local_ref(svc_name);
        if cm.is_null() {
            return Ok(String::new());
        }
        let clip = env.call_method(&cm, "getPrimaryClip", "()Landroid/content/ClipData;", &[])?.l()?;
        if clip.is_null() {
            let _ = env.delete_local_ref(cm);
            return Ok(String::new());
        }
        let item = env.call_method(&clip, "getItemAt", "(I)Landroid/content/ClipData$Item;", &[0i32.into()])?.l()?;
        if item.is_null() {
            let _ = env.delete_local_ref(clip);
            let _ = env.delete_local_ref(cm);
            return Ok(String::new());
        }
        let text_obj = env.call_method(&item, "getText", "()Ljava/lang/CharSequence;", &[])?.l()?;
        let mut out = String::new();
        if !text_obj.is_null() {
            let text = env.call_method(&text_obj, "toString", "()Ljava/lang/String;", &[])?.l()?;
            if !text.is_null() {
                let js = unsafe { JString::from_raw(text.into_raw()) };
                out = env.get_string(&js).map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                let _ = env.delete_local_ref(js);
            }
            let _ = env.delete_local_ref(text_obj);
        }
        let _ = env.delete_local_ref(item);
        let _ = env.delete_local_ref(clip);
        let _ = env.delete_local_ref(cm);
        Ok(out)
    })();
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
        return String::new();
    }
    res.unwrap_or_default()
}

// ---------------------------------------------------------------------------
// 本机软件：调用 MainActivity 上的 PackageManager 方法
// ---------------------------------------------------------------------------

fn call_activity_string(
    env: &mut jni::JNIEnv<'_>,
    activity: &JObject<'_>,
    method: &str,
    arg: Option<&str>,
) -> jni::errors::Result<String> {
    let res = match arg {
        Some(a) => {
            let s = env.new_string(a)?;
            let r = env.call_method(activity, method, "(Ljava/lang/String;)Ljava/lang/String;", &[(&s).into()]);
            let _ = env.delete_local_ref(s);
            r
        }
        None => env.call_method(activity, method, "()Ljava/lang/String;", &[]),
    }?;
    let obj = res.l()?;
    if obj.is_null() {
        return Ok(String::new());
    }
    let js = unsafe { JString::from_raw(obj.into_raw()) };
    let s = env.get_string(&js).map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
    let _ = env.delete_local_ref(js);
    Ok(s)
}

/// 读取已安装应用的图标（RGBA8888，size×size）；失败返回 None
pub fn app_icon_rgba(pkg: &str, size: i32) -> Option<Vec<u8>> {
    if size <= 0 {
        return None;
    }
    let (_, act) = share::target()?;
    let mut out: Option<Vec<u8>> = None;
    with_attached_env(|env| {
        let activity = unsafe { JObject::from_raw(act as jobject) };
        if let Ok(pkg_s) = env.new_string(pkg) {
            if let Ok(v) = env.call_method(
                &activity,
                "getAppIconRgba",
                "(Ljava/lang/String;I)[B",
                &[(&pkg_s).into(), JValue::Int(size)],
            ) {
                if let Ok(obj) = v.l() {
                    if !obj.is_null() {
                        let arr = unsafe { JByteArray::from_raw(obj.into_raw()) };
                        if let Ok(bytes) = env.convert_byte_array(&arr) {
                            out = Some(bytes);
                        }
                        let _ = env.delete_local_ref(arr);
                    }
                }
            }
            let _ = env.delete_local_ref(pkg_s);
        }
    });
    out.filter(|b| b.len() == (size as usize) * (size as usize) * 4)
}

/// 列出设备上已安装的可启动应用（JSON 数组字符串）
pub fn list_installed_apps_json() -> Result<String, String> {
    let (vm_ptr, act) = share::target().ok_or_else(|| "未初始化 Android 环境".to_string())?;
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.map_err(|e| format!("JavaVM: {}", e))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("attach: {}", e))?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    match call_activity_string(&mut env, &activity, "listInstalledJson", None) {
        Ok(s) => Ok(s),
        Err(e) => {
            let ex = take_exception_text(&mut env);
            Err(ex.filter(|t| !t.is_empty()).unwrap_or_else(|| format!("读取已安装应用失败：{}", e)))
        }
    }
}

fn call_activity_action(method: &str, pkg: &str, what: &str) -> Result<(), String> {
    let (vm_ptr, act) = share::target().ok_or_else(|| "未初始化 Android 环境".to_string())?;
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.map_err(|e| format!("JavaVM: {}", e))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("attach: {}", e))?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    match call_activity_string(&mut env, &activity, method, Some(pkg)) {
        Ok(msg) => {
            if msg.trim().is_empty() {
                Ok(())
            } else {
                Err(msg)
            }
        }
        Err(e) => {
            let ex = take_exception_text(&mut env);
            Err(match ex {
                Some(t) if !t.is_empty() => format!("{}：{}", what, t),
                _ => format!("{}：{}", what, e),
            })
        }
    }
}

pub fn open_app(pkg: &str) -> Result<(), String> {
    call_activity_action("openApp", pkg, "打开应用失败")
}

pub fn open_app_info(pkg: &str) -> Result<(), String> {
    call_activity_action("openAppInfo", pkg, "打开应用信息失败")
}

pub fn uninstall_app(pkg: &str) -> Result<(), String> {
    call_activity_action("uninstallApp", pkg, "调起系统卸载失败")
}

/// 系统是否处于深色模式
pub fn system_is_dark() -> bool {
    let Some((vm_ptr, act)) = share::target() else {
        return false;
    };
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }) else {
        return false;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return false;
    };
    let activity = unsafe { JObject::from_raw(act as jobject) };
    call_activity_string(&mut env, &activity, "isSystemDark", None)
        .map(|s| s.trim() == "1")
        .unwrap_or(false)
}

/// 设置状态栏图标明暗（浅色主题 → 深色图标）
pub fn set_light_status_bar(light: bool) {
    let Some((vm_ptr, act)) = share::target() else {
        return;
    };
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }) else {
        return;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return;
    };
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res = env.call_method(
        &activity,
        "setLightStatusBar",
        "(Z)Ljava/lang/String;",
        &[JValue::Bool(if light { 1 } else { 0 })],
    );
    if res.is_err() || env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

/// 用系统浏览器打开 http/https 链接
pub fn open_url(url: &str) -> Result<(), String> {
    let (vm_ptr, act) = share::target().ok_or_else(|| "未初始化 Android 环境".to_string())?;
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.map_err(|e| format!("JavaVM: {}", e))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("attach: {}", e))?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res: jni::errors::Result<()> = (|| {
        let url_s = env.new_string(url)?;
        let parsed = env
            .call_static_method(
                "android/net/Uri",
                "parse",
                "(Ljava/lang/String;)Landroid/net/Uri;",
                &[(&url_s).into()],
            )?
            .l()?;
        let action = env.new_string("android.intent.action.VIEW")?;
        let intent = env.new_object("android/content/Intent", "()V", &[])?;
        env.call_method(
            &intent,
            "setAction",
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[(&action).into()],
        )?;
        env.call_method(
            &intent,
            "setData",
            "(Landroid/net/Uri;)Landroid/content/Intent;",
            &[(&parsed).into()],
        )?;
        env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(0x1000_0000)],
        )?;
        env.call_method(activity, "startActivity", "(Landroid/content/Intent;)V", &[(&intent).into()])?;
        let _ = env.delete_local_ref(url_s);
        let _ = env.delete_local_ref(parsed);
        let _ = env.delete_local_ref(action);
        let _ = env.delete_local_ref(intent);
        Ok(())
    })();
    if let Err(e) = res {
        let ex = take_exception_text(&mut env);
        return Err(ex.unwrap_or_else(|| format!("打开链接失败：{}", e)));
    }
    Ok(())
}

/// 调起系统安装器安装 APK（参考原版 YunX：ACTION_VIEW + apk MIME + 读权限授权 + createChooser）。
/// 不前置拦截 has_install_permission（车机 ROM 常误报 false）：先直接唤起，失败再引导授权。
pub fn install_apk(uri: &str, display_name: &str) -> Result<(), String> {
    let (vm_ptr, act) = share::target().ok_or_else(|| "未初始化 Android 环境".to_string())?;
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.map_err(|e| format!("JavaVM: {}", e))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("attach: {}", e))?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res: jni::errors::Result<()> = (|| {
        let u = env.new_string(uri)?;
        let n = env.new_string(display_name)?;
        let _r = env.call_method(
            &activity,
            "installApkFile",
            "(Ljava/lang/String;Ljava/lang/String;)V",
            &[(&u).into(), (&n).into()],
        )?;
        let _ = env.delete_local_ref(u);
        let _ = env.delete_local_ref(n);
        Ok(())
    })();
    if let Err(e) = res {
        let ex = take_exception_text(&mut env);
        return Err(match ex {
            Some(t) if !t.is_empty() => t,
            _ => format!("调起安装器失败：{}", e),
        });
    }
    Ok(())
}

fn open_uri_inner(env: &mut jni::JNIEnv<'_>, activity: &JObject<'_>, uri: &str, mime_type: &str) -> jni::errors::Result<()> {
    let uri_str = env.new_string(uri)?;
    let parsed = env
        .call_static_method(
            "android/net/Uri",
            "parse",
            "(Ljava/lang/String;)Landroid/net/Uri;",
            &[(&uri_str).into()],
        )?
        .l()?;
    let _ = env.delete_local_ref(uri_str);
    let action = env.new_string("android.intent.action.VIEW")?;
    let mime = env.new_string(mime_type)?;
    let intent = env.new_object("android/content/Intent", "()V", &[])?;
    env.call_method(
        &intent,
        "setAction",
        "(Ljava/lang/String;)Landroid/content/Intent;",
        &[(&action).into()],
    )?;
    env.call_method(
        &intent,
        "setDataAndType",
        "(Landroid/net/Uri;Ljava/lang/String;)Landroid/content/Intent;",
        &[(&parsed).into(), (&mime).into()],
    )?;
    // FLAG_GRANT_READ_URI_PERMISSION(1) | FLAG_ACTIVITY_NEW_TASK(0x10000000)
    env.call_method(
        &intent,
        "addFlags",
        "(I)Landroid/content/Intent;",
        &[JValue::Int(1 | 0x1000_0000)],
    )?;
    // 注：Intent.setClipData 传入 MediaStore URI 在 Android 16 上会触发
    // "no non-static method ...setClipData(...)"（JNI 反射调用异常），
    // 安装器只需 setDataAndType + FLAG_GRANT_READ_URI_PERMISSION 即可读取 APK，这里不再设置 ClipData。
    env.call_method(
        activity,
        "startActivity",
        "(Landroid/content/Intent;)V",
        &[(&intent).into()],
    )?;
    let _ = env.delete_local_ref(parsed);
    let _ = env.delete_local_ref(action);
    let _ = env.delete_local_ref(mime);
    let _ = env.delete_local_ref(intent);
    Ok(())
}

/// 取出当前挂起的 Java 异常的 toString 文本并清除异常
fn take_exception_text(env: &mut jni::JNIEnv<'_>) -> Option<String> {
    if !env.exception_check().unwrap_or(false) {
        return None;
    }
    let ex = env.exception_occurred().ok()?;
    let _ = env.exception_clear();
    let text = env
        .call_method(&ex, "toString", "()Ljava/lang/String;", &[])
        .ok()
        .and_then(|v| v.l().ok())
        .map(|o| {
            let js = unsafe { JString::from_raw(o.into_raw()) };
            let s = env.get_string(&js).map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            let _ = env.delete_local_ref(js);
            s
        });
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    let _ = env.delete_local_ref(ex);
    text
}

/// 当前系统 API 级别（取不到时按 29 处理，即走 MediaStore 主路径）
fn sdk_int(env: &mut jni::JNIEnv<'_>) -> i32 {
    env.get_static_field("android/os/Build$VERSION", "SDK_INT", "I")
        .ok()
        .and_then(|v| v.i().ok())
        .unwrap_or(29)
}

/// Android 9（API 28）及以下：没有 MediaStore.Downloads。
/// 改由 Java 侧 `MainActivity.legacyPublishFile` → `LegacyDownloads` 落盘到公共「下载」目录，
/// 并用应用内 `ArmoryFilesProvider` 生成 content:// URI 交给系统安装器 / 预览程序读取。
///
/// Java 侧返回 "位置标签\ncontent://URI"，这里拆成 (label, uri)。
fn legacy_publish_inner(
    env: &mut jni::JNIEnv<'_>,
    activity: &JObject<'_>,
    src: &Path,
    display_name: &str,
    rel_path: &str,
) -> jni::errors::Result<(String, String)> {
    let src_s = env.new_string(src.to_string_lossy())?;
    let name = env.new_string(display_name)?;
    let rel = env.new_string(rel_path)?;
    let out = env.call_method(
        activity,
        "legacyPublishFile",
        "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        &[(&src_s).into(), (&name).into(), (&rel).into()],
    );
    let _ = env.delete_local_ref(src_s);
    let _ = env.delete_local_ref(name);
    let _ = env.delete_local_ref(rel);
    let out = out?.l()?;
    if out.is_null() {
        return Err(jni::errors::Error::NullPtr("legacy publish"));
    }
    let js = unsafe { JString::from_raw(out.into_raw()) };
    let text = env.get_string(&js)?.to_string_lossy().into_owned();
    let _ = env.delete_local_ref(js);
    match text.split_once('\n') {
        Some((label, uri)) if !uri.is_empty() => Ok((label.to_string(), uri.to_string())),
        _ => Err(jni::errors::Error::NullPtr("legacy publish result")),
    }
}

fn publish_inner(
    env: &mut jni::JNIEnv<'_>,
    activity: &JObject<'_>,
    src: &Path,
    display_name: &str,
    rel_path: &str,
    mime_override: Option<&str>,
) -> jni::errors::Result<(String, String)> {
    // Android 9（API 28）没有 MediaStore.Downloads：走 LegacyDownloads 旁路。
    // 高版本（>=29）保持下面原实现不变。
    if sdk_int(env) < 29 {
        return legacy_publish_inner(env, activity, src, display_name, rel_path);
    }
    // 不同系统版本 Downloads 集合对文件名列的严格校验不同：
    // 先按文档用 display_name，若被拒（如 Android 16 要求 _display_name）再回退重试
    let mut uri = JObject::null();
    let mut insert_err: Option<jni::errors::Error> = None;
    for name_col in ["display_name", "_display_name"] {
        let cv = env.new_object("android/content/ContentValues", "()V", &[])?;
        put_str(env, &cv, name_col, display_name)?;
        put_str(env, &cv, "mime_type", mime_override.unwrap_or_else(|| mime_of(display_name)))?;
        put_str(env, &cv, "relative_path", rel_path)?;
        put_int(env, &cv, "is_pending", 1)?;
        let resolver = env.call_method(
            activity,
            "getContentResolver",
            "()Landroid/content/ContentResolver;",
            &[],
        )?.l()?;
        let collection = env.get_static_field(
            "android/provider/MediaStore$Downloads",
            "EXTERNAL_CONTENT_URI",
            "Landroid/net/Uri;",
        )?.l()?;
        let inserted = env.call_method(
            &resolver,
            "insert",
            "(Landroid/net/Uri;Landroid/content/ContentValues;)Landroid/net/Uri;",
            &[(&collection).into(), (&cv).into()],
        );
        let _ = env.delete_local_ref(collection);
        let _ = env.delete_local_ref(cv);
        let _ = env.delete_local_ref(resolver);
        match inserted {
            Ok(v) => {
                uri = v.l()?;
                insert_err = None;
                break;
            }
            Err(e) => {
                if env.exception_check().unwrap_or(false) {
                    let _ = env.exception_clear();
                }
                let retryable = matches!(e, jni::errors::Error::JavaException);
                insert_err = Some(e);
                if !retryable {
                    break;
                }
            }
        }
    }
    if let Some(e) = insert_err {
        return Err(e);
    }
    if uri.is_null() {
        return Err(jni::errors::Error::NullPtr("insert uri"));
    }
    let resolver = env.call_method(
        activity,
        "getContentResolver",
        "()Landroid/content/ContentResolver;",
        &[],
    )?.l()?;

    // 写文件内容
    let write_res: jni::errors::Result<()> = (|| {
        let mode = env.new_string("w")?;
        let os = env.call_method(
            &resolver,
            "openOutputStream",
            "(Landroid/net/Uri;Ljava/lang/String;)Ljava/io/OutputStream;",
            &[(&uri).into(), (&mode).into()],
        )?.l()?;
        let _ = env.delete_local_ref(mode);
        if os.is_null() {
            return Err(jni::errors::Error::NullPtr("outputStream"));
        }
        let mut file = File::open(src).map_err(|_| jni::errors::Error::NullPtr("open src"))?;
        let mut buf = vec![0u8; 128 * 1024];
        let out: jni::errors::Result<()> = (|| {
            loop {
                let n = file.read(&mut buf).map_err(|_| jni::errors::Error::NullPtr("read"))?;
                if n == 0 {
                    break;
                }
                let arr = env.new_byte_array(n as i32)?;
                let region: Vec<i8> = buf[..n].iter().map(|&b| b as i8).collect();
                env.set_byte_array_region(&arr, 0, &region)?;
                env.call_method(&os, "write", "([B)V", &[(&arr).into()])?;
                let _ = env.delete_local_ref(arr);
            }
            Ok(())
        })();
        let _ = env.call_method(&os, "close", "()V", &[]);
        let _ = env.delete_local_ref(os);
        out
    })();

    if write_res.is_err() {
        // 写失败：清异常并删掉半成品记录
        let _ = env.exception_clear();
        let null = JObject::null();
        let _ = env.call_method(
            &resolver,
            "delete",
            "(Landroid/net/Uri;Ljava/lang/String;[Ljava/lang/String;)I",
            &[(&uri).into(), (&null).into(), (&null).into()],
        );
        let _ = env.exception_clear();
        let _ = env.delete_local_ref(resolver);
        let _ = env.delete_local_ref(uri);
        return Err(jni::errors::Error::NullPtr("write failed"));
    }

    // 清除 pending 标记，让文件在文件管理和媒体库可见
    let cv2 = env.new_object("android/content/ContentValues", "()V", &[])?;
    put_int(env, &cv2, "is_pending", 0)?;
    let null = JObject::null();
    let _ = env.call_method(
        &resolver,
        "update",
        "(Landroid/net/Uri;Landroid/content/ContentValues;Ljava/lang/String;[Ljava/lang/String;)I",
        &[(&uri).into(), (&cv2).into(), (&null).into(), (&null).into()],
    );
    let uri_str_obj = env
        .call_method(&uri, "toString", "()Ljava/lang/String;", &[])?
        .l()?;
    let uri_text = if uri_str_obj.is_null() {
        String::new()
    } else {
        let js = unsafe { JString::from_raw(uri_str_obj.into_raw()) };
        let s = env.get_string(&js)?.to_string_lossy().into_owned();
        let _ = env.delete_local_ref(js);
        s
    };
    let _ = env.delete_local_ref(cv2);
    let _ = env.delete_local_ref(resolver);
    let _ = env.delete_local_ref(uri);
    Ok((format!("{}/{}", rel_path, display_name), uri_text))
}

fn put_str(env: &mut jni::JNIEnv<'_>, cv: &JObject<'_>, key: &str, val: &str) -> jni::errors::Result<()> {
    let k = env.new_string(key)?;
    let v = env.new_string(val)?;
    env.call_method(cv, "put", "(Ljava/lang/String;Ljava/lang/String;)V", &[(&k).into(), (&v).into()])?;
    let _ = env.delete_local_ref(k);
    let _ = env.delete_local_ref(v);
    Ok(())
}

fn put_int(env: &mut jni::JNIEnv<'_>, cv: &JObject<'_>, key: &str, val: i32) -> jni::errors::Result<()> {
    let k = env.new_string(key)?;
    let boxed = env
        .call_static_method("java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;", &[JValue::Int(val)])?
        .l()?;
    env.call_method(cv, "put", "(Ljava/lang/String;Ljava/lang/Integer;)V", &[(&k).into(), (&boxed).into()])?;
    let _ = env.delete_local_ref(k);
    let _ = env.delete_local_ref(boxed);
    Ok(())
}

fn mime_of(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "flv" => "video/x-flv",
        "ts" => "video/mp2t",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "apk" => "application/vnd.android.package-archive",
        "json" => "application/json",
        "csv" => "text/csv",
        "txt" | "md" | "log" => "text/plain",
        _ => "application/octet-stream",
    }
}

/// 供 lib.rs 打开预览时查询 MIME
pub(crate) fn mime_of_public(name: &str) -> &'static str {
    mime_of(name)
}
// ---------------------------------------------------------------------------
// 云盘 / 视频账号「网页登录」：WebLoginActivity（内嵌 WebView）与 CookieManager
// ---------------------------------------------------------------------------

static WEBLOGIN_CLS: Mutex<Option<GlobalRef>> = Mutex::new(None);

/// 取 WebLoginActivity 的 Class（首次通过当前 Activity 的 ClassLoader 加载并缓存全局引用）。
/// 注意：在 AttachCurrentThread 出来的原生线程里 FindClass 只能找到系统类，
/// 应用内的 Activity 必须走 Activity.getClassLoader().loadClass(...)。
fn weblogin_class<'a>(env: &mut jni::JNIEnv<'a>) -> jni::errors::Result<jni::objects::JClass<'a>> {
    if let Some(g) = WEBLOGIN_CLS.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return Ok(unsafe { jni::objects::JClass::from_raw(g.as_obj().as_raw() as jni::sys::jclass) });
    }
    let Some((_vm, act)) = share::target() else {
        return Err(jni::errors::Error::NullPtr("activity"));
    };
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let loader = env
        .call_method(&activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    let cname = env.new_string("com.luoronghui.armory.WebLoginActivity")?;
    let cls = env
        .call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[(&cname).into()])?
        .l()?;
    let _ = env.delete_local_ref(cname);
    let _ = env.delete_local_ref(loader);
    let g = env.new_global_ref(&cls)?;
    let raw = g.as_obj().as_raw() as jni::sys::jclass;
    *WEBLOGIN_CLS.lock().unwrap_or_else(|e| e.into_inner()) = Some(g);
    Ok(unsafe { jni::objects::JClass::from_raw(raw) })
}

/// 用独立 Activity 打开内嵌 WebView 登录窗口
pub fn web_login_open(key: &str, url: &str) -> Result<(), String> {
    let (vm_ptr, act) = share::target().ok_or_else(|| "未初始化 Android 环境".to_string())?;
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.map_err(|e| format!("JavaVM: {}", e))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("attach: {}", e))?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res: jni::errors::Result<()> = (|| {
        let _cls = weblogin_class(&mut env)?;
        let intent = env.new_object("android/content/Intent", "()V", &[])?;
        let cls_name = env.new_string("com.luoronghui.armory.WebLoginActivity")?;
        env.call_method(
            &intent,
            "setClassName",
            "(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;",
            &[(&activity).into(), (&cls_name).into()],
        )?;
        let k = env.new_string("key")?;
        let kv = env.new_string(key)?;
        env.call_method(
            &intent,
            "putExtra",
            "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
            &[(&k).into(), (&kv).into()],
        )?;
        let u = env.new_string("url")?;
        let uv = env.new_string(url)?;
        env.call_method(
            &intent,
            "putExtra",
            "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
            &[(&u).into(), (&uv).into()],
        )?;
        env.call_method(activity, "startActivity", "(Landroid/content/Intent;)V", &[(&intent).into()])?;
        let _ = env.delete_local_ref(intent);
        let _ = env.delete_local_ref(cls_name);
        let _ = env.delete_local_ref(k);
        let _ = env.delete_local_ref(kv);
        let _ = env.delete_local_ref(u);
        let _ = env.delete_local_ref(uv);
        Ok(())
    })();
    if let Err(e) = res {
        let ex = take_exception_text(&mut env);
        return Err(match ex {
            Some(t) if !t.is_empty() => format!("打开登录窗口失败：{}", t),
            _ => format!("打开登录窗口失败：{}", e),
        });
    }
    Ok(())
}

/// 登录窗口是否仍打开
pub fn web_login_running() -> bool {
    let Some((vm_ptr, _)) = share::target() else { return false; };
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }) else { return false; };
    let Ok(mut env) = vm.attach_current_thread() else { return false; };
    let res: jni::errors::Result<bool> = (|| {
        let cls = weblogin_class(&mut env)?;
        let v = env.get_static_field(&cls, "running", "Z")?;
        Ok(v.z()?)
    })();
    if res.is_err() {
        let _ = env.exception_clear();
    }
    res.unwrap_or(false)
}

/// 读取 localStorage 探测脚本最近一次的返回值（JSON 编码字符串）
pub fn web_login_script_raw() -> String {
    let Some((vm_ptr, _)) = share::target() else { return String::new(); };
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }) else { return String::new(); };
    let Ok(mut env) = vm.attach_current_thread() else { return String::new(); };
    let res: jni::errors::Result<String> = (|| {
        let cls = weblogin_class(&mut env)?;
        let v = env
            .get_static_field(&cls, "lastScriptRaw", "Ljava/lang/String;")?
            .l()?;
        if v.is_null() {
            return Ok(String::new());
        }
        let js = unsafe { JString::from_raw(v.into_raw()) };
        let s = env.get_string(&js)?.to_string_lossy().into_owned();
        let _ = env.delete_local_ref(js);
        Ok(s)
    })();
    if res.is_err() {
        let _ = env.exception_clear();
    }
    res.unwrap_or_default()
}

/// 读取 WebView 中指定 URL 携带的 Cookie（多个 URL 合并为 "k=v; k2=v2" 整行）
pub fn web_login_cookies(urls: &[String]) -> String {
    let Some((vm_ptr, _)) = share::target() else { return String::new(); };
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }) else { return String::new(); };
    let Ok(mut env) = vm.attach_current_thread() else { return String::new(); };
    let mut out = String::new();
    let res: jni::errors::Result<()> = (|| {
        let cm = env
            .call_static_method("android/webkit/CookieManager", "getInstance", "()Landroid/webkit/CookieManager;", &[])?
            .l()?;
        for u in urls {
            let us = env.new_string(u)?;
            let c = env
                .call_method(&cm, "getCookie", "(Ljava/lang/String;)Ljava/lang/String;", &[(&us).into()])?
                .l()?;
            let _ = env.delete_local_ref(us);
            if c.is_null() {
                continue;
            }
            let js = unsafe { JString::from_raw(c.into_raw()) };
            let s = env.get_string(&js).map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            let _ = env.delete_local_ref(js);
            let s = s.trim();
            if !s.is_empty() {
                if !out.is_empty() {
                    out.push_str("; ");
                }
                out.push_str(s);
            }
        }
        let _ = env.delete_local_ref(cm);
        Ok(())
    })();
    if res.is_err() {
        let _ = env.exception_clear();
    }
    out
}

/// 关闭登录窗口（WebLoginActivity.finish()）
pub fn web_login_close() {
    let Some((vm_ptr, _)) = share::target() else { return; };
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }) else { return; };
    let Ok(mut env) = vm.attach_current_thread() else { return; };
    let _ = (|| -> jni::errors::Result<()> {
        let cls = weblogin_class(&mut env)?;
        env.call_static_method(&cls, "close", "()V", &[])?;
        Ok(())
    })();
    let _ = env.exception_clear();
}

// ---------------------------------------------------------------------------
// 网盘上传：系统文件选择器 FilePickerActivity
// ---------------------------------------------------------------------------

static FILEPICKER_CLS: Mutex<Option<GlobalRef>> = Mutex::new(None);

fn filepicker_class<'a>(env: &mut jni::JNIEnv<'a>) -> jni::errors::Result<jni::objects::JClass<'a>> {
    if let Some(g) = FILEPICKER_CLS.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return Ok(unsafe { jni::objects::JClass::from_raw(g.as_obj().as_raw() as jni::sys::jclass) });
    }
    let Some((_vm, act)) = share::target() else {
        return Err(jni::errors::Error::NullPtr("activity"));
    };
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let loader = env
        .call_method(&activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    let cname = env.new_string("com.luoronghui.armory.FilePickerActivity")?;
    let cls = env
        .call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[(&cname).into()])?
        .l()?;
    let _ = env.delete_local_ref(cname);
    let _ = env.delete_local_ref(loader);
    let g = env.new_global_ref(&cls)?;
    let raw = g.as_obj().as_raw() as jni::sys::jclass;
    *FILEPICKER_CLS.lock().unwrap_or_else(|e| e.into_inner()) = Some(g);
    Ok(unsafe { jni::objects::JClass::from_raw(raw) })
}

/// 打开系统文件选择器（多选，选择后拷贝到应用缓存目录 upload_pick/）
pub fn pick_files_open() -> Result<(), String> {
    let (vm_ptr, act) = share::target().ok_or_else(|| "未初始化 Android 环境".to_string())?;
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.map_err(|e| format!("JavaVM: {}", e))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("attach: {}", e))?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res: jni::errors::Result<()> = (|| {
        let _cls = filepicker_class(&mut env)?;
        let intent = env.new_object("android/content/Intent", "()V", &[])?;
        let cls_name = env.new_string("com.luoronghui.armory.FilePickerActivity")?;
        env.call_method(
            &intent,
            "setClassName",
            "(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;",
            &[(&activity).into(), (&cls_name).into()],
        )?;
        env.call_method(activity, "startActivity", "(Landroid/content/Intent;)V", &[(&intent).into()])?;
        let _ = env.delete_local_ref(intent);
        let _ = env.delete_local_ref(cls_name);
        Ok(())
    })();
    if let Err(e) = res {
        let ex = take_exception_text(&mut env);
        return Err(match ex {
            Some(t) if !t.is_empty() => format!("打开文件选择器失败：{}", t),
            _ => format!("打开文件选择器失败：{}", e),
        });
    }
    Ok(())
}

/// 文件选择器是否仍在进行
pub fn pick_files_running() -> bool {
    let Some((vm_ptr, _)) = share::target() else { return false; };
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }) else { return false; };
    let Ok(mut env) = vm.attach_current_thread() else { return false; };
    let res: jni::errors::Result<bool> = (|| {
        let cls = filepicker_class(&mut env)?;
        let v = env.get_static_field(&cls, "picking", "Z")?;
        Ok(v.z()?)
    })();
    if res.is_err() {
        let _ = env.exception_clear();
    }
    res.unwrap_or(false)
}

fn filepicker_static_string(env: &mut jni::JNIEnv<'_>, cls: &jni::objects::JClass<'_>, field: &str) -> String {
    let res: jni::errors::Result<String> = (|| {
        let v = env.get_static_field(cls, field, "Ljava/lang/String;")?.l()?;
        if v.is_null() {
            return Ok(String::new());
        }
        let js = unsafe { JString::from_raw(v.into_raw()) };
        let s = env.get_string(&js)?.to_string_lossy().into_owned();
        let _ = env.delete_local_ref(js);
        Ok(s)
    })();
    if res.is_err() {
        let _ = env.exception_clear();
    }
    res.unwrap_or_default()
}

/// 读取文件选择结果：返回选中的本地缓存文件路径；取消返回空列表；出错返回 Err
pub fn pick_files_take() -> Result<Vec<String>, String> {
    let Some((vm_ptr, _)) = share::target() else { return Err("未初始化 Android 环境".into()); };
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }) else {
        return Err("JavaVM 初始化失败".into());
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return Err("JNI attach 失败".into());
    };
    let (picked, error) = (|| -> jni::errors::Result<(String, String)> {
        let cls = filepicker_class(&mut env)?;
        let p = filepicker_static_string(&mut env, &cls, "picked");
        let e = filepicker_static_string(&mut env, &cls, "error");
        Ok((p, e))
    })()
    .unwrap_or_default();
    if !error.trim().is_empty() {
        return Err(error);
    }
    Ok(picked.lines().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
}

// ---------------------------------------------------------------------------
// 屏幕适配：安全区（px）/ 字体缩放
// ---------------------------------------------------------------------------

/// 系统安全区像素 (left, top, right, bottom)：状态栏 / 手势或三键导航栏 / 刘海 / 输入法
pub fn system_insets_px() -> (f32, f32, f32, f32) {
    let Some((_, act)) = share::target() else {
        return (0.0, 0.0, 0.0, 0.0);
    };
    let mut out = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    with_attached_env(|env| {
        let activity = unsafe { JObject::from_raw(act as jobject) };
        if let Ok(v) = env.call_method(&activity, "getSystemInsetsCsv", "()Ljava/lang/String;", &[]) {
            if let Ok(o) = v.l() {
                if !o.is_null() {
                    let js = unsafe { JString::from_raw(o.into_raw()) };
                    if let Ok(s) = env.get_string(&js) {
                        let text: String = s.into();
                        let nums: Vec<f32> = text
                            .split(',')
                            .filter_map(|x| x.trim().parse::<f32>().ok())
                            .collect();
                        if nums.len() == 4 {
                            out = (nums[0], nums[1], nums[2], nums[3]);
                        }
                    }
                    let _ = env.delete_local_ref(js);
                }
            }
        }
    });
    out
}

/// 输入法底部占用像素（0 表示键盘未弹出）
pub fn ime_bottom_px() -> f32 {
    let Some((_, act)) = share::target() else {
        return 0.0;
    };
    let mut out = 0i32;
    with_attached_env(|env| {
        let activity = unsafe { JObject::from_raw(act as jobject) };
        if let Ok(v) = env.call_method(&activity, "getImeBottomPx", "()I", &[]) {
            out = v.i().unwrap_or(0);
        }
    });
    out.max(0) as f32
}

/// 系统字体缩放比例（1.0 为默认）
pub fn system_font_scale() -> f32 {
    let Some((_, act)) = share::target() else {
        return 1.0;
    };
    let mut out = 1.0f32;
    with_attached_env(|env| {
        let activity = unsafe { JObject::from_raw(act as jobject) };
        if let Ok(v) = env.call_method(&activity, "getFontScale", "()F", &[]) {
            out = v.f().unwrap_or(1.0);
        }
    });
    if out.is_finite() && out > 0.1 {
        out
    } else {
        1.0
    }
}

// ---------------------------------------------------------------------------
// 权限：安装未知应用 / 通知 / 电池优化
// ---------------------------------------------------------------------------

fn call_activity_bool(method: &str, default: bool) -> bool {
    let Some((_, act)) = share::target() else {
        return default;
    };
    let mut out = default;
    with_attached_env(|env| {
        let activity = unsafe { JObject::from_raw(act as jobject) };
        if let Ok(v) = env.call_method(&activity, method, "()Z", &[]) {
            out = v.z().unwrap_or(default);
        }
    });
    out
}

fn call_activity_void(method: &str) {
    let Some((_, act)) = share::target() else {
        return;
    };
    with_attached_env(|env| {
        let activity = unsafe { JObject::from_raw(act as jobject) };
        let _ = env.call_method(&activity, method, "()V", &[]);
    });
}

/// 是否已允许「安装未知应用」
pub fn has_install_permission() -> bool {
    call_activity_bool("hasInstallPermission", false)
}

/// 跳转系统「允许安装未知应用」授权页
pub fn request_install_permission() {
    call_activity_void("requestInstallPermission");
}

/// 当前系统版本是否需要运行时通知权限（Android 13+）
pub fn notification_permission_applicable() -> bool {
    call_activity_bool("notificationPermissionApplicable", false)
}

/// 是否已授予通知权限
pub fn has_notification_permission() -> bool {
    call_activity_bool("hasNotificationPermission", true)
}

/// 申请 Android 13+ 通知权限
pub fn request_notification_permission() {
    call_activity_void("requestNotificationPermission");
}

/// 是否已获得「所有文件访问权限」（文件夹同步读写公共目录需要）
pub fn has_all_files_permission() -> bool {
    call_activity_bool("hasAllFilesPermission", false)
}

/// 跳转系统「所有文件访问权限」授权页
pub fn request_all_files_permission() {
    call_activity_void("requestAllFilesPermission");
}

/// 是否已忽略电池优化（后台下载更稳定）
pub fn is_ignoring_battery_optimizations() -> bool {
    call_activity_bool("isIgnoringBatteryOptimizations", false)
}

/// 跳转系统电池优化授权页
pub fn request_ignore_battery_optimizations() {
    call_activity_void("requestIgnoreBatteryOptimizations");
}

// ---------------------------------------------------------------------------
// 下载通知
// ---------------------------------------------------------------------------

/// 发送 / 更新下载通知；progress：Some(0..=100) 显示进度条，None 不显示
pub fn notify_download(title: &str, text: &str, progress: Option<i32>, ongoing: bool) {
    let Some((_, act)) = share::target() else {
        return;
    };
    with_attached_env(|env| {
        let activity = unsafe { JObject::from_raw(act as jobject) };
        let (Ok(t), Ok(s)) = (env.new_string(title), env.new_string(text)) else {
            return;
        };
        let _ = env.call_method(
            &activity,
            "armoryNotify",
            "(Ljava/lang/String;Ljava/lang/String;IZ)V",
            &[
                (&t).into(),
                (&s).into(),
                JValue::Int(progress.unwrap_or(-1)),
                JValue::Bool(if ongoing { 1 } else { 0 }),
            ],
        );
    });
}

/// 清除下载通知
pub fn cancel_download_notification() {
    call_activity_void("armoryCancelNotify");
}