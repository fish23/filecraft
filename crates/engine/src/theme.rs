//! Themes as data (FC-THM-01..03, D-24): the Craft token format, resolved to plain colours that
//! any frontend paints with. This module has no I/O; user themes on disk are `theme_store`.
//!
//! A theme has a `dark` and/or `light` set of named tokens (`#rrggbb`, `#rrggbbaa` or a
//! `{reference}` to another token of the same set), optional `seeds` and `metrics`.

use filecraft_model::{ErrorCode, FcError};
use serde_json::{Map, Value, json};

/// FileCraft's own theme: dark from the approved mockup, light derived from it.
pub const FILECRAFT_THEME: &str = include_str!("../themes/filecraft.json");
const CLASSIC_COMMANDER_THEME: &str = include_str!("../themes/classic-commander.json");
const HIGH_CONTRAST_THEME: &str = include_str!("../themes/high-contrast.json");

/// The id every missing or damaged theme falls back to.
pub const DEFAULT_THEME: &str = "filecraft";

pub const MAX_THEME_BYTES: usize = 64 * 1024;
const MAX_NAME: usize = 80;
const MAX_REF_DEPTH: usize = 4;

fn invalid(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::InvalidParams, msg)
}

/// An opaque sRGB colour.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const BLACK: Rgb = Rgb(0, 0, 0);
    pub const WHITE: Rgb = Rgb(255, 255, 255);

    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }

    fn luminance(self) -> f32 {
        let ch = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(self.0) + 0.7152 * ch(self.1) + 0.0722 * ch(self.2)
    }
}

