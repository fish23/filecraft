//! AT-FC-FS-01/02/03/05 (first slice): F5 copy and F7 mkdir with staging + fsync + no-clobber
//! publish, collision decisions, self-copy refusal, symlinks not followed, special files refused,
//! cancellation, source-change detection. Hermetic temp directories only.
#![cfg(target_os = "linux")]

use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use filecraft_model::{DecisionRequest, DecisionResponse, ErrorCode, OpState, ProgressEvent};
use filecraft_ops::{CollisionPolicy, CopyOptions, OpUi, mkdir, plan_copy, run_copy};
use filecraft_testkit::TempDir;

/// Test UI: scripted answers, records questions and progress, optional cancel trigger.
#[derive(Default)]
struct Ui {
    answers: Vec<(&'static str, bool)>,
    asked: Vec<DecisionRequest>,
    progress: usize,
    cancel: Arc<AtomicBool>,
    cancel_after_progress: Option<usize>,
    on_progress: Option<Box<dyn FnMut()>>,
}

impl OpUi for Ui {
    fn decide(&mut self, req: &DecisionRequest) -> DecisionResponse {
        self.asked.push(req.clone());
        let (option, rest) = self.answers.remove(0);
        DecisionResponse { request_id: req.id, option: option.into(), apply_to_rest: rest }
    }
    fn progress(&mut self, _ev: &ProgressEvent) {
        self.progress += 1;
        if let Some(f) = &mut self.on_progress {
            f();
        }
        if self.cancel_after_progress == Some(self.progress) {
            self.cancel.store(true, Ordering::SeqCst);
        }
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

fn copy(sources: &[PathBuf], dest: &Path, policy: CollisionPolicy, ui: &mut Ui) -> filecraft_ops::Report {
    let plan = plan_copy(sources, dest).expect("plan");
    run_copy(&plan, &CopyOptions { policy, ..CopyOptions::default() }, ui)
}

fn set_mtime(p: &Path, secs: u64) {
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    std::fs::File::options().write(true).open(p).unwrap().set_modified(t).unwrap();
}

#[test]
fn copies_a_file_with_content_mode_and_mtime() {
    let t = TempDir::new("cp1");
    let src = t.file("src/a.txt", b"hello");
    std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o640)).unwrap();
    let dst = t.dir("dst");
    let r = copy(std::slice::from_ref(&src), &dst, CollisionPolicy::Fail, &mut Ui::default());
    assert_eq!(r.state, OpState::Completed);
    assert_eq!(r.copied, 1);
    assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(), b"hello");
    let (sm, dm) = (std::fs::metadata(&src).unwrap(), std::fs::metadata(dst.join("a.txt")).unwrap());
    assert_eq!(dm.permissions().mode() & 0o777, 0o640);
    assert_eq!((dm.mtime(), dm.mtime_nsec()), (sm.mtime(), sm.mtime_nsec()));
    assert_eq!(names(&dst), ["a.txt"], "no staging files left behind");
}

#[test]
fn copies_a_tree_and_keeps_symlinks_as_symlinks() {
    let t = TempDir::new("cptree");
    t.file("src/tree/a/b/deep.txt", b"deep");
    t.file("src/tree/top.txt", b"top");
    symlink("top.txt", t.path().join("src/tree/link")).unwrap();
    symlink("/nonexistent", t.path().join("src/tree/dangling")).unwrap();
    let dst = t.dir("dst");
    let r = copy(&[t.path().join("src/tree")], &dst, CollisionPolicy::Fail, &mut Ui::default());
    assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
    assert_eq!(std::fs::read(dst.join("tree/a/b/deep.txt")).unwrap(), b"deep");
    assert_eq!(std::fs::read_link(dst.join("tree/link")).unwrap(), Path::new("top.txt"));
    assert_eq!(std::fs::read_link(dst.join("tree/dangling")).unwrap(), Path::new("/nonexistent"));
    assert!(std::fs::symlink_metadata(dst.join("tree/link")).unwrap().file_type().is_symlink());
}

