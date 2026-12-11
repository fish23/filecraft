//! SB-T10 (FC-SB-10): a file far larger than any buffer goes into the sandbox, back out of it and
//! into the base as a stream — the memory of the process does not grow with the file. The only
//! test in this binary, so the peak memory it measures is its own.
#![cfg(target_os = "linux")]

mod common;

use std::io::Read;

use common::{TrashEnv, fixture, raw, v};
use filecraft_sandbox::{CreateOptions, WriteOptions};

const SIZE: u64 = 384 << 20;

/// `len` bytes of a position-dependent pattern, generated as they are read.
struct Pattern {
    pos: u64,
    len: u64,
}

fn byte_at(i: u64) -> u8 {
    (i.wrapping_mul(2_654_435_761) >> 13) as u8
}

impl Read for Pattern {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = usize::try_from((self.len - self.pos).min(buf.len() as u64)).unwrap();
        for (k, b) in buf[..n].iter_mut().enumerate() {
            *b = byte_at(self.pos + k as u64);
        }
        self.pos += n as u64;
        Ok(n)
    }
}

/// Reads `r` to the end and checks every byte against the pattern; returns the length.
fn check(mut r: impl Read) -> u64 {
    let mut buf = vec![0u8; 1 << 20];
    let mut pos = 0u64;
    loop {
        let n = r.read(&mut buf).unwrap();
        if n == 0 {
            return pos;
        }
        for (k, b) in buf[..n].iter().enumerate() {
            assert_eq!(*b, byte_at(pos + k as u64), "byte {}", pos + k as u64);
        }
        pos += n as u64;
    }
}

/// The peak resident memory of this process (`VmHWM`), in bytes.
fn peak() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = s.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse::<u64>().unwrap() * 1024
}

#[test]
fn a_large_file_streams_in_out_and_through_the_commit() {
    let fx = fixture("sbl-large");
    let start = peak();
    let mut sb = fx.store.create(&raw(&fx.base), &CreateOptions { quota: 1 << 30, label: None }).unwrap();
    sb.create_dir(&v("big")).unwrap();
    sb.write_file(&v("big/huge.bin"), &mut Pattern { pos: 0, len: SIZE }, &WriteOptions::default()).unwrap();
    assert_eq!(sb.stat(&v("big/huge.bin")).unwrap().size.known(), Some(SIZE));
    assert_eq!(check(sb.open_read(&v("big/huge.bin")).unwrap()), SIZE);
    // Renaming it is metadata only; the commit writes it into the base once.
    sb.rename(&v("big/huge.bin"), &v("huge.bin")).unwrap();
    let (id, g) = (sb.id(), sb.generation());
    sb.close().unwrap();
    let mut review = fx.store.review(id).unwrap();
    review.commit(g, &mut TrashEnv::new(&fx)).unwrap();
    drop(review);
    assert_eq!(check(std::fs::File::open(fx.base.join("huge.bin")).unwrap()), SIZE);
    let grown = peak().saturating_sub(start);
    assert!(grown < 64 << 20, "memory grew by {} MiB for a {} MiB file", grown >> 20, SIZE >> 20);
}
