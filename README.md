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

> **源码仓库**：Gitee <https://gitee.com/luoronghui/soft-manager> · GitHub <https://github.com/leroylrh/armory>
>
> **下载安装包**：Gitee Releases <https://gitee.com/luoronghui/soft-manager/releases> · GitHub Releases <https://github.com/leroylrh/armory/releases>（每个中位版本只保留最后一个补丁版本）
>
> **版本更新记录**：[CHANGELOG.md](CHANGELOG.md) · **使用与开发指南**：[GUIDE.md](GUIDE.md)

![藏器 · Armory 主界面](assets/screenshots/main-light.png)

## 功能一览

| 模块 | 说明 |
| --- | --- |
| 本机软件 | Windows 已安装软件清单与一键安装 / 更新 / 卸载：278 条内置清单 + 自动发现（自动补全主页 / GitHub 链接）；更新前解析官方安装包并走 YunX 多线程分片下载、校验 SHA256 后静默安装，失败自动回退 `winget upgrade` |
| Komi Store | GitHub 应用发现、分类 / 排行榜 / 关键词搜索、应用详情与 Release / README 预览、资产选择与下载安装；发现流 / 排行榜顺序对齐原版后台，列表缓存、切页恢复滚动位置与触底自动加载 |
| SKILLS（GitHub）仓库 | 以 Komi Store 为模板的独立顶栏页签（桌面端 / Android）：发现、排行榜（趋势 / 新发布 / 热门）、关键词搜索、仓库详情与 README、收藏 / 星标 / 仓库；查询类型固定为 GitHub `topic:agent-skills`，不显示应用平台筛选，改用 SKILLS 专属分类（全部 / 编程开发 / 智能体 / MCP 工具 / 设计创意 / 影音创作 / 写作内容 / 数据研究 / 安全审计 / 办公效率 / 金融商业），发现 / 排行榜 / 搜索均叠加分类词；详情页仅展示仓库信息与 README，不提供下载 / 安装与 Release 资产，不走应用后台索引与内置软件兜底 |
| YunX 下载 | 解析 B 站 / 抖音 / 快手 / 微博 / AcFun / 小红书 / Pixiv 视频与图文、GitHub / 直链 / 网盘分享；多线程分片断点续传；13 个云盘平台账号、网页登录抓 Cookie、网盘浏览 / 上传 / 下载 / 分享管理 |
| Android 客户端 | 原生界面，本机软件、Komi Store、SKILLS 仓库、YunX 下载、设置、任务日志与桌面端能力对齐；本机软件支持更新直接下载 APK 并调起系统安装器；支持主题切换、同步与备份、分享 / 打开链接冷热启动直达解析、后台下载保活并保存到系统公共「下载」目录 |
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

## 更多文档

- 产物与下载、数据与配置、命令行参数、从源码构建、代码结构与发布流程见 [GUIDE.md](GUIDE.md)
- 完整版本更新记录见 [CHANGELOG.md](CHANGELOG.md)
