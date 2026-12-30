//! The FileCraft egui frontend (FC.04, M1). Drawing and egui input only: the presentation
//! state, the keymap and every action live in the frontend-neutral [`Frontend`] that the TUI
//! shares (D-32 P8, FC-ARC-10). Everything that changes files or panels goes through engine
//! commands, exactly as CLI/MCP would send them.

use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use egui::{Align, Modifiers, RichText, Sense, Ui};
use filecraft_engine::{COLUMN_WIDTH, Engine, FilterKind, Rows, is_parent_row};
use filecraft_frontend::{
    Action, Frontend, FullPicture, Input, KEY_BAR, MENU, Mods, Picture, PictureView, PreviewContent, REVIEW_KEY_BAR, TERMINAL_KEY_BAR, Thumb,
    column_label, kind_label, split_ext, target,
};
use filecraft_model::{Entry, EntryKind, Location, RawPath};
use serde_json::{Value, json};

pub use filecraft_frontend::{AccessRows, CASES, Dialog, KEYS, MultiRename, ViewMode, Viewer, format_size, format_time, format_time_in};

use crate::icons;
use crate::theme::{self, ModePref, Palette, ThemeInfo};

/// The egui key a neutral key is reported as.
pub fn egui_key(k: filecraft_frontend::Key) -> egui::Key {
    use egui::Key as E;
    use filecraft_frontend::Key;
    match k {
        Key::Up => E::ArrowUp,
        Key::Down => E::ArrowDown,
        Key::Left => E::ArrowLeft,
        Key::Right => E::ArrowRight,
        Key::PageUp => E::PageUp,
        Key::PageDown => E::PageDown,
        Key::Home => E::Home,
        Key::End => E::End,
        Key::Enter => E::Enter,
        Key::Escape => E::Escape,
        Key::Backspace => E::Backspace,
        Key::Tab => E::Tab,
        Key::Insert => E::Insert,
        Key::Delete => E::Delete,
        Key::Space => E::Space,
        Key::Plus => E::Plus,
        Key::Minus => E::Minus,
        Key::NumpadMultiply => E::NumpadMultiply,
        Key::F(n) => E::from_name(&format!("F{n}")).unwrap_or(E::F35),
        Key::Char(c) => E::from_name(&c.to_ascii_uppercase().to_string()).unwrap_or(E::Questionmark),
    }
}

/// egui modifiers of a binding: Ctrl is egui's command modifier.
pub fn egui_mods(m: Mods) -> Modifiers {
    Modifiers { alt: m.alt, ctrl: false, shift: m.shift, mac_cmd: false, command: m.ctrl }
}

/// One egui frame's input, as the shared frontend reads it (`consume_key` semantics).
struct EguiInput<'a>(&'a egui::Context);

impl Input for EguiInput<'_> {
    fn consume(&mut self, mods: Mods, key: filecraft_frontend::Key) -> bool {
        self.0.input_mut(|i| i.consume_key(egui_mods(mods), egui_key(key)))
    }

    fn take_text(&mut self, accept: &mut dyn FnMut(&str) -> bool) -> String {
        self.0.input_mut(|i| {
            let mut s = String::new();
            if i.modifiers.ctrl || i.modifiers.alt || i.modifiers.command {
                return s;
            }
            // The frame's modifiers are those at its end: a shortcut pressed and released within
            // it is told by its own key event, which comes before the text.
            let mut shortcut = false;
            i.events.retain(|e| match e {
                egui::Event::Key { pressed: true, modifiers: m, .. } => {
                    shortcut = m.alt || m.ctrl || m.command;
                    true
                }
                egui::Event::Text(_) if shortcut => false,
                egui::Event::Text(t) | egui::Event::Paste(t) if accept(t) => {
                    s.push_str(t);
                    false
                }
                _ => true,
            });
            s
        })
    }

    fn take_key(&mut self) -> Option<(Mods, filecraft_frontend::Key)> {
        use filecraft_frontend::Key as K;
        let all = [
            K::Up,
            K::Down,
            K::Left,
            K::Right,
            K::PageUp,
            K::PageDown,
            K::Home,
            K::End,
            K::Enter,
            K::Escape,
            K::Backspace,
            K::Tab,
            K::Insert,
            K::Delete,
            K::Space,
            K::Plus,
            K::Minus,
        ];
        self.0.input_mut(|i| {
            let mut found = None;
            i.events.retain(|e| {
                let hit = match e {
                    // egui makes these of Ctrl+C, Ctrl+X and Ctrl+V.
                    egui::Event::Copy => Some((Modifiers::COMMAND, K::Char('c'))),
                    egui::Event::Cut => Some((Modifiers::COMMAND, K::Char('x'))),
                    egui::Event::Paste(_) => Some((Modifiers::COMMAND, K::Char('v'))),
                    egui::Event::Key { key, pressed: true, modifiers, .. } => {
                        let chars = ('a'..='z').chain('0'..='9').map(K::Char);
                        all.into_iter().chain((1..=12).map(K::F)).chain(chars).find(|k| egui_key(*k) == *key).map(|k| (*modifiers, k))
                    }
                    _ => None,
                };
                let take = found.is_none() && hit.is_some();
                if take {
                    found = hit;
                }
                !take
            });
            found.map(|(m, k)| (Mods { ctrl: m.ctrl || m.command, shift: m.shift, alt: m.alt }, k))
        })
    }

    fn discard_text(&mut self) {
        self.0.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
    }
}

pub struct App {
    fe: Frontend,
    /// Ctrl+Shift+V was pressed in the terminal.
    paste_wanted: bool,
    /// Dark or light, and the palette of the engine's active theme in that mode (D-24).
    mode: ModePref,
    /// The `appearance` setting as last read: a `--mode` override holds until it changes.
    appearance_seen: Option<String>,
    palette: Palette,
    /// The theme menu's entries, for the theme generation they were read at.
    theme_list: (u64, Vec<ThemeInfo>),
    applied: Option<(u64, bool)>,
    /// An editor value being dragged, not yet saved: row and text.
    theme_drag: Option<(usize, String)>,
    fonts_installed: bool,
    /// Text of a path box while it is being edited.
    path_edit: [Option<String>; 2],
    /// The path box was just clicked: give it the keyboard when it is drawn.
    path_focus: [bool; 2],
    /// The tree's location row was outside the drawn rows: the next frame scrolls to it.
    tree_jump: [bool; 2],
    /// Textures of the pictures drawn in the last frame, by the decoded picture they hold (kept
    /// alive here, so the address is not reused); what was not drawn is freed.
    textures: HashMap<usize, (Arc<Thumb>, egui::TextureHandle, u64)>,
    frame_no: u64,
    /// The F3 picture viewer (D-42 c): the textures of the picture's frames (uploaded when
    /// first shown) and when the animation last advanced.
    picture_frames: Option<(Arc<FullPicture>, Vec<Option<egui::TextureHandle>>)>,
    picture_clock: Option<std::time::Instant>,
}

/// The longest side of the picture Quick View asks for, in logical pixels.
const QUICK_VIEW_PICTURE: u32 = 1024;

/// No panel gets narrower than this (FC-PNL-02).
const MIN_PANEL: f32 = 240.0;

/// The presentation state is the shared frontend's: `app.dialog`, `app.act(…)`, `app.pump()`.
impl Deref for App {
    type Target = Frontend;
    fn deref(&self) -> &Frontend {
        &self.fe
    }
}

impl DerefMut for App {
    fn deref_mut(&mut self) -> &mut Frontend {
        &mut self.fe
    }
}

/// The colour a type-colour rule names, in this theme.
fn type_colour(name: &str, p: &Palette) -> Option<egui::Color32> {
    Some(match name {
        "accent" => p.accent,
        "good" => p.good,
        "warn" => p.warn,
        "bad" => p.bad,
        "info" => p.info,
        "muted" => p.faint,
        hex => {
            let v = u32::from_str_radix(hex.strip_prefix('#')?, 16).ok()?;
            egui::Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
        }
    })
}

/// Shift at the time of this frame's click (the button event carries it even if the key has
/// been let go meanwhile).
fn shift_held(ui: &Ui) -> bool {
    ui.input(|i| i.modifiers.shift || i.events.iter().any(|e| matches!(e, egui::Event::PointerButton { modifiers, .. } if modifiers.shift)))
}

/// Brings the keyboard cursor into view at once: an animation would draw (and decode pictures
/// for) everything it passes, and costs frames (FC-ECO).
fn jump_to(ui: &Ui, rect: egui::Rect, align: Option<Align>) {
    ui.scroll_to_rect_animation(rect, align, egui::style::ScrollAnimation::none());
}

/// The `..` row gets an "up" arrow, everything else its file-type icon.
fn paint_row_icon(painter: &egui::Painter, name: &str, kind: EntryKind, up: bool, rect: egui::Rect, p: &Palette) {
    if up {
        icons::paint(painter, "arrow-up", rect.shrink(2.0), p.muted);
    } else {
        icons::paint_file(painter, icons::file_kind(name, kind == EntryKind::Dir), rect, p);
    }
}

impl App {
    pub fn new(engine: Engine) -> App {
        App {
            fe: Frontend::new(engine),
            paste_wanted: false,
            mode: ModePref::System,
            appearance_seen: None,
            palette: theme::base_palette(true),
            theme_list: (u64::MAX, Vec::new()),
            applied: None,
            theme_drag: None,
            fonts_installed: false,
            path_edit: [None, None],
            path_focus: [false; 2],
            tree_jump: [false; 2],
            textures: HashMap::new(),
            frame_no: 0,
            picture_frames: None,
            picture_clock: None,
        }
    }

    pub fn frontend(&self) -> &Frontend {
        &self.fe
    }

    pub fn frontend_mut(&mut self) -> &mut Frontend {
        &mut self.fe
    }

    // --- keyboard ------------------------------------------------------------------------

