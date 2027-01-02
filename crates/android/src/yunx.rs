//! YunX 工作区（Android）：解析下载 / 收藏 / 云盘账号 / 网盘浏览 / 分享浏览。
//!
//! 页面结构、侧栏分组与文案对齐桌面端 `crates/desktop/src/ui.rs` 的
//! `yunx_view` / `yunx_share_view` / `yunx_drive_view` / `yunx_accounts_view`，
//! 只把桌面端的横向排布改为竖屏自适应（按钮行自动换行，弹窗宽度随屏宽收窄）。

use crate::ui::{
    btn_width, btn_fit_width, flow_row, fmt_local_time, pill, progress_bar, shorten_chars, small_btn,
    NavIcon, StoredEntry, TaskResume, ACCENT, ACCENT_BG, ACCENT_TEXT, BODY, BORDER, CARD, MUTED, OK, OK_BG, SKY, SKY_BG,
    TEXT, TRACK, WARN, WARN_BG,
};
use armory_core::{download, drive, model, util, video, weblogin, yunx};
use eframe::egui::{self, Align, Color32, CornerRadius, Layout, Margin, RichText, Stroke, Vec2};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 与桌面端保持一致：手动 Cookie / 手动凭证入口暂时隐藏（代码保留，便于后续恢复）
const SHOW_MANUAL_CRED_ENTRY: bool = false;

/// 云盘 / 视频平台全彩 Logo（64×64 RGBA，与桌面端共用）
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
const VIDEO_LOGO_BILIBILI: &[u8] = include_bytes!("../../../assets/video_logo_bilibili.rgba");
const VIDEO_LOGO_XHS: &[u8] = include_bytes!("../../../assets/video_logo_xhs.rgba");
const VIDEO_LOGO_PIXIV: &[u8] = include_bytes!("../../../assets/video_logo_pixiv.rgba");

fn platform_logo_bytes(key: &str) -> Option<&'static [u8]> {
    Some(match key {
        "quark" => PAN_LOGO_QUARK,
        "uc" => PAN_LOGO_UC,
        "baidu" => PAN_LOGO_BAIDU,
        "123" => PAN_LOGO_123,
        "115" => PAN_LOGO_115,
        "xunlei" => PAN_LOGO_XUNLEI,
        "139" => PAN_LOGO_139,
        "lanzou" => PAN_LOGO_LANZOU,
        "guangya" => PAN_LOGO_GUANGYA,
        "aliyun" => PAN_LOGO_ALIYUN,
        "tianyi" => PAN_LOGO_TIANYI,
        "chengtong" => PAN_LOGO_CHENGTONG,
        "webdav" => PAN_LOGO_WEBDAV,
        "bilibili" => VIDEO_LOGO_BILIBILI,
        "xhs" => VIDEO_LOGO_XHS,
        "pixiv" => VIDEO_LOGO_PIXIV,
        _ => return None,
    })
}

