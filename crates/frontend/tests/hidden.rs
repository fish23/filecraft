//! D-41: hidden files shown by default in the shared frontend (GUI and TUI); Ctrl+H switches the
//! active tab and remembers the choice in `view.show_hidden` for new tabs and the next start.
#![cfg(target_os = "linux")]

use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Frontend, Key, Mods, ScriptInput};
use filecraft_testkit::TempDir;

fn open(t: &TempDir) -> Frontend {
    let ctx = Context::desktop().synchronous().with_config_dir(t.path().join("config")).with_state_dir(t.path().join("state"));
    let mut fe = Frontend::new(Engine::new(ctx));
    fe.open(&t.path().join("a"), &t.path().join("b"));
    fe.pump();
    fe
}

fn visible(fe: &Frontend, side: usize) -> Vec<String> {
    fe.tab(side).view().iter().map(|e| e.name.display_lossy()).collect()
}

#[test]
fn hidden_shown_by_default_and_ctrl_h_is_remembered() {
    let t = TempDir::new("fe-hidden");
    t.file("a/.dot", b"x");
    t.file("a/plain", b"x");
    t.file("b/.rc", b"x");
    let mut fe = open(&t);
    assert_eq!(visible(&fe, 0), [".dot", "plain"]);
    assert_eq!(visible(&fe, 1), [".rc"]);
    fe.handle_input(&mut ScriptInput::key(Mods::CTRL, Key::Char('h')));
    fe.pump();
    assert_eq!(visible(&fe, 0), ["plain"]);
    assert_eq!(visible(&fe, 1), [".rc"], "only the active panel switches at once");
    assert_eq!(fe.engine().setting("view.show_hidden").and_then(|v| v.as_bool()), Some(false), "the choice is remembered");
    drop(fe);
    let fe = open(&t);
    assert_eq!(visible(&fe, 0), ["plain"], "next start");
    assert_eq!(visible(&fe, 1), Vec::<String>::new());
}
