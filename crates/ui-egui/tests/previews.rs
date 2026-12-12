//! FC.10 step 3 in the GUI, real egui frames: the thumbnail grid is virtualized, pictures are
//! textures, Quick View draws in the other panel.

use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, RawInput, TextureId};
use filecraft_engine::{Context, Engine};
use filecraft_frontend::Action;
use filecraft_testkit::TempDir;
use filecraft_ui_egui::App;

const PNG: &[u8] = include_bytes!("../../thumbs/tests/data/rgb.png");

struct Gui {
    app: App,
    ctx: egui::Context,
    t: TempDir,
}

/// What one frame drew: texts, and where pictures (textured meshes) are.
struct Drawn {
    texts: Vec<String>,
    pictures: Vec<egui::Rect>,
}

impl Gui {
    fn new(files: &[(&str, &[u8])]) -> Gui {
        let t = TempDir::new("gui-previews");
        for (rel, body) in files {
            t.file(rel, body);
        }
        t.dir("b");
        let mut app = App::new(Engine::new(Context::desktop().with_config_dir(t.path().join("config"))));
        app.open(&t.path().join("a"), &t.path().join("b"));
        let mut g = Gui { app, ctx: egui::Context::default(), t };
        g.settle();
        g
    }

    fn frame(&mut self, events: Vec<Event>) -> Drawn {
        let raw =
            RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..RawInput::default() };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        out.textures_delta.clear();
        let mut drawn = Drawn { texts: Vec::new(), pictures: Vec::new() };
        for c in &out.shapes {
            match &c.shape {
                egui::Shape::Text(t) => drawn.texts.push(t.galley.text().to_owned()),
                egui::Shape::Mesh(m) if m.texture_id != TextureId::default() => drawn.pictures.push(m.calc_bounds()),
                _ => {}
            }
        }
        drawn
    }

    fn settle(&mut self) -> Drawn {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.frame(Vec::new());
            self.app.pump();
            let s = self.app.engine().session();
            if s.panels.iter().all(|p| p.tabs.iter().all(|t| t.pending.is_none())) && !self.app.busy() {
                break;
            }
            assert!(Instant::now() < deadline, "GUI did not settle");
            std::thread::sleep(Duration::from_millis(2));
        }
        self.frame(Vec::new())
    }

    fn key(&mut self, modifiers: Modifiers, key: Key) -> Drawn {
        self.frame(vec![
            Event::ModifiersChanged(modifiers),
            Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
            Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
            Event::ModifiersChanged(Modifiers::NONE),
        ]);
        // A jump scrolls at the end of its frame; the rows there are drawn in the next ones.
        for _ in 0..3 {
            self.frame(Vec::new());
        }
        self.settle()
    }

    fn cursor(&self) -> String {
        self.app.cursor_entry().map(|e| e.name.display_lossy()).unwrap_or_default()
    }
}

#[test]
fn the_thumbnails_mode_draws_pictures_in_a_grid() {
    let mut g = Gui::new(&[("a/one.png", PNG), ("a/two.png", PNG), ("a/notes.txt", b"x")]);
    g.app.act(Action::ViewThumbnails);
    let d = g.settle();
    assert_eq!(d.pictures.len(), 2, "one texture per picture");
    for r in &d.pictures {
        assert!(r.max.x <= 600.0, "in the left panel: {r:?}");
        assert!((r.width() / r.height() - 161.0 / 119.0).abs() < 0.05, "shape kept: {r:?}");
        assert!((r.width() - 128.0).abs() < 1.5, "the thumbnail size setting: {r:?}");
    }
    assert!((d.pictures[0].min.y - d.pictures[1].min.y).abs() < 1.0, "side by side");
    for name in ["one.png", "two.png", "notes.txt"] {
        assert!(d.texts.iter().any(|t| t == name), "{name}: {:?}", d.texts);
    }
    let columns = g.app.grid_columns[0];
    assert!(columns >= 3, "{columns}");
    g.key(Modifiers::NONE, Key::Home);
    g.key(Modifiers::NONE, Key::ArrowRight);
    assert_eq!(g.cursor(), "notes.txt");
    g.key(Modifiers::NONE, Key::ArrowLeft);
    assert_eq!(g.cursor(), "..");
}

#[test]
fn only_visible_thumbnails_are_decoded_and_drawn() {
    let files: Vec<(String, &[u8])> = (0..300).map(|i| (format!("a/p{i:03}.png"), PNG)).collect();
    let files: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), *b)).collect();
    let mut g = Gui::new(&files);
    g.app.act(Action::ViewThumbnails);
    let d = g.settle();
    let visible = d.pictures.len();
    assert!((6..=40).contains(&visible), "{visible}");
    assert!(g.app.picture_bytes() <= 40 * 128 * 95 * 4, "{}", g.app.picture_bytes());
    // Jumping to the end shows the last ones; the ones passed over are not decoded.
    let d = g.key(Modifiers::NONE, Key::End);
    assert!(d.texts.iter().any(|t| t == "p299.png"), "{:?}", d.texts);
    assert!(!d.texts.iter().any(|t| t == "p000.png"));
    assert!(!d.pictures.is_empty());
    assert!(g.app.picture_bytes() <= 90 * 128 * 95 * 4, "{}", g.app.picture_bytes());
}

#[test]
fn quick_view_draws_a_picture_or_text_in_the_other_panel() {
    let mut g = Gui::new(&[("a/notes.txt", b"first line\nsecond line\n"), ("a/photo.png", PNG)]);
    g.key(Modifiers::NONE, Key::End);
    let d = g.key(Modifiers::COMMAND, Key::Q);
    assert_eq!(d.pictures.len(), 1, "the preview");
    assert!(d.pictures[0].min.x >= 600.0, "in the right panel: {:?}", d.pictures[0]);
    assert!((d.pictures[0].width() - 161.0).abs() < 1.5, "a small picture is not scaled up: {:?}", d.pictures[0]);
    let d = g.key(Modifiers::NONE, Key::ArrowUp);
    assert_eq!(g.cursor(), "notes.txt");
    assert!(d.pictures.is_empty());
    assert!(d.texts.iter().any(|t| t == "second line"), "{:?}", d.texts);
    let d = g.key(Modifiers::COMMAND, Key::Q);
    assert!(!d.texts.iter().any(|t| t == "second line"));
    drop(g.t);
}
