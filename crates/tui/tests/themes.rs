//! FC.10 step 4b in the terminal: the theme list and editor, and the theme's colours on screen.

mod common;

use common::Term;
use filecraft_frontend::{Action, Key, Mods};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::fixture;
use ratatui::style::Color;

const N: Mods = Mods::NONE;

fn term() -> (Term, TempDir) {
    let t = TempDir::new("tui-themes");
    fixture(t.path());
    let engine = filecraft_engine::Engine::new(common::context(t.path()).with_config_dir(t.path().join("config")));
    let mut term = Term::with(engine, t.path(), 100, 40);
    // These tests start from FileCraft's theme (terminal colours); the default is NC (D-40).
    term.tui.cmd("theme.apply", serde_json::json!({"id": "filecraft"})).expect("theme");
    term.draw();
    (term, t)
}

/// A cell inside the left panel's list, below the rows.
fn background(t: &Term) -> Color {
    t.term.backend().buffer()[(10, 30)].bg
}

#[test]
fn filecrafts_theme_keeps_the_terminals_colours_and_others_paint_theirs() {
    let (mut t, _root) = term();
    t.draw();
    assert_eq!(background(&t), Color::Reset);
    t.tui.act(Action::Themes);
    t.draw();
    for text in ["Themes", "FileCraft", "Norton Commander", "High Contrast", "Nord", "c clone", "e edit"] {
        assert!(t.shows(text), "{text}:\n{}", t.screen().join("\n"));
    }
    t.key(N, Key::Down);
    assert_eq!(background(&t), Color::Rgb(0, 0, 0xaa), "Norton Commander's blue, previewed");
    t.key(N, Key::Enter);
    assert_eq!(background(&t), Color::Rgb(0, 0, 0xaa));
    t.tui.act(Action::Themes);
    t.key(N, Key::Up);
    t.key(N, Key::Enter);
    assert_eq!(background(&t), Color::Reset);
}

#[test]
fn a_value_typed_into_the_editor_changes_the_screen() {
    let (mut t, _root) = term();
    t.tui.act(Action::Themes);
    t.key(N, Key::Char('e'));
    for text in ["Edit theme", "Window background", "Panel", "#151923", "Tab dark/light"] {
        assert!(t.shows(text), "{text}:\n{}", t.screen().join("\n"));
    }
    // Down to "Panel" (window, menu bar, toolbar, panel).
    for _ in 0..3 {
        t.key(N, Key::Down);
    }
    for _ in 0..7 {
        t.key(N, Key::Backspace);
    }
    t.typed("#102030");
    t.key(N, Key::Enter);
    assert!(t.shows("#102030"), "{}", t.screen().join("\n"));
    t.key(N, Key::Escape);
    t.key(N, Key::Enter);
    assert_eq!(background(&t), Color::Rgb(0x10, 0x20, 0x30));
}

#[test]
fn colours_by_type_follow_the_theme() {
    let (mut t, _root) = term();
    t.tui
        .cmd("settings.set", serde_json::json!({"key": "view.colors", "value": {"enabled": true, "rules": [{"mask": "*.md", "color": "good"}]}}))
        .unwrap();
    let cell = |t: &Term| {
        let (x, y) = t.find("readme").unwrap();
        t.term.backend().buffer()[(x, y)].fg
    };
    t.draw();
    assert_eq!(cell(&t), Color::Green, "the terminal's own green without a theme");
    t.tui.cmd("theme.apply", serde_json::json!({"id": "classic-commander"})).unwrap();
    t.draw();
    assert_eq!(cell(&t), Color::Rgb(0x55, 0xff, 0x55), "the theme's success colour");
}

/// D-40: without any choice the terminal shows Norton Commander: blue panels, the cursor row
/// black on cyan.
#[test]
fn the_default_look_is_norton_commander_d40() {
    let t = TempDir::new("tui-nc");
    fixture(t.path());
    let engine = filecraft_engine::Engine::new(common::context(t.path()).with_config_dir(t.path().join("config")));
    let mut term = Term::with(engine, t.path(), 100, 40);
    term.draw();
    assert_eq!(background(&term), Color::Rgb(0, 0, 0xaa), "NC blue");
    let row = term.screen().iter().position(|l| l.contains("..")).expect("the cursor row `..`") as u16;
    let x = term.screen()[row as usize].find("..").unwrap() as u16;
    let cell = &term.term.backend().buffer()[(x, row)];
    assert_eq!((cell.bg, cell.fg), (Color::Rgb(0, 0xaa, 0xaa), Color::Rgb(0, 0, 0)), "the cursor: black on cyan");
}
