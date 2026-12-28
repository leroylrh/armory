//! 网页登录平台规格（桌面端 WebView2 与 Android 端 WebView 共用）：
//! 登录页地址 + 登录态检测方式（Cookie 探测或 localStorage 脚本探测）。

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

