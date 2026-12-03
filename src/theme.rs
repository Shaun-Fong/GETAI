//! Visual language for Vic: colors, typography and shared measurements.

use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    Arc,
};

use egui::{
    Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, Style, ThemePreference, Vec2,
};

#[derive(Clone, Copy)]
struct Palette {
    bg: Color32,
    bg_footer: Color32,
    surface: Color32,
    surface_hover: Color32,
    surface_selected: Color32,
    surface_active_row: Color32,
    border: Color32,
    border_soft: Color32,
    border_strong: Color32,
    text: Color32,
    text_soft: Color32,
    text_secondary: Color32,
    text_muted: Color32,
    text_faint: Color32,
    accent: Color32,
    accent_hover: Color32,
    accent_pressed: Color32,
    accent_dim: Color32,
    accent_line: Color32,
    success: Color32,
    close_hover: Color32,
    control: Color32,
    control_hover: Color32,
    control_active: Color32,
}

const DARK: Palette = Palette {
    bg: Color32::from_rgb(0x0E, 0x10, 0x14),
    bg_footer: Color32::from_rgb(0x0C, 0x0E, 0x12),
    surface: Color32::from_rgb(0x14, 0x17, 0x1D),
    surface_hover: Color32::from_rgb(0x18, 0x1B, 0x22),
    surface_selected: Color32::from_rgb(0x1A, 0x1D, 0x25),
    surface_active_row: Color32::from_rgb(0x18, 0x14, 0x18),
    border: Color32::from_rgb(0x27, 0x2B, 0x34),
    border_soft: Color32::from_rgb(0x1B, 0x1F, 0x27),
    border_strong: Color32::from_rgb(0x32, 0x37, 0x42),
    text: Color32::from_rgb(0xF1, 0xF3, 0xF7),
    text_soft: Color32::from_rgb(0xC7, 0xCC, 0xD6),
    text_secondary: Color32::from_rgb(0xA2, 0xA9, 0xB6),
    text_muted: Color32::from_rgb(0x72, 0x79, 0x87),
    text_faint: Color32::from_rgb(0x4D, 0x54, 0x61),
    accent: Color32::from_rgb(0xF2, 0x55, 0x5F),
    accent_hover: Color32::from_rgb(0xFF, 0x6A, 0x74),
    accent_pressed: Color32::from_rgb(0xD9, 0x43, 0x4D),
    accent_dim: Color32::from_rgb(0x2B, 0x17, 0x1B),
    accent_line: Color32::from_rgb(0x6B, 0x2A, 0x31),
    success: Color32::from_rgb(0x62, 0xCE, 0x90),
    close_hover: Color32::from_rgb(0xD9, 0x3B, 0x45),
    control: Color32::from_rgb(0x2A, 0x2E, 0x38),
    control_hover: Color32::from_rgb(0x38, 0x3D, 0x49),
    control_active: Color32::from_rgb(0x47, 0x4D, 0x5A),
};

const LIGHT: Palette = Palette {
    bg: Color32::from_rgb(0xF4, 0xF5, 0xF7),
    bg_footer: Color32::from_rgb(0xEC, 0xEE, 0xF2),
    surface: Color32::from_rgb(0xE7, 0xE9, 0xEE),
    surface_hover: Color32::from_rgb(0xE3, 0xE6, 0xEC),
    surface_selected: Color32::from_rgb(0xDD, 0xE1, 0xE8),
    surface_active_row: Color32::from_rgb(0xFB, 0xED, 0xEF),
    border: Color32::from_rgb(0xD2, 0xD7, 0xDF),
    border_soft: Color32::from_rgb(0xE4, 0xE7, 0xEC),
    border_strong: Color32::from_rgb(0xB5, 0xBC, 0xC7),
    text: Color32::from_rgb(0x17, 0x1A, 0x20),
    text_soft: Color32::from_rgb(0x30, 0x36, 0x41),
    text_secondary: Color32::from_rgb(0x4E, 0x57, 0x65),
    text_muted: Color32::from_rgb(0x68, 0x72, 0x81),
    text_faint: Color32::from_rgb(0x8A, 0x94, 0xA2),
    accent: Color32::from_rgb(0xD9, 0x3B, 0x45),
    accent_hover: Color32::from_rgb(0xC9, 0x31, 0x3C),
    accent_pressed: Color32::from_rgb(0xB8, 0x28, 0x33),
    accent_dim: Color32::from_rgb(0xFB, 0xE7, 0xE9),
    accent_line: Color32::from_rgb(0xE7, 0xA5, 0xAA),
    success: Color32::from_rgb(0x1F, 0x8A, 0x55),
    close_hover: Color32::from_rgb(0xC9, 0x30, 0x3B),
    control: Color32::from_rgb(0xCD, 0xD2, 0xDB),
    control_hover: Color32::from_rgb(0xD5, 0xDA, 0xE2),
    control_active: Color32::from_rgb(0xC3, 0xC9, 0xD3),
};

