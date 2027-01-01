//! 内嵌 YunX（云析）风格下载模块：
//! 1) 文本自动识别：直链 / GitHub / 夸克分享（内嵌解析）/ 其他网盘（提示打开网页）
//! 2) 多线程分片 + 断点续传下载（进度写入 <文件>.shxmeta，中断后可续传）

use crate::download::{self, DlProgress};
use crate::util::{fmt_bytes, fmt_speed};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ----------------------------------------------------------------------------
// 链接识别
// ----------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Platform {
    Direct,
    GitHub,
    Quark,
    Uc,
    Lanzou,
    Baidu,
    Pan115,
    Pan123,
    Pan139,
    Xunlei,
    Guangya,
    Aliyun,
    Tianyi,
    Chengtong,
    Webdav,
    Magnet,
    Video,
    Unknown,
}

impl Platform {
    pub fn label(&self) -> &'static str {
        match self {
            Platform::Direct => "直链",
            Platform::GitHub => "GitHub",
            Platform::Quark => "夸克网盘",
            Platform::Uc => "UC 网盘",
            Platform::Lanzou => "蓝奏云",
            Platform::Baidu => "百度网盘",
            Platform::Pan115 => "115 网盘",
            Platform::Pan123 => "123 云盘",
            Platform::Pan139 => "移动云盘",
            Platform::Xunlei => "迅雷云盘",
            Platform::Guangya => "光鸭云盘",
            Platform::Aliyun => "阿里云盘",
            Platform::Tianyi => "天翼云盘",
            Platform::Chengtong => "城通网盘",
            Platform::Webdav => "WebDAV",
            Platform::Magnet => "磁力 / BT",
            Platform::Video => "视频平台",
            Platform::Unknown => "未知链接",
        }
    }
    /// 是否内嵌了直接解析
    pub fn embedded(&self) -> bool {
        matches!(self, Platform::Direct | Platform::GitHub | Platform::Quark)
    }
}

#[derive(Clone, Debug)]
pub struct Parsed {
    pub platform: Platform,
    pub url: String,
    pub passcode: String,
    pub pwd_id: String,
}

fn host_of(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    rest.split('/').next().unwrap_or("").to_lowercase()
}