    /// The shared frontend owns the keyboard; only an edited path box is the GUI's own.
    fn handle_keys(&mut self, ctx: &egui::Context) {
        let fe = &self.fe;
        let modal = fe.viewer.is_some() || fe.picture.is_some() || fe.show_keys || fe.multi_rename.is_some() || fe.dialog.is_some();
        if !modal && self.path_edit.iter().any(Option::is_some) {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, egui::Key::Escape)) {
                self.path_edit = [None, None];
                ctx.memory_mut(|m| m.stop_text_input());
            }
            return;
        }
        if self.fe.terminal_focused() {
            self.paste_wanted |= crate::term::keys(&mut self.fe, ctx);
            // Tab, arrows and Escape must not move egui's own focus meanwhile.
            let id = egui::Id::unique("fc-terminal");
            ctx.memory_mut(|m| {
                m.request_focus(id);
                m.set_focus_lock_filter(id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
            });
            return;
        }
        self.fe.handle_input(&mut EguiInput(ctx));
    }

    /// Ctrl+Shift+V in the terminal: the host fetches the clipboard, once.
    pub fn take_paste_request(&mut self) -> bool {
        std::mem::take(&mut self.paste_wanted)
    }

    /// A menu item or button: the same action as its key, then bring the cursor into view.
    fn menu_action(&mut self, a: Action) {
        self.fe.act(a);
        self.fe.scroll_to_cursor = true;
    }

    fn multi_rename_window(&mut self, ctx: &egui::Context) {
        if self.multi_rename.is_none() {
            return;
        }
        let p = self.palette;
        let tab_entries = self.tab(self.active()).entries.clone();
        let location = self.tab(self.active()).location.as_ref().map(Location::display).unwrap_or_default();
        let undo = self.engine().rename_undo_available();
        let Some(m) = self.fe.multi_rename.as_mut() else { return };
        let mut action: Option<&str> = None;
        // Buttons with a visible frame, like the dialog they imitate.
        let tool = |label: &str| egui::Button::new(label).fill(p.sunken).stroke(egui::Stroke::new(1.0, p.border)).min_size(egui::vec2(110.0, 24.0));
        egui::Modal::new(egui::Id::unique("fc-multi-rename")).show(ctx, |ui| {
            let size = ctx.content_rect().size() * egui::vec2(0.94, 0.85);
            ui.set_min_size(size);
            ui.set_max_size(size);
            ui.heading("Multi-Rename Tool");
            ui.horizontal_top(|ui| {
                let group = |ui: &mut Ui, title: &str, add: &mut dyn FnMut(&mut Ui)| {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(title).color(p.muted));
                            add(ui);
                        });
                    });
                };
                group(ui, "Rename mask: file name", &mut |ui| {
                    ui.add(egui::TextEdit::singleline(&mut m.name_mask).desired_width(240.0));
                    egui::Grid::new("mr-name").num_columns(2).show(ui, |ui| {
                        for (row, (a, ta, b, tb)) in [
                            ("[N] Name", "[N]", "[YMD] Date", "[YMD]"),
                            ("[N#-#] Range", "[N1-3]", "[hms] Time", "[hms]"),
                            ("[C] Counter", "[C]", "", ""),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let _ = row;
                            if ui.add(tool(a)).clicked() {
                                m.name_mask.push_str(ta);
                            }
                            if !b.is_empty() && ui.add(tool(b)).clicked() {
                                m.name_mask.push_str(tb);
                            }
                            ui.end_row();
                        }
                    });
                });
                group(ui, "Extension", &mut |ui| {
                    ui.add(egui::TextEdit::singleline(&mut m.ext_mask).desired_width(140.0));
                    for (label, token) in [("[E] Ext.", "[E]"), ("[E#-#] Range", "[E1-3]"), ("[C] Counter", "[C]")] {
                        if ui.add(tool(label)).clicked() {
                            m.ext_mask.push_str(token);
                        }
                    }
                });
                group(ui, "Search & Replace", &mut |ui| {
                    egui::Grid::new("mr-sr").num_columns(2).show(ui, |ui| {
                        ui.label("Search for:");
                        ui.add(egui::TextEdit::singleline(&mut m.search).desired_width(200.0));
                        ui.end_row();
                        ui.label("Replace with:");
                        ui.add(egui::TextEdit::singleline(&mut m.replace).desired_width(200.0));
                        ui.end_row();
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut m.case_sensitive, "Aa").on_hover_text("Match upper/lowercase exactly");
                        ui.checkbox(&mut m.regex, "RegEx").on_hover_text("Regular expressions (off: plain text)");
                    });
                    ui.label(RichText::new("Upper/lowercase").color(p.muted));
                    egui::ComboBox::from_id_salt("mr-case").selected_text(CASES.iter().find(|c| c.0 == m.case).map_or("Unchanged", |c| c.1)).show_ui(
                        ui,
                        |ui| {
                            for (id, label) in CASES {
                                ui.selectable_value(&mut m.case, id, label);
                            }
                        },
                    );
                });
                group(ui, "Define counter [C]", &mut |ui| {
                    egui::Grid::new("mr-c").num_columns(2).show(ui, |ui| {
                        ui.label("Start at:");
                        ui.add(egui::DragValue::new(&mut m.counter_start));
                        ui.end_row();
                        ui.label("Step by:");
                        ui.add(egui::DragValue::new(&mut m.counter_step));
                        ui.end_row();
                        ui.label("Digits:");
                        ui.add(egui::DragValue::new(&mut m.counter_digits).range(1..=10));
                        ui.end_row();
                    });
                });
            });
            ui.add_space(6.0);
            let bottom = 44.0;
            let list_h = (ui.available_height() - bottom).max(80.0);
            egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new("mr-rows").striped(true).num_columns(6).spacing([16.0, 4.0]).show(ui, |ui| {
                    for h in ["Old name", "Ext.", "New name", "Size", "Date", "Location"] {
                        ui.label(RichText::new(h).font(theme::strong_font(13.0)).color(p.muted));
                    }
                    ui.end_row();
                    for r in &m.rows {
                        let old = r["old"].as_str().unwrap_or("");
                        let e = tab_entries.iter().find(|e| e.name.display_lossy() == old);
                        let (stem, ext) = split_ext(old, e.map_or(EntryKind::File, |e| e.kind));
                        ui.label(stem);
                        ui.label(ext);
                        match r["new"].as_str() {
                            Some(n) => ui.label(n),
                            None => ui.label(RichText::new(r["error"]["message"].as_str().unwrap_or("?")).color(p.warn)),
                        };
                        ui.label(e.and_then(|e| e.size.known()).map(format_size).unwrap_or_default());
                        ui.label(e.and_then(|e| e.modified_ns.known()).map(format_time).unwrap_or_default());
                        ui.label(&location);
                        ui.end_row();
                    }
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(&m.status);
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(tool("Close")).clicked() {
                        action = Some("close");
                    }
                    if ui.add(tool("Result list")).clicked() {
                        m.show_results = !m.show_results;
                    }
                    if ui.add_enabled(undo, tool("Undo")).clicked() {
                        action = Some("undo");
                    }
                    let start = egui::Button::new(RichText::new("Start!").strong().color(p.text))
                        .fill(p.accent_soft)
                        .stroke(egui::Stroke::new(1.0, p.accent_border))
                        .min_size(egui::vec2(110.0, 24.0));
                    if ui.add(start).clicked() {
                        action = Some("start");
                    }
                });
            });
            if m.show_results {
                ui.label(if m.results.is_empty() { "Nothing renamed yet.".to_owned() } else { m.results.join("\n") });
            }
        });
        match action {
            Some("start") => self.rename_start(),
            Some("undo") => self.rename_undo(),
            Some("close") => self.multi_rename = None,
            _ => {}
        }
    }

    // --- look ----------------------------------------------------------------------------

    /// Resolves the palette for the chosen theme and mode, and applies it when it changes.
    fn update_look(&mut self, ctx: &egui::Context) {
        if !self.fonts_installed {
            theme::install_fonts(ctx);
            self.fonts_installed = true;
        }
        let generation = self.fe.engine().theme_generation();
        if self.applied.is_none_or(|a| a.0 != generation) && self.appearance_seen.is_some() {
            self.load_look_settings();
        }
        // While a theme's set is edited, that set is shown.
        let dark = self.fe.theme_edit_dark().unwrap_or_else(|| match self.mode {
            ModePref::Dark => true,
            ModePref::Light => false,
            ModePref::System => ctx.system_theme().is_none_or(|t| t == egui::Theme::Dark),
        });
        if self.applied == Some((generation, dark)) {
            return;
        }
        let theme = self.fe.engine().active_theme();
        let base = theme::base_palette(dark);
        self.palette = ThemeInfo::from(theme).palette(dark, &base).unwrap_or(base);
        theme::apply(ctx, &self.palette);
        self.applied = Some((generation, dark));
    }

    /// Appearance from the settings (FC-SET-02); the theme is the engine's active one.
    pub fn load_look_settings(&mut self) {
        let setting = self.fe.engine().setting("appearance").and_then(|v| v.as_str().map(str::to_owned));
        if setting == self.appearance_seen {
            return;
        }
        self.mode = match setting.as_deref() {
            Some("dark") => ModePref::Dark,
            Some("light") => ModePref::Light,
            _ => ModePref::System,
        };
        self.appearance_seen = setting;
    }

    /// Saves the current appearance as a setting.
    fn save_look(&mut self) {
        let mode = match self.mode {
            ModePref::System => "system",
            ModePref::Dark => "dark",
            ModePref::Light => "light",
        };
        self.appearance_seen = Some(mode.to_owned());
        let _ = self.fe.cmd("settings.set", json!({"key": "appearance", "value": mode}));
    }

    /// Shows a theme for this run only (`--theme`); the saved choice is not touched.
    pub fn set_theme(&mut self, id: &str) {
        let _ = self.fe.cmd("theme.preview", json!({"id": id}));
    }

    pub fn set_mode(&mut self, mode: ModePref) {
        self.mode = mode;
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    // --- drawing -------------------------------------------------------------------------

    /// One frame. The host calls it from `egui::Context::run_ui`.
    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.update_look(&ctx);
        self.handle_keys(&ctx);
        self.fe.tick();
        if let Some(text) = self.fe.take_clipboard() {
            ctx.copy_text(text);
        }
        self.frame_no += 1;
        let p = self.palette;
        let chrome = egui::Frame::new().fill(p.chrome).inner_margin(egui::Margin::symmetric(10, 6));
        egui::Panel::top("fc-menu").frame(chrome).show_separator_line(false).show(ui, |ui| self.menu_bar(ui));
        if !self.fe.toolbar().is_empty() {
            let bar = egui::Frame::new().fill(p.toolbar).inner_margin(egui::Margin::symmetric(10, 4));
            egui::Panel::top("fc-toolbar").frame(bar).show_separator_line(false).show(ui, |ui| self.tool_bar(ui));
        }
        egui::Panel::bottom("fc-keys")
            .frame(chrome.inner_margin(egui::Margin::symmetric(12, 8)))
            .show_separator_line(false)
            .show(ui, |ui| self.key_bar(ui));
        egui::Panel::bottom("fc-status")
            .frame(chrome.stroke(egui::Stroke::new(1.0, p.border)))
            .show_separator_line(false)
            .show(ui, |ui| self.status_line(ui));
        if self.fe.command_line().is_some() {
            egui::Panel::bottom("fc-command")
                .frame(chrome.fill(p.sunken))
                .show_separator_line(false)
                .show(ui, |ui| crate::term::command_line(&self.fe, ui, &p));
        }
        if self.fe.review().is_some() {
            egui::Panel::top("fc-review").frame(chrome.fill(p.accent_soft)).show_separator_line(false).show(ui, |ui| self.review_banner(ui));
        }
        if !self.shown_operations().is_empty() {
            egui::Panel::bottom("fc-ops").frame(chrome).show_separator_line(false).show(ui, |ui| self.operations_strip(ui));
        }
        egui::Frame::new().fill(p.background).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            let whole = ui.available_rect_before_wrap();
            let gap = 12.0;
            let (_, row) = crate::term::cell_size(&self.fe, ui.ctx());
            let high = self.fe.terminal_height(whole.height(), crate::term::TITLE, row);
            let above = if high > 0.0 { (whole.height() - high - gap / 2.0).max(0.0) } else { whole.height() };
            let area = egui::Rect::from_min_size(whole.min, egui::vec2(whole.width(), above));
            if high > 0.0 {
                // A click on the panels gives them the keys.
                let on_panels = ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| area.contains(p)));
                if on_panels && !self.fe.modal_open() {
                    self.fe.terminal_focus(false);
                }
                let rect = egui::Rect::from_min_max(egui::pos2(whole.left(), whole.bottom() - high), whole.max);
                self.paste_wanted |= crate::term::draw(&mut self.fe, ui, rect, &p);
                if self.fe.terminal_full() {
                    return;
                }
            }
            let [left, right] = self.fe.panel_widths(area.width(), gap, MIN_PANEL);
            for (side, width) in [left, right].into_iter().enumerate() {
                if width <= 0.0 {
                    continue;
                }
                let x = if side == 0 { area.left() } else { area.right() - width };
                let rect = egui::Rect::from_min_size(egui::pos2(x, area.top()), egui::vec2(width, area.height()));
                ui.scope_builder(egui::UiBuilder::new().id_salt(side).max_rect(rect).layout(egui::Layout::top_down(Align::Min)), |ui| {
                    // What does not fit into a narrow panel must not cover the other one.
                    ui.set_clip_rect(ui.clip_rect().intersect(rect.expand(1.0)));
                    ui.set_min_size(rect.size());
                    self.panel(ui, side);
                });
            }
            if left > 0.0 && right > 0.0 {
                self.splitter(ui, egui::Rect::from_min_size(egui::pos2(area.left() + left, area.top()), egui::vec2(gap, area.height())), area);
            }
        });
        self.scroll_to_cursor = false;
        self.dialogs(&ctx);
        self.collision_dialog(&ctx);
        self.viewer_window(&ctx);
        self.picture_window(&ctx);
        self.keys_help(&ctx);
        self.review_journal(&ctx);
        self.multi_rename_window(&ctx);
        // Only what this frame drew stays wanted and uploaded (FC-VIEW-04).
        self.fe.flush_pictures();
        let frame = self.frame_no;
        self.textures.retain(|_, (_, _, used)| *used == frame);
    }

    /// The line between the panels: drag moves it, a double click makes the panels equal.
    fn splitter(&mut self, ui: &mut Ui, line: egui::Rect, area: egui::Rect) {
        let r = ui.interact(line, egui::Id::unique("fc-split"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if r.double_clicked() {
            self.fe.split_equal();
        } else if r.dragged()
            && let Some(p) = r.interact_pointer_pos()
        {
            self.fe.split_drag(p.x - area.left() - line.width() / 2.0, area.width() - line.width());
            ui.ctx().request_repaint();
        } else if r.drag_stopped() {
            self.fe.split_save();
        }
        if r.hovered() || r.dragged() {
            let grip = egui::Rect::from_center_size(line.center(), egui::vec2(2.0, line.height() - 8.0));
            ui.painter().rect_filled(grip, 1.0, self.palette.accent);
        }
    }

    /// The entry's picture, decoded for at most `max` logical pixels, fitted into `rect` and
    /// never scaled up. `None`: no picture will come; `Some(false)`: it is being decoded.
    fn paint_picture(&mut self, ui: &Ui, side: usize, e: &Entry, max: u32, rect: egui::Rect) -> Option<bool> {
        let ppp = ui.ctx().pixels_per_point();
        let thumb = match self.fe.picture(side, e, (max as f32 * ppp).round() as u32) {
            Picture::Ready(t) => t,
            Picture::Pending => return Some(false),
            Picture::None => return None,
        };
        let frame = self.frame_no;
        let entry = self.textures.entry(Arc::as_ptr(&thumb) as usize).or_insert_with(|| {
            let image = egui::ColorImage::from_rgba_unmultiplied([thumb.width as usize, thumb.height as usize], &thumb.rgba);
            (thumb.clone(), ui.ctx().load_texture("fc-picture", image, egui::TextureOptions::LINEAR), frame)
        });
        entry.2 = frame;
        let size = egui::vec2(thumb.width as f32, thumb.height as f32) / ppp;
        let fit = (rect.width() / size.x).min(rect.height() / size.y).min(1.0);
        let at = egui::Rect::from_center_size(rect.center(), size * fit);
        let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        // colour-audit: allow (white tint: the picture keeps its own colours)
        ui.painter_at(rect).image(entry.1.id(), at, uv, egui::Color32::WHITE);
        Some(true)
    }

    /// Quick View: the preview of the other panel's cursor entry in place of the list.
    fn quick_view(&mut self, ui: &mut Ui, side: usize) {
        let p = self.palette;
        let area = ui.available_rect_before_wrap();
        ui.label(RichText::new("Quick View").font(theme::strong_font(14.0)).color(p.accent));
        let mut picture = None;
        if let Some(preview) = self.fe.preview() {
            ui.label(RichText::new(&preview.title).font(theme::strong_font(15.0)).color(p.text));
            ui.label(RichText::new(&preview.info).color(p.muted));
            ui.add_space(6.0);
            match &preview.content {
                PreviewContent::Picture(e) => picture = Some(e.clone()),
                PreviewContent::Text(v) => {
                    let row_h = ui.text_style_height(&egui::TextStyle::Monospace) + ui.spacing().item_spacing.y;
                    let n = (ui.available_height() / row_h).floor().max(0.0) as usize;
                    if let Some(e) = &v.error {
                        ui.label(RichText::new(e).color(p.warn));
                    } else {
                        let rows = v.rows(n);
                        if rows.is_empty() && v.loading() {
                            ui.spinner();
                        }
                        for row in rows {
                            ui.add(egui::Label::new(RichText::new(row).monospace().color(p.text)).truncate());
                        }
                    }
                }
                PreviewContent::Directory | PreviewContent::Other => {}
            }
        }
        if let Some(e) = picture {
            // The picture's panel is the other one: the source of the preview.
            let rect = ui.available_rect_before_wrap();
            match self.paint_picture(ui, 1 - side, &e, QUICK_VIEW_PICTURE, rect) {
                Some(true) => {}
                Some(false) => {
                    ui.spinner();
                }
                None => {
                    ui.label(RichText::new("No picture could be made of this file").color(p.faint));
                }
            }
        }
        let wheel: f32 =
            ui.input(|i| i.raw.events.iter().filter_map(|e| if let egui::Event::MouseWheel { delta, .. } = e { Some(delta.y) } else { None }).sum());
        if ui.rect_contains_pointer(area) && wheel.abs() > 0.5 {
            self.fe.preview_scroll(if wheel < 0.0 { 3 } else { -3 });
        }
    }

    /// The review's banner: what is being looked at, the counts and the filter.
    fn review_banner(&mut self, ui: &mut Ui) {
        let p = self.palette;
        ui.vertical(|ui| {
            ui.label(RichText::new(self.fe.review_header()).font(theme::strong_font(14.0)).color(p.text));
            ui.label(RichText::new(self.fe.review_summary()).color(p.muted));
        });
    }

    /// The journal of the sandbox (Ctrl+J): the history behind the diff. Not modal; the keys stay the review's.
    fn review_journal(&mut self, ctx: &egui::Context) {
        let Some(j) = self.fe.review().and_then(|r| r.journal.as_ref()) else { return };
        let lines: Vec<String> = j.records.iter().map(ToString::to_string).collect();
        let total = j.total;
        egui::Modal::new(egui::Id::unique("fc-review-journal")).show(ctx, |ui| {
            ui.set_min_width(640.0);
            ui.heading("Journal");
            ui.label(RichText::new(format!("{total} records, the history of operations (the diff is the result)")).color(self.palette.muted));
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for l in &lines {
                    ui.monospace(l);
                }
            });
            ui.label(RichText::new("Ctrl+J or Esc closes").color(self.palette.faint));
        });
    }

    fn menu_bar(&mut self, ui: &mut Ui) {
        let mut act: Option<Action> = None;
        let mut save_look = false;
        let mut chosen_theme = None;
        egui::MenuBar::new().ui(ui, |ui| {
            // Shortcut texts come from the shared keymap (D-32 P8).
            let mut item = |ui: &mut Ui, label: &str, action: Action| {
                if ui.add(egui::Button::new(label).shortcut_text(self.fe.shortcut(action))).clicked() {
                    act = Some(action);
                }
            };
            // The menus are the shared table (the TUI's F9 menu shows the same); separators
            // where the item group changes, Appearance and Theme are the GUI's own.
            let zip_on = self.fe.engine().zip_write();
            let restricted = self.fe.engine().access_policy().is_some();
            for (title, items) in MENU {
                ui.menu_button(*title, |ui| {
                    for (label, action) in *items {
                        match action {
                            Action::AccessPolicy if !restricted => continue,
                            Action::View | Action::Quit | Action::SortName | Action::OtherPanel if *title != "Help" && *title != "Bookmarks" => {
                                ui.separator();
                            }
                            _ => {}
                        }
                        let label = if *action == Action::ZipWrite && zip_on { "✓ Writing into ZIP archives" } else { label };
                        item(ui, label, *action);
                    }
                    if *title == "View" {
                        ui.separator();
                        ui.menu_button("Appearance", |ui| {
                            for (mode, label) in [(ModePref::System, "Follow system"), (ModePref::Dark, "Dark"), (ModePref::Light, "Light")] {
                                if ui.radio(self.mode == mode, label).clicked() {
                                    self.mode = mode;
                                    save_look = true;
                                }
                            }
                        });
                        ui.menu_button("Theme", |ui| {
                            let dark = self.palette.dark;
                            let generation = self.fe.engine().theme_generation();
                            if self.theme_list.0 != generation {
                                self.theme_list = (generation, self.fe.engine().themes().into_iter().map(ThemeInfo::from).collect());
                            }
                            let shown = self.fe.engine().active_theme().id;
                            for t in &self.theme_list.1 {
                                let label =
                                    if t.has(dark) { t.name.clone() } else { format!("{} ({} only)", t.name, if dark { "light" } else { "dark" }) };
                                if ui.add_enabled(t.has(dark), egui::Button::selectable(t.id == shown, label)).clicked() {
                                    chosen_theme = Some(t.id.clone());
                                }
                            }
                        });
                    }
                    if *title == "Help" {
                        ui.label(format!("FileCraft {}", env!("CARGO_PKG_VERSION")));
                        ui.label(RichText::new(format!("Drawn by {}", self.fe.renderer.unwrap_or("?"))).small());
                    }
                });
            }
            // Independent, permanent indicators (ADDON §5), right-aligned: FC-AP-06 one compact,
            // clickable indicator in every restricted session (also with restrictive_root=false;
            // detail with Ctrl+I); FC.08 the sandbox, whose changes never reach the originals.
            let restricted = self.engine().access_policy().is_some();
            let sandbox = self.engine().sandbox_label();
            let sync = self.sync_label();
            let safe = self.safe_mode;
            if restricted || sandbox.is_some() || sync.is_some() || safe {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if safe {
                        let text = RichText::new("SAFE MODE").font(theme::strong_font(12.0)).color(self.palette.warn);
                        let b = ui.add(egui::Button::new(text).stroke(egui::Stroke::new(1.0, self.palette.warn)));
                        if b.on_hover_text("Your settings are not used or changed, no program is started; start again without --safe-mode").clicked()
                        {
                            act = Some(Action::KeysHelp);
                        }
                    }
                    if let Some(label) = sync {
                        let text = RichText::new(label).font(theme::strong_font(12.0)).color(self.palette.accent);
                        if ui.add(egui::Button::new(text)).on_hover_text("The panels go together (Alt+S)").clicked() {
                            act = Some(Action::SyncPanels);
                        }
                    }
                    if restricted {
                        let text = RichText::new("RESTRICTED SESSION ▾").font(theme::strong_font(12.0)).color(self.palette.warn);
                        let b =
                            ui.add(egui::Button::new(text).stroke(egui::Stroke::new(1.0, self.palette.warn))).on_hover_text("Access policy (Ctrl+I)");
                        if b.clicked() {
                            act = Some(Action::AccessPolicy);
                        }
                    }
                    if let Some(label) = &sandbox {
                        let text = RichText::new(format!("SANDBOX {label}")).font(theme::strong_font(12.0)).color(self.palette.warn);
                        ui.add(egui::Label::new(text)).on_hover_text("Changes stay in the sandbox until its owner commits them");
                    }
                });
            }
        });
        if let Some(a) = act {
            self.menu_action(a);
        }
        if let Some(id) = chosen_theme {
            let _ = self.fe.cmd("theme.apply", json!({"id": id}));
        }
        if save_look {
            self.save_look();
        }
    }

    fn key_bar(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let mut clicked = None;
        let bar = if self.fe.review().is_some() {
            REVIEW_KEY_BAR
        } else if self.fe.terminal_focused() {
            TERMINAL_KEY_BAR
        } else {
            KEY_BAR
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for &(usual, label, action) in bar {
                let k = if self.fe.is_usual(action) { usual.to_owned() } else { self.fe.shortcut(action) };
                let font = egui::TextStyle::Button.resolve(ui.style());
                let key_font = theme::strong_font(13.0);
                let kw = ui.painter().layout_no_wrap(k.clone(), key_font.clone(), p.text).size().x + 14.0;
                let lw = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), p.text).size().x;
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(kw + lw + 22.0, 32.0), Sense::click());
                let fill = if resp.hovered() { p.hover } else { p.panel };
                ui.painter().rect(rect, 8.0, fill, egui::Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
                let badge = egui::Rect::from_min_size(rect.min + egui::vec2(6.0, 5.0), egui::vec2(kw, 22.0));
                ui.painter().rect(badge, 5.0, p.accent_soft, egui::Stroke::new(1.0, p.accent_border), egui::StrokeKind::Inside);
                ui.painter().text(badge.center(), egui::Align2::CENTER_CENTER, k, key_font, p.text);
                ui.painter().text(egui::pos2(badge.right() + 8.0, rect.center().y), egui::Align2::LEFT_CENTER, label, font, p.text);
                if resp.clicked() {
                    clicked = Some(action);
                }
            }
        });
        if let Some(action) = clicked {
            self.menu_action(action);
        }
    }

    fn status_line(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let mut search = false;
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::hover());
            icons::paint(ui.painter(), "info", r, p.muted);
            ui.add_space(6.0);
            let tab = self.tab(self.active());
            let total = tab.view_len();
            let sel = tab.selection.len();
            let bytes: u64 = tab.entries.iter().filter(|e| tab.selection.contains(&e.name)).filter_map(|e| e.size.known()).sum();
            let note = if tab.pending.is_some() {
                " · loading…"
            } else if tab.sorting() {
                " · sorting…"
            } else {
                ""
            };
            ui.label(RichText::new(format!("{sel} / {total} selected, {} B{note}", format_size(bytes))).color(p.muted));
            if let Some(space) = self.space_label(self.active()) {
                ui.label(RichText::new(format!("·  {space}")).color(p.muted));
            }
            if let Some(web) = self.fe.web_running() {
                let url = web.lan_url.as_ref().unwrap_or(&web.url);
                let address = url.split('?').next().unwrap_or(url);
                ui.label(RichText::new(format!("·  Web: {address} ({} stops)", self.fe.shortcut(Action::WebServer))).color(p.accent));
            }
            if self.fe.command_line_on() && self.quick.is_none() {
                ui.separator();
                let button = format!("Search  {}", self.fe.shortcut(Action::QuickSearch));
                if ui.small_button(button).clicked() {
                    search = true;
                }
            }
            if let Some(q) = &self.quick {
                ui.separator();
                let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::hover());
                icons::paint(ui.painter(), "search", r, p.accent);
                ui.label(RichText::new(format!("{q}_")).strong());
            }
            if let Some(s) = &self.status {
                ui.separator();
                ui.label(RichText::new(s).color(p.warn));
            }
        });
        if search {
            self.fe.act(Action::QuickSearch);
        }
    }

    /// The path as clickable parts; the leading ones give way when they do not fit.
    fn breadcrumbs(&self, ui: &mut Ui, side: usize) -> Option<usize> {
        let p = self.palette;
        let crumbs = self.fe.crumbs(side);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let room = ui.available_width() - 40.0;
        let width = |label: &str| ui.painter().layout_no_wrap(format!("/{label}"), font.clone(), p.text).size().x;
        let mut used = 0.0;
        let mut first = crumbs.len();
        while first > 0 && (first == crumbs.len() || used + width(&crumbs[first - 1].label) <= room) {
            first -= 1;
            used += width(&crumbs[first].label);
        }
        let mut clicked = None;
        // Each part carries its separator, so the parts read as the path itself; the root alone
        // is `/`, before other parts a disk icon.
        if crumbs.len() > 1 {
            let (r, root) = ui.allocate_exact_size(egui::vec2(16.0, 22.0), Sense::click());
            let r = egui::Rect::from_center_size(r.center(), egui::vec2(14.0, 14.0));
            icons::paint(ui.painter(), "house", r, if root.hovered() { p.text } else { p.muted });
            if root.on_hover_text("/").clicked() {
                clicked = Some(0);
            }
        }
        if first > 1 {
            ui.label(RichText::new("…").color(p.muted));
        }
        for (i, c) in crumbs.iter().enumerate().skip(first.max(usize::from(crumbs.len() > 1))) {
            let here = i + 1 == crumbs.len();
            let part = if c.label == "/" { c.label.clone() } else { format!("/{}", c.label) };
            let text = RichText::new(part).color(if here { p.text } else { p.muted });
            if ui.add(egui::Button::new(text).frame(false)).clicked() {
                clicked = Some(i);
            }
        }
        clicked
    }

    fn tool_bar(&mut self, ui: &mut Ui) {
        let buttons: Vec<(Action, &str)> = self.fe.toolbar().to_vec();
        let mut chosen = None;
        ui.horizontal(|ui| {
            for (action, label) in buttons {
                let tip = self.fe.shortcut(action);
                let button = ui.button(label);
                let button = if tip.is_empty() { button } else { button.on_hover_text(tip) };
                if button.clicked() {
                    chosen = Some(action);
                }
            }
        });
        if let Some(action) = chosen {
            self.menu_action(action);
        }
    }

    /// A square icon button; disabled ones are drawn faint and do not react.
    fn icon_button(&self, ui: &mut Ui, icon: &str, mirrored: bool, enabled: bool, tip: &str) -> bool {
        let p = self.palette;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), if enabled { Sense::click() } else { Sense::hover() });
        if enabled && resp.hovered() {
            ui.painter().rect_filled(rect, 6.0, p.hover);
        }
        let color = if enabled { p.text } else { p.faint.gamma_multiply(0.6) };
        let r = egui::Rect::from_center_size(rect.center(), egui::vec2(20.0, 20.0));
        if mirrored {
            icons::paint_mirrored(ui.painter(), icon, r, color);
        } else {
            icons::paint(ui.painter(), icon, r, color);
        }
        enabled && resp.on_hover_text(tip).clicked()
    }

    fn panel(&mut self, ui: &mut Ui, side: usize) {
        let p = self.palette;
        let active = self.active() == side;
        let border = if active { p.panel_active } else { p.panel_inactive };
        egui::Frame::new()
            .fill(p.panel)
            .corner_radius(theme::corner(&p, 5.0 / 3.0))
            .stroke(egui::Stroke::new(p.metrics.border_width, border))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                self.panel_inner(ui, side, active);
            });
    }

    fn panel_inner(&mut self, ui: &mut Ui, side: usize, active: bool) {
        let p = self.palette;
        let t = target(side);
        let mut nav: Option<(&str, Value)> = None;
        let mut focus = false;
        // Toolbar: back, forward, up, path, refresh, view mode.
        let (can_back, can_fwd, history, path, rights) = {
            let tab = self.tab(side);
            let path = tab.location.as_ref().map(|l| self.engine().display_location(l)).unwrap_or_default();
            let rights = tab.location.as_ref().and_then(|l| self.engine().access_label(l));
            (
                tab.history_index > 0,
                tab.history_index + 1 < tab.history.len(),
                tab.history.iter().rev().map(|l| self.engine().display_location(l)).collect::<Vec<_>>(),
                path,
                rights,
            )
        };
        let loading = self.tab(side).pending.is_some();
        let mut crumb = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if self.icon_button(ui, "arrow-left", false, can_back, "Back (Alt+Left)") {
                nav = Some(("nav.back", json!({"target": t})));
            }
            if self.icon_button(ui, "arrow-left", true, can_fwd, "Forward (Alt+Right)") {
                nav = Some(("nav.forward", json!({"target": t})));
            }
            if self.icon_button(ui, "arrow-up", false, true, "Up (Backspace)") {
                nav = Some(("nav.parent", json!({"target": t})));
            }
            ui.add_space(4.0);
            let right = 2.0 * 36.0;
            let box_w = (ui.available_width() - right).max(80.0);
            egui::Frame::new()
                .fill(p.sunken)
                .corner_radius(8)
                .stroke(egui::Stroke::new(1.0, p.border))
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_width(box_w - 18.0);
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(20.0, 22.0), Sense::hover());
                        icons::paint(ui.painter(), "folder", r, p.muted);
                        // FC-AP-06: what this location allows in a restricted session.
                        if let Some(tag) = rights {
                            let color = if tag == "RW" { p.muted } else { p.warn };
                            ui.label(RichText::new(format!("[{tag}]")).font(theme::strong_font(11.0)).color(color))
                                .on_hover_text("Access in this restricted session (Ctrl+I: policy)");
                        }
                        let edit_w = (ui.available_width() - 28.0).max(20.0);
                        if let Some(mut text) = self.path_edit[side].clone() {
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut text)
                                    .id_salt(("fc-path", side))
                                    .frame(egui::Frame::NONE)
                                    .desired_width(edit_w)
                                    .font(egui::TextStyle::Body)
                                    .text_color(p.text),
                            );
                            if std::mem::take(&mut self.path_focus[side]) {
                                resp.request_focus();
                            }
                            self.path_edit[side] = Some(text.clone());
                            if resp.has_focus() {
                                focus = true;
                            }
                            if resp.lost_focus() {
                                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                    nav = Some(("nav.goto", json!({"target": target(side), "typed": text.trim()})));
                                }
                                self.path_edit[side] = None;
                            }
                        } else {
                            // FC-UX-01: each part goes there; the room after them edits the path.
                            ui.allocate_ui_with_layout(egui::vec2(edit_w, 22.0), egui::Layout::left_to_right(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                ui.spacing_mut().button_padding.x = 0.0;
                                if let Some(i) = self.breadcrumbs(ui, side) {
                                    crumb = Some(i);
                                }
                                let rest = egui::vec2(ui.available_width().max(8.0), 22.0);
                                let (_, edit) = ui.allocate_exact_size(rest, Sense::click());
                                if edit.on_hover_text("Edit the path").clicked() {
                                    self.path_edit[side] = Some(path.clone());
                                    self.path_focus[side] = true;
                                }
                            });
                        }
                        let (r, chev) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), Sense::click());
                        icons::paint(ui.painter(), "chevron-down", r.shrink(2.0), if chev.hovered() { p.text } else { p.muted });
                        egui::Popup::menu(&chev).show(|ui| {
                            if history.is_empty() {
                                ui.label(RichText::new("No history yet").color(p.faint));
                            }
                            for h in history.iter().take(20) {
                                if ui.button(h).clicked() {
                                    nav = Some(("nav.goto", json!({"target": target(side), "typed": h})));
                                }
                            }
                        });
                    });
                });
            if self.icon_button(ui, "refresh-cw", false, !loading, "Refresh (Ctrl+R)") {
                nav = Some(("nav.refresh", json!({"target": t})));
            }
            let brief = self.view_mode[side] == ViewMode::Brief;
            if self.icon_button(ui, if brief { "layout-grid" } else { "list" }, false, true, "Full / Brief (Ctrl+F1, Ctrl+F2)") {
                self.fe.set_view_mode(side, if brief { ViewMode::Full } else { ViewMode::Brief });
                focus = true;
            }
        });
        // Tabs, only when there is more than one.
        let mut clicked_tab = None;
        let mut tab_rects: Vec<egui::Rect> = Vec::new();
        let mut tab_drop = None;
        {
            let panel = &self.engine().session().panels[side];
            if panel.tabs.len() > 1 {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    for (i, tab) in panel.tabs.iter().enumerate() {
                        let name = tab.location.as_ref().map(|l| {
                            let d = self.engine().display_location(l);
                            d.rsplit('/').find(|s| !s.is_empty()).unwrap_or("/").to_owned()
                        });
                        let button = egui::Button::selectable(i == panel.active_tab, name.unwrap_or_else(|| "…".into()));
                        let resp = ui.add(button.sense(Sense::click_and_drag()));
                        // FC-PNL-01: a tab dropped on another one takes its place.
                        tab_rects.push(resp.rect);
                        if resp.drag_stopped() {
                            tab_drop = resp.interact_pointer_pos().map(|at| (i, at.x));
                        }
                        if resp.clicked() {
                            clicked_tab = Some(i);
                        }
                    }
                });
            }
        }
        // G.0R step 3: a Git panel is read-only; the address and the commit it shows.
        if let Some(label) = self.fe.git_label(side) {
            ui.label(RichText::new(label).color(p.warn).small());
        }
        if let Some(label) = self.fe.filter_label(side) {
            ui.label(RichText::new(label).color(p.warn).small());
        }
        ui.add_space(6.0);
        let tab = {
            let panel = &self.engine().session().panels[side];
            &panel.tabs[panel.active_tab]
        };
        let review_rows = self.fe.review().map(|_| self.fe.review_rows(side));
        let view: Rows = match &review_rows {
            Some(r) => r.iter().map(|x| x.entry.clone()).collect::<Vec<_>>().into(),
            None => tab.rows(self.engine().parent_row()),
        };
        let decorate = |i: usize, shown: String| match review_rows.as_ref().and_then(|r| r.get(i)) {
            Some(row) => row.decorate(&shown),
            None => shown,
        };
        let reviewing = review_rows.is_some();
        let cursor = tab.cursor.clone();
        let selection = tab.selection.clone();
        let sort = tab.sort;
        let mode = self.view_mode[side];
        let (row_h, icon_w, _) = self.fe.density();
        let mut clicked: Option<(RawPath, bool, bool)> = None; // name, double, toggle
        let mut sort_click: Option<&str> = None;
        let mut context: Option<RawPath> = None;
        let scroll = self.scroll_to_cursor && active;
        let font = egui::TextStyle::Body.resolve(ui.style());
        let marked = p.text_marked;
        // `colour`: the type colour of the row (FC-VIEW-03); marks and the cursor win over it.
        let row_color = |is_sel: bool, is_cursor: bool, dir: bool, colour: Option<String>| {
            if is_sel {
                marked
            } else if is_cursor && active {
                p.selected_text
            } else {
                colour.and_then(|c| type_colour(&c, &p)).unwrap_or(if dir { p.text_dir } else { p.muted })
            }
        };
        let paint_cursor = |ui: &Ui, rect: egui::Rect| {
            if active {
                ui.painter().rect(rect, 8.0, p.selected, egui::Stroke::new(1.0, p.accent_border), egui::StrokeKind::Inside);
            } else {
                ui.painter().rect_stroke(rect, 8.0, egui::Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
            }
        };
        let mut tree_click: Option<(usize, bool)> = None; // row, on the arrow (toggle) or the name (go)
        let cursor_at = view.iter().position(|e| cursor.as_ref() == Some(&e.name));
        if self.fe.quick_view_side() == Some(side) {
            self.quick_view(ui, side);
        } else if mode == ViewMode::Thumbnails {
            // A grid of pictures; only the visible rows are drawn and only they are decoded.
            let picture_side = self.fe.density().2;
            let (cell_w, cell_h) = (picture_side + 10.0, picture_side + 34.0);
            let columns = ((ui.available_width() / cell_w).floor() as usize).max(1);
            self.fe.grid_columns[side] = columns;
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, cell_h, view.len().div_ceil(columns), |ui, range| {
                let origin = ui.max_rect().min - egui::vec2(0.0, range.start as f32 * cell_h);
                let cell = |n: usize| {
                    let at = egui::vec2((n % columns) as f32 * cell_w, (n / columns) as f32 * cell_h);
                    egui::Rect::from_min_size(origin + at, egui::vec2(cell_w, cell_h))
                };
                if let (true, Some(c)) = (scroll, cursor_at) {
                    jump_to(ui, cell(c), None);
                }
                for (n, e) in view.iter().enumerate().skip(range.start * columns).take(range.len() * columns) {
                    let rect = cell(n).shrink(2.0);
                    let resp = ui.interact(rect, ui.scope_id().with(("thumb", n)), Sense::click());
                    let is_cursor = cursor_at == Some(n);
                    let is_sel = selection.contains(&e.name);
                    if resp.hovered() && !is_cursor {
                        ui.painter().rect_filled(rect, 6.0, p.hover);
                    }
                    if is_cursor {
                        paint_cursor(ui, rect);
                    }
                    let name = e.name.display_lossy();
                    let up = is_parent_row(&e.name);
                    let square = egui::Rect::from_min_size(rect.min + egui::vec2(3.0, 3.0), egui::vec2(picture_side, picture_side));
                    if self.paint_picture(ui, side, e, picture_side as u32, square) != Some(true) {
                        let icon = egui::Rect::from_center_size(square.center(), egui::Vec2::splat((picture_side * 0.45).max(icon_w)));
                        paint_row_icon(ui.painter(), &name, e.kind, up, icon, &p);
                    }
                    let shown = if up {
                        "[..]".to_owned()
                    } else if e.kind == EntryKind::Dir {
                        format!("[{name}]")
                    } else {
                        name.clone()
                    };
                    let color = row_color(is_sel, is_cursor, e.kind == EntryKind::Dir, self.fe.row_color(e));
                    let mut job = egui::text::LayoutJob::simple_singleline(decorate(n, shown), font.clone(), color);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 8.0);
                    let galley = ui.painter().layout_job(job);
                    let pos = egui::pos2(rect.center().x - galley.size().x / 2.0, rect.bottom() - galley.size().y - 4.0);
                    ui.painter().galley(pos, galley, color);
                    if resp.secondary_clicked() && shift_held(ui) {
                        context = Some(e.name.clone());
                    } else if resp.clicked() || resp.double_clicked() || resp.secondary_clicked() {
                        let toggle = resp.secondary_clicked() || ui.input(|i| i.modifiers.command);
                        clicked = Some((e.name.clone(), resp.double_clicked(), toggle));
                    }
                }
            });
        } else if mode == ViewMode::Tree {
            // Directories from the root to the location; the location is the highlighted row.
            let trows = self.fe.tree_rows(side);
            let cur = trows.iter().position(|r| r.current);
            let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
            if let (true, Some(c)) = (self.tree_jump[side], cur) {
                area = area.vertical_scroll_offset((c as f32 - 3.0).max(0.0) * row_h);
                self.tree_jump[side] = false;
            }
            let mut drawn = 0..0;
            area.show_rows(ui, row_h, trows.len(), |ui, range| {
                drawn = range.clone();
                ui.spacing_mut().item_spacing.y = 0.0;
                for (n, r) in trows.iter().enumerate().skip(range.start).take(range.len()) {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), Sense::click());
                    let is_cursor = Some(n) == cur;
                    if resp.hovered() && !is_cursor {
                        ui.painter().rect_filled(rect, 6.0, p.hover);
                    }
                    if is_cursor {
                        paint_cursor(ui, rect);
                        if scroll {
                            ui.scroll_to_rect(rect, None);
                        }
                    }
                    let painter = ui.painter_at(rect);
                    let x = rect.left() + 10.0 + r.depth as f32 * 18.0;
                    let y = rect.center().y;
                    let arrow = egui::Rect::from_center_size(egui::pos2(x + 8.0, y), egui::vec2(16.0, 16.0));
                    if r.expandable {
                        let c = arrow.center();
                        let pts = if r.expanded {
                            vec![c + egui::vec2(-4.0, -2.5), c + egui::vec2(4.0, -2.5), c + egui::vec2(0.0, 3.5)]
                        } else {
                            vec![c + egui::vec2(-2.5, -4.0), c + egui::vec2(-2.5, 4.0), c + egui::vec2(3.5, 0.0)]
                        };
                        painter.add(egui::Shape::convex_polygon(pts, p.muted, egui::Stroke::NONE));
                    }
                    let ir = egui::Rect::from_center_size(egui::pos2(x + 16.0 + icon_w / 2.0 + 4.0, y), egui::vec2(icon_w, icon_w));
                    paint_row_icon(&painter, &r.name, EntryKind::Dir, false, ir, &p);
                    painter.text(
                        egui::pos2(ir.right() + 8.0, y),
                        egui::Align2::LEFT_CENTER,
                        &r.name,
                        font.clone(),
                        row_color(false, is_cursor, true, None),
                    );
                    if resp.clicked() || resp.double_clicked() {
                        let on_arrow = resp.interact_pointer_pos().is_some_and(|q| q.x < arrow.right() + 2.0);
                        tree_click = Some((n, on_arrow || resp.double_clicked()));
                    }
                }
            });
            if let (true, Some(c)) = (scroll, cur)
                && !drawn.contains(&c)
            {
                self.tree_jump[side] = true;
                ui.ctx().request_repaint();
            }
        } else if mode != ViewMode::Brief {
            // Full, Custom Columns and File List draw the columns the frontend gives (FC-VIEW-01/02).
            let list = mode == ViewMode::List;
            let w = ui.available_width();
            let spec = self.fe.columns(side);
            let fixed: f32 = spec.iter().filter(|c| c.key != "name").map(|c| c.width as f32).sum();
            let name_w = (w - fixed).max(120.0);
            let cols: Vec<(&str, f32)> = spec.iter().map(|c| (c.key, if c.key == "name" { name_w } else { c.width as f32 })).collect();
            let show_ext = !reviewing && cols.iter().any(|(k, _)| *k == "extension");
            if !list {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, row_h), Sense::click());
                let hfont = theme::strong_font(14.0);
                let mut x = rect.left();
                for &(key, cw) in &cols {
                    let label = match key {
                        "name" => "Name",
                        "extension" => "Ext",
                        "size" => "Size",
                        "modified" => "Date",
                        _ => "Permissions",
                    };
                    let (anchor, pos) = match key {
                        "name" => (egui::Align2::LEFT_CENTER, x + 14.0),
                        "size" => (egui::Align2::RIGHT_CENTER, x + cw - 12.0),
                        _ => (egui::Align2::LEFT_CENTER, x + 4.0),
                    };
                    let g = ui.painter().layout_no_wrap(label.to_owned(), hfont.clone(), p.muted);
                    let text_rect = anchor.anchor_size(egui::pos2(pos, rect.center().y), g.size());
                    ui.painter().galley(text_rect.min, g, p.muted);
                    if sort.key.as_str() == key {
                        let r = egui::Rect::from_center_size(egui::pos2(text_rect.right() + 10.0, rect.center().y), egui::vec2(14.0, 14.0));
                        icons::paint(ui.painter(), if sort.descending { "arrow-down" } else { "arrow-up" }, r, p.muted);
                    }
                    if resp.clicked() && resp.interact_pointer_pos().is_some_and(|q| q.x >= x && q.x < x + cw) {
                        sort_click = Some(key);
                    }
                    x += cw;
                }
                let y = rect.bottom() + 2.0;
                ui.painter().line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], egui::Stroke::new(1.0, p.divider));
                ui.add_space(6.0);
            }
            let tz = self.time_zone().clone();
            // Rows touch: the virtualizer must count them as they are drawn.
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, view.len(), |ui, range| {
                let first = range.start;
                // By arithmetic: the cursor's row may be far from the ones drawn (End, quick search).
                if let (true, Some(c)) = (scroll, cursor_at) {
                    let top = ui.max_rect().top() + (c as f32 - first as f32) * row_h;
                    let x = ui.max_rect().x_range();
                    jump_to(ui, egui::Rect::from_x_y_ranges(x, top..=top + row_h), None);
                }
                for (k, e) in range.filter_map(|i| view.get(i)).enumerate() {
                    let name = e.name.display_lossy();
                    let (stem, _) = split_ext(&name, e.kind);
                    let is_cursor = cursor.as_ref() == Some(&e.name);
                    let is_sel = selection.contains(&e.name);
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), Sense::click());
                    if (first + k) % 2 == 1 {
                        ui.painter().rect_filled(rect, 6.0, p.row_alt);
                    }
                    if resp.hovered() && !is_cursor {
                        ui.painter().rect_filled(rect, 6.0, p.hover);
                    }
                    if is_cursor {
                        paint_cursor(ui, rect);
                    }
                    let color = row_color(is_sel, is_cursor, e.kind == EntryKind::Dir, self.fe.row_color(e));
                    let painter = ui.painter_at(rect);
                    let y = rect.center().y;
                    let up = is_parent_row(&e.name);
                    let mut x = rect.left();
                    for &(key, cw) in &cols {
                        match key {
                            "name" => {
                                let ir = egui::Rect::from_center_size(egui::pos2(x + 14.0 + icon_w / 2.0, y), egui::vec2(icon_w, icon_w));
                                paint_row_icon(&painter, &name, e.kind, up, ir, &p);
                                // With an extension column the name is the stem; a review and the other modes show it whole.
                                let base = if show_ext { stem } else { name.as_str() };
                                let shown = if up {
                                    "[..]".to_owned()
                                } else if e.kind == EntryKind::Dir {
                                    format!("[{base}]")
                                } else {
                                    base.to_owned()
                                };
                                let shown = decorate(first + k, shown);
                                let name_rect =
                                    egui::Rect::from_min_max(egui::pos2(ir.right() + 10.0, rect.top()), egui::pos2(x + cw - 6.0, rect.bottom()));
                                painter.with_clip_rect(name_rect).text(
                                    egui::pos2(name_rect.left(), y),
                                    egui::Align2::LEFT_CENTER,
                                    shown,
                                    font.clone(),
                                    color,
                                );
                            }
                            "extension" if reviewing || up => {}
                            "size" => {
                                let size = match self.fe.measured_cell(side, &e.name, 13) {
                                    Some(t) if e.kind == filecraft_model::EntryKind::Dir => t,
                                    _ if up => String::new(),
                                    _ => filecraft_frontend::cell(e, "size", &tz),
                                };
                                painter.text(egui::pos2(x + cw - 12.0, y), egui::Align2::RIGHT_CENTER, size, font.clone(), color);
                            }
                            other => {
                                let text = if up { String::new() } else { filecraft_frontend::cell(e, other, &tz) };
                                painter.text(egui::pos2(x + 4.0, y), egui::Align2::LEFT_CENTER, text, font.clone(), color);
                            }
                        }
                        x += cw;
                    }
                    if resp.secondary_clicked() && shift_held(ui) {
                        context = Some(e.name.clone());
                    } else if resp.clicked() || resp.double_clicked() || resp.secondary_clicked() {
                        let toggle = resp.secondary_clicked() || ui.input(|i| i.modifiers.command);
                        clicked = Some((e.name.clone(), resp.double_clicked(), toggle));
                    }
                }
            });
        } else {
            // Brief: names in columns, column-major, like TC; only the visible columns are drawn.
            let (col_w, stride) = (220.0, 226.0);
            let rows = ((ui.available_height() / row_h).floor() as usize).max(1);
            let cols = view.len().div_ceil(rows);
            egui::ScrollArea::horizontal().auto_shrink([false, false]).show_viewport(ui, |ui, viewport| {
                ui.set_width((cols as f32 * stride - 6.0).max(0.0));
                ui.set_height(rows as f32 * row_h);
                let origin = ui.max_rect().min;
                let cell = |n: usize| {
                    let at = egui::vec2((n / rows) as f32 * stride, (n % rows) as f32 * row_h);
                    egui::Rect::from_min_size(origin + at, egui::vec2(col_w, row_h))
                };
                if let (true, Some(c)) = (scroll, cursor_at) {
                    jump_to(ui, cell(c), Some(Align::Center));
                }
                let first = (viewport.min.x / stride).floor().max(0.0) as usize;
                let end = ((viewport.max.x / stride).ceil().max(0.0) as usize).min(cols);
                for (n, e) in view.iter().enumerate().skip(first * rows).take(end.saturating_sub(first) * rows) {
                    let is_cursor = cursor_at == Some(n);
                    let is_sel = selection.contains(&e.name);
                    let name = e.name.display_lossy();
                    let rect = cell(n);
                    let resp = ui.interact(rect, ui.scope_id().with(("brief", n)), Sense::click());
                    if resp.hovered() && !is_cursor {
                        ui.painter().rect_filled(rect, 6.0, p.hover);
                    }
                    if is_cursor {
                        paint_cursor(ui, rect);
                    }
                    let painter = ui.painter_at(rect);
                    let ir = egui::Rect::from_center_size(egui::pos2(rect.left() + 8.0 + icon_w / 2.0, rect.center().y), egui::vec2(icon_w, icon_w));
                    paint_row_icon(&painter, &name, e.kind, is_parent_row(&e.name), ir, &p);
                    let shown = decorate(n, if e.kind == EntryKind::Dir { format!("[{name}]") } else { name });
                    painter.text(
                        egui::pos2(ir.right() + 8.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        shown,
                        font.clone(),
                        row_color(is_sel, is_cursor, e.kind == EntryKind::Dir, self.fe.row_color(e)),
                    );
                    if resp.secondary_clicked() && shift_held(ui) {
                        context = Some(e.name.clone());
                    } else if resp.clicked() || resp.double_clicked() || resp.secondary_clicked() {
                        let toggle = resp.secondary_clicked() || ui.input(|i| i.modifiers.command);
                        clicked = Some((e.name.clone(), resp.double_clicked(), toggle));
                    }
                }
            });
        }
        // Apply clicks after drawing (the session is borrowed while drawing).
        if focus || nav.is_some() || clicked.is_some() || sort_click.is_some() || clicked_tab.is_some() {
            self.focus(side);
        }
        if let Some(i) = crumb {
            self.go_crumb(side, i);
            self.scroll_to_cursor = true;
        }
        if let Some(name) = context {
            self.focus(side);
            self.set_cursor(side, &name);
            self.act(Action::ContextMenu);
        }
        if let Some((c, params)) = nav {
            // Typed paths (address bar, history) go through the engine: virtual when restricted.
            match params.get("typed").and_then(Value::as_str).map(str::to_owned) {
                Some(typed) => self.fe.goto_typed(side, &typed),
                None => self.run(c, params),
            }
            self.scroll_to_cursor = true;
        }
        if let Some((from, x)) = tab_drop
            && let Some(to) = tab_rects.iter().position(|r| x <= r.right()).or(tab_rects.len().checked_sub(1))
            && to != from
        {
            self.run("tab.reorder", json!({"target": target(side), "index": from, "to": to}));
        }
        if let Some(i) = clicked_tab {
            self.run("tab.activate", json!({"target": target(side), "index": i}));
        }
        if let Some(key) = sort_click {
            self.sort_by(key);
        }
        if let Some((index, toggle)) = tree_click {
            self.focus(side);
            if toggle {
                self.fe.tree_toggle(side, index);
            } else {
                self.fe.tree_goto(side, index);
            }
        }
        if let Some((name, double, toggle)) = clicked {
            self.set_cursor(side, &name);
            if toggle {
                self.toggle_selection_at_cursor(false);
            } else if double {
                self.enter();
            }
        }
    }

    fn keys_help(&mut self, ctx: &egui::Context) {
        if !self.show_keys {
            return;
        }
        let mut close = false;
        egui::Modal::new(egui::Id::unique("fc-keys-help")).show(ctx, |ui| {
            ui.set_width(660.0);
            let filter = self.fe.help_filter.clone();
            ui.horizontal(|ui| {
                ui.heading("Keyboard");
                let note = if filter.is_empty() { "type to find a key".to_owned() } else { format!("{filter}_") };
                ui.label(RichText::new(note).color(self.palette.muted));
            });
            let step = std::mem::take(&mut self.fe.help_step);
            let height = (ctx.content_rect().height() - 160.0).max(120.0);
            egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, false]).show(ui, |ui| {
                let sections = self.fe.help_sections();
                if sections.is_empty() {
                    ui.label("no such key");
                }
                for (title, rows) in sections {
                    ui.add_space(8.0);
                    ui.label(RichText::new(title).font(theme::strong_font(14.5)).color(self.palette.accent));
                    egui::Grid::new(("keys", title)).num_columns(2).min_col_width(270.0).spacing([16.0, 5.0]).show(ui, |ui| {
                        for (k, what) in rows {
                            ui.label(RichText::new(k).font(theme::strong_font(13.5)));
                            ui.label(what);
                            ui.end_row();
                        }
                    });
                }
                if step != 0 {
                    ui.scroll_with_delta(egui::vec2(0.0, -(step as f32) * 22.0));
                }
            });
            if ui.button("Close (Esc)").clicked() {
                close = true;
            }
        });
        // Esc is the shared frontend's (it owns the keyboard while the help is open).
        if close {
            self.show_keys = false;
        }
    }

    /// Ctrl+D (D-39): bookmarks by name; the keys are the shared ones (arrows, Enter, `/`, D, F3,
    /// A, Del), a click opens, the row button shows the detail.
    /// Alt+F1 / Alt+F2 (D-44): the drives by letter; a click, a letter or Enter opens one.
    fn drives(&mut self, ctx: &egui::Context, side: usize, cursor: usize) {
        let rows = self.place_rows();
        let mut open = None;
        let mut close = false;
        egui::Modal::new(egui::Id::unique("fc-drives")).show(ctx, |ui| {
            ui.set_min_width(460.0);
            ui.heading(if side == 0 { "Drive: left panel" } else { "Drive: right panel" });
            egui::Grid::new("drives").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                for (i, b) in rows.iter().enumerate() {
                    let (letter, text) = self.place_text(b);
                    ui.label(RichText::new(letter).font(theme::strong_font(13.0)));
                    if ui.selectable_label(i == cursor, text).clicked() {
                        open = Some(i);
                    }
                    ui.end_row();
                }
            });
            ui.label(RichText::new("Letter or Enter open · Esc · Ctrl+D then F2 gives a bookmark a letter").small());
            close = ui.button("Close (Esc)").clicked();
        });
        if let Some(i) = open {
            self.open_drive(side, i);
        } else if close {
            self.dialog = None;
        }
    }

    fn hotlist(&mut self, ctx: &egui::Context) {
        let list = self.hotlist_rows();
        let h = self.hotlist.clone();
        let detail = if h.detail { list.get(h.cursor).map(|b| self.bookmark_detail(b)) } else { None };
        let mut open = None;
        let mut show = None;
        let mut remove = None;
        let mut add = false;
        let mut close = false;
        egui::Modal::new(egui::Id::unique("fc-hotlist")).show(ctx, |ui| {
            ui.set_min_width(520.0);
            ui.heading("Bookmarks");
            if let Some(rows) = &detail {
                egui::Grid::new("bookmark-detail").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                    for (k, v) in rows {
                        ui.label(RichText::new(*k).font(theme::strong_font(13.0)));
                        ui.label(v);
                        ui.end_row();
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("Open (Enter)").clicked() {
                        open = Some(h.cursor);
                    }
                    if ui.button("Back (Esc)").clicked() {
                        show = Some(None);
                    }
                });
                return;
            }
            if let Some(f) = &h.filter {
                ui.label(RichText::new(format!("Find: {f}_")).monospace());
            }
            if list.is_empty() {
                let text = if h.filter.is_some() { "No bookmark of that name." } else { "No bookmarks yet (Ctrl+B or A adds one)." };
                ui.label(RichText::new(text).color(self.palette.faint));
            }
            egui::Grid::new("hotlist").num_columns(4).spacing([12.0, 4.0]).show(ui, |ui| {
                for (i, b) in list.iter().enumerate() {
                    let key = if i < 9 && h.filter.is_none() { format!("{}", i + 1) } else { String::new() };
                    ui.label(RichText::new(key).font(theme::strong_font(13.0)));
                    let place = if b["git"].is_object() {
                        format!("git  {}", b["git"]["url"].as_str().unwrap_or(""))
                    } else {
                        Location::from_json(&b["location"]).map(|l| self.engine().display_location(&l)).unwrap_or_default()
                    };
                    let drive = b["drive"].as_str().map_or(String::new(), |d| format!("{d}:  "));
                    let shown = format!("{drive}{}   {place}", b["label"].as_str().unwrap_or("?"));
                    if ui.selectable_label(i == h.cursor, shown).clicked() {
                        open = Some(i);
                    }
                    if ui.small_button("Detail").clicked() {
                        show = Some(Some(i));
                    }
                    if ui.small_button("Remove").clicked() {
                        remove = b["id"].as_str().map(str::to_owned);
                    }
                    ui.end_row();
                }
            });
            ui.label(
                RichText::new(if h.assign {
                    "Drive letter for the row: press C to Z · Del none · Esc keep"
                } else {
                    "Enter open · / find by name · D or F3 detail · F2 drive letter · Del remove"
                })
                .small(),
            );
            ui.horizontal(|ui| {
                add = ui.button("Add current place (A)").clicked();
                close = ui.button("Close (Esc)").clicked();
            });
        });
        if let Some(i) = open {
            self.open_bookmark(i);
        } else if let Some(s) = show {
            if let Some(i) = s {
                self.hotlist.cursor = i;
            }
            self.hotlist.detail = s.is_some();
        } else if let Some(id) = remove {
            self.remove_bookmark(&id);
        } else if add {
            self.add_bookmark();
        } else if close {
            self.dialog = None;
        }
    }

    /// View → Themes…: a click or the arrows preview, Enter uses, Escape returns (FC-THM-03).
    fn theme_list_window(&mut self, ctx: &egui::Context) {
        let Some(Dialog::Themes { cursor, rows }) = self.fe.dialog.clone() else { return };
        let p = self.palette;
        let status = self.fe.status.clone();
        let (mut pick, mut action, mut ok, mut cancel) = (None, None, false, false);
        egui::Modal::new(egui::Id::unique("fc-themes")).show(ctx, |ui| {
            ui.set_min_width(460.0);
            ui.heading("Themes");
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.6).show(ui, |ui| {
                for (i, r) in rows.iter().enumerate() {
                    let mut label = r.name.clone();
                    if !r.builtin {
                        label.push_str(" (yours)");
                    }
                    if !r.has_dark {
                        label.push_str(" (light only)");
                    }
                    if !r.has_light {
                        label.push_str(" (dark only)");
                    }
                    let item = ui.selectable_label(i == cursor, label);
                    if item.clicked() {
                        pick = Some(i);
                    }
                }
            });
            if let Some(s) = &status {
                ui.label(RichText::new(s).color(p.muted));
            }
            ui.separator();
            ui.horizontal(|ui| {
                for (n, label) in ["Clone (C)", "Edit (E)", "Import (I)", "Export (X)", "Reset (R)", "Dark/light (M)"].into_iter().enumerate() {
                    if ui.button(label).clicked() {
                        action = Some(n);
                    }
                }
            });
            ui.horizontal(|ui| {
                ok = ui.button("Use (Enter)").clicked();
                cancel = ui.button("Cancel (Esc)").clicked();
            });
        });
        if let Some(i) = pick {
            self.fe.theme_select(i);
        }
        match action {
            Some(0) => self.fe.theme_clone(),
            Some(1) => self.fe.theme_edit(),
            Some(2) => self.fe.theme_import_dialog(),
            Some(3) => self.fe.theme_export_dialog(),
            Some(4) => self.fe.theme_reset(),
            Some(5) => self.fe.theme_appearance(),
            _ => {}
        }
        if ok {
            self.fe.confirm_dialog();
        } else if cancel {
            self.fe.close_dialog();
        }
    }

    /// The token editor: a colour picker or a number per row, applied when the mouse is released
    /// (every change is saved, so not on each step of a drag).
    fn theme_editor_window(&mut self, ctx: &egui::Context) {
        let Some(Dialog::ThemeEdit { id, dark, rows, cursor, .. }) = self.fe.dialog.clone() else {
            self.theme_drag = None;
            return;
        };
        let p = self.palette;
        let status = self.fe.status.clone();
        let mut drag = self.theme_drag.take();
        let (mut set, mut toggle, mut back) = (None, false, false);
        egui::Modal::new(egui::Id::unique("fc-theme-edit")).show(ctx, |ui| {
            ui.set_min_width(640.0);
            ui.heading(format!("Edit theme {id} ({})", if dark { "dark" } else { "light" }));
            ui.spacing_mut().item_spacing.y = 2.0;
            let colours = rows.iter().filter(|r| !r.metric).count();
            ui.columns(2, |columns| {
                for (i, r) in rows.iter().enumerate() {
                    // Colours fill the first column and half of the second, the sizes follow.
                    let ui = &mut columns[usize::from(i >= colours.div_ceil(2) + 2)];
                    ui.horizontal(|ui| {
                        let label = RichText::new(r.label).color(if i == cursor { p.accent } else { p.text });
                        ui.add_sized([170.0, 18.0], egui::Label::new(label));
                        if r.token == "font" {
                            for font in ["sans", "mono"] {
                                if ui.selectable_label(r.value == font, font).clicked() {
                                    set = Some((i, font.to_owned()));
                                }
                            }
                        } else if r.metric {
                            let (_, min, max, step) =
                                filecraft_engine::theme::METRICS.iter().copied().find(|m| m.0 == r.token).unwrap_or(("", 0.0, 100.0, 1.0));
                            let held = drag.as_ref().filter(|d| d.0 == i).and_then(|d| d.1.parse::<f64>().ok());
                            let mut v = held.unwrap_or_else(|| r.value.parse().unwrap_or(min));
                            if ui.add(egui::DragValue::new(&mut v).range(min..=max).speed(step / 4.0)).changed() {
                                drag = Some((i, v.to_string()));
                            }
                        } else {
                            let held = drag.as_ref().filter(|d| d.0 == i).map(|d| d.1.clone());
                            let shown = held.unwrap_or_else(|| r.value.clone());
                            let channel = |i: usize| shown.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).unwrap_or(0);
                            let mut rgb = [channel(1), channel(3), channel(5)];
                            if ui.color_edit_button_srgb(&mut rgb).changed() {
                                drag = Some((i, format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])));
                            }
                            ui.label(RichText::new(if shown.is_empty() { "none" } else { &shown }).monospace().color(p.muted));
                        }
                    });
                }
            });
            if let Some(s) = &status {
                ui.colored_label(p.warn, s);
            }
            ui.separator();
            ui.horizontal(|ui| {
                toggle = ui.button("Dark/light (Tab)").clicked();
                back = ui.button("Back (Esc)").clicked();
            });
        });
        if drag.is_some() && !ctx.input(|i| i.pointer.any_down()) {
            set = drag.take();
        }
        self.theme_drag = drag;
        if let Some((row, value)) = set {
            self.fe.theme_set(row, &value);
        }
        if toggle {
            self.fe.theme_toggle_mode();
        } else if back {
            self.fe.close_dialog();
        }
    }

    /// Tools → Keys…: every action with its keys; the shared layer reads the keyboard.
    fn keys_window(&mut self, ctx: &egui::Context) {
        let Some(Dialog::Keys { cursor, filter, ask, note }) = self.dialog.clone() else { return };
        let rows = self.fe.key_rows(&filter);
        let cursor = cursor.min(rows.len().saturating_sub(1));
        let p = self.palette;
        let mut to = None;
        let mut close = false;
        egui::Modal::new(egui::Id::unique("fc-keys")).show(ctx, |ui| {
            ui.set_min_width(560.0);
            ui.heading("Keys");
            ui.label(if filter.is_empty() { "Type to find an action or a key".to_owned() } else { format!("Find: {filter}_") });
            let room = ctx.content_rect().height() * 0.55;
            let h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
            let top = (cursor as f32 * h - room / 2.0).max(0.0);
            let mut area = egui::ScrollArea::vertical().max_height(room).auto_shrink([false, true]);
            // Follow the cursor when a key moved it, leave the wheel alone.
            let id = egui::Id::unique("fc-keys-seen");
            let seen = (cursor, filter.clone());
            if ctx.data(|d| d.get_temp::<(usize, String)>(id)) != Some(seen.clone()) {
                ctx.data_mut(|d| d.insert_temp(id, seen));
                area = area.vertical_scroll_offset(top);
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            area.show_rows(ui, h, rows.len(), |ui, range| {
                for i in range {
                    let r = &rows[i];
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), Sense::click());
                    if i == cursor {
                        ui.painter().rect_filled(rect, 4.0, p.accent_soft);
                    }
                    let keys = if ask.is_some() && i == cursor { "press a key…".to_owned() } else { r.keys.join(", ") };
                    let name = format!("{}{}", if r.context == "review" { "Review: " } else { "" }, r.label);
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    let colour = if r.own { p.accent } else { p.text };
                    ui.painter().text(egui::pos2(rect.left() + 8.0, rect.center().y), egui::Align2::LEFT_CENTER, name, font.clone(), colour);
                    ui.painter().text(egui::pos2(rect.left() + 320.0, rect.center().y), egui::Align2::LEFT_CENTER, keys, font, p.muted);
                    if resp.clicked() {
                        to = Some(i);
                    }
                }
            });
            ui.add_space(6.0);
            if let Some(n) = &note {
                ui.colored_label(p.warn, n);
            }
            ui.label(RichText::new(filecraft_frontend::keymap::HELP).small());
            close = ui.button("Close (Esc)").clicked();
        });
        if close {
            self.fe.close_dialog();
        } else if let Some(i) = to {
            self.dialog = Some(Dialog::Keys { cursor: i, filter, ask: None, note: None });
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if self.dialog == Some(Dialog::Hotlist) {
            self.hotlist(ctx);
            return;
        }
        if let Some(Dialog::Drives { side, cursor }) = self.dialog {
            self.drives(ctx, side, cursor);
            return;
        }
        if self.dialog == Some(Dialog::AccessPolicy) {
            self.access_policy_window(ctx);
            return;
        }
        match self.dialog {
            Some(Dialog::Themes { .. }) => return self.theme_list_window(ctx),
            Some(Dialog::ThemeEdit { .. }) => return self.theme_editor_window(ctx),
            Some(Dialog::Keys { .. }) => return self.keys_window(ctx),
            _ => {}
        }
        let what = self.selection_label().unwrap_or_default();
        let in_archive = self.in_archive();
        let history = self.history(self.active());
        let review_id = self.review().map(|r| r.id.clone()).unwrap_or_default();
        let status = self.status.clone();
        let warn = self.palette.warn;
        let git_rows = self.git_commit_rows();
        let mount_rows = self.git_mount_rows();
        let quota = self.git_quota();
        let context_keys: Vec<String> = match &self.dialog {
            Some(Dialog::Context { items, .. }) => items.iter().map(|(_, a)| self.fe.shortcut(*a)).collect(),
            _ => Vec::new(),
        };
        let web = self.fe.web_running().cloned();
        let qr = self.fe.web_qr();
        let Some(dialog) = self.dialog.as_mut() else { return };
        let mut chosen = false;
        let mut ok = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("fc-dialog")).show(ctx, |ui| {
            ui.set_min_width(420.0);
            match dialog {
                Dialog::Transfer { moving, dest, background } => {
                    ui.heading(if *moving { "Move" } else { "Copy" });
                    ui.label(format!("{what} to:"));
                    ui.add(egui::TextEdit::singleline(dest).desired_width(f32::INFINITY)).request_focus();
                    ui.checkbox(background, "Run in background");
                }
                Dialog::GoTo { path, pick } => {
                    ui.heading("Go to");
                    ui.add(egui::TextEdit::singleline(path).desired_width(f32::INFINITY)).request_focus();
                    if !history.is_empty() {
                        ui.label(RichText::new("History (Up/Down):").small());
                    }
                    for (i, h) in history.iter().take(10).enumerate() {
                        if ui.selectable_label(Some(i) == *pick, h).clicked() {
                            path.clone_from(h);
                            *pick = Some(i);
                        }
                    }
                }
                Dialog::ReviewConfirm { commit, typed } => {
                    ui.heading(if *commit { "Commit the sandbox" } else { "Discard the sandbox" });
                    ui.label(if *commit {
                        "Commit applies ALL the sandbox's changes to the original."
                    } else {
                        "Discard deletes the sandbox's changes; the original stays as it is."
                    });
                    ui.label("Type the whole sandbox ID to confirm:");
                    ui.monospace(review_id.as_str());
                    ui.add(egui::TextEdit::singleline(typed).desired_width(f32::INFINITY)).request_focus();
                }
                Dialog::Mkdir { name } => {
                    ui.heading("New directory");
                    ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY)).request_focus();
                }
                Dialog::Rename { name, .. } => {
                    ui.heading("Rename");
                    ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY)).request_focus();
                }
                Dialog::Remove { permanent, what } if in_archive => {
                    let _ = permanent;
                    ui.heading("Delete from archive");
                    ui.label(format!("Delete {what} from the ZIP archive? This cannot be undone."));
                }
                Dialog::Remove { permanent, what } => {
                    ui.heading(if *permanent { "Delete permanently" } else { "Move to trash" });
                    ui.label(if *permanent { format!("Delete {what}? This cannot be undone.") } else { format!("Move {what} to the trash?") });
                }
                Dialog::Pack { name, zip } => {
                    ui.heading("Pack");
                    ui.label(format!("{what} into a new archive in the other panel:"));
                    ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY)).request_focus();
                    ui.horizontal(|ui| {
                        ui.radio_value(zip, true, "ZIP");
                        ui.radio_value(zip, false, "TAR.GZ");
                    });
                }
                Dialog::Unpack { dest, subdir } => {
                    ui.heading("Unpack");
                    ui.label(format!("{what} to:"));
                    ui.add(egui::TextEdit::singleline(dest).desired_width(f32::INFINITY)).request_focus();
                    ui.checkbox(subdir, "Into a subdirectory named after the archive");
                }
                Dialog::Hotlist | Dialog::AccessPolicy | Dialog::Drives { .. } => {}
                Dialog::BookmarkAdd { label, url, on_url } => {
                    ui.heading("Add bookmark");
                    ui.label("Name (empty: the directory's or repository's name):");
                    let name = ui.add(egui::TextEdit::singleline(label).desired_width(f32::INFINITY));
                    ui.label("Git address (empty: this place), https://… or ssh://…:");
                    let address = ui.add(egui::TextEdit::singleline(url).desired_width(f32::INFINITY));
                    if name.clicked() {
                        *on_url = false;
                    } else if address.clicked() {
                        *on_url = true;
                    }
                    if *on_url {
                        address.request_focus()
                    } else {
                        name.request_focus()
                    }
                    ui.label(RichText::new("Tab switches the field").small());
                }
                Dialog::GitCommits { query, cursor } => {
                    ui.heading("Choose a commit");
                    ui.label("Type to find a branch, tag, message, author or hash:");
                    ui.add(egui::TextEdit::singleline(query).desired_width(f32::INFINITY)).request_focus();
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for (i, r) in git_rows.iter().enumerate() {
                            let text = format!(
                                "{:<6} {:<24} {}",
                                r["kind"].as_str().unwrap_or(""),
                                r["label"].as_str().unwrap_or(""),
                                r["detail"].as_str().unwrap_or("")
                            );
                            let row = ui.selectable_label(i == *cursor, RichText::new(text).monospace());
                            if i == *cursor {
                                row.scroll_to_me(None);
                            }
                            if row.clicked() {
                                *cursor = i;
                                ok = true;
                            }
                        }
                    });
                    if git_rows.is_empty() {
                        ui.label("Nothing found.");
                    }
                    ui.label(RichText::new("Enter show · Up/Down · Esc").small());
                }
                Dialog::GitMounts { cursor, confirm } => {
                    ui.heading("Git mounts and cache");
                    ui.label(format!("Cache quota {}", format_size(quota)));
                    if mount_rows.is_empty() {
                        ui.label("No Git repositories cached (Ctrl+G mounts one).");
                    }
                    for (i, r) in mount_rows.iter().enumerate() {
                        let text = format!(
                            "{} {}   {}",
                            if r["mounted"] == true { "[mounted]" } else { "[cached]" },
                            r["url"].as_str().unwrap_or("?"),
                            format_size(r["bytes"].as_u64().unwrap_or(0))
                        );
                        if ui.selectable_label(i == *cursor, text).clicked() {
                            *cursor = i;
                        }
                    }
                    if *confirm {
                        ui.label(RichText::new("Del again removes this cache; any other key keeps it").color(warn));
                    }
                    ui.label(RichText::new("Enter open · P download the panel's directory · U unmount · Del remove · Esc").small());
                }
                Dialog::SelectMask { mask, select, dirs } => {
                    ui.heading(if *select { "Select by mask" } else { "Unselect by mask" });
                    ui.label("Mask: *, abc.*, several with ; or spaces (empty = *)");
                    ui.add(egui::TextEdit::singleline(mask).hint_text("*").desired_width(f32::INFINITY)).request_focus();
                    ui.checkbox(dirs, "Directories too (F2)");
                }
                Dialog::GitMount { url, ca_file, on_ca } => {
                    ui.heading("Mount Git (read-only)");
                    ui.label("Address: ssh://host/path, user@host:path or https://host/path");
                    let address = ui.add(egui::TextEdit::singleline(url).desired_width(f32::INFINITY));
                    ui.label("CA file to trust (HTTPS only, empty: the system CAs):");
                    let ca = ui.add(egui::TextEdit::singleline(ca_file).desired_width(f32::INFINITY));
                    if address.clicked() {
                        *on_ca = false;
                    } else if ca.clicked() {
                        *on_ca = true;
                    }
                    if *on_ca {
                        ca.request_focus()
                    } else {
                        address.request_focus()
                    }
                    ui.label(RichText::new("Tab switches the field").small());
                }
                Dialog::Filter { mask, kind } => {
                    ui.heading("Filter");
                    ui.label("Name masks (*, ?, several with ;), for files:");
                    ui.add(egui::TextEdit::singleline(mask).desired_width(f32::INFINITY)).request_focus();
                    ui.horizontal(|ui| {
                        for k in [None, Some(FilterKind::File), Some(FilterKind::Dir), Some(FilterKind::Link)] {
                            ui.radio_value(kind, k, kind_label(k));
                        }
                    });
                    ui.label(RichText::new("Up/Down changes the type").small());
                }
                Dialog::Columns { columns, cursor } => {
                    ui.heading("Columns");
                    let mut swap = None;
                    egui::Grid::new("fc-columns").num_columns(5).spacing([12.0, 4.0]).show(ui, |ui| {
                        for (i, c) in columns.iter_mut().enumerate() {
                            let name = c.key == "name";
                            ui.add_enabled(!name, egui::Checkbox::without_text(&mut c.visible));
                            if ui.selectable_label(i == *cursor, column_label(c.key)).clicked() {
                                *cursor = i;
                            }
                            ui.add(egui::DragValue::new(&mut c.width).range(COLUMN_WIDTH).suffix(" px"));
                            if ui.small_button("Up").clicked() && i > 0 {
                                swap = Some((i, i - 1));
                            }
                            if ui.small_button("Down").clicked() {
                                swap = Some((i, i + 1));
                            }
                            ui.end_row();
                        }
                    });
                    if let Some((from, to)) = swap
                        && to < columns.len()
                    {
                        columns.swap(from, to);
                        *cursor = to;
                    }
                    ui.label(RichText::new("Space show/hide · Shift+Up/Down move · Left/Right width. The name takes the room left.").small());
                }
                Dialog::ThemeFile { export, path } => {
                    ui.heading(if export.is_some() { "Export theme" } else { "Import theme" });
                    ui.label("Theme file:");
                    ui.add(egui::TextEdit::singleline(path).desired_width(f32::INFINITY)).request_focus();
                    if let Some(s) = &status {
                        ui.colored_label(warn, s);
                    }
                }
                Dialog::Context { cursor, title, items } => {
                    ui.heading(title.as_str());
                    for (i, (label, _)) in items.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui.selectable_label(i == *cursor, *label).clicked() {
                                *cursor = i;
                                chosen = true;
                            }
                            ui.label(RichText::new(context_keys.get(i).cloned().unwrap_or_default()).small().weak());
                        });
                    }
                }
                Dialog::Toolbar { cursor, items } => {
                    ui.heading("Toolbar");
                    let mut swap = None;
                    egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.6).show(ui, |ui| {
                        egui::Grid::new("fc-toolbar-items").num_columns(4).spacing([12.0, 2.0]).show(ui, |ui| {
                            for (i, t) in items.iter_mut().enumerate() {
                                ui.add(egui::Checkbox::without_text(&mut t.shown));
                                if ui.selectable_label(i == *cursor, t.label).clicked() {
                                    *cursor = i;
                                }
                                if ui.small_button("Up").clicked() && i > 0 {
                                    swap = Some((i, i - 1));
                                }
                                if ui.small_button("Down").clicked() {
                                    swap = Some((i, i + 1));
                                }
                                ui.end_row();
                            }
                        });
                    });
                    if let Some((from, to)) = swap
                        && to < items.len()
                    {
                        items.swap(from, to);
                        *cursor = to;
                    }
                    ui.label(RichText::new("Space show/hide · Shift+Up/Down move").small());
                }
                // Drawn by their own windows.
                Dialog::Themes { .. } | Dialog::ThemeEdit { .. } | Dialog::Keys { .. } => {}
                Dialog::EditCopy { what } => {
                    ui.heading("Edit a copy?");
                    ui.label(format!(
                        "\"{what}\" is inside an archive, which is not edited here. Copy it to the other panel and edit the copy there?"
                    ));
                }
                Dialog::OpenWith { command, always } => {
                    ui.heading("Open with");
                    ui.label(format!("Open {what} with (program and arguments, %f is the file):"));
                    ui.add(egui::TextEdit::singleline(command).desired_width(f32::INFINITY)).request_focus();
                    ui.checkbox(always, "Always open files like this with it");
                }
                Dialog::Execute { what } => {
                    ui.heading("Run program?");
                    ui.label(format!("Run \"{what}\"? It starts in the background, without a terminal."));
                    ui.label(RichText::new("Settings: open.confirm_execute turns this question off.").small());
                }
                Dialog::QuitRunning => {
                    ui.heading("Quit FileCraft?");
                    ui.label("A program is still running in the terminal. Quitting ends it.");
                }
                Dialog::Settings { title, cursor, rows, error } => {
                    use filecraft_frontend::settings_dialog::{ASSOCIATIONS_HELP, Control, KEYS_HELP};
                    ui.heading(*title);
                    egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.65).show(ui, |ui| {
                        egui::Grid::new("fc-settings").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                            for (i, r) in rows.iter_mut().enumerate() {
                                if ui.selectable_label(i == *cursor, r.label).clicked() {
                                    *cursor = i;
                                }
                                match r.control {
                                    Control::Switch => {
                                        let mut on = r.value == "on";
                                        if ui.checkbox(&mut on, "").clicked() {
                                            r.step(true);
                                            *cursor = i;
                                        }
                                    }
                                    Control::Choice(all) => {
                                        ui.horizontal(|ui| {
                                            for c in all {
                                                if ui.selectable_label(r.value == *c, *c).clicked() {
                                                    r.value = (*c).to_owned();
                                                    *cursor = i;
                                                }
                                            }
                                        });
                                    }
                                    Control::Number(..) | Control::Command => {
                                        let width = if r.control == Control::Command { 300.0 } else { 90.0 };
                                        let edit = ui.add(egui::TextEdit::singleline(&mut r.value).desired_width(width));
                                        if edit.clicked() {
                                            *cursor = i;
                                        }
                                        if i == *cursor {
                                            edit.request_focus();
                                        } else if edit.has_focus() {
                                            edit.surrender_focus();
                                        }
                                    }
                                }
                                ui.end_row();
                            }
                        });
                    });
                    if *title == "Associations" {
                        ui.label(RichText::new(ASSOCIATIONS_HELP).small());
                    }
                    if let Some(e) = error {
                        ui.colored_label(warn, e.as_str());
                    }
                    ui.label(RichText::new(KEYS_HELP).small());
                }
                Dialog::FullDisk { needed, free, agreed, .. } => {
                    ui.heading("Not enough space");
                    ui.label(filecraft_frontend::full_disk::headline(*needed, *free));
                    ui.label(filecraft_frontend::full_disk::EXPLAIN);
                    ui.checkbox(agreed, filecraft_frontend::full_disk::TICK);
                }
                Dialog::WebServer { on, port, row, source, large } => {
                    ui.heading("Web server for this directory");
                    // The port field needs an outline to be seen as one.
                    let outline = ui.visuals().text_color();
                    ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, outline);
                    for (i, label) in filecraft_frontend::WEB_OPTIONS.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(if *row == i { ">" } else { " " });
                            if ui.checkbox(&mut on[i], *label).clicked() {
                                *row = i;
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        let on_port = *row == filecraft_frontend::WEB_PORT_ROW;
                        ui.label(if on_port { "> Port:" } else { "  Port:" });
                        let field = ui.add(egui::TextEdit::singleline(port).hint_text("8000, 8080").desired_width(90.0));
                        port.retain(|c| c.is_ascii_digit());
                        port.truncate(5);
                        if field.clicked() {
                            *row = filecraft_frontend::WEB_PORT_ROW;
                        }
                        if on_port {
                            field.request_focus();
                        } else {
                            field.surrender_focus();
                        }
                    });
                    for note in filecraft_frontend::web_notes(source, on[0], *large) {
                        ui.label(RichText::new(note).color(warn));
                    }
                    ui.label(RichText::new("Up/Down row · Space switch · empty port: 8000, else 8080 · Alt+W later stops the server").small());
                }
                Dialog::WebInfo => {
                    ui.heading("Web server is running");
                    if let Some(web) = &web {
                        ui.label(&web.dir);
                        for url in [Some(&web.url), web.lan_url.as_ref()].into_iter().flatten() {
                            let (address, port) = filecraft_engine::host_port(url);
                            for (name, value) in [("Link", url.as_str()), ("Address", address), ("Port", port)] {
                                ui.horizontal(|ui| {
                                    ui.label(name);
                                    // A `&str` buffer: it can be marked, not changed.
                                    let mut text = value;
                                    ui.add(egui::TextEdit::singleline(&mut text).desired_width(360.0));
                                    if ui.button("Copy").clicked() {
                                        ui.ctx().copy_text(value.to_owned());
                                    }
                                });
                            }
                            ui.hyperlink_to("Open in the browser", url);
                        }
                    }
                    if let Some(qr) = &qr {
                        paint_qr(ui, qr);
                    }
                    ui.label(RichText::new("It keeps running after this is closed; Alt+W stops it.").small());
                }
                Dialog::ZipWrite => {
                    ui.heading("Allow writing into ZIP archives?");
                    ui.label(
                        "Every change rewrites the whole archive next to the original and then replaces it. \
                         Large archives take time and need free space for a full copy. TAR, TAR.GZ and \
                         archives inside archives stay read-only.",
                    );
                }
            }
            ui.horizontal(|ui| {
                ok = ui.button("OK (Enter)").clicked();
                cancel = ui.button("Cancel (Esc)").clicked();
            });
        });
        if ok || chosen {
            self.confirm_dialog();
        } else if cancel {
            self.close_dialog();
        }
    }

    /// FC-AP-06: read-only detail of the access policy. Lists of any length scroll; only the
    /// visible rows are laid out (thousands of grants stay cheap), long paths scroll sideways.
    fn access_policy_window(&mut self, ctx: &egui::Context) {
        let p = self.palette;
        let Some(rows) = self.fe.access_rows() else {
            self.fe.close_dialog();
            return;
        };
        let mut close = false;
        egui::Modal::new(egui::Id::unique("fc-access-policy")).show(ctx, |ui| {
            ui.set_min_width(480.0);
            ui.set_max_width(720.0);
            ui.heading("Access Policy");
            egui::Grid::new("fc-access-summary").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                ui.label(RichText::new("ROOT").font(theme::strong_font(13.0)));
                ui.add(egui::Label::new(&rows.root).wrap_mode(egui::TextWrapMode::Wrap));
                ui.end_row();
                ui.label(RichText::new("READ").font(theme::strong_font(13.0)));
                ui.label(&rows.read_mode);
                ui.end_row();
                ui.label(RichText::new("WRITE").font(theme::strong_font(13.0)));
                ui.label(&rows.write_mode);
                ui.end_row();
                ui.label(RichText::new("RESTRICTIVE ROOT").font(theme::strong_font(13.0)));
                ui.label(if rows.restrictive { "TRUE" } else { "FALSE" });
                ui.end_row();
            });
            ui.label(RichText::new("Write implies read. The policy is fixed for this session.").color(p.muted));
            if !rows.rows.is_empty() {
                ui.separator();
                let row_h = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
                egui::ScrollArea::both().id_salt("fc-access-rows").max_height(320.0).auto_shrink([false, true]).show_rows(
                    ui,
                    row_h,
                    rows.rows.len(),
                    |ui, range| {
                        for (kind, path, note) in &rows.rows[range] {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(*kind).color(p.muted).monospace());
                                ui.add(egui::Label::new(path.as_str()).wrap_mode(egui::TextWrapMode::Extend));
                                if !note.is_empty() {
                                    ui.label(RichText::new(format!("[{note}]")).color(p.warn));
                                }
                            });
                        }
                    },
                );
            }
            close = ui.button("Close (Esc)").clicked();
        });
        if close {
            self.fe.close_dialog();
        }
    }

    fn operations_strip(&mut self, ui: &mut Ui) {
        let mut action: Option<(&str, Value)> = None;
        let progress = self.palette.progress;
        for op in self.fe.shown_operations() {
            let id = op["id"].as_u64().unwrap_or(0);
            let state = op["state"].as_str().unwrap_or("");
            let pr = &op["progress"];
            let done = pr["done_bytes"].as_u64().unwrap_or(0);
            let total = pr["total_bytes"].as_u64().unwrap_or(0);
            let frac = if total > 0 { done as f32 / total as f32 } else { 0.0 };
            ui.horizontal(|ui| {
                ui.label(format!("#{id} {} [{state}]", op["kind"].as_str().unwrap_or("")));
                ui.add(egui::ProgressBar::new(frac).fill(progress).desired_width(240.0).show_percentage());
                ui.label(format!("{} / {} B", format_size(done), format_size(total)));
                let running = matches!(state, "running" | "paused" | "queued" | "waiting_for_user" | "planning");
                if running {
                    let paused = op["paused"].as_bool().unwrap_or(false);
                    if ui.button(if paused { "Resume" } else { "Pause" }).clicked() {
                        action = Some((if paused { "operation.resume" } else { "operation.pause" }, json!({"id": id})));
                    }
                    if ui.button("Cancel").clicked() {
                        action = Some(("operation.cancel", json!({"id": id})));
                    }
                    let bg = op["mode"] == "background";
                    if ui.button(if bg { "Foreground" } else { "Background" }).clicked() {
                        action = Some(("operation.set_mode", json!({"id": id, "mode": if bg { "foreground" } else { "background" }})));
                    }
                } else if let Some(f) = op["report"]["failures"].as_array().filter(|f| !f.is_empty()) {
                    ui.label(
                        RichText::new(format!("{} failed: {}", f.len(), f[0]["error"]["message"].as_str().unwrap_or("")))
                            .color(ui.visuals().warn_fg_color),
                    );
                }
            });
        }
        if let Some((c, p)) = action {
            self.run(c, p);
        }
    }

    fn collision_dialog(&mut self, ctx: &egui::Context) {
        let Some(op) = self.pending_decision() else { return };
        let d = &op["decision"];
        // The place comes as a structured subject (review P2), shown as the session shows paths.
        let subject = filecraft_model::Location::from_json(&d["subject"]).ok().map(|l| self.engine().display_location(&l));
        let mut answer: Option<String> = None;
        let mut apply = self.apply_to_rest;
        egui::Modal::new(egui::Id::unique("fc-collision")).show(ctx, |ui| {
            ui.set_min_width(460.0);
            ui.heading("Target exists");
            if let Some(s) = &subject {
                ui.monospace(s);
            }
            ui.label(d["message"].as_str().unwrap_or(""));
            ui.horizontal_wrapped(|ui| {
                for o in d["options"].as_array().into_iter().flatten() {
                    let n = d["options"].as_array().and_then(|a| a.iter().position(|x| x == o)).unwrap_or(0) + 1;
                    if ui.button(format!("{n} {}", o["label"].as_str().unwrap_or("?"))).clicked() {
                        answer = o["id"].as_str().map(str::to_owned);
                    }
                }
            });
            if d["apply_to_rest"].as_bool().unwrap_or(false) {
                ui.checkbox(&mut apply, "Apply to all remaining (A)");
            }
        });
        self.apply_to_rest = apply;
        if let Some(option) = answer {
            self.resolve(&op, &option);
        }
    }

    /// F3 on a picture (D-42 c): a window as large as the FileCraft window; larger pictures
    /// fitted, smaller at 100 %, centred; an animation plays with the delays of its frames.
    fn picture_window(&mut self, ctx: &egui::Context) {
        let Some(view) = self.fe.picture.as_mut() else {
            self.picture_frames = None;
            self.picture_clock = None;
            return;
        };
        // The animation's clock: real time since the last frame drawn.
        let now = std::time::Instant::now();
        let elapsed = self.picture_clock.map_or(0, |t| u32::try_from(now.duration_since(t).as_millis()).unwrap_or(u32::MAX));
        self.picture_clock = Some(now);
        view.advance(elapsed);
        if let Some(delay) = view.delay_ms() {
            ctx.request_repaint_after(std::time::Duration::from_millis(u64::from(delay.min(1000))));
        }
        if let Some(p) = view.picture()
            && self.picture_frames.as_ref().is_none_or(|(q, _)| !Arc::ptr_eq(p, q))
        {
            self.picture_frames = Some((p.clone(), vec![None; p.frames.len()]));
        }
        let frame = view.frame();
        let title = view.title.clone();
        let error = view.error.clone();
        let loading = view.loading();
        let size = view.size();
        let mut close = false;
        let screen = ctx.content_rect();
        let palette = self.palette;
        let frames = &mut self.picture_frames;
        egui::Area::new(egui::Id::unique("fc-picture")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            egui::Frame::window(ui.style()).corner_radius(0).fill(palette.background).show(ui, |ui| {
                let inner = screen.size() - ui.spacing().window_margin.sum() - egui::vec2(2.0, 2.0);
                ui.set_min_size(inner);
                ui.set_max_size(inner);
                ui.horizontal(|ui| {
                    ui.heading(RichText::new(&title).color(palette.text));
                    if let Some((w, h)) = size {
                        ui.label(RichText::new(format!("{w} × {h}")).color(palette.muted));
                    }
                    if ui.button("Close (Esc)").clicked() {
                        close = true;
                    }
                });
                if let Some(e) = &error {
                    ui.label(RichText::new(e).color(palette.warn));
                    return;
                }
                if loading {
                    ui.spinner();
                    return;
                }
                let Some((picture, textures)) = frames.as_mut() else { return };
                let Some(f) = picture.frames.get(frame) else { return };
                let texture = textures[frame].get_or_insert_with(|| {
                    let image = egui::ColorImage::from_rgba_unmultiplied([picture.width as usize, picture.height as usize], &f.rgba);
                    ui.ctx().load_texture("fc-picture-view", image, egui::TextureOptions::LINEAR)
                });
                let room = ui.available_size();
                let scale = PictureView::scale_for((picture.width, picture.height), (room.x, room.y));
                let shown = egui::vec2(picture.width as f32, picture.height as f32) * scale;
                let rect = egui::Rect::from_center_size(ui.available_rect_before_wrap().center(), shown);
                ui.allocate_rect(ui.available_rect_before_wrap(), egui::Sense::hover());
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                // colour-audit: allow (white tint: the picture keeps its own colours)
                ui.painter().image(texture.id(), rect, uv, egui::Color32::WHITE);
            });
        });
        if close {
            self.fe.picture = None;
        }
    }

    fn viewer_window(&mut self, ctx: &egui::Context) {
        if self.viewer.is_none() {
            return;
        }
        let mut close = false;
        let mut toggle = false;
        let mut wrap = false;
        let mut wheel = 0i64;
        let Some(v) = self.fe.viewer.as_mut() else { return };
        // D-42 a: a fixed window as large as the FileCraft window, above everything else.
        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::unique("fc-viewer")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            egui::Frame::window(ui.style()).corner_radius(0).show(ui, |ui| {
                let inner = screen.size() - ui.spacing().window_margin.sum() - egui::vec2(2.0, 2.0);
                ui.set_min_size(inner);
                ui.set_max_size(inner);
                ui.horizontal(|ui| {
                    ui.heading(&v.title);
                    if let Some(total) = v.size {
                        let pct = (v.top().saturating_mul(100)).checked_div(total).unwrap_or(0);
                        ui.label(format!("{} B · {pct}%", format_size(total)));
                    }
                    if !v.hex() && !v.wrap() && v.left() > 0 {
                        ui.label(format!("col {}", v.left() + 1));
                    }
                    if ui.button(if v.hex() { "Text (F4)" } else { "Hex (F4)" }).clicked() {
                        toggle = true;
                    }
                    if !v.hex() && ui.selectable_label(v.wrap(), "Wrap (F2)").clicked() {
                        wrap = true;
                    }
                    if ui.button("Close (Esc)").clicked() {
                        close = true;
                    }
                });
                // FC-VWR-01: the shared viewer gives the rows of a window of the file, cut to the
                // columns that fit (or wrapped at them); scrolling is the shared keys and the wheel.
                let row_h = ui.text_style_height(&egui::TextStyle::Monospace) + ui.spacing().item_spacing.y;
                let char_w = ui.fonts_mut(|f| f.glyph_width(&egui::TextStyle::Monospace.resolve(ui.style()), '0')).max(1.0);
                let page = ((ui.available_height() / row_h).floor() as usize).max(1);
                v.set_page(page);
                v.set_width(((ui.available_width() / char_w).floor() as usize).max(1));
                if let Some(e) = &v.error {
                    ui.label(RichText::new(e).color(ui.visuals().error_fg_color));
                } else {
                    let rows = v.rows(page);
                    if rows.is_empty() && v.loading() {
                        ui.spinner();
                    }
                    let resp = ui
                        .scope(|ui| {
                            ui.set_min_size(ui.available_size());
                            for row in rows {
                                ui.add(egui::Label::new(RichText::new(row).monospace()).extend());
                            }
                        })
                        .response;
                    let dy: f32 = ui.input(|i| {
                        i.raw.events.iter().filter_map(|e| if let egui::Event::MouseWheel { delta, .. } = e { Some(delta.y) } else { None }).sum()
                    });
                    if resp.contains_pointer() && dy.abs() > 0.5 {
                        wheel = if dy < 0.0 { 3 } else { -3 };
                    }
                }
            });
        });
        if wrap {
            v.toggle_wrap();
        }
        if toggle {
            v.toggle_hex();
        }
        if wheel != 0 {
            self.fe.viewer_scroll(wheel);
        }
        if close {
            self.viewer = None;
        }
    }
}

/// Black on white with the quiet zone scanners need, whatever the theme.
fn paint_qr(ui: &mut Ui, rows: &[Vec<bool>]) {
    let width = rows.len() + 8;
    let cell = (200.0 / width as f32).floor().max(2.0);
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(cell * width as f32), egui::Sense::hover());
    // colour-audit: allow (a QR code must be black on white to scan)
    let (light, dark) = (egui::Color32::WHITE, egui::Color32::BLACK);
    ui.painter().rect_filled(rect, 0.0, light);
    for (y, row) in rows.iter().enumerate() {
        for (x, _) in row.iter().enumerate().filter(|(_, on)| **on) {
            let at = rect.min + egui::vec2((x + 4) as f32, (y + 4) as f32) * cell;
            ui.painter().rect_filled(egui::Rect::from_min_size(at, egui::Vec2::splat(cell)), 0.0, dark);
        }
    }
}
