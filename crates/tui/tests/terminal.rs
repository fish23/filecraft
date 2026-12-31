//! T2 of the built-in terminal (D-48) in the TUI: a real shell under the panels.

mod common;

use std::time::{Duration, Instant};

use common::{Term, event};
use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Key, Mods};
use filecraft_testkit::{TempDir, pty_helper};
use filecraft_tests::scenarios::fixture;
use filecraft_tui::crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use serde_json::json;

const N: Mods = Mods::NONE;
const ALT: Mods = Mods::ALT;
const ALT_SHIFT: Mods = Mods { ctrl: false, shift: true, alt: true };
const T: Key = Key::Char('t');

fn term() -> (Term, TempDir) {
    let t = TempDir::new("tui-term");
    fixture(t.path());
    let ctx = Context::desktop().with_config_dir(t.path().join("config")).with_launch(vec!["true".into()]);
    let mut term = Term::with(Engine::new(ctx), t.path(), 100, 30);
    term.tui.terminal_helper = Some(pty_helper(t.path()));
    term.tui.cmd("settings.set", json!({"key": "terminal.shell", "value": ["/bin/bash", "--norc", "--noprofile"]})).unwrap();
    (term, t)
}

/// Draws and pumps until `done`.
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

fn open(t: &mut Term) {
    t.key(ALT, T);
    until(t, "the prompt", |t| t.shows("bash-"));
}

fn line(t: &mut Term, text: &str) {
    t.typed(text);
    t.key(N, Key::Enter);
}

/// A program that runs until a signal; waits until it really does.
fn run_cat(t: &mut Term) {
    line(t, "sh -c 'echo read$((1+1)); exec cat -v'");
    until(t, "cat runs", |t| t.shows("read2"));
}

fn panels(t: &Term) -> bool {
    t.shows("alpha.txt")
}

#[test]
fn alt_t_opens_a_shell_in_the_panels_directory_and_hides_it_alive() {
    let (mut t, root) = term();
    open(&mut t);
    assert!(panels(&t), "the panels stay above");
    line(&mut t, "pwd; N=41");
    let here = root.path().join("a").display().to_string();
    until(&mut t, "pwd", |t| t.screen().iter().any(|l| l.trim() == here));
    assert!(t.tui.quick.is_none(), "typing went to the shell");
    t.key(ALT, T);
    assert!(!t.shows("bash-") && panels(&t));
    t.typed("be");
    assert!(t.shows("$ be"), "and now to the command line (T3)");
    t.key(N, Key::Escape);
    t.key(ALT, T);
    line(&mut t, "echo is$((N+1))");
    until(&mut t, "the same shell", |t| t.shows("is42"));
}

#[test]
fn ctrl_o_toggles_at_the_prompt_and_goes_to_a_running_program() {
    let (mut t, _root) = term();
    t.key(Mods::CTRL, Key::Char('o'));
    until(&mut t, "the prompt", |t| t.shows("bash-"));
    t.key(Mods::CTRL, Key::Char('o'));
    assert!(!t.shows("bash-"));
    t.key(Mods::CTRL, Key::Char('o'));
    run_cat(&mut t);
    t.key(Mods::CTRL, Key::Char('o'));
    t.key(N, Key::F(5));
    t.key(Mods::ALT, Key::Char('x'));
    t.key(N, Key::Enter);
    until(&mut t, "the program got the keys", |t| t.shows("^O^[[15~^[x"));
    assert!(t.tui.dialog.is_none(), "F5 copied nothing");
    t.key(ALT, T);
    assert!(!t.shows("read2"), "Alt+T works always");
    t.key(ALT, T);
    t.key(Mods::CTRL, Key::Char('c'));
    until(&mut t, "Ctrl+C", |t| t.shows("^C"));
}

