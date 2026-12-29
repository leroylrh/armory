//! Android 设置持久化与设置页（对齐桌面端 `settings_modal` 的六个页签、文案与控件样式）。
//!
//! 竖屏自适应：桌面左侧导航改为顶部横向 chip 导航；底部状态与三个按钮分两行铺满；
//! 其余分组卡片、主题卡片、开关、步进器、分段按钮与桌面端同款黑白灰阶视觉。

use armory_core::model::{self, Settings};
use armory_core::sync;
use armory_core::util;
use eframe::egui::{self, Align, Color32, CornerRadius, FontFamily, Layout, Margin, RichText, Stroke, Vec2};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

use crate::theme::*;

pub const REPO_URL: &str = "https://gitee.com/luoronghui/soft-manager";

pub fn releases_page_url() -> String {
    format!("{}/releases", REPO_URL)
}

// ---------------------------------------------------------------------------
// 生效设置全局槽（供后台下载线程读取，不依赖界面引用）
// ---------------------------------------------------------------------------

static ACTIVE: OnceLock<RwLock<Settings>> = OnceLock::new();

fn active_slot() -> &'static RwLock<Settings> {
    ACTIVE.get_or_init(|| RwLock::new(Settings::default()))
}

pub fn active() -> Settings {
    active_slot().read().map(|g| g.clone()).unwrap_or_default()
}

pub fn set_active(s: &Settings) {
    if let Ok(mut g) = active_slot().write() {
        *g = s.clone();
    }
}

/// 当前生效的下载参数（重试 / 限速 / 镜像 / 线程数）
pub fn download_profile() -> (model::DownloadOpts, usize, Vec<String>) {
    let s = active();
    let opts = s.download_opts();
    let threads = s.threads.clamp(1, 32);
    let mirrors = s.active_mirrors();
    (opts, threads, mirrors)
}

// ---------------------------------------------------------------------------
// 持久化
// ---------------------------------------------------------------------------

fn settings_path() -> PathBuf {
    util::appdata_dir().join("settings.json")
}

pub fn load() -> Settings {
    let p = settings_path();
    let exists = p.exists();
    let mut s = std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str::<Settings>(&t).ok())
        .unwrap_or_default();
    if s.theme.trim().is_empty() {
        s.theme = "system".into();
    }
    if s.mirrors.is_empty() {
        s.mirrors = model::DEFAULT_MIRRORS.iter().map(|x| x.to_string()).collect();
    }
    if s.sync_kind.trim().is_empty() {
        s.sync_kind = "folder".into();
    }
    // Android 默认下载期间保持唤醒（沿用原有行为）；仅首次创建设置时写入默认值
    if !exists {
        s.keep_awake = true;
    }
    s.dirty = false;
    set_active(&s);
    util::set_download_root(&s.download_dir);
    s
}

pub fn save_to_disk(s: &mut Settings) {
    s.threads = s.threads.clamp(1, 32);
    s.concurrency = s.concurrency.clamp(1, 8);
    s.retry_count = s.retry_count.min(10);
    s.speed_limit_mbps = s.speed_limit_mbps.min(100);
    s.dirty = false;
    if let Ok(txt) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(settings_path(), txt);
    }
    util::set_download_root(&s.download_dir);
    set_active(s);
}

/// 按当前设置解析并应用主题（同时更新全局调色板与 egui 样式）
pub fn apply_theme(ctx: &egui::Context, s: &Settings) {
    let (_, pal) = crate::theme::resolve(&s.theme, crate::system_is_dark());
    crate::theme::apply(ctx, pal);
}

// ---------------------------------------------------------------------------
// 设置页状态
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Appearance,
    Download,
    Komi,
    Repo,
    Rescan,
    Sync,
}

pub enum SettingsEvent {
    None,
    Saved { github_token: String },
    Rescan,
    SyncNow,
    TestSync,
    CheckUpdate,
    InstallUpdate { name: String, url: String },
    ReloadData,
}

pub struct SettingsUi {
    pub open: bool,
    tab: SettingsTab,
    pub settings: Settings,
    backup: Settings,
    /// 同步 / 测试连接进入后台后的状态文案
    pub sync_last: String,
    pub sync_busy: bool,
    pub notice: String,
    /// 系统权限状态缓存（Android 端下载设置页展示；约 500ms 刷新一次）
    perm_install_ok: bool,
    perm_notif_applicable: bool,
    perm_notif_ok: bool,
    perm_battery_ok: bool,
    perm_all_files_ok: bool,
    perm_checked_at: Option<Instant>,
    /// 检查新版状态（由主界面后台线程更新）
    pub update_checking: bool,
    pub update_result: Option<Result<crate::selfupdate::ReleaseInfo, String>>,
    /// 密码输入框明文切换
    pw_github_visible: bool,
    pw_gitee_visible: bool,
    pw_sync_visible: bool,
    pw_webdav_visible: bool,
    /// 导出 / 导入后台任务
    backup_rx: Option<Receiver<Result<(bool, String), String>>>,
    backup_busy: bool,
    pub backup_notice: String,
    import_pick_pending: bool,
    needs_reload: bool,
}

impl SettingsUi {
    pub fn new(settings: Settings) -> Self {
        Self {
            open: false,
            tab: SettingsTab::Appearance,
            backup: settings.clone(),
            settings,
            sync_last: String::new(),
            sync_busy: false,
            notice: String::new(),
            perm_install_ok: true,
            perm_notif_applicable: false,
            perm_notif_ok: true,
            perm_battery_ok: true,
            perm_all_files_ok: true,
            perm_checked_at: None,
            update_checking: false,
            update_result: None,
            pw_github_visible: false,
            pw_gitee_visible: false,
            pw_sync_visible: false,
            pw_webdav_visible: false,
            backup_rx: None,
            backup_busy: false,
            backup_notice: String::new(),
            import_pick_pending: false,
            needs_reload: false,
        }
    }

    pub fn set_update_result(&mut self, res: Result<crate::selfupdate::ReleaseInfo, String>) {
        self.update_checking = false;
        self.update_result = Some(res);
    }

    /// 刷新系统权限状态（安装未知应用 / 通知 / 电池优化 / 所有文件访问）
    fn refresh_permissions(&mut self) {
        let now = Instant::now();
        if self.perm_checked_at.map_or(true, |t| now.duration_since(t) >= Duration::from_millis(500)) {
            self.perm_checked_at = Some(now);
            self.perm_install_ok = crate::has_install_permission();
            self.perm_notif_applicable = crate::notification_permission_applicable();
            self.perm_notif_ok = crate::has_notification_permission();
            self.perm_battery_ok = crate::is_ignoring_battery_optimizations();
            self.perm_all_files_ok = crate::has_all_files_permission();
        }
    }

