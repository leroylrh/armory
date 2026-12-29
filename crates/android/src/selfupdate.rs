//! Android 端检查更新：Gitee Release API → Release 页面 HTML 兜底 → Tags API。
//! 只负责查询与挑选 Android 安装包；下载交给任务队列里的统一下载任务。

use armory_core::download;
use std::collections::HashSet;

pub const REPO_URL: &str = "https://gitee.com/luoronghui/soft-manager";
pub const OWNER: &str = "luoronghui";
pub const REPO: &str = "soft-manager";
const API_BASE: &str = "https://gitee.com/api/v5";

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: String,
    pub name: String,
    pub body: String,
    pub html_url: String,
    pub published_at: String,
    pub assets: Vec<Asset>,
    pub source: &'static str,
}

pub fn releases_page_url() -> String {
    format!("{}/releases", REPO_URL)
}

pub fn releases_latest_url() -> String {
    format!("{}/releases/latest", REPO_URL)
}

pub fn release_tag_url(tag: &str) -> String {
    format!("{}/releases/tag/{}", REPO_URL, tag)
}

pub fn parse_ver(s: &str) -> Option<(u64, u64, u64)> {
    let t = s.trim().trim_start_matches(['v', 'V']);
    let core: String = t.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    if core.is_empty() {
        return None;
    }
    let mut it = core.split('.').map(|p| p.parse::<u64>().ok());
    let a = it.next().flatten()?;
    let b = it.next().flatten().unwrap_or(0);
    let c = it.next().flatten().unwrap_or(0);
    Some((a, b, c))
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    match (parse_ver(remote), parse_ver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

/// 从 Release 资产里挑选 Android 安装包：只认 .apk，优先 universal / arm64 / android。
pub fn pick_asset(assets: &[Asset]) -> Option<&Asset> {
    fn score(n: &str) -> i32 {
        let l = n.to_lowercase();
        let mut s = 0;
        if l.ends_with(".apk") {
            s += 10;
            if l.contains("universal") {
                s += 5;
            }
            if l.contains("arm64") {
                s += 4;
            }
            if l.contains("android") || l.contains("armory") {
                s += 2;
            }
            if l.contains("x86") {
                s -= 1;
            }
        } else {
            s -= 20;
        }
        s
    }
    assets.iter().filter(|a| a.name.to_lowercase().ends_with(".apk")).max_by_key(|a| score(&a.name))
}

fn get_json(agent: &ureq::Agent, url: &str) -> Result<serde_json::Value, (u16, String)> {
    match agent.get(url).set("Accept", "application/json").call() {
        Ok(resp) => {
            let s = resp.into_string().map_err(|e| (0u16, e.to_string()))?;
            serde_json::from_str(&s).map_err(|e| (0u16, format!("JSON 解析失败: {}", e)))
        }
        Err(ureq::Error::Status(code, _)) => Err((code, format!("HTTP {}", code))),
        Err(e) => Err((0, e.to_string())),
    }
}

fn with_token(base: &str, token: &str) -> String {
    if token.is_empty() {
        base.to_string()
    } else if base.contains('?') {
        format!("{}&access_token={}", base, token)
    } else {
        format!("{}?access_token={}", base, token)
    }
}

fn release_from_json(v: &serde_json::Value, source: &'static str) -> Option<ReleaseInfo> {
    let tag = v.get("tag_name").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    if tag.is_empty() {
        return None;
    }
    let version = parse_ver(&tag)
        .map(|(a, b, c)| format!("{}.{}.{}", a, b, c))
        .unwrap_or_else(|| tag.trim_start_matches(['v', 'V']).to_string());
    let mut assets = Vec::new();
    if let Some(arr) = v.get("assets").and_then(|a| a.as_array()) {
        for a in arr {
            let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let url = a.get("browser_download_url").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let size = a.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
            if !name.is_empty() && !url.is_empty() {
                assets.push(Asset { name, url, size });
            }
        }
    }
    let html_url = v
        .get("html_url")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| release_tag_url(&tag));
    Some(ReleaseInfo {
        version,
        tag,
        name: v.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        body: v.get("body").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        html_url,
        published_at: v
            .get("created_at")
            .or_else(|| v.get("published_at"))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        assets,
        source,
    })
}

fn error_hint(code: u16, token: &str) -> String {
    match code {
        401 => "Gitee 令牌无效或已过期，请在设置里更新私人令牌".to_string(),
        403 => "Gitee API 访问受限（限流或需要私人令牌）".to_string(),
        404 => {
            if token.is_empty() {
                "Gitee API 返回 404：仓库为私有（需在设置填写私人令牌）或尚无 Release".to_string()
            } else {
                "Gitee API 返回 404：尚无 Release".to_string()
            }
        }
        _ => String::new(),
    }
}

pub fn check_latest(token: &str) -> Result<ReleaseInfo, String> {
    let token = token.trim();
    let agent = download::new_agent();
    let mut notes: Vec<String> = Vec::new();

    let latest = with_token(&format!("{}/repos/{}/{}/releases/latest", API_BASE, OWNER, REPO), token);
    match get_json(&agent, &latest) {
        Ok(v) => {
            if let Some(info) = release_from_json(&v, "Gitee Release API") {
                return Ok(info);
            }
            notes.push("Release API 返回内容缺少 tag_name".into());
        }
        Err((code, msg)) => {
            let h = error_hint(code, token);
            notes.push(if h.is_empty() { format!("Release API: {}", msg) } else { h });
        }
    }

    match html_release(&agent, None) {
        Ok(info) => {
            if !info.assets.is_empty() || !info.body.is_empty() {
                return Ok(info);
            }
        }
        Err(e) => notes.push(format!("Release 页面: {}", e)),
    }

    let tags = with_token(&format!("{}/repos/{}/{}/tags", API_BASE, OWNER, REPO), token);
    if let Ok(v) = get_json(&agent, &tags) {
        if let Some(arr) = v.as_array() {
            let mut best: Option<((u64, u64, u64), String)> = None;
            for t in arr {
                let name = t.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
                if let Some(ver) = parse_ver(&name) {
                    if best.as_ref().map(|b| ver > b.0).unwrap_or(true) {
                        best = Some((ver, name));
                    }
                }
            }
            if let Some(((a, b, c), tag)) = best {
                let ver = format!("{}.{}.{}", a, b, c);
                return Ok(html_release(&agent, Some(&tag)).unwrap_or_else(|_| tag_only_release(tag, ver, "Gitee API 标签")));
            }
        }
    }

    let nothing_published = notes.iter().any(|n| n.contains("尚无 Release")) && notes.iter().any(|n| n.contains("暂无版本标签"));
    if nothing_published {
        return Err("Gitee 仓库尚无 Release 或版本标签".into());
    }
    Err(notes.join("；"))
}

fn tag_only_release(tag: String, version: String, source: &'static str) -> ReleaseInfo {
    ReleaseInfo {
        name: format!("v{}", version),
        body: String::new(),
        html_url: release_tag_url(&tag),
        published_at: String::new(),
        assets: Vec::new(),
        source,
        tag,
        version,
    }
}

fn tag_only(tag: String, version: String) -> ReleaseInfo {
    tag_only_release(tag, version, "Gitee API 标签")
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn html_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < s.len() {
        let ch = s[i..].chars().next().unwrap();
        if ch == '&' {
            if let Some(semi) = s[i..].find(';') {
                if semi > 0 && semi <= 12 {
                    let ent = &s[i + 1..i + semi];
                    let rep: Option<String> = if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                        u32::from_str_radix(hex, 16).ok().and_then(char::from_u32).map(|c| c.to_string())
                    } else if let Some(dec) = ent.strip_prefix('#') {
                        dec.parse::<u32>().ok().and_then(char::from_u32).map(|c| c.to_string())
                    } else {
                        match ent {
                            "amp" => Some("&".into()),
                            "lt" => Some("<".into()),
                            "gt" => Some(">".into()),
                            "quot" => Some("\"".into()),
                            "apos" => Some("'".into()),
                            "nbsp" => Some(" ".into()),
                            _ => None,
                        }
                    };
                    if let Some(r) = rep {
                        out.push_str(&r);
                        i += semi + 1;
                        continue;
                    }
                }
            }
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn tag_from_release_url(url: &str) -> Option<String> {
    let idx = url.find("/releases/tag/")?;
    let rest = &url[idx + "/releases/tag/".len()..];
    let tag = rest.split(['?', '#', '/']).next().unwrap_or("").trim();
    if tag.is_empty() {
        None
    } else {
        Some(percent_decode(tag))
    }
}

fn release_from_html(html: &str, tag_hint: Option<&str>, final_url: &str) -> Option<ReleaseInfo> {
    let tag = tag_from_release_url(final_url).or_else(|| tag_hint.map(|s| s.to_string()))?;
    let version = parse_ver(&tag)
        .map(|(a, b, c)| format!("{}.{}.{}", a, b, c))
        .unwrap_or_else(|| tag.trim_start_matches(['v', 'V']).to_string());

    let mut body = String::new();
    if let Some(i) = html.find("<textarea") {
        if let Some(gt_rel) = html[i..].find('>') {
            let start = i + gt_rel + 1;
            if let Some(end_rel) = html[start..].find("</textarea>") {
                let raw = &html[start..start + end_rel];
                let decoded = html_unescape(raw).trim().to_string();
                if !decoded.contains("<script") {
                    body = decoded;
                }
            }
        }
    }

    let mut assets: Vec<Asset> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    if let Ok(re) = regex::Regex::new(r#"releases/download/([^/"'\s<>&]+)/([^"'\s<>&]+)"#) {
        for caps in re.captures_iter(html) {
            let tag_part = &caps[1];
            let name_raw = &caps[2];
            let name = percent_decode(name_raw);
            if name.is_empty() || !seen.insert(name.clone()) {
                continue;
            }
            let url = format!("https://gitee.com/{}/{}/releases/download/{}/{}", OWNER, REPO, tag_part, name_raw);
            assets.push(Asset { name, url, size: 0 });
        }
    }

    let mut name = format!("藏器 v{}", version);
    if let Some(i) = html.find("<title>") {
        let start = i + "<title>".len();
        if let Some(end_rel) = html[start..].find("</title>") {
            let t = html_unescape(&html[start..start + end_rel]);
            let head = t.split('·').next().unwrap_or("").trim();
            if !head.is_empty() {
                name = head.to_string();
            }
        }
    }

    Some(ReleaseInfo {
        version,
        tag: tag.clone(),
        name,
        body,
        html_url: release_tag_url(&tag),
        published_at: String::new(),
        assets,
        source: "Gitee Release 页面",
    })
}

fn html_release(agent: &ureq::Agent, tag_hint: Option<&str>) -> Result<ReleaseInfo, String> {
    let url = match tag_hint {
        Some(t) => release_tag_url(t),
        None => releases_latest_url(),
    };
    let resp = agent
        .get(&url)
        .set("Accept", "text/html,application/xhtml+xml")
        .set(
            "User-Agent",
            "Mozilla/5.0 (Linux; Android 14; Mobile) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Mobile Safari/537.36",
        )
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("HTTP {}", code),
            other => other.to_string(),
        })?;
    let final_url = resp.get_url().to_string();
    let html = resp.into_string().map_err(|e| e.to_string())?;
    release_from_html(&html, tag_hint, &final_url)
        .ok_or_else(|| "页面中未找到 Release 信息（仓库可能为私有，或该版本尚未发布 Release）".to_string())
}

/// 从 Release 正文里提炼「更新说明」：优先 `### 更新说明` 小节，否则整段正文。
pub fn release_notes_of(body: &str) -> String {
    let b = body.trim();
    if let Some(pos) = b.find("### 更新说明") {
        let rest = &b[pos + "### 更新说明".len()..];
        let end = rest
            .match_indices("\n## ")
            .chain(rest.match_indices("\n### "))
            .map(|(i, _)| i)
            .min()
            .unwrap_or(rest.len());
        let s = rest[..end].trim();
        if !s.is_empty() {
            return s.to_string();
        }
    }
    b.to_string()
}

/// 轻量 Markdown → 纯文本预览（去掉图片/HTML/标题符号/加粗标记）。
pub fn md_preview(md: &str) -> String {
    let md = md
        .replace("&#10;", "\n")
        .replace("&#x0a;", "\n")
        .replace("&#xA;", "\n")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"");
    let mut out: Vec<String> = Vec::new();
    let mut blank = 0usize;
    for line in md.lines() {
        let t = line.trim();
        if t.starts_with("![") || t.starts_with("[![") || t.starts_with("<img") || t.starts_with("<p align") {
            continue;
        }
        if t.starts_with("</") || t.starts_with("<div") || t.starts_with("<a ") {
            continue;
        }
        let clean = t.trim_start_matches('#').replace("**", "").replace("__", "").replace('`', "");
        if clean.trim().is_empty() || matches!(clean.trim(), "." | ":" | "-" | "·" | "•") {
            blank += 1;
            if blank <= 1 && !out.is_empty() {
                out.push(String::new());
            }
            continue;
        }
        blank = 0;
        out.push(clean);
        if out.len() > 200 {
            out.push("…（内容较长，完整内容请查看发布页）".into());
            break;
        }
    }
    out.join("\n")
}
