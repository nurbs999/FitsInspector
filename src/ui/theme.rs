//! Colors, fonts and egui visuals. Two palettes (light / dark); the image stage is always dark.
use egui::{vec2, Color32, FontData, FontDefinitions, FontFamily, FontId, Margin, Rounding, Stroke, TextStyle, Visuals};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub bg: Color32,
    pub surface: Color32,
    pub surface2: Color32,
    pub line: Color32,
    pub line2: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub text3: Color32,
    pub accent: Color32,
    pub accent_weak: Color32,
    pub on_accent: Color32,
    pub good: Color32,
    pub good_weak: Color32,
    pub bad: Color32,
    pub bad_weak: Color32,
    pub warn: Color32,
    pub warn_weak: Color32,
    pub hover: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    // Premultiplied for egui.
    Color32::from_rgba_premultiplied(
        (r as u16 * a as u16 / 255) as u8,
        (g as u16 * a as u16 / 255) as u8,
        (b as u16 * a as u16 / 255) as u8,
        a,
    )
}

pub const DARK: Palette = Palette {
    dark: true,
    bg: rgb(17, 18, 20),
    surface: rgb(24, 25, 28),
    surface2: rgb(32, 34, 38),
    line: rgb(42, 44, 49),
    line2: rgb(52, 55, 61),
    text: rgb(232, 233, 235),
    text2: rgb(163, 167, 174),
    text3: rgb(109, 113, 122),
    accent: rgb(91, 157, 255),
    accent_weak: rgba(91, 157, 255, 36),
    on_accent: rgb(11, 18, 32),
    good: rgb(62, 207, 142),
    good_weak: rgba(62, 207, 142, 36),
    bad: rgb(255, 92, 92),
    bad_weak: rgba(255, 92, 92, 36),
    warn: rgb(245, 181, 69),
    warn_weak: rgba(245, 181, 69, 36),
    hover: rgb(40, 42, 47),
};

pub const LIGHT: Palette = Palette {
    dark: false,
    bg: rgb(244, 245, 247),
    surface: rgb(255, 255, 255),
    surface2: rgb(240, 241, 244),
    line: rgb(227, 229, 234),
    line2: rgb(211, 214, 221),
    text: rgb(22, 24, 29),
    text2: rgb(84, 90, 102),
    text3: rgb(138, 144, 155),
    accent: rgb(47, 111, 224),
    accent_weak: rgba(47, 111, 224, 26),
    on_accent: rgb(255, 255, 255),
    good: rgb(20, 147, 92),
    good_weak: rgba(20, 147, 92, 26),
    bad: rgb(217, 54, 54),
    bad_weak: rgba(217, 54, 54, 22),
    warn: rgb(183, 121, 13),
    warn_weak: rgba(183, 121, 13, 28),
    hover: rgb(234, 236, 240),
};

/// The image stage and its floating overlays always use dark colors, so the stretch can be
/// judged the same way in both themes.
pub mod stage {
    use egui::Color32;
    pub const BG: Color32 = Color32::from_rgb(8, 9, 10);
    pub const OVERLAY: Color32 = Color32::from_rgba_premultiplied(17, 18, 20, 220);
    pub const OVERLAY_LINE: Color32 = Color32::from_rgb(48, 50, 56);
}

/// Stage overlays reuse the dark palette regardless of the app theme.
pub const STAGE: Palette = DARK;

pub fn palette(ctx: &egui::Context) -> Palette {
    if ctx.style().visuals.dark_mode {
        DARK
    } else {
        LIGHT
    }
}

pub const SEMIBOLD: &str = "semibold";

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Inter (regular + semibold) first, egui's bundled fonts as fallback for symbols and Greek.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts
        .font_data
        .insert("inter".into(), FontData::from_static(include_bytes!("../../assets/fonts/Inter-400.ttf")));
    fonts
        .font_data
        .insert("inter-semibold".into(), FontData::from_static(include_bytes!("../../assets/fonts/Inter-600.ttf")));

    let fallbacks: Vec<String> = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut prop = vec!["inter".to_string()];
    prop.extend(fallbacks.iter().cloned());
    fonts.families.insert(FontFamily::Proportional, prop);

    let mut semi = vec!["inter-semibold".to_string()];
    semi.extend(fallbacks);
    fonts.families.insert(FontFamily::Name(SEMIBOLD.into()), semi);

    ctx.set_fonts(fonts);
}

