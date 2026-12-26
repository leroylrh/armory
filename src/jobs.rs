use crate::download::{self, DlProgress};
use crate::model::{DownloadOpts, EnvItem};
use crate::state;
use crate::util::{fmt_bytes, fmt_speed, now_hm, strip_ansi, CREATE_NO_WINDOW};
use std::collections::{HashSet, VecDeque};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobStatus {
    Queued,
    Running,
    Paused,
    Done,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn label(&self) -> &'static str {
        match self {
            JobStatus::Queued => "排队中",
            JobStatus::Running => "进行中",
            JobStatus::Paused => "已暂停",
            JobStatus::Done => "已完成",
            JobStatus::Failed => "失败",
            JobStatus::Cancelled => "已取消",
        }
    }
    pub fn is_finished(&self) -> bool {
        matches!(self, JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled)
    }
}

#[derive(Clone)]
pub enum Payload {
    Winget { args: Vec<String> },
    Cmd { line: String },
    Env { items: Vec<EnvItem>, only: Option<HashSet<String>> },
    GhDownload {
        github: String,
        pattern: String,
        mirrors: Vec<String>,
        auto_mirror: bool,
        threads: usize,
        opts: DownloadOpts,
    },
    OpenUrl { url: String },
    /// 任意直链的多线程下载（Gitee Release 资产 / Komi Store GitHub 资产等）：
    /// `download_only=false` 时下载完成后若是安装包则自动启动；true 时只保存并打开所在文件夹
    UrlDownload {
        url: String,
        name: String,
        threads: usize,
        mirrors: Vec<String>,
        auto_mirror: bool,
        download_only: bool,
        opts: DownloadOpts,
    },
    /// 内嵌 YunX 下载：多线程分片 + 断点续传保存到 <下载根目录>\SoftwareHub\YunX
    YunxDownload {
        name: String,
        url: String,
        threads: usize,
        mirrors: Vec<String>,
        auto_mirror: bool,
        /// 网盘直链所需请求头（Cookie / Referer / User-Agent）
        headers: Vec<(String, String)>,
        /// 下载完成后是否自动打开保存目录（文件夹批量下载时由界面统一打开一次，避免弹出一堆窗口）
        auto_open: bool,
        opts: DownloadOpts,
    },
    /// 视频平台 HLS（m3u8）分片合并下载，保存为 .ts
    HlsDownload {
        name: String,
        url: String,
        headers: Vec<(String, String)>,
        opts: DownloadOpts,
    },
}

impl Payload {
    pub fn is_download(&self) -> bool {
        matches!(
            self,
            Payload::GhDownload { .. }
                | Payload::UrlDownload { .. }
                | Payload::YunxDownload { .. }
                | Payload::HlsDownload { .. }
        )
    }
}

/// 任务结束事件（由 UI 取走做 toast / 刷新）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobOutcome {
    Done,
    Failed,
    Paused,
}

#[derive(Clone, Copy, Debug)]
pub struct JobEvent {
    pub id: u64,
    pub outcome: JobOutcome,
}

pub struct Job {
    pub id: u64,
    pub title: String,
    pub subtitle: String,
    pub status: Mutex<JobStatus>,
    pub logs: Mutex<VecDeque<String>>,
    pub progress: Option<Arc<DlProgress>>,
    /// 取消 / 暂停信号（下载器轮询此标志；暂停时同时置 cancel + paused）
    pub cancel: Arc<AtomicBool>,
    /// 用户点了「暂停」：worker 收尾后任务记为 Paused（可继续），而不是 Cancelled / Failed
    pub paused: AtomicBool,
    /// 是否有 worker 正在执行该任务（防止暂停收尾期间被立即重新入队造成两个 worker 同时跑）
    exec: AtomicBool,
    payload: Mutex<Option<Payload>>,
    pub created: String,
    pub finished: Mutex<Option<String>>,
    /// 本轮执行开始时刻（用于「已运行 01:18:58」等实时用时展示）
    started: Mutex<Option<Instant>>,
    /// 本轮结束时刻（用于已完成任务冻结用时、计算平均下载速度）
    ended: Mutex<Option<Instant>>,
    pub summary: Mutex<String>,
    /// 下载类任务的保存路径（下载地址解析出文件名后写入）
    out_path: Mutex<Option<PathBuf>>,
}

