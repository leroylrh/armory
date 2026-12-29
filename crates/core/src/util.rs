use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 移动端（Android）启动时注入的应用私有数据目录；桌面端不设置，沿用 %APPDATA%\SoftwareHub
static APPDATA_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();
/// 移动端（Android）注入的默认下载目录（应用专属外部目录，无需存储权限）；桌面端不设置
static DEFAULT_DOWNLOADS_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// 覆盖应用数据目录（Android：应用私有 files 目录；桌面端不调用）
pub fn set_appdata_dir(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let _ = APPDATA_OVERRIDE.set(dir);
}

/// 覆盖默认下载目录（Android：应用专属外部目录；桌面端不调用）
pub fn set_default_downloads_dir(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let _ = DEFAULT_DOWNLOADS_OVERRIDE.set(dir);
}

pub fn appdata_dir() -> PathBuf {
    if let Some(d) = APPDATA_OVERRIDE.get() {
        let _ = std::fs::create_dir_all(d);
        return d.clone();
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let d = base.join("SoftwareHub");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// 开机自启：写入 HKCU\...\Run，并兼容清理安装向导创建的用户启动目录快捷方式
const AUTOSTART_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const AUTOSTART_VALUE: &str = "Armory";

fn startup_shortcuts() -> Vec<PathBuf> {
    let Some(base) = std::env::var_os("APPDATA") else {
        return Vec::new();
    };
    let dir = PathBuf::from(base)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("Startup");
    vec![dir.join("藏器.lnk"), dir.join("Armory.lnk")]
}

fn remove_startup_shortcuts() {
    for p in startup_shortcuts() {
        if p.exists() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// 当前系统是否已启用藏器的开机自启（注册表 Run 项或启动文件夹快捷方式）
#[cfg(windows)]
pub fn autostart_enabled() -> bool {
    let run_ok = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(AUTOSTART_RUN_KEY)
        .ok()
        .and_then(|k| k.get_value::<String, _>(AUTOSTART_VALUE).ok())
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);
    run_ok || startup_shortcuts().iter().any(|p| p.exists())
}

/// 开启 / 关闭开机自启。开启时以 `"<当前 exe>" --autostart` 写入用户级 Run 项（无需管理员权限）。
#[cfg(windows)]
pub fn set_autostart(on: bool) -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if on {
        let exe = std::env::current_exe().map_err(|e| format!("无法获取程序路径：{}", e))?;
        let cmd = format!("\"{}\" --autostart", exe.display());
        let (run, _) = hkcu
            .create_subkey(AUTOSTART_RUN_KEY)
            .map_err(|e| format!("无法写入注册表：{}", e))?;
        run.set_value(AUTOSTART_VALUE, &cmd)
            .map_err(|e| format!("无法写入注册表：{}", e))?;
        // 安装向导勾选过开机自启时会在启动目录留快捷方式，统一由 Run 项托管，避免重复启动
        remove_startup_shortcuts();
    } else {
        if let Ok(run) = hkcu.open_subkey_with_flags(AUTOSTART_RUN_KEY, KEY_SET_VALUE) {
            match run.delete_value(AUTOSTART_VALUE) {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("无法删除注册表项：{}", e)),
            }
        }
        remove_startup_shortcuts();
    }
    Ok(())
}

/// 非 Windows 平台无注册表开机自启（Android 由系统管理）
#[cfg(not(windows))]
pub fn autostart_enabled() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_autostart(_on: bool) -> Result<(), String> {
    Ok(())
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

/// 默认下载目录：%USERPROFILE%\Downloads（不存在时退回用户目录）；Android 端为启动时注入的应用专属目录
pub fn default_downloads_dir() -> PathBuf {
    if let Some(d) = DEFAULT_DOWNLOADS_OVERRIDE.get() {
        let _ = std::fs::create_dir_all(d);
        return d.clone();
    }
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

/// 打开 Windows 现代「选择文件夹」对话框（资源管理器风格，左侧含桌面 / 此电脑 / 各磁盘 / 下载 / 网络等全部位置）；
/// `initial` 仅作为打开时的起始目录，不会限制可浏览范围；取消返回 None
#[cfg(windows)]
pub fn pick_folder(initial: Option<&std::path::Path>, title: &str) -> Option<PathBuf> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        // S_OK / S_FALSE 需要配对 CoUninitialize；RPC_E_CHANGED_MODE（已由其它模式初始化）则不需要
        let need_uninit = hr.is_ok();
        let out = pick_folder_com(initial, title);
        if need_uninit {
            CoUninitialize();
        }
        out
    }
}

#[cfg(windows)]
unsafe fn pick_folder_com(initial: Option<&std::path::Path>, title: &str) -> Option<PathBuf> {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, IBindCtx, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FORCEFILESYSTEM,
        FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    // 现代文件夹选择框（IFileOpenDialog + FOS_PICKFOLDERS）：
    // 左侧导航栏可自由切到「此电脑 / 各磁盘 / 桌面 / 下载 / 网络」等，不再像 SHBrowseForFolder 那样被锁在起点目录的子树里
    let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
    if let Ok(opts) = dialog.GetOptions() {
        let _ = dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR);
    }
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
    if let Some(dir) = initial {
        // 起始目录只影响初次打开的位置；解析失败（目录不存在等）时退回系统默认位置，不阻止选择其它磁盘
        if dir.exists() {
            let w: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            if let Ok(item) =
                SHCreateItemFromParsingName::<PCWSTR, Option<&IBindCtx>, IShellItem>(PCWSTR(w.as_ptr()), None)
            {
                let _ = dialog.SetFolder(&item);
            }
        }
    }
    // 「确定」返回 Ok；取消返回 HRESULT_FROM_WIN32(ERROR_CANCELLED)
    dialog.Show(GetForegroundWindow()).ok()?;
    let item = dialog.GetResult().ok()?;
    let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let wide = name.as_wide();
    let out = if wide.is_empty() {
        None
    } else {
        Some(PathBuf::from(OsString::from_wide(wide)))
    };
    CoTaskMemFree(Some(name.0 as *const c_void));
    out
}

