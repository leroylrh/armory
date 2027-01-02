//! 任务队列与下载引擎（无 egui 依赖）：供原生 Java 任务日志抽屉与后台下载线程使用。
//! 持久化文件与序列化格式和原 egui 任务队列完全兼容（`appdata_dir()/jobs.json`）。

use super::{arg_bool, arg_i64, arg_s, Service};
use armory_core::util;
use armory_core::{download, drive, komi, video, yunx};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) use crate::ui::{percent_decode, safe_file_name, StoredEntry, TaskResume};

#[derive(Clone)]
enum TaskResult {
    Running,
    Done {
        saved: Result<String, String>,
        install: Option<Result<(), String>>,
        size: u64,
        avg_speed: f64,
        uri: Option<String>,
    },
    Failed(String),
    Cancelled,
    Paused(String),
}

impl TaskResult {
    fn to_saved(&self) -> SavedState {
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
            TaskResult::Paused(m) => SavedState::Paused(m.clone()),
        }
    }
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

/// 任务停止原因（单独一个原子量记录，避免 ARM 弱内存下分别读写 pause/cancel 两个标志
/// 出现「cancel 已可见、pause 还没可见」而把暂停误判成已取消）。
const STOP_NONE: u8 = 0;
const STOP_PAUSE: u8 = 1;
const STOP_CANCEL: u8 = 2;

pub struct NativeTask {
    pub id: u64,
    pub label: String,
    pub dest: PathBuf,
    pub prog: Arc<download::DlProgress>,
    pub cancel: Arc<AtomicBool>,
    pub pause: Arc<AtomicBool>,
    /// 用户最后一次停止请求：0 无 / 1 暂停 / 2 取消；与 cancel 标志配合供工作线程收尾判定
    pub stop_reason: Arc<AtomicU8>,
    pub result: Arc<Mutex<TaskResult>>,
    pub resume: Mutex<Option<TaskResume>>,
    /// 本次启动从 jobs.json 恢复且上次退出时状态为 Running（意外中断，非手动暂停/取消）
    pub interrupted_restore: AtomicBool,
    /// 按需检查得到的状态：任务文件已被外部删除（打开/安装或重复下载时才发现）。
    /// 任务列表轮询不再逐个跨 JNI / ContentResolver 查文件，默认按「还在」处理。
    pub file_missing: AtomicBool,
    /// 网盘上传任务（进度进任务队列，不写下载目录、不进 jobs.json、不支持暂停）
    pub is_upload: bool,
    pub upload_target: String,
}

impl NativeTask {
    fn is_running(&self) -> bool {
        matches!(*self.result.lock().unwrap_or_else(|e| e.into_inner()), TaskResult::Running)
    }

    /// 按需检查任务文件是否还在本地：只在打开 / 安装、重复下载弹窗等用户主动操作时调用，
    /// 结果写入 `file_missing` 供任务列表直接使用（列表刷新不再逐个查文件）。
    fn check_file_now(&self) -> bool {
        if self.is_upload {
            return false;
        }
        let st = self.result.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let exists = match &st {
            TaskResult::Done { uri, .. } => match uri.as_deref() {
                Some(u) if !u.is_empty() => crate::published_file_exists(u),
                _ => self.dest.is_file(),
            },
            // 未完成任务还在下载/等待中，不更新「已丢失」标记
            _ => return self.dest.is_file(),
        };
        self.file_missing.store(!exists, Ordering::Relaxed);
        exists
    }

    fn to_json(&self) -> Value {
        if self.is_upload {
            return self.to_upload_json();
        }
        let st = self.result.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let done = self.prog.done.load(Ordering::Relaxed);
        let total = self.prog.total.load(Ordering::Relaxed);
        let frac = if self.prog.is_merging() {
            self.prog.merge_pct() as f32 / 100.0
        } else {
            self.prog.fraction()
        };
        let percent = self.prog.percent();
        let speed = self.prog.speed();
        let msg = self.prog.msg();
        let eta = self.prog.eta_secs();
        let pausing = self.pause.load(Ordering::Relaxed);
        let has_resume = self.resume.lock().map(|g| g.is_some()).unwrap_or(false);
        let file_missing = self.file_missing.load(Ordering::Relaxed);

        let (status, badge, detail, can_open, can_pause) = match &st {
            TaskResult::Running => {
                let merging = self.prog.is_merging();
                let mpct = self.prog.merge_pct();
                if merging && !pausing {
                    (
                        status_code_running(),
                        format!("合并中 {}%", mpct),
                        format!("正在合并音视频 {}%", mpct),
                        false,
                        false,
                    )
                } else {
                    let text = if pausing {
                        "暂停中…".to_string()
                    } else if total > 0 {
                        format!("下载中 {}%", percent)
                    } else {
                        "进行中".to_string()
                    };
                    (status_code_running(), text, running_line(done, total, speed, eta, &msg), false, !pausing)
                }
            }
            TaskResult::Paused(m) => {
                let badge = if total > 0 { format!("已暂停 {}%", percent) } else { "已暂停".to_string() };
                let detail = if total > 0 {
                    format!("{} / {}", format_bytes(done.min(total)), format_bytes(total))
                } else if m.is_empty() || m == "已暂停" {
                    "点击「继续」从断点恢复".to_string()
                } else {
                    m.clone()
                };
                (2, badge, detail, false, false)
            }
            TaskResult::Done { saved, size, avg_speed, uri, .. } => {
                let line = match saved {
                    Ok(_) if *size > 0 => format!("{} · 平均 {}", format_bytes(*size), format_speed(*avg_speed)),
                    Ok(_) => String::new(),
                    Err(e) => format!("保存失败：{}", e),
                };
                // 打开 / 安装失败或重复下载时按需发现文件已丢失：更新卡片文案并隐藏打开 / 安装按钮
                let line = if file_missing {
                    if line.is_empty() {
                        "文件已不在本地，重新下载可恢复".to_string()
                    } else {
                        format!("{} · 文件已不在本地", line)
                    }
                } else {
                    line
                };
                let can_open = !file_missing && (uri.as_ref().map(|u| !u.is_empty()).unwrap_or(false) || self.dest.is_file());
                (3, "已完成".to_string(), line, can_open, false)
            }
            TaskResult::Failed(e) => (4, "失败".to_string(), format!("失败：{}", drive::beautify_drive_error(e.clone())), false, false),
            TaskResult::Cancelled => {
                let detail = if total > 0 {
                    format!("{} / {}", format_bytes(done.min(total)), format_bytes(total))
                } else {
                    String::new()
                };
                (5, "已取消".to_string(), detail, false, false)
            }
        };
        let uri = match &st {
            TaskResult::Done { uri, .. } => uri.clone().unwrap_or_default(),
            _ => String::new(),
        };
        // 是否还有已下载到本地的文件：列表轮询只读轻量状态（已完成且已发布到公共「下载/armory」
        // 的任务默认认为还在，只有打开 / 安装失败或重复下载时才按需检查并更新 `file_missing`）；
        // 未完成 / 保存失败的任务仍是本地暂存文件检查。删除任务与重复下载弹窗据此判断。
        let has_file = match &st {
            TaskResult::Done { uri, .. } => {
                if file_missing {
                    false
                } else if uri.as_deref().map(|u| !u.is_empty()).unwrap_or(false) {
                    true
                } else {
                    self.dest.is_file()
                }
            }
            _ => !file_missing && self.dest.is_file(),
        };
        json!({
            "id": self.id,
            "label": self.label,
            "dest": self.dest.to_string_lossy(),
            "name": self.dest.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
            "status": status,
            "badge": badge,
            "detail": detail,
            "done": done,
            "total": total,
            "fraction": frac.clamp(0.0, 1.0),
            "percent": percent,
            "paused": pausing,
            "pausing": pausing && matches!(st, TaskResult::Running),
            "has_resume": has_resume,
            "can_open": can_open,
            "can_pause": can_pause,
            "has_file": has_file,
            "uri": uri,
            "kind": "download",
        })
    }

