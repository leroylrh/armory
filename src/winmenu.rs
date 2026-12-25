//! Windows 原生集成（最小依赖的 Win32 FFI）：
//! 1. 窗口系统菜单追加「退出藏器」——Windows 10 的任务栏按钮右键菜单会镜像系统菜单，
//!    因此右键任务栏图标也能直接退出；
//! 2. 系统托盘图标（常驻）——左键恢复窗口，右键「打开藏器 / 退出藏器」，
//!    保证任何 Windows 版本下最小化后都有明确的退出入口；
//! 3. 最小化即收起到托盘——标题栏 / 系统菜单的「最小化」被拦截，不落到任务栏
//!    （任务栏不再保留按钮），而是由主循环隐藏窗口，点托盘图标还原。
#![cfg(windows)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::OnceLock;

type HWND = isize;
type HMENU = isize;
type HICON = isize;

const WM_NULL: u32 = 0x0000;
const WM_DESTROY: u32 = 0x0002;
const WM_SYSCOMMAND: u32 = 0x0112;
const WM_APP: u32 = 0x8000;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_CONTEXTMENU: u32 = 0x007B;
const SC_MINIMIZE: u32 = 0xF020;

const GWLP_WNDPROC: i32 = -4;
const GCLP_HICON: i32 = -14;
const GCLP_HICONSM: i32 = -34;
const WM_GETICON: u32 = 0x007F;
const ICON_SMALL: usize = 0;
const ICON_BIG: usize = 1;
const IDI_APPLICATION: usize = 32512;

const MF_STRING: u32 = 0x0000;
const MF_SEPARATOR: u32 = 0x0800;
const MF_BYCOMMAND: u32 = 0x0000;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_RETURNCMD: u32 = 0x0100;

const NIM_ADD: u32 = 0x0000;
const NIM_DELETE: u32 = 0x0002;
const NIF_MESSAGE: u32 = 0x0001;
const NIF_ICON: u32 = 0x0002;
const NIF_TIP: u32 = 0x0004;

/// 自定义菜单命令 ID（低于 0xF000，避开系统 SC_* 命令；低 4 位留 0）
const IDM_EXIT: usize = 0xE100;
const IDM_SHOW: usize = 0xE110;

/// 托盘图标回调消息
const TRAY_CB_MSG: u32 = WM_APP + 1;

static CTX: OnceLock<eframe::egui::Context> = OnceLock::new();
static OLD_PROC: AtomicIsize = AtomicIsize::new(0);
static EXIT_REQ: AtomicBool = AtomicBool::new(false);
static SHOW_REQ: AtomicBool = AtomicBool::new(false);
static HIDE_REQ: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
static TRAY_ADDED: AtomicBool = AtomicBool::new(false);

// 子类化期间不需要跨线程访问的临时状态
thread_local! {
    static MENU_OWNER: RefCell<Option<HWND>> = const { RefCell::new(None) };
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    hwnd: HWND,
    u_id: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: HICON,
    sz_tip: [u16; 128],
    dw_state: u32,
    dw_state_mask: u32,
    sz_info: [u16; 256],
    u_timeout_or_version: u32,
    sz_info_title: [u16; 64],
    dw_info_flags: u32,
    guid_item: Guid,
    h_balloon_icon: HICON,
}


