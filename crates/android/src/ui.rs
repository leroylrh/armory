//! 藏器 / Armory 移动端界面（第一版）：
//!
//! 粘贴分享文本 → 后台线程用 `armory-core` 识别 / 解析 → 展示结果 → 视频媒体直接下载。
//! 解析与下载都在后台线程跑，界面只负责展示 `DlProgress` 进度。
//!
//! 该模块不依赖 Android API，宿主机上可用 `cargo run -p armory-android --example preview` 预览。

use armory_core::{download, drive, komi, util, video, yunx};
use eframe::egui::{self, Color32, CornerRadius, FontFamily, Layout, Align, Margin, RichText, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 内嵌中文字体（Noto Sans SC Regular，SIL OFL 1.1）
const FONT_SC: &[u8] = include_bytes!("../assets/NotoSansSC-Regular.otf");

/// 与 Windows 桌面端共用同一套页签 / 平台图标资源
const NAV_ICON_LOCAL_RAW: &[u8] = include_bytes!("../../../assets/icon_256.rgba");
const NAV_ICON_KOMI: &[u8] = include_bytes!("../../../assets/tab_komi.rgba");
const NAV_ICON_YUNX: &[u8] = include_bytes!("../../../assets/tab_yunx.rgba");
const PLAT_ICON_ANDROID: &[u8] = include_bytes!("../../../assets/plat_android.rgba");
const PLAT_ICON_WINDOWS: &[u8] = include_bytes!("../../../assets/plat_windows.rgba");
const PLAT_ICON_MACOS: &[u8] = include_bytes!("../../../assets/plat_macos.rgba");
const PLAT_ICON_LINUX: &[u8] = include_bytes!("../../../assets/plat_linux.rgba");

/// 导航 / 页签图标（与桌面端一致的应用图标 + 侧栏功能图标）
#[derive(Clone, Copy)]
pub(crate) enum NavIcon {
    Local,
    Komi,
    Yunx,
    Settings,
    Download,
    Account,
}

pub(crate) use crate::theme::{
    ACCENT, ACCENT_BG, ACCENT_HOVER, ACCENT_TEXT, BG, BODY, BORDER, BORDER_STRONG, CARD, DANGER, DANGER_BG,
    INPUT_BG, MUTED, OK, OK_BG, SIDEBAR, SKY, SKY_BG, TEXT, TRACK, WARN, WARN_BG,
};

/// 解析结果
#[derive(Clone)]
enum TaskResult {
    Running,
    Done {
        saved: Result<String, String>,
        /// APK 下载后调起系统安装器的结果（只有「下载并安装」的任务才有）
        install: Option<Result<(), String>>,
        /// 完成时冻结的文件大小与平均下载速度（完成后不再变化）
        size: u64,
        avg_speed: f64,
        /// 发布到系统「下载」后的 content:// URI（用于「打开」按钮）
        uri: Option<String>,
    },
    Failed(String),
    Cancelled,
    /// 上次退出时未完成、重启后恢复的任务；点击「继续」按 resume 重新发起
    Paused(String),
}

impl TaskResult {
    fn clone_state(&self) -> SavedState {
        match self {
            TaskResult::Running => SavedState::Running,
            TaskResult::Done { saved, install, size, avg_speed, uri } => SavedState::Done {
                saved: saved.clone(),
                install: install.clone(),
                size: *size,
                avg_speed: *avg_speed,
                uri: uri.clone(),
            },
            TaskResult::Failed(e) => SavedState::Failed(e.clone()),
            TaskResult::Cancelled => SavedState::Cancelled,
            TaskResult::Paused(msg) => SavedState::Paused(msg.clone()),
        }
    }
}

/// 仅反映任务状态变化的状态指纹（运行中的进度变化不触发立即落盘）
fn tasks_status_sig(tasks: &[DownloadTask]) -> String {
    tasks
        .iter()
        .map(|t| match &*t.result.lock().unwrap() {
            TaskResult::Running => "r".to_string(),
            TaskResult::Done { .. } => "d".to_string(),
            TaskResult::Failed(_) => "f".to_string(),
            TaskResult::Cancelled => "c".to_string(),
            TaskResult::Paused(_) => "p".to_string(),
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// 网盘条目持久化结构（核心 `drive::Entry` 不直接带 serde）
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StoredEntry {
    pub id: String,
    pub parent: String,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub token: String,
    pub mtime: i64,
}

impl StoredEntry {
    pub fn from_entry(e: &drive::Entry) -> Self {
        Self {
            id: e.id.clone(),
            parent: e.parent.clone(),
            name: e.name.clone(),
            size: e.size,
            is_dir: e.is_dir,
            token: e.token.clone(),
            mtime: e.mtime,
        }
    }
    pub fn to_entry(&self) -> drive::Entry {
        drive::Entry {
            id: self.id.clone(),
            parent: self.parent.clone(),
            name: self.name.clone(),
            size: self.size,
            is_dir: self.is_dir,
            token: self.token.clone(),
            mtime: self.mtime,
        }
    }
}

/// 可持久化 / 可重新发起的下载任务来源（用于重启后「继续」）
#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum TaskResume {
    Asset {
        name: String,
        url: String,
        meta: Option<(String, String, String)>,
    },
    Update {
        name: String,
        url: String,
    },
    /// 本机软件更新：下载完成后调起系统安装器，不记入 Komi Store 已安装列表
    LocalUpdate {
        name: String,
        url: String,
        #[serde(default)]
        pkg: String,
    },
    Direct {
        url: String,
        name: String,
    },
    Video {
        url: String,
        file_name: String,
        quality: String,
        headers: Vec<(String, String)>,
        is_hls: bool,
        title: String,
        /// B 站 DASH 分离音轨（旧 jobs.json 无此字段，默认空）
        #[serde(default)]
        audio_url: String,
    },
    Drive {
        platform: yunx::Platform,
        entry: StoredEntry,
    },
}

#[derive(Clone, Serialize, Deserialize)]
enum SavedState {
    Running,
    Done {
        saved: Result<String, String>,
        install: Option<Result<(), String>>,
        #[serde(default)]
        size: u64,
        #[serde(default)]
        avg_speed: f64,
        #[serde(default)]
        uri: Option<String>,
    },
    Failed(String),
    Cancelled,
    Paused(String),
}

#[derive(Clone, Serialize, Deserialize)]
struct TaskRecord {
    label: String,
    dest: String,
    done: u64,
    total: u64,
    state: SavedState,
    resume: Option<TaskResume>,
}

#[derive(Default, Serialize, Deserialize)]
struct JobsFile {
    jobs: Vec<TaskRecord>,
}

/// 顶部工作区页签：对应桌面端「本机软件 / Komi Store / YunX 下载」，另在底部追加「设置」
#[derive(Clone, Copy, PartialEq, Eq)]
enum MainTab {
    Local,
    Komi,
    Yunx,
    Settings,
}

/// Komi Store 侧栏子页签（发现 / 排行榜 / 已安装 / 收藏 / 星标 / 仓库）
#[derive(Clone, Copy, PartialEq, Eq)]
enum StoreTab {
    Discover,
    Rank,
    Installed,
    Favorites,
    Starred,
    Repos,
}

impl StoreTab {
    /// 走 GitHub Search 列表流（发现 / 排行榜）
    fn is_feed(self) -> bool {
        matches!(self, StoreTab::Discover | StoreTab::Rank)
    }
    /// 走 GitHub 账号列表（我的 · 星标 / 仓库）
    fn is_gh(self) -> bool {
        matches!(self, StoreTab::Starred | StoreTab::Repos)
    }
}

enum KomiMsg {
    List {
        gen: u64,
        more: bool,
        res: Result<(Vec<komi::Repo>, bool), String>,
    },
    Detail {
        gen: u64,
        res: Result<(komi::Release, Option<String>), String>,
    },
    Star {
        gen: u64,
        res: Result<bool, String>,
    },
    /// 「更新 / 重装」重新拉取最新 Release 并挑选 Android 安装包
    Reinstall {
        full: String,
        name: String,
        res: Result<(String, String, String), String>,
    },
    /// 翻译完成：kind 0=简介 key=full_name；1=README key=full_name；2=RELEASE key=`full_name@tag`
    Translated {
        kind: u8,
        key: String,
        source: String,
        res: Result<String, String>,
    },
}

fn tr_prefix(kind: u8) -> &'static str {
    match kind {
        0 => "desc",
        1 => "readme",
        _ => "release",
    }
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

struct KomiDetail {
    repo: komi::Repo,
    loading: bool,
    release: Option<komi::Release>,
    readme: Option<String>,
    error: String,
    /// 当前选中的资产平台页签（默认 = 当前平台 Android）
    plat: String,
    starred: bool,
    star_busy: bool,
    star_note: String,
    /// 简介 / Release / README 当前是否正在显示原文（默认有译文时显示译文）
    desc_show_orig: bool,
    release_show_orig: bool,
    readme_show_orig: bool,
}

/// Komi Store（Android 版）状态：页面结构、文案与桌面端一致，仅改为竖屏自适应
struct StoreState {
    tab: StoreTab,
    query: String,
    platform: komi::FeedPlatform,
    category: komi::FeedCategory,
    chart: komi::RankChart,
    token: String,
    token_input: String,
    komi_file: komi::KomiFile,
    started: bool,
    loading: bool,
    more_loading: bool,
    repos: Vec<komi::Repo>,
    has_more: bool,
    page: usize,
    error: String,
    gen: u64,
    tx: Sender<KomiMsg>,
    rx: Receiver<KomiMsg>,
    detail: Option<KomiDetail>,
    detail_gen: u64,
    /// 切换标签/筛选后把列表滚回顶部
    scroll_top: bool,
    /// 轻提示（已复制链接等），数秒后自动消失
    notice: String,
    notice_last: String,
    notice_since: f64,
    /// 展开 GitHub 令牌输入框
    show_token: bool,
    /// 令牌输入框是否明文显示
    token_visible: bool,
    /// 窄屏筛选面板：None = 收起；Some(0) = 平台；Some(1) = 分类
    filter_open: Option<u8>,
    /// 正在翻译的条目：`desc:<full>` / `readme:<full>` / `release:<full@tag>`
    translating: HashSet<String>,
    /// 本次运行中翻译失败的条目（自动翻译不再重复重试，手动点击会清除）
    tr_failed: HashSet<String>,
    /// Komi 卡片 / 详情头像：owner -> 纹理；本地缓存 appdata/icons/<owner>.png
    komi_icons: HashMap<String, egui::TextureHandle>,
    komi_icons_pending: HashSet<String>,
    komi_icons_failed: HashSet<String>,
    komi_icon_tx: Sender<(String, Result<Vec<u8>, String>)>,
    komi_icon_rx: Receiver<(String, Result<Vec<u8>, String>)>,
}

const GITHUB_TOKEN_FILE: &str = "github_token.txt";

impl StoreState {
    fn new() -> Self {
        let (tx, rx) = channel();
        let legacy = std::fs::read_to_string(util::appdata_dir().join(GITHUB_TOKEN_FILE))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let token = {
            let saved = crate::settings::active().github_token.trim().to_string();
            if saved.is_empty() { legacy } else { saved }
        };
        let (komi_icon_tx, komi_icon_rx) = channel();
        Self {
            tab: StoreTab::Discover,
            query: String::new(),
            platform: komi::FeedPlatform::current(),
            category: komi::FeedCategory::All,
            chart: komi::RankChart::Trending,
            token,
            token_input: String::new(),
            komi_file: komi::load(),
            started: false,
            loading: false,
            more_loading: false,
            repos: Vec::new(),
            has_more: false,
            page: 1,
            error: String::new(),
            gen: 1,
            tx,
            rx,
            detail: None,
            detail_gen: 1,
            scroll_top: false,
            notice: String::new(),
            notice_last: String::new(),
            notice_since: 0.0,
            show_token: false,
            token_visible: false,
            filter_open: None,
            translating: HashSet::new(),
            tr_failed: HashSet::new(),
            komi_icons: HashMap::new(),
            komi_icons_pending: HashSet::new(),
            komi_icons_failed: HashSet::new(),
            komi_icon_tx,
            komi_icon_rx,
        }
    }

    /// 拉取已经返回的 owner 头像并转成纹理（PNG 解码失败则保留文字徽标）
    fn poll_komi_icons(&mut self, ctx: &egui::Context) {
        while let Ok((owner, res)) = self.komi_icon_rx.try_recv() {
            self.komi_icons_pending.remove(&owner);
            match res {
                Ok(bytes) => match png_texture(ctx, &format!("komi-icon-{}", owner), &bytes, 64) {
                    Some(tex) => {
                        self.komi_icons.insert(owner, tex);
                    }
                    None => {
                        self.komi_icons_failed.insert(owner);
                    }
                },
                Err(_) => {
                    self.komi_icons_failed.insert(owner);
                }
            }
        }
    }

    /// 确保仓库 owner 的 GitHub 头像已请求：内存 → 本地缓存 → 后台下载（与桌面端一致）
    fn ensure_komi_icon(&mut self, ctx: &egui::Context, full_name: &str) {
        let owner = full_name
            .split('/')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if owner.is_empty()
            || self.komi_icons.contains_key(&owner)
            || self.komi_icons_pending.contains(&owner)
            || self.komi_icons_failed.contains(&owner)
        {
            return;
        }
        let dir = util::appdata_dir().join("icons");
        let path = dir.join(format!("{}.png", owner));
        if let Ok(bytes) = std::fs::read(&path) {
            if let Some(tex) = png_texture(ctx, &format!("komi-icon-{}", owner), &bytes, 64) {
                self.komi_icons.insert(owner, tex);
                return;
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

/// PNG 字节 → size×size 纹理（Komi 卡片应用图标，对齐桌面端）
fn png_texture(ctx: &egui::Context, name: &str, bytes: &[u8], size: u32) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?;
    let rgba = img
        .resize_exact(size, size, image::imageops::FilterType::CatmullRom)
        .to_rgba8();
    let ci = egui::ColorImage::from_rgba_unmultiplied(
        [size as usize, size as usize],
        rgba.as_raw(),
    );
    Some(ctx.load_texture(name.to_string(), ci, egui::TextureOptions::LINEAR))
}

/// 从 GitHub 拉取 owner 头像字节（与桌面端一致）
fn fetch_owner_avatar(owner: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(15))
        .user_agent(&format!("SoftwareHub/{} (Android)", crate::VERSION))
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

/// 商店页一次渲染收集到的用户操作
enum StoreAction {
    SetTab(StoreTab),
    SetPlatform(komi::FeedPlatform),
    SetCategory(komi::FeedCategory),
    SetChart(komi::RankChart),
    /// 回车搜索（与桌面端一致：切到「发现」并拉取）
    Search,
    Reload,
    LoadMore,
    Open(komi::Repo),
    Back,
    SaveToken,
    Download { name: String, url: String, meta: Option<(String, String, String)> },
    OpenUrl(String),
    CopyUrl { name: String, url: String },
    /// 复制已安装 APK 的保存路径（「目录」按钮）
    CopyPath(String),
    StarToggle,
    Reinstall { full: String, name: String },
    /// 翻译或切换原文/译文由页面直接改状态，这里只负责发起翻译请求
    Translate { kind: u8, key: String, text: String },
}

struct DownloadTask {
    id: u64,
    label: String,
    dest: PathBuf,
    prog: Arc<download::DlProgress>,
    cancel: Arc<AtomicBool>,
    /// 用户点击「暂停」时为 true：下载线程收尾后把任务落到「已暂停」而不是「已取消」
    pause: Arc<AtomicBool>,
    result: Arc<Mutex<TaskResult>>,
    resume: Option<TaskResume>,
}

impl DownloadTask {
    fn is_running(&self) -> bool {
        matches!(*self.result.lock().unwrap(), TaskResult::Running)
    }
}

/// 任务队列面板操作用户点击收集（每帧统一在面板外执行，避免 UI 里直接改任务状态）
#[derive(Default)]
struct JobsActions {
    pause: Option<u64>,
    cancel: Option<u64>,
    remove: Option<u64>,
    resume: Option<u64>,
    open: Option<u64>,
    open_dir_task: Option<u64>,
    open_downloads_dir: bool,
    pause_all: bool,
    resume_all: bool,
    clear_done: bool,
}

pub struct ArmoryApp {
    /// YunX 工作区（解析下载 / 收藏 / 账号 / 网盘 / 分享浏览）
    yunx: crate::yunx::YunxUi,
    tasks: Vec<DownloadTask>,
    next_id: u64,
    /// 由系统分享 Intent 带入的文本，首帧自动触发解析
    pending_auto_parse: bool,
    /// 上次轮询系统分享 Intent 的时间（应用驻留后台时再次分享）
    last_share_poll: Option<std::time::Instant>,
    /// 当前主标签页
    tab: MainTab,
    /// 从设置页保存 / 取消 / 切走后返回的页签
    settings_return: MainTab,
    /// 本机软件页状态
    local: crate::LocalUi,
    /// 记录窗口焦点状态：从其它应用返回时重新扫描已安装应用
    last_focused: bool,
    /// Komi 商店状态
    store: StoreState,
    /// 任务日志底部面板是否展开
    jobs_open: bool,
    /// 设置页（对齐桌面端设置弹窗：六个页签、主题切换、保存 / 应用 / 取消）
    settings: crate::settings::SettingsUi,
    /// 后台同步 / 测试连接结果通道：(是否测试连接, 结果)
    sync_rx: Option<Receiver<(bool, Result<String, String>)>>,
    /// 检查新版后台结果通道：(是否自动检查, 结果)
    update_rx: Option<Receiver<(bool, Result<crate::selfupdate::ReleaseInfo, String>)>>,
    /// 自动检测更新：下次允许检查的时间（启动约 2 秒后一次，之后每 6 小时）
    next_auto_update: Option<std::time::Instant>,
    /// 自动同步：下次允许同步的时间（启动约 5 秒后一次，之后每 10 分钟）
    next_auto_sync: Option<std::time::Instant>,
    /// 等待「安装未知应用」授权后继续的自身更新 APK
    pending_update: Option<(String, String)>,
    /// 根页面首次按返回键的时间（2 秒内再次返回退出应用）
    last_root_back: Option<std::time::Instant>,
    /// 系统安全区像素 (left, top, right, bottom)：状态栏 / 导航栏 / 刘海 / 输入法
    insets_px: [f32; 4],
    ime_px: f32,
    last_insets_poll: Option<std::time::Instant>,
    /// 已应用的系统字体缩放（随系统设置变化）
    last_font_scale: f32,
    /// 本次进程是否已经弹过通知权限申请
    asked_notification: bool,
    /// 等待「安装未知应用」授权后自动继续的 Komi 下载：(文件名, 下载地址, 安装记录)
    pending_install: Option<(String, String, (String, String, String))>,
    last_notif_poll: Option<std::time::Instant>,
    notif_active: bool,
    notif_was_running: bool,
    /// 触摸滑动惯性（Android 帧率低时 egui 自带 kinetic 采样不到速度，这里自追踪速度并注入惯性滚动）
    fling: TouchFling,
    /// 任务记录上次写入磁盘时的状态指纹
    jobs_sig: String,
    jobs_dirty: bool,
    last_jobs_persist: Option<Instant>,
    /// 前台剪贴板检测节流（每 1 秒读取一次）
    last_clip_poll: Option<Instant>,
}

#[derive(Default)]
struct TouchFling {
    down: bool,
    /// 最近约 160ms 的触点采样，低帧率下仍能估算抬手速度
    samples: Vec<(f64, egui::Pos2)>,
    fling: Vec2,
}

/// 把本帧的自追踪惯性位移交给紧随其后的目标主滚动区消费。
/// 必须在目标 ScrollArea 之前、且中间不能插入其它垂直 ScrollArea 的位置调用，
/// 避免侧栏 / 嵌套滚动区先吞掉 pass_state.scroll_delta。
pub(crate) fn take_fling_delta(ui: &mut egui::Ui) {
    if let Some(d) = ui
        .ctx()
        .data_mut(|data| data.remove_temp::<Vec2>(egui::Id::new("armory_fling_delta")))
    {
        ui.scroll_with_delta_animation(d, egui::style::ScrollAnimation::none());
    }
}

fn jobs_store_path() -> PathBuf {
    util::appdata_dir().join("jobs.json")
}

/// 启动时恢复上次会话的任务记录：已完成 / 失败 / 取消 / 已暂停原样保留；
/// 上次退出时仍在进行中的任务恢复为「已暂停」（保留可继续的来源，点击「继续」重新发起）
fn load_restored_tasks() -> (Vec<DownloadTask>, u64) {
    let Ok(text) = std::fs::read_to_string(jobs_store_path()) else {
        return (Vec::new(), 1);
    };
    let Ok(file) = serde_json::from_str::<JobsFile>(&text) else {
        return (Vec::new(), 1);
    };
    let mut tasks = Vec::new();
    let mut next_id = 1u64;
    for rec in file.jobs {
        let id = next_id;
        next_id += 1;
        let prog = download::DlProgress::new();
        prog.done.store(rec.done, Ordering::Relaxed);
        prog.total.store(rec.total, Ordering::Relaxed);
        let (result, resume) = match rec.state {
            SavedState::Running => {
                if rec.resume.is_some() {
                    (TaskResult::Paused("上次退出时未完成，点击「继续」恢复".into()), rec.resume)
                } else {
                    (TaskResult::Failed("上次退出时任务中断".into()), None)
                }
            }
            SavedState::Done { saved, install, size, avg_speed, uri } => {
                let size = if size > 0 { size } else { rec.done.min(rec.total.max(rec.done)) };
                (TaskResult::Done { saved, install, size, avg_speed, uri }, None)
            }
            SavedState::Failed(e) => (TaskResult::Failed(e), rec.resume),
            SavedState::Cancelled => (TaskResult::Cancelled, rec.resume),
            SavedState::Paused(msg) => (TaskResult::Paused(msg), rec.resume),
        };
        tasks.push(DownloadTask {
            id,
            label: rec.label,
            dest: PathBuf::from(rec.dest),
            prog,
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            result: Arc::new(Mutex::new(result)),
            resume,
        });
    }
    (tasks, next_id)
}

impl ArmoryApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;
        load_fonts(ctx);
        let settings = crate::settings::load();
        crate::settings::apply_theme(ctx, &settings);
        let initial = crate::take_shared_text();
        let pending_auto_parse = initial.is_some();
        // 跟随系统字体缩放（Android sp 层级，限制在 1.0–1.3 以保证窄屏仍可用）
        let font_scale = crate::system_font_scale().clamp(1.0, 1.3);
        ctx.set_zoom_factor(font_scale);
        let (tasks, next_id) = load_restored_tasks();
        Self {
            yunx: crate::yunx::YunxUi::new(initial),
            tasks,
            next_id,
            pending_auto_parse,
            last_share_poll: None,
            tab: MainTab::Yunx,
            settings_return: MainTab::Yunx,
            local: crate::LocalUi::new(),
            last_focused: true,
            store: StoreState::new(),
            jobs_open: false,
            settings: crate::settings::SettingsUi::new(settings),
            sync_rx: None,
            update_rx: None,
            next_auto_update: None,
            next_auto_sync: None,
            pending_update: None,
            last_root_back: None,
            insets_px: [0.0; 4],
            ime_px: 0.0,
            last_insets_poll: None,
            last_font_scale: font_scale,
            asked_notification: false,
            pending_install: None,
            last_notif_poll: None,
            notif_active: false,
            notif_was_running: false,
            fling: TouchFling::default(),
            jobs_sig: String::new(),
            jobs_dirty: false,
            last_jobs_persist: None,
            last_clip_poll: None,
        }
    }

    /// 把当前任务队列写入 jobs.json（原子替换避免写一半损坏）
    fn persist_tasks(&self) {
        let mut records = Vec::with_capacity(self.tasks.len());
        for t in &self.tasks {
            let st = t.result.lock().unwrap().clone_state();
            let (done, total) = (t.prog.done.load(Ordering::Relaxed), t.prog.total.load(Ordering::Relaxed));
            records.push(TaskRecord {
                label: t.label.clone(),
                dest: t.dest.to_string_lossy().to_string(),
                done,
                total,
                state: st,
                resume: t.resume.clone(),
            });
        }
        let dir = util::appdata_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("jobs.json");
        let tmp = dir.join("jobs.json.tmp");
        if let Ok(text) = serde_json::to_string(&JobsFile { jobs: records }) {
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    /// 只在任务状态变化或运行中每 2 秒落盘，避免每帧写文件
    fn persist_tasks_if_needed(&mut self) {
        let sig = tasks_status_sig(&self.tasks);
        let running = self.tasks.iter().any(|t| t.is_running());
        let due = self
            .last_jobs_persist
            .map(|t| t.elapsed() >= Duration::from_secs(2))
            .unwrap_or(true);
        let empty_and_clean = self.tasks.is_empty() && sig == self.jobs_sig;
        if sig != self.jobs_sig || self.jobs_dirty || (running && due) {
            if !self.tasks.is_empty() {
                self.persist_tasks();
            }
            if self.tasks.is_empty() && !empty_and_clean {
                let _ = std::fs::remove_file(jobs_store_path());
            }
            self.jobs_sig = sig;
            self.jobs_dirty = false;
            self.last_jobs_persist = Some(Instant::now());
        }
    }

    /// 按持久化的来源重新发起暂停任务
    fn resume_task(&mut self, ctx: &egui::Context, resume: TaskResume) {
        match resume {
            TaskResume::Asset { name, url, meta } => self.start_asset_download(ctx, name, url, meta),
            TaskResume::Update { name, url } => self.start_update_install(ctx, name, url),
            TaskResume::LocalUpdate { name, url, pkg } => {
                // 原生界面走 tasks_api::add_local_update；旧 egui 界面已停用，这里仅保持恢复路径完整
                let meta = Some(("__local_update__".to_string(), pkg, String::new()));
                self.start_asset_download(ctx, name, url, meta);
            }
            TaskResume::Direct { url, name } => {
                let job = self.yunx.direct_download(&url, &name);
                self.submit_yunx_job(ctx, job);
            }
            TaskResume::Video {
                url,
                file_name,
                quality,
                headers,
                is_hls,
                title,
                audio_url,
            } => {
                let media = video::VideoMedia {
                    url,
                    kind: video::MediaKind::Video,
                    file_name,
                    size: 0,
                    quality,
                    headers,
                    is_hls,
                    audio_url,
                };
                let job = self.yunx.video_download(media, &title);
                self.submit_yunx_job(ctx, job);
            }
            TaskResume::Drive { platform, entry } => {
                let e = entry.to_entry();
                let jobs = self.yunx.drive_entry_downloads(platform, &[e]);
                if let Some(job) = jobs.into_iter().next() {
                    self.submit_yunx_job(ctx, job);
                }
            }
        }
    }

    fn submit_yunx_job(&mut self, ctx: &egui::Context, job: crate::yunx::YunxDownload) {
        let crate::yunx::YunxDownload { label, dest, run, resume } = job;
        self.spawn_download(ctx, label, dest, None, resume, run);
    }

    /// 追踪手指速度：抬起后若 egui 自身未采样到速度（帧率低/事件合并），注入平滑惯性滚动。
    fn pump_fling(&mut self, ctx: &egui::Context) {
        let (down, pos, time, dt) = ctx.input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.latest_pos(),
                i.time,
                i.stable_dt.clamp(0.001, 0.05),
            )
        });
        let t = &mut self.fling;
        if down {
            // 手指按下时停止残留惯性
            t.fling = Vec2::ZERO;
            if !t.down {
                t.down = true;
                t.samples.clear();
            }
            if let Some(p) = pos {
                // 第一帧把指针位移之前的位置也记入，低帧率下滑动只跨 1~2 帧也能估算速度
                if t.samples.is_empty() {
                    let delta = ctx.input(|i| i.pointer.delta());
                    if delta != Vec2::ZERO {
                        t.samples.push((time - dt as f64, p - delta));
                    }
                }
                t.samples.push((time, p));
                let cutoff = time - 0.12;
                let mut drop_n = 0;
                for &(ts, _) in t.samples.iter() {
                    if ts < cutoff {
                        drop_n += 1;
                    } else {
                        break;
                    }
                }
                if drop_n > 0 {
                    t.samples.drain(0..drop_n);
                }
            }
        } else if t.down {
            t.down = false;
            // 最近 120ms 的平均速度比单帧差分更稳，抬手前停住则不再产生惯性
            let cutoff = time - 0.12;
            let recent: Vec<(f64, egui::Pos2)> =
                t.samples.drain(..).filter(|&(ts, _)| ts >= cutoff).collect();
            let mut v = Vec2::ZERO;
            if let (Some(&(t0, p0)), Some(&(t1, p1))) = (recent.first(), recent.last()) {
                let secs = (t1 - t0) as f32;
                if secs > 0.008 && (time - t1) <= 0.09 {
                    let d = p1 - p0;
                    // 按真实速度放开上限；高速滑动时不要被早期 12k 截断
                    v = Vec2::new(
                        (d.x / secs).clamp(-16000.0, 16000.0),
                        (d.y / secs).clamp(-16000.0, 16000.0),
                    );
                }
            }
            let ev = ctx.input(|i| i.pointer.velocity());
            // 若 egui 已经拿到速度，说明内置 kinetic 会生效，避免叠加；否则使用自追踪速度
            let v = if ev.length() > 100.0 { Vec2::ZERO } else { v };
            let (ax, ay) = (v.x.abs(), v.y.abs());
            // 稍低的触发阈值，让中等力度上滑也能获得明显惯性
            if ay > ax * 1.1 && ay > 120.0 {
                t.fling = Vec2::new(0.0, v.y.clamp(-16000.0, 16000.0));
            } else if ax > ay * 1.1 && ax > 120.0 {
                t.fling = Vec2::new(v.x.clamp(-16000.0, 16000.0), 0.0);
            } else {
                t.fling = Vec2::ZERO;
            }
        }
        if t.fling.length() > 16.0 {
            // 指数衰减：加大初速度并略放缓衰减，滑行更远、收尾更跟手
            let decay = (-2.15 * dt).exp();
            t.fling *= decay;
            if t.fling.length() < 16.0 {
                t.fling = Vec2::ZERO;
            } else {
                let d = t.fling * dt;
                // 交给目标主滚动区在渲染前消费（不依赖指针仍悬停在列表上）
                ctx.data_mut(|data| {
                    data.insert_temp(egui::Id::new("armory_fling_delta"), d);
                });
                ctx.request_repaint();
            }
        }
    }

    fn start_sync_task(&mut self, ctx: &egui::Context, test_only: bool) {
        if self.sync_rx.is_some() {
            return;
        }
        let cfg = armory_core::sync::SyncConfig::from_settings(&self.settings.settings);
        if cfg.kind.eq_ignore_ascii_case("folder") && !crate::has_all_files_permission() {
            self.settings.sync_last = format!(
                "无法{}：请先在「设置 → 下载与网络 → 系统权限」开启「所有文件访问权限」",
                if test_only { "测试连接" } else { "同步" }
            );
            return;
        }
        if let Err(e) = cfg.validate() {
            self.settings.sync_last = format!("无法{}：{}", if test_only { "测试连接" } else { "同步" }, e);
            return;
        }
        self.settings.sync_busy = true;
        self.settings.sync_last = if test_only { "正在测试连接…".into() } else { "正在同步…".into() };
        let (tx, rx) = channel();
        self.sync_rx = Some(rx);
        let ui_ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = if test_only {
                armory_core::sync::test_target(&cfg)
            } else {
                armory_core::sync::sync_now(&cfg).map(|r| r.summary())
            };
            let _ = tx.send((test_only, res));
            ui_ctx.request_repaint();
        });
    }

    /// 后台检查新版：手动（设置页）或自动（启动 2 秒后 / 每 6 小时）
    fn start_update_check(&mut self, ctx: &egui::Context, auto: bool) {
        if self.update_rx.is_some() {
            return;
        }
        self.settings.update_checking = true;
        if !auto {
            self.settings.update_result = None;
        }
        let (tx, rx) = channel();
        self.update_rx = Some(rx);
        let token = crate::settings::active().gitee_token.trim().to_string();
        let ui_ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = crate::selfupdate::check_latest(&token);
            let _ = tx.send((auto, res));
            ui_ctx.request_repaint();
        });
    }

    fn poll_update_task(&mut self, ctx: &egui::Context) {
        let got = match &self.update_rx {
            None => return,
            Some(rx) => rx.try_recv(),
        };
        match got {
            Ok((auto, res)) => {
                self.update_rx = None;
                if auto {
                    if let Ok(info) = &res {
                        if crate::selfupdate::is_newer(&info.version, crate::VERSION) {
                            crate::notify_download(
                                "藏器发现新版本",
                                &format!("v{} 已发布，可在「设置 → 更新与项目」下载安装", info.version),
                                None,
                                false,
                            );
                        }
                    }
                    if res.is_err() {
                        self.settings.update_checking = false;
                        return;
                    }
                }
                self.settings.set_update_result(res);
                ctx.request_repaint();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.update_rx = None;
                self.settings.update_checking = false;
            }
        }
    }

    /// 下载并安装新版 APK：未授权「安装未知应用」时先跳系统授权页，返回后自动续传
    fn start_update_install(&mut self, ctx: &egui::Context, name: String, url: String) {
        if !crate::has_install_permission() {
            crate::request_install_permission();
            self.pending_update = Some((name, url));
            self.settings.notice = "请允许「藏器」安装应用，授权返回后自动开始下载".into();
            ctx.request_repaint();
            return;
        }
        let dir = util::download_root().join("Update");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.settings.notice = format!("无法创建下载目录：{}", e);
            return;
        }
        let dest = dir.join(safe_file_name(&name));
        let label = format!("藏器更新 · {}", name);
        let dest_t = dest.clone();
        self.settings.notice = "已开始下载新版安装包，可在任务日志查看进度".into();
        // record 使用哨兵 full_name：下载完成后调起系统安装器，但不写入 Komi「已安装」
        let meta = Some(("__app_update__".to_string(), "藏器".to_string(), String::new()));
        let resume = Some(TaskResume::Update {
            name: name.clone(),
            url: url.clone(),
        });
        self.spawn_download(ctx, label, dest, meta, resume, move |prog, cancel| {
            let (opts, threads, mirrors) = crate::settings::download_profile();
            let agent = download::new_agent();
            let cands = download::candidates_for(&url, &mirrors);
            yunx::download_resume_opts(&agent, &cands, &dest_t, threads, prog, cancel, &[], &opts)
        });
    }

    fn poll_sync_task(&mut self, ctx: &egui::Context) {
        let msg = match &self.sync_rx {
            None => return,
            Some(rx) => rx.try_recv(),
        };
        match msg {
            Ok((test_only, res)) => {
                self.sync_rx = None;
                self.settings.sync_busy = false;
                self.settings.sync_last = match res {
                    Ok(msg) => {
                        if test_only {
                            format!("连接正常：{}", msg)
                        } else {
                            self.local.rescan(ctx);
                            self.store.komi_file = komi::load();
                            self.yunx.reload_after_sync();
                            self.reload_secrets_after_sync(ctx);
                            msg
                        }
                    }
                    Err(e) => format!("{}失败：{}", if test_only { "测试连接" } else { "同步" }, e),
                };
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.sync_rx = None;
                self.settings.sync_busy = false;
            }
        }
    }

    /// 同步 / 导入后从磁盘重新载入 GitHub / Gitee 密钥，并刷新商店使用的 GitHub 令牌
    fn reload_secrets_after_sync(&mut self, ctx: &egui::Context) {
        let disk = crate::settings::load();
        self.settings
            .apply_external_secrets(disk.github_token.clone(), disk.gitee_token.clone());
        let t = disk.github_token.trim().to_string();
        let dir = util::appdata_dir();
        let _ = std::fs::create_dir_all(&dir);
        let legacy = dir.join(GITHUB_TOKEN_FILE);
        if t.is_empty() {
            let _ = std::fs::remove_file(legacy);
        } else {
            let _ = std::fs::write(legacy, &t);
        }
        if self.store.token != t {
            self.store.token = t;
            self.store.token_input.clear();
            self.store_reload(ctx);
        }
    }

    /// 供外部（如 Android 分享 Intent）直接填入待解析文本
    pub fn set_input(&mut self, text: impl Into<String>) {
        self.yunx.set_input(text);
    }

    /// 跟随系统字体缩放（系统设置修改字号后返回应用即时生效）
    fn refresh_font_scale(&mut self, ctx: &egui::Context) {
        let fs = crate::system_font_scale().clamp(1.0, 1.3);
        if (fs - self.last_font_scale).abs() > 0.01 {
            self.last_font_scale = fs;
            ctx.set_zoom_factor(fs);
        }
    }

    /// 刷新下载通知：进行中显示进度条，任务清空时清理通知；完成 / 失败由下载线程通知（后台也能收到）
    fn poll_notifications(&mut self) {
        if self.tasks.is_empty() {
            if self.notif_active || self.notif_was_running {
                crate::cancel_download_notification();
                self.notif_active = false;
                self.notif_was_running = false;
            }
            return;
        }
        let running: Vec<&DownloadTask> = self.tasks.iter().filter(|t| t.is_running()).collect();
        if running.is_empty() {
            if self.notif_was_running {
                // 任务从运行变为结束：仅当全部是用户取消（没有完成/失败通知）时清掉进度通知
                let has_final = self.tasks.iter().any(|t| match &*t.result.lock().unwrap() {
                    TaskResult::Done { .. } => true,
                    TaskResult::Failed(e) => !(e.contains("取消")),
                    TaskResult::Cancelled => false,
                    TaskResult::Paused(_) => true,
                    TaskResult::Running => false,
                });
                if !has_final {
                    crate::cancel_download_notification();
                    self.notif_active = false;
                }
            }
            self.notif_was_running = false;
            return;
        }
        let mut sum = 0.0f32;
        let mut cnt = 0.0f32;
        for t in &running {
            let total = t.prog.total.load(Ordering::Relaxed);
            let done = t.prog.done.load(Ordering::Relaxed);
            if total > 0 {
                sum += (done as f64 / total as f64) as f32;
                cnt += 1.0;
            }
        }
        let pct = if cnt > 0.0 { ((sum / cnt) * 100.0).round().clamp(0.0, 100.0) as i32 } else { 0 };
        let (title, text) = if running.len() == 1 {
            let t = running[0];
            let total = t.prog.total.load(Ordering::Relaxed);
            let done = t.prog.done.load(Ordering::Relaxed);
            let name = shorten_chars(&t.label, 20);
            let detail = if total > 0 {
                format!("{} / {} · {}%", util::fmt_bytes(done), util::fmt_bytes(total), pct)
            } else {
                "准备下载…".to_string()
            };
            (format!("正在下载：{}", name), detail)
        } else {
            (format!("正在下载 {} 个任务", running.len()), format!("总进度 {}%", pct))
        };
        crate::notify_download(&title, &text, Some(pct), true);
        self.notif_active = true;
        self.notif_was_running = true;
    }

    /// 统一的后台下载任务：持 WakeLock → 下载 → 发布到系统「下载」目录（成功后删除应用目录副本）→ 释放 WakeLock；
    /// `record = Some((full_name, 仓库名, 版本))` 表示 APK 安装任务：下载完成后调起系统安装器，并写入「已安装」记录
    fn spawn_download<F>(
        &mut self,
        ctx: &egui::Context,
        label: String,
        dest: PathBuf,
        record: Option<(String, String, String)>,
        resume: Option<TaskResume>,
        run: F,
    ) where
        F: FnOnce(&Arc<download::DlProgress>, &Arc<AtomicBool>) -> Result<(), String> + Send + 'static,
    {
        if self.tasks.iter().any(|t| t.dest == dest && t.is_running()) {
            return;
        }
        // 首次下载时按需申请 Android 13+ 通知权限（拒绝也不影响下载，只是不发通知）
        if !self.asked_notification {
            self.asked_notification = true;
            if crate::notification_permission_applicable() && !crate::has_notification_permission() {
                crate::request_notification_permission();
            }
        }
        // 新下载开始后自动展开任务日志，方便看到进度
        self.jobs_open = true;
        let prog = download::DlProgress::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let pause = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(TaskResult::Running));
        let id = self.next_id;
        self.next_id += 1;
        self.tasks.push(DownloadTask {
            id,
            label,
            dest: dest.clone(),
            prog: prog.clone(),
            cancel: cancel.clone(),
            pause: pause.clone(),
            result: result.clone(),
            resume,
        });
        self.jobs_dirty = true;
        ctx.request_repaint();
        let keep_awake = crate::settings::active().keep_awake;
        std::thread::spawn(move || {
            if keep_awake {
                crate::wakelock_acquire();
            }
            let res = run(&prog, &cancel);
            let was_paused = pause.load(Ordering::Relaxed);
            let was_cancelled = cancel.load(Ordering::Relaxed) && !was_paused;
            let outcome = if was_paused {
                // 暂停保留当前来源与断点文件，点「继续」从断点续传
                TaskResult::Paused("已暂停".into())
            } else if was_cancelled {
                TaskResult::Cancelled
            } else {
                match res {
                    Ok(()) => {
                        let name = dest
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| "download.bin".into());
                        let size = prog.done.load(Ordering::Relaxed).max(0);
                        let elapsed = prog.elapsed().as_secs_f64().max(0.05);
                        let avg_speed = size as f64 / elapsed;
                        let published = crate::publish_to_downloads_uri(&dest, &name);
                        let uri = published.as_ref().ok().map(|(_, u)| u.clone());
                        let install = match (&record, &uri) {
                            (Some(_), Some(u)) => Some(crate::install_apk(u, &name)),
                            (Some(_), None) => None,
                            (None, _) => None,
                        };
                        if uri.is_some() {
                            let _ = std::fs::remove_file(&dest);
                            let _ = std::fs::remove_file(format!("{}.shxmeta", dest.display()));
                        }
                        // 调起系统安装器成功后记入「已安装」列表（与桌面端安装记录一致）；自身更新用哨兵不写 Komi
                        if let (Some((full, repo_name, version)), Some(Ok(()))) = (&record, &install) {
                            // "__" 开头的是内部哨兵（自更新 / 本机软件更新），不写入 Komi「已安装」
                            if !full.starts_with("__") {
                                let mut f = komi::load();
                                f.installed.retain(|i| !i.full_name.eq_ignore_ascii_case(full));
                                f.installed.insert(
                                    0,
                                    komi::InstalledItem {
                                        full_name: full.clone(),
                                        name: repo_name.clone(),
                                        version: version.clone(),
                                        asset: name.clone(),
                                        path: format!("/sdcard/Download/Armory/{}", name),
                                        time: fmt_local_time(komi::unix_now()),
                                    },
                                );
                                komi::save(&f);
                            }
                        }
                        TaskResult::Done {
                            saved: published.map(|(label, _)| label),
                            install,
                            size,
                            avg_speed,
                            uri,
                        }
                    }
                    Err(e) => TaskResult::Failed(e),
                }
            };
            if keep_awake {
                crate::wakelock_release();
            }
            // 完成 / 失败通知：由下载线程直接发出，应用退到后台也能收到
            match &outcome {
                TaskResult::Done { saved, install, .. } => {
                    let text = match saved {
                        Ok(label) => match install {
                            Some(Err(e)) => format!("{} · 安装未完成：{}", label, shorten_chars(e, 40)),
                            _ => format!("已保存到「下载」：{}", shorten_chars(label, 56)),
                        },
                        Err(e) => format!("下载完成但保存失败：{}", shorten_chars(e, 42)),
                    };
                    crate::notify_download("下载完成", &text, None, false);
                }
                TaskResult::Failed(e) if !e.contains("取消") => {
                    crate::notify_download("下载失败", &shorten_chars(e, 64), None, false);
                }
                _ => {}
            }
            *result.lock().unwrap() = outcome;
        });
    }

