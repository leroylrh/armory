use crate::download::{self, DlProgress};
use crate::model::{DownloadOpts, EnvItem};
use crate::state;
use crate::util::{fmt_bytes, fmt_speed, now_hm, strip_ansi, CREATE_NO_WINDOW};
use std::collections::{HashSet, VecDeque};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobStatus {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn label(&self) -> &'static str {
        match self {
            JobStatus::Queued => "排队中",
            JobStatus::Running => "进行中",
            JobStatus::Done => "已完成",
            JobStatus::Failed => "失败",
            JobStatus::Cancelled => "已取消",
        }
    }
    pub fn is_finished(&self) -> bool {
        matches!(self, JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled)
    }
}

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
        opts: DownloadOpts,
    },
}

pub struct Job {
    pub id: u64,
    pub title: String,
    pub subtitle: String,
    pub status: Mutex<JobStatus>,
    pub logs: Mutex<VecDeque<String>>,
    pub progress: Option<Arc<DlProgress>>,
    pub cancel: Arc<AtomicBool>,
    payload: Mutex<Option<Payload>>,
    pub created: String,
    pub finished: Mutex<Option<String>>,
    pub summary: Mutex<String>,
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
}

pub struct Jobs {
    pub list: Mutex<Vec<Arc<Job>>>,
    queue: Mutex<VecDeque<Arc<Job>>>,
    cv: Condvar,
    pub concurrency: AtomicUsize,
    active: AtomicUsize,
    next_id: AtomicU64,
    /// 已结束任务事件（job id, 是否成功），由 UI 取走做 toast/刷新
    pub events: Mutex<VecDeque<(u64, bool)>>,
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
            payload: Mutex::new(Some(payload)),
            created: now_hm(),
            finished: Mutex::new(None),
            summary: Mutex::new(String::new()),
        });
        job.log(format!("任务已创建: {}", job.title));
        self.list.lock().unwrap().push(job.clone());
        self.queue.lock().unwrap().push_back(job.clone());
        self.cv.notify_all();
        job
    }

    pub fn cancel(&self, job: &Arc<Job>) {
        job.cancel.store(true, Ordering::Relaxed);
        let st = job.status();
        if st == JobStatus::Queued {
            if let Ok(mut q) = self.queue.lock() {
                q.retain(|j| j.id != job.id);
            }
            *job.status.lock().unwrap() = JobStatus::Cancelled;
            *job.finished.lock().unwrap() = Some(now_hm());
            job.log("已取消（尚未开始）");
            if let Ok(mut ev) = self.events.lock() {
                ev.push_back((job.id, false));
            }
        } else if st == JobStatus::Running {
            job.log("正在取消…");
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
        if job.cancel.load(Ordering::Relaxed) {
            return;
        }
        *job.status.lock().unwrap() = JobStatus::Running;
        job.log("开始执行");
        let payload = job.payload.lock().unwrap().take();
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
            Some(Payload::YunxDownload { name, url, threads, mirrors, auto_mirror, headers, opts }) => {
                run_yunx_download(job, &name, &url, threads, &mirrors, auto_mirror, &headers, &opts)
            }
            None => Err("任务内容为空".into()),
        };
        let was_cancelled = job.cancel.load(Ordering::Relaxed);
        let (st, summ) = match result {
            Ok(s) => (if was_cancelled { JobStatus::Cancelled } else { JobStatus::Done }, s),
            Err(e) => (if was_cancelled { JobStatus::Cancelled } else { JobStatus::Failed }, e),
        };
        *job.summary.lock().unwrap() = summ.clone();
        *job.status.lock().unwrap() = st;
        *job.finished.lock().unwrap() = Some(now_hm());
        job.log(format!("[{}] {}", st.label(), summ));
        self.rescan.store(true, Ordering::Relaxed);
        if let Ok(mut ev) = self.events.lock() {
            ev.push_back((job.id, st == JobStatus::Done));
        }
    }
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
    let el = prog.start.elapsed().as_secs_f64().max(0.001);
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
    let el = prog.start.elapsed().as_secs_f64().max(0.001);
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
    let el = prog.start.elapsed().as_secs_f64().max(0.001);
    let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    job.log(format!(
        "下载完成: {} · 用时 {:.1}s · 平均 {}（支持断点续传）",
        fmt_bytes(size),
        el,
        fmt_speed(size as f64 / el)
    ));
    let _ = open::that(&dir);
    Ok(format!("下载完成: {}（{}）", fname, dest.display()))
}