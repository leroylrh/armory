//! Windows 原生小工具（不引入额外 crate）：
//! - 读取剪贴板文本（启动 / 后台时识别网盘、GitHub 链接）
//! - 选择文件夹（设置下载保存目录）

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    type HANDLE = isize;

    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(hwnd: isize) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(format: u32) -> HANDLE;
        fn IsClipboardFormatAvailable(format: u32) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalLock(hmem: HANDLE) -> *mut c_void;
        fn GlobalUnlock(hmem: HANDLE) -> i32;
        fn GlobalSize(hmem: HANDLE) -> usize;
    }

    pub fn read_text() -> String {
        const CF_UNICODETEXT: u32 = 13;
        unsafe {
            if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
                return String::new();
            }
            if OpenClipboard(0) == 0 {
                return String::new();
            }
            let mut out = String::new();
            let h = GetClipboardData(CF_UNICODETEXT);
            if h != 0 {
                let p = GlobalLock(h) as *const u16;
                if !p.is_null() {
                    let size = GlobalSize(h) / 2;
                    let mut len = 0usize;
                    while len < size {
                        if *p.add(len) == 0 {
                            break;
                        }
                        len += 1;
                    }
                    let slice = std::slice::from_raw_parts(p, len);
                    out = String::from_utf16_lossy(slice);
                    GlobalUnlock(h);
                }
            }
            CloseClipboard();
            out
        }
    }
}

/// 读取剪贴板文本；非 Windows 或剪贴板不可用/非文本时返回空串
pub fn read_text() -> String {
    #[cfg(windows)]
    {
        win::read_text()
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

#[cfg(windows)]
mod folder {
    use std::ffi::c_void;

    #[repr(C)]
    struct BrowseInfoW {
        hwnd_owner: isize,
        pidl_root: *const c_void,
        psz_display_name: *mut u16,
        lpsz_title: *const u16,
        ul_flags: u32,
        lpfn: Option<unsafe extern "system" fn(isize, u32, isize, isize) -> i32>,
        l_param: isize,
        i_image: i32,
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHBrowseForFolderW(pbi: *mut BrowseInfoW) -> *mut c_void;
        fn SHGetPathFromIDListW(pidl: *const c_void, path: *mut u16) -> i32;
    }

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, co_init: u32) -> i32;
        fn CoTaskMemFree(pv: *mut c_void);
    }

    pub fn pick_folder(title: &str) -> Option<String> {
        const BIF_RETURNONLYFSDIRS: u32 = 0x0001;
        const BIF_EDITBOX: u32 = 0x0010;
        const BIF_NEWDIALOGSTYLE: u32 = 0x0040;
        const COINIT_APARTMENTTHREADED: u32 = 0x2;
        unsafe {
            // 失败（例如已是多线程套间）时不影响后续对话框调用
            let _ = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
            let wide_title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
            let mut display = [0u16; 260];
            let mut bi = BrowseInfoW {
                hwnd_owner: 0,
                pidl_root: std::ptr::null(),
                psz_display_name: display.as_mut_ptr(),
                lpsz_title: wide_title.as_ptr(),
                ul_flags: BIF_RETURNONLYFSDIRS | BIF_EDITBOX | BIF_NEWDIALOGSTYLE,
                lpfn: None,
                l_param: 0,
                i_image: 0,
            };
            let pidl = SHBrowseForFolderW(&mut bi as *mut BrowseInfoW);
            if pidl.is_null() {
                return None;
            }
            let mut buf = [0u16; 260];
            let ok = SHGetPathFromIDListW(pidl, buf.as_mut_ptr());
            CoTaskMemFree(pidl);
            if ok == 0 {
                return None;
            }
            let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
            if len == 0 {
                return None;
            }
            Some(String::from_utf16_lossy(&buf[..len]))
        }
    }
}

/// 弹出系统文件夹选择框；取消时返回 None
pub fn pick_folder(title: &str) -> Option<String> {
    #[cfg(windows)]
    {
        folder::pick_folder(title)
    }
    #[cfg(not(windows))]
    {
        let _ = title;
        None
    }
}
