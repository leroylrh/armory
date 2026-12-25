//! 内嵌 Komi Store（GitHub 应用发现 / 安装）：
//! 搜索 GitHub 上带安装包的仓库 → 自动挑选 Windows 资产 → 走多线程 + 镜像加速下载并启动安装，
//! 安装记录保存在 %APPDATA%\SoftwareHub\komi.json。

use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const API: &str = "https://api.github.com";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Repo {
    pub full_name: String,
    pub name: String,
    pub description: String,
    pub html_url: String,
    pub stars: u64,
    pub language: String,
    pub topics: Vec<String>,
    pub pushed_at: String,
}

#[derive(Clone, Debug, Default)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Release {
    pub tag: String,
    pub name: String,
    pub published_at: String,
    pub html_url: String,
    pub body: String,
    pub assets: Vec<Asset>,
}

impl Release {
    pub fn display_ver(&self) -> String {
        let t = self.tag.trim();
        if t.is_empty() {
            self.name.clone()
        } else {
            t.to_string()
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct InstalledItem {
    #[serde(default)]
    pub full_name: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub asset: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub time: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct KomiFile {
    pub installed: Vec<InstalledItem>,
    /// 简介中文翻译缓存：full_name -> 译文
    pub translations: std::collections::HashMap<String, String>,
    /// 本地收藏的仓库（保存仓库信息快照，离线也能展示）
    pub favorites: Vec<Repo>,
    /// README 中文翻译缓存：full_name -> 译文（仅前若干字的预览译文）
    pub readme_translations: std::collections::HashMap<String, String>,
    /// Release 说明中文翻译缓存：`full_name@tag` -> 译文
    pub release_translations: std::collections::HashMap<String, String>,
}

/// 查询某仓库是否已被当前 GitHub 账号 Star（需令牌）：204 = 已 Star，404 = 未 Star
pub fn star_status(agent: &ureq::Agent, full_name: &str, token: &str) -> Result<bool, String> {
    if token.trim().is_empty() {
        return Err("需要 GitHub 令牌".into());
    }
    let url = format!("{}/user/starred/{}", API, full_name);
    match with_auth(agent.get(&url), token).call() {
        Ok(_) => Ok(true),
        Err(ureq::Error::Status(404, _)) => Ok(false),
        Err(ureq::Error::Status(401, _)) => Err("GitHub 令牌无效或已过期".into()),
        Err(ureq::Error::Status(c, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            Err(status_msg(c, &body))
        }
        Err(e) => Err(format!("网络请求失败: {}", e)),
    }
}

/// Star / 取消 Star 某仓库（PUT / DELETE /user/starred/{owner}/{repo}）
pub fn set_star(agent: &ureq::Agent, full_name: &str, token: &str, star: bool) -> Result<(), String> {
    if token.trim().is_empty() {
        return Err("需要先在设置里填写 GitHub 令牌".into());
    }
    let url = format!("{}/user/starred/{}", API, full_name);
    let req = if star {
        agent.put(&url)
    } else {
        agent.delete(&url)
    };
    let req = with_auth(req, token).set("Content-Length", "0");
    match req.call() {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(401, _)) => Err("GitHub 令牌无效或缺少权限（需带 Star 权限的令牌）".into()),
        Err(ureq::Error::Status(403, _)) => Err("令牌没有权限 Star 该仓库（需要 classic 令牌含 public_repo 权限）".into()),
        Err(ureq::Error::Status(404, _)) => Err("找不到该仓库".into()),
        Err(ureq::Error::Status(c, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            Err(status_msg(c, &body))
        }
        Err(e) => Err(format!("网络请求失败: {}", e)),
    }
}

/// 调用 MyMemory 免费翻译接口把英文简介译成简体中文（已含中文则直接返回）
pub fn translate(agent: &ureq::Agent, text: &str) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("没有可翻译的简介".into());
    }
    if t.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
        return Ok(t.to_string());
    }
    let clipped: String = t.chars().take(480).collect();
    let url = format!(
        "https://api.mymemory.translated.net/get?q={}&langpair=en|zh-CN",
        urlenc(&clipped)
    );
    let resp = match agent.get(&url).call() {
        Ok(r) => r,
        Err(e) => return Err(format!("翻译服务连接失败: {}", e)),
    };
    let body = resp.into_string().map_err(|e| format!("读取翻译结果失败: {}", e))?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| format!("翻译结果解析失败: {}", e))?;
    let status = v.get("responseStatus").and_then(|x| x.as_i64()).unwrap_or(0);
    let out = v
        .get("responseData")
        .and_then(|d| d.get("translatedText"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if status != 200 && status != 0 {
        let detail = v.get("responseDetails").and_then(|x| x.as_str()).unwrap_or("").to_string();
        return Err(format!("翻译服务返回 {}：{}", status, detail));
    }
    if out.is_empty() || out.to_uppercase().contains("MYMEMORY WARNING") {
        return Err("翻译服务额度已用尽或返回为空，请稍后再试".into());
    }
    Ok(out)
}

/// 把 README 分段翻译为中文：按行聚合为 ≤420 字的小段依次调用 MyMemory，最多翻译前 2400 字
pub fn translate_readme(agent: &ureq::Agent, text: &str) -> Result<String, String> {
    translate_md(agent, text, "README", 2400)
}

/// 把 Release 说明分段翻译为中文（与 README 同一套分段逻辑，最多前 2400 字）
pub fn translate_release(agent: &ureq::Agent, text: &str) -> Result<String, String> {
    translate_md(agent, text, "RELEASE", 2400)
}

fn translate_md(agent: &ureq::Agent, text: &str, kind: &str, max_chars: usize) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err(format!("没有可翻译的 {}", kind));
    }
    if t.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
        return Ok(t.to_string());
    }
    const CHUNK: usize = 420;
    let max_chars = max_chars;
    let mut out = String::new();
    let mut buf = String::new();
    let mut used = 0usize;
    let mut truncated = false;
    let flush = |buf: &mut String, out: &mut String| -> Result<(), String> {
        if buf.trim().is_empty() {
            buf.clear();
            return Ok(());
        }
        let tr = translate(agent, buf)?;
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(tr.trim());
        buf.clear();
        Ok(())
    };
    for line in t.lines() {
        let line = line.trim_end();
        let lc = line.chars().count();
        if used + lc > max_chars {
            truncated = true;
            break;
        }
        if buf.chars().count() + lc + 1 > CHUNK && !buf.trim().is_empty() {
            flush(&mut buf, &mut out)?;
        }
        if !buf.is_empty() {
            buf.push('\n');
        }
        buf.push_str(line);
        used += lc + 1;
    }
    flush(&mut buf, &mut out)?;
    if truncated {
        out.push_str(&format!(
            "\n…（{} 较长，仅翻译了前 {} 字，完整内容请查看原文或 GitHub）",
            kind, max_chars
        ));
    }
    Ok(out)
}

