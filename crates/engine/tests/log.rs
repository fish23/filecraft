//! FC-SET-03: what the engine writes into the log, and what it does not.

use std::sync::Arc;

use filecraft_engine::{Context, Engine, LogLevel, settings::Settings};
use filecraft_model::CommandEnvelope;
use filecraft_platform::log::Log;
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(e: &mut Engine, command: &str, params: Value) {
    e.execute(&CommandEnvelope { request_id: "t".into(), command: command.into(), params });
}

#[test]
fn operations_and_failures_are_there_names_and_contents_are_not() {
    let t = TempDir::new("elog");
    let secret = t.file("a/tajny-plat.txt", b"content-42");
    t.dir("b");
    let log = Arc::new(Log::new(&t.path().join("log"), Some(LogLevel::Info)));
    let mut e = Engine::new(Context::headless_cli().with_log(log.clone()));
    let at = |p: &std::path::Path| json!({"kind": "local", "path": p});
    let copy = json!({"sources": [at(&secret)], "dest": at(&t.path().join("b"))});
    run(&mut e, "file.copy", copy.clone());
    run(&mut e, "file.copy", copy); // exists: fails
    run(&mut e, "nav.goto", json!({"location": at(&t.path().join("nikde-tady"))}));
    run(&mut e, "made.up tajny", json!({}));
    let text = std::fs::read_to_string(log.path()).unwrap();
    assert!(text.contains("INFO  [") && text.contains("file.copy completed: 1 done, 0 failed"), "{text}");
    assert!(text.contains("file.copy failed: 0 done, 1 failed already_exists"), "{text}");
    assert!(text.contains("nav.goto: not_found") && text.contains("unknown command: unknown_command"), "{text}");
    for hidden in ["tajny", "nikde", "content-42", t.path().to_str().unwrap()] {
        assert!(!text.contains(hidden), "{hidden} in {text}");
    }
    run(&mut e, "settings.set", json!({"key": "log.level", "value": "off"}));
    let before = std::fs::read(log.path()).unwrap();
    run(&mut e, "nav.goto", json!({"location": at(&t.path().join("x"))}));
    assert_eq!(std::fs::read(log.path()).unwrap(), before);
}

#[test]
fn settings_are_diagnosed_without_touching_them() {
    let t = TempDir::new("diag");
    assert!(Settings::diagnose(t.path()).is_empty(), "no settings are no problem");
    for (text, want) in [
        ("{\"terminal.height\": 1000, \"theme\": \"x\", \"from.later\": 1}", "terminal.height"),
        ("{\"theme\": ", "damaged at line 1"),
        ("[1]", "not a settings file"),
    ] {
        let f = t.file("settings.json", text.as_bytes());
        let found = Settings::diagnose(t.path());
        assert!(found.len() == 1 && found[0].contains(want), "{found:?}");
        assert_eq!(std::fs::read_to_string(f).unwrap(), text);
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 1, "nothing is moved aside");
    }
}
