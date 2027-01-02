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

// 城通网盘网页端（my.ctfile.com）：登录令牌存于 sessionStorage（token / refresh_token / access_token_expiry）。
// 直接返回给核心解析成 kind=ctweb 的凭据，驱动改用官方 /home/file/... 网页接口，不依赖会员开放接口。
const SCRIPT_CHENGTONG: &str = r#"(function(){try{
var t=sessionStorage.getItem('token');if(!t)return '';
return JSON.stringify({kind:'ctweb',token:t,refresh_token:sessionStorage.getItem('refresh_token')||'',expires_ms:parseInt(sessionStorage.getItem('access_token_expiry')||'0',10)||0});
}catch(e){return '';}})()"#;

// 阿里云盘网页端登录态保存在 localStorage / sessionStorage（`token` 整段 JSON，含 access_token / refresh_token）
const SCRIPT_ALIYUN: &str = r#"(function(){try{
var pick='';
function scan(st){if(!st)return '';try{var d0=st.getItem('token');if(d0){var d=JSON.parse(d0);if(d&&d.refresh_token)return d0;}}catch(e){}try{for(var i=0;i<st.length;i++){var k=st.key(i);if(!k)continue;var s=st.getItem(k);if(!s||s.indexOf('refresh_token')<0)continue;try{var v=JSON.parse(s);if(v&&v.refresh_token)return s;}catch(e){}}}catch(e){}return '';}
try{pick=scan(localStorage);}catch(e){}
if(!pick){try{pick=scan(sessionStorage);}catch(e){}}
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
            url: "https://www.alipan.com/sign/in",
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
            // 直接进登录页：www.123pan.com 是官网宣传主页，没有登录入口
            url: "https://user.123pan.cn/centerlogin",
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
            key: "chengtong",
            label: "城通网盘",
            url: "https://my.ctfile.com/login",
            probe: Probe::Script { js: SCRIPT_CHENGTONG, parse: parse_chengtong },
        },
        LoginSpec {
            key: "guangya",
            label: "光鸭云盘",
            url: "https://www.guangyapan.com/oauth/login",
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

/// 城通网盘：sessionStorage 里的网页端访问令牌（访问 api.ctfile.com 的 /home/... 接口）
fn parse_chengtong(raw: &str) -> Option<String> {
    let text = json_string(raw).unwrap_or_else(|| raw.trim().to_string());
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(t).ok()?;
    if v.get("kind").and_then(|x| x.as_str()) != Some("ctweb") {
        return None;
    }
    let token = v
        .get("token")
        .or_else(|| v.get("access_token"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .trim_start_matches("Bearer ")
        .trim();
    if token.len() < 16 || token.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    let refresh = v.get("refresh_token").and_then(|x| x.as_str()).unwrap_or("").trim();
    let expires_ms = v.get("expires_ms").and_then(|x| x.as_u64()).unwrap_or(0);
    Some(
        serde_json::json!({
            "kind": "ctweb",
            "token": token,
            "refresh_token": refresh,
            "expires_ms": expires_ms,
        })
        .to_string(),
    )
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn parse_xunlei_creds() {
        let inner = r#"{"access_token":"abcdefghijklmnopqrstuvwxyz123456","refresh_token":"zyxwvutsrqponmlkjihgfedcba654321","sub":"u1"}"#;
        let raw = serde_json::to_string(inner).unwrap();
        let out = parse_xunlei(&raw).unwrap();
        assert!(out.contains("access_token"));
        assert!(parse_xunlei("\"\"").is_none());
        let bad = serde_json::to_string(r#"{"access_token":"short"}"#).unwrap();
        assert!(parse_xunlei(&bad).is_none());
    }

    #[test]
    fn xunlei_script_uses_api_client_id() {
        // 网页端 localStorage 键名必须与接口签名用的 clientId 一致，避免字母顺序写错导致永远读不到凭据
        assert!(SCRIPT_XUNLEI.contains(&format!("'{}'", crate::drive::XL_WEB_CLIENT_ID)));
    }

    #[test]
    fn chengtong_login_spec_captures_web_token() {
        let spec = spec_for("chengtong").expect("城通网盘应有网页登录规格");
        assert!(matches!(spec.probe, Probe::Script { .. }));
        assert!(spec.url.contains("my.ctfile.com"));
        let inner = r#"{"kind":"ctweb","token":"eyJhbGciOiJIUzI1NiJ9.abcdef.ghijkl","refresh_token":"rt-1234567890","expires_ms":1893456000000}"#;
        let raw = serde_json::to_string(inner).unwrap();
        let out = parse_chengtong(&raw).expect("应解析出 ctweb 凭据");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["kind"], "ctweb");
        assert_eq!(v["token"], "eyJhbGciOiJIUzI1NiJ9.abcdef.ghijkl");
        assert_eq!(v["refresh_token"], "rt-1234567890");
        assert!(parse_chengtong("\"\"").is_none());
        assert!(parse_chengtong(r#""{"kind":"other","token":"eyJhbGciOiJIUzI1NiJ9.abcdef.ghijkl"}""#).is_none());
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
    fn aliyun_login_spec_parses_token() {
        let spec = spec_for("aliyun").expect("阿里云盘应有网页登录规格");
        assert!(matches!(spec.probe, Probe::Script { .. }));
        let inner = r#"{"access_token":"at","refresh_token":"abcdefghijklmnop1234"}"#;
        let raw = serde_json::to_string(inner).unwrap();
        assert!(parse_aliyun(&raw).unwrap().contains("refresh_token"));
        assert!(parse_aliyun("\"abcdefghijklmnop1234\"").unwrap().contains("refresh_token"));
        assert!(parse_aliyun("\"short\"").is_none());
    }

    #[test]
    fn drive_login_urls_are_direct_login_pages() {
        // 123 云盘首页（www.123pan.com）只是官网宣传页，必须直接打开登录页才能看到登录入口
        let p123 = spec_for("123").expect("123 云盘应有网页登录规格");
        assert!(p123.url.contains("user.123pan.cn/centerlogin"), "123 url={}", p123.url);
        // 天翼云盘桌面登录页（页面内嵌 open.e.189.cn 的扫码登录 iframe）
        let tianyi = spec_for("tianyi").expect("天翼云盘应有网页登录规格");
        assert_eq!(tianyi.url, "https://cloud.189.cn/web/login.html");
    }

    #[test]
    fn video_accounts_have_login_specs() {
        // 视频账号设置页的三个 Cookie 键必须都有网页登录规格，否则「网页登录」按钮会退回手动编辑
        for key in [crate::video::COOKIE_BILIBILI, crate::video::COOKIE_XHS, crate::video::COOKIE_PIXIV] {
            let spec = spec_for(key).unwrap_or_else(|| panic!("缺少视频账号登录规格: {}", key));
            assert!(matches!(spec.probe, Probe::Cookies { .. }), "{} 应使用 Cookie 探测", key);
        }
    }
}

