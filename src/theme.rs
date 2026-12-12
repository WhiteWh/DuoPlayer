//! Colours, fonts and the egui style of the app.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle, vec2,
};

// Neutral, near-monochrome UI; the only saturated colours are the two slots.
pub const BG: Color32 = Color32::from_rgb(0x09, 0x0B, 0x0F);
pub const PANEL: Color32 = Color32::from_rgb(0x12, 0x15, 0x1B);
pub const CARD: Color32 = Color32::from_rgb(0x18, 0x1C, 0x24);
pub const FIELD: Color32 = Color32::from_rgb(0x21, 0x26, 0x30);
pub const FIELD_HOVER: Color32 = Color32::from_rgb(0x2A, 0x30, 0x3C);
pub const FIELD_ACTIVE: Color32 = Color32::from_rgb(0x34, 0x3B, 0x4A);
pub const BORDER: Color32 = Color32::from_rgb(0x25, 0x2A, 0x35);
pub const TRACK: Color32 = Color32::from_rgb(0x2A, 0x2F, 0x3B);
pub const TEXT: Color32 = Color32::from_rgb(0xE9, 0xEB, 0xF0);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x95, 0x9C, 0xAB);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x62, 0x69, 0x78);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x6B);
pub const SUCCESS: Color32 = Color32::from_rgb(0x4C, 0xD0, 0x7D);

/// Neutral accent for toggles that are on (not tied to a slot).
pub const ACCENT: Color32 = Color32::from_rgb(0x7C, 0xA8, 0xFF);
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xB9, 0xD0, 0xFF);
pub const SLOT_COLORS: [Color32; 2] = [Color32::from_rgb(0x4C, 0x9B, 0xFF), Color32::from_rgb(0xFF, 0x9F, 0x43)];
pub const SLOT_NAMES: [&str; 2] = ["A", "B"];

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

fn system_font(names: &[&str]) -> Option<Vec<u8>> {
    let windir = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    let dir = std::path::Path::new(&windir).join("Fonts");
    names.iter().find_map(|n| std::fs::read(dir.join(n)).ok())
}

/// The app's fonts: Segoe UI when the system has it. Also used to draw text comments into
/// exported videos, so they look as on screen.
pub fn font_definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut proportional = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if let Some(data) = system_font(&["segoeui.ttf"]) {
        fonts.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(data)));
        proportional.insert(0, "segoe".into());
    }
    let mut semibold_fam = proportional.clone();
    if let Some(data) = system_font(&["seguisb.ttf", "segoeuib.ttf"]) {
        fonts.font_data.insert("segoe-sb".into(), Arc::new(FontData::from_owned(data)));
        semibold_fam.insert(0, "segoe-sb".into());
    }
    fonts.families.insert(FontFamily::Proportional, proportional);
    fonts.families.insert(FontFamily::Name("semibold".into()), semibold_fam);
    fonts
}

pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions());

    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, regular(12.0)),
            (TextStyle::Body, regular(14.0)),
            (TextStyle::Button, regular(14.0)),
            (TextStyle::Heading, semibold(18.0)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();

        let s = &mut style.spacing;
        s.item_spacing = vec2(8.0, 6.0);
        s.button_padding = vec2(10.0, 4.0);
        s.interact_size = vec2(32.0, 28.0);
        s.window_margin = Margin::same(12);
        s.menu_margin = Margin::same(6);

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = PANEL;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        v.extreme_bg_color = Color32::from_rgb(0x0F, 0x12, 0x17);
        v.faint_bg_color = CARD;
        v.override_text_color = None;
        v.hyperlink_color = TEXT;
        v.error_fg_color = DANGER;
        v.selection.bg_fill = Color32::from_rgb(0x3A, 0x45, 0x5C);
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.slider_trailing_fill = true;

        let radius = CornerRadius::same(6);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = CARD;
        w.noninteractive.weak_bg_fill = CARD;
        w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_DIM);
        w.noninteractive.corner_radius = radius;

        for (wv, fill) in [
            (&mut w.inactive, FIELD),
            (&mut w.hovered, FIELD_HOVER),
            (&mut w.active, FIELD_ACTIVE),
            (&mut w.open, FIELD_HOVER),
        ] {
            wv.bg_fill = fill;
            wv.weak_bg_fill = fill;
            wv.bg_stroke = Stroke::NONE;
            wv.fg_stroke = Stroke::new(1.5, TEXT);
            wv.corner_radius = radius;
            wv.expansion = 0.0;
        }
        w.inactive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(0xCF, 0xD3, 0xDC));
    });
}
