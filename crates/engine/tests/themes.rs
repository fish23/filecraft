//! FC.10 step 4a (engine): themes as data (FC-THM-01/02/03, D-24). Built-in themes are read-only;
//! the editor works on a clone kept in `$XDG_CONFIG_HOME/filecraft/themes`, every change is
//! validated and saved atomically, a damaged file costs only its theme.
#![cfg(target_os = "linux")]

use std::sync::Arc;

use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(e: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&e.execute_json(&req)).unwrap()
}

fn ok(e: &mut Engine, command: &str, params: Value) -> Value {
    let v = run(e, command, params);
    assert_eq!(v["status"], "ok", "{command}: {v}");
    v["data"].clone()
}

fn fails(e: &mut Engine, command: &str, params: Value, code: &str) {
    let v = run(e, command, params.clone());
    assert_eq!(v["error"]["code"], code, "{command} {params}: {v}");
}

fn engine(t: &TempDir) -> Engine {
    Engine::new(Context::desktop().synchronous().with_config_dir(t.path().join("config")))
}

fn path_location(p: std::path::PathBuf) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

fn ids(e: &mut Engine) -> Vec<String> {
    ok(e, "theme.list", json!({}))["themes"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap().to_owned()).collect()
}

fn current(e: &mut Engine) -> String {
    ok(e, "theme.list", json!({}))["current"].as_str().unwrap().to_owned()
}

fn colour(e: &mut Engine, id: &str, mode: &str, token: &str) -> String {
    ok(e, "theme.get", json!({"id": id}))[mode][token].as_str().unwrap_or_else(|| panic!("{id} {mode} {token}")).to_owned()
}

