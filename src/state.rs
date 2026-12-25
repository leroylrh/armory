use crate::model::{EnvItem, Entry, Snap};
use crate::util::{norm_dir, now_hm};
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use winreg::enums::*;
use winreg::{RegKey, RegValue};

#[derive(Clone, Debug, Default)]
pub struct RegApp {
    pub name: String,
    pub version: String,
    pub publisher: String,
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
    pub reg_count: usize,
    pub snaps: HashMap<String, Snap>,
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
    let ec_cjk = ecore.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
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
        if (ec_len >= 4 || (ec_cjk && ec_len >= 2)) && cand_norm.contains(&ecore) {
            return true;
        }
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
            let key = name.trim().to_lowercase();
            map.entry(key)
                .and_modify(|e| {
                    if e.version.is_empty() && !version.is_empty() {
                        e.version = version.clone();
                    }
                })
                .or_insert(RegApp {
                    name: name.trim().to_string(),
                    version: version.trim().to_string(),
                    publisher,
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

    ScanData {
        rows,
        reg_count: reg.len(),
        snaps,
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