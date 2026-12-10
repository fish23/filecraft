//! FC.06b gate: TUI ↔ headless parity (D-28, D-32 P8). The shared scenarios and every binding of
//! the shared keymap that a terminal can send are played as crossterm events through the TUI,
//! drawn into a headless terminal after each step, and must end in the same snapshot as the
//! headless frontend (which the GUI parity test ties to the GUI).

mod common;

use std::path::Path;

use common::{Term, context};
use filecraft_engine::Engine;
use filecraft_frontend::{Frontend, KEYMAP, Key, Mods};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::{Step, fixture, headless_snapshot, run_headless, scenarios};
use serde_json::Value;

fn twin(setup: fn(&Path), steps: &[Step]) -> (Value, Value, TempDir, TempDir) {
    let tt = TempDir::new("parity-tui");
    let th = TempDir::new("parity-headless");
    for t in [&tt, &th] {
        fixture(t.path());
        setup(t.path());
    }
    let mut term = Term::new(tt.path());
    term.play(steps);
    let tui = term.snapshot(tt.path());
    let mut fe = Frontend::new(Engine::new(context(th.path())));
    fe.open(&th.path().join("a"), &th.path().join("b"));
    run_headless(&mut fe, steps);
    let headless = headless_snapshot(&mut fe, th.path());
    (tui, headless, tt, th)
}

#[test]
fn shared_scenarios_pass_in_the_tui_and_match_headless() {
    let mut failed = Vec::new();
    for s in scenarios() {
        let (tui, headless, tt, _) = twin(s.setup, &s.steps);
        if let Err(e) = (s.check)(tt.path(), &tui) {
            failed.push(format!("{} (TUI): {e}", s.name));
        }
        if tui != headless {
            failed.push(format!("{}: TUI and headless differ\n  TUI:      {tui}\n  headless: {headless}", s.name));
        }
    }
    assert!(failed.is_empty(), "parity failures:\n{}", failed.join("\n"));
}

/// Keys a terminal cannot tell apart from others: Ctrl+Tab and Ctrl+Shift+Tab arrive as Tab /
/// BackTab, Alt+F4 is the window manager's. Everything else must behave as headless.
fn terminal_can_send(mods: Mods, key: Key) -> bool {
    !(key == Key::Tab && mods.ctrl) && !(key == Key::F(4) && mods.alt)
}

#[test]
fn every_binding_a_terminal_can_send_does_the_same_in_the_tui_and_headless() {
    let mut failed = Vec::new();
    let mut tried = 0;
    for b in KEYMAP.iter().filter(|b| terminal_can_send(b.mods, b.key)) {
        tried += 1;
        let steps = [Step::Text("be"), Step::Key(Mods::NONE, Key::Escape), Step::Key(b.mods, b.key)];
        let (tui, headless, _, _) = twin(|_| {}, &steps);
        if tui != headless {
            failed.push(format!("{:?} {:?} ({:?})\n  TUI:      {tui}\n  headless: {headless}", b.mods, b.key, b.action));
        }
    }
    assert!(tried >= 40, "the TUI reads the shared keymap ({tried} bindings tried)");
    assert!(failed.is_empty(), "{} binding(s) differ:\n{}", failed.len(), failed.join("\n"));
}
