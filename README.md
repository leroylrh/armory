# 藏器 · Armory

> 原「软件管家 / Software Hub」，自 v1.18.0 起更名为 **藏器 · Armory** —— 君子藏器于身，待时而动。

## 为什么做这个应用

平时管理 Windows 软件，通常要同时开着几类工具：

- **Komi Store**：擅长逛 GitHub 上的好用工具，但只负责「发现与下载」；
- **云析 YunX-Desktop**：擅长解析网盘与视频链接、多线程下载，但不了解你电脑装了哪些软件；
- **winget / 系统设置**：能装软件，却缺少直观的清单、更新提示与下载加速。

结果是**三套界面、三套下载器、三份下载目录**：看到好软件 → 下载 → 安装 → 更新要来回切换；Komi Store 装完的软件不会进入本机清单，Release 资产要自己挑安装包，网盘 / 视频 Cookie 要自己从浏览器复制，英文 README 读起来也有门槛。

**藏器 · Armory** 就是为把这条链路接起来而做的：

- **一个应用，四个工作区**：本机软件、Komi Store、SKILLS（GitHub）仓库、YunX 下载同处一个窗口，剪贴板识别链接、解析、下载、安装、更新全部收进统一任务队列；
- **一套下载内核**：多线程分片 + 断点续传 + 9 个 GitHub 镜像自动测速，网盘上传 / 下载、视频直链、Release 资产共用；
- **安装闭环**：Komi Store 下载安装自动记入「本机软件」；已装软件检查更新时优先解析官方安装包并走多线程下载、校验 SHA256 后静默安装，失败回退 `winget upgrade`；
- **省掉手工步骤**：云盘 / 视频账号内嵌网页登录自动抓 Cookie，剪贴板分享链接自动弹出提示浮窗，GitHub README 去噪并支持翻译预览；
- **跨端与数据归自己**：Windows 与 Android 共享同一套核心能力，收藏、Cookie、自动发现清单与 GitHub / Gitee 密钥可在本机 / 同步盘 / WebDAV / 已登录云盘之间端到端加密同步与备份。

## 和其他工具的区别

| 能力 | 单独用 Komi Store / 云析 YunX | 藏器 · Armory |
| --- | --- | --- |
| 下载能力 | 各自一套下载器，目录与进度分散 | 统一多线程分片、断点续传、镜像测速与持久化任务队列 |
| 数据同步 | 换机需要重新配置 | 加密导出 / 导入与文件夹 / WebDAV / 云盘多端增量同步 |

**客户端形态**：

- **Windows 桌面端**：**Rust + egui/eframe** 原生实现（单 exe），支持 **明 / 暗 / 跟随系统** 外观与 **简洁黑白（灰阶 + 琥珀提示）** 配色。
- **Android 客户端**：原生 Android 界面 + 共享 Rust 核心（`minSdk 28` / `targetSdk 33`，支持 Android 9 及以上），与桌面端功能对齐；提供 `arm64-v8a` 真机包、`x86_64` 模拟器包与含双 ABI 的通用包。

> **源码仓库**：<https://gitee.com/luoronghui/soft-manager> （Gitee，已开源，`main` 分支）
>
> **下载安装包**：<https://gitee.com/luoronghui/soft-manager/releases> （每个中位版本只保留最后一个补丁版本）
>
> **版本更新记录**：[CHANGELOG.md](CHANGELOG.md)

![藏器 · Armory 主界面](assets/screenshots/main-light.png)

## 功能一览

