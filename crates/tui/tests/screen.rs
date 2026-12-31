//! FC.06b: what the TUI draws, checked on a headless terminal (`TestBackend`).

mod common;

use common::{Term, context};
use filecraft_engine::Engine;
use filecraft_engine::access::{AccessArgs, AccessPolicy, LaunchKind};
use filecraft_frontend::{Key, Mods};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::fixture;

fn term() -> (Term, TempDir) {
    let t = TempDir::new("tui-screen");
    fixture(t.path());
    (Term::new(t.path()), t)
}

const N: Mods = Mods::NONE;

#[test]
fn two_panels_with_paths_entries_and_the_key_bar() {
    let (t, root) = term();
    let a = root.path().join("a").display().to_string();
    // 100 columns: a long path keeps its end (the directory shown), the beginning is elided.
    let tail: String = a.chars().skip(a.chars().count() - 20).collect();
    assert!(t.shows(&a) || t.shows(&tail) && t.shows("…"), "left panel title ends with its directory:\n{}", t.screen().join("\n"));
    let wide = Term::with(Engine::new(context(root.path())), root.path(), 240, 30);
    assert!(wide.shows(&a), "a wide terminal shows the whole path:\n{}", wide.screen().join("\n"));
    for name in ["alpha.txt", "beta.log", "readme.md", "sub", ".."] {
        assert!(t.shows(name), "{name} listed:\n{}", t.screen().join("\n"));
    }
    for label in ["F3 View", "F5 Copy", "F6 Move", "F7 MkDir", "F8 Trash", "F10 Quit"] {
        assert!(t.shows(label), "key bar shows {label}:\n{}", t.screen().join("\n"));
    }
    assert!(t.shows("<DIR>"), "Full view shows the size column");
}

#[test]
fn dialogs_show_and_their_field_takes_typing() {
    let (mut t, root) = term();
    t.typed("al");
    t.key(N, Key::Escape);
    t.key(N, Key::F(5));
    assert!(t.shows("Copy"), "{}", t.screen().join("\n"));
    assert!(t.shows(&root.path().join("b").display().to_string()), "the destination is prefilled");
    t.key(N, Key::Escape);
    assert!(t.tui.dialog.is_none());
    t.key(N, Key::F(7));
    assert!(t.shows("New directory"));
    t.typed("Docs");
    t.key(N, Key::Backspace);
    assert!(t.shows("Doc"), "the field shows what is typed:\n{}", t.screen().join("\n"));
    t.key(N, Key::Enter);
    assert!(root.path().join("a/Doc").is_dir());
}

#[test]
fn collision_dialog_lists_numbered_options() {
    let (mut t, root) = term();
    std::fs::write(root.path().join("b/alpha.txt"), "old").unwrap();
    t.typed("al");
    t.key(N, Key::Escape);
    t.key(N, Key::F(5));
    t.key(N, Key::Enter);
    assert!(t.tui.pending_decision().is_some());
    assert!(t.shows("Target exists"), "{}", t.screen().join("\n"));
    assert!(t.shows("1 "), "options are numbered");
    assert!(t.shows("alpha.txt"));
}

#[test]
fn viewer_shows_the_file_and_scrolls() {
    let (mut t, _root) = term();
    t.typed("rea");
    t.key(N, Key::Escape);
    t.key(N, Key::F(3));
    assert!(t.shows("Hello from FileCraft") && t.shows("second line"), "{}", t.screen().join("\n"));
    t.key(N, Key::Down);
    assert!(!t.shows("Hello from FileCraft"), "Down scrolls the viewer by a line:\n{}", t.screen().join("\n"));
    t.key(N, Key::Escape);
    assert!(t.tui.viewer.is_none());
}

#[test]
fn quick_search_status_and_key_help() {
    let (mut t, _root) = term();
    t.typed("re");
    assert!(t.shows("re_"), "quick search shows in the status line:\n{}", t.screen().join("\n"));
    t.key(N, Key::Escape);
    t.key(N, Key::F(1));
    assert!(t.shows("Keyboard") && t.shows("quick search"), "F1 shows the key reference:\n{}", t.screen().join("\n"));
    t.key(N, Key::Escape);
    assert!(!t.tui.show_keys);
}

