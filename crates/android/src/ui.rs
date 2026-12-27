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
    Netdisk(Netdisk),
    Error(String),
}

/// 网盘 / 直链解析区域状态
struct Netdisk {
    parsed: yunx::Parsed,
    loading: bool,
    files: Vec<yunx::PanFile>,
    ctx: Option<yunx::QuarkCtx>,
    note: String,
}

enum ParseOutcome {
    Video(video::VideoResult),
    Netdisk(yunx::Parsed),
}

enum TaskResult {
    Running,
    Done { published: Result<String, String> },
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
    netdisk_tx: Sender<Result<(yunx::QuarkCtx, Vec<yunx::PanFile>), String>>,
    netdisk_rx: Receiver<Result<(yunx::QuarkCtx, Vec<yunx::PanFile>), String>>,
    stage: Stage,
    tasks: Vec<DownloadTask>,
    next_id: u64,
    /// 由系统分享 Intent 带入的文本，首帧自动触发解析
    pending_auto_parse: bool,
    /// 上次轮询系统分享 Intent 的时间（应用驻留后台时再次分享）
    last_share_poll: Option<std::time::Instant>,
}

impl ArmoryApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;
        load_fonts(ctx);
        install_style(ctx);
        let (parse_tx, parse_rx) = channel();
        let (netdisk_tx, netdisk_rx) = channel();
        let initial = crate::take_shared_text();
        let pending_auto_parse = initial.is_some();
        Self {
            input: initial.unwrap_or_default(),
            parsing: false,
            parse_tx,
            parse_rx,
            netdisk_tx,
            netdisk_rx,
            stage: Stage::Idle,
            tasks: Vec::new(),
            next_id: 1,
            pending_auto_parse,
            last_share_poll: None,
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

    fn poll_parse(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.parse_rx.try_recv() {
            self.parsing = false;
            self.stage = match msg {
                Ok(ParseOutcome::Video(r)) => Stage::Video(r),
                Ok(ParseOutcome::Netdisk(p)) => self.begin_netdisk(ctx, p),
                Err(e) => Stage::Error(e),
            };
        }
        while let Ok(msg) = self.netdisk_rx.try_recv() {
            if let Stage::Netdisk(n) = &mut self.stage {
                n.loading = false;
                match msg {
                    Ok((c, files)) => {
                        n.ctx = Some(c);
                        n.files = files;
                    }
                    Err(e) => n.note = e,
                }
            }
        }
    }

    /// 网盘链接进入解析区：夸克公开分享直接拉文件列表；直链 / GitHub 给下载按钮；其余给出说明
    fn begin_netdisk(&mut self, ctx: &egui::Context, p: yunx::Parsed) -> Stage {
        match p.platform {
            yunx::Platform::Quark if !p.pwd_id.is_empty() => {
                let tx = self.netdisk_tx.clone();
                let pwd_id = p.pwd_id.clone();
                let passcode = p.passcode.clone();
                ctx.request_repaint();
                std::thread::spawn(move || {
                    let agent = yunx::browser_agent();
                    let res = yunx::quark_list(&agent, &pwd_id, &passcode);
                    let _ = tx.send(res);
                });
                Stage::Netdisk(Netdisk {
                    parsed: p,
                    loading: true,
                    files: Vec::new(),
                    ctx: None,
                    note: String::new(),
                })
            }
            yunx::Platform::Quark => Stage::Netdisk(Netdisk {
                parsed: p,
                loading: false,
                files: Vec::new(),
                ctx: None,
                note: "不是有效的夸克分享链接（缺少 /s/<id>）".into(),
            }),
            yunx::Platform::Direct | yunx::Platform::GitHub => Stage::Netdisk(Netdisk {
                parsed: p,
                loading: false,
                files: Vec::new(),
                ctx: None,
                note: String::new(),
            }),
            _ => {
                let note = format!(
                    "{}：Android 端暂未支持解析该网盘（需要账号登录或单独接口），可在对应 App 内下载。",
                    p.platform.label()
                );
                Stage::Netdisk(Netdisk {
                    parsed: p,
                    loading: false,
                    files: Vec::new(),
                    ctx: None,
                    note,
                })
            }
        }
    }

    /// 统一的后台下载任务：持 WakeLock → 下载 → 发布到系统「下载」目录（成功后删除应用目录副本）→ 释放 WakeLock
    fn spawn_download<F>(&mut self, ctx: &egui::Context, label: String, dest: PathBuf, run: F)
    where
        F: FnOnce(&Arc<download::DlProgress>, &Arc<AtomicBool>) -> Result<(), String> + Send + 'static,
    {
        if self.tasks.iter().any(|t| t.dest == dest && t.is_running()) {
            return;
        }
        let prog = download::DlProgress::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(TaskResult::Running));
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
            crate::wakelock_acquire();
            let res = run(&prog, &cancel);
            let outcome = match res {
                Ok(()) => {
                    let name = dest
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "download.bin".into());
                    let published = crate::publish_to_downloads(&dest, &name);
                    if published.is_ok() {
                        let _ = std::fs::remove_file(&dest);
                        let _ = std::fs::remove_file(format!("{}.shxmeta", dest.display()));
                    }
                    TaskResult::Done { published }
                }
                Err(e) => TaskResult::Failed(e),
            };
            crate::wakelock_release();
            *result.lock().unwrap() = outcome;
        });
    }

    fn start_video_download(&mut self, ctx: &egui::Context, media: video::VideoMedia, title: &str) {
        let dir = util::download_root().join("Video");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.stage = Stage::Error(format!("无法创建下载目录：{}", e));
            return;
        }
        let dest = dir.join(safe_file_name(&media.file_name));
        let label = if media.quality.is_empty() {
            title.to_string()
        } else {
            format!("{} · {}", title, media.quality)
        };
        let dest_t = dest.clone();
        self.spawn_download(ctx, label, dest, move |prog, cancel| {
            let opts = model::DownloadOpts::default();
            if media.is_hls {
                video::download_hls(&media.url, &media.headers, &dest_t, prog, cancel, &opts)
            } else {
                let agent = download::new_agent();
                let cands = download::candidates_for(&media.url, &[]);
                yunx::download_resume_opts(&agent, &cands, &dest_t, 4, prog, cancel, &media.headers, &opts)
            }
        });
    }

    /// 夸克分享文件：后台取直链后下载（匿名直链可能被限制，失败原因会显示在任务里）
    fn start_cloud_download(&mut self, ctx: &egui::Context, qctx: yunx::QuarkCtx, file: yunx::PanFile) {
        let dir = util::download_root().join("Cloud");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.stage = Stage::Error(format!("无法创建下载目录：{}", e));
            return;
        }
        let dest = dir.join(safe_file_name(&file.name));
        let label = format!("{} · {}", file.name, util::fmt_bytes(file.size));
        let dest_t = dest.clone();
        self.spawn_download(ctx, label, dest, move |prog, cancel| {
            let agent = yunx::browser_agent();
            let url = yunx::quark_download_url(&agent, &qctx, &file)?;
            let dl_agent = download::new_agent();
            let cands = download::candidates_for(&url, &[]);
            let opts = model::DownloadOpts::default();
            yunx::download_resume_opts(&dl_agent, &cands, &dest_t, 4, prog, cancel, &[], &opts)
        });
    }

    /// 直链 / GitHub 链接下载
    fn start_direct_download(&mut self, ctx: &egui::Context, url: String) {
        let dir = util::download_root().join("Other");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.stage = Stage::Error(format!("无法创建下载目录：{}", e));
            return;
        }
        let raw = url
            .split(&['?', '#'][..])
            .next()
            .unwrap_or(&url)
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("download.bin");
        let name = percent_decode(raw);
        let dest = dir.join(safe_file_name(&name));
        let label = name.clone();
        let dest_t = dest.clone();
        self.spawn_download(ctx, label, dest, move |prog, cancel| {
            let agent = download::new_agent();
            let cands = download::candidates_for(&url, &[]);
            let opts = model::DownloadOpts::default();
            yunx::download_resume_opts(&agent, &cands, &dest_t, 4, prog, cancel, &[], &opts)
        });
    }
}

