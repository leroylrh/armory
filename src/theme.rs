use eframe::egui::{self, Color32};
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

#[derive(Clone)]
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
    Palette {
        dark: false,
        bg: c(0xEFF7F4),
        sidebar: c(0xFFFFFF),
        panel: c(0xFFFFFF),
        panel_hover: c(0xF3FAF7),
        border: c(0xDCEBE5),
        border_strong: c(0xC5DDD5),
        text: c(0x16302B),
        text2: c(0x3E5A54),
        muted: c(0x7C948F),
        accent: c(0x1FBF9A),
        accent_hover: c(0x17A886),
        accent_text: c(0xFFFFFF),
        accent_bg: c(0xE0F6EF),
        sky: c(0x3AA5F2),
        sky_bg: c(0xE4F2FE),
        ok: c(0x17A886),
        ok_bg: c(0xE0F6EF),
        warn: c(0xE08E14),
        warn_bg: c(0xFFF3DC),
        danger: c(0xE04D60),
        danger_bg: c(0xFFE8EB),
        shadow: Color32::from_rgba_unmultiplied(16, 60, 48, 26),
        input_bg: c(0xF5FBF9),
        chip: [
            (c(0xDCF5EC), c(0x12876E)),
            (c(0xDDEFFD), c(0x1F74C4)),
            (c(0xEBE6FD), c(0x6446C9)),
            (c(0xFDF1D8), c(0xA96A0B)),
            (c(0xFDE4E9), c(0xC43C57)),
            (c(0xD8F3F2), c(0x0F8A8A)),
            (c(0xE9F7D6), c(0x4E8A14)),
            (c(0xE3E8FD), c(0x3B55C4)),
        ],
    }
}

pub fn dark() -> Palette {
    Palette {
        dark: true,
        bg: c(0x0E1817),
        sidebar: c(0x121E1C),
        panel: c(0x162421),
        panel_hover: c(0x1B2C28),
        border: c(0x233630),
        border_strong: c(0x2F4941),
        text: c(0xE8F4F0),
        text2: c(0xB6CCC5),
        muted: c(0x7D9891),
        accent: c(0x3ADDB9),
        accent_hover: c(0x5BE9C9),
        accent_text: c(0x06231D),
        accent_bg: c(0x14342B),
        sky: c(0x66BBFF),
        sky_bg: c(0x132A3D),
        ok: c(0x3ADDB9),
        ok_bg: c(0x14342B),
        warn: c(0xF7B85C),
        warn_bg: c(0x352910),
        danger: c(0xFF8391),
        danger_bg: c(0x3B1D24),
        shadow: Color32::from_rgba_unmultiplied(0, 0, 0, 110),
        input_bg: c(0x101B19),
        chip: [
            (c(0x143B32), c(0x6CEBCB)),
            (c(0x13324A), c(0x86CCFF)),
            (c(0x28234A), c(0xB6A3FF)),
            (c(0x3A2D12), c(0xFFC873)),
            (c(0x3C1D25), c(0xFF99AA)),
            (c(0x123638), c(0x6ADCDA)),
            (c(0x26380F), c(0xABE272)),
            (c(0x1E2648), c(0x9FB1FF)),
        ],
    }
}

/// 读取系统主题：AppsUseLightTheme == 0 表示深色
pub fn system_is_light() -> bool {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(k) = hkcu.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize") {
        if let Ok(v) = k.get_value::<u32, _>("AppsUseLightTheme") {
            return v != 0;
        }
    }
    true
}

/// mode: system | light | dark  →  (实际是否深色, 调色板)
pub fn resolve(mode: &str, sys_light: bool) -> (bool, Palette) {
    let is_dark = match mode {
        "light" => false,
        "dark" => true,
        _ => !sys_light,
    };
    if is_dark {
        (true, dark())
    } else {
        (false, light())
    }
}

fn build_style(p: &Palette) -> egui::Style {
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.override_text_color = Some(p.text);
    v.panel_fill = p.bg;
    v.window_fill = p.panel;
    v.window_stroke = egui::Stroke::new(1.0, p.border);
    v.window_corner_radius = egui::CornerRadius::same(16);
    v.menu_corner_radius = egui::CornerRadius::same(12);
    v.extreme_bg_color = p.input_bg;
    v.faint_bg_color = p.panel_hover;
    v.code_bg_color = p.panel_hover;
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.danger;
    v.selection = egui::style::Selection {
        bg_fill: p.accent_bg,
        stroke: egui::Stroke::new(1.0, p.accent),
    };
    v.window_shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: p.shadow,
    };
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: p.shadow,
    };

    let cr = egui::CornerRadius::same(10);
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

    v.widgets.hovered.bg_fill = p.accent_bg;
    v.widgets.hovered.weak_bg_fill = p.accent_bg;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, p.accent);
    v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, p.accent_hover);
    v.widgets.hovered.corner_radius = cr;
    v.widgets.hovered.expansion = 0.0;

    v.widgets.active.bg_fill = p.accent_bg;
    v.widgets.active.weak_bg_fill = p.accent_bg;
    v.widgets.active.bg_stroke = egui::Stroke::new(1.5, p.accent);
    v.widgets.active.fg_stroke = egui::Stroke::new(1.0, p.accent);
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
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size.y = 30.0;
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.floating = false;
    style.spacing.combo_width = 160.0;
    style
}

/// 应用主题：同时写入 light / dark 两个样式槽，并把 egui 的活动主题固定到当前解析结果，
/// 避免系统主题事件把 egui 切回默认样式（弹窗、输入框、下拉框会变回白底）。
pub fn apply_style(ctx: &egui::Context, p: &Palette) {
    let st = std::sync::Arc::new(build_style(p));
    ctx.set_style_of(egui::Theme::Light, st.clone());
    ctx.set_style_of(egui::Theme::Dark, st);
    ctx.set_theme(if p.dark { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
}