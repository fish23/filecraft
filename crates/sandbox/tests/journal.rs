//! SB-T03 (FC-SB-03): the persistent journal. A confirmed change survives a crash and reopening;
//! an unconfirmed one leaves no debris; a torn tail is cut after the last valid record; damage in
//! the middle stops at RECOVERY_REQUIRED and deletes nothing. Kills are real `abort()`s of a child
//! process at each durability step (§5a.2).
#![cfg(target_os = "linux")]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Fx, create, digest, fixture, kind, ls, raw, read, sandbox_dir, v, write};
use filecraft_model::{ErrorCode, SandboxId};
use filecraft_sandbox::{Mode, State, Store};

const CHILD: &str = "FC_SANDBOX_CRASH_CHILD";

/// Runs in the child: opens the sandbox for writing and performs one change; the fault point
/// aborts it.
#[test]
#[ignore = "child process of the crash tests"]
fn crash_child() {
    let Ok(spec) = std::env::var(CHILD) else { return };
    let mut it = spec.split('|');
    let (store, id, scenario) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
    let store = Store::open(Path::new(store)).unwrap();
    let mut sb = store.open_sandbox(SandboxId::parse(id).unwrap(), Mode::Write).unwrap();
    match scenario {
        "write" => write(&mut sb, "crash.txt", b"after the crash"),
        "rename" => sb.rename(&v("docs"), &v("moved")).unwrap(),
        "idle" => std::process::abort(),
        "close" => sb.close().unwrap(),
        _ => unreachable!(),
    }
    std::process::abort();
}

fn crash(fx: &Fx, id: SandboxId, scenario: &str, at: &str) {
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["crash_child", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env(CHILD, format!("{}|{}|{scenario}", fx.store.path().display(), id.as_hex()))
        .env("FILECRAFT_CRASH_AT", at)
        .status()
        .unwrap();
    assert!(!status.success(), "the child must die at {at}");
}

/// A sandbox with one confirmed change, closed.
fn prepared(fx: &Fx) -> SandboxId {
    let mut sb = create(fx);
    write(&mut sb, "first.txt", b"first");
    let id = sb.id();
    sb.close().unwrap();
    id
}

fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = match std::fs::read_dir(dir) {
        Ok(rd) => rd.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect(),
        Err(_) => Vec::new(),
    };
    v.sort();
    v
}

fn journal_file(dir: &Path) -> PathBuf {
    let j = dir.join("journal");
    let names = files(&j);
    assert_eq!(names.len(), 1, "one journal segment: {names:?}");
    j.join(&names[0])
}

#[test]
fn changes_survive_closing_and_reopening() {
    let fx = fixture("sbj-reopen");
    let mut sb = create(&fx);
    write(&mut sb, "n.txt", b"n");
    sb.rename(&v("docs"), &v("d2")).unwrap();
    sb.remove(&v("keep.txt")).unwrap();
    sb.create_dir(&v("d2/new")).unwrap();
    let (id, g) = (sb.id(), sb.generation());
    sb.close().unwrap();
    assert_eq!(fx.store.info(id).unwrap().state, State::Closed);
    let sb = fx.store.open_sandbox(id, Mode::Write).unwrap();
    assert_eq!(sb.info().state, State::Active);
    assert_eq!(sb.generation(), g);
    assert_eq!(ls(&sb, ""), ["a-link.txt", "a.txt", "d2", "empty", "n.txt"]);
    assert_eq!(ls(&sb, "d2"), ["deep", "new", "readme.md"]);
    assert_eq!(read(&sb, "n.txt"), b"n");
}

#[test]
fn changes_survive_a_writer_that_never_closed() {
    let fx = fixture("sbj-drop");
    let mut sb = create(&fx);
    write(&mut sb, "n.txt", b"n");
    let id = sb.id();
    drop(sb);
    let sb = fx.store.open_sandbox(id, Mode::Write).unwrap();
    assert_eq!(read(&sb, "n.txt"), b"n");
}

#[test]
fn a_crash_before_the_journal_record_leaves_no_change_and_no_debris() {
    for at in ["sandbox.staged", "sandbox.blob"] {
        let fx = fixture("sbj-early");
        let id = prepared(&fx);
        let dir = fx.store.path().join(id.as_hex());
        let blobs = files(&dir.join("blobs"));
        crash(&fx, id, "write", at);
        let debris = if at == "sandbox.staged" { files(&dir.join("staging")) } else { files(&dir.join("blobs")) };
        assert!(debris.len() > usize::from(at == "sandbox.blob") * blobs.len(), "{at}: the crash left debris: {debris:?}");
        let sb = fx.store.open_sandbox(id, Mode::Write).unwrap();
        assert_eq!(kind(&sb, "crash.txt"), None, "{at}: an unconfirmed change is not there");
        assert_eq!(read(&sb, "first.txt"), b"first", "{at}");
        assert!(files(&dir.join("staging")).is_empty(), "{at}: staging cleaned");
        assert_eq!(files(&dir.join("blobs")), blobs, "{at}: the orphan blob is removed");
    }
}

