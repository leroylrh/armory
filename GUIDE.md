# 藏器 · Armory 使用与开发指南

> 应用功能与差异化介绍见 [README.md](README.md)，版本更新记录见 [CHANGELOG.md](CHANGELOG.md)。

## 产物与下载

发布包同时上传到 Gitee Releases 与 GitHub Releases，仓库不跟踪 `dist/`（已在 `.gitignore` 忽略）；本地 `dist/` 仅保留当前版本与各中位版本最后一个补丁版本。

| 文件 | 说明 |
| --- | --- |
| `dist\Armory-<版本>-x64.msi` | **Windows Installer 安装包**（WiX v5 + 中文安装向导，按机器安装，需管理员），「应用和功能」显示 `藏器 <版本>`，支持同 UpgradeCode 原地升级 |
| `dist\Armory-Setup-<版本>.exe` | Inno Setup 6.7 安装向导（LZMA2，简体中文，推荐）；按用户安装免管理员，提供桌面快捷方式 / 开机自启动选项，自带卸载 `unins000.exe` |
| `dist\Armory-<版本>-android.apk` | Android 通用包（含 `arm64-v8a` + `x86_64` 原生库） |
| `dist\Armory-<版本>-android-arm64-v8a.apk` | Android `arm64-v8a` 单独包（真机推荐） |
| `dist\Armory-<版本>-android-x86_64.apk` | Android `x86_64` 单独包（模拟器） |
| `installer.wxs` / `installer.iss` | WiX 与 Inno Setup 源文件（`assets\ChineseSimplified.isl` 为 Inno 中文语言文件） |
| `assets\catalog.json` | 清单数据（内置条目、检测规则、下载页与 GitHub 资产正则） |
| `assets\icon.ico / icon.png / icon_256.rgba` | 应用图标（`tools\make_icon.py` 生成：石墨黑底 + 7 枚模块拼成的字母 A + 中心琥珀金模块） |

发布页：

- Gitee Releases：<https://gitee.com/luoronghui/soft-manager/releases>
- GitHub Releases：<https://github.com/leroylrh/armory/releases>

## 发布新版本（让应用内「检查新版」可用）

一键脚本（`tools\package.ps1` + `tools\release.ps1` + `tools\publish_release.py`）：

```powershell
# 1) 在 CHANGELOG.md「更新记录」对应中位版本分组下补好「### v<版本>」小节（Release 的「更新说明」从这里提取）

# 2) 打包 Windows：同步版本号 → cargo build --release → WiX MSI → Inno Setup 安装向导
pwsh -File tools\package.ps1 -Version 1.18.12
# 打包 Android 三个 APK（arm64-v8a / x86_64 / 通用包）
pwsh -File crates\android\build-apk.ps1 -Release -Keystore <keystore> -KeystorePassword <password>

# 3) 发布：git 提交 → 打标签 v1.18.12 → 推送 main 与标签 → 创建/更新 Gitee 与 GitHub Release 并上传 MSI + Setup + 三个 APK
pwsh -File tools\release.ps1 -SkipPackage
# 也可以一步到位（打包 + 发布）：pwsh -File tools\release.ps1 -Version 1.18.12
# 只预览不产生副作用：pwsh -File tools\release.ps1 -DryRun
```

- **`tools\package.ps1`（打包）**
  - 不传 `-Version`：只校验 4 处版本号是否一致（`Cargo.toml` 的 `[workspace.package].version`、`crates\desktop\build.rs`、`installer.iss`、`installer.wxs`），不一致直接报错并列出差异；传 `-Version 1.18.12`：先自动同步这 4 处，再校验、编译、打包。
  - `-SkipBuild` 复用已编译的 `target\release\software-hub.exe` 只重打包；`-SkipMsi` / `-SkipSetup` 可只打其中一种。
  - 产物：`dist\Armory-<版本>-x64.msi`（WiX，按机器安装）与 `dist\Armory-Setup-<版本>.exe`（Inno Setup，按用户安装，推荐）；**不发布便携版**。结束时打印大小与 SHA256。
  - 自动定位工具：`cargo`（PATH 或 `%USERPROFILE%\.cargo\bin`）、`wix`（PATH 或 `%USERPROFILE%\.dotnet\tools`）、`ISCC.exe`（`%LOCALAPPDATA%\Programs\Inno Setup 6` 等）。目标文件被占用（如安装向导没关）时会明确提示。
