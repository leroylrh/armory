//! 藏器 / Armory 移动端界面（第一版）：
//!
//! 粘贴分享文本 → 后台线程用 `armory-core` 识别 / 解析 → 展示结果 → 视频媒体直接下载。
//! 解析与下载都在后台线程跑，界面只负责展示 `DlProgress` 进度。
//!
//! 该模块不依赖 Android API，宿主机上可用 `cargo run -p armory-android --example preview` 预览。

use armory_core::{download, model, util, video, yunx};
use eframe::egui::{self, Color32, CornerRadius, FontFamily, Layout, Align, Margin, RichText, Stroke, Vec2};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 内嵌中文字体（Noto Sans SC Regular，SIL OFL 1.1）
const FONT_SC: &[u8] = include_bytes!("../assets/NotoSansSC-Regular.otf");

const BG: Color32 = Color32::from_rgb(0xF7, 0xF7, 0xF5);
const CARD: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
const TEXT: Color32 = Color32::from_rgb(0x1A, 0x1A, 0x1A);
const MUTED: Color32 = Color32::from_rgb(0x77, 0x77, 0x72);
const BORDER: Color32 = Color32::from_rgb(0xE4, 0xE4, 0xE0);
const TRACK: Color32 = Color32::from_rgb(0xEC, 0xEC, 0xE8);
const ACCENT: Color32 = Color32::from_rgb(0xD9, 0x77, 0x06);

/// 解析结果
enum Stage {
    Idle,
    Video(video::VideoResult),
    Netdisk(yunx::Parsed),
    Error(String),
}

enum ParseOutcome {
    Video(video::VideoResult),
    Netdisk(yunx::Parsed),
}

enum TaskResult {
    Running,
    Done,
    Failed(String),
}

struct DownloadTask {
    id: u64,
    label: String,
    dest: PathBuf,
    prog: Arc<download::DlProgress>,
    cancel: Arc<AtomicBool>,
    result: Arc<Mutex<TaskResult>>,
}

impl DownloadTask {
    fn is_running(&self) -> bool {
        matches!(*self.result.lock().unwrap(), TaskResult::Running)
    }
}

pub struct ArmoryApp {
    input: String,
    parsing: bool,
    parse_tx: Sender<Result<ParseOutcome, String>>,
    parse_rx: Receiver<Result<ParseOutcome, String>>,
    stage: Stage,
    tasks: Vec<DownloadTask>,
    next_id: u64,
}

impl ArmoryApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;
        load_fonts(ctx);
        install_style(ctx);
        let (parse_tx, parse_rx) = channel();
        Self {
            input: String::new(),
            parsing: false,
            parse_tx,
            parse_rx,
            stage: Stage::Idle,
            tasks: Vec::new(),
            next_id: 1,
        }
    }

    /// 供外部（如 Android 分享 Intent）直接填入待解析文本
    pub fn set_input(&mut self, text: impl Into<String>) {
        self.input = text.into();
    }

    fn start_parse(&mut self, ctx: &egui::Context) {
        let text = self.input.trim().to_string();
        if text.is_empty() {
            self.stage = Stage::Error("请先粘贴分享链接或口令".into());
            return;
        }
        if self.parsing {
            return;
        }
        self.parsing = true;
        self.stage = Stage::Idle;
        let tx = self.parse_tx.clone();
        ctx.request_repaint();
        std::thread::spawn(move || {
            let outcome = (|| -> Result<ParseOutcome, String> {
                if video::detect_link(&text).is_some() {
                    return video::parse_text(&text).map(ParseOutcome::Video);
                }
                let parsed = yunx::detect(&text);
                if parsed.platform == yunx::Platform::Unknown {
                    return Err("没有识别到受支持的链接".into());
                }
                Ok(ParseOutcome::Netdisk(parsed))
            })();
            let _ = tx.send(outcome);
        });
    }

    fn poll_parse(&mut self) {
        while let Ok(msg) = self.parse_rx.try_recv() {
            self.parsing = false;
            self.stage = match msg {
                Ok(ParseOutcome::Video(r)) => Stage::Video(r),
                Ok(ParseOutcome::Netdisk(p)) => Stage::Netdisk(p),
                Err(e) => Stage::Error(e),
            };
        }
    }

    fn start_video_download(&mut self, ctx: &egui::Context, media: video::VideoMedia, title: &str) {
        let dir = util::download_root().join("Video");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.stage = Stage::Error(format!("无法创建下载目录：{}", e));
            return;
        }
        let dest = dir.join(safe_file_name(&media.file_name));
        if self.tasks.iter().any(|t| t.dest == dest && t.is_running()) {
            return;
        }
        let prog = download::DlProgress::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(TaskResult::Running));
        let label = if media.quality.is_empty() {
            title.to_string()
        } else {
            format!("{} · {}", title, media.quality)
        };
        let id = self.next_id;
        self.next_id += 1;
        self.tasks.push(DownloadTask {
            id,
            label,
            dest: dest.clone(),
            prog: prog.clone(),
            cancel: cancel.clone(),
            result: result.clone(),
        });
        ctx.request_repaint();
        std::thread::spawn(move || {
            let opts = model::DownloadOpts::default();
            let res = if media.is_hls {
                video::download_hls(&media.url, &media.headers, &dest, &prog, &cancel, &opts)
            } else {
                let agent = download::new_agent();
                let cands = download::candidates_for(&media.url, &[]);
                yunx::download_resume_opts(&agent, &cands, &dest, 4, &prog, &cancel, &media.headers, &opts)
            };
            let mut g = result.lock().unwrap();
            *g = match res {
                Ok(()) => TaskResult::Done,
                Err(e) => TaskResult::Failed(e),
            };
        });
    }
}