/// 从粘贴文本中识别链接与提取码
pub fn detect(text: &str) -> Parsed {
    let t = text.trim();
    let magnet_re = regex::Regex::new(r#"(?i)magnet:\?[^\s"'<>]+"#).unwrap();
    if let Some(m) = magnet_re.find(t) {
        return Parsed {
            platform: Platform::Magnet,
            url: m.as_str().to_string(),
            passcode: String::new(),
            pwd_id: String::new(),
        };
    }
    let url_re = regex::Regex::new(r#"https?://[^\s""'<>，。；、）\)\]]+"#).unwrap();
    let url = url_re
        .find(t)
        .map(|m| m.as_str().trim_end_matches(&['.', ',', ';', ')'][..]).to_string())
        .unwrap_or_default();

    // 提取码：优先 URL 的 ?pwd=，其次正文 提取码/密码/pwd
    let mut passcode = String::new();
    if let Ok(re) = regex::Regex::new(r"(?i)[?&](?:pwd|p)=([A-Za-z0-9]{2,12})") {
        if let Some(c) = re.captures(&url) {
            passcode = c[1].to_string();
        }
    }
    if passcode.is_empty() {
        if let Ok(re) = regex::Regex::new(r"(?i)(?:提取码|提取碼|密码|密碼|访问码|pwd|passcode)\s*[:：=]?\s*([A-Za-z0-9]{4,12})") {
            if let Some(c) = re.captures(t) {
                passcode = c[1].to_string();
            }
        }
    }

    if url.is_empty() {
        return Parsed { platform: Platform::Unknown, url, passcode, pwd_id: String::new() };
    }
    let host = host_of(&url);
    let mut pwd_id = String::new();
    let platform = if host.contains("pan.quark.cn") {
        if let Some(seg) = url.split("/s/").nth(1) {
            pwd_id = seg.split(&['?', '#', '/'][..]).next().unwrap_or("").to_string();
        }
        Platform::Quark
    } else if host.contains("drive.uc.cn") || host.contains("fast.uc.cn") || host.contains("uc.cn") {
        Platform::Uc
    } else if host.contains("lanzou") {
        Platform::Lanzou
    } else if host.contains("pan.baidu.com") || host.contains("yun.baidu.com") {
        Platform::Baidu
    } else if host.contains("115.com") || host.contains("115cdn.com") {
        Platform::Pan115
    } else if host.contains("123pan") || host.contains("123865") || host.contains("123684") || host.contains("123912") {
        Platform::Pan123
    } else if host.contains("139.com") {
        Platform::Pan139
    } else if host.contains("xunlei.com") {
        Platform::Xunlei
    } else if host.contains("guangyapan") || host.contains("gy.cn") {
        Platform::Guangya
    } else if host.contains("alipan.com") || host.contains("aliyundrive.com") {
        Platform::Aliyun
    } else if host.contains("cloud.189.cn") || host.contains("189.cn") {
        Platform::Tianyi
    } else if host.contains("ctfile.com") || host.contains("ctfile.net") || host.contains("ctcontents.com") {
        Platform::Chengtong
    } else if host.contains("bilibili.com")
        || host.contains("b23.tv")
        || host.contains("bili2233.cn")
        || host.contains("douyin.com")
        || host.contains("iesdouyin.com")
        || host.contains("xiaohongshu.com")
        || host.contains("xhslink.com")
        || host.contains("xhslink.cn")
        || host.contains("weibo.com")
        || host.contains("weibo.cn")
        || host.contains("kuaishou.com")
        || host.contains("acfun.cn")
        || host.contains("pixiv.net")
    {
        Platform::Video
    } else if host.contains("github.com") || host.contains("raw.githubusercontent.com") {
        Platform::GitHub
    } else {
        Platform::Direct
    };
    Parsed { platform, url, passcode, pwd_id }
}

// ----------------------------------------------------------------------------
// 夸克分享解析（匿名：token → 文件列表 → 尝试取下载直链）
// ----------------------------------------------------------------------------
const QUARK_API: &str = "https://drive-pc.quark.cn/1/clouddrive";

#[derive(Clone, Debug, Default)]
pub struct QuarkCtx {
    pub pwd_id: String,
    pub stoken: String,
}

// ----------------------------------------------------------------------------
// 云盘账号（多平台，Cookie 方式；目前夸克已接入校验与直链解析，其余先保存 Cookie）
// ----------------------------------------------------------------------------
/// 账号页列出的云盘平台：key / 显示名 / 网页入口 / 是否已接入解析 / 获取 Cookie 提示
#[derive(Clone)]
pub struct AccountPlatform {
    pub key: &'static str,
    pub label: &'static str,
    pub web: &'static str,
    pub embed: bool,
    pub hint: &'static str,
}

pub fn account_platforms() -> Vec<AccountPlatform> {
    vec![
        AccountPlatform {
            key: "quark",
            label: "夸克网盘",
            web: "https://pan.quark.cn/",
            embed: true,
            hint: "手动兜底：F12 → Network → 刷新页面 → 点任意 drive-pc.quark.cn 请求 → 复制 Request Headers 里 Cookie 整行（需含 __pus 与 __puus）",
        },
        AccountPlatform {
            key: "uc",
            label: "UC 网盘",
            web: "https://drive.uc.cn/",
            embed: false,
            hint: "手动兜底：F12 → Network → 刷新页面 → 点任意 drive.uc.cn 请求 → 复制 Request Headers 里 Cookie 整行（需含 __pus 与 __puus）",
        },
        AccountPlatform {
            key: "baidu",
            label: "百度网盘",
            web: "https://pan.baidu.com/",
            embed: false,
            hint: "手动兜底：F12 → Network → 刷新页面 → 点任意 pan.baidu.com 请求 → 复制 Cookie 整行（需含 BDUSS）",
        },
        AccountPlatform {
            key: "aliyun",
            label: "阿里云盘",
            web: "https://www.alipan.com/",
            embed: false,
            hint: "手动兜底：F12 → Application → Local Storage → www.alipan.com → 复制 token 的整段 JSON（需含 refresh_token）",
        },
        AccountPlatform {
            key: "tianyi",
            label: "天翼云盘",
            web: "https://cloud.189.cn/web/login.html",
            embed: false,
            hint: "手动兜底：F12 → Network → 刷新页面 → 点任意 cloud.189.cn 请求 → 复制 Cookie 整行（需含 COOKIE_LOGIN_USER）",
        },
        AccountPlatform {
            key: "chengtong",
            label: "城通网盘",
            web: "https://www.ctfile.com/",
            embed: false,
            hint: "点「去登录」可用城通网盘注册邮箱和密码自动换取开放接口 session token（约 3 天有效，自动保存）；手动兜底：登录城通官网后打开「开放接口登录密钥管理」页面，生成并复制 session token 粘贴到下方即可",
        },
        AccountPlatform {
            key: "123",
            label: "123 云盘",
            web: "https://www.123pan.com/",
            embed: false,
            hint: "网页登录会自动读取网页端 authorToken；手动兜底：F12 → Application → Local Storage → www.123pan.com → 复制 authorToken 的值，按 authorToken=值 粘贴",
        },
        AccountPlatform {
            key: "115",
            label: "115 网盘",
            web: "https://115.com/",
            embed: false,
            hint: "手动兜底：F12 → Network → 刷新页面 → 点任意 115.com 请求 → 复制 Cookie 整行（需含 UID 与 SEID）",
        },
        AccountPlatform {
            key: "xunlei",
            label: "迅雷云盘",
            web: "https://pan.xunlei.com/",
            embed: false,
            hint: "网页登录会自动读取网页端登录凭据；手动兜底：F12 → Application → Local Storage → 复制 credentials_Xqp0kJBXWhwaTpB6 的 JSON 值",
        },
        AccountPlatform {
            key: "139",
            label: "移动云盘",
            web: "https://yun.139.com/",
            embed: false,
            hint: "手动兜底：F12 → Network → 刷新页面 → 点任意 yun.139.com 请求 → 复制 Cookie 整行（需含 Os_SSo_Sid 与 RMKEY，或含 authorization）",
        },
        AccountPlatform {
            key: "lanzou",
            label: "蓝奏云",
            web: "https://www.lanzou.com/",
            embed: false,
            hint: "手动兜底：F12 → Network → 刷新页面 → 点任意 pc.woozooo.com 请求 → 复制 Cookie 整行（需含 phpdisk_info）",
        },
        AccountPlatform {
            key: "guangya",
            label: "光鸭云盘",
            web: "https://www.guangyapan.com/",
            embed: false,
            hint: "网页登录会自动读取光鸭云盘网页端登录凭据并保存（无需手动抓包）；手动兜底：粘贴光鸭云盘账号 JSON，格式 {\"access_token\":\"…\",\"refresh_token\":\"…\"}（可选 device_id，32 位十六进制）；程序会自动刷新令牌并回写",
        },
        AccountPlatform {
            key: "webdav",
            label: "WebDAV（坚果云/绿联）",
            web: "https://www.jianguoyun.com/",
            embed: false,
            hint: "WebDAV 是一种协议，没有统一的网站登录页，无法通过网页登录自动获取 Cookie；请填写 WebDAV 配置 JSON：{\"url\":\"https://dav.jianguoyun.com/dav/\",\"username\":\"登录邮箱\",\"password\":\"应用密码\"}。支持坚果云、Nextcloud、Alist、群晖与绿联 NAS（绿联 NAS：控制面板 → 文件服务 → WebDAV 启用，局域网 http://NAS_IP:5005 或 https://NAS_IP:5006）",
        },
    ]
}

/// 账号页「视频账号」区列出的平台：与云盘账号共用同一套卡片、登录和手动 Cookie 流程
pub fn video_account_platforms() -> Vec<AccountPlatform> {
    vec![
        AccountPlatform {
            key: crate::video::COOKIE_BILIBILI,
            label: "哔哩哔哩",
            web: "https://www.bilibili.com/",
            embed: false,
            hint: "手动兜底：F12 → Network → 复制 Cookie 整行（需含 SESSDATA）",
        },
        AccountPlatform {
            key: crate::video::COOKIE_XHS,
            label: "小红书",
            web: "https://www.xiaohongshu.com/",
            embed: false,
            hint: "手动兜底：F12 → Network → 复制 Cookie 整行（需含 web_session）",
        },
        AccountPlatform {
            key: crate::video::COOKIE_PIXIV,
            label: "Pixiv",
            web: "https://www.pixiv.net/",
            embed: false,
            hint: "手动兜底：F12 → Network → 复制 Cookie 整行（需含 PHPSESSID）",
        },
    ]
}

static PAN_COOKIES: std::sync::OnceLock<Mutex<std::collections::HashMap<String, String>>> = std::sync::OnceLock::new();

fn cookies_cell() -> &'static Mutex<std::collections::HashMap<String, String>> {
    PAN_COOKIES.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

/// 读取某平台已保存的 Cookie（内存态，供 API 请求附带）
pub fn pan_cookie(key: &str) -> String {
    cookies_cell()
        .lock()
        .ok()
        .and_then(|g| g.get(key).cloned())
        .unwrap_or_default()
}

pub fn set_pan_cookie(key: &str, c: &str) {
    let cleaned = c.replace(['\r', '\n'], " ").trim().to_string();
    if let Ok(mut g) = cookies_cell().lock() {
        if cleaned.is_empty() {
            g.remove(key);
        } else {
            g.insert(key.to_string(), cleaned);
        }
    }
}

/// 设置当前夸克 Cookie（内存态，供 API 请求附带）
pub fn set_cookie(c: &str) {
    set_pan_cookie("quark", c);
}

pub fn cookie() -> String {
    pan_cookie("quark")
}

pub fn is_logged_in() -> bool {
    !cookie().is_empty()
}

/// 单个云盘账号（同平台可同时登录多个账号）
///
/// 凭证只保存在本机 `%APPDATA%\SoftwareHub\pan_login.json`，不上传任何服务器。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PanAccount {
    /// 账号行主键：首个账号沿用平台 key（如 `quark`），后续新增账号为 `<平台>-<时间戳36进制>`
    pub id: String,
    /// 凭证原文：Cookie 整行 / 123 的 authorToken / 迅雷凭据 JSON
    pub cookie: String,
    /// 平台昵称（校验时自动拉取）
    pub nickname: String,
    /// 用户自定义备注（空串 = 界面回退显示昵称）
    pub remark: String,
    /// 登录账号（手机号 / 邮箱 / 用户名，界面脱敏展示）
    pub account: String,
    /// 登录时间（Unix 秒；0 = 旧版本迁移数据，时间未知）
    pub login_at: i64,
    /// 登录方式：`web` 网页登录 / `cookie` 手动粘贴 / `password` 账号密码
    pub via: String,
}

impl PanAccount {
    /// 显示名：备注优先，回退昵称，再回退登录账号（脱敏在界面层做）
    pub fn display_name(&self) -> String {
        let r = self.remark.trim();
        if !r.is_empty() {
            return r.to_string();
        }
        let n = self.nickname.trim();
        if !n.is_empty() {
            return n.to_string();
        }
        self.account.trim().to_string()
    }

    /// 登录方式的中文说明
    pub fn via_label(&self) -> &'static str {
        match self.via.as_str() {
            "web" => "网页登录",
            "password" => "账号密码登录",
            _ => "Cookie 导入",
        }
    }
}

/// 判断两个账号行是否指向同一平台的同一个账号。
/// 除 Cookie 完全一致外，还按登录账号 / 昵称兜底，避免同一账号因各设备会话 Cookie 不同而在同步后重复。
pub fn account_matches(a: &PanAccount, b: &PanAccount) -> bool {
    let ca = a.cookie.replace(['\r', '\n'], " ").trim().to_string();
    let cb = b.cookie.replace(['\r', '\n'], " ").trim().to_string();
    if !ca.is_empty() && ca == cb {
        return true;
    }
    let aa = a.account.trim().to_lowercase();
    let ab = b.account.trim().to_lowercase();
    if !aa.is_empty() && !ab.is_empty() {
        return aa == ab;
    }
    let na = a.nickname.trim().to_lowercase();
    let nb = b.nickname.trim().to_lowercase();
    if !na.is_empty() && na == nb {
        return true;
    }
    false
}

