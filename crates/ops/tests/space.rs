//! AT-FC-FS-03 (ENOSPC), AT-FC-FS-09 (direct write): a real, tiny tmpfs in a private mount
//! namespace (`unshare -rm`). The checks run in a child process inside that namespace.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;

use filecraft_model::{DecisionRequest, DecisionResponse, ErrorCode, OpState, ProgressEvent};
use filecraft_ops::{CollisionPolicy, CopyOptions, OpUi, plan_copy, run_copy};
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

fn copy(srcs: &[PathBuf], dst: &Path, policy: CollisionPolicy, direct: bool) -> filecraft_ops::Report {
    let opts = CopyOptions { policy, direct, ..CopyOptions::default() };
    run_copy(&plan_copy(srcs, dst).unwrap(), &opts, &mut Quiet)
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

/// Runs `scenario` in a child inside a new mount namespace with a `size`-limited tmpfs at `mnt`.
fn in_small_fs(scenario: &str, size: &str) {
    let src = TempDir::new("space-src");
    let mnt = TempDir::new("space-mnt");
    let exe = std::env::current_exe().unwrap();
    let script = format!(
        "mount -t tmpfs -o size={size} fc {mnt} && exec {exe} space_child --exact --ignored --nocapture --test-threads=1",
        mnt = mnt.path().display(),
        exe = exe.display()
    );
    let out = Command::new("unshare")
        .args(["-rm", "sh", "-c", &script])
        .env("FC_SPACE", format!("{scenario}|{}|{}", src.path().display(), mnt.path().display()))
        .output()
        .expect("unshare is needed for the ENOSPC tests");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("1 passed"), "child failed:\n{text}");
}

#[test]
#[ignore = "child process of the ENOSPC tests"]
fn space_child() {
    let Ok(spec) = std::env::var("FC_SPACE") else { return };
    let mut it = spec.split('|');
    let (scenario, src, mnt) = (it.next().unwrap(), PathBuf::from(it.next().unwrap()), PathBuf::from(it.next().unwrap()));
    match scenario {
        "preflight" => {
            let big = src.join("big.bin");
            std::fs::write(&big, vec![1u8; 300 << 10]).unwrap();
            let r = copy(&[big], &mnt, CollisionPolicy::Fail, false);
            assert_eq!(r.state, OpState::Failed);
            assert_eq!(r.failed[0].1.code, ErrorCode::InsufficientSpace);
            assert!(r.failed[0].1.message.contains("needs") && r.failed[0].1.message.contains("free"), "{}", r.failed[0].1.message);
            assert!(names(&mnt).is_empty(), "nothing written");
        }
        "enospc" => {
            // Tiny files pass the byte preflight but each needs a whole page: real ENOSPC midway.
            let srcs: Vec<PathBuf> = (0..40)
                .map(|i| {
                    let p = src.join(format!("f{i:02}"));
                    std::fs::write(&p, b"x").unwrap();
                    p
                })
                .collect();
            let r = copy(&srcs, &mnt, CollisionPolicy::Fail, false);
            assert!(matches!(r.state, OpState::Partial | OpState::Failed), "{:?}", r.state);
            assert!(r.failed.iter().any(|(_, e)| e.code == ErrorCode::NoSpace), "{:?}", r.failed);
            let left = names(&mnt);
            assert!(left.iter().all(|n| n.starts_with('f') && !n.ends_with(".craft_tmp")), "no staging debris: {left:?}");
            for n in &left {
                assert_eq!(std::fs::read(mnt.join(n)).unwrap(), b"x", "published files are complete");
            }
        }
        "direct" => {
            std::fs::write(mnt.join("target.bin"), vec![1u8; 200 << 10]).unwrap();
            let s = src.join("target.bin");
            std::fs::write(&s, vec![2u8; 150 << 10]).unwrap();
            let r = copy(std::slice::from_ref(&s), &mnt, CollisionPolicy::Overwrite, false);
            assert_eq!(r.failed.first().map(|f| f.1.code), Some(ErrorCode::InsufficientSpace), "safe overwrite needs room for both");
            assert_eq!(std::fs::read(mnt.join("target.bin")).unwrap(), vec![1u8; 200 << 10], "original untouched");
            let r = copy(std::slice::from_ref(&s), &mnt, CollisionPolicy::Overwrite, true);
            assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
            assert_eq!(std::fs::read(mnt.join("target.bin")).unwrap(), vec![2u8; 150 << 10]);
        }
        _ => unreachable!(),
    }
}

#[test]
fn preflight_refuses_with_numbers_before_writing() {
    in_small_fs("preflight", "256k");
}

#[test]
fn real_enospc_midway_leaves_no_debris_and_complete_files() {
    in_small_fs("enospc", "64k");
}

#[test]
fn direct_write_overwrites_where_the_safe_path_cannot() {
    in_small_fs("direct", "256k");
}
