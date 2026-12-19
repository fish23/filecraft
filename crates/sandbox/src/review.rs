//! Diff, Validate, Commit and Discard (§5a.3, §5a.6, FC-SB-06/07, SB-T06/T07).
//!
//! **Diff.** Computed from the index alone. Every base entry has an identity: its base path. A
//! node `Dir{from}`/`Base{from}` shows the base entry `from` at its place; when that is not the
//! entry the place would show anyway ([`Model::natural`]) it was renamed or moved. A node that
//! shows something else hides its natural base entry, which is deleted unless another node shows
//! it. A file node is modified where its natural base entry is a file that nothing else shows,
//! otherwise created. A deletion needs the entry's fingerprint (recorded at the first change,
//! O-SB-03): without one there was nothing there, so create→delete cancels; renames compose
//! because a node keeps the identity, not the history.
//!
//! **Plan.** Phase 1, deepest base path first, at the original paths: renamed entries move into
//! a private directory at the base root, deleted ones into the trash (a child moved out of a
//! deleted directory is deeper, so it is out before its directory goes). Phase 2, shallowest
//! first, at the final paths: moved entries are placed and new directories made. Phase 3: file
//! contents are published (atomically, never replacing what a create did not expect).
//!
//! **Commit.** Validates again, writes the plan to `commit.jsonl`, enters COMMITTING and records
//! every finished step there. Each step can tell whether it is already done, so an interrupted
//! commit resumes (`operation.recover`); one that changed nothing goes back. A failure before
//! the first change returns to REVIEW; after it, RECOVERY_REQUIRED — never success. No global
//! atomicity is promised (§5a.6).

use std::collections::BTreeSet;
use std::io::{Read, Write};

use filecraft_model::{EntryKind, ErrorCode, FcError, RawPath, SandboxId};
use filecraft_platform::{DirHandle, io_error, kind_of_mode};
use serde_json::{Map, Value, json};

use crate::model::Node;
use crate::record::{self, hex, unhex};
use crate::{
    BaseFs, COMMIT, JOURNAL, JOURNAL_DIR, Meta, Purpose, STAGING, Sandbox, State, Store, VPath, blob_name, err, fault, lock_file, name, read_all,
    read_meta, write_meta,
};

/// The kind of one resulting change (FC-SB-06).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum ChangeKind {
    Created,
    Modified,
    Renamed,
    Deleted,
    Unchanged,
}

impl ChangeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ChangeKind::Created => "created",
            ChangeKind::Modified => "modified",
            ChangeKind::Renamed => "renamed",
            ChangeKind::Deleted => "deleted",
            ChangeKind::Unchanged => "unchanged",
        }
    }
}

/// One resulting change: `from` is the base path (renamed, deleted, or a modified file whose
/// directory moved), `to` the path in the sandbox (none for a deleted entry).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Change {
    pub kind: ChangeKind,
    pub from: Option<VPath>,
    pub to: Option<VPath>,
    pub entry_kind: EntryKind,
    pub size_before: Option<u64>,
    pub size_after: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    /// Every entry of the sandbox, the unchanged ones too, and the deleted ones.
    All,
    /// Only what a commit would change.
    Changes,
}

/// Totals over the whole diff (never only the page shown, FC-SBCR-04).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Counts {
    pub created: u64,
    pub modified: u64,
    pub renamed: u64,
    pub deleted: u64,
    pub unchanged: u64,
}

impl Counts {
    /// Created + modified + renamed + deleted.
    pub fn changes(&self) -> u64 {
        self.created + self.modified + self.renamed + self.deleted
    }

    fn of(items: &[Change]) -> Counts {
        let mut c = Counts::default();
        for i in items {
            *match i.kind {
                ChangeKind::Created => &mut c.created,
                ChangeKind::Modified => &mut c.modified,
                ChangeKind::Renamed => &mut c.renamed,
                ChangeKind::Deleted => &mut c.deleted,
                ChangeKind::Unchanged => &mut c.unchanged,
            } += 1;
        }
        c
    }

    fn to_json(self) -> Value {
        json!({"created": self.created, "modified": self.modified, "renamed": self.renamed, "deleted": self.deleted, "unchanged": self.unchanged})
    }

    fn from_json(v: &Value) -> Counts {
        let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
        Counts { created: n("created"), modified: n("modified"), renamed: n("renamed"), deleted: n("deleted"), unchanged: n("unchanged") }
    }
}

/// One page of the diff.
#[derive(Clone, Debug)]
pub struct DiffPage {
    pub generation: u64,
    /// Items matching the filter.
    pub total: u64,
    pub counts: Counts,
    pub items: Vec<Change>,
    /// The offset of the next page, if any.
    pub next: Option<u64>,
}

/// Why a change cannot be committed (FC-SBCR-06): `path` is relative to the base (the root is
/// `""`), `code` one of `base_changed`, `base_missing`, `target_exists`, `cross_device`,
/// `insufficient_space`, `permission_denied`, `policy_denied`, `trash_unavailable`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Conflict {
    pub path: VPath,
    pub code: &'static str,
    pub message: String,
}

impl Conflict {
    pub fn to_json(&self) -> Value {
        json!({"path": String::from_utf8_lossy(self.path.as_bytes()), "code": self.code, "message": self.message})
    }
}

#[derive(Clone, Debug)]
pub struct Validation {
    /// The generation validated; a later change of the sandbox makes it stale.
    pub generation: u64,
    pub counts: Counts,
    pub conflicts: Vec<Conflict>,
}

impl Validation {
    pub fn ok(&self) -> bool {
        self.conflicts.is_empty()
    }
}

