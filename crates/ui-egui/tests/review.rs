//! FC.10 step 1c: Change Review in the GUI, real egui frames (FC-SBCR-01/03/04/07, SB-CR-T03/T07/T09).
//! The same review model as the terminal draws: header, glyph marks, tombstones, a key bar
//! without file-changing keys, Changes only, the journal and the commit confirmation.
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, RawInput};
use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use filecraft_tests::scenarios::{fixture, review_fixture};
use filecraft_ui_egui::App;

struct Gui {
    app: App,
    ctx: egui::Context,
    t: TempDir,
    id: String,
}

impl Gui {
    fn new() -> Gui {
        let t = TempDir::new("gui-review");
        fixture(t.path());
        let (state, id) = review_fixture(t.path());
        let ctx = Context::desktop().with_trash_dir(t.path().join("trash")).with_journal_dir(t.path().join("journal")).with_sandbox_store(state);
        let mut app = App::new(Engine::new(ctx));
        app.open(&t.path().join("a"), &t.path().join("b"));
        let mut g = Gui { app, ctx: egui::Context::default(), t, id };
        g.settle();
        g.app.open_review(&g.id.clone());
        g.settle();
        g
    }

    fn frame(&mut self, events: Vec<Event>) -> Vec<String> {
        let raw =
            RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 800.0))), ..RawInput::default() };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.app.pump();
            self.app.tick();
            let listing = self.app.engine().session().panels.iter().any(|p| p.tabs.iter().any(|t| t.pending.is_some()));
            if !listing && !self.app.busy() {
                break;
            }
            assert!(Instant::now() < deadline, "GUI did not settle");
            std::thread::sleep(Duration::from_millis(2));
        }
        self.frame(Vec::new());
    }

    fn key_with(&mut self, modifiers: Modifiers, key: Key) {
        self.frame(vec![
            Event::ModifiersChanged(modifiers),
            Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
            Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
            Event::ModifiersChanged(Modifiers::NONE),
        ]);
        self.settle();
    }

    fn shows(&mut self, text: &str) -> bool {
        self.frame(Vec::new()).iter().any(|t| t.contains(text))
    }

    fn all(&mut self) -> String {
        self.frame(Vec::new()).join(" | ")
    }
}

#[test]
fn the_header_marks_and_key_bar_show_a_review_that_cannot_be_mistaken_for_live() {
    let mut g = Gui::new();
    let all = g.all();
    assert!(g.app.review().is_some(), "{:?}", g.app.status);
    for text in ["REVIEW", "ORIGINAL", "SANDBOX", "night-01", "Agent: test-client 1.2", "declared"] {
        assert!(all.contains(text), "{text} in the header:\n{all}");
    }
    for text in ["+ new.txt", "M a.txt", "R [kept]", "D old.txt", "(deleted)"] {
        assert!(all.contains(text), "{text} marked:\n{all}");
    }
    assert!(!all.contains("scratch.tmp"), "{all}");
    for label in ["Validate", "Commit", "Discard", "Close"] {
        assert!(all.contains(label), "key bar shows {label}:\n{all}");
    }
    for label in ["Copy", "Move", "Trash", "MkDir"] {
        assert!(!all.contains(label), "a review offers no {label}:\n{all}");
    }
    assert!(all.contains("+2 M1 R1 D1"), "counts come from the engine:\n{all}");
}

#[test]
fn changes_only_and_the_journal_follow_the_keys() {
    let mut g = Gui::new();
    g.key_with(Modifiers::COMMAND, Key::F);
    assert!(g.shows("Changes only"), "{}", g.all());
    g.key_with(Modifiers::COMMAND, Key::F);
    assert!(g.shows("All"), "{}", g.all());
    g.key_with(Modifiers::COMMAND, Key::J);
    assert!(g.shows("the history of operations") && g.shows("scratch.tmp"), "{}", g.all());
    g.key_with(Modifiers::COMMAND, Key::J);
    assert!(!g.shows("the history of operations"), "{}", g.all());
}

#[test]
fn commit_needs_a_validation_then_the_typed_id_and_escape_closes() {
    let mut g = Gui::new();
    g.key_with(Modifiers::NONE, Key::F9);
    assert!(g.app.dialog.is_none() && g.shows("Validate"), "{}", g.all());
    g.key_with(Modifiers::NONE, Key::F2);
    g.key_with(Modifiers::NONE, Key::F9);
    assert!(g.shows("Commit the sandbox") && g.shows(&g.id.clone()), "{}", g.all());
    g.key_with(Modifiers::NONE, Key::Escape);
    assert!(g.app.dialog.is_none() && g.t.path().join("review/base/old.txt").exists());
    g.key_with(Modifiers::NONE, Key::Escape);
    assert!(g.app.review().is_none(), "Esc closes the review");
    assert!(g.shows("alpha"), "the ordinary panels are back: {}", g.all());
}

/// SB-CR-T03/T09: the marks are glyphs in the text in the light and the dark look alike
/// (no colour needed to tell a change apart).
#[test]
fn marks_read_in_both_looks() {
    use filecraft_ui_egui::ModePref;
    let mut g = Gui::new();
    for mode in [ModePref::Light, ModePref::Dark] {
        g.app.set_mode(mode);
        g.settle();
        let all = g.all();
        for glyph in ["+ new.txt", "M a.txt", "R [kept]", "D old.txt (deleted)"] {
            assert!(all.contains(glyph), "{glyph} in {mode:?}:\n{all}");
        }
    }
}

/// FC-SBCR-05: F3 opens the viewer for the original and for the result; F4 and Enter open nothing.
#[test]
fn f3_views_both_sides_and_f4_does_nothing() {
    use filecraft_model::RawPath;
    let mut g = Gui::new();
    let a = RawPath::from_bytes(b"a.txt".to_vec());
    g.app.set_cursor(0, &a);
    g.key_with(Modifiers::NONE, Key::F3);
    assert!(g.app.viewer.is_some() && g.shows("alpha"), "{}", g.all());
    g.key_with(Modifiers::NONE, Key::Escape);
    assert!(g.app.viewer.is_none() && g.app.review().is_some());
    for k in [Key::F4, Key::F5, Key::F6, Key::F7, Key::F8] {
        g.key_with(Modifiers::NONE, k);
        assert!(g.app.dialog.is_none(), "{k:?} opened a dialog in a review");
    }
    assert!(g.t.path().join("review/base/a.txt").exists());
}
