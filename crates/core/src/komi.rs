//! 内嵌 Komi Store（GitHub 应用发现 / 安装）：
//! 搜索 GitHub 上带安装包的仓库 → 自动挑选 Windows 资产 → 走多线程 + 镜像加速下载并启动安装，
//! 安装记录保存在 %APPDATA%\SoftwareHub\komi.json。

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

pub const API: &str = "https://api.github.com";
/// 原版 Komi Store 后台搜索索引（带安装包仓库索引）：搜索页优先用它，失败时再回退 GitHub Search
pub const BACKEND: &str = "https://api.github-store.org/v1";
/// SKILLS（GitHub）仓库查询类型固定使用的 GitHub topic
pub const AGENT_SKILLS_TOPIC: &str = "agent-skills";

/// 仓库查询类型：Komi Store 应用 / SKILLS（GitHub）agent-skills 仓库
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum QueryKind {
    #[default]
    Apps,
    AgentSkills,
}

impl QueryKind {
    pub fn is_skills(self) -> bool {
        self == QueryKind::AgentSkills
    }

    /// 解析桥接参数：`agent-skills` → AgentSkills，其余 → Apps
    pub fn from_key(s: &str) -> QueryKind {
        if s.trim().eq_ignore_ascii_case(AGENT_SKILLS_TOPIC) {
            QueryKind::AgentSkills
        } else {
            QueryKind::Apps
        }
    }
}

/// SKILLS（GitHub）仓库专属分类：在 `topic:agent-skills` 基础上叠加 GitHub 关键词组合过滤，
/// 与 Komi Store 应用的 `FeedCategory` 相互独立
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum SkillCategory {
    #[default]
    All,
    Coding,
    Agents,
    Mcp,
    Design,
    Media,
    Writing,
    Data,
    Security,
    Office,
    Business,
}

