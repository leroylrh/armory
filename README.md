# 藏器 · Armory（Rust 桌面版）

> 原「软件管家 / Software Hub」，自 v1.18.0 起更名为 **藏器 · Armory** —— 君子藏器于身，待时而动。
本地 Windows 软件环境清单 + 可视化安装/更新台，使用 **Rust + egui/eframe** 原生实现（单 exe，约 8 MB），
支持 **明 / 暗 / 跟随系统** 三种外观 + **简洁黑白（单色灰阶 + 琥珀提示）** 配色，内置 **多线程分块下载器** 与 **GitHub 镜像加速**
（实现思路参考本机已安装的「云析 YunX-Desktop」）。

> **源码仓库**：<https://gitee.com/luoronghui/soft-manager> （Gitee，已开源，`main` 分支）
>
> **下载安装包**：<https://gitee.com/luoronghui/soft-manager/releases> （每个中位版本只保留最后一个补丁版本）

![藏器 · Armory 主界面](assets/screenshots/main-light.png)

## 功能一览

| 模块 | 说明 |
| --- | --- |
| 清单与检测 | 内置 `assets/catalog.json`（**278 条**：语言运行时 / IDE / 版本控制 / 数据库 / 网络远程 / 办公通讯 / 浏览器 / AI / 效率工具 / 影音 / 系统运行库，新增 150 条主流软件，winget ID 均经 `winget show` 校验并带官网 / GitHub 链接），运行时重新检测：winget 列表 → 注册表 `match` 正则 → 注册表宽松匹配 → `path` 目录存在 / PATH 命中 |
| 重新扫描 · 自动发现 | 每次重新扫描（启动时、点「重新扫描」、任务完成后）后，把 **未被内置清单认领** 的本机额外软件自动加入清单，分类「自动发现」，标记 `auto:true` 写回 `%APPDATA%\SoftwareHub\custom.json`。两个来源：① `winget list` 行（Id 形如 `Publisher.Package`，过滤 ARP 残渣/反斜杠脏名/更新补丁，如 Inno Setup、VC++ 各版本 Redistributable、UI.Xaml 运行时、Windows SDK…，其中部分还能直接「更新到 x.y.z」）；② 注册表卸载项（`registry_apps()` 里未被清单认领、winget list 也没有同名行的独立应用，过滤更新补丁、`SystemComponent=1` 驱动/运行时子组件、名称含驱动/Driver 的条目、`Steam App <id>` 游戏项；生成的条目用 `match_re` 精确匹配 DisplayName 检测已安装，版本 / 图标 / 安装目录 / 卸载命令都走注册表字段，没有 winget Id）。**自动发现条目自动补主页与 GitHub 链接**：注册表条目取卸载项的 `URLInfoAbout` / `HelpLink` / `URLUpdateInfo`；winget 条目由后台线程执行 `winget show` 读取主页 / 发布服务器 / 发行说明链接，GitHub 仓库从这些链接中提取，或在 GitHub 仓库搜索里保守匹配（仓库名与软件名归一化后一致且 star ≥ 1000），结果缓存到 `link_cache.json`，限流 / 网络临时失败下次扫描重试；两个链接都有时卡片上同时给出「主页 ↗」「GitHub ↗」按钮；已新增的不会重复；自动发现条目卸载后重新扫描不到会自动移除、被内置条目接管的旧自动发现条目会自动清理（不再与内置卡片重复）；删除的自动发现条目记入 `ignored`（winget 条目用 winget Id，注册表条目用条目 Id `auto-arp-*`）不再加回；设置页可关闭该功能 |
| 分类与筛选 | 左侧：全部软件 / 可更新 / 已安装 / 待安装（可选）/ 环境配置 + 12 个分类；顶部实时搜索（名称、winget ID、描述） |
| 一键操作 | 「一键更新 (N)」「一键安装缺失 (N)」按任务队列批量下发；单卡片支持 安装 / 更新 / 修复安装（`--force`）/ 官网 / GitHub / 加速下载 / 环境变量；已安装条目（内置 / 自定义 / 自动发现）提供 **打开目录**（在资源管理器中打开安装目录）与 **卸载**（确认后默认交给 Windows 系统卸载程序 / 系统「安装的应用」页面处理；设置里可开启「任务卸载」改为由任务队列执行 `winget uninstall`，失败自动改用注册表 `UninstallString` / 安装目录里的卸载程序），未安装的自定义条目才提供「删除」 |
| GitHub 链接 + 加速 | 109 个条目附 GitHub 仓库链接；其中 22 个带 Release 资产正则，点「加速下载 / 多线程下载新版」→ 查最新 Release → 候选通道并发测速 → **多线程分块下载** → 自动启动安装器或打开下载目录 |
| 多线程下载器（参考 YunX） | `Range` 预探测大小 → 分块（块大小 = 总大小 / (线程数×8)，下限 256 KB，上限 64 块）→ 每块独立写入（`seek_write` 偏移写）→ 失败自动**换下一个镜像通道重试**（每块最多 4 次）→ 写入进度原子累加并支持**取消** → 服务器忽略 Range 时**回退整文件流式下载** → 完成校验大小；分片进度写入 `<文件>.shxmeta`，取消 / 失败后再次下载自动断点续传 |
| 网站视频解析与下载（移植 YunX） | 在「YunX 下载 → 解析下载」粘贴 B 站 / 抖音 / 快手 / 微博 / AcFun / 小红书 / Pixiv 分享链接（支持整段分享文案与短链自动展开）→ 展示标题、作者、封面、视频/图集媒体列表 → 单项或「全部下载」；普通视频直链走 Range 分片断点续传，AcFun HLS 分片自动选最高码率合并保存为 `.ts`；剪贴板浮窗与解析页建议条同样识别视频链接；「视频账号」可配置 B 站 / 小红书 / Pixiv Cookie 以获取 1080P / 登录内容 |
| GitHub 镜像加速（参考 YunX） | 预置镜像前缀：`gh-proxy.org`、`v4.gh-proxy.org`、`v6.gh-proxy.org`、`cdn.gh-proxy.org`、`axisnow.gh-proxy.org`、`ghproxy.net`、`gh-proxy.com`、`mirror.ghproxy.com`、`ghfast.top`；下载前并发探测（最多等 4.5 s，按速度排序），失败通道自动降级，直连兜底；设置页可增删镜像并「测速」查看每个镜像的延迟/速度 |
| Release 查询兜底 | 优先 GitHub API（`/releases/latest`），若被限流（HTTP 403）或失败 → 解析 `releases/latest` 跳转 + `released/expanded_assets` HTML 页面获取资产链接，不依赖 API |
| 任务队列 | 8 个常驻 worker 线程 + 可配置并发上限（1~8，默认 2）；实时日志（winget / cmd 输出逐行流式）、进度条、速度/剩余量、失败原因提示；任务完成后自动重新扫描环境。任务日志面板：**打开下载目录**、**全部暂停 / 全部开始**（逐任务也可暂停 / 开始 / 取消 / 重试，下载暂停保留 `.shxmeta` 进度，点「开始」断点续传）、已完成下载可**打开 / 打开所在目录**、**删除**任务（带文件的任务可选「仅移除记录」或「删除记录和文件」） |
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
| `installer.wxs` / `installer.iss` | WiX 与 Inno Setup 源文件（`assets\ChineseSimplified.isl` 为 Inno 中文语言文件） |
| `assets\catalog.json` | 清单数据（内置条目、检测规则、下载页与 GitHub 资产正则） |
| `assets\icon.ico / icon.png / icon_256.rgba` | 应用图标（`tools\make_icon.py` 生成：石墨黑底 + 7 枚模块拼成的字母 A + 中心琥珀金模块） |

## 发布新版本（让应用内「检查新版」可用）

一键脚本（推荐，`tools\package.ps1` + `tools\release.ps1`）：

```powershell
# 1) 在 README「更新记录」对应中位版本分组下补好「### v<版本>」小节（Release 的「更新说明」从这里提取）

# 2) 打包：同步版本号 → cargo build --release → WiX MSI → Inno Setup 安装向导
pwsh -File tools\package.ps1 -Version 1.18.12

# 3) 发布：git 提交 → 打标签 v1.18.12 → 推送 main 与标签 → 创建/更新 Gitee Release 并上传 MSI + Setup
pwsh -File tools\release.ps1 -SkipPackage
# 也可以一步到位（打包 + 发布）：pwsh -File tools\release.ps1 -Version 1.18.12
# 只预览不产生副作用：pwsh -File tools\release.ps1 -DryRun
```

- **`tools\package.ps1`（打包）**
  - 不传 `-Version`：只校验 5 处版本号是否一致（`Cargo.toml`、`build.rs`、`src\ui.rs` 的 `VERSION`、`installer.iss`、`installer.wxs`），不一致直接报错并列出差异；传 `-Version 1.18.12`：先自动同步这 5 处，再校验、编译、打包。
  - `-SkipBuild` 复用已编译的 `target\release\software-hub.exe` 只重打包；`-SkipMsi` / `-SkipSetup` 可只打其中一种。
  - 产物：`dist\Armory-<版本>-x64.msi`（WiX，按机器安装）与 `dist\Armory-Setup-<版本>.exe`（Inno Setup，按用户安装，推荐）；**不发布便携版**。结束时打印大小与 SHA256。
  - 自动定位工具：`cargo`（PATH 或 `%USERPROFILE%\.cargo\bin`）、`wix`（PATH 或 `%USERPROFILE%\.dotnet\tools`）、`ISCC.exe`（`%LOCALAPPDATA%\Programs\Inno Setup 6` 等）。目标文件被占用（如安装向导没关）时会明确提示。
- **`tools\release.ps1`（发布）**
  - 默认完整链路：打包 → `git add -A` → `git commit -m "release: v<版本>"` → 打带注释标签 `v<版本>` → `git push origin <分支>` 与标签 → 调 `tools\publish_release.py` 创建/更新 Gitee Release 并上传 `dist\Armory-<版本>-x64.msi` 与 `dist\Armory-Setup-<版本>.exe`（幂等：同名 Release 复用、已有同名资产跳过）。
  - 常用参数：`-Version 1.18.12`（先同步版本号再打包发布）、`-Message "release: v1.18.12 · 说明"`、`-SkipPackage`（复用 dist 现有包）、`-SkipGit`（只打包上传）、`-SkipPublish`（只打包提交推送）、`-DryRun`（演练，不提交不推送不上传）、`-Yes`（跳过确认）。
  - Gitee 令牌优先级：`-Token` 参数 → 环境变量 `GITEE_TOKEN` → 应用「设置 → 项目仓库与更新」里保存的 Gitee 令牌 → 运行时输入（`gitee.com → 设置 → 安全设置 → 私人令牌`，勾选 `projects`）。令牌缺失会在改动 git **之前**报错退出；若推送成功后上传失败，修复后运行 `pwsh -File tools\release.ps1 -SkipPackage -SkipGit` 只补上传。
  - 同一版本号不能二次发布：若标签 `v<版本>` 已存在且指向旧提交/工作区还有未提交改动，脚本会在动 git 前拒绝；请升级版本号，或先删除本地与远端同名标签再重发。
- 手动方式（不想用脚本时）：
  - 拼装与上传也可分开：`python tools\publish_release.py --dry-run` 预览，去掉 `--dry-run` 正式上传（版本号读自 `Cargo.toml`）。
  - 网页创建：Gitee 仓库 → 发行版 → 新建发行版，标签选 `v1.18.12`，标题 `藏器 v1.18.12`，上传 `dist\` 下对应版本的 MSI 与 Setup（单个 ≤ 100 MB）。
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
- 数据导出 / 导入与同步（设置 → 同步与备份）：范围包括本地发现的应用（自动发现条目 + 忽略名单）、Komi Store 收藏、YunX 收藏、云盘账号与视频账号（B 站 / 小红书 / Pixiv）Cookie。可导出为 `Armory-Sync-<时间戳>.json` 加密备份并合并导入；同步目标支持本地 / 同步盘文件夹与通用 WebDAV（Nextcloud / 坚果云 / ownCloud 等），每个条目一个文件（`items/<id-hash>.json`）、删除用墓碑传播、`.sync.lock` 互斥、启动后与每 10 分钟自动增量同步。**所有导出备份与远端条目均加密**（参考 Joplin 端到端加密：AES-256-GCM，PBKDF2-HMAC-SHA256 + 随机盐派生密钥，每条目随机 nonce + AAD 绑定文件名，目标 `info.json` 保存盐与密码校验密文）；加密密码保存在本机 `settings.json`，其它设备需填写同一密码，密码错误会明确报错且不会改动数据；目标中若已有旧版明文条目会拒绝混合同步。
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
cargo build --release

# 3) 打 MSI 安装包（WiX v5）
wix build installer.wxs -arch x64 -o "dist\Armory-1.3.0-x64.msi"

# 4) 打 Inno Setup 安装向导（简体中文）
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" installer.iss
# 产物: dist\Armory-Setup-1.3.0.exe
```