#[link(name = "user32")]
extern "system" {
    fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize;
    fn CallWindowProcW(prev: isize, hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn GetSystemMenu(hwnd: HWND, revert: i32) -> HMENU;
    fn AppendMenuW(menu: HMENU, flags: u32, id: usize, item: *const u16) -> i32;
    fn RemoveMenu(menu: HMENU, id: usize, flags: u32) -> i32;
    fn CreatePopupMenu() -> HMENU;
    fn DestroyMenu(menu: HMENU) -> i32;
    fn TrackPopupMenu(
        menu: HMENU,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        hwnd: HWND,
        rect: *const c_void,
    ) -> i32;
    fn GetCursorPos(pt: *mut Point) -> i32;
    fn SetForegroundWindow(hwnd: HWND) -> i32;
    fn ShowWindow(hwnd: HWND, cmd: i32) -> i32;
    fn LoadIconW(hinst: isize, name: *const u16) -> HICON;
    fn SendMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn PostMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn GetClassLongPtrW(hwnd: HWND, index: i32) -> isize;
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(msg: u32, data: *mut NotifyIconDataW) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 在 App 创建后调用一次：安装系统菜单「退出」项并常驻托盘图标。
pub fn init(hwnd: HWND, ctx: eframe::egui::Context) {
    let _ = CTX.set(ctx);
    MENU_OWNER.with(|m| *m.borrow_mut() = Some(hwnd));
    unsafe {
        // 1) 系统菜单追加「退出藏器」（任务栏按钮右键菜单是系统菜单的镜像）
        let menu = GetSystemMenu(hwnd, 0);
        if menu != 0 {
            RemoveMenu(menu, IDM_EXIT, MF_BYCOMMAND);
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            let label = wide("退出藏器(&X)");
            AppendMenuW(menu, MF_STRING, IDM_EXIT, label.as_ptr());
        }

        // 2) 注册 TaskbarCreated：explorer 重启后重建托盘图标
        let name = wide("TaskbarCreated");
        TASKBAR_CREATED_MSG.store(RegisterWindowMessageW(name.as_ptr()), Ordering::Relaxed);

        // 3) 子类化窗口过程，处理菜单命令与托盘回调
        let prev = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, wnd_proc as *const () as usize as isize);
        if prev != 0 {
            OLD_PROC.store(prev, Ordering::Release);
        }

        // 4) 常驻托盘图标
        add_tray(hwnd);
    }
}

/// 菜单/托盘里点了「退出」：由主循环消费后走正常关闭流程（保存设置、移除托盘图标）。
pub fn take_exit() -> bool {
    EXIT_REQ.swap(false, Ordering::AcqRel)
}

/// 托盘左键/「打开藏器」：由主循环消费并还原、前置窗口。
pub fn take_show() -> bool {
    SHOW_REQ.swap(false, Ordering::AcqRel)
}

/// 点了窗口的最小化（标题栏按钮 / 系统菜单 / 任务栏缩略图）：由主循环消费后隐藏窗口到托盘，
/// 不保留任务栏按钮。走 egui 的 `ViewportCommand::Visible(false)` 而不是在这里直接 ShowWindow，
/// 是为了让 winit 内部的可见性标记同步，之后从托盘还原时状态一致。
pub fn take_hide() -> bool {
    HIDE_REQ.swap(false, Ordering::AcqRel)
}

fn request_hide() {
    HIDE_REQ.store(true, Ordering::Release);
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

fn request_exit() {
    EXIT_REQ.store(true, Ordering::Release);
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

fn request_show() {
    SHOW_REQ.store(true, Ordering::Release);
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
    // 立即还原并前置窗口；主循环随后再发 ViewportCommand::Focus
    MENU_OWNER.with(|m| {
        if let Some(hwnd) = *m.borrow() {
            const SW_RESTORE: i32 = 9;
            unsafe {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
        }
    });
}

fn tray_icon(hwnd: HWND) -> HICON {
    unsafe {
        let mut h = SendMessageW(hwnd, WM_GETICON, ICON_SMALL, 0);
        if h == 0 {
            h = SendMessageW(hwnd, WM_GETICON, ICON_BIG, 0);
        }
        if h == 0 {
            h = GetClassLongPtrW(hwnd, GCLP_HICONSM);
        }
        if h == 0 {
            h = GetClassLongPtrW(hwnd, GCLP_HICON);
        }
        if h == 0 {
            h = LoadIconW(GetModuleHandleW(std::ptr::null()), IDI_APPLICATION as *const u16);
        }
        h
    }
}

fn build_nid(hwnd: HWND) -> NotifyIconDataW {
    let mut nid: NotifyIconDataW = unsafe { std::mem::zeroed() };
    nid.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
    nid.hwnd = hwnd;
    nid.u_id = 1;
    nid
}

fn add_tray(hwnd: HWND) {
    unsafe {
        let mut nid = build_nid(hwnd);
        nid.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.u_callback_message = TRAY_CB_MSG;
        nid.h_icon = tray_icon(hwnd);
        let tip = wide("藏器 · Armory");
        let n = tip.len().min(nid.sz_tip.len());
        nid.sz_tip[..n].copy_from_slice(&tip[..n]);
        // 先删后加，避免 explorer 重启或重复 init 留下残影
        Shell_NotifyIconW(NIM_DELETE, &mut nid);
        let ok = Shell_NotifyIconW(NIM_ADD, &mut nid);
        TRAY_ADDED.store(ok != 0, Ordering::Release);
    }
}

fn remove_tray(hwnd: HWND) {
    if TRAY_ADDED.swap(false, Ordering::AcqRel) {
        unsafe {
            let mut nid = build_nid(hwnd);
            Shell_NotifyIconW(NIM_DELETE, &mut nid);
        }
    }
}

fn show_tray_menu(hwnd: HWND) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu == 0 {
            return;
        }
        let show = wide("打开藏器(&O)");
        let quit = wide("退出藏器(&X)");
        AppendMenuW(menu, MF_STRING, IDM_SHOW, show.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, IDM_EXIT, quit.as_ptr());
        let mut pt = Point { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // 托盘菜单必须先前置窗口，点击空白处才会消失
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        if cmd as usize == IDM_EXIT {
            request_exit();
        } else if cmd as usize == IDM_SHOW {
            request_show();
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    // 自定义系统菜单项（标题栏菜单 / 任务栏按钮右键菜单）
    if msg == WM_SYSCOMMAND && (wparam & 0xFFF0) == (IDM_EXIT & 0xFFF0) {
        request_exit();
        return 0;
    }
    // 最小化命令（标题栏「—」按钮、窗口系统菜单、任务栏缩略图右键「最小化」）：
    // 不交给 DefWindowProc 最小化到任务栏，改为收起到托盘（隐藏窗口，任务栏按钮随之消失）
    if msg == WM_SYSCOMMAND && (wparam & 0xFFF0) == SC_MINIMIZE as usize {
        request_hide();
        return 0;
    }
    if msg == TRAY_CB_MSG {
        match (lparam as u32) & 0xFFFF {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => request_show(),
            WM_RBUTTONUP | WM_CONTEXTMENU => show_tray_menu(hwnd),
            _ => {}
        }
        return 0;
    }
    let tc = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
    if tc != 0 && msg == tc {
        TRAY_ADDED.store(false, Ordering::Release);
        add_tray(hwnd);
        return 0;
    }
    if msg == WM_DESTROY {
        remove_tray(hwnd);
    }
    let prev = OLD_PROC.load(Ordering::Acquire);
    if prev != 0 {
        CallWindowProcW(prev, hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
