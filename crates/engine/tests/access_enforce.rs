//! ADDON Access Policy, cut AP.B (D-31): enforcement in the engine. AT-FC-AP-02B (navigation,
//! synthetic ancestors), AT-FC-AP-04A (symlinks, hardlinks), AT-FC-AP-04C (operations by the
//! permission matrix, pending grants, trash), AT-FC-AP-05A (no widening through payloads), and
//! the canary leak test of decision 1. Wire form (`execute_json`) with virtual paths.

use std::path::Path;
use std::sync::Arc;

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn policy(root: &Path, extra: &[&str]) -> AccessPolicy {
    let mut a: Vec<std::ffi::OsString> = vec!["--root".into(), root.into()];
    a.extend(extra.iter().map(Into::into));
    let (args, rest) = AccessArgs::extract(a).unwrap();
    assert!(rest.is_empty());
    AccessPolicy::resolve(&args, root, LaunchKind::Local).unwrap().unwrap()
}

fn engine_with(root: &Path, extra: &[&str], trash: &Path) -> Engine {
    let ctx = Context::headless_cli().with_access(Arc::new(policy(root, extra))).with_trash_dir(trash.to_path_buf());
    Engine::new(ctx)
}

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&e.execute_json(&req)).unwrap()
}

fn code(v: &Value) -> &str {
    v["error"]["code"].as_str().unwrap_or("<ok>")
}

fn loc(p: &str) -> Value {
    json!({"kind": "local", "path": p})
}

fn goto(e: &mut Engine, p: &str) -> Value {
    run(e, "nav.goto", json!({"location": loc(p)}))
}

fn names(e: &mut Engine) -> Vec<String> {
    let v = run(e, "nav.list", json!({}));
    let mut n: Vec<String> = v["data"]["entries"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_owned()).collect();
    n.sort();
    n
}

/// root/{src/{a.txt, deep/er/x.txt}, src2/b.txt, output/, notes.txt} plus an outside sibling.
struct Fx {
    _t: TempDir,
    root: std::path::PathBuf,
    outside: std::path::PathBuf,
    trash: std::path::PathBuf,
}

fn fixture(root_name: &str) -> Fx {
    let t = TempDir::new("enf");
    let root = t.dir(root_name);
    t.file(format!("{root_name}/src/a.txt"), b"A");
    t.file(format!("{root_name}/src/deep/er/x.txt"), b"X");
    t.file(format!("{root_name}/src2/b.txt"), b"B");
    t.dir(format!("{root_name}/output"));
    t.file(format!("{root_name}/notes.txt"), b"N");
    let outside = t.file("outside/secret.txt", b"S");
    let trash = t.dir("trash-outside");
    Fx { root, outside, trash, _t: t }
}

