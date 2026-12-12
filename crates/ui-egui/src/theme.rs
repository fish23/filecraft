//! The GUI side of themes (D-24): the engine resolves a theme's tokens (`filecraft_engine::theme`),
//! this module turns them into egui colours, widget visuals and fonts.

use egui::Color32;
use filecraft_engine::theme::{self as data, Colors, Metrics, Rgb};

/// FileCraft's own theme: dark from the approved mockup, light derived from it.
pub const FILECRAFT_THEME: &str = data::FILECRAFT_THEME;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ModePref {
    #[default]
    System,
    Dark,
    Light,
}

fn color(c: Rgb) -> Color32 {
    Color32::from_rgb(c.0, c.1, c.2)
}

fn rgb(c: Color32) -> Rgb {
    Rgb(c.r(), c.g(), c.b())
}

macro_rules! palette {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        /// The colours the frontend paints with, resolved for one mode, and the theme's sizes.
        #[derive(Clone, Copy, PartialEq, Debug)]
        pub struct Palette {
            pub dark: bool,
            $($(#[$doc])* pub $name: Color32,)*
            /// `None`: buttons have no fill of their own.
            pub button_fill: Option<Color32>,
            pub metrics: Metrics,
        }

        impl Palette {
            pub fn new(c: &Colors, metrics: Metrics) -> Palette {
                Palette { dark: c.dark, $($name: color(c.$name),)* button_fill: c.button_fill.map(color), metrics }
            }

            fn colors(&self) -> Colors {
                Colors { dark: self.dark, $($name: rgb(self.$name),)* button_fill: self.button_fill.map(rgb) }
            }
        }
    };
}

palette!(
    /// Window background between the cards.
    background,
    /// Menu bar, status line, key bar.
    chrome,
    /// Panel cards and file lists.
    panel,
    /// Fields: the path box, key badges.
    sunken,
    toolbar,
    dialog,
    border,
    divider,
    panel_active,
    panel_inactive,
    hover,
    pressed,
    /// The row under the cursor, and the text on it.
    selected,
    selected_text,
    accent,
    accent_border,
    accent_soft,
    text,
    muted,
    faint,
    text_dir,
    text_marked,
    on_accent,
    button_text,
    progress,
    icon_folder,
    icon_archive,
    icon_code,
    icon_markdown,
    icon_image,
    icon_pdf,
    icon_other,
    bad,
    warn,
    good,
    info,
    /// Every other row, a faint step from `panel`.
    row_alt,
);

pub struct ThemeInfo {
    pub id: String,
    pub name: String,
    pub has_dark: bool,
    pub has_light: bool,
    theme: data::Theme,
}

impl From<data::Theme> for ThemeInfo {
    fn from(theme: data::Theme) -> ThemeInfo {
        ThemeInfo { id: theme.id.clone(), name: theme.name.clone(), has_dark: theme.has_dark, has_light: theme.has_light, theme }
    }
}

impl ThemeInfo {
    pub fn parse(text: &str) -> Option<ThemeInfo> {
        data::Theme::parse(text).map(ThemeInfo::from)
    }

    pub fn has(&self, dark: bool) -> bool {
        self.theme.has(dark)
    }

    /// The palette for a mode. Tokens a theme leaves out come from `fallback` (FileCraft's own
    /// theme in the same mode), so every harvested theme is usable as is.
    pub fn palette(&self, dark: bool, fallback: &Palette) -> Option<Palette> {
        self.theme.has(dark).then(|| Palette::new(&self.theme.resolve(dark, &fallback.colors()), self.theme.metrics()))
    }
}

/// The built-in themes: FileCraft, Classic Commander, High Contrast, then the Craft themes.
pub fn themes() -> Vec<ThemeInfo> {
    data::builtins().iter().cloned().map(ThemeInfo::from).collect()
}

/// FileCraft's own palette for a mode (it has both; the fallback for every other theme).
pub fn base_palette(dark: bool) -> Palette {
    Palette::new(&data::base_colors(dark), Metrics::default())
}

/// WCAG contrast ratio.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    data::contrast(rgb(a), rgb(b))
}

/// Applies a palette to egui's widgets (buttons, menus, text fields, dialogs).
pub fn apply(ctx: &egui::Context, p: &Palette) {
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.override_text_color = Some(p.text);
    v.panel_fill = p.chrome;
    v.window_fill = p.dialog;
    let line = p.metrics.border_width;
    v.window_stroke = egui::Stroke::new(line, p.border);
    v.extreme_bg_color = p.sunken;
    v.faint_bg_color = p.row_alt;
    v.code_bg_color = p.sunken;
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.bad;
    v.selection.bg_fill = p.selected;
    v.selection.stroke = egui::Stroke::new(1.0, p.accent);
    let r = corner(p, 1.0);
    v.window_corner_radius = corner(p, 5.0 / 3.0);
    v.menu_corner_radius = corner(p, 4.0 / 3.0);
    for (w, fill, stroke) in [
        (&mut v.widgets.noninteractive, p.panel, p.divider),
        (&mut v.widgets.inactive, p.sunken, p.border),
        (&mut v.widgets.hovered, p.hover, p.accent_border),
        (&mut v.widgets.active, p.pressed, p.accent),
        (&mut v.widgets.open, p.pressed, p.accent_border),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = egui::Stroke::new(line, stroke);
        w.corner_radius = r;
        w.fg_stroke.color = p.button_text;
    }
    v.widgets.noninteractive.fg_stroke.color = p.text;
    v.widgets.inactive.weak_bg_fill = p.button_fill.unwrap_or(Color32::TRANSPARENT);
    v.widgets.inactive.bg_stroke = egui::Stroke::NONE;
    ctx.set_visuals(v);
    text_sizes(ctx, &p.metrics);
}

/// The theme's corner radius, scaled for the kind of element (6 px is the reference).
pub fn corner(p: &Palette, scale: f32) -> egui::CornerRadius {
    egui::CornerRadius::same((p.metrics.radius * scale).round().clamp(0.0, 32.0) as u8)
}

/// Text styles from the theme's base size and font choice.
fn text_sizes(ctx: &egui::Context, m: &Metrics) {
    use egui::{FontFamily, FontId, TextStyle};
    let family = if m.monospace { FontFamily::Monospace } else { FontFamily::Proportional };
    let scale = m.font_size / Metrics::default().font_size;
    ctx.all_styles_mut(|s| {
        s.text_styles.insert(TextStyle::Body, FontId::new(m.font_size, family.clone()));
        s.text_styles.insert(TextStyle::Button, FontId::new(m.font_size, family.clone()));
        s.text_styles.insert(TextStyle::Small, FontId::new(12.0 * scale, family.clone()));
        s.text_styles.insert(TextStyle::Heading, FontId::new(18.0 * scale, FontFamily::Name("strong".into())));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.5 * scale, FontFamily::Monospace));
    });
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
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 4.0);
        s.spacing.button_padding = egui::vec2(8.0, 4.0);
        s.spacing.menu_margin = egui::Margin::same(6);
    });
}

/// The semibold face, for headers and key badges.
pub fn strong_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("strong".into()))
}
