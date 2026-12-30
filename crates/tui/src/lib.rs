//! FileCraft terminal frontend (FC.06b, D-28): two panels in the Norton/Midnight Commander
//! style over the same engine and the same frontend layer as the GUI.
//!
//! [`Tui`] draws [`Frontend`]'s state with ratatui and turns crossterm events into frames of
//! [`Input`]: the shared keymap and modal rules decide what a key does, exactly as in the GUI.
//! Only presentation is the TUI's own: scroll offsets, the focused Multi-Rename field, the F9
//! menu and editing a dialog's text field (the GUI has text widgets for that).

use std::cell::RefCell;
use std::ops::{Deref, DerefMut};
use std::time::{Duration, Instant};

use filecraft_engine::{Engine, Rows, is_parent_row};
use filecraft_frontend::{
    Action, CASES, Dialog, Frontend, InputEvent, KEY_BAR, Key, MENU, Mods, Picture, PictureView, Preview, PreviewContent, REVIEW_KEY_BAR,
    ScriptInput, TERMINAL_KEY_BAR, ViewMode, cell, column_label, fit_size, format_size, kind_label,
};
use filecraft_model::{EntryKind, Location};
use ratatui::Frame;
mod look;
mod pictures;
mod term;

pub use ratatui::crossterm;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Cell, Clear, Paragraph, Row, Table, TableState, Wrap};

const ACCENT: Color = Color::Cyan;
const MARKED: Color = Color::Yellow;
const WARN: Color = Color::LightRed;
const MUTED: Color = Color::DarkGray;

/// The terminal events of one key press, as the shared frontend reads them: a printable key is
/// both a key and typed text (as in egui), BackTab is Shift+Tab.
pub fn input_of(ev: &Event) -> ScriptInput {
    let mut input = ScriptInput::default();
    match ev {
        Event::Key(KeyEvent { code, modifiers, kind, .. }) if *kind != KeyEventKind::Release => {
            let mods = Mods {
                ctrl: modifiers.contains(KeyModifiers::CONTROL),
                shift: modifiers.contains(KeyModifiers::SHIFT),
                alt: modifiers.contains(KeyModifiers::ALT),
            };
            input.mods = mods;
            let key = match code {
                KeyCode::Up => Some(Key::Up),
                KeyCode::Down => Some(Key::Down),
                KeyCode::Left => Some(Key::Left),
                KeyCode::Right => Some(Key::Right),
                KeyCode::PageUp => Some(Key::PageUp),
                KeyCode::PageDown => Some(Key::PageDown),
                KeyCode::Home => Some(Key::Home),
                KeyCode::End => Some(Key::End),
                KeyCode::Enter => Some(Key::Enter),
                KeyCode::Esc => Some(Key::Escape),
                KeyCode::Backspace => Some(Key::Backspace),
                KeyCode::Tab => Some(Key::Tab),
                KeyCode::BackTab => {
                    input.mods.shift = true;
                    Some(Key::Tab)
                }
                KeyCode::Insert => Some(Key::Insert),
                KeyCode::Delete => Some(Key::Delete),
                KeyCode::F(n) => Some(Key::F(*n)),
                KeyCode::Char(' ') => Some(Key::Space),
                KeyCode::Char('+') => Some(Key::Plus),
                KeyCode::Char('-') => Some(Key::Minus),
                KeyCode::Char('*') => Some(Key::NumpadMultiply),
                KeyCode::Char(c) if c.is_ascii_alphanumeric() => Some(Key::Char(c.to_ascii_lowercase())),
                _ => None,
            };
            if let Some(k) = key {
                input.events.push(InputEvent::Key(input.mods, k));
            }
            if let KeyCode::Char(c) = code
                && !mods.ctrl
                && !mods.alt
            {
                input.events.push(InputEvent::Text(c.to_string()));
            }
        }
        Event::Paste(s) => input.events.push(InputEvent::Text(s.clone())),
        _ => {}
    }
    input
}

fn left_over_key(input: &ScriptInput, mods: Mods, key: Key) -> bool {
    input.events.iter().any(|e| matches!(e, InputEvent::Key(m, k) if *k == key && m.matches_logically(mods)))
}

fn left_over_text(input: &ScriptInput) -> String {
    input
        .events
        .iter()
        .filter_map(|e| match e {
            InputEvent::Text(t) => Some(t.as_str()),
            InputEvent::Key(..) => None,
        })
        .collect()
}

/// The F9 menu: every menu item in one sheet, a cursor over the flat list.
struct Menu {
    item: usize,
}

/// Row height and icon size mean nothing in a terminal's cells.
fn in_terminal(action: Action) -> bool {
    !matches!(action, Action::RowsTaller | Action::RowsShorter | Action::IconsLarger | Action::IconsSmaller)
}

fn menu_items() -> Vec<(&'static str, &'static str, Action)> {
    MENU.iter().flat_map(|(title, items)| items.iter().filter(|(_, a)| in_terminal(*a)).map(move |(label, a)| (*title, *label, *a))).collect()
}

/// What a screen cell is, for the mouse (rebuilt on every draw).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    /// Row `index` of the panel's rows (`..` included).
    Row {
        side: usize,
        index: usize,
    },
    /// Row `index` of the tree view of a panel.
    Tree {
        side: usize,
        index: usize,
    },
    Panel(usize),
    /// Part `index` of the path in a panel's title.
    Crumb {
        side: usize,
        index: usize,
    },
    Act(Action),
    MenuItem(usize),
    /// The line between the panels.
    Split,
    /// The built-in terminal and the line above it (D-48).
    Terminal,
    TerminalLine,
}

/// No panel gets narrower than this many columns (FC-PNL-02).
const MIN_PANEL: f32 = 20.0;

/// Two clicks on the same row within this time are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

/// Multi-Rename text fields, then the counter: start, step, digits.
const RENAME_FIELDS: usize = 7;

pub struct Tui {
    fe: Frontend,
    /// Rows scrolled away per panel (the cursor stays visible).
    table: [TableState; 2],
    /// First visible row of the thumbnail grid.
    grid_first: [usize; 2],
    /// First visible column in Brief.
    brief_offset: [usize; 2],
    /// Focused Multi-Rename field: name mask, extension mask, search, replace.
    rename_field: usize,
    policy_scroll: usize,
    menu: Option<Menu>,
    hits: RefCell<Vec<(Rect, Hit)>>,
    last_click: Option<(usize, usize, Instant)>,
    rename_scroll: usize,
    help_scroll: usize,
    /// Where the panels are, for dragging the line between them.
    panels: Rect,
    /// The line is being dragged; whether it moved.
    drag: Option<bool>,
    last_split_click: Option<Instant>,
    /// The cursor shape the outer terminal was told (DECSCUSR; 0: its own).
    cursor_shape: u8,
    /// The line above the terminal is being dragged; the part of the screen it divides.
    term_drag: bool,
    /// A button went down over the terminal's cells; where those are.
    term_mouse: bool,
    term_body: Rect,
    middle: Rect,
    /// The F3 picture as last drawn, and when its animation last moved.
    picture_cache: pictures::Cache,
    picture_clock: Option<Instant>,
    /// The colours of the active theme, for the generation and mode they were resolved at.
    look: look::Cache,
}

impl Deref for Tui {
    type Target = Frontend;
    fn deref(&self) -> &Frontend {
        &self.fe
    }
}

impl DerefMut for Tui {
    fn deref_mut(&mut self) -> &mut Frontend {
        &mut self.fe
    }
}

impl Tui {
    pub fn new(engine: Engine) -> Tui {
        let mut fe = Frontend::new(engine);
        // Programs started with Enter run here, in the foreground (D-34 a).
        fe.terminal = true;
        Tui {
            fe,
            table: [TableState::default(), TableState::default()],
            grid_first: [0, 0],
            brief_offset: [0, 0],
            rename_field: 0,
            policy_scroll: 0,
            menu: None,
            hits: RefCell::new(Vec::new()),
            last_click: None,
            rename_scroll: 0,
            help_scroll: 0,
            panels: Rect::ZERO,
            drag: None,
            last_split_click: None,
            cursor_shape: 0,
            term_drag: false,
            term_mouse: false,
            term_body: Rect::ZERO,
            middle: Rect::ZERO,
            picture_cache: pictures::Cache::default(),
            picture_clock: None,
            look: look::Cache::default(),
        }
    }

    pub fn frontend(&self) -> &Frontend {
        &self.fe
    }

    pub fn frontend_mut(&mut self) -> &mut Frontend {
        &mut self.fe
    }

    fn modal(&self) -> bool {
        let fe = &self.fe;
        fe.viewer.is_some()
            || fe.picture.is_some()
            || fe.show_keys
            || fe.multi_rename.is_some()
            || fe.dialog.is_some()
            || fe.pending_decision().is_some()
    }

    /// One terminal event is one frame of input.
    pub fn event(&mut self, ev: Event) {
        if let Event::Mouse(m) = ev {
            self.mouse(m);
            return;
        }
        if self.fe.terminal_focused() && self.menu.is_none() {
            match &ev {
                Event::Paste(s) => self.fe.terminal_paste(s),
                _ => {
                    if let Some((mods, code)) = term::key_of(&ev) {
                        self.fe.terminal_key(mods, code);
                    }
                }
            }
            return;
        }
        let mut input = input_of(&ev);
        if input.events.is_empty() {
            return;
        }
        // The F9 menu is the TUI's own (the GUI has a menu bar).
        if self.menu.is_some() {
            self.menu_input(&input);
            return;
        }
        if !self.modal() && self.fe.quick.is_none() && self.fe.review().is_none() && left_over_key(&input, Mods::NONE, Key::F(9)) {
            self.menu = Some(Menu { item: 0 });
            return;
        }
        let field_before = self.fe.dialog.as_ref().is_some_and(|d| d.clone().field_mut().is_some());
        let policy_before = self.fe.dialog == Some(Dialog::AccessPolicy);
        let rename_before = self.fe.multi_rename.is_some();
        self.fe.handle_input(&mut input);
        self.fe.tick();
        // What the shared layer left over belongs to the open dialog's own controls.
        if field_before {
            self.edit_dialog(&input);
        } else if policy_before && self.fe.dialog == Some(Dialog::AccessPolicy) {
            let n = self.fe.access_rows().map_or(0, |r| r.rows.len());
            self.policy_scroll = scroll(self.policy_scroll, &input, n);
        } else if rename_before && self.fe.multi_rename.is_some() {
            self.rename_input(&input);
        }
    }

    /// What the outer terminal should do besides showing the screen: ring, take text into its
    /// clipboard (OSC 52; terminals that do not know it ignore it), change the cursor's shape.
    pub fn to_terminal(&mut self, out: &mut dyn std::io::Write) -> std::io::Result<()> {
        let mut bytes: Vec<u8> = Vec::new();
        if self.fe.take_bell_alert() {
            bytes.push(7);
        }
        if let Some(text) = self.fe.take_clipboard() {
            bytes.extend(format!("\x1b]52;c;{}\x07", term::base64(text.as_bytes())).bytes());
            self.fe.status = Some("Copied (if your terminal allows it: OSC 52)".into());
        }
        let shape = if self.fe.terminal_focused() { term::shape(self.fe.terminal_cursor()) } else { 0 };
        if shape != self.cursor_shape {
            self.cursor_shape = shape;
            bytes.extend(format!("\x1b[{shape} q").bytes());
        }
        if bytes.is_empty() {
            return Ok(());
        }
        out.write_all(&bytes)?;
        out.flush()
    }

    /// The topmost thing drawn at a cell.
    fn hit(&self, x: u16, y: u16) -> Option<Hit> {
        self.hits.borrow().iter().rev().find(|(r, _)| r.contains(ratatui::layout::Position::new(x, y))).map(|(_, h)| *h)
    }

