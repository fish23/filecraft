//! AT-FC-FS-03 (ENOSPC), AT-FC-FS-09 (direct write): a real, tiny tmpfs in a private mount
//! namespace (`unshare -rm`). The checks run in a child process inside that namespace.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;

use filecraft_model::{DecisionRequest, DecisionResponse, ErrorCode, OpState, ProgressEvent, RawPath};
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
        // D-50: the crash journal lives on the disk that is full.
        "journal_full" => {
            let journal = mnt.join("state/journal");
            std::fs::create_dir_all(&journal).unwrap();
            for d in ["a", "dst", "Trash", "Trash/files", "Trash/info"] {
                std::fs::create_dir(mnt.join(d)).unwrap();
            }
            for n in ["move", "away", "copy", "trash", "set"] {
                std::fs::write(mnt.join("a").join(n), n).unwrap();
            }
            fill(&mnt);
            let opts = CopyOptions { policy: CollisionPolicy::Fail, journal_dir: Some(journal.clone()), ..CopyOptions::default() };
            let a = |n: &str| [mnt.join("a").join(n)];
            // A rename needs no new space at all, like `mv`.
            let r = run_move(&a("move"), &mnt.join("dst"), &opts, &mut Quiet).unwrap();
            assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
            assert_eq!(std::fs::read(mnt.join("dst/move")).unwrap(), b"move");
            // Copying away, and moving away to make room.
            let r = run_copy(&plan_copy(&a("copy"), &src).unwrap(), &opts, &mut Quiet);
            assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
            assert_eq!(std::fs::read(src.join("copy")).unwrap(), b"copy");
            // The trash needs a page for its record: refused with the way out, the file stays.
            let r = filecraft_ops::trash(&a("trash"), &mnt.join("Trash"), Some(&journal));
            assert_eq!(r.state, OpState::Failed);
            let e = &r.failed[0].1;
            assert!(e.code == ErrorCode::TrashUnavailable && e.message.contains("full") && e.message.contains("Shift+F8"), "{}", e.message);
            assert!(mnt.join("a/trash").exists() && names(&mnt.join("Trash/info")).is_empty(), "no debris");
            // A batch rename keeps its rule "no journal, no step": refused before any change.
            let pair = |n: &str, m: &str| (RawPath::from_bytes(n.into()), RawPath::from_bytes(m.into()));
            assert!(filecraft_ops::rename::apply(&mnt.join("a"), &[pair("set", "renamed")], Some(&journal)).is_err());
            assert!(mnt.join("a/set").exists());
            assert!(names(&journal).is_empty(), "no empty journals left: {:?}", names(&journal));
            let r = run_move(&a("away"), &src, &opts, &mut Quiet).unwrap();
            assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
            assert_eq!(std::fs::read(src.join("away")).unwrap(), b"away");
            assert!(!mnt.join("a/away").exists());
        }
        // D-50: a file that fits must arrive; the journal must not take the last pages.
        "last_pages" => {
            let journal = mnt.join("state/journal");
            std::fs::create_dir_all(&journal).unwrap();
            let page = 4096;
            fill(&mnt);
            let room = std::fs::OpenOptions::new().write(true).open(mnt.join("fill")).unwrap();
            room.set_len(room.metadata().unwrap().len() - 4 * page).unwrap();
            let free = filecraft_platform::free_bytes(&mnt).unwrap();
            assert_eq!(free, 4 * page);
            let opts = CopyOptions { policy: CollisionPolicy::Fail, journal_dir: Some(journal), ..CopyOptions::default() };
            let s = src.join("fits");
            std::fs::write(&s, vec![7u8; 14 << 10]).unwrap();
            let r = run_copy(&plan_copy(std::slice::from_ref(&s), &mnt).unwrap(), &opts, &mut Quiet);
            assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
            std::fs::remove_file(mnt.join("fits")).unwrap();
            let r = run_move(std::slice::from_ref(&s), &mnt, &opts, &mut Quiet).unwrap();
            assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
            assert_eq!(std::fs::read(mnt.join("fits")).unwrap().len(), 14 << 10);
            assert!(!s.exists());
        }
        // D-50: "direct write" is offered exactly when it would fit.
        "offer" => {
            std::fs::write(mnt.join("old"), vec![1u8; 200 << 10]).unwrap();
            for (n, kb) in [("old", 200), ("new", 150)] {
                std::fs::write(src.join(n), vec![2u8; kb << 10]).unwrap();
            }
            let details = |r: &filecraft_ops::Report| {
                assert_eq!(r.failed[0].1.code, ErrorCode::InsufficientSpace, "{:?}", r.failed);
                r.failed[0].1.details.clone()
            };
            let d = details(&copy(&[src.join("old")], &mnt, CollisionPolicy::Ask, false));
            assert_eq!(d["direct_possible"], true, "{d}");
            let d = details(&copy(&[src.join("new")], &mnt, CollisionPolicy::Ask, false));
            assert_eq!(d["direct_possible"], false, "a new file needs its space either way: {d}");
            let d = details(&copy(&[src.join("old")], &mnt, CollisionPolicy::Rename, false));
            assert_eq!(d["direct_possible"], false, "nothing is overwritten: {d}");
            // A move onto the disk reports the source, so that it can be tried again.
            let opts = CopyOptions { policy: CollisionPolicy::Overwrite, ..CopyOptions::default() };
            let r = run_move(&[src.join("old")], &mnt, &opts, &mut Quiet).unwrap();
            assert_eq!(details(&r)["direct_possible"], true);
            assert_eq!(r.failed[0].0, src.join("old"));
            let r = run_move(&[src.join("old")], &mnt, &CopyOptions { direct: true, ..opts }, &mut Quiet).unwrap();
            assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
            assert_eq!(std::fs::read(mnt.join("old")).unwrap(), vec![2u8; 200 << 10]);
            assert!(!src.join("old").exists());
        }
        _ => unreachable!(),
    }
}

/// Uses up every free page of the filesystem at `mnt` with the file `fill`.
fn fill(mnt: &Path) {
    use std::io::Write;
    let mut f = std::fs::File::create(mnt.join("fill")).unwrap();
    while f.write(&[0u8; 4096]).is_ok_and(|n| n > 0) {}
    assert_eq!(filecraft_platform::free_bytes(mnt).unwrap(), 0);
}

#[test]
fn a_full_disk_with_the_journal_on_it_still_moves_and_copies_away() {
    in_small_fs("journal_full", "256k");
}

#[test]
fn the_journal_never_takes_the_space_the_file_needs() {
    in_small_fs("last_pages", "256k");
}

#[test]
fn a_direct_write_is_offered_exactly_when_it_would_fit() {
    in_small_fs("offer", "256k");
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
