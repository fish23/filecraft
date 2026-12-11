//! A sandbox session (FC.08, §5a, FC-SB-01): the panels show only the session's sandbox; F5–F8
//! and the content API change only its overlay (through `filecraft-sandbox`, which journals
//! every change); nothing outside the sandbox is reachable (FC-SB-09) and nothing is launched
//! (FC-SB-04, `Context::check`).

use std::sync::Arc;

use filecraft_model::{EntryKind, ErrorCode, FcError, Location, RawPath};
use filecraft_sandbox::{Shared, VPath, WriteOptions};
use serde_json::{Map, Value, json};

use super::{Engine, decode_hex, invalid, is_parent_row, opt_bool};
use filecraft_model::{DecisionOption, DecisionRequest, OpState, ProgressEvent};
use filecraft_ops::{CollisionPolicy, OpUi, Report};
use filecraft_vfs::Vfs;

pub(super) fn outside() -> FcError {
    filecraft_vfs::outside_sandbox()
}

/// The filesystem scope of operations in a sandbox session: no host path at all (the overlay is
/// changed through the sandbox, never through host paths).
pub(super) struct NoHost;

impl filecraft_platform::Scope for NoHost {
    fn dir(&self, _: &RawPath, _: filecraft_platform::Need) -> Result<filecraft_platform::DirHandle, FcError> {
        Err(outside())
    }

    fn entry(&self, _: &RawPath, _: filecraft_platform::EntryNeed) -> Result<(filecraft_platform::DirHandle, RawPath), FcError> {
        Err(outside())
    }

    fn restricted(&self) -> bool {
        true
    }
}

/// Every location in `v` must be this sandbox (any nesting: archive containers included).
pub(super) fn check_locations(v: &Value, id: &str) -> Result<(), FcError> {
    match v {
        Value::Object(m) => {
            match m.get("kind").and_then(Value::as_str) {
                Some("local") if m.contains_key("path") || m.contains_key("path_bytes_hex") => return Err(outside()),
                Some("sandbox") if m.get("id").and_then(Value::as_str) != Some(id) => {
                    return Err(FcError::new(ErrorCode::PolicyDenied, "not the sandbox of this session"));
                }
                _ => {}
            }
            m.values().try_for_each(|x| check_locations(x, id))
        }
        Value::Array(a) => a.iter().try_for_each(|x| check_locations(x, id)),
        _ => Ok(()),
    }
}

/// The last name of a location (what a copy is called in its destination).
fn last_name(loc: &Location) -> Option<RawPath> {
    let bytes = match loc {
        Location::Local(p) => p.as_bytes(),
        Location::Archive { entry, .. } => entry.as_bytes(),
        Location::Sandbox { rel, .. } => rel.as_bytes(),
    };
    let n = bytes.rsplit(|&b| b == b'/').find(|c| !c.is_empty())?;
    (n != b"." && n != b"..").then(|| RawPath::from_bytes(n.to_vec()))
}

/// The outcome of a batch: `completed`, `partial` or `failed`.
fn batch_state(done: usize, failed: usize) -> &'static str {
    match (done, failed) {
        (_, 0) => "completed",
        (0, _) => "failed",
        _ => "partial",
    }
}

fn failure(loc: &Location, e: &FcError) -> Value {
    json!({"source": loc.to_json(), "error": e.to_json()})
}

impl Engine {
    pub(super) fn in_sandbox(&self) -> bool {
        self.ctx.sandbox.is_some()
    }

    fn shared(&self) -> Result<Arc<Shared>, FcError> {
        self.ctx.sandbox.clone().ok_or_else(|| FcError::new(ErrorCode::UnsupportedContext, "not a sandbox session"))
    }

    /// The sandbox path of `loc`, which must be in the session's sandbox.
    fn sb_path(&self, loc: &Location) -> Result<VPath, FcError> {
        match loc {
            Location::Sandbox { id, rel } if self.ctx.sandbox.as_ref().is_some_and(|s| s.id() == *id) => VPath::from_rel(rel),
            _ => Err(outside()),
        }
    }

    fn sb_loc(&self, p: &VPath) -> Result<Location, FcError> {
        Ok(Location::Sandbox { id: self.shared()?.id(), rel: p.to_rel() })
    }

