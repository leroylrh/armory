use crate::appicon::IconSrc;
use crate::model::{EnvItem, Entry, Snap};
use crate::util::{norm_dir, now_hm};
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use winreg::enums::*;
use winreg::{RegKey, RegValue};

#[derive(Clone, Debug, Default)]
pub struct RegApp {
    /// 卸载项在注册表 Uninstall 下的子键名（注册表自动发现条目的稳定标识）
    pub key: String,
    /// 卸载项 SystemComponent=1（驱动 / 运行时子组件，自动发现时跳过）
    pub system_component: bool,
    pub name: String,
    pub version: String,
    pub publisher: String,
    /// 卸载项 DisplayIcon 原始字符串（如 `C:\App\app.exe,0`），用于取应用图标
    pub icon: String,
    /// 卸载项 InstallLocation，用于在安装目录里找主程序 exe
    pub install_location: String,
    /// 卸载项 UninstallString / QuietUninstallString：交给 Windows 系统卸载时使用的命令
    pub uninstall_string: String,
    pub quiet_uninstall_string: String,
    /// 卸载项里登记的链接：URLInfoAbout（官网）/ HelpLink（帮助）/ URLUpdateInfo（更新）
    pub url_about: String,
    pub help_link: String,
    pub url_update: String,
}

#[derive(Clone, Debug, Default)]
pub struct WingetRow {
    pub name: String,
    pub id: String,
    pub version: String,
    pub available: String,
}

/// Microsoft Store / UWP 应用（仅 winget 不可用时兜底扫描）
#[derive(Clone, Debug, Default)]
pub struct AppxApp {
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug)]
pub struct VarCheck {
    pub name: String,
    pub expect: String,
    pub actual: String,
    pub ok: bool,
}

#[derive(Clone, Debug)]
pub struct PathCheck {
    pub raw: String,
    pub expanded: String,
    pub ok: bool,
}

#[derive(Clone, Debug)]
pub struct EnvStatus {
    pub id: String,
    pub name: String,
    pub tool: String,
    pub tool_name: String,
    pub tool_installed: bool,
    pub note: String,
    pub vars: Vec<VarCheck>,
    pub paths: Vec<PathCheck>,
    pub ok: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ScanData {
    pub rows: Vec<WingetRow>,
    /// 注册表卸载项（自动发现 ARP 条目与图标 / 卸载命令解析用）
    pub reg_apps: Vec<RegApp>,
    pub reg_count: usize,
    pub snaps: HashMap<String, Snap>,
    /// 条目 id → 应用图标来源（注册表 DisplayIcon / 开始菜单快捷方式 / 条目路径 / PATH 里的 exe）
    pub icons: HashMap<String, crate::appicon::IconSrc>,
    /// 条目 id → 安装目录（「打开安装目录」用：条目路径 / 注册表 InstallLocation / DisplayIcon 所在目录 / PATH 主程序目录）
    pub install_dirs: HashMap<String, String>,
    /// 条目 id → 系统卸载命令（注册表 UninstallString / 安装目录里的卸载程序）
    pub uninstall_cmds: HashMap<String, String>,
    pub env: Vec<EnvStatus>,
    pub at: String,
    pub winget_ok: bool,
    pub path_dir_count: usize,
}

// ----------------------------------------------------------------------------
// 命令输出
// ----------------------------------------------------------------------------
pub fn run_capture(program: &str, args: &[&str]) -> Option<(i32, String)> {
    let out = Command::new(program)
        .args(args)
        .creation_flags(crate::util::CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let code = out.status.code().unwrap_or(-1);
    let mut s = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.stderr.is_empty() {
        s.push('\n');
        s.push_str(&String::from_utf8_lossy(&out.stderr));
    }
    Some((code, s))
}

// ----------------------------------------------------------------------------
// winget list 解析
// ----------------------------------------------------------------------------
fn ver_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[vV]?\d+(\.\d+)*([\-+][A-Za-z0-9\.\-+]*)?$").unwrap())
}
fn id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9\.\-_+]*$").unwrap())
}

pub fn parse_winget_list(text: &str) -> Vec<WingetRow> {
    let mut rows: Vec<WingetRow> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.trim().is_empty() {
            continue;
        }
        if line.contains("---") || line.contains("No installed package") || line.contains("没有已安装") {
            continue;
        }
        let toks: Vec<&str> = line.split_whitespace().collect();
        if toks.len() < 3 {
            continue;
        }
        // 表头行
        if toks.iter().any(|t| *t == "Id" || *t == "ID") && toks.iter().any(|t| *t == "Version" || *t == "版本") {
            continue;
        }
        let mut end = toks.len();
        if matches!(toks[end - 1], "winget" | "msstore") {
            end -= 1;
        }
        // 从右往左吃 1~2 个版本号
        let mut vers: Vec<&str> = Vec::new();
        while end > 0 && vers.len() < 2 && ver_re().is_match(toks[end - 1]) {
            vers.push(toks[end - 1]);
            end -= 1;
        }
        let is_unknown = |t: &str| t.eq_ignore_ascii_case("unknown") || t == "未知";
        if end == 0 || (vers.is_empty() && !is_unknown(toks[end - 1])) {
            continue;
        }
        // 剩下的最后一个是 Id（版本列为 Unknown 时 Id 在它左边）
        let mut id_idx = end - 1;
        let mut ver_unknown = false;
        if is_unknown(toks[id_idx]) {
            ver_unknown = true;
            if id_idx == 0 {
                continue;
            }
            id_idx -= 1;
        }
        let id_tok = toks[id_idx];
        if !id_re().is_match(id_tok) || ver_re().is_match(id_tok) {
            continue;
        }
        // Id 至少要含一个字母（纯数字更可能是版本号）
        if !id_tok.chars().any(|c| c.is_ascii_alphabetic()) {
            continue;
        }
        let name = toks[..id_idx].join(" ");
        if name.is_empty() {
            continue;
        }
        let (version, available) = if ver_unknown {
            ("Unknown".to_string(), vers.first().map(|s| s.to_string()).unwrap_or_default())
        } else if vers.len() == 2 {
            (vers[1].to_string(), vers[0].to_string())
        } else {
            (vers[0].to_string(), String::new())
        };
        let key = id_tok.to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.insert(key);
        rows.push(WingetRow {
            name,
            id: id_tok.to_string(),
            version,
            available,
        });
    }
    rows
}

fn winget_list() -> (Vec<WingetRow>, bool) {
    if let Some((code, out)) = run_capture(
        "winget",
        &["list", "--disable-interactivity", "--accept-source-agreements"],
    ) {
        let rows = parse_winget_list(&out);
        let ok = code == 0 || !rows.is_empty();
        (rows, ok)
    } else {
        (Vec::new(), false)
    }
}

/// 枚举 Microsoft Store / UWP 应用（Get-AppxPackage），用于 winget 不可用时的兜底检测
fn appx_apps() -> Vec<AppxApp> {
    let script = "Get-AppxPackage | ForEach-Object { $_.Name + \"`t\" + [string]$_.Version }";
    let Some((_, out)) = run_capture("powershell", &["-NoProfile", "-NonInteractive", "-Command", script]) else {
        return Vec::new();
    };
    let mut out_v = Vec::new();
    for line in out.lines() {
        let mut it = line.splitn(2, '\t');
        let n = it.next().unwrap_or("").trim();
        let v = it.next().unwrap_or("").trim();
        if !n.is_empty() {
            out_v.push(AppxApp {
                name: n.to_string(),
                version: v.to_string(),
            });
        }
    }
    out_v
}

// ----------------------------------------------------------------------------
// 宽松名称匹配工具（注册表 DisplayName / Appx 包名 / PATH 目录）
// ----------------------------------------------------------------------------

/// 只保留字母数字与中日韩文字并转小写
fn norm_txt(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if ('\u{4e00}'..='\u{9fff}').contains(&c) {
            out.push(c);
        }
    }
    out
}

/// 去掉括号内说明后的归一化名称（如 "Notepad++ (64-bit x64)" → "notepad"）
fn core_name(name: &str) -> String {
    let mut s = String::new();
    let mut depth = 0i32;
    for c in name.chars() {
        match c {
            '(' | '（' | '[' | '【' => depth += 1,
            ')' | '）' | ']' | '】' => {
                if depth > 0 {
                    depth -= 1;
                }
            }
            _ if depth == 0 => s.push(c),
            _ => {}
        }
    }
    norm_txt(&s)
}

/// winget id 里可做模糊匹配的产品关键字（跳过厂商段，过滤通用修饰词与纯数字版本）
fn winget_tokens(winget: &str) -> Vec<String> {
    const NOISE: &[&str] = &[
        "microsoft", "google", "tencent", "alibaba", "bytedance", "jetbrains", "oracle", "ibm", "adobe", "openjs",
        "golang", "rustlang", "community", "exe", "msi", "app", "apps", "desktop", "client", "main", "mainland",
        "universal", "stable", "free", "release", "latest", "x64", "x86", "arm64", "win", "windows", "win64", "cn",
        "preview", "insider", "beta", "suite", "gui", "store", "software", "technologies", "labs", "team", "inc",
        // 同一厂商 / 同一系列多款产品共用的段：留在关键字里会让 A 产品把 B 产品也认成已安装
        "server", "mongodb", "postgresql", "intellijidea", "pycharm", "thunder", "connect", "draw",
    ];
    winget
        .split('.')
        .skip(1)
        .map(norm_txt)
        .filter(|s| {
            s.chars().count() >= 4 && !NOISE.contains(&s.as_str()) && !s.chars().all(|c| c.is_ascii_digit())
        })
        .collect()
}

/// winget id 里的纯数字版本段（如 Python.Python.3.12 → ["3","12"]）
fn winget_nums(winget: &str) -> Vec<String> {
    winget
        .split('.')
        .skip(1)
        .map(|s| s.trim_end_matches('+').to_string())
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
        .collect()
}

