//! 内嵌 Komi Store（GitHub 应用发现 / 安装）：
//! 搜索 GitHub 上带安装包的仓库 → 自动挑选 Windows 资产 → 走多线程 + 镜像加速下载并启动安装，
//! 安装记录保存在 %APPDATA%\SoftwareHub\komi.json。

use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const API: &str = "https://api.github.com";
/// 原版 Komi Store 后台搜索索引（带安装包仓库索引）：搜索页优先用它，失败时再回退 GitHub Search
pub const BACKEND: &str = "https://api.github-store.org/v1";

/// 翻译错误前缀：MyMemory 今日免费额度耗尽（HTTP 429 + quota 警告）
pub const QUOTA_MARK: &str = "额度已用完：";
/// 翻译错误前缀：MyMemory 瞬时请求限流（HTTP 429，非当日额度耗尽）
pub const RATE_MARK: &str = "请求频繁：";

/// 当前 Unix 时间戳（秒）
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 是否为「今日免费额度已用完」错误（需长时间暂停自动翻译）
pub fn is_quota_error(e: &str) -> bool {
    e.contains(QUOTA_MARK) || e.to_ascii_uppercase().contains("MYMEMORY WARNING")
}

/// 是否为瞬时限流错误（短暂暂停后恢复）
pub fn is_rate_error(e: &str) -> bool {
    e.contains(RATE_MARK)
}

/// 文本级翻译缓存：key = `scope:fnv1a64(归一化原文)` → 中文译文，持久化在 `%APPDATA%\SoftwareHub\translate_cache.json`。
/// 按原文而不是仓库名缓存：fork / 镜像 / 多个仓库共用同一段简介或 Release 说明时只调用一次翻译接口；
/// 缓存命中不消耗 MyMemory 额度，额度用完暂停期间也能直接出译文。
pub type TrCache = std::collections::HashMap<String, String>;

/// 归一化原文：去首尾空白，换行 / 连续空白折叠为单个空格
pub fn norm_text(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 64 位 FNV-1a（稳定、跨版本一致，适合做缓存键）
pub fn fnv1a64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// 文本翻译缓存键：`scope` 区分用途（desc = 简介，md = README / RELEASE 说明）
pub fn tr_key(scope: &str, text: &str) -> String {
    format!("{}:{:016x}", scope, fnv1a64(&norm_text(text)))
}

pub fn load_tr_cache() -> TrCache {
    let p = crate::util::appdata_dir().join("translate_cache.json");
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_tr_cache(cache: &TrCache) {
    let p = crate::util::appdata_dir().join("translate_cache.json");
    if let Ok(s) = serde_json::to_string(cache) {
        let _ = std::fs::write(p, s);
    }
}

/// Komi Store 侧栏「平台」筛选项（与 Komi Store 原版一致：单选，全部 / Android / Windows / macOS / Linux）
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FeedPlatform {
    #[default]
    All,
    Android,
    Windows,
    Macos,
    Linux,
}

impl FeedPlatform {
    pub const ALL: [FeedPlatform; 5] = [
        FeedPlatform::All,
        FeedPlatform::Android,
        FeedPlatform::Windows,
        FeedPlatform::Macos,
        FeedPlatform::Linux,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FeedPlatform::All => "全部",
            FeedPlatform::Android => "Android",
            FeedPlatform::Windows => "Windows",
            FeedPlatform::Macos => "macOS",
            FeedPlatform::Linux => "Linux",
        }
    }

    /// GitHub topic 过滤词；「全部」不限平台
    pub fn topic(self) -> Option<&'static str> {
        match self {
            FeedPlatform::All => None,
            FeedPlatform::Android => Some("android"),
            FeedPlatform::Windows => Some("windows"),
            FeedPlatform::Macos => Some("macos"),
            FeedPlatform::Linux => Some("linux"),
        }
    }

    /// 后台搜索接口的平台参数；「全部」不传
    pub fn slug(self) -> Option<&'static str> {
        match self {
            FeedPlatform::All => None,
            FeedPlatform::Android => Some("android"),
            FeedPlatform::Windows => Some("windows"),
            FeedPlatform::Macos => Some("macos"),
            FeedPlatform::Linux => Some("linux"),
        }
    }

    /// assets/plat_<key>.rgba（32×32 白色蒙版）的内嵌图标键；「全部」不带图标
    pub fn icon_key(self) -> Option<&'static str> {
        match self {
            FeedPlatform::All => None,
            FeedPlatform::Android => Some("android"),
            FeedPlatform::Windows => Some("windows"),
            FeedPlatform::Macos => Some("macos"),
            FeedPlatform::Linux => Some("linux"),
        }
    }

    /// 本机平台（默认选中项，与 Komi Store 默认跟随当前平台一致）
    pub fn current() -> FeedPlatform {
        if cfg!(target_os = "android") {
            FeedPlatform::Android
        } else if cfg!(target_os = "windows") {
            FeedPlatform::Windows
        } else if cfg!(target_os = "macos") {
            FeedPlatform::Macos
        } else {
            FeedPlatform::Linux
        }
    }
}