fn contrast(a: &str, b: &str) -> f64 {
    let lum = |c: &str| {
        let ch = |i: usize| {
            let v = f64::from(u8::from_str_radix(&c[i..i + 2], 16).unwrap()) / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(1) + 0.7152 * ch(3) + 0.0722 * ch(5)
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[test]
fn the_built_in_themes_include_classic_commander_and_high_contrast() {
    let t = TempDir::new("themes-list");
    let mut e = engine(&t);
    let all = ids(&mut e);
    assert_eq!(&all[..3], ["filecraft", "classic-commander", "high-contrast"]);
    assert!(all.iter().any(|i| i == "craft.nord"));
    assert_eq!(current(&mut e), "classic-commander", "D-40: the default");
    for mode in ["dark", "light"] {
        let text = colour(&mut e, "high-contrast", mode, "text.normal");
        let panel = colour(&mut e, "high-contrast", mode, "surface.panel");
        assert!(contrast(&text, &panel) >= 7.0, "{mode}: {text} on {panel}");
        for id in ["classic-commander", "high-contrast"] {
            let (selected, panel) = (colour(&mut e, id, mode, "state.selected"), colour(&mut e, id, mode, "surface.panel"));
            assert_ne!(selected, panel, "{id} {mode}: the cursor row is visible");
        }
    }
    // Every token of the editor resolves for every built-in mode.
    let doc = ok(&mut e, "theme.get", json!({"id": "filecraft"}));
    let tokens: Vec<String> = doc["dark"].as_object().unwrap().keys().cloned().collect();
    for name in
        ["surface.background", "line.panel_active", "text.dir", "text.marked", "button.fill", "progress.fill", "status.bad.fg", "surface.toolbar"]
    {
        assert!(tokens.iter().any(|t| t == name), "{name}: {tokens:?}");
    }
    assert!(doc["metrics"]["radius"].is_number() && doc["metrics"]["font_size"].is_number());
}

#[test]
fn a_clone_can_be_edited_and_survives_a_restart() {
    let t = TempDir::new("themes-edit");
    let mut e = engine(&t);
    let made = ok(&mut e, "theme.clone", json!({"id": "craft.nord", "new_id": "my-nord", "name": "Mine"}));
    assert_eq!(made["id"], "my-nord");
    assert!(t.path().join("config/themes/my-nord.json").is_file());
    assert_eq!(colour(&mut e, "my-nord", "dark", "surface.panel"), colour(&mut e, "craft.nord", "dark", "surface.panel"));
    let before = colour(&mut e, "my-nord", "dark", "surface.panel");
    ok(&mut e, "theme.set_token", json!({"id": "my-nord", "mode": "dark", "token": "surface.panel", "value": "#102030"}));
    assert_eq!(colour(&mut e, "my-nord", "dark", "surface.panel"), "#102030");
    ok(&mut e, "theme.set_token", json!({"id": "my-nord", "mode": "dark", "token": "text.dir", "value": "{accent.solid}"}));
    assert_eq!(colour(&mut e, "my-nord", "dark", "text.dir"), colour(&mut e, "my-nord", "dark", "accent.solid"));
    ok(&mut e, "theme.set_token", json!({"id": "my-nord", "mode": "metrics", "token": "radius", "value": 0}));
    let mut again = engine(&t);
    assert_eq!(colour(&mut again, "my-nord", "dark", "surface.panel"), "#102030");
    assert_eq!(ok(&mut again, "theme.get", json!({"id": "my-nord"}))["metrics"]["radius"], 0.0);
    // Reset returns the clone to the theme it was made from.
    ok(&mut again, "theme.reset", json!({"id": "my-nord"}));
    assert_eq!(colour(&mut again, "my-nord", "dark", "surface.panel"), before);
    // A second clone without a name gets one that is free.
    let a = ok(&mut again, "theme.clone", json!({"id": "filecraft"}))["id"].clone();
    let b = ok(&mut again, "theme.clone", json!({"id": "filecraft"}))["id"].clone();
    assert_ne!(a, b);
}

#[test]
fn what_is_invalid_is_refused_and_changes_nothing() {
    let t = TempDir::new("themes-invalid");
    let mut e = engine(&t);
    ok(&mut e, "theme.clone", json!({"id": "filecraft", "new_id": "mine"}));
    let file = t.path().join("config/themes/mine.json");
    let before = std::fs::read(&file).unwrap();
    for params in [
        json!({"id": "filecraft", "mode": "dark", "token": "surface.panel", "value": "#000000"}),
        json!({"id": "mine", "mode": "dark", "token": "surface.panel", "value": "#12"}),
        json!({"id": "mine", "mode": "dark", "token": "surface.panel", "value": "url(http://x/y.png)"}),
        json!({"id": "mine", "mode": "dark", "token": "surface.panel", "value": "{surface.panel}"}),
        json!({"id": "mine", "mode": "dark", "token": "no.such", "value": "#000000"}),
        json!({"id": "mine", "mode": "metrics", "token": "font_size", "value": 400}),
        json!({"id": "mine", "mode": "sepia", "token": "surface.panel", "value": "#000000"}),
    ] {
        fails(&mut e, "theme.set_token", params, "invalid_params");
    }
    assert_eq!(std::fs::read(&file).unwrap(), before);
    for new_id in ["filecraft", "craft.nord", "../escape", "a/b", "", "Upper Case"] {
        fails(&mut e, "theme.clone", json!({"id": "filecraft", "new_id": new_id}), "invalid_params");
    }
    fails(&mut e, "theme.clone", json!({"id": "filecraft", "new_id": "mine"}), "already_exists");
    fails(&mut e, "theme.apply", json!({"id": "no-such"}), "not_found");
    assert_eq!(current(&mut e), "classic-commander", "unchanged default (D-40)");
}

#[test]
fn preview_is_temporary_and_apply_is_kept() {
    let t = TempDir::new("themes-apply");
    let mut e = engine(&t);
    ok(&mut e, "theme.preview", json!({"id": "craft.nord"}));
    let l = ok(&mut e, "theme.list", json!({}));
    assert_eq!((l["current"].as_str(), l["preview"].as_str()), (Some("classic-commander"), Some("craft.nord")));
    ok(&mut e, "theme.preview", json!({}));
    assert_eq!(ok(&mut e, "theme.list", json!({}))["preview"], Value::Null);
    ok(&mut e, "theme.preview", json!({"id": "craft.nord"}));
    let mut other = engine(&t);
    assert_eq!(current(&mut other), "classic-commander", "a preview is not saved");
    ok(&mut e, "theme.apply", json!({"id": "high-contrast"}));
    assert_eq!(ok(&mut e, "theme.list", json!({}))["preview"], Value::Null);
    let mut other = engine(&t);
    assert_eq!(current(&mut other), "high-contrast");
    ok(&mut other, "theme.reset", json!({}));
    assert_eq!(current(&mut other), "classic-commander", "reset = the default (D-40)");
}

#[test]
fn export_and_import_round_trip_and_bad_files_are_refused() {
    let t = TempDir::new("themes-io");
    let mut e = engine(&t);
    ok(&mut e, "theme.clone", json!({"id": "craft.nord", "new_id": "travel", "name": "Travel"}));
    ok(&mut e, "theme.set_token", json!({"id": "travel", "mode": "dark", "token": "accent.solid", "value": "#ff8800"}));
    let out = t.path().join("travel.json");
    ok(&mut e, "theme.export", json!({"id": "travel", "location": path_location(out.clone())}));
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("#ff8800"));
    assert_eq!(ok(&mut e, "theme.export", json!({"id": "travel"}))["data"].as_str(), Some(text.as_str()));
    fails(&mut e, "theme.export", json!({"id": "travel", "location": path_location(out.clone())}), "already_exists");
    // Import on another machine.
    let other = TempDir::new("themes-io-b");
    let mut b = engine(&other);
    assert_eq!(ok(&mut b, "theme.import", json!({"location": path_location(out.clone())}))["id"], "travel");
    assert_eq!(colour(&mut b, "travel", "dark", "accent.solid"), "#ff8800");
    fails(&mut b, "theme.import", json!({"data": text}), "already_exists");
    let renamed = ok(&mut b, "theme.import", json!({"data": text, "id": "second"}))["id"].clone();
    assert_eq!(renamed, "second");
    // Refused and not stored.
    let count = ids(&mut b).len();
    let base: Value = serde_json::from_str(&text).unwrap();
    let with = |key: &str, v: Value| {
        let mut d = base.clone();
        d["id"] = json!("bad");
        d[key] = v;
        d.to_string()
    };
    for data in [
        "not json".to_owned(),
        "[]".to_owned(),
        with("schema", json!("something-else")),
        with("id", json!("../x")),
        with("id", json!("filecraft")),
        with("dark", json!({"surface.panel": "red"})),
        with("dark", json!({"surface.panel": "{a}", "a": "{surface.panel}"})),
        with("name", json!("x".repeat(1000))),
        format!("{}{}", with("name", json!("big")), " ".repeat(70_000)),
    ] {
        fails(&mut b, "theme.import", json!({"data": data}), "invalid_params");
    }
    assert_eq!(ids(&mut b).len(), count);
    fails(&mut b, "theme.import", json!({"location": path_location(other.path().join("missing.json"))}), "not_found");
}

#[test]
fn a_damaged_user_theme_is_listed_as_such_and_never_breaks_the_look() {
    let t = TempDir::new("themes-damaged");
    let mut e = engine(&t);
    ok(&mut e, "theme.clone", json!({"id": "filecraft", "new_id": "mine"}));
    ok(&mut e, "theme.apply", json!({"id": "mine"}));
    std::fs::write(t.path().join("config/themes/mine.json"), b"{ half").unwrap();
    t.fifo("config/themes/pipe.json");
    let mut again = engine(&t);
    let l = ok(&mut again, "theme.list", json!({}));
    assert_eq!(l["current"], "filecraft", "the fallback");
    let bad: Vec<&str> = l["invalid"].as_array().unwrap().iter().map(|i| i["file"].as_str().unwrap()).collect();
    assert_eq!(bad, ["mine.json", "pipe.json"]);
    assert!(l["themes"].as_array().unwrap().len() >= 17);
    assert_eq!(std::fs::read(t.path().join("config/themes/mine.json")).unwrap(), b"{ half", "kept for the user to repair");
}

/// Automation never changes the configuration (the rule all `config` commands follow).
#[test]
fn automation_cannot_touch_themes() {
    let t = TempDir::new("themes-automation");
    let root = t.dir("root");
    let mut args: Vec<std::ffi::OsString> = vec!["--root".into(), root.clone().into()];
    args.extend(["--read-root", "*"].map(Into::into));
    let (args, _) = AccessArgs::extract(args).unwrap();
    let policy = Arc::new(AccessPolicy::resolve(&args, &root, LaunchKind::Automation).unwrap().unwrap());
    let mut e = Engine::new(Context::automation(policy).unwrap().synchronous().with_config_dir(t.path().join("config")));
    for (command, params) in [
        ("theme.apply", json!({"id": "craft.nord"})),
        ("theme.clone", json!({"id": "filecraft"})),
        ("theme.set_token", json!({"id": "a", "mode": "dark", "token": "surface.panel", "value": "#000000"})),
        ("theme.import", json!({"data": "{}"})),
        ("theme.export", json!({"id": "filecraft"})),
    ] {
        fails(&mut e, command, params, "policy_denied");
    }
}

#[test]
fn every_built_in_theme_can_be_cloned_and_looks_the_same() {
    let t = TempDir::new("themes-clone-all");
    let mut e = engine(&t);
    for (n, id) in ids(&mut e).into_iter().enumerate() {
        let copy = format!("copy-{n}");
        ok(&mut e, "theme.clone", json!({"id": id, "new_id": copy}));
        let (a, b) = (ok(&mut e, "theme.get", json!({"id": id})), ok(&mut e, "theme.get", json!({"id": copy})));
        for key in ["dark", "light", "metrics"] {
            assert_eq!(a[key], b[key], "{id} {key}");
        }
    }
}

/// FC-THM-01/02: the file-type icons take their colours from the theme, not from the frontend.
#[test]
fn icon_colours_are_theme_tokens() {
    let t = TempDir::new("themes-icons");
    let mut e = engine(&t);
    assert_eq!(colour(&mut e, "filecraft", "dark", "icon.folder"), "#54a4f6", "the look so far");
    assert_eq!(colour(&mut e, "filecraft", "light", "icon.folder"), "#347cde");
    for token in ["icon.archive", "icon.code", "icon.markdown", "icon.image", "icon.pdf", "icon.other"] {
        colour(&mut e, "filecraft", "dark", token);
    }
    ok(&mut e, "theme.clone", json!({"id": "filecraft", "new_id": "mine"}));
    ok(&mut e, "theme.set_token", json!({"id": "mine", "mode": "dark", "token": "icon.folder", "value": "#ff0000"}));
    assert_eq!(colour(&mut e, "mine", "dark", "icon.folder"), "#ff0000");
}

/// D-40 (uživatel 2026-12-15): the default look is DOS Norton Commander in the GUI and the TUI:
/// blue panels, light cyan names, white directories, the cursor black on cyan, marks yellow; the
/// same in light and dark (no grey variant).
#[test]
fn the_default_theme_is_norton_commander_d40() {
    let t = TempDir::new("themes-nc");
    let mut e = engine(&t);
    assert_eq!(current(&mut e), "classic-commander");
    for mode in ["dark", "light"] {
        for (token, want) in [
            ("surface.panel", "#0000aa"),
            ("text.normal", "#55ffff"),
            ("text.dir", "#ffffff"),
            ("state.selected", "#00aaaa"),
            ("text.on_accent", "#000000"),
            ("text.marked", "#ffff55"),
        ] {
            assert_eq!(colour(&mut e, "classic-commander", mode, token), want, "{mode} {token}");
        }
    }
}
