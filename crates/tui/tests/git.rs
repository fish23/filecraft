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

/// G.0R step 3b/3c: the TUI draws the commit picker and the mounts and cache list.
#[test]
fn the_commit_picker_and_the_cache_list() {
    let t = TempDir::new("tui-git-pick");
    fixture(t.path());
    let _server = git_server(t.path());
    let mut term = Term::new(t.path());
    term.key(Mods::CTRL, Key::Char('g'));
    term.play(&[Step::Field(GIT_URL), Step::Key(Mods::NONE, Key::Enter)]);
    term.key(Mods::ALT, Key::Char('c'));
    assert!(term.shows("Choose a commit") && term.shows("branch dev") && term.shows("commit two"), "{}", term.screen().join("\n"));
    term.typed("one");
    assert!(term.shows("commit one") && !term.shows("commit two"), "{}", term.screen().join("\n"));
    term.key(Mods::NONE, Key::Escape);
    term.key(Mods::ALT, Key::Char('g'));
    assert!(term.shows("Git mounts and cache") && term.shows("[mounted]") && term.shows(GIT_URL), "{}", term.screen().join("\n"));
}
