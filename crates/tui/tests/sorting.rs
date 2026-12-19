//! FC-ECO-02 in the shared frontend and the terminal: while a large directory is being sorted in
//! the background the panel says so, the frontend counts as busy, and when the order arrives the
//! view goes to the cursor (it usually moved).

mod common;

use common::Term;
use filecraft_engine::Engine;
use filecraft_frontend::{Key, Mods};
use filecraft_testkit::TempDir;

#[test]
fn a_large_directory_says_sorting_and_then_scrolls_to_the_cursor() {
    let t = TempDir::new("tui-order");
    for i in 0..12_000 {
        t.file(format!("a/f{i:05}.txt"), b"");
    }
    t.dir("b");
    let mut term = Term::with(Engine::new(common::context(t.path())), t.path(), 100, 30);
    term.key(Mods::NONE, Key::Down);
    assert!(term.shows("f00000.txt") && !term.shows("sorting…"));

    // Reverse the order without pumping: the result cannot have been taken over yet.
    term.tui.run("view.sort_set", serde_json::json!({"key": "name", "descending": true}));
    term.draw();
    assert!(term.shows("sorting…"), "the panel says what it waits for");
    assert!(term.shows("f00001.txt"), "and still shows the order before");
    assert!(term.tui.busy());

    term.settle();
    assert!(!term.shows("sorting…"));
    assert!(term.shows("f00000.txt") && term.shows("f00001.txt"), "the cursor's file went to the end and the view followed it");
    assert!(!term.shows("f11999.txt"));
}