#[test]
fn hotlist_and_multi_rename_are_drawn() {
    let (mut t, _root) = term();
    t.key(Mods::CTRL, Key::Char('d'));
    assert!(t.shows("Bookmarks"), "D-39: the hotlist is the bookmark list");
    t.key(N, Key::Char('a'));
    assert!(t.shows("1 "), "the added directory is listed with its key:\n{}", t.screen().join("\n"));
    t.key(N, Key::Char('d'));
    assert!(t.shows("Kind") && t.shows("place"), "D shows the detail:\n{}", t.screen().join("\n"));
    t.key(N, Key::Escape);
    t.key(N, Key::Escape);
    t.key(N, Key::Insert);
    t.key(N, Key::Insert);
    t.key(Mods::CTRL, Key::Char('m'));
    assert!(t.shows("Multi-Rename"), "{}", t.screen().join("\n"));
    t.typed("x");
    assert!(t.tui.multi_rename.as_ref().is_some_and(|m| m.name_mask == "[N]x"), "typing edits the name mask");
    assert!(t.shows("alphax.txt") || t.shows("betax.log") || t.shows("subx"), "the preview follows:\n{}", t.screen().join("\n"));
    t.key(N, Key::Enter);
    let renamed = std::fs::read_dir(_root.path().join("a")).unwrap().filter_map(Result::ok).any(|e| e.file_name().to_string_lossy().contains('x'));
    assert!(renamed, "Enter starts the renaming");
    t.key(N, Key::Escape);
    assert!(t.tui.multi_rename.is_none());
}

