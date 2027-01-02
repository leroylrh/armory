//! 对齐 YunX 原版 `DownloadManager` / `ChunkDownloader` 的分片下载引擎：
//! - 任务池（70%）+ 弹性区（30%，IDM 式按字节顺序动态分块、速度自适应、尾部收缩）
//! - 全进程在飞连接上限（信号量）+ 错峰建连
//! - 看门狗慢连接抢占（远低于同伴的连接主动断开换新连接，从已收字节续传）
//! - 失败区间并发补下、Range 被忽略时回退整文件、全局令牌桶限速
//! - 单文件原地写入 + `<dest>.shxmeta` 记录计划与进度，断点续传无需分片合并

use crate::download::{self, DlProgress};
use crate::model::DownloadOpts;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

// ---- 原版常量（DownloadManager.kt） ----
const ELASTIC_MIN_BLOCK: u64 = 256 * 1024;
const ELASTIC_MAX_BLOCK: u64 = 4 * 1024 * 1024;
const ELASTIC_MIN_TAIL_BLOCK: u64 = 64 * 1024;
const ELASTIC_TARGET_SECONDS: u64 = 5;
const MAX_INFLIGHT_CHUNKS: usize = 512;
const RANGE_WORKERS_CAP: usize = 8;
const STAGGER_CAP: usize = 8;
const STAGGER_MS: u64 = 25;
const RANGE_IGNORED_TOLERANCE: u32 = 3;

const PREEMPT_TICK: Duration = Duration::from_secs(5);
const PREEMPT_MIN_BPS: u64 = 12 * 1024;
const PREEMPT_MIN_AGE: Duration = Duration::from_secs(15);
const PREEMPT_COOLDOWN: Duration = Duration::from_secs(10);
const PREEMPT_MIN_REMAIN: u64 = 128 * 1024;
const PREEMPT_MAX: u32 = 3;
const PREEMPT_PER_TICK: usize = 2;
const PREEMPT_ENDGAME_INFLIGHT: usize = 3;
const PREEMPT_ENDGAME_MIN_AGE: Duration = Duration::from_secs(3);

pub enum ElasticError {
    Cancelled,
    RangeIgnored,
    Failed(String),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct ResumeMeta {
    #[serde(default)]
    url: String,
    total: u64,
    chunk_size: u64,
    #[serde(default)]
    chunk_count: usize,
    #[serde(default)]
    main_pool_count: usize,
    #[serde(default)]
    main_done: Vec<u64>,
    /// 已完成的弹性区段（start, end 闭区间），按 start 排序
    #[serde(default)]
    seg_done: Vec<[u64; 2]>,
}

fn meta_path(dest: &Path) -> PathBuf {
    PathBuf::from(format!("{}.shxmeta", dest.display()))
}

// ---- 全进程在飞连接信号量 ----
struct InflightSem {
    used: Mutex<usize>,
    cv: Condvar,
}

static INFLIGHT_SEM: OnceLock<InflightSem> = OnceLock::new();

fn inflight_sem() -> &'static InflightSem {
    INFLIGHT_SEM.get_or_init(|| InflightSem {
        used: Mutex::new(0),
        cv: Condvar::new(),
    })
}

struct InflightGuard;

impl Drop for InflightGuard {
    fn drop(&mut self) {
        let sem = inflight_sem();
        if let Ok(mut g) = sem.used.lock() {
            *g = g.saturating_sub(1);
            sem.cv.notify_one();
        }
    }
}

fn acquire_inflight(cancel: &AtomicBool, fallback: &AtomicBool) -> Option<InflightGuard> {
    let sem = inflight_sem();
    let mut g = sem.used.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if cancel.load(Ordering::Relaxed) || fallback.load(Ordering::Relaxed) {
            return None;
        }
        if *g < MAX_INFLIGHT_CHUNKS {
            *g += 1;
            return Some(InflightGuard);
        }
        let (ng, _) = sem
            .cv
            .wait_timeout(g, Duration::from_millis(100))
            .unwrap_or_else(|e| e.into_inner());
        g = ng;
    }
}

// ---- 全进程共享限速器（对齐原版 SpeedLimiter：所有任务合计限速） ----
struct GlobalRate {
    bps: u64,
    start: Instant,
    sent: u64,
}

static GLOBAL_RATE: OnceLock<Mutex<GlobalRate>> = OnceLock::new();

fn throttle_global(bps: u64, n: u64, cancel: &AtomicBool, fallback: &AtomicBool) {
    if bps == 0 || n == 0 {
        return;
    }
    let slot = GLOBAL_RATE.get_or_init(|| {
        Mutex::new(GlobalRate {
            bps: 0,
            start: Instant::now(),
            sent: 0,
        })
    });
    let wait = {
        let mut g = slot.lock().unwrap_or_else(|e| e.into_inner());
        if g.bps != bps {
            g.bps = bps;
            g.start = Instant::now();
            g.sent = 0;
        }
        g.sent = g.sent.saturating_add(n);
        let target = Duration::from_secs_f64(g.sent as f64 / bps as f64);
        let el = g.start.elapsed();
        if target > el {
            target - el
        } else {
            Duration::ZERO
        }
    };
    let mut left = wait;
    while left > Duration::ZERO {
        if cancel.load(Ordering::Relaxed) || fallback.load(Ordering::Relaxed) {
            return;
        }
        let step = left.min(Duration::from_millis(80));
        std::thread::sleep(step);
        left = left.saturating_sub(step);
    }
}