> 版本号需同步修改 5 处：`Cargo.toml`、`build.rs`（ProductVersion/FileVersion）、`src\ui.rs`（`VERSION`）、`installer.iss`（`MyAppVersion`/`VersionInfoVersion`）与 `installer.wxs`（`Package Version`，以及 `-o` 输出名）——直接运行 `pwsh -File tools\package.ps1 -Version 1.18.12` 即可自动同步并打包（见上方「发布新版本」）。`assets\ChineseSimplified.isl` 取自 Inno Setup 官方仓库 `jrsoftware/issrc` 的 `Files/Languages/ChineseSimplified.isl`。

## 代码结构

```
src/main.rs      入口、窗口配置、--selftest 自检
src/model.rs     数据模型（Entry / EnvItem / Catalog / Settings …）
src/state.rs     winget list 解析、注册表扫描、PATH/目录检测、环境变量体检与修复
src/download.rs  多线程分块下载器、镜像测速/排序、GitHub Release 查询（API + 页面兜底）
src/jobs.rs      任务队列（worker 池、并发闸门、winget/cmd 流式日志、取消、下载任务）
src/theme.rs     浅色/深色调色板、系统主题读取、egui 样式写入（light+dark 双槽）
src/selfupdate.rs 项目仓库常量、Gitee Release/Tags API 查询、git 标签兜底、版本号比较、发布资产挑选
src/ui.rs        全部界面（侧栏、顶栏、卡片网格、环境配置、任务面板、新增条目、设置、发现新版本、Toast）
src/util.rs      时间/字节格式化、路径归一化等小工具
```

## 已知限制

- 部分 winget 条目带空格/未知版本（`Unknown`）的 ARP 注册表来源行，解析时按 winget 输出列启发式识别；命中清单的条目均为正常 winget ID。
- GitHub 镜像速度因网络环境而异，界面「测速」结果仅供参考；下载时以实测排序为准并自动回退直连。
- winget 安装器需要管理员的包会弹出 UAC 或在无交互下失败，任务日志会给出退出码说明。

## 更新记录

> 按中位版本（`x.Y.z` 的 `Y`）分组，组内新版本在前。

## v1.23.x

### v1.23.0 云盘分享解析全平台接入、云盘与账号界面优化

- **分享链接解析全覆盖**：在原有夸克、UC、123、百度、115、迅雷基础上，接入阿里云盘、移动云盘 139、天翼云盘、蓝奏云、光鸭云盘、城通网盘分享解析，并兼容 115cdn 域名；WebDAV 给出无公开分享的提示
- **云盘能力增强**：新增文件上传（支持拖入）、当前目录搜索、文件卡片两行信息与统一图标、可预览文件增加预览按钮；多账号支持并列独立展示（开关移入「更多」），同步后按账号身份合并去重；WebDAV 支持自定义名称与服务器自动识别；去掉「打开网页」按钮
- **账号流程统一**：视频账号复用云盘账号的卡片、登录与 Cookie 流程；去掉云盘卡片冗余的登录状态/能力徽章；暂时隐藏手动 Cookie / 手动凭证入口（代码保留）
- **界面文案精简**：登录弹窗与账号说明去掉啰嗦文字，界面只保留必要的标题、标签、占位符和短按钮

## v1.22.x

### v1.22.1 内置主流软件清单扩充至 278 条、自动发现条目补全主页与 GitHub 链接

- **内置清单新增 150 条主流软件**（128 → 278 条），覆盖语言运行时（Python 3.13 / 3.11、Temurin / Microsoft OpenJDK 17 / 21、.NET SDK 8 / 9、Bun、Deno、pnpm、Yarn、CMake、Ninja）、IDE（JetBrains 全家桶：IDEA Community、PyCharm、WebStorm、GoLand、CLion、Rider、DataGrip、Fleet；Sublime Text、Zed、Neovim、VS 2022 生成工具、VS Code Insiders）、版本控制（GitHub CLI、GitKraken、Sourcetree、Git LFS）、数据库（PostgreSQL 16 / 17、MongoDB Server / Compass、MySQL Workbench、pgAdmin、Redis Insight、Another Redis Desktop Manager、TablePlus、Podman Desktop）、网络远程（WireGuard、RustDesk、ToDesk、AnyDesk、TeamViewer、ZeroTier、FlClash、FileZilla、WinSCP、MobaXterm、Tabby、Nmap、Watt Toolkit、ngrok）、办公通讯（企业微信、飞书、QQ、腾讯会议、微信输入法、Obsidian、Notion、LibreOffice、印象笔记、有道云笔记、小狼毫、draw.io、XMind、Telegram、Discord、Zoom、Slack、Thunderbird、Bitwarden）、浏览器（Brave、Opera、Vivaldi、Arc、QQ 浏览器、360 安全 / 极速浏览器）、AI（Ollama、Claude、Cherry Studio、Chatbox、LM Studio、Jan、Windsurf、腾讯元宝、Kimi）、效率工具（Snipaste、ShareX、PixPin、Bandizip、NanaZip、qBittorrent、Free Download Manager、Motrix、IDM、迅雷、Flow Launcher、Listary、uTools、AutoHotkey、Sysinternals、CPU-Z、GPU-Z、HWiNFO、CrystalDiskInfo / Mark、Geek / Revo Uninstaller、TreeSize、Rufus、Ventoy、TranslucentTB、EarTrumpet、CopyQ、火绒、腾讯电脑管家）、影音（VLC、PotPlayer、OBS Studio、Audacity、Blender、DaVinci Resolve、GIMP、Krita、Inkscape、HandBrake、Shotcut、foobar2000、网易云音乐、QQ 音乐、Spotify、哔哩哔哩、抖音、Epic、WeGame、Battle.net、EA app、Ubisoft Connect、米哈游启动器、Godot）、系统运行库（.NET 桌面运行时 9 / 10、ASP.NET Core 运行时 8 / 9、WebView2 运行时）；所有 winget ID 均经 `winget show` 实测校验，并带官网与可用的 GitHub 仓库链接
- **条目匹配更准确**：短中文名（2–3 字，如「微信」「抖音」）只认完全一致或后接版本号，不再把「微信输入法」「抖音安全组件」误认成已安装；同厂商系列共用关键字（`server` / `mongodb` / `postgresql` / `intellijidea` / `pycharm` / `thunder` / `connect` / `draw`）不再参与宽松匹配，避免社区版 / 专业版、Server / Compass 等互相误认
- **自动发现条目自动补全主页与 GitHub 链接**：注册表条目取卸载项的 `URLInfoAbout` / `HelpLink` / `URLUpdateInfo`；winget 条目由后台线程执行 `winget show` 读取主页、发布服务器、发行说明链接（兼容中英文标签与全角冒号），GitHub 仓库从链接中提取或按名称在 GitHub 搜索里保守匹配（仓库名归一化一致且 star ≥ 1000）；查询结果缓存到 `link_cache.json`，限流 / 网络临时失败不写缓存、下次扫描重试
- **清理重复卡片**：内置清单扩充后，旧版扫描入库、现已被内置条目认领（同 winget ID / 同产品家族 / 名称或规则匹配）的自动发现条目会在启动和重新扫描时自动移除，不再出现「内置卡 + 自动发现卡」两张

### v1.22.0 加密同步与备份、密码显示切换、WebDAV 兼容修复

- **同步与备份**（设置 → 同步与备份）：支持导出 / 导入备份，以及通过文件夹 / 同步盘或通用 WebDAV 多端增量同步；范围包括本地发现的应用与忽略名单、Komi Store 收藏、YunX 收藏、云盘 / 视频账号 Cookie
- **端到端加密**：导出备份与远端条目均使用 AES-256-GCM 加密（PBKDF2-HMAC-SHA256 + 随机盐派生密钥，每条目随机 nonce + AAD 绑定文件名，目标 `info.json` 仅存盐与密码校验密文）；密码错误会明确报错且不改动数据
- **密码显示切换**：加密密码与 WebDAV 应用密码输入框右侧新增眼睛按钮，可切换显示 / 隐藏密码
- **WebDAV 兼容修复**：`MKCOL` 后用 `PROPFIND` 校验目录是否真实存在，对禁止根目录新建文件夹的 NAS 给出明确提示；修复测试连接成功时无可见提示的问题
- **界面精简与对齐**：设置页文案精简，详细说明收进悬停提示；范围统计改为左右两列对齐；同步 / 测试连接结果固定在同步按钮下方显示

## v1.21.x

### v1.21.30 Komi Store 我的新增「星标」「仓库」

- **侧栏「我的」新增「星标」**：读取当前 GitHub 账号已 Star 的仓库，按 Star 时间倒序展示卡片，点击进入仓库详情
- **侧栏「我的」新增「仓库」**：读取当前 GitHub 账号可访问的仓库（个人 / 协作 / 组织），按最近更新倒序展示
- **未登录提示**：未填写 GitHub 令牌时侧栏显示「未登录」；点击「星标 / 仓库」弹出提示，页面内也提供「去填写令牌」按钮直达「设置 → Komi 商店」
- 两个列表均支持分页「加载更多」，令牌无效 / 过期时给出明确错误提示
- 「收藏」与新增的两个列表共用卡片网格，简介自动翻译与仓库图标能力一致

### v1.21.29 本机软件卡片高度统一、无操作条目补充「编辑」按钮

- **每张卡片都保留底部操作区**：未安装且没有配置 winget ID / 安装命令 / 下载页的条目，不再出现空白无按钮卡片，统一显示「编辑」按钮（点击可直接补充安装方式）
- **卡片高度一致**：底部按钮区固定存在，卡片不再因缺少按钮而比同排卡片矮一截
- 夸克 / UC 账号卡片容量显示修复（v1.21.28）一并包含在本版本中

### v1.21.28 修复夸克/UC 账号卡片不显示空间容量

- **根因**：夸克 / UC 的容量接口地址把 `/1/clouddrive` 重复拼接成了 `/1/clouddrive/1/clouddrive/member`，请求返回 404 后被静默忽略，导致卡片只显示昵称、不显示容量进度条
- **修复**：改为 `{api}/member?...`，夸克 / UC 账号卡片恢复显示已用 / 总容量与占比
- **迅雷失效提示**：迅雷接口返回 HTTP 401（登录态 / 刷新令牌已过期）时判定为登录态失效并提示重新网页登录，不再静默无容量
- 百度、123、115、139 容量接口未受影响

### v1.21.27 卸载确认弹窗、默认交给系统卸载、新增「任务卸载」开关

- **所有已安装条目都有「打开目录」与「卸载」**：不再只给自定义 / 自动发现条目，内置清单里已安装的应用同样提供；未安装的自定义条目仍保留只删清单的「删除」
- **卸载确认弹窗**：点「卸载」先弹出确认，写明将使用的系统卸载命令或任务卸载方式，确认后才执行，取消 / Esc 不卸载
- **卸载默认交给 Windows 系统**：用 `ShellExecuteEx`（runas）调起注册表交互式 `UninstallString` / 安装目录里的卸载程序（MSI 的 `/I` 自动转 `/X`），由系统完成 UAC 提权与卸载向导；系统卸载程序退出后自动重新扫描。找不到系统卸载入口时打开 Windows「安装的应用 / 应用和功能」页面
- **设置 → 本机扫描新增「任务卸载」开关（默认关闭）**：开启后才由本应用任务队列执行卸载——优先 `winget uninstall`，失败自动改用注册表卸载命令 / 安装目录里的卸载程序

### v1.21.26 已安装条目改为打开目录 + 卸载，去掉粉色危险按钮

- **已安装条目不再提供「删除」**：改为「打开目录」（资源管理器打开安装目录）与「卸载」（`winget uninstall --id <id> -e`）；未安装的自定义条目仍可删除
- **卸载备选方案**：winget 卸载失败或没有 winget ID 时，自动改用注册表 `UninstallString` / `QuietUninstallString`（MSI 的 `/I` 自动转 `/X`）或安装目录里的卸载程序（`unins000.exe` / `uninstall.exe` / `uninst.exe` 等）
- **卸载后自动移除**：任务结束后重新扫描，扫描不到的自动发现条目自动从清单移除，不再残留「未安装」卡片
- **去掉粉色**：删除 / 卸载 / 还原 / 取消任务等危险按钮与错误标签改为黑白灰中性样式 + 语义色文字，与主题色一致；约定写入 `agent.md`

