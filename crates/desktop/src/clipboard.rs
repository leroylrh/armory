//! Windows 原生小工具（不引入额外 crate）：
//! - 读取剪贴板文本（后台识别网盘、GitHub 链接）
//! - 剪贴板分享链接提示浮窗（移植 YunX-Desktop 的 ClipboardLinkPopup：主窗口不在前台时，
//!   复制到网盘 / GitHub 分享链接会在屏幕右下角弹出不抢焦点的置顶小窗，10 秒自动消失，
//!   可点「忽略」或「打开」——打开后还原主窗口并自动填入解析页开始解析）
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
        fn GetClipboardSequenceNumber() -> u32;
    }

    pub fn sequence_number() -> u32 {
        unsafe { GetClipboardSequenceNumber() }
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalLock(hmem: HANDLE) -> *mut c_void;
        fn GlobalUnlock(hmem: HANDLE) -> i32;
        fn GlobalSize(hmem: HANDLE) -> usize;
        fn GetAsyncKeyState(vk: i32) -> i16;
    }

    /// Ctrl+V 是否正被按住（egui-winit 会把 Ctrl+V 吞成 Event::Paste 且仅在剪贴板含文本时才发事件，
    /// 纯文件剪贴板时拿不到 Key::V，因此直接查系统按键状态）
    pub fn paste_shortcut_down() -> bool {
        unsafe {
            let down = |vk: i32| (GetAsyncKeyState(vk) as u16 & 0x8000) != 0;
            down(0x11) && down(0x56) && !down(0x12) // Ctrl + V，排除 Alt
        }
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

/// Windows 剪贴板序列号：每次剪贴板内容被写入都会递增（含重复复制同一段文本），无需打开剪贴板即可读取
pub fn sequence_number() -> u32 {
    #[cfg(windows)]
    {
        win::sequence_number()
    }
    #[cfg(not(windows))]
    {
        0
    }
}

struct ClipSeqTrack {
    base_seq: u32,
    last_seq: u32,
    changed_at: std::time::Instant,
}

static SEQ_TRACK: std::sync::OnceLock<std::sync::Arc<Mutex<ClipSeqTrack>>> = std::sync::OnceLock::new();

/// 启动独立的剪贴板序列号追踪线程：每 500ms 记录一次真实复制发生时刻（Instant），
/// 不依赖 egui 界面重绘——窗口最小化、停在其他页签或主窗口空闲时，复制时间依然准确。
fn ensure_seq_tracker() -> std::sync::Arc<Mutex<ClipSeqTrack>> {
    SEQ_TRACK
        .get_or_init(|| {
            let init_seq = sequence_number();
            let shared = std::sync::Arc::new(Mutex::new(ClipSeqTrack {
                base_seq: init_seq,
                last_seq: init_seq,
                changed_at: std::time::Instant::now(),
            }));
            let t = shared.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_millis(500));
                let seq = sequence_number();
                if let Ok(mut st) = t.lock() {
                    if seq != st.last_seq {
                        st.last_seq = seq;
                        st.changed_at = std::time::Instant::now();
                    }
                }
            });
            shared
        })
        .clone()
}

/// 仅返回「本进程启动后新复制且距今不超过 max_age_ms」的剪贴板文本；启动前已有的旧剪贴板一律视为不新鲜
pub fn fresh_clipboard_text(max_age_ms: u64) -> String {
    let shared = ensure_seq_tracker();
    let seq_now = sequence_number();
    let Ok(st) = shared.lock() else {
        return String::new();
    };
    if st.last_seq != st.base_seq
        && st.last_seq == seq_now
        && st.changed_at.elapsed() <= std::time::Duration::from_millis(max_age_ms)
    {
        drop(st);
        read_text()
    } else {
        String::new()
    }
}

