//! FC-OPEN-02, D-49: one program for each group of files; own rules come first, the system last.

use std::path::Path;
use std::time::{Duration, Instant};

use filecraft_engine::{Context, Engine, join_command, split_command};
use filecraft_model::{CommandEnvelope, ResponseEnvelope};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(e: &mut Engine, command: &str, params: Value) -> Result<Value, filecraft_model::FcError> {
    match e.execute(&CommandEnvelope { request_id: "t".into(), command: command.into(), params }) {
        ResponseEnvelope::Ok { data, .. } => Ok(data),
        ResponseEnvelope::Error { error, .. } => Err(error),
        other => panic!("{other:?}"),
    }
}

/// A program that writes its name and arguments into `out`.
fn program(t: &TempDir, name: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let p = t.file(
        format!("bin/{name}"),
        format!("#!/bin/sh\nprintf '%s' \"{name}:$*\" > '{0}/o' && mv '{0}/o' '{0}/out'\n", t.path().display()).as_bytes(),
    );
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.display().to_string()
}

fn ran(t: &TempDir) -> String {
    let out = t.path().join("out");
    let start = Instant::now();
    while !out.exists() {
        assert!(start.elapsed() < Duration::from_secs(10), "nothing ran");
        std::thread::sleep(Duration::from_millis(2));
    }
    let s = std::fs::read_to_string(&out).unwrap();
    std::fs::remove_file(&out).unwrap();
    s
}

fn at(p: &Path) -> Value {
    json!({"kind": "local", "path": p})
}

#[test]
fn each_group_opens_with_its_program_rules_first_and_the_system_last() {
    let t = TempDir::new("groups");
    let [system, docs, code, rule] = ["system", "docs", "code", "rule"].map(|n| program(&t, n));
    let mut e = Engine::new(Context::desktop().with_config_dir(t.path().join("config")).with_launch(vec![system.into()]));
    run(&mut e, "settings.set", json!({"key": "open.documents", "value": [docs]})).unwrap();
    run(&mut e, "settings.set", json!({"key": "open.source", "value": [code, "--at", "%f", "end"]})).unwrap();
    for (name, want) in [
        ("a.PDF", "docs:{}"),
        ("main.rs", "code:--at {} end"),
        ("Makefile", "code:--at {} end"),
        ("song.mp3", "system:{}"),
        ("what.ever", "system:{}"),
        (".rs", "system:{}"),
    ] {
        let f = t.file(format!("d/{name}"), b"text");
        run(&mut e, "file.open", json!({"location": at(&f)})).unwrap();
        assert_eq!(ran(&t), want.replace("{}", &f.display().to_string()), "{name}");
    }
    run(&mut e, "association.set", json!({"match": "*.rs", "argv": [rule]})).unwrap();
    let f = t.path().join("d/main.rs");
    run(&mut e, "file.open", json!({"location": at(&f)})).unwrap();
    assert!(ran(&t).starts_with("rule:"), "an own rule wins over the group");
    assert!(run(&mut e, "settings.set", json!({"key": "open.video", "value": [""]})).is_err());
    run(&mut e, "settings.set", json!({"key": "open.documents", "value": ["/no/such/program"]})).unwrap();
    let err = run(&mut e, "file.open", json!({"location": at(&t.path().join("d/a.PDF"))})).unwrap_err();
    assert!(err.message.contains("/no/such/program"), "{}", err.message);
}

#[test]
fn a_terminal_program_runs_in_the_foreground_of_the_terminal_frontend() {
    let t = TempDir::new("groups-vim");
    let vim = program(&t, "vim");
    let mut e = Engine::new(Context::desktop().with_config_dir(t.path().join("config")).with_launch(vec!["true".into()]));
    run(&mut e, "settings.set", json!({"key": "open.source", "value": [vim]})).unwrap();
    let f = t.file("d/x.c", b"int x;");
    let r = run(&mut e, "file.open", json!({"location": at(&f), "terminal": true})).unwrap();
    assert_eq!(r["opened"], "run_here");
    let l = e.take_foreground().unwrap();
    assert_eq!(l.argv, [std::ffi::OsString::from(&vim), f.into_os_string()]);
}

#[test]
fn a_command_line_survives_being_shown_and_read_again() {
    for argv in [vec!["vim"], vec!["/opt/My App/run", "-x", "a\"b\\c", "it's", "%f"], vec!["x", ""]] {
        assert_eq!(split_command(&join_command(&argv)), argv);
    }
}