#[test]
fn full_screen_programs_take_the_window_and_give_it_back() {
    let (mut t, _root) = term();
    open(&mut t);
    line(&mut t, r"printf '\e[?1049h\e[2J\e[HFU''LL'; sleep 0.6; printf '\e[?1049l'");
    until(&mut t, "full", |t| t.shows("FULL") && !panels(t));
    until(&mut t, "back", |t| !t.shows("FULL") && panels(t));
}

#[test]
fn the_height_changes_is_kept_and_alt_z_fills_the_window() {
    let (mut t, _root) = term();
    open(&mut t);
    let rows = |t: &Term| t.screen().iter().position(|l| l.contains("Terminal")).expect("the terminal's line");
    let before = rows(&t);
    t.key(ALT_SHIFT, Key::Up);
    assert!(rows(&t) < before);
    assert_eq!(t.tui.cmd("settings.get", json!({"key": "terminal.height"})).unwrap()["value"], 40);
    t.key(ALT_SHIFT, Key::Down);
    assert_eq!(rows(&t), before);
    t.key(ALT, Key::Char('z'));
    assert!(!panels(&t));
    line(&mut t, "stty size");
    until(&mut t, "the program knows", |t| t.screen().iter().any(|l| l.trim().ends_with(" 100") && l.trim().starts_with('2')));
    t.key(ALT, Key::Char('z'));
    assert!(panels(&t));
}

#[test]
fn exit_closes_it_and_the_next_time_starts_a_new_shell() {
    let (mut t, _root) = term();
    open(&mut t);
    line(&mut t, "N=1; exit");
    until(&mut t, "closed", |t| !t.shows("bash-"));
    assert!(t.tui.status.as_deref().is_some_and(|s| s.contains("ended")), "{:?}", t.tui.status);
    t.key(N, Key::Down);
    open(&mut t);
    line(&mut t, "echo new${N}shell");
    until(&mut t, "a new shell", |t| t.shows("newshell"));
}

#[test]
fn quitting_with_a_running_program_asks() {
    let (mut t, _root) = term();
    open(&mut t);
    t.key(ALT, T);
    t.key(N, Key::F(10));
    assert!(t.tui.quit_requested, "an idle shell is no reason to ask");
    t.tui.quit_requested = false;
    t.key(ALT, T);
    run_cat(&mut t);
    t.key(ALT, T);
    t.key(N, Key::F(10));
    assert!(!t.tui.quit_requested && t.shows("still running"), "{}", t.screen().join("\n"));
    t.key(N, Key::Escape);
    assert!(!t.tui.quit_requested);
    t.key(N, Key::F(10));
    t.key(N, Key::Enter);
    assert!(t.tui.quit_requested);
}

