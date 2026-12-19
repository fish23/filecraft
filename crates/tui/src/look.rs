//! Themes in the terminal (FC-THM): FileCraft's default theme keeps the terminal's own colours;
//! any other theme is painted in true colour over the drawn screen, and the theme list and
//! editor dialogs.

use filecraft_engine::theme::{Colors, DEFAULT_THEME, Rgb, base_colors, contrast};
use filecraft_frontend::keymap::{HELP, KeyRow};
use filecraft_frontend::settings_dialog::{ASSOCIATIONS_HELP, KEYS_HELP, SettingRow};
use filecraft_frontend::{EditRow, Frontend, ThemeRow};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::{ACCENT, MARKED, MUTED, WARN};

pub fn color(c: Rgb) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

/// The resolved colours, read again only when the theme, its mode or the appearance changed (a
/// user theme is a file).
#[derive(Default)]
pub struct Cache {
    key: Option<(u64, Option<bool>)>,
    colors: Option<Colors>,
}

impl Cache {
    pub fn update(&mut self, fe: &Frontend) {
        let engine = fe.engine();
        let key = (engine.theme_generation(), fe.theme_edit_dark());
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        let theme = engine.active_theme();
        self.colors = (theme.id != DEFAULT_THEME).then(|| {
            // A terminal cannot tell the system's preference: dark unless light is chosen.
            let dark = fe.theme_edit_dark().unwrap_or_else(|| {
                let light = engine.setting("appearance").is_some_and(|v| v == "light");
                if light { !theme.has_light } else { theme.has_dark }
            });
            theme.colors(dark).unwrap_or_else(|| base_colors(dark))
        });
    }

    /// `None`: the terminal's own colours.
    pub fn colors(&self) -> Option<&Colors> {
        self.colors.as_ref()
    }

    /// Replaces the basic terminal colours the screen was drawn with by the theme's.
    pub fn paint(&self, buf: &mut Buffer, area: Rect) {
        let Some(c) = &self.colors else { return };
        let readable = |bg: Rgb| {
            if bg == c.selected {
                c.selected_text
            } else if contrast(Rgb::BLACK, bg) >= contrast(Rgb::WHITE, bg) {
                Rgb::BLACK
            } else {
                Rgb::WHITE
            }
        };
        for y in area.top()..area.bottom() {
            // The title line and the key bar are the chrome.
            let base = if y == area.top() || y + 1 == area.bottom() { c.chrome } else { c.panel };
            for x in area.left()..area.right() {
                let cell = &mut buf[(x, y)];
                let bg = match cell.bg {
                    Color::Reset => Some(base),
                    x if x == ACCENT => Some(c.selected),
                    x if x == MARKED => Some(c.text_marked),
                    x if x == WARN => Some(c.warn),
                    _ => None,
                };
                let highlighted = cell.bg != Color::Reset;
                let fg = match cell.fg {
                    Color::Reset => Some(c.text),
                    Color::Black if highlighted => bg.map(readable),
                    x if x == ACCENT => Some(c.accent),
                    x if x == MARKED => Some(c.text_marked),
                    x if x == WARN => Some(c.warn),
                    x if x == MUTED => Some(c.muted),
                    // The named type colours (FC-VIEW-03).
                    Color::Green => Some(c.good),
                    Color::Blue => Some(c.info),
                    _ => None,
                };
                if let Some(bg) = bg {
                    cell.bg = color(bg);
                }
                if let Some(fg) = fg {
                    cell.fg = color(fg);
                }
            }
        }
    }
}

/// The part of `len` rows shown around the cursor.
fn window(cursor: usize, len: usize, room: usize) -> std::ops::Range<usize> {
    let start = cursor.saturating_sub(room / 2).min(len.saturating_sub(room));
    start..(start + room).min(len)
}

fn cursor_style(on: bool) -> Style {
    if on { Style::new().fg(Color::Black).bg(ACCENT) } else { Style::new() }
}