fn to_base36(mut n: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut buf = Vec::new();
    while n > 0 {
        buf.push(DIGITS[(n % 36) as usize] as char);
        n /= 36;
    }
    buf.iter().rev().collect()
}

/// 云盘登录信息（多平台 + 多账号，只保存在本机 `%APPDATA%\SoftwareHub\pan_login.json`）
///
/// 每个平台可登录多个账号：`accounts` 存全部账号，`primary` 记录主账号 id。
/// 列目录 / 转存 / 下载 / 解析等需要单一身份的操作统一使用主账号凭证（`get(key)`）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PanLogin {
    /// 兼容旧版单平台字段（夸克）
    pub quark_cookie: String,
    /// 兼容旧版：平台 key -> 主账号凭证
    pub cookies: std::collections::HashMap<String, String>,
    /// 平台 key -> 该平台全部账号（主账号由 `primary` 指向）
    pub accounts: std::collections::HashMap<String, Vec<PanAccount>>,
    /// 平台 key -> 主账号 id
    pub primary: std::collections::HashMap<String, String>,
    /// 开启「并列独立展示」的平台 key 集合：这些平台在账号页每个账号单独占一张卡片
    pub split_display: std::collections::HashSet<String>,
}

impl PanLogin {
    fn now_ts() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    fn now_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    /// 迁移旧版数据：旧版 `cookies`（每平台一条 Cookie）→ `accounts` + `primary`
    pub fn migrate_legacy(&mut self) {
        if !self.quark_cookie.trim().is_empty() && !self.cookies.contains_key("quark") {
            let c = self.quark_cookie.clone();
            self.cookies.insert("quark".into(), c);
        }
        let legacy = self.cookies.clone();
        for (k, v) in legacy {
            let c = v.replace(['\r', '\n'], " ").trim().to_string();
            if c.is_empty() {
                continue;
            }
            let has = self.accounts.get(&k).map(|l| !l.is_empty()).unwrap_or(false);
            if !has {
                self.accounts.insert(
                    k.clone(),
                    vec![PanAccount {
                        id: k.clone(),
                        cookie: c,
                        login_at: 0,
                        via: "cookie".into(),
                        ..Default::default()
                    }],
                );
                self.primary.insert(k.clone(), k.clone());
            }
        }
        // 清理空凭证账号，并保证「有账号的平台一定有主账号」
        let keys: Vec<String> = self.accounts.keys().cloned().collect();
        for k in keys {
            let pid = self.primary.get(&k).cloned().unwrap_or_default();
            let mut fallback = String::new();
            if let Some(list) = self.accounts.get_mut(&k) {
                list.retain(|a| !a.cookie.trim().is_empty());
                if !list.iter().any(|a| a.id == pid) {
                    if let Some(first) = list.first() {
                        fallback = first.id.clone();
                    }
                }
            }
            let empty = self.accounts.get(&k).map(|l| l.is_empty()).unwrap_or(true);
            if empty {
                self.accounts.remove(&k);
                self.primary.remove(&k);
            } else if !fallback.is_empty() {
                self.primary.insert(k.clone(), fallback);
            }
        }
        // 迁移完成后清掉旧版兼容字段（cookies / quark_cookie），否则它们会在退出账号后「复活」成幽灵已登录态
        self.cookies.clear();
        self.quark_cookie.clear();
        // 收敛同一平台指向同一账号的重复行（例如同步后不同设备会话 Cookie 不同導致同一账号出现两条）
        self.dedupe_accounts();
    }

    /// 平台全部账号（主账号排第一位）
    pub fn accounts_of(&self, key: &str) -> Vec<PanAccount> {
        let mut list = self.accounts.get(key).cloned().unwrap_or_default();
        let pid = self.primary_id(key);
        if let Some(pos) = list.iter().position(|a| a.id == pid) {
            if pos > 0 {
                let a = list.remove(pos);
                list.insert(0, a);
            }
        }
        list
    }

    pub fn primary_id(&self, key: &str) -> String {
        self.primary.get(key).cloned().unwrap_or_default()
    }

    /// 平台主账号凭证（API 请求用）
    pub fn get(&self, key: &str) -> String {
        let pid = self.primary_id(key);
        if let Some(list) = self.accounts.get(key) {
            if let Some(a) = list.iter().find(|a| a.id == pid) {
                return a.cookie.clone();
            }
            if let Some(a) = list.first() {
                return a.cookie.clone();
            }
        }
        if key == "quark" && !self.quark_cookie.trim().is_empty() {
            return self.quark_cookie.clone();
        }
        self.cookies.get(key).cloned().unwrap_or_default()
    }

    /// 覆盖主账号凭证（兼容旧调用；空值 = 清除该平台全部账号）
    pub fn set(&mut self, key: &str, val: &str) {
        let cleaned = val.replace(['\r', '\n'], " ").trim().to_string();
        if cleaned.is_empty() {
            self.clear(key);
            return;
        }
        self.add_account(key, &cleaned, false, "", "");
    }

    /// 写入一次登录结果，返回落到的账号行 id。
    ///
    /// - 同凭证已存在：更新那一行（避免重复登录堆出重复账号）；
    /// - `new_account = true` 且已有账号（「添加账号」）：新开一行，不抢主账号；
    /// - 其余（首次登录 / 重新登录）：覆盖主账号那一行，继承主账号标记与备注。
    pub fn add_account(&mut self, key: &str, cookie: &str, new_account: bool, via: &str, account: &str) -> String {
        let cleaned = cookie.replace(['\r', '\n'], " ").trim().to_string();
        let now = Self::now_ts();
        let acct = account.trim().to_string();
        let pid_pre = self.primary.get(key).cloned().unwrap_or_default();
        let list = self.accounts.entry(key.to_string()).or_default();
        if !cleaned.is_empty() {
            let probe = PanAccount {
                cookie: cleaned.clone(),
                account: acct.clone(),
                ..Default::default()
            };
            if let Some(pos) = list
                .iter()
                .position(|a| a.cookie == cleaned || account_matches(a, &probe))
            {
                let id = list[pos].id.clone();
                // 同一账号重新登录 / 刷新会话：用新 Cookie 覆盖旧凭据，但保留备注与主账号位置
                if list[pos].cookie != cleaned {
                    list[pos].cookie = cleaned.clone();
                }
                list[pos].login_at = now;
                if !via.is_empty() {
                    list[pos].via = via.to_string();
                }
                if !acct.is_empty() {
                    list[pos].account = acct.clone();
                }
                let primary_ok = list.iter().any(|a| a.id == pid_pre);
                if !primary_ok {
                    self.primary.insert(key.to_string(), id.clone());
                }
                return id;
            }
        }
        if new_account && !list.is_empty() {
            let mut t = Self::now_ms();
            let mut id = format!("{}-{}", key, to_base36(t));
            while list.iter().any(|a| a.id == id) {
                t += 1;
                id = format!("{}-{}", key, to_base36(t));
            }
            list.push(PanAccount {
                id: id.clone(),
                cookie: cleaned,
                nickname: String::new(),
                remark: String::new(),
                account: acct,
                login_at: now,
                via: via.to_string(),
            });
            return id;
        }
        let pid = pid_pre;
        if let Some(a) = list.iter_mut().find(|a| a.id == pid) {
            a.cookie = cleaned;
            a.login_at = now;
            a.nickname.clear();
            if !via.is_empty() {
                a.via = via.to_string();
            }
            if !acct.is_empty() {
                a.account = acct.clone();
            }
            return a.id.clone();
        }
        if let Some(a) = list.first_mut() {
            a.cookie = cleaned;
            a.login_at = now;
            a.nickname.clear();
            if !via.is_empty() {
                a.via = via.to_string();
            }
            if !acct.is_empty() {
                a.account = acct.clone();
            }
            let id = a.id.clone();
            self.primary.insert(key.to_string(), id.clone());
            return id;
        }
        let id = key.to_string();
        list.push(PanAccount {
            id: id.clone(),
            cookie: cleaned,
            nickname: String::new(),
            remark: String::new(),
            account: acct,
            login_at: now,
            via: via.to_string(),
        });
        self.primary.insert(key.to_string(), id.clone());
        id
    }

