//! 网站视频解析（对齐 YunX 的视频解析能力）：
//! 支持 B 站 / 抖音 / 快手 / 微博 / AcFun / 小红书 / Pixiv 的分享链接，解析信息后交给内嵌下载器下载。
//! 解析在后台线程执行；下载沿用 YunX 下载目录（<下载根目录>\SoftwareHub\YunX）。

use crate::download::DlProgress;
use crate::model::DownloadOpts;
use regex::Regex;
use serde_json::Value;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const UA_CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const UA_IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";

pub const COOKIE_BILIBILI: &str = "video_bilibili";
pub const COOKIE_XHS: &str = "video_xhs";
pub const COOKIE_PIXIV: &str = "video_pixiv";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VideoPlatform {
    Douyin,
    Xhs,
    Kuaishou,
    Weibo,
    AcFun,
    Bilibili,
    Pixiv,
}

impl VideoPlatform {
    pub fn label(self) -> &'static str {
        match self {
            VideoPlatform::Douyin => "抖音",
            VideoPlatform::Xhs => "小红书",
            VideoPlatform::Kuaishou => "快手",
            VideoPlatform::Weibo => "微博",
            VideoPlatform::AcFun => "AcFun",
            VideoPlatform::Bilibili => "哔哩哔哩",
            VideoPlatform::Pixiv => "Pixiv",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            VideoPlatform::Douyin => "抖",
            VideoPlatform::Xhs => "红",
            VideoPlatform::Kuaishou => "快",
            VideoPlatform::Weibo => "微",
            VideoPlatform::AcFun => "AC",
            VideoPlatform::Bilibili => "B站",
            VideoPlatform::Pixiv => "PX",
        }
    }

    pub fn cookie_key(self) -> Option<&'static str> {
        match self {
            VideoPlatform::Bilibili => Some(COOKIE_BILIBILI),
            VideoPlatform::Xhs => Some(COOKIE_XHS),
            VideoPlatform::Pixiv => Some(COOKIE_PIXIV),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DetectedLink {
    pub platform: VideoPlatform,
    pub url: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MediaKind {
    Video,
    Image,
}

#[derive(Clone, Debug)]
pub struct VideoMedia {
    pub url: String,
    pub kind: MediaKind,
    pub file_name: String,
    pub size: i64,
    pub quality: String,
    pub headers: Vec<(String, String)>,
    /// HLS (m3u8) 资源：走分片合并下载，保存为 .ts
    pub is_hls: bool,
    /// B 站 DASH 分离音轨地址：非空时先下视频轨 + 音轨再重封装为 mp4
    pub audio_url: String,
}

#[derive(Clone, Debug)]
pub struct VideoResult {
    pub platform: VideoPlatform,
    pub title: String,
    pub author: String,
    pub avatar: String,
    pub cover: String,
    pub text: String,
    pub url: String,
    pub medias: Vec<VideoMedia>,
    pub notice: String,
}

impl VideoResult {
    pub fn file_base(&self, fallback_id: &str) -> String {
        let t = safe_name(&self.title);
        if t.is_empty() {
            format!("{}_{}", self.platform.label(), fallback_id)
        } else {
            t
        }
    }
}

/// 从分享文本 / 链接里识别平台与链接
pub fn detect_link(text: &str) -> Option<DetectedLink> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let url = extract_first_url(t)?;
    let host = host_of(&url);
    let platform = if host.contains("bilibili.com") || host.contains("b23.tv") || host.contains("bili2233.cn") {
        VideoPlatform::Bilibili
    } else if host.contains("douyin.com") || host.contains("iesdouyin.com") {
        VideoPlatform::Douyin
    } else if host.contains("xiaohongshu.com") || host.contains("xhslink.com") {
        VideoPlatform::Xhs
    } else if host.contains("kuaishou.com") {
        VideoPlatform::Kuaishou
    } else if host.contains("weibo.com") || host.contains("weibo.cn") {
        VideoPlatform::Weibo
    } else if host.contains("acfun.cn") {
        VideoPlatform::AcFun
    } else if host.contains("pixiv.net") {
        VideoPlatform::Pixiv
    } else {
        return None;
    };
    Some(DetectedLink { platform, url })
}

pub fn popup_title(link: &DetectedLink) -> String {
    format!("发现「{}」视频链接", link.platform.label())
}

pub fn suggest_title(link: &DetectedLink) -> String {
    format!("检测到「{}」视频链接", link.platform.label())
}

/// 解析剪贴板 / 输入框中的链接；Cookie 从本机已保存的视频账号读取
pub fn parse_text(text: &str) -> Result<VideoResult, String> {
    let link = detect_link(text).ok_or_else(|| "没有识别到支持的视频平台链接".to_string())?;
    parse_link(&link)
}

pub fn parse_link(link: &DetectedLink) -> Result<VideoResult, String> {
    let cookie = link
        .platform
        .cookie_key()
        .map(|k| crate::yunx::load_login().get(k))
        .unwrap_or_default();
    parse_with_cookie(link, cookie.trim())
}

pub fn parse_with_cookie(link: &DetectedLink, cookie: &str) -> Result<VideoResult, String> {
    match link.platform {
        VideoPlatform::Bilibili => parse_bilibili(&link.url, cookie),
        VideoPlatform::Douyin => parse_douyin(&link.url, cookie),
        VideoPlatform::Kuaishou => parse_kuaishou(&link.url, cookie),
        VideoPlatform::Weibo => parse_weibo(&link.url, cookie),
        VideoPlatform::AcFun => parse_acfun(&link.url, cookie),
        VideoPlatform::Xhs => parse_xhs(&link.url, cookie),
        VideoPlatform::Pixiv => parse_pixiv(&link.url, cookie),
    }
}

// ---------------------------------------------------------------------------
// HTTP 公共层
// ---------------------------------------------------------------------------

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(35))
        .timeout_write(Duration::from_secs(20))
        .build()
}

fn http_get(url: &str, headers: &[(String, String)]) -> Result<(String, String), String> {
    let agent = agent();
    let mut req = agent.get(url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    match req.call() {
        Ok(resp) => {
            let final_url = resp.get_url().to_string();
            let mut r = resp.into_reader();
            let mut bytes = Vec::new();
            r.read_to_end(&mut bytes).map_err(|e| format!("读取响应失败：{}", e))?;
            Ok((final_url, String::from_utf8_lossy(&bytes).into_owned()))
        }
        Err(ureq::Error::Status(code, resp)) => {
            let mut r = resp.into_reader();
            let mut bytes = Vec::new();
            let _ = r.read_to_end(&mut bytes);
            let body = String::from_utf8_lossy(&bytes);
            let snippet: String = body.chars().take(160).collect();
            Err(format!("HTTP {}：{}", code, snippet.replace(['\r', '\n'], " ")))
        }
        Err(e) => Err(format!("网络请求失败：{}", e)),
    }
}

fn info_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(10))
        .timeout_write(Duration::from_secs(10))
        .build()
}

fn info_http_get(url: &str, cookie: &str, referer: &str) -> Result<String, String> {
    let agent = info_agent();
    let req = agent
        .get(url)
        .set("User-Agent", UA_CHROME)
        .set("Accept-Language", "zh-CN,zh;q=0.9")
        .set("Referer", referer)
        .set("Cookie", cookie);
    match req.call() {
        Ok(resp) => {
            let mut r = resp.into_reader();
            let mut bytes = Vec::new();
            r.read_to_end(&mut bytes).map_err(|e| format!("读取响应失败：{}", e))?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        }
        Err(ureq::Error::Status(code, _)) => Err(format!("HTTP {}", code)),
        Err(e) => Err(format!("网络请求失败：{}", e)),
    }
}

fn val_id_str(v: Option<&Value>) -> String {
    let Some(v) = v else { return String::new() };
    if let Some(s) = v.as_str() {
        return s.trim().to_string();
    }
    if let Some(n) = v.as_i64() {
        return n.to_string();
    }
    if let Some(n) = v.as_u64() {
        return n.to_string();
    }
    String::new()
}

fn parse_bili_info_json(body: &str) -> crate::drive::AccountInfo {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return crate::drive::AccountInfo { err: "B站返回非 JSON 数据".into(), ..Default::default() };
    };
    let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(-1);
    let is_login = v.pointer("/data/isLogin").and_then(|x| x.as_bool()).unwrap_or(false);
    if code == 0 && is_login {
        let data = v.get("data").cloned().unwrap_or(Value::Null);
        let uname = data.get("uname").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        let mid = val_id_str(data.get("mid"));
        return crate::drive::AccountInfo {
            valid: Some(true),
            nickname: uname,
            account: mid,
            ..Default::default()
        };
    }
    if code == -101 || (code == 0 && !is_login) {
        return crate::drive::AccountInfo { valid: Some(false), err: "账号未登录".into(), ..Default::default() };
    }
    crate::drive::AccountInfo { err: pick_str(&v, &["message"]), ..Default::default() }
}

fn parse_xhs_info_html(html: &str) -> crate::drive::AccountInfo {
    let Some(start) = html.find("\"user\":{\"loggedIn\"") else {
        return crate::drive::AccountInfo { err: "未解析到小红书用户状态".into(), ..Default::default() };
    };
    let rest = &html[start..];
    let end_rel = rest.find("\"bannedInfo\"").or_else(|| rest.find("\"activeTab\"")).unwrap_or(rest.len().min(4000));
    let end = end_rel.min(8000);
    let slice = rest[..end].trim_end().trim_end_matches(',');
    let stripped = slice.trim_start_matches("\"user\":");
    let fixed = format!("{}{}", stripped, "}").replace("undefined", "null");
    let Ok(v) = serde_json::from_str::<Value>(&fixed) else {
        return crate::drive::AccountInfo { err: "解析小红书用户状态 JSON 失败".into(), ..Default::default() };
    };
    match v.get("loggedIn").and_then(|x| x.as_bool()) {
        Some(true) => {
            let ui = v.get("userInfo").cloned().unwrap_or(Value::Null);
            let user_id = val_id_str(ui.get("userId"));
            let red_id = val_id_str(ui.get("redId"));
            let nick = ui
                .get("nickname")
                .or_else(|| ui.get("nickName"))
                .or_else(|| v.get("nickname"))
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let acc = if !red_id.is_empty() { red_id } else { user_id };
            crate::drive::AccountInfo { valid: Some(true), nickname: nick, account: acc, ..Default::default() }
        }
        Some(false) => crate::drive::AccountInfo { valid: Some(false), err: "未登录或登录态已失效".into(), ..Default::default() },
        None => crate::drive::AccountInfo { err: "未识别小红书登录状态".into(), ..Default::default() },
    }
}

