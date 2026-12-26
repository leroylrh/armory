use eframe::egui::{self, Color32};
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

/// 简洁视觉系统：Swiss Minimal（纯黑白灰阶 + 唯一琥珀语义色）
/// 浅/深双主题共用同一套语义槽位，组件中只引用 Palette 字段，不写裸色值。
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
    /// 分类标记统一中性色：消除彩虹色，仅靠文字与选中态区分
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
        // 不使用粉色背景：统一中性灰底 + 语义色文字（与黑白灰系统一致）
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
        // 不使用暗红/粉色背景：统一中性灰底 + 语义色文字
        danger_bg: c(0x262624),
        shadow: Color32::TRANSPARENT,
        input_bg: c(0x111110),
        chip: [(chip_bg, chip_fg); 8],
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
    // Swiss Minimal：不用阴影，靠 1px 边界与留白建立层级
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

    // 自定义 Button::fill 会覆盖 hover 底色，因此用边框加深作为明确且稳定的悬停反馈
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
    // 4 / 8 px 节奏
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size.y = 30.0;
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.floating = false;
    style.spacing.combo_width = 160.0;
    style
}

/// 应用主题：同时写入 light / dark 两个样式槽，并把 egui 的活动主题固定到当前解析结果，
/// 避免系统主题事件把 egui 切回默认样式（弹窗、输入框、下拉框会变回默认配色）。
pub fn apply_style(ctx: &egui::Context, p: &Palette) {
    let st = std::sync::Arc::new(build_style(p));
    ctx.set_style_of(egui::Theme::Light, st.clone());
    ctx.set_style_of(egui::Theme::Dark, st);
    ctx.set_theme(if p.dark { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
}