pub fn load() -> KomiFile {
    let p = crate::util::appdata_dir().join("komi.json");
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(f: &KomiFile) {
    let p = crate::util::appdata_dir().join("komi.json");
    if let Ok(s) = serde_json::to_string_pretty(f) {
        let _ = std::fs::write(p, s);
    }
}

pub fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(20))
        .user_agent("SoftwareHub/1.4 (Windows)")
        .build()
}

fn urlenc(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{:02X}", other)),
        }
    }
    out
}

fn status_msg(code: u16, body: &str) -> String {
    if code == 403 || code == 429 {
        if body.to_lowercase().contains("rate limit") {
            format!(
                "GitHub API 限流（匿名 60 次/小时、搜索 10 次/分钟）——稍后重试，或在「设置 → 项目与更新 → 高级」里填写 GitHub 令牌（HTTP {}）",
                code
            )
        } else {
            "GitHub API 拒绝访问（403），可能触发了限流".into()
        }
    } else if code == 404 {
        "GitHub 上找不到该资源（仓库可能没有发布 Release）".into()
    } else {
        format!("GitHub API 返回 HTTP {}", code)
    }
}

fn call_json(req: ureq::Request) -> Result<serde_json::Value, String> {
    match req.call() {
        Ok(resp) => {
            let body = resp.into_string().map_err(|e| format!("读取响应失败: {}", e))?;
            serde_json::from_str(&body).map_err(|e| format!("解析 JSON 失败: {}", e))
        }
        Err(ureq::Error::Status(code, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            Err(status_msg(code, &body))
        }
        Err(e) => Err(format!("网络请求失败: {}", e)),
    }
}

fn with_auth(req: ureq::Request, token: &str) -> ureq::Request {
    let r = req
        .set("Accept", "application/vnd.github+json")
        .set("X-GitHub-Api-Version", "2022-11-28");
    let t = token.trim();
    if t.is_empty() {
        r
    } else {
        r.set("Authorization", &format!("Bearer {}", t))
    }
}

#[derive(Deserialize)]
struct RawRepo {
    full_name: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    html_url: String,
    #[serde(default)]
    stargazers_count: u64,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    topics: Vec<String>,
    #[serde(default)]
    pushed_at: String,
}

/// API 匿名限流时的兜底：内置常用 Windows 开源软件仓库（stars=0 表示"内置推荐"）
pub fn fallback_repos(query: &str) -> Vec<Repo> {
    let raw: &[(&str, &str, &str, &str)] = &[
        ("microsoft/PowerToys", "PowerToys", "微软官方系统增强工具箱：窗口管理、命令面板、取色器、批量重命名等", "C#"),
        ("microsoft/terminal", "terminal", "Windows 终端（Windows Terminal）：多标签、GPU 加速的命令行终端", "C++"),
        ("files-community/Files", "Files", "现代文件管理器，多标签、双栏、云盘集成", "C#"),
        ("localsend/localsend", "localsend", "跨平台局域网文件互传（AirDrop 替代）", "Dart"),
        ("rustdesk/rustdesk", "rustdesk", "开源远程桌面，可自建中继服务器", "Rust"),
        ("pbatard/rufus", "rufus", "轻量 USB 启动盘制作工具（Windows / Linux 镜像）", "C"),
        ("ShareX/ShareX", "ShareX", "截图、录屏、上传与自动化工作流工具", "C#"),
        ("notepad-plus-plus/notepad-plus-plus", "notepad-plus-plus", "Notepad++ 文本编辑器", "C++"),
        ("obsproject/obs-studio", "obs-studio", "OBS Studio 直播与录屏软件", "C++"),
        ("bitwarden/clients", "clients", "Bitwarden 密码管理器（桌面端）", "TypeScript"),
        ("clash-verge-rev/clash-verge-rev", "clash-verge-rev", "基于 Tauri 的现代代理客户端", "Rust"),
        ("2dust/v2rayN", "v2rayN", "Windows 代理客户端（v2ray / xray / sing-box 内核）", "C#"),
        ("dbeaver/dbeaver", "dbeaver", "通用数据库管理工具（MySQL / PostgreSQL / SQLite 等）", "Java"),
        ("git/git", "git", "Git for Windows 官方仓库", "C"),
        ("ventoy/Ventoy", "Ventoy", "多启动 U 盘工具，镜像直接拷贝即可启动", "C"),
        ("Greenshot/greenshot", "greenshot", "轻量截图与标注工具", "C#"),
        ("hluk/CopyQ", "CopyQ", "带历史与脚本的剪贴板管理器", "C++"),
        ("AutoHotkey/AutoHotkey", "AutoHotkey", "Windows 自动化脚本工具", "C++"),
        ("alacritty/alacritty", "alacritty", "GPU 加速的跨平台终端", "Rust"),
        ("microsoft/PowerToys", "PowerToys", "微软官方系统增强工具箱", "C#"),
        ("sumatrapdfreader/sumatrapdf", "sumatrapdf", "轻量快速的 PDF / 电子书阅读器", "C++"),
        ("Codeusa/Borderless-Gaming", "Borderless-Gaming", "无边框窗口化游戏工具（游戏开发者常用）", "C#"),
        ("handbrake/HandBrake", "HandBrake", "开源视频转码工具", "C"),
        ("blender/blender", "blender", "开源 3D 创作套件（建模 / 渲染 / 动画）", "C++"),
        ("Klocman/Bulk-Crap-Uninstaller", "Bulk-Crap-Uninstaller", "批量卸载 / 清理残留的卸载工具", "C#"),
    ];
    let q = query.to_lowercase();
    let words: Vec<&str> = q
        .split_whitespace()
        .filter(|w| !w.contains(':') && !w.contains('>') && *w != "stars")
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (full, name, desc, lang) in raw {
        if !seen.insert(full.to_lowercase()) {
            continue;
        }
        let hay = format!("{} {} {}", full, desc, lang).to_lowercase();
        if words.iter().any(|w| !hay.contains(w)) && !words.is_empty() {
            continue;
        }
        out.push(Repo {
            full_name: full.to_string(),
            name: name.to_string(),
            description: desc.to_string(),
            html_url: format!("https://github.com/{}", full),
            stars: 0,
            language: lang.to_string(),
            topics: Vec::new(),
            pushed_at: String::new(),
        });
    }
    if out.is_empty() {
        // 关键词没命中时回退到全部推荐
        if q.is_empty() {
            return Vec::new();
        }
        return fallback_repos("");
    }
    out
}

fn is_rate_limited(e: &str) -> bool {
    e.contains("限流") || e.contains("403") || e.contains("429") || e.contains("拒绝访问")
}

/// 搜索仓库（分页）：返回 (当前页仓库, 是否还有下一页)；API 限流时回退到内置推荐（仅第 1 页）
pub fn search_page(agent: &ureq::Agent, q: &str, token: &str, sort: &str, page: usize) -> Result<(Vec<Repo>, bool), String> {
    let page = page.max(1);
    let url = format!(
        "{}/search/repositories?q={}&sort={}&order=desc&per_page=24&page={}",
        API,
        urlenc(q),
        sort,
        page
    );
    let v = match call_json(with_auth(agent.get(&url), token)) {
        Ok(v) => v,
        Err(e) if is_rate_limited(&e) => {
            if page == 1 {
                let fb = fallback_repos(q);
                if !fb.is_empty() {
                    return Ok((fb, false));
                }
            }
            return Err(e);
        }
        Err(e) => return Err(e),
    };
    let total = v.get("total_count").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
    let items = v.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for it in items {
        let raw: RawRepo = match serde_json::from_value(it) {
            Ok(r) => r,
            Err(_) => continue,
        };
        out.push(Repo {
            full_name: raw.full_name,
            name: raw.name,
            description: raw.description.unwrap_or_default().replace('\n', " "),
            html_url: raw.html_url,
            stars: raw.stargazers_count,
            language: raw.language.unwrap_or_default(),
            topics: raw.topics,
            pushed_at: raw.pushed_at,
        });
    }
    if out.is_empty() {
        if page > 1 {
            return Ok((Vec::new(), false));
        }
        return Err("没有搜到仓库，换个关键词或切换标签试试".into());
    }
    let has_more = page * 24 < total.min(960);
    Ok((out, has_more))
}

/// 搜索仓库：q 已包含筛选条件（stars / topic / archived:false 等）；API 限流时回退到内置推荐
pub fn search(agent: &ureq::Agent, q: &str, token: &str, sort: &str) -> Result<Vec<Repo>, String> {
    search_page(agent, q, token, sort, 1).map(|x| x.0)
}

/// 获取仓库的历史 Release 列表（最新在前，最多 `limit` 条）
pub fn releases(agent: &ureq::Agent, full_name: &str, token: &str, limit: usize) -> Result<Vec<Release>, String> {
    let url = format!("{}/repos/{}/releases?per_page={}", API, full_name, limit.clamp(1, 30));
    match call_json(with_auth(agent.get(&url), token)) {
        Ok(v) => {
            let mut out: Vec<Release> = v
                .as_array()
                .map(|a| a.iter().map(parse_release).collect())
                .unwrap_or_default();
            out.retain(|r| !r.tag.is_empty() || !r.assets.is_empty());
            if out.is_empty() {
                return Err("该仓库还没有发布任何 Release".into());
            }
            Ok(out)
        }
        Err(e) if e.contains("找不到") => {
            let rel = latest_release(agent, full_name, token)?;
            Ok(vec![rel])
        }
        Err(e) if is_rate_limited(&e) => match latest_release_html(agent, full_name) {
            Ok(rel) => Ok(vec![rel]),
            Err(h) => Err(format!("{}；网页版兜底也失败：{}", e, h)),
        },
        Err(e) => Err(e),
    }
}

/// 读取仓库 README 原文（Markdown）；优先 GitHub API raw，失败时回退 raw.githubusercontent.com
pub fn fetch_readme(agent: &ureq::Agent, full_name: &str, token: &str) -> Result<String, String> {
    let url = format!("{}/repos/{}/readme", API, full_name);
    let mut req = with_auth(agent.get(&url), token).set("Accept", "application/vnd.github.raw");
    if token.trim().is_empty() {
        req = req.set("Accept", "application/vnd.github.raw");
    }
    if let Ok(resp) = req.call() {
        if let Ok(txt) = resp.into_string() {
            if !txt.trim().is_empty() && !txt.trim_start().starts_with('{') {
                return Ok(txt);
            }
        }
    }
    for name in ["HEAD/README.md", "HEAD/readme.md", "master/README.md"] {
        let raw = format!("https://raw.githubusercontent.com/{}/{}", full_name, name);
        if let Ok(resp) = agent.get(&raw).call() {
            if let Ok(txt) = resp.into_string() {
                if !txt.trim().is_empty() {
                    return Ok(txt);
                }
            }
        }
    }
    Err("该仓库没有可读取的 README".into())
}

fn parse_release(v: &serde_json::Value) -> Release {
    let tag = v.get("tag_name").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let published_at = v.get("published_at").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let html_url = v.get("html_url").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let body = v.get("body").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let mut assets = Vec::new();
    for a in v.get("assets").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
        let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let url = a.get("browser_download_url").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let size = a.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
        if !name.is_empty() && !url.is_empty() {
            assets.push(Asset { name, url, size });
        }
    }
    Release { tag, name, published_at, html_url, body, assets }
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// 不走 API 的兜底：抓取 github.com 的 Release 页面与 expanded_assets 片段解析资产列表
pub fn latest_release_html(agent: &ureq::Agent, full_name: &str) -> Result<Release, String> {
    let browser = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(20))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Safari/537.36")
        .build();
    let url = format!("https://github.com/{}/releases/latest", full_name);
    let resp = match browser.get(&url).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(404, _)) => return Err("该仓库还没有发布任何 Release".into()),
        Err(e) => return Err(format!("读取 GitHub Release 页面失败: {}", e)),
    };
    let final_url = resp.get_url().to_string();
    let page = resp.into_string().unwrap_or_default();
    let mut tag = final_url
        .split("/releases/tag/")
        .nth(1)
        .map(|s| s.split('?').next().unwrap_or(s).to_string())
        .unwrap_or_default();
    if tag.is_empty() {
        if let Ok(re) = regex::Regex::new(r#"/releases/tag/([^"?#]+)"#) {
            if let Some(c) = re.captures(&page) {
                tag = c.get(1).map(|m| m.as_str().to_string()).unwrap_or_default();
            }
        }
    }
    if tag.is_empty() {
        return Err("未能从页面解析出 Release 版本号（仓库可能没有正式 Release）".into());
    }
    let mut asset_paths: Vec<String> = Vec::new();
    let re_rel = regex::Regex::new(r#"/[^"\s]+/releases/download/[^"\s<>]+"#).unwrap();
    let collect = |html: &str, out: &mut Vec<String>| {
        for m in re_rel.find_iter(html) {
            let p = m.as_str().trim_end_matches(|c| c == '"' || c == '\'').to_string();
            if !out.contains(&p) {
                out.push(p);
            }
        }
    };
    if let Ok(exp) = browser
        .get(&format!("https://github.com/{}/releases/expanded_assets/{}", full_name, tag))
        .call()
    {
        if let Ok(h) = exp.into_string() {
            collect(&h, &mut asset_paths);
        }
    }
    if asset_paths.is_empty() {
        collect(&page, &mut asset_paths);
    }
    let mut assets = Vec::new();
    for p in asset_paths {
        let name = p.rsplit('/').next().map(pct_decode).unwrap_or_default();
        if name.is_empty() || name == "latest" {
            continue;
        }
        assets.push(Asset {
            name,
            url: format!("https://github.com{}", p.split('?').next().unwrap_or(&p)),
            size: 0,
        });
    }
    let rel = Release {
        tag: tag.clone(),
        name: tag.clone(),
        published_at: String::new(),
        html_url: format!("https://github.com/{}/releases/tag/{}", full_name, tag),
        body: String::new(),
        assets,
    };
    if rel.assets.is_empty() {
        return Err("该 Release 里没有可下载附件".into());
    }
    Ok(rel)
}

