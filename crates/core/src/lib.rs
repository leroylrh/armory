//! 藏器 / Armory 共享核心：与界面和平台解耦的纯逻辑层。
//!
//! - [`model`]：清单 / 设置 / 下载选项等数据结构
//! - [`util`]：路径、格式化、唤醒锁等工具（平台差异用 `cfg` 隔离）
//! - [`download`]：多线程分片下载引擎
//! - [`yunx`]：网盘 / 分享链接识别与解析
//! - [`video`]：B站 / 抖音 / 快手 / 微博 / AcFun / 小红书 / Pixiv 视频图文解析与 HLS 下载
//! - [`komi`]：Komi Store（GitHub Release 检索、翻译、榜单）
//! - [`sync`]：加密备份 / 同步导出

pub mod android_apps;
pub mod dash;
pub mod download;
pub mod drive;
pub mod elastic;
pub mod komi;
pub mod model;
pub mod sync;
pub mod util;
pub mod video;
pub mod weblogin;
pub mod yunx;

/// 应用版本号（桌面端 `ui::VERSION` 与 Android 端共用）
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