impl SkillCategory {
    pub const ALL: [SkillCategory; 11] = [
        SkillCategory::All,
        SkillCategory::Coding,
        SkillCategory::Agents,
        SkillCategory::Mcp,
        SkillCategory::Design,
        SkillCategory::Media,
        SkillCategory::Writing,
        SkillCategory::Data,
        SkillCategory::Security,
        SkillCategory::Office,
        SkillCategory::Business,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SkillCategory::All => "全部",
            SkillCategory::Coding => "编程开发",
            SkillCategory::Agents => "智能体",
            SkillCategory::Mcp => "MCP 工具",
            SkillCategory::Design => "设计创意",
            SkillCategory::Media => "影音创作",
            SkillCategory::Writing => "写作内容",
            SkillCategory::Data => "数据研究",
            SkillCategory::Security => "安全审计",
            SkillCategory::Office => "办公效率",
            SkillCategory::Business => "金融商业",
        }
    }

    /// 解析界面 / 桥接传入的分类：既接受中文标签，也接受英文 key
    pub fn from_label(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "全部" | "all" => SkillCategory::All,
            "编程开发" | "coding" | "code" => SkillCategory::Coding,
            "智能体" | "agents" | "agent" => SkillCategory::Agents,
            "mcp 工具" | "mcp工具" | "mcp" | "tools" => SkillCategory::Mcp,
            "设计创意" | "design" => SkillCategory::Design,
            "影音创作" | "media" | "video" => SkillCategory::Media,
            "写作内容" | "writing" => SkillCategory::Writing,
            "数据研究" | "data" | "research" => SkillCategory::Data,
            "安全审计" | "security" => SkillCategory::Security,
            "办公效率" | "office" | "productivity" => SkillCategory::Office,
            "金融商业" | "business" | "finance" => SkillCategory::Business,
            _ => SkillCategory::All,
        }
    }

    /// GitHub Search 分类词：全部返回 None；其余为在 `topic:agent-skills` 之上叠加的 OR 关键词组合
    /// （实测这些组合在 agent-skills 仓库中均有充足命中，且 GitHub Search 支持普通词 OR，不支持 topic: 的 OR）
    pub fn qualifier(self) -> Option<&'static str> {
        match self {
            SkillCategory::All => None,
            SkillCategory::Coding => Some("(coding OR developer OR code-review OR claude-code OR codex OR cursor)"),
            SkillCategory::Agents => Some("(agents OR agentic OR multi-agent OR llm OR prompt)"),
            SkillCategory::Mcp => Some("(mcp OR cli OR plugin OR tool)"),
            SkillCategory::Design => Some("(design OR figma OR animation OR motion)"),
            SkillCategory::Media => Some("(video OR audio OR ffmpeg OR image)"),
            SkillCategory::Writing => Some("(writing OR copywriting OR markdown OR docs)"),
            SkillCategory::Data => Some("(data OR analytics OR research OR sql)"),
            SkillCategory::Security => Some("(security OR audit OR pentest)"),
            SkillCategory::Office => Some("(pdf OR office OR email OR spreadsheet OR productivity OR notes)"),
            SkillCategory::Business => Some("(finance OR trading OR business OR marketing OR seo)"),
        }
    }
}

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
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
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
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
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

    /// 对应 Komi Store 分类的关键词（仅在后台不可用时给 GitHub 搜索兜底用）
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

    /// 与原版 Komi Store `FeedCategory.topicCodes` 完全一致：后台返回的仓库带 topicCodes，
    /// 发现流按它在前端本地筛选分类（不是改搜索词）
    pub fn topic_codes(self) -> &'static [&'static str] {
        match self {
            FeedCategory::All => &[],
            FeedCategory::Ai => &["ai"],
            FeedCategory::Privacy => &["privacy", "security"],
            FeedCategory::Networking => &["networking", "browser", "messaging"],
            FeedCategory::Media => &["audio", "video", "photo"],
            FeedCategory::Social => &["social"],
            FeedCategory::Reading => &["reader", "notes"],
            FeedCategory::Tools => &["launcher", "backup", "self-hosted"],
        }
    }

    /// 等价于原版 `FeedCategory.matches(codes)`：全部分类放行，其余按 topicCodes 任一命中
    pub fn matches_codes(self, codes: &[String]) -> bool {
        if self == FeedCategory::All {
            return true;
        }
        if codes.is_empty() {
            return false;
        }
        let wanted = self.topic_codes();
        codes.iter().any(|c| wanted.contains(&c.to_ascii_lowercase().as_str()))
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

/// 按查询类型生成发现流查询串：AgentSkills 固定 `topic:agent-skills`，叠加 SKILLS 分类词
/// （应用平台 / 应用分类不参与过滤）；无关键词且全部分类取 ★>100，按分类筛选取 ★>20，带关键词放宽到 ★>5
pub fn feed_query_for(
    kind: QueryKind,
    platform: FeedPlatform,
    category: FeedCategory,
    skill_category: SkillCategory,
    query: &str,
) -> String {
    if kind.is_skills() {
        let text = query.trim();
        let mut parts: Vec<String> = Vec::new();
        if !text.is_empty() {
            parts.push(text.to_string());
        }
        parts.push(format!("topic:{}", AGENT_SKILLS_TOPIC));
        if let Some(q) = skill_category.qualifier() {
            parts.push(q.to_string());
        }
        let stars = if !text.is_empty() {
            5
        } else if skill_category == SkillCategory::All {
            100
        } else {
            20
        };
        parts.push(format!("stars:>{}", stars));
        parts.push("archived:false".into());
        return parts.join(" ");
    }
    feed_query(platform, category, query)
}

/// Komi Store 排行榜（原版 Top Charts 的 ChartTab）：趋势 / 新发布 / 热门 三个榜单
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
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

/// 按查询类型生成排行榜查询串：AgentSkills 用 `topic:agent-skills` 替换侧栏平台 topic，
/// 并按 SKILLS 分类叠加关键词（按分类筛选时「热门」榜单放宽星标门槛，避免窄分类空榜）
pub fn rank_query_for(
    kind: QueryKind,
    chart: RankChart,
    platform: FeedPlatform,
    skill_category: SkillCategory,
) -> String {
    if kind.is_skills() {
        let by_cat = skill_category != SkillCategory::All;
        let base = match chart {
            RankChart::Trending => format!("stars:>{} archived:false pushed:>={}", if by_cat { 20 } else { 50 }, crate::util::date_days_ago(30)),
            RankChart::Releases => format!("stars:>10 archived:false pushed:>={}", crate::util::date_days_ago(14)),
            RankChart::Popular => format!(
                "stars:>{} archived:false created:<{} pushed:>={}",
                if by_cat { 100 } else { 1000 },
                crate::util::date_days_ago(180),
                crate::util::date_days_ago(365)
            ),
        };
        let mut parts = vec![base, format!("topic:{}", AGENT_SKILLS_TOPIC)];
        if let Some(q) = skill_category.qualifier() {
            parts.push(q.to_string());
        }
        return parts.join(" ");
    }
    rank_query(chart, platform)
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
    /// GitHub 仓库 ID（原版后台去重 / 合并榜单用）
    pub id: u64,
    pub full_name: String,
    pub name: String,
    pub description: String,
    pub html_url: String,
    pub stars: u64,
    pub language: String,
    pub topics: Vec<String>,
    /// 原版后台的分类编码（ai / privacy / networking / ...），发现流分类按它筛选
    pub topic_codes: Vec<String>,
    pub pushed_at: String,
    /// 创作者头像 URL（对齐原版 owner.avatarUrl）
    pub owner_avatar: String,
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

/// 拉取单个 GitHub 仓库的基础信息（简介 / 星数 / 头像等），用于从本机软件跳入 Komi Store 详情时补全伪 Repo 简介
pub fn repo_info(agent: &ureq::Agent, full_name: &str, token: &str) -> Result<Repo, String> {
    let full = full_name.trim();
    if full.is_empty() || !full.contains('/') {
        return Err("仓库名格式不正确".into());
    }
    let url = format!("{}/repos/{}", API, full);
    let resp = with_auth(agent.get(&url), token).call().map_err(|e| match e {
        ureq::Error::Status(c, r) => status_msg(c, &r.into_string().unwrap_or_default()),
        other => format!("网络请求失败: {}", other),
    })?;
    let body = resp.into_string().map_err(|e| format!("读取仓库信息失败: {}", e))?;
    let raw: RawRepo = serde_json::from_str(&body).map_err(|e| format!("解析仓库信息失败: {}", e))?;
    Ok(raw_repo_to_repo(raw))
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
    if mostly_cjk(t) {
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

/// 判断文本是否以中文为主：先剥离代码块、行内代码、URL 与 HTML 标签（避免徽章/链接稀释比例），
/// 再要求汉字数 ≥8 且占剩余非空白字符 ≥12%（兼容含英文专有名词的中文 README）。
pub fn mostly_cjk(s: &str) -> bool {
    let (cjk, total) = cjk_stats(s);
    (cjk >= 8 && cjk * 25 >= total * 3) || (cjk >= 500 && cjk * 100 >= total * 6)
}

fn cjk_stats(s: &str) -> (usize, usize) {
    let mut cleaned = String::with_capacity(s.len().min(40_000));
    let mut in_fence = false;
    for line in s.lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            cleaned.push('\n');
            continue;
        }
        if in_fence {
            continue;
        }
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '`' {
                for c2 in chars.by_ref() {
                    if c2 == '`' { break; }
                }
                continue;
            }
            if c == '<' {
                if let Some(&p) = chars.peek() {
                    if p.is_ascii_alphabetic() || p == '/' || p == '!' {
                        for c2 in chars.by_ref() {
                            if c2 == '>' { break; }
                        }
                        continue;
                    }
                }
            }
            if c == 'h' {
                let rest: String = chars.clone().take(8).collect();
                if rest.starts_with("ttp://") || rest.starts_with("tps://") {
                    for c2 in chars.by_ref() {
                        if c2.is_whitespace() || c2 == ')' || c2 == ']' || c2 == '<' || c2 == '>' { break; }
                    }
                    continue;
                }
            }
            cleaned.push(c);
        }
        cleaned.push('\n');
    }
    let mut cjk = 0usize;
    let mut total = 0usize;
    for ch in cleaned.chars() {
        if ch.is_whitespace() { continue; }
        total += 1;
        if ('\u{4e00}'..='\u{9fff}').contains(&ch) { cjk += 1; }
    }
    (cjk, total)
}

/// 把 README 分段翻译为中文：按行聚合为 ≤420 字的小段依次调用 MyMemory，最多翻译前 8000 字
pub fn translate_readme(agent: &ureq::Agent, text: &str) -> Result<String, String> {
    translate_md(agent, text, "README", 8000)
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
    if mostly_cjk(t) {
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
        crate::sync::mark_data_touched();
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
        .set("User-Agent", "Armory-Komi-ReleaseCheck/1.0")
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
    #[serde(default)]
    id: u64,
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
    #[serde(default)]
    owner: Option<serde_json::Value>,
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
            id: 0,
            full_name: full.to_string(),
            name: name.to_string(),
            description: desc.to_string(),
            html_url: format!("https://github.com/{}", full),
            stars: 0,
            language: lang.to_string(),
            topics: Vec::new(),
            topic_codes: Vec::new(),
            pushed_at: String::new(),
            owner_avatar: String::new(),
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

fn owner_avatar_of(v: &serde_json::Value) -> Option<String> {
    v.get("avatar_url")
        .or_else(|| v.get("avatarUrl"))
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn raw_repo_to_repo(raw: RawRepo) -> Repo {
    let topic_codes = raw.topics.clone();
    Repo {
        id: raw.id,
        full_name: raw.full_name,
        name: raw.name,
        description: raw.description.unwrap_or_default().replace('\n', " "),
        html_url: raw.html_url,
        stars: raw.stargazers_count,
        language: raw.language.unwrap_or_default(),
        topics: raw.topics,
        topic_codes,
        pushed_at: raw.pushed_at,
        owner_avatar: raw.owner.as_ref().and_then(owner_avatar_of).unwrap_or_default(),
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
    github_search_page(agent, q, token, Some(sort), page, 24, QueryKind::Apps)
}

/// GitHub Search 仓库列表：`sort = None` 时不带 sort/order（GitHub 默认最佳匹配，与原版 BestMatch 一致）；
/// AgentSkills 类型不走内置软件兜底，空结果给出对应提示
fn github_search_page(
    agent: &ureq::Agent,
    q: &str,
    token: &str,
    sort: Option<&str>,
    page: usize,
    per_page: usize,
    kind: QueryKind,
) -> Result<(Vec<Repo>, bool), String> {
    let page = page.max(1);
    let mut url = format!(
        "{}/search/repositories?q={}&per_page={}&page={}",
        API,
        urlenc(q),
        per_page,
        page
    );
    if let Some(s) = sort.map(str::trim).filter(|s| !s.is_empty()) {
        url.push_str(&format!("&sort={}&order=desc", s));
    }
    let v = match call_json(with_auth(agent.get(&url), token)) {
        Ok(v) => v,
        Err(e) if is_rate_limited(&e) => {
            if !kind.is_skills() && page == 1 {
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
        return Err(if kind.is_skills() {
            "没有搜到仓库，换个关键词试试".into()
        } else {
            "没有搜到仓库，换个关键词或切换平台 / 分类试试".into()
        });
    }
    let has_more = page * per_page < total.min(960);
    Ok((out, has_more))
}

/// 关键词搜索的 GitHub 兜底查询串（复刻原版 Komi Store `buildGithubSearchQuery`）：
/// 不整词加引号、包含 fork、不设星标门槛，也不叠加平台 topic / 分类词
pub fn keyword_query(query: &str) -> String {
    let clean = query.trim().replace('"', " ");
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let term = if clean.is_empty() { "stars:>100".to_string() } else { clean };
    format!("{} in:name,description archived:false fork:true", term)
}

/// 按查询类型生成关键词搜索查询串：AgentSkills 固定叠加 `topic:agent-skills` 与 SKILLS 分类词
pub fn keyword_query_for(kind: QueryKind, skill_category: SkillCategory, query: &str) -> String {
    if kind.is_skills() {
        let clean = query.trim().replace('"', " ");
        let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
        let term = if clean.is_empty() { "stars:>100".to_string() } else { clean };
        let mut parts = vec![term, format!("topic:{}", AGENT_SKILLS_TOPIC)];
        if let Some(q) = skill_category.qualifier() {
            parts.push(q.to_string());
        }
        parts.push("in:name,description archived:false fork:true".to_string());
        return parts.join(" ");
    }
    keyword_query(query)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[derive(Clone)]
struct BackendRepo {
    #[serde(default)]
    id: u64,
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
    topic_codes: Option<Vec<String>>,
    #[serde(default)]
    pushed_at: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    latest_release_date: Option<String>,
    #[serde(default)]
    trending_score: Option<f64>,
    #[serde(default)]
    popularity_score: Option<f64>,
    #[serde(default)]
    owner: Option<serde_json::Value>,
}

impl BackendRepo {
    fn into_repo(self) -> Option<Repo> {
        if self.full_name.trim().is_empty() {
            return None;
        }
        let pushed = self
            .pushed_at
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.updated_at.filter(|s| !s.trim().is_empty()))
            .or_else(|| self.latest_release_date.clone())
            .unwrap_or_default();
        let html_url = if self.html_url.trim().is_empty() {
            format!("https://github.com/{}", self.full_name)
        } else {
            self.html_url
        };
        Some(Repo {
            id: self.id,
            full_name: self.full_name.clone(),
            name: if self.name.trim().is_empty() {
                self.full_name.split('/').nth(1).unwrap_or("").to_string()
            } else {
                self.name
            },
            description: self.description.unwrap_or_default().replace('\n', " "),
            html_url,
            stars: self.stargazers_count,
            language: self.language.unwrap_or_default(),
            topics: self.topics.unwrap_or_default(),
            topic_codes: self.topic_codes.unwrap_or_default(),
            pushed_at: pushed,
            owner_avatar: self.owner.as_ref().and_then(owner_avatar_of).unwrap_or_default(),
        })
    }
}

fn parse_backend_repos(v: &serde_json::Value) -> Vec<BackendRepo> {
    v.as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|it| serde_json::from_value::<BackendRepo>(it).ok())
        .filter(|r| !r.full_name.trim().is_empty())
        .collect()
}

/// 原版 Komi Store 发现流一页：后台 `/feed`（原版按推荐顺序返回，不是 GitHub 按星标排序），
/// 平台由后台按「有无该平台安装包」过滤；分类按后台返回的 topicCodes 在前端本地筛选
fn backend_feed_page(
    agent: &ureq::Agent,
    platform: FeedPlatform,
    category: FeedCategory,
    page: usize,
) -> Result<(Vec<Repo>, bool), String> {
    let page = page.max(1);
    let mut url = format!("{}/feed?page={}&limit=20", BACKEND, page);
    if let Some(slug) = platform.slug() {
        url.push_str(&format!("&platform={}", slug));
    }
    let v = call_json(agent.get(&url).set("Accept", "application/json"))?;
    let has_more = v.get("hasMore").and_then(|x| x.as_bool()).unwrap_or(false);
    let items = v.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for it in items {
        let Ok(raw) = serde_json::from_value::<BackendRepo>(it) else {
            continue;
        };
        if raw.full_name.trim().is_empty() {
            continue;
        }
        if !category.matches_codes(raw.topic_codes.as_deref().unwrap_or(&[])) {
            continue;
        }
        if let Some(repo) = raw.into_repo() {
            out.push(repo);
        }
    }
    Ok((out, has_more))
}

/// 发现流一页（后台不可用时才回退 GitHub 搜索兜底）
pub fn feed_page(
    agent: &ureq::Agent,
    platform: FeedPlatform,
    category: FeedCategory,
    token: &str,
    page: usize,
) -> Result<(Vec<Repo>, bool), String> {
    match backend_feed_page(agent, platform, category, page) {
        Ok(r) => Ok(r),
        Err(_) => {
            let q = feed_query(platform, category, "");
            search_page(agent, &q, token, "stars", page)
        }
    }
}

/// 按查询类型取发现流一页：AgentSkills 直接走 GitHub Search（`topic:agent-skills` + 分类词，按星标排序），
/// 不走 Komi Store 应用后台索引，也不回退内置桌面软件推荐
pub fn feed_page_for(
    agent: &ureq::Agent,
    kind: QueryKind,
    platform: FeedPlatform,
    category: FeedCategory,
    skill_category: SkillCategory,
    token: &str,
    page: usize,
) -> Result<(Vec<Repo>, bool), String> {
    if kind.is_skills() {
        let q = feed_query_for(kind, platform, category, skill_category, "");
        return github_search_page(agent, &q, token, Some("stars"), page, 24, kind);
    }
    feed_page(agent, platform, category, token, page)
}

/// 原版 Komi Store 排行榜榜单接口：`/categories/{slug}/{platform}`
fn chart_slug(chart: RankChart) -> &'static str {
    match chart {
        RankChart::Trending => "trending",
        RankChart::Releases => "new-releases",
        RankChart::Popular => "most-popular",
    }
}

fn backend_chart_list(
    agent: &ureq::Agent,
    chart: RankChart,
    platform_slug: &str,
) -> Result<Vec<BackendRepo>, String> {
    let url = format!("{}/categories/{}/{}", BACKEND, chart_slug(chart), platform_slug);
    let v = call_json(agent.get(&url).set("Accept", "application/json"))?;
    if !v.is_array() {
        return Err("榜单响应格式异常".into());
    }
    Ok(parse_backend_repos(&v))
}

fn merge_backend_repo(
    merged: &mut Vec<BackendRepo>,
    index: &mut std::collections::HashMap<String, usize>,
    item: BackendRepo,
) {
    let key = if item.id != 0 {
        format!("id:{}", item.id)
    } else {
        format!("name:{}", item.full_name.to_ascii_lowercase())
    };
    if let Some(&i) = index.get(&key) {
        let cur = &mut merged[i];
        cur.trending_score = match (cur.trending_score, item.trending_score) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        cur.popularity_score = match (cur.popularity_score, item.popularity_score) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        cur.latest_release_date = match (cur.latest_release_date.clone(), item.latest_release_date) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
    } else {
        index.insert(key, merged.len());
        merged.push(item);
    }
}

/// 原版 HomeRepository 榜单：单平台直接取后台顺序；全部平台时合并四平台，
/// 按 trendingScore ↓ → popularityScore ↓ → latestReleaseDate ↓ 排序（与原版一致）
fn backend_chart_repos(
    agent: &ureq::Agent,
    chart: RankChart,
    platform: FeedPlatform,
) -> Result<Vec<Repo>, String> {
    if let Some(slug) = platform.slug() {
        let list = backend_chart_list(agent, chart, slug)?;
        if list.is_empty() {
            return Err("榜单为空".into());
        }
        return Ok(list.into_iter().filter_map(|r| r.into_repo()).collect());
    }
    let mut merged: Vec<BackendRepo> = Vec::new();
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for slug in ["android", "windows", "macos", "linux"] {
        let list = backend_chart_list(agent, chart, slug)?;
        for item in list {
            merge_backend_repo(&mut merged, &mut index, item);
        }
    }
    if merged.is_empty() {
        return Err("榜单为空".into());
    }
    merged.sort_by(|a, b| {
        b.trending_score
            .partial_cmp(&a.trending_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                b.popularity_score
                    .partial_cmp(&a.popularity_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| b.latest_release_date.cmp(&a.latest_release_date))
    });
    Ok(merged.into_iter().filter_map(|r| r.into_repo()).collect())
}

/// 排行榜一页：优先原版后台榜单（单平台顺序 / 全平台合并排序均与原版一致），
/// 后台不可用时才回退 GitHub Search 的榜单查询
pub fn rank_page(
    agent: &ureq::Agent,
    chart: RankChart,
    platform: FeedPlatform,
    token: &str,
    page: usize,
) -> Result<(Vec<Repo>, bool), String> {
    match backend_chart_repos(agent, chart, platform) {
        Ok(repos) if !repos.is_empty() => Ok((repos, false)),
        _ => {
            let q = rank_query(chart, platform);
            search_page(agent, &q, token, rank_sort(chart), page)
        }
    }
}

/// 按查询类型取排行榜一页：AgentSkills 直接查 GitHub Search（`topic:agent-skills` + 榜单口径 + 分类词）
pub fn rank_page_for(
    agent: &ureq::Agent,
    kind: QueryKind,
    chart: RankChart,
    platform: FeedPlatform,
    skill_category: SkillCategory,
    token: &str,
    page: usize,
) -> Result<(Vec<Repo>, bool), String> {
    if kind.is_skills() {
        let q = rank_query_for(kind, chart, platform, skill_category);
        return github_search_page(agent, &q, token, Some(rank_sort(chart)), page, 24, kind);
    }
    rank_page(agent, chart, platform, token, page)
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
    sort: &str,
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
    if !sort.trim().is_empty() {
        url.push_str(&format!("&sort={}", sort.trim()));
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
        if let Some(repo) = raw.into_repo() {
            out.push(repo);
        }
    }
    let has_more = offset + out.len() < total;
    Ok((out, has_more))
}

const BLOCKED_TERMS: &[&str] = &[
    "nsfw", "porn", "pornography", "hentai", "e-hentai", "ehentai", "adult", "adult-content", "xxx",
    "erotic", "erotica", "sex", "nude", "nudes", "nudity", "lewd", "r18", "r-18", "rule34", "rule-34",
    "booru", "gelbooru", "danbooru", "nhentai", "hanime", "ecchi", "yaoi", "yuri", "doujin", "doujinshi",
    "onlyfans", "fansly", "chaturbate", "xvideos", "pornhub", "xhamster", "xnxx", "redtube", "cam-girl",
    "camgirl", "fetish", "bdsm", "harem", "waifu", "18+",
];

fn has_blocked_term(query: &str) -> bool {
    let lower = query.to_lowercase();
    BLOCKED_TERMS.iter().any(|t| lower.contains(t))
}

/// 原版 `needsGithubHits`：后台索引这一页不满，或前排仓库没有任何一个提到查询词时，追加 GitHub 搜索命中
fn needs_github_hits(query: &str, repos: &[Repo], full_page_size: usize) -> bool {
    if has_blocked_term(query) {
        return false;
    }
    if repos.len() < full_page_size {
        return true;
    }
    !repos.iter().any(|r| repo_mentions_query(r, query))
}

fn repo_mentions_query(repo: &Repo, query: &str) -> bool {
    let words: Vec<String> = query
        .to_lowercase()
        .split(|c: char| c.is_whitespace() || matches!(c, '/' | '_' | '.' | '-' | '"'))
        .filter(|w| !w.is_empty())
        .map(|w| w.to_string())
        .collect();
    if words.is_empty() {
        return true;
    }
    let text = format!(
        "{} {} {}",
        repo.full_name,
        repo.description,
        repo.topics.join(" ")
    )
    .to_lowercase();
    words.iter().all(|w| text.contains(w.as_str()))
}

fn asset_matches_platform(name: &str, platform: FeedPlatform) -> bool {
    let n = name.to_lowercase();
    let win = [".msi", ".exe", ".msixbundle", ".msix"].iter().any(|e| n.ends_with(e));
    match platform {
        FeedPlatform::All => {
            n.ends_with(".apk")
                || win
                || n.ends_with(".dmg")
                || n.ends_with(".pkg")
                || n.ends_with(".appimage")
                || n.ends_with(".deb")
                || n.ends_with(".rpm")
                || n.ends_with(".pkg.tar.zst")
                || n.ends_with(".ipa")
        }
        FeedPlatform::Android => n.ends_with(".apk"),
        FeedPlatform::Windows => win,
        FeedPlatform::Macos => n.ends_with(".dmg") || n.ends_with(".pkg"),
        FeedPlatform::Linux => {
            n.ends_with(".appimage")
                || n.ends_with(".deb")
                || n.ends_with(".rpm")
                || n.ends_with(".pkg.tar.zst")
        }
    }
}

/// 原版 `verifyBatch` 的单个仓库校验：取最新一个稳定版 Release，检查资产里是否有目标平台安装包
fn release_has_installer(
    agent: &ureq::Agent,
    full_name: &str,
    platform: FeedPlatform,
    token: &str,
    via_backend: bool,
) -> bool {
    let url = if via_backend {
        format!("{}/releases/{}?page=1&per_page=5", BACKEND, full_name)
    } else {
        format!("{}/repos/{}/releases?per_page=5", API, full_name)
    };
    let mut req = agent
        .get(&url)
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(3));
    req = if via_backend {
        let t = token.trim();
        if t.is_empty() {
            req
        } else {
            req.set("X-GitHub-Token", t)
        }
    } else {
        with_auth(req, token)
    };
    let Ok(v) = call_json(req) else {
        return false;
    };
    let Some(arr) = v.as_array() else {
        return false;
    };
    let Some(rel) = arr.iter().find(|r| {
        !r.get("draft").and_then(|x| x.as_bool()).unwrap_or(false)
            && !r.get("prerelease").and_then(|x| x.as_bool()).unwrap_or(false)
    }) else {
        return false;
    };
    let assets = rel
        .get("assets")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    assets.iter().any(|a| {
        a.get("name")
            .and_then(|x| x.as_str())
            .map(|n| asset_matches_platform(n, platform))
            .unwrap_or(false)
    })
}

/// 关键词搜索一页（复刻原版 Komi Store 搜索页）：
/// 先走原版后台索引搜索（默认 relevance，每页 20 条），索引命中不足时在原版同样的条件下
/// 追加 GitHub 搜索到的、带对应平台安装包的仓库；后台不可用时回退 GitHub 搜索的最佳匹配。
pub fn keyword_search_page(
    agent: &ureq::Agent,
    query: &str,
    platform: FeedPlatform,
    token: &str,
    page: usize,
) -> Result<(Vec<Repo>, bool), String> {
    let page = page.max(1);
    match backend_search_page(agent, query, platform, token, page, 20, "relevance") {
        Ok((mut repos, more)) => {
            if page == 1 && needs_github_hits(query, &repos, 20) {
                let q = keyword_query(query);
                if let Ok((items, _)) = github_search_page(agent, &q, token, None, 1, 30, QueryKind::Apps) {
                    let mut known: std::collections::HashSet<String> =
                        repos.iter().map(|r| r.full_name.to_ascii_lowercase()).collect();
                    let mut added = 0usize;
                    for cand in items {
                        if added >= 10 {
                            break;
                        }
                        let key = cand.full_name.to_ascii_lowercase();
                        if key.is_empty() || has_blocked_term(&format!("{} {}", key, cand.description.to_lowercase())) {
                            continue;
                        }
                        if !known.insert(key) {
                            continue;
                        }
                        if release_has_installer(agent, &cand.full_name, platform, token, true) {
                            repos.push(cand);
                            added += 1;
                        }
                    }
                }
            }
            if repos.is_empty() && !more && page == 1 {
                Err("没有搜到仓库，换个关键词或切换平台试试".into())
            } else {
                Ok((repos, more))
            }
        }
        Err(_) => {
            let q = keyword_query(query);
            github_search_page(agent, &q, token, None, page, 24, QueryKind::Apps)
        }
    }
}

/// 按查询类型做关键词搜索一页：AgentSkills 直接查 GitHub Search（关键词 + `topic:agent-skills` + 分类词），
/// 不走 Komi Store 应用后台索引
pub fn keyword_search_page_for(
    agent: &ureq::Agent,
    kind: QueryKind,
    skill_category: SkillCategory,
    query: &str,
    platform: FeedPlatform,
    token: &str,
    page: usize,
) -> Result<(Vec<Repo>, bool), String> {
    if kind.is_skills() {
        let q = keyword_query_for(kind, skill_category, query);
        return github_search_page(agent, &q, token, None, page, 24, kind);
    }
    keyword_search_page(agent, query, platform, token, page)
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

/// 根目录常见中文 README 文件名（全小写，按优先级从高到低排列）
pub const ZH_README_NAMES: &[&str] = &[
    "readme.zh-cn.md", "readme_zh-cn.md", "readme.zh_cn.md", "readme_zh_cn.md", "readme.zh-cn", "readme_zh-cn",
    "readme.zh-hans.md", "readme_zh-hans.md",
    "readme_zh.md", "readme-zh.md", "readme.zh.md",
    "readme_cn.md", "readme-cn.md", "readme.cn.md",
    "readme.zh-hant.md", "readme_zh-tw.md", "readme.zh-tw.md", "readme_zh_tw.md", "readme-tw.md", "readme_tw.md",
];

/// 判断根目录文件名是否是中文 README，返回其优先级序号（越小越优先）
pub fn zh_readme_rank(filename: &str) -> Option<usize> {
    let lower = filename.trim().to_ascii_lowercase();
    ZH_README_NAMES.iter().position(|n| *n == lower)
}

/// 路径中的中文 README 判定：返回 (文件名优先级, 目录深度)。
/// 例如 `README.zh-CN.md`、`i18n/README.zh-CN.md`、`docs/zh-CN/README.md` 都算中文 README。
pub fn zh_readme_path_rank(path: &str) -> Option<(usize, usize)> {
    let lower = path.trim().trim_start_matches('/').to_ascii_lowercase();
    let mut parts: Vec<&str> = lower.split('/').filter(|p| !p.is_empty()).collect();
    let base = parts.pop()?;
    let depth = parts.len();
    if let Some(rank) = zh_readme_rank(base) {
        return Some((rank, depth));
    }
    if matches!(base, "readme.md" | "readme.markdown") {
        if let Some(pos) = parts.iter().rposition(|d| {
            matches!(
                *d,
                "zh" | "zh-cn" | "zh_cn" | "zh-hans" | "zh-hant" | "zh-tw" | "zh_tw" | "cn" | "chinese"
            )
        }) {
            // 中文目录名下的默认 README 次优先于显式 README.zh-CN.md，但仍优先于英文默认 README
            if depth - pos <= 2 {
                return Some((ZH_README_NAMES.len() + 5, depth));
            }
        }
    }
    None
}

/// URL 路径编码：保留 `/` 分段，其余非 URL 安全字符全部 `%XX` 编码（空格编码为 `%20`）。
fn urlenc_path(path: &str) -> String {
    path.split('/')
        .map(|seg| {
            let mut out = String::new();
            for b in seg.as_bytes() {
                match *b {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
                    other => out.push_str(&format!("%{:02X}", other)),
                }
            }
            out
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// 根目录列表里的中文 README 候选（文件名匹配，按文件名优先级）。
fn zh_readme_candidates_from_root(agent: &ureq::Agent, full_name: &str, token: &str) -> Vec<(usize, usize, String)> {
    let list_url = format!("{}/repos/{}/contents/", API, full_name);
    let Ok(list_resp) = with_auth(agent.get(&list_url), token)
        .set("Accept", "application/vnd.github+json")
        .call()
    else {
        return Vec::new();
    };
    let Ok(body) = list_resp.into_string() else {
        return Vec::new();
    };
    let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(&body) else {
        return Vec::new();
    };
    let mut cands: Vec<(usize, usize, String)> = Vec::new();
    for item in arr {
        if item.get("type").and_then(|t| t.as_str()) != Some("file") {
            continue;
        }
        if let Some(name) = item.get("name").and_then(|n| n.as_str()) {
            if let Some(rank) = zh_readme_rank(name) {
                cands.push((rank, 0, name.to_string()));
            }
        }
    }
    cands
}

/// 全仓库文件树中的中文 README 候选（兜底根目录没有时，覆盖 i18n/、docs/ 等子目录）。
fn zh_readme_candidates_from_tree(agent: &ureq::Agent, full_name: &str, token: &str) -> Vec<(usize, usize, String)> {
    let tree_url = format!("{}/repos/{}/git/trees/HEAD?recursive=1", API, full_name);
    let Ok(resp) = with_auth(agent.get(&tree_url), token)
        .set("Accept", "application/vnd.github+json")
        .call()
    else {
        return Vec::new();
    };
    let Ok(body) = resp.into_string() else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("tree").and_then(|t| t.as_array()) else {
        return Vec::new();
    };
    let mut cands: Vec<(usize, usize, String)> = Vec::new();
    for item in arr {
        if item.get("type").and_then(|t| t.as_str()) != Some("blob") {
            continue;
        }
        let Some(path) = item.get("path").and_then(|p| p.as_str()) else {
            continue;
        };
        let lower = path.to_ascii_lowercase();
        if lower.starts_with("node_modules/")
            || lower.contains("/node_modules/")
            || lower.starts_with("vendor/")
            || lower.contains("/vendor/")
        {
            continue;
        }
        if let Some((rank, depth)) = zh_readme_path_rank(path) {
            // 只取常见层级（根目录 / i18n / docs 等），避免示例项目里的 README 抢占
            if depth <= 3 {
                cands.push((rank, depth, path.to_string()));
            }
        }
    }
    cands
}

/// 全局查找中文 README：优先根目录常见中文 README 文件名，其次按文件树查找 i18n/README.zh-CN.md 等子目录版本。
fn fetch_zh_readme(agent: &ureq::Agent, full_name: &str, token: &str) -> Option<String> {
    let mut cands = zh_readme_candidates_from_root(agent, full_name, token);
    if cands.is_empty() {
        cands = zh_readme_candidates_from_tree(agent, full_name, token);
    }
    if cands.is_empty() {
        return None;
    }
    // 文件名优先级 > 目录深度（根目录优先）> 路径字典序
    cands.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    cands.dedup_by(|a, b| a.2.eq_ignore_ascii_case(&b.2));
    for (_, _, path) in cands.into_iter().take(4) {
        let raw_url = format!("{}/repos/{}/contents/{}", API, full_name, urlenc_path(&path));
        let mut req = with_auth(agent.get(&raw_url), token).set("Accept", "application/vnd.github.raw");
        req = req.set("X-GitHub-Api-Version", "2022-11-28");
        if let Ok(resp) = req.call() {
            if let Ok(txt) = resp.into_string() {
                let t = txt.trim();
                if !t.is_empty() && !t.starts_with('{') && cjk_stats(&txt).0 >= 50 {
                    return Some(txt);
                }
            }
        }
    }
    None
}

/// 读取仓库 README（Markdown）：优先中文 README（根目录常见名，其次 i18n/、docs/ 等子目录；正文确为中文），
/// 再取默认 README；优先 GitHub API raw
pub fn fetch_readme(agent: &ureq::Agent, full_name: &str, token: &str) -> Result<String, String> {
    if let Some(zh) = fetch_zh_readme(agent, full_name, token) {
        return Ok(zh);
    }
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

// ================= 安装包平台判定、架构匹配与推荐排序（对齐原版 Komi Store 的 AssetPlatform / AssetArchitectureMatcher / AssetSelector） =================

/// 设备 CPU 架构（对应原版 SystemArchitecture）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SystemArch {
    X86_64,
    X86,
    Aarch64,
    Arm,
    Unknown,
}

impl SystemArch {
    pub fn from_abi(s: &str) -> Self {
        let s = s.trim().to_ascii_lowercase();
        match s.as_str() {
            "arm64-v8a" | "aarch64" | "arm64" | "arm-v8a" => SystemArch::Aarch64,
            "armeabi-v7a" | "armeabi" | "armv7" | "armv7a" | "armv7l" | "arm" | "arm32" => SystemArch::Arm,
            "x86_64" | "x86-64" | "amd64" | "x64" => SystemArch::X86_64,
            "x86" | "i386" | "i486" | "i586" | "i686" => SystemArch::X86,
            _ => SystemArch::Unknown,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArchMatch {
    Known(SystemArch),
    Universal,
    Foreign,
}

static RE_ALPINE_APK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(^|[^a-z0-9])(alpine3\.[0-9]+|alpine[-_](3\.[0-9]+[-_])?(aarch64|x86_64|armv7)|linux|amd64|386|armhf|armel|armv7l|armv6l|arm32|riscv64|riscv|s390x|ppc64le|ppc64|powerpc|mips64|mips|loong64|loongarch|sparc64|sparc)([^a-z0-9]|$)",
    )
    .unwrap()
});
static RE_CAMEL_BOUNDARY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([a-z0-9])([A-Z])").unwrap());
static RE_BOX_ROOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(^|[^a-z0-9])[a-z0-9]*box(?:64|86)[a-z0-9]*").unwrap());
static RE_ZERO_X: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"0x[a-z0-9]+").unwrap());
static RE_LONG_HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9a-f]{16,}").unwrap());

static RE_X86_64_ABI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:x86[_-]64|amd64|x64)").unwrap());
static RE_AARCH64_ABI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:arm64-v8a|arm64v8a|arm64v8|arm64|armv8a|armv8l|armv8|arm-v8|aarch64|v8a)").unwrap()
});
static RE_X86_HIGH_ABI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:i386|i586|i686)").unwrap());
static RE_ARM_HIGH_ABI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:armv7l|armv7a|armv7|arm-v7|armv6l|armv6|arm32v7|arm32|v7a)").unwrap()
});
static RE_X86_LOW_ABI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:ia32|x86)").unwrap());
static RE_GO386: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:386)").unwrap());
static RE_ARM_LOW_ABI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:armeabi-v7a|armeabi|armhf|armel|arm)").unwrap());
static RE_UNIVERSAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:universal|noarch|fat|all[-_.\s()+]+arch)").unwrap());
static RE_UNIVERSAL2: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:universal2)").unwrap());
static RE_FOREIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:riscv64|riscv|ppc64le|ppc64|powerpc|ppc|s390x|loong64|loongarch|mips64|mips|sparc64|sparc)").unwrap()
});
static RE_WIN64: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:win64)").unwrap());
static RE_WIN32: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:win32)").unwrap());