    /// The mouse does what it does in the GUI: a click focuses a panel and moves its cursor, a
    /// double click opens, a right click selects, the wheel moves the cursor or scrolls the open
    /// viewer or Multi-Rename preview; the key bar and the F9 menu are clickable.
    fn mouse(&mut self, m: MouseEvent) {
        let hit = self.hit(m.column, m.row);
        match m.kind {
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let down = m.kind == MouseEventKind::ScrollDown;
                let step = |pos: usize, n: usize| if down { (pos + 3).min(n.saturating_sub(1)) } else { pos.saturating_sub(3) };
                if self.fe.show_keys {
                    self.fe.help_step += if down { 3 } else { -3 };
                } else if !self.modal() && self.menu.is_none() && matches!(hit, Some(Hit::Terminal | Hit::TerminalLine)) {
                    self.terminal_mouse(m);
                } else if self.fe.viewer.is_some() {
                    self.fe.viewer_scroll(if down { 3 } else { -3 });
                } else if let Some(mr) = &self.fe.multi_rename {
                    self.rename_scroll = step(self.rename_scroll, mr.rows.len());
                } else if !self.modal()
                    && self.menu.is_none()
                    && let Some(Hit::Panel(side)) = hit
                    && self.fe.quick_view_side() == Some(side)
                {
                    self.fe.preview_scroll(if down { 3 } else { -3 });
                } else if !self.modal()
                    && self.menu.is_none()
                    && let Some(Hit::Row { side, .. } | Hit::Tree { side, .. } | Hit::Panel(side)) = hit
                {
                    self.fe.focus(side);
                    for _ in 0..3 {
                        self.fe.act(if down { Action::CursorDown } else { Action::CursorUp });
                    }
                }
            }
            MouseEventKind::Down(button) => {
                if self.menu.is_some() {
                    self.menu = None;
                    if let (MouseButton::Left, Some(Hit::MenuItem(i))) = (button, hit) {
                        self.fe.act(menu_items()[i].2);
                        self.fe.scroll_to_cursor = true;
                    }
                    return;
                }
                if self.modal() {
                    return;
                }
                if hit == Some(Hit::Terminal) {
                    self.fe.terminal_focus(true);
                    self.terminal_mouse(m);
                    self.term_mouse = true;
                    return;
                }
                // A click outside the terminal gives the keys back to the panels.
                self.fe.terminal_focus(
                    matches!(hit, Some(Hit::Terminal | Hit::TerminalLine)) || matches!(hit, Some(Hit::Act(_))) && self.fe.terminal_focused(),
                );
                match (button, hit) {
                    (MouseButton::Left, Some(Hit::TerminalLine)) => self.term_drag = true,
                    (_, Some(Hit::Row { side, index })) => {
                        self.fe.focus(side);
                        let name = self.fe.tab(side).rows(self.fe.engine().parent_row()).get(index).map(|e| e.name.clone());
                        let Some(name) = name else { return };
                        self.fe.set_cursor(side, &name);
                        if button == MouseButton::Right {
                            self.fe.toggle_selection_at_cursor(false);
                        } else if button == MouseButton::Left {
                            let now = Instant::now();
                            let double = self.last_click.is_some_and(|(s, i, t)| s == side && i == index && now.duration_since(t) < DOUBLE_CLICK);
                            self.last_click = if double { None } else { Some((side, index, now)) };
                            if double {
                                self.fe.enter();
                            }
                        }
                    }
                    (MouseButton::Left, Some(Hit::Tree { side, index })) => {
                        self.fe.focus(side);
                        let now = Instant::now();
                        let double = self.last_click.is_some_and(|(s, i, t)| s == side && i == index && now.duration_since(t) < DOUBLE_CLICK);
                        self.last_click = if double { None } else { Some((side, index, now)) };
                        if double {
                            self.fe.tree_toggle(side, index);
                        } else {
                            self.fe.tree_goto(side, index);
                        }
                    }
                    (MouseButton::Left, Some(Hit::Crumb { side, index })) => self.fe.go_crumb(side, index),
                    (_, Some(Hit::Panel(side) | Hit::Crumb { side, .. })) => self.fe.focus(side),
                    (MouseButton::Left, Some(Hit::Act(a))) => self.fe.act(a),
                    (MouseButton::Left, Some(Hit::Split)) => {
                        let now = Instant::now();
                        if self.last_split_click.is_some_and(|t| now.duration_since(t) < DOUBLE_CLICK) {
                            self.last_split_click = None;
                            self.fe.split_equal();
                        } else {
                            self.last_split_click = Some(now);
                            self.drag = Some(false);
                        }
                    }
                    _ => {}
                }
            }
            MouseEventKind::Drag(_) | MouseEventKind::Up(_) if self.term_mouse => {
                self.term_mouse = matches!(m.kind, MouseEventKind::Drag(_));
                self.terminal_mouse(m);
            }
            MouseEventKind::Moved if hit == Some(Hit::Terminal) && !self.modal() && self.menu.is_none() => self.terminal_mouse(m),
            MouseEventKind::Drag(MouseButton::Left) if self.term_drag => {
                self.fe.terminal_drag(f32::from(self.middle.bottom().saturating_sub(m.row)), f32::from(self.middle.height));
            }
            MouseEventKind::Up(MouseButton::Left) if self.term_drag => {
                self.term_drag = false;
                self.fe.terminal_height_save();
            }
            MouseEventKind::Drag(MouseButton::Left) if self.drag.is_some() => {
                self.drag = Some(true);
                self.last_split_click = None;
                self.fe.split_drag(f32::from(m.column.saturating_sub(self.panels.x)), f32::from(self.panels.width));
            }
            MouseEventKind::Up(MouseButton::Left) if self.drag.take() == Some(true) => self.fe.split_save(),
            _ => {}
        }
    }

    /// The mouse over the terminal's cells; beyond them it acts at the nearest one.
    fn terminal_mouse(&mut self, m: MouseEvent) {
        let body = self.term_body;
        let row = m.row.clamp(body.y, body.bottom().saturating_sub(1).max(body.y)) - body.y;
        let col = m.column.clamp(body.x, body.right().saturating_sub(1).max(body.x)) - body.x;
        let mods = Mods {
            ctrl: m.modifiers.contains(KeyModifiers::CONTROL),
            shift: m.modifiers.contains(KeyModifiers::SHIFT),
            alt: m.modifiers.contains(KeyModifiers::ALT),
        };
        if let Some(what) = term::mouse_of(m.kind) {
            // A terminal cannot hand over its clipboard: a right click without a mark does nothing.
            self.fe.terminal_mouse(what, row, col, mods);
        }
    }

    fn menu_input(&mut self, input: &ScriptInput) {
        let items = menu_items();
        let Some(menu) = self.menu.as_mut() else { return };
        let n = items.len();
        if left_over_key(input, Mods::NONE, Key::Escape) || left_over_key(input, Mods::NONE, Key::F(9)) {
            self.menu = None;
        } else if left_over_key(input, Mods::NONE, Key::Up) {
            menu.item = (menu.item + n - 1) % n;
        } else if left_over_key(input, Mods::NONE, Key::Down) {
            menu.item = (menu.item + 1) % n;
        } else if left_over_key(input, Mods::NONE, Key::Right) {
            // The next menu's first item, or the one before.
            let title = items[menu.item].0;
            menu.item = (menu.item..n).find(|i| items[*i].0 != title).unwrap_or(0);
        } else if left_over_key(input, Mods::NONE, Key::Left) {
            let title = items[menu.item].0;
            let before = items[..menu.item].iter().rev().find(|i| i.0 != title).map_or(items[n - 1].0, |i| i.0);
            menu.item = items.iter().position(|i| i.0 == before).unwrap_or(0);
        } else if left_over_key(input, Mods::NONE, Key::Home) {
            menu.item = 0;
        } else if left_over_key(input, Mods::NONE, Key::End) {
            menu.item = n - 1;
        } else if left_over_key(input, Mods::NONE, Key::Enter) {
            let action = items[menu.item].2;
            self.menu = None;
            self.fe.act(action);
            self.fe.scroll_to_cursor = true;
        }
    }

    /// Typing, Backspace and F2 (the option) in a dialog with a text field.
    fn edit_dialog(&mut self, input: &ScriptInput) {
        let typed = left_over_text(input);
        let back = left_over_key(input, Mods::NONE, Key::Backspace);
        let toggle = left_over_key(input, Mods::NONE, Key::F(2));
        let Some(d) = self.fe.dialog.as_mut() else { return };
        if toggle {
            match d {
                Dialog::Transfer { background, .. } => *background = !*background,
                Dialog::Pack { zip, name } => {
                    *zip = !*zip;
                    let stem = name.strip_suffix(".zip").or_else(|| name.strip_suffix(".tar.gz")).unwrap_or(name).to_owned();
                    *name = format!("{stem}{}", if *zip { ".zip" } else { ".tar.gz" });
                }
                Dialog::Unpack { subdir, .. } => *subdir = !*subdir,
                Dialog::OpenWith { always, .. } => *always = !*always,
                _ => {}
            }
        }
        if let Some(field) = d.field_mut() {
            if back {
                field.pop();
            }
            field.push_str(&typed);
        }
    }

    /// Multi-Rename: Tab moves between the text fields, typing edits the focused one; Enter is
    /// Start!, Ctrl+Z Undo, F2 RegEx, F4 upper/lowercase match, F5 the case conversion.
    fn rename_input(&mut self, input: &ScriptInput) {
        if left_over_key(input, Mods::SHIFT, Key::Tab) {
            self.rename_field = (self.rename_field + RENAME_FIELDS - 1) % RENAME_FIELDS;
        } else if left_over_key(input, Mods::NONE, Key::Tab) {
            self.rename_field = (self.rename_field + 1) % RENAME_FIELDS;
        }
        if left_over_key(input, Mods::NONE, Key::Enter) {
            self.fe.rename_start();
            return;
        }
        if left_over_key(input, Mods::CTRL, Key::Char('z')) {
            self.fe.rename_undo();
            return;
        }
        let rows = self.fe.multi_rename.as_ref().map_or(0, |m| m.rows.len());
        self.rename_scroll = scroll(self.rename_scroll, input, rows);
        let typed = left_over_text(input);
        let back = left_over_key(input, Mods::NONE, Key::Backspace);
        let field = self.rename_field;
        let Some(m) = self.fe.multi_rename.as_mut() else { return };
        if left_over_key(input, Mods::NONE, Key::F(2)) {
            m.regex = !m.regex;
        }
        if left_over_key(input, Mods::NONE, Key::F(4)) {
            m.case_sensitive = !m.case_sensitive;
        }
        if left_over_key(input, Mods::NONE, Key::F(5)) {
            let i = CASES.iter().position(|c| c.0 == m.case).unwrap_or(0);
            m.case = CASES[(i + 1) % CASES.len()].0;
        }
        // The counter fields take digits (the step also a minus); an emptied field is 0.
        let number = |v: String, minus: bool| {
            let mut t = if v == "0" { String::new() } else { v };
            if back {
                t.pop();
            }
            for c in typed.chars() {
                if c.is_ascii_digit() || minus && c == '-' && t.is_empty() {
                    t.push(c);
                }
            }
            t
        };
        match field {
            0 => edit_text(&mut m.name_mask, back, &typed),
            1 => edit_text(&mut m.ext_mask, back, &typed),
            2 => edit_text(&mut m.search, back, &typed),
            3 => edit_text(&mut m.replace, back, &typed),
            4 => m.counter_start = number(m.counter_start.to_string(), false).parse().unwrap_or(0),
            5 => m.counter_step = number(m.counter_step.to_string(), true).parse().unwrap_or(0),
            _ => m.counter_digits = number(m.counter_digits.to_string(), false).parse::<u64>().unwrap_or(0).min(20),
        }
        self.fe.tick();
    }

    // --- drawing -------------------------------------------------------------------------

    /// Draws the whole screen.
    pub fn draw(&mut self, frame: &mut Frame) {
        self.hits.get_mut().clear();
        self.look.update(&self.fe);
        if self.fe.multi_rename.is_none() {
            self.rename_scroll = 0;
            self.rename_field = 0;
        }
        let area = frame.area();
        if area.width < 4 || area.height < 4 {
            frame.render_widget(Paragraph::new("FileCraft"), area);
            return;
        }
        let ops = self.fe.shown_operations().len().min(3) as u16;
        let review = u16::from(self.fe.review().is_some());
        let toolbar = u16::from(!self.fe.toolbar().is_empty());
        let line = u16::from(self.fe.command_line().is_some());
        let [title, tools, summary, panels, ops_area, command, status, keys] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(toolbar),
            Constraint::Length(review),
            Constraint::Fill(1),
            Constraint::Length(ops),
            Constraint::Length(line),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(area);
        self.title_bar(frame, title);
        if toolbar == 1 {
            self.tool_row(frame, tools);
        }
        if review == 1 {
            frame.render_widget(Line::styled(format!(" {}", self.fe.review_summary()), Style::new().fg(ACCENT)), summary);
        }
        self.middle = panels;
        let high = (self.fe.terminal_height(f32::from(panels.height), 1.0, 1.0) as u16).min(panels.height);
        let below = Rect { y: panels.bottom() - high, height: high, ..panels };
        let panels = Rect { height: panels.height - high, ..panels };
        self.panels = panels;
        let [left, right] = if panels.height == 0 { [0, 0] } else { self.fe.panel_widths(f32::from(panels.width), 0.0, MIN_PANEL).map(|w| w as u16) };
        let cursor = if high > 0 {
            self.hits.get_mut().push((below, Hit::Terminal));
            self.hits.get_mut().push((Rect { height: 1, ..below }, Hit::TerminalLine));
            let panel = self.look.colors().map(|c| c.panel);
            self.term_body = Rect { y: below.y + 1, height: below.height.saturating_sub(1), ..below };
            term::draw(&mut self.fe, frame, below, panel)
        } else {
            None
        };
        if let Some(at) = cursor.filter(|_| self.menu.is_none()) {
            frame.set_cursor_position(at);
        }
        if left > 0 {
            self.panel(frame, Rect { width: left, ..panels }, 0);
        }
        if right > 0 {
            self.panel(frame, Rect { x: panels.x + left, width: right, ..panels }, 1);
        }
        if left > 0 && right > 0 {
            // Both borders at the line can be grabbed.
            self.hits.get_mut().push((Rect { x: panels.x + left - 1, width: 2, ..panels }, Hit::Split));
        }
        self.operations(frame, ops_area);
        if line == 1 {
            self.command_line(frame, command);
        }
        self.status_line(frame, status);
        let items = if self.fe.review().is_some() {
            REVIEW_KEY_BAR
        } else if self.fe.terminal_focused() {
            TERMINAL_KEY_BAR
        } else {
            KEY_BAR
        };
        let bar = key_bar(&self.fe, frame, keys, items);
        self.hits.get_mut().extend(bar.into_iter().map(|(r, a)| (r, Hit::Act(a))));
        self.fe.scroll_to_cursor = false;
        if let Some(v) = self.fe.viewer.as_mut() {
            // D-42 a: the viewer fills the window; a page and a row are what fits inside its frame.
            v.set_page(usize::from(area.height.saturating_sub(2)));
            v.set_width(usize::from(area.width.saturating_sub(2)));
            self.viewer(frame, area);
        }
        self.picture_window(frame, area);
        // What was asked for in this frame is what is decoded next.
        self.fe.flush_pictures();
        if let Some(j) = self.fe.review().and_then(|r| r.journal.as_ref()) {
            let mut lines =
                vec![Line::styled(format!("{} records, the history of operations (the diff is the result)", j.total), Style::new().fg(MUTED))];
            lines.extend(j.records.iter().map(|r| Line::raw(r.to_string())));
            lines.push(Line::styled("Ctrl+J or Esc closes", Style::new().fg(MUTED)));
            popup(frame, area, "Journal", lines, area.width.saturating_sub(4));
        }
        let marks = match self.fe.dialog {
            Some(Dialog::Hotlist) => self.bookmark_lines(),
            Some(Dialog::Drives { .. }) => self.drive_lines(),
            _ => Vec::new(),
        };
        self.dialog(frame, area, marks);
        self.collision(frame, area);
        if self.fe.multi_rename.is_some() {
            self.multi_rename(frame, area);
        }
        if self.fe.show_keys {
            self.key_help(frame, area);
        }
        if let Some(m) = &self.menu {
            let items = menu(&self.fe, frame, area, m.item);
            self.hits.get_mut().extend(items.into_iter().map(|(r, i)| (r, Hit::MenuItem(i))));
        }
        self.look.paint(frame.buffer_mut(), area);
    }

    /// F3 on a picture: over the whole screen, two pixels per cell.
    fn picture_window(&mut self, frame: &mut Frame, area: Rect) {
        let Some(view) = self.fe.picture.as_mut() else {
            self.picture_clock = None;
            return;
        };
        let now = Instant::now();
        let passed = self.picture_clock.map_or(0, |t| u32::try_from(now.duration_since(t).as_millis()).unwrap_or(u32::MAX));
        self.picture_clock = Some(now);
        view.advance(passed);
        let size = view.size().map(|(w, h)| format!("· {w}×{h} ")).unwrap_or_default();
        let block = Block::bordered()
            .title(format!(" {} {size}", view.title))
            .title_bottom(" Esc/F3 close · F4 text or hex ")
            .border_style(Style::new().fg(ACCENT));
        let inner = block.inner(area);
        frame.render_widget(Clear, area);
        frame.render_widget(block, area);
        let note = match (&view.error, view.picture()) {
            (Some(e), _) => Line::styled(e.clone(), Style::new().fg(WARN)),
            (None, None) => Line::raw("Loading…"),
            (None, Some(p)) => {
                if let Some(f) = self.picture_cache.get(p, view.frame(), inner) {
                    pictures::draw(frame.buffer_mut(), inner, f);
                }
                return;
            }
        };
        frame.render_widget(note, Rect { height: 1, ..inner });
    }

    /// The small picture of an entry in `room`; `false`: there is none (yet).
    fn small_picture(&mut self, frame: &mut Frame, side: usize, e: &filecraft_model::Entry, room: Rect) -> bool {
        if room.width == 0 || room.height == 0 {
            return false;
        }
        let max = u32::from(room.width).max(u32::from(room.height) * 2);
        let Picture::Ready(t) = self.fe.picture(side, e, max) else { return false };
        pictures::draw(frame.buffer_mut(), room, &pictures::scale(&t.rgba, t.width as usize, t.height as usize, room));
        true
    }

    /// Thumbnails (FC-VIEW-01): pictures in a grid, names below; other files show their kind.
    fn thumbnails(&mut self, frame: &mut Frame, inner: Rect, side: usize) {
        const CELL: (u16, u16) = (18, 8);
        let columns = usize::from(inner.width / CELL.0).max(1);
        let shown = usize::from(inner.height / CELL.1).max(1);
        self.fe.grid_columns[side] = columns;
        let tab = self.fe.tab(side);
        let rows = tab.rows(self.fe.engine().parent_row());
        let (cursor, selection) = (tab.cursor.clone(), tab.selection.clone());
        let at = rows.iter().position(|e| Some(&e.name) == cursor.as_ref()).unwrap_or(0);
        let first = (at / columns).saturating_sub(shown - 1).min(rows.len().div_ceil(columns).saturating_sub(shown)).max(
            // Scrolling back shows the cursor's row at the top only when it must.
            (self.grid_first[side]).min(at / columns),
        );
        self.grid_first[side] = first;
        let active = self.fe.active() == side;
        for (n, e) in rows.iter().enumerate().skip(first * columns).take(shown * columns) {
            let (row, col) = (n / columns - first, n % columns);
            let cell = Rect::new(inner.x + col as u16 * CELL.0, inner.y + row as u16 * CELL.1, CELL.0.min(inner.width), CELL.1).intersection(inner);
            self.hits.get_mut().push((cell, Hit::Row { side, index: n }));
            let up = is_parent_row(&e.name);
            let body = Rect { width: cell.width.saturating_sub(1), height: cell.height.saturating_sub(1), ..cell };
            if !self.small_picture(frame, side, e, body) {
                let name = e.name.display_lossy();
                let kind = match e.kind {
                    EntryKind::Dir => "[ dir ]".to_owned(),
                    EntryKind::Symlink => "[ link ]".to_owned(),
                    _ => format!("[ {} ]", name.rsplit_once('.').filter(|(s, x)| !s.is_empty() && x.len() <= 8).map_or("file", |(_, x)| x)),
                };
                let mid = Rect { y: body.y + body.height / 2, height: 1.min(body.height), ..body };
                frame.render_widget(Line::styled(kind, Style::new().fg(MUTED)).centered(), mid);
            }
            let name = if up { "..".to_owned() } else { e.name.display_lossy() };
            let mut style = Style::new();
            if selection.contains(&e.name) {
                style = style.fg(MARKED);
            }
            if n == at && active {
                style = style.fg(Color::Black).bg(if selection.contains(&e.name) { MARKED } else { ACCENT });
            } else if n == at {
                style = style.add_modifier(Modifier::UNDERLINED);
            }
            let label = Rect { y: cell.bottom().saturating_sub(1), height: 1, width: body.width, ..cell };
            frame.render_widget(Line::styled(elide_left(&name, usize::from(label.width)), style).centered(), label);
        }
    }

    /// F1: the sections of the key reference, scrolled, with what was typed to find a key.
    fn key_help(&mut self, frame: &mut Frame, area: Rect) {
        let mut lines: Vec<Line> = Vec::new();
        for (title, rows) in self.fe.help_sections() {
            if !lines.is_empty() {
                lines.push(Line::raw(""));
            }
            lines.push(Line::styled(title, Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)));
            for (k, what) in rows {
                // A long list of keys gets a line of its own.
                let name = Span::styled(format!("  {k:<26}"), Style::new().add_modifier(Modifier::BOLD));
                if k.chars().count() < 26 {
                    lines.push(Line::from(vec![name, Span::raw(what)]));
                } else {
                    lines.push(Line::from(name));
                    lines.push(Line::raw(format!("{:28}{what}", "")));
                }
            }
        }
        if lines.is_empty() {
            lines.push(Line::raw("  no such key"));
        }
        let w = 82.min(area.width.saturating_sub(2)).max(1);
        let h = area.height.saturating_sub(2).max(3);
        let r = Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h);
        let most = lines.len().saturating_sub(usize::from(h) - 2);
        let at = (self.help_scroll.min(most) as i64 + std::mem::take(&mut self.fe.help_step)).clamp(0, most as i64);
        self.help_scroll = at as usize;
        let filter = &self.fe.help_filter;
        let title = if filter.is_empty() { " Keyboard ".to_owned() } else { format!(" Keyboard: {filter}_ ") };
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .title(title)
            .title_bottom(" type to find · ↑↓ PgUp PgDn scroll · Esc close ")
            .border_style(Style::new().fg(ACCENT));
        frame.render_widget(Clear, r);
        frame.render_widget(Paragraph::new(lines).scroll((at as u16, 0)).block(block), r);
    }

    /// The configured toolbar (Tools → Toolbar…): one clickable row under the title.
    fn tool_row(&mut self, frame: &mut Frame, area: Rect) {
        let mut spans = Vec::new();
        let mut x = area.x;
        for (action, label) in self.fe.toolbar() {
            let text = format!(" {label} ");
            let w = text.chars().count() as u16;
            if x.saturating_add(w) > area.right() {
                break;
            }
            self.hits.get_mut().push((Rect::new(x, area.y, w, 1), Hit::Act(*action)));
            spans.push(Span::styled(text, Style::new().add_modifier(Modifier::BOLD)));
            spans.push(Span::raw("│"));
            x += w + 1;
        }
        frame.render_widget(Line::from(spans), area);
    }

    fn title_bar(&self, frame: &mut Frame, area: Rect) {
        let hint = if self.fe.review().is_some() { format!("  {}", self.fe.review_header()) } else { "  F9 menu  F1 keys".to_owned() };
        let mut spans = vec![Span::styled(" FileCraft ", Style::new().fg(Color::Black).bg(ACCENT)), Span::styled(hint, Style::new().fg(MUTED))];
        // Right-aligned, independent indicators (ADDON §5): the sandbox (FC.08) and the restricted
        // session (FC-AP-06, Ctrl+I shows the policy).
        let mut right: Vec<String> = Vec::new();
        if let Some(label) = self.fe.engine().sandbox_label() {
            right.push(format!(" SANDBOX {label} "));
        }
        if self.fe.safe_mode {
            right.push(" SAFE MODE ".to_owned());
        }
        if let Some(label) = self.fe.sync_label() {
            right.push(format!(" {label} "));
        }
        if self.fe.engine().access_policy().is_some() {
            right.push(" RESTRICTED SESSION (Ctrl+I) ".to_owned());
        }
        if !right.is_empty() {
            let w = area.width as usize;
            let used: usize = spans.iter().map(Span::width).sum();
            let need: usize = right.iter().map(|r| r.chars().count() + 1).sum();
            spans.push(Span::raw(" ".repeat(w.saturating_sub(used + need))));
            for ind in right {
                spans.push(Span::raw(" "));
                spans.push(Span::styled(ind, Style::new().fg(Color::Black).bg(WARN).add_modifier(Modifier::BOLD)));
            }
        }
        frame.render_widget(Line::from(spans), area);
    }

    fn panel(&mut self, frame: &mut Frame, area: Rect, side: usize) {
        let fe = &self.fe;
        let active = fe.active() == side;
        let tab = fe.tab(side);
        let path = tab.location.as_ref().map(|l| fe.engine().display_location(l)).unwrap_or_default();
        let rights = tab.location.as_ref().and_then(|l| fe.engine().access_label(l));
        let tabs = &fe.engine().session().panels[side];
        let mut title = vec![Span::raw(" ")];
        if fe.review().is_some() {
            title.push(Span::styled(
                if side == 0 { "ORIGINAL " } else { "SANDBOX " },
                Style::new().fg(Color::Black).bg(WARN).add_modifier(Modifier::BOLD),
            ));
            title.push(Span::raw(" "));
        }
        if let Some(tag) = rights {
            title.push(Span::styled(format!("[{tag}] "), Style::new().fg(if tag == "RW" { MUTED } else { WARN })));
        }
        // G.0R step 3: a Git panel is read-only; the title says so with the commit it shows.
        if let Some(label) = fe.git_label(side) {
            let at = label.rsplit_once(" @ ").map_or("", |(_, at)| at);
            title.push(Span::styled(format!("[GIT RO {at}] "), Style::new().fg(WARN)));
        }
        if let Some(label) = fe.filter_label(side) {
            title.push(Span::styled(format!("{label} "), Style::new().fg(MARKED)));
        }
        // Long paths lose their beginning, not the directory the panel shows (as in MC).
        let before = title.iter().map(Span::width).sum::<usize>();
        // What the panel waits for keeps its place behind a long path.
        let note = if tab.pending.is_some() {
            "loading… "
        } else if tab.sorting() {
            "sorting… "
        } else {
            ""
        };
        let room = (area.width as usize).saturating_sub(4 + before + note.chars().count());
        // Each part of the path is clickable (FC-UX-01); the parts cut off on the left are not.
        let mut crumbs = Vec::new();
        {
            let shown = elide_left(&path, room).chars().count();
            let cut = path.chars().count().saturating_sub(shown);
            let mut from = 0;
            for (index, crumb) in fe.crumbs(side).iter().enumerate() {
                let to = fe.engine().display_location(&crumb.location).chars().count();
                let (a, b) = (from.max(cut), to.max(cut));
                if b > a {
                    let x = area.x + 1 + (before + a - cut) as u16;
                    crumbs.push((Rect::new(x, area.y, (b - a) as u16, 1), Hit::Crumb { side, index }));
                }
                from = to;
            }
        }
        title.push(Span::styled(elide_left(&path, room), if active { Style::new().fg(Color::Black).bg(ACCENT) } else { Style::new() }));
        title.push(Span::raw(" "));
        if tabs.tabs.len() > 1 {
            title.push(Span::styled(format!("[tab {}/{}] ", tabs.active_tab + 1, tabs.tabs.len()), Style::new().fg(MUTED)));
        }
        if !note.is_empty() {
            title.push(Span::styled(note, Style::new().fg(MUTED)));
        }
        self.hits.get_mut().push((area, Hit::Panel(side)));
        // Above the panel: the last rectangle pushed wins.
        self.hits.get_mut().extend(crumbs);
        let border = match self.look.colors() {
            Some(c) => Style::new().fg(look::color(if active { c.panel_active } else { c.panel_inactive })),
            None if active => Style::new().fg(ACCENT),
            None => Style::new().fg(MUTED),
        };
        let folder = self.look.colors().map(|c| look::color(c.text_dir));
        let block = Block::bordered().border_type(BorderType::Rounded).border_style(border).title(Line::from(title));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        // Quick View: the list gives way to the preview; the title still says where F5 copies to.
        if fe.quick_view_side() == Some(side) {
            let used = preview(frame, inner, fe);
            if let Some(Preview { content: PreviewContent::Picture(e), .. }) = fe.preview() {
                // The picture's panel is the other one: the source of the preview.
                let (e, room) = (e.clone(), Rect { y: inner.y + used, height: inner.height.saturating_sub(used), ..inner });
                self.small_picture(frame, 1 - side, &e, room);
            }
            return;
        }
        if fe.view_mode[side] == ViewMode::Thumbnails && fe.review().is_none() {
            return self.thumbnails(frame, inner, side);
        }
        // A review draws its own rows: marks in front, tombstones for what the agent deleted.
        let review_rows = fe.review().map(|_| fe.review_rows(side));
        let rows: Rows = match &review_rows {
            Some(r) => r.iter().map(|x| x.entry.clone()).collect::<Vec<_>>().into(),
            None => tab.rows(fe.engine().parent_row()),
        };
        let decorate = |i: usize, shown: String| match review_rows.as_ref().and_then(|r| r.get(i)) {
            Some(row) => row.decorate(&shown),
            None => shown,
        };
        let cursor = tab.cursor.clone();
        let selection = tab.selection.clone();
        let sort = tab.sort;
        let tz = fe.time_zone().clone();
        let cur_idx = rows.iter().position(|e| Some(&e.name) == cursor.as_ref());
        let style_of = |is_sel: bool, is_cursor: bool, dir: bool, colour: Option<String>| {
            let mut s = Style::new();
            if dir {
                s = s.add_modifier(Modifier::BOLD);
                if let Some(c) = folder {
                    s = s.fg(c);
                }
            }
            if let Some(c) = colour.as_deref().and_then(type_colour) {
                s = s.fg(c);
            }
            if is_sel {
                s = s.fg(MARKED);
            }
            if is_cursor && active {
                s = s.fg(Color::Black).bg(if is_sel { MARKED } else { ACCENT });
            } else if is_cursor {
                s = s.add_modifier(Modifier::UNDERLINED);
            }
            s
        };
        let shown = |name: &str, kind: EntryKind, up: bool| {
            if up {
                "..".to_owned()
            } else if kind == EntryKind::Dir {
                format!("/{name}")
            } else {
                name.to_owned()
            }
        };
        if fe.view_mode[side] == ViewMode::Tree {
            // Directories from the root to the location; the location is the highlighted row.
            let trows = fe.tree_rows(side);
            let h = (inner.height as usize).max(1);
            let cur = trows.iter().position(|r| r.current).unwrap_or(0);
            let off = cur.saturating_sub(h / 2).min(trows.len().saturating_sub(h));
            for (n, r) in trows.iter().enumerate().skip(off).take(h) {
                let mark = if r.expanded {
                    "▾"
                } else if r.expandable {
                    "▸"
                } else {
                    " "
                };
                let text = format!("{}{} {}", "  ".repeat(r.depth.min(inner.width as usize / 4)), mark, r.name);
                let y = inner.y + (n - off) as u16;
                let line = Line::styled(text, style_of(false, r.current, true, None));
                frame.render_widget(line, Rect::new(inner.x, y, inner.width, 1));
                self.hits.get_mut().push((Rect::new(inner.x, y, inner.width, 1), Hit::Tree { side, index: n }));
            }
        } else if matches!(fe.view_mode[side], ViewMode::Full | ViewMode::Custom | ViewMode::List | ViewMode::Thumbnails) {
            let arrow = if sort.descending { "↓" } else { "↑" };
            let head = |label: &str, key: &str| if sort.key.as_str() == key { format!("{label}{arrow}") } else { label.to_owned() };
            // The name carries its extension here, so that column is not drawn; the others drop
            // from the right while the name would get less than 10 cells.
            let mut keys: Vec<&str> = fe.columns(side).iter().map(|c| c.key).filter(|k| *k != "extension").collect();
            if keys.first() != Some(&"name") {
                keys.insert(0, "name");
            }
            // 5 cells hold any short size ("1023K"), 11 hold all the digits up to 999 999 999.
            let fixed = |k: &str| match k {
                "size" => 5,
                "modified" => 16,
                "permissions" => 10,
                _ => 0,
            };
            while keys.len() > 1 && usize::from(inner.width) < 10 + keys[1..].iter().map(|k| fixed(k) + 1).sum::<usize>() {
                keys.pop();
            }
            // The size gets all its digits only while the name keeps 24 cells.
            let needed: usize = keys[1..].iter().map(|k| fixed(k) + 1).sum();
            let size_w = if usize::from(inner.width) >= 24 + needed + 6 { 11 } else { 5 };
            let widths: Vec<Constraint> = keys
                .iter()
                .map(|k| match *k {
                    "name" => Constraint::Fill(1),
                    "size" => Constraint::Length(size_w as u16),
                    k => Constraint::Length(fixed(k) as u16),
                })
                .collect();
            let columns = Layout::horizontal(widths.clone()).spacing(1).split(inner);
            let label = |k: &str| match k {
                "size" => head("Size", "size"),
                "modified" => head("Date", "modified"),
                "permissions" => head("Perm", "permissions"),
                _ => head("Name", "name"),
            };
            let header: Vec<Cell> = keys
                .iter()
                .map(|k| if matches!(*k, "size") { Cell::from(Line::from(label(k)).right_aligned()) } else { Cell::from(label(k)) })
                .collect();
            let list = matches!(fe.view_mode[side], ViewMode::List | ViewMode::Thumbnails);
            let body: Vec<Row> = rows
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    let name = e.name.display_lossy();
                    let up = is_parent_row(&e.name);
                    let cells: Vec<Cell> = keys
                        .iter()
                        .map(|k| match *k {
                            "name" => Cell::from(decorate(i, shown(&name, e.kind, up))),
                            "size" if e.kind == EntryKind::Dir && fe.measured(side, &e.name).is_some() => {
                                Cell::from(Line::from(fe.measured_cell(side, &e.name, size_w).unwrap_or_default()).right_aligned())
                            }
                            "size" if up => Cell::from(Line::from("<UP>").right_aligned()),
                            "size" => {
                                let text = match e.size.known() {
                                    Some(n) if e.kind != EntryKind::Dir => fit_size(n, size_w),
                                    _ => cell(e, "size", &tz),
                                };
                                Cell::from(Line::from(text).right_aligned())
                            }
                            other => Cell::from(if up { String::new() } else { cell(e, other, &tz) }),
                        })
                        .collect();
                    Row::new(cells).style(style_of(selection.contains(&e.name), Some(i) == cur_idx, e.kind == EntryKind::Dir, fe.row_color(e)))
                })
                .collect();
            let mut table = Table::new(body, widths).column_spacing(1);
            if !list {
                table = table.header(Row::new(header).style(Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)));
            }
            let state = &mut self.table[side];
            state.select(cur_idx);
            frame.render_stateful_widget(table, inner, state);
            for column in columns.iter().skip(1) {
                separator(frame, column.x.saturating_sub(1), inner, border);
            }
            let offset = state.offset();
            let hits = self.hits.get_mut();
            let top = u16::from(!list);
            for r in 0..inner.height.saturating_sub(top) {
                let index = offset + r as usize;
                if index < rows.len() {
                    hits.push((Rect::new(inner.x, inner.y + top + r, inner.width, 1), Hit::Row { side, index }));
                }
            }
        } else {
            // Brief: names in columns, column-major, like TC and MC.
            let h = inner.height.max(1) as usize;
            let col_w: u16 = 22;
            let ncols = (inner.width / col_w).max(1) as usize;
            let cur_col = cur_idx.unwrap_or(0) / h;
            let off = &mut self.brief_offset[side];
            if cur_col < *off {
                *off = cur_col;
            } else if cur_col >= *off + ncols {
                *off = cur_col + 1 - ncols;
            }
            let off = *off;
            for c in 0..ncols {
                let x = inner.x + (c as u16) * col_w;
                let w = col_w.min(inner.right().saturating_sub(x));
                if w == 0 {
                    break;
                }
                let lines: Vec<Line> = rows
                    .iter()
                    .enumerate()
                    .skip((off + c) * h)
                    .take(h)
                    .map(|(i, e)| {
                        let up = is_parent_row(&e.name);
                        Line::styled(
                            decorate(i, shown(&e.name.display_lossy(), e.kind, up)),
                            style_of(selection.contains(&e.name), Some(i) == cur_idx, e.kind == EntryKind::Dir, fe.row_color(e)),
                        )
                    })
                    .collect();
                frame.render_widget(Paragraph::new(lines), Rect::new(x, inner.y, w.saturating_sub(1), inner.height));
                if c > 0 {
                    separator(frame, x - 1, inner, border);
                }
                for r in 0..inner.height {
                    let index = (off + c) * h + r as usize;
                    if index < rows.len() {
                        self.hits.get_mut().push((Rect::new(x, inner.y + r, w, 1), Hit::Row { side, index }));
                    }
                }
            }
        }
    }

    fn operations(&self, frame: &mut Frame, area: Rect) {
        let current = self.fe.current_operation().map(|o| &o["id"]);
        let lines: Vec<Line> = self
            .fe
            .shown_operations()
            .into_iter()
            .take(area.height as usize)
            .map(|op| {
                let pr = &op["progress"];
                let done = pr["done_bytes"].as_u64().unwrap_or(0);
                let total = pr["total_bytes"].as_u64().unwrap_or(0);
                let pct = (done.saturating_mul(100)).checked_div(total).unwrap_or(0);
                let mut l = format!(
                    "#{} {} [{}] {pct:>3}% {} / {} B",
                    op["id"].as_u64().unwrap_or(0),
                    op["kind"].as_str().unwrap_or(""),
                    op["state"].as_str().unwrap_or(""),
                    format_size(done),
                    format_size(total)
                );
                if op["paused"] == true {
                    l.push_str(" paused");
                }
                if op["mode"] == "background" {
                    l.push_str(" background");
                }
                if current == Some(&op["id"]) {
                    l.insert(0, '›');
                }
                if let Some(f) = op["report"]["failures"].as_array().filter(|f| !f.is_empty()) {
                    l.push_str(&format!("  {} failed: {}", f.len(), f[0]["error"]["message"].as_str().unwrap_or("")));
                }
                Line::raw(l)
            })
            .collect();
        frame.render_widget(Paragraph::new(lines).style(Style::new().fg(MUTED)), area);
    }

    /// `/home/user$ text`: the directory gives way, then the text follows its cursor.
    fn command_line(&self, frame: &mut Frame, area: Rect) {
        let Some(l) = self.fe.command_line() else { return };
        let width = usize::from(area.width);
        let place = format!("{}$ ", elide_left(&l.place, width / 2));
        let room = width.saturating_sub(place.chars().count() + 1);
        let skip = (l.cursor + 1).saturating_sub(room);
        let text: String = l.text.chars().skip(skip).take(room).collect();
        let owner = !self.fe.terminal_focused();
        let x = area.x
            + Span::raw(place.as_str()).width() as u16
            + Span::raw(l.text.chars().skip(skip).take(l.cursor - skip).collect::<String>()).width() as u16;
        let style = if owner { Style::new() } else { Style::new().fg(MUTED) };
        frame.render_widget(Line::from(vec![Span::styled(place, Style::new().fg(MUTED)), Span::styled(text, style)]), area);
        if owner && !self.modal() && self.menu.is_none() && self.fe.quick.is_none() && x < area.right() {
            frame.set_cursor_position((x, area.y));
        }
    }

    fn status_line(&self, frame: &mut Frame, area: Rect) {
        let fe = &self.fe;
        let tab = fe.tab(fe.active());
        let total = tab.view_len();
        let sel = tab.selection.len();
        let bytes: u64 = tab.entries.iter().filter(|e| tab.selection.contains(&e.name)).filter_map(|e| e.size.known()).sum();
        let mut spans = vec![Span::styled(format!(" {sel} / {total} selected, {} B", format_size(bytes)), Style::new().fg(MUTED))];
        if let Some(space) = fe.space_label(fe.active()) {
            spans.push(Span::styled(format!(" · {space}"), Style::new().fg(MUTED)));
        }
        if fe.command_line_on() && fe.quick.is_none() {
            let x = spans.iter().map(Span::width).sum::<usize>() as u16 + 2;
            let button = format!("Search {}", fe.shortcut(Action::QuickSearch));
            self.hits.borrow_mut().push((Rect { x: area.x + x, width: button.len() as u16, ..area }, Hit::Act(Action::QuickSearch)));
            spans.push(Span::raw("  "));
            spans.push(Span::styled(button, Style::new().fg(ACCENT)));
        }
        if let Some(q) = &fe.quick {
            spans.push(Span::raw("  Search: "));
            spans.push(Span::styled(format!("{q}_"), Style::new().add_modifier(Modifier::BOLD)));
        }
        if fe.current_operation().is_some() {
            spans.push(Span::styled(
                format!(
                    "  {} pause · {} background · {} cancel",
                    fe.shortcut(Action::OpPause),
                    fe.shortcut(Action::OpBackground),
                    fe.shortcut(Action::OpCancel)
                ),
                Style::new().fg(ACCENT),
            ));
        }
        if let Some(web) = fe.web_running() {
            let url = web.lan_url.as_ref().unwrap_or(&web.url);
            let address = url.split('?').next().unwrap_or(url);
            spans.push(Span::styled(format!("  Web: {address} ({} stops)", fe.shortcut(Action::WebServer)), Style::new().fg(ACCENT)));
        }
        if let Some(s) = &fe.status {
            spans.push(Span::raw("  "));
            spans.push(Span::styled(s.clone(), Style::new().fg(WARN)));
        }
        frame.render_widget(Line::from(spans), area);
    }

    fn viewer(&self, frame: &mut Frame, area: Rect) {
        let Some(v) = &self.fe.viewer else { return };
        let mut title = format!(" {} ", v.title);
        if let Some(size) = v.size {
            let pct = (v.top().saturating_mul(100)).checked_div(size).unwrap_or(0);
            title.push_str(&format!("· {} B · {pct}% ", format_size(size)));
        }
        title.push_str(if v.hex() {
            "· HEX "
        } else if v.wrap() {
            "· TEXT · WRAP "
        } else {
            "· TEXT "
        });
        if !v.hex() && !v.wrap() && v.left() > 0 {
            title.push_str(&format!("· col {} ", v.left() + 1));
        }
        let help = format!(
            " Esc/F3 close · F4 {} · F2 wrap {} · arrows, PgUp/PgDn, Home/End, wheel ",
            if v.hex() { "text" } else { "hex" },
            if v.wrap() { "off" } else { "on" }
        );
        let block = Block::bordered().title(title).title_bottom(help).border_style(Style::new().fg(ACCENT));
        let inner = block.inner(area);
        frame.render_widget(Clear, area);
        frame.render_widget(block, area);
        let rows = v.rows(inner.height as usize);
        let body = if let Some(e) = &v.error {
            Text::styled(e.clone(), Style::new().fg(WARN))
        } else if rows.is_empty() && v.loading() {
            Text::raw("Loading…")
        } else {
            Text::from(rows.into_iter().map(Line::raw).collect::<Vec<_>>())
        };
        frame.render_widget(Paragraph::new(body), inner);
    }

    fn dialog(&self, frame: &mut Frame, area: Rect, marks: Vec<Line<'static>>) {
        let fe = &self.fe;
        let Some(d) = &fe.dialog else { return };
        let what = fe.selection_label().unwrap_or_default();
        let field = |text: &str| Line::from(vec![Span::raw("> "), Span::styled(format!("{text}_"), Style::new().add_modifier(Modifier::UNDERLINED))]);
        let check = |on: bool, label: &str| Line::raw(format!("[{}] {label} (F2)", if on { "x" } else { " " }));
        let ok = Line::styled("Enter OK · Esc Cancel", Style::new().fg(MUTED));
        let room = usize::from(area.height.saturating_sub(10)).max(5);
        let (title, lines): (&str, Vec<Line>) = match d {
            Dialog::Themes { cursor, rows } => {
                let (title, lines) = look::list(*cursor, rows, room);
                return popup(frame, area, title, lines, 72);
            }
            Dialog::ThemeEdit { id, dark, cursor, value, rows } => {
                let title = format!("Edit theme {id} ({})", if *dark { "dark" } else { "light" });
                return popup(frame, area, &title, look::editor(*cursor, value, rows, room), 72);
            }
            Dialog::Context { cursor, title, items } => {
                let mut lines: Vec<Line> = items
                    .iter()
                    .enumerate()
                    .map(|(i, (label, action))| {
                        let style = if i == *cursor { Style::new().fg(Color::Black).bg(ACCENT) } else { Style::new() };
                        Line::styled(format!(" {label:<26}{:>10} ", fe.shortcut(*action)), style)
                    })
                    .collect();
                lines.push(ok);
                return popup(frame, area, title, lines, 44);
            }
            Dialog::Toolbar { cursor, items } => {
                let start = cursor.saturating_sub(room / 2).min(items.len().saturating_sub(room));
                let mut lines: Vec<Line> = items
                    .iter()
                    .enumerate()
                    .skip(start)
                    .take(room)
                    .map(|(i, t)| {
                        let style = if i == *cursor { Style::new().fg(Color::Black).bg(ACCENT) } else { Style::new() };
                        Line::styled(format!("[{}] {}", if t.shown { "x" } else { " " }, t.label), style)
                    })
                    .collect();
                lines.push(Line::styled("Space show/hide · Shift+Up/Down move", Style::new().fg(MUTED)));
                lines.push(ok);
                ("Toolbar", lines)
            }
            Dialog::ThemeFile { export, path } => (
                if export.is_some() { "Export theme" } else { "Import theme" },
                vec![Line::raw("Theme file:"), field(path), Line::styled(fe.status.clone().unwrap_or_default(), Style::new().fg(WARN)), ok],
            ),
            Dialog::Transfer { moving, dest, background } => (
                if *moving { "Move" } else { "Copy" },
                vec![Line::raw(format!("{what} to:")), field(dest), check(*background, "Run in background"), ok],
            ),
            Dialog::Mkdir { name } => ("New directory", vec![field(name), ok]),
            Dialog::ReviewConfirm { commit, typed } => {
                let id = fe.review().map(|r| r.id.clone()).unwrap_or_default();
                let (title, what) = if *commit {
                    ("Commit the sandbox", "Commit applies ALL the sandbox's changes to the original.")
                } else {
                    ("Discard the sandbox", "Discard deletes the sandbox's changes; the original stays as it is.")
                };
                (title, vec![Line::raw(what), Line::raw("Type the whole sandbox ID to confirm:"), Line::raw(id), field(typed), ok])
            }
            Dialog::GoTo { path, pick } => {
                let mut lines = vec![field(path)];
                let history = fe.history(fe.active());
                if !history.is_empty() {
                    lines.push(Line::styled("History (Up/Down):", Style::new().fg(MUTED)));
                }
                for (i, h) in history.iter().take(10).enumerate() {
                    let style = if Some(i) == *pick { Style::new().fg(Color::Black).bg(ACCENT) } else { Style::new() };
                    lines.push(Line::styled(format!("  {h}"), style));
                }
                lines.push(ok);
                ("Go to", lines)
            }
            Dialog::Rename { name, .. } => ("Rename", vec![field(name), ok]),
            Dialog::Remove { what, .. } if fe.in_archive() => {
                ("Delete from archive", vec![Line::raw(format!("Delete {what} from the ZIP archive? This cannot be undone.")), ok])
            }
            Dialog::Remove { permanent: true, what } => ("Delete permanently", vec![Line::raw(format!("Delete {what}? This cannot be undone.")), ok]),
            Dialog::Remove { permanent: false, what } => ("Move to trash", vec![Line::raw(format!("Move {what} to the trash?")), ok]),
            Dialog::Pack { name, zip } => (
                "Pack",
                vec![
                    Line::raw(format!("{what} into a new archive in the other panel:")),
                    field(name),
                    Line::raw(format!("Format: {} (F2 switches)", if *zip { "ZIP" } else { "TAR.GZ" })),
                    ok,
                ],
            ),
            Dialog::Unpack { dest, subdir } => {
                ("Unpack", vec![Line::raw(format!("{what} to:")), field(dest), check(*subdir, "Into a subdirectory named after the archive"), ok])
            }
            Dialog::EditCopy { what } => (
                "Edit a copy?",
                vec![
                    Line::raw(format!(
                        "\"{what}\" is inside an archive, which is not edited here. Copy it to the other panel and edit the copy there?"
                    )),
                    Line::styled("Enter Copy · Esc Cancel", Style::new().fg(MUTED)),
                ],
            ),
            Dialog::OpenWith { command, always } => {
                let mask = fe.cursor_entry().map(|e| e.name.display_lossy()).map_or(String::new(), |n| match n.rfind('.') {
                    Some(i) if i > 0 && i + 1 < n.len() => format!("*{}", n[i..].to_lowercase()),
                    _ => n,
                });
                (
                    "Open with",
                    vec![
                        Line::raw(format!("Open {what} with (program and arguments, %f is the file):")),
                        field(command),
                        check(*always, &format!("Always open {mask} like this")),
                        ok,
                    ],
                )
            }
            Dialog::Execute { what } => (
                "Run program?",
                vec![
                    Line::raw(format!("Run \"{what}\"? It runs in this terminal; FileCraft comes back when it ends.")),
                    Line::styled("Enter Run · Esc Cancel", Style::new().fg(MUTED)),
                ],
            ),
            Dialog::QuitRunning => (
                "Quit FileCraft?",
                vec![
                    Line::raw("A program is still running in the terminal. Quitting ends it."),
                    Line::styled("Enter Quit · Esc Stay", Style::new().fg(MUTED)),
                ],
            ),
            Dialog::Keys { cursor, filter, ask, note } => {
                let rows = fe.key_rows(filter);
                let lines = look::keys((*cursor).min(rows.len().saturating_sub(1)), &rows, ask.is_some(), note.as_deref(), room);
                let title = if filter.is_empty() { "Keys".to_owned() } else { format!("Keys: {filter}_") };
                return popup(frame, area, &title, lines, 84);
            }
            Dialog::Settings { title, cursor, rows, error } => {
                let lines = look::settings(title, *cursor, rows, error.as_deref(), room);
                return popup(frame, area, title, lines, 78);
            }
            Dialog::FullDisk { needed, free, agreed, .. } => (
                "Not enough space",
                vec![
                    Line::raw(filecraft_frontend::full_disk::headline(*needed, *free)),
                    Line::raw(filecraft_frontend::full_disk::EXPLAIN),
                    Line::raw(format!("[{}] {}", if *agreed { "x" } else { " " }, filecraft_frontend::full_disk::TICK)),
                    ok,
                ],
            ),
            Dialog::WebServer { on, port, row, source, large } => {
                let mark = |i: usize| if *row == i { "> " } else { "  " };
                let mut lines: Vec<Line> = filecraft_frontend::WEB_OPTIONS
                    .iter()
                    .enumerate()
                    .map(|(i, label)| Line::raw(format!("{}[{}] {label}", mark(i), if on[i] { "x" } else { " " })))
                    .collect();
                let cursor = if *row == filecraft_frontend::WEB_PORT_ROW { "_" } else { " " };
                let hint = if port.is_empty() { "  empty: 8000, else 8080" } else { "" };
                lines.push(Line::raw(format!("{}Port: [{:<6}]{hint}", mark(filecraft_frontend::WEB_PORT_ROW), format!("{port}{cursor}"))));
                lines.extend(filecraft_frontend::web_notes(source, on[0], *large).into_iter().map(|n| Line::styled(n, Style::new().fg(WARN))));
                lines.push(Line::styled(fe.status.clone().unwrap_or_default(), Style::new().fg(WARN)));
                lines.push(Line::styled("Space switch · digits type the port · Enter start · Esc", Style::new().fg(MUTED)));
                ("Web server for this directory", lines)
            }
            Dialog::WebInfo => {
                let mut lines = Vec::new();
                if let Some(web) = fe.web_running() {
                    lines.push(Line::raw(web.dir.clone()));
                    lines.push(Line::raw(web.url.clone()));
                    lines.extend(web.lan_url.clone().map(Line::raw));
                }
                let stops = format!("L link · A address · P port: copy · Enter close (it keeps running) · {} stops", fe.shortcut(Action::WebServer));
                // Drawn only where it fits whole: a cut code cannot be scanned.
                if let Some(qr) = fe.web_qr()
                    && area.height as usize >= qr.len() / 2 + lines.len() + 10
                    && area.width as usize >= qr.len() + 12
                {
                    lines.extend(qr_lines(&qr));
                }
                lines.push(Line::styled(stops, Style::new().fg(MUTED)));
                return popup(frame, area, "Web server is running", lines, 84);
            }
            Dialog::ZipWrite => (
                "Allow writing into ZIP archives?",
                vec![
                    Line::raw(
                        "Every change rewrites the whole archive next to the original and then replaces it. Large archives take time and need \
                         free space for a full copy. TAR, TAR.GZ and archives inside archives stay read-only.",
                    ),
                    ok,
                ],
            ),
            Dialog::Hotlist => {
                return popup(frame, area, "Bookmarks", marks, 76);
            }
            Dialog::Drives { side, .. } => {
                return popup(frame, area, if *side == 0 { "Drive: left panel" } else { "Drive: right panel" }, marks, 76);
            }
            Dialog::BookmarkAdd { label, url, on_url } => {
                let focus = |on: bool, text: &str| {
                    let style = if on { Style::new().add_modifier(Modifier::UNDERLINED) } else { Style::new().fg(MUTED) };
                    Line::from(vec![Span::raw(if on { "> " } else { "  " }), Span::styled(format!("{text}{}", if on { "_" } else { "" }), style)])
                };
                (
                    "Add bookmark",
                    vec![
                        Line::raw("Name (empty: the directory's or repository's name):"),
                        focus(!*on_url, label),
                        Line::raw("Git address (empty: this place), https://… or ssh://…:"),
                        focus(*on_url, url),
                        Line::styled("Tab switches the field", Style::new().fg(MUTED)),
                        ok,
                    ],
                )
            }
            Dialog::GitCommits { query, cursor } => {
                let rows = fe.git_commit_rows();
                let mut lines = vec![Line::raw("Type to find a branch, tag, message, author or hash:"), field(query)];
                if rows.is_empty() {
                    lines.push(Line::styled("Nothing found.", Style::new().fg(MUTED)));
                }
                let from = cursor.saturating_sub(room.saturating_sub(1));
                for (i, r) in rows.iter().enumerate().skip(from).take(room) {
                    let style = if i == *cursor { Style::new().fg(Color::Black).bg(ACCENT) } else { Style::new() };
                    let text = format!(
                        "{:<6} {:<24} {}",
                        r["kind"].as_str().unwrap_or(""),
                        r["label"].as_str().unwrap_or(""),
                        r["detail"].as_str().unwrap_or("")
                    );
                    lines.push(Line::styled(text, style));
                }
                lines.push(Line::styled("Enter show · Up/Down · Esc", Style::new().fg(MUTED)));
                ("Choose a commit", lines)
            }
            Dialog::GitMounts { cursor, confirm } => {
                let (rows, quota) = (fe.git_mount_rows(), fe.git_quota());
                let mut lines = vec![Line::styled(format!("Cache quota {}", format_size(quota)), Style::new().fg(MUTED))];
                if rows.is_empty() {
                    lines.push(Line::styled("No Git repositories cached (Ctrl+G mounts one).", Style::new().fg(MUTED)));
                }
                for (i, r) in rows.iter().enumerate() {
                    let style = if i == *cursor { Style::new().fg(Color::Black).bg(ACCENT) } else { Style::new() };
                    let text = format!(
                        "{} {:<44} {:>10}",
                        if r["mounted"] == true { "[mounted]" } else { "[cached] " },
                        r["url"].as_str().unwrap_or("?"),
                        format_size(r["bytes"].as_u64().unwrap_or(0))
                    );
                    lines.push(Line::styled(text, style));
                }
                if *confirm {
                    lines.push(Line::styled("Del again removes this cache; any other key keeps it", Style::new().fg(WARN)));
                }
                lines.push(Line::styled("Enter open · P download the panel's directory · U unmount · Del remove · Esc", Style::new().fg(MUTED)));
                ("Git mounts and cache", lines)
            }
            Dialog::SelectMask { mask, select, dirs } => (
                if *select { "Select by mask" } else { "Unselect by mask" },
                vec![Line::raw("Mask: *, abc.*, several with ; or spaces (empty = *)"), field(mask), check(*dirs, "Directories too"), ok],
            ),
            Dialog::GitMount { url, ca_file, on_ca } => {
                let focus = |on: bool, text: &str| {
                    let style = if on { Style::new().add_modifier(Modifier::UNDERLINED) } else { Style::new().fg(MUTED) };
                    Line::from(vec![Span::raw(if on { "> " } else { "  " }), Span::styled(format!("{text}{}", if on { "_" } else { "" }), style)])
                };
                (
                    "Mount Git (read-only)",
                    vec![
                        Line::raw("Address: ssh://host/path, user@host:path or https://host/path"),
                        focus(!*on_ca, url),
                        Line::raw("CA file to trust (HTTPS only, empty: the system CAs):"),
                        focus(*on_ca, ca_file),
                        Line::styled("Tab switches the field", Style::new().fg(MUTED)),
                        ok,
                    ],
                )
            }
            Dialog::AccessPolicy => {
                let Some(rows) = fe.access_rows() else { return };
                let mut lines = vec![
                    Line::raw(format!("ROOT              {}", rows.root)),
                    Line::raw(format!("READ              {}", rows.read_mode)),
                    Line::raw(format!("WRITE             {}", rows.write_mode)),
                    Line::raw(format!("RESTRICTIVE ROOT  {}", if rows.restrictive { "TRUE" } else { "FALSE" })),
                    Line::styled("Write implies read. The policy is fixed for this session.", Style::new().fg(MUTED)),
                ];
                for (kind, path, note) in rows.rows.iter().skip(self.policy_scroll).take(12) {
                    let mut l = vec![Span::styled(format!("{kind:<6}"), Style::new().fg(MUTED)), Span::raw(path.clone())];
                    if !note.is_empty() {
                        l.push(Span::styled(format!(" [{note}]"), Style::new().fg(WARN)));
                    }
                    lines.push(Line::from(l));
                }
                lines.push(Line::styled("Esc close · arrows scroll", Style::new().fg(MUTED)));
                return popup(frame, area, "Access Policy", lines, 76);
            }
            Dialog::Filter { mask, kind } => (
                "Filter",
                vec![
                    Line::raw("Name masks (`*`, `?`, several with `;`), for files:"),
                    field(mask),
                    Line::raw(format!("Type: {} (Up/Down)", kind_label(*kind))),
                    ok,
                ],
            ),
            Dialog::Columns { columns, cursor } => {
                let mut lines: Vec<Line> = columns
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        let text = format!("[{}] {:<12} {:>5}", if c.visible { "x" } else { " " }, column_label(c.key), c.width);
                        let style = if i == *cursor { Style::new().fg(Color::Black).bg(ACCENT) } else { Style::new() };
                        Line::styled(text, style)
                    })
                    .collect();
                lines.push(Line::styled("Space show/hide · Shift+Up/Down move · Left/Right width", Style::new().fg(MUTED)));
                lines.push(Line::styled("Widths apply in the graphical window.", Style::new().fg(MUTED)));
                lines.push(ok);
                ("Columns", lines)
            }
        };
        popup(frame, area, title, lines, 72);
    }

    /// The bookmark list (D-39): rows by name, the `/` search, or the detail of the cursor row.
    fn bookmark_lines(&mut self) -> Vec<Line<'static>> {
        let rows = self.fe.hotlist_rows();
        let h = self.fe.hotlist.clone();
        let mut lines = Vec::new();
        if h.detail
            && let Some(b) = rows.get(h.cursor)
        {
            for (k, v) in self.fe.bookmark_detail(b) {
                lines.push(Line::from(vec![Span::styled(format!("{k:<10}"), Style::new().add_modifier(Modifier::BOLD)), Span::raw(v)]));
            }
            lines.push(Line::styled("Enter open · D, F3 or Esc back", Style::new().fg(MUTED)));
            return lines;
        }
        if let Some(f) = &h.filter {
            lines.push(Line::from(vec![Span::raw("/ "), Span::styled(format!("{f}_"), Style::new().add_modifier(Modifier::UNDERLINED))]));
        }
        if rows.is_empty() {
            lines.push(Line::styled(
                if h.filter.is_some() { "No bookmark of that name." } else { "No bookmarks yet (Ctrl+B or A adds one)." },
                Style::new().fg(MUTED),
            ));
        }
        for (i, b) in rows.iter().enumerate() {
            let key = if i < 9 && h.filter.is_none() { format!("{} ", i + 1) } else { "  ".to_owned() };
            let drive = b["drive"].as_str().map_or("   ".to_owned(), |d| format!("{d}: "));
            let place = if b["git"].is_object() {
                format!("git  {}", b["git"]["url"].as_str().unwrap_or(""))
            } else {
                Location::from_json(&b["location"]).map(|l| self.fe.engine().display_location(&l)).unwrap_or_default()
            };
            let style = if i == h.cursor { Style::new().fg(Color::Black).bg(ACCENT) } else { Style::new() };
            lines.push(Line::from(vec![
                Span::styled(key, Style::new().add_modifier(Modifier::BOLD)),
                Span::styled(drive, Style::new().add_modifier(Modifier::BOLD)),
                Span::styled(format!("{:<20} {place}", b["label"].as_str().unwrap_or("?")), style),
            ]));
        }
        let help = if h.assign {
            "Drive letter for the row: C to Z · Del none · Esc keep"
        } else if h.filter.is_some() {
            "Enter open · F3 detail · Esc end search"
        } else {
            "Enter/1-9 open · / find · D detail · F2 drive letter · A add · Del remove · Esc"
        };
        lines.push(Line::styled(help, Style::new().fg(MUTED)));
        lines
    }

    /// Alt+F1 / Alt+F2 (D-44): the drives by letter, the cursor row highlighted.
    fn drive_lines(&mut self) -> Vec<Line<'static>> {
        let rows = self.fe.place_rows();
        let cursor = match self.fe.dialog {
            Some(Dialog::Drives { cursor, .. }) => cursor,
            _ => 0,
        };
        let mut lines = Vec::new();
        for (i, b) in rows.iter().enumerate() {
            let (letter, text) = self.fe.place_text(b);
            let style = if i == cursor { Style::new().fg(Color::Black).bg(ACCENT) } else { Style::new() };
            lines.push(Line::from(vec![Span::styled(format!("{letter:<3}"), Style::new().add_modifier(Modifier::BOLD)), Span::styled(text, style)]));
        }
        lines.push(Line::styled("Letter or Enter open · Esc · Ctrl+D then F2 gives a bookmark a letter", Style::new().fg(MUTED)));
        lines
    }

    fn collision(&self, frame: &mut Frame, area: Rect) {
        let Some(op) = self.fe.pending_decision() else { return };
        let d = &op["decision"];
        let mut lines = Vec::new();
        if let Ok(l) = Location::from_json(&d["subject"]) {
            lines.push(Line::styled(self.fe.engine().display_location(&l), Style::new().add_modifier(Modifier::BOLD)));
        }
        lines.extend(d["message"].as_str().unwrap_or("").lines().map(|l| Line::raw(l.to_owned())));
        for (i, o) in d["options"].as_array().into_iter().flatten().enumerate() {
            lines.push(Line::raw(format!("{} {}", i + 1, o["label"].as_str().unwrap_or("?"))));
        }
        if d["apply_to_rest"].as_bool().unwrap_or(false) {
            lines.push(Line::raw(format!("[{}] Apply to all remaining (A)", if self.fe.apply_to_rest { "x" } else { " " })));
        }
        popup(frame, area, "Target exists", lines, 72);
    }

    fn multi_rename(&self, frame: &mut Frame, area: Rect) {
        let Some(m) = &self.fe.multi_rename else { return };
        let r = area.inner(ratatui::layout::Margin::new(2, 1));
        let block = Block::bordered().title(" Multi-Rename Tool ").border_style(Style::new().fg(ACCENT));
        let inner = block.inner(r);
        frame.render_widget(Clear, r);
        frame.render_widget(block, r);
        let field = |i: usize, label: &str, text: &str| {
            let focus = i == self.rename_field;
            Line::from(vec![
                Span::styled(format!("{label:<16}"), Style::new().fg(if focus { ACCENT } else { MUTED })),
                Span::styled(
                    format!("{text}{}", if focus { "_" } else { "" }),
                    if focus { Style::new().add_modifier(Modifier::UNDERLINED) } else { Style::new() },
                ),
            ])
        };
        let case = CASES.iter().find(|c| c.0 == m.case).map_or("Unchanged", |c| c.1);
        let mut lines = vec![
            field(0, "Name mask", &m.name_mask),
            field(1, "Extension", &m.ext_mask),
            field(2, "Search for", &m.search),
            field(3, "Replace with", &m.replace),
            field(4, "Counter start", &m.counter_start.to_string()),
            field(5, "Counter step", &m.counter_step.to_string()),
            field(6, "Counter digits", &m.counter_digits.to_string()),
            Line::styled(
                format!(
                    "F2 RegEx [{}]  F4 Aa [{}]  F5 case: {case}  · masks [N] [N1-3] [E] [C] [YMD] [hms]",
                    if m.regex { "x" } else { " " },
                    if m.case_sensitive { "x" } else { " " },
                ),
                Style::new().fg(MUTED),
            ),
            Line::styled(format!("{:<32} {}", "Old name", "New name"), Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)),
        ];
        let room = (inner.height as usize).saturating_sub(lines.len() + 3);
        let scroll = self.rename_scroll.min(m.rows.len().saturating_sub(1));
        if scroll > 0 {
            lines.push(Line::styled(format!("… {scroll} above"), Style::new().fg(MUTED)));
        }
        let room = room.saturating_sub(usize::from(scroll > 0));
        for row in m.rows.iter().skip(scroll).take(room) {
            let old = row["old"].as_str().unwrap_or("");
            match row["new"].as_str() {
                Some(n) => lines.push(Line::raw(format!("{old:<32} {n}"))),
                None => lines.push(Line::from(vec![
                    Span::raw(format!("{old:<32} ")),
                    Span::styled(row["error"]["message"].as_str().unwrap_or("?").to_owned(), Style::new().fg(WARN)),
                ])),
            }
        }
        if m.rows.len() > scroll + room {
            lines.push(Line::styled(format!("… {} more (PgDn, arrows, wheel)", m.rows.len() - scroll - room), Style::new().fg(MUTED)));
        }
        lines.push(Line::raw(m.status.clone()));
        let undo = if self.fe.engine().rename_undo_available() { " · Ctrl+Z Undo" } else { "" };
        lines.push(Line::styled(format!("Tab next field · Enter Start!{undo} · Esc Close"), Style::new().fg(MUTED)));
        frame.render_widget(Paragraph::new(lines), inner);
    }
}

