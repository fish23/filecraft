//! T3 (D-48): the command line under the panels. Typing goes there, the built-in terminal's
//! shell runs it in the panel's directory; the quick search is on Ctrl+S.

mod common;

use std::time::{Duration, Instant};

use common::Term;
use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Key, Mods};
use filecraft_testkit::{TempDir, pty_helper};
use filecraft_tests::scenarios::fixture;
use filecraft_tui::crossterm::event::Event;
use serde_json::json;

const N: Mods = Mods::NONE;
const ALT: Mods = Mods::ALT;

fn open(t: &TempDir) -> Term {
    let ctx = Context::desktop()
        .with_config_dir(t.path().join("config"))
        .with_state_dir(t.path().join("state"))
        .with_trash_dir(t.path().join("trash"))
        .with_launch(vec!["true".into()]);
    let mut term = Term::with(Engine::new(ctx), t.path(), 100, 30);
    term.tui.terminal_helper = Some(pty_helper(t.path()));
    term.tui.cmd("settings.set", json!({"key": "terminal.shell", "value": ["/bin/bash", "--norc", "--noprofile"]})).unwrap();
    term.settle();
    term
}

fn term() -> (Term, TempDir) {
    let t = TempDir::new("tui-cmd");
    fixture(t.path());
    (open(&t), t)
}

fn until(t: &mut Term, what: &str, done: impl Fn(&Term) -> bool) {
    let start = Instant::now();
    loop {
        t.tui.pump();
        t.draw();
        if done(t) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "{what}:\n{}", t.screen().join("\n"));
        std::thread::sleep(Duration::from_millis(3));
    }
}

/// The command line as drawn (the row above the status line).
fn line(t: &Term) -> String {
    let s = t.screen();
    s[s.len() - 3].trim_end().to_owned()
}

fn place(t: &Term, side: usize) -> String {
    t.tui.tab(side).location.as_ref().map(filecraft_model::Location::display).unwrap_or_default()
}

fn cursor(t: &Term) -> String {
    t.tui.tab(t.tui.active()).cursor.as_ref().map(|c| c.display_lossy()).unwrap_or_default()
}

fn file(root: &TempDir, name: &str) -> String {
    std::fs::read_to_string(root.path().join(name)).unwrap_or_default()
}

#[test]
fn typing_goes_to_the_command_line_and_enter_runs_it_in_the_panels_directory() {
    let (mut t, root) = term();
    assert!(line(&t).ends_with("/a$"), "the directory stands in front: {:?}", line(&t));
    t.typed("pwd > out; echo so$((1+1))me");
    assert!(line(&t).ends_with("$ pwd > out; echo so$((1+1))me"), "{:?}", line(&t));
    assert!(t.tui.quick.is_none());
    t.key(N, Key::Enter);
    until(&mut t, "the output", |t| t.shows("so2me"));
    assert_eq!(file(&root, "a/out").trim(), root.path().join("a").display().to_string());
    assert!(line(&t).ends_with("/a$"), "the line is empty again: {:?}", line(&t));
    until(&mut t, "the panel shows the new file", |t| t.shows("out    "));
    until(&mut t, "the panels have the keys back", |t| !t.tui.terminal_focused());
    // The other panel's directory is gone to first.
    t.key(N, Key::Tab);
    t.typed("pwd > here");
    t.key(N, Key::Enter);
    until(&mut t, "in b", |_| file(&root, "b/here").trim() == root.path().join("b").display().to_string());
    t.key(Mods::CTRL, Key::Char('o'));
    assert!(!t.shows("bash-"), "Ctrl+O hides the output");
}

