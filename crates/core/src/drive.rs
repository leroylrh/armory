//! 云盘文件管理（YunX）：
//! - 已登录个人网盘：列目录 / 进文件夹 / 下载 / 重命名 / 删除 / 新建文件夹
//! - 分享链接：解析 / 进子文件夹 / 下载 / 转存到自己网盘
//! 覆盖：夸克、UC、123 云盘、百度、移动云盘 139、115、迅雷、蓝奏云

use crate::yunx::{self, Platform};
use serde_json::{json, Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const UA_WIN: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// 夸克网盘 PC 客户端 UA：下载直链接口对「客户端」身份给直链更宽松，网页 UA 更容易触发大小限制（23018）
const UA_QK_CLIENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) quark-cloud-drive/2.5.20 Chrome/100.0.4896.160 Electron/18.3.5.12-a038f7b798 Safari/537.36 Channel/pckk_other_ch";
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
        _ => "",
    }
}

/// 账号 key（quark/uc/baidu/115/123/139/xunlei/lanzou）→ Platform
pub fn platform_of_key(k: &str) -> Option<Platform> {
    match k {
        "quark" => Some(Platform::Quark),
        "uc" => Some(Platform::Uc),
        "baidu" => Some(Platform::Baidu),
        "115" => Some(Platform::Pan115),
        "123" => Some(Platform::Pan123),
        "139" => Some(Platform::Pan139),
        "xunlei" => Some(Platform::Xunlei),
        "lanzou" => Some(Platform::Lanzou),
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

/// 该平台是否支持解析分享链接
pub fn supports_share(p: Platform) -> bool {
    matches!(
        p,
        Platform::Quark | Platform::Uc | Platform::Pan123 | Platform::Baidu | Platform::Pan115 | Platform::Xunlei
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

/// MD5（纯 Rust，返回 16 字节）
fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let mut k = [0u32; 64];
    for (i, item) in k.iter_mut().enumerate() {
        *item = (((i as f64 + 1.0).sin().abs()) * 4294967296.0) as u32;
    }
    let mut msg = input.to_vec();
    let bitlen = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bitlen.to_le_bytes());
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    for chunk in msg.chunks(64) {
        let mut m = [0u32; 16];
        for i in 0..16 {
            m[i] = u32::from_le_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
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
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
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
            let short: String = txt.chars().take(160).collect();
            Err(format!("HTTP {}：{}", code, short))
        }
        Err(e) => Err(format!("网络错误：{}", e)),
    }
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
        Err(e) => Err(format!("网络错误：{}", e)),
    }
}

fn http_json(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> Result<(Value, String), String> {
    let (_, txt, sc) = http_raw(agent, method, url, headers, body)?;
    match serde_json::from_str::<Value>(&txt) {
        Ok(v) => Ok((v, sc)),
        Err(_) => Err(format!("接口返回异常：{}", txt.chars().take(120).collect::<String>())),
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
    let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(-1);
    let msg = v.get("message").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).unwrap_or("");
    if !msg.is_empty() {
        msg.to_string()
    } else {
        match code {
            31001 => "登录态已失效，请重新登录".into(),
            41008 => "需要提取码或提取码错误".into(),
            41006 => "分享不存在或已被取消".into(),
            41004 => "分享已过期".into(),
            _ => format!("code {}", code),
        }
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
    let q = qk(p);
    let ck = cookie_of(p);
    let body = json!({"fids": [fid]}).to_string();
    let client_ua = if q.uc { q.ua } else { UA_QK_CLIENT };
    let primary = if q.uc {
        format!("{}/file/download?entry=ft&fr=pc&pr=UCBrowser", q.api)
    } else {
        format!("{}/file/download?pr=ucpro&fr=pc&sys=win32&ve=3.23.2", q.api)
    };
    let mut dl_ua = client_ua;
    let (mut found, mut code, mut msg) = qk_dl_request(agent, p, &primary, &body, client_ua, &ck)?;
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
        None => return Err(qk_dl_err(p, code, &msg)),
    };
    let mut h = vec![hdr("Referer", &format!("{}/", q.origin)), hdr("User-Agent", dl_ua)];
    if !ck.is_empty() {
        h.push(hdr("Cookie", &ck));
    }
    Ok(DlSpec { url, headers: h })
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
    })
}