/// `text` cut to at most `room` characters from the left, marked with `…`.
/// The terminal colour of a type-colour rule.
/// The Quick View half: name, size and date, then the internal viewer's rows.
/// The text of Quick View; how many rows it took.
fn preview(frame: &mut Frame, area: Rect, fe: &Frontend) -> u16 {
    let mut lines = vec![Line::styled("Quick View", Style::new().fg(ACCENT).add_modifier(Modifier::BOLD))];
    if let Some(p) = fe.preview() {
        lines.push(Line::styled(p.title.clone(), Style::new().add_modifier(Modifier::BOLD)));
        lines.push(Line::styled(p.info.clone(), Style::new().fg(MUTED)));
        lines.push(Line::raw(""));
        match &p.content {
            PreviewContent::Text(v) => {
                if let Some(e) = &v.error {
                    lines.push(Line::styled(e.clone(), Style::new().fg(WARN)));
                } else {
                    let rows = v.rows(usize::from(area.height).saturating_sub(lines.len()));
                    if rows.is_empty() && v.loading() {
                        lines.push(Line::styled("loading…", Style::new().fg(MUTED)));
                    }
                    lines.extend(rows.into_iter().map(Line::raw));
                }
            }
            PreviewContent::Picture(_) | PreviewContent::Directory | PreviewContent::Other => {}
        }
    }
    let used = lines.len() as u16;
    frame.render_widget(Paragraph::new(lines), area);
    used
}

