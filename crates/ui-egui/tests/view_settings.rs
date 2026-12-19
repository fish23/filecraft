//! FC.10 step 2e in the GUI, real egui frames: filter and column dialogs, row height, colours.

use std::time::{Duration, Instant};

use egui::{Color32, Event, Key, Modifiers, RawInput};
use filecraft_engine::{Context, Engine};
use filecraft_frontend::Action;
use filecraft_testkit::TempDir;
use filecraft_ui_egui::{App, Dialog};

struct Gui {
    app: App,
    ctx: egui::Context,
    _t: TempDir,
}

impl Gui {
    fn new() -> Gui {
        let t = TempDir::new("gui-view-settings");
        t.file("a/alpha.txt", b"alpha\n");
        t.file("a/pack.zip", b"x");
        t.dir("a/sub");
        t.dir("b");
        let mut app = App::new(Engine::new(Context::desktop().with_config_dir(t.path().join("config"))));
        app.open(&t.path().join("a"), &t.path().join("b"));
        let mut g = Gui { app, ctx: egui::Context::default(), _t: t };
        g.settle();
        g
    }

    /// One frame; the drawn texts with their colour and position.
    fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Color32, egui::Pos2)> {
        let raw =
            RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..RawInput::default() };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => {
                    let color = t.override_text_color.or_else(|| t.galley.job.sections.first().map(|s| s.format.color)).unwrap_or(t.fallback_color);
                    Some((t.galley.text().to_owned(), color, t.pos))
                }
                _ => None,
            })
            .collect()
    }

    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.app.pump();
            let s = self.app.engine().session();
            if s.panels.iter().all(|p| p.tabs.iter().all(|t| t.pending.is_none())) && !self.app.busy() {
                break;
            }
            assert!(Instant::now() < deadline, "GUI did not settle");
            std::thread::sleep(Duration::from_millis(2));
        }
        self.frame(Vec::new());
    }

    fn key(&mut self, modifiers: Modifiers, key: Key) {
        self.frame(vec![
            Event::ModifiersChanged(modifiers),
            Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
            Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
            Event::ModifiersChanged(Modifiers::NONE),
        ]);
        self.settle();
    }

    fn shows(&mut self, text: &str) -> bool {
        self.frame(Vec::new()).iter().any(|(t, ..)| t.contains(text))
    }

    /// Colour and position of the first text equal to `text`.
    fn find(&mut self, text: &str) -> (Color32, egui::Pos2) {
        let frame = self.frame(Vec::new());
        frame
            .iter()
            .find(|(t, ..)| t == text)
            .map(|(_, c, p)| (*c, *p))
            .unwrap_or_else(|| panic!("{text:?} not drawn: {:?}", frame.iter().map(|f| &f.0).collect::<Vec<_>>()))
    }
}

#[test]
fn the_filter_dialog_takes_a_mask_and_the_panel_says_so() {
    let mut g = Gui::new();
    g.key(Modifiers::COMMAND, Key::F);
    assert!(matches!(g.app.dialog, Some(Dialog::Filter { .. })));
    g.settle();
    g.frame(vec![Event::Text("*.zip".into())]);
    g.settle();
    g.key(Modifiers::NONE, Key::Enter);
    assert!(g.shows("Filter: *.zip"));
    assert!(!g.shows("alpha"));
}

#[test]
fn the_column_dialog_is_drawn_and_applies() {
    let mut g = Gui::new();
    g.app.act(Action::Columns);
    g.settle();
    g.settle();
    for text in ["Columns", "Extension", "Permissions"] {
        assert!(g.shows(text), "{text}");
    }
    g.key(Modifiers::NONE, Key::ArrowDown);
    g.key(Modifiers::NONE, Key::Space);
    g.key(Modifiers::NONE, Key::Enter);
    assert!(g.app.dialog.is_none());
    assert_eq!(g.app.columns(0).len(), 4);
}

#[test]
fn taller_rows_move_the_entries_apart() {
    let mut g = Gui::new();
    let gap = |g: &mut Gui| g.find("alpha").1.y - g.find("[sub]").1.y;
    let before = gap(&mut g);
    for _ in 0..3 {
        g.app.act(Action::RowsTaller);
    }
    g.settle();
    assert_eq!(gap(&mut g) - before, 12.0);
}

#[test]
fn rows_are_coloured_by_type_when_switched_on() {
    let mut g = Gui::new();
    // FileCraft's theme: its `warn` differs from the row colour (in NC both are yellow, D-40).
    g.app.set_theme("filecraft");
    g.settle();
    let before = g.find("pack").0;
    g.app.act(Action::Colors);
    g.settle();
    assert_eq!(g.find("pack").0, g.app.palette().warn);
    assert_ne!(before, g.app.palette().warn);
}

/// D-50: the same question as in the terminal; F2 ticks it, Enter without the tick changes nothing.
#[test]
fn a_copy_that_does_not_fit_offers_overwriting_in_place() {
    const HUGE: u64 = 8 << 40; // sparse, larger than any disk the tests run on
    let mut g = Gui::new();
    let root = g._t.path().to_path_buf();
    for d in ["a", "b"] {
        std::fs::File::create(root.join(d).join("0big.bin")).unwrap().set_len(HUGE).unwrap();
    }
    g.app.run("panel.refresh", serde_json::json!({}));
    g.settle();
    g.app.run("file.copy", serde_json::json!({"sources": [{"kind": "local", "path": root.join("a/0big.bin")}], "mode": "foreground"}));
    g.settle();
    assert!(matches!(g.app.dialog, Some(Dialog::FullDisk { agreed: false, .. })), "{:?} {:?}", g.app.dialog, g.app.status);
    let key = |k: Key| vec![Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }];
    g.frame(vec![]);
    let texts = g.frame(vec![]);
    assert!(texts.iter().any(|(t, ..)| t.contains("without guarantees")) && texts.iter().any(|(t, ..)| t.contains(" B needed, ")), "{texts:?}");
    g.frame(key(Key::F2));
    assert!(matches!(g.app.dialog, Some(Dialog::FullDisk { agreed: true, .. })));
    g.frame(key(Key::F2));
    g.frame(key(Key::Enter));
    g.settle();
    assert!(g.app.dialog.is_none() && g.app.pending_decision().is_none());
    assert_eq!(std::fs::metadata(root.join("b/0big.bin")).unwrap().len(), HUGE);
}