| 模块 | 说明 |
| --- | --- |
| 本机软件 | Windows 已安装软件清单与一键安装 / 更新 / 卸载：278 条内置清单 + 自动发现（自动补全主页 / GitHub 链接）；更新前解析官方安装包并走 YunX 多线程分片下载、校验 SHA256 后静默安装，失败自动回退 `winget upgrade` |
| Komi Store | GitHub 应用发现、分类 / 排行榜 / 关键词搜索、应用详情与 Release / README 预览、资产选择与下载安装；发现流 / 排行榜顺序对齐原版后台，列表缓存、切页恢复滚动位置与触底自动加载 |
| SKILLS（GitHub）仓库 | 以 Komi Store 为模板的独立顶栏页签（桌面端 / Android）：发现、排行榜（趋势 / 新发布 / 热门）、关键词搜索、仓库详情与 README、收藏 / 星标 / 仓库；查询类型固定为 GitHub `topic:agent-skills`，不显示应用平台筛选，改用 SKILLS 专属分类（全部 / 编程开发 / 智能体 / MCP 工具 / 设计创意 / 影音创作 / 写作内容 / 数据研究 / 安全审计 / 办公效率 / 金融商业），发现 / 排行榜 / 搜索均叠加分类词；详情页仅展示仓库信息与 README，不提供下载 / 安装与 Release 资产，不走应用后台索引与内置软件兜底 |
| YunX 下载 | 解析 B 站 / 抖音 / 快手 / 微博 / AcFun / 小红书 / Pixiv 视频与图文、GitHub / 直链 / 网盘分享；多线程分片断点续传；13 个云盘平台账号、网页登录抓 Cookie、网盘浏览 / 上传 / 下载 / 分享管理 |
| Android 客户端 | 原生界面，本机软件、Komi Store、SKILLS 仓库、YunX 下载、设置、任务日志与桌面端能力对齐；支持主题切换、同步与备份、分享 / 打开链接冷热启动直达解析、后台下载保活并保存到系统公共「下载」目录 |
| 同步与备份 | 本地发现应用、Komi Store / YunX 收藏、云盘与视频账号 Cookie、GitHub / Gitee 密钥加密导出 / 导入；支持本地 / 同步盘文件夹、WebDAV 与已登录云盘（夸克 / UC / 百度 / 阿里云盘 / 123 / 移动 / 迅雷 / 城通 / 光鸭）多端增量同步（AES-256-GCM 端到端加密） |
| 清单与检测 | 内置 `assets/catalog.json`（**278 条**：语言运行时 / IDE / 版本控制 / 数据库 / 网络远程 / 办公通讯 / 浏览器 / AI / 效率工具 / 影音 / 系统运行库，新增 150 条主流软件，winget ID 均经 `winget show` 校验并带官网 / GitHub 链接），运行时重新检测：winget 列表 → 注册表 `match` 正则 → 注册表宽松匹配 → `path` 目录存在 / PATH 命中 |
| 重新扫描 · 自动发现 | 每次重新扫描（启动时、点「重新扫描」、任务完成后）后，把 **未被内置清单认领** 的本机额外软件自动加入清单，分类「自动发现」，标记 `auto:true` 写回 `%APPDATA%\SoftwareHub\custom.json`。两个来源：① `winget list` 行（Id 形如 `Publisher.Package`，过滤 ARP 残渣/反斜杠脏名/更新补丁，如 Inno Setup、VC++ 各版本 Redistributable、UI.Xaml 运行时、Windows SDK…，其中部分还能直接「更新到 x.y.z」）；② 注册表卸载项（`registry_apps()` 里未被清单认领、winget list 也没有同名行的独立应用，过滤更新补丁、`SystemComponent=1` 驱动/运行时子组件、名称含驱动/Driver 的条目、`Steam App <id>` 游戏项；生成的条目用 `match_re` 精确匹配 DisplayName 检测已安装，版本 / 图标 / 安装目录 / 卸载命令都走注册表字段，没有 winget Id）。**自动发现条目自动补主页与 GitHub 链接**：注册表条目取卸载项的 `URLInfoAbout` / `HelpLink` / `URLUpdateInfo`；winget 条目由后台线程执行 `winget show` 读取主页 / 发布服务器 / 发行说明链接，GitHub 仓库从这些链接中提取，或在 GitHub 仓库搜索里保守匹配（仓库名与软件名归一化后一致且 star ≥ 1000），结果缓存到 `link_cache.json`，限流 / 网络临时失败下次扫描重试；两个链接都有时卡片上同时给出「主页 ↗」「GitHub ↗」按钮；已新增的不会重复；自动发现条目卸载后重新扫描不到会自动移除、被内置条目接管的旧自动发现条目会自动清理（不再与内置卡片重复）；删除的自动发现条目记入 `ignored`（winget 条目用 winget Id，注册表条目用条目 Id `auto-arp-*`）不再加回；设置页可关闭该功能 |
| 分类与筛选 | 左侧：全部软件 / 可更新 / 已安装 / 待安装（可选）/ 环境配置 + 12 个分类；顶部实时搜索（名称、winget ID、描述） |
| 一键操作 | 「一键更新 (N)」「一键安装缺失 (N)」按任务队列批量下发；单卡片支持 安装 / 更新 / 修复安装（`--force`）/ 官网 / GitHub / 加速下载 / 环境变量；本机软件「更新」先用 `winget show` 解析官方安装包地址、SHA256 与安装器类型，再走 **YunX 多线程分片 + 断点续传**下载（自动镜像测速）并校验 SHA256 后静默安装，解析失败、安装器类型不支持或下载/安装失败时自动回退 `winget upgrade`；已安装条目（内置 / 自定义 / 自动发现）提供 **打开目录**（在资源管理器中打开安装目录）与 **卸载**（确认后默认交给 Windows 系统卸载程序 / 系统「安装的应用」页面处理；设置里可开启「任务卸载」改为由任务队列执行 `winget uninstall`，失败自动改用注册表 `UninstallString` / 安装目录里的卸载程序），未安装的自定义条目才提供「删除」 |
| GitHub 链接 + 加速 | 109 个条目附 GitHub 仓库链接；其中 22 个带 Release 资产正则，点「加速下载 / 多线程下载新版」→ 查最新 Release → 候选通道并发测速 → **多线程分块下载** → 自动启动安装器或打开下载目录 |
| 多线程下载器（参考 YunX） | `Range` 预探测大小 → 分块（块大小 = 总大小 / (线程数×8)，下限 256 KB，上限 64 块）→ 每块独立写入（`seek_write` 偏移写）→ 失败自动**换下一个镜像通道重试**（每块最多 4 次）→ 写入进度原子累加并支持**取消** → 服务器忽略 Range 时**回退整文件流式下载** → 完成校验大小；分片进度写入 `<文件>.shxmeta`，取消 / 失败后再次下载自动断点续传 |
| 网站视频解析与下载（移植 YunX） | 在「YunX 下载 → 解析下载」粘贴 B 站 / 抖音 / 快手 / 微博 / AcFun / 小红书 / Pixiv 分享链接（支持整段分享文案与短链自动展开）→ 展示标题、作者、封面、视频/图集媒体列表 → 单项或「全部下载」；普通视频直链走 Range 分片断点续传，AcFun HLS 分片自动选最高码率合并保存为 `.ts`；剪贴板浮窗与解析页建议条同样识别视频链接；「视频账号」可配置 B 站 / 小红书 / Pixiv Cookie 以获取 1080P / 登录内容 |
| GitHub 镜像加速（参考 YunX） | 预置镜像前缀：`gh-proxy.org`、`v4.gh-proxy.org`、`v6.gh-proxy.org`、`cdn.gh-proxy.org`、`axisnow.gh-proxy.org`、`ghproxy.net`、`gh-proxy.com`、`mirror.ghproxy.com`、`ghfast.top`；下载前并发探测（最多等 4.5 s，按速度排序），失败通道自动降级，直连兜底；设置页可增删镜像并「测速」查看每个镜像的延迟/速度 |
| Release 查询兜底 | 优先 GitHub API（`/releases/latest`），若被限流（HTTP 403）或失败 → 解析 `releases/latest` 跳转 + `released/expanded_assets` HTML 页面获取资产链接，不依赖 API |
| 任务队列 | 8 个常驻 worker 线程 + 可配置并发上限（1~8，默认 2）；实时日志（winget / cmd 输出逐行流式）、进度条、速度/剩余量、失败原因提示；任务完成后自动重新扫描环境。任务日志面板：**打开下载目录**、**全部暂停 / 全部开始**（逐任务也可暂停 / 开始 / 取消 / 重试，下载暂停保留 `.shxmeta` 进度，点「开始」断点续传）、已完成下载可**打开 / 打开所在目录**、**删除**任务（带文件的任务可选「仅移除记录」或「删除记录和文件」）。任务记录（状态、日志、进度、任务内容）持久化到 `%APPDATA%\SoftwareHub\jobs.json`：提交 / 暂停 / 继续 / 删除 / 完成时即时落盘，运行中每 2 秒刷新进度；**重启后自动恢复任务队列**——已完成 / 失败 / 取消 / 暂停的记录原样保留，上次退出时仍在排队或进行中的任务恢复为「已暂停」，点「继续」即可重跑或从 `.shxmeta` 断点续传（不会在启动时静默重跑）；网盘上传（含窗口拖入、Ctrl+V 粘贴资源管理器里复制的文件）按文件进入任务队列，卡片实时显示上传百分比、已传 / 总大小、速度与剩余时间，可逐文件暂停 / 取消 / 重试，完成后自动刷新所在网盘目录 |
| 环境配置 | 8 个检查项（`JAVA_HOME`/`MAVEN_HOME`/`PYTHON_HOME`/`NODE_HOME`/`ANDROID_SDK_ROOT`/`DOTNET_ROOT`/`GOROOT`/`CARGO_HOME` + PATH 条目），一键修复单项或全部：只写缺失/不一致的变量到 `HKCU\Environment`，PATH 以原样 `%VAR%` 形式追加（`REG_EXPAND_SZ`），不重复、不破坏原有顺序 |
| 新增条目 | 弹窗填写 名称 / 分类（可选新建分类）/ winget ID / 自定义安装命令 / GitHub 仓库 / 资产正则 / 下载页 / 检测路径 / 简介，可勾选「保存后立即安装」；保存到 `%APPDATA%\SoftwareHub\custom.json`，自动进入清单并参与检测 |
| 主题 | Swiss Minimal 简洁风：浅色「简洁白」`#F7F7F5 / #171717`，深色「简洁黑」`#0E0E0D / #F5F5F2`；纯黑白灰阶，仅「可更新 / 警告」使用琥珀（浅 `#92400E` / 深 `#FBBF24`）；字体 Segoe UI + 微软雅黑，分类色统一中性；跟随系统每 1.2 s 读取注册表 `AppsUseLightTheme` 自动切换；**同时写入 egui 的 light/dark 两个样式槽**，保证弹窗、输入框、下拉框、滑块样式一致。界面去冗余：统计数字只在侧栏出现一次，批量按钮随筛选上下文显示，设置说明收进悬停提示 |
| 项目仓库与自更新 | 设置 →「项目与更新」：一键打开 Gitee 仓库 / 发布页 / 源码链接（`https://gitee.com/luoronghui/soft-manager`）。「检查 Gitee Release 新版」在后台线程依次查询：① Gitee v5 API `releases/latest` → ② API `tags`（只打了标签没发 Release 时给出提示）→ ③ `git ls-remote --tags`（复用本机 git 凭据兜底）。发现新版时弹出「发现新版本」窗口：展示版本号 / 发布时间 / 更新说明 / 推荐资产（优先 `.msi`，其次 `Setup*.exe`），点「立即下载并安装」走多线程分块下载（`Payload::UrlDownload`，下载前预检登录页 HTML），完成后自动启动安装程序；Gitee 私人令牌（可选，仅存于本机 `settings.json`）用于 API 限流或仓库转为私有的情况 |
| 安装包 | ① **MSI 安装包**（WiX v5，按机器安装到 `Program Files\SoftwareHub`，写入「应用和功能」卸载项、所有用户开始菜单 + 公共桌面快捷方式，安装/卸载走标准 `msiexec`，需 UAC 提权）；② **Inno Setup 安装包**（简体中文向导，按用户安装免管理员，可选桌面图标/开机启动，自带卸载 `unins000.exe`） |

