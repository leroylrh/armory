# Armory Android（藏器 · 移动端）

复用 `crates/core`（`armory-core`）的纯逻辑，UI 用 eframe/egui（NativeActivity + glow）。
包名 `com.luoronghui.armory`，应用名「藏器」，`minSdk 28` / `targetSdk 33`（Android 9 及以上）。

## 功能（与桌面端一致，仅做竖屏自适应）

- **顶栏**：本机软件 / Komi Store / YunX 下载 三个页签，右上角任务日志按钮与版本号
- **本机软件**（`src/local.rs`）：
  - 通过 PackageManager 扫描已安装的可启动应用（名称 / 包名 / 版本 / 系统应用标记），保存到 `android_apps.json`
  - 自动发现主页 / GitHub：扫描时离线解析应用与 Activity 的 manifest meta-data 链接候选；仍缺失的非系统应用由后台线程查询 GitHub（先按 `com.github.owner.repo` 包名校验，再按应用名 / 包名保守搜索，匹配需软件名一致或仓库与包名对应且 star 数达标），搜索请求按登录态限流串行执行，限流自动退避重试、网络失败暂停并可在重新扫描时续查；结果写回 `android_apps.json`，不覆盖用户手动编辑的链接
  - 概览（全部软件 / 已安装 / 待安装（可选））与分类（用户应用 / 系统应用）筛选、搜索、重新扫描
  - 每张卡片：打开、应用信息、主页 ↗、GitHub ↗（仅存在真实链接时显示）、编辑链接（手动保存后不再被自动覆盖）
  - 跨端同步按平台命名空间隔离：Android 条目使用 `app:android:<package>` / `ignore:android:<id>`，与 Windows 的 `app:<id>` / `ignore:<id>` 各自独立同步、互不覆盖（自动发现标记等本地字段不参与同步）
- **Komi Store**：
  - 发现 / 排行榜、平台与分类筛选、搜索（回车确认 / 刷新）、分页加载
  - 仓库详情与 README、Release 资产选择与推荐 APK 下载、系统安装器调起
  - 我的：已安装列表（可复制完整路径、移除记录）、收藏、GitHub 星标 / 仓库（未登录时提示，与桌面端一致）
- **YunX 工作区**（`src/yunx.rs`）：
  - 解析下载：粘贴分享文本或直链，解析 B 站 / 抖音 / 快手 / 小红书 / 微博 / AcFun / Pixiv 视频与图文、GitHub / 直链、网盘分享；我的收藏（解析 / 打开 / 删除）
  - 云盘账号：13 个云盘平台账号卡片（夸克 / UC / 百度 / 阿里云盘 / 天翼 / 城通 / 123 / 115 / 迅雷 / 移动 / 蓝奏 / 光鸭 / WebDAV），支持网页登录（内嵌 `WebLoginActivity` WebView 自动抓 Cookie）、账号密码登录（123 / 蓝奏 / 城通 / WebDAV）、手动 Cookie / 手动凭证（与桌面端一致，暂时隐藏入口）；多账号、主账号 / 子账号、改名、退出、多账号「并列展开」独立卡片、空间容量与登录态校验
  - 视频账号：B 站 / 小红书 / Pixiv 与云盘账号共用卡片与登录流程（网页登录自动获取 Cookie）
  - 网盘浏览：目录进出与面包屑、当前目录搜索筛选（匹配数 / 清除）、新建文件夹、重命名、移动到、分享、删除、多选批量下载 / 删除 / 移动、排序（名称 / 大小升序降序）、复制名称；文件预览（系统默认程序打开，与桌面端同源 `drive::preview_kind` / `drive_preview_fetch`）；上传文件（`FilePickerActivity` 系统文件选择器多选 → 后台 `drive::drive_upload` 队列，面板显示进度 / 速度 / 取消，完成后自动刷新）
  - 分享浏览：公开分享匿名列目录（未登录仅可浏览；下载直链与转存需登录）、转存到我的网盘、分享内下载
  - 所有下载任务统一进入底部「任务日志」：进度 / 速度、取消 / 移除，完成后发布到公共目录
- **分享接收**：系统分享面板（文本 / 链接）与「打开方式」直达，冷启动和热启动（`singleTask` + `onNewIntent`）都能自动解析并跳到 YunX 解析下载
- **后台保活**：下载线程持有 `PARTIAL_WAKE_LOCK`（标签 `Armory:download`，引用计数），任务结束释放
- **保存到公共目录**：下载完成后通过 MediaStore 发布到系统「下载」目录 `Download/Armory/<文件名>`（Android 16 自动回退 `_display_name` 列），成功后删除应用目录中的临时副本；Android 9（API 28）没有 `MediaStore.Downloads`，改由 `LegacyDownloads` 直接写公共 `Download/Armory`（需存储权限，未授权时降级写应用私有目录），文件打开 / APK 安装统一走 `ArmoryFilesProvider` 提供的 `content://` URI
- **面板与提示**：底部任务日志面板可收起 / 展开；异步操作结果用顶部悬浮提示条展示，任意滚动位置可见
- 内嵌 Noto Sans SC 中文字体（`assets/NotoSansSC-Regular.otf`，SIL OFL 1.1）
- 数据目录：应用私有 `files/armory`；临时下载目录：`Android/data/com.luoronghui.armory/files/Download/SoftwareHub`（免存储权限）

