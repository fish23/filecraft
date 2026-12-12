//! The theme list and the theme editor (FC-THM-02/03), shared by both interactive frontends:
//! dialog states and their keys. Everything goes through `theme.*` commands; the live preview is
//! `theme.preview`, so the frontends only ever paint the engine's active theme.

use filecraft_engine::theme::{METRICS, TOKENS};
use serde_json::{Value, json};

use crate::keys::{Input, Key, Mods};
use crate::state::{Dialog, Frontend};

/// One theme in the list.
#[derive(Clone, PartialEq, Debug)]
pub struct ThemeRow {
    pub id: String,
    pub name: String,
    pub builtin: bool,
    pub has_dark: bool,
    pub has_light: bool,
}

/// One token or metric in the editor, with the value in effect.
#[derive(Clone, PartialEq, Debug)]
pub struct EditRow {
    pub token: &'static str,
    pub label: &'static str,
    /// A size or the font, not a colour of the dark/light set.
    pub metric: bool,
    /// `#rrggbb`, a number, `sans`/`mono`; empty for an unset button fill.
    pub value: String,
}

/// The fonts a theme can ask for.
const FONT: (&str, &str) = ("font", "font (sans or mono)");

fn metric_label(name: &str) -> &'static str {
    match name {
        "radius" => "radius (corners, px)",
        "border_width" => "border_width (px)",
        _ => "font_size (px)",
    }
}

impl Frontend {
    fn theme_rows(&self) -> Vec<ThemeRow> {
        self.engine()
            .themes()
            .into_iter()
            .map(|t| ThemeRow { id: t.id, name: t.name, builtin: t.builtin, has_dark: t.has_dark, has_light: t.has_light })
            .collect()
    }

    /// Shows the list with its cursor on `id`.
    fn theme_list(&mut self, id: &str) {
        let rows = self.theme_rows();
        let cursor = rows.iter().position(|r| r.id == id).unwrap_or(0);
        self.dialog = Some(Dialog::Themes { cursor, rows });
    }

    /// View → Themes…: remembers what was previewed (`--theme`), so that Escape returns to it.
    pub(crate) fn open_themes(&mut self) {
        let before = self.cmd("theme.list", json!({})).ok().and_then(|v| v["preview"].as_str().map(str::to_owned));
        self.theme_before = before;
        let shown = self.engine().active_theme().id;
        self.theme_list(&shown);
    }

    fn preview_theme(&mut self, id: Option<&str>) {
        let params = id.map_or_else(|| json!({}), |id| json!({"id": id}));
        self.run("theme.preview", params);
    }

    /// Moves the list's cursor (keys, or a click in the graphical window) and previews.
    pub fn theme_select(&mut self, index: usize) {
        let Some(Dialog::Themes { cursor, rows }) = self.dialog.as_mut() else { return };
        let Some(id) = rows.get(index).map(|r| r.id.clone()) else { return };
        *cursor = index;
        self.preview_theme(Some(&id));
    }

    fn selected_theme(&self) -> Option<ThemeRow> {
        match &self.dialog {
            Some(Dialog::Themes { cursor, rows }) => rows.get(*cursor).cloned(),
            _ => None,
        }
    }

    /// C: a user copy of the theme under the cursor.
    pub fn theme_clone(&mut self) {
        let Some(row) = self.selected_theme() else { return };
        match self.cmd("theme.clone", json!({"id": row.id})) {
            Ok(v) => {
                let id = v["id"].as_str().unwrap_or_default().to_owned();
                self.preview_theme(Some(&id));
                self.theme_list(&id);
            }
            Err(e) => self.status = Some(e.message),
        }
    }

    /// E: the editor, on a copy when the theme under the cursor is built in.
    pub fn theme_edit(&mut self) {
        let Some(row) = self.selected_theme() else { return };
        if row.builtin {
            self.theme_clone();
            if self.selected_theme().is_none_or(|r| r.builtin) {
                return;
            }
        }
        let Some(row) = self.selected_theme() else { return };
        let prefer_dark = self.engine().setting("appearance").is_none_or(|v| v != "light");
        let dark = if prefer_dark { row.has_dark } else { !row.has_light };
        self.preview_theme(Some(&row.id));
        self.theme_editor(row.id, dark, 0);
    }

