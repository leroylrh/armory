//! Android 本机已安装应用清单（PackageManager 扫描结果 + 主页 / GitHub 链接 + 跨端同步数据）。
//!
//! 与桌面端 `custom.json` 中的自动发现条目对应，但 Android 端单独存放在
//! `android_apps.json`，同步时使用 `app:android:<package>` / `ignore:android:<id>` 命名空间，
//! 与 Windows 端的 `app:<id>` / `ignore:<id>` 互相隔离、互不覆盖。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

fn is_false(b: &bool) -> bool {
    !*b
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

/// 合并一次本机扫描结果：
/// - 扫描到的应用更新名称 / 版本 / 安装状态，保留用户填写的主页 / GitHub 链接；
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
            });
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

/// 保存用户编辑的主页 / GitHub 链接
pub fn set_links(package: &str, homepage: &str, github: &str) -> bool {
    let mut f = load();
    if let Some(e) = f.entries.iter_mut().find(|e| e.package == package) {
        e.homepage = homepage.trim().to_string();
        e.github = github.trim().to_string();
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
    }
}

/// 把远端同步来的条目合并进本地文件（保留本地安装状态与版本）
pub fn apply_remote(e: &AndroidApp) {
    let mut f = load();
    if let Some(old) = f.entries.iter_mut().find(|x| x.package == e.package) {
        old.name = e.name.clone();
        old.system = e.system;
        old.homepage = e.homepage.clone();
        old.github = e.github.clone();
        old.synced = true;
    } else {
        let mut n = e.clone();
        n.installed = false;
        n.version.clear();
        n.updated_ms = 0;
        n.synced = true;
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
    fn sync_norm_is_stable_across_devices() {
        let a = AndroidApp {
            package: "com.a".into(),
            name: "A".into(),
            version: "1.0".into(),
            homepage: "https://a.example".into(),
            installed: true,
            updated_ms: 111,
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
}