    /// 后台导出 / 导入结果轮询
    fn poll_backup_task(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        // 导入文件选择器：用户选完（或取消）后读取路径并在后台解密合并
        if self.import_pick_pending {
            if !crate::pick_files_running() {
                self.import_pick_pending = false;
                match crate::pick_files_take() {
                    Ok(files) if !files.is_empty() => {
                        let path = PathBuf::from(&files[0]);
                        let pw = self.settings.sync_password.clone();
                        let (tx, rx) = channel();
                        self.backup_rx = Some(rx);
                        self.backup_busy = true;
                        self.backup_notice = "正在导入备份…".into();
                        let ui_ctx = ctx.clone();
                        std::thread::spawn(move || {
                            let res = sync::import_file(&path, &pw)
                                .map(|r| (true, r.summary()))
                                .map_err(|e| format!("导入失败：{}", e));
                            let _ = std::fs::remove_file(&path);
                            let _ = tx.send(res);
                            ui_ctx.request_repaint();
                        });
                    }
                    Ok(_) => {}
                    Err(e) => self.backup_notice = format!("导入失败：{}", e),
                }
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(150));
            }
        }
        let got = self.backup_rx.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some(res) = got {
            self.backup_rx = None;
            self.backup_busy = false;
            match res {
                Ok((imported, msg)) => {
                    self.backup_notice = msg;
                    if imported {
                        self.sync_last = "备份已导入".into();
                        self.needs_reload = true;
                    }
                }
                Err(e) => self.backup_notice = e,
            }
        }
        if self.backup_busy {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
    }

    /// 导出加密备份：写入应用缓存后发布到系统「下载」/Armory
    fn start_export(&mut self, ctx: &egui::Context) {
        if self.settings.sync_password.trim().is_empty() {
            self.backup_notice = "请先在上方「加密密码」中设置密码，再导出备份".into();
            return;
        }
        if self.backup_busy {
            return;
        }
        let pw = self.settings.sync_password.clone();
        let (tx, rx) = channel();
        self.backup_rx = Some(rx);
        self.backup_busy = true;
        self.backup_notice = "正在导出备份…".into();
        let ui_ctx = ctx.clone();
        std::thread::spawn(move || {
            let tmp = util::appdata_dir().join("export_tmp");
            let _ = std::fs::remove_dir_all(&tmp);
            let res = sync::export_to_folder(&tmp, &pw).and_then(|sum| {
                let name = sum
                    .path
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Armory-Sync.json".into());
                crate::publish_to_downloads_uri(&sum.path, &name)
                    .map(|(label, _)| (false, format!("已导出 {} 条 → {}", sum.total, label)))
                    .map_err(|e| format!("导出失败：{}", e))
            });
            let _ = std::fs::remove_dir_all(&tmp);
            let _ = tx.send(res);
            ui_ctx.request_repaint();
        });
    }

    pub fn open(&mut self) {
        self.backup = self.settings.clone();
        self.backup.dirty = false;
        self.open = true;
        self.notice.clear();
    }

    /// 放弃未保存更改并恢复打开设置前的主题与配置
    pub fn cancel(&mut self, ctx: &egui::Context) {
        self.settings = self.backup.clone();
        self.settings.dirty = false;
        self.restore_theme(ctx);
        self.open = false;
    }

    fn restore_theme(&self, ctx: &egui::Context) {
        apply_theme(ctx, &self.settings);
    }

