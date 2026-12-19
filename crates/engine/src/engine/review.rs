//! Change Review (FC.10 step 1, §5a.6, FC-SBCR-01/02/04/07/08): the owner looks at one sandbox.
//! The left panel is the live ORIGINAL (the base), the right one the SANDBOX (its merged view,
//! read from a consistent read-only snapshot); both are read-only, navigation follows the
//! relative path and never leaves the two roots, and the earlier panels come back when the
//! review ends. The review changes no file: commit and discard are the owner's explicit
//! `sandbox.*` commands for the whole sandbox, and they end the review.

use filecraft_model::{ErrorCode, FcError, Location, RawPath, SandboxId};
use filecraft_sandbox::{Mode, Shared, VPath};
use serde_json::{Map, Value, json};

use super::{Engine, invalid};
use crate::catalog::{CommandSpec, Scope};
use crate::session::{Pending, Session, Side, Tab};

/// What a review remembers: the sandbox, its base, the filter and the panels it replaced.
pub(super) struct State {
    id: SandboxId,
    base: RawPath,
    pub(super) filter: &'static str,
    saved: Session,
}

/// A sandbox read and locked for a review, not shown yet.
pub struct ReviewReady {
    id: SandboxId,
    info: filecraft_sandbox::Info,
    snapshot: std::sync::Arc<Shared>,
}

/// Commands that would change the panels' shape or the saved session; they are not available
/// while the two fixed panels are shown (the file-changing ones are stopped by their scope).
const DENIED: [&str; 7] = ["panel.swap", "panel.sync_set", "tab.open", "tab.close", "tab.reorder", "session.save", "session.restore"];

fn denied(why: &str) -> FcError {
    FcError::new(ErrorCode::PolicyDenied, why)
}

fn other(side: Side) -> Side {
    if side == Side::Left { Side::Right } else { Side::Left }
}

/// `base/rel` as a host path.
fn base_join(base: &RawPath, rel: &VPath) -> RawPath {
    let mut b = base.as_bytes().to_vec();
    for c in rel.components() {
        if b.last() != Some(&b'/') {
            b.push(b'/');
        }
        b.extend_from_slice(c);
    }
    RawPath::from_bytes(b)
}

/// The path of `path` below `base`, if it is below it (component-wise, no `..`).
fn below(base: &RawPath, path: &[u8]) -> Option<VPath> {
    let b = base.as_bytes();
    let b = b.strip_suffix(b"/").filter(|s| !s.is_empty()).unwrap_or(b);
    let rest = path.strip_prefix(b)?;
    if !rest.is_empty() && !rest.starts_with(b"/") && b != b"/" {
        return None;
    }
    let rest = rest.strip_prefix(b"/").unwrap_or(rest);
    if rest.split(|&c| c == b'/').any(|c| c == b"..") {
        return None;
    }
    let rest: Vec<u8> = rest.split(|&c| c == b'/').filter(|c| !c.is_empty() && *c != b".").collect::<Vec<_>>().join(&b'/');
    if rest.is_empty() { Some(VPath::root()) } else { VPath::parse(&rest).ok() }
}

impl Engine {
    /// Whether a review is open, and of which sandbox.
    pub fn reviewing(&self) -> Option<SandboxId> {
        self.review.as_ref().map(|r| r.id)
    }

    /// `review.open` (FC-SBCR-01/08): the owner's panels become ORIGINAL | SANDBOX. A sandbox
    /// with a working agent is `busy`: nothing changes, the frontend waits and asks again.
    pub(super) fn review_open(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let ready = self.review_open_task(p)?()?;
        self.review_open_ready(ready)
    }