impl Job {
    pub fn log(&self, s: impl AsRef<str>) {
        if let Ok(mut g) = self.logs.lock() {
            for line in s.as_ref().split('\n') {
                let l = line.trim_end_matches('\r');
                if l.trim().is_empty() {
                    continue;
                }
                g.push_back(format!("{} {}", now_hm(), strip_ansi(l)));
            }
            while g.len() > 600 {
                g.pop_front();
            }
        }
    }
    pub fn status(&self) -> JobStatus {
        *self.status.lock().unwrap()
    }
    /// 正在执行且已请求暂停（收尾中）
    pub fn pause_requested(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }
    pub fn set_out_path(&self, p: &Path) {
        if let Ok(mut g) = self.out_path.lock() {
            *g = Some(p.to_path_buf());
        }
    }
    pub fn out_path(&self) -> Option<PathBuf> {
        self.out_path.lock().ok().and_then(|g| g.clone())
    }
    /// 本轮执行用时（结束后冻结在结束时刻）
    pub fn elapsed(&self) -> Option<Duration> {
        let start = self.started.lock().ok().and_then(|g| *g)?;
        let end = self.ended.lock().ok().and_then(|g| *g);
        Some(match end {
            Some(e) => e.duration_since(start),
            None => start.elapsed(),
        })
    }
    fn is_download(&self) -> bool {
        self.payload
            .lock()
            .ok()
            .and_then(|p| p.as_ref().map(|x| x.is_download()))
            .unwrap_or(false)
    }
}

/// worker 执行权守卫：离开作用域时释放
struct ExecGuard<'a>(&'a AtomicBool);
impl Drop for ExecGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub struct Jobs {
    pub list: Mutex<Vec<Arc<Job>>>,
    queue: Mutex<VecDeque<Arc<Job>>>,
    cv: Condvar,
    pub concurrency: AtomicUsize,
    active: AtomicUsize,
    next_id: AtomicU64,
    /// 已结束 / 已暂停任务事件，由 UI 取走做 toast/刷新
    pub events: Mutex<VecDeque<JobEvent>>,
    pub rescan: Arc<AtomicBool>,
}

impl Jobs {
    pub fn new(concurrency: usize, rescan: Arc<AtomicBool>) -> Arc<Self> {
        let jobs = Arc::new(Jobs {
            list: Mutex::new(Vec::new()),
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            concurrency: AtomicUsize::new(concurrency.max(1)),
            active: AtomicUsize::new(0),
            next_id: AtomicU64::new(1),
            events: Mutex::new(VecDeque::new()),
            rescan,
        });
        for i in 0..8 {
            let j = jobs.clone();
            thread::Builder::new()
                .name(format!("job-worker-{}", i))
                .spawn(move || j.worker_loop())
                .ok();
        }
        jobs
    }