/// WCAG contrast ratio.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (x, y) = (a.luminance(), b.luminance());
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn blend(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let mix = |x: u8, y: u8| (f32::from(x) * (1.0 - t) + f32::from(y) * t).round() as u8;
    Rgb(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

/// Moves `fg` towards white or black (away from `bg`) until it reaches `min` contrast.
pub fn ensure_contrast(fg: Rgb, bg: Rgb, min: f32) -> Rgb {
    if contrast(fg, bg) >= min {
        return fg;
    }
    let target = if bg.luminance() < 0.18 { Rgb::WHITE } else { Rgb::BLACK };
    (1..=20).map(|i| blend(fg, target, i as f32 / 20.0)).find(|c| contrast(*c, bg) >= min).unwrap_or(target)
}

/// A token value: the colour with its alpha already multiplied in, as Craft data is painted.
#[derive(Clone, Copy)]
struct Paint {
    rgb: Rgb,
    alpha: u8,
}

impl Paint {
    fn parse(s: &str) -> Option<Paint> {
        let s = s.strip_prefix('#')?;
        if !s.is_ascii() || (s.len() != 6 && s.len() != 8) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let b = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
        let alpha = if s.len() == 8 { b(6)? } else { 255 };
        let m = |v: u8| (f32::from(v) * f32::from(alpha) / 255.0).round() as u8;
        Some(Paint { rgb: Rgb(m(b(0)?), m(b(2)?), m(b(4)?)), alpha })
    }

    /// Composited over an opaque `base` (the Craft soft accents are translucent).
    fn over(self, base: Rgb) -> Rgb {
        if self.alpha == 255 {
            return self.rgb;
        }
        blend(base, self.rgb, f32::from(self.alpha) / 255.0)
    }
}

/// Every colour a frontend paints with, resolved for one mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Colors {
    pub dark: bool,
    /// Window background between the cards.
    pub background: Rgb,
    /// Menu bar, status line, key bar.
    pub chrome: Rgb,
    /// Panel cards and file lists.
    pub panel: Rgb,
    /// Fields: the path box, key badges.
    pub sunken: Rgb,
    pub toolbar: Rgb,
    pub dialog: Rgb,
    pub border: Rgb,
    pub divider: Rgb,
    pub panel_active: Rgb,
    pub panel_inactive: Rgb,
    pub hover: Rgb,
    pub pressed: Rgb,
    /// The row under the cursor, and the text on it (`text` or `on_accent`, whichever reads better).
    pub selected: Rgb,
    pub selected_text: Rgb,
    pub accent: Rgb,
    pub accent_border: Rgb,
    pub accent_soft: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
    pub faint: Rgb,
    pub text_dir: Rgb,
    pub text_marked: Rgb,
    pub on_accent: Rgb,
    /// `None`: buttons have no fill of their own.
    pub button_fill: Option<Rgb>,
    pub button_text: Rgb,
    pub progress: Rgb,
    /// The file-type icons.
    pub icon_folder: Rgb,
    pub icon_archive: Rgb,
    pub icon_code: Rgb,
    pub icon_markdown: Rgb,
    pub icon_image: Rgb,
    pub icon_pdf: Rgb,
    pub icon_other: Rgb,
    pub bad: Rgb,
    pub warn: Rgb,
    pub good: Rgb,
    pub info: Rgb,
    /// Every other row, a faint step from `panel`.
    pub row_alt: Rgb,
}

/// The tokens the editor offers, in its order: `(token, label)`.
pub const TOKENS: &[(&str, &str)] = &[
    ("surface.background", "Window background"),
    ("surface.chrome", "Menu and status bars"),
    ("surface.toolbar", "Toolbar"),
    ("surface.panel", "Panel"),
    ("surface.sunken", "Fields"),
    ("surface.dialog", "Dialogs"),
    ("line.border", "Borders"),
    ("line.divider", "Dividers"),
    ("line.panel_active", "Active panel frame"),
    ("line.panel_inactive", "Inactive panel frame"),
    ("state.hover", "Mouse over"),
    ("state.pressed", "Pressed"),
    ("state.selected", "Cursor row"),
    ("accent.solid", "Accent"),
    ("accent.border", "Accent border"),
    ("accent.soft", "Soft accent"),
    ("text.normal", "Text"),
    ("text.muted", "Secondary text"),
    ("text.faint", "Faint text"),
    ("text.dir", "Folder names"),
    ("text.marked", "Marked files"),
    ("text.on_accent", "Text on accent"),
    ("button.fill", "Button fill"),
    ("button.text", "Button text"),
    ("progress.fill", "Progress bar"),
    ("icon.folder", "Folder icon"),
    ("icon.archive", "Archive icon"),
    ("icon.code", "Code icon"),
    ("icon.markdown", "Markdown icon"),
    ("icon.image", "Picture icon"),
    ("icon.pdf", "PDF icon"),
    ("icon.other", "Other files icon"),
    ("status.bad.fg", "Error"),
    ("status.warn.fg", "Warning"),
    ("status.good.fg", "Success"),
    ("status.info.fg", "Information"),
];

impl Colors {
    /// The colour an editor token currently shows (`None`: unset, only `button.fill`).
    pub fn token(&self, name: &str) -> Option<Rgb> {
        Some(match name {
            "surface.background" => self.background,
            "surface.chrome" => self.chrome,
            "surface.toolbar" => self.toolbar,
            "surface.panel" => self.panel,
            "surface.sunken" => self.sunken,
            "surface.dialog" => self.dialog,
            "line.border" => self.border,
            "line.divider" => self.divider,
            "line.panel_active" => self.panel_active,
            "line.panel_inactive" => self.panel_inactive,
            "state.hover" => self.hover,
            "state.pressed" => self.pressed,
            "state.selected" => self.selected,
            "accent.solid" => self.accent,
            "accent.border" => self.accent_border,
            "accent.soft" => self.accent_soft,
            "text.normal" => self.text,
            "text.muted" => self.muted,
            "text.faint" => self.faint,
            "text.dir" => self.text_dir,
            "text.marked" => self.text_marked,
            "text.on_accent" => self.on_accent,
            "button.fill" => return self.button_fill,
            "button.text" => self.button_text,
            "progress.fill" => self.progress,
            "icon.folder" => self.icon_folder,
            "icon.archive" => self.icon_archive,
            "icon.code" => self.icon_code,
            "icon.markdown" => self.icon_markdown,
            "icon.image" => self.icon_image,
            "icon.pdf" => self.icon_pdf,
            "icon.other" => self.icon_other,
            "status.bad.fg" => self.bad,
            "status.warn.fg" => self.warn,
            "status.good.fg" => self.good,
            "status.info.fg" => self.info,
            _ => return None,
        })
    }
}

/// Sizes and the font choice (FC-THM-02).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Metrics {
    pub radius: f32,
    pub border_width: f32,
    pub font_size: f32,
    pub monospace: bool,
}

