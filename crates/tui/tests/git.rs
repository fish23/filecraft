//! G.0R step 3a: the TUI draws the Git dialog and marks a Git panel read-only in its title.

mod common;

use common::Term;
use filecraft_frontend::{Key, Mods};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::{GIT_URL, Step, fixture, git_server};

#[test]
fn the_git_dialog_and_the_read_only_title() {
    let t = TempDir::new("tui-git");
    fixture(t.path());
    let server = git_server(t.path());
    let mut term = Term::new(t.path());
    term.key(Mods::CTRL, Key::Char('g'));
    assert!(term.shows("Mount Git (read-only)") && term.shows("CA file to trust"), "{}", term.screen().join("\n"));
    term.play(&[Step::Field(GIT_URL), Step::Key(Mods::NONE, Key::Enter)]);
    let title = format!("[GIT RO main, light, v1 {}]", &server.c1[..12]);
    assert!(term.shows(&title), "{title} in:\n{}", term.screen().join("\n"));
    assert!(term.shows("run.sh"), "{}", term.screen().join("\n"));
}