/// What a commit needs from the session running it (the engine): its write scope and its trash.
pub trait CommitEnv {
    /// May the commit change the base entry `rel` (relative to the base)? `removes`: the entry
    /// is moved away or deleted. A restricted session answers by its write scope (AT-FC-AP-05B).
    fn may_write(&self, rel: &VPath, removes: bool) -> Result<(), FcError>;
    /// Whether deletions can go to the trash at all here.
    fn can_trash(&self) -> Result<(), FcError> {
        Ok(())
    }
    /// Moves the base entry at the absolute path `path` into the trash (D-18).
    fn trash(&mut self, path: &RawPath) -> Result<(), FcError>;
}

/// The outcome of a commit (or of resuming one).
#[derive(Clone, Debug)]
pub struct CommitReport {
    pub id: SandboxId,
    pub counts: Counts,
    /// Steps of the plan and how many are done.
    pub steps: u64,
    pub done: u64,
    /// Whether an interrupted commit was resumed (recovery) or found unchanged.
    pub resumed: bool,
    /// The state the sandbox is left in.
    pub state: State,
}

// --- diff ---------------------------------------------------------------------------------------

fn kind_of(s: Option<&str>) -> EntryKind {
    match s {
        Some("dir") => EntryKind::Dir,
        Some("symlink") => EntryKind::Symlink,
        Some("file") | None => EntryKind::File,
        Some(_) => EntryKind::Other,
    }
}

fn depth(p: &[u8]) -> usize {
    if p.is_empty() { 0 } else { p.iter().filter(|&&b| b == b'/').count() + 1 }
}