impl eframe::App for ArmoryApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_parse();

        let mut want_parse = false;
        let mut want_clear = false;
        let mut want_video: Option<video::VideoMedia> = None;
        let mut want_cancel: Option<u64> = None;
        let mut want_remove: Option<u64> = None;

        let Self {
            input,
            parsing,
            stage,
            tasks,
            ..
        } = self;

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(16, 0)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // Android NativeActivity 默认延伸进状态栏，先留出状态栏高度（后续可用 WindowInsets 精确获取）
                        ui.add_space(if cfg!(target_os = "android") { 34.0 } else { 4.0 });
                        // 顶栏
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("藏器").size(24.0).strong().color(TEXT));
                            ui.add_space(4.0);
                            ui.label(RichText::new("链接解析 · 视频下载").size(13.0).color(MUTED));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(format!("v{}", crate::VERSION)).size(12.0).color(MUTED));
                            });
                        });
                        ui.add_space(4.0);

                        // 输入卡片
                        card(ui, |ui| {
                            ui.add(
                                egui::TextEdit::multiline(input)
                                    .hint_text(
                                        RichText::new("粘贴分享链接或口令，例如 B站 / 抖音 / 小红书视频链接、夸克 / 百度网盘链接")
                                            .color(MUTED),
                                    )
                                    .desired_rows(4)
                                    .desired_width(f32::INFINITY),
                            );
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                let clear = egui::Button::new(RichText::new("清空").color(TEXT))
                                    .fill(CARD)
                                    .stroke(Stroke::new(1.0_f32, BORDER))
                                    .corner_radius(CornerRadius::same(10));
                                if ui.add_enabled(!input.is_empty() && !*parsing, clear).clicked() {
                                    want_clear = true;
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let label = if *parsing { "解析中…" } else { "解析" };
                                    let go = egui::Button::new(RichText::new(label).color(Color32::WHITE).strong())
                                        .fill(ACCENT)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(10));
                                    if ui.add_enabled(!*parsing, go).clicked() {
                                        want_parse = true;
                                    }
                                });
                            });
                        });

                        ui.add_space(8.0);

                        // 解析结果
                        match stage {
                            Stage::Idle => {
                                if !*parsing {
                                    ui.label(
                                        RichText::new("结果会显示在这里；下载的文件保存在应用专属下载目录。")
                                            .size(12.0)
                                            .color(MUTED),
                                    );
                                }
                            }
                            Stage::Error(e) => {
                                card(ui, |ui| {
                                    ui.label(RichText::new("解析失败").size(15.0).strong().color(TEXT));
                                    ui.add_space(2.0);
                                    ui.label(RichText::new(e.as_str()).size(13.0).color(MUTED));
                                });
                            }
                            Stage::Netdisk(p) => {
                                card(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(p.platform.label()).size(15.0).strong().color(TEXT));
                                        if !p.passcode.is_empty() {
                                            ui.label(RichText::new(format!("提取码 {}", p.passcode)).size(12.0).color(ACCENT));
                                        }
                                    });
                                    ui.add_space(2.0);
                                    ui.add(
                                        egui::Label::new(RichText::new(&p.url).size(12.0).color(MUTED)).wrap(),
                                    );
                                    ui.add_space(4.0);
                                    let note = if p.platform.embedded() {
                                        "该平台解析需要登录或接口支持，Android 端将在后续版本接入网盘模块。"
                                    } else {
                                        "网盘账号登录与文件列表将在后续版本接入（需系统 WebView 登录）。"
                                    };
                                    ui.label(RichText::new(note).size(12.0).color(MUTED));
                                });
                            }
                            Stage::Video(r) => {
                                card(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(r.platform.label()).size(13.0).strong().color(ACCENT));
                                        if !r.author.is_empty() {
                                            ui.label(RichText::new(format!("@{}", r.author)).size(12.0).color(MUTED));
                                        }
                                    });
                                    ui.add_space(2.0);
                                    ui.add(egui::Label::new(RichText::new(&r.title).size(16.0).strong().color(TEXT)).wrap());
                                    if !r.text.is_empty() {
                                        ui.add_space(2.0);
                                        ui.add(egui::Label::new(RichText::new(&r.text).size(12.0).color(MUTED)).wrap());
                                    }
                                    if !r.notice.is_empty() {
                                        ui.add_space(4.0);
                                        ui.add(egui::Label::new(RichText::new(&r.notice).size(12.0).color(MUTED)).wrap());
                                    }
                                });
                                ui.add_space(8.0);
                                if r.medias.is_empty() {
                                    ui.label(RichText::new("没有可下载的媒体").size(13.0).color(MUTED));
                                } else {
                                    ui.label(RichText::new(format!("媒体（{}）", r.medias.len())).size(13.0).strong().color(MUTED));
                                    ui.add_space(4.0);
                                    for m in &r.medias {
                                        card(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.vertical(|ui| {
                                                    let kind = match m.kind {
                                                        video::MediaKind::Video => "视频",
                                                        video::MediaKind::Image => "图片",
                                                    };
                                                    let q = if m.quality.is_empty() {
                                                        String::new()
                                                    } else {
                                                        format!(" · {}", m.quality)
                                                    };
                                                    let sz = if m.size > 0 {
                                                        format!(" · {}", util::fmt_bytes(m.size as u64))
                                                    } else {
                                                        String::new()
                                                    };
                                                    ui.label(RichText::new(format!("{}{}{}", kind, q, sz)).size(13.0).strong().color(TEXT));
                                                    ui.add(
                                                        egui::Label::new(RichText::new(&m.file_name).size(11.0).color(MUTED))
                                                            .wrap(),
                                                    );
                                                });
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    let running = tasks.iter().any(|t| {
                                                        t.label.ends_with(&m.quality) && t.is_running() && t.label.starts_with(&r.title)
                                                    });
                                                    if running {
                                                        ui.label(RichText::new("下载中").size(12.0).color(MUTED));
                                                    } else {
                                                        let b = egui::Button::new(RichText::new("下载").color(Color32::WHITE).strong())
                                                            .fill(ACCENT)
                                                            .stroke(Stroke::NONE)
                                                            .corner_radius(CornerRadius::same(10));
                                                        if ui.add(b).clicked() {
                                                            want_video = Some(m.clone());
                                                        }
                                                    }
                                                });
                                            });
                                        });
                                        ui.add_space(6.0);
                                    }
                                }
                            }
                        }

                        // 下载任务
                        if !tasks.is_empty() {
                            ui.add_space(8.0);
                            ui.label(RichText::new(format!("下载任务（{}）", tasks.len())).size(13.0).strong().color(MUTED));
                            ui.add_space(4.0);
                            for t in tasks.iter() {
                                card(ui, |ui| {
                                    let st = t.result.lock().unwrap();
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(&t.label).size(13.0).strong().color(TEXT));
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            match &*st {
                                                TaskResult::Running => {
                                                    if ui
                                                        .add(
                                                            egui::Button::new(RichText::new("取消").size(12.0).color(TEXT))
                                                                .fill(CARD)
                                                                .stroke(Stroke::new(1.0_f32, BORDER))
                                                                .corner_radius(CornerRadius::same(8)),
                                                        )
                                                        .clicked()
                                                    {
                                                        want_cancel = Some(t.id);
                                                    }
                                                }
                                                _ => {
                                                    if ui
                                                        .add(
                                                            egui::Button::new(RichText::new("移除").size(12.0).color(TEXT))
                                                                .fill(CARD)
                                                                .stroke(Stroke::new(1.0_f32, BORDER))
                                                                .corner_radius(CornerRadius::same(8)),
                                                        )
                                                        .clicked()
                                                    {
                                                        want_remove = Some(t.id);
                                                    }
                                                }
                                            }
                                        });
                                    });
                                    ui.add_space(4.0);
                                    match &*st {
                                        TaskResult::Running => {
                                            let frac = t.prog.fraction();
                                            progress_bar(ui, frac, ui.available_width());
                                            let speed = util::fmt_speed(t.prog.speed());
                                            let line = format!(
                                                "{}% · {} · {}",
                                                t.prog.percent(),
                                                speed,
                                                util::fmt_bytes(t.prog.done.load(Ordering::Relaxed))
                                            );
                                            ui.add_space(3.0);
                                            ui.label(RichText::new(line).size(11.0).color(MUTED));
                                        }
                                        TaskResult::Done => {
                                            let sz = std::fs::metadata(&t.dest).map(|m| m.len()).unwrap_or(0);
                                            ui.label(
                                                RichText::new(format!("已完成 · {}", util::fmt_bytes(sz)))
                                                    .size(12.0)
                                                    .color(ACCENT),
                                            );
                                        }
                                        TaskResult::Failed(e) => {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!("失败：{}", e)).size(12.0).color(MUTED),
                                                )
                                                .wrap(),
                                            );
                                        }
                                    }
                                });
                                ui.add_space(6.0);
                            }
                        }

                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!("下载保存到：\n{}", util::download_root().display()))
                                .size(11.0)
                                .color(MUTED),
                        );
                        ui.add_space(16.0);
                        // 底部手势条留白
                        ui.add_space(if cfg!(target_os = "android") { 28.0 } else { 0.0 });
                    });
            });

        if want_clear {
            self.input.clear();
            self.stage = Stage::Idle;
        }
        if want_parse {
            self.start_parse(ctx);
        }
        if let Some(m) = want_video {
            let title = match &self.stage {
                Stage::Video(r) => r.title.clone(),
                _ => "视频".into(),
            };
            self.start_video_download(ctx, m, &title);
        }
        if let Some(id) = want_cancel {
            if let Some(t) = self.tasks.iter().find(|t| t.id == id) {
                t.cancel.store(true, Ordering::Relaxed);
            }
        }
        if let Some(id) = want_remove {
            self.tasks.retain(|t| t.id != id);
        }

        // 有任务在跑或正在解析时持续刷新
        let busy = self.parsing || self.tasks.iter().any(|t| t.is_running());
        if busy {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
}

