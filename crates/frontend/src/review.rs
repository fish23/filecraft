//! Change Review as the GUI and the TUI show it (FC.10 step 1, §5a.6, FC-SBCR-01/03/04/06/07/08).
//!
//! The engine does the work (`review.open`, `sandbox.diff`, `sandbox.validate`, `sandbox.journal`,
//! `sandbox.commit`, `sandbox.discard`); this model only keeps what is shown: the header, the
//! counts and the validation as the engine reported them, and the changes of the sandbox indexed
//! so that the rows of a directory are marked without scanning (no per-frame I/O, no hashing).
//! Marks are glyphs, so they read without colour; a deleted file stays as a tombstone.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use filecraft_engine::sort_entries;
use filecraft_model::{Entry, EntryKind, ErrorCode, FcError, Field, Location, RawPath};
use serde_json::{Value, json};

use crate::state::{Dialog, Frontend};

/// How often a waiting or open review looks at the sandbox again.
const POLL: Duration = Duration::from_millis(500);
/// How many journal records the journal view loads.
const JOURNAL_PAGE: u64 = 200;

/// What a change did to a path (FC-SBCR-03); [`Mark::Conflict`] comes from a validation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Created,
    Modified,
    Renamed,
    Deleted,
    Conflict,
}

impl Mark {
    /// The glyph shown beside a row, readable in a monochrome or a High Contrast theme.
    pub fn glyph(self) -> char {
        match self {
            Mark::Created => '+',
            Mark::Modified => 'M',
            Mark::Renamed => 'R',
            Mark::Deleted => 'D',
            Mark::Conflict => '!',
        }
    }

    fn of(kind: &str) -> Option<Mark> {
        Some(match kind {
            "created" => Mark::Created,
            "modified" => Mark::Modified,
            "renamed" | "moved" => Mark::Renamed,
            "deleted" => Mark::Deleted,
            _ => return None,
        })
    }
}

/// One row of a review panel.
#[derive(Clone, Debug)]
pub struct ReviewRow {
    pub entry: Entry,
    pub mark: Option<Mark>,
    /// The file is gone from the sandbox; this row stands in its place (FC-SBCR-03).
    pub tombstone: bool,
    /// A rename or move: where the item was (`from`, in the sandbox's row) or went (`to`, in the
    /// original's row), from the identity the journal recorded.
    pub from: Option<String>,
    pub to: Option<String>,
    /// A directory with changes below it.
    pub inside: bool,
    /// A validation found a conflict here.
    pub conflict: bool,
}

impl ReviewRow {
    /// The text around a row's name: the glyph in front, what a rename or a tombstone adds behind.
    pub fn decorate(&self, shown: &str) -> String {
        let glyph = self.glyph().unwrap_or(' ');
        let hint = match (&self.from, &self.to, self.tombstone) {
            (_, _, true) => " (deleted)".to_owned(),
            (Some(from), _, _) => format!("  ← {from}"),
            (_, Some(to), _) => format!("  → {to}"),
            _ => String::new(),
        };
        format!("{glyph} {shown}{hint}")
    }

    /// The glyph to draw: a conflict wins over the kind of change.
    pub fn glyph(&self) -> Option<char> {
        if self.conflict { Some(Mark::Conflict.glyph()) } else { self.mark.map(Mark::glyph) }
    }
}

/// Counts of the sandbox's changes as the engine reports them (not the visible rows).
#[derive(Clone, Copy, Default, Debug)]
pub struct Counts {
    pub created: usize,
    pub modified: usize,
    pub renamed: usize,
    pub deleted: usize,
    pub conflicts: usize,
    pub total: usize,
}

/// The result of the last `sandbox.validate`; a later generation makes it stale.
#[derive(Clone, Debug)]
pub struct Validation {
    pub generation: u64,
    pub ok: bool,
    pub conflicts: Vec<Value>,
    pub stale: bool,
}

/// The history of operations, not the diff (FC-SBCR-04).
#[derive(Clone, Debug)]
pub struct Journal {
    pub total: u64,
    pub records: Vec<Value>,
}

struct Change {
    kind: Mark,
    from: Option<String>,
    to: Option<String>,
    entry_kind: EntryKind,
    size: Option<u64>,
}

/// An open review.
pub struct Review {
    pub id: String,
    pub label: Option<String>,
    pub state: String,
    pub generation: u64,
    pub quota: u64,
    pub used: u64,
    /// The agent as it declared itself: name and version (never verified).
    pub agent: Option<(String, String)>,
    pub filter: String,
    pub counts: Counts,
    pub validation: Option<Validation>,
    pub journal: Option<Journal>,
    base: RawPath,
    index: Index,
    /// The changes of a newer generation, on their way from a worker (FC-SBCR-09).
    job: Option<Comparing>,
}

