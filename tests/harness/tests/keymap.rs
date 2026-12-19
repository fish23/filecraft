//! FC-UX-03, FC-SET-02: the person's own keys: every built-in key keeps its meaning, an own one
//! wins, conflicts are asked about, only differences are saved, and they outlive a restart.

use filecraft_engine::{Context, Engine};
use filecraft_frontend::keymap::parse_chord;
use filecraft_frontend::{Action, Dialog, Frontend, KEY_BAR, KEYMAP, Key, Mods, REVIEW_KEYMAP, ScriptInput, chord_label, lookup};
use filecraft_model::{CommandEnvelope, ErrorCode, ResponseEnvelope};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::{context, fixture, settle};
use serde_json::{Value, json};

fn open(t: &TempDir) -> Frontend {
    let mut fe = Frontend::new(Engine::new(context(t.path()).with_config_dir(t.path().join("config"))));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    settle(&mut fe);
    fe
}

fn key(fe: &mut Frontend, m: Mods, k: Key) {
    fe.handle_input(&mut ScriptInput::key(m, k));
    settle(fe);
}

fn typed(fe: &mut Frontend, s: &str) {
    fe.handle_input(&mut ScriptInput::text(s));
    settle(fe);
}

fn hidden(fe: &Frontend) -> bool {
    fe.tab(0).show_hidden
}

#[test]
fn keys_are_written_and_read_the_same_way() {
    for b in KEYMAP.iter().chain(REVIEW_KEYMAP) {
        assert_eq!(parse_chord(&chord_label(b.mods, b.key)), Some((b.mods, b.key)));
    }
    assert_eq!(parse_chord("shift+ctrl+pageup"), Some((Mods::CTRL_SHIFT, Key::PageUp)));
    assert_eq!(parse_chord("alt++"), Some((Mods::ALT, Key::Plus)));
    for bad in ["", "Ctrl+", "Ctrl+F13", "Hyper+X", "ab", "Ctrl+é"] {
        assert_eq!(parse_chord(bad), None, "{bad}");
    }
}

#[test]
fn without_changes_every_key_does_what_the_table_says() {
    let t = TempDir::new("keymap-same");
    fixture(t.path());
    let mut fe = open(&t);
    let list = fe.cmd("keymap.list", json!({})).unwrap();
    for b in KEYMAP {
        let chord = chord_label(b.mods, b.key);
        let row = list["bindings"].as_array().unwrap().iter().find(|r| r["context"] == "panels" && r["keys"] == chord.as_str()).unwrap();
        assert!(row["own"] == false && lookup(b.mods, b.key).is_some());
    }
    for (label, _, action) in KEY_BAR {
        assert_eq!(&fe.shortcut(*action), label);
    }
}

#[test]
fn an_own_key_works_shows_and_survives_a_restart() {
    let t = TempDir::new("keymap-own");
    fixture(t.path());
    let mut fe = open(&t);
    let before = hidden(&fe);
    // Taken by another action: asked first, nothing changed.
    let e = fe.cmd("keymap.bind", json!({"keys": "ctrl+k", "action": "toggle_hidden"})).unwrap_err();
    assert_eq!((e.code, e.details["action"].as_str()), (ErrorCode::AlreadyExists, Some("op_cancel")));
    fe.cmd("keymap.bind", json!({"keys": "ctrl+k", "action": "toggle_hidden", "replace": true})).unwrap();
    key(&mut fe, Mods::CTRL, Key::Char('k'));
    assert_ne!(hidden(&fe), before);
    key(&mut fe, Mods::CTRL, Key::Char('h'));
    assert_eq!(hidden(&fe), before, "the built-in key still works");
    assert_eq!(fe.shortcut(Action::ToggleHidden), "Ctrl+K", "menus show the own key");
    assert_eq!(fe.shortcut(Action::OpCancel), "");
    // An own key does not take the one with more keys held.
    fe.cmd("keymap.bind", json!({"keys": "Ctrl+Y", "action": "toggle_hidden"})).unwrap();
    fe.cmd("keymap.bind", json!({"keys": "Ctrl+Shift+Y", "action": "keys_help"})).unwrap();
    key(&mut fe, Mods::CTRL_SHIFT, Key::Char('y'));
    assert!(fe.show_keys && hidden(&fe) == before);
    assert!(fe.help_sections()[0].1.iter().any(|(k, what)| k == "Ctrl+K" && what == "Show hidden files"), "F1 begins with the changes");
    key(&mut fe, Mods::NONE, Key::Escape);
    fe.cmd("keymap.unbind", json!({"keys": "F7"})).unwrap();
    drop(fe);

    let mut fe = open(&t);
    key(&mut fe, Mods::CTRL, Key::Char('k'));
    assert_ne!(hidden(&fe), before);
    key(&mut fe, Mods::NONE, Key::F(7));
    assert!(fe.dialog.is_none(), "F7 does nothing now");
    let saved: Value = serde_json::from_slice(&std::fs::read(t.path().join("config/settings.json")).unwrap()).unwrap();
    assert_eq!(saved["keymap"]["panels"].as_object().unwrap().len(), 4, "only what differs: {}", saved["keymap"]);
    // Back to the built-in meaning leaves nothing behind.
    fe.cmd("keymap.bind", json!({"keys": "F7", "action": "mkdir"})).unwrap();
    key(&mut fe, Mods::NONE, Key::F(7));
    assert!(matches!(fe.dialog, Some(Dialog::Mkdir { .. })));
    key(&mut fe, Mods::NONE, Key::Escape);
    fe.cmd("keymap.reset", json!({})).unwrap();
    assert_eq!(fe.shortcut(Action::OpCancel), "Ctrl+K");
}