fn qk_share_dl(agent: &ureq::Agent, ctx: &ShareCtx, e: &Entry) -> Result<DlSpec, String> {
    let p = ctx.platform;
    let q = qk(p);
    let ck = cookie_of(p);
    if ck.is_empty() {
        return Err(format!("{}分享下载需要先在账号页登录", p.label()));
    }
    let path = if q.uc {
        "/file/download?entry=ft&fr=pc&pr=UCBrowser".to_string()
    } else {
        "/file/download?pr=ucpro&fr=pc&sys=win32&ve=3.23.2".to_string()
    };
    let body = json!({
        "fids": [e.id], "fids_token": [e.token], "pwd_id": ctx.pwd_id, "stoken": ctx.stoken,
        "speedup_session": "", "token": ""
    })
    .to_string();
    let client_ua = if q.uc { q.ua } else { UA_QK_CLIENT };
    let url_full = format!("{}{}", q.api, path);
    let (found, code, msg) = qk_dl_request(agent, p, &url_full, &body, client_ua, &ck)?;
    let url = match found {
        Some(u) => u,
        None => return Err(qk_dl_err(p, code, &msg)),
    };
    Ok(DlSpec {
        url,
        headers: vec![
            hdr("Cookie", &ck),
            hdr("Referer", &format!("{}/", q.origin)),
            hdr("User-Agent", client_ua),
        ],
    })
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
    let (code, pwd_url) = p115_share_code(&parsed.url);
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
    match p {
        Platform::Quark | Platform::Uc => qk_list(&agent, p, dir),
        Platform::Pan123 => p123_list(&agent, &p123_token(&cookie), dir),
        Platform::Baidu => baidu_list(&agent, &cookie, dir),
        Platform::Pan139 => c139_list(&agent, &cookie, dir),
        Platform::Pan115 => p115_list(&agent, &cookie, dir),
        Platform::Xunlei => xl_list(&agent, &xl_cred(), dir),
        Platform::Lanzou => lz_list(&agent, &cookie, dir),
        _ => Err(format!("{} 暂不支持进入网盘", p.label())),
    }
}

/// 个人网盘取下载直链（附带所需请求头）
pub fn drive_download(p: Platform, e: &Entry) -> Result<DlSpec, String> {
    let agent = yunx::browser_agent();
    let cookie = cookie_of(p);
    if cookie.is_empty() {
        return Err(format!("{} 还没有登录，请先在账号页网页登录", p.label()));
    }
    let cookie = if p == Platform::Baidu { baidu_cookie_ready(&cookie) } else { cookie };
    match p {
        Platform::Quark | Platform::Uc => qk_dl(&agent, p, &e.id),
        Platform::Pan123 => p123_dl(&agent, &p123_token(&cookie), e),
        Platform::Baidu => baidu_dlink(&agent, &cookie, &e.token),
        Platform::Pan139 => c139_dl(&agent, &cookie, e),
        Platform::Pan115 => p115_dl(&agent, &cookie, e),
        Platform::Xunlei => xl_dl(&agent, &xl_cred(), e),
        Platform::Lanzou => Err("蓝奏云个人盘下载直链暂未接入（列目录/编辑可用），可在浏览器打开官网下载".into()),
        _ => Err(format!("{} 暂不支持下载", p.label())),
    }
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
    match p {
        Platform::Baidu => baidu_move(&agent, &cookie, entries, dest),
        Platform::Quark | Platform::Uc => qk_move(&agent, p, entries, dest),
        _ => Err(format!("{} 暂未接入移动，可先在网页端操作", p.label())),
    }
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
    match p {
        Platform::Baidu => baidu_create_share(&agent, &cookie, entries, period_days),
        Platform::Quark | Platform::Uc => qk_create_share(&agent, p, entries, period_days),
        _ => Err(format!("{} 暂未接入创建分享，可先在网页端分享", p.label())),
    }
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
    match p {
        Platform::Quark | Platform::Uc => qk_mkdir(&agent, p, parent, name.trim()),
        Platform::Pan123 => p123_mkdir(&agent, &p123_token(&cookie), parent, name.trim()),
        Platform::Baidu => baidu_mkdir(&agent, &cookie, parent, name.trim()),
        Platform::Pan139 => c139_mkdir(&agent, &cookie, parent, name.trim()),
        Platform::Pan115 => p115_mkdir(&agent, &cookie, parent, name.trim()),
        Platform::Xunlei => xl_mkdir(&agent, &xl_cred(), parent, name.trim()),
        Platform::Lanzou => lz_mkdir(&agent, &cookie, parent, name.trim()),
        _ => Err(format!("{} 暂不支持新建文件夹", p.label())),
    }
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
    match p {
        Platform::Quark | Platform::Uc => qk_rename(&agent, p, e, new_name.trim()),
        Platform::Pan123 => p123_rename(&agent, &p123_token(&cookie), e, new_name.trim()),
        Platform::Baidu => baidu_rename(&agent, &cookie, e, new_name.trim()),
        Platform::Pan139 => c139_rename(&agent, &cookie, e, new_name.trim()),
        Platform::Pan115 => p115_rename(&agent, &cookie, e, new_name.trim()),
        Platform::Xunlei => xl_rename(&agent, &xl_cred(), e, new_name.trim()),
        Platform::Lanzou => lz_rename(&agent, &cookie, e, new_name.trim()),
        _ => Err(format!("{} 暂不支持重命名", p.label())),
    }
}

