//! Android 入口（NativeActivity + eframe/glow）。
//!
//! 在启动 UI 前把应用私有目录注入 `armory-core`：
//! - 数据目录 → `internal_data_path()/armory`（缓存、登录态等）
//! - 默认下载目录 → `external_data_path()/Download`（应用专属外部目录，不需要存储权限）

use crate::ui::ArmoryApp;
use eframe::egui;
use winit::platform::android::activity::AndroidApp;

#[no_mangle]
#[allow(improper_ctypes_definitions)] // android-activity 约定的入口签名
pub extern "C" fn android_main(app: AndroidApp) {
    if let Some(dir) = app.internal_data_path() {
        armory_core::util::set_appdata_dir(dir.join("armory"));
    }
    if let Some(dir) = app.external_data_path().or_else(|| app.internal_data_path()) {
        armory_core::util::set_default_downloads_dir(dir.join("Download"));
    }

    // 读取系统分享 / 打开链接带来的文本，界面创建后会取走并自动解析
    crate::store_shared_text(crate::init_share(&app));

    let options = eframe::NativeOptions {
        android_app: Some(app),
        viewport: egui::ViewportBuilder::default()
            .with_title("藏器")
            .with_inner_size([390.0, 844.0]),
        ..Default::default()
    };
    let _ = eframe::run_native(
        "藏器",
        options,
        Box::new(|cc| Ok(Box::new(ArmoryApp::new(cc)))),
    );
}