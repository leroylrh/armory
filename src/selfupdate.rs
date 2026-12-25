//! 项目仓库 / Gitee Release 检查更新
//!
//! 检查顺序：
//!   1. Gitee v5 API `releases/latest`（公开仓库匿名即可；私有仓库或触发限流时需在设置里填「私人令牌」）
//!   2. Gitee v5 API `tags`（有打得最新标签但未发布 Release 时给出新版本提示）
//!   3. `git ls-remote --tags`（复用本机 git 凭据管理器里已有的 Gitee 登录态，私有仓库免配置）
//!
//! 只负责「查」；下载交给任务队列里的 `Payload::UrlDownload`（多线程分块下载器）。

use crate::download;
use crate::util::CREATE_NO_WINDOW;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

pub const REPO_URL: &str = "https://gitee.com/luoronghui/soft-manager";
pub const OWNER: &str = "luoronghui";
pub const REPO: &str = "soft-manager";
const API_BASE: &str = "https://gitee.com/api/v5";
const GIT_URL: &str = "https://gitee.com/luoronghui/soft-manager.git";

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct ReleaseInfo {
    /// 原始标签，如 `v1.2.0`
    pub tag: String,
    /// 规整后的版本号，如 `1.2.0`
    pub version: String,
    pub name: String,
    pub body: String,
    pub html_url: String,
    pub published_at: String,
    pub assets: Vec<Asset>,
    /// 数据来源说明：`Gitee Release API` / `Gitee API 标签` / `git 标签`（本机凭据）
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

/// 解析版本号：`v1.2.0` / `1.2` / `1.2.0-beta` → (1, 2, 0)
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

/// 远端版本是否比当前版本新
pub fn is_newer(remote: &str, current: &str) -> bool {
    match (parse_ver(remote), parse_ver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

/// 从 Release 资产里挑最合适的安装包：优先 Inno Setup 安装向导（Setup exe，可自选安装目录、快捷方式、开机自启动、立即打开），
/// 其次其它 exe，最后才回退 MSI；跳过压缩包/校验文件
pub fn pick_asset(assets: &[Asset]) -> Option<&Asset> {
    fn score(n: &str) -> i32 {
        let l = n.to_lowercase();
        let mut s = 0;
        if l.ends_with(".exe") {
            s += 5;
            if l.contains("setup") || l.contains("install") {
                s += 8;
            }
        } else if l.ends_with(".msi") {
            s += 1;
        } else {
            s -= 10;
        }
        if l.contains("x64") || l.contains("amd64") || l.contains("win") {
            s += 1;
        }
        s
    }
    assets.iter().max_by_key(|a| score(&a.name))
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
    let version = parse_ver(&tag).map(|(a, b, c)| format!("{}.{}.{}", a, b, c)).unwrap_or_else(|| tag.trim_start_matches(['v', 'V']).to_string());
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

/// 用 `git ls-remote --tags` 取最新标签（走本机 git 凭据，私有仓库免配置）
fn git_latest_tag() -> Result<Option<String>, String> {
    let out = Command::new("git")
        .args(["ls-remote", "--tags", "--refs", GIT_URL])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("无法运行 git: {}", e))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { format!("git 退出码 {:?}", out.status.code()) } else { err });
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut best: Option<((u64, u64, u64), String)> = None;
    for line in text.lines() {
        let Some(tag) = line.split_whitespace().nth(1).and_then(|r| r.strip_prefix("refs/tags/")) else {
            continue;
        };
        if let Some(v) = parse_ver(tag) {
            if best.as_ref().map(|b| v > b.0).unwrap_or(true) {
                best = Some((v, tag.to_string()));
            }
        }
    }
    Ok(best.map(|b| b.1))
}

/// 查询 Gitee 最新版本。`token` 为空则尝试匿名访问（公开仓库可用）。
pub fn check_latest(token: &str) -> Result<ReleaseInfo, String> {
    let token = token.trim();
    let agent = download::new_agent();
    let mut notes: Vec<String> = Vec::new();

    // 1) Release API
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

    // 2) Tags API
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
                return Ok(tag_only_release(tag, format!("{}.{}.{}", a, b, c), "Gitee API 标签"));
            }
        }
    }

    // 3) git 标签兜底
    match git_latest_tag() {
        Ok(Some(tag)) => {
            let ver = parse_ver(&tag).map(|(a, b, c)| format!("{}.{}.{}", a, b, c)).unwrap_or_else(|| tag.clone());
            return Ok(tag_only_release(tag, ver, "git 标签（本机凭据）"));
        }
        Ok(None) => notes.push("git 标签：远端暂无版本标签".into()),
        Err(e) => notes.push(format!("git 标签: {}", e)),
    }

    // 仓库公开但确实什么都没发布过：给出中性提示，而不是报错
    let nothing_published = notes.iter().any(|n| n.contains("尚无 Release")) && notes.iter().any(|n| n.contains("暂无版本标签"));
    if nothing_published {
        return Err("Gitee 仓库尚无 Release 或版本标签".into());
    }
    Err(notes.join("；"))
}

fn tag_only_release(tag: String, version: String, source: &'static str) -> ReleaseInfo {
    let html_url = release_tag_url(&tag);
    ReleaseInfo {
        name: format!("v{}", version),
        body: String::new(),
        html_url,
        published_at: String::new(),
        assets: Vec::new(),
        source,
        tag,
        version,
    }
}