//! §5a.3: the sandbox state machine as far as FC.08 step 1 reaches (create → ACTIVE ↔ CLOSED,
//! → RECOVERY_REQUIRED is in `journal.rs`) and the single-writer lock.
#![cfg(target_os = "linux")]

mod common;

use common::{create, fixture, read, v, write};
use filecraft_model::{ErrorCode, SandboxId};
use filecraft_sandbox::{CreateOptions, MIN_QUOTA, Mode, State, WriteOptions};

#[test]
fn create_is_active_close_is_closed_open_is_active_again() {
    let fx = fixture("sbs-cycle");
    let sb = create(&fx);
    let id = sb.id();
    assert_eq!(sb.info().state, State::Active);
    assert_eq!(fx.store.info(id).unwrap().state, State::Active);
    sb.close().unwrap();
    assert_eq!(fx.store.info(id).unwrap().state, State::Closed);
    let sb = fx.store.open_sandbox(id, Mode::Write).unwrap();
    assert_eq!(fx.store.info(id).unwrap().state, State::Active);
    sb.close().unwrap();
}

#[test]
fn one_writer_at_a_time() {
    let fx = fixture("sbs-lock");
    let sb = create(&fx);
    let id = sb.id();
    let e = fx.store.open_sandbox(id, Mode::Write).err().expect("a second writer is refused");
    assert_eq!(e.code, ErrorCode::Busy);
    drop(sb);
    fx.store.open_sandbox(id, Mode::Write).expect("free again once the writer is gone");
}

#[test]
fn a_reader_sees_confirmed_changes_and_cannot_change_anything() {
    let fx = fixture("sbs-read");
    let mut w = create(&fx);
    write(&mut w, "w.txt", b"written");
    let mut r = fx.store.open_sandbox(w.id(), Mode::Read).expect("reading needs no lock");
    assert_eq!(read(&r, "w.txt"), b"written");
    assert_eq!(r.generation(), w.generation());
    assert_eq!(r.create_dir(&v("x")).unwrap_err().code, ErrorCode::PolicyDenied);
    assert_eq!(r.write_file(&v("y"), &mut &b""[..], &WriteOptions::default()).unwrap_err().code, ErrorCode::PolicyDenied);
    assert_eq!(r.remove(&v("w.txt")).unwrap_err().code, ErrorCode::PolicyDenied);
    assert_eq!(r.rename(&v("w.txt"), &v("z")).unwrap_err().code, ErrorCode::PolicyDenied);
    assert_eq!(fx.store.info(w.id()).unwrap().state, State::Active, "the reader did not change the state");
    write(&mut w, "after.txt", b"later");
}

#[test]
fn ids_are_random_128_bit_and_unknown_ids_are_not_found() {
    let fx = fixture("sbs-ids");
    let a = create(&fx).id();
    let b = create(&fx).id();
    assert_ne!(a, b);
    assert_ne!(a.as_hex(), "0".repeat(32));
    let unknown = SandboxId::parse("0123456789abcdef0123456789abcdef").unwrap();
    assert_eq!(fx.store.open_sandbox(unknown, Mode::Read).err().map(|e| e.code), Some(ErrorCode::NotFound));
    assert_eq!(fx.store.info(unknown).err().map(|e| e.code), Some(ErrorCode::NotFound));
}

#[test]
fn quota_and_label_are_recorded_and_validated() {
    let fx = fixture("sbs-opts");
    let sb = fx.store.create(&common::raw(&fx.base), &CreateOptions { quota: 128 << 20, label: Some("night-01".into()) }).unwrap();
    let info = fx.store.info(sb.id()).unwrap();
    assert_eq!(info.quota, 128 << 20);
    assert_eq!(info.label.as_deref(), Some("night-01"));
    let small = fx.store.create(&common::raw(&fx.base), &CreateOptions { quota: MIN_QUOTA - 1, label: None });
    assert_eq!(small.err().map(|e| e.code), Some(ErrorCode::InvalidParams));
    let long = fx.store.create(&common::raw(&fx.base), &CreateOptions { quota: MIN_QUOTA, label: Some("x".repeat(300)) });
    assert_eq!(long.err().map(|e| e.code), Some(ErrorCode::InvalidParams));
    let ctl = fx.store.create(&common::raw(&fx.base), &CreateOptions { quota: MIN_QUOTA, label: Some("a\nb".into()) });
    assert_eq!(ctl.err().map(|e| e.code), Some(ErrorCode::InvalidParams));
}

#[test]
fn the_base_must_be_an_existing_absolute_directory() {
    let fx = fixture("sbs-base");
    let c = |p: &[u8]| fx.store.create(&filecraft_model::RawPath::from_bytes(p.to_vec()), &CreateOptions::default()).err().map(|e| e.code);
    assert_eq!(c(b"relative/dir"), Some(ErrorCode::InvalidParams));
    assert_eq!(c(fx.base.join("a.txt").as_os_str().as_encoded_bytes()), Some(ErrorCode::NotADirectory));
    assert_eq!(c(fx.base.join("missing").as_os_str().as_encoded_bytes()), Some(ErrorCode::NotFound));
}

#[test]
fn a_sandbox_whose_base_was_replaced_is_not_opened() {
    let fx = fixture("sbs-swap");
    let sb = create(&fx);
    let id = sb.id();
    sb.close().unwrap();
    std::fs::rename(&fx.base, fx.tmp.path().join("base-old")).unwrap();
    std::fs::create_dir(&fx.base).unwrap();
    let e = fx.store.open_sandbox(id, Mode::Write).err().expect("another directory under the same path");
    assert_eq!(e.code, ErrorCode::PolicyDenied);
}

/// Found in the release run of step 1: another thread spawning processes holds a copy of the
/// lock's descriptor between `fork` and `exec`; closing the sandbox must still free it at once.
#[test]
fn closing_frees_the_writer_lock_even_while_the_process_spawns_children() {
    let fx = fixture("sbs-fork");
    let id = create(&fx).id();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let spawner = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = std::process::Command::new("true").status();
            }
        })
    };
    let mut busy = 0;
    for _ in 0..400 {
        match fx.store.open_sandbox(id, Mode::Write) {
            Ok(sb) => sb.close().unwrap(),
            Err(e) if e.code == ErrorCode::Busy => busy += 1,
            Err(e) => panic!("{e:?}"),
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    spawner.join().unwrap();
    assert_eq!(busy, 0, "the lock outlived close() {busy} times");
}