/// A continuous line between two columns, as in Norton Commander. On the cursor row only the
/// symbol changes, so the highlight stays unbroken.
fn separator(frame: &mut Frame, x: u16, area: Rect, style: Style) {
    for y in area.top()..area.bottom() {
        if let Some(cell) = frame.buffer_mut().cell_mut((x, y)) {
            cell.set_symbol("│");
            if cell.bg != ACCENT && cell.bg != MARKED {
                cell.set_style(Style { fg: style.fg, ..Style::new() });
                cell.modifier = Modifier::empty();
            }
        }
    }
}

fn type_colour(name: &str) -> Option<Color> {
    Some(match name {
        "accent" => ACCENT,
        "good" => Color::Green,
        "warn" => Color::Yellow,
        "bad" => WARN,
        "info" => Color::Blue,
        "muted" => MUTED,
        hex => {
            let v = u32::from_str_radix(hex.strip_prefix('#')?, 16).ok()?;
            Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
        }
    })
}

pub fn elide_left(text: &str, room: usize) -> String {
    let n = text.chars().count();
    if n <= room {
        return text.to_owned();
    }
    if room == 0 {
        return String::new();
    }
    let tail: String = text.chars().skip(n - (room - 1)).collect();
    format!("…{tail}")
}

fn edit_text(t: &mut String, back: bool, typed: &str) {
    if back {
        t.pop();
    }
    t.push_str(typed);
}