/// Komi Store 侧栏「分类」筛选项（与 Komi Store 原版 FeedCategory 一一对应：单选）
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FeedCategory {
    #[default]
    All,
    Ai,
    Privacy,
    Networking,
    Media,
    Social,
    Reading,
    Tools,
}

impl FeedCategory {
    pub const ALL: [FeedCategory; 8] = [
        FeedCategory::All,
        FeedCategory::Ai,
        FeedCategory::Privacy,
        FeedCategory::Networking,
        FeedCategory::Media,
        FeedCategory::Social,
        FeedCategory::Reading,
        FeedCategory::Tools,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FeedCategory::All => "全部",
            FeedCategory::Ai => "人工智能",
            FeedCategory::Privacy => "隐私",
            FeedCategory::Networking => "网络",
            FeedCategory::Media => "媒体",
            FeedCategory::Social => "社交",
            FeedCategory::Reading => "阅读",
            FeedCategory::Tools => "工具",
        }
    }

    /// 对应 Komi Store 分类的关键词（纯关键词匹配名称 / 简介 / topics，比 `topic:` 覆盖面更广；
    /// 与平台 topic 叠加时分类如 社交 / 阅读 也能稳定出结果）
    pub fn keyword(self) -> Option<&'static str> {
        match self {
            FeedCategory::All => None,
            FeedCategory::Ai => Some("ai"),
            FeedCategory::Privacy => Some("privacy"),
            FeedCategory::Networking => Some("network"),
            FeedCategory::Media => Some("media"),
            FeedCategory::Social => Some("social"),
            FeedCategory::Reading => Some("reader"),
            FeedCategory::Tools => Some("utilities"),
        }
    }
}

/// 侧栏平台 + 分类 + 搜索框 → GitHub Search 查询串（与 Komi Store 发现流一致：平台、分类均为单选并可叠加搜索）
/// 注意：搜索框带关键词时界面改走 `keyword_search_page`（原版后台索引 + GitHub 整词兜底），
/// 不再用这里的 `topic:` / `stars:>N` 叠加——那会把同名 fork 众多的关键词筛到只剩个位数。
pub fn feed_query(platform: FeedPlatform, category: FeedCategory, query: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let text = query.trim();
    let mut constraints = 0usize;
    if !text.is_empty() {
        parts.push(text.to_string());
        constraints += 1;
    }
    if let Some(kw) = category.keyword() {
        parts.push(kw.to_string());
        constraints += 1;
    }
    if let Some(t) = platform.topic() {
        parts.push(format!("topic:{}", t));
        constraints += 1;
    }
    // 约束越多命中越少，星标门槛逐级放宽；全部平台 + 全部分类且无关键词时用高星门槛兜底
    let stars = match constraints {
        0 => 1000,
        1 => 100,
        2 => 10,
        _ => 5,
    };
    parts.push(format!("stars:>{}", stars));
    parts.push("archived:false".into());
    parts.join(" ")
}

