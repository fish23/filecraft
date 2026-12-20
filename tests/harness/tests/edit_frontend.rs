//! FC.07 F4 and Open With in the shared frontend (D-29, D-34 c): F4 edits, a file in an archive
//! offers a copy in the other panel instead, Shift+Enter asks which program opens the file.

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
    got: PathBuf,
    prog: PathBuf,
}

fn fixture() -> Fx {
    let t = TempDir::new("fe-edit");
    let got = t.path().join("got.txt");
    let prog = t.file(
        "bin/rec",
        format!("#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{0}.part'; mv '{0}.part' '{0}'\n", got.display()).as_bytes(),
    );
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    t.file("a/notes.txt", b"hello\n");
    let mut w = fc_zip::Writer::new();
    w.add("doc.txt", b"zipped", fc_zip::Compression::Deflated).unwrap();
    t.file("a/z.zip", &w.finish().unwrap());
    t.dir("b");
    t.dir("spool");
    let ctx = Context::desktop()
        .with_config_dir(t.path().join("config"))
        .with_state_dir(t.path().join("state"))
        .with_spool_dir(t.path().join("spool"))
        .with_launch(vec!["/bin/true".into()]);
    let mut fe = Frontend::new(Engine::new(ctx));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    settle(&mut fe);
    Fx { t, fe, got, prog }
}

fn key(fe: &mut Frontend, m: Mods, k: Key) {
    fe.handle_input(&mut ScriptInput::key(m, k));
    fe.tick();
    settle(fe);
}

fn to(fe: &mut Frontend, name: &str) {
    fe.handle_input(&mut ScriptInput::text(name));
    key(fe, Mods::NONE, Key::Escape);
}

#[test]
fn f4_edits_with_the_configured_editor() {
    let mut fx = fixture();
    fx.fe.cmd("settings.set", json!({"key": "editor", "value": [fx.prog.to_str().unwrap(), "%f"]})).unwrap();
    to(&mut fx.fe, "not");
    key(&mut fx.fe, Mods::NONE, Key::F(4));
    assert_eq!(wait_for(&fx.got), Some(format!("{}\n", fx.t.path().join("a/notes.txt").display())), "{:?}", fx.fe.status);
    // A terminal frontend runs the editor itself.
    fx.fe.terminal = true;
    key(&mut fx.fe, Mods::NONE, Key::F(4));
    assert!(fx.fe.engine_mut().take_foreground().is_some());
}

#[test]
fn f4_in_an_archive_offers_a_copy_in_the_other_panel() {
    let mut fx = fixture();
    to(&mut fx.fe, "z.z");
    key(&mut fx.fe, Mods::NONE, Key::Enter);
    to(&mut fx.fe, "doc");
    key(&mut fx.fe, Mods::NONE, Key::F(4));
    assert!(matches!(fx.fe.dialog, Some(Dialog::EditCopy { .. })), "D-34 c: {:?} {:?}", fx.fe.dialog, fx.fe.status);
    key(&mut fx.fe, Mods::NONE, Key::Enter);
    assert_eq!(std::fs::read(fx.t.path().join("b/doc.txt")).ok().as_deref(), Some(&b"zipped"[..]), "copied out: {:?}", fx.fe.status);
    assert!(fx.fe.status.as_deref().is_some_and(|s| s.contains("F4")), "and says how to edit it: {:?}", fx.fe.status);
}

#[test]
fn shift_enter_opens_with_a_typed_program_and_can_remember_it() {
    let mut fx = fixture();
    to(&mut fx.fe, "not");
    key(&mut fx.fe, Mods::SHIFT, Key::Enter);
    assert!(matches!(fx.fe.dialog, Some(Dialog::OpenWith { .. })), "{:?}", fx.fe.dialog);
    fx.fe.dialog.as_mut().and_then(Dialog::field_mut).unwrap().push_str(&format!("'{}' --flag %f", fx.prog.display()));
    if let Some(Dialog::OpenWith { always, .. }) = fx.fe.dialog.as_mut() {
        *always = true;
    }
    key(&mut fx.fe, Mods::NONE, Key::Enter);
    assert_eq!(wait_for(&fx.got), Some(format!("--flag\n{}\n", fx.t.path().join("a/notes.txt").display())), "{:?}", fx.fe.status);
    let list = fx.fe.cmd("association.list", json!({})).unwrap();
    assert_eq!(list["associations"][0]["match"], "*.txt", "{list}");
}
