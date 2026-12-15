//! D-42 a: the TUI viewer fills the terminal; rows are cut to its width, Right scrolls
//! sideways, F2 wraps.

mod common;

use common::Term;
use filecraft_frontend::{Key, Mods};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::fixture;

#[test]
fn the_viewer_fills_the_terminal_scrolls_sideways_and_wraps() {
    let t = TempDir::new("tui-viewer");
    fixture(t.path());
    let long: String = (0..250).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
    t.file("a/0wide.txt", format!("{long}\nend\n").as_bytes());
    let mut term = Term::new(t.path());
    term.typed("0w");
    term.key(Mods::NONE, Key::Escape);
    term.key(Mods::NONE, Key::F(3));
    term.settle();
    let screen = term.screen().join("\n");
    assert!(term.shows(&format!("│{}│", &long[..98])), "a row as wide as the 100-column terminal inside the frame:\n{screen}");
    term.key(Mods::NONE, Key::Right);
    assert!(term.shows(&format!("│{}│", &long[8..106])) && term.shows("col 9"), "{}", term.screen().join("\n"));
    term.key(Mods::NONE, Key::F(2));
    assert!(term.shows("WRAP"), "{}", term.screen().join("\n"));
    assert!(term.shows(&format!("│{}│", &long[98..196])) && term.shows(&format!("│{}", &long[196..])), "{}", term.screen().join("\n"));
    term.key(Mods::NONE, Key::Escape);
    assert!(!term.shows("WRAP"));
}