static RE_FLAVOR_DEBUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:debug|dbg|profile)").unwrap());
static RE_FLAVOR_UNSTABLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:nightly|canary|snapshot)").unwrap());
static RE_FLAVOR_PRE_RELEASE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[^a-z0-9])(?:alpha|beta|rc|preview|pre)[-_.]?[0-9]*(?:[^a-z0-9]|$)").unwrap());
static RE_MOBILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:mobile)").unwrap());
static RE_SPECIAL_FORM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:android-tv|androidtv|leanback|tv|wear|watch|automotive)").unwrap());
static RE_HAS_SYMBOL_CLI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:symbols|cli)").unwrap());

/// Alpine Linux 的 .apk 包不是 Android 应用（文件名里带 linux / amd64 / armv7l 等签名）
pub fn is_android_apk(asset_name: &str) -> bool {
    let lower = asset_name.to_lowercase();
    lower.ends_with(".apk") && !RE_ALPINE_APK.is_match(&lower)
}

fn valid_token_spans(s: &str, re: &Regex, tail: bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for m in re.find_iter(s) {
        let start = m.start();
        let end = m.end();
        let before_ok = if start == 0 {
            true
        } else {
            let prev = s[..start].chars().next_back().unwrap_or(' ');
            if !prev.is_ascii_alphanumeric() {
                true
            } else {
                // 原版 tailTokenRegex 允许高特异性 ABI token 直接贴在字母单词尾部（如 BraveMonoarm64 / BraveMonox64）
                tail && prev.is_ascii_alphabetic()
            }
        };
        let after_ok = if end == s.len() {
            true
        } else {
            let next = s[end..].chars().next().unwrap_or(' ');
            !next.is_ascii_alphanumeric()
        };
        if before_ok && after_ok {
            out.push((start, end));
        }
    }
    out
}