fn vp(b: &[u8]) -> VPath {
    VPath::from_trusted(b.to_vec())
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The base paths above `p` (root excluded), outermost first.
fn base_ancestors(p: &[u8]) -> Vec<Vec<u8>> {
    p.iter().enumerate().filter(|&(_, &b)| b == b'/').map(|(i, _)| p[..i].to_vec()).collect()
}

impl Sandbox {
    fn fp(&self, base: &[u8]) -> Option<&Value> {
        self.model.fingerprints.get(base)
    }

    fn fp_kind(&self, base: &[u8]) -> EntryKind {
        kind_of(self.fp(base).and_then(|f| f.get("kind")).and_then(Value::as_str))
    }

    fn fp_size(&self, base: &[u8]) -> Option<u64> {
        self.fp(base).filter(|f| f.get("kind").and_then(Value::as_str) != Some("dir")).and_then(|f| f.get("size")).and_then(Value::as_u64)
    }

    /// The changes against the base (without the unchanged entries), from the index alone.
    pub(crate) fn changes(&self) -> Vec<Change> {
        let m = &self.model;
        let claimed: BTreeSet<&[u8]> = m
            .nodes
            .values()
            .filter_map(|n| match n {
                Node::Dir { from: Some(b), .. } | Node::Base { from: b } => Some(b.as_slice()),
                _ => None,
            })
            .collect();
        let mut out = Vec::new();
        let mut deleted = BTreeSet::new();
        for (k, n) in &m.nodes {
            let p = vp(k);
            let natural = m.natural(&p);
            // Whether the node hides the base entry its place would show.
            let mut displaces = true;
            match n {
                Node::Dir { from: Some(b), .. } | Node::Base { from: b } => {
                    if natural.as_deref() == Some(b.as_slice()) {
                        displaces = false;
                    } else {
                        let entry_kind = if matches!(n, Node::Dir { .. }) { EntryKind::Dir } else { self.fp_kind(b) };
                        let size = if entry_kind == EntryKind::Dir { None } else { self.fp_size(b) };
                        out.push(Change {
                            kind: ChangeKind::Renamed,
                            from: Some(vp(b)),
                            to: Some(p.clone()),
                            entry_kind,
                            size_before: size,
                            size_after: size,
                        });
                    }
                }
                Node::Dir { from: None, .. } => {
                    out.push(Change {
                        kind: ChangeKind::Created,
                        from: None,
                        to: Some(p.clone()),
                        entry_kind: EntryKind::Dir,
                        size_before: None,
                        size_after: None,
                    });
                }
                Node::File { size, .. } => {
                    let replaced =
                        natural.as_ref().filter(|nb| self.fp(nb).is_some() && !claimed.contains(nb.as_slice()) && self.fp_kind(nb) != EntryKind::Dir);
                    match replaced {
                        Some(nb) => {
                            displaces = false;
                            out.push(Change {
                                kind: ChangeKind::Modified,
                                from: (nb.as_slice() != p.as_bytes()).then(|| vp(nb)),
                                to: Some(p.clone()),
                                entry_kind: EntryKind::File,
                                size_before: self.fp_size(nb),
                                size_after: Some(*size),
                            });
                        }
                        None => out.push(Change {
                            kind: ChangeKind::Created,
                            from: None,
                            to: Some(p.clone()),
                            entry_kind: EntryKind::File,
                            size_before: None,
                            size_after: Some(*size),
                        }),
                    }
                }
                Node::Gone => {}
            }
            if displaces
                && let Some(nb) = natural
                && self.fp(&nb).is_some()
                && !claimed.contains(nb.as_slice())
                && deleted.insert(nb.clone())
            {
                out.push(Change {
                    kind: ChangeKind::Deleted,
                    from: Some(vp(&nb)),
                    to: None,
                    entry_kind: self.fp_kind(&nb),
                    size_before: self.fp_size(&nb),
                    size_after: None,
                });
            }
        }
        out
    }

    /// Every visible entry that no change names (the `All` filter); reads the base.
    fn unchanged(&self, changed: &BTreeSet<Vec<u8>>, dir: &VPath, out: &mut Vec<Change>) -> Result<(), FcError> {
        for e in self.list(dir)? {
            let p = dir.join(e.name.as_bytes())?;
            if !changed.contains(p.as_bytes()) {
                let size = if e.kind == EntryKind::Dir { None } else { e.size.known() };
                out.push(Change {
                    kind: ChangeKind::Unchanged,
                    from: None,
                    to: Some(p.clone()),
                    entry_kind: e.kind,
                    size_before: size,
                    size_after: size,
                });
            }
            if e.kind == EntryKind::Dir {
                self.unchanged(changed, &p, out)?;
            }
        }
        Ok(())
    }

    /// The resulting changes against the base, computed from the index (not from the journal
    /// and not from rows on screen): create→delete cancels, chains of renames compose.
    pub fn diff(&self, filter: Filter, offset: u64, limit: u64) -> Result<DiffPage, FcError> {
        let mut items = self.changes();
        if filter == Filter::All {
            let changed: BTreeSet<Vec<u8>> = items.iter().filter_map(|c| c.to.as_ref().map(|t| t.as_bytes().to_vec())).collect();
            self.unchanged(&changed, &VPath::root(), &mut items)?;
        }
        items.sort_by(|a, b| {
            let key = |c: &Change| (c.to.as_ref().or(c.from.as_ref()).map(|p| p.as_bytes().to_vec()).unwrap_or_default(), c.kind);
            key(a).cmp(&key(b))
        });
        let counts = Counts::of(&items);
        let total = items.len() as u64;
        let limit = if limit == 0 { 1000 } else { limit.min(10_000) };
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(items.len());
        let end = start.saturating_add(usize::try_from(limit).unwrap_or(usize::MAX)).min(items.len());
        let next = (end < items.len()).then_some(end as u64);
        Ok(DiffPage { generation: self.model.generation, total, counts, items: items.drain(start..end).collect(), next })
    }

    /// Every change at once, sorted as [`Sandbox::diff`] pages them: for a worker that indexes
    /// them (FC-SBCR-09); the pages would compute the whole diff each time.
    pub fn all_changes(&self) -> (u64, Counts, Vec<Change>) {
        let mut items = self.changes();
        items.sort_by_cached_key(|c| (c.to.as_ref().or(c.from.as_ref()).map(|p| p.as_bytes().to_vec()).unwrap_or_default(), c.kind));
        (self.model.generation, Counts::of(&items), items)
    }

    /// The journal (history of operations, not the diff): `(total, records)`; each record has
    /// `g`, `op`, `t` and its paths as text (`p`, `from`, `to`, or `pairs`).
    pub fn journal(&self, offset: u64, limit: u64) -> Result<(u64, Vec<Value>), FcError> {
        let jd = self.dir.open_dir_nofollow(&name(JOURNAL_DIR))?;
        let bytes = read_all(&jd, JOURNAL)?.unwrap_or_default();
        // Only what this view has applied (a reader stops at its generation).
        let records: Vec<Value> =
            record::scan(&bytes).records.into_iter().take(usize::try_from(self.model.generation).unwrap_or(usize::MAX)).collect();
        let total = records.len() as u64;
        let limit = if limit == 0 { 1000 } else { limit.min(10_000) };
        let path_text = |v: Option<&Value>| v.and_then(Value::as_str).and_then(unhex).map(|b| Value::String(text(&b)));
        let page = records
            .iter()
            .skip(usize::try_from(offset).unwrap_or(usize::MAX))
            .take(usize::try_from(limit).unwrap_or(usize::MAX))
            .map(|r| {
                let mut o = Map::new();
                for k in ["g", "op", "t", "size", "agent"] {
                    if let Some(v) = r.get(k) {
                        o.insert(k.into(), v.clone());
                    }
                }
                for k in ["p", "from", "to"] {
                    if let Some(t) = path_text(r.get(k)) {
                        o.insert(k.into(), t);
                    }
                }
                if let Some(pairs) = r.get("pairs").and_then(Value::as_array) {
                    let list: Vec<Value> = pairs.iter().map(|x| json!({"from": path_text(x.get("from")), "to": path_text(x.get("to"))})).collect();
                    o.insert("pairs".into(), Value::Array(list));
                }
                Value::Object(o)
            })
            .collect();
        Ok((total, page))
    }
}

// --- plan ---------------------------------------------------------------------------------------

/// One step of a commit. Paths are relative to the base: `from`/`path` where the entry is now
/// (phase 1 runs at the original paths), `to` where it ends up (= the sandbox path).
#[derive(Clone, PartialEq, Eq, Debug)]
enum Step {
    MoveOut { from: Vec<u8>, tmp: u64 },
    Trash { path: Vec<u8> },
    Place { tmp: u64, to: Vec<u8> },
    Mkdir { to: Vec<u8>, mode: u32 },
    Write { to: Vec<u8>, blob: u64, size: u64, mode: u32, mtime: i64, replace: bool },
}

impl Step {
    fn to_json(&self) -> Value {
        match self {
            Step::MoveOut { from, tmp } => json!({"s": "move_out", "from": hex(from), "tmp": tmp}),
            Step::Trash { path } => json!({"s": "trash", "path": hex(path)}),
            Step::Place { tmp, to } => json!({"s": "place", "tmp": tmp, "to": hex(to)}),
            Step::Mkdir { to, mode } => json!({"s": "mkdir", "to": hex(to), "mode": mode}),
            Step::Write { to, blob, size, mode, mtime, replace } => {
                json!({"s": "write", "to": hex(to), "blob": blob, "size": size, "mode": mode, "mtime": mtime, "replace": replace})
            }
        }
    }

    fn from_json(v: &Value) -> Option<Step> {
        let p = |k: &str| v.get(k).and_then(Value::as_str).and_then(unhex);
        let n = |k: &str| v.get(k).and_then(Value::as_u64);
        Some(match v.get("s")?.as_str()? {
            "move_out" => Step::MoveOut { from: p("from")?, tmp: n("tmp")? },
            "trash" => Step::Trash { path: p("path")? },
            "place" => Step::Place { tmp: n("tmp")?, to: p("to")? },
            "mkdir" => Step::Mkdir { to: p("to")?, mode: u32::try_from(n("mode")?).ok()? },
            "write" => Step::Write {
                to: p("to")?,
                blob: n("blob")?,
                size: n("size")?,
                mode: u32::try_from(n("mode")?).ok()?,
                mtime: v.get("mtime")?.as_i64()?,
                replace: v.get("replace")?.as_bool()?,
            },
            _ => return None,
        })
    }

    /// The base entries the step changes, and whether it takes them away.
    fn touches(&self) -> (&[u8], bool) {
        match self {
            Step::MoveOut { from, .. } => (from, true),
            Step::Trash { path } => (path, true),
            Step::Place { to, .. } | Step::Mkdir { to, .. } | Step::Write { to, .. } => (to, false),
        }
    }
}

/// The private directory at the base root holding moved entries during a commit.
fn temp_name(id: SandboxId) -> RawPath {
    name(&format!(".filecraft-commit-{}", &id.as_hex()[..8]))
}

fn tmp_entry(tmp: u64) -> RawPath {
    name(&tmp.to_string())
}

impl Sandbox {
    /// The steps of a commit, in order (see the module comment).
    fn plan(&self, changes: &[Change]) -> Result<Vec<Step>, FcError> {
        let mut out = Vec::new();
        let mut phase1: Vec<(usize, Vec<u8>, Step)> = Vec::new();
        let mut phase2: Vec<(usize, Vec<u8>, Step)> = Vec::new();
        let mut tmp = 0u64;
        for c in changes {
            let from = c.from.as_ref().map(|p| p.as_bytes().to_vec());
            let to = c.to.as_ref().map(|p| p.as_bytes().to_vec());
            match (c.kind, from, to) {
                (ChangeKind::Renamed, Some(f), Some(t)) => {
                    tmp += 1;
                    phase1.push((depth(&f), f.clone(), Step::MoveOut { from: f, tmp }));
                    phase2.push((depth(&t), t.clone(), Step::Place { tmp, to: t }));
                }
                (ChangeKind::Deleted, Some(f), None) => phase1.push((depth(&f), f.clone(), Step::Trash { path: f })),
                (ChangeKind::Created, _, Some(t)) if c.entry_kind == EntryKind::Dir => {
                    let mode = match self.model.nodes.get(&t) {
                        Some(Node::Dir { mode, .. }) => *mode,
                        _ => 0o755,
                    };
                    phase2.push((depth(&t), t.clone(), Step::Mkdir { to: t, mode }));
                }
                (ChangeKind::Created | ChangeKind::Modified, _, Some(t)) => {
                    let Some(Node::File { blob, size, mode, mtime_ns }) = self.model.nodes.get(&t) else {
                        return Err(err(ErrorCode::Io, "a changed file without its content in the index"));
                    };
                    out.push(Step::Write {
                        to: t.clone(),
                        blob: *blob,
                        size: *size,
                        mode: *mode,
                        mtime: i64::try_from(*mtime_ns).unwrap_or(0),
                        replace: c.kind == ChangeKind::Modified,
                    });
                }
                _ => {}
            }
        }
        phase1.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        phase2.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        out.sort_by(|a, b| a.touches().0.cmp(b.touches().0));
        Ok(phase1.into_iter().map(|x| x.2).chain(phase2.into_iter().map(|x| x.2)).chain(out).collect())
    }

    /// Validate (§5a.6): every conflict that would stop or spoil a commit of `changes`/`plan`.
    fn conflicts(&self, changes: &[Change], plan: &[Step], env: &dyn CommitEnv) -> Result<Vec<Conflict>, FcError> {
        let m = &self.model;
        let mut out: Vec<Conflict> = Vec::new();
        let mut add = |path: &[u8], code: &'static str, message: String| {
            if !out.iter().any(|c| c.path.as_bytes() == path && c.code == code) {
                out.push(Conflict { path: vp(path), code, message });
            }
        };
        // 1. The base entries the commit acts on, and the directories above them, are still the
        //    ones the sandbox saw (identity always; size, times and mode for non-directories).
        let mut involved: BTreeSet<Vec<u8>> = BTreeSet::new();
        for c in changes {
            let at = match c.kind {
                ChangeKind::Renamed | ChangeKind::Deleted => c.from.as_ref().map(|p| p.as_bytes().to_vec()),
                ChangeKind::Modified => c.to.as_ref().and_then(|t| m.natural(t)),
                _ => None,
            };
            for b in at.into_iter().chain(c.to.as_ref().and_then(|t| t.split()).and_then(|(parent, _)| m.dir_origin(&parent))) {
                involved.extend(base_ancestors(&b));
                involved.insert(b);
            }
        }
        involved.remove(&Vec::new());
        for b in &involved {
            let Some(fp) = m.fingerprints.get(b) else { continue };
            let now = match self.base.stamp(b) {
                Ok(s) => s,
                Err(e) => {
                    add(b, "base_changed", format!("no longer reachable in the base: {}", e.message));
                    continue;
                }
            };
            let Some(st) = now else {
                add(b, "base_missing", "deleted or moved away in the base since the sandbox first changed it".into());
                continue;
            };
            let n = |k: &str| fp.get(k).and_then(Value::as_u64);
            let t = |k: &str| fp.get(k).and_then(Value::as_i64).map(i128::from);
            let kind = kind_of_mode(st.mode);
            let same_id = n("dev") == Some(st.dev) && n("ino") == Some(st.ino) && fp.get("kind").and_then(Value::as_str) == Some(kind.as_str());
            let same_meta = kind == EntryKind::Dir
                || (n("size") == Some(st.size)
                    && t("mtime") == Some(st.mtime_ns)
                    && t("ctime") == Some(st.ctime_ns)
                    && n("mode") == Some(u64::from(st.mode & 0o7777)));
            if !same_id {
                add(b, "base_changed", "replaced in the base by another entry since the sandbox first changed it".into());
            } else if !same_meta {
                add(b, "base_changed", "changed in the base since the sandbox first changed it".into());
            }
        }
        // 2. Nothing new stands where an entry is put (what was there, the sandbox knows).
        for c in changes.iter().filter(|c| matches!(c.kind, ChangeKind::Created | ChangeKind::Renamed)) {
            let Some(to) = &c.to else { continue };
            let Some(nb) = m.natural(to) else { continue };
            if m.fingerprints.contains_key(&nb) {
                continue;
            }
            if let Ok(Some(_)) = self.base.stamp(&nb) {
                add(to.as_bytes(), "target_exists", "an entry of that name appeared in the base meanwhile".into());
            }
        }
        // 3. Renames stay on the base's file system (they go through a directory at its root).
        let root_dev = self.base.root.identity()?.dev;
        for c in changes.iter().filter(|c| c.kind == ChangeKind::Renamed) {
            let (Some(from), Some(to)) = (&c.from, &c.to) else { continue };
            let src_dev = m.fingerprints.get(from.as_bytes()).and_then(|f| f.get("dev")).and_then(Value::as_u64);
            let dst_dev = to
                .split()
                .and_then(|(parent, _)| m.dir_origin(&parent))
                .filter(|o| !o.is_empty())
                .and_then(|o| self.base.stamp(&o).ok().flatten())
                .map(|s| s.dev);
            if src_dev.is_some_and(|d| d != root_dev) || dst_dev.is_some_and(|d| d != root_dev) {
                add(to.as_bytes(), "cross_device", "a rename across file systems (a mount inside the base) cannot be committed".into());
            }
        }
        // 4. Space for the new contents on the base's file system.
        let need: u64 = plan.iter().map(|s| if let Step::Write { size, .. } = s { size.div_ceil(4096) * 4096 } else { 0 }).sum();
        if need > 0 {
            let (free, _) = self.base.root.fs_space()?;
            if free < need.saturating_add(1 << 20) {
                add(b"", "insufficient_space", format!("{need} bytes to write, {free} free on the base's file system"));
            }
        }
        // 5. Permissions on the directories the steps change, the write scope and the trash.
        let temp = temp_name(self.meta.id);
        let moves = plan.iter().any(|s| matches!(s, Step::MoveOut { .. }));
        let mut dirs: BTreeSet<Vec<u8>> = BTreeSet::new();
        for s in plan {
            let (path, removes) = s.touches();
            if let Err(e) = env.may_write(&vp(path), removes) {
                add(path, "policy_denied", e.message);
            }
            // The directory that holds the entry now (phase 1) or its parent's origin (phase 2, 3).
            let holder = if removes {
                crate::split_base(path).map(|(d, _)| d.to_vec())
            } else {
                vp(path).split().and_then(|(parent, _)| m.dir_origin(&parent))
            };
            if let Some(h) = holder {
                dirs.insert(h);
            }
            if let Step::Trash { path } = s
                && let Err(e) = env.can_trash()
            {
                add(path, "trash_unavailable", e.message);
            }
        }
        if moves {
            if let Err(e) = env.may_write(&vp(temp.as_bytes()), false) {
                add(temp.as_bytes(), "policy_denied", format!("renames need a private directory at the base root: {}", e.message));
            }
            dirs.insert(Vec::new());
            if self.base.root.exists(&temp) || changes.iter().any(|c| c.to.as_ref().is_some_and(|t| t.as_bytes() == temp.as_bytes())) {
                add(temp.as_bytes(), "target_exists", "the name of the commit's private directory is taken".into());
            }
        }
        for d in &dirs {
            if let Ok(h) = self.base.dir(d)
                && !h.can_change_entries()
            {
                add(d, "permission_denied", "no permission to change entries in this directory of the base".into());
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.code.cmp(b.code)));
        Ok(out)
    }
}