#[test]
fn the_mouse_changes_the_focus_and_the_wheel_shows_the_history() {
    let (mut t, _root) = term();
    open(&mut t);
    line(&mut t, "seq 1 200; echo end$((1+1))");
    until(&mut t, "seq", |t| t.shows("end2"));
    let (x, y) = t.find("end2").unwrap();
    for _ in 0..20 {
        t.mouse(MouseEventKind::ScrollUp, x, y);
    }
    assert!(!t.shows("end2") && t.shows("history"), "{}", t.screen().join("\n"));
    t.typed("x");
    until(&mut t, "typing goes back to the end", |t| t.shows("end2"));
    t.key(N, Key::Backspace);
    t.click("beta.log");
    t.key(N, Key::Down);
    assert_eq!(t.tui.tab(0).cursor.as_ref().unwrap().display_lossy(), "readme.md", "the panels have the keys");
    t.mouse(MouseEventKind::Down(MouseButton::Left), x, y);
    line(&mut t, "echo ba$((1+1))ck");
    until(&mut t, "the shell has the keys", |t| t.shows("ba2ck"));
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "the bash of macOS (3.2) knows no bracketed paste")]
fn colours_the_cursor_and_pasted_lines() {
    let (mut t, _root) = term();
    open(&mut t);
    line(&mut t, r"printf '\e[38;2;10;20;30mRGB\e[31mred\e[0m\n'");
    until(&mut t, "colours", |t| t.screen().iter().any(|l| l.starts_with("RGBred")));
    let y = t.screen().iter().position(|l| l.starts_with("RGBred")).unwrap() as u16;
    use ratatui::style::Color;
    let buf = t.term.backend().buffer();
    assert_eq!(buf[(0, y)].fg, Color::Rgb(10, 20, 30));
    // A numbered colour keeps its hue but stays readable on the theme's blue.
    let Color::Rgb(r, g, b) = buf[(3, y)].fg else { panic!("{:?}", buf[(3, y)].fg) };
    assert!(r > g && r > b, "red: {r} {g} {b}");
    let rgb = filecraft_engine::theme::Rgb;
    let Color::Rgb(br, bg, bb) = buf[(3, y)].bg else { panic!("{:?}", buf[(3, y)].bg) };
    assert!(filecraft_engine::theme::contrast(rgb(r, g, b), rgb(br, bg, bb)) >= 3.9);
    // Pasted lines wait for Enter (bash asks for bracketed paste).
    t.send(Event::Paste("echo one$((1+1))\necho two$((1+1))".into()));
    until(&mut t, "pasted", |t| t.shows("echo two$((1+1))"));
    std::thread::sleep(Duration::from_millis(150));
    until(&mut t, "nothing ran", |t| !t.shows("one2"));
    t.send(event(N, Key::Enter));
    until(&mut t, "Enter runs both", |t| t.shows("one2") && t.shows("two2"));
}

#[test]
fn without_the_right_to_start_programs_there_is_no_terminal() {
    let t = TempDir::new("tui-term-no");
    fixture(t.path());
    let mut term = Term::with(Engine::new(Context::desktop()), t.path(), 100, 30);
    term.tui.terminal_helper = Some(pty_helper(t.path()));
    term.key(ALT, T);
    assert!(term.tui.status.is_some() && panels(&term), "{:?}", term.tui.status);
    term.typed("be");
    assert_eq!(term.tui.quick.as_deref(), Some("be"), "the panels keep the keys");
}

/// Found here: the directory watcher's pipe leaked into every program started; a shell holding
/// it kept FileCraft from ending.
#[test]
fn the_shell_inherits_nothing_but_its_terminal() {
    let (mut t, root) = term();
    open(&mut t);
    line(&mut t, "ls -l /proc/$$/fd > fds; echo re$((1+1))ady");
    until(&mut t, "the list", |t| t.shows("re2ady"));
    let list = std::fs::read_to_string(root.path().join("a/fds")).unwrap();
    let leaked: Vec<&str> = list.lines().filter(|l| l.contains("->") && !l.contains("/dev/pts/") && !l.ends_with("/a/fds")).collect();
    assert!(leaked.is_empty(), "{list}");
}

// --- T4 -------------------------------------------------------------------------------------

fn set(t: &mut Term, key: &str, value: serde_json::Value) {
    t.tui.cmd("settings.set", json!({"key": key, "value": value})).unwrap();
}

/// What the TUI writes to the terminal it runs in, besides the screen.
fn outer(t: &mut Term) -> String {
    let mut out = Vec::new();
    t.tui.to_terminal(&mut out).unwrap();
    String::from_utf8(out).unwrap().replace('\x1b', "^").replace('\x07', "!")
}