### v1.21.25 提示条样式优化、仅出错时提示、卡片同时显示本机与最新版本

- **提示条样式优化**：底部居中浮层按文案自适应宽度（上限 460px），不再被压成窄条折行；中性浮层卡片 + 语义圆点，带淡入上浮 / 淡出，最多同屏 4 条
- **修复重复提示**：暂停操作不再点击时弹一次、任务事件又弹一次；「全部暂停」只保留汇总提示；相同文案刷新计时不堆叠
- **只在出错时提示**：成功 / 完成 / 已开始 / 已复制等 Ok / Info 提示不再弹出，只保留校验不通过（Warn）与失败（Err）
- **卡片同时显示本机与最新版本**：已安装条目信息行显示 `本机 vX · 最新 vY`，winget 报告有可用更新时与「可更新」一致，无更新时最新即当前版本

### v1.21.24 修复设置界面鼠标滑动偶发单帧花屏（浅色主题）

- 现象：浅色（白色）主题下，在设置弹窗里鼠标在控件之间来回滑动时，界面偶发闪出一帧整块深灰（60fps 桌面复制录屏实测 46 秒 19 次，单帧 RGB(9,9,9)；鼠标静止、或只在窗口外滑动时一次都不出现）
- 原因：鼠标每个 `WM_MOUSEMOVE` 都会触发一次完整重绘 + `SwapBuffers`，窗口化 OpenGL 在 DWM 合成下 vsync 不生效，实测帧率可达 110~200 帧/秒（超过 143Hz 屏幕刷新率）；帧提交过密时偶发某一帧客户区被呈成不完整的表面（深色主题底色接近所以看不出来，白色主题下最显眼）
- 修复 ①（`src/winmenu.rs`）：窗口过程里把 `WM_PAINT` 重绘限速到 ≤ 60fps —— 离上一帧不足 16.7ms 时先在消息处理里补睡到点再画（效果等同 vsync 阻塞，不吞消息、不破坏 eframe 事件循环）；鼠标高速滑动时进程 CPU 从约 0.79 核降到 0.30 核
- 修复 ②（`src/ui.rs`）：清屏色从 eframe 默认的半透明深灰 `rgba(12,12,12,180)` 改为不透明的主题背景色（浅色 `#F7F7F5` / 深色 `#0E0E0D`），即使某帧只呈上了清屏内容，也只会是与背景同色的画面，不再是深灰黑块

### v1.21.23 下载完成不再自动打开下载目录

- 网盘 / YunX 下载完成后不再自动弹出资源管理器（单文件、文件夹批量下载、HLS 视频、直链 / GitHub 资产下载均取消自动打开目录）
- 仅下载模式与普通文件下载仍会在任务结果与日志里显示保存路径；.exe / .msi 安装包下载完成后保持原有启动安装逻辑
- 需要打开目录时仍可用任务卡片上的打开目录按钮或「打开文件夹」

### v1.21.22 修复夸克/UC 下载直链 23018（大文件大小限制）报错

- **改用夸克 PC 客户端 UA 请求直链接口**：`file/download` 对客户端身份放行更大的文件，降低网页 UA 触发 23018 的概率；下载请求头同步使用客户端 UA
- **遇到 23018 自动换通道重试一次**：改用 `drive.quark.cn` 网页端域名 + 网页 UA 再取一次直链，取到则正常下载
- **正确解析 HTTP 400 里的 JSON 业务码**：不再把原始 `HTTP 400：{"code":23018,...}` 直接抛给用户；仍无法获取直链时给出可读提示“该文件超过当前账号的直链下载大小上限（23018），请用夸克官方客户端 / 网页下载或开通 SVIP 后重试”
- 文件夹批量下载出错时，错误提示会带上具体文件名

### v1.21.21 网盘行下载按钮移出「更多」菜单

- 文件 / 文件夹行右侧恢复独立的「下载」按钮（文件夹悬停提示下载整个文件夹并保留目录结构），不再折叠进「更多」
- 「更多」菜单与右键菜单只保留 进入（文件夹）/ 重命名 / 移动到… / 分享 / 复制名称 / 多选 / 删除

### v1.21.20 网盘文件行交互对齐 YunX：默认非多选 + 行尾「更多」菜单

- **默认不再多选**：文件/文件夹行去掉常驻复选框与一排操作按钮，工具栏默认只显示「多选」入口；单击文件夹进入、双击文件下载，列表恢复清爽的浏览态
- **多选模式**：点工具栏「多选」或行菜单「多选」进入；进入后行前出现复选框、整行单击勾选，工具栏切换为「✓ 多选 / 全选 / 下载所选 / 删除所选 / 移动到… / 已选 N 项」，Esc 退出多选，Ctrl+A 全选、Delete 删除所选
- **行尾「更多」菜单**：删除、重命名、移动到…、分享 统一收进行尾「更多」下拉菜单（右键菜单同步），另含 进入 / 下载（文件夹为下载文件夹）/ 复制名称 / 多选；删除项标红
- **移动到…**：新增目标目录选择弹窗（面包屑 + 子文件夹列表 + 「移动到此处（N 项）」，禁止移入所选文件夹自身/子目录），支持单个与多选批量移动；已接入百度网盘、夸克 / UC 网盘（其他平台给出明确提示）
- **分享**：行菜单点「分享」直接创建链接并弹出结果窗，支持「复制链接」「复制分享文案」；百度网盘自动生成 4 位提取码（7 天有效），夸克网盘走创建→轮询任务→获取分享链接流程（UC 暂未接入）

### v1.21.19 网盘支持下载文件夹（含子目录）

- **入口**：网盘文件列表中文件夹行新增「下载」按钮（悬停提示下载整个文件夹）；右键菜单新增「下载文件夹」；勾选文件夹后顶部「下载所选」也可一起下载，按钮会显示「X 个文件 + Y 个文件夹」
- **递归枚举**：新增 `drive::drive_walk_files` 按目录树递归列出文件夹内全部文件（层级上限 32 层，单个子目录失败不影响其它文件）；`drive::sanitize_component` 清理 Windows 非法字符 / 路径分隔符 / 保留设备名，防止云端名称破坏本地目录
- **按原目录结构保存**：文件保存到 `<下载根目录>\SoftwareHub\YunX\<文件夹>\<子目录>\<文件名>`；下载任务自动创建父目录，文件夹批量下载时各任务不再各自弹资源管理器，全部提交后统一打开一次顶层文件夹并汇总提示文件数
- **失败处理**：部分文件获取直链失败时汇总提示首个错误及失败数量，不影响其余文件继续下载；空文件夹给出明确提示

### v1.21.18 优化 YunX 网盘界面交互

- **「返回账号列表」迁到标题栏左侧**：从网盘内容卡片右上角移到顶栏标题「YunX 下载 · {平台}」左侧，贴近标题；同时顶栏标题去掉冗余的「网盘」后缀，悬停提示 Esc 快捷键
- **账号卡片点击直接进网盘**：云盘账号页已登录且支持网盘浏览的卡片，点击左侧图标/信息区域即可直接进入对应平台网盘；悬停有手型光标、提示文案和强调边框；右侧按钮（更多 / 进入网盘 / 去登录）保持原有行为
- **文件列表整行交互**：整行悬停/选中高亮，单击整行勾选或取消；双击文件夹进入、双击文件直接下载；右键菜单支持 进入/下载、重命名、复制名称、删除；空态与读取失败给出明确提示与下一步操作
- **顶部工具栏补齐**：显示已选数量；全选按钮动态切换「全选 / 取消全选」，下载/删除所选随选中态启用并在有选中时把删除标为危险操作；新增排序循环按钮（名称 ↑ / 名称 ↓ / 大小 ↓ / 大小 ↑，文件夹始终置顶）；读取失败错误条右侧增加「重试」按钮
- **键盘快捷键**：Esc / Backspace 返回上一级（根目录下 Esc 返回账号列表），F5 刷新，Ctrl+A 全选，Delete 删除所选（弹出确认）

### v1.21.17 修复百度网盘「列目录失败（errno=-6）」

- **原因**：网页登录刚完成时抓到的凭据只有 passport 域下发的 `BDUSS` / `STOKEN` 等 Cookie，`pan.baidu.com` 自己的会话 Cookie（`PANPSC` 等）需要访问一次 `pan.baidu.com` 走 SSO 302 跳转链后由 `Set-Cookie` 下发；缺少它时 `/api/list`、`/api/create` 等接口一律返回 `errno=-6`（同时 `gettemplatevariable` 也取不到 `bdstoken`）
- **修复**：新增 `baidu_bootstrap`，按浏览器路径手动跟随百度自家 302 跳转并收集 `Set-Cookie`（忽略过期删除指令），补齐后回写保存；百度网盘列目录/下载/新建/重命名/删除前自动检测，缺 `PANPSC` 时补一次。`bdstoken` 改为兼容多种返回结构并能从 `loginStatus` 的 `login_info.bdstoken` 兜底获取；新增 `yunx::update_credential` 用于持久化更新主账号凭证
- **实测**：用本机已保存的百度账号验证，补齐后凭据 1469→1873 字节，根目录成功列出 14 项

### v1.21.16 修复百度网盘网页登录（微信登录跳浏览器 / 误判登录态失效）

- **微信登录跳默认浏览器**：网页登录窗口把 `window.open` / `target=_blank` 弹窗一律交给系统默认浏览器打开，微信扫码等第三方登录完成后 Cookie 只落在系统浏览器里，内嵌 WebView2 永远抓不到。现改为 http(s) 弹窗由 WebView2 自行开子窗口（与主窗口共享临时配置目录、Cookie 与 `window.opener`），仅拦截非 http(s) 协议
- **误判登录态失效**：百度网盘账号校验原先只认 `gettemplatevariable` 里 `result.username` 一种结构，接口返回数组或结构变化时即使 `errno=0` 也会被判成失效。现做兼容解析（对象 / `[{key,value}]` / `[{username}]` / `login_info`），`errno=0` 即视为有效，取不到用户名不判失效，并以网页端同款 `loginStatus` 接口复核与补全昵称

### v1.21.15 修复退出网盘账号后仍显示「已登录」

- **原因**：旧版 `pan_login.json` 的兼容字段 `cookies` / `quark_cookie` 在启动迁移时只复制进 `accounts` 未清空，退出某平台最后一个账号时 `remove_account` 只删了 `accounts` 行，`get()` / `logged_in()` 回退读到残留的旧 Cookie，界面卡片继续显示「已登录」；而内存态已按账号表同步为空，点「进入网盘」又提示「还没有登录」
- **修复**：迁移完成后清空旧版兼容字段；退出最后一个账号时同时清掉该平台的兼容字段与夸克旧字段；内存 Cookie 缓存改为按「账号表 ∪ 兼容字段」同步，保证界面状态与运行时判断一致，并补充对应单测

### v1.21.14 修复迅雷云盘网页登录捕捉不到 Cookie

- **原因**：网页登录注入脚本读取 localStorage 时把迅雷网页端 clientId 写成了 `Qxp0kJBXWhwaTpB6`（字母顺序笔误），实际为 `Xqp0kJBXWhwaTpB6`（与接口签名用 clientId 一致），`credentials_*` / `captcha_*` 键永远取不到，登录完成后轮询始终返回空
- **修复**：注入脚本改读 `credentials_Xqp0kJBXWhwaTpB6`（多账号时先读 `@<current_sub>`，不存在回退主键，再兜底遍历所有 `credentials_` 键），验证码键同步改对；账号页手动兜底提示的键名同步修正，并新增单测锁定脚本 clientId 与接口一致

### v1.21.13 修复 Release / README 正文出现窄列问题

- **原因**：正文内层 `ScrollArea::vertical()` 默认横向 `auto_shrink = true`，翻译后的中文行较短时，滚动区宽度会收缩到内容宽度，导致正文只占左半列、滚动条停在中间、右侧大片空白
- **修复**：Release 与 README 正文滚动区改为 `.auto_shrink([false, true])`，宽度始终撑满卡片，仅高度按 360px 内滚动；正文不再出现两列观感
- 验证截图：`shots/v1223-komi-bodies-fullwidth.png`

