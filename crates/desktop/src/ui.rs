use crate::appicon;
use crate::download::{self, DlProgress};
use crate::drive;
use crate::komi;
use crate::jobs::{Job, JobStatus, Jobs, Payload};
use crate::model::*;
use crate::selfupdate;
use crate::yunx;
use crate::state::{self, EnvStatus, ScanData};
use crate::sync;
use crate::theme::{self, Palette};
use crate::util;
use crate::video;
use crate::weblogin;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Rect, RichText, ScrollArea,
    Sense, Stroke, Ui, Vec2,
};
use std::collections::HashSet;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 暂时隐藏手动 Cookie / 手动凭证入口；逻辑与面板代码保留，后续改回 true 即可恢复。
const SHOW_MANUAL_CRED_ENTRY: bool = false;

pub const ICON_RGBA: &[u8] = include_bytes!("../../../assets/icon_256.rgba");
/// 大页签应用图标（32×32 RGBA）：Komi Store / YunX 取自各自 GitHub 仓库
const TAB_ICON_KOMI: &[u8] = include_bytes!("../../../assets/tab_komi.rgba");
const TAB_ICON_SKILLS: &[u8] = include_bytes!("../../../assets/tab_skills.rgba");
const TAB_ICON_YUNX: &[u8] = include_bytes!("../../../assets/tab_yunx.rgba");
/// Komi 侧栏「平台」图标（32×32 白色 RGBA 蒙版，tools/make_platform_icons.py 生成）
const PLAT_ICON_ANDROID: &[u8] = include_bytes!("../../../assets/plat_android.rgba");
const PLAT_ICON_WINDOWS: &[u8] = include_bytes!("../../../assets/plat_windows.rgba");
const PLAT_ICON_MACOS: &[u8] = include_bytes!("../../../assets/plat_macos.rgba");
const PLAT_ICON_LINUX: &[u8] = include_bytes!("../../../assets/plat_linux.rgba");
/// 云盘平台品牌 logo（64×64 白色 RGBA 蒙版，实心灰阶化后按主题色 tint）
const PAN_LOGO_QUARK: &[u8] = include_bytes!("../../../assets/pan_logo_quark.rgba");
const PAN_LOGO_UC: &[u8] = include_bytes!("../../../assets/pan_logo_uc.rgba");
const PAN_LOGO_BAIDU: &[u8] = include_bytes!("../../../assets/pan_logo_baidu.rgba");
const PAN_LOGO_123: &[u8] = include_bytes!("../../../assets/pan_logo_123.rgba");
const PAN_LOGO_115: &[u8] = include_bytes!("../../../assets/pan_logo_115.rgba");
const PAN_LOGO_XUNLEI: &[u8] = include_bytes!("../../../assets/pan_logo_xunlei.rgba");
const PAN_LOGO_139: &[u8] = include_bytes!("../../../assets/pan_logo_139.rgba");
const PAN_LOGO_LANZOU: &[u8] = include_bytes!("../../../assets/pan_logo_lanzou.rgba");
const PAN_LOGO_GUANGYA: &[u8] = include_bytes!("../../../assets/pan_logo_guangya.rgba");
const PAN_LOGO_ALIYUN: &[u8] = include_bytes!("../../../assets/pan_logo_aliyun.rgba");
const PAN_LOGO_TIANYI: &[u8] = include_bytes!("../../../assets/pan_logo_tianyi.rgba");
const PAN_LOGO_CHENGTONG: &[u8] = include_bytes!("../../../assets/pan_logo_chengtong.rgba");
const PAN_LOGO_WEBDAV: &[u8] = include_bytes!("../../../assets/pan_logo_webdav.rgba");
/// 视频平台品牌 logo（64×64 白色 RGBA 蒙版，与云盘 logo 同样统一归一化尺寸）
const VIDEO_LOGO_BILIBILI: &[u8] = include_bytes!("../../../assets/video_logo_bilibili.rgba");
const VIDEO_LOGO_XHS: &[u8] = include_bytes!("../../../assets/video_logo_xhs.rgba");
const VIDEO_LOGO_PIXIV: &[u8] = include_bytes!("../../../assets/video_logo_pixiv.rgba");
const CATALOG_JSON: &str = include_str!("../../../assets/catalog.json");
pub const VERSION: &str = armory_core::VERSION;
/// 自动检测更新的间隔（秒）：启动约 2 秒后首次检查，之后每 6 小时
const AUTO_UPDATE_CHECK_SECS: u64 = 6 * 3600;
/// 自动同步间隔（秒）：启动约 5 秒后首次同步，之后每 10 分钟检查一次远端变更
const AUTO_SYNC_SECS: u64 = 600;

/// 顶栏四大页签：本机软件 / Komi Store / SKILLS（GitHub）仓库 / YunX 下载
#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Local,
    Komi,
    Skills,
    Yunx,
}

/// 「本机软件」页签内的二级页签
#[derive(Clone, Copy, PartialEq, Eq)]
enum LocalTab {
    All,
    Update,
    Installed,
    Missing,
    Env,
}

#[derive(Clone, Copy, PartialEq)]
enum ToastKind {
    Info,
    Ok,
    Warn,
    Err,
}

struct Toast {
    text: String,
    kind: ToastKind,
    born: Instant,
    /// true = 新版本提示：点击直接跳转「设置 → 应用更新」，存活时间也更长
    goto_repo: bool,
    life_ms: u64,
}

/// 提示条存活时长（毫秒）
const TOAST_LIFE_MS: u64 = 3600;
/// 提示条最多同时保留几条
const TOAST_MAX: usize = 4;

/// 任务日志卡片上的操作
#[derive(Clone, Copy, PartialEq, Eq)]
enum JobAct {
    Pause,
    Resume,
    Cancel,
    Remove,
    Open,
    OpenDir,
}

#[derive(Clone)]
struct AddForm {
    name: String,
    category: String,
    new_cat: String,
    winget: String,
    cmd: String,
    github: String,
    gh_asset: String,
    download: String,
    path: String,
    desc: String,
    /// 注册表 / winget 显示名匹配正则（编辑内置条目时原样保留）
    match_re: String,
    install_after: bool,
    /// 是否属于「待安装（可选）」清单；编辑时保留原值
    optional: bool,
    /// 行内校验错误：显示在弹窗底部状态栏，重新打开时清空
    error: Option<String>,
}

impl Default for AddForm {
    fn default() -> Self {
        AddForm {
            name: String::new(),
            category: String::new(),
            new_cat: String::new(),
            winget: String::new(),
            cmd: String::new(),
            github: String::new(),
            gh_asset: String::new(),
            download: String::new(),
            path: String::new(),
            desc: String::new(),
            match_re: String::new(),
            install_after: false,
            optional: true,
            error: None,
        }
    }
}

enum ProbeState {
    Idle,
    Running,
    Done(Vec<download::Probe>),
}

/// 设置弹窗的左侧导航页签
#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Appearance,
    Download,
    Komi,
    Repo,
    Rescan,
    Sync,
}

/// 「从 Gitee Release 检查新版」的状态机
enum UpdateState {
    Idle,
    Checking,
    Done(Result<selfupdate::ReleaseInfo, String>),
}

impl UpdateState {
    /// 远端版本是否比当前新
    fn newer(&self) -> Option<&selfupdate::ReleaseInfo> {
        match self {
            UpdateState::Done(Ok(info)) if selfupdate::is_newer(&info.version, VERSION) => Some(info),
            _ => None,
        }
    }
}

/// 内嵌 Komi Store：GitHub 应用发现流的加载状态
#[derive(Clone)]
enum KomiFeed {
    Idle,
    Loading,
    Done(Result<Vec<komi::Repo>, String>),
}

/// 内嵌 Komi Store：详情页（整页内嵌）里 Release 的加载状态
#[derive(Clone)]
enum KomiDetailState {
    Loading,
    Done(Result<Vec<komi::Release>, String>),
}

/// Komi Store / SKILLS 发现流 / 排行榜的请求标识：子页签 + 关键词 + 平台 + 分类 + SKILLS 分类 + 榜单 + 查询类型
/// （回包时与当前值比对，丢弃过期结果；两类工作区的列表缓存也按查询类型与分类隔离）
type KomiKey = (
    usize,
    String,
    komi::FeedPlatform,
    komi::FeedCategory,
    komi::SkillCategory,
    Option<komi::RankChart>,
    komi::QueryKind,
);

/// Komi Store 页签编号：0 = 发现（平台 + 分类发现流），4 = 已安装，5 = 收藏，6 = 排行榜（复刻 Komi Store Top Charts）
const KOMI_TAB_RANK: usize = 6;
/// 我的 · GitHub 星标仓库
const KOMI_TAB_STARRED: usize = 7;
/// 我的 · GitHub 仓库
const KOMI_TAB_REPOS: usize = 8;

/// 是否走 GitHub Search 列表流（发现 / 排行榜）
fn komi_is_feed_tab(tab: usize) -> bool {
    tab == 0 || tab == KOMI_TAB_RANK
}

/// 「星标 / 仓库」页签对应的数组下标（0 = 星标，1 = 仓库）
fn komi_gh_idx(tab: usize) -> Option<usize> {
    match tab {
        KOMI_TAB_STARRED => Some(0),
        KOMI_TAB_REPOS => Some(1),
        _ => None,
    }
}

/// Komi Store「我的 · 星标 / 仓库」列表状态
#[derive(Clone)]
enum KomiGhFeed {
    NotLoggedIn,
    Loading,
    Done(Result<(Vec<komi::Repo>, bool), String>),
}

/// Komi 发现流 / 排行榜列表缓存快照（切页签/平台/分类再切回时恢复列表与滚动位置）
#[derive(Clone)]
struct KomiFeedSnap {
    repos: Vec<komi::Repo>,
    page: usize,
    has_more: bool,
    scroll_y: f32,
}

/// Komi「我的 · 星标 / 仓库」列表缓存快照
#[derive(Clone)]
struct KomiGhSnap {
    repos: Vec<komi::Repo>,
    page: usize,
    has_more: bool,
    scroll_y: f32,
}

/// Komi 卡片列表触底自动加载下一页的触发距离：距底部 ≤ 该像素即请求下一页
const KOMI_AUTOLOAD_GAP: f32 = 240.0;

/// 排行榜卡片角标（热门：#名次；新发布：NEW）
struct KomiBadge {
    text: String,
    bg: Color32,
    fg: Color32,
}

/// Komi Store 后台线程回传消息
enum KomiRes {
    Feed {
        key: KomiKey,
        res: Result<(Vec<komi::Repo>, bool), String>,
    },
    More {
        key: KomiKey,
        page: usize,
        res: Result<(Vec<komi::Repo>, bool), String>,
    },
    Release {
        full_name: String,
        res: Result<(komi::Release, Option<usize>), String>,
    },
    Detail {
        full_name: String,
        res: Result<Vec<komi::Release>, String>,
    },
    Readme {
        full_name: String,
        res: Result<String, String>,
    },
    ReadmeTr {
        full_name: String,
        /// 原文（成功后写入文本级翻译缓存）
        source: String,
        res: Result<String, String>,
    },
    /// Release 说明翻译完成：key = `full_name@tag`
    ReleaseTr {
        key: String,
        /// 原文（成功后写入文本级翻译缓存）
        source: String,
        res: Result<String, String>,
    },
    StarStatus {
        full_name: String,
        res: Result<bool, String>,
    },
    RepoMeta {
        full_name: String,
        res: Result<komi::Repo, String>,
    },
    Star {
        full_name: String,
        res: Result<bool, String>,
    },
    /// 我的 · 星标 / 仓库列表：idx 0 = 星标，1 = 仓库
    GithubList {
        idx: usize,
        gen: u64,
        page: usize,
        res: Result<(Vec<komi::Repo>, bool), String>,
    },
}

/// 内嵌 YunX 下载页的状态
#[derive(Clone)]
enum YunxUi {
    Idle,
    Parsing(String),
    /// 分享解析结果：可进入子文件夹、勾选下载、转存到网盘
    Share(ShareUi),
    /// 已登录个人网盘浏览器
    Drive(DriveUi),
    Direct {
        url: String,
    },
    /// 视频平台解析结果（B 站 / 抖音 / 快手 / 微博 / AcFun / 小红书 / Pixiv）
    Video(video::VideoResult),
    Error(String),
}

#[derive(Clone)]
struct ShareUi {
    platform: yunx::Platform,
    url: String,
    ctx: drive::ShareCtx,
    /// 当前目录路径栈：(目录 id, 显示名)，空表示分享根目录
    trail: Vec<(String, String)>,
    files: Vec<drive::Entry>,
    selected: std::collections::HashSet<String>,
    error: String,
}

#[derive(Clone)]
struct DriveUi {
    platform: yunx::Platform,
    trail: Vec<(String, String)>,
    files: Vec<drive::Entry>,
    selected: std::collections::HashSet<String>,
    error: String,
}

/// 网盘 / 分享后台线程回传消息
enum DriveMsg {
    ShareParsed {
        platform: yunx::Platform,
        url: String,
        res: Result<(drive::ShareCtx, Vec<drive::Entry>), String>,
    },
    Listed {
        gen: u64,
        trail: Vec<(String, String)>,
        res: Result<Vec<drive::Entry>, String>,
        ctx: Option<drive::ShareCtx>,
    },
    Dl {
        items: Vec<(String, Result<drive::DlSpec, String>)>,
        /// 文件夹批量下载时：线程侧已枚举完文件夹，界面侧统一打开一次该本地目录（空则按普通文件处理）
        open_dir: Option<std::path::PathBuf>,
    },
    Done {
        title: String,
        res: Result<(), String>,
    },
    /// 移动弹窗里浏览目标文件夹的结果
    MoveListed {
        gen: u64,
        res: Result<Vec<drive::Entry>, String>,
    },
    /// 创建分享链接的结果
    ShareDone {
        title: String,
        res: Result<drive::ShareOut, String>,
    },
}

/// 网盘文件预览后台线程回传
struct PreviewMsg {
    id: String,
    name: String,
    res: Result<std::path::PathBuf, String>,
}

pub struct App {
    base: Catalog,
    custom: CustomFile,
    entries: Vec<Entry>,
    categories: Vec<Category>,
    settings: Settings,
    settings_backup: Settings,

    sys_light: bool,
    dark: bool,
    pal: Palette,
    last_theme_poll: Instant,

    view: View,
    local_tab: LocalTab,
    cat: Option<String>,
    search: String,

    scan: Option<ScanData>,
    scanning: bool,
    scan_tx: Sender<ScanData>,
    scan_rx: Receiver<ScanData>,
    rescan_flag: Arc<AtomicBool>,
    /// 自动发现条目的链接补全：后台查询结果回传（键 → 链接信息）
    link_tx: Sender<(String, state::LinkInfo)>,
    link_rx: Receiver<(String, state::LinkInfo)>,
    /// 已查询过的链接结果缓存（appdata/link_cache.json）
    link_cache: std::collections::HashMap<String, state::LinkInfo>,
    /// 正在后台查询的键
    link_pending: HashSet<String>,
    /// 手动「重新查找主页 / GitHub」结果通道与状态（按条目 id 跟踪，绕过旧缓存）
    relink_tx: Sender<(String, Result<state::LinkInfo, String>)>,
    relink_rx: Receiver<(String, Result<state::LinkInfo, String>)>,
    relink_pending: HashSet<String>,
    relink_form_entry: Option<String>,
    relink_form_msg: Option<String>,

    jobs: Arc<Jobs>,
    jobs_open: bool,
    /// 任务队列定时落盘（运行中的任务刷新进度与日志）
    last_jobs_save: Instant,
    /// 任务日志里点「删除」且任务带下载文件时，等待确认的弹窗对象
    jobs_del_confirm: Option<Arc<Job>>,
    /// 重复点下载 / 安装时命中的已有任务：弹窗让用户选「继续下载 / 重新下载 / 跳至任务 / 取消」
    jobs_dup: Option<Arc<Job>>,
    /// 「跳至任务（定位本文件）」：任务 id + 高亮截止时间；任务面板据此滚到卡片并琥珀色描边
    jobs_focus: Option<(u64, Instant)>,
    /// 本次 focus 是否已经滚动定位过（避免每帧重复滚动）
    jobs_focus_scrolled: bool,
    /// 点「卸载」后等待确认的条目：确认后按设置交给系统或任务卸载
    uninstall_confirm: Option<Entry>,

    toasts: Vec<Toast>,
    /// 「全部暂停」已经用汇总提示覆盖的任务 id：这些任务随后触发的 Paused 事件不再逐条弹提示
    quiet_pause_ids: HashSet<u64>,
    /// 任务卸载（task_uninstall 开启时）winget 卸载任务 id → (软件名, 备选卸载命令)：
    /// winget 卸载失败时自动改用注册表 / 安装目录里的卸载程序
    uninstall_fallback: std::collections::HashMap<u64, (String, Option<String>)>,

    add_open: bool,
    add: AddForm,
    /// Some(id) = 正在编辑该条目；None = 新增模式
    edit_id: Option<String>,
    settings_open: bool,
    settings_tab: SettingsTab,
    probe_state: ProbeState,
    probe_rx: Option<Receiver<Vec<download::Probe>>>,

    update_state: UpdateState,
    update_rx: Option<Receiver<Result<selfupdate::ReleaseInfo, String>>>,
    update_open: bool,
    /// 这次检查是否由「自动检测更新」触发（自动检查发现新版只提示、不自动弹窗）
    update_check_auto: bool,
    /// 下一次自动检测更新的时间点（None = 尚未启动计时）
    next_auto_check: Option<Instant>,

    // ---- 内嵌 Komi Store ----
    komi_file: komi::KomiFile,
    /// 0 = 发现（平台 + 分类发现流），4 = 已安装，5 = 收藏，6 = 排行榜（趋势 / 新发布 / 热门）
    komi_tab: usize,
    komi_query: String,
    /// 侧栏「平台」选中项（单选，默认当前平台）
    komi_platform: komi::FeedPlatform,
    /// 侧栏「分类」选中项（单选，Komi Store 应用分类）
    komi_category: komi::FeedCategory,
    /// 侧栏「分类」选中项（单选，SKILLS 仓库专属分类）
    komi_skill_category: komi::SkillCategory,
    /// 排行榜当前榜单（复刻 Komi Store Top Charts：趋势 / 新发布 / 热门）
    komi_rank: komi::RankChart,
    /// 切换筛选 / 榜单 / 页签后，下一帧把列表滚动区或详情滚动区重置到顶部
    komi_list_scroll_top: bool,
    komi_detail_scroll_top: bool,
    /// 仅用于截图验证滚动：--demo-scroll=<px> 指定重置到顶时的初始偏移（0 = 顶部）
    demo_scroll: f32,
    komi_key: KomiKey,
    /// 侧栏平台图标（android / windows / macos / linux）
    plat_icons: std::collections::HashMap<&'static str, egui::TextureHandle>,
    /// 云盘平台品牌 logo 蒙版（quark / uc / baidu / 123 / 115 / xunlei / 139 / lanzou / guangya）
    pan_logos: std::collections::HashMap<&'static str, egui::TextureHandle>,
    komi_feed: KomiFeed,
    komi_res_tx: Sender<KomiRes>,
    komi_res_rx: Receiver<KomiRes>,
    /// full_name -> download_only（点击安装/下载后等待 Release 解析返回）
    komi_busy: std::collections::HashMap<String, bool>,
    komi_pending: Vec<(u64, komi::InstalledItem)>,
    komi_detail: Option<(komi::Repo, KomiDetailState)>,
    /// 详情页下载区选中的平台（默认当前平台）
    komi_plat: &'static str,
    /// 详情页选中的 Release 下标（0 = 最新版，其余为历史版本）
    komi_rel_idx: usize,
    /// 详情页 README（None = 加载中）
    komi_readme: Option<Result<String, String>>,
    /// 卡片列表当前已加载到第几页 / 是否还有下一页 / 是否正在加载下一页
    komi_page: usize,
    komi_has_more: bool,
    komi_more_loading: bool,
    /// 新一次搜索 / 刷新 / 切换筛选进行中：保留旧列表不清空，仅在顶部显示细加载条
    komi_feed_refreshing: bool,
    /// 触底自动加载下一页：上次自动触发时的滚动偏移。None = 允许在触底时自动加载；
    /// Some(y) = 已在该偏移触发过，需用户继续滚动（偏移变化）或成功追加新条目后才再次触发，避免失败时反复请求
    komi_auto_more_y: Option<f32>,
    /// 我的 · 星标（下标 0）/ 仓库（下标 1）列表状态与分页
    komi_gh_feed: [KomiGhFeed; 2],
    komi_gh_page: [usize; 2],
    komi_gh_more_busy: [bool; 2],
    komi_gh_gen: [u64; 2],
    /// 星标/仓库触底自动加载：上次触发偏移锁定与失败重试标记
    komi_gh_auto_more_y: [Option<f32>; 2],
    komi_gh_more_failed: [bool; 2],
    /// Komi 子页签/平台/分类切换时的列表缓存与滚动位置保存/恢复
    komi_feed_cache: std::collections::HashMap<KomiKey, KomiFeedSnap>,
    komi_gh_cache: [Option<KomiGhSnap>; 2],
    komi_scroll_y: f32,
    komi_scroll_restore: Option<f32>,
    /// Komi 详情 Release / README 缓存（key 为小写 full_name；只缓存成功结果，重开先秒显再后台刷新）
    komi_rel_cache: std::collections::HashMap<String, Vec<komi::Release>>,
    komi_readme_cache: std::collections::HashMap<String, String>,
    /// 仅用于截图验证触底自动加载：强制把列表滚到底，直到加载到该页（0 = 关闭）
    komi_demo_bottom: usize,
    komi_tr_rx: Option<Receiver<(String, String, Result<String, String>)>>,
    komi_tr_busy: HashSet<String>,
    /// 已翻译但用户切回「原文」显示的仓库
    komi_orig: HashSet<String>,
    /// 简介翻译队列（自动翻译卡片 / 详情时串行逐条翻译；bool = 是否自动翻译触发）
    komi_tr_queue: std::collections::VecDeque<(String, String, bool)>,
    komi_tr_queued: HashSet<String>,
    /// 简介自动翻译失败的仓库（本次运行内不再自动重试，手动点「翻译」可重试）
    komi_tr_failed: HashSet<String>,
    /// 上一次发起简介翻译的时刻（自动翻译按 1.2s 间隔串行，避免瞬时连发触发 MyMemory 限流）
    komi_tr_last_at: Option<Instant>,
    /// 当前进行中的简介翻译是否为自动触发（自动失败静默记入失败集，不弹红条）
    komi_tr_active_auto: bool,
    /// README / RELEASE 翻译中 / 已翻译但用户切回原文显示的仓库
    komi_readme_tr_busy: HashSet<String>,
    komi_readme_orig: HashSet<String>,
    /// README / RELEASE 自动翻译失败标记（避免每帧重试导致提示刷屏；手动按钮仍可重试）
    komi_readme_tr_failed: HashSet<String>,
    komi_readme_tr_active_auto: bool,
    /// Release 说明翻译中 / 已翻译但用户切回原文显示的 key（`full_name@tag`）
    komi_rel_tr_busy: HashSet<String>,
    komi_rel_orig: HashSet<String>,
    komi_rel_tr_failed: HashSet<String>,
    komi_rel_tr_active_auto: bool,
    /// 暂停提示是否已弹过（同一暂停周期只提示一次）
    komi_tr_pause_notified: bool,
    /// 文本级翻译缓存（translate_cache.json）：scope:原文哈希 → 译文；缓存命中不消耗接口额度
    tr_cache: komi::TrCache,
    /// 当前详情页仓库是否已 Star（GitHub 账号，需令牌）
    komi_starred: std::collections::HashMap<String, bool>,
    komi_star_busy: bool,
    /// 大页签应用图标（本机 = 软件自身 icon，Komi / Skills / YunX = 各自图标）
    tab_icon_local: Option<egui::TextureHandle>,
    tab_icon_komi: Option<egui::TextureHandle>,
    tab_icon_skills: Option<egui::TextureHandle>,
    tab_icon_yunx: Option<egui::TextureHandle>,
    /// Komi Store 卡片图标：owner 头像（GitHub）内存纹理 + 下载中 / 失败集合
    komi_icons: std::collections::HashMap<String, egui::TextureHandle>,
    komi_icons_pending: HashSet<String>,
    komi_icons_failed: HashSet<String>,
    komi_icon_tx: Sender<(String, Result<Vec<u8>, String>)>,
    komi_icon_rx: Receiver<(String, Result<Vec<u8>, String>)>,
    /// 本机软件卡片图标：来源缓存键（路径|索引）→ 提取出的图标纹理 / 请求中 / 失败集合
    local_icons: std::collections::HashMap<String, egui::TextureHandle>,
    local_icons_pending: HashSet<String>,
    local_icons_failed: HashSet<String>,
    local_icon_tx: Sender<(String, appicon::IconSrc)>,
    local_icon_rx: Receiver<(String, Option<(u32, u32, Vec<u8>)>)>,
    /// 点关闭按钮后的「最小化 / 退出」确认弹窗
    close_dialog: bool,
    allow_close: bool,
    /// 关闭确认弹窗里「记住我的选择」勾选状态
    close_remember: bool,

    // ---- 内嵌 YunX 下载 ----
    yunx_input: String,
    yunx_favs: Vec<yunx::FavItem>,
    yunx_state: YunxUi,
    yunx_ctx: Option<yunx::QuarkCtx>,
    yunx_rx: Option<Receiver<Result<(yunx::QuarkCtx, Vec<yunx::PanFile>), String>>>,
    /// 视频平台后台解析
    video_rx: Option<Receiver<Result<video::VideoResult, String>>>,
    yunx_dl_rx: Option<Receiver<Result<(String, String), String>>>,
    yunx_filename: String,
    yunx_resolving: Option<String>,
    yunx_last_url: String,
    // 云盘登录（夸克 Cookie）
    yunx_tab: usize,
    pan_login: yunx::PanLogin,
    /// 账号页当前正在编辑的平台 key（quark / uc / baidu / …）
    pan_edit_platform: String,
    pan_cookie_edit: String,
    /// 本次登录是否作为「添加账号」写入新行（false = 覆盖主账号那一行）
    pan_add_new: bool,
    /// 账号资料 / 容量缓存：账号行 id -> 校验结果
    pan_infos: std::collections::HashMap<String, drive::AccountInfo>,
    pan_info_tx: Sender<Vec<(String, String, drive::AccountInfo)>>,
    pan_info_rx: Receiver<Vec<(String, String, drive::AccountInfo)>>,
    pan_info_inflight: usize,
    pan_info_busy: bool,
    pan_info_loaded: bool,
    /// 账号详情弹窗（平台 key；空 = 未打开）
    pan_modal: String,
    pan_modal_expand: bool,
    /// 弹窗内正在改备注的账号行 (id, 输入)
    pan_rename: Option<(String, String)>,
    /// 弹窗内等待二次确认退出的账号行 id
    pan_kick_confirm: String,
    /// 账号密码登录弹窗（平台 key；空 = 未打开）与表单
    pan_pwd_key: String,
    pan_pwd_name: String,
    pan_pwd_url: String,
    pan_pwd_user: String,
    pan_pwd_pass: String,
    pan_pwd_busy: bool,
    pan_pwd_rx: Option<Receiver<Result<String, String>>>,
    /// 正在进行的云盘「网页登录」窗口（内嵌 WebView2 自动获取 Cookie）
    pan_web: Option<weblogin::WebLoginSession>,

    // ---- 网盘浏览 / 分享子目录 ----
    drive_rx: Option<Receiver<DriveMsg>>,
    /// 移动目标目录浏览 / 创建分享链接等弹窗用的独立后台通道（不干扰主列表加载状态）
    drive_aux_rx: Option<Receiver<DriveMsg>>,
    drive_gen: u64,
    drive_busy: bool,
    /// 新建文件夹输入框
    drive_creating: bool,
    drive_new_name: String,
    /// 重命名中的条目：(条目 id, 新名称)
    drive_edit: Option<(String, String)>,
    /// 等待确认删除的条目
    drive_confirm_del: Vec<drive::Entry>,
    /// 网盘列表排序：0 名称升序 / 1 名称降序 / 2 大小降序 / 3 大小升序（文件夹始终在前）
    drive_sort: u8,
    /// 网盘内搜索：按名称筛选当前目录的内容（不递归子目录）
    drive_search: String,
    /// 是否处于「多选」模式（默认关闭：不显示复选框，避免一进网盘就像批量管理）
    drive_multi: bool,
    /// 移动弹窗：待移动条目（非空 = 弹窗打开）
    drive_move_entries: Vec<drive::Entry>,
    drive_move_trail: Vec<(String, String)>,
    drive_move_dirs: Vec<drive::Entry>,
    drive_move_busy: bool,
    drive_move_err: String,
    drive_move_gen: u64,
    /// 分享弹窗
    drive_share_open: bool,
    drive_share_busy: bool,
    drive_share_entry: Option<drive::Entry>,
    drive_share_url: String,
    drive_share_pwd: String,
    drive_share_err: String,
    drive_share_period: u32,

    // ---- 网盘文件上传（工具栏「上传文件」/ 拖入窗口 / Ctrl+V 粘贴；进度显示在任务队列）----
    /// 上传完成后的延迟刷新时间点（网盘列表有短暂缓存，稍后再刷一次）：（到期时间, 平台, 目标目录）
    drive_upload_refresh_at: Option<(Instant, yunx::Platform, String)>,
    /// Ctrl+V 粘贴上传的按键边沿检测（按住不放只触发一次）
    drive_paste_key_held: bool,

    // ---- 网盘文件预览（行内「预览」：下载到本地缓存后交给系统默认程序打开）----
    drive_preview_rx: Option<Receiver<PreviewMsg>>,
    /// 正在加载预览的条目 id（用于按钮禁用 / 「加载中」提示）
    drive_previewing: Option<String>,

    // ---- 调试截图（--shot=<png> / --shot-delay=<ms>）：延迟后用 eframe 截图接口保存并退出 ----
    shot_path: Option<String>,
    shot_delay_ms: u64,
    shot_at: Option<Instant>,
    shot_requested: bool,
    /// 上次检测到的剪贴板文本（去重，避免重复弹提示）
    last_clipboard: String,
    last_clipboard_poll: Instant,
    /// 解析页上方的剪贴板建议条文本（对应 YunX ResolveScreen 的 ClipboardSuggestCard）
    clipboard_suggest: Option<String>,
    /// 被用户点「忽略」的剪贴板文本：同一链接不再反复建议
    clipboard_ignored: String,
    /// 启动参数 `--no-clipboard`：演示 / 截图时关闭剪贴板检测（不写入设置）
    clipboard_disabled: bool,

    // ---- 数据导出 / 导入与同步 ----
    sync_rx: Option<Receiver<(sync::SyncConfig, Result<sync::SyncReport, String>)>>,
    sync_test_rx: Option<Receiver<(sync::SyncConfig, Result<String, String>)>>,
    sync_busy: bool,
    /// 同步页密码框是否明文显示（眼睛按钮切换）
    sync_password_visible: bool,
    sync_webdav_pass_visible: bool,
    /// 导出 / 导入结果提示文本（显示在导出区下方）
    sync_notice: String,
    /// 同步 / 测试连接结果提示（显示在同步按钮下方）
    sync_run_notice: String,
    /// 上次同步结果摘要
    sync_last_text: String,
    /// 下一次自动同步的时间点
    next_auto_sync: Option<Instant>,
    /// 同步配置保存/应用后触发的防抖自动同步时间点
    cfg_auto_sync_at: Option<Instant>,
    /// 设置自动保存防抖：最近一次设置变更的时间点与内容指纹
    settings_dirty_at: Option<Instant>,
    settings_dirty_sig: String,

    ui_ctx: egui::Context,
}

/// 云盘平台主账号的展示名（主账号优先，昵称 > 脱敏账号名；未登录 / 无数据返回空串）
fn pan_primary_display_name(login: &crate::yunx::PanLogin, key: &str) -> String {
    let accounts = login.accounts_of(key);
    if accounts.is_empty() {
        return String::new();
    }
    let primary_id = login.primary_id(key);
    let a = accounts
        .iter()
        .find(|a| a.id == primary_id)
        .unwrap_or(&accounts[0]);
    let n = a.display_name();
    if n.is_empty() {
        String::new()
    } else if a.remark.trim().is_empty() && a.nickname.trim().is_empty() {
        drive::mask_account(&n)
    } else {
        n
    }
}

fn sync_cfg_signature(s: &Settings) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}",
        s.sync_kind,
        s.sync_folder,
        s.sync_webdav_url,
        s.sync_webdav_user,
        s.sync_webdav_pass,
        s.sync_pan_platform,
        s.sync_pan_dir,
        s.sync_password
    )
}

fn bold(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text).size(size).color(color).family(FontFamily::Name("bold".into()))
}
fn reg(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text).size(size).color(color)
}
fn mono(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    let t: String = text.into();
    // 等宽字体不含中文字形：文本含中文/全角字符时改用比例字体，避免显示成方块乱码
    if t.chars().any(|c| (c as u32) >= 0x2E80) {
        RichText::new(t).size(size).color(color)
    } else {
        RichText::new(t).size(size).color(color).family(FontFamily::Monospace)
    }
}
/// 输入框占位提示：独立「hint」字体族（拉丁斜体 + 中文楷体）+ 更小字号 + 弱化颜色，
/// 与输入内容的常规字体明显区分，避免把示例文字误看成已填写的值。
/// 搜索框右侧的「×」清除按钮：输入框有内容时才显示，点击清空。
fn search_clear_x(ui: &mut egui::Ui, pal: &Palette, text: &mut String) -> bool {
    if text.is_empty() {
        return false;
    }
    let resp = ui
        .add(
            egui::Label::new(egui::RichText::new("×").size(15.0).color(pal.muted))
                .sense(egui::Sense::click()),
        )
        .on_hover_text("清空");
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        text.clear();
        true
    } else {
        false
    }
}

fn hint(text: impl Into<String>, pal: &Palette) -> RichText {
    RichText::new(text).size(13.0).color(pal.muted).family(FontFamily::Name("hint".into()))
}

/// 密码输入框右侧的眼睛按钮：点击切换显示 / 隐藏密码（纯绘制图标，不依赖 emoji 字体）
fn eye_toggle_button(ui: &mut Ui, pal: &Palette, visible: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(34.0, 30.0), Sense::click());
    let bg = if resp.hovered() { pal.panel_hover } else { pal.panel };
    let border = if resp.hovered() { pal.border_strong } else { pal.border };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(6), bg);
    p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, border), egui::StrokeKind::Inside);
    let c = rect.center();
    let col = if visible { pal.text } else { pal.muted };
    let rx = 7.5_f32;
    let ry = 4.6_f32;
    let mut poly = Vec::with_capacity(26);
    for i in 0..=12 {
        let t = -1.0 + 2.0 * i as f32 / 12.0;
        poly.push(egui::pos2(c.x + t * rx, c.y - (1.0 - t * t).sqrt() * ry));
    }
    for i in (1..12).rev() {
        let t = -1.0 + 2.0 * i as f32 / 12.0;
        poly.push(egui::pos2(c.x + t * rx, c.y + (1.0 - t * t).sqrt() * ry));
    }
    p.add(egui::Shape::closed_line(poly, Stroke::new(1.3, col)));
    p.circle_stroke(c, 2.3, Stroke::new(1.3, col));
    p.circle_filled(c, 1.0, col);
    if !visible {
        p.line_segment(
            [egui::pos2(c.x - 6.5, c.y + 5.5), egui::pos2(c.x + 6.5, c.y - 5.5)],
            Stroke::new(1.5, col),
        );
    }
    resp.on_hover_text(if visible { "隐藏密码" } else { "显示密码" })
}

/// 带显示/隐藏眼睛按钮的密码输入框；返回内容是否变更
fn password_field_with_eye(
    ui: &mut Ui,
    pal: &Palette,
    value: &mut String,
    visible: &mut bool,
    placeholder: &str,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let w = (ui.available_width() - 34.0).max(120.0);
        let r = ui.add(
            egui::TextEdit::singleline(value)
                .password(!*visible)
                .hint_text(hint(placeholder, pal))
                .desired_width(w),
        );
        changed = r.changed();
        if eye_toggle_button(ui, pal, *visible).clicked() {
            *visible = !*visible;
            ui.ctx().request_repaint();
        }
    });
    changed
}

#[derive(Clone, Copy, PartialEq)]
enum Btn {
    Primary,
    Soft,
    Ghost,
    Warn,
    Danger,
}

fn button(ui: &mut Ui, pal: &Palette, label: &str, kind: Btn) -> egui::Response {
    button_ex(ui, pal, label, kind, 0.0)
}

/// 固定最小宽度的按钮（侧栏底部「项目仓库 / 检查新版」两枚并排用）
fn button_w(ui: &mut Ui, pal: &Palette, label: &str, kind: Btn, width: f32) -> egui::Response {
    button_ex(ui, pal, label, kind, width)
}

/// 自绘普通按钮：悬停时变色/描边，按下时反色底 + 强调描边 + 文字下沉，和卡片内按钮一致
fn button_ex(ui: &mut Ui, pal: &Palette, label: &str, kind: Btn, min_w: f32) -> egui::Response {
    let font = FontId::proportional(12.5);
    let tw = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font.clone(), pal.text).size().x);
    let pad = ui.spacing().button_padding;
    let w = (tw + pad.x * 2.0).max(min_w);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    let hovered = resp.hovered();
    let pressed = resp.is_pointer_button_down_on();
    let (fill, stroke, fg, sw) = button_visual(pal, kind, hovered, pressed);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(6), fill);
    p.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(sw, stroke),
        egui::StrokeKind::Inside,
    );
    p.text(
        rect.center() + Vec2::new(0.0, if pressed { 0.5 } else { 0.0 }),
        Align2::CENTER_CENTER,
        label,
        font,
        fg,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 任务日志里的紧凑按钮（可置灰）：暂停 / 开始 / 删除 / 打开 / 打开所在目录 等
/// 统一黑白中性配色：主操作为黑底白字（深色主题自动反转为白底黑字），其余为白底描边
fn job_btn(ui: &mut Ui, pal: &Palette, label: &str, kind: Btn, enabled: bool) -> egui::Response {
    job_btn_fill(ui, pal, label, kind, enabled, 0.0)
}

/// 等宽撑满版任务按钮（用于卡片底部整行按钮）
fn job_btn_fill(
    ui: &mut Ui,
    pal: &Palette,
    label: &str,
    kind: Btn,
    enabled: bool,
    width: f32,
) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        let font = FontId::proportional(11.5);
        let tw = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font.clone(), pal.text).size().x);
        let pad = ui.spacing().button_padding;
        let w = (tw + pad.x * 2.0).max(width);
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::click());
        let hovered = resp.hovered();
        let pressed = resp.is_pointer_button_down_on();
        let (fill, mut stroke, fg, sw) = button_visual(pal, kind, hovered, pressed);
        if matches!(kind, Btn::Primary) && !hovered && !pressed {
            stroke = pal.accent;
        }
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(6), fill);
        p.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(sw, stroke),
            egui::StrokeKind::Inside,
        );
        p.text(
            rect.center() + Vec2::new(0.0, if pressed { 0.5 } else { 0.0 }),
            Align2::CENTER_CENTER,
            label,
            font,
            fg,
        );
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    })
    .inner
}

fn pill(ui: &mut Ui, text: &str, bg: Color32, fg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(7, 3))
        .show(ui, |ui| {
            ui.label(reg(text, 11.5, fg));
        });
}

fn cat_chip(ui: &mut Ui, text: &str, bg: Color32, fg: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::new((size * 0.42).clamp(12.0, 14.0), FontFamily::Name("bold".into())),
        fg,
    );
}

/// 在指定中心点绘制云盘/视频平台标识：直接使用应用原版全彩 Logo（透明底，按 Logo 自身形状原样绘制），
/// 已登录不透明、未登录 45% 透明度；无图标资源时回退为圆形首字（与原版 YunX 一致）
fn pan_logo_paint_at(
    ui: &egui::Ui,
    center: egui::Pos2,
    tex: Option<&egui::TextureHandle>,
    label: &str,
    logged: bool,
    pal: &Palette,
    size: f32,
) {
    let rect = Rect::from_center_size(center, Vec2::splat(size));
    if let Some(tex) = tex {
        let tint = if logged { Color32::WHITE } else { Color32::from_white_alpha(115) };
        ui.painter().image(
            tex.id(),
            rect,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            tint,
        );
    } else {
        let (bg, fg) = if logged { (pal.accent, pal.accent_text) } else { pal.chip[2] };
        ui.painter().circle_filled(rect.center(), size * 0.5, bg);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            cat_char(label),
            FontId::new((size * 0.42).clamp(12.0, 14.0), FontFamily::Name("bold".into())),
            fg,
        );
    }
}

/// 云盘/视频平台标识（占据布局槽位版，用于弹窗标题等行内场景）
fn pan_logo_chip(ui: &mut Ui, tex: Option<&egui::TextureHandle>, label: &str, logged: bool, pal: &Palette, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    pan_logo_paint_at(ui, rect.center(), tex, label, logged, pal, size);
}

fn progress_bar(ui: &mut Ui, pal: &Palette, frac: f32, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 4.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(2), pal.border);
    let w = rect.width() * frac.clamp(0.0, 1.0);
    if w > 0.5 {
        let r = Rect::from_min_size(rect.min, Vec2::new(w.max(4.0).min(rect.width()), rect.height()));
        ui.painter().rect_filled(r, CornerRadius::same(2), pal.accent);
    }
}

/// 列表顶部细加载条（搜索 / 刷新时保留旧列表，用来回滑动的高亮条表示正在更新）
fn slim_loading_bar(ui: &mut Ui, pal: &Palette, ctx: &egui::Context) {
    let w = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 3.0), Sense::hover());
    let radius = CornerRadius::same(2);
    ui.painter().rect_filled(rect, radius, pal.border);
    let band = (rect.width() * 0.28).max(48.0);
    let t = ctx.input(|i| i.time) as f32;
    let x = rect.left() - band + (t * 0.55).fract() * (rect.width() + band);
    let inter = Rect::from_min_max(
        egui::pos2(x.max(rect.left()), rect.top()),
        egui::pos2((x + band).min(rect.right()), rect.bottom()),
    );
    if inter.width() > 0.5 {
        ui.painter().with_clip_rect(rect).rect_filled(inter, radius, pal.sky);
    }
    ctx.request_repaint();
}

/// 任务队列用 8px 圆角进度条；`phase` 为 Some 时显示来回滑动的 indeterminate 动画（安装 / 命令等无精确进度的任务）
fn job_progress_bar(ui: &mut Ui, pal: &Palette, frac: f32, width: f32, color: Color32, phase: Option<f32>) {
    let h = 8.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, h), Sense::hover());
    let radius = CornerRadius::same(4);
    ui.painter().rect_filled(rect, radius, pal.border);
    if let Some(t) = phase {
        let band = (rect.width() * 0.34).max(36.0);
        let x = rect.left() - band + t.fract() * (rect.width() + band);
        let inter = Rect::from_min_max(
            egui::pos2(x.max(rect.left()), rect.top()),
            egui::pos2((x + band).min(rect.right()), rect.bottom()),
        );
        if inter.width() > 0.5 {
            let p = ui.painter().with_clip_rect(rect);
            p.rect_filled(inter, radius, color);
        }
    } else {
        let w = rect.width() * frac.clamp(0.0, 1.0);
        if w > 0.5 {
            let r = Rect::from_min_size(rect.min, Vec2::new(w.max(6.0).min(rect.width()), rect.height()));
            ui.painter().rect_filled(r, radius, color);
        }
    }
}

/// 时长 / 剩余时间：23秒 / 1分23秒 / 1时18分58秒
fn fmt_duration(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}时{:02}分{:02}秒", secs / 3600, (secs % 3600) / 60, secs % 60)
    } else if secs >= 60 {
        format!("{}分{:02}秒", secs / 60, secs % 60)
    } else {
        format!("{}秒", secs)
    }
}

fn cat_char(name: &str) -> String {
    name.chars().next().map(|c| c.to_string()).unwrap_or_else(|| "·".into())
}

fn winget_args(kind: &str, id: &str, force: bool) -> Vec<String> {
    let mut a: Vec<String> = vec![
        kind.to_string(),
        "--id".into(),
        id.to_string(),
        "-e".into(),
        "--accept-package-agreements".into(),
        "--accept-source-agreements".into(),
        "--disable-interactivity".into(),
    ];
    if force {
        a.insert(2, "--force".into());
    }
    a
}

/// 任务卸载用 winget 卸载参数：不再带 --accept-package-agreements（卸载不接受该开关）
fn winget_uninstall_args(id: &str) -> Vec<String> {
    vec![
        "uninstall".into(),
        "--id".into(),
        id.to_string(),
        "-e".into(),
        "--accept-source-agreements".into(),
        "--disable-interactivity".into(),
    ]
}

fn load_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let dir = std::path::Path::new(&windir).join("Fonts");
    let mut add = |key: &str, file: &str, fonts: &mut egui::FontDefinitions| -> bool {
        if let Ok(bytes) = std::fs::read(dir.join(file)) {
            fonts.font_data.insert(key.to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
            true
        } else {
            false
        }
    };
    // 字体阶梯：Segoe UI（拉丁/数字，Windows 系统自带）+ 微软雅黑（中文回退）
    // 仅 regular / bold 两档字重，靠字号、字重与留白建立层级，不靠颜色堆砌。
    let has_reg = add("yahei", "msyh.ttc", &mut fonts);
    let has_bold = add("yahei_bd", "msyhbd.ttc", &mut fonts);
    let has_mono = add("consola", "consola.ttf", &mut fonts);
    let has_ui = add("ui_sans", "segoeui.ttf", &mut fonts);
    let has_ui_bd = add("ui_bold", "segoeuib.ttf", &mut fonts);
    // 占位提示文字专用字体：拉丁用 Segoe UI Italic（斜体），中文用楷体；缺失时退回 Segoe UI Light + 微软雅黑 Light
    let has_ui_it = add("ui_italic", "segoeuii.ttf", &mut fonts);
    let has_kai = add("kai", "simkai.ttf", &mut fonts);
    let has_ui_light = if !has_ui_it { add("ui_light", "segoeuil.ttf", &mut fonts) } else { false };
    let has_yahei_light = if !has_kai { add("yahei_light", "msyhl.ttc", &mut fonts) } else { false };
    let mut prop: Vec<String> = Vec::new();
    if has_ui {
        prop.push("ui_sans".into());
    }
    if has_reg {
        prop.push("yahei".into());
    }
    if !prop.is_empty() {
        let rest = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        for r in rest {
            if !prop.contains(&r) {
                prop.push(r);
            }
        }
        fonts.families.insert(FontFamily::Proportional, prop);
    }
    if has_mono {
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "consola".into());
    }
    // 等宽字体族补上中文字体回退，避免含中文的文件名/文本显示为方块乱码
    if has_reg {
        let m = fonts.families.entry(FontFamily::Monospace).or_default();
        if !m.iter().any(|x| x == "yahei") {
            m.push("yahei".into());
        }
    }
    let mut bf: Vec<String> = Vec::new();
    if has_ui_bd {
        bf.push("ui_bold".into());
    }
    if has_bold {
        bf.push("yahei_bd".into());
    }
    if has_reg {
        bf.push("yahei".into());
    }
    if !bf.is_empty() {
        let rest = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        for r in rest {
            if !bf.contains(&r) {
                bf.push(r);
            }
        }
        fonts.families.insert(FontFamily::Name("bold".into()), bf);
    }
    // 「hint」字体族：只给输入框的占位提示用，字形与真实输入（Segoe UI / 微软雅黑 regular）明显不同
    let mut hf: Vec<String> = Vec::new();
    if has_ui_it {
        hf.push("ui_italic".into());
    } else if has_ui_light {
        hf.push("ui_light".into());
    }
    if has_kai {
        hf.push("kai".into());
    } else if has_yahei_light {
        hf.push("yahei_light".into());
    }
    if hf.is_empty() {
        // 兜底：系统缺少上述字体时仍用带倾斜的默认比例字体
        hf.push("ui_sans".into());
        hf.push("yahei".into());
    }
    let rest = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    for r in rest {
        if !hf.contains(&r) {
            hf.push(r);
        }
    }
    fonts.families.insert(FontFamily::Name("hint".into()), hf);
    ctx.set_fonts(fonts);
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        load_fonts(&cc.egui_ctx);
        let base: Catalog = serde_json::from_str(CATALOG_JSON).unwrap_or_default();
        let dir = util::appdata_dir();
        let custom: CustomFile = std::fs::read_to_string(dir.join("custom.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let mut settings: Settings = std::fs::read_to_string(dir.join("settings.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        // 下载存放位置：启动即按设置生效（空 = 默认「下载」目录）
        util::set_download_root(&settings.download_dir);
        settings.migrate_download_threads_v225();
        settings.threads = settings.threads.clamp(1, 32);
        settings.concurrency = settings.concurrency.clamp(1, 8);
        settings.retry_count = settings.retry_count.min(10);
        settings.speed_limit_mbps = settings.speed_limit_mbps.min(100);
        // 开机自启：开启时按当前 exe 路径刷新 Run 项；未开启则读取系统实际状态（兼容安装向导创建的启动快捷方式）
        if settings.auto_start {
            if util::set_autostart(true).is_err() {
                settings.auto_start = false;
            }
        } else {
            settings.auto_start = util::autostart_enabled();
        }
        let boot_autostart = std::env::args().any(|a| a == "--autostart");

        let sys_light = theme::system_is_light();
        let (dark, pal) = theme::resolve(&settings.theme, sys_light);
        theme::apply_style(&cc.egui_ctx, &pal);

        let rescan_flag = Arc::new(AtomicBool::new(false));
        // 任务队列落盘到 appdata/jobs.json：重启后恢复任务记录与未完成任务的断点
        let jobs = Jobs::with_store(settings.concurrency, rescan_flag.clone(), dir.join("jobs.json"));
        let (scan_tx, scan_rx) = channel();
        let (link_tx, link_rx) = channel();
        let (relink_tx, relink_rx) = channel();
        let link_cache: std::collections::HashMap<String, state::LinkInfo> =
            std::fs::read_to_string(dir.join("link_cache.json"))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
        let (komi_res_tx, komi_res_rx) = channel();
        let (komi_icon_tx, komi_icon_rx) = channel();
        // 本机软件卡片图标提取：单后台线程串行处理（COM 初始化一次），提取完成即刻重绘界面
        let (local_icon_tx, local_icon_req_rx) = channel::<(String, appicon::IconSrc)>();
        let (local_icon_res_tx, local_icon_rx) = channel::<(String, Option<(u32, u32, Vec<u8>)>)>();
        {
            let repaint_ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                unsafe {
                    let _ = windows::Win32::System::Com::CoInitializeEx(
                        None,
                        windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
                    );
                }
                while let Ok((key, src)) = local_icon_req_rx.recv() {
                    let res = appicon::extract_rgba(&src, 48);
                    let _ = local_icon_res_tx.send((key, res));
                    repaint_ctx.request_repaint();
                }
            });
        }
        let komi_file = komi::load();
        // 大页签图标：本机用应用自身 icon（256→32 盒式缩放），Komi / Skills / YunX 用各自图标
        let tab_icon_local = raw_icon_texture(&cc.egui_ctx, "tab-icon-local", &downsample_rgba(ICON_RGBA, 256, 32));
        let tab_icon_komi = raw_icon_texture(&cc.egui_ctx, "tab-icon-komi", TAB_ICON_KOMI);
        let tab_icon_skills = raw_icon_texture(&cc.egui_ctx, "tab-icon-skills", TAB_ICON_SKILLS);
        let tab_icon_yunx = raw_icon_texture(&cc.egui_ctx, "tab-icon-yunx", TAB_ICON_YUNX);
        let mut plat_icons = std::collections::HashMap::new();
        for (key, raw) in [
            ("android", PLAT_ICON_ANDROID),
            ("windows", PLAT_ICON_WINDOWS),
            ("macos", PLAT_ICON_MACOS),
            ("linux", PLAT_ICON_LINUX),
        ] {
            if let Some(t) = raw_icon_texture(&cc.egui_ctx, &format!("plat-icon-{}", key), raw) {
                plat_icons.insert(key, t);
            }
        }
        let mut pan_logos = std::collections::HashMap::new();
        for (key, raw) in [
            ("quark", PAN_LOGO_QUARK),
            ("uc", PAN_LOGO_UC),
            ("baidu", PAN_LOGO_BAIDU),
            ("123", PAN_LOGO_123),
            ("115", PAN_LOGO_115),
            ("xunlei", PAN_LOGO_XUNLEI),
            ("139", PAN_LOGO_139),
            ("lanzou", PAN_LOGO_LANZOU),
            ("guangya", PAN_LOGO_GUANGYA),
            ("aliyun", PAN_LOGO_ALIYUN),
            ("tianyi", PAN_LOGO_TIANYI),
            ("chengtong", PAN_LOGO_CHENGTONG),
            ("webdav", PAN_LOGO_WEBDAV),
            ("video_bilibili", VIDEO_LOGO_BILIBILI),
            ("video_xhs", VIDEO_LOGO_XHS),
            ("video_pixiv", VIDEO_LOGO_PIXIV),
        ] {
            if let Some(t) = raw_logo_texture(&cc.egui_ctx, &format!("pan-logo-{}", key), raw, 64) {
                pan_logos.insert(key, t);
            }
        }

        let (pan_info_tx, pan_info_rx) = channel();
        let mut app = App {
            base,
            custom,
            entries: Vec::new(),
            categories: Vec::new(),
            settings_backup: settings.clone(),
            settings,
            sys_light,
            dark,
            pal,
            last_theme_poll: Instant::now(),
            view: View::Local,
            local_tab: LocalTab::All,
            cat: None,
            search: String::new(),
            scan: None,
            scanning: false,
            scan_tx,
            scan_rx,
            rescan_flag,
            link_tx,
            link_rx,
            link_cache,
            link_pending: HashSet::new(),
            relink_tx,
            relink_rx,
            relink_pending: HashSet::new(),
            relink_form_entry: None,
            relink_form_msg: None,
            jobs,
            jobs_open: false,
            last_jobs_save: Instant::now(),
            jobs_del_confirm: None,
            jobs_dup: None,
            jobs_focus: None,
            jobs_focus_scrolled: false,
            uninstall_confirm: None,
            toasts: Vec::new(),
            quiet_pause_ids: HashSet::new(),
            uninstall_fallback: std::collections::HashMap::new(),
            add_open: false,
            add: AddForm::default(),
            edit_id: None,
            settings_open: false,
            settings_tab: SettingsTab::Appearance,
            probe_state: ProbeState::Idle,
            probe_rx: None,
            update_state: UpdateState::Idle,
            update_rx: None,
            update_open: false,
            update_check_auto: false,
            next_auto_check: None,
            komi_file,
            komi_tab: 0,
            komi_query: String::new(),
            komi_platform: komi::FeedPlatform::current(),
            komi_category: komi::FeedCategory::All,
            komi_skill_category: komi::SkillCategory::All,
            komi_rank: komi::RankChart::Trending,
            komi_list_scroll_top: false,
            komi_detail_scroll_top: false,
            demo_scroll: 0.0,
            komi_key: (
                0,
                String::new(),
                komi::FeedPlatform::current(),
                komi::FeedCategory::All,
                komi::SkillCategory::All,
                None,
                komi::QueryKind::Apps,
            ),
            plat_icons,
            pan_logos,
            komi_feed: KomiFeed::Idle,
            komi_res_tx,
            komi_res_rx,
            komi_busy: std::collections::HashMap::new(),
            komi_pending: Vec::new(),
            komi_detail: None,
            komi_plat: komi::current_platform(),
            komi_rel_idx: 0,
            komi_readme: None,
            komi_page: 1,
            komi_has_more: false,
            komi_more_loading: false,
            komi_feed_refreshing: false,
            komi_auto_more_y: None,
            komi_gh_feed: [KomiGhFeed::NotLoggedIn, KomiGhFeed::NotLoggedIn],
            komi_gh_page: [0, 0],
            komi_gh_more_busy: [false, false],
            komi_gh_gen: [0, 0],
            komi_gh_auto_more_y: [None, None],
            komi_gh_more_failed: [false, false],
            komi_feed_cache: std::collections::HashMap::new(),
            komi_gh_cache: [None, None],
            komi_scroll_y: 0.0,
            komi_scroll_restore: None,
            komi_rel_cache: std::collections::HashMap::new(),
            komi_readme_cache: std::collections::HashMap::new(),
            komi_demo_bottom: 0,
            komi_tr_rx: None,
            komi_tr_busy: HashSet::new(),
            komi_orig: HashSet::new(),
            komi_tr_queue: std::collections::VecDeque::new(),
            komi_tr_queued: HashSet::new(),
            komi_tr_failed: HashSet::new(),
            komi_tr_last_at: None,
            komi_tr_active_auto: false,
            komi_readme_tr_busy: HashSet::new(),
            komi_readme_orig: HashSet::new(),
            komi_readme_tr_failed: HashSet::new(),
            komi_readme_tr_active_auto: false,
            komi_rel_tr_busy: HashSet::new(),
            komi_rel_orig: HashSet::new(),
            komi_rel_tr_failed: HashSet::new(),
            komi_rel_tr_active_auto: false,
            komi_tr_pause_notified: false,
            tr_cache: komi::load_tr_cache(),
            komi_starred: std::collections::HashMap::new(),
            komi_star_busy: false,
            tab_icon_local,
            tab_icon_komi,
            tab_icon_skills,
            tab_icon_yunx,
            komi_icons: std::collections::HashMap::new(),
            komi_icons_pending: HashSet::new(),
            komi_icons_failed: HashSet::new(),
            komi_icon_tx,
            komi_icon_rx,
            local_icons: std::collections::HashMap::new(),
            local_icons_pending: HashSet::new(),
            local_icons_failed: HashSet::new(),
            local_icon_tx,
            local_icon_rx,
            close_dialog: false,
            allow_close: false,
            close_remember: false,
            yunx_input: String::new(),
            yunx_favs: yunx::load_favs(),
            yunx_state: YunxUi::Idle,
            yunx_ctx: None,
            yunx_rx: None,
            video_rx: None,
            yunx_dl_rx: None,
            yunx_filename: String::new(),
            yunx_resolving: None,
            yunx_last_url: String::new(),
            yunx_tab: 0,
            pan_login: yunx::load_login(),
            pan_edit_platform: String::new(),
            pan_cookie_edit: String::new(),
            pan_add_new: false,
            pan_infos: std::collections::HashMap::new(),
            pan_info_tx,
            pan_info_rx,
            pan_info_inflight: 0,
            pan_info_busy: false,
            pan_info_loaded: false,
            pan_modal: String::new(),
            pan_modal_expand: false,
            pan_rename: None,
            pan_kick_confirm: String::new(),
            pan_pwd_key: String::new(),
            pan_pwd_name: String::new(),
            pan_pwd_url: String::new(),
            pan_pwd_user: String::new(),
            pan_pwd_pass: String::new(),
            pan_pwd_busy: false,
            pan_pwd_rx: None,
            pan_web: None,
            drive_rx: None,
            drive_aux_rx: None,
            drive_gen: 0,
            drive_busy: false,
            drive_creating: false,
            drive_new_name: String::new(),
            drive_edit: None,
            drive_confirm_del: Vec::new(),
            drive_sort: 0,
            drive_search: String::new(),
            drive_multi: false,
            drive_move_entries: Vec::new(),
            drive_move_trail: Vec::new(),
            drive_move_dirs: Vec::new(),
            drive_move_busy: false,
            drive_move_err: String::new(),
            drive_move_gen: 0,
            drive_share_open: false,
            drive_share_busy: false,
            drive_share_entry: None,
            drive_share_url: String::new(),
            drive_share_pwd: String::new(),
            drive_share_err: String::new(),
            drive_share_period: 7,
            drive_upload_refresh_at: None,
            drive_paste_key_held: false,
            drive_preview_rx: None,
            drive_previewing: None,
            shot_path: None,
            shot_delay_ms: 3000,
            shot_at: None,
            shot_requested: false,
            last_clipboard: crate::clipboard::read_text(),
            last_clipboard_poll: Instant::now(),
            clipboard_suggest: None,
            clipboard_ignored: String::new(),
            clipboard_disabled: std::env::args().any(|a| a == "--no-clipboard"),
            sync_rx: None,
            sync_test_rx: None,
            sync_busy: false,
            sync_password_visible: false,
            sync_webdav_pass_visible: false,
            sync_notice: String::new(),
            sync_run_notice: String::new(),
            sync_last_text: String::new(),
            next_auto_sync: None,
            cfg_auto_sync_at: None,
            settings_dirty_at: None,
            settings_dirty_sig: String::new(),
            ui_ctx: cc.egui_ctx.clone(),
        };
        app.rebuild_entries();
        app.prune_shadowed_auto();
        app.sync_last_text = sync::last_summary(&sync::SyncConfig::from_settings(&app.settings)).unwrap_or_default();
        // 剪贴板提示浮窗需要 egui 上下文：点击浮窗「打开」后唤醒界面线程
        crate::clipboard::popup_init(cc.egui_ctx.clone());
        crate::clipboard::monitor_start();
        crate::clipboard::monitor_set_enabled(app.settings.clipboard_detect && !app.clipboard_disabled);
        crate::clipboard::monitor_set_dark(app.dark);
        // Windows：系统菜单追加「退出藏器」+ 常驻托盘图标（关闭最小化后仍有退出入口）
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = cc.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    crate::winmenu::init(w.hwnd.get(), cc.egui_ctx.clone(), boot_autostart);
                }
            }
        }
        if let Some(c) = app.categories.first() {
            app.add.category = c.id.clone();
        }
        // 调试/演示参数（不写入设置文件）
        let mut demo_cycle: Option<String> = None;
        let mut demo_report: Option<String> = None;
        let mut demo_video: Option<String> = None;
        for a in std::env::args().skip(1) {
            match a.as_str() {
                "--view-env" => {
                    app.view = View::Local;
                    app.local_tab = LocalTab::Env;
                }
                "--view-komi" => app.view = View::Komi,
                "--view-skills" => app.view = View::Skills,
                _ if a.starts_with("--demo-skills-category=") => {
                    // 仅用于截图验证 SKILLS 分类筛选
                    app.view = View::Skills;
                    app.komi_tab = 0;
                    app.komi_skill_category = komi::SkillCategory::from_label(&a["--demo-skills-category=".len()..]);
                }
                "--view-yunx" => app.view = View::Yunx,
                "--demo-cat-other" => {
                    // 仅用于截图验证：打开本机软件的「其他已安装」分类
                    app.view = View::Local;
                    app.cat = Some("other".into());
                }
                "--demo-komi-detail" => {
                    app.view = View::Komi;
                    let repo = komi::fallback_repos("")
                        .into_iter()
                        .find(|r| r.full_name == "microsoft/PowerToys")
                        .unwrap_or_else(|| komi::fallback_repos("")[0].clone());
                    let ctx2 = cc.egui_ctx.clone();
                    app.komi_open_detail(&ctx2, repo.clone());
                    app.komi_translate(&ctx2, &repo.full_name, &repo.description, false);
                }
                "--demo-komi-autotr" => {
                    // 仅用于截图验证「自动翻译」：内存里开启开关并打开详情页（不写入设置文件）
                    app.settings.auto_translate_komi = true;
                    app.view = View::Komi;
                    let repo = komi::fallback_repos("")
                        .into_iter()
                        .find(|r| r.full_name == "microsoft/PowerToys")
                        .unwrap_or_else(|| komi::fallback_repos("")[0].clone());
                    let ctx2 = cc.egui_ctx.clone();
                    app.komi_open_detail(&ctx2, repo);
                }
                "--demo-komi-autotr-feed" => {
                    // 仅用于截图验证「自动翻译」卡片：内存里开启开关并停在列表页
                    app.settings.auto_translate_komi = true;
                    app.view = View::Komi;
                }
                "--demo-komi-filter" => {
                    // 仅用于截图验证 Komi 侧栏「平台 + 分类」筛选（Windows · 人工智能）
                    app.view = View::Komi;
                    app.komi_tab = 0;
                    app.komi_platform = komi::FeedPlatform::Windows;
                    app.komi_category = komi::FeedCategory::Ai;
                }
                _ if a.starts_with("--demo-komi-bottom=") => {
                    // 仅用于截图验证「触底自动加载下一页」：Windows · 全部分类，强制滚到底直到加载到指定页
                    app.view = View::Komi;
                    app.komi_tab = 0;
                    app.komi_platform = komi::FeedPlatform::Windows;
                    app.komi_category = komi::FeedCategory::All;
                    app.komi_demo_bottom = a["--demo-komi-bottom=".len()..].parse().unwrap_or(2);
                }
                _ if a.starts_with("--demo-komi-rank") => {
                    // 仅用于截图验证排行榜：--demo-komi-rank[=trending|releases|popular]，默认全部平台 + 趋势
                    app.view = View::Komi;
                    app.komi_tab = KOMI_TAB_RANK;
                    app.komi_platform = komi::FeedPlatform::All;
                    app.komi_category = komi::FeedCategory::All;
                    if let Some((_, v)) = a.split_once('=') {
                        if let Some(c) = komi::RankChart::from_key(v) {
                            app.komi_rank = c;
                        }
                    }
                }
                "--demo-close-dialog" => {
                    // 仅用于截图验证关闭确认弹窗
                    app.close_dialog = true;
                }
                "--demo-skills-detail" => {
                    // 仅用于截图验证 SKILLS 详情页（无下载 / 安装）
                    app.view = View::Skills;
                    let repo = komi::Repo {
                        full_name: "anthropics/skills".into(),
                        name: "skills".into(),
                        description: "Public repository for Agent Skills".into(),
                        html_url: "https://github.com/anthropics/skills".into(),
                        stars: 40000,
                        language: "Python".into(),
                        topics: vec!["agent-skills".into(), "claude-code".into()],
                        pushed_at: "2026-12-30T00:00:00Z".into(),
                        ..Default::default()
                    };
                    let ctx2 = cc.egui_ctx.clone();
                    app.komi_open_detail(&ctx2, repo);
                }
                "--demo-komi-detail-all" => {
                    // 仅用于截图验证下载列表高度：默认选「全部」平台
                    app.view = View::Komi;
                    let repo = komi::fallback_repos("")
                        .into_iter()
                        .find(|r| r.full_name == "microsoft/PowerToys")
                        .unwrap_or_else(|| komi::fallback_repos("")[0].clone());
                    let ctx2 = cc.egui_ctx.clone();
                    app.komi_open_detail(&ctx2, repo);
                    app.komi_plat = "全部";
                }
                "--demo-komi-fav" => {
                    // 仅用于截图验证「收藏」页签：内存里放 3 条示例收藏，不写入磁盘
                    app.view = View::Komi;
                    app.komi_tab = 5;
                    app.komi_file.favorites = komi::fallback_repos("").into_iter().take(3).collect();
                    app.komi_starred.insert("microsoft/PowerToys".into(), true);
                }
                "--demo-komi-fav-detail" => {
                    app.view = View::Komi;
                    let repos = komi::fallback_repos("");
                    let repo = repos
                        .iter()
                        .find(|r| r.full_name == "microsoft/PowerToys")
                        .cloned()
                        .unwrap_or_else(|| repos[0].clone());
                    app.komi_file.favorites = vec![repo.clone()];
                    app.komi_starred.insert(repo.full_name.clone(), true);
                    let ctx2 = cc.egui_ctx.clone();
                    app.komi_open_detail(&ctx2, repo);
                }
                "--open-pan-login" => {
                    app.view = View::Yunx;
                    app.yunx_tab = 1;
                    app.pan_edit_platform = "quark".into();
                    app.pan_cookie_edit = app.pan_login.get("quark");
                }
                "--pan-accounts" => {
                    app.view = View::Yunx;
                    app.yunx_tab = 1;
                }
                "--demo-pan-accounts" | "--demo-pan-modal" | "--demo-pan-login" => {
                    // 仅用于截图验证账号页 / 账号详情弹窗 / 账密登录弹窗：内存示例账号，不写入磁盘
                    app.view = View::Yunx;
                    app.yunx_tab = 1;
                    app.pan_login = demo_pan_login();
                    let g = 1024u64 * 1024 * 1024;
                    app.pan_infos.insert(
                        "quark".into(),
                        drive::AccountInfo {
                            valid: Some(true),
                            nickname: "罗荣辉".into(),
                            account: "13800001234".into(),
                            used: Some(812 * g),
                            total: Some(6 * 1024 * g),
                            unlimited: false,
                            err: String::new(),
                        },
                    );
                    let q2 = app.pan_login.accounts_of("quark").get(1).map(|a| a.id.clone()).unwrap_or_default();
                    app.pan_infos.insert(
                        q2,
                        drive::AccountInfo {
                            valid: Some(true),
                            nickname: "小号".into(),
                            account: "13900005678".into(),
                            used: Some(3 * g),
                            total: Some(6 * 1024 * g),
                            unlimited: false,
                            err: String::new(),
                        },
                    );
                    app.pan_infos.insert(
                        "123".into(),
                        drive::AccountInfo {
                            valid: Some(true),
                            nickname: "阿罗".into(),
                            account: "13800005678".into(),
                            used: Some(120 * g),
                            total: Some(2 * 1024 * g),
                            unlimited: false,
                            err: String::new(),
                        },
                    );
                    app.pan_infos.insert(
                        "baidu".into(),
                        drive::AccountInfo {
                            valid: Some(true),
                            nickname: "百度用户".into(),
                            account: "13800009999".into(),
                            used: None,
                            total: None,
                            unlimited: false,
                            err: String::new(),
                        },
                    );
                    app.pan_info_loaded = true;
                    if a == "--demo-pan-modal" {
                        app.pan_modal = "quark".into();
                    } else if a == "--demo-pan-login" {
                        app.pan_pwd_key = "123".into();
                        app.pan_pwd_user = "13800005678".into();
                    }
                }
                _ if a == "--demo-web-login" || a.starts_with("--demo-web-login=") => {
                    // 截图/冒烟测试用：直接打开指定平台（默认夸克）的网页登录窗口
                    app.view = View::Yunx;
                    app.yunx_tab = 1;
                    let key = a.strip_prefix("--demo-web-login=").unwrap_or("quark");
                    if let Some(spec) = weblogin::spec_for(key) {
                        app.pan_web = Some(weblogin::start(&cc.egui_ctx, spec));
                    }
                }
                "--demo-yunx-fav" | "--demo-share" => {
                    // 仅用于截图验证收藏区与分享解析排版：内存里放示例数据，不写入磁盘
                    app.view = View::Yunx;
                    app.yunx_tab = 0;
                    let sample = "https://pan.quark.cn/s/abcdef123456 提取码：ab12";
                    app.yunx_input = sample.into();
                    app.yunx_favs = vec![
                        yunx::make_fav(sample, "PowerToys 安装包合集"),
                        yunx::make_fav("https://github.com/microsoft/PowerToys/releases/download/v0.103.3551/PowerToysSetup-0.103.3551.0-x64.exe", "PowerToysSetup-0.103.3551.0-x64.exe"),
                        yunx::make_fav("https://pan.baidu.com/s/1AbCdEfGhIjK 提取码：8k2m", "开发工具离线包（百度网盘）"),
                    ]
                    .into_iter()
                    .flatten()
                    .collect();
                    let sctx = drive::ShareCtx {
                        platform: yunx::Platform::Quark,
                        url: "https://pan.quark.cn/s/abcdef123456".into(),
                        pwd_id: "abcdef123456".into(),
                        passcode: "ab12".into(),
                        stoken: "demo".into(),
                        extra: String::new(),
                    };
                    app.yunx_state = YunxUi::Share(ShareUi {
                        platform: yunx::Platform::Quark,
                        url: "https://pan.quark.cn/s/abcdef123456".into(),
                        ctx: sctx,
                        trail: vec![("dir-demo-1".into(), "工具安装包".into())],
                        files: vec![
                            drive::Entry {
                                id: "dir-2".into(),
                                parent: "dir-demo-1".into(),
                                name: "旧版本归档".into(),
                                size: 0,
                                is_dir: true,
                                token: String::new(),
                                mtime: util::now_secs() as i64 - 86_400 * 2,
                            },
                            drive::Entry {
                                id: "f-1".into(),
                                parent: "dir-demo-1".into(),
                                name: "PowerToysSetup-0.103.3551.0-x64.exe".into(),
                                size: 315_700_000,
                                is_dir: false,
                                token: "tok1".into(),
                                mtime: util::now_secs() as i64 - 3600 * 3,
                            },
                            drive::Entry {
                                id: "f-2".into(),
                                parent: "dir-demo-1".into(),
                                name: "JetBrains.Toolbox.2.6.3.exe".into(),
                                size: 102_400_000,
                                is_dir: false,
                                token: "tok2".into(),
                                mtime: util::now_secs() as i64 - 86_400 * 5,
                            },
                        ],
                        selected: Default::default(),
                        error: String::new(),
                    });
                }
                "--demo-drive" => {
                    // 截图验证网盘浏览页排版
                    app.view = View::Yunx;
                    app.yunx_tab = 1;
                    app.yunx_state = YunxUi::Drive(DriveUi {
                        platform: yunx::Platform::Quark,
                        trail: vec![("d-root".into(), "工具安装包".into())],
                        files: vec![
                            drive::Entry {
                                id: "d-1".into(),
                                parent: "d-root".into(),
                                name: "历史版本".into(),
                                size: 0,
                                is_dir: true,
                                token: String::new(),
                                mtime: util::now_secs() as i64 - 86_400 * 12,
                            },
                            drive::Entry {
                                id: "f-1".into(),
                                parent: "d-root".into(),
                                name: "PowerToysSetup-0.103.3551.0-x64.exe".into(),
                                size: 315_700_000,
                                is_dir: false,
                                token: String::new(),
                                mtime: util::now_secs() as i64 - 1800,
                            },
                            drive::Entry {
                                id: "f-2".into(),
                                parent: "d-root".into(),
                                name: "设计稿备份.zip".into(),
                                size: 86_000_000,
                                is_dir: false,
                                token: String::new(),
                                mtime: util::now_secs() as i64 - 86_400 * 3,
                            },
                            drive::Entry {
                                id: "f-3".into(),
                                parent: "d-root".into(),
                                name: "界面预览.png".into(),
                                size: 4_200_000,
                                is_dir: false,
                                token: String::new(),
                                mtime: util::now_secs() as i64 - 5400,
                            },
                            drive::Entry {
                                id: "f-4".into(),
                                parent: "d-root".into(),
                                name: "功能演示.mp4".into(),
                                size: 128_000_000,
                                is_dir: false,
                                token: String::new(),
                                mtime: util::now_secs() as i64 - 86_400,
                            },
                        ],
                        selected: Default::default(),
                        error: String::new(),
                    });
                    if std::env::args().any(|x| x == "--demo-drive-upload") {
                        // 截图验证任务队列里的上传任务（仅内存示例状态，不联网、不写入磁盘）
                        app.jobs.demo_upload_seed();
                        app.jobs_open = true;
                    }
                    if std::env::args().any(|x| x == "--demo-drive-many") {
                        // 截图验证：长列表滚动时顶部工具区保持不动
                        if let YunxUi::Drive(d) = &mut app.yunx_state {
                            for i in 1..=28u64 {
                                d.files.push(drive::Entry {
                                    id: format!("f-more-{}", i),
                                    parent: "d-root".into(),
                                    name: format!("示例安装包-{:02}.exe", i),
                                    size: 12_000_000 * i,
                                    is_dir: i % 5 == 0,
                                    token: String::new(),
                                    mtime: util::now_secs() as i64 - (i as i64) * 3600 - 1200,
                                });
                            }
                        }
                    }
                }
                "--open-settings" => {
                    app.settings_open = true;
                    app.settings_backup = app.settings.clone();
                }
                "--settings-tab-download" => {
                    app.settings_open = true;
                    app.settings_backup = app.settings.clone();
                    app.settings_tab = SettingsTab::Download;
                }
                _ if a.starts_with("--demo-download-dir=") => {
                    // 仅用于截图验证下载存放位置卡片：内存里填入示例路径，不写入设置文件
                    let dir = &a["--demo-download-dir=".len()..];
                    app.settings.download_dir = dir.to_string();
                }
                "--settings-tab-komi" => {
                    app.settings_open = true;
                    app.settings_backup = app.settings.clone();
                    app.settings_tab = SettingsTab::Komi;
                }
                "--settings-tab-repo" => {
                    app.settings_open = true;
                    app.settings_backup = app.settings.clone();
                    app.settings_tab = SettingsTab::Repo;
                }
                "--settings-tab-rescan" => {
                    app.settings_open = true;
                    app.settings_backup = app.settings.clone();
                    app.settings_tab = SettingsTab::Rescan;
                }
                "--settings-tab-sync" => {
                    app.settings_open = true;
                    app.settings_backup = app.settings.clone();
                    app.settings_tab = SettingsTab::Sync;
                }
                "--open-add" => app.open_add(),
                _ if a.starts_with("--demo-edit-cycle=") => demo_cycle = Some(a["--demo-edit-cycle=".len()..].to_string()),
                _ if a.starts_with("--demo-report=") => demo_report = Some(a["--demo-report=".len()..].to_string()),
                _ if a.starts_with("--demo-video=") => {
                    app.view = View::Yunx;
                    demo_video = Some(a["--demo-video=".len()..].to_string());
                }
                _ if a.starts_with("--shot=") => app.shot_path = Some(a["--shot=".len()..].to_string()),
                _ if a.starts_with("--demo-scroll=") => {
                    // 仅用于截图验证「滚动后固定栏不动」：指定滚动区初始偏移（像素）
                    if let Ok(v) = a["--demo-scroll=".len()..].parse::<f32>() {
                        app.demo_scroll = v.max(0.0);
                    }
                }
                _ if a.starts_with("--shot-delay=") => {
                    if let Ok(v) = a["--shot-delay=".len()..].parse::<u64>() {
                        app.shot_delay_ms = v;
                    }
                }
                "--open-edit" => {
                    if let Some(e) = app.entries.first().cloned() {
                        app.open_edit(&e);
                    }
                }
                _ if a.starts_with("--open-edit=") => {
                    let id = &a["--open-edit=".len()..];
                    if let Some(e) = app.entries.iter().find(|e| e.id == id).cloned() {
                        app.open_edit(&e);
                    }
                }
                "--open-jobs" => app.jobs_open = true,
                "--demo-jobs" => {
                    // 仅用于截图验证任务日志的新按钮：伪造运行中 / 暂停 / 已完成 / 失败等状态的任务，不执行、不联网
                    let dir = std::env::temp_dir().join("softwarehub_demo");
                    let _ = std::fs::create_dir_all(&dir);
                    let done_file = dir.join("Armory-Setup-1.19.4.exe");
                    let partial_file = dir.join("电影级调色预设包.zip");
                    let _ = std::fs::write(&done_file, vec![0u8; 1024]);
                    let _ = std::fs::write(&partial_file, vec![0u8; 1024]);
                    app.jobs.demo_seed(done_file, partial_file);
                    app.jobs_open = true;
                }
                "--open-update" => {
                    app.start_update_check(&cc.egui_ctx);
                }
                "--demo-update" => {
                    // 仅用于截图验证更新弹窗排版：伪造一个较新的版本，不联网、不下载
                    let info = selfupdate::ReleaseInfo {
                        tag: "v9.9.9".into(),
                        version: "9.9.9".into(),
                        name: "藏器 v9.9.9".into(),
                        body: "### 下载\n- **Armory-9.9.9-x64.msi**（3.19 MB）— MSI 安装包（推荐）\n- **Armory-Setup-9.9.9.exe**（4.73 MB）— Inno Setup 安装向导\n\n### 更新说明\n\n**更新内容**\n- 更新弹窗直接展示本版本的详细更新内容，Markdown 标题与列表自动排版，不再是一行行原始提交记录\n- 设置 → 更新与项目 发现新版本时同步预览更新内容\n\n**Komi 商店**\n- 自动翻译扩展到最新 Release 说明，与简介、README 一致；详情页可随时切换原文 / 译文\n\n**其他**\n- 设置界面重新归类为：外观与行为 / 下载与网络 / Komi 商店 / 更新与项目 / 本机扫描".into(),
                        html_url: selfupdate::releases_page_url(),
                        published_at: "2026-12-24 15:45:00+08:00".into(),
                        assets: vec![
                            selfupdate::Asset {
                                name: "Armory-9.9.9-x64.msi".into(),
                                url: "https://example.invalid/a.msi".into(),
                                size: 3_342_336,
                            },
                            selfupdate::Asset {
                                name: "Armory-Setup-9.9.9.exe".into(),
                                url: "https://example.invalid/a.exe".into(),
                                size: 4_956_449,
                            },
                        ],
                        source: "演示数据",
                    };
                    app.update_state = UpdateState::Done(Ok(info));
                    app.update_open = true;
                    // 演示模式：不让自动检测更新在后台覆盖伪造的新版状态
                    app.next_auto_check = Some(Instant::now() + Duration::from_secs(365 * 24 * 3600));
                }
                "--demo-update-badge" => {
                    // 仅用于截图验证「设置按钮有新版本提示」：伪造较新版本，不弹窗、不联网
                    let info = selfupdate::ReleaseInfo {
                        tag: "v9.9.9".into(),
                        version: "9.9.9".into(),
                        name: "藏器 v9.9.9".into(),
                        body: "### 下载\n- **Armory-9.9.9-x64.msi**（3.19 MB）— MSI 安装包（推荐）\n\n### 更新说明\n\n**更新内容**\n- 更新弹窗直接展示本版本的详细更新内容，Markdown 标题与列表自动排版\n- 设置 → 更新与项目 发现新版本时同步预览更新内容\n\n**Komi 商店**\n- 自动翻译扩展到最新 Release 说明；详情页可随时切换原文 / 译文\n\n**其他**\n- 设置界面重新归类为：外观与行为 / 下载与网络 / Komi 商店 / 更新与项目 / 本机扫描".into(),
                        html_url: selfupdate::releases_page_url(),
                        published_at: "2026-12-25 10:00:00+08:00".into(),
                        assets: Vec::new(),
                        source: "演示数据",
                    };
                    app.update_state = UpdateState::Done(Ok(info));
                    app.next_auto_check = Some(Instant::now() + Duration::from_secs(365 * 24 * 3600));
                }
                "--demo-update-page" => {
                    app.update_state = UpdateState::Done(Ok(Self::demo_self_update_info()));
                    app.settings_open = true;
                    app.settings_backup = app.settings.clone();
                    app.settings_tab = SettingsTab::Repo;
                    app.next_auto_check = Some(Instant::now() + Duration::from_secs(365 * 24 * 3600));
                }
                "--demo-update-prompt" => {
                    app.update_state = UpdateState::Done(Ok(Self::demo_self_update_info()));
                    app.push_update_toast(format!("发现新版本 v9.9.9 · 点击前往更新"));
                    app.next_auto_check = Some(Instant::now() + Duration::from_secs(365 * 24 * 3600));
                }
                "--theme-light" => {
                    app.settings.theme = "light".into();
                    app.refresh_theme(&cc.egui_ctx);
                }
                "--theme-dark" => {
                    app.settings.theme = "dark".into();
                    app.refresh_theme(&cc.egui_ctx);
                }
                _ => {}
            }
        }
        if let (Some(id), Some(rep)) = (demo_cycle, demo_report) {
            let lines = app.demo_edit_cycle(&id);
            let _ = std::fs::write(&rep, lines.join("\n"));
            std::process::exit(0);
        }
        if let Some(url) = demo_video {
            app.yunx_input = url;
            let c = cc.egui_ctx.clone();
            app.yunx_start(&c);
        }
        app.trigger_scan();
        app
    }

    /// 调试：验证「编辑 → 保存 → 还原」与新增 / 编辑校验的完整数据流（--demo-edit-cycle=<id> --demo-report=<file>）
    fn demo_edit_cycle(&mut self, id: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let n0 = self.entries.len();
        let Some(pos0) = self.entries.iter().position(|e| e.id == id) else {
            out.push(format!("FAIL target not found: {}", id));
            return out;
        };
        let orig = self.entries[pos0].clone();
        let is_base = self.base.entries.iter().any(|b| b.id == id);
        self.open_edit(&orig);
        out.push(format!(
            "open_edit: edit_id_ok={} name_ok={} match_ok={}",
            self.edit_id.as_deref() == Some(id),
            self.add.name == orig.name,
            self.add.match_re == orig.match_re
        ));
        self.add.name = format!("{}（演示修改）", orig.name);
        self.add.desc = "demo-edit-desc".into();
        match self.save_edit() {
            Ok(()) => out.push("save_edit: ok".into()),
            Err(e) => {
                out.push(format!("save_edit: ERR {}", e));
                return out;
            }
        }
        let e1 = self.entries.iter().find(|e| e.id == id).cloned().unwrap_or_default();
        out.push(format!(
            "after_save: count={} expect_count={} pos_same={} name_changed={} desc_changed={} custom={} auto={} match_preserved={} optional_preserved={} custom_rows={} dup_ids={}",
            self.entries.len(),
            n0,
            self.entries.iter().position(|e| e.id == id) == Some(pos0),
            e1.name == format!("{}（演示修改）", orig.name),
            e1.desc == "demo-edit-desc",
            e1.custom,
            e1.auto,
            e1.match_re == orig.match_re,
            e1.optional == orig.optional,
            self.custom.entries.iter().filter(|x| x.id == id).count(),
            self.entries.iter().filter(|e| e.id == id).count()
        ));
        let disk: CustomFile = std::fs::read_to_string(util::appdata_dir().join("custom.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        out.push(format!(
            "disk_custom: rows_for_id={} is_base={}",
            disk.entries.iter().filter(|x| x.id == id).count(),
            is_base
        ));
        if is_base {
            // 还原：移除本地覆盖副本 → 内置默认恢复
            self.custom.entries.retain(|x| x.id != id);
            self.save_custom();
            self.rebuild_entries();
            let e2 = self.entries.iter().find(|e| e.id == id).cloned().unwrap_or_default();
            out.push(format!(
                "after_restore: count={} name_restored={} custom={} custom_rows={}",
                self.entries.len(),
                e2.name == orig.name,
                e2.custom,
                self.custom.entries.iter().filter(|x| x.id == id).count()
            ));
        }
        // 新增表单校验与保存
        self.open_add();
        let err_name = self.save_add().err().unwrap_or_default();
        self.add.name = "Demo Entry".into();
        let err_way = self.save_add().err().unwrap_or_default();
        self.add.winget = "Demo.Entry".into();
        let ok_add = self.save_add().is_ok();
        let added = self.entries.iter().find(|e| e.name == "Demo Entry").cloned();
        out.push(format!(
            "add: err_name=[{}] err_way=[{}] ok={} count={} new_id={}",
            err_name,
            err_way,
            ok_add,
            self.entries.len(),
            added.as_ref().map(|e| e.id.clone()).unwrap_or_default()
        ));
        if let Some(a) = added {
            self.custom.entries.retain(|x| x.id != a.id);
            self.save_custom();
            self.rebuild_entries();
        }
        // 编辑表单校验：空名称、非法正则均应被拒绝且不落盘
        self.open_edit(&orig);
        let blank = self.add.name.clone();
        self.add.name = "   ".into();
        let err_edit = self.save_edit().err().unwrap_or_default();
        self.add.name = blank;
        self.add.match_re = "([".into();
        let err_re = self.save_edit().err().unwrap_or_default();
        self.close_entry_form();
        out.push(format!(
            "edit_validate: err_blank=[{}] err_regex=[{}]",
            err_edit, err_re
        ));
        out
    }

    /// 前台且停在 YunX「解析下载」页时，读取剪贴板并在输入框上方给出建议条（对应 YunX 的
    /// ResolveScreen ClipboardSuggestCard）；后台右下角浮窗由 `clipboard::monitor_start()` 的独立线程负责，
    /// 这样主窗口隐藏到托盘时也能持续检测。
    fn poll_clipboard(&mut self, _ctx: &egui::Context) {
        if !self.settings.clipboard_detect || self.clipboard_disabled {
            self.clipboard_suggest = None;
            return;
        }
        self.clipboard_ignored = crate::clipboard::ignored_text();
        // 只识别 1 分钟内新复制的内容（启动前已有的旧剪贴板与超时老链接均不提示）
        let text = crate::clipboard::fresh_clipboard_text(60_000);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            self.last_clipboard = text;
            self.clipboard_suggest = None;
            return;
        }
        self.last_clipboard = text.clone();
        let candidate = yunx::clipboard_candidate(trimmed);
        // 解析页建议条：只在与输入框内容不同、且未被忽略时出现
        if self.view == View::Yunx
            && self.yunx_tab == 0
            && !self.settings_open
            && !self.add_open
        {
            match candidate.as_ref() {
                Some(p)
                    if trimmed != self.clipboard_ignored
                        && !self.yunx_input.contains(&p.url)
                        && self.yunx_input.trim() != trimmed =>
                {
                    self.clipboard_suggest = Some(trimmed.to_string());
                }
                _ => {
                    self.clipboard_suggest = None;
                }
            }
        } else if self
            .clipboard_suggest
            .as_deref()
            .map_or(false, |t| t.trim() != trimmed)
        {
            self.clipboard_suggest = None;
        }
    }

    fn rebuild_entries(&mut self) {
        let mut v: Vec<Entry> = self.base.entries.clone();
        for c in &self.custom.entries {
            let mut e = c.clone();
            e.custom = true;
            // 与内置条目同 id 的自定义条目 = 本地修改覆盖：替换原位置（不新增重复卡片）
            if let Some(pos) = v.iter().position(|b| b.id == e.id) {
                v[pos] = e;
            } else {
                v.push(e);
            }
        }
        self.entries = v;
        let mut cats = self.base.categories.clone();
        for c in &self.custom.categories {
            if !cats.iter().any(|x| x.id == c.id) {
                cats.push(c.clone());
            }
        }
        self.categories = cats;
    }

    /// 自动发现的条目只代表「扫描时本机装着它」：卸载后扫描不到就自动移除，不再残留成「未安装」卡片
    fn prune_uninstalled_auto(&mut self) {
        let Some(scan) = self.scan.as_ref() else { return };
        if !scan.winget_ok {
            return;
        }
        let stale: Vec<String> = self
            .custom
            .entries
            .iter()
            .filter(|e| e.auto && !e.synced && !scan.snaps.get(&e.id).map(|s| s.installed).unwrap_or(false))
            .map(|e| e.id.clone())
            .collect();
        if stale.is_empty() {
            return;
        }
        self.custom.entries.retain(|e| !stale.contains(&e.id));
        self.save_custom();
        self.rebuild_entries();
    }

    /// 内置清单扩充后：旧版扫描入库的「自动发现」条目若已被内置条目认领（同 winget ID 或内置条目
    /// 已能按名称 / 匹配规则认领该应用），移除自动条目，避免同一软件同时出现内置卡与自动发现卡。
    /// 只清理用户没有改动过的自动条目（描述仍是默认前缀），同步带来的条目不动。
    fn prune_shadowed_auto(&mut self) {
        let base = &self.base.entries;
        let before = self.custom.entries.len();
        self.custom.entries.retain(|e| {
            if !e.auto || e.synced || !e.desc.starts_with("重新扫描自动发现") {
                return true;
            }
            let w = e.winget.trim();
            if !w.is_empty() {
                // winget ID 相同或属于同一产品家族（如 Microsoft.DotNet.DesktopRuntime.8 ↔ .8.x64）
                return !base.iter().any(|b| {
                    !b.winget.is_empty()
                        && (b.winget.trim().eq_ignore_ascii_case(w) || state::winget_family_match(b.winget.trim(), w))
                });
            }
            !base.iter().any(|b| state::entry_claims_name(b, &e.name))
        });
        if self.custom.entries.len() != before {
            self.save_custom();
            self.rebuild_entries();
        }
    }

    /// 重新扫描完成后：把本机 winget list 与注册表卸载项里未收录的软件自动加入清单（分类「自动发现」），写回 custom.json。
    /// 被用户删除过的条目记在 custom.ignored 里，不会再加回。
    fn absorb_discovered(&mut self) {
        if !self.settings.auto_discover {
            return;
        }
        let Some(scan) = self.scan.as_ref() else { return };
        let ignored: HashSet<String> = self.custom.ignored.iter().map(|s| s.to_lowercase()).collect();
        let extras = state::discover_extra(&self.entries, &scan.rows, &ignored);
        let arp_extras = state::discover_extra_arp(&self.entries, &scan.reg_apps, &scan.rows, &ignored);
        if extras.is_empty() && arp_extras.is_empty() {
            return;
        }
        const AUTO_CAT: &str = "auto-discovered";
        if !self.custom.categories.iter().any(|c| c.id == AUTO_CAT) {
            self.custom.categories.push(Category {
                id: AUTO_CAT.into(),
                name: "自动发现".into(),
                icon: "自".into(),
                desc: "重新扫描时从 winget list 与注册表卸载项自动补充的本机额外条目".into(),
            });
        }
        let mut added = 0usize;
        for r in &extras {
            let id = format!("auto-{}", r.id.to_lowercase());
            if self.entries.iter().any(|e| e.id == id) {
                continue;
            }
            self.custom.entries.push(Entry {
                id: id.clone(),
                name: r.name.clone(),
                category: AUTO_CAT.into(),
                desc: format!(
                    "重新扫描自动发现 · winget {} · 当前版本 {}",
                    r.id,
                    if r.version.is_empty() { "未知" } else { r.version.as_str() }
                ),
                winget: r.id.clone(),
                custom: true,
                auto: true,
                ..Default::default()
            });
            if let Some(scan) = self.scan.as_mut() {
                scan.snaps.insert(
                    id,
                    Snap {
                        installed: true,
                        version: r.version.clone(),
                        available: r.available.clone(),
                        via: "winget".into(),
                    },
                );
            }
            added += 1;
        }
        // 注册表卸载项自动发现（winget 没有官方 Id 的应用）：用 match_re 精确匹配 DisplayName 检测已安装
        for r in &arp_extras {
            if self.entries.iter().any(|e| e.id == r.id) {
                continue;
            }
            self.custom.entries.push(Entry {
                id: r.id.clone(),
                name: r.name.clone(),
                category: AUTO_CAT.into(),
                desc: format!(
                    "重新扫描自动发现 · 注册表卸载项 · 当前版本 {}",
                    if r.version.is_empty() { "未知" } else { r.version.as_str() }
                ),
                match_re: regex::escape(&r.name),
                download: r.url.clone(),
                github: state::github_from_url(&r.url).unwrap_or_default(),
                custom: true,
                auto: true,
                ..Default::default()
            });
            if let Some(scan) = self.scan.as_mut() {
                scan.snaps.insert(
                    r.id.clone(),
                    Snap {
                        installed: true,
                        version: r.version.clone(),
                        available: String::new(),
                        via: "registry".into(),
                    },
                );
            }
            added += 1;
        }
        // 升级前已入库的自动发现条目也要补链接：注册表条目直接用卸载项登记的官网 URL
        let mut linked = 0usize;
        for r in &arp_extras {
            if r.url.is_empty() {
                continue;
            }
            let gh = state::github_from_url(&r.url).unwrap_or_default();
            for e in self.custom.entries.iter_mut() {
                if e.id == r.id && e.auto && e.download.is_empty() && e.github.is_empty() {
                    e.download = r.url.clone();
                    e.github = gh.clone();
                    linked += 1;
                }
            }
        }
        if added == 0 && linked == 0 {
            return;
        }
        self.save_custom();
        self.rebuild_entries();
        if added > 0 {
            self.toast(format!("重新扫描：自动新增 {} 个本机条目（分类「自动发现」）", added), ToastKind::Ok);
        }
    }

    /// 自动发现条目的链接缓存键：winget 条目按 winget ID，注册表条目按名称
    fn link_cache_key(e: &Entry) -> String {
        let w = e.winget.trim().to_lowercase();
        if !w.is_empty() {
            return format!("winget:{}", w);
        }
        let n: String = e
            .name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect();
        format!("name:{}", n)
    }

    /// 把链接信息写到对应键的自动发现条目上（只补缺失的槽位，不覆盖已有主页或用户填写的内容）
    fn apply_link_to_entries(&mut self, key: &str, info: &state::LinkInfo) -> bool {
        let mut changed = false;
        for e in self.custom.entries.iter_mut() {
            if !e.auto {
                continue;
            }
            let need_home = e.download.trim().is_empty();
            let need_gh = e.github.trim().is_empty();
            if !(need_home || need_gh) {
                continue;
            }
            if Self::link_cache_key(e) != key {
                continue;
            }
            let mut hit = false;
            if need_home {
                let hp = if !info.homepage.trim().is_empty() { info.homepage.trim() } else { info.github.trim() };
                if !hp.is_empty() {
                    e.download = hp.to_string();
                    hit = true;
                }
            }
            if need_gh && !info.github.trim().is_empty() {
                e.github = info.github.trim().to_string();
                hit = true;
            }
            changed |= hit;
        }
        changed
    }

    /// 把缓存里的链接信息写回自动发现条目
    fn apply_cached_links(&mut self) -> bool {
        let keys: Vec<String> = self.link_cache.keys().cloned().collect();
        let mut changed = false;
        for key in keys {
            if let Some(info) = self.link_cache.get(&key).cloned() {
                changed |= self.apply_link_to_entries(&key, &info);
            }
        }
        if changed {
            self.save_custom();
            self.rebuild_entries();
        }
        changed
    }

    /// 为还没有主页 / GitHub 链接的自动发现条目补链接：
    /// 命中缓存立即补上；未查询过的条目交给后台线程依次查 winget show 元数据与 GitHub 仓库。
    fn start_link_enrich(&mut self) {
        // 1) 已有缓存：直接写回条目
        self.apply_cached_links();
        // 2) 收集待查询条目（每个键只查一次）
        let mut jobs: Vec<(String, String, String)> = Vec::new();
        for e in &self.custom.entries {
            if !e.auto || (!e.download.trim().is_empty() && !e.github.trim().is_empty()) {
                continue;
            }
            let key = Self::link_cache_key(e);
            if self.link_cache.contains_key(&key) || self.link_pending.contains(&key) || jobs.iter().any(|j| j.0 == key) {
                continue;
            }
            jobs.push((key, e.name.clone(), e.winget.trim().to_string()));
        }
        if jobs.is_empty() {
            return;
        }
        for (key, _, _) in &jobs {
            self.link_pending.insert(key.clone());
        }
        let tx = self.link_tx.clone();
        let token = self.settings.github_token.trim().to_string();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new()
                .timeout_connect(std::time::Duration::from_secs(6))
                .timeout_read(std::time::Duration::from_secs(10))
                .timeout(std::time::Duration::from_secs(15))
                .user_agent("Armory-LinkLookup/1.0")
                .build();
            for (key, name, winget) in jobs {
                let meta = if winget.is_empty() {
                    state::WingetMeta::default()
                } else {
                    state::winget_meta(&winget)
                };
                let info = state::infer_links(&agent, &name, &winget, &meta, &token);
                let _ = tx.send((key, info));
            }
        });
    }

    fn save_link_cache(&self) {
        let p = util::appdata_dir().join("link_cache.json");
        if let Ok(s) = serde_json::to_string_pretty(&self.link_cache) {
            let _ = std::fs::write(p, s);
        }
    }

    /// 手动重新查找单个应用的主页 / GitHub 链接：不受旧缓存与「必须两个都空」限制，只补缺失槽位。
    /// from_form = true 表示从编辑弹窗触发（同步把查到的链接填回弹窗空输入框并显示行内结果）。
    fn start_rediscover_links(&mut self, ctx: &egui::Context, e: &Entry, from_form: bool) {
        if self.relink_pending.contains(&e.id) {
            return;
        }
        self.relink_pending.insert(e.id.clone());
        if from_form {
            self.relink_form_entry = Some(e.id.clone());
            self.relink_form_msg = Some("正在查找官网 / GitHub 链接…".into());
        }
        self.toast_visible(format!("正在查找「{}」的官网 / GitHub 链接…", e.name), ToastKind::Info);
        let id = e.id.clone();
        let name = e.name.clone();
        let winget = e.winget.trim().to_string();
        let token = self.settings.github_token.trim().to_string();
        let tx = self.relink_tx.clone();
        let rctx = ctx.clone();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new()
                .timeout_connect(std::time::Duration::from_secs(6))
                .timeout_read(std::time::Duration::from_secs(10))
                .timeout(std::time::Duration::from_secs(15))
                .user_agent("Armory-LinkLookup/1.0")
                .build();
            let meta = if winget.is_empty() { state::WingetMeta::default() } else { state::winget_meta(&winget) };
            let info = state::infer_links(&agent, &name, &winget, &meta, &token);
            let res = if info.checked {
                Ok(info)
            } else {
                Err("GitHub 查询限流或网络失败，请稍后重试".to_string())
            };
            let _ = tx.send((id, res));
            rctx.request_repaint();
        });
    }

    fn save_custom(&self) {
        let p = util::appdata_dir().join("custom.json");
        if let Ok(s) = serde_json::to_string_pretty(&self.custom) {
            let _ = std::fs::write(p, s);
        }
    }

    fn save_settings(&mut self) {
        self.settings.dirty = false;
        let p = util::appdata_dir().join("settings.json");
        if let Ok(s) = serde_json::to_string_pretty(&self.settings) {
            let _ = std::fs::write(p, s);
        }
        // 立即生效：后续下载任务按新的存放位置保存
        util::set_download_root(&self.settings.download_dir);
    }

    /// 设置页自动保存：停手约 0.8 秒或关闭设置窗口时把当前设置持久化并立即生效。
    /// 下载目录输入中途无效时不写入非法路径（磁盘沿用上次有效路径，输入框内容保留继续编辑）；
    /// 同步目标/密码变动且开启自动同步时，8 秒防抖后自动同步一次。
    fn persist_settings_auto(&mut self, ctx: &egui::Context) {
        if !self.settings.dirty {
            return;
        }
        let sync_cfg_changed = self.settings.sync_auto
            && sync_cfg_signature(&self.settings) != sync_cfg_signature(&self.settings_backup);
        let auto_check_was = self.settings_backup.auto_check_update;

        self.settings.threads = self.settings.threads.clamp(1, 32);
        self.settings.concurrency = self.settings.concurrency.clamp(1, 8);
        self.settings.retry_count = self.settings.retry_count.min(10);
        self.settings.speed_limit_mbps = self.settings.speed_limit_mbps.min(100);
        self.jobs.concurrency.store(self.settings.concurrency.max(1), Ordering::SeqCst);
        self.settings.dirty = false;
        self.settings_dirty_at = None;
        self.settings_dirty_sig.clear();

        let mut to_save = self.settings.clone();
        let download_dir_valid = match util::validate_download_root(&to_save.download_dir) {
            Ok(norm) => {
                to_save.download_dir = norm.clone();
                self.settings.download_dir = norm;
                true
            }
            Err(_) => {
                to_save.download_dir = self.settings_backup.download_dir.clone();
                false
            }
        };
        if to_save.auto_start != self.settings_backup.auto_start {
            if let Err(e) = util::set_autostart(to_save.auto_start) {
                self.toast(format!("开机自启设置失败：{}", e), ToastKind::Err);
                to_save.auto_start = self.settings_backup.auto_start;
                self.settings.auto_start = to_save.auto_start;
            }
        }
        to_save.dirty = false;
        let p = util::appdata_dir().join("settings.json");
        if let Ok(s) = serde_json::to_string_pretty(&to_save) {
            let _ = std::fs::write(p, s);
        }
        if download_dir_valid {
            util::set_download_root(&to_save.download_dir);
        }
        self.settings_backup = to_save;
        self.refresh_theme(ctx);

        if sync_cfg_changed {
            self.cfg_auto_sync_at = Some(Instant::now() + Duration::from_secs(8));
        }
        if !auto_check_was && self.settings.auto_check_update {
            self.next_auto_check = Some(Instant::now() + Duration::from_millis(400));
        }
    }

    fn refresh_theme(&mut self, ctx: &egui::Context) {
        let (dark, pal) = theme::resolve(&self.settings.theme, self.sys_light);
        self.dark = dark;
        self.pal = pal;
        theme::apply_style(ctx, &self.pal);
    }

    /// 从下载任务标题里取出文件 / 项目显示名（去掉「YunX 下载」「更新」等前缀）
    fn download_done_name(title: &str) -> &str {
        title
            .strip_prefix("YunX 下载 ")
            .or_else(|| title.strip_prefix("YunX 视频 "))
            .or_else(|| title.strip_prefix("更新 "))
            .or_else(|| title.strip_prefix("下载 "))
            .unwrap_or(title)
    }

    fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        // 只在出错（异常 / 操作未通过校验）时提示：成功、完成、已开始、已复制等 Ok / Info 不再打扰
        if matches!(kind, ToastKind::Ok | ToastKind::Info) {
            return;
        }
        self.push_toast(text.into(), kind);
    }

    /// 用户主动点击操作（如手动重查主页/GitHub）的结果提示：成功/无变化也明确展示，不受静默过滤影响
    fn toast_visible(&mut self, text: impl Into<String>, kind: ToastKind) {
        self.push_toast(text.into(), kind);
    }

    fn push_toast(&mut self, text: String, kind: ToastKind) {
        self.push_toast_inner(text, kind, false);
    }

    /// 发现新版本提示：不受 Ok/Info 静默过滤影响，可点击直达更新页签
    fn push_update_toast(&mut self, text: String) {
        self.push_toast_inner(text, ToastKind::Warn, true);
    }

    fn push_toast_inner(&mut self, text: String, kind: ToastKind, goto_repo: bool) {
        let life_ms = if goto_repo { 12000 } else { TOAST_LIFE_MS };
        // 同样内容的提示不重复堆叠：刷新已有那一条的计时与类型，并移到最新位置
        if let Some(pos) = self.toasts.iter().position(|t| t.text == text || (goto_repo && t.goto_repo)) {
            let mut t = self.toasts.remove(pos);
            t.kind = kind;
            t.born = Instant::now();
            t.goto_repo = goto_repo;
            t.life_ms = life_ms;
            self.toasts.push(t);
            return;
        }
        self.toasts.push(Toast {
            text,
            kind,
            born: Instant::now(),
            goto_repo,
            life_ms,
        });
        if self.toasts.len() > TOAST_MAX {
            self.toasts.remove(0);
        }
    }

    fn trigger_scan(&mut self) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        let tx = self.scan_tx.clone();
        let entries = self.entries.clone();
        let env_items = self.base.env_items.clone();
        std::thread::spawn(move || {
            let data = state::scan_all(&entries, &env_items);
            let _ = tx.send(data);
        });
    }

    fn snap_of(&self, e: &Entry) -> Snap {
        if let Some(s) = &self.scan {
            if let Some(sn) = s.snaps.get(&e.id) {
                return sn.clone();
            }
            // 刚新增、还没进扫描结果的条目：默认未安装
            if e.custom {
                return Snap::default();
            }
        }
        e.snap.clone()
    }

    fn submit_winget_job(&mut self, title: String, args: Vec<String>) -> u64 {
        let job = self
            .jobs
            .submit(title, format!("winget {}", args.join(" ")), Payload::Winget { args }, None);
        self.jobs_open = true;
        job.id
    }

    fn submit_winget(&mut self, title: String, args: Vec<String>) {
        self.submit_winget_job(title, args);
    }

    /// 本机软件更新：先用 winget 解析官方安装包信息，再走 YunX 多线程分片/断点续传下载并校验安装；
    /// 安装器类型不支持或下载失败时任务内部会自动回退到 winget 原生更新
    fn submit_update(&mut self, name: &str, winget_id: &str) {
        let prog = DlProgress::new();
        let mirrors = self.settings.active_mirrors();
        let threads = self.settings.threads;
        let res = self.jobs.submit_unique(
            format!("更新 {}", name),
            format!("YunX 多线程下载 · {} 线程 · {} 个镜像", threads, mirrors.len()),
            Payload::WingetUpdate {
                winget: winget_id.to_string(),
                name: name.to_string(),
                threads,
                mirrors,
                auto_mirror: self.settings.auto_mirror,
                opts: self.settings.download_opts(),
            },
            Some(prog),
        );
        match res {
            Ok(_) => self.jobs_open = true,
            // 同一软件已在任务中：弹窗让用户选继续下载 / 重新下载 / 跳至任务 / 取消
            Err(existing) => self.jobs_dup = Some(existing),
        }
    }

    /// 卸载：
/// - 默认（`task_uninstall = false`）交给 Windows 系统：用 ShellExecuteEx 调起注册表 UninstallString
///   （或安装目录里的卸载程序），找不到系统卸载入口时打开 Windows「安装的应用」页面；
/// - 设置里开启「任务卸载」后，才由本应用任务队列执行：优先 winget（失败自动改用备选卸载命令），
///   没有 winget id 时直接走注册表 / 安装目录里的卸载命令。
    fn start_uninstall(&mut self, e: &Entry) {
        let name = e.name.clone();
        if self.settings.task_uninstall {
            let fallback = self.uninstall_cmd_of(e);
            if !e.winget.is_empty() {
                let jid = self.submit_winget_job(format!("卸载 {}", name), winget_uninstall_args(&e.winget));
                self.uninstall_fallback.insert(jid, (name, fallback));
            } else if let Some(cmd) = fallback {
                self.submit_uninstall_fallback(&name, &cmd, false);
            } else {
                self.toast(
                    format!("{} 没有可用的卸载方式（winget 未跟踪，安装目录里也没找到卸载程序）", name),
                    ToastKind::Warn,
                );
            }
            return;
        }
        if let Some(cmd) = self.uninstall_cmd_of(e) {
            if let Err(err) = crate::util::hand_to_system_uninstall(&cmd, Some(self.rescan_flag.clone())) {
                self.toast(format!("无法调起系统卸载：{}", err), ToastKind::Err);
            }
        } else if !crate::util::open_system_apps_page() {
            self.toast(format!("无法打开系统卸载界面（{}）", name), ToastKind::Err);
        }
    }

    /// 任务卸载：用注册表 UninstallString / 安装目录里的卸载程序执行卸载。
    /// 用 `start "" /wait <命令>` 包一层：路径带空格/引号/参数都能被 cmd 正确解析，并等卸载程序真正结束再收尾触发重扫
    fn submit_uninstall_fallback(&mut self, name: &str, cmd: &str, after_winget_fail: bool) {
        let line = format!("start \"\" /wait {}", cmd);
        let sub = if after_winget_fail {
            format!("winget 卸载失败 · 改用备选卸载：{}", cmd)
        } else {
            format!("备选卸载：{}", cmd)
        };
        self.jobs
            .submit(format!("卸载 {}", name), sub, Payload::Cmd { line }, None);
        self.jobs_open = true;
    }

    fn submit_gh(&mut self, e: &Entry) {
        let prog = DlProgress::new();
        let mirrors = self.settings.active_mirrors();
        let res = self.jobs.submit_unique(
            format!("下载 {}", e.name),
            format!("GitHub 多线程下载 · {} 线程 · {} 个镜像", self.settings.threads, mirrors.len()),
            Payload::GhDownload {
                github: e.github.clone(),
                pattern: e.gh_asset.clone(),
                mirrors,
                auto_mirror: self.settings.auto_mirror,
                threads: self.settings.threads,
                opts: self.settings.download_opts(),
            },
            Some(prog),
        );
        match res {
            Ok(_) => self.jobs_open = true,
            Err(existing) => self.jobs_dup = Some(existing),
        }
    }

    /// 后台查询 Gitee 最新 Release / 标签（不阻塞 UI，完成后自动重绘）
    fn start_update_check(&mut self, ctx: &egui::Context) {
        self.start_update_check_ex(ctx, false);
    }

    /// auto = true 表示由「自动检测更新」触发：发现新版只提示（设置按钮 + toast），不自动弹窗
    fn start_update_check_ex(&mut self, ctx: &egui::Context, auto: bool) {
        if matches!(self.update_state, UpdateState::Checking) {
            return;
        }
        self.update_state = UpdateState::Checking;
        self.update_check_auto = auto;
        let (tx, rx) = channel();
        self.update_rx = Some(rx);
        let token = self.settings.gitee_token.trim().to_string();
        let ui_ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = selfupdate::check_latest(&token);
            let _ = tx.send(res);
            ui_ctx.request_repaint();
        });
    }

    /// 用多线程分块下载器下载自更新安装包；完成后任务队列会自动启动安装程序
    fn submit_url_download(&mut self, url: &str, name: &str, version: &str) {
        let prog = DlProgress::new();
        let res = self.jobs.submit_unique(
            format!("更新 藏器 v{}", version),
            format!("Gitee Release 多线程下载 · {} 线程 · {}", self.settings.threads, name),
            Payload::UrlDownload {
                url: url.to_string(),
                name: name.to_string(),
                threads: self.settings.threads,
                mirrors: self.settings.active_mirrors(),
                auto_mirror: self.settings.auto_mirror,
                download_only: false,
                opts: self.settings.download_opts(),
            },
            Some(prog),
        );
        match res {
            Ok(_) => self.jobs_open = true,
            Err(existing) => self.jobs_dup = Some(existing),
        }
    }

    // ------------------------------------------------------------------ Komi Store（内嵌）
    /// 当前工作区对应的仓库查询类型：Komi Store = 应用（默认），SKILLS = agent-skills 仓库
    fn repo_kind(&self) -> komi::QueryKind {
        if self.view == View::Skills {
            komi::QueryKind::AgentSkills
        } else {
            komi::QueryKind::Apps
        }
    }

    /// 当前 Komi 系列工作区的展示名
    fn workspace_brand(&self) -> &'static str {
        if self.view == View::Skills {
            "SKILLS"
        } else {
            "Komi Store"
        }
    }

    /// 工作区实际生效的筛选：SKILLS 仓库固定 topic:agent-skills，不参与应用平台 / 应用分类过滤，
    /// 但使用 SKILLS 专属分类
    fn komi_effective_filters(&self) -> (komi::FeedPlatform, komi::FeedCategory, komi::SkillCategory) {
        if self.view == View::Skills {
            (komi::FeedPlatform::All, komi::FeedCategory::All, self.komi_skill_category)
        } else {
            (self.komi_platform, self.komi_category, komi::SkillCategory::All)
        }
    }

    /// 组装一次列表流请求：查询串 / 排序字段 / 请求标识
    /// （发现流走 平台 + 分类 + 关键词；排行榜走 榜单口径 + 平台；SKILLS 类型统一叠加 topic:agent-skills 与 SKILLS 分类）
    fn komi_query_parts(&self, tab: usize, query: String) -> (String, &'static str, KomiKey) {
        let kind = self.repo_kind();
        let (plat, cat, skill_cat) = self.komi_effective_filters();
        if tab == KOMI_TAB_RANK {
            let chart = self.komi_rank;
            let q = komi::rank_query_for(kind, chart, plat, skill_cat);
            (q, komi::rank_sort(chart), (tab, String::new(), plat, cat, skill_cat, Some(chart), kind))
        } else {
            let q = komi::feed_query_for(kind, plat, cat, skill_cat, &query);
            (q, "stars", (tab, query, plat, cat, skill_cat, None, kind))
        }
    }

    fn komi_fetch(&mut self, ctx: &egui::Context, tab: usize, query: String) {
        if !komi_is_feed_tab(tab) {
            return;
        }
        let kw = if tab == KOMI_TAB_RANK { String::new() } else { query.trim().to_string() };
        let kind = self.repo_kind();
        let (plat, cat, skill_cat) = self.komi_effective_filters();
        let chart = self.komi_rank;
        let key = self.komi_query_parts(tab, query).2;
        // 同一子页签内已有旧结果时保留旧列表，只在顶部显示加载条；切到其它子页签 / 首次加载仍显示原占位
        let keep_old = self.komi_key.0 == tab
            && matches!(&self.komi_feed, KomiFeed::Done(Ok(v)) if !v.is_empty());
        self.komi_key = key.clone();
        if keep_old {
            self.komi_feed_refreshing = true;
        } else {
            self.komi_feed = KomiFeed::Loading;
            self.komi_feed_refreshing = false;
        }
        self.komi_page = 1;
        self.komi_has_more = false;
        self.komi_more_loading = false;
        self.komi_auto_more_y = None;
        let tx = self.komi_res_tx.clone();
        let token = self.settings.github_token.clone();
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = if tab == KOMI_TAB_RANK {
                komi::rank_page_for(&ag, kind, chart, plat, skill_cat, &token, 1)
            } else if kw.is_empty() {
                // 发现流：Komi 应用走原版后台 /feed，SKILLS 走 GitHub topic:agent-skills + 分类搜索
                komi::feed_page_for(&ag, kind, plat, cat, skill_cat, &token, 1)
            } else {
                // 关键词搜索：Komi 应用走原版后台索引 + GitHub 兜底，SKILLS 直接查 GitHub topic:agent-skills + 分类
                komi::keyword_search_page_for(&ag, kind, skill_cat, &kw, plat, &token, 1)
            };
            let _ = tx.send(KomiRes::Feed { key, res });
            ui.request_repaint();
        });
    }

    /// 卡片列表：加载下一页并追加到当前列表
    /// 切子页签 / 平台 / 分类前保存当前列表内容与滚动位置到缓存
    fn save_komi_list_snapshot(&mut self) {
        if komi_is_feed_tab(self.komi_tab) {
            if let KomiFeed::Done(Ok(list)) = &self.komi_feed {
                if !list.is_empty() {
                    if self.komi_feed_cache.len() > 40 {
                        self.komi_feed_cache.clear();
                    }
                    self.komi_feed_cache.insert(
                        self.komi_key.clone(),
                        KomiFeedSnap {
                            repos: list.clone(),
                            page: self.komi_page.max(1),
                            has_more: self.komi_has_more,
                            scroll_y: self.komi_scroll_y,
                        },
                    );
                }
            }
        }
        if let Some(idx) = komi_gh_idx(self.komi_tab) {
            if let KomiGhFeed::Done(Ok((list, has_more))) = &self.komi_gh_feed[idx] {
                self.komi_gh_cache[idx] = Some(KomiGhSnap {
                    repos: list.clone(),
                    page: self.komi_gh_page[idx].max(1),
                    has_more: *has_more,
                    scroll_y: self.komi_scroll_y,
                });
            }
        }
    }

    /// 切到发现 / 排行榜页签：命中缓存则恢复列表和滚动位置（不重新联网白屏），未命中走原拉取流程
    fn komi_restore_feed_or_fetch(&mut self, ctx: &egui::Context, tab: usize, q: String) {
        let key = self.komi_query_parts(tab, q.clone()).2;
        self.komi_key = key.clone();
        if let Some(snap) = self.komi_feed_cache.get(&key).cloned() {
            self.komi_feed = KomiFeed::Done(Ok(snap.repos));
            self.komi_feed_refreshing = false;
            self.komi_page = snap.page;
            self.komi_has_more = snap.has_more;
            self.komi_more_loading = false;
            self.komi_auto_more_y = None;
            self.komi_list_scroll_top = false;
            self.komi_scroll_restore = Some(snap.scroll_y);
        } else {
            self.komi_list_scroll_top = true;
            self.komi_scroll_restore = None;
            self.komi_fetch(ctx, tab, q);
        }
    }

    /// 切到星标 / 仓库页签：命中缓存则恢复列表与滚动位置（不重新请求第 1 页），否则按原流程拉取
    fn komi_restore_gh_or_fetch(&mut self, ctx: &egui::Context, tab: usize) {
        let Some(idx) = komi_gh_idx(tab) else { return };
        let has_token = !self.settings.github_token.trim().is_empty();
        if has_token {
            if let Some(snap) = self.komi_gh_cache[idx].clone() {
                // 递增 gen，丢弃切走期间尚未回来的旧分页回包，避免污染恢复后的列表
                self.komi_gh_gen[idx] = self.komi_gh_gen[idx].wrapping_add(1);
                self.komi_gh_feed[idx] = KomiGhFeed::Done(Ok((snap.repos, snap.has_more)));
                self.komi_gh_page[idx] = snap.page;
                self.komi_gh_more_busy[idx] = false;
                self.komi_gh_auto_more_y[idx] = None;
                self.komi_gh_more_failed[idx] = false;
                self.komi_list_scroll_top = false;
                self.komi_scroll_restore = Some(snap.scroll_y);
                return;
            }
        }
        self.komi_list_scroll_top = true;
        self.komi_scroll_restore = None;
        self.komi_gh_fetch(ctx, tab);
    }

    fn komi_fetch_more(&mut self, ctx: &egui::Context) {
        if !komi_is_feed_tab(self.komi_tab) || self.komi_more_loading || !self.komi_has_more {
            return;
        }
        let (tab, query) = (self.komi_tab, self.komi_query.clone());
        let kw = if tab == KOMI_TAB_RANK { String::new() } else { query.trim().to_string() };
        let kind = self.repo_kind();
        let (plat, cat, skill_cat) = self.komi_effective_filters();
        let chart = self.komi_rank;
        let key = self.komi_query_parts(tab, query).2;
        let page = self.komi_page + 1;
        self.komi_more_loading = true;
        let tx = self.komi_res_tx.clone();
        let token = self.settings.github_token.clone();
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = if tab == KOMI_TAB_RANK {
                komi::rank_page_for(&ag, kind, chart, plat, skill_cat, &token, page)
            } else if kw.is_empty() {
                komi::feed_page_for(&ag, kind, plat, cat, skill_cat, &token, page)
            } else {
                komi::keyword_search_page_for(&ag, kind, skill_cat, &kw, plat, &token, page)
            };
            let _ = tx.send(KomiRes::More { key, page, res });
            ui.request_repaint();
        });
    }

    /// 「我的 · 星标 / 仓库」：后台拉取当前 GitHub 账号的星标仓库 / 仓库列表（第 1 页）
    fn komi_gh_fetch(&mut self, ctx: &egui::Context, tab: usize) {
        let Some(idx) = komi_gh_idx(tab) else { return };
        let token = self.settings.github_token.trim().to_string();
        self.komi_gh_gen[idx] = self.komi_gh_gen[idx].wrapping_add(1);
        let gen = self.komi_gh_gen[idx];
        self.komi_gh_page[idx] = 0;
        self.komi_gh_more_busy[idx] = false;
        self.komi_gh_auto_more_y[idx] = None;
        self.komi_gh_more_failed[idx] = false;
        if token.is_empty() {
            self.komi_gh_feed[idx] = KomiGhFeed::NotLoggedIn;
            self.toast(
                "GitHub 尚未登录，请先到「设置 → Komi 商店」填写 GitHub 令牌",
                ToastKind::Warn,
            );
            return;
        }
        self.komi_gh_feed[idx] = KomiGhFeed::Loading;
        let tx = self.komi_res_tx.clone();
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = if idx == 0 {
                komi::user_starred(&ag, &token, 1)
            } else {
                komi::user_repos(&ag, &token, 1)
            };
            let _ = tx.send(KomiRes::GithubList { idx, gen, page: 1, res });
            ui.request_repaint();
        });
    }

    /// 「我的 · 星标 / 仓库」：加载下一页并追加
    fn komi_gh_fetch_more(&mut self, ctx: &egui::Context, tab: usize) {
        let Some(idx) = komi_gh_idx(tab) else { return };
        if self.komi_gh_more_busy[idx] {
            return;
        }
        let has_more = matches!(&self.komi_gh_feed[idx], KomiGhFeed::Done(Ok((_, true))));
        if !has_more {
            return;
        }
        let token = self.settings.github_token.trim().to_string();
        if token.is_empty() {
            return;
        }
        let page = self.komi_gh_page[idx] + 1;
        let gen = self.komi_gh_gen[idx];
        self.komi_gh_more_busy[idx] = true;
        self.komi_gh_more_failed[idx] = false;
        let tx = self.komi_res_tx.clone();
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = if idx == 0 {
                komi::user_starred(&ag, &token, page)
            } else {
                komi::user_repos(&ag, &token, page)
            };
            let _ = tx.send(KomiRes::GithubList { idx, gen, page, res });
            ui.request_repaint();
        });
    }

    /// 解析仓库最新 Release 并选 Windows 安装包；`download_only=true` 时只下载保存不启动安装
    fn komi_install(&mut self, ctx: &egui::Context, full_name: &str, display_name: &str, download_only: bool) {
        if self.komi_busy.contains_key(full_name) {
            return;
        }
        self.komi_busy.insert(full_name.to_string(), download_only);
        let tx = self.komi_res_tx.clone();
        let token = self.settings.github_token.clone();
        let full = full_name.to_string();
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = komi::latest_release(&ag, &full, &token).map(|rel| {
                let idx = komi::pick_asset(&rel.assets);
                (rel, idx)
            });
            let _ = tx.send(KomiRes::Release { full_name: full, res });
            ui.request_repaint();
        });
        self.toast(
            format!(
                "正在解析 {} 的 Release 资产（{}）…",
                display_name,
                if download_only { "仅下载" } else { "下载并安装" }
            ),
            ToastKind::Info,
        );
    }

    fn komi_apply_release(&mut self, full_name: String, res: Result<(komi::Release, Option<usize>), String>) {
        let download_only = self.komi_busy.remove(&full_name).unwrap_or(false);
        match res {
            Ok((rel, Some(idx))) => {
                let asset = rel.assets[idx].clone();
                let name = full_name.rsplit('/').next().unwrap_or(&full_name).to_string();
                self.komi_submit_asset(&full_name, &name, &rel.display_ver(), &asset, download_only);
            }
            Ok((rel, None)) => {
                self.toast(
                    format!("{} v{} 的 Release 里没有 Windows 安装包（.exe / .msi / .zip）", full_name, rel.display_ver()),
                    ToastKind::Warn,
                );
            }
            Err(e) => self.toast(format!("解析 {} 失败：{}", full_name, e), ToastKind::Err),
        }
    }

    /// 提交一个 Komi 资产下载任务：`download_only=false` 完成后自动启动安装并记录到「已安装」
    fn komi_submit_asset(
        &mut self,
        full_name: &str,
        display_name: &str,
        version: &str,
        asset: &komi::Asset,
        download_only: bool,
    ) {
        let dest = util::download_root().join(&asset.name);
        let mirrors = self.settings.active_mirrors();
        let threads = self.settings.threads;
        let prog = DlProgress::new();
        let title = if download_only {
            format!("下载 {} {}", display_name, asset.name)
        } else {
            format!("安装 {} {}", display_name, version)
        };
        let sub = format!(
            "{} · {} · {} 线程 · {} 个镜像{}",
            self.workspace_brand(),
            asset.name,
            threads,
            mirrors.len(),
            if download_only { " · 仅下载" } else { "" }
        );
        let job = match self.jobs.submit_unique(
            title,
            sub,
            Payload::UrlDownload {
                url: asset.url.clone(),
                name: asset.name.clone(),
                threads,
                mirrors,
                auto_mirror: self.settings.auto_mirror,
                download_only,
                opts: self.settings.download_opts(),
            },
            Some(prog),
        ) {
            Ok(j) => j,
            Err(existing) => {
                self.jobs_dup = Some(existing);
                return;
            }
        };
        if !download_only {
            self.komi_pending.push((
                job.id,
                komi::InstalledItem {
                    full_name: full_name.to_string(),
                    name: display_name.to_string(),
                    version: version.to_string(),
                    asset: asset.name.clone(),
                    path: dest.display().to_string(),
                    time: util::now_full(),
                },
            ));
        }
        self.jobs_open = true;
        let size_txt = if asset.size > 0 { format!("，{}", util::fmt_bytes(asset.size)) } else { String::new() };
        if download_only {
            self.toast(format!("已开始下载 {}{}（仅保存到下载目录）", asset.name, size_txt), ToastKind::Ok);
        } else {
            self.toast(format!("已开始下载并安装 {}{}", asset.name, size_txt), ToastKind::Ok);
        }
    }

    /// 进入 Komi Store 详情页（整页，不是弹窗）并后台加载最新 Release（资产列表 / 更新说明）
    /// 已有缓存时立即展示缓存内容（不转圈白屏），同时在后台静默拉最新数据刷新
    fn komi_open_detail(&mut self, ctx: &egui::Context, repo: komi::Repo) {
        self.komi_plat = komi::current_platform();
        self.komi_rel_idx = 0;
        let ck = repo.full_name.trim().to_lowercase();
        let cached_rel = self.komi_rel_cache.get(&ck).cloned();
        let cached_rd = self.komi_readme_cache.get(&ck).cloned();
        self.komi_readme = cached_rd.map(Ok);
        self.komi_detail_scroll_top = true;
        let init_state = match cached_rel {
            Some(r) => KomiDetailState::Done(Ok(r)),
            None => KomiDetailState::Loading,
        };
        self.komi_detail = Some((repo.clone(), init_state));
        // SKILLS 详情页不提供下载 / 安装，但仍展示最新 Release 说明与 Release 页面入口
        let tx = self.komi_res_tx.clone();
        let token = self.settings.github_token.clone();
        let full = repo.full_name.clone();
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = komi::latest_release(&ag, &full, &token).map(|r| vec![r]);
            let _ = tx.send(KomiRes::Detail { full_name: full, res });
            ui.request_repaint();
        });
        // 并行读取 README
        let tx2 = self.komi_res_tx.clone();
        let token2 = self.settings.github_token.clone();
        let full2 = repo.full_name.clone();
        let ui2 = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = komi::fetch_readme(&ag, &full2, &token2);
            let _ = tx2.send(KomiRes::Readme { full_name: full2, res });
            ui2.request_repaint();
        });
        // 已有 GitHub 令牌时并行查询该仓库是否已 Star
        let token_star = self.settings.github_token.trim().to_string();
        if !token_star.is_empty() {
            let tx3 = self.komi_res_tx.clone();
            let full3 = repo.full_name.clone();
            let ui3 = ctx.clone();
            std::thread::spawn(move || {
                let ag = komi::agent();
                let res = komi::star_status(&ag, &full3, &token_star);
                let _ = tx3.send(KomiRes::StarStatus { full_name: full3, res });
                ui3.request_repaint();
            });
        }
    }

    /// 从本机软件跳入 Komi Store 指定 GitHub 仓库详情（对应安卓 openKomiGithubRepo），并后台补全真实简介/星数
    fn komi_open_github_url(&mut self, ctx: &egui::Context, gh_url: &str) {
        let Some(canon) = state::github_from_url(gh_url) else {
            self.toast("该 GitHub 地址不是标准仓库链接", ToastKind::Warn);
            return;
        };
        let full = canon
            .split_once("github.com/")
            .map(|x| x.1.trim_matches('/').to_string())
            .unwrap_or_default();
        if full.is_empty() {
            self.toast("无法从链接解析仓库名", ToastKind::Warn);
            return;
        }
        let name = full.rsplit('/').next().unwrap_or("").to_string();
        let repo = komi::Repo {
            full_name: full.clone(),
            name,
            html_url: format!("https://github.com/{}", full),
            ..Default::default()
        };
        self.view = View::Komi;
        self.komi_open_detail(ctx, repo);
        let tx = self.komi_res_tx.clone();
        let token = self.settings.github_token.clone();
        let ctx2 = ctx.clone();
        let full_for_thread = full.clone();
        std::thread::spawn(move || {
            let res = komi::repo_info(&komi::agent(), &full_for_thread, &token);
            let _ = tx.send(KomiRes::RepoMeta { full_name: full_for_thread, res });
            ctx2.request_repaint();
        });
    }

    /// Komi Store：Star / 取消 Star 仓库（GitHub 账号，需令牌）
    fn komi_toggle_star(&mut self, ctx: &egui::Context, full_name: &str, star: bool) {
        if self.komi_star_busy {
            return;
        }
        self.komi_star_busy = true;
        let tx = self.komi_res_tx.clone();
        let token = self.settings.github_token.clone();
        let full = full_name.to_string();
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = komi::set_star(&ag, &full, &token, star).map(|_| star);
            let _ = tx.send(KomiRes::Star { full_name: full, res });
            ui.request_repaint();
        });
    }

    /// 翻译服务是否处于暂停期（额度耗尽 / 限流后自动恢复；截止时间持久化在 komi.json）
    fn komi_tr_paused(&self) -> bool {
        self.komi_file.translate_paused_until > komi::unix_now()
    }

    fn komi_tr_paused_msg(&self) -> String {
        let left = self.komi_file.translate_paused_until.saturating_sub(komi::unix_now());
        if left > 120 {
            let hours = (left + 3599) / 3600;
            format!(
                "MyMemory 今日免费翻译额度已用完，自动翻译已暂停（约 {} 小时后恢复，已缓存的译文正常显示）",
                hours
            )
        } else {
            "MyMemory 翻译接口暂时限流，自动翻译稍后自动恢复".to_string()
        }
    }

    /// 暂停自动翻译并清空等待队列：quota=true 暂停 24 小时（当日免费额度用完），否则暂停 60 秒（瞬时限流）。
    /// 同一暂停周期只弹一次琥珀色提示，不再逐条弹红色「翻译失败」。
    fn komi_pause_translate(&mut self, quota: bool) {
        let secs = if quota { 24 * 3600 } else { 60 };
        self.komi_file.translate_paused_until = komi::unix_now() + secs;
        komi::save(&self.komi_file);
        while let Some((full, _, _)) = self.komi_tr_queue.pop_front() {
            self.komi_tr_queued.remove(&full);
        }
        if !self.komi_tr_pause_notified {
            self.komi_tr_pause_notified = true;
            let msg = self.komi_tr_paused_msg();
            self.toast(msg, ToastKind::Warn);
        }
    }

    /// 文本缓存查词：按 scope + 归一化原文哈希查找（命中不调用接口、不消耗额度，暂停期间也能用）
    fn tr_cache_get(&self, scope: &str, text: &str) -> Option<String> {
        self.tr_cache.get(&komi::tr_key(scope, text)).cloned()
    }

    /// 写入文本缓存并落盘到 translate_cache.json
    fn tr_cache_put(&mut self, scope: &str, text: &str, zh: &str) {
        let key = komi::tr_key(scope, text);
        if self.tr_cache.get(&key).map(|s| s.as_str()) != Some(zh) {
            self.tr_cache.insert(key, zh.to_string());
            komi::save_tr_cache(&self.tr_cache);
        }
    }

    /// 翻译仓库简介为中文并写入 komi.json 缓存（auto = 自动翻译触发：失败静默记入失败集；手动点击才弹红色提示）
    fn komi_translate(&mut self, ctx: &egui::Context, full_name: &str, text: &str, auto: bool) {
        if text.trim().is_empty() {
            if !auto {
                self.toast("该仓库没有可翻译的简介", ToastKind::Warn);
            }
            return;
        }
        if self.komi_file.translations.contains_key(full_name) || self.komi_tr_busy.contains(full_name) {
            return;
        }
        if text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
            self.komi_file.translations.insert(full_name.to_string(), text.to_string());
            komi::save(&self.komi_file);
            return;
        }
        // 文本级缓存命中：同一段简介（fork / 镜像 / 重复描述）直接复用译文，不调用接口
        if let Some(zh) = self.tr_cache_get("desc", text) {
            self.komi_tr_failed.remove(full_name);
            self.komi_file.translations.insert(full_name.to_string(), zh);
            komi::save(&self.komi_file);
            return;
        }
        if self.komi_tr_paused() {
            if !auto {
                let msg = self.komi_tr_paused_msg();
                self.toast(msg, ToastKind::Warn);
            }
            return;
        }
        if auto && self.komi_tr_failed.contains(full_name) {
            return;
        }
        if !auto {
            self.komi_tr_failed.remove(full_name);
        }
        self.komi_tr_busy.insert(full_name.to_string());
        self.komi_tr_active_auto = auto;
        self.komi_tr_last_at = Some(Instant::now());
        let (tx, rx) = channel();
        self.komi_tr_rx = Some(rx);
        let full = full_name.to_string();
        let body = text.to_string();
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = komi::translate(&ag, &body);
            let _ = tx.send((full, body, res));
            ui.request_repaint();
        });
    }

    /// 把仓库简介加入翻译队列（自动翻译 / 卡片「译」按钮）：去重，跳过空简介、已含中文与已缓存；
    /// auto = true 时若处于暂停期或已失败则不再入队（避免卡片一直显示「翻译中」或每帧重试）
    fn komi_queue_translate(&mut self, full_name: &str, text: &str, auto: bool) {
        let t = text.trim();
        if t.is_empty() {
            return;
        }
        if t.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
            return;
        }
        if self.komi_file.translations.contains_key(full_name)
            || self.komi_tr_busy.contains(full_name)
            || self.komi_tr_queued.contains(full_name)
        {
            return;
        }
        if auto && (self.komi_tr_paused() || self.komi_tr_failed.contains(full_name)) {
            return;
        }
        if !auto {
            self.komi_tr_failed.remove(full_name);
        }
        self.komi_tr_queued.insert(full_name.to_string());
        self.komi_tr_queue.push_back((full_name.to_string(), t.to_string(), auto));
    }

    /// 翻译仓库 README 为中文并写入 komi.json 缓存（分段翻译，前 2400 字）
    fn komi_translate_readme(&mut self, ctx: &egui::Context, full_name: &str, text: &str, auto: bool) {
        if text.trim().is_empty() {
            return;
        }
        if text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
            return;
        }
        if self.komi_file.readme_translations.contains_key(full_name) {
            return;
        }
        // 文本级缓存命中：相同 README 文本（fork / 镜像）直接复用译文
        if let Some(zh) = self.tr_cache_get("md", text) {
            self.komi_readme_tr_failed.remove(full_name);
            self.komi_file.readme_translations.insert(full_name.to_string(), zh);
            komi::save(&self.komi_file);
            return;
        }
        if self.komi_readme_tr_busy.contains(full_name) {
            return;
        }
        if auto && (self.komi_tr_paused() || self.komi_readme_tr_failed.contains(full_name)) {
            return;
        }
        if self.komi_tr_paused() {
            if !auto {
                let msg = self.komi_tr_paused_msg();
                self.toast(msg, ToastKind::Warn);
            }
            return;
        }
        if !auto {
            self.komi_readme_tr_failed.remove(full_name);
        }
        self.komi_readme_tr_busy.insert(full_name.to_string());
        self.komi_readme_tr_active_auto = auto;
        let tx = self.komi_res_tx.clone();
        let full = full_name.to_string();
        let body = text.to_string();
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = komi::translate_readme(&ag, &body);
            let _ = tx.send(KomiRes::ReadmeTr { full_name: full, source: body, res });
            ui.request_repaint();
        });
    }

    /// 翻译 Release 说明为中文并写入 komi.json 缓存（key = `full_name@tag`，分段翻译前 2400 字）
    fn komi_translate_release(&mut self, ctx: &egui::Context, key: &str, text: &str, auto: bool) {
        if text.trim().is_empty() {
            return;
        }
        if text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
            return;
        }
        if self.komi_file.release_translations.contains_key(key) {
            return;
        }
        // 文本级缓存命中：相同的 Release 说明（跨版本复用 / 多仓库共用）直接复用译文
        if let Some(zh) = self.tr_cache_get("md", text) {
            self.komi_rel_tr_failed.remove(key);
            self.komi_file.release_translations.insert(key.to_string(), zh);
            komi::save(&self.komi_file);
            return;
        }
        if self.komi_rel_tr_busy.contains(key) {
            return;
        }
        if auto && (self.komi_tr_paused() || self.komi_rel_tr_failed.contains(key)) {
            return;
        }
        if self.komi_tr_paused() {
            if !auto {
                let msg = self.komi_tr_paused_msg();
                self.toast(msg, ToastKind::Warn);
            }
            return;
        }
        if !auto {
            self.komi_rel_tr_failed.remove(key);
        }
        self.komi_rel_tr_busy.insert(key.to_string());
        self.komi_rel_tr_active_auto = auto;
        let tx = self.komi_res_tx.clone();
        let k = key.to_string();
        let body = text.to_string();
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = komi::translate_release(&ag, &body);
            let _ = tx.send(KomiRes::ReleaseTr { key: k, source: body, res });
            ui.request_repaint();
        });
    }

    /// 解析页：收藏 / 取消收藏当前输入里的链接
    fn yunx_toggle_fav(&mut self, input: &str, fallback_title: &str) {
        let Some(item) = yunx::make_fav(input, fallback_title) else {
            self.toast("当前输入里没有可收藏的链接", ToastKind::Warn);
            return;
        };
        if let Some(pos) = self.yunx_favs.iter().position(|f| f.url == item.url) {
            self.yunx_favs.remove(pos);
            yunx::save_favs(&self.yunx_favs);
            self.toast("已取消收藏", ToastKind::Info);
        } else {
            let title = item.title.clone();
            self.yunx_favs.insert(0, item);
            yunx::save_favs(&self.yunx_favs);
            self.toast(format!("已加入收藏：{}", title), ToastKind::Ok);
        }
    }

    fn yunx_is_fav(&self, input: &str) -> bool {
        let p = yunx::detect(input);
        !p.url.is_empty() && self.yunx_favs.iter().any(|f| f.url == p.url)
    }

    // ------------------------------------------------------------------ YunX（内嵌）
    fn yunx_start(&mut self, ctx: &egui::Context) {
        let text = self.yunx_input.trim().to_string();
        if text.is_empty() {
            self.toast("先粘贴分享链接或直链", ToastKind::Warn);
            return;
        }
        // 网站视频（B 站 / 抖音 / 快手 / 微博 / AcFun / 小红书 / Pixiv）
        if let Some(link) = video::detect_link(&text) {
            let pl = link.platform;
            self.yunx_last_url = link.url.clone();
            self.yunx_ctx = None;
            self.yunx_state = YunxUi::Parsing(format!("正在解析{}视频…", pl.label()));
            let cookie = pl
                .cookie_key()
                .map(|k| self.pan_login.get(k))
                .unwrap_or_default();
            let (tx, rx) = channel();
            self.video_rx = Some(rx);
            let ui = ctx.clone();
            std::thread::spawn(move || {
                let res = video::parse_with_cookie(&link, cookie.trim());
                let _ = tx.send(res);
                ui.request_repaint();
            });
            return;
        }
        let parsed = yunx::detect(&text);
        match parsed.platform {
            yunx::Platform::Unknown => {
                self.yunx_state = YunxUi::Error("无法识别分享链接".into());
            }
            yunx::Platform::Direct | yunx::Platform::GitHub => {
                self.yunx_filename = download::file_name_of(&parsed.url);
                self.yunx_state = YunxUi::Direct { url: parsed.url };
            }
            yunx::Platform::Magnet => {
                self.yunx_state = YunxUi::Error(
                    "磁力 / BT 链接需要 BT 引擎，暂未内嵌；请用 qBittorrent / 迅雷等工具打开该链接。".into(),
                );
            }
            other => {
                if drive::supports_share(other) {
                    self.yunx_state = YunxUi::Parsing(format!("正在请求{}分享令牌…", other.label()));
                    self.yunx_last_url = parsed.url.clone();
                    let (tx, rx) = channel();
                    self.drive_rx = Some(rx);
                    self.drive_busy = true;
                    let platform = other;
                    let text2 = text.clone();
                    let url = parsed.url.clone();
                    let ui = ctx.clone();
                    std::thread::spawn(move || {
                        let res = drive::share_parse(platform, &text2);
                        let _ = tx.send(DriveMsg::ShareParsed { platform, url, res });
                        ui.request_repaint();
                    });
                } else if matches!(other, yunx::Platform::Webdav) {
                    self.yunx_state = YunxUi::Error(
                        "WebDAV 没有公开分享链接；请在「账号」页填服务器地址、账号和密码后点「进入网盘」。".into(),
                    );
                } else {
                    self.yunx_state = YunxUi::Error(format!(
                        "{}：暂未内嵌解析（支持直链 / GitHub，以及夸克、UC、123、百度、115、迅雷、阿里、移动139、天翼、蓝奏、光鸭、城通分享）。",
                        other.label()
                    ));
                }
            }
        }
    }

    fn yunx_submit_download(&mut self, name: &str, url: &str) {
        let _ = self.yunx_submit_with_headers(name, url, Vec::new());
    }

    fn yunx_submit_with_headers(&mut self, name: &str, url: &str, headers: Vec<(String, String)>) -> bool {
        self.jobs_dup = None;
        let added = self.yunx_submit_with_headers_ex(name, url, headers, true, true);
        if !added && !url.trim().is_empty() && self.jobs_dup.is_none() {
            self.toast("该文件已在下载任务中，未重复添加", ToastKind::Warn);
        }
        added
    }

    /// 提交 YunX 下载；返回 true 表示实际新建了任务，false 表示地址为空或同文件任务已在队列中。
    /// dup_ui = true 时命中已有任务会记入 `jobs_dup` 弹选择窗；批量下载传 false 由调用方汇总提示。
    fn yunx_submit_with_headers_ex(&mut self, name: &str, url: &str, headers: Vec<(String, String)>, auto_open: bool, dup_ui: bool) -> bool {
        if url.trim().is_empty() {
            self.toast("没有可下载的地址", ToastKind::Warn);
            return false;
        }
        let prog = DlProgress::new();
        let mirrors = self.settings.active_mirrors();
        let fname = if name.trim().is_empty() { download::file_name_of(url) } else { name.trim().to_string() };
        let res = self.jobs.submit_unique(
            format!("YunX 下载 {}", fname),
            format!("分片并发 + 断点续传 · {} 线程 · {} 个镜像", self.settings.threads, mirrors.len()),
            Payload::YunxDownload {
                name: fname,
                url: url.to_string(),
                threads: self.settings.threads,
                mirrors,
                auto_mirror: self.settings.auto_mirror,
                headers,
                auto_open,
                opts: self.settings.download_opts(),
            },
            Some(prog),
        );
        match res {
            Ok(_) => {
                self.jobs_open = true;
                true
            }
            Err(existing) => {
                if dup_ui {
                    self.jobs_dup = Some(existing);
                }
                false
            }
        }
    }

    fn yunx_submit_spec(&mut self, name: &str, spec: &drive::DlSpec) -> bool {
        self.jobs_dup = None;
        let added = self.yunx_submit_with_headers_ex(name, &spec.url, spec.headers.clone(), true, true);
        if !added && !spec.url.trim().is_empty() && self.jobs_dup.is_none() {
            self.toast(format!("该文件已在下载任务中，未重复添加：{}", name.trim()), ToastKind::Warn);
        }
        added
    }

    fn yunx_submit_spec_quiet(&mut self, name: &str, spec: &drive::DlSpec) -> bool {
        self.yunx_submit_with_headers_ex(name, &spec.url, spec.headers.clone(), false, false)
    }

    /// 提交一个视频平台解析出的媒体（普通直链走多线程分片，HLS 走分片合并）
    fn video_submit_media(&mut self, m: &video::VideoMedia) {
        if m.url.trim().is_empty() {
            self.toast("没有可下载的地址", ToastKind::Warn);
            return;
        }
        if m.is_hls {
            let prog = DlProgress::new();
            let fname = if m.file_name.trim().is_empty() {
                "video.ts".to_string()
            } else {
                m.file_name.clone()
            };
            let res = self.jobs.submit_unique(
                format!("YunX 视频 {}", fname),
                format!("HLS 分片合并 · {}", m.quality),
                Payload::HlsDownload {
                    name: fname,
                    url: m.url.clone(),
                    headers: m.headers.clone(),
                    opts: self.settings.download_opts(),
                },
                Some(prog),
            );
            match res {
                Ok(_) => self.jobs_open = true,
                Err(existing) => self.jobs_dup = Some(existing),
            }
            return;
        }
        if !m.audio_url.trim().is_empty() {
            let prog = DlProgress::new();
            let fname = if m.file_name.trim().is_empty() {
                "video.mp4".to_string()
            } else {
                m.file_name.clone()
            };
            let res = self.jobs.submit_unique(
                format!("YunX 视频 {}", fname),
                format!("DASH 分轨合流 · {}", m.quality),
                Payload::DashDownload {
                    name: fname,
                    video_url: m.url.clone(),
                    audio_url: m.audio_url.clone(),
                    headers: m.headers.clone(),
                    opts: self.settings.download_opts(),
                },
                Some(prog),
            );
            match res {
                Ok(_) => self.jobs_open = true,
                Err(existing) => self.jobs_dup = Some(existing),
            }
            return;
        }
        let title = format!("YunX 视频 {}", m.file_name);
        let prog = DlProgress::new();
        let mirrors = self.settings.active_mirrors();
        let res = self.jobs.submit_unique(
            title,
            format!("视频解析下载 · {}", m.quality),
            Payload::YunxDownload {
                name: m.file_name.clone(),
                url: m.url.clone(),
                threads: self.settings.threads,
                mirrors,
                auto_mirror: self.settings.auto_mirror,
                headers: m.headers.clone(),
                auto_open: true,
                opts: self.settings.download_opts(),
            },
            Some(prog),
        );
        match res {
            Ok(_) => self.jobs_open = true,
            Err(existing) => self.jobs_dup = Some(existing),
        }
    }

    fn yunx_leave_drive(&mut self) {
        self.yunx_state = YunxUi::Idle;
        self.drive_busy = false;
        self.drive_edit = None;
        self.drive_confirm_del.clear();
        self.drive_creating = false;
        self.drive_multi = false;
        self.drive_search.clear();
        self.drive_move_entries.clear();
        self.drive_share_open = false;
        self.drive_share_busy = false;
    }

    /// 打开已登录平台的个人网盘（根目录）
    fn yunx_drive_open(&mut self, ctx: &egui::Context, p: yunx::Platform) {
        self.yunx_tab = 1;
        self.drive_gen += 1;
        self.drive_busy = true;
        self.drive_creating = false;
        self.drive_new_name.clear();
        self.drive_edit = None;
        self.drive_confirm_del.clear();
        self.drive_multi = false;
        self.drive_search.clear();
        self.yunx_state = YunxUi::Drive(DriveUi {
            platform: p,
            trail: Vec::new(),
            files: Vec::new(),
            selected: Default::default(),
            error: String::new(),
        });
        let gen = self.drive_gen;
        let (tx, rx) = channel();
        self.drive_rx = Some(rx);
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let res = drive::drive_list(p, "");
            let _ = tx.send(DriveMsg::Listed { gen, trail: Vec::new(), res, ctx: None });
            ui.request_repaint();
        });
    }

    /// 当前网盘 / 分享页进入某目录（trail 为目标路径栈，空 = 根目录）
    fn yunx_enter_dir(&mut self, ctx: &egui::Context, trail: Vec<(String, String)>) {
        self.drive_multi = false;
        let dir = trail.last().map(|t| t.0.clone()).unwrap_or_default();
        let gen = self.drive_gen;
        let (tx, rx) = channel();
        self.drive_rx = Some(rx);
        self.drive_busy = true;
        let ui = ctx.clone();
        match self.yunx_state.clone() {
            YunxUi::Share(s) => {
                let mut ns = s.clone();
                ns.trail = trail.clone();
                ns.selected.clear();
                ns.error.clear();
                let c0 = s.ctx.clone();
                self.yunx_state = YunxUi::Share(ns);
                std::thread::spawn(move || {
                    let mut c = c0;
                    let res = drive::share_list(&mut c, &dir);
                    let _ = tx.send(DriveMsg::Listed { gen, trail, res, ctx: Some(c) });
                    ui.request_repaint();
                });
            }
            YunxUi::Drive(d) => {
                let p = d.platform;
                let files = d.files.clone();
                // 进入其它目录时清空搜索；同一目录刷新（F5 / 上传后）保留搜索词
                if d.trail != trail {
                    self.drive_search.clear();
                }
                self.yunx_state = YunxUi::Drive(DriveUi {
                    platform: p,
                    trail: trail.clone(),
                    files,
                    selected: Default::default(),
                    error: String::new(),
                });
                std::thread::spawn(move || {
                    let res = drive::drive_list(p, &dir);
                    let _ = tx.send(DriveMsg::Listed { gen, trail, res, ctx: None });
                    ui.request_repaint();
                });
            }
            _ => {
                self.drive_busy = false;
            }
        }
    }

    fn yunx_refresh(&mut self, ctx: &egui::Context) {
        let trail = match &self.yunx_state {
            YunxUi::Share(s) => s.trail.clone(),
            YunxUi::Drive(d) => d.trail.clone(),
            _ => return,
        };
        self.yunx_enter_dir(ctx, trail);
    }

    // ---------------------------------------------------------------- 网盘上传
    /// 当前网盘目录的显示名（如「根目录」或「/软件/工具」），用于上传任务副标题 / 日志
    fn drive_dir_label(trail: &[(String, String)]) -> String {
        if trail.is_empty() {
            "根目录".to_string()
        } else {
            format!("/{}", trail.iter().map(|t| t.1.as_str()).collect::<Vec<_>>().join("/"))
        }
    }

    /// 若当前正停留在指定平台、指定目录的网盘页，则刷新列表（上传完成 / 延迟补刷时调用）
    fn yunx_refresh_dir_if(&mut self, ctx: &egui::Context, p: yunx::Platform, dir: &str) {
        if let YunxUi::Drive(d) = &self.yunx_state {
            let cur = d.trail.last().map(|t| t.0.as_str()).unwrap_or("");
            if d.platform == p && cur == dir {
                self.yunx_refresh(ctx);
            }
        }
    }

    /// 提交本地文件上传到当前网盘目录：每个文件作为一个上传任务进入任务队列（进度 / 速度 / 取消都在任务队列面板）
    fn drive_upload_submit(&mut self, ctx: &egui::Context, files: Vec<std::path::PathBuf>) {
        let YunxUi::Drive(d) = self.yunx_state.clone() else {
            self.toast("请先进入个人网盘再上传文件", ToastKind::Warn);
            return;
        };
        let p = d.platform;
        if !drive::supports_upload(p) {
            self.toast(format!("{}暂不支持上传", p.label()), ToastKind::Warn);
            return;
        }
        let mut valid: Vec<std::path::PathBuf> = Vec::new();
        let mut skipped_dir = 0usize;
        let mut skipped_missing = 0usize;
        for f in files {
            match std::fs::metadata(&f) {
                Ok(m) if m.is_file() => valid.push(f),
                Ok(_) => skipped_dir += 1,
                Err(_) => skipped_missing += 1,
            }
        }
        if skipped_dir > 0 {
            self.toast(
                if valid.is_empty() {
                    format!("暂不支持上传文件夹（已忽略 {} 个），请选择文件或压缩后再上传", skipped_dir)
                } else {
                    format!("已忽略 {} 个文件夹（暂不支持上传文件夹）", skipped_dir)
                },
                ToastKind::Warn,
            );
        }
        if skipped_missing > 0 {
            self.toast(format!("有 {} 个文件不存在或无法读取，已跳过", skipped_missing), ToastKind::Err);
        }
        if valid.is_empty() {
            return;
        }
        let dir = d.trail.last().map(|t| t.0.clone()).unwrap_or_default();
        let dir_label = Self::drive_dir_label(&d.trail);
        let n = valid.len();
        for f in valid {
            let name = f
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "未命名文件".into());
            let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
            let prog = DlProgress::new();
            self.jobs.submit(
                format!("上传 {}", name),
                format!("{} · {} · {}", p.label(), dir_label, util::fmt_bytes(size)),
                Payload::DriveUpload {
                    platform: p,
                    dir: dir.clone(),
                    dir_label: dir_label.clone(),
                    path: f.display().to_string(),
                    name,
                    size,
                },
                Some(prog),
            );
        }
        self.jobs_open = true;
        self.toast(format!("已加入上传队列：{} 个文件", n), ToastKind::Info);
        ctx.request_repaint();
    }

    /// 上传完成后的延迟补刷（网盘列表有短暂缓存，刚上传的文件可能晚一两秒才出现）
    fn drive_upload_refresh_tick(&mut self, ctx: &egui::Context) {
        if let Some((due, p, dir)) = self.drive_upload_refresh_at.clone() {
            if Instant::now() >= due {
                self.drive_upload_refresh_at = None;
                self.yunx_refresh_dir_if(ctx, p, &dir);
            } else {
                ctx.request_repaint_after(Duration::from_millis(300));
            }
        }
    }

    fn yunx_share_download(&mut self, ctx: &egui::Context, entries: Vec<drive::Entry>) {
        let YunxUi::Share(s) = self.yunx_state.clone() else { return };
        if entries.is_empty() {
            self.toast("请先勾选要下载的文件", ToastKind::Warn);
            return;
        }
        let (tx, rx) = channel();
        self.drive_rx = Some(rx);
        self.drive_busy = true;
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let mut items = Vec::new();
            for e in entries {
                let r = drive::share_download(&s.ctx, &e);
                items.push((e.name.clone(), r));
            }
            let _ = tx.send(DriveMsg::Dl { items, open_dir: None });
            ui.request_repaint();
        });
    }

    /// 网盘文件预览缓存路径：按平台 + 条目 id 哈希 + 更新时间 + 文件名区分，避免不同目录同名文件互相覆盖
    fn drive_preview_cache_path(p: yunx::Platform, e: &drive::Entry) -> std::path::PathBuf {
        let safe = drive::sanitize_component(&e.name);
        let mut h: u64 = 1469598103934665603;
        for b in e.id.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(1099511628211);
        }
        util::appdata_dir()
            .join("preview")
            .join(format!("{}_{:x}_{}_{}", p.label(), h, e.mtime, safe))
    }

    /// 点击行内「预览」：已缓存直接打开，否则后台下载到预览缓存后交给系统默认程序播放 / 查看
    fn yunx_drive_preview(&mut self, ctx: &egui::Context, e: drive::Entry) {
        let YunxUi::Drive(d) = self.yunx_state.clone() else { return };
        let p = d.platform;
        let kind = drive::preview_kind(&e.name).unwrap_or("文件");
        let cache = Self::drive_preview_cache_path(p, &e);
        let cached_ok = std::fs::metadata(&cache)
            .map(|m| e.size == 0 || m.len() == e.size)
            .unwrap_or(false);
        if cached_ok {
            match open::that(&cache) {
                Ok(_) => self.toast(format!("已打开预览：{}（系统默认程序）", e.name), ToastKind::Ok),
                Err(x) => self.toast(format!("打开预览失败：{}（{}）", e.name, x), ToastKind::Err),
            }
            return;
        }
        if self.drive_preview_rx.is_some() {
            self.toast("有文件正在加载预览，请稍候", ToastKind::Info);
            return;
        }
        let (tx, rx) = channel();
        self.drive_preview_rx = Some(rx);
        self.drive_previewing = Some(e.id.clone());
        self.toast(format!("正在加载{}预览：{}…", kind, e.name), ToastKind::Info);
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let res = drive::drive_preview_fetch(p, &e, &cache).map(|_| cache.clone());
            let _ = tx.send(PreviewMsg { id: e.id.clone(), name: e.name.clone(), res });
            ui.request_repaint();
        });
    }

    fn drive_preview_poll(&mut self) {
        let mut msgs: Vec<PreviewMsg> = Vec::new();
        let mut disc = false;
        if let Some(rx) = &self.drive_preview_rx {
            loop {
                match rx.try_recv() {
                    Ok(m) => msgs.push(m),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        disc = true;
                        break;
                    }
                }
            }
        }
        if msgs.is_empty() && !disc {
            return;
        }
        self.drive_preview_rx = None;
        self.drive_previewing = None;
        for m in msgs {
            match m.res {
                Ok(path) => match open::that(&path) {
                    Ok(_) => self.toast(format!("已打开预览：{}（系统默认程序）", m.name), ToastKind::Ok),
                    Err(x) => self.toast(format!("打开预览失败：{}（{}）", m.name, x), ToastKind::Err),
                },
                Err(x) => self.toast(format!("预览失败：{}", x), ToastKind::Err),
            }
        }
    }

    fn yunx_drive_download(&mut self, ctx: &egui::Context, entries: Vec<drive::Entry>) {
        let YunxUi::Drive(d) = self.yunx_state.clone() else { return };
        if entries.is_empty() {
            self.toast("请先勾选要下载的文件或文件夹", ToastKind::Warn);
            return;
        }
        let p = d.platform;
        let (tx, rx) = channel();
        self.drive_rx = Some(rx);
        self.drive_busy = true;
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let mut items: Vec<(String, Result<drive::DlSpec, String>)> = Vec::new();
            // 只要选中了文件夹，就按「文件夹批量下载」处理：逐个枚举子目录并保留相对目录结构，
            // 下载任务不各自弹资源管理器，由界面在提交完后统一打开一次顶层文件夹
            let mut open_dir: Option<std::path::PathBuf> = None;
            for e in entries {
                if e.is_dir {
                    let root = drive::sanitize_component(&e.name);
                    if open_dir.is_none() {
                        let dir_path = yunx::yunx_dir().join(&root);
                        let _ = std::fs::create_dir_all(&dir_path);
                        open_dir = Some(dir_path);
                    }
                    let (files, errs) = drive::drive_walk_files(p, &e.id, &root);
                    for (rel, fe) in files {
                        let r = drive::drive_download(p, &fe);
                        items.push((rel, r));
                    }
                    for x in errs {
                        items.push((e.name.clone(), Err(x)));
                    }
                } else {
                    let r = drive::drive_download(p, &e);
                    items.push((e.name.clone(), r));
                }
            }
            let _ = tx.send(DriveMsg::Dl { items, open_dir });
            ui.request_repaint();
        });
    }

    fn yunx_share_save(&mut self, ctx: &egui::Context, entries: Vec<drive::Entry>) {
        let YunxUi::Share(s) = self.yunx_state.clone() else { return };
        if entries.is_empty() {
            self.toast("请先勾选要转存的条目", ToastKind::Warn);
            return;
        }
        if !drive::is_logged(s.platform) {
            self.toast(
                format!("{} 还没有登录，请先到「账号」页网页登录后再转存", s.platform.label()),
                ToastKind::Warn,
            );
            return;
        }
        let n = entries.len();
        let (tx, rx) = channel();
        self.drive_rx = Some(rx);
        self.drive_busy = true;
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let res = drive::share_save(&s.ctx, &entries, "");
            let _ = tx.send(DriveMsg::Done { title: format!("转存 {} 项到网盘", n), res });
            ui.request_repaint();
        });
    }

    fn yunx_drive_mkdir(&mut self, ctx: &egui::Context) {
        let YunxUi::Drive(d) = self.yunx_state.clone() else { return };
        let name = self.drive_new_name.trim().to_string();
        if name.is_empty() {
            self.toast("请输入文件夹名称", ToastKind::Warn);
            return;
        }
        let parent = d.trail.last().map(|t| t.0.clone()).unwrap_or_default();
        self.drive_creating = false;
        self.drive_new_name.clear();
        let p = d.platform;
        let (tx, rx) = channel();
        self.drive_rx = Some(rx);
        self.drive_busy = true;
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let res = drive::drive_mkdir(p, &parent, &name);
            let _ = tx.send(DriveMsg::Done { title: format!("新建文件夹「{}」", name), res });
            ui.request_repaint();
        });
    }

    fn yunx_drive_rename(&mut self, ctx: &egui::Context) {
        let YunxUi::Drive(d) = self.yunx_state.clone() else { return };
        let Some((id, new_name)) = self.drive_edit.clone() else { return };
        let Some(e) = d.files.iter().find(|f| f.id == id).cloned() else {
            self.drive_edit = None;
            return;
        };
        let new_name = new_name.trim().to_string();
        if new_name.is_empty() || new_name == e.name {
            self.drive_edit = None;
            return;
        }
        let p = d.platform;
        self.drive_edit = None;
        let (tx, rx) = channel();
        self.drive_rx = Some(rx);
        self.drive_busy = true;
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let res = drive::drive_rename(p, &e, &new_name);
            let _ = tx.send(DriveMsg::Done { title: format!("重命名为「{}」", new_name), res });
            ui.request_repaint();
        });
    }

    fn yunx_drive_delete(&mut self, ctx: &egui::Context) {
        let YunxUi::Drive(d) = self.yunx_state.clone() else { return };
        let items = std::mem::take(&mut self.drive_confirm_del);
        if items.is_empty() {
            return;
        }
        let n = items.len();
        let p = d.platform;
        let (tx, rx) = channel();
        self.drive_rx = Some(rx);
        self.drive_busy = true;
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let mut err: Option<String> = None;
            for e in &items {
                if let Err(x) = drive::drive_delete(p, e) {
                    err = Some(format!("删除「{}」失败：{}", e.name, x));
                    break;
                }
            }
            let res = match err {
                Some(x) => Err(x),
                None => Ok(()),
            };
            let _ = tx.send(DriveMsg::Done { title: format!("删除 {} 项", n), res });
            ui.request_repaint();
        });
    }

    /// 打开「移动到」弹窗，并从根目录开始浏览目标文件夹
    fn drive_move_open(&mut self, ctx: &egui::Context, entries: Vec<drive::Entry>) {
        if entries.is_empty() {
            self.toast("请先选择要移动的文件", ToastKind::Warn);
            return;
        }
        self.drive_move_entries = entries;
        self.drive_move_trail.clear();
        self.drive_move_dirs.clear();
        self.drive_move_err.clear();
        self.drive_move_load(ctx, Vec::new());
    }

    fn drive_move_load(&mut self, ctx: &egui::Context, trail: Vec<(String, String)>) {
        let YunxUi::Drive(d) = self.yunx_state.clone() else { return };
        self.drive_move_trail = trail.clone();
        self.drive_move_dirs.clear();
        self.drive_move_err.clear();
        self.drive_move_busy = true;
        self.drive_move_gen += 1;
        let gen = self.drive_move_gen;
        let dir = trail.last().map(|t| t.0.clone()).unwrap_or_default();
        let p = d.platform;
        let (tx, rx) = channel();
        self.drive_aux_rx = Some(rx);
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let res = drive::drive_list(p, &dir);
            let _ = tx.send(DriveMsg::MoveListed { gen, res });
            ui.request_repaint();
        });
    }

    fn yunx_drive_move(&mut self, ctx: &egui::Context, dest: String) {
        let YunxUi::Drive(d) = self.yunx_state.clone() else { return };
        let entries = std::mem::take(&mut self.drive_move_entries);
        if entries.is_empty() {
            return;
        }
        let n = entries.len();
        let p = d.platform;
        self.drive_move_trail.clear();
        self.drive_move_dirs.clear();
        self.drive_move_busy = false;
        self.drive_move_err.clear();
        let (tx, rx) = channel();
        self.drive_rx = Some(rx);
        self.drive_busy = true;
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let res = drive::drive_move(p, &entries, &dest);
            let _ = tx.send(DriveMsg::Done { title: format!("移动 {} 项", n), res });
            ui.request_repaint();
        });
    }

    fn yunx_drive_share(&mut self, ctx: &egui::Context, e: drive::Entry) {
        let YunxUi::Drive(d) = self.yunx_state.clone() else { return };
        self.drive_share_open = true;
        self.drive_share_busy = true;
        self.drive_share_entry = Some(e.clone());
        self.drive_share_url.clear();
        self.drive_share_pwd.clear();
        self.drive_share_err.clear();
        self.drive_share_period = 7;
        let p = d.platform;
        let (tx, rx) = channel();
        self.drive_aux_rx = Some(rx);
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let res = drive::drive_share(p, &[e], 7);
            let _ = tx.send(DriveMsg::ShareDone { title: String::new(), res });
            ui.request_repaint();
        });
    }

    fn drive_move_modal(&mut self, ctx: &egui::Context, pal: &Palette) {
        if self.drive_move_entries.is_empty() {
            return;
        }
        let mut close = false;
        let mut goto: Option<Vec<(String, String)>> = None;
        let mut confirm = false;
        let mut retry = false;
        let trail = self.drive_move_trail.clone();
        let dirs = self.drive_move_dirs.clone();
        let busy = self.drive_move_busy;
        let err = self.drive_move_err.clone();
        let entries = self.drive_move_entries.clone();
        let moving_dirs: std::collections::HashSet<String> =
            entries.iter().filter(|e| e.is_dir).map(|e| e.id.clone()).collect();
        let dest_inside = trail.iter().any(|(id, _)| moving_dirs.contains(id));
        let dest = trail.last().map(|t| t.0.clone()).unwrap_or_default();
        let dest_label = trail
            .last()
            .map(|t| shorten(&t.1, 24))
            .unwrap_or_else(|| "根目录".into());
        let win = egui::Window::new("移动到")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .min_width(460.0)
            .max_width(460.0)
            .frame(
                egui::Frame::new()
                    .fill(pal.panel)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(16)),
            );
        win.show(ctx, |ui| {
            let names: Vec<String> = entries.iter().take(3).map(|e| format!("「{}」", shorten(&e.name, 16))).collect();
            let extra = if entries.len() > 3 { format!(" 等 {} 项", entries.len()) } else { String::new() };
            ui.label(reg(format!("将 {}{} 移动到：", names.join("、"), extra), 12.0, pal.text2));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let root_style = if trail.is_empty() {
                    bold("根目录", 12.0, pal.accent)
                } else {
                    reg("根目录", 12.0, pal.text2)
                };
                let rr = ui
                    .add(egui::Label::new(root_style).sense(Sense::click()))
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if rr.clicked() {
                    goto = Some(Vec::new());
                }
                for (i, (_, name)) in trail.iter().enumerate() {
                    ui.label(reg("/", 12.0, pal.muted));
                    let is_last = i + 1 == trail.len();
                    let txt = if is_last {
                        bold(shorten(name, 18), 12.0, pal.accent)
                    } else {
                        reg(shorten(name, 18), 12.0, pal.text2)
                    };
                    let r = ui
                        .add(egui::Label::new(txt).sense(Sense::click()))
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if r.clicked() {
                        goto = Some(trail[..=i].to_vec());
                    }
                }
            });
            ui.add_space(6.0);
            egui::Frame::new()
                .fill(pal.bg)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ScrollArea::vertical()
                        .id_salt("drive_move_scroll")
                        .max_height(230.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            if busy {
                                ui.add_space(18.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(reg("正在读取文件夹…", 12.5, pal.muted));
                                });
                                ui.add_space(18.0);
                            } else if !err.is_empty() {
                                ui.add_space(10.0);
                                ui.label(reg(err.clone(), 12.0, pal.danger));
                                ui.add_space(4.0);
                                if button(ui, &pal, "重试", Btn::Soft).clicked() {
                                    retry = true;
                                }
                                ui.add_space(10.0);
                            } else if dirs.is_empty() {
                                ui.add_space(18.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(reg("当前目录没有子文件夹，可直接移动到此处", 12.0, pal.muted));
                                });
                                ui.add_space(18.0);
                            } else {
                                for f in &dirs {
                                    let r = ui
                                        .add(
                                            egui::Label::new(reg(format!("▸  {}", shorten(&f.name, 36)), 12.5, pal.text))
                                                .sense(Sense::click()),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    if r.clicked() {
                                        let mut t = trail.clone();
                                        t.push((f.id.clone(), f.name.clone()));
                                        goto = Some(t);
                                    }
                                }
                            }
                        });
                });
            ui.add_space(6.0);
            if dest_inside {
                ui.label(reg("不能移动到所选文件夹自身或其子目录", 11.5, pal.warn));
            }
            ui.horizontal(|ui| {
                ui.label(reg(format!("目标：{}", dest_label), 11.5, pal.muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, &pal, "取消", Btn::Ghost).clicked() {
                        close = true;
                    }
                    let can_go = !busy && err.is_empty() && !dest_inside;
                    if button(ui, &pal, &format!("移动到此处（{} 项）", entries.len()), Btn::Primary).clicked()
                        && can_go
                    {
                        confirm = true;
                    }
                });
            });
        });
        if let Some(t) = goto {
            self.drive_move_load(ctx, t);
            return;
        }
        if retry {
            self.drive_move_load(ctx, trail);
            return;
        }
        if close {
            self.drive_move_entries.clear();
            self.drive_move_trail.clear();
            self.drive_move_dirs.clear();
            self.drive_move_err.clear();
            self.drive_move_busy = false;
            return;
        }
        if confirm {
            self.yunx_drive_move(ctx, dest);
        }
    }

    fn drive_share_modal(&mut self, ctx: &egui::Context, pal: &Palette) {
        if !self.drive_share_open {
            return;
        }
        let mut close = false;
        let mut copy_link = false;
        let mut copy_text = false;
        let mut retry = false;
        let title = self
            .drive_share_entry
            .as_ref()
            .map(|e| shorten(&e.name, 24))
            .unwrap_or_default();
        let busy = self.drive_share_busy;
        let err = self.drive_share_err.clone();
        let url = self.drive_share_url.clone();
        let pwd = self.drive_share_pwd.clone();
        let period = self.drive_share_period;
        let win = egui::Window::new("分享")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .min_width(440.0)
            .max_width(440.0)
            .frame(
                egui::Frame::new()
                    .fill(pal.panel)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(16)),
            );
        win.show(ctx, |ui| {
            ui.label(bold(format!("分享「{}」", title), 13.0, pal.text));
            ui.add_space(6.0);
            if busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(reg("正在创建分享链接，请稍候…", 12.0, pal.text2));
                });
            } else if !err.is_empty() {
                ui.label(reg(err.clone(), 12.0, pal.danger));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if button(ui, &pal, "重试", Btn::Soft).clicked() {
                        retry = true;
                    }
                    if button(ui, &pal, "关闭", Btn::Ghost).clicked() {
                        close = true;
                    }
                });
            } else {
                ui.label(reg("分享链接：", 11.5, pal.muted));
                let mut link_buf = url.clone();
                ui.add(
                    egui::TextEdit::singleline(&mut link_buf)
                        .desired_width(f32::INFINITY)
                        .interactive(false),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if pwd.is_empty() {
                        ui.label(reg("无需提取码", 12.0, pal.ok));
                    } else {
                        ui.label(reg(format!("提取码：{}", pwd), 12.0, pal.text));
                    }
                    ui.label(reg(
                        if period == 0 { "· 永久有效".to_string() } else { format!("· 有效期 {} 天", period) },
                        11.5,
                        pal.muted,
                    ));
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if button(ui, &pal, "关闭", Btn::Ghost).clicked() {
                        close = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, &pal, "复制链接", Btn::Soft).clicked() {
                            copy_link = true;
                        }
                        if button(ui, &pal, "复制分享文案", Btn::Primary).clicked() {
                            copy_text = true;
                        }
                    });
                });
            }
        });
        if close {
            self.drive_share_open = false;
            self.drive_share_busy = false;
            self.drive_share_err.clear();
            return;
        }
        if retry {
            if let Some(e) = self.drive_share_entry.clone() {
                self.yunx_drive_share(ctx, e);
            }
            return;
        }
        if copy_link {
            ctx.copy_text(url);
            self.toast("已复制分享链接", ToastKind::Ok);
        }
        if copy_text {
            let body = if pwd.is_empty() {
                format!("链接：{}", self.drive_share_url)
            } else {
                format!("链接：{} 提取码：{}", self.drive_share_url, self.drive_share_pwd)
            };
            ctx.copy_text(body);
            self.toast("已复制分享文案", ToastKind::Ok);
        }
    }

    fn submit_install(&mut self, e: &Entry) -> bool {
        if !e.winget.is_empty() {
            self.submit_winget(format!("安装 {}", e.name), winget_args("install", &e.winget, false));
            true
        } else if !e.install_cmd.is_empty() {
            let line = e.install_cmd.clone();
            self.jobs.submit(format!("安装 {}", e.name), line.clone(), Payload::Cmd { line }, None);
            self.jobs_open = true;
            true
        } else if !e.github.is_empty() && !e.gh_asset.is_empty() {
            self.submit_gh(e);
            true
        } else if !e.download.is_empty() {
            let url = e.download.clone();
            util::open_url(&url);
            self.toast(format!("已在浏览器打开 {} 的下载页", e.name), ToastKind::Info);
            true
        } else {
            false
        }
    }

    fn entries_filtered(&self) -> Vec<Entry> {
        let q = self.search.trim().to_lowercase();
        let mut out: Vec<Entry> = Vec::new();
        for e in &self.entries {
            let snap = self.snap_of(e);
            if self.view == View::Local {
                match self.local_tab {
                    LocalTab::All => {
                        if let Some(c) = &self.cat {
                            if &e.category != c {
                                continue;
                            }
                        }
                    }
                    LocalTab::Update => {
                        if !snap.updatable() {
                            continue;
                        }
                    }
                    LocalTab::Installed => {
                        if !snap.installed {
                            continue;
                        }
                    }
                    LocalTab::Missing => {
                        if snap.installed || !e.optional {
                            continue;
                        }
                    }
                    LocalTab::Env => {}
                }
            }
            if !q.is_empty() {
                let hay = format!("{} {} {} {}", e.name, e.winget, e.desc, e.category).to_lowercase();
                if !hay.contains(&q) {
                    continue;
                }
            }
            out.push(e.clone());
        }
        out
    }

    // ------------------------------------------------------------------ 面板
/// 顶部通栏：四大工作区页签（本机软件 / Komi Store / SKILLS 仓库 / YunX 下载），各自带应用图标
    fn workspace_tabs(&mut self, ctx: &egui::Context) {
        let pal = self.pal.clone();
        let mut pick: Option<View> = None;
        let ic_local = self.tab_icon_local.clone();
        let ic_komi = self.tab_icon_komi.clone();
        let ic_skills = self.tab_icon_skills.clone();
        let ic_yunx = self.tab_icon_yunx.clone();
        egui::TopBottomPanel::top("workspace_tabs")
            .frame(
                egui::Frame::new()
                    .fill(pal.sidebar)
                    .inner_margin(Margin {
                        left: 16,
                        right: 16,
                        top: 6,
                        bottom: 0,
                    })
                    .stroke(Stroke::new(1.0, pal.border)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if workspace_tab(ui, &pal, ic_local.as_ref(), "本机软件", self.view == View::Local) {
                        pick = Some(View::Local);
                    }
                    if workspace_tab(ui, &pal, ic_komi.as_ref(), "Komi Store", self.view == View::Komi) {
                        pick = Some(View::Komi);
                    }
                    if workspace_tab(ui, &pal, ic_skills.as_ref(), "SKILLS", self.view == View::Skills) {
                        pick = Some(View::Skills);
                    }
                    if workspace_tab(ui, &pal, ic_yunx.as_ref(), "YunX 下载", self.view == View::Yunx) {
                        pick = Some(View::Yunx);
                    }
                });
            });
        if let Some(v) = pick {
            self.switch_workspace(v);
        }
    }

    /// 切换顶栏工作区：Komi Store 与 SKILLS 共用同一套 Komi 页面（模板），
    /// 进出 SKILLS 页签时重置列表 / 详情回到「发现」页，避免把另一类仓库的列表或详情带过来
    fn switch_workspace(&mut self, v: View) {
        let old = self.view;
        self.view = v;
        if old != v && (old == View::Skills || v == View::Skills) {
            self.komi_detail = None;
            self.komi_feed = KomiFeed::Idle;
            self.komi_feed_refreshing = false;
            self.komi_tab = 0;
            self.komi_query.clear();
            self.komi_page = 0;
            self.komi_has_more = false;
            self.komi_more_loading = false;
            self.komi_auto_more_y = None;
            self.komi_list_scroll_top = true;
            self.komi_scroll_restore = None;
            self.komi_key = self.komi_query_parts(0, String::new()).2;
        }
    }

    /// 确保给定仓库（owner）的 GitHub 图标已请求：内存 → 本地缓存 → 后台下载
    fn ensure_owner_icons<I: Iterator<Item = String>>(&mut self, ctx: &egui::Context, names: I) {
        let dir = util::appdata_dir().join("icons");
        for full in names {
            let owner = full.split('/').next().unwrap_or("").trim().to_ascii_lowercase();
            if owner.is_empty()
                || self.komi_icons.contains_key(&owner)
                || self.komi_icons_pending.contains(&owner)
                || self.komi_icons_failed.contains(&owner)
            {
                continue;
            }
            let path = dir.join(format!("{}.png", owner));
            if let Ok(bytes) = std::fs::read(&path) {
                if let Some(tex) = png_texture(ctx, &format!("komi-icon-{}", owner), &bytes, 64) {
                    self.komi_icons.insert(owner, tex);
                    continue;
                }
            }
            self.komi_icons_pending.insert(owner.clone());
            let tx = self.komi_icon_tx.clone();
            let save_path = path.clone();
            let repaint_ctx = ctx.clone();
            std::thread::spawn(move || {
                let res = fetch_owner_avatar(&owner);
                if let Ok(bytes) = &res {
                    if let Some(parent) = save_path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(&save_path, bytes);
                }
                let _ = tx.send((owner, res));
                repaint_ctx.request_repaint();
            });
        }
    }

    /// 左侧栏：当前工作区自己的子页签（本机软件 = 概览 + 分类；Komi = 浏览/我的；YunX = 解析下载/账号）
    fn sidebar(&mut self, ctx: &egui::Context) {
        let pal = self.pal.clone();
        let mut new_tab: Option<LocalTab> = None;
        let mut new_cat: Option<Option<String>> = None;
        let mut new_komi_tab: Option<usize> = None;
        let mut new_komi_platform: Option<komi::FeedPlatform> = None;
        let mut new_komi_category: Option<komi::FeedCategory> = None;
        let mut new_skill_category: Option<komi::SkillCategory> = None;
        let mut new_yunx_tab: Option<usize> = None;

        egui::SidePanel::left("sidebar")
            .exact_width(204.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(pal.sidebar)
                    .inner_margin(Margin::symmetric(10, 10))
                    .stroke(Stroke::new(1.0, pal.border)),
            )
            .show(ctx, |ui| {
                match self.view {
                    View::Local => {
                        let mut counts = [0usize; 4]; // total, installed, updatable, missing
                        for e in &self.entries {
                            counts[0] += 1;
                            let s = self.snap_of(e);
                            if s.installed {
                                counts[1] += 1;
                            }
                            if s.updatable() {
                                counts[2] += 1;
                            }
                            if e.optional && !s.installed {
                                counts[3] += 1;
                            }
                        }
                        let mut cat_counts: Vec<(String, usize, usize)> = Vec::new();
                        for (i, c) in self.categories.iter().enumerate() {
                            let n = self.entries.iter().filter(|e| e.category == c.id).count();
                            cat_counts.push((c.id.clone(), n, i));
                        }
                        let env_pending = self.scan.as_ref().map(|s| s.env.iter().filter(|e| !e.ok).count()).unwrap_or(0);

                        ui.label(reg("概览", 11.5, pal.muted));
                        ui.add_space(2.0);
                        let navs: [(LocalTab, &str, usize, Color32); 4] = [
                            (LocalTab::All, "全部软件", counts[0], pal.accent),
                            (LocalTab::Update, "可更新", counts[2], pal.warn),
                            (LocalTab::Installed, "已安装", counts[1], pal.ok),
                            (LocalTab::Missing, "待安装（可选）", counts[3], pal.sky),
                        ];
                        for (t, label, n, dot) in navs {
                            let selected = self.local_tab == t && self.cat.is_none();
                            if nav_item(ui, &pal, selected, label, &n.to_string(), dot, false) {
                                new_tab = Some(t);
                                new_cat = Some(None);
                            }
                        }
                        // 环境配置
                        let env_sel = self.local_tab == LocalTab::Env;
                        let env_trail = if env_pending > 0 { format!("{} 待修复", env_pending) } else { "就绪".into() };
                        if nav_item(ui, &pal, env_sel, "环境配置", &env_trail, pal.accent, false) {
                            new_tab = Some(LocalTab::Env);
                            new_cat = Some(None);
                        }

                        ui.add_space(10.0);
                        ui.label(reg("分类", 11.5, pal.muted));
                        ui.add_space(2.0);
                        let mut cat_click: Option<String> = None;
                        ScrollArea::vertical()
                            .auto_shrink([false; 2])
                            .max_height((ui.available_height() - 100.0).max(120.0))
                            .show(ui, |ui| {
                                for (id, n, i) in &cat_counts {
                                    let name = self.categories[*i].name.clone();
                                    let selected = self.local_tab == LocalTab::All
                                        && self.cat.as_deref() == Some(id.as_str());
                                    let dot = pal.chip[i % 8].1;
                                    if nav_chip_item(ui, &pal, selected, &cat_char(&name), &name, &n.to_string(), dot, i % 8) {
                                        cat_click = Some(id.clone());
                                    }
                                }
                            });
                        if let Some(id) = cat_click {
                            new_tab = Some(LocalTab::All);
                            new_cat = Some(Some(id));
                        }
                    }
                    View::Komi | View::Skills => {
                        // 复刻 Komi Store 侧栏：顶部「发现 / 排行榜」入口，其下 平台 / 分类 / 我的 三个同级分区，一起随侧栏滚动；
                        // SKILLS 仓库固定按 topic:agent-skills 查询，不显示应用平台 / 应用分类，改显示 SKILLS 专属分类
                        ScrollArea::vertical()
                            .auto_shrink([false; 2])
                            .max_height((ui.available_height() - 46.0).max(180.0))
                            .id_salt("komi_side_scroll")
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                if nav_item(ui, &pal, self.komi_tab == 0, "发现", "", pal.accent, false) {
                                    new_komi_tab = Some(0);
                                }
                                if nav_item(ui, &pal, self.komi_tab == KOMI_TAB_RANK, "排行榜", "", pal.accent, false) {
                                    new_komi_tab = Some(KOMI_TAB_RANK);
                                }
                                if self.view == View::Komi {
                                    ui.add_space(10.0);
                                    ui.label(reg("平台", 11.5, pal.muted));
                                    ui.add_space(2.0);
                                    for p in komi::FeedPlatform::ALL {
                                        let icon = p.icon_key().and_then(|k| self.plat_icons.get(k));
                                        if komi_platform_row(ui, &pal, p, self.komi_platform == p, icon) && self.komi_platform != p {
                                            new_komi_platform = Some(p);
                                        }
                                    }
                                    // 排行榜按榜单口径拉取、不吃分类，所以展示排行榜时隐藏「分类」分区；切回发现（或已安装 / 收藏）时重新显示
                                    if self.komi_tab != KOMI_TAB_RANK {
                                        ui.add_space(10.0);
                                        ui.label(reg("分类", 11.5, pal.muted));
                                        ui.add_space(2.0);
                                        for c in komi::FeedCategory::ALL {
                                            if komi_category_row(ui, &pal, c.label(), self.komi_category == c) && self.komi_category != c {
                                                new_komi_category = Some(c);
                                            }
                                        }
                                    }
                                } else {
                                    // SKILLS 分类：发现与排行榜都生效，筛选叠加在 topic:agent-skills 之上
                                    ui.add_space(10.0);
                                    ui.label(reg("分类", 11.5, pal.muted));
                                    ui.add_space(2.0);
                                    for c in komi::SkillCategory::ALL {
                                        if komi_category_row(ui, &pal, c.label(), self.komi_skill_category == c)
                                            && self.komi_skill_category != c
                                        {
                                            new_skill_category = Some(c);
                                        }
                                    }
                                }
                                ui.add_space(10.0);
                                ui.label(reg("我的", 11.5, pal.muted));
                                ui.add_space(2.0);
                                let inst_n = self.komi_file.installed.len();
                                let fav_n = self.komi_file.favorites.len();
                                let gh_logged = !self.settings.github_token.trim().is_empty();
                                let gh_trail = |feed: &KomiGhFeed| -> String {
                                    if !gh_logged {
                                        "未登录".into()
                                    } else {
                                        match feed {
                                            KomiGhFeed::Done(Ok((v, _))) => v.len().to_string(),
                                            _ => String::new(),
                                        }
                                    }
                                };
                                if nav_item(ui, &pal, self.komi_tab == 4, "已安装", &inst_n.to_string(), pal.ok, false) {
                                    new_komi_tab = Some(4);
                                }
                                if nav_item(ui, &pal, self.komi_tab == 5, "收藏", &fav_n.to_string(), pal.warn, false) {
                                    new_komi_tab = Some(5);
                                }
                                let star_trail = gh_trail(&self.komi_gh_feed[0]);
                                if nav_item(ui, &pal, self.komi_tab == KOMI_TAB_STARRED, "星标", &star_trail, pal.warn, false) {
                                    new_komi_tab = Some(KOMI_TAB_STARRED);
                                }
                                let repo_trail = gh_trail(&self.komi_gh_feed[1]);
                                if nav_item(ui, &pal, self.komi_tab == KOMI_TAB_REPOS, "仓库", &repo_trail, pal.accent, false) {
                                    new_komi_tab = Some(KOMI_TAB_REPOS);
                                }
                            });
                    }
                    View::Yunx => {
                        ui.label(reg("YunX 下载", 11.0, pal.muted));
                        ui.add_space(2.0);
                        let plats = yunx::account_platforms();
                        let logged_n = self.pan_login.logged_count(&plats);
                        let fav_n = self.yunx_favs.len();
                        let fav_trail = if fav_n > 0 { format!("收藏 {}", fav_n) } else { String::new() };
                        if nav_item(ui, &pal, self.yunx_tab == 0, "解析下载", &fav_trail, pal.chip[5].1, false) {
                            new_yunx_tab = Some(0);
                        }
                        let acc_trail = if logged_n > 0 { format!("已登录 {}", logged_n) } else { "未登录".into() };
                        if nav_item(ui, &pal, self.yunx_tab == 1, "账号", &acc_trail, pal.accent, false) {
                            new_yunx_tab = Some(1);
                        }
                    }
                }

                // 底部：仅保留设置入口；检测到新版本时按钮变琥珀色并带角标提示
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.add_space(2.0);
                    let newer = self.update_state.newer().map(|i| i.version.clone());
                    let (label, kind) = match &newer {
                        Some(v) => (format!("设置 · 发现新版 v{}", v), Btn::Warn),
                        None => ("设置".to_string(), Btn::Ghost),
                    };
                    let w = ui.available_width();
                    let resp = button_w(ui, &pal, &label, kind, w);
                    let rect = resp.rect;
                    let resp = if let Some(v) = &newer {
                        resp.on_hover_text(format!("发现新版本 v{}（当前 v{}），点击查看更新", v, VERSION))
                    } else {
                        resp
                    };
                    if let Some(_) = &newer {
                        // 右上角琥珀色圆点角标
                        let c = egui::pos2(rect.right() - 8.0, rect.top() + 7.0);
                        let p = ui.painter();
                        p.circle_filled(c, 5.0, pal.warn);
                        p.circle_stroke(c, 5.0, Stroke::new(1.5, pal.panel));
                    }
                    if resp.clicked() {
                        self.settings_backup = self.settings.clone();
                        self.settings_open = true;
                        if newer.is_some() {
                            self.settings_tab = SettingsTab::Repo;
                        }
                    }
                    ui.add_space(6.0);
                });
            });

        if let Some(t) = new_tab {
            self.local_tab = t;
        }
        if let Some(c) = new_cat {
            self.cat = c;
        }
        if let Some(i) = new_komi_tab {
            let changed = i != self.komi_tab;
            let had_detail = self.komi_detail.is_some();
            if changed {
                self.save_komi_list_snapshot();
            }
            self.komi_detail = None;
            self.komi_tab = i;
            if changed {
                if komi_is_feed_tab(i) {
                    let q = if i == 0 { self.komi_query.clone() } else { String::new() };
                    self.komi_restore_feed_or_fetch(ctx, i, q);
                } else if komi_gh_idx(i).is_some() {
                    self.komi_restore_gh_or_fetch(ctx, i);
                } else {
                    self.komi_list_scroll_top = false;
                    self.komi_scroll_restore = Some(0.0);
                }
            } else if had_detail {
                self.komi_list_scroll_top = false;
                self.komi_scroll_restore = Some(self.komi_scroll_y);
            }
        }
        if let Some(p) = new_komi_platform {
            self.save_komi_list_snapshot();
            self.komi_detail = None;
            self.komi_platform = p;
            if self.komi_tab == KOMI_TAB_RANK {
                // 排行榜上切换平台：留在排行榜，按新平台重新拉榜单（命中该平台缓存则直接恢复）
                self.komi_restore_feed_or_fetch(ctx, KOMI_TAB_RANK, String::new());
            } else {
                self.komi_tab = 0;
                let q = self.komi_query.clone();
                self.komi_restore_feed_or_fetch(ctx, 0, q);
            }
        }
        if let Some(c) = new_komi_category {
            self.save_komi_list_snapshot();
            self.komi_detail = None;
            self.komi_tab = 0;
            self.komi_category = c;
            let q = self.komi_query.clone();
            self.komi_restore_feed_or_fetch(ctx, 0, q);
        }
        if let Some(c) = new_skill_category {
            self.save_komi_list_snapshot();
            self.komi_detail = None;
            self.komi_skill_category = c;
            if self.komi_tab == KOMI_TAB_RANK {
                self.komi_restore_feed_or_fetch(ctx, KOMI_TAB_RANK, String::new());
            } else {
                self.komi_tab = 0;
                let q = self.komi_query.clone();
                self.komi_restore_feed_or_fetch(ctx, 0, q);
            }
        }
        if let Some(t) = new_yunx_tab {
            self.yunx_tab = t;
        }
    }

    fn topbar(&mut self, ctx: &egui::Context) {
        let pal = self.pal.clone();
        let updatable = self.entries.iter().filter(|e| self.snap_of(e).updatable()).count();
        let missing = self.entries.iter().filter(|e| e.optional && !self.snap_of(e).installed).count();
        let is_local = self.view == View::Local;
        let title = match self.view {
            View::Komi | View::Skills => {
                let skills = self.view == View::Skills;
                let brand = if skills { "SKILLS" } else { "Komi Store" };
                if self.komi_detail.is_some() {
                    format!("{} · 仓库详情", brand)
                } else {
                    let sub = match self.komi_tab {
                        4 => "已安装".to_string(),
                        5 => "收藏".to_string(),
                        KOMI_TAB_STARRED => "星标".to_string(),
                        KOMI_TAB_REPOS => "仓库".to_string(),
                        KOMI_TAB_RANK => {
                            if skills {
                                let ctxt = self.komi_skill_category.label();
                                format!("排行榜 · {} · {}", self.komi_rank.label(), ctxt)
                            } else {
                                let ptxt = if self.komi_platform == komi::FeedPlatform::All {
                                    "全部平台".to_string()
                                } else {
                                    self.komi_platform.label().to_string()
                                };
                                format!("排行榜 · {} · {}", self.komi_rank.label(), ptxt)
                            }
                        }
                        _ => {
                            let q = self.komi_query.trim();
                            if skills {
                                let ctxt = self.komi_skill_category.label();
                                if q.is_empty() {
                                    format!("topic:{} · {}", komi::AGENT_SKILLS_TOPIC, ctxt)
                                } else {
                                    format!("搜索「{}」 · topic:{} · {}", q, komi::AGENT_SKILLS_TOPIC, ctxt)
                                }
                            } else {
                                let ptxt = if self.komi_platform == komi::FeedPlatform::All {
                                    "全部平台".to_string()
                                } else {
                                    self.komi_platform.label().to_string()
                                };
                                let ctxt = if self.komi_category == komi::FeedCategory::All {
                                    "全部分类".to_string()
                                } else {
                                    self.komi_category.label().to_string()
                                };
                                if q.is_empty() {
                                    format!("{} · {}", ptxt, ctxt)
                                } else {
                                    // 关键词搜索与原版一致：只按平台过滤，不叠加分类
                                    format!("搜索「{}」 · {}", q, ptxt)
                                }
                            }
                        }
                    };
                    format!("{} · {}", brand, sub)
                }
            }
            View::Yunx => {
                if self.yunx_tab == 1 {
                    if let YunxUi::Drive(d) = &self.yunx_state {
                        format!("YunX 下载 · {}", d.platform.label())
                    } else {
                        "YunX 下载 · 账号".to_string()
                    }
                } else {
                    "YunX 下载 · 解析下载".to_string()
                }
            }
            View::Local => match self.local_tab {
                LocalTab::Env => "环境配置".to_string(),
                LocalTab::All => match &self.cat {
                    Some(c) => self
                        .categories
                        .iter()
                        .find(|x| &x.id == c)
                        .map(|x| x.name.clone())
                        .unwrap_or_else(|| "全部软件".into()),
                    None => "全部软件".into(),
                },
                LocalTab::Update => "可更新".into(),
                LocalTab::Installed => "已安装".into(),
                LocalTab::Missing => "待安装（可选）".into(),
            },
        };
        let sub = if is_local && self.scanning {
            "正在扫描…".to_string()
        } else if is_local && self.local_tab == LocalTab::All && self.cat.is_none() {
            self.scan.as_ref().map(|s| format!("扫描于 {}", s.at)).unwrap_or_default()
        } else {
            String::new()
        };
        let active_jobs = self.jobs.running_count();
        let running_frac = self.jobs.running_progress();
        let in_drive = self.view == View::Yunx && self.yunx_tab == 1 && matches!(self.yunx_state, YunxUi::Drive(_));

        egui::TopBottomPanel::top("topbar")
            .frame(egui::Frame::new().fill(pal.bg).inner_margin(Margin {
                left: 20,
                right: 20,
                top: 10,
                bottom: 10,
            }))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // 网盘浏览页：返回账号列表按钮迁到标题栏左侧（贴近页面标题），不再占用内容卡片
                    if in_drive {
                        let bb = egui::Button::new(reg("←  返回账号列表", 12.5, pal.text2))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::new(1.0, pal.border))
                            .corner_radius(CornerRadius::same(6))
                            .min_size(Vec2::new(0.0, 30.0));
                        if ui.add(bb).on_hover_text("返回账号列表（Esc）").clicked() {
                            self.yunx_leave_drive();
                        }
                        ui.add_space(6.0);
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(bold(title, 20.0, pal.text));
                        if !sub.is_empty() {
                            ui.label(reg(sub, 12.0, pal.muted));
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        // 任务队列
                        let jl = if active_jobs > 0 { format!("任务 {} 进行中", active_jobs) } else { "任务日志".into() };
                        // 任务队列按钮：运行中任务在按钮外圈显示琥珀色总进度环
                        let jb = egui::Button::new(reg(jl, 12.5, if self.jobs_open { pal.text } else { pal.text2 }))
                            .fill(if self.jobs_open { pal.accent_bg } else { Color32::TRANSPARENT })
                            .stroke(Stroke::new(1.0, pal.border))
                            .corner_radius(CornerRadius::same(6))
                            .min_size(Vec2::new(0.0, 30.0));
                        let jb_resp = ui.add(jb);
                        if active_jobs > 0 {
                            paint_task_progress_ring(ui, jb_resp.rect, running_frac.unwrap_or(0.08), pal.warn);
                        }
                        if jb_resp.clicked() {
                            self.jobs_open = !self.jobs_open;
                        }
                        // Komi Store / SKILLS 列表：搜索框 + 刷新并入顶栏，与「任务日志」同行
                        if (self.view == View::Komi || self.view == View::Skills) && self.komi_detail.is_none() {
                            if button_w(ui, &pal, "刷新", Btn::Ghost, 68.0).clicked() {
                                if komi_is_feed_tab(self.komi_tab) {
                                    let (t, q) = (self.komi_tab, self.komi_query.clone());
                                    self.komi_fetch(ctx, t, q);
                                } else if komi_gh_idx(self.komi_tab).is_some() {
                                    let t = self.komi_tab;
                                    self.komi_gh_fetch(ctx, t);
                                }
                            }
                            egui::Frame::new()
                                .fill(pal.input_bg)
                                .stroke(Stroke::new(1.0, pal.border))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(10, 5))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let search_hint = if self.view == View::Skills {
                                            "搜索 agent-skills 仓库，回车确认…"
                                        } else {
                                            "搜索 GitHub 仓库，回车确认…"
                                        };
                                        let resp = ui.add(
                                            egui::TextEdit::singleline(&mut self.komi_query)
                                                .frame(false)
                                                .hint_text(hint(search_hint, &pal))
                                                .desired_width(210.0)
                                                .font(FontId::new(13.0, FontFamily::Proportional)),
                                        );
                                        search_clear_x(ui, &pal, &mut self.komi_query);
                                        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                            // 搜索走「发现」流（在 已安装 / 收藏 / 排行榜 页签里回车同样跳到发现）
                                            self.save_komi_list_snapshot();
                                            self.komi_detail = None;
                                            self.komi_tab = 0;
                                            self.komi_list_scroll_top = true;
                                            self.komi_scroll_restore = None;
                                            let q = self.komi_query.clone();
                                            self.komi_fetch(ctx, 0, q);
                                        }
                                    });
                                });
                        }
                        if is_local {
                            if button(ui, &pal, "重新扫描", Btn::Ghost).clicked() {
                                self.trigger_scan();
                            }
                            if button(ui, &pal, "新增条目", Btn::Ghost).clicked() {
                                self.open_add();
                            }
                            if self.local_tab == LocalTab::Update && updatable > 0 {
                                if button(ui, &pal, &format!("一键更新 ({})", updatable), Btn::Primary).clicked() {
                                    self.update_all(updatable);
                                }
                            }
                            if self.local_tab == LocalTab::Missing && missing > 0 {
                                if button(ui, &pal, &format!("一键安装缺失 ({})", missing), Btn::Ghost).clicked() {
                                    self.install_missing(missing);
                                }
                            }
                            // 搜索框
                            egui::Frame::new()
                                .fill(pal.input_bg)
                                .stroke(Stroke::new(1.0, pal.border))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(10, 5))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let resp = ui.add(
                                            egui::TextEdit::singleline(&mut self.search)
                                                .frame(false)
                                                .hint_text(hint("搜索软件 / winget ID / 描述…", &pal))
                                                .desired_width(220.0)
                                                .font(FontId::new(13.0, FontFamily::Proportional)),
                                        );
                                        search_clear_x(ui, &pal, &mut self.search);
                                        // 实时过滤；回车确认后收尾（去首尾空格并退出输入焦点）
                                        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                            self.search = self.search.trim().to_string();
                                        }
                                    });
                                });
                        }
                    });
                });
            });
    }

    fn update_all(&mut self, n: usize) {
        let mut k = 0usize;
        let list: Vec<Entry> = self
            .entries
            .iter()
            .filter(|e| self.snap_of(e).updatable())
            .cloned()
            .collect();
        for e in list {
            if !e.winget.is_empty() {
                self.submit_update(&e.name, &e.winget);
                k += 1;
            }
        }
        self.toast(format!("已加入 {} 个更新任务（并发 {}）", k, self.settings.concurrency), ToastKind::Info);
        let _ = n;
    }

    fn install_missing(&mut self, _n: usize) {
        let list: Vec<Entry> = self
            .entries
            .iter()
            .filter(|e| e.optional && !self.snap_of(e).installed)
            .cloned()
            .collect();
        let mut k = 0usize;
        for e in list {
            if self.submit_install(&e) {
                k += 1;
            }
        }
        self.toast(format!("已加入 {} 个安装任务（并发 {}）", k, self.settings.concurrency), ToastKind::Info);
    }

    // ------------------------------------------------------------------ 主内容
    fn central(&mut self, ctx: &egui::Context) {
        let pal = self.pal.clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pal.bg).inner_margin(Margin::symmetric(22, 10)))
            .show(ctx, |ui| {
                match self.view {
                    View::Local => {
                        if self.local_tab == LocalTab::Env {
                            self.env_view(ui, &pal)
                        } else {
                            self.list_view(ui, &pal)
                        }
                    }
                    View::Komi | View::Skills => self.komi_view(ctx, ui, &pal),
                    View::Yunx => self.yunx_view(ctx, ui, &pal),
                }
            });
    }

    /// 条目的应用图标来源（扫描时解析好的注册表 / 快捷方式 / 路径 / PATH 图标）
    fn local_icon_src(&self, e: &Entry) -> Option<appicon::IconSrc> {
        self.scan.as_ref().and_then(|s| s.icons.get(&e.id).cloned())
    }

    /// 为当前列表里的条目请求卡片图标：内存已有 / 请求中 / 已失败的不再重复请求
    fn ensure_local_icons(&mut self, entries: &[Entry]) {
        for e in entries {
            let Some(src) = self.local_icon_src(e) else { continue };
            let key = src.key();
            if self.local_icons.contains_key(&key)
                || self.local_icons_pending.contains(&key)
                || self.local_icons_failed.contains(&key)
            {
                continue;
            }
            self.local_icons_pending.insert(key.clone());
            let _ = self.local_icon_tx.send((key, src));
        }
    }

    fn list_view(&mut self, ui: &mut Ui, pal: &Palette) {
        let entries = self.entries_filtered();
        self.ensure_local_icons(&entries);

        let dbg = std::env::var_os("SH_DEBUG").is_some();
        let out = ScrollArea::vertical().auto_shrink([false; 2]).id_salt("main_list").show(ui, |ui| {
            if entries.is_empty() {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.label(bold("没有符合条件的软件", 16.0, pal.text2));
                    ui.label(reg("换个分类或清空搜索词试试", 12.5, pal.muted));
                });
                return;
            }

            let gap = 16.0;
            let avail = ui.available_width();
            let min_w = 340.0;
            let cols = (((avail + gap) / (min_w + gap)).floor() as usize).clamp(1, 4);
            let cell_w = ((avail - gap * (cols - 1) as f32) / cols as f32).floor();
            for row in entries.chunks(cols) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for e in row {
                        ui.allocate_ui_with_layout(
                            Vec2::new(cell_w, 0.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(cell_w);
                                self.card(ui, pal, e);
                            },
                        );
                    }
                });
                ui.add_space(gap);
            }
            ui.add_space(10.0);
        });
        if dbg {
            let _ = std::fs::write(
                util::appdata_dir().join("debug.txt"),
                format!(
                    "idsalt main_list offset={:?} content={:?} inner={:?} viewport_h={}\n",
                    out.state.offset,
                    out.content_size,
                    out.inner_rect.size(),
                    ui.available_height()
                ),
            );
        }
    }

/// 本机软件卡片上的操作按钮列表（按显示顺序，每行 3 个）
    fn card_actions(&self, e: &Entry) -> Vec<(String, Btn, u8, Option<String>)> {
        let snap = self.snap_of(e);
        let updatable = snap.updatable();
        let has_env = self.base.env_items.iter().any(|x| x.tool == e.id);
        let is_override = e.custom && self.base.entries.iter().any(|b| b.id == e.id);
        let mut acts: Vec<(String, Btn, u8, Option<String>)> = Vec::new();
        let mut gh_primary = false;
        if updatable {
            if !e.winget.is_empty() {
                acts.push((
                    "更新".into(),
                    Btn::Primary,
                    0,
                    Some(format!("YunX 多线程下载安装包（{} 线程）并静默更新，失败自动回退 winget", self.settings.threads)),
                ));
            } else if !e.github.is_empty() && !e.gh_asset.is_empty() {
                acts.push(("多线程下载".into(), Btn::Primary, 3, None));
                gh_primary = true;
            }
        } else if !snap.installed {
            if !e.winget.is_empty()
                || !e.install_cmd.is_empty()
                || (!e.github.is_empty() && !e.gh_asset.is_empty())
                || !e.download.is_empty()
            {
                let lbl = if e.winget.is_empty() && e.install_cmd.is_empty() && !e.github.is_empty() && !e.gh_asset.is_empty() {
                    "下载安装"
                } else if e.winget.is_empty() && e.install_cmd.is_empty() {
                    "打开发布页"
                } else {
                    "安装"
                };
                acts.push((lbl.into(), Btn::Primary, 2, None));
            }
        }
        if snap.installed && !e.winget.is_empty() && !updatable {
            acts.push((
                "修复安装".into(),
                Btn::Soft,
                1,
                Some("winget install --force 重新写入安装文件".into()),
            ));
        }
        if !e.github.is_empty() && !e.gh_asset.is_empty() && (snap.installed || !e.winget.is_empty()) && !gh_primary {
            let tip = if self.settings.mirror_enabled {
                format!("GitHub 多线程下载最新 Release，走镜像加速（{}）", self.settings.threads)
            } else {
                "GitHub 多线程下载最新 Release（镜像加速已关闭）".into()
            };
            acts.push(("加速下载".into(), Btn::Ghost, 3, Some(tip)));
        }
        // 主页就是 GitHub（或与 GitHub 链接相同）时不重复显示「主页」按钮，只保留一个 GitHub 入口
        let home_trim = e.download.trim();
        let gh_trim = e.github.trim();
        let norm_u = |s: &str| s.trim().trim_end_matches('/').to_lowercase();
        let home_on_gh = home_trim.to_lowercase().contains("github.com/");
        let same_as_gh = !home_trim.is_empty() && !gh_trim.is_empty() && norm_u(home_trim) == norm_u(gh_trim);
        let hide_home = home_on_gh || same_as_gh;
        let gh_btn_url = self.entry_gh_url(e);
        if !home_trim.is_empty() && !hide_home {
            acts.push(("官网 ↗".into(), Btn::Ghost, 8, Some(home_trim.to_string())));
        }
        // 与「更多」里的 GitHub 互换：卡片原 GitHub 位置放 Komi Store 直达按钮（进详情可用内置翻译）
        if !gh_btn_url.is_empty() && (e.auto || hide_home || home_trim.is_empty()) {
            acts.push(("Komi".into(), Btn::Ghost, 13, Some("在 Komi Store 中查看仓库（支持内置翻译）".into())));
        }
        if has_env {
            acts.push(("环境变量".into(), Btn::Ghost, 6, None));
        }
        if is_override {
            acts.push((
                "还原".into(),
                Btn::Danger,
                7,
                Some("移除本地修改，恢复内置条目的默认设置".into()),
            ));
        } else if e.custom && !snap.installed {
            acts.push(("删除".into(), Btn::Danger, 7, None));
        }
        // 所有已安装条目（内置 / 自定义 / 自动发现）都提供打开安装目录与卸载；
        // 未安装的自定义条目只提供「删除」（仅删清单，不涉及卸载）
        if snap.installed {
            if self.install_dir_of(e).is_some() {
                acts.push(("打开目录".into(), Btn::Ghost, 10, Some("在资源管理器中打开安装目录".into())));
            }
            let tip = if self.settings.task_uninstall {
                if let Some(cmd) = self.uninstall_cmd_of(e) {
                    format!("任务卸载：winget / 备选卸载命令 {}", cmd)
                } else {
                    format!("任务卸载：winget uninstall {}", e.winget)
                }
            } else if let Some(cmd) = self.uninstall_cmd_of(e) {
                format!("交给 Windows 系统卸载：{}", cmd)
            } else {
                "打开 Windows「安装的应用」由系统卸载".to_string()
            };
            acts.push(("卸载".into(), Btn::Soft, 11, Some(tip)));
        }
        // 没有任何可用操作时（未安装且未配置安装方式的条目）也保留一个「编辑」按钮，
        // 保证每张卡片都有操作区、卡片高度一致
        if acts.is_empty() {
            let tip = if snap.installed {
                "编辑：修改名称、分类、安装方式与检测规则"
            } else {
                "暂未配置安装方式，点「编辑」填写 winget ID、安装命令或下载页"
            };
            acts.push(("编辑".into(), Btn::Ghost, 9, Some(tip.into())));
        }
        acts
    }

    /// 条目对应的有效 GitHub 仓库地址（github 字段优先，其次本身是 GitHub 链接的官网地址）
    fn entry_gh_url(&self, e: &Entry) -> String {
        let gh = e.github.trim();
        if !gh.is_empty() {
            return gh.to_string();
        }
        let home = e.download.trim();
        if home.to_lowercase().contains("github.com/") {
            home.to_string()
        } else {
            String::new()
        }
    }

    /// 已安装条目解析出的安装目录（重新扫描时算好；没有则为 None）
    fn install_dir_of(&self, e: &Entry) -> Option<String> {
        self.scan.as_ref().and_then(|s| s.install_dirs.get(&e.id).cloned())
    }

    /// 系统卸载命令（注册表 UninstallString / 安装目录里的卸载程序；没有则为 None）
    fn uninstall_cmd_of(&self, e: &Entry) -> Option<String> {
        self.scan.as_ref().and_then(|s| s.uninstall_cmds.get(&e.id).cloned())
    }

    fn card(&mut self, ui: &mut Ui, pal: &Palette, e: &Entry) {
        let snap = self.snap_of(e);
        let cat_name = self
            .categories
            .iter()
            .find(|c| c.id == e.category)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| e.category.clone());
        let updatable = snap.updatable();
        let has_env = self.base.env_items.iter().any(|x| x.tool == e.id);
        // 内置条目被本地修改覆盖：custom 副本与内置 id 相同
        let is_override = e.custom && self.base.entries.iter().any(|b| b.id == e.id);
        // 应用图标：提取完成前 / 未安装 / 提取失败时显示首字占位，槽位大小不变
        let icon_tex: Option<egui::TextureHandle> = self
            .local_icon_src(e)
            .and_then(|src| self.local_icons.get(&src.key()).cloned());

        let card_frame = egui::Frame::new()
            .fill(pal.panel)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let w = ui.available_width();
                ui.spacing_mut().item_spacing.y = 0.0;

                // ---- 固定高度的信息区：槽位按字体行高定死，内容多少都不改变卡片高度 ----
                // 行高取实际字体度量，避免依赖某个固定像素值导致窄字体下溢出
                let (lh16, lh125, lh115, lh11) = ui.fonts(|f| {
                    (
                        f.row_height(&FontId::proportional(16.0)),
                        f.row_height(&FontId::proportional(12.5)),
                        f.row_height(&FontId::proportional(11.5)),
                        f.row_height(&FontId::proportional(11.0)),
                    )
                });
                let title_h = lh16 + 2.0 + lh11; // 名称 + 分类两行
                let desc_h = lh125 * 2.0; // 描述固定两行
                let meta_h = lh115; // 版本 / 来源固定一行
                let id_h = 22.0; // 标识行固定一行（winget 按钮 / 路径）
                let info_h = title_h + 4.0 + desc_h + 4.0 + meta_h + 4.0 + id_h;
                // 点击动作：0-8 为底部操作区按钮，9 为右上角编辑图标
                let mut chosen: Option<u8> = None;

                fixed_region(ui, Vec2::new(w, info_h), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(w);
                    ui.set_max_width(w);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    // 第一行：图标 + 名称 + 状态（最右上角是小编辑图标）
                    fixed_region(ui, Vec2::new(w, title_h), Layout::left_to_right(Align::Min), |ui| {
                        ui.set_width(w);
                        ui.spacing_mut().item_spacing.x = 4.0;
                        // 图标槽：固定 32×32 并垂直居中，卡片高度不变
                        let icon_sz = 32.0f32;
                        let icon_gap = 8.0f32;
                        let icon_pad = ((title_h - icon_sz) / 2.0).max(0.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(icon_sz, title_h),
                            Layout::top_down(Align::Center),
                            |ui| {
                                ui.set_width(icon_sz);
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.add_space(icon_pad);
                                if let Some(tex) = icon_tex.as_ref() {
                                    ui.add(
                                        egui::Image::new(egui::load::SizedTexture::new(tex.id(), Vec2::splat(icon_sz)))
                                            .corner_radius(CornerRadius::same(7)),
                                    );
                                } else {
                                    cat_chip(ui, &cat_char(&e.name), pal.chip[0].0, pal.chip[0].1, icon_sz);
                                }
                            },
                        );
                        ui.add_space(icon_gap - 4.0);
                        let name_w = (w - 108.0 - icon_sz - icon_gap).max(60.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(name_w, title_h),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_max_width(name_w);
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.add(egui::Label::new(bold(e.name.clone(), 16.0, pal.text)).truncate());
                                ui.add(egui::Label::new(reg(cat_name.clone(), 11.0, pal.muted)).truncate());
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            // 最右上角：小铅笔编辑图标
                            if edit_icon_button(ui, pal)
                                .on_hover_text("编辑：修改名称、分类、安装方式与检测规则")
                                .clicked()
                            {
                                chosen = Some(9);
                            }
                            if updatable {
                                pill(ui, "可更新", pal.warn_bg, pal.warn);
                            } else if snap.installed {
                                pill(ui, "已安装", pal.ok_bg, pal.ok);
                            } else if e.optional {
                                pill(ui, "待安装", pal.sky_bg, pal.sky);
                            } else {
                                pill(ui, "未安装", pal.panel_hover, pal.muted);
                            }
                        });
                    });
                    // 描述槽：固定两行高，超出截断；没有描述也占位
                    fixed_region(ui, Vec2::new(w, desc_h), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(w);
                        if !e.desc.trim().is_empty() {
                            let d = fit_lines(ui, &e.desc, 12.5, pal.text2, w, 2);
                            ui.add(egui::Label::new(reg(d, 12.5, pal.text2)).wrap());
                        }
                    });
                    // 版本：本机已装版本与最新版本同时展示（可更新时 最新 ≠ 本机）
                    let mut meta: Vec<String> = Vec::new();
                    if snap.installed {
                        let local = if snap.version.is_empty() {
                            "—".to_string()
                        } else {
                            format!("v{}", snap.version)
                        };
                        // winget 未报告可用更新时，最新版本即当前版本；版本获取不到时显示 —
                        let latest = if !snap.available.is_empty() {
                            format!("v{}", snap.available)
                        } else if !snap.version.is_empty() {
                            format!("v{}", snap.version)
                        } else {
                            "—".to_string()
                        };
                        meta.push(format!("本机 {} · 最新 {}", local, latest));
                    }
                    if snap.installed && !snap.via.is_empty() && snap.via != "winget" {
                        let via = match snap.via.as_str() {
                            "registry" => "注册表",
                            "path" => "PATH/目录",
                            other => other,
                        };
                        meta.push(format!("来源 {}", via));
                    }
                    if e.auto {
                        meta.push("自动发现".into());
                    } else if is_override {
                        meta.push("已修改".into());
                    } else if e.custom {
                        meta.push("自定义".into());
                    }
                    // 元信息槽：固定一行，缺失也占位
                    fixed_region(ui, Vec2::new(w, meta_h), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(w);
                        if !meta.is_empty() {
                            ui.add(egui::Label::new(reg(meta.join(" · "), 11.5, pal.muted)).truncate());
                        }
                    });
                    // 标识行：固定单行（winget ID 或 路径）
                    fixed_region(ui, Vec2::new(w, id_h), Layout::left_to_right(Align::Min), |ui| {
                        ui.set_width(w);
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if !e.winget.is_empty() {
                            let id_txt = shorten(&e.winget, 26);
                            let bw = (w * 0.82).max(120.0);
                            let (brect, bresp) = ui.allocate_exact_size(Vec2::new(bw, 20.0), Sense::click());
                            let hovered = bresp.hovered();
                            let pressed = bresp.is_pointer_button_down_on();
                            let bg = if pressed { pal.accent_bg } else if hovered { pal.panel_hover } else { pal.panel_hover };
                            let border = if pressed {
                                pal.accent
                            } else if hovered {
                                pal.border_strong
                            } else {
                                pal.border
                            };
                            let fg = if hovered || pressed { pal.text } else { pal.text2 };
                            let sw = if pressed { 1.5 } else { 1.0 };
                            let p = ui.painter();
                            p.rect_filled(brect, CornerRadius::same(8), bg);
                            p.rect_stroke(
                                brect,
                                CornerRadius::same(8),
                                Stroke::new(sw, border),
                                egui::StrokeKind::Inside,
                            );
                            let txt = fit_lines(ui, &format!("winget: {}", id_txt), 11.0, fg, bw - 16.0, 1);
                            let dy = if pressed { 0.5 } else { 0.0 };
                            p.with_clip_rect(brect.intersect(ui.clip_rect())).text(
                                brect.center() + Vec2::new(0.0, dy),
                                Align2::CENTER_CENTER,
                                txt,
                                FontId::monospace(11.0),
                                fg,
                            );
                            let bresp = bresp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("点击复制 winget ID");
                            if bresp.clicked() {
                                ui.ctx().copy_text(e.winget.clone());
                                self.toast(format!("已复制 {}", e.winget), ToastKind::Info);
                            }
                        } else if let Some(p) = e.path.first() {
                            ui.add(egui::Label::new(mono(shorten(p, 34), 11.0, pal.muted)).truncate());
                        }
                    });
                });
                // ---- 操作区：按钮 + 末尾「更多」菜单排成一行，等分宽度自适应铺满卡片 ----
                let acts = self.card_actions(e);
                let more_resp: egui::Response = {
                    ui.add_space(6.0);
                    const MORE_W: f32 = 56.0;
                    let n = acts.len() as f32;
                    // 共 n+1 个元素（n 个动作 + 更多），中间有 n 个间隔
                    let col_w = ((w - MORE_W - CARD_BTN_GAP * n) / n.max(1.0)).floor().max(36.0);
                    ui.spacing_mut().button_padding = Vec2::new(4.0, 4.0);
                    let inner = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = CARD_BTN_GAP;
                        for (label, kind, code, tip) in &acts {
                            let mut r = card_button(ui, pal, label, *kind, col_w);
                            if let Some(t) = tip {
                                r = r.on_hover_text(t);
                            }
                            if r.clicked() {
                                chosen = Some(*code);
                            }
                        }
                        card_button(ui, pal, "更多", Btn::Ghost, MORE_W)
                            .on_hover_text("更多操作：打开 GitHub、重新查找链接")
                    });
                    inner.inner
                };

                match chosen {
                    Some(0) => {
                        let name = e.name.clone();
                        let id = e.winget.clone();
                        self.submit_update(&name, &id);
                    }
                    Some(1) => {
                        let name = e.name.clone();
                        let id = e.winget.clone();
                        self.submit_winget(format!("修复安装 {}", name), winget_args("install", &id, true));
                    }
                    Some(2) => {
                        self.submit_install(e);
                    }
                    Some(3) => {
                        self.submit_gh(e);
                    }
                    Some(8) => {
                        if !e.download.is_empty() {
                            util::open_url(&e.download);
                        } else {
                            util::open_url(&e.github);
                        }
                    }
                    Some(13) => {
                        let gh_url = self.entry_gh_url(e);
                        if !gh_url.is_empty() {
                            let ctx = ui.ctx().clone();
                            self.komi_open_github_url(&ctx, &gh_url);
                        }
                    }
                    Some(6) => {
                        self.view = View::Local;
                        self.local_tab = LocalTab::Env;
                    }
                    Some(9) => {
                        self.open_edit(e);
                    }
                    Some(10) => match self.install_dir_of(e) {
                        Some(dir) if std::path::Path::new(&dir).is_dir() => {
                            if !util::reveal_in_explorer(std::path::Path::new(&dir)) {
                                self.toast(format!("无法打开安装目录：{}", dir), ToastKind::Err);
                            }
                        }
                        Some(dir) => self.toast(format!("安装目录已不存在：{}", dir), ToastKind::Warn),
                        None => self.toast("找不到该软件的安装目录", ToastKind::Warn),
                    },
                    Some(11) => {
                        self.uninstall_confirm = Some(e.clone());
                    }
                    Some(7) => {
                        if is_override {
                            // 还原：删除本地覆盖副本，内置条目恢复默认
                            self.custom.entries.retain(|x| x.id != e.id);
                            self.save_custom();
                            self.rebuild_entries();
                            self.toast(format!("已还原默认条目：{}", e.name), ToastKind::Info);
                            self.rescan_flag.store(true, Ordering::Relaxed);
                        } else {
                            if e.auto {
                                // 删除过的自动发现条目记入忽略名单：下次重新扫描不再自动加回
                                // （winget 自动发现用 winget id；注册表自动发现没有 winget id，用条目 id）
                                let wq = if !e.winget.is_empty() { e.winget.to_lowercase() } else { e.id.to_lowercase() };
                                if !self.custom.ignored.iter().any(|x| x.eq_ignore_ascii_case(&wq)) {
                                    self.custom.ignored.push(wq);
                                }
                            }
                            self.custom.entries.retain(|x| x.id != e.id);
                            self.save_custom();
                            self.rebuild_entries();
                            self.toast(
                                format!(
                                    "已删除{}条目 {}（重新扫描不会再自动加回）",
                                    if e.auto { "自动发现" } else { "自定义" },
                                    e.name
                                ),
                                ToastKind::Info,
                            );
                            self.rescan_flag.store(true, Ordering::Relaxed);
                        }
                    }
                    _ => {}
                }

                // 「更多」下拉菜单（与安卓「更多」菜单对齐：GitHub 浏览器入口放在原 Komi Store 菜单位置）
                {
                    let mr = &more_resp;
                    let more_id = egui::Id::new(("local_card_more", e.id.as_str()));
                    if mr.clicked() {
                        ui.ctx().memory_mut(|m| m.toggle_popup(more_id));
                    }
                    egui::containers::popup::popup_below_widget(
                        ui,
                        more_id,
                        mr,
                        egui::containers::popup::PopupCloseBehavior::CloseOnClickOutside,
                        |ui| {
                            ui.set_min_width(172.0);
                            let gh_url = self.entry_gh_url(e);
                            if !gh_url.is_empty() && ui.button("GitHub ↗").clicked() {
                                ui.ctx().memory_mut(|m| m.close_popup());
                                util::open_url(&gh_url);
                            }
                            let busy = self.relink_pending.contains(&e.id);
                            let lbl = if busy { "正在查找官网 / GitHub…" } else { "重新查找官网 / GitHub" };
                            if ui.add_enabled(!busy, egui::Button::new(lbl)).clicked() {
                                ui.ctx().memory_mut(|m| m.close_popup());
                                self.start_rediscover_links(ui.ctx(), e, false);
                            }
                        },
                    );
                }
            });
        // 鼠标进入卡片时显示强调色边框（与 Komi Store 卡片一致）
        if ui.rect_contains_pointer(card_frame.response.rect) {
            ui.painter().rect_stroke(
                card_frame.response.rect,
                CornerRadius::same(6),
                Stroke::new(1.5, pal.accent),
                egui::StrokeKind::Inside,
            );
        }
        // 右键菜单：不占用底部单行按钮位置，提供单应用重新查找缺失的主页 / GitHub。
        // 注意：egui 0.31 的 Response::context_menu 会在卡片所有子控件之后以 Sense::click() 重新注册整卡矩形，
        // 在命中测试里盖住内部按钮导致按钮无法点击；这里改为手动右键弹出独立高层 Area 菜单。
        let ctx_open_id = egui::Id::new(("local_card_ctx_open", e.id.as_str()));
        let ctx_pos_id = egui::Id::new(("local_card_ctx_pos", e.id.as_str()));
        let (rrel, lrel, rpos) = ui.ctx().input(|i| {
            (
                i.pointer.button_released(egui::PointerButton::Secondary),
                i.pointer.button_released(egui::PointerButton::Primary),
                i.pointer.interact_pos(),
            )
        });
        let mut open_now = ui.ctx().data(|d| d.get_temp::<bool>(ctx_open_id).unwrap_or(false));
        let just_opened = rrel && rpos.map(|p| card_frame.response.rect.contains(p)).unwrap_or(false);
        if just_opened {
            open_now = true;
            ui.ctx().data_mut(|d| {
                d.insert_temp(ctx_open_id, true);
                if let Some(p) = rpos {
                    d.insert_temp(ctx_pos_id, p);
                }
            });
        }
        if open_now {
            let pos = ui
                .ctx()
                .data(|d| d.get_temp::<egui::Pos2>(ctx_pos_id))
                .unwrap_or_else(|| ui.cursor().min);
            let area = egui::Area::new(egui::Id::new(("local_card_ctx_area", e.id.as_str())))
                .order(egui::Order::Foreground)
                .fixed_pos(pos)
                .show(ui.ctx(), |ui| {
                    egui::Frame::menu(&ui.ctx().style()).show(ui, |ui| {
                        ui.set_min_width(180.0);
                        let busy = self.relink_pending.contains(&e.id);
                        let label = if busy { "正在查找官网 / GitHub…" } else { "重新查找官网 / GitHub" };
                        if ui.add_enabled(!busy, egui::Button::new(label)).clicked() {
                            self.start_rediscover_links(ui.ctx(), e, false);
                            ui.ctx().data_mut(|d| d.insert_temp(ctx_open_id, false));
                        }
                    });
                });
            if !just_opened {
                let close_click = (lrel || rrel) && rpos.map(|p| !area.response.rect.contains(p)).unwrap_or(false);
                let esc = ui.ctx().input(|i| i.key_pressed(egui::Key::Escape));
                if close_click || esc {
                    ui.ctx().data_mut(|d| d.insert_temp(ctx_open_id, false));
                }
            }
        }
    }

// ------------------------------------------------------------------ Komi Store（内嵌）
    /// 排行榜顶部：三个榜单 chip（趋势 / 新发布 / 热门，复刻 Komi Store Top Charts 的 ChartTab）+ 当前榜单口径
    fn komi_rank_bar(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette) {
        let mut pick: Option<komi::RankChart> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for c in komi::RankChart::ALL {
                if komi_chart_chip(ui, pal, c.label(), self.komi_rank == c) {
                    pick = Some(c);
                }
            }
            ui.add_space(2.0);
            ui.add(egui::Label::new(reg(self.komi_rank.rule(), 11.5, pal.muted)).truncate());
        });
        if let Some(c) = pick {
            if self.komi_rank != c {
                self.save_komi_list_snapshot();
                self.komi_rank = c;
                self.komi_restore_feed_or_fetch(ctx, KOMI_TAB_RANK, String::new());
            }
        }
    }

    fn komi_view(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette) {
        let pal = pal.clone();
        let skills = self.repo_kind().is_skills();
        // 详情页：顶部操作栏固定在滚动区外（不随内容滚动），只有下方内容滚动
        if self.komi_detail.is_some() {
            self.komi_detail_toolbar(ctx, ui, &pal);
            ui.add_space(8.0);
            let mut sa = ScrollArea::vertical().auto_shrink([false; 2]).id_salt("komi_detail_scroll");
            if self.komi_detail_scroll_top || self.demo_scroll > 0.0 {
                sa = sa.vertical_scroll_offset(self.demo_scroll);
                self.komi_detail_scroll_top = false;
            }
            sa.show(ui, |ui| {
                self.komi_detail_page(ctx, ui, &pal);
            });
            return;
        }
        if komi_is_feed_tab(self.komi_tab) && matches!(self.komi_feed, KomiFeed::Idle) {
            let (t, q) = (self.komi_tab, self.komi_query.clone());
            self.komi_fetch(ctx, t, q);
        }
        // 排行榜：三个榜单 chip + 口径说明固定在列表上方（不随卡片滚动）
        if self.komi_tab == KOMI_TAB_RANK {
            self.komi_rank_bar(ctx, ui, &pal);
            ui.add_space(8.0);
        }
        if self.komi_feed_refreshing {
            slim_loading_bar(ui, &pal, ctx);
            ui.add_space(6.0);
        }
        let mut sa = ScrollArea::vertical().auto_shrink([false; 2]).id_salt("komi_scroll");
        if let Some(y) = self.komi_scroll_restore.take() {
            sa = sa.vertical_scroll_offset(y);
            self.komi_list_scroll_top = false;
        } else if self.komi_list_scroll_top {
            sa = sa.vertical_scroll_offset(self.demo_scroll);
            self.komi_list_scroll_top = false;
        }
        // 仅截图验证用：还没加载到目标页时，把列表钉在底部，模拟用户滚到底
        let demo_hold = self.komi_demo_bottom > 0 && self.komi_page >= self.komi_demo_bottom;
        if self.komi_demo_bottom > 0 && self.komi_page <= self.komi_demo_bottom {
            sa = sa.stick_to_bottom(true);
        }
        let out = sa.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            if self.komi_tab == 4 {
                self.komi_installed_list(ctx, ui, &pal);
                return;
            }
            if self.komi_tab == 5 {
                self.komi_favorites_list(ctx, ui, &pal);
                return;
            }
            if komi_gh_idx(self.komi_tab).is_some() {
                self.komi_gh_list(ctx, ui, &pal, self.komi_tab);
                return;
            }
            match self.komi_feed.clone() {
                KomiFeed::Idle | KomiFeed::Loading => {
                    ui.horizontal(|ui| {
                        pill(ui, "加载中", pal.sky_bg, pal.sky);
                        ui.label(reg(
                            if self.view == View::Skills {
                                "正在从 GitHub 搜索 agent-skills 仓库…"
                            } else {
                                "正在从 GitHub 搜索带安装包的仓库…"
                            },
                            12.5,
                            pal.muted,
                        ));
                    });
                }
                KomiFeed::Done(Err(e)) => {
                    egui::Frame::new()
                        .fill(pal.danger_bg)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(reg(format!("加载失败：{}", e), 12.0, pal.danger));
                            if button(ui, &pal, "重试", Btn::Ghost).clicked() {
                                let (t, q) = (self.komi_tab, self.komi_query.clone());
                                self.komi_fetch(ctx, t, q);
                            }
                        });
                }
                KomiFeed::Done(Ok(repos)) => {
                    // 卡片图标：按 owner 拉取 GitHub 头像（内存 / 本地缓存 / 后台下载）
                    self.ensure_owner_icons(ctx, repos.iter().map(|r| r.full_name.clone()));
                    // 文本级翻译缓存命中：之前译过的同一段简介（fork / 镜像 / 重复描述）直接回填译文（暂停期间也能显示中文、不耗额度）
                    if self.settings.auto_translate_komi {
                        let mut hit = false;
                        for r in repos.iter() {
                            if !r.description.trim().is_empty()
                                && !self.komi_file.translations.contains_key(&r.full_name)
                                && !r.description.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
                            {
                                if let Some(zh) = self.tr_cache_get("desc", &r.description) {
                                    self.komi_file.translations.insert(r.full_name.clone(), zh);
                                    hit = true;
                                }
                            }
                        }
                        if hit {
                            komi::save(&self.komi_file);
                        }
                    }
                    // 设置里开启「自动翻译」：为当前列表里还没有译文的英文简介排队翻译（额度用完暂停期间不再入队）
                    if self.settings.auto_translate_komi && !self.komi_tr_paused() {
                        let need: Vec<(String, String)> = repos
                            .iter()
                            .filter(|r| {
                                !r.description.trim().is_empty()
                                    && !self.komi_file.translations.contains_key(&r.full_name)
                                    && !self.komi_tr_busy.contains(&r.full_name)
                                    && !self.komi_tr_queued.contains(&r.full_name)
                                    && !self.komi_tr_failed.contains(&r.full_name)
                                    && !r.description.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
                            })
                            .take(24)
                            .map(|r| (r.full_name.clone(), r.description.clone()))
                            .collect();
                        for (f, t) in need {
                            self.komi_queue_translate(&f, &t, true);
                        }
                    }
                    let gap = 12.0;
                    let avail = ui.available_width();
                    let cols = (((avail + gap) / (330.0 + gap)).floor() as usize).clamp(1, 4);
                    let cell_w = ((avail - gap * (cols - 1) as f32) / cols as f32).floor();
                    let rank_chart = if self.komi_tab == KOMI_TAB_RANK { Some(self.komi_rank) } else { None };
                    let mut clicked_detail: Option<komi::Repo> = None;
                    let mut listed = 0usize;
                    for row in repos.chunks(cols) {
                        let row_start = listed;
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for (ci, r) in row.iter().enumerate() {
                                let badge = rank_chart.and_then(|c| komi_badge_for(&pal, c, row_start + ci + 1, r));
                                let installed_ver = self
                                    .komi_file
                                    .installed
                                    .iter()
                                    .find(|x| x.full_name.eq_ignore_ascii_case(&r.full_name))
                                    .map(|x| x.version.clone());
                                let translated = if self.komi_orig.contains(&r.full_name) {
                                    None
                                } else {
                                    self.komi_file.translations.get(&r.full_name).cloned()
                                };
                                let mut clicked = false;
                                let mut tr_clicked = false;
                                let tr_busy = self.komi_tr_busy.contains(&r.full_name)
                                    || self.komi_tr_queued.contains(&r.full_name);
                                let owner = r.full_name.split('/').next().unwrap_or("").to_ascii_lowercase();
                                let icon = self.komi_icons.get(&owner).cloned();
                                ui.allocate_ui_with_layout(
                                    Vec2::new(cell_w, 0.0),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_width(cell_w);
                                        ui.set_max_width(cell_w);
                                        let c = komi_card(ui, &pal, cell_w, r, icon.as_ref(), installed_ver.as_deref(), translated.as_deref(), self.komi_file.favorites.iter().any(|f| f.full_name.eq_ignore_ascii_case(&r.full_name)), tr_busy, badge.as_ref(), if skills { "查看详情" } else { "查看详情与下载" });
                                        clicked = c.0;
                                        tr_clicked = c.1;
                                    },
                                );
                                if tr_clicked {
                                    self.komi_queue_translate(&r.full_name, &r.description, false);
                                }
                                if clicked {
                                    clicked_detail = Some(r.clone());
                                }
                            }
                        });
                        listed += row.len();
                        ui.add_space(gap - 4.0);
                    }
                    if let Some(repo) = clicked_detail {
                        self.komi_open_detail(ctx, repo);
                    }
                    // 分页：加载更多
                    ui.add_space(4.0);
                    let total = repos.len();
                    ui.vertical_centered(|ui| {
                        if self.komi_more_loading {
                            ui.horizontal(|ui| {
                                pill(ui, "加载中", pal.sky_bg, pal.sky);
                                ui.label(reg("正在加载下一页…", 12.5, pal.muted));
                            });
                        } else if self.komi_has_more {
                            if button_w(ui, &pal, &format!("加载更多（已显示 {} 个）", total), Btn::Soft, 220.0).clicked() {
                                self.komi_fetch_more(ctx);
                            }
                        } else {
                            ui.label(reg(format!("已显示全部 {} 个仓库", total), 11.5, pal.muted));
                        }
                    });
                }
            }
        });

        self.komi_scroll_y = out.state.offset.y;
        // 触底自动加载下一页：滚动到距底部 KOMI_AUTOLOAD_GAP 以内时自动请求下一页（底部「加载更多」按钮保留作兜底）
        if komi_is_feed_tab(self.komi_tab) && matches!(self.komi_feed, KomiFeed::Done(Ok(_))) {
            let y = out.state.offset.y;
            // 用户滚动过（偏移与上次自动触发位置不同）→ 解除「同一位置不重复触发」限制
            if let Some(ty) = self.komi_auto_more_y {
                if (y - ty).abs() > 1.0 {
                    self.komi_auto_more_y = None;
                }
            }
            let max_y = (out.content_size.y - out.inner_rect.height()).max(0.0);
            let near_bottom = max_y > 0.0 && y >= max_y - KOMI_AUTOLOAD_GAP;
            if near_bottom && self.komi_has_more && !self.komi_more_loading && self.komi_auto_more_y.is_none() && !demo_hold {
                self.komi_auto_more_y = Some(y);
                self.komi_fetch_more(ctx);
            }
        }
        // 星标 / 仓库页签：同样支持触底自动加载下一页（失败后锁定当前滚动位置，手动重试或继续滚动后再触发）
        if let Some(idx) = komi_gh_idx(self.komi_tab) {
            if let KomiGhFeed::Done(Ok((_, has_more))) = &self.komi_gh_feed[idx] {
                let has_more = *has_more;
                let y = out.state.offset.y;
                if let Some(ty) = self.komi_gh_auto_more_y[idx] {
                    if (y - ty).abs() > 1.0 {
                        self.komi_gh_auto_more_y[idx] = None;
                        self.komi_gh_more_failed[idx] = false;
                    }
                }
                let max_y = (out.content_size.y - out.inner_rect.height()).max(0.0);
                let near_bottom = max_y > 0.0 && y >= max_y - KOMI_AUTOLOAD_GAP;
                if near_bottom && has_more && !self.komi_gh_more_busy[idx] && self.komi_gh_auto_more_y[idx].is_none() {
                    self.komi_gh_auto_more_y[idx] = Some(y);
                    self.komi_gh_fetch_more(ctx, self.komi_tab);
                }
            }
        }
    }

    /// Komi 仓库卡片网格（收藏 / 我的星标 / 我的仓库 共用）：返回被点击进入详情的仓库
    fn komi_repo_grid(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        pal: &Palette,
        repos: &[komi::Repo],
        all_faved: bool,
    ) -> Option<komi::Repo> {
        if repos.is_empty() {
            return None;
        }
        let skills = self.repo_kind().is_skills();
        self.ensure_owner_icons(ctx, repos.iter().map(|r| r.full_name.clone()));
        // 文本级翻译缓存命中：之前译过的同一段简介直接回填（暂停期间也能显示中文、不耗额度）
        if self.settings.auto_translate_komi {
            let mut hit = false;
            for r in repos.iter() {
                if !r.description.trim().is_empty()
                    && !self.komi_file.translations.contains_key(&r.full_name)
                    && !r.description.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
                {
                    if let Some(zh) = self.tr_cache_get("desc", &r.description) {
                        self.komi_file.translations.insert(r.full_name.clone(), zh);
                        hit = true;
                    }
                }
            }
            if hit {
                komi::save(&self.komi_file);
            }
        }
        // 设置里开启「自动翻译」：列表里没有译文的英文简介也排队翻译（额度用完暂停期间不再入队）
        if self.settings.auto_translate_komi && !self.komi_tr_paused() {
            let need: Vec<(String, String)> = repos
                .iter()
                .filter(|r| {
                    !r.description.trim().is_empty()
                        && !self.komi_file.translations.contains_key(&r.full_name)
                        && !self.komi_tr_busy.contains(&r.full_name)
                        && !self.komi_tr_queued.contains(&r.full_name)
                        && !self.komi_tr_failed.contains(&r.full_name)
                        && !r.description.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
                })
                .take(24)
                .map(|r| (r.full_name.clone(), r.description.clone()))
                .collect();
            for (f, t) in need {
                self.komi_queue_translate(&f, &t, true);
            }
        }
        let gap = 12.0;
        let avail = ui.available_width();
        let cols = (((avail + gap) / (330.0 + gap)).floor() as usize).clamp(1, 4);
        let cell_w = ((avail - gap * (cols - 1) as f32) / cols as f32).floor();
        let mut clicked_detail: Option<komi::Repo> = None;
        for row in repos.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for r in row {
                    let installed_ver = self
                        .komi_file
                        .installed
                        .iter()
                        .find(|x| x.full_name.eq_ignore_ascii_case(&r.full_name))
                        .map(|x| x.version.clone());
                    let translated = if self.komi_orig.contains(&r.full_name) {
                        None
                    } else {
                        self.komi_file.translations.get(&r.full_name).cloned()
                    };
                    let faved = all_faved
                        || self
                            .komi_file
                            .favorites
                            .iter()
                            .any(|f| f.full_name.eq_ignore_ascii_case(&r.full_name));
                    let mut clicked = false;
                    let mut tr_clicked = false;
                    let tr_busy = self.komi_tr_busy.contains(&r.full_name)
                        || self.komi_tr_queued.contains(&r.full_name);
                    let owner = r.full_name.split('/').next().unwrap_or("").to_ascii_lowercase();
                    let icon = self.komi_icons.get(&owner).cloned();
                    ui.allocate_ui_with_layout(
                        Vec2::new(cell_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(cell_w);
                            ui.set_max_width(cell_w);
                            let c = komi_card(ui, pal, cell_w, r, icon.as_ref(), installed_ver.as_deref(), translated.as_deref(), faved, tr_busy, None, if skills { "查看详情" } else { "查看详情与下载" });
                            clicked = c.0;
                            tr_clicked = c.1;
                        },
                    );
                    if tr_clicked {
                        self.komi_queue_translate(&r.full_name, &r.description, false);
                    }
                    if clicked {
                        clicked_detail = Some(r.clone());
                    }
                }
            });
            ui.add_space(gap - 4.0);
        }
        clicked_detail
    }

    fn komi_favorites_list(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette) {
        let favs = self.komi_file.favorites.clone();
        if favs.is_empty() {
            pill(ui, "暂无收藏", pal.panel_hover, pal.muted);
            return;
        }
        if let Some(repo) = self.komi_repo_grid(ctx, ui, pal, &favs, true) {
            self.komi_open_detail(ctx, repo);
        }
    }

    /// Komi Store「我的 · 星标 / 仓库」：读取当前 GitHub 账号的星标仓库 / 仓库
    fn komi_gh_list(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette, tab: usize) {
        let Some(idx) = komi_gh_idx(tab) else { return };
        let is_starred = idx == 0;
        let title = if is_starred { "星标仓库" } else { "我的仓库" };
        let logged = !self.settings.github_token.trim().is_empty();
        if !logged {
            egui::Frame::new()
                .fill(pal.panel)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        pill(ui, "未登录", pal.panel_hover, pal.muted);
                        ui.label(reg(
                            format!("GitHub 尚未登录，填写 GitHub 令牌后可查看{}。", title),
                            12.5,
                            pal.text2,
                        ));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button_w(ui, pal, "去填写令牌", Btn::Soft, 96.0).clicked() {
                                self.settings_backup = self.settings.clone();
                                self.settings_tab = SettingsTab::Komi;
                                self.settings_open = true;
                            }
                        });
                    });
                });
            return;
        }
        if matches!(self.komi_gh_feed[idx], KomiGhFeed::NotLoggedIn) {
            self.komi_gh_fetch(ctx, tab);
        }
        match self.komi_gh_feed[idx].clone() {
            KomiGhFeed::NotLoggedIn => {
                ui.horizontal(|ui| {
                    pill(ui, "加载中", pal.sky_bg, pal.sky);
                    ui.label(reg("正在读取 GitHub 账号信息…", 12.5, pal.muted));
                });
            }
            KomiGhFeed::Loading => {
                ui.horizontal(|ui| {
                    pill(ui, "加载中", pal.sky_bg, pal.sky);
                    ui.label(reg(format!("正在从 GitHub 读取{}…", title), 12.5, pal.muted));
                });
            }
            KomiGhFeed::Done(Err(e)) => {
                egui::Frame::new()
                    .fill(pal.danger_bg)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(reg(format!("加载失败：{}", e), 12.0, pal.danger));
                        ui.horizontal(|ui| {
                            if button(ui, pal, "重试", Btn::Ghost).clicked() {
                                self.komi_gh_fetch(ctx, tab);
                            }
                            if button(ui, pal, "去设置填写令牌", Btn::Ghost).clicked() {
                                self.settings_backup = self.settings.clone();
                                self.settings_tab = SettingsTab::Komi;
                                self.settings_open = true;
                            }
                        });
                    });
            }
            KomiGhFeed::Done(Ok((repos, has_more))) => {
                if repos.is_empty() {
                    pill(
                        ui,
                        if is_starred { "这个 GitHub 账号还没有星标仓库" } else { "这个 GitHub 账号还没有仓库" },
                        pal.panel_hover,
                        pal.muted,
                    );
                } else if let Some(repo) = self.komi_repo_grid(ctx, ui, pal, &repos, false) {
                    self.komi_open_detail(ctx, repo);
                }
                if let Some(idx) = komi_gh_idx(tab) {
                    let more_busy = self.komi_gh_more_busy[idx];
                    let failed = self.komi_gh_more_failed[idx];
                    // 触底自动加载为主：加载中 / 加载失败重试 / 已全部加载完才在底部显示一行轻提示
                    if more_busy || failed || !has_more {
                        ui.add_space(4.0);
                        ui.vertical_centered(|ui| {
                            if more_busy {
                                ui.horizontal(|ui| {
                                    pill(ui, "加载中", pal.sky_bg, pal.sky);
                                    ui.label(reg("正在加载下一页…", 12.5, pal.muted));
                                });
                            } else if failed {
                                if button_w(ui, pal, "加载失败，点击重试", Btn::Soft, 168.0).clicked() {
                                    self.komi_gh_auto_more_y[idx] = None;
                                    self.komi_gh_fetch_more(ctx, tab);
                                }
                            } else {
                                ui.label(reg(format!("已加载全部 {} 个仓库", repos.len()), 11.5, pal.muted));
                            }
                        });
                    }
                }
            }
        }
    }

    fn komi_installed_list(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette) {
        if self.komi_file.installed.is_empty() {
            pill(ui, "暂无安装记录", pal.panel_hover, pal.muted);
            return;
        }
        let items = self.komi_file.installed.clone();
        self.ensure_owner_icons(ctx, items.iter().map(|i| i.full_name.clone()));
        let mut upd: Option<(String, String)> = None;
        let mut open: Option<String> = None;
        let mut open_dir: Option<String> = None;
        let mut rm: Option<String> = None;
        for it in &items {
            egui::Frame::new()
                .fill(pal.panel)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let owner = it.full_name.split('/').next().unwrap_or("").to_ascii_lowercase();
                        let icon = self.komi_icons.get(&owner).cloned();
                        if let Some(tex) = icon.as_ref() {
                            ui.add(
                                egui::Image::new(egui::load::SizedTexture::new(tex.id(), Vec2::splat(34.0)))
                                    .corner_radius(CornerRadius::same(8)),
                            );
                        } else {
                            let (c0, c1) = pal.chip[2];
                            cat_chip(ui, &cat_char(&it.name), c0, c1, 34.0);
                        }
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.horizontal(|ui| {
                                ui.label(bold(it.name.clone(), 14.5, pal.text));
                                pill(ui, &format!("v{}", it.version), pal.accent_bg, pal.accent);
                            });
                            ui.label(mono(shorten(&it.full_name, 46), 11.5, pal.muted));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button_w(ui, pal, "移除记录", Btn::Ghost, 80.0).clicked() {
                                rm = Some(it.full_name.clone());
                            }
                            if button_w(ui, pal, "目录", Btn::Ghost, 60.0).clicked() {
                                open_dir = Some(it.path.clone());
                            }
                            if button_w(ui, pal, "GitHub ↗", Btn::Ghost, 84.0).clicked() {
                                open = Some(format!("https://github.com/{}", it.full_name));
                            }
                            if button_w(ui, pal, "更新 / 重装", Btn::Soft, 100.0).clicked() {
                                upd = Some((it.full_name.clone(), it.name.clone()));
                            }
                        });
                    });
                    ui.label(reg(format!("安装包：{} · {}", it.asset, it.time), 11.5, pal.muted));
                });
            ui.add_space(4.0);
        }
        if let Some(x) = rm {
            self.komi_file.installed.retain(|i| !i.full_name.eq_ignore_ascii_case(&x));
            komi::save(&self.komi_file);
        }
        if let Some(p) = open_dir {
            let path = std::path::Path::new(&p);
            let dir = if path.is_dir() {
                path.to_path_buf()
            } else {
                path.parent().map(|x| x.to_path_buf()).unwrap_or_default()
            };
            if !dir.as_os_str().is_empty() {
                let _ = open::that(dir);
            }
        }
        if let Some(u) = open {
            util::open_url(&u);
        }
        if let Some((full, name)) = upd {
            self.komi_install(ctx, &full, &name, false);
        }
    }

    // ------------------------------------------------------------------ YunX（内嵌）
    fn yunx_view(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette) {
        let pal = pal.clone();
        let plats = yunx::account_platforms();
        if self.yunx_tab == 1 {
            if let YunxUi::Drive(d) = self.yunx_state.clone() {
                // 顶部工具区固定、仅文件列表滚动，由 yunx_drive_view 自己拆分布局
                self.yunx_drive_view(ctx, ui, &pal, d);
            } else {
                // 顶部「云盘账号」标题与刷新栏固定、仅平台卡片列表滚动，由 yunx_accounts_view 自己拆分布局
                self.yunx_accounts_view(ctx, ui, &pal, &plats);
            }
            return;
        }
        ScrollArea::vertical().auto_shrink([false; 2]).id_salt("yunx_scroll").show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            // 剪贴板建议条（移植 YunX ResolveScreen 的 ClipboardSuggestCard）
            let mut suggest_paste = false;
            let mut suggest_ignore = false;
            if let Some(t) = self.clipboard_suggest.clone() {
                let p = yunx::detect(&t);
                let vlink = video::detect_link(&t);
                let title = match &vlink {
                    Some(vl) => video::suggest_title(vl),
                    None => yunx::clipboard_suggest_title(&p.platform),
                };
                let mut sub = vlink
                    .as_ref()
                    .map(|v| v.url.clone())
                    .unwrap_or_else(|| p.url.clone());
                if !p.passcode.is_empty() {
                    sub.push_str(" · 提取码 ");
                    sub.push_str(&p.passcode);
                }
                settings_card(ui, &pal, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(bold(title, 13.5, pal.text));
                            ui.label(reg("是否粘贴到解析框并开始解析？", 12.0, pal.text2));
                            if !sub.is_empty() {
                                ui.label(mono(shorten(&sub, 64), 11.0, pal.muted));
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(ui, &pal, "粘贴并解析", Btn::Primary).clicked() {
                                suggest_paste = true;
                            }
                            if button(ui, &pal, "忽略", Btn::Ghost).clicked() {
                                suggest_ignore = true;
                            }
                        });
                    });
                });
            }
            if suggest_paste {
                if let Some(t) = self.clipboard_suggest.take() {
                    self.yunx_input = t;
                    self.yunx_start(ctx);
                }
            }
            if suggest_ignore {
                if let Some(t) = self.clipboard_suggest.take() {
                    crate::clipboard::set_ignored(&t);
                    self.clipboard_ignored = t;
                }
            }
            section_title(ui, &pal, "粘贴分享文本或直链");
            settings_card(ui, &pal, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.yunx_input)
                        .desired_rows(3)
                        .hint_text(hint("例如：https://pan.quark.cn/s/xxxx 提取码：abcd\n或：https://www.bilibili.com/video/BV... / 抖音 / 快手 / 小红书 / 微博 / AcFun / Pixiv 分享链接", &pal))
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if button(ui, &pal, "解析", Btn::Primary).clicked() {
                        self.yunx_start(ctx);
                    }
                    if button(ui, &pal, "清空", Btn::Ghost).clicked() {
                        self.yunx_input.clear();
                        self.yunx_state = YunxUi::Idle;
                        self.yunx_ctx = None;
                        self.video_rx = None;
                    }
                    {
                        let faved = self.yunx_is_fav(&self.yunx_input);
                        let label = if faved { "★ 已收藏" } else { "★ 收藏" };
                        if button(ui, &pal, label, if faved { Btn::Ghost } else { Btn::Soft }).clicked() {
                            let inp = self.yunx_input.clone();
                            self.yunx_toggle_fav(&inp, "");
                        }
                    }
                });
            });

            match self.yunx_state.clone() {
                YunxUi::Idle => {}
                YunxUi::Parsing(msg) => {
                    ui.horizontal(|ui| {
                        pill(ui, "解析中", pal.sky_bg, pal.sky);
                        ui.label(reg(msg, 12.5, pal.muted));
                    });
                }
                YunxUi::Error(e) => {
                    let url = yunx::detect(&self.yunx_input).url;
                    settings_card(ui, &pal, |ui| {
                        ui.label(bold("无法解析", 14.0, pal.danger));
                        ui.add(egui::Label::new(reg(e.clone(), 12.0, pal.text2)).wrap());
                        ui.horizontal(|ui| {
                            if url.starts_with("http") && button(ui, &pal, "打开链接 ↗", Btn::Ghost).clicked() {
                                util::open_url(&url);
                            }
                        });
                    });
                }
                YunxUi::Direct { url } => {
                    settings_card(ui, &pal, |ui| {
                        ui.horizontal(|ui| {
                            let (bg, fg) = pal.chip[1];
                            pill(ui, "直链 / GitHub", bg, fg);
                            ui.label(mono(shorten(&url, 78), 12.0, pal.text));
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(reg("保存文件名：", 12.0, pal.muted));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.yunx_filename)
                                    .desired_width(340.0)
                                    .font(FontId::new(12.5, FontFamily::Monospace)),
                            );
                        });
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            if button(ui, &pal, "开始下载", Btn::Primary).clicked() {
                                let name = self.yunx_filename.clone();
                                self.yunx_submit_download(&name, &url);
                            }
                            let faved = self.yunx_favs.iter().any(|f| f.url == url);
                            let fav_label = if faved { "★ 已收藏" } else { "★ 收藏" };
                            if button(ui, &pal, fav_label, if faved { Btn::Ghost } else { Btn::Soft }).clicked() {
                                let inp = url.clone();
                                let t = self.yunx_filename.clone();
                                self.yunx_toggle_fav(&inp, &t);
                            }
                            ui.label(reg(format!("保存到 {}", util::short_path(&self.settings.yunx_root(), 48)), 11.5, pal.muted));
                        });
                    });
                }
                YunxUi::Video(v) => {
                    let mut dl_idx: Option<usize> = None;
                    let mut dl_all = false;
                    let mut open_u = false;
                    settings_card(ui, &pal, |ui| {
                        // 顶行只放平台、类型、作者与数量等短信息，长标题不在这里撑开
                        ui.horizontal(|ui| {
                            let (bg, fg) = pal.chip[4];
                            pill(ui, v.platform.label(), bg, fg);
                            pill(
                                ui,
                                if v.medias.iter().all(|m| m.kind == video::MediaKind::Image) { "图文" } else { "视频" },
                                pal.accent_bg,
                                pal.accent,
                            );
                            if !v.author.is_empty() {
                                ui.add(egui::Label::new(reg(shorten(&v.author, 32), 12.0, pal.text2)).truncate());
                            }
                            ui.label(reg(format!("共 {} 项", v.medias.len()), 12.0, pal.muted));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(reg(format!("保存到 {}", util::short_path(&self.settings.yunx_root(), 32)), 11.5, pal.muted));
                            });
                        });
                        ui.add_space(8.0);
                        // 下载操作与媒体列表置顶
                        ui.horizontal(|ui| {
                            if v.medias.len() > 1 && button(ui, &pal, "全部下载", Btn::Primary).clicked() {
                                dl_all = true;
                            }
                            if button(ui, &pal, "打开原链接 ↗", Btn::Ghost).clicked() {
                                open_u = true;
                            }
                            ui.label(reg("下载任务可在右侧任务队列查看进度", 11.0, pal.muted));
                        });
                        ui.add_space(6.0);
                        for (i, m) in v.medias.iter().enumerate() {
                            egui::Frame::new()
                                .fill(pal.panel_hover)
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let is_img = m.kind == video::MediaKind::Image;
                                        pill(
                                            ui,
                                            if is_img { "图片" } else if m.is_hls { "HLS" } else { "视频" },
                                            if is_img { pal.sky_bg } else { pal.accent_bg },
                                            if is_img { pal.sky } else { pal.accent },
                                        );
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            ui.set_max_width((ui.available_width() - 78.0).max(80.0));
                                            ui.add(
                                                egui::Label::new(bold(shorten(&m.file_name, 40), 12.5, pal.text))
                                                    .truncate(),
                                            );
                                            let mut meta = m.quality.clone();
                                            if m.size > 0 {
                                                meta.push_str(&format!(" · {}", util::fmt_bytes(m.size as u64)));
                                            }
                                            ui.add(egui::Label::new(reg(meta, 11.5, pal.muted)).truncate());
                                        });
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if button_w(ui, &pal, "下载", Btn::Primary, 64.0).clicked() {
                                                dl_idx = Some(i);
                                            }
                                        });
                                    });
                                });
                            ui.add_space(4.0);
                        }

                        // 长文案放在下载列表下方限高滚动框内，不再把下载按钮推出视野
                        let mut full_text = v.title.trim().to_string();
                        if !v.text.is_empty() && v.text != v.title && !full_text.contains(v.text.trim()) {
                            if !full_text.is_empty() { full_text.push('\n'); }
                            full_text.push_str(v.text.trim());
                        }
                        if !full_text.is_empty() {
                            ui.add_space(6.0);
                            egui::Frame::new()
                                .fill(pal.bg)
                                .stroke(Stroke::new(1.0, pal.border))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ScrollArea::vertical()
                                        .id_salt("yunx_video_caption_scroll")
                                        .max_height(110.0)
                                        .show(ui, |ui| {
                                            ui.add(egui::Label::new(reg(full_text, 12.0, pal.text2)).wrap());
                                        });
                                });
                        }
                        if !v.notice.is_empty() {
                            ui.add_space(4.0);
                            ui.add(egui::Label::new(reg(shorten(&v.notice, 80), 11.5, pal.warn)).truncate());
                        }
                    });
                    if open_u {
                        util::open_url(&v.url);
                    }
                    if let Some(i) = dl_idx {
                        if let Some(m) = v.medias.get(i) {
                            self.video_submit_media(m);
                        }
                    }
                    if dl_all {
                        for m in &v.medias {
                            self.video_submit_media(m);
                        }
                    }
                }
                YunxUi::Share(s) => {
                    self.yunx_share_view(ctx, ui, &pal, s);
                }
                YunxUi::Drive(d) => {
                    self.yunx_drive_view(ctx, ui, &pal, d);
                }
            }
            // 我的收藏
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(bold("我的收藏", 14.0, pal.text));
                pill(ui, &format!("{}", self.yunx_favs.len()), pal.accent_bg, pal.accent);
            });
            ui.add_space(2.0);
            if self.yunx_favs.is_empty() {
                pill(ui, "暂无收藏", pal.panel_hover, pal.muted);
            } else {
                let favs = self.yunx_favs.clone();
                let mut remove_idx: Option<usize> = None;
                let mut reparse: Option<String> = None;
                let mut open_u: Option<String> = None;
                for (i, f) in favs.iter().enumerate() {
                    settings_card(ui, &pal, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(bold(format!("★ {}", f.title), 13.0, pal.text)).truncate());
                            let (bg, fg) = pal.chip[0];
                            pill(ui, &f.platform, bg, fg);
                            if !f.passcode.is_empty() {
                                pill(ui, &format!("提取码 {}", f.passcode), pal.warn_bg, pal.warn);
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if button_w(ui, &pal, "删除", Btn::Ghost, 56.0).clicked() {
                                    remove_idx = Some(i);
                                }
                                if button_w(ui, &pal, "打开 ↗", Btn::Ghost, 68.0).clicked() {
                                    open_u = Some(f.url.clone());
                                }
                                if button_w(ui, &pal, "解析", Btn::Primary, 64.0).clicked() {
                                    let inp = if f.passcode.is_empty() {
                                        f.url.clone()
                                    } else {
                                        format!("{}\n提取码：{}", f.url, f.passcode)
                                    };
                                    reparse = Some(inp);
                                }
                            });
                        });
                        ui.add(
                            egui::Label::new(mono(shorten(&f.url, 88), 11.0, pal.muted))
                                .truncate()
                                .sense(Sense::click()),
                        );
                        ui.label(reg(format!("收藏于 {}", f.time), 11.0, pal.muted));
                    });
                    ui.add_space(4.0);
                }
                if let Some(i) = remove_idx {
                    if i < self.yunx_favs.len() {
                        self.yunx_favs.remove(i);
                        yunx::save_favs(&self.yunx_favs);
                        self.toast("已从收藏移除", ToastKind::Info);
                    }
                }
                if let Some(u) = open_u {
                    util::open_url(&u);
                }
                if let Some(inp) = reparse {
                    self.yunx_input = inp;
                    self.yunx_start(ctx);
                }
            }
        });
    }

    // ------------------------------------------------------------------ 环境配置
    fn env_view(&mut self, ui: &mut Ui, pal: &Palette) {
        let pal = pal.clone();
        let env: Vec<EnvStatus> = self.scan.as_ref().map(|s| s.env.clone()).unwrap_or_default();
        let items: Vec<EnvItem> = self.base.env_items.clone();
        ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let pending = env.iter().filter(|e| !e.ok).count();
            ui.horizontal(|ui| {
                ui.label(bold(format!("环境变量体检（{} 项）", env.len()), 16.0, pal.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if pending > 0 {
                        let b = egui::Button::new(reg(format!("一键修复全部 ({})", pending), 13.0, pal.accent_text))
                            .fill(pal.accent)
                            .corner_radius(CornerRadius::same(6))
                            .min_size(Vec2::new(0.0, 32.0));
                        if ui.add(b).clicked() {
                            let items2 = items.clone();
                            self.jobs.submit(
                                "修复全部环境变量",
                                format!("写入 {} 项待修复配置", pending),
                                Payload::Env { items: items2, only: None },
                                None,
                            );
                            self.jobs_open = true;
                        }
                    }
                });
            });

            if env.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(reg(if self.scanning { "正在扫描环境…" } else { "暂无环境检查项" }, 13.0, pal.muted));
                });
                return;
            }

            for (i, st) in env.iter().enumerate() {
                let item = items.iter().find(|x| x.id == st.id).cloned();
                let (chip_bg, chip_fg) = pal.chip[i % 8];
                egui::Frame::new()
                    .fill(pal.panel)
                    .stroke(Stroke::new(1.0, if st.ok { pal.border } else { pal.border_strong }))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(16))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            cat_chip(ui, &cat_char(&st.name), chip_bg, chip_fg, 34.0);
                            ui.vertical(|ui| {
                                ui.label(bold(st.name.clone(), 16.0, pal.text));
                                ui.horizontal(|ui| {
                                    ui.label(reg("对应软件：", 11.5, pal.muted));
                                    if st.tool_installed {
                                        pill(ui, &format!("{} 已安装", st.tool_name), pal.ok_bg, pal.ok);
                                    } else {
                                        pill(ui, &format!("{} 未安装", st.tool_name), pal.sky_bg, pal.sky);
                                    }
                                });
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if !st.ok && item.is_some() {
                                    if button(ui, &pal, "一键修复", Btn::Primary).clicked() {
                                        let it = item.clone().unwrap();
                                        let only: HashSet<String> = [it.id.clone()].into_iter().collect();
                                        let it2 = it.clone();
                                        self.jobs.submit(
                                            format!("修复 {}", it.name),
                                            it.id.clone(),
                                            Payload::Env { items: vec![it2], only: Some(only) },
                                            None,
                                        );
                                        self.jobs_open = true;
                                    }
                                }
                                if st.ok {
                                    pill(ui, "已就绪", pal.ok_bg, pal.ok);
                                } else {
                                    let n_bad = st.vars.iter().filter(|v| !v.ok).count() + st.paths.iter().filter(|p| !p.ok).count();
                                    pill(ui, &format!("待修复 {} 项", n_bad), pal.warn_bg, pal.warn);
                                }
                            });
                        });
                        if !st.note.is_empty() {
                            ui.add_space(2.0);
                            ui.label(reg(st.note.clone(), 12.0, pal.muted));
                        }
                        ui.add_space(6.0);
                        // 变量清单
                        for v in &st.vars {
                            egui::Frame::new()
                                .fill(pal.panel_hover)
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(mono(v.name.clone(), 12.5, pal.text));
                                        ui.label(reg("期望", 11.0, pal.muted));
                                        ui.label(mono(v.expect.clone(), 11.5, pal.text2));
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if v.ok {
                                                pill(ui, "已设置", pal.ok_bg, pal.ok);
                                            } else if v.actual.is_empty() {
                                                pill(ui, "缺失", pal.danger_bg, pal.danger);
                                            } else {
                                                pill(ui, "值不一致", pal.warn_bg, pal.warn);
                                            }
                                        });
                                    });
                                    if !v.ok && !v.actual.is_empty() {
                                        ui.label(mono(format!("当前值: {}", v.actual), 11.0, pal.muted));
                                    }
                                });
                            ui.add_space(4.0);
                        }
                        for p in &st.paths {
                            egui::Frame::new()
                                .fill(pal.panel_hover)
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(reg("PATH", 11.0, pal.muted));
                                        ui.label(mono(p.raw.clone(), 12.0, pal.text));
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if p.ok {
                                                pill(ui, "已在 PATH", pal.ok_bg, pal.ok);
                                            } else {
                                                pill(ui, "未加入 PATH", pal.warn_bg, pal.warn);
                                            }
                                        });
                                    });
                                    if p.expanded != p.raw {
                                        ui.label(mono(format!("展开为 {}", p.expanded), 11.0, pal.muted));
                                    }
                                });
                            ui.add_space(4.0);
                        }
                    });
                ui.add_space(8.0);
            }
            ui.add_space(10.0);
        });
    }

    // ------------------------------------------------------------------ 任务队列
    fn jobs_panel(&mut self, ctx: &egui::Context) {
        if !self.jobs_open {
            return;
        }
        let pal = self.pal.clone();
        let jobs: Vec<Arc<Job>> = {
            let l = self.jobs.list.lock().unwrap();
            l.iter().rev().cloned().collect()
        };
        let running = self.jobs.running_count();
        let paused = self.jobs.paused_count();
        let anim = ((ctx.input(|i| i.time) as f32) * 0.6).fract();
        let any_finished = jobs.iter().any(|j| j.status().is_finished());
        let mut acts: Vec<(Arc<Job>, JobAct)> = Vec::new();
        let mut open_dl_dir = false;
        let mut do_pause_all = false;
        let mut do_resume_all = false;
        let mut do_clear_done = false;
        egui::SidePanel::right("jobs_panel")
            .resizable(true)
            .default_width(410.0)
            .width_range(330.0..=600.0)
            .frame(
                egui::Frame::new()
                    .fill(pal.sidebar)
                    .inner_margin(Margin::symmetric(14, 14))
                    .stroke(Stroke::new(1.0, pal.border)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(bold("任务队列", 16.0, pal.text));
                    if running > 0 {
                        pill(ui, &format!("{} 进行中", running), pal.accent_bg, pal.accent);
                    }
                    if paused > 0 {
                        pill(ui, &format!("{} 已暂停", paused), pal.warn_bg, pal.warn);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(egui::Button::new(reg("收起", 12.0, pal.muted)).frame(false)).clicked() {
                            self.jobs_open = false;
                        }
                    });
                });
                ui.label(reg(format!("并发上限 {} · 下载线程 {}", self.settings.concurrency, self.settings.threads), 11.5, pal.muted));
                // 全局操作条：打开下载目录 / 全部暂停 / 全部开始 / 清空已完成
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    if job_btn(ui, &pal, "打开下载目录", Btn::Soft, true)
                        .on_hover_text("在资源管理器中打开下载存放目录")
                        .clicked()
                    {
                        open_dl_dir = true;
                    }
                    if job_btn(ui, &pal, "全部暂停", Btn::Warn, running > 0)
                        .on_hover_text("暂停所有排队中 / 进行中的任务（下载进度会保留）")
                        .clicked()
                    {
                        do_pause_all = true;
                    }
                    if job_btn(ui, &pal, "全部开始", Btn::Primary, paused > 0)
                        .on_hover_text("继续所有已暂停的任务（下载从断点续传）")
                        .clicked()
                    {
                        do_resume_all = true;
                    }
                    if job_btn(ui, &pal, "清空已完成", Btn::Ghost, any_finished)
                        .on_hover_text("只移除已完成 / 失败 / 已取消的任务记录，不删除已下载的文件")
                        .clicked()
                    {
                        do_clear_done = true;
                    }
                });
                ui.add_space(6.0);
                if jobs.is_empty() {
                    ui.add_space(20.0);
                    ui.label(reg("暂无任务", 12.5, pal.muted));
                    return;
                }
                let focus_now = Instant::now();
                let focus_id = match self.jobs_focus {
                    Some((id, until)) if focus_now < until => Some(id),
                    _ => {
                        if self.jobs_focus.is_some() {
                            self.jobs_focus = None;
                        }
                        None
                    }
                };
                let mut focus_scrolled = self.jobs_focus_scrolled;
                ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                    for job in &jobs {
                        let st = job.status();
                        let focused = focus_id == Some(job.id);
                        let is_upload_job = job.is_upload();
                        let pausing = st == JobStatus::Running && job.pause_requested();
                        let dot = match st {
                            JobStatus::Queued => pal.muted,
                            JobStatus::Running => pal.accent,
                            JobStatus::Paused => pal.warn,
                            JobStatus::Done => pal.ok,
                            JobStatus::Failed => pal.danger,
                            JobStatus::Cancelled => pal.muted,
                        };
                        let out_path = job.out_path();
                        let p_total = job.progress.as_ref().map(|p| p.total.load(Ordering::Relaxed)).unwrap_or(0);
                        // 右上角状态（进行中 / 暂停下载带百分比，完成后显示「已完成」）
                        let run_word = if is_upload_job { "上传中" } else { "下载中" };
                        let status_badge: (String, Color32) = match st {
                            JobStatus::Queued => ("排队中".into(), pal.muted),
                            JobStatus::Running
                                if job
                                    .progress
                                    .as_ref()
                                    .map(|p| p.is_merging())
                                    .unwrap_or(false) =>
                            {
                                let pct = job.progress.as_ref().map(|p| p.merge_pct()).unwrap_or(0);
                                (format!("合并中 {}%", pct), pal.accent)
                            }
                            JobStatus::Running if p_total > 0 => job
                                .progress
                                .as_ref()
                                .map(|p| (format!("{} {}%", run_word, p.percent()), pal.accent))
                                .unwrap_or_else(|| (run_word.into(), pal.accent)),
                            JobStatus::Running => ("进行中".into(), pal.accent),
                            JobStatus::Paused if p_total > 0 => job
                                .progress
                                .as_ref()
                                .map(|p| (format!("已暂停 {}%", p.percent()), pal.warn))
                                .unwrap_or_else(|| ("已暂停".into(), pal.warn)),
                            JobStatus::Paused => ("已暂停".into(), pal.warn),
                            JobStatus::Done => ("已完成".into(), pal.ok),
                            JobStatus::Failed => ("失败".into(), pal.danger),
                            JobStatus::Cancelled => ("已取消".into(), pal.muted),
                        };
                        let card_resp = egui::Frame::new()
                            .fill(if focused { pal.warn_bg } else { pal.panel })
                            .stroke(if focused { Stroke::new(1.5, pal.warn) } else { Stroke::new(1.0, pal.border) })
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.horizontal(|ui| {
                                    let (r, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
                                    ui.painter().circle_filled(r.center(), 4.5, dot);
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(bold(status_badge.0.clone(), 12.5, status_badge.1));
                                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                            let title_resp = ui.add(
                                                egui::Label::new(bold(job.title.clone(), 14.0, pal.text))
                                                    .truncate(),
                                            );
                                            let hover = match &out_path {
                                                Some(p) => format!("{}\n保存到：{}", job.title, p.display()),
                                                None => job.title.clone(),
                                            };
                                            title_resp.on_hover_text(hover);
                                        });
                                    });
                                });
                                // 固定三行：① 标题 + 右上角状态 ② 进度 / 结果信息 ③ 仅按钮并撑满整行
                                // 旧版本落盘 / 旧任务里可能还留着原始 HTTP/JSON 错误，展示前统一再转成可读中文
                                let mut summ = job.summary.lock().unwrap().clone();
                                if st == JobStatus::Failed {
                                    summ = drive::beautify_drive_error(summ);
                                }
                                let mut show_bar = false;
                                let mut bar_frac = 0.0f32;
                                let mut bar_col = pal.accent;
                                let mut bar_anim = false;
                                let mut bar_detail = String::new();
                                let mut plain_detail: Option<String> = None;
                                if let Some(p) = &job.progress {
                                    let total = p_total;
                                    let done = p.done.load(Ordering::Relaxed);
                                    if st == JobStatus::Running && p.is_merging() {
                                        // DASH 合轨阶段：进度条显示合轨百分比，而不是停在 100% 像卡死
                                        show_bar = true;
                                        bar_frac = p.merge_pct() as f32 / 100.0;
                                        bar_detail = format!("正在合并音视频 {}%", p.merge_pct());
                                    } else if st == JobStatus::Done {
                                        // 下载完成：去掉进度条，只显示文件大小和平均下载速度
                                        let size = if total > 0 { done.min(total) } else { done };
                                        if size > 0 {
                                            let el = job
                                                .elapsed()
                                                .map(|d| d.as_secs_f64())
                                                .unwrap_or(0.0)
                                                .max(0.05);
                                            plain_detail = Some(format!(
                                                "{} · 平均 {}",
                                                util::fmt_bytes(size),
                                                util::fmt_speed(size as f64 / el)
                                            ));
                                        }
                                    } else if matches!(
                                        st,
                                        JobStatus::Running
                                            | JobStatus::Paused
                                            | JobStatus::Failed
                                            | JobStatus::Cancelled
                                    ) {
                                        bar_frac = p.fraction();
                                        bar_col = match st {
                                            JobStatus::Running => pal.accent,
                                            JobStatus::Paused => pal.warn,
                                            JobStatus::Done => pal.ok,
                                            JobStatus::Failed => pal.danger,
                                            _ => pal.muted,
                                        };
                                        if total > 0 {
                                            show_bar = true;
                                            if st == JobStatus::Failed && !summ.is_empty() {
                                                bar_detail = summ.clone();
                                            } else {
                                                let mut parts = vec![format!(
                                                    "{} / {}",
                                                    util::fmt_bytes(done.min(total)),
                                                    util::fmt_bytes(total)
                                                )];
                                                if st == JobStatus::Running {
                                                    let sp = p.speed();
                                                    if sp >= 1.0 {
                                                        parts.push(util::fmt_speed(sp));
                                                    }
                                                    if let Some(sec) = p.eta_secs() {
                                                        if sec > 0 {
                                                            parts.push(format!("剩余 {}", fmt_duration(sec)));
                                                        }
                                                    }
                                                }
                                                bar_detail = parts.join(" · ");
                                            }
                                        } else if st == JobStatus::Running {
                                            show_bar = true;
                                            bar_anim = true;
                                            if done > 0 {
                                                bar_detail = util::fmt_bytes(done);
                                            }
                                            let m = p.msg();
                                            if !m.is_empty() {
                                                bar_detail = if bar_detail.is_empty() {
                                                    m
                                                } else {
                                                    format!("{} · {}", bar_detail, m)
                                                };
                                            }
                                        }
                                    }
                                } else if st == JobStatus::Running {
                                    show_bar = true;
                                    bar_anim = true;
                                    let el = job.elapsed().unwrap_or_default().as_secs();
                                    bar_detail = format!("已运行 {}", fmt_duration(el));
                                }
                                if st == JobStatus::Done && plain_detail.is_none() {
                                    if let Some(el) = job.elapsed() {
                                        plain_detail = Some(format!("已运行 {}", fmt_duration(el.as_secs())));
                                    }
                                }
                                if st == JobStatus::Queued && plain_detail.is_none() && !show_bar {
                                    plain_detail = Some(format!("并发上限 {}", self.settings.concurrency));
                                }
                                let info = if st == JobStatus::Failed {
                                    summ.clone()
                                } else {
                                    plain_detail.clone().unwrap_or_default()
                                };
                                let info_col = if st == JobStatus::Failed { pal.danger } else { pal.text2 };
                                let log_vec: Vec<String> = job
                                    .logs
                                    .lock()
                                    .unwrap()
                                    .iter()
                                    .map(|l| drive::beautify_drive_error(l.clone()))
                                    .collect();
                                let log_id = egui::Id::new(("joblog_toggle", job.id));
                                let log_open = ui.memory(|m| m.data.get_temp::<bool>(log_id)).unwrap_or(false);
                                let log_count = log_vec.len();

                                // 收集底部按钮，按可用宽度等分撑满整行
                                let mut btns: Vec<(String, Btn, bool, String, u8)> = Vec::new();
                                match st {
                                    JobStatus::Queued | JobStatus::Running => {
                                        btns.push((
                                            if pausing { "暂停中…" } else { "暂停" }.into(),
                                            Btn::Warn,
                                            !pausing,
                                            if pausing { "正在暂停，等待当前分片结束".into() } else { "暂停任务".into() },
                                            2,
                                        ));
                                        btns.push(("取消".into(), Btn::Danger, true, "取消任务".into(), 1));
                                    }
                                    JobStatus::Paused => {
                                        btns.push((
                                            "继续".into(),
                                            Btn::Primary,
                                            true,
                                            if is_upload_job { "重新上传".into() } else { "从断点继续下载".into() },
                                            4,
                                        ));
                                        btns.push(("删除".into(), Btn::Danger, true, "删除任务".into(), 3));
                                    }
                                    JobStatus::Done => {
                                        if let Some(p) = &out_path {
                                            if p.is_file() {
                                                // 本机软件更新任务下载的是安装包：静默安装完成后仍保留「安装」入口，
                                                // 方便用户手动运行安装包（重新安装 / 修复，或静默安装未生效时手动装）
                                                let (label, hover) = if job.is_app_update() {
                                                    ("安装", "运行下载好的安装程序（手动安装 / 修复）")
                                                } else {
                                                    ("打开", "用默认程序打开下载好的文件")
                                                };
                                                btns.push((label.into(), Btn::Primary, true, hover.into(), 6));
                                            }
                                            if p.parent().map(|d| d.exists()).unwrap_or(false) {
                                                btns.push(("目录".into(), Btn::Soft, true, "打开所在目录".into(), 5));
                                            }
                                        }
                                        btns.push(("删除".into(), Btn::Danger, true, "删除任务".into(), 3));
                                    }
                                    JobStatus::Failed | JobStatus::Cancelled => {
                                        btns.push((
                                            "重试".into(),
                                            Btn::Primary,
                                            true,
                                            if is_upload_job {
                                                "重新上传".into()
                                            } else {
                                                "重新执行（下载类任务从断点续传）".into()
                                            },
                                            4,
                                        ));
                                        btns.push(("删除".into(), Btn::Danger, true, "删除任务".into(), 3));
                                    }
                                }
                                btns.push((format!("日志({})", log_count), Btn::Ghost, true, "展开 / 收起日志".into(), 0));

                                let n = btns.len() as f32;
                                let gap = 6.0;
                                let total_w = ui.available_width();
                                let btn_w = ((total_w - gap * (n - 1.0)) / n).max(40.0);
                                let mut draw_actions = |ui: &mut Ui, acts: &mut Vec<(Arc<Job>, JobAct)>| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    for (label, kind, enabled, hover, code) in btns {
                                        let resp = job_btn_fill(ui, &pal, &label, kind, enabled, btn_w)
                                            .on_hover_text(hover);
                                        if resp.clicked() {
                                            match code {
                                                0 => ui.memory_mut(|m| m.data.insert_temp(log_id, !log_open)),
                                                1 => acts.push((job.clone(), JobAct::Cancel)),
                                                2 => acts.push((job.clone(), JobAct::Pause)),
                                                3 => acts.push((job.clone(), JobAct::Remove)),
                                                4 => acts.push((job.clone(), JobAct::Resume)),
                                                5 => acts.push((job.clone(), JobAct::OpenDir)),
                                                6 => acts.push((job.clone(), JobAct::Open)),
                                                _ => {}
                                            }
                                        }
                                    }
                                };
                                if show_bar {
                                    // 进度条单独占一整行（撑满宽度），进度文字显示在进度条下方
                                    ui.add_space(4.0);
                                    let bar_w = ui.available_width();
                                    if bar_anim {
                                        job_progress_bar(ui, &pal, 0.0, bar_w, bar_col, Some(anim));
                                    } else {
                                        job_progress_bar(ui, &pal, bar_frac, bar_w, bar_col, None);
                                    }
                                    ui.add_space(4.0);
                                    if bar_detail.is_empty() {
                                        ui.allocate_space(Vec2::new(ui.available_width(), 16.0));
                                    } else {
                                        let r = ui.add(
                                            egui::Label::new(reg(bar_detail.clone(), 10.5, pal.text2)).truncate(),
                                        );
                                        if st == JobStatus::Failed && !summ.is_empty() {
                                            r.on_hover_text(summ.clone());
                                        }
                                    }
                                } else {
                                    // 第二行：结果 / 错误 / 并发信息；无信息时也占一行，保证卡片始终三行
                                    ui.add_space(4.0);
                                    if info.is_empty() {
                                        ui.allocate_space(Vec2::new(ui.available_width(), 16.0));
                                    } else {
                                        let r = ui.add(
                                            egui::Label::new(reg(info.clone(), 10.5, info_col)).truncate(),
                                        );
                                        if st == JobStatus::Failed && !summ.is_empty() {
                                            r.on_hover_text(summ.clone());
                                        }
                                    }
                                }
                                // 第三行：仅操作按钮，等宽撑满卡片宽度
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.set_width(ui.available_width());
                                    draw_actions(ui, &mut acts);
                                });
                                if log_open {
                                    ui.add_space(4.0);
                                    ScrollArea::vertical()
                                        .max_height(180.0)
                                        .stick_to_bottom(true)
                                        .id_salt(("jobscroll", job.id))
                                        .show(ui, |ui| {
                                            egui::Frame::new()
                                                .fill(pal.input_bg)
                                                .corner_radius(CornerRadius::same(8))
                                                .inner_margin(Margin::same(8))
                                                .show(ui, |ui| {
                                                    ui.set_width(ui.available_width());
                                                    for l in &log_vec {
                                                        ui.add(egui::Label::new(mono(l.clone(), 11.0, pal.text2)));
                                                    }
                                                });
                                        });
                                }
                            });
                        if focused && !focus_scrolled {
                            ui.scroll_to_rect(card_resp.response.rect, Some(Align::Center));
                            focus_scrolled = true;
                        }
                        ui.add_space(6.0);
                    }
                });
                self.jobs_focus_scrolled = focus_scrolled;
                if let Some((_, until)) = self.jobs_focus {
                    ctx.request_repaint_after(until.saturating_duration_since(Instant::now()));
                }
            });
        if open_dl_dir {
            if let Err(e) = util::open_download_dir() {
                self.toast(e, ToastKind::Err);
            }
        }
        if do_pause_all {
            // 汇总提示已说明结果，被它覆盖的任务不再逐条弹出「已暂停：xxx」
            let ids: Vec<u64> = self
                .jobs
                .list
                .lock()
                .unwrap()
                .iter()
                .filter(|j| matches!(j.status(), JobStatus::Queued | JobStatus::Running))
                .map(|j| j.id)
                .collect();
            let n = self.jobs.pause_all();
            self.quiet_pause_ids.extend(ids);
            if n > 0 {
                self.toast(format!("已暂停 {} 个任务", n), ToastKind::Info);
            }
        }
        if do_resume_all {
            let n = self.jobs.resume_all();
            self.toast(format!("已开始 {} 个任务", n), ToastKind::Info);
        }
        if do_clear_done {
            self.jobs.clear_finished();
        }
        for (job, act) in acts {
            let title = job.title.clone();
            match act {
                JobAct::Pause => {
                    // 暂停结果统一由任务事件提示（排队中立即提示，进行中在 worker 收尾后提示），这里不再重复弹
                    self.jobs.pause(&job);
                }
                JobAct::Resume => {
                    if self.jobs.resume(&job) {
                        self.toast(format!("已开始：{}", title), ToastKind::Info);
                    } else {
                        self.toast("任务正在收尾，请稍后再试", ToastKind::Warn);
                    }
                }
                JobAct::Cancel => {
                    self.jobs.cancel(&job);
                }
                JobAct::Open => match job.out_path() {
                    Some(p) => {
                        if let Err(e) = open::that(&p) {
                            self.toast(format!("无法打开文件：{}", e), ToastKind::Err);
                        }
                    }
                    None => self.toast("找不到该任务对应的文件", ToastKind::Warn),
                },
                JobAct::OpenDir => match job.out_path() {
                    Some(p) => {
                        if !util::reveal_in_explorer(&p) {
                            self.toast("无法打开所在目录", ToastKind::Err);
                        }
                    }
                    None => self.toast("找不到该任务对应的文件位置", ToastKind::Warn),
                },
                JobAct::Remove => {
                    let has_file = job.out_path().map(|p| p.exists()).unwrap_or(false);
                    if has_file {
                        // 有对应文件：弹确认框让用户选「仅移除记录 / 删除记录和文件」
                        self.jobs_del_confirm = Some(job);
                    } else {
                        self.jobs.remove(&job, false);
                        self.toast(format!("已删除任务记录：{}", title), ToastKind::Info);
                    }
                }
            }
        }
    }

    /// 删除任务的确认弹窗：带下载文件的任务可选仅移除记录或连同文件一起删除
    fn job_delete_modal(&mut self, ctx: &egui::Context) {
        let Some(job) = self.jobs_del_confirm.clone() else {
            return;
        };
        let pal = self.pal.clone();
        let path = job.out_path();
        let file_exists = path.as_ref().map(|p| p.is_file()).unwrap_or(false);
        let mut action = 0u8; // 1 = 仅移除记录，2 = 连同文件一起删除，3 = 取消
        egui::Modal::new(egui::Id::new("job_delete_confirm")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(bold("删除任务", 16.0, pal.text));
            ui.add_space(6.0);
            ui.label(reg(format!("任务：{}", job.title), 12.5, pal.text2));
            if let Some(p) = &path {
                ui.label(reg(format!("文件：{}", util::short_path(p, 54)), 11.5, pal.muted));
                if file_exists {
                    ui.add_space(2.0);
                    ui.label(reg("是否同时删除已下载的文件？未下载完的文件删掉后无法断点续传。", 12.0, pal.muted));
                }
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if file_exists {
                    if button_w(ui, &pal, "删除记录和文件", Btn::Soft, 132.0).clicked() {
                        action = 2;
                    }
                }
                if button_w(ui, &pal, if file_exists { "仅移除记录" } else { "删除" }, Btn::Soft, 110.0).clicked() {
                    action = 1;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button_w(ui, &pal, "取消", Btn::Ghost, 76.0).clicked() {
                        action = 3;
                    }
                });
            });
        });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            action = 3;
        }
        match action {
            1 => {
                self.jobs.remove(&job, false);
                self.toast(format!("已删除任务记录：{}", job.title), ToastKind::Info);
                self.jobs_del_confirm = None;
            }
            2 => {
                self.jobs.remove(&job, true);
                self.toast(format!("已删除任务及文件：{}", job.title), ToastKind::Info);
                self.jobs_del_confirm = None;
            }
            3 => {
                self.jobs_del_confirm = None;
            }
            _ => {}
        }
    }

    /// 重复下载拦截弹窗：同一文件已在任务队列时让用户选
    /// 重复下载拦截弹窗：同一文件已在任务队列时让用户选主操作（打开文件 / 查看进度 / 继续下载 / 重新下载）、
    /// 「跳至任务（定位本文件）」「取消」；主操作本身就是定位任务（进行中 / 排队中）时不再显示重复的「跳至任务」。
    fn job_dup_modal(&mut self, ctx: &egui::Context) {
        let Some(job) = self.jobs_dup.clone() else {
            return;
        };
        let pal = self.pal.clone();
        let st = job.status();
        let path = job.out_path();
        let file_exists = path.as_ref().map(|p| p.is_file()).unwrap_or(false);
        // 已完成 / 失败 / 已取消，但文件已经不在本地 → 主按钮「重新下载」
        let file_missing = !file_exists && matches!(st, JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled);
        let open_file = !file_missing && st == JobStatus::Done;
        let locate_only = !file_missing && matches!(st, JobStatus::Queued | JobStatus::Running);
        let primary_label = if file_missing {
            "重新下载"
        } else if open_file {
            "打开文件"
        } else if locate_only {
            "查看进度"
        } else {
            "继续下载"
        };
        let status_text = match st {
            JobStatus::Queued => "排队中",
            JobStatus::Running => "正在下载",
            JobStatus::Paused => "已暂停",
            JobStatus::Done => "已完成",
            JobStatus::Failed => "下载失败",
            JobStatus::Cancelled => "已取消",
        };
        let sub = job.subtitle.clone();
        let mut action = 0u8; // 1 = 主按钮（打开文件 / 查看进度 / 继续下载 / 重新下载），2 = 跳至任务，3 = 取消
        egui::Modal::new(egui::Id::new("job_dup_confirm")).show(ctx, |ui| {
            ui.set_width(430.0);
            ui.label(bold(if file_missing { "文件已不在本地" } else { "该文件已在任务中" }, 16.0, pal.text));
            ui.add_space(6.0);
            ui.label(reg(format!("任务：{}", job.title), 12.5, pal.text2));
            if let Some(p) = &path {
                ui.label(reg(format!("文件：{}", util::short_path(p, 56)), 11.5, pal.muted));
            }
            let st_line = if sub.is_empty() {
                format!("状态：{}", status_text)
            } else {
                format!("状态：{} · {}", status_text, sub)
            };
            ui.label(reg(st_line, 11.5, pal.muted));
            ui.add_space(4.0);
            let hint = if file_missing {
                "任务记录还在，但任务里的文件已不在本地，可以重新下载。"
            } else if open_file {
                "该文件已下载完成，可直接打开文件或跳至任务查看。"
            } else if locate_only {
                "该文件正在下载，可查看任务进度。"
            } else if st == JobStatus::Paused {
                "该文件已暂停下载，可继续下载或跳至任务查看进度。"
            } else {
                "该文件已在任务列表中，可继续下载（重试）或跳至任务。"
            };
            ui.label(reg(hint, 11.5, pal.muted));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if button_w(ui, &pal, primary_label, Btn::Primary, 104.0).clicked() {
                    action = 1;
                }
                if !locate_only && button_w(ui, &pal, "跳至任务（定位本文件）", Btn::Soft, 176.0).clicked() {
                    action = 2;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button_w(ui, &pal, "取消", Btn::Ghost, 76.0).clicked() {
                        action = 3;
                    }
                });
            });
        });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            action = 3;
        }
        let focus_until = Instant::now() + std::time::Duration::from_secs(4);
        match action {
            1 => {
                if file_missing {
                    if let Some(new_job) = self.jobs.redownload(&job) {
                        let nid = new_job.id;
                        self.jobs_dup = None;
                        self.toast(format!("已重新开始下载：{}", job.title), ToastKind::Info);
                        self.jobs_open = true;
                        self.jobs_focus = Some((nid, focus_until));
                        self.jobs_focus_scrolled = false;
                    } else {
                        self.jobs_dup = None;
                        self.toast("该任务没有可重新下载的来源", ToastKind::Warn);
                    }
                } else if open_file {
                    self.jobs_dup = None;
                    match job.out_path() {
                        Some(p) => {
                            if let Err(e) = open::that(&p) {
                                self.toast(format!("无法打开文件：{}", e), ToastKind::Err);
                            }
                        }
                        None => self.toast("找不到该任务对应的文件", ToastKind::Warn),
                    }
                } else if matches!(st, JobStatus::Paused | JobStatus::Failed | JobStatus::Cancelled) {
                    if self.jobs.resume(&job) {
                        self.jobs_dup = None;
                        if st == JobStatus::Paused {
                            self.toast(format!("已继续下载：{}", job.title), ToastKind::Info);
                        } else {
                            self.toast(format!("已重新开始下载：{}", job.title), ToastKind::Info);
                        }
                        self.jobs_open = true;
                        self.jobs_focus = Some((job.id, focus_until));
                        self.jobs_focus_scrolled = false;
                    } else {
                        self.jobs_dup = None;
                        self.toast("任务正在收尾，请稍后再试", ToastKind::Warn);
                    }
                } else {
                    // 进行中 / 排队中：主按钮「查看进度」即定位到对应任务
                    self.jobs_dup = None;
                    self.jobs_open = true;
                    self.jobs_focus = Some((job.id, focus_until));
                    self.jobs_focus_scrolled = false;
                }
            }
            2 => {
                self.jobs_dup = None;
                self.jobs_open = true;
                self.jobs_focus = Some((job.id, focus_until));
                self.jobs_focus_scrolled = false;
            }
            3 => {
                self.jobs_dup = None;
            }
            _ => {}
        }
    }

    /// 卸载确认弹窗：确认后才真正执行卸载（所有已安装条目的「卸载」按钮都先走这里）
    fn uninstall_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(e) = self.uninstall_confirm.clone() else {
            return;
        };
        let pal = self.pal.clone();
        let mut action = 0u8; // 1 = 确认卸载，2 = 取消
        egui::Modal::new(egui::Id::new("uninstall_confirm")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(bold("确认卸载", 16.0, pal.text));
            ui.add_space(6.0);
            ui.label(reg(format!("确定要从本机卸载「{}」吗？", e.name), 12.5, pal.text2));
            ui.add_space(4.0);
            let how = if self.settings.task_uninstall {
                if !e.winget.is_empty() {
                    format!(
                        "任务卸载已开启：将用 winget uninstall {} 执行；失败时自动改用注册表或安装目录里的卸载程序。",
                        e.winget
                    )
                } else if let Some(cmd) = self.uninstall_cmd_of(&e) {
                    format!("任务卸载已开启：将运行卸载命令 {}", cmd)
                } else {
                    "任务卸载已开启，但没有可用的卸载方式。".to_string()
                }
            } else if let Some(cmd) = self.uninstall_cmd_of(&e) {
                format!("将交给 Windows 系统卸载：{}", cmd)
            } else {
                "未找到该软件的系统卸载入口，将打开 Windows「安装的应用 / 应用和功能」页面，由你在系统界面中卸载。".to_string()
            };
            ui.label(reg(how, 11.5, pal.muted));
            let note = if self.settings.task_uninstall {
                "卸载任务会出现在任务日志中，完成后自动重新扫描。"
            } else {
                "卸载由系统卸载向导完成（可能需要管理员授权），本应用不会在后台执行卸载；系统卸载程序退出后会自动重新扫描。"
            };
            ui.label(reg(note, 11.5, pal.muted));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if button_w(ui, &pal, "确认卸载", Btn::Danger, 104.0).clicked() {
                    action = 1;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button_w(ui, &pal, "取消", Btn::Ghost, 76.0).clicked() {
                        action = 2;
                    }
                });
            });
        });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            action = 2;
        }
        match action {
            1 => {
                self.uninstall_confirm = None;
                self.start_uninstall(&e);
            }
            2 => {
                self.uninstall_confirm = None;
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------ 新增 / 编辑条目
    fn open_add(&mut self) {
        let keep = if self.categories.iter().any(|c| c.id == self.add.category) {
            self.add.category.clone()
        } else {
            self.categories.first().map(|c| c.id.clone()).unwrap_or_default()
        };
        self.edit_id = None;
        self.add = AddForm::default();
        self.add.category = keep;
        self.add_open = true;
    }

    fn open_edit(&mut self, e: &Entry) {
        self.add = AddForm {
            name: e.name.clone(),
            category: e.category.clone(),
            new_cat: String::new(),
            winget: e.winget.clone(),
            cmd: e.install_cmd.clone(),
            github: e.github.clone(),
            gh_asset: e.gh_asset.clone(),
            download: e.download.clone(),
            path: e.path.join("; "),
            desc: e.desc.clone(),
            match_re: e.match_re.clone(),
            install_after: false,
            optional: e.optional,
            error: None,
        };
        self.edit_id = Some(e.id.clone());
        self.relink_form_entry = None;
        self.relink_form_msg = None;
        self.add_open = true;
    }

    fn close_entry_form(&mut self) {
        let keep = self.add.category.clone();
        self.add_open = false;
        self.edit_id = None;
        self.relink_form_entry = None;
        self.relink_form_msg = None;
        self.add = AddForm::default();
        if self.categories.iter().any(|c| c.id == keep) {
            self.add.category = keep;
        } else if let Some(c) = self.categories.first() {
            self.add.category = c.id.clone();
        }
    }

    fn add_modal(&mut self, ctx: &egui::Context) {
        let pal = self.pal.clone();
        let cats = self.categories.clone();
        let editing = self.edit_id.clone();
        let origin = editing
            .as_ref()
            .and_then(|id| self.entries.iter().find(|e| &e.id == id).cloned());
        let is_base = editing
            .as_ref()
            .map(|id| self.base.entries.iter().any(|b| &b.id == id))
            .unwrap_or(false);
        let is_auto = origin.as_ref().map(|e| e.auto).unwrap_or(false);
        let already_override = origin.as_ref().map(|e| e.custom && is_base).unwrap_or(false);
        let (title, subtitle): (&str, String) = match (&editing, &origin) {
            (None, _) => ("新增条目", "添加到「本机软件」清单，支持一键安装、更新与已安装检测".into()),
            (Some(_), Some(e)) if e.auto => ("编辑条目", "自动发现条目 · 修改保存在本地，重新扫描不会覆盖".into()),
            (Some(_), Some(_)) if is_base && already_override => {
                ("编辑条目", "内置条目 · 当前为本地修改版本，保存后更新修改，可随时「还原」为默认".into())
            }
            (Some(_), Some(_)) if is_base => ("编辑条目", "内置条目 · 保存后生成本地修改副本，可随时「还原」为默认".into()),
            (Some(_), Some(_)) => ("编辑条目", "自定义条目 · 修改保存在本地".into()),
            (Some(_), None) => ("编辑条目", "条目已不存在，可能已被删除".into()),
        };
        let mut submit = false;
        let mut cancel = false;
        let mut relink_clicked = false;

        let mr = egui::Modal::new(egui::Id::new("add_modal")).show(ctx, |ui| {
            ui.set_width(720.0);

            // ---------- 标题栏 ----------
            ui.horizontal(|ui| {
                let (bg, fg) = if editing.is_some() {
                    (pal.accent_bg, pal.accent)
                } else {
                    (pal.accent, pal.accent_text)
                };
                cat_chip(ui, if editing.is_some() { "编" } else { "＋" }, bg, fg, 38.0);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(bold(title, 20.0, pal.text));
                    ui.label(reg(subtitle.clone(), 12.0, pal.muted));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let b = egui::Button::new(bold("×", 18.0, pal.muted))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(6))
                        .min_size(Vec2::splat(30.0));
                    if ui.add(b).on_hover_text("关闭（不保存）").clicked() {
                        cancel = true;
                    }
                });
            });
            ui.add_space(12.0);

            // ---------- 表单区：三张分组卡片，固定高度滚动 ----------
            ScrollArea::vertical()
                .id_salt("add_form_scroll")
                .auto_shrink([false, false])
                .max_height(500.0)
                .show(ui, |ui| {
                    ui.set_width((ui.available_width() - 8.0).max(300.0));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 10.0;

                        form_section(ui, &pal, "1", "基本信息", "名称必填；分类决定条目在左侧导航中的归属", |ui| {
                            form_cols(ui, 12.0, 1, |ui, _, w| {
                                form_field(ui, &pal, "名称", true, w, &mut self.add.name, "例如：Cursor / 我的内部工具");
                            });
                            form_cols(ui, 12.0, 2, |ui, i, w| {
                                if i == 0 {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 4.0;
                                        form_label(ui, &pal, "分类", false);
                                        let cur_name = cats
                                            .iter()
                                            .find(|c| c.id == self.add.category)
                                            .map(|c| c.name.clone())
                                            .unwrap_or_else(|| "选择分类".into());
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(w, 34.0),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.set_width(w);
                                                egui::ComboBox::from_id_salt("add_cat")
                                                    .selected_text(reg(cur_name, 13.5, pal.text))
                                                    .width(w)
                                                    .show_ui(ui, |ui| {
                                                        for c in &cats {
                                                            ui.selectable_value(
                                                                &mut self.add.category,
                                                                c.id.clone(),
                                                                c.name.clone(),
                                                            );
                                                        }
                                                    });
                                            },
                                        );
                                    });
                                } else {
                                    form_field(ui, &pal, "或新建分类", false, w, &mut self.add.new_cat, "选填，填写后优先新建分类");
                                }
                            });
                            form_cols(ui, 12.0, 1, |ui, _, w| {
                                form_field(ui, &pal, "简介", false, w, &mut self.add.desc, "一句话说明用途，显示在软件卡片上");
                            });
                        });

                        form_section(
                            ui,
                            &pal,
                            "2",
                            "安装与下载",
                            "至少填写一项；安装时按 winget → 安装命令 → GitHub → 下载页 的顺序生效",
                            |ui| {
                                form_cols(ui, 12.0, 2, |ui, i, w| match i {
                                    0 => form_field(ui, &pal, "winget ID", false, w, &mut self.add.winget, "Anysphere.Cursor"),
                                    _ => form_field(ui, &pal, "安装命令", false, w, &mut self.add.cmd, "winget install --id …"),
                                });
                                form_cols(ui, 12.0, 2, |ui, i, w| match i {
                                    0 => form_field(ui, &pal, "GitHub 仓库", false, w, &mut self.add.github, "https://github.com/owner/repo"),
                                    _ => form_field(ui, &pal, "资产文件名正则", false, w, &mut self.add.gh_asset, "x64-setup\\.exe$"),
                                });
                                form_cols(ui, 12.0, 1, |ui, _, w| {
                                    form_field(ui, &pal, "下载页 / 官网", false, w, &mut self.add.download, "https://…");
                                });
                                if editing.is_some() {
                                    ui.horizontal(|ui| {
                                        let busy = origin
                                            .as_ref()
                                            .map(|e| self.relink_pending.contains(&e.id))
                                            .unwrap_or(false);
                                        let label = if busy { "查找中…" } else { "重新查找官网 / GitHub" };
                                        if !busy && button_w(ui, &pal, label, Btn::Ghost, 176.0).clicked() {
                                            relink_clicked = true;
                                        }
                                        if let Some(m) = self.relink_form_msg.clone() {
                                            ui.label(reg(m, 11.5, pal.muted));
                                        }
                                    });
                                }
                            },
                        );

                        form_section(
                            ui,
                            &pal,
                            "3",
                            "本机检测",
                            "命中任意一项即视为已安装；编辑内置条目时请保留下方的检测规则",
                            |ui| {
                                form_cols(ui, 12.0, 1, |ui, _, w| {
                                    form_field(ui, &pal, "检测路径（分号分隔）", false, w, &mut self.add.path, "C:\\Program Files\\MyApp");
                                });
                                form_cols(ui, 12.0, 1, |ui, _, w| {
                                    form_field(
                                        ui,
                                        &pal,
                                        "名称匹配正则",
                                        false,
                                        w,
                                        &mut self.add.match_re,
                                        "可选，如 ^Cursor\\b（匹配注册表 / winget 显示名）",
                                    );
                                });
                            },
                        );

                        if editing.is_none() {
                            egui::Frame::new()
                                .fill(pal.panel)
                                .stroke(Stroke::new(1.0, pal.border))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(14, 10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 2.0;
                                            ui.label(bold("保存后立即开始安装", 13.5, pal.text));
                                            ui.label(reg("保存后自动按安装方式把该条目加入任务队列", 11.5, pal.muted));
                                        });
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            toggle_switch(ui, &pal, &mut self.add.install_after);
                                        });
                                    });
                                });
                        }
                    });
                });

            ui.add_space(10.0);
            // ---------- 底部栏：左状态 / 行内校验错误，右操作按钮 ----------
            egui::Frame::new()
                .fill(pal.panel_hover)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if let Some(err) = self.add.error.clone() {
                            pill(ui, "无法保存", pal.danger_bg, pal.danger);
                            ui.label(reg(err, 12.0, pal.danger));
                        } else if let Some(id) = &editing {
                            let tag = if is_auto {
                                "自动发现条目"
                            } else if is_base && already_override {
                                "内置条目 · 已修改"
                            } else if is_base {
                                "内置条目"
                            } else {
                                "自定义条目"
                            };
                            pill(ui, tag, pal.accent_bg, pal.accent);
                            ui.label(mono(format!("ID {}", id), 11.5, pal.muted));
                        } else {
                            ui.label(reg("带 * 为必填；其余选填，但至少填写一种安装方式或检测路径", 11.5, pal.muted));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let save_label = if editing.is_some() { "保存修改" } else { "保存条目" };
                            if button_w(ui, &pal, save_label, Btn::Primary, 108.0).clicked() {
                                submit = true;
                            }
                            if button_w(ui, &pal, "取消", Btn::Ghost, 72.0).clicked() {
                                cancel = true;
                            }
                        });
                    });
                });
        });
        if mr.should_close() {
            cancel = true;
        }
        if cancel {
            self.close_entry_form();
        } else if submit {
            self.add.error = None;
            let res = if self.edit_id.is_some() { self.save_edit() } else { self.save_add() };
            if let Err(e) = res {
                self.add.error = Some(e);
            }
        }
        if relink_clicked {
            if let Some(id) = self.edit_id.clone() {
                if let Some(e) = self.entries.iter().find(|x| x.id == id).cloned() {
                    self.start_rediscover_links(ctx, &e, true);
                }
            }
        }
    }

    fn validate_form(f: &AddForm) -> Result<String, String> {
        let name = f.name.trim().to_string();
        if name.is_empty() {
            return Err("请填写名称".into());
        }
        let has_way = !f.winget.trim().is_empty()
            || !f.cmd.trim().is_empty()
            || !f.github.trim().is_empty()
            || !f.download.trim().is_empty()
            || !f.path.trim().is_empty()
            || !f.match_re.trim().is_empty();
        if !has_way {
            return Err("至少填写一种安装/下载方式或检测路径".into());
        }
        if !f.match_re.trim().is_empty() && regex::RegexBuilder::new(f.match_re.trim()).build().is_err() {
            return Err("名称匹配正则无效，请检查括号与转义".into());
        }
        Ok(name)
    }

    /// 解析表单分类：填写了「新建分类」则优先新建并返回新分类 id
    fn resolve_form_category(&mut self, f: &AddForm) -> String {
        let mut cat_id = f.category.clone();
        if !f.new_cat.trim().is_empty() {
            let cname = f.new_cat.trim().to_string();
            let cid = format!("cat-{}", util::now_secs());
            self.custom.categories.push(Category {
                id: cid.clone(),
                name: cname,
                icon: String::new(),
                desc: String::new(),
            });
            cat_id = cid;
        }
        if cat_id.is_empty() || !self.categories.iter().any(|c| c.id == cat_id) {
            if let Some(c) = self.categories.first() {
                cat_id = c.id.clone();
            }
        }
        cat_id
    }

    fn save_add(&mut self) -> Result<(), String> {
        let f = self.add.clone();
        let name = Self::validate_form(&f)?;
        let cat_id = self.resolve_form_category(&f);
        let mut id = format!("custom-{}", util::now_secs());
        while self.entries.iter().any(|e| e.id == id) {
            id.push('x');
        }
        let e = Entry {
            id,
            name,
            category: cat_id.clone(),
            desc: f.desc.trim().to_string(),
            winget: f.winget.trim().to_string(),
            download: f.download.trim().to_string(),
            match_re: f.match_re.trim().to_string(),
            path: f
                .path
                .split(';')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            optional: true,
            custom: true,
            auto: false,
            synced: false,
            github: f.github.trim().to_string(),
            gh_asset: f.gh_asset.trim().to_string(),
            snap: Snap::default(),
            install_cmd: f.cmd.trim().to_string(),
        };
        let install_after = f.install_after;
        self.custom.entries.push(e.clone());
        self.save_custom();
        self.rebuild_entries();
        self.close_entry_form();
        self.add.category = cat_id;
        self.toast(format!("已新增条目：{}", e.name), ToastKind::Ok);
        self.rescan_flag.store(true, Ordering::Relaxed);
        if install_after {
            self.submit_install(&e);
        }
        Ok(())
    }

    fn save_edit(&mut self) -> Result<(), String> {
        let Some(edit_id) = self.edit_id.clone() else {
            return self.save_add();
        };
        let f = self.add.clone();
        let name = Self::validate_form(&f)?;
        let orig = self
            .entries
            .iter()
            .find(|e| e.id == edit_id)
            .cloned()
            .ok_or_else(|| "条目不存在，可能已被删除".to_string())?;
        let cat_id = self.resolve_form_category(&f);
        let mut e = orig;
        e.name = name;
        e.category = cat_id;
        e.desc = f.desc.trim().to_string();
        e.winget = f.winget.trim().to_string();
        e.install_cmd = f.cmd.trim().to_string();
        e.github = f.github.trim().to_string();
        e.gh_asset = f.gh_asset.trim().to_string();
        e.download = f.download.trim().to_string();
        e.match_re = f.match_re.trim().to_string();
        e.path = f
            .path
            .split(';')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        e.optional = f.optional;
        e.custom = true;
        // 已有本地副本（自定义 / 自动发现 / 之前改过的内置条目）→ 原地更新；内置条目首次修改 → 追加覆盖副本
        if let Some(pos) = self.custom.entries.iter().position(|x| x.id == e.id) {
            self.custom.entries[pos] = e.clone();
        } else {
            self.custom.entries.push(e.clone());
        }
        self.save_custom();
        self.rebuild_entries();
        self.close_entry_form();
        self.toast(format!("已保存修改：{}", e.name), ToastKind::Ok);
        self.rescan_flag.store(true, Ordering::Relaxed);
        Ok(())
    }

// ------------------------------------------------------------------ 设置
    fn settings_modal(&mut self, ctx: &egui::Context) {
        let pal = self.pal.clone();
        let mut close_requested = false;

        egui::Modal::new(egui::Id::new("settings_modal")).show(ctx, |ui| {
            ui.set_width(760.0);

            // ---------- 标题栏 ----------
            ui.horizontal(|ui| {
                let (c0, c1) = pal.chip[0];
                cat_chip(ui, "设", c0, c1, 36.0);
                ui.add_space(2.0);
                ui.label(bold("设置", 20.0, pal.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let b = egui::Button::new(bold("×", 18.0, pal.muted))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(6))
                        .min_size(Vec2::splat(30.0));
                    if ui.add(b).on_hover_text("关闭（更改自动保存）").clicked() {
                        close_requested = true;
                    }
                });
            });
            ui.add_space(12.0);

            // ---------- 左侧导航 + 右侧内容 ----------
            let body_h = 560.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                egui::Frame::new()
                    .fill(pal.panel_hover)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(168.0);
                        ui.set_height(body_h - 16.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            let tabs: [(SettingsTab, &str, &str); 6] = [
                                (SettingsTab::Appearance, "外", "外观与行为"),
                                (SettingsTab::Download, "下", "下载与网络"),
                                (SettingsTab::Komi, "K", "Komi 商店"),
                                (SettingsTab::Repo, "新", "应用更新"),
                                (SettingsTab::Rescan, "扫", "本机扫描"),
                                (SettingsTab::Sync, "同", "同步与备份"),
                            ];
                            let has_new = self.update_state.newer().is_some();
                            for (tab, icon, title) in tabs {
                                let badge = if tab == SettingsTab::Repo && has_new { Some("新") } else { None };
                                if settings_tab_btn(ui, &pal, self.settings_tab == tab, icon, title, badge) {
                                    self.settings_tab = tab;
                                }
                            }
                            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                                ui.label(reg(format!("藏器 v{}", VERSION), 11.0, pal.muted));
                            });
                        });
                    });
                ui.add_space(14.0);
                let mut sa = ScrollArea::vertical()
                    .id_salt("settings_body")
                    .auto_shrink([false, false])
                    .max_height(body_h);
                if self.demo_scroll > 0.0 {
                    sa = sa.vertical_scroll_offset(self.demo_scroll);
                }
                sa.show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.vertical(|ui| {
                            ui.set_width((ui.available_width() - 8.0).max(200.0));
                            ui.spacing_mut().item_spacing.y = 9.0;
                            match self.settings_tab {
                                SettingsTab::Appearance => self.settings_tab_appearance(ctx, ui, &pal),
                                SettingsTab::Download => self.settings_tab_download(ui, &pal),
                                SettingsTab::Komi => self.settings_tab_komi(ui, &pal),
                                SettingsTab::Repo => self.settings_tab_repo(ctx, ui, &pal),
                                SettingsTab::Rescan => self.settings_tab_rescan(ui, &pal),
                                SettingsTab::Sync => self.settings_tab_sync(ctx, ui, &pal),
                            }
                        });
                    });
            });

            ui.add_space(12.0);
            // ---------- 底部栏 ----------
            egui::Frame::new()
                .fill(pal.panel_hover)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let dirty = self.settings.dirty;
                        if dirty {
                            pill(ui, "自动保存中…", pal.warn_bg, pal.warn);
                        } else {
                            pill(ui, "已自动保存", pal.ok_bg, pal.ok);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button_w(ui, &pal, "关闭", Btn::Primary, 88.0)
                                .on_hover_text("关闭设置（所有更改均已自动保存）")
                                .clicked()
                            {
                                close_requested = true;
                            }
                        });
                    });
                });
        });

        // 自动保存防抖：设置有改动时以最后一次改动起算停手 0.8 秒落盘；关闭窗口时立即冲刷未落盘改动
        let now = Instant::now();
        if self.settings.dirty {
            let sig = serde_json::to_string(&self.settings).unwrap_or_default();
            if self.settings_dirty_sig != sig {
                self.settings_dirty_sig = sig;
                self.settings_dirty_at = Some(now);
            }
        } else {
            self.settings_dirty_at = None;
        }
        let idle_due = self
            .settings_dirty_at
            .map(|t| now.duration_since(t) >= Duration::from_millis(800))
            .unwrap_or(false);
        if close_requested || idle_due {
            self.persist_settings_auto(ctx);
            if close_requested {
                self.settings_dirty_at = None;
                self.settings_open = false;
                self.refresh_theme(ctx);
            }
        }
        if self.settings.dirty || self.cfg_auto_sync_at.is_some() {
            // egui 无交互时会休眠，主动请求重绘保证防抖定时到点即触发
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    // ---------- 设置 · 页签：外观 ----------
    fn settings_tab_appearance(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette) {
        section_title(ui, pal, "主题外观");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let w = ((ui.available_width() - 20.0) / 3.0).max(140.0);
            let modes: [(&str, &str, &str, Option<Palette>); 3] = [
                ("light", "简洁白", "浅色 · 纯黑白 + 琥珀", Some(theme::light())),
                ("dark", "简洁黑", "深色 · 纯黑白 + 琥珀", Some(theme::dark())),
                ("system", "跟随系统", "随 Windows 自动切换", None),
            ];
            for (mode, title, sub, tp) in modes {
                let selected = self.settings.theme == mode;
                if theme_card(ui, pal, w, 118.0, title, sub, tp.as_ref(), selected) && !selected {
                    self.settings.theme = mode.to_string();
                    self.settings.dirty = true;
                    self.refresh_theme(ctx);
                }
            }
        });
        ui.add_space(8.0);
        section_title(ui, pal, "关闭窗口时");
        settings_card(ui, pal, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let cur = self.settings.close_action.clone();
                for (key, label) in [("ask", "每次询问"), ("minimize", "直接最小化到托盘"), ("exit", "直接退出程序")] {
                    if seg_button(ui, pal, label, cur == key, 150.0) && cur != key {
                        self.settings.close_action = key.into();
                        self.settings.dirty = true;
                    }
                }
            });
        });
        ui.add_space(8.0);
        section_title(ui, pal, "启动");
        settings_card(ui, pal, |ui| {
            if setting_row(
                ui,
                pal,
                "开机自启",
                "登录 Windows 后自动在后台启动（最小化到托盘）",
                |ui| toggle_switch(ui, pal, &mut self.settings.auto_start),
            ) {
                self.settings.dirty = true;
            }
        });
    }

    // ---------- 设置 · 页签：下载与加速 ----------
    fn settings_tab_download(&mut self, ui: &mut Ui, pal: &Palette) {
        section_title(ui, pal, "下载存放位置");
        settings_card(ui, pal, |ui| {
            let custom = !util::normalize_download_root(&self.settings.download_dir).is_empty();
            ui.horizontal(|ui| {
                ui.label(bold("存放根目录", 14.0, pal.text));
                if custom {
                    pill(ui, "自定义", pal.accent_bg, pal.accent);
                } else {
                    pill(ui, "默认", pal.panel_hover, pal.muted);
                }
                ui.label(reg("留空则使用系统「下载」目录", 11.5, pal.muted));
            });
            ui.add_space(3.0);
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.settings.download_dir)
                    .hint_text(hint("留空 = 默认；也可直接粘贴文件夹路径，如 D:\\Downloads", pal))
                    .desired_width(f32::INFINITY),
            );
            if edit.changed() {
                self.settings.dirty = true;
            }
            ui.add_space(3.0);
            let effective = util::effective_download_root(&self.settings.download_dir);
            let effective_txt = effective.display().to_string();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(reg("实际保存到", 12.0, pal.muted));
                ui.add(
                    egui::Label::new(mono(shorten(&effective_txt, 58), 12.0, pal.text2))
                        .sense(Sense::click())
                        .truncate(),
                )
                .on_hover_text(format!("{}\n（所有安装包与云析文件都保存在这里；云析在 SoftwareHub\\YunX）", effective_txt));
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if button_w(ui, pal, "更改位置…", Btn::Primary, 104.0)
                    .on_hover_text("打开系统文件夹选择框，选择新的下载存放目录")
                    .clicked()
                {
                    let start = {
                        let cur = util::normalize_download_root(&self.settings.download_dir);
                        if cur.is_empty() {
                            util::default_downloads_dir()
                        } else {
                            std::path::PathBuf::from(cur)
                        }
                    };
                    if let Some(p) = util::pick_folder(Some(&start), "选择下载存放位置") {
                        let picked = p.to_string_lossy().to_string();
                        if picked != self.settings.download_dir {
                            self.settings.download_dir = picked;
                            self.settings.dirty = true;
                        }
                    }
                }
                if button_w(ui, pal, "打开文件夹", Btn::Soft, 96.0)
                    .on_hover_text("在资源管理器中打开实际保存目录")
                    .clicked()
                {
                    let dir = util::effective_download_root(&self.settings.download_dir);
                    match std::fs::create_dir_all(&dir) {
                        Ok(_) => {
                            if open::that(&dir).is_err() {
                                self.toast(format!("无法打开文件夹：{}", dir.display()), ToastKind::Err);
                            }
                        }
                        Err(e) => self.toast(format!("无法创建文件夹：{}", e), ToastKind::Err),
                    }
                }
                if custom
                    && button_w(ui, pal, "恢复默认", Btn::Ghost, 88.0)
                        .on_hover_text("恢复为系统「下载」目录")
                        .clicked()
                {
                    self.settings.download_dir.clear();
                    self.settings.dirty = true;
                }
            });
            ui.add_space(4.0);
            if let Err(e) = util::validate_download_root(&self.settings.download_dir) {
                ui.label(reg(format!("路径暂不可用：{}（修正后自动保存生效）", e), 11.5, pal.warn));
            }
            ui.label(reg(
                "所有安装包、Komi 资产与云析文件都会保存到该目录下的 SoftwareHub 文件夹；修改后自动保存并生效。",
                11.5,
                pal.muted,
            ));
        });

        section_title(ui, pal, "任务与线程");
        settings_card(ui, pal, |ui| {
            if setting_row(
                ui,
                pal,
                "任务并发数",
                "1–8 个任务同时进行，超出排队等待",
                |ui| stepper(ui, pal, &mut self.settings.concurrency, 1, 8),
            ) {
                self.settings.dirty = true;
            }
            ui.separator();
            if setting_row(
                ui,
                pal,
                "下载线程数",
                "1–32 线程分片并发，失败自动换通道重试",
                |ui| stepper(ui, pal, &mut self.settings.threads, 1, 32),
            ) {
                self.settings.dirty = true;
            }
            ui.separator();
            if setting_row(
                ui,
                pal,
                "失败自动重试次数",
                "分块失败后自动重试（0–10 次，默认 4；保留进度可断点续传）",
                |ui| stepper(ui, pal, &mut self.settings.retry_count, 0, 10),
            ) {
                self.settings.dirty = true;
            }
            ui.separator();
            if setting_row(
                ui,
                pal,
                "下载速度限制",
                "MB/s，0 = 不限速（全部下载线程合计）；下载失败保留进度可断点续传",
                |ui| {
                    let c = stepper(ui, pal, &mut self.settings.speed_limit_mbps, 0, 100);
                    if self.settings.speed_limit_mbps == 0 {
                        pill(ui, "不限速", pal.panel_hover, pal.muted);
                    } else {
                        ui.label(reg("MB/s", 11.5, pal.muted));
                    }
                    c
                },
            ) {
                self.settings.dirty = true;
            }
            ui.separator();
            if setting_row(
                ui,
                pal,
                "下载时阻止电脑休眠",
                "下载期间阻止系统自动睡眠，任务结束后恢复",
                |ui| toggle_switch(ui, pal, &mut self.settings.keep_awake),
            ) {
                self.settings.dirty = true;
            }
            ui.separator();
            if setting_row(
                ui,
                pal,
                "剪贴板分享链接检测",
                "仅识别刚复制（1 分钟内）的网盘 / GitHub 链接；主窗口不在前台时在右下角弹窗提示，点「打开」自动解析",
                |ui| toggle_switch(ui, pal, &mut self.settings.clipboard_detect),
            ) {
                self.settings.dirty = true;
                if !self.settings.clipboard_detect {
                    self.clipboard_suggest = None;
                }
            }
        });

        section_title(ui, pal, "GitHub 镜像加速");
        settings_card(ui, pal, |ui| {
            if setting_row(
                ui,
                pal,
                "启用镜像加速",
                "仅 github.com，其他域名直连",
                |ui| toggle_switch(ui, pal, &mut self.settings.mirror_enabled),
            ) {
                self.settings.dirty = true;
            }
            ui.separator();
            if setting_row(
                ui,
                pal,
                "自动测速选最快通道",
                "下载前探测最快通道（≤4.5 秒）",
                |ui| toggle_switch(ui, pal, &mut self.settings.auto_mirror),
            ) {
                self.settings.dirty = true;
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(bold("镜像列表", 14.0, pal.text));
                pill(ui, &format!("{} 个", self.settings.mirrors.len()), pal.accent_bg, pal.accent);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let probing = matches!(self.probe_state, ProbeState::Running);
                    let label = if probing { "正在测速…" } else { "测速" };
                    if button_w(ui, pal, label, Btn::Primary, 84.0).clicked() && !probing {
                        let list: Vec<String> = self
                            .settings
                            .mirrors
                            .iter()
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        let (tx, rx) = channel();
                        self.probe_rx = Some(rx);
                        self.probe_state = ProbeState::Running;
                        std::thread::spawn(move || {
                            let res = download::probe_mirrors(&list);
                            let _ = tx.send(res);
                        });
                    }
                    if button_w(ui, pal, "恢复默认", Btn::Ghost, 84.0).clicked() {
                        self.settings.mirrors = DEFAULT_MIRRORS.iter().map(|s| s.to_string()).collect();
                        self.settings.dirty = true;
                    }
                    if button_w(ui, pal, "＋ 添加", Btn::Ghost, 84.0).clicked() {
                        self.settings.mirrors.push("https://".into());
                        self.settings.dirty = true;
                    }
                });
            });
            let mut remove_idx: Option<usize> = None;
            egui::Frame::new()
                .fill(pal.input_bg)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ScrollArea::vertical()
                        .id_salt("mirrors_list")
                        .max_height(160.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let row_w = ui.available_width();
                            for (i, m) in self.settings.mirrors.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.add_sized([22.0, DEL_BTN], egui::Label::new(reg(format!("{:02}", i + 1), 11.0, pal.muted)));
                                    if ui
                                        .add_sized(
                                            [row_w - 22.0 - DEL_BTN - 18.0, DEL_BTN],
                                            egui::TextEdit::singleline(m)
                                                .frame(false)
                                                .font(FontId::new(12.5, FontFamily::Monospace)),
                                        )
                                        .changed()
                                    {
                                        self.settings.dirty = true;
                                    }
                                    let del = egui::Button::new(bold("×", 16.0, pal.muted))
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(Vec2::splat(DEL_BTN));
                                    if ui.add(del).on_hover_text("删除该镜像").clicked() {
                                        remove_idx = Some(i);
                                    }
                                });
                            }
                        });
                });
            if let Some(i) = remove_idx {
                self.settings.mirrors.remove(i);
                self.settings.dirty = true;
            }
            match &self.probe_state {
                ProbeState::Done(res) => {
                    egui::Frame::new()
                        .fill(pal.panel_hover)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(bold("测速结果", 12.5, pal.text));
                            ui.add_space(2.0);
                            for p in res {
                                ui.horizontal(|ui| {
                                    if p.ok {
                                        pill(ui, "可用", pal.ok_bg, pal.ok);
                                    } else {
                                        pill(ui, "失败", pal.danger_bg, pal.danger);
                                    }
                                    ui.label(mono(shorten(&p.label, 46), 12.0, pal.text));
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if p.ok {
                                            ui.label(reg(util::fmt_speed(p.bps), 12.0, pal.accent));
                                            ui.add_sized([66.0, 18.0], egui::Label::new(bold(format!("{} ms", p.ms), 12.0, pal.text)).halign(Align::RIGHT));
                                        } else {
                                            ui.label(reg(shorten(&p.err, 40), 11.0, pal.muted));
                                        }
                                    });
                                });
                            }
                        });
                }
                ProbeState::Running => {
                    pill(ui, "测速中", pal.sky_bg, pal.sky);
                }
                ProbeState::Idle => {}
            }
        });
    }

    // ---------- 设置 · 页签：Komi 商店 ----------
    fn settings_tab_komi(&mut self, ui: &mut Ui, pal: &Palette) {
        section_title(ui, pal, "翻译");
        settings_card(ui, pal, |ui| {
            if setting_row(
                ui,
                pal,
                "自动翻译 Komi 简介",
                "仅自动翻译卡片与详情页的简介；Release 与 README 需在详情页手动点击翻译",
                |ui| toggle_switch(ui, pal, &mut self.settings.auto_translate_komi),
            ) {
                self.settings.dirty = true;
            }
            ui.add_space(6.0);
            let paused = self.komi_tr_paused();
            let note = if paused {
                format!("{}。恢复后自动继续；也可以提前重试。", self.komi_tr_paused_msg())
            } else {
                "使用 MyMemory 免费翻译接口（无需密钥）：每日免费额度有限，额度用完后自动暂停约 24 小时，不会反复弹失败提示；译文按原文缓存在本地（translate_cache.json），相同文字不再重复调用接口"
                    .to_string()
            };
            ui.horizontal_wrapped(|ui| {
                if paused {
                    pill(ui, "已暂停", pal.warn_bg, pal.warn);
                } else {
                    pill(ui, "MyMemory", pal.sky_bg, pal.sky);
                }
                ui.label(reg(note, 11.5, pal.muted));
                if paused && button_w(ui, pal, "立即重试", Btn::Soft, 78.0).clicked() {
                    self.komi_file.translate_paused_until = 0;
                    self.komi_tr_failed.clear();
                    self.komi_readme_tr_failed.clear();
                    self.komi_rel_tr_failed.clear();
                    self.komi_tr_pause_notified = false;
                    komi::save(&self.komi_file);
                }
            });
        });

        section_title(ui, pal, "GitHub 访问");
        settings_card(ui, pal, |ui| {
            let has = !self.settings.github_token.trim().is_empty();
            ui.label(reg(
                "可选。填写后 Star / 取消 Star、读取仓库信息走 GitHub 官方接口，配额更高、更稳定；不填也能用（匿名配额较低）。",
                11.5,
                pal.muted,
            ));
            ui.add_space(4.0);
            egui::CollapsingHeader::new(reg(
                format!("高级 · GitHub 令牌（{}）", if has { "已填写" } else { "可选，未填写" }),
                12.5,
                pal.text2,
            ))
            .id_salt("gh_token_collapse")
            .default_open(has)
            .show(ui, |ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.settings.github_token)
                        .password(true)
                        .hint_text(hint("github.com → Settings → Developer settings → Fine-grained tokens（无需任何权限）", &pal))
                        .desired_width(f32::INFINITY),
                );
                if r.changed() {
                    self.settings.dirty = true;
                }
            });
        });
    }

    // ---------- 设置 · 页签：应用更新 ----------
    fn demo_self_update_info() -> selfupdate::ReleaseInfo {
        selfupdate::ReleaseInfo {
            tag: "v9.9.9".into(),
            version: "9.9.9".into(),
            name: "藏器 v9.9.9".into(),
            body: "### 更新内容\n- 发现新版本提示支持点击直达更新页\n- 精简更新页排版与说明文案\n- 手动检查与自动检查统一在更新页展示结果".into(),
            html_url: selfupdate::releases_page_url(),
            published_at: "2026-12-31 10:00:00".into(),
            assets: vec![selfupdate::Asset {
                name: "Armory-Setup-9.9.9.exe".into(),
                url: "https://example.invalid/setup.exe".into(),
                size: 6_800_000,
            }],
            source: "演示数据".into(),
        }
    }

    fn settings_tab_repo(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette) {
        section_title(ui, pal, "应用更新");
        let checking = matches!(self.update_state, UpdateState::Checking);
        let newer_pkg: Option<(String, String, String)> = self.update_state.newer().and_then(|info| {
            selfupdate::pick_asset(&info.assets).map(|a| (a.url.clone(), a.name.clone(), info.version.clone()))
        });
        let mut download_self: Option<(String, String, String)> = None;
        let mut manual_check = false;

        settings_card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.horizontal(|ui| {
                    ui.label(bold(format!("当前版本 v{}", VERSION), 14.5, pal.text));
                    if checking {
                        ui.add_space(6.0);
                        ui.label(reg("检查中…", 12.0, pal.muted));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button_w(ui, pal, "发布页 ↗", Btn::Ghost, 84.0).clicked() {
                        util::open_url(&selfupdate::releases_page_url());
                    }
                    ui.add_enabled_ui(!checking, |ui| {
                        let lbl = if checking { "检查中…" } else { "检查更新" };
                        if button_w(ui, pal, lbl, Btn::Soft, 88.0).clicked() && !checking {
                            manual_check = true;
                        }
                    });
                    if newer_pkg.is_some() {
                        if button_w(ui, pal, "下载并安装", Btn::Primary, 104.0).clicked() {
                            download_self = newer_pkg.clone();
                        }
                    }
                });
            });

            let mut has_status = false;
            match &self.update_state {
                UpdateState::Idle => {}
                UpdateState::Checking => {}
                UpdateState::Done(Ok(info)) => {
                    has_status = true;
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(8.0);
                    if selfupdate::is_newer(&info.version, VERSION) {
                        ui.horizontal(|ui| {
                            pill(ui, "发现新版本", pal.warn_bg, pal.warn);
                            ui.label(bold(format!("v{}", info.version), 14.0, pal.text));
                        });
                        if newer_pkg.is_none() {
                            ui.label(reg("该版本暂无安装包，可点右上角「发布页」查看。", 11.5, pal.muted));
                        }
                        let notes = release_notes_of(&info.body);
                        ui.add_space(6.0);
                        if notes.trim().is_empty() {
                            ui.label(reg("暂无更新说明", 11.5, pal.muted));
                        } else {
                            let shown = md_preview(&notes);
                            ScrollArea::vertical()
                                .id_salt("settings_update_notes")
                                .max_height(190.0)
                                .show(ui, |ui| {
                                    ui.add(egui::Label::new(reg(shown, 12.0, pal.text2)).wrap());
                                });
                        }
                    } else {
                        ui.horizontal(|ui| {
                            pill(ui, "已是最新", pal.ok_bg, pal.ok);
                            ui.label(reg(format!("当前 v{} 已是最新版本", VERSION), 12.0, pal.text2));
                        });
                    }
                }
                UpdateState::Done(Err(e)) if e.contains("尚无") => {
                    has_status = true;
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        pill(ui, "已是最新", pal.ok_bg, pal.ok);
                        ui.label(reg(format!("当前 v{} 已是最新版本", VERSION), 12.0, pal.text2));
                    });
                }
                UpdateState::Done(Err(e)) => {
                    has_status = true;
                    ui.add_space(10.0);
                    ui.label(reg(format!("检查失败：{}", e), 12.0, pal.danger));
                }
            }
            let _ = has_status;

            ui.add_space(8.0);
            ui.separator();
            if setting_row(
                ui,
                pal,
                "自动检查更新",
                "启动时及每 6 小时检查，仅提示不下载",
                |ui| toggle_switch(ui, pal, &mut self.settings.auto_check_update),
            ) {
                self.settings.dirty = true;
            }
        });

        settings_card(ui, pal, |ui| {
            let has = !self.settings.gitee_token.trim().is_empty();
            egui::CollapsingHeader::new(reg(
                format!("Gitee 令牌（可选 · {}）", if has { "已填写" } else { "未填写" }),
                12.5,
                pal.text2,
            ))
            .id_salt("token_collapse")
            .default_open(false)
            .show(ui, |ui| {
                ui.label(reg("提高接口限额，不填也可正常检查更新", 11.5, pal.muted));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.settings.gitee_token)
                        .password(true)
                        .hint_text(hint("输入 Gitee 私人令牌", &pal))
                        .desired_width(f32::INFINITY),
                );
                if r.changed() {
                    self.settings.dirty = true;
                }
            });
        });

        if manual_check {
            self.start_update_check(ctx);
        }
        if let Some((url, name, ver)) = download_self {
            self.submit_url_download(&url, &name, &ver);
            self.settings_open = false;
            self.jobs_open = true;
        }
    }
    // ---------- 设置 · 页签：本机扫描 ----------
    fn settings_tab_rescan(&mut self, ui: &mut Ui, pal: &Palette) {
        section_title(ui, pal, "本机扫描与自动发现");
        settings_card(ui, pal, |ui| {
            if setting_row(
                ui,
                pal,
                "自动新增本机额外条目",
                "将 winget list 与注册表卸载项未收录的软件加入「自动发现」",
                |ui| toggle_switch(ui, pal, &mut self.settings.auto_discover),
            ) {
                self.settings.dirty = true;
            }
            ui.separator();
            if setting_row(
                ui,
                pal,
                "任务卸载",
                "关闭（默认）：卸载交给 Windows 系统卸载程序 / 系统「安装的应用」页面处理；开启：由本应用任务队列执行 winget 卸载（失败时自动改用注册表或安装目录里的卸载程序）",
                |ui| toggle_switch(ui, pal, &mut self.settings.task_uninstall),
            ) {
                self.settings.dirty = true;
            }
            ui.separator();
            let auto_n = self.custom.entries.iter().filter(|e| e.auto).count();
            let manual_n = self.custom.entries.iter().filter(|e| !e.auto).count();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(bold("已发现的条目", 14.0, pal.text));
                    ui.label(reg(
                        format!("自动发现 {} 条 · 手动新增 {} 条 · 已忽略 {} 条", auto_n, manual_n, self.custom.ignored.len()),
                        11.5,
                        pal.muted,
                    ));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button_w(ui, pal, "立即重新扫描", Btn::Soft, 104.0).clicked() {
                        self.trigger_scan();
                    }
                    if !self.custom.ignored.is_empty()
                        && button_w(ui, pal, &format!("恢复全部（{}）", self.custom.ignored.len()), Btn::Ghost, 112.0).clicked()
                    {
                        self.custom.ignored.clear();
                        self.save_custom();
                        self.rescan_flag.store(true, Ordering::Relaxed);
                        self.toast("已恢复被忽略的自动发现条目，正在重新扫描…", ToastKind::Info);
                    }
                });
            });
        });
    }

    // ---------- 设置 · 页签：同步与备份 ----------
    fn settings_tab_sync(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette) {
        let auto_apps = self.custom.entries.iter().filter(|e| e.auto).count();
        let ignored = self.custom.ignored.len();
        let komi_n = self.komi_file.favorites.len();
        let fav_n = self.yunx_favs.len();
        let cookie_n: usize = self.pan_login.accounts.values().map(|v| v.len()).sum();
        let secret_n = [
            !self.settings.github_token.trim().is_empty(),
            !self.settings.gitee_token.trim().is_empty(),
        ]
        .iter()
        .filter(|x| **x)
        .count();

        section_title(ui, pal, "同步与导出范围");
        settings_card(ui, pal, |ui| {
            for (name, n) in [
                ("本地发现的应用", auto_apps),
                ("忽略名单", ignored),
                ("Komi Store 收藏", komi_n),
                ("YunX 收藏", fav_n),
                ("Cookie 账号", cookie_n),
                ("GitHub / Gitee 密钥", secret_n),
            ] {
                ui.horizontal(|ui| {
                    let row_h = 24.0;
                    let avail = ui.available_width();
                    ui.allocate_ui_with_layout(
                        Vec2::new(avail - 56.0, row_h),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(bold(name, 13.5, pal.text));
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        pill(ui, &format!("{}", n), pal.accent_bg, pal.accent);
                    });
                });
                ui.add_space(2.0);
            }
        });

        section_title(ui, pal, "加密密码");
        settings_card(ui, pal, |ui| {
            if password_field_with_eye(
                ui,
                pal,
                &mut self.settings.sync_password,
                &mut self.sync_password_visible,
                "设置加密密码（导出与同步必填）",
            ) {
                self.settings.dirty = true;
            }
            ui.add_space(4.0);
            ui.label(reg("备份与同步均加密保存；其它设备需填写同一密码。", 11.0, pal.muted))
                .on_hover_text("密码仅保存在本机 settings.json；忘记密码将无法恢复备份或远端数据。已有目标更换密码前需清空目标目录。");
        });

        section_title(ui, pal, "导出 / 导入");
        settings_card(ui, pal, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if button_w(ui, pal, "导出到文件夹…", Btn::Primary, 126.0)
                    .on_hover_text("选择保存目录，导出上述数据的加密 JSON 备份（使用上方加密密码，文件名自动带时间戳）")
                    .clicked()
                {
                    if self.settings.sync_password.trim().is_empty() {
                        self.toast("请先在上方「加密密码」中设置密码，再导出备份", ToastKind::Err);
                    } else {
                        let start = {
                            let f = util::expand_vars(&self.settings.sync_folder.trim().trim_matches('"'));
                            if !f.is_empty() && std::path::Path::new(&f).exists() {
                                std::path::PathBuf::from(f)
                            } else {
                                util::downloads_dir()
                            }
                        };
                        if let Some(dir) = util::pick_folder(Some(&start), "选择备份导出文件夹") {
                            match sync::export_to_folder(&dir, &self.settings.sync_password) {
                                Ok(sum) => self.sync_notice = sum.summary(),
                                Err(e) => self.toast(format!("导出失败：{}", e), ToastKind::Err),
                            }
                        }
                    }
                }
                if button_w(ui, pal, "导入备份文件…", Btn::Soft, 126.0)
                    .on_hover_text("选择之前导出的加密 JSON 备份，用上方加密密码解密后与当前数据合并（新增缺失项，同一条目以备份内容为准）")
                    .clicked()
                {
                    if self.settings.sync_password.trim().is_empty() {
                        self.toast("请先在上方「加密密码」中填写导出该备份时使用的密码，再导入", ToastKind::Err);
                    } else {
                        let start = util::downloads_dir();
                        if let Some(file) = util::pick_file(Some(&start), "选择要导入的藏器备份文件") {
                            match sync::import_file(&file, &self.settings.sync_password) {
                                Ok(rep) => {
                                    self.reload_after_sync();
                                    self.sync_notice = rep.summary();
                                }
                                Err(e) => self.toast(format!("导入失败：{}", e), ToastKind::Err),
                            }
                        }
                    }
                }
                let cf = sync::conflicts_file();
                if cf.exists() && button_w(ui, pal, "查看冲突归档", Btn::Ghost, 106.0).clicked() {
                    let _ = open::that(&cf);
                }
            });
            if !self.sync_notice.is_empty() {
                ui.add_space(2.0);
                ui.add(egui::Label::new(reg(self.sync_notice.clone(), 12.0, pal.text2)).wrap());
            }
        });

        section_title(ui, pal, "同步目标");
        settings_card(ui, pal, |ui| {
            let cur = self.settings.sync_kind.to_ascii_lowercase();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (key, label, w) in [
                    ("folder", "文件夹 / 同步盘", 150.0),
                    ("webdav", "WebDAV", 96.0),
                    ("pan", "云盘", 76.0),
                ] {
                    if seg_button(ui, pal, label, cur == key, w) && cur != key {
                        self.settings.sync_kind = key.into();
                        if key == "pan" && self.settings.sync_pan_platform.trim().is_empty() {
                            // 默认选中已登录的首个支持云盘，否则夸克
                            self.settings.sync_pan_platform = sync::pan_sync_platforms()
                                .iter()
                                .find(|(k, _)| !self.pan_login.get(k).trim().is_empty())
                                .map(|(k, _)| (*k).to_string())
                                .unwrap_or_else(|| "quark".into());
                        }
                        self.settings.dirty = true;
                    }
                }
            });
            ui.add_space(6.0);
            if cur == "webdav" {
                ui.label(reg("WebDAV 地址", 12.0, pal.muted));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.settings.sync_webdav_url)
                        .hint_text(hint("https://dav.example.com/dav/ArmorySync", pal))
                        .desired_width(f32::INFINITY),
                );
                if r.changed() {
                    self.settings.dirty = true;
                }
                ui.add_space(4.0);
                ui.label(reg("账号", 12.0, pal.muted));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.settings.sync_webdav_user)
                        .hint_text(hint("WebDAV 用户名 / 邮箱", pal))
                        .desired_width(f32::INFINITY),
                );
                if r.changed() {
                    self.settings.dirty = true;
                }
                ui.add_space(4.0);
                ui.label(reg("应用密码", 12.0, pal.muted));
                if password_field_with_eye(
                    ui,
                    pal,
                    &mut self.settings.sync_webdav_pass,
                    &mut self.sync_webdav_pass_visible,
                    "WebDAV 应用密码",
                ) {
                    self.settings.dirty = true;
                }
            } else if cur == "pan" {
                let sel = self.settings.sync_pan_platform.to_ascii_lowercase();
                let sel_label = sync::pan_sync_platforms()
                    .iter()
                    .find(|(k, _)| *k == sel)
                    .map(|(_, l)| *l)
                    .unwrap_or("云盘");
                let sel_logged = !sel.is_empty() && !self.pan_login.get(&sel).trim().is_empty();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(reg("同步网盘", 12.0, pal.muted));
                    ui.label(reg(
                        if sel_logged { "已登录" } else { "未登录" },
                        11.0,
                        if sel_logged { pal.ok } else { pal.warn },
                    ))
                    .on_hover_text(format!(
                        "使用「账号」页中{}的主账号登录态；同步数据加密后存入该网盘的「{}」文件夹",
                        sel_label,
                        sync::pan_dir_name(&self.settings.sync_pan_dir)
                    ));
                });
                ui.add_space(2.0);
                // 下拉框：卡片样式一行（Logo + 网盘名 + 主账号/登录状态 + ▾），点击弹出平台卡片列表
                let dd_id = ui.id().with("pan_sync_picker");
                let dd = egui::Frame::new()
                    .fill(pal.input_bg)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width() - 24.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            pan_logo_chip(ui, self.pan_logos.get(sel.as_str()), sel_label, sel_logged, pal, 22.0);
                            ui.vertical(|ui| {
                                ui.label(bold(sel_label, 13.0, pal.text));
                                let (st, stc) = if sel_logged {
                                    let acct = pan_primary_display_name(&self.pan_login, &sel);
                                    (
                                        if acct.is_empty() { "已登录".to_string() } else { acct },
                                        pal.text2,
                                    )
                                } else {
                                    ("未登录".to_string(), pal.warn)
                                };
                                ui.label(reg(st, 11.0, stc));
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(reg("▾", 12.0, pal.muted));
                            });
                        });
                    })
                    .response
                    .interact(egui::Sense::click());
                if dd.clicked() {
                    ui.memory_mut(|m| m.toggle_popup(dd_id));
                }
                egui::containers::popup::popup_below_widget(
                    ui,
                    dd_id,
                    &dd,
                    egui::containers::popup::PopupCloseBehavior::CloseOnClickOutside,
                    |ui| {
                        ui.set_min_width(260.0);
                        for (key, label) in sync::pan_sync_platforms() {
                            let logged = !self.pan_login.get(*key).trim().is_empty();
                            let acct = if logged {
                                pan_primary_display_name(&self.pan_login, key)
                            } else {
                                String::new()
                            };
                            let selected = sel == *key;
                            let row = egui::Frame::new()
                                .fill(if selected { pal.accent_bg } else { Color32::TRANSPARENT })
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(8, 6))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        pan_logo_chip(ui, self.pan_logos.get(*key), label, logged, pal, 22.0);
                                        ui.vertical(|ui| {
                                            ui.label(bold(*label, 12.5, pal.text));
                                            let (s, c) = if logged {
                                                (
                                                    if acct.is_empty() { "已登录".to_string() } else { acct },
                                                    pal.text2,
                                                )
                                            } else {
                                                ("未登录".to_string(), pal.warn)
                                            };
                                            ui.label(reg(s, 10.5, c));
                                        });
                                        if selected {
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                ui.label(bold("✓", 13.0, pal.accent));
                                            });
                                        }
                                    });
                                })
                                .response
                                .interact(egui::Sense::click());
                            if row.clicked() && !selected {
                                self.settings.sync_pan_platform = (*key).to_string();
                                self.settings.dirty = true;
                                ui.ctx().memory_mut(|m| m.close_popup());
                            }
                        }
                    },
                );
                ui.add_space(6.0);
                ui.label(reg("同步文件夹", 12.0, pal.muted));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.settings.sync_pan_dir)
                        .hint_text(hint(sync::DEFAULT_PAN_DIR, pal))
                        .desired_width(f32::INFINITY),
                );
                if r.changed() {
                    self.settings.dirty = true;
                }
            } else {
                ui.label(reg("同步文件夹", 12.0, pal.muted));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.settings.sync_folder)
                            .hint_text(hint("例如 D:\\ArmorySync", pal))
                            .desired_width((ui.available_width() - 112.0).max(160.0)),
                    );
                    if r.changed() {
                        self.settings.dirty = true;
                    }
                    if button_w(ui, pal, "选择文件夹…", Btn::Soft, 104.0).clicked() {
                        let start = {
                            let f = util::expand_vars(&self.settings.sync_folder.trim().trim_matches('"'));
                            if !f.is_empty() && std::path::Path::new(&f).exists() {
                                std::path::PathBuf::from(f)
                            } else {
                                util::downloads_dir()
                            }
                        };
                        if let Some(p) = util::pick_folder(Some(&start), "选择同步文件夹") {
                            self.settings.sync_folder = p.to_string_lossy().to_string();
                            self.settings.dirty = true;
                        }
                    }
                });
            }
        });

        section_title(ui, pal, "同步");
        settings_card(ui, pal, |ui| {
            if setting_row(
                ui,
                pal,
                "自动同步",
                "启动后自动同步一次，修改同步配置后也会自动同步，之后每 10 分钟增量检查",
                |ui| toggle_switch(ui, pal, &mut self.settings.sync_auto),
            ) {
                self.settings.dirty = true;
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let busy = self.sync_busy;
                let label = if busy { "正在同步…" } else { "立即同步" };
                let b = ui.add_enabled_ui(!busy, |ui| button_w(ui, pal, label, Btn::Primary, 104.0)).inner;
                if b.clicked() {
                    self.start_sync(ctx);
                }
                let t = ui.add_enabled_ui(!busy, |ui| button_w(ui, pal, "测试连接", Btn::Soft, 96.0)).inner;
                if t.clicked() {
                    self.start_sync_test(ctx);
                }
                if busy {
                    pill(ui, "同步中", pal.sky_bg, pal.sky);
                }
            });
            ui.add_space(2.0);
            if !self.sync_run_notice.is_empty() {
                ui.add(egui::Label::new(reg(self.sync_run_notice.clone(), 12.0, pal.text2)).wrap());
                ui.add_space(2.0);
            }
            if self.sync_last_text.is_empty() {
                ui.label(reg("尚未同步", 11.5, pal.muted)).on_hover_text(
                    "同步内容：本地发现的应用与忽略名单、Komi Store 收藏、YunX 收藏、云盘 / 视频账号 Cookie。\n冲突时以远端为主，本机版本归档到 sync_conflicts.json；目标中的条目均加密保存。",
                );
            } else {
                ui.label(reg(self.sync_last_text.clone(), 11.5, pal.text2));
            }
        });
    }

    /// 后台同步：从磁盘读取本地数据 → 与目标对比 → 上传 / 下载 / 写回本地数据文件
    fn start_sync(&mut self, ctx: &egui::Context) {
        if self.sync_busy {
            return;
        }
        let cfg = sync::SyncConfig::from_settings(&self.settings);
        if let Err(e) = cfg.validate() {
            self.toast(format!("无法同步：{}", e), ToastKind::Err);
            return;
        }
        self.sync_busy = true;
        self.sync_run_notice.clear();
        let (tx, rx) = channel();
        self.sync_rx = Some(rx);
        let ui_ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = sync::sync_now(&cfg);
            let _ = tx.send((cfg, res));
            ui_ctx.request_repaint();
        });
    }

    fn start_sync_test(&mut self, ctx: &egui::Context) {
        if self.sync_busy {
            return;
        }
        let cfg = sync::SyncConfig::from_settings(&self.settings);
        if let Err(e) = cfg.validate() {
            self.toast(format!("无法测试连接：{}", e), ToastKind::Err);
            return;
        }
        self.sync_run_notice = "正在测试连接…".into();
        let (tx, rx) = channel();
        self.sync_test_rx = Some(rx);
        let ui_ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = sync::test_target(&cfg);
            let _ = tx.send((cfg, res));
            ui_ctx.request_repaint();
        });
    }

    /// 同步 / 导入后重新载入内存中的四类数据，并刷新界面依赖的状态
    fn reload_after_sync(&mut self) {
        if let Ok(s) = std::fs::read_to_string(util::appdata_dir().join("custom.json")) {
            if let Ok(c) = serde_json::from_str::<CustomFile>(&s) {
                self.custom = c;
                self.rebuild_entries();
            }
        }
        self.komi_file = komi::load();
        self.yunx_favs = yunx::load_favs();
        self.pan_login = yunx::load_login();
        // 同步 / 导入可能更新了 GitHub / Gitee 密钥：从磁盘重新读取令牌
        // （设置弹窗里有未保存修改时不覆盖，避免冲掉正在编辑的内容）
        if !self.settings.dirty {
            if let Ok(txt) = std::fs::read_to_string(util::appdata_dir().join("settings.json")) {
                if let Ok(s) = serde_json::from_str::<Settings>(&txt) {
                    self.settings.github_token = s.github_token;
                    self.settings.gitee_token = s.gitee_token;
                }
            }
        }
    }

    // ------------------------------------------------------------------ 发现新版本
    fn update_modal(&mut self, ctx: &egui::Context) {
        let pal = self.pal.clone();
        let Some(info) = self.update_state.newer().cloned() else {
            self.update_open = false;
            return;
        };
        let mut close = false;
        let mut download: Option<(String, String)> = None;
        egui::Modal::new(egui::Id::new("update_modal")).show(ctx, |ui| {
            ui.set_width(580.0);
            ui.horizontal(|ui| {
                ui.label(bold("发现新版本", 18.0, pal.text));
                ui.add_space(4.0);
                pill(ui, &format!("v{}", info.version), pal.accent_bg, pal.accent);
            });
            ui.add_space(4.0);
            ui.label(reg(format!("v{} → v{}", VERSION, info.version), 12.5, pal.muted));
            ui.add_space(10.0);
            let notes = release_notes_of(&info.body);
            if notes.trim().is_empty() {
                ui.label(reg("暂无更新说明", 12.0, pal.muted));
            } else {
                ui.label(bold("更新内容", 12.5, pal.text));
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(pal.panel_hover)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let shown = md_preview(&notes);
                        ScrollArea::vertical().max_height(230.0).id_salt("update_notes_scroll").show(ui, |ui| {
                            ui.add(egui::Label::new(reg(shown, 12.5, pal.text2)).wrap());
                        });
                    });
            }
            ui.add_space(8.0);
            match selfupdate::pick_asset(&info.assets) {
                Some(a) => {
                    egui::Frame::new()
                        .fill(pal.accent_bg)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(bold("安装向导", 12.0, pal.accent));
                                ui.label(mono(a.name.clone(), 12.0, pal.text));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if a.size > 0 {
                                        ui.label(reg(util::fmt_bytes(a.size), 11.5, pal.muted));
                                    }
                                });
                            });
                        });
                }
                None => {
                    ui.label(reg("该版本暂无安装包，可打开发布页查看。", 12.0, pal.warn));
                }
            }
            ui.add_space(10.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(a) = selfupdate::pick_asset(&info.assets) {
                        if button(ui, &pal, "立即下载并安装", Btn::Primary).clicked() {
                            download = Some((a.url.clone(), a.name.clone()));
                        }
                    }
                    if button(ui, &pal, "打开发布页 ↗", Btn::Soft).clicked() {
                        util::open_url(&info.html_url);
                    }
                    if button(ui, &pal, "稍后", Btn::Ghost).clicked() {
                        close = true;
                    }
                });
            });
        });
        if let Some((url, name)) = download {
            self.submit_url_download(&url, &name, &info.version);
            self.toast(format!("已加入下载队列：{} v{}", name, info.version), ToastKind::Info);
            self.update_open = false;
        } else if close {
            self.update_open = false;
        }
    }

// ------------------------------------------------------------------ Komi Store 详情
    /// 详情页顶部操作栏（返回 / 翻译 / 收藏 / Star / GitHub）：由 komi_view 画在滚动区之外，固定不随内容滚动
    fn komi_detail_toolbar(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette) {
        let Some((repo, _)) = self.komi_detail.clone() else {
            return;
        };
        ui.set_width(ui.available_width());
        let mut back = false;
        let mut open_gh = false;
        let mut do_translate = false;
        let mut do_star: Option<bool> = None;
        let mut do_fav_toggle = false;
        let mut open_settings_star = false;

        ui.horizontal(|ui| {
            if button_w(ui, pal, "← 返回列表", Btn::Ghost, 104.0).clicked() {
                back = true;
            }
            ui.label(reg(format!("{} / 仓库详情", self.workspace_brand()), 12.0, pal.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, pal, "GitHub ↗", Btn::Soft).clicked() {
                    open_gh = true;
                }
                // Star（需 GitHub 令牌）
                let starred = *self.komi_starred.get(&repo.full_name).unwrap_or(&false);
                let star_label = if self.komi_star_busy {
                    "Star 处理中…"
                } else if starred {
                    "★ 已 Star"
                } else {
                    "☆ Star"
                };
                if button(ui, pal, star_label, if starred { Btn::Soft } else { Btn::Ghost }).clicked()
                    && !self.komi_star_busy
                {
                    if self.settings.github_token.trim().is_empty() {
                        open_settings_star = true;
                    } else {
                        do_star = Some(!starred);
                    }
                }
                // 本地收藏
                let faved = self
                    .komi_file
                    .favorites
                    .iter()
                    .any(|r| r.full_name.eq_ignore_ascii_case(&repo.full_name));
                let fav_label = if faved { "★ 已收藏" } else { "☆ 收藏" };
                if button(ui, pal, fav_label, if faved { Btn::Soft } else { Btn::Ghost }).clicked() {
                    do_fav_toggle = true;
                }
                let has_tr = self.komi_file.translations.contains_key(&repo.full_name);
                let tr_busy = self.komi_tr_busy.contains(&repo.full_name) || self.komi_tr_queued.contains(&repo.full_name);
                let showing_tr = has_tr && !self.komi_orig.contains(&repo.full_name);
                let tl = if tr_busy {
                    "翻译中…"
                } else if showing_tr {
                    "显示原文"
                } else if has_tr {
                    "显示译文"
                } else {
                    "翻译简介"
                };
                if button(ui, pal, tl, Btn::Ghost).clicked() && !tr_busy {
                    if has_tr {
                        if showing_tr {
                            self.komi_orig.insert(repo.full_name.clone());
                        } else {
                            self.komi_orig.remove(&repo.full_name);
                        }
                    } else {
                        do_translate = true;
                    }
                }
            });
        });
        if do_fav_toggle {
            if let Some(pos) = self
                .komi_file
                .favorites
                .iter()
                .position(|r| r.full_name.eq_ignore_ascii_case(&repo.full_name))
            {
                self.komi_file.favorites.remove(pos);
                komi::save(&self.komi_file);
                self.toast("已取消收藏", ToastKind::Info);
            } else {
                self.komi_file.favorites.insert(0, repo.clone());
                komi::save(&self.komi_file);
                self.toast(format!("已收藏 {}", repo.name), ToastKind::Ok);
            }
        }
        if let Some(target) = do_star {
            self.komi_toggle_star(ctx, &repo.full_name, target);
        }
        if open_settings_star {
            self.toast(
                "Star 需要 GitHub 令牌：请在「设置 → 项目与更新」填写（需含 Star 权限）",
                ToastKind::Warn,
            );
            self.settings_backup = self.settings.clone();
            self.settings_tab = SettingsTab::Repo;
            self.settings_open = true;
        }
        if open_gh {
            util::open_url(&repo.html_url);
        }
        if do_translate {
            self.komi_translate(ctx, &repo.full_name, &repo.description, false);
        }
        if back {
            self.komi_detail = None;
        }
    }

    /// Komi Store 详情页内容（只画滚动区里的部分）：简介、Release 说明、分平台下载
    fn komi_detail_page(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette) {
        let Some((repo, state)) = self.komi_detail.clone() else {
            return;
        };
        ui.set_width(ui.available_width());
        let mut do_install: Option<(String, String, String, komi::Asset)> = None;
        let mut do_download: Option<(String, String, komi::Asset)> = None;
        // 「复制链接」：待复制的 (资产文件名, 下载直链)
        let mut do_copy: Option<(String, String)> = None;
        let cur_plat = komi::current_platform();
        // SKILLS 仓库是 agent-skills 技能包，不是可安装应用：详情页不提供下载 / 安装 / 复制链接
        let skills = self.repo_kind().is_skills();

        // 设置里开启「自动翻译」后：只自动翻译简介（README 与 Release 均只由用户点翻译按钮触发）
        if self.settings.auto_translate_komi {
            if !self.komi_file.translations.contains_key(&repo.full_name) {
                let d = repo.description.clone();
                if !d.trim().is_empty() {
                    if let Some(zh) = self.tr_cache_get("desc", &d) {
                        self.komi_file.translations.insert(repo.full_name.clone(), zh);
                        komi::save(&self.komi_file);
                    } else if !self.komi_tr_paused() {
                        self.komi_queue_translate(&repo.full_name, &d, true);
                    }
                }
            }
        }

        // 仓库头部卡片
        egui::Frame::new()
            .fill(pal.panel)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (c0, c1) = pal.chip[2];
                    cat_chip(ui, &cat_char(&repo.name), c0, c1, 46.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal(|ui| {
                            ui.label(bold(repo.name.clone(), 19.0, pal.text));
                            if repo.stars > 0 {
                                pill(ui, &format!("★ {}", komi::fmt_stars(repo.stars)), pal.warn_bg, pal.warn);
                            }
                            if !repo.language.is_empty() {
                                let (bg, fg) = pal.chip[1];
                                pill(ui, &repo.language, bg, fg);
                            }
                            if !repo.pushed_at.is_empty() {
                                ui.label(reg(
                                    format!("更新于 {}", repo.pushed_at.chars().take(10).collect::<String>()),
                                    11.0,
                                    pal.muted,
                                ));
                            }
                        });
                        ui.label(mono(repo.full_name.clone(), 11.5, pal.muted));
                    });
                });
                ui.add_space(8.0);
                let translated = if self.komi_orig.contains(&repo.full_name) {
                    None
                } else {
                    self.komi_file.translations.get(&repo.full_name).cloned()
                };
                let shown_desc = if let Some(t) = &translated { t.clone() } else { repo.description.clone() };
                egui::Frame::new()
                    .fill(pal.panel_hover)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if shown_desc.trim().is_empty() {
                            ui.label(reg("（该仓库没有填写简介）", 12.0, pal.muted));
                        } else {
                            ui.add(egui::Label::new(reg(shown_desc.clone(), 12.5, pal.text2)).wrap());
                        }
                        if translated.is_some() && !repo.description.trim().is_empty() {
                            ui.add_space(2.0);
                            ui.add(egui::Label::new(reg(format!("原文：{}", repo.description), 11.0, pal.muted)).wrap());
                        }
                    });
                if !repo.topics.is_empty() {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for (i, t) in repo.topics.iter().take(8).enumerate() {
                            let (bg, fg) = pal.chip[(i + 3) % 8];
                            pill(ui, &format!("#{}", shorten(t, 16)), bg, fg);
                        }
                    });
                }
            });
        ui.add_space(10.0);

        // 详情顺序：下载（SKILLS 不提供）→ 最新 Release → README
        match &state {
            KomiDetailState::Loading => {
                ui.label(bold("最新 Release", 14.0, pal.text));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    pill(ui, "加载中", pal.sky_bg, pal.sky);
                    ui.label(reg(if skills { "正在获取 Release 信息…" } else { "正在获取 Release 与资产列表…" }, 12.0, pal.muted));
                });
            }
            KomiDetailState::Done(Err(e)) => {
                ui.label(bold("最新 Release", 14.0, pal.text));
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(pal.warn_bg)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(reg(format!("读取 Release 失败：{}", e), 12.0, pal.warn)).wrap());
                    });
            }
            KomiDetailState::Done(Ok(rels)) => {
                if let Some(rel) = rels.first() {
                if !skills {
                ui.label(bold("下载", 14.0, pal.text));
                ui.add_space(4.0);

                // 按平台分组统计
                let plat_order = ["Windows", "macOS", "Linux", "源码", "其他"];
                let mut counts: Vec<(&'static str, usize)> = Vec::new();
                let mut total = 0usize;
                for p in plat_order {
                    let c = rel
                        .assets
                        .iter()
                        .filter(|a| !komi::is_aux_asset(&a.name) && komi::asset_platform(&a.name) == p)
                        .count();
                    if c > 0 {
                        counts.push((p, c));
                        total += c;
                    }
                }
                // 默认选中当前平台；若该 Release 没有当前平台资产则回退到第一个有资产的平台
                let mut sel = self.komi_plat;
                if sel != "全部" && !counts.iter().any(|(p, _)| *p == sel) {
                    sel = if counts.iter().any(|(p, _)| *p == cur_plat) {
                        cur_plat
                    } else {
                        counts.first().map(|(p, _)| *p).unwrap_or("全部")
                    };
                    self.komi_plat = sel;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if seg_button(ui, pal, &format!("全部 {}", total), sel == "全部", 88.0) {
                        self.komi_plat = "全部";
                    }
                    for (p, c) in &counts {
                        let label = format!("{} {}", p, c);
                        if seg_button(ui, pal, &label, sel == *p, 100.0) {
                            self.komi_plat = p;
                        }
                    }
                });
                ui.add_space(4.0);
                let sel = self.komi_plat;
                let pick = if sel == "全部" { None } else { komi::recommend_in(&rel.assets, sel) };
                let busy = self.komi_busy.contains_key(&repo.full_name);
                if sel == cur_plat {
                    ui.label(reg(
                        format!("已默认选中当前平台 {}：选中平台内的推荐安装包会用 ★ 标出。", cur_plat),
                        11.5,
                        pal.muted,
                    ));
                } else if sel == "全部" {
                    ui.label(reg(format!("当前平台为 {}，可切回对应页签查看推荐安装包。", cur_plat), 11.5, pal.muted));
                } else {
                    ui.label(reg(
                        format!("当前平台为 {}；该 Release 暂无 {} 资产，已显示 {} 的资产（仅支持下载）。", cur_plat, cur_plat, sel),
                        11.5,
                        pal.warn,
                    ));
                }
                ui.add_space(4.0);

                // 推荐资产快捷行
                if let Some(pi) = pick {
                    let a = &rel.assets[pi];
                    egui::Frame::new()
                        .fill(pal.accent_bg)
                        .stroke(Stroke::new(1.0, pal.accent))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                pill(ui, "★ 推荐", pal.panel, pal.accent);
                                ui.add(
                                    egui::Label::new(mono(shorten(&a.name, 52), 12.0, pal.text)).truncate(),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if sel == cur_plat {
                                        if button_w(ui, pal, "安装", Btn::Primary, 72.0).clicked() && !busy {
                                            do_install = Some((
                                                repo.full_name.clone(),
                                                repo.name.clone(),
                                                rel.display_ver(),
                                                a.clone(),
                                            ));
                                        }
                                    }
                                    if button_w(ui, pal, "下载", Btn::Soft, 72.0).clicked() && !busy {
                                        do_download = Some((repo.name.clone(), rel.display_ver(), a.clone()));
                                    }
                                    let copy_resp = button_w(ui, pal, "复制链接", Btn::Ghost, 80.0);
                                    if copy_resp.on_hover_text("复制该安装包的下载直链到剪贴板").clicked() {
                                        if a.url.trim().is_empty() {
                                            self.toast("该资产没有可复制的下载链接", ToastKind::Warn);
                                        } else {
                                            do_copy = Some((a.name.clone(), a.url.clone()));
                                        }
                                    }
                                    if a.size > 0 {
                                        ui.label(reg(util::fmt_bytes(a.size), 11.0, pal.muted));
                                    }
                                });
                            });
                        });
                    ui.add_space(6.0);
                }

                // 其余资产列表
                let mut listed = 0usize;
                ScrollArea::vertical().max_height(380.0).id_salt("komi_plat_assets").show(ui, |ui| {
                    ui.vertical(|ui| {
                        for (i, a) in rel.assets.iter().enumerate() {
                            if komi::is_aux_asset(&a.name) {
                                continue;
                            }
                            let ap = komi::asset_platform(&a.name);
                            if sel != "全部" && ap != sel {
                                continue;
                            }
                            if pick == Some(i) {
                                continue;
                            }
                            listed += 1;
                            ui.horizontal(|ui| {
                                let (bg, fg) = pal.chip[1];
                                pill(ui, ap, bg, fg);
                                ui.add(egui::Label::new(mono(shorten(&a.name, 48), 12.0, pal.text)).truncate());
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ap == cur_plat && button_w(ui, pal, "安装", Btn::Primary, 64.0).clicked() && !busy {
                                        do_install = Some((
                                            repo.full_name.clone(),
                                            repo.name.clone(),
                                            rel.display_ver(),
                                            a.clone(),
                                        ));
                                    }
                                    if button_w(ui, pal, "下载", Btn::Soft, 64.0).clicked() && !busy {
                                        do_download = Some((repo.name.clone(), rel.display_ver(), a.clone()));
                                    }
                                    let copy_resp = button_w(ui, pal, "复制链接", Btn::Ghost, 72.0);
                                    if copy_resp.on_hover_text("复制该安装包的下载直链到剪贴板").clicked() {
                                        if a.url.trim().is_empty() {
                                            self.toast("该资产没有可复制的下载链接", ToastKind::Warn);
                                        } else {
                                            do_copy = Some((a.name.clone(), a.url.clone()));
                                        }
                                    }
                                    if a.size > 0 {
                                        ui.label(reg(util::fmt_bytes(a.size), 11.0, pal.muted));
                                    }
                                });
                            });
                            ui.separator();
                        }
                        if listed == 0 && pick.is_none() {
                            ui.label(reg("该分类下没有可下载的资产。", 12.0, pal.muted));
                        }
                    });
                });
                ui.add_space(10.0);
                } // !skills：SKILLS 详情页不提供下载
                let rel_key = format!("{}@{}", repo.full_name, rel.display_ver());
                let rel_busy = self.komi_rel_tr_busy.contains(&rel_key);
                let rel_has_tr = self.komi_file.release_translations.contains_key(&rel_key);
                let rel_showing_tr = rel_has_tr && !self.komi_rel_orig.contains(&rel_key);
                let rel_label = if rel_busy {
                    "翻译中…"
                } else if rel_showing_tr {
                    "显示原文"
                } else if rel_has_tr {
                    "显示译文"
                } else {
                    "翻译 RELEASE"
                };
                let has_rel_body = !rel.body.trim().is_empty();
                let mut rel_toggle = false;
                ui.horizontal(|ui| {
                    ui.label(bold("最新 Release", 14.0, pal.text));
                    if rel_showing_tr {
                        pill(ui, "中文", pal.accent_bg, pal.accent);
                    }
                    if rel_busy {
                        pill(ui, "翻译中", pal.sky_bg, pal.sky);
                    }
                    if has_rel_body {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(ui, pal, rel_label, Btn::Ghost).clicked() && !rel_busy {
                                rel_toggle = true;
                            }
                        });
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    pill(ui, &format!("v{}", rel.display_ver().trim_start_matches('v')), pal.accent_bg, pal.accent);
                    if !rel.published_at.is_empty() {
                        ui.label(reg(
                            format!("发布于 {}", rel.published_at.chars().take(10).collect::<String>()),
                            11.5,
                            pal.muted,
                        ));
                    }
                    if !skills {
                        ui.label(reg(format!("{} 个资产", rel.assets.len()), 11.5, pal.muted));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !rel.html_url.is_empty() && button(ui, pal, "Release 页面 ↗", Btn::Ghost).clicked() {
                            util::open_url(&rel.html_url);
                        }
                    });
                });
                if has_rel_body {
                    ui.add_space(4.0);
                    // Release 说明不自动翻译（「自动翻译」仅作用于简介），由用户点翻译按钮手动触发
                    let rel_text = if rel_showing_tr {
                        self.komi_file
                            .release_translations
                            .get(&rel_key)
                            .cloned()
                            .unwrap_or_else(|| rel.body.clone())
                    } else {
                        rel.body.clone()
                    };
                    let rel_shown = md_preview(&rel_text);
                    egui::Frame::new()
                        .fill(pal.panel_hover)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ScrollArea::vertical()
                                .max_height(360.0)
                                .min_scrolled_height(360.0)
                                // 横向不收缩到内容宽度，避免译文行较短时正文只占半列
                                .auto_shrink([false, true])
                                .id_salt("komi_rel_body")
                                .show(ui, |ui| {
                                ui.add(egui::Label::new(reg(rel_shown, 12.0, pal.text2)).wrap());
                            });
                        });
                }
                if rel_toggle {
                    if rel_has_tr {
                        if rel_showing_tr {
                            self.komi_rel_orig.insert(rel_key.clone());
                        } else {
                            self.komi_rel_orig.remove(&rel_key);
                        }
                    } else {
                        let body = rel.body.clone();
                        self.komi_translate_release(ctx, &rel_key, &body, false);
                    }
                }
                } else {
                    ui.label(reg("该仓库还没有发布任何 Release。", 12.0, pal.muted));
                }
            }
        }

        // README（放在下载、Release 之后；可显示译文）
        ui.add_space(10.0);
        let rd_busy = self.komi_readme_tr_busy.contains(&repo.full_name);
        let rd_has_tr = self.komi_file.readme_translations.contains_key(&repo.full_name);
        let rd_showing_tr = rd_has_tr && !self.komi_readme_orig.contains(&repo.full_name);
        let rd_label = if rd_busy {
            "翻译中…"
        } else if rd_showing_tr {
            "显示原文"
        } else if rd_has_tr {
            "显示译文"
        } else {
            "翻译 README"
        };
        let mut rd_toggle = false;
        ui.horizontal(|ui| {
            ui.label(bold("README", 14.0, pal.text));
            if rd_showing_tr {
                pill(ui, "中文", pal.accent_bg, pal.accent);
            }
            if rd_busy {
                pill(ui, "翻译中", pal.sky_bg, pal.sky);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if matches!(self.komi_readme, Some(Ok(_)))
                    && button(ui, pal, rd_label, Btn::Ghost).clicked()
                    && !rd_busy
                {
                    rd_toggle = true;
                }
            });
        });
        ui.add_space(4.0);
        match &self.komi_readme {
            None => {
                ui.horizontal(|ui| {
                    pill(ui, "加载中", pal.sky_bg, pal.sky);
                    ui.label(reg("正在读取仓库 README…", 12.0, pal.muted));
                });
            }
            Some(Err(_)) => {
                ui.label(reg("（该仓库没有可读取的 README）", 12.0, pal.muted));
            }
            Some(Ok(md)) => {
                let text = if rd_showing_tr {
                    self.komi_file
                        .readme_translations
                        .get(&repo.full_name)
                        .cloned()
                        .unwrap_or_else(|| md.clone())
                } else {
                    md.clone()
                };
                let shown = md_preview_readme(&text);
                egui::Frame::new()
                    .fill(pal.panel)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        // 高度与「最新 Release」正文保持一致：固定 360px 内滚动
                        ScrollArea::vertical()
                            .max_height(360.0)
                            .min_scrolled_height(360.0)
                            .auto_shrink([false, true])
                            .id_salt("komi_readme")
                            .show(ui, |ui| {
                            ui.add(egui::Label::new(reg(shown, 12.0, pal.text2)).wrap());
                        });
                    });
            }
        }
        if rd_toggle {
            if rd_has_tr {
                if rd_showing_tr {
                    self.komi_readme_orig.insert(repo.full_name.clone());
                } else {
                    self.komi_readme_orig.remove(&repo.full_name);
                }
            } else if let Some(Ok(md)) = &self.komi_readme {
                let md = md.clone();
                self.komi_translate_readme(ctx, &repo.full_name, &md, false);
            }
        }

        if let Some((full, name, ver, asset)) = do_install {
            self.komi_submit_asset(&full, &name, &ver, &asset, false);
        }
        if let Some((name, ver, asset)) = do_download {
            self.komi_submit_asset(&repo.full_name, &name, &ver, &asset, true);
        }
        if let Some((aname, url)) = do_copy {
            ctx.copy_text(url);
            self.toast(format!("已复制下载链接：{}", shorten(&aname, 36)), ToastKind::Ok);
        }
    }

// ------------------------------------------------------------------ YunX 账号页签（多平台）
    /// 列出「分享解析」结果：面包屑进入子文件夹、勾选下载、转存到网盘
    fn yunx_share_view(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette, s: ShareUi) {
        let pal = pal.clone();
        let logged = drive::is_logged(s.platform);
        let mut enter: Option<(String, String)> = None;
        let mut goto: Option<Vec<(String, String)>> = None;
        let mut refresh = false;
        let mut toggle_all = false;
        let mut sel_change: Option<(String, bool)> = None;
        let mut dl: Vec<drive::Entry> = Vec::new();
        let mut save_sel: Vec<drive::Entry> = Vec::new();
        let mut open_url = false;
        let mut go_accounts = false;
        settings_card(ui, &pal, |ui| {
            ui.horizontal(|ui| {
                let (bg, fg) = pal.chip[0];
                pill(ui, s.platform.label(), bg, fg);
                ui.add(egui::Label::new(mono(shorten(&s.url, 52), 12.0, pal.text2)).truncate());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, &pal, "打开分享页 ↗", Btn::Ghost).clicked() {
                        open_url = true;
                    }
                    let faved = self.yunx_favs.iter().any(|f| f.url == s.url);
                    let fav_label = if faved { "★ 已收藏" } else { "★ 收藏" };
                    if button_w(ui, &pal, fav_label, if faved { Btn::Ghost } else { Btn::Soft }, 92.0).clicked() {
                        let inp = if self.yunx_input.contains(&s.url) {
                            self.yunx_input.clone()
                        } else {
                            s.url.clone()
                        };
                        let t = s
                            .files
                            .first()
                            .map(|f| f.name.clone())
                            .unwrap_or_else(|| format!("{} · {}", s.platform.label(), s.url));
                        self.yunx_toggle_fav(&inp, &t);
                    }
                    ui.label(reg(format!("共 {} 项", s.files.len()), 12.0, pal.muted));
                });
            });
            if !logged {
                egui::Frame::new()
                    .fill(pal.sky_bg)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            pill(ui, "未登录", pal.sky_bg, pal.sky);
                            ui.label(reg(
                                format!("可浏览{}分享目录；下载直链与转存需要先到账号页对{}网页登录。", s.platform.label(), s.platform.label()),
                                11.5,
                                pal.text2,
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if button_w(ui, &pal, "去登录", Btn::Soft, 72.0).clicked() {
                                    go_accounts = true;
                                }
                            });
                        });
                    });
            }
            // 面包屑
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(
                        s.trail.is_empty(),
                        reg("分享根目录", 12.5, if s.trail.is_empty() { pal.accent } else { pal.text2 }),
                    )
                    .clicked()
                    && !s.trail.is_empty()
                {
                    goto = Some(Vec::new());
                }
                for (i, (_id, name)) in s.trail.iter().enumerate() {
                    ui.label(reg("/", 12.5, pal.muted));
                    let last = i + 1 == s.trail.len();
                    if ui
                        .selectable_label(last, reg(shorten(name, 18), 12.5, if last { pal.accent } else { pal.text2 }))
                        .clicked()
                        && !last
                    {
                        goto = Some(s.trail[..=i].to_vec());
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, &pal, "刷新", Btn::Ghost).clicked() {
                        refresh = true;
                    }
                    if !s.trail.is_empty() && button(ui, &pal, "↑ 上一级", Btn::Soft).clicked() {
                        goto = Some(s.trail[..s.trail.len() - 1].to_vec());
                    }
                });
            });
            let sel_files: Vec<drive::Entry> = s.files.iter().filter(|f| s.selected.contains(&f.id) && !f.is_dir).cloned().collect();
            let sel_dirs: Vec<drive::Entry> = s.files.iter().filter(|f| s.selected.contains(&f.id) && f.is_dir).cloned().collect();
            let sel_all: Vec<drive::Entry> = s.files.iter().filter(|f| s.selected.contains(&f.id)).cloned().collect();
            ui.horizontal(|ui| {
                if button(ui, &pal, "全选 / 取消全选", Btn::Ghost).clicked() {
                    toggle_all = true;
                }
                let dl_lbl = if sel_files.is_empty() {
                    "下载所选".to_string()
                } else {
                    format!("下载所选（{} 个文件）", sel_files.len())
                };
                if button(ui, &pal, &dl_lbl, if sel_files.is_empty() { Btn::Soft } else { Btn::Primary }).clicked() && !sel_files.is_empty() {
                    dl = sel_files.clone();
                }
                let sv_lbl = if sel_all.is_empty() {
                    "转存所选到我的网盘（根目录）".to_string()
                } else {
                    format!("转存所选 {} 项到我的网盘（根目录）", sel_all.len())
                };
                if button(ui, &pal, &sv_lbl, if sel_all.is_empty() { Btn::Soft } else { Btn::Primary }).clicked() && !sel_all.is_empty() {
                    save_sel = sel_all.clone();
                }
                if self.drive_busy {
                    pill(ui, "处理中…", pal.accent_bg, pal.accent);
                }
                if !sel_dirs.is_empty() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(reg("文件夹可勾选后转存", 11.5, pal.muted));
                    });
                }
            });
            if !s.error.is_empty() {
                egui::Frame::new()
                    .fill(pal.danger_bg)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(reg(s.error.clone(), 11.5, pal.danger)).wrap());
                    });
            }
            ui.add_space(2.0);
            if s.files.is_empty() {
                ui.label(reg(
                    if self.drive_busy { "正在读取目录…" } else { "这个目录是空的" },
                    12.5,
                    pal.muted,
                ));
            }
            for f in &s.files {
                let mut checked = s.selected.contains(&f.id);
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut checked, "").changed() {
                        sel_change = Some((f.id.clone(), checked));
                    }
                    if f.is_dir {
                        let r = ui.add(egui::Label::new(reg(shorten(&f.name, 40), 12.5, pal.text)).sense(egui::Sense::click()));
                        if r.clicked() {
                            enter = Some((f.id.clone(), f.name.clone()));
                        }
                        pill(ui, "文件夹", pal.panel_hover, pal.muted);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button_w(ui, &pal, "进入", Btn::Soft, 64.0).clicked() {
                                enter = Some((f.id.clone(), f.name.clone()));
                            }
                        });
                    } else {
                        ui.add(egui::Label::new(reg(shorten(&f.name, 44), 12.5, pal.text)).truncate());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button_w(ui, &pal, "下载", Btn::Soft, 68.0).clicked() {
                                dl = vec![f.clone()];
                            }
                            ui.label(reg(yunx::human_size(f.size), 11.5, pal.muted));
                        });
                    }
                });
                ui.separator();
            }
        });
        if let Some((id, name)) = enter {
            let mut trail = s.trail.clone();
            trail.push((id, name));
            self.yunx_enter_dir(ctx, trail);
        }
        if let Some(trail) = goto {
            self.yunx_enter_dir(ctx, trail);
        }
        if let Some((id, on)) = sel_change {
            if let YunxUi::Share(cur) = &mut self.yunx_state {
                if on {
                    cur.selected.insert(id);
                } else {
                    cur.selected.remove(&id);
                }
            }
        }
        if toggle_all {
            if let YunxUi::Share(cur) = &mut self.yunx_state {
                if cur.selected.len() == cur.files.len() {
                    cur.selected.clear();
                } else {
                    cur.selected = cur.files.iter().map(|f| f.id.clone()).collect();
                }
            }
        }
        if refresh {
            self.yunx_refresh(ctx);
        }
        if !dl.is_empty() {
            self.yunx_share_download(ctx, dl);
        }
        if !save_sel.is_empty() {
            self.yunx_share_save(ctx, save_sel);
        }
        if open_url {
            util::open_url(&s.url);
        }
        if go_accounts {
            self.yunx_state = YunxUi::Idle;
            self.yunx_tab = 1;
        }
    }

    /// 已登录个人网盘浏览：面包屑进目录、下载、重命名、删除、新建文件夹
    fn yunx_drive_view(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette, d: DriveUi) {
        let pal = pal.clone();
        let mut enter: Option<(String, String)> = None;
        let mut goto: Option<Vec<(String, String)>> = None;
        let mut refresh = false;
        let mut toggle_all = false;
        let mut sel_change: Option<(String, bool)> = None;
        let mut dl: Vec<drive::Entry> = Vec::new();
        let mut start_create = false;
        let mut create_ok = false;
        let mut create_cancel = false;
        let mut start_rename: Option<drive::Entry> = None;
        let mut rename_ok = false;
        let mut rename_cancel = false;
        let mut del_single: Option<drive::Entry> = None;
        let mut del_confirm = false;
        let mut del_cancel = false;
        let mut back_accounts = false;
        let mut sort_cycle = false;
        let mut copied: Option<String> = None;
        let mut multi_on = false;
        let mut multi_off = false;
        let mut move_single: Option<drive::Entry> = None;
        let mut move_selected = false;
        let mut share_entry: Option<drive::Entry> = None;
        let mut preview_entry: Option<drive::Entry> = None;
        let mut upload_pick = false;
        let mut clear_search = false;
        let multi = self.drive_multi;
        let search_query = self.drive_search.trim().to_lowercase();
        let search_active = !search_query.is_empty();
        ui.spacing_mut().item_spacing.y = 8.0;
        // 顶部（路径导航 / 批量操作 / 新建与删除确认）固定在滚动区外，不随文件列表滚动
        settings_card(ui, &pal, |ui| {
            ui.horizontal(|ui| {
                let (bg, fg) = pal.chip[0];
                pill(ui, d.platform.label(), bg, fg);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.drive_multi && !d.selected.is_empty() {
                        pill(ui, &format!("已选 {} 项", d.selected.len()), pal.accent_bg, pal.accent);
                    }
                });
            });
            // 面包屑 + 目录操作
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(
                        d.trail.is_empty(),
                        reg("我的网盘", 12.5, if d.trail.is_empty() { pal.accent } else { pal.text2 }),
                    )
                    .clicked()
                    && !d.trail.is_empty()
                {
                    goto = Some(Vec::new());
                }
                for (i, (_id, name)) in d.trail.iter().enumerate() {
                    ui.label(reg("/", 12.5, pal.muted));
                    let last = i + 1 == d.trail.len();
                    if ui
                        .selectable_label(last, reg(shorten(name, 18), 12.5, if last { pal.accent } else { pal.text2 }))
                        .clicked()
                        && !last
                    {
                        goto = Some(d.trail[..=i].to_vec());
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if drive::supports_upload(d.platform)
                        && button(ui, &pal, "上传文件", Btn::Primary)
                            .on_hover_text("选择一个或多个本地文件上传到当前文件夹；也可拖入窗口或按 Ctrl+V 粘贴")
                            .clicked()
                    {
                        upload_pick = true;
                    }
                    if button(ui, &pal, "新建文件夹", Btn::Soft).clicked() {
                        start_create = true;
                    }
                    if button(ui, &pal, "刷新", Btn::Ghost).clicked() {
                        refresh = true;
                    }
                    if !d.trail.is_empty() && button(ui, &pal, "↑ 上一级", Btn::Soft).clicked() {
                        goto = Some(d.trail[..d.trail.len() - 1].to_vec());
                    }
                });
            });
            if self.drive_creating {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(reg("新文件夹名称：", 12.0, pal.muted));
                    ui.add(egui::TextEdit::singleline(&mut self.drive_new_name).desired_width(280.0));
                    if button(ui, &pal, "创建", Btn::Primary).clicked() {
                        create_ok = true;
                    }
                    if button(ui, &pal, "取消", Btn::Ghost).clicked() {
                        create_cancel = true;
                    }
                });
            }
            let visible_entries: Vec<drive::Entry> = d
                .files
                .iter()
                .filter(|f| !search_active || f.name.to_lowercase().contains(&search_query))
                .cloned()
                .collect();
            let sel_all: Vec<drive::Entry> = visible_entries
                .iter()
                .filter(|f| d.selected.contains(&f.id))
                .cloned()
                .collect();
            let sel_dirs_n = sel_all.iter().filter(|f| f.is_dir).count();
            let all_selected = !visible_entries.is_empty() && sel_all.len() >= visible_entries.len();
            let (sort_lbl, sort_tip) = match self.drive_sort {
                1 => ("排序：名称 ↓", "当前按名称 Z→A，点击切换排序方式"),
                2 => ("排序：大小 ↓", "当前按大小从大到小，点击切换排序方式"),
                3 => ("排序：大小 ↑", "当前按大小从小到大，点击切换排序方式"),
                _ => ("排序：名称 ↑", "当前按名称 A→Z，点击切换排序方式"),
            };
            ui.horizontal(|ui| {
                if !multi {
                    if button(ui, &pal, "多选", Btn::Ghost)
                        .on_hover_text("进入多选模式：勾选多个文件 / 文件夹后批量下载、删除或移动")
                        .clicked()
                    {
                        multi_on = true;
                    }
                    if drive::supports_upload(d.platform) {
                        ui.label(reg("可直接拖入或 Ctrl+V 粘贴上传", 11.5, pal.muted));
                    }
                } else {
                    if button(ui, &pal, "✓ 多选", Btn::Soft)
                        .on_hover_text("退出多选模式（Esc）")
                        .clicked()
                    {
                        multi_off = true;
                    }
                    let all_lbl = if all_selected { "取消全选".to_string() } else { format!("全选（{}）", visible_entries.len()) };
                    if button(ui, &pal, &all_lbl, Btn::Ghost).on_hover_text("全选 / 取消全选（Ctrl+A）").clicked() {
                        toggle_all = true;
                    }
                    let dl_lbl = if sel_all.is_empty() {
                        "下载所选".to_string()
                    } else if sel_dirs_n > 0 {
                        format!("下载所选（{} 个文件 + {} 个文件夹）", sel_all.len() - sel_dirs_n, sel_dirs_n)
                    } else {
                        format!("下载所选（{} 个文件）", sel_all.len())
                    };
                    if button(ui, &pal, &dl_lbl, if sel_all.is_empty() { Btn::Soft } else { Btn::Primary })
                        .on_hover_text("已选中的文件夹会连同子目录一起下载，保留目录结构")
                        .clicked()
                        && !sel_all.is_empty()
                    {
                        dl = sel_all.clone();
                    }
                    let del_lbl = if sel_all.is_empty() {
                        "删除所选".to_string()
                    } else {
                        format!("删除所选（{}）", sel_all.len())
                    };
                    if button(ui, &pal, &del_lbl, if sel_all.is_empty() { Btn::Ghost } else { Btn::Danger }).clicked() && !sel_all.is_empty() {
                        del_single = None;
                        self.drive_confirm_del = sel_all.clone();
                    }
                    if button(ui, &pal, "移动到…", Btn::Ghost).clicked() && !sel_all.is_empty() {
                        move_selected = true;
                    }
                    if !sel_all.is_empty() {
                        pill(ui, &format!("已选 {} 项", sel_all.len()), pal.accent_bg, pal.accent);
                    }
                }
                if self.drive_busy {
                    pill(ui, "处理中…", pal.accent_bg, pal.accent);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, &pal, sort_lbl, Btn::Ghost).on_hover_text(sort_tip).clicked() {
                        sort_cycle = true;
                    }
                    // 搜索框紧挨排序按钮左侧（搜索在排序前面）；输入框有内容时右侧显示「×」清空
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let search_resp = ui.add(
                            egui::TextEdit::singleline(&mut self.drive_search)
                                .id(egui::Id::new("drive_search"))
                                .hint_text(hint("搜索当前目录…", &pal))
                                .desired_width(200.0),
                        );
                        if search_resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            self.drive_search.clear();
                        }
                        // 实时过滤；回车确认后去首尾空格并退出输入焦点
                        if search_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            self.drive_search = self.drive_search.trim().to_string();
                        }
                        search_clear_x(ui, &pal, &mut self.drive_search);
                    });
                    // 目录总数 / 匹配数紧随搜索与排序一组展示
                    let q_now = self.drive_search.trim().to_lowercase();
                    if !q_now.is_empty() {
                        let matched = d.files.iter().filter(|f| f.name.to_lowercase().contains(&q_now)).count();
                        pill(ui, &format!("匹配 {} / 共 {} 项", matched, d.files.len()), pal.accent_bg, pal.accent);
                    } else {
                        ui.label(reg(format!("共 {} 项", d.files.len()), 12.0, pal.muted));
                    }
                });
            });
            if !d.error.is_empty() {
                egui::Frame::new()
                    .fill(pal.danger_bg)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(reg(d.error.clone(), 11.5, pal.danger)).wrap());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if button(ui, &pal, "重试", Btn::Soft).clicked() {
                                    refresh = true;
                                }
                            });
                        });
                    });
            }
        });
        // 删除确认弹窗：不再内嵌在顶部操作栏里
        if !self.drive_confirm_del.is_empty() {
            let items = self.drive_confirm_del.clone();
            let mut action = 0u8; // 1 = 确认删除，2 = 取消
            let mframe = egui::Frame::new()
                .fill(pal.panel)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(18));
            let _ = egui::Modal::new(egui::Id::new("drive_delete_confirm")).frame(mframe).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(bold("确认删除", 16.0, pal.text));
                ui.add_space(6.0);
                if items.len() == 1 {
                    ui.label(reg(
                        format!("确定要删除「{}」吗？", shorten(&items[0].name, 36)),
                        12.5,
                        pal.text2,
                    ));
                } else {
                    let names: Vec<String> = items.iter().take(3).map(|e| format!("「{}」", shorten(&e.name, 18))).collect();
                    let more = if items.len() > 3 { " 等" } else { "" };
                    ui.label(reg(
                        format!("确定要删除 {} 共 {} 项吗？{}", names.join("、"), items.len(), more),
                        12.5,
                        pal.text2,
                    ));
                }
                ui.add_space(4.0);
                ui.label(reg("删除后会移入网盘回收站。", 11.5, pal.muted));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if button_w(ui, &pal, "确认删除", Btn::Danger, 104.0).clicked() {
                        action = 1;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button_w(ui, &pal, "取消", Btn::Ghost, 76.0).clicked() {
                            action = 2;
                        }
                    });
                });
            });
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                action = 2;
            }
            if action == 1 {
                del_confirm = true;
            } else if action == 2 {
                del_cancel = true;
            }
        }
        // 只有文件列表区域滚动：列表外框固定不动，行在框内滚动；每个目录独立滚动记忆，进子目录 / 返回上级从顶部开始
        ui.add_space(8.0);
        let list_size = Vec2::new(ui.available_width(), ui.available_height().max(0.0));
        fixed_region(ui, list_size, Layout::top_down(Align::Min), |ui| {
            egui::Frame::new()
                .fill(pal.panel)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(ui.available_height());
                    ui.spacing_mut().item_spacing.y = 8.0;
                    let mut sa = ScrollArea::vertical().auto_shrink([false; 2]).id_salt((
                        "yunx_drive_scroll",
                        d.platform.label(),
                        d.trail.iter().map(|t| t.0.clone()).collect::<Vec<_>>(),
                    ));
                    if self.demo_scroll > 0.0 {
                        sa = sa.vertical_scroll_offset(self.demo_scroll);
                    }
                    sa.show(ui, |ui| {
                        // 文件夹始终在前；同类按当前排序方式（名称 A→Z / Z→A，大小大到小 / 小到大）
                        // 当前页搜索：按名称过滤当前目录内容
                        let q_now = self.drive_search.trim().to_lowercase();
                        let search_now = !q_now.is_empty();
                        let mut files: Vec<drive::Entry> = d
                            .files
                            .iter()
                            .filter(|f| !search_now || f.name.to_lowercase().contains(&q_now))
                            .cloned()
                            .collect();
                        match self.drive_sort {
                            1 => files.sort_by(|a, b| {
                                b.is_dir.cmp(&a.is_dir).then_with(|| b.name.to_lowercase().cmp(&a.name.to_lowercase()))
                            }),
                            2 => files.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| b.size.cmp(&a.size))),
                            3 => files.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.size.cmp(&b.size))),
                            _ => files.sort_by(|a, b| {
                                b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                            }),
                        }
                        if files.is_empty() {
                            ui.add_space(40.0);
                            ui.vertical_centered(|ui| {
                                if self.drive_busy {
                                    ui.label(reg("正在读取目录…", 13.5, pal.muted));
                                } else if !d.error.is_empty() {
                                    ui.label(bold("目录读取失败", 14.0, pal.text2));
                                } else if search_now && !d.files.is_empty() {
                                    ui.label(reg(
                                        format!("没有匹配「{}」的文件或文件夹", shorten(self.drive_search.trim(), 24)),
                                        13.5,
                                        pal.muted,
                                    ));
                                    ui.add_space(8.0);
                                    if button(ui, &pal, "清除搜索", Btn::Soft).clicked() {
                                        clear_search = true;
                                    }
                                } else {
                                    ui.label(reg("目录为空", 13.5, pal.muted));
                                }
                            });
                        }
                        const DRIVE_CARD_H: f32 = 64.0;
                        for f in &files {
                            let editing_id = self.drive_edit.as_ref().map(|x| x.0.clone());
                            if editing_id.as_deref() == Some(f.id.as_str()) {
                                let row_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), DRIVE_CARD_H));
                                ui.painter().rect_filled(row_rect, CornerRadius::same(8), pal.panel);
                                ui.painter().rect_stroke(
                                    row_rect,
                                    CornerRadius::same(8),
                                    Stroke::new(1.0, pal.border_strong),
                                    egui::StrokeKind::Inside,
                                );
                                ui.allocate_rect(row_rect, Sense::hover());
                                ui.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(row_rect.shrink2(Vec2::new(12.0, 0.0)))
                                        .layout(Layout::left_to_right(Align::Center)),
                                    |ui| {
                                        drive_entry_icon(ui, &pal, f.is_dir);
                                        ui.add_space(2.0);
                                        let mut txt = self.drive_edit.as_ref().map(|x| x.1.clone()).unwrap_or_default();
                                        let resp = ui.add(egui::TextEdit::singleline(&mut txt).desired_width(300.0));
                                        if resp.changed() {
                                            if let Some(x) = &mut self.drive_edit {
                                                x.1 = txt;
                                            }
                                        }
                                        if button(ui, &pal, "保存", Btn::Primary).clicked() {
                                            rename_ok = true;
                                        }
                                        if button(ui, &pal, "取消", Btn::Ghost).clicked() {
                                            rename_cancel = true;
                                        }
                                    },
                                );
                                ui.add_space(8.0);
                                continue;
                            }
                            let is_sel = d.selected.contains(&f.id);
                            let row_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), DRIVE_CARD_H));
                            // 卡片底色：默认白底细描边，悬停加深描边与底色，多选选中高亮
                            let hovered = ui.rect_contains_pointer(row_rect);
                            let selected = multi && is_sel;
                            let (fill, border_col) = if selected {
                                (pal.accent_bg, pal.accent)
                            } else if hovered {
                                (pal.panel_hover, pal.border_strong)
                            } else {
                                (pal.panel, pal.border)
                            };
                            ui.painter().rect_filled(row_rect, CornerRadius::same(8), fill);
                            ui.painter().rect_stroke(
                                row_rect,
                                CornerRadius::same(8),
                                Stroke::new(1.0, border_col),
                                egui::StrokeKind::Inside,
                            );
                            // 整行交互先注册：名称 / 更多菜单等子控件后注册在其上层，仍优先拿到点击
                            let row_resp = ui
                                .interact(row_rect, ui.id().with(("drive_row", f.id.as_str())), Sense::click())
                                .on_hover_cursor(if multi || f.is_dir {
                                    egui::CursorIcon::PointingHand
                                } else {
                                    egui::CursorIcon::Default
                                });
                            ui.advance_cursor_after_rect(row_rect);
                            ui.scope_builder(
                                egui::UiBuilder::new()
                                    .max_rect(row_rect.shrink2(Vec2::new(12.0, 0.0)))
                                    .layout(Layout::left_to_right(Align::Center)),
                                |ui| {
                                    // 默认非多选模式不显示复选框；进入「多选」后才出现
                                    if multi {
                                        let mut checked = is_sel;
                                        if ui.checkbox(&mut checked, "").changed() {
                                            sel_change = Some((f.id.clone(), checked));
                                        }
                                    }
                                    drive_entry_icon(ui, &pal, f.is_dir);
                                    ui.add_space(2.0);
                                    // 两行文本：第一行名称，第二行大小 · 更新时间；固定两行高度，在卡片内垂直居中
                                    let has_preview = !f.is_dir && drive::preview_kind(&f.name).is_some();
                                    let text_w = (ui.available_width() - if has_preview { 180.0 } else { 114.0 }).max(120.0);
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(text_w, 38.0),
                                        Layout::top_down(Align::Min),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.y = 3.0;
                                            let name_txt = shorten(&f.name, if f.is_dir { 42 } else { 50 });
                                            let name_resp = ui.add(
                                                egui::Label::new(reg(name_txt, 13.5, pal.text))
                                                    .sense(Sense::click())
                                                    .truncate(),
                                            );
                                            if name_resp.hovered() && (multi || f.is_dir) {
                                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                            }
                                            if name_resp.clicked() {
                                                if multi {
                                                    sel_change = Some((f.id.clone(), !is_sel));
                                                } else if f.is_dir {
                                                    enter = Some((f.id.clone(), f.name.clone()));
                                                }
                                            }
                                            if name_resp.double_clicked() && !multi && !f.is_dir {
                                                dl = vec![f.clone()];
                                            }
                                            let mut meta = String::new();
                                            if !f.is_dir {
                                                meta.push_str(&yunx::human_size(f.size));
                                            }
                                            if f.mtime > 0 {
                                                if !meta.is_empty() {
                                                    meta.push_str(" · ");
                                                }
                                                meta.push_str(&fmt_pan_time(f.mtime));
                                            }
                                            ui.label(reg(if meta.is_empty() { "—".to_string() } else { meta }, 11.5, pal.muted));
                                        },
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        // 删除 / 重命名 / 移动 / 分享 等单项操作统一收进行尾「更多」菜单；下载单独放在行上
                                        ui.menu_button(RichText::new("更多").size(12.0).color(pal.text2), |ui| {
                                            ui.set_min_width(150.0);
                                            if f.is_dir {
                                                if ui.button("进入").clicked() {
                                                    enter = Some((f.id.clone(), f.name.clone()));
                                                    ui.close_menu();
                                                }
                                            }
                                            if ui.button("重命名").clicked() {
                                                start_rename = Some(f.clone());
                                                ui.close_menu();
                                            }
                                            if ui.button("移动到…").clicked() {
                                                move_single = Some(f.clone());
                                                ui.close_menu();
                                            }
                                            if ui.button("分享").clicked() {
                                                share_entry = Some(f.clone());
                                                ui.close_menu();
                                            }
                                            if ui.button("复制名称").clicked() {
                                                copied = Some(f.name.clone());
                                                ui.ctx().copy_text(f.name.clone());
                                                ui.close_menu();
                                            }
                                            if ui.button("多选").clicked() {
                                                multi_on = true;
                                                sel_change = Some((f.id.clone(), true));
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if ui.button(RichText::new("删除").color(pal.danger)).clicked() {
                                                del_single = Some(f.clone());
                                                ui.close_menu();
                                            }
                                        });
                                        if f.is_dir {
                                            if button_w(ui, &pal, "下载", Btn::Soft, 56.0)
                                                .on_hover_text("下载整个文件夹（含所有子目录）")
                                                .clicked()
                                            {
                                                dl = vec![f.clone()];
                                            }
                                        } else {
                                            if button_w(ui, &pal, "下载", Btn::Soft, 56.0).clicked() {
                                                dl = vec![f.clone()];
                                            }
                                            if let Some(kind) = drive::preview_kind(&f.name) {
                                                let loading = self.drive_previewing.as_deref() == Some(f.id.as_str());
                                                let label = if loading { "加载中" } else { "预览" };
                                                let resp = ui
                                                    .add_enabled_ui(!loading, |ui| button_w(ui, &pal, label, Btn::Soft, 56.0))
                                                    .inner
                                                    .on_hover_text(format!("预览{}（使用系统默认程序打开）", kind));
                                                if resp.clicked() {
                                                    preview_entry = Some(f.clone());
                                                }
                                            }
                                        }
                                    });
                                },
                            );
                            // 非多选：单击文件夹进入、双击文件直接下载；多选：单击整行勾选 / 取消
                            if row_resp.clicked() {
                                if multi {
                                    sel_change = Some((f.id.clone(), !is_sel));
                                } else if f.is_dir {
                                    enter = Some((f.id.clone(), f.name.clone()));
                                }
                            }
                            if row_resp.double_clicked() && !multi && !f.is_dir {
                                dl = vec![f.clone()];
                            }
                            // 右键菜单与行尾「更多」保持一致（下载单独放在行上）
                            row_resp.context_menu(|ui| {
                                ui.set_min_width(150.0);
                                if f.is_dir {
                                    if ui.button("进入").clicked() {
                                        enter = Some((f.id.clone(), f.name.clone()));
                                        ui.close_menu();
                                    }
                                }
                                if ui.button("重命名").clicked() {
                                    start_rename = Some(f.clone());
                                    ui.close_menu();
                                }
                                if ui.button("移动到…").clicked() {
                                    move_single = Some(f.clone());
                                    ui.close_menu();
                                }
                                if ui.button("分享").clicked() {
                                    share_entry = Some(f.clone());
                                    ui.close_menu();
                                }
                                if ui.button("复制名称").clicked() {
                                    copied = Some(f.name.clone());
                                    ui.ctx().copy_text(f.name.clone());
                                    ui.close_menu();
                                }
                                if ui.button("多选").clicked() {
                                    multi_on = true;
                                    sel_change = Some((f.id.clone(), true));
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui.button(RichText::new("删除").color(pal.danger)).clicked() {
                                    del_single = Some(f.clone());
                                    ui.close_menu();
                                }
                            });
                            ui.add_space(8.0);
                        }
                    });
                });
        });
        // 键盘快捷键：Esc / Backspace 返回上一级（根目录下 Esc 返回账号列表），F5 刷新，Ctrl+A 全选，Delete 删除所选
        if !ctx.wants_keyboard_input() && self.drive_edit.is_none() && !self.drive_creating {
            let (esc, backspace, f5, del, sel_all_k) = ctx.input(|i| {
                (
                    i.key_pressed(egui::Key::Escape),
                    i.key_pressed(egui::Key::Backspace),
                    i.key_pressed(egui::Key::F5),
                    i.key_pressed(egui::Key::Delete),
                    i.modifiers.command && i.key_pressed(egui::Key::A),
                )
            });
            let is_multi = self.drive_multi;
            if f5 {
                refresh = true;
            }
            if sel_all_k && is_multi {
                toggle_all = true;
            }
            if del && is_multi && self.drive_confirm_del.is_empty() {
                let q = self.drive_search.trim().to_lowercase();
                let sel: Vec<drive::Entry> = d
                    .files
                    .iter()
                    .filter(|f| d.selected.contains(&f.id) && (q.is_empty() || f.name.to_lowercase().contains(&q)))
                    .cloned()
                    .collect();
                if !sel.is_empty() {
                    self.drive_confirm_del = sel;
                }
            }
            if !self.drive_confirm_del.is_empty() {
                // 删除确认弹窗打开时，Esc 只关闭弹窗，不触发退出多选或返回上级
            } else if esc && is_multi {
                // 多选模式下 Esc 先退出多选，不返回上级
                multi_off = true;
            } else if esc || backspace {
                if !d.trail.is_empty() {
                    goto = Some(d.trail[..d.trail.len() - 1].to_vec());
                    self.drive_confirm_del.clear();
                } else if esc {
                    back_accounts = true;
                }
            }
        }
        if sort_cycle {
            self.drive_sort = (self.drive_sort + 1) % 4;
        }
        if let Some(n) = copied {
            self.toast(format!("已复制文件名：{}", shorten(&n, 30)), ToastKind::Ok);
        }
        if multi_on {
            self.drive_multi = true;
        }
        if multi_off {
            self.drive_multi = false;
            if let YunxUi::Drive(cur) = &mut self.yunx_state {
                cur.selected.clear();
            }
        }
        if let Some(e) = move_single {
            self.drive_move_open(ctx, vec![e]);
        }
        if move_selected {
            let q = self.drive_search.trim().to_lowercase();
            let sel: Vec<drive::Entry> = d
                .files
                .iter()
                .filter(|f| d.selected.contains(&f.id) && (q.is_empty() || f.name.to_lowercase().contains(&q)))
                .cloned()
                .collect();
            self.drive_move_open(ctx, sel);
        }
        if let Some(e) = share_entry {
            self.yunx_drive_share(ctx, e);
        }
        if let Some((id, name)) = enter {
            let mut trail = d.trail.clone();
            trail.push((id, name));
            self.yunx_enter_dir(ctx, trail);
        }
        if let Some(trail) = goto {
            self.yunx_enter_dir(ctx, trail);
        }
        if let Some((id, on)) = sel_change {
            if let YunxUi::Drive(cur) = &mut self.yunx_state {
                if on {
                    cur.selected.insert(id);
                } else {
                    cur.selected.remove(&id);
                }
            }
        }
        if toggle_all {
            let q = self.drive_search.trim().to_lowercase();
            if let YunxUi::Drive(cur) = &mut self.yunx_state {
                let ids: Vec<String> = cur
                    .files
                    .iter()
                    .filter(|f| q.is_empty() || f.name.to_lowercase().contains(&q))
                    .map(|f| f.id.clone())
                    .collect();
                let all_sel = !ids.is_empty() && ids.iter().all(|id| cur.selected.contains(id));
                if all_sel {
                    for id in &ids {
                        cur.selected.remove(id);
                    }
                } else {
                    for id in ids {
                        cur.selected.insert(id);
                    }
                }
            }
        }
        if clear_search {
            self.drive_search.clear();
        }
        if start_create {
            self.drive_creating = true;
            self.drive_new_name.clear();
        }
        if create_cancel {
            self.drive_creating = false;
            self.drive_new_name.clear();
        }
        if create_ok {
            self.yunx_drive_mkdir(ctx);
        }
        if let Some(e) = start_rename {
            self.drive_edit = Some((e.id.clone(), e.name.clone()));
        }
        if rename_cancel {
            self.drive_edit = None;
        }
        if rename_ok {
            self.yunx_drive_rename(ctx);
        }
        if let Some(e) = del_single {
            self.drive_confirm_del = vec![e];
        }
        if del_cancel {
            self.drive_confirm_del.clear();
        }
        if del_confirm {
            self.yunx_drive_delete(ctx);
        }
        if refresh {
            self.yunx_refresh(ctx);
        }
        if let Some(e) = preview_entry {
            self.yunx_drive_preview(ctx, e);
        }
        if !dl.is_empty() {
            self.yunx_drive_download(ctx, dl);
        }
        if back_accounts {
            self.yunx_leave_drive();
        }
        if upload_pick {
            // 原生「选择文件」对话框（多选）；阻塞等待用户选择，返回后提交到当前目录
            let picked = util::pick_files(None, "选择要上传到网盘的文件（可多选）");
            if !picked.is_empty() {
                self.drive_upload_submit(ctx, picked);
            }
        }
    }

    fn yunx_accounts_view(&mut self, ctx: &egui::Context, ui: &mut Ui, pal: &Palette, plats: &[yunx::AccountPlatform]) {
        // 首次进入账号页时异步校验各平台主账号：昵称 / 登录账号 / 空间容量 / 是否失效
        if !self.pan_info_loaded && !self.pan_info_busy {
            self.pan_info_loaded = true;
            self.start_pan_refresh(ctx, None);
        }
        section_title(ui, pal, "云盘账号");
        ui.horizontal(|ui| {
            pill(
                ui,
                &format!("已登录 {}/{}", self.pan_login.logged_count(plats), plats.len()),
                pal.accent_bg,
                pal.accent,
            );
            if self.pan_info_busy {
                pill(ui, "正在刷新账号信息…", pal.sky_bg, pal.sky);
            }
            ui.label(reg(
                "每个平台可登录多个账号；主账号用于列目录 / 转存 / 下载 / 解析；多账号可在「更多」里开启并列展开",
                11.5,
                pal.muted,
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button_w(ui, pal, "刷新", Btn::Ghost, 56.0)
                    .on_hover_text("重新校验登录态并刷新昵称 / 空间容量")
                    .clicked()
                    && !self.pan_info_busy
                {
                    self.pan_infos.clear();
                    self.start_pan_refresh(ctx, None);
                }
            });
        });
        ui.add_space(4.0);
        let mut toggle: Option<String> = None;
        let mut save_p: Option<(String, String)> = None;
        let mut web_start: Option<String> = None;
        let mut drive_open: Option<String> = None;
        let mut modal_open: Option<String> = None;
        let mut modal_account: Option<String> = None;
        let mut enter_account: Option<(String, String)> = None;
        let mut login_open: Option<String> = None;
        let mut web_cancel = false;
        let mut cancel = false;
        let active_key = self.pan_web.as_ref().map(|s| s.key.to_string());
        // 云盘账号 + 视频账号共用同一套卡片与登录 / 手动 Cookie 流程；视频账号单独分组显示
        let video_plats = yunx::video_account_platforms();
        let video_logged_n = self.pan_login.logged_count(&video_plats);
        let video_total = video_plats.len();
        // 已登录账号的网盘优先排在前面，其余保持原有顺序
        let mut drive_plats: Vec<&yunx::AccountPlatform> = plats.iter().collect();
        drive_plats.sort_by_key(|p| !self.pan_login.logged_in(p.key));
        let all_plats: Vec<(&yunx::AccountPlatform, bool)> = drive_plats
            .into_iter()
            .map(|p| (p, false))
            .chain(video_plats.iter().map(|p| (p, true)))
            .collect();
        let mut sa = ScrollArea::vertical().auto_shrink([false; 2]).id_salt("yunx_acc_scroll");
        if self.demo_scroll > 0.0 {
            sa = sa.vertical_scroll_offset(self.demo_scroll);
        }
        sa.show(ui, |ui| {
            let mut video_header_shown = false;
            for &(p, is_video) in &all_plats {
                if is_video && !video_header_shown {
                    video_header_shown = true;
                    ui.add_space(10.0);
                    section_title(ui, pal, "视频账号");
                    ui.horizontal(|ui| {
                        pill(
                            ui,
                            &format!("已登录 {}/{}", video_logged_n, video_total),
                            pal.accent_bg,
                            pal.accent,
                        );
                    });
                    ui.add_space(4.0);
                }
                let logged = self.pan_login.logged_in(p.key);
                let editing = self.pan_edit_platform == p.key;
                let web_supported = weblogin::spec_for(p.key).is_some();
                let can_drive = drive::platform_of_key(p.key).map(drive::is_drive_platform).unwrap_or(false);
                let pwd_supported = drive::platform_of_key(p.key).map(drive::supports_password_login).unwrap_or(false);
                let web_active = active_key.as_deref() == Some(p.key);
                let other_web_active = active_key.is_some() && !web_active;
                let accounts = self.pan_login.accounts_of(p.key);
                let primary = accounts.first().cloned();
                let info = primary.as_ref().and_then(|a| self.pan_infos.get(&a.id).cloned());
                let invalid = info.as_ref().and_then(|i| i.valid) == Some(false);
                let pan_logo = self.pan_logos.get(p.key).cloned();
                let side_by_side = accounts.len() > 1
                    && self.pan_login.side_by_side(p.key)
                    && !editing
                    && !web_active;
                if side_by_side {
                    let primary_id = self.pan_login.primary_id(p.key);
                    for a in &accounts {
                        let is_primary = a.id == primary_id;
                        let ainfo = self.pan_infos.get(&a.id).cloned();
                        let ainvalid = ainfo.as_ref().and_then(|i| i.valid) == Some(false);
                        let mut card_hover = false;
                        let card_frame = egui::Frame::new()
                            .fill(pal.panel)
                            .stroke(Stroke::new(
                                1.0,
                                if ainvalid { pal.warn } else { pal.border },
                            ))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let left = ui
                                        .horizontal(|ui| {
                                            let (chip_slot, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                                            let gap = ui.spacing().item_spacing.x;
                                            let (reserve, n_btn) = (60.0 + 92.0, 2usize);
                                            let text_w = (ui.available_width() - reserve - gap * n_btn as f32).max(140.0);
                                            let text_col = ui.allocate_ui_with_layout(
                                                Vec2::new(text_w, 44.0),
                                                Layout::top_down(Align::Min),
                                                |ui| {
                                                    ui.set_max_width(text_w);
                                                    ui.set_min_width(text_w);
                                                    ui.set_min_height(44.0);
                                                    ui.spacing_mut().item_spacing.y = 3.0;
                                                    // 显示名：备注 > 昵称 > 脱敏后的登录账号（与安卓卡片一致放在标题行）；手机号昵称同样脱敏
                                                    let name = {
                                                        let n = a.display_name();
                                                        if n.is_empty() {
                                                            "已登录账号".to_string()
                                                        } else if a.remark.trim().is_empty() && drive::raw_phone_digits(&n).is_some() {
                                                            drive::mask_raw_phone(&n)
                                                        } else if a.remark.trim().is_empty() && a.nickname.trim().is_empty() {
                                                            drive::mask_account(&n)
                                                        } else {
                                                            n
                                                        }
                                                    };
                                                    ui.horizontal(|ui| {
                                                        ui.label(bold(p.label, 14.0, pal.text));
                                                        if name != "已登录账号" {
                                                            ui.add(egui::Label::new(reg(
                                                                name,
                                                                12.0,
                                                                if ainvalid { pal.warn } else { pal.muted },
                                                            )).truncate());
                                                        }
                                                        pill(ui, "已登录", pal.ok_bg, pal.ok);
                                                        if is_primary {
                                                            pill(ui, "主账号", pal.accent_bg, pal.accent);
                                                        } else {
                                                            pill(ui, "子账号", pal.panel_hover, pal.muted);
                                                        }
                                                    });
                                                    let acct_txt = {
                                                        let acc = ainfo
                                                            .as_ref()
                                                            .map(|i| i.account.clone())
                                                            .filter(|s| !s.is_empty())
                                                            .unwrap_or_else(|| a.account.clone());
                                                        if acc.trim().is_empty()
                                                            || (p.key == "webdav" && (acc.starts_with("http://") || acc.starts_with("https://")))
                                                        {
                                                            String::new()
                                                        } else {
                                                            format!("· {}", drive::mask_account(&acc))
                                                        }
                                                    };
                                                    let usage = ainfo.as_ref().and_then(|inf| {
                                                        match (inf.used, inf.total) {
                                                            (Some(used), Some(total)) if total > 0 => Some((used, total)),
                                                            _ => None,
                                                        }
                                                    });
                                                    let unlimited = !ainvalid && ainfo.as_ref().map(|i| i.unlimited).unwrap_or(false);
                                                    ui.horizontal_centered(|ui| {
                                                        if !acct_txt.is_empty() {
                                                            ui.add(egui::Label::new(reg(acct_txt, 11.5, pal.muted)).truncate());
                                                        }
                                                        if ainvalid {
                                                            pill(ui, "登录态失效", pal.warn_bg, pal.warn);
                                                        }
                                                        if let Some((used, total)) = usage {
                                                            let frac = (used as f64 / total as f64).clamp(0.0, 1.0) as f32;
                                                            ui.add_space(4.0);
                                                            progress_bar(ui, pal, frac, 84.0);
                                                            ui.add(egui::Label::new(reg(
                                                                format!(
                                                                    "已用 {} / {}（{:.0}%）",
                                                                    util::fmt_bytes(used),
                                                                    util::fmt_bytes(total),
                                                                    frac * 100.0
                                                                ),
                                                                11.0,
                                                                pal.muted,
                                                            )).truncate());
                                                        } else if unlimited {
                                                            ui.add(egui::Label::new(reg("存储空间：不限", 11.5, pal.muted)).truncate());
                                                        }
                                                    });
                                                },
                                            );
                                            pan_logo_paint_at(
                                                ui,
                                                egui::pos2(chip_slot.center().x, text_col.response.rect.center().y),
                                                pan_logo.as_ref(),
                                                p.label,
                                                true,
                                                &pal,
                                                34.0,
                                            );
                                        })
                                        .response;
                                    if can_drive {
                                        let lr = left
                                            .interact(Sense::click())
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(if is_primary {
                                                "点击卡片直接进入网盘"
                                            } else {
                                                "点击进入该账号网盘（会将其设为主账号）"
                                            });
                                        card_hover = lr.hovered();
                                        if lr.clicked() {
                                            enter_account = Some((p.key.to_string(), a.id.clone()));
                                        }
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if can_drive {
                                            if button_w(ui, pal, "进入网盘", Btn::Primary, 92.0)
                                                .on_hover_text(if is_primary {
                                                    "使用主账号进入网盘"
                                                } else {
                                                    "切换为主账号并进入网盘"
                                                })
                                                .clicked()
                                            {
                                                enter_account = Some((p.key.to_string(), a.id.clone()));
                                            }
                                        } else if button_w(ui, pal, "账号信息", Btn::Soft, 92.0).clicked() {
                                            modal_open = Some(p.key.to_string());
                                            modal_account = Some(a.id.clone());
                                        }
                                        if button_w(ui, pal, "更多", Btn::Ghost, 60.0)
                                            .on_hover_text("账号详情：登录信息、多账号并列展开、退出登录")
                                            .clicked()
                                        {
                                            modal_open = Some(p.key.to_string());
                                            modal_account = Some(a.id.clone());
                                        }
                                    });
                                });
                            });
                        if card_hover {
                            ui.painter().rect_stroke(
                                card_frame.response.rect,
                                CornerRadius::same(8),
                                Stroke::new(1.5, pal.accent),
                                egui::StrokeKind::Inside,
                            );
                        }
                        ui.add_space(6.0);
                    }
                    continue;
                }
                let mut card_hover = false;
                let card_frame = egui::Frame::new()
                    .fill(pal.panel)
                    .stroke(Stroke::new(
                        if editing || web_active { 1.5 } else { 1.0 },
                        if editing || web_active {
                            pal.accent
                        } else if invalid {
                            pal.warn
                        } else {
                            pal.border
                        },
                    ))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            // 左侧（图标 + 文字列）单独成组：已登录且支持网盘的卡片整块可点，直接进入网盘
                            let left = ui
                                .horizontal(|ui| {
                            // 先占住 logo 槽位，待左侧文字列绘制完成后按其高度垂直居中绘制（避免仅顶部对齐）
                            let (chip_slot, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                            // 右侧按钮组会占用固定宽度（外加与左侧文字列的 1 个间隔）：先预留出来，
                            // 左侧文字列限制在该宽度内自动换行，避免长描述 / 进度行一直延伸到按钮下面造成重叠。
                            let gap = ui.spacing().item_spacing.x;
                            let (reserve, n_btn) = if web_active {
                                (84.0 + 112.0, 2)
                            } else if logged {
                                (60.0 + 92.0, 2)
                            } else {
                                let mut w = 0.0;
                                let mut n = 0;
                                if web_supported || pwd_supported { w += 88.0; n += 1; }
                                if SHOW_MANUAL_CRED_ENTRY && (web_supported || pwd_supported || can_drive) { w += 96.0; n += 1; }
                                (w, n.max(1))
                            };
                            let text_w = (ui.available_width() - reserve - gap * n_btn as f32).max(140.0);
                            let text_col = ui.allocate_ui_with_layout(
                                Vec2::new(text_w, 44.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                ui.set_max_width(text_w);
                                ui.set_min_width(text_w);
                                // 网盘卡片固定两行：标题徽章行 + 账号/容量信息行，统一高度 44
                                ui.set_min_height(44.0);
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.horizontal(|ui| {
                                    ui.label(bold(p.label, 14.0, pal.text));
                                    if logged {
                                        if let Some(a) = &primary {
                                            // 显示名：备注 > 昵称 > 脱敏后的登录账号；位置对齐安卓卡片（标题行右侧）
                                            let n = a.display_name();
                                            let shown = if n.is_empty() {
                                                "已登录账号".to_string()
                                            } else if a.remark.trim().is_empty() && drive::raw_phone_digits(&n).is_some() {
                                                drive::mask_raw_phone(&n)
                                            } else if a.remark.trim().is_empty() && a.nickname.trim().is_empty() {
                                                drive::mask_account(&n)
                                            } else {
                                                n
                                            };
                                            if shown != "已登录账号" {
                                                ui.add(egui::Label::new(reg(
                                                    shown,
                                                    12.0,
                                                    if invalid { pal.warn } else { pal.muted },
                                                )).truncate());
                                            }
                                        }
                                    }
                                    if logged && accounts.len() > 1 {
                                        pill(ui, &format!("{} 个账号", accounts.len()), pal.accent_bg, pal.accent);
                                    }
                                });
                                if logged {
                                    if let Some(a) = &primary {
                                        let acct_txt = {
                                            let acc = info
                                                .as_ref()
                                                .map(|i| i.account.clone())
                                                .filter(|s| !s.is_empty())
                                                .unwrap_or_else(|| a.account.clone());
                                            if acc.trim().is_empty()
                                                || (p.key == "webdav" && (acc.starts_with("http://") || acc.starts_with("https://")))
                                            {
                                                String::new()
                                            } else {
                                                format!("· {}", drive::mask_account(&acc))
                                            }
                                        };
                                        let usage = info.as_ref().and_then(|inf| {
                                            match (inf.used, inf.total) {
                                                (Some(used), Some(total)) if total > 0 => Some((used, total)),
                                                _ => None,
                                            }
                                        });
                                        let unlimited = !invalid && info.as_ref().map(|i| i.unlimited).unwrap_or(false);
                                        // 第二行：登录账号 / 登录态 + 容量（或「存储空间：不限」）
                                        ui.horizontal_centered(|ui| {
                                            if !acct_txt.is_empty() {
                                                ui.add(egui::Label::new(reg(acct_txt.clone(), 11.5, pal.muted)).truncate());
                                            }
                                            if invalid {
                                                pill(ui, "登录态失效", pal.warn_bg, pal.warn);
                                            }
                                            if let Some((used, total)) = usage {
                                                let frac = (used as f64 / total as f64).clamp(0.0, 1.0) as f32;
                                                ui.add_space(4.0);
                                                progress_bar(ui, pal, frac, 84.0);
                                                ui.add(egui::Label::new(reg(
                                                    format!(
                                                        "已用 {} / {}（{:.0}%）",
                                                        util::fmt_bytes(used),
                                                        util::fmt_bytes(total),
                                                        frac * 100.0
                                                    ),
                                                    11.0,
                                                    pal.muted,
                                                )).truncate());
                                            } else if unlimited {
                                                ui.add(egui::Label::new(reg("存储空间：不限", 11.5, pal.muted)).truncate());
                                            } else if acct_txt.is_empty() && !invalid {
                                                ui.add(egui::Label::new(reg("已登录", 11.5, pal.muted)).truncate());
                                            }
                                        });
                                    }
                                } else {
                                    let desc = if is_video {
                                        if SHOW_MANUAL_CRED_ENTRY {
                                            "点「去登录」自动获取登录 Cookie，也可手动粘贴"
                                        } else {
                                            "点「去登录」自动获取登录 Cookie"
                                        }
                                    } else if pwd_supported && web_supported {
                                        if SHOW_MANUAL_CRED_ENTRY {
                                            "点「去登录」：支持账号密码登录（自动换取登录凭据），也可网页登录 / 手动粘贴 Cookie"
                                        } else {
                                            "点「去登录」：支持账号密码登录或网页登录"
                                        }
                                    } else if web_supported {
                                        if SHOW_MANUAL_CRED_ENTRY {
                                            "点「去登录」弹出内置浏览器，登录后自动获取登录态；登录后可进入网盘浏览、下载、编辑文件"
                                        } else {
                                            "点「去登录」打开官方登录页，登录后自动获取登录态"
                                        }
                                    } else if p.key == "webdav" {
                                        if SHOW_MANUAL_CRED_ENTRY {
                                            "点「去登录」填写服务器地址、用户名和密码（应用密码）并连接保存；WebDAV 是协议而非网站，没有统一登录页，因此无法自动获取 Cookie（支持坚果云 / Nextcloud / Alist / 群晖 / 绿联 NAS）"
                                        } else {
                                            "点「去登录」填写服务器地址、用户名和密码并连接保存"
                                        }
                                    } else if pwd_supported {
                                        if SHOW_MANUAL_CRED_ENTRY {
                                            "点「去登录」使用官方账号密码自动换取登录凭证；也可点「手动凭证」粘贴官网生成的凭证"
                                        } else {
                                            "点「去登录」使用官方账号密码登录"
                                        }
                                    } else if p.key == "chengtong" {
                                        "点「去登录」使用官方账号密码登录"
                                    } else if p.key == "guangya" {
                                        "点「去登录」使用官方账号登录"
                                    } else if p.key == "webdav" {
                                        "点「去登录」填写服务器地址、用户名和应用密码"
                                    } else if p.embed {
                                        if SHOW_MANUAL_CRED_ENTRY {
                                            "该平台暂不支持网页登录：可手动粘贴 Cookie 后解析分享直链"
                                        } else {
                                            "该平台暂不支持网页登录"
                                        }
                                    } else {
                                        "该平台暂不支持网页登录"
                                    };
                                    ui.add(egui::Label::new(reg(desc, 11.5, pal.muted)).truncate());
                                    if editing && self.pan_add_new {
                                        pill(ui, "将保存为「添加账号」的新账号（不影响主账号）", pal.accent_bg, pal.accent);
                                    }
                                }
                            });
                            pan_logo_paint_at(
                                ui,
                                egui::pos2(chip_slot.center().x, text_col.response.rect.center().y),
                                pan_logo.as_ref(),
                                p.label,
                                logged,
                                &pal,
                                34.0,
                            );
                                })
                                .response;
                            // 已登录且支持网盘时，左侧卡片区域整块可点：单击直接进入网盘
                            if logged && can_drive && !web_active && !editing {
                                let lr = left
                                    .interact(Sense::click())
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("点击卡片直接进入网盘");
                                card_hover = lr.hovered();
                                if lr.clicked() {
                                    drive_open = Some(p.key.to_string());
                                }
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if web_active {
                                    if button_w(ui, pal, "取消登录", Btn::Ghost, 84.0).clicked() {
                                        web_cancel = true;
                                    }
                                    pill(ui, "等待网页登录…", pal.accent_bg, pal.accent);
                                } else if logged {
                                    if button_w(ui, pal, "更多", Btn::Ghost, 60.0)
                                        .on_hover_text("账号详情：登录信息、多账号并列展开、退出登录")
                                        .clicked()
                                    {
                                        modal_open = Some(p.key.to_string());
                                    }
                                    if can_drive {
                                        if button_w(ui, pal, "进入网盘", Btn::Primary, 92.0).clicked() {
                                            drive_open = Some(p.key.to_string());
                                        }
                                    } else if button_w(ui, pal, "账号信息", Btn::Soft, 92.0).clicked() {
                                        modal_open = Some(p.key.to_string());
                                    }
                                } else {
                                    if web_supported || pwd_supported {
                                        if button_w(ui, pal, "去登录", Btn::Primary, 88.0).clicked() {
                                            web_start = Some(if other_web_active { "__busy__".into() } else { p.key.to_string() });
                                        }
                                    }
                                    let mlbl = if editing {
                                        "收起"
                                    } else if matches!(p.key, "chengtong" | "guangya" | "webdav") {
                                        "手动凭证"
                                    } else {
                                        "手动 Cookie"
                                    };
                                    if SHOW_MANUAL_CRED_ENTRY
                                        && (web_supported || pwd_supported || can_drive)
                                        && button_w(ui, pal, mlbl, Btn::Ghost, 96.0).clicked()
                                    {
                                        toggle = Some(p.key.to_string());
                                    }
                                }
                            });
                        });
                        if web_active {
                            ui.add_space(6.0);
                            egui::Frame::new()
                                .fill(pal.accent_bg)
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(reg(
                                        format!(
                                            "已在独立窗口打开 {} 登录页：扫码 / 验证码登录成功后会自动获取并保存登录信息并关闭窗口；关闭窗口或点「取消登录」可放弃。",
                                            p.label
                                        ),
                                        11.5,
                                        pal.accent,
                                    ));
                                });
                        }
                        if editing {
                            ui.add_space(8.0);
                            egui::Frame::new()
                                .fill(pal.panel_hover)
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    let cred_word = if matches!(p.key, "chengtong" | "guangya" | "webdav") { "凭证" } else { "Cookie" };
                                    ui.label(bold(
                                        if self.pan_add_new {
                                            format!("如何获取 {}（手动兜底，保存为新账号）", cred_word)
                                        } else {
                                            format!("如何获取 {}（手动兜底）", cred_word)
                                        },
                                        12.5,
                                        pal.text,
                                    ));
                                    ui.add(egui::Label::new(reg(p.hint, 11.5, pal.text2)).wrap());
                                });
                            ui.add_space(6.0);
                            ui.add(
                                egui::TextEdit::multiline(&mut self.pan_cookie_edit)
                                    .desired_rows(3)
                                    .hint_text(hint(
                                        if p.key == "chengtong" {
                                            format!("粘贴{} session token…", p.label)
                                        } else if matches!(p.key, "guangya" | "webdav") {
                                            format!("粘贴{}配置 JSON…", p.label)
                                        } else {
                                            format!("粘贴{} Cookie…", p.label)
                                        },
                                        &pal,
                                    ))
                                    .desired_width(f32::INFINITY),
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                let save_label = if p.embed || can_drive { "保存并校验" } else { "保存 Cookie" };
                                if button(ui, pal, save_label, Btn::Primary).clicked() {
                                    save_p = Some((p.key.to_string(), p.label.to_string()));
                                }
                                if button(ui, pal, "取消", Btn::Ghost).clicked() {
                                    cancel = true;
                                }
                            });
                        }
                    });
                if card_hover {
                    ui.painter().rect_stroke(
                        card_frame.response.rect,
                        CornerRadius::same(8),
                        Stroke::new(1.5, pal.accent),
                        egui::StrokeKind::Inside,
                    );
                }
            ui.add_space(6.0);
            }
        });
        if let Some((k, id)) = enter_account {
            if self.pan_login.primary_id(&k) != id {
                if self.pan_login.set_primary(&k, &id) {
                    yunx::save_login(&self.pan_login);
                }
            }
            drive_open = Some(k);
        }
        if let (Some(k), Some(id)) = (modal_open.clone(), modal_account.take()) {
            if self.pan_login.primary_id(&k) != id && self.pan_login.set_primary(&k, &id) {
                yunx::save_login(&self.pan_login);
            }
        }
        if let Some(k) = drive_open {
            if let Some(pl) = drive::platform_of_key(&k) {
                if drive::is_logged(pl) {
                    self.yunx_drive_open(ctx, pl);
                } else {
                    self.toast(format!("{} 还没有登录，请先点「去登录」", pl.label()), ToastKind::Warn);
                }
            }
        }
        if let Some(k) = modal_open {
            self.pan_modal = k;
            self.pan_modal_expand = false;
            self.pan_rename = None;
            self.pan_kick_confirm.clear();
        }
        if let Some(k) = toggle {
            if self.pan_edit_platform == k {
                self.pan_edit_platform.clear();
                self.pan_add_new = false;
            } else {
                self.pan_edit_platform = k.clone();
                self.pan_cookie_edit = self.pan_login.get(&k);
                self.pan_add_new = false;
            }
        }
        if cancel {
            self.pan_edit_platform.clear();
            self.pan_add_new = false;
        }
        if let Some(k) = web_start {
            if k == "__busy__" {
                self.toast("当前已有登录窗口，请先完成或取消", ToastKind::Warn);
            } else {
                self.pan_begin_login(ctx, &k, false);
            }
        }
        if web_cancel {
            if let Some(s) = &self.pan_web {
                s.cancel.store(true, Ordering::Relaxed);
            }
        }
        if let Some((k, label)) = save_p {
            let ck = self.pan_cookie_edit.trim().to_string();
            if ck.is_empty() {
                self.toast("请先粘贴 Cookie", ToastKind::Warn);
            } else {
                let add_new = self.pan_add_new;
                self.pan_add_new = false;
                let id = self.pan_login.add_account(&k, &ck, add_new, "cookie", "");
                yunx::save_login(&self.pan_login);
                self.pan_edit_platform.clear();
                self.pan_cookie_edit.clear();
                let can_check = drive::platform_of_key(&k).map(drive::is_drive_platform).unwrap_or(false);
                let word = if matches!(k.as_str(), "chengtong" | "guangya" | "webdav") { "凭证" } else { "Cookie" };
                if can_check {
                    self.start_pan_refresh(ctx, Some((k.clone(), id)));
                    self.toast(format!("已保存 {} {}，正在校验并获取账号信息…", label, word), ToastKind::Info);
                } else {
                    self.toast(format!("已保存 {} {}（该平台暂不支持在线校验）", label, word), ToastKind::Ok);
                }
            }
        }
    }

    /// 开始一次云盘登录：支持账密的平台弹账密登录框（内含网页登录 / 手动 Cookie 入口），其余走网页登录或手动 Cookie
    fn pan_begin_login(&mut self, ctx: &egui::Context, key: &str, new_account: bool) {
        self.pan_add_new = new_account;
        let pwd_supported = drive::platform_of_key(key).map(drive::supports_password_login).unwrap_or(false);
        if pwd_supported {
            self.pan_pwd_key = key.to_string();
            self.pan_pwd_name.clear();
            self.pan_pwd_url.clear();
            self.pan_pwd_user.clear();
            self.pan_pwd_pass.clear();
            if key == "webdav" && !new_account {
                let (u, usr, pw, name) = drive::webdav_prefill(&self.pan_login.get(key));
                self.pan_pwd_name = name;
                self.pan_pwd_url = u;
                self.pan_pwd_user = usr;
                self.pan_pwd_pass = pw;
            }
        } else if let Some(spec) = weblogin::spec_for(key) {
            if self.pan_web.is_some() {
                self.toast("当前已有登录窗口，请先完成或取消", ToastKind::Warn);
                return;
            }
            self.pan_web = Some(weblogin::start(ctx, spec));
            self.toast(format!("已打开 {} 登录窗口，请在弹窗中完成登录", spec.label), ToastKind::Info);
        } else {
            self.pan_edit_platform = key.to_string();
            self.pan_cookie_edit = if new_account { String::new() } else { self.pan_login.get(key) };
        }
    }

    /// 异步校验云盘账号：拉取昵称 / 登录账号 / 空间容量并回填（only=None 刷新全部平台主账号）
    fn start_pan_refresh(&mut self, ctx: &egui::Context, only: Option<(String, String)>) {
        let mut targets: Vec<(String, String, yunx::Platform, String)> = Vec::new();
        if let Some((key, id)) = only {
            if let Some(pl) = drive::platform_of_key(&key) {
                if drive::is_drive_platform(pl) {
                    if let Some(a) = self.pan_login.accounts_of(&key).into_iter().find(|a| a.id == id) {
                        if !a.cookie.trim().is_empty() {
                            targets.push((key, id, pl, a.cookie.clone()));
                        }
                    }
                }
            }
        } else {
            for p in yunx::account_platforms() {
                if let Some(pl) = drive::platform_of_key(p.key) {
                    if !drive::is_drive_platform(pl) {
                        continue;
                    }
                    for a in self.pan_login.accounts_of(p.key) {
                        if !a.cookie.trim().is_empty() {
                            targets.push((p.key.to_string(), a.id.clone(), pl, a.cookie.clone()));
                        }
                    }
                }
            }
        }
        if targets.is_empty() {
            return;
        }
        let tx = self.pan_info_tx.clone();
        self.pan_info_inflight += 1;
        self.pan_info_busy = true;
        let ui_c = ctx.clone();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            for (key, id, pl, cred) in targets {
                let mut info = drive::account_info(pl, &cred);
                // 首次登录后配额接口偶尔晚于登录态生效：校验有效但还没拿到容量时短退避重试一次
                if info.valid == Some(true)
                    && info.total.unwrap_or(0) == 0
                    && !info.unlimited
                    && drive::supports_quota_info(pl)
                {
                    std::thread::sleep(Duration::from_millis(1200));
                    let again = drive::account_info(pl, &cred);
                    if again.used.is_some() || again.total.unwrap_or(0) > 0 {
                        info = drive::AccountInfo {
                            nickname: if again.nickname.is_empty() { info.nickname } else { again.nickname },
                            account: if again.account.is_empty() { info.account } else { again.account },
                            ..again
                        };
                    }
                }
                out.push((key, id, info));
            }
            let _ = tx.send(out);
            ui_c.request_repaint();
        });
    }

    /// 账号详情弹窗（对应 YunX 账号页的账号弹窗）：登录信息、凭证预览复制、多账号管理
    fn pan_account_modal_ui(&mut self, ctx: &egui::Context) {
        if self.pan_modal.is_empty() {
            return;
        }
        let key = self.pan_modal.clone();
        let pal = self.pal.clone();
        let Some(p) = yunx::account_platforms()
            .into_iter()
            .chain(yunx::video_account_platforms())
            .find(|p| p.key == key)
        else {
            self.pan_modal.clear();
            return;
        };
        if !self.pan_login.logged_in(&key) {
            self.pan_modal.clear();
            return;
        }
        let accounts = self.pan_login.accounts_of(&key);
        let primary_id = self.pan_login.primary_id(&key);
        let primary = accounts.first().cloned().unwrap_or_default();
        let info = self.pan_infos.get(&primary.id).cloned();
        let can_drive = drive::platform_of_key(&key).map(drive::is_drive_platform).unwrap_or(false);
        let web_supported = weblogin::spec_for(&key).is_some();
        let pwd_supported = drive::platform_of_key(&key).map(drive::supports_password_login).unwrap_or(false);

        let mut close = false;
        let mut open_drive = false;
        let mut action: Option<(String, bool)> = None;
        let mut copied = false;
        let mut toggle_expand = false;
        let mut rename_start: Option<(String, String)> = None;
        let mut rename_cancel = false;
        let mut rename_save: Option<String> = None;
        let mut set_primary: Option<String> = None;
        let mut split_change: Option<bool> = None;
        let mut kick_ask: Option<String> = None;
        let mut kick_cancel = false;
        let mut kick_do: Option<String> = None;
        let expand = self.pan_modal_expand;
        let pan_logo = self.pan_logos.get(p.key).cloned();
        let mframe = egui::Frame::new()
            .fill(pal.panel)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(18));
        let _ = egui::Modal::new(egui::Id::new("pan_account_modal")).frame(mframe).show(ctx, |ui| {
            ui.set_width(480.0);
            // ---------- 标题栏：头像 + 显示名 + 平台 · 已登录 ----------
            ui.horizontal(|ui| {
                pan_logo_chip(ui, pan_logo.as_ref(), p.label, true, &pal, 42.0);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let name = {
                        let n = primary.display_name();
                        if n.is_empty() {
                            "已登录账号".to_string()
                        } else if primary.remark.trim().is_empty() && primary.nickname.trim().is_empty() {
                            drive::mask_account(&n)
                        } else {
                            n
                        }
                    };
                    ui.label(bold(name, 17.0, pal.text));
                    ui.horizontal(|ui| {
                        ui.label(reg(format!("{} · 已登录", p.label), 12.0, pal.ok));
                        if info.as_ref().and_then(|i| i.valid) == Some(false) {
                            pill(ui, "登录态失效", pal.warn_bg, pal.warn);
                        }
                    });
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let b = egui::Button::new(bold("×", 18.0, pal.muted))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(6))
                        .min_size(Vec2::splat(30.0));
                    if ui.add(b).on_hover_text("关闭").clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(10.0);

            // ---------- 登录信息卡片 ----------
            egui::Frame::new()
                .fill(pal.panel_hover)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let acct = info
                        .as_ref()
                        .map(|i| i.account.clone())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| primary.account.clone());
                    let acct_txt = if acct.trim().is_empty()
                        || (key == "webdav" && (acct.starts_with("http://") || acct.starts_with("https://")))
                    {
                        "—".to_string()
                    } else {
                        drive::mask_account(&acct)
                    };
                    if key == "webdav" {
                        let server = drive::webdav_prefill(&primary.cookie).0;
                        if !server.is_empty() {
                            info_row(ui, &pal, "服务器地址", &server);
                        }
                    }
                    info_row(ui, &pal, "登录账号", &acct_txt);
                    info_row(ui, &pal, "登录时间", &fmt_pan_time(primary.login_at));
                    info_row(ui, &pal, "登录方式", primary.via_label());
                    if let Some(inf) = &info {
                        if inf.unlimited && inf.valid == Some(true) {
                            info_row(ui, &pal, "空间容量", "不限");
                        } else if let (Some(used), Some(total)) = (inf.used, inf.total) {
                            if total > 0 {
                                let frac = (used as f64 / total as f64).clamp(0.0, 1.0) as f32;
                                ui.horizontal(|ui| {
                                    ui.label(reg("空间容量", 12.0, pal.muted));
                                    progress_bar(ui, &pal, frac, 150.0);
                                    ui.label(reg(
                                        format!("{} / {}", util::fmt_bytes(used), util::fmt_bytes(total)),
                                        11.5,
                                        pal.text2,
                                    ));
                                });
                            }
                        }
                    }
                    ui.add_space(2.0);
                    let cred_label = match key.as_str() {
                        "123" => "Token（authorToken）",
                        "xunlei" => "迅雷凭据（JSON）",
                        _ => "Cookie",
                    };
                    let total_chars = primary.cookie.chars().count();
                    ui.horizontal(|ui| {
                        ui.label(reg(cred_label, 12.0, pal.muted));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button_w(ui, &pal, "复制", Btn::Ghost, 52.0).clicked() {
                                ctx.copy_text(primary.cookie.clone());
                                copied = true;
                            }
                            if total_chars > 200
                                && button_w(ui, &pal, if expand { "收起" } else { "展开全部" }, Btn::Ghost, 72.0).clicked()
                            {
                                toggle_expand = true;
                            }
                        });
                    });
                    let preview = if expand || total_chars <= 200 {
                        primary.cookie.clone()
                    } else {
                        format!("{}…", primary.cookie.chars().take(200).collect::<String>())
                    };
                    egui::Frame::new()
                        .fill(pal.panel)
                        .corner_radius(CornerRadius::same(6))
                        .stroke(Stroke::new(1.0, pal.border))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(egui::Label::new(mono(preview, 11.0, pal.text2)).wrap());
                        });
                    if info.as_ref().and_then(|i| i.valid) == Some(false) {
                        let e = info.as_ref().map(|i| i.err.clone()).unwrap_or_default();
                        if !e.is_empty() {
                            ui.label(reg(format!("校验未通过：{}", e), 11.5, pal.warn));
                        }
                    }
                });
            ui.add_space(10.0);

            // ---------- 账号列表 ----------
            ui.horizontal(|ui| {
                ui.label(bold(format!("账号（{}）", accounts.len()), 13.5, pal.text));
                ui.label(reg("主账号用于列目录 / 转存 / 下载 / 解析", 11.5, pal.muted));
                if accounts.len() > 1 {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let on = self.pan_login.side_by_side(&key);
                        if button_w(ui, &pal, if on { "并列展开：开" } else { "并列展开：关" }, if on { Btn::Soft } else { Btn::Ghost }, 102.0)
                            .on_hover_text(if on {
                                "当前已开启：每个账号在账号页各自占一张独立卡片；点击关闭，恢复只显示主账号卡片"
                            } else {
                                "点击开启：每个账号在账号页各自占一张独立卡片并列展示，可分别查看容量 / 切换进入"
                            })
                            .clicked()
                        {
                            split_change = Some(!on);
                        }
                    });
                }
            });
            ui.add_space(4.0);
            for a in &accounts {
                let is_primary = a.id == primary_id;
                egui::Frame::new()
                    .fill(if is_primary { pal.accent_bg } else { pal.panel_hover })
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let renaming = self.pan_rename.as_ref().map(|(id, _)| id == &a.id).unwrap_or(false);
                        let dname = {
                            let n = a.display_name();
                            if n.is_empty() {
                                "账号".to_string()
                            } else if a.remark.trim().is_empty() && a.nickname.trim().is_empty() {
                                drive::mask_account(&n)
                            } else {
                                n
                            }
                        };
                        ui.horizontal(|ui| {
                            cat_chip(
                                ui,
                                &cat_char(&dname),
                                if is_primary { pal.accent } else { pal.panel },
                                if is_primary { pal.accent_text } else { pal.text2 },
                                30.0,
                            );
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                if renaming {
                                    if let Some((_, text)) = self.pan_rename.as_mut() {
                                        let te = ui.add(
                                            egui::TextEdit::singleline(text)
                                                .hint_text(hint("给这个账号起个名字（留空即恢复昵称）…", &pal))
                                                .desired_width(170.0),
                                        );
                                        te.request_focus();
                                    }
                                } else {
                                    ui.horizontal(|ui| {
                                        ui.label(bold(dname.clone(), 13.0, pal.text));
                                        if is_primary {
                                            pill(ui, "主账号", pal.accent, pal.accent_text);
                                        }
                                    });
                                }
                                ui.label(reg(
                                    format!(
                                        "{} · {}",
                                        a.via_label(),
                                        if a.login_at <= 0 { "登录时间未知".to_string() } else { fmt_pan_time(a.login_at) }
                                    ),
                                    11.0,
                                    pal.muted,
                                ));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if renaming {
                                    if button_w(ui, &pal, "保存", Btn::Primary, 52.0).clicked() {
                                        rename_save = Some(a.id.clone());
                                    }
                                    if button_w(ui, &pal, "取消", Btn::Ghost, 52.0).clicked() {
                                        rename_cancel = true;
                                    }
                                } else if self.pan_kick_confirm == a.id {
                                    if button_w(ui, &pal, "确认退出", Btn::Danger, 72.0).clicked() {
                                        kick_do = Some(a.id.clone());
                                    }
                                    if button_w(ui, &pal, "取消", Btn::Ghost, 52.0).clicked() {
                                        kick_cancel = true;
                                    }
                                } else {
                                    if button_w(ui, &pal, "退出", Btn::Ghost, 52.0).clicked() {
                                        kick_ask = Some(a.id.clone());
                                    }
                                    if button_w(ui, &pal, "改名", Btn::Ghost, 52.0).clicked() {
                                        rename_start = Some((a.id.clone(), a.remark.clone()));
                                    }
                                    if !is_primary && button_w(ui, &pal, "设为主账号", Btn::Soft, 84.0).clicked() {
                                        set_primary = Some(a.id.clone());
                                    }
                                }
                            });
                        });
                    });
                ui.add_space(4.0);
            }
            if button(ui, &pal, "＋ 添加账号", Btn::Soft).clicked() {
                action = Some(("add".to_string(), true));
            }
            ui.add_space(10.0);

            // ---------- 底部操作 ----------
            ui.horizontal(|ui| {
                if can_drive && button(ui, &pal, "进入网盘", Btn::Primary).clicked() {
                    open_drive = true;
                }
                if web_supported
                    && button(ui, &pal, "网页登录", Btn::Soft)
                        .on_hover_text("重新登录会覆盖主账号登录态")
                        .clicked()
                {
                    action = Some(("web".to_string(), false));
                }
                if pwd_supported
                    && button(ui, &pal, "账号密码登录", Btn::Soft)
                        .on_hover_text("重新登录会覆盖主账号登录态")
                        .clicked()
                {
                    action = Some(("pwd".to_string(), false));
                }
                if SHOW_MANUAL_CRED_ENTRY
                    && button(ui, &pal, if matches!(p.key, "chengtong" | "guangya" | "webdav") { "手动凭证" } else { "手动 Cookie" }, Btn::Ghost).clicked()
                {
                    action = Some(("cookie".to_string(), false));
                }
            });
            ui.add_space(4.0);
            ui.label(reg(
                "凭证只保存在本机；主账号被退出时，同平台剩余账号会自动补成主账号。多账号可在此界面右上角切换「并列展开」，让每个账号各自独立展示。",
                11.0,
                pal.muted,
            ));
        });

        if copied {
            self.toast("已复制到剪贴板", ToastKind::Ok);
        }
        if toggle_expand {
            self.pan_modal_expand = !self.pan_modal_expand;
        }
        if let Some((id, remark)) = rename_start {
            self.pan_rename = Some((id, remark));
            self.pan_kick_confirm.clear();
        }
        if rename_cancel {
            self.pan_rename = None;
        }
        if let Some(id) = rename_save {
            let text = self.pan_rename.take().map(|(_, s)| s).unwrap_or_default();
            if self.pan_login.rename(&key, &id, &text) {
                yunx::save_login(&self.pan_login);
                self.toast("备注已保存", ToastKind::Ok);
            }
        }
        if let Some(on) = split_change {
            self.pan_login.set_side_by_side(&key, on);
            yunx::save_login(&self.pan_login);
            if on {
                if !self.pan_info_busy {
                    self.start_pan_refresh(ctx, None);
                }
                self.toast("已开启多账号并列独立展示", ToastKind::Ok);
            } else {
                self.toast("已切换为仅展示主账号卡片", ToastKind::Info);
            }
        }
        if let Some(id) = set_primary {
            if self.pan_login.set_primary(&key, &id) {
                yunx::save_login(&self.pan_login);
                self.pan_rename = None;
                self.pan_kick_confirm.clear();
                self.toast("已切换主账号", ToastKind::Ok);
            }
        }
        if let Some(id) = kick_ask {
            self.pan_kick_confirm = id;
        }
        if kick_cancel {
            self.pan_kick_confirm.clear();
        }
        if let Some(id) = kick_do {
            self.pan_login.remove_account(&key, &id);
            yunx::save_login(&self.pan_login);
            self.pan_kick_confirm.clear();
            self.pan_rename = None;
            if self.pan_login.account_count(&key) == 0 {
                weblogin::clear_profile(&key);
                self.pan_modal.clear();
                self.toast(format!("已退出 {} 登录", p.label), ToastKind::Info);
            } else {
                self.toast("已退出该账号", ToastKind::Info);
            }
        }
        if open_drive {
            self.pan_modal.clear();
            if let Some(pl) = drive::platform_of_key(&key) {
                if drive::is_logged(pl) {
                    self.yunx_drive_open(ctx, pl);
                } else {
                    self.toast(format!("{} 还没有登录，请先登录", p.label), ToastKind::Warn);
                }
            }
        }
        if let Some((kind, new_account)) = action {
            self.pan_modal.clear();
            self.pan_rename = None;
            self.pan_kick_confirm.clear();
            match kind.as_str() {
                "add" => self.pan_begin_login(ctx, &key, true),
                "pwd" => self.pan_begin_login(ctx, &key, new_account),
                "web" => {
                    if let Some(spec) = weblogin::spec_for(&key) {
                        if self.pan_web.is_some() {
                            self.toast("当前已有登录窗口，请先完成或取消", ToastKind::Warn);
                        } else {
                            self.pan_add_new = new_account;
                            self.pan_web = Some(weblogin::start(ctx, spec));
                            self.toast(format!("已打开 {} 登录窗口，请在弹窗中完成登录", spec.label), ToastKind::Info);
                        }
                    }
                    return;
                }
                "cookie" => {
                    self.pan_add_new = new_account;
                    self.pan_edit_platform = key.clone();
                    self.pan_cookie_edit = if new_account { String::new() } else { self.pan_login.get(&key) };
                    return;
                }
                _ => return,
            }
        }
        if close {
            self.pan_modal.clear();
            self.pan_rename = None;
            self.pan_kick_confirm.clear();
        }
    }

    /// 账号密码登录弹窗（123 云盘 / 蓝奏云）
    fn pan_pwd_modal_ui(&mut self, ctx: &egui::Context) {
        if self.pan_pwd_key.is_empty() {
            return;
        }
        let key = self.pan_pwd_key.clone();
        let pal = self.pal.clone();
        let Some(p) = yunx::account_platforms().into_iter().find(|p| p.key == key) else {
            self.pan_pwd_key.clear();
            return;
        };
        let web_supported = weblogin::spec_for(&key).is_some();
        let adding = self.pan_add_new;
        let pan_logo = self.pan_logos.get(key.as_str()).cloned();
        let mut submit = false;
        let mut cancel = false;
        let mut go_web = false;
        let mut go_cookie = false;
        let mframe = egui::Frame::new()
            .fill(pal.panel)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(18));
        let _ = egui::Modal::new(egui::Id::new("pan_pwd_modal")).frame(mframe).show(ctx, |ui| {
            ui.set_width(430.0);
            ui.horizontal(|ui| {
                pan_logo_chip(ui, pan_logo.as_ref(), p.label, true, &pal, 40.0);
                ui.add_space(4.0);
                ui.label(bold(
                    if key == "webdav" {
                        if adding { "添加 WebDAV 连接".to_string() } else { "WebDAV 连接配置".to_string() }
                    } else if adding {
                        format!("添加{}账号", p.label)
                    } else {
                        format!("{}账号密码登录", p.label)
                    },
                    17.0,
                    pal.text,
                ));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let b = egui::Button::new(bold("×", 18.0, pal.muted))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(6))
                        .min_size(Vec2::splat(30.0));
                    if ui.add(b).on_hover_text("关闭").clicked() {
                        cancel = true;
                    }
                });
            });
            ui.add_space(6.0);
            egui::Frame::new()
                .fill(pal.panel_hover)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let enabled = !self.pan_pwd_busy;
                    if key == "webdav" {
                        ui.label(reg("连接名称（可选）", 12.0, pal.text2));
                        ui.add_enabled(
                            enabled,
                            egui::TextEdit::singleline(&mut self.pan_pwd_name)
                                .hint_text(hint("留空自动识别，如「坚果云」「家里的 NAS」", &pal))
                                .desired_width(f32::INFINITY),
                        );
                        ui.add_space(2.0);
                        ui.label(reg("服务器地址", 12.0, pal.text2));
                        ui.add_enabled(
                            enabled,
                            egui::TextEdit::singleline(&mut self.pan_pwd_url)
                                .hint_text(hint("https://dav.jianguoyun.com/dav/", &pal))
                                .desired_width(f32::INFINITY),
                        );
                        ui.add_space(2.0);
                        ui.label(reg("用户名 / 邮箱", 12.0, pal.text2));
                        ui.add_enabled(
                            enabled,
                            egui::TextEdit::singleline(&mut self.pan_pwd_user)
                                .hint_text(hint("登录邮箱或用户名", &pal))
                                .desired_width(f32::INFINITY),
                        );
                        ui.add_space(2.0);
                        ui.label(reg("密码 / 应用密码", 12.0, pal.text2));
                        let te = egui::TextEdit::singleline(&mut self.pan_pwd_pass)
                            .password(true)
                            .hint_text(hint("输入密码或应用密码", &pal))
                            .desired_width(f32::INFINITY);
                        let resp = ui.add_enabled(enabled, te);
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                    } else {
                        ui.label(reg(
                            if key == "123" {
                                "123 云盘账号（手机号 / 邮箱）"
                            } else if key == "chengtong" {
                                "城通网盘注册邮箱"
                            } else {
                                "蓝奏云账号（手机号 / 邮箱 / 用户名）"
                            },
                            12.0,
                            pal.text2,
                        ));
                        ui.add_enabled(
                            enabled,
                            egui::TextEdit::singleline(&mut self.pan_pwd_user)
                                .hint_text(hint("账号", &pal))
                                .desired_width(f32::INFINITY),
                        );
                        ui.add_space(2.0);
                        ui.label(reg("密码", 12.0, pal.text2));
                        let te = egui::TextEdit::singleline(&mut self.pan_pwd_pass)
                            .password(true)
                            .hint_text(hint("输入密码", &pal))
                            .desired_width(f32::INFINITY);
                        let resp = ui.add_enabled(enabled, te);
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                    }
                });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let lbl = if self.pan_pwd_busy {
                    if key == "webdav" { "连接中…" } else { "登录中…" }
                } else if key == "webdav" {
                    "连接并保存"
                } else {
                    "登录"
                };
                if button(ui, &pal, lbl, Btn::Primary).clicked() && !self.pan_pwd_busy {
                    submit = true;
                }
                if web_supported && button(ui, &pal, "网页登录（推荐）", Btn::Soft).clicked() {
                    go_web = true;
                }
                if SHOW_MANUAL_CRED_ENTRY
                    && key != "webdav"
                    && button(ui, &pal, if key == "chengtong" { "手动凭证" } else { "手动 Cookie" }, Btn::Ghost).clicked()
                {
                    go_cookie = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, &pal, "取消", Btn::Ghost).clicked() {
                        cancel = true;
                    }
                });
            });
        });
        if cancel {
            self.pan_pwd_key.clear();
            self.pan_add_new = false;
            self.pan_pwd_name.clear();
            self.pan_pwd_url.clear();
            self.pan_pwd_user.clear();
            self.pan_pwd_pass.clear();
            return;
        }
        if go_web {
            let key2 = self.pan_pwd_key.clone();
            if let Some(spec) = weblogin::spec_for(&key2) {
                if self.pan_web.is_some() {
                    self.toast("当前已有登录窗口，请先完成或取消", ToastKind::Warn);
                    return;
                }
                self.pan_web = Some(weblogin::start(ctx, spec));
                self.pan_pwd_key.clear();
                self.pan_pwd_pass.clear();
                self.toast(format!("已打开 {} 登录窗口，请在弹窗中完成登录", spec.label), ToastKind::Info);
            }
            return;
        }
        if go_cookie {
            let key2 = self.pan_pwd_key.clone();
            self.pan_pwd_key.clear();
            self.pan_pwd_pass.clear();
            self.pan_edit_platform = key2.clone();
            self.pan_cookie_edit = if self.pan_add_new { String::new() } else { self.pan_login.get(&key2) };
            return;
        }
        if submit && !self.pan_pwd_busy {
            let user = self.pan_pwd_user.trim().to_string();
            let pass = self.pan_pwd_pass.clone();
            if key == "webdav" {
                let url = self.pan_pwd_url.trim().to_string();
                let name = self.pan_pwd_name.trim().to_string();
                if url.is_empty() || user.is_empty() || pass.is_empty() {
                    self.toast("请填写 WebDAV 服务器地址、用户名和密码", ToastKind::Warn);
                    return;
                }
                let (tx, rx) = channel();
                self.pan_pwd_rx = Some(rx);
                self.pan_pwd_busy = true;
                let ui_c = ctx.clone();
                std::thread::spawn(move || {
                    let res = drive::webdav_config_named(&url, &user, &pass, &name);
                    let _ = tx.send(res);
                    ui_c.request_repaint();
                });
                return;
            }
            if user.is_empty() || pass.is_empty() {
                self.toast("请输入账号和密码", ToastKind::Warn);
                return;
            }
            let Some(pl) = drive::platform_of_key(&key) else {
                return;
            };
            let (tx, rx) = channel();
            self.pan_pwd_rx = Some(rx);
            self.pan_pwd_busy = true;
            let ui_c = ctx.clone();
            std::thread::spawn(move || {
                let res = drive::login_password(pl, &user, &pass);
                let _ = tx.send(res);
                ui_c.request_repaint();
            });
        }
    }

    // ------------------------------------------------------------------ 提示条

    /// 底部居中浮层提示：按内容自适应宽度（上限 460px，不再被压成窄条折行），
    /// 最新一条贴底、多条向上堆叠，带淡入上浮与淡出，轻微投影让浮层脱离页面内容。
    fn toasts_ui(&mut self, ctx: &egui::Context) {
        if self.toasts.is_empty() {
            return;
        }
        let mut life_ms_max = TOAST_LIFE_MS as f32;
        const FADE_IN_MS: f32 = 160.0;
        const FADE_OUT_MS: f32 = 320.0;
        let pal = self.pal.clone();
        let max_w = (ctx.screen_rect().width() - 48.0).clamp(220.0, 460.0);
        let text_size = 13.0f32;
        let pad_x = 15.0f32;
        let pad_y = 9.0f32;
        let dot_d = 7.0f32;
        let dot_gap = 9.0f32;
        let mut repaint_fast = false;
        let mut clicked_update_toast = false;

        egui::Area::new(egui::Id::new("toasts"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_BOTTOM, [0.0, -24.0])
            .interactable(true)
            .show(ctx, |ui| {
                ui.set_max_width(max_w);
                ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    // 最新的提示排在最下方，旧的向上叠
                    for t in self.toasts.iter().rev() {
                        let life_ms = t.life_ms as f32;
                        life_ms_max = life_ms_max.max(life_ms);
                        let age_ms = t.born.elapsed().as_secs_f32() * 1000.0;
                        let a_in = (age_ms / FADE_IN_MS).clamp(0.0, 1.0);
                        let a_out = ((life_ms - age_ms) / FADE_OUT_MS).clamp(0.0, 1.0);
                        let alpha = a_in.min(a_out);
                        if alpha <= 0.0 {
                            continue;
                        }
                        if alpha < 1.0 || t.goto_repo {
                            repaint_fast = true;
                        }
                        let (dot, shadow_a) = match t.kind {
                            ToastKind::Ok => (pal.ok, if pal.dark { 140 } else { 44 }),
                            ToastKind::Err => (pal.danger, if pal.dark { 140 } else { 44 }),
                            ToastKind::Warn => (pal.warn, if pal.dark { 140 } else { 44 }),
                            ToastKind::Info => (pal.text2, if pal.dark { 140 } else { 44 }),
                        };
                        let text_max = (max_w - pad_x * 2.0 - dot_d - dot_gap).max(80.0);
                        let font = FontId::proportional(text_size);
                        let galley = ui.fonts(|f| f.layout(t.text.clone(), font, pal.text, text_max));
                        let w = (galley.size().x + dot_d + dot_gap + pad_x * 2.0).min(max_w).ceil();
                        let h = (galley.size().y.max(dot_d) + pad_y * 2.0).ceil();
                        let (rect, resp) = if t.goto_repo {
                            let r = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
                            (r.0, Some(r.1.on_hover_cursor(egui::CursorIcon::PointingHand)))
                        } else {
                            let r = ui.allocate_exact_size(egui::vec2(w, h), Sense::hover());
                            (r.0, None)
                        };
                        if let Some(r) = &resp {
                            if r.clicked() {
                                clicked_update_toast = true;
                            }
                        }
                        // 入场时从下方 6px 上浮到位
                        let rect = rect.translate(egui::vec2(0.0, (1.0 - a_in) * 6.0));
                        let mut p = ui.painter().clone();
                        p.multiply_opacity(alpha);
                        let shadow = egui::epaint::Shadow {
                            offset: [0, 4],
                            blur: 16,
                            spread: 0,
                            color: Color32::from_black_alpha(shadow_a),
                        };
                        p.add(shadow.as_shape(rect, 10));
                        let stroke = if t.goto_repo {
                            Stroke::new(1.5, pal.warn)
                        } else {
                            Stroke::new(1.0, pal.border_strong)
                        };
                        p.rect(
                            rect,
                            CornerRadius::same(10),
                            pal.panel,
                            stroke,
                            egui::StrokeKind::Inside,
                        );
                        let cy = rect.center().y;
                        p.circle_filled(egui::pos2(rect.left() + pad_x + dot_d * 0.5, cy), dot_d * 0.5, dot);
                        let text_pos = egui::pos2(rect.left() + pad_x + dot_d + dot_gap, cy - galley.size().y * 0.5);
                        p.galley(text_pos, galley, pal.text);
                    }
                });
            });
        let _ = life_ms_max;
        if clicked_update_toast {
            self.toasts.retain(|t| !t.goto_repo);
            self.settings_backup = self.settings.clone();
            self.settings_open = true;
            self.settings_tab = SettingsTab::Repo;
        }
        if repaint_fast {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
}

// ---------------- 设置页专用小部件（统一控件尺寸） ----------------
const CTL_H: f32 = 30.0; // 行内按钮 / 输入控件统一高度
const STEP_BTN: f32 = 28.0; // 步进器按钮统一边长
const DEL_BTN: f32 = 26.0; // 镜像行删除按钮统一边长
const MIRROR_ROW_H: f32 = 30.0; // 镜像列表每行统一高度

/// 在任务按钮外圈绘制琥珀色进度环：沿圆角矩形外沿按比例推进
fn paint_task_progress_ring(ui: &Ui, rect: Rect, frac: f32, color: Color32) {
    let rect = rect.expand(1.0);
    let r = 7.0f32.min(rect.width() * 0.5).min(rect.height() * 0.5);
    let (x0, y0, x1, y1) = (rect.min.x, rect.min.y, rect.max.x, rect.max.y);
    let steps = 6usize;
    let mut pts: Vec<egui::Pos2> = Vec::with_capacity(40);
    pts.push(egui::pos2(x0 + r, y0));
    pts.push(egui::pos2(x1 - r, y0));
    fn push_arc(pts: &mut Vec<egui::Pos2>, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, steps: usize) {
        for i in 1..=steps {
            let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
            pts.push(egui::pos2(cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    let q = std::f32::consts::FRAC_PI_2;
    push_arc(&mut pts, x1 - r, y0 + r, r, -q, 0.0, steps);
    pts.push(egui::pos2(x1, y1 - r));
    push_arc(&mut pts, x1 - r, y1 - r, r, 0.0, q, steps);
    pts.push(egui::pos2(x0 + r, y1));
    push_arc(&mut pts, x0 + r, y1 - r, r, q, 2.0 * q, steps);
    pts.push(egui::pos2(x0, y0 + r));
    push_arc(&mut pts, x0 + r, y0 + r, r, 2.0 * q, 3.0 * q, steps);
    // 闭合回到起点
    pts.push(*pts.first().unwrap());
    let total: f32 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    if total <= 0.0 {
        return;
    }
    let target = total * frac.clamp(0.015, 1.0);
    let mut out: Vec<egui::Pos2> = Vec::new();
    out.push(pts[0]);
    let mut acc = 0.0f32;
    for w in pts.windows(2) {
        let seg = w[0].distance(w[1]);
        if acc + seg <= target {
            out.push(w[1]);
            acc += seg;
            if acc >= target {
                break;
            }
        } else {
            let t = ((target - acc) / seg.max(0.001)).clamp(0.0, 1.0);
            out.push(egui::pos2(w[0].x + (w[1].x - w[0].x) * t, w[0].y + (w[1].y - w[0].y) * t));
            break;
        }
    }
    if out.len() >= 2 {
        ui.painter().add(egui::Shape::line(out, Stroke::new(2.2, color)));
    } else {
        ui.painter().circle_filled(pts[0], 1.2, color);
    }
}

fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        format!("{}…", s.chars().take(max.saturating_sub(1)).collect::<String>())
    } else {
        s.to_string()
    }
}

/// 固定尺寸内容区：父布局只按 `size` 占位，内容再多也不会把外层撑高（超出部分裁剪）。
/// 卡片内的各行槽位都通过它定高，保证卡片高度不随内容变化。
fn fixed_region<R>(ui: &mut Ui, size: Vec2, layout: Layout, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(ui.next_auto_id())
            .max_rect(rect)
            .layout(layout),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    add(&mut child)
}

/// 按宽度折行后限制在最多 `max_lines` 行内，超出时截断并加省略号（按实际字体度量）。
fn fit_lines(ui: &Ui, text: &str, size: f32, color: Color32, max_w: f32, max_lines: usize) -> String {
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    let font = FontId::proportional(size);
    let lines = |s: &str| -> usize {
        ui.fonts(|f| f.layout(s.to_owned(), font.clone(), color, max_w).rows.len())
    };
    if lines(text) <= max_lines {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let mut s: String = chars[..mid].iter().collect();
        s.push('…');
        if lines(&s) <= max_lines {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect();
    out.push('…');
    out
}

/// 分组卡片：统一填充、描边、圆角与内边距
fn settings_card(ui: &mut Ui, pal: &Palette, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(pal.panel)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// 账号弹窗「登录信息」行：左侧灰色字段名 + 右侧值
fn info_row(ui: &mut Ui, pal: &Palette, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.add_sized([64.0, 18.0], egui::Label::new(reg(label, 12.0, pal.muted)));
        ui.label(reg(value, 12.5, pal.text));
    });
}

/// 网盘条目行首图标：文件夹（实心）与文件（折角描边文档）用不同形状区分，只用主题灰阶配色
fn drive_entry_icon(ui: &mut egui::Ui, pal: &Palette, is_dir: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::hover());
    let p = ui.painter();
    let min = rect.min;
    if is_dir {
        // 文件夹：后方标签页 + 前方主体
        let tab = Rect::from_min_size(egui::pos2(min.x + 3.0, min.y + 4.5), Vec2::new(9.5, 6.5));
        p.rect_filled(
            tab,
            CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 },
            pal.muted,
        );
        let body = Rect::from_min_size(egui::pos2(min.x + 2.0, min.y + 7.5), Vec2::new(20.0, 12.0));
        p.rect_filled(body, CornerRadius::same(2), pal.text2);
    } else {
        // 文件：右上折角的文档，内有三行文本线
        let x0 = min.x + 4.5;
        let x1 = min.x + 19.5;
        let y0 = min.y + 2.0;
        let y1 = min.y + 22.0;
        let fold = 5.0;
        let paper = vec![
            egui::pos2(x0, y0),
            egui::pos2(x1 - fold, y0),
            egui::pos2(x1, y0 + fold),
            egui::pos2(x1, y1),
            egui::pos2(x0, y1),
        ];
        p.add(egui::Shape::convex_polygon(
            paper,
            pal.panel_hover,
            Stroke::new(1.2, pal.text2),
        ));
        let fold_pts = vec![
            egui::pos2(x1 - fold, y0),
            egui::pos2(x1 - fold, y0 + fold),
            egui::pos2(x1, y0 + fold),
        ];
        p.add(egui::Shape::convex_polygon(
            fold_pts,
            pal.border_strong,
            Stroke::new(1.0, pal.text2),
        ));
        for (i, w) in [8.0f32, 6.5, 4.5].iter().enumerate() {
            let ly = y0 + 8.4 + i as f32 * 3.0;
            let r = Rect::from_min_size(egui::pos2(x0 + 2.6, ly), Vec2::new(*w, 1.2));
            p.rect_filled(r, CornerRadius::same(1), pal.muted);
        }
    }
}

/// 把 Unix 秒格式化成北京时间「YYYY-MM-DD HH:MM」
fn fmt_pan_time(ts: i64) -> String {
    if ts <= 0 {
        return "旧版本迁移（时间未知）".into();
    }
    let t = ts + 8 * 3600;
    let days = t.div_euclid(86400);
    let secs = t.rem_euclid(86400);
    let (y, mo, d) = civil_from_days(days);
    format!("{:04}-{:02}-{:02} {:02}:{:02}", y, mo, d, secs / 3600, (secs % 3600) / 60)
}

/// 自 1970-01-01 起的天数 → 公历年月日（Howard Hinnant 算法）
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 截图 / 冒烟测试用的内存示例账号（不写入磁盘）
fn demo_pan_login() -> yunx::PanLogin {
    let mut l = yunx::PanLogin::default();
    let q1 = "__pus=demoPusValue; __puus=demoPuusValue_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef; __pus__=secondary";
    l.add_account("quark", q1, false, "web", "13800001234");
    l.update_meta("quark", "quark", "罗荣辉", "13800001234");
    let q2 = l.add_account("quark", "__pus=demoPus2; __puus=demoPuus2_second_account_cookie", true, "cookie", "");
    l.update_meta("quark", &q2, "小号", "13900005678");
    l.rename("quark", &q2, "工作号");
    l.add_account("123", "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMzgwMDAwNTY3OCJ9.demo-signature", false, "password", "13800005678");
    l.update_meta("123", "123", "阿罗", "13800005678");
    l.add_account("baidu", "BDUSS=demo-bduss-value; STOKEN=demo-stoken", false, "web", "");
    l.update_meta("baidu", "baidu", "百度用户", "13800009999");
    l.add_account("lanzou", "phpdisk_info=demo; ylogin=demo123", false, "password", "demo@example.com");
    l
}

fn section_title(ui: &mut Ui, pal: &Palette, title: &str) {
    ui.label(bold(title, 15.0, pal.text));
}

/// 设置行：左侧标题（详细说明收进悬停提示），右侧放控件；返回控件是否变更
fn setting_row(
    ui: &mut Ui,
    pal: &Palette,
    title: &str,
    desc: &str,
    right: impl FnOnce(&mut Ui) -> bool,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let ctrl_w = 128.0;
        let avail = ui.available_width();
        let text_w = (avail - ctrl_w - 10.0).max(120.0);
        ui.allocate_ui_with_layout(Vec2::new(text_w, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(text_w);
            let r = ui.label(bold(title, 14.0, pal.text));
            if !desc.is_empty() {
                r.on_hover_text(desc);
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            changed = right(ui);
        });
    });
    changed
}

/// 自绘开关：统一 42×22
fn toggle_switch(ui: &mut Ui, pal: &Palette, on: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(42.0, 22.0), Sense::click());
    let clicked = resp.clicked();
    if clicked {
        *on = !*on;
    }
    let track = if resp.hovered() {
        if *on { pal.accent_hover } else { pal.border_strong }
    } else if *on {
        pal.accent
    } else {
        pal.border_strong
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(11), track);
    let r = 8.0;
    let cx = if *on { rect.right() - r - 3.0 } else { rect.left() + r + 3.0 };
    p.circle_filled(egui::pos2(cx, rect.center().y), r, Color32::WHITE);
    let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    clicked
}

/// 步进器：[−][ 数值 ][＋]，按钮统一 28×28，数值框统一 48×28；在 RTL 布局中调用
fn stepper(ui: &mut Ui, pal: &Palette, val: &mut usize, min: usize, max: usize) -> bool {
    stepper_step(ui, pal, val, min, max, 1)
}

fn stepper_step(ui: &mut Ui, pal: &Palette, val: &mut usize, min: usize, max: usize, step: usize) -> bool {
    let step = step.max(1);
    let mut changed = false;
    ui.spacing_mut().item_spacing.x = 4.0;
    let plus_on = *val < max;
    let plus = ui.add(
        egui::Button::new(bold("＋", 13.0, if plus_on { pal.accent } else { pal.muted }))
            .fill(if plus_on { pal.accent_bg } else { pal.panel_hover })
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::splat(STEP_BTN)),
    );
    if plus.clicked() && *val < max {
        *val = (*val + step).min(max);
        changed = true;
    }
    egui::Frame::new()
        .fill(pal.input_bg)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(0, 0))
        .show(ui, |ui| {
            ui.set_width(46.0);
            ui.set_height(STEP_BTN - 2.0);
            ui.centered_and_justified(|ui| {
                ui.label(bold(format!("{}", *val), 14.0, pal.text));
            });
        });
    let minus_on = *val > min;
    let minus = ui.add(
        egui::Button::new(bold("−", 13.0, if minus_on { pal.accent } else { pal.muted }))
            .fill(if minus_on { pal.accent_bg } else { pal.panel_hover })
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::splat(STEP_BTN)),
    );
    if minus.clicked() && *val > min {
        *val = val.saturating_sub(step).max(min);
        changed = true;
    }
    changed
}

/// 左侧导航项：统一宽高 140×38
fn settings_tab_btn(
    ui: &mut Ui,
    pal: &Palette,
    selected: bool,
    icon: &str,
    title: &str,
    badge: Option<&str>,
) -> bool {
    let w = ui.available_width().max(140.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 38.0), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(6), pal.panel);
        p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, pal.accent), egui::StrokeKind::Inside);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(6), pal.panel);
    }
    let crect = Rect::from_center_size(egui::pos2(rect.left() + 22.0, rect.center().y), Vec2::splat(24.0));
    let (bg, fg) = if selected { (pal.accent, pal.accent_text) } else { (pal.accent_bg, pal.accent) };
    p.rect_filled(crect, CornerRadius::same(7), bg);
    p.text(
        crect.center(),
        Align2::CENTER_CENTER,
        icon,
        FontId::new(12.0, FontFamily::Name("bold".into())),
        fg,
    );
    p.text(
        egui::pos2(rect.left() + 42.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::new(13.0, if selected { FontFamily::Name("bold".into()) } else { FontFamily::Proportional }),
        if selected { pal.text } else { pal.text2 },
    );
    if let Some(b) = badge {
        let br = Rect::from_center_size(egui::pos2(rect.right() - 20.0, rect.center().y), Vec2::new(20.0, 16.0));
        p.rect_filled(br, CornerRadius::same(8), pal.warn_bg);
        p.text(br.center(), Align2::CENTER_CENTER, b, FontId::new(11.0, FontFamily::Name("bold".into())), pal.warn);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// 迷你窗口预览
fn draw_mini_window(p: &egui::Painter, rect: Rect, radius: CornerRadius, tp: &Palette) {
    p.rect_filled(rect, radius, tp.bg);
    p.rect_stroke(rect, radius, Stroke::new(1.0, tp.border), egui::StrokeKind::Inside);
    let sb = Rect::from_min_size(rect.min, Vec2::new(26.0, rect.height()));
    p.rect_filled(
        sb,
        CornerRadius { nw: radius.nw, sw: radius.sw, ne: 0, se: 0 },
        tp.sidebar,
    );
    for i in 0..4 {
        let c = egui::pos2(sb.center().x, sb.top() + 12.0 + i as f32 * 11.0);
        p.circle_filled(c, if i == 0 { 3.2 } else { 2.4 }, if i == 0 { tp.accent } else { tp.border_strong });
    }
    let x0 = sb.right() + 8.0;
    for i in 0..2 {
        let cr = Rect::from_min_size(
            egui::pos2(x0 + i as f32 * 46.0, rect.top() + 10.0),
            Vec2::new(40.0, rect.height() - 20.0),
        );
        p.rect_filled(cr, CornerRadius::same(6), tp.panel);
        p.rect_stroke(cr, CornerRadius::same(6), Stroke::new(1.0, tp.border), egui::StrokeKind::Inside);
        let bar = Rect::from_min_size(cr.min + Vec2::new(6.0, 8.0), Vec2::new(16.0, 4.0));
        p.rect_filled(bar, CornerRadius::same(2), tp.accent);
        let bar2 = Rect::from_min_size(cr.min + Vec2::new(6.0, 18.0), Vec2::new(26.0, 3.0));
        p.rect_filled(bar2, CornerRadius::same(2), tp.border_strong);
    }
}

/// 主题选择卡片：统一尺寸 w×h，selected 高亮边框 + 勾选角标
fn theme_card(
    ui: &mut Ui,
    pal: &Palette,
    w: f32,
    h: f32,
    title: &str,
    sub: &str,
    preview: Option<&Palette>,
    selected: bool,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let p = ui.painter();
    let r = CornerRadius::same(8);
    if selected {
        p.rect_filled(rect, r, pal.accent_bg);
    } else if resp.hovered() {
        p.rect_filled(rect, r, pal.panel_hover);
    }
    let stroke = if selected {
        Stroke::new(2.0, pal.accent)
    } else if resp.hovered() {
        Stroke::new(1.0, pal.accent_hover)
    } else {
        Stroke::new(1.0, pal.border_strong)
    };
    p.rect_stroke(rect, r, stroke, egui::StrokeKind::Inside);

    let prev = Rect::from_min_size(rect.min + Vec2::new(10.0, 10.0), Vec2::new(w - 20.0, 60.0));
    match preview {
        Some(tp) => draw_mini_window(p, prev, CornerRadius::same(8), tp),
        None => {
            let lp = theme::light();
            let dp = theme::dark();
            let half = prev.width() / 2.0;
            let left = Rect::from_min_size(prev.min, Vec2::new(half, prev.height()));
            let right = Rect::from_min_size(prev.min + Vec2::new(half, 0.0), Vec2::new(half, prev.height()));
            p.rect_filled(left, CornerRadius { nw: 8, sw: 8, ne: 0, se: 0 }, lp.bg);
            p.rect_filled(right, CornerRadius { nw: 0, sw: 0, ne: 8, se: 8 }, dp.bg);
            p.line_segment(
                [egui::pos2(prev.center().x, prev.top() + 2.0), egui::pos2(prev.center().x, prev.bottom() - 2.0)],
                Stroke::new(1.0, pal.border_strong),
            );
            p.circle_filled(egui::pos2(prev.left() + 14.0, prev.center().y), 8.0, lp.accent);
            p.circle_filled(egui::pos2(prev.right() - 14.0, prev.center().y), 8.0, dp.accent);
            p.rect_stroke(prev, CornerRadius::same(8), Stroke::new(1.0, pal.border), egui::StrokeKind::Inside);
        }
    }
    p.text(
        egui::pos2(rect.left() + 12.0, rect.top() + 82.0),
        Align2::LEFT_CENTER,
        title,
        FontId::new(14.0, FontFamily::Name("bold".into())),
        if selected { pal.accent } else { pal.text },
    );
    p.text(
        egui::pos2(rect.left() + 12.0, rect.top() + 101.0),
        Align2::LEFT_CENTER,
        sub,
        FontId::new(11.0, FontFamily::Proportional),
        pal.muted,
    );
    if selected {
        let c = egui::pos2(rect.right() - 16.0, rect.top() + 16.0);
        p.circle_filled(c, 8.0, pal.accent);
        p.add(egui::Shape::line(
            vec![c + Vec2::new(-3.6, 0.4), c + Vec2::new(-1.0, 3.0), c + Vec2::new(3.8, -2.8)],
            Stroke::new(1.8, pal.accent_text),
        ));
    }
    let clicked = resp.clicked();
    let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    clicked
}

// ---------------- 软件卡片：统一尺寸常量与按钮 ----------------
const CARD_BTN_H: f32 = 30.0; // 卡片按钮统一高度
const CARD_BTN_GAP: f32 = 8.0; // 卡片按钮间距

fn btn_palette(pal: &Palette, kind: Btn) -> (Color32, Color32, Color32) {
    match kind {
        Btn::Primary => (pal.accent, Color32::TRANSPARENT, pal.accent_text),
        Btn::Soft => (pal.panel_hover, pal.border, pal.text),
        Btn::Ghost => (Color32::TRANSPARENT, pal.border, pal.text2),
        Btn::Warn => (pal.warn_bg, Color32::TRANSPARENT, pal.warn),
        Btn::Danger => (pal.panel_hover, pal.border_strong, pal.text),
    }
}

/// 按钮交互态配色：常态 → 悬停（变色 + 强描边）→ 按下（反色底 + 强调描边）
fn button_visual(pal: &Palette, kind: Btn, hovered: bool, pressed: bool) -> (Color32, Color32, Color32, f32) {
    let (mut fill, mut stroke, mut fg) = btn_palette(pal, kind);
    let mut sw = 1.0f32;
    if pressed {
        fill = if matches!(kind, Btn::Warn) { pal.warn_bg } else { pal.accent_bg };
        stroke = if matches!(kind, Btn::Warn) { pal.warn } else { pal.accent };
        fg = if matches!(kind, Btn::Warn) { pal.warn } else { pal.text };
        sw = 1.5;
    } else if hovered {
        match kind {
            Btn::Primary => {
                fill = pal.accent_hover;
                stroke = pal.border_strong;
                fg = pal.accent_text;
            }
            Btn::Warn => {
                fill = pal.warn_bg;
                stroke = pal.warn;
                fg = pal.warn;
            }
            _ => {
                fill = pal.panel_hover;
                stroke = pal.border_strong;
                fg = pal.text;
            }
        }
    }
    (fill, stroke, fg, sw)
}

/// 卡片内操作按钮：固定 宽 w × 高 CARD_BTN_H，字号一致、不换行（超长截断）
/// 软件卡片右上角的小编辑按钮：22×22 圆角热区 + 手绘铅笔图标（不依赖字体里的符号字形）
fn edit_icon_button(ui: &mut Ui, pal: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let hovered = resp.hovered();
    let pressed = resp.is_pointer_button_down_on();
    let bg = if pressed {
        pal.accent_bg
    } else if hovered {
        pal.panel_hover
    } else {
        pal.panel
    };
    let p = ui.painter();
    if hovered || pressed {
        p.rect_filled(rect, CornerRadius::same(6), bg);
        p.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(
                if pressed { 1.5 } else { 1.0 },
                if pressed { pal.accent } else { pal.border_strong },
            ),
            egui::StrokeKind::Inside,
        );
    }
    let col = if pressed {
        pal.text
    } else if hovered {
        pal.accent
    } else {
        pal.muted
    };
    let c = rect.center() + if pressed { Vec2::new(0.0, 0.5) } else { Vec2::ZERO };
    let dir = Vec2::new(0.7071, -0.7071); // 笔尖（左下）→ 笔尾（右上）
    let n = Vec2::new(0.7071, 0.7071);
    let half = 2.2;
    let tip = c - dir * 7.0;
    let shoulder = c - dir * 3.0;
    let tail = c + dir * 6.0;
    let poly = vec![
        tip,
        shoulder + n * half,
        tail + n * half,
        tail - n * half,
        shoulder - n * half,
    ];
    p.add(egui::Shape::convex_polygon(poly, col, Stroke::new(0.8, col)));
    // 笔尾橡皮擦分界线（用当前底色切开）
    let band = tail - dir * 2.4;
    p.line_segment([band + n * half, band - n * half], Stroke::new(1.3, bg));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn card_button(ui: &mut Ui, pal: &Palette, label: &str, kind: Btn, w: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, CARD_BTN_H), Sense::click());
    let pressed = resp.is_pointer_button_down_on();
    let (fill, stroke, fg, sw) = button_visual(pal, kind, resp.hovered(), pressed);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(6), fill);
    p.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(sw, stroke),
        egui::StrokeKind::Inside,
    );
    let txt = fit_lines(ui, label, 12.0, fg, (w - 10.0).max(8.0), 1);
    let dy = if pressed { 0.5 } else { 0.0 };
    p.with_clip_rect(rect.intersect(ui.clip_rect())).text(
        rect.center() + Vec2::new(0.0, dy),
        Align2::CENTER_CENTER,
        txt,
        FontId::proportional(12.0),
        fg,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Komi Store 卡片：统一尺寸（信息区 112 + 2×2 等宽按钮），返回点击动作
/// README Markdown 的轻量纯文本预览：去掉图片行、HTML 标签与多余空行，保留标题/正文
fn md_preview(md: &str) -> String {
    md_preview_capped(md, true)
}

/// README 专用预览：同样去图片/HTML 标签等噪音，但不设 420 行硬截断，完整正文在限高滚动框内查看
fn md_preview_readme(md: &str) -> String {
    md_preview_capped(md, false)
}

fn md_preview_capped(md: &str, cap_lines: bool) -> String {
    // 翻译接口会保留 HTML 实体（如 &#10; 换行），先还原成换行再逐行预览
    let md = md
        .replace("&#10;", "\n")
        .replace("&#x0a;", "\n")
        .replace("&#xA;", "\n")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"");
    let md = md.as_str();
    let mut out: Vec<String> = Vec::new();
    let mut blank = 0usize;
    for line in md.lines() {
        let t = line.trim();
        if t.starts_with("![") || t.starts_with("[![") || t.starts_with("<img") || t.starts_with("<p align") {
            continue;
        }
        if t.starts_with("</") || t.starts_with("<div") || t.starts_with("<a ") {
            continue;
        }
        let raw = strip_html_tags(t);
        let is_heading = raw.trim_start().starts_with('#');
        let clean = md_plain(&raw);
        if clean.trim().is_empty() || matches!(clean.trim(), "." | ":" | "-" | "·" | "•") {
            blank += 1;
            if blank <= 1 && !out.is_empty() {
                out.push(String::new());
            }
            continue;
        }
        blank = 0;
        // 标题行前后各留一个空行，读起来更像分节
        if is_heading && !out.is_empty() && !out.last().map(|s| s.is_empty()).unwrap_or(true) {
            out.push(String::new());
        }
        out.push(clean.clone());
        if is_heading {
            out.push(String::new());
        }
        if cap_lines && out.len() > 420 {
            out.push("…（内容较长，仅预览前 420 行，完整内容请查看原文）".into());
            break;
        }
    }
    out.join("\n")
}

/// 从 Release 正文里提炼「更新说明」部分：优先取 `### 更新说明` 小节（去掉下载/安装说明等噪音），
/// 没有该小节时退回整段正文。
fn release_notes_of(body: &str) -> String {
    let b = body.trim();
    if let Some(pos) = b.find("### 更新说明") {
        let rest = &b[pos + "### 更新说明".len()..];
        let end = rest
            .match_indices("\n## ")
            .chain(rest.match_indices("\n### "))
            .map(|(i, _)| i)
            .min()
            .unwrap_or(rest.len());
        let s = rest[..end].trim();
        if !s.is_empty() {
            return s.to_string();
        }
    }
    b.to_string()
}

/// Markdown 行内样式转纯文本：去掉标题井号、加粗/斜体标记、行内代码反引号，链接 [文字](url) 只留文字
fn md_plain(s: &str) -> String {
    let mut t = s.trim().trim_start_matches('#').trim().to_string();
    t = t.replace("**", "").replace("__", "").replace('`', "");
    while let Some(a) = t.find('[') {
        let Some(b) = t[a..].find("](") else { break };
        let b = a + b;
        let Some(c) = t[b..].find(')') else { break };
        let c = b + c;
        let label = t[a + 1..b].to_string();
        t.replace_range(a..=c, &label);
    }
    t.trim().to_string()
}

fn strip_html_tags(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.trim().to_string()
}

/// 256×256 RGBA → size×size RGBA（盒式平均 + alpha 加权，避免透明边缘发黑）
fn downsample_rgba(src: &[u8], src_size: usize, size: usize) -> Vec<u8> {
    let f = (src_size / size).max(1);
    let mut out = vec![0u8; size * size * 4];
    if src.len() < src_size * src_size * 4 {
        return out;
    }
    for y in 0..size {
        for x in 0..size {
            let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
            for dy in 0..f {
                for dx in 0..f {
                    let i = ((y * f + dy) * src_size + (x * f + dx)) * 4;
                    let al = src[i + 3] as u32;
                    r += src[i] as u32 * al;
                    g += src[i + 1] as u32 * al;
                    b += src[i + 2] as u32 * al;
                    a += al;
                }
            }
            let o = (y * size + x) * 4;
            if a > 0 {
                out[o] = (r / a) as u8;
                out[o + 1] = (g / a) as u8;
                out[o + 2] = (b / a) as u8;
                out[o + 3] = (a / (f * f) as u32) as u8;
            }
        }
    }
    out
}

/// 由 32×32 原始 RGBA 创建纹理（大页签图标）
fn raw_icon_texture(ctx: &egui::Context, name: &str, raw: &[u8]) -> Option<egui::TextureHandle> {
    if raw.len() != 32 * 32 * 4 {
        return None;
    }
    let img = egui::ColorImage::from_rgba_unmultiplied([32, 32], raw);
    Some(ctx.load_texture(name.to_string(), img, egui::TextureOptions::LINEAR))
}

/// 由 size×size 原始 RGBA 创建纹理（云盘/视频平台全彩 Logo，透明底）
fn raw_logo_texture(ctx: &egui::Context, name: &str, raw: &[u8], size: usize) -> Option<egui::TextureHandle> {
    if raw.len() != size * size * 4 {
        return None;
    }
    let img = egui::ColorImage::from_rgba_unmultiplied([size, size], raw);
    Some(ctx.load_texture(name.to_string(), img, egui::TextureOptions::LINEAR))
}

/// PNG 字节 → 缩放为 size×size 的 egui 纹理（Komi 卡片头像）
fn png_texture(ctx: &egui::Context, name: &str, bytes: &[u8], size: u32) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?;
    let rgba = img.resize_exact(size, size, image::imageops::FilterType::CatmullRom).to_rgba8();
    let ci = egui::ColorImage::from_rgba_unmultiplied([size as usize, size as usize], rgba.as_raw());
    Some(ctx.load_texture(name.to_string(), ci, egui::TextureOptions::LINEAR))
}

/// 从 GitHub 拉取 owner 头像（PNG 字节）
fn fetch_owner_avatar(owner: &str) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(15))
        .user_agent("SoftwareHub/1.17 (Windows)")
        .build();
    let url = format!("https://avatars.githubusercontent.com/{}?s=64", owner);
    let resp = agent.get(&url).call().map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    resp.into_reader()
        .take(2 * 1024 * 1024)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.is_empty() {
        return Err("empty avatar".into());
    }
    Ok(buf)
}

/// 排行榜卡片角标：热门显示名次（#1、#2…，复刻 Komi Store 热门榜的 RankStamp），新发布给近 7 天有推送的仓库打 NEW
fn komi_badge_for(pal: &Palette, chart: komi::RankChart, rank: usize, r: &komi::Repo) -> Option<KomiBadge> {
    match chart {
        komi::RankChart::Popular => Some(KomiBadge {
            text: format!("#{}", rank),
            bg: pal.accent,
            fg: pal.accent_text,
        }),
        komi::RankChart::Releases if komi::days_since_iso(&r.pushed_at) <= 7 => Some(KomiBadge {
            text: "NEW".into(),
            bg: pal.warn,
            fg: pal.sidebar,
        }),
        _ => None,
    }
}

/// 排行榜榜单 chip（趋势 / 新发布 / 热门，复刻 Komi Store Top Charts 的 ChartTab 选择条）
fn komi_chart_chip(ui: &mut Ui, pal: &Palette, label: &str, selected: bool) -> bool {
    let font = FontId::new(
        13.0,
        if selected {
            FontFamily::Name("bold".into())
        } else {
            FontFamily::Proportional
        },
    );
    let tw = ui.fonts(|f| f.layout(label.to_string(), font.clone(), pal.text, f32::INFINITY).size().x);
    let w = (tw + 34.0).max(74.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    let bg = if selected {
        pal.accent
    } else if resp.hovered() {
        pal.panel_hover
    } else {
        pal.panel
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(6), bg);
    if !selected {
        p.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0, if resp.hovered() { pal.border_strong } else { pal.border }),
            egui::StrokeKind::Inside,
        );
    }
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font,
        if selected { pal.accent_text } else { pal.text2 },
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// Komi Store 卡片：整张卡面可点击，点击后进入详情页（返回 true 表示被点击）
fn komi_card(
    ui: &mut Ui,
    pal: &Palette,
    w: f32,
    r: &komi::Repo,
    icon: Option<&egui::TextureHandle>,
    installed: Option<&str>,
    translated: Option<&str>,
    faved: bool,
    tr_busy: bool,
    badge: Option<&KomiBadge>,
    detail_label: &str,
) -> (bool, bool) {
    let mut clicked = false;
    let mut do_tr = false;
    let mut tr_rect: Option<Rect> = None;
    let frame = egui::Frame::new()
        .fill(pal.panel)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            let inner_w = (w - 24.0).max(160.0);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            ui.set_min_width(inner_w);
            ui.spacing_mut().item_spacing.y = 0.0;
            // 行高取实际字体度量，各槽位定死 → 卡片高度与描述/标签多少无关
            let (lh14, lh11, lh115) = ui.fonts(|f| {
                (
                    f.row_height(&FontId::proportional(14.0)),
                    f.row_height(&FontId::proportional(11.0)),
                    f.row_height(&FontId::proportional(11.5)),
                )
            });
            let head_h = (lh14 + 1.0 + lh11).max(30.0);
            let desc_h = lh115 * 2.0;
            let tag_h = lh115 + 6.0; // pill 上下内边距各 3
            let info_h = head_h + 4.0 + desc_h + 4.0 + tag_h;

            fixed_region(ui, Vec2::new(inner_w, info_h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(inner_w);
                ui.set_max_width(inner_w);
                ui.set_min_width(inner_w);
                ui.spacing_mut().item_spacing.y = 4.0;
                // 标题行：[排行角标] + 图标 + 名称 / 仓库名 + 星标
                fixed_region(ui, Vec2::new(inner_w, head_h), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    let mut badge_w = 0.0f32;
                    if let Some(b) = badge {
                        let bfont = FontId::new(11.0, FontFamily::Name("bold".into()));
                        let bw = ui.fonts(|f| {
                            f.layout(b.text.clone(), bfont.clone(), b.fg, f32::INFINITY).size().x
                        }) + 12.0;
                        let (brect, _) = ui.allocate_exact_size(Vec2::new(bw, 20.0), Sense::hover());
                        ui.painter().rect_filled(brect, CornerRadius::same(4), b.bg);
                        ui.painter().text(brect.center(), Align2::CENTER_CENTER, &b.text, bfont, b.fg);
                        badge_w = bw + 8.0; // 与后续图标之间的 item_spacing
                    }
                    if let Some(tex) = icon {
                        ui.add(
                            egui::Image::new(egui::load::SizedTexture::new(tex.id(), Vec2::splat(30.0)))
                                .corner_radius(CornerRadius::same(7)),
                        );
                    } else {
                        let (c0, c1) = pal.chip[2];
                        cat_chip(ui, &cat_char(&r.name), c0, c1, 30.0);
                    }
                    let tw = (inner_w - 30.0 - 8.0 - 66.0 - badge_w).max(50.0);
                    ui.vertical(|ui| {
                        ui.set_width(tw);
                        ui.set_max_width(tw);
                        ui.set_min_width(tw);
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(bold(r.name.clone(), 14.0, pal.text)).truncate());
                        ui.add(egui::Label::new(mono(shorten(&r.full_name, 30), 11.0, pal.muted)).truncate());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        if r.stars > 0 {
                            pill(ui, &format!("★ {}", komi::fmt_stars(r.stars)), pal.warn_bg, pal.warn);
                        } else {
                            pill(ui, "内置推荐", pal.accent_bg, pal.accent);
                        }
                    });
                });
                // 描述槽：固定两行高，超出截断；无描述占位
                let desc = if r.description.is_empty() {
                    "（没有描述）".to_string()
                } else if let Some(t) = translated {
                    t.to_string()
                } else {
                    r.description.clone()
                };
                fixed_region(ui, Vec2::new(inner_w, desc_h), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(inner_w);
                    let d = fit_lines(ui, &desc, 11.5, pal.text2, inner_w, 2);
                    if !d.is_empty() {
                        ui.add(egui::Label::new(reg(d, 11.5, pal.text2)).wrap());
                    }
                });
                // 标签槽：固定单行高，只显示宽度放得下的完整标签（不出现半个标签）
                fixed_region(ui, Vec2::new(inner_w, tag_h), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let mut tags: Vec<(String, Color32, Color32)> = Vec::new();
                    if translated.is_some() {
                        tags.push(("中文".into(), pal.accent_bg, pal.accent));
                    }
                    if faved {
                        tags.push(("★ 已收藏".into(), pal.warn_bg, pal.warn));
                    }
                    if !r.language.is_empty() {
                        let (bg, fg) = pal.chip[1];
                        tags.push((r.language.clone(), bg, fg));
                    }
                    for (i, t) in r.topics.iter().take(2).enumerate() {
                        let (bg, fg) = pal.chip[(i + 3) % 8];
                        tags.push((shorten(t, 14), bg, fg));
                    }
                    if let Some(v) = installed {
                        tags.push((format!("已装 v{}", v), pal.ok_bg, pal.ok));
                    }
                    let mut used = 0.0f32;
                    for (text, bg, fg) in tags {
                        let tw = ui.fonts(|f| {
                            f.layout(text.clone(), FontId::proportional(11.5), fg, f32::INFINITY)
                                .size()
                                .x
                        });
                        let pill_w = tw + 14.0 + 2.0; // 左右内边距 7 + 测量余量
                        if used > 0.0 && used + 6.0 + pill_w > inner_w {
                            break;
                        }
                        pill(ui, &text, bg, fg);
                        used += if used > 0.0 { 6.0 + pill_w } else { pill_w };
                    }
                });
            });
            ui.add_space(8.0);
            // 底部操作行：固定高度
            fixed_region(ui, Vec2::new(inner_w, lh115), Layout::left_to_right(Align::Center), |ui| {
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(reg(detail_label, 11.5, pal.accent));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(reg("→", 12.0, pal.accent));
                    let can_tr = translated.is_none()
                        && !tr_busy
                        && !r.description.trim().is_empty()
                        && !r.description.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
                    if tr_busy {
                        ui.label(reg("翻译中…", 11.0, pal.muted));
                    } else if can_tr {
                        let (trect, tr_resp) =
                            ui.allocate_exact_size(Vec2::new(20.0, lh115.max(16.0)), Sense::click());
                        let th = tr_resp.hovered();
                        let tp = tr_resp.is_pointer_button_down_on();
                        let p = ui.painter();
                        if th || tp {
                            p.rect_filled(
                                trect,
                                CornerRadius::same(4),
                                if tp { pal.accent } else { pal.accent_bg },
                            );
                            p.rect_stroke(
                                trect,
                                CornerRadius::same(4),
                                Stroke::new(1.0, pal.accent),
                                egui::StrokeKind::Inside,
                            );
                        }
                        p.text(
                            trect.center() + Vec2::new(0.0, if tp { 0.5 } else { 0.0 }),
                            Align2::CENTER_CENTER,
                            "译",
                            FontId::proportional(11.0),
                            if tp { pal.accent_text } else { pal.accent },
                        );
                        if th {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        let _ = tr_resp.on_hover_text("把简介翻译为中文（MyMemory）");
                        tr_rect = Some(trect.expand2(Vec2::new(2.0, 2.0)));
                    }
                });
            });
        });
    let resp = frame.response.interact(Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_stroke(
            resp.rect,
            CornerRadius::same(8),
            Stroke::new(1.5, pal.accent),
            egui::StrokeKind::Inside,
        );
    }
    if resp.clicked() {
        let on_tr = tr_rect
            .zip(ui.ctx().pointer_interact_pos())
            .map(|(rc, p)| rc.contains(p))
            .unwrap_or(false);
        if on_tr {
            do_tr = true;
        } else {
            clicked = true;
        }
    }
    (clicked, do_tr)
}


/// 侧栏工作区大卡片（带图标块、标题、副说明）
fn nav_tile(ui: &mut Ui, pal: &Palette, selected: bool, ch: &str, title: &str, subtitle: &str, idx: usize) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(6), pal.accent_bg);
        let bar = Rect::from_min_size(egui::pos2(rect.left(), rect.top() + 9.0), Vec2::new(2.0, 26.0));
        p.rect_filled(bar, CornerRadius::same(1), pal.accent);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(6), pal.panel_hover);
    }
    let (bg, fg) = pal.chip[idx % 8];
    let cr = Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.center().y - 13.0), Vec2::splat(26.0));
    p.rect_filled(cr, CornerRadius::same(5), if selected { pal.panel } else { bg });
    p.text(
        cr.center(),
        Align2::CENTER_CENTER,
        ch,
        FontId::new(12.5, FontFamily::Name("bold".into())),
        if selected { pal.text } else { fg },
    );
    let fam = if selected { FontFamily::Name("bold".into()) } else { FontFamily::Proportional };
    p.text(
        egui::pos2(rect.left() + 48.0, rect.center().y - 8.0),
        Align2::LEFT_CENTER,
        title,
        FontId::new(14.0, fam),
        pal.text,
    );
    p.text(
        egui::pos2(rect.left() + 48.0, rect.center().y + 9.0),
        Align2::LEFT_CENTER,
        subtitle,
        FontId::new(11.5, FontFamily::Proportional),
        pal.muted,
    );
    resp.clicked()
}

fn nav_item(ui: &mut Ui, pal: &Palette, selected: bool, label: &str, trailing: &str, _dot: Color32, _small: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(4), pal.accent_bg);
        let bar = Rect::from_min_size(egui::pos2(rect.left(), rect.top() + 5.0), Vec2::new(2.0, 22.0));
        p.rect_filled(bar, CornerRadius::same(1), pal.accent);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(4), pal.panel_hover);
    }
    let fam = if selected { FontFamily::Name("bold".into()) } else { FontFamily::Proportional };
    p.text(
        egui::pos2(rect.left() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::new(13.0, fam),
        if selected { pal.text } else { pal.text2 },
    );
    p.text(
        egui::pos2(rect.right() - 10.0, rect.center().y),
        Align2::RIGHT_CENTER,
        trailing,
        FontId::new(11.5, FontFamily::Proportional),
        pal.muted,
    );
    resp.clicked()
}

fn nav_chip_item(ui: &mut Ui, pal: &Palette, selected: bool, ch: &str, label: &str, trailing: &str, _dot: Color32, idx: usize) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(4), pal.accent_bg);
        let bar = Rect::from_min_size(egui::pos2(rect.left(), rect.top() + 5.0), Vec2::new(2.0, 20.0));
        p.rect_filled(bar, CornerRadius::same(1), pal.accent);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(4), pal.panel_hover);
    }
    let (bg, fg) = pal.chip[idx % 8];
    let cr = Rect::from_min_size(egui::pos2(rect.left() + 10.0, rect.center().y - 9.0), Vec2::splat(18.0));
    p.rect_filled(cr, CornerRadius::same(4), if selected { pal.panel } else { bg });
    p.text(cr.center(), Align2::CENTER_CENTER, ch, FontId::new(11.5, FontFamily::Name("bold".into())), fg);
    let fam = if selected { FontFamily::Name("bold".into()) } else { FontFamily::Proportional };
    p.text(
        egui::pos2(rect.left() + 36.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::new(12.5, fam),
        if selected { pal.text } else { pal.text2 },
    );
    p.text(
        egui::pos2(rect.right() - 10.0, rect.center().y),
        Align2::RIGHT_CENTER,
        trailing,
        FontId::new(11.5, FontFamily::Proportional),
        pal.muted,
    );
    resp.clicked()
}

/// Komi 侧栏「平台」行（复刻 Komi Store：方形复选框 + 平台图标 + 名称，单选）
fn komi_platform_row(ui: &mut Ui, pal: &Palette, p: komi::FeedPlatform, selected: bool, icon: Option<&egui::TextureHandle>) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(4), pal.accent_bg);
    } else if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(4), pal.panel_hover);
    }
    // 14×14 方形复选框：选中实心 + 手绘对勾（默认字体没有 ✔ 字形）
    let cb = Rect::from_center_size(egui::pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(14.0));
    if selected {
        painter.rect_filled(cb, CornerRadius::same(2), pal.accent);
        let c = cb.center();
        painter.add(egui::Shape::line(
            vec![
                egui::pos2(c.x - 3.6, c.y + 0.1),
                egui::pos2(c.x - 1.0, c.y + 2.7),
                egui::pos2(c.x + 3.8, c.y - 2.6),
            ],
            Stroke::new(1.8, pal.accent_text),
        ));
    } else {
        painter.rect_stroke(cb, CornerRadius::same(2), Stroke::new(1.5, pal.border_strong), egui::StrokeKind::Inside);
    }
    let mut x = rect.left() + 32.0;
    if let Some(tex) = icon {
        let ir = Rect::from_center_size(egui::pos2(x + 8.0, rect.center().y), Vec2::splat(15.0));
        painter.image(
            tex.id(),
            ir,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            if selected { pal.text } else { pal.text2 },
        );
        x += 23.0;
    }
    let fam = if selected { FontFamily::Name("bold".into()) } else { FontFamily::Proportional };
    painter.text(
        egui::pos2(x, rect.center().y),
        Align2::LEFT_CENTER,
        p.label(),
        FontId::new(13.0, fam),
        if selected { pal.text } else { pal.text2 },
    );
    resp.clicked()
}

/// Komi / SKILLS 侧栏「分类」行（复刻 Komi Store：菱形标记 + 名称，选中为实心菱形，单选）
fn komi_category_row(ui: &mut Ui, pal: &Palette, label: &str, selected: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
    let painter = ui.painter();
    if resp.hovered() && !selected {
        painter.rect_filled(rect, CornerRadius::same(4), pal.panel_hover);
    }
    let c0 = egui::pos2(rect.left() + 16.0, rect.center().y);
    let r = 4.8;
    let pts = vec![
        egui::pos2(c0.x, c0.y - r),
        egui::pos2(c0.x + r, c0.y),
        egui::pos2(c0.x, c0.y + r),
        egui::pos2(c0.x - r, c0.y),
    ];
    if selected {
        painter.add(egui::Shape::convex_polygon(pts, pal.accent, Stroke::NONE));
    } else {
        painter.add(egui::Shape::closed_line(pts, Stroke::new(1.4, pal.muted)));
    }
    let fam = if selected { FontFamily::Name("bold".into()) } else { FontFamily::Proportional };
    painter.text(
        egui::pos2(rect.left() + 32.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::new(13.0, fam),
        if selected { pal.text } else { pal.text2 },
    );
    resp.clicked()
}

fn seg_button(ui: &mut Ui, pal: &Palette, label: &str, selected: bool, width: f32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click());
    let hovered = resp.hovered();
    let pressed = resp.is_pointer_button_down_on();
    let p = ui.painter();
    let bg = if selected {
        if pressed { pal.accent_hover } else { pal.accent }
    } else if pressed {
        pal.accent_bg
    } else if hovered {
        pal.panel_hover
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, CornerRadius::same(5), bg);
    if !selected {
        p.rect_stroke(
            rect.shrink(0.5),
            CornerRadius::same(5),
            Stroke::new(if pressed { 1.5 } else { 1.0 }, if pressed { pal.accent } else { pal.border }),
            egui::StrokeKind::Inside,
        );
    }
    let fg = if selected {
        pal.accent_text
    } else if pressed {
        pal.text
    } else {
        pal.text2
    };
    p.text(
        rect.center() + Vec2::new(0.0, if pressed { 0.5 } else { 0.0 }),
        Align2::CENTER_CENTER,
        label,
        FontId::new(12.5, FontFamily::Proportional),
        fg,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// 顶部工作区页签（本机软件 / Komi Store / YunX 下载）：应用图标 + 文字 + 选中底线
fn workspace_tab(ui: &mut Ui, pal: &Palette, icon: Option<&egui::TextureHandle>, title: &str, selected: bool) -> bool {
    let fam = if selected { FontFamily::Name("bold".into()) } else { FontFamily::Proportional };
    let font = FontId::new(14.0, fam);
    let color = if selected { pal.text } else { pal.text2 };
    let tg = ui.painter().layout_no_wrap(title.to_string(), font, color);
    let icon_sz = 16.0;
    let icon_gap = if icon.is_some() { 6.0 } else { 0.0 };
    let pad = 12.0;
    let w = icon_sz + icon_gap + tg.size().x + pad * 2.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() && !selected {
        p.rect_filled(rect, CornerRadius::same(5), pal.panel_hover);
    }
    if selected {
        let line = Rect::from_min_size(
            egui::pos2(rect.left() + pad - 4.0, rect.bottom() - 2.0),
            Vec2::new(rect.width() - (pad - 4.0) * 2.0, 2.0),
        );
        p.rect_filled(line, CornerRadius::same(1), pal.accent);
    }
    let x0 = rect.center().x - (icon_sz + icon_gap + tg.size().x) / 2.0;
    if let Some(tex) = icon {
        let ir = Rect::from_center_size(egui::pos2(x0 + icon_sz / 2.0, rect.center().y), Vec2::splat(icon_sz));
        p.image(
            tex.id(),
            ir,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    p.galley(
        egui::pos2(x0 + icon_sz + icon_gap, rect.center().y - tg.size().y / 2.0),
        tg,
        color,
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// 表单分组卡片：标题（编号徽标 + 标题 + 一行说明）与内容区，统一描边/圆角/内边距
fn form_section(ui: &mut Ui, pal: &Palette, num: &str, title: &str, desc: &str, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(pal.panel)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                cat_chip(ui, num, pal.accent_bg, pal.accent, 22.0);
                ui.label(bold(title, 14.0, pal.text));
                ui.label(reg(desc, 11.5, pal.muted));
            });
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                add(ui);
            });
        });
}

/// 等宽多列表单行：每列固定宽度，高度由内容决定（单行字段与下拉框可对齐）
fn form_cols(ui: &mut Ui, gap: f32, cols: usize, mut add: impl FnMut(&mut Ui, usize, f32)) {
    let total = ui.available_width();
    let col_w = ((total - gap * (cols.saturating_sub(1)) as f32) / cols as f32).floor();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for i in 0..cols {
            ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(col_w);
                add(ui, i, col_w);
            });
        }
    });
}

fn form_label(ui: &mut Ui, pal: &Palette, label: &str, required: bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.label(reg(label, 12.0, pal.text2));
        if required {
            ui.label(reg("*", 12.0, pal.danger));
        }
    });
}

/// 统一规格的表单输入框：宽 w × 高 34，输入文字 13.5 常规字体，占位提示用独立「hint」字体族
fn form_field(ui: &mut Ui, pal: &Palette, label: &str, required: bool, w: f32, value: &mut String, placeholder: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        form_label(ui, pal, label, required);
        let edit = egui::TextEdit::singleline(value)
            .hint_text(hint(placeholder, pal))
            .desired_width(w)
            .font(FontId::new(13.5, FontFamily::Proportional))
            .margin(Margin::symmetric(9, 6));
        ui.add_sized([w, 34.0], edit);
    });
}

    /// 关闭确认弹窗：最小化（后台继续运行）/ 退出程序 / 取消
    fn close_confirm(app: &mut App, ctx: &egui::Context) {
        if !app.close_dialog {
            return;
        }
        let pal = app.pal.clone();
        let mut do_min = false;
        let mut do_exit = false;
        let mut do_cancel = false;
        egui::Modal::new(egui::Id::new("close_confirm")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.horizontal(|ui| {
                let (c0, c1) = pal.chip[0];
                cat_chip(ui, "藏", c0, c1, 34.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(bold("要退出藏器吗？", 16.0, pal.text));
                    ui.label(reg(format!("藏器 v{}", VERSION), 11.0, pal.muted));
                });
            });
            ui.add_space(14.0);
            let mut remember = app.close_remember;
            if ui
                .checkbox(&mut remember, reg("记住我的选择", 12.0, pal.text2))
                .changed()
            {
                app.close_remember = remember;
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if button_w(ui, &pal, "最小化", Btn::Primary, 104.0).clicked() {
                    do_min = true;
                }
                if button_w(ui, &pal, "退出程序", Btn::Soft, 104.0).clicked() {
                    do_exit = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button_w(ui, &pal, "取消", Btn::Ghost, 80.0).clicked() {
                        do_cancel = true;
                    }
                });
            });
        });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            do_cancel = true;
        }
        if do_min {
            app.close_dialog = false;
            if app.close_remember {
                app.settings.close_action = "minimize".into();
                app.close_remember = false;
                app.settings.dirty = false;
                app.save_settings();
            }
            hide_to_tray(ctx);
        } else if do_exit {
            app.close_dialog = false;
            if app.close_remember {
                app.settings.close_action = "exit".into();
                app.close_remember = false;
                app.settings.dirty = false;
                app.save_settings();
            }
            app.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if do_cancel {
            app.close_dialog = false;
        }
    }

/// 收起到系统托盘：隐藏窗口而不是最小化——任务栏不再保留按钮（Win32 的 SW_HIDE 会连同任务栏按钮一起收起），
/// 后台下载 / 安装继续运行；托盘左键或右键「打开藏器」再还原。走 egui 视口命令让 winit 同步可见性状态。
fn hide_to_tray(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
}

impl eframe::App for App {
    /// 清屏色用不透明的主题背景色（浅色 #F7F7F5 / 深色 #0E0E0D），不用 eframe 默认的半透明深灰
    /// rgba(12,12,12,180)：窗口化 GL 偶发某一帧只呈上了清屏内容（鼠标高频滑动的设置界面出现过，
    /// 记录为单帧整块 RGB(9,9,9) 花屏）；换成主题底色后这种帧与正常背景同色，浅色主题下不再是黑块。
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 调试截图：延迟后请求一帧截图，收到后保存 PNG 并退出（用于在锁屏/远程会话下做界面回归截图）
        if let Some(path) = self.shot_path.clone() {
            if self.shot_requested {
                let img = ctx.input(|i| {
                    i.events.iter().find_map(|e| match e {
                        egui::Event::Screenshot { image, .. } => Some(image.clone()),
                        _ => None,
                    })
                });
                if let Some(img) = img {
                    let (w, h) = (img.size[0], img.size[1]);
                    let mut buf = Vec::with_capacity(w * h * 4);
                    for c in &img.pixels {
                        buf.extend_from_slice(&c.to_array());
                    }
                    let _ = image::save_buffer(&path, &buf, w as u32, h as u32, image::ColorType::Rgba8);
                    std::process::exit(0);
                }
            } else {
                let due = match self.shot_at {
                    Some(t) => t,
                    None => {
                        let t = Instant::now() + Duration::from_millis(self.shot_delay_ms);
                        self.shot_at = Some(t);
                        t
                    }
                };
                if Instant::now() >= due {
                    self.shot_requested = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
                }
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        // 0.05) 安装 / 覆盖升级时：安装程序会写入 quit_for_update.flag，这里优雅退出（正常移除托盘图标，不弹关闭确认）。
        // 启动 2 秒内不响应，避免残留的 flag 让刚启动的新版本立刻退出。
        {
            static UPTIME_ANCHOR: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
            let up = UPTIME_ANCHOR.get_or_init(Instant::now);
            if up.elapsed() > Duration::from_secs(2) {
                let flag = crate::util::appdata_dir().join("quit_for_update.flag");
                if flag.exists() {
                    let _ = std::fs::remove_file(&flag);
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        // 0) Windows 托盘 / 系统菜单的「退出」「打开」请求
        #[cfg(windows)]
        {
            if crate::winmenu::take_hide() {
                hide_to_tray(ctx);
            }
            // 0.0) 启动显示闸门：前两帧窗口保持隐藏、先让画面交换上屏，第 3 帧再显示（消除启动白屏闪烁）
            if crate::winmenu::startup_tick() {
                ctx.request_repaint();
            }
            if crate::winmenu::take_show() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            // 剪贴板提示浮窗：点了「打开」→ 切到 YunX 解析页、填入链接并自动解析
            if let Some(t) = crate::clipboard::popup_take_open() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                self.clipboard_suggest = None;
                self.view = View::Yunx;
                self.yunx_tab = 0;
                self.yunx_input = t;
                self.yunx_start(ctx);
            }
            if crate::winmenu::take_exit() {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        // 0.1) 点窗口关闭按钮：已记住的选择直接执行；否则弹窗让用户选「最小化 / 退出 / 取消」
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            match self.settings.close_action.as_str() {
                "minimize" => {
                    hide_to_tray(ctx);
                }
                "exit" => {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                _ => {
                    self.close_dialog = true;
                }
            }
        }
        // 1) 跟随系统主题轮询
        if self.settings.theme == "system" && self.last_theme_poll.elapsed() > Duration::from_millis(1200) {
            self.last_theme_poll = Instant::now();
            let sl = theme::system_is_light();
            if sl != self.sys_light {
                self.sys_light = sl;
                self.refresh_theme(ctx);
            }
        }
        // 1.5) 后台剪贴板检测：独立线程每 1s 轮询（主窗口隐藏到托盘也生效），
        // 这里同步开关 / 主题，并在前台停在解析页时更新建议条
        crate::clipboard::monitor_set_enabled(self.settings.clipboard_detect && !self.clipboard_disabled);
        crate::clipboard::monitor_set_dark(self.dark);
        if self.settings.clipboard_detect
            && !self.clipboard_disabled
            && self.last_clipboard_poll.elapsed() > Duration::from_millis(1000)
        {
            self.last_clipboard_poll = Instant::now();
            self.poll_clipboard(ctx);
        }
        // 2) 扫描结果
        while let Ok(data) = self.scan_rx.try_recv() {
            self.scan = Some(data);
            self.scanning = false;
            self.prune_uninstalled_auto();
            self.prune_shadowed_auto();
            self.absorb_discovered();
            self.start_link_enrich();
        }
        // 2.1) 自动发现条目的链接补全结果（后台 winget show / GitHub 查询）
        let mut cache_dirty = false;
        let mut link_applied = false;
        while let Ok((key, info)) = self.link_rx.try_recv() {
            self.link_pending.remove(&key);
            // 只有查询完成（非限流 / 网络临时失败）的结果才写入缓存，临时失败下次扫描重试
            if info.checked {
                self.link_cache.insert(key.clone(), info.clone());
                cache_dirty = true;
            }
            if self.apply_link_to_entries(&key, &info) {
                link_applied = true;
            }
        }
        if cache_dirty {
            self.save_link_cache();
        }
        if link_applied {
            self.save_custom();
            self.rebuild_entries();
            ctx.request_repaint();
        }
        // 2.2) 手动「重新查找主页 / GitHub」结果：只补缺失槽位并持久化，同步回填打开中的编辑弹窗
        let mut relink_dirty_cache = false;
        while let Ok((entry_id, res)) = self.relink_rx.try_recv() {
            self.relink_pending.remove(&entry_id);
            let orig = self.entries.iter().find(|x| x.id == entry_id).cloned();
            let (msg, kind) = match (&res, &orig) {
                (Err(err), _) => (format!("查找失败：{}", err), ToastKind::Err),
                (Ok(_), None) => ("该条目已不存在，无法写入链接".to_string(), ToastKind::Warn),
                (Ok(info), Some(orig_e)) => {
                    let mut added: Vec<&str> = Vec::new();
                    let mut new_download = orig_e.download.clone();
                    let mut new_github = orig_e.github.clone();
                    if new_download.trim().is_empty() {
                        let hp = if !info.homepage.trim().is_empty() { info.homepage.trim() } else { info.github.trim() };
                        if !hp.is_empty() {
                            new_download = hp.to_string();
                            added.push("官网");
                        }
                    }
                    if new_github.trim().is_empty() && !info.github.trim().is_empty() {
                        new_github = info.github.trim().to_string();
                        added.push("GitHub");
                    }
                    if !added.is_empty() {
                        let mut e = orig_e.clone();
                        e.download = new_download.clone();
                        e.github = new_github.clone();
                        if let Some(pos) = self.custom.entries.iter().position(|x| x.id == e.id) {
                            self.custom.entries[pos] = e;
                        } else {
                            self.custom.entries.push(e);
                        }
                        self.save_custom();
                        self.rebuild_entries();
                    }
                    // 更新链接缓存（保留缓存里已有的非空字段）
                    let ck = Self::link_cache_key(orig_e);
                    let entry_c = self.link_cache.entry(ck).or_default();
                    if entry_c.homepage.is_empty() {
                        entry_c.homepage = info.homepage.clone();
                    }
                    if entry_c.github.is_empty() {
                        entry_c.github = info.github.clone();
                    }
                    entry_c.checked = info.checked;
                    relink_dirty_cache = true;

                    if !added.is_empty() {
                        (format!("已为「{}」找到{}链接", orig_e.name, added.join("和")), ToastKind::Ok)
                    } else if !new_download.trim().is_empty() && !new_github.trim().is_empty() {
                        (format!("「{}」官网与 GitHub 链接已齐全", orig_e.name), ToastKind::Info)
                    } else {
                        (format!("「{}」暂未找到缺失的官网 / GitHub 链接", orig_e.name), ToastKind::Warn)
                    }
                }
            };
            // 若编辑弹窗仍开着同一条目：把查到的链接回填进空输入框并显示行内结果
            if self.relink_form_entry.as_deref() == Some(entry_id.as_str())
                && self.edit_id.as_deref() == Some(entry_id.as_str())
                && self.add_open
            {
                if let Ok(info) = &res {
                    if self.add.download.trim().is_empty() {
                        let hp = if !info.homepage.trim().is_empty() { info.homepage.trim() } else { info.github.trim() };
                        if !hp.is_empty() {
                            self.add.download = hp.to_string();
                        }
                    }
                    if self.add.github.trim().is_empty() && !info.github.trim().is_empty() {
                        self.add.github = info.github.trim().to_string();
                    }
                }
                self.relink_form_msg = Some(msg.clone());
            }
            self.toast_visible(msg, kind);
            ctx.request_repaint();
        }
        if relink_dirty_cache {
            self.save_link_cache();
        }
        if self.rescan_flag.swap(false, Ordering::Relaxed) {
            self.trigger_scan();
        }
        // 3) 测速结果
        let probe_res = self.probe_rx.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some(res) = probe_res {
            self.probe_state = ProbeState::Done(res);
            self.probe_rx = None;
        }
        // 3.5) 检查更新结果（Gitee Release）
        let upd_res = self.update_rx.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some(res) = upd_res {
            self.update_rx = None;
            let was_auto = self.update_check_auto;
            self.next_auto_check = Some(Instant::now() + Duration::from_secs(AUTO_UPDATE_CHECK_SECS));
            match &res {
                Ok(info) => {
                    if selfupdate::is_newer(&info.version, VERSION) {
                        // 发现新版：可点击提示直达「应用更新」页签，不打断当前操作弹窗；手动检查结果直接显示在该页内
                        self.push_update_toast(format!("发现新版本 v{} · 点击前往更新", info.version));
                    } else if !was_auto {
                        self.toast(format!("已是最新版本 v{}（远端最新 {}）", VERSION, info.tag), ToastKind::Info);
                    }
                }
                Err(e) if e.contains("尚无") => {
                    if !was_auto {
                        self.toast(format!("Gitee 仓库尚无 Release 或版本标签，当前 v{} 即最新", VERSION), ToastKind::Info);
                    }
                }
                Err(e) => {
                    if !was_auto {
                        self.toast(format!("检查更新失败：{}", e), ToastKind::Err);
                    }
                }
            }
            self.update_state = UpdateState::Done(res);
        }
        // 3.55) 自动检测更新：启动约 2 秒后首次检查，之后每 6 小时一次
        if self.settings.auto_check_update {
            let now = Instant::now();
            let due = match self.next_auto_check {
                None => {
                    self.next_auto_check = Some(now + Duration::from_millis(2000));
                    false
                }
                Some(t) => now >= t,
            };
            if due && !matches!(self.update_state, UpdateState::Checking) {
                self.next_auto_check = Some(now + Duration::from_secs(AUTO_UPDATE_CHECK_SECS));
                self.start_update_check_ex(ctx, true);
            }
        } else {
            self.next_auto_check = None;
        }
        // 3.56) 数据同步：后台结果 + 自动同步（启动约 5 秒后一次，之后每 10 分钟）
        let sync_res = self.sync_rx.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some((cfg, res)) = sync_res {
            self.sync_rx = None;
            self.sync_busy = false;
            self.reload_after_sync();
            self.sync_last_text = sync::last_summary(&cfg).unwrap_or_default();
            match res {
                Ok(rep) => {
                    self.sync_run_notice = format!("同步完成：{}", rep.summary());
                }
                Err(e) => {
                    self.toast(e, ToastKind::Err);
                }
            }
        }
        let test_res = self.sync_test_rx.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some((_cfg, res)) = test_res {
            self.sync_test_rx = None;
            match res {
                Ok(msg) => {
                    self.toast(msg.clone(), ToastKind::Ok);
                    self.sync_run_notice = msg;
                }
                Err(e) => {
                    self.sync_run_notice = format!("连接失败：{}", e);
                    self.toast(format!("同步目标连接失败：{}", e), ToastKind::Err);
                }
            }
        }
        let auto_sync_cfg = sync::SyncConfig::from_settings(&self.settings);
        if self.settings.sync_auto && auto_sync_cfg.is_configured() {
            let now = Instant::now();
            let due = match self.next_auto_sync {
                None => {
                    self.next_auto_sync = Some(now + Duration::from_secs(5));
                    false
                }
                Some(t) => now >= t,
            };
            if due && !self.sync_busy && !self.settings_open {
                self.next_auto_sync = Some(now + Duration::from_secs(AUTO_SYNC_SECS));
                self.start_sync(ctx);
            }
        } else {
            self.next_auto_sync = None;
            self.cfg_auto_sync_at = None;
        }
        // 数据变更（新增收藏 / 发现的应用 / 忽略名单 / Cookie）落盘后防抖 8 秒自动同步
        if self.settings.sync_auto && sync::take_data_touched() && self.cfg_auto_sync_at.is_none() {
            self.cfg_auto_sync_at = Some(Instant::now() + Duration::from_secs(8));
        }
        // 同步配置保存/应用后的防抖自动同步：8 秒到点且没有未保存编辑时执行（设置窗口开着也可执行）
        if let Some(t) = self.cfg_auto_sync_at {
            if Instant::now() >= t {
                self.cfg_auto_sync_at = None;
                let cfg = sync::SyncConfig::from_settings(&self.settings);
                if self.settings.sync_auto && !self.settings.dirty && !self.sync_busy && cfg.is_configured() {
                    self.next_auto_sync = Some(Instant::now() + Duration::from_secs(AUTO_SYNC_SECS));
                    self.start_sync(ctx);
                }
            }
        }
        // 3.55) Komi Store 卡片图标（GitHub 头像）下载结果
        while let Ok((owner, res)) = self.komi_icon_rx.try_recv() {
            self.komi_icons_pending.remove(&owner);
            match res {
                Ok(bytes) => {
                    if let Some(tex) = png_texture(ctx, &format!("komi-icon-{}", owner), &bytes, 64) {
                        self.komi_icons.insert(owner, tex);
                    } else {
                        self.komi_icons_failed.insert(owner);
                    }
                }
                Err(_) => {
                    self.komi_icons_failed.insert(owner);
                }
            }
        }
        // 3.56) 本机软件卡片图标：后台提取完成 → 建纹理（失败记入失败集，不再重复请求）
        while let Ok((key, res)) = self.local_icon_rx.try_recv() {
            self.local_icons_pending.remove(&key);
            match res {
                Some((w, h, rgba)) if w > 0 && h > 0 && rgba.len() == (w * h * 4) as usize => {
                    let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                    let tex = ctx.load_texture(
                        format!("local-icon-{}", key),
                        img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.local_icons.insert(key, tex);
                }
                _ => {
                    self.local_icons_failed.insert(key);
                }
            }
        }
        // 3.6) Komi Store / YunX 后台消息
        while let Ok(msg) = self.komi_res_rx.try_recv() {
            match msg {
                KomiRes::Feed { key, res } => {
                    if key == self.komi_key {
                        self.komi_feed_refreshing = false;
                        match res {
                            Ok((repos, more)) => {
                                self.komi_feed_cache.insert(
                                    key.clone(),
                                    KomiFeedSnap {
                                        repos: repos.clone(),
                                        page: 1,
                                        has_more: more,
                                        scroll_y: 0.0,
                                    },
                                );
                                self.komi_feed = KomiFeed::Done(Ok(repos));
                                self.komi_page = 1;
                                self.komi_has_more = more;
                                self.komi_auto_more_y = None;
                            }
                            Err(e) => {
                                self.komi_feed = KomiFeed::Done(Err(e));
                                self.komi_has_more = false;
                            }
                        }
                        self.komi_more_loading = false;
                    } else if let Ok((repos, more)) = &res {
                        // 切走后第 1 页才返回：仍写入缓存，切回时直接命中，不落灰白屏
                        if self.komi_feed_cache.len() > 40 {
                            self.komi_feed_cache.clear();
                        }
                        self.komi_feed_cache.insert(
                            key.clone(),
                            KomiFeedSnap {
                                repos: repos.clone(),
                                page: 1,
                                has_more: *more,
                                scroll_y: 0.0,
                            },
                        );
                    }
                }
                KomiRes::More { key, page, res } => {
                    if key == self.komi_key {
                        self.komi_more_loading = false;
                        match res {
                            Ok((repos, more)) => {
                                self.komi_page = page;
                                self.komi_has_more = more;
                                let mut grew = false;
                                if let KomiFeed::Done(Ok(list)) = &mut self.komi_feed {
                                    let before = list.len();
                                    for r in repos {
                                        if !list.iter().any(|x| x.full_name.eq_ignore_ascii_case(&r.full_name)) {
                                            list.push(r);
                                        }
                                    }
                                    grew = list.len() > before;
                                }
                                // 有新条目追加：允许继续触底自动加载（若追加后仍贴近底部会接着拉下一页）；
                                // 一整页全被去重（没有增长）则保持锁定，等用户滚动后再试，避免空转连发请求
                                if grew {
                                    self.komi_auto_more_y = None;
                                }
                            }
                            Err(e) => {
                                // 失败保持锁定：同一滚动位置不反复自动重试，用户继续滚动或点「加载更多」才再请求
                                self.toast(format!("加载更多失败：{}", e), ToastKind::Err)
                            }
                        }
                    }
                }
                KomiRes::Release { full_name, res } => self.komi_apply_release(full_name, res),
                KomiRes::Detail { full_name, res } => {
                    if let Ok(rels) = &res {
                        let ck = full_name.to_lowercase();
                        if self.komi_rel_cache.len() > 80 {
                            self.komi_rel_cache.clear();
                        }
                        self.komi_rel_cache.insert(ck, rels.clone());
                    }
                    if let Some((repo, cur)) = &self.komi_detail {
                        if repo.full_name.eq_ignore_ascii_case(&full_name) {
                            // 后台静默刷新失败且当前已有缓存内容：保留已展示内容不清空
                            let keep_cached = res.is_err() && matches!(cur, KomiDetailState::Done(Ok(_)));
                            if !keep_cached {
                                self.komi_detail = Some((repo.clone(), KomiDetailState::Done(res)));
                            }
                            // 保留用户已选择的版本下标（越界时才归 0）
                            if self.komi_rel_idx > 0 {
                                if let Some((_, st)) = &self.komi_detail {
                                    if let KomiDetailState::Done(Ok(rels)) = st {
                                        if self.komi_rel_idx >= rels.len() {
                                            self.komi_rel_idx = 0;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                KomiRes::Readme { full_name, res } => {
                    if let Ok(md) = &res {
                        let ck = full_name.to_lowercase();
                        if self.komi_readme_cache.len() > 80 {
                            self.komi_readme_cache.clear();
                        }
                        self.komi_readme_cache.insert(ck, md.clone());
                    }
                    if let Some((repo, _)) = &self.komi_detail {
                        if repo.full_name.eq_ignore_ascii_case(&full_name) {
                            let keep_cached = res.is_err() && matches!(self.komi_readme, Some(Ok(_)));
                            if !keep_cached {
                                self.komi_readme = Some(res);
                            }
                        }
                    }
                }
                KomiRes::ReadmeTr { full_name, source, res } => {
                    self.komi_readme_tr_busy.remove(&full_name);
                    let was_auto = self.komi_readme_tr_active_auto;
                    match res {
                        Ok(text) => {
                            self.komi_readme_tr_failed.remove(&full_name);
                            self.komi_tr_pause_notified = false;
                            self.tr_cache_put("md", &source, &text);
                            self.komi_readme_orig.remove(&full_name);
                            self.komi_file.readme_translations.insert(full_name.clone(), text);
                            komi::save(&self.komi_file);
                        }
                        Err(e) => {
                            self.komi_readme_tr_failed.insert(full_name.clone());
                            if komi::is_quota_error(&e) {
                                self.komi_pause_translate(true);
                            } else if komi::is_rate_error(&e) {
                                self.komi_pause_translate(false);
                            } else if !was_auto {
                                self.toast(format!("README 翻译失败：{}", e), ToastKind::Err);
                            }
                        }
                    }
                }
                KomiRes::ReleaseTr { key, source, res } => {
                    self.komi_rel_tr_busy.remove(&key);
                    let was_auto = self.komi_rel_tr_active_auto;
                    match res {
                        Ok(text) => {
                            self.komi_rel_tr_failed.remove(&key);
                            self.komi_tr_pause_notified = false;
                            self.tr_cache_put("md", &source, &text);
                            self.komi_rel_orig.remove(&key);
                            self.komi_file.release_translations.insert(key.clone(), text);
                            komi::save(&self.komi_file);
                        }
                        Err(e) => {
                            self.komi_rel_tr_failed.insert(key.clone());
                            if komi::is_quota_error(&e) {
                                self.komi_pause_translate(true);
                            } else if komi::is_rate_error(&e) {
                                self.komi_pause_translate(false);
                            } else if !was_auto {
                                self.toast(format!("RELEASE 翻译失败：{}", e), ToastKind::Err);
                            }
                        }
                    }
                }
                KomiRes::StarStatus { full_name, res } => {
                    if let Ok(b) = res {
                        self.komi_starred.insert(full_name, b);
                    }
                }
                KomiRes::RepoMeta { full_name, res } => {
                    if let Ok(info) = res {
                        if let Some((cur, _)) = &mut self.komi_detail {
                            if cur.full_name.eq_ignore_ascii_case(&full_name) {
                                *cur = info;
                            }
                        }
                    }
                }
                KomiRes::Star { full_name, res } => {
                    self.komi_star_busy = false;
                    match res {
                        Ok(star) => {
                            self.komi_starred.insert(full_name.clone(), star);
                            if star {
                                self.toast(format!("已 Star {}", full_name), ToastKind::Ok);
                            } else {
                                self.toast(format!("已取消 Star {}", full_name), ToastKind::Info);
                            }
                        }
                        Err(e) => self.toast(format!("Star 失败：{}", e), ToastKind::Err),
                    }
                }
                KomiRes::GithubList { idx, gen, page, res } => {
                    if idx < 2 && gen == self.komi_gh_gen[idx] {
                        if page <= 1 {
                            self.komi_gh_page[idx] = 1;
                            self.komi_gh_more_busy[idx] = false;
                            self.komi_gh_auto_more_y[idx] = None;
                            self.komi_gh_more_failed[idx] = false;
                            self.komi_gh_feed[idx] = KomiGhFeed::Done(res);
                        } else {
                            self.komi_gh_more_busy[idx] = false;
                            match res {
                                Ok((repos, more)) => {
                                    self.komi_gh_page[idx] = page;
                                    let mut more_keep = false;
                                    if let KomiGhFeed::Done(Ok((list, has_more))) = &mut self.komi_gh_feed[idx] {
                                        let before = list.len();
                                        for r in repos {
                                            if !list.iter().any(|x| x.full_name.eq_ignore_ascii_case(&r.full_name)) {
                                                list.push(r);
                                            }
                                        }
                                        *has_more = more && list.len() > before;
                                        more_keep = *has_more;
                                    }
                                    self.komi_gh_more_failed[idx] = false;
                                    // 追加到新条目后仍贴近底部则允许继续自动加载；整页无增长则保持锁定避免空转
                                    if more_keep {
                                        self.komi_gh_auto_more_y[idx] = None;
                                    }
                                }
                                Err(e) => {
                                    self.komi_gh_more_failed[idx] = true;
                                    self.toast(format!("加载更多失败：{}", e), ToastKind::Err);
                                }
                            }
                        }
                    }
                }
            }
        }
        // 简介翻译结果
        let tr_res = self.komi_tr_rx.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some((full_name, source, res)) = tr_res {
            self.komi_tr_rx = None;
            self.komi_tr_busy.remove(&full_name);
            let was_auto = self.komi_tr_active_auto;
            match res {
                Ok(text) => {
                    self.komi_tr_failed.remove(&full_name);
                    self.komi_tr_pause_notified = false;
                    self.tr_cache_put("desc", &source, &text);
                    self.komi_file.translations.insert(full_name.clone(), text);
                    self.komi_orig.remove(&full_name);
                    komi::save(&self.komi_file);
                }
                Err(e) => {
                    self.komi_tr_failed.insert(full_name.clone());
                    if komi::is_quota_error(&e) {
                        // 当日免费额度用完：暂停自动翻译 24 小时并清空等待队列，只弹一次提示
                        self.komi_pause_translate(true);
                    } else if komi::is_rate_error(&e) {
                        // 瞬时请求限流：暂停 60 秒后再继续
                        self.komi_pause_translate(false);
                    } else if !was_auto {
                        self.toast(format!("翻译失败：{}", e), ToastKind::Err);
                    }
                }
            }
        }
        // 简介翻译队列：上一条完成后再取下一条（自动翻译 / 卡片「译」按钮）；
        // 自动翻译两次请求至少间隔 1.2s，额度用完暂停期间直接跳过，避免逐条 429 刷屏
        if self.komi_tr_rx.is_none() {
            const TR_GAP: Duration = Duration::from_millis(1200);
            while let Some((full, text, auto)) = self.komi_tr_queue.pop_front() {
                self.komi_tr_queued.remove(&full);
                if self.komi_file.translations.contains_key(&full) || self.komi_tr_busy.contains(&full) {
                    continue;
                }
                if auto && (self.komi_tr_paused() || self.komi_tr_failed.contains(&full)) {
                    continue;
                }
                if auto && self.tr_cache_get("desc", &text).is_none() {
                    if let Some(last) = self.komi_tr_last_at {
                        let passed = last.elapsed();
                        if passed < TR_GAP {
                            self.komi_tr_queue.push_front((full.clone(), text, auto));
                            self.komi_tr_queued.insert(full);
                            ctx.request_repaint_after(TR_GAP - passed);
                            break;
                        }
                    }
                }
                self.komi_translate(ctx, &full, &text, auto);
                break;
            }
        }
        // 云盘账号弹窗 / 账号密码登录弹窗
        self.pan_account_modal_ui(ctx);
        self.pan_pwd_modal_ui(ctx);
        // 云盘账号信息刷新结果（昵称 / 登录账号 / 空间容量 / 失效判定）
        // 可能同时有多个刷新任务在跑（进页面全量刷新 + 登录成功后的单账号刷新），逐条消费不互相覆盖
        while let Ok(list) = self.pan_info_rx.try_recv() {
            self.pan_info_inflight = self.pan_info_inflight.saturating_sub(1);
            if self.pan_info_inflight == 0 {
                self.pan_info_busy = false;
            }
            let mut changed = false;
            let mut bad: Vec<String> = Vec::new();
            for (key, id, info) in list {
                // 旧的全量刷新晚于单账号刷新返回时，不要用旧结果覆盖更新过的同一账号
                if let Some(old) = self.pan_infos.get(&id) {
                    let old_has_quota = old.unlimited || (old.used.is_some() && old.total.unwrap_or(0) > 0);
                    let new_has_quota = info.unlimited || (info.used.is_some() && info.total.unwrap_or(0) > 0);
                    if old.valid == Some(true) && info.valid == Some(true) && old_has_quota && !new_has_quota {
                        continue;
                    }
                }
                self.pan_infos.insert(id.clone(), info.clone());
                match info.valid {
                    Some(true) => {
                        if !info.nickname.trim().is_empty() || !info.account.trim().is_empty() {
                            // WebDAV 的 account 字段保存服务器地址作为连接身份，刷新只更新昵称，不用用户名覆盖
                            let acct_field = if key == "webdav" { "" } else { info.account.as_str() };
                            self.pan_login.update_meta(&key, &id, &info.nickname, acct_field);
                            changed = true;
                        }
                    }
                    Some(false) => {
                        let label = yunx::account_platforms()
                            .iter()
                            .find(|p| p.key == key)
                            .map(|p| p.label)
                            .unwrap_or("云盘");
                        if !bad.iter().any(|b| b == label) {
                            bad.push(label.to_string());
                        }
                    }
                    None => {}
                }
            }
            if changed {
                yunx::save_login(&self.pan_login);
            }
            if !bad.is_empty() {
                self.toast(
                    format!("{} 登录态已失效，请在账号「更多」里重新登录或退出", bad.join("、")),
                    ToastKind::Warn,
                );
            }
        }
        // 账号密码登录结果
        let pwd_res = self.pan_pwd_rx.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some(res) = pwd_res {
            self.pan_pwd_rx = None;
            self.pan_pwd_busy = false;
            match res {
                Ok(cred) => {
                    let key = self.pan_pwd_key.clone();
                    let acct = self.pan_pwd_user.trim().to_string();
                    let custom_name = self.pan_pwd_name.trim().to_string();
                    let add_new = self.pan_add_new;
                    self.pan_add_new = false;
                    // WebDAV 以服务器地址作为账号身份，同一用户名在不同服务器上是不同连接
                    let identity = if key == "webdav" {
                        drive::webdav_identity(&cred)
                    } else {
                        acct.clone()
                    };
                    let id = self.pan_login.add_account(&key, &cred, add_new, "password", &identity);
                    if key == "webdav" {
                        let display = if !custom_name.is_empty() {
                            custom_name
                        } else {
                            drive::webdav_server_label(&identity)
                        };
                        self.pan_login.update_meta("webdav", &id, &display, "");
                    }
                    yunx::save_login(&self.pan_login);
                    self.pan_pwd_key.clear();
                    self.pan_pwd_name.clear();
                    self.pan_pwd_url.clear();
                    self.pan_pwd_pass.clear();
                    let label = yunx::account_platforms()
                        .iter()
                        .find(|p| p.key == key)
                        .map(|p| p.label)
                        .unwrap_or("云盘");
                    if drive::platform_of_key(&key).map(drive::is_drive_platform).unwrap_or(false) {
                        self.start_pan_refresh(ctx, Some((key.clone(), id)));
                        self.toast(
                            if key == "webdav" {
                                format!("{} 配置已保存，正在校验连接…", label)
                            } else {
                                format!("{} 登录成功，正在校验并获取账号信息…", label)
                            },
                            ToastKind::Info,
                        );
                    } else {
                        self.toast(format!("{} 登录成功", label), ToastKind::Ok);
                    }
                }
                Err(e) => self.toast(e, ToastKind::Err),
            }
        }
        // 账号「网页登录」窗口结果（内嵌 WebView2 自动获取 Cookie：云盘 + 视频账号共用）
        let web_ev = self.pan_web.as_ref().and_then(|s| match s.rx.try_recv() {
            Ok(ev) => Some(ev),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(weblogin::WebLoginEvent::Cancelled),
        });
        if let Some(ev) = web_ev {
            let key = self.pan_web.take().map(|s| s.key).unwrap_or("");
            // 平台名优先取网页登录规格（含视频账号），其次退回云盘平台表
            let label = weblogin::spec_for(key)
                .map(|s| s.label)
                .or_else(|| yunx::account_platforms().iter().find(|p| p.key == key).map(|p| p.label))
                .unwrap_or("账号");
            match ev {
                weblogin::WebLoginEvent::Captured(cred) => {
                    let add_new = self.pan_add_new;
                    self.pan_add_new = false;
                    let id = self.pan_login.add_account(key, &cred, add_new, "web", "");
                    yunx::save_login(&self.pan_login);
                    if self.pan_edit_platform == key {
                        self.pan_cookie_edit = self.pan_login.get(key);
                    }
                    if drive::platform_of_key(key).map(drive::is_drive_platform).unwrap_or(false) {
                        self.start_pan_refresh(ctx, Some((key.to_string(), id)));
                        self.toast(format!("已通过网页登录获取 {} 登录信息，正在校验并获取账号信息…", label), ToastKind::Info);
                    } else {
                        self.toast(format!("已通过网页登录获取 {} 登录信息并保存", label), ToastKind::Ok);
                    }
                }
                weblogin::WebLoginEvent::Cancelled => {
                    self.toast(format!("已取消 {} 网页登录", label), ToastKind::Info);
                }
                weblogin::WebLoginEvent::Failed(e) => {
                    self.toast(format!("{} 网页登录失败：{}", label, e), ToastKind::Err);
                }
            }
        }
        // 视频平台后台解析结果
        let vres = self.video_rx.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(v) => Some(Some(v)),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
        });
        if let Some(res) = vres {
            self.video_rx = None;
            match res {
                Some(Ok(r)) => {
                    let n = r.medias.len();
                    self.yunx_state = YunxUi::Video(r);
                    self.toast(format!("视频解析成功，共 {} 项可下载", n), ToastKind::Ok);
                }
                Some(Err(e)) => {
                    let label = video::detect_link(&self.yunx_input)
                        .map(|l| l.platform.label())
                        .unwrap_or("视频");
                    self.yunx_state = YunxUi::Error(format!("{} 解析失败：{}", label, e));
                }
                None => {
                    self.yunx_state = YunxUi::Error("视频解析线程意外结束，请重试".into());
                }
            }
        }
        // 网盘上传完成后的延迟补刷（上传进度 / 结果走任务队列事件）
        self.drive_upload_refresh_tick(ctx);
        self.drive_preview_poll();
        // 网盘 / 分享后台消息
        let mut dmsgs: Vec<DriveMsg> = Vec::new();
        let mut ddisc = false;
        if let Some(rx) = &self.drive_rx {
            loop {
                match rx.try_recv() {
                    Ok(m) => dmsgs.push(m),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        ddisc = true;
                        break;
                    }
                }
            }
        }
        if !dmsgs.is_empty() || ddisc {
            self.drive_rx = None;
            self.drive_busy = false;
        }
        for m in dmsgs {
            match m {
                DriveMsg::ShareParsed { platform, url, res } => match res {
                    Ok((sctx, files)) => {
                        self.yunx_state = YunxUi::Share(ShareUi {
                            platform,
                            url,
                            ctx: sctx,
                            trail: Vec::new(),
                            files,
                            selected: Default::default(),
                            error: String::new(),
                        });
                    }
                    Err(e) => {
                        self.yunx_state = YunxUi::Error(format!("{} 分享解析失败：{}", platform.label(), e));
                    }
                },
                DriveMsg::Listed { gen, trail, res, ctx: nctx } => {
                    if gen == self.drive_gen {
                        match &mut self.yunx_state {
                            YunxUi::Share(s) => {
                                if let Some(c) = nctx {
                                    s.ctx = c;
                                }
                                s.trail = trail;
                                s.selected.clear();
                                match res {
                                    Ok(f) => {
                                        s.files = f;
                                        s.error.clear();
                                    }
                                    Err(e) => s.error = e,
                                }
                            }
                            YunxUi::Drive(d) => {
                                d.trail = trail;
                                d.selected.clear();
                                match res {
                                    Ok(f) => {
                                        d.files = f;
                                        d.error.clear();
                                    }
                                    Err(e) => d.error = e,
                                }
                            }
                            _ => {}
                        }
                    }
                }
                DriveMsg::Dl { items, open_dir } => {
                    let is_batch = open_dir.is_some();
                    let total = items.len();
                    let mut ok_n = 0usize;
                    let mut skip_n = 0usize;
                    let mut fail_n = 0usize;
                    let mut first_err: Option<String> = None;
                    for (name, r) in items {
                        match r {
                            Ok(spec) => {
                                let added = if is_batch {
                                    self.yunx_submit_spec_quiet(&name, &spec)
                                } else {
                                    self.yunx_submit_spec(&name, &spec)
                                };
                                if added {
                                    ok_n += 1;
                                } else {
                                    skip_n += 1;
                                }
                            }
                            Err(e) => {
                                fail_n += 1;
                                if first_err.is_none() {
                                    first_err = Some(if is_batch && !name.is_empty() {
                                        format!("{}：{}", name, e)
                                    } else {
                                        e.clone()
                                    });
                                }
                                if !is_batch {
                                    match &mut self.yunx_state {
                                        YunxUi::Share(s) => s.error = e.clone(),
                                        YunxUi::Drive(d) => d.error = e.clone(),
                                        _ => {}
                                    }
                                    self.toast(e, ToastKind::Err);
                                }
                            }
                        }
                    }
                    if is_batch {
                        if skip_n > 0 && first_err.is_none() {
                            let msg = if ok_n > 0 {
                                format!("已添加 {} 个下载任务，跳过 {} 个重复任务", ok_n, skip_n)
                            } else {
                                format!("所选 {} 个文件已在下载任务中，未重复添加", skip_n)
                            };
                            self.toast(msg, ToastKind::Warn);
                        }
                        if let Some(err) = first_err {
                            let msg = if fail_n > 1 {
                                format!("{}（另有 {} 项获取失败）", err, fail_n - 1)
                            } else {
                                err
                            };
                            if let YunxUi::Drive(d) = &mut self.yunx_state {
                                d.error = msg.clone();
                            }
                            self.toast(msg, ToastKind::Err);
                        }
                        if let Some(dir) = &open_dir {
                            if ok_n > 0 {
                                let _ = std::fs::create_dir_all(dir);
                                self.toast(
                                    format!("文件夹已加入下载：{} 个文件，保存到 {}", ok_n, dir.display()),
                                    ToastKind::Ok,
                                );
                            } else if total == 0 && fail_n == 0 {
                                self.toast("文件夹是空的，没有可下载的文件", ToastKind::Info);
                            }
                        }
                    }
                }
                DriveMsg::Done { title, res } => match res {
                    Ok(()) => {
                        self.toast(format!("{}成功", title), ToastKind::Ok);
                        let trail = match &self.yunx_state {
                            YunxUi::Share(s) => Some(s.trail.clone()),
                            YunxUi::Drive(d) => Some(d.trail.clone()),
                            _ => None,
                        };
                        if let Some(t) = trail {
                            self.yunx_enter_dir(ctx, t);
                        }
                    }
                    Err(e) => self.toast(e, ToastKind::Err),
                },
                DriveMsg::MoveListed { .. } | DriveMsg::ShareDone { .. } => {}
            }
        }
        // 移动弹窗 / 分享弹窗的独立通道消息
        let mut aux_msgs: Vec<DriveMsg> = Vec::new();
        if let Some(rx) = &self.drive_aux_rx {
            loop {
                match rx.try_recv() {
                    Ok(m) => aux_msgs.push(m),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.drive_aux_rx = None;
                        break;
                    }
                }
            }
        }
        for m in aux_msgs {
            match m {
                DriveMsg::MoveListed { gen, res } => {
                    if gen == self.drive_move_gen {
                        self.drive_move_busy = false;
                        match res {
                            Ok(files) => {
                                self.drive_move_dirs = files.into_iter().filter(|f| f.is_dir).collect();
                                self.drive_move_err.clear();
                            }
                            Err(e) => self.drive_move_err = e,
                        }
                    }
                }
                DriveMsg::ShareDone { res, .. } => {
                    self.drive_share_busy = false;
                    match res {
                        Ok(o) => {
                            self.drive_share_url = o.url;
                            self.drive_share_pwd = o.pwd;
                            self.drive_share_period = o.period_days;
                            self.drive_share_err.clear();
                            self.toast("分享链接已生成", ToastKind::Ok);
                        }
                        Err(e) => {
                            if self.drive_share_open {
                                self.drive_share_err = e.clone();
                            }
                            self.toast(e, ToastKind::Err);
                        }
                    }
                }
                _ => {}
            }
        }
        // 4) 任务完成 / 暂停事件 → toast
        let events: Vec<crate::jobs::JobEvent> = {
            let mut ev = self.jobs.events.lock().unwrap();
            ev.drain(..).collect()
        };
        for evt in events {
            let id = evt.id;
            let (title, status, upload_target, is_download) = {
                let l = self.jobs.list.lock().unwrap();
                match l.iter().find(|j| j.id == id) {
                    Some(j) => (
                        j.title.clone(),
                        j.status(),
                        if j.is_upload() { j.upload_target() } else { None },
                        j.is_download(),
                    ),
                    None => continue,
                }
            };
            match evt.outcome {
                crate::jobs::JobOutcome::Done => {
                    self.uninstall_fallback.remove(&id);
                    if let Some((p, dir)) = upload_target.clone() {
                        // 网盘上传完成：刷新当前所在的目标目录（并安排一次延迟补刷，网盘列表有短暂缓存）
                        self.toast_visible(format!("上传完成：{}", title.trim_start_matches("上传 ")), ToastKind::Ok);
                        self.yunx_refresh_dir_if(ctx, p, &dir);
                        self.drive_upload_refresh_at = Some((Instant::now() + Duration::from_millis(2200), p, dir));
                    } else if is_download {
                        // 下载完成：明确提示（不受 Ok 静默过滤影响）
                        self.toast_visible(format!("下载完成：{}", Self::download_done_name(&title)), ToastKind::Ok);
                    } else {
                        self.toast(format!("完成：{}", title), ToastKind::Ok);
                    }
                    if let Some(pos) = self.komi_pending.iter().position(|(jid, _)| *jid == id) {
                        let (_, item) = self.komi_pending.remove(pos);
                        self.komi_file
                            .installed
                            .retain(|x| !x.full_name.eq_ignore_ascii_case(&item.full_name));
                        self.komi_file.installed.push(item);
                        komi::save(&self.komi_file);
                    }
                }
                crate::jobs::JobOutcome::Paused => {
                    if !self.quiet_pause_ids.remove(&id) {
                        self.toast(format!("已暂停：{}", title), ToastKind::Info);
                    }
                }
                crate::jobs::JobOutcome::Failed => {
                    self.komi_pending.retain(|(jid, _)| *jid != id);
                    // 任务卸载：winget 卸载失败时自动改用备选卸载（注册表 UninstallString / 安装目录里的卸载程序）
                    let mut fell_back = false;
                    if let Some((name, fallback)) = self.uninstall_fallback.remove(&id) {
                        if let Some(cmd) = fallback {
                            self.submit_uninstall_fallback(&name, &cmd, true);
                            fell_back = true;
                        }
                    }
                    if fell_back {
                        self.toast(format!("winget 卸载 {} 失败，已改用备选卸载程序", title), ToastKind::Warn);
                    } else if upload_target.is_some() {
                        let short = title.trim_start_matches("上传 ");
                        if status == JobStatus::Cancelled {
                            self.toast(format!("已取消上传：{}", short), ToastKind::Info);
                        } else {
                            self.toast(format!("上传失败：{}（详见任务日志）", short), ToastKind::Err);
                        }
                    } else {
                        self.toast(format!("未成功：{}（详见任务日志）", title), ToastKind::Err);
                    }
                }
            }
        }
        // 4.5) 任务队列定时落盘：有任务运行时每 2 秒刷新一次进度 / 日志（提交、暂停、完成等状态变化已即时保存）
        if self.jobs.running_count() > 0 && self.last_jobs_save.elapsed() >= Duration::from_millis(2000) {
            self.last_jobs_save = Instant::now();
            self.jobs.persist();
        }
        // 5) 清理过期 toast
        self.toasts.retain(|t| t.born.elapsed() < Duration::from_millis(t.life_ms));

        // 5.5) 网盘拖入上传：仅当停在内嵌「云盘」页的个人网盘视图时接收拖入文件
        let in_drive_page = self.view == View::Yunx && self.yunx_tab == 1 && matches!(self.yunx_state, YunxUi::Drive(_));
        let drive_upload_ok = matches!(&self.yunx_state, YunxUi::Drive(d) if drive::supports_upload(d.platform));
        let mut drop_hover: Option<(usize, bool, bool)> = None;
        if in_drive_page {
            let hovered: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.hovered_files.iter().filter_map(|f| f.path.clone()).collect());
            if !hovered.is_empty() {
                let has_dir = hovered.iter().any(|p| std::fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false));
                drop_hover = Some((hovered.len(), has_dir, drive_upload_ok));
                ctx.request_repaint();
            }
            let dropped: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
            if !dropped.is_empty() {
                self.drive_upload_submit(ctx, dropped);
            }
            // Ctrl+V 粘贴上传：资源管理器里 Ctrl+C 复制的文件 / 文件夹；仅搜索框等文本输入聚焦或有弹窗时不拦截
            let text_focused = ctx.memory(|m| m.has_focus(egui::Id::new("drive_search")))
                || self.drive_edit.is_some()
                || self.drive_creating;
            let modal_open = self.settings_open
                || self.add_open
                || self.update_open
                || self.close_dialog
                || self.drive_share_open
                || !self.drive_move_entries.is_empty()
                || !self.drive_confirm_del.is_empty()
                || self.jobs_del_confirm.is_some()
                || self.jobs_dup.is_some()
                || self.uninstall_confirm.is_some()
                || !self.pan_modal.is_empty()
                || self.pan_web.is_some()
                || self.pan_rename.is_some()
                || !self.pan_kick_confirm.is_empty()
                || !self.pan_pwd_key.is_empty();
            let paste_down = ctx.input(|i| i.focused) && crate::clipboard::paste_shortcut_down();
            let paste_pressed = paste_down && !self.drive_paste_key_held;
            if !paste_down {
                self.drive_paste_key_held = false;
            } else if paste_pressed {
                self.drive_paste_key_held = true;
            }
            if paste_pressed
                && !text_focused
                && !modal_open
                && drive_upload_ok
            {
                let files = crate::clipboard::read_files();
                if files.is_empty() {
                    self.toast("剪贴板里没有可上传的文件", ToastKind::Warn);
                } else {
                    self.drive_upload_submit(ctx, files);
                }
            }
        }

        // 6) 界面
        self.workspace_tabs(ctx);
        self.sidebar(ctx);
        self.topbar(ctx);
        self.jobs_panel(ctx);
        self.job_delete_modal(ctx);
        self.job_dup_modal(ctx);
        self.uninstall_confirm_modal(ctx);
        self.central(ctx);
        if self.add_open {
            self.add_modal(ctx);
        }
        if self.settings_open {
            self.settings_modal(ctx);
        }
        if self.update_open {
            self.update_modal(ctx);
        }
        close_confirm(self, ctx);
        self.toasts_ui(ctx);
        let pal_now = self.pal.clone();
        self.drive_share_modal(ctx, &pal_now);
        self.drive_move_modal(ctx, &pal_now);
        // 拖入文件悬停在网盘页时：全屏提示层（松开鼠标即上传到当前文件夹）
        if let Some((n, has_dir, supported)) = drop_hover {
            let screen = ctx.screen_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drive_drop_overlay")));
            painter.rect_filled(screen, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 120));
            let card = Rect::from_center_size(screen.center(), Vec2::new(500.0, 150.0));
            painter.rect_filled(card, CornerRadius::same(14), pal_now.panel);
            let edge = if supported { pal_now.accent } else { pal_now.warn };
            painter.rect_stroke(card, CornerRadius::same(14), Stroke::new(2.0_f32, edge), egui::StrokeKind::Inside);
            let (title, sub) = if !supported {
                ("当前网盘暂不支持上传".to_string(), "已支持夸克、UC、百度、阿里、123、移动139、迅雷、蓝奏、城通、光鸭与 WebDAV · 请切换到这些平台后再拖入（115、天翼暂不支持直传）".to_string())
            } else if has_dir {
                (
                    format!("松开鼠标，上传 {} 个文件到当前文件夹", n),
                    "文件夹暂不支持拖入上传，其余文件会正常上传 · 可在顶部查看进度并取消".to_string(),
                )
            } else {
                (format!("松开鼠标，上传 {} 个文件到当前文件夹", n), "上传期间可在顶部查看进度 / 速度，并可随时取消".to_string())
            };
            painter.text(
                card.center() - Vec2::new(0.0, 20.0),
                Align2::CENTER_CENTER,
                title,
                FontId::new(18.0, FontFamily::Name("bold".into())),
                pal_now.text,
            );
            painter.text(
                card.center() + Vec2::new(0.0, 22.0),
                Align2::CENTER_CENTER,
                sub,
                FontId::new(12.5, FontFamily::Proportional),
                pal_now.text2,
            );
        }

        let busy = self.scanning
            || self.jobs.running_count() > 0
            || matches!(self.probe_state, ProbeState::Running)
            || matches!(self.update_state, UpdateState::Checking)
            || matches!(self.komi_feed, KomiFeed::Loading)
            || self.komi_more_loading
            || !self.komi_busy.is_empty()
            || !self.komi_tr_busy.is_empty()
            || !self.komi_rel_tr_busy.is_empty()
            || self.komi_star_busy
            || matches!(self.komi_detail, Some((_, KomiDetailState::Loading)))
            || matches!(self.yunx_state, YunxUi::Parsing(_))
            || self.drive_busy
            || self.drive_upload_refresh_at.is_some()
            || self.drive_preview_rx.is_some()
            || self.pan_info_busy
            || self.pan_pwd_busy
            || self.pan_web.is_some();
        ctx.request_repaint_after(Duration::from_millis(if busy { 200 } else { 500 }));
    }
}
