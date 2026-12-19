//! D-32 P8: the neutral frontend layer works without any GUI. Every shared keyboard scenario
//! runs headless through `Frontend::handle_input` and the keymap, and the keymap itself is one
//! unambiguous table (the GUI and the TUI read it, neither has its own).

use std::collections::HashSet;

use filecraft_engine::Engine;
use filecraft_frontend::{Action, Frontend, KEY_BAR, KEYMAP, KEYS, Key, Mods, REVIEW_KEYMAP, chord_label, lookup, shortcut};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::{fixture, headless_snapshot, run_headless, scenarios};

fn frontend(root: &std::path::Path) -> Frontend {
    let ctx = filecraft_tests::scenarios::context(root);
    let mut fe = Frontend::new(Engine::new(ctx));
    fe.open(&root.join("a"), &root.join("b"));
    fe
}

#[test]
fn every_shared_scenario_passes_headless() {
    let mut failed = Vec::new();
    for s in scenarios() {
        let t = TempDir::new("fe-keys");
        fixture(t.path());
        (s.setup)(t.path());
        let mut fe = frontend(t.path());
        run_headless(&mut fe, &s.steps);
        let v = headless_snapshot(&mut fe, t.path());
        if let Err(e) = (s.check)(t.path(), &v) {
            failed.push(format!("{}: {e}", s.name));
        }
    }
    assert!(failed.is_empty(), "headless scenarios failed:\n{}", failed.join("\n"));
}

#[test]
fn the_keymap_is_one_unambiguous_table() {
    let mut seen = HashSet::new();
    for b in KEYMAP {
        assert!(seen.insert((b.mods, b.key)), "{:?} is bound twice", (b.mods, b.key));
    }
    assert!(KEYMAP.len() >= 40, "the panel keymap is in the shared table, got {} bindings", KEYMAP.len());
    // Most specific binding first: Alt+F5 packs, F5 copies, Shift+F5 still copies (egui semantics).
    assert_eq!(lookup(Mods::ALT, Key::F(5)), Some(Action::Pack));
    assert_eq!(lookup(Mods::NONE, Key::F(5)), Some(Action::Copy));
    assert_eq!(lookup(Mods::SHIFT, Key::F(5)), Some(Action::Copy));
    assert_eq!(lookup(Mods::SHIFT, Key::F(8)), Some(Action::Delete));
    assert_eq!(lookup(Mods::NONE, Key::F(8)), Some(Action::Trash));
    assert_eq!(lookup(Mods::CTRL_SHIFT, Key::Tab), Some(Action::TabPrev));
    assert_eq!(lookup(Mods::CTRL, Key::Tab), Some(Action::TabNext));
    assert_eq!(lookup(Mods::CTRL, Key::F(5)), Some(Action::SortDate));
    assert_eq!(lookup(Mods::CTRL, Key::Char('x')), None);
    assert_eq!(lookup(Mods::NONE, Key::F(1)), Some(Action::KeysHelp));
    assert_eq!(lookup(Mods::CTRL, Key::Char('l')), Some(Action::GoTo));
    assert_eq!(lookup(Mods::CTRL, Key::Char('p')), Some(Action::OpPause));
    assert_eq!(lookup(Mods::CTRL_SHIFT, Key::Char('b')), Some(Action::OpBackground), "D-39: Ctrl+Shift+B");
    assert_eq!(lookup(Mods::CTRL, Key::Char('b')), Some(Action::BookmarkAdd), "D-39: Ctrl+B adds a bookmark");
    assert_eq!(lookup(Mods::CTRL, Key::Char('d')), Some(Action::Hotlist));
    assert_eq!(lookup(Mods::CTRL, Key::Char('o')), Some(Action::TerminalShow), "D-48: Ctrl+O as in MC, the built-in terminal");
    assert_eq!(lookup(Mods::ALT, Key::Char('t')), Some(Action::Terminal), "D-48: the key that arrives inside MC too");
    assert_eq!(lookup(Mods::CTRL, Key::Char('k')), Some(Action::OpCancel));
    // Menus and the key bar show the keymap's own keys.
    assert_eq!(shortcut(Action::Rename), "Shift+F6");
    assert_eq!(shortcut(Action::TabNew), "Ctrl+T");
    for (label, _, action) in KEY_BAR {
        assert_eq!(&shortcut(*action), label, "key bar label of {action:?}");
    }
}

/// F1 (2026-12-19): the key reference cannot fall behind the keymaps.
#[test]
fn the_key_reference_names_every_binding() {
    let named: HashSet<&str> = KEYS.iter().flat_map(|(_, rows)| rows.iter()).flat_map(|(k, _)| k.split(" / ")).collect();
    for b in KEYMAP.iter().chain(REVIEW_KEYMAP) {
        let chord = chord_label(b.mods, b.key);
        assert!(named.contains(chord.as_str()), "F1 does not mention {chord} ({:?})", b.action);
    }
    assert_eq!(KEYS[0].0, "Panels", "what moves between the panels comes first");
}