### v1.21.12 修复 Release / README 正文框被压扁

- **根因**：正文区嵌套在外层详情滚动区里，`ScrollArea.max_height(360)` 只设了上限，实际高度会被外层当前剩余可视高度压缩，滚到页面下方时正文框只剩一百来像素
- **修复**：Release 与 README 正文区同时设置 `max_height(360).min_scrolled_height(360)`，固定至少 360px 高，不再随外层滚动位置变矮；README 与最新 Release 高度保持一致
- 验证截图：`shots/v1222-komi-bodies-height.png`

### v1.21.11 README 高度与最新 Release 保持一致

- **README 正文高度改为与「最新 Release」正文一致**：固定最大高度 360px 内滚动（同为 `ScrollArea::vertical().max_height(360.0)`），长 README 在该区域内滚动查看
- 验证截图：`shots/v1221-komi-readme-height.png`

### v1.21.10 Komi Store README 高度修复

- **README 取消 520px 内层滚动高度限制**：不再嵌套滚动框，内容完整展开，由仓库详情页外层滚动区统一滚动，长 README 也能一路顺畅阅读
- 验证截图：`shots/v1220-komi-readme.png`

### v1.21.9 进度条单独一行、进度说明显示在进度条下方

- **进度条独立占一整行并撑满卡片宽度**，不再与大小/速度/剩余时间挤在同一行
- **进度文字移到进度条下方**：显示 `20.0 MB / 46.0 MB · 12.9 MB/s · 剩余 3秒`（暂停显示已下载/总大小，安装任务显示已运行时长，失败显示错误原因）
- 有进度的任务卡片为「标题 / 进度条 / 进度说明 / 按钮」四行；无进度的完成、排队、失败任务保持「标题 / 信息 / 按钮」三行；底部按钮仍等宽撑满整行
- 验证截图：`shots/v1219-jobs-bar-row.png`

### v1.21.8 任务卡片固定三行、底部按钮撑满整行

- **所有任务卡片固定三行**：① 标题 + 右上角状态；② 进度条（含大小 / 速度 / 剩余时间或已运行时长）或结果 / 错误 / 并发信息；③ 仅操作按钮，不再把信息与按钮混在同一行
- **按钮行等宽撑满卡片宽度**：按按钮数量平分整行（间距 6px），如 `暂停 / 取消 / 日志`、`打开 / 目录 / 删除 / 日志`、`继续 / 删除 / 日志`、`重试 / 删除 / 日志`，整行铺满无空白
- **运行中速度信息并入进度行**：显示 `20.0 MB / 46.0 MB · 13.2 MB/s · 剩余 2秒`，进度条按文字实际宽度自适应剩余空间；失败任务的错误原因显示在第二行（悬停看全文）
- 验证截图：`shots/v1218-jobs-3rows-fill.png`

### v1.21.7 任务卡片布局重新规划

- **统一规则：有进度条 = 三行，无进度条 = 两行**。顶部固定为「状态圆点 + 标题 + 右上角状态」，底部操作按钮永远靠右，信息区靠左，不再出现大块空白行
- **三行卡片（运行中 / 已暂停 / 有进度失败或取消）**：① 标题 + 右上角状态（下载中 43% / 已暂停 60%）；② 进度条 + 右侧已下载 / 总大小；③ 左侧速度·剩余时间或错误原因 + 右侧操作按钮
- **两行卡片（已完成 / 排队中 / 无进度失败或取消）**：① 标题 + 右上角状态；② 左侧结果信息（已完成显示 `5.4 MB · 平均 4.5 MB/s`，排队显示并发上限，失败显示错误原因）+ 右侧操作按钮
- **标题超长时始终悬停显示完整标题**（有保存路径时一并显示），避免右上角状态挤压后看不到全名
- 验证截图：`shots/v1217-jobs-layout.png`

### v1.21.6 任务状态移到右上角、完成后显示平均速度

- **状态统一显示在卡片右上角**：排队中 / 下载中 43% / 进行中 / 已暂停 60% / 已完成 / 失败 / 已取消；第三行左侧不再重复状态词
- **暂停卡片去掉说明文字**：不再显示「已暂停 · 进度已保留…」一类描述，暂停任务主按钮由「开始」改为「继续」
- **下载完成去掉进度条**：完成后第二行只显示文件大小与平均下载速度（如 `5.4 MB · 平均 4.5 MB/s`），并冻结结束时刻避免速度随时间衰减；无进度的已完成任务仍显示总用时
- 验证截图：`shots/v1216-jobs-status.png`

### v1.21.5 任务卡片精简为三行

- **固定三行结构**：每个任务卡片只保留 3 行——① 状态圆点 + 标题（右侧仅显示百分比）；② 进度条 + 右侧大小 / 已运行时长；③ 左侧状态摘要 + 右侧操作按钮（日志开关并入这一行）
- **去掉冗余元素**：不再显示单独的「进行中 / 执行中」状态 pill、创建 / 结束时间行、保存路径行（悬停标题可看完整保存路径）、重复百分比与「已下载」字样；进行中安装任务只显示 `已运行 1时18分59秒`，不再重复「正在执行」
- **日志按需展开**：默认折叠（包括失败任务），点第三行「日志(N)」在卡片下方展开，再点收起；日志按钮仍为黑白配色
- **按钮精简**：任务卡片按钮统一黑白配色，已完成任务的「打开所在目录」缩为「目录」以适配单行；失败 / 暂停 / 完成摘要合并进第三行左侧并自动省略，悬停可看全文
- 验证截图：`shots/v1215-jobs-3lines.png`

### v1.21.4 任务队列按钮黑白配色

- 任务队列内所有按钮统一为黑白中性色：主操作（开始 / 重试 / 打开 / 全部开始）黑底白字，其余（暂停 / 取消 / 删除 / 打开下载目录 / 清空已完成等）白底黑字描边；深色主题自动反转为白底黑字 / 深底浅字
- 任务删除确认弹窗的「删除记录和文件」同步改为中性按钮，不再使用红色危险色
- 验证截图：`shots/v1214-jobs-bw.png`

### v1.21.3 安装 / 命令任务卡片再精简

- 安装、命令等无精确进度的任务卡片不再显示 winget 命令副标题，也不再显示卡片内最新一行日志；相关命令与完整输出统一在「日志」折叠区查看
- 卡片只保留：标题、保存路径（如有）、状态与创建 / 结束时间、流动进度条、`正在执行 · 已运行 X`、操作按钮、日志折叠入口
- 验证截图：`shots/v1213-jobs-minimal.png`

### v1.21.2 精简下载任务卡片文字

- **去掉重复副标题**：带下载进度的任务不再显示「来源 · 文件名 · N 线程 · N 个镜像 · 仅下载」副标题；安装 / 命令类任务仍保留 winget 命令等必要说明
- **去掉静态详情行**：下载引擎不再把「总大小 X · N 线程 · Range 分片（可断点续传）· N 候选通道」写入任务卡片；进度条上方只看实时速度与剩余时间，下方只看已下载 / 总大小 / 百分比
- **保留动态状态**：查询 Release、测速候选通道、HLS 分片进度、Range 回退等短状态仍会显示；完整流程细节在「日志」里查看
- **验证截图**：`shots/v1212-jobs-clean.png`

### v1.21.1 解析页精简与视频账号归位

- **解析下载页精简**：移除输入框右侧的「7 平台视频 / 8 平台网盘 / 分享可进文件夹·下载·转存 / GitHub / 直链」提示标签，以及「云盘账号 / 登录云盘」「视频账号」快捷按钮；解析页只保留 解析 / 清空 / 收藏 操作
- **视频账号移到账号页**：在「YunX 下载 → 账号」页的「云盘账号」卡片列表之后新增「视频账号」分组，按平台展示 哔哩哔哩 / 小红书 / Pixiv 三张卡片（已配置 / 未配置 状态、说明、设置 Cookie / 修改 Cookie 按钮），点击打开原有 Cookie 配置弹窗；视频结果卡片上的「视频账号」按钮同步移除
- **验证截图**：`shots/v1211-yunx-parse-clean.png`（解析页仅剩解析/清空/收藏）、`shots/v1211-yunx-accounts-video.png`（账号页云盘账号之后的视频账号分组）

### v1.21.0 下载进度展示升级（参考 YunX / Mister Downloader）

- **任务卡片进度信息更完整**：右上角显示大号百分比（如 `43%`）或「已完成 / 执行中 / 下载中」状态；进度条上方显示 **实时速度 · 剩余时间**（如 `13.8 MB/s · 剩余 2秒`），下方显示 `已下载 20.0 MB / 46.0 MB · 43%` 与下载器详情（线程 / 分片 / 候选通道 / 限速）
- **实时速度与 ETA**：`DlProgress` 改为最近约 3 秒滑动窗口计算实时速度，并新增 `percent()` / `eta_secs()`；开始阶段不足一个采样周期时自动退回平均速度，暂停 / 续传后重新采样
- **状态配色**：进度条加粗为 8px 圆角，进行中为强调色、暂停为琥珀色、完成为绿色、失败为红色、取消为灰色；暂停、失败、取消仍保留已下载进度可见
- **安装 / 命令任务不再空白**：winget 安装、命令执行等没有精确进度的任务，显示来回滑动的 indeterminate 进度条 + `正在执行 · 已运行 1时18分59秒` + 最新一行日志；运行中任务日志默认折叠（点击展开），失败任务仍默认展开
- **排队提示**：排队中的任务显示「等待空闲并发槽位（并发上限 N）」
- **验证**：`--demo-jobs --shot=shots/v1201-jobs-progress.png`（浅色）确认下载任务卡片显示 43%、13.8 MB/s · 剩余 2秒、已下载 20.0/46.0 MB；安装 FFmpeg 任务显示流动进度条、已运行时长与最新日志

## v1.20.x

### v1.20.0 网站视频下载：移植 YunX 7 平台视频 / 图集解析与下载

- **解析入口**：YunX 解析页新增视频分享链接识别（`src/video.rs`），支持 B 站（含 b23.tv / bili2233.cn 短链）、抖音（v.douyin.com 短链 / 视频 / 图集）、快手、微博（`weibo.com/tv/show`、`video.weibo.com`、`m.weibo.cn` 及普通带视频微博）、AcFun、小红书（explore / discovery / xhslink）、Pixiv（插画多图）；粘贴整段分享文案也能提取链接；结果卡片展示平台徽标、标题、作者与媒体清单，支持单项下载与「全部下载」
- **下载链路**：普通视频 / 图片直链走现有 Range 分片并发 + `.shxmeta` 断点续传（自动携带各平台 Referer / UA / Cookie）；AcFun HLS 自动解析 m3u8、选最高带宽 / 1080P 线路、逐分片重试下载并合并为 `.ts`（本机未装 ffmpeg，可用 VLC / PotPlayer 直接播放）；下载任务接入任务队列，支持进度 / 暂停 / 取消 / 打开与打开所在目录
- **账号与清晰度**：解析页右上角「视频账号」弹窗可填 B 站 / 小红书 / Pixiv Cookie（保存在本机 `pan_login` 的 `video_bilibili` / `video_xhs` / `video_pixiv`）；B 站未登录默认 720P，填 Cookie 后尝试 1080P；小红书与 Pixiv 受限内容依赖 Cookie
- **剪贴板联动**：剪贴板浮窗与解析页建议条纳入视频链接，标题按平台显示「发现「抖音」视频链接」等；点「打开 / 粘贴并解析」自动进入解析页并解析
- **同时修复下载器分块读取边界**：`download.rs` / `yunx.rs` 的 Range 分块循环在恰好读满分块末尾后会再次计算 `end - pos + 1` 发生无符号下溢（debug 构建 panic、release 构建可能越界重读），现读取到分块末尾即正常结束；该问题在验证抖音 51 MB 视频下载时暴露并修复
- **实测**：B 站 `BV1GJ411x7h7` 解析并下载 51,973,319 字节 MP4（`ftypisom` 头正常）；抖音 `7693171939753331987` 解析（标题 / 作者 / 720P）并下载 51,124,571 字节 MP4；快手 `3xgazs48yvdbytc` 解析成功；微博 `weibo.com/tv/show/1034:5028411803107369` 解析并下载 5,211,175 字节 MP4；AcFun `ac49108785` 解析 1080P 并合并下载 82,172,920 字节 `.ts`（`0x47` 同步字节正常）；小红书无 Cookie 时给出登录 / Cookie 提示；Pixiv 因本机网络 TLS 连接重置未完成在线实测，解析代码已按 YunX 的 `ajax/illust` + `pages` 接口实现
- **调试参数**：`--video-test <链接>` 无界面解析并打印媒体；`--video-download-test <链接> [--out-dir 目录]` 实际下载首个媒体并校验文件头；`--view-yunx --demo-video=<链接>` 自动解析并截图（`shots/v1200-video-douyin.png`）

