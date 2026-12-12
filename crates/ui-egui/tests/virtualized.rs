//! FC-VIEW-04 in the GUI: large directories are drawn by what is visible, and the cursor stays
//! in view after a jump.

use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, RawInput};
use filecraft_engine::{Context, Engine};
use filecraft_frontend::Action;
use filecraft_testkit::TempDir;
use filecraft_ui_egui::App;

const SCREEN: egui::Vec2 = egui::vec2(1200.0, 800.0);

struct Gui {
    app: App,
    ctx: egui::Context,
    _t: TempDir,
}

impl Gui {
    fn new(files: usize) -> Gui {
        let t = TempDir::new("gui-virtualized");
        for i in 0..files {
            t.file(format!("a/f{i:04}.txt"), b"x");
        }
        t.dir("b");
        let mut app = App::new(Engine::new(Context::desktop().with_config_dir(t.path().join("config"))));
        app.open(&t.path().join("a"), &t.path().join("b"));
        let mut g = Gui { app, ctx: egui::Context::default(), _t: t };
        g.settle();
        g
    }

    /// One frame: the file names drawn inside the screen, and how many were drawn at all.
    fn frame(&mut self, events: Vec<Event>) -> (Vec<String>, usize) {
        let raw = RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)), ..RawInput::default() };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        out.textures_delta.clear();
        let mut all = 0;
        let mut seen = Vec::new();
        for c in &out.shapes {
            if let egui::Shape::Text(t) = &c.shape {
                let text = t.galley.text();
                if text.starts_with('f') && text.len() >= 5 {
                    all += 1;
                    if c.clip_rect.intersect(egui::Rect::from_min_size(t.pos, t.galley.size())).is_positive() {
                        seen.push(text.to_owned());
                    }
                }
            }
        }
        (seen, all)
    }

    /// Settles, then lets scrolling finish.
    fn settle(&mut self) -> (Vec<String>, usize) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.app.pump();
            self.frame(Vec::new());
            let s = self.app.engine().session();
            if s.panels.iter().all(|p| p.tabs.iter().all(|t| t.pending.is_none() && (t.cursor.is_some() || t.entries.is_empty()))) && !self.app.busy()
            {
                break;
            }
            assert!(Instant::now() < deadline, "GUI did not settle");
            std::thread::sleep(Duration::from_millis(2));
        }
        for _ in 0..40 {
            self.frame(Vec::new());
        }
        self.frame(Vec::new())
    }

    fn key(&mut self, key: Key) -> (Vec<String>, usize) {
        self.frame(vec![
            Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
            Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
        ]);
        self.settle()
    }
}

fn jumps(g: &mut Gui, last: &str, what: &str) {
    let (seen, all) = g.key(Key::End);
    assert!(seen.iter().any(|t| t.starts_with(last)), "{what}: End shows the last entry: {seen:?}");
    assert!(all < 300, "{what}: {all} names drawn");
    let (seen, _) = g.key(Key::Home);
    assert!(seen.iter().any(|t| t.starts_with("f0000")), "{what}: Home shows the first: {seen:?}");
}

#[test]
fn full_mode_follows_the_cursor_across_a_large_directory() {
    let mut g = Gui::new(2000);
    jumps(&mut g, "f1999", "Full");
    // Quick search jumps as well.
    g.frame(vec![Event::Text("f15".into())]);
    let (seen, _) = g.settle();
    assert!(seen.iter().any(|t| t.starts_with("f1500")), "{seen:?}");
}

#[test]
fn full_mode_fills_the_panel_when_scrolled_to_the_end() {
    let mut g = Gui::new(2000);
    let (top, _) = g.settle();
    let (bottom, _) = g.key(Key::End);
    assert!(bottom.iter().any(|t| t.starts_with("f1999")), "at the end: {bottom:?}");
    assert!(bottom.len() + 1 >= top.len(), "no blank strip at the end: {} then {}", top.len(), bottom.len());
}

#[test]
fn brief_mode_draws_visible_columns_only_and_follows_the_cursor() {
    let mut g = Gui::new(2000);
    g.app.act(Action::ViewBrief);
    g.settle();
    jumps(&mut g, "f1999", "Brief");
}