    /// 渲染整屏设置页；返回需要在主界面执行的动作
    pub fn page(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) -> SettingsEvent {
        let pal = crate::theme::current();
        let mut event = SettingsEvent::None;
        let mut save_requested = false;
        let mut apply_requested = false;
        let mut cancel_requested = false;
        self.poll_backup_task(ctx, ui);

        let full_w = ui.available_width();
        ui.set_width(full_w);
        ui.spacing_mut().item_spacing.y = 0.0;

        // ---------- 页签导航（紧凑网格：默认 3 列 × 2 行；窄屏 / 大字体自动降为 2 列，避免文字挤压） ----------
        egui::Frame::new()
            .fill(pal.sidebar)
            .inner_margin(Margin::symmetric(14, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let tabs: [(SettingsTab, &str, &str); 6] = [
                    (SettingsTab::Appearance, "外", "外观与行为"),
                    (SettingsTab::Download, "下", "下载与网络"),
                    (SettingsTab::Komi, "K", "Komi 商店"),
                    (SettingsTab::Repo, "新", "更新与项目"),
                    (SettingsTab::Rescan, "扫", "本机扫描"),
                    (SettingsTab::Sync, "同", "同步与备份"),
                ];
                let gap = 6.0;
                let avail = ui.available_width();
                let cols: usize = if avail >= 330.0 { 3 } else { 2 };
                let col_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(84.0);
                let rows: Vec<&[(SettingsTab, &str, &str)]> = tabs.chunks(cols).collect();
                for (ri, row) in rows.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for (tab, icon, title) in *row {
                            if settings_tab_chip(ui, &pal, self.tab == *tab, icon, title, col_w) {
                                self.tab = *tab;
                            }
                        }
                    });
                    if ri + 1 < rows.len() {
                        ui.add_space(5.0);
                    }
                }
            });
        // 分隔线
        let sep_rect = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(full_w, 1.0));
        ui.painter().rect_filled(sep_rect, 0.0, pal.border);
        ui.add_space(1.0);

        // ---------- 底部操作栏（单行紧凑：左侧同步状态，右侧取消 / 应用 / 保存，始终可见） ----------
        let bar_h = 56.0;
        egui::TopBottomPanel::bottom("settings_bottom_bar")
            .exact_height(bar_h)
            .frame(
                egui::Frame::new()
                    .fill(pal.panel_hover)
                    .stroke(Stroke::new(1.0, pal.border))
                    .inner_margin(Margin::symmetric(14, 8)),
            )
            .show_inside(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if action_btn(ui, &pal, "保存", 0, 62.0).clicked() {
                            save_requested = true;
                        }
                        let can_apply = self.settings.dirty;
                        let apply_resp =
                            ui.add_enabled_ui(can_apply, |ui| action_btn(ui, &pal, "应用", 1, 58.0)).inner;
                        if apply_resp.clicked() {
                            apply_requested = true;
                        }
                        if action_btn(ui, &pal, "取消", 2, 54.0).clicked() {
                            cancel_requested = true;
                        }
                        // 剩余左侧空间：同步状态 pill + 保存提示（过长自动截断）
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if self.settings.dirty {
                                pill(ui, "未保存", pal.warn_bg, pal.warn);
                            } else {
                                pill(ui, "已同步", pal.ok_bg, pal.ok);
                            }
                            if !self.notice.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&self.notice).size(11.0).color(pal.text2),
                                    )
                                    .truncate(),
                                );
                            }
                        });
                    });
                });
            });

        // ---------- 内容区 ----------
        let body_rect = ui.available_rect_before_wrap();
        let mut body_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(body_rect)
                .layout(Layout::top_down(Align::Min)),
        );
        egui::ScrollArea::vertical()
            .id_salt("settings_body")
            .auto_shrink([false, false])
            .show(&mut body_ui, |ui| {
                ui.add_space(9.0);
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(16, 0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 7.0;
                            match self.tab {
                                SettingsTab::Appearance => self.tab_appearance(ctx, ui, &pal),
                                SettingsTab::Download => self.tab_download(ui, &pal),
                                SettingsTab::Komi => self.tab_komi(ui, &pal),
                                SettingsTab::Repo => self.tab_repo(ui, &pal, &mut event),
                                SettingsTab::Rescan => self.tab_rescan(ui, &pal, &mut event),
                                SettingsTab::Sync => self.tab_sync(ctx, ui, &pal, &mut event),
                            }
                            ui.add_space(12.0);
                        });
                    });
            });

        // ---------- 保存 / 应用 / 取消 ----------
        if save_requested || apply_requested {
            let mut s = self.settings.clone();
            save_to_disk(&mut s);
            self.settings = s.clone();
            self.backup = s.clone();
            apply_theme(ctx, &self.settings);
            let token = self.settings.github_token.clone();
            event = SettingsEvent::Saved { github_token: token };
            self.notice = "设置已保存".into();
            if save_requested {
                self.open = false;
            }
        } else if cancel_requested {
            self.cancel(ctx);
        }
        if self.needs_reload {
            self.needs_reload = false;
            event = SettingsEvent::ReloadData;
        }

        event
    }

    // ---------- 外观与行为 ----------
    fn tab_appearance(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, pal: &Palette) {
        section_title(ui, pal, "主题外观");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let w = ((ui.available_width() - 16.0) / 3.0).max(92.0);
            let modes: [(&str, &str, &str, Option<Palette>); 3] = [
                ("light", "简洁白", "浅色黑白灰阶", Some(crate::theme::light())),
                ("dark", "简洁黑", "深色黑白灰阶", Some(crate::theme::dark())),
                ("system", "跟随系统", "跟随 Android 切换", None),
            ];
            for (mode, title, sub, tp) in modes {
                let selected = self.settings.theme == mode;
                if theme_card(ui, pal, w, 122.0, title, sub, tp.as_ref(), selected) && !selected {
                    self.settings.theme = mode.to_string();
                    self.settings.dirty = true;
                    apply_theme(ctx, &self.settings);
                }
            }
        });
        ui.add_space(4.0);
        settings_card(ui, pal, |ui| {
            ui.label(
                RichText::new("简洁视觉系统：纯黑白灰阶 + 琥珀仅作警告语义色；主操作按钮黑底白字（深色主题自动反转为白底黑字）。")
                    .size(11.5)
                    .color(pal.muted),
            );
        });
    }

    // ---------- 下载与网络 ----------
    fn tab_download(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        section_title(ui, pal, "下载存放位置");
        settings_card(ui, pal, |ui| {
            ui.label(RichText::new("实际保存到").size(11.5).color(pal.muted));
            ui.label(
                RichText::new(util::download_root().display().to_string())
                    .size(12.0)
                    .color(pal.text2),
            );
            ui.add_space(3.0);
            ui.label(
                RichText::new("Android 端文件保存在应用专属目录下的 SoftwareHub 文件夹；下载完成后同步保存到系统「下载」/Armory。")
                    .size(11.5)
                    .color(pal.muted),
            );
        });

        // 系统权限（Android）：按需引导，不阻塞首次启动；状态每 500ms 刷新，授权返回即更新
        if cfg!(target_os = "android") {
            self.refresh_permissions();
            if !(self.perm_install_ok && self.perm_notif_ok && self.perm_battery_ok && self.perm_all_files_ok) {
                ui.ctx().request_repaint_after(Duration::from_millis(700));
            }
            let install_ok = self.perm_install_ok;
            let notif_applicable = self.perm_notif_applicable;
            let notif_ok = self.perm_notif_ok;
            let battery_ok = self.perm_battery_ok;
            let all_files_ok = self.perm_all_files_ok;
            let mut req_install = false;
            let mut req_notif = false;
            let mut req_battery = false;
            let mut req_all_files = false;
            section_title(ui, pal, "系统权限");
            settings_card(ui, pal, |ui| {
                if perm_row(
                    ui,
                    pal,
                    "安装未知应用",
                    "下载 APK 后由系统安装器安装",
                    install_ok,
                    "已允许",
                    "去开启",
                ) {
                    req_install = true;
                }
                if notif_applicable {
                    divider(ui, pal);
                    if perm_row(
                        ui,
                        pal,
                        "通知",
                        "后台下载进度与完成提醒",
                        notif_ok,
                        "已开启",
                        "去开启",
                    ) {
                        req_notif = true;
                    }
                }
                divider(ui, pal);
                if perm_row(
                    ui,
                    pal,
                    "电池优化",
                    "关闭优化后长时间后台下载更稳定",
                    battery_ok,
                    "已放行",
                    "去设置",
                ) {
                    req_battery = true;
                }
                divider(ui, pal);
                if perm_row(
                    ui,
                    pal,
                    "所有文件访问权限",
                    "文件夹同步读写公共目录（如 Documents/ArmorySync）",
                    all_files_ok,
                    "已允许",
                    "去开启",
                ) {
                    req_all_files = true;
                }
            });
            if req_install {
                crate::request_install_permission();
                self.perm_checked_at = None;
            }
            if req_notif {
                crate::request_notification_permission();
                self.perm_checked_at = None;
            }
            if req_battery {
                crate::request_ignore_battery_optimizations();
                self.perm_checked_at = None;
            }
            if req_all_files {
                crate::request_all_files_permission();
                self.perm_checked_at = None;
            }
        }

        section_title(ui, pal, "任务与线程");
        settings_card(ui, pal, |ui| {
            if setting_row(ui, pal, "任务并发数", "1–8 个任务同时进行，超出排队等待", |ui| {
                stepper(ui, pal, &mut self.settings.concurrency, 1, 8)
            }) {
                self.settings.dirty = true;
            }
            divider(ui, pal);
            if setting_row(ui, pal, "下载线程数", "1–32 线程分片并发，失败自动换通道重试", |ui| {
                stepper(ui, pal, &mut self.settings.threads, 1, 32)
            }) {
                self.settings.dirty = true;
            }
            divider(ui, pal);
            if setting_row(ui, pal, "失败自动重试次数", "分块失败后自动重试（0–10 次，默认 4；保留进度可断点续传）", |ui| {
                stepper(ui, pal, &mut self.settings.retry_count, 0, 10)
            }) {
                self.settings.dirty = true;
            }
            divider(ui, pal);
            if setting_row_w(ui, pal, "下载速度限制", "MB/s，0 = 不限速（全部下载线程合计）", 176.0, |ui| {
                let c = stepper(ui, pal, &mut self.settings.speed_limit_mbps, 0, 100);
                if self.settings.speed_limit_mbps == 0 {
                    pill(ui, "不限速", pal.panel_hover, pal.muted);
                } else {
                    ui.label(RichText::new("MB/s").size(11.5).color(pal.muted));
                }
                c
            }) {
                self.settings.dirty = true;
            }
            divider(ui, pal);
            if setting_row(ui, pal, "下载时保持唤醒", "下载期间保持屏幕/CPU 唤醒，任务结束后恢复", |ui| {
                toggle_switch(ui, pal, &mut self.settings.keep_awake)
            }) {
                self.settings.dirty = true;
            }
        });

        section_title(ui, pal, "剪贴板");
        settings_card(ui, pal, |ui| {
            if setting_row(
                ui,
                pal,
                "剪贴板分享链接检测",
                "应用在前台时检测剪贴板，发现网盘 / 视频分享链接在解析页上方提示",
                |ui| toggle_switch(ui, pal, &mut self.settings.clipboard_detect),
            ) {
                self.settings.dirty = true;
            }
        });

        section_title(ui, pal, "GitHub 镜像加速");
        settings_card(ui, pal, |ui| {
            if setting_row(ui, pal, "启用镜像加速", "仅 github.com，其他域名直连", |ui| {
                toggle_switch(ui, pal, &mut self.settings.mirror_enabled)
            }) {
                self.settings.dirty = true;
            }
            divider(ui, pal);
            if setting_row(ui, pal, "自动测速选最快通道", "下载前探测最快通道（≤4.5 秒）", |ui| {
                toggle_switch(ui, pal, &mut self.settings.auto_mirror)
            }) {
                self.settings.dirty = true;
            }
            divider(ui, pal);
            ui.horizontal(|ui| {
                ui.label(RichText::new("镜像列表").size(14.0).strong().color(pal.text));
                pill(ui, &format!("{} 个", self.settings.mirrors.len()), pal.accent_bg, pal.accent);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_btn(ui, pal, "恢复默认", 2, 76.0).clicked() {
                        self.settings.mirrors = model::DEFAULT_MIRRORS.iter().map(|s| s.to_string()).collect();
                        self.settings.dirty = true;
                    }
                });
            });
            ui.add_space(2.0);
            let mut remove_idx: Option<usize> = None;
            for (i, m) in self.settings.mirrors.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 44.0).max(120.0);
                    let r = ui.add(
                        egui::TextEdit::singleline(m)
                            .hint_text("https://")
                            .desired_width(w)
                            .font(egui::FontId::new(12.0, FontFamily::Proportional)),
                    );
                    if r.changed() {
                        self.settings.dirty = true;
                    }
                    if action_btn(ui, pal, "删除", 2, 40.0).clicked() {
                        remove_idx = Some(i);
                    }
                });
            }
            if let Some(i) = remove_idx {
                if i < self.settings.mirrors.len() {
                    self.settings.mirrors.remove(i);
                    self.settings.dirty = true;
                }
            }
        });
    }

    // ---------- Komi 商店 ----------
    fn tab_komi(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        section_title(ui, pal, "翻译");
        settings_card(ui, pal, |ui| {
            if setting_row(
                ui,
                pal,
                "自动翻译 Komi 简介、RELEASE 与 README",
                "打开 Komi 仓库详情时，自动把英文简介、最新 Release 说明与 README 译为中文",
                |ui| toggle_switch(ui, pal, &mut self.settings.auto_translate_komi),
            ) {
                self.settings.dirty = true;
            }
            ui.add_space(6.0);
            pill(ui, "MyMemory", pal.sky_bg, pal.sky);
            ui.label(
                RichText::new("使用 MyMemory 免费翻译接口（无需密钥）；译文按原文本地缓存，相同内容不重复调用接口，额度用完暂停期间已缓存译文仍可用。")
                    .size(11.5)
                    .color(pal.muted),
            );
        });

        section_title(ui, pal, "GitHub 访问");
        settings_card(ui, pal, |ui| {
            let has = !self.settings.github_token.trim().is_empty();
            ui.label(
                RichText::new("可选。填写后 Star / 取消 Star、读取仓库信息走 GitHub 官方接口，配额更高、更稳定；不填也能用（匿名配额较低）。")
                    .size(11.5)
                    .color(pal.muted),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!("高级 · GitHub 令牌（{}）", if has { "已填写" } else { "可选，未填写" }))
                    .size(12.5)
                    .color(pal.text2),
            );
            if password_field_with_eye(
                ui,
                &mut self.settings.github_token,
                &mut self.pw_github_visible,
                "github.com → Settings → Developer settings → Fine-grained tokens",
            ) {
                self.settings.dirty = true;
            }
        });
    }

    // ---------- 更新与项目 ----------
    fn tab_repo(&mut self, ui: &mut egui::Ui, pal: &Palette, event: &mut SettingsEvent) {
        let cur_ver = crate::VERSION;
        section_title(ui, pal, "藏器版本与更新");
        settings_card(ui, pal, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new("藏器").size(16.0).strong().color(pal.text));
                pill(ui, &format!("v{}", cur_ver), pal.accent_bg, pal.accent);
            });
            ui.add_space(2.0);
            let repo = egui::Label::new(RichText::new(REPO_URL).size(12.0).color(pal.accent))
                .sense(egui::Sense::click());
            if ui.add(repo).on_hover_text("点击在浏览器打开项目仓库").clicked() {
                let _ = crate::open_url(REPO_URL);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let checking = self.update_checking;
                let label = if checking { "正在检查…" } else { "检查新版" };
                if action_btn(ui, pal, label, 0, 108.0).clicked() && !checking {
                    self.update_checking = true;
                    self.update_result = None;
                    *event = SettingsEvent::CheckUpdate;
                }
                if action_btn(ui, pal, "打开发布页 ↗", 1, 116.0).clicked() {
                    let _ = crate::open_url(&crate::selfupdate::releases_page_url());
                }
            });
            if self.update_checking {
                ui.add_space(6.0);
                pill(ui, "检查中", pal.sky_bg, pal.sky);
            }
            if let Some(res) = &self.update_result {
                ui.add_space(6.0);
                match res {
                    Ok(info) => {
                        let newer = crate::selfupdate::is_newer(&info.version, cur_ver);
                        let mut install: Option<(String, String)> = None;
                        let mut open_page = false;
                        egui::Frame::new()
                            .fill(pal.panel_hover)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                if newer {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        pill(ui, "发现新版本", pal.warn_bg, pal.warn);
                                        ui.label(
                                            RichText::new(format!("v{}（当前 v{}）", info.version, cur_ver))
                                                .size(12.5)
                                                .strong()
                                                .color(pal.text),
                                        );
                                    });
                                } else {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        pill(ui, "已是最新", pal.ok_bg, pal.ok);
                                        ui.label(
                                            RichText::new(format!("远端最新 {} · 当前 v{}", info.tag, cur_ver))
                                                .size(12.5)
                                                .color(pal.text2),
                                        );
                                    });
                                }
                                if !info.published_at.is_empty() {
                                    ui.label(
                                        RichText::new(format!(
                                            "发布于 {}",
                                            info.published_at.replace('T', " ").trim_end_matches('Z')
                                        ))
                                        .size(11.0)
                                        .color(pal.muted),
                                    );
                                }
                                if newer {
                                    let notes = crate::selfupdate::md_preview(&crate::selfupdate::release_notes_of(&info.body));
                                    ui.add_space(4.0);
                                    if notes.trim().is_empty() {
                                        ui.label(RichText::new("该版本暂无更新说明，可打开发布页查看。").size(11.5).color(pal.muted));
                                    } else {
                                        ui.label(RichText::new("更新内容").size(12.5).strong().color(pal.text));
                                        egui::ScrollArea::vertical()
                                            .id_salt("settings_update_notes")
                                            .max_height(150.0)
                                            .auto_shrink([false, false])
                                            .show(ui, |ui| {
                                                ui.add(
                                                    egui::Label::new(RichText::new(notes).size(12.0).color(pal.text2))
                                                        .wrap(),
                                                );
                                            });
                                    }
                                    ui.add_space(6.0);
                                    if let Some(asset) = crate::selfupdate::pick_asset(&info.assets) {
                                        if action_btn(ui, pal, &format!("下载并安装新版 v{}", info.version), 0, 180.0).clicked() {
                                            install = Some((asset.name.clone(), asset.url.clone()));
                                        }
                                    } else {
                                        ui.label(
                                            RichText::new("该版本暂无 Android 安装包，可打开发布页查看或等待上传。")
                                                .size(11.5)
                                                .color(pal.warn),
                                        );
                                        ui.add_space(4.0);
                                        if action_btn(ui, pal, "打开发布页 ↗", 1, 116.0).clicked() {
                                            open_page = true;
                                        }
                                    }
                                }
                            });
                        if let Some((name, url)) = install {
                            *event = SettingsEvent::InstallUpdate { name, url };
                        }
                        if open_page {
                            let _ = crate::open_url(&crate::selfupdate::releases_page_url());
                        }
                    }
                    Err(e) if e.contains("尚无") => {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            pill(ui, "已是最新", pal.ok_bg, pal.ok);
                            ui.label(
                                RichText::new(format!("{}，当前 v{} 即最新版本", e, cur_ver))
                                    .size(12.0)
                                    .color(pal.text2),
                            );
                        });
                    }
                    Err(e) => {
                        egui::Frame::new()
                            .fill(pal.danger_bg)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(format!("检查失败：{}", e)).size(11.5).color(pal.danger));
                            });
                    }
                }
            }
        });

        settings_card(ui, pal, |ui| {
            if setting_row(
                ui,
                pal,
                "自动检测更新",
                "启动约 2 秒后在后台检查 Gitee Release，之后每 6 小时检查一次；发现新版本时发通知提示（只提示，不会自动下载或安装）",
                |ui| toggle_switch(ui, pal, &mut self.settings.auto_check_update),
            ) {
                self.settings.dirty = true;
            }
        });

        section_title(ui, pal, "Gitee 访问（进阶）");
        settings_card(ui, pal, |ui| {
            let has = !self.settings.gitee_token.trim().is_empty();
            ui.label(
                RichText::new(format!("高级 · Gitee 私人令牌（{}）", if has { "已填写" } else { "可选，未填写" }))
                    .size(12.5)
                    .color(pal.text2),
            );
            ui.label(
                RichText::new("可选。用于提高 Gitee API 的调用配额（检查新版、读取 Release 说明）；不填也能正常检查更新。")
                    .size(11.5)
                    .color(pal.muted),
            );
            if password_field_with_eye(
                ui,
                &mut self.settings.gitee_token,
                &mut self.pw_gitee_visible,
                "gitee.com → 设置 → 安全设置 → 私人令牌",
            ) {
                self.settings.dirty = true;
            }
        });
    }

    // ---------- 本机扫描 ----------
    fn tab_rescan(&mut self, ui: &mut egui::Ui, pal: &Palette, event: &mut SettingsEvent) {
        let file = armory_core::android_apps::load();
        let total = file.entries.len();
        let installed = file.entries.iter().filter(|e| e.installed).count();
        let ignored = file.ignored.len();
        section_title(ui, pal, "本机扫描与自动发现");
        settings_card(ui, pal, |ui| {
            ui.label(RichText::new("已发现的条目").size(14.0).strong().color(pal.text));
            ui.label(
                RichText::new(format!(
                    "共 {} 项 · 已安装 {} 项 · 已忽略 {} 项",
                    total, installed, ignored
                ))
                .size(11.5)
                .color(pal.muted),
            );
            ui.add_space(6.0);
            if action_btn(ui, pal, "立即重新扫描", 0, 124.0).clicked() {
                *event = SettingsEvent::Rescan;
                self.notice = "正在重新扫描…".into();
            }
        });
        ui.add_space(4.0);
        settings_card(ui, pal, |ui| {
            ui.label(
                RichText::new("扫描 PackageManager 中可启动的应用，更新名称 / 版本 / 安装状态，并保留已填写的主页与 GitHub 链接。")
                    .size(11.5)
                    .color(pal.muted),
            );
        });
    }

    // ---------- 同步与备份 ----------
    fn tab_sync(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, pal: &Palette, event: &mut SettingsEvent) {
        let apps = armory_core::android_apps::load();
        let komi_n = armory_core::komi::load().favorites.len();
        let fav_n = armory_core::yunx::load_favs().len();
        let cookie_n: usize = armory_core::yunx::load_login()
            .accounts
            .values()
            .map(|v| v.len())
            .sum();

        section_title(ui, pal, "同步与导出范围");
        settings_card(ui, pal, |ui| {
            for (name, n) in [
                ("本地发现的应用", apps.entries.len()),
                ("忽略名单", apps.ignored.len()),
                ("Komi Store 收藏", komi_n),
                ("YunX 收藏", fav_n),
                ("Cookie 账号", cookie_n),
            ] {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(name).size(13.5).strong().color(pal.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        pill(ui, &format!("{}", n), pal.accent_bg, pal.accent);
                    });
                });
                ui.add_space(2.0);
            }
        });

        section_title(ui, pal, "加密密码");
        let mut pw_edited = false;
        settings_card(ui, pal, |ui| {
            if password_field_with_eye(
                ui,
                &mut self.settings.sync_password,
                &mut self.pw_sync_visible,
                "设置加密密码（导出与同步必填）",
            ) {
                pw_edited = true;
            }
            ui.add_space(3.0);
            ui.label(
                RichText::new("备份与同步均加密保存；其它设备需填写同一密码。忘记密码将无法恢复备份或远端数据。")
                    .size(11.0)
                    .color(pal.muted),
            );
        });
        if pw_edited {
            self.settings.dirty = true;
        }

        section_title(ui, pal, "导出 / 导入");
        settings_card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let busy = self.backup_busy;
                if action_btn(ui, pal, if busy { "处理中…" } else { "导出备份" }, 0, 116.0).clicked() && !busy {
                    self.start_export(ctx);
                }
                if action_btn(ui, pal, "导入备份", 1, 116.0).clicked() && !busy {
                    if self.settings.sync_password.trim().is_empty() {
                        self.backup_notice = "请先在上方「加密密码」中填写备份密码，再导入".into();
                    } else {
                        match crate::pick_files_open() {
                            Ok(()) => {
                                self.import_pick_pending = true;
                                self.backup_notice = "请选择要导入的藏器备份文件…".into();
                            }
                            Err(e) => self.backup_notice = format!("无法打开文件选择器：{}", e),
                        }
                    }
                }
            });
            ui.add_space(3.0);
            ui.label(
                RichText::new("导出：生成加密 JSON 备份并保存到系统「下载」/Armory；导入：选择备份文件解密后与当前数据合并（同一条目以备份为准）。")
                    .size(11.0)
                    .color(pal.muted),
            );
            if !self.backup_notice.is_empty() {
                ui.add_space(3.0);
                ui.add(
                    egui::Label::new(RichText::new(&self.backup_notice).size(12.0).color(pal.text2)).wrap(),
                );
            }
        });

        section_title(ui, pal, "同步目标");
        settings_card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let cur = self.settings.sync_kind.clone();
                for (key, label) in [("folder", "文件夹"), ("webdav", "WebDAV")] {
                    if seg_button(ui, pal, label, cur == key, 92.0) && cur != key {
                        self.settings.sync_kind = key.into();
                        self.settings.dirty = true;
                    }
                }
            });
            ui.add_space(4.0);
            if self.settings.sync_kind == "webdav" {
                for (label, hint, val) in [
                    ("WebDAV 地址", "https://dav.example.com/remote.php/dav/files/你/", &mut self.settings.sync_webdav_url),
                    ("账号", "WebDAV 用户名", &mut self.settings.sync_webdav_user),
                ] {
                    let r = ui.add(
                        egui::TextEdit::singleline(val)
                            .hint_text(hint)
                            .desired_width(f32::INFINITY),
                    );
                    if r.changed() {
                        self.settings.dirty = true;
                    }
                    let _ = label;
                }
                let mut pass_edited = false;
                if password_field_with_eye(
                    ui,
                    &mut self.settings.sync_webdav_pass,
                    &mut self.pw_webdav_visible,
                    "WebDAV 应用密码",
                ) {
                    pass_edited = true;
                }
                if pass_edited {
                    self.settings.dirty = true;
                }
            } else {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.settings.sync_folder)
                        .hint_text("同步文件夹路径（如 /storage/emulated/0/Documents/ArmorySync）")
                        .desired_width(f32::INFINITY),
                );
                if r.has_focus() && crate::ime_bottom_px() > 0.0 {
                    ui.scroll_to_rect(r.rect.expand2(egui::vec2(0.0, 14.0)), Some(Align::Center));
                }
                if r.changed() {
                    self.settings.dirty = true;
                }
                if cfg!(target_os = "android") && !crate::has_all_files_permission() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("文件夹同步需要「所有文件访问权限」才能读写公共目录。")
                            .size(11.0)
                            .color(pal.warn),
                    );
                    ui.add_space(3.0);
                    if action_btn(ui, pal, "去开启所有文件访问权限", 0, 170.0).clicked() {
                        crate::request_all_files_permission();
                        self.perm_checked_at = None;
                    }
                }
            }
            divider(ui, pal);
            if setting_row(ui, pal, "自动同步", "启动后与定时间隔自动检查远端并同步", |ui| {
                toggle_switch(ui, pal, &mut self.settings.sync_auto)
            }) {
                self.settings.dirty = true;
            }
        });

        section_title(ui, pal, "同步操作");
        settings_card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if action_btn(ui, pal, "立即同步", 0, 100.0).clicked() && !self.sync_busy {
                    *event = SettingsEvent::SyncNow;
                }
                if action_btn(ui, pal, "测试连接", 1, 100.0).clicked() && !self.sync_busy {
                    *event = SettingsEvent::TestSync;
                }
            });
            ui.add_space(4.0);
            if self.sync_busy {
                pill(ui, "处理中…", pal.accent_bg, pal.accent);
            }
            if self.sync_last.is_empty() {
                ui.label(RichText::new("尚未同步").size(11.5).color(pal.muted));
            } else {
                ui.label(RichText::new(&self.sync_last).size(12.0).color(pal.text2));
            }
        });
    }
}