    /// The part of opening a review that reads the sandbox's index (a large one takes a while),
    /// for a worker; the rights are checked here (FC-SBCR-09).
    pub fn review_open_task(&self, p: &Map<String, Value>) -> Result<impl FnOnce() -> Result<ReviewReady, FcError> + Send + 'static, FcError> {
        let store = self.store()?;
        let id = self.owned(&store, p)?;
        if self.review.is_some() {
            return Err(FcError::new(ErrorCode::InvalidTransition, "a review is already open"));
        }
        Ok(move || {
            // A consistent generation and no writer: entering REVIEW takes the exclusive lock.
            store.review(id)?.close()?;
            let info = store.info(id)?;
            let snapshot = Shared::new(store.open_sandbox(id, Mode::Read)?);
            Ok(ReviewReady { id, info, snapshot })
        })
    }

    /// Shows the two panels of a review a worker got ready.
    pub fn review_open_ready(&mut self, ready: ReviewReady) -> Result<Value, FcError> {
        let ReviewReady { id, info, snapshot } = ready;
        if self.review.is_some() {
            return Err(FcError::new(ErrorCode::InvalidTransition, "a review is already open"));
        }
        self.looked_at = None; // its snapshot gives way to the review's
        self.vfs.set_review(Some(snapshot));
        let fresh = Session::default();
        let saved = std::mem::replace(&mut self.session, fresh);
        let root = Location::Sandbox { id, rel: VPath::root().to_rel() };
        let shown = [(Side::Left, Location::Local(info.base.clone())), (Side::Right, root)];
        for (side, loc) in shown {
            let mut q = Map::new();
            q.insert("target".into(), json!({"panel": side.as_str()}));
            if let Err(e) = self.navigate(&q, loc, None, true) {
                self.review_restore(saved);
                return Err(e);
            }
        }
        self.review = Some(State { id, base: info.base.clone(), filter: "all", saved });
        Ok(
            json!({"id": id.as_hex(), "filter": "all", "base": Location::Local(info.base.clone()).to_json(), "sandbox": super::sandbox::inspect_json(&info)}),
        )
    }

    /// Puts the earlier panels back and releases the snapshot.
    fn review_restore(&mut self, saved: Session) {
        let review = std::mem::replace(&mut self.session, saved);
        for panel in review.panels {
            for t in panel.tabs {
                if let (Some(w), Some(id)) = (&self.watcher, t.watch) {
                    w.unwatch(id);
                }
            }
        }
        self.vfs.set_review(None);
        self.refresh_all();
    }

    /// `review.close` (FC-SBCR-02): the panels and tabs of before are back.
    pub(super) fn review_close(&mut self) -> Result<Value, FcError> {
        let state = self.review.take().ok_or_else(|| FcError::new(ErrorCode::InvalidTransition, "no review is open"))?;
        self.review_restore(state.saved);
        Ok(json!({}))
    }

    /// The review of `id` ends with its commit or discard; the base changed, so the panels
    /// listed again. `true` when there was such a review.
    pub(super) fn review_ended(&mut self, id: SandboxId) -> bool {
        if self.review.as_ref().is_none_or(|r| r.id != id) {
            return false;
        }
        let _ = self.review_close();
        true
    }

    /// `review.filter_set` (FC-SBCR-04): `all` or `changes`.
    pub(super) fn review_filter_set(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let filter = match p.get("filter").and_then(Value::as_str) {
            Some("all") => "all",
            Some("changes") => "changes",
            _ => return Err(invalid("filter must be all or changes")),
        };
        let state = self.review.as_mut().ok_or_else(|| FcError::new(ErrorCode::InvalidTransition, "no review is open"))?;
        state.filter = filter;
        Ok(json!({"filter": filter}))
    }

    /// The filter of the open review, else `fallback`.
    pub(super) fn review_filter(&self, fallback: &'static str) -> &'static str {
        self.review.as_ref().map_or(fallback, |r| r.filter)
    }

    /// What a review allows (§5a.7): no command that changes files or panels, no launching, and
    /// no location outside the base and this sandbox (FC-SBCR-01/02). The owner's `sandbox.*`
    /// commands stay: validate, commit and discard are for the whole sandbox.
    pub(super) fn review_gate(&self, spec: &CommandSpec, params: &Value) -> Result<(), FcError> {
        let Some(r) = &self.review else { return Ok(()) };
        if matches!(spec.scope, Scope::Write | Scope::Launch) || DENIED.contains(&spec.id) {
            return Err(denied("a review is read-only: both panels only show"));
        }
        r.confine(params)
    }

    /// `loc` is the base or the sandbox root of the open review: there is no parent to go to.
    pub(super) fn review_at_root(&self, loc: &Location) -> bool {
        let Some(r) = &self.review else { return false };
        match loc {
            Location::Local(raw) => below(&r.base, raw.as_bytes()).is_some_and(|v| v.is_root()),
            Location::Sandbox { rel, .. } => VPath::from_rel(rel).is_ok_and(|v| v.is_root()),
            Location::Archive { .. } | Location::Git(_) => false,
        }
    }

    /// FC-SBCR-02: the other panel follows by relative path. A counterpart that does not exist
    /// is shown as such (empty, marked); nothing is created.
    pub(super) fn review_mirror(&mut self, side: Side, loc: &Location) {
        let Some(r) = &self.review else { return };
        let target = match (side, loc) {
            (Side::Right, Location::Sandbox { id, rel }) if *id == r.id => VPath::from_rel(rel).ok().map(|v| Location::Local(base_join(&r.base, &v))),
            (Side::Left, Location::Local(raw)) => below(&r.base, raw.as_bytes()).map(|v| Location::Sandbox { id: r.id, rel: v.to_rel() }),
            _ => None,
        };
        let Some(target) = target else { return };
        let (to, i) = (other(side), self.session.panels[other(side).index()].active_tab);
        if self.listing.is_some() {
            let mut pending = Pending::navigation(None, true);
            pending.mirror = true;
            self.start_listing(to, i, vec![target], pending);
            return;
        }
        match self.vfs.list(&target) {
            Ok(entries) => {
                let tab = &mut self.session.panels[to.index()].tabs[i];
                tab.push_history(target.clone());
                tab.set_listing(target, entries, false);
            }
            Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::NotADirectory) => {
                self.session.panels[to.index()].tabs[i].show_missing(target);
            }
            Err(_) => {}
        }
    }
}

impl State {
    /// Every location in `params` is below the base or in this sandbox.
    fn confine(&self, v: &Value) -> Result<(), FcError> {
        match v {
            Value::Object(m) => {
                match m.get("kind").and_then(Value::as_str) {
                    Some("sandbox") if m.get("id").and_then(Value::as_str) != Some(self.id.as_hex().as_str()) => {
                        return Err(denied("not the sandbox under review"));
                    }
                    Some("local") => {
                        let loc = Location::from_json(v).map_err(|_| denied("a location that cannot be checked"))?;
                        if let Location::Local(raw) = loc
                            && below(&self.base, raw.as_bytes()).is_none()
                        {
                            return Err(denied("outside the two roots of the review"));
                        }
                    }
                    _ => {}
                }
                m.values().try_for_each(|x| self.confine(x))
            }
            Value::Array(a) => a.iter().try_for_each(|x| self.confine(x)),
            _ => Ok(()),
        }
    }
}

impl Tab {
    /// The counterpart of a review does not exist: an empty listing, marked, nothing created.
    pub fn show_missing(&mut self, location: Location) {
        self.push_history(location.clone());
        self.set_listing(location, Vec::new(), false);
        self.missing = true;
    }
}
