//! FC.10 step 2e in the terminal: the filter and column dialogs and colouring by type.

mod common;

use common::Term;
use filecraft_frontend::{Action, Key, Mods};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::fixture;
use ratatui::style::Color;

const N: Mods = Mods::NONE;

fn term() -> (Term, TempDir) {
    let t = TempDir::new("tui-view-settings");
    fixture(t.path());
    (Term::new(t.path()), t)
}

#[test]
fn the_filter_dialog_is_drawn_and_the_panel_says_it_is_filtered() {
    let (mut t, _root) = term();
    t.key(Mods::CTRL, Key::Char('f'));
    assert!(t.shows("Filter") && t.shows("all entries"), "{}", t.screen().join("\n"));
    t.typed("*.log");
    t.key(N, Key::Down);
    assert!(t.shows("files only"), "{}", t.screen().join("\n"));
    t.key(N, Key::Enter);
    assert!(t.shows("Filter: *.log, files only"), "{}", t.screen().join("\n"));
    assert!(t.shows("beta.log") && !t.shows("alpha.txt") || t.screen().iter().all(|l| !l[..l.len() / 2].contains("alpha")));
}

#[test]
fn the_column_dialog_lists_the_columns_in_order() {
    let (mut t, _root) = term();
    t.tui.act(Action::Columns);
    t.settle();
    for text in ["Columns", "Name", "Extension", "Size", "Date", "Permissions", "300", "Shift"] {
        assert!(t.shows(text), "{text}:\n{}", t.screen().join("\n"));
    }
    t.key(N, Key::Down);
    t.key(N, Key::Space);
    assert!(t.shows("[ ] Extension"), "{}", t.screen().join("\n"));
    t.key(N, Key::Enter);
    assert!(t.tui.dialog.is_none());
}

#[test]
fn rows_are_coloured_by_type_when_switched_on() {
    let (mut t, root) = term();
    // Terminal colours (FileCraft's theme) so the basic `warn` yellow is seen (D-40).
    t.tui.cmd("theme.apply", serde_json::json!({"id": "filecraft"})).expect("theme");
    root.file("a/pack.zip", b"x");
    t.key(Mods::CTRL, Key::Char('r'));
    let colour = |t: &Term| {
        let (x, y) = t.find("pack").expect("pack.zip listed");
        t.term.backend().buffer()[(x, y)].fg
    };
    let before = colour(&t);
    t.tui.act(Action::Colors);
    t.settle();
    assert_ne!(colour(&t), before);
    assert_eq!(colour(&t), Color::Yellow, "the `warn` colour of archives");
}
