//! Engine-owned session state (FC-MOD-03, FC-ARC-10 c): panels, tabs, history, cursor and
//! selection. Frontends hold only presentation state.

use std::collections::BTreeSet;

use filecraft_model::{Entry, Location, RawPath, put_raw_field};
use serde_json::{Map, Value, json};

use crate::view::{SortSpec, sort_entries};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn index(self) -> usize {
        match self {
            Side::Left => 0,
            Side::Right => 1,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
        }
    }
}

#[derive(Clone, Default)]
pub struct Tab {
    pub location: Option<Location>,
    pub history: Vec<Location>,
    pub history_index: usize,
    /// Raw listing as read from the VFS.
    pub entries: Vec<Entry>,
    /// Bumped on every new listing; stale async results are discarded by it (FC-PNL-05).
    pub generation: u64,
    /// Cursor and selection are kept by entry name (identity within the directory).
    pub cursor: Option<RawPath>,
    pub selection: BTreeSet<RawPath>,
    pub sort: SortSpec,
    pub show_hidden: bool,
}

impl Tab {
    /// Visible entries in display order.
    pub fn view(&self) -> Vec<Entry> {
        let mut v: Vec<Entry> = self.entries.iter().filter(|e| self.show_hidden || !filecraft_platform::is_hidden(&e.name)).cloned().collect();
        sort_entries(&mut v, self.sort);
        v
    }

    /// Installs a new listing, keeping cursor and selection only for names still present.
    pub fn set_listing(&mut self, location: Location, entries: Vec<Entry>, keep_state: bool) {
        self.location = Some(location);
        self.generation += 1;
        if keep_state {
            let present = |n: &RawPath| entries.iter().any(|e| &e.name == n);
            if self.cursor.as_ref().is_some_and(|c| !present(c)) {
                self.cursor = None;
            }
            self.selection.retain(|n| present(n));
        } else {
            self.cursor = None;
            self.selection.clear();
        }
        self.entries = entries;
    }

    /// Records a newly visited location, dropping the forward branch.
    pub fn push_history(&mut self, location: Location) {
        if !self.history.is_empty() {
            self.history.truncate(self.history_index + 1);
        }
        self.history.push(location);
        self.history_index = self.history.len() - 1;
    }

    pub fn to_json(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("location".into(), self.location.as_ref().map_or(Value::Null, Location::to_json));
        let cursor = match &self.cursor {
            None => Value::Null,
            Some(n) => match n.to_str() {
                Some(s) => json!(s),
                None => {
                    let mut m = Map::new();
                    put_raw_field(&mut m, "name", n);
                    Value::Object(m)
                }
            },
        };
        obj.insert("cursor".into(), cursor);
        obj.insert("selection_count".into(), json!(self.selection.len()));
        obj.insert("generation".into(), json!(self.generation));
        obj.insert("history_len".into(), json!(self.history.len()));
        obj.insert("history_index".into(), json!(self.history_index));
        obj.insert("sort".into(), json!({"key": self.sort.key.as_str(), "descending": self.sort.descending, "dirs_first": self.sort.dirs_first}));
        obj.insert("show_hidden".into(), json!(self.show_hidden));
        Value::Object(obj)
    }
}

#[derive(Clone)]
pub struct Panel {
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
}

impl Default for Panel {
    fn default() -> Self {
        Panel { tabs: vec![Tab::default()], active_tab: 0 }
    }
}

pub struct Session {
    pub panels: [Panel; 2],
    pub active: Side,
}

impl Default for Session {
    fn default() -> Self {
        Session { panels: [Panel::default(), Panel::default()], active: Side::Left }
    }
}

impl Session {
    pub fn to_json(&self) -> Value {
        json!({
            "active_panel": self.active.as_str(),
            "panels": self.panels.iter().map(|p| json!({
                "active_tab": p.active_tab,
                "tabs": p.tabs.iter().map(Tab::to_json).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }
}
