//! FC.05 through the command catalog (FC-VFS-01, FC-MCP-03, FC-VFS-04): entering archives,
//! going back, copying out with collision rules, read-only refusals, roots for automation.

use std::time::{Duration, Instant};

use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(engine: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&engine.execute_json(&req)).unwrap()
}

fn ok(engine: &mut Engine, command: &str, params: Value) -> Value {
    let v = run(engine, command, params);
    assert!(v["status"] == "ok" || v["status"] == "accepted", "{command}: {v}");
    v["data"].clone()
}

fn code(v: &Value) -> String {
    v["error"]["code"].as_str().unwrap_or("<ok>").to_owned()
}

fn loc(p: &std::path::Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

fn names(e: &mut Engine, panel: &str) -> Vec<String> {
    ok(e, "nav.list", json!({"target": {"panel": panel}}))["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["name"].as_str().unwrap().to_owned())
        .collect()
}

fn tab(e: &mut Engine, panel: usize) -> Value {
    ok(e, "session.inspect", json!({}))["panels"][panel]["tabs"][0].clone()
}

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = fc_zip::Writer::new();
    for (n, d) in entries {
        w.add(n, d, fc_zip::Compression::Deflated).unwrap();
    }
    w.finish().unwrap()
}

/// Left: `a/` holding `s.zip` (dir/b.txt, dir/c.txt, top.txt, in.zip/inner.txt); right: `b/`.
fn fixture(ctx: Context) -> (TempDir, Engine) {
    let t = TempDir::new("earch");
    let inner = zip(&[("inner.txt", b"deep")]);
    t.file("a/s.zip", &zip(&[("dir/b.txt", b"beta"), ("dir/c.txt", b"gamma"), ("top.txt", b"top"), ("in.zip", &inner)]));
    t.dir("b");
    t.dir("spool");
    t.dir("journal");
    let mut e = Engine::new(ctx.with_spool_dir(t.path().join("spool")).with_journal_dir(t.path().join("journal")));
    ok(&mut e, "nav.goto", json!({"target": {"panel": "right"}, "location": loc(&t.path().join("b"))}));
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(&t.path().join("a"))}));
    (t, e)
}

#[test]
fn enter_an_archive_walk_it_and_come_back() {
    let (_t, mut e) = fixture(Context::headless_cli().with_parent_row(true));
    ok(&mut e, "cursor.set", json!({"name": "s.zip"}));
    ok(&mut e, "nav.enter", json!({}));
    let tb = tab(&mut e, 0);
    assert_eq!(tb["location"]["kind"], "archive", "{tb}");
    let mut n = names(&mut e, "left");
    n.sort();
    assert_eq!(n, ["dir", "in.zip", "top.txt"]);
    ok(&mut e, "cursor.set", json!({"name": "in.zip"}));
    ok(&mut e, "nav.enter", json!({}));
    assert_eq!(names(&mut e, "left"), ["inner.txt"], "a nested archive opens the same way");
    ok(&mut e, "cursor.set", json!({"name": ".."}));
    ok(&mut e, "nav.enter", json!({}));
    assert_eq!(tab(&mut e, 0)["cursor"], "in.zip", "`..` leaves the nested archive onto it");
    ok(&mut e, "nav.parent", json!({}));
    let tb = tab(&mut e, 0);
    assert_eq!(tb["location"]["kind"], "local");
    assert_eq!(tb["cursor"], "s.zip", "back in the directory, the cursor is on the archive");
}