    /// `sandbox.inspect` (§5a.7, FC-SB-11/12): state, generation, quota and the commands that
    /// bring the work back to the owner.
    pub(super) fn sandbox_inspect(&self) -> Result<Value, FcError> {
        let sb = self.shared()?;
        let info = sb.with(|s| Ok(s.info()))?;
        let id = info.id.as_hex();
        Ok(json!({
            "id": id,
            "label": info.label,
            "state": info.state.as_str(),
            "generation": info.generation,
            "quota": info.quota,
            "used": info.used,
            "review_command": format!("filecraft --review {id}"),
            "diff_command": format!("filecraft-cli sandbox diff {id}"),
        }))
    }

    pub(super) fn sandbox_mkdir(&mut self, target: &Location) -> Result<Value, FcError> {
        let p = self.sb_path(target)?;
        self.shared()?.with(|s| s.create_dir(&p))?;
        self.refresh_all();
        Ok(json!({"location": target.to_json()}))
    }

    /// F8 and Shift+F8 alike: the entries disappear from the overlay (no trash: the sandbox is
    /// discarded as a whole if the change is unwanted; a commit deletes into the trash, D-18).
    pub(super) fn sandbox_remove(&mut self, sources: &[Location]) -> Result<Value, FcError> {
        let sb = self.shared()?;
        let (mut done, mut failed) = (0, Vec::new());
        for s in sources {
            match self.sb_path(s).and_then(|p| sb.with(|x| x.remove(&p))) {
                Ok(()) => done += 1,
                Err(e) => failed.push(failure(s, &e)),
            }
        }
        for tab in self.session.panels.iter_mut().flat_map(|panel| panel.tabs.iter_mut()) {
            tab.selection.clear();
        }
        self.refresh_all();
        Ok(json!({"state": batch_state(done, failed.len()), "removed": done, "failed": failed}))
    }

    pub(super) fn sandbox_rename(&mut self, p: &Map<String, Value>, source: &Location, new_name: &RawPath) -> Result<Value, FcError> {
        let from = self.sb_path(source)?;
        let (parent, _) = from.split().ok_or_else(|| invalid("the sandbox root cannot be renamed"))?;
        let to = parent.join(new_name.as_bytes())?;
        self.shared()?.with(|s| s.rename(&from, &to))?;
        self.refresh_all();
        if p.get("source").is_none() {
            let tab = self.tab_mut(p)?;
            if tab.entries.iter().any(|e| &e.name == new_name) {
                tab.cursor = Some(new_name.clone());
            }
        }
        Ok(json!({"location": self.sb_loc(&to)?.to_json()}))
    }

    /// F5/F6 with the sandbox as destination: sources in the sandbox or in an archive inside it.
    /// A move inside the sandbox is a rename (metadata only for directories, O-SB-04); a copy
    /// streams files into the overlay. In an interactive session it is an operation of the
    /// queue and a collision asks (`ask`, the dialog); otherwise it runs at once.
    pub(super) fn sandbox_transfer(
        &mut self,
        sources: &[Location],
        dest: &Location,
        policy: filecraft_ops::CollisionPolicy,
        moving: bool,
    ) -> Result<Value, FcError> {
        let job = SbCopy { shared: self.shared()?, vfs: self.vfs.clone(), sources: sources.to_vec(), dest: self.sb_path(dest)?, policy, moving };
        if self.vfs.stat(dest)?.kind != EntryKind::Dir {
            return Err(FcError::new(ErrorCode::NotADirectory, "the destination is not a directory"));
        }
        if self.listing.is_some() {
            let f: crate::queue::JobFn = Box::new(move |ui| Ok(job.run(ui)));
            let id = self.operations.submit_job(if moving { "move" } else { "copy" }, Vec::new(), std::path::PathBuf::new(), f);
            return Ok(json!({"accepted": true, "operation_id": id}));
        }
        let report = job.run(&mut super::NonInteractive);
        if moving {
            for tab in self.session.panels.iter_mut().flat_map(|panel| panel.tabs.iter_mut()) {
                tab.selection.clear();
            }
        }
        self.refresh_all();
        Ok(super::report_json(&report))
    }

