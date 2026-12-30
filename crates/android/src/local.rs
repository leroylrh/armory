//! Android「本机软件」独立页签：读取 PackageManager 已安装应用，支持打开 / 应用信息 / 系统卸载 /
//! 主页 ↗ / GitHub ↗ / 编辑链接，并按平台命名空间参与同步。

use armory_core::android_apps::{self, AndroidApp, AndroidAppsFile};
use eframe::egui::{self, Align, CornerRadius, Layout, Margin, RichText, Stroke, Vec2};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::ui::{
    compact_btn, fmt_local_time, letter_chip, pill, sidebar_item, sidebar_section, small_btn,
    small_btn_w, BODY, BORDER, CARD, MUTED, OK, OK_BG, SIDEBAR, TEXT, TRACK,
};

/// 本机软件列表行固定高度（左图标 + 中文字列 + 右操作按钮）；列表按此高度虚拟滚动，只渲染可见的几行
const LOCAL_CARD_H: f32 = 84.0;
const LOCAL_CARD_GAP: f32 = 8.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum LocalTab {
    All,
    Installed,
    Missing,
}

pub struct LocalUi {
    file: AndroidAppsFile,
    query: String,
    tab: LocalTab,
    /// 分类筛选：None = 全部；Some(false) = 用户应用；Some(true) = 系统应用
    cat: Option<bool>,
    scanned: bool,
    scanned_at: String,
    notice: String,
    notice_at: f64,
    editing: Option<(String, String)>,
    edit_home: String,
    edit_gh: String,
    uninstall: Option<(String, String)>,
    /// 「更多」底部操作面板当前对应的应用包名
    more_pkg: Option<String>,
    /// 应用图标纹理缓存（按包名，懒加载；None 表示该应用无图标，回退首字）
    icons: HashMap<String, Option<egui::TextureHandle>>,
    /// 主页 / GitHub 自动发现后台通道与进度
    discover_rx: Option<Receiver<crate::linkdiscover::Msg>>,
    /// 已安装应用后台扫描通道：避免在 UI 线程同步走 PackageManager 造成切页卡死
    scan_rx: Option<Receiver<Result<Vec<android_apps::DiscoveredApp>, String>>>,
    /// 扫描过程中收到的「强制重试自动发现」标记
    pending_force_discovery: bool,
    discover_total: usize,
    discover_done: usize,
    discover_found: usize,
    discover_note: String,
    /// 上次自动发现因网络 / 限流失败的时间：一段时间内回到前台不反复重试，手动重新扫描可立即重试
    discover_fail_at: Option<Instant>,
}

impl LocalUi {
    pub fn new() -> Self {
        Self {
            file: android_apps::load(),
            query: String::new(),
            tab: LocalTab::All,
            cat: None,
            scanned: false,
            scanned_at: String::new(),
            notice: String::new(),
            notice_at: 0.0,
            editing: None,
            edit_home: String::new(),
            edit_gh: String::new(),
            uninstall: None,
            more_pkg: None,
            icons: HashMap::new(),
            discover_rx: None,
            scan_rx: None,
            pending_force_discovery: false,
            discover_total: 0,
            discover_done: 0,
            discover_found: 0,
            discover_note: String::new(),
            discover_fail_at: None,
        }
    }

