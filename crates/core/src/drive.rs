//! 云盘文件管理（YunX）：
//! - 已登录个人网盘：列目录 / 进文件夹 / 下载 / 重命名 / 删除 / 新建文件夹
//! - 分享链接：解析 / 进子文件夹 / 下载 / 转存到自己网盘
//! 覆盖：夸克、UC、123 云盘、百度、移动云盘 139、115、迅雷、蓝奏云

use crate::yunx::{self, Platform};
use serde_json::{json, Value};
use std::io::Read;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const UA_WIN: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// 夸克网盘桌面客户端 v3 UA：下载直链接口按客户端身份下放直链，且 2026-12 起旧版 2.5 客户端 UA
/// 会被 CDN 拦截返回 403；取链与后续下载请求必须使用同一个 UA
const UA_QK_CLIENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) quark-cloud-drive/3.24.0 Chrome/112.0.5615.165 Electron/24.1.3.8 Safari/537.36 Channel/pckk_other_ch";
/// 旧版 2.5 客户端 UA：仅在 v3 UA 被拒时兜底重试
const UA_QK_CLIENT_LEGACY: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) quark-cloud-drive/2.5.20 Chrome/100.0.4896.160 Electron/18.3.5.12-a038f7b798 Safari/537.36 Channel/pckk_other_ch";
const UA_115: &str = "Mozilla/5.0 115Browser/36.0.1";
const UA_BAIDU_APP: &str = "netdisk;12.24.6;piano;android-android;16;JSbridge4.4.0;jointBridge;1.1.0";

#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub id: String,
    /// 父目录标识（删除 / 移动等操作需要）
    pub parent: String,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    /// 平台附加令牌：123 的 `S3KeyFlag|Etag|StorageNode`、115 的 pickcode、百度 path、分享 fid_token 等
    pub token: String,
    /// 最近更新时间（Unix 秒；0 = 平台未返回或无法解析）
    pub mtime: i64,
}

#[derive(Clone, Debug)]
pub struct ShareCtx {
    pub platform: Platform,
    pub url: String,
    pub pwd_id: String,
    pub passcode: String,
    /// 夸克/UC: stoken；迅雷: pass_code_token；115: 分享者 user_id；百度: sekey
    pub stoken: String,
    /// 百度: `uk|share_id`；115: 标题；其余空
    pub extra: String,
}

#[derive(Clone, Debug)]
pub struct DlSpec {
    pub url: String,
    pub headers: Vec<(String, String)>,
}

/// 创建分享链接的结果
#[derive(Clone, Debug)]
pub struct ShareOut {
    pub url: String,
    /// 提取码（空表示无需提取码）
    pub pwd: String,
    /// 有效期（天，0 表示永久）
    pub period_days: u32,
}

pub fn key_of(p: Platform) -> &'static str {
    match p {
        Platform::Quark => "quark",
        Platform::Uc => "uc",
        Platform::Baidu => "baidu",
        Platform::Pan123 => "123",
        Platform::Pan139 => "139",
        Platform::Pan115 => "115",
        Platform::Xunlei => "xunlei",
        Platform::Lanzou => "lanzou",
        Platform::Aliyun => "aliyun",
        Platform::Tianyi => "tianyi",
        Platform::Chengtong => "chengtong",
        Platform::Webdav => "webdav",
        Platform::Guangya => "guangya",
        _ => "",
    }
}

/// 账号 key（quark/uc/baidu/115/123/139/xunlei/lanzou/aliyun/tianyi）→ Platform
pub fn platform_of_key(k: &str) -> Option<Platform> {
    match k {
        "quark" => Some(Platform::Quark),
        "uc" => Some(Platform::Uc),
        "baidu" => Some(Platform::Baidu),
        "aliyun" => Some(Platform::Aliyun),
        "tianyi" => Some(Platform::Tianyi),
        "chengtong" => Some(Platform::Chengtong),
        "115" => Some(Platform::Pan115),
        "123" => Some(Platform::Pan123),
        "139" => Some(Platform::Pan139),
        "xunlei" => Some(Platform::Xunlei),
        "lanzou" => Some(Platform::Lanzou),
        "guangya" => Some(Platform::Guangya),
        "webdav" => Some(Platform::Webdav),
        _ => None,
    }
}

/// 该平台是否已在账号页登录
pub fn is_logged(p: Platform) -> bool {
    !key_of(p).is_empty() && !yunx::pan_cookie(key_of(p)).is_empty()
}

/// 可用于「进入网盘」的已登录平台
pub fn is_drive_platform(p: Platform) -> bool {
    !key_of(p).is_empty()
}

/// 该平台是否支持解析分享链接（WebDAV 无公开分享概念）
pub fn supports_share(p: Platform) -> bool {
    matches!(
        p,
        Platform::Quark
            | Platform::Uc
            | Platform::Pan123
            | Platform::Baidu
            | Platform::Pan115
            | Platform::Xunlei
            | Platform::Aliyun
            | Platform::Pan139
            | Platform::Lanzou
            | Platform::Tianyi
            | Platform::Chengtong
            | Platform::Guangya
    )
}

fn cookie_of(p: Platform) -> String {
    let k = key_of(p);
    if k.is_empty() {
        String::new()
    } else {
        yunx::pan_cookie(k)
    }
}

// ----------------------------------------------------------------------------
// 基础工具：编码 / MD5 / Base64 / CRC32 / 时间
// ----------------------------------------------------------------------------
pub fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'!' | b'*' | b'\'' | b'(' | b')' => {
                out.push(*b as char)
            }
            other => out.push_str(&format!("%{:02X}", other)),
        }
    }
    out
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// 公历时间换算（UTC）：返回 (年, 月, 日, 时, 分, 秒)
fn civil(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d, (rem / 3600) as u32, ((rem % 3600) / 60) as u32, (rem % 60) as u32)
}

fn md5_k() -> &'static [u32; 64] {
    static K: std::sync::OnceLock<[u32; 64]> = std::sync::OnceLock::new();
    K.get_or_init(|| {
        let mut k = [0u32; 64];
        for (i, item) in k.iter_mut().enumerate() {
            *item = (((i as f64 + 1.0).sin().abs()) * 4294967296.0) as u32;
        }
        k
    })
}

fn md5_compress(st: &mut [u32; 4], chunk: &[u8]) {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k = md5_k();
    let mut m = [0u32; 16];
    for i in 0..16 {
        m[i] = u32::from_le_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
    }
    let (mut a, mut b, mut c, mut d) = (st[0], st[1], st[2], st[3]);
    for i in 0..64 {
        let (f, g) = match i {
            0..=15 => ((b & c) | (!b & d), i),
            16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
            32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (b | !d), (7 * i) % 16),
        };
        let f2 = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
        a = d;
        d = c;
        c = b;
        b = b.wrapping_add(f2.rotate_left(S[i]));
    }
    st[0] = st[0].wrapping_add(a);
    st[1] = st[1].wrapping_add(b);
    st[2] = st[2].wrapping_add(c);
    st[3] = st[3].wrapping_add(d);
}

/// 流式 MD5 上下文（上传大文件时边读边算，不把整文件读进内存）
struct Md5Ctx {
    st: [u32; 4],
    buf: [u8; 64],
    len: usize,
    total: u64,
}

impl Md5Ctx {
    fn new() -> Self {
        Md5Ctx { st: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476], buf: [0; 64], len: 0, total: 0 }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.len > 0 {
            let take = (64 - self.len).min(data.len());
            self.buf[self.len..self.len + take].copy_from_slice(&data[..take]);
            self.len += take;
            data = &data[take..];
            if self.len == 64 {
                let b = self.buf;
                md5_compress(&mut self.st, &b);
                self.len = 0;
            }
        }
        while data.len() >= 64 {
            md5_compress(&mut self.st, &data[..64]);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.len = data.len();
        }
    }

    fn finish(mut self) -> [u8; 16] {
        let bitlen = self.total.wrapping_mul(8);
        let mut pad = [0u8; 72];
        pad[0] = 0x80;
        let rem = self.len;
        let n = if rem < 56 { 56 - rem } else { 120 - rem };
        pad[1..n].iter_mut().for_each(|b| *b = 0);
        pad[n..n + 8].copy_from_slice(&bitlen.to_le_bytes());
        self.update(&pad[..n + 8]);
        let mut out = [0u8; 16];
        for i in 0..4 {
            out[i * 4..i * 4 + 4].copy_from_slice(&self.st[i].to_le_bytes());
        }
        out
    }
}

/// MD5（纯 Rust，返回 16 字节）
fn md5(input: &[u8]) -> [u8; 16] {
    let mut c = Md5Ctx::new();
    c.update(input);
    c.finish()
}

fn hex_of(bytes: &[u8]) -> String {
    let mut s = String::new();
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

pub fn md5_hex(s: &str) -> String {
    hex_of(&md5(s.as_bytes()))
}

fn b64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

fn crc32_hex(s: &str) -> String {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in s.as_bytes() {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    format!("{:x}", !crc)
}

/// 公历 → 1970-01-01 起的天数（Howard Hinnant days_from_civil 算法）
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// 数值时间戳归一化为 Unix 秒：兼容秒 / 毫秒（负数或 0 视为未知）
fn norm_unix_ts(n: i64) -> i64 {
    if n <= 0 {
        0
    } else if n > 100_000_000_000 {
        n / 1000
    } else {
        n
    }
}

/// 解析各平台返回的时间字符串为 Unix 秒：
/// - 纯数字（秒 / 毫秒）
/// - `YYYY-MM-DD HH:MM:SS` / `YYYY-MM-DDTHH:MM:SS`（不带时区时按北京时间 UTC+8）
/// - 带 `Z` 或 `±HH:MM` / `±HHMM` 时区后缀的 ISO 8601
fn parse_time_str(s: &str) -> i64 {
    let s = s.trim();
    if s.is_empty() {
        return 0;
    }
    if let Ok(n) = s.parse::<i64>() {
        return norm_unix_ts(n);
    }
    let b = s.as_bytes();
    if !s.is_ascii() || b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return 0;
    }
    let (Some(y), Some(mo), Some(d)) = (
        s.get(0..4).and_then(|x| x.parse::<i64>().ok()),
        s.get(5..7).and_then(|x| x.parse::<i64>().ok()),
        s.get(8..10).and_then(|x| x.parse::<i64>().ok()),
    ) else {
        return 0;
    };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || y < 1970 {
        return 0;
    }
    let (mut h, mut mi, mut se) = (0i64, 0i64, 0i64);
    let rest;
    if b.len() >= 19 && (b[10] == b' ' || b[10] == b'T' || b[10] == b't') && b[13] == b':' && b[16] == b':' {
        h = s[11..13].parse().unwrap_or(0);
        mi = s[14..16].parse().unwrap_or(0);
        se = s[17..19].parse().unwrap_or(0);
        rest = &s[19..];
    } else {
        rest = &s[10..];
    }
    // 时区：默认按北京时间（+08:00）；Z / z 视为 UTC；显式 ±HH:MM / ±HHMM 按偏移换算
    let mut offset_min: i64 = 8 * 60;
    let mut r = rest.trim_start();
    if let Some(tail) = r.strip_prefix('.') {
        r = tail.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    if r.starts_with('Z') || r.starts_with('z') {
        offset_min = 0;
    } else if let Some(sign_ch) = r.chars().next().filter(|c| *c == '+' || *c == '-') {
        let sign = if sign_ch == '-' { -1 } else { 1 };
        let digits: String = r[1..].chars().take_while(|c| c.is_ascii_digit() || *c == ':').collect();
        let (oh, om) = if let Some((a, b)) = digits.split_once(':') {
            (a.parse::<i64>().unwrap_or(0), b.parse::<i64>().unwrap_or(0))
        } else if digits.len() >= 4 {
            (digits[0..2].parse().unwrap_or(0), digits[2..4].parse().unwrap_or(0))
        } else {
            (digits.parse::<i64>().unwrap_or(0), 0)
        };
        offset_min = sign * (oh * 60 + om);
    }
    days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se - offset_min * 60
}

/// 把 JSON 字段值统一换算为 Unix 秒（支持数字与字符串）
fn json_time_secs(v: &Value) -> i64 {
    if let Some(n) = v.as_i64() {
        norm_unix_ts(n)
    } else if let Some(f) = v.as_f64() {
        norm_unix_ts(f as i64)
    } else if let Some(s) = v.as_str() {
        parse_time_str(s)
    } else {
        0
    }
}

/// 依次尝试条目的多个时间字段，返回第一个可用的 Unix 秒（0 = 未知）
fn entry_mtime(it: &Value, keys: &[&str]) -> i64 {
    for k in keys {
        if let Some(v) = it.get(*k) {
            let t = json_time_secs(v);
            if t > 0 {
                return t;
            }
        }
    }
    0
}

fn val_str(v: &Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(x) = v.get(*k) {
            if let Some(s) = x.as_str() {
                if !s.is_empty() {
                    return s.to_string();
                }
            } else if let Some(n) = x.as_i64() {
                return n.to_string();
            }
        }
    }
    String::new()
}

fn val_u64(v: &Value, keys: &[&str]) -> u64 {
    for k in keys {
        if let Some(x) = v.get(*k) {
            if let Some(n) = x.as_u64() {
                return n;
            }
            if let Some(s) = x.as_str() {
                if let Ok(n) = s.parse::<u64>() {
                    return n;
                }
            }
        }
    }
    0
}

// ----------------------------------------------------------------------------
// 网盘错误统一转成人话：不把原始 JSON / HTML / HTTP 状态码直接抛给用户
// ----------------------------------------------------------------------------
fn clean_server_msg(s: &str, max: usize) -> String {
    let plain = strip_html_plain(s);
    let mut out = String::new();
    for part in plain.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(part);
        if out.chars().count() >= max {
            break;
        }
    }
    if out.chars().count() > max {
        let mut r: String = out.chars().take(max).collect();
        r.push('…');
        r
    } else {
        out
    }
}

fn strip_html_plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

fn friendly_transport_error(raw: &str) -> String {
    let low = raw.to_lowercase();
    if low.contains("timed out") || low.contains("timeout") || raw.contains("超时") {
        "网络连接超时，请检查网络后重试".into()
    } else if low.contains("certificate") || low.contains("tls") || low.contains("ssl") {
        "网络连接安全校验失败，请检查系统时间或网络环境后重试".into()
    } else if low.contains("connection refused")
        || low.contains("connection failed")
        || low.contains("failed to lookup")
        || low.contains("dns")
        || low.contains("connect")
        || low.contains("unreachable")
        || low.contains("network")
    {
        "网络连接失败，请检查网络后重试".into()
    } else {
        format!("网络异常，请检查网络后重试（{}）", clean_server_msg(raw, 60))
    }
}

fn json_error_code(v: &Value) -> Option<i64> {
    for k in ["code", "errno", "err_no", "error_code", "errorCode"] {
        if let Some(x) = v.get(k) {
            if let Some(n) = x.as_i64() {
                return Some(n);
            }
            if let Some(s) = x.as_str() {
                if let Ok(n) = s.trim().parse::<i64>() {
                    return Some(n);
                }
            }
        }
    }
    None
}

fn json_error_message(v: &Value) -> String {
    for k in ["message", "msg", "error_description", "errmsg", "error_msg", "err_msg", "show_msg", "detail"] {
        if let Some(x) = v.get(k) {
            if let Some(s) = x.as_str() {
                let s = s.trim();
                if !s.is_empty() {
                    return s.to_string();
                }
            }
        }
    }
    if let Some(x) = v.get("error") {
        if let Some(s) = x.as_str() {
            let s = s.trim();
            if !s.is_empty() {
                return s.to_string();
            }
        } else if x.is_object() {
            for k in ["message", "msg", "error_description", "detail"] {
                if let Some(s) = x.get(k).and_then(|z| z.as_str()) {
                    if !s.trim().is_empty() {
                        return s.trim().to_string();
                    }
                }
            }
        }
    }
    for p in ["data", "result"] {
        if let Some(o) = v.get(p) {
            for k in ["message", "msg", "error_message", "error_description", "detail"] {
                if let Some(s) = o.get(k).and_then(|z| z.as_str()) {
                    if !s.trim().is_empty() {
                        return s.trim().to_string();
                    }
                }
            }
        }
    }
    String::new()
}

fn find_missing_capacity(v: &Value) -> u64 {
    let mut n = 0u64;
    if let Some(meta) = v.get("metadata") {
        if meta.is_object() {
            n = val_u64(meta, &["missing_capacity", "missingCapacity"]);
        } else if let Some(s) = meta.as_str() {
            if let Ok(mv) = serde_json::from_str::<Value>(s) {
                n = val_u64(&mv, &["missing_capacity", "missingCapacity"]);
            }
        }
    }
    if n == 0 {
        n = val_u64(v, &["missing_capacity", "missingCapacity"]);
    }
    n
}

fn netdisk_error_reason(status: u16, code: Option<i64>, code_str: &str, raw_msg: &str, missing: u64) -> String {
    let msg = clean_server_msg(raw_msg, 110);
    let low = format!("{} {} {}", code_str, msg, code.map(|c| c.to_string()).unwrap_or_default()).to_lowercase();
    let has = |keys: &[&str]| keys.iter().any(|k| low.contains(k) || msg.contains(k));

    // 具体业务码优先，保持既有文案
    if code == Some(41008) {
        return "需要提取码或提取码错误".into();
    }
    if code == Some(41006) {
        return "分享不存在或已被取消".into();
    }
    if code == Some(41004) {
        return "分享已过期".into();
    }
    if code == Some(43011) {
        return "文件秒传/转存失败，请重试".into();
    }
    if code == Some(32003)
        || code == Some(31066)
        || status == 507
        || has(&[
            "capacity limit",
            "missing_capacity",
            "空间不足",
            "容量不足",
            "存储空间不足",
            "quota exceeded",
            "insufficient storage",
            "no space left",
            "disk full",
            "exceed capacity",
        ])
    {
        return if missing > 0 {
            format!("空间不足，还差 {}（请清理网盘或扩容后重试）", fmt_size_short(missing))
        } else {
            "空间不足，请清理网盘或扩容后重试".into()
        };
    }
    if has(&["login_account_not_exist", "account_not_exist", "login_password_wrong", "wrong_password", "invalid_password", "invalid_credentials"]) {
        return "账号或密码错误，请检查后重试".into();
    }
    if has(&["qrscan", "扫码登录", "扫码保护"]) {
        return "该账号已开启扫码登录保护，请使用官方 App 扫码登录".into();
    }
    if has(&["captcha", "人机验证", "验证码"]) {
        return "人机验证失败或触发安全验证，请重试".into();
    }
    if status == 401
        || code == Some(31001)
        || code == Some(31024)
        || code == Some(401)
        || has(&[
            "unauthorized",
            "unauthenticated",
            "invalid token",
            "invalid_token",
            "token expired",
            "token_expired",
            "login expired",
            "session expired",
            "not login",
            "need login",
            "login required",
            "登录态已失效",
            "登录已失效",
            "未登录",
            "请登录",
            "请重新登录",
            "登录已过期",
            "登录过期",
            "会话过期",
            "认证失败",
            "cookie失效",
            "cookie 失效",
            "invalid cookie",
        ])
    {
        return if status == 401 {
            "登录态已失效，请重新登录（HTTP 401）".into()
        } else {
            "登录态已失效，请重新登录".into()
        };
    }
    if status == 429
        || code == Some(429)
        || has(&["rate limit", "too many requests", "请求过于频繁", "操作频繁", "请求过快", "限流", "操作太频繁", "请稍后再试"])
    {
        return "操作过于频繁或已触发平台限流，请稍后重试".into();
    }
    if has(&["risk", "风控", "blocked", "anti-bot", "安全策略", "禁止访问"]) {
        return if status == 403 {
            "操作被平台安全策略拦截，请稍后重试或重新登录（HTTP 403）".into()
        } else {
            "操作被平台安全策略拦截，请稍后重试或重新登录".into()
        };
    }
    if status == 403 || code == Some(403) {
        return "没有权限执行该操作，请重新登录或检查账号权限（HTTP 403）".into();
    }
    if status == 404
        || code == Some(404)
        || has(&["not found", "not_found", "not exist", "does not exist", "不存在", "已被删除", "已删除", "找不到"])
    {
        return "请求的资源不存在或已被删除".into();
    }
    if status == 409
        || code == Some(409)
        || has(&["already exist", "already exists", "已存在", "同名", "重名"])
    {
        return "目标位置已存在同名文件或文件夹".into();
    }
    if has(&["file too large", "too large", "文件过大", "size limit", "超过大小限制"]) {
        return "文件超过网盘单文件大小限制".into();
    }
    if has(&["invalid name", "invalid_name", "illegal name", "名称非法", "文件名非法"]) {
        return "文件名不符合网盘要求，请重命名后重试".into();
    }
    if has(&["invalid param", "param error", "参数错误", "参数不正确"]) {
        return "请求参数不正确，请检查后重试".into();
    }
    if has(&["仅限会员", "开通会员", "会员专属", "会员功能", "会员特权", "会员才能", "vip only", "vip_only", "membership", "premium only", "premium_only"]) {
        return "该功能仅限网盘会员使用，请先在平台官网开通会员后重试".into();
    }
    if has(&["not support", "unsupported", "不支持"]) {
        return "当前网盘不支持该操作".into();
    }
    if has(&["locked", "账号锁定", "已锁定", "锁定"]) {
        return "账号或资源已被锁定，请稍后重试".into();
    }
    if status >= 500 {
        return format!("网盘服务暂时不可用（HTTP {}），请稍后重试", status);
    }
    if !msg.is_empty() {
        if msg.eq_ignore_ascii_case("login failed") || msg.eq_ignore_ascii_case("error") || msg.eq_ignore_ascii_case("failed") {
            return if status >= 400 {
                format!("网盘请求失败（HTTP {}），请稍后重试", status)
            } else {
                "网盘操作失败，请稍后重试".into()
            };
        }
        return format!("网盘提示：{}", msg);
    }
    if let Some(c) = code {
        if c != -1 && c != 0 {
            return format!("请求失败（错误码 {}）", c);
        }
    }
    if status >= 400 {
        return format!("网盘请求失败（HTTP {}），请稍后重试", status);
    }
    "网盘操作失败，请稍后重试".into()
}

fn netdisk_http_error(status: u16, body: &str) -> String {
    let t = body.trim().trim_start_matches('\u{feff}');
    if let Ok(v) = serde_json::from_str::<Value>(t) {
        let code = json_error_code(&v);
        let code_str = val_str(&v, &["error_code", "errorCode", "err_code", "error_key"]);
        let msg = json_error_message(&v);
        let missing = find_missing_capacity(&v);
        return netdisk_error_reason(status, code, &code_str, &msg, missing);
    }
    let markup = t.starts_with('<') || t.to_ascii_lowercase().starts_with("<!doctype");
    let msg = if markup { String::new() } else { clean_server_msg(t, 110) };
    netdisk_error_reason(status, None, "", &msg, 0)
}

fn http_status_in_prefix(prefix: &str) -> u16 {
    if let Ok(re) = regex::Regex::new(r"(?i)HTTP\s+(\d{3})") {
        if let Some(c) = re.captures(prefix) {
            if let Ok(n) = c[1].parse::<u16>() {
                return n;
            }
        }
    }
    0
}

fn normalize_error_prefix(p: &str) -> String {
    let mut s = p.trim().trim_end_matches([':', '：', ' ', '\t', '\r', '\n', '-']).trim().to_string();
    if let Ok(re) = regex::Regex::new(r"(?i)\s*[（(]\s*HTTP\s*\d{3}\s*[)）]\s*$") {
        s = re.replace(&s, "").to_string();
    }
    s = s.trim_end_matches([':', '：', ' ']).trim().to_string();
    if let Ok(re) = regex::Regex::new(r"(?i)^HTTP\s*\d{3}$") {
        if re.is_match(s.trim()) {
            return String::new();
        }
    }
    for suffix in ["接口返回异常", "接口异常", "接口错误", "返回异常", "请求失败", "接口调用失败"] {
        if s.ends_with(suffix) && s.chars().count() > suffix.chars().count() {
            s = s.trim_end_matches(suffix).trim_end_matches([':', '：', ' ']).to_string();
            break;
        }
    }
    s
}

fn regex_json_string(raw: &str, keys: &[&str]) -> String {
    for key in keys {
        let pat = format!(r#""{}"\s*:\s*"((?:\\.|[^"\\])*)""#, regex::escape(key));
        if let Ok(re) = regex::Regex::new(&pat) {
            if let Some(c) = re.captures(raw) {
                let inner = c.get(1).map(|m| m.as_str()).unwrap_or("");
                if let Ok(unescaped) = serde_json::from_str::<String>(&format!("\"{}\"", inner)) {
                    if !unescaped.trim().is_empty() {
                        return unescaped;
                    }
                }
            }
        }
    }
    String::new()
}

fn regex_json_number(raw: &str, keys: &[&str]) -> Option<i64> {
    for key in keys {
        let pat = format!(r#""{}"\s*:\s*(-?\d+)"#, regex::escape(key));
        if let Ok(re) = regex::Regex::new(&pat) {
            if let Some(c) = re.captures(raw) {
                if let Ok(n) = c[1].parse::<i64>() {
                    return Some(n);
                }
            }
        }
    }
    None
}

fn regex_missing_capacity(raw: &str) -> u64 {
    if let Ok(re) = regex::Regex::new(r#""missing_capacity"\s*:\s*"?(\d+)"#) {
        if let Some(c) = re.captures(raw) {
            if let Ok(n) = c[1].parse::<u64>() {
                return n;
            }
        }
    }
    0
}

/// 把错误文本里嵌的 JSON / 原始 HTTP 报文替换为可读说明；已是可读文案时原样返回。
pub fn beautify_drive_error(e: String) -> String {
    let raw = e.trim();
    if raw.is_empty() {
        return "网盘操作失败，请稍后重试".into();
    }
    if let Some(start) = raw.find('{') {
        let prefix = &raw[..start];
        let body = &raw[start..];
        let parsed = serde_json::from_str::<Value>(body)
            .ok()
            .or_else(|| body.find('}').and_then(|i| serde_json::from_str::<Value>(&body[..=i]).ok()));
        let (status, code, code_str, msg, missing) = if let Some(v) = parsed {
            let status = v
                .get("status")
                .or_else(|| v.get("http_status"))
                .and_then(|x| x.as_i64())
                .filter(|n| (100..=599).contains(n))
                .map(|n| n as u16)
                .unwrap_or_else(|| http_status_in_prefix(prefix));
            (
                status,
                json_error_code(&v),
                val_str(&v, &["error_code", "errorCode", "err_code", "error_key"]),
                json_error_message(&v),
                find_missing_capacity(&v),
            )
        } else {
            let status = regex_json_number(body, &["status", "http_status"])
                .filter(|n| (100..=599).contains(n))
                .map(|n| n as u16)
                .unwrap_or_else(|| http_status_in_prefix(prefix));
            let code = regex_json_number(body, &["code", "errno", "err_no", "error_code"]);
            let code_str = regex_json_string(body, &["error_code", "errorCode", "err_code"]);
            let msg = regex_json_string(body, &["message", "msg", "error_description", "errmsg", "error_msg", "error"]);
            let missing = regex_missing_capacity(raw);
            (status, code, code_str, msg, missing)
        };
        let reason = netdisk_error_reason(status, code, &code_str, &msg, missing);
        let pfx = normalize_error_prefix(prefix);
        return if pfx.is_empty() { reason } else { format!("{}：{}", pfx, reason) };
    }
    if let Ok(re) = regex::Regex::new(r"HTTP\s+(\d{3})\s*[：:]?\s*(.*)$") {
        if let Some(c) = re.captures(raw) {
            let status = c[1].parse::<u16>().unwrap_or(0);
            let prefix = &raw[..c.get(0).map(|m| m.start()).unwrap_or(0)];
            let tail = c.get(2).map(|m| m.as_str()).unwrap_or("").trim();
            let msg = if tail.starts_with('<') { String::new() } else { clean_server_msg(tail, 110) };
            let reason = netdisk_error_reason(status, None, "", &msg, 0);
            let pfx = normalize_error_prefix(prefix);
            return if pfx.is_empty() { reason } else { format!("{}：{}", pfx, reason) };
        }
    }
    let low = raw.to_lowercase();
    if low.contains("<!doctype") || low.contains("<html") || low.contains("<body") {
        return "网盘服务返回异常页面，请稍后重试或重新登录".into();
    }
    if low.contains("connection failed")
        || low.contains("connection refused")
        || low.contains("timed out")
        || low.contains("timeout")
        || low.contains("failed to lookup")
        || low.contains("dns error")
        || low.contains("tcp connect")
    {
        return friendly_transport_error(raw);
    }
    raw.to_string()
}

fn map_drive_err<T>(r: Result<T, String>) -> Result<T, String> {
    r.map_err(beautify_drive_error)
}

// ----------------------------------------------------------------------------
// HTTP 基础
// ----------------------------------------------------------------------------
/// 发送请求：返回 (HTTP 状态码, 响应文本, 首个 Set-Cookie 的 name=value)
fn http_raw(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> Result<(u16, String, String), String> {
    let mut req = match method {
        "POST" => agent.post(url),
        "PATCH" => agent.patch(url),
        _ => agent.get(url),
    };
    for (k, v) in headers {
        if !k.is_empty() && !v.is_empty() {
            req = req.set(k, v);
        }
    }
    let resp = match body {
        Some(b) => req.send_string(b),
        None => req.call(),
    };
    match resp {
        Ok(r) => {
            let status = r.status();
            let sc = r
                .header("set-cookie")
                .map(|s| s.split(';').next().unwrap_or("").trim().to_string())
                .unwrap_or_default();
            let txt = r.into_string().unwrap_or_default();
            Ok((status, txt, sc))
        }
        Err(ureq::Error::Status(code, r)) => {
            let txt = r.into_string().unwrap_or_default();
            Err(netdisk_http_error(code, &txt))
        }
        Err(e) => Err(friendly_transport_error(&e.to_string())),
    }
}

/// 与 http_raw_any 相同，但返回全部 Set-Cookie（夸克会话续签需要合并新的 __puus）
fn http_raw_cookies(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> Result<(u16, String, Vec<String>), String> {
    let mut req = match method {
        "POST" => agent.post(url),
        "PATCH" => agent.patch(url),
        _ => agent.get(url),
    };
    for (k, v) in headers {
        if !k.is_empty() && !v.is_empty() {
            req = req.set(k, v);
        }
    }
    let resp = match body {
        Some(b) => req.send_string(b),
        None => req.call(),
    };
    match resp {
        Ok(r) => {
            let status = r.status();
            let scs: Vec<String> = r.all("set-cookie").into_iter().map(|s| s.to_string()).collect();
            let txt = r.into_string().unwrap_or_default();
            Ok((status, txt, scs))
        }
        Err(ureq::Error::Status(code, r)) => {
            let scs: Vec<String> = r.all("set-cookie").into_iter().map(|s| s.to_string()).collect();
            let txt = r.into_string().unwrap_or_default();
            Ok((code, txt, scs))
        }
        Err(e) => Err(friendly_transport_error(&e.to_string())),
    }
}

/// 从整行 Cookie 中移除指定名称
fn cookie_strip(raw: &str, name: &str) -> String {
    let prefix = format!("{}=", name);
    raw.split(';')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.starts_with(&prefix))
        .collect::<Vec<_>>()
        .join("; ")
}

/// 把 Set-Cookie 响应头里的 name=value 合并进整行 Cookie（覆盖同名、补入新增、删除已过期项）
fn cookie_merge(raw: &str, set_cookies: &[String]) -> String {
    let mut pairs: Vec<(String, String)> = raw
        .split(';')
        .filter_map(|part| {
            let p = part.trim();
            let (k, v) = p.split_once('=')?;
            let k = k.trim();
            if k.is_empty() {
                None
            } else {
                Some((k.to_string(), v.trim().to_string()))
            }
        })
        .collect();
    for sc in set_cookies {
        let first = sc.split(';').next().unwrap_or("").trim();
        let Some((k, v)) = first.split_once('=') else { continue };
        let k = k.trim();
        if k.is_empty() {
            continue;
        }
        let lower = sc.to_ascii_lowercase();
        let expired = lower.contains("max-age=0") || lower.contains("max-age=-");
        if let Some(pos) = pairs.iter().position(|(mk, _)| mk == k) {
            if expired {
                pairs.remove(pos);
            } else {
                pairs[pos].1 = v.trim().to_string();
            }
        } else if !expired {
            pairs.push((k.to_string(), v.trim().to_string()));
        }
    }
    pairs.into_iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join("; ")
}

/// 与 http_raw 相同，但 HTTP 4xx/5xx 也返回状态码与响应体（网盘接口常在 400 里带 JSON 业务码）
fn http_raw_any(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> Result<(u16, String), String> {
    let mut req = match method {
        "POST" => agent.post(url),
        "PATCH" => agent.patch(url),
        _ => agent.get(url),
    };
    for (k, v) in headers {
        if !k.is_empty() && !v.is_empty() {
            req = req.set(k, v);
        }
    }
    let resp = match body {
        Some(b) => req.send_string(b),
        None => req.call(),
    };
    match resp {
        Ok(r) => {
            let status = r.status();
            let txt = r.into_string().unwrap_or_default();
            Ok((status, txt))
        }
        Err(ureq::Error::Status(code, r)) => {
            let txt = r.into_string().unwrap_or_default();
            Ok((code, txt))
        }
        Err(e) => Err(friendly_transport_error(&e.to_string())),
    }
}

fn http_json(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> Result<(Value, String), String> {
    let (status, txt, sc) = http_raw(agent, method, url, headers, body)?;
    match serde_json::from_str::<Value>(&txt) {
        Ok(v) => Ok((v, sc)),
        Err(_) => Err(if status >= 400 {
            netdisk_http_error(status, &txt)
        } else {
            "服务返回内容异常（无法解析响应），请稍后重试或重新登录".into()
        }),
    }
}

fn hdr(k: &str, v: &str) -> (String, String) {
    (k.to_string(), v.to_string())
}

// ----------------------------------------------------------------------------
// 夸克 / UC（同一套云盘 API）
// ----------------------------------------------------------------------------
struct Qk {
    api: &'static str,
    prfr: &'static str,
    origin: &'static str,
    ua: &'static str,
    uc: bool,
}

fn qk(p: Platform) -> Qk {
    if p == Platform::Uc {
        Qk {
            api: "https://pc-api.uc.cn/1/clouddrive",
            prfr: "pr=UCBrowser&fr=pc",
            origin: "https://drive.uc.cn",
            ua: UA_WIN,
            uc: true,
        }
    } else {
        Qk {
            api: "https://drive-pc.quark.cn/1/clouddrive",
            prfr: "pr=ucpro&fr=pc",
            origin: "https://pan.quark.cn",
            ua: UA_WIN,
            uc: false,
        }
    }
}

fn qk_ok(v: &Value) -> bool {
    v.get("status").and_then(|x| x.as_i64()) == Some(200) || v.get("code").and_then(|x| x.as_i64()) == Some(0)
}

fn qk_msg(v: &Value) -> String {
    let code = json_error_code(v);
    let status = v
        .get("status")
        .and_then(|x| x.as_i64())
        .filter(|n| (100..=599).contains(n))
        .map(|n| n as u16)
        .unwrap_or(0);
    let code_str = val_str(v, &["error_code", "errorCode", "err_code", "error_key"]);
    let msg = json_error_message(v);
    let missing = find_missing_capacity(v);
    netdisk_error_reason(status, code, &code_str, &msg, missing)
}

fn fmt_size_short(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut n = bytes as f64;
    let mut i = 0usize;
    while n >= 1024.0 && i + 1 < UNITS.len() {
        n /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} B", bytes)
    } else {
        format!("{:.2} {}", n, UNITS[i])
    }
}

fn qk_req(agent: &ureq::Agent, p: Platform, method: &str, path_query: &str, body: Option<Value>) -> Result<Value, String> {
    let q = qk(p);
    let url = format!("{}{}", q.api, path_query);
    let ck = cookie_of(p);
    let mut h = vec![
        hdr("Accept", "application/json, text/plain, */*"),
        hdr("Referer", &format!("{}/", q.origin)),
        hdr("Origin", q.origin),
        hdr("User-Agent", q.ua),
    ];
    if !ck.is_empty() {
        h.push(hdr("Cookie", &ck));
    }
    let body_str;
    if method == "POST" {
        h.push(hdr("Content-Type", "application/json;charset=UTF-8"));
        body_str = body.unwrap_or_else(|| json!({})).to_string();
        let (v, _) = http_json(agent, "POST", &url, &h, Some(&body_str))?;
        Ok(v)
    } else {
        let (v, _) = http_json(agent, "GET", &url, &h, None)?;
        Ok(v)
    }
}

fn qk_list(agent: &ureq::Agent, p: Platform, dir: &str) -> Result<Vec<Entry>, String> {
    let q = qk(p);
    let dir = if dir.is_empty() { "0" } else { dir };
    let mut out: Vec<Entry> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for page in 1..=40 {
        let path = format!(
            "/file/sort?{}&pdir_fid={}&_page={}&_size=50&_fetch_total=1&_fetch_sub_dirs=0&_sort=file_type:asc,updated_at:desc",
            q.prfr, dir, page
        );
        let v = qk_req(agent, p, "GET", &path, None)?;
        if !qk_ok(&v) {
            return Err(format!("{}网盘列目录失败：{}", p.label(), qk_msg(&v)));
        }
        let list = v.pointer("/data/list").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        let mut added = 0;
        for it in &list {
            let fid = val_str(it, &["fid"]);
            if fid.is_empty() || !seen.insert(fid.clone()) {
                continue;
            }
            out.push(Entry {
                id: fid,
                parent: val_str(it, &["pdir_fid"]),
                name: val_str(it, &["file_name", "fname"]),
                size: val_u64(it, &["size"]),
                is_dir: it.get("dir").and_then(|x| x.as_bool()).unwrap_or(false),
                token: String::new(),
                mtime: entry_mtime(it, &["updated_at", "updatedAt", "created_at"]),
            });
            added += 1;
        }
        if list.len() < 50 || added == 0 {
            break;
        }
    }
    Ok(out)
}

/// 请求夸克/UC 下载直链接口：即使 HTTP 400 也解析其中的 JSON 业务码
/// 返回 (直链, 业务码, 错误信息)
fn qk_dl_request(
    agent: &ureq::Agent,
    p: Platform,
    url: &str,
    body: &str,
    ua: &str,
    ck: &str,
) -> Result<(Option<String>, Option<i64>, String), String> {
    let q = qk(p);
    let mut h = vec![
        hdr("Accept", "application/json, text/plain, */*"),
        hdr("Referer", &format!("{}/", q.origin)),
        hdr("Origin", q.origin),
        hdr("User-Agent", ua),
        hdr("Content-Type", "application/json;charset=UTF-8"),
    ];
    if !ck.is_empty() {
        h.push(hdr("Cookie", ck));
    }
    let (status, txt) = http_raw_any(agent, "POST", url, &h, Some(body))?;
    let v: Value = match serde_json::from_str(&txt) {
        Ok(v) => v,
        Err(_) => {
            return Err(format!(
                "{}下载接口返回异常（HTTP {}）：{}",
                p.label(),
                status,
                txt.chars().take(120).collect::<String>()
            ))
        }
    };
    let code = v.get("code").and_then(|x| x.as_i64());
    if status >= 400 || !qk_ok(&v) {
        return Ok((None, code, qk_msg(&v)));
    }
    let arr = v.get("data").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let url = arr
        .iter()
        .find_map(|it| it.get("download_url").and_then(|x| x.as_str()).filter(|s| !s.is_empty()))
        .unwrap_or("")
        .to_string();
    if url.is_empty() {
        return Ok((None, code, "未返回下载直链".to_string()));
    }
    Ok((Some(url), None, String::new()))
}

fn qk_dl_err(p: Platform, code: Option<i64>, msg: &str) -> String {
    if code == Some(23018) {
        return format!(
            "{}限制：该文件超过当前账号的直链下载大小上限（错误码 23018），请用{}官方客户端 / 网页下载此文件，或开通 SVIP 后重试",
            p.label(),
            p.label()
        );
    }
    format!("{}未返回下载直链：{}", p.label(), msg)
}

fn qk_dl(agent: &ureq::Agent, p: Platform, fid: &str) -> Result<DlSpec, String> {
    let body = json!({"fids": [fid]}).to_string();
    let variants = qk_client_variants(p);
    let mut ck = cookie_of(p);
    let mut last = String::new();
    for attempt in 0..2 {
        if attempt > 0 {
            match qk_refresh_cookie(agent, p) {
                Some(c) if c != ck => {
                    ck = c;
                }
                _ => break,
            }
        }
        for (client_ua, ver) in &variants {
            let q = qk(p);
            let primary = if q.uc {
                format!("{}/file/download?entry=ft&fr=pc&pr=UCBrowser", q.api)
            } else {
                format!("{}/file/download?pr=ucpro&fr=pc&sys=win32&ve={}", q.api, ver)
            };
            let mut dl_ua = *client_ua;
            let (mut found, mut code, mut msg) = match qk_dl_request(agent, p, &primary, &body, client_ua, &ck) {
                Ok(v) => v,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            // 触发 23018（大文件直链限制）时，换网页端域名 + 网页 UA 再试一次
            if found.is_none() && code == Some(23018) {
                let alt = if q.uc {
                    format!("{}/file/download?entry=ft&fr=pc&pr=UCBrowser", q.api)
                } else {
                    "https://drive.quark.cn/1/clouddrive/file/download?pr=ucpro&fr=pc&uc_param_str=".to_string()
                };
                if let Ok((u2, c2, m2)) = qk_dl_request(agent, p, &alt, &body, q.ua, &ck) {
                    if u2.is_some() {
                        found = u2;
                        code = None;
                        msg.clear();
                        dl_ua = q.ua;
                    } else if c2.is_some() {
                        code = c2;
                        msg = m2;
                    }
                }
            }
            let url = match found {
                Some(u) => u,
                None => {
                    last = qk_dl_err(p, code, &msg);
                    continue;
                }
            };
            let headers = qk_dl_headers(p, &ck, dl_ua);
            // 直链探活：CDN 按取链时的 UA + Cookie 校验，403/412 表示被风控或会话过期
            match crate::download::probe_size(agent, &url, &headers) {
                Ok(_) => return Ok(DlSpec { url, headers }),
                Err(e) => last = e,
            }
        }
        if !qk_blocked(&last) {
            break;
        }
    }
    Err(qk_dl_fail_msg(p, &last))
}

/// 夸克/UC 下载被 403/412 拦截时的统一说明（普通业务错误原样返回）
fn qk_dl_fail_msg(p: Platform, last: &str) -> String {
    if qk_blocked(last) {
        format!(
            "无法连接下载源：{}（{}下载直链被风控拦截，已自动刷新登录会话重试仍失败；请在「账号」页退出{}后重新登录再试）",
            last,
            p.label(),
            p.label()
        )
    } else if last.is_empty() {
        format!("{}未返回下载直链", p.label())
    } else {
        last.to_string()
    }
}

fn qk_blocked(e: &str) -> bool {
    e.contains("403") || e.contains("412")
}

/// 取链用的客户端 UA 与版本号（夸克：桌面客户端 v3 优先、旧版兜底；UC：网页 UA）
fn qk_client_variants(p: Platform) -> Vec<(&'static str, &'static str)> {
    let q = qk(p);
    if q.uc {
        vec![(UA_WIN, "")]
    } else {
        vec![(UA_QK_CLIENT, "3.24.0"), (UA_QK_CLIENT_LEGACY, "3.23.2")]
    }
}

fn qk_dl_headers(p: Platform, ck: &str, ua: &str) -> Vec<(String, String)> {
    let q = qk(p);
    let mut h = vec![hdr("Referer", &format!("{}/", q.origin)), hdr("User-Agent", ua)];
    if !ck.is_empty() {
        h.push(hdr("Cookie", ck));
    }
    h
}

/// 夸克/UC 会话续签：保留 __pus 等身份凭证、剥掉过期的 __puus，调用 member/config 接口
/// 让服务端下发新的 __puus，合并后写回登录态。成功返回新的整行 Cookie。
fn qk_refresh_cookie(agent: &ureq::Agent, p: Platform) -> Option<String> {
    let raw = cookie_of(p);
    if raw.is_empty() {
        return None;
    }
    let base = cookie_strip(&raw, "__puus");
    let q = qk(p);
    let ua = if q.uc { q.ua } else { UA_QK_CLIENT };
    let referer = format!("{}/", q.origin);
    let mut scs: Vec<String> = Vec::new();
    for path in ["/member", "/config"] {
        let url = format!("{}{}?{}&uc_param_str=", q.api, path, q.prfr);
        let h = vec![
            hdr("Accept", "application/json, text/plain, */*"),
            hdr("Referer", &referer),
            hdr("Origin", q.origin),
            hdr("User-Agent", ua),
            hdr("Cookie", &base),
        ];
        if let Ok((_, _, got)) = http_raw_cookies(agent, "GET", &url, &h, None) {
            scs.extend(got);
        }
    }
    if scs.is_empty() {
        return None;
    }
    let merged = cookie_merge(&raw, &scs);
    if merged == raw || merged.is_empty() {
        return None;
    }
    yunx::update_credential(key_of(p), &merged);
    Some(merged)
}

fn qk_mkdir(agent: &ureq::Agent, p: Platform, parent: &str, name: &str) -> Result<(), String> {
    let q = qk(p);
    let parent = if parent.is_empty() { "0" } else { parent };
    let v = qk_req(
        agent,
        p,
        "POST",
        &format!("/file?{}", q.prfr),
        Some(json!({"pdir_fid": parent, "file_name": name, "dir_path": "", "dir_init_lock": false})),
    )?;
    if qk_ok(&v) {
        Ok(())
    } else {
        Err(format!("{}新建文件夹失败：{}", p.label(), qk_msg(&v)))
    }
}

fn qk_rename(agent: &ureq::Agent, p: Platform, e: &Entry, new_name: &str) -> Result<(), String> {
    let q = qk(p);
    let v = qk_req(
        agent,
        p,
        "POST",
        &format!("/file/rename?{}&uc_param_str=", q.prfr),
        Some(json!({"fid": e.id, "file_name": new_name})),
    )?;
    if qk_ok(&v) {
        Ok(())
    } else {
        Err(format!("{}重命名失败：{}", p.label(), qk_msg(&v)))
    }
}

fn qk_delete(agent: &ureq::Agent, p: Platform, e: &Entry) -> Result<(), String> {
    let q = qk(p);
    let v = qk_req(
        agent,
        p,
        "POST",
        &format!("/file/delete?{}&uc_param_str=", q.prfr),
        Some(json!({"action_type": 2, "filelist": [e.id], "exclude_fids": []})),
    )?;
    if qk_ok(&v) {
        Ok(())
    } else {
        Err(format!("{}删除失败：{}", p.label(), qk_msg(&v)))
    }
}

fn qk_move(agent: &ureq::Agent, p: Platform, entries: &[Entry], dest: &str) -> Result<(), String> {
    if entries.is_empty() {
        return Err("请先选择要移动的文件".into());
    }
    let q = qk(p);
    let to = if dest.trim().is_empty() { "0" } else { dest };
    let fids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
    let v = qk_req(
        agent,
        p,
        "POST",
        &format!("/file/move?{}&uc_param_str=", q.prfr),
        Some(json!({"action_type": 1, "to_pdir_fid": to, "filelist": fids, "exclude_fids": []})),
    )?;
    if qk_ok(&v) {
        Ok(())
    } else {
        Err(format!("{}移动失败：{}", p.label(), qk_msg(&v)))
    }
}

fn qk_create_share(agent: &ureq::Agent, p: Platform, entries: &[Entry], period: u32) -> Result<ShareOut, String> {
    if p == Platform::Uc {
        return Err("UC 网盘创建分享暂未接入，可先在网页端分享".into());
    }
    let q = qk(p);
    let fids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
    if fids.is_empty() {
        return Err("请先选择要分享的文件".into());
    }
    let title = entries.first().map(|e| e.name.clone()).unwrap_or_else(|| "分享文件".into());
    // 夸克：expired_type 1 = 永久有效（URL 类型 1 = 公开链接，提取码由服务端按需生成）
    let _ = period;
    let v = qk_req(
        agent,
        p,
        "POST",
        &format!("/share?{}&uc_param_str=", q.prfr),
        Some(json!({
            "fid_list": fids,
            "title": title,
            "url_type": 1,
            "passcode": "",
            "expired_type": 1,
            "support_error_code": ["41060"]
        })),
    )?;
    if !qk_ok(&v) {
        return Err(format!("{}创建分享失败：{}", p.label(), qk_msg(&v)));
    }
    let task_id = val_str(v.get("data").unwrap_or(&Value::Null), &["task_id"]);
    if task_id.is_empty() {
        return Err(format!("{}创建分享失败：未返回任务 ID", p.label()));
    }
    let mut share_id = String::new();
    for _ in 0..15 {
        std::thread::sleep(std::time::Duration::from_millis(350));
        let tv = qk_req(agent, p, "GET", &format!("/task?{}&task_id={}&retry_index=0", q.prfr, enc(&task_id)), None)?;
        if let Some(data) = tv.get("data") {
            if data.get("status").and_then(|x| x.as_i64()) == Some(2) {
                share_id = val_str(data, &["share_id"]);
                if !share_id.is_empty() {
                    break;
                }
            }
        }
    }
    if share_id.is_empty() {
        return Err(format!("{}创建分享超时，请稍后重试", p.label()));
    }
    let iv = qk_req(
        agent,
        p,
        "POST",
        &format!("/share/password?{}&uc_param_str=", q.prfr),
        Some(json!({"share_id": share_id})),
    )?;
    let d = iv.get("data").unwrap_or(&Value::Null);
    let url = val_str(d, &["share_url"]);
    if url.is_empty() {
        return Err(format!("{}创建分享失败：未返回分享链接", p.label()));
    }
    let pwd = val_str(d, &["passcode"]);
    Ok(ShareOut { url, pwd, period_days: 0 })
}

fn qk_share_parse(agent: &ureq::Agent, p: Platform, text: &str, parsed: &yunx::Parsed) -> Result<(ShareCtx, Vec<Entry>), String> {
    let q = qk(p);
    let pwd_id = share_seg(&parsed.url);
    if pwd_id.is_empty() {
        return Err(format!("不是有效的{}分享链接（缺少 /s/<id>）", p.label()));
    }
    let token_body = if q.uc {
        json!({"pwd_id": pwd_id, "passcode": parsed.passcode, "share_for_transfer": true})
    } else {
        json!({"pwd_id": pwd_id, "passcode": parsed.passcode, "support_visit_limit_private_share": true})
    };
    let v = qk_req(agent, p, "POST", &format!("/share/sharepage/token?{}", q.prfr), Some(token_body))?;
    if !qk_ok(&v) {
        return Err(format!("{}分享校验失败：{}", p.label(), qk_msg(&v)));
    }
    let stoken = v.pointer("/data/stoken").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if stoken.is_empty() {
        return Err(format!("{}未返回 stoken", p.label()));
    }
    let mut ctx = ShareCtx {
        platform: p,
        url: parsed.url.clone(),
        pwd_id,
        passcode: parsed.passcode.clone(),
        stoken,
        extra: String::new(),
    };
    let _ = text;
    let files = qk_share_list(agent, &mut ctx, "")?;
    Ok((ctx, files))
}

fn qk_share_list(agent: &ureq::Agent, ctx: &mut ShareCtx, dir: &str) -> Result<Vec<Entry>, String> {
    let p = ctx.platform;
    let q = qk(p);
    let pdir = if dir.is_empty() { "0" } else { dir };
    let out: Vec<Entry>;
    if q.uc {
        let path = format!(
            "/share/sharepage/v2/detail?{}&ve=2.5.20",
            q.prfr
        );
        let mut body = json!({
            "pwd_id": ctx.pwd_id, "passcode": ctx.passcode, "force": 0, "page": 1, "size": 100,
            "fetch_banner": 1, "fetch_share": 1, "fetch_total": 1,
            "sort": "file_type:asc,file_name:asc", "banner_platform": "other", "web_platform": "windows",
            "fetch_error_background": 1
        });
        if pdir != "0" {
            body["pdir_fid"] = json!(pdir);
        }
        let v = qk_req(agent, p, "POST", &path, Some(body))?;
        if !qk_ok(&v) {
            return Err(format!("获取 UC 分享列表失败：{}", qk_msg(&v)));
        }
        let arr = v
            .pointer("/data/detail_info/list")
            .or_else(|| v.pointer("/data/list"))
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default();
        out = arr.iter().filter_map(share_entry_from).collect();
    } else {
        let path = format!(
            "/share/sharepage/detail?{}&pwd_id={}&stoken={}&pdir_fid={}&force=0&_page=1&_size=100&_fetch_banner=0&_fetch_share=1&_fetch_total=1&_sort=file_type:asc,updated_at:desc",
            q.prfr,
            enc(&ctx.pwd_id),
            enc(&ctx.stoken),
            pdir
        );
        let v = qk_req(agent, p, "GET", &path, None)?;
        if !qk_ok(&v) {
            return Err(format!("获取夸克分享列表失败：{}", qk_msg(&v)));
        }
        let arr = v.pointer("/data/list").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        out = arr.iter().filter_map(share_entry_from).collect();
    }
    Ok(out)
}

fn share_entry_from(it: &Value) -> Option<Entry> {
    let fid = val_str(it, &["fid", "file_id"]);
    if fid.is_empty() {
        return None;
    }
    let name = val_str(it, &["file_name", "file_name_all", "fname", "name"]);
    let is_dir = it
        .get("dir")
        .and_then(|x| x.as_bool())
        .or_else(|| it.get("isdir").and_then(|x| x.as_i64()).map(|n| n == 1))
        .unwrap_or(false);
    Some(Entry {
        id: fid,
        parent: val_str(it, &["pdir_fid"]),
        name: if name.is_empty() { "未命名".into() } else { name },
        size: val_u64(it, &["size", "file_size"]),
        is_dir,
        token: val_str(it, &["share_fid_token", "fid_token"]),
        mtime: entry_mtime(it, &["updated_at", "updatedAt", "created_at"]),
    })
}

fn qk_share_dl(agent: &ureq::Agent, ctx: &ShareCtx, e: &Entry) -> Result<DlSpec, String> {
    let p = ctx.platform;
    let q = qk(p);
    if cookie_of(p).is_empty() {
        return Err(format!("{}分享下载需要先在账号页登录", p.label()));
    }
    let body = json!({
        "fids": [e.id], "fids_token": [e.token], "pwd_id": ctx.pwd_id, "stoken": ctx.stoken,
        "speedup_session": "", "token": ""
    })
    .to_string();
    let variants = qk_client_variants(p);
    let mut ck = cookie_of(p);
    let mut last = String::new();
    for attempt in 0..2 {
        if attempt > 0 {
            match qk_refresh_cookie(agent, p) {
                Some(c) if c != ck => ck = c,
                _ => break,
            }
        }
        for (client_ua, ver) in &variants {
            let path = if q.uc {
                "/file/download?entry=ft&fr=pc&pr=UCBrowser".to_string()
            } else {
                format!("/file/download?pr=ucpro&fr=pc&sys=win32&ve={}", ver)
            };
            let url_full = format!("{}{}", q.api, path);
            let (found, code, msg) = match qk_dl_request(agent, p, &url_full, &body, client_ua, &ck) {
                Ok(v) => v,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            let url = match found {
                Some(u) => u,
                None => {
                    last = qk_dl_err(p, code, &msg);
                    continue;
                }
            };
            let headers = qk_dl_headers(p, &ck, client_ua);
            match crate::download::probe_size(agent, &url, &headers) {
                Ok(_) => return Ok(DlSpec { url, headers }),
                Err(e) => last = e,
            }
        }
        if !qk_blocked(&last) {
            break;
        }
    }
    Err(qk_dl_fail_msg(p, &last))
}

fn qk_share_save(agent: &ureq::Agent, ctx: &ShareCtx, entries: &[Entry], to_dir: &str) -> Result<(), String> {
    let p = ctx.platform;
    let q = qk(p);
    if cookie_of(p).is_empty() {
        return Err(format!("{}转存需要先在账号页登录", p.label()));
    }
    let to_dir = if to_dir.is_empty() { "0" } else { to_dir };
    let fids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
    let toks: Vec<String> = entries.iter().map(|e| e.token.clone()).collect();
    let body = json!({
        "pwd_id": ctx.pwd_id, "stoken": ctx.stoken, "pdir_fid": "0", "to_pdir_fid": to_dir,
        "fid_list": fids, "fid_token_list": toks, "scene": "link"
    });
    let v = qk_req(agent, p, "POST", &format!("/share/sharepage/save?{}", q.prfr), Some(body))?;
    if qk_ok(&v) {
        Ok(())
    } else {
        Err(format!("{}转存失败：{}", p.label(), qk_msg(&v)))
    }
}

// ----------------------------------------------------------------------------
// 123 云盘
// ----------------------------------------------------------------------------
const P123_API: &str = "https://yun.123pan.cn";
const P123_SIGN_TABLE: &[u8; 26] = b"adefghlmyijnopkqrstubcvwsz";

fn p123_token(cookie: &str) -> String {
    let c = cookie.trim();
    if let Some(v) = c.strip_prefix("authorToken=") {
        return v.trim().to_string();
    }
    if c.contains("authorToken=") {
        for part in c.split(';') {
            let kv = part.trim();
            if let Some(v) = kv.strip_prefix("authorToken=") {
                return v.trim().to_string();
            }
        }
    }
    c.to_string()
}

fn p123_sign(path: &str) -> (String, String) {
    let ts = now_secs();
    let (y, mo, d, h, mi, _) = civil((ts + 57600) as i64);
    let minute = format!("{:04}{:02}{:02}{:02}{:02}", y, mo, d, h, mi);
    let mut sub = String::new();
    for ch in minute.chars() {
        let idx = ch.to_digit(10).unwrap_or(0) as usize;
        sub.push(P123_SIGN_TABLE[idx] as char);
    }
    let auth_key = crc32_hex(&sub);
    let random = (now_ms() * 7 + 13) % 10_000_000;
    let data = format!("{}|{}|{}|web|3|{}", ts, random, path, auth_key);
    let auth_value = format!("{}-{}-{}", ts, random, crc32_hex(&data));
    (auth_key, auth_value)
}

fn p123_req(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    sign_path: &str,
    token: &str,
    platform: &str,
    app_version: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    let (ak, av) = p123_sign(sign_path);
    let uuid = format!("{:016x}{:016x}", now_ms(), (now_ms() as u32).wrapping_mul(2654435761));
    let mut h = vec![
        hdr("platform", platform),
        hdr("app-version", app_version),
        hdr("authorization", &format!("Bearer {}", token)),
        hdr("loginuuid", &uuid),
        hdr("auth-key", &ak),
        hdr("auth-value", &av),
        hdr("User-Agent", UA_WIN),
        hdr("Accept", "application/json, text/plain, */*"),
    ];
    let body_str;
    if method == "POST" {
        h.push(hdr("Content-Type", "application/json;charset=UTF-8"));
        body_str = body.unwrap_or_else(|| json!({})).to_string();
        let (v, _) = http_json(agent, "POST", url, &h, Some(&body_str))?;
        Ok(v)
    } else {
        let (v, _) = http_json(agent, "GET", url, &h, None)?;
        Ok(v)
    }
}

fn p123_check(v: &Value, fallback: &str) -> Result<(), String> {
    let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(-1);
    if code == 0 || code == 200 {
        Ok(())
    } else {
        let msg = v.get("message").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).unwrap_or(fallback);
        Err(format!("{}（code={}）", msg, code))
    }
}

fn p123_entry(it: &Value) -> Option<Entry> {
    let fid = val_str(it, &["FileId", "fileId"]);
    if fid.is_empty() {
        return None;
    }
    let typ = val_u64(it, &["Type", "type"]);
    Some(Entry {
        id: fid,
        parent: val_str(it, &["ParentFileId", "parentFileId"]),
        name: val_str(it, &["FileName", "fileName"]),
        size: val_u64(it, &["Size", "size"]),
        is_dir: typ == 1,
        token: format!(
            "{}|{}|{}",
            val_str(it, &["S3KeyFlag", "s3keyFlag"]),
            val_str(it, &["Etag", "etag"]),
            val_str(it, &["StorageNode", "storageNode"])
        ),
        mtime: entry_mtime(it, &["UpdateAt", "updateAt", "UpdatedAt", "updatedAt", "CreateAt", "createAt"]),
    })
}

fn p123_decode_url(raw: &str) -> Option<String> {
    let t = raw.trim();
    if !t.contains("://") {
        let d = b64_decode(t)?;
        let s = String::from_utf8_lossy(&d).to_string();
        return if s.starts_with("http") { Some(s) } else { None };
    }
    let idx = t.find("params=")?;
    let params = t[idx + 7..].split('&').next().unwrap_or("");
    let d = b64_decode(params)?;
    Some(String::from_utf8_lossy(&d).to_string())
}

fn p123_follow_redirect(agent: &ureq::Agent, url: &str) -> String {
    let mut cur = url.to_string();
    for _ in 0..5 {
        let (_, txt, _) = match http_raw(
            agent,
            "GET",
            &cur,
            &[hdr("Referer", "https://yun.123pan.cn/"), hdr("User-Agent", "Dart/3.12 (dart:io)")],
            None,
        ) {
            Ok(x) => x,
            Err(_) => break,
        };
        let t = txt.trim_start();
        if !t.starts_with('{') || txt.len() > 8192 {
            break;
        }
        let next = serde_json::from_str::<Value>(&txt)
            .ok()
            .and_then(|v| v.pointer("/data/redirect_url").and_then(|x| x.as_str()).map(|s| s.to_string()))
            .unwrap_or_default();
        if next.is_empty() {
            break;
        }
        cur = next;
    }
    cur
}

fn p123_list(agent: &ureq::Agent, token: &str, dir: &str) -> Result<Vec<Entry>, String> {
    let parent = if dir.is_empty() { "0" } else { dir };
    let url = format!(
        "{}/b/api/file/list/new?driveId=0&limit=100&next=0&orderBy=update_time&orderDirection=desc&parentFileId={}&trashed=false&SearchData=&Page=1&OnlyLookAbnormalFile=0&event=homeListFile&operateType=1&inDirectSpace=false",
        P123_API, parent
    );
    let v = p123_req(agent, "GET", &url, "/b/api/file/list/new", token, "web", "3", None)?;
    p123_check(&v, "获取 123 云盘文件列表失败")?;
    let arr = v.pointer("/data/InfoList").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    Ok(arr.iter().filter_map(p123_entry).collect())
}

fn p123_dl(agent: &ureq::Agent, token: &str, e: &Entry) -> Result<DlSpec, String> {
    let parts: Vec<&str> = e.token.split('|').collect();
    let s3 = parts.first().copied().unwrap_or("");
    let etag = parts.get(1).copied().unwrap_or("");
    let body = json!({
        "driveId": 0, "etag": etag, "fileId": e.id.parse::<i64>().unwrap_or(0),
        "s3keyFlag": s3, "type": 0, "fileName": e.name, "size": e.size
    });
    let v = p123_req(agent, "POST", &format!("{}/api/file/download_info", P123_API), "/api/file/download_info", token, "web", "3", Some(body))?;
    p123_check(&v, "获取 123 云盘下载链接失败")?;
    let raw = val_str(v.get("data").unwrap_or(&Value::Null), &["DownloadUrl"]);
    if raw.is_empty() {
        return Err("123 云盘未返回下载链接".into());
    }
    let decoded = p123_decode_url(&raw).unwrap_or(raw);
    let url = p123_follow_redirect(agent, &decoded);
    Ok(DlSpec {
        url,
        headers: vec![hdr("Referer", "https://yun.123pan.cn/"), hdr("User-Agent", UA_WIN)],
    })
}

fn p123_mkdir(agent: &ureq::Agent, token: &str, parent: &str, name: &str) -> Result<(), String> {
    let body = json!({
        "driveId": 0, "parentFileId": if parent.is_empty() { 0 } else { parent.parse::<i64>().unwrap_or(0) },
        "fileName": name, "size": 0, "type": 1, "etag": "", "duplicate": 1, "NotReuse": true, "RequestSource": Value::Null
    });
    let v = p123_req(agent, "POST", &format!("{}/b/api/file/upload_request", P123_API), "/b/api/file/upload_request", token, "web", "3", Some(body))?;
    p123_check(&v, "新建文件夹失败")
}

fn p123_rename(agent: &ureq::Agent, token: &str, e: &Entry, new_name: &str) -> Result<(), String> {
    let body = json!({
        "driveId": 0, "fileId": e.id.parse::<i64>().unwrap_or(0), "fileName": new_name,
        "duplicate": 1, "event": "fileRename", "operatePlace": "right", "RequestSource": Value::Null
    });
    let v = p123_req(agent, "POST", &format!("{}/b/api/file/rename", P123_API), "/b/api/file/rename", token, "web", "3", Some(body))?;
    p123_check(&v, "重命名失败")
}

fn p123_delete(agent: &ureq::Agent, token: &str, e: &Entry) -> Result<(), String> {
    let parts: Vec<&str> = e.token.split('|').collect();
    let body = json!({
        "driveId": 0,
        "fileTrashInfoList": [{
            "FileId": e.id.parse::<i64>().unwrap_or(0), "FileName": e.name,
            "Type": if e.is_dir { 1 } else { 0 }, "Size": e.size,
            "S3KeyFlag": parts.first().copied().unwrap_or(""), "Etag": parts.get(1).copied().unwrap_or("")
        }],
        "operation": true, "event": "intoRecycle", "operatePlace": 1, "safeBox": false
    });
    let v = p123_req(agent, "POST", &format!("{}/b/api/file/trash", P123_API), "/b/api/file/trash", token, "web", "3", Some(body))?;
    p123_check(&v, "删除失败")
}

fn p123_share_parse(agent: &ureq::Agent, parsed: &yunx::Parsed) -> Result<(ShareCtx, Vec<Entry>), String> {
    let raw = share_seg(&parsed.url);
    let raw = raw.trim_end_matches(".html").to_string();
    let (key, pwd_in_url) = match raw.find('-') {
        Some(i) => (raw[..i].to_string(), raw[i + 1..].to_string()),
        None => (raw.clone(), String::new()),
    };
    let mut passcode = parsed.passcode.clone();
    if passcode.is_empty() {
        passcode = pwd_in_url;
    }
    if key.is_empty() {
        return Err("不是有效的 123 云盘分享链接（缺少 /s/<key>）".into());
    }
    let mut ctx = ShareCtx {
        platform: Platform::Pan123,
        url: parsed.url.clone(),
        pwd_id: key,
        passcode,
        stoken: String::new(),
        extra: String::new(),
    };
    let files = p123_share_list(agent, &mut ctx, "0")?;
    Ok((ctx, files))
}

fn p123_share_list(agent: &ureq::Agent, ctx: &mut ShareCtx, dir: &str) -> Result<Vec<Entry>, String> {
    let parent = if dir.is_empty() { "0" } else { dir };
    let mut url = format!(
        "{}/b/api/share/get?limit=100&next=0&orderBy=file_name&orderDirection=asc&shareKey={}&ParentFileId={}&Page=1",
        P123_API,
        enc(&ctx.pwd_id),
        parent
    );
    if !ctx.passcode.is_empty() {
        url.push_str(&format!("&SharePwd={}", enc(&ctx.passcode)));
    }
    let h = vec![hdr("User-Agent", "Dart/3.12 (dart:io)")];
    let (v, _) = http_json(agent, "GET", &url, &h, None)?;
    p123_check(&v, "获取 123 分享列表失败")?;
    let data = v.get("data").cloned().unwrap_or(Value::Null);
    if data.get("Expired").and_then(|x| x.as_bool()).unwrap_or(false) {
        return Err("分享已失效".into());
    }
    let arr = data.get("InfoList").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    Ok(arr.iter().filter_map(p123_entry).collect())
}

fn p123_share_dl(agent: &ureq::Agent, ctx: &ShareCtx, e: &Entry) -> Result<DlSpec, String> {
    let token = p123_token(&cookie_of(Platform::Pan123));
    if token.is_empty() {
        return Err("123 云盘分享下载需要先在账号页登录".into());
    }
    let parts: Vec<&str> = e.token.split('|').collect();
    let body = json!({
        "ShareKey": ctx.pwd_id, "FileID": e.id, "S3KeyFlag": parts.first().copied().unwrap_or(""),
        "Size": e.size, "Etag": parts.get(1).copied().unwrap_or("")
    });
    let v = p123_req(
        agent,
        "POST",
        "https://www.123865.com/b/api/share/download/info",
        "/b/api/share/download/info",
        &token,
        "android",
        "39",
        Some(body),
    )?;
    p123_check(&v, "获取 123 分享下载链接失败")?;
    let raw = val_str(v.get("data").unwrap_or(&Value::Null), &["DownloadURL"]);
    if raw.is_empty() {
        return Err("123 云盘未返回下载链接".into());
    }
    let decoded = p123_decode_url(&raw).unwrap_or(raw);
    let url = p123_follow_redirect(agent, &decoded);
    Ok(DlSpec {
        url,
        headers: vec![hdr("Referer", "https://yun.123pan.cn/"), hdr("User-Agent", UA_WIN)],
    })
}

fn p123_share_save(agent: &ureq::Agent, ctx: &ShareCtx, entries: &[Entry], to_dir: &str) -> Result<(), String> {
    let token = p123_token(&cookie_of(Platform::Pan123));
    if token.is_empty() {
        return Err("123 云盘转存需要先在账号页登录".into());
    }
    let parent = if to_dir.is_empty() { 0 } else { to_dir.parse::<i64>().unwrap_or(0) };
    for e in entries {
        let parts: Vec<&str> = e.token.split('|').collect();
        let s3 = parts.first().copied().unwrap_or("");
        let etag = parts.get(1).copied().unwrap_or("");
        let node = parts.get(2).copied().unwrap_or("");
        let share_id = s3.split('-').next().unwrap_or("");
        if share_id.is_empty() {
            return Err("无法识别 123 分享 ID".into());
        }
        let fid = e.id.parse::<i64>().unwrap_or(0);
        let body = json!({
            "fileList": [{
                "fileID": fid, "fileId": fid, "size": e.size, "etag": etag, "type": if e.is_dir { 1 } else { 0 },
                "parentFileID": parent, "parentFileId": parent, "fileName": e.name, "driveID": 0, "driveId": 0,
                "s3keyFlag": s3, "S3KeyFlag": s3, "StorageNode": node
            }],
            "shareKey": ctx.pwd_id, "sharePwd": ctx.passcode, "currentLevel": 1, "superAdmin": Value::Null
        });
        let url = format!("https://{}.mshare.123pan.cn/b/api/restful/goapi/v1/file/copy/save", share_id);
        let uuid = format!("{:016x}", now_ms());
        let h = vec![
            hdr("Authorization", &format!("Bearer {}", token)),
            hdr("LoginUuid", &uuid),
            hdr("platform", "web"),
            hdr("Content-Type", "application/json;charset=UTF-8"),
            hdr("User-Agent", "Dart/3.12 (dart:io)"),
        ];
        let (v, _) = http_json(agent, "POST", &url, &h, Some(&body.to_string()))?;
        p123_check(&v, "转存失败")?;
    }
    Ok(())
}

// ----------------------------------------------------------------------------
// 百度网盘
// ----------------------------------------------------------------------------
const BAIDU_APPID: &str = "250528";

// ---- 百度网盘 pan 会话 Cookie 补齐 -------------------------------------------
// 网页登录刚完成时凭据里只有 passport 域下发的 BDUSS/STOKEN 等 Cookie；pan.baidu.com 自己的会话
// Cookie（PANPSC 等）要在访问 pan.baidu.com 走一次 SSO 302 跳转链后由 Set-Cookie 下发，
// 缺少它时 /api/list、/api/create 等接口一律返回 errno=-6。

/// 解析一行 Set-Cookie 的 name=value 并应用到键值表（删除型指令则移除）；返回是否应用成功
fn cookie_jar_apply(jar: &mut Vec<(String, String)>, set_cookie: &str) -> bool {
    let first = set_cookie.split(';').next().unwrap_or("").trim();
    let eq = match first.find('=') {
        Some(i) if i > 0 => i,
        _ => return false,
    };
    let name = first[..eq].trim().to_string();
    let value = first[eq + 1..].trim().to_string();
    let low = set_cookie.to_ascii_lowercase();
    let clearing = value.is_empty()
        || low.contains("max-age=0")
        || low.contains("max-age=-")
        || low.contains("1900")
        || low.contains("1970")
        || low.contains("1969");
    if let Some(pos) = jar.iter().position(|(k, _)| *k == name) {
        if clearing {
            jar.remove(pos);
        } else {
            jar[pos].1 = value;
        }
        return true;
    }
    if clearing {
        return false;
    }
    jar.push((name, value));
    true
}

fn cookie_jar_header(jar: &[(String, String)]) -> String {
    jar.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join("; ")
}

/// 把 Location 解析成绝对地址（支持绝对 / 协议相对 / 站内相对路径）
fn resolve_location(base: &str, loc: &str) -> String {
    let loc = loc.trim();
    if loc.starts_with("http://") || loc.starts_with("https://") {
        return loc.to_string();
    }
    let scheme_end = base.find("://").map(|i| i + 3).unwrap_or(0);
    let host_end = base[scheme_end..].find('/').map(|i| scheme_end + i).unwrap_or(base.len());
    if loc.starts_with("//") {
        format!("{}:{}", &base[..scheme_end.saturating_sub(3)], loc)
    } else if loc.starts_with('/') {
        format!("{}{}", &base[..host_end], loc)
    } else {
        let path = &base[host_end..];
        let dir = match path.rfind('/') {
            Some(i) => &path[..=i],
            None => "/",
        };
        format!("{}{}{}", &base[..host_end], dir, loc)
    }
}

/// 走一次 pan.baidu.com SSO 跳转链，收集沿途 Set-Cookie，返回补齐后的整行 Cookie；无变化返回空串
fn baidu_bootstrap(cookie: &str) -> String {
    let ag = ureq::AgentBuilder::new().redirects(0).timeout(std::time::Duration::from_secs(12)).build();
    let mut jar: Vec<(String, String)> = Vec::new();
    for pt in cookie.split(';') {
        let t = pt.trim();
        if t.is_empty() {
            continue;
        }
        if let Some(i) = t.find('=') {
            if i > 0 {
                jar.push((t[..i].trim().to_string(), t[i + 1..].trim().to_string()));
            }
        }
    }
    if jar.is_empty() {
        return String::new();
    }
    let mut changed = false;
    let mut url = "https://pan.baidu.com/".to_string();
    for _ in 0..12 {
        let ck = cookie_jar_header(&jar);
        let resp = ag
            .get(&url)
            .set("Cookie", &ck)
            .set("User-Agent", UA_WIN)
            .set("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
            .set("Accept-Language", "zh-CN,zh;q=0.9")
            .call();
        let r = match resp {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(_) => break,
        };
        let status = r.status();
        let loc = r.header("location").unwrap_or("").to_string();
        let scs: Vec<String> = r.all("set-cookie").into_iter().map(|s| s.to_string()).collect();
        let _ = r.into_string();
        for sc in scs {
            if cookie_jar_apply(&mut jar, &sc) {
                changed = true;
            }
        }
        if (300..400).contains(&status) && !loc.is_empty() {
            let next = resolve_location(&url, &loc);
            let host = next
                .split("://")
                .nth(1)
                .unwrap_or("")
                .split('/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            // 只跟随百度自家域名，避免把凭据带去第三方
            if host == "baidu.com" || host.ends_with(".baidu.com") {
                url = next;
                continue;
            }
        }
        break;
    }
    if changed {
        cookie_jar_header(&jar)
    } else {
        String::new()
    }
}

/// 百度网盘操作前确保 Cookie 带有 pan 会话（缺 PANPSC 时自动补一次，并回写保存）
fn baidu_cookie_ready(cookie: &str) -> String {
    let has_pansc = cookie.split(';').any(|p| {
        let t = p.trim();
        t.starts_with("PANPSC=") && t.len() > "PANPSC=".len()
    });
    if has_pansc {
        return cookie.to_string();
    }
    let merged = baidu_bootstrap(cookie);
    if merged.is_empty() || !merged.contains("BDUSS=") {
        return cookie.to_string();
    }
    if merged != cookie {
        yunx::update_credential("baidu", &merged);
    }
    merged
}

fn baidu_bdstoken(agent: &ureq::Agent, cookie: &str) -> Result<String, String> {
    let url = format!(
        "https://pan.baidu.com/api/gettemplatevariable?clienttype=0&app_id={}&web=1&fields=%5B%22bdstoken%22%5D",
        BAIDU_APPID
    );
    let h = vec![
        hdr("Cookie", cookie),
        hdr("User-Agent", UA_WIN),
        hdr("Referer", "https://pan.baidu.com/"),
        hdr("Accept", "*/*"),
    ];
    let mut tok = String::new();
    if let Ok((v, _)) = http_json(agent, "GET", &url, &h, None) {
        tok = baidu_pick_field(&v, &["bdstoken"]);
    }
    // 模板变量接口取不到时，用网页端同款 loginStatus 拿 login_info.bdstoken（没有 bdstoken 列目录会 errno=-6）
    if tok.is_empty() {
        if let Ok(v) = baidu_login_status_resp(agent, cookie) {
            tok = baidu_pick_field(&v, &["bdstoken"]);
        }
    }
    Ok(tok)
}

fn baidu_get(agent: &ureq::Agent, url: &str, cookie: &str) -> Result<Value, String> {
    let h = vec![
        hdr("Cookie", cookie),
        hdr("User-Agent", UA_WIN),
        hdr("Referer", "https://pan.baidu.com/disk/main"),
        hdr("Accept", "*/*"),
    ];
    let (v, _) = http_json(agent, "GET", url, &h, None)?;
    Ok(v)
}

fn baidu_form(agent: &ureq::Agent, url: &str, cookie: &str, cookie_extra: &str, body: &str) -> Result<Value, String> {
    let ck = if cookie_extra.is_empty() || cookie.contains("BDCLND=") {
        cookie.to_string()
    } else {
        format!("{}; BDCLND={}", cookie, cookie_extra)
    };
    let h = vec![
        hdr("Cookie", &ck),
        hdr("User-Agent", UA_WIN),
        hdr("Referer", "https://pan.baidu.com/disk/main"),
        hdr("Origin", "https://pan.baidu.com"),
        hdr("Content-Type", "application/x-www-form-urlencoded; charset=UTF-8"),
    ];
    let (v, _) = http_json(agent, "POST", url, &h, Some(body))?;
    Ok(v)
}

fn baidu_list(agent: &ureq::Agent, cookie: &str, dir: &str) -> Result<Vec<Entry>, String> {
    let token = baidu_bdstoken(agent, cookie).unwrap_or_default();
    let dir = if dir.is_empty() { "/" } else { dir };
    let mut url = format!(
        "https://pan.baidu.com/api/list?clienttype=0&app_id={}&web=1&channel=chunlei&showempty=0&order=time&desc=1&dir={}&num=100&page=1",
        BAIDU_APPID,
        enc(dir)
    );
    if !token.is_empty() {
        url.push_str(&format!("&bdstoken={}", token));
    }
    let v = baidu_get(agent, &url, cookie)?;
    let errno = v.get("errno").and_then(|x| x.as_i64()).unwrap_or(0);
    if errno != 0 {
        return Err(format!("百度网盘列目录失败（errno={}）", errno));
    }
    let arr = v.get("list").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    Ok(arr
        .iter()
        .filter_map(|it| {
            let path = val_str(it, &["path"]);
            let fs_id = val_str(it, &["fs_id"]);
            if path.is_empty() && fs_id.is_empty() {
                return None;
            }
            let is_dir = val_u64(it, &["isdir"]) == 1;
            Some(Entry {
                id: if is_dir { path.clone() } else { fs_id.clone() },
                // 百度分享 / 移动等接口需要 fs_id：文件存在 id，目录的 id 是路径，这里把 fs_id 放在 parent 里备用
                parent: fs_id.clone(),
                name: val_str(it, &["server_filename"]),
                size: val_u64(it, &["size"]),
                is_dir,
                token: path,
                mtime: entry_mtime(it, &["server_mtime", "server_ctime", "local_mtime"]),
            })
        })
        .collect())
}

fn baidu_dlink(agent: &ureq::Agent, cookie: &str, path: &str) -> Result<DlSpec, String> {
    let time = now_secs();
    let url = format!(
        "https://d.pcs.baidu.com/rest/2.0/pcs/file?method=locatedownload&app_id={}&clienttype=17&ver=4.0&ant=1&check_blue=1&es=1&esl=1&apn_id=1_-1&freeisp=0&queryfree=0&use=1&dtype=1&eck=1&ehps=1&err_ver=1.0&network_type=WIFI&channel=0&path={}&time={}&rand=5ed606e9da222cde0474cdf70eda884b&devuid=0F1E9FC2E084472DA5A61C4CF4C759AF&cuid=0F1E9FC2E084472DA5A61C4CF4C759AF&deviceid=348642637967375013&psign=860a071f77c860e8cea06e4e54c518f3&version=2.2.111.34&version_app=12.24.6&vip=0",
        BAIDU_APPID,
        enc(path),
        time
    );
    let h = vec![
        hdr("Cookie", cookie),
        hdr("User-Agent", UA_BAIDU_APP),
        hdr("Content-Type", "application/x-www-form-urlencoded"),
    ];
    let (v, _) = http_json(agent, "POST", &url, &h, Some("0"))?;
    let errno = v.get("errno").and_then(|x| x.as_i64()).unwrap_or(0);
    if errno != 0 {
        return Err(format!("百度网盘获取下载直链失败（errno={}）", errno));
    }
    let arr = v.get("urls").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let mut picked = String::new();
    for it in &arr {
        if val_u64(it, &["encrypt"]) == 0 {
            let u = val_str(it, &["url"]);
            if !u.is_empty() {
                picked = u;
                if picked.starts_with("https") {
                    break;
                }
            }
        }
    }
    if picked.is_empty() {
        picked = arr.iter().map(|it| val_str(it, &["url"])).find(|u| u.starts_with("https")).unwrap_or_default();
    }
    if picked.is_empty() {
        return Err("百度网盘未返回下载链接".into());
    }
    Ok(DlSpec {
        url: picked,
        headers: vec![
            hdr("Cookie", cookie),
            hdr("User-Agent", UA_BAIDU_APP),
            hdr("Referer", "https://pan.baidu.com/"),
        ],
    })
}

fn baidu_mkdir(agent: &ureq::Agent, cookie: &str, parent: &str, name: &str) -> Result<(), String> {
    let token = baidu_bdstoken(agent, cookie)?;
    let parent = if parent.is_empty() { "/" } else { parent };
    let path = format!("{}/{}", parent.trim_end_matches('/'), name);
    let body = format!("path={}&isdir=1&size&block_list=%5B%5D&method=post&dataType=json", enc(&path));
    let url = format!(
        "https://pan.baidu.com/api/create?a=commit&channel=chunlei&web=1&app_id={}&clienttype=0&bdstoken={}",
        BAIDU_APPID, token
    );
    let v = baidu_form(agent, &url, cookie, "", &body)?;
    if v.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1) == 0 {
        Ok(())
    } else {
        Err(format!("百度网盘新建文件夹失败（errno={}）", v.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1)))
    }
}

fn baidu_rename(agent: &ureq::Agent, cookie: &str, e: &Entry, new_name: &str) -> Result<(), String> {
    let token = baidu_bdstoken(agent, cookie)?;
    let fl = json!([{"path": e.token, "newname": new_name}]).to_string();
    let body = format!("filelist={}", enc(&fl));
    let url = format!(
        "https://pan.baidu.com/api/filemanager?async=0&onnest=fail&opera=rename&bdstoken={}&clienttype=0&app_id={}&web=1",
        token, BAIDU_APPID
    );
    let v = baidu_form(agent, &url, cookie, "", &body)?;
    if v.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1) == 0 {
        Ok(())
    } else {
        Err(format!("百度网盘重命名失败（errno={}）", v.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1)))
    }
}

fn baidu_delete(agent: &ureq::Agent, cookie: &str, e: &Entry) -> Result<(), String> {
    let token = baidu_bdstoken(agent, cookie)?;
    let fl = json!([e.token]).to_string();
    let body = format!("filelist={}", enc(&fl));
    let url = format!(
        "https://pan.baidu.com/api/filemanager?async=2&onnest=fail&opera=delete&bdstoken={}&newVerify=1&clienttype=0&app_id={}&web=1",
        token, BAIDU_APPID
    );
    let v = baidu_form(agent, &url, cookie, "", &body)?;
    if v.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1) == 0 {
        Ok(())
    } else {
        Err(format!("百度网盘删除失败（errno={}）", v.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1)))
    }
}

fn baidu_fid(e: &Entry) -> String {
    if e.is_dir {
        e.parent.clone()
    } else {
        e.id.clone()
    }
}

fn baidu_move(agent: &ureq::Agent, cookie: &str, entries: &[Entry], dest: &str) -> Result<(), String> {
    if entries.is_empty() {
        return Err("请先选择要移动的文件".into());
    }
    let token = baidu_bdstoken(agent, cookie)?;
    let dest = if dest.trim().is_empty() { "/" } else { dest };
    let arr: Vec<Value> = entries
        .iter()
        .map(|e| json!({"path": e.token, "dest": dest, "newname": e.name}))
        .collect();
    let fl = serde_json::to_string(&arr).unwrap_or_else(|_| "[]".into());
    let body = format!("filelist={}", enc(&fl));
    let url = format!(
        "https://pan.baidu.com/api/filemanager?async=2&onnest=fail&opera=move&bdstoken={}&clienttype=0&app_id={}&web=1",
        token, BAIDU_APPID
    );
    let v = baidu_form(agent, &url, cookie, "", &body)?;
    if v.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1) == 0 {
        Ok(())
    } else {
        Err(format!("百度网盘移动失败（errno={}）", v.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1)))
    }
}

fn baidu_create_share(agent: &ureq::Agent, cookie: &str, entries: &[Entry], period: u32) -> Result<ShareOut, String> {
    let token = baidu_bdstoken(agent, cookie)?;
    let fids: Vec<String> = entries.iter().map(baidu_fid).filter(|s| !s.is_empty()).collect();
    if fids.is_empty() {
        return Err("缺少文件标识，无法创建分享".into());
    }
    let fl = format!("[{}]", fids.join(","));
    // 百度网盘创建分享必须带 4 位提取码：自动生成一个易输入的 4 位码
    let pwd: String = {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| (d.as_nanos() as u64) ^ 0x9e3779b97f4a7c15)
            .unwrap_or(0x1234_5678);
        let mut x = seed;
        const CS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
        (0..4)
            .map(|_| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                CS[((x >> 33) as usize) % CS.len()] as char
            })
            .collect()
    };
    let body = format!(
        "fid_list={}&schannel=4&channel_list=%5B%5D&period={}&pwd={}",
        enc(&fl),
        period,
        enc(&pwd)
    );
    let url = format!(
        "https://pan.baidu.com/share/set?channel=chunlei&web=1&app_id={}&bdstoken={}&clienttype=0",
        BAIDU_APPID, token
    );
    let v = baidu_form(agent, &url, cookie, "", &body)?;
    let errno = v.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1);
    if errno != 0 {
        return Err(format!("百度网盘创建分享失败（errno={}）", errno));
    }
    let mut link = val_str(&v, &["shorturl"]);
    if link.is_empty() {
        link = val_str(&v, &["link"]);
    }
    if link.is_empty() {
        return Err("百度网盘未返回分享链接".into());
    }
    if !link.starts_with("http") {
        link = format!("https://pan.baidu.com/s/{}", link.trim_start_matches('/'));
    }
    Ok(ShareOut { url: link, pwd, period_days: period })
}

fn baidu_surl(url: &str) -> String {
    if let Some(rest) = url.split("surl=").nth(1) {
        return rest.split(&['&', '#', '/'][..]).next().unwrap_or("").to_string();
    }
    if let Some(seg) = url.split("/s/").nth(1) {
        let seg = seg.split(&['?', '#', '/'][..]).next().unwrap_or("");
        return seg.strip_prefix("1").unwrap_or(seg).to_string();
    }
    String::new()
}

fn baidu_share_list_call(
    agent: &ureq::Agent,
    surl: &str,
    sekey: &str,
    dir: &str,
    cookie: &str,
) -> Result<(Vec<Entry>, String, String), String> {
    let is_root = dir.is_empty() || dir == "/";
    let mut url = format!(
        "https://pan.baidu.com/rest/2.0/xpan/share?method=list&shorturl={}&page=1&num=100&root={}&dir={}",
        surl,
        if is_root { "1" } else { "0" },
        enc(if dir.is_empty() { "/" } else { dir })
    );
    if !sekey.is_empty() {
        url.push_str(&format!("&sekey={}", sekey));
    }
    let ck = if !sekey.is_empty() && !cookie.contains("BDCLND=") {
        format!("{}; BDCLND={}", cookie, sekey)
    } else {
        cookie.to_string()
    };
    let h = vec![hdr("Cookie", &ck), hdr("User-Agent", UA_WIN), hdr("Referer", &format!("https://pan.baidu.com/s/{}", surl))];
    let (v, _) = http_json(agent, "GET", &url, &h, None)?;
    let errno = v.get("errno").and_then(|x| x.as_i64()).unwrap_or(0);
    if errno != 0 {
        if errno == 2 && sekey.is_empty() {
            return Err("该百度分享需要提取码".into());
        }
        return Err(format!("获取百度分享列表失败（errno={}）", errno));
    }
    let arr = v.get("list").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let entries: Vec<Entry> = arr
        .iter()
        .filter_map(|it| {
            let path = val_str(it, &["path"]);
            let fs_id = val_str(it, &["fs_id"]);
            if path.is_empty() {
                return None;
            }
            let is_dir = val_str(it, &["isdir"]) == "1";
            Some(Entry {
                id: if is_dir { path.clone() } else { fs_id },
                parent: dir.to_string(),
                name: val_str(it, &["server_filename"]),
                size: val_u64(it, &["size"]),
                is_dir,
                token: path,
                mtime: entry_mtime(it, &["server_mtime", "server_ctime", "local_mtime"]),
            })
        })
        .collect();
    Ok((entries, val_str(&v, &["uk"]), val_str(&v, &["share_id"])))
}

fn baidu_share_parse(agent: &ureq::Agent, parsed: &yunx::Parsed) -> Result<(ShareCtx, Vec<Entry>), String> {
    let surl = baidu_surl(&parsed.url);
    if surl.is_empty() {
        return Err("不是有效的百度网盘分享链接".into());
    }
    let cookie = cookie_of(Platform::Baidu);
    let mut sekey = String::new();
    if !parsed.passcode.is_empty() {
        let url = format!("https://pan.baidu.com/share/verify?surl={}", surl);
        let body = format!("pwd={}&vcode_str=&vcode=", enc(&parsed.passcode));
        let h = vec![
            hdr("Cookie", &cookie),
            hdr("User-Agent", UA_WIN),
            hdr("Referer", &format!("https://pan.baidu.com/s/{}", surl)),
            hdr("Content-Type", "application/x-www-form-urlencoded"),
        ];
        let (v, _) = http_json(agent, "POST", &url, &h, Some(&body))?;
        let errno = v.get("errno").and_then(|x| x.as_i64()).unwrap_or(0);
        if errno != 0 {
            return Err("百度分享提取码验证失败".into());
        }
        sekey = v.get("randsk").and_then(|x| x.as_str()).unwrap_or("").to_string();
    }
    let (entries, uk, share_id) = baidu_share_list_call(agent, &surl, &sekey, "/", &cookie)?;
    let ctx = ShareCtx {
        platform: Platform::Baidu,
        url: parsed.url.clone(),
        pwd_id: surl,
        passcode: parsed.passcode.clone(),
        stoken: sekey,
        extra: format!("{}|{}", uk, share_id),
    };
    Ok((ctx, entries))
}

fn baidu_share_list(agent: &ureq::Agent, ctx: &mut ShareCtx, dir: &str) -> Result<Vec<Entry>, String> {
    let cookie = cookie_of(Platform::Baidu);
    let (entries, uk, share_id) = baidu_share_list_call(agent, &ctx.pwd_id, &ctx.stoken, dir, &cookie)?;
    if !uk.is_empty() && !share_id.is_empty() {
        ctx.extra = format!("{}|{}", uk, share_id);
    }
    Ok(entries)
}

fn baidu_transfer(
    agent: &ureq::Agent,
    ctx: &ShareCtx,
    fs_id: &str,
    to_dir: &str,
) -> Result<String, String> {
    let cookie = cookie_of(Platform::Baidu);
    let token = baidu_bdstoken(agent, &cookie)?;
    let parts: Vec<&str> = ctx.extra.split('|').collect();
    let uk = parts.first().copied().unwrap_or("");
    let share_id = parts.get(1).copied().unwrap_or("");
    let url = format!(
        "https://pan.baidu.com/share/transfer?shareid={}&from={}&channel=chunlei&sekey={}&ondup=newcopy&web=1&app_id={}&bdstoken={}&clienttype=0",
        share_id, uk, ctx.stoken, BAIDU_APPID, token
    );
    let body = format!("fsidlist=%5B%22{}%22%5D&path={}", enc(fs_id), enc(to_dir));
    let v = baidu_form(agent, &url, &cookie, &ctx.stoken, &body)?;
    let errno = v.get("errno").and_then(|x| x.as_i64()).unwrap_or(0);
    if errno != 0 {
        return Err(format!("百度转存失败（errno={}）", errno));
    }
    Ok(val_str(v.pointer("/extra/list/0").unwrap_or(&Value::Null), &["to"]))
}

fn baidu_share_save(agent: &ureq::Agent, ctx: &ShareCtx, entries: &[Entry], to_dir: &str) -> Result<(), String> {
    if cookie_of(Platform::Baidu).is_empty() {
        return Err("百度网盘转存需要先在账号页登录".into());
    }
    let to_dir = if to_dir.is_empty() { "/" } else { to_dir };
    for e in entries {
        baidu_transfer(agent, ctx, &e.id, to_dir)?;
    }
    Ok(())
}

fn baidu_share_dl(agent: &ureq::Agent, ctx: &ShareCtx, e: &Entry) -> Result<DlSpec, String> {
    if cookie_of(Platform::Baidu).is_empty() {
        return Err("百度网盘分享下载需要先在账号页登录".into());
    }
    // 百度分享直链需要先转存到「YunX临时转存」目录再取直链，取完即删
    let tmp = "/YunX临时转存";
    let _ = baidu_mkdir(agent, &cookie_of(Platform::Baidu), "/", "YunX临时转存");
    let path = baidu_transfer(agent, ctx, &e.id, tmp)?;
    if path.is_empty() {
        return Err("百度转存失败，未返回文件路径".into());
    }
    let spec = baidu_dlink(agent, &cookie_of(Platform::Baidu), &path);
    let _ = baidu_delete(
        agent,
        &cookie_of(Platform::Baidu),
        &Entry { token: path.clone(), ..e.clone() },
    );
    spec
}

// ----------------------------------------------------------------------------
// 移动云盘 139
// ----------------------------------------------------------------------------
const C139_BASE: &str = "https://personal-kd-njs.yun.139.com";

fn c139_auth(cookie: &str) -> String {
    for kv in cookie.split(';') {
        let kv = kv.trim();
        if let Some(v) = kv.strip_prefix("authorization=") {
            if !v.is_empty() {
                return v.to_string();
            }
        }
    }
    String::new()
}

fn local_time_str() -> String {
    // 139 的 mcloud-sign 要求本地时间（Windows 下用系统本地时间）
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetLocalTime;
        let st = unsafe { GetLocalTime() };
        return format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        );
    }
    #[allow(unreachable_code)]
    {
        let (y, mo, d, h, mi, s) = civil(now_secs() as i64);
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, mo, d, h, mi, s)
    }
}

fn c139_sign(body: &str, ts: &str, rand: &str) -> String {
    let encoded = enc(body);
    let mut chars: Vec<char> = encoded.chars().collect();
    chars.sort_unstable();
    let sorted: String = chars.into_iter().collect();
    let b64 = b64_encode(sorted.as_bytes());
    let res = format!("{}{}", md5_hex(&b64), md5_hex(&format!("{}:{}", ts, rand)));
    md5_hex(&res).to_uppercase()
}

fn c139_post(agent: &ureq::Agent, url: &str, body: &str, cookie: &str) -> Result<Value, String> {
    let auth = c139_auth(cookie);
    if auth.is_empty() {
        return Err("移动云盘登录态缺少 authorization，请重新登录".into());
    }
    let ts = local_time_str();
    let rand: String = {
        let pool = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let seed = now_ms();
        (0..16).map(|i| pool[((seed >> (i % 16)) as usize + i * 7) % pool.len()] as char).collect()
    };
    let sign = c139_sign(body, &ts, &rand);
    let h = vec![
        hdr("Authorization", &auth),
        hdr("mcloud-sign", &format!("{},{},{}", ts, rand, sign)),
        hdr("x-yun-channel-source", "10000034"),
        hdr("x-yun-app-channel", "10000034"),
        hdr("x-huawei-channelSrc", "10000034"),
        hdr("mcloud-version", "7.17.9"),
        hdr("mcloud-client", "10701"),
        hdr("mcloud-channel", "1000101"),
        hdr("mcloud-route", "001"),
        hdr("x-yun-module-type", "100"),
        hdr("x-yun-api-version", "v1"),
        hdr("x-yun-svc-type", "1"),
        hdr("x-SvcType", "1"),
        hdr("caller", "web"),
        hdr("x-inner-ntwk", "2"),
        hdr("CMS-DEVICE", "default"),
        hdr("x-m4c-src", "10002"),
        hdr("x-m4c-caller", "PC"),
        hdr("X-Deviceinfo", "||9|7.17.9|chrome|116.0.0.0|2cdaf7ada9e353c70eba99092e177991||windows 10||zh-CN|||"),
        hdr("x-yun-client-info", "||9|7.17.9|chrome|116.0.0.0|2cdaf7ada9e353c70eba99092e177991||windows 10||zh-CN|||dW5kZWZpbmVk||"),
        hdr("INNER-HCY-ROUTER-HTTPS", "1"),
        hdr("Sec-Fetch-Site", "same-site"),
        hdr("Sec-Fetch-Mode", "cors"),
        hdr("Sec-Fetch-Dest", "empty"),
        hdr("X-Requested-With", "mark.via"),
        hdr("Content-Type", "application/json;charset=UTF-8"),
        hdr("User-Agent", UA_WIN),
        hdr("Origin", "https://yun.139.com"),
        hdr("Referer", "https://yun.139.com/"),
        hdr("Accept", "application/json, text/plain, */*"),
    ];
    let (v, _) = http_json(agent, "POST", url, &h, Some(body))?;
    let ok = v.get("success").and_then(|x| x.as_bool()).unwrap_or(true);
    let code = val_str(&v, &["code"]);
    if ok && (code == "0000" || code == "0" || code.is_empty()) {
        Ok(v)
    } else {
        let msg = v.get("message").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).unwrap_or("移动云盘请求失败");
        Err(format!("{}（code={}）", msg, code))
    }
}

fn c139_list(agent: &ureq::Agent, cookie: &str, dir: &str) -> Result<Vec<Entry>, String> {
    let parent = if dir.is_empty() { "/" } else { dir };
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..10 {
        let mut req = json!({
            "pageInfo": {"pageSize": 100, "pageCursor": Value::Null},
            "orderBy": "updated_at", "orderDirection": "DESC", "parentFileId": parent,
            "imageThumbnailStyleList": ["Small", "Large"]
        });
        if let Some(c) = &cursor {
            req["pageInfo"]["pageCursor"] = json!(c);
        }
        let v = c139_post(agent, &format!("{}/hcy/file/list", C139_BASE), &req.to_string(), cookie)?;
        let data = v.get("data").cloned().unwrap_or(Value::Null);
        if let Some(arr) = data.get("items").and_then(|x| x.as_array()) {
            for it in arr {
                let fid = val_str(it, &["fileId"]);
                if fid.is_empty() {
                    continue;
                }
                out.push(Entry {
                    id: fid,
                    parent: parent.to_string(),
                    name: val_str(it, &["name"]),
                    size: val_u64(it, &["size"]),
                    is_dir: val_str(it, &["type"]) == "folder",
                    token: String::new(),
                    mtime: entry_mtime(it, &["updatedAt", "updateTime", "modifiedTime", "createTime"]),
                });
            }
        }
        let next = val_str(&data, &["nextPageCursor"]);
        if next.is_empty() || cursor.as_deref() == Some(next.as_str()) {
            break;
        }
        cursor = Some(next);
    }
    Ok(out)
}

fn c139_dl(agent: &ureq::Agent, cookie: &str, e: &Entry) -> Result<DlSpec, String> {
    let body = json!({"fileId": e.id}).to_string();
    let v = c139_post(agent, &format!("{}/hcy/file/getDownloadUrl", C139_BASE), &body, cookie)?;
    let url = val_str(v.get("data").unwrap_or(&Value::Null), &["url"]);
    if url.is_empty() {
        return Err("移动云盘未返回下载链接".into());
    }
    Ok(DlSpec {
        url,
        headers: vec![hdr("User-Agent", UA_WIN), hdr("Referer", "https://yun.139.com/")],
    })
}

fn c139_mkdir(agent: &ureq::Agent, cookie: &str, parent: &str, name: &str) -> Result<(), String> {
    let parent = if parent.is_empty() { "/" } else { parent };
    let body = json!({"parentFileId": parent, "name": name, "description": "", "type": "folder", "fileRenameMode": "force_rename"}).to_string();
    c139_post(agent, &format!("{}/hcy/file/create", C139_BASE), &body, cookie)?;
    Ok(())
}

fn c139_rename(agent: &ureq::Agent, cookie: &str, e: &Entry, new_name: &str) -> Result<(), String> {
    let body = json!({"fileId": e.id, "name": new_name, "description": ""}).to_string();
    c139_post(agent, &format!("{}/hcy/file/update", C139_BASE), &body, cookie)?;
    Ok(())
}

fn c139_delete(agent: &ureq::Agent, cookie: &str, e: &Entry) -> Result<(), String> {
    let body = json!({"fileIds": [e.id]}).to_string();
    c139_post(agent, &format!("{}/hcy/recyclebin/batchTrash", C139_BASE), &body, cookie)?;
    Ok(())
}

// ----------------------------------------------------------------------------
// 115 网盘
// ----------------------------------------------------------------------------
const P115_API: &str = "https://webapi.115.com";

fn p115_cookie() -> String {
    cookie_of(Platform::Pan115)
}

fn p115_headers(cookie: &str, referer: &str, ua: &str) -> Vec<(String, String)> {
    vec![
        hdr("User-Agent", ua),
        hdr("Accept", "application/json, text/plain, */*"),
        hdr("X-Requested-With", "XMLHttpRequest"),
        hdr("Referer", referer),
        hdr("Cookie", cookie),
    ]
}

fn p115_ok(v: &Value) -> bool {
    let state = v.get("state");
    if let Some(b) = state.and_then(|x| x.as_bool()) {
        if !b {
            return false;
        }
    }
    let errno = v.get("errno").and_then(|x| x.as_i64()).unwrap_or(0);
    if errno != 0 {
        return false;
    }
    true
}

fn p115_list(agent: &ureq::Agent, cookie: &str, dir: &str) -> Result<Vec<Entry>, String> {
    let cid = if dir.is_empty() { "0" } else { dir };
    let mut out = Vec::new();
    for offset in (0..2000).step_by(100) {
        let url = format!(
            "{}/files?aid=1&cid={}&o=user_ptime&asc=0&offset={}&show_dir=1&limit=100&snap=0&natsort=1&record_open_time=1&count_folders=1&format=json",
            P115_API, cid, offset
        );
        let h = p115_headers(cookie, "https://115.com/", UA_WIN);
        let (v, _) = http_json(agent, "GET", &url, &h, None)?;
        if !p115_ok(&v) {
            return Err(format!("115 网盘列目录失败（{}）", v.get("error").and_then(|x| x.as_str()).unwrap_or("登录态可能已失效")));
        }
        let arr = v.get("data").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        if arr.is_empty() {
            break;
        }
        let n = arr.len();
        for it in &arr {
            let fid = val_str(it, &["fid"]);
            let is_dir = fid.is_empty();
            let id = if is_dir { val_str(it, &["cid"]) } else { fid };
            if id.is_empty() {
                continue;
            }
            out.push(Entry {
                id,
                parent: cid.to_string(),
                name: val_str(it, &["n"]),
                size: if is_dir { 0 } else { val_u64(it, &["s"]) },
                is_dir,
                token: val_str(it, &["pc"]),
                mtime: entry_mtime(it, &["te", "t", "tp"]),
            });
        }
        if n < 100 {
            break;
        }
    }
    Ok(out)
}

fn p115_dl(agent: &ureq::Agent, cookie: &str, e: &Entry) -> Result<DlSpec, String> {
    let url = format!("{}/files/download?pickcode={}", P115_API, enc(&e.token));
    let h = p115_headers(cookie, "https://115.com/", UA_115);
    let (v, ck) = http_json(agent, "GET", &url, &h, None)?;
    if !p115_ok(&v) {
        return Err(format!(
            "115 网盘未返回下载链接（{}；电脑端大文件接口暂未接入，可下载小文件）",
            v.get("error").and_then(|x| x.as_str()).unwrap_or("可能需要客户端版本或大文件受限")
        ));
    }
    let file_url = val_str(v.get("data").unwrap_or(&Value::Null), &["file_url"]);
    if file_url.is_empty() {
        return Err("115 网盘未返回下载链接".into());
    }
    let mut ck_all = cookie.to_string();
    if !ck.is_empty() {
        ck_all.push_str("; ");
        ck_all.push_str(&ck);
    }
    Ok(DlSpec {
        url: file_url,
        headers: vec![hdr("Cookie", &ck_all), hdr("Referer", "https://115.com/"), hdr("User-Agent", UA_115)],
    })
}

fn p115_mkdir(agent: &ureq::Agent, cookie: &str, parent: &str, name: &str) -> Result<(), String> {
    let body = format!("pid={}&cname={}", enc(if parent.is_empty() { "0" } else { parent }), enc(name));
    let h = {
        let mut x = p115_headers(cookie, "https://115.com/", UA_WIN);
        x.push(hdr("Content-Type", "application/x-www-form-urlencoded; charset=utf-8"));
        x
    };
    let (v, _) = http_json(agent, "POST", &format!("{}/files/add", P115_API), &h, Some(&body))?;
    if p115_ok(&v) {
        Ok(())
    } else {
        Err(format!("115 网盘新建文件夹失败（{}）", v.get("error").and_then(|x| x.as_str()).unwrap_or("请求被拒绝")))
    }
}

fn p115_rename(agent: &ureq::Agent, cookie: &str, e: &Entry, new_name: &str) -> Result<(), String> {
    let body = format!(
        "fid={}&file_name={}&files_new_name%5B{}%5D={}",
        enc(&e.id),
        enc(new_name),
        enc(&e.id),
        enc(new_name)
    );
    let h = {
        let mut x = p115_headers(cookie, "https://115.com/", UA_WIN);
        x.push(hdr("Content-Type", "application/x-www-form-urlencoded; charset=utf-8"));
        x
    };
    let (v, _) = http_json(agent, "POST", &format!("{}/files/batch_rename", P115_API), &h, Some(&body))?;
    if p115_ok(&v) {
        Ok(())
    } else {
        Err(format!("115 网盘重命名失败（{}）", v.get("error").and_then(|x| x.as_str()).unwrap_or("请求被拒绝")))
    }
}

fn p115_delete(agent: &ureq::Agent, cookie: &str, e: &Entry) -> Result<(), String> {
    let pid = if e.parent.is_empty() { "0" } else { e.parent.as_str() };
    let body = format!("pid={}&fid%5B0%5D={}&ignore_warn=1", enc(pid), enc(&e.id));
    let h = {
        let mut x = p115_headers(cookie, "https://115.com/", UA_WIN);
        x.push(hdr("Content-Type", "application/x-www-form-urlencoded; charset=utf-8"));
        x
    };
    let (v, _) = http_json(agent, "POST", &format!("{}/rb/delete", P115_API), &h, Some(&body))?;
    if p115_ok(&v) {
        Ok(())
    } else {
        Err(format!("115 网盘删除失败（{}）", v.get("error").and_then(|x| x.as_str()).unwrap_or("请求被拒绝")))
    }
}

fn p115_share_code(url: &str) -> (String, String) {
    let seg = share_seg(url);
    let mut pwd = String::new();
    if let Some(rest) = url.split("password=").nth(1) {
        pwd = rest.split(&['&', '#', '/'][..]).next().unwrap_or("").to_string();
    }
    (seg, pwd)
}

fn p115_share_parse(agent: &ureq::Agent, parsed: &yunx::Parsed) -> Result<(ShareCtx, Vec<Entry>), String> {
    // 原版 ShareLinkParser 已校验过标准分享链接与「115.com/sw...-提取码」口令形式，
    // parsed.pwd_id / parsed.passcode 已按对应规则填好；仍保留旧解析做兜底。
    let (code, pwd_url) = if parsed.pwd_id.is_empty() {
        p115_share_code(&parsed.url)
    } else {
        (parsed.pwd_id.clone(), String::new())
    };
    if code.is_empty() {
        return Err("不是有效的 115 分享链接（缺少 /s/<code>）".into());
    }
    let mut passcode = parsed.passcode.clone();
    if passcode.is_empty() {
        passcode = pwd_url;
    }
    let cookie = p115_cookie();
    let mut ctx = ShareCtx {
        platform: Platform::Pan115,
        url: parsed.url.clone(),
        pwd_id: code,
        passcode,
        stoken: String::new(),
        extra: String::new(),
    };
    let files = p115_share_list(agent, &mut ctx, "0", &cookie)?;
    Ok((ctx, files))
}

fn p115_share_list(agent: &ureq::Agent, ctx: &mut ShareCtx, dir: &str, cookie: &str) -> Result<Vec<Entry>, String> {
    let cid = if dir.is_empty() { "0" } else { dir };
    let url = format!(
        "{}/share/snap?share_code={}&receive_code={}&offset=0&limit=100&asc=0&cid={}&format=json",
        P115_API,
        enc(&ctx.pwd_id),
        enc(&ctx.passcode),
        cid
    );
    let h = p115_headers(cookie, &format!("https://115cdn.com/s/{}", ctx.pwd_id), UA_WIN);
    let (v, _) = http_json(agent, "GET", &url, &h, None)?;
    if !p115_ok(&v) {
        return Err(format!(
            "115 分享解析失败（{}）",
            v.get("error").and_then(|x| x.as_str()).unwrap_or("可能提取码错误或分享失效")
        ));
    }
    let data = v.get("data").cloned().unwrap_or(Value::Null);
    if let Some(uid) = data.pointer("/userinfo/user_id").and_then(|x| x.as_str()) {
        if !uid.is_empty() {
            ctx.stoken = uid.to_string();
        }
    }
    let arr = data.get("list").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    Ok(arr
        .iter()
        .filter_map(|it| {
            let fid = val_str(it, &["fid"]);
            let is_dir = it.get("fc").and_then(|x| x.as_i64()).map(|n| n == 0).unwrap_or(fid.is_empty());
            let id = if is_dir { val_str(it, &["cid"]) } else { fid };
            if id.is_empty() {
                return None;
            }
            Some(Entry {
                id,
                parent: cid.to_string(),
                name: val_str(it, &["n"]),
                size: if is_dir { 0 } else { val_u64(it, &["s"]) },
                is_dir,
                token: String::new(),
                mtime: entry_mtime(it, &["te", "t", "tp"]),
            })
        })
        .collect())
}

fn p115_share_dl(agent: &ureq::Agent, ctx: &ShareCtx, e: &Entry) -> Result<DlSpec, String> {
    let cookie = p115_cookie();
    if ctx.stoken.is_empty() {
        return Err("缺少 115 分享者标识，请重新解析分享链接".into());
    }
    let mut url = format!(
        "{}/share/downurl?dl=1&user_id={}&share_code={}&file_id={}",
        P115_API,
        enc(&ctx.stoken),
        enc(&ctx.pwd_id),
        enc(&e.id)
    );
    if !ctx.passcode.is_empty() {
        url.push_str(&format!("&receive_code={}", enc(&ctx.passcode)));
    }
    let h = p115_headers(&cookie, &format!("https://115cdn.com/s/{}", ctx.pwd_id), UA_115);
    let (v, ck) = http_json(agent, "GET", &url, &h, None)?;
    if !p115_ok(&v) {
        return Err(format!(
            "115 分享未返回下载链接（{}）",
            v.get("error").and_then(|x| x.as_str()).unwrap_or("可能为登录态失效")
        ));
    }
    let data = v.get("data").cloned().unwrap_or(Value::Null);
    let mut file_url = val_str(&data, &["file_url_302", "file_url"]);
    if file_url.is_empty() {
        file_url = val_str(data.get("url").unwrap_or(&Value::Null), &["url"]);
    }
    if file_url.is_empty() {
        return Err("115 分享未返回下载链接".into());
    }
    let mut ck_all = cookie;
    if !ck.is_empty() {
        ck_all.push_str("; ");
        ck_all.push_str(&ck);
    }
    Ok(DlSpec {
        url: file_url,
        headers: vec![hdr("Cookie", &ck_all), hdr("Referer", &format!("https://115cdn.com/s/{}", ctx.pwd_id)), hdr("User-Agent", UA_115)],
    })
}

fn p115_share_save(agent: &ureq::Agent, ctx: &ShareCtx, entries: &[Entry], to_dir: &str) -> Result<(), String> {
    let cookie = p115_cookie();
    if cookie.is_empty() {
        return Err("115 网盘转存需要先在账号页登录".into());
    }
    let cid = if to_dir.is_empty() { "0" } else { to_dir };
    for e in entries {
        let body = format!(
            "share_code={}&receive_code={}&file_id={}&cid={}",
            enc(&ctx.pwd_id),
            enc(&ctx.passcode),
            enc(&e.id),
            enc(cid)
        );
        let h = {
            let mut x = p115_headers(&cookie, "https://115.com/", UA_WIN);
            x.push(hdr("Content-Type", "application/x-www-form-urlencoded; charset=utf-8"));
            x
        };
        let (v, _) = http_json(agent, "POST", &format!("{}/share/receive", P115_API), &h, Some(&body))?;
        if !p115_ok(&v) {
            return Err(format!(
                "115 转存失败（{}）",
                v.get("error").and_then(|x| x.as_str()).unwrap_or("请求被拒绝")
            ));
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------------
// 迅雷云盘
// ----------------------------------------------------------------------------
const XL_PAN: &str = "https://api-pan.xunlei.com";
const XL_AUTH: &str = "https://xluser-ssl.xunlei.com";
pub(crate) const XL_WEB_CLIENT_ID: &str = "Xqp0kJBXWhwaTpB6";
const XL_WEB_VERSION: &str = "1.93.10";
const XL_SALTS: [&str; 9] = [
    "DVM8BRQfJWDsIE0JbH5GCUM0z0jU1yGymBTj4Eyloazv1F+w0G7ig",
    "T",
    "a1fUxfjOO1/dW++DpGupRgw9P93L",
    "aktKbp+/lQc3MvlMHIupt65LjAgJOL6ttMFvTKK+7+WKubSf9rT",
    "SB/ne9FQUnQmWz4Wuv9KqKfGOBOCUubpHpECxOHfD4hNoMclYA2Yq",
    "sOZFBQ8IMFy3OFjAIf/eA65iqFvS9TIKzLyrhiT6",
    "ZhJdLgL7MGh2GanboB0yk",
    "Osf",
    "v",
];

#[derive(Clone, Debug, Default)]
struct XlCred {
    access: String,
    device: String,
    uid: String,
}

fn xl_cred() -> XlCred {
    let raw = cookie_of(Platform::Xunlei);
    let mut c = XlCred::default();
    if let Ok(v) = serde_json::from_str::<Value>(&raw) {
        c.access = val_str(&v, &["access_token", "accessToken", "token"]);
        c.device = val_str(&v, &["device_id", "deviceId", "deviceid"]);
        c.uid = val_str(&v, &["user_id", "userId", "sub", "uid"]);
    } else if !raw.is_empty() && !raw.contains('=') {
        c.access = raw.trim().to_string();
    }
    for part in raw.split(';') {
        let kv = part.trim();
        if let Some(d) = kv.strip_prefix("deviceid=") {
            if c.device.is_empty() {
                c.device = d.to_string();
            }
        }
    }
    if c.device.is_empty() {
        c.device = "78a70629a2b17d0b4302317ffa94807a".into();
    }
    if c.uid.is_empty() && !c.access.is_empty() {
        // 从 JWT 的 sub 取 user_id
        if let Some(payload) = c.access.split('.').nth(1) {
            if let Some(bytes) = b64_decode(payload) {
                if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                    c.uid = val_str(&v, &["sub", "user_id", "uid"]);
                }
            }
        }
    }
    c
}

fn xl_captcha_sign(device: &str, ts_ms: u64) -> String {
    let mut h = format!("{}{}pan.xunlei.com{}{}", XL_WEB_CLIENT_ID, XL_WEB_VERSION, device, ts_ms);
    for salt in XL_SALTS {
        h = md5_hex(&format!("{}{}", h, salt));
    }
    format!("1.{}", h)
}

fn xl_init_captcha(agent: &ureq::Agent, cred: &XlCred, action: &str) -> Result<String, String> {
    let ts = now_ms();
    let sign = xl_captcha_sign(&cred.device, ts);
    let body = json!({
        "client_id": XL_WEB_CLIENT_ID, "action": action, "device_id": cred.device,
        "meta": {
            "username": "", "phone_number": "", "email": "", "package_name": "pan.xunlei.com",
            "client_version": XL_WEB_VERSION, "captcha_sign": sign, "timestamp": ts.to_string(),
            "user_id": cred.uid
        }
    });
    let h = vec![
        hdr("Accept", "*/*"),
        hdr("Content-Type", "text/plain;charset=UTF-8"),
        hdr("Origin", "https://pan.xunlei.com"),
        hdr("Referer", "https://pan.xunlei.com/"),
        hdr("User-Agent", UA_WIN),
    ];
    let (v, _) = http_json(agent, "POST", &format!("{}/v1/shield/captcha/init", XL_AUTH), &h, Some(&body.to_string()))?;
    let tok = val_str(&v, &["captcha_token"]);
    if tok.is_empty() {
        return Err(format!("迅雷验证码初始化失败：{}", val_str(&v, &["error_description", "error", "message"])));
    }
    Ok(tok)
}

fn xl_pan(
    agent: &ureq::Agent,
    cred: &XlCred,
    action: &str,
    method: &str,
    url: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    let mut attempt = 0;
    loop {
        let captcha = xl_init_captcha(agent, cred, action).unwrap_or_default();
        let mut h = vec![
            hdr("User-Agent", UA_WIN),
            hdr("X-Device-Id", &cred.device),
            hdr("X-Client-Version", "8.31.0.9726"),
            hdr("Content-Type", "application/json"),
            hdr("Origin", "https://pan.xunlei.com"),
            hdr("Referer", "https://pan.xunlei.com/"),
        ];
        if !cred.access.is_empty() {
            h.push(hdr("Authorization", &format!("Bearer {}", cred.access)));
        }
        if !captcha.is_empty() {
            h.push(hdr("X-Captcha-Token", &captcha));
        }
        let bs = body.clone().map(|b| b.to_string());
        let (v, _) = http_json(agent, method, url, &h, bs.as_deref())?;
        let err = val_str(&v, &["error"]);
        if err.is_empty() && v.get("error_description").is_none() {
            return Ok(v.get("data").cloned().unwrap_or(v));
        }
        if attempt == 0 && (err == "captcha_invalid" || err == "unauthenticated") {
            attempt += 1;
            if err == "unauthenticated" {
                let _ = xl_refresh(agent, cred);
            }
            continue;
        }
        let msg = val_str(&v, &["error_description", "message", "error"]);
        return Err(format!("迅雷云盘请求失败：{}", if msg.is_empty() { "未知错误".into() } else { msg }));
    }
}

fn xl_refresh(agent: &ureq::Agent, cred: &XlCred) -> Result<String, String> {
    let raw = cookie_of(Platform::Xunlei);
    let v0: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let refresh = val_str(&v0, &["refresh_token", "refreshToken"]);
    if refresh.is_empty() {
        return Err("迅雷登录态已失效，请重新网页登录".into());
    }
    let body = json!({"client_id": XL_WEB_CLIENT_ID, "grant_type": "refresh_token", "refresh_token": refresh});
    let h = vec![hdr("User-Agent", UA_WIN), hdr("Content-Type", "application/json"), hdr("Origin", "https://pan.xunlei.com"), hdr("Referer", "https://pan.xunlei.com/")];
    let (v, _) = http_json(agent, "POST", &format!("{}/v1/auth/token", XL_AUTH), &h, Some(&body.to_string()))?;
    let token = val_str(&v, &["access_token"]);
    if token.is_empty() {
        return Err("迅雷刷新登录态失败，请重新网页登录".into());
    }
    // 回写保存
    if let Ok(mut nv) = serde_json::from_str::<Value>(&raw) {
        nv["access_token"] = json!(token);
        if let Some(r) = v.get("refresh_token").and_then(|x| x.as_str()) {
            nv["refresh_token"] = json!(r);
        }
        yunx::set_pan_cookie("xunlei", &nv.to_string());
    }
    Ok(token)
}

fn xl_list(agent: &ureq::Agent, cred: &XlCred, dir: &str) -> Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    let mut page_token = String::new();
    for _ in 0..20 {
        let filters = enc(r#"{"trashed":{"eq":false}}"#);
        let url = format!(
            "{}/drive/v1/files?parent_id={}&page_token={}&limit=100&with_audit=true&filters={}",
            XL_PAN,
            enc(dir),
            enc(&page_token),
            filters
        );
        let d = xl_pan(agent, cred, "GET:/drive/v1/files", "GET", &url, None)?;
        let arr = d.get("files").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        for it in &arr {
            let id = val_str(it, &["id"]);
            if id.is_empty() {
                continue;
            }
            out.push(Entry {
                id,
                parent: val_str(it, &["parent_id"]),
                name: val_str(it, &["name"]),
                size: val_u64(it, &["size"]),
                is_dir: val_str(it, &["kind"]) == "drive#folder",
                token: String::new(),
                mtime: entry_mtime(it, &["modified_time", "created_time", "updated_at"]),
            });
        }
        page_token = val_str(&d, &["next_page_token"]);
        if page_token.is_empty() {
            break;
        }
    }
    Ok(out)
}

fn xl_dl(agent: &ureq::Agent, cred: &XlCred, e: &Entry) -> Result<DlSpec, String> {
    let url = format!(
        "{}/drive/v1/files/{}?_magic=2021&usage=PLAY&thumbnail_size=SIZE_LARGE&with=hdr10&with=subtitle_files&with=task&with=public_share_tag",
        XL_PAN, e.id
    );
    let d = xl_pan(agent, cred, &format!("GET:/drive/v1/files/{}", e.id), "GET", &url, None)?;
    let u = val_str(
        d.pointer("/links/application~1octet-stream").unwrap_or(&Value::Null),
        &["url"],
    );
    let u = if u.is_empty() { val_str(&d, &["web_content_link"]) } else { u };
    if u.is_empty() {
        return Err("迅雷云盘未返回下载链接".into());
    }
    Ok(DlSpec {
        url: u,
        headers: vec![hdr("User-Agent", UA_WIN), hdr("Referer", "https://pan.xunlei.com/")],
    })
}

fn xl_mkdir(agent: &ureq::Agent, cred: &XlCred, parent: &str, name: &str) -> Result<(), String> {
    let body = json!({"kind": "drive#folder", "name": name, "parent_id": parent, "space": ""});
    xl_pan(agent, cred, "POST:/drive/v1/files", "POST", &format!("{}/drive/v1/files", XL_PAN), Some(body))?;
    Ok(())
}

fn xl_rename(agent: &ureq::Agent, cred: &XlCred, e: &Entry, new_name: &str) -> Result<(), String> {
    let body = json!({"name": new_name});
    xl_pan(agent, cred, &format!("PATCH:/drive/v1/files/{}", e.id), "PATCH", &format!("{}/drive/v1/files/{}", XL_PAN, e.id), Some(body))?;
    Ok(())
}

fn xl_delete(agent: &ureq::Agent, cred: &XlCred, e: &Entry) -> Result<(), String> {
    let body = json!({"ids": [e.id], "space": ""});
    xl_pan(agent, cred, "POST:/drive/v1/files:batchTrash", "POST", &format!("{}/drive/v1/files:batchTrash", XL_PAN), Some(body))?;
    Ok(())
}

fn xl_share_parse(agent: &ureq::Agent, parsed: &yunx::Parsed) -> Result<(ShareCtx, Vec<Entry>), String> {
    let share_id = share_seg(&parsed.url);
    if share_id.is_empty() {
        return Err("不是有效的迅雷分享链接（缺少 /s/<id>）".into());
    }
    let cred = xl_cred();
    if cred.access.is_empty() {
        return Err("迅雷分享解析需要先在账号页网页登录".into());
    }
    let mut ctx = ShareCtx {
        platform: Platform::Xunlei,
        url: parsed.url.clone(),
        pwd_id: share_id,
        passcode: parsed.passcode.clone(),
        stoken: String::new(),
        extra: String::new(),
    };
    let files = xl_share_list(agent, &mut ctx, "")?;
    Ok((ctx, files))
}

fn xl_share_list(agent: &ureq::Agent, ctx: &mut ShareCtx, dir: &str) -> Result<Vec<Entry>, String> {
    let cred = xl_cred();
    let d = if dir.is_empty() {
        let url = format!(
            "{}/drive/v1/share?share_id={}&pass_code={}&limit=100&page_token=&thumbnail_size=SIZE_SMALL",
            XL_PAN,
            ctx.pwd_id,
            enc(&ctx.passcode)
        );
        let d = xl_pan(agent, &cred, "GET:/drive/v1/share", "GET", &url, None)?;
        let pct = val_str(&d, &["pass_code_token"]);
        if !pct.is_empty() {
            ctx.stoken = pct;
        }
        d
    } else {
        let url = format!(
            "{}/drive/v1/share/detail?share_id={}&parent_id={}&pass_code_token={}&limit=100&page_token=&thumbnail_size=SIZE_SMALL",
            XL_PAN,
            ctx.pwd_id,
            dir,
            enc(&ctx.stoken)
        );
        xl_pan(agent, &cred, "GET:/drive/v1/share/detail", "GET", &url, None)?
    };
    let arr = d.get("files").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    Ok(arr
        .iter()
        .filter_map(|it| {
            let id = val_str(it, &["id"]);
            if id.is_empty() {
                return None;
            }
            Some(Entry {
                id,
                parent: val_str(it, &["parent_id"]),
                name: val_str(it, &["name"]),
                size: val_u64(it, &["size"]),
                is_dir: val_str(it, &["kind"]) == "drive#folder",
                token: String::new(),
                mtime: entry_mtime(it, &["modified_time", "created_time", "updated_at"]),
            })
        })
        .collect())
}

fn xl_share_dl(agent: &ureq::Agent, ctx: &ShareCtx, e: &Entry) -> Result<DlSpec, String> {
    // 迅雷分享直链：先转存到临时目录再取直链（取完保留在网盘根目录的 YunX临时转存，可手动删除）
    let cred = xl_cred();
    if cred.access.is_empty() {
        return Err("迅雷分享下载需要先在账号页登录".into());
    }
    let tmp = xl_ensure_temp(agent, &cred)?;
    let new_id = xl_restore(agent, &cred, ctx, &tmp, &[e.id.clone()])?;
    if new_id.is_empty() {
        return Err("迅雷转存失败，未返回新文件编号".into());
    }
    let ne = Entry { id: new_id, ..e.clone() };
    xl_dl(agent, &cred, &ne)
}

fn xl_ensure_temp(agent: &ureq::Agent, cred: &XlCred) -> Result<String, String> {
    let root = xl_list(agent, cred, "")?;
    if let Some(d) = root.iter().find(|e| e.is_dir && e.name == "YunX临时转存") {
        return Ok(d.id.clone());
    }
    let body = json!({"kind": "drive#folder", "name": "YunX临时转存", "parent_id": "", "space": ""});
    let d = xl_pan(agent, cred, "POST:/drive/v1/files", "POST", &format!("{}/drive/v1/files", XL_PAN), Some(body))?;
    let id = val_str(&d, &["id"]);
    if id.is_empty() {
        return Err("迅雷创建临时目录失败".into());
    }
    Ok(id)
}

fn xl_restore(agent: &ureq::Agent, cred: &XlCred, ctx: &ShareCtx, parent: &str, ids: &[String]) -> Result<String, String> {
    let body = json!({
        "share_id": ctx.pwd_id, "pass_code_token": ctx.stoken, "parent_id": parent,
        "ancestor_ids": [], "file_ids": ids, "specify_parent_id": true
    });
    let d = xl_pan(agent, cred, "POST:/drive/v1/share/restore", "POST", &format!("{}/drive/v1/share/restore", XL_PAN), Some(body))?;
    let trace = d.pointer("/params/trace_file_ids").and_then(|x| x.as_str()).unwrap_or("");
    if let Ok(map) = serde_json::from_str::<Value>(trace) {
        for id in ids {
            if let Some(v) = map.get(id) {
                let s = v.as_str().unwrap_or("").to_string();
                if !s.is_empty() {
                    return Ok(s);
                }
            }
        }
    }
    Ok(val_str(&d, &["file_id"]))
}

fn xl_share_save(agent: &ureq::Agent, ctx: &ShareCtx, entries: &[Entry], to_dir: &str) -> Result<(), String> {
    let cred = xl_cred();
    if cred.access.is_empty() {
        return Err("迅雷转存需要先在账号页登录".into());
    }
    let ids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
    xl_restore(agent, &cred, ctx, to_dir, &ids)?;
    Ok(())
}

// ----------------------------------------------------------------------------
// 蓝奏云（个人盘：列目录 / 新建文件夹 / 重命名 / 删除）
// ----------------------------------------------------------------------------
const LZ_WEB_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

fn lz_params(agent: &ureq::Agent, cookie: &str) -> Result<(String, String), String> {
    let h = vec![
        hdr("Cookie", cookie),
        hdr("User-Agent", LZ_WEB_UA),
        hdr("Referer", "https://pc.woozooo.com/mydisk.php"),
        hdr("Origin", "https://pc.woozooo.com"),
    ];
    let (st, html, _) = http_raw(agent, "GET", "https://pc.woozooo.com/mydisk.php?item=files&action=index", &h, None)?;
    if st != 200 {
        return Err(format!("蓝奏云登录态无效（HTTP {}），请重新登录", st));
    }
    let uid_re = regex::Regex::new(r#"uid['"]?\s*[=:]\s*['"]?(\d{1,20})"#).unwrap();
    let vei_re = regex::Regex::new(r#"vei['"]?\s*[=:]\s*['"]?([A-Za-z0-9_\-+/=]{1,256})"#).unwrap();
    let uid = uid_re.captures(&html).map(|c| c[1].to_string()).unwrap_or_default();
    let vei = vei_re.captures(&html).map(|c| c[1].to_string()).unwrap_or_default();
    if uid.is_empty() || vei.is_empty() {
        return Err("蓝奏云登录态无效，请重新网页登录".into());
    }
    Ok((uid, vei))
}

fn lz_form(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&")
}

fn lz_doupload(agent: &ureq::Agent, cookie: &str, uid: &str, vei: &str, fields: &[(&str, &str)], allow_end: bool) -> Result<Value, String> {
    let url = format!("https://pc.woozooo.com/doupload.php?uid={}&vei={}", enc(uid), enc(vei));
    let h = vec![
        hdr("Cookie", cookie),
        hdr("User-Agent", LZ_WEB_UA),
        hdr("Referer", "https://pc.woozooo.com/mydisk.php"),
        hdr("Origin", "https://pc.woozooo.com"),
        hdr("X-Requested-With", "XMLHttpRequest"),
        hdr("Content-Type", "application/x-www-form-urlencoded"),
    ];
    let body = lz_form(fields);
    let (v, _) = http_json(agent, "POST", &url, &h, Some(&body))?;
    let zt = v.get("zt").and_then(|x| x.as_i64()).unwrap_or(-1);
    if zt == 1 || (zt == 2 && allow_end) {
        Ok(v)
    } else {
        let msg = match zt {
            9 => "蓝奏云登录已过期，请重新登录".to_string(),
            4 => "蓝奏云请求过于频繁，请稍后重试".to_string(),
            _ => format!("蓝奏云操作失败（zt={}）", zt),
        };
        Err(msg)
    }
}

fn lz_list(agent: &ureq::Agent, cookie: &str, dir: &str) -> Result<Vec<Entry>, String> {
    let (uid, vei) = lz_params(agent, cookie)?;
    let folder = if dir.is_empty() { "-1" } else { dir };
    let mut out = Vec::new();
    // 文件夹
    let fj = lz_doupload(agent, cookie, &uid, &vei, &[("task", "47"), ("folder_id", folder)], true)?;
    if let Some(arr) = fj.get("text").and_then(|x| x.as_array()) {
        for it in arr {
            let id = val_str(it, &["fol_id", "id"]);
            if id.is_empty() {
                continue;
            }
            let name = val_str(it, &["name", "name_all"]);
            out.push(Entry {
                id: id.clone(),
                parent: folder.to_string(),
                name: if name.is_empty() { "未命名文件夹".into() } else { name },
                size: 0,
                is_dir: true,
                token: format!("d:{}", id),
                mtime: entry_mtime(it, &["addtime", "time", "edit_time"]),
            });
        }
    }
    // 文件（分页）
    for pg in 1..=100 {
        let pgs = pg.to_string();
        let j = lz_doupload(agent, cookie, &uid, &vei, &[("task", "5"), ("folder_id", folder), ("pg", &pgs)], true)?;
        let arr = match j.get("text").and_then(|x| x.as_array()) {
            Some(a) if !a.is_empty() => a.clone(),
            _ => break,
        };
        let mut added = 0;
        for it in &arr {
            let id = val_str(it, &["id"]);
            if id.is_empty() {
                continue;
            }
            added += 1;
            out.push(Entry {
                id: id.clone(),
                parent: folder.to_string(),
                name: val_str(it, &["name_all", "name"]),
                size: 0,
                is_dir: false,
                token: format!("f:{}", id),
                mtime: entry_mtime(it, &["addtime", "time"]),
            });
        }
        if added == 0 {
            break;
        }
    }
    Ok(out)
}

fn lz_parse_fid(e: &Entry) -> (&'static str, String) {
    if let Some(rest) = e.token.strip_prefix("d:") {
        ("d", rest.to_string())
    } else if let Some(rest) = e.token.strip_prefix("f:") {
        ("f", rest.to_string())
    } else if e.is_dir {
        ("d", e.id.clone())
    } else {
        ("f", e.id.clone())
    }
}

fn lz_mkdir(agent: &ureq::Agent, cookie: &str, parent: &str, name: &str) -> Result<(), String> {
    let (uid, vei) = lz_params(agent, cookie)?;
    let parent = if parent.is_empty() { "-1" } else { parent };
    lz_doupload(agent, cookie, &uid, &vei, &[("task", "2"), ("parent_id", parent), ("folder_name", name), ("folder_description", "")], false)?;
    Ok(())
}

fn lz_rename(agent: &ureq::Agent, cookie: &str, e: &Entry, new_name: &str) -> Result<(), String> {
    let (uid, vei) = lz_params(agent, cookie)?;
    let (kind, id) = lz_parse_fid(e);
    if kind == "d" {
        lz_doupload(agent, cookie, &uid, &vei, &[("task", "4"), ("folder_id", &id), ("folder_name", new_name), ("folder_description", "")], false)?;
    } else {
        lz_doupload(agent, cookie, &uid, &vei, &[("task", "46"), ("file_id", &id), ("file_name", new_name), ("type", "2")], false)?;
    }
    Ok(())
}

fn lz_delete(agent: &ureq::Agent, cookie: &str, e: &Entry) -> Result<(), String> {
    let (uid, vei) = lz_params(agent, cookie)?;
    let (kind, id) = lz_parse_fid(e);
    if kind == "d" {
        lz_doupload(agent, cookie, &uid, &vei, &[("task", "3"), ("folder_id", &id)], false)?;
    } else {
        lz_douupload_file(agent, cookie, &uid, &vei, &id)?;
    }
    Ok(())
}

fn lz_douupload_file(agent: &ureq::Agent, cookie: &str, uid: &str, vei: &str, id: &str) -> Result<(), String> {
    lz_doupload(agent, cookie, uid, vei, &[("task", "6"), ("file_id", id)], false).map(|_| ())
}

// ----------------------------------------------------------------------------
// 阿里云盘（alipan.com）：网页 localStorage token（refresh_token）接入
// ----------------------------------------------------------------------------
#[derive(Clone, Debug)]
struct AliCred {
    access: String,
    refresh: String,
    drive_id: String,
    user_id: String,
    nickname: String,
}

fn ali_parse_tokens(raw: &str) -> (String, String, String) {
    let t = raw.trim();
    if let Ok(v) = serde_json::from_str::<Value>(t) {
        let rt = val_str(&v, &["refresh_token", "refreshToken"]);
        let at = val_str(&v, &["access_token", "accessToken"]);
        let dd = val_str(&v, &["default_drive_id", "defaultDriveId", "drive_id", "driveId"]);
        if !rt.is_empty() {
            return (rt, at, dd);
        }
    }
    (t.trim_start_matches("Bearer ").trim().to_string(), String::new(), String::new())
}

fn ali_refresh(agent: &ureq::Agent, raw: &str) -> Result<AliCred, String> {
    let (rt, at0, dd0) = ali_parse_tokens(raw);
    let (access, refresh, drive_resp, user_resp, nick_resp) = if rt.is_empty() {
        if at0.is_empty() || dd0.is_empty() {
            return Err("阿里云盘凭证缺少 refresh_token，请重新网页登录".into());
        }
        (at0, String::new(), String::new(), String::new(), String::new())
    } else {
        let body = json!({ "refresh_token": rt, "grant_type": "refresh_token" }).to_string();
        let headers = [
            ("User-Agent".to_string(), UA_WIN.to_string()),
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Origin".to_string(), "https://www.alipan.com".to_string()),
            ("Referer".to_string(), "https://www.alipan.com/".to_string()),
        ];
        let (status, txt) = http_raw_any(agent, "POST", "https://auth.alipan.com/v2/account/token", &headers, Some(&body))?;
        let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
        let err = val_str(&v, &["message", "error_description", "code"]);
        let at = val_str(&v, &["access_token", "accessToken"]);
        if status >= 400 || at.is_empty() {
            return Err(format!(
                "阿里云盘刷新令牌失败：{}",
                if err.is_empty() { txt.chars().take(120).collect::<String>() } else { err }
            ));
        }
        let nrt = val_str(&v, &["refresh_token", "refreshToken"]);
        (
            at,
            if nrt.is_empty() { rt } else { nrt },
            val_str(&v, &["default_drive_id", "defaultDriveId"]),
            val_str(&v, &["user_id", "userId"]),
            val_str(&v, &["nickname", "nick_name", "name"]),
        )
    };
    let mut c = AliCred {
        access,
        refresh,
        drive_id: if drive_resp.is_empty() { dd0 } else { drive_resp },
        user_id: user_resp,
        nickname: nick_resp,
    };
    if c.drive_id.is_empty() {
        let u = ali_api(agent, &c, "POST", "https://api.alipan.com/v2/user/get", &json!({}))?;
        c.drive_id = val_str(&u, &["default_drive_id", "defaultDriveId"]);
        c.user_id = val_str(&u, &["user_id", "userId"]);
        c.nickname = val_str(&u, &["nickname", "nick_name", "name"]);
    }
    if c.drive_id.is_empty() {
        return Err("阿里云盘未返回默认盘 drive_id".into());
    }
    let stored = json!({
        "access_token": c.access,
        "refresh_token": c.refresh,
        "default_drive_id": c.drive_id,
        "user_id": c.user_id,
        "nickname": c.nickname,
    })
    .to_string();
    let _ = yunx::update_credential("aliyun", &stored);
    Ok(c)
}

fn ali_api(agent: &ureq::Agent, c: &AliCred, method: &str, url: &str, body: &Value) -> Result<Value, String> {
    let headers = [
        ("User-Agent".to_string(), UA_WIN.to_string()),
        ("Authorization".to_string(), format!("Bearer {}", c.access)),
        ("Content-Type".to_string(), "application/json".to_string()),
        ("Origin".to_string(), "https://www.alipan.com".to_string()),
        ("Referer".to_string(), "https://www.alipan.com/".to_string()),
        ("X-Canary".to_string(), "client=web,app=adrive,version=v4.1.0".to_string()),
    ];
    let body_s = body.to_string();
    let (status, txt) = http_raw_any(agent, method, url, &headers, Some(&body_s))?;
    let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
    let code = val_str(&v, &["code"]);
    if status >= 400 || !code.is_empty() {
        let msg = val_str(&v, &["message", "error_description"]);
        return Err(format!(
            "阿里云盘接口错误：{}",
            if msg.is_empty() {
                if !code.is_empty() { code } else { txt.chars().take(120).collect::<String>() }
            } else {
                msg
            }
        ));
    }
    Ok(v)
}

fn ali_list(agent: &ureq::Agent, raw: &str, dir: &str) -> Result<Vec<Entry>, String> {
    let c = ali_refresh(agent, raw)?;
    let parent = if dir.is_empty() { "root" } else { dir };
    let mut out = Vec::new();
    let mut marker = String::new();
    for _ in 0..100 {
        let mut body = json!({
            "drive_id": c.drive_id,
            "parent_file_id": parent,
            "limit": 200,
            "order_by": "name",
            "order_direction": "ASC",
            "fields": "*",
        });
        if !marker.is_empty() {
            body["marker"] = json!(marker);
        }
        let v = ali_api(agent, &c, "POST", "https://api.alipan.com/v2/file/list", &body)?;
        let items = v.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        for it in &items {
            let id = val_str(it, &["file_id", "fileId"]);
            if id.is_empty() {
                continue;
            }
            let is_dir = val_str(it, &["type", "file_type"]) == "folder";
            let mtime = entry_mtime(it, &["updated_at", "updatedAt", "created_at", "createdAt"]);
            out.push(Entry {
                id: id.clone(),
                parent: parent.to_string(),
                name: val_str(it, &["name"]),
                size: it.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                is_dir,
                token: id,
                mtime,
            });
        }
        let next = val_str(&v, &["next_marker", "nextMarker"]);
        if next.is_empty() || next == marker || items.is_empty() {
            break;
        }
        marker = next;
    }
    Ok(out)
}

fn ali_dl(agent: &ureq::Agent, raw: &str, e: &Entry) -> Result<DlSpec, String> {
    let c = ali_refresh(agent, raw)?;
    let v = ali_api(
        agent,
        &c,
        "POST",
        "https://api.alipan.com/v2/file/get_download_url",
        &json!({ "drive_id": c.drive_id, "file_id": e.id, "expire_sec": 14400 }),
    )?;
    let url = val_str(&v, &["url"]);
    if url.is_empty() {
        return Err("阿里云盘未返回下载直链".into());
    }
    Ok(DlSpec {
        url,
        headers: vec![
            ("Referer".into(), "https://www.alipan.com/".into()),
            ("User-Agent".into(), UA_WIN.into()),
        ],
    })
}

fn ali_mkdir(agent: &ureq::Agent, raw: &str, parent: &str, name: &str) -> Result<(), String> {
    let c = ali_refresh(agent, raw)?;
    ali_api(
        agent,
        &c,
        "POST",
        "https://api.alipan.com/adrive/v2/file/createWithFolders",
        &json!({
            "drive_id": c.drive_id,
            "parent_file_id": if parent.is_empty() { "root" } else { parent },
            "name": name,
            "type": "folder",
            "check_name_mode": "refuse",
        }),
    )?;
    Ok(())
}

fn ali_rename(agent: &ureq::Agent, raw: &str, e: &Entry, new_name: &str) -> Result<(), String> {
    let c = ali_refresh(agent, raw)?;
    ali_api(
        agent,
        &c,
        "POST",
        "https://api.alipan.com/v3/file/update",
        &json!({
            "drive_id": c.drive_id,
            "file_id": e.id,
            "name": new_name,
            "check_name_mode": "refuse",
        }),
    )?;
    Ok(())
}

fn ali_delete(agent: &ureq::Agent, raw: &str, e: &Entry) -> Result<(), String> {
    let c = ali_refresh(agent, raw)?;
    ali_api(
        agent,
        &c,
        "POST",
        "https://api.alipan.com/v2/recyclebin/trash",
        &json!({ "drive_id": c.drive_id, "file_id": e.id }),
    )?;
    Ok(())
}

fn ali_move(agent: &ureq::Agent, raw: &str, entries: &[Entry], dest: &str) -> Result<(), String> {
    let c = ali_refresh(agent, raw)?;
    let to = if dest.is_empty() { "root" } else { dest };
    for e in entries {
        let body = json!({
            "requests": [{
                "headers": { "Content-Type": "application/json" },
                "method": "POST",
                "id": e.id,
                "url": "/file/move",
                "body": {
                    "drive_id": c.drive_id,
                    "file_id": e.id,
                    "to_drive_id": c.drive_id,
                    "to_parent_file_id": to,
                },
            }],
            "resource": "file",
        });
        let v = ali_api(agent, &c, "POST", "https://api.alipan.com/v3/batch", &body)?;
        if let Some(st) = v.pointer("/responses/0/status").and_then(|x| x.as_u64()) {
            if st >= 400 {
                return Err(format!("阿里云盘移动失败（HTTP {}）", st));
            }
        }
    }
    Ok(())
}

fn ali_share_canary() -> String {
    "client=web,app=share,version=v2.3.1".to_string()
}

/// 解析阿里云盘分享链接：获取 share_token 并列出根目录
fn ali_share_parse(agent: &ureq::Agent, parsed: &yunx::Parsed) -> Result<(ShareCtx, Vec<Entry>), String> {
    let sid_re = regex::Regex::new(r"/s/([A-Za-z0-9]+)").unwrap();
    let share_id = sid_re.captures(&parsed.url).map(|c| c[1].to_string()).unwrap_or_default();
    if share_id.is_empty() {
        return Err("不是有效的阿里云盘分享链接（缺少 /s/<id>）".into());
    }
    let passcode = parsed.passcode.trim().to_string();
    let h = vec![
        hdr("User-Agent", UA_WIN),
        hdr("Content-Type", "application/json"),
        hdr("Origin", "https://www.alipan.com"),
        hdr("Referer", "https://www.alipan.com/"),
        hdr("X-Canary", &ali_share_canary()),
    ];
    let body = if passcode.is_empty() {
        json!({ "share_id": share_id }).to_string()
    } else {
        json!({ "share_id": share_id, "share_pwd": passcode }).to_string()
    };
    let (st, txt) = http_raw_any(agent, "POST", "https://api.alipan.com/v2/share_link/get_share_token", &h, Some(&body))?;
    let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
    let token = val_str(&v, &["share_token"]);
    if st >= 400 || token.is_empty() {
        let msg = val_str(&v, &["message", "error_description", "code"]);
        return Err(format!(
            "阿里云盘分享令牌获取失败：{}",
            if msg.is_empty() { txt.chars().take(120).collect::<String>() } else { msg }
        ));
    }
    let mut ctx = ShareCtx {
        platform: Platform::Aliyun,
        url: parsed.url.clone(),
        pwd_id: share_id,
        passcode,
        stoken: token,
        extra: String::new(),
    };
    let files = ali_share_list(agent, &mut ctx, "root")?;
    Ok((ctx, files))
}

fn ali_share_list(agent: &ureq::Agent, ctx: &mut ShareCtx, dir: &str) -> Result<Vec<Entry>, String> {
    let parent = if dir.trim().is_empty() { "root" } else { dir.trim() };
    let h = vec![
        hdr("User-Agent", UA_WIN),
        hdr("Content-Type", "application/json"),
        hdr("Origin", "https://www.alipan.com"),
        hdr("Referer", "https://www.alipan.com/"),
        hdr("X-Canary", &ali_share_canary()),
        hdr("x-share-token", &ctx.stoken),
    ];
    let mut out = Vec::new();
    let mut marker = String::new();
    for _ in 0..100 {
        let mut body = json!({
            "image_thumbnail_process": "image/resize,w_160/format,jpeg",
            "image_url_process": "image/resize,w_1920/format,jpeg",
            "limit": 200,
            "order_by": "name",
            "order_direction": "ASC",
            "parent_file_id": parent,
            "share_id": ctx.pwd_id,
            "video_thumbnail_process": "video/snapshot,t_1000,f_jpg,ar_auto,w_300",
        });
        if !marker.is_empty() {
            body["marker"] = json!(marker);
        }
        let (st, txt) = http_raw_any(agent, "POST", "https://api.alipan.com/adrive/v3/file/list", &h, Some(&body.to_string()))?;
        let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
        let code = val_str(&v, &["code"]);
        if st >= 400 || !code.is_empty() {
            let msg = val_str(&v, &["message", "error_description"]);
            return Err(format!(
                "阿里云盘分享目录读取失败：{}",
                if !msg.is_empty() { msg } else if !code.is_empty() { code } else { txt.chars().take(120).collect::<String>() }
            ));
        }
        let items = v.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        for it in &items {
            let id = val_str(it, &["file_id", "fileId"]);
            if id.is_empty() {
                continue;
            }
            let is_dir = matches!(val_str(it, &["type", "file_type"]).as_str(), "folder" | "dir");
            let mtime = entry_mtime(it, &["updated_at", "updatedAt", "created_at", "createdAt"]);
            if ctx.extra.is_empty() {
                let did = val_str(it, &["drive_id", "driveId"]);
                if !did.is_empty() {
                    ctx.extra = did;
                }
            }
            out.push(Entry {
                id: id.clone(),
                parent: parent.to_string(),
                name: val_str(it, &["name"]),
                size: it.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                is_dir,
                token: id,
                mtime,
            });
        }
        let next = val_str(&v, &["next_marker", "nextMarker"]);
        if next.is_empty() || next == marker || items.is_empty() {
            break;
        }
        marker = next;
    }
    Ok(out)
}

fn ali_share_dl(agent: &ureq::Agent, ctx: &ShareCtx, e: &Entry) -> Result<DlSpec, String> {
    let raw = cookie_of(Platform::Aliyun);
    if raw.trim().is_empty() {
        return Err("下载阿里云盘分享文件需先在「账号」页登录阿里云盘".into());
    }
    let c = ali_refresh(agent, &raw)?;
    let drive_id = if ctx.extra.is_empty() { c.drive_id.clone() } else { ctx.extra.clone() };
    let h = vec![
        hdr("User-Agent", UA_WIN),
        hdr("Content-Type", "application/json"),
        hdr("Origin", "https://www.alipan.com"),
        hdr("Referer", "https://www.alipan.com/"),
        hdr("X-Canary", &ali_share_canary()),
        hdr("Authorization", &format!("Bearer {}", c.access)),
        hdr("x-share-token", &ctx.stoken),
    ];
    let body = json!({
        "drive_id": drive_id,
        "file_id": e.id,
        "expire_sec": 14400,
        "share_id": ctx.pwd_id,
    })
    .to_string();
    let (st, txt) = http_raw_any(agent, "POST", "https://api.alipan.com/v2/file/get_share_link_download_url", &h, Some(&body))?;
    let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
    let url = val_str(&v, &["download_url", "downloadUrl", "url"]);
    if st >= 400 || url.is_empty() {
        let msg = val_str(&v, &["message", "error_description", "code"]);
        return Err(format!(
            "阿里云盘分享文件取直链失败：{}",
            if msg.is_empty() { txt.chars().take(120).collect::<String>() } else { msg }
        ));
    }
    Ok(DlSpec {
        url,
        headers: vec![hdr("User-Agent", UA_WIN), hdr("Referer", "https://www.alipan.com/")],
    })
}

fn ali_share_save(_ctx: &ShareCtx, _entries: &[Entry], _to_dir: &str) -> Result<(), String> {
    Err("阿里云盘分享转存暂未接入，可直接下载或登录后手动转存".into())
}

fn ali_account_info(agent: &ureq::Agent, cred: &str) -> AccountInfo {
    match ali_refresh(agent, cred) {
        Ok(mut c) => {
            if c.nickname.is_empty() || c.user_id.is_empty() {
                if let Ok(u) = ali_api(agent, &c, "POST", "https://api.alipan.com/v2/user/get", &json!({})) {
                    let uid = val_str(&u, &["user_id", "userId"]);
                    let nick = val_str(&u, &["nickname", "nick_name", "name"]);
                    if !uid.is_empty() {
                        c.user_id = uid;
                    }
                    if !nick.is_empty() {
                        c.nickname = nick;
                    }
                }
            }
            // 个人空间容量（Web 端 v2 接口）：personal_space_info.used_size / total_size
            let mut used = None;
            let mut total = None;
            if let Ok(q) = ali_api(agent, &c, "POST", "https://api.alipan.com/v2/databox/get_personal_info", &json!({})) {
                let ps = q
                    .get("personal_space_info")
                    .or_else(|| q.get("personalSpaceInfo"))
                    .unwrap_or(&Value::Null);
                let u = val_u64(ps, &["used_size", "usedSize"]);
                let t = val_u64(ps, &["total_size", "totalSize"]);
                if t > 0 {
                    used = Some(u);
                    total = Some(t);
                }
            }
            AccountInfo {
                valid: Some(true),
                nickname: if c.nickname.is_empty() { "阿里云盘用户".into() } else { c.nickname },
                account: c.user_id,
                used,
                total,
                unlimited: false,
                err: String::new(),
            }
        }
        Err(e) => AccountInfo { valid: Some(false), err: e, ..Default::default() },
    }
}

// ----------------------------------------------------------------------------
// 天翼云盘（cloud.189.cn）：网页 Cookie 接入
// ----------------------------------------------------------------------------
fn ty_headers(cookie: &str) -> Vec<(String, String)> {
    vec![
        ("User-Agent".to_string(), UA_WIN.to_string()),
        ("Referer".to_string(), "https://cloud.189.cn/".to_string()),
        ("Accept".to_string(), "application/json;charset=UTF-8".to_string()),
        ("Cookie".to_string(), cookie.to_string()),
    ]
}

fn ty_api(
    agent: &ureq::Agent,
    cookie: &str,
    method: &str,
    url: &str,
    form: Option<&[(String, String)]>,
) -> Result<Value, String> {
    let mut full = url.to_string();
    let body = form.map(|f| {
        f.iter()
            .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
            .collect::<Vec<_>>()
            .join("&")
    });
    if method == "GET" {
        full.push_str(if full.contains('?') { "&noCache=" } else { "?noCache=" });
        full.push_str(&now_ms().to_string());
    }
    let mut headers = ty_headers(cookie);
    if body.is_some() {
        headers.push(("Content-Type".to_string(), "application/x-www-form-urlencoded; charset=UTF-8".to_string()));
    }
    let (status, txt) = http_raw_any(agent, method, &full, &headers, body.as_deref())?;
    let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
    let err_raw = val_str(&v, &["errorCode", "error_code", "code"]);
    let err_code = if err_raw == "0" { String::new() } else { err_raw };
    let res_code = v.get("res_code").map(|x| x.as_i64().unwrap_or_else(|| x.as_str().and_then(|s| s.parse().ok()).unwrap_or(0))).unwrap_or(0);
    if status >= 400 || !err_code.is_empty() || res_code != 0 {
        let msg = val_str(&v, &["errorMessage", "res_message", "message", "msg"]);
        return Err(format!(
            "天翼云盘接口错误：{}",
            if msg.is_empty() {
                if !err_code.is_empty() { err_code } else { format!("HTTP {} {}", status, txt.chars().take(100).collect::<String>()) }
            } else {
                msg
            }
        ));
    }
    Ok(v)
}

fn ty_list(agent: &ureq::Agent, cookie: &str, dir: &str) -> Result<Vec<Entry>, String> {
    let folder = if dir.is_empty() { "-11" } else { dir };
    let mut out = Vec::new();
    let mut page = 1u32;
    loop {
        let url = format!(
            "https://cloud.189.cn/api/open/file/listFiles.action?pageSize=60&pageNum={}&mediaType=0&folderId={}&iconOption=5&orderBy=lastOpTime&descending=false",
            page,
            enc(folder)
        );
        let v = ty_api(agent, cookie, "GET", &url, None)?;
        let ao = v.get("fileListAO").cloned().unwrap_or(Value::Null);
        let folders = ao.get("folderList").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        let files = ao.get("fileList").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        if folders.is_empty() && files.is_empty() {
            break;
        }
        let n = folders.len() + files.len();
        for it in &folders {
            let id = val_str(it, &["id"]);
            if id.is_empty() {
                continue;
            }
            out.push(Entry {
                id,
                parent: folder.to_string(),
                name: val_str(it, &["name"]),
                size: 0,
                is_dir: true,
                token: String::new(),
                mtime: entry_mtime(it, &["lastOpTime", "lastModifyTime", "createTime"]),
            });
        }
        for it in &files {
            let id = val_str(it, &["id"]);
            if id.is_empty() {
                continue;
            }
            out.push(Entry {
                id,
                parent: folder.to_string(),
                name: val_str(it, &["name"]),
                size: it.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                is_dir: false,
                token: String::new(),
                mtime: entry_mtime(it, &["lastOpTime", "lastModifyTime", "createTime"]),
            });
        }
        if n < 60 || page >= 200 {
            break;
        }
        page += 1;
    }
    Ok(out)
}

fn ty_dl(agent: &ureq::Agent, cookie: &str, e: &Entry) -> Result<DlSpec, String> {
    let url = format!("https://cloud.189.cn/api/portal/getFileInfo.action?fileId={}", enc(&e.id));
    let v = ty_api(agent, cookie, "GET", &url, None)?;
    let mut u = val_str(&v, &["fileDownloadUrl", "downloadUrl"]);
    if u.is_empty() {
        return Err("天翼云盘未返回下载直链".into());
    }
    if u.starts_with("//") {
        u = format!("https:{}", u);
    } else if u.starts_with("http://") {
        u = format!("https://{}", &u[7..]);
    }
    Ok(DlSpec {
        url: u,
        headers: vec![
            ("Cookie".into(), cookie.to_string()),
            ("Referer".into(), "https://cloud.189.cn/".into()),
            ("User-Agent".into(), UA_WIN.into()),
        ],
    })
}

fn ty_mkdir(agent: &ureq::Agent, cookie: &str, parent: &str, name: &str) -> Result<(), String> {
    let form = vec![
        ("parentFolderId".to_string(), if parent.is_empty() { "-11".to_string() } else { parent.to_string() }),
        ("folderName".to_string(), name.to_string()),
    ];
    ty_api(agent, cookie, "POST", "https://cloud.189.cn/api/open/file/createFolder.action", Some(&form))?;
    Ok(())
}

fn ty_rename(agent: &ureq::Agent, cookie: &str, e: &Entry, new_name: &str) -> Result<(), String> {
    let (url, id_key, name_key) = if e.is_dir {
        ("https://cloud.189.cn/api/open/file/renameFolder.action", "folderId", "destFolderName")
    } else {
        ("https://cloud.189.cn/api/open/file/renameFile.action", "fileId", "destFileName")
    };
    let form = vec![(id_key.to_string(), e.id.clone()), (name_key.to_string(), new_name.to_string())];
    ty_api(agent, cookie, "POST", url, Some(&form))?;
    Ok(())
}

fn ty_batch(agent: &ureq::Agent, cookie: &str, kind: &str, target: &str, entries: &[Entry]) -> Result<(), String> {
    let infos: Vec<Value> = entries
        .iter()
        .map(|e| json!({ "fileId": e.id, "fileName": e.name, "isFolder": if e.is_dir { 1 } else { 0 } }))
        .collect();
    let form = vec![
        ("type".to_string(), kind.to_string()),
        ("targetFolderId".to_string(), target.to_string()),
        ("taskInfos".to_string(), Value::Array(infos).to_string()),
    ];
    ty_api(agent, cookie, "POST", "https://cloud.189.cn/api/open/batch/createBatchTask.action", Some(&form))?;
    Ok(())
}

fn ty_account_info(agent: &ureq::Agent, cookie: &str) -> AccountInfo {
    let mut info = AccountInfo { valid: Some(false), ..Default::default() };
    match ty_api(agent, cookie, "GET", "https://cloud.189.cn/api/portal/getUserSizeInfo.action", None) {
        Ok(v) => {
            info.valid = Some(true);
            let base = v.get("userSizeInfo").cloned().unwrap_or(v);
            let cap = base.get("cloudCapacityInfo").cloned().unwrap_or(Value::Null);
            let used = val_u64(&cap, &["usedSize"]).max(val_u64(&base, &["usedSize"]));
            let total = val_u64(&cap, &["totalSize"]).max(val_u64(&base, &["totalSize"]));
            if used > 0 || total > 0 {
                info.used = Some(used);
                info.total = Some(total);
            }
            let nick = val_str(&base, &["nickName", "nickname", "userName", "name"]);
            info.nickname = if nick.is_empty() { "天翼云盘用户".into() } else { nick };
            let acct = val_str(&base, &["loginName", "mobile", "account"]);
            info.account = acct;
            info.err.clear();
        }
        Err(e) => {
            info.valid = Some(false);
            info.err = e;
        }
    }
    info
}

// ----------------------------------------------------------------------------
// 城通网盘（ctfile.com）：开放接口 session token 接入（REST v1 public API）
// ----------------------------------------------------------------------------
fn ct_code(v: &Value) -> i64 {
    v.get("code")
        .map(|x| x.as_i64().unwrap_or_else(|| x.as_str().and_then(|s| s.parse().ok()).unwrap_or(0)))
        .unwrap_or(0)
}

fn ct_session(cred: &str) -> String {
    let t = cred.trim();
    if ct_web_auth(t).is_some() {
        return String::new();
    }
    if t.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<Value>(t) {
            let s = val_str(&v, &["session", "token", "login_key", "session_token"]);
            if !s.is_empty() {
                return s.trim().trim_start_matches("Bearer ").trim().to_string();
            }
        }
    }
    let mut s = t;
    if let Some(pos) = s.find("session=") {
        s = s[pos + "session=".len()..].split('&').next().unwrap_or("");
    }
    s.trim().trim_matches('"').trim_start_matches("Bearer ").trim().to_string()
}

fn ct_post(agent: &ureq::Agent, path: &str, body: Value) -> Result<Value, String> {
    let url = format!("https://rest.ctfile.com{}", path);
    let headers = [
        ("User-Agent".to_string(), UA_WIN.to_string()),
        ("Content-Type".to_string(), "application/json".to_string()),
        ("Accept".to_string(), "application/json".to_string()),
        ("Origin".to_string(), "https://www.ctfile.com".to_string()),
        ("Referer".to_string(), "https://www.ctfile.com/".to_string()),
    ];
    let body_s = body.to_string();
    let (status, txt) = http_raw_any(agent, "POST", &url, &headers, Some(&body_s))?;
    let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
    let code = ct_code(&v);
    if status >= 400 || code != 200 {
        let msg = val_str(&v, &["message", "msg"]);
        let err = if status == 401 || code == 401 {
            "城通网盘登录凭证无效或已过期（session 有效期约 3 天），请重新登录或在官网「开放接口登录密钥管理」重新生成密钥".to_string()
        } else if !msg.is_empty() {
            format!("城通网盘接口错误：{}", netdisk_error_reason(status, Some(code), "", &msg, 0))
        } else if txt.trim().is_empty() {
            format!("城通网盘接口错误（HTTP {}）", status)
        } else {
            format!("城通网盘接口返回异常：{}", netdisk_http_error(status, &txt))
        };
        return Err(err);
    }
    Ok(v)
}

// ----------------------------------------------------------------------------
// 城通网盘网页端凭证（kind=ctweb）：官方 my.ctfile.com 同款 v4 Bearer 接口
// 账号密码登录（exchange-token）与「网页登录」都走这里，不再依赖仅限会员的开放接口密钥。
// ----------------------------------------------------------------------------
#[derive(Clone, Default)]
struct CtWebAuth {
    token: String,
    refresh: String,
    /// 访问令牌过期时间（Unix 毫秒；0 = 未知）
    expires_ms: u64,
}

fn ct_web_auth(cred: &str) -> Option<CtWebAuth> {
    let t = cred.trim();
    if !t.starts_with('{') {
        return None;
    }
    let v: Value = serde_json::from_str(t).ok()?;
    if val_str(&v, &["kind"]) != "ctweb" {
        return None;
    }
    let token = val_str(&v, &["token", "access_token"])
        .trim()
        .trim_start_matches("Bearer ")
        .trim()
        .to_string();
    if token.is_empty() {
        return None;
    }
    let expires_ms = v
        .get("expires_ms")
        .or_else(|| v.get("access_token_expiry"))
        .map(|x| x.as_u64().or_else(|| x.as_str().and_then(|s| s.trim().parse::<u64>().ok())).unwrap_or(0))
        .unwrap_or(0);
    Some(CtWebAuth {
        token,
        refresh: val_str(&v, &["refresh_token", "refresh"]).trim().to_string(),
        expires_ms,
    })
}

fn ct_web_cred(a: &CtWebAuth) -> String {
    json!({
        "kind": "ctweb",
        "token": a.token,
        "refresh_token": a.refresh,
        "expires_ms": a.expires_ms,
    })
    .to_string()
}

/// 城通网页端统一 POST（api.ctfile.com/home/...，Bearer 鉴权）。
/// 访问令牌过期或返回 401 时自动用 refresh_token 续期一次，再重试原请求。
fn ct_web_post(agent: &ureq::Agent, cred: &str, path: &str, body: &Value) -> Result<Value, String> {
    let mut auth = ct_web_auth(cred)
        .ok_or_else(|| "城通网盘登录凭据无效，请重新登录".to_string())?;
    // 本地已知过期：先续期
    if auth.expires_ms > 0 && auth.expires_ms <= now_ms() + 5_000 {
        let _ = ct_web_refresh(agent, &mut auth);
    }
    let body_s = body.to_string();
    let mut refreshed = false;
    loop {
        let url = format!("https://api.ctfile.com{}", path);
        let headers = [
            ("User-Agent".to_string(), UA_WIN.to_string()),
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Accept".to_string(), "application/json".to_string()),
            ("Origin".to_string(), "https://my.ctfile.com".to_string()),
            ("Referer".to_string(), "https://my.ctfile.com/".to_string()),
            ("Authorization".to_string(), format!("Bearer {}", auth.token)),
        ];
        let (status, txt) = http_raw_any(agent, "POST", &url, &headers, Some(&body_s))?;
        let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
        let code = ct_code(&v);
        let msg = val_str(&v, &["message", "msg", "error"]);
        let low = msg.to_lowercase();
        let auth_fail = status == 401
            || code == 401
            || low.contains("token")
            || low.contains("登录已过期")
            || low.contains("请先登录")
            || low.contains("未登录");
        if status < 400 && (code == 200 || code == 0) {
            return Ok(v);
        }
        if auth_fail && !refreshed && !auth.refresh.is_empty() && ct_web_refresh(agent, &mut auth).is_ok() {
            refreshed = true;
            continue;
        }
        if auth_fail {
            return Err("城通网盘网页登录已失效，请在账号页重新选择「去登录」".to_string());
        }
        let err_code = val_str(&v, &["error_code"]);
        return Err(if !msg.is_empty() {
            format!("城通网盘接口错误：{}", netdisk_error_reason(status, Some(code), &err_code, &msg, 0))
        } else if txt.trim().is_empty() {
            format!("城通网盘接口错误（HTTP {}）", status)
        } else {
            format!("城通网盘接口返回异常：{}", netdisk_http_error(status, &txt))
        });
    }
}

fn ct_web_refresh(agent: &ureq::Agent, auth: &mut CtWebAuth) -> Result<(), String> {
    if auth.refresh.is_empty() {
        return Err("城通网盘网页登录已失效，请重新登录".into());
    }
    let url = "https://api.ctfile.com/home/user/auth/refresh-token";
    let headers = [
        ("User-Agent".to_string(), UA_WIN.to_string()),
        ("Content-Type".to_string(), "application/json".to_string()),
        ("Accept".to_string(), "application/json".to_string()),
        ("Origin".to_string(), "https://my.ctfile.com".to_string()),
        ("Referer".to_string(), "https://my.ctfile.com/".to_string()),
    ];
    let body = json!({ "refresh_token": auth.refresh, "rotate_token": false }).to_string();
    let (status, txt) = http_raw_any(agent, "POST", url, &headers, Some(&body))?;
    let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
    let code = ct_code(&v);
    let data = v.get("data").filter(|x| x.is_object()).cloned().unwrap_or_else(|| v.clone());
    let token = val_str(&data, &["token", "access_token"]).trim().trim_start_matches("Bearer ").trim().to_string();
    if status >= 400 || !(code == 200 || code == 0) || token.is_empty() {
        return Err("城通网盘网页登录已失效，请重新登录".into());
    }
    auth.token = token;
    let new_refresh = val_str(&data, &["refresh_token"]).trim().to_string();
    if !new_refresh.is_empty() {
        auth.refresh = new_refresh;
    }
    let expires_in = data
        .get("expires_in")
        .or_else(|| v.get("expires_in"))
        .map(|x| x.as_u64().or_else(|| x.as_str().and_then(|s| s.parse().ok())).unwrap_or(0))
        .unwrap_or(0);
    auth.expires_ms = if expires_in > 0 { now_ms() + expires_in * 1000 } else { 0 };
    Ok(())
}

fn ct_web_workspace(agent: &ureq::Agent, cred: &str) -> Result<i64, String> {
    let v = ct_web_post(agent, cred, "/home/workspace/manage/list", &json!({ "start": 0, "pagesize": 100 }))?;
    let pick = |arr: Option<&Value>| -> Option<i64> {
        arr.and_then(|x| x.as_array()).and_then(|a| a.first()).and_then(|w| {
            w.get("id")
                .or_else(|| w.get("workspace_id"))
                .and_then(|x| x.as_i64().or_else(|| x.as_str().and_then(|s| s.trim().parse::<i64>().ok())))
        })
    };
    let mut ws = pick(v.get("workspaces"));
    if ws.is_none() {
        if let Some(d) = v.get("data") {
            ws = pick(d.get("workspaces")).or_else(|| pick(d.get("list"))).or_else(|| pick(Some(d)));
        }
    }
    match ws {
        Some(id) if id > 0 => Ok(id),
        _ => Err("城通网盘未返回可用工作区（请确认账号已激活网页端空间）".into()),
    }
}

fn ct_web_mkdir(agent: &ureq::Agent, cred: &str, parent: &str, name: &str) -> Result<(), String> {
    let ws = ct_web_workspace(agent, cred)?;
    let folder = if parent.trim().is_empty() { "d0" } else { parent.trim() };
    ct_web_post(
        agent,
        cred,
        "/home/file/manage/create-folder",
        &json!({ "workspace_id": ws, "folder_id": folder, "name": name }),
    )?;
    Ok(())
}

fn ct_web_rename(agent: &ureq::Agent, cred: &str, e: &Entry, new_name: &str) -> Result<(), String> {
    let ws = ct_web_workspace(agent, cred)?;
    ct_web_post(
        agent,
        cred,
        "/home/file/manage/rename",
        &json!({ "id": e.id, "name": new_name, "workspace_id": ws, "is_rename": 1 }),
    )?;
    Ok(())
}

fn ct_web_delete(agent: &ureq::Agent, cred: &str, e: &Entry) -> Result<(), String> {
    let ws = ct_web_workspace(agent, cred)?;
    ct_web_post(
        agent,
        cred,
        "/home/file/manage/delete",
        &json!({ "ids": e.id, "workspace_id": ws, "force": 0 }),
    )?;
    Ok(())
}

fn ct_web_move(agent: &ureq::Agent, cred: &str, entries: &[Entry], dest: &str) -> Result<(), String> {
    let ws = ct_web_workspace(agent, cred)?;
    let ids = entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>().join(",");
    let target = if dest.trim().is_empty() { "d0" } else { dest.trim() };
    ct_web_post(
        agent,
        cred,
        "/home/file/manage/move",
        &json!({ "workspace_id": ws, "ids": ids, "target_folder_id": target, "target_workspace_id": ws }),
    )?;
    Ok(())
}

fn ct_web_entry_key(it: &Value) -> (String, bool) {
    let mut key = val_str(it, &["fid", "key", "id"]);
    let is_dir = val_str(it, &["type"]).eq_ignore_ascii_case("folder")
        || it.get("is_folder").and_then(|x| x.as_bool()).unwrap_or(false)
        || val_str(it, &["icon"]) == "folder"
        || val_str(it, &["ext"]) == "folder"
        || key.starts_with('d');
    if !key.is_empty() && !key.starts_with('d') && !key.starts_with('f') {
        key = format!("{}{}", if is_dir { "d" } else { "f" }, key);
    }
    (key, is_dir)
}

fn ct_web_list(agent: &ureq::Agent, cred: &str, dir: &str) -> Result<Vec<Entry>, String> {
    let ws = ct_web_workspace(agent, cred)?;
    let folder = if dir.trim().is_empty() { "d0" } else { dir.trim() };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut start = 0u32;
    for _ in 0..200 {
        let v = ct_web_post(
            agent,
            cred,
            "/home/file/browse/list",
            &json!({
                "workspace_id": ws,
                "folder_id": folder,
                "orderby": "az",
                "filter": "all",
                "keyword": "",
                "start": start,
                "pagesize": 100,
            }),
        )?;
        let data = v.get("data").filter(|x| x.is_object());
        let results = data
            .and_then(|d| d.get("results"))
            .or_else(|| v.get("results"))
            .or_else(|| v.get("items"))
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default();
        if results.is_empty() {
            break;
        }
        let n = results.len();
        let mut added = 0;
        for it in &results {
            let (key, is_dir) = ct_web_entry_key(it);
            if key.is_empty() || !seen.insert(key.clone()) {
                continue;
            }
            added += 1;
            let size = it
                .get("size")
                .map(|x| x.as_u64().or_else(|| x.as_str().and_then(|s| s.trim().parse::<u64>().ok())).unwrap_or(0))
                .unwrap_or(0);
            out.push(Entry {
                id: key.clone(),
                parent: folder.to_string(),
                name: val_str(it, &["name"]),
                size: if is_dir { 0 } else { size },
                is_dir,
                token: key,
                mtime: entry_mtime(it, &["date", "time", "add_time", "lastOpTime", "updated_at"]),
            });
        }
        if added == 0 || n < 100 {
            break;
        }
        start = start.saturating_add(n as u32);
    }
    Ok(out)
}

fn ct_web_dl(agent: &ureq::Agent, cred: &str, e: &Entry) -> Result<DlSpec, String> {
    let ws = ct_web_workspace(agent, cred)?;
    let v = ct_web_post(
        agent,
        cred,
        "/home/file/browse/create-download-auth",
        &json!({ "ids": e.id, "workspace_id": ws }),
    )?;
    let auth = if v.get("download_signature").is_some() {
        v.clone()
    } else {
        v.get("data").cloned().unwrap_or(Value::Null)
    };
    let sig0 = val_str(&auth, &["download_signature"]);
    if sig0.is_empty() {
        return Err("城通网盘未返回下载授权，请稍后重试".into());
    }
    let want = ct_plain_id(&e.id);
    let mut sign = String::new();
    let mut cursor = Value::Null;
    for _ in 0..50 {
        let mut body = json!({
            "userid": auth.get("userid").cloned().unwrap_or(json!(0)),
            "downuid": auth.get("downuid").cloned().unwrap_or(json!(0)),
            "ids": auth.get("ids").cloned().unwrap_or(json!(e.id)),
            "workspace_id": auth.get("workspace_id").cloned().unwrap_or(json!(ws)),
            "expires_at": auth.get("expires_at").cloned().unwrap_or(json!(0)),
            "download_signature": auth.get("download_signature").cloned().unwrap_or(json!("")),
            "limit": 500,
        });
        if !cursor.is_null() {
            body["cursor"] = cursor.clone();
        }
        let lv = ct_web_post(agent, cred, "/home/file/browse/download-list", &body)?;
        let results = lv
            .get("results")
            .or_else(|| lv.get("data").and_then(|d| d.get("results")))
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default();
        for it in &results {
            let fid = val_str(it, &["fid", "key", "id"]);
            if ct_plain_id(&fid) == want {
                let s = val_str(it, &["download_sign", "download_signature"]);
                if !s.is_empty() {
                    sign = s;
                    break;
                }
            }
        }
        if !sign.is_empty() {
            break;
        }
        let has_more = lv.get("has_more").and_then(|x| x.as_bool()).unwrap_or(false);
        let next = lv.get("next_cursor").cloned().unwrap_or(Value::Null);
        if !has_more || next.is_null() || next == cursor {
            break;
        }
        cursor = next;
    }
    if sign.is_empty() {
        return Err("城通网盘未返回下载签名（请确认文件仍在网盘且账号有下载权限）".into());
    }
    let mut last_err = String::new();
    for carrier in [0u64, 1, 2, 3, 7] {
        match ct_web_post(
            agent,
            cred,
            "/home/file/browse/fetch-url-direct",
            &json!({ "download_sign": sign, "carrier": carrier }),
        ) {
            Ok(fv) => {
                let data = fv.get("data").cloned().unwrap_or(Value::Null);
                let mut url = val_str(&data, &["download_url", "url"]);
                if url.is_empty() {
                    url = val_str(&fv, &["download_url", "url"]);
                }
                if !url.is_empty() {
                    if url.starts_with("//") {
                        url = format!("https:{}", url);
                    }
                    return Ok(DlSpec {
                        url,
                        headers: vec![
                            ("User-Agent".into(), UA_WIN.into()),
                            ("Referer".into(), "https://my.ctfile.com/".into()),
                        ],
                    });
                }
                last_err = "城通网盘未返回下载地址（普通账号下载速度可能受限）".into();
            }
            Err(err) => last_err = err,
        }
    }
    Err(if last_err.is_empty() { "城通网盘未返回下载地址".into() } else { last_err })
}

fn ct_web_upload(
    agent: &ureq::Agent,
    cred: &str,
    dir: &str,
    path: &std::path::Path,
    name: &str,
    progress: &mut dyn FnMut(u64),
    canceled: &dyn Fn() -> bool,
) -> Result<(), String> {
    let ws = ct_web_workspace(agent, cred)?;
    let folder = if dir.trim().is_empty() { "d0" } else { dir.trim() };
    let data = read_file_progress(path, progress, canceled)?;
    let size = data.len() as u64;
    let head = &data[..data.len().min(1_000_000)];
    let checksum = hex_of(&md5(head));
    let init = ct_web_post(
        agent,
        cred,
        "/home/file/manage/upload",
        &json!({
            "folder_id": folder,
            "path": name,
            "size": size,
            "checksum": checksum,
            "workspace_id": ws,
            "carrier": 0,
        }),
    )?;
    let exists = init.get("exists").and_then(|x| x.as_u64()) == Some(1)
        || init.get("exists").and_then(|x| x.as_bool()).unwrap_or(false)
        || init.get("instant_upload").and_then(|x| x.as_bool()).unwrap_or(false);
    if exists {
        progress(size);
        return Ok(());
    }
    let mut upload_url = val_str(&init, &["uploadUrl", "upload_url"]);
    if upload_url.is_empty() {
        let d = init.get("data").cloned().unwrap_or(Value::Null);
        upload_url = val_str(&d, &["uploadUrl", "upload_url"]);
    }
    if upload_url.is_empty() {
        return Err("城通网盘未返回上传地址，请稍后重试".into());
    }
    if upload_url.starts_with("//") {
        upload_url = format!("https:{}", upload_url);
    }
    let server_name = {
        let n = val_str(&init, &["file_name", "fileName"]);
        if n.is_empty() { name.to_string() } else { n }
    };
    let transfer_id = format!("{:x}-{:x}", now_ms(), std::process::id());
    let session_hash = md5_hex(&format!("{}\0{}\0{}", checksum, size, transfer_id));
    let sep = if upload_url.contains('?') { '&' } else { '?' };
    let put_url = format!(
        "{}{}hash={}&path={}&contentlength={}",
        upload_url,
        sep,
        session_hash,
        enc(&server_name),
        size
    );
    let resp = agent
        .put(&put_url)
        .set("User-Agent", UA_WIN)
        .set("Origin", "https://my.ctfile.com")
        .set("Referer", "https://my.ctfile.com/")
        .set("Content-Type", "application/octet-stream")
        .send_bytes(&data);
    match resp {
        Ok(r) => {
            let txt = r.into_string().unwrap_or_default();
            let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
            let code = ct_code(&v);
            let msg = val_str(&v, &["message", "msg", "error"]);
            let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
            let got_size = v.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
            if code == 200 && msg == "upload complete" && id > 0 && got_size == size {
                progress(size);
                Ok(())
            } else if code == 200 && msg == "upload complete" && id > 0 {
                // 个别情况下服务端不回填 size，确认已生成文件 ID 即视为完成
                progress(size);
                Ok(())
            } else {
                Err(format!(
                    "城通网盘上传未完成：{}",
                    if msg.is_empty() { format!("code={}", code) } else { netdisk_error_reason(0, Some(code), "", &msg, 0) }
                ))
            }
        }
        Err(e) => Err(upload_err_text(Platform::Chengtong, "上传", e)),
    }
}

fn ct_web_account_info(agent: &ureq::Agent, cred: &str) -> AccountInfo {
    let v = match ct_web_post(agent, cred, "/home/user/profile/info", &json!({})) {
        Ok(v) => v,
        Err(e) => return AccountInfo { valid: Some(false), err: e, ..Default::default() },
    };
    let d = v.get("data").cloned().unwrap_or(Value::Null);
    let u = d
        .get("user")
        .filter(|x| x.is_object())
        .or_else(|| v.get("user").filter(|x| x.is_object()))
        .or_else(|| d.get("userinfo").filter(|x| x.is_object()))
        .unwrap_or(&d);
    let mut info = AccountInfo { valid: Some(true), ..Default::default() };
    // 昵称只取真正的昵称/显示名；username 常常就是邮箱/手机号，绝不能当昵称原样展示
    let nick = val_str(u, &["nickname", "nick_name", "display_name"]);
    let uname = val_str(u, &["username", "email", "mobile", "phone"]);
    let uid = val_str(u, &["userid", "id", "uid"]);
    info.nickname = if nick.is_empty() || nick.contains('@') {
        String::new()
    } else if raw_phone_digits(&nick).is_some() {
        mask_raw_phone(&nick)
    } else {
        nick
    };
    info.account = if !uname.is_empty() { uname } else { uid };
    // 容量：优先用 workspace_id=0 查账号总配额（与官方网页端全局容量一致），失败或无 total 时再用当前工作区 ID 兜底重试
    let mut ws_ids: Vec<i64> = vec![0];
    if let Ok(ws) = ct_web_workspace(agent, cred) {
        if ws > 0 && !ws_ids.contains(&ws) {
            ws_ids.push(ws);
        }
    }
    for ws in ws_ids {
        if let Ok(q) = ct_web_post(agent, cred, "/home/workspace/quota/info", &json!({ "workspace_id": ws })) {
            let qi = q
                .get("quota_info")
                .filter(|x| x.is_object())
                .or_else(|| q.get("data").and_then(|x| x.get("quota_info")))
                .or_else(|| q.get("data").filter(|x| x.is_object()))
                .unwrap_or(&q);
            let qu = |keys: &[&str]| -> u64 {
                for k in keys {
                    if let Some(x) = qi.get(*k) {
                        if let Some(n) = x.as_u64() {
                            return n;
                        }
                        if let Some(n) = x.as_f64() {
                            if n > 0.0 {
                                return n as u64;
                            }
                        }
                        if let Some(s) = x.as_str() {
                            if let Ok(n) = s.trim().parse::<u64>() {
                                return n;
                            }
                        }
                    }
                }
                0
            };
            let total = qu(&["max_public_storage"]).saturating_add(qu(&["max_private_storage"]));
            let used = qu(&["used_public_space", "space_used"]).saturating_add(qu(&["used_private_space"]));
            if total > 0 {
                info.total = Some(total);
                info.used = Some(used);
                break;
            }
        }
    }
    info
}

/// 城通 key（d123 文件夹 / f456 文件）→ 接口参数里的纯数字 ID（根目录 d0 → 0）
fn ct_plain_id(key: &str) -> String {
    let k = key.trim();
    if k.is_empty() {
        return "0".to_string();
    }
    let mut ch = k.chars();
    let first = ch.next().unwrap_or(' ');
    if (first == 'd' || first == 'D' || first == 'f' || first == 'F') && !ch.as_str().is_empty() {
        ch.as_str().to_string()
    } else {
        k.to_string()
    }
}

fn ct_list(agent: &ureq::Agent, cred: &str, dir: &str) -> Result<Vec<Entry>, String> {
    if ct_web_auth(cred).is_some() {
        return ct_web_list(agent, cred, dir);
    }
    let sess = ct_session(cred);
    if sess.is_empty() {
        return Err("还没有填写城通网盘 session 凭证".into());
    }
    let folder = if dir.trim().is_empty() { "d0" } else { dir.trim() };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut start = 0u32;
    for _ in 0..200 {
        let v = ct_post(
            agent,
            "/v1/public/file/list",
            json!({
                "session": sess,
                "folder_id": folder,
                "orderby": "az",
                "start": start.to_string(),
                "filter": "null",
            }),
        )?;
        let results = v.get("results").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        if results.is_empty() {
            break;
        }
        let n = results.len();
        let mut added = 0;
        for it in &results {
            let mut key = val_str(it, &["key", "id"]);
            if key.is_empty() {
                continue;
            }
            if !key.starts_with('d') && !key.starts_with('f') {
                let is_folder = val_str(it, &["icon"]) == "folder";
                key = format!("{}{}", if is_folder { "d" } else { "f" }, key);
            }
            if !seen.insert(key.clone()) {
                continue;
            }
            added += 1;
            let is_dir = key.starts_with('d') || val_str(it, &["icon"]) == "folder";
            out.push(Entry {
                id: key.clone(),
                parent: folder.to_string(),
                name: val_str(it, &["name"]),
                size: it.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                is_dir,
                token: key,
                mtime: entry_mtime(it, &["date", "add_time", "lastOpTime"]),
            });
        }
        if added == 0 {
            break;
        }
        start = start.saturating_add(n as u32);
    }
    Ok(out)
}

fn ct_dl(agent: &ureq::Agent, cred: &str, e: &Entry) -> Result<DlSpec, String> {
    if ct_web_auth(cred).is_some() {
        return ct_web_dl(agent, cred, e);
    }
    let sess = ct_session(cred);
    if sess.is_empty() {
        return Err("还没有填写城通网盘 session 凭证".into());
    }
    let v = ct_post(
        agent,
        "/v1/public/file/fetch_url",
        json!({ "session": sess, "file_id": ct_plain_id(&e.id) }),
    )?;
    let mut url = val_str(&v, &["download_url", "url"]);
    if url.is_empty() {
        // 部分账号/版本可能只返回 drlink，退回备用字段
        url = val_str(&v, &["drlink"]);
    }
    if url.is_empty() {
        return Err("城通网盘未返回下载地址（普通账号下载速度可能受限）".into());
    }
    if url.starts_with("//") {
        url = format!("https:{}", url);
    }
    Ok(DlSpec {
        url,
        headers: vec![
            ("User-Agent".into(), UA_WIN.into()),
            ("Referer".into(), "https://www.ctfile.com/".into()),
        ],
    })
}

fn ct_mkdir(agent: &ureq::Agent, cred: &str, parent: &str, name: &str) -> Result<(), String> {
    if ct_web_auth(cred).is_some() {
        return ct_web_mkdir(agent, cred, parent, name);
    }
    let sess = ct_session(cred);
    if sess.is_empty() {
        return Err("还没有填写城通网盘 session 凭证".into());
    }
    ct_post(
        agent,
        "/v1/public/folder/create",
        json!({ "session": sess, "name": name, "folder_id": ct_plain_id(parent) }),
    )?;
    Ok(())
}

fn ct_rename(agent: &ureq::Agent, cred: &str, e: &Entry, new_name: &str) -> Result<(), String> {
    if ct_web_auth(cred).is_some() {
        return ct_web_rename(agent, cred, e, new_name);
    }
    let sess = ct_session(cred);
    if sess.is_empty() {
        return Err("还没有填写城通网盘 session 凭证".into());
    }
    let id = ct_plain_id(&e.id);
    if e.is_dir {
        ct_post(
            agent,
            "/v1/public/folder/modify_meta",
            json!({ "session": sess, "folder_id": id, "name": new_name, "is_rename": true }),
        )?;
    } else {
        ct_post(
            agent,
            "/v1/public/file/modify_meta",
            json!({ "session": sess, "file_id": id, "name": new_name }),
        )?;
    }
    Ok(())
}

fn ct_delete(agent: &ureq::Agent, cred: &str, e: &Entry) -> Result<(), String> {
    if ct_web_auth(cred).is_some() {
        return ct_web_delete(agent, cred, e);
    }
    let sess = ct_session(cred);
    if sess.is_empty() {
        return Err("还没有填写城通网盘 session 凭证".into());
    }
    ct_post(
        agent,
        "/v1/public/file/delete",
        json!({ "session": sess, "ids": e.id }),
    )?;
    Ok(())
}

fn ct_move(agent: &ureq::Agent, cred: &str, entries: &[Entry], dest: &str) -> Result<(), String> {
    if ct_web_auth(cred).is_some() {
        return ct_web_move(agent, cred, entries, dest);
    }
    let sess = ct_session(cred);
    if sess.is_empty() {
        return Err("还没有填写城通网盘 session 凭证".into());
    }
    let ids = entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>().join(",");
    ct_post(
        agent,
        "/v1/public/file/move",
        json!({ "session": sess, "ids": ids, "folder_id": ct_plain_id(dest) }),
    )?;
    Ok(())
}

fn ct_account_info(agent: &ureq::Agent, cred: &str) -> AccountInfo {
    if ct_web_auth(cred).is_some() {
        return ct_web_account_info(agent, cred);
    }
    let sess = ct_session(cred);
    if sess.is_empty() {
        return AccountInfo { valid: Some(false), err: "城通网盘凭证为空".into(), ..Default::default() };
    }
    match ct_post(agent, "/v1/user/info/profile", json!({ "session": sess })) {
        Ok(v) => {
            let mut info = AccountInfo { valid: Some(true), ..Default::default() };
            let nick = val_str(&v, &["nick_name", "username"]);
            let uname = val_str(&v, &["username"]);
            let uid = val_str(&v, &["userid"]);
            info.nickname = if nick.is_empty() { "城通网盘用户".into() } else { nick };
            info.account = if uname.is_empty() { uid } else { uname };
            if let Ok(q) = ct_post(agent, "/v1/user/info/quota", json!({ "session": sess })) {
                let total = val_u64(&q, &["max_storage"]) + val_u64(&q, &["max_private_storage"]);
                let used = val_u64(&q, &["space_used"]) + val_u64(&q, &["private_space_used"]);
                if total > 0 {
                    info.total = Some(total);
                    info.used = Some(used);
                }
            }
            info
        }
        Err(e) => AccountInfo { valid: Some(false), err: e, ..Default::default() },
    }
}

// ----------------------------------------------------------------------------
// 光鸭云盘（开放 API：access_token / refresh_token，自动刷新并回写）
// ----------------------------------------------------------------------------
const GY_ACCOUNT_BASE: &str = "https://account.guangyapan.com";
const GY_API_BASE: &str = "https://api.guangyapan.com";
pub(crate) const GY_DEFAULT_CLIENT: &str = "aMe-8VSlkrbQXpUR";

#[derive(Clone)]
struct GyCred {
    access: String,
    refresh: String,
    device: String,
    client: String,
}

fn gy_device_id() -> String {
    let path = crate::util::appdata_dir().join("guangya_device.txt");
    if let Ok(s) = std::fs::read_to_string(&path) {
        let t = s.trim().to_lowercase();
        if t.len() == 32 && t.chars().all(|c| c.is_ascii_hexdigit()) {
            return t;
        }
    }
    let seed = format!("{}-{}-{}", now_secs(), now_ms(), std::process::id());
    let a = md5_hex(&format!("guangya-{}", seed));
    let b = md5_hex(&format!("guangya-b-{}", seed));
    let u = format!("{}{}", &a[..16], &b[..16]);
    let _ = std::fs::write(&path, &u);
    u
}

fn gy_cookie_val(raw: &str, keys: &[&str]) -> String {
    for part in raw.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            if keys.iter().any(|x| x.eq_ignore_ascii_case(k.trim())) {
                let val = v.trim().trim_matches('"').trim_start_matches("Bearer ").trim();
                if !val.is_empty() {
                    return val.to_string();
                }
            }
        }
    }
    String::new()
}

fn gy_parse(raw: &str) -> GyCred {
    let t = raw.trim();
    let mut c = GyCred {
        access: String::new(),
        refresh: String::new(),
        device: String::new(),
        client: String::new(),
    };
    if t.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<Value>(t) {
            c.access = val_str(&v, &["access_token", "accessToken", "token"]);
            c.refresh = val_str(&v, &["refresh_token", "refreshToken"]);
            c.device = val_str(&v, &["device_id", "deviceId", "did"]);
            c.client = val_str(&v, &["client_id", "clientId"]);
        }
    } else if !t.is_empty() && t.contains('=') {
        c.access = gy_cookie_val(t, &["access_token", "accessToken", "token"]);
        c.refresh = gy_cookie_val(t, &["refresh_token", "refreshToken"]);
        c.device = gy_cookie_val(t, &["device_id", "deviceId"]);
        c.client = gy_cookie_val(t, &["client_id", "clientId"]);
    }
    if c.access.is_empty() && c.refresh.is_empty() && !t.is_empty() && !t.starts_with('{') {
        c.access = t.trim_start_matches("Bearer ").trim().to_string();
    }
    c.access = c.access.trim_start_matches("Bearer ").trim().to_string();
    c.device = c.device.trim().to_lowercase();
    if c.device.len() != 32 || !c.device.chars().all(|ch| ch.is_ascii_hexdigit()) {
        c.device = gy_device_id();
    }
    if c.client.trim().is_empty() {
        c.client = GY_DEFAULT_CLIENT.to_string();
    }
    c
}

fn gy_cred_json(c: &GyCred, include_refresh: bool) -> String {
    let mut obj = json!({
        "access_token": c.access,
        "device_id": c.device,
        "client_id": c.client,
    });
    if include_refresh && !c.refresh.is_empty() {
        obj["refresh_token"] = json!(c.refresh);
    }
    obj.to_string()
}

fn gy_account_headers(c: &GyCred, with_auth: bool) -> Vec<(String, String)> {
    let mut h = vec![
        hdr("Accept", "application/json, text/plain, */*"),
        hdr("Content-Type", "application/json"),
        hdr("Origin", "https://www.guangyapan.com"),
        hdr("Referer", "https://www.guangyapan.com/"),
        hdr("User-Agent", UA_WIN),
        hdr("X-Device-Model", "chrome%2F147.0.0.0"),
        hdr("X-Device-Name", "PC-Chrome"),
        hdr("X-Device-Sign", &format!("wdi10.{}xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", c.device)),
        hdr("X-Net-Work-Type", "NONE"),
        hdr("X-OS-Version", "MacIntel"),
        hdr("X-Platform-Version", "1"),
        hdr("X-Protocol-Version", "301"),
        hdr("X-Provider-Name", "NONE"),
        hdr("X-SDK-Version", "9.0.2"),
        hdr("X-Client-Id", &c.client),
        hdr("X-Client-Version", "0.0.1"),
        hdr("X-Device-Id", &c.device),
    ];
    if with_auth {
        h.push(hdr("Authorization", &format!("Bearer {}", c.access)));
    }
    h
}

fn gy_api_headers(c: &GyCred) -> Vec<(String, String)> {
    vec![
        hdr("Accept", "application/json, text/plain, */*"),
        hdr("Content-Type", "application/json"),
        hdr("Origin", "https://www.guangyapan.com"),
        hdr("Referer", "https://www.guangyapan.com/"),
        hdr("User-Agent", UA_WIN),
        hdr("Did", &c.device),
        hdr("Dt", "4"),
        hdr("Authorization", &format!("Bearer {}", c.access)),
    ]
}

fn gy_refresh_cred(agent: &ureq::Agent, c: &GyCred) -> Result<GyCred, String> {
    if c.refresh.trim().is_empty() {
        return Err("光鸭云盘凭证缺少 refresh_token，请重新粘贴账号 JSON（需含 access_token 或 refresh_token）".into());
    }
    let body = json!({
        "client_id": c.client,
        "grant_type": "refresh_token",
        "refresh_token": c.refresh,
    })
    .to_string();
    let (st, txt) = http_raw_any(
        agent,
        "POST",
        &format!("{}/v1/auth/token", GY_ACCOUNT_BASE),
        &gy_account_headers(c, false),
        Some(&body),
    )?;
    let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
    let at = val_str(&v, &["access_token", "accessToken"]);
    if st >= 400 || at.is_empty() {
        let msg = val_str(&v, &["error_description", "error", "msg"]);
        return Err(format!(
            "光鸭云盘刷新令牌失败：{}",
            if msg.is_empty() { txt.chars().take(120).collect::<String>() } else { msg }
        ));
    }
    let mut nc = c.clone();
    nc.access = at;
    let nrt = val_str(&v, &["refresh_token", "refreshToken"]);
    if !nrt.is_empty() {
        nc.refresh = nrt;
    }
    let _ = yunx::update_credential("guangya", &gy_cred_json(&nc, true));
    Ok(nc)
}

fn gy_ensure(agent: &ureq::Agent, raw: &str) -> Result<GyCred, String> {
    let c = gy_parse(raw);
    if c.access.is_empty() {
        if c.refresh.is_empty() {
            return Err("光鸭云盘凭证为空：请粘贴账号 JSON（含 access_token / refresh_token）".into());
        }
        return gy_refresh_cred(agent, &c);
    }
    Ok(c)
}

fn gy_post(agent: &ureq::Agent, raw: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
    let mut c = gy_ensure(agent, raw)?;
    let body_s = body.map(|b| b.to_string());
    let url = format!("{}{}", GY_API_BASE, path);
    let mut st;
    let mut txt;
    {
        let (s, t) = http_raw_any(agent, "POST", &url, &gy_api_headers(&c), body_s.as_deref())?;
        st = s;
        txt = t;
    }
    let mut retried = false;
    loop {
        let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
        let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(0);
        let need_refresh = st == 401 || st == 403 || code == 401;
        if need_refresh && !retried && !c.refresh.is_empty() {
            let nc = gy_refresh_cred(agent, &c)?;
            c = nc;
            retried = true;
            let (s, t) = http_raw_any(agent, "POST", &url, &gy_api_headers(&c), body_s.as_deref())?;
            st = s;
            txt = t;
            continue;
        }
        if st >= 400 || txt.trim().is_empty() {
            let msg = val_str(&v, &["msg", "message", "error_description", "error"]);
            return Err(format!(
                "光鸭云盘接口错误：{}",
                if msg.is_empty() {
                    netdisk_http_error(st, &txt)
                } else {
                    netdisk_error_reason(st, json_error_code(&v), "", &msg, 0)
                }
            ));
        }
        if v.is_null() {
            return Err(format!("光鸭云盘接口返回异常：{}", netdisk_http_error(st, &txt)));
        }
        return Ok(v);
    }
}

fn gy_is_ok(v: &Value) -> bool {
    let msg = val_str(v, &["msg"]);
    let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(0);
    code == 0 || msg.eq_ignore_ascii_case("success")
}

fn gy_err_msg(v: &Value, what: &str) -> String {
    let msg = val_str(v, &["msg", "message"]);
    let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(0);
    if !msg.is_empty() {
        format!("光鸭云盘{}失败：{}（code={}）", what, msg, code)
    } else {
        format!("光鸭云盘{}失败（code={}）", what, code)
    }
}

fn gy_wait_task(agent: &ureq::Agent, raw: &str, task_id: &str) -> Result<(), String> {
    let task_id = task_id.trim();
    if task_id.is_empty() {
        return Ok(());
    }
    for i in 0..40 {
        let v = gy_post(agent, raw, "/nd.bizuserres.s/v1/get_task_status", Some(&json!({ "taskId": task_id })))?;
        if !gy_is_ok(&v) && val_str(&v, &["msg"]) != "" {
            let st = v.get("data").and_then(|d| d.get("status")).and_then(|x| x.as_i64()).unwrap_or(0);
            if st == 0 && v.get("code").and_then(|x| x.as_i64()).unwrap_or(0) != 0 {
                return Err(gy_err_msg(&v, "查询任务状态"));
            }
        }
        let status = v.get("data").and_then(|d| d.get("status")).and_then(|x| x.as_i64()).unwrap_or(0);
        match status {
            2 => return Ok(()),
            -1 | 3 => return Err(format!("光鸭云盘任务处理失败（status={}）", status)),
            _ => {}
        }
        if i < 39 {
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    Err("光鸭云盘任务处理超时，请稍后刷新目录".into())
}

fn gy_list(agent: &ureq::Agent, raw: &str, dir: &str) -> Result<Vec<Entry>, String> {
    let parent = if dir.is_empty() { "" } else { dir };
    let mut out: Vec<Entry> = Vec::new();
    for page in 0..100u64 {
        let body = json!({
            "parentId": parent,
            "page": page,
            "pageSize": 100,
            "orderBy": 3,
            "sortType": 1,
            "fileTypes": [],
        });
        let v = match gy_post(agent, raw, "/userres/v1/file/get_file_list", Some(&body)) {
            Ok(v) if gy_is_ok(&v) || v.get("data").and_then(|d| d.get("list")).is_some() => v,
            first => {
                // 兼容旧版接口路径
                match gy_post(agent, raw, "/nd.bizuserres.s/v1/file/get_file_list", Some(&body)) {
                    Ok(v2) if gy_is_ok(&v2) || v2.get("data").and_then(|d| d.get("list")).is_some() => v2,
                    Ok(v2) => return Err(gy_err_msg(&v2, "读取目录")),
                    Err(e2) => return Err(match first {
                        Ok(v1) => gy_err_msg(&v1, "读取目录"),
                        Err(_) => e2,
                    }),
                }
            }
        };
        let data = v.get("data").cloned().unwrap_or(Value::Null);
        let list = data.get("list").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        let total = val_u64(&data, &["total"]);
        for it in &list {
            let id = val_str(it, &["fileId", "fileID", "id"]);
            if id.is_empty() {
                continue;
            }
            let res_type = it
                .get("resType")
                .map(|x| x.as_i64().unwrap_or_else(|| x.as_str().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0)))
                .unwrap_or(0);
            let is_dir = res_type == 2
                || it.get("isDir").and_then(|x| x.as_bool()).unwrap_or(false)
                || val_str(it, &["type"]).eq_ignore_ascii_case("folder");
            let name = val_str(it, &["fileName", "name"]);
            if name.is_empty() {
                continue;
            }
            out.push(Entry {
                id: id.clone(),
                parent: parent.to_string(),
                name,
                size: if is_dir { 0 } else { val_u64(it, &["fileSize", "size"]) },
                is_dir,
                token: String::new(),
                mtime: entry_mtime(it, &["utime", "uTime", "updateTime", "mtime", "ctime", "cTime"]),
            });
        }
        if list.len() < 100 || (total > 0 && out.len() as u64 >= total) {
            break;
        }
    }
    Ok(out)
}

fn gy_dl(agent: &ureq::Agent, raw: &str, e: &Entry) -> Result<DlSpec, String> {
    let mut last_err = String::new();
    for path in ["/userres/v1/get_res_download_url", "/nd.bizuserres.s/v1/get_res_download_url"] {
        match gy_post(agent, raw, path, Some(&json!({ "fileId": e.id }))) {
            Ok(v) => {
                let d = v.get("data").cloned().unwrap_or(Value::Null);
                let mut url = val_str(&d, &["signedURL", "signedUrl", "downloadUrl", "downloadURL", "url"]);
                if url.is_empty() {
                    let msg = val_str(&v, &["msg"]);
                    last_err = if msg.is_empty() { "光鸭云盘未返回下载直链".to_string() } else { format!("光鸭云盘获取下载直链失败：{}", msg) };
                    continue;
                }
                if url.starts_with("//") {
                    url = format!("https:{}", url);
                }
                return Ok(DlSpec {
                    url,
                    headers: vec![
                        hdr("User-Agent", UA_WIN),
                        hdr("Referer", "https://www.guangyapan.com/"),
                    ],
                });
            }
            Err(e) => last_err = e,
        }
    }
    Err(if last_err.is_empty() { "光鸭云盘获取下载直链失败".into() } else { last_err })
}

fn gy_mutation(agent: &ureq::Agent, raw: &str, path: &str, body: Value, what: &str) -> Result<Value, String> {
    let v = gy_post(agent, raw, path, Some(&body))?;
    if !gy_is_ok(&v) {
        return Err(gy_err_msg(&v, what));
    }
    Ok(v)
}

fn gy_task_of(v: &Value) -> String {
    val_str(v.get("data").unwrap_or(&Value::Null), &["taskId", "taskID"])
}

fn gy_mkdir(agent: &ureq::Agent, raw: &str, parent: &str, name: &str) -> Result<(), String> {
    gy_mutation(
        agent,
        raw,
        "/nd.bizuserres.s/v1/file/create_dir",
        json!({ "parentId": parent, "dirName": name }),
        "新建文件夹",
    )?;
    Ok(())
}

fn gy_rename(agent: &ureq::Agent, raw: &str, e: &Entry, new_name: &str) -> Result<(), String> {
    gy_mutation(
        agent,
        raw,
        "/nd.bizuserres.s/v1/file/rename",
        json!({ "fileId": e.id, "newName": new_name }),
        "重命名",
    )?;
    Ok(())
}

fn gy_delete(agent: &ureq::Agent, raw: &str, e: &Entry) -> Result<(), String> {
    let v = gy_mutation(
        agent,
        raw,
        "/nd.bizuserres.s/v1/file/delete_file",
        json!({ "fileIds": [e.id] }),
        "删除",
    )?;
    gy_wait_task(agent, raw, &gy_task_of(&v))
}

fn gy_move(agent: &ureq::Agent, raw: &str, entries: &[Entry], dest: &str) -> Result<(), String> {
    let ids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
    let v = gy_mutation(
        agent,
        raw,
        "/nd.bizuserres.s/v1/file/move_file",
        json!({ "fileIds": ids, "parentId": dest }),
        "移动",
    )?;
    gy_wait_task(agent, raw, &gy_task_of(&v))
}

fn gy_account_info(agent: &ureq::Agent, raw: &str) -> AccountInfo {
    let mut info = AccountInfo::default();
    let mut c = match gy_ensure(agent, raw) {
        Ok(c) => c,
        Err(e) => return AccountInfo { valid: Some(false), err: e, ..Default::default() },
    };
    let me_url = format!("{}/v1/user/me", GY_ACCOUNT_BASE);
    let mut st;
    let mut txt;
    {
        let (s, t) = match http_raw_any(agent, "GET", &me_url, &gy_account_headers(&c, true), None) {
            Ok(x) => x,
            Err(e) => return AccountInfo { valid: None, err: e, ..Default::default() },
        };
        st = s;
        txt = t;
    }
    if (st == 401 || st == 403) && !c.refresh.is_empty() {
        match gy_refresh_cred(agent, &c) {
            Ok(nc) => {
                c = nc;
                match http_raw_any(agent, "GET", &me_url, &gy_account_headers(&c, true), None) {
                    Ok((s, t)) => {
                        st = s;
                        txt = t;
                    }
                    Err(e) => return AccountInfo { valid: None, err: e, ..Default::default() },
                }
            }
            Err(e) => return AccountInfo { valid: Some(false), err: e, ..Default::default() },
        }
    }
    let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
    let m = match v.get("data") {
        Some(d) if d.is_object() && !val_str(d, &["sub"]).is_empty() => d,
        _ => &v,
    };
    let sub = val_str(m, &["sub", "user_id", "userId", "uid"]);
    if st >= 400 || sub.is_empty() {
        let msg = val_str(&v, &["error_description", "error", "msg", "message"]);
        info.valid = Some(false);
        info.err = if msg.is_empty() {
            format!("光鸭云盘登录态已失效（HTTP {}）", st)
        } else {
            msg
        };
        return info;
    }
    info.valid = Some(true);
    let nick = val_str(m, &["nickname", "nick_name", "nickName", "name", "userName"]);
    let acct = val_str(m, &["phone", "phone_number", "phoneNumber", "mobile", "email"]);
    info.nickname = if nick.is_empty() { "光鸭云盘用户".into() } else { nick };
    info.account = if acct.is_empty() { sub } else { acct };
    if let Ok(q) = gy_post(agent, raw, "/nd.bizassets.s/v1/get_assets", None) {
        let d = q.get("data").cloned().unwrap_or(Value::Null);
        let total = val_u64(&d, &["totalSpaceSize", "totalSpace", "total"]);
        let used = val_u64(&d, &["usedSpaceSize", "usedSpace", "used"]);
        if total > 0 {
            info.total = Some(total);
            info.used = Some(used);
        }
    }
    info
}

// ----------------------------------------------------------------------------
// WebDAV（坚果云 / Nextcloud / Alist / 群晖等通用协议）
// ----------------------------------------------------------------------------
#[derive(Clone)]
struct DavCred {
    base: String,
    user: String,
    pass: String,
    /// 用户为该连接起的名称（空 = 按服务器地址自动识别）
    name: String,
}

fn dav_parse(raw: &str) -> Result<DavCred, String> {
    let t = raw.trim();
    let v: Value = serde_json::from_str(t).map_err(|_| {
        "WebDAV 凭证需为 JSON 格式：{\"url\":\"https://dav.jianguoyun.com/dav/\",\"username\":\"邮箱\",\"password\":\"应用密码\"}".to_string()
    })?;
    let mut url = val_str(&v, &["url", "server", "base_url", "baseUrl", "endpoint", "address", "host"]);
    url = url.trim().to_string();
    if url.is_empty() || (!url.starts_with("http://") && !url.starts_with("https://")) {
        return Err("WebDAV 地址需以 http:// 或 https:// 开头，例如 https://dav.jianguoyun.com/dav/".into());
    }
    if !url.ends_with('/') {
        url.push('/');
    }
    let user = val_str(&v, &["username", "user", "account", "name", "email"]);
    let pass = val_str(&v, &["password", "pass", "pwd", "token"]);
    // 连接名称单独存在 title / label / remark / display_name 字段，避免与用户名字段混淆
    let name = val_str(&v, &["title", "label", "remark", "display_name"]);
    Ok(DavCred { base: url, user, pass, name })
}

/// 根据 WebDAV 地址自动识别服务器名称：常见服务用品牌名，其余用「主机[:端口]/路径」区分。
pub fn webdav_server_label(url: &str) -> String {
    let t = url.trim();
    let rest = t.split_once("://").map(|(_, r)| r).unwrap_or(t);
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let host = authority.rsplit('@').next().unwrap_or(authority).trim();
    if host.is_empty() {
        return "WebDAV".to_string();
    }
    let lower = host.to_ascii_lowercase();
    if lower == "dav.jianguoyun.com" || lower.ends_with(".jianguoyun.com") {
        return "坚果云".to_string();
    }
    if lower.contains("nextcloud") {
        return format!("Nextcloud · {}", host);
    }
    if lower.contains("owncloud") {
        return format!("ownCloud · {}", host);
    }
    if lower.contains("alist") {
        return format!("Alist · {}", host);
    }
    let path = path.trim_matches('/');
    if path.is_empty() {
        host.to_string()
    } else {
        // 路径超过一段时只保留前两段，避免名称过长
        let short: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).take(2).collect();
        format!("{}/{}", host, short.join("/"))
    }
}

/// 根据 WebDAV 配置表单生成可保存的 JSON 凭证（可附带连接名称）
pub fn webdav_config_named(url: &str, user: &str, pass: &str, name: &str) -> Result<String, String> {
    let url = url.trim();
    let user = user.trim();
    let name = name.trim();
    if url.is_empty() || (!url.starts_with("http://") && !url.starts_with("https://")) {
        return Err("WebDAV 地址需以 http:// 或 https:// 开头，例如 https://dav.jianguoyun.com/dav/".into());
    }
    if user.is_empty() || pass.is_empty() {
        return Err("请填写 WebDAV 用户名和密码（或应用密码）".into());
    }
    let mut base = url.to_string();
    if !base.ends_with('/') {
        base.push('/');
    }
    let mut v = json!({ "url": base, "username": user, "password": pass });
    if !name.is_empty() {
        v["title"] = json!(name);
    }
    Ok(v.to_string())
}

/// 根据 WebDAV 配置表单生成可保存的 JSON 凭证
pub fn webdav_config(url: &str, user: &str, pass: &str) -> Result<String, String> {
    webdav_config_named(url, user, pass, "")
}

/// 从已保存的 WebDAV 配置中取出 (url, username, password, name)，用于编辑时回填
pub fn webdav_prefill(raw: &str) -> (String, String, String, String) {
    match dav_parse(raw) {
        Ok(c) => (c.base, c.user, c.pass, c.name),
        Err(_) => (String::new(), String::new(), String::new(), String::new()),
    }
}

/// 从 WebDAV 凭证中提取规范化后的服务器地址（用于区分不同服务器的账号身份）
pub fn webdav_identity(raw: &str) -> String {
    match dav_parse(raw) {
        Ok(c) => c.base.trim_end_matches('/').to_ascii_lowercase(),
        Err(_) => String::new(),
    }
}

fn dav_origin(base: &str) -> String {
    if let Some(pos) = base.find("://") {
        let rest = &base[pos + 3..];
        let host = rest.split('/').next().unwrap_or("");
        return format!("{}{}", &base[..pos + 3], host);
    }
    String::new()
}

fn dav_url(c: &DavCred, href: &str) -> String {
    let h = href.trim();
    if h.starts_with("http://") || h.starts_with("https://") {
        h.to_string()
    } else if h.starts_with('/') {
        format!("{}{}", dav_origin(&c.base), h)
    } else {
        format!("{}{}", c.base, h.trim_start_matches('/'))
    }
}

fn dav_auth_header(c: &DavCred) -> Option<String> {
    if c.user.is_empty() && c.pass.is_empty() {
        return None;
    }
    Some(format!("Basic {}", b64_encode(format!("{}:{}", c.user, c.pass).as_bytes())))
}

fn dav_request(
    agent: &ureq::Agent,
    c: &DavCred,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> Result<(u16, String), String> {
    let mut req = agent.request(method, url).set("User-Agent", UA_WIN);
    if let Some(auth) = dav_auth_header(c) {
        req = req.set("Authorization", &auth);
    }
    for (k, v) in headers {
        if !k.is_empty() && !v.is_empty() {
            req = req.set(k, v);
        }
    }
    let resp = match body {
        Some(b) => req.send_string(b),
        None => req.call(),
    };
    match resp {
        Ok(r) => Ok((r.status(), r.into_string().unwrap_or_default())),
        Err(ureq::Error::Status(code, r)) => Ok((code, r.into_string().unwrap_or_default())),
        Err(e) => Err(friendly_transport_error(&e.to_string())),
    }
}

fn dav_err(st: u16, txt: &str) -> String {
    match st {
        401 | 403 => "WebDAV 认证失败：请检查用户名和密码（坚果云需在安全设置中生成「应用密码」）".into(),
        404 => "WebDAV 路径不存在：请检查服务器地址是否填写到具体目录（如 https://dav.jianguoyun.com/dav/）".into(),
        405 => "WebDAV 服务器不支持该操作（目录已存在或无权限）".into(),
        409 => "WebDAV 目标父目录不存在".into(),
        412 => "WebDAV 目标位置已存在同名文件或文件夹".into(),
        507 => "WebDAV 服务器空间不足".into(),
        _ => format!("WebDAV 请求失败（HTTP {}）：{}", st, txt.chars().take(140).collect::<String>()),
    }
}

fn dav_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn dav_unquote(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = ((b[i + 1] as char).to_digit(16), (b[i + 2] as char).to_digit(16)) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn dav_quote_seg(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        let ch = *b as char;
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '.' | '_' | '~') {
            out.push(ch);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn dav_tag(block: &str, name: &str) -> String {
    let pat = format!(r"(?is)<(?:[A-Za-z0-9_-]+:)?{}[^>]*>(.*?)</(?:[A-Za-z0-9_-]+:)?{}>", name, name);
    regex::Regex::new(&pat)
        .ok()
        .and_then(|re| re.captures(block).map(|c| c[1].to_string()))
        .unwrap_or_default()
}

fn dav_blocks(xml: &str) -> Vec<String> {
    let re = regex::Regex::new(r"(?is)<(?:[A-Za-z0-9_-]+:)?response\b[^>]*>.*?</(?:[A-Za-z0-9_-]+:)?response>").ok();
    match re {
        Some(re) => re.find_iter(xml).map(|m| m.as_str().to_string()).collect(),
        None => Vec::new(),
    }
}

fn dav_is_collection(block: &str) -> bool {
    let pat = r"(?is)<(?:[A-Za-z0-9_-]+:)?resourcetype\b[^>]*>(.*?)</(?:[A-Za-z0-9_-]+:)?resourcetype>";
    regex::Regex::new(pat)
        .ok()
        .and_then(|re| re.captures(block).map(|c| c[1].to_ascii_lowercase().contains("collection")))
        .unwrap_or(false)
}

fn dav_path_of(href: &str) -> String {
    let h = href.trim();
    let mut p = if let Some(pos) = h.find("://") {
        let rest = &h[pos + 3..];
        match rest.find('/') {
            Some(i) => rest[i..].to_string(),
            None => "/".to_string(),
        }
    } else {
        h.to_string()
    };
    if let Some(i) = p.find(['?', '#']) {
        p.truncate(i);
    }
    let p = dav_unquote(&p);
    let trimmed = p.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

fn dav_parse_time(s: &str) -> i64 {
    let t = parse_time_str(s);
    if t > 0 {
        return t;
    }
    // RFC 1123：Mon, 28 Dec 2026 13:00:00 GMT
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() < 5 {
        return 0;
    }
    let off = if parts[0].ends_with(',') { 1 } else { 0 };
    if parts.len() < off + 5 {
        return 0;
    }
    let day: i64 = parts[off].parse().unwrap_or(0);
    let mon = match parts[off + 1].to_ascii_lowercase().as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => 0,
    };
    let year: i64 = parts[off + 2].parse().unwrap_or(0);
    let time_parts: Vec<&str> = parts[off + 3].split(':').collect();
    if day == 0 || mon == 0 || year < 1970 || time_parts.len() < 3 {
        return 0;
    }
    let h: i64 = time_parts[0].parse().unwrap_or(0);
    let mi: i64 = time_parts[1].parse().unwrap_or(0);
    let se: i64 = time_parts[2].parse().unwrap_or(0);
    let tz = parts.get(off + 4).copied().unwrap_or("GMT");
    let offset_min = if tz.eq_ignore_ascii_case("GMT") || tz.eq_ignore_ascii_case("UTC") || tz.eq_ignore_ascii_case("Z") {
        0
    } else if tz.len() == 5 && (tz.starts_with('+') || tz.starts_with('-')) {
        let sign = if tz.starts_with('-') { -1 } else { 1 };
        let hh: i64 = tz[1..3].parse().unwrap_or(0);
        let mm: i64 = tz[3..5].parse().unwrap_or(0);
        sign * (hh * 60 + mm)
    } else {
        0
    };
    days_from_civil(year, mon, day) * 86400 + h * 3600 + mi * 60 + se - offset_min * 60
}

fn dav_propfind(agent: &ureq::Agent, c: &DavCred, url: &str, depth: &str) -> Result<(u16, String), String> {
    let body = r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:displayname/><d:resourcetype/><d:getcontentlength/><d:getlastmodified/><d:quota-used-bytes/><d:quota-available-bytes/></d:prop></d:propfind>"#;
    let h = vec![hdr("Depth", depth), hdr("Content-Type", "application/xml; charset=utf-8")];
    dav_request(agent, c, "PROPFIND", url, &h, Some(body))
}

fn dav_child_url(c: &DavCred, parent: &str, name: &str) -> String {
    let mut base = if parent.trim().is_empty() { c.base.clone() } else { dav_url(c, parent) };
    if !base.ends_with('/') {
        base.push('/');
    }
    format!("{}{}", base, dav_quote_seg(name))
}

fn dav_list(agent: &ureq::Agent, raw: &str, dir: &str) -> Result<Vec<Entry>, String> {
    let c = dav_parse(raw)?;
    let url = if dir.trim().is_empty() { c.base.clone() } else { dav_url(&c, dir) };
    let (st, xml) = dav_propfind(agent, &c, &url, "1")?;
    if !(200..300).contains(&st) {
        return Err(dav_err(st, &xml));
    }
    let self_path = dav_path_of(&url);
    let mut out = Vec::new();
    for block in dav_blocks(&xml) {
        let href = dav_unescape(&dav_tag(&block, "href"));
        let href = href.trim();
        if href.is_empty() {
            continue;
        }
        if dav_path_of(href) == self_path {
            continue;
        }
        let is_dir = dav_is_collection(&block);
        let disp = dav_unescape(&dav_tag(&block, "displayname"));
        let mut name = disp.trim().to_string();
        if name.is_empty() {
            let p = dav_unquote(href.trim_end_matches('/'));
            name = p.rsplit('/').next().unwrap_or("").to_string();
        }
        if name.is_empty() {
            continue;
        }
        let size = dav_tag(&block, "getcontentlength").trim().parse::<u64>().unwrap_or(0);
        let mtime = dav_parse_time(dav_tag(&block, "getlastmodified").trim());
        out.push(Entry {
            id: href.to_string(),
            parent: dir.to_string(),
            name,
            size: if is_dir { 0 } else { size },
            is_dir,
            token: String::new(),
            mtime,
        });
    }
    Ok(out)
}

fn dav_dl(raw: &str, e: &Entry) -> Result<DlSpec, String> {
    let c = dav_parse(raw)?;
    let url = dav_url(&c, &e.id);
    let mut headers = vec![hdr("User-Agent", UA_WIN)];
    if let Some(auth) = dav_auth_header(&c) {
        headers.push(hdr("Authorization", &auth));
    }
    Ok(DlSpec { url, headers })
}

fn dav_mkdir(agent: &ureq::Agent, raw: &str, parent: &str, name: &str) -> Result<(), String> {
    let c = dav_parse(raw)?;
    let url = dav_child_url(&c, parent, name);
    let (st, txt) = dav_request(agent, &c, "MKCOL", &url, &[], None)?;
    if !(200..300).contains(&st) {
        return Err(dav_err(st, &txt));
    }
    Ok(())
}

fn dav_move_to(agent: &ureq::Agent, c: &DavCred, src_url: &str, dest_url: &str) -> Result<(), String> {
    let h = vec![hdr("Destination", dest_url), hdr("Overwrite", "F")];
    let (st, txt) = dav_request(agent, c, "MOVE", src_url, &h, None)?;
    if !(200..300).contains(&st) {
        return Err(dav_err(st, &txt));
    }
    Ok(())
}

fn dav_rename(agent: &ureq::Agent, raw: &str, e: &Entry, new_name: &str) -> Result<(), String> {
    let c = dav_parse(raw)?;
    let src = dav_url(&c, &e.id);
    // 以条目 href 的父路径作为目标目录（同时兼容目录 href 末尾带 /）
    let href_no_slash = e.id.trim_end_matches('/');
    let parent = match href_no_slash.rfind('/') {
        Some(i) => format!("{}/", &href_no_slash[..i + 1]),
        None => String::new(),
    };
    let dest = dav_child_url(&c, &parent, new_name);
    dav_move_to(agent, &c, &src, &dest)
}

fn dav_delete(agent: &ureq::Agent, raw: &str, e: &Entry) -> Result<(), String> {
    let c = dav_parse(raw)?;
    let url = dav_url(&c, &e.id);
    let (st, txt) = dav_request(agent, &c, "DELETE", &url, &[], None)?;
    if !(200..300).contains(&st) {
        return Err(dav_err(st, &txt));
    }
    Ok(())
}

fn dav_move(agent: &ureq::Agent, raw: &str, entries: &[Entry], dest: &str) -> Result<(), String> {
    let c = dav_parse(raw)?;
    for e in entries {
        let src = dav_url(&c, &e.id);
        let to = dav_child_url(&c, dest, &e.name);
        dav_move_to(agent, &c, &src, &to)?;
    }
    Ok(())
}

fn dav_account_info(agent: &ureq::Agent, raw: &str) -> AccountInfo {
    let c = match dav_parse(raw) {
        Ok(c) => c,
        Err(e) => return AccountInfo { valid: Some(false), err: e, ..Default::default() },
    };
    let mut info = AccountInfo::default();
    match dav_propfind(agent, &c, &c.base, "0") {
        Ok((st, xml)) => {
            if (200..300).contains(&st) {
                info.valid = Some(true);
                // 昵称用自定义名称 / 自动识别的服务器名称；登录账号保留用户名（界面脱敏展示）
                info.nickname = if !c.name.trim().is_empty() {
                    c.name.trim().to_string()
                } else {
                    webdav_server_label(&c.base)
                };
                info.account = c.user.clone();
                if let Some(block) = dav_blocks(&xml).into_iter().next() {
                    let used = dav_tag(&block, "quota-used-bytes").trim().parse::<u64>().unwrap_or(0);
                    let avail = dav_tag(&block, "quota-available-bytes").trim().parse::<u64>().unwrap_or(0);
                    if avail > 0 {
                        info.used = Some(used);
                        info.total = Some(used + avail);
                    }
                }
            } else {
                info.valid = Some(false);
                info.err = dav_err(st, &xml);
            }
        }
        Err(e) => info.err = e,
    }
    info
}

// ----------------------------------------------------------------------------
// 文件上传（夸克 / UC / 百度）
// ----------------------------------------------------------------------------
/// 该平台是否已接入上传（目前支持夸克、UC、百度网盘；其余平台可正常浏览、下载与管理）
// ----------------------------------------------------------------------------
// 通用上传辅助：HMAC / SHA256 / multipart / S3 SigV4 / OSS V1
// ----------------------------------------------------------------------------
fn hmac_sha256_bytes(key: &[u8], data: &[u8]) -> Vec<u8> {
    let k = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key);
    ring::hmac::sign(&k, data).as_ref().to_vec()
}

fn hmac_sha1_bytes(key: &[u8], data: &[u8]) -> Vec<u8> {
    let k = ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, key);
    ring::hmac::sign(&k, data).as_ref().to_vec()
}

fn sha256_hex_bytes(data: &[u8]) -> String {
    hex_of(ring::digest::digest(&ring::digest::SHA256, data).as_ref())
}

fn file_sha256(path: &std::path::Path, canceled: &dyn Fn() -> bool) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("打开本地文件失败：{}", e))?;
    let mut c = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        if canceled() {
            return Err(UPLOAD_CANCELED.into());
        }
        let n = f.read(&mut buf).map_err(|e| format!("读取本地文件失败：{}", e))?;
        if n == 0 {
            break;
        }
        c.update(&buf[..n]);
    }
    Ok(hex_of(c.finish().as_ref()))
}

fn read_file_progress(
    path: &std::path::Path,
    progress: &mut dyn FnMut(u64),
    canceled: &dyn Fn() -> bool,
) -> Result<Vec<u8>, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("打开本地文件失败：{}", e))?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut data = Vec::with_capacity(len as usize);
    let mut buf = [0u8; 64 * 1024];
    let mut sent = 0u64;
    loop {
        if canceled() {
            return Err(UPLOAD_CANCELED.into());
        }
        let n = f.read(&mut buf).map_err(|e| format!("读取本地文件失败：{}", e))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        sent += n as u64;
        progress(sent);
    }
    Ok(data)
}

fn multipart_build(
    boundary: &str,
    fields: &[(&str, &str)],
    file_field: &str,
    filename: &str,
    mime: &str,
    data: &[u8],
) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(data.len() + 1024);
    for (k, v) in fields {
        out.extend_from_slice(format!("--{}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{}\r\n", boundary, k, v).as_bytes());
    }
    let safe_name = filename.replace('"', "'").replace(['\r', '\n'], " ");
    out.extend_from_slice(
        format!(
            "--{}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
            boundary, file_field, safe_name, mime
        )
        .as_bytes(),
    );
    out.extend_from_slice(data);
    out.extend_from_slice(format!("\r\n--{}--\r\n", boundary).as_bytes());
    out
}

fn upload_send_bytes(
    req: ureq::Request,
    data: &[u8],
    p: Platform,
    what: &str,
) -> Result<ureq::Response, String> {
    match req.send_bytes(data) {
        Ok(r) => Ok(r),
        Err(e) => Err(upload_err_text(p, what, e)),
    }
}

/// 阿里云盘（网页 token）：createWithFolders + 分片 PUT + complete
fn ali_upload(
    agent: &ureq::Agent,
    raw: &str,
    dir: &str,
    path: &std::path::Path,
    name: &str,
    progress: &mut dyn FnMut(u64),
    canceled: &dyn Fn() -> bool,
) -> Result<(), String> {
    let c = ali_refresh(agent, raw)?;
    let size = std::fs::metadata(path).map_err(|e| format!("读取本地文件信息失败：{}", e))?.len();
    progress(0);
    const PART: u64 = 20 * 1024 * 1024;
    let count = if size == 0 { 1 } else { ((size + PART - 1) / PART) as usize };
    let parts: Vec<Value> = (1..=count).map(|i| json!({ "part_number": i })).collect();
    let body = json!({
        "drive_id": c.drive_id,
        "parent_file_id": if dir.is_empty() { "root" } else { dir },
        "name": name,
        "type": "file",
        "check_name_mode": "overwrite",
        "size": size,
        "part_info_list": parts,
    });
    let v = ali_api(agent, &c, "POST", "https://api.alipan.com/adrive/v2/file/createWithFolders", &body)?;
    if v.get("rapid_upload").and_then(|x| x.as_bool()).unwrap_or(false) {
        progress(size);
        return Ok(());
    }
    let file_id = val_str(&v, &["file_id", "fileId"]);
    let upload_id = val_str(&v, &["upload_id", "uploadId"]);
    if file_id.is_empty() || upload_id.is_empty() {
        if v.get("exist").and_then(|x| x.as_bool()).unwrap_or(false) {
            progress(size);
            return Ok(());
        }
        return Err("阿里云盘上传初始化未返回 file_id / upload_id".into());
    }
    let pinfo = v.get("part_info_list").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    if pinfo.len() < count {
        return Err("阿里云盘上传初始化未返回全部分片地址".into());
    }
    let mut f = std::fs::File::open(path).map_err(|e| format!("打开本地文件失败：{}", e))?;
    let mut done = 0u64;
    for i in 0..count {
        if canceled() {
            return Err(UPLOAD_CANCELED.into());
        }
        let this_len = if size == 0 { 0 } else { PART.min(size - (i as u64) * PART) as usize };
        let mut buf = vec![0u8; this_len];
        if this_len > 0 {
            f.read_exact(&mut buf).map_err(|e| format!("读取本地文件失败：{}", e))?;
        }
        let url = pinfo
            .get(i)
            .and_then(|p| p.get("upload_url").or_else(|| p.get("uploadUrl")))
            .and_then(|x| x.as_str())
            .unwrap_or("");
        if url.is_empty() {
            return Err(format!("阿里云盘第 {} 个分片地址为空", i + 1));
        }
        let req = agent.put(url).set("User-Agent", UA_WIN).set("Content-Type", "application/octet-stream");
        match req.send_bytes(&buf) {
            Ok(r) => {
                let _ = r.into_string();
            }
            // 分片已存在时 OSS 会返回 409，视为成功
            Err(ureq::Error::Status(409, _)) => {}
            Err(e) => return Err(upload_err_text(Platform::Aliyun, "分片上传", e)),
        }
        done += this_len as u64;
        progress(done);
    }
    if canceled() {
        return Err(UPLOAD_CANCELED.into());
    }
    let _ = ali_api(
        agent,
        &c,
        "POST",
        "https://api.alipan.com/adrive/v2/file/complete",
        &json!({ "drive_id": c.drive_id, "file_id": file_id, "upload_id": upload_id }),
    )?;
    progress(size);
    Ok(())
}

/// 123 云盘：upload_request + S3 预签名分片 PUT + upload_complete/v2
fn p123_upload(
    agent: &ureq::Agent,
    token: &str,
    dir: &str,
    path: &std::path::Path,
    name: &str,
    progress: &mut dyn FnMut(u64),
    canceled: &dyn Fn() -> bool,
) -> Result<(), String> {
    let size = std::fs::metadata(path).map_err(|e| format!("读取本地文件信息失败：{}", e))?.len();
    progress(0);
    let (md5hex, _) = file_md5_sha1(path, canceled)?;
    let parent = if dir.is_empty() { "0" } else { dir };
    let body = json!({
        "driveId": 0,
        "duplicate": 2,
        "etag": md5hex,
        "fileName": name,
        "parentFileId": parent,
        "size": size,
        "type": 0,
    });
    let v = p123_req(agent, "POST", &format!("{}/b/api/file/upload_request", P123_API), "/b/api/file/upload_request", token, "web", "3", Some(body))?;
    p123_check(&v, "123 云盘上传初始化失败")?;
    let d = v.get("data").cloned().unwrap_or(Value::Null);
    let reuse = d.get("Reuse").or_else(|| d.get("reuse")).and_then(|x| x.as_bool()).unwrap_or(false);
    let key = val_str(&d, &["Key", "key"]);
    if reuse || key.is_empty() {
        progress(size);
        return Ok(());
    }
    let bucket = val_str(&d, &["Bucket", "bucket"]);
    let storage = val_str(&d, &["StorageNode", "storageNode"]);
    let upload_id = val_str(&d, &["UploadId", "uploadId"]);
    let file_id = d.get("FileId").or_else(|| d.get("fileId")).cloned().unwrap_or(Value::Null);
    const CHUNK: u64 = 16 * 1024 * 1024;
    let chunk_count = if size == 0 { 1 } else { ((size + CHUNK - 1) / CHUNK) as usize };
    let fetch_urls = |start: usize, end: usize| -> Result<std::collections::HashMap<String, String>, String> {
        let (api_path, endpoint) = if chunk_count == 1 {
            ("/b/api/file/s3_upload_object/auth", "S3Auth")
        } else {
            ("/b/api/file/s3_repare_upload_parts_batch", "S3PreSignedUrls")
        };
        let b = json!({
            "StorageNode": storage,
            "bucket": bucket,
            "key": key,
            "partNumberStart": start,
            "partNumberEnd": end,
            "uploadId": upload_id,
        });
        let r = p123_req(agent, "POST", &format!("{}{}", P123_API, api_path), api_path, token, "web", "3", Some(b))?;
        p123_check(&r, &format!("123 云盘获取上传地址（{}）失败", endpoint))?;
        let map = r.pointer("/data/presignedUrls").or_else(|| r.pointer("/data/PreSignedUrls")).cloned().unwrap_or(Value::Null);
        let mut out = std::collections::HashMap::new();
        if let Some(obj) = map.as_object() {
            for (k, val) in obj {
                if let Some(u) = val.as_str() {
                    out.insert(k.clone(), u.to_string());
                }
            }
        }
        Ok(out)
    };
    let mut f = std::fs::File::open(path).map_err(|e| format!("打开本地文件失败：{}", e))?;
    let mut done = 0u64;
    let mut i = 1usize;
    while i <= chunk_count {
        if canceled() {
            return Err(UPLOAD_CANCELED.into());
        }
        let batch = if chunk_count == 1 { 1 } else { 10 };
        let end = (i + batch).min(chunk_count + 1);
        let mut urls = fetch_urls(i, end)?;
        for j in i..end {
            if canceled() {
                return Err(UPLOAD_CANCELED.into());
            }
            let this_len = if size == 0 {
                0
            } else {
                CHUNK.min(size - ((j - 1) as u64) * CHUNK) as usize
            };
            let mut buf = vec![0u8; this_len];
            if this_len > 0 {
                f.read_exact(&mut buf).map_err(|e| format!("读取本地文件失败：{}", e))?;
            }
            let mut attempt = 0;
            loop {
                let url = urls.get(&j.to_string()).cloned().unwrap_or_default();
                if url.is_empty() {
                    return Err(format!("123 云盘第 {} 个分片上传地址为空", j));
                }
                let req = agent.put(&url).set("User-Agent", UA_WIN).set("Content-Type", "application/octet-stream");
                match req.send_bytes(&buf) {
                    Ok(r) => {
                        let st = r.status();
                        let txt = r.into_string().unwrap_or_default();
                        if st == 200 || st == 201 || st == 204 {
                            break;
                        }
                        if attempt == 0 && st == 403 {
                            attempt += 1;
                            urls = fetch_urls(j, end)?;
                            continue;
                        }
                        return Err(format!("123 云盘分片上传失败（HTTP {}）：{}", st, txt.chars().take(120).collect::<String>()));
                    }
                    Err(ureq::Error::Status(403, _)) if attempt == 0 => {
                        attempt += 1;
                        urls = fetch_urls(j, end)?;
                        continue;
                    }
                    Err(e) => return Err(upload_err_text(Platform::Pan123, &format!("分片 {} 上传", j), e)),
                }
            }
            done += this_len as u64;
            progress(done);
        }
        i = end;
    }
    if canceled() {
        return Err(UPLOAD_CANCELED.into());
    }
    let complete = json!({
        "StorageNode": storage,
        "bucket": bucket,
        "fileId": file_id,
        "fileSize": size,
        "isMultipart": chunk_count > 1,
        "key": key,
        "uploadId": upload_id,
    });
    let cv = p123_req(agent, "POST", &format!("{}/b/api/file/upload_complete/v2", P123_API), "/b/api/file/upload_complete/v2", token, "web", "3", Some(complete))?;
    p123_check(&cv, "123 云盘上传提交失败")?;
    progress(size);
    Ok(())
}


// ----------------------------------------------------------------------------
// 上传统一入口
// ----------------------------------------------------------------------------
pub fn supports_upload(p: Platform) -> bool {
    matches!(
        p,
        Platform::Quark
            | Platform::Uc
            | Platform::Baidu
            | Platform::Webdav
            | Platform::Aliyun
            | Platform::Pan123
            | Platform::Pan139
            | Platform::Xunlei
            | Platform::Lanzou
            | Platform::Chengtong
            | Platform::Guangya
    )
}

fn dav_upload(
    agent: &ureq::Agent,
    raw: &str,
    dir: &str,
    local: &std::path::Path,
    name: &str,
    progress: &mut dyn FnMut(u64),
    canceled: &dyn Fn() -> bool,
) -> Result<(), String> {
    if canceled() {
        return Err(UPLOAD_CANCELED.into());
    }
    let c = dav_parse(raw)?;
    let url = dav_child_url(&c, dir, name);
    let mut f = std::fs::File::open(local).map_err(|e| format!("无法打开本地文件：{}", e))?;
    let len = f.metadata().map_err(|e| format!("无法读取文件大小：{}", e))?.len();
    let mut data: Vec<u8> = Vec::with_capacity(len as usize);
    let mut buf = [0u8; 64 * 1024];
    let mut sent = 0u64;
    loop {
        if canceled() {
            return Err(UPLOAD_CANCELED.into());
        }
        let n = f.read(&mut buf).map_err(|e| format!("读取本地文件失败：{}", e))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        sent += n as u64;
        progress(sent);
    }
    let mut req = agent
        .put(&url)
        .set("User-Agent", UA_WIN)
        .set("Content-Type", "application/octet-stream");
    if let Some(auth) = dav_auth_header(&c) {
        req = req.set("Authorization", &auth);
    }
    match req.send_bytes(&data) {
        Ok(_) => {
            progress(len);
            Ok(())
        }
        Err(ureq::Error::Status(st, r)) => {
            let txt = r.into_string().unwrap_or_default();
            if st == 409 {
                return Err("目标目录不存在或文件重名冲突".into());
            }
            Err(dav_err(st, &txt))
        }
        Err(e) => {
            if canceled() {
                Err(UPLOAD_CANCELED.into())
            } else {
                Err(format!("WebDAV 上传失败：{}", e))
            }
        }
    }
}

/// 上传被用户取消时 `drive_upload` 返回的错误文本
pub const UPLOAD_CANCELED: &str = "已取消";

const UA_OSS: &str = "aliyun-sdk-js/6.6.1 Chrome 98.0.4758.80 on Windows 10 64-bit";

fn mime_of(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "txt" | "log" | "md" => "text/plain",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" => "application/javascript",
        "json" => "application/json",
        "xml" => "application/xml",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "mov" => "video/quicktime",
        "flv" => "video/x-flv",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "rar" => "application/vnd.rar",
        "7z" => "application/x-7z-compressed",
        "gz" => "application/gzip",
        "exe" | "msi" => "application/vnd.microsoft.portable-executable",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

/// 上传专用 HTTP 客户端：连接超时短，读写超时长（大文件分片传输耗时久）
fn upload_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout_write(std::time::Duration::from_secs(180))
        .timeout_read(std::time::Duration::from_secs(180))
        .build()
}

fn upload_err_text(p: Platform, what: &str, e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            format!("{}{}失败：{}", p.label(), what, netdisk_http_error(code, &body))
        }
        ureq::Error::Transport(t) => format!("{}{}失败：{}", p.label(), what, friendly_transport_error(&t.to_string())),
    }
}

/// 流式计算整文件 md5 / sha1（不把文件读入内存）
fn file_md5_sha1(path: &std::path::Path, canceled: &dyn Fn() -> bool) -> Result<(String, String), String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("打开本地文件失败：{}", e))?;
    let mut m = Md5Ctx::new();
    let mut s = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        if canceled() {
            return Err(UPLOAD_CANCELED.into());
        }
        let n = f.read(&mut buf).map_err(|e| format!("读取本地文件失败：{}", e))?;
        if n == 0 {
            break;
        }
        m.update(&buf[..n]);
        s.update(&buf[..n]);
    }
    Ok((hex_of(&m.finish()), hex_of(s.finish().as_ref())))
}

/// OSS 签名用的 GMT 时间：`Mon, 28 Dec 2026 10:00:00 GMT`
fn oss_http_date(secs: u64) -> String {
    const WD: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MO: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let days = (secs / 86400) as i64;
    let (y, mth, d, hh, mm, ss) = civil(secs as i64);
    let wd = WD[((days + 4).rem_euclid(7)) as usize];
    let mo = MO[(mth as usize).saturating_sub(1).min(11)];
    format!("{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT", wd, d, mo, y, hh, mm, ss)
}

// ---- 夸克 / UC ----

fn qk_up_req(agent: &ureq::Agent, p: Platform, path: &str, body: &Value) -> Result<Value, String> {
    let q = qk(p);
    // 上传相关接口在 drive.quark.cn / pc-api.uc.cn 上（列表接口走 drive-pc.quark.cn）
    let base = if q.uc { "https://pc-api.uc.cn/1/clouddrive" } else { "https://drive.quark.cn/1/clouddrive" };
    let url = format!("{}{}?{}", base, path, q.prfr);
    let ck = cookie_of(p);
    let ua = if q.uc { UA_WIN } else { UA_QK_CLIENT };
    let h = vec![
        hdr("Accept", "application/json, text/plain, */*"),
        hdr("Referer", &format!("{}/", q.origin)),
        hdr("Origin", q.origin),
        hdr("User-Agent", ua),
        hdr("Content-Type", "application/json;charset=UTF-8"),
        hdr("Cookie", &ck),
    ];
    // 上传接口在 4xx 时也会返回带业务码的 JSON（如 32003 空间不足），不能直接把 HTTP 错误抛给用户
    let (st, txt) = http_raw_any(agent, "POST", &url, &h, Some(&body.to_string()))?;
    serde_json::from_str::<Value>(&txt).map_err(|_| {
        if st >= 400 {
            format!("{}接口返回异常：{}", p.label(), netdisk_http_error(st, &txt))
        } else {
            format!("{}接口返回异常：服务返回内容无法解析，请稍后重试", p.label())
        }
    })
}

/// 夸克/UC 获取 OSS 分片上传 / 合并分片的临时签名
fn qk_up_auth(agent: &ureq::Agent, p: Platform, auth_info: &str, auth_meta: &str, task_id: &str) -> Result<String, String> {
    let av = qk_up_req(
        agent,
        p,
        "/file/upload/auth",
        &json!({"auth_info": auth_info, "auth_meta": auth_meta, "task_id": task_id}),
    )?;
    if !qk_ok(&av) {
        return Err(format!("{}上传鉴权失败：{}", p.label(), qk_msg(&av)));
    }
    let data = av.get("data").cloned().unwrap_or(Value::Null);
    let key = val_str(&data, &["auth_key"]);
    if key.is_empty() {
        return Err(format!("{}上传鉴权未返回签名", p.label()));
    }
    Ok(key)
}

fn qk_upload(
    agent: &ureq::Agent,
    p: Platform,
    dir: &str,
    path: &std::path::Path,
    name: &str,
    progress: &mut dyn FnMut(u64),
    canceled: &dyn Fn() -> bool,
) -> Result<(), String> {
    use std::io::Read;
    let size = std::fs::metadata(path).map_err(|e| format!("读取本地文件信息失败：{}", e))?.len();
    let mime = mime_of(name);
    let dir_id = if dir.is_empty() { "0" } else { dir };
    progress(0);
    let now = now_ms();
    let body = json!({
        "file_name": name,
        "size": size,
        "pdir_fid": dir_id,
        "format_type": mime,
        "ccp_hash_update": true,
        "l_created_at": now,
        "l_updated_at": now,
        "parallel_upload": false,
        "dir_name": ""
    });
    let v = qk_up_req(agent, p, "/file/upload/pre", &body)?;
    if !qk_ok(&v) {
        return Err(format!("{}上传预检失败：{}", p.label(), qk_msg(&v)));
    }
    let data = v.get("data").cloned().unwrap_or(Value::Null);
    if data.get("finish").and_then(|x| x.as_bool()).unwrap_or(false) {
        progress(size);
        return Ok(());
    }
    let task_id = val_str(&data, &["task_id"]);
    // 秒传：预检通过后再算整文件 md5 / sha1，避免空间不足 / 无权限等预检失败时白算大文件哈希
    if !task_id.is_empty() {
        let (md5hex, sha1hex) = file_md5_sha1(path, canceled)?;
        if !md5hex.is_empty() {
            if let Ok(hv) = qk_up_req(agent, p, "/file/update/hash", &json!({"md5": md5hex, "sha1": sha1hex, "task_id": task_id})) {
                if qk_ok(&hv) && hv.pointer("/data/finish").and_then(|x| x.as_bool()).unwrap_or(false) {
                    progress(size);
                    return Ok(());
                }
            }
        }
    }
    let upload_id = val_str(&data, &["upload_id"]);
    let obj_key = val_str(&data, &["obj_key"]);
    let bucket = val_str(&data, &["bucket"]);
    let auth_info = val_str(&data, &["auth_info"]);
    let mut host = val_str(&data, &["upload_url"]);
    for pre in ["https://", "http://"] {
        if let Some(rest) = host.strip_prefix(pre) {
            host = rest.to_string();
        }
    }
    let host = host.trim_end_matches('/').to_string();
    if upload_id.is_empty() || obj_key.is_empty() || bucket.is_empty() || host.is_empty() || auth_info.is_empty() {
        return Err(format!("{}上传预检返回信息不完整", p.label()));
    }
    let format_type = {
        let s = val_str(&data, &["format_type"]);
        if s.is_empty() { mime.to_string() } else { s }
    };
    let callback = data.get("callback").cloned().unwrap_or(Value::Null);
    let part_size = v
        .pointer("/metadata/part_size")
        .and_then(|x| x.as_u64())
        .unwrap_or(4 * 1024 * 1024)
        .max(1024 * 1024);
    let mut f = std::fs::File::open(path).map_err(|e| format!("打开本地文件失败：{}", e))?;
    let n_parts = if size == 0 { 1 } else { ((size + part_size - 1) / part_size) as usize };
    let mut etags: Vec<String> = Vec::with_capacity(n_parts);
    let mut done: u64 = 0;
    let cookie = cookie_of(p);
    let origin = qk(p).origin;
    for i in 0..n_parts {
        if canceled() {
            return Err(UPLOAD_CANCELED.into());
        }
        let this_len = if size == 0 { 0 } else { part_size.min(size - (i as u64) * part_size) as usize };
        let mut buf = vec![0u8; this_len];
        if this_len > 0 {
            f.read_exact(&mut buf).map_err(|e| format!("读取本地文件失败：{}", e))?;
        }
        let part_no = i + 1;
        let date = oss_http_date(now_secs());
        let auth_meta = format!(
            "PUT\n\n{}\n{}\nx-oss-date:{}\nx-oss-user-agent:{}\n/{}/{}?partNumber={}&uploadId={}",
            format_type, date, date, UA_OSS, bucket, obj_key, part_no, upload_id
        );
        let auth_key = qk_up_auth(agent, p, &auth_info, &auth_meta, &task_id)?;
        let url = format!("https://{}.{}//{}?partNumber={}&uploadId={}", bucket, host, obj_key, part_no, upload_id);
        let resp = agent
            .put(&url)
            .set("Authorization", &auth_key)
            .set("Content-Type", &format_type)
            .set("x-oss-date", &date)
            .set("x-oss-user-agent", UA_OSS)
            .set("Referer", &format!("{}/", origin))
            .set("Cookie", &cookie)
            .send_bytes(&buf)
            .map_err(|e| upload_err_text(p, "分片上传", e))?;
        let etag = resp.header("etag").or_else(|| resp.header("ETag")).unwrap_or("").to_string();
        if etag.is_empty() {
            return Err(format!("{}分片上传未返回 ETag", p.label()));
        }
        let _ = resp.into_string();
        etags.push(etag);
        done += this_len as u64;
        progress(done);
    }
    if canceled() {
        return Err(UPLOAD_CANCELED.into());
    }
    // 合并分片（OSS CompleteMultipartUpload，带回调参数）
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<CompleteMultipartUpload>\n");
    for (i, et) in etags.iter().enumerate() {
        xml.push_str(&format!("<Part>\n<PartNumber>{}</PartNumber>\n<ETag>{}</ETag>\n</Part>\n", i + 1, et));
    }
    xml.push_str("</CompleteMultipartUpload>");
    let content_md5 = b64_encode(&md5(xml.as_bytes()));
    let cb_b64 = if callback.is_null() || callback.get("callbackUrl").is_none() {
        String::new()
    } else {
        b64_encode(serde_json::to_string(&callback).unwrap_or_else(|_| "{}".into()).as_bytes())
    };
    let time = oss_http_date(now_secs());
    let auth_meta = format!(
        "POST\n{}\napplication/xml\n{}\nx-oss-callback:{}\nx-oss-date:{}\nx-oss-user-agent:{}\n/{}/{}?uploadId={}",
        content_md5, time, cb_b64, time, UA_OSS, bucket, obj_key, upload_id
    );
    let auth_key = qk_up_auth(agent, p, &auth_info, &auth_meta, &task_id)?;
    let url = format!("https://{}.{}/{}?uploadId={}", bucket, host, obj_key, upload_id);
    let mut req = agent
        .post(&url)
        .set("Authorization", &auth_key)
        .set("Content-MD5", &content_md5)
        .set("Content-Type", "application/xml")
        .set("x-oss-date", &time)
        .set("x-oss-user-agent", UA_OSS)
        .set("Referer", &format!("{}/", origin))
        .set("Cookie", &cookie);
    if !cb_b64.is_empty() {
        req = req.set("x-oss-callback", &cb_b64);
    }
    let resp = req.send_bytes(xml.as_bytes()).map_err(|e| upload_err_text(p, "合并分片", e))?;
    let _ = resp.into_string();
    // 通知网盘服务端完成上传
    let fv = qk_up_req(agent, p, "/file/upload/finish", &json!({"obj_key": obj_key, "task_id": task_id}))?;
    if !qk_ok(&fv) {
        return Err(format!("{}上传提交失败：{}", p.label(), qk_msg(&fv)));
    }
    progress(size);
    Ok(())
}

// ---- 百度网盘（网页 Cookie） ----

fn baidu_err_text(errno: i64) -> String {
    match errno {
        -7 => "文件或目录名错误或非法".to_string(),
        -8 => "云端已存在同名文件".to_string(),
        -9 => "云端目录不存在".to_string(),
        31066 => "网盘空间不足".to_string(),
        31024 => "登录态已失效，请重新登录".to_string(),
        _ => format!("errno={}", errno),
    }
}

fn baidu_upload(
    agent: &ureq::Agent,
    cookie: &str,
    dir: &str,
    path: &std::path::Path,
    name: &str,
    progress: &mut dyn FnMut(u64),
    canceled: &dyn Fn() -> bool,
) -> Result<(), String> {
    use std::io::Read;
    let size = std::fs::metadata(path).map_err(|e| format!("读取本地文件信息失败：{}", e))?.len();
    progress(0);
    let token = baidu_bdstoken(agent, cookie)?;
    let dir = dir.trim();
    let parent = if dir.is_empty() { "/" } else { dir };
    let remote = format!("{}/{}", parent.trim_end_matches('/'), name);
    const SLICE: u64 = 4 * 1024 * 1024;
    let n_parts = if size == 0 { 1 } else { ((size + SLICE - 1) / SLICE) as usize };
    // 第一遍：流式读取，计算每个分片的 md5（block_list）
    let mut block_md5: Vec<String> = Vec::with_capacity(n_parts);
    {
        let mut f = std::fs::File::open(path).map_err(|e| format!("打开本地文件失败：{}", e))?;
        let mut buf = vec![0u8; SLICE.min(size.max(1)) as usize];
        for i in 0..n_parts {
            if canceled() {
                return Err(UPLOAD_CANCELED.into());
            }
            let want = if size == 0 { 0 } else { SLICE.min(size - (i as u64) * SLICE) as usize };
            if want > 0 {
                f.read_exact(&mut buf[..want]).map_err(|e| format!("读取本地文件失败：{}", e))?;
            }
            block_md5.push(hex_of(&md5(&buf[..want])));
        }
    }
    let block_json = serde_json::to_string(&block_md5).unwrap_or_else(|_| "[]".into());
    // 预创建上传任务
    let body = format!(
        "path={}&size={}&isdir=0&autoinit=1&rtype=3&block_list={}",
        enc(&remote),
        size,
        enc(&block_json)
    );
    let url = format!(
        "https://pan.baidu.com/api/precreate?clienttype=0&app_id={}&web=1&bdstoken={}&channel=chunlei",
        BAIDU_APPID, token
    );
    let pv = baidu_form(agent, &url, cookie, "", &body)?;
    let errno = pv.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1);
    if errno != 0 {
        return Err(format!("百度网盘上传预检失败（{}）", baidu_err_text(errno)));
    }
    // return_type=2 表示命中秒传 / 秒传成功
    if pv.get("return_type").and_then(|x| x.as_i64()) == Some(2) {
        progress(size);
        return Ok(());
    }
    let uploadid = val_str(&pv, &["uploadid"]);
    if uploadid.is_empty() {
        if pv.get("info").is_some() {
            progress(size);
            return Ok(());
        }
        return Err("百度网盘上传预检未返回 uploadid".into());
    }
    // 第二遍：逐片上传
    let mut f = std::fs::File::open(path).map_err(|e| format!("打开本地文件失败：{}", e))?;
    let mut done: u64 = 0;
    let boundary = "----SoftwareHubUploadBoundary7MA4YWxkTrZu0gW";
    let head = format!(
        "--{}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"blob\"\r\nContent-Type: application/octet-stream\r\n\r\n",
        boundary
    );
    let tail = format!("\r\n--{}--\r\n", boundary);
    for i in 0..n_parts {
        if canceled() {
            return Err(UPLOAD_CANCELED.into());
        }
        let want = if size == 0 { 0 } else { SLICE.min(size - (i as u64) * SLICE) as usize };
        let mut buf = vec![0u8; want];
        if want > 0 {
            f.read_exact(&mut buf).map_err(|e| format!("读取本地文件失败：{}", e))?;
        }
        let mut body_bytes = Vec::with_capacity(head.len() + want + tail.len());
        body_bytes.extend_from_slice(head.as_bytes());
        body_bytes.extend_from_slice(&buf);
        body_bytes.extend_from_slice(tail.as_bytes());
        let url = format!(
            "https://d.pcs.baidu.com/rest/2.0/pcs/superfile2?method=upload&app_id={}&type=tmpfile&path={}&uploadid={}&partseq={}",
            BAIDU_APPID,
            enc(&remote),
            enc(&uploadid),
            i
        );
        let resp = agent
            .post(&url)
            .set("Cookie", cookie)
            .set("User-Agent", UA_WIN)
            .set("Referer", "https://pan.baidu.com/disk/main")
            .set("Accept", "*/*")
            .set("Content-Type", &format!("multipart/form-data; boundary={}", boundary))
            .send_bytes(&body_bytes)
            .map_err(|e| upload_err_text(Platform::Baidu, "分片上传", e))?;
        let txt = resp.into_string().unwrap_or_default();
        let rv: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
        if let Some(ec) = rv.get("error_code").and_then(|x| x.as_i64()) {
            let msg = rv.get("error_msg").and_then(|x| x.as_str()).unwrap_or("").to_string();
            return Err(format!("百度网盘分片上传失败（{}）：{}", ec, msg));
        }
        if rv.get("md5").and_then(|x| x.as_str()).is_none() {
            let snippet: String = txt.chars().take(120).collect();
            return Err(format!("百度网盘分片上传返回异常：{}", snippet.trim()));
        }
        done += want as u64;
        progress(done);
    }
    if canceled() {
        return Err(UPLOAD_CANCELED.into());
    }
    // 提交创建文件
    let body = format!(
        "path={}&size={}&isdir=0&rtype=3&block_list={}&uploadid={}",
        enc(&remote),
        size,
        enc(&block_json),
        enc(&uploadid)
    );
    let url = format!(
        "https://pan.baidu.com/api/create?a=commit&channel=chunlei&web=1&app_id={}&clienttype=0&bdstoken={}",
        BAIDU_APPID, token
    );
    let cv = baidu_form(agent, &url, cookie, "", &body)?;
    let errno = cv.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1);
    if errno != 0 {
        return Err(format!("百度网盘保存文件失败（{}）", baidu_err_text(errno)));
    }
    progress(size);
    Ok(())
}

/// 移动云盘（139）：personal/new 的 create / getUploadUrl / complete + 分片 PUT
fn c139_upload(
    agent: &ureq::Agent,
    cookie: &str,
    dir: &str,
    path: &std::path::Path,
    name: &str,
    progress: &mut dyn FnMut(u64),
    canceled: &dyn Fn() -> bool,
) -> Result<(), String> {
    let auth = c139_auth(cookie);
    if auth.is_empty() {
        return Err("移动云盘登录态缺少 authorization，请重新登录".into());
    }
    let account = c139_account_of(&auth);
    let size = std::fs::metadata(path).map_err(|e| format!("读取本地文件信息失败：{}", e))?.len();
    progress(0);
    let hash = file_sha256(path, canceled)?;
    const PART: u64 = 100 * 1024 * 1024;
    let part_count = if size == 0 { 1 } else { ((size + PART - 1) / PART) as usize };
    let make_parts = |from: usize, to: usize| -> Vec<Value> {
        (from..to)
            .map(|i| {
                let start = (i as u64) * PART;
                let psize = if size == 0 { 0 } else { PART.min(size - start) };
                json!({ "partNumber": i + 1, "partSize": psize })
            })
            .collect()
    };
    let first_n = part_count.min(100);
    let parent = if dir.is_empty() { "/" } else { dir };
    let body = json!({
        "contentHash": hash,
        "contentHashAlgorithm": "SHA256",
        "contentType": "application/octet-stream",
        "parallelUpload": false,
        "partInfos": make_parts(0, first_n),
        "size": size,
        "parentFileId": parent,
        "name": name,
        "type": "file",
        "fileRenameMode": "auto_rename",
    });
    let rawv = c139_post(agent, &format!("{}/hcy/file/create", C139_BASE), &body.to_string(), cookie)?;
    let v = rawv.get("data").filter(|x| x.is_object()).cloned().unwrap_or(rawv.clone());
    if v.get("exist").and_then(|x| x.as_bool()).unwrap_or(false) {
        progress(size);
        return Ok(());
    }
    let file_id = val_str(&v, &["fileId", "file_id"]);
    let upload_id = val_str(&v, &["uploadId", "upload_id"]);
    let mut urls: std::collections::HashMap<usize, String> = std::collections::HashMap::new();
    let mut collect = |arr: &[Value], map: &mut std::collections::HashMap<usize, String>| {
        for p in arr {
            let pn = p.get("partNumber").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
            let u = val_str(p, &["uploadUrl", "upload_url"]);
            if pn > 0 && !u.is_empty() {
                map.insert(pn, u);
            }
        }
    };
    let mut initial = v.get("partInfos").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    if initial.is_empty() {
        if let Some(arr) = v.get("partInfoList").and_then(|x| x.as_array()) {
            initial = arr.clone();
        }
    }
    if initial.is_empty() {
        // 秒传（服务端已有相同内容）
        progress(size);
        return Ok(());
    }
    if file_id.is_empty() || upload_id.is_empty() {
        return Err("移动云盘上传初始化未返回 fileId / uploadId".into());
    }
    collect(&initial, &mut urls);
    // 超过 100 个分片时分批申请上传地址
    let mut start = 100;
    while part_count > 100 && start < part_count {
        let end = (start + 100).min(part_count);
        let req = json!({
            "fileId": file_id,
            "uploadId": upload_id,
            "partInfos": make_parts(start, end),
            "commonAccountInfo": { "account": account, "accountType": 1 },
        });
        let r = c139_post(agent, &format!("{}/hcy/file/getUploadUrl", C139_BASE), &req.to_string(), cookie)?;
        let rd = r.get("data").filter(|x| x.is_object()).cloned().unwrap_or(r);
        if let Some(arr) = rd.get("partInfos").and_then(|x| x.as_array()) {
            collect(arr, &mut urls);
        }
        start = end;
    }
    let mut f = std::fs::File::open(path).map_err(|e| format!("打开本地文件失败：{}", e))?;
    let mut done = 0u64;
    for i in 0..part_count {
        if canceled() {
            return Err(UPLOAD_CANCELED.into());
        }
        let pn = i + 1;
        let url = urls.get(&pn).cloned().unwrap_or_default();
        if url.is_empty() {
            return Err(format!("移动云盘第 {} 个分片地址为空", pn));
        }
        let this_len = if size == 0 { 0 } else { PART.min(size - (i as u64) * PART) as usize };
        let mut buf = vec![0u8; this_len];
        if this_len > 0 {
            f.read_exact(&mut buf).map_err(|e| format!("读取本地文件失败：{}", e))?;
        }
        let req = agent
            .put(&url)
            .set("User-Agent", UA_WIN)
            .set("Content-Type", "application/octet-stream")
            .set("Origin", "https://yun.139.com")
            .set("Referer", "https://yun.139.com/");
        let resp = upload_send_bytes(req, &buf, Platform::Pan139, &format!("分片 {} 上传", pn))?;
        let st = resp.status();
        if !(200..300).contains(&st) {
            return Err(format!("移动云盘分片上传失败（HTTP {}）", st));
        }
        done += this_len as u64;
        progress(done);
    }
    if canceled() {
        return Err(UPLOAD_CANCELED.into());
    }
    let cv = c139_post(
        agent,
        &format!("{}/hcy/file/complete", C139_BASE),
        &json!({ "contentHash": hash, "contentHashAlgorithm": "SHA256", "fileId": file_id, "uploadId": upload_id }).to_string(),
        cookie,
    )?;
    let _ = cv;
    progress(size);
    Ok(())
}

/// 迅雷云盘 GCID 摘要：按块 SHA1，再对块摘要拼接做 SHA1
fn file_gcid(path: &std::path::Path, size: u64, canceled: &dyn Fn() -> bool) -> Result<String, String> {
    let mut block: i64 = 0x40000;
    while (size as f64) / (block as f64) > 0x200 as f64 && block < 0x200000 {
        block <<= 1;
    }
    let block = block as usize;
    let mut outer = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
    let mut inner = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
    let mut f = std::fs::File::open(path).map_err(|e| format!("打开本地文件失败：{}", e))?;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut left = block;
    loop {
        if canceled() {
            return Err(UPLOAD_CANCELED.into());
        }
        let n = f.read(&mut buf).map_err(|e| format!("读取本地文件失败：{}", e))?;
        if n == 0 {
            break;
        }
        let mut pos = 0usize;
        while pos < n {
            let take = left.min(n - pos);
            inner.update(&buf[pos..pos + take]);
            pos += take;
            left -= take;
            if left == 0 {
                outer.update(inner.finish().as_ref());
                inner = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
                left = block;
            }
        }
    }
    if left != block {
        outer.update(inner.finish().as_ref());
    }
    Ok(hex_of(outer.finish().as_ref()))
}

fn aws_v4_put(
    agent: &ureq::Agent,
    endpoint: &str,
    bucket: &str,
    key: &str,
    region: &str,
    ak: &str,
    sk: &str,
    token: &str,
    data: &[u8],
    p: Platform,
) -> Result<(), String> {
    let ep = endpoint.trim();
    let ep = if ep.starts_with("http://") || ep.starts_with("https://") {
        ep.trim_end_matches('/').to_string()
    } else {
        format!("https://{}", ep.trim_end_matches('/'))
    };
    let scheme_end = ep.find("://").ok_or("S3 端点格式无效")?;
    let scheme = &ep[..scheme_end];
    let rest = &ep[scheme_end + 3..];
    let (host_part, base_path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].trim_matches('/').to_string()),
        None => (rest, String::new()),
    };
    let prefix = format!("{}.", bucket);
    let host = if host_part.starts_with(&prefix) || bucket.is_empty() {
        host_part.to_string()
    } else {
        format!("{}{}", prefix, host_part)
    };
    let encoded_key = key.trim_start_matches('/').split('/').map(dav_quote_seg).collect::<Vec<_>>().join("/");
    let mut uri = String::from("/");
    if !base_path.is_empty() {
        uri.push_str(&base_path);
        uri.push('/');
    }
    uri.push_str(&encoded_key);
    let url = format!("{}://{}{}", scheme, host, uri);
    let now = now_secs() as i64;
    let (y, mo, d, h, mi, s) = civil(now);
    let amz_date = format!("{:04}{:02}{:02}T{:02}{:02}{:02}Z", y, mo, d, h, mi, s);
    let date = &amz_date[..8];
    let payload_hash = sha256_hex_bytes(data);
    let canonical_headers = format!(
        "host:{}\nx-amz-content-sha256:{}\nx-amz-date:{}\nx-amz-security-token:{}\n",
        host, payload_hash, amz_date, token
    );
    let signed_headers = "host;x-amz-content-sha256;x-amz-date;x-amz-security-token";
    let canonical_req = format!("PUT\n{}\n\n{}\n{}\n{}", uri, canonical_headers, signed_headers, payload_hash);
    let scope = format!("{}/{}/s3/aws4_request", date, region);
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{}\n{}\n{}", amz_date, scope, sha256_hex_bytes(canonical_req.as_bytes()));
    let k_date = hmac_sha256_bytes(format!("AWS4{}", sk).as_bytes(), date.as_bytes());
    let k_region = hmac_sha256_bytes(&k_date, region.as_bytes());
    let k_service = hmac_sha256_bytes(&k_region, b"s3");
    let k_sign = hmac_sha256_bytes(&k_service, b"aws4_request");
    let sig = hex_of(&hmac_sha256_bytes(&k_sign, string_to_sign.as_bytes()));
    let auth = format!(
        "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
        ak, scope, signed_headers, sig
    );
    let req = agent
        .put(&url)
        .set("User-Agent", UA_WIN)
        .set("x-amz-content-sha256", &payload_hash)
        .set("x-amz-date", &amz_date)
        .set("x-amz-security-token", token)
        .set("Authorization", &auth)
        .set("Content-Type", "application/octet-stream");
    match req.send_bytes(data) {
        Ok(_) => Ok(()),
        Err(e) => Err(upload_err_text(p, "S3 上传", e)),
    }
}

/// 迅雷云盘：创建上传任务（GCID + 可续传 S3 参数）+ S3 SigV4 PUT
fn xl_upload(
    agent: &ureq::Agent,
    cred: &XlCred,
    dir: &str,
    path: &std::path::Path,
    name: &str,
    progress: &mut dyn FnMut(u64),
    canceled: &dyn Fn() -> bool,
) -> Result<(), String> {
    let size = std::fs::metadata(path).map_err(|e| format!("读取本地文件信息失败：{}", e))?.len();
    progress(0);
    let gcid = file_gcid(path, size, canceled)?;
    let body = json!({
        "kind": "drive#file",
        "parent_id": dir,
        "name": name,
        "size": size,
        "hash": gcid,
        "upload_type": "UPLOAD_TYPE_RESUMABLE",
    });
    let v = xl_pan(agent, cred, "POST:/drive/v1/files", "POST", "https://api-pan.xunlei.com/drive/v1/files", Some(body))?;
    if v.get("upload_type").and_then(|x| x.as_str()) == Some("UPLOAD_TYPE_NONE") {
        progress(size);
        return Ok(());
    }
    let params = v.pointer("/resumable/params").cloned().unwrap_or(Value::Null);
    let ep = val_str(&params, &["endpoint", "endPoint"]);
    let bucket = val_str(&params, &["bucket"]);
    let key = val_str(&params, &["key"]);
    let ak = val_str(&params, &["access_key_id", "accessKeyId"]);
    let sk = val_str(&params, &["access_key_secret", "accessKeySecret"]);
    let token = val_str(&params, &["security_token", "securityToken"]);
    if ep.is_empty() || key.is_empty() || ak.is_empty() || sk.is_empty() {
        return Err("迅雷云盘未返回可用的上传参数".into());
    }
    if canceled() {
        return Err(UPLOAD_CANCELED.into());
    }
    let data = read_file_progress(path, progress, canceled)?;
    // 迅雷 S3 使用固定区域名
    aws_v4_put(agent, &ep, &bucket, &key, "xunlei", &ak, &sk, &token, &data, Platform::Xunlei)?;
    progress(size);
    Ok(())
}

/// 蓝奏云：html5up.php multipart 上传（Cookie 登录态）
fn lz_upload(
    agent: &ureq::Agent,
    cookie: &str,
    dir: &str,
    path: &std::path::Path,
    name: &str,
    progress: &mut dyn FnMut(u64),
    canceled: &dyn Fn() -> bool,
) -> Result<(), String> {
    let data = read_file_progress(path, progress, canceled)?;
    let folder = if dir.trim().is_empty() { "-1" } else { dir.trim() };
    let boundary = format!("----ArmoryLanzou{}", now_ms());
    let fields = [
        ("task", "1"),
        ("vie", "2"),
        ("ve", "2"),
        ("id", "WU_FILE_0"),
        ("name", name),
        ("folder_id_bb_n", folder),
    ];
    let body = multipart_build(&boundary, &fields, "upload_file", name, "application/octet-stream", &data);
    let mut cookie_eff = cookie.to_string();
    for attempt in 0..2 {
        let req = agent
            .post("https://pc.woozooo.com/html5up.php")
            .set("User-Agent", UA_WIN)
            .set("Cookie", &cookie_eff)
            .set("Referer", "https://pc.woozooo.com/mydisk.php")
            .set("Origin", "https://pc.woozooo.com")
            .set("X-Requested-With", "XMLHttpRequest")
            .set("Content-Type", &format!("multipart/form-data; boundary={}", boundary));
        let (st, txt) = match req.send_bytes(&body) {
            Ok(r) => (r.status(), r.into_string().unwrap_or_default()),
            Err(ureq::Error::Status(st, r)) => (st, r.into_string().unwrap_or_default()),
            Err(e) => return Err(upload_err_text(Platform::Lanzou, "上传", e)),
        };
        if attempt == 0 && txt.contains("arg1=") {
            if let Ok(re) = regex::Regex::new(r#"arg1\s*=\s*['"]([^'"]+)['"]"#) {
                if let Some(c) = re.captures(&txt) {
                    let val = lz_acw_sc_v2(&c[1]);
                    if !val.is_empty() {
                        cookie_eff = format!("{}; acw_sc__v2={}", cookie_eff, val);
                        continue;
                    }
                }
            }
        }
        let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
        let zt = v.get("zt").and_then(|x| x.as_i64().or_else(|| x.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0);
        if st < 400 && matches!(zt, 1 | 2 | 4) {
            progress(data.len() as u64);
            return Ok(());
        }
        let info = val_str(&v, &["inf", "info", "msg"]);
        return Err(format!(
            "蓝奏云上传失败：{}",
            if !info.is_empty() {
                info
            } else if zt == 9 {
                "登录态已失效，请重新登录蓝奏云".to_string()
            } else if txt.is_empty() {
                format!("HTTP {}", st)
            } else {
                txt.chars().take(120).collect::<String>()
            }
        ));
    }
    Err("蓝奏云上传触发人机校验，请稍后重试".into())
}

/// 城通网盘：申请上传地址 + multipart 上传
fn ct_upload(
    agent: &ureq::Agent,
    cred: &str,
    dir: &str,
    path: &std::path::Path,
    name: &str,
    progress: &mut dyn FnMut(u64),
    canceled: &dyn Fn() -> bool,
) -> Result<(), String> {
    if ct_web_auth(cred).is_some() {
        return ct_web_upload(agent, cred, dir, path, name, progress, canceled);
    }
    let sess = ct_session(cred);
    if sess.is_empty() {
        return Err("还没有填写城通网盘 session 凭证".into());
    }
    let folder = if dir.trim().is_empty() { "d0" } else { dir.trim() };
    let v = ct_post(
        agent,
        "/v1/public/file/upload",
        json!({ "session": sess, "folder_id": folder }),
    )?;
    let data_node = v.get("data").filter(|x| x.is_object()).unwrap_or(&v);
    let mut url = val_str(data_node, &["upload_url", "uploadUrl", "url"]);
    if url.is_empty() {
        url = val_str(&v, &["upload_url", "uploadUrl", "url"]);
    }
    if url.is_empty() {
        return Err("城通网盘未返回上传地址（可能账号/接口未开放上传）".into());
    }
    if url.starts_with("//") {
        url = format!("https:{}", url);
    }
    let data = read_file_progress(path, progress, canceled)?;
    let boundary = format!("----ArmoryCT{}", now_ms());
    let body = multipart_build(&boundary, &[], "file", name, "application/octet-stream", &data);
    let req = agent
        .post(&url)
        .set("User-Agent", UA_WIN)
        .set("Referer", "https://www.ctfile.com/")
        .set("Origin", "https://www.ctfile.com")
        .set("Content-Type", &format!("multipart/form-data; boundary={}", boundary));
    match req.send_bytes(&body) {
        Ok(r) => {
            let txt = r.into_string().unwrap_or_default();
            let v2: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
            let code = v2.get("code").and_then(|x| x.as_i64()).unwrap_or(200);
            if code != 0 && code != 200 {
                let msg = val_str(&v2, &["msg", "message", "error"]);
                return Err(format!("城通网盘上传失败：{}", if msg.is_empty() { format!("code={}", code) } else { msg }));
            }
            progress(data.len() as u64);
            Ok(())
        }
        Err(e) => Err(upload_err_text(Platform::Chengtong, "上传", e)),
    }
}

/// 光鸭云盘：get_res_center_token + 阿里云 OSS V1 签名 PutObject + 等待任务完成
fn gy_upload(
    agent: &ureq::Agent,
    raw: &str,
    dir: &str,
    path: &std::path::Path,
    name: &str,
    progress: &mut dyn FnMut(u64),
    canceled: &dyn Fn() -> bool,
) -> Result<(), String> {
    let size = std::fs::metadata(path).map_err(|e| format!("读取本地文件信息失败：{}", e))?.len();
    progress(0);
    let parent = if dir.is_empty() { "" } else { dir };
    let body = json!({
        "capacity": 2,
        "name": name,
        "parentId": parent,
        "res": { "fileSize": size },
    });
    let v = gy_post(agent, raw, "/nd.bizuserres.s/v1/get_res_center_token", Some(&body))?;
    let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(0);
    let msg = val_str(&v, &["msg"]);
    if !msg.is_empty() && !msg.eq_ignore_ascii_case("success") {
        return Err(format!("光鸭云盘获取上传令牌失败：{}（code={}）", msg, code));
    }
    let d = v.get("data").cloned().unwrap_or(Value::Null);
    let task_id = val_str(&d, &["taskId", "taskID"]);
    if code == 156 {
        if task_id.is_empty() {
            return Err("光鸭云盘秒传未返回任务 ID".into());
        }
        gy_wait_upload_task(agent, raw, &task_id)?;
        progress(size);
        return Ok(());
    }
    let creds = d.get("creds").cloned().unwrap_or(Value::Null);
    let mut ak = val_str(&d, &["accessKeyID", "accessKeyId", "AccessKeyId"]);
    let mut sk = val_str(&d, &["secretAccessKey", "SecretAccessKey"]);
    let mut stoken = val_str(&d, &["sessionToken", "SessionToken"]);
    if ak.is_empty() {
        ak = val_str(&creds, &["accessKeyID", "accessKeyId", "AccessKeyId"]);
    }
    if sk.is_empty() {
        sk = val_str(&creds, &["secretAccessKey", "SecretAccessKey"]);
    }
    if stoken.is_empty() {
        stoken = val_str(&creds, &["sessionToken", "SessionToken"]);
    }
    let bucket = val_str(&d, &["bucketName", "BucketName"]);
    let object_path = val_str(&d, &["objectPath", "ObjectPath"]);
    let mut ep = val_str(&d, &["endPoint", "EndPoint", "endpoint"]);
    let full_ep = val_str(&d, &["fullEndPoint", "FullEndPoint", "fullEndpoint"]);
    if ep.is_empty() {
        ep = full_ep.clone();
    }
    if !ep.is_empty() && !ep.starts_with("http://") && !ep.starts_with("https://") {
        if !full_ep.is_empty() {
            ep = full_ep;
        } else if !bucket.is_empty() {
            let prefix = format!("{}.", bucket);
            ep = if ep.starts_with(&prefix) {
                format!("https://{}", ep)
            } else {
                format!("https://{}.{}", bucket, ep)
            };
        } else {
            ep = format!("https://{}", ep);
        }
    }
    if task_id.is_empty() || object_path.is_empty() || bucket.is_empty() || ep.is_empty() || ak.is_empty() || sk.is_empty() {
        return Err("光鸭云盘上传令牌不完整".into());
    }
    if canceled() {
        return Err(UPLOAD_CANCELED.into());
    }
    let data = read_file_progress(path, progress, canceled)?;
    let now = now_secs() as i64;
    let (y, mo, d, h, mi, s) = civil(now);
    const WD: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MON: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let wd = WD[((now.div_euclid(86400) + 4).rem_euclid(7)) as usize];
    let date = format!("{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT", wd, d, MON[(mo - 1) as usize], y, h, mi, s);
    let ct = "application/octet-stream";
    let string_to_sign = format!(
        "PUT\n\n{}\n{}\nx-oss-security-token:{}\n/{}/{}",
        ct, date, stoken, bucket, object_path.trim_start_matches('/')
    );
    let sig = b64_encode(&hmac_sha1_bytes(sk.as_bytes(), string_to_sign.as_bytes()));
    let auth = format!("OSS {}:{}", ak, sig);
    let encoded_path = object_path
        .trim_start_matches('/')
        .split('/')
        .map(dav_quote_seg)
        .collect::<Vec<_>>()
        .join("/");
    let url = format!("{}/{}", ep.trim_end_matches('/'), encoded_path);
    let req = agent
        .put(&url)
        .set("User-Agent", UA_WIN)
        .set("Content-Type", ct)
        .set("Date", &date)
        .set("x-oss-security-token", &stoken)
        .set("Authorization", &auth);
    match req.send_bytes(&data) {
        Ok(_) => {}
        Err(e) => return Err(upload_err_text(Platform::Guangya, "OSS 上传", e)),
    }
    gy_wait_upload_task(agent, raw, &task_id)?;
    progress(size);
    Ok(())
}

fn gy_wait_upload_task(agent: &ureq::Agent, raw: &str, task_id: &str) -> Result<(), String> {
    for i in 0..120 {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(500));
        }
        let v = gy_post(agent, raw, "/nd.bizuserres.s/v1/file/get_info_by_task_id", Some(&json!({ "taskId": task_id })))?;
        let d = v.get("data").cloned().unwrap_or(Value::Null);
        if !val_str(&d, &["fileId", "fileID"]).is_empty() {
            return Ok(());
        }
        let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(0);
        match code {
            145 | 146 | 147 | 155 | 163 | 0 => {}
            _ => {
                let msg = val_str(&v, &["msg"]);
                return Err(format!(
                    "光鸭云盘上传任务失败：{}",
                    if msg.is_empty() { format!("code={}", code) } else { msg }
                ));
            }
        }
    }
    Err("光鸭云盘上传任务处理超时，请稍后刷新目录".into())
}

/// 上传本地文件到个人网盘目录 `dir`（目录 ID，空 = 根目录；百度为路径）
/// - `progress(sent)`：当前文件已上传字节数（0..=文件大小，含校验、合并阶段的推进）
/// - `canceled()`：返回 true 时尽快中止并返回 `UPLOAD_CANCELED`
pub fn drive_upload(
    p: Platform,
    dir: &str,
    local: &std::path::Path,
    name: &str,
    progress: &mut dyn FnMut(u64),
    canceled: &dyn Fn() -> bool,
) -> Result<(), String> {
    if !supports_upload(p) {
        return Err(format!("{}暂不支持上传", p.label()));
    }
    let cookie = cookie_of(p);
    if cookie.is_empty() {
        return Err(format!("{}还没有登录，请先在账号页网页登录", p.label()));
    }
    if canceled() {
        return Err(UPLOAD_CANCELED.into());
    }
    let agent = upload_agent();
    let r = match p {
        Platform::Quark | Platform::Uc => qk_upload(&agent, p, dir, local, name, progress, canceled),
        Platform::Baidu => {
            let cookie = baidu_cookie_ready(&cookie);
            baidu_upload(&agent, &cookie, dir, local, name, progress, canceled)
        }
        Platform::Webdav => dav_upload(&agent, &cookie, dir, local, name, progress, canceled),
        Platform::Aliyun => ali_upload(&agent, &cookie, dir, local, name, progress, canceled),
        Platform::Pan123 => {
            let token = p123_token(&cookie);
            p123_upload(&agent, &token, dir, local, name, progress, canceled)
        }
        Platform::Pan139 => c139_upload(&agent, &cookie, dir, local, name, progress, canceled),
        Platform::Xunlei => {
            let cred = xl_cred();
            xl_upload(&agent, &cred, dir, local, name, progress, canceled)
        }
        Platform::Lanzou => lz_upload(&agent, &cookie, dir, local, name, progress, canceled),
        Platform::Chengtong => ct_upload(&agent, &cookie, dir, local, name, progress, canceled),
        Platform::Guangya => gy_upload(&agent, &cookie, dir, local, name, progress, canceled),
        _ => Err(format!("{}暂不支持上传", p.label())),
    };
    map_drive_err(r)
}

// ----------------------------------------------------------------------------
// 对外统一接口
// ----------------------------------------------------------------------------
pub fn share_seg(url: &str) -> String {
    url.split("/s/")
        .nth(1)
        .map(|s| s.split(&['?', '#', '/'][..]).next().unwrap_or("").to_string())
        .unwrap_or_default()
}

/// 清理云端名称作为本地路径片段：替换 Windows 非法字符与路径分隔符，去掉末尾点 / 空格，规避保留设备名
pub fn sanitize_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        let bad = matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\') || (ch as u32) < 0x20;
        out.push(if bad { '_' } else { ch });
    }
    let mut r = out.trim().trim_end_matches(|c: char| c == '.' || c == ' ').to_string();
    if r.is_empty() || r == "." || r == ".." {
        r = "_".to_string();
    }
    let stem = r.split('.').next().unwrap_or("").to_ascii_uppercase();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1",
        "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem.as_str()) {
        r = format!("_{}", r);
    }
    r
}

/// 递归列出文件夹内全部文件：返回（「相对路径 / Entry」列表，读取失败的子目录说明列表）
/// 相对路径以 `/` 分隔并已清理非法字符；单个子目录读取失败不会丢弃其它已枚举到的文件
pub fn drive_walk_files(p: Platform, dir_id: &str, prefix: &str) -> (Vec<(String, Entry)>, Vec<String>) {
    let mut out = Vec::new();
    let mut errs = Vec::new();
    walk_collect(p, dir_id, prefix, 0, &mut out, &mut errs);
    (out, errs)
}

fn walk_collect(
    p: Platform,
    dir_id: &str,
    prefix: &str,
    depth: usize,
    out: &mut Vec<(String, Entry)>,
    errs: &mut Vec<String>,
) {
    if depth > 32 {
        errs.push(format!("「{}」目录层级超过 32 层，已跳过", prefix));
        return;
    }
    let entries = match drive_list(p, dir_id) {
        Ok(v) => v,
        Err(x) => {
            errs.push(format!("读取子目录「{}」失败：{}", prefix, x));
            return;
        }
    };
    for e in entries {
        let nm = sanitize_component(&e.name);
        let rel = if prefix.is_empty() { nm } else { format!("{}/{}", prefix, nm) };
        if e.is_dir {
            walk_collect(p, &e.id, &rel, depth + 1, out, errs);
        } else {
            out.push((rel, e));
        }
    }
}

/// 个人网盘列目录；`dir` 为空表示根目录
pub fn drive_list(p: Platform, dir: &str) -> Result<Vec<Entry>, String> {
    let agent = yunx::browser_agent();
    let cookie = cookie_of(p);
    if cookie.is_empty() {
        return Err(format!("{} 还没有登录，请先在账号页网页登录", p.label()));
    }
    let cookie = if p == Platform::Baidu { baidu_cookie_ready(&cookie) } else { cookie };
    map_drive_err(match p {
        Platform::Quark | Platform::Uc => qk_list(&agent, p, dir),
        Platform::Pan123 => p123_list(&agent, &p123_token(&cookie), dir),
        Platform::Baidu => baidu_list(&agent, &cookie, dir),
        Platform::Pan139 => c139_list(&agent, &cookie, dir),
        Platform::Pan115 => p115_list(&agent, &cookie, dir),
        Platform::Xunlei => xl_list(&agent, &xl_cred(), dir),
        Platform::Lanzou => lz_list(&agent, &cookie, dir),
        Platform::Aliyun => ali_list(&agent, &cookie, dir),
        Platform::Tianyi => ty_list(&agent, &cookie, dir),
        Platform::Chengtong => ct_list(&agent, &cookie, dir),
        Platform::Guangya => gy_list(&agent, &cookie, dir),
        Platform::Webdav => dav_list(&agent, &cookie, dir),
        _ => Err(format!("{} 暂不支持进入网盘", p.label())),
    })
}

/// 可按系统默认程序预览 / 观看的文件类型（按扩展名分类，返回类型名用于提示）
pub fn preview_kind(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.')?.1.trim().to_ascii_lowercase();
    let kind = match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "ico" | "tif" | "tiff" | "avif" | "heic"
        | "heif" => "图片",
        "mp4" | "m4v" | "mkv" | "mov" | "avi" | "wmv" | "flv" | "webm" | "ts" | "mpg" | "mpeg" | "3gp"
        | "rmvb" | "rm" | "m2ts" => "视频",
        "mp3" | "wav" | "flac" | "aac" | "m4a" | "ogg" | "wma" | "opus" | "ape" => "音频",
        "pdf" | "txt" | "md" | "markdown" | "log" | "json" | "xml" | "csv" | "tsv" | "html" | "htm"
        | "rtf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "epub" | "mobi" | "azw3" | "srt"
        | "ass" | "vtt" => "文档",
        _ => return None,
    };
    Some(kind)
}

/// 文件是否支持预览（图片 / 视频 / 音频 / 文档）
pub fn is_previewable(name: &str) -> bool {
    preview_kind(name).is_some()
}

/// 下载网盘文件到本地预览缓存（先写 `.part` 临时文件，完成后替换目标文件）
pub fn drive_preview_fetch(p: Platform, e: &Entry, dest: &std::path::Path) -> Result<u64, String> {
    let spec = drive_download(p, e)?;
    if let Some(par) = dest.parent() {
        std::fs::create_dir_all(par).map_err(|x| format!("无法创建预览缓存目录：{}", x))?;
    }
    let agent = crate::download::new_agent();
    let resp = crate::download::get_with(&agent, &spec.url, &spec.headers)
        .call()
        .map_err(|x| format!("下载预览失败：{}", x))?;
    let ct = resp.header("content-type").unwrap_or("").to_ascii_lowercase();
    let ext = dest.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
    if ct.contains("text/html") && ext != "html" && ext != "htm" {
        return Err("下载源返回了网页而不是文件（可能需要在浏览器打开或重新登录）".into());
    }
    let tmp = std::path::PathBuf::from(format!("{}.part", dest.display()));
    let _ = std::fs::remove_file(&tmp);
    let mut reader = resp.into_reader();
    let mut f = std::fs::File::create(&tmp).map_err(|x| format!("无法写入预览缓存：{}", x))?;
    let n = std::io::copy(&mut reader, &mut f).map_err(|x| {
        let _ = std::fs::remove_file(&tmp);
        format!("下载预览中断：{}", x)
    })?;
    use std::io::Write;
    let _ = f.flush();
    drop(f);
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(&tmp, dest).map_err(|x| {
        let _ = std::fs::remove_file(&tmp);
        format!("保存预览文件失败：{}", x)
    })?;
    Ok(n)
}

/// 个人网盘取下载直链（附带所需请求头）
pub fn drive_download(p: Platform, e: &Entry) -> Result<DlSpec, String> {
    let agent = yunx::browser_agent();
    let cookie = cookie_of(p);
    if cookie.is_empty() {
        return Err(format!("{} 还没有登录，请先在账号页网页登录", p.label()));
    }
    let cookie = if p == Platform::Baidu { baidu_cookie_ready(&cookie) } else { cookie };
    map_drive_err(match p {
        Platform::Quark | Platform::Uc => qk_dl(&agent, p, &e.id),
        Platform::Pan123 => p123_dl(&agent, &p123_token(&cookie), e),
        Platform::Baidu => baidu_dlink(&agent, &cookie, &e.token),
        Platform::Pan139 => c139_dl(&agent, &cookie, e),
        Platform::Pan115 => p115_dl(&agent, &cookie, e),
        Platform::Xunlei => xl_dl(&agent, &xl_cred(), e),
        Platform::Lanzou => Err("蓝奏云个人盘下载直链暂未接入（列目录/编辑可用），可在浏览器打开官网下载".into()),
        Platform::Aliyun => ali_dl(&agent, &cookie, e),
        Platform::Tianyi => ty_dl(&agent, &cookie, e),
        Platform::Chengtong => ct_dl(&agent, &cookie, e),
        Platform::Guangya => gy_dl(&agent, &cookie, e),
        Platform::Webdav => dav_dl(&cookie, e),
        _ => Err(format!("{} 暂不支持下载", p.label())),
    })
}

/// 移动网盘条目到另一个目录；`dest` 为空表示根目录
pub fn drive_move(p: Platform, entries: &[Entry], dest: &str) -> Result<(), String> {
    if entries.is_empty() {
        return Err("请先选择要移动的文件".into());
    }
    let agent = yunx::browser_agent();
    let cookie = cookie_of(p);
    if cookie.is_empty() {
        return Err(format!("{} 还没有登录，请先在账号页网页登录", p.label()));
    }
    let cookie = if p == Platform::Baidu { baidu_cookie_ready(&cookie) } else { cookie };
    map_drive_err(match p {
        Platform::Baidu => baidu_move(&agent, &cookie, entries, dest),
        Platform::Quark | Platform::Uc => qk_move(&agent, p, entries, dest),
        Platform::Aliyun => ali_move(&agent, &cookie, entries, dest),
        Platform::Tianyi => ty_batch(&agent, &cookie, "MOVE", if dest.is_empty() { "-11" } else { dest }, entries),
        Platform::Chengtong => ct_move(&agent, &cookie, entries, dest),
        Platform::Guangya => gy_move(&agent, &cookie, entries, dest),
        Platform::Webdav => dav_move(&agent, &cookie, entries, dest),
        _ => Err(format!("{} 暂未接入移动，可先在网页端操作", p.label())),
    })
}

/// 为自己的网盘条目创建分享链接（默认有效期 `period_days` 天）
pub fn drive_share(p: Platform, entries: &[Entry], period_days: u32) -> Result<ShareOut, String> {
    if entries.is_empty() {
        return Err("请先选择要分享的文件".into());
    }
    let agent = yunx::browser_agent();
    let cookie = cookie_of(p);
    if cookie.is_empty() {
        return Err(format!("{} 还没有登录，请先在账号页网页登录", p.label()));
    }
    let cookie = if p == Platform::Baidu { baidu_cookie_ready(&cookie) } else { cookie };
    map_drive_err(match p {
        Platform::Baidu => baidu_create_share(&agent, &cookie, entries, period_days),
        Platform::Quark | Platform::Uc => qk_create_share(&agent, p, entries, period_days),
        _ => Err(format!("{} 暂未接入创建分享，可先在网页端分享", p.label())),
    })
}

pub fn drive_mkdir(p: Platform, parent: &str, name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("文件夹名不能为空".into());
    }
    let agent = yunx::browser_agent();
    let cookie = cookie_of(p);
    if cookie.is_empty() {
        return Err(format!("{} 还没有登录，请先在账号页网页登录", p.label()));
    }
    let cookie = if p == Platform::Baidu { baidu_cookie_ready(&cookie) } else { cookie };
    map_drive_err(match p {
        Platform::Quark | Platform::Uc => qk_mkdir(&agent, p, parent, name.trim()),
        Platform::Pan123 => p123_mkdir(&agent, &p123_token(&cookie), parent, name.trim()),
        Platform::Baidu => baidu_mkdir(&agent, &cookie, parent, name.trim()),
        Platform::Pan139 => c139_mkdir(&agent, &cookie, parent, name.trim()),
        Platform::Pan115 => p115_mkdir(&agent, &cookie, parent, name.trim()),
        Platform::Xunlei => xl_mkdir(&agent, &xl_cred(), parent, name.trim()),
        Platform::Lanzou => lz_mkdir(&agent, &cookie, parent, name.trim()),
        Platform::Aliyun => ali_mkdir(&agent, &cookie, parent, name.trim()),
        Platform::Tianyi => ty_mkdir(&agent, &cookie, parent, name.trim()),
        Platform::Chengtong => ct_mkdir(&agent, &cookie, parent, name.trim()),
        Platform::Guangya => gy_mkdir(&agent, &cookie, parent, name.trim()),
        Platform::Webdav => dav_mkdir(&agent, &cookie, parent, name.trim()),
        _ => Err(format!("{} 暂不支持新建文件夹", p.label())),
    })
}

pub fn drive_rename(p: Platform, e: &Entry, new_name: &str) -> Result<(), String> {
    if new_name.trim().is_empty() {
        return Err("新名称不能为空".into());
    }
    let agent = yunx::browser_agent();
    let cookie = cookie_of(p);
    if cookie.is_empty() {
        return Err(format!("{} 还没有登录，请先在账号页网页登录", p.label()));
    }
    let cookie = if p == Platform::Baidu { baidu_cookie_ready(&cookie) } else { cookie };
    map_drive_err(match p {
        Platform::Quark | Platform::Uc => qk_rename(&agent, p, e, new_name.trim()),
        Platform::Pan123 => p123_rename(&agent, &p123_token(&cookie), e, new_name.trim()),
        Platform::Baidu => baidu_rename(&agent, &cookie, e, new_name.trim()),
        Platform::Pan139 => c139_rename(&agent, &cookie, e, new_name.trim()),
        Platform::Pan115 => p115_rename(&agent, &cookie, e, new_name.trim()),
        Platform::Xunlei => xl_rename(&agent, &xl_cred(), e, new_name.trim()),
        Platform::Lanzou => lz_rename(&agent, &cookie, e, new_name.trim()),
        Platform::Aliyun => ali_rename(&agent, &cookie, e, new_name.trim()),
        Platform::Tianyi => ty_rename(&agent, &cookie, e, new_name.trim()),
        Platform::Chengtong => ct_rename(&agent, &cookie, e, new_name.trim()),
        Platform::Guangya => gy_rename(&agent, &cookie, e, new_name.trim()),
        Platform::Webdav => dav_rename(&agent, &cookie, e, new_name.trim()),
        _ => Err(format!("{} 暂不支持重命名", p.label())),
    })
}

pub fn drive_delete(p: Platform, e: &Entry) -> Result<(), String> {
    let agent = yunx::browser_agent();
    let cookie = cookie_of(p);
    if cookie.is_empty() {
        return Err(format!("{} 还没有登录，请先在账号页网页登录", p.label()));
    }
    let cookie = if p == Platform::Baidu { baidu_cookie_ready(&cookie) } else { cookie };
    map_drive_err(match p {
        Platform::Quark | Platform::Uc => qk_delete(&agent, p, e),
        Platform::Pan123 => p123_delete(&agent, &p123_token(&cookie), e),
        Platform::Baidu => baidu_delete(&agent, &cookie, e),
        Platform::Pan139 => c139_delete(&agent, &cookie, e),
        Platform::Pan115 => p115_delete(&agent, &cookie, e),
        Platform::Xunlei => xl_delete(&agent, &xl_cred(), e),
        Platform::Lanzou => lz_delete(&agent, &cookie, e),
        Platform::Aliyun => ali_delete(&agent, &cookie, e),
        Platform::Tianyi => ty_batch(&agent, &cookie, "DELETE", "", std::slice::from_ref(e)),
        Platform::Chengtong => ct_delete(&agent, &cookie, e),
        Platform::Guangya => gy_delete(&agent, &cookie, e),
        Platform::Webdav => dav_delete(&agent, &cookie, e),
        _ => Err(format!("{} 暂不支持删除", p.label())),
    })
}

/// 解析分享链接
pub fn share_parse(p: Platform, text: &str) -> Result<(ShareCtx, Vec<Entry>), String> {
    let parsed = yunx::detect(text);
    let agent = yunx::browser_agent();
    map_drive_err(match p {
        Platform::Quark | Platform::Uc => qk_share_parse(&agent, p, text, &parsed),
        Platform::Pan123 => p123_share_parse(&agent, &parsed),
        Platform::Baidu => baidu_share_parse(&agent, &parsed),
        Platform::Pan115 => p115_share_parse(&agent, &parsed),
        Platform::Xunlei => xl_share_parse(&agent, &parsed),
        Platform::Aliyun => ali_share_parse(&agent, &parsed),
        Platform::Pan139 => c139_share_parse(&agent, &parsed),
        Platform::Lanzou => lz_share_parse(&agent, &parsed),
        Platform::Guangya => gy_share_parse(&agent, &parsed),
        Platform::Tianyi => ty_share_parse(&agent, &parsed),
        Platform::Chengtong => ct_share_parse(&agent, &parsed),
        other => Err(format!("{} 分享解析暂未接入（WebDAV 无公开分享链接）", other.label())),
    })
}

/// 浏览分享子目录（可更新 ctx 里的 uk/share_id 等信息）
pub fn share_list(ctx: &mut ShareCtx, dir: &str) -> Result<Vec<Entry>, String> {
    let agent = yunx::browser_agent();
    map_drive_err(match ctx.platform {
        Platform::Quark | Platform::Uc => qk_share_list(&agent, ctx, dir),
        Platform::Pan123 => p123_share_list(&agent, ctx, dir),
        Platform::Baidu => baidu_share_list(&agent, ctx, dir),
        Platform::Pan115 => {
            let cookie = p115_cookie();
            p115_share_list(&agent, ctx, dir, &cookie)
        }
        Platform::Xunlei => xl_share_list(&agent, ctx, dir),
        Platform::Aliyun => ali_share_list(&agent, ctx, dir),
        Platform::Pan139 => c139_share_list(&agent, ctx, dir),
        Platform::Lanzou => lz_share_list(&agent, ctx, dir),
        Platform::Guangya => gy_share_list(&agent, ctx, dir),
        Platform::Tianyi => ty_share_list(&agent, ctx, dir),
        Platform::Chengtong => ct_share_list(&agent, ctx, dir),
        other => Err(format!("{} 分享目录浏览暂未接入", other.label())),
    })
}

/// 取分享内文件的下载直链
pub fn share_download(ctx: &ShareCtx, e: &Entry) -> Result<DlSpec, String> {
    let agent = yunx::browser_agent();
    map_drive_err(match ctx.platform {
        Platform::Quark | Platform::Uc => qk_share_dl(&agent, ctx, e),
        Platform::Pan123 => p123_share_dl(&agent, ctx, e),
        Platform::Baidu => baidu_share_dl(&agent, ctx, e),
        Platform::Pan115 => p115_share_dl(&agent, ctx, e),
        Platform::Xunlei => xl_share_dl(&agent, ctx, e),
        Platform::Aliyun => ali_share_dl(&agent, ctx, e),
        Platform::Pan139 => c139_share_dl(&agent, ctx, e),
        Platform::Lanzou => lz_share_dl(&agent, ctx, e),
        Platform::Guangya => gy_share_dl(&agent, ctx, e),
        Platform::Tianyi => ty_share_dl(&agent, ctx, e),
        Platform::Chengtong => ct_share_dl(&agent, ctx, e),
        other => Err(format!("{} 分享下载暂未接入", other.label())),
    })
}

/// 转存分享条目到自己网盘（`to_dir` 为空表示根目录）
pub fn share_save(ctx: &ShareCtx, entries: &[Entry], to_dir: &str) -> Result<(), String> {
    if entries.is_empty() {
        return Err("请先选择要转存的条目".into());
    }
    let agent = yunx::browser_agent();
    map_drive_err(match ctx.platform {
        Platform::Quark | Platform::Uc => qk_share_save(&agent, ctx, entries, to_dir),
        Platform::Pan123 => p123_share_save(&agent, ctx, entries, to_dir),
        Platform::Baidu => baidu_share_save(&agent, ctx, entries, to_dir),
        Platform::Pan115 => p115_share_save(&agent, ctx, entries, to_dir),
        Platform::Xunlei => xl_share_save(&agent, ctx, entries, to_dir),
        Platform::Aliyun => ali_share_save(ctx, entries, to_dir),
        other => Err(format!("{} 转存暂未接入", other.label())),
    })
}


// ----------------------------------------------------------------------------
// 剩余平台分享解析：移动云盘 139 / 蓝奏云 / 光鸭云盘 / 天翼云盘 / 城通网盘
// ----------------------------------------------------------------------------
use aes::Aes128;
use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use ring::rand::SecureRandom;

fn origin_of(url: &str) -> String {
    if let Some((scheme, rest)) = url.split_once("://") {
        let host = rest.split('/').next().unwrap_or("");
        if !host.is_empty() {
            return format!("{}://{}", scheme, host);
        }
    }
    String::new()
}

fn last_path_seg(url: &str) -> String {
    let clean = url.split(&['?', '#'][..]).next().unwrap_or(url);
    clean.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string()
}

fn compact14_time(s: &str) -> i64 {
    let t = s.trim();
    if t.len() >= 14 && t.as_bytes()[..14].iter().all(|c| c.is_ascii_digit()) {
        let y = t[0..4].parse::<i64>().unwrap_or(0);
        let mo = t[4..6].parse::<i64>().unwrap_or(0);
        let d = t[6..8].parse::<i64>().unwrap_or(0);
        let h = t[8..10].parse::<i64>().unwrap_or(0);
        let mi = t[10..12].parse::<i64>().unwrap_or(0);
        let se = t[12..14].parse::<i64>().unwrap_or(0);
        if y >= 1970 && (1..=12).contains(&mo) && (1..=31).contains(&d) {
            return days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se - 8 * 3600;
        }
    }
    parse_time_str(t)
}

// -------------------------- 移动云盘 139 分享（AES-128-CBC） --------------------------
const C139_SHARE_BASE: &str = "https://share-kd-njs.yun.139.com";

fn yun139_share_encrypt(plain: &[u8]) -> Result<String, String> {
    let key = b"PVGDwmcvfs1uV3d1";
    let mut iv = [0u8; 16];
    ring::rand::SystemRandom::new()
        .fill(&mut iv)
        .map_err(|_| "移动云盘分享：生成随机 IV 失败".to_string())?;
    let mut buf = plain.to_vec();
    let n = buf.len();
    buf.resize(n + 16, 0);
    let key_arr = aes::cipher::generic_array::GenericArray::clone_from_slice(key);
    let iv_arr = aes::cipher::generic_array::GenericArray::clone_from_slice(&iv);
    let ct = cbc::Encryptor::<Aes128>::new(&key_arr, &iv_arr)
        .encrypt_padded_mut::<Pkcs7>(&mut buf, n)
        .map_err(|_| "移动云盘分享：加密失败".to_string())?;
    let mut out = iv.to_vec();
    out.extend_from_slice(ct);
    Ok(b64_encode(&out))
}

fn yun139_share_decrypt(b64: &str) -> Result<Vec<u8>, String> {
    let key = b"PVGDwmcvfs1uV3d1";
    let raw = b64_decode(b64.trim()).ok_or_else(|| "移动云盘分享：响应不是有效 Base64".to_string())?;
    if raw.len() < 32 {
        return Err("移动云盘分享：响应数据过短".into());
    }
    let iv_arr = aes::cipher::generic_array::GenericArray::clone_from_slice(&raw[..16]);
    let key_arr = aes::cipher::generic_array::GenericArray::clone_from_slice(key);
    let mut buf = raw[16..].to_vec();
    let n = cbc::Decryptor::<Aes128>::new(&key_arr, &iv_arr)
        .decrypt_padded_mut::<Pkcs7>(&mut buf)
        .map_err(|_| "移动云盘分享：响应解密失败（可能登录态无效或接口有变）".to_string())?
        .len();
    buf.truncate(n);
    Ok(buf)
}

fn c139_share_link_id(url: &str) -> String {
    let pats = [
        r"(?i)#/w/(?:group/)?i/([A-Za-z0-9_-]{4,})",
        r"(?i)#/m/i\?([A-Za-z0-9_-]{4,})",
        r"(?i)/w/i/([A-Za-z0-9_-]{4,})",
        r"(?i)[?&](?:linkID|linkId|id)=([A-Za-z0-9_-]{4,})",
    ];
    for pat in pats {
        if let Ok(re) = regex::Regex::new(pat) {
            if let Some(c) = re.captures(url) {
                return c[1].split(&['?', '#', '&', '/'][..]).next().unwrap_or("").to_string();
            }
        }
    }
    let seg = last_path_seg(url);
    seg.split('@').next().unwrap_or("").to_string()
}

fn c139_share_post(agent: &ureq::Agent, path: &str, payload: &Value, cookie: &str) -> Result<Value, String> {
    let raw_auth = c139_auth(cookie);
    if raw_auth.is_empty() {
        return Err("移动云盘分享解析需要登录：请到「账号」页登录移动云盘账号后重试".into());
    }
    let auth = if raw_auth.to_lowercase().starts_with("basic ") {
        raw_auth.clone()
    } else {
        format!("Basic {}", raw_auth)
    };
    let body = yun139_share_encrypt(payload.to_string().as_bytes())?;
    let h = vec![
        hdr("User-Agent", "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0"),
        hdr("Accept", "application/json, text/plain, */*"),
        hdr("Content-Type", "application/json;charset=UTF-8"),
        hdr("Authorization", &auth),
        hdr("X-Deviceinfo", "||9|12.27.0|firefox|140.0|12b780037221ab547c682223327dc9cd||linux unknow|1920X526|zh-CN|||"),
        hdr("hcy-cool-flag", "1"),
        hdr("CMS-DEVICE", "default"),
        hdr("x-m4c-caller", "PC"),
        hdr("X-Yun-Api-Version", "v1"),
        hdr("Origin", "https://yun.139.com"),
        hdr("Referer", "https://yun.139.com/"),
    ];
    let (st, txt) = http_raw_any(agent, "POST", &format!("{}{}", C139_SHARE_BASE, path), &h, Some(&body))?;
    if st != 200 {
        return Err(format!("移动云盘分享请求失败：{}", netdisk_http_error(st, &txt)));
    }
    let plain = yun139_share_decrypt(&txt)?;
    if plain.starts_with(&[0x1f, 0x8b]) {
        return Err("移动云盘分享响应为压缩格式，暂无法解压".into());
    }
    let v: Value = serde_json::from_slice(&plain)
        .map_err(|_| "移动云盘分享响应异常：服务返回内容无法解析，请稍后重试".to_string())?;
    let code = val_str(&v, &["code"]);
    let ok = v.get("success").and_then(|x| x.as_bool()).unwrap_or(true);
    if !ok || (!code.is_empty() && code != "0000" && code != "0" && code != "200") {
        let msg = val_str(&v, &["message", "msg", "desc"]);
        return Err(format!("移动云盘分享失败：{}{}", if msg.is_empty() { "请求被拒绝" } else { &msg }, if code.is_empty() { String::new() } else { format!("（code={}）", code) }));
    }
    Ok(v)
}

fn c139_share_list_dir(agent: &ureq::Agent, ctx: &ShareCtx, dir: &str) -> Result<Vec<Entry>, String> {
    let cookie = cookie_of(Platform::Pan139);
    let auth = c139_auth(&cookie);
    let account = c139_account_of(&auth);
    let pca = if dir.is_empty() { "root" } else { dir };
    let mut req = json!({
        "getOutLinkInfoReq": {
            "account": account,
            "linkID": ctx.pwd_id,
            "pCaID": pca,
        }
    });
    if !ctx.passcode.is_empty() {
        req["getOutLinkInfoReq"]["passwd"] = json!(ctx.passcode);
        req["getOutLinkInfoReq"]["pwd"] = json!(ctx.passcode);
    }
    let v = c139_share_post(agent, "/yun-share/richlifeApp/devapp/IOutLink/getOutLinkInfoV6", &req, &cookie)?;
    let data = v.get("data").cloned().unwrap_or(Value::Null);
    let mut out = Vec::new();
    for it in data.get("caLst").and_then(|x| x.as_array()).into_iter().flatten() {
        let id = val_str(it, &["caID", "caId", "id"]);
        if id.is_empty() {
            continue;
        }
        out.push(Entry {
            id,
            parent: pca.to_string(),
            name: val_str(it, &["caName", "name"]),
            size: 0,
            is_dir: true,
            token: String::new(),
            mtime: compact14_time(&val_str(it, &["udTime", "updateTime", "utime"])),
        });
    }
    for it in data.get("coLst").and_then(|x| x.as_array()).into_iter().flatten() {
        let id = val_str(it, &["coID", "coId", "id"]);
        if id.is_empty() {
            continue;
        }
        out.push(Entry {
            id,
            parent: pca.to_string(),
            name: val_str(it, &["coName", "name"]),
            size: val_u64(it, &["coSize", "size"]),
            is_dir: false,
            token: String::new(),
            mtime: compact14_time(&val_str(it, &["udTime", "updateTime", "utime"])),
        });
    }
    Ok(out)
}

fn c139_share_parse(agent: &ureq::Agent, parsed: &yunx::Parsed) -> Result<(ShareCtx, Vec<Entry>), String> {
    let link_id = c139_share_link_id(&parsed.url);
    if link_id.is_empty() {
        return Err("未识别到移动云盘分享 ID，请粘贴完整分享链接".into());
    }
    let mut ctx = ShareCtx {
        platform: Platform::Pan139,
        url: parsed.url.clone(),
        pwd_id: link_id,
        passcode: parsed.passcode.clone(),
        stoken: String::new(),
        extra: String::new(),
    };
    let list = c139_share_list_dir(agent, &ctx, "")?;
    ctx.stoken = "ok".into();
    Ok((ctx, list))
}

fn c139_share_list(agent: &ureq::Agent, ctx: &mut ShareCtx, dir: &str) -> Result<Vec<Entry>, String> {
    c139_share_list_dir(agent, ctx, dir)
}

fn c139_share_dl(agent: &ureq::Agent, ctx: &ShareCtx, e: &Entry) -> Result<DlSpec, String> {
    let cookie = cookie_of(Platform::Pan139);
    let auth = c139_auth(&cookie);
    let account = c139_account_of(&auth);
    let req = json!({
        "getContentInfoFromOutLinkReq": {
            "contentId": e.id,
            "linkID": ctx.pwd_id,
            "account": account,
        }
    });
    let v = c139_share_post(agent, "/yun-share/richlifeApp/devapp/IOutLink/getContentInfoFromOutLink", &req, &cookie)?;
    let info = v.pointer("/data/contentInfo").cloned().unwrap_or(Value::Null);
    let url = val_str(&info, &["cdnDownLoadUrl", "downloadURL", "downloadUrl", "presentURL"]);
    if url.is_empty() {
        return Err("移动云盘分享未返回下载链接".into());
    }
    Ok(DlSpec {
        url,
        headers: vec![
            hdr("User-Agent", UA_WIN),
            hdr("Referer", "https://yun.139.com/"),
            hdr("Cookie", &cookie),
        ],
    })
}

// -------------------------- 蓝奏云分享 --------------------------
fn lz_html_comment_clean(html: &str) -> String {
    let re = regex::Regex::new(r"(?s)<!--.*?-->|//[^\r\n]*|/\*.*?\*/").unwrap();
    re.replace_all(html, "").to_string()
}

fn lz_share_get(agent: &ureq::Agent, url: &str, referer: &str) -> Result<String, String> {
    let mut headers = vec![hdr("User-Agent", LZ_WEB_UA), hdr("Referer", referer), hdr("Accept", "text/html,application/xhtml+xml")];
    let (_, mut txt) = http_raw_any(agent, "GET", url, &headers, None)?;
    if let Ok(re) = regex::Regex::new(r"arg1='([0-9A-Fa-f]{40})'") {
        if let Some(c) = re.captures(&txt) {
            let ck = lz_acw_sc_v2(&c[1]);
            if !ck.is_empty() {
                headers.push(hdr("Cookie", &format!("acw_sc__v2={}", ck)));
                let (_, t2) = http_raw_any(agent, "GET", url, &headers, None)?;
                txt = t2;
            }
        }
    }
    Ok(lz_html_comment_clean(&txt))
}

fn lz_html_json_map(html: &str) -> Result<std::collections::HashMap<String, String>, String> {
    let start_re = regex::Regex::new(r"(?s)data\s*:\s*\{").unwrap();
    let m = start_re.find(html).ok_or_else(|| "蓝奏云页面未找到 data 参数".to_string())?;
    let bytes = html.as_bytes();
    let mut i = m.end() - 1;
    let mut depth = 0i32;
    let mut end = None;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(i + 1);
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let end = end.ok_or_else(|| "蓝奏云页面 data 参数不完整".to_string())?;
    let body = &html[m.end()..end - 1];
    let kv = regex::Regex::new(r#"'([^']+)'\s*:\s*(?:'([^']*)'|"([^"]*)"|([^,}\s]+))"#).unwrap();
    let mut map = std::collections::HashMap::new();
    for cap in kv.captures_iter(body) {
        let k = cap[1].to_string();
        let raw_val = cap.get(2).or_else(|| cap.get(3)).or_else(|| cap.get(4)).map(|x| x.as_str().to_string()).unwrap_or_default();
        if cap.get(2).is_some() || cap.get(3).is_some() {
            map.insert(k, raw_val);
        } else if raw_val.chars().all(|c| c.is_ascii_digit()) {
            map.insert(k, raw_val);
        } else {
            let var_re = regex::Regex::new(&format!(r#"(?s)var\s+{}\s*=\s*(?:'([^']*)'|"([^"]*)"|([^;\s]+))\s*;"#, regex::escape(&raw_val))).unwrap();
            let mut got = String::new();
            for c in var_re.captures_iter(html) {
                for idx in [1usize, 2, 3] {
                    if let Some(x) = c.get(idx) {
                        if !x.as_str().is_empty() {
                            got = x.as_str().to_string();
                        }
                    }
                }
            }
            map.insert(k, got);
        }
    }
    Ok(map)
}

fn lz_find_js_fn(html: &str, name: &str) -> Option<String> {
    let re = regex::Regex::new(&format!(r"(?is)function\s+{}[^{{]*\{{", regex::escape(name))).ok()?;
    let m = re.find(html)?;
    let bytes = html.as_bytes();
    let mut depth = 0i32;
    let mut i = m.end() - 1;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(html[m.start()..=i].to_string());
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn lz_ajax_url(data: &str, base: &str) -> String {
    let re = regex::Regex::new(r#"(?i)((?:https?://[^'"\x60\s]+)?/ajax(?:m|files?)\.php\?(?:[^'"\x60\s#]*&)?file=(\d+)\b(?:&[^'"\x60\s#]*)?)"#).unwrap();
    if let Some(c) = re.captures(data) {
        let p = &c[1];
        if p.to_lowercase().starts_with("http") {
            return p.to_string();
        }
        return format!("{}{}", base.trim_end_matches('/'), p);
    }
    let id_re = regex::Regex::new(r#"(?i)\b(?:f_id|fid)\s*=\s*['"]?(\d+)['"]?\s*;"#).unwrap();
    if let Some(c) = id_re.captures(data) {
        return format!("{}/ajaxm.php?file={}", base.trim_end_matches('/'), &c[1]);
    }
    format!("{}/ajaxm.php", base.trim_end_matches('/'))
}

fn lz_form_from_map(map: &std::collections::HashMap<String, String>) -> String {
    map.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&")
}

fn lz_share_file_link(agent: &ureq::Agent, base: &str, share_id: &str, pwd: &str, page: &str) -> Result<(String, String), String> {
    let mut param;
    let ajax_src;
    if page.contains("pwdload") || page.contains("passwddiv") {
        let f = lz_find_js_fn(page, "down_p").ok_or_else(|| "蓝奏云分享需要提取码，但未找到密码校验逻辑".to_string())?;
        param = lz_html_json_map(&f)?;
        param.insert("p".into(), pwd.to_string());
        ajax_src = f;
    } else {
        let iframe_re = regex::Regex::new(r#"(?is)<iframe[^>]*src=["']([^"']+)["']"#).unwrap();
        let src = iframe_re.captures(page).map(|c| c[1].to_string()).ok_or_else(|| "蓝奏云文件页未找到下载框架".to_string())?;
        let iframe_url = if src.to_lowercase().starts_with("http") { src } else { format!("{}/{}", base.trim_end_matches('/'), src.trim_start_matches('/')) };
        let next = lz_share_get(agent, &iframe_url, &format!("{}/{}", base, share_id))?;
        param = lz_html_json_map(&next)?;
        ajax_src = next;
    }
    let ajax = lz_ajax_url(&ajax_src, base);
    let form = lz_form_from_map(&param);
    let referer = format!("{}/{}", base.trim_end_matches('/'), share_id);
    let headers = vec![
        hdr("User-Agent", LZ_WEB_UA),
        hdr("Referer", &referer),
        hdr("Origin", base),
        hdr("Accept", "application/json, text/javascript, */*; q=0.01"),
        hdr("X-Requested-With", "XMLHttpRequest"),
        hdr("Content-Type", "application/x-www-form-urlencoded; charset=UTF-8"),
    ];
    let (st, txt) = http_raw_any(agent, "POST", &ajax, &headers, Some(&form))?;
    if st != 200 {
        return Err(format!("蓝奏云下载参数请求失败（HTTP {}）", st));
    }
    let v: Value = serde_json::from_str(&txt).map_err(|_| "蓝奏云下载参数返回异常".to_string())?;
    let zt = v.get("zt").and_then(|x| x.as_i64()).unwrap_or(1);
    let dom = val_str(&v, &["dom"]);
    let rel = val_str(&v, &["url"]);
    if zt != 1 || dom.is_empty() || rel.is_empty() {
        let msg = val_str(&v, &["inf", "msg"]);
        return Err(format!("蓝奏云解析失败：{}", if msg.is_empty() { "提取码错误或分享已失效".into() } else { msg }));
    }
    let name = val_str(&v, &["inf"]);
    let url = if rel.to_lowercase().starts_with("http") {
        rel
    } else {
        format!("{}/file/{}", dom.trim_end_matches('/'), rel.trim_start_matches('/'))
    };
    Ok((name, url))
}

fn lz_parse_size(s: &str) -> u64 {
    let re = regex::Regex::new(r"(?i)([0-9.]+)\s*([bkmg]*)").unwrap();
    let Some(c) = re.captures(s) else { return 0 };
    let n: f64 = c[1].parse().unwrap_or(0.0);
    match c[2].to_lowercase().as_str() {
        "k" | "kb" => (n * 1024.0) as u64,
        "m" | "mb" => (n * 1024.0 * 1024.0) as u64,
        "g" | "gb" => (n * 1024.0 * 1024.0 * 1024.0) as u64,
        _ => n as u64,
    }
}

fn lz_parse_mtime(s: &str) -> i64 {
    let t = s.trim();
    if let Ok(n) = t.parse::<i64>() {
        return norm_unix_ts(n);
    }
    let now = now_secs() as i64;
    let re = regex::Regex::new(r"(\d+)\s*(秒|分钟|小时|天)前").unwrap();
    if let Some(c) = re.captures(t) {
        let n: i64 = c[1].parse().unwrap_or(0);
        return match &c[2] {
            "秒" => now - n,
            "分钟" => now - n * 60,
            "小时" => now - n * 3600,
            "天" => now - n * 86400,
            _ => now,
        };
    }
    if t.contains("昨天") { return now - 86400; }
    if t.contains("前天") { return now - 2 * 86400; }
    parse_time_str(t)
}

fn lz_share_page_entries(agent: &ureq::Agent, base: &str, share_id: &str, pwd: &str) -> Result<Vec<Entry>, String> {
    let url = format!("{}/{}", base.trim_end_matches('/'), share_id);
    let page = lz_share_get(agent, &url, base)?;
    if page.contains("取消分享") || page.contains("文件不存在") {
        return Err("蓝奏云分享已取消或文件不存在".into());
    }
    let is_file = page.contains("class=\"fileinfo\"") || page.contains("id=\"file\"") || page.contains("文件描述");
    if is_file {
        let title_re = regex::Regex::new(r"(?is)<title>(.+?)\s*-\s*蓝奏云</title>").unwrap();
        let name_re = regex::Regex::new(r#"(?is)<title>(.+?)\s*-\s*蓝奏云</title>|id="filenajax">(.+?)</div>|var\s+filename\s*=\s*['"](.+?)['"]"#).unwrap();
        let mut name = name_re.captures(&page).and_then(|c| c.get(1).or_else(|| c.get(2)).or_else(|| c.get(3)).map(|m| m.as_str().to_string())).unwrap_or_default();
        if name.is_empty() {
            name = title_re.captures(&page).map(|c| c[1].to_string()).unwrap_or_else(|| share_id.to_string());
        }
        let name = name.replace("&amp;", "&").trim().to_string();
        let size_re = regex::Regex::new(r"(?i)大小\W*([0-9.]+\s*[bkmg]+)").unwrap();
        let size_s = size_re.captures(&page).map(|c| c[1].to_string()).unwrap_or_default();
        let size = lz_parse_size(&size_s);
        let time_re = regex::Regex::new(r"\d+\s*[秒天分小][钟时]?前|[昨前]天|\d{4}-\d{2}-\d{2}").unwrap();
        let mtime = time_re.find(&page).map(|m| lz_parse_mtime(m.as_str())).unwrap_or(0);
        return Ok(vec![Entry {
            id: share_id.to_string(),
            parent: String::new(),
            name,
            size,
            is_dir: false,
            token: String::new(),
            mtime,
        }]);
    }
    // 文件夹页
    let mut out = Vec::new();
    let folder_re = regex::Regex::new(r#"(?i)(?:folderlink|mbxfolder).+href="/(.+?)"(?:.+filename")?>(.+?)<"#).unwrap();
    for c in folder_re.captures_iter(&page) {
        let id = c[1].trim_matches('/').to_string();
        if id.is_empty() { continue; }
        out.push(Entry {
            id,
            parent: String::new(),
            name: c[2].trim().to_string(),
            size: 0,
            is_dir: true,
            token: "folder".into(),
            mtime: 0,
        });
    }
    let mut form = lz_html_json_map(&page).unwrap_or_default();
    form.insert("pwd".into(), pwd.to_string());
    let headers = vec![
        hdr("User-Agent", LZ_WEB_UA),
        hdr("Referer", &url),
        hdr("Origin", base),
        hdr("Accept", "application/json, text/javascript, */*; q=0.01"),
        hdr("X-Requested-With", "XMLHttpRequest"),
        hdr("Content-Type", "application/x-www-form-urlencoded; charset=UTF-8"),
    ];
    for pg in 1..=60 {
        form.insert("pg".into(), pg.to_string());
        let body = lz_form_from_map(&form);
        let (st, txt) = http_raw_any(agent, "POST", &format!("{}/filemoreajax.php", base.trim_end_matches('/')), &headers, Some(&body))?;
        if st != 200 {
            break;
        }
        let Ok(v) = serde_json::from_str::<Value>(&txt) else { break };
        let arr = v.get("text").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        if arr.is_empty() {
            if pg == 1 {
                if let Some(msg) = v.get("inf").and_then(|x| x.as_str()) {
                    if !msg.is_empty() && out.is_empty() {
                        return Err(format!("蓝奏云分享解析失败：{}", msg));
                    }
                }
            }
            break;
        }
        for it in &arr {
            let id = val_str(it, &["id"]);
            if id.is_empty() { continue; }
            out.push(Entry {
                id,
                parent: share_id.to_string(),
                name: val_str(it, &["name_all", "name"]),
                size: lz_parse_size(&val_str(it, &["size"])),
                is_dir: false,
                token: String::new(),
                mtime: lz_parse_mtime(&val_str(it, &["time"])),
            });
        }
    }
    Ok(out)
}

fn lz_share_parse(agent: &ureq::Agent, parsed: &yunx::Parsed) -> Result<(ShareCtx, Vec<Entry>), String> {
    let base = origin_of(&parsed.url);
    if base.is_empty() {
        return Err("蓝奏云链接格式无效".into());
    }
    let mut seg = last_path_seg(&parsed.url);
    if let Some(x) = parsed.url.split("/s/").nth(1) {
        seg = x.split(&['?', '#', '/'][..]).next().unwrap_or("").to_string();
    }
    if seg.is_empty() {
        return Err("未识别到蓝奏云分享 ID".into());
    }
    let list = lz_share_page_entries(agent, &base, &seg, &parsed.passcode)?;
    let ctx = ShareCtx {
        platform: Platform::Lanzou,
        url: parsed.url.clone(),
        pwd_id: seg,
        passcode: parsed.passcode.clone(),
        stoken: base,
        extra: String::new(),
    };
    Ok((ctx, list))
}

fn lz_share_list(agent: &ureq::Agent, ctx: &mut ShareCtx, dir: &str) -> Result<Vec<Entry>, String> {
    let id = if dir.is_empty() { ctx.pwd_id.clone() } else { dir.to_string() };
    let mut list = lz_share_page_entries(agent, &ctx.stoken, &id, &ctx.passcode)?;
    for e in &mut list {
        if e.parent.is_empty() {
            e.parent = id.clone();
        }
    }
    Ok(list)
}

fn lz_share_dl(agent: &ureq::Agent, ctx: &ShareCtx, e: &Entry) -> Result<DlSpec, String> {
    let base = ctx.stoken.clone();
    let url = format!("{}/{}", base.trim_end_matches('/'), e.id);
    let page = lz_share_get(agent, &url, &base)?;
    if page.contains("取消分享") || page.contains("文件不存在") {
        return Err("蓝奏云分享已取消或文件不存在".into());
    }
    let (_, dl) = lz_share_file_link(agent, &base, &e.id, &ctx.passcode, &page)?;
    Ok(DlSpec {
        url: dl,
        headers: vec![hdr("User-Agent", LZ_WEB_UA), hdr("Referer", &url)],
    })
}

// -------------------------- 光鸭云盘分享 --------------------------
fn gy_share_post(agent: &ureq::Agent, path: &str, body: &Value) -> Result<Value, String> {
    let cookie = cookie_of(Platform::Guangya);
    let cred = gy_parse(&cookie);
    let h = gy_account_headers(&cred, false);
    let url = format!("https://api.guangyapan.com{}", path);
    let (st, txt) = http_raw_any(agent, "POST", &url, &h, Some(&body.to_string()))?;
    if st != 200 {
        return Err(format!("光鸭云盘请求失败（HTTP {}）：{}", st, txt.chars().take(140).collect::<String>()));
    }
    let v: Value = serde_json::from_str(&txt).map_err(|_| format!("光鸭云盘返回异常：{}", txt.chars().take(140).collect::<String>()))?;
    let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(0);
    if code != 0 && code != 200 {
        let msg = val_str(&v, &["msg", "message", "error"]);
        return Err(format!("光鸭云盘分享失败：{}{}", if msg.is_empty() { "请求被拒绝" } else { &msg }, format!("（code={}）", code)));
    }
    Ok(v)
}

fn gy_share_id(url: &str) -> String {
    // 严格按原版：只认 /s/<shareId> 或明确的 shareId 查询参数，不再拿路径末尾字符兜底
    for pat in [
        r"(?i)guangyapan\.com/s/([A-Za-z0-9_-]+)",
        r"(?i)[?&](?:shareId|share_id)=([A-Za-z0-9_-]+)",
    ] {
        if let Ok(re) = regex::Regex::new(pat) {
            if let Some(c) = re.captures(url) {
                return c[1].to_string();
            }
        }
    }
    String::new()
}

fn gy_share_parse(agent: &ureq::Agent, parsed: &yunx::Parsed) -> Result<(ShareCtx, Vec<Entry>), String> {
    let share_id = gy_share_id(&parsed.url);
    if share_id.is_empty() {
        return Err("未识别到光鸭云盘分享 ID，请粘贴完整分享链接".into());
    }
    let summary = gy_share_post(agent, "/userres/v1/get_share_summary", &json!({"shareId": share_id.as_str()}))?;
    let need_code = summary.pointer("/data/needCode").and_then(|x| x.as_bool()).unwrap_or(false);
    if need_code && parsed.passcode.is_empty() {
        return Err("该光鸭云盘分享需要提取码，请把提取码一起粘贴".into());
    }
    let mut body = json!({"shareId": share_id.as_str()});
    if need_code || !parsed.passcode.is_empty() {
        body["code"] = json!(parsed.passcode.as_str());
    }
    let tok_v = gy_share_post(agent, "/userres/v1/get_share_access_token", &body)
        .map_err(|e| if e.contains("209") || e.contains("verifying") { "光鸭云盘分享审核中，暂时无法解析".to_string() } else { e })?;
    let token = tok_v.pointer("/data/accessToken").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if token.is_empty() {
        return Err("光鸭云盘分享未返回访问令牌（提取码错误或分享已失效）".into());
    }
    let mut ctx = ShareCtx {
        platform: Platform::Guangya,
        url: parsed.url.clone(),
        pwd_id: share_id,
        passcode: parsed.passcode.clone(),
        stoken: token,
        extra: String::new(),
    };
    let list = gy_share_list(agent, &mut ctx, "")?;
    Ok((ctx, list))
}

fn gy_share_list(agent: &ureq::Agent, ctx: &mut ShareCtx, dir: &str) -> Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    let mut seen = std::collections::HashSet::new();
    for _ in 0..40 {
        let mut body = json!({
            "pageSize": 100,
            "accessToken": ctx.stoken,
            "orderBy": 0,
            "sortType": 0,
            "parentId": dir,
        });
        if let Some(c) = &cursor {
            body["cursor"] = json!(c);
        }
        let v = gy_share_post(agent, "/userres/v1/get_share_page_files_list", &body)?;
        let data = v.get("data").cloned().unwrap_or(Value::Null);
        let arr = data.get("list").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        if arr.is_empty() { break; }
        for it in &arr {
            let id = val_str(it, &["fileId", "file_id", "id"]);
            if id.is_empty() || !seen.insert(id.clone()) { continue; }
            let is_dir = it.get("resType").and_then(|x| x.as_i64()).unwrap_or(0) == 2
                || it.get("isDir").and_then(|x| x.as_bool()).unwrap_or(false)
                || it.get("isFolder").and_then(|x| x.as_bool()).unwrap_or(false);
            out.push(Entry {
                id,
                parent: dir.to_string(),
                name: val_str(it, &["fileName", "file_name", "name"]),
                size: val_u64(it, &["fileSize", "file_size", "size"]),
                is_dir,
                token: String::new(),
                mtime: entry_mtime(it, &["utime", "updateTime", "updatedAt", "mtime", "ctime", "createTime"]),
            });
        }
        let more = data.get("hasMore").and_then(|x| x.as_bool()).unwrap_or(false);
        let next = val_str(&data, &["cursor", "nextCursor"]);
        if !more || next.is_empty() {
            break;
        }
        if cursor.as_deref() == Some(next.as_str()) {
            break;
        }
        cursor = Some(next);
    }
    Ok(out)
}

fn gy_share_dl(agent: &ureq::Agent, ctx: &ShareCtx, e: &Entry) -> Result<DlSpec, String> {
    let mut body = json!({"fileId": e.id, "accessToken": ctx.stoken});
    if !ctx.pwd_id.is_empty() {
        body["shareId"] = json!(ctx.pwd_id);
        body["orderId"] = json!("");
    }
    let v = gy_share_post(agent, "/userres/v1/get_share_download_url", &body)?;
    let data = v.get("data").cloned().unwrap_or(Value::Null);
    let url = val_str(&data, &["downloadUrl", "download_url", "url"]);
    if url.is_empty() {
        return Err("光鸭云盘分享未返回下载链接（可能需要登录或分享限制下载）".into());
    }
    Ok(DlSpec {
        url,
        headers: vec![
            hdr("User-Agent", UA_WIN),
            hdr("Referer", "https://www.guangyapan.com/"),
            hdr("Origin", "https://www.guangyapan.com"),
        ],
    })
}

// -------------------------- 天翼云盘分享 --------------------------
fn ty_share_id(url: &str) -> String {
    // 严格匹配 /t/<id> 或明确的 code/shareId/share_id 查询参数，不再拿路径末尾字符兜底
    for pat in [
        r"(?i)cloud\.189\.cn/t/([A-Za-z0-9_-]+)",
        r"(?i)[?&](?:code|shareId|share_id)=([A-Za-z0-9_-]+)",
    ] {
        if let Ok(re) = regex::Regex::new(pat) {
            if let Some(c) = re.captures(url) {
                return c[1].to_string();
            }
        }
    }
    String::new()
}

fn ty_share_api(agent: &ureq::Agent, url: &str, ctx_url: &str, cookie: &str) -> Result<Value, String> {
    let mut h = vec![
        hdr("User-Agent", UA_WIN),
        hdr("Accept", "application/json, text/plain, */*"),
        hdr("Referer", ctx_url),
        hdr("Origin", "https://cloud.189.cn"),
    ];
    if !cookie.is_empty() {
        h.push(hdr("Cookie", cookie));
    }
    let (st, txt) = http_raw_any(agent, "GET", url, &h, None)?;
    if st != 200 {
        return Err(format!("天翼云盘分享请求失败（HTTP {}）：{}", st, txt.chars().take(120).collect::<String>()));
    }
    let v: Value = serde_json::from_str(&txt).map_err(|_| format!("天翼云盘返回异常：{}", txt.chars().take(120).collect::<String>()))?;
    if let Some(code) = v.get("errorCode").or_else(|| v.get("code")).and_then(|x| x.as_i64()) {
        if code != 0 && code != 200 {
            let msg = val_str(&v, &["errorMessage", "res_message", "message", "msg"]);
            return Err(format!("天翼云盘分享失败：{}{}", if msg.is_empty() { "请求被拒绝" } else { &msg }, format!("（code={}）", code)));
        }
    }
    Ok(v)
}

fn ty_share_list_dir(agent: &ureq::Agent, ctx: &ShareCtx, dir: &str) -> Result<Vec<Entry>, String> {
    let cookie = cookie_of(Platform::Tianyi);
    let mut url = format!(
        "https://cloud.189.cn/api/portal/share/listShareFile.action?shareId={}&pageNum=1&pageSize=200&orderBy=name&desc=false",
        enc(&ctx.pwd_id)
    );
    if !dir.is_empty() {
        url.push_str(&format!("&fileId={}", enc(dir)));
    }
    if !ctx.passcode.is_empty() {
        url.push_str(&format!("&accessCode={}", enc(&ctx.passcode)));
    }
    let v = ty_share_api(agent, &url, &ctx.url, &cookie)?;
    let root = v.get("fileListAO").or_else(|| v.get("data")).unwrap_or(&v);
    let folders = root.get("folderList").or_else(|| root.get("dirList")).and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let files = root.get("fileList").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    if folders.is_empty() && files.is_empty() {
        if let Some(msg) = v.get("res_message").or_else(|| v.get("errorMessage")).and_then(|x| x.as_str()) {
            if !msg.is_empty() {
                return Err(format!("天翼云盘分享解析失败：{}", msg));
            }
        }
    }
    let mut out = Vec::new();
    for it in &folders {
        let id = val_str(it, &["id", "fileId", "folderId"]);
        if id.is_empty() { continue; }
        out.push(Entry {
            id,
            parent: dir.to_string(),
            name: val_str(it, &["name", "fileName", "folderName"]),
            size: 0,
            is_dir: true,
            token: String::new(),
            mtime: entry_mtime(it, &["lastOpTime", "modifyDate", "updateDate", "createDate"]),
        });
    }
    for it in &files {
        let id = val_str(it, &["id", "fileId"]);
        if id.is_empty() { continue; }
        out.push(Entry {
            id,
            parent: dir.to_string(),
            name: val_str(it, &["name", "fileName"]),
            size: val_u64(it, &["size", "fileSize"]),
            is_dir: false,
            token: String::new(),
            mtime: entry_mtime(it, &["lastOpTime", "modifyDate", "updateDate", "createDate"]),
        });
    }
    Ok(out)
}

fn ty_share_parse(agent: &ureq::Agent, parsed: &yunx::Parsed) -> Result<(ShareCtx, Vec<Entry>), String> {
    let id = ty_share_id(&parsed.url);
    if id.is_empty() {
        return Err("未识别到天翼云盘分享 ID".into());
    }
    let ctx = ShareCtx {
        platform: Platform::Tianyi,
        url: parsed.url.clone(),
        pwd_id: id,
        passcode: parsed.passcode.clone(),
        stoken: String::new(),
        extra: String::new(),
    };
    let list = ty_share_list_dir(agent, &ctx, "")?;
    Ok((ctx, list))
}

fn ty_share_list(agent: &ureq::Agent, ctx: &mut ShareCtx, dir: &str) -> Result<Vec<Entry>, String> {
    ty_share_list_dir(agent, ctx, dir)
}

fn ty_share_dl(agent: &ureq::Agent, ctx: &ShareCtx, e: &Entry) -> Result<DlSpec, String> {
    let cookie = cookie_of(Platform::Tianyi);
    let mut q = format!("shareId={}&fileId={}", enc(&ctx.pwd_id), enc(&e.id));
    if !ctx.passcode.is_empty() {
        q.push_str(&format!("&accessCode={}", enc(&ctx.passcode)));
    }
    for path in [
        "/api/portal/share/getShareFileDownloadUrl.action",
        "/api/portal/share/downloadShareFile.action",
        "/api/portal/share/getFileDownloadUrl.action",
    ] {
        let url = format!("https://cloud.189.cn{}{}", path, format!("?{}", q));
        if let Ok(v) = ty_share_api(agent, &url, &ctx.url, &cookie) {
            let data = v.get("data").unwrap_or(&v);
            let dl = val_str(data, &["fileDownloadUrl", "downloadUrl", "url"])
                .or_empty_then(|| val_str(&v, &["fileDownloadUrl", "downloadUrl", "url"]));
            if !dl.is_empty() {
                return Ok(DlSpec {
                    url: dl,
                    headers: vec![
                        hdr("User-Agent", UA_WIN),
                        hdr("Referer", &ctx.url),
                        hdr("Cookie", &cookie),
                    ],
                });
            }
        }
    }
    Err("天翼云盘分享未返回下载链接（请确认已登录天翼云盘账号，或该分享限制下载）".into())
}

trait EmptyThen {
    fn or_empty_then<F: FnOnce() -> String>(self, f: F) -> String;
}
impl EmptyThen for String {
    fn or_empty_then<F: FnOnce() -> String>(self, f: F) -> String {
        if self.is_empty() { f() } else { self }
    }
}

// -------------------------- 城通网盘分享（网页元信息） --------------------------
fn ct_share_scrape(agent: &ureq::Agent, url: &str) -> Result<(String, u64, String, String), String> {
    let h = vec![
        hdr("User-Agent", UA_WIN),
        hdr("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        hdr("Referer", "https://www.ctfile.com/"),
    ];
    let (st, html) = http_raw_any(agent, "GET", url, &h, None)?;
    if st >= 400 {
        return Err(format!("城通网盘分享页请求失败（HTTP {}）", st));
    }
    if html.contains("文件不存在") || html.contains("已取消") || html.contains("分享已过期") {
        return Err("城通网盘分享不存在、已取消或已过期".into());
    }
    let text = |pat: &str| -> String {
        regex::Regex::new(pat).ok().and_then(|re| re.captures(&html)).map(|c| c[1].trim().to_string()).unwrap_or_default()
    };
    let mut name = text(r#"(?is)(?:file_name|fileName|filename)\s*[:=]\s*['"]([^'"]+)['"]"#);
    if name.is_empty() {
        name = text(r"(?is)<title>([^<]+)</title>").split(" - ").next().unwrap_or("").trim().to_string();
    }
    if name.is_empty() {
        name = last_path_seg(url);
    }
    let size_s = text(r#"(?is)(?:file_size|fileSize|size_str|size)\s*[:=]\s*['"]?([0-9.]+\s*[BKMG]?B?)"#);
    let size = lz_parse_size(&size_s);
    let mut dl = text(r#"(?is)(?:down_?url|downloadUrl|download_url|file_url|fileUrl)\s*[:=]\s*['"](https?:[^'"]+)['"]"#);
    if dl.is_empty() {
        dl = text(r#"(?is)(?:var|let|const)\s+(?:downurl|downUrl|url)\s*=\s*['"](https?://[^'"]+)['"]"#);
    }
    Ok((name, size, dl, html))
}

fn ct_share_parse(agent: &ureq::Agent, parsed: &yunx::Parsed) -> Result<(ShareCtx, Vec<Entry>), String> {
    let (name, size, _, _) = ct_share_scrape(agent, &parsed.url)?;
    let ctx = ShareCtx {
        platform: Platform::Chengtong,
        url: parsed.url.clone(),
        pwd_id: last_path_seg(&parsed.url),
        passcode: parsed.passcode.clone(),
        stoken: String::new(),
        extra: String::new(),
    };
    if name.is_empty() {
        return Err("城通网盘分享页未识别到文件信息（新版页面可能启用了人机校验）".into());
    }
    let entry = Entry {
        id: ctx.pwd_id.clone(),
        parent: String::new(),
        name,
        size,
        is_dir: false,
        token: String::new(),
        mtime: 0,
    };
    Ok((ctx, vec![entry]))
}

fn ct_share_list(_agent: &ureq::Agent, ctx: &mut ShareCtx, _dir: &str) -> Result<Vec<Entry>, String> {
    Err(format!("城通网盘分享目录浏览暂未接入（分享 {} 为单文件页面）", ctx.pwd_id))
}

fn ct_share_dl(agent: &ureq::Agent, ctx: &ShareCtx, _e: &Entry) -> Result<DlSpec, String> {
    let (_, _, dl, _) = ct_share_scrape(agent, &ctx.url)?;
    if dl.is_empty() {
        return Err("城通网盘分享页未找到直接下载地址（可能需要打开网页完成人机校验）".into());
    }
    Ok(DlSpec {
        url: dl,
        headers: vec![
            hdr("User-Agent", UA_WIN),
            hdr("Referer", &ctx.url),
        ],
    })
}

// ----------------------------------------------------------------------------
// 账号信息（昵称 / 登录账号 / 空间容量 / 有效性）与账号密码登录
// ----------------------------------------------------------------------------

/// 单个云盘账号的校验 / 资料 / 容量信息（对应 YunX 账号卡片的昵称与空间进度条）
#[derive(Clone, Debug, Default)]
pub struct AccountInfo {
    /// Some(true) = 凭证有效，Some(false) = 凭证已失效，None = 无法判定（网络错误等）
    pub valid: Option<bool>,
    /// 平台昵称
    pub nickname: String,
    /// 登录账号（手机号 / 邮箱 / 用户名，界面层脱敏）
    pub account: String,
    /// 已用 / 总容量（字节）；None = 该平台无配额接口或获取失败
    pub used: Option<u64>,
    pub total: Option<u64>,
    /// 总容量不限（如蓝奏云免费账号「存储空间：不限制」）；为 true 时 total 为 None
    pub unlimited: bool,
    /// 失败原因（给用户看的简短说明）
    pub err: String,
}

/// 发送请求并原样返回状态码 / 响应文本 / 全部 Set-Cookie / Location（不把 4xx/5xx 当网络错误，供登录流程用）
fn http_any(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> Result<(u16, String, Vec<String>, String), String> {
    let mut req = match method {
        "POST" => agent.post(url),
        "PATCH" => agent.patch(url),
        _ => agent.get(url),
    };
    for (k, v) in headers {
        if !k.is_empty() && !v.is_empty() {
            req = req.set(k, v);
        }
    }
    let resp = match body {
        Some(b) => req.send_string(b),
        None => req.call(),
    };
    let r = match resp {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(e) => return Err(friendly_transport_error(&e.to_string())),
    };
    let status = r.status();
    let cookies: Vec<String> = r.all("set-cookie").iter().map(|s| s.to_string()).collect();
    let loc = r.header("location").unwrap_or("").to_string();
    let txt = r.into_string().unwrap_or_default();
    Ok((status, txt, cookies, loc))
}

fn url_host(url: &str) -> String {
    url.split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("").to_string()
}

/// 极简 Cookie 罐：按域名保存 name=value（登录跳转链路用）
#[derive(Default)]
struct CookieJar {
    map: std::collections::HashMap<String, Vec<(String, String)>>,
}

impl CookieJar {
    fn store(&mut self, host: &str, set_cookies: &[String]) {
        for sc in set_cookies {
            let first = sc.split(';').next().unwrap_or("").trim();
            if let Some((n, v)) = first.split_once('=') {
                let n = n.trim();
                let v = v.trim();
                if n.is_empty() {
                    continue;
                }
                let list = self.map.entry(host.to_string()).or_default();
                if let Some(slot) = list.iter_mut().find(|(k, _)| k == n) {
                    slot.1 = v.to_string();
                } else {
                    list.push((n.to_string(), v.to_string()));
                }
            }
        }
    }
    fn set(&mut self, host: &str, name: &str, value: &str) {
        let list = self.map.entry(host.to_string()).or_default();
        if let Some(slot) = list.iter_mut().find(|(k, _)| k == name) {
            slot.1 = value.to_string();
        } else {
            list.push((name.to_string(), value.to_string()));
        }
    }
    fn header(&self, host: &str) -> String {
        self.map
            .get(host)
            .map(|l| l.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join("; "))
            .unwrap_or_default()
    }
}

fn qk_account_info(agent: &ureq::Agent, p: Platform, cookie: &str) -> AccountInfo {
    let q = qk(p);
    let mut info = AccountInfo::default();
    let info_url = if p == Platform::Uc {
        "https://drive.uc.cn/account/info"
    } else {
        "https://pan.quark.cn/account/info?fr=pc&platform=pc"
    };
    let h = vec![
        hdr("Cookie", cookie),
        hdr("User-Agent", q.ua),
        hdr("Accept", "application/json, text/plain, */*"),
        hdr("Referer", &format!("{}/", q.origin)),
        hdr("Origin", q.origin),
    ];
    match http_json(agent, "GET", info_url, &h, None) {
        Ok((v, _)) => {
            let ok = v.get("success").and_then(|x| x.as_bool()).unwrap_or(false)
                || v.get("status").and_then(|x| x.as_i64()).map(|s| s == 200).unwrap_or(false);
            let d = v.get("data").cloned().unwrap_or(Value::Null);
            if ok {
                info.valid = Some(true);
                info.nickname = val_str(&d, &["nickname", "nick_name"]);
                info.account = val_str(&d, &["mobile", "phone"]);
            } else {
                info.valid = Some(false);
                let m = val_str(&v, &["message", "msg"]);
                info.err = if m.is_empty() { "登录态已失效，请重新登录".into() } else { m };
            }
        }
        Err(e) => info.err = e,
    }
    let qurl = format!("{}/member?{}&fetch_subscribe=true&_ch=home", q.api, q.prfr);
    let qh = vec![
        hdr("Cookie", cookie),
        hdr("User-Agent", q.ua),
        hdr("Accept", "application/json, text/plain, */*"),
        hdr("Referer", &format!("{}/", q.origin)),
        hdr("Origin", q.origin),
    ];
    if let Ok((v, _)) = http_json(agent, "GET", &qurl, &qh, None) {
        let d = v.get("data").cloned().unwrap_or(Value::Null);
        let total = val_u64(&d, &["total_capacity"]);
        let used = val_u64(&d, &["use_capacity"]);
        if total > 0 {
            info.total = Some(total);
            info.used = Some(used);
        }
    }
    info
}

fn p123_account_info(agent: &ureq::Agent, cred: &str) -> AccountInfo {
    let mut info = AccountInfo::default();
    let token = p123_token(cred);
    if token.is_empty() {
        info.valid = Some(false);
        info.err = "没有 123 云盘凭证".into();
        return info;
    }
    let url = format!("{}/b/api/user/info", P123_API);
    match p123_req(agent, "GET", &url, "/b/api/user/info", &token, "web", "3", None) {
        Ok(v) => {
            let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(-1);
            if code == 0 || code == 200 {
                let d = v.get("data").cloned().unwrap_or(Value::Null);
                info.valid = Some(true);
                // 123 部分账号的 Nickname 直接返回手机号：昵称落盘前先脱敏，登录账号字段保留原值用于识别
                info.nickname = mask_raw_phone(&val_str(&d, &["Nickname", "nickname"]));
                info.account = val_str(&d, &["Phone", "phone", "Passport", "passport", "Email", "email"]);
                let total = val_u64(&d, &["SpacePermanent"]) + val_u64(&d, &["SpaceTemp"]);
                let used = val_u64(&d, &["SpaceUsed"]);
                if total > 0 {
                    info.total = Some(total);
                    info.used = Some(used);
                }
            } else {
                info.valid = Some(false);
                let m = val_str(&v, &["message", "msg"]);
                info.err = if m.is_empty() { format!("123 云盘登录态已失效（code={}）", code) } else { m };
            }
        }
        Err(e) => info.err = e,
    }
    info
}

/// 从百度网盘接口响应里按字段名取值：`result` 可能是 `{"字段":"值"}`、`[{"key":"字段","value":"值"}]`
/// 或 `[{"字段":"值"}]`，也兼容 `login_info.字段` / 顶层字段
fn baidu_pick_field(v: &Value, keys: &[&str]) -> String {
    let r = v.get("result").unwrap_or(&Value::Null);
    for k in keys {
        let direct = val_str(r, &[*k]);
        if !direct.is_empty() {
            return direct;
        }
        if let Some(arr) = r.as_array() {
            for it in arr {
                let kk = val_str(it, &["key", "field", "name"]);
                if kk == *k {
                    let val = val_str(it, &["value", "val"]);
                    if !val.is_empty() {
                        return val;
                    }
                }
                let u = val_str(it, &[*k]);
                if !u.is_empty() {
                    return u;
                }
            }
        }
        let li = val_str(v.get("login_info").unwrap_or(&Value::Null), &[*k]);
        if !li.is_empty() {
            return li;
        }
        let top = val_str(v, &[*k]);
        if !top.is_empty() {
            return top;
        }
    }
    String::new()
}

/// 从百度网盘接口响应里取用户名
fn baidu_pick_username(v: &Value) -> String {
    baidu_pick_field(v, &["username", "uname", "name"])
}

/// 百度网盘网页端同款 loginStatus 接口原始响应（含 login_info：username / bdstoken 等）
fn baidu_login_status_resp(agent: &ureq::Agent, cookie: &str) -> Result<Value, String> {
    let url = format!(
        "https://pan.baidu.com/api/loginStatus?clienttype=0&app_id={}&web=1&channel=chunlei&version={}",
        BAIDU_APPID,
        now_ms()
    );
    let h = vec![
        hdr("Cookie", cookie),
        hdr("User-Agent", UA_WIN),
        hdr("Accept", "*/*"),
        hdr("X-Requested-With", "XMLHttpRequest"),
        hdr("Referer", "https://pan.baidu.com/disk/main"),
    ];
    let (v, _) = http_json(agent, "GET", &url, &h, None)?;
    let errno = v.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1);
    if errno == 0 {
        Ok(v)
    } else {
        let m = val_str(&v, &["show_msg", "errmsg", "msg"]);
        Err(if m.is_empty() { format!("errno={}", errno) } else { m })
    }
}

/// 百度网盘登录态校验（网页端同款 loginStatus 接口），成功返回用户名
fn baidu_login_status(agent: &ureq::Agent, cookie: &str) -> Result<String, String> {
    baidu_login_status_resp(agent, cookie).map(|v| baidu_pick_username(&v))
}

fn baidu_account_info(agent: &ureq::Agent, cookie: &str) -> AccountInfo {
    let mut info = AccountInfo::default();
    let url = format!(
        "https://pan.baidu.com/api/gettemplatevariable?clienttype=0&app_id={}&web=1&fields=%5B%22username%22%5D",
        BAIDU_APPID
    );
    let h = vec![
        hdr("Cookie", cookie),
        hdr("User-Agent", UA_WIN),
        hdr("Referer", "https://pan.baidu.com/"),
        hdr("Accept", "*/*"),
    ];
    let mut errno = -1i64;
    let mut name = String::new();
    match http_json(agent, "GET", &url, &h, None) {
        Ok((v, _)) => {
            errno = v.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1);
            name = baidu_pick_username(&v);
        }
        Err(e) => info.err = e,
    }
    // 模板变量接口只要 errno==0 就说明登录态有效；用户名字段随接口版本变过，取不到不判失效
    if errno == 0 {
        info.valid = Some(true);
        info.nickname = name;
    } else {
        // 模板变量接口不认时再用网页端同款 loginStatus 复核一次，避免接口改版把有效凭证误判成失效
        match baidu_login_status(agent, cookie) {
            Ok(n) => {
                info.valid = Some(true);
                info.nickname = n;
            }
            Err(msg) => {
                info.valid = Some(false);
                info.err = if errno == -6 || msg.contains("过期") || msg.contains("登陆") || msg.contains("登录") {
                    "百度网盘登录态已失效，请重新登录".into()
                } else if !msg.is_empty() {
                    msg
                } else {
                    format!("百度网盘账号信息获取失败（errno={}）", errno)
                };
            }
        }
    }
    if info.valid == Some(true) && info.nickname.trim().is_empty() {
        if let Ok(n) = baidu_login_status(agent, cookie) {
            info.nickname = n;
        }
    }
    let qurl = format!(
        "https://pan.baidu.com/api/quota?clienttype=0&app_id={}&web=1&channel=chunlei&version={}",
        BAIDU_APPID,
        now_ms()
    );
    let qh = vec![
        hdr("Cookie", cookie),
        hdr("User-Agent", UA_WIN),
        hdr("X-Requested-With", "XMLHttpRequest"),
        hdr("Referer", "https://pan.baidu.com/disk/main"),
    ];
    if let Ok((v, _)) = http_json(agent, "GET", &qurl, &qh, None) {
        if v.get("errno").and_then(|x| x.as_i64()).unwrap_or(-1) == 0 {
            let total = val_u64(&v, &["total"]);
            let used = val_u64(&v, &["used"]);
            if total > 0 {
                info.total = Some(total);
                info.used = Some(used);
            }
        }
    }
    info
}

fn p115_account_info(agent: &ureq::Agent, cookie: &str) -> AccountInfo {
    let mut info = AccountInfo::default();
    let url = format!("{}/user/info?ct=json", P115_API);
    let h = p115_headers(cookie, "https://115.com/", UA_WIN);
    match http_json(agent, "GET", &url, &h, None) {
        Ok((v, _)) => {
            if p115_ok(&v) {
                info.valid = Some(true);
                let d = v.get("data").cloned().unwrap_or(Value::Null);
                if let Some(s) = d.as_str() {
                    info.nickname = s.to_string();
                } else {
                    info.nickname = val_str(&d, &["user_name", "username", "nickname"]);
                }
                let acct = val_str(&d, &["phone", "mobile", "email"]);
                if !acct.is_empty() {
                    info.account = acct;
                }
            } else {
                info.valid = Some(false);
                let m = val_str(&v, &["message", "error"]);
                info.err = if m.is_empty() { "115 网盘登录态已失效，请重新登录".into() } else { m };
            }
        }
        Err(e) => info.err = e,
    }
    let qurl = format!("{}/files/index_info?count_space_nums=1", P115_API);
    if let Ok((v, _)) = http_json(agent, "GET", &qurl, &h, None) {
        let space = v.get("data").and_then(|d| d.get("space_info")).cloned().unwrap_or(Value::Null);
        let total = space.get("all_total").map(|x| val_u64(x, &["size"])).unwrap_or(0);
        let used = space.get("all_use").map(|x| val_u64(x, &["size"])).unwrap_or(0);
        if total > 0 {
            info.total = Some(total);
            info.used = Some(used);
        }
    }
    info
}

/// 139 authorization 里解出登录账号：Basic base64("pc:<account>:<token>")
fn c139_account_of(auth: &str) -> String {
    let b64 = auth.trim().strip_prefix("Basic").unwrap_or(auth.trim()).trim();
    if let Some(raw) = b64_decode(b64) {
        let s = String::from_utf8_lossy(&raw).to_string();
        if let Some(a) = s.split(':').nth(1) {
            if !a.trim().is_empty() {
                return a.trim().to_string();
            }
        }
    }
    String::new()
}

fn c139_account_info(agent: &ureq::Agent, cookie: &str) -> AccountInfo {
    let mut info = AccountInfo::default();
    let auth = c139_auth(cookie);
    if auth.is_empty() {
        info.valid = Some(false);
        info.err = "移动云盘登录态缺少 authorization，请重新登录".into();
        return info;
    }
    let account = c139_account_of(&auth);
    if account.is_empty() {
        info.err = "无法从登录态解析移动云盘账号".into();
        return info;
    }
    info.account = account.clone();
    let body = json!({
        "userDomainId": "",
        "commonAccountInfo": {"account": account, "accountType": 1}
    })
    .to_string();
    let ts = local_time_str();
    let rand: String = {
        let pool = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let seed = now_ms();
        (0..16).map(|i| pool[((seed >> (i % 16)) as usize + i * 7) % pool.len()] as char).collect()
    };
    let sign = c139_sign(&body, &ts, &rand);
    let mut h = vec![
        hdr("Authorization", &auth),
        hdr("Cookie", cookie),
        hdr("mcloud-sign", &format!("{},{},{}", ts, rand, sign)),
    ];
    if let Some(sk) = cookie
        .split(';')
        .map(|s| s.trim())
        .find(|s| s.starts_with("skey="))
        .and_then(|s| s.strip_prefix("skey="))
    {
        if !sk.is_empty() {
            h.push(hdr("mcloud-skey", sk));
        }
    }
    h.extend([
        hdr("x-yun-channel-source", "10000034"),
        hdr("x-yun-app-channel", "10000034"),
        hdr("x-huawei-channelSrc", "10000034"),
        hdr("mcloud-version", "7.17.9"),
        hdr("mcloud-client", "10701"),
        hdr("mcloud-channel", "1000101"),
        hdr("mcloud-route", "001"),
        hdr("x-yun-module-type", "100"),
        hdr("x-yun-api-version", "v1"),
        hdr("x-yun-svc-type", "1"),
        hdr("x-SvcType", "1"),
        hdr("caller", "web"),
        hdr("x-inner-ntwk", "2"),
        hdr("CMS-DEVICE", "default"),
        hdr("x-m4c-src", "10002"),
        hdr("x-m4c-caller", "PC"),
        hdr("X-Deviceinfo", "||9|7.17.9|chrome|116.0.0.0|2cdaf7ada9e353c70eba99092e177991||windows 10||zh-CN|||"),
        hdr("x-yun-client-info", "||9|7.17.9|chrome|116.0.0.0|2cdaf7ada9e353c70eba99092e177991||windows 10||zh-CN|||dW5kZWZpbmVk||"),
        hdr("INNER-HCY-ROUTER-HTTPS", "1"),
        hdr("Sec-Fetch-Site", "same-site"),
        hdr("Sec-Fetch-Mode", "cors"),
        hdr("Sec-Fetch-Dest", "empty"),
        hdr("X-Requested-With", "mark.via"),
        hdr("Content-Type", "application/json;charset=UTF-8"),
        hdr("User-Agent", UA_WIN),
        hdr("Origin", "https://yun.139.com"),
        hdr("Referer", "https://yun.139.com/"),
        hdr("Accept", "application/json, text/plain, */*"),
    ]);
    match http_json(agent, "POST", "https://user-njs.yun.139.com/user/disk/quota/detail", &h, Some(&body)) {
        Ok((v, _)) => {
            let ok = v.get("success").and_then(|x| x.as_bool()).unwrap_or(true);
            let code = val_str(&v, &["code"]);
            if ok && (code == "0000" || code == "0" || code.is_empty()) {
                info.valid = Some(true);
                let d = v.get("data").cloned().unwrap_or(Value::Null);
                let mb = 1024u64 * 1024u64;
                let total = val_u64(&d, &["diskSize"]) * mb;
                let free = val_u64(&d, &["freeDiskSize"]);
                let used = d
                    .get("quotaList")
                    .and_then(|x| x.get(0))
                    .map(|q| val_u64(q, &["usedSize"]) * mb)
                    .unwrap_or_else(|| total.saturating_sub(free * mb));
                if total > 0 {
                    info.total = Some(total);
                    info.used = Some(used);
                }
            } else {
                info.valid = Some(false);
                let m = val_str(&v, &["message"]);
                info.err = if m.is_empty() { "移动云盘登录态已失效，请重新登录".into() } else { m };
            }
        }
        Err(e) => info.err = e,
    }
    info
}

fn xl_account_info(agent: &ureq::Agent, cred: &str) -> AccountInfo {
    let mut info = AccountInfo::default();
    let mut c = XlCred::default();
    if let Ok(v) = serde_json::from_str::<Value>(cred) {
        c.access = val_str(&v, &["access_token", "accessToken", "token"]);
        c.device = val_str(&v, &["device_id", "deviceId", "deviceid"]);
        c.uid = val_str(&v, &["user_id", "userId", "sub", "uid"]);
    }
    if c.access.is_empty() {
        c.access = cred.trim().to_string();
    }
    if c.device.is_empty() {
        c.device = "78a70629a2b17d0b4302317ffa94807a".into();
    }
    if c.access.is_empty() {
        info.valid = Some(false);
        info.err = "没有迅雷凭据".into();
        return info;
    }
    if c.uid.is_empty() {
        if let Some(payload) = c.access.split('.').nth(1) {
            if let Some(bytes) = b64_decode(payload) {
                if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                    c.uid = val_str(&v, &["sub", "user_id", "uid"]);
                }
            }
        }
    }
    let captcha = xl_init_captcha(agent, &c, "GET:/drive/v1/about").unwrap_or_default();
    let mut h = vec![
        hdr("User-Agent", UA_WIN),
        hdr("X-Device-Id", &c.device),
        hdr("X-Client-Version", "8.31.0.9726"),
        hdr("Origin", "https://pan.xunlei.com"),
        hdr("Referer", "https://pan.xunlei.com/"),
        hdr("Authorization", &format!("Bearer {}", c.access)),
    ];
    if !captcha.is_empty() {
        h.push(hdr("X-Captcha-Token", &captcha));
    }
    match http_json(agent, "GET", "https://api-pan.xunlei.com/drive/v1/about", &h, None) {
        Ok((v, _)) => {
            let err = val_str(&v, &["error"]);
            let ok = err.is_empty()
                && v.get("error_description").is_none()
                && (v.get("data").is_some() || v.get("quota").is_some() || v.get("kind").and_then(|x| x.as_str()) == Some("drive#about"));
            if ok {
                info.valid = Some(true);
                let d = if v.get("quota").is_some() {
                    v.clone()
                } else {
                    v.get("data").cloned().unwrap_or(Value::Null)
                };
                let q = d.get("quota").cloned().unwrap_or(d);
                let total = val_u64(&q, &["limit"]);
                let used = val_u64(&q, &["usage"]);
                if total > 0 {
                    info.total = Some(total);
                    info.used = Some(used);
                }
            } else {
                info.valid = Some(false);
                let m = val_str(&v, &["error_description", "message", "error"]);
                info.err = if m.is_empty() { "迅雷登录态已失效，请重新登录".into() } else { m };
            }
        }
        Err(e) => {
            if e.contains("HTTP 401") || e.contains("unauthenticated") {
                info.valid = Some(false);
                info.err = "迅雷登录态已失效，请重新网页登录".into();
            } else {
                info.err = e;
            }
        }
    }
    info
}

/// 解析蓝奏云个人中心页（mydisk.php?item=profile&action=mypower）中的用户名与存储空间。
/// 返回 (脱敏手机号用户名, 已用字节, 总容量字节, 是否不限容量)。
fn parse_lz_profile(html: &str) -> (String, Option<u64>, Option<u64>, bool) {
    let phone_re = regex::Regex::new(r#"id=["']phone_id["'][^>]*>\s*([^<\s]+)\s*<"#).unwrap();
    let mut name = phone_re
        .captures(html)
        .map(|c| c[1].trim().to_string())
        .unwrap_or_default();
    if name.is_empty() {
        let masked_re = regex::Regex::new(r"\d{3}\*{4}\d{4}").unwrap();
        if let Some(m) = masked_re.find(html) {
            name = m.as_str().to_string();
        }
    }

    // 去掉 HTML 注释（模板里有一段被注释掉的旧「已用 0.0 B / 不限」），只解析页面上实际展示的块
    let visible = regex::Regex::new(r"(?s)<!--.*?-->").unwrap().replace_all(html, "");
    let mut used = None;
    let mut total = None;
    let mut unlimited = false;
    let quota_re = regex::Regex::new(
        r#"(?s)云存储统计.{0,400}?<div[^>]*class=["'][^"']*mf2[^"']*["'][^>]*>(.*?)</div>"#,
    )
    .unwrap();
    if let Some(cap) = quota_re.captures(&visible) {
        let text = regex::Regex::new(r"<[^>]+>")
            .unwrap()
            .replace_all(&cap[1], " ")
            .replace("&nbsp;", " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let (u, t, unl) = parse_lz_quota_text(&text);
        used = u;
        total = t;
        unlimited = unl;
    }
    if !unlimited && total.is_none() {
        // 兜底：存储空间一栏直接写「不限制」
        let space_re = regex::Regex::new(r#"(?s)存储空间.{0,300}?不限制"#).unwrap();
        if space_re.is_match(&visible) {
            unlimited = true;
        }
    }
    (name, used, total, unlimited)
}

/// 解析「已用 X / Y (pct%)」文本；支持「不限 / 不限制」与 B/KB/MB/GB/TB/PB 单位。
fn parse_lz_quota_text(text: &str) -> (Option<u64>, Option<u64>, bool) {
    let t = text.trim();
    if t.is_empty() {
        return (None, None, false);
    }
    let (left, right) = match t.split_once('/') {
        Some(x) => x,
        None => {
            let unl = t.contains("不限") || t.contains("无限");
            return (None, None, unl);
        }
    };
    let parse_size = |s: &str| -> Option<u64> {
        let num_re = regex::Regex::new(r"(?i)(\d+(?:\.\d+)?)\s*([kmgtp]?i?b|[kmgtp])?").unwrap();
        let c = num_re.captures(s)?;
        let v: f64 = c[1].parse().ok()?;
        let unit = c
            .get(2)
            .map(|m| m.as_str().to_ascii_uppercase())
            .unwrap_or_else(|| "B".to_string());
        let exp = match unit.as_str() {
            "B" => 0u32,
            "K" | "KB" | "KIB" => 1,
            "M" | "MB" | "MIB" => 2,
            "G" | "GB" | "GIB" => 3,
            "T" | "TB" | "TIB" => 4,
            "P" | "PB" | "PIB" => 5,
            _ => 0,
        };
        Some((v * 1024f64.powi(exp as i32)).round() as u64)
    };
    let unlimited = right.contains("不限") || right.contains("无限") || left.contains("不限") || left.contains("无限");
    let used = parse_size(left);
    if unlimited {
        return (used, None, true);
    }
    let total = parse_size(right);
    match total {
        Some(t) if t > 0 => (Some(used.unwrap_or(0)), Some(t), false),
        _ => (None, None, false),
    }
}

fn lz_account_info(agent: &ureq::Agent, cred: &str) -> AccountInfo {
    let mut info = AccountInfo::default();
    match lz_params(agent, cred) {
        Ok(_) => {
            info.valid = Some(true);
            // 个人中心页包含脱敏手机号用户名与存储空间（免费账号显示「已用 不限 / 不限」）
            let h = vec![
                hdr("Cookie", cred),
                hdr("User-Agent", LZ_WEB_UA),
                hdr("Referer", "https://pc.woozooo.com/mydisk.php"),
            ];
            if let Ok((st, html, _)) = http_raw(
                agent,
                "GET",
                "https://pc.woozooo.com/mydisk.php?item=profile&action=mypower",
                &h,
                None,
            ) {
                if st == 200 {
                    let (name, used, total, unlimited) = parse_lz_profile(&html);
                    if !name.is_empty() {
                        info.nickname = name;
                    }
                    info.used = used;
                    info.total = total;
                    info.unlimited = unlimited;
                }
            }
        }
        Err(e) => {
            if e.contains("登录态无效") {
                info.valid = Some(false);
            }
            info.err = e;
        }
    }
    info
}

/// 该平台支持查询空间容量（用于校验成功但容量暂缺时的短退避重试）
pub fn supports_quota_info(p: Platform) -> bool {
    matches!(
        p,
        Platform::Quark
            | Platform::Uc
            | Platform::Pan123
            | Platform::Baidu
            | Platform::Pan115
            | Platform::Pan139
            | Platform::Xunlei
            | Platform::Tianyi
            | Platform::Chengtong
            | Platform::Guangya
            | Platform::Webdav
            | Platform::Aliyun
            | Platform::Lanzou
    )
}

/// 校验某平台凭证是否有效，并拉取昵称 / 登录账号 / 空间容量（可能耗时，调用方放后台线程）
pub fn account_info(p: Platform, cred: &str) -> AccountInfo {
    if cred.trim().is_empty() {
        return AccountInfo {
            valid: Some(false),
            err: "凭证为空".into(),
            ..Default::default()
        };
    }
    let agent = yunx::browser_agent();
    let info = match p {
        Platform::Quark | Platform::Uc => qk_account_info(&agent, p, cred),
        Platform::Pan123 => p123_account_info(&agent, cred),
        Platform::Baidu => baidu_account_info(&agent, cred),
        Platform::Pan115 => p115_account_info(&agent, cred),
        Platform::Pan139 => c139_account_info(&agent, cred),
        Platform::Xunlei => xl_account_info(&agent, cred),
        Platform::Lanzou => lz_account_info(&agent, cred),
        Platform::Aliyun => ali_account_info(&agent, cred),
        Platform::Tianyi => ty_account_info(&agent, cred),
        Platform::Chengtong => ct_account_info(&agent, cred),
        Platform::Guangya => gy_account_info(&agent, cred),
        Platform::Webdav => dav_account_info(&agent, cred),
        _ => AccountInfo { valid: None, err: "该平台暂不支持在线校验".into(), ..Default::default() },
    };
    AccountInfo { err: beautify_drive_error(info.err.clone()), ..info }
}

/// 该平台是否支持「账号密码登录」
pub fn supports_password_login(p: Platform) -> bool {
    matches!(p, Platform::Pan123 | Platform::Lanzou | Platform::Chengtong | Platform::Webdav)
}

/// 账号密码登录，成功返回可直接保存的凭证（123: authorToken；蓝奏云: Cookie 整行；城通: session token）
pub fn login_password(p: Platform, account: &str, password: &str) -> Result<String, String> {
    map_drive_err(match p {
        Platform::Pan123 => p123_password_login(account, password),
        Platform::Lanzou => lz_password_login(account, password),
        Platform::Chengtong => ct_password_login(account, password),
        Platform::Webdav => Err("WebDAV 请填写服务器地址、用户名和密码".into()),
        _ => Err(format!("{} 暂不支持账号密码登录，请使用手动凭证或网页登录", p.label())),
    })
}

/// 城通网盘账号密码登录。
///
/// 2027-01 起旧 `rest.ctfile.com/v1/user/auth/login` 已返回 410「请升级客户端」；改为按官网新版流程：
/// 1. 解 `/public/captcha/altcha?act=login` 的 Altcha PBKDF2 工作量证明（网页登录页同款）；
/// 2. `POST api.ctfile.com/public/login/login`（JSON + altcha_token），从 Set-Cookie 取会话 Cookie；
/// 3. 用网页会话 Cookie 调 `/home/user/auth/exchange-token` 换 v4 访问令牌，直接保存为网页端凭据（kind=ctweb）；
/// 4. 后续云盘操作走官方 `/home/file/...` 网页接口，不再调用仅限会员的开放接口密钥创建接口。
fn ct_password_login(account: &str, password: &str) -> Result<String, String> {
    let email = account.trim();
    if email.is_empty() || password.is_empty() {
        return Err("请输入城通网盘注册邮箱和密码".into());
    }
    if !email.contains('@') || email.len() > 254 || password.len() > 128 {
        return Err("城通网盘账号密码登录仅支持注册邮箱（请输入完整邮箱地址）".into());
    }
    let ag = ureq::AgentBuilder::new().timeout(Duration::from_secs(25)).build();
    let altcha = ct_altcha_login_token(&ag)?;

    // 1) 新版登录：成功时返回 Set-Cookie（ctfile_session 等）
    let login_url = "https://api.ctfile.com/public/login/login";
    let login_body = json!({
        "email": email,
        "password": password,
        "ref": "/",
        "country": "CN",
        "altcha_token": altcha,
    })
    .to_string();
    let web_headers = [
        ("User-Agent".to_string(), UA_WIN.to_string()),
        ("Content-Type".to_string(), "application/json".to_string()),
        ("Accept".to_string(), "application/json".to_string()),
        ("Origin".to_string(), "https://www.ctfile.com".to_string()),
        ("Referer".to_string(), "https://www.ctfile.com/".to_string()),
    ];
    let (status, txt, set_cookies) = ct_post_capture(&ag, login_url, &web_headers, &login_body)?;
    let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
    let code = ct_code(&v);
    let err_code = val_str(&v, &["error_code"]);
    let msg = val_str(&v, &["message", "msg", "error"]);
    let low = format!("{} {} {}", err_code, msg, txt).to_lowercase();
    if status != 200 || !(code == 200 || code == 0) {
        return Err(if low.contains("login_password_wrong") || low.contains("密码") || low.contains("password") || low.contains("邮箱") || low.contains("email") || low.contains("账号") {
            "城通网盘登录失败，请检查注册邮箱和密码".to_string()
        } else if low.contains("captcha") || low.contains("人机验证") {
            "城通网盘人机验证失败，请重试".to_string()
        } else if low.contains("qrscan") || low.contains("扫码") {
            "该城通网盘账号已开启扫码登录保护，请使用城通网盘 App 扫码登录".to_string()
        } else if low.contains("锁定") || low.contains("locked") || low.contains("失败次数") || low.contains("failed_attempts") {
            "城通网盘登录失败次数过多，账号已暂时锁定，请稍后重试".to_string()
        } else if status == 429 || code == 429 || low.contains("频繁") || low.contains("rate") {
            "城通网盘登录请求过于频繁，请稍后重试".to_string()
        } else if !msg.is_empty() {
            format!("城通网盘登录失败：{}", netdisk_error_reason(status, Some(code), &err_code, &msg, 0))
        } else {
            format!("城通网盘登录失败（HTTP {}，code={}）", status, code)
        });
    }

    // 收集服务端下发的 Cookie（同名取最后一个，避免旧值覆盖新值）
    let mut cookies: Vec<(String, String)> = Vec::new();
    for sc in &set_cookies {
        let pair = sc.split(';').next().unwrap_or("").trim();
        if let Some((k, val)) = pair.split_once('=') {
            let k = k.trim();
            let val = val.trim();
            if k.is_empty() || val.is_empty() || k.contains(['\r', '\n']) || val.contains(['\r', '\n']) {
                continue;
            }
            if let Some(slot) = cookies.iter_mut().find(|(n, _)| n == k) {
                slot.1 = val.to_string();
            } else {
                cookies.push((k.to_string(), val.to_string()));
            }
        }
    }
    if !cookies.iter().any(|(k, _)| k == "ctfile_session") {
        return Err("城通网盘登录成功但未返回会话 Cookie，请稍后重试".into());
    }
    let cookie_header = cookies.iter().map(|(k, val)| format!("{}={}", k, val)).collect::<Vec<_>>().join("; ");

    // 2) 网页会话 Cookie 换 v4 访问令牌
    let v4_headers = [
        ("User-Agent".to_string(), UA_WIN.to_string()),
        ("Content-Type".to_string(), "application/json".to_string()),
        ("Accept".to_string(), "application/json".to_string()),
        ("Origin".to_string(), "https://my.ctfile.com".to_string()),
        ("Referer".to_string(), "https://my.ctfile.com/".to_string()),
        ("Cookie".to_string(), cookie_header.clone()),
    ];
    let exchange_url = "https://api.ctfile.com/home/user/auth/exchange-token";
    let (status2, txt2, _) = ct_post_capture(&ag, exchange_url, &v4_headers, "{}")?;
    let v2: Value = serde_json::from_str(&txt2).unwrap_or(Value::Null);
    let code2 = ct_code(&v2);
    let data2 = v2.get("data").cloned().unwrap_or(Value::Null);
    let bearer = val_str(&data2, &["token", "access_token"]).trim().trim_start_matches("Bearer ").trim().to_string();
    if status2 != 200 || !(code2 == 200 || code2 == 0) || bearer.is_empty() {
        let m2 = val_str(&v2, &["message", "msg", "error"]);
        return Err(if m2.is_empty() {
            format!("城通网盘登录会话换取失败（HTTP {}，code={}）", status2, code2)
        } else {
            format!("城通网盘登录会话换取失败：{}", m2.chars().take(80).collect::<String>())
        });
    }

    // 3) 直接保存网页端 v4 访问令牌（不调用仅限会员的 /home/user/openapi/create）
    let refresh = {
        let rt = val_str(&data2, &["refresh_token"]);
        if rt.is_empty() { val_str(&v2, &["refresh_token"]) } else { rt }
    };
    let expires_in = data2
        .get("expires_in")
        .or_else(|| v2.get("expires_in"))
        .map(|x| x.as_u64().or_else(|| x.as_str().and_then(|s| s.parse().ok())).unwrap_or(0))
        .unwrap_or(0);
    let auth = CtWebAuth {
        token: bearer,
        refresh: refresh.trim().to_string(),
        expires_ms: if expires_in > 0 { now_ms() + expires_in * 1000 } else { 0 },
    };
    Ok(ct_web_cred(&auth))
}

/// 带响应头（Set-Cookie）保留的 POST；HTTP 4xx/5xx 也返回状态码、响应体与响应头。
fn ct_post_capture(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(String, String)],
    body: &str,
) -> Result<(u16, String, Vec<String>), String> {
    let mut req = agent.post(url);
    for (k, v) in headers {
        if !k.is_empty() && !v.is_empty() {
            req = req.set(k, v);
        }
    }
    let resp = match req.send_string(body) {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(e) => return Err(format!("城通网盘请求失败：{}", e)),
    };
    let status = resp.status();
    let set_cookies: Vec<String> = resp.all("set-cookie").into_iter().map(|s| s.to_string()).collect();
    let txt = resp.into_string().map_err(|e| format!("城通网盘响应读取失败：{}", e))?;
    Ok((status, txt, set_cookies))
}

fn ct_hex_bytes(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if s.len() % 2 != 0 || s.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let hi = (b[i] as char).to_digit(16)?;
        let lo = (b[i + 1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
        i += 2;
    }
    Some(out)
}

/// 求解城通网页登录的 Altcha 挑战（PBKDF2/SHA-256 PoW），返回可直接提交的 altcha_token。
fn ct_altcha_login_token(agent: &ureq::Agent) -> Result<String, String> {
    use std::num::NonZeroU32;
    let url = "https://api.ctfile.com/public/captcha/altcha?act=login";
    let headers = [
        ("User-Agent".to_string(), UA_WIN.to_string()),
        ("Accept".to_string(), "application/json".to_string()),
        ("Origin".to_string(), "https://www.ctfile.com".to_string()),
        ("Referer".to_string(), "https://www.ctfile.com/".to_string()),
    ];
    let (status, txt) = http_raw_any(agent, "GET", url, &headers, None)?;
    if status != 200 {
        return Err(format!("城通网盘人机验证加载失败（HTTP {}）", status));
    }
    let v: Value = serde_json::from_str(&txt).map_err(|_| "城通网盘人机验证响应解析失败".to_string())?;
    let p = v.get("parameters").filter(|x| x.is_object()).ok_or_else(|| "城通网盘人机验证挑战缺失".to_string())?;
    let signature = val_str(&v, &["signature"]);
    let algorithm = val_str(p, &["algorithm"]);
    if signature.is_empty() || !algorithm.eq_ignore_ascii_case("PBKDF2/SHA-256") {
        return Err(format!("城通网盘人机验证算法不受支持（{}）", if algorithm.is_empty() { "空" } else { &algorithm }));
    }
    let cost = p.get("cost").and_then(|x| x.as_u64()).unwrap_or(1200);
    let key_len = p.get("keyLength").and_then(|x| x.as_u64()).unwrap_or(32) as usize;
    if !(1..=1_000_000).contains(&cost) || !(16..=64).contains(&key_len) {
        return Err("城通网盘人机验证参数异常".into());
    }
    let nonce = ct_hex_bytes(&val_str(p, &["nonce"])).ok_or_else(|| "城通网盘人机验证 nonce 无效".to_string())?;
    let salt = ct_hex_bytes(&val_str(p, &["salt"])).ok_or_else(|| "城通网盘人机验证 salt 无效".to_string())?;
    let prefix_hex = val_str(p, &["keyPrefix"]).to_lowercase();
    let prefix = ct_hex_bytes(&prefix_hex).ok_or_else(|| "城通网盘人机验证 keyPrefix 无效".to_string())?;
    if prefix.is_empty() || prefix.len() > key_len {
        return Err("城通网盘人机验证目标前缀无效".into());
    }
    let iterations = NonZeroU32::new(cost as u32).ok_or_else(|| "城通网盘人机验证 cost 无效".to_string())?;
    let mut out = vec![0u8; key_len];
    let mut counter: u32 = 0;
    let mut password = Vec::with_capacity(nonce.len() + 4);
    loop {
        password.clear();
        password.extend_from_slice(&nonce);
        password.extend_from_slice(&counter.to_be_bytes());
        ring::pbkdf2::derive(ring::pbkdf2::PBKDF2_HMAC_SHA256, iterations, &salt, &password, &mut out);
        if out[..prefix.len()].eq_ignore_ascii_case(&prefix) {
            break;
        }
        counter = counter.wrapping_add(1);
        if counter > 20_000_000 {
            return Err("城通网盘人机验证求解超时，请重试".into());
        }
    }
    let payload = json!({
        "challenge": {
            "parameters": p,
            "signature": signature,
        },
        "solution": {
            "counter": counter,
            "derivedKey": hex_of(&out),
            "time": 0,
        }
    });
    Ok(b64_encode(payload.to_string().as_bytes()))
}

/// 123 云盘设备标识（`loginuuid` 头，32 位十六进制；持久化，跨启动不变）
fn p123_device_uuid() -> String {
    let path = crate::util::appdata_dir().join("pan123_device.txt");
    if let Ok(s) = std::fs::read_to_string(&path) {
        let t = s.trim().to_string();
        if t.len() == 32 && t.chars().all(|c| c.is_ascii_hexdigit()) {
            return t.to_lowercase();
        }
    }
    let seed = format!("{}-{}-{}", now_secs(), now_ms(), std::process::id());
    let a = md5_hex(&format!("{}-a", seed));
    let b = md5_hex(&format!("{}-b", seed));
    let u = format!("{}{}", &a[..16], &b[..16]);
    let _ = std::fs::write(&path, &u);
    u
}

fn p123_password_login(account: &str, password: &str) -> Result<String, String> {
    let passport = account.trim();
    if passport.is_empty() || password.is_empty() {
        return Err("请输入 123 云盘账号和密码".into());
    }
    if passport.len() > 254 || password.len() > 256 {
        return Err("账号或密码过长".into());
    }
    let ag = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).build();
    let uuid = p123_device_uuid();
    let body = json!({"passport": passport, "password": password, "remember": false}).to_string();
    let h = vec![
        hdr("platform", "web"),
        hdr("app-version", "132"),
        hdr("loginuuid", &uuid),
        hdr("Origin", "https://user.123pan.cn"),
        hdr("Referer", "https://user.123pan.cn/"),
        hdr("User-Agent", UA_WIN),
        hdr("Accept", "application/json, text/plain, */*"),
        hdr("Content-Type", "application/json;charset=UTF-8"),
    ];
    let (st, txt, _, _) = http_any(&ag, "POST", "https://user.123pan.cn/api/user/sign_in", &h, Some(&body))?;
    let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
    let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(-1);
    let token = val_str(v.get("data").unwrap_or(&Value::Null), &["token"]);
    if st == 200 && code == 200 && !token.is_empty() && token.len() <= 16384 && !token.contains(['\r', '\n', '\0']) {
        return Ok(token);
    }
    // 不直接回显服务端原文（可能把账号甚至密码回显出来），只做分类提示
    let m = val_str(&v, &["message", "msg"]).to_lowercase();
    let has = |keys: &[&str]| keys.iter().any(|k| m.contains(k));
    let msg = if st == 429 || code == 429 || has(&["频繁", "频率", "次数", "稍后"]) {
        "123 登录请求过于频繁，请稍后重试"
    } else if has(&["验证码", "滑块", "安全验证", "验证失败", "captcha", "verify"]) {
        "123 要求额外安全验证，请改用网页登录完成验证"
    } else if st >= 500 {
        "123 登录服务暂时不可用，请稍后重试"
    } else if has(&["冻结", "封禁", "封停", "注销", "禁用"]) {
        "123 账号暂时不可登录，请先在官方客户端检查账号状态"
    } else {
        "123 登录失败，请检查账号和密码后重试"
    };
    Err(msg.to_string())
}

/// 蓝奏云人机校验 Cookie `acw_sc__v2` 计算：arg1 按固定位置重排后与固定掩码逐字节异或
fn lz_acw_sc_v2(arg1: &str) -> String {
    const POS: [usize; 40] = [
        15, 35, 29, 24, 33, 16, 1, 38, 10, 9, 19, 31, 40, 27, 22, 23, 25, 13, 6, 11, 39, 18, 20, 8, 14, 21, 32, 26, 2, 30,
        7, 4, 17, 5, 3, 28, 34, 37, 12, 36,
    ];
    const MASK: &str = "3000176000856006061501533003690027800375";
    let bytes = arg1.as_bytes();
    if bytes.len() != 40 {
        return String::new();
    }
    let mut u = vec![b'0'; 40];
    for (x, &b) in bytes.iter().enumerate() {
        for (z, &p) in POS.iter().enumerate() {
            if p == x + 1 {
                u[z] = b;
            }
        }
    }
    let s = String::from_utf8_lossy(&u).to_string();
    let mut out = String::new();
    let mut i = 0;
    while i + 2 <= s.len() && i + 2 <= MASK.len() {
        let a = u8::from_str_radix(&s[i..i + 2], 16).unwrap_or(0);
        let b = u8::from_str_radix(&MASK[i..i + 2], 16).unwrap_or(0);
        out.push_str(&format!("{:02x}", a ^ b));
        i += 2;
    }
    out
}

fn lz_password_login(account: &str, password: &str) -> Result<String, String> {
    let name = account.trim();
    if name.is_empty() || password.is_empty() {
        return Err("请输入蓝奏云账号和密码".into());
    }
    let ag = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).redirects(0).build();
    let mut jar = CookieJar::default();
    let acc_host = "accounts.woozooo.com";
    let acc_url = "https://accounts.woozooo.com/accounts.php";
    let form = lz_form(&[
        ("task", "uselogin"),
        ("username", name),
        ("password", password),
        ("ref", "pc.woozooo.com"),
    ]);
    let arg_re = regex::Regex::new(r#"arg1\s*=\s*'([0-9A-Fa-f]{40})'"#).unwrap();
    let mut body = String::new();
    for attempt in 0..5 {
        let h = vec![
            hdr("Cookie", &jar.header(acc_host)),
            hdr("User-Agent", LZ_WEB_UA),
            hdr("Origin", "https://accounts.woozooo.com"),
            hdr("Referer", "https://accounts.woozooo.com/accounts.php?action=login&ref=pc.woozooo.com"),
            hdr("X-Requested-With", "XMLHttpRequest"),
            hdr("Accept", "application/json, text/javascript, */*; q=0.01"),
            hdr("Content-Type", "application/x-www-form-urlencoded"),
        ];
        let (st, txt, sets, _loc) = http_any(&ag, "POST", acc_url, &h, Some(&form))?;
        jar.store(acc_host, &sets);
        body = txt;
        if body.contains("arg1=") && !body.contains("\"zt\"") {
            if let Some(c) = arg_re.captures(&body) {
                let plain = lz_acw_sc_v2(&c[1]);
                if !plain.is_empty() {
                    jar.set(acc_host, "acw_sc__v2", &plain);
                    if attempt < 4 {
                        continue;
                    }
                }
            }
        }
        let _ = st;
        break;
    }
    let json: Value = serde_json::from_str(&body).map_err(|_| "蓝奏云登录失败，请稍后重试".to_string())?;
    if val_str(&json, &["zt"]) != "1" {
        let m = val_str(&json, &["msgs"]);
        return Err(if m.is_empty() {
            "蓝奏云登录失败，请检查账号密码".into()
        } else {
            format!("蓝奏云登录失败：{}", m.chars().take(60).collect::<String>())
        });
    }
    // 成功响应里的 msgs 是中转鉴权 URL：带着 Cookie 跟随跳转，沿途收集下发的新 Cookie
    let msgs = val_str(&json, &["msgs"]);
    if msgs.starts_with("http") {
        let mut cur = msgs;
        for _ in 0..6 {
            let host = url_host(&cur);
            let h = vec![
                hdr("Cookie", &jar.header(&host)),
                hdr("User-Agent", LZ_WEB_UA),
                hdr("Referer", "https://accounts.woozooo.com/"),
            ];
            let (_, _, sets, loc) = http_any(&ag, "GET", &cur, &h, None)?;
            jar.store(&host, &sets);
            if loc.is_empty() {
                break;
            }
            if loc.starts_with("http") {
                cur = loc;
            } else if let Some(rest) = loc.strip_prefix("//") {
                cur = format!("https://{}", rest);
            } else {
                cur = format!("https://{}{}", host, if loc.starts_with('/') { loc } else { format!("/{}", loc) });
            }
        }
    }
    // 再访问一次文件页：取到/固定 PHPSESSID（vei 与该会话绑定，后续 doupload 需同一会话）
    let pc_host = "pc.woozooo.com";
    let h = vec![
        hdr("Cookie", &jar.header(pc_host)),
        hdr("User-Agent", LZ_WEB_UA),
        hdr("Referer", "https://pc.woozooo.com/mydisk.php"),
    ];
    if let Ok((_, _, sets, _)) = http_any(&ag, "GET", "https://pc.woozooo.com/mydisk.php?item=files&action=index", &h, None) {
        jar.store(pc_host, &sets);
    }
    let cookie = jar.header(pc_host);
    if !cookie.contains("ylogin") || !cookie.contains("phpdisk_info") {
        return Err("蓝奏云登录未获取到有效凭据，请重试".into());
    }
    Ok(cookie)
}

/// 账号脱敏展示：手机号 138****1234、邮箱 a***@x.com，其余保留首尾字符
pub fn mask_account(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = t.chars().collect();
    if t.contains('@') {
        let mut it = t.splitn(2, '@');
        let name = it.next().unwrap_or("");
        let domain = it.next().unwrap_or("");
        let first: String = name.chars().take(1).collect();
        if first.is_empty() {
            return format!("***@{}", domain);
        }
        return format!("{}***@{}", first, domain);
    }
    if chars.len() == 11 && chars.iter().all(|c| c.is_ascii_digit()) {
        let head: String = chars[..3].iter().collect();
        let tail: String = chars[7..].iter().collect();
        return format!("{}****{}", head, tail);
    }
    if chars.len() <= 2 {
        return format!("{}*", chars.first().map(|c| c.to_string()).unwrap_or_default());
    }
    let head: String = chars[..1].iter().collect();
    let tail: String = chars[chars.len() - 1..].iter().collect();
    format!("{}***{}", head, tail)
}

/// 是否为未脱敏的中国大陆手机号（支持 +86 / 86 前缀与空格、短横线分隔）
pub fn raw_phone_digits(s: &str) -> Option<String> {
    let compact: String = s
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '(' | ')'))
        .collect();
    let d = if let Some(x) = compact.strip_prefix("+86") {
        x
    } else if compact.len() == 13 && compact.starts_with("86") {
        &compact[2..]
    } else {
        compact.as_str()
    };
    if d.len() == 11 && d.starts_with('1') && d.chars().all(|c| c.is_ascii_digit()) {
        Some(d.to_string())
    } else {
        None
    }
}

/// 若字符串是未脱敏手机号则脱敏为 `138****1234`，否则原样返回（去首尾空白）
pub fn mask_raw_phone(s: &str) -> String {
    match raw_phone_digits(s) {
        Some(d) => mask_account(&d),
        None => s.trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_works() {
        assert_eq!(md5_hex("abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(md5_hex(""), "d41d8cd98f00b204e9800998ecf8427e");
    }

    #[test]
    fn b64_works() {
        assert_eq!(b64_encode(b"hello"), "aGVsbG8=");
        assert_eq!(String::from_utf8(b64_decode("aGVsbG8=").unwrap()).unwrap(), "hello");
    }

    #[test]
    fn crc_and_civil_work() {
        assert!(!crc32_hex("1234567890").is_empty());
        let (y, m, d, h, mi, _) = civil(0);
        assert_eq!((y, m, d, h, mi), (1970, 1, 1, 0, 0));
    }

    #[test]
    fn qk_capacity_error_is_friendly() {
        let v: Value = serde_json::from_str(
            r#"{"status":400,"code":32003,"message":"capacity limit[0]","req_id":"3519x8-2c1a4bb29f32d5","timestamp":"1798881059","metadata":{"missing_capacity":"1885110331"}}"#,
        )
        .unwrap();
        let m = qk_msg(&v);
        assert!(m.contains("空间不足"), "{}", m);
        assert!(m.contains("1.76 GB"), "{}", m);
        assert!(m.contains("清理网盘"), "{}", m);
    }

    #[test]
    fn beautify_drive_error_cases() {
        // 平台前缀 + 原始 JSON，且被截断
        let e = r#"夸克网盘上传失败（HTTP 400）：{"status":400,"code":32003,"message":"capacity limit[0]","metadata":{"missing_capacity":"1885110331"}}"#;
        let b = beautify_drive_error(e.into());
        assert!(b.contains("空间不足") && b.contains("1.76 GB"), "{}", b);
        assert!(!b.contains("{"), "{}", b);

        // 纯 HTML 错误页不暴露源码
        let h = netdisk_http_error(502, "<html><body><h1>502 Bad Gateway</h1><a href=x>nginx</a></body></html>");
        assert!(!h.contains("<") && !h.contains("nginx"), "{}", h);
        assert!(h.contains("服务器") || h.contains("稍后"), "{}", h);

        // 常见状态分类
        let unauth = netdisk_http_error(401, r#"{"code":401,"message":"unauthorized"}"#);
        assert!(unauth.contains("登录"), "{}", unauth);
        let limited = netdisk_http_error(429, "too many requests");
        assert!(limited.contains("频繁") || limited.contains("稍后"), "{}", limited);
        let notfound = netdisk_http_error(404, "not found");
        assert!(notfound.contains("不存在") || notfound.contains("未找到"), "{}", notfound);

        // 传输错误可读化，已可读文案保持原样
        let t = friendly_transport_error("https://x: Connection timed out");
        assert!(t.contains("超时"), "{}", t);
        assert_eq!(beautify_drive_error("空间不足，请清理网盘后重试".into()), "空间不足，请清理网盘后重试");

        // 截断 JSON 也能提取错误码
        let trunc = r#"{"status":400,"code":31001,"message":"token expired"#;
        let bt = beautify_drive_error(trunc.into());
        assert!(bt.contains("登录"), "{}", bt);

        // 会员限制提示可读化，不直接拼接原始字段
        let vip = netdisk_error_reason(400, Some(400), "", "开放接口仅限会员使用，请先开通会员", 0);
        assert!(vip.contains("会员") && vip.contains("开通"), "{}", vip);
        assert!(!vip.contains("服务返回"), "{}", vip);
    }

    #[test]
    fn qk_cookie_refresh_helpers() {
        let raw = "__pus=p1; __puus=old; b-user-id=u1";
        let base = cookie_strip(raw, "__puus");
        assert_eq!(base, "__pus=p1; b-user-id=u1");
        let merged = cookie_merge(
            raw,
            &[
                "__puus=new; Path=/; Max-Age=259200; HttpOnly".to_string(),
                "ctoken=c2; Path=/".to_string(),
            ],
        );
        assert_eq!(merged, "__pus=p1; __puus=new; b-user-id=u1; ctoken=c2");
        // 服务端下发过期指令时移除对应项
        let dropped = cookie_merge("a=1; __puus=old; b=2", &["__puus=; Max-Age=0".to_string()]);
        assert_eq!(dropped, "a=1; b=2");
    }

    #[test]
    fn mask_account_works() {
        assert_eq!(mask_account("13800001234"), "138****1234");
        assert_eq!(mask_account("alice@example.com"), "a***@example.com");
        assert_eq!(mask_account("张小明"), "张***明");
        assert_eq!(mask_account(""), "");
    }

    #[test]
    fn mask_raw_phone_works() {
        assert_eq!(mask_raw_phone("13456884664"), "134****4664");
        assert_eq!(mask_raw_phone("+86 134-5688-4664"), "134****4664");
        assert_eq!(mask_raw_phone("8613456884664"), "134****4664");
        assert_eq!(mask_raw_phone("134****4664"), "134****4664");
        assert_eq!(mask_raw_phone("轨迹"), "轨迹");
        assert_eq!(mask_raw_phone("1380000123"), "1380000123");
    }

    #[test]
    fn lanzou_acw_sc_v2_vector() {
        assert_eq!(lz_acw_sc_v2("0123456789ABCDEF0123456789ABCDEF01234567"), "d2c7186598ab1a508a4f6064e4fa746323ab17c6");
        assert_eq!(lz_acw_sc_v2("short"), "");
    }

    #[test]
    fn parse_lanzou_profile_unlimited_and_finite_quota() {
        let html = r##"<span id="phone_id">134****4664</span>
            <div class="mf"><div class="mf1">云存储统计: </div>
            <!--<div class="mf2"><img src="images/ds.gif" /> 已用 <font>0.0 B</font> / 不限 (<b> 0% </b>)</div>-->
            <div class="mf2"><img src="images/ds.gif" /> 已用 <font color="#FF8800" size="5">不限</font> / 不限 (<b> 0% </b>)</div></div>
            <div class="mf"><div class="mf1">存储空间: </div><div class="mf2">不限制</div></div>"##;
        let (name, used, total, unlimited) = parse_lz_profile(html);
        assert_eq!(name, "134****4664");
        assert_eq!(used, None);
        assert_eq!(total, None);
        assert!(unlimited);

        let finite = r#"<span id="phone_id">138****0000</span>
            <div class="mf"><div class="mf1">云存储统计: </div>
            <div class="mf2"><img src="images/ds.gif" /> 已用 <font>1.50 GB</font> / 10 GB (<b> 15% </b>)</div></div>"#;
        let (name, used, total, unlimited) = parse_lz_profile(finite);
        assert_eq!(name, "138****0000");
        assert_eq!(used, Some(1610612736));
        assert_eq!(total, Some(10737418240));
        assert!(!unlimited);
        assert_eq!(parse_lz_quota_text("已用 12 MB / 不限 ( 0% )"), (Some(12 * 1024 * 1024), None, true));
    }

    #[test]
    fn aliyun_and_lanzou_report_quota() {
        assert!(supports_quota_info(Platform::Aliyun));
        assert!(supports_quota_info(Platform::Lanzou));
    }

    #[test]
    fn sanitize_component_works() {
        assert_eq!(sanitize_component("资料 2026"), "资料 2026");
        assert_eq!(sanitize_component("a/b\\c:d*e?f"), "a_b_c_d_e_f");
        assert_eq!(sanitize_component(".."), "_");
        assert_eq!(sanitize_component("tail. "), "tail");
        assert_eq!(sanitize_component("CON"), "_CON");
        assert_eq!(sanitize_component(""), "_");
    }

    #[test]
    fn baidu_username_shapes() {
        let obj: Value = serde_json::from_str(r#"{"errno":0,"result":{"username":"张三"}}"#).unwrap();
        assert_eq!(baidu_pick_username(&obj), "张三");
        let kv: Value = serde_json::from_str(r#"{"errno":0,"result":[{"key":"username","value":"李四"}]}"#).unwrap();
        assert_eq!(baidu_pick_username(&kv), "李四");
        let arr: Value = serde_json::from_str(r#"{"errno":0,"result":[{"username":"王五"}]}"#).unwrap();
        assert_eq!(baidu_pick_username(&arr), "王五");
        let ls: Value = serde_json::from_str(r#"{"errno":0,"login_info":{"username":"赵六"}}"#).unwrap();
        assert_eq!(baidu_pick_username(&ls), "赵六");
        let none: Value = serde_json::from_str(r#"{"errno":-6,"result":[]}"#).unwrap();
        assert_eq!(baidu_pick_username(&none), "");
        // bdstoken：gettemplatevariable 对象 / 数组 与 loginStatus 的 login_info.bdstoken 都能取到
        let t1: Value = serde_json::from_str(r#"{"errno":0,"result":{"bdstoken":"abc123"}}"#).unwrap();
        assert_eq!(baidu_pick_field(&t1, &["bdstoken"]), "abc123");
        let t2: Value = serde_json::from_str(r#"{"errno":0,"result":[{"key":"bdstoken","value":"def456"}]}"#).unwrap();
        assert_eq!(baidu_pick_field(&t2, &["bdstoken"]), "def456");
        let t3: Value = serde_json::from_str(r#"{"errno":0,"login_info":{"username":"u","bdstoken":"ghi789"}}"#).unwrap();
        assert_eq!(baidu_pick_field(&t3, &["bdstoken"]), "ghi789");
        assert_eq!(baidu_pick_field(&none, &["bdstoken"]), "");
    }

    #[test]
    fn baidu_cookie_jar_and_redirect() {
        let mut jar: Vec<(String, String)> = vec![("BDUSS".into(), "old".into()), ("STOKEN".into(), "s".into())];
        // 新增（HttpOnly 的 PANPSC 由 Set-Cookie 下发）
        assert!(cookie_jar_apply(&mut jar, "PANPSC=abc123; Path=/; Domain=pan.baidu.com; HttpOnly"));
        assert!(jar.iter().any(|(k, v)| k == "PANPSC" && v == "abc123"));
        // 覆盖同名
        assert!(cookie_jar_apply(&mut jar, "BDUSS=newv; path=/; domain=.baidu.com"));
        assert_eq!(jar.iter().find(|(k, _)| k == "BDUSS").unwrap().1, "newv");
        // 删除型指令（过期）应移除而不是写入空值
        cookie_jar_apply(&mut jar, "PANPSC=; expires=Fri, 01-Apr-1900 00:00:00 GMT; path=/; domain=pan.baidu.com; HttpOnly");
        assert!(!jar.iter().any(|(k, _)| k == "PANPSC"));
        let h = cookie_jar_header(&jar);
        assert!(h.contains("BDUSS=newv") && h.contains("STOKEN=s"));
        // Location 解析
        assert_eq!(resolve_location("https://pan.baidu.com/", "https://passport.baidu.com/v3/login"), "https://passport.baidu.com/v3/login");
        assert_eq!(resolve_location("https://pan.baidu.com/", "/?_at_=123"), "https://pan.baidu.com/?_at_=123");
        assert_eq!(resolve_location("https://pan.baidu.com/", "/disk/main?_at_=1"), "https://pan.baidu.com/disk/main?_at_=1");
        assert_eq!(resolve_location("https://pan.baidu.com/x/y", "z?q=1"), "https://pan.baidu.com/x/z?q=1");
        assert_eq!(resolve_location("https://pan.baidu.com/", "//passport.baidu.com/a"), "https://passport.baidu.com/a");
    }

    #[test]
    fn chengtong_credential_and_ids() {
        assert_eq!(ct_session("abc123"), "abc123");
        assert_eq!(ct_session("session=xyz&foo=1"), "xyz");
        assert_eq!(ct_session(r#"{"session":"s-json"}"#), "s-json");
        assert_eq!(ct_session("Bearer tok"), "tok");
        assert_eq!(ct_plain_id("d0"), "0");
        assert_eq!(ct_plain_id("d123"), "123");
        assert_eq!(ct_plain_id("f456"), "456");
        assert_eq!(ct_plain_id(""), "0");
        assert_eq!(ct_plain_id("456"), "456");
        let web = r#"{"kind":"ctweb","token":"Bearer eyJhbGciOiJIUzI1NiJ9.abc.def","refresh_token":"rt-1234567890","expires_ms":1893456000000}"#;
        let a = ct_web_auth(web).expect("ctweb credential");
        assert_eq!(a.token, "eyJhbGciOiJIUzI1NiJ9.abc.def");
        assert_eq!(a.refresh, "rt-1234567890");
        assert_eq!(a.expires_ms, 1893456000000);
        // 网页端凭据不能再被当成开放接口 session 发给 rest.ctfile.com
        assert_eq!(ct_session(web), "");
        assert!(supports_password_login(Platform::Chengtong));
        assert!(crate::weblogin::spec_for("chengtong").is_some());
    }

    #[test]
    fn guangya_and_webdav_credentials() {
        let c = gy_parse(r#"{"access_token":"a1","refresh_token":"r1","device_id":"0123456789abcdef0123456789abcdef","client_id":"cid"}"#);
        assert_eq!(c.access, "a1");
        assert_eq!(c.refresh, "r1");
        assert_eq!(c.device, "0123456789abcdef0123456789abcdef");
        assert_eq!(c.client, "cid");
        let c2 = gy_parse("access_token=aa; refresh_token=bb");
        assert_eq!(c2.access, "aa");
        assert_eq!(c2.refresh, "bb");
        assert_eq!(c2.client, GY_DEFAULT_CLIENT);
        assert_eq!(c2.device.len(), 32);
        assert_eq!(platform_of_key("guangya"), Some(Platform::Guangya));
        assert_eq!(platform_of_key("webdav"), Some(Platform::Webdav));
        assert_eq!(key_of(Platform::Guangya), "guangya");
        assert_eq!(key_of(Platform::Webdav), "webdav");

        let cfg = webdav_config("dav.example.com", "u", "p");
        assert!(cfg.is_err());
        let cfg = webdav_config("https://dav.example.com/dav", "u", "p").unwrap();
        let (u, usr, pw, name) = webdav_prefill(&cfg);
        assert_eq!(u, "https://dav.example.com/dav/");
        assert_eq!(usr, "u");
        assert_eq!(pw, "p");
        assert!(name.is_empty());
        assert!(webdav_prefill("bad").0.is_empty());
        // 自定义名称保存与回填
        let named = webdav_config_named("https://dav.example.com/dav", "u", "p", "家里的 NAS").unwrap();
        assert_eq!(webdav_prefill(&named).3, "家里的 NAS");
        assert_eq!(webdav_identity(&named), "https://dav.example.com/dav");
        // 自动识别服务器名称
        assert_eq!(webdav_server_label("https://dav.jianguoyun.com/dav/"), "坚果云");
        assert_eq!(webdav_server_label("http://192.168.1.5:5005/"), "192.168.1.5:5005");
        assert_eq!(webdav_server_label("https://nas.example.com:5006/dav/team"), "nas.example.com:5006/dav/team");
        assert_eq!(webdav_server_label("https://cloud.example.com/"), "cloud.example.com");
        let d = dav_parse(r#"{"url":"https://dav.jianguoyun.com/dav","username":"u@example.com","password":"p"}"#).unwrap();
        assert_eq!(d.base, "https://dav.jianguoyun.com/dav/");
        assert_eq!(d.user, "u@example.com");
        assert!(dav_parse("not json").is_err());
        assert!(dav_parse(r#"{"url":"dav.example.com","username":"u","password":"p"}"#).is_err());
        assert_eq!(dav_child_url(&d, "", "资料 2026"), "https://dav.jianguoyun.com/dav/%E8%B5%84%E6%96%99%202026");
        assert_eq!(dav_child_url(&d, "/dav/sub/", "a.txt"), "https://dav.jianguoyun.com/dav/sub/a.txt");
        assert_eq!(dav_url(&d, "/dav/a%20b.txt"), "https://dav.jianguoyun.com/dav/a%20b.txt");
        assert_eq!(dav_path_of("https://dav.jianguoyun.com/dav/a%20b/"), "/dav/a b");
        assert_eq!(dav_unquote("%E8%B5%84%E6%96%99+1"), "资料+1");
        assert_eq!(dav_unescape("a &amp; b &lt; c"), "a & b < c");
        // RFC 1123 GMT 时间
        assert_eq!(dav_parse_time("Mon, 28 Dec 2026 00:00:00 GMT"), 1798416000);
        let xml = r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response><d:response><d:href>/dav/sub/</d:href><d:propstat><d:prop><d:displayname>子目录</d:displayname><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response><d:response><d:href>/dav/a%20b.txt</d:href><d:propstat><d:prop><d:displayname>a b.txt</d:displayname><d:resourcetype/><d:getcontentlength>123</d:getcontentlength><d:getlastmodified>Mon, 28 Dec 2026 00:00:00 GMT</d:getlastmodified></d:prop></d:propstat></d:response></d:multistatus>"#;
        let blocks = dav_blocks(xml);
        assert_eq!(blocks.len(), 3);
        assert!(dav_is_collection(&blocks[1]));
        assert!(!dav_is_collection(&blocks[2]));
        assert_eq!(dav_tag(&blocks[2], "getcontentlength").trim(), "123");
    }

    #[test]
    fn supports_password_login_platforms() {
        assert!(supports_password_login(Platform::Pan123));
        assert!(supports_password_login(Platform::Lanzou));
        assert!(supports_password_login(Platform::Chengtong));
        assert!(!supports_password_login(Platform::Quark));
        assert!(!supports_password_login(Platform::Xunlei));
    }

    #[test]
    fn streaming_md5_matches_oneshot() {
        let data: Vec<u8> = (0..200_000usize).map(|i| (i * 31 + 7) as u8).collect();
        for len in [0usize, 1, 55, 56, 57, 63, 64, 65, 119, 120, 128, 1000, 199_999] {
            let mut c = Md5Ctx::new();
            for chunk in data[..len].chunks(777) {
                c.update(chunk);
            }
            assert_eq!(hex_of(&c.finish()), hex_of(&md5(&data[..len])), "len {}", len);
        }
    }

    #[test]
    fn oss_http_date_works() {
        assert_eq!(oss_http_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        // 2026-12-28 00:00:00 UTC 是星期一
        assert_eq!(oss_http_date(1798416000), "Mon, 28 Dec 2026 00:00:00 GMT");
    }

    #[test]
    fn entry_mtime_parses_platform_formats() {
        // 2026-12-28 10:30:00 北京时间 = 2026-12-28 02:30:00 UTC
        let expect = days_from_civil(2026, 12, 28) * 86400 + 2 * 3600 + 30 * 60;
        // 夸克：毫秒数字
        assert_eq!(json_time_secs(&json!(1798425000000i64)), expect);
        // 百度 / 115：秒数字
        assert_eq!(json_time_secs(&json!(1798425000i64)), expect);
        // 123 / 139：本地时间字符串（按北京时间）
        assert_eq!(parse_time_str("2026-12-28 10:30:00"), expect);
        // 迅雷：带 Z 的 ISO 8601（UTC）
        assert_eq!(parse_time_str("2026-12-28T02:30:00Z"), expect);
        assert_eq!(parse_time_str("2026-12-28T02:30:00.000Z"), expect);
        // 带显式时区偏移
        assert_eq!(parse_time_str("2026-12-28T10:30:00+08:00"), expect);
        assert_eq!(parse_time_str("2026-12-27T21:30:00-05:00"), expect);
        // 异常 / 未知输入返回 0
        assert_eq!(parse_time_str(""), 0);
        assert_eq!(parse_time_str("昨日"), 0);
        assert_eq!(json_time_secs(&Value::Null), 0);
        // entry_mtime 按优先级取第一个有效字段
        let it = json!({"local_mtime": 0, "server_mtime": 1798425000i64, "updated_at": 1});
        assert_eq!(entry_mtime(&it, &["local_mtime", "server_mtime", "updated_at"]), expect);
    }

    /// 真实账号列目录冒烟（默认忽略；显式运行：`SH_LIVE_LIST=quark,uc,baidu,xunlei cargo test live_list_mtime_smoke -- --ignored --nocapture`）
#[test]
#[ignore]
fn live_list_mtime_smoke() {
    let _ = yunx::load_login();
    let which = std::env::var("SH_LIVE_LIST").unwrap_or_else(|_| "quark,uc,baidu,xunlei".into());
    for (key, p) in [
        ("quark", Platform::Quark),
        ("uc", Platform::Uc),
        ("baidu", Platform::Baidu),
        ("xunlei", Platform::Xunlei),
    ] {
        if !which.split(',').any(|x| x.trim() == key) {
            continue;
        }
        match drive_list(p, "") {
            Ok(list) => {
                let with_time = list.iter().filter(|e| e.mtime > 0).count();
                println!("[{}] entries={} with_mtime={}", key, list.len(), with_time);
                for e in list.iter().take(6) {
                    println!("    {} dir={} size={} mtime={} ({})", e.name, e.is_dir, e.size, e.mtime, parse_time_str(&e.mtime.to_string()));
                }
                assert!(!list.is_empty(), "{} 根目录为空", key);
                assert!(with_time > 0, "{} 列表项未解析到更新时间字段", key);
            }
            Err(e) => println!("[{}] 跳过：{}", key, e),
        }
    }
}

#[test]
    fn preview_kind_by_extension() {
        assert_eq!(preview_kind("照片.JPG"), Some("图片"));
        assert_eq!(preview_kind("界面预览.png"), Some("图片"));
        assert_eq!(preview_kind("movie.mp4"), Some("视频"));
        assert_eq!(preview_kind("mv.mkv"), Some("视频"));
        assert_eq!(preview_kind("voice.mp3"), Some("音频"));
        assert_eq!(preview_kind("说明书.pdf"), Some("文档"));
        assert_eq!(preview_kind("report.docx"), Some("文档"));
        assert_eq!(preview_kind("README.md"), Some("文档"));
        assert!(is_previewable("demo.webp"));
        // 不可预览：安装包 / 压缩包 / 无扩展名 / 文件夹典型名称
        assert_eq!(preview_kind("PowerToysSetup-0.103.3551.0-x64.exe"), None);
        assert_eq!(preview_kind("设计稿备份.zip"), None);
        assert_eq!(preview_kind("7z.7z"), None);
        assert_eq!(preview_kind("Makefile"), None);
        assert!(!is_previewable("安装包.msi"));
    }

    /// 真实账号预览冒烟（默认忽略；上传 1x1 PNG → 列目录 → 取直链下载到预览缓存 → 校验字节 → 清理）
/// 显式运行：`SH_LIVE_PREVIEW=quark cargo test live_preview_smoke -- --ignored --nocapture`
#[test]
#[ignore]
fn live_preview_smoke() {
    let _ = yunx::load_login();
    let which = std::env::var("SH_LIVE_PREVIEW").unwrap_or_else(|_| "quark".into());
    let png = b64_decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
        .expect("解码示例 PNG");
    for (key, p) in [("quark", Platform::Quark), ("uc", Platform::Uc), ("baidu", Platform::Baidu)] {
        if !which.split(',').any(|x| x.trim() == key) {
            continue;
        }
        let name = format!("sh_preview_smoke_{}.png", now_secs());
        let local = std::env::temp_dir().join(&name);
        let _ = std::fs::write(&local, &png);
        if let Err(e) = drive_upload(p, "", &local, &name, &mut |_| {}, &|| false) {
            println!("[{}] 跳过（上传失败）：{}", key, e);
            let _ = std::fs::remove_file(&local);
            continue;
        }
        // 列表接口有短暂缓存，轮询等待新文件出现
        let mut entry: Option<Entry> = None;
        for _ in 0..16 {
            if let Ok(list) = drive_list(p, "") {
                if let Some(e) = list.into_iter().find(|e| e.name == name) {
                    entry = Some(e);
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let dest = std::env::temp_dir().join(format!("sh_preview_smoke_out_{}.png", key));
        let _ = std::fs::remove_file(&dest);
        let res = (|| -> Result<(), String> {
            let e = entry.ok_or_else(|| "上传后未在列表中找到测试文件".to_string())?;
            assert_eq!(preview_kind(&e.name), Some("图片"));
            let n = drive_preview_fetch(p, &e, &dest)?;
            assert_eq!(n as usize, png.len(), "预览缓存大小不一致");
            assert_eq!(std::fs::read(&dest).map_err(|x| x.to_string())?, png);
            drive_delete(p, &e)?;
            Ok(())
        })();
        let _ = std::fs::remove_file(&local);
        let _ = std::fs::remove_file(&dest);
        match res {
            Ok(()) => println!("[{}] 预览下载校验并清理成功", key),
            Err(e) => panic!("[{}] 预览冒烟失败：{}", key, e),
        }
    }
}

fn live_cookie(key: &str) -> String {
        let p = std::env::var("APPDATA").ok().map(|d| std::path::PathBuf::from(d).join("SoftwareHub").join("pan_login.json"));
        let Some(p) = p else { return String::new() };
        let Ok(txt) = std::fs::read_to_string(&p) else { return String::new() };
        let Ok(v) = serde_json::from_str::<Value>(&txt) else { return String::new() };
        let id = v.pointer(&format!("/primary/{}", key)).and_then(|x| x.as_str()).unwrap_or(key);
        v.pointer(&format!("/accounts/{}", key))
            .and_then(|x| x.as_array())
            .and_then(|arr| arr.iter().find(|a| a.get("id").and_then(|x| x.as_str()) == Some(id)))
            .and_then(|a| a.get("cookie"))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string()
    }

    /// 真实账号上传冒烟测试（默认忽略；显式运行：`SH_LIVE_UPLOAD=quark,uc,baidu cargo test live_upload_smoke -- --ignored --nocapture`）
    #[test]
    #[ignore]
    fn live_upload_smoke() {
        let which = std::env::var("SH_LIVE_UPLOAD").unwrap_or_else(|_| "quark,uc,baidu".into());
        for (key, p) in [("quark", Platform::Quark), ("uc", Platform::Uc), ("baidu", Platform::Baidu)] {
            if !which.split(',').any(|k| k.trim() == key) {
                continue;
            }
            let cookie = live_cookie(key);
            if cookie.is_empty() {
                println!("[{key}] 未登录，跳过");
                continue;
            }
            yunx::set_pan_cookie(key, &cookie);
            let stamp = now_ms();
            let big = std::env::temp_dir().join(format!("sh_upload_smoke_{}_big.bin", stamp));
            let empty = std::env::temp_dir().join(format!("sh_upload_smoke_{}_empty.txt", stamp));
            let data: Vec<u8> = (0..(5 * 1024 * 1024 + 123usize)).map(|i| (i.wrapping_mul(31) ^ (i >> 8)) as u8).collect();
            std::fs::write(&big, &data).unwrap();
            std::fs::write(&empty, b"").unwrap();
            for (local, suffix) in [(big.clone(), "big.bin"), (empty.clone(), "empty.txt")] {
                let name = format!("sh_upload_smoke_{}_{}", stamp, suffix);
                let t0 = std::time::Instant::now();
                let mut sent: u64 = 0;
                let res = drive_upload(p, "", &local, &name, &mut |s| sent = s, &|| false);
                println!("[{key}] 上传 {name} -> {:?}，耗时 {:?}，最后进度 {}", res, t0.elapsed(), sent);
                // 网盘列表有短暂缓存，轮询几次再校验/清理
                let mut found = None;
                for _ in 0..12 {
                    let list = drive_list(p, "").unwrap_or_default();
                    found = list.iter().find(|e| e.name == name).cloned();
                    if found.is_some() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                println!("[{key}] 列表校验：{:?}", found.as_ref().map(|e| (e.id.clone(), e.size)));
                if let Some(e) = found {
                    let del = drive_delete(p, &e);
                    println!("[{key}] 清理 {} -> {:?}", name, del);
                }
                res.unwrap_or_else(|e| panic!("[{key}] 上传 {} 失败：{}", name, e));
            }
            let _ = std::fs::remove_file(&big);
            let _ = std::fs::remove_file(&empty);
        }
    }

}