/// Up/Down/PgUp/PgDn/Home/End over `n` rows.
fn scroll(pos: usize, input: &ScriptInput, n: usize) -> usize {
    let max = n.saturating_sub(1);
    let page = 20;
    let k = |key| left_over_key(input, Mods::NONE, key);
    let p = if k(Key::Down) {
        pos + 1
    } else if k(Key::Up) {
        pos.saturating_sub(1)
    } else if k(Key::PageDown) {
        pos + page
    } else if k(Key::PageUp) {
        pos.saturating_sub(page)
    } else if k(Key::Home) {
        0
    } else if k(Key::End) {
        max
    } else {
        pos
    };
    p.min(max)
}

/// A centred, bordered window with `lines`, at most `width` columns wide.
/// Two modules a character cell, black on white with a quiet zone, so a phone can read it.
fn qr_lines(rows: &[Vec<bool>]) -> Vec<Line<'static>> {
    let width = rows.len() + 8;
    let dark = |x: usize, y: usize| y >= 4 && x >= 4 && rows.get(y - 4).and_then(|r| r.get(x - 4)) == Some(&true);
    let colour = |on: bool| if on { Color::Black } else { Color::White };
    (0..width)
        .step_by(2)
        .map(|y| {
            Line::from((0..width).map(|x| Span::styled("▀", Style::new().fg(colour(dark(x, y))).bg(colour(dark(x, y + 1))))).collect::<Vec<_>>())
        })
        .collect()
}

