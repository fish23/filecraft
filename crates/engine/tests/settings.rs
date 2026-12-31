//! FC.06 (FC-SET-01/02, D-30): settings, bookmarks and session through the command catalog.
//! Crash-safe atomic saves, unknown keys kept, a corrupted file preserved, never overwritten.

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

fn loc(p: &std::path::Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

fn engine(t: &TempDir) -> Engine {
    Engine::new(Context::headless_cli().with_config_dir(t.path().join("config")).with_state_dir(t.path().join("state")))
}

#[test]
fn settings_have_defaults_validate_and_persist() {
    let t = TempDir::new("settings");
    let mut e = engine(&t);
    let all = ok(&mut e, "settings.get", json!({}));
    assert_eq!(all["settings"]["archives.max_depth"], 5);
    assert_eq!(all["settings"]["archives.zip_write"], false);
    assert_eq!(all["settings"]["appearance"], "system");
    assert_eq!(all["settings"]["terminal.always_tui"], true, "D-39: in a terminal always the TUI");
    assert_eq!(all["settings"]["theme"], "classic-commander", "D-40: Norton Commander colours by default");
    ok(&mut e, "settings.set", json!({"key": "archives.max_depth", "value": 8}));
    assert_eq!(code(&run(&mut e, "settings.set", json!({"key": "archives.max_depth", "value": 11}))), "invalid_params", "1..10");
    assert_eq!(code(&run(&mut e, "settings.set", json!({"key": "appearance", "value": "purple"}))), "invalid_params");
    assert_eq!(code(&run(&mut e, "settings.set", json!({"key": "no.such.key", "value": 1}))), "invalid_params");
    ok(&mut e, "settings.set", json!({"key": "archives.zip_write", "value": true}));
    assert!(e.zip_write(), "applies at once");
    drop(e);
    let mut e = engine(&t);
    assert_eq!(ok(&mut e, "settings.get", json!({"key": "archives.max_depth"}))["value"], 8, "persisted");
    assert!(e.zip_write(), "applied at start");
    ok(&mut e, "settings.reset", json!({"key": "archives.max_depth"}));
    assert_eq!(ok(&mut e, "settings.get", json!({"key": "archives.max_depth"}))["value"], 5);
}

#[test]
fn unknown_keys_survive_and_a_corrupted_file_is_kept_aside() {
    let t = TempDir::new("settingskeep");
    t.file("config/settings.json", br#"{"schema": 1, "future.feature": {"x": 1}, "appearance": "dark"}"#);
    let mut e = engine(&t);
    assert_eq!(ok(&mut e, "settings.get", json!({"key": "appearance"}))["value"], "dark");
    ok(&mut e, "settings.set", json!({"key": "theme", "value": "craft.nord"}));
    let saved: Value = serde_json::from_slice(&std::fs::read(t.path().join("config/settings.json")).unwrap()).unwrap();
    assert_eq!(saved["future.feature"]["x"], 1, "a newer version's keys are kept");
    assert_eq!(saved["theme"], "craft.nord");
    drop(e);
    std::fs::write(t.path().join("config/settings.json"), b"{ not json").unwrap();
    let mut e = engine(&t);
    let events = e.pump();
    assert!(events.iter().any(|ev| ev["event"] == "notice" && ev["message"].as_str().unwrap_or("").contains("corrupt")), "{events:?}");
    assert_eq!(ok(&mut e, "settings.get", json!({"key": "appearance"}))["value"], "system", "defaults");
    let kept: Vec<String> = std::fs::read_dir(t.path().join("config"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|d| d.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("settings.json.corrupt-"))
        .collect();
    assert_eq!(kept.len(), 1, "the damaged file is preserved for diagnosis");
    assert_eq!(std::fs::read(t.path().join("config").join(&kept[0])).unwrap(), b"{ not json");
}

#[test]
fn bookmarks_including_archive_locations() {
    let t = TempDir::new("bookmarks");
    t.dir("work/docs");
    let mut e = engine(&t);
    let id = ok(&mut e, "bookmark.add", json!({"label": "Docs", "location": loc(&t.path().join("work/docs"))}))["id"].as_str().unwrap().to_owned();
    let arch = json!({"kind": "archive", "container": loc(&t.path().join("x.zip")), "entry": "/inner"});
    ok(&mut e, "bookmark.add", json!({"label": "In zip", "location": arch}));
    let list = ok(&mut e, "bookmark.list", json!({}))["bookmarks"].clone();
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(list[1]["location"]["kind"], "archive");
    ok(&mut e, "bookmark.edit", json!({"id": id, "label": "Documents"}));
    ok(&mut e, "bookmark.open", json!({"id": id}));
    let s = ok(&mut e, "session.inspect", json!({}));
    assert_eq!(s["panels"][0]["tabs"][0]["location"]["path"], t.path().join("work/docs").to_str().unwrap());
    drop(e);
    let mut e = engine(&t);
    let list = ok(&mut e, "bookmark.list", json!({}))["bookmarks"].clone();
    assert_eq!(list[0]["label"], "Documents", "persisted");
    ok(&mut e, "bookmark.remove", json!({"id": id}));
    assert_eq!(ok(&mut e, "bookmark.list", json!({}))["bookmarks"].as_array().unwrap().len(), 1);
    assert_eq!(code(&run(&mut e, "bookmark.open", json!({"id": id}))), "not_found");
}

#[test]
fn session_saves_and_restores_panels_without_running_anything() {
    let t = TempDir::new("session");
    t.dir("l/one");
    t.dir("r");
    let mut e = engine(&t);
    ok(&mut e, "nav.goto", json!({"target": {"panel": "left"}, "location": loc(&t.path().join("l"))}));
    ok(&mut e, "tab.open", json!({"target": {"panel": "left"}, "location": loc(&t.path().join("l/one"))}));
    ok(&mut e, "nav.goto", json!({"target": {"panel": "right"}, "location": loc(&t.path().join("r"))}));
    ok(&mut e, "view.sort_set", json!({"target": {"panel": "right"}, "key": "size", "descending": true}));
    ok(&mut e, "panel.focus", json!({"panel": "right"}));
    ok(&mut e, "session.save", json!({}));
    drop(e);
    std::fs::remove_dir(t.path().join("l/one")).unwrap(); // a tab whose directory is gone
    let mut e = engine(&t);
    let r = ok(&mut e, "session.restore", json!({}));
    assert_eq!(r["restored_tabs"], 3, "{r}");
    let s = ok(&mut e, "session.inspect", json!({}));
    assert_eq!(s["active_panel"], "right");
    assert_eq!(s["panels"][1]["tabs"][0]["sort"]["key"], "size");
    assert_eq!(s["panels"][1]["tabs"][0]["sort"]["descending"], true);
    assert_eq!(s["panels"][0]["tabs"].as_array().unwrap().len(), 2);
    assert_eq!(s["panels"][0]["tabs"][1]["location"]["path"], t.path().join("l").to_str().unwrap(), "a missing directory falls back to its parent");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn automation_cannot_change_configuration() {
    let t = TempDir::new("settingsauto");
    let ctx = automation(t.path(), &["--read-root", "*"]).with_config_dir(t.path().join("config"));
    let mut e = Engine::new(ctx);
    assert_eq!(code(&run(&mut e, "settings.set", json!({"key": "archives.zip_write", "value": true}))), "policy_denied");
    assert_eq!(code(&run(&mut e, "bookmark.add", json!({"label": "x", "location": loc(t.path())}))), "policy_denied");
}

/// An automation session (CLI/MCP) confined by an access policy: the one validator (review P4).
fn automation(root: &std::path::Path, extra: &[&str]) -> Context {
    let mut a: Vec<std::ffi::OsString> = vec!["--root".into(), root.into()];
    a.extend(extra.iter().map(Into::into));
    let (args, _) = filecraft_engine::access::AccessArgs::extract(a).unwrap();
    let policy = filecraft_engine::access::AccessPolicy::resolve(&args, root, filecraft_engine::access::LaunchKind::Automation).unwrap().unwrap();
    Context::automation(std::sync::Arc::new(policy)).unwrap()
}
