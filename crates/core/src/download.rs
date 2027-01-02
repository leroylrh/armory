use crate::util::{fmt_bytes, fmt_speed};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const CHUNK_RETRIES: u32 = 4;
/// 每个线程计划的分块数（块数多于线程数 → 弹性调度、慢块不会拖累整体）
pub const PLAN_CHUNKS: usize = 8;
pub const MIN_CHUNK: u64 = 256 * 1024;
pub const MAX_CHUNKS: usize = 128;
pub const READ_BUF: usize = 64 * 1024;
/// 镜像测速用的探测文件（ripgrep release，体积小且长期稳定）
pub const TEST_URL: &str =
    "https://github.com/BurntSushi/ripgrep/releases/download/14.1.1/ripgrep-14.1.1-x86_64-pc-windows-msvc.zip";

pub fn new_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(25))
        .timeout_write(Duration::from_secs(25))
        .user_agent("SoftwareHub/1.0 (Windows)")
        .build()
}

// ----------------------------------------------------------------------------
// 进度
// ----------------------------------------------------------------------------
pub struct DlProgress {
    pub total: AtomicU64,
    pub done: AtomicU64,
    /// 计时起点（Mutex 以便暂停后继续时重置，速度按本次运行时长计算）
    start: Mutex<Instant>,
    /// 最近 3 秒的 (采样时刻, 已完成字节) 滑动窗口，用于显示实时速度（参考 YunX / Mister Downloader）
    samples: Mutex<VecDeque<(Instant, u64)>>,
    pub msg: Mutex<String>,
    /// DASH 分轨合轨阶段：任务已下载完两轨，正在重封装（界面显示「合并中 n%」）
    pub merging: AtomicBool,
    pub merge_percent: AtomicU64,
}

