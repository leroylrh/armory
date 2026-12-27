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
pub use android::android_main;