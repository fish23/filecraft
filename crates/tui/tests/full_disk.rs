//! D-50, FC-FS-09: a copy that does not fit says why; when overwriting in place would fit, the
//! person is asked, and nothing happens without ticking "without guarantees".
//! The "full disk" is a sparse file larger than any disk the tests run on.

mod common;

use common::Term;
use filecraft_engine::Engine;
use filecraft_frontend::{Dialog, Key, Mods};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::Step;

/// 8 TiB, sparse: more than the free space of the machine running the tests.
const HUGE: u64 = 8 << 40;

fn huge(p: &std::path::Path) {
    std::fs::OpenOptions::new().write(true).open(p).unwrap().set_len(HUGE).unwrap();
}

fn start(existing: bool) -> (TempDir, Term) {
    let t = TempDir::new("tui-full");
    let f = t.file("a/big.bin", b"new");
    huge(&f);
    t.dir("b");
    if existing {
        huge(&t.file("b/big.bin", b"old"));
    }
    let mut term = Term::with(Engine::new(common::context(t.path())), t.path(), 110, 30);
    term.key(Mods::NONE, Key::Down);
    (t, term)
}

#[test]
fn a_copy_that_does_not_fit_says_why() {
    let (t, mut term) = start(false);
    term.key(Mods::NONE, Key::F(5));
    term.key(Mods::NONE, Key::Enter);
    term.settle();
    assert!(term.tui.dialog.is_none(), "overwriting in place would not help a new file");
    let s = term.tui.status.clone().unwrap_or_default();
    assert!(s.starts_with("Copy failed: ") && s.contains("needs") && s.contains("free"), "{s}");
    assert!(!t.path().join("b/big.bin").exists());
}

#[test]
fn overwriting_in_place_is_offered_and_needs_the_tick() {
    let (t, mut term) = start(true);
    let (src, dst) = (t.path().join("a/big.bin"), t.path().join("b/big.bin"));
    let copy = |term: &mut Term| {
        term.key(Mods::NONE, Key::F(5));
        term.key(Mods::NONE, Key::Enter);
        term.settle();
        assert!(matches!(term.tui.dialog, Some(Dialog::FullDisk { .. })), "{:?} {:?}", term.tui.dialog, term.tui.status);
    };
    copy(&mut term);
    assert!(term.shows("Not enough space") && term.shows("without guarantees"), "{:#?}", term.screen());

    // Enter without the tick changes nothing.
    term.key(Mods::NONE, Key::Enter);
    assert!(term.tui.dialog.is_none() && term.tui.pending_decision().is_none());
    assert_eq!(std::fs::metadata(&dst).unwrap().len(), HUGE);

    // Again, with the tick; the source is small by now, so that the write ends.
    copy(&mut term);
    std::fs::write(&src, b"small").unwrap();
    term.key(Mods::NONE, Key::F(2));
    term.key(Mods::NONE, Key::Enter);
    // The target exists: the ordinary question, then the write in place.
    assert!(term.tui.pending_decision().is_some(), "{:?}", term.tui.status);
    term.play(&[Step::Decide("overwrite")]);
    assert_eq!(std::fs::read(&dst).unwrap(), b"small", "{:?}", term.tui.status);
    let s = term.tui.status.clone().unwrap_or_default();
    assert!(s.contains("without guarantees"), "{s}");
}