    fn to_upload_json(&self) -> Value {
        let st = self.result.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let done = self.prog.done.load(Ordering::Relaxed);
        let total = self.prog.total.load(Ordering::Relaxed);
        let frac = self.prog.fraction();
        let percent = self.prog.percent();
        let speed = self.prog.speed();
        let msg = self.prog.msg();
        let eta = self.prog.eta_secs();

        let (status, badge, detail) = match &st {
            TaskResult::Running => {
                let badge = if total > 0 && done > 0 { format!("上传中 {}%", percent) } else { "上传中".to_string() };
                let line = running_line(done, total, speed, eta, if msg.is_empty() { "准备上传…" } else { &msg });
                (1, badge, line)
            }
            TaskResult::Done { saved, size, .. } => {
                let msg_text = match saved {
                    Ok(m) if !m.is_empty() => m.clone(),
                    _ => format!("已上传到 {}", self.upload_target),
                };
                let line = if *size > 0 { format!("{} · {}", format_bytes(*size), msg_text) } else { msg_text };
                (3, "已完成".to_string(), line)
            }
            TaskResult::Failed(e) => (4, "失败".to_string(), format!("上传失败：{}", drive::beautify_drive_error(e.clone()))),
            TaskResult::Cancelled => (5, "已取消".to_string(), "已取消上传".to_string()),
            TaskResult::Paused(m) => (2, "已暂停".to_string(), m.clone()),
        };
        json!({
            "id": self.id,
            "label": self.label,
            "dest": self.dest.to_string_lossy(),
            "name": self.dest.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
            "status": status,
            "badge": badge,
            "detail": detail,
            "done": done,
            "total": total,
            "fraction": frac.clamp(0.0, 1.0),
            "percent": percent,
            "paused": false,
            "pausing": false,
            "has_resume": false,
            "can_open": false,
            "can_pause": false,
            "has_file": false,
            "uri": "",
            "kind": "upload",
        })
    }

    fn status_letter(&self) -> &'static str {
        match *self.result.lock().unwrap_or_else(|e| e.into_inner()) {
            TaskResult::Running => "r",
            TaskResult::Done { .. } => "d",
            TaskResult::Failed(_) => "f",
            TaskResult::Cancelled => "c",
            TaskResult::Paused(_) => "p",
        }
    }
}

fn status_code_running() -> u8 {
    1
}

fn format_bytes(n: u64) -> String {
    util::fmt_bytes(n)
}

fn format_speed(s: f64) -> String {
    util::fmt_speed(s)
}

fn fmt_eta(sec: u64) -> String {
    if sec >= 3600 {
        format!("{}:{:02}:{:02}", sec / 3600, (sec % 3600) / 60, sec % 60)
    } else {
        format!("{}:{:02}", sec / 60, sec % 60)
    }
}

fn running_line(done: u64, total: u64, speed: f64, eta: Option<u64>, msg: &str) -> String {
    let mut parts = Vec::new();
    if total > 0 {
        parts.push(format!("{} / {}", format_bytes(done.min(total)), format_bytes(total)));
    } else if done > 0 {
        parts.push(format_bytes(done));
    }
    if speed >= 1.0 {
        parts.push(format_speed(speed));
    }
    if let Some(sec) = eta {
        if sec > 0 {
            parts.push(format!("剩余 {}", fmt_eta(sec)));
        }
    }
    if parts.is_empty() {
        parts.push(if msg.is_empty() { "准备下载…".into() } else { msg.to_string() });
    }
    parts.join(" · ")
}

fn jobs_store_path() -> PathBuf {
    util::appdata_dir().join("jobs.json")
}

/// 同一保存路径判重时已有任务的优先级：进行中 > 已暂停 > 失败/已取消 > 已完成
fn dup_rank(t: &Arc<NativeTask>) -> u8 {
    let st = t.result.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match st {
        TaskResult::Running => 0,
        TaskResult::Paused(_) => 1,
        TaskResult::Failed(_) | TaskResult::Cancelled => 2,
        TaskResult::Done { .. } => 3,
    }
}

/// 重复入队时返回给 Java 的约定错误：以 `DUP:` 开头，后面是已有任务的完整 JSON（含 id/name/status/has_file/uri）。
/// 这里按需检查一次目标文件是否还在（仅用户重复点下载时发生一次），避免任务列表轮询逐条检查。
pub fn dup_error(t: &Arc<NativeTask>) -> String {
    t.check_file_now();
    format!("DUP:{}", t.to_json())
}

pub struct TaskManager {
    pub tasks: Mutex<Vec<Arc<NativeTask>>>,
    pub next_id: AtomicU64,
    pub rev: AtomicU64,
    last_sig: Mutex<String>,
    last_persist: Mutex<Instant>,
}

impl TaskManager {
    pub fn new() -> Self {
        let mut mgr = Self {
            tasks: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
            rev: AtomicU64::new(1),
            last_sig: Mutex::new(String::new()),
            last_persist: Mutex::new(Instant::now() - Duration::from_secs(10)),
        };
        mgr.restore();
        mgr
    }

    pub(crate) fn bump_rev(&self) {
        self.rev.fetch_add(1, Ordering::Relaxed);
    }

