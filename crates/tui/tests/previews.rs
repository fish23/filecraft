//! FC.10 step 3 in the terminal: Quick View in the other half, Thumbnails as a list with a note.

mod common;

use common::Term;
use filecraft_frontend::{Action, Key, Mods, ViewMode};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::fixture;

const N: Mods = Mods::NONE;

fn term() -> (Term, TempDir) {
    let t = TempDir::new("tui-previews");
    fixture(t.path());
    (Term::new(t.path()), t)
}

/// The right half of the screen.
fn right(t: &Term) -> String {
    t.screen().iter().map(|l| l.chars().skip(50).collect::<String>()).collect::<Vec<_>>().join("\n")
}

#[test]
fn ctrl_q_draws_the_preview_in_the_other_panel() {
    let (mut t, _root) = term();
    t.key(N, Key::End);
    t.key(Mods::CTRL, Key::Char('q'));
    let r = right(&t);
    for text in ["Quick View", "readme.md", "Hello from FileCraft", "second line"] {
        assert!(r.contains(text), "{text}:\n{r}");
    }
    // The preview's panel still says where it is: that is where F5 copies to.
    assert!(t.screen()[1].chars().skip(50).collect::<String>().contains("/b"), "{}", t.screen()[1]);
    t.key(N, Key::Up);
    assert!(right(&t).contains("0123456789"), "{}", right(&t));
    t.key(Mods::CTRL, Key::Char('q'));
    assert!(!right(&t).contains("Quick View"));
}

#[test]
fn the_thumbnails_mode_is_a_list_in_a_terminal_and_says_why() {
    let (mut t, _root) = term();
    t.tui.act(Action::ViewThumbnails);
    t.settle();
    assert_eq!(t.tui.view_mode[0], ViewMode::Thumbnails);
    assert!(t.shows("pictures: graphical window"), "{}", t.screen().join("\n"));
    assert!(t.shows("alpha.txt") && t.shows("readme.md"));
}