## v1.19.x

### v1.19.5 剪贴板自动识别：完整移植 YunX 右下角提示浮窗 + 解析页建议条

- **改造原因**：v1.19.1 的检测跑在 egui 更新循环里，窗口收起到托盘后不再轮询；且命中后直接静默切页并开始解析，和 YunX-Desktop 的交互不一致。本次按 YunX 的 `ClipboardLinkPopup` / `ClipboardLinkDetector` / `ClipboardSuggestCard` 完整移植：
  - **独立后台检测线程**：`clipboard::monitor_start()` 每 1 秒读取剪贴板（不再依赖主窗口重绘），主窗口隐藏到托盘时同样生效；启动时以现有剪贴板为基线，旧链接不打扰；受「设置 → 下载与网络 → 剪贴板分享链接检测」与 `--no-clipboard` 控制
  - **右下角提示浮窗**（Win32 原生 GDI 自绘，不引入新依赖；浅 / 深主题跟随应用）：识别夸克 / UC / 蓝奏云 / 百度 / 115 / 123 / 139 / 迅雷 / 光鸭网盘与 GitHub 分享链接；主窗口不在前台时在屏幕工作区右下角（距边缘 20px）弹出不抢焦点、无任务栏按钮的置顶圆角卡片——平台徽标 +「发现「夸克」网盘分享链接」（GitHub 为「发现 GitHub 分享链接」）+ URL 与提取码摘要 +「忽略」「打开」按钮，悬停变手型并高亮，10 秒自动消失；已有浮窗时不叠加新弹窗
  - **打开 / 忽略**：点「打开」还原并前置主窗口（托盘隐藏状态也能恢复），切到 YunX「解析下载」、填入链接并自动解析；点「忽略」关闭浮窗并把该文本记为已忽略
  - **解析页建议条**：主窗口在前台且停在「解析下载」页时，在输入框上方显示 YunX 风格建议条「检测到「百度」分享链接 / 是否粘贴到解析框并开始解析？」+ 链接摘要 +「忽略」「粘贴并解析」；已在输入框里或刚被忽略的链接不再提示
- **验证**：`shots/v1195-clipboard-popup.png`（浅色浮窗）、`v1195-clipboard-popup-dark.png`（深色浮窗）、`v1195-clipboard-suggest.png`（解析页建议条）、`v1195-clipboard-open.png`（点打开后自动解析）、`v1195-clipboard-open-from-tray.png`（托盘隐藏状态下点打开还原并自动解析）；实测 10 秒自动消失、忽略后不再弹出建议条、焦点不被浮窗抢走

**新增：Komi Store 下载区「复制链接」按钮**

- **入口**：Komi Store 仓库详情页「下载」区——★ 推荐资产行与分平台资产列表每一行，在「下载」按钮左侧新增「复制链接」幽灵按钮（带悬停提示「复制该安装包的下载直链到剪贴板」）
- **行为**：点击把该资产的 `browser_download_url`（GitHub Releases 直链）写入剪贴板，并弹出提示「已复制下载链接：<文件名>」；资产无链接时提示「该资产没有可复制的下载链接」
- **验证**：`--demo-komi-detail --shot=shots/v1195-komi-copy-link.png` 截图确认推荐行与资产行按钮排布不挤压文件名；实测复制后剪贴板为 `https://github.com/microsoft/PowerToys/releases/download/v0.103.3551/PowerToysSetup-0.103.3551.0-x64.exe`

**新增：Komi Store 列表触底自动加载下一页**

- **行为**：发现流 / 排行榜的卡片列表滚动到距底部 240px 以内时自动请求下一页并追加，不必再点底部「加载更多」；加载中底部显示「加载中 · 正在加载下一页…」，底部「加载更多（已显示 N 个）」按钮保留作兜底，全部加载完显示「已显示全部 N 个仓库」
- **防抖**：记录上次自动触发时的滚动偏移，同一偏移只自动触发一次——请求失败（toast 报错）或整页去重后没有新增条目时不会原位空转重试，需用户继续滚动（偏移变化）或手动点「加载更多」；成功追加新条目后解除锁定，若追加后仍贴近底部会继续拉下一页；切换平台 / 分类 / 搜索 / 榜单时重置
- **验证**：新增截图参数 `--demo-komi-bottom=<页码>`（把列表钉在底部直到加载到指定页，仅调试用）；`--demo-komi-bottom=2 --shot=shots/v1195-komi-autoload.png` 确认不点按钮自动加载第 2 页，底部显示「加载更多（已显示 48 个）」

### v1.19.4 修复：云盘账号卡片按钮与描述文字重叠

- **重叠原因**：卡片头用 `ui.horizontal` 排「图标 + 标题/描述两行 + 右侧按钮组」，右侧按钮组本身是从右往左排的 `with_layout(right_to_left)`；左侧描述文字按整张卡片宽度排成一行，把剩余宽度占满后，右侧按钮组只能从右缘向左溢出，压在「点『去登录』：…」这类长描述文字上面（123 云盘等「账密 + 网页登录」的未登录平台最明显）
- **修复**：先按当前状态算出右侧按钮组的固定宽度（去登录 88 / 手动 Cookie 96 / 打开网页 92 + 按钮间距 + 与文字列 1 个间隔），用 `ui.set_max_width` 把左侧文字列限制在「卡片可用宽度 − 按钮区宽度」内，长描述 / 容量行到按钮左缘前自动换行；按钮位置、文案与配色不变
- **验证**：`--demo-pan-accounts --shot=` 在默认 1380 宽与最小 1080 宽两种窗口下截图（`shots/v1194-accounts-light.png` / `v1194-accounts-dark.png`），未登录长描述与已登录容量行均不再与按钮重叠

### v1.19.3 任务日志增强：打开下载目录 / 打开 / 打开所在目录 / 删除 / 暂停 / 全部暂停 / 全部开始

- **顶部操作条**：任务队列标题下新增 `打开下载目录`（不存在时先创建，再在资源管理器打开 `下载目录\SoftwareHub`）、`全部暂停`、`全部开始`、`清空已完成`（只清记录不删文件）；无对应任务时按钮自动置灰
- **单任务暂停 / 开始**：排队中或进行中的任务可点 `暂停`（排队中的直接移出队列；进行中的通知下载器停手，已下载分块与 `.shxmeta` 保留，状态记为「已暂停」，进度条保留已下进度）；已暂停的任务点 `开始` 重新入队，下载类任务自动从断点续传（`DlProgress::reset()` 重置本轮速度计时，断点由 `download_resume_opts` 原有逻辑恢复）；失败 / 已取消的任务可点 `重试`
- **下载内容操作**：下载类任务卡片显示「保存到：…」，已完成的任务可 `打开`（默认程序打开下载好的文件）与 `打开所在目录`（资源管理器定位并选中该文件，文件被移走时退回打开所在目录）；任务结构新增 `Job.out_path`，三种下载任务在解析出保存路径时写入
- **删除任务**：已暂停 / 已完成 / 失败 / 已取消的任务可 `删除`；任务带对应文件时弹确认框，可选「仅移除记录」（保留下载文件，便于继续续传）或「删除记录和文件」（连同 `.shxmeta` 一起删除）；删除正在运行 / 排队的任务会先取消再移除，被删除任务的结束事件不再弹 toast
- **任务结构改造**：`Payload` 改为 `Clone`，`run_job` 执行时克隆而非 `take()`，任务可反复「开始」；`JobStatus` 新增 `Paused`；新增 `Jobs::pause / resume / pause_all / resume_all / remove` 与 `JobEvent { Done | Failed | Paused }`；`Job.exec` 执行权原子标记防止暂停收尾期间被重复入队造成双 worker
- **自检**：`--selftest` 的本地 Range 服务段新增 `jobs pause/resume` 状态机自检（两个 ping 任务 → 全部暂停 2 个 → 全部开始 2 个 → 均完成 → 删除 1 个）；新增演示参数 `--demo-jobs` 配合 `--shot=` 截图回归（`shots/v1193-jobs-light.png` / `v1193-jobs-dark.png`）

### v1.19.2 修复：网盘列表与云盘账号页顶部栏固定，不随滚动移走

- **我的网盘**：账号与目录信息、「返回账号列表」「刷新 / 新建文件夹 / ↑ 上一级」、批量操作行（全选 / 下载所选 / 删除所选）、新建文件夹输入框与删除确认条固定在顶部卡片；文件列表放入固定边框面板内单独滚动，滚动条只作用于列表；每个目录独立记忆滚动位置，进入子目录 / 返回上级从顶部开始
- **云盘账号**：「云盘账号」标题、「已登录 x/9」说明行与「刷新」按钮固定在顶部，各平台账号卡片在下方单独滚动（原先是整页一起滚，副标题栏会随滚动消失）
- **窗口重绘防闪烁**：移除 `WM_ERASEBKGND` 里的 GDI 底色填充（客户区由 OpenGL 交换链绘制，每次擦除再填纯色会在相邻两帧之间闪出一帧底色），快速移动鼠标触发高频重绘时不再闪烁
- 新增演示参数 `--demo-drive-many`（配已有的 `--demo-scroll` 验证长列表滚动时顶部不动）

### v1.19.1 新增：剪贴板识别 / 下载限速与重试 / 32 线程 / 全下载断点续传

- **剪贴板链接识别**：启动时与主窗口不在前台时自动读取剪贴板，识别夸克 / UC / 蓝奏云 / 百度 / 115 / 123 / 139 / 迅雷 / 光鸭网盘分享链接与 GitHub 链接，自动切到「YunX 下载 · 解析下载」并填入输入框；设置 → 下载与网络 →「剪贴板分享链接检测」开关（默认开启，截图演示可加 `--no-clipboard`）
- **下载线程与并发上限提升**：下载线程数可设 1–32（原 1–16），任务并发数可设 1–8（原 1–4，worker 池扩为 8）；分块上限 64 → 128
- **下载重试 / 限速 / 阻止休眠**：设置 → 下载与网络 新增失败自动重试次数（0–10，默认 4）、下载速度限制（0–100 MB/s，0 = 不限速，全部线程合计）、下载期间阻止电脑休眠（任务结束自动恢复）
- **所有下载统一走分片断点续传**：GitHub Release、直链（Gitee / Komi 资产）与 YunX 下载全部使用「Range 分片并发 + `<文件>.shxmeta` 断点续传」；取消 / 失败后保留已完成分块，再次下载自动续传；服务器忽略 Range 时回退整文件流式下载
- **自检增强**：`--selftest` 支持 `SH_SELFTEST_LOCAL_URL=http://127.0.0.1:8765/test.bin` 本地 Range 服务自检——先限速下载并取消（保留 `.shxmeta`），再续传完成并输出文件大小 / FNV-1a 校验值 / 元数据清理结果

### v1.19.0 云盘网页登录 · 网盘浏览与账号管理 · 本机软件应用图标

### 云盘（YunX）
- **网页登录自动获取 Cookie**：账号页新增「网页登录」——在独立窗口内嵌 WebView2（系统自带 Edge 内核）打开网盘官网（夸克 / UC / 百度 / 123 / 115 / 迅雷 / 139 / 蓝奏云），扫码 / 验证码 / 账号密码登录后自动轮询登录态（Cookie 整行或 localStorage 凭据）回传并保存，成功后自动关闭窗口；每次使用独立的临时 WebView2 数据目录，不残留旧登录态，窗口关闭后自动清理；手动填 Cookie 保留为兜底
- **网盘浏览与编辑**：8 个平台（夸克 / UC / 百度 / 123 / 139 / 115 / 迅雷 / 蓝奏云）账号可「进入网盘」——面包屑目录导航、全选、下载（多线程下载自动附带 Cookie / Referer / UA）、重命名、删除（二次确认）、新建文件夹
- **分享链接导航与转存**：解析页的分享链接可进入子文件夹、勾选文件下载，或「转存到网盘」根目录
- **账号页移植 YunX 账号功能**：多账号模型（添加账号、设为主账号、改备注、退出单账号并自动补主账号，兼容迁移旧版单 Cookie 配置）；账号卡片显示头像、备注 / 昵称、脱敏账号、空间容量进度条与失效提示；账号详情弹窗（登录信息、凭据展开 / 收起 / 复制、多账号列表）；123 云盘、蓝奏云支持账号密码直接登录
- 新增 `src/drive.rs` 统一网盘与分享接口（含纯 Rust MD5 / Base64 / CRC32 签名实现）；新增演示参数 `--demo-pan-accounts`、`--demo-pan-modal`、`--demo-pan-login`、`--demo-web-login`
- 依赖新增 `wry` 0.58（仅 Windows 目标，内嵌 WebView2）