/// 平台图标：全彩 Logo（64×64）；无资源时回退文字徽标
fn platform_logo(ui: &mut egui::Ui, key: &str, label: &str, size: f32) {
    let Some(raw) = platform_logo_bytes(key) else {
        crate::ui::letter_chip(ui, label, size);
        return;
    };
    let tex_id = egui::Id::new(("armory_plat_logo", key));
    let tex = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(tex_id));
    let tex = tex.unwrap_or_else(|| {
        let img = egui::ColorImage::from_rgba_unmultiplied([64, 64], raw);
        let t = ui
            .ctx()
            .load_texture(format!("plat_logo_{}", key), img, egui::TextureOptions::LINEAR);
        ui.ctx().data_mut(|d| d.insert_temp(tex_id, t.clone()));
        t
    });
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    ui.painter().image(
        tex.id(),
        rect,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

/// 平台图标：按指定中心点绘制（用于卡片内与多行文本垂直居中）
fn platform_logo_at(ui: &mut egui::Ui, key: &str, label: &str, size: f32, center: egui::Pos2) {
    let rect = egui::Rect::from_center_size(center, egui::Vec2::splat(size));
    if let Some(raw) = platform_logo_bytes(key) {
        let tex_id = egui::Id::new(("armory_plat_logo", key));
        let tex = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(tex_id));
        let tex = tex.unwrap_or_else(|| {
            let img = egui::ColorImage::from_rgba_unmultiplied([64, 64], raw);
            let t = ui
                .ctx()
                .load_texture(format!("plat_logo_{}", key), img, egui::TextureOptions::LINEAR);
            ui.ctx().data_mut(|d| d.insert_temp(tex_id, t.clone()));
            t
        });
        ui.painter().image(
            tex.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        let ch: String = label
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_default();
        ui.painter()
            .rect_filled(rect, CornerRadius::same((size * 0.22).round() as u8), TRACK());
        ui.painter().text(
            center,
            egui::Align2::CENTER_CENTER,
            ch,
            egui::FontId::proportional(size * 0.5),
            ACCENT(),
        );
    }
}

/// Unix 秒 → 「YYYY-MM-DD HH:MM」（UTC+8）；<=0 显示旧版本迁移文案（与桌面端一致）
fn fmt_pan_time(ts: i64) -> String {
    if ts <= 0 {
        "旧版本迁移（时间未知）".into()
    } else {
        fmt_local_time(ts as u64)
    }
}

#[derive(Clone)]
enum UpState {
    Queued,
    Uploading,
    Done,
    Canceled,
    Failed(String),
}

struct UpTask {
    name: String,
    size: u64,
    sent: u64,
    state: UpState,
    last_tick: Instant,
    last_sent: u64,
    speed: f64,
}

enum UpMsg {
    Progress { index: usize, sent: u64 },
    FileDone { index: usize, res: Result<(), String> },
    BatchDone { ok: usize, fail: usize, canceled: bool },
}

struct UploadBatch {
    platform: yunx::Platform,
    dir: String,
    dir_label: String,
    files: Vec<PathBuf>,
}

/// 交给 ui.rs 的下载任务（YunxUi 内部构造好闭包，ui.rs 只负责任务队列 / 进度 / 发布到系统下载目录）
pub(crate) struct YunxDownload {
    pub label: String,
    pub dest: PathBuf,
    pub run: Box<dyn FnOnce(&Arc<download::DlProgress>, &Arc<AtomicBool>) -> Result<(), String> + Send>,
    /// 可持久化 / 可重启后继续的来源（无法重建的分享临时令牌为 None）
    pub resume: Option<TaskResume>,
}

pub(crate) enum YunxAction {
    Submit(YunxDownload),
    OpenUrl(String),
}

enum Bg {
    Video {
        gen: u64,
        res: Result<video::VideoResult, String>,
    },
    ShareParse {
        gen: u64,
        platform: yunx::Platform,
        url: String,
        res: Result<(drive::ShareCtx, Vec<drive::Entry>), String>,
    },
    ShareList {
        gen: u64,
        res: Result<Vec<drive::Entry>, String>,
    },
    DriveList {
        gen: u64,
        res: Result<Vec<drive::Entry>, String>,
    },
    Op {
        ok: String,
        res: Result<(), String>,
    },
    PanInfo(Vec<(String, String, drive::AccountInfo)>),
    PwdLogin {
        key: String,
        add_new: bool,
        res: Result<String, String>,
    },
    MoveDirs {
        gen: u64,
        res: Result<Vec<drive::Entry>, String>,
    },
    ShareDone {
        name: String,
        res: Result<drive::ShareOut, String>,
    },
    Preview {
        id: String,
        name: String,
        res: Result<PathBuf, String>,
    },
}

struct ShareUi {
    platform: yunx::Platform,
    url: String,
    ctx: Option<drive::ShareCtx>,
    trail: Vec<(String, String)>,
    files: Vec<drive::Entry>,
    selected: HashSet<String>,
    busy: bool,
    error: String,
}

struct DriveUi {
    platform: yunx::Platform,
    trail: Vec<(String, String)>,
    files: Vec<drive::Entry>,
    selected: HashSet<String>,
    error: String,
}

enum Stage {
    Idle,
    Parsing(String),
    Error(String),
    Direct { url: String },
    Video(video::VideoResult),
    Share(ShareUi),
    Drive(DriveUi),
}

struct WebLogin {
    key: &'static str,
    started: Instant,
}

/// 「移动到」弹窗状态
struct MoveUi {
    entries: Vec<drive::Entry>,
    trail: Vec<(String, String)>,
    dirs: Vec<drive::Entry>,
    busy: bool,
    err: String,
}

/// 「分享」弹窗状态
struct ShareDlg {
    name: String,
    busy: bool,
    url: String,
    pwd: String,
    period: u32,
    err: String,
}

pub(crate) struct YunxUi {
    pub tab: u8,
    input: String,
    filename: String,
    favs: Vec<yunx::FavItem>,
    stage: Stage,
    parsing: bool,
    tx: Sender<Bg>,
    rx: Receiver<Bg>,
    gen: u64,
    list_gen: u64,
    move_gen: u64,
    pub login: yunx::PanLogin,
    plats: Vec<yunx::AccountPlatform>,
    pan_infos: HashMap<String, drive::AccountInfo>,
    pan_info_busy: bool,
    pan_info_loaded: bool,
    pan_edit_platform: String,
    pan_cookie_edit: String,
    pan_add_new: bool,
    pan_web: Option<WebLogin>,
    modal_key: String,
    modal_expand: bool,
    pan_rename: Option<(String, String)>,
    pan_kick_confirm: String,
    pwd_key: String,
    pwd_user: String,
    pwd_pass: String,
    pwd_pass_visible: bool,
    pwd_url: String,
    pwd_name: String,
    pwd_busy: bool,
    drive_busy: bool,
    drive_multi: bool,
    drive_sort: u8,
    drive_creating: bool,
    drive_new_name: String,
    drive_edit: Option<(String, String)>,
    drive_edit_pending: Option<u8>,
    drive_confirm_del: Vec<drive::Entry>,
    drive_search: String,
    drive_previewing: Option<String>,
    more_menu_for: Option<String>,
    /// 上传任务（当前批次）与排队批次
    up_tasks: Vec<UpTask>,
    up_rx: Option<Receiver<UpMsg>>,
    up_cancel: Option<Arc<AtomicBool>>,
    up_platform: Option<yunx::Platform>,
    up_dir: String,
    up_dir_label: String,
    up_queue: VecDeque<UploadBatch>,
    up_refresh_at: Option<(Instant, yunx::Platform, String)>,
    /// 文件选择器等待状态：记录发起时所在的网盘平台 / 目录
    pick_pending: Option<(yunx::Platform, String, String, Instant)>,
    move_ui: Option<MoveUi>,
    share_dlg: Option<ShareDlg>,
    notice: String,
    notice_last: String,
    notice_since: f64,
    last_w: f32,
    /// 是否已进入过账号页（首次进入时自动刷新账号信息）
    acc_entered: bool,
    /// 前台检测到剪贴板里的分享链接时的建议条文本
    clip_hint: Option<String>,
    /// 已处理过的剪贴板文本，避免重复提示
    clip_seen: String,
}

fn modal_width(avail: f32) -> f32 {
    (avail - 36.0).clamp(240.0, 480.0)
}


impl YunxUi {
    pub(crate) fn new(initial_input: Option<String>) -> Self {
        let (tx, rx) = channel();
        let plats = yunx::account_platforms();
        let favs = yunx::load_favs();
        let login = yunx::load_login();
        // 让内存 Cookie 与磁盘登录态同步（drive 模块通过内存 Cookie 判断是否已登录）
        if login.logged_count(&plats) > 0 {
            yunx::save_login(&login);
        }
        Self {
            tab: 0,
            input: initial_input.unwrap_or_default(),
            filename: String::new(),
            favs,
            stage: Stage::Idle,
            parsing: false,
            tx,
            rx,
            gen: 1,
            list_gen: 1,
            move_gen: 1,
            login,
            plats,
            pan_infos: HashMap::new(),
            pan_info_busy: false,
            pan_info_loaded: false,
            pan_edit_platform: String::new(),
            pan_cookie_edit: String::new(),
            pan_add_new: false,
            pan_web: None,
            modal_key: String::new(),
            modal_expand: false,
            pan_rename: None,
            pan_kick_confirm: String::new(),
            pwd_key: String::new(),
            pwd_user: String::new(),
            pwd_pass: String::new(),
            pwd_pass_visible: false,
            pwd_url: String::new(),
            pwd_name: String::new(),
            pwd_busy: false,
            drive_busy: false,
            drive_multi: false,
            drive_sort: 0,
            drive_creating: false,
            drive_new_name: String::new(),
            drive_edit: None,
            drive_edit_pending: None,
            drive_confirm_del: Vec::new(),
            drive_search: String::new(),
            drive_previewing: None,
            more_menu_for: None,
            up_tasks: Vec::new(),
            up_rx: None,
            up_cancel: None,
            up_platform: None,
            up_dir: String::new(),
            up_dir_label: String::new(),
            up_queue: VecDeque::new(),
            up_refresh_at: None,
            pick_pending: None,
            move_ui: None,
            share_dlg: None,
            notice: String::new(),
            notice_last: String::new(),
            notice_since: 0.0,
            last_w: 360.0,
            acc_entered: false,
            clip_hint: None,
            clip_seen: String::new(),
        }
    }

    /// 同步 / 导入备份完成后刷新收藏与登录态
    pub(crate) fn reload_after_sync(&mut self) {
        self.favs = yunx::load_favs();
        self.login = yunx::load_login();
        if self.login.logged_count(&self.plats) > 0 {
            yunx::save_login(&self.login);
        }
        self.acc_entered = false;
        self.pan_info_loaded = false;
        self.pan_infos.clear();
    }

    pub(crate) fn set_input(&mut self, text: impl Into<String>) {
        self.input = text.into();
    }

    /// 读取剪贴板：若识别为受支持的网盘 / 视频分享链接且与当前输入不同，给出「剪贴板链接」建议条。
    /// 前台每 1 秒轮询调用；设置里关闭检测后立即清除已有建议条。
    pub(crate) fn check_clipboard(&mut self) {
        if !cfg!(target_os = "android") {
            return;
        }
        if !crate::settings::active().clipboard_detect {
            self.clip_hint = None;
            return;
        }
        let text = crate::clipboard_text();
        let t = text.trim();
        if t.len() < 8 || t.len() > 800 || t == self.clip_seen {
            return;
        }
        let supported =
            yunx::clipboard_candidate(t).is_some() || armory_core::video::detect_link(t).is_some();
        if !supported {
            return;
        }
        self.clip_seen = t.to_string();
        if t == self.input.trim() {
            return;
        }
        self.clip_hint = Some(t.to_string());
    }

    pub(crate) fn clear_clip_hint(&mut self) {
        self.clip_hint = None;
    }

    pub(crate) fn has_clip_hint(&self) -> bool {
        self.clip_hint.is_some()
    }

    /// 系统返回：弹窗 → 网盘/分享子目录 → 解析结果 → 顶部分页逐层返回
    /// 返回 true 表示已消费（页面内返回了一级）；false 表示已在根页面
    pub(crate) fn go_back(&mut self, ctx: &egui::Context) -> bool {
        // 1. 弹窗 / 浮层
        if !self.modal_key.is_empty() {
            self.modal_key.clear();
            self.modal_expand = false;
            self.pan_rename = None;
            self.pan_kick_confirm.clear();
            self.pan_edit_platform.clear();
            self.pan_cookie_edit.clear();
            self.pan_add_new = false;
            return true;
        }
        if !self.pwd_key.is_empty() {
            self.pwd_key.clear();
            self.pan_add_new = false;
            self.pwd_name.clear();
            self.pwd_url.clear();
            self.pwd_user.clear();
            self.pwd_pass.clear();
            return true;
        }
        if self.move_ui.is_some() {
            self.move_ui = None;
            return true;
        }
        if self.share_dlg.is_some() {
            self.share_dlg = None;
            return true;
        }
        if self.more_menu_for.is_some() {
            self.more_menu_for = None;
            return true;
        }
        // 2. 网盘页内联操作（新建 / 重命名 / 删除确认 / 编辑 Cookie）
        if self.drive_creating {
            self.drive_creating = false;
            self.drive_new_name.clear();
            return true;
        }
        if self.drive_edit.is_some() || self.drive_edit_pending.is_some() {
            self.drive_edit = None;
            self.drive_edit_pending = None;
            return true;
        }
        if !self.drive_confirm_del.is_empty() {
            self.drive_confirm_del.clear();
            return true;
        }
        if !self.pan_edit_platform.is_empty() {
            self.pan_edit_platform.clear();
            self.pan_cookie_edit.clear();
            self.pan_add_new = false;
            return true;
        }
        // 3. 网盘浏览：先回上一级目录，根目录回账号页
        if matches!(self.stage, Stage::Drive(_)) {
            let parent = match &self.stage {
                Stage::Drive(d) if !d.trail.is_empty() => {
                    Some(d.trail[..d.trail.len() - 1].to_vec())
                }
                _ => None,
            };
            if let Some(t) = parent {
                self.yunx_enter_dir(ctx, t);
            } else {
                self.yunx_leave_drive();
                self.tab = 1;
            }
            return true;
        }
        // 4. 分享浏览：先回上一级目录，根目录退出分享浏览回到解析页
        if let Stage::Share(s) = &self.stage {
            let parent = if s.trail.is_empty() {
                None
            } else {
                Some(s.trail[..s.trail.len() - 1].to_vec())
            };
            if let Some(t) = parent {
                self.yunx_enter_dir(ctx, t);
            } else {
                self.parsing = false;
                self.stage = Stage::Idle;
            }
            return true;
        }
        // 5. 解析结果（视频 / 直链 / 错误 / 解析中）返回输入区
        if !matches!(self.stage, Stage::Idle) {
            self.stage = Stage::Idle;
            self.parsing = false;
            self.gen = self.gen.wrapping_add(1);
            return true;
        }
        // 6. 账号页回解析下载页
        if self.tab != 0 {
            self.tab = 0;
            return true;
        }
        false
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.parsing
            || self.pan_web.is_some()
            || self.pan_info_busy
            || self.pwd_busy
            || self.drive_busy
            || self.up_rx.is_some()
            || self.pick_pending.is_some()
            || matches!(&self.stage, Stage::Share(s) if s.busy)
    }

    fn toast(&mut self, msg: impl Into<String>, _kind: u8) {
        self.notice = msg.into();
        self.notice_last.clear();
        self.notice_since = 0.0;
    }

    fn refresh_login(&mut self) {
        self.login = yunx::load_login();
    }

    // ------------------------------------------------------------------ 解析入口（对应桌面端 yunx_start）

    pub(crate) fn start_parse(&mut self, ctx: &egui::Context) {
        let text = self.input.trim().to_string();
        if text.is_empty() {
            self.toast("先粘贴分享链接或直链", 1);
            return;
        }
        // 网站视频（B 站 / 抖音 / 快手 / 微博 / AcFun / 小红书 / Pixiv）
        if let Some(link) = video::detect_link(&text) {
            let pl = link.platform;
            self.gen = self.gen.wrapping_add(1);
            let gen = self.gen;
            self.parsing = true;
            self.stage = Stage::Parsing(format!("正在解析{}视频…", pl.label()));
            let cookie = pl.cookie_key().map(|k| self.login.get(k)).unwrap_or_default();
            let tx = self.tx.clone();
            let c = ctx.clone();
            std::thread::spawn(move || {
                let res = video::parse_with_cookie(&link, cookie.trim());
                let _ = tx.send(Bg::Video { gen, res });
                c.request_repaint();
            });
            return;
        }
        let parsed = yunx::detect(&text);
        match parsed.platform {
            yunx::Platform::Unknown => {
                self.stage = Stage::Error("无法识别分享链接".into());
            }
            yunx::Platform::Direct | yunx::Platform::GitHub => {
                self.filename = download::file_name_of(&parsed.url);
                self.stage = Stage::Direct { url: parsed.url };
            }
            yunx::Platform::Magnet => {
                self.stage = Stage::Error(
                    "磁力 / BT 链接需要 BT 引擎，暂未内嵌；请用 qBittorrent / 迅雷等工具打开该链接。".into(),
                );
            }
            other => {
                if drive::supports_share(other) {
                    self.gen = self.gen.wrapping_add(1);
                    let gen = self.gen;
                    self.parsing = true;
                    self.stage = Stage::Parsing(format!("正在请求{}分享令牌…", other.label()));
                    let platform = other;
                    let text2 = text.clone();
                    let url = parsed.url.clone();
                    let tx = self.tx.clone();
                    let c = ctx.clone();
                    std::thread::spawn(move || {
                        let res = drive::share_parse(platform, &text2);
                        let _ = tx.send(Bg::ShareParse { gen, platform, url, res });
                        c.request_repaint();
                    });
                } else if matches!(other, yunx::Platform::Pan139 | yunx::Platform::Lanzou) {
                    self.stage = Stage::Error(format!(
                        "{}分享解析暂未接入；请到「账号」页网页登录后点「进入网盘」浏览、下载和编辑自己的文件。",
                        other.label()
                    ));
                } else {
                    self.stage = Stage::Error(format!(
                        "{}：暂未内嵌解析（支持直链 / GitHub，以及夸克、UC、123 云盘、百度、115、迅雷分享）。可复制链接到浏览器或对应客户端下载。",
                        other.label()
                    ));
                }
            }
        }
    }

    fn yunx_is_fav(&self, input: &str) -> bool {
        let p = yunx::detect(input);
        !p.url.is_empty() && self.favs.iter().any(|f| f.url == p.url)
    }

    fn yunx_toggle_fav(&mut self, input: &str, fallback_title: &str) {
        let Some(item) = yunx::make_fav(input, fallback_title) else {
            self.toast("当前输入里没有可收藏的链接", 1);
            return;
        };
        if let Some(pos) = self.favs.iter().position(|f| f.url == item.url) {
            self.favs.remove(pos);
            yunx::save_favs(&self.favs);
            self.toast("已取消收藏", 2);
        } else {
            let title = item.title.clone();
            self.favs.insert(0, item);
            yunx::save_favs(&self.favs);
            self.toast(format!("已加入收藏：{}", title), 0);
        }
    }

    // ------------------------------------------------------------------ 消息轮询

    pub(crate) fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Bg::Video { gen, res } => {
                    if gen != self.gen || !self.parsing {
                        continue;
                    }
                    self.parsing = false;
                    self.stage = match res {
                        Ok(v) => Stage::Video(v),
                        Err(e) => Stage::Error(e),
                    };
                }
                Bg::ShareParse { gen, platform, url, res } => {
                    if gen != self.gen {
                        continue;
                    }
                    self.parsing = false;
                    match res {
                        Ok((c, files)) => {
                            self.stage = Stage::Share(ShareUi {
                                platform,
                                url,
                                ctx: Some(c),
                                trail: Vec::new(),
                                files,
                                selected: HashSet::new(),
                                busy: false,
                                error: String::new(),
                            });
                        }
                        Err(e) => {
                            self.stage = Stage::Error(e);
                        }
                    }
                }
                Bg::ShareList { gen, res } => {
                    if gen != self.list_gen {
                        continue;
                    }
                    if let Stage::Share(s) = &mut self.stage {
                        s.busy = false;
                        match res {
                            Ok(files) => {
                                s.files = files;
                                s.error.clear();
                            }
                            Err(e) => s.error = e,
                        }
                    }
                }
                Bg::DriveList { gen, res } => {
                    if gen != self.list_gen {
                        continue;
                    }
                    self.drive_busy = false;
                    if let Stage::Drive(d) = &mut self.stage {
                        match res {
                            Ok(files) => {
                                d.files = files;
                                d.error.clear();
                            }
                            Err(e) => d.error = e,
                        }
                    }
                }
                Bg::Op { ok, res } => {
                    self.drive_busy = false;
                    match res {
                        Ok(()) => {
                            if !ok.is_empty() {
                                self.toast(ok, 0);
                            }
                            self.yunx_refresh(ctx);
                        }
                        Err(e) => self.toast(e, 1),
                    }
                }
                Bg::PanInfo(items) => {
                    self.pan_info_busy = false;
                    let mut changed = false;
                    let mut bad: Vec<String> = Vec::new();
                    for (key, id, info) in items {
                        self.pan_infos.insert(id.clone(), info.clone());
                        match info.valid {
                            Some(true) => {
                                if !info.nickname.trim().is_empty() || !info.account.trim().is_empty() {
                                    let acct_field = if key == "webdav" { "" } else { info.account.as_str() };
                                    self.login.update_meta(&key, &id, &info.nickname, acct_field);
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
                        yunx::save_login(&self.login);
                        self.refresh_login();
                    }
                    if !bad.is_empty() {
                        self.toast(format!("{} 登录态已失效，请在账号「更多」里重新登录或退出", bad.join("、")), 2);
                    }
                }
                Bg::PwdLogin { key, add_new, res } => {
                    self.pwd_busy = false;
                    match res {
                        Ok(cred) => {
                            let acct = self.pwd_user.trim().to_string();
                            let custom_name = self.pwd_name.trim().to_string();
                            let identity = if key == "webdav" { drive::webdav_identity(&cred) } else { acct.clone() };
                            let id = self.login.add_account(&key, &cred, add_new, "password", &identity);
                            if key == "webdav" {
                                let display = if !custom_name.is_empty() {
                                    custom_name
                                } else {
                                    drive::webdav_server_label(&identity)
                                };
                                self.login.update_meta("webdav", &id, &display, "");
                            }
                            yunx::save_login(&self.login);
                            self.refresh_login();
                            let label = yunx::account_platforms()
                                .iter()
                                .find(|p| p.key == key)
                                .map(|p| p.label.to_string())
                                .unwrap_or_else(|| key.clone());
                            self.pwd_key.clear();
                            self.pwd_name.clear();
                            self.pwd_url.clear();
                            self.pwd_pass.clear();
                            self.pwd_user.clear();
                            self.pan_add_new = false;
                            let can_check = drive::platform_of_key(&key).map(drive::is_drive_platform).unwrap_or(false);
                            if can_check {
                                self.start_pan_refresh(ctx, Some((key.clone(), id)));
                                self.toast(
                                    if key == "webdav" {
                                        format!("{} 配置已保存，正在校验连接…", label)
                                    } else {
                                        format!("{} 登录成功，正在校验并获取账号信息…", label)
                                    },
                                    0,
                                );
                            } else {
                                self.toast(format!("{} 登录成功", label), 0);
                            }
                        }
                        Err(e) => {
                            self.toast(e, 1);
                        }
                    }
                }
                Bg::Preview { id: _id, name, res } => {
                    self.drive_previewing = None;
                    match res {
                        Ok(path) => match crate::open_preview_file(&path, &name) {
                            Ok(()) => self.toast(format!("已打开预览：{}（系统默认程序）", name), 0),
                            Err(e) => self.toast(format!("打开预览失败：{}（{}）", name, e), 1),
                        },
                        Err(e) => self.toast(format!("预览失败：{}", e), 1),
                    }
                }
                Bg::MoveDirs { gen, res } => {
                    if gen != self.move_gen {
                        continue;
                    }
                    if let Some(m) = self.move_ui.as_mut() {
                        m.busy = false;
                        match res {
                            Ok(dirs) => {
                                m.dirs = dirs;
                                m.err.clear();
                            }
                            Err(e) => m.err = e,
                        }
                    }
                }
                Bg::ShareDone { name, res } => {
                    if let Some(s) = self.share_dlg.as_mut() {
                        if s.name == name {
                            s.busy = false;
                            match res {
                                Ok(o) => {
                                    s.url = o.url;
                                    s.pwd = o.pwd;
                                    s.period = o.period_days;
                                    s.err.clear();
                                }
                                Err(e) => s.err = e,
                            }
                        }
                    }
                }
            }
        }
        self.poll_web_login(ctx);
        self.poll_upload(ctx);
        self.poll_pick(ctx);
        // 提示条自动消失
        if !self.notice.is_empty() {
            let now = ctx.input(|i| i.time);
            if self.notice != self.notice_last {
                self.notice_last = self.notice.clone();
                self.notice_since = now;
            }
            if now - self.notice_since > 4.0 {
                self.notice.clear();
                self.notice_last.clear();
            } else {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }
    }

    // ------------------------------------------------------------------ 网页登录（内嵌 WebView）

    fn open_web_login(&mut self, key: &str, new_account: bool, ctx: &egui::Context) {
        if self.pan_web.is_some() {
            self.toast("当前已有登录窗口，请先完成或取消", 1);
            return;
        }
        let Some(spec) = weblogin::spec_for(key) else {
            self.toast("该平台暂不支持网页登录", 1);
            return;
        };
        self.pan_add_new = new_account;
        match crate::web_login_open(spec.key, spec.url) {
            Ok(()) => {
                self.pan_web = Some(WebLogin { key: spec.key, started: Instant::now() });
                self.toast(format!("已打开 {} 登录窗口，请在窗口中完成登录", spec.label), 2);
                ctx.request_repaint();
            }
            Err(e) => self.toast(e, 1),
        }
    }

    fn poll_web_login(&mut self, ctx: &egui::Context) {
        let (key, started) = match &self.pan_web {
            Some(w) => (w.key, w.started),
            None => return,
        };
        let running = crate::web_login_running();
        if !running {
            // 刚 startActivity 时 Activity 还没 onCreate（running 尚未置 true），给一段启动宽限
            if started.elapsed() < Duration::from_millis(1500) {
                ctx.request_repaint_after(Duration::from_millis(150));
                return;
            }
            // 用户关闭了登录窗口，或窗口未能启动
            self.pan_web = None;
            self.pan_add_new = false;
            let label = weblogin::spec_for(key).map(|s| s.label.to_string()).unwrap_or_else(|| "账号".to_string());
            self.toast(format!("已取消 {} 网页登录", label), 2);
            return;
        }
        let cred = match weblogin::spec_for(key).map(|s| &s.probe) {
            Some(weblogin::Probe::Cookies { domains, required, any_of, keep }) => {
                let spec = weblogin::spec_for(key).unwrap();
                let mut urls: Vec<String> = vec![spec.url.to_string()];
                for d in domains.iter() {
                    urls.push(format!("https://{}/", d));
                }
                let raw = crate::web_login_cookies(&urls);
                compose_cookie(&raw, required, any_of, keep)
            }
            Some(weblogin::Probe::Script { parse, .. }) => {
                let raw = crate::web_login_script_raw();
                parse(&raw)
            }
            None => None,
        };
        if let Some(cred) = cred {
            let add_new = self.pan_add_new;
            self.pan_add_new = false;
            let label = weblogin::spec_for(key)
                .map(|s| s.label.to_string())
                .or_else(|| yunx::account_platforms().iter().find(|p| p.key == key).map(|p| p.label.to_string()))
                .unwrap_or_else(|| key.to_string());
            let id = self.login.add_account(key, &cred, add_new, "web", "");
            yunx::save_login(&self.login);
            self.refresh_login();
            if self.pan_edit_platform == key {
                self.pan_cookie_edit = self.login.get(key);
            }
            crate::web_login_close();
            self.pan_web = None;
            let can_check = drive::platform_of_key(key).map(drive::is_drive_platform).unwrap_or(false);
            if can_check {
                self.start_pan_refresh(ctx, Some((key.to_string(), id)));
                self.toast(format!("已通过网页登录获取 {} 登录信息，正在校验并获取账号信息…", label), 2);
            } else {
                self.toast(format!("已通过网页登录获取 {} 登录信息并保存", label), 0);
            }
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(400));
    }

    fn web_cancel(&mut self) {
        if self.pan_web.is_some() {
            crate::web_login_close();
            self.pan_web = None;
            self.toast("已取消登录", 2);
        }
    }

    fn start_pan_refresh(&mut self, ctx: &egui::Context, only: Option<(String, String)>) {
        let mut targets: Vec<(String, String, yunx::Platform, String)> = Vec::new();
        if let Some((key, id)) = only {
            if let Some(pl) = drive::platform_of_key(&key) {
                if drive::is_drive_platform(pl) {
                    if let Some(a) = self.login.accounts_of(&key).into_iter().find(|a| a.id == id) {
                        if !a.cookie.trim().is_empty() {
                            targets.push((key, id, pl, a.cookie.clone()));
                        }
                    }
                }
            }
        } else {
            for p in &self.plats {
                if let Some(pl) = drive::platform_of_key(p.key) {
                    if !drive::is_drive_platform(pl) {
                        continue;
                    }
                    if let Some(a) = self.login.accounts_of(p.key).into_iter().next() {
                        if !a.cookie.trim().is_empty() {
                            targets.push((p.key.to_string(), a.id.clone(), pl, a.cookie.clone()));
                        }
                    }
                }
            }
        }
        if targets.is_empty() {
            self.pan_info_busy = false;
            return;
        }
        self.pan_info_busy = true;
        let tx = self.tx.clone();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            for (key, id, pl, cred) in targets {
                let mut info = drive::account_info(pl, &cred);
                // 首次登录成功但容量暂缺时短退避重试（对齐主线 v1.23.1）
                if info.valid == Some(true) && info.total.unwrap_or(0) == 0 && !info.unlimited && drive::supports_quota_info(pl) {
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
            let _ = tx.send(Bg::PanInfo(out));
            c.request_repaint();
        });
    }

    /// 开始一次云盘登录：支持账密的平台弹账密登录框，其余走网页登录或手动 Cookie
    fn pan_begin_login(&mut self, ctx: &egui::Context, key: &str, new_account: bool) {
        self.pan_add_new = new_account;
        let pwd_supported = drive::platform_of_key(key).map(drive::supports_password_login).unwrap_or(false);
        if pwd_supported {
            self.pwd_key = key.to_string();
            self.pwd_name.clear();
            self.pwd_url.clear();
            self.pwd_user.clear();
            self.pwd_pass.clear();
            if key == "webdav" && !new_account {
                let (u, usr, pw, name) = drive::webdav_prefill(&self.login.get(key));
                self.pwd_name = name;
                self.pwd_url = u;
                self.pwd_user = usr;
                self.pwd_pass = pw;
            }
        } else if weblogin::spec_for(key).is_some() {
            self.open_web_login(key, new_account, ctx);
        } else {
            self.pan_edit_platform = key.to_string();
            self.pan_cookie_edit = if new_account { String::new() } else { self.login.get(key) };
        }
    }

    // ------------------------------------------------------------------ 网盘 / 分享：目录与操作

    fn cur_drive_platform(&self) -> Option<yunx::Platform> {
        match &self.stage {
            Stage::Drive(d) => Some(d.platform),
            _ => None,
        }
    }

    fn yunx_drive_open(&mut self, ctx: &egui::Context, pl: yunx::Platform) {
        if !drive::is_logged(pl) {
            self.toast(format!("{} 还没有登录，请先点「去登录」", pl.label()), 1);
            return;
        }
        self.tab = 1;
        self.drive_multi = false;
        self.drive_creating = false;
        self.drive_edit = None;
        self.drive_confirm_del.clear();
        self.drive_search.clear();
        self.more_menu_for = None;
        self.stage = Stage::Drive(DriveUi {
            platform: pl,
            trail: Vec::new(),
            files: Vec::new(),
            selected: HashSet::new(),
            error: String::new(),
        });
        self.drive_busy = true;
        self.list_gen = self.list_gen.wrapping_add(1);
        let gen = self.list_gen;
        let tx = self.tx.clone();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let res = drive::drive_list(pl, "");
            let _ = tx.send(Bg::DriveList { gen, res });
            c.request_repaint();
        });
    }

    fn yunx_leave_drive(&mut self) {
        self.stage = Stage::Idle;
        self.drive_busy = false;
        self.drive_edit = None;
        self.drive_confirm_del.clear();
        self.drive_creating = false;
        self.drive_multi = false;
        self.drive_search.clear();
        self.move_ui = None;
        self.share_dlg = None;
        self.more_menu_for = None;
    }

    /// 进入指定路径（网盘或分享）：重新列目录
    fn yunx_enter_dir(&mut self, ctx: &egui::Context, trail: Vec<(String, String)>) {
        match &mut self.stage {
            Stage::Drive(d) => {
                d.trail = trail;
                d.files.clear();
                d.selected.clear();
                d.error.clear();
                let dir = d.trail.last().map(|t| t.0.clone()).unwrap_or_default();
                let pl = d.platform;
                self.drive_edit = None;
                self.drive_confirm_del.clear();
                self.drive_busy = true;
                self.list_gen = self.list_gen.wrapping_add(1);
                let gen = self.list_gen;
                let tx = self.tx.clone();
                let c = ctx.clone();
                std::thread::spawn(move || {
                    let res = drive::drive_list(pl, &dir);
                    let _ = tx.send(Bg::DriveList { gen, res });
                    c.request_repaint();
                });
            }
            Stage::Share(s) => {
                s.trail = trail;
                s.files.clear();
                s.selected.clear();
                s.error.clear();
                let dir = s.trail.last().map(|t| t.0.clone()).unwrap_or_default();
                let mut shctx = s.ctx.clone();
                s.busy = true;
                self.list_gen = self.list_gen.wrapping_add(1);
                let gen = self.list_gen;
                let tx = self.tx.clone();
                let c = ctx.clone();
                std::thread::spawn(move || {
                    let res = match shctx.as_mut() {
                        Some(cx) => drive::share_list(cx, &dir),
                        None => Err("分享状态已失效，请重新解析".to_string()),
                    };
                    let _ = tx.send(Bg::ShareList { gen, res });
                    c.request_repaint();
                });
            }
            _ => {}
        }
    }

    fn yunx_refresh(&mut self, ctx: &egui::Context) {
        match &self.stage {
            Stage::Drive(d) => {
                let trail = d.trail.clone();
                self.yunx_enter_dir(ctx, trail);
            }
            Stage::Share(s) => {
                let trail = s.trail.clone();
                self.yunx_enter_dir(ctx, trail);
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------ 网盘上传 / 预览（对齐桌面端 v1.23.0）

    fn drive_dir_label(trail: &[(String, String)]) -> String {
        if trail.is_empty() {
            "根目录".to_string()
        } else {
            let mut s = String::from("我的网盘");
            for (_, n) in trail {
                s.push('/');
                s.push_str(n);
            }
            shorten_chars(&s, 30)
        }
    }

    /// 点击「上传文件」：记录当前网盘目录并打开系统文件选择器
    fn open_upload_picker(&mut self, ctx: &egui::Context) {
        let Stage::Drive(d) = &self.stage else {
            self.toast("请先进入个人网盘再上传文件", 1);
            return;
        };
        let p = d.platform;
        if !drive::supports_upload(p) {
            self.toast(format!("{}暂不支持上传", p.label()), 1);
            return;
        }
        let dir = d.trail.last().map(|t| t.0.clone()).unwrap_or_default();
        let label = Self::drive_dir_label(&d.trail);
        match crate::pick_files_open() {
            Ok(()) => {
                self.pick_pending = Some((p, dir, label, Instant::now()));
                ctx.request_repaint();
            }
            Err(e) => self.toast(e, 1),
        }
    }

    fn poll_pick(&mut self, ctx: &egui::Context) {
        let Some((p, dir, label, started)) = self.pick_pending.clone() else { return; };
        let running = crate::pick_files_running();
        if running {
            ctx.request_repaint_after(Duration::from_millis(200));
            return;
        }
        // startActivity 到 onCreate 之间有短暂延迟，给启动宽限
        if started.elapsed() < Duration::from_millis(1200) {
            ctx.request_repaint_after(Duration::from_millis(150));
            return;
        }
        self.pick_pending = None;
        match crate::pick_files_take() {
            Ok(paths) => {
                if !paths.is_empty() {
                    let files: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
                    self.drive_upload_submit_at(ctx, p, &dir, &label, files);
                }
            }
            Err(e) => self.toast(format!("选择文件失败：{}", e), 1),
        }
        ctx.request_repaint();
    }

    fn drive_upload_submit_at(
        &mut self,
        ctx: &egui::Context,
        p: yunx::Platform,
        dir: &str,
        dir_label: &str,
        files: Vec<PathBuf>,
    ) {
        if !drive::supports_upload(p) {
            self.toast(format!("{}暂不支持上传", p.label()), 1);
            return;
        }
        let mut valid: Vec<PathBuf> = Vec::new();
        let mut skipped_dir = 0usize;
        let mut skipped_missing = 0usize;
        for f in files {
            if f.is_file() {
                valid.push(f);
            } else if f.exists() {
                skipped_dir += 1;
            } else {
                skipped_missing += 1;
            }
        }
        if skipped_dir > 0 {
            self.toast(
                if valid.is_empty() {
                    format!("暂不支持上传文件夹（已忽略 {} 个），请选择文件或压缩后再上传", skipped_dir)
                } else {
                    format!("已忽略 {} 个文件夹（暂不支持上传文件夹）", skipped_dir)
                },
                1,
            );
        }
        if skipped_missing > 0 {
            self.toast(format!("有 {} 个文件不存在或无法读取，已跳过", skipped_missing), 1);
        }
        if valid.is_empty() {
            return;
        }
        let batch = UploadBatch {
            platform: p,
            dir: dir.to_string(),
            dir_label: dir_label.to_string(),
            files: valid,
        };
        if self.up_rx.is_some() {
            let n = batch.files.len();
            self.up_queue.push_back(batch);
            self.toast(format!("已加入上传队列（{} 个文件），上一批完成后自动开始", n), 0);
            ctx.request_repaint();
            return;
        }
        self.up_start(ctx, batch);
    }

    fn up_start(&mut self, ctx: &egui::Context, batch: UploadBatch) {
        let UploadBatch { platform, dir, dir_label, files } = batch;
        let tasks: Vec<UpTask> = files
            .iter()
            .map(|f| {
                let name = f
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "未命名文件".into());
                let size = std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
                UpTask {
                    name,
                    size,
                    sent: 0,
                    state: UpState::Queued,
                    last_tick: Instant::now(),
                    last_sent: 0,
                    speed: 0.0,
                }
            })
            .collect();
        let (tx, rx) = channel();
        self.up_rx = Some(rx);
        self.up_tasks = tasks;
        self.up_platform = Some(platform);
        self.up_dir = dir.clone();
        self.up_dir_label = dir_label;
        let cancel = Arc::new(AtomicBool::new(false));
        self.up_cancel = Some(cancel.clone());
        let ui = ctx.clone();
        std::thread::spawn(move || {
            let mut ok = 0usize;
            let mut fail = 0usize;
            let mut canceled_any = false;
            for (i, path) in files.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    canceled_any = true;
                    let _ = tx.send(UpMsg::FileDone { index: i, res: Err(drive::UPLOAD_CANCELED.into()) });
                    continue;
                }
                let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                let total = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                let c2 = cancel.clone();
                let tx2 = tx.clone();
                let mut last_emit = Instant::now() - Duration::from_millis(200);
                let res = drive::drive_upload(
                    platform,
                    &dir,
                    path,
                    &name,
                    &mut |sent| {
                        if last_emit.elapsed() >= Duration::from_millis(80) || sent >= total {
                            last_emit = Instant::now();
                            let _ = tx2.send(UpMsg::Progress { index: i, sent });
                            ui.request_repaint();
                        }
                    },
                    &|| c2.load(Ordering::Relaxed),
                );
                match &res {
                    Ok(()) => ok += 1,
                    Err(e) if e == drive::UPLOAD_CANCELED => canceled_any = true,
                    Err(_) => fail += 1,
                }
                let _ = tx.send(UpMsg::FileDone { index: i, res });
                ui.request_repaint();
            }
            let _ = tx.send(UpMsg::BatchDone { ok, fail, canceled: canceled_any });
            ui.request_repaint();
        });
    }

    fn yunx_refresh_dir_if(&mut self, ctx: &egui::Context, p: yunx::Platform, dir: &str) {
        let same = match &self.stage {
            Stage::Drive(d) => {
                d.platform == p && d.trail.last().map(|t| t.0.as_str()).unwrap_or("") == dir
            }
            _ => false,
        };
        if same {
            self.yunx_refresh(ctx);
        }
    }

    fn poll_upload(&mut self, ctx: &egui::Context) {
        let mut msgs: Vec<UpMsg> = Vec::new();
        let mut disc = false;
        if let Some(rx) = &self.up_rx {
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
        let mut finished: Option<(usize, usize, bool)> = None;
        let mut active_progress = false;
        for m in msgs {
            match m {
                UpMsg::Progress { index, sent } => {
                    active_progress = true;
                    if let Some(t) = self.up_tasks.get_mut(index) {
                        let now = Instant::now();
                        let dt = now.duration_since(t.last_tick).as_secs_f64();
                        if dt >= 0.25 {
                            let db = sent.saturating_sub(t.last_sent) as f64;
                            let inst = db / dt;
                            t.speed = if t.speed <= 0.0 { inst } else { t.speed * 0.55 + inst * 0.45 };
                            t.last_tick = now;
                            t.last_sent = sent;
                        }
                        t.sent = sent.min(t.size);
                        if matches!(t.state, UpState::Queued) {
                            t.state = UpState::Uploading;
                        }
                    }
                }
                UpMsg::FileDone { index, res } => {
                    if let Some(t) = self.up_tasks.get_mut(index) {
                        match res {
                            Ok(()) => {
                                t.sent = t.size;
                                t.state = UpState::Done;
                            }
                            Err(e) if e == drive::UPLOAD_CANCELED => t.state = UpState::Canceled,
                            Err(e) => t.state = UpState::Failed(e),
                        }
                        t.speed = 0.0;
                    }
                }
                UpMsg::BatchDone { ok, fail, canceled } => finished = Some((ok, fail, canceled)),
            }
        }
        if disc && finished.is_none() {
            for t in &mut self.up_tasks {
                if matches!(t.state, UpState::Uploading | UpState::Queued) {
                    t.state = UpState::Failed("上传线程意外结束".into());
                }
            }
            finished = Some((0, 0, false));
        }
        if let Some((ok, fail, canceled)) = finished {
            self.up_rx = None;
            self.up_cancel = None;
            if canceled {
                self.toast(format!("上传已取消（已完成 {} 个，失败 {} 个）", ok, fail), 2);
            } else if fail == 0 {
                self.toast(format!("上传完成：{} 个文件", ok), 0);
            } else if ok == 0 {
                self.toast(format!("上传失败：{} 个文件未上传成功", fail), 1);
            } else {
                self.toast(format!("上传结束：成功 {} 个，失败 {} 个", ok, fail), 2);
            }
            if let Some(p) = self.up_platform {
                let dir = self.up_dir.clone();
                if ok > 0 {
                    self.yunx_refresh_dir_if(ctx, p, &dir);
                    self.up_refresh_at = Some((Instant::now() + Duration::from_millis(2200), p, dir));
                }
            }
            if let Some(next) = self.up_queue.pop_front() {
                self.up_start(ctx, next);
            }
        }
        if let Some((due, p, dir)) = self.up_refresh_at.clone() {
            if Instant::now() >= due {
                self.up_refresh_at = None;
                self.yunx_refresh_dir_if(ctx, p, &dir);
            } else {
                ctx.request_repaint_after(Duration::from_millis(300));
            }
        }
        let active = self.up_rx.is_some()
            || self.up_tasks.iter().any(|t| matches!(t.state, UpState::Uploading | UpState::Queued));
        if active || active_progress {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }

    /// 顶部上传任务面板（竖屏自适应：任务名称与进度上下排布）
    fn upload_panel_ui(&mut self, ui: &mut egui::Ui, platform: yunx::Platform) {
        if self.up_tasks.is_empty() || self.up_platform != Some(platform) {
            return;
        }
        let active = self.up_rx.is_some()
            || self.up_tasks.iter().any(|t| matches!(t.state, UpState::Uploading | UpState::Queued));
        let total_n = self.up_tasks.len();
        let done_n = self.up_tasks.iter().filter(|t| matches!(t.state, UpState::Done)).count();
        let failed_n = self.up_tasks.iter().filter(|t| matches!(t.state, UpState::Failed(_))).count();
        let sum_done: u64 = self.up_tasks.iter().map(|t| t.sent).sum();
        let sum_total: u64 = self.up_tasks.iter().map(|t| t.size).sum();
        let overall = if sum_total > 0 { (sum_done as f64 / sum_total as f64) as f32 } else { 0.0 };
        let canceling = self
            .up_cancel
            .as_ref()
            .map(|c| c.load(Ordering::Relaxed))
            .unwrap_or(false);
        let mut cancel = false;
        let mut clear = false;
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(TRACK())
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    let title = if active { "正在上传" } else { "上传结果" };
                    ui.label(
                        RichText::new(format!("{} · {}", title, shorten_chars(&self.up_dir_label, 26)))
                            .size(12.5)
                            .strong()
                            .color(TEXT()),
                    );
                    let mut summary = format!("{}/{} 完成", done_n, total_n);
                    if failed_n > 0 {
                        summary.push_str(&format!(" · {} 失败", failed_n));
                    }
                    if !self.up_queue.is_empty() {
                        summary.push_str(&format!(" · 另有 {} 批排队", self.up_queue.len()));
                    }
                    pill(ui, &summary, ACCENT_BG(), ACCENT());
                    if active {
                        ui.label(RichText::new(format!("总进度 {:.0}%", overall * 100.0)).size(11.5).color(MUTED()));
                        let lbl = if canceling { "取消中…" } else { "取消上传" };
                        if small_btn(ui, lbl, 2) && !canceling {
                            cancel = true;
                        }
                    } else if small_btn(ui, "关闭", 2) {
                        clear = true;
                    }
                });
                ui.add_space(2.0);
                for (i, t) in self.up_tasks.iter().enumerate() {
                    if i >= 4 {
                        ui.label(RichText::new(format!("… 另有 {} 个文件", total_n - 4)).size(11.0).color(MUTED()));
                        break;
                    }
                    let frac = if t.size > 0 {
                        (t.sent as f32 / t.size as f32).clamp(0.0, 1.0)
                    } else if matches!(t.state, UpState::Done) {
                        1.0
                    } else {
                        0.0
                    };
                    let (bar_color, state_txt, state_color) = match &t.state {
                        UpState::Queued => (MUTED(), "排队中".to_string(), MUTED()),
                        UpState::Uploading => (
                            ACCENT(),
                            format!(
                                "{} / {} · {}",
                                util::fmt_bytes(t.sent),
                                util::fmt_bytes(t.size),
                                if t.speed > 1.0 { util::fmt_speed(t.speed) } else { "准备中".into() }
                            ),
                            ACCENT(),
                        ),
                        UpState::Done => (OK(), format!("已完成 · {}", util::fmt_bytes(t.size)), OK()),
                        UpState::Canceled => (MUTED(), "已取消".to_string(), MUTED()),
                        UpState::Failed(e) => (WARN(), shorten_chars(e, 34), WARN()),
                    };
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(RichText::new(shorten_chars(&t.name, 30)).size(12.0).color(TEXT())).truncate());
                        ui.label(RichText::new(state_txt).size(11.5).color(state_color));
                    });
                    let bw = (ui.available_width() - 4.0).max(80.0);
                    progress_bar(ui, frac, bw);
                    let _ = bar_color;
                }
                });
        if cancel {
            if let Some(c) = &self.up_cancel {
                c.store(true, Ordering::Relaxed);
            }
        }
        if clear {
            self.up_tasks.clear();
            self.up_platform = None;
        }
    }

    /// 网盘文件预览缓存路径（与桌面端一致：平台 + 条目 id 哈希 + 更新时间 + 文件名）
    fn drive_preview_cache_path(p: yunx::Platform, e: &drive::Entry) -> PathBuf {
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

    fn drive_preview_click(&mut self, ctx: &egui::Context, e: drive::Entry) {
        let Stage::Drive(d) = &self.stage else { return; };
        let p = d.platform;
        let kind = drive::preview_kind(&e.name).unwrap_or("文件");
        let cache = Self::drive_preview_cache_path(p, &e);
        let cached_ok = std::fs::metadata(&cache)
            .map(|m| e.size == 0 || m.len() == e.size)
            .unwrap_or(false);
        if cached_ok {
            match crate::open_preview_file(&cache, &e.name) {
                Ok(()) => self.toast(format!("已打开预览：{}（系统默认程序）", e.name), 0),
                Err(x) => self.toast(format!("打开预览失败：{}（{}）", e.name, x), 1),
            }
            return;
        }
        if self.drive_previewing.is_some() {
            self.toast("有文件正在加载预览，请稍候", 2);
            return;
        }
        self.drive_previewing = Some(e.id.clone());
        self.toast(format!("正在加载{}预览：{}…", kind, e.name), 2);
        let tx = self.tx.clone();
        let c = ctx.clone();
        let id = e.id.clone();
        let name = e.name.clone();
        std::thread::spawn(move || {
            let res = drive::drive_preview_fetch(p, &e, &cache).map(|_| cache.clone());
            let _ = tx.send(Bg::Preview { id, name, res });
            c.request_repaint();
        });
    }

    fn spawn_op(&mut self, ctx: &egui::Context, ok: &'static str, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
        self.drive_busy = true;
        let tx = self.tx.clone();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let res = f();
            let _ = tx.send(Bg::Op { ok: ok.to_string(), res });
            c.request_repaint();
        });
    }

    fn drive_mkdir(&mut self, ctx: &egui::Context) {
        let Stage::Drive(d) = &self.stage else { return; };
        let pl = d.platform;
        let parent = d.trail.last().map(|t| t.0.clone()).unwrap_or_default();
        let name = self.drive_new_name.trim().to_string();
        if name.is_empty() {
            self.toast("请输入文件夹名称", 1);
            return;
        }
        self.drive_creating = false;
        self.drive_new_name.clear();
        self.spawn_op(ctx, "已创建文件夹", move || drive::drive_mkdir(pl, &parent, &name));
    }

    fn drive_rename(&mut self, ctx: &egui::Context) {
        let Some((id, new_name)) = self.drive_edit.clone() else { return; };
        let Stage::Drive(d) = &self.stage else { return; };
        let pl = d.platform;
        let Some(e) = d.files.iter().find(|f| f.id == id).cloned() else { return; };
        let new_name = new_name.trim().to_string();
        if new_name.is_empty() {
            self.toast("请输入新名称", 1);
            return;
        }
        self.drive_edit = None;
        self.spawn_op(ctx, "已重命名", move || drive::drive_rename(pl, &e, &new_name));
    }

    fn drive_delete(&mut self, ctx: &egui::Context) {
        let Stage::Drive(d) = &self.stage else { return; };
        let pl = d.platform;
        let entries = std::mem::take(&mut self.drive_confirm_del);
        if entries.is_empty() {
            return;
        }
        self.spawn_op(ctx, "已删除", move || {
            for e in &entries {
                drive::drive_delete(pl, e)?;
            }
            Ok(())
        });
    }

    fn load_move_dirs(&mut self, ctx: &egui::Context) {
        let Some(pl) = self.cur_drive_platform() else { return; };
        let Some(m) = self.move_ui.as_mut() else { return; };
        m.busy = true;
        m.err.clear();
        let dir = m.trail.last().map(|t| t.0.clone()).unwrap_or_default();
        self.move_gen = self.move_gen.wrapping_add(1);
        let gen = self.move_gen;
        let tx = self.tx.clone();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let res = drive::drive_list(pl, &dir).map(|files| files.into_iter().filter(|f| f.is_dir).collect::<Vec<_>>());
            let _ = tx.send(Bg::MoveDirs { gen, res });
            c.request_repaint();
        });
    }

    fn open_move(&mut self, entries: Vec<drive::Entry>, ctx: &egui::Context) {
        if entries.is_empty() {
            return;
        }
        self.drive_confirm_del.clear();
        self.more_menu_for = None;
        self.move_ui = Some(MoveUi {
            entries,
            trail: Vec::new(),
            dirs: Vec::new(),
            busy: false,
            err: String::new(),
        });
        self.load_move_dirs(ctx);
    }

    fn start_share(&mut self, e: drive::Entry, ctx: &egui::Context) {
        let Some(pl) = self.cur_drive_platform() else { return; };
        self.drive_confirm_del.clear();
        self.more_menu_for = None;
        self.share_dlg = Some(ShareDlg {
            name: e.name.clone(),
            busy: true,
            url: String::new(),
            pwd: String::new(),
            period: 7,
            err: String::new(),
        });
        let tx = self.tx.clone();
        let c = ctx.clone();
        let name = e.name.clone();
        std::thread::spawn(move || {
            let res = drive::drive_share(pl, &[e], 7);
            let _ = tx.send(Bg::ShareDone { name, res });
            c.request_repaint();
        });
    }

    // ------------------------------------------------------------------ 下载构造

    fn spec_download(
        dest: PathBuf,
        label: String,
        resume: Option<TaskResume>,
        fetch: impl FnOnce() -> Result<drive::DlSpec, String> + Send + 'static,
    ) -> YunxDownload {
        YunxDownload {
            label,
            dest: dest.clone(),
            resume,
            run: Box::new(move |prog, cancel| {
                let spec = fetch()?;
                let (opts, threads, mirrors) = crate::settings::download_profile();
                let agent = download::new_agent();
                let cands = download::candidates_for(&spec.url, &mirrors);
                yunx::download_resume_opts(&agent, &cands, &dest, threads, prog, cancel, &spec.headers, &opts)
            }),
        }
    }

    pub(crate) fn direct_download(&self, url: &str, name: &str) -> YunxDownload {
        let name = if name.trim().is_empty() {
            let raw = url
                .split(&['?', '#'][..])
                .next()
                .unwrap_or(url)
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("download.bin");
            crate::ui::percent_decode(raw)
        } else {
            name.trim().to_string()
        };
        let dir = util::download_root().join("Other");
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join(crate::ui::safe_file_name(&name));
        let label = name.clone();
        let url = url.to_string();
        let resume = Some(TaskResume::Direct {
            url: url.clone(),
            name: name.clone(),
        });
        YunxDownload {
            label,
            dest: dest.clone(),
            resume,
            run: Box::new(move |prog, cancel| {
                let (opts, threads, mirrors) = crate::settings::download_profile();
                let agent = download::new_agent();
                let cands = download::candidates_for(&url, &mirrors);
                yunx::download_resume_opts(&agent, &cands, &dest, threads, prog, cancel, &[], &opts)
            }),
        }
    }

    pub(crate) fn video_download(&self, media: video::VideoMedia, title: &str) -> YunxDownload {
        let dir = util::download_root().join("Video");
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join(crate::ui::safe_file_name(&media.file_name));
        let label = if media.quality.is_empty() {
            title.to_string()
        } else {
            format!("{} · {}", title, media.quality)
        };
        let resume = Some(TaskResume::Video {
            url: media.url.clone(),
            file_name: media.file_name.clone(),
            quality: media.quality.clone(),
            headers: media.headers.clone(),
            is_hls: media.is_hls,
            title: title.to_string(),
            audio_url: media.audio_url.clone(),
        });
        YunxDownload {
            label,
            dest: dest.clone(),
            resume,
            run: Box::new(move |prog, cancel| {
                let (opts, threads, mirrors) = crate::settings::download_profile();
                if !media.audio_url.trim().is_empty() {
                    video::download_dash_merge(&media.url, &media.audio_url, &media.headers, &dest, prog, cancel, &opts)
                } else if media.is_hls {
                    video::download_hls(&media.url, &media.headers, &dest, prog, cancel, &opts)
                } else {
                    let agent = download::new_agent();
                    let cands = download::candidates_for(&media.url, &mirrors);
                    yunx::download_resume_opts(&agent, &cands, &dest, threads, prog, cancel, &media.headers, &opts)
                }
            }),
        }
    }

    fn cloud_dest(name: &str) -> PathBuf {
        let dir = util::download_root().join("Cloud");
        let _ = std::fs::create_dir_all(&dir);
        dir.join(crate::ui::safe_file_name(name))
    }

    /// 网盘条目下载：文件取直链；文件夹递归遍历后逐个下载（保留相对目录名）
    pub(crate) fn drive_entry_downloads(&self, platform: yunx::Platform, entries: &[drive::Entry]) -> Vec<YunxDownload> {
        let mut out = Vec::new();
        for e in entries {
            if e.is_dir {
                // 与桌面端一致：按「文件夹批量下载」递归枚举子目录并保留相对目录结构
                let root = drive::sanitize_component(&e.name);
                let (files, _errs) = drive::drive_walk_files(platform, &e.id, &root);
                for (rel, f) in files {
                    let flat = rel.replace('/', "__");
                    let dest = Self::cloud_dest(&flat);
                    let label = format!("{} · {}", f.name, util::fmt_bytes(f.size));
                    let f2 = f.clone();
                    let stored = StoredEntry::from_entry(&f2);
                    out.push(Self::spec_download(
                        dest,
                        label,
                        Some(TaskResume::Drive {
                            platform,
                            entry: stored,
                        }),
                        move || drive::drive_download(platform, &f2),
                    ));
                }
            } else {
                let dest = Self::cloud_dest(&e.name);
                let label = format!("{} · {}", e.name, util::fmt_bytes(e.size));
                let f = e.clone();
                let stored = StoredEntry::from_entry(&f);
                out.push(Self::spec_download(
                    dest,
                    label,
                    Some(TaskResume::Drive {
                        platform,
                        entry: stored,
                    }),
                    move || drive::drive_download(platform, &f),
                ));
            }
        }
        out
    }

    fn share_entry_downloads(&self, shctx: &drive::ShareCtx, entries: &[drive::Entry]) -> Vec<YunxDownload> {
        let mut out = Vec::new();
        for e in entries {
            if e.is_dir {
                // 分享目录递归下载：枚举子目录，扁平化为「根__子目录__文件」保存到 Cloud 目录
                let root = drive::sanitize_component(&e.name);
                let mut stack = vec![(e.id.clone(), root.clone(), e.clone())];
                while let Some((dir_id, prefix, cur)) = stack.pop() {
                    let mut cx = shctx.clone();
                    let _ = &cur;
                    let Ok(files) = drive::share_list(&mut cx, &dir_id) else { continue; };
                    for f in files {
                        let nm = drive::sanitize_component(&f.name);
                        if f.is_dir {
                            stack.push((f.id.clone(), format!("{}__{}", prefix, nm), f));
                        } else {
                            let dest = Self::cloud_dest(&format!("{}__{}", prefix, nm));
                            let label = format!("{} · {}", f.name, util::fmt_bytes(f.size));
                            let c2 = cx.clone();
                            let f2 = f.clone();
                            out.push(Self::spec_download(dest, label, None, move || drive::share_download(&c2, &f2)));
                        }
                    }
                }
            } else {
                let dest = Self::cloud_dest(&e.name);
                let label = format!("{} · {}", e.name, util::fmt_bytes(e.size));
                let c = shctx.clone();
                let f = e.clone();
                out.push(Self::spec_download(dest, label, None, move || drive::share_download(&c, &f)));
            }
        }
        out
    }

    // ------------------------------------------------------------------ 页面入口

    pub(crate) fn page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, actions: &mut Vec<YunxAction>) {
        let avail = ui.available_width();
        self.last_w = avail;
        // 顶部提示条：悬浮在内容之上，滚动到任何位置都能看到（文案、配色与桌面端一致）
        if !self.notice.is_empty() {
            let n = shorten_chars(&self.notice, 40);
            let max_w = (avail - 24.0).max(120.0);
            egui::Area::new(egui::Id::new("yunx_notice"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 10.0))
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(ACCENT_BG())
                        .stroke(Stroke::new(1.0, ACCENT().gamma_multiply(0.35)))
                        .corner_radius(CornerRadius::same(255))
                        .inner_margin(Margin::symmetric(14, 8))
                        .show(ui, |ui| {
                            ui.set_max_width(max_w);
                            ui.label(RichText::new(n).size(12.5).color(ACCENT()));
                        });
                });
        }
        // 侧栏分组（窄屏改为横向 chip；宽屏采用桌面端样式的左侧栏 + 全宽内容）
        let wide = avail >= 720.0;
        let mut new_tab: Option<u8> = None;
        if wide {
            let side_h = ui.available_height();
            let side_w = 176.0;
            let main_w = (avail - side_w - 12.0).max(240.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.allocate_ui_with_layout(
                    egui::Vec2::new(side_w, side_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(side_w);
                        egui::Frame::new()
                            .fill(crate::ui::SIDEBAR())
                            .stroke(Stroke::new(1.0_f32, crate::ui::BORDER()))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.set_min_height((side_h - 22.0).max(80.0));
                                crate::ui::sidebar_section(ui, "浏览");
                                if crate::ui::sidebar_item_icon(ui, NavIcon::Download, "解析下载", self.tab == 0) {
                                    new_tab = Some(0);
                                }
                                if crate::ui::sidebar_item_icon(ui, NavIcon::Account, "账号", self.tab == 1) {
                                    new_tab = Some(1);
                                }
                            });
                    },
                );
                ui.allocate_ui_with_layout(
                    egui::Vec2::new(main_w, side_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(main_w);
                        ui.set_min_height(side_h);
                        self.page_main(ui, ctx, actions);
                    },
                );
            });
        } else {
            // 窄屏页头：大标题 + 下划线页签（替代顶栏与分段胶囊）
            ui.label(RichText::new("YunX 下载").size(24.0).strong().color(TEXT()));
            ui.add_space(4.0);
            let labels: Vec<(String, bool)> = vec![
                ("解析下载".to_string(), self.tab == 0),
                ("账号".to_string(), self.tab == 1),
            ];
            if let Some(i) = crate::ui::underline_tab_rail(ui, "yunx_top_tabs", &labels) {
                let t = i as u8;
                if t == 0 && matches!(self.stage, Stage::Drive(_)) {
                    self.yunx_leave_drive();
                }
                new_tab = Some(t);
            }
        }
        if let Some(t) = new_tab {
            if t != self.tab {
                if t == 0 && matches!(self.stage, Stage::Drive(_)) {
                    self.yunx_leave_drive();
                }
                self.tab = t;
            }
        }
        if self.tab == 1 && !self.acc_entered {
            self.acc_entered = true;
            self.pan_info_loaded = true;
            self.start_pan_refresh(ctx, None);
        }
        ui.add_space(4.0);
        if !wide {
            self.page_main(ui, ctx, actions);
        }
        let w = modal_width(self.last_w.max(200.0));
        self.modals(ui, ctx, actions, w);
    }

    /// 主内容区：顶部「解析下载 / 账号」入口在窄屏固定于滚动区上方，仅下方内容独立滚动
    fn page_main(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, actions: &mut Vec<YunxAction>) {
        let scroll_id = if self.tab == 1 { "yunx_accounts_scroll" } else { "yunx_parse_scroll" };
        crate::ui::take_fling_delta(ui);
        egui::ScrollArea::vertical()
            .id_salt(scroll_id)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if self.tab == 1 {
                    if matches!(self.stage, Stage::Drive(_)) {
                        if let Stage::Drive(d) = std::mem::replace(&mut self.stage, Stage::Idle) {
                            self.drive_view(ui, ctx, actions, d);
                        }
                    } else {
                        self.accounts_view(ui, ctx, actions);
                    }
                } else {
                    self.parse_view(ui, ctx, actions);
                }
                ui.add_space(14.0);
            });
    }

    fn section_title(ui: &mut egui::Ui, text: &str) {
        ui.label(RichText::new(text).size(14.5).strong().color(TEXT()));
        ui.add_space(2.0);
    }

    // ------------------------------------------------------------------ 解析下载页（对应桌面端 yunx_view）

        fn parse_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, actions: &mut Vec<YunxAction>) {
        let avail = ui.available_width();
        if let Some(clip) = self.clip_hint.clone() {
            let mut use_it = false;
            let mut ignore = false;
            crate::ui::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    pill(ui, "剪贴板链接", ACCENT_BG(), ACCENT());
                    ui.add(
                        egui::Label::new(RichText::new(shorten_chars(&clip, 64)).size(12.0).color(BODY())).wrap(),
                    );
                });
                ui.add_space(4.0);
                if let Some(i) = btn_row(ui, ui.available_width(), &[("使用", 1), ("忽略", 2)]) {
                    match i {
                        0 => use_it = true,
                        _ => ignore = true,
                    }
                }
            });
            if use_it {
                self.input = clip;
                self.clip_hint = None;
                self.stage = Stage::Idle;
            } else if ignore {
                self.clip_hint = None;
            }
            ui.add_space(4.0);
        }
        ui.label(RichText::new("粘贴分享文本或直链").size(12.0).color(MUTED()));
        ui.add_space(4.0);
        let mut faved = self.yunx_is_fav(&self.input);
        let mut start_parse = false;
        let mut clear = false;
        let mut toggle_fav = false;
        crate::ui::hero_card(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut self.input)
                    .frame(false)
                    .hint_text(
                        RichText::new("例如：https://pan.quark.cn/s/xxxx 提取码：abcd\n或：https://www.bilibili.com/video/BV... / 抖音 / 快手 / 小红书 / 微博 / AcFun / Pixiv 分享链接")
                            .size(12.5)
                            .color(MUTED()),
                    )
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(8.0);
            let (line, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
            ui.painter().rect_filled(line, 0.0, BORDER());
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if crate::ui::pill_btn(ui, "清空", false) {
                    clear = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if crate::ui::pill_btn(ui, "解析", true) {
                        start_parse = true;
                    }
                    let fav_label = if faved { "★ 已收藏" } else { "★ 收藏" };
                    if crate::ui::pill_btn(ui, fav_label, false) {
                        toggle_fav = true;
                    }
                });
            });
        });
        if clear {
            self.input.clear();
            self.stage = Stage::Idle;
            self.parsing = false;
            self.gen = self.gen.wrapping_add(1);
        }
        if toggle_fav {
            let inp = self.input.clone();
            self.yunx_toggle_fav(&inp, "");
        }
        if start_parse {
            self.start_parse(ctx);
        }
        faved = self.yunx_is_fav(&self.input);
        let _ = faved;

        ui.add_space(4.0);
        let stage = std::mem::replace(&mut self.stage, Stage::Idle);
        match stage {
            Stage::Idle => {}
            Stage::Parsing(msg) => {
                ui.horizontal(|ui| {
                    pill(ui, "解析中", SKY_BG(), SKY());
                    ui.label(RichText::new(&msg).size(12.5).color(MUTED()));
                });
                self.stage = Stage::Parsing(msg);
            }
            Stage::Error(e) => {
                let url = yunx::detect(&self.input).url;
                crate::ui::card(ui, |ui| {
                    ui.label(RichText::new("无法解析").size(14.0).strong().color(WARN()));
                    ui.add(egui::Label::new(RichText::new(e.as_str()).size(12.0).color(BODY())).wrap());
                    if url.starts_with("http") && small_btn(ui, "打开链接 ↗", 2) {
                        actions.push(YunxAction::OpenUrl(url.clone()));
                    }
                });
                self.stage = Stage::Error(e);
            }
            Stage::Direct { url } => {
                let faved = self.favs.iter().any(|f| f.url == url);
                let fav_label = if faved { "★ 已收藏" } else { "★ 收藏" };
                let mut dl = false;
                let mut fav = false;
                crate::ui::card(ui, |ui| {
                    pill(ui, "直链 / GitHub", ACCENT_BG(), ACCENT());
                    ui.add(egui::Label::new(RichText::new(shorten_chars(&url, 78)).size(12.0).color(TEXT())).wrap());
                    ui.add_space(4.0);
                    ui.label(RichText::new("保存文件名：").size(12.0).color(MUTED()));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.filename)
                            .desired_width(f32::INFINITY)
                            .font(egui::TextStyle::Monospace),
                    );
                    ui.add_space(2.0);
                    let btns: Vec<(&str, u8)> = vec![("开始下载", 1), (fav_label, if faved { 2 } else { 0 })];
                    if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                        match i {
                            0 => dl = true,
                            _ => fav = true,
                        }
                    }
                    ui.label(RichText::new("保存到 系统「下载」/Armory").size(11.5).color(MUTED()));
                });
                if fav {
                    let t = self.filename.clone();
                    self.yunx_toggle_fav(&url, &t);
                }
                if dl {
                    let name = self.filename.clone();
                    let job = self.direct_download(&url, &name);
                    actions.push(YunxAction::Submit(job));
                }
                self.stage = Stage::Direct { url };
            }
            Stage::Video(v) => {
                let mut dl_idx: Option<usize> = None;
                let mut dl_all = false;
                let mut open_u = false;
                let is_all_img = v.medias.iter().all(|m| m.kind == video::MediaKind::Image);
                crate::ui::card(ui, |ui| {
                    let pl_label = v.platform.label();
                    let kind_lbl = if is_all_img { "图文" } else { "视频" };
                    ui.horizontal_wrapped(|ui| {
                        pill(ui, pl_label, SKY_BG(), SKY());
                        pill(ui, kind_lbl, ACCENT_BG(), ACCENT());
                    });
                    ui.add(egui::Label::new(RichText::new(&v.title).size(15.0).strong().color(TEXT())).wrap());
                    ui.add_space(4.0);
                    if !v.author.is_empty() {
                        ui.label(RichText::new(format!("作者：{}", v.author)).size(12.0).color(BODY()));
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("共 {} 项", v.medias.len())).size(12.0).color(MUTED()));
                        ui.label(RichText::new("保存到 系统「下载」/Armory").size(11.5).color(MUTED()));
                    });
                    if !v.text.is_empty() && v.text != v.title {
                        ui.add(egui::Label::new(RichText::new(shorten_chars(&v.text, 180)).size(12.0).color(BODY())).wrap());
                    }
                    if !v.notice.is_empty() {
                        ui.add_space(2.0);
                        ui.label(RichText::new(&v.notice).size(11.5).color(WARN()));
                    }
                    ui.add_space(6.0);
                    for (i, m) in v.medias.iter().enumerate() {
                        egui::Frame::new()
                            .fill(TRACK())
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let is_img = m.kind == video::MediaKind::Image;
                                pill(
                                    ui,
                                    if is_img { "图片" } else if m.is_hls { "HLS" } else { "视频" },
                                    if is_img { SKY_BG() } else { ACCENT_BG() },
                                    if is_img { SKY() } else { ACCENT() },
                                );
                                ui.add(
                                    egui::Label::new(RichText::new(shorten_chars(&m.file_name, 56)).size(13.0).strong().color(TEXT())).wrap(),
                                );
                                let mut meta = m.quality.clone();
                                if m.size > 0 {
                                    if !meta.is_empty() {
                                        meta.push_str(" · ");
                                    }
                                    meta.push_str(&util::fmt_bytes(m.size as u64));
                                }
                                ui.label(RichText::new(meta).size(11.5).color(MUTED()));
                                if small_btn(ui, "下载", 1) {
                                    dl_idx = Some(i);
                                }
                            });
                        ui.add_space(4.0);
                    }
                    let btns: Vec<(&str, u8)> = if v.medias.len() > 1 {
                        vec![("全部下载", 1), ("打开原链接 ↗", 2)]
                    } else {
                        vec![("打开原链接 ↗", 2)]
                    };
                    if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                        if v.medias.len() > 1 {
                            match i {
                                0 => dl_all = true,
                                _ => open_u = true,
                            }
                        } else {
                            open_u = true;
                        }
                    }
                    ui.label(RichText::new("下载任务可在「任务日志」查看进度 / 暂停 / 取消").size(11.0).color(MUTED()));
                });
                if open_u {
                    actions.push(YunxAction::OpenUrl(v.url.clone()));
                }
                if let Some(i) = dl_idx {
                    if let Some(m) = v.medias.get(i).cloned() {
                        actions.push(YunxAction::Submit(self.video_download(m, &v.title)));
                    }
                }
                if dl_all {
                    for m in v.medias.iter().cloned() {
                        actions.push(YunxAction::Submit(self.video_download(m, &v.title)));
                    }
                }
                self.stage = Stage::Video(v);
            }
            Stage::Share(s) => {
                self.share_view(ui, ctx, actions, s);
            }
            Stage::Drive(d) => {
                // 从网盘页切走后的残留状态：放回并切到账号页展示
                self.stage = Stage::Drive(d);
                self.tab = 1;
            }
        }

        // 我的收藏
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("我的收藏").size(14.0).strong().color(TEXT()));
            pill(ui, &format!("{}", self.favs.len()), ACCENT_BG(), ACCENT());
        });
        ui.add_space(2.0);
        if self.favs.is_empty() {
            pill(ui, "暂无收藏", TRACK(), MUTED());
        } else {
            let favs = self.favs.clone();
            let mut remove_idx: Option<usize> = None;
            let mut reparse: Option<String> = None;
            let mut open_u: Option<String> = None;
            let old_item_spacing = ui.spacing().item_spacing;
            ui.spacing_mut().item_spacing.y = 6.0;
            for (i, f) in favs.iter().enumerate() {
                crate::ui::card(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(format!("★ {}", f.title)).size(13.0).strong().color(TEXT())).truncate());
                    ui.add_space(2.0);
                    ui.horizontal_wrapped(|ui| {
                        pill(ui, &f.platform, TRACK(), BODY());
                        if !f.passcode.is_empty() {
                            pill(ui, &format!("提取码 {}", f.passcode), WARN_BG(), WARN());
                        }
                    });
                    let btns: Vec<(&str, u8)> = vec![("解析", 1), ("打开 ↗", 2), ("删除", 2)];
                    if let Some(b) = btn_row(ui, ui.available_width(), &btns) {
                        match b {
                            0 => {
                                let inp = if f.passcode.is_empty() {
                                    f.url.clone()
                                } else {
                                    format!("{}\n提取码：{}", f.url, f.passcode)
                                };
                                reparse = Some(inp);
                            }
                            1 => open_u = Some(f.url.clone()),
                            _ => remove_idx = Some(i),
                        }
                    }
                    ui.add(egui::Label::new(RichText::new(shorten_chars(&f.url, 88)).size(11.0).color(MUTED())).truncate());
                    ui.label(RichText::new(format!("收藏于 {}", f.time)).size(11.0).color(MUTED()));
                });
            }
            ui.spacing_mut().item_spacing = old_item_spacing;
            if let Some(i) = remove_idx {
                if i < self.favs.len() {
                    self.favs.remove(i);
                    yunx::save_favs(&self.favs);
                    self.toast("已从收藏移除", 2);
                }
            }
            if let Some(u) = open_u {
                actions.push(YunxAction::OpenUrl(u));
            }
            if let Some(inp) = reparse {
                self.input = inp;
                self.start_parse(ctx);
            }
        }
    }

    // ------------------------------------------------------------------ 分享浏览（对应桌面端 yunx_share_view）

    fn share_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, actions: &mut Vec<YunxAction>, s: ShareUi) {
        let mut enter: Option<(String, String)> = None;
        let mut goto: Option<Vec<(String, String)>> = None;
        let mut refresh = false;
        let mut toggle_all = false;
        let mut sel_change: Option<(String, bool)> = None;
        let mut dl: Vec<drive::Entry> = Vec::new();
        let mut save_sel: Vec<drive::Entry> = Vec::new();
        let mut open_url = false;
        let mut go_accounts = false;
        let mut fav_toggle = false;
        {
            let logged = drive::is_logged(s.platform);
            let drive_busy = self.drive_busy;
            let faved = self.favs.iter().any(|f| f.url == s.url);
            let avail = ui.available_width();
            crate::ui::card(ui, |ui| {
                let pl_label = s.platform.label();
                ui.horizontal_wrapped(|ui| {
                    pill(ui, pl_label, TRACK(), BODY());
                    ui.add(egui::Label::new(RichText::new(shorten_chars(&s.url, 52)).size(12.0).color(BODY())).truncate());
                });
                let fav_label = if faved { "★ 已收藏" } else { "★ 收藏" };
                let btns: Vec<(&str, u8)> = vec![("打开分享页 ↗", 2), (fav_label, if faved { 2 } else { 0 })];
                if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                    match i {
                        0 => open_url = true,
                        _ => fav_toggle = true,
                    }
                }
                ui.label(RichText::new(format!("共 {} 项", s.files.len())).size(12.0).color(MUTED()));
                if !logged {
                    egui::Frame::new()
                        .fill(SKY_BG())
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                pill(ui, "未登录", SKY_BG(), SKY());
                                ui.label(
                                    RichText::new(format!(
                                        "可浏览{}分享目录；下载直链与转存需要先到账号页对{}网页登录。",
                                        pl_label, pl_label
                                    ))
                                    .size(11.5)
                                    .color(BODY()),
                                );
                            });
                            if small_btn(ui, "去登录", 0) {
                                go_accounts = true;
                            }
                        });
                }
                // 面包屑
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let root_sel = s.trail.is_empty();
                    if ui
                        .selectable_label(root_sel, RichText::new("分享根目录").size(12.5).color(if root_sel { ACCENT() } else { BODY() }))
                        .clicked()
                        && !root_sel
                    {
                        goto = Some(Vec::new());
                    }
                    for (i, (_id, name)) in s.trail.iter().enumerate() {
                        ui.label(RichText::new("/").size(12.5).color(MUTED()));
                        let last = i + 1 == s.trail.len();
                        if ui
                            .selectable_label(last, RichText::new(shorten_chars(name, 18)).size(12.5).color(if last { ACCENT() } else { BODY() }))
                            .clicked()
                            && !last
                        {
                            goto = Some(s.trail[..=i].to_vec());
                        }
                    }
                });
                let btns: Vec<(&str, u8)> = if s.trail.is_empty() {
                    vec![("刷新", 2)]
                } else {
                    vec![("刷新", 2), ("↑ 上一级", 0)]
                };
                if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                    if i == 0 {
                        refresh = true;
                    } else {
                        goto = Some(s.trail[..s.trail.len() - 1].to_vec());
                    }
                }
                let sel_files: Vec<drive::Entry> = s.files.iter().filter(|f| s.selected.contains(&f.id) && !f.is_dir).cloned().collect();
                let sel_all: Vec<drive::Entry> = s.files.iter().filter(|f| s.selected.contains(&f.id)).cloned().collect();
                let dl_lbl = if sel_files.is_empty() {
                    "下载所选".to_string()
                } else {
                    format!("下载所选（{} 个文件）", sel_files.len())
                };
                let sv_lbl = if sel_all.is_empty() {
                    "转存所选到我的网盘（根目录）".to_string()
                } else {
                    format!("转存所选 {} 项到我的网盘（根目录）", sel_all.len())
                };
                let btns: Vec<(&str, u8)> = vec![
                    ("全选 / 取消全选", 2),
                    (&dl_lbl, if sel_files.is_empty() { 0 } else { 1 }),
                    (&sv_lbl, if sel_all.is_empty() { 0 } else { 1 }),
                ];
                let widths: Vec<f32> = btns.iter().map(|(l, _)| btn_width(ui, l)).collect();
                flow_row(ui, avail, &widths, 8.0, |ui, i| {
                    if small_btn(ui, btns[i].0, btns[i].1) {
                        match i {
                            0 => toggle_all = true,
                            1 if !sel_files.is_empty() => dl = sel_files.clone(),
                            2 if !sel_all.is_empty() => save_sel = sel_all.clone(),
                            _ => {}
                        }
                    }
                });
                if drive_busy || s.busy {
                    pill(ui, "处理中…", ACCENT_BG(), ACCENT());
                }
                if !s.error.is_empty() {
                    egui::Frame::new()
                        .fill(WARN_BG())
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(egui::Label::new(RichText::new(&s.error).size(11.5).color(WARN())).wrap());
                        });
                }
                ui.add_space(2.0);
                if s.files.is_empty() {
                    ui.label(
                        RichText::new(if s.busy {
                            "正在读取目录…"
                        } else if s.error.is_empty() {
                            "这个目录是空的"
                        } else {
                            ""
                        })
                        .size(12.5)
                        .color(MUTED()),
                    );
                }
                for f in &s.files {
                    let mut checked = s.selected.contains(&f.id);
                    // 竖屏自适应：复选框在左，名称 / 元信息与按钮分两行排在右侧，避免长文件名把按钮挤出屏幕
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            if ui.checkbox(&mut checked, "").changed() {
                                sel_change = Some((f.id.clone(), checked));
                            }
                        });
                        ui.vertical(|ui| {
                            let w = (ui.available_width() - 2.0).max(140.0);
                            ui.set_width(w);
                            if f.is_dir {
                                if ui
                                    .add(
                                        egui::Label::new(RichText::new(shorten_chars(&f.name, 40)).size(12.5).color(TEXT()))
                                            .wrap()
                                            .sense(egui::Sense::click()),
                                    )
                                    .clicked()
                                {
                                    enter = Some((f.id.clone(), f.name.clone()));
                                }
                                ui.horizontal_wrapped(|ui| {
                                    pill(ui, "文件夹", TRACK(), MUTED());
                                    if small_btn(ui, "进入", 0) {
                                        enter = Some((f.id.clone(), f.name.clone()));
                                    }
                                });
                            } else {
                                ui.add(egui::Label::new(RichText::new(shorten_chars(&f.name, 44)).size(12.5).color(TEXT())).wrap());
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new(yunx::human_size(f.size)).size(11.5).color(MUTED()));
                                    if small_btn(ui, "下载", 0) {
                                        dl = vec![f.clone()];
                                    }
                                });
                            }
                        });
                    });
                    ui.separator();
                }
            });
        }
        let shctx = s.ctx.clone();
        let url = s.url.clone();
        let platform = s.platform;
        let trail = s.trail.clone();
        let first_name = s.files.first().map(|f| f.name.clone());
        self.stage = Stage::Share(s);
        if fav_toggle {
            let inp = if self.input.contains(&url) { self.input.clone() } else { url.clone() };
            let title = first_name.unwrap_or_else(|| format!("{} · {}", platform.label(), url));
            self.yunx_toggle_fav(&inp, &title);
        }
        if !dl.is_empty() {
            if let Some(cx) = &shctx {
                for job in self.share_entry_downloads(cx, &dl) {
                    actions.push(YunxAction::Submit(job));
                }
                self.toast(format!("已加入下载：{} 项", dl.len()), 0);
            }
        }
        if !save_sel.is_empty() {
            if let Some(cx) = &shctx {
                let c = cx.clone();
                let ent = save_sel.clone();
                self.spawn_op(ctx, "已转存到我的网盘（根目录）", move || drive::share_save(&c, &ent, ""));
            }
        }
        if let Some((id, name)) = enter {
            let mut t = trail.clone();
            t.push((id, name));
            self.yunx_enter_dir(ctx, t);
            return;
        }
        if let Some(t) = goto {
            self.yunx_enter_dir(ctx, t);
            return;
        }
        if let Some((id, on)) = sel_change {
            if let Stage::Share(su) = &mut self.stage {
                if on {
                    su.selected.insert(id);
                } else {
                    su.selected.remove(&id);
                }
            }
        }
        if toggle_all {
            if let Stage::Share(su) = &mut self.stage {
                if su.selected.len() == su.files.len() && !su.files.is_empty() {
                    su.selected.clear();
                } else {
                    su.selected = su.files.iter().map(|f| f.id.clone()).collect();
                }
            }
        }
        if refresh {
            self.yunx_refresh(ctx);
            return;
        }
        if open_url {
            actions.push(YunxAction::OpenUrl(url));
        }
        if go_accounts {
            self.stage = Stage::Idle;
            self.tab = 1;
        }
    }

    // ------------------------------------------------------------------ 账号页（对应桌面端 yunx_accounts_view）

    fn accounts_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, _actions: &mut Vec<YunxAction>) {
        let avail = ui.available_width();
        Self::section_title(ui, "云盘账号");
        let logged_n = self.login.logged_count(&self.plats);
        let mut refresh_click = false;
        ui.horizontal(|ui| {
            pill(ui, &format!("已登录 {}/{}", logged_n, self.plats.len()), ACCENT_BG(), ACCENT());
            if self.pan_info_busy {
                pill(ui, "正在刷新账号信息…", SKY_BG(), SKY());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if small_btn(ui, "刷新", 2) && !self.pan_info_busy {
                    refresh_click = true;
                }
            });
        });
        if refresh_click {
            self.pan_infos.clear();
            self.start_pan_refresh(ctx, None);
        }
        ui.add_space(4.0);

        let mut toggle: Option<String> = None;
        let mut save_p: Option<(String, String)> = None;
        let mut web_start: Option<String> = None;
        let mut drive_open: Option<String> = None;
        let mut modal_open: Option<String> = None;
        let mut modal_account: Option<String> = None;
        let mut enter_account: Option<(String, String)> = None;
        let mut web_cancel = false;
        let mut cancel = false;

        let active_key: Option<&'static str> = self.pan_web.as_ref().map(|w| w.key);
        let mut plats = self.plats.clone();
        plats.sort_by_key(|p| if self.login.logged_in(p.key) { 0 } else { 1 });
        let video_plats = yunx::video_account_platforms();
        let video_logged_n = self.login.logged_count(&video_plats);
        let video_total = video_plats.len();
        let all_plats: Vec<(yunx::AccountPlatform, bool)> = plats
            .iter()
            .map(|p| (p.clone(), false))
            .chain(video_plats.iter().map(|p| (p.clone(), true)))
            .collect();
        let mut video_header_shown = false;
        let old_item_spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing.y = 6.0;
        for (p, is_video) in &all_plats {
            let p = p;
            if *is_video && !video_header_shown {
                video_header_shown = true;
                ui.add_space(10.0);
                Self::section_title(ui, "视频账号");
                ui.horizontal_wrapped(|ui| {
                    pill(ui, &format!("已登录 {}/{}", video_logged_n, video_total), ACCENT_BG(), ACCENT());
                });
                ui.add_space(4.0);
            }
            let key = p.key;
            let logged = self.login.logged_in(key);
            let editing = self.pan_edit_platform == key;
            let web_supported = weblogin::spec_for(key).is_some();
            let can_drive = drive::platform_of_key(key).map(drive::is_drive_platform).unwrap_or(false);
            let pwd_supported = drive::platform_of_key(key).map(drive::supports_password_login).unwrap_or(false);
            let web_active = active_key == Some(key);
            let other_web_active = active_key.is_some() && !web_active;
            let accounts = self.login.accounts_of(key);
            let primary = accounts.first().cloned();
            let primary_id = self.login.primary_id(key);
            let info = primary.as_ref().and_then(|a| self.pan_infos.get(&a.id).cloned());
            let invalid = info.as_ref().and_then(|i| i.valid) == Some(false);
            let side_by_side = accounts.len() > 1 && self.login.side_by_side(key) && !editing && !web_active;
            if side_by_side {
                for a in &accounts {
                    let is_primary = a.id == primary_id;
                    let ainfo = self.pan_infos.get(&a.id).cloned();
                    let ainvalid = ainfo.as_ref().and_then(|i| i.valid) == Some(false);
                    card_stroke(ui, ainvalid, false, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            platform_logo(ui, key, p.label, 34.0);
                            ui.label(RichText::new(p.label).size(14.0).strong().color(TEXT()));
                            pill(ui, "已登录", OK_BG(), OK());
                            if is_primary {
                                pill(ui, "主账号", ACCENT_BG(), ACCENT());
                            } else {
                                pill(ui, "子账号", TRACK(), MUTED());
                            }
                        });
                        let name = {
                            let n = a.display_name();
                            if n.is_empty() {
                                "已登录账号".to_string()
                            } else if a.remark.trim().is_empty() && a.nickname.trim().is_empty() {
                                drive::mask_account(&n)
                            } else {
                                n
                            }
                        };
                        let acct_txt = {
                            let acc = ainfo
                                .as_ref()
                                .map(|i| i.account.clone())
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| a.account.clone());
                            if acc.trim().is_empty()
                                || (key == "webdav" && (acc.starts_with("http://") || acc.starts_with("https://")))
                            {
                                String::new()
                            } else {
                                format!("· {}", drive::mask_account(&acc))
                            }
                        };
                        let usage = ainfo.as_ref().and_then(|inf| match (inf.used, inf.total) {
                            (Some(used), Some(total)) if total > 0 => Some((used, total)),
                            _ => None,
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(name).size(13.0).strong().color(TEXT()));
                            if !acct_txt.is_empty() {
                                ui.label(RichText::new(acct_txt).size(11.5).color(MUTED()));
                            }
                            if ainvalid {
                                pill(ui, "登录态失效", WARN_BG(), WARN());
                            }
                        });
                        if let Some((used, total)) = usage {
                            let frac = (used as f64 / total as f64).clamp(0.0, 1.0) as f32;
                            ui.horizontal_wrapped(|ui| {
                                progress_bar(ui, frac, 84.0);
                                ui.label(
                                    RichText::new(format!(
                                        "已用 {} / {}（{:.0}%）",
                                        util::fmt_bytes(used),
                                        util::fmt_bytes(total),
                                        frac * 100.0
                                    ))
                                    .size(11.0)
                                    .color(MUTED()),
                                );
                            });
                        }
                        ui.add_space(4.0);
                        let btns: Vec<(&str, u8)> = if can_drive {
                            vec![("进入网盘", 1), ("更多", 2)]
                        } else {
                            vec![("账号信息", 0), ("更多", 2)]
                        };
                        if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                            if i == 0 && can_drive {
                                enter_account = Some((key.to_string(), a.id.clone()));
                            } else {
                                modal_open = Some(key.to_string());
                                modal_account = Some(a.id.clone());
                            }
                        }
                    });
                }
                continue;
            }
            card_stroke_pad(ui, invalid, editing || web_active, 14.0, 7.0, |ui| {
                // 对齐桌面端：左侧图标 + 中间两行文本（平台名/说明或账号），右侧按钮垂直居中
                let desc = if *is_video {
                    "自动获取登录 Cookie"
                } else if pwd_supported && web_supported {
                    "支持账号密码或网页登录"
                } else if web_supported {
                    "登录后自动获取登录态"
                } else if key == "webdav" {
                    "填写地址与账号密码"
                } else if pwd_supported {
                    "使用官方账号密码登录"
                } else if key == "chengtong" {
                    "使用官方账号密码登录"
                } else if key == "guangya" {
                    "使用官方账号登录"
                } else {
                    "暂不支持网页登录"
                };
                let gap = ui.spacing().item_spacing.x;
                let (reserve, n_btn) = if web_active {
                    (btn_fit_width(ui, "取消登录", 2), 1usize)
                } else if logged {
                    let w1 = btn_fit_width(ui, "更多", 2);
                    let (lbl, kind) = if can_drive { ("进入网盘", 1u8) } else { ("账号信息", 0u8) };
                    (w1 + btn_fit_width(ui, lbl, kind), 2usize)
                } else if web_supported || pwd_supported {
                    (btn_fit_width(ui, "去登录", 1), 1usize)
                } else {
                    (0.0, 0usize)
                };
                ui.horizontal(|ui| {
                    let (chip_slot, _) =
                        ui.allocate_exact_size(Vec2::splat(34.0), egui::Sense::hover());
                    let text_w = (ui.available_width()
                        - if n_btn > 0 { gap * (n_btn as f32 + 1.0) + reserve } else { 0.0 })
                        .max(90.0);
                    let text_col = ui.allocate_ui_with_layout(
                        Vec2::new(text_w, 32.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(text_w);
                            ui.set_min_height(32.0);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(p.label).size(13.5).strong().color(TEXT()));
                                if logged && accounts.len() > 1 {
                                    pill(ui, &format!("{} 个账号", accounts.len()), ACCENT_BG(), ACCENT());
                                }
                            });
                            if logged {
                                if let Some(a) = &primary {
                                    let name = {
                                        let n = a.display_name();
                                        if n.is_empty() {
                                            "已登录账号".to_string()
                                        } else if a.remark.trim().is_empty() && a.nickname.trim().is_empty() {
                                            drive::mask_account(&n)
                                        } else {
                                            n
                                        }
                                    };
                                    let acct_txt = {
                                        let acc = info
                                            .as_ref()
                                            .map(|i| i.account.clone())
                                            .filter(|s| !s.is_empty())
                                            .unwrap_or_else(|| a.account.clone());
                                        if acc.trim().is_empty()
                                            || (key == "webdav" && (acc.starts_with("http://") || acc.starts_with("https://")))
                                        {
                                            String::new()
                                        } else {
                                            format!("· {}", drive::mask_account(&acc))
                                        }
                                    };
                                    let usage = info.as_ref().and_then(|inf| match (inf.used, inf.total) {
                                        (Some(used), Some(total)) if total > 0 => Some((used, total)),
                                        _ => None,
                                    });
                                    ui.horizontal(|ui| {
                                        ui.add(egui::Label::new(RichText::new(name).size(13.0).strong().color(TEXT())).truncate());
                                        if !acct_txt.is_empty() {
                                            ui.add(egui::Label::new(RichText::new(acct_txt).size(11.5).color(MUTED())).truncate());
                                        }
                                        if invalid {
                                            pill(ui, "登录态失效", WARN_BG(), WARN());
                                        }
                                        if let Some((used, total)) = usage {
                                            let frac = (used as f64 / total as f64).clamp(0.0, 1.0) as f32;
                                            progress_bar(ui, frac, 56.0);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!(
                                                        "已用 {} / {}（{:.0}%）",
                                                        util::fmt_bytes(used),
                                                        util::fmt_bytes(total),
                                                        frac * 100.0
                                                    ))
                                                    .size(11.0)
                                                    .color(MUTED()),
                                                )
                                                .truncate(),
                                            );
                                        }
                                    });
                                }
                            } else {
                                ui.add(
                                    egui::Label::new(RichText::new(desc).size(11.0).color(MUTED()))
                                        .truncate(),
                                );
                                if editing && self.pan_add_new {
                                    pill(ui, "将保存为「添加账号」的新账号（不影响主账号）", ACCENT_BG(), ACCENT());
                                }
                            }
                        },
                    );
                    platform_logo_at(
                        ui,
                        key,
                        p.label,
                        34.0,
                        egui::pos2(chip_slot.center().x, text_col.response.rect.center().y),
                    );
                    if n_btn > 0 {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if web_active {
                                if small_btn(ui, "取消登录", 2) {
                                    web_cancel = true;
                                }
                            } else if logged {
                                if small_btn(ui, "更多", 2) {
                                    modal_open = Some(key.to_string());
                                }
                                if can_drive {
                                    if small_btn(ui, "进入网盘", 1) {
                                        drive_open = Some(key.to_string());
                                    }
                                } else if small_btn(ui, "账号信息", 0) {
                                    modal_open = Some(key.to_string());
                                }
                            } else {
                                if small_btn(ui, "去登录", 1) {
                                    web_start = Some(if other_web_active { "__busy__".into() } else { key.to_string() });
                                }
                                let mlbl = if editing {
                                    "收起"
                                } else if matches!(key, "chengtong" | "guangya" | "webdav") {
                                    "手动凭证"
                                } else {
                                    "手动 Cookie"
                                };
                                if SHOW_MANUAL_CRED_ENTRY && (web_supported || pwd_supported || can_drive) && small_btn(ui, mlbl, 2) {
                                    toggle = Some(key.to_string());
                                }
                            }
                        });
                    }
                });
                if web_active {
                    pill(ui, "等待网页登录…", ACCENT_BG(), ACCENT());
                }
                if web_active {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(ACCENT_BG())
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "已在独立窗口打开 {} 登录页：扫码 / 验证码登录成功后会自动获取并保存登录信息并关闭窗口；关闭窗口或点「取消登录」可放弃。",
                                        p.label
                                    ))
                                    .size(11.5)
                                    .color(ACCENT()),
                                )
                                .wrap(),
                            );
                        });
                }
                if SHOW_MANUAL_CRED_ENTRY && editing {
                    ui.add_space(8.0);
                    let cred_word = if matches!(key, "chengtong" | "guangya" | "webdav") { "凭证" } else { "Cookie" };
                    let title = if self.pan_add_new {
                        format!("如何获取 {}（手动兜底，保存为新账号）", cred_word)
                    } else {
                        format!("如何获取 {}（手动兜底）", cred_word)
                    };
                    egui::Frame::new()
                        .fill(TRACK())
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(title).size(12.5).strong().color(TEXT()));
                            ui.add(egui::Label::new(RichText::new(p.hint).size(11.5).color(BODY())).wrap());
                        });
                    ui.add_space(6.0);
                    let hint_txt = if key == "chengtong" {
                        format!("粘贴{} session token…", p.label)
                    } else if matches!(key, "guangya" | "webdav") {
                        format!("粘贴{}配置 JSON…", p.label)
                    } else {
                        format!("粘贴{} Cookie…", p.label)
                    };
                    ui.add(
                        egui::TextEdit::multiline(&mut self.pan_cookie_edit)
                            .desired_rows(3)
                            .hint_text(RichText::new(hint_txt).size(12.5).color(MUTED()))
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(6.0);
                    let save_label = if p.embed || can_drive { "保存并校验" } else { "保存 Cookie" };
                    let btns: Vec<(&str, u8)> = vec![(save_label, 1), ("取消", 2)];
                    if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                        if i == 0 {
                            save_p = Some((key.to_string(), p.label.to_string()));
                        } else {
                            cancel = true;
                        }
                    }
                }
            });
        }
        ui.spacing_mut().item_spacing = old_item_spacing;

        if let Some((k, id)) = enter_account {
            if self.login.primary_id(&k) != id && self.login.set_primary(&k, &id) {
                yunx::save_login(&self.login);
                self.refresh_login();
            }
            drive_open = Some(k);
        }
        if let (Some(k), Some(id)) = (modal_open.clone(), modal_account.take()) {
            if self.login.primary_id(&k) != id && self.login.set_primary(&k, &id) {
                yunx::save_login(&self.login);
                self.refresh_login();
            }
        }
        if let Some(k) = drive_open {
            if let Some(pl) = drive::platform_of_key(&k) {
                if drive::is_logged(pl) {
                    self.yunx_drive_open(ctx, pl);
                } else {
                    self.toast(format!("{} 还没有登录，请先点「去登录」", pl.label()), 1);
                }
            }
        }
        if let Some(k) = modal_open {
            self.modal_key = k;
            self.modal_expand = false;
            self.pan_rename = None;
            self.pan_kick_confirm.clear();
        }
        if let Some(k) = toggle {
            if self.pan_edit_platform == k {
                self.pan_edit_platform.clear();
                self.pan_add_new = false;
            } else {
                self.pan_edit_platform = k.clone();
                self.pan_cookie_edit = self.login.get(&k);
                self.pan_add_new = false;
            }
        }
        if cancel {
            self.pan_edit_platform.clear();
            self.pan_add_new = false;
        }
        if let Some(k) = web_start {
            if k == "__busy__" {
                self.toast("当前已有登录窗口，请先完成或取消", 1);
            } else {
                self.pan_begin_login(ctx, &k, false);
            }
        }
        if web_cancel {
            self.web_cancel();
        }
        if let Some((k, label)) = save_p {
            let ck = self.pan_cookie_edit.trim().to_string();
            if ck.is_empty() {
                self.toast("请先粘贴 Cookie", 1);
            } else {
                let add_new = self.pan_add_new;
                self.pan_add_new = false;
                let id = self.login.add_account(&k, &ck, add_new, "cookie", "");
                yunx::save_login(&self.login);
                self.refresh_login();
                self.pan_edit_platform.clear();
                self.pan_cookie_edit.clear();
                let can_check = drive::platform_of_key(&k).map(drive::is_drive_platform).unwrap_or(false);
                let word = if matches!(k.as_str(), "chengtong" | "guangya" | "webdav") { "凭证" } else { "Cookie" };
                if can_check {
                    self.start_pan_refresh(ctx, Some((k.clone(), id)));
                    self.toast(format!("已保存 {} {}，正在校验并获取账号信息…", label, word), 0);
                } else {
                    self.toast(format!("已保存 {} {}（该平台暂不支持在线校验）", label, word), 0);
                }
            }
        }
    }

    // ------------------------------------------------------------------ 网盘浏览（对应桌面端 yunx_drive_view）

