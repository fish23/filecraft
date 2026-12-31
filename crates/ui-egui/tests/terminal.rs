//! T2 of the built-in terminal (D-48) in the window: egui events reach a real shell and its
//! screen is drawn.

use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, vec2};
use filecraft_engine::{Context, Engine};
use filecraft_testkit::{TempDir, pty_helper};
use filecraft_ui_egui::App;
use serde_json::json;

struct Gui {
    app: App,
    ctx: egui::Context,
    time: f64,
    /// What went to the clipboard last.
    copied: String,
    t: TempDir,
}

impl Gui {
    fn new() -> Gui {
        let t = TempDir::new("gui-term");
        t.file("a/alpha.txt", b"alpha\n");
        t.dir("b");
        let ctx = Context::desktop().with_config_dir(t.path().join("config")).with_launch(vec!["true".into()]);
        let mut app = App::new(Engine::new(ctx));
        app.open(&t.path().join("a"), &t.path().join("b"));
        app.terminal_helper = Some(pty_helper(t.path()));
        app.cmd("settings.set", json!({"key": "terminal.shell", "value": ["/bin/bash", "--norc", "--noprofile"]})).unwrap();
        let mut g = Gui { app, ctx: egui::Context::default(), time: 0.0, copied: String::new(), t };
        g.until("the listing", |x| x.iter().any(|(t, _)| t == "alpha"));
        g
    }

    /// One frame: the texts drawn and where.
    fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Pos2)> {
        self.time += 0.02;
        self.app.pump();
        let screen_rect = Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0)));
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(RawInput { events, screen_rect, time: Some(self.time), ..RawInput::default() }, |ui| app.ui(ui));
        out.textures_delta.clear();
        for c in &out.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = c {
                self.copied.clone_from(text);
            }
        }
        out.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos)),
                _ => None,
            })
            .collect()
    }

    fn until(&mut self, what: &str, done: impl Fn(&[(String, Pos2)]) -> bool) -> Vec<(String, Pos2)> {
        let start = Instant::now();
        loop {
            let x = self.frame(Vec::new());
            if done(&x) {
                return x;
            }
            assert!(start.elapsed() < Duration::from_secs(15), "{what}: {:?}", x.iter().map(|(t, _)| t).collect::<Vec<_>>());
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    fn shows(&mut self, text: &str) -> Vec<(String, Pos2)> {
        self.until(text, |x| x.iter().any(|(t, _)| t.contains(text)))
    }

    fn key(&mut self, modifiers: Modifiers, key: Key) {
        let press = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        self.frame(vec![Event::ModifiersChanged(modifiers), press(true), press(false), Event::ModifiersChanged(Modifiers::NONE)]);
    }

    fn line(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.into())]);
        self.key(Modifiers::NONE, Key::Enter);
    }
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "the terminal of macOS itself takes Ctrl+O (discard) from cat")]
fn a_shell_under_the_panels_gets_the_keys_and_is_drawn() {
    let mut g = Gui::new();
    g.key(Modifiers::ALT, Key::T);
    let x = g.shows("bash-");
    assert!(x.iter().any(|(t, _)| t == "alpha"), "the panels stay above");
    g.line("pwd; echo so$((1+1))me; stty size");
    let x = g.shows("so2me");
    let here = g.t.path().join("a").display().to_string();
    assert!(x.iter().any(|(t, _)| t.trim() == here), "{x:?}");
    // One row below the other, in the lower part of the window.
    let y = |s: &str| x.iter().find(|(t, _)| t.trim() == s).map(|(_, p)| p.y).unwrap();
    assert!(y("so2me") > y(&here) && y(&here) > 400.0);

    g.line("sh -c 'echo read$((1+1)); exec cat -v'");
    g.shows("read2");
    g.key(Modifiers::CTRL, Key::OpenBracket);
    g.key(Modifiers::CTRL, Key::O);
    g.key(Modifiers::NONE, Key::ArrowUp);
    g.key(Modifiers::NONE, Key::Tab);
    g.key(Modifiers::NONE, Key::Enter);
    g.shows("^[^O^[[A");
    assert_eq!(g.app.active(), 0, "Tab belonged to the program");
    // egui turns Ctrl+C into Copy; for the terminal it is Ctrl+C.
    g.frame(vec![Event::Copy]);
    g.shows("^C");

    g.key(Modifiers::ALT, Key::T);
    let x = g.frame(Vec::new());
    assert!(!x.iter().any(|(t, _)| t.contains("bash-")), "hidden");
    g.frame(vec![Event::Text("al".into())]);
    assert_eq!(g.app.command_line().map(|l| l.text.to_owned()).as_deref(), Some("al"), "the command line has the keys (T3)");
}