#[test]
fn what_cannot_be_a_key_is_refused() {
    let t = TempDir::new("keymap-bad");
    fixture(t.path());
    let mut fe = open(&t);
    for (keys, action) in [("x", "copy"), ("Escape", "copy"), ("Ctrl+F99", "copy"), ("Ctrl+X", "no_such_action"), ("Shift+A", "copy")] {
        assert_eq!(fe.cmd("keymap.bind", json!({"keys": keys, "action": action})).unwrap_err().code, ErrorCode::InvalidParams, "{keys} {action}");
    }
    assert!(fe.cmd("keymap.bind", json!({"context": "nowhere", "keys": "Ctrl+X", "action": "copy"})).is_err());
    assert_eq!(fe.cmd("keymap.unbind", json!({"keys": "Ctrl+X"})).unwrap_err().code, ErrorCode::NotFound);
    // A damaged setting leaves the built-in keys.
    for bad in [json!([1]), json!({"panels": {"Ctrl+K": 5}}), json!({"elsewhere": {}})] {
        assert!(fe.cmd("settings.set", json!({"key": "keymap", "value": bad})).is_err());
    }
    fe.cmd("settings.set", json!({"key": "keymap", "value": {"panels": {"Nonsense+Q": "copy", "Ctrl+K": "gone_in_this_version"}}})).unwrap();
    key(&mut fe, Mods::NONE, Key::F(7));
    assert!(fe.dialog.is_some());
    let mut cli = Engine::new(Context::headless_cli());
    let r = cli.execute(&CommandEnvelope { request_id: "t".into(), command: "keymap.list".into(), params: json!({}) });
    assert!(matches!(r, ResponseEnvelope::Error { error, .. } if error.code == ErrorCode::UnsupportedContext));
}

#[test]
fn the_editor_finds_asks_and_takes_a_key() {
    let t = TempDir::new("keymap-editor");
    fixture(t.path());
    let mut fe = open(&t);
    let before = hidden(&fe);
    fe.act(Action::Keys);
    typed(&mut fe, "hidden");
    let Some(Dialog::Keys { filter, .. }) = &fe.dialog else { panic!() };
    let rows = fe.key_rows(filter);
    assert_eq!(rows.iter().map(|r| (r.action, r.keys.clone())).collect::<Vec<_>>(), [(Action::ToggleHidden, vec!["Ctrl+H".to_owned()])]);
    key(&mut fe, Mods::NONE, Key::Enter);
    key(&mut fe, Mods::CTRL, Key::Char('k'));
    let note = |fe: &Frontend| match &fe.dialog {
        Some(Dialog::Keys { note, .. }) => note.clone().unwrap_or_default(),
        _ => panic!("{:?}", fe.dialog),
    };
    assert!(note(&fe).contains("\"Cancel\" already"), "{}", note(&fe));
    assert_eq!(fe.shortcut(Action::OpCancel), "Ctrl+K", "nothing changed yet");
    key(&mut fe, Mods::CTRL, Key::Char('k'));
    assert_eq!(fe.key_rows("hidden")[0].keys, ["Ctrl+K"], "in place of the old one");
    assert!(fe.key_rows("hidden")[0].own);
    key(&mut fe, Mods::NONE, Key::Insert);
    key(&mut fe, Mods::NONE, Key::F(11));
    assert_eq!(fe.key_rows("hidden")[0].keys, ["Ctrl+K", "F11"]);
    key(&mut fe, Mods::NONE, Key::Enter);
    key(&mut fe, Mods::NONE, Key::Escape);
    assert!(fe.dialog.is_some(), "Esc ends only the question");
    key(&mut fe, Mods::NONE, Key::F(5));
    assert_eq!(fe.key_rows("hidden")[0].keys, ["Ctrl+H"]);
    key(&mut fe, Mods::NONE, Key::Delete);
    assert!(fe.key_rows("hidden")[0].keys.is_empty());
    key(&mut fe, Mods::NONE, Key::Escape);
    key(&mut fe, Mods::CTRL, Key::Char('h'));
    assert_eq!(hidden(&fe), before);
    fe.act(Action::Keys);
    key(&mut fe, Mods::NONE, Key::F(8));
    assert!(fe.key_rows("").iter().all(|r| !r.own));
}