/// Ctrl+V 是否正被按住（仅 Windows；其他平台返回 false）
pub fn paste_shortcut_down() -> bool {
    #[cfg(windows)]
    {
        win::paste_shortcut_down()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 读取剪贴板里的本地文件列表（资源管理器中 Ctrl+C 复制的文件 / 文件夹，CF_HDROP）
#[cfg(windows)]
mod files {
    type HANDLE = isize;

    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(hwnd: isize) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(format: u32) -> HANDLE;
        fn IsClipboardFormatAvailable(format: u32) -> i32;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn DragQueryFileW(hdrop: HANDLE, ifile: u32, lpsz_file: *mut u16, cch: u32) -> u32;
    }

    pub fn read_files() -> Vec<std::path::PathBuf> {
        const CF_HDROP: u32 = 15;
        let mut out = Vec::new();
        unsafe {
            if IsClipboardFormatAvailable(CF_HDROP) == 0 {
                return out;
            }
            if OpenClipboard(0) == 0 {
                return out;
            }
            let h = GetClipboardData(CF_HDROP);
            if h != 0 {
                let count = DragQueryFileW(h, u32::MAX, std::ptr::null_mut(), 0);
                for i in 0..count {
                    let len = DragQueryFileW(h, i, std::ptr::null_mut(), 0) as usize;
                    if len == 0 {
                        continue;
                    }
                    let mut buf = vec![0u16; len + 1];
                    let got = DragQueryFileW(h, i, buf.as_mut_ptr(), buf.len() as u32) as usize;
                    if got > 0 {
                        out.push(std::path::PathBuf::from(String::from_utf16_lossy(&buf[..got])));
                    }
                }
            }
            CloseClipboard();
        }
        out
    }
}

/// 读取剪贴板里的本地文件列表（资源管理器 Ctrl+C 复制的文件 / 文件夹）；没有时返回空列表
pub fn read_files() -> Vec<std::path::PathBuf> {
    #[cfg(windows)]
    {
        files::read_files()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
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

// ----------------------------------------------------------------------------
// 剪贴板分享链接提示浮窗（对照 YunX-Desktop 的 ClipboardLinkPopup）
// ----------------------------------------------------------------------------
#[cfg(windows)]
mod detect_popup {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};

    type HWND = isize;
    type HINSTANCE = isize;
    type HDC = isize;
    type HFONT = isize;
    type HBRUSH = isize;
    type HPEN = isize;
    type HCURSOR = isize;
    type HICON = isize;
    type HRGN = isize;

    const WS_POPUP: u32 = 0x8000_0000;
    const WS_EX_TOPMOST: u32 = 0x0000_0008;
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
    const CS_HREDRAW: u32 = 0x0001;
    const CS_VREDRAW: u32 = 0x0002;

    const WM_DESTROY: u32 = 0x0002;
    const WM_PAINT: u32 = 0x000F;
    const WM_ERASEBKGND: u32 = 0x0014;
    const WM_SETCURSOR: u32 = 0x0020;
    const WM_TIMER: u32 = 0x0113;
    const WM_MOUSEMOVE: u32 = 0x0200;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_MOUSELEAVE: u32 = 0x02A3;

    const SW_SHOWNOACTIVATE: i32 = 4;
    const SPI_GETWORKAREA: u32 = 0x0030;
    const TIMER_DISMISS: usize = 1;
    const IDC_HAND: usize = 32649;
    const TME_LEAVE: u32 = 0x0000_0002;
    const DT_CENTER: u32 = 0x0000_0001;
    const DT_VCENTER: u32 = 0x0000_0004;
    const DT_SINGLELINE: u32 = 0x0000_0020;
    const DT_NOPREFIX: u32 = 0x0000_0800;
    const DT_END_ELLIPSIS: u32 = 0x0000_8000;
    const SRCCOPY: u32 = 0x00CC_0020;
    const DEFAULT_CHARSET: u32 = 1;
    const CLEARTYPE_QUALITY: u32 = 5;

    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    struct PaintStruct {
        hdc: HDC,
        f_erase: i32,
        rc_paint: Rect,
        f_restore: i32,
        f_inc_update: i32,
        rgb_reserved: [u8; 32],
    }
    #[repr(C)]
    struct Msg {
        hwnd: HWND,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt_x: i32,
        pt_y: i32,
        l_private: u32,
    }
    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: Option<unsafe extern "system" fn(HWND, u32, usize, isize) -> isize>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: HINSTANCE,
        h_icon: HICON,
        h_cursor: HCURSOR,
        hbr_background: HBRUSH,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: HICON,
    }
    #[repr(C)]
    struct TrackMouseEvent {
        cb_size: u32,
        flags: u32,
        hwnd: HWND,
        hover_time: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassExW(wc: *const WndClassExW) -> u16;
        fn UnregisterClassW(name: *const u16, inst: HINSTANCE) -> i32;
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: HWND,
            menu: isize,
            inst: HINSTANCE,
            param: *mut c_void,
        ) -> HWND;
        fn DefWindowProcW(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize;
        fn ShowWindow(hwnd: HWND, cmd: i32) -> i32;
        fn UpdateWindow(hwnd: HWND) -> i32;
        fn DestroyWindow(hwnd: HWND) -> i32;
        fn PostQuitMessage(code: i32);
        fn GetMessageW(msg: *mut Msg, hwnd: HWND, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn SetTimer(
            hwnd: HWND,
            id: usize,
            ms: u32,
            proc: Option<unsafe extern "system" fn(HWND, u32, usize, u32)>,
        ) -> usize;
        fn InvalidateRect(hwnd: HWND, rect: *const Rect, erase: i32) -> i32;
        fn BeginPaint(hwnd: HWND, ps: *mut PaintStruct) -> HDC;
        fn EndPaint(hwnd: HWND, ps: *const PaintStruct) -> i32;
        fn GetClientRect(hwnd: HWND, rect: *mut Rect) -> i32;
        fn DrawTextW(hdc: HDC, text: *const u16, len: i32, rect: *mut Rect, fmt: u32) -> i32;
        fn SystemParametersInfoW(action: u32, param: u32, pv: *mut c_void, winini: u32) -> i32;
        fn LoadCursorW(inst: HINSTANCE, name: *const u16) -> HCURSOR;
        fn SetCursor(cur: HCURSOR) -> HCURSOR;
        fn GetCursorPos(pt: *mut Point) -> i32;
        fn ScreenToClient(hwnd: HWND, pt: *mut Point) -> i32;
        fn TrackMouseEvent(tme: *mut TrackMouseEvent) -> i32;
        fn SetWindowRgn(hwnd: HWND, rgn: HRGN, redraw: i32) -> i32;
        fn GetDpiForSystem() -> u32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateSolidBrush(color: u32) -> HBRUSH;
        fn CreatePen(style: i32, width: i32, color: u32) -> HPEN;
        fn SelectObject(hdc: HDC, obj: isize) -> isize;
        fn DeleteObject(obj: isize) -> i32;
        fn CreateFontW(
            height: i32,
            width: i32,
            escapement: i32,
            orientation: i32,
            weight: i32,
            italic: u32,
            underline: u32,
            strikeout: u32,
            charset: u32,
            out_precision: u32,
            clip_precision: u32,
            quality: u32,
            pitch_and_family: u32,
            face: *const u16,
        ) -> HFONT;
        fn SetBkMode(hdc: HDC, mode: i32) -> i32;
        fn SetTextColor(hdc: HDC, color: u32) -> u32;
        fn RoundRect(hdc: HDC, l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> i32;
        fn CreateRoundRectRgn(l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> HRGN;
        fn CreateCompatibleDC(hdc: HDC) -> HDC;
        fn CreateCompatibleBitmap(hdc: HDC, w: i32, h: i32) -> HBRUSH;
        fn DeleteDC(hdc: HDC) -> i32;
        fn BitBlt(hdc_dst: HDC, x: i32, y: i32, w: i32, h: i32, hdc_src: HDC, x1: i32, y1: i32, rop: u32) -> i32;
    }

    // 逻辑布局（96 DPI）：宽 392 × 高 104，右下角距工作区边缘 20
    const LOGICAL_W: f32 = 392.0;
    const LOGICAL_H: f32 = 104.0;
    const MARGIN: f32 = 20.0;

    struct PopupState {
        title: String,
        subtitle: String,
        badge: String,
        text: String,
        dark: bool,
        hover: u8, // 0 无 / 1 忽略 / 2 打开
        tracking: bool,
        scale: f32,
    }

    thread_local! {
        static STATE: RefCell<Option<PopupState>> = const { RefCell::new(None) };
    }

    static ACTIVE: AtomicBool = AtomicBool::new(false);
    static OPEN_REQ: AtomicBool = AtomicBool::new(false);
    static OPEN_TEXT: Mutex<String> = Mutex::new(String::new());
    static CTX: OnceLock<eframe::egui::Context> = OnceLock::new();

    pub fn init(ctx: eframe::egui::Context) {
        let _ = CTX.set(ctx);
    }

    pub fn active() -> bool {
        ACTIVE.load(Ordering::Acquire)
    }

    pub fn take_open() -> Option<String> {
        if OPEN_REQ.swap(false, Ordering::AcqRel) {
            let t = OPEN_TEXT.lock().ok().map(|g| g.clone()).unwrap_or_default();
            if !t.is_empty() {
                return Some(t);
            }
        }
        None
    }

    pub fn show(title: String, subtitle: String, badge: String, text: String, dark: bool) {
        if ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            // 已有提示浮窗，保持与 YunX 一致：不叠加，只保留当前这一个
            return;
        }
        std::thread::spawn(move || {
            struct Guard;
            impl Drop for Guard {
                fn drop(&mut self) {
                    ACTIVE.store(false, Ordering::Release);
                }
            }
            let _guard = Guard;
            run_popup(title, subtitle, badge, text, dark);
        });
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn cr(r: u8, g: u8, b: u8) -> u32 {
        (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
    }

    fn lp_xy(lparam: isize) -> (i32, i32) {
        let x = (lparam & 0xFFFF) as i16 as i32;
        let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
        (x, y)
    }

    struct Colors {
        bg: u32,
        border: u32,
        text: u32,
        muted: u32,
        accent: u32,
        accent_hover: u32,
        accent_text: u32,
        soft: u32,
        soft_hover: u32,
        soft_border: u32,
        badge_bg: u32,
        badge_fg: u32,
    }

    fn palette(dark: bool) -> Colors {
        if dark {
            Colors {
                bg: cr(23, 23, 22),
                border: cr(44, 44, 41),
                text: cr(245, 245, 242),
                muted: cr(142, 142, 135),
                accent: cr(245, 245, 242),
                accent_hover: cr(255, 255, 255),
                accent_text: cr(20, 20, 19),
                soft: cr(34, 34, 32),
                soft_hover: cr(44, 44, 41),
                soft_border: cr(69, 69, 64),
                badge_bg: cr(251, 191, 36),
                badge_fg: cr(20, 20, 19),
            }
        } else {
            Colors {
                bg: cr(255, 255, 255),
                border: cr(228, 228, 224),
                text: cr(20, 20, 19),
                muted: cr(110, 110, 104),
                accent: cr(23, 23, 23),
                accent_hover: cr(51, 51, 48),
                accent_text: cr(255, 255, 255),
                soft: cr(242, 242, 239),
                soft_hover: cr(231, 231, 227),
                soft_border: cr(228, 228, 224),
                badge_bg: cr(23, 23, 23),
                badge_fg: cr(255, 255, 255),
            }
        }
    }

    /// 返回「忽略」「打开」两个按钮在客户区坐标下的矩形
    unsafe fn button_rects(hwnd: HWND, scale: f32) -> ((i32, i32, i32, i32), (i32, i32, i32, i32)) {
        let mut rc = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        GetClientRect(hwnd, &mut rc);
        let w = rc.right;
        let h = rc.bottom;
        let pad = (16.0 * scale).round() as i32;
        let gap = (8.0 * scale).round() as i32;
        let open_w = (68.0 * scale).round() as i32;
        let ignore_w = (64.0 * scale).round() as i32;
        let btn_h = (28.0 * scale).round() as i32;
        let y1 = h - pad - btn_h;
        let open_r = w - pad;
        let open = (open_r - open_w, y1, open_r, y1 + btn_h);
        let ignore_r = open.0 - gap;
        let ignore = (ignore_r - ignore_w, y1, ignore_r, y1 + btn_h);
        (ignore, open)
    }

    unsafe fn hit_test(hwnd: HWND, x: i32, y: i32) -> u8 {
        let scale = STATE.with(|s| s.borrow().as_ref().map(|st| st.scale).unwrap_or(1.0));
        let (ig, op) = button_rects(hwnd, scale);
        let inside = |r: (i32, i32, i32, i32)| x >= r.0 && x < r.2 && y >= r.1 && y < r.3;
        if inside(op) {
            2
        } else if inside(ig) {
            1
        } else {
            0
        }
    }

    fn request_repaint() {
        if let Some(c) = CTX.get() {
            c.request_repaint();
        }
    }

    unsafe fn create_font(px: f32, weight: i32, face: &[u16]) -> HFONT {
        CreateFontW(
            -(px.round() as i32).max(1),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            0,
            0,
            CLEARTYPE_QUALITY,
            0,
            face.as_ptr(),
        )
    }

    unsafe fn draw_text(hdc: HDC, text: &str, rect: (i32, i32, i32, i32), fmt: u32) {
        let w: Vec<u16> = text.encode_utf16().collect();
        let mut rc = Rect { left: rect.0, top: rect.1, right: rect.2, bottom: rect.3 };
        DrawTextW(hdc, w.as_ptr(), w.len() as i32, &mut rc, fmt);
    }

    unsafe fn paint(hwnd: HWND) {
        let (title, subtitle, badge, dark, hover, scale) = STATE.with(|s| {
            let b = s.borrow();
            match b.as_ref() {
                Some(st) => (
                    st.title.clone(),
                    st.subtitle.clone(),
                    st.badge.clone(),
                    st.dark,
                    st.hover,
                    st.scale,
                ),
                None => (String::new(), String::new(), String::new(), true, 0, 1.0),
            }
        });
        let pal = palette(dark);
        let mut ps: PaintStruct = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        if hdc == 0 {
            return;
        }
        let mut rc = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        GetClientRect(hwnd, &mut rc);
        let w = rc.right.max(1);
        let h = rc.bottom.max(1);

        // 双缓冲绘制，避免悬停重绘闪烁
        let mdc = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mdc, bmp);
        SetBkMode(mdc, 1); // TRANSPARENT

        // 底色 + 圆角描边
        let bg_brush = CreateSolidBrush(pal.bg);
        let border_pen = CreatePen(0, (scale.round() as i32).max(1), pal.border);
        let old_brush = SelectObject(mdc, bg_brush);
        let old_pen = SelectObject(mdc, border_pen);
        let main_r = (20.0 * scale).round() as i32;
        RoundRect(mdc, 0, 0, w, h, main_r, main_r);
        SelectObject(mdc, old_brush);
        SelectObject(mdc, old_pen);
        DeleteObject(bg_brush);
        DeleteObject(border_pen);

        let face = wide("Microsoft YaHei");
        let pad = (16.0 * scale).round() as i32;
        let badge_sz = (36.0 * scale).round() as i32;
        let text_x = pad + badge_sz + (12.0 * scale).round() as i32;
        let text_r = w - pad;

        // 左侧徽标（琥珀提示块）
        let badge_brush = CreateSolidBrush(pal.badge_bg);
        let badge_pen = CreatePen(0, 1, pal.badge_bg);
        let ob = SelectObject(mdc, badge_brush);
        let op = SelectObject(mdc, badge_pen);
        let badge_r = (16.0 * scale).round() as i32;
        RoundRect(mdc, pad, pad, pad + badge_sz, pad + badge_sz, badge_r, badge_r);
        SelectObject(mdc, ob);
        SelectObject(mdc, op);
        DeleteObject(badge_brush);
        DeleteObject(badge_pen);
        let badge_font = create_font(15.0 * scale, 700, &face);
        let old_font = SelectObject(mdc, badge_font);
        SetTextColor(mdc, pal.badge_fg);
        draw_text(
            mdc,
            &badge,
            (pad, pad, pad + badge_sz, pad + badge_sz),
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );

        // 标题
        let title_font = create_font(14.0 * scale, 600, &face);
        SelectObject(mdc, title_font);
        SetTextColor(mdc, pal.text);
        let title_y = (13.0 * scale).round() as i32;
        let title_h = (22.0 * scale).round() as i32;
        draw_text(
            mdc,
            &title,
            (text_x, title_y, text_r, title_y + title_h),
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        // 链接摘要
        let sub_font = create_font(11.0 * scale, 400, &face);
        SelectObject(mdc, sub_font);
        SetTextColor(mdc, pal.muted);
        let sub_y = (35.0 * scale).round() as i32;
        let sub_h = (18.0 * scale).round() as i32;
        draw_text(
            mdc,
            &subtitle,
            (text_x, sub_y, text_r, sub_y + sub_h),
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        // 按钮
        let (ig, opn) = button_rects(hwnd, scale);
        let btn_font = create_font(12.0 * scale, 500, &face);
        SelectObject(mdc, btn_font);
        let btn_r = (12.0 * scale).round() as i32;

        // 忽略（次要）
        let ig_fill = if hover == 1 { pal.soft_hover } else { pal.soft };
        let ig_brush = CreateSolidBrush(ig_fill);
        let ig_pen = CreatePen(0, 1, pal.soft_border);
        let ob = SelectObject(mdc, ig_brush);
        let op = SelectObject(mdc, ig_pen);
        RoundRect(mdc, ig.0, ig.1, ig.2, ig.3, btn_r, btn_r);
        SelectObject(mdc, ob);
        SelectObject(mdc, op);
        DeleteObject(ig_brush);
        DeleteObject(ig_pen);
        SetTextColor(mdc, pal.text);
        draw_text(
            mdc,
            "忽略",
            ig,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );

        // 打开（主按钮）
        let op_fill = if hover == 2 { pal.accent_hover } else { pal.accent };
        let op_brush = CreateSolidBrush(op_fill);
        let op_pen = CreatePen(0, 1, op_fill);
        let ob = SelectObject(mdc, op_brush);
        let op = SelectObject(mdc, op_pen);
        RoundRect(mdc, opn.0, opn.1, opn.2, opn.3, btn_r, btn_r);
        SelectObject(mdc, ob);
        SelectObject(mdc, op);
        DeleteObject(op_brush);
        DeleteObject(op_pen);
        SetTextColor(mdc, pal.accent_text);
        draw_text(
            mdc,
            "打开",
            opn,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );

        // 还原并清理 GDI 对象
        SelectObject(mdc, old_font);
        DeleteObject(title_font);
        DeleteObject(sub_font);
        DeleteObject(btn_font);
        DeleteObject(badge_font);
        BitBlt(hdc, 0, 0, w, h, mdc, 0, 0, SRCCOPY);
        SelectObject(mdc, old_bmp);
        DeleteObject(bmp);
        DeleteDC(mdc);
        EndPaint(hwnd, &ps);
    }

    unsafe fn handle_click(hwnd: HWND, x: i32, y: i32) {
        match hit_test(hwnd, x, y) {
            2 => {
                let text = STATE.with(|s| {
                    s.borrow().as_ref().map(|st| st.text.clone()).unwrap_or_default()
                });
                if let Ok(mut g) = OPEN_TEXT.lock() {
                    *g = text;
                }
                OPEN_REQ.store(true, Ordering::Release);
                request_repaint();
                // 还原并前置主窗口（随后 App::update 里消费 open 请求切换解析页并自动解析）
                crate::winmenu::show_main();
                let _ = DestroyWindow(hwnd);
            }
            1 => {
                let text = STATE.with(|s| {
                    s.borrow().as_ref().map(|st| st.text.clone()).unwrap_or_default()
                });
                super::set_ignored(&text);
                let _ = DestroyWindow(hwnd);
            }
            _ => {}
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        match msg {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                paint(hwnd);
                0
            }
            WM_MOUSEMOVE => {
                let (x, y) = lp_xy(lparam);
                let hit = hit_test(hwnd, x, y);
                STATE.with(|s| {
                    if let Some(st) = s.borrow_mut().as_mut() {
                        if st.hover != hit {
                            st.hover = hit;
                            InvalidateRect(hwnd, std::ptr::null(), 1);
                        }
                        if !st.tracking {
                            st.tracking = true;
                            let mut tme = TrackMouseEvent {
                                cb_size: std::mem::size_of::<TrackMouseEvent>() as u32,
                                flags: TME_LEAVE,
                                hwnd,
                                hover_time: 0,
                            };
                            TrackMouseEvent(&mut tme);
                        }
                    }
                });
                0
            }
            WM_MOUSELEAVE => {
                STATE.with(|s| {
                    if let Some(st) = s.borrow_mut().as_mut() {
                        st.tracking = false;
                        if st.hover != 0 {
                            st.hover = 0;
                            InvalidateRect(hwnd, std::ptr::null(), 1);
                        }
                    }
                });
                0
            }
            WM_LBUTTONDOWN => {
                let (x, y) = lp_xy(lparam);
                handle_click(hwnd, x, y);
                0
            }
            WM_SETCURSOR => {
                if (wparam as u32 & 0xFFFF) == 1 {
                    let mut pt = Point { x: 0, y: 0 };
                    if GetCursorPos(&mut pt) != 0 {
                        ScreenToClient(hwnd, &mut pt);
                        if hit_test(hwnd, pt.x, pt.y) != 0 {
                            let hand = LoadCursorW(0, IDC_HAND as *const u16);
                            SetCursor(hand);
                            return 1;
                        }
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_TIMER if wparam == TIMER_DISMISS => {
                let _ = DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn run_popup(title: String, subtitle: String, badge: String, text: String, dark: bool) {
        let scale = unsafe {
            let dpi = GetDpiForSystem();
            (dpi.max(96) as f32) / 96.0
        };
        STATE.with(|s| {
            *s.borrow_mut() = Some(PopupState {
                title,
                subtitle,
                badge,
                text,
                dark,
                hover: 0,
                tracking: false,
                scale,
            });
        });
        unsafe {
            let class_name = wide("ArmoryClipboardPopup");
            let inst = GetModuleHandleW(std::ptr::null());
            let wc = WndClassExW {
                cb_size: std::mem::size_of::<WndClassExW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfn_wnd_proc: Some(wnd_proc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: inst,
                h_icon: 0,
                h_cursor: LoadCursorW(0, 32512 as *const u16), // IDC_ARROW
                hbr_background: 0,
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: class_name.as_ptr(),
                h_icon_sm: 0,
            };
            let _ = RegisterClassExW(&wc);

            let w = (LOGICAL_W * scale).round() as i32;
            let h = (LOGICAL_H * scale).round() as i32;
            let mut work = Rect { left: 0, top: 0, right: 0, bottom: 0 };
            if SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                &mut work as *mut Rect as *mut c_void,
                0,
            ) == 0
            {
                work = Rect { left: 0, top: 0, right: 1280, bottom: 720 };
            }
            let margin = (MARGIN * scale).round() as i32;
            let x = (work.right - w - margin).max(work.left);
            let y = (work.bottom - h - margin).max(work.top);
            let title_w = wide("藏器 · 剪贴板提示");
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name.as_ptr(),
                title_w.as_ptr(),
                WS_POPUP,
                x,
                y,
                w,
                h,
                0,
                0,
                inst,
                std::ptr::null_mut(),
            );
            if hwnd != 0 {
                // 圆角窗体区域（Win10 / Win11 通用）
                let r = (20.0 * scale).round() as i32;
                let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, r, r);
                if rgn != 0 {
                    SetWindowRgn(hwnd, rgn, 1);
                }
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = UpdateWindow(hwnd);
                // 10 秒自动消失（与 YunX 一致）
                SetTimer(hwnd, TIMER_DISMISS, 10_000, None);

                let mut msg: Msg = std::mem::zeroed();
                loop {
                    let r = GetMessageW(&mut msg, 0, 0, 0);
                    if r <= 0 {
                        break;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            let _ = UnregisterClassW(class_name.as_ptr(), inst);
        }
        STATE.with(|s| {
            *s.borrow_mut() = None;
        });
    }
}

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

static IGNORED_TEXT: Mutex<String> = Mutex::new(String::new());
static MONITOR_STARTED: AtomicBool = AtomicBool::new(false);
static MONITOR_ENABLED: AtomicBool = AtomicBool::new(true);
static MONITOR_DARK: AtomicBool = AtomicBool::new(false);

/// 记录 egui 上下文（剪贴板浮窗点击「打开」后唤醒界面线程）
pub fn popup_init(ctx: eframe::egui::Context) {
    #[cfg(windows)]
    {
        detect_popup::init(ctx);
    }
    #[cfg(not(windows))]
    {
        let _ = ctx;
    }
}

/// 后台剪贴板检测开关（对应设置里的「剪贴板分享链接检测」；演示参数 --no-clipboard 也会置 false）
pub fn monitor_set_enabled(on: bool) {
    MONITOR_ENABLED.store(on, Ordering::Release);
}

/// 当前主题是否为深色（提示浮窗跟随应用主题）
pub fn monitor_set_dark(dark: bool) {
    MONITOR_DARK.store(dark, Ordering::Release);
}

/// 记录被用户忽略的剪贴板文本（浮窗「忽略」或解析页建议条「忽略」）
pub fn set_ignored(text: &str) {
    if let Ok(mut g) = IGNORED_TEXT.lock() {
        *g = text.trim().to_string();
    }
}

/// 读取被忽略的剪贴板文本
pub fn ignored_text() -> String {
    IGNORED_TEXT.lock().map(|g| g.clone()).unwrap_or_default()
}

/// 启动后台剪贴板检测线程（与 YunX 的 ClipboardLinkDetector 一致：独立于主窗口是否最小化到托盘，
/// 每 1 秒读取一次剪贴板；主窗口不在前台且发现网盘 / GitHub 分享链接 → 弹右下角提示浮窗）。
pub fn monitor_start() {
    // 同步确保序列号追踪线程在应用启动时即开始记录基线序列号
    let _ = ensure_seq_tracker();
    if MONITOR_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        // 以启动时的剪贴板序列号为基线：启动前已复制的旧链接一律不弹；此后每次真实剪贴板写入（序列号递增）才检查，
        // 1 秒轮询间隔意味着命中时必然是刚复制 1 秒内的内容；同时比文本比较更准（重复复制同一链接也会弹）。
        let mut last_seq = crate::clipboard::sequence_number();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(1000));
            let seq = crate::clipboard::sequence_number();
            if seq == last_seq {
                continue;
            }
            last_seq = seq;
            if !MONITOR_ENABLED.load(Ordering::Acquire) {
                continue;
            }
            let text = read_text();
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some(p) = crate::yunx::clipboard_candidate(trimmed) else {
                continue;
            };
            #[cfg(windows)]
            {
                // 主窗口在前台时只在解析页显示建议条；窗口隐藏 / 被遮挡时才弹浮窗
                if crate::winmenu::main_is_foreground() {
                    continue;
                }
                if detect_popup::active() {
                    continue;
                }
                let (title, badge) = match crate::video::detect_link(trimmed) {
                    Some(v) if matches!(p.platform, crate::yunx::Platform::Video) => {
                        (crate::video::popup_title(&v), v.platform.badge())
                    }
                    _ => (
                        crate::yunx::clipboard_popup_title(&p.platform),
                        crate::yunx::clipboard_badge(&p.platform),
                    ),
                };
                let mut sub = p.url.clone();
                if !p.passcode.is_empty() {
                    sub.push_str(" · 提取码 ");
                    sub.push_str(&p.passcode);
                }
                detect_popup::show(
                    title,
                    sub,
                    badge.to_string(),
                    trimmed.to_string(),
                    MONITOR_DARK.load(Ordering::Relaxed),
                );
            }
        }
    });
}

/// 用户点了浮窗上的「打开」：返回剪贴板文本（只消费一次）
pub fn popup_take_open() -> Option<String> {
    #[cfg(windows)]
    {
        detect_popup::take_open()
    }
    #[cfg(not(windows))]
    {
        None
    }
}