fn drive_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, actions: &mut Vec<YunxAction>, mut d: DriveUi) {
        let avail = ui.available_width();
        let multi = self.drive_multi;
        let supports_upload = drive::supports_upload(d.platform);
        let mut back_accounts = false;
        let mut dl_files: Vec<drive::Entry> = Vec::new();
        let mut goto: Option<Vec<(String, String)>> = None;
        let mut start_create = false;
        let mut refresh = false;
        let mut create_ok = false;
        let mut create_cancel = false;
        let mut del_confirm = false;
        let mut del_cancel = false;
        let mut multi_on = false;
        let mut multi_off = false;
        let mut toggle_all = false;
        let mut del_selected: Vec<drive::Entry> = Vec::new();
        let mut dl_selected: Vec<drive::Entry> = Vec::new();
        let mut move_selected: Vec<drive::Entry> = Vec::new();
        let mut pick_open = false;
        let mut preview_entry: Option<drive::Entry> = None;
        let _ = avail;

        // 快照：用于顶部「匹配 m / 共 N 项」与多选按钮文案（输入变化后下一帧刷新）
        let q_snap = self.drive_search.trim().to_lowercase();
        let matched_n = if q_snap.is_empty() {
            d.files.len()
        } else {
            d.files.iter().filter(|f| f.name.to_lowercase().contains(&q_snap)).count()
        };
        let sel_snap: Vec<drive::Entry> = d
            .files
            .iter()
            .filter(|f| d.selected.contains(&f.id))
            .filter(|f| q_snap.is_empty() || f.name.to_lowercase().contains(&q_snap))
            .cloned()
            .collect();
        let sel_snap_dirs = sel_snap.iter().filter(|f| f.is_dir).count();
        let all_sel_snap = matched_n > 0 && sel_snap.len() >= matched_n;

        {
            crate::ui::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    pill(ui, &format!("{} 网盘", d.platform.label()), TRACK(), BODY());
                    // 桌面端用 Esc 返回账号列表；手机端没有 Esc，这里给一个显式入口
                    if small_btn(ui, "← 返回账号", 2) {
                        back_accounts = true;
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let root_sel = d.trail.is_empty();
                    if ui
                        .selectable_label(root_sel, RichText::new("我的网盘").size(12.5).color(if root_sel { ACCENT() } else { BODY() }))
                        .clicked()
                        && !root_sel
                    {
                        goto = Some(Vec::new());
                    }
                    for (i, (_id, name)) in d.trail.iter().enumerate() {
                        ui.label(RichText::new("/").size(12.5).color(MUTED()));
                        let last = i + 1 == d.trail.len();
                        if ui
                            .selectable_label(last, RichText::new(shorten_chars(name, 18)).size(12.5).color(if last { ACCENT() } else { BODY() }))
                            .clicked()
                            && !last
                        {
                            goto = Some(d.trail[..=i].to_vec());
                        }
                    }
                });
                ui.add_space(4.0);
                // 当前目录搜索框
                ui.horizontal(|ui| {
                    let has_q = !self.drive_search.trim().is_empty();
                    let reserve = if has_q { 60.0 } else { 0.0 };
                    let ew = (ui.available_width() - reserve - 4.0).max(100.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.drive_search)
                            .hint_text(RichText::new("搜索当前目录…").size(12.5).color(MUTED()))
                            .desired_width(ew),
                    );
                    if has_q && small_btn(ui, "清除", 2) {
                        self.drive_search.clear();
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if !self.drive_search.trim().is_empty() {
                        pill(ui, &format!("匹配 {} / 共 {} 项", matched_n, d.files.len()), ACCENT_BG(), ACCENT());
                    } else {
                        ui.label(RichText::new(format!("共 {} 项", d.files.len())).size(12.0).color(MUTED()));
                    }
                    if multi && !d.selected.is_empty() {
                        pill(ui, &format!("已选 {} 项", d.selected.len()), ACCENT_BG(), ACCENT());
                    }
                });
                ui.add_space(4.0);
                let mut btns: Vec<(&str, u8)> = Vec::new();
                if supports_upload {
                    btns.push(("上传文件", 1));
                }
                btns.push(("新建文件夹", 0));
                btns.push(("刷新", 2));
                if !d.trail.is_empty() {
                    btns.push(("↑ 上一级", 0));
                }
                if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                    match btns[i].0 {
                        "上传文件" => pick_open = true,
                        "新建文件夹" => start_create = true,
                        "刷新" => refresh = true,
                        _ => {
                            goto = Some(d.trail[..d.trail.len() - 1].to_vec());
                        }
                    }
                }
                if self.drive_creating {
                    ui.add_space(4.0);
                    ui.label(RichText::new("新文件夹名称：").size(12.0).color(MUTED()));
                    ui.add(egui::TextEdit::singleline(&mut self.drive_new_name).desired_width(f32::INFINITY));
                    let btns: Vec<(&str, u8)> = vec![("创建", 1), ("取消", 2)];
                    if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                        if i == 0 {
                            create_ok = true;
                        } else {
                            create_cancel = true;
                        }
                    }
                }
                if !self.drive_confirm_del.is_empty() {
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(WARN_BG())
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let names: Vec<String> = self
                                .drive_confirm_del
                                .iter()
                                .take(3)
                                .map(|e| format!("「{}」", shorten_chars(&e.name, 18)))
                                .collect();
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "确认删除 {} 共 {} 项？删除后会移入网盘回收站。",
                                        names.join("、"),
                                        self.drive_confirm_del.len()
                                    ))
                                    .size(12.0)
                                    .color(WARN()),
                                )
                                .wrap(),
                            );
                            let btns: Vec<(&str, u8)> = vec![("确认删除", 0), ("取消", 2)];
                            if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                                if i == 0 {
                                    del_confirm = true;
                                } else {
                                    del_cancel = true;
                                }
                            }
                        });
                }
                let sort_lbl = match self.drive_sort {
                    1 => "排序：名称 ↓",
                    2 => "排序：大小 ↓",
                    3 => "排序：大小 ↑",
                    _ => "排序：名称 ↑",
                };
                if !multi {
                    if small_btn(ui, "多选", 2) {
                        multi_on = true;
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(if supports_upload {
                                "单击文件夹进入 · 双击文件下载 · 可直接把本地文件拖入窗口上传 · 行尾「更多」可重命名 / 移动 / 分享 / 删除"
                            } else {
                                "单击文件夹进入 · 双击文件下载 · 行尾「更多」里可重命名 / 移动 / 分享 / 删除"
                            })
                            .size(11.5)
                            .color(MUTED()),
                        )
                        .wrap(),
                    );
                } else {
                    let all_lbl = if all_sel_snap { "取消全选".to_string() } else { format!("全选（{}）", matched_n) };
                    let dl_lbl = if sel_snap.is_empty() {
                        "下载所选".to_string()
                    } else if sel_snap_dirs > 0 {
                        format!("下载所选（{} 个文件 + {} 个文件夹）", sel_snap.len() - sel_snap_dirs, sel_snap_dirs)
                    } else {
                        format!("下载所选（{} 个文件）", sel_snap.len())
                    };
                    let del_lbl = if sel_snap.is_empty() {
                        "删除所选".to_string()
                    } else {
                        format!("删除所选（{}）", sel_snap.len())
                    };
                    let btns: Vec<(&str, u8)> = vec![
                        ("✓ 多选", 0),
                        (&all_lbl, 2),
                        (&dl_lbl, if sel_snap.is_empty() { 0 } else { 1 }),
                        (&del_lbl, if sel_snap.is_empty() { 2 } else { 0 }),
                        ("移动到…", 2),
                    ];
                    let widths: Vec<f32> = btns.iter().map(|(l, _)| btn_width(ui, l)).collect();
                    flow_row(ui, (ui.available_width() - 4.0).max(80.0), &widths, 8.0, |ui, i| {
                        if small_btn(ui, btns[i].0, btns[i].1) {
                            match i {
                                0 => multi_off = true,
                                1 => toggle_all = true,
                                2 if !sel_snap.is_empty() => dl_selected = sel_snap.clone(),
                                3 if !sel_snap.is_empty() => del_selected = sel_snap.clone(),
                                4 if !sel_snap.is_empty() => move_selected = sel_snap.clone(),
                                _ => {}
                            }
                        }
                    });
                }
                if small_btn(ui, sort_lbl, 2) {
                    self.drive_sort = (self.drive_sort + 1) % 4;
                }
                if self.drive_busy {
                    pill(ui, "处理中…", ACCENT_BG(), ACCENT());
                }
                if !d.error.is_empty() {
                    egui::Frame::new()
                        .fill(WARN_BG())
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(egui::Label::new(RichText::new(&d.error).size(11.5).color(WARN())).wrap());
                            if small_btn(ui, "重试", 0) {
                                refresh = true;
                            }
                        });
                }
            });
        }
        // 顶部上传任务面板
        self.upload_panel_ui(ui, d.platform);
        ui.add_space(6.0);

        // 文件列表（排序 + 当前目录搜索过滤）
        let mut files = d.files.clone();
        match self.drive_sort {
            1 => files.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| b.name.to_lowercase().cmp(&a.name.to_lowercase()))),
            2 => files.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| b.size.cmp(&a.size))),
            3 => files.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.size.cmp(&b.size))),
            _ => files.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))),
        }
        let q = self.drive_search.trim().to_lowercase();
        let visible: Vec<drive::Entry> = files
            .iter()
            .filter(|f| q.is_empty() || f.name.to_lowercase().contains(&q))
            .cloned()
            .collect();
        if visible.is_empty() {
            ui.add_space(10.0);
            if self.drive_busy {
                ui.label(RichText::new("正在读取目录…").size(13.5).color(MUTED()));
            } else if !d.error.is_empty() {
                ui.label(RichText::new("目录读取失败").size(14.0).strong().color(BODY()));
            } else if !q.is_empty() {
                ui.label(
                    RichText::new(format!("没有匹配「{}」的文件或文件夹", shorten_chars(self.drive_search.trim(), 24)))
                        .size(13.5)
                        .color(MUTED()),
                );
                if small_btn(ui, "清除搜索", 0) {
                    self.drive_search.clear();
                }
            } else {
                ui.label(RichText::new("目录为空").size(13.5).color(MUTED()));
            }
        }
        let mut enter: Option<(String, String)> = None;
        for f in &visible {
            let editing_this = self.drive_edit.as_ref().map(|x| x.0.as_str() == f.id.as_str()).unwrap_or(false);
            if editing_this {
                ui.horizontal_wrapped(|ui| {
                    if f.is_dir {
                        pill(ui, "文件夹", TRACK(), MUTED());
                    }
                    if let Some((_, txt)) = self.drive_edit.as_mut() {
                        ui.add(egui::TextEdit::singleline(txt).desired_width(150.0));
                    }
                    if small_btn(ui, "保存", 1) {
                        self.drive_edit_pending = Some(1);
                    }
                    if small_btn(ui, "取消", 2) {
                        self.drive_edit_pending = Some(2);
                    }
                });
                ui.separator();
                continue;
            }
            let is_sel = d.selected.contains(&f.id);
            let mut sel_change: Option<(String, bool)> = None;
            let mut set_more = false;
            let mut enter_here = false;
            let mut dl_here = false;
            let mut preview_here = false;
            let loading_preview = self.drive_previewing.as_deref() == Some(f.id.as_str());
            let preview_kind = if f.is_dir { None } else { drive::preview_kind(&f.name) };
            let meta = {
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
                if meta.is_empty() {
                    meta.push('—');
                }
                meta
            };
            let row = |ui: &mut egui::Ui,
                       sel_change: &mut Option<(String, bool)>,
                       set_more: &mut bool,
                       enter_here: &mut bool,
                       dl_here: &mut bool,
                       preview_here: &mut bool| {
                // 竖屏自适应：复选框在左，名称 / 大小与按钮分两行排在右侧，避免长文件名把「更多」挤出屏幕
                ui.horizontal(|ui| {
                    if multi {
                        let mut checked = is_sel;
                        ui.vertical(|ui| {
                            if ui.checkbox(&mut checked, "").changed() {
                                *sel_change = Some((f.id.clone(), checked));
                            }
                        });
                    }
                    ui.vertical(|ui| {
                        let w = (ui.available_width() - 2.0).max(140.0);
                        ui.set_width(w);
                        if f.is_dir {
                            if ui
                                .add(
                                    egui::Label::new(RichText::new(shorten_chars(&f.name, 42)).size(12.5).color(TEXT()))
                                        .wrap()
                                        .sense(egui::Sense::click()),
                                )
                                .clicked()
                            {
                                if multi {
                                    *sel_change = Some((f.id.clone(), !is_sel));
                                } else {
                                    *enter_here = true;
                                }
                            }
                            ui.horizontal_wrapped(|ui| {
                                pill(ui, "文件夹", TRACK(), MUTED());
                                ui.add(egui::Label::new(RichText::new(meta.as_str()).size(11.5).color(MUTED())).truncate());
                                if small_btn(ui, "下载", 0) {
                                    *dl_here = true;
                                }
                                if small_btn(ui, "更多", 2) {
                                    *set_more = true;
                                }
                            });
                        } else {
                            ui.add(egui::Label::new(RichText::new(shorten_chars(&f.name, 50)).size(12.5).color(TEXT())).wrap());
                            ui.horizontal_wrapped(|ui| {
                                ui.add(egui::Label::new(RichText::new(meta.as_str()).size(11.5).color(MUTED())).truncate());
                                if small_btn(ui, "下载", 0) {
                                    *dl_here = true;
                                }
                                if let Some(_k) = preview_kind {
                                    let lbl = if loading_preview { "加载中" } else { "预览" };
                                    if small_btn(ui, lbl, 0) && !loading_preview {
                                        *preview_here = true;
                                    }
                                }
                                if small_btn(ui, "更多", 2) {
                                    *set_more = true;
                                }
                            });
                        }
                    });
                });
            };
            if multi && is_sel {
                egui::Frame::new()
                    .fill(ACCENT_BG())
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(6, 2))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        row(ui, &mut sel_change, &mut set_more, &mut enter_here, &mut dl_here, &mut preview_here);
                    });
            } else {
                row(ui, &mut sel_change, &mut set_more, &mut enter_here, &mut dl_here, &mut preview_here);
            }
            if let Some((id, on)) = sel_change {
                if on {
                    self.drive_multi = true;
                }
                d.selected.insert(id.clone());
                if !on {
                    d.selected.remove(&id);
                }
            }
            if set_more {
                self.more_menu_for = Some(f.id.clone());
            }
            if enter_here {
                if multi {
                    if d.selected.contains(&f.id) {
                        d.selected.remove(&f.id);
                    } else {
                        d.selected.insert(f.id.clone());
                    }
                } else if f.is_dir {
                    enter = Some((f.id.clone(), f.name.clone()));
                }
            }
            if dl_here {
                dl_files.push(f.clone());
            }
            if preview_here {
                preview_entry = Some(f.clone());
            }
            ui.separator();
        }
        self.stage = Stage::Drive(DriveUi {
            platform: d.platform,
            trail: d.trail.clone(),
            files,
            selected: d.selected.clone(),
            error: d.error.clone(),
        });

        // 处理顶部卡片里的动作
        if pick_open {
            self.open_upload_picker(ctx);
        }
        if multi_on {
            self.drive_multi = true;
        }
        if multi_off {
            self.drive_multi = false;
            if let Stage::Drive(dd) = &mut self.stage {
                dd.selected.clear();
            }
        }
        if toggle_all {
            if let Stage::Drive(dd) = &mut self.stage {
                let all_sel = !visible.is_empty() && visible.iter().all(|f| dd.selected.contains(&f.id));
                if all_sel {
                    for f in &visible {
                        dd.selected.remove(&f.id);
                    }
                } else {
                    for f in &visible {
                        dd.selected.insert(f.id.clone());
                    }
                }
            }
        }
        if start_create {
            self.drive_creating = true;
            self.drive_new_name.clear();
        }
        if create_cancel {
            self.drive_creating = false;
            self.drive_new_name.clear();
        }
        if !del_selected.is_empty() {
            self.drive_confirm_del = del_selected;
            self.more_menu_for = None;
        }
        if del_cancel {
            self.drive_confirm_del.clear();
        }
        if !dl_selected.is_empty() {
            dl_files.extend(dl_selected);
        }
        if !move_selected.is_empty() {
            self.open_move(move_selected, ctx);
        }
        if create_ok {
            self.drive_mkdir(ctx);
        }
        if del_confirm {
            self.drive_delete(ctx);
        }
        if back_accounts || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.yunx_leave_drive();
            self.tab = 1;
            return;
        }
        if refresh {
            self.yunx_refresh(ctx);
            return;
        }
        if let Some(t) = goto {
            self.drive_confirm_del.clear();
            self.drive_edit = None;
            self.more_menu_for = None;
            self.yunx_enter_dir(ctx, t);
            return;
        }

        // 「更多」菜单浮层
        if let Some(fid) = self.more_menu_for.clone() {
            let item = match &self.stage {
                Stage::Drive(dd) => dd.files.iter().find(|f| f.id == fid).cloned(),
                _ => None,
            };
            if let Some(f) = item {
                let mut close = false;
                let mut act_rename = false;
                let mut act_move = false;
                let mut act_share = false;
                let mut act_multi = false;
                let mut act_del = false;
                let more_frame = egui::Frame::new()
                    .fill(CARD())
                    .stroke(Stroke::new(1.0_f32, BORDER()))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(14));
                crate::ui::centered_modal(ctx, "yunx_more_modal", more_frame, |ui| {
                        ui.set_min_width(200.0);
                        if f.is_dir && ui.button("进入").clicked() {
                            enter = Some((f.id.clone(), f.name.clone()));
                            close = true;
                        }
                        if ui.button("重命名").clicked() {
                            act_rename = true;
                            close = true;
                        }
                        if ui.button("移动到…").clicked() {
                            act_move = true;
                            close = true;
                        }
                        if ui.button("分享").clicked() {
                            act_share = true;
                            close = true;
                        }
                        if ui.button("复制名称").clicked() {
                            let _ = crate::copy_text(&f.name);
                            self.toast(format!("已复制文件名：{}", shorten_chars(&f.name, 30)), 0);
                            close = true;
                        }
                        if ui.button("多选").clicked() {
                            act_multi = true;
                            close = true;
                        }
                        ui.separator();
                        if ui.button(RichText::new("删除").color(WARN())).clicked() {
                            act_del = true;
                            close = true;
                        }
                    });
                if close {
                    self.more_menu_for = None;
                }
                if act_rename {
                    self.drive_edit = Some((f.id.clone(), f.name.clone()));
                    self.drive_edit_pending = None;
                }
                if act_move {
                    self.open_move(vec![f.clone()], ctx);
                }
                if act_share {
                    self.start_share(f.clone(), ctx);
                }
                if act_multi {
                    self.drive_multi = true;
                    if let Stage::Drive(dd) = &mut self.stage {
                        dd.selected.insert(f.id.clone());
                    }
                }
                if act_del {
                    self.drive_confirm_del = vec![f.clone()];
                }
            } else {
                self.more_menu_for = None;
            }
        }
        if let Some(p) = self.drive_edit_pending.take() {
            if p == 1 {
                self.drive_rename(ctx);
            } else {
                self.drive_edit = None;
            }
        }
        if let Some((id, name)) = enter {
            let mut trail = Vec::new();
            if let Stage::Drive(dd) = &self.stage {
                trail = dd.trail.clone();
            }
            trail.push((id, name));
            self.drive_confirm_del.clear();
            self.yunx_enter_dir(ctx, trail);
            return;
        }
        if let Some(e) = preview_entry {
            self.drive_preview_click(ctx, e);
        }
        if !dl_files.is_empty() {
            if let Stage::Drive(dd) = &self.stage {
                let pl = dd.platform;
                for job in self.drive_entry_downloads(pl, &dl_files) {
                    actions.push(YunxAction::Submit(job));
                }
                self.toast(format!("已加入下载：{} 项", dl_files.len()), 0);
            }
        }
    }

    // ------------------------------------------------------------------ 弹窗

