use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn appdata_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let d = base.join("SoftwareHub");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// 用户在设置里指定的下载存放根目录（None = 使用默认的「下载」目录）
static DOWNLOAD_ROOT: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

fn download_root_slot() -> &'static RwLock<Option<PathBuf>> {
    DOWNLOAD_ROOT.get_or_init(|| RwLock::new(None))
}

/// 应用设置里的下载存放位置（空字符串 = 恢复默认）
pub fn set_download_root(dir: &str) {
    let s = normalize_download_root(dir);
    let v = if s.is_empty() { None } else { Some(PathBuf::from(s)) };
    if let Ok(mut g) = download_root_slot().write() {
        *g = v;
    }
}

/// 当前生效的自定义下载根目录（未设置时为 None）
pub fn custom_download_root() -> Option<PathBuf> {
    download_root_slot().read().ok().and_then(|g| g.clone())
}

/// 默认下载目录：%USERPROFILE%\Downloads（不存在时退回用户目录）
pub fn default_downloads_dir() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let d = base.join("Downloads");
    if d.exists() {
        d
    } else {
        base
    }
}

/// 下载根目录：设置里自定义的位置，未设置时用系统「下载」目录
pub fn downloads_dir() -> PathBuf {
    custom_download_root().unwrap_or_else(default_downloads_dir)
}

/// 藏器的下载子目录：`<下载根目录>\SoftwareHub`（安装包、Komi 资产、YunX 文件都保存在这里）
pub fn download_root() -> PathBuf {
    downloads_dir().join("SoftwareHub")
}

/// 规范化设置里填写的下载根目录：去首尾空白 / 引号 / 末尾反斜杠；空字符串表示默认
pub fn normalize_download_root(dir: &str) -> String {
    let mut s = dir.trim().trim_matches('"').trim().to_string();
    while s.ends_with('\\') && s.len() > 3 {
        s.pop();
    }
    s
}

/// 校验设置里填写的下载根目录：空 = 默认；否则必须为绝对路径，且目录可创建（不存在时自动创建）
pub fn validate_download_root(dir: &str) -> Result<String, String> {
    let s = normalize_download_root(dir);
    if s.is_empty() {
        return Ok(s);
    }
    let p = PathBuf::from(&s);
    if !p.is_absolute() {
        return Err("请输入完整的绝对路径（例如 D:\\Downloads）".into());
    }
    if !p.exists() {
        std::fs::create_dir_all(&p).map_err(|e| format!("无法创建目录：{}", e))?;
    }
    if !p.is_dir() {
        return Err("该路径不是文件夹".into());
    }
    Ok(s)
}

/// 按设置值计算实际存放目录 `<根目录>\SoftwareHub`（不读全局状态，便于设置页实时预览与「打开文件夹」）
pub fn effective_download_root(setting: &str) -> PathBuf {
    let s = normalize_download_root(setting);
    let base = if s.is_empty() {
        default_downloads_dir()
    } else {
        PathBuf::from(s)
    };
    base.join("SoftwareHub")
}

