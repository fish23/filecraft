//! Engine-owned session state (FC-MOD-03, FC-ARC-10 c): panels, tabs, history, cursor and
//! selection. Frontends hold only presentation state.

use std::collections::BTreeSet;
use std::ops::{Deref, DerefMut, Index};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use filecraft_model::{Entry, EntryKind, Field, Location, RawPath, put_raw_field};
use filecraft_platform::WatchId;
use serde_json::{Map, Value, json};

use crate::sorting::{INLINE, SortJob, Sorted, Sorter, ViewKey, order};
use crate::view::{Column, Filter, SortSpec, ViewMode, default_columns, sort_entries};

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
    /// The other panel of synchronous navigation: a failed listing leaves it where it is.
    pub follows: bool,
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
            follows: false,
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
    /// Builds the order of a large listing (desktop); without it every order is built when read.
    pub(crate) sorter: Option<Sorter>,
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
    /// Free and total bytes of the disk shown, as of the last listing (local directories).
    pub space: Option<(u64, u64)>,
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
            cache: ViewCache::default(),
            sorter: None,
            generation: 0,
            cursor: None,
            selection: BTreeSet::new(),
            sort: SortSpec::default(),
            show_hidden: false,
            filter: Filter::default(),
            columns: default_columns(),
            mode: ViewMode::default(),
            missing: false,
            space: None,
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

/// An order and the listing it belongs to; `key` is `None` for the preview of a listing whose
/// order does not exist yet.
#[derive(Clone)]
struct Built {
    key: Option<ViewKey>,
    list: Arc<Vec<Entry>>,
    ids: Arc<[u32]>,
}

#[derive(Default)]
struct ViewState {
    built: Option<Built>,
    /// What the worker was asked for last, and how to call it off.
    wanted: Option<(ViewKey, Arc<AtomicBool>)>,
}

