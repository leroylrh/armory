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
    /// 自动发现算法版本（v2 起加入官网主页网页搜索；旧版本已查过的条目需重查一轮补主页）
    pub disc_rev: u32,
}

pub const DISC_REV: u32 = 2;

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
            crate::sync::mark_data_touched();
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
    out.disc_rev = prev.disc_rev;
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

/// 名称修饰后缀（如 Hakimi-debug / Foo Beta 的末段，搜索与比对时剥离）
fn is_label_qualifier(tok: &str) -> bool {
    matches!(tok, "debug" | "beta" | "alpha" | "nightly" | "preview")
}

/// 软件名归一化：只保留 ASCII 字母数字（小写），丢弃纯数字片段与末尾 debug/beta 修饰段
fn label_target(name: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    for t in name.split(|c: char| !c.is_ascii_alphanumeric()) {
        if t.is_empty() || t.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        parts.push(t.to_ascii_lowercase());
    }
    while parts.len() > 1 && is_label_qualifier(&parts[parts.len() - 1]) {
        parts.pop();
    }
    parts.concat()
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

/// GitHub 搜索候选词变体：多词名称（如 Komi Store）补充带空格的原词组与首词，避免连写后搜不到带连字符仓库名
fn github_search_variants(package: &str, name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(q) = github_search_query(package, name) {
        out.push(q);
    }
    let mut words: Vec<String> = Vec::new();
    for t in name.split(|c: char| !c.is_ascii_alphanumeric()) {
        if t.is_empty() || t.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        words.push(t.to_string());
    }
    while words.len() > 1 && is_label_qualifier(&words[words.len() - 1].to_ascii_lowercase()) {
        words.pop();
    }
    if words.len() >= 2 {
        let joined = words.join(" ");
        if !out.contains(&joined) {
            out.push(joined);
        }
        let first = words[0].trim();
        if first.chars().count() >= 4 && !out.iter().any(|x| x.eq_ignore_ascii_case(first)) {
            out.push(first.to_string());
        }
    }
    out
}

/// 短英文标签（ASCII 归一化后 <6 字符，如 ADB 助手→adb、1DM+→1dm）：旧宽松规则易误挖同名缩写机构官网
pub fn is_short_ascii_label(name: &str) -> bool {
    let l = label_target(name);
    !l.is_empty() && l.len() < 6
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
    if owner_n.len() < 2 || repo_n.len() < 3 || stars < 100 {
        return false;
    }
    // 规则 A：仓库名与软件名归一化后完全一致（软件名至少 6 个字符，避开 Notes / Clock 这类通用词误匹配；
    // 精确同名的小众开源应用 star >= 100 即可采纳）
    let label = label_target(name);
    if label.chars().count() >= 6 && repo_n == label {
        return true;
    }
    // 规则 B（包名与 owner 对应关系推断）保持 >= 1000 star 保守门槛，避免同名不同项目误配
    if stars < 1000 {
        return false;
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

/// 校验 GitHub 仓库是否存在：`Ok(Some((repo_url, site)))` 存在（`site` 为仓库资料里的官网主页，可为空）、
/// `Ok(None)` 404、`Err(outcome)` 限流 / 网络失败
fn verify_repo(
    agent: &ureq::Agent,
    owner: &str,
    repo: &str,
    token: &str,
) -> Result<Option<(String, String)>, LookupOutcome> {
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
        let repo_url = format!("https://github.com/{}", full);
        let site = repo_site_homepage(&v, &repo_url).unwrap_or_default();
        Ok(Some((repo_url, site)))
    } else {
        Ok(None)
    }
}

/// 从 GitHub 仓库 JSON 提取有效官网主页（排除 GitHub 本身与第三方社交 / 跟踪链接）
fn repo_site_homepage(v: &serde_json::Value, repo_url: &str) -> Option<String> {
    let raw = v.get("homepage").and_then(|x| x.as_str()).unwrap_or("").trim();
    let cleaned = clean_web_url(raw)?;
    if cleaned.eq_ignore_ascii_case(repo_url) {
        return None;
    }
    if is_third_party_homepage_host(&cleaned) {
        return None;
    }
    if let Some(h) = url_host(&cleaned) {
        if host_matches(&h, "github.com") {
            return None;
        }
    }
    Some(cleaned)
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

/// GitHub 仓库搜索，返回 (full_name, stars, site_homepage) 列表（按 star 降序）
fn search_repos(
    agent: &ureq::Agent,
    query: &str,
    token: &str,
) -> Result<Vec<(String, u64, String)>, LookupOutcome> {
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
            let repo_url = format!("https://github.com/{}", full);
            let site = repo_site_homepage(it, &repo_url).unwrap_or_default();
            out.push((full.to_string(), stars, site));
        }
    }
    Ok(out)
}

/// 查询单个应用的 GitHub 仓库（先包名推断，再按名称保守搜索）
pub fn github_lookup(agent: &ureq::Agent, package: &str, name: &str, token: &str) -> LookupOutcome {
    if let Some((owner, repo)) = github_from_package(package) {
        match verify_repo(agent, &owner, &repo, token) {
            Ok(Some((url, site))) => {
                let home = if site.is_empty() { url.clone() } else { site };
                return LookupOutcome::Found(LinkGuess {
                    homepage: home,
                    github: url,
                });
            }
            Ok(None) => {}
            Err(o) => return o,
        }
    }
    // GitHub `in:name` 把连字符视为分词符：连写词 `komistore` 搜不到 `komi-store`。
    // 依次尝试连写词、原空格分词词组（Komi Store）、首词（Komi），由 match_repo_hit 保守把关。
    let queries = github_search_variants(package, name);
    if queries.is_empty() {
        return LookupOutcome::NotFound;
    }
    for (qi, query) in queries.iter().enumerate() {
        let hits = match search_repos(agent, query, token) {
            Ok(h) => h,
            Err(o) => {
                // 前一个查询已正常返回但无匹配候选时，后续查询遇限流按原限流策略返回；首个查询报错直接返回
                if qi == 0 { return o; } else { return LookupOutcome::NotFound; }
            }
        };
        for (full, stars, site) in hits {
            if match_repo_hit(&full, stars, package, name) {
                let url = format!("https://github.com/{}", full);
                let home = if site.is_empty() { url.clone() } else { site };
                return LookupOutcome::Found(LinkGuess {
                    homepage: home,
                    github: url,
                });
            }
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

// ---------------------------------------------------------------------------
// 链接自动发现（四）：网页搜索官网主页（Bing 自然结果，提取真实官网而非 GitHub / 问答页）
// ---------------------------------------------------------------------------

fn html_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let end = tail.find(';').unwrap_or(0);
        if end == 0 || end > 12 {
            out.push('&');
            rest = &tail[1..];
            continue;
        }
        let ent = &tail[1..end];
        let decoded = match ent {
            "amp" => Some('&'),
            "quot" => Some('"'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "nbsp" => Some(' '),
            "apos" => Some('\''),
            _ => {
                if let Some(num) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                    u32::from_str_radix(num, 16).ok().and_then(char::from_u32)
                } else if let Some(num) = ent.strip_prefix('#') {
                    num.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        };
        if let Some(c) = decoded {
            out.push(c);
            rest = &tail[end + 1..];
        } else {
            out.push('&');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

fn strip_html_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut inside = false;
    for c in s.chars() {
        if c == '<' {
            inside = true;
        } else if c == '>' {
            inside = false;
        } else if !inside {
            out.push(c);
        }
    }
    html_unescape(&out)
}

/// Bing 跳转链接（/ck/a?...&u=a1<base64url>）解码出真实目标 URL
fn decode_bing_href(href: &str) -> String {
    let h = html_unescape(href.trim());
    for part in h.split(['?', '&']) {
        if let Some(v) = part.strip_prefix("u=a1") {
            use base64::Engine as _;
            let mut b64 = v.replace('-', "+").replace('_', "/");
            b64 = b64.split('%').next().unwrap_or(&b64).to_string();
            while b64.len() % 4 != 0 {
                b64.push('=');
            }
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&b64) {
                if let Ok(s) = String::from_utf8(bytes) {
                    if is_http_url(&s) {
                        return s;
                    }
                }
            }
        }
    }
    h
}

fn root_domain_of(host: &str) -> String {
    let h = host.trim_start_matches("www.").to_ascii_lowercase();
    let labels: Vec<&str> = h.split('.').filter(|s| !s.is_empty()).collect();
    if labels.len() <= 2 {
        return h;
    }
    let last2 = format!("{}.{}", labels[labels.len() - 2], labels[labels.len() - 1]);
    const SLD: &[&str] = &[
        "com.cn", "net.cn", "org.cn", "gov.cn", "edu.cn", "ac.cn", "co.uk", "org.uk", "co.jp",
        "or.jp", "com.hk", "org.hk", "com.tw", "org.tw", "com.sg", "co.kr",
    ];
    if SLD.contains(&last2.as_str()) && labels.len() >= 3 {
        labels[labels.len() - 3..].join(".")
    } else {
        last2
    }
}

fn norm_cjk_alnum(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// 把候选链接收敛为干净的官网入口（保留浅路径，去掉跟踪参数与文件下载路径）
fn clean_homepage_entry_url(url: &str) -> Option<String> {
    let cleaned = clean_web_url(url)?;
    let (scheme, rest) = cleaned.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_raw = authority.split(':').next().unwrap_or("").trim_end_matches('.').to_ascii_lowercase();
    if host_raw.is_empty() || host_raw == "localhost" || !host_raw.contains('.') {
        return None;
    }
    let host_lbls: Vec<&str> = host_raw.split('.').filter(|s| !s.is_empty()).collect();
    if host_lbls.len() < 2 || host_raw.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let after_auth = &rest[authority.len()..];
    let path_raw = after_auth.split(['?', '#']).next().unwrap_or("");
    let segs: Vec<&str> = path_raw.split('/').filter(|s| !s.is_empty()).collect();
    let clean_path = if segs.is_empty() {
        "/".to_string()
    } else if segs.len() <= 2 && path_raw.len() <= 32 {
        let bad_ext = segs.last().map(|s| {
            let l = s.to_ascii_lowercase();
            [".apk", ".exe", ".zip", ".pdf", ".dmg", ".jpg", ".png", ".mp4", ".apk1"].iter().any(|e| l.ends_with(e))
        }).unwrap_or(false);
        let bad_seg = segs.iter().any(|s| {
            let l = s.to_ascii_lowercase();
            matches!(l.as_str(), "s" | "search" | "login" | "oauth" | "callback")
        });
        if bad_ext || bad_seg {
            "/".to_string()
        } else {
            let ok_seg = segs.iter().all(|s| s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '~')));
            if ok_seg { format!("/{}/", segs.join("/")) } else { "/".to_string() }
        }
    } else {
        "/".to_string()
    };
    Some(format!("{}://{}{}", scheme.to_ascii_lowercase(), host_raw, clean_path))
}

/// 从 Bing HTML 解析最可信的应用官网主页（纯函数，便于测试）
pub fn parse_homepage_from_bing_html(html: &str, package: &str, name: &str) -> Option<String> {
    let re = regex::Regex::new(r#"(?s)<h2[^>]*>\s*<a[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#).ok()?;
    // 包名与域名对应只采用 >=4 字符的非泛用段，避免 adb/idm 等 3 字母通用缩写误命中 adb.org 等无关站点
    let pkg_tokens: Vec<String> = package_tokens(package)
        .into_iter()
        .filter(|t| t.len() >= 4 && !GENERIC_PKG_TOKENS.contains(&t.as_str()))
        .collect();
    let name_norm = norm_cjk_alnum(name);
    let ascii_label = label_target(name);
    let name_chars = name_norm.chars().count();
    let title_ok_basic = name_chars >= 2;

    const AGGREGATORS: &[&str] = &[
        "zhihu.com", "bilibili.com", "csdn.net", "cnblogs.com", "jianshu.com", "douban.com",
        "wikipedia.org", "baike.com", "baidu.com", "so.com", "sogou.com", "bing.com", "36kr.com",
        "ithome.com", "ifanr.com", "sspai.com", "gitee.com", "github.com", "githubusercontent.com",
        "coolapk.com", "taptap.cn", "taptap.com", "apps.apple.com", "itunes.apple.com",
        "play.google.com", "xiaohongshu.com", "weibo.com", "youtube.com", "youtu.be", "facebook.com",
        "twitter.com", "instagram.com", "linkedin.com", "pinterest.com", "microsoft.com",
    ];

    // 云厂商 / 营销平台站点（如 cloud.tencent.com 上的 EDM 邮件营销产品页，绝非同名 App 官网）
    const CLOUD_SITES: &[&str] = &[
        "cloud.tencent.com", "aliyun.com", "cloud.baidu.com", "huaweicloud.com",
        "volcengine.com", "qingcloud.com", "ucloud.cn",
    ];

    const KNOWN_BRANDS: &[&str] = &[
        "xiaohongshu", "zhihu", "bilibili", "weibo", "baidu", "douyin", "taobao",
        "weixin", "tencent", "alipay", "meituan", "dianping",
    ];

    let mut best: Option<(i32, String)> = None;
    let mut v_rank = 0usize;
    for cap in re.captures_iter(html).take(12) {
        let href = decode_bing_href(&cap[1]);
        let Some(entry) = clean_homepage_entry_url(&href) else { continue };
        let Some(host_no_www) = url_host(&entry) else { continue };
        let root = root_domain_of(&host_no_www);
        let root_brand = root.split('.').next().unwrap_or("");
        let lbls: Vec<&str> = host_no_www.split('.').collect();

        let title_text = strip_html_tags(&cap[2]);
        let title_norm = norm_cjk_alnum(&title_text);
        let title_match = title_ok_basic && title_norm.contains(&name_norm);

        // 域名与包名显著段同名时（如 com.zhihu.android ↔ zhihu.com），视为品牌自身域名
        let dom_pkg_match = pkg_tokens.iter().any(|t| {
            root_brand == t || lbls.iter().any(|l| *l == t)
        });

        // 拼写相近的山寨域名拦截：词根与已知平台品牌编辑距离 1~2，但本身并不是该平台的官方域名
        let mut spoof_skip = false;
        if !dom_pkg_match && root_brand.len() >= 5 {
            for b in KNOWN_BRANDS {
                if *b != root_brand && b.len() >= 5 {
                    let d = edit_distance_capped(root_brand, b, 2);
                    if d > 0 && d <= 2 {
                        let official = AGGREGATORS.iter().any(|dom| {
                            dom.split('.').next() == Some(*b) && host_matches(&host_no_www, dom)
                        });
                        if !official {
                            spoof_skip = true;
                            break;
                        }
                    }
                }
            }
        }
        if spoof_skip {
            continue;
        }

        // 云厂商产品/营销页直接跳过（域名与包名显著段对应的除外）
        if !dom_pkg_match && CLOUD_SITES.iter().any(|d| host_matches(&host_no_www, d)) {
            continue;
        }
        // 非自身域名下的产品营销 / 解决方案 / 下载聚合路径不当官网主页
        if !dom_pkg_match {
            let path_part = entry.split_once("://").map(|x| x.1).unwrap_or("");
            let path = path_part.find('/').map(|i| &path_part[i..]).unwrap_or("");
            let first_seg = path.trim_matches('/').split('/').next().unwrap_or("").to_ascii_lowercase();
            const MARKETING_SEGS: &[&str] = &[
                "product", "products", "marketing", "marketplace", "solutions", "solution",
                "pricing", "activity", "campaign",
            ];
            if MARKETING_SEGS.contains(&first_seg.as_str()) {
                continue;
            }
        }

        // 平台 / UGC 域名只在其「根域名首页」且标题包含应用名时放行（拦截产品页、问答、视频、文章详情页）
        if !dom_pkg_match && AGGREGATORS.iter().any(|d| host_matches(&host_no_www, d)) {
            let p = entry.split_once("://").map(|x| x.1).unwrap_or("");
            let idx = p.find('/').map(|i| &p[i..]).unwrap_or("");
            let seg = idx.trim_matches('/');
            if !(seg.is_empty() && title_match) {
                continue;
            }
        }

        // help / support / docs 帮助文档页不作为官网主页（除非域名与包名直接对应）
        if !dom_pkg_match && (host_no_www.starts_with("support.") || host_no_www.starts_with("help.") || host_no_www.starts_with("docs.")) {
            continue;
        }

        let brand_in_root = ascii_label.len() >= 3
            && (root_brand == ascii_label
                || (ascii_label.len() >= 4 && root_brand.starts_with(&ascii_label))
                || (root_brand.len() >= 4
                    && ascii_label.len() >= 5
                    && (root_brand.contains(&ascii_label) || ascii_label.contains(root_brand))));
        // 短英文缩写（<6 字母，如 ADB / EDM / 1DM+）极易撞车同名缩写机构（如 adb.org 亚洲开发银行）或教程站：
        // 必须标题真实包含应用名，且根域含品牌词或与包名显著段（>=4 字符）对应；不再允许仅凭域名带缩写词放行。
        if !ascii_label.is_empty() && ascii_label.len() < 6 && !(title_match && (brand_in_root || dom_pkg_match)) {
            continue;
        }

        if !title_match && !dom_pkg_match && !(brand_in_root && v_rank < 3 && ascii_label.len() >= 6) {
            continue;
        }

        let rank = v_rank;
        v_rank += 1;

        let mut score = 0i32;
        if dom_pkg_match {
            score += 60;
        }
        if brand_in_root {
            score += 30;
        }
        if title_match {
            score += 25;
        }
        score += match rank {
            0 => 35,
            1 => 22,
            2..=4 => 10,
            _ => 0,
        };
        if score >= 45 {
            if best.as_ref().map(|(bs, _)| score > *bs).unwrap_or(true) {
                best = Some((score, entry));
            }
        }
    }
    best.map(|(_, u)| u)
}

/// 带上限的 Levenshtein 距离（快速过滤编辑距离 > cap 的词）
fn edit_distance_capped(a: &str, b: &str, cap: usize) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > cap {
        return cap + 1;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        let mut row_min = cur[0];
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            row_min = row_min.min(cur[j]);
        }
        if row_min > cap {
            return cap + 1;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// 联网通过 Bing 搜索 `"{应用名}" 官网` 挖掘真实官网主页；`Err` 表示网络 / 服务异常（调用方不应记为已查完）
pub fn web_homepage_lookup(agent: &ureq::Agent, package: &str, name: &str) -> Result<Option<String>, String> {
    let label = name.trim();
    if label.chars().count() < 2 {
        return Ok(None);
    }
    let q = format!("{} 官网", label);
    let url = format!(
        "https://www.bing.com/search?q={}&setlang=zh-Hans&cc=cn",
        url_encode_query(&q)
    );
    let resp = agent
        .get(&url)
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36")
        .set("Accept-Language", "zh-CN,zh;q=0.9")
        .call()
        .map_err(|e| format!("网页搜索失败：{}", e))?;
    let body = resp.into_string().map_err(|e| format!("读取搜索结果失败：{}", e))?;
    Ok(parse_homepage_from_bing_html(&body, package, label))
}

/// 去掉 HTML 中指定标签的整块内容（Rust regex 不支持反向引用，手动大小写不敏感查找配对闭合标签）
fn strip_html_block(html: &str, tag: &str) -> String {
    let low = html.to_ascii_lowercase();
    let open_pat = format!("<{}", tag);
    let close_pat = format!("</{}>", tag);
    let mut out = String::with_capacity(html.len());
    let mut pos = 0usize;
    loop {
        let Some(rel) = low[pos..].find(&open_pat) else { break };
        let start = pos + rel;
        // 确保标签名后紧跟空白、> 或 /（排除 <scripture 之类）
        let after_tag = low[start + open_pat.len()..].chars().next().unwrap_or('>');
        if !(after_tag.is_whitespace() || after_tag == '>' || after_tag == '/') {
            out.push_str(&html[pos..start + open_pat.len()]);
            pos = start + open_pat.len();
            continue;
        }
        out.push_str(&html[pos..start]);
        if let Some(crel) = low[start..].find(&close_pat) {
            pos = start + crel + close_pat.len();
        } else {
            pos = html.len();
            break;
        }
    }
    if pos < html.len() {
        out.push_str(&html[pos..]);
    }
    out
}

/// 从官网主页 HTML 中提取最新版本号（纯函数）：
/// - 先剔除 script/style/noscript，避免把 jQuery、统计 SDK 等脚本库版本号当成应用版本；
/// - 强信号：version / 版本 等关键词附近的版本号，或带 `v` 前缀的 x.y.z；
/// - 次信号：与当前已装版本**主版本号一致**的 x.y.z（排除 Android 14、SDK 34 这类无关数字）。
pub fn official_latest_version(html: &str, local_ver: &str) -> Option<String> {
    let local_re = regex::Regex::new(r"\d+(?:\.\d+)*").ok()?;
    let local_m = local_re.find(local_ver)?;
    let local_nums: Vec<u64> = local_m.as_str().split('.').filter_map(|p| p.parse::<u64>().ok()).collect();
    if local_nums.is_empty() {
        return None;
    }
    let local_major = local_nums[0];

    let mut cleaned = strip_html_block(html, "script");
    cleaned = strip_html_block(&cleaned, "style");
    cleaned = strip_html_block(&cleaned, "noscript");

    // 标题与 meta content 优先补充进待查文本
    let title_re = regex::Regex::new("(?is)<title[^>]*>(.*?)</title>").ok()?;
    let mut extra = String::new();
    for cap in title_re.captures_iter(&cleaned) {
        if let Some(m) = cap.get(1) {
            extra.push(' ');
            extra.push_str(m.as_str());
        }
    }
    if let Ok(meta_re) = regex::Regex::new(r#"(?i)content\s*=\s*["']([^"']+)["']"#) {
        for cap in meta_re.captures_iter(&cleaned) {
            if let Some(m) = cap.get(1) {
                extra.push(' ');
                extra.push_str(m.as_str());
            }
        }
    }

    let tag_re = regex::Regex::new(r"(?s)<[^>]+>").ok()?;
    let text = format!(
        "{} {}",
        title_re.replace_all(&tag_re.replace_all(&cleaned, " "), " "),
        tag_re.replace_all(&extra, " ")
    )
    .replace("&nbsp;", " ")
    .replace("&amp;", "&")
    .replace("&quot;", "\"");

    let title_plain = tag_re
        .replace_all(title_re.captures(&cleaned).and_then(|c| c.get(1)).map(|m| m.as_str()).unwrap_or(""), " ")
        .to_string();

    // 候选记录：(权重, 版本元组, 原始版本串)
    let mut best: Option<(i32, Vec<u64>, String)> = None;
    let consider = |raw: &str, weight: i32, best: &mut Option<(i32, Vec<u64>, String)>| {
        let nums: Vec<u64> = raw.split('.').filter_map(|p| p.parse::<u64>().ok()).collect();
        if nums.is_empty() || nums[0] > 999 {
            return;
        }
        // 年份日期（如 2026.1）不当普通版本号
        if nums[0] >= 2000 && local_major < 2000 {
            return;
        }
        let score_key = weight;
        let better = match best {
            None => true,
            Some((bw, bn, _)) => score_key > *bw || (score_key == *bw && version_vec_gt(&nums, bn)),
        };
        if better {
            *best = Some((score_key, nums, raw.to_string()));
        }
    };

    let ver_pat = r"(\d+\.\d+(?:\.\d+){0,2})";
    // 0a) 原始 HTML 中 .apk 下载链接文件名里的版本号（很多官网只把版本写进下载文件名，不在正文）
    if let Ok(href_apk_re) = regex::Regex::new(r#"(?i)href\s*=\s*["']([^"']+\.apk(?:\?[^"']*)?)["']"#) {
        if let Ok(vre) = regex::Regex::new(ver_pat) {
            for cap in href_apk_re.captures_iter(html) {
                let href = cap.get(1).map(|m| m.as_str()).unwrap_or("");
                let clean_href = href.split('?').next().unwrap_or(href);
                let fname = clean_href.rsplit('/').next().unwrap_or(clean_href);
                if let Some(vm) = vre.captures(fname).and_then(|c| c.get(1)) {
                    let vstr = vm.as_str();
                    let before = fname[..vm.start()].to_ascii_lowercase();
                    if before.ends_with("android-") || before.ends_with("android_") || before.ends_with("sdk-") {
                        continue;
                    }
                    let dots = vstr.matches('.').count();
                    let first_num = vstr.split('.').next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
                    let w = if first_num == local_major && dots >= 1 {
                        90
                    } else if dots >= 2 {
                        78
                    } else {
                        40
                    };
                    consider(vstr, w, &mut best);
                }
            }
        }
    }
    // 0b) 页面 JSON 中的 "version":"x.y.z" 字段（部分 SPA 官网把版本号放在内联数据里）
    if let Ok(jre) = regex::Regex::new(r#""version"\s*:\s*"[vV]?(\d+\.\d+(?:\.\d+){0,2})""#) {
        for cap in jre.captures_iter(html) {
            if let Some(m) = cap.get(1) {
                consider(m.as_str(), 86, &mut best);
            }
        }
    }
    // 1) 显式 version / 版本 关键词附近（含标题）
    if let Ok(re) = regex::Regex::new(&format!(r"(?i)(?:latest\s+version|current\s+version|version|ver\.?|版本号?|最新版本|最新版)\s*(?:is|为|是)?\s*[:：]?\s*[vV]?{}", ver_pat)) {
        for cap in re.captures_iter(&text) {
            if let Some(m) = cap.get(1) {
                let in_title = title_plain.to_ascii_lowercase().contains(&m.as_str().to_ascii_lowercase());
                consider(m.as_str(), if in_title { 120 } else { 100 }, &mut best);
            }
        }
    }

    // 2) 带 v 前缀的三段版本号 v1.2.3
    if let Ok(re) = regex::Regex::new(r"(?i)(?:^|[^a-zA-Z0-9_])v(\d+\.\d+\.\d+)\b") {
        for cap in re.captures_iter(&text) {
            if let Some(m) = cap.get(1) {
                consider(m.as_str(), 70, &mut best);
            }
        }
    }

    // 3) 与已装版本同主版本号的三段版本号 x.y.z
    if let Ok(re) = regex::Regex::new(r"\b(\d+\.\d+\.\d+)\b") {
        for cap in re.captures_iter(&text) {
            if let Some(m) = cap.get(1) {
                let s = m.as_str();
                let first = s.split('.').next().and_then(|p| p.parse::<u64>().ok()).unwrap_or(0);
                if first != local_major {
                    continue;
                }
                // 排除 Android 14 / SDK 等上下文中的版本串
                let before_start = m.start().saturating_sub(24);
                let before = text.get(before_start..m.start()).unwrap_or("").to_ascii_lowercase();
                let prev_word = before.split_whitespace().last().unwrap_or("");
                if matches!(prev_word, "android" | "api" | "sdk" | "jdk" | "java" | "tls") {
                    continue;
                }
                consider(s, 40, &mut best);
            }
        }
    }

    best.map(|(_, _, s)| s)
}

fn version_vec_gt(a: &[u64], b: &[u64]) -> bool {
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

/// 判断某 URL 是否属于已知不可信的官网来源（云厂商产品页 / 营销路径），用于在手动重查时清理旧的自动误配主页
pub fn is_untrusted_home_url(url: &str) -> bool {
    let u = url.trim();
    if u.is_empty() {
        return false;
    }
    let Some(host) = url_host(u) else { return false };
    let h = host.trim_start_matches("www.");
    const CLOUD_SITES: &[&str] = &[
        "cloud.tencent.com", "aliyun.com", "cloud.baidu.com", "huaweicloud.com",
        "volcengine.com", "qingcloud.com", "ucloud.cn",
    ];
    if CLOUD_SITES.iter().any(|d| host_matches(h, d)) {
        return true;
    }
    let rest = u.split_once("://").map(|x| x.1).unwrap_or("");
    let path = rest.find('/').map(|i| &rest[i..]).unwrap_or("");
    let first_seg = path.trim_matches('/').split('/').next().unwrap_or("").to_ascii_lowercase();
    matches!(first_seg.as_str(), "product" | "products" | "marketing" | "marketplace" | "solutions" | "solution" | "pricing")
}

/// 判断 README 正文中是否提到该主页的根域名（如 localsend.org 出现在官网链接或文本里）
pub fn readme_mentions_home(readme: &str, home_url: &str) -> bool {
    let Some(host) = url_host(home_url) else { return false };
    let root = root_domain_of(&host.trim_start_matches("www."));
    if root.is_empty() {
        return false;
    }
    readme.to_ascii_lowercase().contains(&root.to_ascii_lowercase())
}

/// 拉取 GitHub 仓库 README 检查是否引用了某主页域名（走 api.github.com core 配额，不用 raw 域防被墙）。
/// 拉取失败时返回 true（保守保留原值，不误删）；成功拉到且明确未提到时返回 false。
pub fn homepage_corroborated_by_readme(agent: &ureq::Agent, github_repo_url: &str, home_url: &str) -> bool {
    let rest = github_repo_url.trim().split_once("://").map(|x| x.1).unwrap_or("").to_string();
    let after_host = rest.split_once('/').map(|x| x.1).unwrap_or("");
    let mut it = after_host.split('/').filter(|s| !s.is_empty());
    let (Some(owner), Some(repo)) = (it.next(), it.next()) else { return true };
    let url = format!("https://api.github.com/repos/{}/{}/readme", owner, repo);
    let resp = match github_request(agent, &url, "")
        .set("Accept", "application/vnd.github.raw+json")
        .call()
    {
        Ok(r) => r,
        Err(_) => return true,
    };
    match resp.into_string() {
        Ok(md) => readme_mentions_home(&md, home_url),
        Err(_) => true,
    }
}

// ---------------------------------------------------------------------------
// 本机软件更新：安装包（.apk）直链发现
// ---------------------------------------------------------------------------

fn pct_decode_loose(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| -> Option<u8> {
                match c {
                    b'0'..=b'9' => Some(c - b'0'),
                    b'a'..=b'f' => Some(c - b'a' + 10),
                    b'A'..=b'F' => Some(c - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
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

/// 安装包文件名打分：只接受 .apk，优先 universal / arm64 / 真机可用包，压低 x86 模拟器包
fn apk_asset_score(name: &str) -> i32 {
    let l = name.to_lowercase();
    if !l.ends_with(".apk") || l.len() <= 4 {
        return i32::MIN;
    }
    let mut s = 10;
    if l.contains("universal") {
        s += 5;
    }
    if l.contains("arm64") || l.contains("aarch64") {
        s += 4;
    }
    if l.contains("armeabi") || l.contains("v7a") {
        s += 2;
    }
    if l.contains("android") || l.contains("armory") || l.contains("app") {
        s += 1;
    }
    if l.contains("x86") {
        s -= 4;
    }
    if l.contains("source") || l.contains("symbols") || l.contains("debug") {
        s -= 6;
    }
    s
}

/// 从 Release 资产里挑选 Android 安装包直链
pub fn pick_apk_asset(assets: &[crate::komi::Asset]) -> Option<&crate::komi::Asset> {
    assets
        .iter()
        .filter(|a| apk_asset_score(&a.name) > i32::MIN && !a.url.trim().is_empty())
        .max_by_key(|a| apk_asset_score(&a.name))
}

/// 从 .apk 链接里解析文件名（路径段或查询参数，如 download.php?file=app.apk）
pub fn apk_file_name_from_url(url: &str) -> String {
    let no_frag = url.split('#').next().unwrap_or(url);
    let path = no_frag.split('?').next().unwrap_or(no_frag);
    let seg = pct_decode_loose(path.rsplit('/').next().unwrap_or(""));
    if seg.to_ascii_lowercase().ends_with(".apk") && seg.len() > 4 {
        return seg;
    }
    if let Some((_, q)) = no_frag.split_once('?') {
        for part in q.split('&') {
            let v = part.split_once('=').map(|x| x.1).unwrap_or(part);
            let v = pct_decode_loose(v);
            if v.to_ascii_lowercase().ends_with(".apk") && v.len() > 4 {
                return v.rsplit('/').next().unwrap_or(&v).to_string();
            }
        }
    }
    "update.apk".to_string()
}

/// 把网页里的 href 解析成绝对地址（支持 //、/、相对路径；非 http(s) 返回空串）
fn resolve_href_for_apk(base: &str, href: &str) -> String {
    let h = href.trim().split('#').next().unwrap_or("").trim();
    if h.is_empty() || h.starts_with("javascript:") || h.starts_with("mailto:") {
        return String::new();
    }
    let lower = h.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return h.to_string();
    }
    let (scheme, rest) = base.split_once("://").map(|x| (x.0, x.1)).unwrap_or(("https", base));
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() {
        return String::new();
    }
    if let Some(stripped) = h.strip_prefix("//") {
        return format!("{}://{}", scheme, stripped);
    }
    if h.starts_with('/') {
        return format!("{}://{}{}", scheme, authority, h);
    }
    let (_, path_part) = rest.split_once('/').unwrap_or((rest, ""));
    let base_dir = path_part.rfind('/').map(|i| &path_part[..i + 1]).unwrap_or("");
    if base_dir.is_empty() {
        format!("{}://{}/{}", scheme, authority, h)
    } else {
        format!("{}://{}{}{}", scheme, authority, base_dir, h)
    }
}

/// 从网页 HTML 中查找 .apk 直链（a[href] 与正文中的绝对地址都识别），多个候选时取评分最高的
pub fn find_apk_link(base: &str, html: &str) -> Option<(String, String)> {
    let mut best: Option<(i32, String, String)> = None;
    let mut consider = |raw: &str| {
        let h = html_unescape(raw.trim());
        let h = h.trim_matches(|c| c == '"' || c == '\'' || c == '<' || c == '>' || c == ' ');
        if h.is_empty() || h.len() > 600 {
            return;
        }
        let lower = h.to_ascii_lowercase();
        if !lower.contains(".apk") {
            return;
        }
        if lower.starts_with("javascript:") || lower.starts_with("mailto:") {
            return;
        }
        let full = resolve_href_for_apk(base, h);
        if !(full.starts_with("http://") || full.starts_with("https://")) {
            return;
        }
        let name = apk_file_name_from_url(&full);
        let score = apk_asset_score(&name);
        if score <= i32::MIN {
            return;
        }
        if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
            best = Some((score, full, name));
        }
    };
    if let Ok(re) = regex::Regex::new(r#"(?i)href\s*=\s*["']([^"']+)["']"#) {
        for cap in re.captures_iter(html) {
            if let Some(m) = cap.get(1) {
                consider(m.as_str());
            }
        }
    }
    if let Ok(re) = regex::Regex::new(r#"(?i)https?://[^\s"'<>()]+?\.apk(?:\?[^\s"'<>]*)?"#) {
        for m in re.find_iter(html) {
            consider(m.as_str());
        }
    }
    best.map(|(_, u, n)| (u, n))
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

    fn rel_asset(name: &str, url: &str) -> crate::komi::Asset {
        crate::komi::Asset { name: name.into(), url: url.into(), size: 0 }
    }

    #[test]
    fn pick_apk_asset_prefers_arm64_and_ignores_non_apk() {
        let assets = vec![
            rel_asset("Armory-Setup-2.2.0.exe", "https://github.com/o/r/releases/download/v2.2.0/Armory-Setup-2.2.0.exe"),
            rel_asset("Armory-android-x86_64.apk", "https://github.com/o/r/releases/download/v2.2.0/Armory-android-x86_64.apk"),
            rel_asset("Armory-android-arm64-v8a.apk", "https://github.com/o/r/releases/download/v2.2.0/Armory-android-arm64-v8a.apk"),
            rel_asset("sha256sums.txt", "https://github.com/o/r/releases/download/v2.2.0/sha256sums.txt"),
        ];
        let picked = pick_apk_asset(&assets).expect("should pick apk");
        assert_eq!(picked.name, "Armory-android-arm64-v8a.apk");
        assert!(picked.url.ends_with("/Armory-android-arm64-v8a.apk"));
    }

    #[test]
    fn pick_apk_asset_none_when_no_apk() {
        let assets = vec![rel_asset("App-1.0.msi", "https://example.com/App-1.0.msi")];
        assert!(pick_apk_asset(&assets).is_none());
    }

    #[test]
    fn find_apk_link_from_href_relative_and_absolute() {
        let html = r#"
            <a href="/download">下载</a>
            <a href="/files/demo-2.0.apk">Android 下载</a>
            <a href="https://cdn.example.com/android/demo-2.0-arm64-v8a.apk?v=2">arm64</a>
            <a href="javascript:void(0)">x</a>
        "#;
        let (url, name) = find_apk_link("https://example.com/download", html).expect("apk link");
        assert_eq!(url, "https://cdn.example.com/android/demo-2.0-arm64-v8a.apk?v=2");
        assert_eq!(name, "demo-2.0-arm64-v8a.apk");
    }

    #[test]
    fn find_apk_link_handles_relative_href_only() {
        let html = r#"<a class="dl" href="pkg/MyApp-v3.apk">下载安装包</a>"#;
        let (url, name) = find_apk_link("https://example.com/download.html", html).expect("apk link");
        assert_eq!(url, "https://example.com/pkg/MyApp-v3.apk");
        assert_eq!(name, "MyApp-v3.apk");
    }

    #[test]
    fn find_apk_link_handles_query_filename_and_amp_escape() {
        let html = r#"<a href="https://dl.example.com/get.php?file=app-release.apk&amp;mirror=1">下载</a>"#;
        let (url, name) = find_apk_link("https://example.com/", html).expect("apk link");
        assert_eq!(url, "https://dl.example.com/get.php?file=app-release.apk&mirror=1");
        assert_eq!(name, "app-release.apk");
    }

    #[test]
    fn find_apk_link_none_without_apk() {
        let html = r#"<a href="/download">下载</a><a href="https://github.com/o/r/releases">GitHub</a>"#;
        assert!(find_apk_link("https://example.com/", html).is_none());
    }

        #[test]
    fn adb_helper_no_unrelated_domain_match() {
        // 模拟 ADB 助手 Bing 结果：排名靠前有 adb.org（Asian Development Bank，标题不含 ADB助手）与 CSDN 教程
        let html = r#"<li class="b_algo"><h2><a href="https://www.adb.org/">Asian Development Bank</a></h2></li>
            <li class="b_algo"><h2><a href="https://blog.csdn.net/a/1">ADB安装及使用详解</a></h2></li>"#;
        assert_eq!(parse_homepage_from_bing_html(html, "com.example.adb", "ADB 助手"), None);
        // 包名含 4 位以上品牌段且标题或域名对应时仍可命中
        assert_eq!(
            parse_homepage_from_bing_html(r#"<li class="b_algo"><h2><a href="https://sumatrapdfreader.org/">SumatraPDF</a></h2></li>"#, "com.sumatrapdfreader.app", "SumatraPDF"),
            Some("https://sumatrapdfreader.org/".to_string())
        );
    }
    #[test]
    #[ignore = "联网探针"]
    fn live_homepage_probe_by_env() {
        let name = std::env::var("PROBE_NAME").unwrap_or_else(|_| "ADB 助手".into());
        let pkg = std::env::var("PROBE_PKG").unwrap_or_else(|_| "com.example.adb".into());
        let ag = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(15)).user_agent("Armory-Android-LinkLookup/1.0").build();
        let q = format!("{} 官网", name.trim());
        let url = format!("https://www.bing.com/search?q={}&setlang=zh-Hans&cc=cn", url_encode_query(&q));
        let html = ag.get(&url)
            .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36")
            .set("Accept-Language", "zh-CN,zh;q=0.9")
            .call().unwrap().into_string().unwrap();
        let re = regex::Regex::new(r#"(?s)<h2[^>]*>\s*<a[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#).unwrap();
        eprintln!("=== Bing results for {}", q);
        for cap in re.captures_iter(&html).take(8) {
            let u = clean_homepage_entry_url(&decode_bing_href(&cap[1]));
            eprintln!("  raw_entry={:?} title={}", u, strip_html_tags(&cap[2]));
        }
        let res = parse_homepage_from_bing_html(&html, &pkg, &name);
        eprintln!(">>> picked({},{}) = {:?}", pkg, name, res);
    }
#[test]
        fn komi_store_variants_and_match_rule() {
            let qs = github_search_variants("zed.rainxch.githubstore", "Komi Store");
            assert_eq!(qs, vec!["komistore".to_string(), "Komi Store".to_string(), "Komi".to_string()]);
            // 单词名称只有原连写查询，不增加额外请求
            assert_eq!(github_search_variants("com.example.foo", "MeeTube"), vec!["meetube".to_string()]);
            // match_repo_hit 保守规则不变：精确去连字符同名通过，带 IPA 后缀小星数仓库拒绝
            assert!(match_repo_hit("komi-store/komi-store", 28541, "zed.rainxch.githubstore", "Komi Store"));
            assert!(!match_repo_hit("yjdxl/KomiStore-IPA", 5, "zed.rainxch.githubstore", "Komi Store"));
            assert!(!match_repo_hit("tailor-studio/KomiStore-HarmonyOS", 11, "zed.rainxch.githubstore", "Komi Store"));
        }
        
        #[test]
        #[ignore = "联网验证 GitHub 搜索"]
        fn live_github_lookup_komi_store() {
            let ag = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(15)).user_agent("Armory-Android-LinkLookup/1.0").build();
            match github_lookup(&ag, "zed.rainxch.githubstore", "Komi Store", "") {
                LookupOutcome::Found(g) => {
                    assert_eq!(g.github, "https://github.com/komi-store/komi-store");
                    println!("FOUND {:?}", g);
                }
                other => panic!("expected Found komi-store/komi-store, got {:?}", other),
            }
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
            disc_rev: 0,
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
            disc_rev: 0,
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
        // 精确同名 100+ star 采纳（hakimi 363 star），同名前后缀仓库不采纳
        assert!(match_repo_hit("NLick47/hakimi", 363, "com.hakimi.probe", "Hakimi"));
        assert!(match_repo_hit("NLick47/hakimi", 363, "com.hakimi.probe.debug", "Hakimi-debug"));
        assert!(!match_repo_hit("cli117/antigravity-hakimi", 1000, "com.hakimi.probe", "Hakimi"));
        assert!(!match_repo_hit("someone/hakimi", 99, "com.hakimi.probe", "Hakimi"));
        assert_eq!(github_search_query("com.hakimi.probe.debug", "Hakimi-debug").as_deref(), Some("hakimi"));
    }

    #[test]
    #[ignore]
    fn live_github_lookup_hakimi() {
        let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(20)).build();
        for (pkg, label) in [("com.hakimi.probe", "Hakimi"), ("com.hakimi.probe.debug", "Hakimi-debug")] {
            let out = github_lookup(&agent, pkg, label, "");
            eprintln!("{:?} -> {:?}", label, out);
            match out {
                LookupOutcome::Found(g) => assert_eq!(g.github, "https://github.com/NLick47/hakimi"),
                _ => panic!("expected Found for {}", label),
            }
        }
    }

    #[test]
    #[test]
    fn readme_home_corroboration() {
        assert!(readme_mentions_home("Project site: https://localsend.org/ and docs https://docs.localsend.org", "https://www.localsend.org/"));
        assert!(!readme_mentions_home("# hakimi\n本地 TLS 代理，项目主页 https://github.com/NLick47/hakimi", "https://www.hakimi.ai/"));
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

    #[test]
    fn bing_homepage_parsing_rules() {
        // 抖音：第一个结果就是官网，且不是知乎问答 / B站视频页
        let html = r#"
          <li class="b_algo"><h2><a href="https://www.zhihu.com/question/123">抖音是什么 - 知乎</a></h2></li>
          <li class="b_algo"><h2><a href="https://www.bilibili.com/video/BV1abc">抖音教程 - 哔哩哔哩</a></h2></li>
          <li class="b_algo"><h2><a href="https://www.douyin.com/?utm_source=test">抖音-记录美好生活</a></h2></li>
        "#;
        assert_eq!(
            parse_homepage_from_bing_html(html, "com.ss.android.ugc.aweme", "抖音"),
            Some("https://www.douyin.com/".to_string())
        );

        // 微信：官网根路径 + 平台子域名 qq.com 不误杀
        let html2 = r#"<h2><a href="https://weixin.qq.com/">微信，是一个生活方式</a></h2>"#;
        assert_eq!(
            parse_homepage_from_bing_html(html2, "com.tencent.mm", "微信"),
            Some("https://weixin.qq.com/".to_string())
        );

        // B站：自身官方根域名应放行
        let html3 = r#"<h2><a href="https://www.bilibili.com/">哔哩哔哩弹幕视频网 - bilibili</a></h2>"#;
        assert_eq!(
            parse_homepage_from_bing_html(html3, "tv.danmaku.bili", "哔哩哔哩"),
            Some("https://www.bilibili.com/".to_string())
        );

        // Bing /ck/a 跳转解码
        use base64::Engine as _;
        let target = "https://weixin.qq.com/";
        let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(target.as_bytes());
        let enc = b64.trim_end_matches('=');
        let html4 = format!("<h2><a href=\"https://www.bing.com/ck/a?!&amp;u=a1{}\">微信官网</a></h2>", enc);
        assert_eq!(
            parse_homepage_from_bing_html(&html4, "com.tencent.mm", "微信"),
            Some("https://weixin.qq.com/".to_string())
        );

        // EDM 缩写：腾讯云 EDM 邮件营销产品页不得被当作 App 官网，即使标题带 EDM 且排名第 1
        let edm_html = r#"
          <h2><a href="https://cloud.tencent.com/product/ses?edm=1">腾讯云 EDM 邮件营销服务</a></h2>
          <h2><a href="https://cloud.tencent.com/">腾讯云 - 产业智变</a></h2>
        "#;
        assert_eq!(parse_homepage_from_bing_html(edm_html, "com.demo.edmplayer", "EDM"), None);
        assert!(is_untrusted_home_url("https://cloud.tencent.com/product/ses"));
        assert!(!is_untrusted_home_url("https://edm-player.org/"));
        // 域名本身带品牌词的 EDM 官方站仍可通过
        let edm_ok = r#"<h2><a href="https://edmplayer.com/">EDM Player 官方</a></h2>"#;
        assert_eq!(parse_homepage_from_bing_html(edm_ok, "com.demo.edmplayer", "EDM"), Some("https://edmplayer.com/".to_string()));

        // 1DM+ 真实案例：Bing 前列分别是桌面 Windows IDM（idm.net，非安卓 1DM+）与腾讯云开发者社区文章
        let idm_html = r#"
          <h2><a href="https://www.idm.net/">Internet Download Manager (IDM) 官方中文网站</a></h2>
          <h2><a href="https://cloud.tencent.com/developer/article/1234567">1DM+（原IDM+）_v15.5——安卓下载神器-腾讯云开发者社区</a></h2>
        "#;
        assert_eq!(parse_homepage_from_bing_html(idm_html, "idm.internet.download.manager.plus", "1DM+"), None);
    }

    #[test]
    #[ignore]
    fn live_official_html_probe() {
        let Ok(url) = std::env::var("PROBE_URL") else { return };
        let lv = std::env::var("PROBE_LV").unwrap_or_else(|_| "1.0.0".into());
        let ag = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(20)).user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/122.0").build();
        use std::io::Read;
        let resp = ag.get(&url).call().expect("http get failed");
        let mut buf = Vec::new();
        let mut rd = resp.into_reader().take(800_000);
        rd.read_to_end(&mut buf).unwrap();
        let html = String::from_utf8_lossy(&buf);
        eprintln!("PROBE official version => {:?}", official_latest_version(&html, &lv));
    }

    #[test]
    fn official_version_extraction() {
        // 官网典型页面：script 里带 jQuery 3.7.1，标题/正文带应用新版本 3.9.5
        let html = r#"
          <html><head><title>MeeTube - Fast Video Downloader 3.9.5</title>
          <script>var jq = '3.7.1'; var v = '9.9.9';</script>
          <style>.x { content: "99.0.0"; }</style></head>
          <body><h1>MeeTube</h1><p>Latest Version: v3.9.5</p><a href="/app-release.apk">Download</a></body></html>
        "#;
        assert_eq!(official_latest_version(html, "3.9.0"), Some("3.9.5".to_string()));

        // 页面只有「Android 14」与 SDK 字样，不含新版本：不得误报
        let html2 = r#"<html><body><p>Requires Android 14.0</p><script src="jquery-3.7.1.min.js"></script></body></html>"#;
        assert_eq!(official_latest_version(html2, "3.9.0"), None);

        // 跨主版本更新：version 关键词明确标出 4.0.0，本地 3.9.0 时也能提取
        let html3 = r#"<html><body>Current Version is 4.0.0</body></html>"#;
        assert_eq!(official_latest_version(html3, "3.9.0"), Some("4.0.0".to_string()));

        // meta description 里的版本
        let html4 = r#"<html><head><meta name="description" content="Download App 1.2.7 now"></head><body></body></html>"#;
        assert_eq!(official_latest_version(html4, "1.2.5"), Some("1.2.7".to_string()));

        // 正文无版本，仅下载按钮 href 文件名带版本
        let html5 = r#"<html><body><h1>MyApp</h1><a href="https://cdn.example.com/dl/MyApp-4.2.1-arm64.apk">下载 APK</a></body></html>"#;
        assert_eq!(official_latest_version(html5, "4.1.0"), Some("4.2.1".to_string()));

        // 正文无版本，仅内联 JSON "version" 字段
        let html6 = r#"<html><body><script>window.__DATA__={"appName":"MyApp","version":"5.0.2"};</script></body></html>"#;
        assert_eq!(official_latest_version(html6, "5.0.0"), Some("5.0.2".to_string()));
    }

    #[test]
    #[ignore]
    fn live_latest_release_probe() {
        let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(15)).build();
        eprintln!("LATEST meetube => {:?}", crate::komi::latest_release(&agent, "yashoncode/meetube", "").map(|r| (r.tag.clone(), r.html_url.clone())));
        eprintln!("LATEST shizuku => {:?}", crate::komi::latest_release(&agent, "RikkaApps/Shizuku", "").map(|r| r.tag.clone()));
    }

    #[test]
    #[ignore]
    fn live_bing_homepage_probe() {
        let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(15)).build();
        let cases = [
            ("com.ss.android.ugc.aweme", "抖音"),
            ("com.tencent.mm", "微信"),
            ("com.zhihu.android", "知乎"),
            ("com.sina.weibo", "微博"),
            ("tv.danmaku.bili", "哔哩哔哩"),
            ("com.xingin.xhs", "小红书"),
            ("com.android.chrome", "Google Chrome"),
            ("org.videolan.vlc", "VLC"),
            ("com.taobao.taobao", "淘宝"),
        ];
        for (pkg, name) in cases {
            let r = web_homepage_lookup(&agent, pkg, name);
            eprintln!("PROBE {} {} => {:?}", pkg, name, r);
            std::thread::sleep(std::time::Duration::from_millis(1200));
        }
    }
}