#[test]
fn collision_asks_and_honours_each_answer() {
    let t = TempDir::new("coll");
    let srcs: Vec<_> = ["a", "b", "c"].iter().map(|n| t.file(format!("src/{n}"), b"new")).collect();
    let dst = t.dir("dst");
    for n in ["a", "b", "c"] {
        std::fs::write(dst.join(n), b"old").unwrap();
    }
    let mut ui = Ui { answers: vec![("skip", false), ("overwrite", false), ("rename", false)], ..Ui::default() };
    let r = copy(&srcs, &dst, CollisionPolicy::Ask, &mut ui);
    assert_eq!(r.state, OpState::Completed);
    assert_eq!(ui.asked.len(), 3);
    assert_eq!(ui.asked[0].kind, "collision");
    let opts: Vec<_> = ui.asked[0].options.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(
        opts,
        [
            "overwrite",
            "skip",
            "rename",
            "rename_existing",
            "cancel",
            "overwrite_older",
            "overwrite_newer",
            "overwrite_different_size",
            "overwrite_smaller",
            "overwrite_larger",
            "skip_identical"
        ]
    );
    let details = &ui.asked[0].message;
    assert!(details.contains("3 B") && details.contains("newer"), "the dialog explains sizes and age: {details}");
    assert_eq!(std::fs::read(dst.join("a")).unwrap(), b"old");
    assert_eq!(std::fs::read(dst.join("b")).unwrap(), b"new");
    assert_eq!(std::fs::read(dst.join("c")).unwrap(), b"old");
    assert_eq!(std::fs::read(dst.join("c (2)")).unwrap(), b"new");
    assert_eq!((r.copied, r.skipped), (2, 1));
}

#[test]
fn apply_to_rest_asks_only_once() {
    let t = TempDir::new("rest");
    let srcs: Vec<_> = ["a", "b", "c"].iter().map(|n| t.file(format!("src/{n}"), b"new")).collect();
    let dst = t.dir("dst");
    for n in ["a", "b", "c"] {
        std::fs::write(dst.join(n), b"old").unwrap();
    }
    let mut ui = Ui { answers: vec![("skip", true)], ..Ui::default() };
    let r = copy(&srcs, &dst, CollisionPolicy::Ask, &mut ui);
    assert_eq!(ui.asked.len(), 1);
    assert_eq!(r.skipped, 3);
}

#[test]
fn fail_policy_never_overwrites_and_rename_picks_a_free_name() {
    let t = TempDir::new("pol");
    let src = t.file("src/x.tar.gz", b"new");
    let dst = t.dir("dst");
    std::fs::write(dst.join("x.tar.gz"), b"old").unwrap();
    std::fs::write(dst.join("x (2).tar.gz"), b"old2").unwrap();
    let r = copy(std::slice::from_ref(&src), &dst, CollisionPolicy::Fail, &mut Ui::default());
    assert_eq!(r.state, OpState::Failed);
    assert_eq!(r.failed[0].1.code, ErrorCode::AlreadyExists);
    assert_eq!(std::fs::read(dst.join("x.tar.gz")).unwrap(), b"old");
    let r = copy(&[src], &dst, CollisionPolicy::Rename, &mut Ui::default());
    assert_eq!(r.state, OpState::Completed);
    assert_eq!(std::fs::read(dst.join("x (3).tar.gz")).unwrap(), b"new");
}

#[test]
fn copying_into_itself_or_onto_itself_is_refused_before_any_change() {
    let t = TempDir::new("self");
    let tree = t.dir("tree/sub");
    let e = plan_copy(&[t.path().join("tree")], &tree).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    let f = t.file("dir/f", b"x");
    let e = plan_copy(&[f], &t.path().join("dir")).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert_eq!(names(&t.path().join("tree")), ["sub"]);
}

