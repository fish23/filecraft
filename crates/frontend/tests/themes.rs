//! FC.10 step 4b in the shared frontend: the theme list with live preview, cloning, the token
//! editor, import and export (FC-THM-02/03), all from the keyboard.
#![cfg(target_os = "linux")]

use filecraft_engine::theme::Rgb;
use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Action, Dialog, Frontend, Key, Mods, ScriptInput};
use filecraft_testkit::TempDir;

const N: Mods = Mods::NONE;

fn open(t: &TempDir) -> Frontend {
    let ctx = Context::desktop().synchronous().with_config_dir(t.path().join("config"));
    let mut fe = Frontend::new(Engine::new(ctx));
    // The list and editor are tested from FileCraft's theme (the default is Norton Commander, D-40).
    fe.cmd("theme.apply", serde_json::json!({"id": "filecraft"})).expect("theme");
    fe.open(&t.path().join("a"), &t.path().join("b"));
    fe
}

fn fixture() -> TempDir {
    let t = TempDir::new("fe-themes");
    t.file("a/x", b"x");
    t.dir("b");
    t
}

fn key(fe: &mut Frontend, k: Key) {
    fe.handle_input(&mut ScriptInput::key(N, k));
    fe.pump();
}

fn shown(fe: &Frontend) -> String {
    fe.engine().active_theme().id
}

/// What would be shown after a restart.
fn saved(t: &TempDir) -> String {
    Engine::new(Context::desktop().synchronous().with_config_dir(t.path().join("config"))).active_theme().id
}

fn listed(fe: &Frontend) -> (usize, Vec<String>) {
    match &fe.dialog {
        Some(Dialog::Themes { cursor, rows }) => (*cursor, rows.iter().map(|r| r.id.clone()).collect()),
        other => panic!("not the theme list: {other:?}"),
    }
}

/// Moves the editor's cursor to `token` and returns the value shown there.
fn at(fe: &mut Frontend, token: &str) -> String {
    key(fe, Key::Home);
    for _ in 0..64 {
        match &fe.dialog {
            Some(Dialog::ThemeEdit { cursor, rows, value, .. }) if rows[*cursor].token == token => return value.clone(),
            Some(Dialog::ThemeEdit { .. }) => key(fe, Key::Down),
            other => panic!("not the theme editor: {other:?}"),
        }
    }
    panic!("no row {token}");
}

fn enter_value(fe: &mut Frontend, text: &str) {
    *fe.dialog.as_mut().unwrap().field_mut().unwrap() = text.to_owned();
    key(fe, Key::Enter);
}

fn panel(fe: &Frontend, dark: bool) -> Rgb {
    fe.engine().active_theme().colors(dark).unwrap().panel
}

#[test]
fn moving_in_the_list_previews_escape_reverts_and_enter_keeps() {
    let t = fixture();
    let mut fe = open(&t);
    fe.act(Action::Themes);
    let (cursor, ids) = listed(&fe);
    assert_eq!((cursor, ids[0].as_str()), (0, "filecraft"), "the cursor starts on the theme in use");
    assert!(ids.len() >= 17);
    key(&mut fe, Key::Down);
    assert_eq!(shown(&fe), "classic-commander", "live preview");
    assert_eq!(saved(&t), "filecraft");
    key(&mut fe, Key::Escape);
    assert!(fe.dialog.is_none());
    assert_eq!(shown(&fe), "filecraft");
    fe.act(Action::Themes);
    key(&mut fe, Key::Down);
    key(&mut fe, Key::Enter);
    assert!(fe.dialog.is_none());
    assert_eq!((shown(&fe).as_str(), saved(&t).as_str()), ("classic-commander", "classic-commander"));
}