impl Default for Metrics {
    fn default() -> Metrics {
        Metrics { radius: 6.0, border_width: 1.0, font_size: 14.5, monospace: false }
    }
}

/// The editable metrics, `(name, min, max, step)`; `font` is `sans` or `mono`.
pub const METRICS: &[(&str, f64, f64, f64)] = &[("radius", 0.0, 16.0, 1.0), ("border_width", 0.0, 4.0, 0.5), ("font_size", 10.0, 24.0, 0.5)];

/// Why `value` cannot be the metric `name`.
pub fn check_metric(name: &str, value: &Value) -> Result<(), FcError> {
    if name == "font" {
        return match value.as_str() {
            Some("sans" | "mono") => Ok(()),
            _ => Err(invalid("font must be sans or mono")),
        };
    }
    let (_, min, max, _) = METRICS.iter().find(|m| m.0 == name).ok_or_else(|| invalid(format!("unknown metric {name}")))?;
    match value.as_f64() {
        Some(v) if v >= *min && v <= *max => Ok(()),
        _ => Err(invalid(format!("{name} must be a number from {min} to {max}"))),
    }
}

/// A theme id: lower-case letters, digits, `.`, `_`, `-`; starts with a letter or digit.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
}

pub fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= MAX_NAME && !name.chars().any(char::is_control)
}

/// Follows `{references}` inside one mode's set.
fn follow<'a>(set: &'a Value, mut v: &'a str) -> Option<&'a str> {
    for _ in 0..=MAX_REF_DEPTH {
        match v.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            Some(r) => v = set.get(r)?.as_str()?,
            None => return Some(v),
        }
    }
    None
}

/// Drops harvested tokens whose reference leads nowhere (they never painted anything), so that a
/// clone or an export of a built-in theme is a valid theme file.
fn prune(mut json: Value) -> Value {
    for mode in ["dark", "light"] {
        let Some(set) = json.get(mode) else { continue };
        let resolved = |v: &Value| v.as_str().and_then(|v| follow(set, v)).and_then(Paint::parse).is_some();
        let dangling: Vec<String> = set
            .as_object()
            .map(|o| o.iter().filter(|(k, v)| k.as_str() != "seeds" && !resolved(v)).map(|(k, _)| k.clone()).collect())
            .unwrap_or_default();
        if let Some(o) = json.get_mut(mode).and_then(Value::as_object_mut) {
            for k in dangling {
                o.remove(&k);
            }
        }
    }
    json
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub has_dark: bool,
    pub has_light: bool,
    pub builtin: bool,
    json: Value,
}

impl Theme {
    /// Reads a theme document without judging it (the built-in data).
    pub fn parse(text: &str) -> Option<Theme> {
        Theme::of(serde_json::from_str(text).ok()?, false)
    }

    fn of(json: Value, builtin: bool) -> Option<Theme> {
        let variants = json["variants"].as_str().unwrap_or("both");
        Some(Theme {
            id: json["id"].as_str()?.to_owned(),
            name: json["name"].as_str().unwrap_or("?").to_owned(),
            has_dark: variants != "light" && json["dark"].is_object(),
            has_light: variants != "dark" && json["light"].is_object(),
            builtin,
            json,
        })
    }

