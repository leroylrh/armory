use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub desc: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Snap {
    pub installed: bool,
    pub version: String,
    pub available: String,
    pub via: String,
}

impl Snap {
    pub fn updatable(&self) -> bool {
        self.installed && !self.available.is_empty() && self.available != self.version
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub category: String,
    pub desc: String,
    pub winget: String,
    pub download: String,
    #[serde(rename = "match")]
    pub match_re: String,
    pub path: Vec<String>,
    pub optional: bool,
    pub custom: bool,
    /// 重新扫描时从 winget list 自动补充的本机条目（保存在 custom.json，分类 auto）
    #[serde(default)]
    pub auto: bool,
    pub github: String,
    pub gh_asset: String,
    pub snap: Snap,
    /// 自定义条目：安装/修复命令
    #[serde(skip_serializing_if = "String::is_empty")]
    pub install_cmd: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvItem {
    pub id: String,
    pub name: String,
    pub tool: String,
    pub vars: BTreeMap<String, String>,
    pub path: Vec<String>,
    pub note: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Catalog {
    pub entries: Vec<Entry>,
    #[serde(rename = "envItems")]
    pub env_items: Vec<EnvItem>,
    pub categories: Vec<Category>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomFile {
    pub entries: Vec<Entry>,
    pub categories: Vec<Category>,
    /// 用户删除过的自动发现条目（winget id 小写），重新扫描时不再自动加回
    #[serde(default)]
    pub ignored: Vec<String>,
}

pub const DEFAULT_MIRRORS: &[&str] = &[
    "https://gh-proxy.org/",
    "https://v4.gh-proxy.org/",
    "https://v6.gh-proxy.org/",
    "https://cdn.gh-proxy.org/",
    "https://axisnow.gh-proxy.org/",
    "https://ghproxy.net/",
    "https://gh-proxy.com/",
    "https://mirror.ghproxy.com/",
    "https://ghfast.top/",
];

fn d_true() -> bool {
    true
}
fn d_threads() -> usize {
    8
}
fn d_conc() -> usize {
    2
}
fn d_theme() -> String {
    "system".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// system | light | dark
    pub theme: String,
    pub concurrency: usize,
    pub threads: usize,
    /// 自定义下载存放根目录（空 = 默认：用户「下载」目录；实际文件保存在其下的 SoftwareHub 子目录）
    #[serde(default)]
    pub download_dir: String,
    pub mirror_enabled: bool,
    pub auto_mirror: bool,
    pub mirrors: Vec<String>,
    /// 重新扫描时把本机 winget list 里未收录的条目自动加入清单（分类：自动发现）
    pub auto_discover: bool,
    /// Gitee 私人令牌（可选）：私有仓库读取 Release / 提高 API 限额；只保存在本机 settings.json
    pub gitee_token: String,
    /// GitHub 令牌（可选）：内嵌 Komi Store 访问 GitHub API 时提高限额；只保存在本机 settings.json
    #[serde(default)]
    pub github_token: String,
    /// Komi Store 自动翻译：简介与 README 自动译为中文（需在设置中开启）
    pub auto_translate_komi: bool,
    /// 点关闭按钮时的行为：ask（每次询问）| minimize（直接最小化）| exit（直接退出）
    pub close_action: String,
    /// 自动检测更新：启动后在后台检查 Gitee Release，有新版本时左下角「设置」按钮提示
    #[serde(default = "d_true")]
    pub auto_check_update: bool,
    #[serde(skip)]
    pub dirty: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: d_theme(),
            concurrency: d_conc(),
            threads: d_threads(),
            download_dir: String::new(),
            mirror_enabled: d_true(),
            auto_mirror: d_true(),
            mirrors: DEFAULT_MIRRORS.iter().map(|s| s.to_string()).collect(),
            auto_discover: true,
            gitee_token: String::new(),
            github_token: String::new(),
            auto_translate_komi: false,
            close_action: "ask".into(),
            auto_check_update: true,
            dirty: false,
        }
    }
}

impl Settings {
    pub fn active_mirrors(&self) -> Vec<String> {
        if !self.mirror_enabled {
            return Vec::new();
        }
        self.mirrors
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }
}