fn popup(frame: &mut Frame, area: Rect, title: &str, lines: Vec<Line>, width: u16) {
    let w = width.min(area.width.saturating_sub(2)).max(1);
    let inner_w = w.saturating_sub(2).max(1) as usize;
    let rows: usize = lines.iter().map(|l| l.width().max(1).div_ceil(inner_w)).sum();
    let h = (rows as u16 + 2).min(area.height.saturating_sub(2)).max(1);
    let r = Rect::new(area.x + (area.width.saturating_sub(w)) / 2, area.y + (area.height.saturating_sub(h)) / 2, w, h);
    let block = Block::bordered().border_type(BorderType::Rounded).title(format!(" {title} ")).border_style(Style::new().fg(ACCENT));
    frame.render_widget(Clear, r);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(block), r);
}

fn key_bar(fe: &Frontend, frame: &mut Frame, area: Rect, items: &[(&'static str, &str, Action)]) -> Vec<(Rect, Action)> {
    let mut spans = Vec::new();
    let mut hits = Vec::new();
    let mut x = area.x;
    for (usual, label, action) in items {
        // The usual short name while the key is the usual one.
        let k = if fe.is_usual(*action) { (*usual).to_owned() } else { fe.shortcut(*action) };
        let text = format!(" {label} ");
        let w = (k.chars().count() + text.chars().count()) as u16;
        hits.push((Rect::new(x, area.y, w.min(area.right().saturating_sub(x)), 1), *action));
        x = x.saturating_add(w);
        spans.push(Span::styled(k, Style::new().fg(Color::Black).bg(ACCENT)));
        spans.push(Span::raw(text));
    }
    frame.render_widget(Line::from(spans), area);
    hits
}

fn menu(fe: &Frontend, frame: &mut Frame, area: Rect, item: usize) -> Vec<(Rect, usize)> {
    // Every menu at once, flowing down the columns; Up/Down walk the items in menu order.
    enum Entry {
        Gap,
        Title(&'static str),
        Item(&'static str, Action, usize),
    }
    let col_h = area.height.saturating_sub(4).max(4) as usize;
    let flow = |gaps: bool| {
        let mut columns: Vec<Vec<Entry>> = vec![Vec::new()];
        let mut i = 0;
        for (title, group) in MENU {
            let mut entries = if gaps { vec![Entry::Gap] } else { Vec::new() };
            entries.push(Entry::Title(title));
            for (label, action) in group.iter().filter(|(_, a)| in_terminal(*a)) {
                entries.push(Entry::Item(label, *action, i));
                i += 1;
            }
            for e in entries {
                // A title never ends a column, a gap never starts one.
                let full = columns.last().is_some_and(|c| c.len() >= col_h || (matches!(e, Entry::Title(_)) && c.len() + 1 >= col_h));
                if full {
                    columns.push(Vec::new());
                }
                let col = columns.last_mut().expect("one column at least");
                if !(col.is_empty() && matches!(e, Entry::Gap)) {
                    col.push(e);
                }
            }
        }
        columns
    };
    // Empty lines between the groups only where they cost no column (and the labels their room).
    let (airy, dense) = (flow(true), flow(false));
    let columns = if dense.len() < airy.len() { dense } else { airy };
    // Whole labels with their keys; columns that do not fit come into view with their items.
    const LEAST: usize = 32;
    let room = area.width.saturating_sub(2) as usize;
    let fit = (room / LEAST).clamp(1, columns.len());
    let width = (room / fit).clamp(20, 45);
    let current = columns.iter().position(|c| c.iter().any(|e| matches!(e, Entry::Item(_, _, n) if *n == item))).unwrap_or(0);
    let first = (current + 1).saturating_sub(fit);
    let more = (first > 0, first + fit < columns.len());
    let columns: Vec<Vec<Entry>> = columns.into_iter().skip(first).take(fit).collect();
    let mut cols: Vec<Vec<Line>> = Vec::new();
    // (column, line in column, item index) of every item.
    let mut at: Vec<(usize, usize, usize)> = Vec::new();
    for (ci, column) in columns.into_iter().enumerate() {
        let lines = column.into_iter().enumerate().map(|(row, e)| match e {
            Entry::Gap => Line::raw(""),
            Entry::Title(t) => Line::styled(t, Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)),
            Entry::Item(label, action, n) => {
                at.push((ci, row, n));
                let style = if n == item { Style::new().fg(Color::Black).bg(ACCENT) } else { Style::new() };
                let key = fe.shortcut(action);
                // Behind a key one cell stays free: the next column begins there.
                let room = width.saturating_sub(1 + if key.is_empty() { 0 } else { key.len() + 2 });
                let label: String = label.chars().take(room).collect();
                let gap = if key.is_empty() { "" } else { " " };
                Line::styled(format!(" {label:<room$}{gap}{key}"), style)
            }
        });
        cols.push(lines.collect());
    }
    let w = (cols.len() as u16 * width as u16 + 2).min(area.width);
    let h = (cols.iter().map(Vec::len).max().unwrap_or(1) as u16 + 3).min(area.height);
    let r = Rect::new(area.x + area.width.saturating_sub(w) / 2, area.y + area.height.saturating_sub(h) / 2, w, h);
    let block = Block::bordered()
        .title(match more {
            (false, false) => " Menu ",
            (false, true) => " Menu ▸ ",
            (true, false) => " ◂ Menu ",
            (true, true) => " ◂ Menu ▸ ",
        })
        .title_bottom(" ↑↓←→ choose · Enter run · Esc close ")
        .border_style(Style::new().fg(ACCENT));
    let inner = block.inner(r);
    frame.render_widget(Clear, r);
    frame.render_widget(block, r);
    let n = cols.len().max(1) as u16;
    let cw = inner.width / n;
    for (c, lines) in cols.into_iter().enumerate() {
        let x = inner.x + c as u16 * cw;
        frame.render_widget(Paragraph::new(lines), Rect::new(x, inner.y, cw, inner.height));
    }
    at.into_iter()
        .filter(|&(_, line, _)| (line as u16) < inner.height)
        .map(|(c, line, i)| (Rect::new(inner.x + c as u16 * cw, inner.y + line as u16, cw, 1), i))
        .collect()
}

/// Hands the terminal to a program (as MC does): FileCraft's screen is put away, the program runs
/// with the terminal, and after a key FileCraft comes back. A Ctrl+O shell (D-39) returns on
/// `exit`, without the pause, and the panels are listed again.
fn run_in_terminal(terminal: ratatui::DefaultTerminal, l: &filecraft_platform::Launch, tui: &mut Tui) -> std::io::Result<ratatui::DefaultTerminal> {
    use ratatui::crossterm::event;
    use std::io::Write;
    drop(terminal);
    let _ = ratatui::crossterm::execute!(std::io::stdout(), event::DisableMouseCapture, event::DisableBracketedPaste);
    ratatui::restore();
    let shell = std::mem::take(&mut tui.shell_handoff);
    let shown = l.argv.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ");
    if shell {
        let here = l.cwd.as_deref().map(|d| d.display().to_string()).unwrap_or_default();
        println!("FileCraft: shell in {here}; type exit to return to the panels.");
    } else {
        println!("$ {shown}");
    }
    match filecraft_platform::run_foreground(l) {
        Ok(st) if !st.success() => println!("\n[{shown}: {st}]"),
        Ok(_) => {}
        Err(e) => {
            tui.status = Some(format!("cannot start {shown}: {e}"));
            println!("cannot start {shown}: {e}");
        }
    }
    if shell {
        // Whatever the shell changed shows at once.
        tui.act(filecraft_frontend::Action::Refresh);
        let other = 1 - tui.active();
        tui.focus(other);
        tui.act(filecraft_frontend::Action::Refresh);
        tui.focus(1 - other);
    } else {
        print!("\nPress Enter to return to FileCraft");
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
    }
    // A fresh terminal draws the whole (fresh, alternate) screen on its first frame; no clear,
    // which would ask the terminal for the cursor position.
    let terminal = ratatui::try_init()?;
    ratatui::crossterm::execute!(std::io::stdout(), event::EnableMouseCapture, event::EnableBracketedPaste)?;
    Ok(terminal)
}

/// Runs the TUI in the real terminal until the user quits; the session is saved on the way out.
pub fn run(mut tui: Tui) -> std::io::Result<()> {
    use ratatui::crossterm::event;
    let mut terminal = ratatui::try_init()?;
    ratatui::crossterm::execute!(std::io::stdout(), event::EnableMouseCapture, event::EnableBracketedPaste)?;
    // Output of the built-in terminal and finished background work end the wait for a key.
    let wake = filecraft_platform::WakePipe::new()?;
    tui.engine_mut().set_waker(wake.waker());
    let result = (|| -> std::io::Result<()> {
        loop {
            tui.pump();
            tui.tick();
            terminal.draw(|f| tui.draw(f))?;
            tui.to_terminal(&mut std::io::stdout())?;
            if tui.quit_requested {
                return Ok(());
            }
            // Keys and the engine's threads end the wait; the tick is only a safety net.
            let frame = tui.picture.as_ref().and_then(PictureView::delay_ms).map_or(1000, |ms| u64::from(ms.clamp(20, 1000)));
            let wait = Duration::from_millis(if tui.busy() { 50 } else { frame });
            if !event::poll(Duration::ZERO)? && !wake.wait(wait) {
                event::poll(wait)?;
            }
            while event::poll(Duration::ZERO)? {
                tui.event(event::read()?);
            }
            if let Some(l) = tui.engine_mut().take_foreground() {
                terminal = run_in_terminal(terminal, &l, &mut tui)?;
            }
        }
    })();
    let _ = ratatui::crossterm::execute!(
        std::io::stdout(),
        event::DisableMouseCapture,
        event::DisableBracketedPaste,
        ratatui::crossterm::cursor::SetCursorStyle::DefaultUserShape
    );
    ratatui::restore();
    tui.before_exit();
    result
}
