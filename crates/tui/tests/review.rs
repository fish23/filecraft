//! FC.10 step 1c: Change Review in the terminal (FC-SBCR-01/03/04/07, SB-CR-T03/T07/T09 parity):
//! the header, the marks as glyphs, tombstones, the key bar without file-changing keys, Changes
//! only, the journal and the commit confirmation, all drawn from the shared review model.
#![cfg(target_os = "linux")]

mod common;

use common::{Term, context};
use filecraft_engine::Engine;
use filecraft_frontend::{Key, Mods};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::{fixture, review_fixture};

const N: Mods = Mods::NONE;
const C: Mods = Mods::CTRL;

fn review() -> (Term, TempDir, String) {
    let t = TempDir::new("tui-review");
    fixture(t.path());
    let (state, id) = review_fixture(t.path());
    let engine = Engine::new(context(t.path()).with_sandbox_store(state));
    let mut term = Term::with(engine, t.path(), 120, 30);
    term.tui.open_review(&id);
    term.settle();
    (term, t, id)
}

#[test]
fn the_header_marks_and_key_bar_show_a_review_that_cannot_be_mistaken_for_live() {
    let (t, _root, id) = review();
    let s = t.screen().join("\n");
    assert!(t.tui.review().is_some(), "{:?}", t.tui.status);
    for text in ["REVIEW", "ORIGINAL", "SANDBOX", "night-01", &id[..8], "Agent: test-client 1.2", "declared"] {
        assert!(t.shows(text), "{text} in the header:\n{s}");
    }
    for text in ["+ new.txt", "M a.txt", "R /kept", "D old.txt", "(deleted)"] {
        assert!(t.shows(text), "{text} marked:\n{s}");
    }
    assert!(!t.shows("scratch.tmp"), "create then delete cancels:\n{s}");
    for label in ["F2 Validate", "F9 Commit", "Shift+F9 Discard", "Esc Close"] {
        assert!(t.shows(label), "key bar shows {label}:\n{s}");
    }
    for label in ["F5 Copy", "F6 Move", "F8 Trash", "F7 MkDir"] {
        assert!(!t.shows(label), "a review offers no {label}:\n{s}");
    }
    assert!(t.shows("+2 M1 R1 D1"), "counts come from the engine:\n{s}");
}

#[test]
fn changes_only_hides_the_unchanged_and_the_journal_is_the_history() {
    let (mut t, _root, _id) = review();
    assert!(t.shows("readme.md") || t.shows("docs"), "{}", t.screen().join("\n"));
    t.key(C, Key::Char('f'));
    assert!(t.shows("Changes only"), "{}", t.screen().join("\n"));
    t.key(C, Key::Char('f'));
    assert!(t.shows("All"), "{}", t.screen().join("\n"));
    t.key(C, Key::Char('j'));
    assert!(t.shows("the history of operations"), "{}", t.screen().join("\n"));
    assert!(t.shows("scratch.tmp"), "the journal remembers what the diff cancelled:\n{}", t.screen().join("\n"));
    t.key(C, Key::Char('j'));
    assert!(!t.shows("the history of operations"));
}

#[test]
fn commit_asks_for_the_whole_id_and_a_validation_comes_first() {
    let (mut t, root, id) = review();
    t.key(N, Key::F(9));
    assert!(t.tui.dialog.is_none() && t.shows("Validate"), "a commit without a validation is refused:\n{}", t.screen().join("\n"));
    t.key(N, Key::F(2));
    assert!(t.shows("no conflicts"), "{}", t.screen().join("\n"));
    t.key(N, Key::F(9));
    assert!(t.shows("Commit the sandbox") && t.shows(&id), "the ID to type is on the screen:\n{}", t.screen().join("\n"));
    t.key(N, Key::Escape);
    assert!(t.tui.dialog.is_none() && root.path().join("review/base/old.txt").exists());
    t.key(N, Key::F(9));
    t.typed(&id);
    t.key(N, Key::Enter);
    assert!(t.tui.review().is_none());
    assert!(root.path().join("review/base/new.txt").exists() && !root.path().join("review/base/old.txt").exists());
}

#[test]
fn escape_closes_the_review_and_the_panels_come_back() {
    let (mut t, root, _id) = review();
    t.key(N, Key::Escape);
    assert!(t.tui.review().is_none());
    assert!(t.shows("alpha.txt") && t.shows("F5 Copy"), "the ordinary panels are back:\n{}", t.screen().join("\n"));
    drop(root);
}

/// FC-SBCR-05 / SB-CR-T05: F3 shows the original and the resulting item in the internal viewer,
/// and nothing in a review opens an editor, an external program or a file operation.
#[test]
fn f3_views_the_original_and_the_result_and_nothing_else_opens() {
    use filecraft_model::RawPath;
    let (mut t, root, _id) = review();
    let a = RawPath::from_bytes(b"a.txt".to_vec());
    t.tui.set_cursor(0, &a);
    t.key(N, Key::F(3));
    assert!(t.tui.viewer.is_some(), "{}", t.screen().join("\n"));
    assert!(t.shows("alpha") && !t.shows("alpha changed"), "the original:\n{}", t.screen().join("\n"));
    t.key(N, Key::Escape);
    assert!(t.tui.viewer.is_none() && t.tui.review().is_some(), "Esc closes the viewer, not the review");
    t.tui.set_cursor(1, &a);
    t.key(N, Key::Tab);
    t.key(N, Key::F(3));
    assert!(t.shows("alpha changed"), "the result:\n{}", t.screen().join("\n"));
    t.key(N, Key::Escape);
    // F4 (editor), Enter (Smart Open), F5..F8 (file operations) change nothing.
    let before = std::fs::read(root.path().join("review/base/a.txt")).unwrap();
    for k in [Key::F(4), Key::Enter, Key::F(5), Key::F(6), Key::F(7), Key::F(8)] {
        t.key(N, k);
        while t.tui.dialog.is_some() {
            t.key(N, Key::Escape);
        }
    }
    assert_eq!(std::fs::read(root.path().join("review/base/a.txt")).unwrap(), before);
    assert!(t.tui.review().is_some());
    let names: Vec<String> =
        std::fs::read_dir(root.path().join("review/base")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().all(|n| ["a.txt", "old.txt", "docs", "keep"].contains(&n.as_str())), "the original is untouched: {names:?}");
}

/// SB-CR-T03: the marks are glyphs in the text, so they read without any colour.
#[test]
fn marks_are_glyphs_not_colour() {
    let (t, _root, _id) = review();
    let buf = t.screen().join("\n");
    for glyph in ["+ new.txt", "M a.txt", "R /kept", "D old.txt"] {
        assert!(buf.contains(glyph), "{glyph}:\n{buf}");
    }
}