#[test]
fn special_files_are_refused_and_the_rest_is_copied() {
    let t = TempDir::new("special");
    t.file("src/d/ok.txt", b"ok");
    std::os::unix::net::UnixListener::bind(t.path().join("src/d/sock")).unwrap();
    let dst = t.dir("dst");
    let r = copy(&[t.path().join("src/d")], &dst, CollisionPolicy::Fail, &mut Ui::default());
    assert_eq!(r.state, OpState::Partial);
    assert_eq!(r.failed.len(), 1);
    assert!(r.failed[0].0.ends_with("sock"));
    assert_eq!(std::fs::read(dst.join("d/ok.txt")).unwrap(), b"ok");
    assert!(!dst.join("d/sock").exists());
}

#[test]
fn cancel_before_start_changes_nothing_and_midway_is_partial() {
    let t = TempDir::new("cancel");
    let srcs: Vec<_> = (0..5).map(|i| t.file(format!("src/f{i}"), b"data")).collect();
    let dst = t.dir("dst");
    let mut ui = Ui::default();
    ui.cancel.store(true, Ordering::SeqCst);
    let r = copy(&srcs, &dst, CollisionPolicy::Fail, &mut ui);
    assert_eq!(r.state, OpState::Cancelled);
    assert!(names(&dst).is_empty());

    let mut ui = Ui { cancel_after_progress: Some(1), ..Ui::default() };
    let r = copy(&srcs, &dst, CollisionPolicy::Fail, &mut ui);
    assert_eq!(r.state, OpState::Partial);
    assert!(r.copied >= 1 && r.copied < 5, "copied {}", r.copied);
    assert!(names(&dst).iter().all(|n| n.starts_with('f')), "no staging leftovers: {:?}", names(&dst));
}

#[test]
fn a_source_changing_during_copy_is_not_published() {
    let t = TempDir::new("changing");
    let src = t.file("src/a", b"version 1");
    let dst = t.dir("dst");
    std::fs::write(dst.join("a"), b"original").unwrap();
    let s = src.clone();
    let mut ui = Ui {
        on_progress: Some(Box::new(move || {
            std::fs::OpenOptions::new().append(true).open(&s).unwrap();
            std::fs::write(&s, b"version 2, longer").unwrap();
        })),
        ..Ui::default()
    };
    let r = copy(&[src], &dst, CollisionPolicy::Overwrite, &mut ui);
    assert_eq!(r.state, OpState::Failed);
    assert_eq!(r.failed[0].1.code, ErrorCode::StaleGeneration);
    assert_eq!(std::fs::read(dst.join("a")).unwrap(), b"original", "the original stays until a verified commit");
    assert_eq!(names(&dst), ["a"]);
}

#[test]
fn mkdir_creates_once_and_validates_the_name() {
    let t = TempDir::new("mkdir");
    mkdir(&t.path().join("new")).unwrap();
    assert!(t.path().join("new").is_dir());
    assert_eq!(mkdir(&t.path().join("new")).unwrap_err().code, ErrorCode::AlreadyExists);
    assert_eq!(mkdir(&t.path().join("missing/new")).unwrap_err().code, ErrorCode::NotFound);
}

/// Source files `a..e` with mtime 1000 s; targets differ in age and size.
fn conditional_fixture() -> (TempDir, Vec<PathBuf>, PathBuf) {
    let t = TempDir::new("cond");
    let dst = t.dir("dst");
    let mut srcs = Vec::new();
    for (name, content) in [("older", "src"), ("newer", "src"), ("same", "src"), ("within", "src"), ("bigger", "src")] {
        let s = t.file(format!("src/{name}"), content.as_bytes());
        set_mtime(&s, 1000);
        srcs.push(s);
    }
    for (name, content, mtime) in
        [("older", "dst", 500), ("newer", "dst", 2000), ("same", "src", 1000), ("within", "dst", 999), ("bigger", "dst-big", 1000)]
    {
        std::fs::write(dst.join(name), content).unwrap();
        set_mtime(&dst.join(name), mtime);
    }
    (t, srcs, dst)
}

