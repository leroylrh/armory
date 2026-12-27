# Armory Android

复用 `crates/core`（`armory-core`）的纯逻辑，UI 用 eframe/egui（NativeActivity + glow）。

## 当前功能（第一版）

- 粘贴分享文本 → 后台线程识别 / 解析（视频走 `video::parse_text`，网盘走 `yunx::detect`）
- 视频 / 图文媒体列表展示，视频直链 / HLS 直接下载，带进度、速度、取消、完成状态
- 内嵌 Noto Sans SC 中文字体（`assets/NotoSansSC-Regular.otf`，SIL OFL 1.1）
- 数据目录 → 应用私有 `files/armory`；下载目录 → 应用专属外部 `Android/data/com.luoronghui.armory/files/Download/SoftwareHub`（免存储权限）
- 还没有做：网盘登录 / 文件列表、系统分享 Intent 接收、应用专属外部目录之外的保存位置、前台服务保活

## 目录

- `src/lib.rs`：crate 入口，导出 `core` 与 `VERSION`
- `src/ui.rs`：移动端界面（跨平台可编译，桌面可跑预览）
- `src/android.rs`：`#[no_mangle] android_main`，仅 `target_os = "android"` 编译
- `examples/preview.rs`：Windows 上以 390×844 窗口预览移动端界面
- `res/mipmap-*/ic_launcher.png`：启动图标（由 `assets/icon.png` 缩放生成）

## 本机构建环境（已装好）

- Android SDK：`%LOCALAPPDATA%\Android\Sdk`（platform android-33/36，build-tools 36.1.0）
- Android NDK：`%LOCALAPPDATA%\Android\Sdk\ndk\android-ndk-r27c`
- Rust 目标：`aarch64-linux-android`、`x86_64-linux-android`
- 打包工具：`cargo-apk 0.10.0`（`cargo install cargo-apk --locked`）

## 构建 / 安装

```powershell
$env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk"
$env:ANDROID_NDK_HOME = "$env:LOCALAPPDATA\Android\Sdk\ndk\android-ndk-r27c"

# 调试版（debug keystore 签名）
cargo apk build --lib -p armory-android
# 产物：target/debug/apk/Armory-android.apk（含 arm64-v8a + x86_64）

# Release 版
cargo apk build --lib -p armory-android --release
# 产物：target/release/apk/Armory-android.apk

# 桌面预览（不用模拟器）
cargo run -p armory-android --example preview
```

## 模拟器验证

```powershell
adb install -r target/debug/apk/Armory-android.apk
adb shell am start -n com.luoronghui.armory/android.app.NativeActivity
```

已在本机 `Medium_Phone_API_36.1`（x86_64）模拟器上跑通：启动 → 输入 B 站链接 → 解析出标题/作者/1080P 媒体 → 下载 94.1 MB mp4 到应用专属目录 → 显示「已完成」。