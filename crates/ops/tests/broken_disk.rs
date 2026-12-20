//! FC-FS-03: writes cut short, a source that stops reading and a device that goes away. The
//! target is never a half copy, the source of a move stays.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;

use filecraft_model::{DecisionRequest, DecisionResponse, ErrorCode, OpState, ProgressEvent};
use filecraft_ops::{CollisionPolicy, CopyOptions, OpUi, plan_copy, run_copy, run_move};
use filecraft_testkit::TempDir;

struct Quiet;

impl OpUi for Quiet {
    fn decide(&mut self, req: &DecisionRequest) -> DecisionResponse {
        DecisionResponse { request_id: req.id, option: "cancel".into(), apply_to_rest: false }
    }
    fn progress(&mut self, _ev: &ProgressEvent) {}
    fn cancelled(&self) -> bool {
        false
    }
}

fn opts(policy: CollisionPolicy) -> CopyOptions {
    CopyOptions { policy, ..CopyOptions::default() }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

/// Runs `scenario` of the child through `sh -c "<before> exec child"`.
fn child(scenario: &str, dirs: &[&Path], unshare: bool, before: &str) {
    let run = format!("{before} exec {} broken_child --exact --ignored --nocapture --test-threads=1", std::env::current_exe().unwrap().display());
    let mut c = if unshare { Command::new("unshare") } else { Command::new("sh") };
    if unshare {
        c.args(["-m", "sh"]);
    }
    let dirs: Vec<_> = dirs.iter().map(|d| d.display().to_string()).collect();
    let out = c.args(["-c", &run]).env("FC_BROKEN", format!("{scenario}|{}", dirs.join("|"))).output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("1 passed"), "child failed:\n{text}");
}

#[test]
#[ignore = "child process of these tests"]
fn broken_child() {
    let Ok(spec) = std::env::var("FC_BROKEN") else { return };
    let mut it = spec.split('|');
    let (scenario, src, dst) = (it.next().unwrap(), PathBuf::from(it.next().unwrap()), PathBuf::from(it.next().unwrap()));
    match scenario {
        // `ulimit -f`: the kernel takes only a part of a block, then nothing (EFBIG).
        "short" => {
            let big = src.join("big.bin");
            std::fs::write(dst.join("big.bin"), "old").unwrap();
            let r = run_copy(&plan_copy(std::slice::from_ref(&big), &dst).unwrap(), &opts(CollisionPolicy::Overwrite), &mut Quiet);
            assert_eq!(r.state, OpState::Failed, "{:?}", r.failed);
            assert_eq!(std::fs::read(dst.join("big.bin")).unwrap(), b"old");
            assert_eq!(names(&dst), ["big.bin"]);
            let r = run_move(std::slice::from_ref(&big), &dst.join("sub"), &opts(CollisionPolicy::Fail), &mut Quiet);
            assert!(r.is_err() || r.unwrap().copied == 0);
            assert!(big.is_file(), "the source stays");
        }
        // The device of `dst` is gone right before the copy is published.
        "gone" => {
            std::fs::write(dst.join("old.bin"), "old").unwrap();
            std::fs::File::open(&dst).unwrap().sync_all().unwrap();
            let mnt = dst.clone();
            filecraft_ops::race::set("copy.staged", move || {
                // FS_IOC_SHUTDOWN without a flush: everything on this file system fails from now on.
                let py = "import fcntl,os,struct,sys; fcntl.ioctl(os.open(sys.argv[1],0), 0x8004587d, struct.pack('I',2))";
                assert!(Command::new("python3").args(["-I", "-c", py]).arg(&mnt).status().unwrap().success());
            });
            let tree = src.join("tree");
            let r = run_move(std::slice::from_ref(&tree), &dst, &opts(CollisionPolicy::Fail), &mut Quiet).unwrap();
            assert!(matches!(r.state, OpState::Failed | OpState::Partial | OpState::RecoveryRequired), "{:?}", r.state);
            assert!(!r.failed.is_empty());
            assert_eq!(names(&tree), ["1.bin", "2.bin"], "nothing of the source was removed");
            assert_eq!(std::fs::read(tree.join("1.bin")).unwrap(), vec![1u8; 100_000]);
        }
        _ => unreachable!(),
    }
}

#[test]
fn a_write_cut_short_is_not_published() {
    let (src, dst) = (TempDir::new("short-src"), TempDir::new("short-dst"));
    src.file("big.bin", &vec![5u8; 3_000_000]);
    // 1000 blocks of 512 bytes: in the middle of a chunk.
    child("short", &[src.path(), dst.path()], false, "trap '' XFSZ; ulimit -f 1000;");
}

/// `/proc/self/mem` opens and then fails to read (EIO), like a bad sector.
#[test]
fn a_source_that_cannot_be_read_to_the_end_leaves_nothing() {
    let dst = TempDir::new("eio-dst");
    let r = run_copy(&plan_copy(&[PathBuf::from("/proc/self/mem")], dst.path()).unwrap(), &opts(CollisionPolicy::Fail), &mut Quiet);
    assert_eq!(r.state, OpState::Failed);
    assert_eq!(r.failed[0].1.code, ErrorCode::Io, "{:?}", r.failed);
    assert!(names(dst.path()).is_empty());
}

/// Needs root and a loop device (`cargo test … -- --ignored`, also run by `scripts/isolated.sh`).
#[test]
#[ignore = "needs root and a loop device"]
fn a_device_unplugged_during_a_move_keeps_the_source() {
    let (src, mnt) = (TempDir::new("gone-src"), TempDir::new("gone-mnt"));
    src.file("tree/1.bin", &vec![1u8; 100_000]);
    src.file("tree/2.bin", &vec![2u8; 100_000]);
    let img = src.path().join("disk.img");
    let before = format!("set -e; truncate -s 16M {i}; mkfs.ext4 -q {i}; mount -o loop {i} {m};", i = img.display(), m = mnt.path().display());
    child("gone", &[src.path(), mnt.path()], true, &before);
}
