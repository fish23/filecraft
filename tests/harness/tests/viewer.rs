//! FC.07 viewer (FC-VWR-01, D-34 b) in the shared frontend: a window of the file, never all of
//! it; text rows with bounded long lines, hex for binary files (F4 switches), offsets, invalid
//! UTF-8 shown with replacement characters, archive entries, closing while it still loads.

use std::io::{Seek, SeekFrom, Write};
use std::time::{Duration, Instant};

use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Frontend, Key, Mods, ScriptInput};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::settle;

fn frontend(t: &TempDir) -> Frontend {
    let mut fe = Frontend::new(Engine::new(Context::desktop().with_spool_dir(t.path().join("spool"))));
    t.dir("spool");
    fe.open(&t.path().join("a"), &t.path().join("a"));
    settle(&mut fe);
    fe
}

fn key(fe: &mut Frontend, k: Key) {
    fe.handle_input(&mut ScriptInput::key(Mods::NONE, k));
    fe.tick();
    settle(fe);
    fe.wait_viewer(Duration::from_secs(10));
}

/// Cursor to `name`, F3, page of `page` rows.
fn view(fe: &mut Frontend, name: &str, page: usize) {
    fe.handle_input(&mut ScriptInput::text(name));
    key(fe, Key::Escape);
    key(fe, Key::F(3));
    fe.viewer.as_mut().expect("viewer open").set_page(page);
}

fn rows(fe: &Frontend, n: usize) -> Vec<String> {
    fe.viewer.as_ref().expect("viewer open").rows(n)
}

#[test]
fn text_rows_scroll_by_line_page_and_to_the_ends() {
    let t = TempDir::new("viewer-text");
    let body: String = (0..100).map(|i| format!("line {i:03}\n")).collect();
    t.file("a/lines.txt", body.as_bytes());
    let mut fe = frontend(&t);
    view(&mut fe, "lines", 10);
    assert!(!fe.viewer.as_ref().unwrap().hex());
    assert_eq!(rows(&fe, 3), ["line 000", "line 001", "line 002"]);
    key(&mut fe, Key::Down);
    assert_eq!(rows(&fe, 1), ["line 001"]);
    key(&mut fe, Key::PageDown);
    assert_eq!(rows(&fe, 1), ["line 011"], "PgDn moves a page (10 rows)");
    key(&mut fe, Key::PageUp);
    key(&mut fe, Key::Up);
    assert_eq!(rows(&fe, 1), ["line 000"]);
    key(&mut fe, Key::End);
    let last = rows(&fe, 10);
    assert_eq!(last.first().map(String::as_str), Some("line 090"), "End shows the last page: {last:?}");
    assert_eq!(last.last().map(String::as_str), Some("line 099"));
    key(&mut fe, Key::Home);
    assert_eq!(fe.viewer.as_ref().unwrap().top(), 0);
    fe.viewer_scroll(3);
    assert_eq!(rows(&fe, 1), ["line 003"], "the wheel scrolls by rows");
    key(&mut fe, Key::Escape);
    assert!(fe.viewer.is_none());
}

#[test]
fn a_binary_file_opens_in_hex_and_f4_switches() {
    let t = TempDir::new("viewer-hex");
    let bytes: Vec<u8> = (0..=255u8).collect();
    t.file("a/blob.bin", &bytes);
    let mut fe = frontend(&t);
    view(&mut fe, "blob", 10);
    assert!(fe.viewer.as_ref().unwrap().hex(), "D-34 b: binary data opens as hex");
    let r = rows(&fe, 2);
    assert!(r[0].starts_with("00000000  00 01 02 03 04 05 06 07  08 09 0a 0b 0c 0d 0e 0f"), "{r:?}");
    assert!(r[1].starts_with("00000010  10 11"), "offsets every 16 bytes: {r:?}");
    assert!(r[0].ends_with('|'), "ASCII column: {r:?}");
    key(&mut fe, Key::Down);
    assert!(rows(&fe, 1)[0].starts_with("00000010"));
    key(&mut fe, Key::F(4));
    assert!(!fe.viewer.as_ref().unwrap().hex(), "F4: text");
    key(&mut fe, Key::F(4));
    assert!(fe.viewer.as_ref().unwrap().hex(), "F4: hex again");
}

