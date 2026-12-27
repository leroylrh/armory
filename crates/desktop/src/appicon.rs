//! 本机软件卡片图标：图标来源解析（注册表 / 开始菜单快捷方式 / PATH）+ Windows 图标提取。
//!
//! 图标来源用一个 `路径,索引` 表示（`IconSrc`）：
//! - 注册表卸载项的 `DisplayIcon`（形如 `C:\App\app.exe,0` 或 `C:\App\icon.ico`）
//! - 开始菜单快捷方式 `.lnk`（提取时先解析到目标 exe / 自定义图标，拿不到再用系统 shell 图标）
//! - 条目自带的 `path`（exe / cmd / ico）
//! - PATH 目录里与产品关键字同名的 exe（绿色版命令行工具）

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct IconSrc {
    pub path: String,
    pub index: i32,
}

impl IconSrc {
    /// 图标缓存键：同一来源（路径忽略大小写 + 资源索引）只提取一次
    pub fn key(&self) -> String {
        format!("{}|{}", self.path.to_lowercase(), self.index)
    }
}

/// 扫描开始菜单（系统级 + 当前用户）里的全部 .lnk：返回 (快捷方式名, 完整路径)
pub fn scan_shortcuts() -> Vec<(String, String)> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(pd) = std::env::var_os("ProgramData") {
        dirs.push(PathBuf::from(pd).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Some(ad) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(ad).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    let mut out = Vec::new();
    for d in dirs {
        walk_lnk(&d, 0, &mut out);
    }
    out
}

fn walk_lnk(dir: &Path, depth: usize, out: &mut Vec<(String, String)>) {
    if depth > 5 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            walk_lnk(&p, depth + 1, out);
        } else if p
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.eq_ignore_ascii_case("lnk"))
            .unwrap_or(false)
        {
            if let (Some(stem), Some(full)) = (p.file_stem().and_then(|s| s.to_str()), p.to_str()) {
                out.push((stem.to_string(), full.to_string()));
            }
        }
    }
}

/// 解析后的自定义图标位置字符串（支持 `"C:\x\a.exe",0`、`C:\x\a.ico`、`%ProgramFiles%\x\a.exe,-101`）
pub fn parse_display_icon(raw: &str, env: &BTreeMap<String, String>) -> Option<IconSrc> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return None;
    }
    let s = crate::state::expand_vars(trimmed, env);
    let mut path = s.trim().to_string();
    let mut index = 0i32;
    if let Some(comma) = path.rfind(',') {
        let tail = path[comma + 1..].trim().trim_matches('"');
        if let Ok(n) = tail.parse::<i32>() {
            index = n;
            path = path[..comma].trim().trim_matches('"').to_string();
        }
    }
    if path.is_empty() || (!path.contains('\\') && !path.contains('/')) {
        return None;
    }
    Some(IconSrc { path, index })
}

// ----------------------------------------------------------------------------
// 图标提取（Windows）
// ----------------------------------------------------------------------------