/// 最新 Release；/releases/latest 404 时回退到 /releases?per_page=1；API 限流时抓取网页版
pub fn latest_release(agent: &ureq::Agent, full_name: &str, token: &str) -> Result<Release, String> {
    let url = format!("{}/repos/{}/releases/latest", API, full_name);
    match call_json(with_auth(agent.get(&url), token)) {
        Ok(v) => {
            let rel = parse_release(&v);
            if rel.tag.is_empty() && rel.assets.is_empty() {
                return Err("该仓库的最新 Release 为空".into());
            }
            Ok(rel)
        }
        Err(e) if e.contains("找不到") => {
            let url2 = format!("{}/repos/{}/releases?per_page=1", API, full_name);
            let arr = call_json(with_auth(agent.get(&url2), token))?;
            match arr.as_array().and_then(|a| a.first()) {
                Some(v) => Ok(parse_release(v)),
                None => Err("该仓库还没有发布任何 Release".into()),
            }
        }
        Err(e) if is_rate_limited(&e) => match latest_release_html(agent, full_name) {
            Ok(rel) => Ok(rel),
            Err(h) => Err(format!("{}；网页版兜底也失败：{}", e, h)),
        },
        Err(e) => Err(e),
    }
}

/// 从 Release 资产里挑最合适的 Windows 安装包（.msi > .exe > .zip），返回下标
pub fn pick_asset(assets: &[Asset]) -> Option<usize> {
    let mut best: Option<(i32, usize)> = None;
    for (i, a) in assets.iter().enumerate() {
        let n = a.name.to_lowercase();
        if n.ends_with(".sha256")
            || n.ends_with(".sha512")
            || n.ends_with(".sig")
            || n.ends_with(".asc")
            || n.ends_with(".txt")
            || n.ends_with(".blockmap")
            || n.ends_with(".yml")
            || n.ends_with(".yaml")
            || n.ends_with(".json")
            || n.ends_with(".md5")
        {
            continue;
        }
        let bad = [
            "arm64", "aarch64", "armv7", "armhf", "linux", "darwin", "macos", "mac-", "osx", "apk", "aab", "deb", "rpm",
            "appimage", "freebsd", "android", "ios", "bsd", "source", "sourcecode",
        ];
        if bad.iter().any(|b| n.contains(b)) {
            continue;
        }
        let mut score = 0i32;
        if n.ends_with(".msi") {
            score += 7;
        } else if n.ends_with(".exe") {
            score += 6;
        } else if n.ends_with(".zip") {
            score += 2;
        } else if n.ends_with(".7z") {
            score += 1;
        } else {
            continue;
        }
        if n.contains("win") {
            score += 5;
        }
        if n.contains("x64") || n.contains("x86_64") || n.contains("amd64") {
            score += 4;
        }
        if n.contains("setup") || n.contains("install") {
            score += 2;
        }
        if n.contains("portable") {
            score += 1;
        }
        if n.contains("x86") && !n.contains("x86_64") {
            score -= 1;
        }
        if n.contains("symbols") || n.contains("debug") || n.contains("cli") {
            score -= 5;
        }
        match best {
            Some((bs, _)) if bs >= score => {}
            _ => best = Some((score, i)),
        }
    }
    best.map(|b| b.1)
}