#[cfg(not(windows))]
pub fn pick_folder(_initial: Option<&std::path::Path>, _title: &str) -> Option<PathBuf> {
    None
}

/// 打开 Windows 现代「选择文件」对话框（导入同步备份等）；取消返回 None
#[cfg(windows)]
pub fn pick_file(initial: Option<&std::path::Path>, title: &str) -> Option<PathBuf> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let need_uninit = hr.is_ok();
        let out = pick_file_com(initial, title);
        if need_uninit {
            CoUninitialize();
        }
        out
    }
}

#[cfg(windows)]
unsafe fn pick_file_com(initial: Option<&std::path::Path>, title: &str) -> Option<PathBuf> {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, IBindCtx, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
        FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, SIGDN_FILESYSPATH,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
    if let Ok(opts) = dialog.GetOptions() {
        let _ = dialog.SetOptions(opts | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR);
    }
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
    if let Some(dir) = initial {
        if dir.exists() {
            let w: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            if let Ok(item) =
                SHCreateItemFromParsingName::<PCWSTR, Option<&IBindCtx>, IShellItem>(PCWSTR(w.as_ptr()), None)
            {
                let _ = dialog.SetFolder(&item);
            }
        }
    }
    dialog.Show(GetForegroundWindow()).ok()?;
    let item = dialog.GetResult().ok()?;
    let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let wide = name.as_wide();
    let out = if wide.is_empty() {
        None
    } else {
        Some(PathBuf::from(OsString::from_wide(wide)))
    };
    CoTaskMemFree(Some(name.0 as *const c_void));
    out
}

#[cfg(not(windows))]
pub fn pick_file(_initial: Option<&std::path::Path>, _title: &str) -> Option<PathBuf> {
    None
}

/// 打开 Windows 现代「选择文件」对话框（支持多选，网盘上传用）；取消返回空列表
#[cfg(windows)]
pub fn pick_files(initial: Option<&std::path::Path>, title: &str) -> Vec<PathBuf> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let need_uninit = hr.is_ok();
        let out = pick_files_com(initial, title);
        if need_uninit {
            CoUninitialize();
        }
        out
    }
}

