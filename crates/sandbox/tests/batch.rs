//! FC.08 step 3b: renames of several entries as one change (Multi-Rename in a sandbox, a swap
//! without temporary names), and streamed writes (`file.write_begin` … `commit`, packing into
//! the sandbox) within the quota and invisible until committed.
#![cfg(target_os = "linux")]

mod common;

use std::io::{Seek, SeekFrom, Write};

use common::{create, digest, fixture, kind, ls, raw, read, sandbox_dir, v};
use filecraft_model::{EntryKind, ErrorCode};
use filecraft_sandbox::{CreateOptions, DiskReserve, MIN_QUOTA, Mode, Store, VPath, WriteOptions};

fn pairs(list: &[(&str, &str)]) -> Vec<(VPath, VPath)> {
    list.iter().map(|(a, b)| (v(a), v(b))).collect()
}

#[test]
fn a_swap_is_one_change_without_temporary_names() {
    let fx = fixture("sbb-swap");
    let before = digest(&fx.base);
    let mut sb = create(&fx);
    let g = sb.generation();
    sb.rename_batch(&pairs(&[("a.txt", "keep.txt"), ("keep.txt", "a.txt")])).unwrap();
    assert_eq!(sb.generation(), g + 1, "one journal record");
    assert_eq!(read(&sb, "a.txt"), b"keep");
    assert_eq!(read(&sb, "keep.txt"), b"alpha");
    let id = sb.id();
    sb.close().unwrap();
    let sb = fx.store.open_sandbox(id, Mode::Read).unwrap();
    assert_eq!(read(&sb, "a.txt"), b"keep", "replayed from the journal");
    assert_eq!(read(&sb, "keep.txt"), b"alpha");
    assert_eq!(digest(&fx.base), before);
}

#[test]
fn a_cycle_with_a_directory_and_a_new_name() {
    let fx = fixture("sbb-cycle");
    let mut sb = create(&fx);
    sb.rename_batch(&pairs(&[("docs", "d2"), ("a.txt", "docs"), ("keep.txt", "a.txt")])).unwrap();
    assert_eq!(ls(&sb, "d2"), ["deep", "readme.md"]);
    assert_eq!(kind(&sb, "docs"), Some(EntryKind::File));
    assert_eq!(read(&sb, "docs"), b"alpha");
    assert_eq!(read(&sb, "a.txt"), b"keep");
    assert_eq!(kind(&sb, "keep.txt"), None);
}

#[test]
fn a_refused_batch_changes_nothing() {
    let fx = fixture("sbb-refuse");
    let mut sb = create(&fx);
    let g = sb.generation();
    let code = |sb: &mut filecraft_sandbox::Sandbox, l: &[(&str, &str)]| sb.rename_batch(&pairs(l)).unwrap_err().code;
    assert_eq!(code(&mut sb, &[("a.txt", "x"), ("keep.txt", "x")]), ErrorCode::InvalidParams, "one target twice");
    assert_eq!(code(&mut sb, &[("a.txt", "x"), ("a.txt", "y")]), ErrorCode::InvalidParams, "one source twice");
    assert_eq!(code(&mut sb, &[("a.txt", "x"), ("keep.txt", "docs")]), ErrorCode::AlreadyExists, "a target that stays");
    assert_eq!(code(&mut sb, &[("a.txt", "x"), ("nothing", "y")]), ErrorCode::NotFound);
    assert_eq!(code(&mut sb, &[("docs", "docs/deep/in")]), ErrorCode::InvalidParams);
    assert_eq!(code(&mut sb, &[("a.txt", "missing/x")]), ErrorCode::NotFound);
    assert_eq!(sb.generation(), g);
    assert_eq!(read(&sb, "a.txt"), b"alpha");
    sb.rename_batch(&[]).unwrap();
    assert_eq!(sb.generation(), g, "an empty batch records nothing");
}

#[test]
fn a_streamed_write_is_invisible_until_committed() {
    let fx = fixture("sbb-stream");
    let mut sb = create(&fx);
    let g = sb.generation();
    let mut w = sb.begin_write(&v("docs/new.txt"), &WriteOptions::default()).unwrap();
    w.write_all(b"one ").unwrap();
    w.write_all(b"two ").unwrap();
    assert_eq!(kind(&sb, "docs/new.txt"), None, "not visible before commit");
    assert_eq!(sb.generation(), g);
    w.write_all(b"three").unwrap();
    assert_eq!(w.written(), 13);
    assert_eq!(sb.commit_write(w).unwrap(), 13);
    assert_eq!(read(&sb, "docs/new.txt"), b"one two three");
    assert_eq!(sb.generation(), g + 1);
    assert_eq!(sb.quota().reserved(), 0);
    assert!(std::fs::read_dir(sandbox_dir(&fx, &sb).join("staging")).unwrap().next().is_none());
}

