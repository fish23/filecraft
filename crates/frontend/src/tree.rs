//! The Tree view (FC-VIEW-01): directories from the root down to the panel's location. The
//! highlighted row is always the tab's location, so moving in the tree navigates; the open
//! nodes and their children are the frontend's (`tree.children` of the engine reads them).
//! GUI and TUI draw [`TreeRow`]s and call the same methods.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use filecraft_model::{Location, RawPath};
use filecraft_platform::{path_to_raw, raw_to_path};
use serde_json::json;

use super::keys::Action;
use super::state::{Frontend, PAGE, ViewMode, target};

/// What one side of the tree remembers.
#[derive(Default, Clone)]
pub struct TreeState {
    /// Nodes the user opened (the ancestors of the location are open anyway).
    open: BTreeSet<PathBuf>,
    /// Sub-directories of the directories read so far, in display order.
    children: BTreeMap<PathBuf, Vec<String>>,
}

/// One row of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeRow {
    pub path: RawPath,
    pub name: String,
    pub depth: usize,
    pub expanded: bool,
    /// False once the directory is known to have no sub-directories.
    pub expandable: bool,
    /// The tab's location.
    pub current: bool,
}

impl Frontend {
    /// The local folder of a panel, when the tree can work on it.
    fn tree_location(&self, side: usize) -> Option<PathBuf> {
        match self.tab(side).location.as_ref()? {
            Location::Local(raw) => Some(raw_to_path(raw)),
            _ => None,
        }
    }

    fn tree_supported(&self, side: usize) -> bool {
        self.engine().access_policy().is_none()
            && self.engine().sandbox_root().is_none()
            && self.review().is_none()
            && self.tree_location(side).is_some()
    }

    fn tree_is_open(&self, side: usize, path: &Path, here: &Path) -> bool {
        path == Path::new("/") || self.tree[side].open.contains(path) || (here.starts_with(path) && here != path)
    }

    /// Reads what the tree of `side` shows and has not read yet.
    pub(crate) fn tree_load(&mut self, side: usize) {
        let Some(here) = self.tree_location(side) else { return };
        let mut want: Vec<PathBuf> = here.ancestors().map(Path::to_path_buf).collect();
        want.extend(self.tree[side].open.iter().cloned());
        let hidden = self.tab(side).show_hidden;
        for path in want {
            if self.tree[side].children.contains_key(&path) || !self.tree_is_open(side, &path, &here) {
                continue;
            }
            let loc = Location::Local(path_to_raw(&path)).to_json();
            let names = match self.cmd("tree.children", json!({"location": loc, "hidden": hidden})) {
                Ok(v) => {
                    v["entries"].as_array().map(|a| a.iter().filter_map(|e| e["name"].as_str().map(str::to_owned)).collect()).unwrap_or_default()
                }
                Err(_) => Vec::new(),
            };
            self.tree[side].children.insert(path, names);
        }
    }

    /// The rows of the tree of `side`, from the root.
    pub fn tree_rows(&self, side: usize) -> Vec<TreeRow> {
        let Some(here) = self.tree_location(side) else { return Vec::new() };
        let mut rows = Vec::new();
        self.tree_walk(side, Path::new("/"), 0, &here, &mut rows);
        rows
    }

    fn tree_walk(&self, side: usize, path: &Path, depth: usize, here: &Path, rows: &mut Vec<TreeRow>) {
        let expanded = self.tree_is_open(side, path, here);
        let kids = self.tree[side].children.get(path);
        let name = path.file_name().map_or_else(|| "/".to_owned(), |n| n.to_string_lossy().into_owned());
        rows.push(TreeRow { path: path_to_raw(path), name, depth, expanded, expandable: kids.is_none_or(|k| !k.is_empty()), current: path == here });
        if expanded && let Some(kids) = kids {
            for k in kids {
                self.tree_walk(side, &path.join(k), depth + 1, here, rows);
            }
        }
    }

    /// Goes to the directory of a row (a click, or a move of the cursor).
    pub fn tree_goto(&mut self, side: usize, index: usize) {
        let Some(row) = self.tree_rows(side).get(index).cloned() else { return };
        self.run("nav.goto", json!({"target": target(side), "location": Location::Local(row.path).to_json()}));
        self.tree_load(side);
    }

    /// Opens or folds the directory of a row.
    pub fn tree_toggle(&mut self, side: usize, index: usize) {
        let Some(row) = self.tree_rows(side).get(index).cloned() else { return };
        let path = raw_to_path(&row.path);
        if row.expanded {
            // The ancestors of the location stay open: folding one moves the location up to it.
            if self.tree_location(side).is_some_and(|h| h.starts_with(&path) && h != path) {
                self.tree_goto(side, index);
            }
            self.tree[side].open.remove(&path);
            // A folded node reads again when it is opened next time.
            self.tree[side].children.remove(&path);
        } else {
            self.tree[side].open.insert(path);
        }
        self.tree_load(side);
    }

    /// Starts Tree on the active panel, or says why it cannot.
    pub(crate) fn tree_start(&mut self, side: usize) {
        if !self.tree_supported(side) {
            self.status = Some("Tree needs a local folder in an unrestricted session".into());
            return;
        }
        self.set_view_mode(side, ViewMode::Tree);
        self.tree_load(side);
        self.scroll_to_cursor = true;
    }

    /// Keys of the Tree view; `true` when the action was the tree's.
    pub(crate) fn tree_act(&mut self, side: usize, action: Action) -> bool {
        let rows = self.tree_rows(side);
        let cur = rows.iter().position(|r| r.current);
        let go = |fe: &mut Frontend, to: usize| fe.tree_goto(side, to.min(rows.len().saturating_sub(1)));
        match (action, cur) {
            (Action::CursorUp, Some(i)) => go(self, i.saturating_sub(1)),
            (Action::CursorDown, Some(i)) => go(self, i + 1),
            (Action::PageUp, Some(i)) => go(self, i.saturating_sub(PAGE as usize)),
            (Action::PageDown, Some(i)) => go(self, i + PAGE as usize),
            (Action::CursorFirst, Some(_)) => go(self, 0),
            (Action::CursorLast, Some(_)) => go(self, usize::MAX),
            (Action::Enter, Some(i)) => self.tree_toggle(side, i),
            (Action::TreeExpand, Some(i)) => {
                if !rows[i].expanded {
                    self.tree_toggle(side, i);
                }
            }
            (Action::TreeCollapse, Some(i)) => {
                if rows[i].expanded && self.tree[side].open.contains(&raw_to_path(&rows[i].path)) {
                    self.tree_toggle(side, i);
                } else {
                    self.run("nav.parent", json!({"target": target(side)}));
                    self.tree_load(side);
                }
            }
            (Action::TreeExpand | Action::TreeCollapse, None) => {}
            _ => return false,
        }
        self.scroll_to_cursor = true;
        true
    }

    /// Forgets what the tree read (a refresh reads it again).
    pub(crate) fn tree_forget(&mut self, side: usize) {
        self.tree[side].children.clear();
    }
}
