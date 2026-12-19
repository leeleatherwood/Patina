//! Look and feel: a restrained desktop theme (dark and light), the system UI font, and the
//! colour scales tables use.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Theme, Visuals};
use std::sync::Arc;

/// Every colour the app paints with, for one theme.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    /// Window and side panels.
    pub panel: Color32,
    /// Where documents (table editors) sit.
    pub editor: Color32,
    /// Headers, toolbars, raised surfaces.
    pub surface: Color32,
    pub surface_hi: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_weak: Color32,
    pub accent: Color32,
    pub accent_fill: Color32,
    /// Marks a cell that differs from the loaded calibration.
    pub modified: Color32,
    pub error: Color32,
    /// Value scale for table cells: low to high, one hue.
    pub ramp: [Color32; 2],
    /// Change scale: lower, higher (around no fill).
    pub lower: Color32,
    pub higher: Color32,
}

pub const DARK: Palette = Palette {
    dark: true,
    panel: Color32::from_rgb(0x1f, 0x20, 0x23),
    editor: Color32::from_rgb(0x18, 0x19, 0x1b),
    surface: Color32::from_rgb(0x2a, 0x2c, 0x30),
    surface_hi: Color32::from_rgb(0x33, 0x36, 0x3b),
    border: Color32::from_rgb(0x3a, 0x3d, 0x42),
    text: Color32::from_rgb(0xdf, 0xe1, 0xe5),
    text_weak: Color32::from_rgb(0x8e, 0x92, 0x99),
    accent: Color32::from_rgb(0x4a, 0x8f, 0xe7),
    accent_fill: Color32::from_rgba_premultiplied(0x1c, 0x37, 0x5a, 0x90),
    modified: Color32::from_rgb(0xe0, 0xa1, 0x3a),
    error: Color32::from_rgb(0xe5, 0x5b, 0x52),
    ramp: [Color32::from_rgb(0x22, 0x27, 0x2f), Color32::from_rgb(0x2f, 0x5f, 0x9e)],
    lower: Color32::from_rgb(0x2a, 0x55, 0x8c),
    higher: Color32::from_rgb(0x8c, 0x3a, 0x33),
};

pub const LIGHT: Palette = Palette {
    dark: false,
    panel: Color32::from_rgb(0xf3, 0xf4, 0xf6),
    editor: Color32::from_rgb(0xff, 0xff, 0xff),
    surface: Color32::from_rgb(0xe9, 0xeb, 0xee),
    surface_hi: Color32::from_rgb(0xdd, 0xe0, 0xe5),
    border: Color32::from_rgb(0xcf, 0xd3, 0xd9),
    text: Color32::from_rgb(0x1d, 0x1f, 0x23),
    text_weak: Color32::from_rgb(0x6a, 0x6f, 0x78),
    accent: Color32::from_rgb(0x1f, 0x6f, 0xd6),
    accent_fill: Color32::from_rgba_premultiplied(0x9c, 0xc3, 0xf2, 0x80),
    modified: Color32::from_rgb(0xc2, 0x7c, 0x0e),
    error: Color32::from_rgb(0xc6, 0x32, 0x2b),
    ramp: [Color32::from_rgb(0xf7, 0xf9, 0xfc), Color32::from_rgb(0xa9, 0xc8, 0xee)],
    lower: Color32::from_rgb(0xb4, 0xd0, 0xf3),
    higher: Color32::from_rgb(0xf3, 0xbf, 0xb6),
};

impl Palette {
    pub fn of(dark: bool) -> Self {
        if dark { DARK } else { LIGHT }
    }

    /// Cell fill for a value at `t` in 0..=1 along the table's range.
    pub fn value(&self, t: f32) -> Color32 {
        lerp(self.ramp[0], self.ramp[1], t.clamp(0.0, 1.0))
    }