#[test]
fn with_text_the_editing_keys_belong_to_it_and_without_to_the_panels() {
    let (mut t, root) = term();
    t.tui.cmd("cursor.set", json!({"name": "beta.log"})).unwrap();
    t.typed("ab + -c");
    assert!(line(&t).ends_with("$ ab + -c"), "{:?}", line(&t));
    t.key(N, Key::Home);
    t.key(N, Key::Delete);
    t.key(N, Key::Right);
    t.typed("X");
    t.key(N, Key::End);
    t.key(N, Key::Left);
    t.key(N, Key::Backspace);
    assert!(line(&t).ends_with("$ bX + c"), "{:?}", line(&t));
    t.key(Mods::SHIFT, Key::Delete);
    assert!(t.tui.dialog.is_none() && line(&t).ends_with("$ bX +"), "Delete never reaches a file: {:?}", line(&t));
    t.key(N, Key::Down);
    assert_eq!(cursor(&t), "readme.md", "Up and Down stay with the panel");
    t.key(ALT, Key::Left);
    t.key(N, Key::Escape);
    assert!(line(&t).ends_with('$'));
    assert!(t.tui.tab(0).selection.is_empty());
    t.key(N, Key::Space);
    assert_eq!(t.tui.tab(0).selection.len(), 1, "empty: Space selects");
    t.key(N, Key::Delete);
    assert!(t.tui.dialog.is_some(), "empty: Delete is the panel's");
    t.key(N, Key::Escape);
    assert!(root.path().join("a/readme.md").exists());
    t.key(N, Key::Backspace);
    assert_eq!(place(&t, 0), root.path().display().to_string(), "empty: Backspace goes up");
}

#[test]
fn ctrl_s_searches_as_typing_did() {
    let (mut t, _root) = term();
    assert!(t.shows("Ctrl+S"), "the button says the key");
    t.click("Search");
    t.typed("re");
    assert_eq!(cursor(&t), "readme.md");
    assert!(line(&t).ends_with('$'));
    t.key(N, Key::Escape);
    t.key(Mods::CTRL, Key::Char('s'));
    t.typed("al");
    assert_eq!(cursor(&t), "alpha.txt");
    t.key(N, Key::Enter);
    t.typed("x");
    assert!(line(&t).ends_with("$ x"));
}

#[test]
fn cd_moves_the_panel_and_the_panel_moves_the_shell() {
    let (mut t, root) = term();
    t.typed("cd sub");
    t.key(N, Key::Enter);
    let sub = root.path().join("a/sub").display().to_string();
    until(&mut t, "the panel follows", |t| place(t, 0) == sub && t.shows("inner.txt"));
    until(&mut t, "idle", |t| !t.tui.terminal_focused());
    t.key(N, Key::Backspace);
    t.typed("cat alpha.txt; echo en$((1+1))d");
    t.key(N, Key::Enter);
    until(&mut t, "the shell follows", |t| t.shows("en2d"));
    assert!(!t.shows("No such file"), "{}", t.screen().join("\n"));
    assert_eq!(place(&t, 0), root.path().join("a").display().to_string(), "and the panel stays");
}

#[test]
fn a_running_program_has_the_keys_and_a_second_command_waits_for_the_user() {
    let (mut t, _root) = term();
    t.typed("read -p 'name? ' x; echo hello-$x; sh -c 'echo run$((1+1)); exec sleep 60'");
    t.key(N, Key::Enter);
    until(&mut t, "the question", |t| t.shows("name? ") && t.tui.terminal_focused());
    t.typed("eva");
    t.key(N, Key::Enter);
    until(&mut t, "the answer arrived", |t| t.shows("hello-eva") && t.shows("run2"));
    t.click("beta.log");
    t.typed("echo no");
    t.key(N, Key::Enter);
    assert!(line(&t).ends_with("$ echo no"), "the text stays: {:?}", line(&t));
    assert!(t.tui.status.as_deref().is_some_and(|s| s.contains("runs")), "{:?}", t.tui.status);
}

#[test]
fn the_history_survives_a_restart_but_not_lines_with_a_space_in_front() {
    let (mut t, root) = term();
    for l in ["true one", "true two", "true two"] {
        t.typed(l);
        t.key(N, Key::Enter);
        until(&mut t, "done", |t| !t.tui.terminal_focused() && !t.tui.busy());
    }
    t.tui.frontend_mut().command_line_set(" true secret");
    t.key(N, Key::Enter);
    until(&mut t, "done", |t| !t.tui.terminal_focused() && !t.tui.busy());
    t.tui.before_exit();
    drop(t);
    let mut t = open(&root);
    t.typed("un");
    t.key(ALT, Key::Char('p'));
    assert!(line(&t).ends_with("$ true two"), "{:?}", line(&t));
    t.key(ALT, Key::Char('p'));
    assert!(line(&t).ends_with("$ true one"), "twice the same is once: {:?}", line(&t));
    t.key(ALT, Key::Char('n'));
    t.key(ALT, Key::Char('n'));
    assert!(line(&t).ends_with("$ un"), "back to what was being typed: {:?}", line(&t));
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(root.path().join("state/command-history.json")).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0, "only for the user: {mode:o}");
    assert!(!file(&root, "state/command-history.json").contains("secret"));
}

