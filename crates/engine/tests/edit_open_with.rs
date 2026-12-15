//! FC.07 F4 editor (FC-VWR-02, D-29, D-34 c) and Open With (FC-OPEN-02): exact argv, no shell,
//! the configured editor first, terminals edit in the foreground, archives are never edited.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use filecraft_engine::{Context, Engine, default_terminal_editor, split_command};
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

fn recorder(t: &TempDir, name: &str, out: &Path) -> PathBuf {
    let p = t.file(
        format!("bin/{name}"),
        format!("#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{}.tmp'\nmv '{0}.tmp' '{0}'\n", out.display()).as_bytes(),
    );
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn wait_for(p: &Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Ok(s) = std::fs::read_to_string(p) {
            return s;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{} was not written", p.display());
}

struct Fx {
    t: TempDir,
    e: Engine,
    opened: PathBuf,
}

fn fixture() -> Fx {
    let t = TempDir::new("edit");
    let opened = t.path().join("opened.txt");
    let opener = recorder(&t, "opener", &opened);
    t.file("a/notes.txt", b"text\n");
    t.file("a/my notes ü", b"text\n");
    t.dir("spool");
    let mut w = fc_zip::Writer::new();
    w.add("doc.txt", b"zipped", fc_zip::Compression::Deflated).unwrap();
    w.add("prog", b"\x7fELF\x02\x01\x01x", fc_zip::Compression::Deflated).unwrap();
    t.file("a/z.zip", &w.finish().unwrap());
    let ctx = Context::headless_cli()
        .with_config_dir(t.path().join("config"))
        .with_state_dir(t.path().join("state"))
        .with_spool_dir(t.path().join("spool"))
        .with_launch(vec![opener.into_os_string()]);
    let mut e = Engine::new(ctx);
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(&t.path().join("a"))}));
    Fx { t, e, opened }
}

#[test]
fn f4_uses_the_configured_editor_with_the_exact_path() {
    let mut fx = fixture();
    let got = fx.t.path().join("edited.txt");
    let ed = recorder(&fx.t, "editor", &got);
    ok(&mut fx.e, "settings.set", json!({"key": "editor", "value": [ed.to_str().unwrap(), "--wait", "%f"]}));
    let p = fx.t.path().join("a/my notes ü");
    ok(&mut fx.e, "file.edit", json!({"location": loc(&p)}));
    assert_eq!(wait_for(&got), format!("--wait\n{}\n", p.display()));
    // In a terminal, the frontend runs the editor in the foreground.
    let v = ok(&mut fx.e, "file.edit", json!({"location": loc(&p), "terminal": true}));
    assert_eq!(v["opened"], "run_here", "{v}");
    let l = fx.e.take_foreground().expect("handed to the TUI");
    assert_eq!(l.argv, [ed.into_os_string(), "--wait".into(), p.clone().into_os_string()]);
}

#[test]
fn without_an_editor_setting_the_gui_uses_the_opener() {
    let mut fx = fixture();
    let p = fx.t.path().join("a/notes.txt");
    ok(&mut fx.e, "file.edit", json!({"location": loc(&p)}));
    assert_eq!(wait_for(&fx.opened), format!("{}\n", p.display()), "D-29: the desktop's application for the file");
}

#[test]
fn the_terminal_editor_comes_from_visual_editor_then_vim_nano_emacs_vi() {
    let has = |p: &str| p == "nano";
    assert_eq!(default_terminal_editor(Some("micro -x"), Some("vim"), &has), ["micro", "-x"]);
    assert_eq!(default_terminal_editor(None, Some("vim"), &has), ["vim"]);
    assert_eq!(default_terminal_editor(Some("  "), None, &has), ["nano"], "an empty $VISUAL does not count");
    // User 2026-12-15 (step 3a2): vim, nano, emacs, vi in this order, the first one installed.
    let only = |names: &'static [&'static str]| move |p: &str| names.contains(&p);
    assert_eq!(default_terminal_editor(None, None, &only(&["vi", "emacs", "nano", "vim"])), ["vim"]);
    assert_eq!(default_terminal_editor(None, None, &only(&["vi", "emacs", "nano"])), ["nano"]);
    assert_eq!(default_terminal_editor(None, None, &only(&["vi", "emacs"])), ["emacs"]);
    assert_eq!(default_terminal_editor(None, None, &only(&["vi"])), ["vi"]);
    assert!(default_terminal_editor(None, None, &|_| false).is_empty(), "none installed: no editor (file.edit says so)");
}

