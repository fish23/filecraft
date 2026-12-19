//! D-42 c: F3 on a picture in the GUI opens the picture viewer (a terminal frontend keeps the
//! text/hex viewer): larger than the window = fit to the window, smaller = 100 %; animations play
//! with the delays of their frames and loop.

use std::time::Duration;

use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Frontend, Key, Mods, PictureView, ScriptInput};
use filecraft_testkit::TempDir;

const ANIM: &[u8] = include_bytes!("../../thumbs/tests/data/anim.gif");
const WEBP: &[u8] = include_bytes!("../../thumbs/tests/data/lossy.webp");

fn open(t: &TempDir, terminal: bool) -> Frontend {
    let mut fe = Frontend::new(Engine::new(Context::desktop().synchronous()));
    fe.terminal = terminal;
    fe.open(&t.path().join("a"), &t.path().join("a"));
    fe.pump();
    fe
}

fn f3_on(fe: &mut Frontend, name: &str) {
    fe.cmd("cursor.set", serde_json::json!({"name": name})).unwrap();
    fe.handle_input(&mut ScriptInput::key(Mods::NONE, Key::F(3)));
    fe.wait_picture(Duration::from_secs(5));
    fe.wait_viewer(Duration::from_secs(5));
}

fn fixture() -> TempDir {
    let t = TempDir::new("fe-picture");
    t.file("a/anim.gif", ANIM);
    t.file("a/photo.webp", WEBP);
    t
}

#[test]
fn f3_on_a_picture_in_the_gui_shows_it_and_an_animation_plays() {
    let t = fixture();
    let mut fe = open(&t, false);
    f3_on(&mut fe, "anim.gif");
    assert!(fe.viewer.is_none(), "not the text viewer");
    let p = fe.picture.as_mut().expect("the picture viewer");
    assert_eq!(p.error, None);
    assert_eq!(p.size(), Some((4, 2)));
    assert_eq!(p.frame(), 0);
    assert_eq!(p.delay_ms(), Some(100));
    assert!(!p.advance(99), "not yet");
    assert!(p.advance(1), "after 100 ms the next frame");
    assert_eq!(p.frame(), 1);
    p.advance(200);
    assert_eq!(p.frame(), 2);
    p.advance(300);
    assert_eq!(p.frame(), 0, "it loops");
    fe.handle_input(&mut ScriptInput::key(Mods::NONE, Key::Escape));
    assert!(fe.picture.is_none());
    f3_on(&mut fe, "photo.webp");
    let p = fe.picture.as_mut().expect("WebP too");
    assert_eq!((p.size(), p.delay_ms()), (Some((6, 4)), None), "a still picture does not advance");
    assert!(!p.advance(10_000));
}

#[test]
fn larger_pictures_fit_the_window_smaller_ones_show_at_100_percent() {
    assert_eq!(PictureView::scale_for((4000, 2000), (1000.0, 800.0)), 0.25);
    assert_eq!(PictureView::scale_for((1000, 4000), (1000.0, 800.0)), 0.2);
    assert_eq!(PictureView::scale_for((300, 200), (1000.0, 800.0)), 1.0, "never enlarged");
    assert_eq!(PictureView::scale_for((1000, 800), (1000.0, 800.0)), 1.0);
}

#[test]
fn a_terminal_frontend_shows_pictures_too_and_f4_their_bytes() {
    let t = fixture();
    let mut fe = open(&t, true);
    f3_on(&mut fe, "anim.gif");
    // FC-VIEW-01 (2026-12-19): the TUI draws pictures; before it had only the hex viewer.
    assert!(fe.picture.is_some() && fe.viewer.is_none());
    fe.handle_input(&mut filecraft_frontend::ScriptInput::key(filecraft_frontend::Mods::NONE, filecraft_frontend::Key::F(4)));
    fe.wait_viewer(std::time::Duration::from_secs(5));
    assert!(fe.picture.is_none());
    assert!(fe.viewer.as_ref().is_some_and(|v| v.hex()));
}

#[test]
fn a_damaged_picture_says_so() {
    let t = TempDir::new("fe-picture-bad");
    t.file("a/broken.png", b"\x89PNG\r\n\x1a\nnot really");
    let mut fe = open(&t, false);
    f3_on(&mut fe, "broken.png");
    let p = fe.picture.as_ref().expect("the picture viewer opens and shows the error");
    assert!(p.error.as_deref().is_some_and(|e| !e.is_empty()), "{:?}", p.error);
}