    /// `file.write` into the overlay (`mode`: `create` or `overwrite`).
    pub(super) fn sandbox_file_write(&mut self, p: &Map<String, Value>, loc: &Location) -> Result<Value, FcError> {
        let path = self.sb_path(loc)?;
        let overwrite = match p.get("mode").and_then(Value::as_str).unwrap_or("create") {
            "create" => false,
            "overwrite" => true,
            other => return Err(invalid(format!("mode must be create or overwrite, not {other}"))),
        };
        let data = match (p.get("text").and_then(Value::as_str), p.get("bytes_hex").and_then(Value::as_str)) {
            (Some(t), None) => t.as_bytes().to_vec(),
            (None, Some(hx)) => decode_hex(hx).ok_or_else(|| invalid("bytes_hex: not hex"))?,
            (None, None) => Vec::new(),
            _ => return Err(invalid("give text or bytes_hex, not both")),
        };
        if data.len() > 1 << 20 {
            return Err(invalid("at most 1 MiB per call; larger files arrive with streamed writes"));
        }
        let _ = opt_bool(p, "direct")?;
        let sb = self.shared()?;
        let existing = sb.with(|s| s.stat(&path)).ok();
        match (&existing, overwrite) {
            (Some(_), false) => return Err(FcError::new(ErrorCode::AlreadyExists, "the file exists; use mode overwrite")),
            (None, true) => return Err(FcError::new(ErrorCode::NotFound, "nothing to overwrite; use mode create")),
            (Some(e), true) if e.kind != EntryKind::File => return Err(invalid("only a regular file can be overwritten")),
            _ => {}
        }
        let opts = WriteOptions { replace: overwrite, size_hint: Some(data.len() as u64), ..WriteOptions::default() };
        sb.with(|s| s.write_file(&path, &mut &data[..], &opts))?;
        self.refresh_all();
        Ok(json!({"written": data.len(), "location": loc.to_json()}))
    }