    /// Cell fill for a change: `t` in -1..=1, 0 = unchanged (no fill).
    pub fn change(&self, t: f32) -> Option<Color32> {
        if t.abs() < 1e-6 {
            return None;
        }
        let to = if t > 0.0 { self.higher } else { self.lower };
        // Even the smallest change is visible.
        Some(lerp(self.editor, to, 0.3 + 0.7 * t.abs().min(1.0)))
    }
}

pub fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Font family for headings and emphasis.
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn body(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, semibold())
}

/// Use the system UI font where there is one (Segoe UI on Windows); egui's own otherwise.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let candidates: &[(&str, &[&str])] = &[
        ("ui", &["C:/Windows/Fonts/segoeui.ttf", "/System/Library/Fonts/SFNS.ttf", "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"]),
        ("ui-semibold", &["C:/Windows/Fonts/seguisb.ttf", "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf"]),
        ("mono", &["C:/Windows/Fonts/CascadiaMono.ttf", "C:/Windows/Fonts/consola.ttf"]),
    ];
    let mut loaded = std::collections::HashSet::new();
    for (name, paths) in candidates {
        if let Some(bytes) = paths.iter().find_map(|p| std::fs::read(p).ok()) {
            fonts.font_data.insert((*name).to_string(), Arc::new(FontData::from_owned(bytes)));
            loaded.insert(*name);
        }
    }
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    if loaded.contains("ui") {
        prop.insert(0, "ui".into());
    }
    let fallback = prop.clone();
    let mut semi = fallback.clone();
    if loaded.contains("ui-semibold") {
        semi.insert(0, "ui-semibold".into());
    }
    fonts.families.insert(semibold(), semi);
    if loaded.contains("mono") {
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "mono".into());
    }
    ctx.set_fonts(fonts);
}

/// Apply the palette to egui's widgets.
pub fn apply(ctx: &egui::Context, p: &Palette) {
    let mut v = if p.dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = p.panel;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.editor;
    v.faint_bg_color = p.surface;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(6);
    v.menu_corner_radius = CornerRadius::same(5);
    v.window_shadow = Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(if p.dark { 110 } else { 40 }) };
    v.popup_shadow = Shadow { offset: [0, 3], blur: 10, spread: 0, color: Color32::from_black_alpha(if p.dark { 100 } else { 35 }) };
    v.selection.bg_fill = p.accent_fill;
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.hyperlink_color = p.accent;
    v.error_fg_color = p.error;
    v.warn_fg_color = p.modified;
    v.override_text_color = None;

    let r = CornerRadius::same(4);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = p.surface;
    w.inactive.weak_bg_fill = p.surface;
    w.inactive.bg_stroke = Stroke::new(1.0, p.border);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = p.surface_hi;
    w.hovered.weak_bg_fill = p.surface_hi;
    w.hovered.bg_stroke = Stroke::new(1.0, p.text_weak);
    w.hovered.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = p.surface_hi;
    w.active.weak_bg_fill = p.surface_hi;
    w.active.bg_stroke = Stroke::new(1.0, p.accent);
    w.active.fg_stroke = Stroke::new(1.0, p.text);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;
    w.open.bg_fill = p.surface_hi;
    w.open.weak_bg_fill = p.surface_hi;
    w.open.bg_stroke = Stroke::new(1.0, p.border);
    w.open.fg_stroke = Stroke::new(1.0, p.text);
    w.open.corner_radius = r;

    let theme = if p.dark { Theme::Dark } else { Theme::Light };
    ctx.set_visuals_of(theme, v);
    ctx.set_theme(theme);
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, body(11.5)),
            (TextStyle::Body, body(13.5)),
            (TextStyle::Button, body(13.5)),
            (TextStyle::Heading, strong(17.0)),
            (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(8.0, 5.0);
        s.spacing.button_padding = egui::vec2(9.0, 3.0);
        s.spacing.interact_size.y = 24.0;
        s.spacing.menu_margin = Margin::same(6);
        s.spacing.window_margin = Margin::same(10);
        s.spacing.indent = 14.0;
    });
}