// ---- 弹性区动态分片分配器（IDM 式，直接对应原版 ElasticAllocator） ----
struct ElasticAllocator {
    inner: Mutex<ElasticInner>,
    total: u64,
    workers: usize,
    chunk_size: u64,
}

struct ElasticInner {
    next: u64,
    recent_speed_bps: u64,
}

impl ElasticAllocator {
    fn new(total: u64, elastic_start: u64, workers: usize, chunk_size: u64) -> Self {
        ElasticAllocator {
            inner: Mutex::new(ElasticInner {
                next: elastic_start,
                recent_speed_bps: 0,
            }),
            total,
            workers: workers.max(1),
            chunk_size,
        }
    }

    fn take(&self) -> Option<(u64, u64)> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.next >= self.total {
            return None;
        }
        let remaining = self.total - g.next;
        let base = Self::base_block_size(g.recent_speed_bps, self.workers, self.chunk_size);
        let w = self.workers as u64;
        let block = if remaining <= w * base {
            (remaining / w).clamp(ELASTIC_MIN_TAIL_BLOCK, base)
        } else {
            base
        };
        let s = g.next;
        let e = (s + block - 1).min(self.total - 1);
        g.next = e + 1;
        Some((s, e))
    }

    fn base_block_size(recent_speed_bps: u64, workers: usize, chunk_size: u64) -> u64 {
        let w = workers.max(1) as u64;
        let per_worker = recent_speed_bps / w;
        if per_worker == 0 {
            chunk_size.clamp(ELASTIC_MIN_BLOCK, ELASTIC_MAX_BLOCK)
        } else {
            (per_worker.saturating_mul(ELASTIC_TARGET_SECONDS))
                .clamp(ELASTIC_MIN_BLOCK, ELASTIC_MAX_BLOCK)
        }
    }

    fn set_speed(&self, bps: u64) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.recent_speed_bps = bps;
    }

    fn skip_to(&self, start: u64) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if start > g.next {
            g.next = start;
        }
    }
}

fn chunk_count_for(total: u64, threads: usize) -> usize {
    if total == 0 {
        return 1;
    }
    let by_size: usize = if total < 5 * 1024 * 1024 {
        1
    } else if total < 50 * 1024 * 1024 {
        8
    } else if total < 500 * 1024 * 1024 {
        32
    } else {
        64
    };
    let want = (threads.saturating_mul(8)).max(by_size);
    let by_min = (total / ELASTIC_MIN_BLOCK).max(1);
    want.min(by_min.min(MAX_INFLIGHT_CHUNKS as u64) as usize).max(1)
}

// ---- 在飞分片诊断信息（看门狗抢占用） ----
struct InflightSample {
    last_bytes: u64,
    last_bps: u64,
    last_at: Instant,
    started: Instant,
    last_preempt: Option<Instant>,
}

struct Inflight {
    size: u64,
    worker: usize,
    bytes: AtomicU64,
    preempt: AtomicBool,
    preempt_count: AtomicU32,
    sample: Mutex<InflightSample>,
}

impl Inflight {
    fn new(size: u64, worker: usize) -> Self {
        let now = Instant::now();
        Inflight {
            size,
            worker,
            bytes: AtomicU64::new(0),
            preempt: AtomicBool::new(false),
            preempt_count: AtomicU32::new(0),
            sample: Mutex::new(InflightSample {
                last_bytes: 0,
                last_bps: 0,
                last_at: now,
                started: now,
                last_preempt: None,
            }),
        }
    }
}

struct SegRec {
    start: u64,
    end: u64,
    done: AtomicU64,
}

struct Shared {
    agent: ureq::Agent,
    cands: Vec<String>,
    headers: Vec<(String, String)>,
    file: Arc<File>,
    total: u64,
    chunk_size: u64,
    chunk_count: usize,
    main_pool_count: usize,
    main_done: Vec<AtomicU64>,
    seg_done: Mutex<Vec<(u64, u64)>>,
    segments: Mutex<Vec<Arc<SegRec>>>,
    allocator: ElasticAllocator,
    prog: Arc<DlProgress>,
    cancel: Arc<AtomicBool>,
    opts: DownloadOpts,
    meta_path: PathBuf,
    meta_url: String,
    inflight: Mutex<HashMap<u64, Arc<Inflight>>>,
    next_inflight_id: AtomicU64,
    inflight_count: AtomicUsize,
    fallback: AtomicBool,
    range_ignored: AtomicU32,
    fail_reason: Mutex<Option<String>>,
    meta_persist: Mutex<()>,
    last_persist_mb: AtomicU64,
    speed_state: Mutex<(Instant, u64)>,
    actual_workers: usize,
    read_buf: usize,
    run_started: Instant,
}

enum Target {
    Main { idx: usize },
    Seg { rec: Arc<SegRec> },
}

impl Shared {
    fn record_failure(&self, msg: String) {
        if let Ok(mut g) = self.fail_reason.lock() {
            if g.is_none() {
                *g = Some(msg);
            }
        }
    }