    /// A document from outside (import, a file in the themes directory): everything is checked
    /// before any of it is used. Unknown tokens are kept, but must be colours too.
    pub fn validate(json: Value) -> Result<Theme, FcError> {
        let o = json.as_object().ok_or_else(|| invalid("a theme is a JSON object"))?;
        if !matches!(o.get("schema").and_then(Value::as_str), Some("craft-theme" | "craft-design-theme"))
            || o.get("schema_version").and_then(Value::as_u64) != Some(1)
        {
            return Err(invalid("not a theme file (schema craft-theme, version 1)"));
        }
        if !o.get("id").and_then(Value::as_str).is_some_and(valid_id) {
            return Err(invalid("theme id: 1-64 of a-z, 0-9, '.', '_', '-'"));
        }
        if !o.get("name").and_then(Value::as_str).is_some_and(valid_name) {
            return Err(invalid(format!("theme name: 1-{MAX_NAME} characters")));
        }
        if !matches!(o.get("variants").and_then(Value::as_str), None | Some("both" | "dark" | "light")) {
            return Err(invalid("variants must be both, dark or light"));
        }
        for mode in ["dark", "light"] {
            let Some(set) = o.get(mode) else { continue };
            let tokens = set.as_object().ok_or_else(|| invalid(format!("{mode} must be an object")))?;
            for (name, v) in tokens {
                if name == "seeds" {
                    continue;
                }
                if v.as_str().and_then(|v| follow(set, v)).and_then(Paint::parse).is_none() {
                    return Err(invalid(format!("{mode} {name}: not a colour (#rrggbb, #rrggbbaa or {{token}})")));
                }
            }
        }
        if let Some(m) = o.get("metrics") {
            for (name, v) in m.as_object().ok_or_else(|| invalid("metrics must be an object"))? {
                check_metric(name, v)?;
            }
        }
        let t = Theme::of(json, false).ok_or_else(|| invalid("not a theme"))?;
        if !t.has_dark && !t.has_light {
            return Err(invalid("the theme has neither a dark nor a light set"));
        }
        Ok(t)
    }

    pub fn json(&self) -> &Value {
        &self.json
    }

    /// The document as it is written to disk or exported.
    pub fn to_text(&self) -> String {
        serde_json::to_string_pretty(&self.json).map(|s| s + "\n").unwrap_or_default()
    }

    pub fn has(&self, dark: bool) -> bool {
        if dark { self.has_dark } else { self.has_light }
    }

    fn set(&self, dark: bool) -> &Value {
        &self.json[if dark { "dark" } else { "light" }]
    }

    fn paint(&self, dark: bool, name: &str) -> Option<Paint> {
        let set = self.set(dark);
        Paint::parse(follow(set, set.get(name)?.as_str()?)?)
    }

    fn seed(&self, dark: bool, path: &[&str]) -> Option<Rgb> {
        let pick = |root: &Value| path.iter().fold(root, |v, k| &v[*k]).as_str().and_then(Paint::parse).map(|p| p.rgb);
        pick(&self.set(dark)["seeds"]).or_else(|| pick(&self.json["seeds"]))
    }

    /// The colours of one mode, `None` if the theme does not declare it. What a theme leaves out
    /// comes from FileCraft's own theme of the same mode, so every theme is usable as it is.
    pub fn colors(&self, dark: bool) -> Option<Colors> {
        if !self.has(dark) {
            return None;
        }
        Some(self.resolve(dark, &base_colors(dark)))
    }

