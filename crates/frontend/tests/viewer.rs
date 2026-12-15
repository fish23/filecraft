//! G.0R step 3a2 (user 2026-12-15): the text viewer fills the FileCraft window (GUI and TUI),
//! scrolls in X and Y, F2 wraps long lines, F4 switches to hex (binary files open in hex).

use std::sync::Arc;
use std::time::Duration;

use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Frontend, Key, Mods, ScriptInput, Viewer};
use filecraft_testkit::TempDir;

fn viewer(bytes: &'static [u8]) -> Viewer {
    let reader: filecraft_engine::WindowReader = Arc::new(move |start, len| {
        let s = (start as usize).min(bytes.len());
        let e = (s + len as usize).min(bytes.len());
        Ok((bytes[s..e].to_vec(), e == bytes.len()))
    });
    let mut v = Viewer::new("t".into(), Some(bytes.len() as u64), reader);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while v.loading() && std::time::Instant::now() < deadline {
        v.poll();
        std::thread::sleep(Duration::from_millis(2));
    }
    v.set_page(3);
    v.set_width(10);
    v
}

const TEXT: &[u8] = b"0123456789abcdefghijKLMNO\nshort\nlast line\n";

#[test]
fn without_wrap_rows_are_cut_to_the_width_and_scroll_sideways() {
    let mut v = viewer(TEXT);
    assert!(!v.wrap(), "wrap is off by default");
    assert_eq!(v.rows(3), ["0123456789", "short", "last line"]);
    v.scroll_x(8);
    assert_eq!(v.left(), 8);
    assert_eq!(v.rows(3), ["89abcdefgh", "", "e"]);
    v.scroll_x(100);
    assert_eq!(v.left(), 15, "no further than the longest row shown needs (25 - 10)");
    assert_eq!(v.rows(1), ["fghijKLMNO"]);
    v.scroll_x(-100);
    assert_eq!(v.left(), 0);
}

#[test]
fn f2_wrap_splits_long_lines_and_scrolls_by_screen_rows() {
    let mut v = viewer(TEXT);
    v.scroll_x(5);
    v.toggle_wrap();
    assert!(v.wrap());
    assert_eq!(v.left(), 0, "wrapped text has no sideways scroll");
    assert_eq!(v.rows(5), ["0123456789", "abcdefghij", "KLMNO", "short", "last line"]);
    v.down(1);
    assert_eq!(v.rows(2), ["abcdefghij", "KLMNO"], "down moves one screen row, inside the long line");
    v.down(2);
    assert_eq!(v.rows(1), ["short"]);
    v.up(1);
    assert_eq!(v.rows(1), ["KLMNO"], "up goes back to the last piece of the line before");
    v.scroll_x(4);
    assert_eq!(v.left(), 0);
    v.toggle_wrap();
    assert_eq!(v.rows(1), ["0123456789"], "back to whole lines, from the line that held the top row");
}

#[test]
fn hex_ignores_wrap_and_sideways_scroll() {
    let mut v = viewer(b"\x00\x01binary\xff");
    assert!(v.hex(), "a NUL opens in hex");
    v.scroll_x(8);
    v.toggle_wrap();
    assert_eq!(v.left(), 0);
    assert_eq!(v.rows(1)[0], "00000000  00 01 62 69 6e 61 72 79  ff                       |..binary.|");
}

#[test]
fn keys_f2_left_right_and_f4_in_the_shared_frontend() {
    let t = TempDir::new("fe-viewer");
    t.file("a/long.txt", TEXT);
    let mut fe = Frontend::new(Engine::new(Context::desktop().synchronous()));
    fe.open(&t.path().join("a"), &t.path().join("a"));
    fe.pump();
    fe.cmd("cursor.set", serde_json::json!({"name": "long.txt"})).unwrap();
    let mut key = |fe: &mut Frontend, k: Key| {
        fe.handle_input(&mut ScriptInput::key(Mods::NONE, k));
        fe.wait_viewer(Duration::from_secs(5));
    };
    key(&mut fe, Key::F(3));
    let v = fe.viewer.as_mut().expect("F3 opens the viewer");
    v.set_page(3);
    v.set_width(10);
    key(&mut fe, Key::Right);
    assert_eq!(fe.viewer.as_ref().unwrap().left(), 8, "Right scrolls 8 columns");
    key(&mut fe, Key::Left);
    assert_eq!(fe.viewer.as_ref().unwrap().left(), 0);
    key(&mut fe, Key::F(2));
    assert!(fe.viewer.as_ref().unwrap().wrap(), "F2 wraps");
    key(&mut fe, Key::F(4));
    assert!(fe.viewer.as_ref().unwrap().hex(), "F4 hex");
    key(&mut fe, Key::Escape);
    assert!(fe.viewer.is_none());
}
