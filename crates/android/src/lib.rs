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

mod linkdiscover;
mod local;
mod selfupdate;
mod settings;
mod theme;
mod yunx;

pub use local::LocalUi;

#[cfg(target_os = "android")]
mod android;

#[cfg(target_os = "android")]
pub mod native_api;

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
    app_icon_rgba, back_toast, clipboard_text, cancel_download_notification, copy_text, delete_published_file, exit_app, has_all_files_permission, has_install_permission,
    has_notification_permission, ime_bottom_px, install_apk, is_ignoring_battery_optimizations, list_installed_apps_json,
    notification_permission_applicable, notify_download, open_app, open_app_info, open_downloads_dir, open_file_uri, open_url,
    pick_files_open, pick_files_running, pick_files_take, publish_preview_uri, publish_to_downloads,
    published_file_exists,
    publish_to_downloads_uri, request_all_files_permission, request_ignore_battery_optimizations, request_install_permission,
    request_notification_permission, set_light_status_bar, system_font_scale, system_insets_px, system_is_dark,
    take_back_pressed, uninstall_app, wakelock_acquire, wakelock_release, web_login_close, web_login_cookies,
    web_login_open, web_login_running, web_login_script_raw,
};

/// 系统深色模式（非 Android 目标固定返回 false）
#[cfg(not(target_os = "android"))]
pub fn system_is_dark() -> bool {
    false
}

/// 系统安全区像素 (left, top, right, bottom)（非 Android 目标为 0）
#[cfg(not(target_os = "android"))]
pub fn system_insets_px() -> (f32, f32, f32, f32) {
    (0.0, 0.0, 0.0, 0.0)
}

/// 输入法底部像素（非 Android 目标为 0）
#[cfg(not(target_os = "android"))]
pub fn ime_bottom_px() -> f32 {
    0.0
}

/// 系统字体缩放（非 Android 目标固定 1.0）
#[cfg(not(target_os = "android"))]
pub fn system_font_scale() -> f32 {
    1.0
}

#[cfg(not(target_os = "android"))]
pub fn has_install_permission() -> bool {
    true
}

#[cfg(not(target_os = "android"))]
pub fn request_install_permission() {}

#[cfg(not(target_os = "android"))]
pub fn notification_permission_applicable() -> bool {
    false
}

#[cfg(not(target_os = "android"))]
pub fn has_notification_permission() -> bool {
    true
}

#[cfg(not(target_os = "android"))]
pub fn request_notification_permission() {}

#[cfg(not(target_os = "android"))]
pub fn clipboard_text() -> String {
    String::new()
}

#[cfg(not(target_os = "android"))]
pub fn has_all_files_permission() -> bool {
    true
}

#[cfg(not(target_os = "android"))]
pub fn request_all_files_permission() {}

#[cfg(not(target_os = "android"))]
pub fn is_ignoring_battery_optimizations() -> bool {
    true
}

#[cfg(not(target_os = "android"))]
pub fn request_ignore_battery_optimizations() {}

#[cfg(not(target_os = "android"))]
pub fn notify_download(_title: &str, _text: &str, _progress: Option<i32>, _ongoing: bool) {}

#[cfg(not(target_os = "android"))]
pub fn cancel_download_notification() {}

/// 设置状态栏图标明暗（非 Android 目标无操作）
#[cfg(not(target_os = "android"))]
pub fn set_light_status_bar(_light: bool) {}

/// 本机软件：读取应用图标 RGBA（非 Android 目标返回 None）
#[cfg(not(target_os = "android"))]
pub fn app_icon_rgba(_pkg: &str, _size: i32) -> Option<Vec<u8>> {
    None
}

/// 本机软件：列出设备上已安装的可启动应用（非 Android 目标返回空列表，方便宿主机预览）
#[cfg(target_os = "android")]
pub fn list_installed_apps() -> Result<Vec<armory_core::android_apps::DiscoveredApp>, String> {
    let json = list_installed_apps_json()?;
    Ok(armory_core::android_apps::parse_discovered(&json))
}

#[cfg(not(target_os = "android"))]
pub fn list_installed_apps() -> Result<Vec<armory_core::android_apps::DiscoveredApp>, String> {
    Ok(Vec::new())
}

#[cfg(not(target_os = "android"))]
pub fn open_app(_pkg: &str) -> Result<(), String> {
    Err("仅 Android 支持打开应用".into())
}

#[cfg(not(target_os = "android"))]
pub fn open_app_info(_pkg: &str) -> Result<(), String> {
    Err("仅 Android 支持打开应用信息".into())
}

#[cfg(not(target_os = "android"))]
pub fn uninstall_app(_pkg: &str) -> Result<(), String> {
    Err("仅 Android 支持调起系统卸载".into())
}

/// 打开预览文件：把已下载的缓存文件发布到 MediaStore 后交给系统默认程序打开
#[cfg(target_os = "android")]
pub fn open_preview_file(path: &std::path::Path, name: &str) -> Result<(), String> {
    let (_label, uri) = publish_preview_uri(path, name)?;
    open_file_uri(&uri, crate::sys::mime_of_public(name))
}

/// 打开已发布到系统「下载」的文件（使用任务完成时保存的 MediaStore URI）
#[cfg(target_os = "android")]
pub fn open_downloaded_uri(uri: &str, name: &str) -> Result<(), String> {
    open_file_uri(uri, crate::sys::mime_of_public(name))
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

/// 系统返回键事件（非 Android 目标固定无返回键）
#[cfg(not(target_os = "android"))]
pub fn take_back_pressed() -> bool {
    false
}

#[cfg(not(target_os = "android"))]
pub fn back_toast(_msg: &str) {}

#[cfg(not(target_os = "android"))]
pub fn exit_app() {}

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
pub fn open_downloaded_uri(_uri: &str, _name: &str) -> Result<(), String> {
    Err("仅 Android 支持打开文件".into())
}

#[cfg(not(target_os = "android"))]
pub fn open_downloads_dir() -> Result<(), String> {
    Err("仅 Android 支持打开下载目录".into())
}

#[cfg(not(target_os = "android"))]
pub fn publish_preview_uri(_src: &std::path::Path, _name: &str) -> Result<(String, String), String> {
    Err("仅 Android 支持预览文件发布".into())
}

#[cfg(not(target_os = "android"))]
pub fn open_file_uri(_uri: &str, _mime: &str) -> Result<(), String> {
    Err("仅 Android 支持打开文件".into())
}