use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn appdata_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let d = base.join("SoftwareHub");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn downloads_dir() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let d = base.join("Downloads");
    if d.exists() {
        d
    } else {
        base
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn now_hm() -> String {
    let s = now_secs() + 8 * 3600; // 本地时区（中国标准时间）
    format!("{:02}:{:02}:{:02}", (s / 3600) % 24, (s / 60) % 60, s % 60)
}

pub fn now_full() -> String {
    let s = now_secs() + 8 * 3600;
    let (y, m, d) = civil_from_days((s / 86400) as i64);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        y,
        m,
        d,
        (s / 3600) % 24,
        (s / 60) % 60,
        s % 60
    )
}

pub fn stamp() -> String {
    let s = now_secs() + 8 * 3600;
    let (y, m, d) = civil_from_days((s / 86400) as i64);
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        y,
        m,
        d,
        (s / 3600) % 24,
        (s / 60) % 60,
        s % 60
    )
}

/// Howard Hinnant 的 civil_from_days 算法
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn fmt_bytes(n: u64) -> String {
    const KB: f64 = 1024.0;
    let v = n as f64;
    if v < KB {
        format!("{} B", n)
    } else if v < KB * KB {
        format!("{:.1} KB", v / KB)
    } else if v < KB * KB * KB {
        format!("{:.1} MB", v / KB / KB)
    } else {
        format!("{:.2} GB", v / KB / KB / KB)
    }
}

pub fn fmt_speed(bps: f64) -> String {
    if bps <= 0.0 {
        "0 KB/s".into()
    } else if bps < 1024.0 * 1024.0 {
        format!("{:.0} KB/s", bps / 1024.0)
    } else {
        format!("{:.1} MB/s", bps / 1024.0 / 1024.0)
    }
}

/// 去掉 ANSI 转义序列（winget 输出里可能有）
pub fn strip_ansi(s: &str) -> String {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").unwrap());
    re.replace_all(s, "").to_string()
}

pub fn open_url(url: &str) -> bool {
    if url.is_empty() {
        return false;
    }
    open::that(url).is_ok()
}

pub fn norm_dir(p: &str) -> String {
    let mut s = p.trim().trim_matches('"').replace('/', "\\");
    while s.ends_with('\\') && s.len() > 3 {
        s.pop();
    }
    s.to_lowercase()
}