    fn persist_meta(&self) {
        let _guard = self.meta_persist.lock().unwrap_or_else(|e| e.into_inner());
        let main_done: Vec<u64> = self
            .main_done
            .iter()
            .map(|a| a.load(Ordering::Relaxed))
            .collect();
        let mut seg_done = self
            .seg_done
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        seg_done.sort();
        let seg_done: Vec<[u64; 2]> = seg_done.into_iter().map(|(s, e)| [s, e]).collect();
        let m = ResumeMeta {
            url: self.meta_url.clone(),
            total: self.total,
            chunk_size: self.chunk_size,
            chunk_count: self.chunk_count,
            main_pool_count: self.main_pool_count,
            main_done,
            seg_done,
        };
        if let Ok(s) = serde_json::to_string(&m) {
            let _ = fs::write(&self.meta_path, s);
        }
    }

    fn maybe_persist(&self, new_total: u64) {
        let mb = new_total / (1024 * 1024);
        let last = self.last_persist_mb.load(Ordering::Relaxed);
        if mb > last
            && self
                .last_persist_mb
                .compare_exchange(last, mb, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            self.persist_meta();
        }
    }

    fn record_seg_complete(&self, s: u64, e: u64) {
        if let Ok(mut g) = self.seg_done.lock() {
            if !g.contains(&(s, e)) {
                g.push((s, e));
            }
        }
        self.persist_meta();
    }

    fn update_speed(&self, new_total: u64) {
        let now = Instant::now();
        if let Ok(mut g) = self.speed_state.try_lock() {
            let dt = now.duration_since(g.0).as_secs_f64();
            if dt >= 0.25 {
                let bps = (new_total.saturating_sub(g.1) as f64 / dt) as u64;
                *g = (now, new_total);
                self.allocator.set_speed(bps);
            }
        }
    }
}

enum ConnStep {
    Done,
    Cancelled,
    RangeIgnored,
    Preempted,
    Error(String),
}

fn sleep_interruptible(dur: Duration, cancel: &AtomicBool, fallback: &AtomicBool) {
    let mut left = dur;
    while left > Duration::ZERO {
        if cancel.load(Ordering::Relaxed) || fallback.load(Ordering::Relaxed) {
            return;
        }
        let step = left.min(Duration::from_millis(50));
        std::thread::sleep(step);
        left = left.saturating_sub(step);
    }
}

fn one_connection(
    shared: &Arc<Shared>,
    target: &Target,
    start: u64,
    end: u64,
    pos: &mut u64,
    inflight: &Arc<Inflight>,
    attempt: usize,
) -> ConnStep {
    if shared.cancel.load(Ordering::Relaxed) {
        return ConnStep::Cancelled;
    }
    if shared.fallback.load(Ordering::Relaxed) {
        return ConnStep::RangeIgnored;
    }
    if inflight.preempt.swap(false, Ordering::SeqCst) {
        return ConnStep::Preempted;
    }
    let permit = match acquire_inflight(&shared.cancel, &shared.fallback) {
        Some(p) => p,
        None => {
            return if shared.fallback.load(Ordering::Relaxed) {
                ConnStep::RangeIgnored
            } else {
                ConnStep::Cancelled
            }
        }
    };
    if shared.cancel.load(Ordering::Relaxed) {
        return ConnStep::Cancelled;
    }
    if shared.fallback.load(Ordering::Relaxed) {
        return ConnStep::RangeIgnored;
    }
    if inflight.preempt.swap(false, Ordering::SeqCst) {
        return ConnStep::Preempted;
    }

    let nc = shared.cands.len().max(1);
    let url = &shared.cands[attempt % nc];
    let req = download::get_with(&shared.agent, url, &shared.headers)
        .set("Range", &format!("bytes={}-{}", *pos, end));
    let resp = match req.call() {
        Ok(r) => r,
        Err(e) => {
            drop(permit);
            return ConnStep::Error(e.to_string());
        }
    };
    let status = resp.status();
    if status == 200 {
        drop(permit);
        let n = shared.range_ignored.fetch_add(1, Ordering::Relaxed) + 1;
        if n >= RANGE_IGNORED_TOLERANCE {
            shared.fallback.store(true, Ordering::Relaxed);
        }
        return ConnStep::RangeIgnored;
    }
    if status != 206 {
        drop(permit);
        return ConnStep::Error(format!("HTTP {}", status));
    }

    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; shared.read_buf];
    let mut last_err: Option<String> = None;
    let mut preempted = false;
    let mut interrupted = false;
    while *pos <= end {
        if shared.cancel.load(Ordering::Relaxed) {
            interrupted = true;
            break;
        }
        if shared.fallback.load(Ordering::Relaxed) {
            interrupted = true;
            break;
        }
        if inflight.preempt.swap(false, Ordering::SeqCst) {
            preempted = true;
            break;
        }
        let want = ((end - *pos + 1) as usize).min(buf.len());
        match reader.read(&mut buf[..want]) {
            Ok(0) => {
                last_err = Some(format!(
                    "连接提前结束（{}/{}）",
                    *pos - start,
                    end - start + 1
                ));
                break;
            }
            Ok(n) => {
                if let Err(e) = download::write_all_at(&shared.file, &buf[..n], *pos) {
                    drop(permit);
                    return ConnStep::Error(format!("写入失败: {}", e));
                }
                *pos += n as u64;
                inflight.bytes.fetch_add(n as u64, Ordering::Relaxed);
                match target {
                    Target::Main { idx } => {
                        if let Some(a) = shared.main_done.get(*idx) {
                            a.fetch_add(n as u64, Ordering::Relaxed);
                        }
                    }
                    Target::Seg { rec } => {
                        rec.done.fetch_add(n as u64, Ordering::Relaxed);
                    }
                }
                let new_total = shared.prog.done.fetch_add(n as u64, Ordering::Relaxed) + n as u64;
                shared.update_speed(new_total);
                throttle_global(shared.opts.speed_limit_bps, n as u64, &shared.cancel, &shared.fallback);
                shared.maybe_persist(new_total);
                if shared.cancel.load(Ordering::Relaxed) || shared.fallback.load(Ordering::Relaxed) {
                    interrupted = true;
                    break;
                }
            }
            Err(e) => {
                if shared.cancel.load(Ordering::Relaxed) || shared.fallback.load(Ordering::Relaxed) {
                    interrupted = true;
                    break;
                }
                last_err = Some(format!("读取中断: {}", e));
                break;
            }
        }
    }
    drop(reader);
    drop(permit);
    if *pos > end {
        return ConnStep::Done;
    }
    if interrupted {
        return if shared.fallback.load(Ordering::Relaxed) {
            ConnStep::RangeIgnored
        } else {
            ConnStep::Cancelled
        };
    }
    if preempted {
        return ConnStep::Preempted;
    }
    ConnStep::Error(last_err.unwrap_or_else(|| "连接中断".into()))
}

