//! AT-CMD-file.mkdir, AT-CMD-file.copy, AT-FC-FS-01/02 via the command catalog (FC-ARC-02/10).

use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(engine: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&engine.execute_json(&req)).unwrap()
}

fn ok(engine: &mut Engine, command: &str, params: Value) -> Value {
    let v = run(engine, command, params);
    assert_eq!(v["status"], "ok", "{command}: {v}");
    v["data"].clone()
}

fn code(v: &Value) -> &str {
    v["error"]["code"].as_str().unwrap_or("<ok>")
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

#[test]
fn mkdir_in_the_current_directory_and_refresh() {
    let t = TempDir::new("emkdir");
    let mut e = Engine::new(Context::headless_cli());
    ok(&mut e, "nav.goto", json!({"location": loc(t.path())}));
    ok(&mut e, "file.mkdir", json!({"name": "new dir"}));
    assert!(t.path().join("new dir").is_dir());
    assert_eq!(names(&mut e, "left"), ["new dir"], "the panel shows it without a manual refresh");
    assert_eq!(code(&run(&mut e, "file.mkdir", json!({"name": "new dir"}))), "already_exists");
    assert_eq!(code(&run(&mut e, "file.mkdir", json!({"name": "a/b"}))), "invalid_params");
    assert_eq!(code(&run(&mut e, "file.mkdir", json!({"name": ".."}))), "invalid_params");
}

#[test]
fn copy_selection_to_the_other_panel() {
    let t = TempDir::new("ecopy");
    t.file("left/a.txt", b"A");
    t.file("left/sub/b.txt", b"B");
    t.file("left/skip.me", b"S");
    let right = t.dir("right");
    let mut e = Engine::new(Context::headless_cli());
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(&t.path().join("left"))}));
    ok(&mut e, "nav.goto", json!({"target": {"panel": "right"}, "location": loc(&right)}));
    ok(&mut e, "selection.toggle", json!({"name": "a.txt"}));
    ok(&mut e, "selection.toggle", json!({"name": "sub"}));
    let r = ok(&mut e, "file.copy", json!({"on_collision": "fail"}));
    assert_eq!(r["state"], "completed");
    assert_eq!(r["copied"], 3);
    assert_eq!(std::fs::read(right.join("sub/b.txt")).unwrap(), b"B");
    assert_eq!(names(&mut e, "right"), ["sub", "a.txt"]);
}

#[test]
fn copy_uses_the_cursor_without_selection_and_reports_collisions() {
    let t = TempDir::new("ecursor");
    t.file("left/a.txt", b"new");
    let right = t.dir("right");
    std::fs::write(right.join("a.txt"), b"old").unwrap();
    let mut e = Engine::new(Context::headless_cli());
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(&t.path().join("left"))}));
    ok(&mut e, "nav.goto", json!({"target": {"panel": "right"}, "location": loc(&right)}));
    ok(&mut e, "cursor.set", json!({"target": {"panel": "left"}, "name": "a.txt"}));
    let r = ok(&mut e, "file.copy", json!({"on_collision": "fail"}));
    assert_eq!(r["state"], "failed");
    assert_eq!(r["failed"][0]["error"]["code"], "already_exists");
    let r = ok(&mut e, "file.copy", json!({"on_collision": "rename"}));
    assert_eq!(r["state"], "completed");
    assert_eq!(std::fs::read(right.join("a (2).txt")).unwrap(), b"new");
    assert_eq!(code(&run(&mut e, "file.copy", json!({"on_collision": "maybe"}))), "invalid_params");
    assert_eq!(code(&run(&mut e, "file.copy", json!({"on_collision": "ask"}))), "invalid_params", "asking needs an interactive frontend");
}