    /// 该平台是否开启「并列独立展示」（多个账号各自占一张卡片）
    pub fn side_by_side(&self, key: &str) -> bool {
        self.split_display.contains(key)
    }

    /// 开关「并列独立展示」
    pub fn set_side_by_side(&mut self, key: &str, on: bool) {
        if on {
            self.split_display.insert(key.to_string());
        } else {
            self.split_display.remove(key);
        }
    }

    /// 合并同一平台内指向同一账号的重复行（同步 / 登录后收敛），返回是否有改动。
    /// 保留先出现的那一行（通常是主账号）的 id，Cookie 取登录时间较新的那份，空字段互相补齐。
    pub fn dedupe_accounts(&mut self) -> bool {
        let keys: Vec<String> = self.accounts.keys().cloned().collect();
        let mut changed = false;
        for key in keys {
            let Some(list) = self.accounts.get(&key).cloned() else { continue };
            let mut kept: Vec<PanAccount> = Vec::with_capacity(list.len());
            let mut id_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
            for mut a in list {
                a.cookie = a.cookie.replace(['\r', '\n'], " ").trim().to_string();
                if a.cookie.is_empty() {
                    changed = true;
                    continue;
                }
                if let Some(ex) = kept.iter_mut().find(|x| account_matches(x, &a)) {
                    if ex.cookie != a.cookie && a.login_at > ex.login_at {
                        ex.cookie = a.cookie.clone();
                        ex.login_at = a.login_at;
                        if !a.via.is_empty() {
                            ex.via = a.via.clone();
                        }
                    } else if ex.login_at == 0 && a.login_at > 0 {
                        ex.login_at = a.login_at;
                    }
                    if ex.nickname.trim().is_empty() && !a.nickname.trim().is_empty() {
                        ex.nickname = a.nickname.clone();
                    }
                    if ex.account.trim().is_empty() && !a.account.trim().is_empty() {
                        ex.account = a.account.clone();
                    }
                    if ex.remark.trim().is_empty() && !a.remark.trim().is_empty() {
                        ex.remark = a.remark.clone();
                    }
                    id_map.insert(a.id.clone(), ex.id.clone());
                    changed = true;
                } else {
                    id_map.insert(a.id.clone(), a.id.clone());
                    kept.push(a);
                }
            }
            if kept.is_empty() {
                self.accounts.remove(&key);
                self.primary.remove(&key);
                self.split_display.remove(&key);
                changed = true;
                continue;
            }
            if let Some(pid) = self.primary.get(&key).cloned() {
                if !kept.iter().any(|a| a.id == pid) {
                    let mapped = id_map.get(&pid).cloned().unwrap_or_default();
                    let new_pid = if kept.iter().any(|a| a.id == mapped) {
                        mapped
                    } else {
                        kept[0].id.clone()
                    };
                    self.primary.insert(key.clone(), new_pid);
                    changed = true;
                }
            } else {
                self.primary.insert(key.clone(), kept[0].id.clone());
                changed = true;
            }
            self.accounts.insert(key, kept);
        }
        changed
    }

    /// 设为主账号（列目录 / 转存 / 下载 / 解析改用该账号凭证）
    pub fn set_primary(&mut self, key: &str, id: &str) -> bool {
        let ok = self
            .accounts
            .get(key)
            .map(|l| l.iter().any(|a| a.id == id))
            .unwrap_or(false);
        if ok {
            self.primary.insert(key.to_string(), id.to_string());
        }
        ok
    }

    /// 改账号备注（空串 = 清掉备注，回退显示昵称）
    pub fn rename(&mut self, key: &str, id: &str, remark: &str) -> bool {
        if let Some(a) = self.accounts.get_mut(key).and_then(|l| l.iter_mut().find(|a| a.id == id)) {
            a.remark = remark.trim().to_string();
            true
        } else {
            false
        }
    }

    /// 退出单个账号：只删这一行；若删的是主账号，把同平台剩余的第一个补成主账号
    pub fn remove_account(&mut self, key: &str, id: &str) -> bool {
        let mut removed = false;
        if let Some(list) = self.accounts.get_mut(key) {
            let before = list.len();
            list.retain(|a| a.id != id);
            removed = list.len() != before;
        }
        if !removed {
            return false;
        }
        let empty = self.accounts.get(key).map(|l| l.is_empty()).unwrap_or(true);
        if empty {
            // 同时清掉旧版兼容字段：否则 get()/logged_in() 会回退读到残留 Cookie，界面仍显示「已登录」
            self.clear(key);
        } else {
            let pid = self.primary_id(key);
            let primary_ok = self
                .accounts
                .get(key)
                .map(|l| l.iter().any(|a| a.id == pid))
                .unwrap_or(false);
            if !primary_ok {
                if let Some(first) = self.accounts.get(key).and_then(|l| l.first()) {
                    let fid = first.id.clone();
                    self.primary.insert(key.to_string(), fid);
                }
            }
        }
        true
    }

    /// 回填账号昵称 / 登录账号（校验接口返回后调用）
    pub fn update_meta(&mut self, key: &str, id: &str, nickname: &str, account: &str) {
        let mut touched = false;
        if let Some(a) = self.accounts.get_mut(key).and_then(|l| l.iter_mut().find(|a| a.id == id)) {
            if !nickname.trim().is_empty() && a.nickname != nickname.trim() {
                a.nickname = nickname.trim().to_string();
                touched = true;
            }
            if !account.trim().is_empty() && a.account != account.trim() {
                a.account = account.trim().to_string();
                touched = true;
            }
        }
        // 校验回填登录账号 / 昵称后，如发现与同平台其它账号实际是同一账号，合并多余行
        if touched && self.account_count(key) > 1 {
            self.dedupe_accounts();
        }
    }

    /// 清除该平台全部账号
    pub fn clear(&mut self, key: &str) {
        self.accounts.remove(key);
        self.primary.remove(key);
        self.split_display.remove(key);
        self.cookies.remove(key);
        if key == "quark" {
            self.quark_cookie.clear();
        }
    }

    pub fn logged_in(&self, key: &str) -> bool {
        !self.get(key).trim().is_empty()
    }

    pub fn account_count(&self, key: &str) -> usize {
        self.accounts.get(key).map(|l| l.len()).unwrap_or(0)
    }

    pub fn logged_count(&self, plats: &[AccountPlatform]) -> usize {
        plats.iter().filter(|p| self.logged_in(p.key)).count()
    }

    /// 把主账号凭证同步回旧字段（兼容旧版 JSON 读取方）
    pub fn sync_legacy(&mut self) {
        self.cookies.clear();
        self.quark_cookie.clear();
        let keys: Vec<String> = self.accounts.keys().cloned().collect();
        for k in keys {
            let v = self.get(&k);
            if !v.is_empty() {
                self.cookies.insert(k.clone(), v.clone());
                if k == "quark" {
                    self.quark_cookie = v;
                }
            }
        }
    }
}

fn sync_memory_cookies(l: &PanLogin) {
    if let Ok(mut g) = cookies_cell().lock() {
        g.clear();
        // 按「账号表 ∪ 兼容字段」的全部平台取主凭证，保证内存态与 logged_in()/get() 判断一致
        let mut keys: Vec<&str> = l.accounts.keys().map(|s| s.as_str()).collect();
        for k in l.cookies.keys() {
            if !keys.contains(&k.as_str()) {
                keys.push(k.as_str());
            }
        }
        for k in keys {
            let c = l.get(k).replace(['\r', '\n'], " ").trim().to_string();
            if !c.is_empty() {
                g.insert(k.to_string(), c);
            }
        }
    }
}

fn pan_login_path() -> PathBuf {
    crate::util::appdata_dir().join("pan_login.json")
}

