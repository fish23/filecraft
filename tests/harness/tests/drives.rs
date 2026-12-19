//! D-44 (user 2026-12-15), GUI and TUI through the shared frontend: F7 puts the cursor on the new
//! directory; virtual drives C: to Z: are bookmarks with a letter (assigned in the bookmark list,
//! Ctrl+D then F2 and the letter); Alt+F1 / Alt+F2 list them for the left / right panel.

use filecraft_engine::Engine;
use filecraft_frontend::{Dialog, Frontend, Key, Mods, ScriptInput};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::{context, fixture, settle};
use serde_json::{Value, json};

fn open(t: &TempDir) -> Frontend {
    let ctx = context(t.path()).with_config_dir(t.path().join("config"));
    let mut fe = Frontend::new(Engine::new(ctx));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    settle(&mut fe);
    fe
}

fn key(fe: &mut Frontend, m: Mods, k: Key) {
    fe.handle_input(&mut ScriptInput::key(m, k));
    settle(fe);
}

fn here(fe: &Frontend, side: usize) -> String {
    fe.tab(side).location.as_ref().map(|l| fe.engine().display_location(l)).unwrap_or_default()
}

fn loc(p: &std::path::Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

#[test]
fn f7_puts_the_cursor_on_the_new_directory() {
    let t = TempDir::new("drv-mkdir");
    fixture(t.path());
    let mut fe = open(&t);
    key(&mut fe, Mods::NONE, Key::F(7));
    fe.dialog.as_mut().and_then(Dialog::field_mut).unwrap().push_str("zz new");
    key(&mut fe, Mods::NONE, Key::Enter);
    assert!(t.path().join("a/zz new").is_dir());
    assert_eq!(fe.tab(0).cursor.as_ref().map(|c| c.display_lossy()).as_deref(), Some("zz new"));
    assert!(fe.tab(0).selection.is_empty(), "the cursor, not a selection");
}

#[test]
fn bookmarks_take_a_drive_letter_c_to_z_one_bookmark_per_letter() {
    let t = TempDir::new("drv-engine");
    fixture(t.path());
    let mut fe = open(&t);
    let a = fe.cmd("bookmark.add", json!({"label": "Alpha", "location": loc(&t.path().join("a")), "drive": "d"})).unwrap()["id"].clone();
    let b = fe.cmd("bookmark.add", json!({"label": "Beta", "location": loc(&t.path().join("b"))})).unwrap()["id"].clone();
    let list = fe.cmd("bookmark.list", json!({})).unwrap();
    assert_eq!(list["bookmarks"][0]["drive"], "D", "upper case");
    assert!(list["bookmarks"][1]["drive"].is_null());
    // Taking a letter another bookmark holds moves it.
    fe.cmd("bookmark.edit", json!({"id": b, "drive": "D"})).unwrap();
    let list = fe.cmd("bookmark.list", json!({})).unwrap();
    assert!(list["bookmarks"][0]["drive"].is_null() && list["bookmarks"][1]["drive"] == "D", "{list}");
    fe.cmd("bookmark.edit", json!({"id": b, "drive": null})).unwrap();
    assert!(fe.cmd("bookmark.list", json!({})).unwrap()["bookmarks"][1]["drive"].is_null(), "null clears it");
    for bad in ["A", "B", "CD", "1", ""] {
        assert!(fe.cmd("bookmark.edit", json!({"id": a, "drive": bad})).is_err(), "{bad} is no drive");
    }
}

#[test]
fn alt_f1_and_alt_f2_open_a_drive_in_the_left_or_right_panel() {
    let t = TempDir::new("drv-keys");
    fixture(t.path());
    let mut fe = open(&t);
    fe.cmd("bookmark.add", json!({"label": "Sub", "location": loc(&t.path().join("a/sub")), "drive": "S"})).unwrap();
    fe.cmd("bookmark.add", json!({"label": "Bee", "location": loc(&t.path().join("b")), "drive": "e"})).unwrap();
    fe.cmd("bookmark.add", json!({"label": "No letter", "location": loc(t.path())})).unwrap();
    key(&mut fe, Mods::ALT, Key::F(2));
    assert_eq!(fe.dialog, Some(Dialog::Drives { side: 1, cursor: 0 }));
    let rows: Vec<String> = fe.drive_rows().iter().map(|b| format!("{}: {}", b["drive"].as_str().unwrap(), b["label"].as_str().unwrap())).collect();
    assert_eq!(rows, ["E: Bee", "S: Sub"], "by letter, only bookmarks with one");
    key(&mut fe, Mods::NONE, Key::Char('s'));
    assert_eq!(fe.dialog, None);
    assert_eq!(here(&fe, 1), t.path().join("a/sub").display().to_string(), "the letter opens the drive in the right panel");
    assert_eq!(here(&fe, 0), t.path().join("a").display().to_string(), "the left one stays");
    key(&mut fe, Mods::ALT, Key::F(1));
    assert_eq!(fe.dialog, Some(Dialog::Drives { side: 0, cursor: 0 }));
    key(&mut fe, Mods::NONE, Key::Down);
    key(&mut fe, Mods::NONE, Key::Up);
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(here(&fe, 0), t.path().join("b").display().to_string(), "Enter opens the row under the cursor (E:)");
    key(&mut fe, Mods::ALT, Key::F(1));
    key(&mut fe, Mods::NONE, Key::Char('x'));
    assert!(matches!(fe.dialog, Some(Dialog::Drives { .. })), "a free letter does nothing");
    key(&mut fe, Mods::NONE, Key::Escape);
    assert_eq!(fe.dialog, None);
}

#[test]
fn a_letter_is_assigned_in_the_bookmark_list_with_f2() {
    let t = TempDir::new("drv-assign");
    fixture(t.path());
    let mut fe = open(&t);
    fe.cmd("bookmark.add", json!({"label": "Home of a", "location": loc(&t.path().join("a"))})).unwrap();
    key(&mut fe, Mods::CTRL, Key::Char('d'));
    key(&mut fe, Mods::NONE, Key::F(2));
    assert!(fe.hotlist.assign, "F2 asks for the letter");
    key(&mut fe, Mods::NONE, Key::Char('k'));
    assert!(!fe.hotlist.assign);
    assert_eq!(fe.cmd("bookmark.list", json!({})).unwrap()["bookmarks"][0]["drive"], "K");
    key(&mut fe, Mods::NONE, Key::F(2));
    key(&mut fe, Mods::NONE, Key::Delete);
    assert!(fe.cmd("bookmark.list", json!({})).unwrap()["bookmarks"][0]["drive"].is_null(), "Delete takes the letter away");
    key(&mut fe, Mods::NONE, Key::F(2));
    key(&mut fe, Mods::NONE, Key::Escape);
    assert!(!fe.hotlist.assign && fe.dialog == Some(Dialog::Hotlist), "Esc leaves the letter as it was");
    key(&mut fe, Mods::NONE, Key::Escape);
    key(&mut fe, Mods::ALT, Key::F(1));
    assert!(fe.drive_rows().is_empty());
    // FC-UX-02: the mounted disks are there without any letter; Enter goes to one.
    let rows = fe.place_rows();
    assert!(rows.iter().any(|r| r["location"]["path"] == "/" && r["total"].as_u64().is_some_and(|n| n > 0)), "{rows:?}");
    let root = rows.iter().position(|r| r["location"]["path"] == "/").unwrap();
    assert!(fe.place_text(&rows[root]).1.contains(" free of "));
    for _ in 0..root {
        key(&mut fe, Mods::NONE, Key::Down);
    }
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(here(&fe, 0), "/");
    assert!(fe.space_label(0).is_some_and(|s| s.contains(" free of ")), "the status line knows the space");
}