### 本机软件
- **卡片显示应用图标**：标题行左侧固定 32×32 图标槽（与两行标题垂直居中，卡片高度不变）；图标来源依次为 条目路径 → 注册表 `DisplayIcon` / 安装目录主程序 → MSIX / Store 应用磁贴图 → 开始菜单快捷方式 → PATH 目录里的同名 exe；后台线程提取 48px 后上传为纹理，不阻塞界面；未安装 / 提取失败 / 无可用图标时显示首字圆角占位，槽位大小一致（本机 114 个已安装条目中 103 个取到真实图标）
- **卡片操作按钮单行等分铺满**：所有按钮排成一行并按数量等分宽度（1 个占满整行、2 个各占一半、3 个各占三分之一……），卡片高度在按钮行结束，不再保留固定 3 列 × 2 行的空槽

## v1.18.x

### v1.18.15 修复「更改位置」看不到其他位置

- **文件夹选择框改为现代资源管理器风格（IFileOpenDialog + FOS_PICKFOLDERS）**：原来的 `SHBrowseForFolder` 把浏览范围锁死在起点目录的子树里，只显示「下载」下的几个文件夹，看不到「此电脑 / 其它磁盘 / 网络」；现在左侧导航窗格包含桌面、系统盘与数据盘（C: / D: / F: / H: …）、网络位置等全部入口，可自由切换后再选目录，也支持地址栏输入路径与「新建文件夹」
- 打开时仍默认定位到当前下载目录；点「取消」返回后不修改设置，选中其它磁盘或文件夹后照常写入「下载存放位置」
- 依赖新增 `windows` 0.58（仅 Windows 目标，启用 `Win32_UI_Shell` / `Win32_System_Com` 绑定；与 eframe 已引入的版本相同，不增加额外运行时）

### v1.18.14 不填 Gitee 令牌也能自动更新：Release 页面 HTML 兜底

- **修复未设置 Gitee 令牌时检查新版「只有版本标签 / 没有安装包资产、也没有更新说明」**：Gitee OpenAPI 对匿名请求限流时会返回 HTTP 403，旧逻辑退回「Tags API / git 标签」只拿到版本号，于是更新弹窗误报「该版本还没有上传安装包资产」
- **新增 Release 页面 HTML 兜底**：API 被限流（或失败）时直接匿名抓取 `https://gitee.com/luoronghui/soft-manager/releases/latest`（302 到最新标签页）解析页面：从「下载」区提取安装包附件直链（百分号解码中文文件名）、从页面渲染器的隐藏 `textarea` 提取更新说明（HTML 实体解码），再返回给更新弹窗；Tags API / git 标签兜底拿到版本号后也会用对应标签的 Release 页面补全附件与说明
- 公开仓库下**无需填写 Gitee 私人令牌**即可完成检查新版 → 显示安装包 → 应用内多线程下载安装；填写令牌仍可提高 API 限额（私有仓库必须填）
- 新增自检参数 `--check-update [--out 文件]`：不开界面运行应用自身的检查更新逻辑，便于排查更新检查问题（`--selftest` 之外的无界面调试入口）
- **Komi 侧栏：排行榜页隐藏「分类」分区**：切到「排行榜」时侧栏只保留「平台 / 我的」（排行榜只按榜单口径 + 平台拉取，不叠加分类），点「发现」（或已安装 / 收藏）后分类重新显示

### v1.18.13 Komi Store 排行榜 + 详情顶栏固定 + 侧栏「我的」同级

- **详情页顶部操作栏固定不随滚动**：「← 返回列表 / Komi Store / 仓库详情 / 显示原文 / 收藏 / Star / GitHub ↗」从滚动区里拆出（`komi_detail_toolbar`），始终停在内容上方；下方简介、下载列表、RELEASE、README 单独滚动，打开新仓库时滚动区自动回到顶部
- **侧栏「我的」与平台 / 分类同级**：不再固定在侧栏底部，而是和「平台」「分类」一样的小标题分区（11.5 灰字），紧跟分类之后，与它们一起处于同一个侧栏滚动区；侧栏顶部新增「发现」「排行榜」入口；底部仍只留「设置」
- **复刻 Komi Store 排行榜（Top Charts）**：侧栏新增「排行榜」页签，顶部三枚榜单 chip + 口径说明（固定不随卡片滚动），卡片角标与 Komi Store 一致：
  - **趋势**：`stars:>50 archived:false pushed:>=30 天前`，按 ★ 排序
  - **新发布**：`stars:>10 archived:false pushed:>=14 天前`，按最近更新排序；近 7 天有推送的卡片带琥珀色 `NEW` 角标
  - **热门**：`stars:>1000 archived:false created:<6 个月前 pushed:>=1 年前`，按 ★ 排序；卡片左上角显示名次戳 `#1`、`#2`…
  - 侧栏「平台」对排行榜同样生效（叠加 `topic:windows / android / macos / linux`），切换平台留在排行榜重拉；点「分类」或在搜索框回车回到「发现」流；三个榜单均支持「加载更多」分页
- 新增截图演示参数 `--demo-komi-rank[=trending|releases|popular]`、`--demo-scroll=<像素>`（验证滚动后固定栏不动）
- 本版同时包含自 v1.18.8 之后累积的 v1.18.9–v1.18.12 改动：设置底部「应用 / 保存」拆分、最小化收起到托盘、Komi Store 平台 + 分类筛选与翻译额度暂停 / 文本级缓存、设置新增「下载存放位置」——详见 README 对应小节

### v1.18.12 设置新增「下载存放位置」

- **设置 → 下载与网络** 顶部新增「下载存放位置」卡片：显示当前存放根目录，可点「更改位置…」用系统文件夹选择框挑选目录、「打开文件夹」直接打开实际保存目录、「恢复默认」回到系统「下载」目录；也可在输入框直接粘贴路径，留空即默认
- **所有下载统一跟随该位置**：安装包、Komi 资产、自更新安装包与 YunX 文件（`SoftwareHub\YunX`）都保存在所选目录下的 `SoftwareHub` 文件夹；卡片实时预览「实际保存到」的完整路径
- **保存与校验**：位置保存在 `settings.json` 的 `download_dir`（空 = 默认 `%USERPROFILE%\Downloads`），启动即生效；点「应用」/「保存」时校验路径（必须是绝对路径且可创建，末尾反斜杠自动规范化），无效时留在设置页并弹出提示；下载任务日志与「保存到」文案同步显示新路径

### v1.18.11 Komi Store 侧栏复刻「平台」与「分类」

- **侧栏改为 Komi Store 原版筛选结构**：去掉原来的「Windows 热门 / 实用工具 / 开发工具 / 最近更新」浏览页签，改为
  - **平台**（单选，方形复选框 + 平台图标，默认当前平台）：全部 / Android / Windows / macOS / Linux
  - **分类**（单选，菱形标记，选中为实心菱形）：全部 / 人工智能 / 隐私 / 网络 / 媒体 / 社交 / 阅读 / 工具
- **平台与分类可叠加筛选并参与搜索**：浏览列表按当前平台 + 分类组合生成 GitHub Search 查询（平台用 `topic:windows` / `topic:android` / `topic:macos` / `topic:linux`，分类用关键词 `ai` / `privacy` / `network` / `media` / `social` / `reader` / `utilities`；星标门槛随约束数量自动放宽），顶栏标题同步显示（如 `Komi Store · Windows · 人工智能`）；搜索框关键词也与当前平台 / 分类叠加。切换筛选时按「子页签 + 关键词 + 平台 + 分类」比对回包，丢弃过期结果
- **平台图标资源**：Android / Windows / Finder / Tux 企鹅图标取自 Komi Store 的矢量图标，由 `tools/make_platform_icons.py` 栅格化为 32×32 白色蒙版 `assets/plat_*.rgba`，侧栏按主题文字色 tint，深浅主题自适应
- 「我的」区保留「已安装 / 收藏」；窗口高度不足（最小 700）时筛选区独立滚动，不挤压底部设置按钮
- **修复自动翻译「翻译失败」刷屏**：MyMemory 免费接口返回 429（当日免费额度用完）时，原来翻译队列会逐条失败并各弹一条红色提示，README / RELEASE 还会每帧重试；现在识别 429 后只弹一次琥珀色提示并暂停自动翻译 24 小时（持久化到 `komi.json`），自动翻译请求间隔 1.2s，失败条目本次运行内不再自动重试（手动点「译」仍可重试），恢复后自动继续；设置 → Komi 商店 → 翻译 会显示「已暂停」及「立即重试」按钮
- **文本级翻译缓存**：新增 `%APPDATA%\SoftwareHub\translate_cache.json`，按「用途（desc / md）+ 归一化原文的 FNV-1a 64 哈希 → 译文」缓存，简介、README、RELEASE 说明翻译成功后都会写入；同一段文字再次出现（fork / 镜像 / 重复的 Release 说明）直接命中缓存回填，不再调用 MyMemory，不消耗额度且额度暂停期间同样生效；`komi.json` 里原有的仓库级译文缓存保留，继续作为卡片 / 详情的直接展示缓存；测试验证：暂停期间预置缓存条目也能离线显示中文译文
- 新增截图演示参数 `--demo-komi-filter`（Windows · 人工智能）

### v1.18.10 最小化即收起到托盘（任务栏不再保留按钮）

- **标题栏「—」/ 窗口系统菜单 / 任务栏缩略图「最小化」**：不再最小化到任务栏，改为把窗口隐藏（`ShowWindow(SW_HIDE)` —— 任务栏按钮随之消失），只留系统托盘图标；后台下载 / 安装照常运行
- **关闭时的「最小化」**（确认弹窗里的按钮、以及设置 → 外观 → 关闭窗口时 →「直接最小化到托盘」）走同一条路径：隐藏窗口到托盘，而不是缩到任务栏
- **托盘还原**：左键托盘图标或右键「打开藏器」→ 重新显示并前置窗口；隐藏 / 还原反复切换状态保持同步（隐藏经 `ViewportCommand::Visible(false)` 交给 winit，避免 Windows 可见性标记错位）
- 设置项文案「直接最小化到任务栏」改为「直接最小化到托盘」

### v1.18.9 设置底部「应用」「保存」拆成两个按钮

- 设置弹窗底部原来的「保存并应用」拆为两个按钮：**应用**（应用更改并写入磁盘，但保持设置窗口打开；按钮仅在存在未保存更改时可点，应用后同步备份，再点「取消」不会回滚已应用的部分）与 **保存**（保存设置并关闭窗口，主按钮）

### v1.18.8 覆盖安装修复：自动关闭旧版 + 清理旧 MSI + 沿用现有安装目录

- **安装时自动关闭正在运行的旧版藏器**：应用启动 2 秒后轮询 `%APPDATA%\SoftwareHub\quit_for_update.flag`，看到标记即走正常退出流程（移除托盘图标、不弹关闭确认）；Inno Setup 在 `PrepareToInstall` 先写退出标记等待 0.9 秒优雅退出，再用 `taskkill /F /IM software-hub.exe` 兜底结束所有残留实例（包括旧 MSI 版或装在别的目录的实例）；MSI 在 `InstallFiles` 之前同样执行 `taskkill`
- **Install Setup 自动卸载旧的 MSI 版藏器**：扫描 `HKLM` / `HKLM32` / `HKCU` 的卸载项，发现 `WindowsInstaller=1` 的旧「藏器」产品时静默 `msiexec /x {GUID} /qn /norestart`（非管理员权限不足时自动通过 UAC 提权重试），避免两个安装家族的版本并存、应用和功能里留着旧卸载项或旧快捷方式
- **默认安装目录更可靠**：Inno Setup 的 `InitializeWizard` 同时查 HKCU / HKLM 的 Inno 卸载项与 `Software\Armory\InstallDir` 标记目录，两份都存在时选 exe 版本更新的那份；MSI 的 `INSTALLFOLDER` 搜索补充了该标记，并写入 `ARPINSTALLLOCATION`；两种安装包安装后都记录 `Software\Armory`（InstallDir / Version），MSI 写入 `HKLM`、Setup 写入 `HKCU`
- 现象说明：此前从 MSI 1.18.4（装在 `F:\Armory`）切到 Setup 1.18.7 时，Setup 默认沿用旧 Inno 目录 `F:\SoftwareHub`，两边目录不同、旧进程又被关闭请求拦截成「最小化」而继续运行，所以看起来没有覆盖安装；v1.18.8 起会先结束全部旧实例并清理旧 MSI，再按最新安装位置覆盖

