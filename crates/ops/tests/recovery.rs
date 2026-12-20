//! AT-FC-FS-07: kill the process at each checkpoint (real `abort()` in a child process), then
//! recover. Recovery is conservative and idempotent; journals of finished operations vanish.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;

use filecraft_model::{DecisionRequest, DecisionResponse, OpState, ProgressEvent};
use filecraft_ops::{CollisionPolicy, CopyOptions, OpUi, plan_copy, recover, run_copy, run_move, trash};
use filecraft_testkit::TempDir;

const CHILD: &str = "FC_CRASH_CHILD";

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

fn opts(policy: CollisionPolicy, journal: &Path) -> CopyOptions {
    CopyOptions { policy, journal_dir: Some(journal.to_path_buf()), ..CopyOptions::default() }
}

/// Runs inside the child process: performs one scenario; the fault point aborts it.
#[test]
#[ignore = "child process of the crash tests"]
fn crash_child() {
    let Ok(spec) = std::env::var(CHILD) else { return };
    let (scenario, base) = spec.split_once('|').unwrap();
    let base = PathBuf::from(base);
    let journal = base.join("journal");
    match scenario {
        "copy" => {
            let plan = plan_copy(&[base.join("src/a.bin")], &base.join("dst")).unwrap();
            run_copy(&plan, &opts(CollisionPolicy::Fail, &journal), &mut Quiet);
        }
        "rename_existing" => {
            let plan = plan_copy(&[base.join("src/a.txt")], &base.join("dst")).unwrap();
            run_copy(&plan, &opts(CollisionPolicy::RenameExisting, &journal), &mut Quiet);
        }
        "xdev" => {
            run_move(&[base.join("tree")], Path::new(&std::env::var("FC_OTHER").unwrap()), &opts(CollisionPolicy::Fail, &journal), &mut Quiet)
                .unwrap();
        }
        "move_rename_existing" => {
            run_move(&[base.join("src/a.txt")], &base.join("dst"), &opts(CollisionPolicy::RenameExisting, &journal), &mut Quiet).unwrap();
        }
        "merge" => {
            let to = std::env::var("FC_OTHER").map_or_else(|_| base.join("dst"), PathBuf::from);
            run_move(&[base.join("src/app")], &to, &opts(CollisionPolicy::Overwrite, &journal), &mut Quiet).unwrap();
        }
        "trash" => {
            trash(&[base.join("w/x.txt")], &base.join("Trash"), Some(&journal));
        }
        // Stops in the middle of copying until `go` appears, like a large copy on a slow disk.
        "slow" => {
            let (here, go) = (base.join("here"), base.join("go"));
            filecraft_ops::race::set("copy.before_publish", move || {
                std::fs::write(&here, b"").unwrap();
                while !go.exists() {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            });
            let plan = plan_copy(&[base.join("src/a.txt")], &base.join("dst")).unwrap();
            let r = run_copy(&plan, &opts(CollisionPolicy::RenameExisting, &journal), &mut Quiet);
            assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
        }
        _ => unreachable!(),
    }
}

/// A second FileCraft starts (and recovers) while the first one is copying.
#[test]
fn recovery_leaves_a_running_operation_of_another_process_alone() {
    let t = TempDir::new("crash-live");
    t.file("src/a.txt", b"new");
    t.file("dst/a.txt", b"old");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["crash_child", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env(CHILD, format!("slow|{}", t.path().display()))
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    while !t.path().join("here").exists() {
        assert!(start.elapsed() < std::time::Duration::from_secs(20), "the child never got to the copy");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let journal = t.path().join("journal");
    let (before, files) = (names(&journal), names(&t.path().join("dst")));
    let reports = recover(&journal);
    let after = (names(&journal), names(&t.path().join("dst")));
    std::fs::write(t.path().join("go"), b"").unwrap();
    let ended = child.wait().unwrap();
    assert!(reports.is_empty(), "{reports:?}");
    assert_eq!(after, (before, files), "its journal and its staging file stay");
    assert!(ended.success(), "the copy ends well");
    assert_eq!(std::fs::read(t.path().join("dst/a.txt")).unwrap(), b"new");
    assert!(names(&journal).is_empty());
}

/// The crashed copy's directory holds a staging file of another, living process too.
#[test]
fn recovery_removes_only_the_staging_files_of_the_crashed_process() {
    let t = TempDir::new("crash-pid");
    t.file("src/a.bin", &[7; 1000]);
    t.dir("dst");
    crash("copy", t.path(), "copy.staged", None);
    let foreign = format!("dst/.b.bin.{}-0.craft_tmp", std::process::id());
    t.file(&foreign, b"being written");
    assert_eq!(names(&t.path().join("dst")).len(), 2);
    let reports = recover(&t.path().join("journal"));
    assert_eq!(reports.len(), 1);
    assert_eq!(names(&t.path().join("dst")), [foreign.trim_start_matches("dst/")]);
}

fn crash(scenario: &str, base: &Path, at: &str, other: Option<&Path>) {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["crash_child", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env(CHILD, format!("{scenario}|{}", base.display()))
        .env("FILECRAFT_CRASH_AT", at);
    if let Some(o) = other {
        cmd.env("FC_OTHER", o);
    }
    let status = cmd.status().unwrap();
    assert!(!status.success(), "the child must die at {at}");
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

/// D-54: the process dies in the middle of merging a directory into another.
#[test]
fn crash_while_merging_directories_loses_nothing() {
    for (at, two_disks) in [("move.item_done", false), ("move.xdev_copied", true)] {
        let t = TempDir::new("crash-merge");
        let shm = TempDir::new_in(Path::new("/dev/shm"), "crash-merge");
        let dst = if two_disks { shm.path().to_path_buf() } else { t.dir("dst") };
        t.file("src/app/a", b"new a");
        t.file("src/app/b", b"new b");
        std::fs::create_dir(dst.join("app")).unwrap();
        std::fs::write(dst.join("app/a"), "old a").unwrap();
        std::fs::write(dst.join("app/keep"), "k").unwrap();
        crash("merge", t.path(), at, Some(&dst));
        recover(&t.path().join("journal"));
        assert_eq!(names(&dst.join("app")), ["a", "keep"], "{at}");
        assert_eq!(std::fs::read(dst.join("app/a")).unwrap(), b"new a", "{at}");
        assert_eq!(names(&t.path().join("src/app")), ["b"], "{at}: the rest still waits in the source");
        // Started again, it finishes.
        let o = opts(CollisionPolicy::Overwrite, &t.path().join("journal"));
        let r = run_move(&[t.path().join("src/app")], &dst, &o, &mut Quiet).unwrap();
        assert_eq!(r.state, OpState::Completed, "{at}: {:?}", r.failed);
        assert_eq!(names(&dst.join("app")), ["a", "b", "keep"], "{at}");
        assert!(names(&t.path().join("src")).is_empty(), "{at}");
    }
}

#[test]
fn crash_while_staging_leaves_no_debris_after_recovery() {
    let t = TempDir::new("rc-copy");
    t.file("src/a.bin", &[1u8; 50_000]);
    let dst = t.dir("dst");
    crash("copy", t.path(), "copy.staged", None);
    assert!(names(&dst).iter().any(|n| n.ends_with(".craft_tmp")), "the crash left a staging file: {:?}", names(&dst));
    let reports = recover(&t.path().join("journal"));
    assert_eq!(reports.len(), 1);
    assert!(names(&dst).is_empty(), "staging debris removed, nothing half-published: {:?}", names(&dst));
    assert!(names(&t.path().join("journal")).is_empty());
    assert!(recover(&t.path().join("journal")).is_empty(), "idempotent");
}

#[test]
fn crash_after_moving_the_old_version_aside_restores_it() {
    let t = TempDir::new("rc-aside");
    t.file("src/a.txt", b"new");
    let dst = t.dir("dst");
    std::fs::write(dst.join("a.txt"), b"old").unwrap();
    crash("rename_existing", t.path(), "copy.renamed_existing", None);
    assert!(dst.join("a (old).txt").exists() && !dst.join("a.txt").exists());
    recover(&t.path().join("journal"));
    assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(), b"old", "the original name is back");
    assert!(!dst.join("a (old).txt").exists());
}

/// Review finding B4 (2026-12-10): F6 with "rename existing" journals the step like F5 does.
#[test]
fn crash_after_a_move_set_the_old_version_aside_restores_it() {
    let t = TempDir::new("rc-move-aside");
    t.file("src/a.txt", b"new");
    let dst = t.dir("dst");
    std::fs::write(dst.join("a.txt"), b"old").unwrap();
    crash("move_rename_existing", t.path(), "move.renamed_existing", None);
    assert!(dst.join("a (old).txt").exists() && !dst.join("a.txt").exists());
    recover(&t.path().join("journal"));
    assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(), b"old", "the original name is back");
    assert!(!dst.join("a (old).txt").exists());
    assert_eq!(std::fs::read(t.path().join("src/a.txt")).unwrap(), b"new", "the source never moved");
}

#[test]
fn crash_between_cross_device_copy_and_source_removal_is_finished_safely() {
    let t = TempDir::new("rc-xdev");
    t.file("tree/a", b"A");
    t.file("tree/sub/b", b"BB");
    let other = TempDir::new_in(Path::new("/dev/shm"), "rc-xdev");
    crash("xdev", t.path(), "move.xdev_copied", Some(other.path()));
    assert!(t.path().join("tree/a").exists() && other.path().join("tree/a").exists(), "both copies exist after the crash");
    let reports = recover(&t.path().join("journal"));
    assert!(reports.iter().all(|r| r.unresolved.is_empty()), "{reports:?}");
    assert!(!t.path().join("tree").exists(), "verified copy → source removed");
    assert_eq!(std::fs::read(other.path().join("tree/sub/b")).unwrap(), b"BB");
}

#[test]
fn a_cross_device_copy_that_differs_keeps_both_and_reports() {
    let t = TempDir::new("rc-xdiff");
    t.file("tree/a", b"A");
    let other = TempDir::new_in(Path::new("/dev/shm"), "rc-xdiff");
    crash("xdev", t.path(), "move.xdev_copied", Some(other.path()));
    std::fs::write(other.path().join("tree/a"), b"changed after the crash").unwrap();
    let reports = recover(&t.path().join("journal"));
    assert!(reports.iter().any(|r| !r.unresolved.is_empty()), "a mismatch is reported, not guessed");
    assert!(t.path().join("tree/a").exists(), "no data loss: the source stays");
}

#[test]
fn crash_after_writing_trashinfo_removes_the_orphan() {
    let t = TempDir::new("rc-trash");
    t.file("w/x.txt", b"X");
    crash("trash", t.path(), "trash.info_written", None);
    assert!(t.path().join("Trash/info/x.txt.trashinfo").exists());
    recover(&t.path().join("journal"));
    assert!(!t.path().join("Trash/info/x.txt.trashinfo").exists());
    assert_eq!(std::fs::read(t.path().join("w/x.txt")).unwrap(), b"X", "the file never left");
}

#[test]
fn finished_operations_leave_no_journal() {
    let t = TempDir::new("rc-done");
    t.file("src/a.bin", b"a");
    let dst = t.dir("dst");
    let plan = plan_copy(&[t.path().join("src/a.bin")], &dst).unwrap();
    let r = run_copy(&plan, &opts(CollisionPolicy::Fail, &t.path().join("journal")), &mut Quiet);
    assert_eq!(r.state, OpState::Completed);
    assert!(names(&t.path().join("journal")).is_empty());
}