pub fn list(cursor: usize, rows: &[ThemeRow], room: usize) -> (&'static str, Vec<Line<'static>>) {
    let mut lines: Vec<Line> = window(cursor, rows.len(), room)
        .map(|i| {
            let r = &rows[i];
            let mut note = String::new();
            if !r.builtin {
                note.push_str(" (yours)");
            }
            if !r.has_dark {
                note.push_str(" (light only)");
            }
            if !r.has_light {
                note.push_str(" (dark only)");
            }
            Line::styled(format!(" {}{note}", r.name), cursor_style(i == cursor))
        })
        .collect();
    let help = Style::new().fg(MUTED);
    lines.push(Line::styled("Enter use · Esc cancel · c clone · e edit · m dark/light", help));
    lines.push(Line::styled("i import · x export · r reset", help));
    ("Themes", lines)
}

pub fn editor(cursor: usize, value: &str, rows: &[EditRow], room: usize) -> Vec<Line<'static>> {
    let mut lines: Vec<Line> = window(cursor, rows.len(), room)
        .map(|i| {
            let r = &rows[i];
            let on = i == cursor;
            let shown = if on { format!("{value}_") } else { r.value.clone() };
            let mut spans = vec![
                Span::styled(format!(" {:<24}", r.label), cursor_style(on)),
                Span::styled(format!(" {shown:<20}"), if on { Style::new().add_modifier(Modifier::UNDERLINED) } else { Style::new() }),
            ];
            // A sample of the colour in effect.
            let channel = |i: usize| r.value.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok());
            if let (false, Some(red), Some(green), Some(blue)) = (r.metric, channel(1), channel(3), channel(5)) {
                spans.push(Span::styled("████", Style::new().fg(Color::Rgb(red, green, blue))));
            }
            Line::from(spans)
        })
        .collect();
    let help = Style::new().fg(MUTED);
    lines.push(Line::styled("Type a value (#rrggbb or {token}), Enter sets it, empty = base", help));
    lines.push(Line::styled("Tab dark/light · Esc back", help));
    lines
}

pub fn settings(title: &str, cursor: usize, rows: &[SettingRow], error: Option<&str>, room: usize) -> Vec<Line<'static>> {
    let help = Style::new().fg(MUTED);
    let mut lines: Vec<Line> = window(cursor, rows.len(), room)
        .map(|i| {
            let r = &rows[i];
            let on = i == cursor;
            let typed = Style::new().add_modifier(Modifier::UNDERLINED);
            let value = match (on, r.typed()) {
                (true, true) => Span::styled(format!("{}_", crate::elide_left(&r.value, 30)), typed),
                (true, false) => Span::raw(format!("◂ {} ▸", r.value)),
                _ => Span::raw(crate::elide_left(&r.value, 31)),
            };
            Line::from(vec![Span::styled(format!(" {:<40}", r.label), cursor_style(on)), Span::raw("  "), value])
        })
        .collect();
    if title == "Associations" {
        lines.push(Line::styled(ASSOCIATIONS_HELP, help));
    }
    if let Some(e) = error {
        lines.push(Line::styled(e.to_owned(), Style::new().fg(WARN)));
    }
    lines.push(Line::styled(KEYS_HELP, help));
    lines.push(Line::styled("Enter save · Esc cancel", help));
    lines
}

pub fn keys(cursor: usize, rows: &[KeyRow], asking: bool, note: Option<&str>, room: usize) -> Vec<Line<'static>> {
    let mut lines: Vec<Line> = window(cursor, rows.len(), room)
        .map(|i| {
            let r = &rows[i];
            let keys = if asking && i == cursor { "press a key…".to_owned() } else { r.keys.join(", ") };
            let review = if r.context == "review" { "Review: " } else { "" };
            let mark = if r.own { "*" } else { " " };
            Line::from(vec![
                Span::styled(format!("{mark}{:<40}", format!("{review}{}", r.label)), cursor_style(i == cursor)),
                Span::raw(format!("  {keys}")),
            ])
        })
        .collect();
    if rows.is_empty() {
        lines.push(Line::raw("  no such action"));
    }
    if let Some(n) = note {
        lines.push(Line::styled(n.to_owned(), Style::new().fg(WARN)));
    }
    lines.push(Line::styled(HELP, Style::new().fg(MUTED)));
    lines
}
