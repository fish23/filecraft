//! FC.07 Smart Open in the shared frontend (FC-OPEN-01, D-34 a): Enter on a program asks first
//! (or runs at once with `open.confirm_execute` off), Enter on a document goes to the opener,
//! and without the launch capability Enter still shows the file in the internal viewer.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Dialog, Frontend, Key, Mods, ScriptInput};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::settle;
use serde_json::json;

fn wait_for(p: &Path) -> Option<String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Ok(s) = std::fs::read_to_string(p) {
            return Some(s);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

struct Fx {
    t: TempDir,
    fe: Frontend,
    opened: PathBuf,
    ran: PathBuf,
}

fn fixture(launch: bool) -> Fx {
    let t = TempDir::new("fe-open");
    let opened = t.path().join("opened.txt");
    let ran = t.path().join("ran.txt");
    let opener = t.file("bin/opener", format!("#!/bin/sh\nprintf '%s\\n' \"$1\" > '{}'\n", opened.display()).as_bytes());
    std::fs::set_permissions(&opener, std::fs::Permissions::from_mode(0o755)).unwrap();
    let script = t.file("a/script.sh", format!("#!/bin/sh\necho ran > '{}'\n", ran.display()).as_bytes());
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    t.file("a/notes.txt", b"hello notes\n");
    let mut ctx = Context::desktop().with_config_dir(t.path().join("config")).with_state_dir(t.path().join("state"));
    if launch {
        ctx = ctx.with_launch(vec![opener.into_os_string()]);
    }
    let mut fe = Frontend::new(Engine::new(ctx));
    fe.open(&t.path().join("a"), &t.path().join("a"));
    settle(&mut fe);
    Fx { t, fe, opened, ran }
}

fn key(fe: &mut Frontend, k: Key) {
    fe.handle_input(&mut ScriptInput::key(Mods::NONE, k));
    fe.tick();
    settle(fe);
}

fn to(fe: &mut Frontend, name: &str) {
    fe.handle_input(&mut ScriptInput::text(name));
    key(fe, Key::Escape);
}

#[test]
fn enter_on_a_program_asks_and_runs_once_confirmed() {
    let mut fx = fixture(true);
    to(&mut fx.fe, "scr");
    key(&mut fx.fe, Key::Enter);
    assert!(matches!(fx.fe.dialog, Some(Dialog::Execute { .. })), "asks first: {:?} {:?}", fx.fe.dialog, fx.fe.status);
    std::thread::sleep(Duration::from_millis(200));
    assert!(!fx.ran.exists(), "nothing ran yet");
    key(&mut fx.fe, Key::Escape);
    assert!(fx.fe.dialog.is_none());
    assert!(!fx.ran.exists(), "Esc does not run it");
    key(&mut fx.fe, Key::Enter);
    key(&mut fx.fe, Key::Enter);
    assert_eq!(wait_for(&fx.ran).as_deref(), Some("ran\n"), "Enter in the dialog runs it: {:?}", fx.fe.status);
}

#[test]
fn with_confirmation_off_enter_runs_the_program_at_once() {
    let mut fx = fixture(true);
    fx.fe.cmd("settings.set", json!({"key": "open.confirm_execute", "value": false})).unwrap();
    to(&mut fx.fe, "scr");
    key(&mut fx.fe, Key::Enter);
    assert!(fx.fe.dialog.is_none());
    assert_eq!(wait_for(&fx.ran).as_deref(), Some("ran\n"));
}

#[test]
fn in_a_terminal_frontend_the_program_waits_for_the_frontend() {
    let mut fx = fixture(true);
    fx.fe.terminal = true;
    fx.fe.cmd("settings.set", json!({"key": "open.confirm_execute", "value": false})).unwrap();
    to(&mut fx.fe, "scr");
    key(&mut fx.fe, Key::Enter);
    let l = fx.fe.engine_mut().take_foreground().expect("the TUI runs it in its terminal");
    assert_eq!(l.argv, [fx.t.path().join("a/script.sh").into_os_string()]);
}

#[test]
fn enter_on_a_document_goes_to_the_opener() {
    let mut fx = fixture(true);
    to(&mut fx.fe, "not");
    key(&mut fx.fe, Key::Enter);
    assert_eq!(wait_for(&fx.opened), Some(format!("{}\n", fx.t.path().join("a/notes.txt").display())));
    assert!(fx.fe.viewer.is_none(), "the opener shows it, not the internal viewer");
}

#[test]
fn without_the_launch_capability_enter_views_the_file() {
    let mut fx = fixture(false);
    to(&mut fx.fe, "scr");
    key(&mut fx.fe, Key::Enter);
    assert!(fx.fe.viewer.is_some(), "the internal viewer, as before Smart Open: {:?}", fx.fe.status);
    assert!(fx.fe.dialog.is_none());
}
