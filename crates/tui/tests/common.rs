//! Shared helpers of the TUI tests: a headless terminal (`TestBackend`) driven by crossterm events.

#![allow(dead_code)]

use std::path::Path;
use std::time::{Duration, Instant};

use filecraft_engine::{Context, Engine};
use filecraft_frontend::{Key, Mods};
use filecraft_tests::scenarios::{Shown, Step, decision_key_of, snapshot};
use filecraft_tui::Tui;
use filecraft_tui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

/// The shared scenario context (trash, journal, Git through the fake `ssh`).
pub fn context(root: &Path) -> Context {
    filecraft_tests::scenarios::context(root)
}

/// The crossterm event a terminal sends for a neutral key (an independent table: the TUI has
/// its own translation the other way).
pub fn event(m: Mods, k: Key) -> Event {
    let mut mods = KeyModifiers::NONE;
    if m.ctrl {
        mods |= KeyModifiers::CONTROL;
    }
    if m.alt {
        mods |= KeyModifiers::ALT;
    }
    if m.shift {
        mods |= KeyModifiers::SHIFT;
    }
    let code = match k {
        Key::Up => KeyCode::Up,
        Key::Down => KeyCode::Down,
        Key::Left => KeyCode::Left,
        Key::Right => KeyCode::Right,
        Key::PageUp => KeyCode::PageUp,
        Key::PageDown => KeyCode::PageDown,
        Key::Home => KeyCode::Home,
        Key::End => KeyCode::End,
        Key::Enter => KeyCode::Enter,
        Key::Escape => KeyCode::Esc,
        Key::Backspace => KeyCode::Backspace,
        Key::Tab if m.shift => KeyCode::BackTab,
        Key::Tab => KeyCode::Tab,
        Key::Insert => KeyCode::Insert,
        Key::Delete => KeyCode::Delete,
        Key::Space => KeyCode::Char(' '),
        Key::Plus => KeyCode::Char('+'),
        Key::Minus => KeyCode::Char('-'),
        Key::NumpadMultiply => KeyCode::Char('*'),
        Key::F(n) => KeyCode::F(n),
        Key::Char(c) => KeyCode::Char(c),
    };
    Event::Key(KeyEvent { code, modifiers: mods, kind: KeyEventKind::Press, state: KeyEventState::NONE })
}

pub struct Term {
    pub tui: Tui,
    pub term: Terminal<TestBackend>,
}

impl Term {
    pub fn new(root: &Path) -> Term {
        Term::with(Engine::new(context(root)), root, 100, 30)
    }

    pub fn with(engine: Engine, root: &Path, w: u16, h: u16) -> Term {
        let mut tui = Tui::new(engine);
        tui.open(&root.join("a"), &root.join("b"));
        let mut t = Term { tui, term: Terminal::new(TestBackend::new(w, h)).expect("test terminal") };
        t.settle();
        t
    }

    pub fn draw(&mut self) {
        let tui = &mut self.tui;
        self.term.draw(|f| tui.draw(f)).expect("draw");
    }

    /// Pumps until idle (bounded), drawing a frame each time.
    pub fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.tui.pump();
            self.tui.tick();
            let listing = self.tui.engine().session().panels.iter().any(|p| p.tabs.iter().any(|t| t.pending.is_some()));
            if !listing && !self.tui.busy() || self.tui.pending_decision().is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "TUI did not settle: {:?}", self.tui.operations);
            std::thread::sleep(Duration::from_millis(2));
        }
        self.draw();
    }

    pub fn send(&mut self, ev: Event) {
        self.tui.event(ev);
        self.settle();
    }

    pub fn key(&mut self, m: Mods, k: Key) {
        self.send(event(m, k));
    }

    pub fn typed(&mut self, s: &str) {
        for c in s.chars() {
            let shift = if c.is_uppercase() { KeyModifiers::SHIFT } else { KeyModifiers::NONE };
            self.send(Event::Key(KeyEvent { code: KeyCode::Char(c), modifiers: shift, kind: KeyEventKind::Press, state: KeyEventState::NONE }));
        }
    }

    pub fn play(&mut self, steps: &[Step]) {
        for step in steps {
            match step {
                Step::Key(m, k) => self.key(*m, *k),
                Step::Text(s) | Step::Field(s) => self.typed(s),
                Step::Decide(id) => {
                    if let Some(op) = self.tui.pending_decision() {
                        self.key(Mods::NONE, decision_key_of(&op, id));
                    }
                }
            }
        }
    }

    /// The screen as lines of text.
    pub fn screen(&self) -> Vec<String> {
        let buf = self.term.backend().buffer();
        (0..buf.area.height).map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect::<String>()).collect()
    }

    /// Column and row of the first place `text` is drawn.
    pub fn find(&self, text: &str) -> Option<(u16, u16)> {
        let buf = self.term.backend().buffer();
        for y in 0..buf.area.height {
            let cells: Vec<&str> = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
            let line: String = cells.concat();
            if let Some(byte) = line.find(text) {
                // Cells hold one symbol each: count the cells before the byte offset.
                let mut acc = 0;
                for (x, c) in cells.iter().enumerate() {
                    if acc >= byte {
                        return Some((x as u16, y));
                    }
                    acc += c.len();
                }
            }
        }
        None
    }

    pub fn mouse(&mut self, kind: MouseEventKind, x: u16, y: u16) {
        self.send(Event::Mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE }));
    }

    /// Clicks the first place `text` is drawn.
    pub fn click(&mut self, text: &str) {
        let (x, y) = self.find(text).unwrap_or_else(|| panic!("{text:?} not on screen:\n{}", self.screen().join("\n")));
        self.mouse(MouseEventKind::Down(MouseButton::Left), x, y);
        self.mouse(MouseEventKind::Up(MouseButton::Left), x, y);
    }

    pub fn shows(&self, text: &str) -> bool {
        self.screen().iter().any(|l| l.contains(text))
    }

    pub fn snapshot(&mut self, root: &Path) -> Value {
        let session = self.tui.cmd("session.inspect", json!({})).unwrap_or_else(|e| json!({"error": e.message}));
        snapshot(session, Shown::of(&self.tui), root)
    }
}