fn html_unescape_meta(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn parse_pixiv_info_html(html: &str) -> crate::drive::AccountInfo {
    let re1 = Regex::new(r#"(?is)<meta[^>]*name=["']global-data["'][^>]*content=["']([^"']*)["']"#).ok();
    let re2 = Regex::new(r#"(?is)<meta[^>]*content=["']([^"']*)["'][^>]*name=["']global-data["']"#).ok();
    let cap = re1.as_ref().and_then(|r| r.captures(html)).or_else(|| re2.as_ref().and_then(|r| r.captures(html)));
    let Some(c) = cap else {
        return crate::drive::AccountInfo { err: "未解析到 Pixiv 用户数据".into(), ..Default::default() };
    };
    let decoded = html_unescape_meta(&c[1]);
    let Ok(v) = serde_json::from_str::<Value>(&decoded) else {
        return crate::drive::AccountInfo { err: "解析 Pixiv 用户数据失败".into(), ..Default::default() };
    };
    let ud = v.get("userData").cloned().unwrap_or(Value::Null);
    let uid = val_id_str(ud.get("id"));
    if !uid.is_empty() && uid != "0" {
        let name = ud.get("name").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        crate::drive::AccountInfo { valid: Some(true), nickname: name, account: uid, ..Default::default() }
    } else {
        crate::drive::AccountInfo { valid: Some(false), err: "未登录 Pixiv".into(), ..Default::default() }
    }
}

/// 查询视频平台账号信息（B站 / 小红书 / Pixiv），结果结构与网盘 account_info 一致（无容量字段）
pub fn account_info(key: &str, cookie: &str) -> crate::drive::AccountInfo {
    if cookie.trim().is_empty() {
        return crate::drive::AccountInfo { valid: Some(false), err: "凭证为空".into(), ..Default::default() };
    }
    match key {
        COOKIE_BILIBILI => match info_http_get("https://api.bilibili.com/x/web-interface/nav", cookie, "https://www.bilibili.com/") {
            Ok(body) => parse_bili_info_json(&body),
            Err(e) => crate::drive::AccountInfo { err: e, ..Default::default() },
        },
        COOKIE_XHS => match info_http_get("https://www.xiaohongshu.com/explore", cookie, "https://www.xiaohongshu.com/") {
            Ok(body) => parse_xhs_info_html(&body),
            Err(e) => crate::drive::AccountInfo { err: e, ..Default::default() },
        },
        COOKIE_PIXIV => match info_http_get("https://www.pixiv.net/", cookie, "https://www.pixiv.net/") {
            Ok(body) => parse_pixiv_info_html(&body),
            Err(e) => crate::drive::AccountInfo { err: format!("{}（Pixiv 可能需要代理）", e), ..Default::default() },
        },
        _ => crate::drive::AccountInfo { err: "该平台不是视频账号".into(), ..Default::default() },
    }
}

fn http_post_form(url: &str, headers: &[(String, String)], form: &[(&str, &str)]) -> Result<String, String> {
    let agent = agent();
    let mut req = agent.post(url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    match req.send_form(form) {
        Ok(resp) => {
            let mut r = resp.into_reader();
            let mut bytes = Vec::new();
            r.read_to_end(&mut bytes).map_err(|e| format!("读取响应失败：{}", e))?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        }
        Err(ureq::Error::Status(code, _)) => Err(format!("HTTP {}", code)),
        Err(e) => Err(format!("网络请求失败：{}", e)),
    }
}

fn expand_url(url: &str, headers: &[(String, String)]) -> Result<String, String> {
    let agent = agent();
    let mut req = agent.get(url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    match req.call() {
        Ok(resp) => Ok(resp.get_url().to_string()),
        Err(ureq::Error::Status(code, _)) => Err(format!("短链展开失败（HTTP {}）", code)),
        Err(e) => Err(format!("短链展开失败：{}", e)),
    }
}

fn hdrs(extra: &[(&str, &str)]) -> Vec<(String, String)> {
    extra.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn with_cookie(mut h: Vec<(String, String)>, cookie: &str) -> Vec<(String, String)> {
    if !cookie.trim().is_empty() {
        h.push(("Cookie".to_string(), cookie.trim().to_string()));
    }
    h
}

fn media_hdrs(ua: &str, referer: &str, cookie: &str) -> Vec<(String, String)> {
    let mut h = vec![
        ("User-Agent".to_string(), ua.to_string()),
        ("Referer".to_string(), referer.to_string()),
    ];
    if !cookie.trim().is_empty() {
        h.push(("Cookie".to_string(), cookie.trim().to_string()));
    }
    h
}

// ---------------------------------------------------------------------------
// 文本 / URL 工具
// ---------------------------------------------------------------------------

fn extract_first_url(text: &str) -> Option<String> {
    let re_http = Regex::new(r#"(?i)https?://[^\s<>"'，。！？、；：（）【】《》]+"#).ok()?;
    let mut raw = re_http
        .find(text)
        .map(|m| m.as_str().to_string())
        .unwrap_or_default();
    if raw.is_empty() {
        let re_bare = Regex::new(
            r#"(?i)(?:www\.)?(?:b23\.tv|bili2233\.cn|bilibili\.com|v\.douyin\.com|douyin\.com|iesdouyin\.com|xiaohongshu\.com|xhslink\.com|kuaishou\.com|weibo\.com|weibo\.cn|acfun\.cn|pixiv\.net)/[^\s<>"'，。！？、；：（）【】《》]+"#,
        )
        .ok()?;
        raw = re_bare.find(text).map(|m| format!("https://{}", m.as_str()))?;
    }
    let trimmed = raw.trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ')' | ']' | '}' | '!' | '?' | '，' | '。' | '）' | '】'));
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn host_of(url: &str) -> String {
    let u = url.to_ascii_lowercase();
    let after = u.split("://").nth(1).unwrap_or(&u);
    let host = after.split('/').next().unwrap_or(after);
    host.split('@').last().unwrap_or(host).split(':').next().unwrap_or(host).to_string()
}

fn safe_url(u: &str) -> String {
    let t = u.trim();
    if t.starts_with("//") {
        format!("https:{}", t)
    } else if t.starts_with("http://") {
        t.replacen("http://", "https://", 1)
    } else {
        t.to_string()
    }
}

fn resolve_url(base: &str, rel: &str) -> String {
    let rel = rel.trim();
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return rel.to_string();
    }
    if rel.starts_with("//") {
        return format!("https:{}", rel);
    }
    let scheme_end = base.find("://").map(|i| i + 3).unwrap_or(0);
    let host_end = base[scheme_end..]
        .find('/')
        .map(|i| scheme_end + i)
        .unwrap_or(base.len());
    if rel.starts_with('/') {
        return format!("{}{}", &base[..host_end], rel);
    }
    let no_q = base.split('?').next().unwrap_or(base);
    let dir = no_q.rsplit_once('/').map(|(d, _)| d).unwrap_or(&base[..host_end]);
    format!("{}/{}", dir.trim_end_matches('/'), rel)
}

fn safe_name(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_control() || matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' | '\t') {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    let mut t = out.split_whitespace().collect::<Vec<_>>().join(" ");
    t = t.trim_matches(|c: char| c == '.' || c == ' ').to_string();
    if t.chars().count() > 80 {
        t = t.chars().take(80).collect::<String>();
    }
    t
}

fn clean_html(s: &str) -> String {
    let re_tag = Regex::new(r"(?s)<[^>]+>").ok();
    let mut t = match re_tag {
        Some(re) => re.replace_all(s, "").into_owned(),
        None => s.to_string(),
    };
    for (a, b) in [
        ("&amp;", "&"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&nbsp;", " "),
        ("&#x2F;", "/"),
    ] {
        t = t.replace(a, b);
    }
    t.trim().to_string()
}

fn extract_inline_json(html: &str, marker: &str) -> Option<String> {
    let pat = format!(r"(?s){}\s*=\s*(.*?)</script>", regex::escape(marker));
    let re = Regex::new(&pat).ok()?;
    let cap = re.captures(html)?;
    let raw = cap.get(1)?.as_str().trim();
    Some(raw.trim_end_matches(';').trim().to_string())
}

fn parse_json_lenient(s: &str) -> Result<Value, String> {
    serde_json::from_str::<Value>(s).map_err(|e| format!("JSON 解析失败：{}", e))
}

fn pick_str(v: &Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(s) = v.get(*k).and_then(|x| x.as_str()) {
            if !s.trim().is_empty() {
                return s.trim().to_string();
            }
        }
    }
    String::new()
}

fn pick_u64(v: &Value, keys: &[&str]) -> i64 {
    for k in keys {
        if let Some(n) = v.get(*k).and_then(|x| x.as_i64()) {
            return n;
        }
        if let Some(s) = v.get(*k).and_then(|x| x.as_str()) {
            if let Ok(n) = s.parse::<i64>() {
                return n;
            }
        }
    }
    0
}

fn first_url_in(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().find_map(|x| match x {
            Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
            _ => None,
        }).unwrap_or_default(),
        Value::Object(m) => {
            for k in ["url_list", "urlList", "url", "src"] {
                if let Some(x) = m.get(k) {
                    let u = first_url_in(x);
                    if !u.is_empty() {
                        return u;
                    }
                }
            }
            String::new()
        }
        _ => String::new(),
    }
}

fn first_nested_url(v: &Value, paths: &[&[&str]]) -> String {
    for p in paths {
        let mut cur = v;
        let mut ok = true;
        for k in *p {
            if let Some(n) = cur.get(*k) {
                cur = n;
            } else {
                ok = false;
                break;
            }
        }
        if ok {
            let u = first_url_in(cur);
            if !u.is_empty() {
                return safe_url(&u);
            }
        }
    }
    String::new()
}

fn ext_for(url: &str, default_ext: &str) -> String {
    let no_q = url.split('?').next().unwrap_or(url);
    if let Some(seg) = no_q.rsplit('/').next() {
        if let Some((_, ext)) = seg.rsplit_once('.') {
            let e = ext.to_ascii_lowercase();
            if matches!(e.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif" | "avif" | "mp4" | "mov" | "ts" | "m4v") {
                return e;
            }
        }
    }
    default_ext.to_string()
}

fn json_err_msg(v: &Value) -> String {
    let m = pick_str(v, &["message", "msg", "error", "errMsg", "detail"]);
    if !m.is_empty() {
        m
    } else {
        "接口返回异常".to_string()
    }
}

// ---------------------------------------------------------------------------
// Bilibili
// ---------------------------------------------------------------------------

fn parse_bilibili(url: &str, cookie: &str) -> Result<VideoResult, String> {
    let ua_h = hdrs(&[
        ("User-Agent", UA_CHROME),
        ("Referer", "https://www.bilibili.com/"),
        ("Accept-Language", "zh-CN,zh;q=0.9"),
    ]);
    let final_url = if host_of(url).contains("b23.tv") || host_of(url).contains("bili2233.cn") {
        expand_url(url, &ua_h).unwrap_or_else(|_| url.to_string())
    } else {
        url.to_string()
    };
    let bv_re = Regex::new(r"(BV[0-9A-Za-z]{10})").map_err(|e| e.to_string())?;
    let av_re = Regex::new(r"(?i)(?:/video/av|^av)(\d+)").map_err(|e| e.to_string())?;
    let bvid = bv_re.captures(&final_url).map(|c| c[1].to_string());
    let aid = av_re
        .captures(&final_url)
        .map(|c| c[1].to_string())
        .or_else(|| {
            let re = Regex::new(r"[?&]aid=(\d+)").ok()?;
            re.captures(&final_url).map(|c| c[1].to_string())
        });
    if bvid.is_none() && aid.is_none() {
        return Err("没有在链接里找到 BV 号或 av 号（请复制完整的视频页面链接）".into());
    }
    let api_headers = with_cookie(ua_h.clone(), cookie);
    let view_url = if let Some(b) = &bvid {
        format!(
            "https://api.bilibili.com/x/web-interface/view?bvid={}",
            b
        )
    } else {
        format!(
            "https://api.bilibili.com/x/web-interface/view?aid={}",
            aid.as_deref().unwrap_or("")
        )
    };
    let (_, body) = http_get(&view_url, &api_headers)?;
    let v = parse_json_lenient(&body)?;
    let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(-1);
    if code != 0 {
        return Err(format!("B 站接口返回错误（{}）：{}", code, json_err_msg(&v)));
    }
    let d = v.get("data").ok_or_else(|| "B 站没有返回视频信息".to_string())?;
    let real_bvid = pick_str(d, &["bvid"]);
    let title = pick_str(d, &["title"]);
    let author = d
        .pointer("/owner/name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let avatar = safe_url(
        d.pointer("/owner/face")
            .and_then(|x| x.as_str())
            .unwrap_or(""),
    );
    let cover = safe_url(d.get("pic").and_then(|x| x.as_str()).unwrap_or(""));
    let desc = pick_str(d, &["desc"]);
    let pages_len = d.get("pages").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
    let first_page = d
        .get("pages")
        .and_then(|x| x.as_array())
        .and_then(|a| a.first())
        .ok_or_else(|| "B 站视频没有分 P 信息（可能是番剧 / 付费内容，暂不支持）".to_string())?;
    let cid = first_page.get("cid").and_then(|x| x.as_i64()).unwrap_or(0);
    if cid == 0 {
        return Err("B 站视频缺少 cid，无法获取播放地址".into());
    }
    // 已登录时优先请求 DASH 高清（音视频分离，下载后合轨）；失败则退回单文件 MP4
    let dash = if !cookie.trim().is_empty() {
        bili_dash_quality(&api_headers, &real_bvid, cid)
    } else {
        None
    };
    let (media_url, audio_url, quality, size, qcode, is_dash) = if let Some((v_url, a_url, q)) = dash {
        (v_url, a_url, format!("DASH {}", quality_label_bili(q)), -1i64, q, true)
    } else {
        // 优先请求单文件 MP4（platform=html5 会返回 durl 渐进流，无需 DASH 合流）
        let mut picked: Option<(String, String, i64, i64)> = None; // url, quality label, size, quality code
        for qn in [80i64, 64, 32, 16] {
            let play_url = format!(
                "https://api.bilibili.com/x/player/playurl?bvid={}&cid={}&qn={}&fnval=1&fnver=0&fourk=1&platform=html5&high_quality=1",
                real_bvid, cid, qn
            );
            let (_, pb) = http_get(&play_url, &api_headers)?;
            let pv = parse_json_lenient(&pb)?;
            if pv.get("code").and_then(|x| x.as_i64()).unwrap_or(-1) != 0 {
                continue;
            }
            let pd = match pv.get("data") {
                Some(x) => x,
                None => continue,
            };
            let durl = pd.get("durl").and_then(|x| x.as_array());
            let Some(durl) = durl else { continue };
            let Some(first) = durl.first() else { continue };
            let mut mu = pickle_str(first, &["url"]);
            if mu.is_empty() {
                mu = first
                    .get("backup_url")
                    .map(first_url_in)
                    .unwrap_or_default();
            }
            if mu.is_empty() {
                continue;
            }
            let qcode = pd.get("quality").and_then(|x| x.as_i64()).unwrap_or(qn);
            let size = first.get("size").and_then(|x| x.as_i64()).unwrap_or(0);
            picked = Some((safe_url(&mu), quality_label_bili(qcode), size, qcode));
            break;
        }
        let Some((media_url, quality, size, qcode)) = picked else {
            return Err(
                "B 站没有返回可下载的单文件 MP4（可能是番剧 / 付费 / 需要登录的内容，或仅返回 DASH 流）".into(),
            );
        };
        (media_url, String::new(), quality, size, qcode, false)
    };
    let base = if title.trim().is_empty() {
        format!("bilibili_{}", if real_bvid.is_empty() { "video" } else { &real_bvid })
    } else {
        safe_name(&title)
    };
    let mut notice = String::new();
    if pages_len > 1 {
        notice = format!("多 P 视频默认解析第 1 P（共 {} P）", pages_len);
    }
    if !is_dash && qcode < 80 {
        if !notice.is_empty() {
            notice.push_str("；");
        }
        notice.push_str("未登录时 B 站仅提供较低清晰度；可在「视频账号」粘贴 B 站 Cookie 后重试");
    }
    let media_headers = media_hdrs(UA_CHROME, "https://www.bilibili.com/", cookie);
    Ok(VideoResult {
        platform: VideoPlatform::Bilibili,
        title: if title.is_empty() { base.clone() } else { title },
        author,
        avatar,
        cover,
        text: desc,
        url: if !real_bvid.is_empty() {
            format!("https://www.bilibili.com/video/{}", real_bvid)
        } else {
            format!("https://www.bilibili.com/video/av{}", aid.as_deref().unwrap_or(""))
        },
        medias: vec![VideoMedia {
            url: media_url,
            kind: MediaKind::Video,
            file_name: format!("{}.mp4", base),
            size,
            quality,
            headers: media_headers,
            is_hls: false,
            audio_url,
        }],
        notice,
    })
}

/// 按 YunX 原版 BilibiliParser.dashQuality：`qn=120&fnval=4048` 取最高清晰度视频轨
/// 与最高码率音轨；任何一步失败返回 None，由调用方退回单文件 MP4（宁可低清可用也不报错）。
fn bili_dash_quality(
    api_headers: &[(String, String)],
    bvid: &str,
    cid: i64,
) -> Option<(String, String, i64)> {
    let play_url = format!(
        "https://api.bilibili.com/x/player/playurl?bvid={}&cid={}&qn=120&fnval=4048&fnver=0&fourk=1",
        bvid, cid
    );
    let (_, pb) = http_get(&play_url, api_headers).ok()?;
    let pv = parse_json_lenient(&pb).ok()?;
    if pv.get("code").and_then(|x| x.as_i64()).unwrap_or(-1) != 0 {
        return None;
    }
    let dash = pv.get("data")?.get("dash")?;
    let videos = dash.get("video")?.as_array()?;
    let audios = dash.get("audio")?.as_array()?;
    // 清晰度按 id 取最高（与原版 maxByOrNull 一致）；同清晰度下 API 往往同时给出
    // HEVC / AVC / AV1 多份视频轨，优先选兼容性最好的 AVC（H.264），避免桌面或旧设备无法解码。
    let video_pref = |v: &Value| -> i64 {
        let codec = v.get("codecs").and_then(|x| x.as_str()).unwrap_or("");
        let codecid = v.get("codecid").and_then(|x| x.as_i64()).unwrap_or(0);
        if codecid == 7 || codec.starts_with("avc1") {
            3
        } else if codecid == 12 || codec.starts_with("hev1") || codec.starts_with("hvc1") {
            2
        } else if codecid == 13 || codec.starts_with("av01") {
            1
        } else {
            0
        }
    };
    let best_v = videos.iter().max_by_key(|x| {
        (
            x.get("id").and_then(|v| v.as_i64()).unwrap_or(0),
            video_pref(x),
        )
    })?;
    let best_a = audios
        .iter()
        .max_by_key(|x| x.get("id").and_then(|v| v.as_i64()).unwrap_or(0))?;
    let v_url = dash_pick_url(best_v)?;
    let a_url = dash_pick_url(best_a)?;
    let q = best_v.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
    Some((v_url, a_url, q))
}

fn dash_pick_url(v: &Value) -> Option<String> {
    for key in ["baseUrl", "base_url"] {
        if let Some(s) = v.get(key).and_then(|x| x.as_str()) {
            let s = s.trim();
            if !s.is_empty() && s != "null" {
                let u = if s.starts_with("//") { format!("https:{}", s) } else { s.to_string() };
                if u.starts_with("http") {
                    return Some(u);
                }
            }
        }
    }
    None
}

fn pickle_str(v: &Value, keys: &[&str]) -> String {
    pick_str(v, keys)
}

fn quality_label_bili(q: i64) -> String {
    match q {
        120 => "4K".to_string(),
        116 => "1080P60".to_string(),
        112 => "1080P+".to_string(),
        80 => "1080P".to_string(),
        74 => "720P60".to_string(),
        64 => "720P".to_string(),
        32 => "480P".to_string(),
        16 => "360P".to_string(),
        x if x > 0 => format!("qn={}", x),
        _ => "默认清晰度".to_string(),
    }
}

// ---------------------------------------------------------------------------
// 抖音
// ---------------------------------------------------------------------------

fn parse_douyin(url: &str, cookie: &str) -> Result<VideoResult, String> {
    let iphone_h = hdrs(&[
        ("User-Agent", UA_IPHONE),
        ("Referer", "https://www.iesdouyin.com/"),
        ("Accept-Language", "zh-CN,zh;q=0.9"),
    ]);
    let id_re = Regex::new(r"(?:/video/|/note/|/slides/|modal_id=|item_ids=|/share/(?:video|note)/)(\d{10,})")
        .map_err(|e| e.to_string())?;
    let mut final_url = url.to_string();
    let mut id = id_re
        .captures(&final_url)
        .map(|c| c[1].to_string())
        .unwrap_or_default();
    let mut note_hint = final_url.contains("/note/") || final_url.contains("/slides/");
    if id.is_empty() {
        final_url = expand_url(&final_url, &iphone_h).unwrap_or(final_url);
        id = id_re
            .captures(&final_url)
            .map(|c| c[1].to_string())
            .unwrap_or_default();
        note_hint = final_url.contains("/note/") || final_url.contains("/slides/");
    }
    if id.is_empty() {
        return Err("没有在链接里找到抖音作品 ID（请使用作品分享链接）".into());
    }
    let kinds: Vec<&str> = if note_hint {
        vec!["note", "video", "slides"]
    } else {
        vec!["video", "note", "slides"]
    };
    let mut html = String::new();
    let mut page_key = String::new();
    let mut filter_msg = String::new();
    for kind in kinds {
        let share_url = format!("https://www.iesdouyin.com/share/{}/{}/", kind, id);
        let (_, body) = match http_get(&share_url, &iphone_h) {
            Ok(x) => x,
            Err(e) => {
                filter_msg = e;
                continue;
            }
        };
        if body.contains("_ROUTER_DATA") {
            html = body;
            page_key = format!("{}_{}/page", kind, id);
            break;
        }
    }
    if html.is_empty() {
        return Err(format!("抖音分享页没有返回数据：{}", filter_msg));
    }
    let raw = extract_inline_json(&html, "window._ROUTER_DATA")
        .ok_or_else(|| "抖音分享页结构已变化（未找到 _ROUTER_DATA）".to_string())?;
    let root = parse_json_lenient(&raw)?;
    let loader = root
        .get("loaderData")
        .ok_or_else(|| "抖音分享页没有 loaderData".to_string())?;
    let mut page = loader.get(&page_key);
    if page.is_none() {
        page = loader
            .as_object()
            .and_then(|m| m.values().find(|v| v.get("videoInfoRes").is_some() || v.get("video_info_res").is_some() || v.get("noteInfoRes").is_some() || v.get("note_info_res").is_some()));
    }
    let page = page.ok_or_else(|| "抖音分享页没有作品数据（作品可能已删除或不可见）".to_string())?;
    let res = page
        .get("videoInfoRes")
        .or_else(|| page.get("video_info_res"))
        .or_else(|| page.get("noteInfoRes"))
        .or_else(|| page.get("note_info_res"))
        .ok_or_else(|| "抖音分享页没有 videoInfoRes".to_string())?;
    let items = res
        .get("item_list")
        .or_else(|| res.get("itemList"))
        .and_then(|x| x.as_array());
    let item = items.and_then(|a| a.first()).ok_or_else(|| {
        let filters = res.get("filter_list").or_else(|| res.get("filterList"));
        let extra = filters.map(|x| x.to_string()).unwrap_or_default();
        if extra.is_empty() || extra == "[]" {
            "抖音没有返回作品数据（作品可能已删除、仅好友可见或触发风控）".to_string()
        } else {
            format!("抖音没有返回作品数据：{}", extra)
        }
    })?;
    let desc = pick_str(item, &["desc", "title"]);
    let author = item
        .pointer("/author/nickname")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let avatar = first_nested_url(
        item,
        &[
            &["author", "avatar_thumb", "url_list"],
            &["author", "avatar_medium", "url_list"],
            &["author", "avatar_larger", "url_list"],
        ],
    );
    let video_play = first_nested_url(
        item,
        &[
            &["video", "play_addr", "url_list"],
            &["video", "play_addr_h264", "url_list"],
            &["video", "play_addr_265", "url_list"],
        ],
    )
    .replace("/playwm/", "/play/");
    let mut video_url = if video_play.is_empty() {
        // 部分作品只返回 uri，按 aweme_id 拼 play 地址
        let uri = item
            .pointer("/video/play_addr/uri")
            .and_then(|x| x.as_str())
            .unwrap_or("");
        if uri.is_empty() {
            String::new()
        } else {
            format!(
                "https://aweme.snssdk.com/aweme/v1/play/?video_id={}&ratio=720p&line=0",
                uri
            )
        }
    } else {
        video_play
    };
    if video_url.is_empty() {
        // 尝试 bit_rate 中最高码率的 play_addr
        if let Some(arr) = item.get("bit_rate").and_then(|x| x.as_array()) {
            for br in arr {
                let u = first_nested_url(br, &[&["play_addr", "url_list"]]);
                if !u.is_empty() {
                    video_url = u.replace("/playwm/", "/play/");
                    break;
                }
            }
        }
    }
    let mut medias = Vec::new();
    let base = if desc.is_empty() {
        format!("douyin_{}", id)
    } else {
        safe_name(&desc)
    };
    let mh = media_hdrs(UA_IPHONE, "https://www.douyin.com/", cookie);
    let cover = first_nested_url(
        item,
        &[
            &["video", "cover", "url_list"],
            &["video", "origin_cover", "url_list"],
            &["video", "dynamic_cover", "url_list"],
        ],
    );
    if !video_url.is_empty() {
        medias.push(VideoMedia {
            url: safe_url(&video_url),
            kind: MediaKind::Video,
            file_name: format!("{}.mp4", base),
            size: 0,
            quality: "无水印原画".to_string(),
            headers: mh.clone(),
            is_hls: false,
            audio_url: String::new(),
        });
    } else if let Some(images) = item.get("images").and_then(|x| x.as_array()) {
        for (i, img) in images.iter().enumerate() {
            let u = first_nested_url(img, &[&["url_list"], &["urlList"], &["url"]]);
            if u.is_empty() {
                continue;
            }
            let ext = ext_for(&u, "jpg");
            medias.push(VideoMedia {
                url: u,
                kind: MediaKind::Image,
                file_name: format!("{}_{}.{}", base, i + 1, ext),
                size: 0,
                quality: format!("图 {}", i + 1),
                headers: mh.clone(),
                is_hls: false,
                audio_url: String::new(),
            });
        }
    }
    if medias.is_empty() {
        return Err("抖音作品里没有找到视频或图片地址（可能需要登录 Cookie 或作品已失效）".into());
    }
    let mut notice = String::new();
    if medias.iter().any(|m| m.kind == MediaKind::Image) {
        notice = format!("图文作品，共 {} 张图片", medias.len());
    }
    Ok(VideoResult {
        platform: VideoPlatform::Douyin,
        title: if desc.is_empty() { base } else { desc.clone() },
        author,
        avatar,
        cover: if cover.is_empty() {
            medias.first().map(|m| m.url.clone()).unwrap_or_default()
        } else {
            cover
        },
        text: desc,
        url: format!("https://www.douyin.com/video/{}", id),
        medias,
        notice,
    })
}

// ---------------------------------------------------------------------------
// 快手
// ---------------------------------------------------------------------------

fn find_ks_photo(v: &Value, depth: usize) -> Option<&Value> {
    if depth > 8 {
        return None;
    }
    match v {
        Value::Object(m) => {
            if m.contains_key("mainMvUrls") || (m.contains_key("photoUrl") && m.contains_key("caption")) {
                return Some(v);
            }
            if let Some(p) = m.get("photo") {
                if p.is_object() && (p.get("mainMvUrls").is_some() || p.get("photoUrl").is_some()) {
                    return Some(p);
                }
            }
            for val in m.values() {
                if let Some(found) = find_ks_photo(val, depth + 1) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(a) => a.iter().find_map(|x| find_ks_photo(x, depth + 1)),
        _ => None,
    }
}

fn parse_kuaishou(url: &str, cookie: &str) -> Result<VideoResult, String> {
    let iphone_h = hdrs(&[
        ("User-Agent", UA_IPHONE),
        ("Referer", "https://www.kuaishou.com/"),
        ("Accept-Language", "zh-CN,zh;q=0.9"),
    ]);
    let mut final_url = url.to_string();
    let mut html = String::new();
    let mut last_err = String::new();
    for attempt in 0..2 {
        if attempt == 1 {
            final_url = expand_url(&final_url, &iphone_h).unwrap_or(final_url);
        }
        match http_get(&final_url, &with_cookie(iphone_h.clone(), cookie)) {
            Ok((u, body)) => {
                if u != final_url {
                    final_url = u;
                }
                if body.contains("INIT_STATE") || body.contains("mainMvUrls") || body.contains("photoUrl") {
                    html = body;
                    break;
                }
                last_err = "快手页面没有内嵌作品数据（可能需要验证码或作品已删除）".to_string();
            }
            Err(e) => last_err = e,
        }
    }
    if html.is_empty() {
        return Err(last_err);
    }
    let raw = extract_inline_json(&html, "window.INIT_STATE")
        .or_else(|| extract_inline_json(&html, "window.__INITIAL_STATE__"))
        .or_else(|| extract_inline_json(&html, "window.__APOLLO_STATE__"))
        .ok_or_else(|| "快手页面结构已变化（未找到 INIT_STATE）".to_string())?;
    let cleaned = raw.replace("undefined", "null");
    let root = parse_json_lenient(&cleaned)?;
    let photo = find_ks_photo(&root, 0)
        .ok_or_else(|| "快手页面里没有找到视频信息（作品可能已删除或需要登录）".to_string())?;
    let caption = pick_str(photo, &["caption", "title", "desc"]);
    let author = photo
        .get("userName")
        .or_else(|| photo.get("user_name"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .or_else(|| photo.pointer("/user/userName").and_then(|x| x.as_str()).map(|s| s.to_string()))
        .or_else(|| photo.pointer("/author/name").and_then(|x| x.as_str()).map(|s| s.to_string()))
        .unwrap_or_default();
    let avatar = first_nested_url(photo, &[&["user", "avatar"], &["avatar"], &["author", "avatar"]]);
    let cover = first_nested_url(photo, &[&["coverUrls"], &["coverUrl"], &["cover"]]);
    let mut video_url = String::new();
    if let Some(arr) = photo.get("mainMvUrls").and_then(|x| x.as_array()) {
        for it in arr {
            let u = it
                .get("url")
                .or_else(|| it.get("urlNoQuery"))
                .or_else(|| it.get("src"))
                .and_then(|x| x.as_str())
                .unwrap_or("");
            if !u.is_empty() {
                video_url = safe_url(u);
                break;
            }
        }
    }
    if video_url.is_empty() {
        video_url = first_nested_url(photo, &[&["photoUrl"], &["src"], &["playUrl"], &["videoUrl"]]);
    }
    let base = if caption.is_empty() {
        format!("kuaishou_{}", photo.get("photoId").and_then(|x| x.as_str()).unwrap_or("video"))
    } else {
        safe_name(&caption)
    };
    let mh = media_hdrs(UA_CHROME, "https://www.kuaishou.com/", cookie);
    let mut medias = Vec::new();
    if !video_url.is_empty() {
        medias.push(VideoMedia {
            url: video_url,
            kind: MediaKind::Video,
            file_name: format!("{}.mp4", base),
            size: 0,
            quality: "无水印原画".to_string(),
            headers: mh.clone(),
            is_hls: false,
            audio_url: String::new(),
        });
    } else if let Some(arr) = photo
        .get("atlasImageUrls")
        .or_else(|| photo.get("imageUrls"))
        .and_then(|x| x.as_array())
    {
        for (i, it) in arr.iter().enumerate() {
            let u = if let Some(s) = it.as_str() {
                s.to_string()
            } else {
                first_url_in(it)
            };
            if u.is_empty() {
                continue;
            }
            let ext = ext_for(&u, "jpg");
            medias.push(VideoMedia {
                url: safe_url(&u),
                kind: MediaKind::Image,
                file_name: format!("{}_{}.{}", base, i + 1, ext),
                size: 0,
                quality: format!("图 {}", i + 1),
                headers: mh.clone(),
                is_hls: false,
                audio_url: String::new(),
            });
        }
    }
    if medias.is_empty() {
        return Err("快手作品里没有找到视频或图片地址".into());
    }
    let notice = if medias.iter().all(|m| m.kind == MediaKind::Image) {
        format!("图集作品，共 {} 张图片", medias.len())
    } else {
        String::new()
    };
    Ok(VideoResult {
        platform: VideoPlatform::Kuaishou,
        title: if caption.is_empty() { base } else { caption.clone() },
        author,
        avatar,
        cover: if cover.is_empty() {
            medias.first().map(|m| m.url.clone()).unwrap_or_default()
        } else {
            cover
        },
        text: caption,
        url: final_url,
        medias,
        notice,
    })
}

// ---------------------------------------------------------------------------
// 微博
// ---------------------------------------------------------------------------

fn parse_weibo(url: &str, cookie: &str) -> Result<VideoResult, String> {
    let ua_h = hdrs(&[
        ("User-Agent", UA_CHROME),
        ("Referer", "https://m.weibo.cn/"),
        ("Accept-Language", "zh-CN,zh;q=0.9"),
    ]);
    let expanded = expand_url(url, &ua_h).unwrap_or_else(|_| url.to_string());
    let fid_re = Regex::new(r"(?i)(?:/tv/show/|video\.weibo\.com/show\?.*?fid=|fid=)(\d+)(?::|%3a)(\d+)").map_err(|e| e.to_string())?;
    let fid = fid_re
        .captures(url)
        .or_else(|| fid_re.captures(&expanded))
        .map(|c| format!("{}:{}", &c[1], &c[2]));
    if let Some(fid) = fid {
        return parse_weibo_fid(&fid, cookie, url);
    }
    let id_re = Regex::new(r"(?i)(?:weibo\.(?:com|cn)/(?:status|detail)/([A-Za-z0-9]+)|m\.weibo\.cn/status/([A-Za-z0-9]+)|weibo\.com/\d+/([A-Za-z0-9]+))")
        .map_err(|e| e.to_string())?;
    let mut id = String::new();
    let cap = id_re.captures(url).or_else(|| id_re.captures(&expanded));
    if let Some(c) = cap {
        for i in 1..=3 {
            if let Some(m) = c.get(i) {
                if !m.as_str().is_empty() {
                    id = m.as_str().to_string();
                    break;
                }
            }
        }
    }
    if id.is_empty() {
        let re_q = Regex::new(r"[?&](?:id|mid|weibo_id|status_id)=([A-Za-z0-9]+)").map_err(|e| e.to_string())?;
        if let Some(c) = re_q.captures(&expanded) {
            id = c[1].to_string();
        }
    }
    if id.is_empty() {
        return Err("没有在链接里找到微博内容 ID".into());
    }
    let headers = with_cookie(
        hdrs(&[
            ("User-Agent", UA_CHROME),
            ("Referer", &format!("https://m.weibo.cn/detail/{}", id)),
            ("Origin", "https://m.weibo.cn"),
            ("X-Requested-With", "XMLHttpRequest"),
            ("mweibo-pwa", "1"),
            ("Accept", "application/json, text/plain, */*"),
        ]),
        cookie,
    );
    let api = format!(
        "https://m.weibo.cn/statuses/show?id={}&_={}",
        id,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    let (_, body) = http_get(&api, &headers)?;
    let v = parse_json_lenient(&body)?;
    let data = v.get("data").ok_or_else(|| {
        format!("微博接口没有返回内容（{}）：作品可能已删除或需要登录", json_err_msg(&v))
    })?;
    build_weibo_result(data, cookie, url, None)
}

fn parse_weibo_fid(fid: &str, cookie: &str, original: &str) -> Result<VideoResult, String> {
    let headers = with_cookie(
        hdrs(&[
            ("User-Agent", UA_CHROME),
            ("Referer", &format!("https://h5.video.weibo.com/show/{}", fid)),
            ("Origin", "https://h5.video.weibo.com"),
        ]),
        cookie,
    );
    let api = format!("https://h5.video.weibo.com/api/component?page=/show/{}", fid);
    let payload = format!("{{\"Component_Play_Playinfo\":{{\"oid\":\"{}\"}}}}", fid);
    let body = http_post_form(&api, &headers, &[("data", payload.as_str())])?;
    let v = parse_json_lenient(&body)?;
    let data = v
        .pointer("/data/Component_Play_Playinfo")
        .or_else(|| v.get("Component_Play_Playinfo"))
        .ok_or_else(|| format!("微博视频接口没有返回播放信息（{}）", json_err_msg(&v)))?;
    let mut title = pick_str(data, &["title"]);
    let author = data
        .get("author")
        .and_then(|x| {
            x.as_str()
                .map(|s| s.to_string())
                .or_else(|| x.get("screen_name").and_then(|y| y.as_str()).map(|s| s.to_string()))
                .or_else(|| x.get("name").and_then(|y| y.as_str()).map(|s| s.to_string()))
        })
        .unwrap_or_default();
    let avatar = first_nested_url(data, &[&["author", "avatar"], &["avatar"], &["author", "avatar_hd"]]);
    let cover = first_nested_url(data, &[&["cover_image"], &["cover"], &["image"]]);
    let text = clean_html(&pick_str(data, &["text", "content", "desc"]));
    if title.is_empty() {
        title = text.chars().take(40).collect();
    }
    let media_url = weibo_url_from(data).ok_or_else(|| "这条微博视频没有可用播放地址".to_string())?;
    let base = if title.is_empty() { format!("weibo_{}", fid.replace(':', "_")) } else { safe_name(&title) };
    let mh = media_hdrs(UA_CHROME, "https://weibo.com/", cookie);
    Ok(VideoResult {
        platform: VideoPlatform::Weibo,
        title: if title.is_empty() { base.clone() } else { title },
        author,
        avatar,
        cover,
        text,
        url: original.to_string(),
        medias: vec![VideoMedia {
            url: media_url,
            kind: MediaKind::Video,
            file_name: format!("{}.mp4", base),
            size: 0,
            quality: "高清".to_string(),
            headers: mh,
            is_hls: false,
            audio_url: String::new(),
        }],
        notice: String::new(),
    })
}

fn build_weibo_result(
    data: &Value,
    cookie: &str,
    original: &str,
    forced_fid: Option<&str>,
) -> Result<VideoResult, String> {
    let text = clean_html(&pick_str(data, &["text", "longText", "content"]));
    let author = data
        .pointer("/user/screen_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let avatar = first_nested_url(
        data,
        &[
            &["user", "avatar_hd"],
            &["user", "profile_image_url"],
            &["user", "avatar_large"],
        ],
    );
    let page_info = data.get("page_info").or_else(|| data.get("pageInfo"));
    let mut title = String::new();
    if let Some(p) = page_info {
        title = pick_str(p, &["title", "content1", "page_title"]);
        if title.is_empty() {
            title = p
                .pointer("/media_info/title")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
        }
    }
    if title.is_empty() {
        title = text.chars().take(40).collect();
    }
    let mut cover = page_info
        .map(|p| {
            first_nested_url(
                p,
                &[
                    &["page_pic"],
                    &["page_info", "page_pic"],
                    &["media_info", "big_pic_info", "pic_big", "url"],
                    &["media_info", "cover_image"],
                    &["media_info", "cover_image_ori"],
                    &["media_info", "video_pic"],
                ],
            )
        })
        .unwrap_or_default();
    if cover.is_empty() {
        if let Some(pic) = data
            .get("pics")
            .and_then(|x| x.as_array())
            .and_then(|a| a.first())
            .and_then(|x| x.pointer("/large/url"))
            .and_then(|x| x.as_str())
        {
            cover = safe_url(pic);
        }
    }
    let media_url = page_info
        .and_then(weibo_url_from)
        .or_else(|| data.get("page_info").and_then(weibo_url_from));
    let Some(media_url) = media_url else {
        return Err("这条微博里没有视频（可能是纯文字 / 图片微博）".into());
    };
    let fid = forced_fid
        .map(|s| s.to_string())
        .or_else(|| {
            page_info
                .and_then(|p| p.pointer("/media_info/oid").or_else(|| p.get("object_id")))
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_default();
    let base = if title.is_empty() {
        if fid.is_empty() { "weibo_video".to_string() } else { format!("weibo_{}", fid.replace(':', "_")) }
    } else {
        safe_name(&title)
    };
    let mh = media_hdrs(UA_CHROME, "https://weibo.com/", cookie);
    Ok(VideoResult {
        platform: VideoPlatform::Weibo,
        title: if title.is_empty() { base.clone() } else { title },
        author,
        avatar,
        cover: if cover.is_empty() { String::new() } else { cover },
        text,
        url: original.to_string(),
        medias: vec![VideoMedia {
            url: media_url,
            kind: MediaKind::Video,
            file_name: format!("{}.mp4", base),
            size: 0,
            quality: "高清".to_string(),
            headers: mh,
            is_hls: false,
            audio_url: String::new(),
        }],
        notice: String::new(),
    })
}

fn weibo_url_from(p: &Value) -> Option<String> {
    let media = p.get("media_info").or_else(|| p.get("mediaInfo"));
    if let Some(m) = media {
        for k in ["mp4_720p_mp4", "mp4_hd_mp4", "mp4_ld_mp4", "stream_url", "mp4_hd_url", "mp4_sd_url"] {
            if let Some(u) = m.get(k).and_then(|x| x.as_str()) {
                if !u.trim().is_empty() {
                    return Some(safe_url(u));
                }
            }
        }
    }
    if let Some(urls) = p.get("urls").and_then(|x| x.as_object()) {
        for k in ["mp4_720p_mp4", "mp4_hd_mp4", "mp4_ld_mp4"] {
            if let Some(u) = urls.get(k).and_then(|x| x.as_str()) {
                if !u.trim().is_empty() {
                    return Some(safe_url(u));
                }
            }
        }
        for v in urls.values() {
            if let Some(u) = v.as_str() {
                if u.starts_with("http") {
                    return Some(safe_url(u));
                }
            }
        }
    }
    for k in ["stream_url", "mp4_720p_mp4", "mp4_hd_mp4", "mp4_ld_mp4"] {
        if let Some(u) = p.get(k).and_then(|x| x.as_str()) {
            if !u.trim().is_empty() {
                return Some(safe_url(u));
            }
        }
    }
    // 部分 h5 接口把清晰度数组放在 data.url 里
    let u = first_nested_url(p, &[&["data", "url"], &["url"], &["video_url"]]);
    if !u.is_empty() {
        return Some(u);
    }
    None
}

// ---------------------------------------------------------------------------
// AcFun
// ---------------------------------------------------------------------------

fn parse_acfun(url: &str, cookie: &str) -> Result<VideoResult, String> {
    let ac_re = Regex::new(r"/v/ac(\d+)").map_err(|e| e.to_string())?;
    let mut id = ac_re.captures(url).map(|c| c[1].to_string()).unwrap_or_default();
    if id.is_empty() {
        let expanded = expand_url(
            url,
            &with_cookie(
                hdrs(&[("User-Agent", UA_CHROME), ("Referer", "https://www.acfun.cn/")]),
                cookie,
            ),
        )
        .unwrap_or_else(|_| url.to_string());
        id = ac_re.captures(&expanded).map(|c| c[1].to_string()).unwrap_or_default();
    }
    if id.is_empty() {
        return Err("没有在链接里找到 AcFun 视频号（ac 号）".into());
    }
    let api = format!(
        "https://www.acfun.cn/v/ac{}?quickViewId=videoInfo_new&ajaxpipe=1",
        id
    );
    let headers = with_cookie(
        hdrs(&[
            ("User-Agent", UA_CHROME),
            ("Referer", "https://www.acfun.cn/"),
            ("Accept-Language", "zh-CN,zh;q=0.9"),
        ]),
        cookie,
    );
    let (_, body) = http_get(&api, &headers)?;
    // ajaxpipe 响应结尾会附带 /*<!-- fetch-stream -->*/ 注释，截到最后一个 }
    let body_trim = body.trim();
    let body_clean = match body_trim.rfind('}') {
        Some(i) => &body_trim[..=i],
        None => body_trim,
    };
    let outer = parse_json_lenient(body_clean).map_err(|e| format!("AcFun 外层 {}", e))?;
    let html = outer
        .get("html")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "AcFun 页面没有返回视频信息".to_string())?;
    let raw = extract_inline_json(html, "window.videoInfo")
        .or_else(|| extract_inline_json(html, "videoInfo"))
        .ok_or_else(|| "AcFun 页面结构已变化（未找到 videoInfo）".to_string())?;
    let v = parse_json_lenient(&raw).map_err(|e| format!("AcFun videoInfo {}", e))?;
    let title = pick_str(&v, &["title"]);
    let mut author = pick_str(&v, &["userName", "username", "author"]);
    if author.is_empty() {
        author = v
            .pointer("/user/name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
    }
    let avatar = first_nested_url(&v, &[&["user", "avatar"], &["user", "headUrl"], &["user", "avatarUrl"]]);
    let cover = first_nested_url(&v, &[&["coverUrl"], &["cover"], &["videoInfo", "coverUrl"]]);
    let desc = clean_html(&pick_str(&v, &["description", "desc"]));
    let ks = v
        .pointer("/currentVideoInfo/ksPlayJson")
        .or_else(|| v.pointer("/videoInfo/ksPlayJson"))
        .or_else(|| v.get("ksPlayJson"));
    let ks_val = match ks {
        Some(Value::String(s)) => parse_json_lenient(s).unwrap_or(Value::Null),
        Some(x) => x.clone(),
        None => Value::Null,
    };
    let reps = ks_val
        .pointer("/adaptationSet/0/representation")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    if reps.is_empty() {
        return Err("这条 AcFun 视频没有可用的播放线路（可能是番剧 / 付费 / 已下架内容）".into());
    }
    let mut best_any: Option<(i64, String, String)> = None;
    let mut best_hd: Option<(i64, String, String)> = None;
    for r in &reps {
        let u = pick_str(r, &["url"]);
        if u.is_empty() {
            continue;
        }
        let q = pick_str(r, &["qualityType", "qualityLabel", "type"]);
        let rank = ac_quality_rank(&q);
        let cur = (rank, q, safe_url(&u));
        if best_any.as_ref().map(|b| rank > b.0).unwrap_or(true) {
            best_any = Some(cur.clone());
        }
        // 默认优先 1080P：4K 体积过大且部分设备解码吃力
        if rank <= 3 && best_hd.as_ref().map(|b| rank > b.0).unwrap_or(true) {
            best_hd = Some(cur);
        }
    }
    let Some((_, quality, m3u8_url)) = best_hd.or(best_any) else {
        return Err("AcFun 没有返回播放地址".into());
    };
    let base = if title.is_empty() { format!("acfun_{}", id) } else { safe_name(&title) };
    let mh = media_hdrs(UA_CHROME, "https://www.acfun.cn/", cookie);
    Ok(VideoResult {
        platform: VideoPlatform::AcFun,
        title: if title.is_empty() { base.clone() } else { title },
        author,
        avatar,
        cover,
        text: desc,
        url: format!("https://www.acfun.cn/v/ac{}", id),
        medias: vec![VideoMedia {
            url: m3u8_url,
            kind: MediaKind::Video,
            file_name: format!("{}.ts", base),
            size: 0,
            quality,
            headers: mh,
            is_hls: true,
            audio_url: String::new(),
        }],
        notice: "AcFun 使用 HLS 分片流，下载完成后合并保存为 .ts 文件（可用 VLC / PotPlayer 直接播放）".to_string(),
    })
}

fn ac_quality_rank(q: &str) -> i64 {
    let s = q.to_ascii_lowercase();
    if s.contains("4k") || s.contains("2160") {
        5
    } else if s.contains("1080p+") || s.contains("1080p60") {
        4
    } else if s.contains("1080") {
        3
    } else if s.contains("720") {
        2
    } else if s.contains("540") || s.contains("480") {
        1
    } else {
        0
    }
}

// ---------------------------------------------------------------------------
// 小红书
// ---------------------------------------------------------------------------

fn parse_xhs(url: &str, cookie: &str) -> Result<VideoResult, String> {
    let iphone_h = hdrs(&[
        ("User-Agent", UA_IPHONE),
        ("Referer", "https://www.xiaohongshu.com/"),
        ("Accept-Language", "zh-CN,zh;q=0.9"),
    ]);
    let mut final_url = url.to_string();
    let id_re = Regex::new(r"(?:/(?:explore|discovery/item|item)/([0-9a-fA-F]{24})|[?&](?:noteId|note_id)=([0-9a-fA-F]{24}))")
        .map_err(|e| e.to_string())?;
    let mut id = extract_xhs_id(&id_re, &final_url);
    if id.is_empty() || host_of(&final_url).contains("xhslink.com") {
        let up = expand_url(&final_url, &iphone_h).unwrap_or_else(|_| final_url.clone());
        let up_id = extract_xhs_id(&id_re, &up);
        if !up_id.is_empty() {
            id = up_id;
        }
        if host_of(&up).contains("xiaohongshu.com") {
            final_url = up;
        }
    }
    if id.is_empty() {
        return Err("没有在链接里找到小红书笔记 ID（请复制完整分享链接）".into());
    }
    let fetch_url = if host_of(&final_url).contains("xiaohongshu.com") && id_re.is_match(&final_url) {
        final_url.clone()
    } else {
        format!("https://www.xiaohongshu.com/explore/{}", id)
    };
    let headers = with_cookie(
        hdrs(&[
            ("User-Agent", UA_CHROME),
            ("Referer", "https://www.xiaohongshu.com/"),
            (
                "Accept",
                "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
            ),
            ("Accept-Language", "zh-CN,zh;q=0.9"),
        ]),
        cookie,
    );
    let mut html = String::new();
    let mut last_err = String::new();
    let mut urls_to_try = vec![fetch_url.clone()];
    if fetch_url.contains("/explore/") {
        urls_to_try.push(fetch_url.replacen("/explore/", "/discovery/item/", 1));
    } else if fetch_url.contains("/discovery/item/") {
        urls_to_try.push(fetch_url.replacen("/discovery/item/", "/explore/", 1));
    }
    for u in &urls_to_try {
        match http_get(u, &headers) {
            Ok((_, body)) => {
                if body.contains("__INITIAL_STATE__") && !body.contains("LOGIN_WALL") {
                    html = body;
                    break;
                }
                if body.contains("登录") || body.contains("login") {
                    last_err = "小红书要求登录".to_string();
                } else {
                    last_err = "小红书页面没有笔记数据".to_string();
                }
            }
            Err(e) => last_err = e,
        }
    }
    if html.is_empty() {
        if cookie.trim().is_empty() {
            return Err("小红书要求登录后才能解析（请在「视频账号」粘贴小红书网页版 Cookie 后重试）".into());
        }
        return Err(format!(
            "小红书解析失败：{}（Cookie 可能已失效，请在「视频账号」重新粘贴）",
            last_err
        ));
    }
    let raw = extract_inline_json(&html, "window.__INITIAL_STATE__")
        .ok_or_else(|| "小红书页面结构已变化（未找到 __INITIAL_STATE__）".to_string())?;
    let cleaned = raw.replace("undefined", "null");
    let state = parse_json_lenient(&cleaned)?;
    let note = find_xhs_note(&state, &id).ok_or_else(|| {
        "小红书页面里没有找到该笔记（可能需要登录、Cookie 已失效或笔记已删除）".to_string()
    })?;
    let title = pick_str(note, &["title"]);
    let desc = pick_str(note, &["desc", "description"]);
    let author = note
        .pointer("/user/nickname")
        .or_else(|| note.pointer("/user/name"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let avatar = first_nested_url(note, &[&["user", "avatar"], &["user", "image"], &["user", "avatarUrl"]]);
    let note_type = pick_str(note, &["type"]);
    let stream = note
        .pointer("/video/media/stream")
        .or_else(|| note.pointer("/video/media/stream").and_then(|x| x.get("stream")));
    let mut video_url = String::new();
    let mut quality = String::new();
    let mut cover = first_nested_url(
        note,
        &[
            &["video", "image"],
            &["video", "cover"],
            &["imageList", "0", "urlDefault"],
            &["image_list", "0", "url_default"],
        ],
    );
    if let Some(st) = stream.and_then(|x| x.as_object()) {
        let mut best: Option<(i64, String, String)> = None;
        for (codec, val) in st {
            let arr = match val.as_array() {
                Some(a) => a,
                None => continue,
            };
            for item in arr {
                let u = item
                    .get("masterUrl")
                    .or_else(|| item.get("master_url"))
                    .or_else(|| item.get("backupUrls").and_then(|x| x.as_array()).and_then(|a| a.first()))
                    .and_then(|x| x.as_str())
                    .unwrap_or("");
                if u.is_empty() {
                    continue;
                }
                let br = pick_u64(item, &["videoBitrate", "avgBitrate", "bitrate"]);
                let q = pick_str(item, &["qualityType", "qualityDesc", "quality"]);
                let rank = br.max(ac_quality_rank(&q));
                if best.as_ref().map(|b| rank > b.0).unwrap_or(true) {
                    best = Some((rank, if q.is_empty() { codec.clone() } else { q }, safe_url(u)));
                }
            }
        }
        if let Some((_, q, u)) = best {
            video_url = u;
            quality = q;
        }
    }
    let base = if !title.is_empty() {
        safe_name(&title)
    } else if !desc.is_empty() {
        safe_name(&desc.chars().take(40).collect::<String>())
    } else {
        format!("xhs_{}", id)
    };
    let mh = media_hdrs(UA_CHROME, "https://www.xiaohongshu.com/", cookie);
    let mut medias = Vec::new();
    if !video_url.is_empty() && note_type != "normal" {
        medias.push(VideoMedia {
            url: video_url,
            kind: MediaKind::Video,
            file_name: format!("{}.mp4", base),
            size: 0,
            quality: if quality.is_empty() { "原画".to_string() } else { quality },
            headers: mh.clone(),
            is_hls: false,
            audio_url: String::new(),
        });
    } else {
        let imgs = note
            .get("imageList")
            .or_else(|| note.get("image_list"))
            .and_then(|x| x.as_array());
        if let Some(arr) = imgs {
            for (i, img) in arr.iter().enumerate() {
                let u = first_nested_url(
                    img,
                    &[
                        &["urlDefault"],
                        &["url_default"],
                        &["url"],
                        &["infoList", "0", "url"],
                        &["info_list", "0", "url"],
                    ],
                );
                if u.is_empty() {
                    continue;
                }
                let ext = ext_for(&u, "jpg");
                medias.push(VideoMedia {
                    url: u,
                    kind: MediaKind::Image,
                    file_name: format!("{}_{}.{}", base, i + 1, ext),
                    size: 0,
                    quality: format!("图 {}", i + 1),
                    headers: mh.clone(),
                    is_hls: false,
                    audio_url: String::new(),
                });
            }
        }
    }
    if medias.is_empty() {
        return Err("小红书笔记里没有找到视频或图片地址（可能需要登录 Cookie 后重试）".into());
    }
    if cover.is_empty() {
        cover = medias.first().map(|m| m.url.clone()).unwrap_or_default();
    }
    let notice = if medias.iter().all(|m| m.kind == MediaKind::Image) {
        format!("图文笔记，共 {} 张图片", medias.len())
    } else {
        String::new()
    };
    Ok(VideoResult {
        platform: VideoPlatform::Xhs,
        title: if title.is_empty() { base } else { title },
        author,
        avatar,
        cover,
        text: desc,
        url: format!("https://www.xiaohongshu.com/explore/{}", id),
        medias,
        notice,
    })
}

fn extract_xhs_id(re: &Regex, url: &str) -> String {
    if let Some(c) = re.captures(url) {
        for i in 1..=2 {
            if let Some(m) = c.get(i) {
                if !m.as_str().is_empty() {
                    return m.as_str().to_string();
                }
            }
        }
    }
    String::new()
}

fn find_xhs_note<'a>(state: &'a Value, id: &str) -> Option<&'a Value> {
    // 1) explore 页：note.noteDetailMap[id].note
    if let Some(detail) = state
        .pointer("/note/noteDetailMap")
        .and_then(|x| x.get(id))
        .and_then(|x| x.get("note"))
    {
        if detail.get("video").is_some() || detail.get("imageList").is_some() {
            return Some(detail);
        }
    }
    if let Some(map) = state.pointer("/note/noteDetailMap").and_then(|x| x.as_object()) {
        for v in map.values() {
            if let Some(n) = v.get("note") {
                if n.get("video").is_some() || n.get("imageList").is_some() {
                    return Some(n);
                }
            }
        }
    }
    // 2) discovery 页：noteData.data.noteData
    if let Some(n) = state.pointer("/noteData/data/noteData") {
        if n.get("video").is_some() || n.get("imageList").is_some() {
            return Some(n);
        }
    }
    // 3) 兜底：递归查找带 noteId / id 匹配的 note
    fn dfs<'a>(v: &'a Value, id: &str, depth: usize) -> Option<&'a Value> {
        if depth > 8 {
            return None;
        }
        match v {
            Value::Object(m) => {
                let nid = m
                    .get("noteId")
                    .or_else(|| m.get("note_id"))
                    .or_else(|| m.get("id"))
                    .and_then(|x| x.as_str());
                if nid == Some(id) && (m.contains_key("video") || m.contains_key("imageList") || m.contains_key("image_list")) {
                    return Some(v);
                }
                for val in m.values() {
                    if let Some(f) = dfs(val, id, depth + 1) {
                        return Some(f);
                    }
                }
                None
            }
            Value::Array(a) => a.iter().find_map(|x| dfs(x, id, depth + 1)),
            _ => None,
        }
    }
    dfs(state, id, 0)
}

// ---------------------------------------------------------------------------
// Pixiv（插画 / 漫画 / 部分动图，按图片下载）
// ---------------------------------------------------------------------------

fn parse_pixiv(url: &str, cookie: &str) -> Result<VideoResult, String> {
    let re = Regex::new(r"(?:illust_id=|/artworks/|/i/)(\d+)").map_err(|e| e.to_string())?;
    let resolved = if let Some(s) = url.strip_prefix("https://pixiv.net") {
        format!("https://www.pixiv.net{}", s)
    } else {
        url.to_string()
    };
    let id = re
        .captures(&resolved)
        .map(|c| c[1].to_string())
        .ok_or_else(|| "没有在链接里找到 Pixiv 作品 ID".to_string())?;
    let headers = with_cookie(
        hdrs(&[
            ("User-Agent", UA_CHROME),
            ("Referer", &format!("https://www.pixiv.net/artworks/{}", id)),
            ("Accept", "application/json"),
            ("Accept-Language", "zh-CN,zh;q=0.9"),
        ]),
        cookie,
    );
    let api = format!("https://www.pixiv.net/ajax/illust/{}", id);
    let (_, body) = http_get(&api, &headers)?;
    let v = parse_json_lenient(&body)?;
    if v.get("error").and_then(|x| x.as_bool()).unwrap_or(false) {
        let msg = pick_str(&v, &["message"]);
        let msg = if msg.is_empty() { "Pixiv 返回错误".to_string() } else { msg };
        if msg.contains("R-18") || msg.contains("login") || msg.contains("登录") || cookie.trim().is_empty() {
            return Err(format!("{}（可能需要登录后粘贴 Pixiv Cookie）", msg));
        }
        return Err(msg);
    }
    let d = v.get("body").ok_or_else(|| "Pixiv 没有返回作品信息".to_string())?;
    let illust_type = d.get("illustType").and_then(|x| x.as_i64()).unwrap_or(0);
    if illust_type == 2 {
        return Err("Pixiv 动图（ugoira）暂不支持解析，请下载普通插画 / 漫画作品".into());
    }
    let title = pick_str(d, &["title"]);
    let author = pick_str(d, &["userName"]);
    let avatar = safe_url(&pick_str(d, &["profileImageUrl"]));
    let cover = safe_url(&pick_str(d, &["url"]));
    let desc = clean_html(&pick_str(d, &["description"]));
    let page_count = d.get("pageCount").and_then(|x| x.as_i64()).unwrap_or(1).max(1);
    let pages_api = format!("https://www.pixiv.net/ajax/illust/{}/pages", id);
    let (_, pb) = http_get(&pages_api, &headers)?;
    let pv = parse_json_lenient(&pb)?;
    let mut medias = Vec::new();
    let base = if title.is_empty() { format!("pixiv_{}", id) } else { safe_name(&title) };
    if let Some(arr) = pv.get("body").and_then(|x| x.as_array()) {
        for (i, page) in arr.iter().enumerate() {
            let u = page
                .pointer("/urls/original")
                .or_else(|| page.pointer("/urls/regular"))
                .and_then(|x| x.as_str())
                .unwrap_or("");
            if u.is_empty() {
                continue;
            }
            let ext = ext_for(u, "jpg");
            medias.push(VideoMedia {
                url: safe_url(u),
                kind: MediaKind::Image,
                file_name: format!("{}_{}.{}", base, i + 1, ext),
                size: 0,
                quality: format!("原图 {}/{}", i + 1, arr.len()),
                headers: headers.clone(),
                is_hls: false,
                audio_url: String::new(),
            });
        }
    }
    if medias.is_empty() {
        return Err("Pixiv 没有返回图片地址（可能需要登录 Cookie）".into());
    }
    let notice = if page_count > 1 {
        format!("共 {} 张图片，按原图下载", page_count)
    } else {
        "Pixiv 插画按原图下载".to_string()
    };
    Ok(VideoResult {
        platform: VideoPlatform::Pixiv,
        title: if title.is_empty() { base } else { title },
        author,
        avatar,
        cover,
        text: desc,
        url: format!("https://www.pixiv.net/artworks/{}", id),
        medias,
        notice,
    })
}

// ---------------------------------------------------------------------------
// HLS (m3u8) 分片下载
// ---------------------------------------------------------------------------

fn hls_get_text(agent: &ureq::Agent, url: &str, headers: &[(String, String)]) -> Result<String, String> {
    let mut req = agent.get(url);
    for (k, v) in headers {
        if !k.eq_ignore_ascii_case("range") {
            req = req.set(k, v);
        }
    }
    match req.call() {
        Ok(resp) => {
            let mut r = resp.into_reader();
            let mut bytes = Vec::new();
            r.read_to_end(&mut bytes).map_err(|e| format!("读取播放列表失败：{}", e))?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        }
        Err(ureq::Error::Status(code, _)) => Err(format!("播放列表返回 HTTP {}", code)),
        Err(e) => Err(format!("读取播放列表失败：{}", e)),
    }
}

fn m3u8_variant(text: &str, base_url: &str) -> Option<String> {
    if !text.contains("#EXT-X-STREAM-INF") {
        return None;
    }
    let lines: Vec<&str> = text.lines().map(|l| l.trim()).collect();
    let mut best: Option<(u64, String)> = None;
    let re_bw = Regex::new(r"BANDWIDTH=(\d+)").ok();
    for i in 0..lines.len() {
        if !lines[i].starts_with("#EXT-X-STREAM-INF") {
            continue;
        }
        let bw = re_bw
            .as_ref()
            .and_then(|re| re.captures(lines[i]))
            .and_then(|c| c[1].parse::<u64>().ok())
            .unwrap_or(0);
        let mut j = i + 1;
        while j < lines.len() && (lines[j].is_empty() || lines[j].starts_with('#')) {
            j += 1;
        }
        if j < lines.len() {
            let u = resolve_url(base_url, lines[j]);
            if best.as_ref().map(|b| bw > b.0).unwrap_or(true) {
                best = Some((bw, u));
            }
        }
    }
    best.map(|b| b.1)
}

fn m3u8_segments(text: &str, base_url: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        out.push(resolve_url(base_url, l));
    }
    out
}

/// 下载 HLS 播放列表并合并为单个 .ts 文件
pub fn download_hls(
    url: &str,
    headers: &[(String, String)],
    dest: &Path,
    prog: &DlProgress,
    cancel: &AtomicBool,
    opts: &DownloadOpts,
) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(12))
        .timeout_read(Duration::from_secs(60))
        .timeout_write(Duration::from_secs(25))
        .build();
    let mut playlist_url = url.to_string();
    let mut text = hls_get_text(&agent, &playlist_url, headers)?;
    if let Some(variant) = m3u8_variant(&text, &playlist_url) {
        playlist_url = variant;
        text = hls_get_text(&agent, &playlist_url, headers)?;
    }
    if text.contains("#EXT-X-KEY") && text.to_ascii_uppercase().contains("METHOD=AES-128") {
        return Err("该 HLS 流已加密（AES-128），暂不支持合并下载".into());
    }
    let segs = m3u8_segments(&text, &playlist_url);
    if segs.is_empty() {
        return Err("HLS 播放列表里没有分片".into());
    }
    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let part = dest.with_extension("ts.part");
    let file = File::create(&part).map_err(|e| format!("创建临时文件失败：{}", e))?;
    let mut writer = BufWriter::with_capacity(opts.buffer_size.clamp(8 * 1024, 1024 * 1024), file);
    let attempts = opts.attempts().max(1);
    let mut done: u64 = 0;
    let mut est_total: u64 = 0;
    for (i, seg) in segs.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            let _ = std::fs::remove_file(&part);
            return Err("已取消".into());
        }
        if let Some(p) = Some(prog) {
            p.set_msg(&format!("正在下载 HLS 分片 {}/{}", i + 1, segs.len()));
        }
        let mut last_err = String::new();
        let mut data: Option<Vec<u8>> = None;
        for attempt in 0..attempts {
            if cancel.load(Ordering::Relaxed) {
                let _ = std::fs::remove_file(&part);
                return Err("已取消".into());
            }
            let mut req = agent.get(seg);
            for (k, v) in headers {
                if !k.eq_ignore_ascii_case("range") {
                    req = req.set(k, v);
                }
            }
            match req.call() {
                Ok(resp) => {
                    let mut r = resp.into_reader();
                    let mut buf = vec![0u8; opts.buffer_size.clamp(8 * 1024, 1024 * 1024)];
                    let mut out = Vec::new();
                    let mut ok = true;
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            ok = false;
                            break;
                        }
                        match r.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => out.extend_from_slice(&buf[..n]),
                            Err(e) => {
                                last_err = format!("读取分片数据失败：{}", e);
                                ok = false;
                                break;
                            }
                        }
                    }
                    if ok && !out.is_empty() {
                        data = Some(out);
                        break;
                    }
                }
                Err(ureq::Error::Status(code, _)) => last_err = format!("HTTP {}", code),
                Err(e) => last_err = format!("网络错误：{}", e),
            }
            if attempt + 1 < attempts {
                std::thread::sleep(Duration::from_millis(350 * (attempt as u64 + 1)));
            }
        }
        let Some(bytes) = data else {
            let _ = std::fs::remove_file(&part);
            return Err(format!("分片 {}/{} 下载失败：{}", i + 1, segs.len(), last_err));
        };
        writer
            .write_all(&bytes)
            .map_err(|e| format!("写入分片失败：{}", e))?;
        done += bytes.len() as u64;
        if i == 0 {
            est_total = bytes.len() as u64 * segs.len() as u64;
        }
        let total = est_total.max(done);
        prog.total.store(total, Ordering::Relaxed);
        prog.done.store(done, Ordering::Relaxed);
    }
    writer.flush().map_err(|e| format!("刷新文件失败：{}", e))?;
    drop(writer);
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(&part, dest).map_err(|e| format!("保存文件失败：{}", e))?;
    prog.total.store(done.max(1), Ordering::Relaxed);
    prog.done.store(done, Ordering::Relaxed);
    Ok(())
}

/// B 站 DASH 分轨合轨下载（对齐 YunX 原版 `dashMergeDownload`）：
/// 视频轨 + 音轨各自单连接流式下载（断流带 Range 续写）到临时目录 → 纯 Rust 重封装为
/// 标准 MP4 → 原子替换保存；任何一步失败都不把半成品留在下载目录，临时目录始终清理。
pub fn download_dash_merge(
    video_url: &str,
    audio_url: &str,
    headers: &[(String, String)],
    dest: &Path,
    prog: &DlProgress,
    cancel: &AtomicBool,
    opts: &DownloadOpts,
) -> Result<(), String> {
    if video_url.trim().is_empty() || audio_url.trim().is_empty() {
        return Err("DASH 分轨地址不完整（缺少视频轨或音轨）".into());
    }
    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let base_name = dest
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "video".into());
    let work = dest
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".dash_{}_{}_{}", base_name, std::process::id(), stamp));
    // 清理上次异常退出遗留的同名合轨临时目录（同一保存文件不会并发下载）
    if let Some(parent) = dest.parent() {
        let prefix = format!(".dash_{}_", base_name);
        if let Ok(rd) = std::fs::read_dir(parent) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().starts_with(&prefix) {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
    }
    std::fs::create_dir_all(&work).map_err(|e| format!("创建合轨临时目录失败：{}", e))?;
    let video_tmp = work.join("video.m4s");
    let audio_tmp = work.join("audio.m4s");
    let merged_tmp = work.join("merged.mp4");
    let res = (|| -> Result<(), String> {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(12))
            .timeout_read(Duration::from_secs(90))
            .timeout_write(Duration::from_secs(25))
            .build();
        let v_len = probe_dash_size(&agent, video_url, headers);
        let a_len = probe_dash_size(&agent, audio_url, headers);
        let total = if v_len > 0 && a_len > 0 { v_len + a_len } else { 0 };
        prog.total.store(total, Ordering::Relaxed);
        prog.done.store(0, Ordering::Relaxed);
        prog.set_msg("正在下载 DASH 视频轨…");
        stream_dash_track(&agent, video_url, headers, &video_tmp, prog, cancel, 0, v_len, opts)?;
        let v_done = std::fs::metadata(&video_tmp).map(|m| m.len()).unwrap_or(v_len);
        if total > 0 {
            prog.done.store(v_done.min(total), Ordering::Relaxed);
        } else {
            prog.done.store(v_done, Ordering::Relaxed);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        prog.set_msg("正在下载 DASH 音轨…");
        stream_dash_track(&agent, audio_url, headers, &audio_tmp, prog, cancel, v_done, a_len, opts)?;
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        // 合轨阶段：进度条 / 状态切到「合并中 n%」，避免停在 100% 像卡死
        let dl_done = prog.done.load(Ordering::Relaxed);
        prog.total.store(dl_done.max(1), Ordering::Relaxed);
        prog.done.store(dl_done, Ordering::Relaxed);
        prog.set_merging(true);
        prog.set_merge_percent(0);
        prog.set_msg("正在合并视频与音频…");
        let mux_res = crate::dash::mux_mp4(&video_tmp, &audio_tmp, &merged_tmp, cancel, |pct| {
            prog.set_merge_percent(pct as u64);
        });
        prog.set_merging(false);
        mux_res?;
        if dest.exists() {
            let _ = std::fs::remove_file(dest);
        }
        if std::fs::rename(&merged_tmp, dest).is_err() {
            std::fs::copy(&merged_tmp, dest).map_err(|e| format!("保存合并视频失败：{}", e))?;
        }
        let size = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        prog.total.store(size.max(1), Ordering::Relaxed);
        prog.done.store(size, Ordering::Relaxed);
        prog.set_msg("");
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&work);
    res
}

fn probe_dash_size(agent: &ureq::Agent, url: &str, headers: &[(String, String)]) -> u64 {
    let mut req = agent.get(url);
    for (k, v) in headers {
        if !k.eq_ignore_ascii_case("range") {
            req = req.set(k, v);
        }
    }
    let resp = match req.set("Range", "bytes=0-0").call() {
        Ok(r) => r,
        Err(_) => return 0,
    };
    if let Some(cr) = resp.header("content-range") {
        if let Some(total) = cr.rsplit('/').next().and_then(|s| s.trim().parse::<u64>().ok()) {
            if total > 0 {
                return total;
            }
        }
    }
    resp.header("content-length")
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

fn stream_dash_track(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(String, String)],
    path: &Path,
    prog: &DlProgress,
    cancel: &AtomicBool,
    base_done: u64,
    expected_len: u64,
    opts: &DownloadOpts,
) -> Result<(), String> {
    let attempts = opts.attempts().max(1);
    let mut last_err = String::new();
    for attempt in 0..attempts {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        let mut have = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if expected_len > 0 && have >= expected_len {
            prog.done.store(base_done + have, Ordering::Relaxed);
            return Ok(());
        }
        let mut req = agent.get(url);
        for (k, v) in headers {
            let kl = k.to_ascii_lowercase();
            if kl != "range" && kl != "host" && kl != "content-length" {
                req = req.set(k, v);
            }
        }
        if have > 0 {
            req = req.set("Range", &format!("bytes={}-", have));
        }
        match req.call() {
            Ok(resp) => {
                let status = resp.status();
                if status == 416 && have > 0 {
                    // 已下完（或服务端拒绝继续 Range）：当作完成交给合轨校验
                    prog.done.store(base_done + have, Ordering::Relaxed);
                    return Ok(());
                }
                let append = status == 206 && have > 0;
                if !append {
                    have = 0;
                }
                let mut file = OpenOptions::new()
                    .create(true)
                    .write(true)
                    .append(append)
                    .truncate(!append)
                    .open(path)
                    .map_err(|e| format!("创建分轨临时文件失败：{}", e))?;
                let mut reader = resp.into_reader();
                let mut buf = vec![0u8; opts.buffer_size.clamp(8 * 1024, 1024 * 1024)];
                prog.done.store(base_done + have, Ordering::Relaxed);
                let mut read_err: Option<String> = None;
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        return Err("已取消".into());
                    }
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            file.write_all(&buf[..n])
                                .map_err(|e| format!("写入分轨临时文件失败：{}", e))?;
                            have += n as u64;
                            prog.done.store(base_done + have, Ordering::Relaxed);
                        }
                        Err(e) => {
                            read_err = Some(format!("读取分轨数据中断：{}", e));
                            break;
                        }
                    }
                }
                if read_err.is_none() && (expected_len == 0 || have >= expected_len) {
                    return Ok(());
                }
                // 断流或连接提前结束：保留已写部分，下一轮带 Range 续传
                last_err = match read_err {
                    Some(e) => e,
                    None => format!("分轨连接提前结束（{}/{} 字节）", have, expected_len),
                };
                if attempt + 1 < attempts {
                    std::thread::sleep(Duration::from_millis(400 * (attempt as u64 + 1)));
                }
            }
            Err(ureq::Error::Status(code, _)) => {
                last_err = format!("HTTP {}", code);
                if attempt + 1 < attempts {
                    std::thread::sleep(Duration::from_millis(400 * (attempt as u64 + 1)));
                }
            }
            Err(e) => {
                last_err = format!("网络错误：{}", e);
                if attempt + 1 < attempts {
                    std::thread::sleep(Duration::from_millis(400 * (attempt as u64 + 1)));
                }
            }
        }
    }
    Err(format!("DASH 分轨下载失败：{}", last_err))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_bili_nav_logged_and_anon() {
        let ok = parse_bili_info_json(r#"{"code":0,"data":{"isLogin":true,"uname":"测试UP主","mid":12345678}}"#);
        assert_eq!(ok.valid, Some(true));
        assert_eq!(ok.nickname, "测试UP主");
        assert_eq!(ok.account, "12345678");
        let anon = parse_bili_info_json(r#"{"code":-101,"message":"账号未登录","data":{"isLogin":false}}"#);
        assert_eq!(anon.valid, Some(false));
    }

    #[test]
    fn parse_xhs_state_logged_and_anon() {
        let logged = r#"<script>window.__INITIAL_STATE__={"global":{},"user":{"loggedIn":true,"activated":true,"userInfo":{"userId":"5f123abc000000000100abcd","redId":"xiaohongshu123","nickname":"果果妈"},"follow":[],"userPageData":{},"activeTab":{"key":0}}</script>"#;
        let i1 = parse_xhs_info_html(logged);
        assert_eq!(i1.valid, Some(true));
        assert_eq!(i1.nickname, "果果妈");
        assert_eq!(i1.account, "xiaohongshu123");

        let anon = r#"<script>window.__INITIAL_STATE__={"user":{"loggedIn":false,"activated":false,"userInfo":{"userId":undefined,"redId":undefined},"follow":[],"userPageData":{},"activeTab":{"key":0},"bannedInfo":{}}}</script>"#;
        let i2 = parse_xhs_info_html(anon);
        assert_eq!(i2.valid, Some(false));
    }

    #[test]
    fn parse_pixiv_global_data() {
        let html = r#"<html><head><meta name="global-data" content="{&quot;userData&quot;:{&quot;id&quot;:&quot;88223344&quot;,&quot;name&quot;:&quot;画师A&quot;}}"></head></html>"#;
        let i1 = parse_pixiv_info_html(html);
        assert_eq!(i1.valid, Some(true));
        assert_eq!(i1.nickname, "画师A");
        assert_eq!(i1.account, "88223344");

        let anon = r#"<meta name="global-data" content="{&quot;userData&quot;:{&quot;id&quot;:&quot;&quot;}}">"#;
        assert_eq!(parse_pixiv_info_html(anon).valid, Some(false));
    }

    #[test]
    #[ignore]
    fn live_video_info_anon_smoke() {
        let b = account_info(COOKIE_BILIBILI, "SESSDATA=invalid_probe_value");
        assert_eq!(b.valid, Some(false), "bili err={}", b.err);
        let x = account_info(COOKIE_XHS, "web_session=010197badbadbadbadbadba; a1=18d123456789abcdef1234567890abcdef1234567890");
        assert_eq!(x.valid, Some(false), "xhs err={}", x.err);
    }
}
