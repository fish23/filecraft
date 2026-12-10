//! Review finding B1 (2026-12-10): a FIFO that looks like an archive (or is read as a file) must
//! be refused at once instead of blocking the caller forever.
#![cfg(target_os = "linux")]

use std::time::Duration;

use filecraft_model::{ErrorCode, Location, RawPath};
use filecraft_platform::path_to_raw;
use filecraft_testkit::{TempDir, within};
use filecraft_vfs::Vfs;

const LIMIT: Duration = Duration::from_secs(5);

#[test]
fn a_fifo_named_like_an_archive_is_refused_at_once() {
    let t = TempDir::new("vfs-fifo-zip");
    let p = t.fifo("p.zip");
    let loc = Location::Archive { container: Box::new(Location::Local(path_to_raw(&p))), entry: RawPath::from_bytes(b"/".to_vec()) };
    let code = within(LIMIT, "listing a FIFO as a ZIP", move || Vfs::unrestricted().list(&loc).map(drop).unwrap_err().code);
    assert_eq!(code, ErrorCode::InvalidParams);
}

#[test]
fn reading_a_fifo_is_refused_at_once() {
    let t = TempDir::new("vfs-fifo-read");
    let p = t.fifo("pipe");
    let loc = Location::Local(path_to_raw(&p));
    let code = within(LIMIT, "reading a FIFO", move || {
        Vfs::unrestricted().with_reader(&loc, u64::MAX, &mut |_r| Ok(())).map(drop).unwrap_err().code
    });
    assert_eq!(code, ErrorCode::InvalidParams);
}