#[test]
fn marked_text_is_copied_also_from_the_history() {
    let (mut t, _root) = term();
    open(&mut t);
    line(&mut t, "clear; for i in $(seq 100 160); do echo \"line $i  /usr/share/doc\"; done");
    until(&mut t, "the end", |t| t.shows("line 160"));
    let (x, y) = t.find("line 160").unwrap();
    outer(&mut t);
    // A double click takes a whole path.
    for _ in 0..2 {
        t.mouse(MouseEventKind::Down(MouseButton::Left), x + 14, y);
        t.mouse(MouseEventKind::Up(MouseButton::Left), x + 14, y);
    }
    assert_eq!(outer(&mut t), "", "marking alone copies nothing");
    t.mouse(MouseEventKind::Down(MouseButton::Right), x, y);
    assert!(outer(&mut t).contains("^]52;c;L3Vzci9zaGFyZS9kb2M=!"), "/usr/share/doc");
    // Dragging up over lines that are then scrolled away; copied at once when wanted.
    set(&mut t, "terminal.copy_on_select", json!(true));
    let (x, y) = t.find("line 155").unwrap();
    t.mouse(MouseEventKind::Down(MouseButton::Left), x + 7, y);
    for _ in 0..2 {
        t.mouse(MouseEventKind::ScrollUp, x, y);
    }
    let (x, y) = t.find("line 154").expect("an older line");
    t.mouse(MouseEventKind::Drag(MouseButton::Left), x + 5, y);
    t.mouse(MouseEventKind::Up(MouseButton::Left), x + 5, y);
    // "154  /usr/share/doc\nline 155"
    assert!(outer(&mut t).contains("^]52;c;MTU0ICAvdXNyL3NoYXJlL2RvYwpsaW5lIDE1NQ==!"));
}

#[test]
fn a_program_that_asked_gets_the_mouse_and_shift_still_marks() {
    let (mut t, _root) = term();
    open(&mut t);
    line(&mut t, "clear; printf '\\e[?1002h\\e[?1006h'; sh -c 'echo read$((1+1)); exec cat -v'");
    until(&mut t, "cat runs", |t| t.shows("read2"));
    let (x, y) = t.find("read2").unwrap();
    t.mouse(MouseEventKind::Down(MouseButton::Left), x + 2, y);
    t.mouse(MouseEventKind::Drag(MouseButton::Left), x + 3, y);
    t.mouse(MouseEventKind::Up(MouseButton::Left), x + 3, y);
    t.mouse(MouseEventKind::ScrollDown, x, y);
    t.key(N, Key::Enter);
    until(&mut t, "the reports", |t| t.shows("^[[<0;3;1M^[[<32;4;1M^[[<0;4;1m^[[<65;1;1M"));
    for (kind, x) in [(MouseEventKind::Down(MouseButton::Left), x), (MouseEventKind::Drag(MouseButton::Left), x + 4)] {
        t.send(Event::Mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::SHIFT }));
    }
    t.tui.terminal_copy();
    assert_eq!(t.tui.take_clipboard().as_deref(), Some("read2"));
}

#[test]
fn full_screen_programs_without_the_mouse_scroll_by_arrows() {
    let (mut t, _root) = term();
    open(&mut t);
    set(&mut t, "terminal.scroll_step", json!(2));
    line(&mut t, "sh -c 'printf \"\\033[?1049h\"; echo read$((1+1)); exec cat -v'");
    until(&mut t, "cat runs", |t| t.shows("read2"));
    let (x, y) = t.find("read2").unwrap();
    t.mouse(MouseEventKind::ScrollUp, x, y);
    t.key(N, Key::Enter);
    until(&mut t, "two arrows", |t| t.shows("^[[A^[[A") && !t.shows("^[[A^[[A^[[A"));
}