#[test]
fn explicit_sources_and_destination() {
    let t = TempDir::new("eexplicit");
    let a = t.file("x/a", b"1");
    let dest = t.dir("y");
    let mut e = Engine::new(Context::headless_cli());
    let r = ok(&mut e, "file.copy", json!({"sources": [loc(&a)], "dest": loc(&dest), "on_collision": "fail"}));
    assert_eq!(r["copied"], 1);
    assert_eq!(code(&run(&mut e, "file.copy", json!({"sources": [], "dest": loc(&dest)}))), "invalid_params");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn automation_writes_exactly_where_granted_and_never_directly() {
    // Review step 2: kernel-checked, handle-relative writes replace the blanket refusal.
    let t = TempDir::new("eauto");
    t.file("src/a.txt", b"A");
    t.dir("out");
    let mut e = Engine::new(automation(t.path(), &["--read-root", "*", "--write-root", "out"]));
    let vloc = |p: &str| json!({"kind": "local", "path": p});
    assert_eq!(code(&run(&mut e, "file.mkdir", json!({"parent": vloc("/"), "name": "x"}))), "policy_denied");
    assert!(!t.path().join("x").exists());
    assert_eq!(code(&run(&mut e, "file.mkdir", json!({"parent": vloc("/out"), "name": "x"}))), "<ok>");
    assert!(t.path().join("out/x").is_dir());
    let direct = run(&mut e, "file.copy", json!({"sources": [vloc("/src/a.txt")], "dest": vloc("/out"), "direct": true}));
    assert_eq!(code(&direct), "policy_denied", "direct writes are for a human user only");
    assert_eq!(code(&run(&mut e, "file.copy", json!({"sources": [vloc("/src/a.txt")], "dest": vloc("/out")}))), "<ok>");
    assert_eq!(std::fs::read(t.path().join("out/a.txt")).unwrap(), b"A");
}

#[test]
fn move_selection_to_the_other_panel_and_rename_under_the_cursor() {
    let t = TempDir::new("emove");
    t.file("left/a.txt", b"A");
    t.file("left/keep.txt", b"K");
    let right = t.dir("right");
    let mut e = Engine::new(Context::headless_cli());
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(&t.path().join("left"))}));
    ok(&mut e, "nav.goto", json!({"target": {"panel": "right"}, "location": loc(&right)}));
    ok(&mut e, "selection.toggle", json!({"name": "a.txt"}));
    let r = ok(&mut e, "file.move", json!({"on_collision": "fail"}));
    assert_eq!(r["state"], "completed");
    assert_eq!(names(&mut e, "left"), ["keep.txt"]);
    assert_eq!(names(&mut e, "right"), ["a.txt"]);

    ok(&mut e, "cursor.set", json!({"target": {"panel": "left"}, "name": "keep.txt"}));
    let r = ok(&mut e, "file.rename", json!({"target": {"panel": "left"}, "new_name": "kept.txt"}));
    assert_eq!(r["location"]["path"], t.path().join("left/kept.txt").to_str().unwrap());
    assert_eq!(names(&mut e, "left"), ["kept.txt"]);
    let s = ok(&mut e, "session.inspect", json!({}));
    assert_eq!(s["panels"][0]["tabs"][0]["cursor"], "kept.txt", "the cursor follows the renamed entry");
    std::fs::write(t.path().join("left/other"), b"").unwrap();
    assert_eq!(code(&run(&mut e, "file.rename", json!({"target": {"panel": "left"}, "new_name": "other"}))), "already_exists");
    assert_eq!(code(&run(&mut e, "file.rename", json!({"target": {"panel": "left"}, "new_name": "../x"}))), "invalid_params");
}

#[test]
fn trash_and_permanent_delete_through_commands() {
    let t = TempDir::new("etrash");
    t.file("w/a.txt", b"A");
    t.file("w/b.txt", b"B");
    let ctx = Context::headless_cli().with_trash_dir(t.path().join("Trash"));
    let mut e = Engine::new(ctx);
    ok(&mut e, "nav.goto", json!({"location": loc(&t.path().join("w"))}));
    ok(&mut e, "cursor.set", json!({"name": "a.txt"}));
    let r = ok(&mut e, "file.trash", json!({}));
    assert_eq!(r["state"], "completed");
    assert!(t.path().join("Trash/files/a.txt").exists());
    ok(&mut e, "cursor.set", json!({"name": "b.txt"}));
    assert_eq!(code(&run(&mut e, "file.delete", json!({}))), "invalid_params", "permanent delete needs confirm=true");
    assert!(t.path().join("w/b.txt").exists());
    let r = ok(&mut e, "file.delete", json!({"confirm": true}));
    assert_eq!(r["state"], "completed");
    assert!(names(&mut e, "left").is_empty());
}

#[test]
fn desktop_trash_runs_in_the_queue() {
    let t = TempDir::new("eqtrash");
    let f = t.file("w/x", b"X");
    let mut e = Engine::new(Context::desktop().with_trash_dir(t.path().join("Trash")));
    let r = ok(&mut e, "file.trash", json!({"sources": [loc(&f)]}));
    let id = r["operation_id"].as_u64().unwrap();
    let start = std::time::Instant::now();
    loop {
        e.pump();
        if ok(&mut e, "operation.status", json!({"id": id}))["state"] == "completed" {
            break;
        }
        assert!(start.elapsed().as_secs() < 10);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(t.path().join("Trash/files/x").exists());
}

#[test]
fn operation_recover_cleans_up_after_a_crash() {
    let t = TempDir::new("erecover");
    let journal = t.dir("journal");
    let dst = t.dir("dst");
    std::fs::write(dst.join(".x.1-0.craft_tmp"), b"half").unwrap();
    let dir = json!({"kind": "local", "path": dst.to_str().unwrap()});
    std::fs::write(journal.join("1-1-0.jsonl"), format!("{{\"t\":\"begin\",\"kind\":\"copy\"}}\n{{\"t\":\"staging_dir\",\"dir\":{dir}}}\n")).unwrap();
    let mut e = Engine::new(Context::headless_cli().with_journal_dir(journal.clone()));
    let r = ok(&mut e, "operation.recover", json!({}));
    assert_eq!(r["reports"].as_array().unwrap().len(), 1);
    assert!(!dst.join(".x.1-0.craft_tmp").exists());
    assert!(std::fs::read_dir(&journal).unwrap().next().is_none());
}

/// An automation session (CLI/MCP) confined by an access policy: the one validator (review P4).
fn automation(root: &std::path::Path, extra: &[&str]) -> Context {
    let mut a: Vec<std::ffi::OsString> = vec!["--root".into(), root.into()];
    a.extend(extra.iter().map(Into::into));
    let (args, _) = filecraft_engine::access::AccessArgs::extract(a).unwrap();
    let policy = filecraft_engine::access::AccessPolicy::resolve(&args, root, filecraft_engine::access::LaunchKind::Automation).unwrap().unwrap();
    Context::automation(std::sync::Arc::new(policy)).unwrap()
}
