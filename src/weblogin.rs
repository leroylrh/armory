//! 云盘「网页登录」：用系统自带的 WebView2（Edge 内核）打开网盘官网登录页，
//! 用户在弹出的窗口里扫码 / 验证码 / 密码登录后，程序自动读取登录态并回传保存，
//! 不再要求用户按 F12 手动复制 Cookie。
//!
//! - 支持 Cookie 鉴权的平台（夸克 / UC / 百度 / 115 / 139 / 蓝奏云）：轮询 WebView2 的 Cookie 管理器，
//!   检测到必需键（如夸克的 `__pus` + `__puus`、百度的 `BDUSS`）即拼成 Cookie 整行；
//! - 登录态写在 localStorage 的平台（123 云盘 `authorToken`、迅雷 `credentials_*`）：
//!   注入脚本读取并解析后返回；
//! - 视频账号（哔哩哔哩 `SESSDATA`、小红书 `web_session`、Pixiv `PHPSESSID`）同样走这里：
//!   在弹窗里登录后把对应域名下的 Cookie 整行拼好回传，存入 `video_*` 账号键；
//! - 每次登录用独立的临时 WebView2 数据目录（不残留旧登录态，便于换号），窗口关闭后自动清理。

use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::num::NonZeroIsize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use raw_window_handle::{HasWindowHandle, HandleError, RawWindowHandle, WindowHandle, Win32WindowHandle};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetStockObject, UpdateWindow, HBRUSH, WHITE_BRUSH};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetSystemMetrics,
    GetWindowLongPtrW, IsWindow, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SetTimer, SetWindowLongPtrW, ShowWindow, TranslateMessage, UnregisterClassW, CREATESTRUCTW, CS_HREDRAW,
    CS_VREDRAW, GWLP_USERDATA, IDC_ARROW, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, WINDOW_EX_STYLE, WM_APP,
    WM_CLOSE, WM_DESTROY, WM_NCCREATE, WM_TIMER, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};
use wry::{NewWindowResponse, PageLoadEvent, WebContext, WebView, WebViewBuilder};

// ----------------------------------------------------------------------------
// 对外事件与会话
// ----------------------------------------------------------------------------
#[derive(Debug)]
pub enum WebLoginEvent {
    /// 自动拿到了登录凭据（Cookie 整行，或该平台的本地凭据原文）
    Captured(String),
    /// 用户关闭了登录窗口（或点了取消）
    Cancelled,
    /// 内嵌浏览器无法启动等错误
    Failed(String),
}

pub struct WebLoginSession {
    pub key: &'static str,
    pub rx: Receiver<WebLoginEvent>,
    pub cancel: Arc<AtomicBool>,
}

// ----------------------------------------------------------------------------
// 登录平台规格：登录页地址 + 登录态检测方式
// ----------------------------------------------------------------------------
pub struct LoginSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub url: &'static str,
    pub probe: Probe,
}

pub enum Probe {
    Cookies {
        /// 参与匹配的 Cookie 域名后缀（如 quark.cn / baidu.com）
        domains: &'static [&'static str],
        /// 必须全部出现（且值非空）的 Cookie 名
        required: &'static [&'static str],
        /// 任一出现即视为登录（如 139 的 authorization）
        any_of: &'static [&'static str],
        /// 非空时只保留这些字段（如 115 只保留 UID/CID/SEID/KID）
        keep: &'static [&'static str],
    },
    Script {
        js: &'static str,
        parse: fn(&str) -> Option<String>,
    },
}

const SCRIPT_123: &str = r#"(function(){try{return String(localStorage.getItem('authorToken')||'');}catch(e){return '';}})()"#;

// 阿里云盘网页端登录态保存在 localStorage（`token` 整段 JSON，含 access_token / refresh_token）
const SCRIPT_ALIYUN: &str = r#"(function(){try{
var pick='';
try{var direct=localStorage.getItem('token');if(direct){var d=JSON.parse(direct);if(d&&d.refresh_token)pick=direct;}}catch(e){}
if(!pick){for(var i=0;i<localStorage.length;i++){var k=localStorage.key(i);if(!k)continue;var s=localStorage.getItem(k);if(!s||s.indexOf('refresh_token')<0)continue;try{var v=JSON.parse(s);if(v&&v.refresh_token){pick=s;break;}}catch(e){}}}
if(!pick)return '';
var obj=JSON.parse(pick);
if(!obj||typeof obj!=='object'||!obj.refresh_token)return '';
return JSON.stringify(obj);
}catch(e){return '';}})()"#;