fn modals(&mut self, _ui: &mut egui::Ui, ctx: &egui::Context, actions: &mut Vec<YunxAction>, w: f32) {
        if !self.modal_key.is_empty() {
            self.pan_account_modal(ctx, w);
        }
        if !self.pwd_key.is_empty() {
            self.pan_pwd_modal(ctx, w);
        }
        if self.move_ui.is_some() {
            self.move_modal(ctx, w);
        }
        if self.share_dlg.is_some() {
            self.share_modal(ctx, w, actions);
        }
    }

    fn pan_account_modal(&mut self, ctx: &egui::Context, w: f32) {
        let key = self.modal_key.clone();
        let all: Vec<yunx::AccountPlatform> = self
            .plats
            .iter()
            .cloned()
            .chain(yunx::video_account_platforms())
            .collect();
        let Some(p) = all.into_iter().find(|p| p.key == key) else {
            self.modal_key.clear();
            return;
        };
        if !self.login.logged_in(&key) {
            self.modal_key.clear();
            return;
        }
        let accounts = self.login.accounts_of(&key);
        let primary_id = self.login.primary_id(&key);
        let primary = accounts.first().cloned().unwrap_or_default();
        let info = self.pan_infos.get(&primary.id).cloned();
        let can_drive = drive::platform_of_key(&key).map(drive::is_drive_platform).unwrap_or(false);
        let web_supported = weblogin::spec_for(&key).is_some();
        let pwd_supported = drive::platform_of_key(&key).map(drive::supports_password_login).unwrap_or(false);
        let mut action: Option<&'static str> = None;
        let mut close = false;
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
        let expand = self.modal_expand;
        let max_modal_h = (ctx.screen_rect().height() - 150.0).max(280.0);
        let frame = egui::Frame::new()
            .fill(CARD())
            .stroke(Stroke::new(1.0_f32, BORDER()))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(16));
        egui::Window::new("账号详情")
            .collapsible(false)
            .resizable(false)
            .title_bar(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width((w - 32.0).max(200.0));
                egui::ScrollArea::vertical()
                    .max_height(max_modal_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                ui.set_width((w - 32.0).max(200.0));
                // ---------- 标题栏：头像 + 显示名 + 平台 · 已登录 ----------
                ui.horizontal_wrapped(|ui| {
                    crate::ui::letter_chip(ui, p.label, 42.0);
                    ui.vertical(|ui| {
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
                        ui.label(RichText::new(name).size(17.0).strong().color(TEXT()));
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(format!("{} · 已登录", p.label)).size(12.0).color(OK()));
                            if info.as_ref().and_then(|i| i.valid) == Some(false) {
                                pill(ui, "登录态失效", WARN_BG(), WARN());
                            }
                        });
                    });
                    if small_btn(ui, "×", 2) {
                        close = true;
                    }
                });
                ui.add_space(8.0);
                // ---------- 登录信息卡片 ----------
                egui::Frame::new()
                    .fill(TRACK())
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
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
                                info_row(ui, "服务器地址", &server);
                            }
                        }
                        info_row(ui, "登录账号", &acct_txt);
                        info_row(ui, "登录时间", &fmt_pan_time(primary.login_at));
                        info_row(ui, "登录方式", primary.via_label());
                        if let Some(inf) = &info {
                            if let (Some(used), Some(total)) = (inf.used, inf.total) {
                                if total > 0 {
                                    let frac = (used as f64 / total as f64).clamp(0.0, 1.0) as f32;
                                    let bar_w = (ui.available_width() - 195.0).clamp(56.0, 110.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(RichText::new("空间容量").size(12.0).color(MUTED()));
                                        progress_bar(ui, frac, bar_w);
                                        ui.label(
                                            RichText::new(format!("{} / {}", util::fmt_bytes(used), util::fmt_bytes(total)))
                                                .size(11.5)
                                                .color(BODY()),
                                        );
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
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(cred_label).size(12.0).color(MUTED()));
                            if small_btn(ui, "复制", 2) {
                                let _ = crate::copy_text(&primary.cookie);
                                copied = true;
                            }
                            if total_chars > 200 && small_btn(ui, if expand { "收起" } else { "展开全部" }, 2) {
                                toggle_expand = true;
                            }
                        });
                        let preview = if expand || total_chars <= 200 {
                            primary.cookie.clone()
                        } else {
                            format!("{}…", primary.cookie.chars().take(200).collect::<String>())
                        };
                        egui::Frame::new()
                            .fill(CARD())
                            .corner_radius(CornerRadius::same(6))
                            .stroke(Stroke::new(1.0_f32, BORDER()))
                            .inner_margin(Margin::same(8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(egui::Label::new(RichText::new(preview).size(11.0).monospace().color(BODY())).wrap());
                            });
                        if info.as_ref().and_then(|i| i.valid) == Some(false) {
                            let e = info.as_ref().map(|i| i.err.clone()).unwrap_or_default();
                            if !e.is_empty() {
                                ui.label(RichText::new(format!("校验未通过：{}", e)).size(11.5).color(WARN()));
                            }
                        }
                    });
                ui.add_space(8.0);
                // ---------- 账号列表 ----------
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("账号（{}）", accounts.len())).size(13.5).strong().color(TEXT()));
                    ui.label(RichText::new("主账号用于列目录 / 转存 / 下载 / 解析").size(11.5).color(MUTED()));
                });
                if accounts.len() > 1 {
                    let on = self.login.side_by_side(&key);
                    if small_btn(ui, if on { "并列展开：开" } else { "并列展开：关" }, if on { 0 } else { 2 }) {
                        split_change = Some(!on);
                    }
                }
                ui.add_space(4.0);
                for a in &accounts {
                    let is_primary = a.id == primary_id;
                    egui::Frame::new()
                        .fill(if is_primary { ACCENT_BG() } else { TRACK() })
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
                            ui.horizontal_wrapped(|ui| {
                                crate::ui::letter_chip(ui, &dname, 30.0);
                                if renaming {
                                    if let Some((_, text)) = self.pan_rename.as_mut() {
                                        ui.add(
                                            egui::TextEdit::singleline(text)
                                                .hint_text(RichText::new("给这个账号起个名字（留空即恢复昵称）…").size(12.0).color(MUTED()))
                                                .desired_width(160.0),
                                        );
                                    }
                                } else {
                                    ui.label(RichText::new(dname.clone()).size(13.0).strong().color(TEXT()));
                                    if is_primary {
                                        pill(ui, "主账号", ACCENT(), ACCENT_TEXT());
                                    }
                                }
                            });
                            ui.label(
                                RichText::new(format!(
                                    "{} · {}",
                                    a.via_label(),
                                    if a.login_at <= 0 {
                                        "登录时间未知".to_string()
                                    } else {
                                        fmt_pan_time(a.login_at)
                                    }
                                ))
                                .size(11.0)
                                .color(MUTED()),
                            );
                            if renaming {
                                let btns: Vec<(&str, u8)> = vec![("保存", 1), ("取消", 2)];
                                if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                                    if i == 0 {
                                        rename_save = Some(a.id.clone());
                                    } else {
                                        rename_cancel = true;
                                    }
                                }
                            } else if self.pan_kick_confirm == a.id {
                                let btns: Vec<(&str, u8)> = vec![("确认退出", 0), ("取消", 2)];
                                if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                                    if i == 0 {
                                        kick_do = Some(a.id.clone());
                                    } else {
                                        kick_cancel = true;
                                    }
                                }
                            } else {
                                let mut btns: Vec<(&str, u8)> = Vec::new();
                                if !is_primary {
                                    btns.push(("设为主账号", 0));
                                }
                                btns.push(("改名", 2));
                                btns.push(("退出", 2));
                                if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                                    match btns[i].0 {
                                        "设为主账号" => set_primary = Some(a.id.clone()),
                                        "改名" => rename_start = Some((a.id.clone(), a.remark.clone())),
                                        _ => kick_ask = Some(a.id.clone()),
                                    }
                                }
                            }
                        });
                    ui.add_space(4.0);
                }
                if small_btn(ui, "＋ 添加账号", 0) {
                    action = Some("add");
                }
                ui.add_space(8.0);
                let mut btns: Vec<(&str, u8)> = Vec::new();
                if can_drive {
                    btns.push(("进入网盘", 1));
                }
                if web_supported {
                    btns.push(("网页登录", 0));
                }
                if pwd_supported {
                    btns.push(("账号密码登录", 0));
                }
                if SHOW_MANUAL_CRED_ENTRY {
                    btns.push((if matches!(key.as_str(), "chengtong" | "guangya" | "webdav") { "手动凭证" } else { "手动 Cookie" }, 2));
                }
                if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                    action = Some(match btns[i].0 {
                        "进入网盘" => "drive",
                        "网页登录" => "web",
                        "账号密码登录" => "pwd",
                        "添加账号" => "add",
                        _ => "cookie",
                    });
                }
                ui.label(
                    RichText::new("凭证只保存在本机；主账号被退出时，同平台剩余账号会自动补成主账号。多账号可在此界面右上角切换「并列展开」，让每个账号各自独立展示。")
                        .size(11.0)
                        .color(MUTED()),
                );
                    });
            });
        if copied {
            self.toast("已复制到剪贴板", 0);
        }
        if toggle_expand {
            self.modal_expand = !self.modal_expand;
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
            if self.login.rename(&key, &id, &text) {
                yunx::save_login(&self.login);
                self.refresh_login();
                self.toast("备注已保存", 0);
            }
        }
        if let Some(on) = split_change {
            self.login.set_side_by_side(&key, on);
            yunx::save_login(&self.login);
            self.refresh_login();
            if on {
                if !self.pan_info_busy {
                    self.start_pan_refresh(ctx, None);
                }
                self.toast("已开启多账号并列独立展示", 0);
            } else {
                self.toast("已切换为仅展示主账号卡片", 2);
            }
        }
        if let Some(id) = set_primary {
            if self.login.set_primary(&key, &id) {
                yunx::save_login(&self.login);
                self.refresh_login();
                self.pan_rename = None;
                self.pan_kick_confirm.clear();
                self.toast("已切换主账号", 0);
            }
        }
        if let Some(id) = kick_ask {
            self.pan_kick_confirm = id;
        }
        if kick_cancel {
            self.pan_kick_confirm.clear();
        }
        if let Some(id) = kick_do {
            self.login.remove_account(&key, &id);
            yunx::save_login(&self.login);
            self.refresh_login();
            self.pan_kick_confirm.clear();
            self.pan_rename = None;
            if self.login.account_count(&key) == 0 {
                self.modal_key.clear();
                self.toast(format!("已退出 {} 登录", p.label), 2);
            } else {
                self.toast("已退出该账号", 2);
            }
        }
        if let Some(k) = action {
            self.modal_key.clear();
            self.pan_rename = None;
            self.pan_kick_confirm.clear();
            match k {
                "drive" => {
                    if let Some(pl) = drive::platform_of_key(&key) {
                        if drive::is_logged(pl) {
                            self.yunx_drive_open(ctx, pl);
                        } else {
                            self.toast(format!("{} 还没有登录，请先登录", p.label), 1);
                        }
                    }
                }
                "web" => {
                    self.open_web_login(&key, false, ctx);
                }
                "pwd" => {
                    self.pan_begin_login(ctx, &key, false);
                }
                "cookie" => {
                    self.pan_edit_platform = key.clone();
                    self.pan_cookie_edit = self.login.get(&key);
                    self.pan_add_new = false;
                }
                "add" => {
                    self.pan_begin_login(ctx, &key, true);
                }
                _ => {}
            }
        }
        if close {
            self.modal_key.clear();
            self.pan_rename = None;
            self.pan_kick_confirm.clear();
        }
    }

    fn pan_pwd_modal(&mut self, ctx: &egui::Context, w: f32) {
        let key = self.pwd_key.clone();
        let Some(p) = self.plats.iter().find(|p| p.key == key).cloned() else {
            self.pwd_key.clear();
            return;
        };
        let web_supported = weblogin::spec_for(&key).is_some();
        let adding = self.pan_add_new;
        let mut submit = false;
        let mut cancel = false;
        let mut go_web = false;
        let mut go_cookie = false;
        let frame = egui::Frame::new()
            .fill(CARD())
            .stroke(Stroke::new(1.0_f32, BORDER()))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(16));
        let title = if key == "webdav" {
            if adding { "添加 WebDAV 连接".to_string() } else { "WebDAV 连接配置".to_string() }
        } else if adding {
            format!("添加{}账号", p.label)
        } else {
            format!("{}账号密码登录", p.label)
        };
        egui::Window::new(title.clone())
            .collapsible(false)
            .resizable(false)
            .title_bar(false)
            // 竖屏软键盘会遮住屏幕下半部分：账密/WebDAV 弹窗贴顶显示，保证最下面的密码框和按钮在键盘上方可见
            .anchor(egui::Align2::CENTER_TOP, [0.0, 70.0])
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width((w.min(430.0) - 32.0).max(200.0));
                ui.horizontal_wrapped(|ui| {
                    crate::ui::letter_chip(ui, p.label, 40.0);
                    ui.label(RichText::new(title.as_str()).size(17.0).strong().color(TEXT()));
                    if small_btn(ui, "×", 2) {
                        cancel = true;
                    }
                });
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(TRACK())
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let enabled = !self.pwd_busy;
                        if key == "webdav" {
                            ui.label(RichText::new("连接名称（可选）").size(12.0).color(BODY()));
                            ui.add_enabled(
                                enabled,
                                egui::TextEdit::singleline(&mut self.pwd_name)
                                    .hint_text(RichText::new("留空自动识别，如「坚果云」「家里的 NAS」").size(12.5).color(MUTED()))
                                    .desired_width(f32::INFINITY),
                            );
                            ui.add_space(2.0);
                            ui.label(RichText::new("服务器地址").size(12.0).color(BODY()));
                            ui.add_enabled(
                                enabled,
                                egui::TextEdit::singleline(&mut self.pwd_url)
                                    .hint_text(RichText::new("https://dav.jianguoyun.com/dav/").size(12.5).color(MUTED()))
                                    .desired_width(f32::INFINITY),
                            );
                            ui.add_space(2.0);
                            ui.label(RichText::new("用户名 / 邮箱").size(12.0).color(BODY()));
                            ui.add_enabled(
                                enabled,
                                egui::TextEdit::singleline(&mut self.pwd_user)
                                    .hint_text(RichText::new("登录邮箱或用户名").size(12.5).color(MUTED()))
                                    .desired_width(f32::INFINITY),
                            );
                            ui.add_space(2.0);
                            ui.label(RichText::new("密码 / 应用密码").size(12.0).color(BODY()));
                            if enabled {
                                crate::settings::password_field_with_eye(
                                    ui,
                                    &mut self.pwd_pass,
                                    &mut self.pwd_pass_visible,
                                    "输入密码或应用密码",
                                );
                            } else {
                                ui.add_enabled(
                                    false,
                                    egui::TextEdit::singleline(&mut self.pwd_pass)
                                        .password(true)
                                        .hint_text(RichText::new("输入密码或应用密码").size(12.5).color(MUTED()))
                                        .desired_width(f32::INFINITY),
                                );
                            }
                        } else {
                            ui.label(
                                RichText::new(if key == "123" {
                                    "123 云盘账号（手机号 / 邮箱）"
                                } else if key == "chengtong" {
                                    "城通网盘注册邮箱"
                                } else {
                                    "蓝奏云账号（手机号 / 邮箱 / 用户名）"
                                })
                                .size(12.0)
                                .color(BODY()),
                            );
                            ui.add_enabled(
                                enabled,
                                egui::TextEdit::singleline(&mut self.pwd_user)
                                    .hint_text(RichText::new("账号").size(12.5).color(MUTED()))
                                    .desired_width(f32::INFINITY),
                            );
                            ui.add_space(2.0);
                            ui.label(RichText::new("密码").size(12.0).color(BODY()));
                            if enabled {
                                crate::settings::password_field_with_eye(
                                    ui,
                                    &mut self.pwd_pass,
                                    &mut self.pwd_pass_visible,
                                    "输入密码",
                                );
                            } else {
                                ui.add_enabled(
                                    false,
                                    egui::TextEdit::singleline(&mut self.pwd_pass)
                                        .password(true)
                                        .hint_text(RichText::new("输入密码").size(12.5).color(MUTED()))
                                        .desired_width(f32::INFINITY),
                                );
                            }
                        }
                    });
                ui.add_space(8.0);
                let lbl = if self.pwd_busy {
                    if key == "webdav" { "连接中…" } else { "登录中…" }
                } else if key == "webdav" {
                    "连接并保存"
                } else {
                    "登录"
                };
                let mut btns: Vec<(&str, u8)> = vec![(lbl, 1)];
                if web_supported {
                    btns.push(("网页登录（推荐）", 0));
                }
                if SHOW_MANUAL_CRED_ENTRY && key != "webdav" {
                    btns.push((if key == "chengtong" { "手动凭证" } else { "手动 Cookie" }, 2));
                }
                btns.push(("取消", 2));
                if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                    match btns[i].0 {
                        "手动 Cookie" | "手动凭证" => go_cookie = true,
                        "取消" => cancel = true,
                        "网页登录（推荐）" => go_web = true,
                        _ => {
                            if !self.pwd_busy {
                                submit = true;
                            }
                        }
                    }
                }
            });
        if cancel {
            self.pwd_key.clear();
            self.pan_add_new = false;
            self.pwd_name.clear();
            self.pwd_url.clear();
            self.pwd_user.clear();
            self.pwd_pass.clear();
            return;
        }
        if go_web {
            if web_supported {
                let k2 = self.pwd_key.clone();
                if self.pan_web.is_some() {
                    self.toast("当前已有登录窗口，请先完成或取消", 1);
                    return;
                }
                self.pwd_key.clear();
                self.pwd_pass.clear();
                self.open_web_login(&k2, false, ctx);
            }
            return;
        }
        if go_cookie {
            let k2 = self.pwd_key.clone();
            self.pwd_key.clear();
            self.pwd_pass.clear();
            self.pan_edit_platform = k2.clone();
            self.pan_cookie_edit = if self.pan_add_new { String::new() } else { self.login.get(&k2) };
            return;
        }
        if submit && !self.pwd_busy {
            let user = self.pwd_user.trim().to_string();
            let pass = self.pwd_pass.clone();
            if key == "webdav" {
                let url = self.pwd_url.trim().to_string();
                let name = self.pwd_name.trim().to_string();
                if url.is_empty() || user.is_empty() || pass.is_empty() {
                    self.toast("请填写 WebDAV 服务器地址、用户名和密码", 1);
                    return;
                }
                let add_new = self.pan_add_new;
                self.pwd_busy = true;
                let tx = self.tx.clone();
                let c = ctx.clone();
                let k = key.clone();
                std::thread::spawn(move || {
                    let res = drive::webdav_config_named(&url, &user, &pass, &name);
                    let _ = tx.send(Bg::PwdLogin { key: k, add_new, res });
                    c.request_repaint();
                });
                return;
            }
            if user.is_empty() || pass.is_empty() {
                self.toast("请输入账号和密码", 1);
                return;
            }
            let Some(pl) = drive::platform_of_key(&key) else { return; };
            let add_new = self.pan_add_new;
            self.pwd_busy = true;
            let tx = self.tx.clone();
            let c = ctx.clone();
            std::thread::spawn(move || {
                let res = drive::login_password(pl, &user, &pass);
                let _ = tx.send(Bg::PwdLogin { key, add_new, res });
                c.request_repaint();
            });
        }
    }
    fn move_modal(&mut self, ctx: &egui::Context, w: f32) {
        let Some(pl) = self.cur_drive_platform() else { return; };
        let mut close = false;
        let mut goto: Option<Vec<(String, String)>> = None;
        let mut confirm = false;
        let mut retry = false;
        let (title, trail, dirs, busy, err, n_entries, self_ids) = {
            let Some(m) = &self.move_ui else { return; };
            let title = m
                .entries
                .iter()
                .take(2)
                .map(|e| format!("「{}」", shorten_chars(&e.name, 14)))
                .collect::<Vec<_>>()
                .join("、");
            (
                title,
                m.trail.clone(),
                m.dirs.clone(),
                m.busy,
                m.err.clone(),
                m.entries.len(),
                m.entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
            )
        };
        let frame = egui::Frame::new()
            .fill(CARD())
            .stroke(Stroke::new(1.0_f32, BORDER()))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(16));
        crate::ui::centered_modal(ctx, "yunx_move_modal", frame, |ui| {
            ui.set_width((w - 32.0).max(200.0));
            let extra = if n_entries > 2 { format!(" 等 {} 项", n_entries) } else { String::new() };
                ui.label(RichText::new(format!("将 {}{} 移动到：", title, extra)).size(12.0).color(BODY()));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let root_sel = trail.is_empty();
                    if ui
                        .selectable_label(root_sel, RichText::new("我的网盘").size(12.5).color(if root_sel { ACCENT() } else { BODY() }))
                        .clicked()
                        && !root_sel
                    {
                        goto = Some(Vec::new());
                    }
                    for (i, (_id, name)) in trail.iter().enumerate() {
                        ui.label(RichText::new("/").size(12.5).color(MUTED()));
                        let last = i + 1 == trail.len();
                        if ui
                            .selectable_label(last, RichText::new(shorten_chars(name, 16)).size(12.5).color(if last { ACCENT() } else { BODY() }))
                            .clicked()
                            && !last
                        {
                            goto = Some(trail[..=i].to_vec());
                        }
                    }
                });
                if !trail.is_empty() && small_btn(ui, "↑ 上一级", 0) {
                    goto = Some(trail[..trail.len() - 1].to_vec());
                }
                ui.add_space(4.0);
                if busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("正在读取目录…").size(12.5).color(MUTED()));
                    });
                } else if !err.is_empty() {
                    ui.label(RichText::new(err.clone()).size(12.0).color(WARN()));
                    if small_btn(ui, "重试", 0) {
                        retry = true;
                    }
                } else if dirs.is_empty() {
                    ui.label(RichText::new("当前目录没有子文件夹，可直接移动到此处").size(12.0).color(MUTED()));
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("move_dirs_scroll")
                        .max_height(240.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for dd in &dirs {
                                let blocked = self_ids.contains(&dd.id);
                                ui.horizontal_wrapped(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(shorten_chars(&dd.name, 30))
                                                .size(12.5)
                                                .color(if blocked { MUTED() } else { TEXT() }),
                                        )
                                        .wrap(),
                                    );
                                    if !blocked && small_btn(ui, "进入", 0) {
                                        let mut t = trail.clone();
                                        t.push((dd.id.clone(), dd.name.clone()));
                                        goto = Some(t);
                                    } else if blocked {
                                        pill(ui, "不可选", TRACK(), MUTED());
                                    }
                                });
                            }
                        });
                }
                let cur_dir = trail.last().map(|t| t.0.clone()).unwrap_or_default();
                let blocked_here = self_ids.contains(&cur_dir);
                if blocked_here {
                    ui.label(RichText::new("不能移动到所选文件夹自身或其子目录").size(11.5).color(WARN()));
                }
                ui.add_space(6.0);
                let lbl = format!("移动到此处（{} 项）", n_entries);
                let btns: Vec<(&str, u8)> = vec![(&lbl, if blocked_here { 0 } else { 1 }), ("取消", 2)];
                if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                    if i == 0 && !blocked_here && !busy {
                        confirm = true;
                    } else if i == 1 {
                        close = true;
                    }
                }
            });
        if let Some(t) = goto {
            if let Some(m) = self.move_ui.as_mut() {
                m.trail = t;
                m.dirs.clear();
            }
            self.load_move_dirs(ctx);
        }
        if retry {
            self.load_move_dirs(ctx);
        }
        if confirm {
            let dest = self
                .move_ui
                .as_ref()
                .and_then(|m| m.trail.last().map(|t| t.0.clone()))
                .unwrap_or_default();
            if let Some(m) = self.move_ui.take() {
                let entries = m.entries;
                self.spawn_op(ctx, "已移动", move || drive::drive_move(pl, &entries, &dest));
            }
        }
        if close {
            self.move_ui = None;
        }
    }

    fn share_modal(&mut self, ctx: &egui::Context, w: f32, _actions: &mut Vec<YunxAction>) {
        let mut close = false;
        let mut copy_link = false;
        let mut retry = false;
        let (name, busy, err, url, pwd, period) = {
            let Some(s) = &self.share_dlg else { return; };
            (s.name.clone(), s.busy, s.err.clone(), s.url.clone(), s.pwd.clone(), s.period)
        };
        let frame = egui::Frame::new()
            .fill(CARD())
            .stroke(Stroke::new(1.0_f32, BORDER()))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(16));
        crate::ui::centered_modal(ctx, "yunx_share_modal", frame, |ui| {
            ui.set_width((w - 32.0).max(200.0));
            ui.label(RichText::new(format!("分享「{}」", shorten_chars(&name, 24))).size(13.0).strong().color(TEXT()));
                ui.add_space(6.0);
                if busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("正在创建分享链接，请稍候…").size(12.0).color(BODY()));
                    });
                } else if !err.is_empty() {
                    ui.label(RichText::new(err.clone()).size(12.0).color(WARN()));
                    let btns: Vec<(&str, u8)> = vec![("重试", 0), ("关闭", 2)];
                    if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                        if i == 0 {
                            retry = true;
                        } else {
                            close = true;
                        }
                    }
                } else {
                    ui.label(RichText::new("分享链接：").size(11.5).color(MUTED()));
                    let mut link_buf = url.clone();
                    ui.add(egui::TextEdit::singleline(&mut link_buf).desired_width(f32::INFINITY).interactive(false));
                    ui.add_space(4.0);
                    if pwd.is_empty() {
                        ui.label(RichText::new("无需提取码").size(12.0).color(OK()));
                    } else {
                        ui.label(RichText::new(format!("提取码：{}", pwd)).size(12.0).color(TEXT()));
                    }
                    ui.label(
                        RichText::new(if period == 0 {
                            "· 永久有效".to_string()
                        } else {
                            format!("· 有效期 {} 天", period)
                        })
                        .size(11.5)
                        .color(MUTED()),
                    );
                    ui.add_space(8.0);
                    let btns: Vec<(&str, u8)> = vec![("复制分享链接", 1), ("关闭", 2)];
                    if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                        if i == 0 {
                            copy_link = true;
                        } else {
                            close = true;
                        }
                    }
                }
            });
        if copy_link {
            if let Some(s) = &self.share_dlg {
                let mut text = s.url.clone();
                if !s.pwd.is_empty() {
                    text.push_str(&format!("\n提取码：{}", s.pwd));
                }
                let _ = crate::copy_text(&text);
            }
            self.toast("已复制到剪贴板", 0);
        }
        if retry {
            if let Stage::Drive(d) = &self.stage {
                if let Some(pos) = d.files.iter().position(|f| f.name == name) {
                    let e = d.files[pos].clone();
                    self.start_share(e, ctx);
                }
            }
        }
        if close {
            self.share_dlg = None;
        }
    }
}