#[test]
fn f9_menu_reaches_actions_without_a_key() {
    let (mut t, _root) = term();
    t.key(N, Key::F(9));
    // What does not fit into 100 columns comes into view with its menu: Edit, View, Go, Bookmarks, Tools.
    assert!(t.shows("Menu ▸") && t.shows("Show hidden files"));
    for _ in 0..5 {
        t.key(N, Key::Right);
    }
    assert!(t.shows("Recover interrupted operations"), "{}", t.screen().join("\n"));
    // The end of Tools is in the next column: it comes into view as the cursor gets there.
    for _ in 0..9 {
        t.key(N, Key::Down);
    }
    assert!(t.shows("Associations…"), "{}", t.screen().join("\n"));
    assert!(t.shows("Allow writing into ZIP archives"));
    t.key(N, Key::Left);
    t.key(N, Key::Enter);
    assert_eq!(t.tui.dialog, Some(filecraft_frontend::Dialog::Hotlist), "Left went back to Bookmarks");
    t.key(N, Key::Escape);
    t.key(N, Key::F(9));
    t.key(N, Key::Left);
    assert!(t.shows("Keyboard"), "round to Help");
    t.key(N, Key::Escape);
    assert!(!t.shows("Recover interrupted operations"), "Esc closes the menu");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn restricted_session_shows_the_indicator() {
    let t = TempDir::new("tui-restricted");
    fixture(t.path());
    let (access, _) = AccessArgs::extract(vec!["--root".into(), t.path().into()]).unwrap();
    let policy = AccessPolicy::resolve(&access, t.path(), LaunchKind::Local).unwrap().unwrap();
    let engine = Engine::new(context(t.path()).with_access(std::sync::Arc::new(policy)));
    let mut term = Term::with(engine, t.path(), 100, 30);
    assert!(term.shows("RESTRICTED SESSION"), "{}", term.screen().join("\n"));
    term.key(Mods::CTRL, Key::Char('i'));
    assert!(term.shows("Access Policy") && term.shows("ALL WITHIN ROOT"), "{}", term.screen().join("\n"));
}

/// FC.08 step 3a: a sandbox session shows its indicator and the sandbox in both panels; Enter on
/// a script opens the internal viewer, nothing runs (FC-SB-04).
#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn sandbox_session_shows_the_indicator_and_views_instead_of_running() {
    let t = TempDir::new("tui-sandbox");
    t.file("base/notes.txt", b"just notes");
    t.file("base/run.sh", format!("#!/bin/sh\ntouch '{}'\n", t.path().join("ran").display()).as_bytes());
    std::fs::set_permissions(t.path().join("base/run.sh"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let store = filecraft_sandbox::Store::open(&t.path().join("state"))
        .unwrap()
        .with_disk_reserve(filecraft_sandbox::DiskReserve { min_bytes: 0, percent: 0 });
    let base = filecraft_model::RawPath::from_bytes(t.path().join("base").as_os_str().as_encoded_bytes().to_vec());
    let opts = filecraft_sandbox::CreateOptions { label: Some("night-01".into()), ..Default::default() };
    let sb = filecraft_sandbox::Shared::new(store.create(&base, &opts).unwrap());
    let engine = Engine::new(context(t.path()).with_sandbox(sb).with_launch(vec!["xdg-open".into()]));
    let mut term = Term::with(engine, t.path(), 100, 30);
    let root = term.tui.engine().sandbox_root().unwrap();
    term.tui.open_locations(&root, &root);
    term.settle();
    assert!(term.shows("SANDBOX night-01"), "{}", term.screen().join("\n"));
    assert!(term.shows("notes.txt") && term.shows("run.sh"), "{}", term.screen().join("\n"));
    term.key(N, Key::End);
    term.key(N, Key::Enter);
    assert!(term.shows("touch"), "the script is shown by the internal viewer: {}", term.screen().join("\n"));
    assert!(!t.path().join("ran").exists(), "nothing ran");
}

/// AT-FC-AP-05B: a sandbox under an explicit read-only root: both indicators; the overlay still
/// takes changes (the root's write scope matters for the commit, not for the overlay).
#[test]
#[cfg_attr(target_os = "macos", ignore = "restricted sessions and sandboxes are not on macOS yet")]
fn sandbox_under_a_read_only_root_shows_both_indicators_and_takes_changes() {
    let t = TempDir::new("tui-sandbox-root");
    t.file("base/notes.txt", b"n");
    let store = filecraft_sandbox::Store::open(&t.path().join("state"))
        .unwrap()
        .with_disk_reserve(filecraft_sandbox::DiskReserve { min_bytes: 0, percent: 0 });
    let base = filecraft_model::RawPath::from_bytes(t.path().join("base").as_os_str().as_encoded_bytes().to_vec());
    let sb = filecraft_sandbox::Shared::new(store.create(&base, &filecraft_sandbox::CreateOptions::default()).unwrap());
    let (access, _) = AccessArgs::extract(vec!["--root".into(), t.path().into()]).unwrap();
    let policy = AccessPolicy::resolve(&access, t.path(), LaunchKind::Local).unwrap().unwrap();
    let engine = Engine::new(context(t.path()).with_sandbox(sb).with_access(std::sync::Arc::new(policy)));
    let mut term = Term::with(engine, t.path(), 100, 30);
    let root = term.tui.engine().sandbox_root().unwrap();
    term.tui.open_locations(&root, &root);
    term.settle();
    assert!(term.shows("RESTRICTED SESSION") && term.shows("SANDBOX"), "{}", term.screen().join("\n"));
    term.key(N, Key::F(7));
    term.typed("made");
    term.key(N, Key::Enter);
    term.settle();
    assert!(term.shows("made"), "F7 into the overlay: {}", term.screen().join("\n"));
    assert!(!t.path().join("base/made").exists());
}

#[test]
fn tiny_and_resized_terminals_do_not_break_the_drawing() {
    let t = TempDir::new("tui-tiny");
    fixture(t.path());
    for (w, h) in [(1, 1), (20, 5), (40, 10), (300, 80)] {
        let mut term = Term::with(Engine::new(context(t.path())), t.path(), w, h);
        term.key(N, Key::F(5));
        term.key(N, Key::Escape);
    }
}

#[test]
fn go_to_lists_the_history_and_operations_show_their_state() {
    let (mut t, root) = term();
    t.typed("su");
    t.key(N, Key::Escape);
    t.key(N, Key::Enter);
    t.key(Mods::CTRL, Key::Char('l'));
    assert!(t.shows("Go to"), "{}", t.screen().join("\n"));
    let a = root.path().join("a").display().to_string();
    let tail: String = a.chars().skip(a.chars().count() - 20).collect();
    assert!(t.shows(&tail), "the history lists the parent directory:\n{}", t.screen().join("\n"));
    t.key(N, Key::Escape);
    t.key(N, Key::Backspace);
    std::fs::write(root.path().join("b/alpha.txt"), "old").unwrap();
    t.typed("al");
    t.key(N, Key::Escape);
    t.key(N, Key::F(5));
    t.key(N, Key::Enter);
    t.key(Mods::CTRL, Key::Char('p'));
    t.key(Mods::CTRL_SHIFT, Key::Char('b'));
    assert!(t.shows("paused") && t.shows("background"), "the operation line shows pause and mode:\n{}", t.screen().join("\n"));
    assert!(t.shows("Ctrl+P") && t.shows("Ctrl+K"), "and the keys that control it");
    t.key(Mods::CTRL, Key::Char('k'));
    assert!(t.shows("cancelled"), "{}", t.screen().join("\n"));
}

#[test]
fn the_run_program_question_is_drawn() {
    use std::os::unix::fs::PermissionsExt;
    let t = TempDir::new("tui-exec");
    fixture(t.path());
    let s = t.file("a/go.sh", b"#!/bin/sh\ntrue\n");
    std::fs::set_permissions(&s, std::fs::Permissions::from_mode(0o755)).unwrap();
    let engine = Engine::new(context(t.path()).with_launch(vec!["/bin/true".into()]));
    let mut term = common::Term::with(engine, t.path(), 100, 30);
    term.typed("go");
    term.key(N, Key::Escape);
    term.key(N, Key::Enter);
    assert!(term.shows("Run program?") && term.shows("go.sh"), "{}", term.screen().join("\n"));
    assert!(term.tui.terminal, "the TUI is a terminal frontend");
    term.key(N, Key::Enter);
    assert!(term.tui.engine_mut().take_foreground().is_some(), "confirmed: the TUI runs it in the foreground");
}

#[test]
fn the_viewer_shows_hex_for_binary_files() {
    let t = TempDir::new("tui-hex");
    fixture(t.path());
    t.file("a/blob.bin", &(0..=255u8).collect::<Vec<u8>>());
    let mut term = common::Term::new(t.path());
    term.typed("blo");
    term.key(N, Key::Escape);
    term.key(N, Key::F(3));
    term.tui.wait_viewer(std::time::Duration::from_secs(5));
    term.settle();
    assert!(term.shows("00000000  00 01 02 03"), "{}", term.screen().join("\n"));
    assert!(term.shows("F4"), "the viewer names the key that switches to text");
    term.key(N, Key::F(4));
    assert!(!term.shows("00000000  00 01 02 03"), "F4 shows text");
}

#[test]
fn open_with_and_edit_copy_are_drawn() {
    let t = TempDir::new("tui-openwith");
    fixture(t.path());
    let engine = Engine::new(context(t.path()).with_launch(vec!["/bin/true".into()]));
    let mut term = common::Term::with(engine, t.path(), 100, 30);
    term.typed("al");
    term.key(N, Key::Escape);
    term.key(N, Key::F(9));
    let (x, y) = term.find("Open with").expect("Open with is in the F9 menu");
    term.mouse(filecraft_tui::crossterm::event::MouseEventKind::Down(filecraft_tui::crossterm::event::MouseButton::Left), x, y);
    assert!(term.shows("Open with") && term.shows("alpha.txt"), "{}", term.screen().join("\n"));
    assert!(term.shows("Always"), "the remember option is shown");
    term.key(N, Key::Escape);
    assert!(term.shows("F4 Edit"), "the key bar has F4");
}

/// FC-VIEW-01/02: File List shows names only, Full adds the permissions, Custom Columns follow
/// the tab's columns (Ctrl+F7 / Ctrl+F2 / Ctrl+F8; the View menu switches a column).
#[test]
fn file_list_full_and_custom_columns() {
    use filecraft_frontend::Action;
    let root = TempDir::new("tui-view-modes");
    fixture(root.path());
    let mut t = Term::new(root.path());
    // Both panels get the same treatment, so the screen shows one mode only.
    let both = |t: &mut Term, f: &dyn Fn(&mut Term)| {
        f(t);
        t.key(Mods::NONE, Key::Tab);
        f(t);
        t.key(Mods::NONE, Key::Tab);
        t.draw();
    };
    assert!(t.shows("-rw-r--r--") && t.shows("Perm"), "Full shows the permissions:\n{}", t.screen().join("\n"));
    both(&mut t, &|t| t.key(Mods::CTRL, Key::F(7)));
    assert!(t.shows("alpha.txt") && !t.shows("-rw-r--r--") && !t.shows("Size"), "File List is names only:\n{}", t.screen().join("\n"));
    both(&mut t, &|t| {
        t.key(Mods::CTRL, Key::F(8));
        t.tui.act(Action::ColumnPermissions);
        t.tui.act(Action::ColumnSize);
    });
    assert!(t.shows("Date") && !t.shows("Size") && !t.shows("-rw-r--r--"), "Custom follows the columns:\n{}", t.screen().join("\n"));
    both(&mut t, &|t| t.key(Mods::CTRL, Key::F(2)));
    assert!(t.shows("Size") && t.shows("-rw-r--r--"), "Full is the full set again:\n{}", t.screen().join("\n"));
}

/// FC-VIEW-01: Tree shows the directories from the root down to the location; Right opens one,
/// Down moves into it (the location follows).
#[test]
fn tree_mode_draws_directories_and_follows_the_cursor() {
    let root = TempDir::new("tui-tree");
    fixture(root.path());
    let mut t = Term::new(root.path());
    t.key(Mods::CTRL, Key::F(9));
    assert!(t.shows("▾") && !t.shows("alpha.txt"), "a tree of directories, no files:\n{}", t.screen().join("\n"));
    t.key(Mods::NONE, Key::Right);
    assert!(t.shows("▸ sub"), "the location was opened, its directory is a closed node:\n{}", t.screen().join("\n"));
    t.key(Mods::NONE, Key::Down);
    t.settle();
    t.key(Mods::NONE, Key::Tab);
    t.key(Mods::NONE, Key::Tab);
    assert_eq!(t.tui.tab(0).location.as_ref().map(|l| l.display()).unwrap_or_default(), root.path().join("a/sub").display().to_string());
}

/// FC-UX-06, FC-UX-07: safe mode says so all the time; F1 names what draws and where the log is.
#[test]
fn safe_mode_has_a_banner_and_f1_says_what_draws() {
    let (mut t, _root) = term();
    assert!(!t.shows("SAFE MODE"));
    t.tui.safe_mode = true;
    t.draw();
    assert!(t.screen()[0].contains("SAFE MODE"));
    t.key(N, Key::F(1));
    t.typed("drawn");
    assert!(t.shows("the terminal"));
}

/// Tools → Settings…
#[test]
fn the_general_settings_are_there() {
    let (mut t, _root) = term();
    t.tui.act(filecraft_frontend::Action::Settings);
    t.draw();
    assert!(t.shows("Window drawn by (next start)") && t.shows("Local log keeps"));
    t.key(N, Key::Space);
    t.key(N, Key::Enter);
    assert_eq!(t.tui.engine().setting("session.restore"), Some(serde_json::json!(false)));
}
