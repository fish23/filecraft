//! FC.10 step 2b: File List and Custom Columns in the shared frontend (FC-VIEW-01/02): the
//! modes per panel, the columns each mode shows, what a cell says and how the columns are
//! switched. GUI and TUI draw exactly what `columns` and `cell` give them.
#![cfg(target_os = "linux")]

use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Action, Frontend, ViewMode, cell, format_mode};
use filecraft_testkit::TempDir;
use std::os::unix::fs::PermissionsExt;

fn fe() -> (Frontend, TempDir) {
    let t = TempDir::new("view-modes");
    t.file("a/alpha.txt", b"alpha\n");
    t.file("a/sub/inner.txt", b"x");
    std::fs::set_permissions(t.path().join("a/alpha.txt"), std::fs::Permissions::from_mode(0o640)).unwrap();
    t.dir("b");
    let mut fe = Frontend::new(Engine::new(Context::desktop().synchronous()));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    fe.pump();
    (fe, t)
}

fn keys(fe: &Frontend, side: usize) -> Vec<&'static str> {
    fe.columns(side).iter().map(|c| c.key).collect()
}

#[test]
fn modes_are_per_panel_and_follow_a_swap() {
    let (mut fe, _t) = fe();
    assert_eq!(fe.view_mode, [ViewMode::Full; 2]);
    fe.act(Action::ViewList);
    assert_eq!(fe.view_mode, [ViewMode::List, ViewMode::Full]);
    fe.act(Action::OtherPanel);
    fe.act(Action::ViewCustom);
    assert_eq!(fe.view_mode, [ViewMode::List, ViewMode::Custom]);
    fe.act(Action::SwapPanels);
    assert_eq!(fe.view_mode, [ViewMode::Custom, ViewMode::List]);
}

#[test]
fn each_mode_shows_its_columns() {
    let (mut fe, _t) = fe();
    assert_eq!(keys(&fe, 0), ["name", "extension", "size", "modified", "permissions"], "Full: name, extension, size, date, permissions");
    fe.act(Action::ViewList);
    assert_eq!(keys(&fe, 0), ["name"], "File List: names only");
    fe.act(Action::ViewBrief);
    assert_eq!(keys(&fe, 0), ["name"]);
    fe.act(Action::ViewCustom);
    assert_eq!(keys(&fe, 0), ["name", "extension", "size", "modified", "permissions"], "Custom starts from the tab's columns");
}

#[test]
fn columns_switch_per_tab_and_never_hide_the_name() {
    let (mut fe, _t) = fe();
    fe.act(Action::ViewCustom);
    fe.act(Action::ColumnPermissions);
    fe.act(Action::ColumnSize);
    assert_eq!(keys(&fe, 0), ["name", "extension", "modified"]);
    assert_eq!(keys(&fe, 1), ["name", "extension", "size", "modified", "permissions"], "the other panel keeps its columns");
    fe.act(Action::ColumnSize);
    assert_eq!(keys(&fe, 0), ["name", "extension", "size", "modified"], "toggling again shows it back, in its place");
    // Full ignores the custom set: it is always the full set.
    fe.act(Action::ViewFull);
    assert_eq!(keys(&fe, 0).len(), 5);
}

#[test]
fn cells_say_what_the_columns_show() {
    let (mut fe, _t) = fe();
    let rows = fe.tab(0).rows(false);
    let alpha = rows.iter().find(|e| e.name.display_lossy() == "alpha.txt").unwrap();
    let sub = rows.iter().find(|e| e.name.display_lossy() == "sub").unwrap();
    let tz = filecraft_frontend::TimeZone::utc();
    assert_eq!(cell(alpha, "extension", &tz), "txt");
    assert_eq!(cell(alpha, "size", &tz), "6 B");
    assert_eq!(cell(alpha, "permissions", &tz), "-rw-r-----");
    assert_eq!(cell(sub, "size", &tz), "<DIR>");
    assert!(cell(sub, "permissions", &tz).starts_with('d'));
    assert_eq!(cell(sub, "extension", &tz), "");
    assert_eq!(format_mode(0o100755, false), "-rwxr-xr-x");
    assert_eq!(format_mode(0o040700, true), "drwx------");
    assert_eq!(format_mode(0o104755, false), "-rwsr-xr-x", "setuid");
    assert_eq!(format_mode(0o041777, true), "drwxrwxrwt", "sticky");
    let _ = &mut fe;
}