/// Komi Store 排行榜（原版 Top Charts 的 ChartTab）：趋势 / 新发布 / 热门 三个榜单
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RankChart {
    #[default]
    Trending,
    Releases,
    Popular,
}

impl RankChart {
    pub const ALL: [RankChart; 3] = [RankChart::Trending, RankChart::Releases, RankChart::Popular];

    pub fn label(self) -> &'static str {
        match self {
            RankChart::Trending => "趋势",
            RankChart::Releases => "新发布",
            RankChart::Popular => "热门",
        }
    }

    /// 榜单口径说明（一行提示，写在榜单 chip 旁边）
    pub fn rule(self) -> &'static str {
        match self {
            RankChart::Trending => "近 30 天有更新 · ★ > 50 · 按星标排序",
            RankChart::Releases => "近 14 天有更新 · ★ > 10 · 按最近更新排序",
            RankChart::Popular => "创建满 6 个月 · 近一年仍维护 · ★ > 1000 · 按星标排序",
        }
    }

    /// 演示参数 `--demo-komi-rank=trending|releases|popular` 的解析
    pub fn from_key(s: &str) -> Option<RankChart> {
        match s.trim().to_ascii_lowercase().as_str() {
            "trending" | "趋势" => Some(RankChart::Trending),
            "releases" | "new" | "新发布" => Some(RankChart::Releases),
            "popular" | "热门" => Some(RankChart::Popular),
            _ => None,
        }
    }
}

/// 排行榜查询串（复刻 Komi Store Top Charts 的三个榜单口径，叠加侧栏平台 topic 过滤）
pub fn rank_query(chart: RankChart, platform: FeedPlatform) -> String {
    let base = match chart {
        // 趋势：近 30 天有推送、星标 > 50，按星标降序
        RankChart::Trending => format!("stars:>50 archived:false pushed:>={}", crate::util::date_days_ago(30)),
        // 新发布：近 14 天有推送、星标 > 10，按最近更新降序
        RankChart::Releases => format!("stars:>10 archived:false pushed:>={}", crate::util::date_days_ago(14)),
        // 热门：创建满 6 个月、近一年仍维护、星标 > 1000，按星标降序
        RankChart::Popular => format!(
            "stars:>1000 archived:false created:<{} pushed:>={}",
            crate::util::date_days_ago(180),
            crate::util::date_days_ago(365)
        ),
    };
    match platform.topic() {
        Some(t) => format!("{} topic:{}", base, t),
        None => base,
    }
}

/// 排行榜排序字段：新发布按最近更新（updated），趋势 / 热门按星标（stars）
pub fn rank_sort(chart: RankChart) -> &'static str {
    match chart {
        RankChart::Releases => "updated",
        RankChart::Trending | RankChart::Popular => "stars",
    }
}

