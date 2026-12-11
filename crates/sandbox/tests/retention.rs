//! What is left of a sandbox after the commit (§5a.3: COMMITTED/DISCARDED → only the deletion of
//! the internal data). The overlay content is in the base now, so the commit frees it (blobs,
//! staging, index) and keeps a small record (state, journal, commit plan); `Store::remove`
//! deletes the record of a committed or discarded sandbox and nothing else.
#![cfg(target_os = "linux")]

mod common;

use std::path::Path;

use common::{TrashEnv, create, du, fixture, overwrite, v, write};
use filecraft_model::ErrorCode;
use filecraft_sandbox::State;

fn entries(dir: &Path) -> usize {
    std::fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
}

#[test]
fn a_commit_frees_the_overlay_and_keeps_a_small_record() {
    let fx = fixture("sbr-free");
    let mut sb = create(&fx);
    write(&mut sb, "big.bin", &vec![5u8; 3 << 20]);
    overwrite(&mut sb, "keep.txt", b"changed");
    sb.remove(&v("a.txt")).unwrap();
    let (id, g) = (sb.id(), sb.generation());
    let dir = fx.store.path().join(id.as_hex());
    sb.close().unwrap();
    assert!(du(&dir.join("blobs")) >= 3 << 20);
    let mut review = fx.store.review(id).unwrap();
    review.commit(g, &mut TrashEnv::new(&fx)).unwrap();
    drop(review);
    assert_eq!(std::fs::read(fx.base.join("big.bin")).unwrap().len(), 3 << 20);
    assert_eq!(entries(&dir.join("blobs")), 0, "the overlay content lives in the base now");
    assert_eq!(entries(&dir.join("staging")), 0);
    assert!(!dir.join("index.json").exists());
    assert!(dir.join("sandbox.json").exists() && dir.join("journal").exists() && dir.join("commit.jsonl").exists(), "the record stays");
    let info = fx.store.info(id).unwrap();
    assert_eq!(info.state, State::Committed);
    assert!(info.used < 64 << 10, "only the record is counted: {}", info.used);
}

#[test]
fn a_recovered_commit_frees_the_overlay_too() {
    let fx = fixture("sbr-recover");
    let mut sb = create(&fx);
    write(&mut sb, "big.bin", &vec![5u8; 1 << 20]);
    sb.rename(&v("docs/deep/x.bin"), &v("x-moved.bin")).unwrap();
    sb.remove(&v("keep.txt")).unwrap();
    let (id, g) = (sb.id(), sb.generation());
    let dir = fx.store.path().join(id.as_hex());
    sb.close().unwrap();
    let mut env = TrashEnv::new(&fx);
    env.fail_at = Some(0);
    let mut review = fx.store.review(id).unwrap();
    assert!(review.commit(g, &mut env).is_err());
    drop(review);
    assert_eq!(fx.store.info(id).unwrap().state, State::RecoveryRequired);
    assert!(entries(&dir.join("blobs")) > 0, "recovery still needs the overlay");
    let r = fx.store.recover(id, &mut env).unwrap();
    assert_eq!(r.state, State::Committed);
    assert_eq!(entries(&dir.join("blobs")), 0);
    assert!(!dir.join("index.json").exists());
}

#[test]
fn remove_deletes_only_what_is_left_of_a_committed_or_discarded_sandbox() {
    let fx = fixture("sbr-remove");
    let before_base = common::digest(&fx.base);
    // CLOSED: not removable (discard it first), the base and the sandbox stay.
    let mut sb = create(&fx);
    write(&mut sb, "n.txt", b"n");
    let open_id = sb.id();
    assert_eq!(fx.store.remove(open_id).unwrap_err().code, ErrorCode::Busy, "a writer holds it");
    sb.close().unwrap();
    assert_eq!(fx.store.remove(open_id).unwrap_err().code, ErrorCode::InvalidTransition);
    assert!(fx.store.info(open_id).is_ok());
    // DISCARDED → removed.
    fx.store.review(open_id).unwrap().discard().unwrap();
    fx.store.remove(open_id).unwrap();
    assert_eq!(fx.store.info(open_id).unwrap_err().code, ErrorCode::NotFound);
    assert!(!fx.store.path().join(open_id.as_hex()).exists());
    assert_eq!(common::digest(&fx.base), before_base, "the base is never touched by remove");
    // COMMITTED → removed; the committed result stays in the base.
    let mut sb = create(&fx);
    write(&mut sb, "kept-result.txt", b"result");
    let (id, g) = (sb.id(), sb.generation());
    sb.close().unwrap();
    fx.store.review(id).unwrap().commit(g, &mut TrashEnv::new(&fx)).unwrap();
    fx.store.remove(id).unwrap();
    assert!(!fx.store.path().join(id.as_hex()).exists());
    assert!(fx.store.list().unwrap().iter().all(|i| i.id != id));
    assert_eq!(std::fs::read(fx.base.join("kept-result.txt")).unwrap(), b"result");
    assert_eq!(fx.store.remove(id).unwrap_err().code, ErrorCode::NotFound);
}