#[cfg(windows)]
unsafe fn pick_files_com(initial: Option<&std::path::Path>, title: &str) -> Vec<PathBuf> {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, IBindCtx, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, IShellItemArray, SHCreateItemFromParsingName, FOS_ALLOWMULTISELECT,
        FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, SIGDN_FILESYSPATH,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let mut out: Vec<PathBuf> = Vec::new();
    let Ok(dialog) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else {
        return out;
    };
    if let Ok(opts) = dialog.GetOptions() {
        let _ = dialog.SetOptions(
            opts | FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR,
        );
    }
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
    if let Some(dir) = initial {
        if dir.exists() {
            let w: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            if let Ok(item) =
                SHCreateItemFromParsingName::<PCWSTR, Option<&IBindCtx>, IShellItem>(PCWSTR(w.as_ptr()), None)
            {
                let _ = dialog.SetFolder(&item);
            }
        }
    }
    if dialog.Show(GetForegroundWindow()).is_err() {
        return out;
    }
    let Ok(arr) = dialog.GetResults() else {
        return out;
    };
    let arr: IShellItemArray = arr;
    let n = arr.GetCount().unwrap_or(0);
    for i in 0..n {
        if let Ok(item) = arr.GetItemAt(i) {
            if let Ok(name) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                let wide = name.as_wide();
                if !wide.is_empty() {
                    out.push(PathBuf::from(OsString::from_wide(wide)));
                }
                CoTaskMemFree(Some(name.0 as *const c_void));
            }
        }
    }
    out
}

#[cfg(not(windows))]
pub fn pick_files(_initial: Option<&std::path::Path>, _title: &str) -> Vec<PathBuf> {
    Vec::new()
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

/// 把卸载命令拆成「可执行文件」与「参数」两部分：
/// - `"C:\Program Files\App\unins000.exe" /S` → (`C:\Program Files\App\unins000.exe`, `/S`)
/// - `MsiExec.exe /I{GUID}` / `C:\Windows\System32\msiexec.exe /I{GUID}` → 直接按空格分隔
fn split_uninstall_cmd(cmd: &str) -> (String, String) {
    let t = cmd.trim();
    if let Some(rest) = t.strip_prefix('"') {
        if let Some(i) = rest.find('"') {
            return (rest[..i].to_string(), rest[i + 1..].trim().to_string());
        }
    }
    for key in [" /", " -", "\t/", "\t-"] {
        if let Some(i) = t.find(key) {
            let (a, b) = t.split_at(i);
            let a = a.trim();
            // 路径带空格但没加引号时，`Path::exists()` 能验证前半段确实是完整路径
            if std::path::Path::new(a).exists() || !a.contains(' ') {
                return (a.to_string(), b.trim().to_string());
            }
        }
    }
    if std::path::Path::new(t).exists() {
        return (t.to_string(), String::new());
    }
    let low = t.to_ascii_lowercase();
    if let Some(i) = low.find(".exe") {
        let cut = i + 4;
        if t[cut..].chars().next().map_or(false, |c| c.is_whitespace()) {
            return (t[..cut].to_string(), t[cut..].trim().to_string());
        }
    }
    (t.to_string(), String::new())
}

/// 把卸载交给 Windows 系统：用 ShellExecuteExW（runas）调起注册表 UninstallString / 安装目录里的卸载程序，
/// 由系统外壳负责 UAC 提权与卸载向导；本应用不经过 winget / cmd 任务队列执行卸载。
/// 卸载程序退出后（若提供了 rescan 标志）置位触发重新扫描，让已卸载的条目自动消失。
#[cfg(windows)]
pub fn hand_to_system_uninstall(
    cmd: &str,
    rescan: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }
    #[repr(C)]
    struct ShellExecuteInfoW {
        cb_size: u32,
        f_mask: u32,
        hwnd: *mut core::ffi::c_void,
        lp_verb: *const u16,
        lp_file: *const u16,
        lp_parameters: *const u16,
        lp_directory: *const u16,
        n_show: i32,
        h_inst_app: isize,
        lp_id_list: *mut core::ffi::c_void,
        lp_class: *const u16,
        hkey_class: isize,
        dw_hot_key: u32,
        h_icon_or_monitor: isize,
        h_process: isize,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteExW(info: *mut ShellExecuteInfoW) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn WaitForSingleObject(h: isize, ms: u32) -> u32;
        fn CloseHandle(h: isize) -> i32;
    }
    let (file, params) = split_uninstall_cmd(cmd);
    if file.is_empty() {
        return Err("卸载命令为空".into());
    }
    let verb = wide("runas");
    let file_w = wide(&file);
    let params_w = wide(&params);
    let mut info = ShellExecuteInfoW {
        cb_size: std::mem::size_of::<ShellExecuteInfoW>() as u32,
        f_mask: 0x0000_0040, // SEE_MASK_NOCLOSEPROCESS：拿到卸载进程句柄用于退出后重扫
        hwnd: std::ptr::null_mut(),
        lp_verb: verb.as_ptr(),
        lp_file: file_w.as_ptr(),
        lp_parameters: if params.is_empty() { std::ptr::null() } else { params_w.as_ptr() },
        lp_directory: std::ptr::null(),
        n_show: 1, // SW_SHOWNORMAL
        h_inst_app: 0,
        lp_id_list: std::ptr::null_mut(),
        lp_class: std::ptr::null(),
        hkey_class: 0,
        dw_hot_key: 0,
        h_icon_or_monitor: 0,
        h_process: 0,
    };
    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok == 0 {
        return Err(format!("无法调起系统卸载程序（{}）", std::io::Error::last_os_error()));
    }
    let h = info.h_process;
    if h != 0 {
        if let Some(flag) = rescan {
            std::thread::spawn(move || {
                unsafe {
                    WaitForSingleObject(h, 0xFFFF_FFFF);
                    CloseHandle(h);
                }
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
            });
        } else {
            unsafe {
                CloseHandle(h);
            }
        }
    }
    Ok(())
}