    fn restore(&mut self) {
        let Ok(text) = std::fs::read_to_string(jobs_store_path()) else { return };
        let Ok(file) = serde_json::from_str::<JobsFile>(&text) else { return };
        let mut out = Vec::new();
        let mut next_id = 1u64;
        for rec in file.jobs {
            let prog = download::DlProgress::new();
            prog.done.store(rec.done, Ordering::Relaxed);
            prog.total.store(rec.total, Ordering::Relaxed);
            let (result, resume, interrupted_restore) = match rec.state {
                SavedState::Running => {
                    // 自更新任务一次性有效：下载完成就会发布安装包并调起系统安装器，旧进程随安装被结束。
                    // 若磁盘上仍是 Running，说明上次正是自更新过程被打断（包通常已下完甚至已安装），
                    // 不能当成中断任务恢复，否则会在重启后把自更新安装包再下一遍
                    if matches!(rec.resume, Some(TaskResume::Update { .. })) {
                        continue;
                    }
                    if rec.resume.is_some() {
                        (TaskResult::Paused("上次退出时未完成，点击「继续」恢复".into()), rec.resume, true)
                    } else {
                        (TaskResult::Failed("上次退出时任务中断".into()), None, false)
                    }
                }
                SavedState::Done { saved, install, size, avg_speed, uri } => {
                    let size = if size > 0 { size } else { rec.done.min(rec.total.max(rec.done)) };
                    // 已完成任务也保留原下载来源：文件被外部删掉后仍可「重新下载」（Done 卡片本身不显示继续/重试按钮）
                    (TaskResult::Done { saved, install, size, avg_speed, uri }, rec.resume, false)
                }
                SavedState::Failed(e) => (TaskResult::Failed(e), rec.resume, false),
                SavedState::Cancelled => (TaskResult::Cancelled, rec.resume, false),
                SavedState::Paused(m) => (TaskResult::Paused(m), rec.resume, false),
            };
            out.push(Arc::new(NativeTask {
                id: next_id,
                label: rec.label,
                dest: PathBuf::from(rec.dest),
                prog,
                cancel: Arc::new(AtomicBool::new(false)),
                pause: Arc::new(AtomicBool::new(false)),
                stop_reason: Arc::new(AtomicU8::new(STOP_NONE)),
                result: Arc::new(Mutex::new(result)),
                resume: Mutex::new(resume),
                interrupted_restore: AtomicBool::new(interrupted_restore),
                file_missing: AtomicBool::new(false),
                is_upload: false,
                upload_target: String::new(),
            }));
            next_id += 1;
        }
        self.next_id.store(next_id, Ordering::Relaxed);
        if let Ok(mut t) = self.tasks.lock() {
            *t = out;
        }
    }