// 迅雷网页端（pan.xunlei.com）生产环境 clientId 为 Xqp0kJBXWhwaTpB6（见 drive::XL_WEB_CLIENT_ID），
// 登录凭据存于 localStorage：`credentials_<clientId>` 或多账号时的 `credentials_<clientId>@<sub>`，
// 验证码令牌存于 `captcha_<clientId>`（{token, expires_at}）。
const SCRIPT_XUNLEI: &str = r#"(function(){try{
var cid='Xqp0kJBXWhwaTpB6';
var pick='';
try{var sub=localStorage.getItem('current_sub');if(sub)pick=localStorage.getItem('credentials_'+cid+'@'+sub)||'';}catch(e){}
if(!pick){try{pick=localStorage.getItem('credentials_'+cid)||'';}catch(e){}}
if(!pick){try{for(var i=0;i<localStorage.length;i++){var k=localStorage.key(i);if(!k||k.indexOf('credentials_')!==0)continue;var s=localStorage.getItem(k);if(s&&s.indexOf('access_token')>-1){pick=s;break;}}}catch(e){}}
if(!pick)return '';
var data=JSON.parse(pick);
if(!data||typeof data!=='object'||Array.isArray(data))return '';
try{var c=JSON.parse(localStorage.getItem('captcha_'+cid)||'{}');if(c&&c.token&&Date.parse(c.expires_at)>Date.now())data.captcha_token=c.token;}catch(e){}
try{var all=document.cookie.split(';');for(var j=0;j<all.length;j++){var d0=all[j].trim();if(d0.indexOf('deviceid=')!==0)continue;var d=decodeURIComponent(d0.slice(9));data.device_id=(d.indexOf('.')>-1&&d.length>32)?d.split('.')[1].slice(0,32):d;break;}}catch(e){}
return JSON.stringify(data);
}catch(e){return '';}})()"#;

// 光鸭云盘网页端采用 OAuth2 localStorage：凭证存于 `credentials_<clientId>`（多账号时带 `@sub`），
// 值为含 access_token / refresh_token 的 JSON；同时记录设备 ID 于 `swangpan_web_device_id`。
const SCRIPT_GUANGYA: &str = r#"(function(){try{
var pick=null,keyUsed='';
try{var sub=localStorage.getItem('current_sub');if(sub){var kk='credentials_'+'aMe-8VSlkrbQXpUR'+'@'+sub;var ss=localStorage.getItem(kk);if(ss){var vv=JSON.parse(ss);if(vv&&vv.access_token){pick=vv;keyUsed=kk;}}}}catch(e){}
if(!pick){for(var i=0;i<localStorage.length;i++){var k=localStorage.key(i);if(!k||k.indexOf('credentials_')!==0)continue;var s=localStorage.getItem(k);if(!s||s.indexOf('access_token')<0)continue;try{var v=JSON.parse(s);if(v&&v.access_token&&String(v.access_token).length>10){pick=v;keyUsed=k;}}catch(e){}}}
if(!pick)return '';
var client='aMe-8VSlkrbQXpUR';
var rest=keyUsed.slice('credentials_'.length);var at=rest.indexOf('@');if(at>=0)rest=rest.slice(0,at);
if(rest)client=rest;
var out={access_token:pick.access_token,refresh_token:pick.refresh_token||'',client_id:client};
try{var dev=localStorage.getItem('swangpan_web_device_id');if(dev)out.device_id=dev;}catch(e){}
return JSON.stringify(out);
}catch(e){return '';}})()"#;

