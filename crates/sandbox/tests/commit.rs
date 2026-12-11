//! SB-T07 (FC-SB-07, §5a.3, §5a.6, D-18): Validate, Commit and Discard of the whole sandbox.
//! A commit makes the base what the sandbox shows (renames as renames, deletions into the
//! trash), refuses conflicts without changing anything, never reports an incomplete commit as
//! done, and resumes after a crash; a discard removes the overlay and never touches the base.
#![cfg(target_os = "linux")]

mod common;

use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Fx, create, digest, fixture, overwrite, raw, v, write};
use filecraft_model::{EntryKind, ErrorCode, FcError, RawPath, SandboxId};
use filecraft_sandbox::{CommitEnv, Mode, Sandbox, State, Store, VPath};

/// The trash and write scope of a test session.
struct Env {
    trash: PathBuf,
    trashed: Vec<String>,
    fail_trash_at: Option<usize>,
    deny: Vec<&'static str>,
    no_trash: bool,
}

impl Env {
    fn new(fx: &Fx) -> Env {
        let trash = fx.tmp.path().join("trash");
        std::fs::create_dir_all(&trash).unwrap();
        Env { trash, trashed: Vec::new(), fail_trash_at: None, deny: Vec::new(), no_trash: false }
    }
}

impl CommitEnv for Env {
    fn may_write(&self, rel: &VPath, _removes: bool) -> Result<(), FcError> {
        let r = String::from_utf8_lossy(rel.as_bytes());
        if self.deny.iter().any(|d| r == *d || r.starts_with(&format!("{d}/"))) {
            return Err(FcError::new(ErrorCode::PolicyDenied, "outside the write scope"));
        }
        Ok(())
    }

    fn can_trash(&self) -> Result<(), FcError> {
        if self.no_trash { Err(FcError::new(ErrorCode::TrashUnavailable, "no trash here")) } else { Ok(()) }
    }

    fn trash(&mut self, path: &RawPath) -> Result<(), FcError> {
        if self.fail_trash_at == Some(self.trashed.len()) {
            self.fail_trash_at = None;
            return Err(FcError::new(ErrorCode::PermissionDenied, "the trash refused"));
        }
        let p = Path::new(std::str::from_utf8(path.as_bytes()).unwrap());
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        std::fs::rename(p, self.trash.join(format!("{}-{name}", self.trashed.len()))).unwrap();
        self.trashed.push(name);
        Ok(())
    }
}

