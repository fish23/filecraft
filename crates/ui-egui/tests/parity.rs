//! D-32 P8: GUI ↔ headless parity. The shared keyboard scenarios and every binding of the shared
//! keymap are played twice: as real egui frames through `App::ui`, and headless through
//! `Frontend::handle_input`. Both runs must pass the scenario's check and end in the same
//! snapshot (engine session, dialog and tool state, files on disk). The TUI (FC.06b) joins the
//! same comparison.

use std::path::Path;
use std::time::{Duration, Instant};

use egui::{Event, Modifiers, RawInput};
use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Frontend, KEYMAP, Key, Mods};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::{Shown, Step, decision_key_of, fixture, headless_snapshot, run_headless, scenarios, snapshot};
use filecraft_ui_egui::App;
use serde_json::{Value, json};

/// The shared scenario context (trash, journal, Git through the fake `ssh`).
fn context(root: &Path) -> Context {
    filecraft_tests::scenarios::context(root)
}

/// The egui key a neutral key is reported as.
fn egui_key(k: Key) -> egui::Key {
    use egui::Key as E;
    match k {
        Key::Up => E::ArrowUp,
        Key::Down => E::ArrowDown,
        Key::Left => E::ArrowLeft,
        Key::Right => E::ArrowRight,
        Key::PageUp => E::PageUp,
        Key::PageDown => E::PageDown,
        Key::Home => E::Home,
        Key::End => E::End,
        Key::Enter => E::Enter,
        Key::Escape => E::Escape,
        Key::Backspace => E::Backspace,
        Key::Tab => E::Tab,
        Key::Insert => E::Insert,
        Key::Delete => E::Delete,
        Key::Space => E::Space,
        Key::Plus => E::Plus,
        Key::Minus => E::Minus,
        Key::NumpadMultiply => E::NumpadMultiply,
        Key::F(n) => E::from_name(&format!("F{n}")).expect("F1-F35"),
        Key::Char(c) => E::from_name(&c.to_ascii_uppercase().to_string()).expect("letter or digit"),
    }
}

fn egui_mods(m: Mods) -> Modifiers {
    Modifiers { alt: m.alt, ctrl: m.ctrl, shift: m.shift, mac_cmd: false, command: m.ctrl }
}

struct Gui {
    app: App,
    ctx: egui::Context,
}

impl Gui {
    fn new(root: &Path) -> Gui {
        Gui::with(Engine::new(context(root)), root)
    }

    fn with(engine: Engine, root: &Path) -> Gui {
        let mut app = App::new(engine);
        app.open(&root.join("a"), &root.join("b"));
        let mut g = Gui { app, ctx: egui::Context::default() };
        g.settle();
        g
    }

    fn frame(&mut self, events: Vec<Event>) {
        let raw =
            RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..RawInput::default() };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        let _ = self.ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        out.textures_delta.clear();
    }

    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.app.pump();
            let listing = self.app.engine().session().panels.iter().any(|p| p.tabs.iter().any(|t| t.pending.is_some()));
            if !listing && !self.app.busy() || self.app.pending_decision().is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "GUI did not settle: {:?}", self.app.operations);
            std::thread::sleep(Duration::from_millis(2));
        }
        self.frame(Vec::new());
    }

    fn key(&mut self, m: Mods, k: Key) {
        let modifiers = egui_mods(m);
        let key = egui_key(k);
        self.frame(vec![
            Event::ModifiersChanged(modifiers),
            Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
            Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
            Event::ModifiersChanged(Modifiers::NONE),
        ]);
        self.settle();
    }

    fn play(&mut self, steps: &[Step]) {
        for step in steps {
            match step {
                Step::Key(m, k) => self.key(*m, *k),
                Step::Text(s) => {
                    self.frame(vec![Event::Text((*s).to_owned())]);
                    self.settle();
                }
                Step::Field(s) => {
                    // The dialog's text field takes focus on its first frame; typing goes there,
                    // after the text already in it.
                    self.frame(Vec::new());
                    self.frame(vec![Event::Key {
                        key: egui::Key::End,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }]);
                    self.frame(vec![Event::Text((*s).to_owned())]);
                    self.settle();
                }
                Step::Decide(id) => {
                    if let Some(op) = self.app.pending_decision() {
                        self.key(Mods::NONE, decision_key_of(&op, id));
                    }
                }
            }
        }
    }

    fn snapshot(&mut self, root: &Path) -> Value {
        let session = self.app.cmd("session.inspect", json!({})).unwrap_or_else(|e| json!({"error": e.message}));
        let shown = Shown::of(&self.app);
        snapshot(session, shown, root)
    }
}