#[test]
fn files_in_archives_are_not_edited() {
    let mut fx = fixture();
    ok(&mut fx.e, "cursor.set", json!({"name": "z.zip"}));
    ok(&mut fx.e, "nav.enter", json!({}));
    ok(&mut fx.e, "cursor.set", json!({"name": "doc.txt"}));
    let v = run(&mut fx.e, "file.edit", json!({}));
    assert_eq!(code(&v), "policy_denied", "D-34 c: {v}");
    assert!(v["error"]["message"].as_str().unwrap().contains("copy"), "and says what to do instead: {v}");
}

#[test]
fn open_with_runs_the_given_program_and_can_remember_it() {
    let mut fx = fixture();
    let got = fx.t.path().join("with.txt");
    let prog = recorder(&fx.t, "with", &got);
    let p = fx.t.path().join("a/notes.txt");
    ok(&mut fx.e, "file.open_with", json!({"location": loc(&p), "argv": [prog.to_str().unwrap(), "-r", "%f"]}));
    assert_eq!(wait_for(&got), format!("-r\n{}\n", p.display()));
    assert!(ok(&mut fx.e, "association.list", json!({}))["associations"].as_array().unwrap().is_empty(), "once, not remembered");
    std::fs::remove_file(&got).unwrap();
    ok(&mut fx.e, "file.open_with", json!({"location": loc(&p), "argv": [prog.to_str().unwrap()], "always": true}));
    assert_eq!(wait_for(&got), format!("{}\n", p.display()), "no %f: the path is appended");
    let list = ok(&mut fx.e, "association.list", json!({}));
    assert_eq!(list["associations"][0]["match"], "*.txt", "Always Open With: by extension: {list}");
    std::fs::remove_file(&got).unwrap();
    ok(&mut fx.e, "file.open", json!({"location": loc(&p)}));
    assert_eq!(wait_for(&got), format!("{}\n", p.display()), "Enter uses it from now on");
    assert_eq!(code(&run(&mut fx.e, "file.open_with", json!({"location": loc(&p), "argv": []}))), "invalid_params");
}

#[test]
fn open_with_never_runs_a_program_from_an_archive() {
    let mut fx = fixture();
    let got = fx.t.path().join("with.txt");
    let prog = recorder(&fx.t, "with", &got);
    ok(&mut fx.e, "cursor.set", json!({"name": "z.zip"}));
    ok(&mut fx.e, "nav.enter", json!({}));
    ok(&mut fx.e, "cursor.set", json!({"name": "prog"}));
    assert_eq!(code(&run(&mut fx.e, "file.open_with", json!({"argv": [prog.to_str().unwrap()]}))), "policy_denied", "FC-OPEN-04");
    ok(&mut fx.e, "cursor.set", json!({"name": "doc.txt"}));
    ok(&mut fx.e, "file.open_with", json!({"argv": [prog.to_str().unwrap()]}));
    let path = wait_for(&got);
    assert!(Path::new(path.trim_end()).starts_with(fx.t.path().join("spool")), "a private copy: {path}");
}

#[test]
fn editing_and_open_with_need_the_launch_capability() {
    let t = TempDir::new("edit-policy");
    let f = t.file("a/notes.txt", b"x");
    let mut e = Engine::new(Context::headless_cli());
    assert_eq!(code(&run(&mut e, "file.edit", json!({"location": loc(&f)}))), "policy_denied");
    assert_eq!(code(&run(&mut e, "file.open_with", json!({"location": loc(&f), "argv": ["/bin/true"]}))), "policy_denied");
}

#[test]
fn command_lines_split_like_a_shell_without_one() {
    assert_eq!(split_command(r#"code --wait "my dir/x" 'a b' c\ d"#), ["code", "--wait", "my dir/x", "a b", "c d"]);
    assert_eq!(split_command("  gedit   %f "), ["gedit", "%f"]);
    assert_eq!(split_command("echo $HOME; rm -rf / `x`"), ["echo", "$HOME;", "rm", "-rf", "/", "`x`"], "nothing is expanded or run");
    assert!(split_command("   ").is_empty());
}
