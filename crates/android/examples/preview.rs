//! 桌面预览：在 Windows 上以 390×844 窗口运行移动端界面，便于不装模拟器直接看效果。
//!
//! `cargo run -p armory-android --example preview`

use eframe::egui;

fn main() -> eframe::Result<()> {
    // 预览使用独立目录，避免写到桌面端真实数据目录
    let base = std::env::temp_dir().join("armory-android-preview");
    armory_core::util::set_appdata_dir(base.join("data"));
    armory_core::util::set_default_downloads_dir(base.join("Download"));

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("藏器 Android 预览")
            .with_inner_size([390.0, 844.0])
            .with_min_inner_size([360.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native(
        "藏器 Android 预览",
        options,
        Box::new(|cc| Ok(Box::new(armory_android::ui::ArmoryApp::new(cc)))),
    )
}