## 产物与下载

发布包只上传 Gitee Releases，仓库不跟踪 `dist/`（已在 `.gitignore` 忽略）；本地 `dist/` 仅保留当前版本与各中位版本最后一个补丁版本。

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

## 发布新版本（让应用内「检查新版」可用）

一键脚本（推荐，`tools\package.ps1` + `tools\release.ps1`）：

```powershell
# 1) 在 CHANGELOG.md「更新记录」对应中位版本分组下补好「### v<版本>」小节（Release 的「更新说明」从这里提取）

# 2) 打包 Windows：同步版本号 → cargo build --release → WiX MSI → Inno Setup 安装向导
pwsh -File tools\package.ps1 -Version 1.18.12
# 打包 Android 三个 APK（arm64-v8a / x86_64 / 通用包）
pwsh -File crates\android\build-apk.ps1 -Release -Keystore <keystore> -KeystorePassword <password>

# 3) 发布：git 提交 → 打标签 v1.18.12 → 推送 main 与标签 → 创建/更新 Gitee Release 并上传 MSI + Setup + 三个 APK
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
  - 默认完整链路：打包 → `git add -A` → `git commit -m "release: v<版本>"` → 打带注释标签 `v<版本>` → `git push origin <分支>` 与标签 → 调 `tools\publish_release.py` 创建/更新 Gitee Release 并上传 MSI、Setup 与三个 Android APK（幂等：同名 Release 复用、已有同名资产跳过）。
  - 常用参数：`-Version 1.18.12`（先同步版本号再打包发布）、`-Message "release: v1.18.12 · 说明"`、`-SkipPackage`（复用 dist 现有包）、`-SkipGit`（只打包上传）、`-SkipPublish`（只打包提交推送）、`-DryRun`（演练，不提交不推送不上传）、`-Yes`（跳过确认）。
  - Gitee 令牌优先级：`-Token` 参数 → 环境变量 `GITEE_TOKEN` → 应用「设置 → 项目仓库与更新」里保存的 Gitee 令牌 → 运行时输入（`gitee.com → 设置 → 安全设置 → 私人令牌`，勾选 `projects`）。令牌缺失会在改动 git **之前**报错退出；若推送成功后上传失败，修复后运行 `pwsh -File tools\release.ps1 -SkipPackage -SkipGit` 只补上传。
  - 同一版本号不能二次发布：若标签 `v<版本>` 已存在且指向旧提交/工作区还有未提交改动，脚本会在动 git 前拒绝；请升级版本号，或先删除本地与远端同名标签再重发。
- 手动方式（不想用脚本时）：
  - 拼装与上传也可分开：`python tools\publish_release.py --dry-run` 预览，去掉 `--dry-run` 正式上传（版本号读自 `Cargo.toml`）。
  - 网页创建：Gitee 仓库 → 发行版 → 新建发行版，标签选 `v1.18.12`，标题 `藏器 v1.18.12`，上传 `dist\` 下对应版本的 5 个安装包（MSI / Setup / 三个 APK，单个 ≤ 100 MB）。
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
- 数据导出 / 导入与同步（设置 → 同步与备份）：范围包括本地发现的应用（自动发现条目 + 忽略名单）、Komi Store 收藏、YunX 收藏、云盘账号与视频账号（B 站 / 小红书 / Pixiv）Cookie、GitHub / Gitee 密钥（`settings.json` 中的 `github_token` / `gitee_token`，只改对应字段不覆盖其它设置，清空令牌时以墓碑传播）。可导出为 `Armory-Sync-<时间戳>.json` 加密备份并合并导入；同步目标支持本地 / 同步盘文件夹、通用 WebDAV（Nextcloud / 坚果云 / ownCloud 等），以及已登录的云盘账号（夸克 / UC / 百度 / 阿里云盘 / 123 / 移动 / 迅雷 / 城通 / 光鸭；在网盘中创建同名同步文件夹，使用该平台主账号登录态，无需单独填 WebDAV 地址），每个条目一个文件（`items/<id-hash>.json`）、删除用墓碑传播、`.sync.lock`（云盘目标为 `armory-sync.lock`）互斥、启动后与每 10 分钟自动增量同步。**所有导出备份与远端条目均加密**（参考 Joplin 端到端加密：AES-256-GCM，PBKDF2-HMAC-SHA256 + 随机盐派生密钥，每条目随机 nonce + AAD 绑定文件名，目标 `info.json` 保存盐与密码校验密文）；加密密码保存在本机 `settings.json`，其它设备需填写同一密码，密码错误会明确报错且不会改动数据；目标中若已有旧版明文条目会拒绝混合同步。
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

## 更新记录

完整版本更新记录见 [CHANGELOG.md](CHANGELOG.md)。