#[test]
fn a_crash_after_the_journal_record_keeps_the_change() {
    let fx = fixture("sbj-late");
    let id = prepared(&fx);
    crash(&fx, id, "write", "sandbox.journaled");
    let sb = fx.store.open_sandbox(id, Mode::Write).unwrap();
    assert_eq!(read(&sb, "crash.txt"), b"after the crash", "a confirmed change is never lost");
    assert_eq!(sb.generation(), 2);
    let fx2 = fixture("sbj-late-rename");
    let id = prepared(&fx2);
    crash(&fx2, id, "rename", "sandbox.journaled");
    let sb = fx2.store.open_sandbox(id, Mode::Write).unwrap();
    assert_eq!(ls(&sb, "moved"), ["deep", "readme.md"]);
}

#[test]
fn a_crashed_writer_releases_the_sandbox() {
    let fx = fixture("sbj-idle");
    let id = prepared(&fx);
    crash(&fx, id, "idle", "never");
    assert_eq!(fx.store.info(id).unwrap().state, State::Active, "the crash left it ACTIVE on disk");
    let sb = fx.store.open_sandbox(id, Mode::Write).expect("the OS released the lock; the journal decides");
    assert_eq!(read(&sb, "first.txt"), b"first");
    sb.close().unwrap();
    assert_eq!(fx.store.info(id).unwrap().state, State::Closed);
}

#[test]
fn a_crash_while_compacting_the_index_loses_nothing() {
    let fx = fixture("sbj-compact");
    let id = prepared(&fx);
    {
        let mut sb = fx.store.open_sandbox(id, Mode::Write).unwrap();
        write(&mut sb, "second.txt", b"2");
    }
    crash(&fx, id, "close", "sandbox.index_staged");
    assert!(fx.store.path().join(id.as_hex()).join(".index.json.tmp").exists(), "the crash hit the staged index");
    let sb = fx.store.open_sandbox(id, Mode::Write).unwrap();
    assert_eq!(read(&sb, "first.txt"), b"first");
    assert_eq!(read(&sb, "second.txt"), b"2");
}

#[test]
fn a_torn_tail_is_cut_after_the_last_valid_record() {
    let fx = fixture("sbj-torn");
    let id = prepared(&fx);
    let dir = fx.store.path().join(id.as_hex());
    let j = journal_file(&dir);
    let len = std::fs::metadata(&j).unwrap().len();
    let mut bytes = std::fs::read(&j).unwrap();
    bytes.extend_from_slice(b"{\"g\":2,\"op\":\"wri");
    std::fs::write(&j, &bytes).unwrap();
    let sb = fx.store.open_sandbox(id, Mode::Write).unwrap();
    assert_eq!(read(&sb, "first.txt"), b"first");
    assert_eq!(sb.generation(), 1);
    assert_eq!(std::fs::metadata(&j).unwrap().len(), len, "cut exactly after the last valid record");
}

#[test]
fn damage_in_the_middle_requires_recovery_and_deletes_nothing() {
    let fx = fixture("sbj-mid");
    let mut sb = create(&fx);
    write(&mut sb, "one.txt", b"1");
    write(&mut sb, "two.txt", b"2");
    let id = sb.id();
    sb.close().unwrap();
    let dir = fx.store.path().join(id.as_hex());
    let _ = std::fs::remove_file(dir.join("index.json"));
    let j = journal_file(&dir);
    let mut bytes = std::fs::read(&j).unwrap();
    let first_line_end = bytes.iter().position(|&b| b == b'\n').unwrap();
    bytes[first_line_end / 2] ^= 0x20;
    std::fs::write(&j, &bytes).unwrap();
    let before = digest(&dir);
    let e = fx.store.open_sandbox(id, Mode::Write).err().expect("refused");
    assert_eq!(e.code, ErrorCode::RecoveryRequired);
    assert_eq!(fx.store.info(id).unwrap().state, State::RecoveryRequired);
    let after = digest(&dir);
    for (k, val) in &before {
        if k != "sandbox.json" {
            assert_eq!(after.get(k), Some(val), "{k} untouched");
        }
    }
    assert_eq!(fx.store.open_sandbox(id, Mode::Write).err().map(|e| e.code), Some(ErrorCode::RecoveryRequired), "stays until recovered");
}

#[test]
fn a_damaged_index_is_rebuilt_from_the_journal() {
    let fx = fixture("sbj-index");
    let id = prepared(&fx);
    let dir = fx.store.path().join(id.as_hex());
    std::fs::write(dir.join("index.json"), b"{ not an index").unwrap();
    let sb = fx.store.open_sandbox(id, Mode::Write).unwrap();
    assert_eq!(read(&sb, "first.txt"), b"first");
}

#[test]
fn the_store_lists_sandboxes_and_survives_foreign_entries() {
    let fx = fixture("sbj-list");
    let a = prepared(&fx);
    std::fs::create_dir_all(fx.store.path().join("not-a-sandbox")).unwrap();
    let all = fx.store.list().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, a);
    assert_eq!(all[0].base, raw(&fx.base));
    assert_eq!(all[0].generation, 1);
    let sb = fx.store.open_sandbox(a, Mode::Read).unwrap();
    assert_eq!(read(&sb, "first.txt"), b"first");
    assert!(sandbox_dir(&fx, &sb).starts_with(fx.store.path()));
}
