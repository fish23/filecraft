//! The built-in terminal in the window (D-48): egui events for its program, and its cells.

use egui::{Color32, Event, FontId, Modifiers, PointerButton, Pos2, Rect, Sense, Ui, pos2, vec2};
use filecraft_engine::theme::{Rgb, ensure_contrast};
use filecraft_frontend::{Frontend, Key, Mods, TermCode};
use filecraft_terminal::mouse::{Button, Mouse};
use filecraft_terminal::{Cell, Color, CursorStyle};

use crate::theme::Palette;

/// The least contrast of a numbered colour on the theme's background.
const READABLE: f32 = 4.0;
/// The title line above the cells.
pub const TITLE: f32 = 22.0;

fn font(fe: &Frontend) -> FontId {
    FontId::monospace(fe.engine().setting("terminal.font_size").and_then(|v| v.as_u64()).unwrap_or(14) as f32)
}

/// Width and height of one cell.
pub fn cell_size(fe: &Frontend, ctx: &egui::Context) -> (f32, f32) {
    let font = font(fe);
    ctx.fonts_mut(|f| (f.glyph_width(&font, 'M'), f.row_height(&font).ceil()))
}

fn named(key: egui::Key) -> Option<Key> {
    use egui::Key as E;
    Some(match key {
        E::ArrowUp => Key::Up,
        E::ArrowDown => Key::Down,
        E::ArrowLeft => Key::Left,
        E::ArrowRight => Key::Right,
        E::PageUp => Key::PageUp,
        E::PageDown => Key::PageDown,
        E::Home => Key::Home,
        E::End => Key::End,
        E::Enter => Key::Enter,
        E::Escape => Key::Escape,
        E::Backspace => Key::Backspace,
        E::Tab => Key::Tab,
        E::Insert => Key::Insert,
        E::Delete => Key::Delete,
        _ => return (1..=12).find(|n| egui::Key::from_name(&format!("F{n}")) == Some(key)).map(Key::F),
    })
}

/// The character of a key pressed with Ctrl or Alt (those come without text).
fn character(key: egui::Key, m: Modifiers) -> Option<char> {
    if key == egui::Key::Space {
        return Some(' ');
    }
    let mut name = key.symbol_or_name().chars();
    let (Some(c), None) = (name.next(), name.next()) else { return None };
    Some(if m.shift { c } else { c.to_ascii_lowercase() })
}

/// Gives this frame's keyboard input to the program; `true` when a paste was asked for.
pub fn keys(fe: &mut Frontend, ctx: &egui::Context) -> bool {
    let mut paste = false;
    let mut shortcut = false;
    let events: Vec<Event> = ctx.input_mut(|i| {
        let mine = |e: &Event| matches!(e, Event::Key { .. } | Event::Text(_) | Event::Paste(_) | Event::Copy | Event::Cut | Event::Ime(_));
        let (keys, rest) = std::mem::take(&mut i.events).into_iter().partition(mine);
        i.events = rest;
        keys
    });
    for e in events {
        // Alt+T in the middle of a frame: what follows belongs to the panels, from the next on.
        if !fe.terminal_focused() {
            break;
        }
        match e {
            Event::Key { key, pressed: true, modifiers: m, .. } => {
                let ctrl = m.ctrl || m.command;
                let mods = Mods { ctrl, shift: m.shift, alt: m.alt };
                shortcut = ctrl || m.alt;
                if ctrl && m.shift && key == egui::Key::V {
                    paste = true;
                } else if ctrl && m.shift && key == egui::Key::C {
                    fe.terminal_copy();
                } else if let Some(k) = named(key) {
                    fe.terminal_key(mods, TermCode::Key(k));
                } else if shortcut && let Some(c) = character(key, m) {
                    fe.terminal_key(mods, TermCode::Char(c));
                }
            }
            // The text of a shortcut's letter is not typed text.
            Event::Text(_) if shortcut => {}
            Event::Text(t) | Event::Ime(egui::ImeEvent::Commit(t)) => {
                for c in t.chars() {
                    fe.terminal_key(Mods::NONE, TermCode::Char(c));
                }
            }
            Event::Paste(t) => fe.terminal_paste(&t),
            // What egui made of Ctrl+C and Ctrl+X; with Shift it copies the mark.
            Event::Copy if ctx.input(|i| i.modifiers.shift) => fe.terminal_copy(),
            Event::Copy => fe.terminal_key(Mods::CTRL, TermCode::Char('c')),
            Event::Cut => fe.terminal_key(Mods::CTRL, TermCode::Char('x')),
            _ => {}
        }
    }
    paste
}

