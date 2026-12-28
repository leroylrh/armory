//! YunX 工作区（Android）：解析下载 / 收藏 / 云盘账号 / 网盘浏览 / 分享浏览。
//!
//! 页面结构、侧栏分组与文案对齐桌面端 `crates/desktop/src/ui.rs` 的
//! `yunx_view` / `yunx_share_view` / `yunx_drive_view` / `yunx_accounts_view`，
//! 只把桌面端的横向排布改为竖屏自适应（按钮行自动换行，弹窗宽度随屏宽收窄）。

use crate::ui::{
    btn_width, chip_flow, flow_row, fmt_local_time, pill, progress_bar, shorten_chars, small_btn, ACCENT,
    ACCENT_BG, BODY, BORDER, CARD, MUTED, OK, OK_BG, SKY, SKY_BG, TEXT, TRACK, WARN, WARN_BG,
};
use armory_core::{download, drive, model, util, video, weblogin, yunx};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 交给 ui.rs 的下载任务（YunxUi 内部构造好闭包，ui.rs 只负责任务队列 / 进度 / 发布到系统下载目录）
pub(crate) struct YunxDownload {
    pub label: String,
    pub dest: PathBuf,
    pub run: Box<dyn FnOnce(&Arc<download::DlProgress>, &Arc<AtomicBool>) -> Result<(), String> + Send>,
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
    pwd_busy: bool,
    video_cookie_open: bool,
    video_cookie_bilibili: String,
    video_cookie_xhs: String,
    video_cookie_pixiv: String,
    drive_busy: bool,
    drive_multi: bool,
    drive_sort: u8,
    drive_creating: bool,
    drive_new_name: String,
    drive_edit: Option<(String, String)>,
    drive_edit_pending: Option<u8>,
    drive_confirm_del: Vec<drive::Entry>,
    more_menu_for: Option<String>,
    move_ui: Option<MoveUi>,
    share_dlg: Option<ShareDlg>,
    notice: String,
    notice_last: String,
    notice_since: f64,
    last_w: f32,
    /// 是否已进入过账号页（首次进入时自动刷新账号信息）
    acc_entered: bool,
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
            pwd_busy: false,
            video_cookie_open: false,
            video_cookie_bilibili: String::new(),
            video_cookie_xhs: String::new(),
            video_cookie_pixiv: String::new(),
            drive_busy: false,
            drive_multi: false,
            drive_sort: 0,
            drive_creating: false,
            drive_new_name: String::new(),
            drive_edit: None,
            drive_edit_pending: None,
            drive_confirm_del: Vec::new(),
            more_menu_for: None,
            move_ui: None,
            share_dlg: None,
            notice: String::new(),
            notice_last: String::new(),
            notice_since: 0.0,
            last_w: 360.0,
            acc_entered: false,
        }
    }

    pub(crate) fn set_input(&mut self, text: impl Into<String>) {
        self.input = text.into();
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.parsing
            || self.pan_web.is_some()
            || self.pan_info_busy
            || self.pwd_busy
            || self.drive_busy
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
                    for (_key, id, info) in items {
                        self.pan_infos.insert(id, info);
                    }
                }
                Bg::PwdLogin { key, add_new, res } => {
                    self.pwd_busy = false;
                    match res {
                        Ok(cred) => {
                            let label = self
                                .plats
                                .iter()
                                .find(|p| p.key == key)
                                .map(|p| p.label.to_string())
                                .unwrap_or_else(|| key.clone());
                            let acct = self.pwd_user.clone();
                            let id = self.login.add_account(&key, &cred, add_new, "password", &acct);
                            yunx::save_login(&self.login);
                            self.refresh_login();
                            self.pwd_key.clear();
                            self.pwd_pass.clear();
                            self.pwd_user.clear();
                            self.pan_add_new = false;
                            self.start_pan_refresh(ctx, Some((key.clone(), id)));
                            self.toast(format!("{} 登录成功，正在获取账号信息…", label), 0);
                        }
                        Err(e) => {
                            self.toast(format!("登录失败：{}", e), 1);
                        }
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

    fn open_web_login(&mut self, key: &str, _new_account: bool, ctx: &egui::Context) {
        if self.pan_web.is_some() {
            self.toast("当前已有登录窗口，请先完成或取消", 1);
            return;
        }
        let Some(spec) = weblogin::spec_for(key) else {
            self.toast("该平台暂不支持网页登录，请手动粘贴 Cookie", 1);
            return;
        };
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
            self.toast("已取消登录", 2);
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
            let label = weblogin::spec_for(key).map(|s| s.label.to_string()).unwrap_or_else(|| key.to_string());
            let id = self.login.add_account(key, &cred, add_new, "web", "");
            yunx::save_login(&self.login);
            self.refresh_login();
            self.pan_add_new = false;
            crate::web_login_close();
            self.pan_web = None;
            if key.starts_with("video_") {
                self.toast(format!("已保存 {} Cookie", label), 0);
                if self.video_cookie_open {
                    self.video_cookie_bilibili = self.login.get(video::COOKIE_BILIBILI);
                    self.video_cookie_xhs = self.login.get(video::COOKIE_XHS);
                    self.video_cookie_pixiv = self.login.get(video::COOKIE_PIXIV);
                }
            } else {
                let can_check = drive::platform_of_key(key).map(drive::is_drive_platform).unwrap_or(false);
                if can_check {
                    self.start_pan_refresh(ctx, Some((key.to_string(), id)));
                    self.toast(format!("已保存 {} Cookie，正在校验并获取账号信息…", label), 2);
                } else {
                    self.toast(format!("已保存 {} Cookie（该平台暂不支持在线校验）", label), 0);
                }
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
                let info = drive::account_info(pl, &cred);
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
            self.pwd_user.clear();
            self.pwd_pass.clear();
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
        fetch: impl FnOnce() -> Result<drive::DlSpec, String> + Send + 'static,
    ) -> YunxDownload {
        YunxDownload {
            label,
            dest: dest.clone(),
            run: Box::new(move |prog, cancel| {
                let spec = fetch()?;
                let agent = download::new_agent();
                let cands = download::candidates_for(&spec.url, &[]);
                let opts = model::DownloadOpts::default();
                yunx::download_resume_opts(&agent, &cands, &dest, 4, prog, cancel, &spec.headers, &opts)
            }),
        }
    }

    fn direct_download(&self, url: &str, name: &str) -> YunxDownload {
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
        YunxDownload {
            label,
            dest: dest.clone(),
            run: Box::new(move |prog, cancel| {
                let agent = download::new_agent();
                let cands = download::candidates_for(&url, &[]);
                let opts = model::DownloadOpts::default();
                yunx::download_resume_opts(&agent, &cands, &dest, 4, prog, cancel, &[], &opts)
            }),
        }
    }

    fn video_download(&self, media: video::VideoMedia, title: &str) -> YunxDownload {
        let dir = util::download_root().join("Video");
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join(crate::ui::safe_file_name(&media.file_name));
        let label = if media.quality.is_empty() {
            title.to_string()
        } else {
            format!("{} · {}", title, media.quality)
        };
        YunxDownload {
            label,
            dest: dest.clone(),
            run: Box::new(move |prog, cancel| {
                let opts = model::DownloadOpts::default();
                if media.is_hls {
                    video::download_hls(&media.url, &media.headers, &dest, prog, cancel, &opts)
                } else {
                    let agent = download::new_agent();
                    let cands = download::candidates_for(&media.url, &[]);
                    yunx::download_resume_opts(&agent, &cands, &dest, 4, prog, cancel, &media.headers, &opts)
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
    fn drive_entry_downloads(&self, platform: yunx::Platform, entries: &[drive::Entry]) -> Vec<YunxDownload> {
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
                    out.push(Self::spec_download(dest, label, move || drive::drive_download(platform, &f2)));
                }
            } else {
                let dest = Self::cloud_dest(&e.name);
                let label = format!("{} · {}", e.name, util::fmt_bytes(e.size));
                let f = e.clone();
                out.push(Self::spec_download(dest, label, move || drive::drive_download(platform, &f)));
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
                            out.push(Self::spec_download(dest, label, move || drive::share_download(&c2, &f2)));
                        }
                    }
                }
            } else {
                let dest = Self::cloud_dest(&e.name);
                let label = format!("{} · {}", e.name, util::fmt_bytes(e.size));
                let c = shctx.clone();
                let f = e.clone();
                out.push(Self::spec_download(dest, label, move || drive::share_download(&c, &f)));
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
                        .fill(ACCENT_BG)
                        .stroke(Stroke::new(1.0, ACCENT.gamma_multiply(0.35)))
                        .corner_radius(CornerRadius::same(255))
                        .inner_margin(Margin::symmetric(14, 8))
                        .show(ui, |ui| {
                            ui.set_max_width(max_w);
                            ui.label(RichText::new(n).size(12.5).color(ACCENT));
                        });
                });
        }
        // 侧栏分组（竖屏下改为横向 chip 排布，文案 / 顺序与桌面端一致）：解析下载 / 账号
        let login_pill = format!("已登录 {}/{}", self.login.logged_count(&self.plats), self.plats.len());
        let items = vec![
            (format!("解析下载 · 收藏 {}", self.favs.len()), self.tab == 0),
            (format!("账号 · {}", login_pill), self.tab == 1),
        ];
        if let Some(i) = chip_flow(ui, &items, avail) {
            self.tab = i as u8;
            if self.tab == 0 {
                // 从账号页 / 网盘页切回解析下载：退出网盘浏览
                if matches!(self.stage, Stage::Drive(_)) {
                    self.yunx_leave_drive();
                }
            }
        }
        if self.tab == 1 && !self.acc_entered {
            self.acc_entered = true;
            self.pan_info_loaded = true;
            self.start_pan_refresh(ctx, None);
        }
        ui.add_space(4.0);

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
        let w = modal_width(self.last_w.max(200.0));
        self.modals(ui, ctx, actions, w);
    }

    fn section_title(ui: &mut egui::Ui, text: &str) {
        ui.label(RichText::new(text).size(14.5).strong().color(TEXT));
        ui.add_space(2.0);
    }

    // ------------------------------------------------------------------ 解析下载页（对应桌面端 yunx_view）

    fn parse_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, actions: &mut Vec<YunxAction>) {
        let avail = ui.available_width();
        Self::section_title(ui, "粘贴分享文本或直链");
        let mut faved = self.yunx_is_fav(&self.input);
        let mut start_parse = false;
        let mut clear = false;
        let mut toggle_fav = false;
        crate::ui::card(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut self.input)
                    .hint_text(
                        RichText::new("例如：https://pan.quark.cn/s/xxxx 提取码：abcd\n或：https://www.bilibili.com/video/BV... / 抖音 / 快手 / 小红书 / 微博 / AcFun / Pixiv 分享链接")
                            .size(12.5)
                            .color(MUTED),
                    )
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(4.0);
            let fav_label = if faved { "★ 已收藏" } else { "★ 收藏" };
            let btns: Vec<(&str, u8)> = vec![("解析", 1), ("清空", 2), (fav_label, if faved { 2 } else { 0 })];
            if let Some(i) = btn_row(ui, avail - 28.0, &btns) {
                match i {
                    0 => start_parse = true,
                    1 => clear = true,
                    _ => toggle_fav = true,
                }
            }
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
                    pill(ui, "解析中", SKY_BG, SKY);
                    ui.label(RichText::new(&msg).size(12.5).color(MUTED));
                });
                self.stage = Stage::Parsing(msg);
            }
            Stage::Error(e) => {
                let url = yunx::detect(&self.input).url;
                crate::ui::card(ui, |ui| {
                    ui.label(RichText::new("无法解析").size(14.0).strong().color(WARN));
                    ui.add(egui::Label::new(RichText::new(e.as_str()).size(12.0).color(BODY)).wrap());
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
                    pill(ui, "直链 / GitHub", ACCENT_BG, ACCENT);
                    ui.add(egui::Label::new(RichText::new(shorten_chars(&url, 78)).size(12.0).color(TEXT)).wrap());
                    ui.add_space(4.0);
                    ui.label(RichText::new("保存文件名：").size(12.0).color(MUTED));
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
                    ui.label(RichText::new("保存到 系统「下载」/Armory").size(11.5).color(MUTED));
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
                        pill(ui, pl_label, SKY_BG, SKY);
                        pill(ui, kind_lbl, ACCENT_BG, ACCENT);
                    });
                    ui.add(egui::Label::new(RichText::new(&v.title).size(15.0).strong().color(TEXT)).wrap());
                    ui.add_space(4.0);
                    if !v.author.is_empty() {
                        ui.label(RichText::new(format!("作者：{}", v.author)).size(12.0).color(BODY));
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("共 {} 项", v.medias.len())).size(12.0).color(MUTED));
                        ui.label(RichText::new("保存到 系统「下载」/Armory").size(11.5).color(MUTED));
                    });
                    if !v.text.is_empty() && v.text != v.title {
                        ui.add(egui::Label::new(RichText::new(shorten_chars(&v.text, 180)).size(12.0).color(BODY)).wrap());
                    }
                    if !v.notice.is_empty() {
                        ui.add_space(2.0);
                        ui.label(RichText::new(&v.notice).size(11.5).color(WARN));
                    }
                    ui.add_space(6.0);
                    for (i, m) in v.medias.iter().enumerate() {
                        egui::Frame::new()
                            .fill(TRACK)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let is_img = m.kind == video::MediaKind::Image;
                                pill(
                                    ui,
                                    if is_img { "图片" } else if m.is_hls { "HLS" } else { "视频" },
                                    if is_img { SKY_BG } else { ACCENT_BG },
                                    if is_img { SKY } else { ACCENT },
                                );
                                ui.add(
                                    egui::Label::new(RichText::new(shorten_chars(&m.file_name, 56)).size(13.0).strong().color(TEXT)).wrap(),
                                );
                                let mut meta = m.quality.clone();
                                if m.size > 0 {
                                    if !meta.is_empty() {
                                        meta.push_str(" · ");
                                    }
                                    meta.push_str(&util::fmt_bytes(m.size as u64));
                                }
                                ui.label(RichText::new(meta).size(11.5).color(MUTED));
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
                    ui.label(RichText::new("下载任务可在「任务日志」查看进度 / 暂停 / 取消").size(11.0).color(MUTED));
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
            ui.label(RichText::new("我的收藏").size(14.0).strong().color(TEXT));
            pill(ui, &format!("{}", self.favs.len()), ACCENT_BG, ACCENT);
        });
        ui.add_space(2.0);
        if self.favs.is_empty() {
            pill(ui, "暂无收藏", TRACK, MUTED);
        } else {
            let favs = self.favs.clone();
            let mut remove_idx: Option<usize> = None;
            let mut reparse: Option<String> = None;
            let mut open_u: Option<String> = None;
            for (i, f) in favs.iter().enumerate() {
                crate::ui::card(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(format!("★ {}", f.title)).size(13.0).strong().color(TEXT)).truncate());
                    ui.add_space(2.0);
                    ui.horizontal_wrapped(|ui| {
                        pill(ui, &f.platform, TRACK, BODY);
                        if !f.passcode.is_empty() {
                            pill(ui, &format!("提取码 {}", f.passcode), WARN_BG, WARN);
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
                    ui.add(egui::Label::new(RichText::new(shorten_chars(&f.url, 88)).size(11.0).color(MUTED)).truncate());
                    ui.label(RichText::new(format!("收藏于 {}", f.time)).size(11.0).color(MUTED));
                });
                ui.add_space(4.0);
            }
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
                    pill(ui, pl_label, TRACK, BODY);
                    ui.add(egui::Label::new(RichText::new(shorten_chars(&s.url, 52)).size(12.0).color(BODY)).truncate());
                });
                let fav_label = if faved { "★ 已收藏" } else { "★ 收藏" };
                let btns: Vec<(&str, u8)> = vec![("打开分享页 ↗", 2), (fav_label, if faved { 2 } else { 0 })];
                if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                    match i {
                        0 => open_url = true,
                        _ => fav_toggle = true,
                    }
                }
                ui.label(RichText::new(format!("共 {} 项", s.files.len())).size(12.0).color(MUTED));
                if !logged {
                    egui::Frame::new()
                        .fill(SKY_BG)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                pill(ui, "未登录", SKY_BG, SKY);
                                ui.label(
                                    RichText::new(format!(
                                        "可浏览{}分享目录；下载直链与转存需要先到账号页对{}网页登录。",
                                        pl_label, pl_label
                                    ))
                                    .size(11.5)
                                    .color(BODY),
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
                        .selectable_label(root_sel, RichText::new("分享根目录").size(12.5).color(if root_sel { ACCENT } else { BODY }))
                        .clicked()
                        && !root_sel
                    {
                        goto = Some(Vec::new());
                    }
                    for (i, (_id, name)) in s.trail.iter().enumerate() {
                        ui.label(RichText::new("/").size(12.5).color(MUTED));
                        let last = i + 1 == s.trail.len();
                        if ui
                            .selectable_label(last, RichText::new(shorten_chars(name, 18)).size(12.5).color(if last { ACCENT } else { BODY }))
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
                    pill(ui, "处理中…", ACCENT_BG, ACCENT);
                }
                if !s.error.is_empty() {
                    egui::Frame::new()
                        .fill(WARN_BG)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(egui::Label::new(RichText::new(&s.error).size(11.5).color(WARN)).wrap());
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
                        .color(MUTED),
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
                                        egui::Label::new(RichText::new(shorten_chars(&f.name, 40)).size(12.5).color(TEXT))
                                            .wrap()
                                            .sense(egui::Sense::click()),
                                    )
                                    .clicked()
                                {
                                    enter = Some((f.id.clone(), f.name.clone()));
                                }
                                ui.horizontal_wrapped(|ui| {
                                    pill(ui, "文件夹", TRACK, MUTED);
                                    if small_btn(ui, "进入", 0) {
                                        enter = Some((f.id.clone(), f.name.clone()));
                                    }
                                });
                            } else {
                                ui.add(egui::Label::new(RichText::new(shorten_chars(&f.name, 44)).size(12.5).color(TEXT)).wrap());
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new(yunx::human_size(f.size)).size(11.5).color(MUTED));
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
        ui.horizontal_wrapped(|ui| {
            pill(ui, &format!("已登录 {}/{}", logged_n, self.plats.len()), ACCENT_BG, ACCENT);
            if self.pan_info_busy {
                pill(ui, "正在刷新账号信息…", SKY_BG, SKY);
            }
            ui.label(RichText::new("每个平台可登录多个账号；主账号用于列目录 / 转存 / 下载 / 解析").size(11.5).color(MUTED));
        });
        if small_btn(ui, "刷新", 2) && !self.pan_info_busy {
            self.pan_infos.clear();
            self.start_pan_refresh(ctx, None);
        }
        ui.add_space(4.0);
        let active_key: Option<&'static str> = self.pan_web.as_ref().map(|w| w.key);
        let plats = self.plats.clone();
        for p in &plats {
            let logged = self.login.logged_in(p.key);
            let editing = self.pan_edit_platform == p.key;
            let web_supported = weblogin::spec_for(p.key).is_some();
            let can_drive = drive::platform_of_key(p.key).map(drive::is_drive_platform).unwrap_or(false);
            let pwd_supported = drive::platform_of_key(p.key).map(drive::supports_password_login).unwrap_or(false);
            let web_active = active_key.is_some() && active_key == weblogin::spec_for(p.key).map(|s| s.key);
            let accounts = self.login.accounts_of(p.key);
            let primary = accounts.first().cloned();
            let info = primary.as_ref().and_then(|a| self.pan_infos.get(&a.id).cloned());
            let invalid = info.as_ref().and_then(|i| i.valid) == Some(false);
            card_stroke(ui, invalid, editing || web_active, |ui| {
                ui.horizontal_wrapped(|ui| {
                    crate::ui::letter_chip(ui, p.label, 34.0);
                    ui.label(RichText::new(p.label).size(14.0).strong().color(TEXT));
                    if logged {
                        pill(ui, "已登录", OK_BG, OK);
                        if accounts.len() > 1 {
                            pill(ui, &format!("{} 个账号", accounts.len()), ACCENT_BG, ACCENT);
                        }
                    } else {
                        pill(ui, "未登录", TRACK, MUTED);
                    }
                    if p.embed {
                        pill(ui, "解析 + 网盘", ACCENT_BG, ACCENT);
                    } else if can_drive {
                        pill(ui, "网盘浏览", ACCENT_BG, ACCENT);
                    } else if web_supported {
                        pill(ui, "仅保存 Cookie", TRACK, MUTED);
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
                        let acct = info
                            .as_ref()
                            .map(|i| i.account.clone())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| a.account.clone());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(name).size(13.0).strong().color(TEXT));
                            if !acct.trim().is_empty() {
                                ui.label(RichText::new(format!("· {}", drive::mask_account(&acct))).size(11.5).color(MUTED));
                            }
                            if invalid {
                                pill(ui, "登录态失效", WARN_BG, WARN);
                            }
                        });
                        if let Some(inf) = &info {
                            if let (Some(used), Some(total)) = (inf.used, inf.total) {
                                if total > 0 {
                                    let frac = (used as f64 / total as f64).clamp(0.0, 1.0) as f32;
                                    ui.horizontal_wrapped(|ui| {
                                        progress_bar(ui, frac, 140.0);
                                        ui.label(
                                            RichText::new(format!(
                                                "已用 {} / {}（{:.0}%）",
                                                util::fmt_bytes(used),
                                                util::fmt_bytes(total),
                                                frac * 100.0
                                            ))
                                            .size(11.0)
                                            .color(MUTED),
                                        );
                                    });
                                }
                            }
                        }
                        if invalid {
                            let e = info.as_ref().map(|i| i.err.clone()).unwrap_or_default();
                            if !e.is_empty() {
                                ui.label(RichText::new(format!("{}（点「更多」重新登录或退出）", e)).size(11.0).color(WARN));
                            }
                        }
                    }
                } else {
                    let desc = if pwd_supported && web_supported {
                        "点「去登录」：支持账号密码登录（自动换取登录凭据），也可网页登录 / 手动粘贴 Cookie"
                    } else if web_supported {
                        "点「去登录」弹出内置浏览器，登录后自动获取登录态；登录后可进入网盘浏览、下载、编辑文件"
                    } else if p.embed {
                        "该平台暂不支持网页登录：可手动粘贴 Cookie 后解析分享直链"
                    } else {
                        "该平台暂不支持网页登录：Cookie 先保存备用；请求该平台时会自动附带"
                    };
                    ui.add(egui::Label::new(RichText::new(desc).size(11.5).color(MUTED)).wrap());
                    if editing && self.pan_add_new {
                        pill(ui, "将保存为「添加账号」的新账号（不影响主账号）", ACCENT_BG, ACCENT);
                    }
                }
                // 操作按钮
                if web_active {
                    let btns: Vec<(&str, u8)> = vec![("取消登录", 2)];
                    if btn_row(ui, avail - 28.0, &btns).is_some() {
                        self.web_cancel();
                    }
                    pill(ui, "等待网页登录…", ACCENT_BG, ACCENT);
                } else if logged {
                    let btns: Vec<(&str, u8)> = if can_drive {
                        vec![("进入网盘", 1), ("更多", 2)]
                    } else {
                        vec![("账号信息", 0), ("更多", 2)]
                    };
                    if let Some(i) = btn_row(ui, avail - 28.0, &btns) {
                        if i == 0 && can_drive {
                            if let Some(pl) = drive::platform_of_key(p.key) {
                                self.yunx_drive_open(ctx, pl);
                            }
                        } else {
                            self.modal_key = p.key.to_string();
                            self.modal_expand = false;
                            self.pan_rename = None;
                            self.pan_kick_confirm.clear();
                        }
                    }
                } else {
                    let mut btns: Vec<(&str, u8)> = Vec::new();
                    if web_supported {
                        btns.push(("去登录", 1));
                        btns.push((if editing { "收起" } else { "手动 Cookie" }, 2));
                    }
                    btns.push(("打开网页 ↗", 2));
                    let clicked = btn_row(ui, avail - 28.0, &btns);
                    if let Some(i) = clicked {
                        if web_supported {
                            match i {
                                0 => self.pan_begin_login(ctx, p.key, false),
                                1 => {
                                    if self.pan_edit_platform == p.key {
                                        self.pan_edit_platform.clear();
                                        self.pan_add_new = false;
                                    } else {
                                        self.pan_edit_platform = p.key.to_string();
                                        self.pan_cookie_edit = self.login.get(p.key);
                                        self.pan_add_new = false;
                                    }
                                }
                                _ => {
                                    if !p.web.is_empty() {
                                        let _ = crate::open_url(p.web);
                                    }
                                }
                            }
                        } else if !p.web.is_empty() {
                            let _ = crate::open_url(p.web);
                        }
                    }
                }
                if web_active {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(ACCENT_BG)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(format!(
                                    "已在独立窗口打开 {} 登录页：扫码 / 验证码登录成功后会自动获取并保存登录信息并关闭窗口；关闭窗口或点「取消登录」可放弃。",
                                    p.label
                                ))
                                .size(11.5)
                                .color(ACCENT),
                            );
                        });
                }
                if editing {
                    ui.add_space(8.0);
                    egui::Frame::new()
                        .fill(TRACK)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(if self.pan_add_new {
                                    "如何获取 Cookie（手动兜底，保存为新账号）"
                                } else {
                                    "如何获取 Cookie（手动兜底）"
                                })
                                .size(12.5)
                                .strong()
                                .color(TEXT),
                            );
                            ui.add(egui::Label::new(RichText::new(p.hint).size(11.5).color(BODY)).wrap());
                        });
                    ui.add_space(6.0);
                    ui.add(
                        egui::TextEdit::multiline(&mut self.pan_cookie_edit)
                            .desired_rows(3)
                            .hint_text(RichText::new(format!("粘贴{} Cookie…", p.label)).size(12.5).color(MUTED))
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(6.0);
                    let save_label = if p.embed || can_drive { "保存并校验" } else { "保存 Cookie" };
                    let btns: Vec<(&str, u8)> = vec![(save_label, 1), ("取消", 2)];
                    if let Some(i) = btn_row(ui, avail - 28.0, &btns) {
                        if i == 0 {
                            let ck = self.pan_cookie_edit.trim().to_string();
                            if ck.is_empty() {
                                self.toast("请先粘贴 Cookie", 1);
                            } else {
                                let add_new = self.pan_add_new;
                                self.pan_add_new = false;
                                let id = self.login.add_account(p.key, &ck, add_new, "cookie", "");
                                yunx::save_login(&self.login);
                                self.refresh_login();
                                self.pan_edit_platform.clear();
                                self.pan_cookie_edit.clear();
                                let pkey = p.key.to_string();
                                let label = p.label.to_string();
                                if can_drive {
                                    self.start_pan_refresh(ctx, Some((pkey, id)));
                                    self.toast(format!("已保存 {} Cookie，正在校验并获取账号信息…", label), 2);
                                } else {
                                    self.toast(format!("已保存 {} Cookie（该平台暂不支持在线校验）", label), 0);
                                }
                            }
                        } else {
                            self.pan_edit_platform.clear();
                            self.pan_add_new = false;
                        }
                    }
                }
            });
            ui.add_space(6.0);
        }

        // 视频账号（放在云盘账号之后）
        ui.add_space(8.0);
        Self::section_title(ui, "视频账号");
        let video_items = [
            (video::VideoPlatform::Bilibili, "公开内容最高 720P；登录后可尝试 1080P"),
            (video::VideoPlatform::Xhs, "小红书解析需要登录 Cookie（web_session）"),
            (video::VideoPlatform::Pixiv, "登录后可查看受限作品并下载原图"),
        ];
        let configured_n = video_items
            .iter()
            .filter(|(vp, _)| vp.cookie_key().map(|k| !self.login.get(k).trim().is_empty()).unwrap_or(false))
            .count();
        ui.horizontal_wrapped(|ui| {
            pill(ui, &format!("已配置 {}/{}", configured_n, video_items.len()), ACCENT_BG, ACCENT);
            ui.label(RichText::new("可选 · 不登录也能解析公开视频；可网页登录自动获取 Cookie；凭证只保存在本机").size(11.5).color(MUTED));
        });
        ui.add_space(4.0);
        for (vp, desc) in video_items {
            let vkey = vp.cookie_key().unwrap_or("");
            let configured = !self.login.get(vkey).trim().is_empty();
            let web_active = active_key.is_some() && active_key == weblogin::spec_for(vkey).map(|s| s.key);
            card_stroke(ui, false, web_active, |ui| {
                ui.horizontal_wrapped(|ui| {
                    crate::ui::letter_chip(ui, vp.badge(), 34.0);
                    ui.label(RichText::new(vp.label()).size(14.0).strong().color(TEXT));
                    if configured {
                        pill(ui, "已配置", OK_BG, OK);
                    } else {
                        pill(ui, "未配置", TRACK, MUTED);
                    }
                });
                ui.label(RichText::new(desc).size(11.5).color(MUTED));
                if web_active {
                    let btns: Vec<(&str, u8)> = vec![("取消登录", 2)];
                    if btn_row(ui, avail - 28.0, &btns).is_some() {
                        self.web_cancel();
                    }
                    pill(ui, "等待网页登录…", ACCENT_BG, ACCENT);
                } else {
                    let lbl = if configured { "修改 Cookie" } else { "设置 Cookie" };
                    let btns: Vec<(&str, u8)> = vec![(lbl, 2), ("网页登录", 0)];
                    if let Some(i) = btn_row(ui, avail - 28.0, &btns) {
                        match i {
                            0 => {
                                self.video_cookie_bilibili = self.login.get(video::COOKIE_BILIBILI);
                                self.video_cookie_xhs = self.login.get(video::COOKIE_XHS);
                                self.video_cookie_pixiv = self.login.get(video::COOKIE_PIXIV);
                                self.video_cookie_open = true;
                            }
                            _ => self.open_web_login(vkey, false, ctx),
                        }
                    }
                }
                if web_active {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(ACCENT_BG)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(format!(
                                    "已在独立窗口打开 {} 登录页：扫码 / 验证码 / 密码登录成功后会自动获取并保存 Cookie 并关闭窗口；关闭窗口或点「取消登录」可放弃。",
                                    vp.label()
                                ))
                                .size(11.5)
                                .color(ACCENT),
                            );
                        });
                }
            });
            ui.add_space(6.0);
        }
    }

    // ------------------------------------------------------------------ 网盘浏览（对应桌面端 yunx_drive_view）

    fn drive_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, actions: &mut Vec<YunxAction>, mut d: DriveUi) {
        let avail = ui.available_width();
        let multi = self.drive_multi;
        let mut back_accounts = false;
        let mut dl_files: Vec<drive::Entry> = Vec::new();
        // 顶部信息卡里产生、在卡片外统一处理的动作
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
        {
            crate::ui::card(ui, |ui| {
                let here = if d.trail.is_empty() { "根目录" } else { d.trail.last().map(|t| t.1.as_str()).unwrap_or("根目录") };
                ui.horizontal_wrapped(|ui| {
                    pill(ui, &format!("{} 网盘", d.platform.label()), TRACK, BODY);
                    ui.label(RichText::new(format!("我的网盘 · {}", shorten_chars(here, 30))).size(12.5).color(BODY));
                    if multi && !d.selected.is_empty() {
                        pill(ui, &format!("已选 {} 项", d.selected.len()), ACCENT_BG, ACCENT);
                    }
                    ui.label(RichText::new(format!("共 {} 项", d.files.len())).size(12.0).color(MUTED));
                    // 桌面端用 Esc 返回账号列表；手机端没有 Esc，这里给一个显式入口
                    if small_btn(ui, "← 返回账号", 2) {
                        back_accounts = true;
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let root_sel = d.trail.is_empty();
                    if ui
                        .selectable_label(root_sel, RichText::new("我的网盘").size(12.5).color(if root_sel { ACCENT } else { BODY }))
                        .clicked()
                        && !root_sel
                    {
                        goto = Some(Vec::new());
                    }
                    for (i, (_id, name)) in d.trail.iter().enumerate() {
                        ui.label(RichText::new("/").size(12.5).color(MUTED));
                        let last = i + 1 == d.trail.len();
                        if ui
                            .selectable_label(last, RichText::new(shorten_chars(name, 18)).size(12.5).color(if last { ACCENT } else { BODY }))
                            .clicked()
                            && !last
                        {
                            goto = Some(d.trail[..=i].to_vec());
                        }
                    }
                });
                let mut btns: Vec<(&str, u8)> = vec![("新建文件夹", 0), ("刷新", 2)];
                if !d.trail.is_empty() {
                    btns.push(("↑ 上一级", 0));
                }
                if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                    match i {
                        0 => start_create = true,
                        1 => refresh = true,
                        _ => {
                            goto = Some(d.trail[..d.trail.len() - 1].to_vec());
                        }
                    }
                }
                if self.drive_creating {
                    ui.add_space(4.0);
                    ui.label(RichText::new("新文件夹名称：").size(12.0).color(MUTED));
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
                        .fill(WARN_BG)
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
                            ui.label(
                                RichText::new(format!(
                                    "确认删除 {} 共 {} 项？删除后会移入网盘回收站。",
                                    names.join("、"),
                                    self.drive_confirm_del.len()
                                ))
                                .size(12.0)
                                .color(WARN),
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
                let sel_all: Vec<drive::Entry> = d.files.iter().filter(|f| d.selected.contains(&f.id)).cloned().collect();
                let sel_dirs_n = sel_all.iter().filter(|f| f.is_dir).count();
                let all_selected = !d.files.is_empty() && d.selected.len() >= d.files.len();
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
                    ui.label(RichText::new("单击文件夹进入 · 双击文件下载 · 行尾「更多」里可重命名 / 移动 / 分享 / 删除").size(11.5).color(MUTED));
                } else {
                    let all_lbl = if all_selected { "取消全选".to_string() } else { format!("全选（{}）", d.files.len()) };
                    let dl_lbl = if sel_all.is_empty() {
                        "下载所选".to_string()
                    } else if sel_dirs_n > 0 {
                        format!("下载所选（{} 个文件 + {} 个文件夹）", sel_all.len() - sel_dirs_n, sel_dirs_n)
                    } else {
                        format!("下载所选（{} 个文件）", sel_all.len())
                    };
                    let del_lbl = if sel_all.is_empty() {
                        "删除所选".to_string()
                    } else {
                        format!("删除所选（{}）", sel_all.len())
                    };
                    let btns: Vec<(&str, u8)> = vec![
                        ("✓ 多选", 0),
                        (&all_lbl, 2),
                        (&dl_lbl, if sel_all.is_empty() { 0 } else { 1 }),
                        (&del_lbl, if sel_all.is_empty() { 2 } else { 0 }),
                        ("移动到…", 2),
                    ];
                    let widths: Vec<f32> = btns.iter().map(|(l, _)| btn_width(ui, l)).collect();
                    flow_row(ui, avail - 28.0, &widths, 8.0, |ui, i| {
                        if small_btn(ui, btns[i].0, btns[i].1) {
                            match i {
                                0 => multi_off = true,
                                1 => toggle_all = true,
                                2 if !sel_all.is_empty() => dl_selected = sel_all.clone(),
                                3 if !sel_all.is_empty() => del_selected = sel_all.clone(),
                                4 if !sel_all.is_empty() => move_selected = sel_all.clone(),
                                _ => {}
                            }
                        }
                    });
                }
                if small_btn(ui, sort_lbl, 2) {
                    self.drive_sort = (self.drive_sort + 1) % 4;
                }
                if self.drive_busy {
                    pill(ui, "处理中…", ACCENT_BG, ACCENT);
                }
                if !d.error.is_empty() {
                    egui::Frame::new()
                        .fill(WARN_BG)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(egui::Label::new(RichText::new(&d.error).size(11.5).color(WARN)).wrap());
                            if small_btn(ui, "重试", 0) {
                                refresh = true;
                            }
                        });
                }
                });
        }
        let avail2 = ui.available_width();
        ui.add_space(6.0);

        // 文件列表（按排序方式展示）
        let mut files = d.files.clone();
        match self.drive_sort {
            1 => files.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| b.name.to_lowercase().cmp(&a.name.to_lowercase()))),
            2 => files.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| b.size.cmp(&a.size))),
            3 => files.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.size.cmp(&b.size))),
            _ => files.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))),
        }
        if files.is_empty() {
            ui.add_space(10.0);
            if self.drive_busy {
                ui.label(RichText::new("正在读取目录…").size(14.0).strong().color(BODY));
            } else if !d.error.is_empty() {
                ui.label(RichText::new("目录读取失败").size(14.0).strong().color(BODY));
                ui.label(RichText::new("可点上方「重试」，或检查账号登录态后重新进入").size(11.5).color(MUTED));
            } else {
                ui.label(RichText::new("这个目录是空的").size(14.0).strong().color(BODY));
                ui.label(RichText::new("点上方「新建文件夹」开始整理，或返回上一级 / 账号列表").size(11.5).color(MUTED));
            }
        }
        let _ = avail2;
        let mut enter: Option<(String, String)> = None;
        for f in &files {
            let editing_this = self.drive_edit.as_ref().map(|x| x.0.as_str() == f.id.as_str()).unwrap_or(false);
            if editing_this {
                ui.horizontal_wrapped(|ui| {
                    if f.is_dir {
                        pill(ui, "文件夹", TRACK, MUTED);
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
            let row = |ui: &mut egui::Ui,
                       sel_change: &mut Option<(String, bool)>,
                       set_more: &mut bool,
                       enter_here: &mut bool,
                       dl_here: &mut bool| {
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
                                    egui::Label::new(RichText::new(shorten_chars(&f.name, 44)).size(12.5).color(TEXT))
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
                                pill(ui, "文件夹", TRACK, MUTED);
                                if small_btn(ui, "下载", 0) {
                                    *dl_here = true;
                                }
                                if small_btn(ui, "更多", 2) {
                                    *set_more = true;
                                }
                            });
                        } else {
                            ui.add(egui::Label::new(RichText::new(shorten_chars(&f.name, 52)).size(12.5).color(TEXT)).wrap());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(yunx::human_size(f.size)).size(11.5).color(MUTED));
                                if small_btn(ui, "下载", 0) {
                                    *dl_here = true;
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
                    .fill(ACCENT_BG)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(6, 2))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        row(ui, &mut sel_change, &mut set_more, &mut enter_here, &mut dl_here);
                    });
            } else {
                row(ui, &mut sel_change, &mut set_more, &mut enter_here, &mut dl_here);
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
            if dl_here && !f.is_dir {
                dl_files = vec![f.clone()];
            }
            ui.separator();
        }
        self.stage = Stage::Drive(DriveUi {
            platform: d.platform,
            trail: d.trail.clone(),
            files: files,
            selected: d.selected.clone(),
            error: d.error.clone(),
        });

        // 处理顶部卡片里的动作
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
                if dd.selected.len() == dd.files.len() && !dd.files.is_empty() {
                    dd.selected.clear();
                } else {
                    dd.selected = dd.files.iter().map(|f| f.id.clone()).collect();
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
        dl_files.extend(dl_selected);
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
                egui::Window::new("更多")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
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
                        if ui.button(RichText::new("删除").color(WARN)).clicked() {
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
                self.drive_edit_pending = None;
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
        if self.video_cookie_open {
            self.video_cookie_modal(ctx, w);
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
        let Some(p) = self.plats.iter().find(|p| p.key == key).cloned() else {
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
        let mut kick_ask: Option<String> = None;
        let mut kick_cancel = false;
        let mut kick_do: Option<String> = None;
        let expand = self.modal_expand;
        let frame = egui::Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(16));
        egui::Window::new("账号详情")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width((w - 32.0).max(200.0));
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
                ui.horizontal_wrapped(|ui| {
                    crate::ui::letter_chip(ui, &p.label, 42.0);
                    ui.label(RichText::new(name).size(17.0).strong().color(TEXT));
                    ui.label(RichText::new(format!("{} · 已登录", p.label)).size(12.0).color(OK));
                    if info.as_ref().and_then(|i| i.valid) == Some(false) {
                        pill(ui, "登录态失效", WARN_BG, WARN);
                    }
                    if small_btn(ui, "×", 2) {
                        close = true;
                    }
                });
                ui.add_space(8.0);
                egui::Frame::new()
                    .fill(TRACK)
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let acct = info
                            .as_ref()
                            .map(|i| i.account.clone())
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| primary.account.clone());
                        let acct_txt = if acct.trim().is_empty() { "—".to_string() } else { drive::mask_account(&acct) };
                        info_row(ui, "登录账号", &acct_txt);
                        info_row(
                            ui,
                            "登录时间",
                            &if primary.login_at <= 0 {
                                "登录时间未知".to_string()
                            } else {
                                fmt_local_time(primary.login_at as u64)
                            },
                        );
                        info_row(ui, "登录方式", primary.via_label());
                        if let Some(inf) = &info {
                            if let (Some(used), Some(total)) = (inf.used, inf.total) {
                                if total > 0 {
                                    let frac = (used as f64 / total as f64).clamp(0.0, 1.0) as f32;
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(RichText::new("空间容量").size(12.0).color(MUTED));
                                        progress_bar(ui, frac, 110.0);
                                        ui.label(RichText::new(format!("{} / {}", util::fmt_bytes(used), util::fmt_bytes(total))).size(11.5).color(BODY));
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
                            ui.label(RichText::new(cred_label).size(12.0).color(MUTED));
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
                            .fill(CARD)
                            .corner_radius(CornerRadius::same(6))
                            .stroke(Stroke::new(1.0_f32, BORDER))
                            .inner_margin(Margin::same(8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(egui::Label::new(RichText::new(preview).size(11.0).monospace().color(BODY)).wrap());
                            });
                        if info.as_ref().and_then(|i| i.valid) == Some(false) {
                            let e = info.as_ref().map(|i| i.err.clone()).unwrap_or_default();
                            if !e.is_empty() {
                                ui.label(RichText::new(format!("校验未通过：{}", e)).size(11.5).color(WARN));
                            }
                        }
                    });
                ui.add_space(8.0);
                ui.label(RichText::new(format!("账号（{}）", accounts.len())).size(13.5).strong().color(TEXT));
                ui.label(RichText::new("主账号用于列目录 / 转存 / 下载 / 解析").size(11.5).color(MUTED));
                ui.add_space(4.0);
                for a in &accounts {
                    let is_primary = a.id == primary_id;
                    egui::Frame::new()
                        .fill(if is_primary { ACCENT_BG } else { TRACK })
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
                                ui.label(RichText::new(dname.clone()).size(13.0).strong().color(TEXT));
                                if is_primary {
                                    pill(ui, "主账号", ACCENT, Color32::WHITE);
                                }
                            });
                            ui.label(
                                RichText::new(format!(
                                    "{} · {}",
                                    a.via_label(),
                                    if a.login_at <= 0 {
                                        "登录时间未知".to_string()
                                    } else {
                                        fmt_local_time(a.login_at as u64)
                                    }
                                ))
                                .size(11.0)
                                .color(MUTED),
                            );
                            if renaming {
                                if let Some((_, text)) = self.pan_rename.as_mut() {
                                    ui.add(
                                        egui::TextEdit::singleline(text)
                                            .hint_text(RichText::new("给这个账号起个名字（留空即恢复昵称）…").size(12.0).color(MUTED))
                                            .desired_width(f32::INFINITY),
                                    );
                                }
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
                btns.push(("手动 Cookie", 2));
                btns.push(("打开网页 ↗", 2));
                if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                    action = Some(match btns[i].0 {
                        "进入网盘" => "drive",
                        "网页登录" => "web",
                        "账号密码登录" => "pwd",
                        "手动 Cookie" => "cookie",
                        _ => "openweb",
                    });
                }
                ui.label(RichText::new("凭证只保存在本机；主账号被退出时，同平台剩余账号会自动补成主账号。").size(11.0).color(MUTED));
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
            match k {
                "drive" => {
                    self.modal_key.clear();
                    if let Some(pl) = drive::platform_of_key(&key) {
                        self.yunx_drive_open(ctx, pl);
                    }
                }
                "web" => {
                    self.modal_key.clear();
                    self.open_web_login(&key, false, ctx);
                }
                "pwd" => {
                    self.modal_key.clear();
                    self.pan_begin_login(ctx, &key, false);
                }
                "cookie" => {
                    self.modal_key.clear();
                    self.pan_edit_platform = key.clone();
                    self.pan_cookie_edit = self.login.get(&key);
                    self.pan_add_new = false;
                }
                "openweb" => {
                    if !p.web.is_empty() {
                        let _ = crate::open_url(p.web);
                    }
                }
                "add" => {
                    self.modal_key.clear();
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
            .fill(CARD)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(16));
        egui::Window::new(if adding {
            format!("添加{}账号", p.label)
        } else {
            format!("{}账号密码登录", p.label)
        })
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width((w - 32.0).max(200.0));
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "输入 {} 官方账号和密码，登录成功后自动换取登录凭据；遇到验证码 / 安全验证请改用网页登录",
                        p.label
                    ))
                    .size(11.5)
                    .color(MUTED),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            egui::Frame::new()
                .fill(TRACK)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let enabled = !self.pwd_busy;
                    ui.label(
                        RichText::new(if key == "123" {
                            "123 云盘账号（手机号 / 邮箱）"
                        } else {
                            "蓝奏云账号（手机号 / 邮箱 / 用户名）"
                        })
                        .size(12.0)
                        .color(BODY),
                    );
                    ui.add_enabled(
                        enabled,
                        egui::TextEdit::singleline(&mut self.pwd_user)
                            .hint_text(RichText::new("账号").size(12.5).color(MUTED))
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(2.0);
                    ui.label(RichText::new("密码").size(12.0).color(BODY));
                    let te = egui::TextEdit::singleline(&mut self.pwd_pass)
                        .password(true)
                        .hint_text(RichText::new("输入密码").size(12.5).color(MUTED))
                        .desired_width(f32::INFINITY);
                    let resp = ui.add_enabled(enabled, te);
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        submit = true;
                    }
                });
            ui.add_space(8.0);
            let lbl = if self.pwd_busy { "登录中…" } else { "登录" };
            let mut btns: Vec<(&str, u8)> = vec![(lbl, 1)];
            if web_supported {
                btns.push(("网页登录（推荐）", 0));
            }
            btns.push(("手动 Cookie", 2));
            btns.push(("取消", 2));
            if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                match btns[i].0 {
                    "手动 Cookie" => go_cookie = true,
                    "取消" => cancel = true,
                    "网页登录（推荐）" => go_web = true,
                    _ => {
                        if !self.pwd_busy {
                            submit = true;
                        }
                    }
                }
            }
            ui.label(RichText::new("密码只用于本次向官方接口换取凭据，不会保存、不会上传").size(11.0).color(MUTED));
        });
        if cancel {
            self.pwd_key.clear();
            self.pan_add_new = false;
            self.pwd_user.clear();
            self.pwd_pass.clear();
            return;
        }
        if go_web {
            if web_supported {
                self.pwd_key.clear();
                self.pwd_pass.clear();
                self.open_web_login(&key, false, ctx);
            }
            return;
        }
        if go_cookie {
            self.pwd_key.clear();
            self.pwd_pass.clear();
            self.pan_edit_platform = key.clone();
            self.pan_cookie_edit = if self.pan_add_new { String::new() } else { self.login.get(&key) };
            return;
        }
        if submit && !self.pwd_busy {
            let user = self.pwd_user.trim().to_string();
            let pass = self.pwd_pass.clone();
            if user.is_empty() || pass.is_empty() {
                self.toast("请输入账号和密码", 1);
                return;
            }
            let Some(pl) = drive::platform_of_key(&key) else { return; };
            self.pwd_busy = true;
            let add_new = self.pan_add_new;
            let tx = self.tx.clone();
            let c = ctx.clone();
            std::thread::spawn(move || {
                let res = drive::login_password(pl, &user, &pass);
                let _ = tx.send(Bg::PwdLogin { key, add_new, res });
                c.request_repaint();
            });
        }
    }

    fn video_cookie_modal(&mut self, ctx: &egui::Context, w: f32) {
        let mut save = false;
        let mut cancel = false;
        let active_key: Option<&'static str> = self.pan_web.as_ref().map(|x| x.key);
        let mut web_start: Option<&'static str> = None;
        let mut web_cancel = false;
        let frame = egui::Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(16));
        egui::Window::new("视频平台账号（可选）")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width((w - 32.0).max(200.0));
                ui.add(
                    egui::Label::new(
                        RichText::new("不登录也能解析 B 站（最高 720P）等公开内容；小红书需要登录 Cookie，B 站登录后可尝试 1080P，Pixiv 登录后可看受限作品。\n获取方式：点下方「网页登录」在弹出的窗口里登录对应网站，成功后自动获取并填入 Cookie；也可浏览器登录后 F12 → 网络请求里复制 Cookie 请求头手动粘贴。凭证只保存在本机。")
                            .size(11.5)
                            .color(MUTED),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                for (label, hint_txt, key, val) in [
                    ("哔哩哔哩 Cookie", "SESSDATA=...; bili_jct=...", video::COOKIE_BILIBILI, &mut self.video_cookie_bilibili),
                    ("小红书 Cookie", "web_session=...; a1=...", video::COOKIE_XHS, &mut self.video_cookie_xhs),
                    ("Pixiv Cookie", "PHPSESSID=...", video::COOKIE_PIXIV, &mut self.video_cookie_pixiv),
                ] {
                    let web_active = active_key.is_some() && active_key == weblogin::spec_for(key).map(|s| s.key);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(label).size(12.0).color(BODY));
                        if web_active {
                            if small_btn(ui, "取消登录", 2) {
                                web_cancel = true;
                            }
                            pill(ui, "等待网页登录…", ACCENT_BG, ACCENT);
                        } else if small_btn(ui, "网页登录", 0) {
                            web_start = Some(key);
                        }
                    });
                    ui.add(
                        egui::TextEdit::multiline(val)
                            .desired_rows(2)
                            .hint_text(RichText::new(hint_txt).size(12.0).color(MUTED))
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(6.0);
                }
                let btns: Vec<(&str, u8)> = vec![("保存", 1), ("取消", 2)];
                if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                    if i == 0 {
                        save = true;
                    } else {
                        cancel = true;
                    }
                }
            });
        if web_cancel {
            self.web_cancel();
        }
        if let Some(k) = web_start {
            if self.pan_web.is_some() {
                self.toast("当前已有登录窗口，请先完成或取消", 1);
            } else {
                self.open_web_login(k, false, ctx);
            }
        }
        if cancel {
            self.video_cookie_open = false;
            return;
        }
        if save {
            let b = self.video_cookie_bilibili.trim().to_string();
            let x = self.video_cookie_xhs.trim().to_string();
            let p = self.video_cookie_pixiv.trim().to_string();
            self.login.set(video::COOKIE_BILIBILI, &b);
            self.login.set(video::COOKIE_XHS, &x);
            self.login.set(video::COOKIE_PIXIV, &p);
            yunx::save_login(&self.login);
            self.refresh_login();
            self.video_cookie_open = false;
            self.toast("视频平台账号已保存", 0);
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
            .fill(CARD)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(16));
        egui::Window::new("移动到")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width((w - 32.0).max(200.0));
                let extra = if n_entries > 2 { format!(" 等 {} 项", n_entries) } else { String::new() };
                ui.label(RichText::new(format!("将 {}{} 移动到：", title, extra)).size(12.0).color(BODY));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let root_sel = trail.is_empty();
                    if ui
                        .selectable_label(root_sel, RichText::new("我的网盘").size(12.5).color(if root_sel { ACCENT } else { BODY }))
                        .clicked()
                        && !root_sel
                    {
                        goto = Some(Vec::new());
                    }
                    for (i, (_id, name)) in trail.iter().enumerate() {
                        ui.label(RichText::new("/").size(12.5).color(MUTED));
                        let last = i + 1 == trail.len();
                        if ui
                            .selectable_label(last, RichText::new(shorten_chars(name, 16)).size(12.5).color(if last { ACCENT } else { BODY }))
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
                        ui.label(RichText::new("正在读取目录…").size(12.5).color(MUTED));
                    });
                } else if !err.is_empty() {
                    ui.label(RichText::new(err.clone()).size(12.0).color(WARN));
                    if small_btn(ui, "重试", 0) {
                        retry = true;
                    }
                } else if dirs.is_empty() {
                    ui.label(RichText::new("当前目录没有子文件夹，可直接移动到此处").size(12.0).color(MUTED));
                } else {
                    for dd in &dirs {
                        let blocked = self_ids.contains(&dd.id);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(shorten_chars(&dd.name, 30)).size(12.5).color(if blocked { MUTED } else { TEXT }));
                            if !blocked && small_btn(ui, "进入", 0) {
                                let mut t = trail.clone();
                                t.push((dd.id.clone(), dd.name.clone()));
                                goto = Some(t);
                            } else if blocked {
                                pill(ui, "不可选", TRACK, MUTED);
                            }
                        });
                    }
                }
                let cur_dir = trail.last().map(|t| t.0.clone()).unwrap_or_default();
                let blocked_here = self_ids.contains(&cur_dir);
                if blocked_here {
                    ui.label(RichText::new("不能移动到所选文件夹自身或其子目录").size(11.5).color(WARN));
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
            .fill(CARD)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(16));
        egui::Window::new("分享")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width((w - 32.0).max(200.0));
                ui.label(RichText::new(format!("分享「{}」", shorten_chars(&name, 24))).size(13.0).strong().color(TEXT));
                ui.add_space(6.0);
                if busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("正在创建分享链接，请稍候…").size(12.0).color(BODY));
                    });
                } else if !err.is_empty() {
                    ui.label(RichText::new(err.clone()).size(12.0).color(WARN));
                    let btns: Vec<(&str, u8)> = vec![("重试", 0), ("关闭", 2)];
                    if let Some(i) = btn_row(ui, ui.available_width(), &btns) {
                        if i == 0 {
                            retry = true;
                        } else {
                            close = true;
                        }
                    }
                } else {
                    ui.label(RichText::new("分享链接：").size(11.5).color(MUTED));
                    let mut link_buf = url.clone();
                    ui.add(egui::TextEdit::singleline(&mut link_buf).desired_width(f32::INFINITY).interactive(false));
                    ui.add_space(4.0);
                    if pwd.is_empty() {
                        ui.label(RichText::new("无需提取码").size(12.0).color(OK));
                    } else {
                        ui.label(RichText::new(format!("提取码：{}", pwd)).size(12.0).color(TEXT));
                    }
                    ui.label(
                        RichText::new(if period == 0 {
                            "· 永久有效".to_string()
                        } else {
                            format!("· 有效期 {} 天", period)
                        })
                        .size(11.5)
                        .color(MUTED),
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
    let (w, color) = if accent {
        (1.5_f32, ACCENT)
    } else if warn {
        (1.0_f32, WARN)
    } else {
        (1.0_f32, BORDER)
    };
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(w, color))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn info_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(label).size(12.0).color(MUTED));
        ui.label(RichText::new(value).size(12.0).color(TEXT));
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