/// Komi 商店资产下载：GitHub 资产走默认镜像加速（镜像失败自动回退直连）；
    /// `meta = Some((full_name, 仓库名, 版本))` 时下载完调起系统安装器并记入「已安装」
    fn start_asset_download(
        &mut self,
        ctx: &egui::Context,
        name: String,
        url: String,
        meta: Option<(String, String, String)>,
    ) {
        // 下载并安装 APK 前先确认「安装未知应用」权限；未授权则跳转系统授权页，返回后自动继续下载
        if meta.is_some() && !crate::has_install_permission() {
            crate::request_install_permission();
            self.pending_install = Some((name, url, meta.unwrap()));
            self.store.notice = "请允许「藏器」安装应用，授权返回后自动开始下载".into();
            ctx.request_repaint();
            return;
        }
        let dir = util::download_root().join("Store");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.store.notice = format!("无法创建下载目录：{}", e);
            return;
        }
        let dest = dir.join(safe_file_name(&name));
        let label = format!("Komi · {}", name);
        let dest_t = dest.clone();
        let resume = Some(TaskResume::Asset {
            name: name.clone(),
            url: url.clone(),
            meta: meta.clone(),
        });
        self.spawn_download(ctx, label, dest, meta, resume, move |prog, cancel| {
            let (opts, threads, mirrors) = crate::settings::download_profile();
            let agent = download::new_agent();
            let cands = download::candidates_for(&url, &mirrors);
            yunx::download_resume_opts(&agent, &cands, &dest_t, threads, prog, cancel, &[], &opts)
        });
    }

    // ------------------------------------------------------------------ Komi Store
    /// 拉取当前标签第 1 页（对应桌面端 komi_fetch / komi_gh_fetch）
    fn store_reload(&mut self, ctx: &egui::Context) {
        let st = &mut self.store;
        st.gen = st.gen.wrapping_add(1);
        let gen = st.gen;
        st.loading = false;
        st.more_loading = false;
        st.error.clear();
        st.repos.clear();
        st.has_more = false;
        st.page = 1;
        st.scroll_top = true;
        let tab = st.tab;
        let token = st.token.trim().to_string();
        // 已安装 / 收藏：本地数据，不联网
        if !tab.is_feed() && !tab.is_gh() {
            return;
        }
        // 星标 / 仓库：未登录时不发请求，界面显示「未登录」卡片
        if tab.is_gh() && token.is_empty() {
            return;
        }
        st.loading = true;
        let platform = st.platform;
        let kw = st.query.trim().to_string();
        let category = st.category;
        let chart = st.chart;
        let tx = st.tx.clone();
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = match tab {
                StoreTab::Discover if !kw.is_empty() => {
                    komi::keyword_search_page(&ag, &kw, platform, &token, 1)
                }
                StoreTab::Discover => komi::feed_page(&ag, platform, category, &token, 1),
                StoreTab::Rank => komi::rank_page(&ag, chart, platform, &token, 1),
                StoreTab::Starred => komi::user_starred(&ag, &token, 1),
                StoreTab::Repos => komi::user_repos(&ag, &token, 1),
                StoreTab::Installed | StoreTab::Favorites => Ok((Vec::new(), false)),
            };
            let _ = tx.send(KomiMsg::List { gen, more: false, res });
            ui.request_repaint();
        });
    }

    fn store_load_more(&mut self, ctx: &egui::Context) {
        let st = &mut self.store;
        if st.loading || st.more_loading || !st.has_more {
            return;
        }
        let tab = st.tab;
        let token = st.token.trim().to_string();
        if tab.is_gh() && token.is_empty() {
            return;
        }
        let page = st.page + 1;
        st.more_loading = true;
        let gen = st.gen;
        let platform = st.platform;
        let kw = st.query.trim().to_string();
        let category = st.category;
        let chart = st.chart;
        let tx = st.tx.clone();
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = match tab {
                StoreTab::Discover if !kw.is_empty() => {
                    komi::keyword_search_page(&ag, &kw, platform, &token, page)
                }
                StoreTab::Discover => komi::feed_page(&ag, platform, category, &token, page),
                StoreTab::Rank => komi::rank_page(&ag, chart, platform, &token, page),
                StoreTab::Starred => komi::user_starred(&ag, &token, page),
                StoreTab::Repos => komi::user_repos(&ag, &token, page),
                StoreTab::Installed | StoreTab::Favorites => Ok((Vec::new(), false)),
            };
            let _ = tx.send(KomiMsg::List { gen, more: true, res });
            ui.request_repaint();
        });
    }

    /// 打开仓库详情：拉最新 Release + README；已填写令牌时顺便查询 Star 状态
    fn store_open_detail(&mut self, ctx: &egui::Context, repo: komi::Repo) {
        let st = &mut self.store;
        st.detail_gen = st.detail_gen.wrapping_add(1);
        st.scroll_top = true;
        let gen = st.detail_gen;
        let token = st.token.trim().to_string();
        st.detail = Some(KomiDetail {
            repo: repo.clone(),
            loading: true,
            release: None,
            readme: None,
            error: String::new(),
            plat: komi::current_platform().to_string(),
            starred: false,
            star_busy: !token.is_empty(),
            star_note: String::new(),
            desc_show_orig: false,
            release_show_orig: false,
            readme_show_orig: false,
        });
        let tx = st.tx.clone();
        let ui = ctx.clone();
        let full = repo.full_name.clone();
        let token2 = token.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = komi::releases(&ag, &full, &token2, 1)
                .and_then(|mut v| {
                    v.drain(..)
                        .next()
                        .ok_or_else(|| "该仓库还没有发布任何 Release".to_string())
                })
                .map(|rel| {
                    let readme = komi::fetch_readme(&ag, &full, &token2).ok();
                    (rel, readme)
                });
            let _ = tx.send(KomiMsg::Detail { gen, res });
            ui.request_repaint();
        });
        if !token.is_empty() {
            let tx = st.tx.clone();
            let ui = ctx.clone();
            let full = repo.full_name.clone();
            std::thread::spawn(move || {
                let ag = komi::agent();
                let res = komi::star_status(&ag, &full, &token);
                let _ = tx.send(KomiMsg::Star { gen, res });
                ui.request_repaint();
            });
        }
    }

    /// 详情页 Star / 取消 Star（需 GitHub 令牌，与桌面端一致）
    fn store_toggle_star(&mut self, ctx: &egui::Context) {
        let token = self.store.token.trim().to_string();
        if token.is_empty() {
            if let Some(d) = self.store.detail.as_mut() {
                d.star_note = "需要 GitHub 令牌：请在「我的 · 星标 / 仓库」填写 GitHub 令牌".into();
            }
            return;
        }
        let Some(d) = self.store.detail.as_ref() else {
            return;
        };
        if d.star_busy {
            return;
        }
        let full = d.repo.full_name.clone();
        let target = !d.starred;
        let gen = self.store.detail_gen;
        if let Some(d) = self.store.detail.as_mut() {
            d.star_busy = true;
            d.star_note.clear();
        }
        let tx = self.store.tx.clone();
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = komi::set_star(&ag, &full, &token, target).map(|_| target);
            let _ = tx.send(KomiMsg::Star { gen, res });
            ui.request_repaint();
        });
    }

    /// 「更新 / 重装」：重新获取最新 Release，挑选 Android 安装包下载并安装
    fn store_reinstall(&mut self, ctx: &egui::Context, full: String, name: String) {
        let st = &mut self.store;
        let token = st.token.trim().to_string();
        let tx = st.tx.clone();
        let ui = ctx.clone();
        st.notice = format!("正在获取 {} 的最新 Release…", name);
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = komi::releases(&ag, &full, &token, 1)
                .and_then(|mut v| {
                    v.drain(..)
                        .next()
                        .ok_or_else(|| "该仓库还没有发布任何 Release".to_string())
                })
                .and_then(|rel| {
                    let idx = komi::pick_android_asset(&rel.assets).ok_or_else(|| {
                        "该 Release 没有可安装的 APK（暂不支持 .aab / 分包）".to_string()
                    })?;
                    let a = rel.assets[idx].clone();
                    Ok((rel.display_ver(), a.name, a.url))
                });
            let _ = tx.send(KomiMsg::Reinstall { full, name, res });
            ui.request_repaint();
        });
    }

    /// 写入一条译文缓存到 komi.json（简介 / README / RELEASE）
    fn store_store_translation(&mut self, kind: u8, key: &str, zh: String) {
        match kind {
            0 => {
                self.store.komi_file.translations.insert(key.to_string(), zh);
            }
            1 => {
                self.store.komi_file.readme_translations.insert(key.to_string(), zh);
            }
            _ => {
                self.store.komi_file.release_translations.insert(key.to_string(), zh);
            }
        }
        komi::save(&self.store.komi_file);
    }

    /// 发起一次翻译（auto=true 为打开详情时自动翻译；手动点击才提示空/暂停等错误）
    fn store_translate(&mut self, ctx: &egui::Context, kind: u8, key: String, text: String, auto: bool) {
        let tkey = format!("{}:{}", tr_prefix(kind), key);
        if self.store.translating.contains(&tkey) {
            return;
        }
        let text = text.trim().to_string();
        if text.is_empty() {
            if !auto {
                self.store.notice = "没有可翻译的内容".into();
            }
            return;
        }
        // 已含中文：与 core 的翻译规则一致，直接跳过，不把原文误标为译文
        if has_cjk(&text) {
            if !auto {
                self.store.notice = "内容已包含中文，无需翻译".into();
            }
            return;
        }
        // 文本级缓存命中：相同内容（fork / 镜像 / 跨版本复用）直接使用译文
        let scope = if kind == 0 { "desc" } else { "md" };
        let cache = komi::load_tr_cache();
        if let Some(zh) = cache.get(&komi::tr_key(scope, &text)).cloned() {
            self.store.tr_failed.remove(&tkey);
            self.store_store_translation(kind, &key, zh);
            return;
        }
        if self.store.komi_file.translate_paused_until > komi::unix_now() {
            if !auto {
                self.store.notice =
                    "翻译服务今日额度已用完，约 24 小时后恢复；已缓存的译文仍可使用".into();
            }
            return;
        }
        if auto && self.store.tr_failed.contains(&tkey) {
            return;
        }
        if !auto {
            self.store.tr_failed.remove(&tkey);
        }
        self.store.translating.insert(tkey);
        let tx = self.store.tx.clone();
        let ui = ctx.clone();
        let key2 = key.clone();
        std::thread::spawn(move || {
            let ag = komi::agent();
            let res = match kind {
                0 => komi::translate(&ag, &text),
                1 => komi::translate_readme(&ag, &text),
                _ => komi::translate_release(&ag, &text),
            };
            let _ = tx.send(KomiMsg::Translated {
                kind,
                key: key2,
                source: text,
                res,
            });
            ui.request_repaint();
        });
    }

    /// 设置里开启「自动翻译」后：仅自动翻译简介（Release 与 README 由用户手动触发）
    fn store_auto_translate(&mut self, ctx: &egui::Context) {
        if !crate::settings::active().auto_translate_komi {
            return;
        }
        if self.store.komi_file.translate_paused_until > komi::unix_now() {
            return;
        }
        let Some(d) = self.store.detail.as_ref() else {
            return;
        };
        if d.loading {
            return;
        }
        let full = d.repo.full_name.clone();
        let desc = d.repo.description.clone();
        let mut jobs: Vec<(u8, String, String)> = Vec::new();
        if !self.store.komi_file.translations.contains_key(&full) && !desc.trim().is_empty() {
            jobs.push((0, full, desc));
        }
        for (kind, key, text) in jobs {
            self.store_translate(ctx, kind, key, text, true);
        }
    }

    /// 处理系统返回键：页面内逐层返回；根页面首次提示，2 秒内再次返回退出应用
    fn handle_back(&mut self, ctx: &egui::Context) {
        let mut handled = false;
        if self.jobs_open {
            self.jobs_open = false;
            handled = true;
        } else if self.tab == MainTab::Settings {
            // 窄屏：分区详情先返回设置总览，再按返回才取消并退回原页签
            if self.settings.go_back(ctx) {
                handled = true;
            } else {
                if self.settings.open {
                    self.settings.cancel(ctx);
                }
                self.tab = self.settings_return;
                handled = true;
            }
        } else {
            match self.tab {
                MainTab::Local => {
                    handled = self.local.go_back();
                }
                MainTab::Komi => {
                    if self.store.detail.is_some() {
                        self.store.detail = None;
                        self.store.notice.clear();
                        self.store.scroll_top = true;
                        self.store.komi_file = komi::load();
                        handled = true;
                    } else if self.store.show_token {
                        self.store.show_token = false;
                        handled = true;
                    }
                }
                MainTab::Yunx => {
                    handled = self.yunx.go_back(ctx);
                }
                MainTab::Settings => {}
            }
            // 非首页的根页面：返回先回 YunX 下载首页
            if !handled && self.tab != MainTab::Yunx {
                self.tab = MainTab::Yunx;
                handled = true;
            }
        }
        if handled {
            self.last_root_back = None;
            ctx.request_repaint();
            return;
        }
        // 根页面：首次返回提示，2 秒内再次返回退出
        let now = std::time::Instant::now();
        if let Some(t) = self.last_root_back {
            if now.duration_since(t) <= Duration::from_millis(2000) {
                self.last_root_back = None;
                crate::exit_app();
                return;
            }
        }
        self.last_root_back = Some(now);
        crate::back_toast("再按一次返回退出");
        ctx.request_repaint_after(Duration::from_millis(2100));
    }

    /// 执行商店页收集到的操作
    fn store_dispatch(&mut self, ctx: &egui::Context, actions: Vec<StoreAction>) {
        for a in actions {
            match a {
                StoreAction::SetTab(t) => {
                    self.store.tab = t;
                    self.store.notice.clear();
                    self.store.error.clear();
                    self.store.detail = None;
                    if matches!(t, StoreTab::Installed | StoreTab::Favorites) {
                        self.store.komi_file = komi::load();
                    }
                    self.store_reload(ctx);
                }
                StoreAction::SetPlatform(p) => {
                    // 与桌面端一致：排行榜上切换平台留在排行榜；其他页签切换平台回到「发现」
                    self.store.platform = p;
                    self.store.detail = None;
                    if self.store.tab != StoreTab::Rank {
                        self.store.tab = StoreTab::Discover;
                    }
                    self.store_reload(ctx);
                }
                StoreAction::SetCategory(c) => {
                    self.store.category = c;
                    self.store.tab = StoreTab::Discover;
                    self.store.detail = None;
                    self.store_reload(ctx);
                }
                StoreAction::SetChart(c) => {
                    self.store.chart = c;
                    self.store_reload(ctx);
                }
                StoreAction::Search => {
                    self.store.tab = StoreTab::Discover;
                    self.store_reload(ctx);
                }
                StoreAction::Reload => {
                    if matches!(self.store.tab, StoreTab::Installed | StoreTab::Favorites) {
                        self.store.komi_file = komi::load();
                    }
                    self.store_reload(ctx);
                }
                StoreAction::LoadMore => self.store_load_more(ctx),
                StoreAction::Open(repo) => self.store_open_detail(ctx, repo),
                StoreAction::Back => {
                    self.store.detail = None;
                    self.store.notice.clear();
                    self.store.scroll_top = true;
                    self.store.komi_file = komi::load();
                }
                StoreAction::SaveToken => {
                    let t = self.store.token_input.trim().to_string();
                    if t.is_empty() {
                        self.store.notice = "GitHub 令牌不能为空".into();
                        continue;
                    }
                    let dir = util::appdata_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    match std::fs::write(dir.join(GITHUB_TOKEN_FILE), &t) {
                        Ok(()) => {
                            self.store.token = t.clone();
                            self.store.token_input.clear();
                            self.settings.settings.github_token = t;
                            if !self.settings.open {
                                let mut s = self.settings.settings.clone();
                                crate::settings::save_to_disk(&mut s);
                                self.settings.settings = s;
                            }
                            self.store.notice = "已保存 GitHub 令牌".into();
                            self.store_reload(ctx);
                        }
                        Err(e) => self.store.notice = format!("保存令牌失败：{}", e),
                    }
                }
                StoreAction::Download { name, url, meta } => {
                    self.start_asset_download(ctx, name, url, meta);
                }
                StoreAction::OpenUrl(url) => {
                    let _ = crate::open_url(&url);
                }
                StoreAction::CopyUrl { name, url } => {
                    let _ = crate::copy_text(&url);
                    self.store.notice = format!("已复制链接：{}", name);
                }
                StoreAction::CopyPath(path) => {
                    let _ = crate::copy_text(&path);
                    self.store.notice = format!("已复制路径：{}", path);
                }
                StoreAction::StarToggle => self.store_toggle_star(ctx),
                StoreAction::Reinstall { full, name } => self.store_reinstall(ctx, full, name),
                StoreAction::Translate { kind, key, text } => {
                    self.store_translate(ctx, kind, key, text, false);
                }
            }
        }
    }

    fn poll_store(&mut self, ctx: &egui::Context) {
        let mut msgs = Vec::new();
        while let Ok(m) = self.store.rx.try_recv() {
            msgs.push(m);
        }
        for m in msgs {
            match m {
                KomiMsg::List { gen, more, res } => {
                    let st = &mut self.store;
                    if gen != st.gen {
                        continue;
                    }
                    if more {
                        st.more_loading = false;
                    } else {
                        st.loading = false;
                    }
                    match res {
                        Ok((repos, has_more)) => {
                            if more {
                                st.repos.extend(repos);
                                st.page += 1;
                            } else {
                                st.repos = repos;
                                st.page = 1;
                            }
                            st.has_more = has_more;
                            st.error.clear();
                        }
                        Err(e) => {
                            st.error = if more { format!("加载下一页失败：{}", e) } else { e };
                        }
                    }
                }
                KomiMsg::Detail { gen, res } => {
                    let st = &mut self.store;
                    if gen != st.detail_gen {
                        continue;
                    }
                    if let Some(d) = st.detail.as_mut() {
                        d.loading = false;
                        match res {
                            Ok((rel, readme)) => {
                                d.release = Some(rel);
                                d.readme = readme;
                                d.error.clear();
                            }
                            Err(e) => d.error = e,
                        }
                    }
                }
                KomiMsg::Star { gen, res } => {
                    let st = &mut self.store;
                    if gen != st.detail_gen {
                        continue;
                    }
                    if let Some(d) = st.detail.as_mut() {
                        d.star_busy = false;
                        match res {
                            Ok(v) => {
                                d.starred = v;
                                d.star_note.clear();
                            }
                            Err(e) => d.star_note = e,
                        }
                    }
                }
                KomiMsg::Reinstall { full, name, res } => match res {
                    Ok((ver, asset, url)) => {
                        self.store.notice.clear();
                        self.start_asset_download(ctx, asset, url, Some((full, name, ver)));
                    }
                    Err(e) => self.store.notice = format!("更新失败：{}", e),
                },
                KomiMsg::Translated { kind, key, source, res } => {
                    let tkey = format!("{}:{}", tr_prefix(kind), key);
                    let st = &mut self.store;
                    st.translating.remove(&tkey);
                    match res {
                        Ok(zh) => {
                            st.tr_failed.remove(&tkey);
                            let scope = if kind == 0 { "desc" } else { "md" };
                            let mut cache = komi::load_tr_cache();
                            cache.insert(komi::tr_key(scope, &source), zh.clone());
                            komi::save_tr_cache(&cache);
                            match kind {
                                0 => {
                                    st.komi_file.translations.insert(key, zh);
                                }
                                1 => {
                                    st.komi_file.readme_translations.insert(key, zh);
                                }
                                _ => {
                                    st.komi_file.release_translations.insert(key, zh);
                                }
                            }
                            komi::save(&st.komi_file);
                        }
                        Err(e) => {
                            st.tr_failed.insert(tkey);
                            if komi::is_quota_error(&e) {
                                st.komi_file.translate_paused_until = komi::unix_now() + 24 * 3600;
                                komi::save(&st.komi_file);
                            } else if komi::is_rate_error(&e) {
                                st.komi_file.translate_paused_until = komi::unix_now() + 60;
                                komi::save(&st.komi_file);
                            }
                            st.notice = format!("翻译失败：{}", e);
                        }
                    }
                }
            }
        }
        self.store_auto_translate(ctx);
    }
}