#[cfg(windows)]
mod win {
    use super::IconSrc;
    use std::ffi::c_void;
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    };
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
    use windows::Win32::UI::Shell::{
        IShellLinkW, SHGetFileInfoW, SHFILEINFOW, ShellLink, SHGFI_ICON, SHGFI_LARGEICON,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, GetIconInfo, PrivateExtractIconsW, HICON, ICONINFO,
    };

    fn png_to_rgba(path: &str, size: i32) -> Option<(u32, u32, Vec<u8>)> {
        let bytes = std::fs::read(path).ok()?;
        let img = image::load_from_memory(&bytes).ok()?;
        let rgba = img.to_rgba8();
        let target = size.clamp(8, 256) as u32;
        let rgba = if rgba.width() == target && rgba.height() == target {
            rgba
        } else {
            image::imageops::resize(&rgba, target, target, image::imageops::FilterType::Lanczos3)
        };
        Some((target, target, rgba.into_raw()))
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn wide_str(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    /// 提取图标为 size×size 的 RGBA（straight alpha）
    pub fn extract_rgba(src: &IconSrc, size: i32) -> Option<(u32, u32, Vec<u8>)> {
        // MSIX / Store 应用的磁贴图是 png：直接解码并缩放到目标尺寸
        if src.path.to_lowercase().ends_with(".png") {
            return png_to_rgba(&src.path, size);
        }
        unsafe {
            if src.path.to_lowercase().ends_with(".lnk") {
                // .lnk：先解析目标 exe / 自定义图标（可拿到高清大图标）；解析失败再用 shell 图标
                if let Some((path, idx)) = resolve_lnk(&src.path) {
                    if let Some(r) = extract_from_file(&IconSrc { path, index: idx }, size) {
                        return Some(r);
                    }
                }
                let hicon = shell_icon(&src.path)?;
                let r = hicon_to_rgba(hicon);
                let _ = DestroyIcon(hicon);
                return r;
            }
            extract_from_file(src, size)
        }
    }

    unsafe fn extract_from_file(src: &IconSrc, size: i32) -> Option<(u32, u32, Vec<u8>)> {
        if !std::path::Path::new(&src.path).exists() {
            return None;
        }
        let w = wide(&src.path);
        if w.len() <= 260 {
            let mut buf = [0u16; 260];
            buf[..w.len()].copy_from_slice(&w);
            let mut hicon = [HICON::default(); 1];
            let n = PrivateExtractIconsW(&buf, src.index, size, size, Some(&mut hicon), None, 0);
            if n > 0 && !hicon[0].0.is_null() {
                let r = hicon_to_rgba(hicon[0]);
                let _ = DestroyIcon(hicon[0]);
                if r.is_some() {
                    return r;
                }
            }
        }
        // 兜底：shell 图标（.cmd/.bat 等脚本、资源 ID 索引等）
        let hicon = shell_icon(&src.path)?;
        let r = hicon_to_rgba(hicon);
        let _ = DestroyIcon(hicon);
        r
    }

    unsafe fn shell_icon(path: &str) -> Option<HICON> {
        let w = wide(path);
        let mut shfi: SHFILEINFOW = std::mem::zeroed();
        let r = SHGetFileInfoW(
            PCWSTR(w.as_ptr()),
            Default::default(),
            Some(&mut shfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if r == 0 || shfi.hIcon.0.is_null() {
            return None;
        }
        Some(shfi.hIcon)
    }

    /// 解析快捷方式：优先返回快捷方式自定义图标（存在时），否则返回目标文件
    unsafe fn resolve_lnk(path: &str) -> Option<(String, i32)> {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = link.cast().ok()?;
        let w = wide(path);
        pf.Load(PCWSTR(w.as_ptr()), STGM_READ).ok()?;
        let mut icon_buf = [0u16; 260];
        let mut idx = 0i32;
        if link.GetIconLocation(&mut icon_buf, &mut idx).is_ok() && idx >= 0 {
            let s = wide_str(&icon_buf);
            if !s.is_empty() {
                let ex = if s.contains('%') {
                    crate::state::expand_vars(&s, &crate::state::merged_env())
                } else {
                    s
                };
                if std::path::Path::new(&ex).exists() {
                    return Some((ex, idx));
                }
            }
        }
        let mut target = [0u16; 260];
        if link.GetPath(&mut target, std::ptr::null_mut(), 0).is_ok() {
            let s = wide_str(&target);
            if !s.is_empty() && std::path::Path::new(&s).exists() {
                return Some((s, 0));
            }
        }
        None
    }

    unsafe fn hicon_to_rgba(hicon: HICON) -> Option<(u32, u32, Vec<u8>)> {
        let mut ii = ICONINFO::default();
        GetIconInfo(hicon, &mut ii).ok()?;
        let out = dib_to_rgba(&ii);
        if !ii.hbmColor.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
        }
        if !ii.hbmMask.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
        }
        out
    }

    /// HICON 的颜色位图 + 掩码位图 → RGBA（straight alpha）
    unsafe fn dib_to_rgba(ii: &ICONINFO) -> Option<(u32, u32, Vec<u8>)> {
        if ii.hbmColor.0.is_null() {
            return None;
        }
        let mut bm = BITMAP::default();
        if GetObjectW(
            HGDIOBJ(ii.hbmColor.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut c_void),
        ) == 0
        {
            return None;
        }
        let w = bm.bmWidth.max(1) as u32;
        let h = bm.bmHeight.max(1) as u32;
        if w > 256 || h > 256 {
            return None;
        }
        let hdc: HDC = GetDC(HWND(std::ptr::null_mut()));
        if hdc.0.is_null() {
            return None;
        }
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w as i32;
        bi.bmiHeader.biHeight = -(h as i32);
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB.0;
        let mut color = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(
            hdc,
            ii.hbmColor,
            0,
            h,
            Some(color.as_mut_ptr() as *mut c_void),
            &mut bi,
            DIB_RGB_COLORS,
        );
        let mut mask = vec![0u8; (w * h * 4) as usize];
        let mut have_mask = false;
        if lines != 0 && !ii.hbmMask.0.is_null() {
            let mut mb = BITMAP::default();
            if GetObjectW(
                HGDIOBJ(ii.hbmMask.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut mb as *mut _ as *mut c_void),
            ) > 0
            {
                let mut mbi = BITMAPINFO::default();
                mbi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                mbi.bmiHeader.biWidth = w as i32;
                mbi.bmiHeader.biHeight = -(h as i32);
                mbi.bmiHeader.biPlanes = 1;
                mbi.bmiHeader.biBitCount = 32;
                mbi.bmiHeader.biCompression = BI_RGB.0;
                if GetDIBits(
                    hdc,
                    ii.hbmMask,
                    0,
                    h,
                    Some(mask.as_mut_ptr() as *mut c_void),
                    &mut mbi,
                    DIB_RGB_COLORS,
                ) != 0
                {
                    have_mask = true;
                }
            }
        }
        ReleaseDC(HWND(std::ptr::null_mut()), hdc);
        if lines == 0 {
            return None;
        }
        let has_alpha = color.chunks_exact(4).any(|p| p[3] != 0);
        let mut out = vec![0u8; (w * h * 4) as usize];
        for i in 0..(w * h) as usize {
            let o = i * 4;
            let (b, g, r, a) = (color[o], color[o + 1], color[o + 2], color[o + 3]);
            let alpha = if has_alpha {
                a
            } else if have_mask {
                // AND 掩码：白（非 0）= 透明
                if mask[o] != 0 || mask[o + 1] != 0 || mask[o + 2] != 0 {
                    0
                } else {
                    255
                }
            } else {
                255
            };
            out[o] = r;
            out[o + 1] = g;
            out[o + 2] = b;
            out[o + 3] = alpha;
        }
        Some((w, h, out))
    }

    #[allow(dead_code)]
    fn _assert_hbitmap(_: HBITMAP) {}
}

#[cfg(windows)]
pub fn extract_rgba(src: &IconSrc, size: i32) -> Option<(u32, u32, Vec<u8>)> {
    win::extract_rgba(src, size)
}

#[cfg(not(windows))]
pub fn extract_rgba(_src: &IconSrc, _size: i32) -> Option<(u32, u32, Vec<u8>)> {
    None
}