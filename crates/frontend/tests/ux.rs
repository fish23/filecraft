//! FC.10 step 4c in the shared frontend (FC-UX-01): the configurable toolbar, the context menu
//! and breadcrumbs, all reachable from the keyboard.
#![cfg(target_os = "linux")]

use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Action, Dialog, Frontend, Key, MENU, Mods, ScriptInput, action_from_id, action_id};
use filecraft_model::RawPath;
use filecraft_testkit::TempDir;

const N: Mods = Mods::NONE;

fn fixture() -> TempDir {
    let t = TempDir::new("fe-ux");
    t.file("a/deep/er/file.txt", b"x");
    t.file("a/notes.txt", b"n");
    t.dir("b");
    t
}

fn open(t: &TempDir) -> Frontend {
    let ctx = Context::desktop().synchronous().with_config_dir(t.path().join("config"));
    let mut fe = Frontend::new(Engine::new(ctx));
    fe.open(&t.path().join("a/deep/er"), &t.path().join("b"));
    fe.pump();
    fe
}

fn key(fe: &mut Frontend, m: Mods, k: Key) {
    fe.handle_input(&mut ScriptInput::key(m, k));
    fe.pump();
}

#[test]
fn every_menu_action_has_a_stable_id() {
    for (_, items) in MENU {
        for (_, action) in *items {
            assert_eq!(action_from_id(&action_id(*action)).map(|x| x.0), Some(*action), "{action:?}");
        }
    }
    assert_eq!(action_id(Action::ViewThumbnails), "view_thumbnails");
    assert_eq!(action_id(Action::Copy), "copy");
    assert!(action_from_id("no_such").is_none());
}

#[test]
fn the_toolbar_dialog_chooses_and_orders_buttons() {
    let t = fixture();
    let mut fe = open(&t);
    assert!(fe.toolbar().is_empty());
    fe.act(Action::Toolbar);
    let at = |fe: &mut Frontend, action: Action| {
        key(fe, N, Key::Home);
        for _ in 0..200 {
            match &fe.dialog {
                Some(Dialog::Toolbar { cursor, items }) if items[*cursor].action == action => return,
                Some(Dialog::Toolbar { .. }) => key(fe, N, Key::Down),
                other => panic!("{other:?}"),
            }
        }
        panic!("no {action:?}");
    };
    at(&mut fe, Action::Refresh);
    key(&mut fe, N, Key::Space);
    at(&mut fe, Action::Mkdir);
    key(&mut fe, N, Key::Space);
    // Mkdir before Refresh.
    key(&mut fe, Mods::SHIFT, Key::Up);
    for _ in 0..100 {
        key(&mut fe, Mods::SHIFT, Key::Up);
    }
    key(&mut fe, N, Key::Enter);
    assert!(fe.dialog.is_none());
    let shown: Vec<Action> = fe.toolbar().iter().map(|x| x.0).collect();
    assert_eq!(shown, [Action::Mkdir, Action::Refresh]);
    assert_eq!(fe.toolbar()[0].1, "New directory");
    // Kept for the next start; the dialog lists the chosen ones first, in their order.
    let mut again = open(&t);
    assert_eq!(again.toolbar().len(), 2);
    again.act(Action::Toolbar);
    match &again.dialog {
        Some(Dialog::Toolbar { items, .. }) => {
            assert_eq!((items[0].action, items[0].shown, items[1].action, items[2].shown), (Action::Mkdir, true, Action::Refresh, false))
        }
        other => panic!("{other:?}"),
    }
    key(&mut again, N, Key::Space);
    key(&mut again, N, Key::Escape);
    assert_eq!(again.toolbar().len(), 2, "cancelled");
}

#[test]
fn shift_f10_opens_a_menu_for_the_entry_under_the_cursor() {
    let t = fixture();
    let mut fe = open(&t);
    fe.set_cursor(0, &RawPath::from_bytes(b"file.txt".to_vec()));
    key(&mut fe, Mods::SHIFT, Key::F(10));
    assert!(!fe.quit_requested, "not F10");
    let actions = |fe: &Frontend| match &fe.dialog {
        Some(Dialog::Context { items, .. }) => items.iter().map(|x| x.1).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    let on_file = actions(&fe);
    for a in [Action::Enter, Action::View, Action::Edit, Action::Copy, Action::Move, Action::Rename, Action::Trash, Action::Mkdir] {
        assert!(on_file.contains(&a), "{a:?}");
    }
    assert!(!on_file.contains(&Action::Unpack), "not an archive");
    // Down to "Copy…" and Enter: the same dialog as F5.
    let copy = on_file.iter().position(|a| *a == Action::Copy).unwrap();
    for _ in 0..copy {
        key(&mut fe, N, Key::Down);
    }
    key(&mut fe, N, Key::Enter);
    assert!(matches!(fe.dialog, Some(Dialog::Transfer { moving: false, .. })), "{:?}", fe.dialog);
    key(&mut fe, N, Key::Escape);
    // On `..` nothing that changes it is offered.
    fe.set_cursor(0, &RawPath::from_bytes(b"..".to_vec()));
    key(&mut fe, Mods::SHIFT, Key::F(10));
    let up = actions(&fe);
    assert!(up.contains(&Action::Enter) && up.contains(&Action::Mkdir));
    assert!(!up.contains(&Action::Trash) && !up.contains(&Action::Rename) && !up.contains(&Action::Copy));
    key(&mut fe, N, Key::Escape);
    assert!(fe.dialog.is_none());
}

#[test]
fn breadcrumbs_name_every_parent_and_go_there() {
    let t = fixture();
    let mut fe = open(&t);
    let labels: Vec<String> = fe.crumbs(0).iter().map(|c| c.label.clone()).collect();
    assert_eq!(labels.first().map(String::as_str), Some("/"));
    assert_eq!(&labels[labels.len() - 3..], ["a", "deep", "er"]);
    let a = labels.len() - 3;
    fe.go_crumb(0, a);
    fe.pump();
    assert_eq!(fe.engine().display_location(fe.tab(0).location.as_ref().unwrap()), t.path().join("a").display().to_string());
}
