//! Diff, Validate, Commit and Discard (§5a.3, §5a.6, FC-SB-06/07, SB-T06/T07).
//!
//! RED scaffold: the API of FC.08 step 4; every call answers `unimplemented`.

use filecraft_model::{EntryKind, ErrorCode, FcError, RawPath, SandboxId};
use serde_json::Value;

use crate::{Sandbox, Store, VPath};

fn todo() -> FcError {
    FcError::new(ErrorCode::Unimplemented, "FC.08 step 4")
}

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
    pub state: crate::State,
}

impl Sandbox {
    /// The resulting changes against the base, computed from the index (not from the journal
    /// and not from rows on screen): create→delete cancels, chains of renames compose.
    pub fn diff(&self, filter: Filter, offset: u64, limit: u64) -> Result<DiffPage, FcError> {
        let _ = (filter, offset, limit);
        Err(todo())
    }

    /// The journal (history of operations, not the diff): `(total, records)`; each record has
    /// `g`, `op`, `t` and its paths as text (`p`, `from`, `to`, or `pairs`).
    pub fn journal(&self, offset: u64, limit: u64) -> Result<(u64, Vec<Value>), FcError> {
        let _ = (offset, limit);
        Err(todo())
    }
}

/// A sandbox in REVIEW (§5a.3): the exclusive lock, no writer. Validate, commit or discard it;
/// dropping or closing it returns it to CLOSED.
pub struct Review {
    _sb: Sandbox,
}

impl Review {
    pub fn sandbox(&self) -> &Sandbox {
        &self._sb
    }

    /// Validate (FC-SBCR-06): the base against what the sandbox saw, targets, devices, space,
    /// permissions and the caller's write scope.
    pub fn validate(&self, env: &dyn CommitEnv) -> Result<Validation, FcError> {
        let _ = env;
        Err(todo())
    }

    /// Commits the whole sandbox at `generation` (FC-SB-07): validates again, then runs the plan
    /// step by step with a commit journal. Refused with `conflict` (nothing changed, REVIEW
    /// stays); a failure after the first change leaves RECOVERY_REQUIRED, never success.
    pub fn commit(&mut self, generation: u64, env: &mut dyn CommitEnv) -> Result<CommitReport, FcError> {
        let _ = (generation, env);
        Err(todo())
    }

    /// Discards the whole sandbox: its overlay and internal data go, the base never.
    pub fn discard(self) -> Result<(), FcError> {
        Err(todo())
    }

    /// Ends the review (REVIEW → CLOSED).
    pub fn close(self) -> Result<(), FcError> {
        Err(todo())
    }
}

impl Store {
    /// Enters REVIEW (CLOSED → REVIEW): `busy` while a writer works, `recovery_required` after
    /// an interrupted commit.
    pub fn review(&self, id: SandboxId) -> Result<Review, FcError> {
        let _ = id;
        Err(todo())
    }

    /// Recovers an interrupted commit (`operation.recover`): resumes it to COMMITTED, or, when
    /// the base was not changed yet, returns the sandbox to CLOSED.
    pub fn recover(&self, id: SandboxId, env: &mut dyn CommitEnv) -> Result<CommitReport, FcError> {
        let _ = (id, env);
        Err(todo())
    }
}