pub fn drive_delete(p: Platform, e: &Entry) -> Result<(), String> {
    let agent = yunx::browser_agent();
    let cookie = cookie_of(p);
    if cookie.is_empty() {
        return Err(format!("{} 还没有登录，请先在账号页网页登录", p.label()));
    }
    let cookie = if p == Platform::Baidu { baidu_cookie_ready(&cookie) } else { cookie };
    match p {
        Platform::Quark | Platform::Uc => qk_delete(&agent, p, e),
        Platform::Pan123 => p123_delete(&agent, &p123_token(&cookie), e),
        Platform::Baidu => baidu_delete(&agent, &cookie, e),
        Platform::Pan139 => c139_delete(&agent, &cookie, e),
        Platform::Pan115 => p115_delete(&agent, &cookie, e),
        Platform::Xunlei => xl_delete(&agent, &xl_cred(), e),
        Platform::Lanzou => lz_delete(&agent, &cookie, e),
        _ => Err(format!("{} 暂不支持删除", p.label())),
    }
}

/// 解析分享链接
pub fn share_parse(p: Platform, text: &str) -> Result<(ShareCtx, Vec<Entry>), String> {
    let parsed = yunx::detect(text);
    let agent = yunx::browser_agent();
    match p {
        Platform::Quark | Platform::Uc => qk_share_parse(&agent, p, text, &parsed),
        Platform::Pan123 => p123_share_parse(&agent, &parsed),
        Platform::Baidu => baidu_share_parse(&agent, &parsed),
        Platform::Pan115 => p115_share_parse(&agent, &parsed),
        Platform::Xunlei => xl_share_parse(&agent, &parsed),
        Platform::Pan139 => Err("移动云盘分享解析暂未接入（个人网盘浏览/下载/编辑已支持）".into()),
        Platform::Lanzou => Err("蓝奏云分享解析暂未接入（个人网盘浏览/编辑已支持）".into()),
        other => Err(format!("{} 分享解析暂未接入", other.label())),
    }
}

/// 浏览分享子目录（可更新 ctx 里的 uk/share_id 等信息）
pub fn share_list(ctx: &mut ShareCtx, dir: &str) -> Result<Vec<Entry>, String> {
    let agent = yunx::browser_agent();
    match ctx.platform {
        Platform::Quark | Platform::Uc => qk_share_list(&agent, ctx, dir),
        Platform::Pan123 => p123_share_list(&agent, ctx, dir),
        Platform::Baidu => baidu_share_list(&agent, ctx, dir),
        Platform::Pan115 => {
            let cookie = p115_cookie();
            p115_share_list(&agent, ctx, dir, &cookie)
        }
        Platform::Xunlei => xl_share_list(&agent, ctx, dir),
        other => Err(format!("{} 分享目录浏览暂未接入", other.label())),
    }
}