pub fn apply(ctx: &egui::Context, light: bool) {
    let p = if light { LIGHT } else { DARK };
    let mut v = if light { Visuals::light() } else { Visuals::dark() };

    v.panel_fill = p.surface;
    v.window_fill = p.surface;
    v.extreme_bg_color = p.surface2;
    v.faint_bg_color = p.surface2;
    v.code_bg_color = p.surface2;
    v.window_rounding = Rounding::same(12.0);
    v.window_stroke = Stroke::new(1.0_f32, p.line);
    v.menu_rounding = Rounding::same(8.0);
    v.window_shadow = egui::epaint::Shadow {
        offset: vec2(0.0, 12.0),
        blur: 32.0,
        spread: 0.0,
        color: Color32::from_black_alpha(if light { 40 } else { 160 }),
    };
    v.popup_shadow = egui::epaint::Shadow {
        offset: vec2(0.0, 6.0),
        blur: 16.0,
        spread: 0.0,
        color: Color32::from_black_alpha(if light { 30 } else { 140 }),
    };

    for (w, fill) in [
        (&mut v.widgets.inactive, p.surface2),
        (&mut v.widgets.hovered, p.hover),
        (&mut v.widgets.active, p.line),
        (&mut v.widgets.open, p.line),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0_f32, p.line2);
        w.fg_stroke = Stroke::new(1.0_f32, p.text);
        w.rounding = Rounding::same(6.0);
        w.expansion = 0.0;
    }
    v.widgets.noninteractive.bg_fill = p.surface;
    v.widgets.noninteractive.weak_bg_fill = p.surface;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.line);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text2);
    v.widgets.noninteractive.rounding = Rounding::same(6.0);

    v.selection.bg_fill = p.accent_weak;
    v.selection.stroke = Stroke::new(1.0_f32, p.accent);
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.bad;
    v.slider_trailing_fill = true;

    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.window_margin = Margin::same(18.0);
        s.spacing.menu_margin = Margin::same(6.0);
        s.spacing.interact_size = vec2(24.0, 28.0);
        s.spacing.scroll.bar_width = 6.0;
        s.spacing.scroll.floating = true;
        s.text_styles.insert(TextStyle::Heading, semibold(17.0));
        s.text_styles.insert(TextStyle::Body, regular(13.0));
        s.text_styles.insert(TextStyle::Button, regular(13.0));
        s.text_styles.insert(TextStyle::Small, regular(11.5));
        s.text_styles.insert(TextStyle::Monospace, FontId::monospace(12.0));
    });
}

/// The characteristic color of a filter (normalized key), or `None` for unknown / no filter.
/// SII is a dark red, Hα red, OIII teal, dual-band Hα/OIII magenta, L a neutral grey.
pub fn filter_hue(filter_key: &str) -> Option<(u8, u8, u8)> {
    let up = filter_key.to_uppercase();
    let has_ha = up.contains("HA") || up.contains("H-ALPHA");
    let has_oiii = up.contains("OIII") || up.contains("O3");
    let has_sii = up.contains("SII") || up.contains("S2");
    Some(if has_sii && has_oiii {
        (200, 110, 90) // dual-band SII/OIII
    } else if has_ha && has_oiii {
        (210, 90, 190) // dual-band Hα/OIII
    } else if has_sii {
        (170, 40, 55)
    } else if has_ha {
        (240, 70, 80)
    } else if has_oiii {
        (40, 190, 200)
    } else if up == "R" || up.contains("RED") {
        (255, 110, 100)
    } else if up == "G" || up.contains("GREEN") {
        (70, 200, 120)
    } else if up == "B" || up.contains("BLUE") {
        (100, 150, 255)
    } else if up == "L" || up.contains("LUM") || up.contains("CLEAR") {
        (200, 205, 215)
    } else {
        return None;
    })
}

/// A very faint wash of the filter's color, used behind filter groups in charts and the strip.
/// `on_dark` selects the strength for dark backgrounds.
pub fn filter_tint(filter_key: &str, on_dark: bool) -> Option<Color32> {
    let (r, g, b) = filter_hue(filter_key)?;
    // On dark backgrounds blend in gamma space (`rgba`): egui's unmultiplied constructor works in
    // linear space, which makes small alphas look several times stronger on dark colors.
    Some(if on_dark { rgba(r, g, b, 30) } else { Color32::from_rgba_unmultiplied(r, g, b, 30) })
}

/// (background, foreground) chip colors for a normalized filter key.
pub fn filter_colors(p: &Palette, filter_key: &str) -> (Color32, Color32) {
    let Some((r, g, b)) = filter_hue(filter_key) else {
        return (p.surface2, p.text2);
    };
    let fg = if p.dark {
        Color32::from_rgb(r.saturating_add(30), g.saturating_add(30), b.saturating_add(30))
    } else {
        Color32::from_rgb((r as u16 * 6 / 10) as u8, (g as u16 * 6 / 10) as u8, (b as u16 * 6 / 10) as u8)
    };
    (rgba(r, g, b, if p.dark { 40 } else { 32 }), fg)
}