- **`tools\release.ps1`（发布）**
  - 默认完整链路：打包 → `git add -A` → `git commit -m "release: v<版本>"` → 打带注释标签 `v<版本>` → 推送 `origin`（Gitee）与 `github`（GitHub）的分支和标签 → 调 `tools\publish_release.py --github` 在 Gitee 与 GitHub 创建/更新 Release 并上传 MSI、Setup 与三个 Android APK（幂等：同名 Release 复用、已有同名资产跳过）。
  - 常用参数：`-Version 1.18.12`（先同步版本号再打包发布）、`-Message "release: v1.18.12 · 说明"`、`-SkipPackage`（复用 dist 现有包）、`-SkipGit`（只打包上传）、`-SkipPublish`（只打包提交推送）、`-DryRun`（演练，不提交不推送不上传）、`-Yes`（跳过确认）。
  - Gitee 令牌优先级：`-Token` 参数 → 环境变量 `GITEE_TOKEN` → 应用「设置 → 项目仓库与更新」里保存的 Gitee 令牌 → 运行时输入（`gitee.com → 设置 → 安全设置 → 私人令牌`，勾选 `projects`）。GitHub 令牌优先级：`-GitHubToken` 参数 → 环境变量 `GITHUB_TOKEN` / `GH_TOKEN` → 本地令牌文件 → 应用设置里的 `github_token`（需要仓库 Contents 读写权限）。令牌缺失会在改动 git **之前**报错退出；若推送成功后上传失败，修复后运行 `pwsh -File tools\release.ps1 -SkipPackage -SkipGit` 只补上传。
  - 同一版本号不能二次发布：若标签 `v<版本>` 已存在且指向旧提交/工作区还有未提交改动，脚本会在动 git 前拒绝；请升级版本号，或先删除本地与远端同名标签再重发。
- 手动方式（不想用脚本时）：
  - 拼装与上传也可分开：`python tools\publish_release.py --dry-run` 预览，去掉 `--dry-run` 正式上传 Gitee；加 `--github` 同时发布 GitHub，`--github-only` 只发布 GitHub（版本号读自 `Cargo.toml`）。
  - 网页创建：在 Gitee / GitHub 仓库的 Releases 新建发行版，标签选 `v<版本>`，标题 `藏器 v<版本>`，上传 `dist\` 下对应版本的 5 个安装包（MSI / Setup / 三个 APK，单个 ≤ 100 MB）。
- 应用内验证：旧版本点「检查新版」→ 查 `releases/latest` → 弹「发现新版本」→「立即下载并安装」走多线程分块下载（`Payload::UrlDownload`）。
  - 应用按 `releases/latest` 取最新发行版，资产按 `.msi`（+6 分）> `Setup*.exe`（+5 分）> 其它 exe（+3 分）评分挑最合适的安装包；
  - 公开仓库匿名即可读取（60 次/小时/IP）；若仓库改为私有或触发限流，在 设置 → 项目仓库与更新 填 Gitee 私人令牌（`gitee.com` → 设置 → 私人令牌，只读 `projects` 即可）。

## 数据与配置

- 清单数据：编译时内嵌 `assets/catalog.json`（离线可用）。
- 用户数据目录：`%APPDATA%\SoftwareHub\`
  - `settings.json`：主题、并发、下载线程、镜像开关与列表、自动发现开关（`auto_discover`）、Gitee / GitHub 令牌、下载目录（`download_dir`）、失败重试次数（`retry_count`）、限速（`speed_limit_mbps`）、阻止休眠（`keep_awake`）、剪贴板检测（`clipboard_detect`）、同步目标与加密密码（`sync_*`）
  - `custom.json`：自定义条目、自定义分类（含「自动发现」）、`ignored`（删除过的自动发现条目 winget id，重新扫描不再加回）
  - `link_cache.json`：自动发现条目的链接查询缓存（winget ID → 主页 / GitHub 仓库，查询过的结果不再重复请求）
  - `sync_state.json`：数据同步状态（按同步目标隔离，记录每个条目上次同步的内容哈希与远端 ETag / 内容标记；参考 Joplin 的 `sync_items` + 每题一个条目文件的增量同步模型）
  - `sync_conflicts.json`：同步冲突归档（两边同时修改时保留远端为主，本机版本完整归档，最多 100 条）
- 数据导出 / 导入与同步（设置 → 同步与备份）：范围包括本地发现的应用（自动发现条目 + 忽略名单）、Komi Store 收藏、YunX 收藏、云盘账号与视频账号（B 站 / 小红书 / Pixiv）Cookie、GitHub / Gitee 密钥（`settings.json` 中的 `github_token` / `gitee_token`，只改对应字段不覆盖其它设置，清空令牌时以墓碑传播）。可导出为 `Armory-Sync-<时间戳>.json` 加密备份并合并导入；同步目标支持本地 / 同步盘文件夹、通用 WebDAV（Nextcloud / 坚果云 / ownCloud 等），以及已登录的云盘账号（夸克 / UC / 百度 / 阿里云盘 / 123 / 移动 / 迅雷 / 城通 / 光鸭；在网盘中创建同名同步文件夹，使用该平台主账号登录态，无需单独填 WebDAV 地址）。文件夹与 WebDAV 目标每个条目一个文件（`items/<id-hash>.json`）；云盘目标改为单文件打包同步（全量加密条目合并为内容寻址的 `pack-<hash>.json`，无变更零上传，旧版逐条目文件首次同步时自动读回并清理）。删除用墓碑传播，`.sync.lock`（云盘目标为 `armory-sync.lock`，异常退出 15 分钟自动过期）互斥，启动后与每 10 分钟自动增量同步。**所有导出备份与远端条目均加密**（参考 Joplin 端到端加密：AES-256-GCM，PBKDF2-HMAC-SHA256 + 随机盐派生密钥，每条目随机 nonce + AAD 绑定文件名，目标 `info.json` 保存盐与密码校验密文）；加密密码保存在本机 `settings.json`，其它设备需填写同一密码，密码错误会明确报错且不会改动数据；目标中若已有旧版明文条目会拒绝混合同步。
- 下载目录：默认 `%USERPROFILE%\Downloads\SoftwareHub\`（可在设置中修改，YunX 下载在其下 `YunX\`）
- 环境变量写回位置：`HKCU\Environment`（用户级，新开终端生效）

## 命令行参数（调试/自检）

```
software-hub.exe                         # 正常启动 GUI
software-hub.exe --selftest out.txt      # 无界面自检：清单解析 / winget 解析 / 全量扫描 / 环境检测
software-hub.exe --selftest out.txt --with-download   # 追加：镜像并发测速 / Release 查询 / 2MB 多线程下载测试
software-hub.exe --theme-light|--theme-dark|--view-env|--open-settings|--open-add|--open-jobs|--open-update   # 演示直达（不写配置；--open-update 启动即检查 Gitee 新版）
software-hub.exe --demo-jobs --shot=shots/jobs.png   # 演示任务日志（伪造运行中 / 已暂停 / 已完成 / 失败等任务，不执行、不联网）并截图
```

## 从源码构建

环境：Rust 1.100（`stable-x86_64-pc-windows-msvc`）+ MSVC 链接器（Visual Studio Build Tools）+ Inno Setup 6；打 MSI 还需 .NET SDK 8+ 与 WiX 5（`dotnet tool install --global wix`）。

```powershell
# 1) 生成/同步清单（可选，上一级工具目录）
D:\python\Python312\python.exe ..\软件管家\tools\build_catalog.py