fn download_range(
    shared: &Arc<Shared>,
    target: Target,
    start: u64,
    end: u64,
    worker: usize,
) -> ConnStep {
    let len = end - start + 1;
    let already = match &target {
        Target::Main { idx } => shared
            .main_done
            .get(*idx)
            .map(|a| a.load(Ordering::Relaxed))
            .unwrap_or(0),
        Target::Seg { rec } => rec.done.load(Ordering::Relaxed),
    }
    .min(len);
    if already >= len {
        return ConnStep::Done;
    }
    let mut pos = start + already;

    let inflight = Arc::new(Inflight::new(len, worker));
    let key = shared.next_inflight_id.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut g) = shared.inflight.lock() {
        g.insert(key, inflight.clone());
    }
    shared.inflight_count.fetch_add(1, Ordering::Relaxed);

    let attempts = shared.opts.attempts().max(1) as usize;
    let mut attempt = 0usize;
    let result = loop {
        if shared.cancel.load(Ordering::Relaxed) {
            break ConnStep::Cancelled;
        }
        if shared.fallback.load(Ordering::Relaxed) {
            break ConnStep::RangeIgnored;
        }
        match one_connection(shared, &target, start, end, &mut pos, &inflight, attempt) {
            ConnStep::Done => break ConnStep::Done,
            ConnStep::Cancelled => break ConnStep::Cancelled,
            ConnStep::RangeIgnored => break ConnStep::RangeIgnored,
            ConnStep::Preempted => {
                // 慢连接抢占：换一条新连接从已收字节续传，不消耗失败重试次数
                continue;
            }
            ConnStep::Error(e) => {
                attempt += 1;
                if attempt >= attempts {
                    break ConnStep::Error(e);
                }
                let wait = Duration::from_millis((250 * attempt as u64).min(1200));
                sleep_interruptible(wait, &shared.cancel, &shared.fallback);
            }
        }
    };

    if let Ok(mut g) = shared.inflight.lock() {
        g.remove(&key);
    }
    shared.inflight_count.fetch_sub(1, Ordering::Relaxed);
    result
}

fn sample_inflight(shared: &Arc<Shared>) -> Vec<Arc<Inflight>> {
    let now = Instant::now();
    let list: Vec<Arc<Inflight>> = shared
        .inflight
        .lock()
        .map(|g| g.values().cloned().collect())
        .unwrap_or_default();
    for d in &list {
        let bytes = d.bytes.load(Ordering::Relaxed);
        let mut st = d.sample.lock().unwrap_or_else(|e| e.into_inner());
        let dt = now.duration_since(st.last_at).as_secs_f64();
        if dt >= 0.1 {
            let delta = bytes.saturating_sub(st.last_bytes);
            st.last_bps = (delta as f64 / dt) as u64;
            st.last_bytes = bytes;
            st.last_at = now;
        }
    }
    list
}

