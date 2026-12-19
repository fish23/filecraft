//! The built-in terminal in the TUI (D-48): its title line and its cells.

use filecraft_engine::theme::{Rgb, ensure_contrast};
use filecraft_frontend::{Frontend, Key, Mods, TermCode};
use filecraft_terminal::mouse::{Button, Mouse};
use filecraft_terminal::{Color as TermColor, CursorStyle};
use ratatui::Frame;
use ratatui::crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::{ACCENT, MUTED, WARN, input_of};

/// The least contrast of a numbered colour on the theme's background.
const READABLE: f32 = 4.0;

/// A crossterm key as the terminal's program should get it.
pub fn key_of(ev: &Event) -> Option<(Mods, TermCode)> {
    let Event::Key(k) = ev else { return None };
    if k.kind == KeyEventKind::Release {
        return None;
    }
    if let KeyCode::Char(c) = k.code {
        let mods = Mods { ctrl: k.modifiers.contains(KeyModifiers::CONTROL), shift: false, alt: k.modifiers.contains(KeyModifiers::ALT) };
        return Some((mods, TermCode::Char(c)));
    }
    input_of(ev).events.into_iter().find_map(|e| match e {
        filecraft_frontend::InputEvent::Key(m, key) if !matches!(key, Key::Char(_)) => Some((m, TermCode::Key(key))),
        _ => None,
    })
}

/// A crossterm mouse event for the terminal's cells.
pub fn mouse_of(kind: MouseEventKind) -> Option<Mouse> {
    let button = |b: MouseButton| match b {
        MouseButton::Left => Button::Left,
        MouseButton::Middle => Button::Middle,
        MouseButton::Right => Button::Right,
    };
    Some(match kind {
        MouseEventKind::Down(b) => Mouse::Down(button(b)),
        MouseEventKind::Up(b) => Mouse::Up(button(b)),
        MouseEventKind::Drag(b) => Mouse::Move(Some(button(b))),
        MouseEventKind::Moved => Mouse::Move(None),
        MouseEventKind::ScrollUp => Mouse::WheelUp,
        MouseEventKind::ScrollDown => Mouse::WheelDown,
        _ => return None,
    })
}

/// DECSCUSR's number of a cursor shape.
pub fn shape(s: CursorStyle) -> u8 {
    match s {
        CursorStyle::Default => 0,
        CursorStyle::BlinkBlock => 1,
        CursorStyle::SteadyBlock => 2,
        CursorStyle::BlinkUnderline => 3,
        CursorStyle::SteadyUnderline => 4,
        CursorStyle::BlinkVerticalBar => 5,
        CursorStyle::SteadyVerticalBar => 6,
    }
}

pub fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = u32::from(c[0]) << 16 | u32::from(c.get(1).copied().unwrap_or(0)) << 8 | u32::from(c.get(2).copied().unwrap_or(0));
        for i in 0..4 {
            out.push(if i <= c.len() { char::from(ABC[(n >> (18 - 6 * i) & 63) as usize]) } else { '=' });
        }
    }
    out
}

/// Numbered colours become true colours, so the theme painted over the screen leaves them
/// alone; the default ones stay the theme's.
fn color(c: TermColor) -> Color {
    match c {
        TermColor::Default => Color::Reset,
        TermColor::Idx(n) => {
            let (r, g, b) = filecraft_terminal::palette::rgb(n);
            Color::Rgb(r, g, b)
        }
        TermColor::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

/// A numbered colour on the theme's own background must stay readable (programs expect black
/// there: their dark blue is lost on Norton Commander's blue). Colours a program gives exactly,
/// and those on a background of its own, stay as they are.
fn readable(fg: Color, c: &filecraft_terminal::Cell, panel: Option<Rgb>) -> Color {
    match (fg, panel, c.fgcolor(), c.bgcolor()) {
        (Color::Rgb(r, g, b), Some(bg), TermColor::Idx(_), TermColor::Default) => {
            let Rgb(r, g, b) = ensure_contrast(Rgb(r, g, b), bg, READABLE);
            Color::Rgb(r, g, b)
        }
        _ => fg,
    }
}

/// Draws the terminal into `area`, its first row is the title; returns where the cursor goes.
pub fn draw(fe: &mut Frontend, frame: &mut Frame, area: Rect, panel: Option<Rgb>) -> Option<(u16, u16)> {
    let body = Rect { y: area.y + 1, height: area.height.saturating_sub(1), ..area };
    fe.terminal_size(body.height, body.width);
    let focused = fe.terminal_focused();
    let bell = fe.terminal_bell();
    let t = fe.terminal()?;
    let screen = t.screen();

    let place = t.shell_cwd().map(|d| d.display().to_string()).unwrap_or_default();
    let title = if t.title().is_empty() { place } else { t.title().to_owned() };
    let mark = if bell {
        Style::new().fg(Color::Black).bg(WARN)
    } else if focused {
        Style::new().fg(Color::Black).bg(ACCENT)
    } else {
        Style::new().fg(MUTED)
    };
    let mut spans = vec![Span::styled(" Terminal ", mark), Span::raw(format!(" {title} "))];
    if screen.scrollback() > 0 {
        spans.push(Span::styled(format!(" history: {} lines back ", screen.scrollback()), Style::new().fg(WARN)));
    }
    let used: usize = spans.iter().map(Span::width).sum();
    spans.push(Span::styled("─".repeat(usize::from(area.width).saturating_sub(used)), Style::new().fg(if focused { ACCENT } else { MUTED })));
    frame.render_widget(Line::from(spans), Rect { height: 1, ..area });

    let buf = frame.buffer_mut();
    for y in 0..body.height {
        for x in 0..body.width {
            let out = &mut buf[(body.x + x, body.y + y)];
            out.reset();
            let Some(c) = screen.cell(y, x) else { continue };
            if c.has_contents() {
                out.set_symbol(c.contents());
            }
            let mut m = Modifier::empty();
            for (on, flag) in [
                (c.bold(), Modifier::BOLD),
                (c.dim(), Modifier::DIM),
                (c.italic(), Modifier::ITALIC),
                (c.underline(), Modifier::UNDERLINED),
                (c.inverse() != fe.terminal_marked(y, x), Modifier::REVERSED),
            ] {
                if on {
                    m |= flag;
                }
            }
            out.set_style(Style::new().fg(readable(color(c.fgcolor()), c, panel)).bg(color(c.bgcolor())).add_modifier(m));
        }
    }
    let (row, col) = screen.cursor_position();
    (focused && !screen.hide_cursor() && screen.scrollback() == 0 && row < body.height && col < body.width).then_some((body.x + col, body.y + row))
}
