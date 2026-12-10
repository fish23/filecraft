//! Colour themes in the Craft token format (D-24): FileCraft's own theme plus the Craft themes
//! harvested as data. Every theme has a light and/or dark token set; the user picks the theme and
//! the mode (system, dark, light) independently.

use egui::Color32;
use serde_json::Value;

/// FileCraft's own theme: dark from the approved mockup, light derived from it.
pub const FILECRAFT_THEME: &str = include_str!("../themes/filecraft.json");

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ModePref {
    #[default]
    System,
    Dark,
    Light,
}

/// The colours the frontend paints with, resolved for one mode.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Palette {
    pub dark: bool,
    /// Window background between the cards.
    pub background: Color32,
    /// Menu bar, status line, key bar.
    pub chrome: Color32,
    /// Panel cards and file lists.
    pub panel: Color32,
    /// Fields: the path box, key badges.
    pub sunken: Color32,
    pub border: Color32,
    pub divider: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    /// The row under the cursor, and the text on it (`text` or `on_accent`, whichever reads better).
    pub selected: Color32,
    pub selected_text: Color32,
    pub accent: Color32,
    pub accent_border: Color32,
    pub accent_soft: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub on_accent: Color32,
    pub bad: Color32,
    pub warn: Color32,
    pub good: Color32,
    pub info: Color32,
    /// Every other row, a faint step from `panel`.
    pub row_alt: Color32,
}

pub struct ThemeInfo {
    pub id: String,
    pub name: String,
    pub has_dark: bool,
    pub has_light: bool,
    json: Value,
}

fn hex(s: &str) -> Option<Color32> {
    let s = s.strip_prefix('#')?;
    let b = |i: usize| u8::from_str_radix(s.get(i..i + 2)?, 16).ok();
    match s.len() {
        6 => Some(Color32::from_rgb(b(0)?, b(2)?, b(4)?)),
        8 => Some(Color32::from_rgba_unmultiplied(b(0)?, b(2)?, b(4)?, b(6)?)),
        _ => None,
    }
}

/// Opaque `top` over `base` (the Craft soft accents are translucent).
fn over(base: Color32, top: Color32) -> Color32 {
    let a = f32::from(top.a()) / 255.0;
    let mix = |x: u8, y: u8| (f32::from(x) * (1.0 - a) + f32::from(y) * a).round() as u8;
    Color32::from_rgb(mix(base.r(), top.r()), mix(base.g(), top.g()), mix(base.b(), top.b()))
}

fn luminance(c: Color32) -> f32 {
    let ch = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
}

/// WCAG contrast ratio.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Moves `fg` towards white or black (away from `bg`) until it reaches `min` contrast, like the
/// contrast pass of Craft's theme derivation ("standard" intent).
fn ensure_contrast(fg: Color32, bg: Color32, min: f32) -> Color32 {
    if contrast(fg, bg) >= min {
        return fg;
    }
    let target = if luminance(bg) < 0.18 { Color32::WHITE } else { Color32::BLACK };
    (1..=20).map(|i| blend(fg, target, i as f32 / 20.0)).find(|c| contrast(*c, bg) >= min).unwrap_or(target)
}

fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let mix = |x: u8, y: u8| (f32::from(x) * (1.0 - t) + f32::from(y) * t).round() as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

impl ThemeInfo {
    pub fn parse(text: &str) -> Option<ThemeInfo> {
        let json: Value = serde_json::from_str(text).ok()?;
        let variants = json["variants"].as_str().unwrap_or("both");
        Some(ThemeInfo {
            id: json["id"].as_str()?.to_owned(),
            name: json["name"].as_str().unwrap_or("?").to_owned(),
            has_dark: variants != "light" && json["dark"].is_object(),
            has_light: variants != "dark" && json["light"].is_object(),
            json,
        })
    }

    pub fn has(&self, dark: bool) -> bool {
        if dark { self.has_dark } else { self.has_light }
    }