/// 带描边的卡片（对应桌面端账号卡片：失效用 warn 色、编辑 / 等待登录用 accent 色）
fn card_stroke(ui: &mut egui::Ui, warn: bool, accent: bool, add: impl FnOnce(&mut egui::Ui)) {
    card_stroke_pad(ui, warn, accent, 14.0, 14.0, add);
}

fn card_stroke_pad(
    ui: &mut egui::Ui,
    warn: bool,
    accent: bool,
    pad_x: f32,
    pad_y: f32,
    add: impl FnOnce(&mut egui::Ui),
) {
    let (w, color) = if accent {
        (1.5_f32, ACCENT())
    } else if warn {
        (1.0_f32, WARN())
    } else {
        (1.0_f32, BORDER())
    };
    egui::Frame::new()
        .fill(CARD())
        .stroke(Stroke::new(w, color))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(pad_x.round() as i8, pad_y.round() as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn info_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(label).size(12.0).color(MUTED()));
        ui.label(RichText::new(value).size(12.0).color(TEXT()));
    });
}

/// 一行自动换行的按钮，返回被点击按钮的下标
fn btn_row(ui: &mut egui::Ui, avail: f32, items: &[(&str, u8)]) -> Option<usize> {
    let widths: Vec<f32> = items.iter().map(|(l, _)| btn_width(ui, l)).collect();
    let mut clicked = None;
    flow_row(ui, avail.max(80.0), &widths, 8.0, |ui, i| {
        if small_btn(ui, items[i].0, items[i].1) {
            clicked = Some(i);
        }
    });
    clicked
}

