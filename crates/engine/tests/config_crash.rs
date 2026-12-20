//! FC-SET-01, FC-THM-03, FC-MOD-05: the process dies while it saves the settings or a theme, and
//! the settings file comes from another version.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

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

fn engine(base: &Path) -> Engine {
    Engine::new(Context::headless_cli().with_config_dir(base.join("config")))
}

fn file(base: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(base.join("config/settings.json")).unwrap()).unwrap()
}

/// Saves all the time until it is killed: both settings always change together.
#[test]
#[ignore = "child process of the crash test"]
fn saving_child() {
    let Ok(base) = std::env::var("FC_SAVE_CHILD") else { return };
    let base = PathBuf::from(base);
    let mut e = engine(&base);
    // A long editor command makes the file large enough to be caught half written.
    let long = |i: u64| json!((0..60).map(|n| format!("{n}-{}", char::from(b'a' + (i % 26) as u8).to_string().repeat(2000))).collect::<Vec<_>>());
    for i in 0u64.. {
        ok(&mut e, "settings.set", json!({"key": "editor", "value": long(i)}));
        let colour = format!("#{:02x}{:02x}{:02x}", i % 256, i % 256, i % 256);
        ok(&mut e, "theme.set_token", json!({"id": "mine", "mode": "dark", "token": "surface.panel", "value": colour}));
        std::fs::write(base.join("saving"), b"").unwrap();
    }
}

#[test]
fn a_kill_while_saving_never_damages_settings_or_a_theme() {
    let t = TempDir::new("save-kill");
    let mut e = engine(t.path());
    ok(&mut e, "theme.clone", json!({"id": "craft.nord", "new_id": "mine"}));
    ok(&mut e, "settings.set", json!({"key": "archives.max_depth", "value": 7}));
    drop(e);
    for round in 0..25u64 {
        let _ = std::fs::remove_file(t.path().join("saving"));
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["saving_child", "--exact", "--ignored", "--test-threads=1"])
            .env("FC_SAVE_CHILD", t.path())
            .spawn()
            .unwrap();
        let start = std::time::Instant::now();
        while !t.path().join("saving").exists() {
            assert!(start.elapsed() < Duration::from_secs(20), "the child never saved");
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_micros(700 * round));
        child.kill().unwrap();
        child.wait().unwrap();
        let mut e = engine(t.path());
        assert!(ok(&mut e, "session.inspect", json!({})).get("notice").is_none_or(Value::is_null));
        assert_eq!(ok(&mut e, "settings.get", json!({"key": "archives.max_depth"}))["value"], 7, "round {round}");
        let editor = ok(&mut e, "settings.get", json!({"key": "editor"}))["value"].as_array().unwrap().clone();
        assert_eq!(editor.len(), 60, "round {round}: a whole value");
        let theme = ok(&mut e, "theme.get", json!({"id": "mine"}));
        assert!(theme["dark"]["surface.panel"].as_str().is_some_and(|c| c.len() == 7), "round {round}: {theme}");
    }
    // Nothing is called corrupt, and what the kills left is swept at a later start.
    let all = |dir: &str| -> Vec<String> {
        std::fs::read_dir(t.path().join(dir)).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
    };
    assert!(!all("config").iter().any(|n| n.contains("corrupt")), "{:?}", all("config"));
    for dir in ["config", "config/themes"] {
        t.file(format!("{dir}/.old.json.1-0.craft_tmp"), b"half");
        for n in all(dir).iter().filter(|n| n.ends_with(".craft_tmp")) {
            let day = std::time::SystemTime::now() - Duration::from_secs(2 * 24 * 3600);
            std::fs::File::options().write(true).open(t.path().join(dir).join(n)).unwrap().set_modified(day).unwrap();
        }
    }
    ok(&mut engine(t.path()), "theme.list", json!({}));
    for dir in ["config", "config/themes"] {
        assert!(!all(dir).iter().any(|n| n.ends_with(".craft_tmp")), "{dir}: {:?}", all(dir));
    }
}

#[test]
fn a_file_without_a_version_is_the_first_one_and_is_raised_on_save() {
    let t = TempDir::new("schema-none");
    t.file("config/settings.json", br#"{"appearance": "dark", "someone.elses": 1}"#);
    let mut e = engine(t.path());
    assert_eq!(ok(&mut e, "settings.get", json!({"key": "appearance"}))["value"], "dark");
    ok(&mut e, "settings.set", json!({"key": "archives.max_depth", "value": 3}));
    let f = file(t.path());
    assert_eq!((&f["schema"], &f["appearance"], &f["someone.elses"]), (&json!(1), &json!("dark"), &json!(1)));
}

#[test]
fn a_file_of_a_newer_version_keeps_its_version_and_everything_in_it() {
    let t = TempDir::new("schema-new");
    t.file("config/settings.json", br#"{"schema": 7, "appearance": {"mode": "dark", "from": 18}, "archives.max_depth": 4, "new.thing": [1, 2]}"#);
    let mut e = engine(t.path());
    // A value this version does not understand: the default, and the file keeps what it had.
    assert_eq!(ok(&mut e, "settings.get", json!({"key": "appearance"}))["value"], "system");
    assert_eq!(ok(&mut e, "settings.get", json!({"key": "archives.max_depth"}))["value"], 4);
    ok(&mut e, "settings.set", json!({"key": "archives.max_depth", "value": 6}));
    let f = file(t.path());
    assert_eq!(f["schema"], 7, "the newer FileCraft must not take it for an old file");
    assert_eq!(f["appearance"], json!({"mode": "dark", "from": 18}));
    assert_eq!((&f["archives.max_depth"], &f["new.thing"]), (&json!(6), &json!([1, 2])));
}