impl DlProgress {
    pub fn new() -> Arc<Self> {
        let now = Instant::now();
        Arc::new(DlProgress {
            total: AtomicU64::new(0),
            done: AtomicU64::new(0),
            start: Mutex::new(now),
            samples: Mutex::new(VecDeque::from([(now, 0u64)])),
            msg: Mutex::new(String::new()),
            merging: AtomicBool::new(false),
            merge_percent: AtomicU64::new(0),
        })
    }
    pub fn set_merging(&self, on: bool) {
        self.merging.store(on, Ordering::Relaxed);
        if !on {
            self.merge_percent.store(0, Ordering::Relaxed);
        }
    }
    pub fn is_merging(&self) -> bool {
        self.merging.load(Ordering::Relaxed)
    }
    pub fn set_merge_percent(&self, pct: u64) {
        self.merge_percent.store(pct.min(100), Ordering::Relaxed);
    }
    pub fn merge_pct(&self) -> u64 {
        self.merge_percent.load(Ordering::Relaxed).min(100)
    }
    /// 暂停后继续执行前清空上一轮的进度 / 速度计时（下载器会从断点重新填充 done/total）
    pub fn reset(&self) {
        self.total.store(0, Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
        let now = Instant::now();
        if let Ok(mut g) = self.start.lock() {
            *g = now;
        }
        if let Ok(mut q) = self.samples.lock() {
            q.clear();
            q.push_back((now, 0));
        }
        if let Ok(mut g) = self.msg.lock() {
            g.clear();
        }
        self.merging.store(false, Ordering::Relaxed);
        self.merge_percent.store(0, Ordering::Relaxed);
    }
    /// 本轮已用时长
    pub fn elapsed(&self) -> Duration {
        self.start.lock().map(|g| g.elapsed()).unwrap_or_default()
    }
    pub fn set_msg(&self, s: &str) {
        if let Ok(mut g) = self.msg.lock() {
            *g = s.to_string();
        }
    }
    pub fn msg(&self) -> String {
        self.msg.lock().map(|g| g.clone()).unwrap_or_default()
    }
    pub fn fraction(&self) -> f32 {
        let t = self.total.load(Ordering::Relaxed);
        if t == 0 {
            0.0
        } else {
            (self.done.load(Ordering::Relaxed) as f64 / t as f64).clamp(0.0, 1.0) as f32
        }
    }
    /// 整数百分比（0–100），总大小未知时返回 0
    pub fn percent(&self) -> u64 {
        let t = self.total.load(Ordering::Relaxed);
        if t == 0 {
            0
        } else {
            ((self.done.load(Ordering::Relaxed).min(t) as f64 / t as f64) * 100.0).floor().min(100.0) as u64
        }
    }
    /// 实时速度（最近约 3 秒滑动窗口；刚开始不足一个采样周期时退回平均速度）
    pub fn speed(&self) -> f64 {
        let now = Instant::now();
        let done = self.done.load(Ordering::Relaxed);
        if let Ok(mut q) = self.samples.lock() {
            let refresh = q
                .back()
                .map(|&(t, _)| now.duration_since(t) >= Duration::from_millis(180))
                .unwrap_or(true);
            if refresh {
                q.push_back((now, done));
            }
            while q.len() > 2 && now.duration_since(q[0].0) > Duration::from_secs(3) {
                q.pop_front();
            }
            if let (Some(&(t0, d0)), Some(&(t1, d1))) = (q.front(), q.back()) {
                let dt = t1.duration_since(t0).as_secs_f64();
                if dt >= 0.32 {
                    return (d1.saturating_sub(d0) as f64 / dt).max(0.0);
                }
            }
        }
        let el = self.elapsed().as_secs_f64().max(0.05);
        done as f64 / el
    }
    /// 预计剩余秒数；总大小未知或速度过低时返回 None
    pub fn eta_secs(&self) -> Option<u64> {
        let t = self.total.load(Ordering::Relaxed);
        let d = self.done.load(Ordering::Relaxed);
        if t == 0 {
            return None;
        }
        if d >= t {
            return Some(0);
        }
        let sp = self.speed();
        if sp < 1.0 {
            return None;
        }
        Some((((t - d) as f64 / sp).ceil() as u64).min(359_999))
    }
    pub fn line(&self) -> String {
        let d = self.done.load(Ordering::Relaxed);
        let t = self.total.load(Ordering::Relaxed);
        if t == 0 {
            fmt_bytes(d)
        } else {
            format!("{} / {} · {}", fmt_bytes(d), fmt_bytes(t), fmt_speed(self.speed()))
        }
    }
}

// ----------------------------------------------------------------------------
// 镜像 / GitHub 加速
// ----------------------------------------------------------------------------
fn is_github_file_url(u: &str) -> bool {
    let l = u.to_lowercase();
    (l.starts_with("https://github.com/") || l.starts_with("http://github.com/") || l.starts_with("https://raw.githubusercontent.com/"))
        && (l.contains("/releases/download/") || l.contains("raw.githubusercontent.com") || l.contains("/archive/") || l.contains("/releases/latest/download/"))
}

/// 为一个 URL 生成候选下载通道：镜像在前（若有），直连兜底
pub fn candidates_for(url: &str, mirrors: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    if !mirrors.is_empty() && is_github_file_url(url) {
        for m in mirrors {
            let p = m.trim();
            if p.is_empty() {
                continue;
            }
            let prefix = if p.ends_with('/') { p.to_string() } else { format!("{}/", p) };
            out.push(format!("{}{}", prefix, url));
        }
    }
    out.push(url.to_string());
    out
}

#[derive(Clone, Debug)]
pub struct Probe {
    pub label: String,
    pub url: String,
    pub ok: bool,
    pub ms: u128,
    pub bps: f64,
    pub err: String,
}

fn probe_one(agent: &ureq::Agent, label: String, url: String) -> Probe {
    let t0 = Instant::now();
    match agent.get(&url).set("Range", "bytes=0-262143").call() {
        Ok(resp) => {
            let mut buf = Vec::with_capacity(262144);
            let n = resp.into_reader().take(262144).read_to_end(&mut buf).unwrap_or(0);
            let ms = t0.elapsed().as_millis();
            if n == 0 {
                return Probe { label, url, ok: false, ms, bps: 0.0, err: "空响应".into() };
            }
            let secs = t0.elapsed().as_secs_f64().max(0.001);
            Probe { label, url, ok: true, ms, bps: n as f64 / secs, err: String::new() }
        }
        Err(ureq::Error::Status(code, _)) if code == 416 => {
            // 文件比 Range 小：服务器可达，按耗时给一个保守速度
            Probe { label, url, ok: true, ms: t0.elapsed().as_millis(), bps: 1024.0, err: String::new() }
        }
        Err(e) => Probe {
            label,
            url,
            ok: false,
            ms: t0.elapsed().as_millis(),
            bps: 0.0,
            err: e.to_string(),
        },
    }
}

/// 并发探测所有镜像 + 直连，按速度降序（失败的排在最后）
pub fn probe_mirrors(mirrors: &[String]) -> Vec<Probe> {
    let agent = Arc::new(new_agent());
    let mut handles = Vec::new();
    for m in mirrors {
        let p = m.trim().trim_end_matches('/').to_string();
        if p.is_empty() {
            continue;
        }
        let agent = agent.clone();
        let url = format!("{}/{}", p, TEST_URL);
        let label = p.clone();
        handles.push(std::thread::spawn(move || probe_one(&agent, label, url)));
    }
    {
        let agent = agent.clone();
        handles.push(std::thread::spawn(move || {
            probe_one(&agent, "直连 github.com".into(), TEST_URL.to_string())
        }));
    }
    let mut res: Vec<Probe> = handles.into_iter().filter_map(|h| h.join().ok()).collect();
    res.sort_by(|a, b| match (a.ok, b.ok) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (true, true) => b.bps.partial_cmp(&a.bps).unwrap_or(std::cmp::Ordering::Equal),
        _ => a.ms.cmp(&b.ms),
    });
    res
}

