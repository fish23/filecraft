//! FC-PNL-02/04 in the window: the line between the panels, one panel in the whole window, and
//! the key reference; measured on what is really drawn (the positions of the "Name" headers).

use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, pos2, vec2};
use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use filecraft_ui_egui::App;
use serde_json::json;

const WIDTH: f32 = 1200.0;
const ALT: Modifiers = Modifiers::ALT;

struct Gui {
    app: App,
    ctx: egui::Context,
    time: f64,
}

impl Gui {
    fn open(t: &TempDir) -> Gui {
        let ctx = Context::desktop().with_config_dir(t.path().join("config")).with_state_dir(t.path().join("state"));
        let mut app = App::new(Engine::new(ctx));
        app.open(&t.path().join("a"), &t.path().join("b"));
        let mut g = Gui { app, ctx: egui::Context::default(), time: 0.0 };
        let start = Instant::now();
        while g.app.engine().session().panels.iter().any(|p| p.tabs.iter().any(|t| t.pending.is_some())) {
            g.app.pump();
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(2));
        }
        g.texts();
        g
    }

    /// One frame: every text drawn with its position.
    fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Pos2)> {
        self.time += 0.05;
        let screen_rect = Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, 800.0)));
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(RawInput { events, screen_rect, time: Some(self.time), ..RawInput::default() }, |ui| app.ui(ui));
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos)),
                _ => None,
            })
            .collect()
    }

    fn texts(&mut self) -> Vec<(String, Pos2)> {
        self.frame(Vec::new());
        self.frame(Vec::new())
    }

    fn key(&mut self, modifiers: Modifiers, key: Key) {
        self.frame(vec![
            Event::ModifiersChanged(modifiers),
            Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
            Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
            Event::ModifiersChanged(Modifiers::NONE),
        ]);
    }

    fn button(&mut self, pos: Pos2, pressed: bool) {
        self.frame(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }

    /// The x of each panel's "Name" column header.
    fn names(&mut self) -> Vec<f32> {
        let mut x: Vec<f32> = self.texts().into_iter().filter(|(t, _)| t.starts_with("Name")).map(|(_, p)| p.x).collect();
        x.sort_by(f32::total_cmp);
        x
    }

    fn saved(&mut self) -> serde_json::Value {
        self.app.cmd("settings.get", json!({"key": "panels.split"})).map(|v| v["value"].clone()).unwrap_or_default()
    }
}

fn gui() -> (Gui, TempDir) {
    let t = TempDir::new("gui-split");
    t.file("a/alpha.txt", b"alpha\n");
    t.dir("b");
    (Gui::open(&t), t)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 8.0
}

#[test]
fn dragging_the_line_moves_it_and_a_double_click_makes_the_panels_equal() {
    let (mut g, t) = gui();
    let before = g.names();
    assert_eq!(before.len(), 2);
    let mid = pos2(WIDTH / 2.0, 400.0);
    g.button(mid, true);
    for dx in [40.0, 80.0, 120.0] {
        g.frame(vec![Event::PointerMoved(mid + vec2(dx, 0.0))]);
    }
    g.button(mid + vec2(120.0, 0.0), false);
    let after = g.names();
    assert!(near(after[0], before[0]) && near(after[1], before[1] + 120.0), "{before:?} -> {after:?}");
    let saved = g.saved().as_u64().expect("the ratio is saved");
    assert!((590..=615).contains(&saved), "{saved}");
    assert!(near(Gui::open(&t).names()[1], after[1]), "and survives a restart");

    let line = mid + vec2(120.0, 0.0);
    for pressed in [true, false, true, false] {
        g.button(line, pressed);
    }
    assert!(near(g.names()[1], before[1]), "a double click makes them equal");
    assert_eq!(g.saved(), 500);
}

#[test]
fn keys_move_the_line_and_one_panel_fills_the_window() {
    let (mut g, _t) = gui();
    let before = g.names();
    g.key(ALT | Modifiers::SHIFT, Key::ArrowRight);
    let wider = g.names();
    assert!((wider[1] - before[1] - 0.05 * WIDTH).abs() < 8.0, "{before:?} -> {wider:?}");
    for _ in 0..30 {
        g.key(ALT | Modifiers::SHIFT, Key::ArrowRight);
    }
    let edge = g.names();
    assert_eq!(edge.len(), 2);
    assert!(edge[1] < WIDTH - 200.0, "the narrow panel stays usable: {edge:?}");
    g.key(ALT, Key::E);
    assert!(near(g.names()[1], before[1]));

    g.key(ALT, Key::Z);
    assert_eq!(g.names().len(), 1);
    assert!(g.texts().iter().any(|(t, _)| t.contains("alpha")));
    g.key(Modifiers::NONE, Key::Tab);
    assert_eq!(g.names().len(), 1);
    assert!(!g.texts().iter().any(|(t, _)| t.contains("alpha")), "Tab shows the other panel");
    g.key(ALT, Key::Z);
    assert_eq!(g.names().len(), 2);
}

#[test]
fn the_key_reference_has_sections_and_finds() {
    let (mut g, _t) = gui();
    g.key(Modifiers::NONE, Key::F1);
    let has = |g: &mut Gui, s: &str| g.texts().iter().any(|(t, _)| t == s);
    assert!(has(&mut g, "Panels") && has(&mut g, "Ctrl+U") && has(&mut g, "Alt+I"));
    g.frame(vec![Event::Text("swap".into())]);
    assert!(has(&mut g, "Ctrl+U") && !has(&mut g, "Alt+I"), "typing finds");
    g.key(Modifiers::NONE, Key::Escape);
    assert!(!g.app.show_keys);
}

/// Seen on a real X server: Alt pressed and released within one frame. The letter's text must
/// not start the quick search in place of the shortcut.
#[test]
fn a_quick_alt_shortcut_is_not_typed_text() {
    let (mut g, _t) = gui();
    let press = |pressed| Event::Key { key: Key::Z, physical_key: None, pressed, repeat: false, modifiers: ALT };
    g.frame(vec![Event::ModifiersChanged(ALT), press(true), Event::Text("z".into()), press(false), Event::ModifiersChanged(Modifiers::NONE)]);
    assert_eq!(g.app.quick, None);
    assert_eq!(g.names().len(), 1, "Alt+Z did its work");
    // Plain typing still searches.
    let plain = |pressed| Event::Key { key: Key::A, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    g.frame(vec![plain(true), Event::Text("a".into()), plain(false)]);
    assert_eq!(g.app.quick.as_deref(), Some("a"));
}