/// Names go into the line so that the shell sees exactly them, whatever they contain.
#[test]
fn inserted_names_are_quoted_against_everything() {
    use std::os::unix::ffi::OsStrExt;
    let (mut t, root) = term();
    let dir = root.path().join("odd");
    std::fs::create_dir(&dir).unwrap();
    let names: [&[u8]; 8] = [
        b"plain.txt",
        b"two words",
        b"it's",
        b"$(touch pwned)",
        b"-rf",
        b"a\ntouch pwned\n",
        b"caf\xc3\xa9 `x` \"q\" !!",
        if cfg!(target_os = "macos") { b"not bad bytes" } else { b"bad\xff\xfebytes" },
    ];
    for n in names {
        std::fs::write(dir.join(std::ffi::OsStr::from_bytes(n)), n).unwrap();
    }
    t.tui.cmd("nav.goto", json!({"location": {"kind": "local", "path": dir.to_str().unwrap()}})).unwrap();
    t.settle();
    t.key(Mods::CTRL, Key::Char('a'));
    t.typed("cat -- ");
    t.key(ALT, Key::Enter);
    t.typed("> ../all; echo en$((1+1))d");
    t.key(N, Key::Enter);
    until(&mut t, "done", |t| t.shows("en2d"));
    let got = std::fs::read(root.path().join("all")).unwrap();
    assert_eq!(got.len(), names.iter().map(|n| n.len()).sum::<usize>(), "{}", String::from_utf8_lossy(&got));
    assert!(!dir.join("pwned").exists());
    // A directory whose name would be a command.
    let nasty = root.path().join("a/x'; touch pwned; '");
    std::fs::create_dir(&nasty).unwrap();
    t.tui.cmd("nav.goto", json!({"location": {"kind": "local", "path": nasty.to_str().unwrap()}})).unwrap();
    t.settle();
    t.typed("pwd > inside");
    t.key(N, Key::Enter);
    until(&mut t, "cd into it", |_| nasty.join("inside").exists());
    assert!(!nasty.join("pwned").exists() && !root.path().join("a/pwned").exists() && !dir.join("pwned").exists());
}

#[test]
fn pasted_lines_run_nothing_by_themselves() {
    let (mut t, root) = term();
    t.send(Event::Paste("touch one\ntouch two\n".into()));
    assert!(line(&t).ends_with("$ touch one touch two"), "{:?}", line(&t));
    std::thread::sleep(Duration::from_millis(200));
    t.settle();
    assert!(!root.path().join("a/one").exists());
}

#[test]
fn turned_off_or_without_a_shell_typing_searches_as_before() {
    let (mut t, _root) = term();
    t.tui.cmd("settings.set", json!({"key": "commandline.enabled", "value": false})).unwrap();
    t.typed("re");
    assert_eq!(t.tui.quick.as_deref(), Some("re"));
    assert!(!line(&t).contains('$'));
    let r = TempDir::new("tui-cmd-none");
    fixture(r.path());
    let mut t = Term::with(Engine::new(Context::desktop()), r.path(), 100, 30);
    t.tui.terminal_helper = Some(pty_helper(r.path()));
    t.typed("re");
    assert_eq!(t.tui.quick.as_deref(), Some("re"), "no right to start programs, no command line");
}

#[test]
fn an_archive_is_no_place_for_a_command() {
    let (mut t, root) = term();
    t.tui.cmd("cursor.set", json!({"name": "alpha.txt"})).unwrap();
    t.key(ALT, Key::F(5));
    t.key(N, Key::Enter);
    t.key(N, Key::Tab);
    until(&mut t, "the archive", |t| t.tui.tab(1).entries.len() == 1 && root.path().join("b/alpha.txt.zip").exists());
    t.key(N, Key::Down);
    t.key(N, Key::Enter);
    assert!(matches!(t.tui.tab(1).location, Some(filecraft_model::Location::Archive { .. })));
    t.typed("pwd");
    t.key(N, Key::Enter);
    assert!(line(&t).ends_with("pwd") && t.tui.status.is_some(), "{:?} {:?}", line(&t), t.tui.status);
}
