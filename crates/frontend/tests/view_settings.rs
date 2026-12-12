//! FC.10 step 2e: the filter and column dialogs, colouring by type, row height and icon size in
//! the shared frontend (FC-VIEW-01/02/03), so that GUI and TUI behave the same.
#![cfg(target_os = "linux")]

use filecraft_engine::{Context, Engine, FilterKind};
use filecraft_frontend::{Action, Dialog, Frontend, Key, Mods, ScriptInput, ViewMode};
use filecraft_testkit::TempDir;
use serde_json::json;

fn fixture() -> TempDir {
    let t = TempDir::new("view-settings");
    t.file("a/alpha.txt", b"alpha\n");
    t.file("a/pack.zip", b"x");
    t.file("a/photo.PNG", b"x");
    t.file("a/sub/inner.txt", b"x");
    t.dir("b");
    t
}

fn open(t: &TempDir) -> Frontend {
    let ctx = Context::desktop().synchronous().with_config_dir(t.path().join("config")).with_state_dir(t.path().join("state"));
    let mut fe = Frontend::new(Engine::new(ctx));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    fe.pump();
    fe
}

fn key(fe: &mut Frontend, m: Mods, k: Key) {
    fe.handle_input(&mut ScriptInput::key(m, k));
}

fn visible(fe: &Frontend) -> Vec<String> {
    fe.tab(0).view().iter().map(|e| e.name.display_lossy()).collect()
}

fn keys(fe: &Frontend) -> Vec<&'static str> {
    fe.columns(0).iter().map(|c| c.key).collect()
}

fn entry(fe: &Frontend, name: &str) -> filecraft_model::Entry {
    fe.tab(0).view().into_iter().find(|e| e.name.display_lossy() == name).unwrap()
}

#[test]
fn ctrl_f_filters_the_active_panel_and_says_so() {
    let t = fixture();
    let mut fe = open(&t);
    assert_eq!(fe.filter_label(0), None);
    key(&mut fe, Mods::CTRL, Key::Char('f'));
    assert_eq!(fe.dialog, Some(Dialog::Filter { mask: String::new(), kind: None }));
    *fe.dialog.as_mut().unwrap().field_mut().unwrap() = "*.txt;*.zip".into();
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(fe.dialog, None);
    assert_eq!(visible(&fe), ["sub", "alpha.txt", "pack.zip"]);
    assert_eq!(fe.filter_label(0).as_deref(), Some("Filter: *.txt;*.zip"));
    assert_eq!(fe.filter_label(1), None);
    // The dialog shows what is set; Up/Down choose the type; an empty one clears.
    key(&mut fe, Mods::CTRL, Key::Char('f'));
    assert_eq!(fe.dialog, Some(Dialog::Filter { mask: "*.txt;*.zip".into(), kind: None }));
    key(&mut fe, Mods::NONE, Key::Down);
    assert!(matches!(fe.dialog, Some(Dialog::Filter { kind: Some(FilterKind::File), .. })));
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(visible(&fe), ["alpha.txt", "pack.zip"]);
    assert_eq!(fe.filter_label(0).as_deref(), Some("Filter: *.txt;*.zip, files only"));
    key(&mut fe, Mods::CTRL, Key::Char('f'));
    key(&mut fe, Mods::NONE, Key::Up);
    fe.dialog.as_mut().unwrap().field_mut().unwrap().clear();
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(visible(&fe).len(), 4);
    assert_eq!(fe.filter_label(0), None);
}

#[test]
fn a_bad_mask_is_reported_and_changes_nothing() {
    let t = fixture();
    let mut fe = open(&t);
    fe.act(Action::Filter);
    *fe.dialog.as_mut().unwrap().field_mut().unwrap() = "a/b".into();
    key(&mut fe, Mods::NONE, Key::Enter);
    assert!(fe.status.as_deref().is_some_and(|s| s.contains("not a path")), "{:?}", fe.status);
    assert_eq!(visible(&fe).len(), 4);
}