impl eframe::App for ArmoryApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.pump_fling(ctx);
        if self.pending_auto_parse {
            self.pending_auto_parse = false;
            self.yunx.start_parse(ctx);
        }
        // 应用驻留后台时再次从系统分享进来：每 500ms 轮询一次 Activity Intent
        let now = std::time::Instant::now();
        if self.last_share_poll.map_or(true, |t| now.duration_since(t) >= Duration::from_millis(500)) {
            self.last_share_poll = Some(now);
            if let Some(text) = crate::poll_shared_text() {
                self.tab = MainTab::Yunx;
                self.yunx.set_input(text);
                self.yunx.start_parse(ctx);
            }
        }
        // 前台剪贴板检测：每 1 秒轮询一次（Android 10+ 不支持后台读剪贴板，仅应用前台时检测）
        let clip_enabled = crate::settings::active().clipboard_detect;
        if self.last_clip_poll.map_or(true, |t| now.duration_since(t) >= Duration::from_millis(1000)) {
            self.last_clip_poll = Some(now);
            self.yunx.check_clipboard();
        }
        if !clip_enabled {
            if self.yunx.has_clip_hint() {
                self.yunx.clear_clip_hint();
            }
        } else {
            ctx.request_repaint_after(Duration::from_millis(1000));
        }
        // 系统安全区（状态栏 / 导航栏 / 刘海 / 输入法）每 400ms 刷新；适配三键导航、手势导航与横屏刘海
        if self.last_insets_poll.map_or(true, |t| now.duration_since(t) >= Duration::from_millis(400)) {
            self.last_insets_poll = Some(now);
            let (l, t, r, b) = crate::system_insets_px();
            self.insets_px = [l, t, r, b];
            self.ime_px = crate::ime_bottom_px();
            self.refresh_font_scale(ctx);
            // 键盘弹出 / 收起后系统不一定会主动发帧：只要输入法占位仍非 0，就持续定时唤醒以轮询收起并恢复布局
            if self.ime_px > 0.0 {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }
        self.poll_sync_task(ctx);
        self.poll_update_task(ctx);
        // 自动检测更新：使用已保存设置；启动约 2 秒后首次检查，之后每 6 小时一次
        if crate::settings::active().auto_check_update {
            let now = std::time::Instant::now();
            let due = match self.next_auto_update {
                None => {
                    self.next_auto_update = Some(now + Duration::from_secs(2));
                    false
                }
                Some(t) => now >= t,
            };
            if due && self.update_rx.is_none() {
                self.next_auto_update = Some(now + Duration::from_secs(6 * 3600));
                self.start_update_check(ctx, true);
            }
            if let Some(t) = self.next_auto_update {
                let d = t.saturating_duration_since(std::time::Instant::now());
                ctx.request_repaint_after(d.max(Duration::from_millis(200)));
            }
        } else {
            self.next_auto_update = None;
        }
        // 自动同步：使用已保存设置；启动约 5 秒后一次，之后每 10 分钟增量检查
        let active_cfg = armory_core::sync::SyncConfig::from_settings(&crate::settings::active());
        if crate::settings::active().sync_auto && active_cfg.is_configured() {
            let now = std::time::Instant::now();
            let due = match self.next_auto_sync {
                None => {
                    self.next_auto_sync = Some(now + Duration::from_secs(5));
                    false
                }
                Some(t) => now >= t,
            };
            if due && !self.settings.sync_busy && !self.settings.open && self.tab != MainTab::Settings {
                self.next_auto_sync = Some(now + Duration::from_secs(600));
                self.settings.settings = crate::settings::active();
                self.start_sync_task(ctx, false);
            }
            if let Some(t) = self.next_auto_sync {
                let d = t.saturating_duration_since(std::time::Instant::now());
                ctx.request_repaint_after(d.max(Duration::from_millis(200)));
            }
        } else {
            self.next_auto_sync = None;
        }
        // 跟随系统：从系统设置返回 / 系统深浅色变化后重新解析主题
        let focused = ctx.input(|i| i.focused);
        if focused && !self.last_focused {
            // 立即刷新安全区与字体缩放，并处理「安装未知应用」授权返回后的自动续传
            let (l, t, r, b) = crate::system_insets_px();
            self.insets_px = [l, t, r, b];
            self.ime_px = crate::ime_bottom_px();
            self.refresh_font_scale(ctx);
            if self.tab == MainTab::Yunx {
                self.yunx.check_clipboard();
            }
            if self.settings.settings.theme == "system" {
                let want_dark = crate::system_is_dark();
                if want_dark != crate::theme::current().dark {
                    crate::settings::apply_theme(ctx, &self.settings.settings);
                }
            }
            if let Some((name, url, meta)) = self.pending_install.take() {
                if crate::has_install_permission() {
                    self.store.notice.clear();
                    self.start_asset_download(ctx, name, url, Some(meta));
                } else {
                    self.store.notice = "尚未允许「藏器」安装应用，请授权后再点下载".into();
                }
            }
            if let Some((name, url)) = self.pending_update.take() {
                if crate::has_install_permission() {
                    self.start_update_install(ctx, name, url);
                } else {
                    self.settings.notice = "尚未允许「藏器」安装应用，请授权后再点下载并安装".into();
                }
            }
        }
        // 从系统卸载 / 应用信息等页面返回时重新扫描本机应用
        if focused && !self.last_focused && self.tab == MainTab::Local {
            self.local.on_resume(ctx);
        }
        self.last_focused = focused;
        if self.last_notif_poll.map_or(true, |t| now.duration_since(t) >= Duration::from_millis(500)) {
            self.last_notif_poll = Some(now);
            self.poll_notifications();
        }
        self.yunx.poll(ctx);
        self.local.poll(ctx);
        self.poll_store(ctx);
        if crate::take_back_pressed() {
            self.handle_back(ctx);
        }

        let mut job_actions = JobsActions::default();
        let mut want_tab: Option<MainTab> = None;
        let mut settings_ev = crate::settings::SettingsEvent::None;
        let mut store_actions: Vec<StoreAction> = Vec::new();
        let mut yunx_actions: Vec<crate::yunx::YunxAction> = Vec::new();
        let cur_tab = self.tab;

        // ---------- 自适应尺寸：安全区（px → pt）+ 宽屏（横屏 / 平板 / 折叠屏）判断 ----------
        let ppp = ctx.pixels_per_point().max(0.5);
        let safe_l = self.insets_px[0] / ppp;
        let safe_t = self.insets_px[1] / ppp;
        let safe_r = self.insets_px[2] / ppp;
        let safe_b = self.insets_px[3] / ppp;
        let ime = self.ime_px / ppp;
        let ime_open = cfg!(target_os = "android") && ime > 60.0;
        let screen_w = ctx.screen_rect().width();
        // 窗口宽度分档：≥600dp（横屏 / 平板 / 折叠屏）采用桌面式布局——顶部工作区页签 + 全宽多列内容；
        // 窄屏保持 Material 底部大页签。宽屏不再使用左侧窄导航栏，避免挤占桌面式内容区。
        let wide = screen_w >= 600.0;
        let page_margin_l = safe_l + if wide { 16.0 } else { 16.0 };
        let page_margin_r = safe_r + 16.0;
        let extra = 0.0;
        let margin_i8 = |v: f32| v.round().clamp(0.0, 120.0) as i8;

        let nav_items = [
            (MainTab::Local, NavIcon::Local, "本机软件"),
            (MainTab::Komi, NavIcon::Komi, "Komi Store"),
            (MainTab::Yunx, NavIcon::Yunx, "YunX 下载"),
            (MainTab::Settings, NavIcon::Settings, "设置"),
        ];
        let newer_ver = newer_update_version(&self.settings);

        // ---------- 顶栏：仅宽屏（横屏 / 平板）保留桌面端式标题栏 + 工作区页签；窄屏取消顶栏，各页自绘大标题 ----------
        let status_top = if cfg!(target_os = "android") { safe_t + 4.0 } else { 10.0 };
        let running_jobs = self
            .tasks
            .iter()
            .filter(|t| matches!(*t.result.lock().unwrap(), TaskResult::Running))
            .count();
        let jobs_label = if running_jobs > 0 {
            format!("任务 {} 进行中", running_jobs)
        } else {
            "任务日志".to_string()
        };
        let mut top_h = safe_t + 8.0;
        if wide {
        let top_bar = egui::TopBottomPanel::top("armory_top")
            .frame(egui::Frame::new().fill(SIDEBAR()).inner_margin(Margin {
                left: margin_i8(page_margin_l),
                right: margin_i8(page_margin_r),
                top: margin_i8(status_top),
                bottom: 6,
            }))
            .show(ctx, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("藏器").size(18.0).strong().color(TEXT()));
                    if !wide || screen_w >= 700.0 {
                        ui.add_space(2.0);
                        ui.label(RichText::new(format!("v{}", crate::VERSION)).size(11.5).color(MUTED()));
                    }
                    if wide {
                        ui.add_space(if screen_w < 700.0 { 10.0 } else { 18.0 });
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (tab, icon, label) in nav_items {
                            let shown = if tab == MainTab::Settings {
                                match &newer_ver {
                                    Some(v) => format!("设置 · 新版 v{}", v),
                                    None => label.to_string(),
                                }
                            } else {
                                label.to_string()
                            };
                            if workspace_tab_btn(ui, icon, &shown, cur_tab == tab) && cur_tab != tab {
                                want_tab = Some(tab);
                            }
                        }
                        ui.add_space(8.0);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // 与 Windows 桌面端一致：任务日志入口始终显示，进行中显示「任务 N 进行中」
                        if small_btn(ui, &jobs_label, if self.jobs_open { 1 } else { 0 }) {
                            self.jobs_open = !self.jobs_open;
                        }
                    });
                });
                // 底部分隔线
                let y = ui.cursor().min.y + 6.0;
                let x0 = ui.max_rect().left();
                let x1 = ui.max_rect().right();
                ui.painter().line_segment(
                    [egui::pos2(x0, y), egui::pos2(x1, y)],
                    Stroke::new(1.0_f32, BORDER()),
                );
            });
        top_h = top_bar.response.rect.max.y;
        }

        // 输入法弹出（边到边窗口下由界面自行预留键盘区域）：底部占位并把页面/内容整体抬到键盘上方，隐藏底部大页签
        if ime_open {
            egui::TopBottomPanel::bottom("armory_ime_spacer")
                .exact_height(ime.clamp(0.0, 520.0))
                .frame(egui::Frame::new().fill(BG()))
                .show(ctx, |_ui| {});
        }

        // ---------- 导航：窄屏为悬浮胶囊 Dock（固定屏幕底部，不随内容滚动）；宽屏仍用顶栏工作区页签 ----------
        if !wide {
            if !ime_open {
            egui::TopBottomPanel::bottom("armory_dock")
                .frame(egui::Frame::new().fill(BG()).inner_margin(Margin {
                    left: margin_i8(16.0 + safe_l),
                    right: margin_i8(16.0 + safe_r),
                    top: 0,
                    bottom: margin_i8(12.0 + safe_b),
                }))
                .show(ctx, |ui| {
                    ui.set_width(ui.available_width());
                    let dock_h = 64.0;
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), dock_h), egui::Sense::hover());
                    ui.painter().rect_filled(rect, CornerRadius::same(32), CARD());
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::same(32),
                        Stroke::new(1.0_f32, BORDER()),
                        egui::StrokeKind::Inside,
                    );
                    let inner_rect = rect.shrink2(Vec2::new(6.0, 4.0));
                    let gap = 2.0;
                    let w = ((inner_rect.width() - gap * 3.0) / 4.0).max(56.0);
                    let mut nav_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(inner_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    nav_ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for (tab, icon, label) in nav_items {
                            let dot = tab == MainTab::Settings && newer_ver.is_some();
                            if dock_btn(ui, icon, label, cur_tab == tab, w, dot) && cur_tab != tab {
                                want_tab = Some(tab);
                            }
                        }
                    });
                });
            }
        }

        // 任务日志面板：对应桌面端右侧「任务队列」抽屉（宽屏从右侧展开，不挤压/遮挡顶部页签；窄屏保持底部抽屉）
        if self.jobs_open {
            if wide {
                let sr = ctx.screen_rect();
                let drawer_w = (sr.width() * 0.42).clamp(320.0, 420.0);
                let y = top_h + 6.0;
                let h = (sr.max.y - y - safe_b - 6.0).max(120.0);
                let x = (sr.max.x - safe_r - drawer_w - 8.0).max(8.0);
                egui::Area::new(egui::Id::new("jobs_panel_side"))
                    .order(egui::Order::Middle)
                    .fixed_pos(egui::pos2(x, y))
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(SIDEBAR())
                            .stroke(Stroke::new(1.0_f32, BORDER()))
                            .corner_radius(CornerRadius::same(12))
                            .inner_margin(Margin::same(14))
                            .show(ui, |ui| {
                                ui.set_width(drawer_w - 28.0);
                                ui.set_min_height(h - 28.0);
                                ui.set_max_height(h - 28.0);
                                // 拦截面板背景点击/拖动，避免操作穿透到底层页面
                                let bg_rect = egui::Rect::from_min_size(
                                    ui.cursor().min,
                                    Vec2::new(drawer_w - 28.0, h - 28.0),
                                );
                                let _ = ui.interact(
                                    bg_rect,
                                    ui.id().with("jobs_panel_block"),
                                    egui::Sense::click_and_drag(),
                                );
                                jobs_panel_ui(
                                    ui,
                                    &self.tasks,
                                    self.settings.settings.concurrency,
                                    self.settings.settings.threads,
                                    &mut self.jobs_open,
                                    &mut job_actions,
                                    (h - 28.0 - 40.0).max(80.0),
                                );
                            });
                    });
            } else {
                // 窄屏底部抽屉：按任务数量给足高度（避免滚动区把任务卡片截断），上限约半屏
                let sheet_h = if self.tasks.is_empty() {
                    172.0
                } else {
                    (162.0 + self.tasks.len() as f32 * 124.0)
                        .min(520.0)
                        .min((ctx.screen_rect().height() - top_h - 108.0).max(190.0))
                };
                egui::TopBottomPanel::bottom("jobs_panel")
                    .exact_height(sheet_h)
                    .frame(
                        egui::Frame::new()
                            .fill(SIDEBAR())
                            .stroke(Stroke::new(1.0_f32, BORDER()))
                            .inner_margin(Margin {
                                left: 16,
                                right: 16,
                                top: 10,
                                bottom: 10,
                            }),
                    )
                    .show(ctx, |ui| {
                        ui.set_width(ui.available_width());
                        jobs_panel_ui(
                            ui,
                            &self.tasks,
                            self.settings.settings.concurrency,
                            self.settings.settings.threads,
                            &mut self.jobs_open,
                            &mut job_actions,
                            (sheet_h - 22.0 - 36.0).max(60.0),
                        );
                    });
            }
        }

        let bottom_pad = if wide && cfg!(target_os = "android") { safe_b + 4.0 } else { 0.0 };
        let central_margin = if wide {
            if cur_tab == MainTab::Settings {
                Margin {
                    left: margin_i8(safe_l + extra),
                    right: margin_i8(safe_r + extra),
                    top: 0,
                    bottom: margin_i8(bottom_pad),
                }
            } else {
                Margin {
                    left: margin_i8(safe_l + extra + 16.0),
                    right: margin_i8(safe_r + extra + 16.0),
                    top: 0,
                    bottom: margin_i8(bottom_pad),
                }
            }
        } else if cur_tab == MainTab::Settings {
            // 窄屏设置页：自带左右 16pt 内边距与大标题，这里只留系统安全区
            Margin {
                left: margin_i8(safe_l),
                right: margin_i8(safe_r),
                top: margin_i8(safe_t + 4.0),
                bottom: 0,
            }
        } else {
            Margin {
                left: margin_i8(safe_l + 18.0),
                right: margin_i8(safe_r + 18.0),
                top: margin_i8(safe_t + 8.0),
                bottom: 0,
            }
        };
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG()).inner_margin(central_margin))
            .show(ctx, |ui| {
                // 内容宽度锁定为面板宽度（宽屏已由居中边距限制最大 800dp，避免横屏超长行）
                let page_w = ui.available_width().max(120.0);
                // 设置页嵌在主壳内（顶部标题栏 + 底部大页签固定），自己持有滚动区与底部操作栏
                if cur_tab == MainTab::Settings {
                    ui.set_min_width(page_w);
                    ui.set_max_width(page_w);
                    ui.set_width(page_w);
                    settings_ev = self.settings.page(ctx, ui);
                    return;
                }
                // 本机软件页自己持有虚拟化列表滚动区，避免每次滚动重排 150+ 张卡片
                if cur_tab == MainTab::Local {
                    ui.set_min_width(page_w);
                    ui.set_max_width(page_w);
                    ui.set_width(page_w);
                    ui.add_space(2.0);
                    self.local.page(ui, ctx);
                    return;
                }
                // Komi / YunX 各自维护「固定头部 + 独立滚动列表」，避免标题栏与筛选区跟随内容滚走
                ui.set_min_width(page_w);
                ui.set_max_width(page_w);
                ui.set_width(page_w);
                ui.add_space(2.0);
                match cur_tab {
                    MainTab::Yunx => self.yunx.page(ui, ctx, &mut yunx_actions),
                    MainTab::Local => self.local.page(ui, ctx),
                    MainTab::Komi => store_page(ui, &mut self.store, &mut store_actions),
                    MainTab::Settings => {}
                }
            });

        // ---------- 悬浮任务入口（窄屏右下角 FAB，替代顶栏「任务日志」按钮） ----------
        if !wide && !ime_open && !self.jobs_open {
            let sr = ctx.screen_rect();
            let fab = 48.0;
            let dock_total = 64.0 + 12.0 + safe_b;
            let pos = egui::pos2(sr.max.x - safe_r - 16.0 - fab, sr.max.y - dock_total - 12.0 - fab);
            let mut open_jobs = false;
            egui::Area::new(egui::Id::new("jobs_fab"))
                .order(egui::Order::Middle)
                .fixed_pos(pos)
                .show(ctx, |ui| {
                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(fab), egui::Sense::click());
                    let p = ui.painter();
                    p.circle_filled(rect.center(), fab / 2.0, if resp.hovered() { ACCENT_BG() } else { CARD() });
                    p.circle_stroke(
                        rect.center(),
                        fab / 2.0 - 0.5,
                        Stroke::new(1.0_f32, BORDER_STRONG()),
                    );
                    paint_download_icon(p, rect.center(), 20.0, TEXT());
                    if running_jobs > 0 {
                        let br = if running_jobs > 9 { 9.5 } else { 8.5 };
                        let c = egui::pos2(rect.right() - 8.0, rect.top() + 8.0);
                        p.circle_filled(c, br, ACCENT());
                        p.circle_stroke(c, br, Stroke::new(1.6_f32, BG()));
                        p.text(
                            c,
                            egui::Align2::CENTER_CENTER,
                            running_jobs.min(99).to_string(),
                            egui::FontId::proportional(9.5),
                            ACCENT_TEXT(),
                        );
                    }
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        open_jobs = true;
                    }
                });
            if open_jobs {
                self.jobs_open = true;
            }
        }

        // ---------- 设置页事件 ----------
        match settings_ev {
            crate::settings::SettingsEvent::None => {}
            crate::settings::SettingsEvent::Saved { github_token } => {
                let t = github_token.trim().to_string();
                let dir = util::appdata_dir();
                let _ = std::fs::create_dir_all(&dir);
                let legacy = dir.join(GITHUB_TOKEN_FILE);
                if t.is_empty() {
                    let _ = std::fs::remove_file(legacy);
                } else {
                    let _ = std::fs::write(legacy, &t);
                }
                if self.store.token != t {
                    self.store.token = t;
                    self.store.token_input.clear();
                    self.store_reload(ctx);
                }
            }
            crate::settings::SettingsEvent::Rescan => self.local.rescan(ctx),
            crate::settings::SettingsEvent::SyncNow => self.start_sync_task(ctx, false),
            crate::settings::SettingsEvent::TestSync => self.start_sync_task(ctx, true),
            crate::settings::SettingsEvent::CheckUpdate => self.start_update_check(ctx, false),
            crate::settings::SettingsEvent::InstallUpdate { name, url } => self.start_update_install(ctx, name, url),
            crate::settings::SettingsEvent::ReloadData => {
                self.local.rescan(ctx);
                self.store.komi_file = komi::load();
                self.store_reload(ctx);
                self.yunx.reload_after_sync();
                self.reload_secrets_after_sync(ctx);
            }
        }
        if self.settings.sync_busy {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        if self.tab == MainTab::Settings && !self.settings.open && want_tab.is_none() {
            want_tab = Some(self.settings_return);
        }

        if let Some(t) = want_tab {
            // 从设置页切走且未保存：按「取消」处理，避免残留未应用的主题与配置
            if cur_tab == MainTab::Settings && t != MainTab::Settings && self.settings.open {
                self.settings.cancel(ctx);
            }
            if t == MainTab::Settings && cur_tab != MainTab::Settings {
                self.settings_return = cur_tab;
                self.settings.open();
            }
            if self.tab != t {
                self.tab = t;
                // 切回商店时刷新本地数据（安装记录 / 收藏）
                if t == MainTab::Komi {
                    self.store.komi_file = komi::load();
                }
                if t == MainTab::Local {
                    // 切到本机软件页直接展示磁盘缓存，由页面在后台异步刷新，不再阻塞 UI 线程扫描
                }
                if t == MainTab::Yunx {
                    self.yunx.check_clipboard();
                }
            }
        }
        if !store_actions.is_empty() {
            self.store_dispatch(ctx, store_actions);
        }
        for act in yunx_actions {
            match act {
                crate::yunx::YunxAction::Submit(job) => {
                    self.submit_yunx_job(ctx, job);
                }
                crate::yunx::YunxAction::OpenUrl(u) => {
                    if let Err(e) = crate::open_url(&u) {
                        self.store.notice = e;
                    }
                }
            }
        }
        if job_actions.open_downloads_dir {
            if let Err(e) = crate::open_downloads_dir() {
                crate::back_toast(&e);
            }
        }
        if let Some(id) = job_actions.pause {
            if let Some(t) = self.tasks.iter().find(|t| t.id == id) {
                if t.is_running() {
                    t.pause.store(true, Ordering::Relaxed);
                    t.cancel.store(true, Ordering::Relaxed);
                    self.jobs_dirty = true;
                }
            }
        }
        if let Some(id) = job_actions.cancel {
            if let Some(t) = self.tasks.iter().find(|t| t.id == id) {
                if t.is_running() {
                    t.pause.store(false, Ordering::Relaxed);
                    t.cancel.store(true, Ordering::Relaxed);
                    self.jobs_dirty = true;
                }
            }
        }
        if let Some(id) = job_actions.remove {
            self.tasks.retain(|t| t.id != id);
            self.jobs_dirty = true;
        }
        if let Some(id) = job_actions.open {
            let target = self.tasks.iter().find(|t| t.id == id).and_then(|t| {
                let st = t.result.lock().unwrap().clone();
                let name = t
                    .dest
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| t.label.clone());
                match st {
                    TaskResult::Done { uri, .. } => Some((uri, t.dest.clone(), name)),
                    _ => None,
                }
            });
            if let Some((uri, dest, name)) = target {
                let res = match uri {
                    Some(u) if !u.is_empty() => crate::open_downloaded_uri(&u, &name),
                    _ if dest.is_file() => crate::open_preview_file(&dest, &name),
                    _ => Err("文件已不在设备上".into()),
                };
                if let Err(e) = res {
                    crate::back_toast(&e);
                }
            }
        }
        if job_actions.open_dir_task.is_some() {
            if let Err(e) = crate::open_downloads_dir() {
                crate::back_toast(&e);
            }
        }
        if let Some(id) = job_actions.resume {
            if let Some(pos) = self.tasks.iter().position(|t| t.id == id) {
                if let Some(resume) = self.tasks[pos].resume.clone() {
                    self.tasks.remove(pos);
                    self.jobs_dirty = true;
                    self.resume_task(ctx, resume);
                }
            }
        }
        if job_actions.pause_all {
            let mut n = 0;
            for t in &self.tasks {
                if t.is_running() {
                    t.pause.store(true, Ordering::Relaxed);
                    t.cancel.store(true, Ordering::Relaxed);
                    n += 1;
                }
            }
            if n > 0 {
                self.jobs_dirty = true;
                crate::back_toast(&format!("正在暂停 {} 个任务", n));
            }
        }
        if job_actions.resume_all {
            let mut ids = Vec::new();
            let mut resumes = Vec::new();
            for t in &self.tasks {
                if matches!(*t.result.lock().unwrap(), TaskResult::Paused(_)) {
                    if let Some(r) = t.resume.clone() {
                        ids.push(t.id);
                        resumes.push(r);
                    }
                }
            }
            if !resumes.is_empty() {
                self.tasks.retain(|t| !ids.contains(&t.id));
                self.jobs_dirty = true;
                for r in resumes {
                    self.resume_task(ctx, r);
                }
            }
        }
        if job_actions.clear_done {
            self.tasks.retain(|t| {
                matches!(
                    *t.result.lock().unwrap(),
                    TaskResult::Running | TaskResult::Paused(_)
                )
            });
            self.jobs_dirty = true;
        }
        self.persist_tasks_if_needed();

        // 有任务在跑、或 YunX 正在解析 / 登录 / 列目录时持续刷新
        let busy = self.yunx.is_busy() || self.tasks.iter().any(|t| t.is_running());
        if busy {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
}