    fn theme_editor(&mut self, id: String, dark: bool, cursor: usize) {
        let theme = self.engine().active_theme();
        let Some(colors) = theme.colors(dark) else { return };
        let m = theme.metrics();
        let mut rows: Vec<EditRow> = TOKENS
            .iter()
            .map(|(token, label)| EditRow { token, label, metric: false, value: colors.token(token).map(|c| c.hex()).unwrap_or_default() })
            .collect();
        let number = |v: f32| if v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v}") };
        for (name, ..) in METRICS {
            let v = match *name {
                "radius" => m.radius,
                "border_width" => m.border_width,
                _ => m.font_size,
            };
            rows.push(EditRow { token: name, label: metric_label(name), metric: true, value: number(v) });
        }
        rows.push(EditRow { token: FONT.0, label: FONT.1, metric: true, value: if m.monospace { "mono" } else { "sans" }.into() });
        let cursor = cursor.min(rows.len() - 1);
        let value = rows[cursor].value.clone();
        self.dialog = Some(Dialog::ThemeEdit { id, dark, cursor, value, rows });
    }

    /// Sets the editor row `index` to `text`; empty returns it to the base theme's value.
    pub fn theme_set(&mut self, index: usize, text: &str) {
        let Some(Dialog::ThemeEdit { id, dark, rows, .. }) = &self.dialog else { return };
        let (id, dark) = (id.clone(), *dark);
        let Some(row) = rows.get(index) else { return };
        let text = text.trim();
        let value = if text.is_empty() {
            Value::Null
        } else if row.metric && row.token != FONT.0 {
            text.replace(',', ".").parse::<f64>().map_or_else(|_| json!(text), |v| json!(v))
        } else {
            json!(text)
        };
        let mode = match (row.metric, dark) {
            (true, _) => "metrics",
            (false, true) => "dark",
            (false, false) => "light",
        };
        let token = row.token;
        self.status = None;
        self.run("theme.set_token", json!({"id": id, "mode": mode, "token": token, "value": value}));
        self.theme_editor(id, dark, index);
    }

    /// Tab in the editor: the other set, if the theme has it.
    pub fn theme_toggle_mode(&mut self) {
        let Some(Dialog::ThemeEdit { id, dark, cursor, .. }) = &self.dialog else { return };
        let (id, dark, cursor) = (id.clone(), !*dark, *cursor);
        if self.engine().active_theme().has(dark) {
            self.theme_editor(id, dark, cursor);
        }
    }

    /// While a theme's set is edited, that mode is shown whatever the appearance says.
    pub fn theme_edit_dark(&self) -> Option<bool> {
        match &self.dialog {
            Some(Dialog::ThemeEdit { dark, .. }) => Some(*dark),
            _ => None,
        }
    }

    /// X: export the theme under the cursor, offered into the other panel's directory.
    pub fn theme_export_dialog(&mut self) {
        let Some(row) = self.selected_theme() else { return };
        let dir = self.other_location().map(|l| self.engine().display_location(&l)).unwrap_or_default();
        let path = format!("{}/{}.json", dir.trim_end_matches('/'), row.id);
        self.dialog = Some(Dialog::ThemeFile { export: Some(row.id), path });
    }

    /// I: import a theme file.
    pub fn theme_import_dialog(&mut self) {
        let dir = self.other_location().map(|l| self.engine().display_location(&l)).unwrap_or_default();
        self.dialog = Some(Dialog::ThemeFile { export: None, path: format!("{}/", dir.trim_end_matches('/')) });
    }

    /// R: a user theme back to its base; on a built-in one, back to the default look.
    pub fn theme_reset(&mut self) {
        let Some(row) = self.selected_theme() else { return };
        if row.builtin {
            self.run("theme.reset", json!({}));
            self.theme_before = None;
            let shown = self.engine().active_theme().id;
            self.theme_list(&shown);
        } else {
            self.run("theme.reset", json!({"id": row.id}));
            self.preview_theme(Some(&row.id));
        }
    }

    /// M: follow the system, dark, light.
    pub fn theme_appearance(&mut self) {
        let next = match self.engine().setting("appearance").as_ref().and_then(Value::as_str) {
            Some("system") => "dark",
            Some("dark") => "light",
            _ => "system",
        };
        self.run("settings.set", json!({"key": "appearance", "value": next}));
        self.status = Some(format!("Appearance: {next}"));
    }

    /// Keys of the theme list and editor beyond Enter and Escape; `true` when one was used.
    pub(crate) fn theme_keys(&mut self, input: &mut dyn Input) -> bool {
        const N: Mods = Mods::NONE;
        match &self.dialog {
            Some(Dialog::Themes { cursor, rows }) => {
                let (at, last) = (*cursor, rows.len().saturating_sub(1));
                let to = if input.consume(N, Key::Up) {
                    Some(at.saturating_sub(1))
                } else if input.consume(N, Key::Down) {
                    Some((at + 1).min(last))
                } else if input.consume(N, Key::Home) {
                    Some(0)
                } else if input.consume(N, Key::End) {
                    Some(last)
                } else if input.consume(N, Key::PageUp) {
                    Some(at.saturating_sub(10))
                } else if input.consume(N, Key::PageDown) {
                    Some((at + 10).min(last))
                } else {
                    None
                };
                if let Some(to) = to {
                    self.theme_select(to);
                } else if input.consume(N, Key::Char('c')) {
                    self.theme_clone();
                } else if input.consume(N, Key::Char('e')) {
                    self.theme_edit();
                } else if input.consume(N, Key::Char('i')) {
                    self.theme_import_dialog();
                } else if input.consume(N, Key::Char('x')) {
                    self.theme_export_dialog();
                } else if input.consume(N, Key::Char('r')) {
                    self.theme_reset();
                } else if input.consume(N, Key::Char('m')) {
                    self.theme_appearance();
                } else {
                    return false;
                }
                // The letter itself must not reach the dialog that just opened.
                input.discard_text();
                true
            }
            Some(Dialog::ThemeEdit { cursor, rows, .. }) => {
                let (at, last) = (*cursor, rows.len().saturating_sub(1));
                let to = if input.consume(N, Key::Up) {
                    at.saturating_sub(1)
                } else if input.consume(N, Key::Down) {
                    (at + 1).min(last)
                } else if input.consume(N, Key::Home) {
                    0
                } else if input.consume(N, Key::End) {
                    last
                } else if input.consume(N, Key::Tab) {
                    self.theme_toggle_mode();
                    return true;
                } else {
                    return false;
                };
                if let Some(Dialog::ThemeEdit { cursor, rows, value, .. }) = self.dialog.as_mut() {
                    *cursor = to;
                    value.clone_from(&rows[to].value);
                }
                true
            }
            _ => false,
        }
    }

    /// Enter (or OK) in a theme dialog.
    pub(crate) fn theme_confirm(&mut self, dialog: Dialog) {
        match dialog {
            Dialog::Themes { cursor, rows } => {
                if let Some(row) = rows.get(cursor) {
                    self.run("theme.apply", json!({"id": row.id}));
                }
            }
            Dialog::ThemeEdit { id, dark, cursor, value, rows } => {
                let changed = rows.get(cursor).is_some_and(|r| r.value != value);
                self.dialog = Some(Dialog::ThemeEdit { id, dark, cursor, value: value.clone(), rows });
                if changed {
                    self.theme_set(cursor, &value);
                }
            }
            Dialog::ThemeFile { export, path } => {
                self.status = None;
                let location = self.engine().user_location(path.trim());
                let result = location.and_then(|location| {
                    let location = location.to_json();
                    match &export {
                        Some(id) => self.cmd("theme.export", json!({"id": id, "location": location})),
                        None => self.cmd("theme.import", json!({"location": location})),
                    }
                });
                match result {
                    Ok(v) => {
                        let id = v["id"].as_str().unwrap_or_default().to_owned();
                        if export.is_none() {
                            self.preview_theme(Some(&id));
                        } else {
                            self.status = Some(format!("Theme exported to {}", path.trim()));
                            // The new file shows in its panel.
                            self.refresh_panels();
                        }
                        self.theme_list(&id);
                    }
                    Err(e) => {
                        self.status = Some(e.message);
                        self.dialog = Some(Dialog::ThemeFile { export, path });
                    }
                }
            }
            _ => {}
        }
    }

    /// Escape (or Cancel) in a theme dialog: the editor and the file dialog return to the list,
    /// the list to what was shown before it opened.
    pub(crate) fn theme_cancel(&mut self) {
        match self.dialog.take() {
            Some(Dialog::Themes { .. }) => {
                let before = self.theme_before.take();
                self.preview_theme(before.as_deref());
            }
            Some(Dialog::ThemeEdit { id, .. }) => self.theme_list(&id),
            Some(Dialog::ThemeFile { export, .. }) => {
                let id = export.unwrap_or_else(|| self.engine().active_theme().id);
                self.theme_list(&id);
            }
            _ => {}
        }
    }
}
