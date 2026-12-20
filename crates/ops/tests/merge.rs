//! F6 of a directory onto a directory of the same name merges them, like F5: files collide one by
//! one by the chosen rule, what moved is gone from the source, what did not stays there (D-54).
#![cfg(target_os = "linux")]

use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use filecraft_model::{DecisionRequest, DecisionResponse, ErrorCode, Location, OpState, ProgressEvent};
use filecraft_ops::{CollisionPolicy, CopyOptions, OpUi, Report, plan_copy, run_copy, run_move};
use filecraft_testkit::TempDir;

/// Answers in order (then cancels) and keeps the questions.
#[derive(Default)]
struct Ui {
    answers: Vec<(&'static str, bool)>,
    asked: Vec<String>,
    cancel_after: Option<u64>,
    done: u64,
}

impl OpUi for Ui {
    fn decide(&mut self, req: &DecisionRequest) -> DecisionResponse {
        let Some(Location::Local(p)) = &req.subject else { panic!("{:?}", req.subject) };
        self.asked.push(p.display_lossy());
        let (option, all) = if self.answers.is_empty() { ("cancel", false) } else { self.answers.remove(0) };
        DecisionResponse { request_id: req.id, option: option.into(), apply_to_rest: all }
    }
    fn progress(&mut self, ev: &ProgressEvent) {
        self.done = ev.done_items;
    }
    fn cancelled(&self) -> bool {
        self.cancel_after.is_some_and(|n| self.done >= n)
    }
}

fn mv(src: &Path, dst: &Path, policy: CollisionPolicy) -> Report {
    run_move(&[src.to_path_buf()], dst, &CopyOptions { policy, ..CopyOptions::default() }, &mut Ui::default()).unwrap()
}

/// `path=content` of every file (`path/` of an empty directory) below `dir`.
fn tree(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        entries.sort();
        for p in &entries {
            let rel = p.strip_prefix(root).unwrap().display().to_string();
            let m = std::fs::symlink_metadata(p).unwrap();
            if m.is_dir() {
                if std::fs::read_dir(p).unwrap().next().is_none() {
                    out.push(format!("{rel}/"));
                }
                walk(root, p, out);
            } else if m.is_symlink() {
                out.push(format!("{rel}->{}", std::fs::read_link(p).unwrap().display()));
            } else {
                out.push(format!("{rel}={}", std::fs::read_to_string(p).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out
}

fn fixture(at: &Path) -> PathBuf {
    for (p, c) in [("app/a.conf", "new a"), ("app/b.conf", "new b"), ("app/sub/deep/c", "new c"), ("app/sub/only", "o"), ("app/new/x", "x")] {
        let f = at.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, c).unwrap();
    }
    symlink("a.conf", at.join("app/link")).unwrap();
    at.join("app")
}

fn target(at: &Path) -> PathBuf {
    for (p, c) in [("app/a.conf", "old a"), ("app/keep", "k"), ("app/sub/deep/c", "old c")] {
        let f = at.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, c).unwrap();
    }
    at.to_path_buf()
}

/// One filesystem, and two.
fn places() -> [(TempDir, TempDir); 2] {
    let shm = Path::new("/dev/shm");
    let other = TempDir::new_in(shm, "merge-x");
    assert_ne!(std::fs::metadata(shm).unwrap().dev(), std::fs::metadata(std::env::temp_dir()).unwrap().dev());
    [(TempDir::new("merge-src"), TempDir::new("merge-dst")), (TempDir::new("merge-src"), other)]
}

#[test]
fn directories_merge_and_files_follow_the_rule() {
    for (s, d) in places() {
        let (src, dst) = (fixture(s.path()), target(d.path()));
        let r = mv(&src, &dst, CollisionPolicy::Overwrite);
        assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
        assert_eq!(
            tree(&dst),
            ["app/a.conf=new a", "app/b.conf=new b", "app/keep=k", "app/link->a.conf", "app/new/x=x", "app/sub/deep/c=new c", "app/sub/only=o"]
        );
        assert!(!src.exists(), "everything moved, the source is gone");
    }
}

#[test]
fn what_is_skipped_stays_in_the_source() {
    for (s, d) in places() {
        let (src, dst) = (fixture(s.path()), target(d.path()));
        let r = mv(&src, &dst, CollisionPolicy::Skip);
        assert_eq!((r.state, r.skipped, r.failed.len()), (OpState::Completed, 2, 0));
        assert_eq!(
            tree(&dst),
            ["app/a.conf=old a", "app/b.conf=new b", "app/keep=k", "app/link->a.conf", "app/new/x=x", "app/sub/deep/c=old c", "app/sub/only=o"]
        );
        assert_eq!(tree(s.path()), ["app/a.conf=new a", "app/sub/deep/c=new c"]);
    }
}

#[test]
fn without_a_rule_only_the_colliding_files_fail() {
    for (s, d) in places() {
        let (src, dst) = (fixture(s.path()), target(d.path()));
        let r = mv(&src, &dst, CollisionPolicy::Fail);
        assert_eq!(r.state, OpState::Partial);
        let failed: Vec<_> = r.failed.iter().map(|(p, e)| (p.strip_prefix(s.path()).unwrap().display().to_string(), e.code)).collect();
        assert_eq!(failed, [("app/a.conf".to_owned(), ErrorCode::AlreadyExists), ("app/sub/deep/c".to_owned(), ErrorCode::AlreadyExists)]);
        assert_eq!(tree(s.path()), ["app/a.conf=new a", "app/sub/deep/c=new c"]);
        assert!(tree(&dst).contains(&"app/a.conf=old a".to_owned()));
    }
}

#[test]
fn it_ends_up_like_a_copy() {
    for policy in [CollisionPolicy::Overwrite, CollisionPolicy::Skip, CollisionPolicy::Fail, CollisionPolicy::Rename, CollisionPolicy::RenameExisting]
    {
        let (a, b, c) = (TempDir::new("merge-a"), TempDir::new("merge-b"), TempDir::new("merge-c"));
        let src = fixture(a.path());
        let (copied, moved) = (target(b.path()), target(c.path()));
        run_copy(&plan_copy(std::slice::from_ref(&src), &copied).unwrap(), &CopyOptions { policy, ..CopyOptions::default() }, &mut Ui::default());
        mv(&src, &moved, policy);
        assert_eq!(tree(&copied), tree(&moved), "{policy:?}");
    }
}

#[test]
fn the_question_is_about_files_and_an_answer_can_hold_for_the_rest() {
    let (s, d) = (TempDir::new("merge-ask"), TempDir::new("merge-ask-d"));
    let (src, dst) = (fixture(s.path()), target(d.path()));
    let mut ui = Ui { answers: vec![("overwrite", true)], ..Ui::default() };
    let opts = CopyOptions { policy: CollisionPolicy::Ask, ..CopyOptions::default() };
    let r = run_move(std::slice::from_ref(&src), &dst, &opts, &mut ui).unwrap();
    assert_eq!(r.state, OpState::Completed);
    assert_eq!(ui.asked.len(), 1, "never about a directory, and once for all files: {:?}", ui.asked);
    assert!(ui.asked[0].contains("a.conf"), "{:?}", ui.asked);
    assert!(!src.exists());

    // Cancelled in the middle: every file is in exactly one place.
    let (s, d) = (TempDir::new("merge-stop"), TempDir::new("merge-stop-d"));
    let src = fixture(s.path());
    std::fs::create_dir_all(d.path().join("app/sub")).unwrap();
    let mut ui = Ui { cancel_after: Some(2), ..Ui::default() };
    let r = run_move(&[src], d.path(), &CopyOptions::default(), &mut ui).unwrap();
    assert_eq!(r.state, OpState::Partial);
    let files = |t: Vec<String>| t.into_iter().filter(|l| !l.ends_with('/')).count();
    assert_eq!(files(tree(s.path())) + files(tree(d.path())), 6);
    assert!(files(tree(s.path())) > 0 && files(tree(d.path())) > 0);
}

#[test]
fn only_real_directories_merge() {
    let (s, d) = (TempDir::new("merge-kind"), TempDir::new("merge-kind-d"));
    // The target is a link to a directory elsewhere: nothing goes through it.
    s.file("link/f", b"f");
    let elsewhere = d.dir("elsewhere");
    symlink(&elsewhere, d.path().join("link")).unwrap();
    // A file against a directory, both ways.
    s.file("fd", b"file");
    d.dir("fd");
    s.file("df/f", b"f");
    d.file("df", b"file");
    let sources: Vec<PathBuf> = ["link", "fd", "df"].iter().map(|n| s.path().join(n)).collect();
    let opts = CopyOptions { policy: CollisionPolicy::Overwrite, ..CopyOptions::default() };
    let before = (tree(s.path()), tree(d.path()));
    let r = run_move(&sources, d.path(), &opts, &mut Ui::default()).unwrap();
    assert_eq!((r.state, r.failed.len()), (OpState::Failed, 3), "{:?}", r.failed);
    assert_eq!((tree(s.path()), tree(d.path())), before);
}

#[test]
fn a_directory_inside_one_of_the_same_name_moves_up_without_losing_anything() {
    // dst/x/x → dst: the target is the parent of the source, and deeper again.
    let t = TempDir::new("merge-up");
    t.file("x/x/x/z", b"deep");
    t.file("x/x/a", b"middle a");
    t.file("x/x/z", b"middle z");
    t.file("x/top", b"top");
    let r = mv(&t.path().join("x/x"), t.path(), CollisionPolicy::Overwrite);
    assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
    assert_eq!(tree(t.path()), ["x/a=middle a", "x/top=top", "x/x/z=deep", "x/z=middle z"]);
}

#[test]
fn the_target_keeps_its_rights_and_an_empty_directory_is_merged_too() {
    let (s, d) = (TempDir::new("merge-mode"), TempDir::new("merge-mode-d"));
    s.file("www/i", b"i");
    s.dir("www/empty");
    d.dir("www/empty");
    std::fs::set_permissions(s.path().join("www"), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(d.path().join("www"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = mv(&s.path().join("www"), d.path(), CollisionPolicy::Fail);
    assert_eq!(r.state, OpState::Completed, "{:?}", r.failed);
    assert_eq!(std::fs::metadata(d.path().join("www")).unwrap().permissions().mode() & 0o777, 0o755);
    assert!(tree(s.path()).is_empty());
}