/// 当前运行平台（详情页下载默认选中）
pub fn current_platform() -> &'static str {
    if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "Linux"
    }
}

/// 资产所属平台（按文件名判断）：Windows / macOS / Linux / 源码 / 其他
pub fn asset_platform(name: &str) -> &'static str {
    let n = name.to_lowercase();
    let is_src = n.starts_with("source code")
        || n.contains("sourcecode")
        || n.contains("source-code")
        || n.contains("source_code")
        || (n.ends_with(".zip") && n.contains("source"))
        || (n.ends_with(".tar.gz") && n.contains("source"));
    if is_src {
        return "源码";
    }
    let mac = n.ends_with(".dmg")
        || n.ends_with(".pkg")
        || n.contains("darwin")
        || n.contains("macos")
        || n.contains("osx")
        || n.contains("-mac")
        || n.contains("mac-")
        || n.contains("mac_")
        || n.contains("universal");
    if mac {
        return "macOS";
    }
    let win = n.ends_with(".msi")
        || n.ends_with(".msix")
        || n.ends_with(".msixbundle")
        || n.ends_with(".exe")
        || n.contains("windows")
        || n.contains("win64")
        || n.contains("win32")
        || n.contains("-win")
        || n.contains("win-")
        || n.contains("win_");
    if win {
        return "Windows";
    }
    let linux = n.ends_with(".deb")
        || n.ends_with(".rpm")
        || n.ends_with(".appimage")
        || n.ends_with(".snap")
        || n.ends_with(".flatpak")
        || n.contains("linux");
    if linux {
        return "Linux";
    }
    if n.ends_with(".apk") || n.ends_with(".aab") || n.contains("android") {
        return "其他";
    }
    "其他"
}

/// 签名/校验类附属文件（不展示为可下载资产）
pub fn is_aux_asset(name: &str) -> bool {
    let n = name.to_lowercase();
    n.ends_with(".sha256")
        || n.ends_with(".sha512")
        || n.ends_with(".sig")
        || n.ends_with(".asc")
        || n.ends_with(".txt")
        || n.ends_with(".blockmap")
        || n.ends_with(".yml")
        || n.ends_with(".yaml")
        || n.ends_with(".json")
        || n.ends_with(".md5")
}

/// 某个平台内推荐的资产下标：Windows 用全局 pick_asset；其他平台取第一个有效资产
pub fn recommend_in(assets: &[Asset], platform: &str) -> Option<usize> {
    if platform == "Windows" {
        return pick_asset(assets);
    }
    assets
        .iter()
        .position(|a| !is_aux_asset(&a.name) && asset_platform(&a.name) == platform)
}

pub fn fmt_stars(n: u64) -> String {
    if n >= 10000 {
        format!("{:.1}w", n as f64 / 10000.0)
    } else if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.0)
    } else {
        n.to_string()
    }
}