#[test]
fn the_column_dialog_changes_order_visibility_and_width_and_is_remembered() {
    let t = fixture();
    let mut fe = open(&t);
    fe.act(Action::Columns);
    assert!(matches!(fe.dialog, Some(Dialog::Columns { cursor: 0, ref columns }) if columns.len() == 5), "{:?}", fe.dialog);
    // The name cannot be hidden.
    key(&mut fe, Mods::NONE, Key::Space);
    // Down to "size" (name, extension, size), move it above the extension, make it narrower.
    key(&mut fe, Mods::NONE, Key::Down);
    key(&mut fe, Mods::NONE, Key::Down);
    key(&mut fe, Mods::SHIFT, Key::Up);
    key(&mut fe, Mods::NONE, Key::Left);
    key(&mut fe, Mods::NONE, Key::Left);
    // Hide "extension", now one below.
    key(&mut fe, Mods::NONE, Key::Down);
    key(&mut fe, Mods::NONE, Key::Space);
    key(&mut fe, Mods::NONE, Key::Enter);
    assert_eq!(fe.dialog, None);
    assert_eq!(fe.view_mode[0], ViewMode::Custom, "the columns are shown");
    assert_eq!(keys(&fe), ["name", "size", "modified", "permissions"]);
    assert_eq!(fe.columns(0)[1].width, 90);
    drop(fe);
    let mut fe = open(&t);
    fe.act(Action::ViewCustom);
    assert_eq!(keys(&fe), ["name", "size", "modified", "permissions"], "new tabs start with the columns chosen last");
    assert_eq!(fe.columns(0)[1].width, 90);
}

#[test]
fn escape_leaves_the_columns_alone() {
    let t = fixture();
    let mut fe = open(&t);
    fe.act(Action::ViewCustom);
    fe.act(Action::Columns);
    key(&mut fe, Mods::NONE, Key::Down);
    key(&mut fe, Mods::NONE, Key::Space);
    key(&mut fe, Mods::NONE, Key::Escape);
    assert_eq!(keys(&fe).len(), 5);
}

#[test]
fn the_view_mode_follows_the_tab() {
    let t = fixture();
    let mut fe = open(&t);
    fe.act(Action::ViewBrief);
    fe.act(Action::TabNew);
    fe.act(Action::ViewList);
    assert_eq!(fe.view_mode[0], ViewMode::List);
    fe.act(Action::TabPrev);
    assert_eq!(fe.view_mode[0], ViewMode::Brief);
    fe.cmd("view.mode_set", json!({"target": {"panel": "left"}, "mode": "full"})).unwrap();
    assert_eq!(fe.view_mode[0], ViewMode::Full, "a command (CLI, MCP) is shown too");
}

#[test]
fn colouring_by_type_is_switched_on_and_off() {
    let t = fixture();
    let mut fe = open(&t);
    let zip = entry(&fe, "pack.zip");
    assert_eq!(fe.row_color(&zip), None, "off by default");
    fe.act(Action::Colors);
    assert_eq!(fe.row_color(&entry(&fe, "pack.zip")).as_deref(), Some("warn"));
    assert_eq!(fe.row_color(&entry(&fe, "sub")).as_deref(), Some("accent"));
    assert_eq!(fe.row_color(&entry(&fe, "photo.PNG")).as_deref(), Some("info"));
    assert_eq!(fe.row_color(&entry(&fe, "alpha.txt")), None);
    drop(fe);
    let mut fe = open(&t);
    assert!(fe.row_color(&entry(&fe, "pack.zip")).is_some(), "remembered");
    fe.act(Action::Colors);
    assert_eq!(fe.row_color(&entry(&fe, "pack.zip")), None);
}

#[test]
fn rows_and_icons_grow_and_shrink_within_limits() {
    let t = fixture();
    let mut fe = open(&t);
    assert_eq!(fe.density(), (30.0, 22.0, 128.0));
    fe.act(Action::RowsTaller);
    fe.act(Action::IconsLarger);
    assert_eq!(fe.density(), (34.0, 26.0, 128.0));
    for _ in 0..40 {
        fe.act(Action::RowsShorter);
        fe.act(Action::IconsSmaller);
    }
    assert_eq!(fe.density(), (18.0, 12.0, 128.0), "stops at the limits");
    assert_eq!(fe.status, None, "no error at a limit: {:?}", fe.status);
}
