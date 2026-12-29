//! Android 本机已安装应用清单（PackageManager 扫描结果 + 主页 / GitHub 链接 + 跨端同步数据）。
//!
//! 与桌面端 `custom.json` 中的自动发现条目对应，但 Android 端单独存放在
//! `android_apps.json`，同步时使用 `app:android:<package>` / `ignore:android:<id>` 命名空间，
//! 与 Windows 端的 `app:<id>` / `ignore:<id>` 互相隔离、互不覆盖。
//!
//! 链接自动发现分两步：
//! 1. 扫描时读取应用 / Activity 的 manifest meta-data，离线筛出官网与 GitHub 仓库；
//! 2. 仍未找到的，由后台线程调用 GitHub API：先按 `com.github.owner.repo` 包名校验仓库，
//!    再按应用名保守搜索（仓库名与软件名一致，或仓库 owner / 仓库段能与包名对应，且 star 数达标）。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn is_false(b: &bool) -> bool {
    !*b
}

/// 应用清单 meta-data 里的一条 http/https 链接候选
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetaLink {
    #[serde(default)]
    pub k: String,
    #[serde(default)]
    pub v: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscoveredApp {
    pub package: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub system: bool,
    #[serde(default)]
    pub updated_ms: i64,
    /// 清单 meta-data 中的 http/https 链接候选（离线解析主页 / GitHub）
    #[serde(default)]
    pub meta: Vec<MetaLink>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AndroidApp {
    pub package: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub system: bool,
    /// 本机扫描时间戳（仅本地使用，不参与同步）
    #[serde(default)]
    pub updated_ms: i64,
    /// 主页链接（为空时使用应用商店页面）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub homepage: String,
    /// GitHub 仓库链接（为空时打开 GitHub 搜索）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub github: String,
    /// 当前设备是否已安装（仅本地使用，不参与同步）
    #[serde(default, skip_serializing_if = "is_false")]
    pub installed: bool,
    /// 通过同步 / 导入带来的条目：本机扫描不到也保留
    #[serde(default, skip_serializing_if = "is_false")]
    pub synced: bool,
    /// 自动发现流程是否已经检查过（仅本地，不参与同步）
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_checked: bool,
    /// 用户手动保存过链接（仅本地，不参与同步）：不再自动覆盖
    #[serde(default, skip_serializing_if = "is_false")]
    pub manual_links: bool,
    /// 上次自动写入的主页 / GitHub（仅本地）：用于区分用户后来手动改过的内容
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub auto_homepage: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub auto_github: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AndroidAppsFile {
    pub entries: Vec<AndroidApp>,
    pub ignored: Vec<String>,
}

pub fn file_path() -> PathBuf {
    crate::util::appdata_dir().join("android_apps.json")
}

pub fn load() -> AndroidAppsFile {
    let p = file_path();
    match std::fs::read_to_string(&p) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        Err(_) => AndroidAppsFile::default(),
    }
}

pub fn save(f: &AndroidAppsFile) {
    let _ = std::fs::create_dir_all(crate::util::appdata_dir());
    let p = file_path();
    let tmp = p.with_extension("json.tmp");
    if let Ok(s) = serde_json::to_string_pretty(f) {
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

/// 解析 Java 侧 PackageManager 返回的 JSON 数组
pub fn parse_discovered(json: &str) -> Vec<DiscoveredApp> {
    serde_json::from_str::<Vec<DiscoveredApp>>(json).unwrap_or_default()
}

/// 默认主页：非系统应用指向应用商店页面，系统应用为空
pub fn default_homepage(package: &str, system: bool) -> String {
    if system || package.trim().is_empty() {
        String::new()
    } else {
        format!("https://play.google.com/store/apps/details?id={}", package.trim())
    }
}

/// 条目是否已有真实主页（非空且不是占位商店地址）
pub fn has_real_homepage(e: &AndroidApp) -> bool {
    let h = e.homepage.trim();
    !h.is_empty() && h != default_homepage(&e.package, e.system)
}

/// 合并一次本机扫描结果：
/// - 扫描到的应用更新名称 / 版本 / 安装状态，保留用户填写的主页 / GitHub 链接；
/// - 用清单 meta-data 里的链接候选离线补全主页 / GitHub（不覆盖用户手动内容）；
/// - 没扫描到的非同步条目移除（触发同步删除）；同步带来的条目保留为「未安装」。
pub fn merge_scan(discovered: &[DiscoveredApp], prev: AndroidAppsFile) -> AndroidAppsFile {
    let mut out = AndroidAppsFile::default();
    out.ignored = prev.ignored.clone();
    let mut entries = prev.entries;
    for d in discovered {
        let pkg = d.package.trim();
        if pkg.is_empty() {
            continue;
        }
        if let Some(e) = entries.iter_mut().find(|e| e.package == pkg) {
            e.name = d.name.clone();
            e.version = d.version.clone();
            e.system = d.system;
            e.updated_ms = d.updated_ms;
            e.installed = true;
            if e.homepage.trim().is_empty() && !e.system {
                e.homepage = default_homepage(pkg, false);
            }
        } else {
            entries.push(AndroidApp {
                package: pkg.to_string(),
                name: d.name.clone(),
                version: d.version.clone(),
                system: d.system,
                updated_ms: d.updated_ms,
                homepage: default_homepage(pkg, d.system),
                github: String::new(),
                installed: true,
                synced: false,
                auto_checked: false,
                manual_links: false,
                auto_homepage: String::new(),
                auto_github: String::new(),
            });
        }
    }
    // 清单 meta-data 的链接候选：离线补全一轮（用户手动改过的条目不动）
    for d in discovered {
        let pkg = d.package.trim();
        if pkg.is_empty() || d.meta.is_empty() {
            continue;
        }
        if let Some(e) = entries.iter_mut().find(|e| e.package == pkg) {
            if e.system || e.manual_links {
                continue;
            }
            let guess = links_from_meta(&d.meta);
            if !guess.is_empty() {
                apply_auto_guess(e, &guess);
            }
        }
    }
    let seen = |pkg: &str| discovered.iter().any(|d| d.package.trim() == pkg);
    entries.retain(|e| {
        if seen(&e.package) {
            return true;
        }
        if e.synced {
            true
        } else {
            false
        }
    });
    for e in entries.iter_mut() {
        if !seen(&e.package) {
            e.installed = false;
        }
    }
    entries.sort_by(|a, b| {
        b.installed
            .cmp(&a.installed)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out.entries = entries;
    out
}

/// 保存用户编辑的主页 / GitHub 链接（标记为手动内容，后续自动发现不再覆盖）
pub fn set_links(package: &str, homepage: &str, github: &str) -> bool {
    let mut f = load();
    if let Some(e) = f.entries.iter_mut().find(|e| e.package == package) {
        e.homepage = homepage.trim().to_string();
        e.github = github.trim().to_string();
        e.manual_links = true;
        save(&f);
        true
    } else {
        false
    }
}

/// 供同步使用的归一化副本：去掉仅属于本机 / 本版本设备的字段，保证各设备内容哈希稳定
pub fn sync_norm(e: &AndroidApp) -> AndroidApp {
    AndroidApp {
        package: e.package.clone(),
        name: e.name.clone(),
        version: String::new(),
        system: e.system,
        updated_ms: 0,
        homepage: e.homepage.clone(),
        github: e.github.clone(),
        installed: false,
        synced: false,
        auto_checked: false,
        manual_links: false,
        auto_homepage: String::new(),
        auto_github: String::new(),
    }
}

/// 把远端同步来的条目合并进本地文件（保留本地安装状态与版本）
pub fn apply_remote(e: &AndroidApp) {
    let mut f = load();
    if let Some(old) = f.entries.iter_mut().find(|x| x.package == e.package) {
        old.name = e.name.clone();
        old.system = e.system;
        // 本地手动编辑过链接时不覆盖；远端没有真实链接时也不覆盖本地已有的真实链接
        if !old.manual_links {
            let remote_home_real = !e.homepage.trim().is_empty()
                && e.homepage.trim() != default_homepage(&e.package, e.system);
            if remote_home_real || !has_real_homepage(old) {
                if !e.homepage.trim().is_empty() {
                    old.homepage = e.homepage.clone();
                }
            }
            if !e.github.trim().is_empty() || old.github.trim().is_empty() {
                old.github = e.github.clone();
            }
        }
        old.synced = true;
    } else {
        let mut n = e.clone();
        n.installed = false;
        n.version.clear();
        n.updated_ms = 0;
        n.synced = true;
        n.auto_checked = false;
        n.manual_links = false;
        n.auto_homepage.clear();
        n.auto_github.clear();
        f.entries.push(n);
    }
    save(&f);
}

/// 应用远端删除：只移除同步标记的条目（本机已安装的保留，避免误删本机发现记录）
pub fn apply_remote_delete(package: &str) {
    let mut f = load();
    let before = f.entries.len();
    f.entries.retain(|e| !(e.package == package && e.synced && !e.installed));
    if f.entries.len() != before {
        save(&f);
    }
}

// ---------------------------------------------------------------------------
// 链接自动发现（一）：manifest meta-data 离线解析
// ---------------------------------------------------------------------------

/// 自动发现得到的链接（空串表示没找到）
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkGuess {
    pub homepage: String,
    pub github: String,
}

impl LinkGuess {
    pub fn is_empty(&self) -> bool {
        self.homepage.is_empty() && self.github.is_empty()
    }
}

pub fn is_http_url(s: &str) -> bool {
    let l = s.trim().to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://")
}

fn host_matches(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{}", domain))
}

fn url_host(url: &str) -> Option<String> {
    let rest = url.trim().split_once("://")?.1;
    let hostport = rest.split(['/', '?', '#']).next()?;
    if hostport.is_empty() || hostport.contains('@') {
        return None;
    }
    let host = hostport
        .split(':')
        .next()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let host = host.trim_start_matches("www.").to_string();
    if host.is_empty() || host.len() > 253 || !host.contains('.') || host.starts_with('.') || host.ends_with('.') {
        return None;
    }
    if host.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return None;
    }
    Some(host)
}

/// 校验并清理一个网页链接：只接受带域名的 http/https 地址，过滤占位 / 协议说明 / 明显无效的地址
pub fn clean_web_url(raw: &str) -> Option<String> {
    let s = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '<' | '>' | '，' | '。' | '；' | ',' | ';' | ')' | ']'));
    if s.len() < 8 || s.len() > 512 || !is_http_url(s) {
        return None;
    }
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let host = url_host(s)?;
    const REJECT: &[&str] = &[
        "example.com", "example.org", "example.net", "example.edu", "yourdomain.com",
        "yourcompany.com", "mycompany.com", "domain.com", "test.com", "localhost",
        "schemas.android.com", "w3.org", "apache.org", "xml.org", "json.org", "ietf.org",
        "rfc-editor.org",
    ];
    if REJECT.iter().any(|d| host_matches(&host, d)) {
        return None;
    }
    Some(s.to_string())
}

/// 第三方社交 / SDK / 商店地址：不作为应用官网
fn is_third_party_homepage_host(url: &str) -> bool {
    let Some(host) = url_host(url) else { return true };
    const THIRD_PARTY: &[&str] = &[
        "google.com", "googleapis.com", "gstatic.com", "googlevideo.com", "facebook.com",
        "fb.com", "fb.me", "twitter.com", "x.com", "instagram.com", "youtube.com", "youtu.be",
        "linkedin.com", "tiktok.com", "pinterest.com", "snapchat.com", "firebaseio.com",
        "crashlytics.com", "appsflyer.com", "adjust.com", "branch.io", "onesignal.com",
        "sentry.io", "bugsnag.com", "doubleclick.net", "admob.com", "unity3d.com", "unity.com",
        "ironsource.mobi", "applovin.com", "vungle.com", "chartboost.com", "tapjoy.com",
        "mopub.com", "yandex.com", "vk.com",
    ];
    THIRD_PARTY.iter().any(|d| host_matches(&host, d))
}

/// 从链接里抽出 GitHub 仓库地址（仅接受 github.com/owner/repo 形态，过滤官网功能页）
pub fn github_from_url(url: &str) -> Option<String> {
    let u = url.trim();
    if !is_http_url(u) {
        return None;
    }
    let rest = u.split_once("://").map(|x| x.1).unwrap_or(u);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.trim_start_matches("www.").to_ascii_lowercase();
    if host != "github.com" {
        return None;
    }
    let path = path.split(['?', '#']).next().unwrap_or("");
    let mut it = path.split('/').filter(|s| !s.is_empty());
    let owner = it.next()?;
    let repo = it.next()?.trim_end_matches(".git");
    const RESERVED: &[&str] = &[
        "features", "about", "pricing", "enterprise", "sponsors", "topics", "marketplace", "login",
        "join", "settings", "orgs", "notifications", "explore", "search", "home", "site", "security",
        "customer-stories", "readme", "apps", "collections", "events", "trending", "contact",
        "download", "releases", "issues", "pulls",
    ];
    let lo = owner.to_ascii_lowercase();
    if RESERVED.contains(&lo.as_str()) || repo.is_empty() || repo.eq_ignore_ascii_case("releases") {
        return None;
    }
    let ok = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !ok(owner) || !ok(repo) {
        return None;
    }
    Some(format!("https://github.com/{}/{}", owner, repo))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyRole {
    Homepage,
    Github,
    Generic,
}

/// 根据 meta-data 的键名判断链接用途（并屏蔽隐私政策 / 第三方 SDK / 鉴权等键）
fn key_role(key: &str) -> Option<(KeyRole, i32)> {
    let tokens: Vec<String> = key
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    const BLOCKED: &[&str] = &[
        "privacy", "policy", "terms", "eula", "license", "licence", "copyright", "oauth", "auth",
        "redirect", "callback", "schema", "dsn", "firebase", "crashlytics", "admob", "ads",
        "advert", "advertisement", "applovin", "appsflyer", "adjust", "branch", "onesignal",
        "sentry", "bugsnag", "umeng", "bugly", "facebook", "fb", "google", "gms", "hms", "huawei",
        "xiaomi", "miui", "oppo", "vivo", "tencent", "weixin", "wechat", "alipay", "baidu",
        "bytedance", "toutiao", "pangle", "unity", "ironsource", "vungle", "chartboost", "tapjoy",
        "mopub", "yandex", "vkontakte", "weibo", "qq", "key", "apikey", "secret", "token",
        "appid", "clientid", "api", "sdk",
    ];
    if tokens.iter().any(|t| BLOCKED.contains(&t.as_str())) {
        return None;
    }
    if tokens
        .iter()
        .any(|t| matches!(t.as_str(), "github" | "git" | "repository" | "repo" | "source" | "sourcecode"))
    {
        return Some((KeyRole::Github, 100));
    }
    if tokens
        .iter()
        .any(|t| matches!(t.as_str(), "homepage" | "website" | "web" | "site" | "official" | "www"))
    {
        return Some((KeyRole::Homepage, 100));
    }
    if tokens.iter().any(|t| {
        matches!(
            t.as_str(),
            "url" | "uri" | "link" | "home" | "author" | "developer" | "publisher" | "company"
                | "blog" | "contact" | "about" | "support"
        )
    }) {
        return Some((KeyRole::Generic, 40));
    }
    None
}

/// 从 manifest meta-data 候选离线解析出主页 / GitHub 仓库链接
pub fn links_from_meta(meta: &[MetaLink]) -> LinkGuess {
    let mut best_home: Option<(i32, String)> = None;
    let mut best_gh: Option<(i32, String)> = None;
    for m in meta {
        let Some(url) = clean_web_url(&m.v) else { continue };
        let Some((role, _)) = key_role(&m.k) else { continue };
        if let Some(repo) = github_from_url(&url) {
            let gh_score = match role {
                KeyRole::Github => 120,
                KeyRole::Homepage => 90,
                KeyRole::Generic => 50,
            };
            if best_gh.as_ref().map(|(s, _)| gh_score > *s).unwrap_or(true) {
                best_gh = Some((gh_score, repo));
            }
            continue;
        }
        if is_third_party_homepage_host(&url) {
            continue;
        }
        let home_score = match role {
            KeyRole::Homepage => 100,
            KeyRole::Github => 60,
            KeyRole::Generic => 40,
        };
        if best_home.as_ref().map(|(s, _)| home_score > *s).unwrap_or(true) {
            best_home = Some((home_score, url));
        }
    }
    let mut out = LinkGuess::default();
    if let Some((_, u)) = best_home {
        out.homepage = u;
    }
    if let Some((_, u)) = best_gh {
        out.github = u;
    }
    if out.github.is_empty() {
        if let Some(repo) = github_from_url(&out.homepage) {
            out.github = repo;
        }
    }
    if out.homepage.is_empty() && !out.github.is_empty() {
        out.homepage = out.github.clone();
    }
    out
}

// ---------------------------------------------------------------------------
// 链接自动发现（二）：GitHub 包名推断 + 保守搜索
// ---------------------------------------------------------------------------

/// 自动发现结果：失败 / 限流与「确定没有」区分开，后者才写缓存标记
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LookupOutcome {
    Found(LinkGuess),
    NotFound,
    RateLimited { retry_after_secs: u64 },
    Failed,
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn norm_ascii(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// 软件名归一化：只保留 ASCII 字母数字（小写），丢弃纯数字片段
fn label_target(name: &str) -> String {
    let mut out = String::new();
    for t in name.split(|c: char| !c.is_ascii_alphanumeric()) {
        if t.is_empty() || t.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        out.push_str(&t.to_ascii_lowercase());
    }
    out
}

const GENERIC_PKG_TOKENS: &[&str] = &[
    "com", "org", "net", "io", "cn", "app", "apps", "android", "mobile", "client", "pro", "lite",
    "free", "hd", "dev", "me", "co", "tv", "github", "release", "debug", "beta", "alpha", "open",
    "software", "tool", "tools", "game", "games",
];

fn package_tokens(package: &str) -> Vec<String> {
    package
        .split('.')
        .map(|t| t.to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect()
}

/// `com.github.owner.repo` / `io.github.owner.repo` 包名直接推出的 GitHub 仓库
pub fn github_from_package(package: &str) -> Option<(String, String)> {
    let pkg = package.trim();
    let lower = pkg.to_ascii_lowercase();
    let prefix_len = if lower.starts_with("com.github.") {
        "com.github.".len()
    } else if lower.starts_with("io.github.") {
        "io.github.".len()
    } else {
        return None;
    };
    let rest = &pkg[prefix_len..];
    let mut it = rest.split('.');
    let owner = it.next()?.trim();
    let repo = it.next()?.trim();
    let ok = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if owner.len() < 2 || repo.len() < 2 || !ok(owner) || !ok(repo) {
        return None;
    }
    Some((owner.to_string(), repo.to_string()))
}

/// GitHub 仓库搜索词：优先用软件名（ASCII 归一化后至少 4 个字符），否则取包名末段有辨识度的词
pub fn github_search_query(package: &str, name: &str) -> Option<String> {
    let target = label_target(name);
    if target.chars().count() >= 4 {
        return Some(target);
    }
    let tokens = package_tokens(package);
    for t in tokens.iter().rev() {
        if t.len() >= 3 && !GENERIC_PKG_TOKENS.contains(&t.as_str()) {
            return Some(t.clone());
        }
    }
    None
}

/// 本次自动发现是否可能发出网络请求（不会的话后台线程可直接标记已检查）
pub fn lookup_uses_network(package: &str, name: &str) -> bool {
    github_from_package(package).is_some() || github_search_query(package, name).is_some()
}

/// 保守判断一条 GitHub 搜索命中是否就是该应用的仓库
pub fn match_repo_hit(full_name: &str, stars: u64, package: &str, name: &str) -> bool {
    let Some((owner, repo)) = full_name.split_once('/') else { return false };
    let owner_n = norm_ascii(owner);
    let repo_n = norm_ascii(repo);
    if owner_n.len() < 2 || repo_n.len() < 3 || stars < 1000 {
        return false;
    }
    // 规则 A：仓库名与软件名归一化后完全一致（与桌面端相同；软件名至少 6 个字符，避开 Notes / Clock 这类通用词误匹配）
    let label = label_target(name);
    if label.chars().count() >= 6 && repo_n == label {
        return true;
    }
    // 规则 B：仓库 owner 出现在包名中，且仓库名与包名里的应用段对应
    let tokens = package_tokens(package);
    let owner_in_pkg = tokens
        .iter()
        .any(|t| t == &owner_n && !GENERIC_PKG_TOKENS.contains(&t.as_str()));
    if !owner_in_pkg {
        return false;
    }
    const SUFFIX: &[&str] = &["app", "android", "client", "mobile", "pro", "lite", "free", "plus"];
    for t in &tokens {
        if GENERIC_PKG_TOKENS.contains(&t.as_str()) || t.len() < 3 {
            continue;
        }
        if repo_n == *t {
            return true;
        }
        for suf in SUFFIX {
            if repo_n == format!("{}{}", t, suf) {
                return true;
            }
        }
    }
    // 包名里只有 owner 这一段时（如 com.termux），允许 owner 同名仓库加常见后缀（termux-app）
    for suf in SUFFIX {
        if repo_n == format!("{}{}", owner_n, suf) {
            return true;
        }
    }
    false
}

fn github_request(agent: &ureq::Agent, url: &str, token: &str) -> ureq::Request {
    let mut req = agent
        .get(url)
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", "Armory-Android-LinkLookup/1.0");
    if !token.trim().is_empty() {
        req = req.set("Authorization", &format!("Bearer {}", token.trim()));
    }
    req
}

/// 调用 GitHub 接口：配置的 token 失效（401）时自动回退为匿名请求
fn call_github(agent: &ureq::Agent, url: &str, token: &str) -> Result<ureq::Response, ureq::Error> {
    match github_request(agent, url, token).call() {
        Err(ureq::Error::Status(401, _)) if !token.trim().is_empty() => {
            github_request(agent, url, "").call()
        }
        other => other,
    }
}

fn api_error_outcome(err: ureq::Error) -> LookupOutcome {
    match err {
        ureq::Error::Status(code, resp) => {
            if code == 429 || code == 403 {
                let remaining = resp
                    .header("x-ratelimit-remaining")
                    .and_then(|v| v.parse::<i64>().ok());
                let retry_after = resp.header("retry-after").and_then(|v| v.parse::<u64>().ok());
                let reset = resp.header("x-ratelimit-reset").and_then(|v| v.parse::<u64>().ok());
                if code == 429 || remaining == Some(0) || retry_after.is_some() {
                    let secs = retry_after.unwrap_or_else(|| {
                        reset
                            .map(|r| r.saturating_sub(now_unix()))
                            .unwrap_or(60)
                    });
                    return LookupOutcome::RateLimited {
                        retry_after_secs: secs.clamp(1, 120),
                    };
                }
            }
            LookupOutcome::Failed
        }
        _ => LookupOutcome::Failed,
    }
}

/// 校验 GitHub 仓库是否存在：`Ok(Some(url))` 存在、`Ok(None)` 404、`Err(outcome)` 限流 / 网络失败
fn verify_repo(
    agent: &ureq::Agent,
    owner: &str,
    repo: &str,
    token: &str,
) -> Result<Option<String>, LookupOutcome> {
    let url = format!("https://api.github.com/repos/{}/{}", owner, repo);
    let resp = match call_github(agent, &url, token) {
        Ok(r) => r,
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(e) => return Err(api_error_outcome(e)),
    };
    let body = resp.into_string().map_err(|_| LookupOutcome::Failed)?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| LookupOutcome::Failed)?;
    let full = v.get("full_name").and_then(|x| x.as_str()).unwrap_or("");
    if full.contains('/') {
        Ok(Some(format!("https://github.com/{}", full)))
    } else {
        Ok(None)
    }
}

fn url_encode_query(s: &str) -> String {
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

/// GitHub 仓库搜索，返回 (full_name, stars) 列表（按 star 降序）
fn search_repos(
    agent: &ureq::Agent,
    query: &str,
    token: &str,
) -> Result<Vec<(String, u64)>, LookupOutcome> {
    let q = format!("{} in:name", query.trim());
    let url = format!(
        "https://api.github.com/search/repositories?q={}&sort=stars&order=desc&per_page=15",
        url_encode_query(&q)
    );
    let resp = match call_github(agent, &url, token) {
        Ok(r) => r,
        Err(ureq::Error::Status(422, _)) => return Ok(Vec::new()),
        Err(e) => return Err(api_error_outcome(e)),
    };
    let body = resp.into_string().map_err(|_| LookupOutcome::Failed)?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| LookupOutcome::Failed)?;
    let items = v
        .get("items")
        .and_then(|x| x.as_array())
        .ok_or(LookupOutcome::Failed)?;
    let mut out = Vec::new();
    for it in items {
        let full = it.get("full_name").and_then(|x| x.as_str()).unwrap_or("");
        let stars = it.get("stargazers_count").and_then(|x| x.as_u64()).unwrap_or(0);
        if !full.is_empty() {
            out.push((full.to_string(), stars));
        }
    }
    Ok(out)
}

/// 查询单个应用的 GitHub 仓库（先包名推断，再按名称保守搜索）
pub fn github_lookup(agent: &ureq::Agent, package: &str, name: &str, token: &str) -> LookupOutcome {
    if let Some((owner, repo)) = github_from_package(package) {
        match verify_repo(agent, &owner, &repo, token) {
            Ok(Some(url)) => {
                return LookupOutcome::Found(LinkGuess {
                    homepage: url.clone(),
                    github: url,
                })
            }
            Ok(None) => {}
            Err(o) => return o,
        }
    }
    let Some(query) = github_search_query(package, name) else {
        return LookupOutcome::NotFound;
    };
    let hits = match search_repos(agent, &query, token) {
        Ok(h) => h,
        Err(o) => return o,
    };
    for (full, stars) in hits {
        if match_repo_hit(&full, stars, package, name) {
            let url = format!("https://github.com/{}", full);
            return LookupOutcome::Found(LinkGuess {
                homepage: url.clone(),
                github: url,
            });
        }
    }
    LookupOutcome::NotFound
}

// ---------------------------------------------------------------------------
// 链接自动发现（三）：把结果写回条目
// ---------------------------------------------------------------------------

/// 把自动发现的链接写进条目：只在字段为空 / 占位商店地址 / 仍是上次自动写入的值时才写，
/// 不覆盖用户手动内容；GitHub 地址作为主页兜底时也只填空位。
pub fn apply_auto_guess(e: &mut AndroidApp, guess: &LinkGuess) -> bool {
    if e.manual_links || e.system {
        return false;
    }
    let mut changed = false;
    let placeholder = default_homepage(&e.package, e.system);
    let gh = guess.github.trim().to_string();
    let gh_home = guess.homepage.trim().to_string();
    let github_fallback = !gh.is_empty() && (gh_home.is_empty() || gh_home == gh);
    let home_candidate = if github_fallback { gh.clone() } else { gh_home };

    let cur_home = e.homepage.trim().to_string();
    let home_writable = cur_home.is_empty()
        || cur_home == placeholder
        || (!e.auto_homepage.trim().is_empty() && cur_home == e.auto_homepage.trim());
    if home_writable && !home_candidate.is_empty() && cur_home != home_candidate {
        // GitHub 兜底主页只填空位 / 占位地址，不顶掉已发现的真实官网
        let allow = if github_fallback {
            cur_home.is_empty() || cur_home == placeholder
        } else {
            true
        };
        if allow {
            e.homepage = home_candidate;
            e.auto_homepage = e.homepage.clone();
            changed = true;
        }
    }

    let cur_gh = e.github.trim().to_string();
    let gh_writable = cur_gh.is_empty()
        || (!e.auto_github.trim().is_empty() && cur_gh == e.auto_github.trim());
    if gh_writable && !gh.is_empty() && cur_gh != gh {
        e.github = gh;
        e.auto_github = e.github.clone();
        changed = true;
    }
    changed
}

/// 写回一次自动发现结果；`checked = true` 表示该条目已查完（确定没有也记为已检查）
pub fn apply_auto_result(e: &mut AndroidApp, guess: &LinkGuess, checked: bool) -> bool {
    let mut changed = apply_auto_guess(e, guess);
    if checked && !e.auto_checked && !e.manual_links && !e.system {
        e.auto_checked = true;
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disc(pkg: &str, name: &str, ver: &str, system: bool) -> DiscoveredApp {
        DiscoveredApp {
            package: pkg.into(),
            name: name.into(),
            version: ver.into(),
            system,
            updated_ms: 1,
            meta: Vec::new(),
        }
    }

    fn meta(k: &str, v: &str) -> MetaLink {
        MetaLink { k: k.into(), v: v.into() }
    }

    #[test]
    fn merge_keeps_links_and_synced_entries() {
        let prev = AndroidAppsFile {
            entries: vec![
                AndroidApp {
                    package: "com.a".into(),
                    name: "A".into(),
                    homepage: "https://a.example".into(),
                    github: "https://github.com/x/a".into(),
                    installed: true,
                    ..Default::default()
                },
                AndroidApp {
                    package: "com.b".into(),
                    name: "B".into(),
                    installed: true,
                    ..Default::default()
                },
                AndroidApp {
                    package: "com.other".into(),
                    name: "Other".into(),
                    synced: true,
                    installed: true,
                    ..Default::default()
                },
            ],
            ignored: vec![],
        };
        let out = merge_scan(&[disc("com.a", "A2", "2.0", false), disc("com.c", "C", "1.0", true)], prev);
        let a = out.entries.iter().find(|e| e.package == "com.a").unwrap();
        assert_eq!(a.name, "A2");
        assert_eq!(a.version, "2.0");
        assert!(a.installed);
        assert_eq!(a.homepage, "https://a.example");
        assert_eq!(a.github, "https://github.com/x/a");
        // 未扫描到的非同步条目移除
        assert!(out.entries.iter().all(|e| e.package != "com.b"));
        // 同步条目保留但标记为未安装
        let other = out.entries.iter().find(|e| e.package == "com.other").unwrap();
        assert!(other.synced && !other.installed);
        // 新发现应用写入默认商店主页
        let c = out.entries.iter().find(|e| e.package == "com.c").unwrap();
        assert!(c.homepage.is_empty());
        assert!(c.system);
    }

    #[test]
    fn merge_applies_meta_links_and_respects_manual() {
        let mut d1 = disc("org.demo.app", "Demo", "1.0", false);
        d1.meta = vec![
            meta("org.demo.website", "https://demo-demo.org/"),
            meta("org.demo.github", "https://github.com/demo/demo-app"),
            meta("org.demo.privacy_policy_url", "https://demo-demo.org/privacy"),
        ];
        let mut d2 = disc("org.other.app", "Other", "1.0", false);
        d2.meta = vec![meta("website", "https://should-not-override.org")];
        let prev = AndroidAppsFile {
            entries: vec![AndroidApp {
                package: "org.other.app".into(),
                name: "Other".into(),
                homepage: "https://manual-demo.org".into(),
                github: "https://github.com/me/other".into(),
                manual_links: true,
                installed: true,
                ..Default::default()
            }],
            ignored: vec![],
        };
        let out = merge_scan(&[d1, d2], prev);
        let d = out.entries.iter().find(|e| e.package == "org.demo.app").unwrap();
        assert_eq!(d.homepage, "https://demo-demo.org/");
        assert_eq!(d.github, "https://github.com/demo/demo-app");
        assert_eq!(d.auto_homepage, "https://demo-demo.org/");
        assert_eq!(d.auto_github, "https://github.com/demo/demo-app");
        let o = out.entries.iter().find(|e| e.package == "org.other.app").unwrap();
        assert_eq!(o.homepage, "https://manual-demo.org");
        assert_eq!(o.github, "https://github.com/me/other");
    }

    #[test]
    fn meta_prefers_explicit_homepage_and_filters_noise() {
        let guess = links_from_meta(&[
            meta("com.foo.website", "https://www.foo.io/"),
            meta("com.foo.privacy_policy_url", "https://foo.io/privacy"),
            meta("com.google.firebase.database_url", "https://foo.firebaseio.com"),
            meta("com.foo.oauth_redirect", "https://accounts.google.com/o/oauth2"),
            meta("com.foo.website", "https://play.google.com/store/apps/details?id=com.foo"),
            meta("com.foo.author_url", "https://blog.foo.io/about"),
            meta("com.example.foo.website", "https://example.com"),
        ]);
        assert_eq!(guess.homepage, "https://www.foo.io/");
        assert!(guess.github.is_empty());
    }

    #[test]
    fn meta_github_only_falls_back_to_homepage() {
        let guess = links_from_meta(&[meta("com.foo.source_url", "https://github.com/foo/bar/releases")]);
        assert_eq!(guess.homepage, "https://github.com/foo/bar");
        assert_eq!(guess.github, "https://github.com/foo/bar");
    }

    #[test]
    fn clean_web_url_rejects_invalid_and_placeholder() {
        assert!(clean_web_url("").is_none());
        assert!(clean_web_url("ftp://foo.com").is_none());
        assert!(clean_web_url("https://example.com/x").is_none());
        assert!(clean_web_url("https://127.0.0.1:8080").is_none());
        assert!(clean_web_url("https://schemas.android.com/apk/res/android").is_none());
        assert!(clean_web_url("https://user@sentry.io/1").is_none());
        assert!(clean_web_url("https://foo bar.com").is_none());
        assert_eq!(clean_web_url("  https://foo.io/app  ").as_deref(), Some("https://foo.io/app"));
    }

    #[test]
    fn package_and_query_inference() {
        assert_eq!(
            github_from_package("com.github.torvalds.linux"),
            Some(("torvalds".into(), "linux".into()))
        );
        assert_eq!(
            github_from_package("io.github.owner.repo.sub"),
            Some(("owner".into(), "repo".into()))
        );
        assert!(github_from_package("com.example.app").is_none());
        assert_eq!(github_search_query("com.example.app", "Termux").as_deref(), Some("termux"));
        assert_eq!(github_search_query("org.videolan.vlc", "VLC").as_deref(), Some("vlc"));
        assert_eq!(github_search_query("com.android.app", "微信").as_deref(), None);
    }

    #[test]
    fn repo_match_is_conservative() {
        assert!(match_repo_hit("localsend/localsend", 50000, "org.localsend.localsend_app", "LocalSend"));
        assert!(match_repo_hit("termux/termux-app", 40000, "com.termux", "Termux"));
        assert!(match_repo_hit("videolan/vlc", 14000, "org.videolan.vlc", "VLC"));
        assert!(match_repo_hit("KDE/kdeconnect-android", 6000, "com.kde.kdeconnect", "KDE Connect"));
        assert!(match_repo_hit("f-droid/fdroid", 8000, "org.fdroid.fdroid", "F-Droid"));
        assert!(match_repo_hit("RikkaApps/Shizuku", 5000, "moe.shizuku.privileged.api", "Shizuku"));
        assert!(match_repo_hit("topjohnwu/Magisk", 30000, "com.topjohnwu.magisk", "Magisk"));
        // 低 star / 无关仓库 / 通用短名不采纳
        assert!(!match_repo_hit("termux/termux-app", 100, "com.termux", "Termux"));
        assert!(!match_repo_hit("spotify/web-api-android", 6000, "com.spotify.music", "Spotify"));
        assert!(!match_repo_hit("someone/notes", 5000, "com.foo.notes", "Notes"));
        assert!(!match_repo_hit("someone/clock", 5000, "com.foo.clock", "Clock"));
        assert!(!match_repo_hit("random/armory", 5000, "com.luoronghui.armory", "藏器"));
        assert!(!match_repo_hit("other/repo", 5000, "org.videolan.vlc", "VLC"));
    }

    #[test]
    fn auto_links_do_not_override_manual_or_real_homepage() {
        let mut e = AndroidApp {
            package: "org.demo.app".into(),
            name: "Demo".into(),
            homepage: default_homepage("org.demo.app", false),
            installed: true,
            ..Default::default()
        };
        let guess = LinkGuess {
            homepage: "https://demo.org".into(),
            github: "https://github.com/demo/demo".into(),
        };
        assert!(apply_auto_guess(&mut e, &guess));
        assert_eq!(e.homepage, "https://demo.org");
        assert_eq!(e.github, "https://github.com/demo/demo");
        assert_eq!(e.auto_homepage, "https://demo.org");
        assert_eq!(e.auto_github, "https://github.com/demo/demo");
        // 后续仅查到 GitHub 时保留已发现的真实官网，不拿 GitHub 兜底覆盖
        let gh_only = LinkGuess {
            homepage: "https://github.com/demo/demo2".into(),
            github: "https://github.com/demo/demo2".into(),
        };
        apply_auto_guess(&mut e, &gh_only);
        assert_eq!(e.homepage, "https://demo.org");
        assert_eq!(e.github, "https://github.com/demo/demo2");
        // 手动保存后不再被自动结果覆盖
        e.manual_links = true;
        let other = LinkGuess {
            homepage: "https://other.org".into(),
            github: "https://github.com/other/other".into(),
        };
        assert!(!apply_auto_guess(&mut e, &other));
        assert_eq!(e.homepage, "https://demo.org");
        assert_eq!(e.github, "https://github.com/demo/demo2");
    }

    #[test]
    fn auto_result_marks_checked() {
        let mut e = AndroidApp {
            package: "org.demo.app".into(),
            name: "Demo".into(),
            homepage: default_homepage("org.demo.app", false),
            ..Default::default()
        };
        assert!(apply_auto_result(&mut e, &LinkGuess::default(), true));
        assert!(e.auto_checked);
        // 已检查后不重复变更
        assert!(!apply_auto_result(&mut e, &LinkGuess::default(), true));
    }

    #[test]
    fn sync_norm_is_stable_across_devices() {
        let a = AndroidApp {
            package: "com.a".into(),
            name: "A".into(),
            version: "1.0".into(),
            homepage: "https://a.example".into(),
            installed: true,
            updated_ms: 111,
            auto_checked: true,
            manual_links: true,
            auto_homepage: "https://a.example".into(),
            auto_github: "https://github.com/x/a".into(),
            ..Default::default()
        };
        let b = AndroidApp {
            package: "com.a".into(),
            name: "A".into(),
            version: "2.0".into(),
            homepage: "https://a.example".into(),
            installed: false,
            synced: true,
            updated_ms: 999,
            ..Default::default()
        };
        let va = serde_json::to_value(sync_norm(&a)).unwrap();
        let vb = serde_json::to_value(sync_norm(&b)).unwrap();
        assert_eq!(va, vb);
    }

    #[test]
    fn parse_meta_json_from_java() {
        let json = r#"[{"package":"org.demo","name":"Demo","version":"1","system":false,"updated_ms":5,"meta":[{"k":"com.demo.website","v":"https://demo.org"}]}]"#;
        let list = parse_discovered(json);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].meta.len(), 1);
        assert_eq!(list[0].meta[0].k, "com.demo.website");
        // 旧版本 Java 不带 meta 字段也能解析
        let old = r#"[{"package":"org.demo","name":"Demo","version":"1","system":false,"updated_ms":5}]"#;
        assert!(parse_discovered(old)[0].meta.is_empty());
    }
}