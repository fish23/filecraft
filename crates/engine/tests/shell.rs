//! D-39 Ctrl+O: a shell in the active panel's directory. In a terminal the TUI runs `$SHELL` in
//! the foreground (exit returns); the GUI starts a terminal there (`terminal.program`, `$TERMINAL`
//! or a known one). Only on a local directory and only where programs may be launched.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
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
    assert_eq!(v["status"], "ok", "{command}: {v}");
    v["data"].clone()
}

fn code(v: &Value) -> String {
    v["error"]["code"].as_str().unwrap_or("<ok>").to_owned()
}

fn loc(p: &Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

/// A fake terminal: writes its working directory and arguments to `out`.
fn fake_terminal(t: &TempDir, out: &Path) -> PathBuf {
    let p = t.file(
        "bin/term",
        format!("#!/bin/sh\n{{ pwd; for a in \"$@\"; do printf '%s\\n' \"$a\"; done; }} > '{0}.tmp'\nmv '{0}.tmp' '{0}'\n", out.display()).as_bytes(),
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

fn engine(t: &TempDir) -> Engine {
    let ctx = Context::headless_cli()
        .with_config_dir(t.path().join("config"))
        .with_state_dir(t.path().join("state"))
        .with_launch(vec!["/bin/true".into()]);
    Engine::new(ctx)
}

#[test]
fn in_a_terminal_the_shell_runs_here_in_the_panels_directory() {
    let t = TempDir::new("shell-tui");
    let dir = t.dir("work dir ü");
    let mut e = engine(&t);
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(&dir)}));
    let v = ok(&mut e, "shell.open", json!({"target": {"panel": "left"}, "terminal": true}));
    assert_eq!(v["opened"], "run_here", "{v}");
    let l = e.take_foreground().expect("handed to the TUI");
    let shell = std::env::var_os("SHELL").filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
    assert_eq!(l.argv, [shell], "$SHELL, else /bin/sh, without arguments");
    assert_eq!(l.cwd.as_deref(), Some(dir.as_path()));
}

#[test]
fn the_gui_starts_a_terminal_in_the_panels_directory() {
    let t = TempDir::new("shell-gui");
    let dir = t.dir("there");
    let out = t.path().join("term.txt");
    let term = fake_terminal(&t, &out);
    let mut e = engine(&t);
    ok(&mut e, "settings.set", json!({"key": "terminal.program", "value": [term.to_str().unwrap()]}));
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(&dir)}));
    ok(&mut e, "shell.open", json!({"target": {"panel": "left"}}));
    assert_eq!(wait_for(&out), format!("{}\n", dir.display()), "started in the directory, no arguments");
    assert!(e.take_foreground().is_none(), "nothing for a terminal frontend");
}

#[test]
fn only_a_local_directory_where_launching_is_allowed() {
    let t = TempDir::new("shell-deny");
    let dir = t.dir("d");
    let mut w = fc_zip::Writer::new();
    w.add("x.txt", b"x", fc_zip::Compression::Deflated).unwrap();
    let zip = t.file("d/z.zip", &w.finish().unwrap());
    let mut e = engine(&t);
    let arch = json!({"kind": "archive", "container": loc(&zip), "entry": "/"});
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": arch}));
    assert_eq!(code(&run(&mut e, "shell.open", json!({"target": {"panel": "left"}, "terminal": true}))), "policy_denied", "not inside an archive");
    // Automation never launches (scope `launch`).
    let mut a = Engine::new(Context::headless_cli());
    ok(&mut a, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(&dir)}));
    assert_eq!(code(&run(&mut a, "shell.open", json!({"target": {"panel": "left"}, "terminal": true}))), "policy_denied");
}