// ---------------------------------------------------------------------------
// 设置专用控件（样式与桌面端 settings_* 一致）
// ---------------------------------------------------------------------------

/// 密码输入框右侧的眼睛按钮：点击切换显示 / 隐藏密码（纯绘制图标）
fn eye_toggle_button(ui: &mut egui::Ui, pal: &Palette, visible: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(38.0, 34.0), egui::Sense::click());
    let bg = if resp.hovered() { pal.panel_hover } else { pal.input_bg };
    let border = if resp.hovered() { pal.border_strong } else { pal.border };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(6), bg);
    p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, border), egui::StrokeKind::Inside);
    let c = rect.center();
    let col = if visible { pal.text } else { pal.muted };
    let rx = 8.0_f32;
    let ry = 5.0_f32;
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
    p.circle_stroke(c, 2.4, Stroke::new(1.3, col));
    p.circle_filled(c, 1.0, col);
    if !visible {
        p.line_segment(
            [egui::pos2(c.x - 6.8, c.y + 5.8), egui::pos2(c.x + 6.8, c.y - 5.8)],
            Stroke::new(1.5, col),
        );
    }
    resp
}

/// 带显示/隐藏眼睛按钮的密码输入框；返回内容是否变更
pub(crate) fn password_field_with_eye(
    ui: &mut egui::Ui,
    value: &mut String,
    visible: &mut bool,
    placeholder: &str,
) -> bool {
    let pal = crate::theme::current();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let w = (ui.available_width() - 44.0).max(120.0);
        let r = ui.add(
            egui::TextEdit::singleline(value)
                .password(!*visible)
                .hint_text(RichText::new(placeholder).size(12.5).color(pal.muted))
                .desired_width(w),
        );
        changed = r.changed();
        // 软键盘弹出时把正在编辑的输入框滚动到可视区域，避免被底部操作栏/键盘遮挡
        if r.has_focus() && crate::ime_bottom_px() > 0.0 {
            ui.scroll_to_rect(r.rect.expand2(egui::vec2(0.0, 14.0)), Some(Align::Center));
        }
        if eye_toggle_button(ui, &pal, *visible).clicked() {
            *visible = !*visible;
            ui.ctx().request_repaint();
        }
    });
    changed
}