    pub fn persist(&self) {
        let mut list = Vec::new();
        if let Ok(tasks) = self.tasks.lock() {
            for t in tasks.iter() {
                if t.is_upload {
                    continue;
                }
                let st = t.result.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let state = if t.interrupted_restore.load(Ordering::Relaxed) && matches!(st, TaskResult::Paused(_)) {
                    // 尚未恢复/手动处理的意外中断任务在磁盘上仍保留 Running，避免被回写成手动暂停而丢失下次自动恢复资格
                    SavedState::Running
                } else {
                    st.to_saved()
                };
                list.push(TaskRecord {
                    label: t.label.clone(),
                    dest: t.dest.to_string_lossy().to_string(),
                    done: t.prog.done.load(Ordering::Relaxed),
                    total: t.prog.total.load(Ordering::Relaxed),
                    state,
                    resume: t.resume.lock().ok().and_then(|r| r.clone()),
                });
            }
        }
        let dir = util::appdata_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = jobs_store_path();
        if list.is_empty() {
            let _ = std::fs::remove_file(&path);
        } else if let Ok(body) = serde_json::to_string(&JobsFile { jobs: list }) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, body).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
        if let Ok(mut lp) = self.last_persist.lock() {
            *lp = Instant::now();
        }
    }

    pub fn tick_snapshot(&self, seen_rev: u64) -> (Option<Value>, u64, usize) {
        let tasks = self.tasks.lock().map(|g| g.clone()).unwrap_or_default();
        let sig = tasks.iter().map(|t| t.status_letter()).collect::<Vec<_>>().join(",");
        let running = tasks.iter().filter(|t| t.is_running()).count();
        let rev_now = self.rev.load(Ordering::Relaxed);

        // 状态变化或仍在下载时实时推送；空闲且客户端已是最新时不重复传列表
        let sig_changed = self.last_sig.lock().map(|g| *g != sig).unwrap_or(true);
        if sig_changed {
            if let Ok(mut g) = self.last_sig.lock() {
                *g = sig;
            }
            self.bump_rev();
        }
        let rev_now = self.rev.load(Ordering::Relaxed);
        let should_send = running > 0 || seen_rev != rev_now || sig_changed;
        let arr = if should_send {
            Value::Array(tasks.iter().map(|t| t.to_json()).collect())
        } else {
            Value::Null
        };

        let need_persist = {
            let lp = self.last_persist.lock().map(|g| *g).unwrap_or_else(|_| Instant::now() - Duration::from_secs(10));
            sig_changed && lp.elapsed() >= Duration::from_millis(1200)
        };
        if need_persist {
            self.persist();
        }

        (if arr.is_null() { None } else { Some(arr) }, rev_now, running)
    }

    fn push_task_inner(
        &self,
        label: String,
        dest: PathBuf,
        meta: Option<(String, String, String)>,
        resume: Option<TaskResume>,
        unique_dest: bool,
        run: impl FnOnce(&Arc<download::DlProgress>, &Arc<AtomicBool>) -> Result<(), String> + Send + 'static,
    ) -> Result<u64, Arc<NativeTask>> {
        if let Some(parent) = dest.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let prog = download::DlProgress::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let pause = Arc::new(AtomicBool::new(false));
        let stop_reason = Arc::new(AtomicU8::new(STOP_NONE));
        let result = Arc::new(Mutex::new(TaskResult::Running));
        let task = Arc::new(NativeTask {
            id,
            label: label.clone(),
            dest: dest.clone(),
            prog: Arc::clone(&prog),
            cancel: Arc::clone(&cancel),
            pause: Arc::clone(&pause),
            stop_reason: Arc::clone(&stop_reason),
            result: Arc::clone(&result),
            resume: Mutex::new(resume),
            interrupted_restore: AtomicBool::new(false),
            file_missing: AtomicBool::new(false),
            is_upload: false,
            upload_target: String::new(),
        });
        if let Ok(mut list) = self.tasks.lock() {
            // 去重与入队同一把锁完成，避免并发点击同时通过检查。
            // 同一保存路径已有任务（进行中 / 已暂停 / 已完成 / 失败 / 已取消）都不重复新建，
            // 由调用方拿到已有任务后弹窗让用户选「继续下载 / 重新下载 / 跳至任务」。
            if unique_dest {
                let mut best: Option<Arc<NativeTask>> = None;
                let mut best_rank = u8::MAX;
                for t in list.iter() {
                    if t.is_upload || t.dest != dest {
                        continue;
                    }
                    let rank = dup_rank(t);
                    // 同一优先级取更新的任务
                    if rank <= best_rank {
                        best_rank = rank;
                        best = Some(Arc::clone(t));
                    }
                }
                if let Some(existing) = best {
                    return Err(existing);
                }
            }
            list.push(Arc::clone(&task));
        }
        self.bump_rev();
        self.persist();

        let keep_awake = crate::settings::active().keep_awake;
        let done_name = dest
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| label.clone());
        std::thread::spawn(move || {
            if keep_awake {
                crate::wakelock_acquire();
            }
            let res = run(&prog, &cancel);
            // 先看单一原子量的停止原因：暂停/取消互斥，不受弱内存下两个标志可见顺序影响
            let reason = stop_reason.load(Ordering::SeqCst);
            let was_paused = reason == STOP_PAUSE;
            let was_cancelled = reason == STOP_CANCEL
                || (reason == STOP_NONE
                    && cancel.load(Ordering::SeqCst)
                    && !pause.load(Ordering::SeqCst));
            // 参照 YunX 原版 DownloadManager 的状态收尾规则：
            // - 暂停不能覆盖已经成功/失败的任务：取消标志在下载刚结束时才置上、run 实际已正常返回 Ok 时按完成处理；
            // - 取消（原版对应删除任务）优先级最高，工作线程退出后直接记为已取消；
            // - 只有 run 因中断返回失败时，才按停止原因落为已暂停 / 已取消，否则记为失败。
            let outcome = if was_cancelled {
                TaskResult::Cancelled
            } else {
                match res {
                    Ok(()) => {
                        let name = dest
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| "download.bin".into());
                        let size = prog.done.load(Ordering::Relaxed);
                        let elapsed = prog.elapsed().as_secs_f64().max(0.05);
                        let avg_speed = size as f64 / elapsed;
                        let published = crate::publish_to_downloads_uri(&dest, &name);
                        let uri = published.as_ref().ok().map(|(_, u)| u.clone());
                        let install = match (&meta, &uri) {
                            (Some(_), Some(u)) => Some(crate::install_apk(u, &name)),
                            _ => None,
                        };
                        if uri.is_some() {
                            let _ = std::fs::remove_file(&dest);
                            let _ = std::fs::remove_file(format!("{}.shxmeta", dest.display()));
                        }
                        if let (Some((full, repo_name, version)), Some(Ok(()))) = (&meta, &install) {
                            // "__" 开头的是内部哨兵（自更新 / 本机软件更新），不记入 Komi Store 已安装列表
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
                                        path: format!("/sdcard/Download/armory/{}", name),
                                        time: crate::ui::fmt_local_time(komi::unix_now()),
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
                    Err(_) if was_paused => TaskResult::Paused("已暂停".into()),
                    Err(e) => TaskResult::Failed(e),
                }
            };
            if keep_awake {
                crate::wakelock_release();
            }
            // 下载完成提示：应用内悬浮提示 + 通知栏通知（后台也能看到）
            match &outcome {
                TaskResult::Done { saved: Ok(_), .. } => {
                    if let Some(s) = super::service() {
                        s.push_notice(format!("下载完成：{}", done_name));
                    }
                    crate::notify_download("下载完成", &format!("已保存到「下载」：{}", done_name), None, false);
                }
                TaskResult::Done { saved: Err(e), .. } => {
                    if let Some(s) = super::service() {
                        s.push_notice(format!("下载完成但保存失败：{}", done_name));
                    }
                    let short_err: String = e.chars().take(64).collect();
                    crate::notify_download("下载完成但保存失败", &short_err, None, false);
                }
                _ => {}
            }
            *result.lock().unwrap_or_else(|e| e.into_inner()) = outcome;
            // 下载线程直接落盘最终状态：安装包任务会在调起系统安装器后随进程结束，
            // 等界面下一次 tick 再落盘可能来不及，导致重启后把已完成任务误判为中断
            if let Some(s) = super::service() {
                s.tasks.bump_rev();
                s.tasks.persist();
            }
        });
        Ok(id)
    }

    /// 同一保存路径判重时已有任务的优先级：进行中 > 已暂停 > 失败/已取消 > 已完成
    fn download_url_into(&self, dir_name: &str, name: &str, url: String, label: String, meta: Option<(String, String, String)>, resume_kind: u8) -> Result<u64, String> {
        let dir = util::download_root().join(dir_name);
        std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建下载目录：{}", e))?;
        let dest = dir.join(safe_file_name(name));
        let dest_t = dest.clone();
        let resume = match resume_kind {
            1 => Some(TaskResume::Update { name: name.to_string(), url: url.clone() }),
            2 => Some(TaskResume::Direct { url: url.clone(), name: name.to_string() }),
            _ => Some(TaskResume::Asset { name: name.to_string(), url: url.clone(), meta: meta.clone() }),
        };
        let id = self.push_task_inner(label, dest, meta, resume, true, move |prog, cancel| {
            let (opts, threads, mirrors) = crate::settings::download_profile();
            let agent = download::new_agent();
            let cands = download::candidates_for(&url, &mirrors);
            yunx::download_resume_opts(&agent, &cands, &dest_t, threads, prog, cancel, &[], &opts)
        });
        id.map_err(|t| dup_error(&t))
    }

    pub fn add_asset(&self, name: &str, url: &str, meta: Option<(String, String, String)>) -> Result<u64, String> {
        // 车机等机型上 canRequestPackageInstalls 可能误报 false：不阻断下载，完成后再直接唤起系统安装器
        let label = format!("Komi · {}", name);
        self.download_url_into("Store", name, url.to_string(), label, meta, 0)
    }

    pub fn add_update(&self, name: &str, url: &str) -> Result<u64, String> {
        let meta = Some(("__app_update__".to_string(), name.to_string(), String::new()));
        self.download_url_into("Store", name, url.to_string(), format!("藏器更新 · {}", name), meta, 1)
    }

    /// 本机软件更新：下载 APK 完成后直接调起系统安装器，不写入 Komi Store 的已安装列表；
    /// 同一保存路径已在下载中时不重复入队。
    pub fn add_local_update(&self, name: &str, url: &str, pkg: &str) -> Result<u64, String> {
        let fname = if name.trim().is_empty() { "update.apk" } else { name.trim() };
        if url.trim().is_empty() {
            return Err("该更新缺少安装包下载地址".into());
        }
        let meta = Some(("__local_update__".to_string(), pkg.trim().to_string(), String::new()));
        let dir = util::download_root().join("Store");
        std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建下载目录：{}", e))?;
        let dest = dir.join(safe_file_name(fname));
        let dest_t = dest.clone();
        let url_s = url.to_string();
        let resume = Some(TaskResume::LocalUpdate { name: fname.to_string(), url: url_s.clone(), pkg: pkg.trim().to_string() });
        let id = self.push_task_inner(format!("本机更新 · {}", fname), dest, meta, resume, true, move |prog, cancel| {
            let (opts, threads, mirrors) = crate::settings::download_profile();
            let agent = download::new_agent();
            let cands = download::candidates_for(&url_s, &mirrors);
            yunx::download_resume_opts(&agent, &cands, &dest_t, threads, prog, cancel, &[], &opts)
        });
        id.map_err(|t| dup_error(&t))
    }

    pub fn add_direct(&self, url: &str, name: &str) -> Result<u64, String> {
        let name = if name.trim().is_empty() {
            let raw = url
                .split(&['?', '#'][..])
                .next()
                .unwrap_or(url)
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("download.bin");
            percent_decode(raw)
        } else {
            name.trim().to_string()
        };
        // 同一保存路径已在下载中 / 已暂停时不重复入队（与桌面端判重一致：同一目录同一文件名视为同一文件）
        self.download_url_into("Other", &name, url.to_string(), name.clone(), None, 2)
    }

    pub fn add_video(
        &self,
        url: String,
        file_name: String,
        quality: String,
        headers: Vec<(String, String)>,
        is_hls: bool,
        audio_url: String,
        title: String,
    ) -> Result<u64, String> {
        let dir = util::download_root().join("Video");
        std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建下载目录：{}", e))?;
        let dest = dir.join(safe_file_name(&file_name));
        let dest_t = dest.clone();
        let label = if quality.is_empty() { title.clone() } else { format!("{} · {}", title, quality) };
        let resume = Some(TaskResume::Video {
            url: url.clone(),
            file_name: file_name.clone(),
            quality: quality.clone(),
            headers: headers.clone(),
            is_hls,
            title: title.clone(),
            audio_url: audio_url.clone(),
        });
        let id = self.push_task_inner(label, dest, None, resume, true, move |prog, cancel| {
            let (opts, threads, mirrors) = crate::settings::download_profile();
            if !audio_url.trim().is_empty() {
                // B 站 DASH 分轨：对齐 YunX 原版 dashMergeDownload，单连接流式下两轨再合轨
                video::download_dash_merge(&url, &audio_url, &headers, &dest_t, prog, cancel, &opts)
            } else if is_hls {
                video::download_hls(&url, &headers, &dest_t, prog, cancel, &opts)
            } else {
                let agent = download::new_agent();
                let cands = download::candidates_for(&url, &mirrors);
                yunx::download_resume_opts(&agent, &cands, &dest_t, threads, prog, cancel, &headers, &opts)
            }
        });
        id.map_err(|t| dup_error(&t))
    }

    fn cloud_dest(name: &str) -> PathBuf {
        let dir = util::download_root().join("Cloud");
        let _ = std::fs::create_dir_all(&dir);
        dir.join(safe_file_name(name))
    }

    fn add_drive_file_res(&self, platform: yunx::Platform, f: drive::Entry) -> Result<u64, Arc<NativeTask>> {
        let dest = Self::cloud_dest(&f.name);
        let label = format!("{} · {}", f.name, util::fmt_bytes(f.size));
        let f2 = f.clone();
        let stored = StoredEntry::from_entry(&f);
        let resume = Some(TaskResume::Drive { platform, entry: stored });
        self.push_task_inner(label, dest.clone(), None, resume, true, move |prog, cancel| {
            let spec = drive::drive_download(platform, &f2)?;
            let (opts, threads, mirrors) = crate::settings::download_profile();
            let agent = download::new_agent();
            let cands = download::candidates_for(&spec.url, &mirrors);
            yunx::download_resume_opts(&agent, &cands, &dest, threads, prog, cancel, &spec.headers, &opts)
        })
    }

    fn add_drive_file(&self, platform: yunx::Platform, f: drive::Entry) -> Result<u64, String> {
        self.add_drive_file_res(platform, f).map_err(|t| dup_error(&t))
    }

    /// 展开文件夹后逐个提交（调用方需在后台线程执行，目录遍历可能有网络耗时）
    /// 返回 (新增数, 错误数, 重复跳过数)；相同保存路径已有任务（任意状态）时不重复添加，
    /// 并记录第一条命中的已有任务供调用方弹窗展示。
    pub fn add_drive_entries(&self, platform: yunx::Platform, entries: &[drive::Entry]) -> (usize, usize, usize, Option<Arc<NativeTask>>) {
        let mut added = 0usize;
        let mut errs = 0usize;
        let mut skipped = 0usize;
        let mut first_dup: Option<Arc<NativeTask>> = None;
        for e in entries {
            if e.is_dir {
                let root = drive::sanitize_component(&e.name);
                let (files, _errs) = drive::drive_walk_files(platform, &e.id, &root);
                for (rel, f) in files {
                    let flat = rel.replace('/', "__");
                    let f2 = f.clone();
                    let stored = StoredEntry::from_entry(&f2);
                    let dest = Self::cloud_dest(&flat);
                    let label = format!("{} · {}", f.name, util::fmt_bytes(f.size));
                    let res = self.push_task_inner(label, dest.clone(), None, Some(TaskResume::Drive { platform, entry: stored }), true, move |prog, cancel| {
                        let spec = drive::drive_download(platform, &f2)?;
                        let (opts, threads, mirrors) = crate::settings::download_profile();
                        let agent = download::new_agent();
                        let cands = download::candidates_for(&spec.url, &mirrors);
                        yunx::download_resume_opts(&agent, &cands, &dest, threads, prog, cancel, &spec.headers, &opts)
                    });
                    match res {
                        Ok(_) => added += 1,
                        Err(existing) => {
                            skipped += 1;
                            if first_dup.is_none() {
                                first_dup = Some(existing);
                            }
                        }
                    }
                }
                if !_errs.is_empty() && added == 0 {
                    errs += _errs.len();
                }
            } else {
                match self.add_drive_file_res(platform, e.clone()) {
                    Ok(_) => added += 1,
                    Err(existing) => {
                        skipped += 1;
                        if first_dup.is_none() {
                            first_dup = Some(existing);
                        }
                    }
                }
            }
        }
        (added, errs, skipped, first_dup)
    }

    pub fn add_share_entries(&self, shctx: &armory_core::drive::ShareCtx, entries: &[armory_core::drive::Entry]) -> (usize, usize, Option<Arc<NativeTask>>) {
        use armory_core::drive;
        let mut out: Vec<(String, PathBuf, armory_core::drive::ShareCtx, armory_core::drive::Entry)> = Vec::new();
        for e in entries {
            if e.is_dir {
                let root = drive::sanitize_component(&e.name);
                let mut stack = vec![(e.id.clone(), root.clone())];
                while let Some((dir_id, prefix)) = stack.pop() {
                    let mut cx = shctx.clone();
                    let Ok(files) = drive::share_list(&mut cx, &dir_id) else { continue };
                    for f in files {
                        let nm = drive::sanitize_component(&f.name);
                        if f.is_dir {
                            stack.push((f.id.clone(), format!("{}__{}", prefix, nm)));
                        } else {
                            let dest = Self::cloud_dest(&format!("{}__{}", prefix, nm));
                            out.push((f.name.clone(), dest, cx.clone(), f));
                        }
                    }
                }
            } else {
                let dest = Self::cloud_dest(&e.name);
                out.push((e.name.clone(), dest, shctx.clone(), e.clone()));
            }
        }
        let mut added = 0usize;
        let mut skipped = 0usize;
        let mut first_dup: Option<Arc<NativeTask>> = None;
        for (name, dest, c2, f) in out {
            let label = format!("{} · {}", name, util::fmt_bytes(f.size));
            let res = self.push_task_inner(label, dest.clone(), None, None, true, move |prog, cancel| {
                let spec = drive::share_download(&c2, &f)?;
                let (opts, threads, mirrors) = crate::settings::download_profile();
                let agent = download::new_agent();
                let cands = download::candidates_for(&spec.url, &mirrors);
                yunx::download_resume_opts(&agent, &cands, &dest, threads, prog, cancel, &spec.headers, &opts)
            });
            match res {
                Ok(_) => added += 1,
                Err(existing) => {
                    skipped += 1;
                    if first_dup.is_none() {
                        first_dup = Some(existing);
                    }
                }
            }
        }
        (added, skipped, first_dup)
    }

    fn resume_task(&self, old: &Arc<NativeTask>) -> Result<u64, String> {
        let r = old.resume.lock().map(|g| g.clone()).unwrap_or(None);
        let Some(r) = r else { return Err("该任务没有可恢复的来源".into()) };
        // 移除旧的非运行任务，按原来源新建任务（与原逻辑一致）
        if !old.is_running() {
            if let Ok(mut list) = self.tasks.lock() {
                list.retain(|t| t.id != old.id);
            }
        }
        let id = match r {
            TaskResume::Asset { name, url, meta } => self.add_asset(&name, &url, meta)?,
            TaskResume::Update { name, url } => self.add_update(&name, &url)?,
            TaskResume::LocalUpdate { name, url, pkg } => self.add_local_update(&name, &url, &pkg)?,
            TaskResume::Direct { url, name } => self.add_direct(&url, &name)?,
            TaskResume::Video { url, file_name, quality, headers, is_hls, title, audio_url } => {
                self.add_video(url, file_name, quality, headers, is_hls, audio_url, title)?
            }
            TaskResume::Drive { platform, entry } => {
                let e = entry.to_entry();
                if e.is_dir {
                    return Err("目录任务请重新从网盘页面下载".into());
                }
                self.add_drive_file(platform, e)?
            }
        };
        self.bump_rev();
        Ok(id)
    }

    /// 把网盘上传加入任务队列：每个文件一张任务卡，批次内按顺序上传、单卡可独立取消。
    /// 传入的 paths 均为已拷贝好的临时缓存文件，上传结束（成功/失败/取消）后由工作线程清理。
    pub fn add_uploads(&self, pl: yunx::Platform, target_label: &str, dir_id: &str, paths: Vec<String>) -> Result<usize, String> {
        if paths.is_empty() {
            return Err("没有要上传的文件".into());
        }
        let keep_awake = crate::settings::active().keep_awake;
        let batch_lock = Arc::new(Mutex::new(()));
        let mut queued = 0usize;

        for p in paths {
            let path_buf = PathBuf::from(&p);
            let name = path_buf
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "文件".into());
            let total = std::fs::metadata(&path_buf).map(|m| m.len()).unwrap_or(0);
            let prog = download::DlProgress::new();
            prog.total.store(total, Ordering::Relaxed);
            prog.set_msg("等待上传…");
            let cancel = Arc::new(AtomicBool::new(false));
            let pause = Arc::new(AtomicBool::new(false));
            let stop_reason = Arc::new(AtomicU8::new(STOP_NONE));
            let result = Arc::new(Mutex::new(TaskResult::Running));
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            let label = format!("上传至 {} · {}", target_label, name);

            let task = Arc::new(NativeTask {
                id,
                label,
                dest: path_buf,
                prog: Arc::clone(&prog),
                cancel: Arc::clone(&cancel),
                pause,
                stop_reason,
                result: Arc::clone(&result),
                resume: Mutex::new(None),
                interrupted_restore: AtomicBool::new(false),
                file_missing: AtomicBool::new(false),
                is_upload: true,
                upload_target: target_label.to_string(),
            });
            if let Ok(mut list) = self.tasks.lock() {
                list.push(Arc::clone(&task));
            }
            queued += 1;

            let dir_c = dir_id.to_string();
            let target_c = target_label.to_string();
            let batch_lock_c = Arc::clone(&batch_lock);
            std::thread::Builder::new()
                .name("armory-upload".to_string())
                .spawn(move || {
                    if keep_awake {
                        crate::wakelock_acquire();
                    }
                    let mut sent_bytes: u64 = 0;
                    let outcome: TaskResult;
                    let start_at = Instant::now();
                    {
                        let _batch_guard = batch_lock_c.lock().unwrap_or_else(|e| e.into_inner());
                        if cancel.load(Ordering::Relaxed) {
                            outcome = TaskResult::Cancelled;
                        } else {
                            let _ = yunx::load_login();
                            prog.set_msg("上传中");
                            let mut last_store = Instant::now() - Duration::from_millis(200);
                            let res = drive::drive_upload(
                                pl,
                                &dir_c,
                                &PathBuf::from(&p),
                                &name,
                                &mut |sent| {
                                    if last_store.elapsed() >= Duration::from_millis(100) || (total > 0 && sent >= total) {
                                        last_store = Instant::now();
                                        sent_bytes = sent.min(total.max(sent));
                                        prog.done.store(sent, Ordering::Relaxed);
                                    }
                                },
                                &|| cancel.load(Ordering::Relaxed),
                            );
                            let cur_done = prog.done.load(Ordering::Relaxed).max(sent_bytes);
                            if cancel.load(Ordering::Relaxed) || matches!(&res, Err(e) if e == drive::UPLOAD_CANCELED) {
                                outcome = TaskResult::Cancelled;
                            } else {
                                match res {
                                    Ok(()) => {
                                        prog.done.store(total, Ordering::Relaxed);
                                        let size = if total > 0 { total } else { cur_done };
                                        let avg_speed = size as f64 / start_at.elapsed().as_secs_f64().max(0.05);
                                        outcome = TaskResult::Done {
                                            saved: Ok(format!("已上传到 {}", target_c)),
                                            install: None,
                                            size,
                                            avg_speed,
                                            uri: None,
                                        };
                                    }
                                    Err(e) => outcome = TaskResult::Failed(e),
                                }
                            }
                        }
                    }
                    // 清理上传用的临时缓存文件
                    let _ = std::fs::remove_file(&p);
                    if keep_awake {
                        crate::wakelock_release();
                    }
                    // 上传完成提示：应用内悬浮提示 + 通知栏通知
                    if matches!(&outcome, TaskResult::Done { .. }) {
                        if let Some(s) = super::service() {
                            s.push_notice(format!("上传完成：{}", name));
                        }
                        crate::notify_download("上传完成", &format!("已上传到 {}", target_c), None, false);
                    }
                    *result.lock().unwrap_or_else(|e| e.into_inner()) = outcome;
                })
                .ok();
        }
        self.bump_rev();
        Ok(queued)
    }

    pub fn list_json(&self) -> Value {
        let s = crate::settings::active();
        let tasks = self.tasks.lock().map(|g| g.clone()).unwrap_or_default();
        let running = tasks.iter().filter(|t| matches!(*t.result.lock().unwrap_or_else(|e| e.into_inner()), TaskResult::Running)).count();
        let paused = tasks.iter().filter(|t| matches!(*t.result.lock().unwrap_or_else(|e| e.into_inner()), TaskResult::Paused(_))).count();
        let finished = tasks.iter().filter(|t| matches!(*t.result.lock().unwrap_or_else(|e| e.into_inner()), TaskResult::Done { .. } | TaskResult::Failed(_) | TaskResult::Cancelled)).count();
        let items: Vec<Value> = tasks.iter().map(|t| t.to_json()).collect();
        json!({
            "tasks": items,
            "running": running,
            "paused": paused,
            "finished": finished,
            "concurrency": s.concurrency,
            "threads": s.threads.clamp(1, 32),
            "rev": self.rev.load(Ordering::Relaxed),
        })
    }

    pub fn pause_all(&self) {
        let tasks = self.tasks.lock().map(|g| g.clone()).unwrap_or_default();
        for t in &tasks {
            if t.is_upload {
                continue;
            }
            t.interrupted_restore.store(false, Ordering::Relaxed);
            if t.is_running() {
                t.stop_reason.store(STOP_PAUSE, Ordering::SeqCst);
                t.pause.store(true, Ordering::SeqCst);
                t.cancel.store(true, Ordering::SeqCst);
            }
        }
        self.bump_rev();
        self.persist();
    }

    pub fn resume_all(&self) {
        let tasks = self.tasks.lock().map(|g| g.clone()).unwrap_or_default();
        for t in &tasks {
            let paused = matches!(*t.result.lock().unwrap_or_else(|e| e.into_inner()), TaskResult::Paused(_));
            if paused && t.resume.lock().map(|r| r.is_some()).unwrap_or(false) {
                let _ = self.resume_task(&t);
            }
        }
        self.bump_rev();
    }

    /// 启动后自动恢复「上次意外中断」的下载（仅针对上次退出时状态为 Running 的任务；
    /// 手动暂停 / 已取消 / 目录任务跳过，未授予安装权限的安装包任务不弹系统权限页而保留手动恢复）。
    pub fn auto_resume_interrupted(&self) -> usize {
        let candidates: Vec<Arc<NativeTask>> = {
            let list = self.tasks.lock().map(|g| g.clone()).unwrap_or_default();
            list.into_iter()
                .filter(|t| {
                    if !t.interrupted_restore.load(Ordering::Relaxed) {
                        return false;
                    }
                    if !matches!(*t.result.lock().unwrap_or_else(|e| e.into_inner()), TaskResult::Paused(_)) {
                        return false;
                    }
                    let r = t.resume.lock().map(|g| g.clone()).unwrap_or(None);
                    match r {
                        Some(TaskResume::Drive { ref entry, .. }) if entry.to_entry().is_dir => false,
                        // 自更新包不自动重下（上一次可能已下完并启动过系统安装器）
                        Some(TaskResume::Update { .. }) => false,
                        Some(_) => true,
                        None => false,
                    }
                })
                .collect()
        };
        let mut n = 0usize;
        for t in candidates {
            if self.resume_task(&t).is_ok() {
                n += 1;
            }
        }
        if n > 0 {
            self.bump_rev();
            self.persist();
        }
        n
    }

    pub fn clear_done(&self) {
        if let Ok(mut list) = self.tasks.lock() {
            list.retain(|t| !matches!(*t.result.lock().unwrap_or_else(|e| e.into_inner()), TaskResult::Done { .. } | TaskResult::Failed(_) | TaskResult::Cancelled));
        }
        self.bump_rev();
        self.persist();
    }

    /// `delete_file`：仅对 `remove` / `delete` 有意义，true 时同时删除已下载的文件
    /// （完成时发布到公共「下载/armory」的文件 + 未完成时的暂存文件与断点信息），
    /// false 时只移除任务记录、保留文件。
    fn op(&self, id: u64, op: &str, delete_file: bool) -> Result<Value, String> {
        match op {
            "open_downloads_dir" => {
                crate::open_downloads_dir()?;
                return Ok(json!(true));
            }
            "pause_all" => {
                self.pause_all();
                return Ok(json!(true));
            }
            "start_all" => {
                self.resume_all();
                return Ok(json!(true));
            }
            "clear_done" => {
                self.clear_done();
                return Ok(json!(true));
            }
            _ => {}
        }
        let task = self.tasks.lock().ok().and_then(|list| list.iter().find(|t| t.id == id).cloned());
        let Some(t) = task else { return Err("任务不存在或已移除".into()) };
        match op {
            "pause" => {
                if t.is_upload {
                    return Err("上传任务不支持暂停，可点「取消」".into());
                }
                t.interrupted_restore.store(false, Ordering::Relaxed);
                if t.is_running() {
                    t.stop_reason.store(STOP_PAUSE, Ordering::SeqCst);
                    t.pause.store(true, Ordering::SeqCst);
                    t.cancel.store(true, Ordering::SeqCst);
                    t.prog.set_msg("暂停中…");
                }
                self.persist();
            }
            "cancel" => {
                t.interrupted_restore.store(false, Ordering::Relaxed);
                if t.is_running() {
                    t.stop_reason.store(STOP_CANCEL, Ordering::SeqCst);
                    t.pause.store(false, Ordering::SeqCst);
                    t.cancel.store(true, Ordering::SeqCst);
                }
            }
            "resume" => {
                let new_id = self.resume_task(&t)?;
                return Ok(json!({"id": new_id}));
            }
            "redownload" => {
                if t.is_upload {
                    return Err("上传任务不支持重新下载".into());
                }
                if t.is_running() {
                    return Err("任务正在下载中，请稍后再试".into());
                }
                let published_uri = match &*t.result.lock().unwrap_or_else(|e| e.into_inner()) {
                    TaskResult::Done { uri, .. } => uri.clone().unwrap_or_default(),
                    _ => String::new(),
                };
                // 先移除旧任务并清理旧文件（暂存文件、断点信息、已发布到公共目录的文件），再按原来源重新入队
                if let Ok(mut list) = self.tasks.lock() {
                    list.retain(|x| x.id != id);
                }
                let _ = std::fs::remove_file(&t.dest);
                let _ = std::fs::remove_file(format!("{}.shxmeta", t.dest.display()));
                if !published_uri.is_empty() {
                    if let Err(e) = crate::delete_published_file(&published_uri) {
                        if let Some(s) = super::service() {
                            s.push_notice(format!("重新下载时删除旧文件失败：{}", e));
                        }
                    }
                }
                let new_id = self.resume_task(&t)?;
                return Ok(json!({"id": new_id}));
            }
            "remove" | "delete" => {
                if t.is_running() {
                    t.stop_reason.store(STOP_CANCEL, Ordering::SeqCst);
                    t.pause.store(false, Ordering::SeqCst);
                    t.cancel.store(true, Ordering::SeqCst);
                }
                let published_uri = match &*t.result.lock().unwrap_or_else(|e| e.into_inner()) {
                    TaskResult::Done { uri, .. } => uri.clone().unwrap_or_default(),
                    _ => String::new(),
                };
                if let Ok(mut list) = self.tasks.lock() {
                    list.retain(|x| x.id != id);
                }
                if delete_file && !t.is_upload {
                    // 清理残留临时文件，避免下次同名误判（上传任务的缓存文件由上传线程自行清理）
                    let _ = std::fs::remove_file(&t.dest);
                    let _ = std::fs::remove_file(format!("{}.shxmeta", t.dest.display()));
                    // 已完成的下载在保存时会发布到公共「下载/armory」并删掉暂存文件，
                    // 这里按发布时记录的 content:// URI 把公共目录里的文件也删掉
                    if !published_uri.is_empty() {
                        if let Err(e) = crate::delete_published_file(&published_uri) {
                            if let Some(s) = super::service() {
                                s.push_notice(format!("已移除任务，但删除已下载的文件失败：{}", e));
                            }
                        }
                    }
                }
            }
            "open" => {
                let (uri, name, dest) = {
                    let st = t.result.lock().unwrap_or_else(|e| e.into_inner());
                    match &*st {
                        TaskResult::Done { uri, .. } => (uri.clone().unwrap_or_default(), t.dest.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(), t.dest.clone()),
                        _ => return Err("任务尚未完成".into()),
                    }
                };
                let is_apk = name.to_ascii_lowercase().ends_with(".apk");
                // 打开 / 安装前按需校验文件是否还在本地：不在时立即把任务标记为文件缺失，
                // 任务列表后续刷新直接读取该状态（不再逐条跨 JNI / ContentResolver 查文件）
                let was_missing = t.file_missing.load(Ordering::Relaxed);
                let exists_now = t.check_file_now();
                if t.file_missing.load(Ordering::Relaxed) != was_missing {
                    self.bump_rev();
                }
                if !exists_now {
                    return Err(if is_apk { "安装包已不在本地，请重新下载".into() } else { "文件已不在本地，请重新下载".into() });
                }
                let res = if is_apk {
                    if !uri.is_empty() {
                        crate::install_apk(&uri, &name)
                    } else {
                        crate::install_apk(&dest.to_string_lossy(), &name)
                    }
                } else if !uri.is_empty() {
                    crate::open_downloaded_uri(&uri, &name)
                } else {
                    crate::open_preview_file(&dest, &name)
                };
                if let Err(e) = res {
                    // 某些 ROM 对已删除的 MediaStore 条目要到真正拉起时才报错：失败后再按需复核一次
                    if !t.check_file_now() {
                        self.bump_rev();
                        return Err(if is_apk { "安装包已不在本地，请重新下载".into() } else { "文件已不在本地，请重新下载".into() });
                    }
                    return Err(e);
                }
            }
            "dir" => {
                crate::open_downloads_dir()?;
            }
            _ => return Err(format!("未知任务操作：{}", op)),
        }
        self.bump_rev();
        self.persist();
        Ok(json!(true))
    }
}

