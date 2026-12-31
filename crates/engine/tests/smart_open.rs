//! FC.07 Smart Open (FC-OPEN-01–05, D-34 a): `file.open` decides by the object, launches with an
//! exact argv and no shell, asks before running a program unless `open.confirm_execute` is off,
//! never runs anything from an archive, and launching is a capability of its own.
//!
//! Nothing here starts `xdg-open`: the opener and the associations are recorder scripts that
//! write the argv they got, one argument per line, into a file of the test.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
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

fn code(v: &Value) -> String {
    v["error"]["code"].as_str().unwrap_or("<ok>").to_owned()
}

fn loc(p: &Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

/// A script that writes its arguments, one per line, to `out`.
fn recorder(t: &TempDir, name: &str, out: &Path) -> PathBuf {
    let p = t.file(
        format!("bin/{name}"),
        format!("#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{}.tmp'\nmv '{0}.tmp' '{0}'\n", out.display()).as_bytes(),
    );
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn executable(p: &Path) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Waits (bounded) for a file a launched program writes.
fn wait_for(p: &Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Ok(s) = std::fs::read_to_string(p) {
            return s;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{} was not written by the launched program", p.display());
}

struct Fx {
    t: TempDir,
    e: Engine,
    /// What the opener got.
    opened: PathBuf,
}

/// `a/` with documents and programs; the opener is a recorder.
fn fixture(confirm: Option<bool>) -> Fx {
    let t = TempDir::new("open");
    let opened = t.path().join("opened.txt");
    let opener = recorder(&t, "opener", &opened);
    t.file("a/notes.txt", b"plain text\n");
    t.file("a/my file ü.txt", b"unicode and spaces\n");
    t.file("a/--help; rm -rf x", b"hostile name\n");
    let marker = t.path().join("ran.txt");
    executable(&t.file("a/script.sh", format!("#!/bin/sh\necho ran > '{}'\n", marker.display()).as_bytes()));
    executable(&t.file("a/text-with-x.txt", b"just text, executable bit set\n"));
    executable(&t.file("a/fake-elf", b"\x7fELF\x02\x01\x01garbage"));
    t.file("a/elf-no-x", b"\x7fELF\x02\x01\x01garbage");
    t.dir("spool");
    let ctx = Context::headless_cli()
        .with_config_dir(t.path().join("config"))
        .with_state_dir(t.path().join("state"))
        .with_spool_dir(t.path().join("spool"))
        .with_launch(vec![opener.into_os_string()]);
    let mut e = Engine::new(ctx);
    if let Some(c) = confirm {
        ok(&mut e, "settings.set", json!({"key": "open.confirm_execute", "value": c}));
    }
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(&t.path().join("a"))}));
    Fx { t, e, opened }
}

fn open(fx: &mut Fx, name: &str, extra: Value) -> Value {
    let mut p = json!({"location": loc(&fx.t.path().join("a").join(name))});
    if let (Some(p), Value::Object(x)) = (p.as_object_mut(), extra) {
        p.extend(x);
    }
    run(&mut fx.e, "file.open", p)
}

#[test]
fn a_document_goes_to_the_opener_with_its_exact_path() {
    let mut fx = fixture(None);
    for name in ["notes.txt", "my file ü.txt", "--help; rm -rf x"] {
        let _ = std::fs::remove_file(&fx.opened);
        let v = open(&mut fx, name, json!({}));
        assert_eq!(v["status"], "ok", "{name}: {v}");
        assert_eq!(v["data"]["opened"], "launched", "{v}");
        let argv = wait_for(&fx.opened);
        assert_eq!(argv, format!("{}\n", fx.t.path().join("a").join(name).display()), "one argument, exactly the path, no shell");
    }
    // The cursor form works too (Enter in a panel).
    let _ = std::fs::remove_file(&fx.opened);
    ok(&mut fx.e, "cursor.set", json!({"name": "notes.txt"}));
    ok(&mut fx.e, "file.open", json!({}));
    assert!(wait_for(&fx.opened).ends_with("notes.txt\n"));
}

