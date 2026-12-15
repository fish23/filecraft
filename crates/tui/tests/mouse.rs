//! FC.07 start (D-34 d): the mouse in the TUI does what it does in the GUI, and Multi-Rename
//! scrolls its preview and edits its counter.

mod common;

use common::Term;
use filecraft_frontend::{Key, Mods};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::fixture;
use filecraft_tui::crossterm::event::{MouseButton, MouseEventKind};

const N: Mods = Mods::NONE;

fn term() -> (Term, TempDir) {
    let t = TempDir::new("tui-mouse");
    fixture(t.path());
    (Term::new(t.path()), t)
}

fn cursor(t: &Term) -> String {
    t.tui.tab(t.tui.active()).cursor.as_ref().map(|c| c.display_lossy()).unwrap_or_default()
}

#[test]
fn a_click_focuses_the_panel_and_moves_the_cursor() {
    let (mut t, _root) = term();
    t.key(N, Key::Tab);
    assert_eq!(t.tui.active(), 1);
    t.click("readme.md");
    assert_eq!(t.tui.active(), 0, "clicking the left panel focuses it");
    assert_eq!(cursor(&t), "readme.md");
}

#[test]
fn a_double_click_opens_and_a_right_click_selects() {
    let (mut t, root) = term();
    t.click("beta.log");
    t.mouse(MouseEventKind::Down(MouseButton::Right), t.find("beta.log").unwrap().0, t.find("beta.log").unwrap().1);
    assert_eq!(t.tui.tab(0).selection.len(), 1, "right click toggles the selection");
    t.click("/sub");
    t.click("/sub");
    let here = t.tui.tab(0).location.as_ref().map(filecraft_model::Location::display).unwrap_or_default();
    assert_eq!(here, root.path().join("a/sub").display().to_string(), "double click enters the directory");
}

#[test]
fn the_wheel_moves_the_cursor_and_scrolls_the_viewer() {
    let (mut t, _root) = term();
    t.key(N, Key::Home);
    let (x, y) = t.find("alpha.txt").unwrap();
    t.mouse(MouseEventKind::ScrollDown, x, y);
    assert_ne!(cursor(&t), "..", "wheel down moves the cursor down:\n{}", t.screen().join("\n"));
    t.typed("rea");
    t.key(N, Key::Escape);
    t.key(N, Key::F(3));
    t.mouse(MouseEventKind::ScrollDown, 10, 5);
    assert!(!t.shows("Hello from FileCraft"), "the wheel scrolls the viewer:\n{}", t.screen().join("\n"));
}

#[test]
fn key_bar_and_menu_items_are_clickable() {
    let (mut t, _root) = term();
    t.click("MkDir");
    assert!(t.shows("New directory"), "{}", t.screen().join("\n"));
    t.key(N, Key::Escape);
    t.key(N, Key::F(9));
    t.click("Show hidden files");
    // D-41: shown by default, so the item hides them.
    assert!(!t.tui.tab(0).show_hidden, "a click runs the menu item");
    assert!(!t.shows("Show hidden files"), "and closes the menu");
}

#[test]
fn multi_rename_scrolls_its_preview_and_edits_the_counter() {
    let t0 = TempDir::new("tui-mr");
    fixture(t0.path());
    for i in 0..40 {
        std::fs::write(t0.path().join(format!("a/f{i:02}.dat")), "x").unwrap();
    }
    let mut t = Term::new(t0.path());
    t.key(Mods::CTRL, Key::Char('a'));
    t.key(Mods::CTRL, Key::Char('m'));
    assert!(t.shows("alpha.txt"), "the first row is shown:\n{}", t.screen().join("\n"));
    t.key(N, Key::PageDown);
    assert!(!t.shows("alpha.txt") && t.shows("f20.dat"), "PgDn scrolls the preview by a page:\n{}", t.screen().join("\n"));
    t.key(N, Key::Home);
    assert!(t.shows("alpha.txt"), "Home goes back to the top");
    // Name mask: [C]; counter start 7, step 2, digits 3.
    for _ in 0..4 {
        t.key(N, Key::Backspace);
    }
    t.typed("[C]");
    // Tab: extension, search, replace, then the counter fields start, step and digits.
    for _ in 0..3 {
        t.key(N, Key::Tab);
    }
    for value in ["7", "2", "3"] {
        t.key(N, Key::Tab);
        t.key(N, Key::Backspace);
        t.typed(value);
    }
    let m = t.tui.multi_rename.as_ref().expect("tool open");
    assert_eq!((m.counter_start, m.counter_step, m.counter_digits), (7, 2, 3), "Tab reaches the counter fields:\n{}", t.screen().join("\n"));
    // Panel order: sub (7), alpha.txt (9), beta.log (11), …
    assert!(t.shows("009.txt") && t.shows("011.log"), "the preview uses the counter:\n{}", t.screen().join("\n"));
}
