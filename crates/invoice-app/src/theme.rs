//! Visual design: one palette per appearance and the egui style built from it.

use egui::{Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Theme, Vec2};

#[derive(Clone, Copy)]
pub struct Palette {
    pub window: Color32,
    pub sidebar: Color32,
    pub card: Color32,
    pub canvas: Color32,
    pub border: Color32,
    pub input: Color32,
    pub input_border: Color32,
    pub text: Color32,
    pub secondary: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    pub accent_soft: Color32,
    pub success: Color32,
    pub success_soft: Color32,
    pub warning: Color32,
    pub warning_soft: Color32,
    pub danger: Color32,
    pub danger_soft: Color32,
    pub hover: Color32,
}

pub const LIGHT: Palette = Palette {
    window: Color32::from_rgb(0xF4, 0xF5, 0xF7),
    sidebar: Color32::from_rgb(0xEC, 0xEE, 0xF1),
    card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    canvas: Color32::from_rgb(0xE6, 0xE9, 0xED),
    border: Color32::from_rgb(0xE1, 0xE4, 0xE9),
    input: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    input_border: Color32::from_rgb(0xCF, 0xD4, 0xDB),
    text: Color32::from_rgb(0x1C, 0x20, 0x26),
    secondary: Color32::from_rgb(0x66, 0x6E, 0x7A),
    accent: Color32::from_rgb(0x2B, 0x6C, 0xE6),
    accent_hover: Color32::from_rgb(0x22, 0x5C, 0xCC),
    on_accent: Color32::WHITE,
    accent_soft: Color32::from_rgb(0xE3, 0xEC, 0xFC),
    success: Color32::from_rgb(0x15, 0x7A, 0x47),
    success_soft: Color32::from_rgb(0xE2, 0xF4, 0xEA),
    warning: Color32::from_rgb(0x9A, 0x62, 0x00),
    warning_soft: Color32::from_rgb(0xFC, 0xF1, 0xDC),
    danger: Color32::from_rgb(0xC5, 0x2B, 0x34),
    danger_soft: Color32::from_rgb(0xFB, 0xE6, 0xE7),
    hover: Color32::from_rgb(0xE2, 0xE6, 0xEB),
};

pub const DARK: Palette = Palette {
    window: Color32::from_rgb(0x17, 0x19, 0x1C),
    sidebar: Color32::from_rgb(0x1D, 0x20, 0x24),
    card: Color32::from_rgb(0x22, 0x25, 0x2A),
    canvas: Color32::from_rgb(0x12, 0x13, 0x15),
    border: Color32::from_rgb(0x30, 0x34, 0x3A),
    input: Color32::from_rgb(0x1A, 0x1C, 0x20),
    input_border: Color32::from_rgb(0x3A, 0x3F, 0x47),
    text: Color32::from_rgb(0xE8, 0xEA, 0xED),
    secondary: Color32::from_rgb(0x9A, 0xA1, 0xAB),
    accent: Color32::from_rgb(0x4C, 0x8B, 0xFF),
    accent_hover: Color32::from_rgb(0x66, 0x9C, 0xFF),
    on_accent: Color32::WHITE,
    accent_soft: Color32::from_rgb(0x1F, 0x2E, 0x4A),
    success: Color32::from_rgb(0x4C, 0xC3, 0x84),
    success_soft: Color32::from_rgb(0x17, 0x33, 0x25),
    warning: Color32::from_rgb(0xE8, 0xB0, 0x4B),
    warning_soft: Color32::from_rgb(0x3A, 0x2E, 0x15),
    danger: Color32::from_rgb(0xF2, 0x6B, 0x72),
    danger_soft: Color32::from_rgb(0x41, 0x1F, 0x22),
    hover: Color32::from_rgb(0x2A, 0x2E, 0x34),
};

pub fn palette(ui: &egui::Ui) -> Palette {
    if ui.visuals().dark_mode { DARK } else { LIGHT }
}

pub fn install(ctx: &egui::Context) {
    for (theme, p) in [(Theme::Light, LIGHT), (Theme::Dark, DARK)] {
        ctx.style_mut_of(theme, |s| apply(s, &p, theme == Theme::Dark));
    }
}

fn apply(style: &mut egui::Style, p: &Palette, dark: bool) {
    use FontFamily::Proportional;
    style.text_styles = [
        (TextStyle::Heading, FontId::new(22.0, Proportional)),
        (TextStyle::Body, FontId::new(14.0, Proportional)),
        (TextStyle::Button, FontId::new(14.0, Proportional)),
        (TextStyle::Small, FontId::new(12.0, Proportional)),
        (TextStyle::Monospace, FontId::new(13.5, FontFamily::Monospace)),
    ]
    .into();

    let s = &mut style.spacing;
    s.item_spacing = Vec2::new(10.0, 10.0);
    s.button_padding = Vec2::new(14.0, 7.0);
    s.interact_size = Vec2::new(40.0, 32.0);
    s.combo_width = 160.0;
    s.text_edit_width = 260.0;
    s.window_margin = Margin::same(20);
    s.menu_margin = Margin::same(8);
    s.icon_width = 16.0;
    s.icon_width_inner = 9.0;
    s.icon_spacing = 8.0;

    let v = &mut style.visuals;
    v.dark_mode = dark;
    v.override_text_color = None;
    v.panel_fill = p.window;
    v.window_fill = p.card;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_shadow = Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(if dark { 110 } else { 40 }) };
    v.popup_shadow = Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(if dark { 90 } else { 30 }) };
    v.extreme_bg_color = p.input;
    v.text_edit_bg_color = Some(p.input);
    v.faint_bg_color = p.hover;
    v.code_bg_color = p.hover;
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.danger;
    // Selected items: soft accent background with accent text (readable in lists and combo boxes).
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = Stroke::new(1.5, p.accent);
    v.striped = false;
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = false;

    let r = CornerRadius::same(8);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.card;
    w.noninteractive.weak_bg_fill = p.card;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = r;

    w.inactive.bg_fill = p.input;
    w.inactive.weak_bg_fill = p.card;
    w.inactive.bg_stroke = Stroke::new(1.0, p.input_border);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = r;
    w.inactive.expansion = 0.0;

    w.hovered.bg_fill = p.input;
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_stroke = Stroke::new(1.0, p.secondary);
    w.hovered.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.input;
    w.active.weak_bg_fill = p.hover;
    w.active.bg_stroke = Stroke::new(1.5, p.accent);
    w.active.fg_stroke = Stroke::new(1.0, p.text);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.input;
    w.open.weak_bg_fill = p.hover;
    w.open.bg_stroke = Stroke::new(1.0, p.accent);
    w.open.fg_stroke = Stroke::new(1.0, p.text);
    w.open.corner_radius = r;
}
