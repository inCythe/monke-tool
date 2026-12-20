//! Visual theme modelled on RoALT's design tokens:
//! monochrome dark ground, near-white accent, hairline white rings,
//! generous radii and Segoe UI / Consolas typography.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
};
use std::sync::Arc;

// -- ground / surfaces -------------------------------------------------
pub const GROUND: Color32 = Color32::from_rgb(0x0A, 0x0A, 0x0A);
pub const SURFACE_1: Color32 = Color32::from_rgb(0x12, 0x12, 0x12);
pub const SURFACE_2: Color32 = Color32::from_rgb(0x19, 0x19, 0x19);
pub const SURFACE_3: Color32 = Color32::from_rgb(0x22, 0x22, 0x22);
pub const ISLAND: Color32 = Color32::from_rgb(0x14, 0x14, 0x14);
pub const FLOAT: Color32 = Color32::from_rgb(0x16, 0x16, 0x16);

// -- text --------------------------------------------------------------
pub const FG: Color32 = Color32::from_rgb(0xED, 0xED, 0xED);
pub const FG_2: Color32 = Color32::from_rgb(0xB0, 0xB0, 0xB0);
pub const FG_3: Color32 = Color32::from_rgb(0x94, 0x94, 0x94);
pub const FG_DISABLED: Color32 = Color32::from_rgb(0x6A, 0x6A, 0x6A);

// -- accent (RoALT is monochrome: the accent is near-white) ------------
pub const ACCENT: Color32 = Color32::from_rgb(0xF5, 0xF5, 0xF5);
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x0A, 0x0A, 0x0A);

// -- semantic ----------------------------------------------------------
pub const OK: Color32 = Color32::from_rgb(0x4A, 0xDE, 0x80);
pub const INFO: Color32 = Color32::from_rgb(0x60, 0xA5, 0xFA);
pub const ATTENTION: Color32 = Color32::from_rgb(0xFB, 0x92, 0x3C);
pub const WARN: Color32 = Color32::from_rgb(0xFB, 0xBF, 0x24);
pub const ERR: Color32 = Color32::from_rgb(0xF8, 0x71, 0x71);

/// `--line: rgb(255 255 255 / 0.08)` — the hairline used on every surface.
pub const LINE: Color32 = Color32::from_rgba_premultiplied(20, 20, 20, 20);
pub const HOVER: Color32 = Color32::from_rgba_premultiplied(24, 24, 24, 24);
pub const SEL: Color32 = Color32::from_rgba_premultiplied(36, 36, 36, 36);

// -- metrics -----------------------------------------------------------
pub const R_XL: u8 = 22;
pub const R_LG: u8 = 18;
pub const R_MD: u8 = 12;
pub const R_SM: u8 = 10;
pub const R_XS: u8 = 6;
pub const TITLEBAR_H: f32 = 52.0;
pub const H_MD: f32 = 34.0;
pub const PAGE_PAD: i8 = 24;

/// Soft outer ring used by cards and the title-bar island.
pub fn ring() -> Stroke {
    Stroke::new(1.0, Color32::from_rgba_premultiplied(24, 24, 24, 24))
}

/// Tinted background for status pills: 14 % of the semantic colour.
// ---- spacing scale (4 px base) --------------------------------------
// Every gap/padding in the UI comes from here; no ad-hoc pixel values.
pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;
pub const S5: f32 = 24.0;
pub const S6: f32 = 32.0;

// ---- type scale ------------------------------------------------------
pub const MICRO: f32 = 11.0;
pub const META: f32 = 12.0;
pub const BODY: f32 = 13.0;
pub const SUBTITLE: f32 = 15.0;
pub const TITLE: f32 = 22.0;
pub const METRIC: f32 = 28.0;

/// Animation durations (seconds). Short and consistent, so nothing feels laggy.
pub const ANIM_FAST: f32 = 0.12;
pub const ANIM: f32 = 0.18;
pub const ANIM_SLOW: f32 = 0.28;

/// Gamma-correct blend between two colours.
pub fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

/// 0..1 ease-out, used for entrance animations.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn tint(color: Color32) -> Color32 {
    let f = |c: u8| ((c as f32) * 0.14) as u8;
    Color32::from_rgb(f(color.r()), f(color.g()), f(color.b()))
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    install_fonts(ctx);

    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, FontId::new(24.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(12.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
        ]
        .into();

        let v = &mut style.visuals;
        v.panel_fill = GROUND;
        v.window_fill = SURFACE_1;
        v.extreme_bg_color = Color32::from_rgb(0x0D, 0x0D, 0x0D);
        v.faint_bg_color = SURFACE_1;
        v.override_text_color = Some(FG);
        v.selection.bg_fill = Color32::from_rgb(0x33, 0x33, 0x33);
        v.selection.stroke = Stroke::new(1.0, FG);
        v.hyperlink_color = INFO;
        v.window_stroke = ring();
        v.window_corner_radius = CornerRadius::same(R_LG);
        v.menu_corner_radius = CornerRadius::same(R_MD);

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = SURFACE_1;
        w.noninteractive.weak_bg_fill = SURFACE_1;
        w.noninteractive.bg_stroke = ring();
        w.noninteractive.fg_stroke = Stroke::new(1.0, FG_3);
        w.noninteractive.corner_radius = CornerRadius::same(R_MD);

        w.inactive.bg_fill = SURFACE_2;
        w.inactive.weak_bg_fill = SURFACE_2;
        w.inactive.bg_stroke = ring();
        w.inactive.fg_stroke = Stroke::new(1.0, FG);
        w.inactive.corner_radius = CornerRadius::same(R_SM);

        w.hovered.bg_fill = SURFACE_3;
        w.hovered.weak_bg_fill = SURFACE_3;
        w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgba_premultiplied(34, 34, 34, 34));
        w.hovered.fg_stroke = Stroke::new(1.2, FG);
        w.hovered.corner_radius = CornerRadius::same(R_SM);

        w.active.bg_fill = Color32::from_rgb(0x2C, 0x2C, 0x2C);
        w.active.weak_bg_fill = Color32::from_rgb(0x2C, 0x2C, 0x2C);
        w.active.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x55, 0x55, 0x55));
        w.active.fg_stroke = Stroke::new(1.2, FG);
        w.active.corner_radius = CornerRadius::same(R_SM);

        w.open.bg_fill = SURFACE_3;
        w.open.weak_bg_fill = SURFACE_3;
        w.open.bg_stroke = ring();
        w.open.corner_radius = CornerRadius::same(R_SM);

        // Smooth default transitions for every built-in widget.
        style.animation_time = ANIM;
        // Labels are selectable by default; be explicit so text can be copied.
        style.interaction.selectable_labels = true;
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = H_MD;
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.menu_margin = egui::Margin::same(8);
    });
}

/// Load Segoe UI (proportional) and Consolas (monospace) when present.
/// Falls back to egui's bundled fonts on any other OS.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut loaded_any = false;

    let candidates: [(&str, &str, FontFamily); 2] = [
        ("segoe", r"C:\Windows\Fonts\segoeui.ttf", FontFamily::Proportional),
        ("consolas", r"C:\Windows\Fonts\consola.ttf", FontFamily::Monospace),
    ];

    for (name, path, family) in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(name.to_string(), Arc::new(FontData::from_owned(bytes)));
            if let Some(list) = fonts.families.get_mut(&family) {
                list.insert(0, name.to_string());
            }
            loaded_any = true;
        }
    }

    if loaded_any {
        ctx.set_fonts(fonts);
    }
}
