//! Engine-owned session state (FC-MOD-03, FC-ARC-10 c): panels, tabs, history, cursor and
//! selection. Frontends hold only presentation state.

use std::collections::BTreeSet;
use std::ops::{Deref, DerefMut, Index};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use filecraft_model::{Entry, EntryKind, Field, Location, RawPath, put_raw_field};
use filecraft_platform::WatchId;
use serde_json::{Map, Value, json};

use crate::view::{Column, Filter, SortSpec, ViewMode, compare_entries, default_columns};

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

/// A listing requested in the background and not yet complete.
#[derive(Clone)]
pub struct Pending {
    pub generation: u64,
    pub requested: Location,
    pub cursor: Option<RawPath>,
    pub record: bool,
    pub keep_state: bool,
    pub history_index: Option<usize>,
    pub cancel: Arc<AtomicBool>,
    pub got_first: bool,
    /// Entries of a refresh, applied at once when complete (keeps cursor/selection stable).
    pub buffer: Vec<Entry>,
    /// Shown when the result lands somewhere else than requested (relocation).
    pub relocation_notice: Option<String>,
    /// The counterpart of a review: a failed listing shows the empty, marked state.
    pub mirror: bool,
}

impl Pending {
    pub fn navigation(cursor: Option<RawPath>, record: bool) -> Pending {
        Pending {
            generation: 0,
            requested: Location::Local(RawPath::from_bytes(b"/".to_vec())),
            cursor,
            record,
            keep_state: false,
            history_index: None,
            cancel: Arc::new(AtomicBool::new(false)),
            got_first: false,
            buffer: Vec::new(),
            relocation_notice: None,
            mirror: false,
        }
    }

    pub fn refresh() -> Pending {
        Pending { keep_state: true, ..Pending::navigation(None, false) }
    }
}

/// Name of the `..` row. No real entry has it: listings drop `.` and `..`.
pub const PARENT_ROW: &[u8] = b"..";

pub fn is_parent_row(name: &RawPath) -> bool {
    name.as_bytes() == PARENT_ROW
}

static NEXT_TAB_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub struct Tab {
    /// Stable identity for background results (tabs can be reordered or closed meanwhile).
    pub id: u64,
    pub pending: Option<Pending>,
    pub watch: Option<WatchId>,
    pub location: Option<Location>,
    pub history: Vec<Location>,
    pub history_index: usize,
    /// Raw listing as read from the VFS.
    pub entries: Entries,
    /// The view of `entries` last built, shared by everyone who reads it.
    cache: ViewCache,
    /// Bumped on every new listing; stale async results are discarded by it (FC-PNL-05).
    pub generation: u64,
    /// Cursor and selection are kept by entry name (identity within the directory).
    pub cursor: Option<RawPath>,
    pub selection: BTreeSet<RawPath>,
    pub sort: SortSpec,
    pub show_hidden: bool,
    /// What the view lets through (FC-VIEW-03).
    pub filter: Filter,
    /// Custom Columns and Full: order, visibility, widths (FC-VIEW-02).
    pub columns: Vec<Column>,
    pub mode: ViewMode,
    /// A review's counterpart that does not exist: shown empty and marked, never created.
    pub missing: bool,
}

impl Default for Tab {
    fn default() -> Self {
        Tab {
            id: NEXT_TAB_ID.fetch_add(1, Ordering::Relaxed),
            pending: None,
            watch: None,
            location: None,
            history: Vec::new(),
            history_index: 0,
            entries: Entries::default(),
            cache: Arc::default(),
            generation: 0,
            cursor: None,
            selection: BTreeSet::new(),
            sort: SortSpec::default(),
            show_hidden: false,
            filter: Filter::default(),
            columns: default_columns(),
            mode: ViewMode::default(),
            missing: false,
        }
    }
}

/// The entries of a listing. Every change gives it a new version, which tells a built view apart.
#[derive(Clone, Default)]
pub struct Entries {
    items: Arc<Vec<Entry>>,
    version: u64,
}

static NEXT_VERSION: AtomicU64 = AtomicU64::new(1);

impl From<Vec<Entry>> for Entries {
    fn from(items: Vec<Entry>) -> Entries {
        Entries { items: Arc::new(items), version: NEXT_VERSION.fetch_add(1, Ordering::Relaxed) }
    }
}

impl Deref for Entries {
    type Target = Vec<Entry>;

    fn deref(&self) -> &Vec<Entry> {
        &self.items
    }
}

impl DerefMut for Entries {
    fn deref_mut(&mut self) -> &mut Vec<Entry> {
        self.version = NEXT_VERSION.fetch_add(1, Ordering::Relaxed);
        Arc::make_mut(&mut self.items)
    }
}

/// The last built order and the state it was built from.
type ViewCache = Arc<Mutex<Option<(ViewKey, Arc<[u32]>)>>>;

#[derive(PartialEq, Eq)]
struct ViewKey {
    version: u64,
    sort: SortSpec,
    show_hidden: bool,
    filter: Filter,
}