// ---------------------------------------------------------------------------
// 样式与小组件
// ---------------------------------------------------------------------------

fn load_fonts(ctx: &egui::Context) {
    // 强制文字/描边对齐物理像素并收紧形状羽化，避免高分屏上小字发虚
    ctx.tessellation_options_mut(|o| {
        o.round_text_to_pixels = true;
        o.round_line_segments_to_pixels = true;
        o.round_rects_to_pixels = true;
        o.feathering_size_in_pixels = 0.75;
    });
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("noto_sc".to_owned(), Arc::new(egui::FontData::from_static(FONT_SC)));
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "noto_sc".to_owned());
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push("noto_sc".to_owned());
    ctx.set_fonts(fonts);
}

fn install_style(ctx: &egui::Context) {
    let s = crate::settings::active();
    crate::settings::apply_theme(ctx, &s);
}

/// 256×256 RGBA → size×size RGBA（盒式平均 + alpha 加权，与桌面端一致）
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

/// 懒加载并缓存在 egui 临时数据中的 32×32 导航图标纹理
fn nav_texture(ctx: &egui::Context, key: &'static str) -> Option<egui::TextureHandle> {
    let id = egui::Id::new(("armory_nav_tex", key));
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(t);
    }
    let raw: Vec<u8> = match key {
        "local" => downsample_rgba(NAV_ICON_LOCAL_RAW, 256, 32),
        "komi" => NAV_ICON_KOMI.to_vec(),
        "yunx" => NAV_ICON_YUNX.to_vec(),
        "android" => PLAT_ICON_ANDROID.to_vec(),
        "windows" => PLAT_ICON_WINDOWS.to_vec(),
        "macos" => PLAT_ICON_MACOS.to_vec(),
        "linux" => PLAT_ICON_LINUX.to_vec(),
        _ => return None,
    };
    if raw.len() != 32 * 32 * 4 {
        return None;
    }
    let img = egui::ColorImage::from_rgba_unmultiplied([32, 32], &raw);
    let tex = ctx.load_texture(format!("nav_{}", key), img, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    Some(tex)
}