/// 下载前对候选通道测速排序（并发探测，最多等 4.5s，超时的通道排在后面兜底）
pub fn order_candidates(agent: &ureq::Agent, cands: Vec<String>) -> Vec<String> {
    if cands.len() <= 1 {
        return cands;
    }
    let agent = Arc::new(agent.clone());
    let (tx, rx) = std::sync::mpsc::channel::<(usize, Probe)>();
    for (i, u) in cands.iter().cloned().enumerate() {
        let agent = agent.clone();
        let tx = tx.clone();
        std::thread::spawn(move || {
            let p = probe_one(&agent, String::new(), u);
            let _ = tx.send((i, p));
        });
    }
    drop(tx);
    let deadline = Instant::now() + Duration::from_millis(4500);
    let mut scored: Vec<(usize, bool, f64, String)> = Vec::new();
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        match rx.recv_timeout(deadline - now) {
            Ok((i, p)) => scored.push((i, p.ok, p.bps, p.url)),
            Err(_) => break,
        }
    }
    let done: std::collections::HashSet<usize> = scored.iter().map(|s| s.0).collect();
    scored.sort_by(|a, b| match (a.1, b.1) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (true, true) => b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal),
        _ => a.0.cmp(&b.0),
    });
    let mut out: Vec<String> = scored.into_iter().map(|s| s.3).collect();
    for (i, u) in cands.iter().enumerate() {
        if !done.contains(&i) {
            out.push(u.clone());
        }
    }
    out
}

// ----------------------------------------------------------------------------
// 多线程分块下载（参考 YunX ChunkDownloader：Range 分块 + 并发 + 慢块抢占 + 重试 + 回退整文件）
// ----------------------------------------------------------------------------
fn filename_from_url(u: &str) -> String {
    let no_q = u.split('?').next().unwrap_or(u);
    let seg = no_q.rsplit('/').next().unwrap_or("download.bin");
    let clean: String = seg
        .chars()
        .map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    if clean.is_empty() {
        "download.bin".into()
    } else {
        clean
    }
}

pub fn file_name_of(url: &str) -> String {
    filename_from_url(url)
}

pub struct RangeInfo {
    pub total: u64,
    pub ranges: bool,
}

/// 构造带自定义请求头（Cookie / Referer / UA 等）的 GET 请求
pub fn get_with(agent: &ureq::Agent, url: &str, headers: &[(String, String)]) -> ureq::Request {
    let mut r = agent.get(url);
    for (k, v) in headers {
        if !k.is_empty() && !v.is_empty() {
            r = r.set(k, v);
        }
    }
    r
}

pub fn probe_size(agent: &ureq::Agent, url: &str, headers: &[(String, String)]) -> Result<RangeInfo, String> {
    match get_with(agent, url, headers).set("Range", "bytes=0-0").call() {
        Ok(resp) => {
            let status = resp.status();
            if status == 206 {
                let cr = resp.header("content-range").unwrap_or("").to_string();
                let total = cr
                    .rsplit('/')
                    .next()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                if total > 0 {
                    return Ok(RangeInfo { total, ranges: true });
                }
                Err("无法解析 Content-Range".into())
            } else {
                let total = resp
                    .header("content-length")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                Ok(RangeInfo { total, ranges: false })
            }
        }
        Err(ureq::Error::Status(code, _)) => Err(format!("HTTP {}", code)),
        Err(e) => Err(e.to_string()),
    }
}

