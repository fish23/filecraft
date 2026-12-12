//! FC-ECO-01 in the GUI: the time from a key to the finished frame (layout and tessellation,
//! without rasterisation) with a large directory loaded. Run by `scripts/bench.sh`.

use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, RawInput};
use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use filecraft_ui_egui::App;

#[test]
#[ignore = "benchmark"]
fn bench_key_to_frame() {
    let n: usize = std::env::var("FC_BENCH_N").ok().and_then(|x| x.parse().ok()).unwrap_or(100_000);
    let t = TempDir::new("gui-bench");
    for i in 0..n {
        t.file(format!("a/f{i:07}.txt"), b"");
    }
    t.dir("b");
    let mut app = App::new(Engine::new(Context::desktop().with_config_dir(t.path().join("config"))));
    app.open(&t.path().join("a"), &t.path().join("b"));
    let ctx = egui::Context::default();
    let frame = |app: &mut App, events: Vec<Event>| {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let raw = RawInput { events, screen_rect: Some(screen), ..RawInput::default() };
        let start = Instant::now();
        app.pump();
        let mut out = ctx.run_ui(raw, |ui| app.ui(ui));
        out.textures_delta.clear();
        let meshes = ctx.tessellate(out.shapes, out.pixels_per_point);
        assert!(!meshes.is_empty());
        start.elapsed().as_secs_f64() * 1000.0
    };
    // Load, then let the first frames build the glyph cache.
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut quiet = 0;
    while quiet < 20 {
        frame(&mut app, Vec::new());
        quiet = if app.frontend().busy() { 0 } else { quiet + 1 };
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let cursor = |app: &App| app.frontend().tab(0).cursor.clone();
    assert_eq!(app.frontend().tab(0).view_len(), n, "the directory is loaded");
    let before = cursor(&app);
    let mut samples = Vec::new();
    for i in 0..200 {
        let key = if i % 20 == 19 { Key::PageDown } else { Key::ArrowDown };
        let event = Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        samples.push(frame(&mut app, vec![event]));
    }
    assert_ne!(cursor(&app), before, "the keys moved the cursor");
    samples.sort_by(f64::total_cmp);
    println!(
        "BENCH gui key-to-frame n={n} p50_ms={:.1} p95_ms={:.1} max_ms={:.1}",
        samples[samples.len() / 2],
        samples[samples.len() * 95 / 100],
        samples[samples.len() - 1]
    );
}