fn paint_texture_icon(ui: &egui::Ui, key: &'static str, center: egui::Pos2, size: f32, tint: Color32) -> bool {
    let Some(tex) = nav_texture(ui.ctx(), key) else {
        return false;
    };
    let rect = egui::Rect::from_center_size(center, Vec2::splat(size));
    ui.painter().image(
        tex.id(),
        rect,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        tint,
    );
    true
}

fn paint_download_icon(p: &egui::Painter, c: egui::Pos2, size: f32, color: Color32) {
    let st = Stroke::new((size * 0.11).max(1.5), color);
    let top = c.y - size * 0.42;
    let mid = c.y + size * 0.08;
    p.line_segment([egui::pos2(c.x, top), egui::pos2(c.x, mid)], st);
    p.add(egui::Shape::line(
        vec![
            egui::pos2(c.x - size * 0.22, mid - size * 0.18),
            egui::pos2(c.x, mid),
            egui::pos2(c.x + size * 0.22, mid - size * 0.18),
        ],
        st,
    ));
    let y0 = c.y + size * 0.02;
    let y1 = c.y + size * 0.36;
    let l = c.x - size * 0.36;
    let r = c.x + size * 0.36;
    p.add(egui::Shape::line(
        vec![
            egui::pos2(l, y0),
            egui::pos2(l, y1),
            egui::pos2(r, y1),
            egui::pos2(r, y0),
        ],
        st,
    ));
}

fn paint_account_icon(p: &egui::Painter, c: egui::Pos2, size: f32, color: Color32) {
    let st = Stroke::new((size * 0.11).max(1.5), color);
    p.circle_stroke(egui::pos2(c.x, c.y - size * 0.17), size * 0.19, st);
    let cc = egui::pos2(c.x, c.y + size * 0.38);
    let r = size * 0.33;
    let mut pts = Vec::with_capacity(13);
    for i in 0..=12 {
        let a = std::f32::consts::PI + (i as f32 / 12.0) * std::f32::consts::PI;
        pts.push(egui::pos2(cc.x + r * a.cos(), cc.y + r * a.sin()));
    }
    p.add(egui::Shape::line(pts, st));
}

fn paint_gear_icon(p: &egui::Painter, c: egui::Pos2, size: f32, color: Color32) {
    let w = (size * 0.11).max(1.5);
    let r_in = size * 0.25;
    let r_out = size * 0.44;
    p.circle_stroke(c, r_in, Stroke::new(w, color));
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::FRAC_PI_4;
        let dir = Vec2::new(a.cos(), a.sin());
        p.line_segment(
            [c + dir * r_in, c + dir * r_out],
            Stroke::new(w * 1.15, color),
        );
    }
}

/// 绘制导航图标：应用图标直接使用桌面端共享纹理，其余为矢量线条
pub(crate) fn draw_nav_icon(ui: &egui::Ui, icon: NavIcon, center: egui::Pos2, size: f32, color: Color32) {
    let p = ui.painter();
    match icon {
        NavIcon::Local => {
            paint_texture_icon(ui, "local", center, size, Color32::WHITE);
        }
        NavIcon::Komi => {
            paint_texture_icon(ui, "komi", center, size, Color32::WHITE);
        }
        NavIcon::Yunx => {
            paint_texture_icon(ui, "yunx", center, size, Color32::WHITE);
        }
        NavIcon::Settings => paint_gear_icon(p, center, size, color),
        NavIcon::Download => paint_download_icon(p, center, size, color),
        NavIcon::Account => paint_account_icon(p, center, size, color),
    }
}

/// 自动 / 手动检查到新版本且高于当前版本时返回新版本号（设置页签显示角标）
fn newer_update_version(settings: &crate::settings::SettingsUi) -> Option<String> {
    match &settings.update_result {
        Some(Ok(info)) if crate::selfupdate::is_newer(&info.version, crate::VERSION) => {
            Some(info.version.clone())
        }
        _ => None,
    }
}

/// 底部大页签项：图标在上、文字在下，选中项使用柔和圆角底块 + 加粗文字
/// 底部悬浮 Dock 项（窄屏主工作区页签）：选中为强调色实心胶囊，未选中图标+文字弱化
fn dock_btn(
    ui: &mut egui::Ui,
    icon: NavIcon,
    title: &str,
    selected: bool,
    width: f32,
    dot: bool,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 56.0), egui::Sense::click());
    let p = ui.painter();
    let r = CornerRadius::same(26);
    if selected {
        p.rect_filled(rect, r, ACCENT());
    } else if resp.hovered() {
        p.rect_filled(rect, r, TRACK());
    }
    let color = if selected { ACCENT_TEXT() } else { MUTED() };
    let icon_sz = 20.0;
    // 大字体 / 窄屏下自动缩小字号，保证四个页签文字完整不挤压
    let max_text_w = (width - 12.0).max(30.0);
    let mut font_size = 11.2_f32;
    let mut text_w = measure_text(ui, title, font_size);
    if text_w > max_text_w && text_w > 0.0 {
        font_size = (font_size * max_text_w / text_w).max(9.0);
        text_w = measure_text(ui, title, font_size);
    }
    let _ = text_w;
    let icon_center = egui::pos2(rect.center().x, rect.top() + 19.0);
    draw_nav_icon(ui, icon, icon_center, icon_sz, color);
    if dot {
        let c = egui::pos2(icon_center.x + icon_sz / 2.0, icon_center.y - icon_sz / 2.0);
        p.circle_filled(c, 3.3, WARN());
        p.circle_stroke(c, 3.3, Stroke::new(1.3_f32, if selected { ACCENT() } else { CARD() }));
    }
    let g = ui.fonts(|f| {
        f.layout_no_wrap(
            title.to_string(),
            egui::FontId::proportional(font_size),
            color,
        )
    });
    let pos = egui::pos2(
        rect.center().x - g.size().x / 2.0,
        rect.top() + 39.0 - g.size().y / 2.0,
    );
    p.galley(pos, g, color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// 宽屏左侧导航栏项（Material Navigation Rail）：整项可点，选中项浅底 + 左侧短竖条
fn nav_rail_btn(ui: &mut egui::Ui, title: &str, selected: bool) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 48.0), egui::Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(10), ACCENT_BG());
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(10), TRACK());
    }
    let color = if selected { TEXT() } else { BODY() };
    let font = egui::FontId::proportional(12.5);
    // 长英文名允许按词折成两行（Komi Store），其它单行居中
    let galley = ui.fonts(|f| {
        f.layout(
            title.to_string(),
            font,
            color,
            (w - 8.0).max(30.0),
        )
    });
    let pos = rect.center() - galley.size() / 2.0;
    p.galley(pos, galley, color);
    if selected {
        let bar = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 6.0, rect.center().y - 10.0),
            Vec2::new(2.5, 20.0),
        );
        p.rect_filled(bar, CornerRadius::same(2), ACCENT());
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// 宽屏左侧栏分组标题（对应桌面端侧栏小标题）
pub(crate) fn sidebar_section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(title).size(11.0).color(MUTED()));
    ui.add_space(2.0);
}

/// 宽屏左侧栏导航项：整行可点、左对齐、选中浅底 + 左侧短竖条（接近 Windows 侧栏行）
pub(crate) fn sidebar_item(ui: &mut egui::Ui, title: &str, selected: bool) -> bool {
    sidebar_item_impl(ui, None, title, selected)
}

/// 带图标的宽屏侧栏项（YunX 解析下载 / 账号等）
pub(crate) fn sidebar_item_icon(ui: &mut egui::Ui, icon: NavIcon, title: &str, selected: bool) -> bool {
    sidebar_item_impl(ui, Some(icon), title, selected)
}

fn sidebar_item_impl(ui: &mut egui::Ui, icon: Option<NavIcon>, title: &str, selected: bool) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), egui::Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(7), ACCENT_BG());
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(7), TRACK());
    }
    let color = if selected { TEXT() } else { BODY() };
    let galley = ui.fonts(|f| {
        f.layout_no_wrap(
            title.to_string(),
            egui::FontId::proportional(12.5),
            color,
        )
    });
    let icon_sz = 14.0;
    let icon_gap = 6.0;
    let text_x = if let Some(ic) = icon {
        draw_nav_icon(ui, ic, egui::pos2(rect.left() + 14.0 + icon_sz / 2.0, rect.center().y), icon_sz, color);
        rect.left() + 14.0 + icon_sz + icon_gap
    } else {
        rect.left() + 14.0
    };
    let pos = egui::pos2(text_x, rect.center().y - galley.size().y / 2.0);
    p.galley(pos, galley, color);
    if selected {
        let bar = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 4.0, rect.center().y - 8.0),
            Vec2::new(2.5, 16.0),
        );
        p.rect_filled(bar, CornerRadius::same(2), ACCENT());
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// 宽屏顶栏工作区页签：应用图标 + 文字 + 选中底部短下划线，与 Windows 桌面端一致
fn workspace_tab_btn(ui: &mut egui::Ui, icon: NavIcon, title: &str, selected: bool) -> bool {
    let color = if selected { TEXT() } else { BODY() };
    let galley = ui.fonts(|f| {
        f.layout(
            title.to_string(),
            egui::FontId::proportional(13.5),
            color,
            f32::INFINITY,
        )
    });
    let icon_sz = 16.0;
    let icon_gap = 5.0;
    let size = Vec2::new((galley.size().x + icon_sz + icon_gap + 20.0).ceil(), 34.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(8), TRACK());
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(8), CARD());
    }
    let content_w = icon_sz + icon_gap + galley.size().x;
    let x0 = rect.center().x - content_w / 2.0;
    let cy = rect.center().y - 1.0;
    draw_nav_icon(ui, icon, egui::pos2(x0 + icon_sz / 2.0, cy), icon_sz, color);
    p.galley(
        egui::pos2(x0 + icon_sz + icon_gap, cy - galley.size().y / 2.0),
        galley,
        color,
    );
    if selected {
        let line = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 9.0, rect.bottom() - 3.0),
            Vec2::new(rect.width() - 18.0, 2.0),
        );
        p.rect_filled(line, CornerRadius::same(1), ACCENT());
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// 胶囊页签：选中黑底白字（深色主题自动反转），未选中白底细描边
pub(crate) fn pill_tab(ui: &mut egui::Ui, selected: bool, title: &str) -> bool {
    let font = egui::FontId::new(12.0, FontFamily::Proportional);
    let text_w = ui.fonts(|f| {
        f.layout_no_wrap(title.to_string(), font.clone(), BODY()).size().x
    });
    let w = (text_w + 22.0).max(46.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), egui::Sense::click());
    let p = ui.painter();
    let r = CornerRadius::same(17);
    if selected {
        p.rect_filled(rect, r, ACCENT());
    } else {
        let fill = if resp.hovered() { TRACK() } else { CARD() };
        p.rect_filled(rect, r, fill);
        p.rect_stroke(
            rect,
            r,
            Stroke::new(1.0_f32, BORDER()),
            egui::StrokeKind::Inside,
        );
    }
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        title,
        font,
        if selected { ACCENT_TEXT() } else { BODY() },
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// 单行横向胶囊页签条：不换行、隐藏滚动条
pub(crate) fn pill_tab_scroll(
    ui: &mut egui::Ui,
    id: &str,
    items: &[(String, bool)],
) -> Option<usize> {
    let mut clicked = None;
    ui.push_id(id, |ui| {
        egui::ScrollArea::horizontal()
            .id_salt((id, "pill_tabs"))
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (i, (label, sel)) in items.iter().enumerate() {
                        if pill_tab(ui, *sel, label) {
                            clicked = Some(i);
                        }
                    }
                });
            });
    });
    clicked
}

/// 筛选 chip 行：自动换行排布，避免横向滚动在屏幕右缘把文字截成半个字
pub(crate) fn chip_scroll_row(ui: &mut egui::Ui, items: &[(String, bool)], id: &str) -> Option<usize> {
    ui.push_id(id, |ui| {
        let avail = ui.available_width();
        chip_flow(ui, items, avail)
    })
    .inner
}

/// 模态弹窗半透明遮罩：拦截背景点击并压暗，返回遮罩本身是否被点击（点击空白关闭）
/// 居中且高度随内容自适应的弹窗（egui Window 默认 420 高会让短弹窗出现大片空白）
pub(crate) fn centered_modal(
    ctx: &egui::Context,
    id: &str,
    frame: egui::Frame,
    add: impl FnOnce(&mut egui::Ui),
) {
    egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            frame.show(ui, |ui| add(ui));
        });
}

pub(crate) fn modal_backdrop(ctx: &egui::Context, id: &str, on_top_of_window: bool) -> bool {
    let rect = ctx.screen_rect();
    let order = if on_top_of_window { egui::Order::Foreground } else { egui::Order::Middle };
    let mut clicked = false;
    egui::Area::new(egui::Id::new(id))
        .order(order)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(rect.size(), egui::Sense::click());
            let alpha = if crate::theme::current().dark { 150 } else { 80 };
            ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(alpha));
            if resp.clicked() {
                clicked = true;
            }
        });
    clicked
}

pub(crate) fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let frame = egui::Frame::new()
        .fill(CARD())
        .stroke(Stroke::new(1.0_f32, BORDER()))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(14));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

pub(crate) fn progress_bar(ui: &mut egui::Ui, frac: f32, width: f32) {
    progress_bar_colored(ui, frac, width, ACCENT());
}

pub(crate) fn progress_bar_colored(ui: &mut egui::Ui, frac: f32, width: f32, color: Color32) {
    let h = 6.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, h), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(3), TRACK());
    let w = rect.width() * frac.clamp(0.0, 1.0);
    if w > 0.5 {
        let r = egui::Rect::from_min_size(rect.min, Vec2::new(w, rect.height()));
        painter.rect_filled(r, CornerRadius::same(3), color);
    }
}

fn fmt_eta(sec: u64) -> String {
    if sec >= 3600 {
        format!("{}:{:02}:{:02}", sec / 3600, (sec % 3600) / 60, sec % 60)
    } else {
        format!("{}:{:02}", sec / 60, sec % 60)
    }
}

/// 任务队列面板内容（桌面端右侧抽屉 / 窄屏底部抽屉共用）：标题、状态徽标、全局操作与任务列表
fn jobs_panel_ui(
    ui: &mut egui::Ui,
    tasks: &[DownloadTask],
    concurrency: usize,
    threads: usize,
    jobs_open: &mut bool,
    acts: &mut JobsActions,
    max_scroll: f32,
) {
    let running = tasks
        .iter()
        .filter(|t| matches!(*t.result.lock().unwrap(), TaskResult::Running))
        .count();
    let paused = tasks
        .iter()
        .filter(|t| matches!(*t.result.lock().unwrap(), TaskResult::Paused(_)))
        .count();
    let finished = tasks
        .iter()
        .filter(|t| {
            matches!(
                *t.result.lock().unwrap(),
                TaskResult::Done { .. } | TaskResult::Failed(_) | TaskResult::Cancelled
            )
        })
        .count();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(RichText::new("任务队列").size(15.0).strong().color(TEXT()));
        if running > 0 {
            pill(ui, &format!("{} 进行中", running), ACCENT_BG(), ACCENT());
        }
        if paused > 0 {
            pill(ui, &format!("{} 已暂停", paused), WARN_BG(), WARN());
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if small_btn(ui, "收起", 2) {
                *jobs_open = false;
            }
        });
    });
    ui.add_space(1.0);
    ui.label(
        RichText::new(format!("并发上限 {} · 下载线程 {}", concurrency, threads))
            .size(11.0)
            .color(MUTED()),
    );
    ui.add_space(4.0);

    // 全局操作：打开下载目录 / 全部暂停 / 全部开始 / 清空已完成（窄屏 2×2 铺满，宽屏同排等分）
    let avail = ui.available_width();
    let gap = 6.0;
    let single_row = avail >= 332.0;
    let per_row = if single_row { 4.0 } else { 2.0 };
    let bw = ((avail - gap * (per_row - 1.0)) / per_row).floor().max(56.0);
    let mut draw_global = |ui: &mut egui::Ui, label: &str, enabled: bool, slot: u8| {
        ui.add_enabled_ui(enabled, |ui| {
            if small_btn_w(ui, label, 0, bw) {
                match slot {
                    0 => acts.open_downloads_dir = true,
                    1 => acts.pause_all = true,
                    2 => acts.resume_all = true,
                    3 => acts.clear_done = true,
                    _ => {}
                }
            }
        });
    };
    if single_row {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            draw_global(ui, "打开下载目录", true, 0);
            draw_global(ui, "全部暂停", running > 0, 1);
            draw_global(ui, "全部开始", paused > 0, 2);
            draw_global(ui, "清空已完成", finished > 0, 3);
        });
    } else {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            draw_global(ui, "打开下载目录", true, 0);
            draw_global(ui, "清空已完成", finished > 0, 3);
        });
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            draw_global(ui, "全部暂停", running > 0, 1);
            draw_global(ui, "全部开始", paused > 0, 2);
        });
    }
    ui.add_space(6.0);

    if tasks.is_empty() {
        ui.add_space(14.0);
        ui.label(RichText::new("暂无任务").size(12.5).color(MUTED()));
        return;
    }
    let old_sp = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing.y = 6.0;
    egui::ScrollArea::vertical()
        .id_salt("jobs_scroll")
        .max_height(max_scroll.min(ui.available_height()).max(60.0))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            task_list_ui(ui, tasks, acts);
        });
    ui.spacing_mut().item_spacing = old_sp;
}

/// 任务日志列表（底部/侧边抽屉）：固定结构——① 标题 + 右上角状态 ② 进度 / 结果信息 ③ 等宽按钮撑满整行
fn task_list_ui(ui: &mut egui::Ui, tasks: &[DownloadTask], acts: &mut JobsActions) {
    for t in tasks.iter() {
        let st = t.result.lock().unwrap().clone();
        let (dot, badge, badge_col) = match &st {
            TaskResult::Running => {
                let total = t.prog.total.load(Ordering::Relaxed);
                let pausing = t.pause.load(Ordering::Relaxed);
                let text = if pausing {
                    "暂停中…".to_string()
                } else if total > 0 {
                    format!("下载中 {}%", t.prog.percent())
                } else {
                    "进行中".to_string()
                };
                (ACCENT(), text, ACCENT())
            }
            TaskResult::Paused(_) => {
                let total = t.prog.total.load(Ordering::Relaxed);
                let text = if total > 0 {
                    format!("已暂停 {}%", t.prog.percent())
                } else {
                    "已暂停".to_string()
                };
                (WARN(), text, WARN())
            }
            TaskResult::Done { .. } => (OK(), "已完成".to_string(), OK()),
            TaskResult::Failed(_) => (DANGER(), "失败".to_string(), DANGER()),
            TaskResult::Cancelled => (MUTED(), "已取消".to_string(), MUTED()),
        };
        let frame = egui::Frame::new()
            .fill(CARD())
            .stroke(Stroke::new(1.0_f32, BORDER()))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(11, 9));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            // 第一行：状态圆点 + 标题 + 右上角状态
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(9.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, dot);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(&badge).size(12.0).strong().color(badge_col));
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&t.label).size(13.5).strong().color(TEXT()))
                                .truncate(),
                        );
                    });
                });
            });
            // 第二行区域：进度条与进度/结果信息（完成态不显示进度条）
            ui.add_space(3.0);
            match &st {
                TaskResult::Running => {
                    let total = t.prog.total.load(Ordering::Relaxed);
                    let done = t.prog.done.load(Ordering::Relaxed);
                    progress_bar_colored(ui, t.prog.fraction(), ui.available_width(), ACCENT());
                    ui.add_space(3.0);
                    let mut parts = Vec::new();
                    if total > 0 {
                        parts.push(format!(
                            "{} / {}",
                            util::fmt_bytes(done.min(total)),
                            util::fmt_bytes(total)
                        ));
                    } else if done > 0 {
                        parts.push(util::fmt_bytes(done));
                    }
                    let sp = t.prog.speed();
                    if sp >= 1.0 {
                        parts.push(util::fmt_speed(sp));
                    }
                    if let Some(sec) = t.prog.eta_secs() {
                        if sec > 0 {
                            parts.push(format!("剩余 {}", fmt_eta(sec)));
                        }
                    }
                    if parts.is_empty() {
                        let m = t.prog.msg();
                        parts.push(if m.is_empty() { "准备下载…".into() } else { m });
                    }
                    ui.add(
                        egui::Label::new(RichText::new(parts.join(" · ")).size(10.5).color(BODY()))
                            .truncate(),
                    );
                }
                TaskResult::Paused(msg) => {
                    let total = t.prog.total.load(Ordering::Relaxed);
                    let done = t.prog.done.load(Ordering::Relaxed);
                    if total > 0 {
                        progress_bar_colored(ui, t.prog.fraction(), ui.available_width(), WARN());
                        ui.add_space(3.0);
                        let detail = format!(
                            "{} / {}",
                            util::fmt_bytes(done.min(total)),
                            util::fmt_bytes(total)
                        );
                        ui.add(egui::Label::new(RichText::new(detail).size(10.5).color(BODY())).truncate());
                    } else {
                        let detail = if msg.is_empty() || msg == "已暂停" {
                            "点击「继续」从断点恢复".to_string()
                        } else {
                            msg.clone()
                        };
                        ui.add(
                            egui::Label::new(RichText::new(detail).size(10.5).color(BODY())).truncate(),
                        );
                    }
                }
                TaskResult::Done { saved, size, avg_speed, .. } => {
                    let line = match saved {
                        Ok(_) => {
                            if *size > 0 {
                                format!(
                                    "{} · 平均 {}",
                                    util::fmt_bytes(*size),
                                    util::fmt_speed(*avg_speed)
                                )
                            } else {
                                String::new()
                            }
                        }
                        Err(e) => format!("保存失败：{}", e),
                    };
                    if line.is_empty() {
                        ui.allocate_space(Vec2::new(ui.available_width(), 16.0));
                    } else {
                        let col = if saved.is_ok() { BODY() } else { DANGER() };
                        ui.add(egui::Label::new(RichText::new(line).size(10.5).color(col)).truncate());
                    }
                }
                TaskResult::Failed(e) => {
                    ui.add(
                        egui::Label::new(RichText::new(format!("失败：{}", e)).size(10.5).color(DANGER()))
                            .truncate(),
                    );
                }
                TaskResult::Cancelled => {
                    let total = t.prog.total.load(Ordering::Relaxed);
                    let done = t.prog.done.load(Ordering::Relaxed);
                    if total > 0 {
                        progress_bar_colored(ui, t.prog.fraction(), ui.available_width(), MUTED());
                        ui.add_space(3.0);
                        let detail = format!(
                            "{} / {}",
                            util::fmt_bytes(done.min(total)),
                            util::fmt_bytes(total)
                        );
                        ui.add(egui::Label::new(RichText::new(detail).size(10.5).color(BODY())).truncate());
                    } else {
                        ui.allocate_space(Vec2::new(ui.available_width(), 16.0));
                    }
                }
            }
            // 第三行：仅操作按钮，等宽撑满整行（统一白底描边样式）
            ui.add_space(7.0);
            let mut btns: Vec<(&str, u8)> = Vec::new();
            match &st {
                TaskResult::Running => {
                    let pausing = t.pause.load(Ordering::Relaxed);
                    btns.push((if pausing { "暂停中…" } else { "暂停" }, 1));
                    btns.push(("取消", 2));
                }
                TaskResult::Paused(_) => {
                    if t.resume.is_some() {
                        btns.push(("继续", 4));
                    }
                    btns.push(("删除", 3));
                }
                TaskResult::Done { uri, .. } => {
                    let can_open = uri.as_deref().map(|u| !u.is_empty()).unwrap_or(false) || t.dest.is_file();
                    if can_open {
                        btns.push(("打开", 6));
                    }
                    btns.push(("目录", 5));
                    btns.push(("删除", 3));
                }
                TaskResult::Failed(_) | TaskResult::Cancelled => {
                    if t.resume.is_some() {
                        btns.push(("重试", 4));
                    }
                    btns.push(("删除", 3));
                }
            }
            if !btns.is_empty() {
                let n = btns.len() as f32;
                let gap = 6.0;
                let bw = ((ui.available_width() - gap * (n - 1.0)) / n).floor().max(40.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (label, code) in btns {
                        let enabled = !(code == 1 && t.pause.load(Ordering::Relaxed));
                        ui.add_enabled_ui(enabled, |ui| {
                            if small_btn_w(ui, label, 0, bw) {
                                match code {
                                    1 => acts.pause = Some(t.id),
                                    2 => acts.cancel = Some(t.id),
                                    3 => acts.remove = Some(t.id),
                                    4 => acts.resume = Some(t.id),
                                    5 => acts.open_dir_task = Some(t.id),
                                    6 => acts.open = Some(t.id),
                                    _ => {}
                                }
                            }
                        });
                    }
                });
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Komi Store 页面（结构 / 文案对齐桌面端 crates/desktop/src/ui.rs，仅改为竖屏自适应）
// ---------------------------------------------------------------------------