fn preempt_slow_chunks(shared: &Arc<Shared>) {
    let list = sample_inflight(shared);
    if list.is_empty() {
        return;
    }
    let diag_len = list.len();
    let downloaded = shared.prog.done.load(Ordering::Relaxed);
    let elapsed_ms = shared.run_started.elapsed().as_millis() as u64;
    let workers = shared.actual_workers.max(1) as u64;
    let avg_per_conn = if elapsed_ms > 0 {
        downloaded.saturating_mul(1000) / elapsed_ms / workers
    } else {
        0
    };
    let floor = PREEMPT_MIN_BPS.max(avg_per_conn / 2);
    let now = Instant::now();

    let mut ranked: Vec<(u64, Arc<Inflight>)> = list
        .into_iter()
        .map(|d| {
            let bps = d
                .sample
                .lock()
                .map(|s| s.last_bps)
                .unwrap_or(0);
            (bps, d)
        })
        .collect();
    ranked.sort_by_key(|(bps, _)| *bps);

    let mut taken = 0usize;
    for (bps, d) in ranked {
        if taken >= PREEMPT_PER_TICK {
            break;
        }
        if d.preempt_count.load(Ordering::Relaxed) >= PREEMPT_MAX {
            continue;
        }
        let mut st = match d.sample.lock() {
            Ok(g) => g,
            Err(_) => continue,
        };
        if let Some(lp) = st.last_preempt {
            if now.duration_since(lp) < PREEMPT_COOLDOWN {
                continue;
            }
        }
        let elapsed = st.started.elapsed();
        if diag_len <= PREEMPT_ENDGAME_INFLIGHT {
            if elapsed < PREEMPT_ENDGAME_MIN_AGE {
                continue;
            }
        } else {
            if elapsed < PREEMPT_MIN_AGE {
                continue;
            }
            let remain = d.size.saturating_sub(d.bytes.load(Ordering::Relaxed));
            if remain < PREEMPT_MIN_REMAIN {
                continue;
            }
        }
        if bps >= floor {
            continue;
        }
        st.last_preempt = Some(now);
        drop(st);
        d.preempt_count.fetch_add(1, Ordering::Relaxed);
        d.preempt.store(true, Ordering::SeqCst);
        taken += 1;
        let _ = d.worker;
    }
}

fn run_watchdog(shared: &Arc<Shared>, active: &Arc<AtomicUsize>) {
    let mut last_tick = Instant::now();
    while active.load(Ordering::Acquire) > 0 {
        std::thread::sleep(Duration::from_millis(100));
        if last_tick.elapsed() >= PREEMPT_TICK {
            last_tick = Instant::now();
            preempt_slow_chunks(shared);
        }
    }
}