// --- execution ----------------------------------------------------------------------------------

/// Runs the steps of a commit against the base, recording progress in `commit.jsonl`.
struct Committer<'a> {
    id: SandboxId,
    store_dir: &'a DirHandle,
    base: &'a BaseFs,
    base_path: &'a RawPath,
    blobs: &'a DirHandle,
}

fn plan_line(steps: &[Step], generation: u64, counts: Counts) -> Vec<u8> {
    record::encode(&json!({"plan": steps.iter().map(Step::to_json).collect::<Vec<_>>(), "g": generation, "counts": counts.to_json()}))
}

/// The plan of an interrupted commit and how many of its steps are recorded as done.
fn read_plan(dir: &DirHandle) -> Result<Option<(Vec<Step>, Counts, u64)>, FcError> {
    let Some(bytes) = read_all(dir, COMMIT)? else { return Ok(None) };
    let mut lines = bytes.split(|&b| b == b'\n');
    let Some(head) = lines.next().and_then(record::decode) else { return Ok(None) };
    let steps: Option<Vec<Step>> = head.get("plan").and_then(Value::as_array).map(|a| a.iter().map(Step::from_json).collect()).unwrap_or(None);
    let Some(steps) = steps else { return Err(err(ErrorCode::Io, "the commit plan is damaged")) };
    let counts = Counts::from_json(head.get("counts").unwrap_or(&Value::Null));
    let mut done = 0u64;
    for l in lines {
        match record::decode(l).and_then(|v| v.get("done").and_then(Value::as_u64)) {
            Some(i) if i == done => done += 1,
            _ => break,
        }
    }
    Ok(Some((steps, counts, done)))
}

