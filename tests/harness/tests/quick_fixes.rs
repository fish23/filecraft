//! D-43 (user 2026-12-15), GUI and TUI through the shared frontend: the cursor stands on ".." in
//! an empty directory; finished operations leave the operation strip (their result goes to the
//! status line); + and - select and unselect by a mask ("*", "abc.*", "*.txt;*.md").

use std::time::Duration;

use filecraft_engine::Engine;
use filecraft_frontend::{Dialog, Frontend, Key, Mods, ScriptInput};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::{context, fixture, settle};
use serde_json::json;

fn open(t: &TempDir) -> Frontend {
    let mut fe = Frontend::new(Engine::new(context(t.path())));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    settle(&mut fe);
    fe
}

fn key(fe: &mut Frontend, m: Mods, k: Key) {
    fe.handle_input(&mut ScriptInput::key(m, k));
    settle(fe);
}

fn selected(fe: &Frontend) -> Vec<String> {
    fe.tab(0).selection.iter().map(|n| n.display_lossy()).collect()
}

fn mask(fe: &mut Frontend, k: Key, text: &str) {
    key(fe, Mods::NONE, k);
    fe.dialog.as_mut().and_then(Dialog::field_mut).expect("the mask field").push_str(text);
    key(fe, Mods::NONE, Key::Enter);
}

#[test]
fn in_an_empty_directory_the_cursor_stands_on_the_parent_row() {
    let t = TempDir::new("fix-empty");
    fixture(t.path());
    std::fs::create_dir_all(t.path().join("a/empty")).unwrap();
    let mut fe = open(&t);
    fe.cmd("nav.goto", json!({"location": {"kind": "local", "path": t.path().join("a/empty").to_str().unwrap()}})).unwrap();
    settle(&mut fe);
    assert_eq!(fe.tab(0).cursor.as_ref().map(|c| c.display_lossy()).as_deref(), Some(".."));
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(fe.tab(0).location.as_ref().map(|l| fe.engine().display_location(l)), Some(t.path().join("a").display().to_string()));
    assert_eq!(fe.tab(0).cursor.as_ref().map(|c| c.display_lossy()).as_deref(), Some("empty"), "back on the directory it came from");
}

#[test]
fn finished_operations_leave_the_strip_and_report_in_the_status_line() {
    let t = TempDir::new("fix-ops");
    fixture(t.path());
    let mut fe = open(&t);
    fe.cmd("cursor.set", json!({"name": "alpha.txt"})).unwrap();
    key(&mut fe, Mods::NONE, Key::F(5));
    key(&mut fe, Mods::NONE, Key::Enter);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while fe.busy() && std::time::Instant::now() < deadline {
        fe.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(t.path().join("b/alpha.txt").exists());
    assert_eq!(fe.operations.len(), 1, "the engine still knows the operation");
    assert!(fe.shown_operations().is_empty(), "a finished operation is not shown as running: {:?}", fe.shown_operations());
    assert!(fe.status.as_deref().is_some_and(|s| s.contains("Copy") && s.contains("done")), "{:?}", fe.status);
}

#[test]
fn plus_and_minus_select_and_unselect_by_mask() {
    let t = TempDir::new("fix-mask");
    fixture(t.path());
    std::fs::write(t.path().join("a/alpha.md"), b"x").unwrap();
    let mut fe = open(&t);
    key(&mut fe, Mods::NONE, Key::Plus);
    assert_eq!(fe.dialog, Some(Dialog::SelectMask { mask: String::new(), select: true, dirs: false }));
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(selected(&fe), ["alpha.md", "alpha.txt", "beta.log", "readme.md"], "empty = *: every file, no directory");
    mask(&mut fe, Key::Minus, "*.md");
    assert_eq!(selected(&fe), ["alpha.txt", "beta.log"]);
    mask(&mut fe, Key::Minus, "*");
    assert!(selected(&fe).is_empty());
    mask(&mut fe, Key::Plus, "alpha.*");
    assert_eq!(selected(&fe), ["alpha.md", "alpha.txt"], "abc.* = abc with any extension");
    mask(&mut fe, Key::Plus, "*.log; readme.*");
    assert_eq!(selected(&fe), ["alpha.md", "alpha.txt", "beta.log", "readme.md"], "several masks, ; or space between them");
    // F2: directories too.
    key(&mut fe, Mods::NONE, Key::Minus);
    key(&mut fe, Mods::NONE, Key::F(2));
    assert!(matches!(fe.dialog, Some(Dialog::SelectMask { dirs: true, select: false, .. })));
    key(&mut fe, Mods::NONE, Key::Escape);
    assert_eq!(selected(&fe).len(), 4, "Esc changes nothing");
    key(&mut fe, Mods::NONE, Key::Plus);
    key(&mut fe, Mods::NONE, Key::F(2));
    key(&mut fe, Mods::NONE, Key::Enter);
    assert!(selected(&fe).contains(&"sub".to_owned()), "{:?}", selected(&fe));
    assert!(!selected(&fe).contains(&"..".to_owned()), "never the parent row");
    // Ctrl+A still selects everything.
    key(&mut fe, Mods::CTRL, Key::Char('a'));
    assert_eq!(selected(&fe).len(), 5);
}

#[test]
fn selection_mask_in_the_engine() {
    let t = TempDir::new("fix-mask-engine");
    fixture(t.path());
    let mut fe = open(&t);
    let v = fe.cmd("selection.mask", json!({"mask": "*.txt;*.log", "select": true})).unwrap();
    assert_eq!(v["matched"], 2);
    assert_eq!(selected(&fe), ["alpha.txt", "beta.log"]);
    fe.cmd("selection.mask", json!({"mask": "beta.*", "select": false})).unwrap();
    assert_eq!(selected(&fe), ["alpha.txt"]);
    assert!(fe.cmd("selection.mask", json!({"mask": "x", "select": "yes"})).is_err());
}

/// D-46: back from a directory far down the list, the view scrolls to the directory the cursor
/// lands on once the listing is there (it waited for the next key before).
#[test]
fn back_from_a_directory_scrolls_to_it_when_the_listing_arrives() {
    let t = TempDir::new("fix-scroll");
    fixture(t.path());
    for i in 0..200 {
        std::fs::create_dir_all(t.path().join(format!("a/d{i:03}"))).unwrap();
    }
    let mut fe = open(&t);
    fe.cmd("cursor.set", json!({"name": "d199"})).unwrap();
    key(&mut fe, Mods::NONE, Key::Enter);
    fe.handle_input(&mut ScriptInput::key(Mods::NONE, Key::Backspace));
    // A frontend draws a frame (and clears the request) before the parent's listing arrives.
    fe.scroll_to_cursor = false;
    settle(&mut fe);
    assert_eq!(fe.tab(0).cursor.as_ref().map(|c| c.display_lossy()).as_deref(), Some("d199"));
    assert!(fe.scroll_to_cursor, "the arriving listing asks the frontend to scroll to the cursor");
}