/// Plays `steps` in both frontends on twin fixtures; returns both snapshots.
fn twin(setup: fn(&Path), steps: &[Step]) -> (Value, Value, TempDir, TempDir) {
    let tg = TempDir::new("parity-gui");
    let th = TempDir::new("parity-headless");
    for t in [&tg, &th] {
        fixture(t.path());
        setup(t.path());
    }
    let mut g = Gui::new(tg.path());
    g.play(steps);
    let gui = g.snapshot(tg.path());
    let mut fe = Frontend::new(Engine::new(context(th.path())));
    fe.open(&th.path().join("a"), &th.path().join("b"));
    run_headless(&mut fe, steps);
    let headless = headless_snapshot(&mut fe, th.path());
    (gui, headless, tg, th)
}

#[test]
fn shared_scenarios_pass_in_the_gui_and_match_headless() {
    let mut failed = Vec::new();
    for s in scenarios() {
        let (gui, headless, tg, th) = twin(s.setup, &s.steps);
        if let Err(e) = (s.check)(tg.path(), &gui) {
            failed.push(format!("{} (GUI): {e}", s.name));
        }
        if let Err(e) = (s.check)(th.path(), &headless) {
            failed.push(format!("{} (headless): {e}", s.name));
        }
        if gui != headless {
            failed.push(format!("{}: GUI and headless differ\n  GUI:      {gui}\n  headless: {headless}", s.name));
        }
    }
    assert!(failed.is_empty(), "parity failures:\n{}", failed.join("\n"));
}

#[test]
fn every_binding_of_the_shared_keymap_does_the_same_in_the_gui_and_headless() {
    assert!(KEYMAP.len() >= 40, "the GUI reads the shared keymap, which has {} bindings", KEYMAP.len());
    let mut failed = Vec::new();
    for b in KEYMAP {
        // From a file in the middle of the list, so cursor keys, selection and dialogs all act.
        let steps = [Step::Text("be"), Step::Key(Mods::NONE, Key::Escape), Step::Key(b.mods, b.key)];
        let (gui, headless, _, _) = twin(|_| {}, &steps);
        if gui != headless {
            failed.push(format!("{:?} {:?} ({:?})\n  GUI:      {gui}\n  headless: {headless}", b.mods, b.key, b.action));
        }
    }
    assert!(failed.is_empty(), "{} binding(s) differ:\n{}", failed.len(), failed.join("\n"));
}

#[test]
fn the_gui_reports_every_key_of_the_shared_keymap() {
    // The GUI's own translation (neutral → egui) must hit a real key for every binding and for
    // the digits and letters the dialogs use; this test's table is an independent second copy.
    let mut keys: Vec<Key> = KEYMAP.iter().map(|b| b.key).collect();
    keys.extend(('1'..='9').chain(['a']).map(Key::Char));
    for k in keys {
        assert_eq!(filecraft_ui_egui::app::egui_key(k), egui_key(k), "{k:?}");
    }
    assert_eq!(filecraft_ui_egui::app::egui_mods(Mods::CTRL_SHIFT), Modifiers::COMMAND | Modifiers::SHIFT);
}

#[test]
fn the_gui_menu_bar_is_the_shared_menu_table() {
    let t = TempDir::new("parity-menu");
    fixture(t.path());
    let mut g = Gui::new(t.path());
    let raw = RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..RawInput::default() };
    let app = &mut g.app;
    let mut out = g.ctx.run_ui(raw, |ui| app.ui(ui));
    out.textures_delta.clear();
    let texts: Vec<String> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    for (title, _) in filecraft_frontend::MENU {
        assert!(texts.iter().any(|t| t == title), "menu {title} in the menu bar: {texts:?}");
    }
}

#[test]
fn the_gui_asks_before_running_a_program() {
    use std::os::unix::fs::PermissionsExt;
    let t = TempDir::new("gui-exec");
    fixture(t.path());
    let script = t.path().join("a/go.sh");
    std::fs::write(&script, "#!/bin/sh\ntrue\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut g = Gui::with(Engine::new(context(t.path()).with_launch(vec!["/bin/true".into()])), t.path());
    g.play(&[Step::Text("go"), Step::Key(Mods::NONE, Key::Escape), Step::Key(Mods::NONE, Key::Enter)]);
    assert!(matches!(g.app.dialog, Some(filecraft_ui_egui::Dialog::Execute { .. })), "{:?} {:?}", g.app.dialog, g.app.status);
    let raw = RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..RawInput::default() };
    let app = &mut g.app;
    let mut out = g.ctx.run_ui(raw, |ui| app.ui(ui));
    out.textures_delta.clear();
    let texts: Vec<String> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|t| t == "Run program?"), "{texts:?}");
}