pub(crate) fn pill(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(7, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).color(fg));
        });
}

fn section_title(ui: &mut egui::Ui, pal: &Palette, title: &str) {
    ui.label(RichText::new(title).size(15.0).strong().color(pal.text));
}

fn settings_card(ui: &mut egui::Ui, pal: &Palette, add: impl FnOnce(&mut egui::Ui)) {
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

fn divider(ui: &mut egui::Ui, pal: &Palette) {
    ui.add_space(4.0);
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, pal.border);
    ui.add_space(4.0);
}

fn setting_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    title: &str,
    desc: &str,
    right: impl FnOnce(&mut egui::Ui) -> bool,
) -> bool {
    setting_row_w(ui, pal, title, desc, 136.0, right)
}

fn setting_row_w(
    ui: &mut egui::Ui,
    pal: &Palette,
    title: &str,
    desc: &str,
    ctrl_w: f32,
    right: impl FnOnce(&mut egui::Ui) -> bool,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let avail = ui.available_width();
        let text_w = (avail - ctrl_w - 10.0).max(120.0);
        ui.allocate_ui_with_layout(Vec2::new(text_w, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(text_w);
            let r = ui.add(
                egui::Label::new(RichText::new(title).size(14.0).strong().color(pal.text)).wrap(),
            );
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

/// 系统权限行：左侧标题 + 说明，右侧状态 pill（已授权）或主按钮（未授权去开启）
fn perm_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    title: &str,
    desc: &str,
    ok: bool,
    ok_label: &str,
    btn_label: &str,
) -> bool {
    ui.horizontal(|ui| {
        let right_w = 76.0;
        let text_w = (ui.available_width() - right_w - 8.0).max(110.0);
        ui.allocate_ui_with_layout(
            Vec2::new(text_w, 0.0),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_width(text_w);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new(title).size(13.5).strong().color(pal.text));
                if !desc.is_empty() {
                    ui.label(RichText::new(desc).size(10.5).color(pal.muted));
                }
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ok {
                // 固定尺寸状态徽标（不随父布局拉伸，保持与右侧按钮同高）
                let (rect, _) = ui.allocate_exact_size(Vec2::new(58.0, 22.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, CornerRadius::same(11), pal.ok_bg);
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    ok_label,
                    egui::FontId::new(11.0, FontFamily::Proportional),
                    pal.ok,
                );
                false
            } else {
                action_btn(ui, pal, btn_label, 0, 68.0).clicked()
            }
        })
        .inner
    })
    .inner
}