    pub fn submit(&self, title: impl Into<String>, subtitle: impl Into<String>, payload: Payload, progress: Option<Arc<DlProgress>>) -> Arc<Job> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let job = Arc::new(Job {
            id,
            title: title.into(),
            subtitle: subtitle.into(),
            status: Mutex::new(JobStatus::Queued),
            logs: Mutex::new(VecDeque::new()),
            progress,
            cancel: Arc::new(AtomicBool::new(false)),
            paused: AtomicBool::new(false),
            exec: AtomicBool::new(false),
            payload: Mutex::new(Some(payload)),
            created: now_hm(),
            finished: Mutex::new(None),
            started: Mutex::new(None),
            ended: Mutex::new(None),
            summary: Mutex::new(String::new()),
            out_path: Mutex::new(None),
        });
        job.log(format!("任务已创建: {}", job.title));
        self.list.lock().unwrap().push(job.clone());
        self.queue.lock().unwrap().push_back(job.clone());
        self.cv.notify_all();
        job
    }

    pub fn cancel(&self, job: &Arc<Job>) {
        job.cancel.store(true, Ordering::SeqCst);
        // 取消优先于暂停：清掉暂停标记，worker 收尾时按「已取消」处理
        job.paused.store(false, Ordering::SeqCst);
        let st = job.status();
        if st == JobStatus::Queued {
            if let Ok(mut q) = self.queue.lock() {
                q.retain(|j| j.id != job.id);
            }
            *job.status.lock().unwrap() = JobStatus::Cancelled;
            *job.finished.lock().unwrap() = Some(now_hm());
            job.log("已取消（尚未开始）");
            self.push_event(job.id, JobOutcome::Failed);
        } else if st == JobStatus::Paused {
            // 暂停中的任务没有 worker 在跑，直接落状态
            *job.status.lock().unwrap() = JobStatus::Cancelled;
            *job.finished.lock().unwrap() = Some(now_hm());
            job.log("已取消（已暂停的任务不再继续）");
            self.push_event(job.id, JobOutcome::Failed);
        } else if st == JobStatus::Running {
            job.log("正在取消…");
        }
    }

    /// 暂停任务：排队中 → 直接移出队列记为已暂停；进行中 → 通知 worker 收尾（保留下载进度）
    pub fn pause(&self, job: &Arc<Job>) -> bool {
        let st = job.status();
        match st {
            JobStatus::Queued => {
                if job.paused.swap(true, Ordering::SeqCst) {
                    return false;
                }
                // 同时置 cancel：防止 worker 刚把任务从队列取出还没开跑时漏判
                job.cancel.store(true, Ordering::SeqCst);
                if let Ok(mut q) = self.queue.lock() {
                    q.retain(|j| j.id != job.id);
                }
                *job.status.lock().unwrap() = JobStatus::Paused;
                job.log("已暂停（尚未开始，点击「开始」继续）");
                self.push_event(job.id, JobOutcome::Paused);
                true
            }
            JobStatus::Running => {
                if job.paused.swap(true, Ordering::SeqCst) {
                    return false;
                }
                job.cancel.store(true, Ordering::SeqCst);
                job.log(if job.is_download() { "正在暂停…（已下载部分会保留，可断点续传）" } else { "正在暂停…" });
                true
            }
            _ => false,
        }
    }

    /// 开始 / 继续任务：已暂停、已取消、已失败的任务重新入队；下载类任务自动从断点续传
    pub fn resume(&self, job: &Arc<Job>) -> bool {
        // 上一轮 worker 还在收尾时不能重复入队
        if job.exec.load(Ordering::SeqCst) {
            return false;
        }
        let prev = job.status();
        if !matches!(prev, JobStatus::Paused | JobStatus::Cancelled | JobStatus::Failed) {
            return false;
        }
        {
            let mut g = job.status.lock().unwrap();
            if !matches!(*g, JobStatus::Paused | JobStatus::Cancelled | JobStatus::Failed) {
                return false;
            }
            *g = JobStatus::Queued;
        }
        job.cancel.store(false, Ordering::SeqCst);
        job.paused.store(false, Ordering::SeqCst);
        if let Some(p) = &job.progress {
            p.reset();
        }
        *job.finished.lock().unwrap() = None;
        *job.summary.lock().unwrap() = String::new();
        job.log(match prev {
            JobStatus::Paused if job.is_download() => "继续执行（从断点接着下）",
            JobStatus::Paused => "继续执行",
            _ => "重新开始执行",
        });
        self.queue.lock().unwrap().push_back(job.clone());
        self.cv.notify_all();
        true
    }

    /// 全部暂停：所有排队中 / 进行中的任务
    pub fn pause_all(&self) -> usize {
        let jobs: Vec<Arc<Job>> = self.list.lock().unwrap().clone();
        jobs.iter().filter(|j| self.pause(j)).count()
    }

    /// 全部开始：所有已暂停的任务
    pub fn resume_all(&self) -> usize {
        let jobs: Vec<Arc<Job>> = self.list.lock().unwrap().clone();
        jobs.iter()
            .filter(|j| j.status() == JobStatus::Paused && self.resume(j))
            .count()
    }

    /// 删除任务记录；`delete_file=true` 时同时删除已下载的文件（含 .shxmeta 断点信息）
    pub fn remove(&self, job: &Arc<Job>, delete_file: bool) -> bool {
        let st = job.status();
        if st == JobStatus::Queued || st == JobStatus::Running {
            self.cancel(job);
        } else if st == JobStatus::Paused {
            job.cancel.store(true, Ordering::SeqCst);
        }
        if delete_file {
            if let Some(p) = job.out_path() {
                let _ = std::fs::remove_file(&p);
                let _ = std::fs::remove_file(meta_path_of(&p));
            }
        }
        let mut l = self.list.lock().unwrap();
        let before = l.len();
        l.retain(|j| j.id != job.id);
        l.len() != before
    }

    fn push_event(&self, id: u64, outcome: JobOutcome) {
        if let Ok(mut ev) = self.events.lock() {
            ev.push_back(JobEvent { id, outcome });
        }
    }

    pub fn clear_finished(&self) {
        let mut l = self.list.lock().unwrap();
        l.retain(|j| !j.status().is_finished());
    }

    pub fn active_count(&self) -> usize {
        self.list.lock().unwrap().iter().filter(|j| !j.status().is_finished()).count()
    }

    pub fn running_count(&self) -> usize {
        self.list
            .lock()
            .unwrap()
            .iter()
            .filter(|j| matches!(j.status(), JobStatus::Running | JobStatus::Queued))
            .count()
    }

    pub fn paused_count(&self) -> usize {
        self.list.lock().unwrap().iter().filter(|j| j.status() == JobStatus::Paused).count()
    }

    /// 仅用于 `--demo-jobs` 截图验证：塞入几条不同状态的演示任务（不会真正执行、不联网）
    pub fn demo_seed(&self, done_file: PathBuf, partial_file: PathBuf) {
        let mk = |title: &str,
                  subtitle: &str,
                  st: JobStatus,
                  summary: &str,
                  out: Option<PathBuf>,
                  logs: &[&str],
                  prog: Option<Arc<DlProgress>>|
         -> Arc<Job> {
            let now = Instant::now();
            let has_prog = prog.is_some();
            let (started, ended) = match st {
                JobStatus::Running => {
                    let secs = if title.contains("FFmpeg") { 4738 } else { 37 };
                    (Some(now.checked_sub(Duration::from_secs(secs)).unwrap_or(now)), None)
                }
                JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled if has_prog => {
                    (Some(now.checked_sub(Duration::from_millis(1200)).unwrap_or(now)), Some(now))
                }
                _ => (None, None),
            };
            let job = Arc::new(Job {
                id: self.next_id.fetch_add(1, Ordering::Relaxed),
                title: title.into(),
                subtitle: subtitle.into(),
                status: Mutex::new(st),
                logs: Mutex::new(VecDeque::new()),
                progress: prog,
                cancel: Arc::new(AtomicBool::new(false)),
                paused: AtomicBool::new(false),
                exec: AtomicBool::new(false),
                payload: Mutex::new(Some(Payload::Cmd { line: "demo".into() })),
                created: "10:00:00".into(),
                finished: Mutex::new(if st.is_finished() { Some("10:01:00".into()) } else { None }),
                started: Mutex::new(started),
                ended: Mutex::new(ended),
                summary: Mutex::new(summary.into()),
                out_path: Mutex::new(out),
            });
            for l in logs {
                job.log(*l);
            }
            job
        };
        let prog = |done: u64, total: u64, msg: &str| -> Option<Arc<DlProgress>> {
            let p = DlProgress::new();
            p.total.store(total, Ordering::Relaxed);
            p.done.store(done, Ordering::Relaxed);
            p.set_msg(msg);
            Some(p)
        };
        let mut l = self.list.lock().unwrap();
        // 列表在 UI 里倒序展示，这里按「最想看到的状态放最后」
        l.push(mk(
            "修复 Maven",
            "env-maven",
            JobStatus::Done,
            "已修复 2 处",
            None,
            &["MAVEN_HOME 已写入", "PATH 已写入"],
            None,
        ));
        l.push(mk(
            "安装 OBS Studio",
            "winget install --id OBSProject.OBSStudio -e",
            JobStatus::Failed,
            "winget 退出码 -1978335189（未找到匹配的包）",
            None,
            &["winget install --id OBSProject.OBSStudio -e", "未找到与输入条件匹配的程序包"],
            None,
        ));
        l.push(mk(
            "YunX 下载 电影级调色预设包.zip",
            "分片并发 + 断点续传 · 8 线程 · 2 个镜像",
            JobStatus::Paused,
            "进度已保留",
            Some(partial_file.clone()),
            &["下载地址: https://example.invalid/pack.zip", "开始下载", "正在暂停…（已下载部分会保留，可断点续传）", "[已暂停] 进度已保留"],
            prog(60_000_000, 100_000_000, ""),
        ));
        l.push(mk(
            "更新 藏器 v1.19.4",
            "Gitee Release 多线程下载 · 8 线程 · 藏器-Setup-1.19.4.exe",
            JobStatus::Done,
            "下载完成并已启动安装: 藏器-Setup-1.19.4.exe",
            Some(done_file),
            &["下载地址: https://gitee.com/...", "下载完成: 5.4 MB · 用时 1.2s", "启动安装程序"],
            prog(5_640_000, 5_640_000, ""),
        ));
        l.push(mk(
            "安装 FFmpeg",
            "winget install --id Gyan.FFmpeg -e --accept-package-agreements --accept-source-agreements --disable-interactivity",
            JobStatus::Running,
            "",
            None,
            &["正在尝试更新源…", "已找到 FFmpeg [Gyan.FFmpeg] 版本 7.1.1", "正在下载 https://github.com/GyanD/codexffmpeg/releases/download/7.1.1/ffmpeg-7.1.1-essentials_build.zip (23%)"],
            None,
        ));
        l.push(mk(
            "下载 LocalSend-2.1.0-windows-x86-64.exe",
            "GitHub 多线程下载 · 8 线程 · 3 个镜像",
            JobStatus::Running,
            "",
            Some(partial_file.clone()),
            &["查询最新 release: localsend/localsend", "找到资产: LocalSend-2.1.0-windows-x86-64.exe (48.2 MB)", "保存到: 下载目录", "开始下载"],
            prog(21_000_000, 48_200_000, ""),
        ));
    }

    fn worker_loop(&self) {
        loop {
            let job = {
                let mut q = self.queue.lock().unwrap();
                loop {
                    if let Some(j) = q.pop_front() {
                        break j;
                    }
                    q = self.cv.wait(q).unwrap();
                }
            };
            // 并发闸门
            loop {
                let cur = self.active.load(Ordering::SeqCst);
                let limit = self.concurrency.load(Ordering::SeqCst).max(1);
                if cur < limit {
                    if self
                        .active
                        .compare_exchange(cur, cur + 1, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
                    {
                        break;
                    }
                } else {
                    thread::sleep(Duration::from_millis(80));
                }
            }
            self.run_job(&job);
            self.active.fetch_sub(1, Ordering::SeqCst);
            // 唤醒可能在等闸门的其它 worker
            let _g = self.queue.lock().unwrap();
            self.cv.notify_all();
        }
    }

    fn run_job(&self, job: &Arc<Job>) {
        // 同一任务同一时间只允许一个 worker 执行
        if job.exec.swap(true, Ordering::SeqCst) {
            return;
        }
        let _exec_guard = ExecGuard(&job.exec);
        if job.cancel.load(Ordering::SeqCst) {
            return;
        }
        *job.status.lock().unwrap() = JobStatus::Running;
        if let Ok(mut g) = job.started.lock() {
            *g = Some(Instant::now());
        }
        if let Ok(mut g) = job.ended.lock() {
            *g = None;
        }
        job.log("开始执行");
        // 克隆而不是 take：保留任务内容，暂停 / 失败 / 取消后可再次「开始」
        let payload = job.payload.lock().unwrap().clone();
        let result: Result<String, String> = match payload {
            Some(Payload::Winget { args }) => run_winget(job, &args),
            Some(Payload::Cmd { line }) => run_cmd(job, &line),
            Some(Payload::Env { items, only }) => {
                let (fixed, logs) = state::apply_env(&items, only.as_ref());
                for l in &logs {
                    job.log(l);
                }
                if fixed == 0 && logs.iter().any(|l| l.contains("失败")) {
                    Err("部分写入失败，详见日志".into())
                } else if fixed == 0 {
                    Ok("环境变量已是最新，无需修改".into())
                } else {
                    Ok(format!("已修复 {} 处", fixed))
                }
            }
            Some(Payload::GhDownload { github, pattern, mirrors, auto_mirror, threads, opts }) => {
                run_gh_download(job, &github, &pattern, &mirrors, auto_mirror, threads, &opts)
            }
            Some(Payload::OpenUrl { url }) => {
                if crate::util::open_url(&url) {
                    Ok("已在浏览器打开".into())
                } else {
                    Err("无法打开链接".into())
                }
            }
            Some(Payload::UrlDownload { url, name, threads, mirrors, auto_mirror, download_only, opts }) => {
                run_url_download(job, &url, &name, threads, &mirrors, auto_mirror, download_only, &opts)
            }
            Some(Payload::YunxDownload { name, url, threads, mirrors, auto_mirror, headers, auto_open, opts }) => {
                run_yunx_download(job, &name, &url, threads, &mirrors, auto_mirror, &headers, auto_open, &opts)
            }
            Some(Payload::HlsDownload { name, url, headers, opts }) => {
                run_hls_download(job, &name, &url, &headers, &opts)
            }
            None => Err("任务内容为空".into()),
        };
        let was_paused = job.paused.load(Ordering::SeqCst);
        let was_cancelled = job.cancel.load(Ordering::SeqCst) || was_paused;
        let (st, summ) = if was_paused {
            // 暂停：保留已下载的进度（.shxmeta），点击「继续」接着下
            let s = if job.is_download() { "进度已保留" } else { "" };
            let s = s.to_string();
            (JobStatus::Paused, s)
        } else {
            match result {
                Ok(s) => (if was_cancelled { JobStatus::Cancelled } else { JobStatus::Done }, s),
                Err(e) => (if was_cancelled { JobStatus::Cancelled } else { JobStatus::Failed }, e),
            }
        };
        *job.summary.lock().unwrap() = summ.clone();
        *job.status.lock().unwrap() = st;
        if st != JobStatus::Paused {
            *job.finished.lock().unwrap() = Some(now_hm());
            if let Ok(mut g) = job.ended.lock() {
                *g = Some(Instant::now());
            }
        }
        job.log(format!("[{}] {}", st.label(), summ));
        if st != JobStatus::Paused {
            self.rescan.store(true, Ordering::Relaxed);
        }
        let outcome = match st {
            JobStatus::Done => JobOutcome::Done,
            JobStatus::Paused => JobOutcome::Paused,
            _ => JobOutcome::Failed,
        };
        self.push_event(job.id, outcome);
    }
}