    /// `file.write_begin` into the overlay: a [`filecraft_sandbox::Staged`] write (invisible
    /// until committed, within the quota); `expected` is checked at begin and at commit.
    pub(super) fn sandbox_write_begin(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let loc = Location::from_json(p.get("location").ok_or_else(|| invalid("location required"))?)?;
        let path = self.sb_path(&loc)?;
        let overwrite = match p.get("mode").and_then(Value::as_str).unwrap_or("create") {
            "create" => false,
            "overwrite" => true,
            other => return Err(invalid(format!("mode must be create or overwrite, not {other}"))),
        };
        let sb = self.shared()?;
        let existing = sb.with(|s| s.stat(&path)).ok();
        match (&existing, overwrite) {
            (None, true) => return Err(FcError::new(ErrorCode::NotFound, "nothing to overwrite; use mode create")),
            (Some(e), true) if e.kind != EntryKind::File => return Err(invalid("only a regular file can be overwritten")),
            _ => {}
        }
        let expected = p.get("expected").cloned();
        if let Some(exp) = &expected {
            check_expected(existing.as_ref(), exp)?;
        }
        if self.sb_writes.len() >= 16 {
            return Err(FcError::new(ErrorCode::Busy, "too many open writes"));
        }
        let staged = sb.with(|s| s.begin_write(&path, &WriteOptions { replace: overwrite, ..WriteOptions::default() }))?;
        let handle = format!("s{}-{}", std::process::id(), super::RENAME_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        self.sb_writes.insert(handle.clone(), (staged, expected));
        Ok(json!({"handle": handle}))
    }

    pub(super) fn sandbox_write_chunk(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let h = p.get("handle").and_then(Value::as_str).ok_or_else(|| invalid("handle required"))?;
        let data = match (p.get("text").and_then(Value::as_str), p.get("bytes_hex").and_then(Value::as_str)) {
            (Some(t), None) => t.as_bytes().to_vec(),
            (None, Some(hx)) => decode_hex(hx).ok_or_else(|| invalid("bytes_hex: not hex"))?,
            (None, None) => Vec::new(),
            _ => return Err(invalid("give text or bytes_hex, not both")),
        };
        if data.len() > 1 << 20 {
            return Err(invalid("at most 1 MiB per chunk"));
        }
        let (w, _) = self.sb_writes.get_mut(h).ok_or_else(|| FcError::new(ErrorCode::NotFound, "no such write"))?;
        if let Err(e) = std::io::Write::write_all(w, &data) {
            let err = w.error().cloned().unwrap_or_else(|| filecraft_platform::io_error(&e, "write"));
            self.sb_writes.remove(h);
            return Err(err);
        }
        Ok(json!({"written": w.written()}))
    }

    pub(super) fn sandbox_write_commit(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let h = p.get("handle").and_then(Value::as_str).ok_or_else(|| invalid("handle required"))?;
        let (w, expected) = self.sb_writes.remove(h).ok_or_else(|| FcError::new(ErrorCode::NotFound, "no such write"))?;
        let sb = self.shared()?;
        let loc = self.sb_loc(w.path())?;
        if let Some(exp) = &expected {
            let path = w.path().clone();
            check_expected(sb.with(|s| s.stat(&path)).ok().as_ref(), exp)?;
        }
        let written = sb.with(|s| s.commit_write(w))?;
        self.refresh_all();
        Ok(json!({"written": written, "location": loc.to_json()}))
    }

    /// Alt+F5 in a sandbox: packs sandbox entries into a new ZIP or TAR.GZ in the overlay,
    /// written as one streamed write (nothing visible before it is complete; within the quota).
    pub(super) fn sandbox_pack(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let sources = self.copy_sources(p)?;
        for s in &sources {
            self.sb_path(s)?;
        }
        let dest = self.sb_path(&self.dest_dir(p)?)?;
        let name = super::raw_field(p, "name")?;
        let format = match p.get("format").and_then(Value::as_str) {
            Some(f) => filecraft_vfs::PackFormat::parse(f).ok_or_else(|| invalid(format!("unknown format {f} (zip, tar.gz)")))?,
            None => filecraft_vfs::PackFormat::for_name(name.as_bytes())
                .ok_or_else(|| invalid("give format, or a name ending in .zip, .tar.gz or .tgz"))?,
        };
        let target = dest.join(name.as_bytes())?;
        let sb = self.shared()?;
        if sb.with(|s| s.stat(&target)).is_ok() {
            return Err(FcError::new(ErrorCode::AlreadyExists, "the archive already exists"));
        }
        let (vfs, out) = (self.vfs.clone(), self.sb_loc(&target)?);
        let run = move |ui: &mut dyn OpUi| -> Result<Report, FcError> {
            let staged = sb.with(|s| s.begin_write(&target, &WriteOptions::default()))?;
            let (wr, located, finished) = filecraft_vfs::pack_locations(&vfs, &sources, staged, format, &mut super::UiCtl { ui })?;
            if let Some(staged) = finished {
                sb.with(|s| s.commit_write(staged))?;
            }
            let mut report = super::write_report(wr);
            if !located.is_empty() && report.state == OpState::Completed {
                report.state = OpState::Partial;
            }
            report.located = located;
            Ok(report)
        };
        if self.listing.is_some() {
            let f: crate::queue::JobFn = Box::new(move |ui| run(ui));
            let id = self.operations.submit_job("pack", Vec::new(), std::path::PathBuf::new(), f);
            return Ok(json!({"accepted": true, "operation_id": id}));
        }
        let report = run(&mut super::NonInteractive)?;
        self.refresh_all();
        let mut v = super::report_json(&report);
        v["location"] = out.to_json();
        Ok(v)
    }

    /// Alt+F9 in a sandbox: unpacks an archive of the sandbox into the overlay (optionally into
    /// a new subdirectory named after it), as F5 of its top entries.
    pub(super) fn sandbox_unpack(&mut self, p: &Map<String, Value>, source: Location) -> Result<Value, FcError> {
        let src = self.sb_path(&source)?;
        let (_, name) = src.split().ok_or_else(|| invalid("not an archive"))?;
        let format = filecraft_vfs::archive_format(name).ok_or_else(|| invalid("not a ZIP, TAR or TAR.GZ archive"))?;
        let mut dest = self.sb_path(&self.dest_dir(p)?)?;
        if opt_bool(p, "subdir")?.unwrap_or(false) {
            let cut = match format {
                filecraft_vfs::ArchiveFormat::TarGz if name.to_ascii_lowercase().ends_with(b".tar.gz") => 7,
                _ => name.len() - name.iter().rposition(|&b| b == b'.').unwrap_or(name.len()),
            };
            dest = dest.join(&name[..name.len() - cut])?;
            let sb = self.shared()?;
            if sb.with(|s| s.stat(&dest)).is_err() {
                sb.with(|s| s.create_dir(&dest))?;
            }
        }
        let interactive = self.listing.is_some();
        let policy = match p.get("on_collision").and_then(Value::as_str).unwrap_or(if interactive { "ask" } else { "fail" }) {
            "ask" if !interactive => return Err(invalid("on_collision=ask needs an interactive frontend")),
            s => CollisionPolicy::parse(s).ok_or_else(|| invalid(format!("unknown on_collision {s}")))?,
        };
        let root = Location::Archive { container: Box::new(source), entry: RawPath::from_bytes(b"/".to_vec()) };
        let mut entries = Vec::new();
        for e in self.vfs.list(&root)? {
            if !is_parent_row(&e.name) {
                entries.push(self.vfs.child(&root, &e.name)?);
            }
        }
        let dest = self.sb_loc(&dest)?;
        self.sandbox_transfer(&entries, &dest, policy, false)
    }

    /// Multi-Rename in a sandbox: the whole batch is one change of the sandbox (one journal
    /// record), so a swap or a cycle needs no temporary names and there is nothing half done.
    pub(super) fn sandbox_rename_apply(&mut self, dir: VPath, pairs: Vec<(RawPath, RawPath)>) -> Result<Value, FcError> {
        let full = pairs.iter().map(|(o, n)| Ok((dir.join(o.as_bytes())?, dir.join(n.as_bytes())?))).collect::<Result<Vec<_>, FcError>>()?;
        self.shared()?.with(|s| s.rename_batch(&full))?;
        *self.last_rename.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((super::RenameDir::Sandbox(dir), pairs.clone()));
        self.refresh_all();
        Ok(json!({
            "state": "completed",
            "renamed": pairs.iter().map(|(o, n)| json!({"old": o.display_lossy(), "new": n.display_lossy()})).collect::<Vec<_>>(),
        }))
    }

    /// A location typed in a sandbox session: a path inside the sandbox (`/` is its root).
    pub(super) fn sandbox_user_location(&self, text: &str) -> Result<Location, FcError> {
        let t = text.trim_start_matches('/').trim_end_matches('/');
        self.sb_loc(&VPath::parse(t.as_bytes())?)
    }

    /// How a sandbox location is shown: as a path inside the sandbox.
    pub(super) fn sandbox_display(rel: &RawPath) -> String {
        match rel.as_bytes() {
            b"." => "/".to_owned(),
            _ => format!("/{}", rel.display_lossy()),
        }
    }
}

/// F5/F6 into the session's sandbox, runnable as a queue job.
pub(super) struct SbCopy {
    pub shared: Arc<Shared>,
    pub vfs: Arc<Vfs>,
    pub sources: Vec<Location>,
    pub dest: VPath,
    pub policy: CollisionPolicy,
    pub moving: bool,
}

/// What a collision in a sandbox can be answered with (the conditional variants of the local
/// dialog need facts a sandbox copy does not gather yet).
const SB_OPTIONS: &[(&str, &str)] = &[("overwrite", "Overwrite"), ("skip", "Skip"), ("cancel", "Cancel")];

enum Then {
    Go { replace: bool },
    Skip,
    Fail(FcError),
    Cancel,
}

impl SbCopy {
    fn loc(&self, p: &VPath) -> Location {
        Location::Sandbox { id: self.shared.id(), rel: p.to_rel() }
    }