#[test]
fn a_dropped_write_leaves_nothing() {
    let fx = fixture("sbb-drop");
    let mut sb = create(&fx);
    let (g, used) = (sb.generation(), sb.info().used);
    let mut w = sb.begin_write(&v("gone.txt"), &WriteOptions::default()).unwrap();
    w.write_all(&[1u8; 100_000]).unwrap();
    assert!(sb.quota().reserved() > 0);
    drop(w);
    assert_eq!((sb.generation(), sb.info().used, sb.quota().reserved()), (g, used, 0));
    assert!(std::fs::read_dir(sandbox_dir(&fx, &sb).join("staging")).unwrap().next().is_none());
    assert_eq!(kind(&sb, "gone.txt"), None);
}

#[test]
fn begin_and_commit_check_the_target() {
    let fx = fixture("sbb-check");
    let mut sb = create(&fx);
    assert_eq!(sb.begin_write(&v("a.txt"), &WriteOptions::default()).err().map(|e| e.code), Some(ErrorCode::AlreadyExists));
    assert_eq!(
        sb.begin_write(&v("docs"), &WriteOptions { replace: true, ..WriteOptions::default() }).err().map(|e| e.code),
        Some(ErrorCode::AlreadyExists)
    );
    assert_eq!(sb.begin_write(&v("nope/x"), &WriteOptions::default()).err().map(|e| e.code), Some(ErrorCode::NotFound));
    let mut w = sb.begin_write(&v("a.txt"), &WriteOptions { replace: true, ..WriteOptions::default() }).unwrap();
    w.write_all(b"replaced").unwrap();
    sb.commit_write(w).unwrap();
    assert_eq!(read(&sb, "a.txt"), b"replaced");
    let mut w = sb.begin_write(&v("docs/late.txt"), &WriteOptions::default()).unwrap();
    w.write_all(b"x").unwrap();
    sb.remove(&v("docs")).unwrap();
    assert_eq!(sb.commit_write(w).err().map(|e| e.code), Some(ErrorCode::NotFound), "the parent went away meanwhile");
    let mut w = sb.begin_write(&v("race.txt"), &WriteOptions::default()).unwrap();
    w.write_all(b"x").unwrap();
    common::write(&mut sb, "race.txt", b"first");
    assert_eq!(sb.commit_write(w).err().map(|e| e.code), Some(ErrorCode::AlreadyExists), "create never replaces");
    assert_eq!(read(&sb, "race.txt"), b"first");
    assert!(std::fs::read_dir(sandbox_dir(&fx, &sb).join("staging")).unwrap().next().is_none(), "refused commits clean up");
}

#[test]
fn a_streamed_write_can_seek_like_a_file() {
    let fx = fixture("sbb-seek");
    let mut sb = create(&fx);
    let mut w = sb.begin_write(&v("s.bin"), &WriteOptions::default()).unwrap();
    w.write_all(b"0123456789").unwrap();
    w.seek(SeekFrom::Start(2)).unwrap();
    w.write_all(b"AB").unwrap();
    w.seek(SeekFrom::End(0)).unwrap();
    w.write_all(b"!").unwrap();
    assert_eq!(sb.commit_write(w).unwrap(), 11);
    assert_eq!(read(&sb, "s.bin"), b"01AB456789!");
}

#[test]
fn a_streamed_write_stays_within_the_quota() {
    let fx = fixture("sbb-quota");
    let store = Store::open(fx.store.path()).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 });
    let mut sb = store.create(&raw(&fx.base), &CreateOptions { quota: MIN_QUOTA, label: None }).unwrap();
    let mut w = sb.begin_write(&v("big.bin"), &WriteOptions::default()).unwrap();
    let block = vec![0u8; 1 << 20];
    let mut err = None;
    for _ in 0..80 {
        if let Err(e) = w.write_all(&block) {
            err = Some(e);
            break;
        }
    }
    let e = err.expect("the quota stops the stream");
    assert_eq!(e.kind(), std::io::ErrorKind::QuotaExceeded, "{e}");
    assert!(w.written() <= 64 << 20);
    drop(w);
    assert_eq!(sb.quota().reserved(), 0);
}