fn toggle_switch(ui: &mut egui::Ui, pal: &Palette, on: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(46.0, 26.0), egui::Sense::click());
    let clicked = resp.clicked();
    if clicked {
        *on = !*on;
    }
    let track = if resp.hovered() {
        if *on {
            pal.accent_hover
        } else {
            pal.border_strong
        }
    } else if *on {
        pal.accent
    } else {
        pal.border_strong
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(13), track);
    let r = 9.0;
    let cx = if *on { rect.right() - r - 4.0 } else { rect.left() + r + 4.0 };
    let thumb = if pal.dark && *on { pal.accent_text } else { Color32::WHITE };
    p.circle_filled(egui::pos2(cx, rect.center().y), r, thumb);
    let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    clicked
}

fn stepper(ui: &mut egui::Ui, pal: &Palette, val: &mut usize, min: usize, max: usize) -> bool {
    let mut changed = false;
    let btn = 30.0;
    let minus_on = *val > min;
    let plus_on = *val < max;
    // 从右到左布局：＋ 数值 −
    let plus = ui.add_enabled(
        plus_on,
        egui::Button::new(RichText::new("＋").size(14.0).color(pal.text))
            .fill(pal.panel_hover)
            .stroke(Stroke::new(1.0, pal.border))
            .min_size(Vec2::splat(btn)),
    );
    if plus.clicked() && *val < max {
        *val += 1;
        changed = true;
    }
    let (r, _) = ui.allocate_exact_size(Vec2::new(46.0, btn), egui::Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(6), pal.input_bg);
    ui.painter().rect_stroke(
        r,
        CornerRadius::same(6),
        Stroke::new(1.0, pal.border),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        format!("{}", *val),
        egui::FontId::new(12.5, FontFamily::Proportional),
        pal.text,
    );
    let minus = ui.add_enabled(
        minus_on,
        egui::Button::new(RichText::new("−").size(14.0).color(pal.text))
            .fill(if minus_on { pal.accent_bg } else { pal.panel_hover })
            .stroke(Stroke::new(1.0, pal.border))
            .min_size(Vec2::splat(btn)),
    );
    if minus.clicked() && *val > min {
        *val = val.saturating_sub(1).max(min);
        changed = true;
    }
    changed
}