pub fn load_login() -> PanLogin {
    let mut l: PanLogin = fs::read_to_string(pan_login_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    l.migrate_legacy();
    sync_memory_cookies(&l);
    l
}

pub fn save_login(l: &PanLogin) {
    let mut saved = l.clone();
    saved.dedupe_accounts();
    saved.sync_legacy();
    sync_memory_cookies(&saved);
    if let Ok(s) = serde_json::to_string_pretty(&saved) {
        let _ = fs::write(pan_login_path(), s);
        crate::sync::mark_data_touched();
    }
}

/// 用新凭证替换某平台主账号的凭证（内存态 + 落盘），用于补全会话 Cookie / 刷新令牌等
pub fn update_credential(key: &str, new_cookie: &str) -> bool {
    let cleaned = new_cookie.replace(['\r', '\n'], " ").trim().to_string();
    if cleaned.is_empty() {
        return false;
    }
    let mut l = load_login();
    let id = l.primary_id(key);
    let mut ok = false;
    if let Some(list) = l.accounts.get_mut(key) {
        for a in list.iter_mut() {
            if a.id == id {
                a.cookie = cleaned.clone();
                ok = true;
                break;
            }
        }
    }
    if ok {
        save_login(&l);
    } else {
        // 兼容旧版只有兼容字段没有账号表的情况
        l.cookies.insert(key.to_string(), cleaned.clone());
        save_login(&l);
    }
    set_pan_cookie(key, &cleaned);
    ok
}

/// 校验夸克 Cookie 是否可用：调用夸克账号信息接口，成功返回昵称/手机号掩码
pub fn verify_quark_login(agent: &ureq::Agent) -> Result<String, String> {
    let ck = cookie();
    if ck.is_empty() {
        return Err("还没有填写夸克 Cookie".into());
    }
    let url = "https://pan.quark.cn/account/info?fr=pc&platform=pc";
    let resp = agent
        .get(url)
        .set("Accept", "application/json, text/plain, */*")
        .set("Referer", "https://pan.quark.cn/")
        .set("Cookie", &ck)
        .call()
        .map_err(|e| format!("请求夸克账号信息失败: {}", e))?;
    let body = resp.into_string().map_err(|e| format!("读取响应失败: {}", e))?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| format!("解析账号信息失败: {}", e))?;
    let ok = v.get("status").and_then(|x| x.as_i64()).map(|s| s == 200).unwrap_or(false) || v.get("success").is_some();
    if !ok {
        return Err(format!(
            "夸克未认可该 Cookie（{}）",
            v.get("message").and_then(|x| x.as_str()).unwrap_or("可能已过期，请重新复制")
        ));
    }
    let d = v.get("data").cloned().unwrap_or(serde_json::Value::Null);
    let nick = d
        .get("nickname")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| d.get("mobile").and_then(|x| x.as_str()))
        .unwrap_or("已登录");
    Ok(nick.to_string())
}

#[derive(Clone, Debug, Default)]
pub struct PanFile {
    pub fid: String,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub token: String,
}

pub fn browser_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(20))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .build()
}

fn q_urlenc(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            other => out.push_str(&format!("%{:02X}", other)),
        }
    }
    out
}

fn quark_msg(v: &serde_json::Value) -> String {
    let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(-1);
    let msg = v
        .get("message")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("code {}", code));
    match code {
        41008 => format!("需要提取码或提取码错误（{}）", msg),
        41006 => format!("分享不存在或已被取消（{}）", msg),
        41004 => format!("分享已过期（{}）", msg),
        _ => msg,
    }
}

fn quark_req(agent: &ureq::Agent, method: &str, path_query: &str, body: Option<&serde_json::Value>) -> Result<serde_json::Value, String> {
    let url = format!("{}{}", QUARK_API, path_query);
    let ck = cookie();
    let req = if method == "POST" {
        let mut r = agent
            .post(&url)
            .set("Content-Type", "application/json;charset=UTF-8")
            .set("Accept", "application/json, text/plain, */*")
            .set("Referer", "https://pan.quark.cn/")
            .set("Origin", "https://pan.quark.cn");
        if !ck.is_empty() {
            r = r.set("Cookie", &ck);
        }
        let payload = body.map(|b| b.to_string()).unwrap_or_else(|| "{}".to_string());
        r.send_string(&payload)
    } else {
        let mut r = agent
            .get(&url)
            .set("Accept", "application/json, text/plain, */*")
            .set("Referer", "https://pan.quark.cn/");
        if !ck.is_empty() {
            r = r.set("Cookie", &ck);
        }
        r.call()
    };
    match req {
        Ok(resp) => {
            let s = resp.into_string().map_err(|e| format!("读取夸克响应失败: {}", e))?;
            serde_json::from_str(&s).map_err(|e| format!("夸克接口返回异常: {}", e))
        }
        Err(ureq::Error::Status(code, resp)) => {
            let s = resp.into_string().unwrap_or_default();
            Err(format!(
                "夸克接口 HTTP {}：{}",
                code,
                s.chars().take(120).collect::<String>()
            ))
        }
        Err(e) => Err(format!("无法连接夸克接口: {}", e)),
    }
}

fn quark_ok(v: &serde_json::Value) -> bool {
    v.get("code").and_then(|x| x.as_i64()).unwrap_or(0) == 0
}