pub fn specs() -> &'static [LoginSpec] {
    &[
        LoginSpec {
            key: "quark",
            label: "夸克网盘",
            url: "https://pan.quark.cn/?fr=pc&platform=pc",
            probe: Probe::Cookies {
                domains: &["quark.cn"],
                required: &["__pus", "__puus"],
                any_of: &[],
                keep: &[],
            },
        },
        LoginSpec {
            key: "uc",
            label: "UC 网盘",
            url: "https://drive.uc.cn/",
            probe: Probe::Cookies {
                domains: &["uc.cn"],
                required: &["__pus", "__puus"],
                any_of: &[],
                keep: &[],
            },
        },
        LoginSpec {
            key: "baidu",
            label: "百度网盘",
            url: "https://pan.baidu.com/",
            probe: Probe::Cookies {
                domains: &["baidu.com"],
                required: &["BDUSS"],
                any_of: &[],
                keep: &[],
            },
        },
        LoginSpec {
            key: "aliyun",
            label: "阿里云盘",
            url: "https://www.alipan.com/",
            probe: Probe::Script { js: SCRIPT_ALIYUN, parse: parse_aliyun },
        },
        LoginSpec {
            key: "tianyi",
            label: "天翼云盘",
            url: "https://cloud.189.cn/web/login.html",
            probe: Probe::Cookies {
                domains: &["189.cn"],
                required: &["COOKIE_LOGIN_USER"],
                any_of: &[],
                keep: &[],
            },
        },
        LoginSpec {
            key: "123",
            label: "123 云盘",
            url: "https://www.123pan.com/",
            probe: Probe::Script { js: SCRIPT_123, parse: parse_123 },
        },
        LoginSpec {
            key: "115",
            label: "115 网盘",
            url: "https://115.com/",
            probe: Probe::Cookies {
                domains: &["115.com"],
                required: &["UID", "SEID"],
                any_of: &[],
                keep: &["UID", "CID", "SEID", "KID"],
            },
        },
        LoginSpec {
            key: "xunlei",
            label: "迅雷云盘",
            url: "https://pan.xunlei.com/",
            probe: Probe::Script { js: SCRIPT_XUNLEI, parse: parse_xunlei },
        },
        LoginSpec {
            key: "139",
            label: "移动云盘",
            url: "https://yun.139.com/m/#/login",
            probe: Probe::Cookies {
                domains: &["10086.cn", "139.com"],
                required: &["Os_SSo_Sid", "RMKEY"],
                any_of: &["authorization"],
                keep: &[],
            },
        },
        LoginSpec {
            key: "lanzou",
            label: "蓝奏云",
            url: "https://pc.woozooo.com/account.php?action=login",
            probe: Probe::Cookies {
                domains: &["woozooo.com"],
                required: &["phpdisk_info"],
                any_of: &[],
                keep: &[],
            },
        },
        LoginSpec {
            key: "guangya",
            label: "光鸭云盘",
            url: "https://www.guangyapan.com/",
            probe: Probe::Script { js: SCRIPT_GUANGYA, parse: parse_guangya },
        },
        // ---- 视频账号（B 站 / 小红书 / Pixiv）：登录后自动抓取网页 Cookie ----
        LoginSpec {
            key: "video_bilibili",
            label: "哔哩哔哩",
            url: "https://passport.bilibili.com/login",
            probe: Probe::Cookies {
                domains: &["bilibili.com"],
                // SESSDATA 是 B 站登录态主凭据（扫码 / 密码 / 短信登录成功后写入 .bilibili.com）
                required: &["SESSDATA"],
                any_of: &[],
                keep: &[],
            },
        },
        LoginSpec {
            key: "video_xhs",
            label: "小红书",
            url: "https://www.xiaohongshu.com/explore",
            probe: Probe::Cookies {
                domains: &["xiaohongshu.com"],
                // web_session 只在登录后下发；a1 / webId 等未登录也有，不能作为登录判据
                required: &["web_session"],
                any_of: &[],
                keep: &[],
            },
        },
        LoginSpec {
            key: "video_pixiv",
            label: "Pixiv",
            url: "https://www.pixiv.net/",
            probe: Probe::Cookies {
                domains: &["pixiv.net"],
                required: &["PHPSESSID"],
                any_of: &[],
                keep: &[],
            },
        },
    ]
}

pub fn spec_for(key: &str) -> Option<&'static LoginSpec> {
    specs().iter().find(|s| s.key == key)
}

fn json_string(raw: &str) -> Option<String> {
    serde_json::from_str::<String>(raw.trim()).ok()
}

/// 123 云盘：localStorage.authorToken（请求时以 `Bearer <token>` 发出）
fn parse_123(raw: &str) -> Option<String> {
    let text = json_string(raw)?;
    let token = text.trim().trim_start_matches("Bearer ").trim();
    if token.len() < 16 || token.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    Some(format!("authorToken={}", token))
}

/// 阿里云盘：localStorage token JSON（保留含 refresh_token 的对象）；也接受直接粘贴 refresh_token 原文
fn parse_aliyun(raw: &str) -> Option<String> {
    let text = json_string(raw).unwrap_or_else(|| raw.trim().to_string());
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    if t.starts_with('{') {
        let v: serde_json::Value = serde_json::from_str(t).ok()?;
        let rt = v.get("refresh_token").and_then(|x| x.as_str()).unwrap_or("").trim();
        if rt.len() < 16 {
            return None;
        }
        Some(v.to_string())
    } else {
        let rt = t.trim_start_matches("Bearer ").trim();
        if rt.len() < 16 || rt.chars().any(|c| c.is_whitespace()) {
            return None;
        }
        Some(serde_json::json!({ "refresh_token": rt }).to_string())
    }
}

/// 迅雷云盘：localStorage.credentials_<clientId>（网页版 access/refresh token）
fn parse_xunlei(raw: &str) -> Option<String> {
    let text = json_string(raw)?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let obj = v.as_object()?;
    let get = |keys: &[&str]| -> String {
        keys.iter()
            .find_map(|k| obj.get(*k).and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string()))
            .unwrap_or_default()
    };
    let access = get(&["access_token", "accessToken"]);
    let refresh = get(&["refresh_token", "refreshToken"]);
    let valid = |t: &str| {
        t.len() >= 20
            && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~' | '+' | '/' | '='))
    };
    if !access.is_empty() && !valid(&access) {
        return None;
    }
    if !refresh.is_empty() && !valid(&refresh) {
        return None;
    }
    if access.is_empty() && refresh.is_empty() {
        return None;
    }
    Some(text)
}