/// 断点续传的进度文件路径（与 yunx::meta_path 保持一致）
fn meta_path_of(dest: &Path) -> PathBuf {
    PathBuf::from(format!("{}.shxmeta", dest.display()))
}

/// 读取子进程输出并逐行写入任务日志，同时支持取消
fn pump_reader<R: Read + Send + 'static>(mut r: R, job: Arc<Job>) {
    thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            match r.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    for &b in &buf[..n] {
                        if b == b'\n' || b == b'\r' {
                            if !pending.is_empty() {
                                let s = String::from_utf8_lossy(&pending).to_string();
                                pending.clear();
                                job.log(s);
                            }
                        } else {
                            pending.push(b);
                        }
                    }
                    if pending.len() > 2048 {
                        let s = String::from_utf8_lossy(&pending).to_string();
                        pending.clear();
                        job.log(s);
                    }
                }
                Err(_) => break,
            }
        }
        if !pending.is_empty() {
            job.log(String::from_utf8_lossy(&pending).to_string());
        }
    });
}

fn wait_child(job: &Arc<Job>, child: &mut std::process::Child) -> Result<i32, String> {
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Ok(st.code().unwrap_or(-1)),
            Ok(None) => {
                if job.cancel.load(Ordering::Relaxed) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("已取消".into());
                }
                thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(format!("等待进程失败: {}", e)),
        }
    }
}