fn has_tokens(s: &str, re: &Regex, tail: bool) -> bool {
    !valid_token_spans(s, re, tail).is_empty()
}

fn blank_spans(s: &str, spans: &[(usize, usize)]) -> String {
    if spans.is_empty() {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut last = 0usize;
    for &(a, b) in spans {
        if a < last || a > s.len() || b > s.len() {
            continue;
        }
        out.push_str(&s[last..a]);
        out.push(' ');
        last = b;
    }
    if last <= s.len() {
        out.push_str(&s[last..]);
    }
    out
}

fn collect_high_abi(mut remaining: String, re: &Regex, arch: SystemArch, into: &mut Vec<SystemArch>) -> String {
    let spans = valid_token_spans(&remaining, re, true);
    if !spans.is_empty() {
        if !into.contains(&arch) {
            into.push(arch);
        }
        remaining = blank_spans(&remaining, &spans);
    }
    remaining
}

fn normalize_asset_name(asset_name: &str) -> String {
    // 1) 驼峰边界插入 '-'（对应 (?<=[a-z0-9])(?=[A-Z])）
    let chars: Vec<char> = asset_name.chars().collect();
    let mut camel = String::with_capacity(asset_name.len() + 8);
    for (i, c) in chars.iter().enumerate() {
        if i > 0 {
            let prev = chars[i - 1];
            if (prev.is_ascii_lowercase() || prev.is_ascii_digit()) && c.is_ascii_uppercase() {
                camel.push('-');
            }
        }
        camel.push(c.to_ascii_lowercase());
    }
    // 2) 下划线归一成 '-'，再移除 box64/box86 词、0x 字面量、长十六进制串
    let s = camel.replace('_', "-");
    let s = RE_BOX_ROOT.replace_all(&s, " ");
    let s = RE_ZERO_X.replace_all(&s, " ");
    RE_LONG_HEX.replace_all(&s, " ").into_owned()
}

fn is_universal_mac_build(normalized: &str) -> bool {
    has_tokens(normalized, &RE_UNIVERSAL2, false)
        || (has_tokens(normalized, &RE_X86_64_ABI, true) && has_tokens(normalized, &RE_AARCH64_ABI, true))
}

/// 匹配资产文件名里的 CPU 架构（对齐原版 AssetArchitectureMatcher.matchArchitecture）
pub fn match_architecture(asset_name: &str) -> ArchMatch {
    let lower = asset_name.to_lowercase().replace('_', "-");
    let brave = match lower.as_str() {
        "bravemonox64.apk" => Some(SystemArch::X86_64),
        "bravemonox86.apk" => Some(SystemArch::X86),
        "bravemonoarm.apk" => Some(SystemArch::Arm),
        "bravemonoarm64.apk" => Some(SystemArch::Aarch64),
        "bravearm64universal.apk" => Some(SystemArch::Aarch64),
        _ => None,
    };
    if let Some(a) = brave {
        return ArchMatch::Known(a);
    }
    let mac_installer = lower.ends_with(".dmg") || lower.ends_with(".pkg");
    let normalized = normalize_asset_name(asset_name);
    if mac_installer && is_universal_mac_build(&normalized) {
        return ArchMatch::Universal;
    }
    let mut abis: Vec<SystemArch> = Vec::new();
    let mut remaining = normalized.clone();
    remaining = collect_high_abi(remaining, &RE_X86_64_ABI, SystemArch::X86_64, &mut abis);
    remaining = collect_high_abi(remaining, &RE_AARCH64_ABI, SystemArch::Aarch64, &mut abis);
    remaining = collect_high_abi(remaining, &RE_X86_HIGH_ABI, SystemArch::X86, &mut abis);
    remaining = collect_high_abi(remaining, &RE_ARM_HIGH_ABI, SystemArch::Arm, &mut abis);
    if has_tokens(&remaining, &RE_X86_LOW_ABI, false) || (!mac_installer && has_tokens(&remaining, &RE_GO386, false)) {
        if !abis.contains(&SystemArch::X86) {
            abis.push(SystemArch::X86);
        }
    }
    if has_tokens(&remaining, &RE_ARM_LOW_ABI, false) && !abis.contains(&SystemArch::Arm) {
        abis.push(SystemArch::Arm);
    }
    resolve_arch_match(&abis, &normalized)
}

fn resolve_arch_match(abis: &[SystemArch], normalized: &str) -> ArchMatch {
    if has_tokens(normalized, &RE_UNIVERSAL, false) {
        return ArchMatch::Universal;
    }
    if abis.len() == 1 {
        return ArchMatch::Known(abis[0]);
    }
    if abis.len() > 1 {
        return ArchMatch::Universal;
    }
    let mut platform: Vec<SystemArch> = Vec::new();
    if has_tokens(normalized, &RE_WIN64, false) {
        platform.push(SystemArch::X86_64);
    }
    if has_tokens(normalized, &RE_WIN32, false) {
        platform.push(SystemArch::X86);
    }
    match platform.len() {
        1 => ArchMatch::Known(platform[0]),
        0 => {
            if has_tokens(normalized, &RE_FOREIGN, false) {
                ArchMatch::Foreign
            } else {
                ArchMatch::Universal
            }
        }
        _ => ArchMatch::Universal,
    }
}

/// 资产架构是否可用于该设备（对齐原版 isCompatible；64 位设备可向下兼容同族 32 位）
pub fn is_arch_compatible(asset_name: &str, device: SystemArch) -> bool {
    match match_architecture(asset_name) {
        ArchMatch::Universal => true,
        ArchMatch::Foreign => false,
        ArchMatch::Known(a) => match device {
            SystemArch::X86_64 => a == SystemArch::X86_64 || a == SystemArch::X86,
            SystemArch::Aarch64 => a == SystemArch::Aarch64 || a == SystemArch::Arm,
            SystemArch::X86 => a == SystemArch::X86,
            SystemArch::Arm => a == SystemArch::Arm,
            SystemArch::Unknown => true,
        },
    }
}

fn arch_rank(asset_name: &str, device: SystemArch) -> i32 {
    match match_architecture(asset_name) {
        ArchMatch::Universal => 2,
        ArchMatch::Foreign => 0,
        ArchMatch::Known(a) => {
            if a == device {
                3
            } else {
                let fallback = matches!(
                    (device, a),
                    (SystemArch::Aarch64, SystemArch::Arm) | (SystemArch::X86_64, SystemArch::X86)
                );
                if fallback { 1 } else { 0 }
            }
        }
    }
}

/// 版本通道：稳定版 3 > 预发布 2 > 不稳定通道 1 > debug/profile 0
pub fn flavor_rank(asset_name: &str) -> i32 {
    let name = asset_name.to_lowercase();
    if has_tokens(&name, &RE_FLAVOR_DEBUG, false) {
        return 0;
    }
    if has_tokens(&name, &RE_FLAVOR_UNSTABLE, false) {
        return 1;
    }
    if RE_FLAVOR_PRE_RELEASE.is_match(&name) { 2 } else { 3 }
}

/// 设备形态：手机包 2 > 未标注 1 > TV / leanback / Wear / Watch / Automotive 0
pub fn device_variant_rank(asset_name: &str) -> i32 {
    let name = asset_name.to_lowercase();
    if !name.ends_with(".apk") {
        return 1;
    }
    if name == "bravemonoarm64.apk" {
        return 0;
    }
    if has_tokens(&name, &RE_MOBILE, false) {
        return 2;
    }
    if has_tokens(&name, &RE_SPECIAL_FORM, false) {
        return 0;
    }
    1
}

fn generic_cmp(a: &Asset, b: &Asset, ext_rank: &dyn Fn(&str) -> i32, device: SystemArch) -> std::cmp::Ordering {
    ext_rank(&b.name)
        .cmp(&ext_rank(&a.name))
        .then_with(|| flavor_rank(&b.name).cmp(&flavor_rank(&a.name)))
        .then_with(|| arch_rank(&b.name, device).cmp(&arch_rank(&a.name, device)))
        .then_with(|| device_variant_rank(&b.name).cmp(&device_variant_rank(&a.name)))
        .then_with(|| b.size.cmp(&a.size))
        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
}

fn ext_rank_by(name: &str, priority: &[&str]) -> i32 {
    let n = name.to_lowercase();
    match priority.iter().position(|e| n.ends_with(e)) {
        Some(i) => (priority.len() - i) as i32,
        None => -1,
    }
}

/// 当前拿到的 Android 设备支持的 ABI 列表（由 Java 启动时通过 komi.set_abis 注入）
static ANDROID_ABIS: LazyLock<Mutex<Vec<String>>> = LazyLock::new(|| Mutex::new(Vec::new()));

pub fn set_android_abis(abis: Vec<String>) {
    if let Ok(mut g) = ANDROID_ABIS.lock() {
        *g = abis.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    }
}

fn android_installable(asset_name: &str, supported: &[SystemArch]) -> bool {
    if !is_android_apk(asset_name) {
        return false;
    }
    match match_architecture(asset_name) {
        ArchMatch::Universal => true,
        ArchMatch::Foreign => false,
        ArchMatch::Known(a) => supported.is_empty() || supported.contains(&a),
    }
}

fn android_cmp(a: &Asset, b: &Asset, preferred: SystemArch) -> std::cmp::Ordering {
    let ext = |n: &str| -> i32 {
        if n.to_lowercase().ends_with(".apk") { 1 } else { -1 }
    };
    ext(&b.name)
        .cmp(&ext(&a.name))
        .then_with(|| flavor_rank(&b.name).cmp(&flavor_rank(&a.name)))
        .then_with(|| arch_rank(&b.name, preferred).cmp(&arch_rank(&a.name, preferred)))
        .then_with(|| device_variant_rank(&b.name).cmp(&device_variant_rank(&a.name)))
        .then_with(|| b.size.cmp(&a.size))
        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
}

/// 按给定设备支持的 ABI 列表挑选最合适的 Android APK（对齐原版 AndroidApkSelector）
pub fn pick_android_asset_for_abis(assets: &[Asset], abis: &[String]) -> Option<usize> {
    let supported: Vec<SystemArch> = abis
        .iter()
        .map(|s| SystemArch::from_abi(s))
        .filter(|a| *a != SystemArch::Unknown)
        .collect();
    let preferred = supported.first().copied().unwrap_or(SystemArch::Unknown);
    let mut idxs: Vec<usize> = assets
        .iter()
        .enumerate()
        .filter(|(_, a)| !is_aux_asset(&a.name) && android_installable(&a.name, &supported))
        .map(|(i, _)| i)
        .collect();
    idxs.sort_by(|&i, &j| android_cmp(&assets[i], &assets[j], preferred));
    idxs.first().copied()
}

/// 从 Release 资产里挑最适合 Android 手机安装的 APK；Android 运行时用注入的真实 ABI，其它环境用通用 ABI 集合预览
pub fn pick_android_asset(assets: &[Asset]) -> Option<usize> {
    let abis = ANDROID_ABIS
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    if !abis.is_empty() {
        return pick_android_asset_for_abis(assets, &abis);
    }
    let fallback = vec![
        "arm64-v8a".to_string(),
        "armeabi-v7a".to_string(),
        "x86_64".to_string(),
        "x86".to_string(),
    ];
    pick_android_asset_for_abis(assets, &fallback)
}

fn windows_ext_rank(name: &str) -> i32 {
    let n = name.to_lowercase();
    let mut rank = if n.ends_with(".exe") {
        // 保留我们此前的偏好：Setup 安装向导 exe 优先于普通 exe，再回退 MSI/MSIX
        if n.contains("setup") || n.contains("install") { 5 } else { 4 }
    } else if n.ends_with(".msi") || n.ends_with(".msix") || n.ends_with(".msixbundle") {
        3
    } else if n.ends_with(".zip") {
        1
    } else if n.ends_with(".7z") {
        0
    } else {
        -1
    };
    if rank >= 0 && n.contains("portable") {
        rank -= 2;
    }
    rank
}

/// 从 Release 资产里挑最合适的 Windows 安装包（Windows 优先 Setup exe，其次 exe、MSI，再回退压缩包）
pub fn pick_asset(assets: &[Asset]) -> Option<usize> {
    let is_candidate = |a: &Asset| {
        if is_aux_asset(&a.name) {
            return false;
        }
        let n = a.name.to_lowercase();
        n.ends_with(".exe")
            || n.ends_with(".msi")
            || n.ends_with(".msix")
            || n.ends_with(".msixbundle")
            || n.ends_with(".zip")
            || n.ends_with(".7z")
    };
    let mut idxs: Vec<usize> = assets
        .iter()
        .enumerate()
        .filter(|(_, a)| is_candidate(a) && is_arch_compatible(&a.name, SystemArch::X86_64))
        .map(|(i, _)| i)
        .collect();
    if idxs.is_empty() {
        idxs = assets.iter().enumerate().filter(|(_, a)| is_candidate(a)).map(|(i, _)| i).collect();
    }
    let cmp = |a: &Asset, b: &Asset| {
        windows_ext_rank(&b.name)
            .cmp(&windows_ext_rank(&a.name))
            .then_with(|| {
                let fa = if has_tokens(&a.name.to_lowercase(), &RE_HAS_SYMBOL_CLI, false) { 0 } else { flavor_rank(&a.name) };
                let fb = if has_tokens(&b.name.to_lowercase(), &RE_HAS_SYMBOL_CLI, false) { 0 } else { flavor_rank(&b.name) };
                fb.cmp(&fa)
            })
            .then_with(|| arch_rank(&b.name, SystemArch::X86_64).cmp(&arch_rank(&a.name, SystemArch::X86_64)))
            .then_with(|| device_variant_rank(&b.name).cmp(&device_variant_rank(&a.name)))
            .then_with(|| b.size.cmp(&a.size))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    };
    idxs.sort_by(|&i, &j| cmp(&assets[i], &assets[j]));
    idxs.first().copied()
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

/// 资产所属平台：先按安装包扩展名定性（对齐原版 AssetPlatform.assetPlatformOf）
pub fn asset_platform(name: &str) -> &'static str {
    let n = name.to_lowercase();
    let is_src = n.starts_with("source code")
        || n.contains("sourcecode")
        || n.contains("source-code")
        || n.contains("source_code")
        || (n.ends_with(".zip") && n.contains("source"))
        || (n.ends_with(".tar.gz") && n.contains("source"))
        || (n.ends_with(".tgz") && n.contains("source"))
        || (n.ends_with(".tar.xz") && n.contains("source"))
        || (n.ends_with(".tar.bz2") && n.contains("source"));
    if is_src {
        return "源码";
    }
    if n.ends_with(".apk") {
        return if is_android_apk(name) { "Android" } else { "Linux" };
    }
    if n.ends_with(".ipa") {
        return "其他";
    }
    if n.ends_with(".msi") || n.ends_with(".exe") || n.ends_with(".msixbundle") || n.ends_with(".msix") {
        return "Windows";
    }
    if n.ends_with(".dmg") || n.ends_with(".pkg") {
        return "macOS";
    }
    let rpm_ok = n.ends_with(".rpm") && !n.ends_with(".src.rpm") && !n.ends_with(".nosrc.rpm");
    if n.ends_with(".deb")
        || n.ends_with(".appimage")
        || n.ends_with(".pkg.tar.zst")
        || rpm_ok
        || n.ends_with(".snap")
        || n.ends_with(".flatpakref")
    {
        return "Linux";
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

/// 某个平台内推荐的资产下标：Windows / Android 走完整排序，macOS / Linux 按扩展名、架构、版本通道、形态、大小排序
pub fn recommend_in(assets: &[Asset], platform: &str) -> Option<usize> {
    if platform == "Windows" {
        return pick_asset(assets);
    }
    if platform == "Android" {
        return pick_android_asset(assets);
    }
    let priority: Vec<&str> = match platform {
        "macOS" => vec![".dmg", ".pkg"],
        "Linux" => vec![".appimage", ".deb", ".rpm", ".pkg.tar.zst", ".snap", ".flatpakref"],
        _ => {
            return assets
                .iter()
                .position(|a| !is_aux_asset(&a.name) && asset_platform(&a.name) == platform);
        }
    };
    let mut idxs: Vec<usize> = assets
        .iter()
        .enumerate()
        .filter(|(_, a)| !is_aux_asset(&a.name) && asset_platform(&a.name) == platform)
        .map(|(i, _)| i)
        .collect();
    let device = SystemArch::X86_64;
    let ext = |n: &str| ext_rank_by(n, &priority);
    idxs.sort_by(|&i, &j| generic_cmp(&assets[i], &assets[j], &ext, device));
    idxs.first().copied()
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

    #[test]
    fn zh_readme_rank_prioritizes_common_names() {
        assert_eq!(zh_readme_rank("README.zh-CN.md"), Some(0));
        assert_eq!(zh_readme_rank("README_zh.md"), ZH_README_NAMES.iter().position(|n| *n == "readme_zh.md"));
        assert!(zh_readme_rank("README.zh-CN.md").unwrap() < zh_readme_rank("README_zh.md").unwrap());
        assert!(zh_readme_rank("README.md").is_none());
        assert!(zh_readme_rank("README.en.md").is_none());
        // 子目录中文 README（如 i18n/README.zh-CN.md、docs/zh-CN/README.md）同样能被识别，且根目录优先
        let root = zh_readme_path_rank("README.zh-CN.md").expect("root zh readme");
        let i18n = zh_readme_path_rank("i18n/README.zh-CN.md").expect("i18n zh readme");
        let docs = zh_readme_path_rank("docs/zh-CN/README.md").expect("docs zh dir readme");
        assert_eq!(root, (0, 0));
        assert_eq!(i18n, (0, 1));
        assert!(root.0 < i18n.0 || (root.0 == i18n.0 && root.1 < i18n.1));
        assert!(i18n.0 < docs.0);
        assert!(zh_readme_path_rank("README.md").is_none());
        assert!(zh_readme_path_rank("examples/demo/README.zh-CN.md").is_some());
        assert!(mostly_cjk("Komi 商店\n这是一个跨平台应用商店，用于发现和安装开源软件。"));
        assert!(!mostly_cjk("Komi Store - A cross-platform app store with 支持"));
    }

    #[test]
    #[ignore]
    fn live_fetch_readme_prefers_chinese() {
        let ag = agent();
        let txt = fetch_readme(&ag, "lobehub/lobehub", "").expect("lobehub readme");
        assert!(mostly_cjk(&txt), "expected Chinese README from lobehub/lobehub, head={}", &txt.chars().take(120).collect::<String>());
        println!("lobehub zh readme head: {}", &txt.chars().take(80).collect::<String>());
        let en = fetch_readme(&ag, "komi-store/komi-store", "").expect("komi-store readme");
        println!("komi-store mostly_cjk={}", mostly_cjk(&en));
        // 中文 README 位于子目录 i18n/README.zh-CN.md（根目录只有英文 README.md）
        let pony = fetch_readme(&ag, "DietrichGebert/ponytail", "").expect("ponytail readme");
        assert!(mostly_cjk(&pony), "expected Chinese i18n README for DietrichGebert/ponytail, head={}", &pony.chars().take(120).collect::<String>());
    }

    /// 关键词搜索的兜底查询串与原版 `buildGithubSearchQuery` 一致：不加引号、包含 fork、不叠星标 / topic 门槛
    #[test]
    fn keyword_query_quotes_phrase_and_keeps_forks() {
        let q = keyword_query("  Wireless-Device-Battery-Monitor-CN ");
        assert_eq!(
            q,
            "Wireless-Device-Battery-Monitor-CN in:name,description archived:false fork:true"
        );
        assert!(!q.contains("stars:"));
        assert!(!q.contains("topic:"));
    }

    /// 分类匹配与原版 FeedCategory.topicCodes 一致
    #[test]
    fn category_matches_topic_codes_like_original() {
        let codes = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(FeedCategory::All.matches_codes(&[]));
        assert!(FeedCategory::Privacy.matches_codes(&codes(&["security"])));
        assert!(FeedCategory::Networking.matches_codes(&codes(&["messaging"])));
        assert!(FeedCategory::Media.matches_codes(&codes(&["photo"])));
        assert!(FeedCategory::Reading.matches_codes(&codes(&["notes"])));
        assert!(FeedCategory::Tools.matches_codes(&codes(&["self-hosted"])));
        assert!(!FeedCategory::Ai.matches_codes(&codes(&["privacy"])));
        assert!(!FeedCategory::Social.matches_codes(&[]));
    }

    /// 实网回归：发现流 / 排行榜顺序必须与原版后台一致（分类只是本地按 topicCodes 筛选，不改变顺序）
    #[test]
    #[ignore = "需要联网访问 api.github-store.org"]
    fn live_feed_and_rank_follow_backend_order() {
        let ag = agent();
        let raw = call_json(
            ag.get(&format!("{}/feed?page=1&limit=20&platform=windows", BACKEND))
                .set("Accept", "application/json"),
        )
        .expect("后台 feed 应返回");
        let raw_items = raw["items"].as_array().expect("items 数组");
        let (feed, more) = feed_page(&ag, FeedPlatform::Windows, FeedCategory::All, "", 1).expect("发现流应返回");
        assert!(!feed.is_empty());
        assert_eq!(feed[0].full_name, raw_items[0]["fullName"].as_str().unwrap());
        assert_eq!(more, raw.get("hasMore").and_then(|x| x.as_bool()).unwrap_or(false));
        let (privacy, _) = feed_page(&ag, FeedPlatform::Windows, FeedCategory::Privacy, "", 1).expect("分类筛选应返回");
        let expected: Vec<String> = raw_items
            .iter()
            .filter(|it| FeedCategory::Privacy.matches_codes(
                &it.get("topicCodes")
                    .and_then(|x| x.as_array())
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect::<Vec<_>>(),
            ))
            .filter_map(|it| it.get("fullName").and_then(|x| x.as_str()).map(|s| s.to_string()))
            .collect();
        assert_eq!(privacy.iter().map(|r| r.full_name.clone()).collect::<Vec<_>>(), expected);

        let raw_rank = call_json(
            ag.get(&format!("{}/categories/most-popular/windows", BACKEND))
                .set("Accept", "application/json"),
        )
        .expect("后台榜单应返回");
        let (rank, _) = rank_page(&ag, RankChart::Popular, FeedPlatform::Windows, "", 1).expect("排行榜应返回");
        assert!(!rank.is_empty());
        assert_eq!(rank[0].full_name, raw_rank[0]["fullName"].as_str().unwrap());
        let (all_rank, _) = rank_page(&ag, RankChart::Trending, FeedPlatform::All, "", 1).expect("全平台榜单应返回");
        assert!(!all_rank.is_empty());
    }

    /// SKILLS（GitHub）仓库查询：发现 / 排行榜 / 关键词搜索都固定叠加 topic:agent-skills，
    /// 不叠加应用平台 / 应用分类过滤；App 口径保持不变
    #[test]
    fn skills_queries_fix_agent_skills_topic() {
        assert_eq!(QueryKind::from_key("agent-skills"), QueryKind::AgentSkills);
        assert_eq!(QueryKind::from_key(""), QueryKind::Apps);

        let feed = feed_query_for(
            QueryKind::AgentSkills,
            FeedPlatform::Windows,
            FeedCategory::Ai,
            SkillCategory::All,
            "",
        );
        assert_eq!(feed, "topic:agent-skills stars:>100 archived:false");
        let kw_feed = feed_query_for(
            QueryKind::AgentSkills,
            FeedPlatform::Windows,
            FeedCategory::Ai,
            SkillCategory::All,
            " pdf ",
        );
        assert_eq!(kw_feed, "pdf topic:agent-skills stars:>5 archived:false");

        let kw = keyword_query_for(QueryKind::AgentSkills, SkillCategory::All, "  pdf ");
        assert_eq!(kw, "pdf topic:agent-skills in:name,description archived:false fork:true");

        let rank = rank_query_for(
            QueryKind::AgentSkills,
            RankChart::Trending,
            FeedPlatform::Android,
            SkillCategory::All,
        );
        assert!(rank.contains("topic:agent-skills"));
        assert!(!rank.contains("topic:android"));

        assert_eq!(
            feed_query_for(
                QueryKind::Apps,
                FeedPlatform::Windows,
                FeedCategory::All,
                SkillCategory::Coding,
                ""
            ),
            feed_query(FeedPlatform::Windows, FeedCategory::All, "")
        );
        assert_eq!(keyword_query_for(QueryKind::Apps, SkillCategory::Coding, "foo"), keyword_query("foo"));
        assert_eq!(
            rank_query_for(
                QueryKind::Apps,
                RankChart::Trending,
                FeedPlatform::Windows,
                SkillCategory::Coding
            ),
            rank_query(RankChart::Trending, FeedPlatform::Windows)
        );
    }

    /// SKILLS 分类：发现 / 排行榜 / 关键词搜索均叠加分类词，且分类标签可双向解析
    #[test]
    fn skills_category_filters_all_query_types() {
        assert_eq!(SkillCategory::ALL.len(), 11);
        for c in SkillCategory::ALL {
            assert_eq!(SkillCategory::from_label(c.label()), c);
        }
        assert_eq!(SkillCategory::from_label("MCP 工具"), SkillCategory::Mcp);
        assert_eq!(SkillCategory::from_label("coding"), SkillCategory::Coding);
        assert_eq!(SkillCategory::from_label("未知"), SkillCategory::All);

        let design = SkillCategory::Design;
        let q = design.qualifier().unwrap();
        assert_eq!(q, "(design OR figma OR animation OR motion)");

        let feed = feed_query_for(
            QueryKind::AgentSkills,
            FeedPlatform::All,
            FeedCategory::All,
            design,
            "",
        );
        assert_eq!(feed, format!("topic:agent-skills {} stars:>20 archived:false", q));
        let kw_feed = feed_query_for(
            QueryKind::AgentSkills,
            FeedPlatform::All,
            FeedCategory::All,
            design,
            " logo ",
        );
        assert_eq!(kw_feed, format!("logo topic:agent-skills {} stars:>5 archived:false", q));

        let rank = rank_query_for(QueryKind::AgentSkills, RankChart::Popular, FeedPlatform::All, design);
        assert!(rank.contains("stars:>100 "));
        assert!(rank.contains(&format!("topic:agent-skills {}", q)));

        let kw = keyword_query_for(QueryKind::AgentSkills, design, " logo ");
        assert_eq!(kw, format!("logo topic:agent-skills {} in:name,description archived:false fork:true", q));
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

    fn asset(name: &str) -> Asset {
        Asset { name: name.into(), url: format!("https://example.com/{}", name), size: 1 }
    }

    #[test]
    fn platform_and_recommend_pick_accurate_package() {
        // universal APK 不能被当作 macOS，否则 Android 页签推荐不到它；压缩包不参与平台安装包分类
        assert_eq!(asset_platform("App-1.2-universal.apk"), "Android");
        assert_eq!(asset_platform("App-1.2-arm64-v8a.apk"), "Android");
        assert_eq!(asset_platform("App-1.2-macos-universal.zip"), "其他");
        assert_eq!(asset_platform("App-1.2-universal.dmg"), "macOS");
        // Alpine Linux 的 .apk 不是 Android 包
        assert_eq!(asset_platform("task_3.51.1_linux_arm64.apk"), "Linux");
        // Windows：Setup 安装向导 exe 优先于 MSI / 便携版
        let ws = vec![
            asset("App-1.2-x64.msi"),
            asset("App-1.2-win-x64-portable.zip"),
            asset("App-Setup-1.2.exe"),
            asset("App-1.2-arm64.exe"),
        ];
        assert_eq!(ws[pick_asset(&ws).unwrap()].name, "App-Setup-1.2.exe");
        // Android：arm64 精确匹配优先于通用包与 x86_64
        let apps = vec![
            asset("App-arm64-v8a.apk"),
            asset("App-universal.apk"),
            asset("App-x86_64.apk"),
        ];
        assert_eq!(apps[pick_android_asset(&apps).unwrap()].name, "App-arm64-v8a.apk");
        assert_eq!(recommend_in(&apps, "Android"), Some(0));
    }

    #[test]
    fn arch_flavor_variant_size_follow_original_komi_store() {
        // 稳定版优先于 debug / nightly / beta
        let flavors = vec![
            asset("app-aarch64-debug.apk"),
            asset("app-aarch64-nightly.apk"),
            asset("app-aarch64-beta.apk"),
            asset("app-aarch64.apk"),
        ];
        assert_eq!(flavors[pick_android_asset(&flavors).unwrap()].name, "app-aarch64.apk");
        // 精确 ABI 优先于更大的 universal，通用包优先于 32 位回退；64 位设备可回退同族 32 位但不选其它架构
        let abis = vec!["arm64-v8a".to_string(), "armeabi-v7a".to_string()];
        let exact = vec![
            Asset { name: "rustdesk-1.4.0-aarch64.apk".into(), url: String::new(), size: 30_000_000 },
            Asset { name: "rustdesk-1.4.0-universal.apk".into(), url: String::new(), size: 90_000_000 },
            Asset { name: "rustdesk-1.4.0-armv7.apk".into(), url: String::new(), size: 28_000_000 },
            Asset { name: "rustdesk-1.4.0-x86_64.apk".into(), url: String::new(), size: 32_000_000 },
        ];
        assert_eq!(exact[pick_android_asset_for_abis(&exact, &abis).unwrap()].name, "rustdesk-1.4.0-aarch64.apk");
        let fallback = vec![asset("app-armeabi-v7a.apk"), asset("app-x86_64.apk")];
        assert_eq!(fallback[pick_android_asset_for_abis(&fallback, &abis).unwrap()].name, "app-armeabi-v7a.apk");
        // 手机形态优先 mobile，其次未标注，TV / Wear 最后
        let form = vec![
            asset("webhtv-1.0-leanback-arm64-v8a.apk"),
            asset("webhtv-1.0-mobile-arm64-v8a.apk"),
            asset("ani-6.2.0-arm64-v8a.apk"),
        ];
        assert_eq!(form[pick_android_asset_for_abis(&form, &["arm64-v8a".to_string()]).unwrap()].name, "webhtv-1.0-mobile-arm64-v8a.apk");
        assert_eq!(device_variant_rank("automobile-arm64-v8a.apk"), 1);
        assert_eq!(device_variant_rank("app_AndroidTV_arm64.apk"), 0);
        // Brave 连写 ABI（无分隔符）与 bravearm64Universal 特判
        let brave = vec![
            asset("BraveMonox64.apk"),
            asset("BraveMonoarm64.apk"),
            asset("BraveMonox86.apk"),
            asset("BraveMonoarm.apk"),
            asset("Bravearm64Universal.apk"),
        ];
        assert_eq!(brave[pick_android_asset_for_abis(&brave, &["arm64-v8a".to_string()]).unwrap()].name, "Bravearm64Universal.apk");
        assert_eq!(brave[pick_android_asset_for_abis(&brave, &["x86_64".to_string()]).unwrap()].name, "BraveMonox64.apk");
        // 同档位按文件大小选择
        let same = vec![
            Asset { name: "app-universal-a.apk".into(), url: String::new(), size: 10 },
            Asset { name: "app-universal-b.apk".into(), url: String::new(), size: 20 },
        ];
        assert_eq!(same[pick_android_asset_for_abis(&same, &["arm64-v8a".to_string()]).unwrap()].name, "app-universal-b.apk");
        // Alpine .apk 不参与 Android 推荐安装
        let alpine = vec![asset("task_3.51.1_linux_arm64.apk")];
        assert_eq!(pick_android_asset_for_abis(&alpine, &["arm64-v8a".to_string()]), None);
    }
}