/// 光鸭云盘：localStorage `credentials_<clientId>` 的 OAuth JSON（保留 access_token / refresh_token 等）
fn parse_guangya(raw: &str) -> Option<String> {
    let text = json_string(raw)?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let obj = v.as_object()?;
    let access = obj.get("access_token").and_then(|x| x.as_str()).unwrap_or("").trim();
    let refresh = obj.get("refresh_token").and_then(|x| x.as_str()).unwrap_or("").trim();
    if access.len() < 8 && refresh.len() < 8 {
        return None;
    }
    let mut out = serde_json::Map::new();
    if !access.is_empty() {
        out.insert("access_token".into(), serde_json::json!(access));
    }
    if !refresh.is_empty() {
        out.insert("refresh_token".into(), serde_json::json!(refresh));
    }
    for k in ["device_id", "client_id"] {
        if let Some(val) = obj.get(k).and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
            out.insert(k.into(), serde_json::json!(val));
        }
    }
    Some(serde_json::Value::Object(out).to_string())
}

// ----------------------------------------------------------------------------
// 启动登录窗口 / 清理临时数据目录
// ----------------------------------------------------------------------------
fn webview_root() -> PathBuf {
    crate::util::appdata_dir().join("webview")
}

fn temp_profile_dir(key: &str) -> PathBuf {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    webview_root().join(format!("{}-{}", key, stamp))
}

/// 清除某平台遗留的临时 WebView2 数据目录（退出登录 / 登录窗口关闭后使用）
pub fn clear_profile(key: &str) {
    let prefix = format!("{}-", key);
    let root = webview_root();
    if let Ok(rd) = fs::read_dir(&root) {
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with(&prefix) {
                let _ = fs::remove_dir_all(ent.path());
            }
        }
    }
}

fn cleanup_profile_later(dir: PathBuf) {
    std::thread::spawn(move || {
        for _ in 0..10 {
            if !dir.exists() || fs::remove_dir_all(&dir).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(700));
        }
    });
}

/// 打开某平台的网页登录窗口（阻塞在后台线程里，结果通过 `WebLoginSession::rx` 返回）
pub fn start(ctx: &egui::Context, spec: &'static LoginSpec) -> WebLoginSession {
    // 清掉该平台上次遗留的临时 WebView2 数据目录（含异常退出残留），保证每次都是全新登录态
    clear_profile(spec.key);
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel2 = cancel.clone();
    let ui_ctx = ctx.clone();
    let key = spec.key;
    let _ = std::thread::Builder::new()
        .name(format!("web-login-{}", key))
        .spawn(move || {
            let ev = match run_login_window(spec, cancel2) {
                Ok(Some(cred)) => WebLoginEvent::Captured(cred),
                Ok(None) => WebLoginEvent::Cancelled,
                Err(e) => WebLoginEvent::Failed(e),
            };
            let _ = tx.send(ev);
            ui_ctx.request_repaint();
        });
    WebLoginSession { key, rx, cancel }
}

// ----------------------------------------------------------------------------
// Win32 窗口 + WebView2
// ----------------------------------------------------------------------------
const TIMER_POLL: usize = 0x51;
const POLL_MS: u32 = 800;
const MSG_SCRIPT_DONE: u32 = WM_APP + 1;

struct ScriptShared {
    hwnd: AtomicIsize,
    inflight: AtomicBool,
    pending: Mutex<Option<String>>,
    /// 页面是否已经完成过一次加载（用于确定 Cookie 基准快照的采样时机）
    page_loaded: AtomicBool,
}

struct WndData {
    spec: &'static LoginSpec,
    cancel: Arc<AtomicBool>,
    webview: Option<WebView>,
    captured: Option<String>,
    done: bool,
    in_poll: bool,
    shared: Arc<ScriptShared>,
    started_at: Instant,
    /// 首次观测到页面加载完成的时间
    loaded_at: Option<Instant>,
    /// Cookie 基准快照：None = 还没采样；(Some(None)) = 页面加载完时没有命中登录键；
    /// Some(Some(x)) = 页面加载完时就已经有 x（例如 pixiv 匿名访问就会下发 PHPSESSID），要等它变化才算登录成功
    baseline: Option<Option<String>>,
}

/// Cookie 基准快照采样前的最短等待（页面加载完成后再等一小会儿，让页面脚本把匿名 Cookie 都种完）
const BASELINE_SETTLE: Duration = Duration::from_millis(700);
/// 兜底：即使一直没收到页面加载完成回调，超过这个时间也强制采样基准快照
const BASELINE_FALLBACK: Duration = Duration::from_secs(8);

/// Cookie 探测的一次判定：先采样基准快照，之后只有组合结果与快照不同才算登录成功。
/// 这样未登录时就存在的 Cookie（如 pixiv 的匿名 PHPSESSID、小红书的 a1）不会被误判成登录态导致提前关窗。
fn cookie_probe_decide(
    baseline: &mut Option<Option<String>>,
    sample: Option<String>,
    ready_to_snapshot: bool,
) -> Option<String> {
    match baseline {
        None => {
            if ready_to_snapshot {
                *baseline = Some(sample);
            }
            None
        }
        Some(base) => {
            if sample != *base {
                sample
            } else {
                None
            }
        }
    }
}