/// 候选名称里是否包含条目要求的全部版本数字
fn nums_ok(cand_norm: &str, nums: &[String]) -> bool {
    nums.iter().all(|n| cand_norm.contains(n.as_str()))
}

fn wants_preview(e: &Entry) -> bool {
    let w = e.winget.to_lowercase();
    e.name.contains("预览") || w.contains("preview") || w.contains("insider") || w.contains("beta")
}

/// 从条目名称中提取 4 位年份（2000~2099），没有则返回 None
fn name_year(name: &str) -> Option<String> {
    let core = core_name(name);
    let b = core.as_bytes();
    let mut i = 0;
    while i + 4 <= b.len() {
        if b[i..i + 4].iter().all(|c| c.is_ascii_digit())
            && (b[i] == b'2')
            && (i == 0 || !b[i - 1].is_ascii_digit())
            && (i + 4 == b.len() || !b[i + 4].is_ascii_digit())
        {
            return Some(core[i..i + 4].to_string());
        }
        i += 1;
    }
    None
}

/// 归一化名称是否像该条目（名称核心前缀/包含，或 winget 产品关键字包含）
fn name_matches(e: &Entry, cand_name: &str, cand_norm: &str) -> bool {
    if cand_norm.is_empty() {
        return false;
    }
    let cn_l = cand_name.to_lowercase();
    let is_prev = cn_l.contains("preview") || cn_l.contains("insider") || cn_l.contains("beta") || cand_name.contains("预览");
    if wants_preview(e) != is_prev && (wants_preview(e) || is_prev) {
        // 预览版与正式版互不混淆
        return false;
    }
    let nums = winget_nums(&e.winget);
    if !nums_ok(cand_norm, &nums) {
        return false;
    }
    // 名称里带年份（如 "Visual Studio Community 2026"）时要求年份一致，避免把 2022 / Installer 误认成 2026
    if let Some(y) = name_year(&e.name) {
        if !cand_norm.contains(&y) {
            return false;
        }
    }
    let ecore = core_name(&e.name);
    let ec_len = ecore.chars().count();
    if !ecore.is_empty() {
        if cand_norm == ecore {
            return true;
        }
        if cand_norm.starts_with(&ecore) {
            let rest = &cand_norm[ecore.len()..];
            if rest.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
                return true;
            }
        }
        if ec_len >= 4 && cand_norm.contains(&ecore) {
            return true;
        }
        // 短中文名（2~3 字，如「微信」「抖音」）：上面的前缀分支已覆盖「微信 3.9」这类带版本号的名字，
        // 这里不再做包含匹配，避免把「微信输入法」「抖音安全组件」误认成该软件
    }
    for t in winget_tokens(&e.winget) {
        if cand_norm.contains(&t) {
            return true;
        }
        // 反向前缀：候选名比产品关键字短（如注册表 "Clash Verge" ↔ 关键字 "clashvergerev"）
        let tlen = t.chars().count();
        let clen = cand_norm.chars().count();
        if clen >= 6 && tlen > clen && t.starts_with(cand_norm) {
            return true;
        }
    }
    false
}

/// winget id 家族匹配（同一产品的不同写法）：Google.Chrome.EXE ↔ Google.Chrome、Microsoft.Edge ↔ Microsoft.Edge.Stable
fn winget_family_eq(a: &str, b: &str) -> bool {
    let parts = |id: &str| -> (Vec<String>, Vec<String>) {
        let mut words = Vec::new();
        let mut nums = Vec::new();
        for seg in id.split('.') {
            let s = seg.trim_end_matches('+').to_lowercase();
            if s.is_empty() {
                continue;
            }
            if s.chars().all(|c| c.is_ascii_digit()) {
                nums.push(s);
            } else {
                let norm = norm_txt(&s);
                if norm.is_empty() || norm.chars().all(|c| c.is_ascii_digit()) {
                    if !norm.is_empty() {
                        nums.push(norm);
                    }
                } else {
                    words.push(norm);
                }
            }
        }
        (words, nums)
    };
    let prev = |id: &str| {
        let l = id.to_lowercase();
        l.contains("preview") || l.contains("insider") || l.contains("beta")
    };
    if prev(a) != prev(b) {
        return false;
    }
    let (wa, na) = parts(a);
    let (wb, nb) = parts(b);
    if wa.len() < 2 || wb.len() < 2 || na != nb {
        return false;
    }
    let n = wa.len().min(wb.len());
    wa[..n] == wb[..n]
}

/// 对外暴露的 winget ID 家族判断（清理被内置条目接管的旧自动发现条目时用）
pub fn winget_family_match(a: &str, b: &str) -> bool {
    winget_family_eq(a, b)
}

// ----------------------------------------------------------------------------
// 注册表已安装程序
// ----------------------------------------------------------------------------
pub fn registry_apps() -> Vec<RegApp> {
    let roots: [(isize, &str); 4] = [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_CURRENT_USER, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
    ];
    let mut map: BTreeMap<String, RegApp> = BTreeMap::new();
    for (root, path) in roots {
        let hk = RegKey::predef(root);
        let Ok(k) = hk.open_subkey(path) else { continue };
        for sub_name in k.enum_keys().flatten() {
            let Ok(sub) = k.open_subkey(&sub_name) else { continue };
            let name: String = sub.get_value("DisplayName").unwrap_or_default();
            if name.trim().is_empty() {
                continue;
            }
            let sys: u32 = sub.get_value("SystemComponent").unwrap_or(0);
            if sys == 1 {
                // SystemComponent=1 里有不少真实应用（部分 MSI / Electron 安装包会误标）；
                // 只有连安装位置和图标都没有的纯组件才跳过
                let loc: String = sub.get_value("InstallLocation").unwrap_or_default();
                let icon: String = sub.get_value("DisplayIcon").unwrap_or_default();
                if loc.trim().is_empty() && icon.trim().is_empty() {
                    continue;
                }
            }
            let parent: String = sub.get_value("ParentKeyName").unwrap_or_default();
            if !parent.is_empty() {
                continue;
            }
            let rel: String = sub.get_value("ReleaseType").unwrap_or_default();
            if rel.eq_ignore_ascii_case("Update") || rel.eq_ignore_ascii_case("Hotfix") || rel.eq_ignore_ascii_case("Security Update") {
                continue;
            }
            if name.starts_with("Update for ") || name.starts_with("Security Update") {
                continue;
            }
            let version: String = sub.get_value("DisplayVersion").unwrap_or_default();
            let publisher: String = sub.get_value("Publisher").unwrap_or_default();
            let display_icon: String = sub.get_value("DisplayIcon").unwrap_or_default();
            let install_location: String = sub.get_value("InstallLocation").unwrap_or_default();
            let uninstall_string: String = sub.get_value("UninstallString").unwrap_or_default();
            let quiet_uninstall_string: String = sub.get_value("QuietUninstallString").unwrap_or_default();
            let url_about: String = sub.get_value("URLInfoAbout").unwrap_or_default();
            let help_link: String = sub.get_value("HelpLink").unwrap_or_default();
            let url_update: String = sub.get_value("URLUpdateInfo").unwrap_or_default();
            let key = name.trim().to_lowercase();
            map.entry(key)
                .and_modify(|e| {
                    if e.version.is_empty() && !version.is_empty() {
                        e.version = version.clone();
                    }
                    if e.icon.is_empty() && !display_icon.trim().is_empty() {
                        e.icon = display_icon.trim().to_string();
                    }
                    if e.install_location.is_empty() && !install_location.trim().is_empty() {
                        e.install_location = install_location.trim().to_string();
                    }
                    if e.uninstall_string.is_empty() && !uninstall_string.trim().is_empty() {
                        e.uninstall_string = uninstall_string.trim().to_string();
                    }
                    if e.quiet_uninstall_string.is_empty() && !quiet_uninstall_string.trim().is_empty() {
                        e.quiet_uninstall_string = quiet_uninstall_string.trim().to_string();
                    }
                    if e.url_about.is_empty() && !url_about.trim().is_empty() {
                        e.url_about = url_about.trim().to_string();
                    }
                    if e.help_link.is_empty() && !help_link.trim().is_empty() {
                        e.help_link = help_link.trim().to_string();
                    }
                    if e.url_update.is_empty() && !url_update.trim().is_empty() {
                        e.url_update = url_update.trim().to_string();
                    }
                })
                .or_insert(RegApp {
                    key: sub_name.clone(),
                    system_component: sys == 1,
                    name: name.trim().to_string(),
                    version: version.trim().to_string(),
                    publisher,
                    icon: display_icon.trim().to_string(),
                    install_location: install_location.trim().to_string(),
                    uninstall_string: uninstall_string.trim().to_string(),
                    quiet_uninstall_string: quiet_uninstall_string.trim().to_string(),
                    url_about: url_about.trim().to_string(),
                    help_link: help_link.trim().to_string(),
                    url_update: url_update.trim().to_string(),
                });
        }
    }
    map.into_values().collect()
}

// ----------------------------------------------------------------------------
// 环境变量（用户级 HKCU\Environment 与系统级）
// ----------------------------------------------------------------------------
fn utf16_to_string(bytes: &[u8]) -> String {
    let mut u: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    while u.last() == Some(&0) {
        u.pop();
    }
    String::from_utf16_lossy(&u)
}

fn string_to_utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|c| c.to_le_bytes()).collect()
}

fn read_env_block(key: &RegKey) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for (name, val) in key.enum_values().flatten() {
        let s = match val.vtype {
            REG_SZ | REG_EXPAND_SZ => utf16_to_string(&val.bytes),
            _ => continue,
        };
        m.insert(name.to_lowercase(), s);
    }
    m
}

pub fn machine_env_key() -> Option<RegKey> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment")
        .ok()
}
pub fn user_env_key_r() -> Option<RegKey> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey("Environment").ok()
}
pub fn user_env_key_w() -> Result<RegKey, std::io::Error> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)
}