// 语义色统一由 crate::theme 的全局调色板提供（见文件顶部 re-export）

pub(crate) fn pill(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    let tw = measure_text(ui, text, 11.0);
    let w = (tw + 15.0).ceil();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 21.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(11.0),
        fg,
    );
}

/// 侧栏筛选项 → 竖屏横向小按钮
fn chip_btn(ui: &mut egui::Ui, label: &str, selected: bool) -> bool {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = Vec2::new(6.0, 6.0);
        let b = egui::Button::new(
            RichText::new(label).size(11.5).color(if selected { ACCENT_TEXT() } else { BODY() }),
        )
        .wrap_mode(egui::TextWrapMode::Extend)
        .fill(if selected { ACCENT() } else { CARD() })
        .stroke(if selected {
            Stroke::new(1.0_f32, ACCENT())
        } else {
            Stroke::new(1.0_f32, BORDER())
        })
        .corner_radius(CornerRadius::same(6));
        ui.add(b).clicked()
    })
    .inner
}

/// 小按钮：kind 0 = 白底描边（Soft），1 = 主按钮（黑底白字 / 深色反转），2 = 无边框（Ghost）
pub(crate) fn small_btn(ui: &mut egui::Ui, label: &str, kind: u8) -> bool {
    let w = btn_fit_width(ui, label, kind);
    small_btn_w(ui, label, kind, w)
}

/// 指定宽度的小按钮（用于卡片操作区，避免宽度估算偏差导致换行或文字挤压）
pub(crate) fn small_btn_w(ui: &mut egui::Ui, label: &str, kind: u8, width: f32) -> bool {
    ui.scope(|ui| {
        let padx = if kind == 2 { 8.0 } else { 10.0 };
        ui.spacing_mut().button_padding = Vec2::new(padx, 6.0);
        let b = match kind {
            1 => egui::Button::new(RichText::new(label).size(12.5).color(ACCENT_TEXT()).strong())
                .fill(ACCENT())
                .stroke(Stroke::NONE),
            2 => egui::Button::new(RichText::new(label).size(12.5).color(BODY()))
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE),
            _ => egui::Button::new(RichText::new(label).size(12.5).color(TEXT()))
                .fill(CARD())
                .stroke(Stroke::new(1.0_f32, BORDER())),
        }
        .wrap_mode(egui::TextWrapMode::Extend)
        .corner_radius(CornerRadius::same(6))
        .min_size(Vec2::new(width, 34.0));
        ui.add(b).clicked()
    })
    .inner
}

/// 按钮实际宽度（与 small_btn_w 的内边距匹配）
pub(crate) fn btn_fit_width(ui: &egui::Ui, label: &str, kind: u8) -> f32 {
    let padx = if kind == 2 { 8.0 } else { 10.0 };
    (measure_text(ui, label, 12.5) + padx * 2.0 + 2.0).ceil()
}

/// 紧凑按钮宽度（12pt 字号 + 自定义水平内边距；用于卡片六键同排）
pub(crate) fn compact_btn_width(ui: &egui::Ui, label: &str, padx: f32) -> f32 {
    (measure_text(ui, label, 12.0) + padx * 2.0 + 1.0).ceil()
}

/// 卡片操作区紧凑按钮：12pt 字号、32pt 高，与 compact_btn_width 配套，保证长按钮行同排不折行
pub(crate) fn compact_btn(ui: &mut egui::Ui, label: &str, kind: u8, width: f32, padx: f32) -> bool {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = Vec2::new(padx, 5.0);
        let b = match kind {
            1 => egui::Button::new(RichText::new(label).size(12.0).color(ACCENT_TEXT()).strong())
                .fill(ACCENT())
                .stroke(Stroke::NONE),
            2 => egui::Button::new(RichText::new(label).size(12.0).color(BODY()))
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE),
            _ => egui::Button::new(RichText::new(label).size(12.0).color(TEXT()))
                .fill(CARD())
                .stroke(Stroke::new(1.0_f32, BORDER())),
        }
        .wrap_mode(egui::TextWrapMode::Extend)
        .corner_radius(CornerRadius::same(6))
        .min_size(Vec2::new(width, 32.0));
        ui.add(b).clicked()
    })
    .inner
}

pub(crate) fn measure_text(ui: &egui::Ui, text: &str, size: f32) -> f32 {
    ui.fonts(|f| {
        f.layout(
            text.to_string(),
            egui::FontId::proportional(size),
            TEXT(),
            f32::INFINITY,
        )
        .size()
        .x
    })
}

pub(crate) fn btn_width(ui: &egui::Ui, label: &str) -> f32 {
    measure_text(ui, label, 12.5) + 26.0
}

/// 手动换行排布：按每个控件的预估宽度分行（egui 自带 wrap 会把最后一个按钮压窄而不是换行）
pub(crate) fn flow_row(
    ui: &mut egui::Ui,
    avail: f32,
    widths: &[f32],
    gap: f32,
    mut draw: impl FnMut(&mut egui::Ui, usize),
) {
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    let mut used = 0.0f32;
    for (i, w) in widths.iter().enumerate() {
        let add = if cur.is_empty() { *w } else { gap + *w };
        if !cur.is_empty() && used + add > avail {
            rows.push(std::mem::take(&mut cur));
            cur.push(i);
            used = *w;
        } else {
            cur.push(i);
            used += add;
        }
    }
    if !cur.is_empty() {
        rows.push(cur);
    }
    for row in rows {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for &i in &row {
                draw(ui, i);
            }
        });
    }
}

/// 一排可换行的 chip，返回被点击项的索引
pub(crate) fn chip_flow(ui: &mut egui::Ui, items: &[(String, bool)], avail: f32) -> Option<usize> {
    let widths: Vec<f32> = items
        .iter()
        .map(|(t, _)| measure_text(ui, t, 11.5) + 16.0)
        .collect();
    let mut clicked = None;
    flow_row(ui, avail, &widths, 5.0, |ui, i| {
        let (t, sel) = &items[i];
        if chip_btn(ui, t, *sel) {
            clicked = Some(i);
        }
    });
    clicked
}

/// 带图标的可换行 chip 行（YunX 解析下载 / 账号等）
pub(crate) fn chip_flow_icons(ui: &mut egui::Ui, items: &[(String, NavIcon, bool)], avail: f32) -> Option<usize> {
    let widths: Vec<f32> = items
        .iter()
        .map(|(t, _, _)| measure_text(ui, t, 11.5) + 16.0 + 18.0)
        .collect();
    let mut clicked = None;
    flow_row(ui, avail, &widths, 5.0, |ui, i| {
        let (t, icon, sel) = &items[i];
        if chip_btn_icon(ui, *icon, t, *sel) {
            clicked = Some(i);
        }
    });
    clicked
}

fn chip_btn_icon(ui: &mut egui::Ui, icon: NavIcon, label: &str, selected: bool) -> bool {
    let tw = measure_text(ui, label, 11.5);
    let w = (tw + 16.0 + 18.0).ceil();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), egui::Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(6), if selected { ACCENT() } else { CARD() });
    if !selected {
        p.rect_stroke(
            rect.shrink(0.5),
            CornerRadius::same(6),
            Stroke::new(1.0_f32, BORDER()),
            egui::StrokeKind::Inside,
        );
    }
    let color = if selected { ACCENT_TEXT() } else { BODY() };
    draw_nav_icon(ui, icon, egui::pos2(rect.left() + 10.0 + 7.0, rect.center().y), 14.0, color);
    let galley = ui.fonts(|f| {
        f.layout_no_wrap(label.to_string(), egui::FontId::proportional(11.5), color)
    });
    p.galley(
        egui::pos2(rect.left() + 10.0 + 14.0 + 4.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// 胶囊筛选 chip：选中为实心强调色，未选中白底细描边（用于单行横向筛选栏 / 底部筛选面板）
pub(crate) fn chip_pill(ui: &mut egui::Ui, label: &str, selected: bool) -> bool {
    let tw = measure_text(ui, label, 12.0);
    let w = (tw + 28.0).max(44.0).ceil();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), egui::Sense::click());
    let p = ui.painter();
    let r = CornerRadius::same(17);
    if selected {
        p.rect_filled(rect, r, ACCENT());
    } else {
        p.rect_filled(rect, r, if resp.hovered() { TRACK() } else { CARD() });
        p.rect_stroke(
            rect,
            r,
            Stroke::new(1.0_f32, BORDER()),
            egui::StrokeKind::Inside,
        );
    }
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(12.0),
        if selected { ACCENT_TEXT() } else { BODY() },
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// 单行横向可滚动胶囊筛选栏（不换行、隐藏滚动条）
pub(crate) fn chip_pill_scroll(ui: &mut egui::Ui, id: &str, items: &[(String, bool)]) -> Option<usize> {
    let mut clicked = None;
    ui.push_id(id, |ui| {
        egui::ScrollArea::horizontal()
            .id_salt((id, "chip_pills"))
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (i, (label, sel)) in items.iter().enumerate() {
                        if chip_pill(ui, label, *sel) {
                            clicked = Some(i);
                        }
                    }
                });
            });
    });
    clicked
}

/// 可换行的胶囊筛选 chip（筛选面板内的选项）
pub(crate) fn chip_pill_flow(ui: &mut egui::Ui, items: &[(String, bool)], avail: f32) -> Option<usize> {
    let widths: Vec<f32> = items
        .iter()
        .map(|(t, _)| (measure_text(ui, t, 12.0) + 28.0).max(44.0).ceil())
        .collect();
    let mut clicked = None;
    flow_row(ui, avail, &widths, 6.0, |ui, i| {
        let (t, sel) = &items[i];
        if chip_pill(ui, t, *sel) {
            clicked = Some(i);
        }
    });
    clicked
}

/// 下划线页签条（单行横向滚动，顶部发丝分隔线）：选中文字加粗提亮 + 底部 2.5pt 指示条
pub(crate) fn underline_tab_rail(ui: &mut egui::Ui, id: &str, items: &[(String, bool)]) -> Option<usize> {
    let mut clicked = None;
    ui.push_id(id, |ui| {
        let (line_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter().rect_filled(line_rect, 0.0, BORDER());
        egui::ScrollArea::horizontal()
            .id_salt((id, "underline_tabs"))
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (i, (label, sel)) in items.iter().enumerate() {
                        let fs = if *sel { 14.0 } else { 13.5 };
                        let tw = measure_text(ui, label, fs);
                        let w = (tw + 22.0).ceil();
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 38.0), egui::Sense::click());
                        let p = ui.painter();
                        let color = if *sel { TEXT() } else { MUTED() };
                        p.text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            label,
                            egui::FontId::proportional(fs),
                            color,
                        );
                        if *sel {
                            let bar = egui::Rect::from_min_size(
                                egui::pos2(rect.center().x - tw / 2.0, rect.bottom() - 3.0),
                                Vec2::new(tw, 2.5),
                            );
                            p.rect_filled(bar, CornerRadius::same(1), ACCENT());
                        }
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            clicked = Some(i);
                        }
                    }
                });
            });
    });
    clicked
}

/// 胶囊按钮：主操作实心强调色（黑底白字，深色主题自动反转），次操作描边幽灵
pub(crate) fn pill_btn(ui: &mut egui::Ui, label: &str, primary: bool) -> bool {
    let tw = measure_text(ui, label, 13.0);
    let w = (tw + 34.0).max(64.0).ceil();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 40.0), egui::Sense::click());
    let p = ui.painter();
    let r = CornerRadius::same(20);
    if primary {
        p.rect_filled(rect, r, if resp.hovered() { ACCENT_HOVER() } else { ACCENT() });
        p.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(13.0),
            ACCENT_TEXT(),
        );
    } else {
        if resp.hovered() {
            p.rect_filled(rect, r, TRACK());
        }
        p.rect_stroke(rect, r, Stroke::new(1.0_f32, BORDER()), egui::StrokeKind::Inside);
        p.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(13.0),
            BODY(),
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// 强调卡片（大圆角、宽内边距）：用于页面主输入区等核心区域
pub(crate) fn hero_card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD())
        .stroke(Stroke::new(1.0_f32, BORDER()))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn group_label(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).size(11.5).color(MUTED()));
}

pub(crate) fn shorten_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let t: String = s.chars().take(n).collect();
        format!("{}…", t)
    }
}

/// 本地时间 "YYYY-MM-DD HH:MM"（UTC+8）
pub(crate) fn fmt_local_time(secs: u64) -> String {
    let t = secs + 8 * 3600;
    let days = (t / 86400) as i64;
    let rem = t % 86400;
    // Howard Hinnant civil_from_days
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", y, m, d, rem / 3600, (rem % 3600) / 60)
}

/// 把 `[文字](链接)` 转成 `文字 (链接)`，避免纯文本预览里残留 Markdown 链接语法
fn md_links_to_text(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('[') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        if let Some(b) = after.find("](") {
            let label = &after[..b];
            let after2 = &after[b + 2..];
            if let Some(c) = after2.find(')') {
                let url = &after2[..c];
                out.push_str(label);
                if label.is_empty() && !url.is_empty() {
                    out.push_str(url);
                }
                rest = &after2[c + 1..];
                continue;
            }
        }
        out.push('[');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// 简易 Markdown 预览：去代码围栏 / 标题符号 / 粗体星号 / 行内代码，限制长度
fn plain_md(md: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_code = false;
    for line in md.lines() {
        let l = line.trim_end();
        if l.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        let t = l.trim();
        if t.is_empty() {
            if !out.last().map_or(true, |s: &String| s.is_empty()) {
                out.push(String::new());
            }
            continue;
        }
        if in_code {
            out.push(format!("    {}", l));
            continue;
        }
        let s = t.trim_start_matches('#').trim();
        let s = s.trim_start_matches('>').trim();
        let s = s
            .replace("**", "")
            .replace("__", "")
            .replace('`', "")
            .replace("![", "[");
        out.push(md_links_to_text(&s));
    }
    let s = out.join("\n").trim().to_string();
    if s.chars().count() > 6000 {
        let t: String = s.chars().take(6000).collect();
        format!("{}\n…", t)
    } else {
        s
    }
}

pub(crate) fn letter_chip(ui: &mut egui::Ui, name: &str, size: f32) {
    let ch: String = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same((size * 0.22).round() as u8), TRACK());
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        ch,
        egui::FontId::proportional(size * 0.5),
        ACCENT(),
    );
}

/// 警告 / 错误提示框
fn warn_box(ui: &mut egui::Ui, text: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(WARN_BG())
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(text).size(12.0).color(WARN())).wrap());
            add(ui);
        });
}

/// 资产操作按钮行：安装（可安装时）/ 下载 / 复制链接 / 大小
fn asset_buttons(
    ui: &mut egui::Ui,
    a: &komi::Asset,
    install_meta: Option<(String, String, String)>,
    notice: &mut String,
    actions: &mut Vec<StoreAction>,
) {
    if let Some(meta) = install_meta {
        if small_btn(ui, "安装", 1) {
            actions.push(StoreAction::Download {
                name: a.name.clone(),
                url: a.url.clone(),
                meta: Some(meta),
            });
        }
    }
    if small_btn(ui, "下载", 0) {
        actions.push(StoreAction::Download {
            name: a.name.clone(),
            url: a.url.clone(),
            meta: None,
        });
    }
    if small_btn(ui, "复制链接", 2) {
        if a.url.trim().is_empty() {
            *notice = "该资产没有可复制的下载链接".into();
        } else {
            actions.push(StoreAction::CopyUrl {
                name: a.name.clone(),
                url: a.url.clone(),
            });
        }
    }
    if a.size > 0 {
        ui.label(RichText::new(util::fmt_bytes(a.size)).size(11.0).color(MUTED()));
    }
}

/// 文本截断到指定行数以内（超出末尾加省略号），用于固定高度的 Komi 卡片描述槽
fn fit_lines(ui: &egui::Ui, text: &str, size: f32, color: Color32, max_w: f32, max_lines: usize) -> String {
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    let font = egui::FontId::proportional(size);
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

/// Komi 卡片统一固定高度：内边距 24 + 头部 34 + 间距 8 + 描述两行 + 标签行 21
fn komi_card_height(ui: &egui::Ui) -> f32 {
    let lh = ui.fonts(|f| f.row_height(&egui::FontId::proportional(11.5)));
    24.0 + 34.0 + 8.0 + lh * 2.0 + 21.0
}

/// 仓库卡片（komi_card 的竖屏版）：整卡可点进入详情，所有卡片固定高度
/// 返回 (点击打开详情, 点击了「译」按钮, 卡片外框矩形)
fn store_card(
    ui: &mut egui::Ui,
    r: &komi::Repo,
    icon: Option<&egui::TextureHandle>,
    installed: Option<&str>,
    faved: bool,
    translated: Option<&str>,
    tr_busy: bool,
) -> (bool, bool, egui::Rect) {
    let mut tr_rect: Option<egui::Rect> = None;
    let can_tr = translated.is_none()
        && !tr_busy
        && !r.description.trim().is_empty()
        && !has_cjk(&r.description);
    let card_h = komi_card_height(ui);
    let lh115 = ui.fonts(|f| f.row_height(&egui::FontId::proportional(11.5)));
    let desc_h = lh115 * 2.0;
    let resp = egui::Frame::new()
        .fill(CARD())
        .stroke(Stroke::new(1.0_f32, BORDER()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            let inner_w = ui.available_width();
            ui.set_width(inner_w);
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.allocate_ui_with_layout(
                Vec2::new(inner_w, card_h - 24.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(inner_w);
                    ui.set_height(card_h - 24.0);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    // 头部行固定 34 高：图标 + 名称 / 仓库名（单行省略）+ 星标 / 译
                    ui.allocate_ui_with_layout(
                        Vec2::new(inner_w, 34.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_width(inner_w);
                            ui.set_height(34.0);
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if let Some(tex) = icon {
                                ui.add(
                                    egui::Image::new(egui::load::SizedTexture::new(
                                        tex.id(),
                                        Vec2::splat(30.0),
                                    ))
                                    .corner_radius(CornerRadius::same(7)),
                                );
                            } else {
                                letter_chip(ui, &r.name, 30.0);
                            }
                            let tw = (inner_w - 30.0 - 8.0 - 104.0).max(60.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(tw, 34.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(tw);
                                    ui.set_height(34.0);
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&r.name).size(14.0).strong().color(TEXT()),
                                        )
                                        .truncate(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&r.full_name)
                                                .size(11.0)
                                                .monospace()
                                                .color(MUTED()),
                                        )
                                        .truncate(),
                                    );
                                },
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if r.stars > 0 {
                                    pill(ui, &format!("★ {}", komi::fmt_stars(r.stars)), WARN_BG(), WARN());
                                } else {
                                    pill(ui, "内置推荐", ACCENT_BG(), ACCENT());
                                }
                                if tr_busy {
                                    ui.label(RichText::new("翻译中…").size(11.0).color(MUTED()));
                                } else if can_tr {
                                    let lr = ui.add(
                                        egui::Label::new(
                                            RichText::new("译").size(11.5).color(ACCENT()),
                                        )
                                        .sense(egui::Sense::click()),
                                    );
                                    let lr = lr.on_hover_text("把简介翻译为中文（MyMemory）");
                                    tr_rect = Some(lr.rect.expand2(Vec2::new(6.0, 4.0)));
                                }
                            });
                        },
                    );
                    // 描述槽固定两行高，超出截断；无描述显示占位
                    let desc_src = translated.unwrap_or(r.description.as_str());
                    let desc_empty = desc_src.trim().is_empty();
                    let desc_raw = if desc_empty { "（没有描述）" } else { desc_src };
                    let desc_color = if desc_empty { MUTED() } else { BODY() };
                    let desc = fit_lines(ui, desc_raw, 11.5, desc_color, inner_w, 2);
                    ui.allocate_ui_with_layout(
                        Vec2::new(inner_w, desc_h),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(inner_w);
                            ui.set_min_height(desc_h);
                            if !desc.is_empty() {
                                ui.add(
                                    egui::Label::new(RichText::new(desc).size(11.5).color(desc_color))
                                        .wrap(),
                                );
                            }
                        },
                    );
                    // 标签槽固定单行高，只显示宽度放得下的完整标签
                    let mut tags: Vec<(String, Color32, Color32)> = Vec::new();
                    if translated.is_some() {
                        tags.push(("中文".into(), ACCENT_BG(), ACCENT()));
                    }
                    if faved {
                        tags.push(("★ 已收藏".into(), WARN_BG(), WARN()));
                    }
                    if !r.language.is_empty() {
                        tags.push((r.language.clone(), TRACK(), MUTED()));
                    }
                    for t in r.topics.iter().take(3) {
                        tags.push((t.clone(), TRACK(), MUTED()));
                    }
                    if r.topics.len() > 3 {
                        tags.push((format!("+{}", r.topics.len() - 3), TRACK(), MUTED()));
                    }
                    if let Some(v) = installed {
                        tags.push((format!("已装 v{}", v), OK_BG(), OK()));
                    }
                    ui.allocate_ui_with_layout(
                        Vec2::new(inner_w, 21.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_width(inner_w);
                            ui.set_height(21.0);
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let mut used = 0.0f32;
                            for (text, bg, fg) in tags {
                                let w = (measure_text(ui, &text, 11.0) + 15.0).ceil();
                                if used > 0.0 && used + 6.0 + w > inner_w {
                                    break;
                                }
                                pill(ui, &text, bg, fg);
                                used += if used > 0.0 { 6.0 + w } else { w };
                            }
                        },
                    );
                },
            );
        });
    let rect = resp.response.rect;
    let click = ui
        .interact(
            rect,
            ui.id().with(("komi_card", &r.full_name)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if click.clicked() {
        let on_tr = tr_rect
            .zip(ui.ctx().pointer_interact_pos())
            .map(|(rc, p)| rc.contains(p))
            .unwrap_or(false);
        if on_tr {
            (false, true, rect)
        } else {
            (true, false, rect)
        }
    } else {
        (false, false, rect)
    }
}

/// 仓库卡片列表（对应桌面端 komi_repo_grid：宽屏自动多列，窄屏单列）
fn store_cards(
    ui: &mut egui::Ui,
    komi_file: &komi::KomiFile,
    translating: &HashSet<String>,
    repos: &[komi::Repo],
    icons: &HashMap<String, egui::TextureHandle>,
    all_faved: bool,
    actions: &mut Vec<StoreAction>,
) {
    fn draw_one(
        ui: &mut egui::Ui,
        komi_file: &komi::KomiFile,
        translating: &HashSet<String>,
        r: &komi::Repo,
        icons: &HashMap<String, egui::TextureHandle>,
        all_faved: bool,
        actions: &mut Vec<StoreAction>,
    ) -> egui::Rect {
        let installed_ver = komi_file
            .installed
            .iter()
            .find(|x| x.full_name.eq_ignore_ascii_case(&r.full_name))
            .map(|x| x.version.clone());
        let faved = all_faved
            || komi_file
                .favorites
                .iter()
                .any(|f| f.full_name.eq_ignore_ascii_case(&r.full_name));
        let translated = komi_file.translations.get(&r.full_name).map(|s| s.as_str());
        let tr_busy = translating.contains(&format!("desc:{}", r.full_name));
        let owner = r.full_name.split('/').next().unwrap_or("").trim().to_ascii_lowercase();
        let icon = icons.get(&owner);
        let (open, do_tr, rect) = store_card(
            ui,
            r,
            icon,
            installed_ver.as_deref(),
            faved,
            translated,
            tr_busy,
        );
        if do_tr {
            actions.push(StoreAction::Translate {
                kind: 0,
                key: r.full_name.clone(),
                text: r.description.clone(),
            });
        } else if open {
            actions.push(StoreAction::Open(r.clone()));
        }
        rect
    }
    let avail = ui.available_width();
    let cols: usize = if avail >= 1020.0 {
        3
    } else if avail >= 620.0 {
        2
    } else {
        1
    };
    let old_item_spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing.y = 6.0;
    if cols <= 1 {
        for r in repos {
            draw_one(ui, komi_file, translating, r, icons, all_faved, actions);
        }
        ui.spacing_mut().item_spacing = old_item_spacing;
        return;
    }
    let gap = 6.0;
    let col_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor().max(160.0);
    for chunk in repos.chunks(cols) {
        let mut rects: Vec<egui::Rect> = Vec::with_capacity(chunk.len());
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for r in chunk {
                let rect = ui
                    .allocate_ui_with_layout(
                        Vec2::new(col_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(col_w);
                            draw_one(ui, komi_file, translating, r, icons, all_faved, actions)
                        },
                    )
                    .inner;
                rects.push(rect);
            }
        });
        // 同一行卡片拉齐到最高卡片的底部，保持网格高度统一
        let max_bottom = rects.iter().map(|r| r.bottom()).fold(0.0_f32, f32::max);
        for (r, rect) in chunk.iter().zip(rects.iter()) {
            if max_bottom - rect.bottom() > 1.0 {
                let full = egui::Rect::from_min_max(
                    rect.min,
                    egui::pos2(rect.right(), max_bottom),
                );
                // 先覆盖原卡片底部 10px（内边距内，无内容）的圆角/描边，再画加高后的整卡描边
                let ext = egui::Rect::from_min_max(
                    egui::pos2(rect.left(), rect.bottom() - 10.0),
                    full.max,
                );
                ui.painter().rect_filled(
                    ext,
                    CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: 10,
                        se: 10,
                    },
                    CARD(),
                );
                ui.painter().rect_stroke(
                    full,
                    CornerRadius::same(10),
                    Stroke::new(1.0_f32, BORDER()),
                    egui::StrokeKind::Inside,
                );
                let ext_hit = egui::Rect::from_min_max(
                    egui::pos2(full.left(), rect.bottom() - 1.0),
                    full.max,
                );
                let resp = ui
                    .interact(
                        ext_hit,
                        ui.id().with(("komi_card_ext", &r.full_name)),
                        egui::Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    actions.push(StoreAction::Open(r.clone()));
                }
            }
        }
    }
    ui.spacing_mut().item_spacing = old_item_spacing;
}