    /// 懒加载应用图标纹理：首次可见时通过 PackageManager 读取真实图标，失败时缓存 None 回退首字
    fn icon_texture(&mut self, ctx: &egui::Context, pkg: &str) -> Option<egui::TextureHandle> {
        if let Some(v) = self.icons.get(pkg) {
            return v.clone();
        }
        const ICON_PX: i32 = 128;
        let tex = crate::app_icon_rgba(pkg, ICON_PX).and_then(|bytes| {
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [ICON_PX as usize, ICON_PX as usize],
                &bytes,
            );
            Some(ctx.load_texture(
                format!("local_icon_{}", pkg),
                img,
                egui::TextureOptions::LINEAR,
            ))
        });
        self.icons.insert(pkg.to_string(), tex.clone());
        tex
    }

    fn now_secs() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    fn toast(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        self.notice = msg.into();
        self.notice_at = ctx.input(|i| i.time);
    }

    pub fn refresh(&mut self, ctx: &egui::Context) {
        self.refresh_ex(ctx, false);
    }

    fn refresh_ex(&mut self, ctx: &egui::Context, force_discovery: bool) {
        if force_discovery {
            self.pending_force_discovery = true;
        }
        if self.scan_rx.is_some() {
            ctx.request_repaint();
            return;
        }
        let (tx, rx) = channel();
        self.scan_rx = Some(rx);
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let res = crate::list_installed_apps();
            let _ = tx.send(res);
            repaint.request_repaint();
        });
        ctx.request_repaint_after(Duration::from_millis(120));
    }

    /// 每帧轮询后台扫描与链接自动发现结果（切到其它页签期间也持续接收）
    pub fn poll(&mut self, ctx: &egui::Context) {
        self.poll_scan(ctx);
        self.poll_discovery(ctx);
    }

    fn poll_scan(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.scan_rx.as_ref() else { return };
        match rx.try_recv() {
            Ok(res) => {
                self.scan_rx = None;
                self.apply_scan(ctx, res);
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(150));
            }
            Err(TryRecvError::Disconnected) => {
                self.scan_rx = None;
                self.pending_force_discovery = false;
                self.toast(ctx, "读取已安装应用失败：扫描线程已退出");
            }
        }
    }

    fn apply_scan(
        &mut self,
        ctx: &egui::Context,
        res: Result<Vec<android_apps::DiscoveredApp>, String>,
    ) {
        match res {
            Ok(list) => {
                let merged = android_apps::merge_scan(&list, self.file.clone());
                android_apps::save(&merged);
                self.file = merged;
                self.scanned = true;
                self.scanned_at = fmt_local_time(Self::now_secs());
                if self.notice.starts_with("读取已安装应用失败") {
                    self.notice.clear();
                }
                let force_discovery = std::mem::take(&mut self.pending_force_discovery);
                if force_discovery {
                    self.discover_fail_at = None;
                    self.discover_note.clear();
                }
                self.maybe_start_discovery(ctx, force_discovery);
            }
            Err(e) => {
                self.pending_force_discovery = false;
                self.toast(ctx, e);
            }
        }
    }

    /// 设置页「立即重新扫描」/ 本机软件页「重新扫描」：同时重试未完成的链接自动发现
    pub fn rescan(&mut self, ctx: &egui::Context) {
        self.refresh_ex(ctx, true);
    }

    /// 为尚未检查的非系统应用启动后台链接自动发现（已有链接的条目直接标记检查完成）
    fn maybe_start_discovery(&mut self, ctx: &egui::Context, force: bool) {
        self.poll_discovery(ctx);
        if self.discover_rx.is_some() {
            return;
        }
        if !force {
            if let Some(t) = self.discover_fail_at {
                if t.elapsed() < Duration::from_secs(300) {
                    return;
                }
            }
        }
        let mut complete = Vec::new();
        let mut tasks = Vec::new();
        for e in &self.file.entries {
            if !e.installed || e.system || e.manual_links || e.auto_checked {
                continue;
            }
            if android_apps::has_real_homepage(e) && !e.github.trim().is_empty() {
                complete.push(e.package.clone());
            } else {
                tasks.push(crate::linkdiscover::Task {
                    package: e.package.clone(),
                    name: e.name.clone(),
                });
            }
        }
        if !complete.is_empty() {
            let mut f = android_apps::load();
            let mut dirty = false;
            for e in f.entries.iter_mut() {
                if complete.contains(&e.package) && !e.auto_checked {
                    e.auto_checked = true;
                    dirty = true;
                }
            }
            if dirty {
                android_apps::save(&f);
                self.file = android_apps::load();
            }
        }
        if tasks.is_empty() {
            return;
        }
        let (tx, rx) = channel();
        self.discover_rx = Some(rx);
        self.discover_total = tasks.len();
        self.discover_done = 0;
        self.discover_found = 0;
        self.discover_note.clear();
        let token = crate::settings::active().github_token.trim().to_string();
        let repaint = ctx.clone();
        std::thread::spawn(move || crate::linkdiscover::run(tasks, token, tx, repaint));
        ctx.request_repaint();
    }

    /// 处理后台自动发现线程发回的结果（结果写回磁盘后刷新内存列表）
    fn poll_discovery(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.discover_rx.take() else { return };
        let mut file_changed = false;
        let mut disconnected = false;
        loop {
            match rx.try_recv() {
                Ok(crate::linkdiscover::Msg::Item { package, guess, checked }) => {
                    self.discover_done += 1;
                    let found = !guess.is_empty();
                    let mut f = android_apps::load();
                    if let Some(e) = f.entries.iter_mut().find(|e| e.package == package) {
                        if android_apps::apply_auto_result(e, &guess, checked) {
                            android_apps::save(&f);
                            file_changed = true;
                            if found {
                                self.discover_found += 1;
                            }
                        }
                    }
                }
                Ok(crate::linkdiscover::Msg::Failed(reason)) => {
                    self.discover_fail_at = Some(Instant::now());
                    self.toast(ctx, reason);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if file_changed {
            self.file = android_apps::load();
        }
        if disconnected {
            if self.discover_found > 0 {
                self.discover_note = format!("已为 {} 个应用自动发现链接", self.discover_found);
            }
        } else {
            self.discover_rx = Some(rx);
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    /// 系统返回：先关闭本机软件页的弹窗（更多操作 / 卸载确认 / 编辑链接）
    pub fn go_back(&mut self) -> bool {
        if self.more_pkg.is_some() {
            self.more_pkg = None;
            return true;
        }
        if self.uninstall.is_some() {
            self.uninstall = None;
            return true;
        }
        if self.editing.is_some() {
            self.editing = None;
            self.edit_home.clear();
            self.edit_gh.clear();
            return true;
        }
        false
    }

    /// 从其它应用 / 系统页面返回前台：后台重新扫描，先显示缓存不阻塞
    pub fn on_resume(&mut self, ctx: &egui::Context) {
        if self.scan_rx.is_none() {
            self.refresh(ctx);
        }
    }

    fn counts(&self) -> (usize, usize, usize) {
        let total = self.file.entries.len();
        let installed = self.file.entries.iter().filter(|e| e.installed).count();
        let missing = total.saturating_sub(installed);
        (total, installed, missing)
    }

    fn open_homepage(&mut self, ctx: &egui::Context, e: &AndroidApp) {
        let url = e.homepage.trim();
        // 自动填充的 Play 商店占位地址不算真实主页，不打开也不展示入口
        if url.is_empty() || url == android_apps::default_homepage(&e.package, e.system) {
            self.toast(ctx, "该应用暂无主页链接");
            return;
        }
        if let Err(err) = crate::open_url(url) {
            self.toast(ctx, err);
        }
    }

    fn open_github(&mut self, ctx: &egui::Context, e: &AndroidApp) {
        let url = e.github.trim();
        if url.is_empty() {
            self.toast(ctx, "未找到该应用的 GitHub 仓库");
            return;
        }
        if let Err(err) = crate::open_url(url) {
            self.toast(ctx, err);
        }
    }

    fn edit_modal(&mut self, ctx: &egui::Context, width: f32) {
        let Some((pkg, name)) = self.editing.clone() else { return };
        let icon_tex = self.icon_texture(ctx, &pkg);
        let mut save = false;
        let mut cancel = false;
        let backdrop = crate::ui::modal_backdrop(ctx, "local_edit_backdrop", false);
        let frame = egui::Frame::new()
            .fill(CARD())
            .stroke(Stroke::new(1.0_f32, BORDER()))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(14));
        egui::Area::new(egui::Id::new("local_edit_modal"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                ui.set_width((width.min(430.0) - 28.0).max(180.0));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    app_icon(ui, icon_tex.as_ref(), &name, 32.0);
                    ui.add(
                        egui::Label::new(RichText::new(name.as_str()).size(15.5).strong().color(TEXT())).truncate(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if small_btn(ui, "×", 2) {
                            cancel = true;
                        }
                    });
                });
                ui.add_space(3.0);
                ui.add(egui::Label::new(RichText::new(pkg.as_str()).size(10.5).color(MUTED())).truncate());
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(TRACK())
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("主页").size(11.5).color(BODY()));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.edit_home)
                                .hint_text(RichText::new("https://…（留空使用应用商店页面）").size(12.0).color(MUTED()))
                                .desired_width(f32::INFINITY),
                        );
                        ui.add_space(2.0);
                        ui.label(RichText::new("GitHub").size(11.5).color(BODY()));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.edit_gh)
                                .hint_text(RichText::new("https://github.com/owner/repo").size(12.0).color(MUTED()))
                                .desired_width(f32::INFINITY),
                        );
                    });
                ui.add_space(8.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if small_btn(ui, "保存", 1) {
                        save = true;
                    }
                    if small_btn(ui, "取消", 2) {
                        cancel = true;
                    }
                });
                });
            });
        if cancel || backdrop {
            self.editing = None;
        }
        if save {
            android_apps::set_links(&pkg, &self.edit_home, &self.edit_gh);
            self.file = android_apps::load();
            self.editing = None;
            self.toast(ctx, "已保存链接");
        }
    }

    fn uninstall_modal(&mut self, ctx: &egui::Context, width: f32) {
        let Some((pkg, name)) = self.uninstall.clone() else { return };
        let mut confirm = false;
        let mut cancel = false;
        let backdrop = crate::ui::modal_backdrop(ctx, "local_uninstall_backdrop", false);
        let frame = egui::Frame::new()
            .fill(CARD())
            .stroke(Stroke::new(1.0_f32, BORDER()))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(16));
        egui::Area::new(egui::Id::new("local_uninstall_modal"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                ui.set_width((width.min(430.0) - 32.0).max(180.0));
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("确定卸载「{}」吗？", name)).size(15.0).strong().color(TEXT()),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("将打开系统卸载确认窗口，由系统完成卸载。")
                            .size(12.0)
                            .color(MUTED()),
                    )
                    .wrap(),
                );
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if small_btn(ui, "卸载", 0) {
                        confirm = true;
                    }
                    if small_btn(ui, "取消", 2) {
                        cancel = true;
                    }
                });
                });
            });
        if cancel || backdrop {
            self.uninstall = None;
        }
        if confirm {
            self.uninstall = None;
            match crate::uninstall_app(&pkg) {
                Ok(()) => self.toast(ctx, "已打开系统卸载确认窗口"),
                Err(e) => self.toast(ctx, e),
            }
        }
    }

    pub fn page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.poll(ctx);
        if !self.scanned && self.scan_rx.is_none() {
            self.refresh(ctx);
        }
        let width = ui.available_width();
        // 宽屏（横屏 / 平板）：与 Windows 桌面端一致，左侧为概览/分类侧栏，右侧为标题搜索与多列卡片
        if width >= 720.0 {
            let side_h = ui.available_height();
            let side_w = 176.0;
            let main_w = (width - side_w - 12.0).max(240.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(side_w, side_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(side_w);
                        self.sidebar(ui, side_h);
                    },
                );
                ui.allocate_ui_with_layout(
                    Vec2::new(main_w, side_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(main_w);
                        ui.set_min_height(side_h);
                        self.page_main(ui, ctx, false);
                    },
                );
            });
        } else {
            self.page_main(ui, ctx, true);
        }
        self.more_modal(ctx, width);
        self.edit_modal(ctx, width);
        self.uninstall_modal(ctx, width);
    }

    fn more_modal(&mut self, ctx: &egui::Context, width: f32) {
        let Some(pkg) = self.more_pkg.clone() else { return };
        let Some(app) = self.file.entries.iter().find(|e| e.package == pkg).cloned() else {
            self.more_pkg = None;
            return;
        };
        let icon_tex = self.icon_texture(ctx, &pkg);
        let home = app.homepage.trim();
        let has_home = !home.is_empty()
            && home != android_apps::default_homepage(&app.package, app.system);
        let has_gh = !app.github.trim().is_empty();
        let mut close = false;
        let mut do_open = false;
        let mut do_info = false;
        let mut do_home = false;
        let mut do_gh = false;
        let mut do_edit = false;
        let mut do_copy = false;
        let mut do_uninstall = false;
        let backdrop = crate::ui::modal_backdrop(ctx, "local_more_backdrop", false);
        let frame = egui::Frame::new()
            .fill(CARD())
            .stroke(Stroke::new(1.0_f32, BORDER()))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(14));
        egui::Area::new(egui::Id::new("local_more_modal"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.set_width((width.min(430.0) - 30.0).max(180.0));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        app_icon(ui, icon_tex.as_ref(), &app.name, 32.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.add(
                                egui::Label::new(
                                    RichText::new(app.name.as_str()).size(15.5).strong().color(TEXT()),
                                )
                                .truncate(),
                            );
                            ui.add(
                                egui::Label::new(RichText::new(pkg.as_str()).size(10.5).color(MUTED()))
                                    .truncate(),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if small_btn(ui, "×", 2) {
                                close = true;
                            }
                        });
                    });
                    ui.add_space(10.0);
                    let btn_w = ui.available_width();
                    if app.installed {
                        if small_btn_w(ui, "打开应用", 0, btn_w) {
                            do_open = true;
                            close = true;
                        }
                        ui.add_space(6.0);
                        if small_btn_w(ui, "应用信息", 0, btn_w) {
                            do_info = true;
                            close = true;
                        }
                        ui.add_space(6.0);
                    }
                    if has_home {
                        if small_btn_w(ui, "打开主页 ↗", 0, btn_w) {
                            do_home = true;
                            close = true;
                        }
                        ui.add_space(6.0);
                    }
                    if has_gh {
                        if small_btn_w(ui, "打开 GitHub 仓库 ↗", 0, btn_w) {
                            do_gh = true;
                            close = true;
                        }
                        ui.add_space(6.0);
                    }
                    if small_btn_w(ui, "编辑主页 / GitHub 链接", 0, btn_w) {
                        do_edit = true;
                        close = true;
                    }
                    ui.add_space(6.0);
                    if small_btn_w(ui, "复制包名", 0, btn_w) {
                        do_copy = true;
                        close = true;
                    }
                    if app.installed && !app.system {
                        ui.add_space(6.0);
                        if small_btn_w(ui, "系统卸载", 0, btn_w) {
                            do_uninstall = true;
                            close = true;
                        }
                    }
                    ui.add_space(8.0);
                    if small_btn_w(ui, "取消", 2, btn_w) {
                        close = true;
                    }
                });
            });
        if backdrop {
            close = true;
        }
        if do_open {
            self.more_pkg = None;
            if let Err(err) = crate::open_app(&pkg) {
                self.toast(ctx, err);
            }
        } else if do_info {
            self.more_pkg = None;
            if let Err(err) = crate::open_app_info(&pkg) {
                self.toast(ctx, err);
            }
        } else if do_home {
            self.more_pkg = None;
            self.open_homepage(ctx, &app);
        } else if do_gh {
            self.more_pkg = None;
            self.open_github(ctx, &app);
        } else if do_edit {
            self.more_pkg = None;
            self.edit_home = if app.homepage == android_apps::default_homepage(&app.package, app.system) {
                String::new()
            } else {
                app.homepage.clone()
            };
            self.edit_gh = app.github.clone();
            self.editing = Some((app.package.clone(), app.name.clone()));
        } else if do_copy {
            self.more_pkg = None;
            let _ = crate::copy_text(&app.package);
            self.toast(ctx, format!("已复制 {}", app.package));
        } else if do_uninstall {
            self.more_pkg = None;
            self.uninstall = Some((app.package.clone(), app.name.clone()));
        } else if close {
            self.more_pkg = None;
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, side_h: f32) {
        let (total, installed, missing) = self.counts();
        let user_n = self.file.entries.iter().filter(|e| !e.system).count();
        let sys_n = self.file.entries.iter().filter(|e| e.system).count();
        egui::Frame::new()
            .fill(SIDEBAR())
            .stroke(Stroke::new(1.0_f32, BORDER()))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical()
                    .id_salt("local_sidebar_scroll")
                    .auto_shrink([false, false])
                    .max_height((side_h - 22.0).max(80.0))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        sidebar_section(ui, "概览");
                        if sidebar_item(ui, &format!("全部 {}", total), self.tab == LocalTab::All && self.cat.is_none()) {
                            self.tab = LocalTab::All;
                            self.cat = None;
                        }
                        if sidebar_item(ui, &format!("已安装 {}", installed), self.tab == LocalTab::Installed && self.cat.is_none()) {
                            self.tab = LocalTab::Installed;
                            self.cat = None;
                        }
                        if sidebar_item(ui, &format!("待安装(可选) {}", missing), self.tab == LocalTab::Missing && self.cat.is_none()) {
                            self.tab = LocalTab::Missing;
                            self.cat = None;
                        }
                        ui.add_space(6.0);
                        sidebar_section(ui, "分类");
                        if sidebar_item(ui, &format!("用户应用 {}", user_n), self.tab == LocalTab::All && self.cat == Some(false)) {
                            self.tab = LocalTab::All;
                            self.cat = Some(false);
                        }
                        if sidebar_item(ui, &format!("系统应用 {}", sys_n), self.tab == LocalTab::All && self.cat == Some(true)) {
                            self.tab = LocalTab::All;
                            self.cat = Some(true);
                        }
                        ui.add_space(8.0);
                    });
            });
    }

    fn page_main(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, show_filters: bool) {
        let (total, installed, missing) = self.counts();
        // 页头：大标题 + 统计副标题，右侧轻量「重新扫描」
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if small_btn(ui, "重新扫描", 2) {
                    self.rescan(ctx);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let avail = ui.available_width();
                        ui.set_max_width(avail);
                        ui.label(RichText::new("本机软件").size(24.0).strong().color(TEXT()));
                        let sub = if self.scanned_at.is_empty() {
                            format!("{} 个应用 · 已安装 {}", total, installed)
                        } else {
                            format!("{} 个应用 · 已安装 {} · {} 扫描", total, installed, self.scanned_at)
                        };
                        let sub = if self.scan_rx.is_some() {
                            format!("{} · 扫描中…", sub)
                        } else {
                            sub
                        };
                        ui.add(
                            egui::Label::new(RichText::new(sub).size(11.5).color(MUTED())).truncate(),
                        );
                    });
                });
            });
        });
        if self.discover_rx.is_some() {
            ui.label(
                RichText::new(format!(
                    "正在自动发现主页 / GitHub · {}/{}",
                    self.discover_done.min(self.discover_total),
                    self.discover_total
                ))
                .size(10.5)
                .color(MUTED()),
            );
        } else if !self.discover_note.is_empty() {
            ui.label(RichText::new(self.discover_note.as_str()).size(10.5).color(MUTED()));
        }

        ui.add_space(10.0);
        // 搜索：胶囊输入框（浅底无边框）
        egui::Frame::new()
            .fill(TRACK())
            .corner_radius(CornerRadius::same(20))
            .inner_margin(Margin::symmetric(16, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .frame(false)
                        .hint_text(RichText::new("搜索应用名称或包名").size(12.5).color(MUTED()))
                        .desired_width(f32::INFINITY),
                );
            });

        // 单行横向胶囊筛选（状态 + 来源合并为一条筛选栏；宽屏筛选在左侧栏）
        if show_filters {
            let user_n = self.file.entries.iter().filter(|e| !e.system).count();
            let sys_n = self.file.entries.iter().filter(|e| e.system).count();
            let items: Vec<(String, bool)> = vec![
                (
                    format!("全部 {total}"),
                    self.tab == LocalTab::All && self.cat.is_none(),
                ),
                (
                    format!("已安装 {installed}"),
                    self.tab == LocalTab::Installed && self.cat.is_none(),
                ),
                (format!("待安装 {missing}"), self.tab == LocalTab::Missing),
                (
                    format!("用户应用 {user_n}"),
                    self.tab == LocalTab::All && self.cat == Some(false),
                ),
                (
                    format!("系统应用 {sys_n}"),
                    self.tab == LocalTab::All && self.cat == Some(true),
                ),
            ];
            ui.add_space(8.0);
            if let Some(i) = crate::ui::chip_pill_scroll(ui, "local_filter_rail", &items) {
                match i {
                    0 => {
                        self.tab = LocalTab::All;
                        self.cat = None;
                    }
                    1 => {
                        self.tab = LocalTab::Installed;
                        self.cat = None;
                    }
                    2 => {
                        self.tab = LocalTab::Missing;
                        self.cat = None;
                    }
                    3 => {
                        self.tab = LocalTab::All;
                        self.cat = Some(false);
                    }
                    _ => {
                        self.tab = LocalTab::All;
                        self.cat = Some(true);
                    }
                }
            }
        }

        // 提示条
        if !self.notice.is_empty() {
            let now = ctx.input(|i| i.time);
            if now - self.notice_at > 4.0 {
                self.notice.clear();
            } else {
                egui::Frame::new()
                    .fill(OK_BG())
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(RichText::new(self.notice.as_str()).size(12.0).color(OK())).wrap(),
                        );
                    });
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
        }

        // 列表
        let q = self.query.trim().to_lowercase();
        let mut list: Vec<AndroidApp> = self
            .file
            .entries
            .iter()
            .filter(|e| match self.tab {
                LocalTab::All => true,
                LocalTab::Installed => e.installed,
                LocalTab::Missing => !e.installed,
            })
            .filter(|e| match self.cat {
                Some(sys) if self.tab == LocalTab::All => e.system == sys,
                _ => true,
            })
            .filter(|e| {
                q.is_empty()
                    || e.name.to_lowercase().contains(&q)
                    || e.package.to_lowercase().contains(&q)
            })
            .cloned()
            .collect();
        list.sort_by(|a, b| {
            b.installed
                .cmp(&a.installed)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        ui.add_space(8.0);
        if list.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                if self.scan_rx.is_some() {
                    ui.label(RichText::new("正在扫描已安装应用…").size(16.0).strong().color(BODY()));
                    ui.label(RichText::new("首次扫描完成后会显示本机应用列表").size(12.5).color(MUTED()));
                } else {
                    ui.label(RichText::new("没有符合条件的软件").size(16.0).strong().color(BODY()));
                    ui.label(RichText::new("换个分类或清空搜索词试试").size(12.5).color(MUTED()));
                }
            });
        } else {
            // 虚拟滚动：只布局/绘制视口内的卡片；宽屏显示多列卡片网格，接近桌面端多列排布
            let avail = ui.available_width();
            let cols: usize = if avail >= 1020.0 { 3 } else if avail >= 620.0 { 2 } else { 1 };
            let col_gap = LOCAL_CARD_GAP;
            let col_w = ((avail - col_gap * (cols as f32 - 1.0)) / cols as f32).floor().max(120.0);
            let row_h = LOCAL_CARD_H + LOCAL_CARD_GAP;
            let rows = (list.len() + cols - 1) / cols;
            let old_item_spacing = ui.spacing().item_spacing;
            ui.spacing_mut().item_spacing.y = LOCAL_CARD_GAP;
            crate::ui::take_fling_delta(ui);
            egui::ScrollArea::vertical()
                .id_salt("local_apps_scroll")
                .auto_shrink([false, false])
                .show_rows(ui, row_h, rows, |ui, range| {
                    for row in range {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = col_gap;
                            for c in 0..cols {
                                let idx = row * cols + c;
                                if idx >= list.len() {
                                    break;
                                }
                                let e = &list[idx];
                                ui.allocate_ui_with_layout(
                                    Vec2::new(col_w, LOCAL_CARD_H),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_width(col_w);
                                        self.card_ui(ui, ctx, e);
                                    },
                                );
                            }
                        });
                    }
                });
            ui.spacing_mut().item_spacing = old_item_spacing;
        }
    }

    fn card_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, e: &AndroidApp) {
        let pkg = e.package.clone();
        let name = e.name.clone();
        let icon_tex = self.icon_texture(ctx, &e.package);
        let mut act: Option<&'static str> = None;
        card_fixed(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                app_icon(ui, icon_tex.as_ref(), &e.name, 44.0);
                let btn_gap = 6.0;
                let btn_w = 60.0_f32;
                let more_w = 52.0_f32;
                let col_w =
                    (ui.available_width() - btn_w - more_w - btn_gap * 2.0 - 2.0).max(80.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(col_w, 64.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(col_w);
                        ui.spacing_mut().item_spacing.y = 3.0;
                        // 名称 + 安装状态
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if e.installed {
                                    pill(ui, "已安装", OK_BG(), OK());
                                } else {
                                    pill(ui, "未安装", TRACK(), MUTED());
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&e.name).size(15.5).strong().color(TEXT()),
                                        )
                                        .truncate(),
                                    );
                                });
                            });
                        });
                        // 来源 · 版本
                        let kind = if e.system { "系统应用" } else { "用户应用" };
                        let meta = if e.installed {
                            let v = if e.version.trim().is_empty() { "—" } else { e.version.trim() };
                            format!("{} · v{}", kind, v)
                        } else {
                            format!("{} · 未安装", kind)
                        };
                        ui.add(egui::Label::new(RichText::new(meta).size(11.0).color(MUTED())).truncate());
                        // 包名：单行省略，点击复制完整包名
                        let pkg_resp = ui.add(
                            egui::Label::new(RichText::new(e.package.as_str()).size(10.5).color(MUTED()))
                                .truncate()
                                .sense(egui::Sense::click()),
                        );
                        if pkg_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            act = Some("copy");
                        }
                    },
                );
                if e.installed {
                    if compact_btn(ui, "打开", 0, btn_w, 4.0) {
                        act = Some("打开");
                    }
                } else if compact_btn(ui, "编辑", 0, btn_w, 4.0) {
                    act = Some("编辑");
                }
                if compact_btn(ui, "更多", 0, more_w, 4.0) {
                    act = Some("更多");
                }
            });
        });
        match act {
            Some("打开") => {
                if let Err(err) = crate::open_app(&pkg) {
                    self.toast(ctx, err);
                }
            }
            Some("应用信息") => {
                if let Err(err) = crate::open_app_info(&pkg) {
                    self.toast(ctx, err);
                }
            }
            Some("卸载") => {
                self.uninstall = Some((pkg, name));
            }
            Some("更多") => {
                self.more_pkg = Some(pkg.clone());
            }
            Some("主页 ↗") => self.open_homepage(ctx, e),
            Some("GitHub ↗") => self.open_github(ctx, e),
            Some("编辑") => {
                self.edit_home = if e.homepage == android_apps::default_homepage(&e.package, e.system) {
                    String::new()
                } else {
                    e.homepage.clone()
                };
                self.edit_gh = e.github.clone();
                self.editing = Some((pkg, name));
            }
            Some("copy") => self.toast(ctx, format!("已复制 {}", e.package)),
            _ => {}
        }
    }
}

