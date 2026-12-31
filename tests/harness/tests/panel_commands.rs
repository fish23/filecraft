//! The smaller commands of the catalogue, through the shared frontend and the engine alone:
//! synchronous navigation (FC-PNL-03), the order of tabs (FC-PNL-01), texts for the clipboard
//! and mounted disks (FC-UX-02), sorting by permissions (FC-VIEW-03), UI commands, viewers.

use std::os::unix::fs::PermissionsExt;

use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Action, Dialog, Frontend, Key, Mods, ScriptInput};
use filecraft_model::{CommandEnvelope, ErrorCode, FcError, ResponseEnvelope};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::{context, settle};
use serde_json::{Value, json};

fn open(t: &TempDir) -> Frontend {
    let mut fe = Frontend::new(Engine::new(context(t.path()).with_config_dir(t.path().join("config"))));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    settle(&mut fe);
    fe
}

fn key(fe: &mut Frontend, m: Mods, k: Key) {
    fe.handle_input(&mut ScriptInput::key(m, k));
    settle(fe);
}

fn run(fe: &mut Frontend, command: &str, params: Value) -> Result<Value, FcError> {
    let r = fe.cmd(command, params);
    settle(fe);
    r
}

fn here(fe: &Frontend, side: usize) -> String {
    fe.tab(side).location.as_ref().map(|l| fe.engine().display_location(l)).unwrap_or_default()
}

fn headless(engine: &mut Engine, command: &str, params: Value) -> Result<Value, FcError> {
    match engine.execute(&CommandEnvelope { request_id: "t".into(), command: command.into(), params }) {
        ResponseEnvelope::Ok { data, .. } => Ok(data),
        ResponseEnvelope::Error { error, .. } => Err(error),
        other => panic!("{other:?}"),
    }
}

fn zip(t: &TempDir, at: &str) {
    let p = t.path().join(at);
    let dir = t.dir(format!("{at}.d/in"));
    std::fs::write(dir.join("x.txt"), b"x").unwrap();
    let ok = std::process::Command::new("python3")
        .args(["-I", "-c", "import sys,zipfile; z=zipfile.ZipFile(sys.argv[1],'w'); z.writestr('in/x.txt','x'); z.close()"])
        .arg(&p)
        .status();
    assert!(ok.is_ok_and(|s| s.success()));
    std::fs::remove_dir_all(t.path().join(format!("{at}.d"))).unwrap();
}

#[test]
fn panels_go_together_and_a_missing_counterpart_changes_nothing() {
    let t = TempDir::new("sync");
    t.file("a/one/two/f.txt", b"1");
    t.dir("a/only");
    t.file("b/one/two/f.txt", b"2");
    zip(&t, "a/pack.zip");
    zip(&t, "b/pack.zip");
    let mut fe = open(&t);
    let at = |s: &str| t.path().join(s).display().to_string();
    key(&mut fe, Mods::ALT, Key::Char('s'));
    assert_eq!(fe.sync_label(), Some("SYNC"));
    let go = |fe: &mut Frontend, side: &str, to: &str| {
        run(fe, "nav.goto", json!({"target": {"panel": side}, "location": {"kind": "local", "path": t.path().join(to)}})).unwrap();
    };
    go(&mut fe, "left", "a/one/two");
    assert_eq!((here(&fe, 0), here(&fe, 1)), (at("a/one/two"), at("b/one/two")));
    // The other way round, up and back.
    run(&mut fe, "nav.parent", json!({"target": {"panel": "right"}})).unwrap();
    assert_eq!((here(&fe, 0), here(&fe, 1)), (at("a/one"), at("b/one")));
    run(&mut fe, "nav.back", json!({"target": {"panel": "right"}})).unwrap();
    assert_eq!((here(&fe, 0), here(&fe, 1)), (at("a/one/two"), at("b/one/two")));
    // Only on one side: the other panel stays, and says so; nothing is created.
    go(&mut fe, "left", "a/only");
    assert_eq!((here(&fe, 0), here(&fe, 1)), (at("a/only"), at("b/one/two")));
    assert_eq!(fe.sync_label(), Some("SYNC: no match"));
    assert!(fe.status.as_deref().is_some_and(|s| s.contains("the other panel stays") && s.contains("b/only")), "{:?}", fe.status);
    assert!(!t.path().join("b/only").exists());
    // Outside of the pair, and back inside.
    go(&mut fe, "left", "");
    assert_eq!((here(&fe, 1), fe.sync_label()), (at("b/one/two"), Some("SYNC: no match")));
    go(&mut fe, "left", "a/one");
    assert_eq!((here(&fe, 1), fe.sync_label()), (at("b/one"), Some("SYNC")));
    // Into archives of the same name.
    let inside =
        |side: &str| json!({"kind": "archive", "container": {"kind": "local", "path": t.path().join(side).join("pack.zip")}, "entry": "/in"});
    run(&mut fe, "nav.goto", json!({"target": {"panel": "left"}, "location": inside("a")})).unwrap();
    assert!(here(&fe, 1).contains("b/pack.zip") && here(&fe, 1).contains("in"), "{}", here(&fe, 1));
    // Swapped panels keep their roots; off is off.
    run(&mut fe, "panel.swap", json!({})).unwrap();
    go(&mut fe, "right", "a/one/two");
    assert_eq!(here(&fe, 0), at("b/one/two"));
    key(&mut fe, Mods::ALT, Key::Char('s'));
    assert_eq!(fe.sync_label(), None);
    go(&mut fe, "right", "a");
    assert_eq!(here(&fe, 0), at("b/one/two"));
}