static LIGHT_THEME: AtomicBool = AtomicBool::new(false);

fn palette() -> &'static Palette {
    if LIGHT_THEME.load(Ordering::Relaxed) {
        &LIGHT
    } else {
        &DARK
    }
}

pub fn is_light() -> bool {
    LIGHT_THEME.load(Ordering::Relaxed)
}

pub fn set_light(light: bool) {
    LIGHT_THEME.store(light, Ordering::Relaxed);
}

macro_rules! color_accessors {
    ($($name:ident),+ $(,)?) => {
        $(
            pub fn $name() -> Color32 {
                palette().$name
            }
        )+
    };
}

color_accessors!(
    bg,
    bg_footer,
    surface,
    surface_hover,
    surface_selected,
    surface_active_row,
    border,
    border_soft,
    border_strong,
    text,
    text_soft,
    text_secondary,
    text_muted,
    text_faint,
    accent,
    accent_hover,
    accent_pressed,
    accent_dim,
    accent_line,
    success,
    close_hover,
    control,
);

/// The whole launcher is designed at 1180×780 points, then displayed at 80%.
pub const UI_SCALE: f32 = 0.8;

static FONT_SCALE_MILLI: AtomicU32 = AtomicU32::new(1200);

/// Sets the user-adjustable font multiplier used by all typography helpers.
pub fn set_font_scale(scale: f32) {
    let value = (scale.clamp(0.85, 1.35) * 1000.0).round() as u32;
    FONT_SCALE_MILLI.store(value, Ordering::Relaxed);
}

pub fn font_scale() -> f32 {
    FONT_SCALE_MILLI.load(Ordering::Relaxed) as f32 / 1000.0
}

fn scaled(size: f32) -> f32 {
    size * font_scale()
}

pub const HEADER_H: f32 = 104.0;
pub const SIDEBAR_W: f32 = 350.0;
pub const LAUNCH_H: f32 = 100.0;
pub const CONTENT_PAD: f32 = 38.0;
pub const DETAIL_HEADER_H: f32 = 174.0;

const STRONG_FAMILY: &str = "Vic Strong";

pub fn regular(size: f32) -> FontId {
    FontId::proportional(scaled(size))
}

pub fn strong(size: f32) -> FontId {
    FontId::new(scaled(size), FontFamily::Name(STRONG_FAMILY.into()))
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(scaled(size))
}

pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    set_light(false);
    ctx.set_theme(ThemePreference::Dark);
    apply_style(ctx);
}

/// Switch every custom-painted surface and the native widget style at once.
pub fn set_mode(ctx: &egui::Context, light: bool) {
    set_light(light);
    ctx.set_theme(if light {
        ThemePreference::Light
    } else {
        ThemePreference::Dark
    });
    apply_style(ctx);
    ctx.request_repaint();
}

fn apply_style(ctx: &egui::Context) {
    let p = palette();
    let mut style: Style = (*ctx.global_style()).clone();
    let mut visuals = if is_light() {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };

    visuals.panel_fill = p.bg;
    visuals.window_fill = p.bg;
    visuals.extreme_bg_color = p.surface;
    visuals.faint_bg_color = p.surface_hover;
    visuals.code_bg_color = p.surface;
    visuals.override_text_color = Some(p.text);
    visuals.window_corner_radius = 0.into();
    visuals.menu_corner_radius = 0.into();
    visuals.window_stroke = Stroke::new(1.0, p.border);
    visuals.selection.bg_fill = p.accent_dim;
    visuals.selection.stroke = Stroke::new(1.0, p.accent);
    visuals.hyperlink_color = p.accent;
    visuals.text_cursor.stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.noninteractive.bg_fill = p.bg;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border_soft);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_secondary);
    visuals.widgets.inactive.bg_fill = p.control;
    visuals.widgets.inactive.weak_bg_fill = p.control;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_soft);
    visuals.widgets.hovered.bg_fill = p.control_hover;
    visuals.widgets.hovered.weak_bg_fill = p.control_hover;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text);
    visuals.widgets.active.bg_fill = p.control_active;
    visuals.widgets.active.weak_bg_fill = p.control_active;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, p.text);

    style.visuals = visuals;
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.interact_size = Vec2::new(32.0, 32.0);
    style.spacing.scroll.floating = true;
    style.spacing.scroll.bar_width = 4.0;
    style.spacing.scroll.floating_width = 4.0;
    style.spacing.scroll.floating_allocated_width = 0.0;
    style.spacing.scroll.bar_inner_margin = 2.0;
    style.spacing.scroll.bar_outer_margin = 1.0;
    style.animation_time = 0.14;

    ctx.set_global_style(style);
}

