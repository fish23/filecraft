//! After a delete the cursor stays where it was: on the entry above what is gone, else below,
//! and the panel shows it.

mod common;

use common::Term;
use filecraft_frontend::{Key, Mods};
use filecraft_testkit::TempDir;

const N: Mods = Mods::NONE;

fn cursor(t: &Term) -> String {
    t.tui.cursor_entry().map(|e| e.name.display_lossy()).unwrap_or_default()
}

fn go(t: &mut Term, name: &str) {
    t.key(N, Key::Home);
    for _ in 0..200 {
        if cursor(t) == name {
            return;
        }
        t.key(N, Key::Down);
    }
    panic!("{name} not listed");
}

/// Shift+F8 and Enter, then waits until `gone` has left the panel.
fn delete(t: &mut Term, gone: &str) {
    t.key(Mods::SHIFT, Key::F(8));
    t.key(N, Key::Enter);
    for _ in 0..500 {
        t.settle();
        if t.tui.tab(0).entries.iter().all(|e| e.name.display_lossy() != gone) {
            t.settle();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("{gone} was not deleted: {:?}", t.tui.status);
}

fn term() -> (Term, TempDir) {
    let dir = TempDir::new("tui-cursor-delete");
    std::fs::create_dir_all(dir.path().join("b")).expect("b");
    std::fs::create_dir_all(dir.path().join("a")).expect("a");
    for i in 0..80 {
        std::fs::write(dir.path().join(format!("a/f{i:02}")), b"x").expect("file");
    }
    (Term::new(dir.path()), dir)
}

#[test]
fn one_deleted_entry_leaves_the_cursor_above_it_and_on_screen() {
    let (mut t, _dir) = term();
    go(&mut t, "f60");
    delete(&mut t, "f60");
    assert_eq!(cursor(&t), "f59");
    assert!(t.shows("f59") && t.shows("f61"), "{}", t.screen().join("\n"));
}

#[test]
fn a_deleted_selection_leaves_the_cursor_above_it() {
    let (mut t, _dir) = term();
    go(&mut t, "f50");
    for _ in 0..5 {
        t.key(N, Key::Insert);
    }
    go(&mut t, "f52");
    delete(&mut t, "f54");
    assert_eq!(cursor(&t), "f49");
    assert!(t.shows("f49"), "{}", t.screen().join("\n"));
}

#[test]
fn with_nothing_above_the_cursor_takes_the_entry_below() {
    let (mut t, _dir) = term();
    go(&mut t, "f00");
    delete(&mut t, "f00");
    assert_eq!(cursor(&t), "f01");
}

#[test]
fn a_file_removed_by_another_program_does_not_throw_the_cursor_up() {
    let (mut t, dir) = term();
    go(&mut t, "f70");
    std::fs::remove_file(dir.path().join("a/f70")).expect("remove");
    t.key(Mods::CTRL, Key::Char('r'));
    t.settle();
    assert_eq!(cursor(&t), "f69");
}
