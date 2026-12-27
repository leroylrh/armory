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
pub use sys::{publish_to_downloads, wakelock_acquire, wakelock_release};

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