#[test]
fn a_click_moves_the_focus_and_a_full_screen_program_fills_the_window() {
    let mut g = Gui::new();
    g.key(Modifiers::ALT, Key::T);
    g.shows("bash-");
    let click = |g: &mut Gui, pos: Pos2| {
        for pressed in [true, false] {
            g.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE },
            ]);
        }
    };
    let alpha = g.shows("alpha").into_iter().find(|(t, _)| t == "alpha").unwrap().1;
    click(&mut g, alpha + vec2(5.0, 5.0));
    g.frame(vec![Event::Text("a".into())]);
    assert_eq!(g.app.command_line().map(|l| l.text.to_owned()).as_deref(), Some("a"));
    g.key(Modifiers::NONE, Key::Escape);
    let prompt = g.shows("bash-").into_iter().find(|(t, _)| t.contains("bash-")).unwrap().1;
    click(&mut g, prompt + vec2(5.0, 5.0));
    g.line(r"printf '\e[?1049h\e[2J\e[HFU''LL'; sleep 0.5; printf '\e[?1049l'");
    g.until("full", |x| x.iter().any(|(t, _)| t.contains("FULL")) && !x.iter().any(|(t, _)| t == "alpha"));
    g.until("and back", |x| x.iter().any(|(t, _)| t == "alpha"));
}

#[test]
fn closing_the_window_with_a_running_program_asks() {
    let mut g = Gui::new();
    g.key(Modifiers::ALT, Key::T);
    g.shows("bash-");
    g.line("sh -c 'echo read$((1+1)); exec sleep 60'");
    g.shows("read2");
    assert!(!g.app.close_requested());
    g.shows("still running");
    g.key(Modifiers::NONE, Key::Enter);
    assert!(g.app.quit_requested);
}

/// T3: the command line in the window.
#[test]
fn the_command_line_runs_in_the_terminal_and_ctrl_s_searches() {
    let mut g = Gui::new();
    g.frame(vec![Event::Text("echo so$((1+1))me".into())]);
    let x = g.frame(Vec::new());
    assert!(x.iter().any(|(t, _)| t.contains("echo so$((1+1))me")), "{x:?}");
    g.frame(vec![Event::Paste(" x\ny".into())]);
    for _ in 0..4 {
        g.key(Modifiers::NONE, Key::Backspace);
    }
    g.key(Modifiers::NONE, Key::Enter);
    g.shows("so2me");
    g.until("the panels have the keys", |x| x.iter().any(|(t, _)| t == "alpha"));
    let start = Instant::now();
    while g.app.terminal_focused() {
        g.frame(Vec::new());
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(3));
    }
    g.key(Modifiers::COMMAND, Key::S);
    g.frame(vec![Event::Text("al".into())]);
    assert_eq!(g.app.quick.as_deref(), Some("al"));
}

#[test]
fn text_is_marked_copied_and_the_settings_take_effect() {
    let mut g = Gui::new();
    g.key(Modifiers::ALT, Key::T);
    g.shows("bash-");
    g.line("clear; echo mark-$((40+2)) rest");
    let x = g.shows("mark-42 rest");
    let at = x.iter().find(|(t, _)| t.contains("mark-42 rest")).unwrap().1;
    let size = g.app.cmd("settings.get", json!({"key": "terminal.font_size"})).unwrap()["value"].clone();
    assert_eq!(size, 14);
    let button = |pos, pressed, button| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
    let (from, to) = (at + vec2(2.0, 6.0), at + vec2(55.0, 6.0));
    g.frame(vec![Event::PointerMoved(from), button(from, true, PointerButton::Primary)]);
    g.frame(vec![Event::PointerMoved(to)]);
    g.frame(vec![button(to, false, PointerButton::Primary)]);
    assert!(g.app.terminal_has_mark());
    // Ctrl+Shift+C copies, Ctrl+C alone stays the program's.
    g.key(Modifiers { shift: true, ..Modifiers::CTRL }, Key::C);
    let copied = g.copied.clone();
    assert!(copied.starts_with("mark-4"), "{copied:?}");
    assert!(!g.app.terminal_has_mark());

    let rows = |g: &mut Gui, n: u32| {
        g.line(&format!("clear; stty size; echo en$(({n}+1))d"));
        let x = g.shows(&format!("en{}d", n + 1));
        let size = |t: &str| t.trim().split_once(' ').and_then(|(r, c)| Some((r.parse::<u32>().ok()?, c.parse::<u32>().ok()?)));
        let t = x.iter().find_map(|(t, _)| size(t).map(|(rows, _)| rows));
        t.expect("rows")
    };
    let before = rows(&mut g, 1);
    g.app.cmd("settings.set", json!({"key": "terminal.font_size", "value": 28})).unwrap();
    g.frame(Vec::new());
    assert!(rows(&mut g, 2) < before);
}

#[test]
fn the_settings_dialog_is_drawn_with_its_controls() {
    let mut g = Gui::new();
    g.app.act(filecraft_frontend::Action::TerminalSettings);
    g.frame(Vec::new());
    let x = g.frame(Vec::new());
    for text in ["Bell", "visual", "Lines per wheel step", "Font size (window only)"] {
        assert!(x.iter().any(|(t, _)| t == text), "{text}: {x:?}");
    }
    // A click on a choice, Enter saves.
    let at = x.iter().find(|(t, _)| t == "alert").unwrap().1 + vec2(4.0, 4.0);
    for pressed in [true, false] {
        g.frame(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    g.key(Modifiers::NONE, Key::Enter);
    assert!(g.app.dialog.is_none());
    assert_eq!(g.app.cmd("settings.get", json!({"key": "terminal.bell"})).unwrap()["value"], "alert");
}