#[test]
fn invalid_utf8_in_text_shows_replacement_characters() {
    let t = TempDir::new("viewer-utf8");
    t.file("a/mixed.txt", b"abc\xff\xfedef\nplain second line\n");
    let mut fe = frontend(&t);
    view(&mut fe, "mixed", 10);
    assert!(!fe.viewer.as_ref().unwrap().hex(), "mostly text stays text");
    let r = rows(&fe, 2);
    assert!(r[0].starts_with("abc") && r[0].contains('\u{fffd}') && r[0].ends_with("def"), "{r:?}");
    assert_eq!(r[1], "plain second line");
}

#[test]
fn a_very_long_line_is_shown_in_bounded_rows() {
    let t = TempDir::new("viewer-long");
    t.file("a/one-line.txt", &vec![b'x'; 100_000]);
    let mut fe = frontend(&t);
    view(&mut fe, "one", 10);
    let r = rows(&fe, 3);
    assert_eq!(r.len(), 3, "one 100 KB line is several rows");
    assert!(r.iter().all(|l| l.len() <= 2048), "rows are bounded");
    key(&mut fe, Key::Down);
    assert_eq!(fe.viewer.as_ref().unwrap().top(), 2048);
}

#[test]
fn a_file_larger_than_memory_is_read_by_windows() {
    let t = TempDir::new("viewer-huge");
    // Text at the start (16 KiB), so the viewer decides for text; then sparse zeros.
    let mut head = b"first line\n".to_vec();
    while head.len() < 16 << 10 {
        head.extend_from_slice(b"filler text line\n");
    }
    let p = t.file("a/huge.log", &head);
    {
        // 8 GiB, sparse: no disk space, but reading all of it would take long and need the RAM.
        let mut f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
        let size: u64 = 8 << 30;
        f.set_len(size).unwrap();
        f.seek(SeekFrom::Start(size - 20)).unwrap();
        f.write_all(b"\nTHE END OF IT ALL\n").unwrap();
    }
    let mut fe = frontend(&t);
    let started = Instant::now();
    view(&mut fe, "huge", 10);
    assert_eq!(rows(&fe, 1), ["first line"]);
    key(&mut fe, Key::End);
    let r = rows(&fe, 10);
    assert!(r.iter().any(|l| l == "THE END OF IT ALL"), "End reaches the last line: {r:?}");
    assert!(started.elapsed() < Duration::from_secs(5), "by seeking, not by reading 8 GiB: {:?}", started.elapsed());
    assert!(fe.viewer.as_ref().unwrap().window_len() <= 512 << 10, "bounded memory: {} bytes", fe.viewer.as_ref().unwrap().window_len());
    // Closing while a window still loads is fine.
    key(&mut fe, Key::Home);
    fe.handle_input(&mut ScriptInput::key(Mods::NONE, Key::End));
    fe.handle_input(&mut ScriptInput::key(Mods::NONE, Key::Escape));
    assert!(fe.viewer.is_none());
}

#[test]
fn an_archive_entry_is_viewed_too() {
    let t = TempDir::new("viewer-zip");
    let mut w = fc_zip::Writer::new();
    w.add("inside.txt", b"zipped line one\nzipped line two\n", fc_zip::Compression::Deflated).unwrap();
    t.file("a/z.zip", &w.finish().unwrap());
    let mut fe = frontend(&t);
    fe.handle_input(&mut ScriptInput::text("z.z"));
    key(&mut fe, Key::Escape);
    key(&mut fe, Key::Enter);
    view(&mut fe, "ins", 10);
    assert_eq!(rows(&fe, 2), ["zipped line one", "zipped line two"]);
    key(&mut fe, Key::Down);
    assert_eq!(rows(&fe, 1), ["zipped line two"]);
}