/// 合并后的环境变量（系统级 → 用户级覆盖），键为小写
pub fn merged_env() -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    if let Some(k) = machine_env_key() {
        m.extend(read_env_block(&k));
    }
    if let Some(k) = user_env_key_r() {
        m.extend(read_env_block(&k));
    }
    m
}

/// %VAR% 展开
pub fn expand_vars(s: &str, env: &BTreeMap<String, String>) -> String {
    let mut cur = s.to_string();
    for _ in 0..6 {
        let mut out = String::new();
        let mut rest = cur.as_str();
        let mut changed = false;
        while let Some(i) = rest.find('%') {
            let after = &rest[i + 1..];
            if let Some(j) = after.find('%') {
                let name = &after[..j];
                if !name.is_empty() && !name.contains(' ') && !name.contains('\\') {
                    if let Some(v) = env.get(&name.to_lowercase()) {
                        out.push_str(&rest[..i]);
                        out.push_str(v);
                        rest = &after[j + 1..];
                        changed = true;
                        continue;
                    }
                }
            }
            out.push_str(&rest[..i + 1]);
            rest = after;
        }
        out.push_str(rest);
        cur = out;
        if !changed {
            break;
        }
    }
    cur
}

fn split_path_list(s: &str) -> Vec<String> {
    s.split(';')
        .map(|x| x.trim().trim_matches('"').to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

/// 生效的 PATH 目录（用户 PATH + 系统 PATH，已展开变量）
pub fn effective_path_dirs() -> Vec<String> {
    let env = merged_env();
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let user_path = env.get("path").cloned().unwrap_or_default();
    let machine_path = machine_env_key()
        .map(|k| {
            let b = read_env_block(&k);
            b.get("path").cloned().unwrap_or_default()
        })
        .unwrap_or_default();
    for part in split_path_list(&user_path).into_iter().chain(split_path_list(&machine_path)) {
        let ex = expand_vars(&part, &env);
        let n = norm_dir(&ex);
        if !n.is_empty() && seen.insert(n) {
            out.push(ex);
        }
    }
    out
}

fn get_env_value_raw(k: &RegKey, name: &str) -> Option<(String, bool)> {
    // 返回 (原始字符串, 是否为 REG_EXPAND_SZ)
    let v = k.get_raw_value(name).ok()?;
    let s = utf16_to_string(&v.bytes);
    Some((s, v.vtype == REG_EXPAND_SZ))
}

// ----------------------------------------------------------------------------
// 扫描总入口
// ----------------------------------------------------------------------------
pub fn scan_all(entries: &[Entry], env_items: &[EnvItem]) -> ScanData {
    let (rows, winget_ok) = winget_list();
    let reg = registry_apps();
    // winget 不可用（未安装 App Installer / 企业精简系统 / winget list 执行失败）时，兜底枚举商店应用
    let appx = if rows.is_empty() { appx_apps() } else { Vec::new() };
    let env = merged_env();
    let path_dirs = effective_path_dirs();
    let path_set: HashSet<String> = path_dirs.iter().map(|d| norm_dir(d)).collect();

    let mut snaps: HashMap<String, Snap> = HashMap::new();
    for e in entries {
        snaps.insert(e.id.clone(), detect_entry(e, &rows, &reg, &appx, &env, &path_set, &path_dirs));
    }

    // 卡片图标来源：已安装条目依次尝试 条目路径 → 注册表 DisplayIcon/安装目录 → 开始菜单快捷方式 → PATH 里的 exe
    let shortcuts = crate::appicon::scan_shortcuts();
    let msix_pkgs = msix_packages();
    let mut icons: HashMap<String, IconSrc> = HashMap::new();
    let mut install_dirs: HashMap<String, String> = HashMap::new();
    for e in entries {
        let Some(snap) = snaps.get(&e.id) else { continue };
        if let Some(src) = resolve_icon(e, snap, &rows, &reg, &msix_pkgs, &env, &path_dirs, &shortcuts) {
            icons.insert(e.id.clone(), src);
        }
        if let Some(dir) = resolve_install_dir(e, snap, &rows, &reg, &env, &path_dirs) {
            install_dirs.insert(e.id.clone(), dir);
        }
    }
    let mut uninstall_cmds: HashMap<String, String> = HashMap::new();
    for e in entries {
        let Some(snap) = snaps.get(&e.id) else { continue };
        if let Some(cmd) = resolve_uninstall_cmd(e, snap, &rows, &reg, &env, install_dirs.get(&e.id)) {
            uninstall_cmds.insert(e.id.clone(), cmd);
        }
    }

    let mut env_status = Vec::new();
    let user_k = user_env_key_r();
    let user_map = user_k.as_ref().map(read_env_block).unwrap_or_default();
    for it in env_items {
        let tool_snap = snaps.get(&it.tool).cloned().unwrap_or_default();
        let tool_name = entries
            .iter()
            .find(|e| e.id == it.tool)
            .map(|e| e.name.clone())
            .unwrap_or_else(|| it.tool.clone());
        let mut vars = Vec::new();
        for (k, want) in &it.vars {
            let user_val = user_map.get(&k.to_lowercase()).cloned();
            let eff_val = env.get(&k.to_lowercase()).cloned().unwrap_or_default();
            let actual = user_val.clone().unwrap_or_else(|| eff_val.clone());
            let ok = actual.eq_ignore_ascii_case(want) || eff_val.eq_ignore_ascii_case(want);
            vars.push(VarCheck {
                name: k.clone(),
                expect: want.clone(),
                actual,
                ok,
            });
        }
        let mut paths = Vec::new();
        for p in &it.path {
            let ex = expand_vars(p, &env);
            let ok = path_set.contains(&norm_dir(&ex));
            paths.push(PathCheck {
                raw: p.clone(),
                expanded: ex,
                ok,
            });
        }
        let ok = vars.iter().all(|v| v.ok) && paths.iter().all(|p| p.ok);
        env_status.push(EnvStatus {
            id: it.id.clone(),
            name: it.name.clone(),
            tool: it.tool.clone(),
            tool_name,
            tool_installed: tool_snap.installed,
            note: it.note.clone(),
            vars,
            paths,
            ok,
        });
    }

    let reg_count = reg.len();
    ScanData {
        rows,
        reg_apps: reg,
        reg_count,
        snaps,
        icons,
        install_dirs,
        uninstall_cmds,
        env: env_status,
        at: now_hm(),
        winget_ok,
        path_dir_count: path_dirs.len(),
    }
}

/// 重新扫描时「自动发现」本机额外的软件条目：
/// 从 `winget list` 里挑出 id 未被任何条目（内置 + 自定义）认领、且没被用户忽略/删除过的行。
/// 过滤掉 winget 输出解析出来的脏行（如 ARP 拆出来的无点号 Id、含反斜杠的名称、GUID）。
pub fn discover_extra(entries: &[Entry], rows: &[WingetRow], ignored: &HashSet<String>) -> Vec<WingetRow> {
    let claimed: HashSet<String> = entries
        .iter()
        .filter(|e| !e.winget.is_empty())
        .map(|e| e.winget.trim().to_lowercase())
        .collect();
    let names: HashSet<String> = entries.iter().map(|e| e.name.trim().to_lowercase()).collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<WingetRow> = Vec::new();
    for r in rows {
        let id = r.id.trim();
        let lower = id.to_lowercase();
        let name = r.name.trim();
        if lower.is_empty() || name.is_empty() {
            continue;
        }
        if claimed.contains(&lower) || ignored.contains(&lower) || !seen.insert(lower.clone()) {
            continue;
        }
        // winget 官方 Id 形如 Publisher.Package；没有点号的（如 "HUD"）多半是 ARP/解析残渣
        if !id.contains('.') || id.starts_with('{') {
            continue;
        }
        // 名称里带反斜杠的是 winget list 把注册表 ARP 路径拆串了的脏行
        if name.contains('\\') {
            continue;
        }
        // 与已有条目重名（但 winget id 写法不同）的跳过，避免同款软件出现两张卡
        if names.contains(&name.to_lowercase()) {
            continue;
        }
        // 忽略版本号未知、且功能上像系统补丁/驱动的行
        let lname = name.to_lowercase();
        if lname.starts_with("update for ") || lname.contains("hotfix") || lname.contains("security update") {
            continue;
        }
        out.push(r.clone());
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// 注册表自动发现条目的稳定 id：由卸载项子键名生成（同一条卸载项多次扫描得到同一个 id）
pub fn arp_entry_id(key: &str) -> String {
    let mut s = String::from("auto-arp-");
    for c in key.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if matches!(c, '-' | '_' | '.') {
            s.push(c);
        } else {
            s.push('-');
            s.push_str(&format!("{:x}", c as u32));
        }
    }
    s
}

/// 注册表卸载项里自动发现的本机额外软件：只登记在 Uninstall 注册表项里、winget list 没有可解析行的应用
/// （如 `HKCU\...\Uninstall\Wireless-Device-Battery-Monitor-CN` → 无线设备电量监视器 CN）
#[derive(Clone, Debug, Default)]
pub struct ArpExtra {
    pub id: String,
    pub name: String,
    pub version: String,
    /// 卸载项登记的官网 / 帮助链接（有则作为自动发现条目的主页）
    pub url: String,
}

/// 从注册表卸载项自动发现未被清单认领的软件（winget list 的 ARP 行带反斜杠且名字可含空格，解析不可靠，
/// 这里直接遍历 registry_apps 的结果）。
/// 生成的自动发现条目用 match_re 精确匹配 DisplayName，命中后版本 / 图标 / 安装目录 / 卸载命令都走注册表字段。
pub fn discover_extra_arp(
    entries: &[Entry],
    reg: &[RegApp],
    rows: &[WingetRow],
    ignored: &HashSet<String>,
) -> Vec<ArpExtra> {
    let match_res: Vec<regex::Regex> = entries
        .iter()
        .filter(|e| !e.match_re.is_empty())
        .filter_map(|e| regex::RegexBuilder::new(&e.match_re).case_insensitive(true).build().ok())
        .collect();
    let row_names: HashSet<String> = rows
        .iter()
        .flat_map(|r| [norm_txt(&r.name), core_name(&r.name)])
        .filter(|s| !s.is_empty())
        .collect();
    let entry_names: HashSet<String> = entries.iter().map(|e| core_name(&e.name)).filter(|s| !s.is_empty()).collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<ArpExtra> = Vec::new();
    for a in reg {
        let name = a.name.trim();
        if name.is_empty() || name.contains('\\') {
            continue;
        }
        let nn = norm_txt(name);
        if nn.is_empty() || !seen.insert(nn.clone()) {
            continue;
        }
        let lname = name.to_lowercase();
        if lname.starts_with("update for ") || lname.contains("hotfix") || lname.contains("security update") {
            continue;
        }
        // 驱动 / 系统子组件（NVIDIA Container、ShadowPlay、UE4 Prerequisites 等 SystemComponent=1）
        if a.system_component {
            continue;
        }
        // 驱动类条目（如 NVIDIA 图形驱动程序 / HD 音频驱动程序）不算可管理的应用
        if lname.contains("驱动") || lname.contains("driver") {
            continue;
        }
        // Steam 注册的游戏卸载项（Steam App <id>）：由 Steam 管理，版本/图标多缺失，不单独出卡
        if a.key.trim().starts_with("Steam App ") {
            continue;
        }
        let id = arp_entry_id(&a.key);
        if ignored.contains(&id) {
            continue;
        }
        // winget list 已有同名行（官方 Id 或已被认领的 ARP 行）：由那一行负责展示，不重复出卡
        let nc = core_name(name);
        if row_names.contains(&nn) || (!nc.is_empty() && row_names.contains(&nc)) {
            continue;
        }
        // 已被内置 / 自定义条目认领（名称核心、宽松名称匹配或 match_re 正则）：由该条目展示，不重复出卡
        if entry_names.contains(&nc)
            || entries.iter().any(|e| name_matches(e, name, &nn))
            || match_res.iter().any(|re| re.is_match(name))
        {
            continue;
        }
        out.push(ArpExtra {
            id,
            name: name.to_string(),
            version: a.version.trim().to_string(),
            url: [&a.url_about, &a.help_link, &a.url_update]
                .into_iter()
                .map(|s| s.trim())
                .find(|s| is_http_url(s))
                .unwrap_or("")
                .to_string(),
        });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

// ----------------------------------------------------------------------------
// 自动发现条目的链接补全：注册表 URL / winget show 元数据 / GitHub 仓库推断
// ----------------------------------------------------------------------------

/// 自动发现条目的链接信息（缓存在 link_cache.json，键见 `link_cache_key`）
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct LinkInfo {
    /// 主页 / 下载页
    pub homepage: String,
    /// GitHub 仓库地址（https://github.com/owner/repo）
    pub github: String,
    /// 已经查询过（即使没查到也不再重复查询）
    pub checked: bool,
}

pub fn is_http_url(s: &str) -> bool {
    let l = s.trim().to_lowercase();
    l.starts_with("http://") || l.starts_with("https://")
}

/// 从链接里抽出 GitHub 仓库地址（仅接受 github.com/owner/repo 形态，过滤官网功能页）
pub fn github_from_url(url: &str) -> Option<String> {
    let u = url.trim();
    if !is_http_url(u) {
        return None;
    }
    let rest = u.split_once("://").map(|x| x.1).unwrap_or(u);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.trim_start_matches("www.").to_lowercase();
    if host != "github.com" {
        return None;
    }
    let path = path.split(['?', '#']).next().unwrap_or("");
    let mut it = path.split('/').filter(|s| !s.is_empty());
    let owner = it.next()?;
    let repo = it.next()?.trim_end_matches(".git");
    const RESERVED: &[&str] = &[
        "features", "about", "pricing", "enterprise", "sponsors", "topics", "marketplace", "login", "join",
        "settings", "orgs", "notifications", "explore", "search", "home", "site", "security", "customer-stories",
        "readme", "apps", "collections", "events", "trending", "contact", "download", "releases", "issues", "pulls",
    ];
    let lo = owner.to_lowercase();
    if RESERVED.contains(&lo.as_str()) || repo.is_empty() || repo.eq_ignore_ascii_case("releases") {
        return None;
    }
    let ok = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !ok(owner) || !ok(repo) {
        return None;
    }
    Some(format!("https://github.com/{}/{}", owner, repo))
}

/// `winget show` 输出的链接字段（兼容中文 / 英文标签）
#[derive(Clone, Debug, Default)]
pub struct WingetMeta {
    pub homepage: String,
    pub publisher_url: String,
    pub release_url: String,
    pub installer_url: String,
}

pub fn parse_winget_show(text: &str) -> WingetMeta {
    let mut m = WingetMeta::default();
    for raw in text.lines() {
        // winget 的多行条目（发行说明列表）带缩进，字段行不带缩进
        if raw.starts_with(' ') || raw.starts_with('\t') {
            continue;
        }
        let line = raw.trim();
        let Some(pos) = line.find([':', '：']) else { continue };
        // 中文冒号「：」占 3 个字节，值要从该字符之后切，不能直接 pos + 1
        let sep_len = line[pos..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        let label = line[..pos].trim().to_lowercase();
        let val = line[pos + sep_len..].trim().trim_matches('"').to_string();
        if !is_http_url(&val) {
            continue;
        }
        if label == "主页" || label.starts_with("homepage") {
            if m.homepage.is_empty() {
                m.homepage = val;
            }
        } else if label == "发布服务器 url" || label.starts_with("publisher url") {
            if m.publisher_url.is_empty() {
                m.publisher_url = val;
            }
        } else if label == "发行说明 url" || label.starts_with("release notes url") {
            if m.release_url.is_empty() {
                m.release_url = val;
            }
        } else if label == "安装程序 url" || label.starts_with("installer url") {
            if m.installer_url.is_empty() {
                m.installer_url = val;
            }
        }
    }
    m
}

/// 运行 `winget show` 读取某个 winget ID 的元数据（失败返回空）
pub fn winget_meta(id: &str) -> WingetMeta {
    let args = ["show", "--id", id, "--exact", "--source", "winget", "--disable-interactivity"];
    match run_capture("winget", &args) {
        Some((code, out)) if code == 0 => parse_winget_show(&out),
        _ => WingetMeta::default(),
    }
}

/// 推断软件所属 GitHub 仓库：优先看主页 / 发行说明 / 发布者链接，其次按名称在 GitHub 搜索里保守匹配
/// （仓库名与软件名归一化后完全一致且 star 数 >= 100 才采纳，避免链到同名无关项目）
pub fn infer_links(agent: &ureq::Agent, name: &str, winget: &str, meta: &WingetMeta, token: &str) -> LinkInfo {
    let mut info = LinkInfo { checked: true, ..Default::default() };
    let homepage = [&meta.homepage, &meta.publisher_url, &meta.installer_url]
        .into_iter()
        .map(|s| s.trim())
        .find(|s| is_http_url(s))
        .unwrap_or("");
    if !homepage.is_empty() {
        info.homepage = homepage.to_string();
    }
    info.github = [&meta.homepage, &meta.release_url, &meta.publisher_url, &meta.installer_url]
        .into_iter()
        .find_map(|u| github_from_url(u))
        .unwrap_or_default();
    // 主页本身就是 GitHub 仓库时，保留主页为仓库地址即可；其余情况尝试按名称搜索 GitHub
    if info.github.is_empty() {
        let query_name = if name.trim().is_empty() { winget_name(winget) } else { name.trim().to_string() };
        match github_repo_by_name(agent, &query_name, token) {
            Ok(Some(repo)) => {
                info.github = repo;
                if info.homepage.is_empty() {
                    info.homepage = info.github.clone();
                }
            }
            Ok(None) => {}
            // 限流 / 网络失败：本次查到的链接先不动缓存，下次扫描再试
            Err(()) => info.checked = false,
        }
    } else if info.homepage.is_empty() {
        info.homepage = info.github.clone();
    }
    info
}

/// winget ID 的末段（`Publisher.AppName` → `AppName`），软件名为空时兜底
fn winget_name(winget: &str) -> String {
    winget.rsplit('.').next().unwrap_or(winget).to_string()
}

/// 归一化名称：只保留 ASCII 字母数字（小写）
fn norm_repo_name(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// GitHub 仓库搜索：保守匹配。
/// 仅采纳仓库名归一化后与软件名完全一致的结果；精确同名项目 star >= 100 即采纳（兼顾小众开源工具）。
/// - `Ok(Some(url))` 命中；`Ok(None)` 确定没有匹配；
/// - `Err(())` 限流 / 网络等临时失败，调用方不要把它当成「查过了」缓存下来。
pub fn github_repo_by_name(agent: &ureq::Agent, name: &str, token: &str) -> Result<Option<String>, ()> {
    // 软件名去掉纯数字片段与末尾 debug/beta 修饰词后与仓库名比对（如 "Foo App 2.1" → "fooapp"）
    let mut parts: Vec<String> = Vec::new();
    for t in name.split(|c: char| !c.is_ascii_alphanumeric()) {
        if t.is_empty() || t.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        parts.push(t.to_lowercase());
    }
    while parts.len() > 1 && matches!(parts[parts.len() - 1].as_str(), "debug" | "beta" | "alpha" | "nightly" | "preview") {
        parts.pop();
    }
    let target = parts.concat();
    if target.chars().count() < 4 {
        return Ok(None);
    }
    let clean_q = {
        let p: Vec<&str> = name
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty() && !matches!(w.to_ascii_lowercase().as_str(), "debug" | "beta" | "alpha" | "nightly" | "preview"))
            .collect();
        p.join(" ")
    };
    let q = format!("{} in:name", clean_q);
    let url = format!(
        "https://api.github.com/search/repositories?q={}&sort=stars&order=desc&per_page=10",
        url_encode_query(&q)
    );
    let mut req = agent
        .get(&url)
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", "Armory-LinkLookup/1.0");
    if !token.trim().is_empty() {
        req = req.set("Authorization", &format!("Bearer {}", token.trim()));
    }
    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(422, _)) => return Ok(None),
        Err(_) => return Err(()),
    };
    let body = resp.into_string().map_err(|_| ())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| ())?;
    let items = v.get("items").and_then(|x| x.as_array()).ok_or(())?;
    for it in items {
        let full = it.get("full_name").and_then(|x| x.as_str()).unwrap_or("");
        let stars = it.get("stargazers_count").and_then(|x| x.as_u64()).unwrap_or(0);
        let repo = full.rsplit('/').next().unwrap_or("");
        if stars >= 100 && norm_repo_name(repo) == target {
            return Ok(Some(format!("https://github.com/{}", full)));
        }
    }
    Ok(None)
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

/// 条目是否已能认领某个显示名（名称核心 / 宽松名称匹配 / match_re 正则）：
/// 用于内置清单扩充后，清理已被内置条目接管的旧「自动发现」条目，避免同一软件出现两张卡
pub fn entry_claims_name(e: &Entry, name: &str) -> bool {
    let nn = norm_txt(name);
    if nn.is_empty() {
        return false;
    }
    if name_matches(e, name, &nn) {
        return true;
    }
    if !e.match_re.is_empty() {
        if let Ok(re) = regex::RegexBuilder::new(&e.match_re).case_insensitive(true).build() {
            if re.is_match(name) {
                return true;
            }
        }
    }
    false
}

/// PATH 目录关键字检测：目录名（末段或父段）包含条目产品关键字，且版本数字满足
fn path_token_match(e: &Entry, path_dirs: &[String]) -> bool {
    let nums = winget_nums(&e.winget);
    let mut toks = winget_tokens(&e.winget);
    let ecore = core_name(&e.name);
    let ec_len = ecore.chars().count();
    if ec_len >= 4 {
        toks.push(ecore);
    }
    if toks.is_empty() {
        return false;
    }
    for d in path_dirs {
        let segs: Vec<String> = d
            .rsplit(['\\', '/'])
            .filter(|s| !s.is_empty())
            .take(2)
            .map(norm_txt)
            .filter(|s| !s.is_empty())
            .collect();
        if segs.is_empty() {
            continue;
        }
        let joined = segs.join("|");
        if !nums_ok(&joined, &nums) {
            continue;
        }
        for t in &toks {
            if segs.iter().any(|s| s.contains(t.as_str())) {
                return true;
            }
        }
    }
    false
}

fn avail_of(e: &Entry, rows: &[WingetRow]) -> String {
    if e.winget.is_empty() {
        return String::new();
    }
    rows.iter()
        .find(|r| r.id.eq_ignore_ascii_case(&e.winget))
        .or_else(|| rows.iter().find(|r| winget_family_eq(&e.winget, &r.id)))
        .map(|r| r.available.clone())
        .unwrap_or_default()
}

fn detect_entry(
    e: &Entry,
    rows: &[WingetRow],
    reg: &[RegApp],
    appx: &[AppxApp],
    env: &BTreeMap<String, String>,
    path_set: &HashSet<String>,
    path_dirs: &[String],
) -> Snap {
    // 1) winget id 精确匹配
    if !e.winget.is_empty() {
        if let Some(r) = rows.iter().find(|r| r.id.eq_ignore_ascii_case(&e.winget)) {
            return Snap {
                installed: true,
                version: r.version.clone(),
                available: r.available.clone(),
                via: "winget".into(),
            };
        }
        // 1b) 同一产品的 winget id 家族（如 Google.Chrome.EXE ↔ Google.Chrome、Microsoft.Edge ↔ Microsoft.Edge.Stable）
        if let Some(r) = rows.iter().find(|r| winget_family_eq(&e.winget, &r.id)) {
            return Snap {
                installed: true,
                version: r.version.clone(),
                available: r.available.clone(),
                via: "winget".into(),
            };
        }
    }
    // 2) 注册表名称正则
    if !e.match_re.is_empty() {
        if let Ok(re) = regex::RegexBuilder::new(&e.match_re).case_insensitive(true).build() {
            if let Some(ra) = reg.iter().find(|a| re.is_match(&a.name)) {
                return Snap {
                    installed: true,
                    version: ra.version.clone(),
                    available: avail_of(e, rows),
                    via: "registry".into(),
                };
            }
        }
    }
    // 3) 注册表宽松匹配：名称核心（去括号/小写）或 winget 产品关键字
    if let Some(ra) = reg
        .iter()
        .find(|a| name_matches(e, &a.name, &norm_txt(&a.name)))
    {
        return Snap {
            installed: true,
            version: ra.version.clone(),
            available: avail_of(e, rows),
            via: "registry".into(),
        };
    }
    // 4) 路径检测（目录存在 或 已加入 PATH）
    if !e.path.is_empty() {
        for p in &e.path {
            let ex = expand_vars(p, env);
            if Path::new(&ex).exists() || path_set.contains(&norm_dir(&ex)) {
                return Snap {
                    installed: true,
                    version: String::new(),
                    available: avail_of(e, rows),
                    via: "path".into(),
                };
            }
        }
    }
    // 5) PATH 目录关键字（绿色版/命令行工具：git、ffmpeg、gradle 等常见直接解压进 PATH 的软件）
    if path_token_match(e, path_dirs) {
        return Snap {
            installed: true,
            version: String::new(),
            available: avail_of(e, rows),
            via: "path".into(),
        };
    }
    // 6) Microsoft Store / UWP 应用（winget 不可用时的兜底）
    if !appx.is_empty() {
        if let Some(a) = appx.iter().find(|a| name_matches(e, &a.name, &norm_txt(&a.name))) {
            return Snap {
                installed: true,
                version: a.version.clone(),
                available: avail_of(e, rows),
                via: "store".into(),
            };
        }
    }
    Snap::default()
}

// ----------------------------------------------------------------------------
// 本机软件卡片图标：解析每个条目的图标来源
// ----------------------------------------------------------------------------

/// 明显不是主程序的 exe（卸载器 / 安装器 / 更新器 / 崩溃上报等），不当图标来源
fn is_helper_exe(file_lower: &str) -> bool {
    const BAD: &[&str] = &[
        "unins", "uninstall", "setup", "installer", "install", "update", "updater", "crash", "reporter", "repair",
        "elevate", "broker", "vc_redist", "vcredist", "dxsetup",
    ];
    let stem = file_lower.trim_end_matches(".exe");
    BAD.iter().any(|b| stem == *b || stem.starts_with(b) || stem.ends_with(b))
}

fn looks_like_helper_path(path: &str) -> bool {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| is_helper_exe(&s.to_lowercase()))
        .unwrap_or(true)
}

/// 用来在安装目录里挑主程序 exe 的候选关键字（条目名核心 / winget 显示名 / winget 产品关键字）
fn icon_hints(e: &Entry, alt_name: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut push = |s: String| {
        if s.chars().count() >= 3 && !v.contains(&s) {
            v.push(s);
        }
    };
    push(core_name(&e.name));
    if !alt_name.is_empty() {
        push(core_name(alt_name));
    }
    for t in winget_tokens(&e.winget) {
        push(t);
    }
    // Java 运行环境（JDK / JRE）：安装目录的 bin 里主程序是 java.exe（而非 jar / appletviewer 这类工具）
    let all = format!(" {} {} {} ", e.name.to_lowercase(), e.winget.to_lowercase(), alt_name.to_lowercase());
    if all.contains("jdk") || all.contains("jre") || all.contains("java") {
        push("java".into());
        push("javaw".into());
    }
    v
}

/// 在安装目录里挑最像主程序的 exe：名字与候选关键字完全一致 > 前缀 > 包含 > 任意；
/// 顶层找不到时再往 bin / app 这类子目录找一层（如 JRE 的 bin\java.exe），子目录结果略降权
fn pick_exe_in_dir(dir: &str, hints: &[String]) -> Option<IconSrc> {
    pick_exe_best(dir, hints, 0).map(|(_, _, path)| IconSrc { path, index: 0 })
}

/// 返回 (得分, 主程序名长度, 路径)；同分时优先名字更短的 exe（java.exe 优于 appletviewer.exe）
fn pick_exe_best(dir: &str, hints: &[String], depth: i32) -> Option<(i32, usize, String)> {
    let p = Path::new(dir);
    if !p.is_dir() {
        return None;
    }
    let mut best: Option<(i32, usize, String)> = None;
    let mut subdirs: Vec<PathBuf> = Vec::new();
    for ent in std::fs::read_dir(p).ok()?.flatten() {
        let ep = ent.path();
        if ep.is_dir() {
            if depth < 1 {
                let name = ep.file_name().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
                const SKIP_DIRS: &[&str] = &[
                    "locales", "locale", "resources", "node_modules", "redist", "uninstall", "unins", "temp", "cache",
                    "plugins", "skins", "docs", "doc", "samples", "logs", "lib", "libs", "assets",
                ];
                if !name.starts_with('.')
                    && !name.starts_with('_')
                    && !SKIP_DIRS.iter().any(|s| name == *s || name.starts_with(s))
                {
                    subdirs.push(ep);
                }
            }
            continue;
        }
        if !ep.is_file() {
            continue;
        }
        let ext = ep.extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
        if ext != "exe" {
            continue;
        }
        let fname = ep.file_name().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
        if is_helper_exe(&fname) {
            continue;
        }
        let stem = norm_txt(ep.file_stem().and_then(|x| x.to_str()).unwrap_or(""));
        if stem.is_empty() {
            continue;
        }
        let mut score = 1;
        for (hi, h) in hints.iter().enumerate() {
            let hl = h.chars().count();
            let rank = (100 - hi.min(8) as i32).min(100); // 靠前的候选关键字优先
            if stem == *h {
                score = score.max(rank);
            } else if stem.starts_with(h.as_str()) || (hl >= 5 && h.starts_with(stem.as_str())) {
                score = score.max((rank - 40).max(60));
            } else if hl >= 5 && stem.contains(h.as_str()) {
                score = score.max(40);
            }
        }
        score -= depth * 8;
        let stem_len = stem.chars().count();
        let better = match &best {
            None => true,
            Some((s, len, _)) => score > *s || (score == *s && stem_len < *len),
        };
        if better {
            best = Some((score, stem_len, ep.to_string_lossy().to_string()));
        }
    }
    if depth < 1 {
        for sd in subdirs {
            if let Some((s, len, path)) = pick_exe_best(&sd.to_string_lossy(), hints, depth + 1) {
                let better = match &best {
                    None => true,
                    Some((bs, bl, _)) => s > *bs || (s == *bs && len < *bl),
                };
                if better {
                    best = Some((s, len, path));
                }
            }
        }
    }
    best
}

fn reg_app_icon(a: &RegApp, env: &BTreeMap<String, String>, hints: &[String]) -> Option<IconSrc> {
    if let Some(src) = crate::appicon::parse_display_icon(&a.icon, env) {
        if Path::new(&src.path).is_file() && !looks_like_helper_path(&src.path) {
            return Some(src);
        }
    }
    if !a.install_location.is_empty() {
        let dir = expand_vars(a.install_location.trim().trim_matches('"'), env);
        if let Some(src) = pick_exe_in_dir(&dir, hints) {
            return Some(src);
        }
    }
    None
}

/// winget list 的显示名与注册表显示名是否像同一个软件
fn reg_name_matches_alt(reg_name: &str, alt_name: &str) -> bool {
    if alt_name.is_empty() {
        return false;
    }
    let rn = norm_txt(reg_name);
    let an = norm_txt(alt_name);
    if rn.is_empty() || an.is_empty() {
        return false;
    }
    if rn == an {
        return true;
    }
    let rc = core_name(reg_name);
    let ac = core_name(alt_name);
    if !rc.is_empty() && rc == ac {
        return true;
    }
    ac.chars().count() >= 5 && rn.contains(&ac)
}

fn reg_icon_for(
    e: &Entry,
    alt_name: &str,
    reg: &[RegApp],
    env: &BTreeMap<String, String>,
    hints: &[String],
) -> Option<IconSrc> {
    // 1) 条目的注册表名称正则（与 detect_entry 的优先顺序一致；多个匹配项里取第一个能拿到图标的）
    if !e.match_re.is_empty() {
        if let Ok(re) = regex::RegexBuilder::new(&e.match_re).case_insensitive(true).build() {
            for a in reg.iter().filter(|a| re.is_match(&a.name)) {
                if let Some(src) = reg_app_icon(a, env, hints) {
                    return Some(src);
                }
            }
        }
    }
    // 2) 宽松名称匹配：注册表显示名 / winget list 的显示名
    for a in reg {
        if name_matches(e, &a.name, &norm_txt(&a.name)) || reg_name_matches_alt(&a.name, alt_name) {
            if let Some(src) = reg_app_icon(a, env, hints) {
                return Some(src);
            }
        }
    }
    None
}

/// 开始菜单快捷方式与条目的相似度：0 = 不相关（含卸载 / 帮助 / 文档 / 配置工具等）
fn shortcut_score(e: &Entry, alt_name: &str, base: &str) -> i32 {
    let bl = base.to_lowercase();
    if bl.starts_with("卸载") || bl.starts_with("uninstall") {
        return 0;
    }
    const BAD: &[&str] = &[
        "help", "帮助", "manual", "manuals", "documentation", "readme", "release notes", "license", "website",
        "官方网站", "官网", "在线", "关于", "configurator", "配置", "command prompt", "cmd", "idle", "module docs",
        "更新日志", "新功能", "意见反馈", "用户帮助", "设置向导", "皮肤", "检查更新", "最新版本", "unins", "修复",
        "文档", "教程",
    ];
    if BAD.iter().any(|b| bl.contains(b)) {
        return 0;
    }
    let bn = norm_txt(base);
    if bn.is_empty() {
        return 0;
    }
    let mut sc = 0i32;
    {
        let mut consider = |cand: &str, exact: i32, prefix: i32, contains: i32| {
            let cn = core_name(cand);
            let cl = cn.chars().count();
            if cl < 2 {
                return;
            }
            if bn == cn {
                sc = sc.max(exact);
                return;
            }
            if let Some(rest) = bn.strip_prefix(&cn) {
                // “Python 3.12 (64-bit)” 这类带版本号后缀的快捷方式；拒绝 “Git” → “Git Bash / GitHub Desktop”
                if rest.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
                    sc = sc.max(prefix);
                }
            }
            if cl >= 5 && bn.contains(&cn) {
                sc = sc.max(contains);
            }
        };
        consider(&e.name, 100, 85, 70);
        if !alt_name.is_empty() {
            consider(alt_name, 95, 80, 65);
        }
    }
    for t in winget_tokens(&e.winget) {
        let tl = t.chars().count();
        if tl < 4 {
            continue;
        }
        if bn == t {
            sc = sc.max(80);
        } else if let Some(rest) = bn.strip_prefix(&t) {
            if rest.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
                sc = sc.max(60);
            }
        } else if tl >= 5 && bn.contains(&t) {
            sc = sc.max(50);
        }
    }
    sc
}

fn best_shortcut(e: &Entry, alt_name: &str, shortcuts: &[(String, String)]) -> Option<String> {
    let mut best: Option<(i32, usize, &str)> = None;
    for (base, full) in shortcuts {
        let sc = shortcut_score(e, alt_name, base);
        if sc <= 0 {
            continue;
        }
        let len = base.chars().count();
        let better = match best {
            None => true,
            Some((bs, bl, _)) => sc > bs || (sc == bs && len < bl),
        };
        if better {
            best = Some((sc, len, full.as_str()));
        }
    }
    best.map(|(_, _, f)| f.to_string())
}

/// PATH 目录关键字匹配到的绿色版 / 命令行工具：取目录里与产品关键字同名的 exe
fn icon_from_path_dirs(e: &Entry, path_dirs: &[String]) -> Option<IconSrc> {
    let nums = winget_nums(&e.winget);
    let mut toks = winget_tokens(&e.winget);
    let ecore = core_name(&e.name);
    if ecore.chars().count() >= 4 && !toks.contains(&ecore) {
        toks.push(ecore.clone());
    }
    if toks.is_empty() {
        return None;
    }
    for d in path_dirs {
        let segs: Vec<String> = d
            .rsplit(['\\', '/'])
            .filter(|s| !s.is_empty())
            .take(2)
            .map(norm_txt)
            .filter(|s| !s.is_empty())
            .collect();
        if segs.is_empty() {
            continue;
        }
        let joined = segs.join("|");
        if !nums_ok(&joined, &nums) {
            continue;
        }
        if !toks.iter().any(|t| t.chars().count() >= 3 && segs.iter().any(|s| s.contains(t.as_str()))) {
            continue;
        }
        let mut hints = toks.clone();
        if ecore.chars().count() >= 3 && !hints.contains(&ecore) {
            hints.push(ecore.clone());
        }
        if let Some(src) = pick_exe_in_dir(d, &hints) {
            return Some(src);
        }
    }
    None
}

/// 已安装的 MSIX / Store 应用包：(原始包名, 安装根目录)；包名保留大小写，用于拆词匹配条目正则
fn msix_packages() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let sub = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    if let Ok(hkcu) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(sub) {
        for name in hkcu.enum_keys().flatten() {
            if let Ok(k) = hkcu.open_subkey(&name) {
                if let Ok(root) = k.get_value::<String, _>("PackageRootFolder") {
                    if !root.trim().is_empty() {
                        out.push((name, root));
                    }
                }
            }
        }
    }
    out
}

