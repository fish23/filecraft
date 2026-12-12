//! FC.10 step 3 in the shared frontend: the Thumbnails mode, pictures decoded in the background
//! and Quick View (FC-VIEW-01/04, FC-VWR-01, FC-SBCR-05).
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Action, Frontend, Key, Mods, Picture, PreviewContent, ScriptInput, ViewMode};
use filecraft_model::{Entry, RawPath};
use filecraft_sandbox::{CreateOptions, DiskReserve, Store, VPath, WriteOptions};
use filecraft_testkit::TempDir;

const PNG: &[u8] = include_bytes!("../../thumbs/tests/data/rgb.png");

fn fixture() -> TempDir {
    let t = TempDir::new("previews");
    t.file("a/broken.png", b"\x89PNG\r\n\x1a\nnot really");
    t.file("a/notes.txt", b"first line\nsecond line\n");
    t.file("a/photo.png", PNG);
    t.dir("a/sub");
    t.file("b/other.txt", b"the other side\n");
    t
}

fn open(t: &TempDir) -> Frontend {
    let ctx = Context::desktop().synchronous().with_config_dir(t.path().join("config")).with_state_dir(t.path().join("state"));
    let mut fe = Frontend::new(Engine::new(ctx));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    settle(&mut fe);
    fe
}

fn settle(fe: &mut Frontend) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        fe.pump();
        fe.tick();
        if !fe.busy() {
            break;
        }
        assert!(Instant::now() < deadline, "did not settle");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn key(fe: &mut Frontend, m: Mods, k: Key) {
    fe.handle_input(&mut ScriptInput::key(m, k));
    settle(fe);
}

fn name(n: &str) -> RawPath {
    RawPath::from_bytes(n.as_bytes().to_vec())
}

fn to(fe: &mut Frontend, side: usize, n: &str) {
    fe.set_cursor(side, &name(n));
    settle(fe);
}

fn under_cursor(fe: &Frontend) -> String {
    fe.cursor_entry().map(|e| e.name.display_lossy()).unwrap_or_default()
}

fn entry(fe: &Frontend, side: usize, n: &str) -> Entry {
    fe.tab(side).view().into_iter().find(|e| e.name.display_lossy() == n).unwrap()
}

/// Asks for the picture as a frame does, until the worker is done with it.
fn picture(fe: &mut Frontend, e: &Entry) -> Picture {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let p = fe.picture(0, e, 128);
        fe.flush_pictures();
        if p != Picture::Pending {
            return p;
        }
        assert!(Instant::now() < deadline, "picture never arrived");
        settle(fe);
    }
}

#[test]
fn thumbnails_mode_moves_in_a_grid() {
    let t = fixture();
    let mut fe = open(&t);
    key(&mut fe, Mods::CTRL_SHIFT, Key::F(1));
    assert_eq!(fe.view_mode[0], ViewMode::Thumbnails);
    assert_eq!(fe.tab(0).mode, ViewMode::Thumbnails);
    // Rows: `..`, sub, broken.png, notes.txt, photo.png in a grid three wide.
    fe.grid_columns = [3, 1];
    to(&mut fe, 0, "sub");
    key(&mut fe, Mods::NONE, Key::Down);
    assert_eq!(under_cursor(&fe), "photo.png");
    key(&mut fe, Mods::NONE, Key::Left);
    assert_eq!(under_cursor(&fe), "notes.txt");
    key(&mut fe, Mods::NONE, Key::Up);
    assert_eq!(under_cursor(&fe), "..");
    key(&mut fe, Mods::NONE, Key::Right);
    assert_eq!(under_cursor(&fe), "sub");
    // Back in a list, Up and Down move by one and Left and Right do not move.
    key(&mut fe, Mods::CTRL, Key::F(2));
    key(&mut fe, Mods::NONE, Key::Down);
    assert_eq!(under_cursor(&fe), "broken.png");
    key(&mut fe, Mods::NONE, Key::Right);
    assert_eq!(under_cursor(&fe), "broken.png");
}

#[test]
fn pictures_are_decoded_off_the_ui_thread_and_kept() {
    let t = fixture();
    let mut fe = open(&t);
    let photo = entry(&fe, 0, "photo.png");
    assert_eq!(fe.picture(0, &photo, 128), Picture::Pending);
    fe.flush_pictures();
    let Picture::Ready(thumb) = picture(&mut fe, &photo) else { panic!("no picture") };
    assert_eq!((thumb.width, thumb.height), (128, 95));
    assert_eq!(fe.picture_bytes(), 128 * 95 * 4);
    let notes = entry(&fe, 0, "notes.txt");
    assert_eq!(picture(&mut fe, &notes), Picture::None);
    let broken = entry(&fe, 0, "broken.png");
    assert_eq!(picture(&mut fe, &broken), Picture::None, "a damaged file keeps its icon");
    // A changed file is decoded again.
    t.file("a/photo.png", include_bytes!("../../thumbs/tests/data/large.jpg"));
    fe.act(Action::Refresh);
    settle(&mut fe);
    let photo = entry(&fe, 0, "photo.png");
    let Picture::Ready(thumb) = picture(&mut fe, &photo) else { panic!("no picture") };
    assert_eq!((thumb.width, thumb.height), (128, 96));
}

