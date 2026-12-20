//! FC.10 step 4c in the GUI, real egui frames: the toolbar, breadcrumbs and the context menu.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput};
use filecraft_engine::{Context, Engine};
use filecraft_frontend::Dialog;
use filecraft_testkit::TempDir;
use filecraft_ui_egui::App;

struct Gui {
    app: App,
    ctx: egui::Context,
    t: TempDir,
}

impl Gui {
    fn new() -> Gui {
        let t = TempDir::new("gui-ux");
        t.file("a/deep/notes.txt", b"n");
        t.dir("b");
        let mut app = App::new(Engine::new(Context::desktop().synchronous().with_config_dir(t.path().join("config"))));
        app.open(&t.path().join("a/deep"), &t.path().join("b"));
        Gui { app, ctx: egui::Context::default(), t }
    }

    /// Texts drawn by a frame, with where.
    fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Pos2)> {
        let raw = RawInput { events, screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1400.0, 800.0))), ..RawInput::default() };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        out.textures_delta.clear();
        let mut texts = Vec::new();
        for c in &out.shapes {
            if let egui::Shape::Text(t) = &c.shape {
                texts.push((t.galley.text().to_owned(), t.visual_bounding_rect().center()));
            }
        }
        texts
    }

    fn settle(&mut self) -> Vec<(String, Pos2)> {
        self.frame(Vec::new());
        self.app.pump();
        self.frame(Vec::new())
    }

    fn click(&mut self, at: Pos2, button: PointerButton, modifiers: Modifiers) -> Vec<(String, Pos2)> {
        let press = |pressed| Event::PointerButton { pos: at, button, pressed, modifiers };
        self.frame(vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(at)]);
        self.frame(vec![press(true)]);
        self.frame(vec![press(false), Event::ModifiersChanged(Modifiers::NONE)]);
        self.settle()
    }
}

fn find(texts: &[(String, Pos2)], text: &str) -> Pos2 {
    texts.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("{text:?} not drawn: {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>())).1
}

#[test]
fn toolbar_buttons_are_drawn_and_work() {
    let mut g = Gui::new();
    let texts = g.settle();
    assert!(!texts.iter().any(|t| t.0 == "New directory"));
    g.app.cmd("toolbar.configure", serde_json::json!({"items": ["mkdir"]})).unwrap();
    let texts = g.settle();
    g.click(find(&texts, "New directory"), PointerButton::Primary, Modifiers::NONE);
    assert!(matches!(g.app.dialog, Some(Dialog::Mkdir { .. })), "{:?}", g.app.dialog);
}

#[test]
fn breadcrumbs_go_to_a_parent_and_the_box_still_edits() {
    let mut g = Gui::new();
    let texts = g.settle();
    // The panel's path is drawn as parts that read as the path; a click on `/a` goes there.
    let part = find(&texts, "/a");
    g.click(part, PointerButton::Primary, Modifiers::NONE);
    let here = g.app.engine().display_location(g.app.tab(0).location.as_ref().unwrap());
    assert_eq!(here, g.t.path().join("a").display().to_string());
}

/// FC-UX-01: the same box with an address that leads nowhere.
#[test]
fn the_path_box_says_when_an_address_leads_nowhere() {
    let mut g = Gui::new();
    let texts = g.settle();
    // The room after the last part of the path opens the box.
    let last = find(&texts, "/deep");
    g.click(last + egui::vec2(60.0, 0.0), PointerButton::Primary, Modifiers::NONE);
    let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    g.frame(vec![key(Key::A, Modifiers::COMMAND)]);
    g.frame(vec![Event::Text("/no/such/place".into())]);
    let drawn = g.frame(Vec::new());
    find(&drawn, "/no/such/place");
    g.frame(vec![key(Key::Enter, Modifiers::NONE)]);
    let texts = g.settle();
    let here = g.app.engine().display_location(g.app.tab(0).location.as_ref().unwrap());
    assert_eq!(here, g.t.path().join("a/deep").display().to_string(), "the panel stays");
    find(&texts, "/deep"); // the parts of the real path are back
    assert!(texts.iter().any(|t| t.0.to_lowercase().contains("no such")), "{:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>());
}

#[test]
fn shift_right_click_opens_the_context_menu_and_a_plain_one_still_selects() {
    let mut g = Gui::new();
    let texts = g.settle();
    let row = find(&texts, "notes");
    g.click(row, PointerButton::Secondary, Modifiers::NONE);
    assert!(g.app.dialog.is_none());
    assert_eq!(g.app.tab(0).selection.len(), 1);
    let texts = g.click(row, PointerButton::Secondary, Modifiers::SHIFT);
    assert!(matches!(g.app.dialog, Some(Dialog::Context { .. })), "{:?}", g.app.dialog);
    assert_eq!(g.app.tab(0).selection.len(), 1, "the selection stays");
    g.click(find(&texts, "Copy…"), PointerButton::Primary, Modifiers::NONE);
    assert!(matches!(g.app.dialog, Some(Dialog::Transfer { .. })), "{:?}", g.app.dialog);
    g.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
}
