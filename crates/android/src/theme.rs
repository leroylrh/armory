//! 简洁视觉系统（Android）：与桌面端 `crates/desktop/src/theme.rs` 同一套调色板。
//! Swiss Minimal：纯黑白灰阶 + 唯一琥珀语义色；浅色「简洁白」/ 深色「简洁黑」/ 跟随系统。
//!
//! 现有界面代码按语义色名（`BG` / `CARD` / `ACCENT` ...）取色；这里用同名函数从当前全局
//! 调色板读取，切换主题时只需 `apply_style` + `set_palette`，所有页面立即同步换肤。

use eframe::egui::{self, Color32};
use std::sync::{Mutex, OnceLock};

/// 与桌面端 `theme::Palette` 相同的语义槽位。
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg: Color32,
    pub sidebar: Color32,
    pub panel: Color32,
    pub panel_hover: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_text: Color32,
    pub accent_bg: Color32,
    pub sky: Color32,
    pub sky_bg: Color32,
    pub ok: Color32,
    pub ok_bg: Color32,
    pub warn: Color32,
    pub warn_bg: Color32,
    pub danger: Color32,
    pub danger_bg: Color32,
    pub shadow: Color32,
    pub input_bg: Color32,
    pub chip: [(Color32, Color32); 8],
}

const fn c(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, ((rgb >> 8) & 0xff) as u8, (rgb & 0xff) as u8)
}

pub fn light() -> Palette {
    let chip_bg = c(0xF1F1EE);
    let chip_fg = c(0x4B4B47);
    Palette {
        dark: false,
        bg: c(0xF7F7F5),
        sidebar: c(0xFFFFFF),
        panel: c(0xFFFFFF),
        panel_hover: c(0xF2F2EF),
        border: c(0xE4E4E0),
        border_strong: c(0xC9C9C3),
        text: c(0x141413),
        text2: c(0x4B4B47),
        muted: c(0x6E6E68),
        accent: c(0x171717),
        accent_hover: c(0x333330),
        accent_text: c(0xFFFFFF),
        accent_bg: c(0xEFEFEC),
        sky: c(0x52524E),
        sky_bg: c(0xF2F2EF),
        ok: c(0x141413),
        ok_bg: c(0xF2F2EF),
        warn: c(0x92400E),
        warn_bg: c(0xFEF3DC),
        danger: c(0xB42318),
        danger_bg: c(0xF2F2EF),
        shadow: Color32::TRANSPARENT,
        input_bg: c(0xFAFAF8),
        chip: [(chip_bg, chip_fg); 8],
    }
}

pub fn dark() -> Palette {
    let chip_bg = c(0x242422);
    let chip_fg = c(0xC2C2BB);
    Palette {
        dark: true,
        bg: c(0x0E0E0D),
        sidebar: c(0x141413),
        panel: c(0x171716),
        panel_hover: c(0x222220),
        border: c(0x2C2C29),
        border_strong: c(0x454540),
        text: c(0xF5F5F2),
        text2: c(0xC2C2BB),
        muted: c(0x8E8E87),
        accent: c(0xF5F5F2),
        accent_hover: c(0xFFFFFF),
        accent_text: c(0x141413),
        accent_bg: c(0x262624),
        sky: c(0xC2C2BB),
        sky_bg: c(0x242422),
        ok: c(0xE4E4DE),
        ok_bg: c(0x242422),
        warn: c(0xFBBF24),
        warn_bg: c(0x3A2A0D),
        danger: c(0xF87171),
        danger_bg: c(0x262624),
        shadow: Color32::TRANSPARENT,
        input_bg: c(0x111110),
        chip: [(chip_bg, chip_fg); 8],
    }
}

/// mode: system | light | dark  →  (实际是否深色, 调色板)
pub fn resolve(mode: &str, sys_dark: bool) -> (bool, Palette) {
    let is_dark = match mode {
        "light" => false,
        "dark" => true,
        _ => sys_dark,
    };
    if is_dark {
        (true, dark())
    } else {
        (false, light())
    }
}

static PALETTE: OnceLock<Mutex<Palette>> = OnceLock::new();

fn slot() -> &'static Mutex<Palette> {
    PALETTE.get_or_init(|| Mutex::new(light()))
}

/// 当前激活的调色板
pub fn current() -> Palette {
    *slot().lock().unwrap_or_else(|e| e.into_inner())
}

/// 切换全局调色板（同时由 `apply` 写入 egui 样式）
pub fn set_palette(p: Palette) {
    *slot().lock().unwrap_or_else(|e| e.into_inner()) = p;
}