    /// One token of the given mode: the mode's own value, references `{token}` followed.
    fn token(&self, dark: bool, name: &str) -> Option<Color32> {
        let set = &self.json[if dark { "dark" } else { "light" }];
        let mut v = set.get(name)?.as_str()?;
        for _ in 0..4 {
            match v.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                Some(r) => v = set.get(r)?.as_str()?,
                None => break,
            }
        }
        hex(v)
    }

    fn seed(&self, dark: bool, path: &[&str]) -> Option<Color32> {
        let mode = &self.json[if dark { "dark" } else { "light" }]["seeds"];
        let pick = |root: &Value| path.iter().fold(root, |v, k| &v[*k]).as_str().and_then(hex);
        pick(mode).or_else(|| pick(&self.json["seeds"]))
    }

    /// The palette for a mode. Tokens a theme leaves out come from `fallback` (FileCraft's own
    /// theme in the same mode), so every harvested theme is usable as is.
    pub fn palette(&self, dark: bool, fallback: &Palette) -> Option<Palette> {
        if !self.has(dark) {
            return None;
        }
        let t = |n: &str| self.token(dark, n);
        let background = t("surface.background").unwrap_or(fallback.background);
        let panel = t("surface.panel").unwrap_or(fallback.panel);
        let accent = t("accent.solid").or_else(|| self.seed(dark, &["accent"])).unwrap_or(fallback.accent);
        let text = ensure_contrast(t("text.normal").unwrap_or(fallback.text), panel, 4.5);
        let soft = t("accent.soft").map(|c| over(panel, c)).unwrap_or_else(|| blend(panel, accent, 0.25));
        let selected = t("state.selected").map(|c| over(panel, c)).unwrap_or(soft);
        let on_accent = t("text.on_accent").unwrap_or(Color32::WHITE);
        let selected_text = if contrast(text, selected) >= contrast(on_accent, selected) { text } else { on_accent };
        Some(Palette {
            dark,
            background,
            chrome: t("surface.chrome").unwrap_or_else(|| blend(background, panel, 0.6)),
            panel,
            sunken: t("surface.sunken").map(|c| over(panel, c)).unwrap_or(fallback.sunken),
            border: t("line.border").map(|c| over(panel, c)).unwrap_or(fallback.border),
            divider: t("line.divider").map(|c| over(panel, c)).unwrap_or(fallback.divider),
            hover: t("state.hover").map(|c| over(panel, c)).unwrap_or_else(|| blend(panel, text, 0.06)),
            pressed: t("state.pressed").map(|c| over(panel, c)).unwrap_or_else(|| blend(panel, text, 0.1)),
            selected,
            selected_text,
            accent,
            accent_border: t("accent.border").map(|c| over(panel, c)).unwrap_or_else(|| blend(panel, accent, 0.55)),
            accent_soft: soft,
            text,
            muted: ensure_contrast(t("text.muted").unwrap_or(text), panel, 4.5),
            faint: ensure_contrast(t("text.faint").unwrap_or_else(|| blend(text, panel, 0.4)), panel, 3.0),
            on_accent,
            bad: t("status.bad.fg").or_else(|| self.seed(dark, &["status", "bad"])).unwrap_or(fallback.bad),
            warn: t("status.warn.fg").or_else(|| self.seed(dark, &["status", "warn"])).unwrap_or(fallback.warn),
            good: self.seed(dark, &["status", "good"]).unwrap_or(fallback.good),
            info: self.seed(dark, &["status", "info"]).unwrap_or(fallback.info),
            row_alt: blend(panel, text, if dark { 0.025 } else { 0.03 }),
        })
    }
}

/// FileCraft's theme first, then the harvested Craft themes in their upstream order.
pub fn themes() -> Vec<ThemeInfo> {
    std::iter::once(FILECRAFT_THEME).chain(fc_craft_assets::THEMES.iter().map(|(_, t)| *t)).filter_map(ThemeInfo::parse).collect()
}