/// 商店主页面（列表 / 详情 / 侧栏分组），操作写入 `actions`
/// 轻提示条：出现后保留约 4 秒自动消失（期间持续请求重绘，避免无输入时停在屏幕上）
fn show_notice(ui: &mut egui::Ui, st: &mut StoreState) {
    if st.notice.is_empty() {
        return;
    }
    let now = ui.input(|i| i.time);
    if st.notice != st.notice_last {
        st.notice_last = st.notice.clone();
        st.notice_since = now;
    }
    if now - st.notice_since > 4.0 {
        st.notice.clear();
        st.notice_last.clear();
        return;
    }
    let n = st.notice.clone();
    pill(ui, &n, ACCENT_BG(), ACCENT());
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(250));
}

fn store_page(ui: &mut egui::Ui, st: &mut StoreState, actions: &mut Vec<StoreAction>) {
    if !st.started {
        st.started = true;
        st.komi_file = komi::load();
        actions.push(StoreAction::Reload);
    }
    // Komi 卡片 / 详情应用图标：GitHub owner 头像（连接收结果、本地缓存与后台拉取）
    st.poll_komi_icons(ui.ctx());
    let mut icon_owners: Vec<String> = st.repos.iter().map(|r| r.full_name.clone()).collect();
    if let Some(d) = st.detail.as_ref() {
        icon_owners.push(d.repo.full_name.clone());
    }
    for full in icon_owners {
        st.ensure_komi_icon(ui.ctx(), &full);
    }
    if let Some(mut d) = st.detail.take() {
        let back = store_detail_page(ui, st, &mut d, actions);
        if !back {
            st.detail = Some(d);
        }
        return;
    }
    show_notice(ui, st);

    // 宽屏（横屏 / 平板）：与 Windows 桌面端一致，左侧为浏览/平台/分类侧栏，右侧为搜索标题与多列卡片网格
    let wide = ui.available_width() >= 720.0;
    if wide {
        let total_w = ui.available_width();
        let side_h = ui.available_height();
        let side_w = 176.0;
        let main_w = (total_w - side_w - 12.0).max(240.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.allocate_ui_with_layout(
                Vec2::new(side_w, side_h),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(side_w);
                    store_sidebar(ui, st, actions, side_h);
                },
            );
            ui.allocate_ui_with_layout(
                Vec2::new(main_w, side_h),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(main_w);
                    ui.set_min_height(side_h);
                    store_main(ui, st, actions, false);
                },
            );
        });
        return;
    }
    store_main(ui, st, actions, true);
}

/// Komi 侧栏「平台」行：方形复选框 + 平台图标 + 名称，对齐桌面端 komi_platform_row
fn store_platform_row(ui: &mut egui::Ui, p: komi::FeedPlatform, selected: bool) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), egui::Sense::click());
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(5), ACCENT_BG());
    } else if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(5), TRACK());
    }
    let cb = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 16.0, rect.center().y),
        Vec2::splat(14.0),
    );
    if selected {
        painter.rect_filled(cb, CornerRadius::same(2), ACCENT());
        let c = cb.center();
        painter.add(egui::Shape::line(
            vec![
                egui::pos2(c.x - 3.6, c.y + 0.1),
                egui::pos2(c.x - 1.0, c.y + 2.7),
                egui::pos2(c.x + 3.8, c.y - 2.6),
            ],
            Stroke::new(1.8_f32, ACCENT_TEXT()),
        ));
    } else {
        painter.rect_stroke(
            cb,
            CornerRadius::same(2),
            Stroke::new(1.5_f32, BORDER_STRONG()),
            egui::StrokeKind::Inside,
        );
    }
    let color = if selected { TEXT() } else { BODY() };
    let mut x = rect.left() + 32.0;
    if let Some(k) = p.icon_key() {
        if paint_texture_icon(ui, k, egui::pos2(x + 7.5, rect.center().y), 15.0, color) {
            x += 23.0;
        }
    }
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        p.label(),
        egui::FontId::proportional(12.5),
        color,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Komi 侧栏「分类」行：菱形标记 + 名称（选中实心），对齐桌面端 komi_category_row
fn store_category_row(ui: &mut egui::Ui, label: &str, selected: bool) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), egui::Sense::click());
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(5), ACCENT_BG());
    } else if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(5), TRACK());
    }
    let c0 = egui::pos2(rect.left() + 16.0, rect.center().y);
    let r = 4.6;
    let pts = vec![
        egui::pos2(c0.x, c0.y - r),
        egui::pos2(c0.x + r, c0.y),
        egui::pos2(c0.x, c0.y + r),
        egui::pos2(c0.x - r, c0.y),
    ];
    if selected {
        painter.add(egui::Shape::convex_polygon(pts, ACCENT(), Stroke::NONE));
    } else {
        painter.add(egui::Shape::closed_line(
            pts,
            Stroke::new(1.4_f32, MUTED()),
        ));
    }
    painter.text(
        egui::pos2(rect.left() + 30.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(12.5),
        if selected { TEXT() } else { BODY() },
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// 宽屏 Komi 侧栏：浏览页签 / 平台 / 分类（对应桌面端 Komi 侧栏分组），窄屏改由横向 chip 展示
fn store_sidebar(
    ui: &mut egui::Ui,
    st: &mut StoreState,
    actions: &mut Vec<StoreAction>,
    side_h: f32,
) {
    egui::Frame::new()
        .fill(SIDEBAR())
        .stroke(Stroke::new(1.0_f32, BORDER()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt("store_sidebar_scroll")
                .auto_shrink([false, false])
                .max_height((side_h - 22.0).max(80.0))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    sidebar_section(ui, "浏览");
                    let inst_n = st.komi_file.installed.len();
                    let fav_n = st.komi_file.favorites.len();
                    let logged = !st.token.trim().is_empty();
                    let gh_trail = |t: StoreTab| -> String {
                        if !logged {
                            "未登录".into()
                        } else if st.tab == t && !st.loading {
                            st.repos.len().to_string()
                        } else {
                            String::new()
                        }
                    };
                    let trail_label = |name: &str, trail: &str| {
                        if trail.is_empty() {
                            name.to_string()
                        } else {
                            format!("{} {}", name, trail)
                        }
                    };
                    let tabs = [
                        StoreTab::Discover,
                        StoreTab::Rank,
                        StoreTab::Installed,
                        StoreTab::Favorites,
                        StoreTab::Starred,
                        StoreTab::Repos,
                    ];
                    let tab_labels = vec![
                        "发现".to_string(),
                        "排行榜".to_string(),
                        trail_label("已安装", &inst_n.to_string()),
                        trail_label("收藏", &fav_n.to_string()),
                        trail_label("星标", &gh_trail(StoreTab::Starred)),
                        trail_label("仓库", &gh_trail(StoreTab::Repos)),
                    ];
                    for (i, t) in tabs.iter().enumerate() {
                        if sidebar_item(ui, &tab_labels[i], st.tab == *t) {
                            actions.push(StoreAction::SetTab(*t));
                        }
                    }
                    if logged {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            pill(ui, "已登录", OK_BG(), OK());
                            if small_btn(ui, "更换令牌", 2) {
                                st.show_token = true;
                            }
                        });
                    }
                    ui.add_space(6.0);
                    sidebar_section(ui, "平台");
                    for p in komi::FeedPlatform::ALL {
                        if store_platform_row(ui, p, st.platform == p) {
                            actions.push(StoreAction::SetPlatform(p));
                        }
                    }
                    if st.tab != StoreTab::Rank {
                        ui.add_space(6.0);
                        sidebar_section(ui, "分类");
                        for c in komi::FeedCategory::ALL {
                            if store_category_row(ui, c.label(), st.category == c) {
                                actions.push(StoreAction::SetCategory(c));
                            }
                        }
                    }
                    ui.add_space(8.0);
                });
        });
}

fn store_main(
    ui: &mut egui::Ui,
    st: &mut StoreState,
    actions: &mut Vec<StoreAction>,
    show_filters: bool,
) {
    // 搜索框 + 刷新
    ui.horizontal(|ui| {
        let edit_w = (ui.available_width() - 74.0 - 22.0).max(100.0);
        egui::Frame::new()
            .fill(if show_filters { TRACK() } else { CARD() })
            .stroke(if show_filters { Stroke::NONE } else { Stroke::new(1.0_f32, BORDER()) })
            .corner_radius(CornerRadius::same(if show_filters { 20 } else { 8 }))
            .inner_margin(Margin::symmetric(if show_filters { 14 } else { 10 }, 6))
            .show(ui, |ui| {
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut st.query)
                        .frame(false)
                        .hint_text(RichText::new("搜索 GitHub 仓库，回车确认…").size(12.5).color(MUTED()))
                        .desired_width(edit_w)
                        .font(egui::FontId::new(12.5, FontFamily::Proportional)),
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    // 搜索走「发现」流（在 已安装 / 收藏 / 排行榜 页签里回车同样跳到发现）
                    actions.push(StoreAction::Search);
                }
            });
        if show_filters {
            if pill_btn(ui, "刷新", false) {
                actions.push(StoreAction::Reload);
            }
        } else if small_btn(ui, "刷新", 0) {
            actions.push(StoreAction::Reload);
        }
    });
    ui.add_space(if show_filters { 8.0 } else { 4.0 });

    // 当前浏览范围（窄屏作为大标题下的副标题；宽屏拼进紧凑标题）
    let ptxt = if st.platform == komi::FeedPlatform::All {
        "全部平台".to_string()
    } else {
        st.platform.label().to_string()
    };
    let ctxt = if st.category == komi::FeedCategory::All {
        "全部分类".to_string()
    } else {
        st.category.label().to_string()
    };
    let q_trim = st.query.trim().to_string();
    let sub = match st.tab {
        StoreTab::Installed => "已安装".to_string(),
        StoreTab::Favorites => "收藏".to_string(),
        StoreTab::Starred => "星标".to_string(),
        StoreTab::Repos => "仓库".to_string(),
        StoreTab::Rank => format!("排行榜 · {} · {}", st.chart.label(), ptxt),
        StoreTab::Discover => {
            if q_trim.is_empty() {
                format!("{} · {}", ptxt, ctxt)
            } else {
                // 关键词搜索与原版一致：只按平台过滤，不叠加分类
                format!("搜索「{}」 · {}", q_trim, ptxt)
            }
        }
    };

    if show_filters {
        ui.label(RichText::new("Komi Store").size(24.0).strong().color(TEXT()));
        ui.add(egui::Label::new(RichText::new(&sub).size(12.0).color(MUTED())).truncate());
        ui.add_space(8.0);

        // 下划线页签条（代替旧胶囊标签行）
        let tabs = [
            StoreTab::Discover,
            StoreTab::Rank,
            StoreTab::Installed,
            StoreTab::Favorites,
            StoreTab::Starred,
            StoreTab::Repos,
        ];
        let labels = ["发现", "排行榜", "已安装", "收藏", "星标", "仓库"];
        let items: Vec<(String, bool)> = tabs
            .iter()
            .zip(labels.iter())
            .map(|(t, l)| (l.to_string(), st.tab == *t))
            .collect();
        if let Some(i) = underline_tab_rail(ui, "store_tabs", &items) {
            actions.push(StoreAction::SetTab(tabs[i]));
        }
        ui.add_space(6.0);
        // 已登录时提供「更换令牌」入口（未登录的填写入口在各 GitHub 列表页内）
        if !st.token.trim().is_empty() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                pill(ui, "已登录", OK_BG(), OK());
                if small_btn(ui, "更换令牌", 2) {
                    st.show_token = true;
                }
            });
        }
        // 筛选入口：平台 / 分类 两个下拉胶囊，点按弹出底部筛选面板
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let open = st.filter_open;
            if chip_pill(ui, &format!("平台 · {} ▾", st.platform.label()), open == Some(0)) {
                st.filter_open = if open == Some(0) { None } else { Some(0) };
            }
            if st.tab != StoreTab::Rank
                && chip_pill(ui, &format!("分类 · {} ▾", st.category.label()), open == Some(1))
            {
                st.filter_open = if open == Some(1) { None } else { Some(1) };
            }
        });
        ui.add_space(2.0);
    } else {
        // 宽屏：桌面端紧凑标题（平台 / 分类筛选在左侧栏）
        let title = match st.tab {
            StoreTab::Discover => {
                if q_trim.is_empty() {
                    format!("Komi Store · {} · {}", ptxt, ctxt)
                } else {
                    format!("Komi Store · 搜索「{}」 · {}", q_trim, ptxt)
                }
            }
            StoreTab::Rank => format!("Komi Store · 排行榜 · {} · {}", st.chart.label(), ptxt),
            StoreTab::Installed => "Komi Store · 已安装".to_string(),
            StoreTab::Favorites => "Komi Store · 收藏".to_string(),
            StoreTab::Starred => "Komi Store · 星标".to_string(),
            StoreTab::Repos => "Komi Store · 仓库".to_string(),
        };
        ui.label(RichText::new(title).size(14.0).strong().color(TEXT()));
        ui.add_space(3.0);
    }
    let top_reset = st.scroll_top;
    st.scroll_top = false;
    take_fling_delta(ui);
    let mut sa = egui::ScrollArea::vertical()
        .id_salt("store_list_scroll")
        .auto_shrink([false, false]);
    if top_reset {
        sa = sa.vertical_scroll_offset(0.0);
    }
    sa.show(ui, |ui| {
    ui.set_min_width(ui.available_width());
    let komi_file = st.komi_file.clone();
    match st.tab {
        StoreTab::Discover | StoreTab::Rank => {
            // 排行榜上方：榜单切换 chip + 规则说明（komi_rank_bar）
            if st.tab == StoreTab::Rank {
                let chart_labels: Vec<String> = komi::RankChart::ALL
                    .iter()
                    .map(|c| c.label().to_string())
                    .collect();
                let chart_sel: Vec<bool> = komi::RankChart::ALL
                    .iter()
                    .map(|c| st.chart == *c)
                    .collect();
                if let Some(i) =
                    crate::local::segmented_row(ui, "store_rank_chart", &chart_labels, &chart_sel, 34.0)
                {
                    let c = komi::RankChart::ALL[i];
                    if c != st.chart {
                        actions.push(StoreAction::SetChart(c));
                    }
                }
                ui.add_space(4.0);
                ui.label(RichText::new(st.chart.rule()).size(11.5).color(MUTED()));
                ui.add_space(6.0);
            }
            if st.loading {
                ui.horizontal_wrapped(|ui| {
                    pill(ui, "加载中", SKY_BG(), SKY());
                    ui.label(RichText::new("正在从 GitHub 搜索带安装包的仓库…").size(12.5).color(MUTED()));
                });
                return;
            }
            if !st.error.is_empty() {
                let e = st.error.clone();
                warn_box(ui, &format!("加载失败：{}", e), |ui| {
                    if small_btn(ui, "重试", 2) {
                        actions.push(StoreAction::Reload);
                    }
                });
                return;
            }
            store_cards(ui, &komi_file, &st.translating, &st.repos, &st.komi_icons, false, actions);
            if st.more_loading {
                ui.horizontal_wrapped(|ui| {
                    pill(ui, "加载中", SKY_BG(), SKY());
                    ui.label(RichText::new("正在加载下一页…").size(12.0).color(MUTED()));
                });
            } else if st.has_more {
                if small_btn(ui, &format!("加载更多（已显示 {} 个）", st.repos.len()), 0) {
                    actions.push(StoreAction::LoadMore);
                }
            } else if !st.repos.is_empty() {
                ui.label(
                    RichText::new(format!("已显示全部 {} 个仓库", st.repos.len()))
                        .size(11.5)
                        .color(MUTED()),
                );
            }
        }
        StoreTab::Installed => {
            let items = komi_file.installed.clone();
            if items.is_empty() {
                pill(ui, "暂无安装记录", TRACK(), MUTED());
                return;
            }
            let mut rm: Option<String> = None;
            for it in &items {
                egui::Frame::new()
                    .fill(CARD())
                    .stroke(Stroke::new(1.0_f32, BORDER()))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            letter_chip(ui, &it.name, 34.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new(&it.name).size(14.5).strong().color(TEXT()));
                                    pill(ui, &format!("v{}", it.version), ACCENT_BG(), ACCENT());
                                });
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&it.full_name)
                                            .size(11.5)
                                            .monospace()
                                            .color(MUTED()),
                                    )
                                    .wrap(),
                                );
                            });
                        });
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            if small_btn(ui, "更新 / 重装", 0) {
                                actions.push(StoreAction::Reinstall {
                                    full: it.full_name.clone(),
                                    name: it.name.clone(),
                                });
                            }
                            if small_btn(ui, "GitHub ↗", 2) {
                                actions.push(StoreAction::OpenUrl(format!(
                                    "https://github.com/{}",
                                    it.full_name
                                )));
                            }
                            if small_btn(ui, "目录", 2) {
                                actions.push(StoreAction::CopyPath(it.path.clone()));
                            }
                            if small_btn(ui, "移除记录", 2) {
                                rm = Some(it.full_name.clone());
                            }
                        });
                        ui.label(
                            RichText::new(format!("安装包：{} · {}", it.asset, it.time))
                                .size(11.5)
                                .color(MUTED()),
                        );
                    });
                ui.add_space(6.0);
            }
            if let Some(x) = rm {
                st.komi_file.installed.retain(|i| !i.full_name.eq_ignore_ascii_case(&x));
                komi::save(&st.komi_file);
                st.notice = "已移除记录".into();
            }
        }
        StoreTab::Favorites => {
            if komi_file.favorites.is_empty() {
                pill(ui, "暂无收藏", TRACK(), MUTED());
                return;
            }
            store_cards(ui, &komi_file, &st.translating, &komi_file.favorites, &st.komi_icons, true, actions);
        }
        StoreTab::Starred | StoreTab::Repos => {
            let is_starred = st.tab == StoreTab::Starred;
            let title = if is_starred { "星标仓库" } else { "我的仓库" };
            // 令牌填写 / 更换卡片
            if st.show_token {
                egui::Frame::new()
                    .fill(CARD())
                    .stroke(Stroke::new(1.0_f32, BORDER()))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("GitHub 令牌（仅保存在本机，用于读取星标 / 仓库与 Star）")
                                .size(12.0)
                                .color(MUTED()),
                        );
                        crate::settings::password_field_with_eye(
                            ui,
                            &mut st.token_input,
                            &mut st.token_visible,
                            "粘贴 GitHub 令牌（需含 Star 权限）",
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if small_btn(ui, "保存令牌", 1) {
                                actions.push(StoreAction::SaveToken);
                            }
                            if small_btn(ui, "取消", 2) {
                                st.show_token = false;
                            }
                        });
                    });
                ui.add_space(6.0);
            }
            if st.token.trim().is_empty() {
                egui::Frame::new()
                    .fill(CARD())
                    .stroke(Stroke::new(1.0_f32, BORDER()))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            pill(ui, "未登录", TRACK(), MUTED());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "GitHub 尚未登录，填写 GitHub 令牌后可查看{}。",
                                        title
                                    ))
                                    .size(12.5)
                                    .color(TEXT()),
                                )
                                .wrap(),
                            );
                        });
                        ui.add_space(4.0);
                        if small_btn(ui, "去填写令牌", 0) {
                            st.show_token = true;
                        }
                    });
                return;
            }
            if st.loading {
                ui.horizontal_wrapped(|ui| {
                    pill(ui, "加载中", SKY_BG(), SKY());
                    ui.label(
                        RichText::new(format!("正在从 GitHub 读取{}…", title))
                            .size(12.5)
                            .color(MUTED()),
                    );
                });
                return;
            }
            if !st.error.is_empty() {
                let e = st.error.clone();
                warn_box(ui, &format!("加载失败：{}", e), |ui| {
                    if small_btn(ui, "重试", 2) {
                        actions.push(StoreAction::Reload);
                    }
                    if small_btn(ui, "去设置填写令牌", 2) {
                        st.show_token = true;
                    }
                });
                return;
            }
            if st.repos.is_empty() {
                pill(
                    ui,
                    if is_starred {
                        "这个 GitHub 账号还没有星标仓库"
                    } else {
                        "这个 GitHub 账号还没有仓库"
                    },
                    TRACK(),
                    MUTED(),
                );
            } else {
                store_cards(ui, &komi_file, &st.translating, &st.repos, &st.komi_icons, false, actions);
            }
            if st.has_more {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let label = if st.more_loading { "加载中…" } else { "加载更多" };
                    if small_btn(ui, label, 0) && !st.more_loading {
                        actions.push(StoreAction::LoadMore);
                    }
                    ui.label(
                        RichText::new(format!("已加载 {} 个仓库", st.repos.len()))
                            .size(11.5)
                            .color(MUTED()),
                    );
                });
            }
        }
    }
    ui.add_space(14.0);
    });
    if show_filters {
        store_filter_sheet(ui, st, actions);
    }
}

