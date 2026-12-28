//! 藏器 / Armory Android 端（独立 crate，复用 `armory-core`）。
//!
//! - [`ui`]：移动端界面（跨平台可编译，桌面可用 `cargo run -p armory-android --example preview` 预览）
//! - `android`：Android 入口（NativeActivity + eframe/glow），仅 Android 目标编译
//!
//! 构建需要 Android NDK + `cargo apk`（或 `cargo ndk` + Gradle），见 README.md。

/// 重新导出共享核心，方便后续模块直接 `use armory_android::core::...`
pub use armory_core as core;

/// 当前版本号
pub const VERSION: &str = armory_core::VERSION;

pub mod ui;

mod yunx;

#[cfg(target_os = "android")]
mod android;

#[cfg(target_os = "android")]
mod share;

#[cfg(target_os = "android")]
mod sys;

#[cfg(target_os = "android")]
pub use android::android_main;

#[cfg(target_os = "android")]
pub use share::{init as init_share, poll_shared_text, store_shared_text, take_shared_text};

#[cfg(target_os = "android")]
pub use sys::{
    copy_text, install_apk, open_file_uri, open_url, pick_files_open, pick_files_running, pick_files_take,
    publish_preview_uri, publish_to_downloads, publish_to_downloads_uri, wakelock_acquire, wakelock_release,
    web_login_close, web_login_cookies, web_login_open, web_login_running, web_login_script_raw,
};

/// 打开预览文件：把已下载的缓存文件发布到 MediaStore 后交给系统默认程序打开
#[cfg(target_os = "android")]
pub fn open_preview_file(path: &std::path::Path, name: &str) -> Result<(), String> {
    let (_label, uri) = publish_preview_uri(path, name)?;
    open_file_uri(&uri, crate::sys::mime_of_public(name))
}

/// 桌面预览等非 Android 目标：没有系统分享 Intent
#[cfg(not(target_os = "android"))]
pub fn take_shared_text() -> Option<String> {
    None
}

#[cfg(not(target_os = "android"))]
pub fn poll_shared_text() -> Option<String> {
    None
}

#[cfg(not(target_os = "android"))]
pub fn wakelock_acquire() {}

#[cfg(not(target_os = "android"))]
pub fn wakelock_release() {}

#[cfg(not(target_os = "android"))]
pub fn publish_to_downloads(_src: &std::path::Path, _name: &str) -> Result<String, String> {
    Err("仅 Android 支持保存到系统下载目录".into())
}

#[cfg(not(target_os = "android"))]
pub fn publish_to_downloads_uri(_src: &std::path::Path, _name: &str) -> Result<(String, String), String> {
    Err("仅 Android 支持保存到系统下载目录".into())
}

#[cfg(not(target_os = "android"))]
pub fn install_apk(_uri: &str, _name: &str) -> Result<(), String> {
    Err("仅 Android 支持调起系统安装器".into())
}

#[cfg(not(target_os = "android"))]
pub fn copy_text(_text: &str) -> Result<(), String> {
    Err("仅 Android 支持写入系统剪贴板".into())
}

#[cfg(not(target_os = "android"))]
pub fn open_url(_url: &str) -> Result<(), String> {
    Err("仅 Android 支持打开链接".into())
}

#[cfg(not(target_os = "android"))]
pub fn web_login_open(_key: &str, _url: &str) -> Result<(), String> {
    Err("仅 Android 支持内嵌网页登录".into())
}

#[cfg(not(target_os = "android"))]
pub fn web_login_running() -> bool {
    false
}

#[cfg(not(target_os = "android"))]
pub fn web_login_script_raw() -> String {
    String::new()
}

#[cfg(not(target_os = "android"))]
pub fn web_login_cookies(_urls: &[String]) -> String {
    String::new()
}

#[cfg(not(target_os = "android"))]
pub fn web_login_close() {}

#[cfg(not(target_os = "android"))]
pub fn pick_files_open() -> Result<(), String> {
    Err("仅 Android 支持系统文件选择器".into())
}

#[cfg(not(target_os = "android"))]
pub fn pick_files_running() -> bool {
    false
}

#[cfg(not(target_os = "android"))]
pub fn pick_files_take() -> Result<Vec<String>, String> {
    Ok(Vec::new())
}

#[cfg(not(target_os = "android"))]
pub fn open_preview_file(_path: &std::path::Path, _name: &str) -> Result<(), String> {
    Err("仅 Android 支持系统默认程序预览".into())
}

#[cfg(not(target_os = "android"))]
pub fn publish_preview_uri(_src: &std::path::Path, _name: &str) -> Result<(String, String), String> {
    Err("仅 Android 支持预览文件发布".into())
}

#[cfg(not(target_os = "android"))]
pub fn open_file_uri(_uri: &str, _mime: &str) -> Result<(), String> {
    Err("仅 Android 支持打开文件".into())
}