fn content(dst: &Path, name: &str) -> String {
    String::from_utf8(std::fs::read(dst.join(name)).unwrap()).unwrap()
}

#[test]
fn overwrite_older_replaces_only_older_targets_with_time_tolerance() {
    let (_t, srcs, dst) = conditional_fixture();
    let r = copy(&srcs, &dst, CollisionPolicy::OverwriteOlder, &mut Ui::default());
    assert_eq!(r.state, OpState::Completed);
    assert_eq!(content(&dst, "older"), "src");
    assert_eq!(content(&dst, "newer"), "dst");
    assert_eq!(content(&dst, "within"), "dst", "a target 1 s older is inside the 2 s tolerance");
    let r2 = {
        let (_t, srcs, dst) = conditional_fixture();
        let plan = plan_copy(&srcs, &dst).unwrap();
        let opts =
            CopyOptions { policy: CollisionPolicy::OverwriteOlder, mtime_tolerance_ns: 0, journal_dir: None, direct: false, no_symlinks: false };
        let r = run_copy(&plan, &opts, &mut Ui::default());
        assert_eq!(content(&dst, "within"), "src", "without tolerance 1 s counts as older");
        r
    };
    assert_eq!(r2.state, OpState::Completed);
}

#[test]
fn overwrite_newer_size_based_and_skip_identical_rules() {
    let (_t, srcs, dst) = conditional_fixture();
    copy(&srcs, &dst, CollisionPolicy::OverwriteNewer, &mut Ui::default());
    assert_eq!((content(&dst, "newer"), content(&dst, "older")), ("src".into(), "dst".into()));

    let (_t, srcs, dst) = conditional_fixture();
    copy(&srcs, &dst, CollisionPolicy::OverwriteDifferentSize, &mut Ui::default());
    assert_eq!((content(&dst, "bigger"), content(&dst, "older")), ("src".into(), "dst".into()));

    let (_t, srcs, dst) = conditional_fixture();
    copy(&srcs, &dst, CollisionPolicy::OverwriteLarger, &mut Ui::default());
    assert_eq!(content(&dst, "bigger"), "src");
    let (_t, srcs, dst) = conditional_fixture();
    copy(&srcs, &dst, CollisionPolicy::OverwriteSmaller, &mut Ui::default());
    assert_eq!(content(&dst, "bigger"), "dst-big");

    let (_t, srcs, dst) = conditional_fixture();
    let r = copy(&srcs, &dst, CollisionPolicy::SkipIdentical, &mut Ui::default());
    // Identity is by metadata (size + mtime within tolerance): `same` and `within` qualify even
    // though `within` differs in content. Content comparison is a post-v1.0 TODO (D-20).
    assert_eq!(r.skipped, 2, "`same` and `within` look identical by metadata");
    assert_eq!(r.failed.len(), 3, "different targets need a decision; a non-interactive run fails them");
    assert!(r.failed.iter().all(|(_, e)| e.code == ErrorCode::AlreadyExists));
}

#[test]
fn rename_existing_keeps_the_old_version_beside_the_new_one() {
    let t = TempDir::new("renex");
    let src = t.file("src/a.txt", b"new");
    let dst = t.dir("dst");
    std::fs::write(dst.join("a.txt"), b"old").unwrap();
    let r = copy(&[src], &dst, CollisionPolicy::RenameExisting, &mut Ui::default());
    assert_eq!(r.state, OpState::Completed);
    assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(), b"new");
    assert_eq!(std::fs::read(dst.join("a (old).txt")).unwrap(), b"old");
}