/// Generation, counts and changes a worker is about to send.
type Comparing = mpsc::Receiver<Result<(u64, Counts, Index), FcError>>;

/// The changes, ready to mark the rows of a directory without scanning.
#[derive(Default)]
struct Index {
    changes: Vec<Change>,
    by_to: HashMap<String, usize>,
    by_from: HashMap<String, usize>,
    inside: HashSet<String>,
    deleted_in: HashMap<String, Vec<usize>>,
}

/// A size in one glance: `24 KiB`, `256 MiB`.
pub fn human_size(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let (mut v, mut u) = (n as f64, 0);
    while v >= 1024.0 && u + 1 < UNITS.len() {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 || v >= 10.0 { format!("{v:.0} {}", UNITS[u]) } else { format!("{v:.1} {}", UNITS[u]) }
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

fn rel_text(v: &Value) -> Option<String> {
    v.as_str().map(|s| if s == "." { String::new() } else { s.to_owned() })
}

impl Index {
    /// On the worker's thread: 100 000 changes take a moment.
    fn build(changes: Vec<Change>) -> Index {
        let mut x = Index::default();
        for (i, c) in changes.iter().enumerate() {
            if let Some(to) = &c.to {
                x.by_to.insert(to.clone(), i);
            }
            if let Some(from) = &c.from {
                x.by_from.insert(from.clone(), i);
                if c.kind == Mark::Deleted {
                    x.deleted_in.entry(parent_of(from).to_owned()).or_default().push(i);
                }
            }
            for path in [&c.from, &c.to].into_iter().flatten() {
                let mut dir = parent_of(path);
                while !dir.is_empty() {
                    x.inside.insert(dir.to_owned());
                    dir = parent_of(dir);
                }
            }
        }
        x.changes = changes;
        x
    }
}

impl Review {
    /// The changes shown are being computed.
    pub fn loading(&self) -> bool {
        self.job.is_some()
    }

    fn conflicts(&self) -> HashSet<String> {
        self.validation.iter().flat_map(|v| v.conflicts.iter()).filter_map(|c| c["path"].as_str()).map(|p| p.trim_matches('/').to_owned()).collect()
    }
}

impl Frontend {
    /// The open review.
    pub fn review(&self) -> Option<&Review> {
        self.review.as_ref()
    }

    /// The sandbox the review waits for: its agent is still writing (FC-SBCR-08).
    pub fn review_waiting(&self) -> Option<&str> {
        self.review_wait.as_deref()
    }

    /// `filecraft --review <id>`: opens the review, or waits until the working agent is done.
    /// While the program stays alive for its user the sandbox is read by a worker (FC-SBCR-09).
    pub fn open_review(&mut self, id: &str) {
        if !self.engine().is_asynchronous() {
            let opened = self.cmd("review.open", json!({"id": id}));
            return self.review_opened(id, opened);
        }
        let mut p = serde_json::Map::new();
        p.insert("id".into(), json!(id));
        let task = match self.engine().review_open_task(&p) {
            Ok(t) => t,
            Err(e) => return self.review_opened(id, Err(e)),
        };
        let (tx, rx) = mpsc::channel();
        let wake = self.engine().waker_fn();
        let spawned = std::thread::Builder::new().name("filecraft-review".into()).spawn(move || {
            let _ = tx.send(task());
            wake();
        });
        match spawned {
            Ok(_) => self.review_opening = Some((id.to_owned(), rx)),
            Err(e) => self.status = Some(format!("review: {e}")),
        }
    }

    /// The sandbox is being read for a review.
    pub fn review_opening(&self) -> bool {
        self.review_opening.is_some()
    }

    fn review_opened(&mut self, id: &str, opened: Result<Value, FcError>) {
        match opened {
            Ok(data) => {
                self.review_wait = None;
                self.review = Some(Review {
                    id: id.to_owned(),
                    label: None,
                    state: String::new(),
                    generation: u64::MAX,
                    quota: 0,
                    used: 0,
                    agent: None,
                    filter: data["filter"].as_str().unwrap_or("all").to_owned(),
                    counts: Counts::default(),
                    validation: None,
                    journal: None,
                    base: Location::from_json(&data["base"])
                        .ok()
                        .and_then(|l| if let Location::Local(p) = l { Some(p) } else { None })
                        .unwrap_or_else(|| RawPath::from_bytes(Vec::new())),
                    index: Index::default(),
                    job: None,
                });
                self.status = None;
                self.refresh_review();
            }
            Err(e) if e.code == ErrorCode::Busy => {
                self.review_wait = Some(id.to_owned());
                self.status = Some("The agent is still writing to this sandbox; the review opens when it is done".into());
            }
            Err(e) => {
                self.review_wait = None;
                self.status = Some(e.message);
            }
        }
    }

    /// Reads the sandbox again: state, quota, counts and, when it changed, the changes (paged).
    /// A validation of an older generation becomes stale.
    pub fn refresh_review(&mut self) {
        let Some(id) = self.review.as_ref().map(|r| r.id.clone()) else { return };
        let Ok(info) = self.cmd("sandbox.inspect", json!({"id": id})) else { return };
        let generation = info["generation"].as_u64().unwrap_or(0);
        // One worker at a time: when it is done the next look sees whether it is still the latest.
        let stale = self.review.as_ref().is_some_and(|r| r.generation != generation && r.job.is_none());
        let job = if stale { self.start_review_job(&id) } else { None };
        let Some(r) = self.review.as_mut() else { return };
        r.label = info["label"].as_str().map(str::to_owned);
        r.state = info["state"].as_str().unwrap_or("").to_owned();
        r.quota = info["quota"].as_u64().unwrap_or(0);
        r.used = info["used"].as_u64().unwrap_or(0);
        r.agent = info["agent"]["name"].as_str().map(|n| (n.to_owned(), info["agent"]["version"].as_str().unwrap_or("").to_owned()));
        if job.is_some() {
            r.job = job;
        }
        if !self.engine().is_asynchronous() {
            self.poll_review();
        }
        let Some(r) = self.review.as_mut() else { return };
        if let Some(v) = &mut r.validation {
            v.stale = v.generation != generation;
        }
    }

    fn start_review_job(&self, id: &str) -> Option<Comparing> {
        let task = self.engine().review_changes_task(id).ok()?;
        let (tx, rx) = mpsc::channel();
        let wake = self.engine().waker_fn();
        let work = move || {
            let done = task().map(|c| {
                let n = |v: u64| usize::try_from(v).unwrap_or(usize::MAX);
                let counts = Counts {
                    created: n(c.created),
                    modified: n(c.modified),
                    renamed: n(c.renamed),
                    deleted: n(c.deleted),
                    conflicts: 0,
                    total: c.items.len(),
                };
                let changes = c
                    .items
                    .into_iter()
                    .filter_map(|i| Some(Change { kind: Mark::of(i.kind)?, from: i.from, to: i.to, entry_kind: i.entry_kind, size: i.size_before }));
                (c.generation, counts, Index::build(changes.collect()))
            });
            let _ = tx.send(done);
            wake();
        };
        if !self.engine().is_asynchronous() {
            work();
            return Some(rx);
        }
        std::thread::Builder::new().name("filecraft-review".into()).spawn(work).ok().map(|_| rx)
    }

    /// Takes over the changes a worker finished; `true` when there is something new to draw.
    pub(crate) fn poll_review(&mut self) -> bool {
        if let Some((id, rx)) = self.review_opening.take() {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => self.review_opening = Some((id, rx)),
                Err(mpsc::TryRecvError::Disconnected) => self.status = Some("the review could not be opened".into()),
                Ok(ready) => {
                    let opened = ready.and_then(|r| self.engine_mut().review_open_ready(r));
                    self.sync_view();
                    self.review_opened(&id, opened);
                    return true;
                }
            }
        }
        let Some(r) = self.review.as_mut() else { return false };
        let Some(rx) = &r.job else { return false };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            Ok(Ok((generation, counts, index))) => {
                r.generation = generation;
                r.counts = Counts { conflicts: r.counts.conflicts, ..counts };
                r.index = index;
                if let Some(v) = &mut r.validation {
                    v.stale = v.generation != generation;
                }
            }
            // Asked again at the next look.
            Ok(Err(e)) => self.status = Some(e.message),
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
        if let Some(r) = self.review.as_mut() {
            r.job = None;
        }
        true
    }

    /// The line above the two panels: never confusable with LIVE (FC-SBCR-01).
    pub fn review_header(&self) -> String {
        let Some(r) = &self.review else { return String::new() };
        let name = r.label.clone().unwrap_or_else(|| r.id.chars().take(8).collect());
        let agent = r.agent.as_ref().map_or_else(|| "Agent: unknown".to_owned(), |(n, v)| format!("Agent: {n} {v} (declared)"));
        format!(
            "REVIEW ORIGINAL | SANDBOX {name} ({}) {} · {}/{} · {agent}",
            r.id.chars().take(8).collect::<String>(),
            r.state,
            human_size(r.used),
            human_size(r.quota)
        )
    }

    /// The second line of a review: counts from the engine, the filter, the validation.
    pub fn review_summary(&self) -> String {
        let Some(r) = &self.review else { return String::new() };
        let c = r.counts;
        if r.loading() && r.generation == u64::MAX {
            return "comparing the sandbox with the original…".to_owned();
        }
        let filter = if r.filter == "changes" { "Changes only" } else { "All" };
        let check = match &r.validation {
            None => "not validated".to_owned(),
            Some(v) if v.stale => "validation stale".to_owned(),
            Some(v) if v.ok => "validated: no conflicts".to_owned(),
            Some(v) => format!("validated: {} conflict(s)", v.conflicts.len()),
        };
        format!("+{} M{} R{} D{} !{} · {} changes · Filter: {filter} · {check}", c.created, c.modified, c.renamed, c.deleted, c.conflicts, c.total)
    }

    /// Where a panel is, relative to its root (`""` at the root); `None` outside the review.
    fn review_dir(&self, side: usize) -> Option<String> {
        let r = self.review.as_ref()?;
        match self.tab(side).location.as_ref()? {
            Location::Sandbox { rel, .. } => Some(rel_text(&json!(String::from_utf8_lossy(rel.as_bytes()))).unwrap_or_default()),
            Location::Local(raw) => {
                let rest = raw.as_bytes().strip_prefix(r.base.as_bytes())?;
                Some(String::from_utf8_lossy(rest).trim_matches('/').to_owned())
            }
            Location::Archive { .. } | Location::Git(_) => None,
        }
    }

    /// The rows of panel `side` (0 original, 1 sandbox) with their marks, tombstones in the
    /// sandbox's, and the filter applied (FC-SBCR-03/04).
    pub fn review_rows(&self, side: usize) -> Vec<ReviewRow> {
        let (Some(r), Some(dir)) = (self.review.as_ref(), self.review_dir(side)) else { return Vec::new() };
        let tab = self.tab(side);
        let conflicts = r.conflicts();
        let path_of = |name: &str| if dir.is_empty() { name.to_owned() } else { format!("{dir}/{name}") };
        let mut entries = tab.view();
        let mut stones: HashMap<RawPath, usize> = HashMap::new();
        if side == 1 {
            for &i in r.index.deleted_in.get(&dir).into_iter().flatten() {
                let c = &r.index.changes[i];
                let name = RawPath::from_bytes(c.from.as_deref().map_or("", |f| f.rsplit('/').next().unwrap_or(f)).as_bytes().to_vec());
                entries.push(Entry {
                    name: name.clone(),
                    kind: c.entry_kind,
                    size: c.size.map_or(Field::Unknown, Field::Known),
                    modified_ns: Field::Unknown,
                    mode: Field::Unknown,
                    identity: None,
                });
                stones.insert(name, i);
            }
            sort_entries(&mut entries, tab.sort);
        }
        let mut rows: Vec<ReviewRow> = entries
            .into_iter()
            .map(|entry| {
                let name = entry.name.display_lossy();
                let path = path_of(&name);
                let mut row = ReviewRow {
                    entry,
                    mark: None,
                    tombstone: false,
                    from: None,
                    to: None,
                    inside: r.index.inside.contains(&path),
                    conflict: conflicts.contains(&path),
                };
                if stones.contains_key(&row.entry.name) {
                    row.tombstone = true;
                    row.mark = Some(Mark::Deleted);
                    return row;
                }
                if side == 1 {
                    if let Some(&i) = r.index.by_to.get(&path) {
                        let c = &r.index.changes[i];
                        row.mark = Some(c.kind);
                        row.from = c.from.clone().filter(|_| c.kind == Mark::Renamed);
                    }
                } else if let Some(&i) = r.index.by_from.get(&path) {
                    let c = &r.index.changes[i];
                    row.mark = Some(c.kind);
                    row.to = c.to.clone().filter(|_| c.kind == Mark::Renamed);
                } else if let Some(&i) = r.index.by_to.get(&path)
                    && r.index.changes[i].kind == Mark::Modified
                {
                    row.mark = Some(Mark::Modified);
                }
                row
            })
            .collect();
        if r.filter == "changes" {
            rows.retain(|row| row.mark.is_some() || row.inside || row.conflict);
        }
        rows
    }

    /// All / Changes only (FC-SBCR-04).
    pub fn review_filter_toggle(&mut self) {
        let Some(next) = self.review.as_ref().map(|r| if r.filter == "all" { "changes" } else { "all" }) else { return };
        if self.cmd("review.filter_set", json!({"filter": next})).is_ok()
            && let Some(r) = self.review.as_mut()
        {
            r.filter = next.to_owned();
        }
    }

    /// Shows or hides the journal: the history of operations, not the diff.
    pub fn review_journal_toggle(&mut self) {
        let Some(r) = &self.review else { return };
        if r.journal.is_some() {
            if let Some(r) = self.review.as_mut() {
                r.journal = None;
            }
            return;
        }
        let id = r.id.clone();
        match self.cmd("sandbox.journal", json!({"id": id, "limit": JOURNAL_PAGE})) {
            Ok(v) => {
                let journal = Journal { total: v["total"].as_u64().unwrap_or(0), records: v["records"].as_array().cloned().unwrap_or_default() };
                if let Some(r) = self.review.as_mut() {
                    r.journal = Some(journal);
                }
            }
            Err(e) => self.status = Some(e.message),
        }
    }

    /// Checks the sandbox against the original with the engine (FC-SBCR-06).
    pub fn review_validate(&mut self) {
        let Some(id) = self.review.as_ref().map(|r| r.id.clone()) else { return };
        match self.cmd("sandbox.validate", json!({"id": id})) {
            Ok(v) => {
                let validation = Validation {
                    generation: v["generation"].as_u64().unwrap_or(0),
                    ok: v["ok"].as_bool().unwrap_or(false),
                    conflicts: v["conflicts"].as_array().cloned().unwrap_or_default(),
                    stale: false,
                };
                self.status = Some(if validation.ok {
                    "Validation: no conflicts".to_owned()
                } else {
                    format!("Validation: {} conflict(s)", validation.conflicts.len())
                });
                if let Some(r) = self.review.as_mut() {
                    r.counts.conflicts = validation.conflicts.len();
                    r.validation = Some(validation);
                }
            }
            Err(e) => self.status = Some(e.message),
        }
    }

    /// Commit or discard of the whole sandbox: asks for the sandbox ID typed out (FC-SBCR-07).
    /// A commit needs a current, conflict-free validation first.
    pub fn review_ask(&mut self, commit: bool) {
        let Some(r) = &self.review else { return };
        if commit {
            match &r.validation {
                None => return self.status = Some("Validate (F2) before a commit".into()),
                Some(v) if v.stale => return self.status = Some("The sandbox changed since the validation: Validate (F2) again".into()),
                Some(v) if !v.ok => return self.status = Some("The validation found conflicts: nothing can be committed".into()),
                Some(_) => {}
            }
        }
        self.dialog = Some(Dialog::ReviewConfirm { commit, typed: String::new() });
    }

    /// The confirmation of [`Frontend::review_ask`]: only the typed ID does it.
    pub(crate) fn review_confirm(&mut self, commit: bool, typed: &str) {
        let Some((id, generation)) = self.review.as_ref().map(|r| (r.id.clone(), r.validation.as_ref().map_or(0, |v| v.generation))) else { return };
        if !typed.trim().eq_ignore_ascii_case(&id) {
            self.status = Some("Type the whole sandbox ID to confirm".into());
            self.dialog = Some(Dialog::ReviewConfirm { commit, typed: typed.to_owned() });
            return;
        }
        let r = if commit {
            self.cmd("sandbox.commit", json!({"id": id, "generation": generation, "confirm": id}))
        } else {
            self.cmd("sandbox.discard", json!({"id": id, "confirm": id}))
        };
        match r {
            Ok(_) => {
                self.review = None;
                self.status = Some(if commit {
                    "Committed: the original now holds the sandbox's changes".into()
                } else {
                    "Discarded: the original was not changed".into()
                });
            }
            Err(e) => self.status = Some(e.message),
        }
    }

    /// Ends the review; the panels of before come back (FC-SBCR-02).
    pub fn review_close(&mut self) {
        self.review_wait = None;
        if self.review.take().is_some() {
            self.run("review.close", json!({}));
        }
    }

    /// Polls a waiting or open review at a calm pace (called from [`Frontend::tick`]).
    pub(crate) fn review_tick(&mut self) {
        let due = self.review_poll.is_none_or(|t| t.elapsed() >= POLL);
        if !due {
            return;
        }
        self.review_poll = Some(Instant::now());
        if let Some(id) = self.review_wait.clone().filter(|_| !self.review_opening()) {
            self.open_review(&id);
        } else if self.review.is_some() {
            self.refresh_review();
        }
    }
}