/// 没有可用的系统卸载入口时：打开 Windows 的「安装的应用 / 应用和功能」页面，由用户在系统里卸载
#[cfg(windows)]
pub fn open_system_apps_page() -> bool {
    open_url("ms-settings:appsfeatures") || open_url("appwiz.cpl")
}

/// 打开下载目录（不存在时先创建）：任务日志的「打开下载目录」按钮用
pub fn open_download_dir() -> Result<PathBuf, String> {
    let dir = download_root();
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建下载目录：{}", e))?;
    open::that(&dir).map_err(|e| format!("无法打开下载目录：{}", e))?;
    Ok(dir)
}

/// 在资源管理器中定位文件（打开所在目录并选中该文件）；文件不存在时退回打开其所在目录
pub fn reveal_in_explorer(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if path.is_file() {
            // raw_arg 原样拼命令行，路径带空格 / 中文也能被 explorer 正确解析
            let mut cmd = std::process::Command::new("explorer");
            cmd.raw_arg(format!("/select,\"{}\"", path.display()));
            if cmd.spawn().is_ok() {
                return true;
            }
        }
    }
    let dir = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent().map(|p| p.to_path_buf()).unwrap_or_default()
    };
    if dir.as_os_str().is_empty() || !dir.exists() {
        return false;
    }
    open::that(&dir).is_ok()
}

pub fn norm_dir(p: &str) -> String {
    let mut s = p.trim().trim_matches('"').replace('/', "\\");
    while s.ends_with('\\') && s.len() > 3 {
        s.pop();
    }
    s.to_lowercase()
}

/// 展开路径里的 `~` 与 `%VAR%`（用于设置里的下载目录）
pub fn expand_vars(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s == "~" || s.starts_with("~/") || s.starts_with("~\\") {
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let rest = s[1..].trim_start_matches(['/', '\\']);
            s = if rest.is_empty() {
                home.to_string_lossy().to_string()
            } else {
                PathBuf::from(home).join(rest).to_string_lossy().to_string()
            };
        }
    }
    if s.contains('%') {
        let mut out = String::new();
        let mut rest = s.as_str();
        while let Some(a) = rest.find('%') {
            out.push_str(&rest[..a]);
            let after = &rest[a + 1..];
            if let Some(b) = after.find('%') {
                let name = &after[..b];
                if !name.is_empty() {
                    if let Some(v) = std::env::var_os(name) {
                        out.push_str(&v.to_string_lossy());
                        rest = &after[b + 1..];
                        continue;
                    }
                }
            }
            out.push('%');
            rest = after;
        }
        out.push_str(rest);
        s = out;
    }
    s
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn SetThreadExecutionState(flags: u32) -> u32;
}

/// 下载期间阻止系统自动休眠（ES_CONTINUOUS | ES_SYSTEM_REQUIRED）
pub fn set_keep_awake(on: bool) {
    #[cfg(windows)]
    unsafe {
        const ES_CONTINUOUS: u32 = 0x8000_0000;
        const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
        let flags = if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS };
        let _ = SetThreadExecutionState(flags);
    }
    #[cfg(not(windows))]
    {
        let _ = on;
    }
}

/// 长路径的安全展示（避免文件名过长撑破卡片）
pub fn short_path(p: &std::path::Path, max: usize) -> String {
    let s = p.display().to_string();
    if s.chars().count() <= max {
        s
    } else {
        let skip = s.chars().count().saturating_sub(max - 1);
        format!("…{}", s.chars().skip(skip).collect::<String>())
    }
}