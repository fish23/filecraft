//! How the window is divided between the panels (FC-PNL-02/04): the ratio, kept in the setting
//! `panels.split`, and one panel over the whole width. Frontends ask [`Frontend::panel_widths`]
//! for the widths in their own unit (cells, pixels) and report drags.

use serde_json::json;

use crate::Frontend;

/// Both halves equal, in thousandths of the width.
const EQUAL: u64 = 500;
/// One key press.
const STEP: i64 = 50;

pub(crate) struct Split {
    /// The left panel's share in thousandths.
    ratio: u64,
    /// The shares that leave both panels usable at the width last drawn.
    range: (u64, u64),
    one: bool,
}

impl Default for Split {
    fn default() -> Split {
        Split { ratio: EQUAL, range: (50, 950), one: false }
    }
}

impl Frontend {
    pub(crate) fn sync_split(&mut self) {
        self.split.ratio = self.engine().setting("panels.split").and_then(|v| v.as_u64()).unwrap_or(EQUAL);
    }

    /// The left panel's share in thousandths.
    pub fn split(&self) -> u64 {
        self.split.ratio
    }

    /// Only the active panel shows. A review always compares two.
    pub fn one_panel(&self) -> bool {
        self.split.one && self.review().is_none()
    }

    /// Widths of the left and the right panel in a window `total` wide with `gap` between them;
    /// neither gets narrower than `min` while there is room. 0: the panel is not shown.
    pub fn panel_widths(&mut self, total: f32, gap: f32, min: f32) -> [f32; 2] {
        if self.one_panel() {
            let mut w = [0.0; 2];
            w[self.active()] = total;
            return w;
        }
        let room = (total - gap).max(0.0);
        if room <= 2.0 * min {
            let left = (room / 2.0).floor();
            return [left, room - left];
        }
        let least = (min / room * 1000.0).ceil() as u64;
        self.split.range = (least, 1000 - least);
        let left = (room * self.split.ratio.clamp(least, 1000 - least) as f32 / 1000.0).round();
        [left, room - left]
    }

    /// The line between the panels is dragged: the left panel should be `left` of `room` wide.
    /// [`Frontend::split_save`] keeps the result when the drag ends.
    pub fn split_drag(&mut self, left: f32, room: f32) {
        if room > 0.0 {
            self.split.ratio = ((left / room * 1000.0).round().max(0.0) as u64).clamp(self.split.range.0, self.split.range.1);
        }
    }

    pub fn split_save(&mut self) {
        let ratio = self.split.ratio;
        // Where nothing can be saved the ratio still holds until the end of the session.
        let _ = self.cmd("settings.set", json!({"key": "panels.split", "value": ratio}));
        self.split.ratio = ratio;
    }

    pub(crate) fn split_step(&mut self, right: bool) {
        let (least, most) = self.split.range;
        let now = self.split.ratio.clamp(least, most) as i64;
        self.split.ratio = (now + if right { STEP } else { -STEP }).max(0) as u64;
        self.split.ratio = self.split.ratio.clamp(least, most);
        self.split.one = false;
        self.split_save();
    }

    pub(crate) fn split_set(&mut self, thousandths: u64) {
        self.split.ratio = thousandths;
        self.split.one = false;
        self.split_save();
    }

    pub fn split_equal(&mut self) {
        self.split.ratio = EQUAL;
        self.split.one = false;
        self.split_save();
    }

    pub(crate) fn toggle_one_panel(&mut self) {
        if self.review().is_some() {
            self.status = Some("A review shows both sides".into());
            return;
        }
        self.split.one = !self.split.one;
        if self.split.one {
            self.quick_view = false; // it lives in the other panel
            self.status = Some("One panel: Tab shows the other, Alt+Z both".into());
        } else {
            self.status = None;
        }
        self.scroll_to_cursor = true;
    }

    pub(crate) fn toggle_quick_view(&mut self) {
        self.quick_view = !self.quick_view;
        if self.quick_view {
            self.split.one = false;
        }
    }
}