fn run_winget(job: &Arc<Job>, args: &[String]) -> Result<String, String> {
    job.log(format!("winget {}", args.join(" ")));
    let mut cmd = Command::new("winget");
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd.spawn().map_err(|e| format!("无法启动 winget: {}", e))?;
    if let Some(o) = child.stdout.take() {
        pump_reader(o, job.clone());
    }
    if let Some(e) = child.stderr.take() {
        pump_reader(e, job.clone());
    }
    let code = wait_child(job, &mut child)?;
    thread::sleep(Duration::from_millis(150));
    if code == 0 {
        Ok("成功".into())
    } else {
        // winget 常见码说明
        let hint = match code {
            -1978335189 => "未找到匹配的包",
            -1978335135 => "已是最新版本/没有可用更新",
            -1978334969 => "需要管理员权限或安装被阻止",
            _ => "",
        };
        let tail = job
            .logs
            .lock()
            .ok()
            .and_then(|g| g.iter().rev().take(4).cloned().collect::<Vec<_>>().last().cloned())
            .unwrap_or_default();
        Err(if hint.is_empty() {
            format!("winget 退出码 {}", code)
        } else {
            format!("winget 退出码 {}（{}）", code, hint)
        })
    }
}

fn run_cmd(job: &Arc<Job>, line: &str) -> Result<String, String> {
    job.log(format!("cmd /C {}", line));
    let mut cmd = Command::new("cmd");
    cmd.args(["/C", line])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd.spawn().map_err(|e| format!("无法启动 cmd: {}", e))?;
    if let Some(o) = child.stdout.take() {
        pump_reader(o, job.clone());
    }
    if let Some(e) = child.stderr.take() {
        pump_reader(e, job.clone());
    }
    let code = wait_child(job, &mut child)?;
    thread::sleep(Duration::from_millis(120));
    if code == 0 {
        Ok("成功".into())
    } else {
        Err(format!("命令退出码 {}", code))
    }
}

