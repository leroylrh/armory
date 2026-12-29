//! Android「本机软件」独立页签：读取 PackageManager 已安装应用，支持打开 / 应用信息 / 系统卸载 /
//! 主页 ↗ / GitHub ↗ / 编辑链接，并按平台命名空间参与同步。

use armory_core::android_apps::{self, AndroidApp, AndroidAppsFile};
use eframe::egui::{self, Align, CornerRadius, Layout, Margin, RichText, Stroke, Vec2};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::ui::{
    chip_scroll_row, compact_btn, fmt_local_time, letter_chip, pill, sidebar_item,
    sidebar_section, small_btn, BODY, BORDER, CARD, MUTED, OK, OK_BG, SIDEBAR, TEXT, TRACK,
};

/// 本机软件卡片固定高度（单行操作按钮）；列表按此高度虚拟滚动，只渲染可见的几张卡片
const LOCAL_CARD_H: f32 = 116.0;
const LOCAL_CARD_GAP: f32 = 6.0;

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
    /// 应用图标纹理缓存（按包名，懒加载；None 表示该应用无图标，回退首字）
    icons: HashMap<String, Option<egui::TextureHandle>>,
    /// 主页 / GitHub 自动发现后台通道与进度
    discover_rx: Option<Receiver<crate::linkdiscover::Msg>>,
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
            icons: HashMap::new(),
            discover_rx: None,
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
        match crate::list_installed_apps() {
            Ok(list) => {
                let merged = android_apps::merge_scan(&list, self.file.clone());
                android_apps::save(&merged);
                self.file = merged;
                self.scanned = true;
                self.scanned_at = fmt_local_time(Self::now_secs());
                if self.notice.starts_with("读取已安装应用失败") {
                    self.notice.clear();
                }
                if force_discovery {
                    self.discover_fail_at = None;
                    self.discover_note.clear();
                }
                self.maybe_start_discovery(ctx, force_discovery);
            }
            Err(e) => self.toast(ctx, e),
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

    /// 系统返回：先关闭本机软件页的弹窗（卸载确认 / 编辑链接）
    pub fn go_back(&mut self) -> bool {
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

    /// 从系统卸载 / 应用信息页面返回时重新扫描
    pub fn on_resume(&mut self, ctx: &egui::Context) {
        if self.scanned {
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
        self.poll_discovery(ctx);
        if !self.scanned {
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
        self.edit_modal(ctx, width);
        self.uninstall_modal(ctx, width);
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
        // 标题行
        ui.horizontal(|ui| {
            ui.label(RichText::new("本机软件").size(19.0).strong().color(TEXT()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if small_btn(ui, "重新扫描", 2) {
                    self.rescan(ctx);
                }
            });
        });
        let (total, installed, missing) = self.counts();
        let sub = if self.scanned_at.is_empty() {
            format!("共 {} 个应用 · 已安装 {}", total, installed)
        } else {
            format!("共 {} 个应用 · 已安装 {} · 扫描于 {}", total, installed, self.scanned_at)
        };
        ui.label(RichText::new(sub).size(11.5).color(MUTED()));
        if self.discover_rx.is_some() {
            ui.label(
                RichText::new(format!(
                    "正在自动发现主页 / GitHub（{}/{}）…",
                    self.discover_done.min(self.discover_total),
                    self.discover_total
                ))
                .size(11.0)
                .color(MUTED()),
            );
        } else if !self.discover_note.is_empty() {
            ui.label(RichText::new(self.discover_note.as_str()).size(11.0).color(MUTED()));
        }

        // 搜索框
        egui::Frame::new()
            .fill(CARD())
            .stroke(Stroke::new(1.0_f32, BORDER()))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .frame(false)
                        .hint_text(RichText::new("搜索软件 / 包名").size(12.5).color(MUTED()))
                        .desired_width(f32::INFINITY),
                );
            });

        // 筛选 chip（仅窄屏；宽屏筛选在左侧栏）
        if show_filters {
            ui.add_space(4.0);
            let user_n = self.file.entries.iter().filter(|e| !e.system).count();
            let sys_n = self.file.entries.iter().filter(|e| e.system).count();
            let chips = vec![
                (format!("全部 {}", total), self.tab == LocalTab::All && self.cat.is_none()),
                (format!("已安装 {}", installed), self.tab == LocalTab::Installed && self.cat.is_none()),
                (
                    format!("待安装(可选) {}", missing),
                    self.tab == LocalTab::Missing && self.cat.is_none(),
                ),
                (format!("用户应用 {}", user_n), self.tab == LocalTab::All && self.cat == Some(false)),
                (format!("系统应用 {}", sys_n), self.tab == LocalTab::All && self.cat == Some(true)),
            ];
            if let Some(i) = chip_scroll_row(ui, &chips, "local_filters") {
                match i {
                    0..=2 => {
                        self.tab = [LocalTab::All, LocalTab::Installed, LocalTab::Missing][i];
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
                ui.label(RichText::new("没有符合条件的软件").size(16.0).strong().color(BODY()));
                ui.label(RichText::new("换个分类或清空搜索词试试").size(12.5).color(MUTED()));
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
            ui.spacing_mut().item_spacing.y = 3.0;
            // 紧凑头部：真实应用图标 + 名称 / 元信息（分类与版本合并一行）+ 状态
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                app_icon(ui, icon_tex.as_ref(), &e.name, 30.0);
                let kind = if e.system { "系统应用" } else { "用户应用" };
                let meta = if e.installed {
                    let v = if e.version.trim().is_empty() { "—" } else { e.version.trim() };
                    format!("{} · v{}", kind, v)
                } else {
                    format!("{} · 未安装", kind)
                };
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let right_reserve = 54.0;
                    let text_w = (ui.available_width() - right_reserve).max(70.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(text_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(text_w);
                            ui.add(
                                egui::Label::new(RichText::new(&e.name).size(15.0).strong().color(TEXT())).truncate(),
                            );
                            ui.add(
                                egui::Label::new(RichText::new(meta).size(10.5).color(MUTED())).truncate(),
                            );
                        },
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if e.installed {
                        pill(ui, "已安装", OK_BG(), OK());
                    } else {
                        pill(ui, "未安装", TRACK(), MUTED());
                    }
                });
            });
            // 标识行：包名（单行省略，点击复制完整包名）
            if package_chip(ui, &e.package) {
                let _ = crate::copy_text(&e.package);
                act = Some("copy");
            }
            // 操作区：同行按钮统一为同一种描边样式、等宽铺满整行，避免主色/描边/纯文字混用造成割裂
            ui.add_space(2.0);
            let mut buttons: Vec<(&'static str, u8, &'static str)> = Vec::new();
            if e.installed {
                buttons.push(("打开", 0, "打开"));
                buttons.push(("应用信息", 0, "应用信息"));
            }
            // 只有真实主页 / GitHub 仓库链接才显示对应按钮（占位商店地址与搜索兜底不显示）
            let home = e.homepage.trim();
            let placeholder = android_apps::default_homepage(&e.package, e.system);
            if !home.is_empty() && home != placeholder {
                buttons.push(("主页 ↗", 0, "主页 ↗"));
            }
            if !e.github.trim().is_empty() {
                buttons.push(("GitHub ↗", 0, "GitHub ↗"));
            }
            // 自动发现的链接可能有误，保留编辑入口方便手动修正（修正后不再被自动覆盖）
            buttons.push(("编辑", 0, "编辑"));
            if !buttons.is_empty() {
                ui.horizontal(|ui| {
                    let gap = 4.0;
                    ui.spacing_mut().item_spacing.x = gap;
                    let avail = ui.available_width();
                    let n = buttons.len() as f32;
                    let w = ((avail - gap * (n - 1.0)) / n).floor().max(40.0);
                    let padx = 4.0;
                    for (label, kind, action) in &buttons {
                        if compact_btn(ui, label, *kind, w, padx) {
                            act = Some(*action);
                        }
                    }
                });
            }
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