#[test]
fn text_with_the_executable_bit_and_elf_without_it_are_documents() {
    let mut fx = fixture(None);
    for name in ["text-with-x.txt", "elf-no-x"] {
        let _ = std::fs::remove_file(&fx.opened);
        let v = open(&mut fx, name, json!({}));
        assert_eq!(v["data"]["opened"], "launched", "{name} is opened, not run: {v}");
        assert!(wait_for(&fx.opened).ends_with(&format!("{name}\n")));
    }
}

#[test]
fn a_program_asks_first_by_default_and_runs_once_confirmed() {
    let mut fx = fixture(None);
    let marker = fx.t.path().join("ran.txt");
    let v = open(&mut fx, "script.sh", json!({}));
    assert_eq!(v["data"]["confirm"]["kind"], "execute", "D-34: open.confirm_execute is on by default: {v}");
    std::thread::sleep(Duration::from_millis(200));
    assert!(!marker.exists(), "nothing runs before the answer");
    let v = open(&mut fx, "script.sh", json!({"confirmed": true}));
    assert_eq!(v["data"]["opened"], "executed", "{v}");
    assert_eq!(wait_for(&marker), "ran\n");
    assert!(!fx.opened.exists(), "a program is run, not handed to the opener");
}

#[test]
fn with_confirmation_off_a_program_runs_at_once() {
    let mut fx = fixture(Some(false));
    let v = open(&mut fx, "script.sh", json!({}));
    assert_eq!(v["data"]["opened"], "executed", "{v}");
    assert_eq!(wait_for(&fx.t.path().join("ran.txt")), "ran\n");
}

#[test]
fn in_a_terminal_the_program_is_handed_to_the_frontend() {
    let mut fx = fixture(Some(false));
    let v = open(&mut fx, "script.sh", json!({"terminal": true}));
    assert_eq!(v["data"]["opened"], "run_here", "{v}");
    let l = fx.e.take_foreground().expect("the TUI runs it in the foreground");
    assert_eq!(l.argv, [fx.t.path().join("a/script.sh").into_os_string()]);
    assert_eq!(l.cwd.as_deref(), Some(fx.t.path().join("a").as_path()), "in the panel's directory");
    assert!(fx.e.take_foreground().is_none(), "taken once");
    std::thread::sleep(Duration::from_millis(200));
    assert!(!fx.t.path().join("ran.txt").exists(), "the engine itself did not run it");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "macOS gives an unknown program to /bin/sh")]
fn a_broken_program_reports_a_readable_error() {
    let mut fx = fixture(Some(false));
    let v = open(&mut fx, "fake-elf", json!({}));
    assert_eq!(v["status"], "error", "a fake ELF cannot be executed: {v}");
    assert!(v["error"]["message"].as_str().unwrap().contains("fake-elf"), "{v}");
}

#[test]
fn a_user_association_wins_over_the_system_opener() {
    let mut fx = fixture(None);
    let got = fx.t.path().join("assoc.txt");
    let prog = recorder(&fx.t, "assoc", &got);
    ok(&mut fx.e, "association.set", json!({"match": "*.TXT", "argv": [prog.to_str().unwrap(), "--flag", "%f"]}));
    let list = ok(&mut fx.e, "association.list", json!({}));
    assert_eq!(list["associations"][0]["match"], "*.TXT", "{list}");
    ok(&mut fx.e, "file.open", json!({"location": loc(&fx.t.path().join("a/notes.txt"))}));
    assert_eq!(wait_for(&got), format!("--flag\n{}\n", fx.t.path().join("a/notes.txt").display()), "mask matches case-insensitively, %f is the path");
    assert!(!fx.opened.exists());
    // By media type, too: text/markdown is not matched by *.TXT.
    ok(&mut fx.e, "association.set", json!({"match": "*.TXT", "argv": [prog.to_str().unwrap(), "%f"]}));
    assert_eq!(ok(&mut fx.e, "association.list", json!({}))["associations"].as_array().unwrap().len(), 1, "set replaces the rule for the same match");
    ok(&mut fx.e, "association.remove", json!({"match": "*.TXT"}));
    assert!(ok(&mut fx.e, "association.list", json!({}))["associations"].as_array().unwrap().is_empty());
    ok(&mut fx.e, "association.set", json!({"match": "*.log", "argv": ["x"]}));
    ok(&mut fx.e, "association.reset", json!({}));
    assert!(ok(&mut fx.e, "association.list", json!({}))["associations"].as_array().unwrap().is_empty());
    let bad = run(&mut fx.e, "association.set", json!({"match": "*.txt", "argv": []}));
    assert_eq!(code(&bad), "invalid_params", "an empty argv is refused: {bad}");
}