fn run_gh_download(
    job: &Arc<Job>,
    github: &str,
    pattern: &str,
    mirrors: &[String],
    auto_mirror: bool,
    threads: usize,
    opts: &DownloadOpts,
) -> Result<String, String> {
    let agent = download::new_agent();
    if let Some(p) = &job.progress {
        p.set_msg("正在查询 GitHub 最新 Release…");
    }
    job.log(format!("查询最新 release: {}", github));
    let asset = download::gh_latest_asset(&agent, github, pattern)?;
    job.log(format!(
        "找到资产: {} ({}) 版本 {}",
        asset.name,
        fmt_bytes(asset.size),
        if asset.tag.is_empty() { "-" } else { &asset.tag }
    ));
    let cands = download::candidates_for(&asset.url, mirrors);
    let ordered = if auto_mirror && cands.len() > 1 {
        if let Some(p) = &job.progress {
            p.set_msg("正在并发测速候选通道…");
        }
        job.log(format!("共 {} 个候选通道，正在并发测速…", cands.len()));
        let o = download::order_candidates(&agent, cands);
        job.log(format!("测速结果（按速度排序）:\n  {}", o.join("\n  ")));
        o
    } else {
        job.log(format!("使用 {} 个候选通道: {}", cands.len(), cands.join(", ")));
        cands
    };
    let dir = crate::util::download_root();
    let dest = dir.join(&asset.name);
    job.set_out_path(&dest);
    job.log(format!(
        "保存到: {} · {} 线程 · 失败重试 {} 次{}",
        dest.display(),
        threads.clamp(1, 32),
        opts.retry_count.min(10),
        if opts.speed_limit_bps > 0 { format!(" · 限速 {}", fmt_speed(opts.speed_limit_bps as f64)) } else { String::new() }
    ));
    let prog = job
        .progress
        .clone()
        .unwrap_or_else(DlProgress::new);
    if prog.total.load(Ordering::Relaxed) == 0 {
        prog.total.store(asset.size, Ordering::Relaxed);
    }
    crate::yunx::download_resume_opts(&agent, &ordered, &dest, threads.clamp(1, 32), &prog, &job.cancel, &[], opts)?;
    let el = prog.elapsed().as_secs_f64().max(0.001);
    let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(asset.size);
    let avg = size as f64 / el;
    job.log(format!(
        "下载完成: {} · 用时 {:.1}s · 平均 {}（分片断点续传）",
        fmt_bytes(size),
        el,
        fmt_speed(avg)
    ));
    let lower = asset.name.to_lowercase();
    if lower.ends_with(".exe") || lower.ends_with(".msi") {
        job.log("启动安装程序（如弹出 UAC 请确认）…");
        match open::that(&dest) {
            Ok(_) => Ok(format!("下载完成并已启动安装: {}", asset.name)),
            Err(e) => Err(format!("下载完成，但启动安装失败: {}", e)),
        }
    } else {
        let _ = open::that(&dir);
        Ok(format!("下载完成并已打开所在文件夹: {}", dest.display()))
    }
}