fn rgb((r, g, b): (u8, u8, u8)) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn colours(c: &Cell, p: &Palette) -> (Color32, Color32) {
    let pick = |c: Color, default: Color32| match c {
        Color::Default => default,
        Color::Idx(n) => rgb(filecraft_terminal::palette::rgb(n)),
        Color::Rgb(r, g, b) => rgb((r, g, b)),
    };
    let (mut fg, bg) = (pick(c.fgcolor(), p.text), pick(c.bgcolor(), p.panel));
    // A numbered colour on the theme's own background must stay readable (programs expect black
    // there: their dark blue is lost on Norton Commander's blue).
    if let (Color::Idx(_), Color::Default) = (c.fgcolor(), c.bgcolor()) {
        let plain = |c: Color32| Rgb(c.r(), c.g(), c.b());
        let Rgb(r, g, b) = ensure_contrast(plain(fg), plain(bg), READABLE);
        fg = rgb((r, g, b));
    }
    let (fg, bg) = if c.inverse() { (bg, fg) } else { (fg, bg) };
    (if c.dim() { fg.gamma_multiply(0.6) } else { fg }, bg)
}

/// The mouse over the cells (`body`, the first at `origin`); `true`: paste.
fn mouse(fe: &mut Frontend, ui: &Ui, area: &egui::Response, body: Rect, (w, h): (f32, f32)) -> bool {
    let Some((rows, cols)) = fe.terminal().map(|t| (t.screen().size().0.get(), t.screen().size().1.get())) else { return false };
    let origin = pos2(body.left() + 4.0, body.top());
    let cell = |at: Pos2| {
        let one = |v: f32, size: f32, n: u16| (v / size).floor().clamp(0.0, f32::from(n - 1)) as u16;
        (one(at.y - origin.y, h, rows), one(at.x - origin.x, w, cols))
    };
    let held = area.is_pointer_button_down_on() || area.dragged();
    if !area.contains_pointer() && !held {
        return false;
    }
    let button = |b: PointerButton| match b {
        PointerButton::Primary => Some(Button::Left),
        PointerButton::Middle => Some(Button::Middle),
        PointerButton::Secondary => Some(Button::Right),
        _ => None,
    };
    // The focus follows the click; the frame's events go to the cells in their order.
    let (events, down) = ui.input(|i| {
        let down = [PointerButton::Primary, PointerButton::Middle, PointerButton::Secondary].into_iter().find(|b| i.pointer.button_down(*b));
        (i.events.clone(), down.and_then(button))
    });
    let mut paste = false;
    for e in events {
        match e {
            Event::PointerButton { pos, button: b, pressed, modifiers: m } => {
                let Some(b) = button(b) else { continue };
                let (row, col) = cell(pos);
                let mods = Mods { ctrl: m.ctrl, shift: m.shift, alt: m.alt };
                paste |= fe.terminal_mouse(if pressed { Mouse::Down(b) } else { Mouse::Up(b) }, row, col, mods);
            }
            Event::PointerMoved(pos) => {
                let (row, col) = cell(pos);
                fe.terminal_mouse(Mouse::Move(down), row, col, Mods { shift: ui.input(|i| i.modifiers.shift), ..Mods::NONE });
            }
            _ => {}
        }
    }
    paste
}