#[test]
fn a_missing_program_is_a_readable_error() {
    let mut fx = fixture(None);
    ok(&mut fx.e, "association.set", json!({"match": "*.txt", "argv": ["/nonexistent/viewer", "%f"]}));
    let v = open(&mut fx, "notes.txt", json!({}));
    assert_eq!(v["status"], "error", "{v}");
    assert!(v["error"]["message"].as_str().unwrap().contains("/nonexistent/viewer"), "names the program: {v}");
}

#[test]
fn nothing_runs_from_an_archive_and_documents_open_as_a_private_copy() {
    let mut fx = fixture(Some(false));
    let mut w = fc_zip::Writer::new();
    w.add("doc.txt", b"inside the zip", fc_zip::Compression::Deflated).unwrap();
    w.add("prog", b"\x7fELF\x02\x01\x01garbage", fc_zip::Compression::Deflated).unwrap();
    w.add("run.sh", b"#!/bin/sh\necho no\n", fc_zip::Compression::Deflated).unwrap();
    fx.t.file("a/z.zip", &w.finish().unwrap());
    ok(&mut fx.e, "nav.refresh", json!({}));
    ok(&mut fx.e, "cursor.set", json!({"name": "z.zip"}));
    ok(&mut fx.e, "nav.enter", json!({}));
    for name in ["prog", "run.sh"] {
        ok(&mut fx.e, "cursor.set", json!({"name": name}));
        let v = run(&mut fx.e, "file.open", json!({"confirmed": true}));
        assert_eq!(code(&v), "policy_denied", "FC-OPEN-04: {name} is never run from an archive: {v}");
    }
    ok(&mut fx.e, "cursor.set", json!({"name": "doc.txt"}));
    ok(&mut fx.e, "file.open", json!({}));
    let path = wait_for(&fx.opened);
    let path = Path::new(path.trim_end());
    assert!(path.starts_with(fx.t.path().join("spool")), "a private copy in the cache, not inside the archive: {}", path.display());
    assert_eq!(std::fs::read(path).unwrap(), b"inside the zip");
    let mode = std::fs::metadata(path).unwrap().permissions().mode();
    assert_eq!(mode & 0o222, 0, "the copy is read-only (no write-back): {mode:o}");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn launching_is_a_capability_of_its_own() {
    let t = TempDir::new("open-policy");
    let f = t.file("a/notes.txt", b"x");
    let params = json!({"location": loc(&f)});
    // CLI without the capability.
    let mut e = Engine::new(Context::headless_cli());
    assert_eq!(code(&run(&mut e, "file.open", params.clone())), "policy_denied");
    // Desktop without an opener configured.
    let mut e = Engine::new(Context::desktop());
    assert_eq!(code(&run(&mut e, "file.open", params.clone())), "policy_denied");
    // A restricted session never launches, even with an opener: the program would not be confined.
    let (access, _) = AccessArgs::extract(vec!["--root".into(), t.path().into()]).unwrap();
    let policy = AccessPolicy::resolve(&access, t.path(), LaunchKind::Local).unwrap().unwrap();
    let ctx = Context::headless_cli().with_launch(vec!["/bin/true".into()]).with_access(std::sync::Arc::new(policy));
    let mut e = Engine::new(ctx);
    assert_eq!(code(&run(&mut e, "file.open", json!({"location": {"kind": "local", "path": "/a/notes.txt"}}))), "policy_denied");
    // Automation cannot change associations either (FC-OPEN-05: they must not bypass the policy).
    let (access, _) = AccessArgs::extract(vec!["--root".into(), t.path().into(), "--write-root".into(), "*".into()]).unwrap();
    let policy = AccessPolicy::resolve(&access, t.path(), LaunchKind::Automation).unwrap().unwrap();
    let mut e = Engine::new(Context::automation(std::sync::Arc::new(policy)).unwrap());
    assert_eq!(code(&run(&mut e, "association.set", json!({"match": "*", "argv": ["sh", "-c", "x"]}))), "policy_denied");
}