/// 直链多线程下载（Gitee Release 资产 / Komi Store GitHub 资产）：预检是否为网页 → 镜像加速 → 分块下载 → 启动安装
fn run_url_download(
    job: &Arc<Job>,
    url: &str,
    name: &str,
    threads: usize,
    mirrors: &[String],
    auto_mirror: bool,
    download_only: bool,
    opts: &DownloadOpts,
) -> Result<String, String> {
    let agent = download::new_agent();
    if let Some(p) = &job.progress {
        p.set_msg("正在连接下载源…");
    }
    job.log(format!("下载地址: {}", url));
    match agent.get(url).set("Range", "bytes=0-0").call() {
        Ok(resp) => {
            let ct = resp.header("content-type").unwrap_or("").to_lowercase();
            if ct.contains("text/html") {
                return Err(
                    "下载源返回了网页而不是文件（私有仓库的 Release 资产需要登录）——请在浏览器打开发布页下载，或把仓库设为公开 / 在设置填写 Gitee 令牌"
                        .into(),
                );
            }
        }
        Err(ureq::Error::Status(404, _)) => return Err("下载地址返回 404，该资产可能已被删除".into()),
        Err(ureq::Error::Status(code, _)) => return Err(format!("下载源返回 HTTP {}", code)),
        Err(e) => job.log(format!("预检失败（继续尝试下载）: {}", e)),
    }
    let fname = if name.trim().is_empty() {
        download::file_name_of(url)
    } else {
        name.trim().to_string()
    };
    let dir = crate::util::download_root();
    let dest = dir.join(&fname);
    job.set_out_path(&dest);
    job.log(format!(
        "保存到: {} · {} 线程 · 失败重试 {} 次{}",
        dest.display(),
        threads.clamp(1, 32),
        opts.retry_count.min(10),
        if opts.speed_limit_bps > 0 { format!(" · 限速 {}", fmt_speed(opts.speed_limit_bps as f64)) } else { String::new() }
    ));
    let cands = download::candidates_for(url, mirrors);
    let ordered = if auto_mirror && cands.len() > 1 {
        if let Some(p) = &job.progress {
            p.set_msg("正在并发测速候选通道…");
        }
        job.log(format!("共 {} 个候选通道，正在并发测速…", cands.len()));
        let o = download::order_candidates(&agent, cands);
        job.log(format!("测速结果（按速度排序）:\n  {}", o.join("\n  ")));
        o
    } else {
        cands
    };
    job.log(format!("候选通道 {} 个: {}", ordered.len(), ordered.join(", ")));
    let prog = job.progress.clone().unwrap_or_else(DlProgress::new);
    crate::yunx::download_resume_opts(&agent, &ordered, &dest, threads.clamp(1, 32), &prog, &job.cancel, &[], opts)?;
    let el = prog.elapsed().as_secs_f64().max(0.001);
    let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    job.log(format!("下载完成: {} · 用时 {:.1}s · 平均 {}", fmt_bytes(size), el, fmt_speed(size as f64 / el)));
    if download_only {
        job.log("仅下载模式：已保存文件，不自动运行安装程序");
        let _ = open::that(&dir);
        return Ok(format!("下载完成: {}（{}）", fname, dest.display()));
    }
    let lower = fname.to_lowercase();
    if lower.ends_with(".exe") || lower.ends_with(".msi") {
        job.log("启动安装程序（如弹出 UAC 请确认）…");
        match open::that(&dest) {
            Ok(_) => Ok(format!("下载完成并已启动安装: {}", fname)),
            Err(e) => Err(format!("下载完成，但启动安装失败: {}", e)),
        }
    } else {
        let _ = open::that(&dir);
        Ok(format!("下载完成并已打开所在文件夹: {}", dest.display()))
    }
}