#[test]
fn tabs_change_their_order_and_the_shown_one_stays_shown() {
    let t = TempDir::new("tabs");
    for d in ["a/x", "a/y", "b"] {
        t.dir(d);
    }
    let mut fe = open(&t);
    for d in ["a/x", "a/y"] {
        run(&mut fe, "tab.open", json!({"location": {"kind": "local", "path": t.path().join(d)}})).unwrap();
    }
    let names = |fe: &Frontend| -> Vec<String> {
        let p = &fe.engine().session().panels[0];
        p.tabs.iter().map(|t| fe.engine().display_location(t.location.as_ref().unwrap()).rsplit('/').next().unwrap().to_owned()).collect()
    };
    assert_eq!(names(&fe), ["a", "x", "y"]);
    run(&mut fe, "tab.activate", json!({"index": 1})).unwrap();
    key(&mut fe, Mods::CTRL_SHIFT, Key::PageDown);
    assert_eq!((names(&fe), fe.engine().session().panels[0].active_tab), (vec!["a".into(), "y".into(), "x".to_owned()], 2));
    run(&mut fe, "tab.reorder", json!({"index": 0, "to": 1})).unwrap();
    assert_eq!((names(&fe), fe.engine().session().panels[0].active_tab), (vec!["y".into(), "a".into(), "x".to_owned()], 2));
    for bad in [json!({"index": 3, "to": 0}), json!({"index": 0, "to": 3}), json!({"index": 0})] {
        assert_eq!(run(&mut fe, "tab.reorder", bad).unwrap_err().code, ErrorCode::InvalidParams);
    }
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "the disk takes only names in UTF-8")]
fn names_and_paths_go_to_the_clipboard() {
    use std::os::unix::ffi::OsStringExt;
    let t = TempDir::new("clip");
    for f in ["a/one.txt", "a/two words.txt"] {
        t.file(f, b"");
    }
    t.dir("b");
    let mut fe = open(&t);
    run(&mut fe, "cursor.set", json!({"name": "two words.txt"})).unwrap();
    key(&mut fe, Mods::ALT, Key::Char('y'));
    assert_eq!(fe.take_clipboard().as_deref(), Some("two words.txt"));
    key(&mut fe, Mods { ctrl: false, shift: true, alt: true }, Key::Char('y'));
    assert_eq!(fe.take_clipboard().unwrap(), t.path().join("a/two words.txt").display().to_string());
    run(&mut fe, "selection.set", json!({"names": ["two words.txt", "one.txt"]})).unwrap();
    key(&mut fe, Mods::ALT, Key::Char('y'));
    assert_eq!(fe.take_clipboard().as_deref(), Some("one.txt\ntwo words.txt"));
    // A name nobody sees selects nothing at all.
    assert_eq!(run(&mut fe, "selection.set", json!({"names": ["one.txt", "ghost"]})).unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(fe.tab(0).selection.len(), 2);
    run(&mut fe, "selection.clear", json!({})).unwrap();
    run(&mut fe, "cursor.move", json!({"to": "first"})).unwrap();
    key(&mut fe, Mods::ALT, Key::Char('y'));
    assert_eq!(fe.take_clipboard(), None, "`..` has no name");
    // Bytes that are no text are said to be changed.
    std::fs::write(t.path().join("a").join(std::ffi::OsString::from_vec(b"bad\xff".to_vec())), b"").unwrap();
    run(&mut fe, "nav.refresh", json!({})).unwrap();
    let r = run(&mut fe, "selection.set", json!({"names": [{"name_bytes_hex": "626164ff"}]}))
        .and_then(|_| run(&mut fe, "clipboard.copy_name", json!({})));
    assert_eq!(r.unwrap()["exact"], false);
}

#[test]
fn permissions_sort_and_colour() {
    let t = TempDir::new("perm");
    for (n, mode) in [("a", 0o644), ("b", 0o600), ("c", 0o4755), ("d", 0o666), ("e", 0o444)] {
        let f = t.file(format!("a/{n}"), b"");
        std::fs::set_permissions(f, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    t.dir("b");
    let mut fe = open(&t);
    fe.act(Action::SortPermissions);
    settle(&mut fe);
    let names = |fe: &Frontend| fe.tab(0).view().iter().map(|e| e.name.display_lossy()).collect::<String>();
    assert_eq!(names(&fe), "ebadc");
    fe.act(Action::SortPermissions);
    settle(&mut fe);
    assert_eq!(names(&fe), "cdabe");
    let rules = json!([{"kind": "setuid", "color": "bad"}, {"kind": "writable_by_all", "color": "warn"}, {"kind": "read_only", "color": "muted"}]);
    run(&mut fe, "view.colors_set", json!({"enabled": true, "rules": rules})).unwrap();
    let colours: Vec<Option<String>> = fe.tab(0).view().iter().map(|e| fe.row_color(e)).collect();
    assert_eq!(colours, [Some("bad".into()), Some("warn".into()), None, None, Some("muted".into())]);
}

#[test]
fn ui_commands_reach_the_frontend_and_are_refused_without_one() {
    let t = TempDir::new("ui");
    t.file("a/apple", b"");
    t.file("a/banana", b"");
    t.dir("b");
    let mut fe = open(&t);
    run(&mut fe, "panel.resize", json!({"percent": 30})).unwrap();
    assert_eq!(fe.split(), 300);
    assert!(run(&mut fe, "panel.resize", json!({"percent": 2})).is_err());
    run(&mut fe, "panel.reset_split", json!({})).unwrap();
    assert_eq!(fe.split(), 500);
    run(&mut fe, "panel.maximize", json!({"target": {"panel": "right"}})).unwrap();
    assert!(fe.one_panel() && fe.active() == 1);
    run(&mut fe, "panel.maximize", json!({})).unwrap();
    assert!(fe.one_panel(), "twice is once");
    run(&mut fe, "panel.restore", json!({})).unwrap();
    assert!(!fe.one_panel());
    fe.focus(0);
    run(&mut fe, "view.quick_search", json!({"text": "ban"})).unwrap();
    assert_eq!((fe.quick.as_deref(), fe.tab(0).cursor.as_ref().unwrap().display_lossy()), (Some("ban"), "banana".to_owned()));
    fe.quick = None;
    run(&mut fe, "ui.dialog_open", json!({"dialog": "mkdir"})).unwrap();
    assert!(matches!(fe.dialog, Some(Dialog::Mkdir { .. })));
    run(&mut fe, "ui.dialog_close", json!({})).unwrap();
    assert!(fe.dialog.is_none());
    let e = run(&mut fe, "ui.dialog_open", json!({"dialog": "nonsense"})).unwrap_err();
    assert!(e.code == ErrorCode::InvalidParams && e.message.contains("goto") | e.message.contains("go_to"), "{}", e.message);

    let mut cli = Engine::new(Context::headless_cli());
    for c in
        ["panel.maximize", "panel.restore", "panel.reset_split", "clipboard.copy_name", "clipboard.copy_path", "ui.dialog_close", "view.quick_search"]
    {
        assert_eq!(headless(&mut cli, c, json!({})).unwrap_err().code, ErrorCode::UnsupportedContext, "{c}");
    }
}

#[test]
fn a_viewer_without_a_window_reads_text_and_hex() {
    let t = TempDir::new("viewer");
    let f = t.file("v.txt", "žluťoučký kůň\n".repeat(400).as_bytes());
    let whole = std::fs::read_to_string(&f).unwrap();
    let mut e = Engine::new(Context::headless_cli());
    let at = json!({"kind": "local", "path": f});
    let v = headless(&mut e, "file.view", json!({"location": at})).unwrap();
    assert_eq!((v["viewer"].clone(), v["size"].as_u64()), (json!(1), Some(whole.len() as u64)));
    let mut text = String::new();
    loop {
        // An odd length cuts characters in two; they arrive whole.
        let r = headless(&mut e, "viewer.read", json!({"viewer": 1, "length": 101})).unwrap();
        text += r["text"].as_str().unwrap();
        if r["eof"] == true {
            break;
        }
    }
    assert_eq!(text, whole);
    headless(&mut e, "viewer.mode_set", json!({"viewer": 1, "mode": "hex"})).unwrap();
    headless(&mut e, "viewer.goto", json!({"viewer": 1, "offset": 2})).unwrap();
    let r = headless(&mut e, "viewer.read", json!({"viewer": 1, "length": 4})).unwrap();
    assert!(r["text"].as_str().unwrap().starts_with("00000002  6c 75 c5 a5 "), "{r}");
    for bad in [json!({"viewer": 1, "offset": 1_000_000}), json!({"viewer": 1})] {
        assert!(headless(&mut e, "viewer.goto", bad).is_err());
    }
    assert!(headless(&mut e, "viewer.read", json!({"viewer": 1, "length": 1 << 20})).is_err());
    headless(&mut e, "viewer.close", json!({"viewer": 1})).unwrap();
    assert_eq!(headless(&mut e, "viewer.read", json!({"viewer": 1})).unwrap_err().code, ErrorCode::NotFound);
    assert!(headless(&mut e, "file.view", json!({"location": {"kind": "local", "path": t.path()}})).is_err(), "a directory");
    for n in 0..16 {
        assert!(headless(&mut e, "file.view", json!({"location": at})).is_ok(), "{n}");
    }
    assert_eq!(headless(&mut e, "file.view", json!({"location": at})).unwrap_err().code, ErrorCode::LimitExceeded);
}

#[test]
fn a_program_runs_only_when_it_is_one_and_after_a_yes() {
    let t = TempDir::new("exec");
    let f = t.file("run me", format!("#!/bin/sh\nprintf '%s|' \"$@\" > '{0}/o' && mv '{0}/o' '{0}/out'\n", t.path().display()).as_bytes());
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    let text = t.file("plain", b"hello");
    let mut e = Engine::new(Context::desktop().with_config_dir(t.path().join("config")).with_launch(vec!["true".into()]));
    let at = |p: &std::path::Path| json!({"kind": "local", "path": p});
    let ask = headless(&mut e, "file.execute", json!({"location": at(&f), "args": ["a b", "$(x)"]})).unwrap();
    assert_eq!(ask["confirm"]["kind"], "execute");
    headless(&mut e, "file.execute", json!({"location": at(&f), "args": ["a b", "$(x)"], "confirmed": true})).unwrap();
    let out = t.path().join("out");
    let start = std::time::Instant::now();
    while !out.exists() {
        assert!(start.elapsed().as_secs() < 10);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(std::fs::read_to_string(out).unwrap(), "a b|$(x)|", "arguments arrive exactly");
    assert_eq!(headless(&mut e, "file.execute", json!({"location": at(&text), "confirmed": true})).unwrap_err().code, ErrorCode::InvalidParams);
    assert!(headless(&mut e, "file.execute", json!({"location": at(&f), "args": [1], "confirmed": true})).is_err());
    let mut cli = Engine::new(Context::headless_cli());
    assert_eq!(headless(&mut cli, "file.execute", json!({"location": at(&f)})).unwrap_err().code, ErrorCode::PolicyDenied);
}

#[test]
fn mounted_disks_are_listed_and_only_they_open() {
    let t = TempDir::new("mounts");
    let mut e = Engine::new(Context::headless_cli());
    let m = headless(&mut e, "nav.mounts", json!({})).unwrap();
    let all = m["mounts"].as_array().unwrap();
    let root = all.iter().find(|m| m["location"]["path"] == "/").expect("the root is mounted");
    assert!(root["total"].as_u64() > Some(0) && root["filesystem"].is_string());
    assert!(!all.iter().any(|m| m["filesystem"] == "proc"));
    headless(&mut e, "nav.mount_open", json!({"location": root["location"]})).unwrap();
    let e2 = headless(&mut e, "nav.mount_open", json!({"location": {"kind": "local", "path": t.path()}})).unwrap_err();
    assert_eq!(e2.code, ErrorCode::NotFound);
}