fn headers_from_json(v: Option<&Value>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(arr) = v.and_then(|x| x.as_array()) {
        for item in arr {
            if let Some(pair) = item.as_array() {
                if pair.len() >= 2 {
                    if let (Some(k), Some(val)) = (pair[0].as_str(), pair[1].as_str()) {
                        out.push((k.to_string(), val.to_string()));
                    }
                }
            } else if let Some(obj) = item.as_object() {
                if let (Some(k), Some(val)) = (obj.get("k").and_then(|x| x.as_str()), obj.get("v").and_then(|x| x.as_str())) {
                    out.push((k.to_string(), val.to_string()));
                }
            }
        }
    }
    out
}

pub fn handle(svc: &Arc<Service>, action: &str, a: &Value) -> Option<Result<Value, String>> {
    if !action.starts_with("task.") {
        return None;
    }
    let tm = &svc.tasks;
    Some(match action {
        "task.list" => Ok(tm.list_json()),
        "task.add_asset" => {
            let full = arg_s(a, "full").to_string();
            let meta = if full.is_empty() {
                None
            } else {
                Some((
                    full,
                    if arg_s(a, "repo_name").is_empty() { arg_s(a, "name").to_string() } else { arg_s(a, "repo_name").to_string() },
                    arg_s(a, "version").to_string(),
                ))
            };
            tm.add_asset(arg_s(a, "name"), arg_s(a, "url"), meta).map(|id| json!({"id": id}))
        }
        "task.add_update" => tm.add_update(arg_s(a, "name"), arg_s(a, "url")).map(|id| json!({"id": id})),
        "task.add_local_update" => tm.add_local_update(arg_s(a, "name"), arg_s(a, "url"), arg_s(a, "package")).map(|id| json!({"id": id})),
        "task.add_direct" => tm.add_direct(arg_s(a, "url"), arg_s(a, "name")).map(|id| json!({"id": id})),
        "task.add_video" => tm.add_video(
            arg_s(a, "url").to_string(),
            arg_s(a, "file_name").to_string(),
            arg_s(a, "quality").to_string(),
            headers_from_json(a.get("headers")),
            arg_bool(a, "is_hls", false),
            arg_s(a, "audio_url").to_string(),
            arg_s(a, "title").to_string(),
        ).map(|id| json!({"id": id})),
        "task.op" => tm.op(arg_i64(a, "id", 0) as u64, arg_s(a, "op"), arg_bool(a, "delete_file", true)),
        _ => return None,
    })
}
