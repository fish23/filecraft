//! FileCraft terminal frontend (FC.06b, D-28). RED skeleton: the API the tests drive.

use std::ops::{Deref, DerefMut};

use filecraft_engine::Engine;
use filecraft_frontend::Frontend;
use ratatui::Frame;
pub use ratatui::crossterm;
use ratatui::crossterm::event::Event;

pub struct Tui {
    fe: Frontend,
}

impl Deref for Tui {
    type Target = Frontend;
    fn deref(&self) -> &Frontend {
        &self.fe
    }
}

impl DerefMut for Tui {
    fn deref_mut(&mut self) -> &mut Frontend {
        &mut self.fe
    }
}

impl Tui {
    pub fn new(engine: Engine) -> Tui {
        Tui { fe: Frontend::new(engine) }
    }

    /// One terminal event is one frame of input.
    pub fn event(&mut self, ev: Event) {
        let _ = ev;
    }

    /// Draws the whole screen.
    pub fn draw(&mut self, frame: &mut Frame) {
        let _ = frame;
    }
}

/// Runs the TUI in the real terminal until the user quits.
pub fn run(tui: Tui) -> std::io::Result<()> {
    let _ = tui;
    Ok(())
}