/// 窄屏底部筛选面板：平台 / 分类 选项胶囊网格，点选后立即应用并收起
fn store_filter_sheet(ui: &mut egui::Ui, st: &mut StoreState, actions: &mut Vec<StoreAction>) {
    let Some(which) = st.filter_open else { return };
    let ctx = ui.ctx().clone();
    let mut close = modal_backdrop(&ctx, "store_filter_backdrop", false);
    let screen_w = ctx.screen_rect().width();
    let w = (screen_w - 24.0).clamp(280.0, 460.0);
    let mut new_platform: Option<komi::FeedPlatform> = None;
    let mut new_cat: Option<komi::FeedCategory> = None;
    egui::Area::new(egui::Id::new("store_filter_sheet"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -12.0))
        .show(&ctx, |ui| {
            egui::Frame::new()
                .fill(SIDEBAR())
                .stroke(Stroke::new(1.0_f32, BORDER()))
                .corner_radius(CornerRadius::same(22))
                .inner_margin(Margin::symmetric(16, 12))
                .show(ui, |ui| {
                    ui.set_width(w - 32.0);
                    // 顶部抓手
                    let (hr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 12.0), egui::Sense::hover());
                    ui.painter().rect_filled(
                        egui::Rect::from_center_size(hr.center(), Vec2::new(36.0, 4.0)),
                        CornerRadius::same(2),
                        BORDER_STRONG(),
                    );
                    ui.add_space(6.0);
                    ui.label(RichText::new("平台").size(11.5).strong().color(MUTED()));
                    ui.add_space(4.0);
                    let plat_items: Vec<(String, bool)> = komi::FeedPlatform::ALL
                        .iter()
                        .map(|p| (p.label().to_string(), st.platform == *p))
                        .collect();
                    if let Some(i) = chip_pill_flow(ui, &plat_items, ui.available_width()) {
                        new_platform = Some(komi::FeedPlatform::ALL[i]);
                    }
                    if which == 1 && st.tab != StoreTab::Rank {
                        ui.add_space(14.0);
                        ui.label(RichText::new("分类").size(11.5).strong().color(MUTED()));
                        ui.add_space(4.0);
                        let cat_items: Vec<(String, bool)> = komi::FeedCategory::ALL
                            .iter()
                            .map(|c| (c.label().to_string(), st.category == *c))
                            .collect();
                        if let Some(i) = chip_pill_flow(ui, &cat_items, ui.available_width()) {
                            new_cat = Some(komi::FeedCategory::ALL[i]);
                        }
                    }
                    ui.add_space(8.0);
                });
        });
    if let Some(p) = new_platform {
        if p != st.platform {
            actions.push(StoreAction::SetPlatform(p));
        }
        close = true;
    }
    if let Some(c) = new_cat {
        if c != st.category {
            actions.push(StoreAction::SetCategory(c));
        }
        close = true;
    }
    if close {
        st.filter_open = None;
    }
}

/// 仓库详情页（对应桌面端 komi_detail_toolbar + komi_detail_page）；返回 true 表示点了「← 返回列表」
fn store_detail_page(
    ui: &mut egui::Ui,
    st: &mut StoreState,
    d: &mut KomiDetail,
    actions: &mut Vec<StoreAction>,
) -> bool {
    let mut back = false;
    ui.horizontal_wrapped(|ui| {
        if small_btn(ui, "← 返回列表", 2) {
            back = true;
            actions.push(StoreAction::Back);
        }
        ui.label(RichText::new("Komi Store / 仓库详情").size(12.0).color(MUTED()));
    });
    ui.add_space(4.0);
    // 「← 返回列表」工具栏固定，仅下方详情内容独立滚动
    take_fling_delta(ui);
    egui::ScrollArea::vertical()
        .id_salt("store_detail_body_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
    let full_name = d.repo.full_name.clone();
    let desc_has_tr = st.komi_file.translations.contains_key(&full_name);
    let desc_busy = st.translating.contains(&format!("desc:{}", full_name));
    let desc_showing_tr = desc_has_tr && !d.desc_show_orig;
    let desc_tr_label = if desc_busy {
        "翻译中…"
    } else if desc_showing_tr {
        "显示原文"
    } else if desc_has_tr {
        "显示译文"
    } else {
        "翻译简介"
    };
    let mut desc_tr_click = false;
    ui.horizontal_wrapped(|ui| {
        if small_btn(ui, "GitHub ↗", 0) {
            actions.push(StoreAction::OpenUrl(d.repo.html_url.clone()));
        }
        // Star（需 GitHub 令牌）
        let star_label = if d.star_busy {
            "Star 处理中…"
        } else if d.starred {
            "★ 已 Star"
        } else {
            "☆ Star"
        };
        if small_btn(ui, star_label, if d.starred { 0 } else { 2 }) {
            actions.push(StoreAction::StarToggle);
        }
        // 本地收藏
        let faved = st
            .komi_file
            .favorites
            .iter()
            .any(|r| r.full_name.eq_ignore_ascii_case(&d.repo.full_name));
        let fav_label = if faved { "★ 已收藏" } else { "☆ 收藏" };
        if small_btn(ui, fav_label, if faved { 0 } else { 2 }) {
            if faved {
                st.komi_file
                    .favorites
                    .retain(|r| !r.full_name.eq_ignore_ascii_case(&d.repo.full_name));
                komi::save(&st.komi_file);
                st.notice = "已取消收藏".into();
            } else {
                st.komi_file.favorites.insert(0, d.repo.clone());
                komi::save(&st.komi_file);
                st.notice = format!("已收藏 {}", d.repo.name);
            }
        }
        // 简介翻译 / 显示原文·译文（对应桌面端详情工具栏）
        if small_btn(ui, desc_tr_label, 2) && !desc_busy {
            desc_tr_click = true;
        }
    });
    if desc_tr_click {
        if desc_has_tr {
            d.desc_show_orig = !d.desc_show_orig;
        } else {
            actions.push(StoreAction::Translate {
                kind: 0,
                key: full_name.clone(),
                text: d.repo.description.clone(),
            });
        }
    }
    if !st.notice.is_empty() {
        ui.add_space(4.0);
        show_notice(ui, st);
    }
    if !d.star_note.is_empty() {
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(&d.star_note).size(11.5).color(WARN())).wrap());
    }
    ui.add_space(8.0);

    // 仓库头部卡片
    let repo = d.repo.clone();
    let repo_owner = repo.full_name.split('/').next().unwrap_or("").trim().to_ascii_lowercase();
    let repo_icon = st.komi_icons.get(&repo_owner).cloned();
    let desc_showing_now = desc_has_tr && !d.desc_show_orig;
    let desc_translated = if desc_showing_now {
        st.komi_file.translations.get(&full_name).cloned()
    } else {
        None
    };
    let shown_desc = desc_translated
        .clone()
        .unwrap_or_else(|| repo.description.clone());
    egui::Frame::new()
        .fill(CARD())
        .stroke(Stroke::new(1.0_f32, BORDER()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let row_w = ui.available_width();
            ui.horizontal(|ui| {
                if let Some(tex) = &repo_icon {
                    ui.add(
                        egui::Image::new(egui::load::SizedTexture::new(tex.id(), Vec2::splat(46.0)))
                            .corner_radius(CornerRadius::same(10)),
                    );
                } else {
                    letter_chip(ui, &repo.name, 46.0);
                }
                let tw = (row_w - 46.0 - 8.0).max(120.0);
                ui.allocate_ui_with_layout(Vec2::new(tw, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(tw);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&repo.name).size(19.0).strong().color(TEXT()));
                        if repo.stars > 0 {
                            pill(ui, &format!("★ {}", komi::fmt_stars(repo.stars)), WARN_BG(), WARN());
                        }
                        if !repo.language.is_empty() {
                            pill(ui, &repo.language, TRACK(), MUTED());
                        }
                        if desc_showing_now {
                            pill(ui, "中文", ACCENT_BG(), ACCENT());
                        }
                        if !repo.pushed_at.is_empty() {
                            ui.label(
                                RichText::new(format!(
                                    "更新于 {}",
                                    repo.pushed_at.chars().take(10).collect::<String>()
                                ))
                                .size(11.0)
                                .color(MUTED()),
                            );
                        }
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(&repo.full_name).size(11.5).monospace().color(MUTED()),
                        )
                        .wrap(),
                    );
                });
            });
            ui.add_space(8.0);
            egui::Frame::new()
                .fill(BG())
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if repo.description.trim().is_empty() {
                        ui.label(RichText::new("（该仓库没有填写简介）").size(12.0).color(MUTED()));
                    } else {
                        ui.add(
                            egui::Label::new(RichText::new(&shown_desc).size(12.5).color(BODY()))
                                .wrap(),
                        );
                        if desc_translated.is_some() {
                            ui.add_space(2.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("原文：{}", repo.description))
                                        .size(11.0)
                                        .color(MUTED()),
                                )
                                .wrap(),
                            );
                        }
                    }
                });
            if !repo.topics.is_empty() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for t in &repo.topics {
                        pill(ui, &format!("#{}", t), TRACK(), MUTED());
                    }
                });
            }
        });
    ui.add_space(10.0);

    let cur_plat = komi::current_platform();

    // 详情顺序：下载 → 最新 Release → README
    if d.loading {
        ui.label(RichText::new("最新 Release").size(14.0).strong().color(TEXT()));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            pill(ui, "加载中", SKY_BG(), SKY());
            ui.label(RichText::new("正在获取 Release 与资产列表…").size(12.0).color(MUTED()));
        });
    } else if !d.error.is_empty() {
        ui.label(RichText::new("最新 Release").size(14.0).strong().color(TEXT()));
        ui.add_space(4.0);
        let e = d.error.clone();
        warn_box(ui, &format!("读取 Release 失败：{}", e), |ui| {
            if small_btn(ui, "重试", 2) {
                actions.push(StoreAction::Open(repo.clone()));
            }
        });
    } else if let Some(rel) = d.release.clone() {
        // ---------------- 下载区
        ui.label(RichText::new("下载").size(14.0).strong().color(TEXT()));
        ui.add_space(4.0);
        // 按平台分组统计（Android 端把 Android 排在第一位）
        let plat_order = ["Android", "Windows", "macOS", "Linux", "源码", "其他"];
        let mut counts: Vec<(&'static str, usize)> = Vec::new();
        let mut total = 0usize;
        for p in plat_order {
            let c = rel
                .assets
                .iter()
                .filter(|a| {
                    !komi::is_aux_asset(&a.name) && komi::asset_platform(&a.name) == p
                })
                .count();
            if c > 0 {
                counts.push((p, c));
                total += c;
            }
        }
        // 默认选中当前平台；若该 Release 没有当前平台资产则回退到第一个有资产的平台
        let mut sel = d.plat.clone();
        if sel != "全部" && !counts.iter().any(|(p, _)| *p == sel) {
            sel = if counts.iter().any(|(p, _)| *p == cur_plat) {
                cur_plat.to_string()
            } else {
                counts
                    .first()
                    .map(|(p, _)| p.to_string())
                    .unwrap_or_else(|| "全部".into())
            };
        }
        // 平台筛选：横向滑动 chip 行，避免换行或撑宽整个详情页
        let mut plat_items: Vec<(String, bool)> = Vec::with_capacity(counts.len() + 1);
        plat_items.push((format!("全部 {}", total), sel == "全部"));
        for (p, c) in &counts {
            plat_items.push((format!("{} {}", p, c), sel == *p));
        }
        if let Some(idx) = pill_tab_scroll(ui, "detail_platforms", &plat_items) {
            sel = if idx == 0 {
                "全部".into()
            } else {
                counts.get(idx - 1).map(|(p, _)| (*p).to_string()).unwrap_or_else(|| "全部".into())
            };
        }
        d.plat = sel.clone();
        ui.add_space(4.0);
        let sel = d.plat.clone();
        let pick = if sel == "全部" {
            None
        } else {
            komi::recommend_in(&rel.assets, sel.as_str())
        };
        if sel == cur_plat {
            ui.label(
                RichText::new(format!(
                    "已默认选中当前平台 {}：选中平台内的推荐安装包会用 ★ 标出。",
                    cur_plat
                ))
                .size(11.5)
                .color(MUTED()),
            );
        } else if sel == "全部" {
            ui.label(
                RichText::new(format!(
                    "当前平台为 {}，可切回对应页签查看推荐安装包。",
                    cur_plat
                ))
                .size(11.5)
                .color(MUTED()),
            );
        } else {
            ui.label(
                RichText::new(format!(
                    "当前平台为 {}；该 Release 暂无 {} 资产，已显示 {} 的资产（仅支持下载）。",
                    cur_plat, cur_plat, sel
                ))
                .size(11.5)
                .color(WARN()),
            );
        }
        ui.add_space(4.0);
        let meta = (repo.full_name.clone(), repo.name.clone(), rel.display_ver());
        let can_install = |a: &komi::Asset| -> bool {
            a.name.to_lowercase().ends_with(".apk")
        };

        // 推荐资产快捷行
        if let Some(pi) = pick {
            let a = rel.assets[pi].clone();
            let install_meta = if sel == cur_plat && can_install(&a) {
                Some(meta.clone())
            } else {
                None
            };
            egui::Frame::new()
                .fill(ACCENT_BG())
                .stroke(Stroke::new(1.0_f32, ACCENT()))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        pill(ui, "★ 推荐", CARD(), ACCENT());
                        ui.add(
                            egui::Label::new(
                                RichText::new(&a.name).size(12.0).color(TEXT()),
                            )
                            .wrap(),
                        );
                    });
                    ui.add_space(2.0);
                    ui.horizontal_wrapped(|ui| {
                        asset_buttons(ui, &a, install_meta, &mut st.notice, actions);
                    });
                });
            ui.add_space(6.0);
        }

        // 其余资产列表
        let mut listed = 0usize;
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
            let a = a.clone();
            let install_meta = if ap == cur_plat && can_install(&a) {
                Some(meta.clone())
            } else {
                None
            };
            egui::Frame::new()
                .fill(CARD())
                .stroke(Stroke::new(1.0_f32, BORDER()))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        pill(ui, ap, TRACK(), MUTED());
                        ui.add(
                            egui::Label::new(
                                RichText::new(&a.name).size(12.0).color(TEXT()),
                            )
                            .wrap(),
                        );
                    });
                    ui.add_space(2.0);
                    ui.horizontal_wrapped(|ui| {
                        asset_buttons(ui, &a, install_meta, &mut st.notice, actions);
                    });
                });
            ui.add_space(6.0);
        }
        if listed == 0 && pick.is_none() {
            ui.label(RichText::new("该分类下没有可下载的资产。").size(12.0).color(MUTED()));
        }
        ui.add_space(10.0);

        // ---------------- 最新 Release
        let rel_key = format!("{}@{}", repo.full_name, rel.display_ver());
        let rel_has_tr = st.komi_file.release_translations.contains_key(&rel_key);
        let rel_busy = st.translating.contains(&format!("release:{}", rel_key));
        let rel_showing_tr = rel_has_tr && !d.release_show_orig;
        let rel_label = if rel_busy {
            "翻译中…"
        } else if rel_showing_tr {
            "显示原文"
        } else if rel_has_tr {
            "显示译文"
        } else {
            "翻译 RELEASE"
        };
        let mut rel_tr_click = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("最新 Release").size(14.0).strong().color(TEXT()));
            if rel_showing_tr {
                pill(ui, "中文", ACCENT_BG(), ACCENT());
            }
            if rel_busy {
                pill(ui, "翻译中", SKY_BG(), SKY());
            }
            if !rel.body.trim().is_empty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_btn(ui, rel_label, 2) && !rel_busy {
                        rel_tr_click = true;
                    }
                });
            }
        });
        if rel_tr_click {
            if rel_has_tr {
                d.release_show_orig = !d.release_show_orig;
            } else {
                actions.push(StoreAction::Translate {
                    kind: 2,
                    key: rel_key.clone(),
                    text: rel.body.clone(),
                });
            }
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            pill(
                ui,
                &format!("v{}", rel.display_ver().trim_start_matches('v')),
                ACCENT_BG(),
                ACCENT(),
            );
            if !rel.published_at.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "发布于 {}",
                        rel.published_at.chars().take(10).collect::<String>()
                    ))
                    .size(11.5)
                    .color(MUTED()),
                );
            }
            ui.label(
                RichText::new(format!("{} 个资产", rel.assets.len()))
                    .size(11.5)
                    .color(MUTED()),
            );
            if !rel.html_url.is_empty() && small_btn(ui, "Release 页面 ↗", 2) {
                actions.push(StoreAction::OpenUrl(rel.html_url.clone()));
            }
        });
        let rel_showing_now = rel_has_tr && !d.release_show_orig;
        let shown_rel = if rel_showing_now {
            st.komi_file
                .release_translations
                .get(&rel_key)
                .cloned()
                .unwrap_or_else(|| rel.body.clone())
        } else {
            rel.body.clone()
        };
        let body = plain_md(&shown_rel);
        if !body.is_empty() {
            ui.add_space(4.0);
            egui::Frame::new()
                .fill(TRACK())
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .id_salt("komi_rel_body")
                        .max_height(320.0)
                        .min_scrolled_height(320.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(body).size(12.0).color(BODY())).wrap());
                        });
                });
        }
    }

    // ---------------- README
    ui.add_space(10.0);
    let readme_has_tr = st.komi_file.readme_translations.contains_key(&full_name);
    let readme_busy = st.translating.contains(&format!("readme:{}", full_name));
    let readme_showing_tr = readme_has_tr && !d.readme_show_orig;
    let readme_label = if readme_busy {
        "翻译中…"
    } else if readme_showing_tr {
        "显示原文"
    } else if readme_has_tr {
        "显示译文"
    } else {
        "翻译 README"
    };
    let mut readme_tr_click = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new("README").size(14.0).strong().color(TEXT()));
        if readme_showing_tr {
            pill(ui, "中文", ACCENT_BG(), ACCENT());
        }
        if readme_busy {
            pill(ui, "翻译中", SKY_BG(), SKY());
        }
        if !d.loading && d.readme.is_some() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if small_btn(ui, readme_label, 2) && !readme_busy {
                    readme_tr_click = true;
                }
            });
        }
    });
    if readme_tr_click {
        if readme_has_tr {
            d.readme_show_orig = !d.readme_show_orig;
        } else if let Some(md) = &d.readme {
            actions.push(StoreAction::Translate {
                kind: 1,
                key: full_name.clone(),
                text: md.clone(),
            });
        }
    }
    ui.add_space(4.0);
    if d.loading {
        ui.horizontal_wrapped(|ui| {
            pill(ui, "加载中", SKY_BG(), SKY());
            ui.label(RichText::new("正在读取仓库 README…").size(12.0).color(MUTED()));
        });
    } else if let Some(md) = d.readme.clone() {
        let readme_showing_now = readme_has_tr && !d.readme_show_orig;
        let shown_md = if readme_showing_now {
            st.komi_file
                .readme_translations
                .get(&full_name)
                .cloned()
                .unwrap_or_else(|| md.clone())
        } else {
            md
        };
        let text = plain_md(&shown_md);
        if text.is_empty() {
            ui.label(RichText::new("（该仓库没有可读取的 README）").size(12.0).color(MUTED()));
        } else {
            egui::Frame::new()
                .fill(TRACK())
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .id_salt("komi_readme_body")
                        .max_height(360.0)
                        .min_scrolled_height(360.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(text).size(12.0).color(BODY())).wrap());
                        });
                });
        }
    } else {
        ui.label(RichText::new("（该仓库没有可读取的 README）").size(12.0).color(MUTED()));
    }
    ui.add_space(8.0);
        });
    ui.add_space(12.0);
    back
}

/// URL 百分号解码（用于从直链提取文件名）
pub(crate) fn percent_decode(s: &str) -> String {
    fn hex(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 把媒体文件名清洗成安全的单级文件名（去掉路径分隔符等）
pub(crate) fn safe_file_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() {
        "download.bin".into()
    } else {
        s
    }
}