impl Committer<'_> {
    fn temp(&self) -> Result<Option<DirHandle>, FcError> {
        match self.base.root.open_dir_nofollow(&temp_name(self.id)) {
            Ok(h) => Ok(Some(h)),
            Err(e) if e.code == ErrorCode::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn abs(&self, rel: &[u8]) -> RawPath {
        let mut b = self.base_path.as_bytes().to_vec();
        if b.last() != Some(&b'/') {
            b.push(b'/');
        }
        b.extend_from_slice(rel);
        RawPath::from_bytes(b)
    }

    fn stage_name(&self, i: usize) -> RawPath {
        name(&format!(".filecraft-commit-{}-{i}", &self.id.as_hex()[..8]))
    }

    /// Whether the blob's content is what `dir/n` holds.
    fn same_content(&self, dir: &DirHandle, n: &RawPath, blob: u64, size: u64) -> Result<bool, FcError> {
        let (mut f, st) = match dir.open_file_stamped(n) {
            Ok(x) => x,
            Err(_) => return Ok(false),
        };
        if st.size != size {
            return Ok(false);
        }
        let mut b = self.blobs.open_file(&blob_name(blob))?;
        let (mut x, mut y) = (vec![0u8; 64 << 10], vec![0u8; 64 << 10]);
        loop {
            let n1 = b.read(&mut x).map_err(|e| io_error(&e, "read"))?;
            if n1 == 0 {
                return Ok(f.read(&mut y[..1]).map_err(|e| io_error(&e, "read"))? == 0);
            }
            f.read_exact(&mut y[..n1]).map_err(|e| io_error(&e, "read"))?;
            if x[..n1] != y[..n1] {
                return Ok(false);
            }
        }
    }

    /// Whether step `i` has already happened (after a crash its record may be missing).
    fn is_done(&self, i: usize, s: &Step) -> Result<bool, FcError> {
        Ok(match s {
            Step::MoveOut { from, tmp } => self.base.stamp(from)?.is_none() && self.temp()?.is_some_and(|t| t.exists(&tmp_entry(*tmp))),
            Step::Trash { path } => self.base.stamp(path)?.is_none(),
            Step::Place { tmp, to } => !self.temp()?.is_some_and(|t| t.exists(&tmp_entry(*tmp))) && self.base.stamp(to)?.is_some(),
            Step::Mkdir { to, .. } => self.base.stamp(to)?.is_some_and(|st| kind_of_mode(st.mode) == EntryKind::Dir),
            Step::Write { to, blob, size, .. } => {
                let (dir, n) = match self.base.parent(to) {
                    Ok(x) => x,
                    Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::NotADirectory) => return Ok(false),
                    Err(e) => return Err(e),
                };
                let done = self.same_content(&dir, &n, *blob, *size)?;
                if done {
                    let _ = dir.unlink(&self.stage_name(i));
                }
                done
            }
        })
    }

    fn run(&self, i: usize, s: &Step, env: &mut dyn CommitEnv) -> Result<(), FcError> {
        match s {
            Step::MoveOut { from, tmp } => {
                let temp = self.temp()?.ok_or_else(|| err(ErrorCode::NotFound, "the commit's private directory is gone"))?;
                let (dir, n) = self.base.parent(from)?;
                dir.rename(&n, &temp, &tmp_entry(*tmp), false)?;
                dir.sync()?;
                temp.sync()
            }
            Step::Trash { path } => env.trash(&self.abs(path)),
            Step::Place { tmp, to } => {
                let temp = self.temp()?.ok_or_else(|| err(ErrorCode::NotFound, "the commit's private directory is gone"))?;
                let (dir, n) = self.base.parent(to)?;
                temp.rename(&tmp_entry(*tmp), &dir, &n, false)?;
                temp.sync()?;
                dir.sync()
            }
            Step::Mkdir { to, mode } => {
                let (dir, n) = self.base.parent(to)?;
                dir.create_dir(&n, *mode)?;
                dir.sync()
            }
            Step::Write { to, blob, mode, mtime, replace, .. } => {
                use std::os::unix::fs::PermissionsExt;
                let (dir, n) = self.base.parent(to)?;
                let stage = self.stage_name(i);
                let _ = dir.unlink(&stage);
                let fill = || -> Result<(), FcError> {
                    let mut f = dir.create_file(&stage, 0o600)?;
                    let mut b = self.blobs.open_file(&blob_name(*blob))?;
                    std::io::copy(&mut b, &mut f).map_err(|e| io_error(&e, "write into the base"))?;
                    f.set_permissions(std::fs::Permissions::from_mode(*mode & 0o7777)).map_err(|e| io_error(&e, "chmod"))?;
                    let t = std::time::UNIX_EPOCH + std::time::Duration::from_nanos(u64::try_from(*mtime).unwrap_or(0));
                    f.set_times(std::fs::FileTimes::new().set_modified(t)).map_err(|e| io_error(&e, "set the time"))?;
                    f.sync_all().map_err(|e| io_error(&e, "fsync"))
                };
                if let Err(e) = fill() {
                    let _ = dir.unlink(&stage);
                    return Err(e);
                }
                let published = if *replace { dir.rename(&stage, &dir, &n, true) } else { dir.publish_new(&stage, &n) };
                if let Err(e) = published {
                    let _ = dir.unlink(&stage);
                    return Err(e);
                }
                dir.sync()
            }
        }
    }

    /// Runs the steps from `start`. `changed` tells, also on error, whether the base was changed.
    fn execute(&self, steps: &[Step], start: u64, env: &mut dyn CommitEnv, changed: &mut bool) -> Result<(), FcError> {
        *changed = start > 0;
        let needs_temp = steps.iter().any(|s| matches!(s, Step::MoveOut { .. }));
        let mut made_temp = false;
        if needs_temp && self.temp()?.is_none() {
            self.base.root.create_dir(&temp_name(self.id), 0o700)?;
            made_temp = true;
        }
        let mut log = self.store_dir.open_append(&name(COMMIT), 0o600)?;
        for (i, s) in steps.iter().enumerate().skip(usize::try_from(start).unwrap_or(usize::MAX)) {
            let step = self.is_done(i, s).and_then(|already| if already { Ok(()) } else { self.run(i, s, env) });
            if let Err(e) = step {
                if !*changed && made_temp {
                    let _ = self.base.root.remove_tree(&temp_name(self.id));
                }
                return Err(e.with_details(json!({"done": i, "steps": steps.len()})));
            }
            *changed = true;
            fault(&format!("sandbox.commit_step{i}"));
            log.write_all(&record::encode(&json!({"done": i}))).and_then(|()| log.sync_data()).map_err(|e| io_error(&e, "record a commit step"))?;
        }
        if let Some(t) = self.temp()? {
            if !t.list()?.is_empty() {
                return Err(err(ErrorCode::Io, "the commit's private directory is not empty"));
            }
            self.base.root.remove_tree(&temp_name(self.id))?;
            self.base.root.sync()?;
        }
        Ok(())
    }
}

