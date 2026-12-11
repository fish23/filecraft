//! SB-T10 (FC-SB-10, O-SB-02: Linux in v1.0): platform differences of the base. The base lies on
//! another file system than the store (tmpfs, in a private mount namespace) and holds a mount of
//! its own; the whole cycle works there, and a rename across the inner mount is a conflict found
//! by Validate (`cross_device`) instead of a half-done commit.
#![cfg(target_os = "linux")]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::{TrashEnv, raw, v};
use filecraft_model::ErrorCode;
use filecraft_sandbox::{CreateOptions, DiskReserve, Store, WriteOptions};
use filecraft_testkit::TempDir;

/// Runs `platform_child` in a new mount namespace: the base a tmpfs with another tmpfs at `mnt`.
fn on_tmpfs_base(scenario: &str) {
    let base = TempDir::new("sbp-base");
    let state = TempDir::new("sbp-state");
    let exe = std::env::current_exe().unwrap();
    let b = base.path().display();
    let script = format!(
        "mount -t tmpfs -o size=64m fcb {b} && mkdir {b}/mnt && mount -t tmpfs -o size=8m fcm {b}/mnt && \
         exec {exe} platform_child --exact --ignored --nocapture --test-threads=1",
        exe = exe.display()
    );
    let out = Command::new("unshare")
        .args(["-rm", "sh", "-c", &script])
        .env("FC_SB_PLATFORM", format!("{scenario}|{}|{}", base.path().display(), state.path().display()))
        .output()
        .expect("BLOCKED: unshare(1) is needed for the platform tests");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("1 passed"), "child failed:\n{text}");
}

fn put(p: &Path, data: &[u8]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, data).unwrap();
}

#[test]
#[ignore = "child process of the platform tests"]
fn platform_child() {
    let Ok(spec) = std::env::var("FC_SB_PLATFORM") else { return };
    let mut it = spec.split('|');
    let (scenario, base, state) = (it.next().unwrap(), PathBuf::from(it.next().unwrap()), PathBuf::from(it.next().unwrap()));
    put(&base.join("a.txt"), b"alpha");
    put(&base.join("docs/readme.md"), b"# readme");
    put(&base.join("mnt/inner.txt"), b"on the inner mount");
    let store = Store::open(&state.join("sandboxes")).unwrap().with_disk_reserve(DiskReserve { min_bytes: 0, percent: 0 });
    let fx_trash = state.join("trash");
    std::fs::create_dir_all(&fx_trash).unwrap();
    let mut env = TrashEnv { dir: fx_trash, count: 0, fail_at: None };
    let mut sb = store.create(&raw(&base), &CreateOptions { quota: 256 << 20, label: None }).unwrap();
    match scenario {
        "cycle" => {
            sb.write_file(&v("docs/new.txt"), &mut &b"new"[..], &WriteOptions::default()).unwrap();
            sb.write_file(&v("mnt/made.txt"), &mut &b"made on the mount"[..], &WriteOptions::default()).unwrap();
            sb.rename(&v("docs"), &v("documents")).unwrap();
            sb.write_file(&v("a.txt"), &mut &b"changed"[..], &WriteOptions { replace: true, ..WriteOptions::default() }).unwrap();
            let (id, g) = (sb.id(), sb.generation());
            sb.close().unwrap();
            let mut review = store.review(id).unwrap();
            assert!(review.validate(&env).unwrap().ok());
            review.commit(g, &mut env).unwrap();
            drop(review);
            assert_eq!(std::fs::read(base.join("documents/new.txt")).unwrap(), b"new");
            assert_eq!(std::fs::read(base.join("documents/readme.md")).unwrap(), b"# readme");
            assert_eq!(std::fs::read(base.join("mnt/made.txt")).unwrap(), b"made on the mount");
            assert_eq!(std::fs::read(base.join("a.txt")).unwrap(), b"changed");
        }
        "cross_device" => {
            sb.rename(&v("a.txt"), &v("mnt/a.txt")).unwrap();
            sb.rename(&v("mnt/inner.txt"), &v("inner.txt")).unwrap();
            let (id, g) = (sb.id(), sb.generation());
            sb.close().unwrap();
            let mut review = store.review(id).unwrap();
            let val = review.validate(&env).unwrap();
            let codes: Vec<&str> = val.conflicts.iter().map(|c| c.code).collect();
            assert_eq!(codes, ["cross_device", "cross_device"], "{:?}", val.conflicts);
            assert_eq!(review.commit(g, &mut env).unwrap_err().code, ErrorCode::Conflict);
            drop(review);
            assert_eq!(std::fs::read(base.join("a.txt")).unwrap(), b"alpha", "nothing changed");
            assert_eq!(std::fs::read(base.join("mnt/inner.txt")).unwrap(), b"on the inner mount");
        }
        _ => unreachable!(),
    }
}

#[test]
fn a_base_on_another_file_system_with_a_mount_inside_commits() {
    on_tmpfs_base("cycle");
}

#[test]
fn a_rename_across_a_mount_inside_the_base_is_a_conflict() {
    on_tmpfs_base("cross_device");
}