pub fn download_elastic(
    agent: &ureq::Agent,
    cands: &[String],
    dest: &Path,
    total: u64,
    threads: usize,
    prog: &Arc<DlProgress>,
    cancel: &Arc<AtomicBool>,
    headers: &[(String, String)],
    opts: &DownloadOpts,
) -> Result<(), ElasticError> {
    let threads = threads.clamp(1, 32);
    prog.total.store(total, Ordering::Relaxed);
    download::ensure_parent(dest).map_err(ElasticError::Failed)?;

    // 计划：分片数 = 线程数 × 8（远多于并发）；70% 主池固定片 + 30% 弹性区动态片
    let chunk_count = chunk_count_for(total, threads);
    let chunk_size = (total + chunk_count as u64 - 1) / chunk_count as u64;
    let main_pool_count = (((chunk_count as f64) * 0.7) as usize).clamp(1, chunk_count);
    let elastic_start = main_pool_count as u64 * chunk_size;
    let mpath = meta_path(dest);

    let is_xunlei = headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("user-agent") && v.to_ascii_lowercase().contains("xunlei")
    }) || cands.first().map(|u| u.to_ascii_lowercase().contains("xunlei")).unwrap_or(false);
    let effective_workers = if is_xunlei {
        threads.min(RANGE_WORKERS_CAP).max(1)
    } else {
        threads
    };
    let actual_workers = effective_workers.min(MAX_INFLIGHT_CHUNKS).max(1);

    // 断点恢复：计划一致才续传，否则清空重下
    let mut resumed = false;
    let mut main_init: Vec<u64> = vec![0; main_pool_count];
    let mut seg_init: Vec<(u64, u64)> = Vec::new();
    let mut elastic_resume_next = elastic_start;
    let dest_len = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    if let Ok(s) = fs::read_to_string(&mpath) {
        if let Ok(m) = serde_json::from_str::<ResumeMeta>(&s) {
            if m.total == total
                && m.chunk_count == chunk_count
                && m.main_pool_count == main_pool_count
                && m.chunk_size == chunk_size
                && m.main_done.len() == main_pool_count
                && dest_len == total
            {
                for i in 0..main_pool_count {
                    let s = i as u64 * chunk_size;
                    let e = ((i as u64 + 1) * chunk_size - 1).min(total - 1);
                    main_init[i] = m.main_done[i].min(e.saturating_sub(s) + 1);
                }
                // 弹性区只保留从 elastic_start 起连续的完整区间，后面断档的全部重下
                let mut segs: Vec<(u64, u64)> = m
                    .seg_done
                    .iter()
                    .filter(|x| x[1] >= x[0] && x[0] >= elastic_start && x[1] < total)
                    .map(|x| (x[0], x[1]))
                    .collect();
                segs.sort();
                segs.dedup();
                let mut cursor = elastic_start;
                for (s, e) in segs {
                    if s == cursor {
                        seg_init.push((s, e));
                        cursor = e + 1;
                    } else if s > cursor {
                        break;
                    }
                }
                elastic_resume_next = cursor;
                resumed = main_init.iter().any(|&v| v > 0) || !seg_init.is_empty();
            }
        }
    }

    let file = if resumed {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(dest)
            .map_err(|e| ElasticError::Failed(format!("打开断点文件失败: {}", e)))?
    } else {
        main_init.iter_mut().for_each(|v| *v = 0);
        seg_init.clear();
        elastic_resume_next = elastic_start;
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(dest)
            .map_err(|e| ElasticError::Failed(format!("创建文件失败: {}", e)))?;
        f.set_len(total)
            .map_err(|e| ElasticError::Failed(format!("预分配失败: {}", e)))?;
        f
    };
    let file = Arc::new(file);

    let init_done: u64 = main_init.iter().sum::<u64>()
        + seg_init
            .iter()
            .map(|(s, e)| e - s + 1)
            .sum::<u64>();
    prog.done.store(init_done.min(total), Ordering::Relaxed);

    let allocator = ElasticAllocator::new(total, elastic_resume_next, actual_workers, chunk_size);
    allocator.skip_to(elastic_resume_next);

    let shared = Arc::new(Shared {
        agent: agent.clone(),
        cands: cands.to_vec(),
        headers: headers.to_vec(),
        file,
        total,
        chunk_size,
        chunk_count,
        main_pool_count,
        main_done: main_init.into_iter().map(AtomicU64::new).collect(),
        seg_done: Mutex::new(seg_init),
        segments: Mutex::new(Vec::new()),
        allocator,
        prog: prog.clone(),
        cancel: cancel.clone(),
        opts: opts.clone(),
        meta_path: mpath.clone(),
        meta_url: cands.first().cloned().unwrap_or_default(),
        inflight: Mutex::new(HashMap::new()),
        next_inflight_id: AtomicU64::new(1),
        inflight_count: AtomicUsize::new(0),
        fallback: AtomicBool::new(false),
        range_ignored: AtomicU32::new(0),
        fail_reason: Mutex::new(None),
        meta_persist: Mutex::new(()),
        last_persist_mb: AtomicU64::new(init_done / (1024 * 1024)),
        speed_state: Mutex::new((Instant::now(), init_done)),
        actual_workers,
        read_buf: opts.buffer(),
        run_started: Instant::now(),
    });
    // 立即落一份 meta，保证中断时至少有断点记录
    shared.persist_meta();

    let active = Arc::new(AtomicUsize::new(actual_workers));
    let next_main = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for wi in 0..actual_workers {
        let sh = shared.clone();
        let active = active.clone();
        let next_main = next_main.clone();
        handles.push(std::thread::spawn(move || {
            // 阶段 1：主池固定分片（多线程抢占式领取）
            loop {
                if sh.cancel.load(Ordering::Relaxed) || sh.fallback.load(Ordering::Relaxed) {
                    break;
                }
                let idx = next_main.fetch_add(1, Ordering::Relaxed);
                if idx >= sh.main_pool_count {
                    break;
                }
                if idx > 0 {
                    let delay = Duration::from_millis((idx.min(STAGGER_CAP) as u64) * STAGGER_MS);
                    sleep_interruptible(delay, &sh.cancel, &sh.fallback);
                    if sh.cancel.load(Ordering::Relaxed) || sh.fallback.load(Ordering::Relaxed) {
                        break;
                    }
                }
                let start = idx as u64 * sh.chunk_size;
                let end = ((idx as u64 + 1) * sh.chunk_size - 1).min(sh.total - 1);
                if start > end {
                    continue;
                }
                let len = end - start + 1;
                if sh
                    .main_done
                    .get(idx)
                    .map(|a| a.load(Ordering::Relaxed))
                    .unwrap_or(0)
                    >= len
                {
                    continue;
                }
                match download_range(&sh, Target::Main { idx }, start, end, wi) {
                    ConnStep::Done => {}
                    ConnStep::RangeIgnored => {
                        if sh.fallback.load(Ordering::Relaxed) {
                            break;
                        }
                    }
                    ConnStep::Cancelled | ConnStep::Preempted => break,
                    ConnStep::Error(err) => {
                        sh.record_failure(format!("分片 #{} 下载失败: {}", idx + 1, err));
                    }
                }
            }
            // 阶段 2：弹性区按字节顺序动态领块
            while !sh.cancel.load(Ordering::Relaxed) && !sh.fallback.load(Ordering::Relaxed) {
                let Some((s, e)) = sh.allocator.take() else {
                    break;
                };
                let rec = Arc::new(SegRec {
                    start: s,
                    end: e,
                    done: AtomicU64::new(0),
                });
                if let Ok(mut g) = sh.segments.lock() {
                    g.push(rec.clone());
                }
                match download_range(&sh, Target::Seg { rec: rec.clone() }, s, e, wi) {
                    ConnStep::Done => {
                        sh.record_seg_complete(s, e);
                    }
                    ConnStep::RangeIgnored => {
                        if sh.fallback.load(Ordering::Relaxed) {
                            break;
                        }
                    }
                    ConnStep::Cancelled | ConnStep::Preempted => break,
                    ConnStep::Error(err) => {
                        sh.record_failure(format!("弹性区间 {}-{} 下载失败: {}", s, e, err));
                    }
                }
            }
            active.fetch_sub(1, Ordering::Release);
        }));
    }
    run_watchdog(&shared, &active);
    for h in handles {
        let _ = h.join();
    }

    if shared.fallback.load(Ordering::Relaxed) {
        return Err(ElasticError::RangeIgnored);
    }
    if cancel.load(Ordering::Relaxed) {
        shared.persist_meta();
        return Err(ElasticError::Cancelled);
    }

    // 失败区间并行补下（主池缺失片 + 弹性区失败/未完成区间）
    let mut missing: Vec<(Target, u64, u64)> = Vec::new();
    for i in 0..main_pool_count {
        let s = i as u64 * chunk_size;
        let e = ((i as u64 + 1) * chunk_size - 1).min(total - 1);
        if s > e {
            continue;
        }
        let len = e - s + 1;
        let done = shared
            .main_done
            .get(i)
            .map(|a| a.load(Ordering::Relaxed))
            .unwrap_or(0)
            .min(len);
        if done < len {
            missing.push((Target::Main { idx: i }, s, e));
        }
    }
    let segs: Vec<Arc<SegRec>> = shared
        .segments
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    for rec in segs {
        let len = rec.end - rec.start + 1;
        if rec.done.load(Ordering::Relaxed) < len {
            missing.push((
                Target::Seg { rec: rec.clone() },
                rec.start,
                rec.end,
            ));
        }
    }

    if !missing.is_empty() && !cancel.load(Ordering::Relaxed) {
        let missing = Arc::new(missing);
        let cursor = Arc::new(AtomicUsize::new(0));
        let retry_workers = actual_workers.min(missing.len()).max(1);
        let active = Arc::new(AtomicUsize::new(retry_workers));
        let mut retry_handles = Vec::new();
        for wi in 0..retry_workers {
            let sh = shared.clone();
            let missing = missing.clone();
            let cursor = cursor.clone();
            let active = active.clone();
            retry_handles.push(std::thread::spawn(move || {
                loop {
                    if sh.cancel.load(Ordering::Relaxed) || sh.fallback.load(Ordering::Relaxed) {
                        break;
                    }
                    let i = cursor.fetch_add(1, Ordering::Relaxed);
                    if i >= missing.len() {
                        break;
                    }
                    let (target_kind, s, e) = {
                        let (t, s, e) = &missing[i];
                        let tk = match t {
                            Target::Main { idx } => Target::Main { idx: *idx },
                            Target::Seg { rec } => Target::Seg { rec: rec.clone() },
                        };
                        (tk, *s, *e)
                    };
                    let is_seg = matches!(target_kind, Target::Seg { .. });
                    match download_range(&sh, target_kind, s, e, wi) {
                        ConnStep::Done => {
                            if is_seg {
                                sh.record_seg_complete(s, e);
                            }
                        }
                        ConnStep::RangeIgnored => {
                            if sh.fallback.load(Ordering::Relaxed) {
                                break;
                            }
                        }
                        ConnStep::Cancelled | ConnStep::Preempted => break,
                        ConnStep::Error(err) => {
                            sh.record_failure(format!("区间 {}-{} 重试失败: {}", s, e, err));
                        }
                    }
                }
                active.fetch_sub(1, Ordering::Release);
            }));
        }
        run_watchdog(&shared, &active);
        for h in retry_handles {
            let _ = h.join();
        }
    }

    if shared.fallback.load(Ordering::Relaxed) {
        return Err(ElasticError::RangeIgnored);
    }
    if cancel.load(Ordering::Relaxed) {
        shared.persist_meta();
        return Err(ElasticError::Cancelled);
    }

    // 最终校验：全部分片/弹性区间完成且文件大小一致
    let mut all_ok = true;
    for i in 0..main_pool_count {
        let s = i as u64 * chunk_size;
        let e = ((i as u64 + 1) * chunk_size - 1).min(total - 1);
        let len = e.saturating_sub(s) + 1;
        let done = shared
            .main_done
            .get(i)
            .map(|a| a.load(Ordering::Relaxed))
            .unwrap_or(0);
        if done < len {
            all_ok = false;
            break;
        }
    }
    let mut elastic_covered = elastic_resume_next;
    let mut covered_segs: Vec<(u64, u64)> = shared
        .seg_done
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    covered_segs.sort();
    for (s, e) in covered_segs {
        if s == elastic_covered {
            elastic_covered = e + 1;
        } else if s > elastic_covered {
            break;
        }
    }
    if elastic_covered < total {
        all_ok = false;
    }
    if !all_ok {
        shared.persist_meta();
        let msg = shared
            .fail_reason
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_else(|| "下载未完成".into());
        return Err(ElasticError::Failed(msg));
    }
    let got = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    if got != total {
        shared.persist_meta();
        return Err(ElasticError::Failed(format!(
            "文件大小校验失败: {}/{}",
            got, total
        )));
    }
    let _ = fs::remove_file(&mpath);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DownloadOpts;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;
    use std::thread::JoinHandle;

    struct TestServer {
        url: String,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn make_data(len: usize) -> Vec<u8> {
        let mut v = Vec::with_capacity(len);
        let mut x: u32 = 0x1234_5678;
        for _ in 0..len {
            x = x.wrapping_mul(1103515245).wrapping_add(12345);
            v.push((x >> 16) as u8);
        }
        v
    }

    fn start_range_server(data: Vec<u8>, slow_from: Option<u64>) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        let data = Arc::new(data);
        let handle = std::thread::spawn(move || {
            while !st.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let data = data.clone();
                        let st2 = st.clone();
                        std::thread::spawn(move || {
                            let mut reader = BufReader::new(stream.try_clone().unwrap());
                            let mut line = String::new();
                            if reader.read_line(&mut line).is_err() {
                                return;
                            }
                            let mut range_start: u64 = 0;
                            let mut range_end: Option<u64> = None;
                            loop {
                                let mut h = String::new();
                                match reader.read_line(&mut h) {
                                    Ok(0) | Err(_) => break,
                                    Ok(_) => {}
                                }
                                let t = h.trim();
                                if t.is_empty() {
                                    break;
                                }
                                if let Some(rest) = t
                                    .strip_prefix("Range:")
                                    .or_else(|| t.strip_prefix("range:"))
                                {
                                    let v = rest.trim().trim_start_matches("bytes=");
                                    let mut parts = v.split('-');
                                    range_start =
                                        parts.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                                    range_end =
                                        parts.next().and_then(|x| x.parse::<u64>().ok());
                                }
                            }
                            let total = data.len() as u64;
                            if range_start >= total {
                                return;
                            }
                            let end = range_end.unwrap_or(total - 1).min(total - 1);
                            let len = end - range_start + 1;
                            let mut out = stream;
                            let head = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                range_start, end, total, len
                            );
                            if out.write_all(head.as_bytes()).is_err() {
                                return;
                            }
                            let mut pos = range_start;
                            while pos <= end && !st2.load(Ordering::Relaxed) {
                                let n = ((end - pos + 1) as usize).min(32 * 1024);
                                if out
                                    .write_all(&data[pos as usize..(pos as usize + n)])
                                    .is_err()
                                {
                                    return;
                                }
                                if let Some(threshold) = slow_from {
                                    if pos >= threshold {
                                        std::thread::sleep(Duration::from_millis(5));
                                    }
                                }
                                pos += n as u64;
                            }
                        });
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        TestServer {
            url: format!("http://{}/file.bin", addr),
            stop,
            handle: Some(handle),
        }
    }

    fn tmp_dest(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "armory_elastic_test_{}_{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("out.bin")
    }

    fn test_opts() -> DownloadOpts {
        DownloadOpts {
            retry_count: 2,
            speed_limit_bps: 0,
            buffer_size: 64 * 1024,
            keep_awake: false,
        }
    }

    #[test]
    fn chunk_plan_matches_yunx_original() {
        assert_eq!(chunk_count_for(4 * 1024 * 1024, 8), 16);
        let total = 6 * 1024 * 1024u64;
        let cc = chunk_count_for(total, 8);
        assert_eq!(cc, 24); // min(max(8, 64), 24) = 24
        let cs = (total + cc as u64 - 1) / cc as u64;
        assert_eq!(cs, 256 * 1024);
        let main = (((cc as f64) * 0.7) as usize).clamp(1, cc);
        assert_eq!(main, 16);
    }

    #[test]
    fn elastic_allocator_tail_shrinks() {
        let total = 10 * 1024 * 1024u64;
        let alloc = ElasticAllocator::new(total, total - 1024 * 1024, 8, 512 * 1024);
        // 剩余 1MB <= 8 * 512KB，尾部应均分为 128KB 块
        let (s, e) = alloc.take().unwrap();
        assert_eq!(s, total - 1024 * 1024);
        assert_eq!(e - s + 1, 128 * 1024);
    }

    #[test]
    fn full_download_matches_bytes() {
        let data = make_data(6 * 1024 * 1024);
        let srv = start_range_server(data.clone(), None);
        let dest = tmp_dest("full");
        let prog = DlProgress::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let agent = download::new_agent();
        crate::yunx::download_resume_opts(
            &agent,
            &[srv.url.clone()],
            &dest,
            8,
            &prog,
            &cancel,
            &[],
            &test_opts(),
        )
        .unwrap();
        let got = fs::read(&dest).unwrap();
        assert_eq!(got, data);
        assert!(!meta_path(&dest).exists());
        let _ = fs::remove_dir_all(dest.parent().unwrap());
    }

    #[test]
    fn cancel_then_resume_keeps_integrity() {
        // 12MB：主池 33 片（8.25MB），弹性区从 8.65MB 到 12MB；弹性区读请求人为放慢
        let total = 12 * 1024 * 1024usize;
        let data = make_data(total);
        let cc = chunk_count_for(total as u64, 8);
        let cs = (total as u64 + cc as u64 - 1) / cc as u64;
        let main = (((cc as f64) * 0.7) as usize).clamp(1, cc);
        let elastic_start = main as u64 * cs;
        let srv = start_range_server(data.clone(), Some(elastic_start));
        let dest = tmp_dest("resume");
        let prog = DlProgress::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let agent = download::new_agent();
        let c2 = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            c2.store(true, Ordering::Relaxed);
        });
        let first = crate::yunx::download_resume_opts(
            &agent,
            &[srv.url.clone()],
            &dest,
            8,
            &prog,
            &cancel,
            &[],
            &test_opts(),
        );
        assert!(first.is_err(), "first run should be interrupted");
        assert!(meta_path(&dest).exists(), "meta should be kept for resume");
        assert!(prog.done.load(Ordering::Relaxed) > 0);

        let prog2 = DlProgress::new();
        let cancel2 = Arc::new(AtomicBool::new(false));
        crate::yunx::download_resume_opts(
            &agent,
            &[srv.url.clone()],
            &dest,
            8,
            &prog2,
            &cancel2,
            &[],
            &test_opts(),
        )
        .unwrap();
        let got = fs::read(&dest).unwrap();
        assert_eq!(got, data);
        assert!(!meta_path(&dest).exists());
        let _ = fs::remove_dir_all(dest.parent().unwrap());
    }
}