// --- review -------------------------------------------------------------------------------------

/// A sandbox in REVIEW (§5a.3): the exclusive lock, no writer. Validate, commit or discard it;
/// dropping or closing it returns it to CLOSED.
pub struct Review {
    sb: Sandbox,
}

impl Review {
    pub fn sandbox(&self) -> &Sandbox {
        &self.sb
    }

    fn in_review(&self) -> Result<(), FcError> {
        match self.sb.meta.state {
            State::Review => Ok(()),
            s => Err(err(ErrorCode::InvalidTransition, format!("the sandbox is {}", s.as_str()))),
        }
    }

    fn set_state(&mut self, s: State) -> Result<(), FcError> {
        self.sb.meta.state = s;
        write_meta(&self.sb.dir, &self.sb.meta)
    }

    /// Validate (FC-SBCR-06): the base against what the sandbox saw, targets, devices, space,
    /// permissions and the caller's write scope.
    pub fn validate(&self, env: &dyn CommitEnv) -> Result<Validation, FcError> {
        self.in_review()?;
        let changes = self.sb.changes();
        let plan = self.sb.plan(&changes)?;
        Ok(Validation { generation: self.sb.generation(), counts: Counts::of(&changes), conflicts: self.sb.conflicts(&changes, &plan, env)? })
    }

