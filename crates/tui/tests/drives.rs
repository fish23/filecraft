//! D-44: the TUI draws the drive list (Alt+F1 / Alt+F2) and the drive letters in Ctrl+D.

mod common;

use common::Term;
use filecraft_frontend::{Key, Mods};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::fixture;
use serde_json::json;

#[test]
fn drive_letters_in_the_bookmarks_and_the_drive_list() {
    let t = TempDir::new("tui-drives");
    fixture(t.path());
    let mut term = Term::new(t.path());
    term.tui
        .cmd("bookmark.add", json!({"label": "Sub dir", "location": {"kind": "local", "path": t.path().join("a/sub").to_str().unwrap()}}))
        .unwrap();
    term.key(Mods::CTRL, Key::Char('d'));
    term.key(Mods::NONE, Key::F(2));
    assert!(term.shows("Drive letter for the row"), "{}", term.screen().join("\n"));
    term.key(Mods::NONE, Key::Char('q'));
    assert!(term.shows("Q: Sub dir"), "{}", term.screen().join("\n"));
    term.key(Mods::NONE, Key::Escape);
    term.key(Mods::ALT, Key::F(2));
    assert!(term.shows("Drive: right panel") && term.shows("Q: Sub dir"), "{}", term.screen().join("\n"));
    term.key(Mods::NONE, Key::Char('q'));
    assert!(!term.shows("Drive: right panel"));
    assert!(term.shows("inner.txt"), "the right panel shows the drive:\n{}", term.screen().join("\n"));
}