/// 打开 Windows 原生「选择文件夹」对话框（已选目录作为起点）；取消返回 None
#[cfg(windows)]
pub fn pick_folder(initial: Option<&std::path::Path>, title: &str) -> Option<PathBuf> {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    #[repr(C)]
    struct BrowseInfoW {
        hwnd_owner: isize,
        pidl_root: *const c_void,
        psz_display_name: *mut u16,
        lpsz_title: *const u16,
        ul_flags: u32,
        lpfn: Option<unsafe extern "system" fn(isize, u32, isize, isize) -> i32>,
        lparam: isize,
        i_image: i32,
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHBrowseForFolderW(lpbi: *mut BrowseInfoW) -> *mut c_void;
        fn SHGetPathFromIDListW(pidl: *const c_void, psz_path: *mut u16) -> i32;
        fn SHParseDisplayName(
            psz_name: *const u16,
            pbc: *mut c_void,
            ppidl: *mut *mut c_void,
            sfgao_in: u32,
            psfgao_out: *mut u32,
        ) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, co_init: u32) -> i32;
        fn CoUninitialize();
        fn CoTaskMemFree(pv: *const c_void);
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> isize;
    }

    const BIF_RETURNONLYFSDIRS: u32 = 0x0001;
    const BIF_EDITBOX: u32 = 0x0010;
    const BIF_NEWDIALOGSTYLE: u32 = 0x0040;

    unsafe {
        // COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE
        let hr = CoInitializeEx(std::ptr::null_mut(), 0x2 | 0x4);
        // S_OK / S_FALSE 需要配对 CoUninitialize；RPC_E_CHANGED_MODE（已由其它模式初始化）则不需要
        let need_uninit = hr >= 0;

        let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let mut root: *mut c_void = std::ptr::null_mut();
        if let Some(dir) = initial {
            let w: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            let mut sfgao = 0u32;
            if SHParseDisplayName(w.as_ptr(), std::ptr::null_mut(), &mut root, 0, &mut sfgao) != 0 {
                root = std::ptr::null_mut();
            }
        }

        let mut display = vec![0u16; 260];
        let mut bi = BrowseInfoW {
            hwnd_owner: GetForegroundWindow(),
            pidl_root: root as *const c_void,
            psz_display_name: display.as_mut_ptr(),
            lpsz_title: title_w.as_ptr(),
            ul_flags: BIF_RETURNONLYFSDIRS | BIF_EDITBOX | BIF_NEWDIALOGSTYLE,
            lpfn: None,
            lparam: 0,
            i_image: 0,
        };
        let pidl = SHBrowseForFolderW(&mut bi);
        let mut out = None;
        if !pidl.is_null() {
            let mut buf = vec![0u16; 32768];
            if SHGetPathFromIDListW(pidl, buf.as_mut_ptr()) != 0 {
                let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
                if len > 0 {
                    out = Some(PathBuf::from(OsString::from_wide(&buf[..len])));
                }
            }
            CoTaskMemFree(pidl);
        }
        if !root.is_null() {
            CoTaskMemFree(root);
        }
        if need_uninit {
            CoUninitialize();
        }
        out
    }
}

#[cfg(not(windows))]
pub fn pick_folder(_initial: Option<&std::path::Path>, _title: &str) -> Option<PathBuf> {
    None
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn now_hm() -> String {
    let s = now_secs() + 8 * 3600; // 本地时区（中国标准时间）
    format!("{:02}:{:02}:{:02}", (s / 3600) % 24, (s / 60) % 60, s % 60)
}

pub fn now_full() -> String {
    let s = now_secs() + 8 * 3600;
    let (y, m, d) = civil_from_days((s / 86400) as i64);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        y,
        m,
        d,
        (s / 3600) % 24,
        (s / 60) % 60,
        s % 60
    )
}

pub fn stamp() -> String {
    let s = now_secs() + 8 * 3600;
    let (y, m, d) = civil_from_days((s / 86400) as i64);
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        y,
        m,
        d,
        (s / 3600) % 24,
        (s / 60) % 60,
        s % 60
    )
}

/// N 天前的 UTC 日期（YYYY-MM-DD），用于 GitHub 搜索的 `pushed:>=` / `created:<` 过滤（排行榜榜单口径）
pub fn date_days_ago(days: u64) -> String {
    let day = (now_secs() / 86400).saturating_sub(days) as i64;
    let (y, m, d) = civil_from_days(day);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

/// Howard Hinnant 的 civil_from_days 算法
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn fmt_bytes(n: u64) -> String {
    const KB: f64 = 1024.0;
    let v = n as f64;
    if v < KB {
        format!("{} B", n)
    } else if v < KB * KB {
        format!("{:.1} KB", v / KB)
    } else if v < KB * KB * KB {
        format!("{:.1} MB", v / KB / KB)
    } else {
        format!("{:.2} GB", v / KB / KB / KB)
    }
}

pub fn fmt_speed(bps: f64) -> String {
    if bps <= 0.0 {
        "0 KB/s".into()
    } else if bps < 1024.0 * 1024.0 {
        format!("{:.0} KB/s", bps / 1024.0)
    } else {
        format!("{:.1} MB/s", bps / 1024.0 / 1024.0)
    }
}

/// 去掉 ANSI 转义序列（winget 输出里可能有）
pub fn strip_ansi(s: &str) -> String {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").unwrap());
    re.replace_all(s, "").to_string()
}

pub fn open_url(url: &str) -> bool {
    if url.is_empty() {
        return false;
    }
    open::that(url).is_ok()
}

pub fn norm_dir(p: &str) -> String {
    let mut s = p.trim().trim_matches('"').replace('/', "\\");
    while s.ends_with('\\') && s.len() > 3 {
        s.pop();
    }
    s.to_lowercase()
}