#[test]
fn a_built_in_theme_is_cloned_to_be_edited_and_edits_show_at_once() {
    let t = fixture();
    let mut fe = open(&t);
    fe.act(Action::Themes);
    key(&mut fe, Key::Char('e'));
    assert_eq!(shown(&fe), "filecraft-copy", "a copy, not the built-in theme");
    assert_eq!(fe.theme_edit_dark(), Some(true));
    assert_eq!(at(&mut fe, "surface.panel"), "#151923");
    enter_value(&mut fe, "#102030");
    assert_eq!(panel(&fe, true), Rgb(0x10, 0x20, 0x30));
    assert!(matches!(fe.dialog, Some(Dialog::ThemeEdit { .. })), "stays open");
    // A bad value is reported and changes nothing.
    fe.status = None;
    enter_value(&mut fe, "#12");
    assert!(fe.status.as_deref().is_some_and(|s| s.contains("colour")), "{:?}", fe.status);
    assert_eq!(panel(&fe, true), Rgb(0x10, 0x20, 0x30));
    assert_eq!(at(&mut fe, "surface.panel"), "#102030", "the value shown is the stored one");
    // Metrics are edited the same way.
    at(&mut fe, "radius");
    enter_value(&mut fe, "2");
    assert_eq!(fe.engine().active_theme().metrics().radius, 2.0);
    // Empty: back to the base theme's value.
    at(&mut fe, "surface.panel");
    enter_value(&mut fe, "");
    assert_eq!(panel(&fe, true), Rgb(0x15, 0x19, 0x23));
    // Tab edits the light set; the frontends show the mode that is edited.
    key(&mut fe, Key::Tab);
    assert_eq!(fe.theme_edit_dark(), Some(false));
    assert_eq!(at(&mut fe, "surface.panel"), "#ffffff");
    // Escape: back to the list, on the edited theme; again: the saved theme is back.
    key(&mut fe, Key::Escape);
    let (cursor, ids) = listed(&fe);
    assert_eq!(ids[cursor], "filecraft-copy");
    assert_eq!(fe.theme_edit_dark(), None);
    key(&mut fe, Key::Escape);
    assert_eq!(shown(&fe), "filecraft");
}

#[test]
fn clone_export_import_and_reset_from_the_list() {
    let t = fixture();
    let mut fe = open(&t);
    fe.act(Action::Themes);
    key(&mut fe, Key::Down);
    key(&mut fe, Key::Char('c'));
    let (cursor, ids) = listed(&fe);
    assert_eq!(ids[cursor], "classic-commander-copy");
    // Edit and reset.
    key(&mut fe, Key::Char('e'));
    let before = panel(&fe, true);
    at(&mut fe, "surface.panel");
    enter_value(&mut fe, "#000000");
    key(&mut fe, Key::Escape);
    key(&mut fe, Key::Char('r'));
    assert_eq!(panel(&fe, true), before);
    // Export to the other panel's directory is what the dialog offers.
    key(&mut fe, Key::Char('x'));
    let file = t.path().join("b/classic-commander-copy.json");
    match &fe.dialog {
        Some(Dialog::ThemeFile { export: Some(id), path }) => {
            assert_eq!((id.as_str(), path.as_str()), ("classic-commander-copy", file.to_str().unwrap()))
        }
        other => panic!("{other:?}"),
    }
    key(&mut fe, Key::Enter);
    assert!(file.is_file());
    listed(&fe);
    // Import: the id is taken, the dialog stays and says so; another file works.
    key(&mut fe, Key::Char('i'));
    fe.status = None;
    enter_value(&mut fe, file.to_str().unwrap());
    assert!(matches!(fe.dialog, Some(Dialog::ThemeFile { export: None, .. })));
    assert!(fe.status.as_deref().is_some_and(|s| s.contains("exists")), "{:?}", fe.status);
    let other = t.path().join("b/other.json");
    std::fs::write(&other, std::fs::read_to_string(&file).unwrap().replace("\"classic-commander-copy\"", "\"imported\"")).unwrap();
    enter_value(&mut fe, other.to_str().unwrap());
    let (cursor, ids) = listed(&fe);
    assert_eq!(ids[cursor], "imported");
    // Enter keeps it.
    key(&mut fe, Key::Enter);
    assert_eq!(saved(&t), "imported");
}

#[test]
fn a_session_preview_survives_leaving_the_list() {
    let t = fixture();
    let mut fe = open(&t);
    // `--theme` previews without saving; looking around in the list must not undo it.
    fe.cmd("theme.preview", serde_json::json!({"id": "craft.nord"})).unwrap();
    fe.act(Action::Themes);
    let (cursor, ids) = listed(&fe);
    assert_eq!(ids[cursor], "craft.nord");
    key(&mut fe, Key::Down);
    key(&mut fe, Key::Escape);
    assert_eq!(shown(&fe), "craft.nord");
}