/// 指定偏移写入（Windows: `seek_write`，Unix/Android: `write_at`）
#[cfg(windows)]
fn write_at_offset(file: &File, buf: &[u8], offset: u64) -> std::io::Result<usize> {
    use std::os::windows::fs::FileExt;
    file.seek_write(buf, offset)
}

#[cfg(unix)]
fn write_at_offset(file: &File, buf: &[u8], offset: u64) -> std::io::Result<usize> {
    use std::os::unix::fs::FileExt;
    file.write_at(buf, offset)
}

pub fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        let n = write_at_offset(file, buf, offset)?;
        if n == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::WriteZero, "seek_write 返回 0"));
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

pub fn ensure_parent(dest: &Path) -> Result<(), String> {
    if let Some(p) = dest.parent() {
        fs::create_dir_all(p).map_err(|e| format!("创建目录失败: {}", e))?;
    }
    Ok(())
}

fn single_stream(
    agent: &ureq::Agent,
    cands: &[String],
    dest: &Path,
    prog: &Arc<DlProgress>,
    cancel: &Arc<AtomicBool>,
    headers: &[(String, String)],
) -> Result<(), String> {
    ensure_parent(dest)?;
    let mut last_err = String::from("没有可用通道");
    for url in cands {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        match get_with(agent, url, headers).call() {
            Ok(resp) => {
                let cl = resp.header("content-length").and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
                prog.total.store(cl, Ordering::Relaxed);
                let mut f = File::create(dest).map_err(|e| format!("创建文件失败: {}", e))?;
                let mut r = resp.into_reader();
                let mut buf = vec![0u8; READ_BUF];
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        let _ = fs::remove_file(dest);
                        return Err("已取消".into());
                    }
                    let n = match r.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(e) => {
                            last_err = format!("读取失败: {}", e);
                            break;
                        }
                    };
                    if let Err(e) = f.write_all(&buf[..n]) {
                        return Err(format!("写入失败: {}", e));
                    }
                    prog.done.fetch_add(n as u64, Ordering::Relaxed);
                }
                let _ = f.flush();
                let _ = f.sync_all();
                if cl == 0 || prog.done.load(Ordering::Relaxed) >= cl {
                    return Ok(());
                }
                prog.done.store(0, Ordering::Relaxed);
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(last_err)
}