    /// Commits the whole sandbox at `generation` (FC-SB-07): validates again, then runs the plan
    /// step by step with a commit journal. Refused with `conflict` (nothing changed, REVIEW
    /// stays); a failure after the first change leaves RECOVERY_REQUIRED, never success.
    pub fn commit(&mut self, generation: u64, env: &mut dyn CommitEnv) -> Result<CommitReport, FcError> {
        self.in_review()?;
        let current = self.sb.generation();
        if generation != current {
            return Err(err(ErrorCode::StaleGeneration, format!("the sandbox is at generation {current}, not {generation}; review it again"))
                .with_details(json!({"generation": current})));
        }
        let changes = self.sb.changes();
        let counts = Counts::of(&changes);
        let steps = self.sb.plan(&changes)?;
        let conflicts = self.sb.conflicts(&changes, &steps, env)?;
        if !conflicts.is_empty() {
            return Err(err(ErrorCode::Conflict, format!("{} conflict(s) with the base; nothing was committed", conflicts.len()))
                .with_details(json!({"conflicts": conflicts.iter().map(Conflict::to_json).collect::<Vec<_>>()})));
        }
        // The plan first, then COMMITTING: a plan without COMMITTING never began.
        let _ = self.sb.dir.unlink(&name(COMMIT));
        let mut f = self.sb.dir.create_file(&name(COMMIT), 0o600)?;
        f.write_all(&plan_line(&steps, generation, counts)).and_then(|()| f.sync_all()).map_err(|e| io_error(&e, "write the commit plan"))?;
        drop(f);
        self.sb.dir.sync()?;
        self.set_state(State::Committing)?;
        fault("sandbox.commit_planned");
        let committer =
            Committer { id: self.sb.meta.id, store_dir: &self.sb.dir, base: &self.sb.base, base_path: &self.sb.meta.base, blobs: &self.sb.blobs };
        let mut changed = false;
        let result = committer.execute(&steps, 0, env, &mut changed);
        match (result, changed) {
            (Ok(()), _) => {
                self.set_state(State::Committed)?;
                release(&self.sb.dir);
                Ok(CommitReport {
                    id: self.sb.meta.id,
                    counts,
                    steps: steps.len() as u64,
                    done: steps.len() as u64,
                    resumed: false,
                    state: State::Committed,
                })
            }
            (Err(e), false) => {
                // Nothing in the base changed: COMMITTING → REVIEW.
                let _ = self.sb.dir.unlink(&name(COMMIT));
                self.set_state(State::Review)?;
                Err(e)
            }
            (Err(e), true) => {
                self.set_state(State::RecoveryRequired)?;
                Err(e)
            }
        }
    }