/// 从 WebView 的 Cookie 整行里筛选出登录凭据（对齐桌面端 compose_cookie 的判定规则）
fn compose_cookie(raw: &str, required: &[&str], any_of: &[&str], keep: &[&str]) -> Option<String> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, String> = HashMap::new();
    for part in raw.split(';') {
        let part = part.trim();
        let Some((k, v)) = part.split_once('=') else { continue; };
        let name = k.trim();
        let val = v.trim();
        if name.is_empty() || val.is_empty() {
            continue;
        }
        if !keep.is_empty() && !keep.contains(&name) {
            continue;
        }
        if !map.contains_key(name) {
            order.push(name.to_string());
        }
        map.insert(name.to_string(), val.to_string());
    }
    let has = |k: &str| map.get(k).map(|v| !v.is_empty()).unwrap_or(false);
    let required_ok = !required.is_empty() && required.iter().all(|k| has(k));
    let any_ok = !any_of.is_empty() && any_of.iter().any(|k| has(k));
    if !required_ok && !any_ok {
        return None;
    }
    let joined = order
        .iter()
        .filter_map(|k| map.get(k).map(|v| format!("{}={}", k, v)))
        .collect::<Vec<_>>()
        .join("; ");
    if joined.is_empty() {
        None
    } else {
        Some(joined)
    }
}
