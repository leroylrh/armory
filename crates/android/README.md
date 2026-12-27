# Armory Android（藏器 · 移动端）

复用 `crates/core`（`armory-core`）的纯逻辑，UI 用 eframe/egui（NativeActivity + glow）。
包名 `com.luoronghui.armory`，应用名「藏器」，`minSdk 29` / `targetSdk 33`。

## 功能

- **分享接收**：系统分享面板（文本 / 链接）与「打开方式」直达，冷启动和热启动（`singleTask` + `onNewIntent`）都能自动解析
- **链接解析**：视频走 `video::parse_text`（B 站 / 抖音 / 快手 / 微博 / AcFun / 小红书 / Pixiv 等分享文本），网盘与直链走 `yunx::detect`
- **视频下载**：媒体列表（标题 / 作者 / 清晰度 / 大小），直链与 HLS 下载，进度、速度、取消
- **网盘 / 直链**：夸克公开分享匿名列出文件并尝试取直链下载；直链 / GitHub 链接一键下载；其余网盘给出暂不支持说明
- **后台保活**：下载线程持有 `PARTIAL_WAKE_LOCK`（标签 `Armory:download`，引用计数），任务结束释放
- **保存到公共目录**：下载完成后通过 MediaStore 发布到系统「下载」目录 `Download/Armory/<文件名>`（Android 16 自动回退 `_display_name` 列），成功后删除应用目录中的临时副本
- 内嵌 Noto Sans SC 中文字体（`assets/NotoSansSC-Regular.otf`，SIL OFL 1.1）
- 数据目录：应用私有 `files/armory`；临时下载目录：`Android/data/com.luoronghui.armory/files/Download/SoftwareHub`（免存储权限）

## 目录

- `src/lib.rs`：crate 入口，导出 `core`、`VERSION` 与平台能力（`publish_to_downloads` / `wakelock_*`，非 Android 为空实现）
- `src/ui.rs`：移动端界面（跨平台可编译，桌面可跑预览）
- `src/android.rs`：`#[no_mangle] android_main`，仅 `target_os = "android"` 编译
- `src/share.rs`：JNI 读取 `ACTION_SEND` / `ACTION_VIEW`，轮询热启动 Intent
- `src/sys.rs`：JNI 封装 WakeLock 与 MediaStore 公共下载目录发布
- `java/com/luoronghui/armory/MainActivity.java`：继承 `NativeActivity`，`onNewIntent` 时 `setIntent`
- `AndroidManifest.xml` / `res/`：清单、图标、权限（INTERNET / WAKE_LOCK）
- `build-apk.ps1`：一条命令完成交叉编译 → javac+d8 → aapt2 → zip → zipalign → apksigner
- `examples/preview.rs`：Windows 上以 390×844 窗口预览移动端界面

## 本机构建环境

- Android SDK：`%LOCALAPPDATA%\Android\Sdk`（platform android-33/36，build-tools 36.1.0，platform-tools）
- Android NDK：`%LOCALAPPDATA%\Android\Sdk\ndk\android-ndk-r27c`
- Rust 目标：`aarch64-linux-android`、`x86_64-linux-android`
- JDK 17：`C:\Program Files\jdk-17.0.2`

## 构建 / 安装

```powershell
# 调试版（debug keystore 签名），产物 target/debug/apk/Armory-android.apk
pwsh crates/android/build-apk.ps1

# Release 版：可用 -Keystore / -KeystorePassword，或环境变量
#   CARGO_APK_RELEASE_KEYSTORE / CARGO_APK_RELEASE_KEYSTORE_PASSWORD
pwsh crates/android/build-apk.ps1 -Release

# 安装（versionCode 降级覆盖需 -d）
adb install -r -d target/debug/apk/Armory-android.apk

# 桌面预览界面
cargo run -p armory-android --example preview
```

## 模拟器验证

```powershell
adb shell am start -n com.luoronghui.armory/com.luoronghui.armory.MainActivity
# 模拟系统分享
adb shell am start -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT "https://www.bilibili.com/video/BV1xx411c7mD" -n com.luoronghui.armory/com.luoronghui.armory.MainActivity
```

已在本机 `Medium_Phone_API_36.1`（x86_64）模拟器上跑通：冷/热启动分享自动解析；B 站视频解析 1080P 94.1 MB 并下载，完成后出现在公共目录 `Download/Armory/`，任务卡片显示保存位置；限速下载时 `dumpsys power` 可见 `PARTIAL_WAKE_LOCK 'Armory:download'`，结束自动释放；夸克分享链接可列出文件。