#[test]
fn copy_out_of_an_archive_headless_with_collision_policy() {
    let (t, mut e) = fixture(Context::headless_cli());
    ok(&mut e, "cursor.set", json!({"name": "s.zip"}));
    ok(&mut e, "nav.enter", json!({}));
    ok(&mut e, "selection.toggle", json!({"name": "dir"}));
    ok(&mut e, "selection.toggle", json!({"name": "top.txt"}));
    let r = ok(&mut e, "file.copy", json!({}));
    assert_eq!(r["state"], "completed", "{r}");
    assert_eq!(std::fs::read(t.path().join("b/dir/c.txt")).unwrap(), b"gamma");
    assert_eq!(std::fs::read(t.path().join("b/top.txt")).unwrap(), b"top");
    std::fs::write(t.path().join("b/top.txt"), b"mine").unwrap();
    let v = run(&mut e, "file.copy", json!({"on_collision": "skip"}));
    assert_eq!(std::fs::read(t.path().join("b/top.txt")).unwrap(), b"mine", "skip keeps the target: {v}");
    let leftovers: Vec<_> = std::fs::read_dir(t.path().join("b"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|d| d.file_name().to_string_lossy().starts_with(".filecraft-extract"))
        .collect();
    assert!(leftovers.is_empty(), "the staging directory is gone");
}

#[test]
fn copy_out_on_the_desktop_asks_about_collisions() {
    let (t, mut e) = fixture(Context::desktop().with_trash_dir(std::env::temp_dir().join("fc-unused-trash")));
    let pump = |e: &mut Engine, done: &mut dyn FnMut(&mut Engine) -> bool| {
        let start = Instant::now();
        loop {
            e.pump();
            if done(e) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let idle = |e: &mut Engine| ok(e, "session.inspect", json!({}))["panels"].as_array().unwrap().iter().all(|p| p["tabs"][0]["loading"] == false);
    pump(&mut e, &mut |e| idle(e));
    ok(&mut e, "cursor.set", json!({"name": "s.zip"}));
    ok(&mut e, "nav.enter", json!({}));
    pump(&mut e, &mut |e| idle(e));
    std::fs::write(t.path().join("b/top.txt"), b"mine").unwrap();
    ok(&mut e, "cursor.set", json!({"name": "top.txt"}));
    let id = ok(&mut e, "file.copy", json!({}))["operation_id"].as_u64().unwrap();
    let mut decision = Value::Null;
    pump(&mut e, &mut |e| {
        decision = ok(e, "operation.status", json!({"id": id}))["decision"].clone();
        !decision.is_null()
    });
    ok(&mut e, "operation.resolve_collision", json!({"id": id, "request_id": decision["id"], "option": "overwrite"}));
    pump(&mut e, &mut |e| ok(e, "operation.status", json!({"id": id}))["state"] == "completed");
    assert_eq!(std::fs::read(t.path().join("b/top.txt")).unwrap(), b"top");
}

#[test]
fn archives_are_read_only_with_a_clear_code() {
    let (t, mut e) = fixture(Context::headless_cli());
    ok(&mut e, "cursor.set", json!({"name": "s.zip"}));
    ok(&mut e, "nav.enter", json!({}));
    ok(&mut e, "cursor.set", json!({"name": "top.txt"}));
    assert_eq!(code(&run(&mut e, "file.mkdir", json!({"name": "x"}))), "unsupported");
    assert_eq!(code(&run(&mut e, "file.trash", json!({}))), "unsupported");
    assert_eq!(code(&run(&mut e, "file.delete", json!({"confirm": true}))), "unsupported");
    assert_eq!(code(&run(&mut e, "file.move", json!({}))), "unsupported");
    assert_eq!(code(&run(&mut e, "file.rename", json!({"new_name": "y"}))), "unsupported");
    ok(&mut e, "panel.focus", json!({"panel": "right"}));
    let into = json!({"kind": "archive", "container": loc(&t.path().join("a/s.zip")), "entry": "/"});
    t.file("b/f.txt", b"f");
    ok(&mut e, "nav.refresh", json!({"target": {"panel": "right"}}));
    ok(&mut e, "cursor.set", json!({"target": {"panel": "right"}, "name": "f.txt"}));
    assert_eq!(
        code(&run(&mut e, "file.copy", json!({"target": {"panel": "right"}, "dest": into}))),
        "unsupported",
        "nothing is written into an archive"
    );
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn automation_reads_archives_inside_its_roots_like_a_user() {
    // Review P4: automation is an access policy (virtual paths, one validator).
    let t = TempDir::new("earchauto");
    t.file("root/in/s.zip", &zip(&[("x.txt", b"x")]));
    t.file("root/other/o.zip", &zip(&[("y.txt", b"y")]));
    let ctx = automation(&t.path().join("root"), &["--read-root", "in"]).with_spool_dir(t.dir("spool"));
    let mut e = Engine::new(ctx);
    let inside = json!({"kind": "archive", "container": {"kind": "local", "path": "/in/s.zip"}, "entry": "/"});
    ok(&mut e, "nav.goto", json!({"location": inside}));
    assert_eq!(names(&mut e, "left"), ["x.txt"]);
    let outside = json!({"kind": "archive", "container": {"kind": "local", "path": "/other/o.zip"}, "entry": "/"});
    assert_eq!(code(&run(&mut e, "nav.goto", json!({"location": outside}))), "policy_denied");
}

#[test]
fn the_viewer_task_reads_archive_entries() {
    let (t, e) = fixture(Context::desktop());
    let entry = filecraft_model::Location::Archive {
        container: Box::new(filecraft_model::Location::Local(filecraft_platform::path_to_raw(&t.path().join("a/s.zip")))),
        entry: filecraft_model::RawPath::from_bytes(b"/dir/b.txt".to_vec()),
    };
    let (bytes, truncated) = e.read_task(entry.clone(), 1024)().unwrap();
    assert_eq!((bytes.as_slice(), truncated), (&b"beta"[..], false));
    let (bytes, truncated) = e.read_task(entry, 2)().unwrap();
    assert_eq!((bytes.as_slice(), truncated), (&b"be"[..], true));
}

#[test]
fn pack_and_unpack_through_commands() {
    let (t, mut e) = fixture(Context::headless_cli());
    t.file("a/proj/x.txt", b"x");
    t.file("a/proj/d/y.txt", b"y");
    ok(&mut e, "nav.refresh", json!({}));
    ok(&mut e, "cursor.set", json!({"name": "proj"}));
    let r = ok(&mut e, "archive.pack", json!({"name": "proj.tar.gz"}));
    assert_eq!(r["state"], "completed", "{r}");
    assert!(t.path().join("b/proj.tar.gz").is_file(), "packed into the other panel");
    assert_eq!(code(&run(&mut e, "archive.pack", json!({"name": "proj.tar.gz"}))), "already_exists");
    assert_eq!(code(&run(&mut e, "archive.pack", json!({"name": "proj.rar"}))), "invalid_params");
    // Unpack from the right panel back into the left one, into a subdirectory.
    std::fs::remove_dir_all(t.path().join("a/proj")).unwrap();
    ok(&mut e, "panel.focus", json!({"panel": "right"}));
    ok(&mut e, "cursor.set", json!({"target": {"panel": "right"}, "name": "proj.tar.gz"}));
    let r = ok(&mut e, "archive.unpack", json!({"target": {"panel": "right"}, "subdir": true}));
    assert_eq!(r["state"], "completed", "{r}");
    assert_eq!(std::fs::read(t.path().join("a/proj/proj/d/y.txt")).unwrap_or_default(), b"y", "into `proj/` named after the archive");
    let r = ok(&mut e, "archive.unpack", json!({"target": {"panel": "right"}, "on_collision": "skip"}));
    // D-54: the existing `proj` directory is merged into, not skipped whole.
    assert_eq!((r["state"].as_str(), r["skipped"].as_u64()), (Some("completed"), Some(0)), "{r}");
    assert_eq!(std::fs::read(t.path().join("a/proj/x.txt")).unwrap_or_default(), b"x");
    std::fs::write(t.path().join("a/proj/x.txt"), b"mine").unwrap();
    let r = ok(&mut e, "archive.unpack", json!({"target": {"panel": "right"}, "on_collision": "skip"}));
    assert_eq!(r["skipped"], 2, "its files are the collisions: {r}");
    assert_eq!(std::fs::read(t.path().join("a/proj/x.txt")).unwrap(), b"mine");
}

#[test]
fn zip_writing_is_off_by_default_and_on_works_like_a_directory() {
    let (t, mut e) = fixture(Context::headless_cli());
    t.file("a/new.txt", b"new");
    ok(&mut e, "nav.refresh", json!({}));
    let zip = t.path().join("a/s.zip");
    let root = json!({"kind": "archive", "container": loc(&zip), "entry": "/"});
    let dir = json!({"kind": "archive", "container": loc(&zip), "entry": "/dir"});
    ok(&mut e, "cursor.set", json!({"name": "new.txt"}));
    let v = run(&mut e, "file.copy", json!({"dest": root}));
    assert_eq!(code(&v), "unsupported", "off by default: {v}");
    assert!(v["error"]["message"].as_str().unwrap().contains("switched off"));
    e.set_zip_write(true);
    let r = ok(&mut e, "file.copy", json!({"dest": dir}));
    assert_eq!(r["state"], "completed", "{r}");
    ok(&mut e, "nav.goto", json!({"location": dir}));
    let mut n = names(&mut e, "left");
    n.sort();
    assert_eq!(n, ["b.txt", "c.txt", "new.txt"]);
    ok(&mut e, "file.mkdir", json!({"name": "sub"}));
    ok(&mut e, "cursor.set", json!({"name": "b.txt"}));
    ok(&mut e, "file.rename", json!({"new_name": "bb.txt"}));
    ok(&mut e, "cursor.set", json!({"name": "c.txt"}));
    ok(&mut e, "file.delete", json!({"confirm": true}));
    let mut n = names(&mut e, "left");
    n.sort();
    assert_eq!(n, ["bb.txt", "new.txt", "sub"]);
    // F6 out of the ZIP: copied out, then gone from the archive.
    ok(&mut e, "cursor.set", json!({"name": "bb.txt"}));
    let r = ok(&mut e, "file.move", json!({}));
    assert_eq!(r["state"], "completed", "{r}");
    assert_eq!(std::fs::read(t.path().join("b/bb.txt")).unwrap(), b"beta");
    assert!(!names(&mut e, "left").contains(&"bb.txt".to_owned()));
    // F6 into the ZIP removes the local file.
    t.file("b/mv.txt", b"mv");
    ok(&mut e, "nav.refresh", json!({"target": {"panel": "right"}}));
    ok(&mut e, "cursor.set", json!({"target": {"panel": "right"}, "name": "mv.txt"}));
    ok(&mut e, "file.move", json!({"target": {"panel": "right"}, "dest": dir, "on_collision": "fail"}));
    assert!(!t.path().join("b/mv.txt").exists());
    assert!(names(&mut e, "left").contains(&"mv.txt".to_owned()));
    // Nested archives and TAR stay read-only even with ZIP writing on.
    let nested = json!({"kind": "archive", "container": {"kind": "archive", "container": loc(&zip), "entry": "/in.zip"}, "entry": "/"});
    assert_eq!(
        code(&run(&mut e, "file.copy", json!({"target": {"panel": "right"}, "dest": nested, "sources": [loc(&t.path().join("b/bb.txt"))]}))),
        "unsupported"
    );
}

#[test]
fn zip_changes_on_the_desktop_are_foreground_jobs_that_ask() {
    let (t, mut e) = fixture(Context::desktop().with_zip_write(true));
    let start = Instant::now();
    let idle = |e: &mut Engine| ok(e, "session.inspect", json!({}))["panels"].as_array().unwrap().iter().all(|p| p["tabs"][0]["loading"] == false);
    while !idle(&mut e) {
        e.pump();
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    t.file("a/top.txt", b"NEW TOP");
    ok(&mut e, "nav.refresh", json!({}));
    while !idle(&mut e) {
        e.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    ok(&mut e, "cursor.set", json!({"name": "top.txt"}));
    let root = json!({"kind": "archive", "container": loc(&t.path().join("a/s.zip")), "entry": "/"});
    let id = ok(&mut e, "file.copy", json!({"dest": root}))["operation_id"].as_u64().unwrap();
    assert_eq!(
        code(&run(&mut e, "operation.set_mode", json!({"id": id, "mode": "background"}))),
        "unsupported",
        "ZIP changes stay in the foreground"
    );
    let mut decision = Value::Null;
    while decision.is_null() {
        e.pump();
        decision = ok(&mut e, "operation.status", json!({"id": id}))["decision"].clone();
        assert!(start.elapsed() < Duration::from_secs(10), "no question asked");
        std::thread::sleep(Duration::from_millis(5));
    }
    ok(&mut e, "operation.resolve_collision", json!({"id": id, "request_id": decision["id"], "option": "overwrite"}));
    while ok(&mut e, "operation.status", json!({"id": id}))["state"] != "completed" {
        e.pump();
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    let v = filecraft_vfs_read(&e, &t.path().join("a/s.zip"), "/top.txt");
    assert_eq!(v, b"NEW TOP");
}

fn filecraft_vfs_read(e: &Engine, zip: &std::path::Path, entry: &str) -> Vec<u8> {
    let loc = filecraft_model::Location::Archive {
        container: Box::new(filecraft_model::Location::Local(filecraft_platform::path_to_raw(zip))),
        entry: filecraft_model::RawPath::from_bytes(entry.as_bytes().to_vec()),
    };
    e.read_task(loc, 1 << 20)().unwrap().0
}

/// An automation session (CLI/MCP) confined by an access policy: the one validator (review P4).
fn automation(root: &std::path::Path, extra: &[&str]) -> Context {
    let mut a: Vec<std::ffi::OsString> = vec!["--root".into(), root.into()];
    a.extend(extra.iter().map(Into::into));
    let (args, _) = filecraft_engine::access::AccessArgs::extract(a).unwrap();
    let policy = filecraft_engine::access::AccessPolicy::resolve(&args, root, filecraft_engine::access::LaunchKind::Automation).unwrap().unwrap();
    Context::automation(std::sync::Arc::new(policy)).unwrap()
}