fn seg_button(ui: &mut egui::Ui, pal: &Palette, label: &str, selected: bool, width: f32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 32.0), egui::Sense::click());
    let p = ui.painter();
    let bg = if selected {
        pal.accent
    } else if resp.hovered() {
        pal.panel_hover
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, CornerRadius::same(6), bg);
    if !selected {
        p.rect_stroke(
            rect.shrink(0.5),
            CornerRadius::same(6),
            Stroke::new(1.0, pal.border),
            egui::StrokeKind::Inside,
        );
    }
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::new(12.5, FontFamily::Proportional),
        if selected { pal.accent_text } else { pal.text2 },
    );
    resp.clicked()
}

fn action_btn(ui: &mut egui::Ui, pal: &Palette, label: &str, kind: u8, width: f32) -> egui::Response {
    // kind: 0 = Primary（黑底白字 / 深色反转），1 = Soft，2 = Ghost
    let (fill, stroke, fg) = match kind {
        0 => (pal.accent, Color32::TRANSPARENT, pal.accent_text),
        1 => (pal.panel_hover, pal.border, pal.text),
        _ => (Color32::TRANSPARENT, pal.border, pal.text2),
    };
    let b = egui::Button::new(RichText::new(label).size(12.5).color(fg))
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(6))
        .min_size(Vec2::new(width, 34.0));
    ui.add(b)
}