/// 取分享内文件的下载直链
pub fn share_download(ctx: &ShareCtx, e: &Entry) -> Result<DlSpec, String> {
    let agent = yunx::browser_agent();
    match ctx.platform {
        Platform::Quark | Platform::Uc => qk_share_dl(&agent, ctx, e),
        Platform::Pan123 => p123_share_dl(&agent, ctx, e),
        Platform::Baidu => baidu_share_dl(&agent, ctx, e),
        Platform::Pan115 => p115_share_dl(&agent, ctx, e),
        Platform::Xunlei => xl_share_dl(&agent, ctx, e),
        other => Err(format!("{} 分享下载暂未接入", other.label())),
    }
}

/// 转存分享条目到自己网盘（`to_dir` 为空表示根目录）
pub fn share_save(ctx: &ShareCtx, entries: &[Entry], to_dir: &str) -> Result<(), String> {
    if entries.is_empty() {
        return Err("请先选择要转存的条目".into());
    }
    let agent = yunx::browser_agent();
    match ctx.platform {
        Platform::Quark | Platform::Uc => qk_share_save(&agent, ctx, entries, to_dir),
        Platform::Pan123 => p123_share_save(&agent, ctx, entries, to_dir),
        Platform::Baidu => baidu_share_save(&agent, ctx, entries, to_dir),
        Platform::Pan115 => p115_share_save(&agent, ctx, entries, to_dir),
        Platform::Xunlei => xl_share_save(&agent, ctx, entries, to_dir),
        other => Err(format!("{} 转存暂未接入", other.label())),
    }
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
        Err(e) => return Err(format!("网络错误：{}", e)),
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
                info.nickname = val_str(&d, &["Nickname", "nickname"]);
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

fn lz_account_info(agent: &ureq::Agent, cred: &str) -> AccountInfo {
    let mut info = AccountInfo::default();
    match lz_params(agent, cred) {
        Ok(_) => info.valid = Some(true),
        Err(e) => {
            if e.contains("登录态无效") {
                info.valid = Some(false);
            }
            info.err = e;
        }
    }
    info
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
    match p {
        Platform::Quark | Platform::Uc => qk_account_info(&agent, p, cred),
        Platform::Pan123 => p123_account_info(&agent, cred),
        Platform::Baidu => baidu_account_info(&agent, cred),
        Platform::Pan115 => p115_account_info(&agent, cred),
        Platform::Pan139 => c139_account_info(&agent, cred),
        Platform::Xunlei => xl_account_info(&agent, cred),
        Platform::Lanzou => lz_account_info(&agent, cred),
        _ => AccountInfo { valid: None, err: "该平台暂不支持在线校验".into(), ..Default::default() },
    }
}

/// 该平台是否支持「账号密码登录」
pub fn supports_password_login(p: Platform) -> bool {
    matches!(p, Platform::Pan123 | Platform::Lanzou)
}

/// 账号密码登录，成功返回可直接保存的凭证（123: authorToken；蓝奏云: Cookie 整行）
pub fn login_password(p: Platform, account: &str, password: &str) -> Result<String, String> {
    match p {
        Platform::Pan123 => p123_password_login(account, password),
        Platform::Lanzou => lz_password_login(account, password),
        _ => Err(format!("{} 暂不支持账号密码登录，请点「网页登录」", p.label())),
    }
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
    fn mask_account_works() {
        assert_eq!(mask_account("13800001234"), "138****1234");
        assert_eq!(mask_account("alice@example.com"), "a***@example.com");
        assert_eq!(mask_account("张小明"), "张***明");
        assert_eq!(mask_account(""), "");
    }

    #[test]
    fn lanzou_acw_sc_v2_vector() {
        assert_eq!(lz_acw_sc_v2("0123456789ABCDEF0123456789ABCDEF01234567"), "d2c7186598ab1a508a4f6064e4fa746323ab17c6");
        assert_eq!(lz_acw_sc_v2("short"), "");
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
    fn supports_password_login_platforms() {
        assert!(supports_password_login(Platform::Pan123));
        assert!(supports_password_login(Platform::Lanzou));
        assert!(!supports_password_login(Platform::Quark));
        assert!(!supports_password_login(Platform::Xunlei));
    }

}