    /// What to do about an existing `target` (a directory is never replaced).
    fn decide(&self, target: &VPath, existing_dir: bool, rule: &mut Option<CollisionPolicy>, asked: &mut u64, ui: &mut dyn OpUi) -> Then {
        let exists = || FcError::new(ErrorCode::AlreadyExists, format!("{} exists in the destination", String::from_utf8_lossy(target.as_bytes())));
        let chosen = match rule.unwrap_or(self.policy) {
            CollisionPolicy::Ask => {
                *asked += 1;
                let req = DecisionRequest {
                    id: *asked,
                    operation_id: None,
                    kind: "collision".into(),
                    message: "The target already exists in the sandbox.".into(),
                    subject: Some(self.loc(target)),
                    options: SB_OPTIONS.iter().map(|(id, label)| DecisionOption::new(id, label)).collect(),
                    apply_to_rest: true,
                };
                let answer = ui.decide(&req);
                if !req.accepts(&answer) || answer.option == "cancel" {
                    return Then::Cancel;
                }
                let Some(p) = CollisionPolicy::parse(&answer.option) else { return Then::Cancel };
                if answer.apply_to_rest {
                    *rule = Some(p);
                }
                p
            }
            p => p,
        };
        match chosen {
            CollisionPolicy::Skip => Then::Skip,
            CollisionPolicy::Overwrite if !existing_dir => Then::Go { replace: true },
            _ => Then::Fail(exists()),
        }
    }

