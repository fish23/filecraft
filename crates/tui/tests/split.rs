//! FC-PNL-02/04 in the terminal: the line between the panels moves with keys and the mouse, the
//! ratio survives a restart, one panel can fill the window; and F1 is a key reference one can
//! find things in.

mod common;

use common::Term;
use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Key, Mods};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::fixture;
use filecraft_tui::crossterm::event::{MouseButton, MouseEventKind};
use serde_json::json;

const N: Mods = Mods::NONE;
const ALT: Mods = Mods::ALT;
const ALT_SHIFT: Mods = Mods { ctrl: false, shift: true, alt: true };

fn open(t: &TempDir) -> Term {
    let ctx = Context::desktop().with_config_dir(t.path().join("config")).with_state_dir(t.path().join("state"));
    Term::with(Engine::new(ctx), t.path(), 100, 30)
}

fn term() -> (Term, TempDir) {
    let t = TempDir::new("tui-split");
    fixture(t.path());
    (open(&t), t)
}

/// Widths of the panels drawn (from their top borders).
fn widths(t: &Term) -> Vec<usize> {
    let screen = t.screen();
    let top = screen.iter().find(|l| l.starts_with('╭')).expect("a panel's top border");
    top.split_inclusive('╮').map(|p| p.chars().count()).filter(|n| *n > 1).collect()
}

fn saved(t: &mut Term) -> serde_json::Value {
    t.tui.cmd("settings.get", json!({"key": "panels.split"})).map(|v| v["value"].clone()).unwrap_or_default()
}

#[test]
fn keys_move_the_line_and_make_the_panels_equal() {
    let (mut t, _root) = term();
    assert_eq!(widths(&t), [50, 50], "equal to begin with");
    t.key(ALT_SHIFT, Key::Right);
    assert_eq!(widths(&t), [55, 45]);
    assert_eq!(saved(&mut t), 550);
    t.key(ALT_SHIFT, Key::Left);
    t.key(ALT_SHIFT, Key::Left);
    assert_eq!(widths(&t), [45, 55]);
    for _ in 0..30 {
        t.key(ALT_SHIFT, Key::Left);
    }
    assert_eq!(widths(&t), [20, 80], "a panel never gets too narrow to use");
    t.key(ALT_SHIFT, Key::Right);
    assert_eq!(widths(&t), [25, 75], "the first key back already shows");
    t.key(ALT, Key::Char('e'));
    assert_eq!(widths(&t), [50, 50]);
    assert_eq!(saved(&mut t), 500);
    t.key(ALT, Key::Left);
    assert_eq!(widths(&t), [50, 50], "Alt+Left alone is still Back");
}

#[test]
fn the_mouse_drags_the_line_and_a_double_click_makes_the_panels_equal() {
    let (mut t, _root) = term();
    t.mouse(MouseEventKind::Down(MouseButton::Left), 50, 10);
    t.mouse(MouseEventKind::Drag(MouseButton::Left), 60, 12);
    t.mouse(MouseEventKind::Drag(MouseButton::Left), 70, 14);
    assert_eq!(widths(&t), [70, 30], "the line follows the pointer");
    t.mouse(MouseEventKind::Up(MouseButton::Left), 70, 14);
    assert_eq!(saved(&mut t), 700);
    t.mouse(MouseEventKind::Drag(MouseButton::Left), 30, 10);
    assert_eq!(widths(&t), [70, 30], "released is released");
    for _ in 0..2 {
        t.mouse(MouseEventKind::Down(MouseButton::Left), 70, 10);
        t.mouse(MouseEventKind::Up(MouseButton::Left), 70, 10);
    }
    assert_eq!(widths(&t), [50, 50]);
    // A drag that starts in a list moves nothing.
    t.mouse(MouseEventKind::Down(MouseButton::Left), 10, 8);
    t.mouse(MouseEventKind::Drag(MouseButton::Left), 70, 8);
    t.mouse(MouseEventKind::Up(MouseButton::Left), 70, 8);
    assert_eq!(widths(&t), [50, 50]);
}

#[test]
fn one_panel_fills_the_window_and_tab_shows_the_other() {
    let (mut t, _root) = term();
    t.key(ALT_SHIFT, Key::Right);
    t.key(ALT, Key::Char('z'));
    assert_eq!(widths(&t), [100]);
    assert!(t.shows("alpha.txt"), "the active panel");
    t.key(N, Key::Tab);
    assert_eq!(widths(&t), [100]);
    assert!(!t.shows("alpha.txt"), "Tab shows the other one:\n{}", t.screen().join("\n"));
    t.key(ALT, Key::Char('z'));
    assert_eq!(widths(&t), [55, 45], "the ratio from before comes back");
    // The preview needs the other panel.
    t.key(ALT, Key::Char('z'));
    t.key(Mods::CTRL, Key::Char('q'));
    assert_eq!(widths(&t), [55, 45]);
}

#[test]
fn the_ratio_survives_a_restart() {
    let (mut t, root) = term();
    t.key(ALT_SHIFT, Key::Right);
    t.key(ALT_SHIFT, Key::Right);
    drop(t);
    assert_eq!(widths(&open(&root)), [60, 40]);
}

#[test]
fn swap_and_same_place_keep_the_ratio() {
    let (mut t, _root) = term();
    t.key(ALT_SHIFT, Key::Right);
    t.key(Mods::CTRL, Key::Char('u'));
    assert_eq!(widths(&t), [55, 45]);
    assert!(t.find("alpha.txt").expect("the files").0 >= 55, "Ctrl+U: the files are on the right now");
    t.key(N, Key::Tab);
    t.key(ALT, Key::Char('i'));
    let place = |t: &Term, side: usize| t.tui.tab(side).location.as_ref().map(filecraft_model::Location::display);
    assert_eq!(place(&t, 0), place(&t, 1), "Alt+I: the other panel is in the same directory");
}

#[test]
fn the_key_reference_has_sections_scrolls_and_finds() {
    let (mut t, _root) = term();
    t.key(N, Key::F(1));
    for text in ["Panels", "Ctrl+U", "Alt+I", "Alt+Z", "Alt+E"] {
        assert!(t.shows(text), "{text} is on the first page:\n{}", t.screen().join("\n"));
    }
    assert!(!t.shows("Shift+F9"), "there is more than one page");
    t.key(N, Key::End);
    assert!(!t.shows("Ctrl+U") && t.shows("Shift+F9"), "End:\n{}", t.screen().join("\n"));
    t.key(N, Key::Home);
    assert!(t.shows("Ctrl+U"));
    t.typed("swap");
    assert!(t.shows("Ctrl+U") && !t.shows("Alt+I "), "typing finds:\n{}", t.screen().join("\n"));
    for _ in 0..4 {
        t.key(N, Key::Backspace);
    }
    assert!(t.shows("Alt+I"));
    t.key(N, Key::Escape);
    assert!(!t.tui.show_keys);
    t.key(N, Key::F(1));
    assert!(t.shows("Alt+I"), "the next time starts afresh");
}