pub fn download_multithread(
    agent: &ureq::Agent,
    cands_in: &[String],
    dest: &Path,
    threads: usize,
    prog: &Arc<DlProgress>,
    cancel: &Arc<AtomicBool>,
    headers: &[(String, String)],
) -> Result<(), String> {
    if cands_in.is_empty() {
        return Err("没有下载地址".into());
    }
    // 1) 探测大小（依次尝试候选通道）
    let mut info: Option<RangeInfo> = None;
    let mut first_err = String::new();
    for u in cands_in {
        match probe_size(agent, u, headers) {
            Ok(i) => {
                info = Some(i);
                break;
            }
            Err(e) => first_err = e,
        }
    }
    let Some(info) = info else {
        return Err(format!("无法连接下载源: {}", first_err));
    };
    prog.total.store(info.total, Ordering::Relaxed);

    // 仅一个候选且支持分块时，把镜像放到后面做失败回退
    let cands: Vec<String> = cands_in.to_vec();
    let threads = threads.max(1);

    if !info.ranges || info.total < MIN_CHUNK * 2 || threads == 1 {
        return single_stream(agent, &cands, dest, prog, cancel, headers);
    }

    for attempt_round in 0..2 {
        let total = info.total;
        let mut chunk_size = (total / (threads as u64 * PLAN_CHUNKS as u64)).max(MIN_CHUNK).min(8 * 1024 * 1024);
        let mut n_chunks = ((total + chunk_size - 1) / chunk_size) as usize;
        if n_chunks > MAX_CHUNKS {
            n_chunks = MAX_CHUNKS;
            chunk_size = (total + n_chunks as u64 - 1) / n_chunks as u64;
        }
        ensure_parent(dest)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(dest)
            .map_err(|e| format!("创建文件失败: {}", e))?;
        file.set_len(total).map_err(|e| format!("预分配失败: {}", e))?;
        let file = Arc::new(file);
        prog.done.store(0, Ordering::Relaxed);

        let next = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let fail: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let mut handles = Vec::new();

        let hdrs: Vec<(String, String)> = headers.to_vec();
        for _ in 0..threads {
            let agent = agent.clone();
            let file = file.clone();
            let next = next.clone();
            let stop = stop.clone();
            let fail = fail.clone();
            let cands = cands.clone();
            let prog = prog.clone();
            let cancel = cancel.clone();
            let hdrs = hdrs.clone();
            handles.push(std::thread::spawn(move || {
                let nc = cands.len();
                loop {
                    if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    if idx >= n_chunks {
                        break;
                    }
                    let start = idx as u64 * chunk_size;
                    let end = ((idx as u64 + 1) * chunk_size - 1).min(total - 1);
                    let expect = end - start + 1;
                    let mut ok = false;
                    let mut last_err = String::from("未知错误");
                    for attempt in 0..CHUNK_RETRIES {
                        if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        // 慢块重调度：先换下一个通道，再回头重试主通道
                        let url = &cands[(attempt as usize) % nc];
                        let resp = get_with(&agent, url, &hdrs)
                            .set("Range", &format!("bytes={}-{}", start, end))
                            .call();
                        match resp {
                            Ok(r) if r.status() == 206 => {
                                let mut reader = r.into_reader();
                                let mut buf = vec![0u8; READ_BUF];
                                let mut pos = start;
                                let mut added: u64 = 0;
                                let mut good = true;
                                loop {
                                    if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                                        good = false;
                                        break;
                                    }
                                    if pos > end {
                                        break;
                                    }
                                    let want = ((end - pos + 1) as usize).min(buf.len());
                                    let n = match reader.read(&mut buf[..want]) {
                                        Ok(0) => break,
                                        Ok(n) => n,
                                        Err(e) => {
                                            last_err = format!("分块 #{} 读取中断: {}", idx, e);
                                            good = false;
                                            break;
                                        }
                                    };
                                    if let Err(e) = write_all_at(&file, &buf[..n], pos) {
                                        last_err = format!("写入失败: {}", e);
                                        good = false;
                                        break;
                                    }
                                    pos += n as u64;
                                    added += n as u64;
                                    prog.done.fetch_add(n as u64, Ordering::Relaxed);
                                }
                                if good && pos == end + 1 {
                                    ok = true;
                                    break;
                                }
                                // 回滚进度，换通道重试
                                prog.done.fetch_sub(added, Ordering::Relaxed);
                                if last_err.starts_with("写入失败") {
                                    break;
                                }
                                last_err = format!("分块 #{} 不完整 ({}/{})", idx, pos - start, expect);
                            }
                            Ok(r) => {
                                // 服务器忽略 Range（回 200）→ 放弃分块，回退整文件下载
                                if let Ok(mut g) = fail.lock() {
                                    *g = Some("__range_ignored__".into());
                                }
                                stop.store(true, Ordering::Relaxed);
                                break;
                            }
                            Err(e) => {
                                last_err = format!("分块 #{} 通道失败: {}", idx, e);
                            }
                        }
                        std::thread::sleep(Duration::from_millis(300 * (attempt as u64 + 1)));
                    }
                    if !ok && !stop.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
                        if let Ok(mut g) = fail.lock() {
                            if g.is_none() {
                                *g = Some(last_err.clone());
                            }
                        }
                        stop.store(true, Ordering::Relaxed);
                    }
                }
            }));
        }
        for h in handles {
            let _ = h.join();
        }

        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(dest);
            return Err("已取消".into());
        }
        let fmsg = fail.lock().ok().and_then(|g| g.clone());
        match fmsg {
            None => {
                let got = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
                if got == total {
                    return Ok(());
                }
                return Err(format!("文件大小校验失败: {}/{}", got, total));
            }
            Some(m) if m == "__range_ignored__" => {
                drop(file);
                if attempt_round == 0 {
                    prog.done.store(0, Ordering::Relaxed);
                    return single_stream(agent, &cands, dest, prog, cancel, headers);
                }
                return Err("分块与整文件下载均失败".into());
            }
            Some(m) => {
                drop(file);
                let _ = fs::remove_file(dest);
                return Err(m);
            }
        }
    }
    Err("下载失败".into())
}