/// 解析 ISO 8601 时间（如 `2026-12-25T10:00:00Z`）为 Unix 秒
fn parse_iso_secs(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.len() < 19 || s.as_bytes().get(4) != Some(&b'-') || s.as_bytes().get(7) != Some(&b'-') {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let mo: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    let h: i64 = s.get(11..13)?.parse().ok()?;
    let mi: i64 = s.get(14..16)?.parse().ok()?;
    let se: i64 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let days = days_from_civil(y, mo, d);
    Some((days * 86400 + h * 3600 + mi * 60 + se).max(0) as u64)
}

/// Howard Hinnant 的 days_from_civil 算法（公历 → 1970-01-01 起的天数）
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// 距今多少天（用于「新发布」榜单卡片的新品角标；解析失败返回极大值 = 不显示）
pub fn days_since_iso(iso: &str) -> u64 {
    match parse_iso_secs(iso) {
        Some(t) => unix_now().saturating_sub(t) / 86400,
        None => u64::MAX,
    }
}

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
    /// 翻译服务额度耗尽后自动翻译的暂停截止时间（Unix 秒；0 = 未暂停）
    pub translate_paused_until: u64,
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
        Err(ureq::Error::Status(429, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            return Err(rate_or_quota_msg(&body));
        }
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
    if status == 429 {
        return Err(rate_or_quota_msg(&body));
    }
    if status != 200 && status != 0 {
        let detail = v.get("responseDetails").and_then(|x| x.as_str()).unwrap_or("").to_string();
        return Err(format!("翻译服务返回 {}：{}", status, detail));
    }
    if out.is_empty() || out.to_uppercase().contains("MYMEMORY WARNING") {
        return Err(format!(
            "{}MyMemory 今日免费翻译额度已用完，约 24 小时后恢复（已缓存的译文不受影响）；也可以在设置里关闭自动翻译",
            QUOTA_MARK
        ));
    }
    Ok(out)
}

/// MyMemory 返回 429 时区分「当日免费额度耗尽」与「瞬时请求限流」
fn rate_or_quota_msg(body: &str) -> String {
    let up = body.to_ascii_uppercase();
    let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    if up.contains("MYMEMORY WARNING") || up.contains("USED ALL AVAILABLE") || compact.contains("\"responseStatus\":429") {
        format!(
            "{}MyMemory 今日免费翻译额度已用完，约 24 小时后恢复（已缓存的译文不受影响）；也可以在设置里关闭自动翻译",
            QUOTA_MARK
        )
    } else {
        format!(
            "{}MyMemory 返回 HTTP 429（免费接口请求限流），稍后会自动重试",
            RATE_MARK
        )
    }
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
    let mut calls = 0usize;
    let mut flush = |buf: &mut String, out: &mut String| -> Result<(), String> {
        if buf.trim().is_empty() {
            buf.clear();
            return Ok(());
        }
        // 连续分段之间稍作间隔，避免触发 MyMemory 的瞬时请求限流
        if calls > 0 {
            std::thread::sleep(Duration::from_millis(650));
        }
        calls += 1;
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

fn raw_repo_to_repo(raw: RawRepo) -> Repo {
    Repo {
        full_name: raw.full_name,
        name: raw.name,
        description: raw.description.unwrap_or_default().replace('\n', " "),
        html_url: raw.html_url,
        stars: raw.stargazers_count,
        language: raw.language.unwrap_or_default(),
        topics: raw.topics,
        pushed_at: raw.pushed_at,
    }
}

fn parse_repo_array(body: &str) -> Result<Vec<Repo>, String> {
    let arr: Vec<serde_json::Value> = serde_json::from_str(body).map_err(|e| format!("解析仓库列表失败: {}", e))?;
    let mut out = Vec::new();
    for it in arr {
        if let Ok(raw) = serde_json::from_value::<RawRepo>(it) {
            out.push(raw_repo_to_repo(raw));
        }
    }
    Ok(out)
}

/// 读取当前 GitHub 令牌对应账号的列表接口（分页）：返回 (仓库列表, 是否有下一页)
fn github_user_page(agent: &ureq::Agent, token: &str, url: &str) -> Result<(Vec<Repo>, bool), String> {
    if token.trim().is_empty() {
        return Err("GitHub 尚未登录，请先到「设置 → Komi 商店」填写 GitHub 令牌".into());
    }
    match with_auth(agent.get(url), token).call() {
        Ok(resp) => {
            let link = resp.header("link").unwrap_or("").to_string();
            let body = resp.into_string().map_err(|e| format!("读取响应失败: {}", e))?;
            let repos = parse_repo_array(&body)?;
            let has_more = link.contains("rel=\"next\"");
            Ok((repos, has_more))
        }
        Err(ureq::Error::Status(401, _)) => Err("GitHub 登录态无效或令牌已过期，请到「设置 → Komi 商店」重新填写".into()),
        Err(ureq::Error::Status(code, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            Err(status_msg(code, &body))
        }
        Err(e) => Err(format!("网络请求失败: {}", e)),
    }
}

/// 当前 GitHub 账号已 Star 的仓库（按 Star 时间倒序，每页 100 个）
pub fn user_starred(agent: &ureq::Agent, token: &str, page: usize) -> Result<(Vec<Repo>, bool), String> {
    let url = format!("{}/user/starred?per_page=100&sort=created&direction=desc&page={}", API, page.max(1));
    github_user_page(agent, token, &url)
}

/// 当前 GitHub 账号可访问的仓库（自己的 / 协作 / 组织仓库，按最近更新倒序，每页 100 个）
pub fn user_repos(agent: &ureq::Agent, token: &str, page: usize) -> Result<(Vec<Repo>, bool), String> {
    let url = format!(
        "{}/user/repos?per_page=100&sort=updated&direction=desc&affiliation=owner,collaborator,organization_member&page={}",
        API,
        page.max(1)
    );
    github_user_page(agent, token, &url)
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
        out.push(raw_repo_to_repo(raw));
    }
    if out.is_empty() {
        if page > 1 {
            return Ok((Vec::new(), false));
        }
        return Err("没有搜到仓库，换个关键词或切换平台 / 分类试试".into());
    }
    let has_more = page * 24 < total.min(960);
    Ok((out, has_more))
}

/// 关键词搜索的 GitHub 兜底查询串（复刻原版 Komi Store 搜索页）：
/// 整词加引号只在名称 / 简介里匹配，包含 fork、不设星标门槛，也不叠加平台 topic / 分类词
/// （否则像 Wireless-Device-Battery-Monitor-CN 这类 fork 众多的仓库会被筛到只剩 1 个）。
pub fn keyword_query(query: &str) -> String {
    let clean = query.trim().replace('"', " ");
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("\"{}\" in:name,description archived:false fork:true", clean)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackendRepo {
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    stargazers_count: u64,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    topics: Option<Vec<String>>,
    #[serde(default)]
    pushed_at: Option<String>,
    #[serde(default)]
    latest_release_date: Option<String>,
}

/// 原版 Komi Store 后台索引搜索一页：平台按「有无该平台安装包」过滤（不是 GitHub topic），
/// 同名的 fork / 多语言版本都会列出来
fn backend_search_page(
    agent: &ureq::Agent,
    query: &str,
    platform: FeedPlatform,
    token: &str,
    page: usize,
    per_page: usize,
) -> Result<(Vec<Repo>, bool), String> {
    let offset = (page.max(1) - 1) * per_page;
    let mut url = format!(
        "{}/search?q={}&limit={}&offset={}",
        BACKEND,
        urlenc(query.trim()),
        per_page,
        offset
    );
    if let Some(slug) = platform.slug() {
        url.push_str(&format!("&platform={}", slug));
    }
    let mut req = agent.get(&url).set("Accept", "application/json");
    let t = token.trim();
    if !t.is_empty() {
        req = req.set("X-GitHub-Token", t);
    }
    let v = call_json(req)?;
    let total = v.get("totalHits").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
    let items = v.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for it in items {
        let Ok(raw) = serde_json::from_value::<BackendRepo>(it) else {
            continue;
        };
        if raw.full_name.trim().is_empty() {
            continue;
        }
        let pushed = raw
            .pushed_at
            .filter(|s| !s.trim().is_empty())
            .or(raw.latest_release_date)
            .unwrap_or_default();
        out.push(Repo {
            full_name: raw.full_name,
            name: raw.name,
            description: raw.description.unwrap_or_default().replace('\n', " "),
            html_url: raw.html_url,
            stars: raw.stargazers_count,
            language: raw.language.unwrap_or_default(),
            topics: raw.topics.unwrap_or_default(),
            pushed_at: pushed,
        });
    }
    let has_more = !out.is_empty() && offset + out.len() < total;
    Ok((out, has_more))
}

/// 关键词搜索一页（复刻原版 Komi Store 搜索页）：
/// 先走原版后台索引搜索，接口不可用时回退 GitHub Search 的整词查询。
pub fn keyword_search_page(
    agent: &ureq::Agent,
    query: &str,
    platform: FeedPlatform,
    token: &str,
    page: usize,
) -> Result<(Vec<Repo>, bool), String> {
    let page = page.max(1);
    match backend_search_page(agent, query, platform, token, page, 24) {
        Ok((repos, more)) => {
            if repos.is_empty() && !more && page == 1 {
                Err("没有搜到仓库，换个关键词或切换平台试试".into())
            } else {
                Ok((repos, more))
            }
        }
        Err(_) => {
            let q = keyword_query(query);
            search_page(agent, &q, token, "stars", page)
        }
    }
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
    if cfg!(target_os = "android") {
        "Android"
    } else if cfg!(target_os = "windows") {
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
    if n.ends_with(".apk") || n.ends_with(".aab") || n.ends_with(".apks") || n.contains("android") {
        return "Android";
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

/// 从 Release 资产里挑最适合 Android 手机安装的 APK（arm64 优先 > 通用 > 32 位；跳过 .aab 与校验文件），返回下标
pub fn pick_android_asset(assets: &[Asset]) -> Option<usize> {
    let mut best: Option<(i32, usize)> = None;
    for (i, a) in assets.iter().enumerate() {
        let n = a.name.to_lowercase();
        if is_aux_asset(&n) {
            continue;
        }
        // .aab 不能直接安装，.apks 是分包集合，都跳过
        if n.ends_with(".aab") || n.ends_with(".apks") || n.ends_with(".obb") {
            continue;
        }
        if !n.ends_with(".apk") {
            continue;
        }
        let mut score = 10i32;
        if n.contains("arm64") || n.contains("aarch64") || n.contains("arm64-v8a") || n.contains("v8a") {
            score += 8;
        } else if n.contains("universal") || n.contains("allabi") || n.contains("noarch") {
            score += 5;
        } else if n.contains("x86_64") || n.contains("x64") {
            score += 4;
        } else if n.contains("armeabi") || n.contains("armv7") || n.contains("v7a") || n.contains("arm32") {
            score += 2;
        } else if n.contains("x86") {
            score += 1;
        }
        if n.contains("release") || n.contains("signed") {
            score += 2;
        }
        if n.contains("debug") || n.contains("symbol") || n.contains("beta") {
            score -= 2;
        }
        match best {
            Some((bs, _)) if bs >= score => {}
            _ => best = Some((score, i)),
        }
    }
    best.map(|b| b.1)
}

/// 某个平台内推荐的资产下标：Windows 用全局 pick_asset，Android 用 pick_android_asset；
/// 其他平台取第一个有效资产
pub fn recommend_in(assets: &[Asset], platform: &str) -> Option<usize> {
    if platform == "Windows" {
        return pick_asset(assets);
    }
    if platform == "Android" {
        return pick_android_asset(assets);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 关键词搜索的兜底查询串必须整词加引号、包含 fork、且不叠加星标 / topic 门槛
    #[test]
    fn keyword_query_quotes_phrase_and_keeps_forks() {
        let q = keyword_query("  Wireless-Device-Battery-Monitor-CN ");
        assert_eq!(
            q,
            "\"Wireless-Device-Battery-Monitor-CN\" in:name,description archived:false fork:true"
        );
        assert!(!q.contains("stars:"));
        assert!(!q.contains("topic:"));
    }

    /// 实网回归：该关键词在 Windows 平台应像原版 Komi Store 一样返回一批仓库并支持翻页
    #[test]
    #[ignore = "需要联网访问 api.github-store.org / api.github.com"]
    fn live_keyword_search_lists_many_forks() {
        let ag = agent();
        let (repos, more) = keyword_search_page(&ag, "Wireless-Device-Battery-Monitor-CN", FeedPlatform::Windows, "", 1)
            .expect("关键词搜索应返回结果");
        eprintln!("count={} has_more={} first={}", repos.len(), more, repos[0].full_name);
        assert!(repos.len() >= 10, "应像原版一样返回一批同名项目，实际 {}", repos.len());
        assert!(more);
        assert!(repos.iter().any(|r| r.full_name.contains("Wireless-Device-Battery-Monitor-CN")));
        let (page2, _) = keyword_search_page(&ag, "Wireless-Device-Battery-Monitor-CN", FeedPlatform::Windows, "", 2)
            .expect("第 2 页应返回结果");
        assert!(!page2.is_empty());
        assert!(page2.iter().all(|r| !repos.iter().any(|x| x.full_name == r.full_name)));
    }
}
