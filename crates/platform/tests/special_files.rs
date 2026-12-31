//! Review finding B1 / proposal P5 (2026-12-10): opening something that is not a regular file
//! never blocks. A FIFO opened for reading waits for a writer; opening a device can have side
//! effects. Every open of "file content" must refuse such entries at once (ADDON §4: devices,
//! FIFOs and sockets are not opened as ordinary content).
#![cfg(unix)]
#![cfg(target_os = "linux")]

use std::time::Duration;

use filecraft_model::{ErrorCode, RawPath};
use filecraft_platform::{DirHandle, open_file_nofollow, path_to_raw};
use filecraft_testkit::{TempDir, within};

const LIMIT: Duration = Duration::from_secs(5);

#[test]
fn a_fifo_is_refused_at_once_beneath_a_handle() {
    let t = TempDir::new("special-handle");
    t.fifo("d/pipe");
    let dir = path_to_raw(&t.path().join("d"));
    let code = within(LIMIT, "DirHandle::open_file on a FIFO", move || {
        DirHandle::open(&dir).unwrap().open_file(&RawPath::from_bytes(b"pipe".to_vec())).map(drop).unwrap_err().code
    });
    assert_eq!(code, ErrorCode::InvalidParams);
}

#[test]
fn a_fifo_is_refused_at_once_by_path() {
    let t = TempDir::new("special-path");
    let p = t.fifo("pipe");
    let code = within(LIMIT, "open_file_nofollow on a FIFO", move || open_file_nofollow(&p).map(drop).unwrap_err().code);
    assert_eq!(code, ErrorCode::InvalidParams);
}

#[test]
fn a_regular_file_still_opens_and_reads_normally() {
    use std::io::Read;
    let t = TempDir::new("special-regular");
    let p = t.file("f.txt", b"content");
    let (mut f, stamp) = open_file_nofollow(&p).unwrap();
    let mut s = String::new();
    f.read_to_string(&mut s).unwrap();
    assert_eq!((s.as_str(), stamp.size), ("content", 7));
    // A blocking read after the non-blocking open: the handle behaves like an ordinary file.
    let dir = DirHandle::open(&path_to_raw(t.path())).unwrap();
    let mut f = dir.open_file(&RawPath::from_bytes(b"f.txt".to_vec())).unwrap();
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).unwrap();
    assert_eq!(buf, b"content");
}