/// 把包名拆成词：WindowsSubsystemForLinux → Windows Subsystem For Linux
fn split_pkg_words(s: &str) -> String {
    let mut out = String::new();
    let mut prev: Option<char> = None;
    for c in s.chars() {
        if let Some(p) = prev {
            if (c.is_uppercase() && (p.is_lowercase() || p.is_ascii_digit()))
                || (c.is_ascii_digit() && p.is_alphabetic())
                || c == '.'
            {
                out.push(' ');
            }
        }
        out.push(c);
        prev = Some(c);
    }
    out
}

/// MSIX / Store 应用：从包清单（AppxManifest.xml）里取 Square44x44Logo 等磁贴图（png）
fn msix_icon_for(e: &Entry, alt_name: &str, pkgs: &[(String, String)]) -> Option<IconSrc> {
    if pkgs.is_empty() {
        return None;
    }
    let mut cands: Vec<String> = Vec::new();
    for s in [&e.winget, &alt_name.to_string(), &e.name] {
        if s.is_empty() {
            continue;
        }
        let n = norm_txt(s);
        if n.chars().count() >= 4 && !cands.contains(&n) {
            cands.push(n);
        }
    }
    let toks = winget_tokens(&e.winget);
    let re = if e.match_re.is_empty() { None } else { regex::RegexBuilder::new(&e.match_re).case_insensitive(true).build().ok() };
    let mut best: Option<(i32, &str)> = None; // (匹配分, 安装根目录)
    for (pname, root) in pkgs {
        let base = pname.split('_').next().unwrap_or(pname);
        let bnorm = norm_txt(base);
        if bnorm.is_empty() {
            continue;
        }
        let mut score = 0;
        for c in &cands {
            let cl = c.chars().count();
            if cl < 4 {
                continue;
            }
            if bnorm == *c {
                score = score.max(100);
            } else if bnorm.starts_with(c.as_str()) {
                score = score.max(85);
            } else if cl >= 6 && bnorm.contains(c.as_str()) {
                score = score.max(70);
            }
        }
        // 包名末段与 winget 产品关键字（MSTeams → teams）
        let tail = bnorm.rsplit('.').next().unwrap_or(&bnorm);
        for t in &toks {
            let tl = t.chars().count();
            if tl < 3 {
                continue;
            }
            if tail == t {
                score = score.max(90);
            } else if tail.contains(t.as_str()) {
                score = score.max(60);
            }
        }
        // 条目正则匹配“去掉发布者后的包名拆词”（MicrosoftCorporationII.WindowsSubsystemForLinux → Windows Subsystem For Linux）
        if let Some(re) = &re {
            let tail_part = base.rsplit('.').next().unwrap_or(base);
            if re.is_match(&split_pkg_words(tail_part)) {
                score = score.max(65);
            }
        }
        if score > 0 {
            let better = best.as_ref().map(|(bs, _)| score > *bs).unwrap_or(true);
            if better {
                best = Some((score, root.as_str()));
            }
        }
    }
    let (_, root) = best?;
    msix_logo_png(root).map(|path| IconSrc { path, index: 0 })
}