impl ViewState {
    fn call_off(&mut self) {
        if let Some((_, cancel)) = self.wanted.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for ViewState {
    fn drop(&mut self) {
        self.call_off();
    }
}

#[derive(Default)]
struct ViewCache(Mutex<ViewState>);

impl ViewCache {
    fn lock(&self) -> MutexGuard<'_, ViewState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A copy of a tab starts with the same order and asks the worker by itself.
impl Clone for ViewCache {
    fn clone(&self) -> ViewCache {
        ViewCache(Mutex::new(ViewState { built: self.lock().built.clone(), wanted: None }))
    }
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
    fn view_key(&self) -> ViewKey {
        ViewKey { version: self.entries.version, sort: self.sort, show_hidden: self.show_hidden, filter: self.filter.clone() }
    }

    /// Visible entries in no particular order: exact at once, also while the order of a large
    /// listing is still being built.
    pub fn visible(&self) -> impl Iterator<Item = &Entry> {
        let key = self.view_key();
        self.entries.iter().filter(move |e| key.shows(e))
    }

    /// Selected visible entries in display order; exact at once like [`Tab::visible`].
    pub fn selected(&self) -> Vec<Entry> {
        let mut list: Vec<Entry> = self.visible().filter(|e| self.selection.contains(&e.name)).cloned().collect();
        sort_entries(&mut list, self.sort);
        list
    }

    /// The entries shown, in display order.
    pub fn view(&self) -> Vec<Entry> {
        self.rows(false).iter().cloned().collect()
    }

    /// How many entries are shown.
    pub fn view_len(&self) -> usize {
        self.shown().1.len()
    }

    /// Whether the worker builds the orders of this tab now (a large listing on the desktop).
    fn in_background(&self) -> bool {
        self.sorter.is_some() && self.entries.len() > INLINE
    }

    /// True while the rows shown are not yet those of the current listing, sort and filter.
    pub fn sorting(&self) -> bool {
        self.in_background() && self.cache.lock().built.as_ref().is_none_or(|b| b.key.as_ref() != Some(&self.view_key()))
    }

    /// The listing and the positions in it to show, in display order. Built once per state of the
    /// listing, the sort, the hidden switch and the filter (FC-ECO-02). For a large listing that
    /// is the worker's job; until it is done the last finished order stays, or a preview of the
    /// first entries when there is none.
    fn shown(&self) -> (Arc<Vec<Entry>>, Arc<[u32]>) {
        let key = self.view_key();
        let mut state = self.cache.lock();
        if let Some(b) = &state.built
            && b.key.as_ref() == Some(&key)
        {
            return (b.list.clone(), b.ids.clone());
        }
        let mut list = self.entries.items.clone();
        let mut built_from = Some(key.clone());
        if self.in_background() && self.ask_for(&mut state, &key) {
            if let Some(b) = &state.built {
                return (b.list.clone(), b.ids.clone());
            }
            list = Arc::new(list[..INLINE].to_vec());
            built_from = None;
        } else {
            state.call_off();
        }
        VIEW_BUILDS.set(VIEW_BUILDS.get() + 1);
        let ids = order(&list, &key, &AtomicBool::new(false)).unwrap_or_default();
        state.built = Some(Built { key: built_from, list: list.clone(), ids: ids.clone() });
        (list, ids)
    }

    /// Asks the worker for an order unless it already works on it; `false` when it is gone.
    fn ask_for(&self, state: &mut ViewState, key: &ViewKey) -> bool {
        // Still loading: every batch would start over (and copy the listing). Once, at the end.
        if self.pending.as_ref().is_some_and(|p| !p.keep_state) || state.wanted.as_ref().is_some_and(|(k, _)| k == key) {
            return true;
        }
        state.call_off();
        let cancel = Arc::new(AtomicBool::new(false));
        let job = SortJob { tab_id: self.id, key: key.clone(), list: self.entries.items.clone(), cancel: cancel.clone() };
        state.wanted = Some((key.clone(), cancel));
        self.sorter.as_ref().is_some_and(|s| s.submit(job))
    }

    /// Starts building the order if it is due, without reading it.
    pub(crate) fn prepare_view(&self) {
        if self.in_background() {
            self.shown();
        }
    }

    /// Takes over an order from the worker; `false` when the tab has moved on meanwhile.
    pub(crate) fn take_order(&self, sorted: Sorted) -> bool {
        let mut state = self.cache.lock();
        if state.wanted.as_ref().is_some_and(|(k, _)| *k == sorted.key) {
            state.wanted = None; // delivered; if it is dropped here, it has to be asked for again
        }
        if sorted.key != self.view_key() {
            return false;
        }
        state.built = Some(Built { key: Some(sorted.key), list: sorted.list, ids: sorted.ids });
        true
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
        let (list, ids) = self.shown();
        Rows { head, list, ids: Some(ids) }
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

    /// Where the cursor belongs in a refreshed listing: on its entry, or when that one is gone
    /// on the nearest one still there, above it first and then below, so the person stays where
    /// they were. `..` only when nothing else is left.
    fn surviving_cursor(&self, entries: &[Entry]) -> Option<RawPath> {
        let cursor = self.cursor.as_ref()?;
        if is_parent_row(cursor) || entries.iter().any(|e| &e.name == cursor) {
            return Some(cursor.clone());
        }
        let shown = self.view();
        let at = shown.iter().position(|e| &e.name == cursor)?;
        let left: std::collections::HashSet<&RawPath> = entries.iter().map(|e| &e.name).collect();
        let above = (0..at).rev().filter_map(|i| shown.get(i));
        let below = (at + 1..shown.len()).filter_map(|i| shown.get(i));
        above.chain(below).find(|e| left.contains(&e.name)).map(|e| e.name.clone())
    }

    /// Installs a new listing, keeping cursor and selection only for names still present.
    pub fn set_listing(&mut self, location: Location, entries: Vec<Entry>, keep_state: bool) {
        // Looked up first: it needs the order on screen, which the new listing replaces.
        let cursor = keep_state.then(|| self.surviving_cursor(&entries));
        self.location = Some(location);
        self.missing = false;
        self.generation += 1;
        if let Some(cursor) = cursor {
            self.cursor = cursor;
            // One pass over the listing, however many names are selected.
            if !self.selection.is_empty() {
                self.selection = entries.iter().filter(|e| self.selection.contains(&e.name)).map(|e| e.name.clone()).collect();
            }
        } else {
            self.cursor = None;
            self.selection.clear();
            // Another directory: nothing of the one before may show.
            self.cache = ViewCache::default();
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
        obj.insert("sorting".into(), json!(self.sorting()));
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