// ----------------------------------------------------------------------------
// GitHub Release 资产查询
// ----------------------------------------------------------------------------
pub fn parse_repo(github_url: &str) -> Option<(String, String)> {
    let u = github_url.trim().trim_end_matches('/');
    let rest = u.strip_prefix("https://github.com/").or_else(|| u.strip_prefix("http://github.com/"))?;
    let mut it = rest.split('/');
    let owner = it.next()?.to_string();
    let repo = it.next()?.trim_end_matches(".git").to_string();
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    Some((owner, repo))
}

pub struct GhAsset {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub tag: String,
}

pub fn gh_latest_asset(agent: &ureq::Agent, github_url: &str, pattern: &str) -> Result<GhAsset, String> {
    let (owner, repo) = parse_repo(github_url).ok_or_else(|| "不是有效的 GitHub 仓库链接".to_string())?;
    let api = format!("https://api.github.com/repos/{}/{}/releases/latest", owner, repo);
    let api_res: Result<GhAsset, String> = (|| {
        let resp = agent
            .get(&api)
            .set("Accept", "application/vnd.github+json")
            .set("X-GitHub-Api-Version", "2022-11-28")
            .call()
            .map_err(|e| match e {
                ureq::Error::Status(code, _) => format!("GitHub API 返回 HTTP {}", code),
                other => format!("无法访问 GitHub API: {}", other),
            })?;
        let body = resp.into_string().map_err(|e| e.to_string())?;
        let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| format!("解析 release 失败: {}", e))?;
        let tag = v.get("tag_name").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let re = if pattern.is_empty() {
            None
        } else {
            regex::RegexBuilder::new(pattern).case_insensitive(true).build().ok()
        };
        let assets = v.get("assets").and_then(|a| a.as_array()).cloned().unwrap_or_default();
        for a in assets {
            let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let url = a.get("browser_download_url").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let size = a.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
            if name.is_empty() || url.is_empty() {
                continue;
            }
            let hit = match &re {
                Some(r) => r.is_match(&name),
                None => name.to_lowercase().contains("x64") || name.to_lowercase().contains("win"),
            };
            if hit {
                return Ok(GhAsset { name, url, size, tag: tag.clone() });
            }
        }
        Err(format!("最新 release（{}）里没有匹配的安装包资产", if tag.is_empty() { "未知版本" } else { &tag }))
    })();
    match api_res {
        Ok(a) => Ok(a),
        Err(api_err) => {
            // API 被限流 / 403 时的兜底：直接解析 releases 页面（expanded_assets）
            gh_latest_asset_html(agent, &owner, &repo, pattern).map_err(|e| format!("{}；页面兜底也失败: {}", api_err, e))
        }
    }
}

fn gh_latest_asset_html(agent: &ureq::Agent, owner: &str, repo: &str, pattern: &str) -> Result<GhAsset, String> {
    let latest = format!("https://github.com/{}/{}/releases/latest", owner, repo);
    let resp = agent.get(&latest).call().map_err(|e| format!("访问 releases/latest 失败: {}", e))?;
    let final_url = resp.get_url().to_string();
    let _ = resp.into_string();
    let tag = final_url
        .split("/releases/tag/")
        .nth(1)
        .map(|s| s.trim_end_matches('/').to_string())
        .ok_or_else(|| "无法解析 latest release tag".to_string())?;
    let assets_url = format!("https://github.com/{}/{}/releases/expanded_assets/{}", owner, repo, tag);
    let html = agent
        .get(&assets_url)
        .set("Accept", "text/html")
        .call()
        .map_err(|e| format!("获取资产列表失败: {}", e))?
        .into_string()
        .unwrap_or_default();
    let re = regex::Regex::new(r#"href="(/[^"\s]+/releases/download/[^"\s]+)""#).unwrap();
    let pre = if pattern.is_empty() {
        None
    } else {
        regex::RegexBuilder::new(pattern).case_insensitive(true).build().ok()
    };
    for cap in re.captures_iter(&html) {
        let href = cap[1].replace("&amp;", "&");
        let name = href.rsplit('/').next().unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        let hit = match &pre {
            Some(r) => r.is_match(&name),
            None => name.to_lowercase().contains("x64") || name.to_lowercase().contains("win"),
        };
        if hit {
            return Ok(GhAsset {
                name,
                url: format!("https://github.com{}", href),
                size: 0,
                tag,
            });
        }
    }
    Err(format!("最新 release（{}）里没有匹配的安装包资产", tag))
}