## 目录

- `src/lib.rs`：crate 入口，导出 `core`、`VERSION` 与平台能力（`publish_to_downloads` / `wakelock_*` / 网页登录 JNI，非 Android 为空实现）
- `src/local.rs`：本机软件页（已安装应用列表、主页 / GitHub 跳转、链接编辑、卸载确认）
- `src/ui.rs`：移动端主界面与 Komi Store 页（跨平台可编译，桌面可跑预览）
- `src/yunx.rs`：YunX 工作区（解析下载 / 收藏 / 云盘账号 / 网盘浏览 / 分享浏览 / 弹窗与下载构造）
- `src/android.rs`：`#[no_mangle] android_main`，仅 `target_os = "android"` 编译
- `src/share.rs`：JNI 读取 `ACTION_SEND` / `ACTION_VIEW`，轮询热启动 Intent
- `src/sys.rs`：JNI 封装 WakeLock、MediaStore 公共下载目录发布（含预览缓存 `Download/Armory/Preview`）、打开链接 / 打开 content:// 文件 / 复制文本、WebView 登录桥接、系统文件选择器桥接
- `java/com/luoronghui/armory/MainActivity.java`：继承 `NativeActivity`，`onNewIntent` 时 `setIntent`；提供 PackageManager 能力（应用列表 / 应用与 Activity meta-data 链接候选 / 打开 / 应用信息 / 卸载 Intent）
- `src/linkdiscover.rs`：本机软件主页 / GitHub 自动发现后台线程（GitHub 限流退避、失败暂停、结果经 channel 交回 UI 线程写回）
- `java/com/luoronghui/armory/WebLoginActivity.java`：网页登录用的 WebView 窗口（捕获 Cookie / localStorage 脚本）
- `java/com/luoronghui/armory/FilePickerActivity.java`：网盘上传用的系统文件选择器（ACTION_OPEN_DOCUMENT 多选 → 拷贝到应用缓存 `upload_pick/` → 回传路径）
- `AndroidManifest.xml` / `res/`：清单、图标、权限（INTERNET / WAKE_LOCK / REQUEST_INSTALL_PACKAGES / QUERY_ALL_PACKAGES）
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
# 一键：启动模拟器（已在运行则复用）→ 等待开机 → 安装 APK → 打开藏器
pwsh crates/android/run-emulator.ps1
# 常用参数：-Build（先重新打包）、-Release（用 Release 版 APK）、-SkipInstall（只拉起 App）、-Avd <名称>
pwsh crates/android/run-emulator.ps1 -Build

adb shell am start -n com.luoronghui.armory/com.luoronghui.armory.MainActivity
# 模拟系统分享
adb shell am start -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT "https://www.bilibili.com/video/BV1xx411c7mD" -n com.luoronghui.armory/com.luoronghui.armory.MainActivity
```

已在本机 `Medium_Phone_API_36.1`（x86_64）模拟器上跑通：冷/热启动分享自动解析；B 站视频解析并下载、直链下载，完成后出现在公共目录 `Download/Armory/`；限速下载时 `dumpsys power` 可见 `PARTIAL_WAKE_LOCK 'Armory:download'`，结束自动释放；Komi Store 发现 / 搜索 / 详情 / 推荐 APK 下载与安装器调起、已安装记录；YunX 解析下载（视频 / 直链 / 夸克分享列目录与子目录）、收藏、账号保存与退出、账号详情与账号密码弹窗、网页登录窗口（`WebLoginActivity`）打开与取消、网盘浏览与错误重试、任务日志长标题省略；主线 v1.23.0 对齐项：统一云盘 / 视频账号卡片与精简文案、WebDAV 四字段连接弹窗与账号详情服务器地址、多账号并列展开卡片、网盘当前目录搜索筛选、文件预览（系统默认程序）、系统文件选择器上传与上传进度面板（均在本地临时 WebDAV 服务上端到端验证）；本机软件页扫描 23 个已安装应用，打开 / 应用信息 / 卸载确认弹窗 / 编辑链接弹窗 / 主页跳转均验证通过；自动发现链接（安装 Shizuku 后自动补全 `github.com/RikkaApps/Shizuku` 主页与 GitHub 按钮并跳转正确）验证通过。