/// FileCraft's own palette for a mode (it has both; the fallback for every other theme).
pub fn base_palette(dark: bool) -> Palette {
    let base = ThemeInfo::parse(FILECRAFT_THEME).expect("FileCraft's theme parses");
    let seed = Palette {
        dark,
        background: Color32::BLACK,
        chrome: Color32::BLACK,
        panel: Color32::BLACK,
        sunken: Color32::BLACK,
        border: Color32::GRAY,
        divider: Color32::GRAY,
        hover: Color32::BLACK,
        pressed: Color32::BLACK,
        selected: Color32::BLUE,
        selected_text: Color32::WHITE,
        accent: Color32::BLUE,
        accent_border: Color32::BLUE,
        accent_soft: Color32::BLUE,
        text: Color32::WHITE,
        muted: Color32::WHITE,
        faint: Color32::GRAY,
        on_accent: Color32::WHITE,
        bad: Color32::RED,
        warn: Color32::YELLOW,
        good: Color32::GREEN,
        info: Color32::BLUE,
        row_alt: Color32::BLACK,
    };
    base.palette(dark, &seed).expect("FileCraft's theme has both modes")
}

/// Applies a palette to egui's widgets (buttons, menus, text fields, dialogs).
pub fn apply(ctx: &egui::Context, p: &Palette) {
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.override_text_color = Some(p.text);
    v.panel_fill = p.chrome;
    v.window_fill = p.panel;
    v.window_stroke = egui::Stroke::new(1.0, p.border);
    v.extreme_bg_color = p.sunken;
    v.faint_bg_color = p.row_alt;
    v.code_bg_color = p.sunken;
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.bad;
    v.selection.bg_fill = p.selected;
    v.selection.stroke = egui::Stroke::new(1.0, p.accent);
    let r = egui::CornerRadius::same(6);
    v.window_corner_radius = egui::CornerRadius::same(10);
    v.menu_corner_radius = egui::CornerRadius::same(8);
    for (w, fill, stroke) in [
        (&mut v.widgets.noninteractive, p.panel, p.divider),
        (&mut v.widgets.inactive, p.sunken, p.border),
        (&mut v.widgets.hovered, p.hover, p.accent_border),
        (&mut v.widgets.active, p.pressed, p.accent),
        (&mut v.widgets.open, p.pressed, p.accent_border),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = egui::Stroke::new(1.0, stroke);
        w.corner_radius = r;
        w.fg_stroke.color = p.text;
    }
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_stroke = egui::Stroke::NONE;
    ctx.set_visuals(v);
}

/// Inter (proportional, D-24) before the default faces; Hack stays monospace.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("Inter".into(), std::sync::Arc::new(egui::FontData::from_static(fc_craft_assets::INTER_REGULAR)));
    fonts.font_data.insert("Inter-SemiBold".into(), std::sync::Arc::new(egui::FontData::from_static(fc_craft_assets::INTER_SEMIBOLD)));
    if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        list.insert(0, "Inter".into());
    }
    let mut strong = vec!["Inter-SemiBold".to_owned()];
    strong.extend(fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(egui::FontFamily::Name("strong".into()), strong);
    ctx.set_fonts(fonts);
    ctx.global_style_mut(|s| {
        use egui::{FontFamily, FontId, TextStyle};
        s.text_styles.insert(TextStyle::Body, FontId::new(14.5, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.5, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Small, FontId::new(12.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Heading, FontId::new(18.0, FontFamily::Name("strong".into())));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.5, FontFamily::Monospace));
        s.spacing.item_spacing = egui::vec2(8.0, 4.0);
        s.spacing.button_padding = egui::vec2(8.0, 4.0);
        s.spacing.menu_margin = egui::Margin::same(6);
    });
}

/// The semibold face, for headers and key badges.
pub fn strong_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("strong".into()))
}