/// 分段选择条：整条圆角轨道 + 等宽分段，选中项黑底白字（深色主题自动反转）
pub(crate) fn segmented_row(
    ui: &mut egui::Ui,
    id: &str,
    labels: &[String],
    selected: &[bool],
    height: f32,
) -> Option<usize> {
    if labels.is_empty() {
        return None;
    }
    let n = labels.len();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), egui::Sense::hover());
    let p = ui.painter();
    let outer_r = CornerRadius::same((height / 2.0).round() as u8);
    p.rect_filled(rect, outer_r, TRACK());
    p.rect_stroke(
        rect,
        outer_r,
        Stroke::new(1.0_f32, BORDER()),
        egui::StrokeKind::Inside,
    );
    let pad = 3.0;
    let gap = 2.0;
    let seg_w = ((rect.width() - pad * 2.0 - gap * (n as f32 - 1.0)) / n as f32).max(20.0);
    let seg_h = (height - pad * 2.0).max(16.0);
    let seg_r = CornerRadius::same(((seg_h / 2.0).round() as u8).max(6));
    let mut clicked = None;
    for i in 0..n {
        let x = rect.left() + pad + i as f32 * (seg_w + gap);
        let r = egui::Rect::from_min_size(egui::pos2(x, rect.top() + pad), Vec2::new(seg_w, seg_h));
        let resp = ui.interact(r, ui.make_persistent_id((id, i)), egui::Sense::click());
        let sel = selected.get(i).copied().unwrap_or(false);
        if sel {
            p.rect_filled(r, seg_r, crate::ui::ACCENT());
        } else if resp.hovered() {
            p.rect_filled(r, seg_r, CARD());
        }
        let fg = if sel { crate::ui::ACCENT_TEXT() } else { BODY() };
        let mut font_size = 12.0_f32;
        let mut tw = ui.fonts(|f| {
            f.layout_no_wrap(labels[i].clone(), egui::FontId::proportional(font_size), fg)
                .size()
                .x
        });
        let max_tw = (seg_w - 10.0).max(16.0);
        if tw > max_tw && tw > 0.0 {
            font_size = (font_size * max_tw / tw).max(9.0);
            tw = ui.fonts(|f| {
                f.layout_no_wrap(labels[i].clone(), egui::FontId::proportional(font_size), fg)
                    .size()
                    .x
            });
        }
        let _ = tw;
        p.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            labels[i].as_str(),
            egui::FontId::proportional(font_size),
            fg,
        );
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