pub fn tint(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

pub fn mix(from: Color32, to: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color32::from_rgb(
        lerp(from.r(), to.r()),
        lerp(from.g(), to.g()),
        lerp(from.b(), to.b()),
    )
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let loaded = load_platform_fonts(&mut fonts);

    let mut proportional = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for name in loaded.regular.iter().rev() {
        proportional.insert(0, name.clone());
    }
    fonts
        .families
        .insert(FontFamily::Proportional, proportional.clone());

    let mut monospace = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    for name in loaded.mono.iter().rev() {
        monospace.insert(0, name.clone());
    }
    fonts.families.insert(FontFamily::Monospace, monospace);

    let mut strong_family = loaded.strong.clone();
    strong_family.extend(proportional);
    fonts
        .families
        .insert(FontFamily::Name(STRONG_FAMILY.into()), strong_family);

    ctx.set_fonts(fonts);
}

#[derive(Default)]
struct LoadedFonts {
    regular: Vec<String>,
    strong: Vec<String>,
    mono: Vec<String>,
}

fn read_font(fonts: &mut FontDefinitions, name: &str, path: &str, index: u32) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let data = FontData::from_blob(Arc::new(bytes), index);
    fonts.font_data.insert(name.to_owned(), Arc::new(data));
    true
}

#[cfg(target_os = "windows")]
fn load_platform_fonts(fonts: &mut FontDefinitions) -> LoadedFonts {
    let mut loaded = LoadedFonts::default();

    if read_font(fonts, "Vic Sans", r"C:\Windows\Fonts\segoeui.ttf", 0) {
        loaded.regular.push("Vic Sans".to_owned());
    }
    if read_font(fonts, "Vic Sans CJK", r"C:\Windows\Fonts\msyh.ttc", 0) {
        loaded.regular.push("Vic Sans CJK".to_owned());
    }
    if read_font(fonts, "Vic Strong Sans", r"C:\Windows\Fonts\seguisb.ttf", 0) {
        loaded.strong.push("Vic Strong Sans".to_owned());
    }
    if read_font(
        fonts,
        "Vic Strong Sans CJK",
        r"C:\Windows\Fonts\msyhbd.ttc",
        0,
    ) {
        loaded.strong.push("Vic Strong Sans CJK".to_owned());
    }
    if read_font(fonts, "Vic Mono", r"C:\Windows\Fonts\consola.ttf", 0) {
        loaded.mono.push("Vic Mono".to_owned());
    }

    loaded
}

#[cfg(target_os = "macos")]
fn load_platform_fonts(fonts: &mut FontDefinitions) -> LoadedFonts {
    let mut loaded = LoadedFonts::default();

    if read_font(fonts, "Vic Sans", "/System/Library/Fonts/SFNS.ttf", 0) {
        loaded.regular.push("Vic Sans".to_owned());
        loaded.strong.push("Vic Sans".to_owned());
    } else if read_font(fonts, "Vic Sans", "/System/Library/Fonts/Helvetica.ttc", 0) {
        loaded.regular.push("Vic Sans".to_owned());
        loaded.strong.push("Vic Sans".to_owned());
    }

    if read_font(
        fonts,
        "Vic Sans CJK",
        "/System/Library/Fonts/PingFang.ttc",
        0,
    ) {
        loaded.regular.push("Vic Sans CJK".to_owned());
        loaded.strong.push("Vic Sans CJK".to_owned());
    }

    if read_font(fonts, "Vic Mono", "/System/Library/Fonts/SFNSMono.ttf", 0) {
        loaded.mono.push("Vic Mono".to_owned());
    }

    loaded
}

#[cfg(all(unix, not(target_os = "macos")))]
fn load_platform_fonts(fonts: &mut FontDefinitions) -> LoadedFonts {
    let mut loaded = LoadedFonts::default();

    for path in [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
    ] {
        if read_font(fonts, "Vic Sans", path, 0) {
            loaded.regular.push("Vic Sans".to_owned());
            break;
        }
    }

    for path in [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJKsc-Regular.otf",
    ] {
        if read_font(fonts, "Vic Sans CJK", path, 0) {
            loaded.regular.push("Vic Sans CJK".to_owned());
            break;
        }
    }

    for path in [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    ] {
        if read_font(fonts, "Vic Strong Sans", path, 0) {
            loaded.strong.push("Vic Strong Sans".to_owned());
            break;
        }
    }

    for path in [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Bold.ttc",
    ] {
        if read_font(fonts, "Vic Strong Sans CJK", path, 0) {
            loaded.strong.push("Vic Strong Sans CJK".to_owned());
            break;
        }
    }

    for path in [
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
    ] {
        if read_font(fonts, "Vic Mono", path, 0) {
            loaded.mono.push("Vic Mono".to_owned());
            break;
        }
    }

    loaded
}