    /// Like [`Theme::colors`] with another fallback.
    pub fn resolve(&self, dark: bool, fallback: &Colors) -> Colors {
        let high = self.json["contrast_intent"] == "high";
        let (min_text, min_faint) = if high { (7.0, 4.5) } else { (4.5, 3.0) };
        let raw = |n: &str| self.paint(dark, n);
        let t = |n: &str| raw(n).map(|p| p.rgb);
        let background = t("surface.background").unwrap_or(fallback.background);
        let panel = t("surface.panel").unwrap_or(fallback.panel);
        let on_panel = |n: &str| raw(n).map(|p| p.over(panel));
        let accent = t("accent.solid").or_else(|| self.seed(dark, &["accent"])).unwrap_or(fallback.accent);
        let text = ensure_contrast(t("text.normal").unwrap_or(fallback.text), panel, min_text);
        let soft = on_panel("accent.soft").unwrap_or_else(|| blend(panel, accent, 0.25));
        let selected = on_panel("state.selected").unwrap_or(soft);
        let on_accent = t("text.on_accent").unwrap_or(Rgb::WHITE);
        let selected_text = if contrast(text, selected) >= contrast(on_accent, selected) { text } else { on_accent };
        let chrome = t("surface.chrome").unwrap_or_else(|| blend(background, panel, 0.6));
        let border = on_panel("line.border").unwrap_or(fallback.border);
        let accent_border = on_panel("accent.border").unwrap_or_else(|| blend(panel, accent, 0.55));
        let warn = t("status.warn.fg").or_else(|| self.seed(dark, &["status", "warn"])).unwrap_or(fallback.warn);
        let faint = ensure_contrast(t("text.faint").unwrap_or_else(|| blend(text, panel, 0.4)), panel, min_faint);
        // Unset icon colours: FileCraft's own set, tuned per mode.
        let icon = |n: &str, d: Rgb, l: Rgb| on_panel(n).unwrap_or(if dark { d } else { l });
        Colors {
            dark,
            background,
            chrome,
            panel,
            sunken: on_panel("surface.sunken").unwrap_or(fallback.sunken),
            toolbar: on_panel("surface.toolbar").unwrap_or(chrome),
            dialog: on_panel("surface.dialog").unwrap_or(panel),
            border,
            divider: on_panel("line.divider").unwrap_or(fallback.divider),
            panel_active: on_panel("line.panel_active").unwrap_or(accent_border),
            panel_inactive: on_panel("line.panel_inactive").unwrap_or(border),
            hover: on_panel("state.hover").unwrap_or_else(|| blend(panel, text, 0.06)),
            pressed: on_panel("state.pressed").unwrap_or_else(|| blend(panel, text, 0.1)),
            selected,
            selected_text,
            accent,
            accent_border,
            accent_soft: soft,
            text,
            muted: ensure_contrast(t("text.muted").unwrap_or(text), panel, min_text),
            faint,
            // Unset, folders look like every other name (the muted row colour).
            text_dir: on_panel("text.dir").unwrap_or_else(|| ensure_contrast(t("text.muted").unwrap_or(text), panel, min_text)),
            text_marked: on_panel("text.marked").unwrap_or(warn),
            on_accent,
            button_fill: on_panel("button.fill"),
            button_text: on_panel("button.text").unwrap_or(text),
            progress: on_panel("progress.fill").unwrap_or(accent),
            icon_folder: icon("icon.folder", Rgb(84, 164, 246), Rgb(52, 124, 222)),
            icon_archive: icon("icon.archive", Rgb(150, 156, 170), Rgb(110, 116, 130)),
            icon_code: icon("icon.code", Rgb(139, 124, 246), Rgb(104, 84, 214)),
            icon_markdown: icon("icon.markdown", Rgb(126, 146, 190), Rgb(80, 100, 150)),
            icon_image: icon("icon.image", Rgb(64, 186, 160), Rgb(22, 140, 116)),
            icon_pdf: icon("icon.pdf", Rgb(243, 101, 86), Rgb(200, 55, 45)),
            icon_other: on_panel("icon.other").unwrap_or(faint),
            bad: t("status.bad.fg").or_else(|| self.seed(dark, &["status", "bad"])).unwrap_or(fallback.bad),
            warn,
            good: t("status.good.fg").or_else(|| self.seed(dark, &["status", "good"])).unwrap_or(fallback.good),
            info: t("status.info.fg").or_else(|| self.seed(dark, &["status", "info"])).unwrap_or(fallback.info),
            row_alt: blend(panel, text, if dark { 0.025 } else { 0.03 }),
        }
    }