#[test]
fn no_pictures_when_previews_are_off() {
    let t = fixture();
    let mut fe = open(&t);
    fe.previews = false;
    let photo = entry(&fe, 0, "photo.png");
    assert_eq!(fe.picture(0, &photo, 128), Picture::None);
    fe.flush_pictures();
    assert!(!fe.busy());
    assert_eq!(fe.picture_bytes(), 0);
}

fn rows(fe: &Frontend) -> Vec<String> {
    match fe.preview().map(|p| &p.content) {
        Some(PreviewContent::Text(v)) => v.rows(5),
        _ => panic!("no text preview"),
    }
}

#[test]
fn quick_view_previews_the_cursor_entry_on_the_other_panel() {
    let t = fixture();
    let mut fe = open(&t);
    assert_eq!(fe.quick_view_side(), None);
    to(&mut fe, 0, "notes.txt");
    key(&mut fe, Mods::CTRL, Key::Char('q'));
    assert_eq!(fe.quick_view_side(), Some(1));
    assert_eq!(fe.preview().map(|p| p.title.as_str()), Some("notes.txt"));
    assert!(fe.preview().unwrap().info.contains("23 B"), "{}", fe.preview().unwrap().info);
    assert_eq!(rows(&fe), ["first line", "second line"]);
    // It follows the cursor.
    to(&mut fe, 0, "photo.png");
    assert!(matches!(fe.preview().map(|p| &p.content), Some(PreviewContent::Picture(e)) if e.name == name("photo.png")));
    to(&mut fe, 0, "sub");
    assert!(matches!(fe.preview().map(|p| &p.content), Some(PreviewContent::Directory)));
    to(&mut fe, 0, "..");
    assert!(fe.preview().is_none());
    // And the active panel: Tab, then swap.
    to(&mut fe, 1, "other.txt");
    key(&mut fe, Mods::NONE, Key::Tab);
    assert_eq!(fe.quick_view_side(), Some(0));
    assert_eq!(rows(&fe), ["the other side"]);
    key(&mut fe, Mods::CTRL, Key::Char('u'));
    assert_eq!(fe.quick_view_side(), Some(1 - fe.active()));
    assert_eq!(fe.preview().map(|p| p.title.clone()), Some(under_cursor(&fe)).filter(|n| n != ".."));
    // The list modes and the preview panel's own tab are left as they were.
    assert_eq!(fe.view_mode, [ViewMode::Full; 2]);
    key(&mut fe, Mods::CTRL, Key::Char('q'));
    assert_eq!(fe.quick_view_side(), None);
    assert!(fe.preview().is_none());
}

/// FC-SBCR-05: in a review the preview shows the original and the sandbox's version, through
/// the internal viewer only.
#[test]
fn quick_view_in_a_review_shows_both_versions() {
    let t = TempDir::new("previews-review");
    t.file("base/a.txt", b"alpha");
    let store_dir = t.path().join("state");
    let store = Store::open(&store_dir).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 });
    let base = RawPath::from_bytes(t.path().join("base").into_os_string().into_encoded_bytes());
    let mut sb = store.create(&base, &CreateOptions { quota: 256 << 20, label: None }).unwrap();
    let opts = WriteOptions { replace: true, ..WriteOptions::default() };
    sb.write_file(&VPath::parse(b"a.txt").unwrap(), &mut &b"alpha changed"[..], &opts).unwrap();
    let id = sb.id().as_hex();
    sb.close().unwrap();
    let ctx = Context::desktop().synchronous().with_sandbox_store(store_dir).with_trash_dir(t.path().join("trash"));
    let mut fe = Frontend::new(Engine::new(ctx));
    fe.open_review(&id);
    settle(&mut fe);
    assert!(fe.review().is_some(), "{:?}", fe.status);
    to(&mut fe, 0, "a.txt");
    to(&mut fe, 1, "a.txt");
    fe.focus(0);
    fe.act(Action::QuickView);
    settle(&mut fe);
    assert_eq!(rows(&fe), ["alpha"]);
    key(&mut fe, Mods::NONE, Key::Tab);
    assert_eq!(rows(&fe), ["alpha changed"]);
}