/// What a tree shows: per relative path `dir` or the file's content.
fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let m = std::fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                out.insert(rel, "dir".into());
                walk(root, &p, out);
            } else {
                out.insert(rel, String::from_utf8_lossy(&std::fs::read(&p).unwrap()).into_owned());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// What the sandbox shows, in the same form.
fn view(sb: &Sandbox) -> BTreeMap<String, String> {
    fn walk(sb: &Sandbox, dir: &VPath, out: &mut BTreeMap<String, String>) {
        for e in sb.list(dir).unwrap() {
            let p = dir.join(e.name.as_bytes()).unwrap();
            let rel = String::from_utf8_lossy(p.as_bytes()).into_owned();
            if e.kind == EntryKind::Dir {
                out.insert(rel, "dir".into());
                walk(sb, &p, out);
            } else {
                let mut s = Vec::new();
                sb.open_read(&p).unwrap().read_to_end(&mut s).unwrap();
                out.insert(rel, String::from_utf8_lossy(&s).into_owned());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(sb, &VPath::root(), &mut out);
    out
}

fn ino(p: &Path) -> u64 {
    std::fs::symlink_metadata(p).unwrap().ino()
}

/// Closes the writer and returns what it showed.
fn closed(sb: Sandbox) -> (SandboxId, BTreeMap<String, String>, u64) {
    let (id, shown, g) = (sb.id(), view(&sb), sb.generation());
    sb.close().unwrap();
    (id, shown, g)
}

/// Every kind of change, renames inside renames, a directory deleted after a child moved out.
fn busy_sandbox(fx: &Fx) -> Sandbox {
    let mut sb = create(fx);
    write(&mut sb, "new.txt", b"new");
    sb.create_dir(&v("made")).unwrap();
    write(&mut sb, "made/inner.txt", b"inner");
    overwrite(&mut sb, "keep.txt", b"kept and changed");
    sb.remove(&v("a-link.txt")).unwrap();
    sb.remove(&v("empty")).unwrap();
    sb.rename(&v("a.txt"), &v("made/a.txt")).unwrap();
    sb.rename(&v("docs"), &v("documents")).unwrap();
    sb.rename(&v("documents/readme.md"), &v("readme.md")).unwrap();
    write(&mut sb, "documents/deep/new.bin", b"deep new");
    overwrite(&mut sb, "documents/deep/x.bin", b"x changed");
    sb
}

#[test]
fn a_commit_makes_the_base_what_the_sandbox_shows() {
    let fx = fixture("sbc-all");
    let docs_ino = ino(&fx.base.join("docs"));
    let readme_ino = ino(&fx.base.join("docs/readme.md"));
    let (id, shown, g) = closed(busy_sandbox(&fx));
    let mut review = fx.store.review(id).unwrap();
    assert_eq!(fx.store.info(id).unwrap().state, State::Review);
    let mut env = Env::new(&fx);
    let val = review.validate(&env).unwrap();
    assert!(val.ok(), "{:?}", val.conflicts);
    assert_eq!(val.generation, g);
    let report = review.commit(g, &mut env).unwrap();
    assert_eq!(report.state, State::Committed);
    assert_eq!(report.done, report.steps);
    assert!(!report.resumed);
    assert_eq!(tree(&fx.base), shown, "the base is what the sandbox showed, nothing else (no staging debris)");
    assert_eq!(ino(&fx.base.join("documents")), docs_ino, "a renamed directory is renamed, not copied");
    assert_eq!(ino(&fx.base.join("readme.md")), readme_ino);
    let mut trashed = env.trashed.clone();
    trashed.sort();
    assert_eq!(trashed, ["a-link.txt", "empty"], "deletions go to the trash (D-18)");
    drop(review);
    assert_eq!(fx.store.info(id).unwrap().state, State::Committed);
    assert_eq!(fx.store.open_sandbox(id, Mode::Write).err().unwrap().code, ErrorCode::InvalidTransition);
    assert_eq!(fx.store.review(id).err().unwrap().code, ErrorCode::InvalidTransition);
}

#[test]
fn swaps_and_cycles_commit_without_losing_anything() {
    let fx = fixture("sbc-swap");
    let mut sb = create(&fx);
    sb.rename_batch(&[(v("docs"), v("d2")), (v("a.txt"), v("docs")), (v("keep.txt"), v("a.txt"))]).unwrap();
    sb.rename_batch(&[(v("d2/readme.md"), v("d2/deep/x.bin")), (v("d2/deep/x.bin"), v("d2/readme.md"))]).unwrap();
    let (id, shown, g) = closed(sb);
    let mut review = fx.store.review(id).unwrap();
    review.commit(g, &mut Env::new(&fx)).unwrap();
    assert_eq!(tree(&fx.base), shown);
}

#[test]
fn modified_files_keep_the_sandbox_mode_and_time() {
    let fx = fixture("sbc-meta");
    let mut sb = create(&fx);
    let opts = filecraft_sandbox::WriteOptions { mode: 0o640, mtime_ns: Some(1_600_000_000_000_000_000), replace: true, size_hint: None };
    sb.write_file(&v("keep.txt"), &mut &b"meta"[..], &opts).unwrap();
    let (id, _, g) = closed(sb);
    fx.store.review(id).unwrap().commit(g, &mut Env::new(&fx)).unwrap();
    let m = std::fs::metadata(fx.base.join("keep.txt")).unwrap();
    assert_eq!((m.mode() & 0o7777, m.mtime()), (0o640, 1_600_000_000));
}

fn conflict_codes(fx: &Fx, id: SandboxId) -> Vec<(String, String)> {
    let review = fx.store.review(id).unwrap();
    let val = review.validate(&Env::new(fx)).unwrap();
    review.close().unwrap();
    let mut c: Vec<(String, String)> =
        val.conflicts.iter().map(|c| (c.code.to_owned(), String::from_utf8_lossy(c.path.as_bytes()).into_owned())).collect();
    c.sort();
    c
}

#[test]
fn conflicts_are_refused_and_change_nothing() {
    let fx = fixture("sbc-conflict");
    let mut sb = create(&fx);
    overwrite(&mut sb, "keep.txt", b"sandbox version");
    write(&mut sb, "new.txt", b"sandbox new");
    sb.rename(&v("a.txt"), &v("b.txt")).unwrap();
    let (id, _, g) = closed(sb);
    // Meanwhile, in the base: the same file edited, the new name taken, a source deleted.
    std::fs::write(fx.base.join("keep.txt"), b"edited outside the sandbox").unwrap();
    std::fs::write(fx.base.join("new.txt"), b"made outside").unwrap();
    std::fs::remove_file(fx.base.join("a.txt")).unwrap();
    assert_eq!(
        conflict_codes(&fx, id),
        [("base_changed".into(), "keep.txt".into()), ("base_missing".into(), "a.txt".into()), ("target_exists".into(), "new.txt".into())]
    );
    let before = digest(&fx.base);
    let mut review = fx.store.review(id).unwrap();
    let e = review.commit(g, &mut Env::new(&fx)).unwrap_err();
    assert_eq!(e.code, ErrorCode::Conflict);
    assert_eq!(e.details["conflicts"].as_array().map(Vec::len), Some(3), "{e:?}");
    assert_eq!(digest(&fx.base), before, "nothing changed");
    assert_eq!(fx.store.info(id).unwrap().state, State::Review, "COMMITTING → REVIEW before the first change");
    review.close().unwrap();
    assert_eq!(fx.store.info(id).unwrap().state, State::Closed);
    fx.store.open_sandbox(id, Mode::Write).unwrap().close().unwrap();
}

#[test]
fn unrelated_base_changes_are_no_conflict_and_survive() {
    let fx = fixture("sbc-unrelated");
    let mut sb = create(&fx);
    sb.rename(&v("docs"), &v("documents")).unwrap();
    let (id, _, g) = closed(sb);
    std::fs::write(fx.base.join("other.txt"), b"someone else").unwrap();
    std::fs::write(fx.base.join("docs/readme.md"), b"# edited, untouched by the sandbox").unwrap();
    assert!(conflict_codes(&fx, id).is_empty());
    fx.store.review(id).unwrap().commit(g, &mut Env::new(&fx)).unwrap();
    assert_eq!(std::fs::read(fx.base.join("other.txt")).unwrap(), b"someone else");
    assert_eq!(std::fs::read(fx.base.join("documents/readme.md")).unwrap(), b"# edited, untouched by the sandbox");
}

#[test]
fn the_write_scope_and_the_trash_are_checked_before_anything_changes() {
    let fx = fixture("sbc-scope");
    let mut sb = create(&fx);
    sb.rename(&v("docs/readme.md"), &v("docs/read.md")).unwrap();
    write(&mut sb, "ok.txt", b"fine");
    sb.remove(&v("keep.txt")).unwrap();
    let (id, _, g) = closed(sb);
    let before = digest(&fx.base);
    let mut env = Env::new(&fx);
    env.deny = vec!["docs"];
    env.no_trash = true;
    let mut review = fx.store.review(id).unwrap();
    let val = review.validate(&env).unwrap();
    let mut codes: Vec<(&str, String)> = val.conflicts.iter().map(|c| (c.code, String::from_utf8_lossy(c.path.as_bytes()).into_owned())).collect();
    codes.sort();
    codes.dedup();
    assert_eq!(
        codes,
        [("policy_denied", "docs/read.md".to_owned()), ("policy_denied", "docs/readme.md".to_owned()), ("trash_unavailable", "keep.txt".to_owned())]
    );
    assert_eq!(review.commit(g, &mut env).unwrap_err().code, ErrorCode::Conflict);
    assert_eq!(digest(&fx.base), before);
}

#[test]
fn review_and_writer_exclude_each_other_and_generations_are_checked() {
    let fx = fixture("sbc-states");
    let mut sb = create(&fx);
    write(&mut sb, "n.txt", b"1");
    let id = sb.id();
    assert_eq!(fx.store.review(id).err().unwrap().code, ErrorCode::Busy, "ACTIVE → REVIEW is forbidden");
    let g = sb.generation();
    // A writer that never closed (crash): the review recovers its journal first.
    drop(sb);
    assert_eq!(fx.store.info(id).unwrap().state, State::Active);
    let mut review = fx.store.review(id).unwrap();
    assert_eq!(review.sandbox().generation(), g);
    assert_eq!(fx.store.open_sandbox(id, Mode::Write).err().unwrap().code, ErrorCode::Busy, "no writer during a review");
    let before = digest(&fx.base);
    assert_eq!(review.commit(g + 1, &mut Env::new(&fx)).unwrap_err().code, ErrorCode::StaleGeneration);
    assert_eq!(review.commit(g - 1, &mut Env::new(&fx)).unwrap_err().code, ErrorCode::StaleGeneration);
    assert_eq!(digest(&fx.base), before);
    drop(review);
    assert_eq!(fx.store.info(id).unwrap().state, State::Closed, "dropping a review closes it");
    let mut sb = fx.store.open_sandbox(id, Mode::Write).unwrap();
    write(&mut sb, "m.txt", b"2");
    let (_, shown, g2) = closed(sb);
    assert!(g2 > g);
    let report = fx.store.review(id).unwrap().commit(g2, &mut Env::new(&fx)).unwrap();
    assert_eq!(report.counts.created, 2);
    assert_eq!(tree(&fx.base), shown);
}

#[test]
fn an_empty_commit_changes_nothing() {
    let fx = fixture("sbc-empty");
    let (id, _, g) = closed(create(&fx));
    let before = digest(&fx.base);
    let r = fx.store.review(id).unwrap().commit(g, &mut Env::new(&fx)).unwrap();
    assert_eq!((r.steps, r.state), (0, State::Committed));
    assert_eq!(digest(&fx.base), before);
}

#[test]
fn a_discard_removes_the_overlay_and_never_the_base() {
    let fx = fixture("sbc-discard");
    let mut sb = create(&fx);
    write(&mut sb, "big.bin", &vec![1u8; 1 << 20]);
    sb.remove(&v("docs")).unwrap();
    let (id, _, _) = closed(sb);
    let before = digest(&fx.base);
    fx.store.review(id).unwrap().discard().unwrap();
    assert_eq!(digest(&fx.base), before);
    let info = fx.store.info(id).unwrap();
    assert_eq!((info.state, info.generation), (State::Discarded, 0));
    let dir = fx.store.path().join(id.as_hex());
    assert!(std::fs::read_dir(dir.join("blobs")).map_or(true, |d| d.count() == 0), "overlay data gone");
    assert!(!dir.join("journal/00000001.jsonl").exists());
    assert!(info.used < 64 << 10, "{}", info.used);
    assert_eq!(fx.store.open_sandbox(id, Mode::Read).err().unwrap().code, ErrorCode::InvalidTransition);
    assert_eq!(fx.store.review(id).err().unwrap().code, ErrorCode::InvalidTransition);
}

#[test]
fn a_failure_before_the_first_change_returns_to_review() {
    let fx = fixture("sbc-fail0");
    let mut sb = create(&fx);
    sb.remove(&v("keep.txt")).unwrap();
    let (id, _, g) = closed(sb);
    let before = digest(&fx.base);
    let mut env = Env::new(&fx);
    env.fail_trash_at = Some(0);
    let mut review = fx.store.review(id).unwrap();
    assert_eq!(review.commit(g, &mut env).unwrap_err().code, ErrorCode::PermissionDenied);
    assert_eq!(digest(&fx.base), before);
    assert_eq!(fx.store.info(id).unwrap().state, State::Review);
    review.close().unwrap();
    assert_eq!(fx.store.info(id).unwrap().state, State::Closed);
}

#[test]
fn a_failure_after_the_first_change_is_never_success_and_recovers() {
    let fx = fixture("sbc-fail1");
    let mut sb = busy_sandbox(&fx);
    sb.remove(&v("keep.txt")).unwrap();
    let (id, shown, g) = closed(sb);
    let mut env = Env::new(&fx);
    env.fail_trash_at = Some(1);
    let mut review = fx.store.review(id).unwrap();
    let e = review.commit(g, &mut env).unwrap_err();
    assert_eq!(e.code, ErrorCode::PermissionDenied, "the cause, not success");
    assert!(e.details["done"].as_u64().unwrap() >= 1, "{e:?}");
    drop(review);
    assert_eq!(fx.store.info(id).unwrap().state, State::RecoveryRequired);
    assert_eq!(fx.store.open_sandbox(id, Mode::Write).err().unwrap().code, ErrorCode::RecoveryRequired);
    assert_eq!(fx.store.review(id).err().unwrap().code, ErrorCode::RecoveryRequired);
    let r = fx.store.recover(id, &mut env).unwrap();
    assert!(r.resumed);
    assert_eq!((r.state, r.done), (State::Committed, r.steps));
    assert_eq!(tree(&fx.base), shown);
    let mut trashed = env.trashed.clone();
    trashed.sort();
    assert_eq!(trashed, ["a-link.txt", "empty", "keep.txt"]);
}

// --- crashes (real aborts of a child process) ---------------------------------------------------

const CHILD: &str = "FC_SANDBOX_COMMIT_CHILD";

#[test]
#[ignore = "child process of the commit crash tests"]
fn commit_child() {
    let Ok(spec) = std::env::var(CHILD) else { return };
    let mut it = spec.split('|');
    let (store, id, trash) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
    let store = Store::open(Path::new(store)).unwrap();
    let id = SandboxId::parse(id).unwrap();
    let g = store.info(id).unwrap().generation;
    let mut env = Env { trash: PathBuf::from(trash), trashed: Vec::new(), fail_trash_at: None, deny: Vec::new(), no_trash: false };
    store.review(id).unwrap().commit(g, &mut env).unwrap();
    std::process::abort();
}

fn crash_commit(fx: &Fx, id: SandboxId, at: &str) {
    let trash = fx.tmp.path().join("trash");
    std::fs::create_dir_all(&trash).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["commit_child", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env(CHILD, format!("{}|{}|{}", fx.store.path().display(), id.as_hex(), trash.display()))
        .env("FILECRAFT_CRASH_AT", at)
        .status()
        .unwrap();
    assert!(!status.success(), "the child must die at {at}");
}

#[test]
fn a_crash_in_the_middle_of_a_commit_is_resumed() {
    let fx = fixture("sbc-crash-mid");
    let (id, shown, _) = closed(busy_sandbox(&fx));
    crash_commit(&fx, id, "sandbox.commit_step1");
    assert_eq!(fx.store.info(id).unwrap().state, State::Committing, "the crash left COMMITTING");
    assert_ne!(tree(&fx.base), shown, "half done");
    assert_eq!(fx.store.open_sandbox(id, Mode::Write).err().unwrap().code, ErrorCode::RecoveryRequired);
    assert_eq!(fx.store.review(id).err().unwrap().code, ErrorCode::RecoveryRequired);
    assert_eq!(fx.store.info(id).unwrap().state, State::RecoveryRequired, "COMMITTING after a crash → RECOVERY_REQUIRED");
    let mut env = Env::new(&fx);
    let r = fx.store.recover(id, &mut env).unwrap();
    assert!(r.resumed);
    assert_eq!(r.state, State::Committed);
    assert_eq!(tree(&fx.base), shown);
}

#[test]
fn a_crash_before_the_first_change_leaves_the_base_and_the_sandbox() {
    let fx = fixture("sbc-crash-early");
    let (id, shown, g) = closed(busy_sandbox(&fx));
    let before = digest(&fx.base);
    crash_commit(&fx, id, "sandbox.commit_planned");
    assert_eq!(fx.store.info(id).unwrap().state, State::Committing);
    let r = fx.store.recover(id, &mut Env::new(&fx)).unwrap();
    assert!(!r.resumed);
    assert_eq!((r.state, r.done), (State::Closed, 0));
    assert_eq!(digest(&fx.base), before, "RECOVERY_REQUIRED → REVIEW: the original was not changed");
    let sb = fx.store.open_sandbox(id, Mode::Write).unwrap();
    assert_eq!((sb.generation(), view(&sb)), (g, shown), "the sandbox goes on");
}

#[test]
fn the_store_is_never_inside_the_committed_base() {
    let fx = fixture("sbc-store");
    let (id, _, g) = closed(busy_sandbox(&fx));
    fx.store.review(id).unwrap().commit(g, &mut Env::new(&fx)).unwrap();
    assert!(!fx.store.path().starts_with(&fx.base));
    assert!(tree(&fx.base).keys().all(|k| !k.contains("filecraft")), "{:?}", tree(&fx.base).keys());
    let _ = raw(&fx.base);
}