    pub fn metrics(&self) -> Metrics {
        let d = Metrics::default();
        let m = &self.json["metrics"];
        let num = |name: &str| m.get(name).filter(|v| check_metric(name, v).is_ok()).and_then(Value::as_f64).map(|v| v as f32);
        let shape = self.json["shape"]["radius"]["control"].as_f64().map(|v| v.clamp(0.0, 16.0) as f32);
        Metrics {
            radius: num("radius").or(shape).unwrap_or(d.radius),
            border_width: num("border_width").unwrap_or(d.border_width),
            font_size: num("font_size").unwrap_or(d.font_size),
            monospace: m["font"] == "mono",
        }
    }

    /// What `theme.get` returns: the effective value of every editor token.
    pub fn describe(&self) -> Value {
        let mode = |dark: bool| match self.colors(dark) {
            Some(c) => Value::Object(TOKENS.iter().map(|(n, _)| ((*n).to_owned(), json!(c.token(n).map(Rgb::hex)))).collect::<Map<_, _>>()),
            None => Value::Null,
        };
        let m = self.metrics();
        json!({
            "id": self.id,
            "name": self.name,
            "builtin": self.builtin,
            "base": self.json["base"],
            "dark": mode(true),
            "light": mode(false),
            "metrics": {
                "radius": f64::from(m.radius),
                "border_width": f64::from(m.border_width),
                "font_size": f64::from(m.font_size),
                "font": if m.monospace { "mono" } else { "sans" },
            },
        })
    }
}

/// FileCraft's theme, Classic Commander and High Contrast, then the harvested Craft themes.
pub fn builtins() -> &'static [Theme] {
    static BUILTINS: std::sync::OnceLock<Vec<Theme>> = std::sync::OnceLock::new();
    BUILTINS.get_or_init(|| {
        [FILECRAFT_THEME, CLASSIC_COMMANDER_THEME, HIGH_CONTRAST_THEME]
            .into_iter()
            .chain(fc_craft_assets::THEMES.iter().map(|(_, t)| *t))
            .filter_map(|t| Theme::of(prune(serde_json::from_str(t).ok()?), true))
            .collect()
    })
}

pub fn builtin(id: &str) -> Option<&'static Theme> {
    builtins().iter().find(|t| t.id == id)
}

/// FileCraft's own colours for a mode (it has both; the fallback for every other theme).
pub fn base_colors(dark: bool) -> Colors {
    let base = &builtins()[0];
    let b = Rgb::BLACK;
    let grey = Rgb(128, 128, 128);
    let blue = Rgb(0, 0, 255);
    let seed = Colors {
        dark,
        background: b,
        chrome: b,
        panel: b,
        sunken: b,
        toolbar: b,
        dialog: b,
        border: grey,
        divider: grey,
        panel_active: blue,
        panel_inactive: grey,
        hover: b,
        pressed: b,
        selected: blue,
        selected_text: Rgb::WHITE,
        accent: blue,
        accent_border: blue,
        accent_soft: blue,
        text: Rgb::WHITE,
        muted: Rgb::WHITE,
        faint: grey,
        text_dir: Rgb::WHITE,
        text_marked: Rgb(255, 255, 0),
        on_accent: Rgb::WHITE,
        button_fill: None,
        button_text: Rgb::WHITE,
        progress: blue,
        icon_folder: blue,
        icon_archive: grey,
        icon_code: blue,
        icon_markdown: grey,
        icon_image: blue,
        icon_pdf: blue,
        icon_other: grey,
        bad: Rgb(255, 0, 0),
        warn: Rgb(255, 255, 0),
        good: Rgb(0, 255, 0),
        info: blue,
        row_alt: b,
    };
    base.resolve(dark, &seed)
}