#[test]
fn a_conditional_answer_with_apply_to_rest_becomes_the_rule() {
    let (_t, srcs, dst) = conditional_fixture();
    let mut ui = Ui { answers: vec![("overwrite_older", true)], ..Ui::default() };
    let r = copy(&srcs, &dst, CollisionPolicy::Ask, &mut ui);
    assert_eq!(ui.asked.len(), 1);
    assert_eq!(r.state, OpState::Completed);
    assert_eq!((content(&dst, "older"), content(&dst, "newer")), ("src".into(), "dst".into()));
}

/// Pauses at the first checkpoint, records the wait, then resumes.
#[derive(Default)]
struct PausingUi {
    paused: bool,
    waits: usize,
    cancel_while_paused: bool,
    cancel: bool,
}

impl OpUi for PausingUi {
    fn decide(&mut self, req: &DecisionRequest) -> DecisionResponse {
        DecisionResponse { request_id: req.id, option: "cancel".into(), apply_to_rest: false }
    }
    fn progress(&mut self, _ev: &ProgressEvent) {}
    fn cancelled(&self) -> bool {
        self.cancel
    }
    fn paused(&self) -> bool {
        self.paused
    }
    fn wait_while_paused(&mut self) {
        self.waits += 1;
        self.paused = false;
        self.cancel = self.cancel_while_paused;
    }
}

#[test]
fn pause_holds_at_a_checkpoint_and_resume_or_cancel_follow() {
    let t = TempDir::new("pause");
    let srcs: Vec<_> = (0..3).map(|i| t.file(format!("src/f{i}"), b"data")).collect();
    let dst = t.dir("dst");
    let mut ui = PausingUi { paused: true, ..PausingUi::default() };
    let r = run_copy(&plan_copy(&srcs, &dst).unwrap(), &CopyOptions { policy: CollisionPolicy::Fail, ..CopyOptions::default() }, &mut ui);
    assert_eq!(ui.waits, 1);
    assert_eq!((r.state, r.copied), (OpState::Completed, 3));

    let dst2 = t.dir("dst2");
    let mut ui = PausingUi { paused: true, cancel_while_paused: true, ..PausingUi::default() };
    let r = run_copy(&plan_copy(&srcs, &dst2).unwrap(), &CopyOptions { policy: CollisionPolicy::Fail, ..CopyOptions::default() }, &mut ui);
    assert_eq!(r.state, OpState::Cancelled, "cancel while paused, nothing copied");
    assert!(names(&dst2).is_empty());
}

/// FC-ECO copy throughput (run manually: `cargo test --release -p filecraft-ops --test copy bench -- --ignored --nocapture`).
#[test]
#[ignore = "benchmark"]
fn bench_copy_large_file_vs_cp() {
    let t = TempDir::new("bench");
    let size = 512usize << 20;
    let src = t.file("src/big.bin", &vec![0xA5u8; size]);
    let dst = t.dir("dst");
    let t0 = std::time::Instant::now();
    let r = copy(std::slice::from_ref(&src), &dst, CollisionPolicy::Fail, &mut Ui::default());
    let ours = t0.elapsed();
    assert_eq!(r.state, OpState::Completed);
    let cp_dst = t.dir("cpdst");
    let t1 = std::time::Instant::now();
    assert!(std::process::Command::new("cp").arg(&src).arg(&cp_dst).status().unwrap().success());
    assert!(std::process::Command::new("sync").arg(cp_dst.join("big.bin")).status().unwrap().success());
    let cp = t1.elapsed();
    let mib = size as f64 / 1048576.0;
    println!(
        "BENCH copy 512 MiB: filecraft {:.0} MiB/s ({ours:?}, staging+fsync+verify) | cp+sync {:.0} MiB/s ({cp:?}) | ratio {:.0} %",
        mib / ours.as_secs_f64(),
        mib / cp.as_secs_f64(),
        100.0 * cp.as_secs_f64() / ours.as_secs_f64()
    );
}