### v1.18.7 编辑按钮改为右上角小图标

- 本机软件卡片：「编辑」从底部操作区移出，改成卡片**右上角状态标签旁的小铅笔图标**（手绘矢量图标，22×22 圆角热区，悬停变琥珀色并提示「编辑：修改名称、分类、安装方式与检测规则」）
- 底部操作区因此少占一格：「更新 / 修复安装 / 加速下载 / 主页 / 环境变量」等按钮排布更宽松，卡片高度保持不变
- **本机已装但未收录 GitHub 的软件补全仓库与下载规则**：为 TwinDesk（InukaAsith/TwinDesk）、ZedSecure（CluvexStudio/ZedSecure）、Agent HUD（jazzenchen/agent-hud-open）、Argus（Ray-lea/Argus）、NodeLane Island（Wy2926/nodelane-island）、OpenIDEA（l0ng-ai/openidea）、ReArk（lkimuk/ReArk）、云析（tidain/YunX-Desktop）补齐 GitHub 仓库与 Windows x64 安装包匹配规则，卡片上现在有「加速下载」与「主页 ↗」按钮（会指向对应 GitHub 仓库）
- **去掉注册表条目的版本号硬编码**：TwinDesk / ReArk / 云析 / LibTV / NodeLane Island / oss-browser2 的名称不再带死版本号、检测正则不再精确匹配某一版本，修复了 NodeLane Island 升到 0.4.13 后显示「未安装」的问题（`--selftest` 未检测到从 15 项降到 14 项）

### v1.18.6 更新内容可读、Komi RELEASE 翻译与设置重新分类

- **更新内容真正可读**：Gitee Release 的「更新说明」改为从 README 对应版本小节提取详细更新日志（不再只有 git 一行式提交标题）；应用内「发现新版本」弹窗与 设置 → 更新与项目 都会以轻量 Markdown 排版直接展示更新内容（去掉 `#` / `**` / 反引号 / 链接语法，标题与列表分层显示，可滚动）
- **自动翻译扩展到 Komi RELEASE**：设置里开启「自动翻译 Komi 简介、RELEASE 与 README」后，打开 Komi 仓库详情会自动翻译最新 Release 说明（与简介、README 一致的分段中文翻译，结果缓存到 `komi.json` 的 `release_translations`），Release 标题旁有「中文 / 翻译中」标记与「翻译 RELEASE / 显示原文 / 显示译文」按钮，支持随时切换
- **设置界面重新分类**为 5 个页签：**外观与行为**（主题外观、关闭窗口时）、**下载与网络**（任务并发、下载线程、GitHub 镜像加速）、**Komi 商店**（自动翻译 Komi 简介/RELEASE/README、GitHub 令牌）、**更新与项目**（藏器版本、检查新版、自动检测更新、更新内容预览、Gitee 令牌）、**本机扫描**（自动新增本机额外条目、已发现条目统计、立即重新扫描、恢复全部）
- 细节：Komi README 预览同样去掉了 Markdown 加粗与链接语法；新增 `--settings-tab-komi` 截图演示参数

### v1.18.5 安装向导修复：中文界面 + 沿用旧版安装目录

- **MSI 安装包改为简体中文向导**：WiX 构建加 `-culture zh-CN`（`wix build installer.wxs -arch x64 -culture zh-CN -ext WixToolset.UI.wixext -o dist\藏器-<ver>-x64.msi`）；许可协议页不再是 WiX 默认的 Lorem ipsum，改用 `assets\license.rtf` 的简短中文说明
- **默认安装目录沿用旧版安装位置**：MSI 通过注册表搜索读取旧版 Inno 卸载项（`HKCU` / `HKLM` 的 `{8E2F6B3A-3F1C-4D1B-9A57-5B0B8B7A6C11}_is1\Inno Setup: App Path`），找到即作为默认目录（如 `F:\SoftwareHub`），找不到时才回退 `Program Files\Armory`；Inno Setup 显式 `UsePreviousAppDir=yes` 并加 `[Code]` 兜底同时查 HKCU/HKLM，命令行 `/DIR=` 仍优先
- 实测：Setup 与 MSI 向导界面均为中文，目录页默认值均为 `F:\SoftwareHub`

### v1.18.4 自动检测更新

- **设置 → 项目与更新** 新增「自动检测更新」开关（默认开启，保存在 `settings.json`）：启动约 2 秒后在后台检查 Gitee Release，之后每 6 小时检查一次；只检查不下载、不自动安装
- **新版本提示**：自动检查发现新版本时，左下角「设置」按钮变为琥珀色警示样式并显示「设置 · 发现新版 vX.Y.Z」，右上角带琥珀色圆点角标，悬停提示当前版本与远端版本；不会打断操作自动弹窗（手动点「检查新版」仍会打开更新弹窗）
- 自动检查静默处理「已是最新」与网络失败（不弹提示）；在设置里刚打开开关后会立刻检查一次；`--demo-update-badge` 用于截图验证角标样式

### v1.18.3 本机软件检测范围增强

- **不再只靠 winget**：以前 128 条清单里只有 39 条带注册表正则、8 条带路径，其余只靠 `winget list` 精确 Id 匹配；给别的电脑用（没装 winget / 精简系统 / winget 输出解析失败 / Id 写法不同）时大量已安装软件显示「未安装」。现在检测依次尝试：winget 精确 Id → winget 同产品 Id 家族（`Google.Chrome.EXE` ↔ `Google.Chrome`、`Microsoft.Edge` ↔ `Microsoft.Edge.Stable` 等）→ 注册表正则 → 注册表宽松匹配（名称核心 / winget 产品关键字，带版本数字与年份守卫、预览版与正式版互不混淆）→ 清单路径 → PATH 目录关键字 → 商店应用兜底
- **放宽注册表过滤**：`SystemComponent=1` 但带 `InstallLocation` 或 `DisplayIcon` 的真实应用不再被跳过（部分 MSI / Electron 安装包会误标）
- **Microsoft Store 应用兜底**：`winget` 不可用时额外用 `Get-AppxPackage` 枚举商店应用（Teams、Outlook、Windows Terminal、WSL、Ubuntu 等）
- **清单补充**：为 Oracle JRE 8、Go、Rust、Gradle、WSL 2、Ubuntu 20.04、VC++ 2015-2022 运行库（x64/x86）补了注册表匹配正则；`--selftest` 增加「未检测到」条目清单便于排查
- 实测同一台机器：有 winget 时 114/128 已安装，模拟无 winget 时从原来约 50 条（39 条正则 + 8 条固定路径）提升到 112/128（仅剩 ChatGPT / Copilot 两个商店应用在无 winget 时无法识别）

### v1.18.2 安装向导选项

- **Inno Setup 安装向导（推荐）**：始终显示「选择目标位置」页（覆盖升级也显示），可自选安装目录；「附加任务」页可勾选「创建桌面快捷方式」「开机自启动」；完成页可勾选「立即打开 藏器」
- **应用内自更新改选 Setup 安装向导**：`selfupdate::pick_asset` 优先选择 `*-Setup-*.exe`（完整选项向导）而非 MSI；更新弹窗标注「推荐 · 安装向导」并说明可选的安装选项
- **MSI 安装包也加入安装向导 UI**（WiX `WixUI_InstallDir`，Codepage 936）：双击 MSI 同样可自选安装目录（构建需 `-ext WixToolset.UI.wixext`）
- 发布说明同步更新：Setup 为推荐安装包

### v1.18.1 关闭最小化后可从任务栏 / 托盘退出

- 关闭最小化后可从任务栏 / 托盘退出（`winmenu`）

### v1.18.0 品牌焕新：藏器 · Armory

- **新名称**：中文 **藏器**（《周易·系辞下》「君子藏器于身，待时而动」），英文 **Armory**（工具库 / 军械库）——软件、工具与运行环境被妥帖收纳、随时可用
- **新图标**：石墨黑圆角底 + 7 枚象牙白圆角模块在 3×3 网格上拼成字母 A（Armory / 软件模块化），正中心一枚琥珀金模块作为焦点，与界面「纯黑白灰阶 + 一点琥珀」的主题同源；输出 256/128/64/48/32/24/16 多尺寸 ICO、PNG 与 egui 用 RGBA（`tools/make_icon.py` 改用 Pillow 在 2048 基准绘制后降采样，边缘更平滑）
- **界面品牌同步**：窗口标题 `藏器 · Armory`、顶栏品牌 `藏器 / Armory · v1.18.0`（品牌方块字 `藏`）、设置页、退出确认弹窗与更新日志文案全部换新
- **安装包与产物**：`dist\藏器-1.18.0-x64.msi`、`dist\藏器-Setup-1.18.0.exe`；安装目录改为 `Program Files\Armory`（Inno Setup 在 `{autopf}\Armory`）。保留原 AppId / UpgradeCode、可执行文件名 `software-hub.exe` 与数据目录 `%APPDATA%\SoftwareHub`，已装旧版可原地覆盖升级、配置不丢
- **品牌展示页**：`brand-armory.html`（命名释义、图标构造、多尺寸明暗底预览与色板）

## v1.17.x

### v1.17.1 简洁 UI 重做（Swiss Minimal 纯黑白 + 琥珀）

- 配色：薄荷绿 8 色收敛为单色灰阶 + 唯一琥珀语义色（仅可更新 / 警告），去阴影；浅色「简洁白」`#F7F7F5 / #171717`，深色「简洁黑」`#0E0E0D / #F5F5F2`
- 字体：Segoe UI + 微软雅黑回退，Consolas 等宽补中文回退；字号收敛为 11 / 12 / 13 / 14 / 16 / 20 / 22，圆角统一 6 / 8 / 10px
- 布局：顶部工作区改为纯文字页签 + 下划线，侧栏 228 → 204px 去彩色圆点，顶栏只留一个主操作，卡片圆角 / 留白加大
- 去冗余：删除与侧栏重复的指标条，批量更新 / 安装按钮仅在对应筛选下出现；外链合并为「主页 ↗」；设置页删重复主题色卡与仓库按钮
- 说明文字：设置说明收进悬停提示，删除各页底部大段提示与长占位说明

### v1.17.0 Release / README 显示高度

- Komi Store 详情页「最新 Release」更新说明滚动区高度从 180 提高到 360；「README」阅读区高度从 240 提高到 520，README 预览行数上限从 260 行提高到 420 行

## v1.16.x

### v1.16.0 下载列表高度

- Komi Store 详情页「下载」资产列表滚动区高度从 300 提高到 380，一屏至少可显示 5 项资产（新增 `--demo-komi-detail-all` 截图演示参数）

## v1.15.x

### v1.15.0 详情页顺序

- **Komi Store 详情页顺序调整为：下载 → 最新 Release → README**（下载区放在最前面，默认当前平台、仅最新版；README 移到 Release 说明之后）

## v1.14.x

### v1.14.0 关闭弹窗「记住我的选择」

- **关闭确认弹窗新增勾选项「记住我的选择」**：勾选后再点「最小化 / 退出程序」会被记住（写入 settings.json 的 `close_action`），之后点窗口关闭按钮直接执行该动作，不再弹窗；「取消」不会记住
- **设置 → 外观 新增「关闭窗口时」**：可在「每次询问 / 直接最小化到任务栏 / 直接退出程序」之间随时改回

## v1.13.x

### v1.13.0 详情页顺序与自动翻译

- **Komi Store 详情页顺序调整**：仓库头部 → 最新 Release → **下载**（分平台、默认当前平台、仅最新版）→ **README**（放在下载区之后，不再挡在下载前面）
- **自动翻译（设置 → 项目与更新 → 「自动翻译 Komi 简介与 README」开关）**：
  - 开启后，Komi Store 卡片列表与收藏列表里的英文简介自动排队翻译为中文（串行逐条调用 MyMemory 免费接口，译文缓存在本机 `komi.json` 的 `translations`）
  - 进入仓库详情页会自动翻译简介与 README（README 按行聚合为 ≤420 字的小段依次翻译，最多翻译前 2400 字，译文缓存在 `readme_translations`）；README 标题行显示「中文」标记与「显示原文 / 显示译文」切换
  - 关闭自动翻译时仍可手动翻译：详情页右上角「翻译简介」，README 标题行「翻译 README」，以及卡片右下角的「译」按钮（不会触发进入详情）