// ---------------------------------------------------------------- AT-FC-AP-02B

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn navigation_never_leaves_the_virtual_root() {
    let f = fixture("r");
    let mut e = engine_with(&f.root, &[], &f.trash);
    assert_eq!(code(&goto(&mut e, "/")), "<ok>");
    assert_eq!(names(&mut e), ["notes.txt", "output", "src", "src2"]);
    let up = run(&mut e, "nav.parent", json!({}));
    assert_eq!(code(&up), "<ok>", "Parent at `/` does nothing: {up}");
    assert_eq!(names(&mut e), ["notes.txt", "output", "src", "src2"], "still at the root");
    assert_eq!(code(&goto(&mut e, "/../outside")), "invalid_params");
    // An absolute host path is a virtual path here: it does not reach the host directory.
    let host = f.outside.parent().unwrap().to_str().unwrap().to_owned();
    assert_ne!(code(&goto(&mut e, &host)), "<ok>", "host path {host} must not be reachable");
    let s = run(&mut e, "session.inspect", json!({}));
    let tab_loc = &s["data"]["panels"][0]["tabs"][0]["location"];
    assert_eq!(tab_loc["path"], "/", "the session shows virtual paths: {tab_loc}");
    assert_eq!(code(&goto(&mut e, "/src/deep")), "<ok>");
    assert_eq!(code(&run(&mut e, "nav.back", json!({}))), "<ok>");
    assert_eq!(code(&run(&mut e, "nav.forward", json!({}))), "<ok>");
    assert_eq!(names(&mut e), ["er"]);
    let t = run(&mut e, "tab.open", json!({"location": loc("/src")}));
    assert_eq!(code(&t), "<ok>", "{t}");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn synthetic_ancestors_show_only_authorised_branches() {
    let f = fixture("r");
    let mut e = engine_with(&f.root, &["--read-root", "./src/deep"], &f.trash);
    assert_eq!(code(&goto(&mut e, "/")), "<ok>");
    assert_eq!(names(&mut e), ["src"], "no siblings, no notes.txt");
    assert_eq!(code(&goto(&mut e, "/src")), "<ok>");
    assert_eq!(names(&mut e), ["deep"], "a.txt is not shown");
    let list = run(&mut e, "nav.list", json!({}));
    let deep = &list["data"]["entries"][0];
    assert!(deep.get("identity").is_none() && deep["modified_ns"] == deep["size"], "synthetic: no real metadata: {deep}");
    assert_eq!(code(&goto(&mut e, "/src/deep")), "<ok>");
    assert_eq!(names(&mut e), ["er"]);
    assert_eq!(code(&goto(&mut e, "/src2")), "policy_denied");
    assert_eq!(code(&run(&mut e, "file.read", json!({"location": loc("/src/a.txt")}))), "policy_denied");
    assert_eq!(code(&run(&mut e, "file.stat", json!({"location": loc("/notes.txt")}))), "policy_denied");
    let found = run(&mut e, "file.find", json!({"root": loc("/"), "mask": "*.txt"}));
    let hits: Vec<&str> = found["data"]["results"].as_array().unwrap().iter().map(|r| r["location"]["path"].as_str().unwrap()).collect();
    assert_eq!(hits, ["/src/deep/er/x.txt"], "search sees only the grant");
}

// ---------------------------------------------------------------- reads

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn reads_follow_the_policy() {
    let f = fixture("r");
    let mut e = engine_with(&f.root, &["--read-root", "./src"], &f.trash);
    let r = run(&mut e, "file.read", json!({"location": loc("/src/a.txt")}));
    assert_eq!(r["data"]["text"], "A", "{r}");
    assert_eq!(code(&run(&mut e, "file.read", json!({"location": loc("/notes.txt")}))), "policy_denied");
    assert_eq!(code(&run(&mut e, "file.read", json!({"location": loc("/src2/b.txt")}))), "policy_denied");
}

// ---------------------------------------------------------------- AT-FC-AP-04C

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn operations_follow_the_permission_matrix() {
    let f = fixture("r");
    let mut e = engine_with(&f.root, &["--read-root", "*", "--write-root", "./output"], &f.trash);
    let copy = |e: &mut Engine, from: &str, to: &str| run(e, "file.copy", json!({"sources": [loc(from)], "dest": loc(to), "on_collision": "fail"}));
    assert_eq!(code(&copy(&mut e, "/src/a.txt", "/output")), "<ok>", "R source, W destination");
    assert!(f.root.join("output/a.txt").exists());
    assert_eq!(code(&copy(&mut e, "/notes.txt", "/src")), "policy_denied", "no W on /src");
    assert!(!f.root.join("src/notes.txt").exists());
    let mv = run(&mut e, "file.move", json!({"sources": [loc("/src/a.txt")], "dest": loc("/output/"), "on_collision": "rename"}));
    assert_eq!(code(&mv), "policy_denied", "move needs W on the source");
    assert!(f.root.join("src/a.txt").exists());
    assert_eq!(code(&run(&mut e, "file.mkdir", json!({"parent": loc("/src"), "name": "x"}))), "policy_denied");
    assert_eq!(code(&run(&mut e, "file.mkdir", json!({"parent": loc("/output"), "name": "x"}))), "<ok>");
    assert_eq!(code(&run(&mut e, "file.rename", json!({"source": loc("/output/x"), "new_name": "y"}))), "<ok>");
    assert_eq!(code(&run(&mut e, "file.rename", json!({"source": loc("/src/a.txt"), "new_name": "z"}))), "policy_denied");
    assert_eq!(code(&run(&mut e, "file.delete", json!({"sources": [loc("/src/a.txt")], "confirm": true}))), "policy_denied");
    assert!(f.root.join("src/a.txt").exists());
    assert_eq!(code(&run(&mut e, "file.delete", json!({"sources": [loc("/output/y")], "confirm": true}))), "<ok>");
    assert!(!f.root.join("output/y").exists());
    let w = run(&mut e, "file.write", json!({"location": loc("/output/new.txt"), "text": "hi"}));
    assert_eq!(code(&w), "<ok>", "{w}");
    assert_eq!(std::fs::read(f.root.join("output/new.txt")).unwrap(), b"hi");
    assert_eq!(code(&run(&mut e, "file.write", json!({"location": loc("/src/new.txt"), "text": "hi"}))), "policy_denied");
    assert!(!f.root.join("src/new.txt").exists());
    // Moving within the write grant is fine (W source + W destination).
    assert_eq!(code(&run(&mut e, "file.mkdir", json!({"parent": loc("/output"), "name": "sub"}))), "<ok>");
    let mv = run(&mut e, "file.move", json!({"sources": [loc("/output/a.txt")], "dest": loc("/output/sub"), "on_collision": "fail"}));
    assert_eq!(code(&mv), "<ok>", "{mv}");
    assert!(f.root.join("output/sub/a.txt").exists());
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn multi_rename_and_pack_need_write() {
    let f = fixture("r");
    let mut e = engine_with(&f.root, &["--read-root", "*", "--write-root", "./output"], &f.trash);
    assert_eq!(code(&goto(&mut e, "/src")), "<ok>");
    let prev = run(&mut e, "rename.preview", json!({"names": ["a.txt"], "spec": {"mask": "[N]-1[E]"}}));
    if code(&prev) == "<ok>" {
        let token = prev["data"]["token"].as_str().unwrap().to_owned();
        assert_eq!(code(&run(&mut e, "rename.apply", json!({"token": token}))), "policy_denied");
    } else {
        assert_eq!(code(&prev), "policy_denied", "{prev}");
    }
    assert!(f.root.join("src/a.txt").exists());
    let pack = run(&mut e, "archive.pack", json!({"sources": [loc("/src/a.txt")], "dest": loc("/src"), "name": "p.zip"}));
    assert_eq!(code(&pack), "policy_denied");
    let pack = run(&mut e, "archive.pack", json!({"sources": [loc("/src/a.txt")], "dest": loc("/output"), "name": "p.zip"}));
    assert_eq!(code(&pack), "<ok>", "{pack}");
    let unpack = run(&mut e, "archive.unpack", json!({"source": loc("/output/p.zip"), "dest": loc("/src"), "on_collision": "fail"}));
    assert_eq!(code(&unpack), "policy_denied");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn pending_write_grant_is_created_exactly_on_first_write() {
    let f = fixture("r");
    let mut e = engine_with(&f.root, &["--write-root", "./out/new"], &f.trash);
    assert!(!f.root.join("out").exists(), "nothing at start");
    assert_eq!(code(&run(&mut e, "file.mkdir", json!({"parent": loc("/out"), "name": "other"}))), "policy_denied");
    let w = run(&mut e, "file.write", json!({"location": loc("/out/new/f.txt"), "text": "x"}));
    assert_eq!(code(&w), "<ok>", "{w}");
    assert_eq!(std::fs::read(f.root.join("out/new/f.txt")).unwrap(), b"x");
    let created: Vec<_> = std::fs::read_dir(f.root.join("out")).unwrap().map(|d| d.unwrap().file_name()).collect();
    assert_eq!(created, ["new"], "only the declared path is materialised");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn read_only_pending_grant_creates_nothing() {
    let f = fixture("r");
    let mut e = engine_with(&f.root, &["--read-root", "./later"], &f.trash);
    let r = goto(&mut e, "/later");
    assert_eq!(code(&r), "not_found", "{r}");
    assert_eq!(code(&goto(&mut e, "/")), "<ok>", "the root is a synthetic ancestor");
    assert!(names(&mut e).is_empty(), "a missing grant is not shown");
    assert!(!f.root.join("later").exists());
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn trash_only_inside_a_write_root() {
    let f = fixture("r");
    let mut e = engine_with(&f.root, &[], &f.trash);
    let r = run(&mut e, "file.trash", json!({"sources": [loc("/notes.txt")]}));
    assert_eq!(code(&r), "trash_unavailable", "the trash outside the root is not used: {r}");
    assert!(f.root.join("notes.txt").exists(), "never a silent permanent delete");
    // A trash inside the write area works.
    let inside = f.root.join("output/.trash");
    let mut e = Engine::new(Context::headless_cli().with_access(Arc::new(policy(&f.root, &[]))).with_trash_dir(inside.clone()));
    let r = run(&mut e, "file.trash", json!({"sources": [loc("/notes.txt")]}));
    assert_eq!(code(&r), "<ok>", "{r}");
    assert!(!f.root.join("notes.txt").exists());
    assert!(inside.join("files/notes.txt").exists());
}

// ---------------------------------------------------------------- AT-FC-AP-04A

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn symlinks_are_not_followed_even_inside_the_root() {
    let f = fixture("r");
    std::os::unix::fs::symlink(f.root.join("src"), f.root.join("inlink")).unwrap();
    std::os::unix::fs::symlink(f.outside.parent().unwrap(), f.root.join("outlink")).unwrap();
    std::os::unix::fs::symlink(&f.outside, f.root.join("output/file-link")).unwrap();
    let mut e = engine_with(&f.root, &["--read-root", "*", "--write-root", "./output"], &f.trash);
    assert_eq!(code(&goto(&mut e, "/")), "<ok>");
    assert!(names(&mut e).contains(&"inlink".to_owned()), "links are listed (lstat)");
    for p in ["/inlink", "/outlink"] {
        let r = goto(&mut e, p);
        assert_eq!(code(&r), "policy_denied", "{p}: {r}");
        assert!(r["error"]["message"].as_str().unwrap().contains("symbolic link"), "a clear message: {r}");
    }
    assert_eq!(code(&run(&mut e, "file.read", json!({"location": loc("/outlink/secret.txt")}))), "policy_denied");
    assert_eq!(code(&run(&mut e, "file.read", json!({"location": loc("/output/file-link")}))), "policy_denied");
    assert_eq!(code(&run(&mut e, "file.write", json!({"location": loc("/output/file-link"), "mode": "overwrite", "text": "pwn"}))), "policy_denied");
    assert_eq!(std::fs::read(&f.outside).unwrap(), b"S", "the outside sentinel is unchanged");
    // Copying a directory that holds a symlink does not recreate the link.
    std::os::unix::fs::symlink(&f.outside, f.root.join("src/deep/leak")).unwrap();
    let c = run(&mut e, "file.copy", json!({"sources": [loc("/src/deep")], "dest": loc("/output"), "on_collision": "fail"}));
    assert!(std::fs::symlink_metadata(f.root.join("output/deep/leak")).is_err(), "no new link in a restricted session: {c}");
    assert!(f.root.join("output/deep/er/x.txt").exists(), "the rest is copied");
    // The link itself is not changed either (ADDON §4: no mutation of an unverifiable link).
    for (cmd, params) in [
        ("file.delete", json!({"sources": [loc("/output/file-link")], "confirm": true})),
        ("file.rename", json!({"source": loc("/output/file-link"), "new_name": "x"})),
        ("file.move", json!({"sources": [loc("/output/file-link")], "dest": loc("/output/deep"), "on_collision": "fail"})),
    ] {
        let r = run(&mut e, cmd, params);
        assert_eq!(code(&r), "policy_denied", "{cmd}: {r}");
    }
    assert!(std::fs::symlink_metadata(f.root.join("output/file-link")).is_ok());
    assert_eq!(std::fs::read(&f.outside).unwrap(), b"S");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn hardlinked_files_may_be_renamed_and_deleted() {
    let f = fixture("r");
    std::fs::hard_link(f.root.join("src/a.txt"), f.root.join("output/a-link.txt")).unwrap();
    let mut e = engine_with(&f.root, &["--read-root", "*", "--write-root", "./output"], &f.trash);
    assert_eq!(code(&run(&mut e, "file.rename", json!({"source": loc("/output/a-link.txt"), "new_name": "b.txt"}))), "<ok>");
    assert_eq!(code(&run(&mut e, "file.delete", json!({"sources": [loc("/output/b.txt")], "confirm": true}))), "<ok>");
    assert_eq!(std::fs::read(f.root.join("src/a.txt")).unwrap(), b"A", "the other link is untouched (decision 3)");
}

// ---------------------------------------------------------------- AT-FC-AP-05A

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn payloads_cannot_widen_the_context() {
    let f = fixture("r");
    let mut e = engine_with(&f.root, &["--read-root", "./src"], &f.trash);
    // Spoofed policy fields are not parameters of these commands: the schema refuses them before
    // anything runs (review P3), and without them the policy still refuses the access.
    for (cmd, params) in [
        ("nav.goto", json!({"location": loc("/notes.txt"), "root": "/", "read_roots": ["*"]})),
        ("file.read", json!({"location": loc("/notes.txt"), "policy": {"read": "*"}})),
    ] {
        let spoofed = run(&mut e, cmd, params);
        assert_eq!(code(&spoofed), "invalid_params", "{cmd}: {spoofed}");
        assert!(spoofed["data"].is_null(), "{cmd}: nothing returned");
        assert_eq!(code(&run(&mut e, cmd, json!({"location": loc("/notes.txt")}))), "policy_denied", "{cmd}");
    }
    assert_eq!(code(&run(&mut e, "operation.recover", json!({}))), "policy_denied", "no recovery of other sessions' jobs");
    assert_eq!(code(&run(&mut e, "session.save", json!({}))), "policy_denied", "decision 5");
    assert_eq!(code(&run(&mut e, "session.restore", json!({}))), "policy_denied", "decision 5");
    let set = run(&mut e, "settings.set", json!({"key": "archives.zip_write", "value": true}));
    assert!(matches!(code(&set), "<ok>" | "unsupported_context" | "policy_denied"), "{set}");
    assert_eq!(code(&run(&mut e, "file.read", json!({"location": loc("/notes.txt")}))), "policy_denied", "settings never widen access");
    let archive_escape = json!({"kind": "archive", "container": loc("/../outside/x.zip"), "entry": "/"});
    assert_eq!(code(&run(&mut e, "nav.goto", json!({"location": archive_escape}))), "invalid_params");
}

// ---------------------------------------------------------------- decision 1: canary

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn no_host_path_leaks_through_the_wire() {
    const CANARY: &str = "CANARY-7f3a91";
    let f = fixture(CANARY);
    let mut e = engine_with(&f.root, &["--read-root", "*", "--write-root", "./output"], &f.trash);
    let mut out = Vec::new();
    let mut r = |e: &mut Engine, c: &str, p: Value| out.push(run(e, c, p));
    r(&mut e, "nav.goto", json!({"location": loc("/")}));
    r(&mut e, "nav.goto", json!({"location": loc("/src")}));
    r(&mut e, "nav.goto", json!({"location": loc("/missing")}));
    r(&mut e, "nav.goto", json!({"location": loc("/src/a.txt")}));
    r(&mut e, "nav.parent", json!({}));
    r(&mut e, "session.inspect", json!({}));
    r(&mut e, "nav.list", json!({}));
    r(&mut e, "file.stat", json!({"location": loc("/src/a.txt")}));
    r(&mut e, "file.stat", json!({"location": loc("/nope")}));
    r(&mut e, "file.read", json!({"location": loc("/nope")}));
    r(&mut e, "file.find", json!({"root": loc("/"), "mask": "*"}));
    r(&mut e, "file.copy", json!({"sources": [loc("/src/a.txt")], "dest": loc("/output"), "on_collision": "fail"}));
    r(&mut e, "file.copy", json!({"sources": [loc("/src/a.txt")], "dest": loc("/output"), "on_collision": "fail"}));
    r(&mut e, "file.copy", json!({"sources": [loc("/src/missing")], "dest": loc("/output"), "on_collision": "fail"}));
    r(&mut e, "file.mkdir", json!({"parent": loc("/output"), "name": "d"}));
    r(&mut e, "file.mkdir", json!({"parent": loc("/output"), "name": "d"}));
    r(&mut e, "file.write", json!({"location": loc("/output/w.txt"), "text": "w"}));
    r(&mut e, "file.write", json!({"location": loc("/output/w.txt"), "text": "w"}));
    r(&mut e, "file.rename", json!({"source": loc("/output/w.txt"), "new_name": "d"}));
    r(&mut e, "file.delete", json!({"sources": [loc("/output/d")], "confirm": true}));
    r(&mut e, "file.trash", json!({"sources": [loc("/output/a.txt")]}));
    r(&mut e, "archive.pack", json!({"sources": [loc("/src/a.txt")], "dest": loc("/output"), "name": "p.zip"}));
    r(&mut e, "nav.goto", json!({"location": {"kind": "archive", "container": loc("/output/p.zip"), "entry": "/"}}));
    r(&mut e, "bookmark.list", json!({}));
    r(&mut e, "list_commands", json!({}));
    let events = e.pump();
    let ok = out.iter().filter(|v| code(v) == "<ok>").count();
    assert!(ok >= 14, "the canary run must exercise successful paths too ({ok} ok): {out:?}");
    let all = serde_json::to_string(&(out, events)).unwrap();
    assert!(!all.contains(CANARY), "host root leaked: {}", &all[all.find(CANARY).unwrap().saturating_sub(200)..][..400.min(all.len())]);
    assert!(all.contains("\"/output/a.txt\"") || all.contains("/output"), "virtual paths are present");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn bookmarks_outside_the_root_are_hidden() {
    let f = fixture("r");
    let cfg = TempDir::new("enf-cfg");
    // Bookmarks are created in an unrestricted session first.
    let mut free = Engine::new(Context::headless_cli().with_config_dir(cfg.path().to_path_buf()));
    let host = |p: &Path| json!({"kind": "local", "path": p.to_str().unwrap()});
    assert_eq!(code(&run(&mut free, "bookmark.add", json!({"label": "in", "location": host(&f.root.join("src"))}))), "<ok>");
    assert_eq!(code(&run(&mut free, "bookmark.add", json!({"label": "out", "location": host(f.outside.parent().unwrap())}))), "<ok>");
    let ctx = Context::headless_cli().with_access(Arc::new(policy(&f.root, &[]))).with_config_dir(cfg.path().to_path_buf());
    let mut e = Engine::new(ctx);
    let list = run(&mut e, "bookmark.list", json!({}));
    let marks = list["data"]["bookmarks"].as_array().unwrap();
    assert_eq!(marks.len(), 1, "only the one inside the root: {list}");
    assert_eq!(marks[0]["location"]["path"], "/src");
    let all = run(&mut free, "bookmark.list", json!({}));
    assert_eq!(all["data"]["bookmarks"].as_array().unwrap().len(), 2, "nothing is deleted");
}

// ---------------------------------------------------------------- desktop context (workers)

fn pump_until(e: &mut Engine, mut done: impl FnMut(&mut Engine, &[Value]) -> bool) -> Vec<Value> {
    let start = std::time::Instant::now();
    let mut events = Vec::new();
    loop {
        events.extend(e.pump());
        if done(e, &events) {
            return events;
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "timed out; events: {events:?}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn desktop_workers_list_and_copy_within_the_policy() {
    const CANARY: &str = "CANARY-desk-55e2";
    let f = fixture(CANARY);
    std::os::unix::fs::symlink(&f.outside, f.root.join("src/leak")).unwrap();
    let ctx = Context::desktop()
        .with_access(Arc::new(policy(&f.root, &["--read-root", "./src", "--write-root", "./output"])))
        .with_trash_dir(f.trash.clone());
    let mut e = Engine::new(ctx);
    // Background listing of a synthetic ancestor and of a grant.
    let r = goto(&mut e, "/");
    assert_eq!(code(&r), "<ok>", "{r}");
    let mut events = pump_until(&mut e, |_, ev| ev.iter().any(|x| x["event"] == "listing" && x["complete"] == true));
    assert_eq!(names(&mut e), ["output", "src"]);
    // Copy runs on a worker; the symlink inside is not recreated.
    let c = run(&mut e, "file.copy", json!({"sources": [loc("/src")], "dest": loc("/output"), "on_collision": "fail"}));
    assert_eq!(c["data"]["accepted"], true, "{c}");
    let id = c["data"]["operation_id"].as_u64().unwrap();
    events.extend(pump_until(&mut e, |e, _| {
        let s = run(e, "operation.status", json!({"id": id}));
        s["data"]["state"].as_str().is_some_and(|st| !matches!(st, "pending" | "running" | "queued"))
    }));
    let st = run(&mut e, "operation.status", json!({"id": id}));
    assert_eq!(st["data"]["state"], "partial", "{st}");
    assert!(f.root.join("output/src/a.txt").exists());
    assert!(std::fs::symlink_metadata(f.root.join("output/src/leak")).is_err());
    assert_eq!(code(&run(&mut e, "file.copy", json!({"sources": [loc("/output")], "dest": loc("/src")}))), "policy_denied");
    let all = serde_json::to_string(&(events, st, run(&mut e, "operation.list", json!({})), run(&mut e, "session.inspect", json!({})))).unwrap();
    assert!(!all.contains(CANARY), "host root leaked in desktop events/status");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn display_and_user_input_are_virtual() {
    let f = fixture("r");
    let e = engine_with(&f.root, &[], &f.trash);
    let host = filecraft_model::Location::Local(filecraft_model::RawPath::from_bytes(f.root.join("src/a.txt").to_str().unwrap().as_bytes().to_vec()));
    assert_eq!(e.display_location(&host), "/src/a.txt");
    let typed = e.user_location("/src").unwrap();
    assert_eq!(e.display_location(&typed), "/src");
    assert!(e.user_location("/../etc").is_err());
    let outside = filecraft_model::Location::Local(filecraft_model::RawPath::from_bytes(b"/etc".to_vec()));
    assert_eq!(e.display_location(&outside), "?", "nothing outside the root is shown");
}
