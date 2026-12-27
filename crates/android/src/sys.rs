//! Android 平台能力（JNI）：下载期间持有 PARTIAL_WAKE_LOCK、下载完成后发布到系统「下载」目录。
//!
//! 仅 Android 目标编译；非 Android 目标由 lib.rs 提供空实现，方便桌面预览。

use crate::share;
use jni::objects::{GlobalRef, JObject, JValue};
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
    let (vm_ptr, act) = share::target().ok_or_else(|| "未初始化 Android 环境".to_string())?;
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut RawJavaVM) }.map_err(|e| format!("JavaVM: {}", e))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("attach: {}", e))?;
    let activity = unsafe { JObject::from_raw(act as jobject) };
    let res = publish_inner(&mut env, &activity, src, display_name);
    if res.is_err() && env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    res.map_err(|e| format!("保存到系统下载目录失败: {}", e))
}

fn publish_inner(
    env: &mut jni::JNIEnv<'_>,
    activity: &JObject<'_>,
    src: &Path,
    display_name: &str,
) -> jni::errors::Result<String> {
    // 不同系统版本 Downloads 集合对文件名列的严格校验不同：
    // 先按文档用 display_name，若被拒（如 Android 16 要求 _display_name）再回退重试
    let mut uri = JObject::null();
    let mut insert_err: Option<jni::errors::Error> = None;
    for name_col in ["display_name", "_display_name"] {
        let cv = env.new_object("android/content/ContentValues", "()V", &[])?;
        put_str(env, &cv, name_col, display_name)?;
        put_str(env, &cv, "mime_type", mime_of(display_name))?;
        put_str(env, &cv, "relative_path", "Download/Armory")?;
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
    let _ = env.delete_local_ref(cv2);
    let _ = env.delete_local_ref(resolver);
    let _ = env.delete_local_ref(uri);
    Ok(format!("Download/Armory/{}", display_name))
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
        _ => "application/octet-stream",
    }
}