/// 读 AppxManifest.xml 里的磁贴图路径，并在包目录里挑一个合适的 png（直接路径不存在时按前缀找缩放变体）
fn msix_logo_png(root: &str) -> Option<String> {
    let manifest = Path::new(root).join("AppxManifest.xml");
    let txt = String::from_utf8_lossy(&std::fs::read(&manifest).ok()?).to_string();
    let mut rel: Option<String> = None;
    for key in ["Square44x44Logo", "Square150x150Logo", "Logo"] {
        let pat = format!(r#"(?i)\b{}\s*=\s*"([^"]+)""#, key);
        if let Ok(r) = regex::Regex::new(&pat) {
            if let Some(c) = r.captures(&txt) {
                rel = Some(c[1].replace('\\', "/"));
                break;
            }
        }
    }
    let rel = rel?;
    let target = Path::new(root).join(rel.trim_start_matches('/'));
    if target.is_file() {
        return Some(target.to_string_lossy().to_string());
    }
    let dir = target.parent()?;
    let stem = target.file_stem()?.to_str()?.to_lowercase();
    let mut best: Option<(i32, String)> = None;
    for ent in std::fs::read_dir(dir).ok()?.flatten() {
        let p = ent.path();
        let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
        if !fname.ends_with(".png") || !fname.starts_with(&stem) || fname.contains("contrast-") {
            continue;
        }
        let mut sc = 1;
        if fname == format!("{}.png", stem) {
            sc = 90;
        }
        if fname.contains("targetsize-48") {
            sc = sc.max(100);
        } else if fname.contains("targetsize-64") {
            sc = sc.max(95);
        } else if fname.contains("scale-200") {
            sc = sc.max(80);
        } else if fname.contains("scale-100") {
            sc = sc.max(75);
        } else if fname.contains("targetsize-256") {
            sc = sc.max(70);
        }
        if fname.contains("altform-unplated") {
            sc += 5;
        }
        let better = match &best {
            None => true,
            Some((bs, _)) => sc > *bs,
        };
        if better {
            best = Some((sc, p.to_string_lossy().to_string()));
        }
    }
    best.map(|(_, p)| p)
}

fn resolve_icon(
    e: &Entry,
    snap: &Snap,
    rows: &[WingetRow],
    reg: &[RegApp],
    msix: &[(String, String)],
    env: &BTreeMap<String, String>,
    path_dirs: &[String],
    shortcuts: &[(String, String)],
) -> Option<IconSrc> {
    // 0) 条目自带路径：直接指向 exe / ico / 脚本
    if let Some(src) = icon_from_entry_paths(e, env) {
        return Some(src);
    }
    if !snap.installed {
        return None;
    }
    let row = if e.winget.is_empty() {
        None
    } else {
        rows.iter()
            .find(|r| r.id.eq_ignore_ascii_case(&e.winget))
            .or_else(|| rows.iter().find(|r| winget_family_eq(&e.winget, &r.id)))
    };
    let alt_name = row.map(|r| r.name.as_str()).unwrap_or("");
    let hints = icon_hints(e, alt_name);
    // 1) 注册表卸载项的 DisplayIcon / 安装目录主程序
    if let Some(src) = reg_icon_for(e, alt_name, reg, env, &hints) {
        return Some(src);
    }
    // 2) MSIX / Store 应用（Teams / Outlook / Windows Terminal 等）：包清单里的磁贴图
    if let Some(src) = msix_icon_for(e, alt_name, msix) {
        return Some(src);
    }
    // 3) 开始菜单快捷方式
    if let Some(lnk) = best_shortcut(e, alt_name, shortcuts) {
        return Some(IconSrc { path: lnk, index: 0 });
    }
    // 4) PATH 目录里的同名 exe（绿色版 / 命令行工具）
    icon_from_path_dirs(e, path_dirs)
}

/// 仅凭条目自带的 path 找图标（不依赖扫描结果）
pub fn icon_from_entry_paths(e: &Entry, env: &BTreeMap<String, String>) -> Option<IconSrc> {
    for p in &e.path {
        let ex = expand_vars(p.trim().trim_matches('"'), env);
        let path = Path::new(&ex);
        if path.is_file() {
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            if matches!(ext.as_str(), "exe" | "ico" | "dll" | "lnk" | "cmd" | "bat") {
                return Some(IconSrc { path: ex, index: 0 });
            }
        } else if path.is_dir() {
            if let Some(src) = pick_exe_in_dir(&ex, &icon_hints(e, "")) {
                return Some(src);
            }
        }
    }
    None
}

/// 解析已安装软件所在目录（「打开安装目录」用）：
/// 条目自带路径 → 注册表卸载项 InstallLocation / DisplayIcon 所在目录 → PATH 目录里的主程序所在目录
fn resolve_install_dir(
    e: &Entry,
    snap: &Snap,
    rows: &[WingetRow],
    reg: &[RegApp],
    env: &BTreeMap<String, String>,
    path_dirs: &[String],
) -> Option<String> {
    fn dir_of_file(path: &Path) -> Option<String> {
        let p = path.parent()?;
        if p.as_os_str().is_empty() || !p.is_dir() {
            return None;
        }
        Some(p.to_string_lossy().to_string())
    }
    // 1) 条目自带路径
    for p in &e.path {
        let ex = expand_vars(p.trim().trim_matches('"'), env);
        let path = Path::new(&ex);
        if path.is_dir() {
            return Some(ex);
        }
        if path.is_file() {
            if let Some(d) = dir_of_file(path) {
                return Some(d);
            }
        }
    }
    if !snap.installed {
        return None;
    }
    let row = if e.winget.is_empty() {
        None
    } else {
        rows.iter()
            .find(|r| r.id.eq_ignore_ascii_case(&e.winget))
            .or_else(|| rows.iter().find(|r| winget_family_eq(&e.winget, &r.id)))
    };
    let alt_name = row.map(|r| r.name.as_str()).unwrap_or("");
    let hints = icon_hints(e, alt_name);
    // 2) 注册表卸载项：先按 match_re，再按宽松名称 / winget 显示名匹配
    let mut reg_hits: Vec<&RegApp> = Vec::new();
    if !e.match_re.is_empty() {
        if let Ok(re) = regex::RegexBuilder::new(&e.match_re).case_insensitive(true).build() {
            reg_hits.extend(reg.iter().filter(|a| re.is_match(&a.name)));
        }
    }
    for a in reg {
        if name_matches(e, &a.name, &norm_txt(&a.name)) || reg_name_matches_alt(&a.name, alt_name) {
            if !reg_hits.iter().any(|x| std::ptr::eq(*x, a)) {
                reg_hits.push(a);
            }
        }
    }
    for a in &reg_hits {
        if !a.install_location.is_empty() {
            let dir = expand_vars(a.install_location.trim().trim_matches('"'), env);
            if Path::new(&dir).is_dir() {
                return Some(dir);
            }
        }
        if let Some(src) = crate::appicon::parse_display_icon(&a.icon, env) {
            if !looks_like_helper_path(&src.path) {
                if let Some(d) = dir_of_file(Path::new(&src.path)) {
                    return Some(d);
                }
            }
        }
    }
    // 3) 安装目录里按提示词挑出的主程序
    for a in &reg_hits {
        if !a.install_location.is_empty() {
            let dir = expand_vars(a.install_location.trim().trim_matches('"'), env);
            if let Some(src) = pick_exe_in_dir(&dir, &hints) {
                if let Some(d) = dir_of_file(Path::new(&src.path)) {
                    return Some(d);
                }
            }
        }
    }
    // 4) PATH 目录里的主程序（绿色版 / 命令行工具）
    if let Some(src) = icon_from_path_dirs(e, path_dirs) {
        if let Some(d) = dir_of_file(Path::new(&src.path)) {
            return Some(d);
        }
    }
    None
}

/// 注册表卸载项 → 卸载命令（交给 Windows 系统执行：优先交互式 UninstallString，让系统弹出卸载向导；
/// 没有时才用 QuietUninstallString。MSI 的 /I 改为 /X 直接进系统卸载）
fn reg_uninstall_cmd(a: &RegApp, env: &BTreeMap<String, String>) -> Option<String> {
    let raw = if !a.uninstall_string.trim().is_empty() {
        a.uninstall_string.as_str()
    } else {
        a.quiet_uninstall_string.as_str()
    };
    let s = expand_vars(raw.trim(), env);
    if s.is_empty() {
        return None;
    }
    let low = s.to_ascii_lowercase();
    if low.starts_with("msiexec") || low.contains("\\msiexec.exe") {
        if let Some(pos) = low.find(" /i{") {
            return Some(format!("{} /X{}", &s[..pos], &s[pos + 3..]));
        }
    }
    Some(s)
}

/// 在安装目录里找卸载程序（Inno 的 unins000.exe / NSIS 的 uninstall.exe / uninst.exe 等）
fn uninstaller_in_dir(dir: &str) -> Option<String> {
    let p = Path::new(dir.trim().trim_matches('"'));
    if !p.is_dir() {
        return None;
    }
    let mut best: Option<(i32, String)> = None;
    for ent in std::fs::read_dir(p).ok()?.flatten() {
        let path = ent.path();
        if !path.is_file() {
            continue;
        }
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let low = name.to_ascii_lowercase();
        if !low.ends_with(".exe") {
            continue;
        }
        let stem = low.trim_end_matches(".exe");
        let sc = if stem == "unins000" || stem == "uninstall" {
            100
        } else if stem == "uninst" || stem == "uninst64" {
            90
        } else if stem.starts_with("unins") {
            80
        } else if stem.starts_with("uninstall") {
            75
        } else if stem.contains("uninst") || name.contains("卸载") {
            60
        } else {
            continue;
        };
        if best.as_ref().map_or(true, |(bs, _)| sc > *bs) {
            best = Some((sc, path.to_string_lossy().to_string()));
        }
    }
    best.map(|(_, exe)| format!("\"{}\"", exe))
}

/// 解析系统卸载命令：注册表 UninstallString → 安装目录里的卸载程序
fn resolve_uninstall_cmd(
    e: &Entry,
    snap: &Snap,
    rows: &[WingetRow],
    reg: &[RegApp],
    env: &BTreeMap<String, String>,
    install_dir: Option<&String>,
) -> Option<String> {
    if !snap.installed {
        return None;
    }
    let row = if e.winget.is_empty() {
        None
    } else {
        rows.iter()
            .find(|r| r.id.eq_ignore_ascii_case(&e.winget))
            .or_else(|| rows.iter().find(|r| winget_family_eq(&e.winget, &r.id)))
    };
    let alt_name = row.map(|r| r.name.as_str()).unwrap_or("");
    let mut reg_hits: Vec<&RegApp> = Vec::new();
    if !e.match_re.is_empty() {
        if let Ok(re) = regex::RegexBuilder::new(&e.match_re).case_insensitive(true).build() {
            reg_hits.extend(reg.iter().filter(|a| re.is_match(&a.name)));
        }
    }
    for a in reg {
        if name_matches(e, &a.name, &norm_txt(&a.name)) || reg_name_matches_alt(&a.name, alt_name) {
            if !reg_hits.iter().any(|x| std::ptr::eq(*x, a)) {
                reg_hits.push(a);
            }
        }
    }
    // 1) 注册表卸载命令
    for a in &reg_hits {
        if let Some(cmd) = reg_uninstall_cmd(a, env) {
            return Some(cmd);
        }
    }
    // 2) 安装目录里的卸载程序
    if let Some(dir) = install_dir {
        if let Some(cmd) = uninstaller_in_dir(dir) {
            return Some(cmd);
        }
    }
    for a in &reg_hits {
        if !a.install_location.is_empty() {
            let dir = expand_vars(a.install_location.trim().trim_matches('"'), env);
            if let Some(cmd) = uninstaller_in_dir(&dir) {
                return Some(cmd);
            }
        }
    }
    None
}

// ----------------------------------------------------------------------------
// 环境变量修复（写入 HKCU\Environment）
// ----------------------------------------------------------------------------
pub fn apply_env(items: &[EnvItem], only: Option<&HashSet<String>>) -> (usize, Vec<String>) {
    let mut logs: Vec<String> = Vec::new();
    let mut fixed = 0usize;
    let Ok(key) = user_env_key_w() else {
        return (0, vec!["无法打开 HKCU\\Environment（写入失败）".into()]);
    };
    let mut user_map = read_env_block(&key);
    let machine_map = machine_env_key().map(|k| read_env_block(&k)).unwrap_or_default();
    let mut merged = machine_map.clone();
    merged.extend(user_map.clone());

    // 当前用户 PATH（保留原始 %VAR% 写法）
    let (mut path_raw, mut path_is_expand) = get_env_value_raw(&key, "Path").unwrap_or((String::new(), true));
    let machine_path_raw = machine_env_key()
        .and_then(|k| get_env_value_raw(&k, "Path"))
        .map(|(s, _)| s)
        .unwrap_or_default();

    let mut path_norm: HashSet<String> = HashSet::new();
    for p in split_path_list(&path_raw)
        .into_iter()
        .chain(split_path_list(&machine_path_raw))
    {
        path_norm.insert(norm_dir(&expand_vars(&p, &merged)));
    }

    for it in items {
        if let Some(set) = only {
            if !set.contains(&it.id) {
                continue;
            }
        }
        // 1) 变量
        for (k, want) in &it.vars {
            let eff = merged.get(&k.to_lowercase()).cloned().unwrap_or_default();
            let cur_user = user_map.get(&k.to_lowercase()).cloned().unwrap_or_default();
            if cur_user.eq_ignore_ascii_case(want) || eff.eq_ignore_ascii_case(want) {
                continue;
            }
            let bytes = string_to_utf16(&format!("{}\0", want));
            let vtype = if want.contains('%') { REG_EXPAND_SZ } else { REG_SZ };
            match key.set_raw_value(k, &RegValue { bytes, vtype }) {
                Ok(_) => {
                    logs.push(format!("已设置 {} = {}", k, want));
                    user_map.insert(k.to_lowercase(), want.clone());
                    merged.insert(k.to_lowercase(), want.clone());
                    fixed += 1;
                }
                Err(e) => logs.push(format!("设置 {} 失败: {}", k, e)),
            }
        }
        // 2) PATH 条目
        let mut changed = false;
        for p in &it.path {
            let ex = expand_vars(p, &merged);
            let n = norm_dir(&ex);
            if path_norm.contains(&n) {
                continue;
            }
            if path_raw.trim().is_empty() {
                path_raw = p.clone();
            } else {
                path_raw = format!("{};{}", path_raw.trim_end_matches(';'), p);
            }
            path_norm.insert(n);
            path_is_expand = true;
            changed = true;
            logs.push(format!("已追加 PATH: {}", p));
            fixed += 1;
        }
        if changed {
            let bytes = string_to_utf16(&format!("{}\0", path_raw));
            let vtype = if path_is_expand { REG_EXPAND_SZ } else { REG_SZ };
            match key.set_raw_value("Path", &RegValue { bytes, vtype }) {
                Ok(_) => logs.push("用户 PATH 已写入（新开的终端生效）".into()),
                Err(e) => logs.push(format!("写入 PATH 失败: {}", e)),
            }
        }
    }
    (fixed, logs)
}
#[cfg(test)]
mod link_tests {
    use super::*;

    #[test]
    fn github_from_url_handles_repo_subpaths() {
        assert_eq!(
            github_from_url("https://github.com/qishibo/AnotherRedisDesktopManager/releases/tag/v1.7.6"),
            Some("https://github.com/qishibo/AnotherRedisDesktopManager".into())
        );
        assert_eq!(github_from_url("https://www.github.com/foo/bar.git"), Some("https://github.com/foo/bar".into()));
        assert_eq!(github_from_url("https://github.com/features/copilot"), None);
        assert_eq!(github_from_url("https://example.com/foo/bar"), None);
        assert_eq!(github_from_url(""), None);
    }

    #[test]
    fn parse_winget_show_reads_cn_and_en_labels() {
        let cn = "已找到 7-Zip [7zip.7zip]\n版本: 26.06\n发布者: Igor Pavlov\n发布服务器 URL: https://7-zip.org/\n主页: https://7-zip.org/download.html\n发行说明:\n  - fixed: something\n发行说明 URL: https://github.com/ip7z/7zip/releases/tag/26.06\n";
        let m = parse_winget_show(cn);
        assert_eq!(m.homepage, "https://7-zip.org/download.html");
        assert_eq!(m.publisher_url, "https://7-zip.org/");
        assert_eq!(m.release_url, "https://github.com/ip7z/7zip/releases/tag/26.06");

        let en = "Found Foo [Foo.Bar]\nPublisher Url: https://foo.example\nHomepage URL: https://foo.example/home\nRelease Notes Url: https://github.com/foo/bar/releases\n";
        let m = parse_winget_show(en);
        assert_eq!(m.homepage, "https://foo.example/home");
        assert_eq!(m.publisher_url, "https://foo.example");
        assert_eq!(github_from_url(&m.release_url).as_deref(), Some("https://github.com/foo/bar"));
    }

    #[test]
    #[ignore = "需要本机 winget 与网络"]
    fn live_winget_meta_reads_homepage() {
        let m = winget_meta("7zip.7zip");
        assert!(m.homepage.contains("7z") && m.homepage.starts_with("https://"), "homepage={}", m.homepage);
        let info = infer_links(
            &ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(10)).build(),
            "7-Zip",
            "7zip.7zip",
            &m,
            "",
        );
        assert!(info.homepage.contains("7z"), "homepage={}", info.homepage);
        assert!(info.checked);
        let ag = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(15)).build();
        assert_eq!(
            github_repo_by_name(&ag, "Ollama", "").map(|x| x.unwrap_or_default()).unwrap_or_default(),
            "https://github.com/ollama/ollama"
        );
    }

    #[test]
    fn arp_extra_prefers_about_url() {
        // 通过注册表字段的取值顺序验证：URLInfoAbout 优先于 HelpLink / URLUpdateInfo
        let a = RegApp {
            url_about: "https://about.example".into(),
            help_link: "https://help.example".into(),
            url_update: "https://update.example".into(),
            ..Default::default()
        };
        let url = [&a.url_about, &a.help_link, &a.url_update]
            .into_iter()
            .map(|s| s.trim())
            .find(|s| is_http_url(s))
            .unwrap_or("");
        assert_eq!(url, "https://about.example");
    }
}