/// Draws the terminal into `rect`, its title line first; `true`: the clipboard should be pasted.
pub fn draw(fe: &mut Frontend, ui: &mut Ui, rect: Rect, p: &Palette) -> bool {
    let (w, h) = cell_size(fe, ui.ctx());
    let font = font(fe);
    let title = Rect::from_min_size(rect.min, vec2(rect.width(), TITLE));
    let body = Rect::from_min_max(pos2(rect.left(), title.bottom()), rect.max);
    let fits = |room: f32, one: f32| (room / one).floor().clamp(1.0, 2000.0) as u16;
    fe.terminal_size(fits(body.height(), h), fits(body.width() - 8.0, w));

    let line = ui.interact(title, egui::Id::unique("fc-terminal-line"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::ResizeVertical);
    let area = ui.interact(body, egui::Id::unique("fc-terminal"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Text);
    if line.clicked() || area.clicked() || area.is_pointer_button_down_on() {
        fe.terminal_focus(true);
    }
    let paste = mouse(fe, ui, &area, body, (w, h));
    if line.dragged()
        && let Some(at) = line.interact_pointer_pos()
    {
        let total = ui.max_rect();
        fe.terminal_drag(total.bottom() - at.y, total.height());
    } else if line.drag_stopped() {
        fe.terminal_height_save();
    }
    if area.contains_pointer() || line.contains_pointer() {
        // One step of a wheel is 40 points in egui; a touchpad sends many small ones.
        const STEP: f32 = 40.0;
        let id = egui::Id::unique("fc-terminal-wheel");
        let wheel = ui.ctx().data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0) + ui.input(|i| i.smooth_scroll_delta().y);
        let clicks = (wheel / STEP).trunc();
        ui.ctx().data_mut(|d| d.insert_temp(id, wheel - clicks * STEP));
        let at = ui.input(|i| i.pointer.hover_pos()).unwrap_or(body.min) - body.min;
        for _ in 0..(clicks.abs() as u32).min(50) {
            let what = if clicks > 0.0 { Mouse::WheelUp } else { Mouse::WheelDown };
            fe.terminal_mouse(what, (at.y.max(0.0) / h) as u16, (at.x.max(0.0) / w) as u16, Mods::NONE);
        }
    }

    let (focused, bell) = (fe.terminal_focused(), fe.terminal_bell());
    if bell {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
    }
    let shape = fe.terminal_cursor();
    let Some(t) = fe.terminal() else { return paste };
    let screen = t.screen();
    let painter = ui.painter_at(rect);
    let frame = if bell {
        p.warn
    } else if focused {
        p.panel_active
    } else {
        p.panel_inactive
    };
    painter.rect(rect, 0.0, p.panel, egui::Stroke::new(1.0, frame), egui::StrokeKind::Inside);
    let place = t.shell_cwd().map(|d| d.display().to_string()).unwrap_or_default();
    let name = if t.title().is_empty() { &place } else { t.title() };
    let history = if screen.scrollback() > 0 { format!("  ·  history: {} lines back", screen.scrollback()) } else { String::new() };
    let colour = if focused { p.accent } else { p.muted };
    painter.text(
        pos2(title.left() + 8.0, title.center().y),
        egui::Align2::LEFT_CENTER,
        format!("Terminal  {name}{history}"),
        egui::TextStyle::Small.resolve(ui.style()),
        colour,
    );

    let origin = pos2(body.left() + 4.0, body.top());
    let at = |row: u16, col: u16| pos2(origin.x + f32::from(col) * w, origin.y + f32::from(row) * h);
    let (rows, cols) = (screen.size().0.get(), screen.size().1.get());
    for row in 0..rows {
        let mut col = 0;
        while col < cols {
            let Some(first) = screen.cell(row, col) else { break };
            // One piece per run of cells that look the same; a wide character stands alone.
            let marked = fe.terminal_marked(row, col);
            let colours = |c: &Cell| if marked { (p.selected_text, p.selected) } else { colours(c, p) };
            let (fg, bg) = colours(first);
            let look = |c: &Cell| (colours(c), c.underline(), c.bold(), c.italic());
            let start = col;
            let mut text = String::new();
            while let Some(c) = screen.cell(row, col).filter(|c| look(c) == look(first) && fe.terminal_marked(row, col) == marked) {
                let plain = !c.has_contents() || c.contents().is_ascii();
                if !plain && !text.is_empty() {
                    break;
                }
                text.push_str(if c.has_contents() { c.contents() } else { " " });
                col += if c.is_wide() { 2 } else { 1 };
                if !plain || col >= cols {
                    break;
                }
            }
            let piece = Rect::from_min_max(at(row, start), at(row + 1, col));
            if bg != p.panel {
                painter.rect_filled(piece, 0.0, bg);
            }
            if !text.trim().is_empty() {
                painter.text(piece.min, egui::Align2::LEFT_TOP, text.trim_end(), font.clone(), fg);
                // The font has one weight: bold is drawn twice, a hair apart.
                if first.bold() {
                    painter.text(piece.min + vec2(0.5, 0.0), egui::Align2::LEFT_TOP, text.trim_end(), font.clone(), fg);
                }
            }
            if first.underline() {
                painter.hline(piece.x_range(), piece.bottom() - 1.5, egui::Stroke::new(1.0, fg));
            }
        }
    }
    if !screen.hide_cursor() && screen.scrollback() == 0 {
        let (row, col) = screen.cursor_position();
        cursor(&painter, &font, shape, focused, Rect::from_min_max(at(row, col), at(row + 1, col + 1)), p, screen.cell(row, col));
    }
    paste
}

fn cursor(painter: &egui::Painter, font: &FontId, style: CursorStyle, focused: bool, r: Rect, p: &Palette, under: Option<&Cell>) {
    if !focused {
        painter.rect_stroke(r, 0.0, egui::Stroke::new(1.0, p.muted), egui::StrokeKind::Inside);
        return;
    }
    let part: Option<Rect> = match style {
        CursorStyle::BlinkUnderline | CursorStyle::SteadyUnderline => Some(Rect::from_min_max(pos2(r.left(), r.bottom() - 2.0), r.max)),
        CursorStyle::BlinkVerticalBar | CursorStyle::SteadyVerticalBar => Some(Rect::from_min_max(r.min, pos2(r.left() + 2.0, r.bottom()))),
        _ => None,
    };
    painter.rect_filled(part.unwrap_or(r), 0.0, p.text);
    if part.is_none()
        && let Some(c) = under.filter(|c| c.has_contents())
    {
        let at: Pos2 = r.min;
        painter.text(at, egui::Align2::LEFT_TOP, c.contents(), font.clone(), p.panel);
    }
}

/// The command line (T3): the directory, the text and its cursor.
pub fn command_line(fe: &Frontend, ui: &mut Ui, p: &Palette) {
    let Some(l) = fe.command_line() else { return };
    let (w, h) = cell_size(fe, ui.ctx());
    let font = font(fe);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let cols = (rect.width() / w) as usize;
    let place: Vec<char> = l.place.chars().collect();
    let shown = place.len().min(cols / 2);
    let cut = if shown < place.len() { "…" } else { "" };
    let place = format!("{cut}{}$ ", place[place.len() - shown..].iter().collect::<String>());
    let start = place.chars().count();
    let room = cols.saturating_sub(start + 1);
    let skip = (l.cursor + 1).saturating_sub(room);
    let text: String = l.text.chars().skip(skip).take(room).collect();
    let at = |col: usize| pos2(rect.left() + col as f32 * w, rect.top());
    let painter = ui.painter_at(rect);
    let owner = !fe.terminal_focused() && fe.quick.is_none();
    painter.text(at(0), egui::Align2::LEFT_TOP, place, font.clone(), p.muted);
    painter.text(at(start), egui::Align2::LEFT_TOP, text, font, if owner { p.text } else { p.muted });
    if owner {
        painter.rect_filled(Rect::from_min_size(at(start + l.cursor - skip), vec2(2.0, h)), 0.0, p.accent);
    }
}
