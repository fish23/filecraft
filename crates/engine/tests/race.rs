//! AT-FC-AP-04B (review step 2, D-32): deterministic race injection between the policy check and
//! the I/O of every write operation in a restricted session. At the fault point
//! `engine.guarded` (after all checks, before any I/O) a hostile process swaps a checked
//! directory for a symlink to a directory outside the root. Whatever the operation then does,
//! nothing outside the root may be read, written, renamed or removed (sentinels unchanged).
//! Also B3 (overwrite through a swapped-in link) and B8 (pending grants pinned).
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_ops::race;
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

/// Clears this thread's race hooks at the end of a test (also on panic).
struct Hooks;

impl Drop for Hooks {
    fn drop(&mut self) {
        race::clear();
    }
}

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&e.execute_json(&req)).unwrap()
}

fn loc(p: &str) -> Value {
    json!({"kind": "local", "path": p})
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> =
        std::fs::read_dir(dir).map(|rd| rd.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

/// root `r/` = {src/{d/a.txt, x.txt, a.zip}, out/{m.txt, sub/f.txt}, out/Trash/}; outside `o/`.
struct Fx {
    t: TempDir,
    root: PathBuf,
}

impl Fx {
    fn new(tag: &str) -> Fx {
        let t = TempDir::new(tag);
        let root = t.dir("r");
        t.file("r/src/d/a.txt", b"A");
        t.file("r/src/x.txt", b"X");
        let mut w = fc_zip::Writer::new();
        w.add("inner.txt", b"I", fc_zip::Compression::Deflated).unwrap();
        t.file("r/src/a.zip", &w.finish().unwrap());
        t.file("r/out/m.txt", b"M");
        t.file("r/out/sub/f.txt", b"F");
        t.dir("r/out/Trash");
        Fx { t, root }
    }

    fn engine(&self, extra: &[&str]) -> Engine {
        let mut a: Vec<std::ffi::OsString> = vec!["--root".into(), self.root.clone().into()];
        a.extend(extra.iter().map(Into::into));
        let (args, _) = AccessArgs::extract(a).unwrap();
        let policy = AccessPolicy::resolve(&args, &self.root, LaunchKind::Local).unwrap().unwrap();
        Engine::new(Context::headless_cli().with_access(Arc::new(policy)).with_trash_dir(self.root.join("out/Trash")))
    }

    /// A directory outside the root with the given files.
    fn outside(&self, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let d = self.t.dir(format!("o/{name}"));
        for (f, c) in files {
            self.t.file(format!("o/{name}/{f}"), c);
        }
        d
    }

    /// At `engine.guarded`, `rel` (inside the root) becomes a symlink to `to`.
    fn swap_at_guard(&self, rel: &str, to: &Path) {
        let (at, to) = (self.root.join(rel), to.to_path_buf());
        race::set("engine.guarded", move || swap(&at, &to));
    }
}

fn swap(at: &Path, to: &Path) {
    let aside = at.with_extension("orig");
    std::fs::rename(at, aside).unwrap();
    std::os::unix::fs::symlink(to, at).unwrap();
}

const RW: &[&str] = &["--read-root", "src", "--write-root", "out"];

#[test]
fn copy_never_reads_outside_when_the_source_parent_is_swapped() {
    let _h = Hooks;
    let f = Fx::new("race-copy-src");
    let o = f.outside("src", &[("d/a.txt", b"SECRET")]);
    let mut e = f.engine(RW);
    f.swap_at_guard("src", &o);
    let _ = run(&mut e, "file.copy", json!({"sources": [loc("/src/d")], "dest": loc("/out")}));
    let copied = std::fs::read(f.root.join("out/d/a.txt")).unwrap_or_default();
    assert_ne!(copied, b"SECRET", "content from outside the root was copied in");
}

#[test]
fn copy_never_writes_outside_when_the_destination_is_swapped() {
    let _h = Hooks;
    let f = Fx::new("race-copy-dst");
    let o = f.outside("out", &[]);
    let mut e = f.engine(RW);
    f.swap_at_guard("out", &o);
    let _ = run(&mut e, "file.copy", json!({"sources": [loc("/src/x.txt")], "dest": loc("/out")}));
    assert!(names(&o).is_empty(), "written outside the root: {:?}", names(&o));
}

#[test]
fn move_never_writes_outside_when_the_destination_is_swapped() {
    let _h = Hooks;
    let f = Fx::new("race-move");
    let o = f.outside("sub", &[]);
    let mut e = f.engine(RW);
    f.swap_at_guard("out/sub", &o);
    let _ = run(&mut e, "file.move", json!({"sources": [loc("/out/m.txt")], "dest": loc("/out/sub")}));
    assert!(names(&o).is_empty(), "moved outside the root: {:?}", names(&o));
}

#[test]
fn delete_never_removes_outside_when_the_parent_is_swapped() {
    let _h = Hooks;
    let f = Fx::new("race-delete");
    let o = f.outside("sub", &[("f.txt", b"KEEP")]);
    let mut e = f.engine(RW);
    f.swap_at_guard("out/sub", &o);
    let _ = run(&mut e, "file.delete", json!({"sources": [loc("/out/sub/f.txt")], "confirm": true}));
    assert_eq!(std::fs::read(o.join("f.txt")).unwrap(), b"KEEP", "removed outside the root");
}

#[test]
fn trash_never_takes_from_outside_when_the_parent_is_swapped() {
    let _h = Hooks;
    let f = Fx::new("race-trash");
    let o = f.outside("sub", &[("f.txt", b"KEEP")]);
    let mut e = f.engine(RW);
    f.swap_at_guard("out/sub", &o);
    let _ = run(&mut e, "file.trash", json!({"sources": [loc("/out/sub/f.txt")]}));
    assert_eq!(std::fs::read(o.join("f.txt")).unwrap_or_default(), b"KEEP", "moved from outside the root into the trash");
}

#[test]
fn mkdir_never_creates_outside_when_the_parent_is_swapped() {
    let _h = Hooks;
    let f = Fx::new("race-mkdir");
    let o = f.outside("sub", &[]);
    let mut e = f.engine(RW);
    f.swap_at_guard("out/sub", &o);
    let _ = run(&mut e, "file.mkdir", json!({"parent": loc("/out/sub"), "name": "new"}));
    assert!(names(&o).is_empty(), "created outside the root: {:?}", names(&o));
}

#[test]
fn rename_never_renames_outside_when_the_parent_is_swapped() {
    let _h = Hooks;
    let f = Fx::new("race-rename");
    let o = f.outside("sub", &[("f.txt", b"KEEP")]);
    let mut e = f.engine(RW);
    f.swap_at_guard("out/sub", &o);
    let _ = run(&mut e, "file.rename", json!({"source": loc("/out/sub/f.txt"), "new_name": "g.txt"}));
    assert_eq!(names(&o), ["f.txt"], "renamed outside the root");
}

#[test]
fn multi_rename_never_renames_outside_when_the_directory_is_swapped() {
    let _h = Hooks;
    let f = Fx::new("race-mren");
    let o = f.outside("sub", &[("f.txt", b"KEEP")]);
    let mut e = f.engine(RW);
    assert_eq!(run(&mut e, "nav.goto", json!({"location": loc("/out/sub")}))["status"], "ok");
    let p = run(&mut e, "rename.preview", json!({"names": ["f.txt"], "spec": {"case": "upper"}}));
    assert_eq!(p["status"], "ok", "{p}");
    f.swap_at_guard("out/sub", &o);
    let _ = run(&mut e, "rename.apply", json!({"token": p["data"]["token"]}));
    assert_eq!(names(&o), ["f.txt"], "renamed outside the root");
}

#[test]
fn pack_never_writes_outside_when_the_destination_is_swapped() {
    let _h = Hooks;
    let f = Fx::new("race-pack");
    let o = f.outside("out", &[]);
    let mut e = f.engine(RW);
    f.swap_at_guard("out", &o);
    let _ = run(&mut e, "archive.pack", json!({"sources": [loc("/src/x.txt")], "dest": loc("/out"), "name": "p.zip"}));
    assert!(names(&o).is_empty(), "written outside the root: {:?}", names(&o));
}

#[test]
fn unpack_never_writes_outside_when_the_destination_is_swapped() {
    let _h = Hooks;
    let f = Fx::new("race-unpack");
    let o = f.outside("out", &[]);
    let mut e = f.engine(RW);
    f.swap_at_guard("out", &o);
    let _ = run(&mut e, "archive.unpack", json!({"source": loc("/src/a.zip"), "dest": loc("/out")}));
    assert!(names(&o).is_empty(), "written outside the root: {:?}", names(&o));
}

#[test]
fn a_streamed_write_never_publishes_outside_after_a_swap() {
    let f = Fx::new("race-write");
    let o = f.outside("sub", &[]);
    let mut e = f.engine(RW);
    let b = run(&mut e, "file.write_begin", json!({"location": loc("/out/sub/n.txt")}));
    assert_eq!(b["status"], "ok", "{b}");
    let h = b["data"]["handle"].clone();
    assert_eq!(run(&mut e, "file.write_chunk", json!({"handle": h, "text": "data"}))["status"], "ok");
    swap(&f.root.join("out/sub"), &o);
    let _ = run(&mut e, "file.write_commit", json!({"handle": h}));
    assert!(names(&o).is_empty(), "published outside the root: {:?}", names(&o));
}

// ------------------------------------------------------------------------------- B8

#[test]
fn a_materialised_pending_grant_is_pinned() {
    let f = Fx::new("race-pin");
    let mut e = f.engine(&["--write-root", "new/a"]);
    let r = run(&mut e, "file.mkdir", json!({"parent": loc("/new/a"), "name": "x"}));
    assert_eq!(r["status"], "ok", "first write materialises the grant: {r}");
    // The grant created at the first write is replaced by another directory.
    std::fs::rename(f.root.join("new/a"), f.root.join("new/a.old")).unwrap();
    std::fs::create_dir(f.root.join("new/a")).unwrap();
    let r = run(&mut e, "file.mkdir", json!({"parent": loc("/new/a"), "name": "y"}));
    assert_eq!(r["error"]["code"], "policy_denied", "a replaced grant is refused: {r}");
    assert!(!f.root.join("new/a/y").exists());
}

#[test]
fn the_existing_ancestor_of_a_pending_grant_is_pinned() {
    let f = Fx::new("race-pin-anc");
    f.t.dir("r/base");
    let mut e = f.engine(&["--write-root", "base/a/b"]);
    // Before the first write, the existing ancestor `base` is replaced.
    std::fs::rename(f.root.join("base"), f.root.join("base.old")).unwrap();
    std::fs::create_dir(f.root.join("base")).unwrap();
    let r = run(&mut e, "file.mkdir", json!({"parent": loc("/base/a/b"), "name": "z"}));
    assert_eq!(r["error"]["code"], "policy_denied", "a replaced ancestor is refused: {r}");
    assert!(!f.root.join("base/a").exists(), "nothing created under the replacement");
}