/// 应用图标：有真实图标时绘制圆角裁切后的纹理，否则回退首字色块
fn app_icon(ui: &mut egui::Ui, tex: Option<&egui::TextureHandle>, name: &str, size: f32) {
    if let Some(tex) = tex {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
        ui.painter().image(
            tex.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    } else {
        letter_chip(ui, name, size);
    }
}

/// 固定高度卡片：供虚拟滚动使用（内部内容不超高、所有卡片高度一致）
fn card_fixed(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let frame = egui::Frame::new()
        .fill(CARD())
        .stroke(Stroke::new(1.0_f32, BORDER()))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(10));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(LOCAL_CARD_H - 20.0);
        add(ui);
    });
}

/// 包名条：单行左对齐 + 超宽省略号 + 右侧「复制」提示，点击复制完整包名
fn package_chip(ui: &mut egui::Ui, pkg: &str) -> bool {
    let w = ui.available_width().max(80.0);
    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::new(w, 24.0), egui::Sense::click());
    let bg = if resp.hovered() { crate::theme::CARD() } else { TRACK() };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(6), bg);
    p.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0_f32, BORDER()),
        egui::StrokeKind::Inside,
    );
    let font = egui::FontId::proportional(11.0);
    let hint_w = 26.0;
    let max_w = (rect.width() - 18.0 - hint_w).max(20.0);
    let fitted = fit_single_line(ui, pkg, &font, max_w);
    p.text(
        egui::pos2(rect.left() + 9.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        fitted,
        font,
        BODY(),
    );
    p.text(
        egui::pos2(rect.right() - 8.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        "复制",
        egui::FontId::proportional(9.5),
        MUTED(),
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn fit_single_line(ui: &egui::Ui, text: &str, font: &egui::FontId, max_w: f32) -> String {
    let width = |s: &str| {
        ui.fonts(|f| f.layout_no_wrap(s.to_string(), font.clone(), BODY()).size().x)
    };
    if width(text) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let cand: String = chars[..mid].iter().collect::<String>() + "…";
        if width(&cand) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect();
    out.push('…');
    out
}