impl eframe::App for ArmoryApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.pending_auto_parse {
            self.pending_auto_parse = false;
            self.start_parse(ctx);
        }
        // 应用驻留后台时再次从系统分享进来：每 500ms 轮询一次 Activity Intent
        let now = std::time::Instant::now();
        if self.last_share_poll.map_or(true, |t| now.duration_since(t) >= Duration::from_millis(500)) {
            self.last_share_poll = Some(now);
            if let Some(text) = crate::poll_shared_text() {
                self.input = text;
                self.stage = Stage::Idle;
                self.start_parse(ctx);
            }
        }
        self.poll_parse(ctx);

        let mut want_parse = false;
        let mut want_clear = false;
        let mut want_video: Option<video::VideoMedia> = None;
        let mut want_cloud: Option<(yunx::QuarkCtx, yunx::PanFile)> = None;
        let mut want_direct: Option<String> = None;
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
                            Stage::Netdisk(n) => {
                                let p = &n.parsed;
                                card(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(p.platform.label()).size(15.0).strong().color(TEXT));
                                        if !p.passcode.is_empty() {
                                            ui.label(RichText::new(format!("提取码 {}", p.passcode)).size(12.0).color(ACCENT));
                                        }
                                    });
                                    ui.add_space(2.0);
                                    ui.add(egui::Label::new(RichText::new(&p.url).size(12.0).color(MUTED)).wrap());
                                });
                                ui.add_space(8.0);
                                if matches!(p.platform, yunx::Platform::Direct | yunx::Platform::GitHub) {
                                    card(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.label(RichText::new("直链文件").size(13.0).strong().color(TEXT));
                                                ui.label(RichText::new("点击右侧按钮开始下载").size(11.0).color(MUTED));
                                            });
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                let b = egui::Button::new(RichText::new("下载").color(Color32::WHITE).strong())
                                                    .fill(ACCENT)
                                                    .stroke(Stroke::NONE)
                                                    .corner_radius(CornerRadius::same(10));
                                                if ui.add(b).clicked() {
                                                    want_direct = Some(p.url.clone());
                                                }
                                            });
                                        });
                                    });
                                } else if n.loading {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(RichText::new("正在读取网盘文件列表…").size(13.0).color(MUTED));
                                    });
                                } else if !n.note.is_empty() && n.files.is_empty() {
                                    card(ui, |ui| {
                                        ui.add(egui::Label::new(RichText::new(&n.note).size(13.0).color(MUTED)).wrap());
                                    });
                                } else {
                                    ui.label(RichText::new(format!("文件（{}）", n.files.len())).size(13.0).strong().color(MUTED));
                                    ui.add_space(4.0);
                                    for f in &n.files {
                                        card(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.vertical(|ui| {
                                                    ui.add(
                                                        egui::Label::new(RichText::new(&f.name).size(13.0).strong().color(TEXT))
                                                            .wrap(),
                                                    );
                                                    let meta = if f.is_dir {
                                                        if f.size > 0 {
                                                            format!("文件夹 · {}", util::fmt_bytes(f.size))
                                                        } else {
                                                            "文件夹".to_string()
                                                        }
                                                    } else {
                                                        util::fmt_bytes(f.size)
                                                    };
                                                    ui.label(RichText::new(meta).size(11.0).color(MUTED));
                                                });
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    if f.is_dir {
                                                        ui.label(RichText::new("目录").size(12.0).color(MUTED));
                                                    } else if let Some(qc) = &n.ctx {
                                                        let dest_name = safe_file_name(&f.name);
                                                        let running = tasks
                                                            .iter()
                                                            .any(|t| t.is_running() && t.dest.ends_with(&dest_name));
                                                        if running {
                                                            ui.label(RichText::new("下载中").size(12.0).color(MUTED));
                                                        } else {
                                                            let b = egui::Button::new(
                                                                RichText::new("下载").color(Color32::WHITE).strong(),
                                                            )
                                                            .fill(ACCENT)
                                                            .stroke(Stroke::NONE)
                                                            .corner_radius(CornerRadius::same(10));
                                                            if ui.add(b).clicked() {
                                                                want_cloud = Some((qc.clone(), f.clone()));
                                                            }
                                                        }
                                                    }
                                                });
                                            });
                                        });
                                        ui.add_space(6.0);
                                    }
                                    if !n.note.is_empty() {
                                        ui.add_space(4.0);
                                        ui.add(egui::Label::new(RichText::new(&n.note).size(12.0).color(MUTED)).wrap());
                                    }
                                }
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
                                        TaskResult::Done { published } => match published {
                                            Ok(_) => {
                                                let name = t
                                                    .dest
                                                    .file_name()
                                                    .map(|s| s.to_string_lossy().to_string())
                                                    .unwrap_or_default();
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(format!("已完成 · 已保存到 系统「下载」/Armory/{}", name))
                                                            .size(12.0)
                                                            .color(ACCENT),
                                                    )
                                                    .wrap(),
                                                );
                                            }
                                            Err(e) => {
                                                let sz = std::fs::metadata(&t.dest).map(|m| m.len()).unwrap_or(0);
                                                ui.label(
                                                    RichText::new(format!(
                                                        "已完成 · {}（保留在应用目录）",
                                                        util::fmt_bytes(sz)
                                                    ))
                                                    .size(12.0)
                                                    .color(ACCENT),
                                                );
                                                ui.add_space(2.0);
                                                ui.add(egui::Label::new(RichText::new(e.as_str()).size(11.0).color(MUTED)).wrap());
                                            }
                                        },
                                        TaskResult::Failed(e) => {
                                            let shown: String = e.chars().take(180).collect();
                                            let shown = if e.chars().count() > 180 {
                                                format!("{}…", shown)
                                            } else {
                                                shown
                                            };
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!("失败：{}", shown)).size(12.0).color(MUTED),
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
                            RichText::new(format!(
                                "下载完成后自动保存到 系统「下载」/Armory\n临时目录：{}",
                                util::download_root().display()
                            ))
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
        if let Some((qc, f)) = want_cloud {
            self.start_cloud_download(ctx, qc, f);
        }
        if let Some(u) = want_direct {
            self.start_direct_download(ctx, u);
        }
        if let Some(id) = want_cancel {
            if let Some(t) = self.tasks.iter().find(|t| t.id == id) {
                t.cancel.store(true, Ordering::Relaxed);
            }
        }
        if let Some(id) = want_remove {
            self.tasks.retain(|t| t.id != id);
        }

        // 有任务在跑、正在解析或正在拉网盘文件列表时持续刷新
        let busy = self.parsing
            || self.tasks.iter().any(|t| t.is_running())
            || matches!(&self.stage, Stage::Netdisk(n) if n.loading);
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

/// URL 百分号解码（用于从直链提取文件名）
fn percent_decode(s: &str) -> String {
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