// ---------------------------------------------------------------------------
// 样式与小组件
// ---------------------------------------------------------------------------

fn load_fonts(ctx: &egui::Context) {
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
    let mut v = egui::Visuals::light();
    v.override_text_color = Some(TEXT);
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = CARD;
    v.selection.bg_fill = Color32::from_rgb(0xFD, 0xE6, 0xC8);
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    v.widgets.inactive.bg_fill = CARD;
    v.widgets.inactive.weak_bg_fill = CARD;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    v.widgets.hovered.bg_fill = Color32::from_rgb(0xEF, 0xEF, 0xEC);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0xEF, 0xEF, 0xEC);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    v.widgets.active.bg_fill = Color32::from_rgb(0xE6, 0xE6, 0xE2);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(0xE6, 0xE6, 0xE2);
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 10.0);
        s.spacing.button_padding = Vec2::new(14.0, 10.0);
        s.spacing.interact_size.y = 44.0;
        s.spacing.scroll = egui::style::ScrollStyle::floating();
    });
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let frame = egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(14));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

fn progress_bar(ui: &mut egui::Ui, frac: f32, width: f32) {
    let h = 6.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, h), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(3), TRACK);
    let w = rect.width() * frac.clamp(0.0, 1.0);
    if w > 0.5 {
        let r = egui::Rect::from_min_size(rect.min, Vec2::new(w, rect.height()));
        painter.rect_filled(r, CornerRadius::same(3), ACCENT);
    }
}

/// 把媒体文件名清洗成安全的单级文件名（去掉路径分隔符等）
fn safe_file_name(name: &str) -> String {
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