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
    /// 通过同步 / 导入从其它设备或备份带来的自动发现条目：本机扫描不到时不自动移除
    #[serde(default, skip_serializing_if = "is_false")]
    pub synced: bool,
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
fn d_default_main_tab() -> String {
    "local".into()
}
fn is_false(b: &bool) -> bool {
    !*b
}
fn d_threads() -> usize {
    32
}
fn d_conc() -> usize {
    2
}
fn d_theme() -> String {
    "system".into()
}
fn d_retry() -> usize {
    4
}

/// 单次下载的运行参数（由设置页配置，下载任务创建时快照）
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadOpts {
    /// 分块失败后的额外重试次数（0 = 不重试）
    pub retry_count: u32,
    /// 全局限速（字节/秒），0 = 不限速
    pub speed_limit_bps: u64,
    /// 读缓冲字节数
    pub buffer_size: usize,
    /// 下载期间阻止系统休眠
    pub keep_awake: bool,
}

impl Default for DownloadOpts {
    fn default() -> Self {
        DownloadOpts {
            retry_count: d_retry() as u32,
            speed_limit_bps: 0,
            buffer_size: 64 * 1024,
            keep_awake: false,
        }
    }
}

impl DownloadOpts {
    pub fn attempts(&self) -> u32 {
        self.retry_count.min(10) + 1
    }
    pub fn buffer(&self) -> usize {
        self.buffer_size.clamp(8 * 1024, 4 * 1024 * 1024)
    }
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
    /// Gitee 私人令牌（可选）：私有仓库读取 Release / 提高 API 限额；保存在本机 settings.json，可随加密同步 / 导出迁移
    pub gitee_token: String,
    /// GitHub 令牌（可选）：内嵌 Komi Store 访问 GitHub API 时提高限额；保存在本机 settings.json，可随加密同步 / 导出迁移
    #[serde(default)]
    pub github_token: String,
    /// Komi Store 自动翻译：简介与 README 自动译为中文（需在设置中开启）
    pub auto_translate_komi: bool,
    /// 点关闭按钮时的行为：ask（每次询问）| minimize（直接最小化）| exit（直接退出）
    pub close_action: String,
    /// 自动检测更新：启动后在后台检查 Gitee Release，有新版本时左下角「设置」按钮提示
    #[serde(default = "d_true")]
    pub auto_check_update: bool,
    /// 失败自动重试次数（0–10）
    #[serde(default = "d_retry")]
    pub retry_count: usize,
    /// 下载速度限制（MB/s，0 = 不限速）
    #[serde(default)]
    pub speed_limit_mbps: usize,
    /// 下载期间阻止电脑休眠
    #[serde(default)]
    pub keep_awake: bool,
    /// 自动恢复意外中断的下载：下次打开应用时自动继续上次退出时仍在进行的下载（手动暂停或取消的不恢复）
    #[serde(default = "d_true")]
    pub auto_resume_download: bool,
    /// 默认主选项（下次打开应用默认显示的页面）：local 本机软件 / komi Komi Store / skills SKILLS / yunx_download YunX 下载 / yunx_drive YunX 网盘
    #[serde(default = "d_default_main_tab")]
    pub default_main_tab: String,
    /// 通知栏显示下载进度（安卓前台服务常驻通知）
    #[serde(default = "d_true")]
    pub notify_download_progress: bool,
    /// 启动 / 窗口不在前台时检测剪贴板里的网盘与 GitHub 链接
    #[serde(default = "d_true")]
    pub clipboard_detect: bool,
    /// 开机自启：登录 Windows 后自动在后台启动（最小化到托盘）
    #[serde(default)]
    pub auto_start: bool,
    /// 任务卸载：开启后由本应用用任务队列（winget / 备选卸载命令）执行卸载；
    /// 默认关闭，关闭时交给 Windows 系统卸载程序处理
    #[serde(default)]
    pub task_uninstall: bool,
    /// 数据同步目标类型：folder（本地 / 同步盘文件夹）| webdav | pan（已登录云盘）
    #[serde(default)]
    pub sync_kind: String,
    /// folder 同步目标：文件夹路径
    #[serde(default)]
    pub sync_folder: String,
    /// WebDAV 同步目标：地址 / 账号 / 应用密码（仅保存在本机 settings.json）
    #[serde(default)]
    pub sync_webdav_url: String,
    #[serde(default)]
    pub sync_webdav_user: String,
    #[serde(default)]
    pub sync_webdav_pass: String,
    /// pan 同步目标：云盘平台 key（quark / uc / baidu / aliyun / 123 / 139 / xunlei / chengtong / guangya）
    #[serde(default)]
    pub sync_pan_platform: String,
    /// pan 同步目标：网盘中存放同步数据的文件夹名（空 = ArmorySync）
    #[serde(default)]
    pub sync_pan_dir: String,
    /// 同步 / 导出加密密码（AES-256-GCM；仅保存在本机 settings.json）
    #[serde(default)]
    pub sync_password: String,
    /// 自动同步：启动后与定时间隔自动检查远端并同步（对齐 Joplin 的后台定时同步）
    #[serde(default = "d_true")]
    pub sync_auto: bool,
    /// 2.2.5 一次迁移标记：旧默认下载线程 8 对齐 YunX 原版默认 32
    #[serde(default)]
    pub threads_v225_migrated: bool,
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
            retry_count: d_retry(),
            speed_limit_mbps: 0,
            keep_awake: false,
            auto_resume_download: d_true(),
            default_main_tab: d_default_main_tab(),
            notify_download_progress: d_true(),
            clipboard_detect: true,
            auto_start: false,
            task_uninstall: false,
            sync_kind: "folder".into(),
            sync_folder: String::new(),
            sync_webdav_url: String::new(),
            sync_webdav_user: String::new(),
            sync_webdav_pass: String::new(),
            sync_pan_platform: String::new(),
            sync_pan_dir: String::new(),
            sync_password: String::new(),
            sync_auto: true,
            threads_v225_migrated: false,
            dirty: false,
        }
    }
}

impl Settings {
    /// 2.2.5：把旧版默认 8 线程一次性迁移到 YunX 原版默认 32 线程（用户手动改过其它值则保留）
    pub fn migrate_download_threads_v225(&mut self) {
        if !self.threads_v225_migrated {
            if self.threads == 8 {
                self.threads = 32;
            }
            self.threads_v225_migrated = true;
        }
    }
    /// 下载根目录：自定义目录，或默认 `%USERPROFILE%\Downloads\SoftwareHub`
    pub fn download_root(&self) -> std::path::PathBuf {
        let raw = self.download_dir.trim().trim_matches('"').to_string();
        if raw.is_empty() {
            return crate::util::downloads_dir().join("SoftwareHub");
        }
        std::path::PathBuf::from(crate::util::expand_vars(&raw))
    }

    /// YunX 云盘 / 分片下载目录：下载根目录下的 `YunX` 子目录
    pub fn yunx_root(&self) -> std::path::PathBuf {
        self.download_root().join("YunX")
    }

    pub fn download_opts(&self) -> DownloadOpts {
        DownloadOpts {
            retry_count: self.retry_count.min(10) as u32,
            speed_limit_bps: self.speed_limit_mbps.saturating_mul(1024 * 1024) as u64,
            buffer_size: 64 * 1024,
            keep_awake: self.keep_awake,
        }
    }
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