fn settings_tab_chip(
    ui: &mut egui::Ui,
    pal: &Palette,
    selected: bool,
    icon: &str,
    title: &str,
    width: f32,
) -> bool {
    let icon_sz = 22.0;
    let gap = 6.0;
    let pad = 8.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 36.0), egui::Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(8), pal.panel);
        p.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0, pal.accent),
            egui::StrokeKind::Inside,
        );
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(8), pal.panel_hover);
    }
    let crect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + pad + icon_sz / 2.0, rect.center().y),
        Vec2::splat(icon_sz),
    );
    let (bg, fg) = if selected {
        (pal.accent, pal.accent_text)
    } else {
        (pal.accent_bg, pal.accent)
    };
    p.rect_filled(crect, CornerRadius::same(6), bg);
    p.text(
        crect.center(),
        egui::Align2::CENTER_CENTER,
        icon,
        egui::FontId::new(11.5, FontFamily::Proportional),
        fg,
    );
    p.text(
        egui::pos2(rect.left() + pad + icon_sz + gap, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::new(12.3, FontFamily::Proportional),
        if selected { pal.text } else { pal.text2 },
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn draw_mini_window(p: &egui::Painter, rect: egui::Rect, radius: CornerRadius, tp: &Palette) {
    p.rect_filled(rect, radius, tp.bg);
    p.rect_stroke(rect, radius, Stroke::new(1.0, tp.border), egui::StrokeKind::Inside);
    let sb_w = (rect.width() * 0.22).clamp(14.0, 20.0);
    let sb = egui::Rect::from_min_size(rect.min, Vec2::new(sb_w, rect.height()));
    p.rect_filled(
        sb,
        CornerRadius { nw: radius.nw, sw: radius.sw, ne: 0, se: 0 },
        tp.sidebar,
    );
    for i in 0..4 {
        let c = egui::pos2(sb.center().x, sb.top() + 9.0 + i as f32 * 8.0);
        p.circle_filled(c, if i == 0 { 2.4 } else { 1.8 }, if i == 0 { tp.accent } else { tp.border_strong });
    }
    let pad = 5.0;
    let gap = 4.0;
    let x0 = sb.right() + pad;
    let card_w = ((rect.right() - pad - x0 - gap) / 2.0).max(10.0);
    let card_h = (rect.height() - pad * 2.0).max(16.0);
    for i in 0..2 {
        let cr = egui::Rect::from_min_size(
            egui::pos2(x0 + i as f32 * (card_w + gap), rect.top() + pad),
            Vec2::new(card_w, card_h),
        );
        p.rect_filled(cr, CornerRadius::same(4), tp.panel);
        p.rect_stroke(cr, CornerRadius::same(4), Stroke::new(1.0, tp.border), egui::StrokeKind::Inside);
        let inner_w = (card_w - 8.0).max(4.0);
        let bar = egui::Rect::from_min_size(cr.min + Vec2::new(4.0, 6.0), Vec2::new((inner_w * 0.55).max(3.0), 2.5));
        p.rect_filled(bar, CornerRadius::same(1), tp.accent);
        let bar2 = egui::Rect::from_min_size(cr.min + Vec2::new(4.0, 12.0), Vec2::new((inner_w * 0.85).max(4.0), 2.0));
        p.rect_filled(bar2, CornerRadius::same(1), tp.border_strong);
    }
}

fn theme_card(
    ui: &mut egui::Ui,
    pal: &Palette,
    w: f32,
    h: f32,
    title: &str,
    sub: &str,
    preview: Option<&Palette>,
    selected: bool,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), egui::Sense::click());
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

    let preview_h = if h <= 126.0 { 52.0 } else { 58.0 };
    let prev = egui::Rect::from_min_size(
        rect.min + Vec2::new(8.0, 8.0),
        Vec2::new((w - 16.0).max(40.0), preview_h),
    );
    match preview {
        Some(tp) => draw_mini_window(p, prev, CornerRadius::same(6), tp),
        None => {
            let lp = crate::theme::light();
            let dp = crate::theme::dark();
            let half = prev.width() / 2.0;
            let left = egui::Rect::from_min_size(prev.min, Vec2::new(half, prev.height()));
            let right = egui::Rect::from_min_size(prev.min + Vec2::new(half, 0.0), Vec2::new(half, prev.height()));
            p.rect_filled(left, CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 }, lp.bg);
            p.rect_filled(right, CornerRadius { nw: 0, sw: 0, ne: 6, se: 6 }, dp.bg);
            p.line_segment(
                [
                    egui::pos2(prev.center().x, prev.top() + 2.0),
                    egui::pos2(prev.center().x, prev.bottom() - 2.0),
                ],
                Stroke::new(1.0, pal.border_strong),
            );
            p.circle_filled(egui::pos2(prev.left() + 12.0, prev.center().y), 6.0, lp.accent);
            p.circle_filled(egui::pos2(prev.right() - 12.0, prev.center().y), 6.0, dp.accent);
            p.rect_stroke(
                prev,
                CornerRadius::same(6),
                Stroke::new(1.0, pal.border),
                egui::StrokeKind::Inside,
            );
        }
    }
    p.text(
        egui::pos2(rect.left() + 9.0, prev.bottom() + 6.0),
        egui::Align2::LEFT_TOP,
        title,
        egui::FontId::new(12.0, FontFamily::Proportional),
        if selected { pal.text } else { pal.text2 },
    );
    // 副标题：按卡片宽度折成两行，避免窄屏溢出
    let sub_font = egui::FontId::new(9.0, FontFamily::Proportional);
    let avail = (w - 16.0).max(40.0);
    let galley = ui.fonts(|f| {
        f.layout(
            sub.to_string(),
            sub_font,
            pal.muted,
            avail,
        )
    });
    p.galley(
        egui::pos2(rect.left() + 8.0, prev.bottom() + 22.0),
        galley,
        pal.muted,
    );
    if selected {
        let c = egui::pos2(rect.right() - 15.0, rect.top() + 16.0);
        p.circle_filled(c, 8.0, pal.accent);
        p.text(
            c,
            egui::Align2::CENTER_CENTER,
            "✓",
            egui::FontId::new(10.0, FontFamily::Proportional),
            pal.accent_text,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}