/// 列出夸克分享里的文件（匿名）
pub fn quark_list(agent: &ureq::Agent, pwd_id: &str, passcode: &str) -> Result<(QuarkCtx, Vec<PanFile>), String> {
    if pwd_id.trim().is_empty() {
        return Err("不是有效的夸克分享链接（缺少 /s/<id>）".into());
    }
    let body = serde_json::json!({"pwd_id": pwd_id, "passcode": passcode});
    let v = quark_req(agent, "POST", "/share/sharepage/token?pr=ucpro&fr=pc", Some(&body))?;
    if !quark_ok(&v) {
        return Err(format!("夸克分享校验失败：{}", quark_msg(&v)));
    }
    let stoken = v
        .get("data")
        .and_then(|d| d.get("stoken"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    if stoken.is_empty() {
        return Err("夸克接口未返回 stoken".into());
    }
    let q = format!(
        "/share/sharepage/detail?pr=ucpro&fr=pc&pwd_id={}&stoken={}&pdir_fid=0&force=0&_page=1&_size=50&_fetch_banner=0&_fetch_share=1&_fetch_total=1&_sort=file_type:asc,updated_at:desc",
        q_urlenc(pwd_id),
        q_urlenc(&stoken)
    );
    let d = quark_req(agent, "GET", &q, None)?;
    if !quark_ok(&d) {
        return Err(format!("获取夸克分享列表失败：{}", quark_msg(&d)));
    }
    let mut files = Vec::new();
    if let Some(list) = d.get("data").and_then(|x| x.get("list")).and_then(|x| x.as_array()) {
        for it in list {
            let fid = it.get("fid").and_then(|x| x.as_str()).unwrap_or("").to_string();
            if fid.is_empty() {
                continue;
            }
            files.push(PanFile {
                fid,
                name: it.get("file_name").and_then(|x| x.as_str()).unwrap_or("未命名").to_string(),
                size: it.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                is_dir: it.get("dir").and_then(|x| x.as_bool()).unwrap_or(false),
                token: it.get("share_fid_token").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            });
        }
    }
    if files.is_empty() {
        return Err("分享里没有可列出的文件".into());
    }
    Ok((QuarkCtx { pwd_id: pwd_id.to_string(), stoken }, files))
}

/// 尝试获取夸克分享文件的下载直链（匿名可能被限制，失败时给出明确原因）
pub fn quark_download_url(agent: &ureq::Agent, ctx: &QuarkCtx, f: &PanFile) -> Result<String, String> {
    let _ = (&ctx.pwd_id, &ctx.stoken);
    let body = serde_json::json!({"fids": [f.fid], "fid_token_list": [f.token], "target": ""});
    let v = quark_req(agent, "POST", "/share/sharepage/download?pr=ucpro&fr=pc", Some(&body))?;
    if !quark_ok(&v) {
        return Err(format!(
            "夸克未返回下载直链（{}）。匿名解析通常只能列文件，直链需要登录 Cookie；可在浏览器打开分享页下载。",
            quark_msg(&v)
        ));
    }
    let d = v.get("data").cloned().unwrap_or(serde_json::Value::Null);
    let pick = |x: &serde_json::Value| x.get("download_url").and_then(|s| s.as_str()).map(|s| s.to_string());
    if let Some(u) = pick(&d).filter(|s| !s.is_empty()) {
        return Ok(u);
    }
    if let Some(arr) = d.as_array() {
        for it in arr {
            if let Some(u) = pick(it).filter(|s| !s.is_empty()) {
                return Ok(u);
            }
        }
    }
    if let Some(arr) = d.get("list").and_then(|x| x.as_array()) {
        for it in arr {
            if let Some(u) = pick(it).filter(|s| !s.is_empty()) {
                return Ok(u);
            }
        }
    }
    Err("夸克未返回下载直链，可在浏览器打开分享页下载。".into())
}

// ----------------------------------------------------------------------------
// 多线程分片 + 断点续传（YunX 风格）
// ----------------------------------------------------------------------------
#[derive(Clone, Debug, Serialize, Deserialize)]
struct ResumeMeta {
    url: String,
    total: u64,
    chunk_size: u64,
    /// 每个分块已完成的字节数
    done: Vec<u64>,
}

fn meta_path(dest: &Path) -> PathBuf {
    PathBuf::from(format!("{}.shxmeta", dest.display()))
}

fn persist_meta(path: &Path, url: &str, total: u64, chunk_size: u64, done: &[u64]) {
    let m = ResumeMeta { url: url.to_string(), total, chunk_size, done: done.to_vec() };
    if let Ok(s) = serde_json::to_string(&m) {
        let _ = fs::write(path, s);
    }
}

/// 是否属于剪贴板自动识别关心的链接：网盘分享或 GitHub
pub fn clipboard_candidate(text: &str) -> Option<Parsed> {
    let p = detect(text);
    let hit = matches!(
        p.platform,
        Platform::Quark
            | Platform::Uc
            | Platform::Lanzou
            | Platform::Baidu
            | Platform::Pan115
            | Platform::Pan123
            | Platform::Pan139
            | Platform::Xunlei
            | Platform::Guangya
            | Platform::Aliyun
            | Platform::Tianyi
            | Platform::Chengtong
            | Platform::GitHub
            | Platform::Video
    );
    if hit && !p.url.is_empty() {
        Some(p)
    } else {
        None
    }
}

/// 剪贴板提示浮窗用的平台简称（对齐 YunX 的「发现「夸克」网盘分享链接」文案）
pub fn clipboard_short_name(p: &Platform) -> &'static str {
    use Platform::*;
    match p {
        Quark => "夸克",
        Uc => "UC",
        Lanzou => "蓝奏云",
        Baidu => "百度",
        Pan115 => "115",
        Pan123 => "123",
        Pan139 => "139",
        Xunlei => "迅雷",
        Guangya => "光鸭",
        Aliyun => "阿里云盘",
        Tianyi => "天翼云盘",
        Chengtong => "城通网盘",
        GitHub => "GitHub",
        Video => "视频",
        other => other.label(),
    }
}

pub fn clipboard_popup_title(p: &Platform) -> String {
    match p {
        Platform::GitHub => "发现 GitHub 分享链接".to_string(),
        _ => format!("发现「{}」网盘分享链接", clipboard_short_name(p)),
    }
}

pub fn clipboard_suggest_title(p: &Platform) -> String {
    match p {
        Platform::GitHub => "检测到 GitHub 分享链接".to_string(),
        _ => format!("检测到「{}」分享链接", clipboard_short_name(p)),
    }
}

/// 浮窗左侧徽标字（1–3 个字符，保证在 36px 方块内完整显示）
pub fn clipboard_badge(p: &Platform) -> &'static str {
    use Platform::*;
    match p {
        Quark => "夸",
        Uc => "UC",
        Lanzou => "蓝",
        Baidu => "百",
        Pan115 => "115",
        Pan123 => "123",
        Pan139 => "139",
        Xunlei => "迅",
        Guangya => "光",
        Aliyun => "阿",
        Tianyi => "天",
        Chengtong => "城",
        GitHub => "GH",
        Video => "视",
        _ => "链",
    }
}

/// 全局限速器（按已发送字节数与耗时做匀速间隔，跨线程共享）
struct RateLimit {
    bps: u64,
    start: std::time::Instant,
    sent: Mutex<u64>,
}

impl RateLimit {
    fn new(bps: u64) -> Option<Arc<Self>> {
        if bps == 0 {
            None
        } else {
            Some(Arc::new(RateLimit {
                bps,
                start: std::time::Instant::now(),
                sent: Mutex::new(0),
            }))
        }
    }
    fn throttle(&self, n: u64, cancel: &AtomicBool) {
        if n == 0 {
            return;
        }
        let wait = {
            let mut g = match self.sent.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            *g = g.saturating_add(n);
            let target = Duration::from_secs_f64(*g as f64 / self.bps as f64);
            let el = self.start.elapsed();
            if target > el {
                target - el
            } else {
                Duration::ZERO
            }
        };
        let mut left = wait;
        while left > Duration::ZERO && !cancel.load(Ordering::Relaxed) {
            let step = left.min(Duration::from_millis(100));
            std::thread::sleep(step);
            left = left.saturating_sub(step);
        }
    }
}

/// 下载期间阻止系统休眠的 RAII 守卫
struct AwakeGuard(bool);

impl AwakeGuard {
    fn new(on: bool) -> Self {
        if on {
            crate::util::set_keep_awake(true);
        }
        AwakeGuard(on)
    }
}

impl Drop for AwakeGuard {
    fn drop(&mut self) {
        if self.0 {
            crate::util::set_keep_awake(false);
        }
    }
}

/// 分片并发 + 断点续传下载；取消或失败时保留 `<dest>.shxmeta` 与已下载分块，下次自动续传。
pub fn download_resume(
    agent: &ureq::Agent,
    cands_in: &[String],
    dest: &Path,
    threads: usize,
    prog: &Arc<DlProgress>,
    cancel: &Arc<AtomicBool>,
    headers: &[(String, String)],
) -> Result<(), String> {
    download_resume_opts(
        agent,
        cands_in,
        dest,
        threads,
        prog,
        cancel,
        headers,
        &crate::model::DownloadOpts::default(),
    )
}