fn build_style(p: &Palette) -> egui::Style {
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.override_text_color = Some(p.text);
    v.panel_fill = p.bg;
    v.window_fill = p.panel;
    v.window_stroke = egui::Stroke::new(1.0, p.border);
    v.window_corner_radius = egui::CornerRadius::same(8);
    v.menu_corner_radius = egui::CornerRadius::same(8);
    v.extreme_bg_color = p.input_bg;
    v.faint_bg_color = p.panel_hover;
    v.code_bg_color = p.panel_hover;
    v.hyperlink_color = p.text;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.danger;
    v.selection = egui::style::Selection {
        bg_fill: p.accent_bg,
        stroke: egui::Stroke::new(1.0, p.border_strong),
    };
    v.window_shadow = egui::epaint::Shadow::NONE;
    v.popup_shadow = egui::epaint::Shadow::NONE;

    let cr = egui::CornerRadius::same(6);
    v.widgets.noninteractive.bg_fill = p.panel;
    v.widgets.noninteractive.weak_bg_fill = p.panel;
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, p.border);
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, p.text2);
    v.widgets.noninteractive.corner_radius = cr;

    v.widgets.inactive.bg_fill = p.panel_hover;
    v.widgets.inactive.weak_bg_fill = p.panel_hover;
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, p.border);
    v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, p.text);
    v.widgets.inactive.corner_radius = cr;
    v.widgets.inactive.expansion = 0.0;

    v.widgets.hovered.bg_fill = p.panel_hover;
    v.widgets.hovered.weak_bg_fill = p.panel_hover;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, p.border_strong);
    v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, p.text);
    v.widgets.hovered.corner_radius = cr;
    v.widgets.hovered.expansion = 0.0;

    v.widgets.active.bg_fill = p.accent_bg;
    v.widgets.active.weak_bg_fill = p.accent_bg;
    v.widgets.active.bg_stroke = egui::Stroke::new(1.5, p.text2);
    v.widgets.active.fg_stroke = egui::Stroke::new(1.0, p.text);
    v.widgets.active.corner_radius = cr;
    v.widgets.active.expansion = 0.0;

    v.widgets.open.bg_fill = p.panel_hover;
    v.widgets.open.weak_bg_fill = p.panel_hover;
    v.widgets.open.bg_stroke = egui::Stroke::new(1.0, p.border_strong);
    v.widgets.open.fg_stroke = egui::Stroke::new(1.0, p.text);
    v.widgets.open.corner_radius = cr;

    let mut style = egui::Style::default();
    style.visuals = v;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size.y = 30.0;
    style.spacing.scroll.bar_width = 5.0;
    // Android 风格悬浮滚动条：细条覆盖内容边缘，不占用卡片宽度
    style.spacing.scroll.floating = true;
    style.spacing.scroll.floating_width = 3.0;
    style.spacing.scroll.floating_allocated_width = 0.0;
    style.spacing.scroll.bar_inner_margin = 2.0;
    style.spacing.scroll.bar_outer_margin = 2.0;
    style.spacing.scroll.handle_min_length = 28.0;
    style.spacing.combo_width = 160.0;
    style
}

/// 应用主题：同时写 Light / Dark 两槽，避免系统主题事件把控件切回默认配色。
pub fn apply(ctx: &egui::Context, p: Palette) {
    set_palette(p);
    crate::set_light_status_bar(!p.dark);
    let st = std::sync::Arc::new(build_style(&p));
    ctx.set_style_of(egui::Theme::Light, st.clone());
    ctx.set_style_of(egui::Theme::Dark, st);
    ctx.set_theme(if p.dark { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
}

// ---------------------------------------------------------------------------
// 语义色取值（沿用 Android 界面既有的大写色名，全部从当前全局调色板读取）
// ---------------------------------------------------------------------------

#[allow(non_snake_case)]
pub fn BG() -> Color32 {
    current().bg
}
#[allow(non_snake_case)]
pub fn CARD() -> Color32 {
    current().panel
}
#[allow(non_snake_case)]
pub fn TEXT() -> Color32 {
    current().text
}
#[allow(non_snake_case)]
pub fn BODY() -> Color32 {
    current().text2
}
#[allow(non_snake_case)]
pub fn MUTED() -> Color32 {
    current().muted
}
#[allow(non_snake_case)]
pub fn BORDER() -> Color32 {
    current().border
}
#[allow(non_snake_case)]
pub fn BORDER_STRONG() -> Color32 {
    current().border_strong
}
#[allow(non_snake_case)]
pub fn TRACK() -> Color32 {
    current().panel_hover
}
#[allow(non_snake_case)]
pub fn INPUT_BG() -> Color32 {
    current().input_bg
}
#[allow(non_snake_case)]
pub fn ACCENT() -> Color32 {
    current().accent
}
#[allow(non_snake_case)]
pub fn ACCENT_HOVER() -> Color32 {
    current().accent_hover
}
#[allow(non_snake_case)]
pub fn ACCENT_TEXT() -> Color32 {
    current().accent_text
}
#[allow(non_snake_case)]
pub fn ACCENT_BG() -> Color32 {
    current().accent_bg
}
#[allow(non_snake_case)]
pub fn SKY() -> Color32 {
    current().sky
}
#[allow(non_snake_case)]
pub fn SKY_BG() -> Color32 {
    current().sky_bg
}
#[allow(non_snake_case)]
pub fn OK() -> Color32 {
    current().ok
}
#[allow(non_snake_case)]
pub fn OK_BG() -> Color32 {
    current().ok_bg
}
#[allow(non_snake_case)]
pub fn WARN() -> Color32 {
    current().warn
}
#[allow(non_snake_case)]
pub fn WARN_BG() -> Color32 {
    current().warn_bg
}
#[allow(non_snake_case)]
pub fn DANGER() -> Color32 {
    current().danger
}
#[allow(non_snake_case)]
pub fn DANGER_BG() -> Color32 {
    current().danger_bg
}
#[allow(non_snake_case)]
pub fn SIDEBAR() -> Color32 {
    current().sidebar
}