#[test]
fn the_bell_the_cursor_and_scrolling_follow_the_settings() {
    let (mut t, _root) = term();
    open(&mut t);
    assert_eq!(outer(&mut t), "^[2 q", "a steady block");
    let ring = |t: &mut Term| {
        line(t, "printf '\\a'; echo rang$((1+1)); clear");
        until(t, "the prompt", |t| t.shows("bash-"));
        std::thread::sleep(Duration::from_millis(50));
        t.settle();
    };
    ring(&mut t);
    assert_eq!(outer(&mut t), "", "visual: nothing leaves the window");
    set(&mut t, "terminal.bell", json!("alert"));
    set(&mut t, "terminal.cursor", json!("bar"));
    let start = Instant::now();
    line(&mut t, "printf '\\a'");
    let mut all = String::new();
    while !all.contains('!') {
        t.tui.pump();
        all += &outer(&mut t);
        assert!(start.elapsed() < Duration::from_secs(10), "{all:?}");
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(all.contains("^[6 q"), "{all:?}");
    set(&mut t, "terminal.bell", json!("off"));
    ring(&mut t);
    assert!(!t.tui.terminal_bell() && !t.tui.take_bell_alert());

    // Typing while scrolled back, and output while scrolled back.
    let back = |t: &Term| t.shows("lines back");
    line(&mut t, "seq 1 99");
    until(&mut t, "the numbers, not the command", |t| t.screen().iter().any(|l| l.trim() == "99"));
    set(&mut t, "terminal.scroll_on_key", json!(false));
    t.key(Mods::SHIFT, Key::PageUp);
    t.typed(" ");
    assert!(back(&t), "the view stays: {:#?}", t.screen());
    set(&mut t, "terminal.scroll_on_key", json!(true));
    t.typed(" ");
    assert!(!back(&t));
    line(&mut t, "sleep 0.3; echo so$((1+1))me");
    t.key(Mods::SHIFT, Key::PageUp);
    assert!(back(&t));
    set(&mut t, "terminal.scroll_on_output", json!(true));
    until(&mut t, "followed", |t| t.shows("so2me") && !back(t));
}

#[test]
fn the_settings_dialog_changes_checks_and_cancels() {
    let (mut t, _root) = term();
    let get = |t: &mut Term, k: &str| t.tui.cmd("settings.get", json!({"key": k})).unwrap()["value"].clone();
    t.tui.act(filecraft_frontend::Action::TerminalSettings);
    t.draw();
    assert!(t.shows("Terminal") && t.shows("/bin/bash --norc --noprofile_") && t.shows("Lines per wheel step"), "{:#?}", t.screen());
    t.typed(" -i");
    t.key(N, Key::Down);
    t.key(N, Key::Right);
    for _ in 0..3 {
        t.key(N, Key::Down);
    }
    t.key(N, Key::Backspace);
    t.typed("99");
    t.key(N, Key::Enter);
    assert!(t.shows("a number from 1 to 20"), "nothing is saved yet: {:#?}", t.screen());
    assert_eq!(get(&mut t, "terminal.bell"), "visual");
    t.key(N, Key::Backspace);
    t.key(N, Key::Enter);
    assert!(t.tui.dialog.is_none());
    assert_eq!(get(&mut t, "terminal.shell"), json!(["/bin/bash", "--norc", "--noprofile", "-i"]));
    assert_eq!(get(&mut t, "terminal.bell"), "alert");
    assert_eq!(get(&mut t, "terminal.scroll_step"), 9);
    t.tui.act(filecraft_frontend::Action::TerminalSettings);
    t.key(N, Key::Down);
    t.key(N, Key::Space);
    t.key(N, Key::Escape);
    assert_eq!(get(&mut t, "terminal.bell"), "alert", "Esc changes nothing");
}

#[test]
fn the_association_editor_has_five_groups() {
    let (mut t, _root) = term();
    t.tui.act(filecraft_frontend::Action::Associations);
    t.draw();
    for group in ["Documents", "Source code", "Images", "Audio", "Video"] {
        assert!(t.shows(group));
    }
    t.key(N, Key::Down);
    t.typed("vim -p \"%f\"");
    t.key(N, Key::Enter);
    assert_eq!(t.tui.cmd("settings.get", json!({"key": "open.source"})).unwrap()["value"], json!(["vim", "-p", "%f"]));
    assert_eq!(t.tui.cmd("settings.get", json!({"key": "open.images"})).unwrap()["value"], json!([]));
}