/// 带选项的分片下载：重试次数、全局限速、读缓冲、阻止休眠；服务器忽略 Range 时回退整文件下载。
#[allow(clippy::too_many_arguments)]
pub fn download_resume_opts(
    agent: &ureq::Agent,
    cands_in: &[String],
    dest: &Path,
    threads: usize,
    prog: &Arc<DlProgress>,
    cancel: &Arc<AtomicBool>,
    headers: &[(String, String)],
    opts: &crate::model::DownloadOpts,
) -> Result<(), String> {
    if cands_in.is_empty() {
        return Err("没有下载地址".into());
    }
    let _awake = AwakeGuard::new(opts.keep_awake);
    let mut info: Option<download::RangeInfo> = None;
    let mut first_err = String::new();
    for u in cands_in {
        match download::probe_size(agent, u, headers) {
            Ok(i) => {
                info = Some(i);
                break;
            }
            Err(e) => first_err = e,
        }
    }
    let Some(info) = info else {
        return Err(format!("无法连接下载源: {}", first_err));
    };
    let total = info.total;
    let threads = threads.clamp(1, 32);
    if !info.ranges || total < download::MIN_CHUNK * 2 {
        // 不支持 Range：退化为整文件下载（无法续传）
        prog.set_msg("该下载源不支持 Range 分块，改为整文件下载");
        return download::download_multithread(agent, cands_in, dest, threads, prog, cancel, headers);
    }
    prog.total.store(total, Ordering::Relaxed);

    download::ensure_parent(dest)?;
    let mpath = meta_path(dest);
    let mut chunk_size = (total / (threads as u64 * download::PLAN_CHUNKS as u64))
        .max(download::MIN_CHUNK)
        .min(8 * 1024 * 1024);
    let mut n_chunks = ((total + chunk_size - 1) / chunk_size) as usize;
    if n_chunks > download::MAX_CHUNKS {
        n_chunks = download::MAX_CHUNKS;
        chunk_size = (total + n_chunks as u64 - 1) / n_chunks as u64;
    }
    let chunk_len = move |i: usize| -> u64 {
        let start = i as u64 * chunk_size;
        let end = ((i as u64 + 1) * chunk_size - 1).min(total - 1);
        if start > end {
            0
        } else {
            end - start + 1
        }
    };

    // 读取断点
    let mut resumed = false;
    let mut done: Vec<u64> = vec![0; n_chunks];
    let mut file: Option<File> = None;
    if let Ok(s) = fs::read_to_string(&mpath) {
        if let Ok(m) = serde_json::from_str::<ResumeMeta>(&s) {
            if m.total == total && m.chunk_size == chunk_size && m.done.len() == n_chunks {
                if let Ok(f) = OpenOptions::new().read(true).write(true).open(dest) {
                    let flen = f.metadata().map(|x| x.len()).unwrap_or(0);
                    if flen == total {
                        done = m.done.iter().enumerate().map(|(i, &d)| d.min(chunk_len(i))).collect();
                        file = Some(f);
                        resumed = done.iter().any(|&d| d > 0);
                    }
                }
            }
        }
    }
    let file = if let Some(f) = file {
        f
    } else {
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(dest)
            .map_err(|e| format!("创建文件失败: {}", e))?;
        f.set_len(total).map_err(|e| format!("预分配失败: {}", e))?;
        f
    };
    let file = Arc::new(file);
    let done_now: u64 = done.iter().sum();
    prog.done.store(done_now, Ordering::Relaxed);
    let done_shared = Arc::new(Mutex::new(done));
    let cands: Vec<String> = cands_in.to_vec();
    let work: Vec<usize> = (0..n_chunks)
        .filter(|&i| {
            let d = done_shared.lock().map(|g| g[i]).unwrap_or(0);
            d < chunk_len(i)
        })
        .collect();
    let cursor = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let fail: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let range_ignored = Arc::new(AtomicBool::new(false));
    let meta_url = cands_in[0].clone();
    let attempts = opts.attempts();
    let read_buf = opts.buffer();
    let limiter = RateLimit::new(opts.speed_limit_bps);

    let mut handles = Vec::new();
    let hdrs: Vec<(String, String)> = headers.to_vec();
    for _ in 0..threads.min(work.len().max(1)) {
        let agent = agent.clone();
        let file = file.clone();
        let work = work.clone();
        let cursor = cursor.clone();
        let stop = stop.clone();
        let fail = fail.clone();
        let cands = cands.clone();
        let prog = prog.clone();
        let cancel = cancel.clone();
        let done_shared = done_shared.clone();
        let mpath = mpath.clone();
        let meta_url = meta_url.clone();
        let hdrs = hdrs.clone();
        let range_ignored = range_ignored.clone();
        let limiter = limiter.clone();
        handles.push(std::thread::spawn(move || {
            let nc = cands.len().max(1);
            loop {
                if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                    break;
                }
                let wi = cursor.fetch_add(1, Ordering::Relaxed);
                if wi >= work.len() {
                    break;
                }
                let idx = work[wi];
                let start = idx as u64 * chunk_size;
                let end = ((idx as u64 + 1) * chunk_size - 1).min(total - 1);
                let clen = end - start + 1;
                let mut ok = false;
                let mut last_err = String::from("未知错误");
                for attempt in 0..attempts {
                    if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let cur = done_shared.lock().map(|g| g[idx]).unwrap_or(0);
                    if cur >= clen {
                        ok = true;
                        break;
                    }
                    let pos0 = start + cur;
                    let url = &cands[(attempt as usize) % nc];
                    match download::get_with(&agent, url, &hdrs).set("Range", &format!("bytes={}-{}", pos0, end)).call() {
                        Ok(r) if r.status() == 206 => {
                            let mut reader = r.into_reader();
                            let mut buf = vec![0u8; read_buf];
                            let mut pos = pos0;
                            let mut good = true;
                            loop {
                                if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                                    good = false;
                                    break;
                                }
                                if pos > end {
                                    break;
                                }
                                let want = ((end - pos + 1) as usize).min(buf.len());
                                let n = match reader.read(&mut buf[..want]) {
                                    Ok(0) => break,
                                    Ok(n) => n,
                                    Err(e) => {
                                        last_err = format!("分块 #{} 读取中断: {}", idx, e);
                                        good = false;
                                        break;
                                    }
                                };
                                if let Err(e) = download::write_all_at(&file, &buf[..n], pos) {
                                    last_err = format!("写入失败: {}", e);
                                    good = false;
                                    stop.store(true, Ordering::Relaxed);
                                    break;
                                }
                                pos += n as u64;
                                if let Some(l) = &limiter {
                                    l.throttle(n as u64, &cancel);
                                }
                                prog.done.fetch_add(n as u64, Ordering::Relaxed);
                                if let Ok(mut g) = done_shared.lock() {
                                    g[idx] = g[idx] + n as u64;
                                    let snap = g.clone();
                                    let path = mpath.clone();
                                    // 每 1MB 落盘一次进度（小分块则每块结束落盘）
                                    if g[idx] % (1024 * 1024) < n as u64 {
                                        persist_meta(&path, &meta_url, total, chunk_size, &snap);
                                    }
                                }
                            }
                            if good && pos == end + 1 {
                                if let Ok(g) = done_shared.lock() {
                                    persist_meta(&mpath, &meta_url, total, chunk_size, &g);
                                }
                                ok = true;
                                break;
                            }
                            if let Ok(g) = done_shared.lock() {
                                persist_meta(&mpath, &meta_url, total, chunk_size, &g);
                            }
                            if last_err.starts_with("写入失败") {
                                break;
                            }
                            last_err = format!("分块 #{} 不完整 ({}/{})", idx, pos - start, clen);
                        }
                        Ok(_) => {
                            // 服务器忽略 Range 返回 200：停止分片，整体回退整文件下载
                            range_ignored.store(true, Ordering::Relaxed);
                            stop.store(true, Ordering::Relaxed);
                            break;
                        }
                        Err(e) => {
                            last_err = format!("分块 #{} 通道失败: {}", idx, e);
                        }
                    }
                    if attempt + 1 < attempts {
                        std::thread::sleep(Duration::from_millis((250 * (attempt as u64 + 1)).min(1200)));
                    }
                }
                if range_ignored.load(Ordering::Relaxed) {
                    break;
                }
                if !ok && !stop.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
                    if let Ok(mut g) = fail.lock() {
                        if g.is_none() {
                            *g = Some(last_err.clone());
                        }
                    }
                    stop.store(true, Ordering::Relaxed);
                }
            }
        }));
    }
    for h in handles {
        let _ = h.join();
    }
    if cancel.load(Ordering::Relaxed) && !range_ignored.load(Ordering::Relaxed) {
        return Err("已取消（已保留下载进度，下次继续可断点续传）".into());
    }
    if range_ignored.load(Ordering::Relaxed) {
        drop(file);
        let _ = fs::remove_file(&mpath);
        prog.done.store(0, Ordering::Relaxed);
        prog.set_msg("服务器忽略 Range，回退整文件下载");
        return download::download_multithread(agent, cands_in, dest, threads, prog, cancel, headers);
    }
    if let Some(e) = fail.lock().ok().and_then(|g| g.clone()) {
        return Err(format!("{}（已保留进度，可重试续传）", e));
    }
    let all_done = done_shared
        .lock()
        .map(|g| g.iter().enumerate().all(|(i, &d)| d >= chunk_len(i)))
        .unwrap_or(false);
    if all_done {
        let got = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        if got == total {
            let _ = fs::remove_file(&mpath);
            Ok(())
        } else {
            Err(format!("文件大小校验失败: {}/{}", got, total))
        }
    } else {
        Err("下载未完成（已保留进度，可重试续传）".into())
    }
}

/// 供 UI 展示：下载目录下的 YunX 子目录（跟随设置里的下载存放位置）
pub fn yunx_dir() -> PathBuf {
    crate::util::download_root().join("YunX")
}

pub fn human_size(n: u64) -> String {
    if n == 0 {
        "未知大小".into()
    } else {
        fmt_bytes(n)
    }
}

/// 给 selftest 用的速度格式
pub fn speed_text(bps: f64) -> String {
    fmt_speed(bps)
}
// ----------------------------------------------------------------------------
// 收藏（解析页）：保存分享链接 / 提取码 / 标题，供以后一键再次解析
// ----------------------------------------------------------------------------
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FavItem {
    /// 以链接本身作为去重键
    pub url: String,
    pub title: String,
    pub platform: String,
    pub passcode: String,
    pub time: String,
}