- 译文中的 HTML 实体（`&#10;` 等）在预览时自动还原为换行
- 新增 `--demo-komi-autotr`（内存开启自动翻译并打开详情页）、`--demo-komi-autotr-feed`（内存开启自动翻译查看卡片列表）截图演示参数

## v1.12.x

### v1.12.0 布局与关闭行为

- **顶部通栏左上顶格**：品牌（软件管家 · 版本）+「本机软件 / Komi Store / YunX 下载」三大页签合并到窗口最上方一行，横贯整个窗口
- **侧栏改为各工作区自己的子页签**：
  - 本机软件：概览（全部软件 / 可更新 / 已安装 / 待安装 / 环境配置）+ 分类列表
  - Komi Store：浏览（Windows 热门 / 实用工具 / 开发工具 / 最近更新）+ 我的（已安装 / 收藏），页面内不再重复页签条，顶栏标题随子页签变化（如 `Komi Store · Windows 热门`）
  - YunX 下载：解析下载 / 账号（带已登录数量），页面内不再重复页签条
- **关闭确认弹窗**：点窗口右上角关闭按钮不再直接退出，弹出「要退出软件管家吗？」——可选「最小化」（窗口收到任务栏，后台下载 / 安装继续运行）、「退出程序」、「取消」或按 Esc 取消
- 新增 `--demo-close-dialog` 截图演示参数

## v1.11.x

### v1.11.0 布局调整

- **三个工作区大页签移到顶部**：主界面最上方横排「本机软件 / Komi Store / YunX 下载」三张大页签卡片（图标 + 名称 + 实时摘要：已装/可更新/共 N、收藏/已装、下载进行中），点击切换工作区
- **恢复原来的侧栏格局**：左侧栏回到 v1.9.0 的「概览（全部软件 / 可更新 / 已安装 / 待安装 / 环境配置）+ 分类列表 + 底部设置」结构，去掉了此前的侧栏大卡片与页面内二级页签条、分类筛选 chips，界面不再有多层导航堆叠
- 顶栏恢复原标题 + 操作按钮布局（搜索框 / 一键安装缺失 / 一键更新 / 新增条目 / 重新扫描 / 任务日志），标题随侧栏选择动态变化
- 保留 v1.10.0 的 Komi Store 收藏页签与详情页「收藏 / Star」功能

## v1.10.x

### v1.10.0 改版

- **主界面重设计：三大工作区页签并列**：左侧栏改为「工作区」三个大卡片入口 —— **本机软件**（已装 N / 共 M）、**Komi Store**（收藏 X · 已装 Y）、**YunX 下载**（解析状态），底部仅保留「设置」按钮
- **本机软件整合为一个页签**：原来侧栏的「全部软件 / 可更新 / 已安装 / 待安装 / 环境配置」收进页面顶部的二级页签条（带数量），分类筛选 chips 整合到二级页签下方；顶栏标题随页签与分类动态变化，「重新扫描 / 新增条目 / 一键更新 / 一键安装缺失 / 搜索框」仍在本机软件页提供
- **Komi Store 收藏**：新增「收藏」页签（与热门/工具/开发/最近更新/已安装并列），收藏的仓库以卡片网格展示并带「★ 已收藏」标记；详情页右上角新增「☆ 收藏 / ★ 已收藏」切换（本地保存到 `komi.json` 的 `favorites`）
- **Komi Store GitHub Star**：详情页右上角新增「☆ Star / ★ 已 Star」按钮，调用 GitHub Star API 为仓库加星/取消；需要 GitHub 令牌（设置 → 项目与更新，须含 Star 权限），未配置时会提示并自动打开设置；打开详情时若已有令牌会自动查询当前 Star 状态
- 新增截图演示参数 `--demo-komi-fav`（收藏页签，内存数据不落盘）、`--demo-komi-fav-detail`（详情页显示已收藏 + 已 Star 状态）

## v1.9.x

### v1.9.0 新增

- **YunX 解析页收藏**：输入框旁、直链结果卡、解析结果卡都提供「★ 收藏 / ★ 已收藏」按钮（再次点击取消收藏）；自动识别平台、链接与提取码，标题取首行/文件名
- **「我的收藏」区块**：解析页下方列出全部收藏（带数量角标），每条显示标题、平台标签、提取码、链接、收藏时间，支持一键「解析」（自动填回输入框并重新识别）、「打开 ↗」、「删除」；空状态有引导文案
- 收藏持久化到本机 `%APPDATA%\SoftwareHub\yunx_favs.json`，新增 `--demo-yunx-fav` 截图演示参数（仅内存不落盘）

## v1.8.x

### v1.8.0 新增

- **YunX 拆分为两个页签**：顶部「解析下载 / 账号」；账号页签带已登录数量角标（如 `账号 (2)`）
- **账号页签（多平台云盘账号）**：不再用弹窗，整页卡片式管理 9 个平台账号 —— 夸克网盘、UC 网盘、百度网盘、123 云盘、115 网盘、迅雷云盘、移动云盘、蓝奏云、光鸭云盘
  - 每个平台显示登录状态（已登录/未登录）与接入状态（已接入解析 / 仅保存 Cookie），支持展开填写 Cookie、保存、清除、打开官网
  - 夸克：保存后自动调用账号接口在线校验（显示昵称/手机号）并接入直链解析；其余平台先保存 Cookie 备用（`pan_login.json` 新增 `cookies` 映射，兼容旧版 `quark_cookie` 字段），保存提示「该平台暂不支持在线校验，解析时会附带发送」
  - 解析页的「登录云盘 / 云盘账号」「去登录」按钮改为直接切到账号页签

## v1.7.x

### v1.7.2 调整

- Komi Store 详情页去掉历史版本切换（「Release 与版本」多版本按钮行），下载区只展示**最新 Release** 的说明与资产；README 仍保留

### v1.7.1 修复

- **修复中文文件名显示为方块乱码**：等宽字体 Consolas 不含中文字形，更新弹窗「推荐下载」的 `软件管家-1.7.0-x64.msi` 显示成 `□□□□□…`。现在等宽字体族末尾追加微软雅黑作为回退，且 `mono()` 文本含中文时自动改用比例字体；同时修复 YunX 保存文件名输入框、镜像输入框等所有等宽文本处的中文显示

### v1.7.0 新增

- **Komi Store 卡片列表分页**：每个分类/搜索支持「加载更多（已显示 N 个）」继续翻页（每页 24 条，去重追加），到底后显示「已显示全部 N 个仓库」；内置推荐兜底时也可继续翻页（仅首屏）
- **详情页内容补全**：
  - 新增 README 区块：通过 GitHub API 读取仓库 README 原文（失败回退 raw.githubusercontent.com），去图片/HTML 标签后以可滚动纯文本预览
  - Release 说明不再截断（最多 12000 字，滚动区调高到 180px）
  - 新增**历史版本切换**：一次拉取最近 12 个 Release，以版本按钮横排（「最新 vX」+ 历史版本），点击可切换查看对应更新说明、资产列表与分平台下载

## v1.6.x

### v1.6.0 新增

- **Komi Store 按原版布局改版**：卡片回归纯信息卡（图标、名称、仓库、星标、简介、主题标签），**整张卡面可点击**，鼠标悬停高亮边框并进入**整页详情页**（内嵌在主内容区，不再弹窗），左上角「← 返回列表」回到卡片网格
- **详情页分平台下载**：按 Release 资产文件名自动归类为 `Windows / macOS / Linux / 源码 / 其他`，页签显示各平台数量，**默认选中当前运行平台（Windows）**；当前平台无资产时自动回退到有资产的平台并提示
- 当前平台页签内自动标出 ★ 推荐的安装包（.msi > .exe），推荐行提供「下载 / 安装」，其余资产逐项「下载」；非当前平台仅提供「下载」；「安装」= 下载后启动安装器并记录已安装，「下载」只保存到下载目录
- 简介翻译移到详情页右上角（翻译简介 / 显示原文 / 显示译文切换），译文仍缓存在 `komi.json`

## v1.5.x

### v1.5.0 新增

- **Komi Store 卡片升级为统一 2×2 按钮**：`安装最新版`（下载后自动启动安装并记录）/ `下载`（只保存到下载目录，不运行）/ `详情`（Release 说明 + 全部资产列表，逐项选择安装或下载）/ `翻译`（MyMemory 免费接口把英文简介译为中文，译文缓存在 `komi.json`，可切回原文；详情弹窗内同步显示译文与原文）
- **Komi Store 详情弹窗**：显示仓库简介、stars、语言、topics、最近更新日期、最新 Release 版本/发布时间/更新说明/全部附件与大小，自动标星推荐 Windows 安装包，支持任意资产单独「下载」或「安装」
- **YunX 云盘登录**：新增「登录云盘」弹窗，目前支持夸克（粘贴浏览器 Cookie，保存到 `%APPDATA%\SoftwareHub\pan_login.json`，保存后可点「保存并校验」调用夸克账号接口验证）；登录夸克后分享解析与取直链的请求都会带上 Cookie；未登录时列表页提示可「去登录」；其他网盘/磁力仍为识别+打开原链接
- 侧栏左下角仅保留「设置」入口；设置内「项目与更新」新增 GitHub 令牌（可选）

截图：`shots/ui-komi-light.png`、`shots/ui-komi-detail-light.png`、`shots/ui-yunx-login-light.png`、`shots/ui-komi-dark.png`、`shots/ui-komi-detail-dark.png`。

## v1.4.x

### v1.4.1 设置入口精简

- 侧栏左下角精简为单一「设置」入口

### v1.4.0 新增：内嵌 Komi Store 与 YunX

| 模块 | 说明 |
| --- | --- |
| 内嵌 Komi Store（侧栏「内嵌扩展 → Komi Store」） | GitHub 应用发现：按标签（Windows 热门 / 实用工具 / 开发工具 / 最近更新 / 已安装）或关键词调用 GitHub Search API，3 列等高卡片展示描述、语言、topics、stars；点「安装最新版」→ 后台解析仓库最新 Release → `pick_asset` 挑最合适的 Windows 资产（`.msi` > `.exe` > `.zip`，排除 arm/linux/mac/apk/源码/校验文件）→ 复用现有 `Payload::UrlDownload` 多线程分块 + 镜像加速下载 → 自动启动安装器或打开目录；安装记录写入 `%APPDATA%\SoftwareHub\komi.json`，卡片显示「已装 vX」并可「更新 / 重装」；侧栏显示已安装数量。API 限流（匿名 60 次/时、搜索 10 次/分）时自动回退：搜索用内置推荐仓库列表（卡片标「内置推荐」），Release 改为抓取 `github.com/.../releases/latest` + `expanded_assets` 页面解析；设置页可填 GitHub 令牌（只存本机）恢复实时接口 |
| 内嵌 YunX 下载（侧栏「内嵌扩展 → YunX 下载」） | 粘贴分享文本或直链 → `yunx::detect` 自动识别平台与提取码（夸克 / UC / 蓝奏云 / 百度 / 115 / 123 / 139 / 迅雷 / 光鸭 / 磁力 / 视频站 / GitHub / 直链）。直链与 GitHub 链接直接进入「开始下载」（可改文件名），走 **分片并发 + 断点续传** 引擎：`Range` 探测总大小 → 64 块以内分片、每线程独立 `write_all_at` 偏移写 → 进度以 1 MB 粒度写入 `<文件>.shxmeta`，中断/取消后重试只补未完成分片，全部完成删除 meta；GitHub 链路同样走镜像测速排序；保存到 `%USERPROFILE%\Downloads\SoftwareHub\YunX`。夸克分享走匿名接口（`/share/sharepage/token` → `detail` 列表 → `download` 取直链；匿名拿不到直链时给出明确原因并可「打开分享页 ↗」）。其他网盘 / 磁力 / 视频站仅识别并提示打开原链接（不内嵌解析） |

截图：`shots/ui-komi-light.png`、`shots/ui-komi-dark.png`、`shots/ui-yunx-light.png`、`shots/ui-yunx-dark.png`。
自检：`software-hub.exe --selftest out.txt --with-download` 会额外输出 `yunx detect`（7 类样例）、`komi pick_asset`、`komi search`、各仓库 `komi release` / 资产探测，以及一次真实的 YunX 断点续传下载校验。