struct HwndHandle(HWND);
impl HasWindowHandle for HwndHandle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = self.0 .0 as isize;
        let nz = NonZeroIsize::new(raw).ok_or(HandleError::Unavailable)?;
        let h = Win32WindowHandle::new(nz);
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(h)) })
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            let ptr = (*cs).lpCreateParams as isize;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WndData;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let data = &mut *ptr;
    match msg {
        WM_TIMER if wparam.0 == TIMER_POLL => {
            poll_once(hwnd, data);
            // 若关闭动作发生在 cookies() 内部的消息泵里，WM_QUIT 可能已被内部泵吃掉；这里补发一次让外层循环退出
            if !IsWindow(hwnd).as_bool() {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        m if m == MSG_SCRIPT_DONE => {
            poll_once(hwnd, data);
            if !IsWindow(hwnd).as_bool() {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            data.done = true;
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// 弹窗（window.open / target=_blank）里的链接是否允许由 WebView2 自己开子窗口承载。
/// http(s) 走内嵌弹窗（共享登录态），其它协议（自定义 scheme 等）一律拦掉，不唤起外部程序。
fn keep_in_app_popup(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("http://") || u.starts_with("https://")
}

fn cookie_matches_domain(domain: &str, domains: &[&str]) -> bool {
    let d = domain.trim().trim_start_matches('.').to_ascii_lowercase();
    domains.iter().any(|suffix| {
        let s = suffix.trim_start_matches('.').to_ascii_lowercase();
        d == s || d.ends_with(&format!(".{}", s))
    })
}

/// 从 WebView2 的 Cookie 列表里挑出目标域名下的 Cookie，去重（同名取最后一个值）并检查登录键
fn compose_cookie(
    cookies: &[wry::cookie::Cookie<'static>],
    domains: &[&str],
    required: &[&str],
    any_of: &[&str],
    keep: &[&str],
) -> Option<String> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, String> = HashMap::new();
    for c in cookies {
        let name = c.name().trim();
        let val = c.value();
        if name.is_empty() || val.is_empty() {
            continue;
        }
        let domain = c.domain().unwrap_or("");
        if !cookie_matches_domain(domain, domains) {
            continue;
        }
        if !keep.is_empty() && !keep.contains(&name) {
            continue;
        }
        if !map.contains_key(name) {
            order.push(name.to_string());
        }
        map.insert(name.to_string(), val.to_string());
    }
    let has = |k: &str| map.get(k).map(|v| !v.is_empty()).unwrap_or(false);
    let required_ok = !required.is_empty() && required.iter().all(|k| has(k));
    let any_ok = !any_of.is_empty() && any_of.iter().any(|k| has(k));
    if !required_ok && !any_ok {
        return None;
    }
    let joined = order
        .iter()
        .filter_map(|k| map.get(k).map(|v| format!("{}={}", k, v)))
        .collect::<Vec<_>>()
        .join("; ");
    if joined.is_empty() {
        None
    } else {
        Some(joined)
    }
}

unsafe fn poll_once(hwnd: HWND, data: &mut WndData) {
    if data.done || data.in_poll {
        return;
    }
    if data.cancel.load(Ordering::Relaxed) {
        data.done = true;
        let _ = DestroyWindow(hwnd);
        return;
    }
    data.in_poll = true;
    let outcome: Option<String> = match &data.spec.probe {
        Probe::Cookies { domains, required, any_of, keep } => {
            let cookies = data.webview.as_ref().and_then(|w| w.cookies().ok());
            let sample = cookies.and_then(|list| compose_cookie(&list, domains, required, any_of, keep));
            // 采样时机：页面加载完成后稍等片刻；或超过兜底时间
            if data.loaded_at.is_none() && data.shared.page_loaded.load(Ordering::Relaxed) {
                data.loaded_at = Some(Instant::now());
            }
            let ready = data.loaded_at.map(|t| t.elapsed() >= BASELINE_SETTLE).unwrap_or(false)
                || data.started_at.elapsed() >= BASELINE_FALLBACK;
            cookie_probe_decide(&mut data.baseline, sample, ready)
        }
        Probe::Script { js, parse } => {
            let mut out = None;
            if let Some(raw) = data.shared.pending.lock().ok().and_then(|mut g| g.take()) {
                data.shared.inflight.store(false, Ordering::Relaxed);
                out = parse(&raw);
            }
            if out.is_none() && !data.shared.inflight.load(Ordering::Relaxed) {
                if let Some(wv) = data.webview.as_ref() {
                    data.shared.inflight.store(true, Ordering::Relaxed);
                    let shared = data.shared.clone();
                    let h = hwnd.0 as isize;
                    let _ = wv.evaluate_script_with_callback(*js, move |raw| {
                        if let Ok(mut g) = shared.pending.lock() {
                            *g = Some(raw);
                        }
                        let _ = PostMessageW(HWND(h as *mut c_void), MSG_SCRIPT_DONE, WPARAM(0), LPARAM(0));
                    });
                }
            }
            out
        }
    };
    data.in_poll = false;
    if let Some(cred) = outcome {
        if !cred.trim().is_empty() {
            data.captured = Some(cred);
            data.done = true;
            let _ = DestroyWindow(hwnd);
        }
    }
}

fn run_login_window(spec: &'static LoginSpec, cancel: Arc<AtomicBool>) -> Result<Option<String>, String> {
    let com_inited = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };

    let class_w = wide("ArmoryWebLogin");
    let hinstance = unsafe {
        GetModuleHandleW(None)
            .map(|m| HINSTANCE(m.0))
            .map_err(|e| format!("初始化登录窗口失败: {}", e))?
    };

    let shared = Arc::new(ScriptShared {
        hwnd: AtomicIsize::new(0),
        inflight: AtomicBool::new(false),
        pending: Mutex::new(None),
        page_loaded: AtomicBool::new(false),
    });

    // 用堆上的 WndData 作为窗口用户数据：建窗口时通过 lpCreateParams 传入指针，消息循环结束后回收
    let mut data = Box::new(WndData {
        spec,
        cancel: cancel.clone(),
        webview: None,
        captured: None,
        done: false,
        in_poll: false,
        shared: Arc::clone(&shared),
        started_at: Instant::now(),
        loaded_at: None,
        baseline: None,
    });
    let data_ptr = data.as_mut() as *mut WndData as *const c_void;

    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: Default::default(),
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH(GetStockObject(WHITE_BRUSH).0),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
            hIconSm: Default::default(),
        };
        let _ = RegisterClassExW(&wc);

        let dpi = (GetDpiForSystem().max(96) as f32) / 96.0;
        let sw = GetSystemMetrics(SM_CXSCREEN).max(640);
        let sh = GetSystemMetrics(SM_CYSCREEN).max(480);
        // 网盘官网都是桌面宽布局（夸克登录卡片在右侧，约需 1100px 宽），窗口太窄会把登录区裁切出横向滚动条
        let w = ((1180.0 * dpi) as i32).min((sw as f32 * 0.94) as i32);
        let h = ((880.0 * dpi) as i32).min((sh as f32 * 0.94) as i32);
        let x = (sw - w) / 2;
        let y = (sh - h) / 2;
        let title = wide(&format!("登录{} · 藏器（登录成功自动保存，关闭窗口可取消）", spec.label));
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            w,
            h,
            None,
            None,
            hinstance,
            Some(data_ptr),
        ) {
            Ok(h) => h,
            Err(e) => {
                let _ = UnregisterClassW(PCWSTR(class_w.as_ptr()), hinstance);
                if com_inited {
                    CoUninitialize();
                }
                return Err(format!("创建登录窗口失败: {}", e));
            }
        };
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);
        shared.hwnd.store(hwnd.0 as isize, Ordering::Relaxed);

        let profile = temp_profile_dir(spec.key);
        let mut web_context = WebContext::new(Some(profile.clone()));
        let loaded_flag = Arc::clone(&shared);
        let builder = WebViewBuilder::new_with_web_context(&mut web_context)
            .with_url(spec.url)
            .with_devtools(true)
            .with_clipboard(true)
            .with_on_page_load_handler(move |ev, _url| {
                if matches!(ev, PageLoadEvent::Finished) {
                    loaded_flag.page_loaded.store(true, Ordering::Relaxed);
                }
            })
            .with_new_window_req_handler(|url, _features| {
                if keep_in_app_popup(&url) {
                    // 留在内嵌 WebView2 里开子窗口：与主窗口共享同一临时配置目录 / Cookie 罐和 window.opener。
                    // 之前用系统默认浏览器打开，微信扫码等第三方登录（如百度网盘微信登录）完成后 Cookie 只落在
                    // 系统浏览器里，本应用永远抓不到登录态。
                    NewWindowResponse::Allow
                } else {
                    NewWindowResponse::Deny
                }
            });
        let webview = match builder.build(&HwndHandle(hwnd)) {
            Ok(wv) => wv,
            Err(e) => {
                let _ = DestroyWindow(hwnd);
                let _ = UnregisterClassW(PCWSTR(class_w.as_ptr()), hinstance);
                if com_inited {
                    CoUninitialize();
                }
                cleanup_profile_later(profile);
                return Err(format!("内嵌浏览器启动失败（需要系统自带 WebView2 运行时）: {}", e));
            }
        };
        data.webview = Some(webview);
        SetTimer(hwnd, TIMER_POLL, POLL_MS, None);

        let mut msg = MSG::default();
        loop {
            let r = GetMessageW(&mut msg, None, 0, 0).0;
            if r <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = KillTimer(hwnd, TIMER_POLL);
        let outcome = data.captured.take();
        drop(data.webview.take());
        drop(web_context);
        let _ = UnregisterClassW(PCWSTR(class_w.as_ptr()), hinstance);
        cleanup_profile_later(profile);
        if com_inited {
            CoUninitialize();
        }
        Ok(outcome)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use wry::cookie::Cookie;

    fn ck(name: &str, value: &str, domain: &str) -> Cookie<'static> {
        Cookie::build((name.to_string(), value.to_string()))
            .domain(domain.to_string())
            .path("/")
            .build()
    }

    #[test]
    fn quark_needs_both_pus_cookies() {
        let only_pus = vec![ck("__pus", "a", ".quark.cn")];
        assert!(compose_cookie(&only_pus, &["quark.cn"], &["__pus", "__puus"], &[], &[]).is_none());
        let both = vec![
            ck("__pus", "a", ".quark.cn"),
            ck("__puus", "b", ".quark.cn"),
            ck("other", "x", ".example.com"),
        ];
        let joined = compose_cookie(&both, &["quark.cn"], &["__pus", "__puus"], &[], &[]).unwrap();
        assert!(joined.contains("__pus=a"));
        assert!(joined.contains("__puus=b"));
        assert!(!joined.contains("other="));
    }

    #[test]
    fn dedup_same_name_last_wins() {
        let list = vec![ck("__pus", "old", ".quark.cn"), ck("__pus", "new", "pan.quark.cn")];
        let joined = compose_cookie(&list, &["quark.cn"], &["__pus"], &[], &[]).unwrap();
        assert_eq!(joined, "__pus=new");
    }

    #[test]
    fn keep_filter_for_115() {
        let list = vec![ck("UID", "1", ".115.com"), ck("SEID", "2", ".115.com"), ck("noise", "3", ".115.com")];
        let joined = compose_cookie(
            &list,
            &["115.com"],
            &["UID", "SEID"],
            &[],
            &["UID", "CID", "SEID", "KID"],
        )
        .unwrap();
        assert_eq!(joined, "UID=1; SEID=2");
    }

    #[test]
    fn mobile_139_accepts_authorization_cookie() {
        let list = vec![ck("authorization", "tok", ".139.com")];
        assert!(compose_cookie(&list, &["10086.cn", "139.com"], &["Os_SSo_Sid", "RMKEY"], &["authorization"], &[]).is_some());
        let direct = vec![ck("RMKEY", "r", "yun.139.com"), ck("Os_SSo_Sid", "s", "mail.10086.cn")];
        assert!(compose_cookie(&direct, &["10086.cn", "139.com"], &["Os_SSo_Sid", "RMKEY"], &["authorization"], &[]).is_some());
    }

    #[test]
    fn parse_123_token() {
        assert_eq!(
            parse_123("\"abcdefghijklmnop1234\"").as_deref(),
            Some("authorToken=abcdefghijklmnop1234")
        );
        assert!(parse_123("\"\"").is_none());
        assert!(parse_123("\"short\"").is_none());
    }

    #[test]
    fn popup_stays_in_app_for_http() {
        // 微信扫码等第三方登录弹窗必须留在内嵌 WebView2（共享 Cookie 罐），不能丢给系统浏览器
        assert!(keep_in_app_popup("https://open.weixin.qq.com/connect/qrconnect?appid=wx123"));
        assert!(keep_in_app_popup("http://passport.baidu.com/"));
        assert!(!keep_in_app_popup("baiduyun://action=open"));
        assert!(!keep_in_app_popup(""));
    }

    #[test]
    fn xunlei_script_uses_api_client_id() {
        // 网页端 localStorage 键名必须与接口签名用的 clientId 一致，避免字母顺序写错导致永远读不到凭据
        assert!(SCRIPT_XUNLEI.contains(&format!("'{}'", crate::drive::XL_WEB_CLIENT_ID)));
        assert!(crate::yunx::account_platforms()
            .iter()
            .any(|p| p.key == "xunlei" && p.hint.contains(&format!("credentials_{}", crate::drive::XL_WEB_CLIENT_ID))));
    }

    #[test]
    fn video_accounts_have_login_specs() {
        // 视频账号设置页的三个 Cookie 键必须都有网页登录规格，否则「网页登录」按钮会退回手动编辑
        for key in [crate::video::COOKIE_BILIBILI, crate::video::COOKIE_XHS, crate::video::COOKIE_PIXIV] {
            let spec = spec_for(key).unwrap_or_else(|| panic!("缺少视频账号登录规格: {}", key));
            assert!(matches!(spec.probe, Probe::Cookies { .. }), "{} 应使用 Cookie 探测", key);
        }
    }

    #[test]
    fn video_cookie_probes() {
        fn probe_of(spec: &LoginSpec) -> (&'static [&'static str], &'static [&'static str], &'static [&'static str], &'static [&'static str]) {
            match &spec.probe {
                Probe::Cookies { domains, required, any_of, keep } => (*domains, *required, *any_of, *keep),
                _ => panic!("{} 应使用 Cookie 探测", spec.key),
            }
        }

        // B 站：未登录（只有 buvid3 等）不触发；有 SESSDATA 才判定登录成功，且带上 bili_jct / DedeUserID
        let (domains, required, any_of, keep) = probe_of(spec_for(crate::video::COOKIE_BILIBILI).unwrap());
        let anon = vec![ck("buvid3", "x", ".bilibili.com"), ck("SESSDATA", "", ".bilibili.com")];
        assert!(compose_cookie(&anon, domains, required, any_of, keep).is_none());
        let logged = vec![
            ck("SESSDATA", "sess", ".bilibili.com"),
            ck("bili_jct", "jct", ".bilibili.com"),
            ck("DedeUserID", "42", ".bilibili.com"),
            ck("other", "x", ".example.com"),
        ];
        let joined = compose_cookie(&logged, domains, required, any_of, keep).unwrap();
        assert!(joined.contains("SESSDATA=sess"));
        assert!(joined.contains("bili_jct=jct"));
        assert!(!joined.contains("other="));

        // 小红书：a1 / webId 未登录也有，只有 web_session 才算登录
        let (domains, required, any_of, keep) = probe_of(spec_for(crate::video::COOKIE_XHS).unwrap());
        let anon = vec![ck("a1", "a", ".xiaohongshu.com"), ck("webId", "w", ".xiaohongshu.com")];
        assert!(compose_cookie(&anon, domains, required, any_of, keep).is_none());
        let logged = vec![ck("a1", "a", ".xiaohongshu.com"), ck("web_session", "ws", ".xiaohongshu.com")];
        let joined = compose_cookie(&logged, domains, required, any_of, keep).unwrap();
        assert!(joined.contains("web_session=ws"));

        // Pixiv：PHPSESSID 为登录态
        let (domains, required, any_of, keep) = probe_of(spec_for(crate::video::COOKIE_PIXIV).unwrap());
        let none = vec![ck("p_ab_id", "1", ".pixiv.net")];
        assert!(compose_cookie(&none, domains, required, any_of, keep).is_none());
        let logged = vec![ck("PHPSESSID", "123_abc", ".pixiv.net")];
        assert_eq!(compose_cookie(&logged, domains, required, any_of, keep).as_deref(), Some("PHPSESSID=123_abc"));
    }

    #[test]
    fn cookie_probe_waits_for_baseline_then_detects_change() {
        // 还没到采样时机：不判成功，也不记快照
        let mut base: Option<Option<String>> = None;
        assert!(cookie_probe_decide(&mut base, Some("SESSDATA=x".into()), false).is_none());
        assert!(base.is_none());
        // 采样时机到：记下初始快照（未登录 = 无命中）
        assert!(cookie_probe_decide(&mut base, None, true).is_none());
        assert_eq!(base, Some(None));
        // 之后出现登录 Cookie → 判定登录成功
        assert_eq!(
            cookie_probe_decide(&mut base, Some("SESSDATA=x".into()), true).as_deref(),
            Some("SESSDATA=x")
        );

        // 场景：pixiv 匿名访问就会下发 PHPSESSID（cookie 在页面加载后就已存在）
        let mut base: Option<Option<String>> = None;
        assert!(cookie_probe_decide(&mut base, Some("PHPSESSID=anon".into()), true).is_none());
        // 没变化：不能误判为登录成功，窗口不能提前关闭
        assert!(cookie_probe_decide(&mut base, Some("PHPSESSID=anon".into()), true).is_none());
        // 登录后 PHPSESSID 变化 → 才判定成功
        assert_eq!(
            cookie_probe_decide(&mut base, Some("PHPSESSID=user".into()), true).as_deref(),
            Some("PHPSESSID=user")
        );
    }

    #[test]
    fn guangya_login_spec_captures_oauth_credentials() {
        let spec = spec_for("guangya").expect("光鸭云盘应有网页登录规格");
        assert!(matches!(spec.probe, Probe::Script { .. }));
        assert!(SCRIPT_GUANGYA.contains(crate::drive::GY_DEFAULT_CLIENT));
        let inner = r#"{"access_token":"abcdefgh12345678","refresh_token":"zyxwvuts87654321","device_id":"0123456789abcdef0123456789abcdef","client_id":"aMe-8VSlkrbQXpUR"}"#;
        let raw = serde_json::to_string(inner).unwrap();
        let out = parse_guangya(&raw).unwrap();
        assert!(out.contains("access_token"));
        assert!(out.contains("refresh_token"));
        assert!(out.contains("0123456789abcdef0123456789abcdef"));
        assert!(parse_guangya("\"{}\"").is_none());
    }

    #[test]
    fn parse_xunlei_creds() {
        let inner = r#"{"access_token":"abcdefghijklmnopqrstuvwxyz123456","refresh_token":"zyxwvutsrqponmlkjihgfedcba654321","sub":"u1"}"#;
        let raw = serde_json::to_string(inner).unwrap();
        let out = parse_xunlei(&raw).unwrap();
        assert!(out.contains("access_token"));
        assert!(parse_xunlei("\"\"").is_none());
        let bad = serde_json::to_string(r#"{"access_token":"short"}"#).unwrap();
        assert!(parse_xunlei(&bad).is_none());
    }
}