fn favs_path() -> PathBuf {
    crate::util::appdata_dir().join("yunx_favs.json")
}

pub fn load_favs() -> Vec<FavItem> {
    fs::read_to_string(favs_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<FavItem>>(&s).ok())
        .unwrap_or_default()
}

pub fn save_favs(v: &[FavItem]) {
    if let Ok(s) = serde_json::to_string_pretty(v) {
        let _ = fs::write(favs_path(), s);
        crate::sync::mark_data_touched();
    }
}

/// 根据输入文本构造收藏项（自动识别平台、提取链接与提取码）
pub fn make_fav(input: &str, fallback_title: &str) -> Option<FavItem> {
    let p = detect(input);
    if !p.url.starts_with("http") && !p.url.starts_with("magnet:") {
        return None;
    }
    let first_line = input
        .lines()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let mut title: String = if fallback_title.trim().is_empty() {
        first_line.to_string()
    } else {
        fallback_title.trim().to_string()
    };
    if title.chars().count() > 56 {
        title = title.chars().take(56).collect::<String>() + "…";
    }
    if title.is_empty() {
        title = p.url.clone();
    }
    Some(FavItem {
        url: p.url.clone(),
        title,
        platform: p.platform.label().to_string(),
        passcode: p.passcode.clone(),
        time: crate::util::now_full(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_cookies_migrate_to_accounts() {
        let mut l = PanLogin::default();
        l.cookies.insert("quark".into(), "__pus=a; __puus=b".into());
        l.cookies.insert("baidu".into(), "BDUSS=x".into());
        l.migrate_legacy();
        assert_eq!(l.account_count("quark"), 1);
        assert_eq!(l.get("quark"), "__pus=a; __puus=b");
        assert_eq!(l.primary_id("baidu"), "baidu");
        assert!(l.logged_in("baidu"));
        assert_eq!(l.account_count("uc"), 0);
        // 迁移后旧版兼容字段应被清空，退出最后一个账号不会再「复活」出已登录态
        assert!(l.cookies.is_empty());
        assert!(l.remove_account("baidu", "baidu"));
        assert!(!l.logged_in("baidu"));
        assert_eq!(l.get("baidu"), "");
    }

    #[test]
    fn remove_last_account_clears_stale_legacy_cookie() {
        // 模拟旧版内存态：accounts 与旧版 cookies 兼容字段同时存着百度 Cookie
        let mut l = PanLogin {
            cookies: [("baidu".to_string(), "BDUSS=x".to_string())].into_iter().collect(),
            ..Default::default()
        };
        l.add_account("baidu", "BDUSS=x", false, "web", "");
        assert_eq!(l.get("baidu"), "BDUSS=x");
        assert!(l.remove_account("baidu", "baidu"));
        assert!(!l.logged_in("baidu"));
        assert!(l.get("baidu").is_empty());
        assert!(l.cookies.is_empty());
        assert_eq!(l.account_count("baidu"), 0);
    }

    #[test]
    fn multi_account_add_switch_rename_remove() {
        let mut l = PanLogin::default();
        let p1 = l.add_account("quark", "ck-1", false, "web", "");
        assert_eq!(p1, "quark");
        assert_eq!(l.primary_id("quark"), "quark");
        // 日常重新登录覆盖主账号那一行，不新增账号
        let p1b = l.add_account("quark", "ck-1b", false, "web", "");
        assert_eq!(p1b, "quark");
        assert_eq!(l.account_count("quark"), 1);
        assert_eq!(l.get("quark"), "ck-1b");
        // 添加账号：新开一行，不抢主账号
        let p2 = l.add_account("quark", "ck-2", true, "cookie", "");
        assert!(p2.starts_with("quark-"));
        assert_eq!(l.account_count("quark"), 2);
        assert_eq!(l.get("quark"), "ck-1b");
        // 并列独立展示开关按平台持久化
        assert!(!l.side_by_side("quark"));
        l.set_side_by_side("quark", true);
        assert!(l.side_by_side("quark"));
        assert!(!l.side_by_side("baidu"));
        l.set_side_by_side("quark", false);
        assert!(!l.side_by_side("quark"));
        assert!(l.rename("quark", &p2, "小号"));
        let list = l.accounts_of("quark");
        assert_eq!(list[0].id, "quark");
        assert_eq!(list[1].display_name(), "小号");
        // 设为主账号：主账号排到第一位，API 用其凭证
        assert!(l.set_primary("quark", &p2));
        assert_eq!(l.get("quark"), "ck-2");
        assert_eq!(l.accounts_of("quark")[0].id, p2);
        assert!(l.set_primary("quark", "no-such-id") == false);
        assert_eq!(l.get("quark"), "ck-2");
        // 退出主账号：剩余账号自动补成主账号
        assert!(l.remove_account("quark", &p2));
        assert_eq!(l.primary_id("quark"), "quark");
        assert_eq!(l.get("quark"), "ck-1b");
        assert_eq!(l.account_count("quark"), 1);
        // 同一凭证重复登录不会堆出重复账号
        l.add_account("quark", "ck-1b", true, "web", "");
        assert_eq!(l.account_count("quark"), 1);
        // 清空平台
        l.clear("quark");
        assert!(!l.logged_in("quark"));
        assert_eq!(l.account_count("quark"), 0);
    }

    #[test]
    fn same_account_with_different_session_cookie_is_merged() {
        // 同一账号重新登录（Cookie 刷新）应覆盖原行，不应在「添加账号」时多出一行
        let mut l = PanLogin::default();
        let id1 = l.add_account("quark", "__pus=old", false, "web", "13800000000");
        let id2 = l.add_account("quark", "__pus=new", true, "web", "13800000000");
        assert_eq!(id1, id2);
        assert_eq!(l.account_count("quark"), 1);
        assert_eq!(l.get("quark"), "__pus=new");

        // 旧数据里已存在的重复行（不同设备同步而来、Cookie 不同但账号相同）自动收敛
        let mut raw = PanLogin::default();
        raw.accounts.insert(
            "quark".into(),
            vec![
                PanAccount {
                    id: "quark".into(),
                    cookie: "__pus=a".into(),
                    account: "13800000000".into(),
                    nickname: "阿罗".into(),
                    login_at: 10,
                    ..Default::default()
                },
                PanAccount {
                    id: "quark-dup".into(),
                    cookie: "__pus=b".into(),
                    account: "13800000000".into(),
                    login_at: 20,
                    ..Default::default()
                },
            ],
        );
        raw.primary.insert("quark".into(), "quark-dup".into());
        assert!(raw.dedupe_accounts());
        assert_eq!(raw.account_count("quark"), 1);
        assert_eq!(raw.primary_id("quark"), "quark", "被合并的主账号 id 应映射回保留行");
        assert_eq!(raw.accounts_of("quark")[0].id, "quark");
        assert_eq!(raw.get("quark"), "__pus=b", "合并后应取登录时间较新的 Cookie");
    }

    #[test]
    fn update_meta_and_legacy_sync() {
        let mut l = PanLogin::default();
        let id = l.add_account("123", "jwt-token", false, "password", "13800001234");
        assert_eq!(id, "123");
        assert_eq!(l.accounts_of("123")[0].display_name(), "13800001234");
        l.update_meta("123", &id, "阿罗", "");
        assert_eq!(l.accounts_of("123")[0].nickname, "阿罗");
        assert_eq!(l.accounts_of("123")[0].display_name(), "阿罗");
        l.sync_legacy();
        assert_eq!(l.cookies.get("123").cloned().unwrap_or_default(), "jwt-token");
        // 旧字段反序列化（无 accounts 字段）也能读
        let old: PanLogin = serde_json::from_str(r#"{"quark_cookie":"q=1","cookies":{"quark":"q=1","115":"UID=1; SEID=2"}}"#).unwrap();
        let mut old = old;
        old.migrate_legacy();
        assert_eq!(old.account_count("quark"), 1);
        assert_eq!(old.account_count("115"), 1);
        assert_eq!(old.get("115"), "UID=1; SEID=2");
    }
}