# 2) 编译
cargo build --release -p software-hub

# 3) 打 MSI 安装包（WiX v5）
wix build installer.wxs -arch x64 -culture zh-CN -ext WixToolset.UI.wixext -o "dist\Armory-<版本>-x64.msi"

# 4) 打 Inno Setup 安装向导（简体中文）
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" installer.iss
# 产物: dist\Armory-Setup-<版本>.exe

# 5) 打 Android 三个 APK（需 Android SDK / NDK 与 JDK 17）
pwsh -File crates\android\build-apk.ps1 -Release -Keystore <keystore> -KeystorePassword <password>
```

> 版本号需同步修改 4 处：`Cargo.toml`（`[workspace.package].version`）、`crates\desktop\build.rs`（ProductVersion/FileVersion）、`installer.iss`（`MyAppVersion`/`VersionInfoVersion`）与 `installer.wxs`（`Package Version`，以及 `-o` 输出名）；运行期 `VERSION` 由 `armory-core` 从 `Cargo.toml` 自动派生，Android 版本号同样读取 `Cargo.toml`。直接运行 `pwsh -File tools\package.ps1 -Version 1.18.12` 即可自动同步并打包（见上方「发布新版本」）。`assets\ChineseSimplified.isl` 取自 Inno Setup 官方仓库 `jrsoftware/issrc` 的 `Files/Languages/ChineseSimplified.isl`。

## 代码结构

```
crates/core/         共享核心：清单与检测、下载器与镜像、网盘 / YunX 解析、Komi Store、同步加密（armory-core）
crates/desktop/      Windows 桌面端：egui 界面、任务队列、托盘、自更新、WebView2 登录（software-hub）
crates/android/      Android 客户端：原生 Java View 界面 + Rust JNI 桥接（armory-android）
assets/              清单数据、图标、安装向导图片与截图
tools/               打包与发布脚本（package.ps1 / release.ps1 / publish_release.py）
```

## 已知限制

- 部分 winget 条目带空格/未知版本（`Unknown`）的 ARP 注册表来源行，解析时按 winget 输出列启发式识别；命中清单的条目均为正常 winget ID。
- GitHub 镜像速度因网络环境而异，界面「测速」结果仅供参考；下载时以实测排序为准并自动回退直连。
- winget 安装器需要管理员的包会弹出 UAC 或在无交互下失败，任务日志会给出退出码说明。