    pub fn run(&self, ui: &mut dyn OpUi) -> Report {
        let mut report = Report { state: OpState::Completed, copied: 0, skipped: 0, failed: Vec::new(), located: Vec::new() };
        let (mut rule, mut asked) = (None, 0u64);
        let total = self.sources.len() as u64;
        for (i, src) in self.sources.iter().enumerate() {
            if ui.cancelled() {
                report.state = OpState::Cancelled;
                return report;
            }
            ui.progress(&ProgressEvent { operation_id: 0, done_bytes: 0, total_bytes: None, done_items: i as u64, total_items: Some(total) });
            let then = (|| -> Result<Then, FcError> {
                let name = last_name(src).ok_or_else(|| invalid("a source without a name"))?;
                let target = self.dest.join(name.as_bytes())?;
                if let Location::Sandbox { rel, .. } = src
                    && target.is_within(&VPath::from_rel(rel)?)
                {
                    return Err(invalid("cannot copy or move a directory into itself"));
                }
                Ok(match self.shared.with(|s| s.stat(&target)) {
                    Ok(e) => self.decide(&target, e.kind == EntryKind::Dir, &mut rule, &mut asked, ui),
                    Err(_) => Then::Go { replace: false },
                })
            })();
            let result = match then {
                Err(e) | Ok(Then::Fail(e)) => Err(e),
                Ok(Then::Skip) => {
                    report.skipped += 1;
                    continue;
                }
                Ok(Then::Cancel) => {
                    report.state = OpState::Cancelled;
                    return report;
                }
                Ok(Then::Go { replace }) => self.one(src, replace),
            };
            match result {
                Ok(()) => report.copied += 1,
                Err(e) => report.located.push((src.clone(), e)),
            }
        }
        report.state = match (report.copied, report.located.len()) {
            (_, 0) => OpState::Completed,
            (0, _) if report.skipped == 0 => OpState::Failed,
            _ => OpState::Partial,
        };
        report
    }

    fn one(&self, src: &Location, replace: bool) -> Result<(), FcError> {
        let name = last_name(src).ok_or_else(|| invalid("a source without a name"))?;
        let target = self.dest.join(name.as_bytes())?;
        if self.moving {
            let from = match src {
                Location::Sandbox { rel, .. } => VPath::from_rel(rel)?,
                _ => return Err(FcError::new(ErrorCode::Unsupported, "archives are read-only; copy entries out with F5 (FC-VFS-04)")),
            };
            if replace {
                self.shared.with(|s| s.remove(&target))?;
            }
            self.shared.with(|s| s.rename(&from, &target))
        } else {
            copy_into(&self.vfs, &self.shared, src, &target, replace)
        }
    }
}

/// Copies `src` (a sandbox entry or an archive entry, a directory with everything below it) to
/// `target` in the overlay; files stream with their size reserved up front (§5a.5).
pub(super) fn copy_into(vfs: &Vfs, sb: &Shared, src: &Location, target: &VPath, replace: bool) -> Result<(), FcError> {
    let e = vfs.stat(src)?;
    match e.kind {
        EntryKind::Dir => {
            sb.with(|s| s.create_dir(target))?;
            for child in vfs.list(src)? {
                if is_parent_row(&child.name) {
                    continue;
                }
                let from = vfs.child(src, &child.name)?;
                copy_into(vfs, sb, &from, &target.join(child.name.as_bytes())?, false)?;
            }
            Ok(())
        }
        EntryKind::File => {
            let opts = WriteOptions { mode: e.mode.known().unwrap_or(0o644), mtime_ns: e.modified_ns.known(), replace, size_hint: e.size.known() };
            // The data is read outside the sandbox lock: a streamed write, committed at the end.
            let mut staged = sb.with(|s| s.begin_write(target, &opts))?;
            vfs.with_reader(src, u64::MAX, &mut |r| {
                std::io::copy(r, &mut staged)
                    .map(|_| ())
                    .map_err(|e| staged.error().cloned().unwrap_or_else(|| filecraft_platform::io_error(&e, "write into the sandbox")))
            })?;
            sb.with(|s| s.commit_write(staged)).map(|_| ())
        }
        EntryKind::Symlink | EntryKind::Other => {
            Err(FcError::new(ErrorCode::Unsupported, "symbolic links and special files are not copied into a sandbox"))
        }
    }
}

/// `expected` (size, modified_ns) against an entry of the sandbox.
fn check_expected(now: Option<&filecraft_model::Entry>, exp: &Value) -> Result<(), FcError> {
    let Some(e) = now else { return Err(FcError::new(ErrorCode::NotFound, "the file is gone (expected does not match)")) };
    let size_ok = exp["size"].as_u64().is_none_or(|s| e.size.known() == Some(s));
    let time_ok = exp["modified_ns"].as_i64().is_none_or(|t| e.modified_ns.known() == Some(i128::from(t)));
    if size_ok && time_ok {
        Ok(())
    } else {
        Err(FcError::new(ErrorCode::StaleGeneration, "the file changed since it was read (expected does not match)"))
    }
}