/// The rows of a panel: an optional row in front, then entries in display order.
#[derive(Clone, Default)]
pub struct Rows {
    head: Option<Entry>,
    list: Arc<Vec<Entry>>,
    /// Positions in `list` in display order; `None`: the list as it is.
    ids: Option<Arc<[u32]>>,
}

impl From<Vec<Entry>> for Rows {
    fn from(list: Vec<Entry>) -> Rows {
        Rows { head: None, list: Arc::new(list), ids: None }
    }
}

impl Rows {
    pub fn len(&self) -> usize {
        usize::from(self.head.is_some()) + self.ids.as_ref().map_or(self.list.len(), |i| i.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, index: usize) -> Option<&Entry> {
        let index = match &self.head {
            Some(head) if index == 0 => return Some(head),
            Some(_) => index - 1,
            None => index,
        };
        match &self.ids {
            Some(ids) => ids.get(index).map(|&i| &self.list[i as usize]),
            None => self.list.get(index),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Entry> {
        (0..self.len()).filter_map(|i| self.get(i))
    }
}

impl Index<usize> for Rows {
    type Output = Entry;

    fn index(&self, index: usize) -> &Entry {
        self.get(index).expect("row index within len()")
    }
}

thread_local! {
    static VIEW_BUILDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many times this thread has filtered and sorted a listing (FC-ECO-02: once per change of
/// the listing or of the view, never once per key or frame).
pub fn view_builds() -> u64 {
    VIEW_BUILDS.get()
}

impl Tab {
    /// Visible entries in display order.
    pub fn view(&self) -> Vec<Entry> {
        self.view_ids().iter().map(|&i| self.entries[i as usize].clone()).collect()
    }

    /// How many entries the view shows.
    pub fn view_len(&self) -> usize {
        self.view_ids().len()
    }

    /// Positions in `entries` of the visible ones, in display order. Built once per state of the
    /// listing, the sort, the hidden switch and the filter (FC-ECO-02).
    fn view_ids(&self) -> Arc<[u32]> {
        let key = ViewKey { version: self.entries.version, sort: self.sort, show_hidden: self.show_hidden, filter: self.filter.clone() };
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((built, ids)) = &*cache
            && *built == key
        {
            return ids.clone();
        }
        VIEW_BUILDS.set(VIEW_BUILDS.get() + 1);
        let visible = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| self.show_hidden || !filecraft_platform::is_hidden(&e.name))
            .filter(|(_, e)| self.filter.accepts(e));
        let mut refs: Vec<(u32, &Entry)> = visible.map(|(i, e)| (u32::try_from(i).unwrap_or(u32::MAX), e)).collect();
        refs.sort_by(|a, b| compare_entries(a.1, b.1, self.sort));
        let ids: Arc<[u32]> = refs.into_iter().map(|(i, _)| i).collect();
        *cache = Some((key, ids.clone()));
        ids
    }

    /// Rows in display order: the `..` row first when `parent_row` is on and there is a parent,
    /// then the view. Cheap to make; it shares the listing and the built order.
    pub fn rows(&self, parent_row: bool) -> Rows {
        let head = (parent_row && self.has_parent()).then(|| Entry {
            name: RawPath::from_bytes(PARENT_ROW.to_vec()),
            kind: EntryKind::Dir,
            size: Field::Unknown,
            modified_ns: Field::Unknown,
            mode: Field::Unknown,
            identity: None,
        });
        Rows { head, list: self.entries.items.clone(), ids: Some(self.view_ids()) }
    }

    /// Whether the location has a parent to go up to (same rule as `Vfs::parent`).
    pub fn has_parent(&self) -> bool {
        match &self.location {
            Some(Location::Local(p)) => filecraft_platform::split_parent(p).is_some(),
            Some(Location::Archive { .. }) => true,
            Some(Location::Git(g)) => g.rel.as_bytes() != b"/",
            _ => false,
        }
    }

    /// Installs a new listing, keeping cursor and selection only for names still present.
    pub fn set_listing(&mut self, location: Location, entries: Vec<Entry>, keep_state: bool) {
        self.location = Some(location);
        self.missing = false;
        self.generation += 1;
        if keep_state {
            let present = |n: &RawPath| entries.iter().any(|e| &e.name == n);
            if self.cursor.as_ref().is_some_and(|c| !present(c) && !is_parent_row(c)) {
                self.cursor = None;
            }
            self.selection.retain(|n| present(n));
        } else {
            self.cursor = None;
            self.selection.clear();
        }
        self.entries = entries.into();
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
        obj.insert("loading".into(), json!(self.pending.is_some()));
        obj.insert("history_len".into(), json!(self.history.len()));
        obj.insert("history_index".into(), json!(self.history_index));
        obj.insert("sort".into(), json!({"key": self.sort.key.as_str(), "descending": self.sort.descending, "dirs_first": self.sort.dirs_first}));
        obj.insert("show_hidden".into(), json!(self.show_hidden));
        obj.insert("filter".into(), crate::view::filter_json(&self.filter));
        obj.insert("mode".into(), json!(self.mode.as_str()));
        obj.insert("columns".into(), crate::view::columns_json(&self.columns)["columns"].clone());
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