    /// Discards the whole sandbox: its overlay and internal data go, the base never.
    pub fn discard(mut self) -> Result<(), FcError> {
        self.in_review()?;
        self.set_state(State::Discarded)?;
        for sub in [crate::BLOBS, STAGING, JOURNAL_DIR] {
            let d = self.sb.dir.open_dir_nofollow(&name(sub))?;
            for e in d.list()? {
                d.remove_tree(&e.name)?;
            }
            d.sync()?;
        }
        for f in [crate::INDEX, COMMIT] {
            match self.sb.dir.unlink(&name(f)) {
                Ok(()) => {}
                Err(e) if e.code == ErrorCode::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        self.sb.dir.sync()
    }

    /// Ends the review (REVIEW → CLOSED).
    pub fn close(mut self) -> Result<(), FcError> {
        self.end()
    }

    fn end(&mut self) -> Result<(), FcError> {
        if self.sb.meta.state == State::Review { self.set_state(State::Closed) } else { Ok(()) }
    }
}

impl Drop for Review {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

/// After COMMITTED the overlay content lives in the base: blobs, staging and the index go; the
/// record (state, journal, commit plan) stays until `Store::remove`. Best effort — the commit is
/// complete either way, and whatever a crash leaves here goes with the removal.
fn release(dir: &DirHandle) {
    for sub in [crate::BLOBS, STAGING] {
        if let Ok(d) = dir.open_dir_nofollow(&name(sub)) {
            for e in d.list().unwrap_or_default() {
                let _ = d.remove_tree(&e.name);
            }
            let _ = d.sync();
        }
    }
    let _ = dir.unlink(&name(crate::INDEX));
    let _ = dir.sync();
}

impl Store {
    /// Enters REVIEW (CLOSED → REVIEW): `busy` while a writer works, `recovery_required` after
    /// an interrupted commit.
    pub fn review(&self, id: SandboxId) -> Result<Review, FcError> {
        Ok(Review { sb: self.open_for(id, Purpose::Review)? })
    }

    /// Recovers an interrupted commit (`operation.recover`): resumes it to COMMITTED, or, when
    /// the base was not changed yet, returns the sandbox to CLOSED.
    pub fn recover(&self, id: SandboxId, env: &mut dyn CommitEnv) -> Result<CommitReport, FcError> {
        let dir = self.sandbox_dir(id)?;
        let mut meta: Meta = read_meta(&dir)?;
        if !matches!(meta.state, State::Committing | State::RecoveryRequired) {
            return Err(err(ErrorCode::InvalidTransition, format!("nothing to recover: the sandbox is {}", meta.state.as_str())));
        }
        let _lock = lock_file(&dir)?;
        let Some((steps, counts, done)) = read_plan(&dir)? else {
            return Err(err(ErrorCode::RecoveryRequired, "the sandbox journal is damaged; it cannot be recovered automatically"));
        };
        let base_dir = DirHandle::open(&meta.base).map_err(|e| err(ErrorCode::PolicyDenied, format!("the base directory is gone: {}", e.message)))?;
        if base_dir.identity()? != meta.base_id {
            return Err(err(ErrorCode::PolicyDenied, "the base directory was replaced by another one"));
        }
        let base = BaseFs { root: base_dir };
        let blobs = dir.open_dir_nofollow(&name(crate::BLOBS))?;
        let committer = Committer { id, store_dir: &dir, base: &base, base_path: &meta.base, blobs: &blobs };
        let temp = committer.temp()?;
        let first_done = match steps.first() {
            Some(s) => committer.is_done(0, s)?,
            None => false,
        };
        let total = steps.len() as u64;
        if done == 0 && !first_done {
            // RECOVERY_REQUIRED → REVIEW → CLOSED: the original was not changed.
            if let Some(t) = temp
                && t.list()?.is_empty()
            {
                base.root.remove_tree(&temp_name(id))?;
            }
            let _ = dir.unlink(&name(COMMIT));
            meta.state = State::Closed;
            write_meta(&dir, &meta)?;
            return Ok(CommitReport { id, counts, steps: total, done: 0, resumed: false, state: State::Closed });
        }
        meta.state = State::Committing;
        write_meta(&dir, &meta)?;
        let mut changed = false;
        match committer.execute(&steps, done, env, &mut changed) {
            Ok(()) => {
                meta.state = State::Committed;
                write_meta(&dir, &meta)?;
                release(&dir);
                Ok(CommitReport { id, counts, steps: total, done: total, resumed: true, state: State::Committed })
            }
            Err(e) => {
                meta.state = State::RecoveryRequired;
                write_meta(&dir, &meta)?;
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_round_trip() {
        let steps = vec![
            Step::MoveOut { from: b"a/b".to_vec(), tmp: 1 },
            Step::Trash { path: b"x".to_vec() },
            Step::Place { tmp: 1, to: b"c".to_vec() },
            Step::Mkdir { to: b"\xffd".to_vec(), mode: 0o750 },
            Step::Write { to: b"d/e".to_vec(), blob: 7, size: 3, mode: 0o644, mtime: -5, replace: true },
        ];
        let back: Vec<Step> = steps.iter().map(|s| Step::from_json(&s.to_json()).unwrap()).collect();
        assert_eq!(back, steps);
        assert_eq!(base_ancestors(b"a/b/c"), [b"a".to_vec(), b"a/b".to_vec()]);
        assert_eq!((depth(b""), depth(b"a"), depth(b"a/b")), (0, 1, 2));
    }
}