/// 内嵌 YunX 下载：分片并发 + 断点续传（保存到 <下载根目录>\SoftwareHub\YunX）
fn run_yunx_download(
    job: &Arc<Job>,
    name: &str,
    url: &str,
    threads: usize,
    mirrors: &[String],
    auto_mirror: bool,
    headers: &[(String, String)],
    auto_open: bool,
    opts: &DownloadOpts,
) -> Result<String, String> {
    let agent = download::new_agent();
    if let Some(p) = &job.progress {
        p.set_msg("正在连接下载源…");
    }
    job.log(format!("下载地址: {}", url));
    match download::get_with(&agent, url, headers).set("Range", "bytes=0-0").call() {
        Ok(resp) => {
            let ct = resp.header("content-type").unwrap_or("").to_lowercase();
            if ct.contains("text/html") {
                return Err("下载源返回了网页而不是文件（可能是分享页 / 需要登录）".into());
            }
        }
        Err(ureq::Error::Status(404, _)) => return Err("下载地址返回 404".into()),
        Err(ureq::Error::Status(code, _)) => return Err(format!("下载源返回 HTTP {}", code)),
        Err(e) => job.log(format!("预检失败（继续尝试下载）: {}", e)),
    }
    let fname = if name.trim().is_empty() {
        download::file_name_of(url)
    } else {
        name.trim().to_string()
    };
    let dir = crate::yunx::yunx_dir();
    let dest = dir.join(&fname);
    // 文件夹下载时 name 是带子目录的相对路径（如「资料/第1章/a.pdf」），先把父目录建好
    if let Some(par) = dest.parent() {
        let _ = std::fs::create_dir_all(par);
    }
    job.set_out_path(&dest);
    job.log(format!(
        "保存到: {} · {} 线程 · 失败重试 {} 次{}",
        dest.display(),
        threads.clamp(1, 32),
        opts.retry_count.min(10),
        if opts.speed_limit_bps > 0 { format!(" · 限速 {}", fmt_speed(opts.speed_limit_bps as f64)) } else { String::new() }
    ));
    let cands = download::candidates_for(url, mirrors);
    let ordered = if auto_mirror && cands.len() > 1 {
        if let Some(p) = &job.progress {
            p.set_msg("正在并发测速候选通道…");
        }
        let o = download::order_candidates(&agent, cands);
        job.log(format!("测速排序后的通道: {}", o.join(" | ")));
        o
    } else {
        cands
    };
    let prog = job.progress.clone().unwrap_or_else(DlProgress::new);
    crate::yunx::download_resume_opts(&agent, &ordered, &dest, threads.clamp(1, 32), &prog, &job.cancel, headers, opts)?;
    let el = prog.elapsed().as_secs_f64().max(0.001);
    let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    job.log(format!(
        "下载完成: {} · 用时 {:.1}s · 平均 {}（支持断点续传）",
        fmt_bytes(size),
        el,
        fmt_speed(size as f64 / el)
    ));
    if auto_open {
        // 平铺文件打开 YunX 目录；带子目录的打开所在文件夹
        let open_what = dest
            .parent()
            .filter(|par| *par != dir.as_path())
            .map(|par| par.to_path_buf())
            .unwrap_or_else(|| dir.clone());
        let _ = open::that(&open_what);
    }
    Ok(format!("下载完成: {}（{}）", fname, dest.display()))
}

fn run_hls_download(
    job: &Arc<Job>,
    name: &str,
    url: &str,
    headers: &[(String, String)],
    opts: &DownloadOpts,
) -> Result<String, String> {
    let fname = if name.trim().is_empty() {
        "video.ts".to_string()
    } else {
        name.trim().to_string()
    };
    let dir = crate::yunx::yunx_dir();
    let dest = dir.join(&fname);
    job.set_out_path(&dest);
    job.log(format!("HLS 播放列表: {}", url));
    job.log(format!("保存到: {}", dest.display()));
    let prog = job.progress.clone().unwrap_or_else(DlProgress::new);
    crate::video::download_hls(url, headers, &dest, &prog, &job.cancel, opts)?;
    let el = prog.elapsed().as_secs_f64().max(0.001);
    let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    job.log(format!(
        "HLS 合并完成: {} · 用时 {:.1}s · 平均 {}",
        fmt_bytes(size),
        el,
        fmt_speed(size as f64 / el)
    ));
    let _ = open::that(&dir);
    Ok(format!("下载完成: {}（{}）", fname, dest.display()))
}