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
                continue;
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
    let env = merged_env();
    let path_dirs = effective_path_dirs();
    let path_set: HashSet<String> = path_dirs.iter().map(|d| norm_dir(d)).collect();

    let mut snaps: HashMap<String, Snap> = HashMap::new();
    for e in entries {
        snaps.insert(e.id.clone(), detect_entry(e, &rows, &reg, &env, &path_set));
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

fn detect_entry(
    e: &Entry,
    rows: &[WingetRow],
    reg: &[RegApp],
    env: &BTreeMap<String, String>,
    path_set: &HashSet<String>,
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
    }
    // 2) 注册表名称正则
    if !e.match_re.is_empty() {
        if let Ok(re) = regex::RegexBuilder::new(&e.match_re).case_insensitive(true).build() {
            if let Some(ra) = reg.iter().find(|a| re.is_match(&a.name)) {
                let mut available = String::new();
                if !e.winget.is_empty() {
                    if let Some(r) = rows.iter().find(|r| r.id.eq_ignore_ascii_case(&e.winget)) {
                        available = r.available.clone();
                    }
                }
                return Snap {
                    installed: true,
                    version: ra.version.clone(),
                    available,
                    via: "registry".into(),
                };
            }
        }
    }
    // 3) 路径检测（目录存在 或 已加入 PATH）
    if !e.path.is_empty() {
        for p in &e.path {
            let ex = expand_vars(p, env);
            if Path::new(&ex).exists() || path_set.contains(&norm_dir(&ex)) {
                let mut available = String::new();
                if !e.winget.is_empty() {
                    if let Some(r) = rows.iter().find(|r| r.id.eq_ignore_ascii_case(&e.winget)) {
                        available = r.available.clone();
                    }
                }
                return Snap {
                    installed: true,
                    version: String::new(),
                    available,
                    via: "path".into(),
                };
            }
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