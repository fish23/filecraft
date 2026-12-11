//! A sandbox session (FC.08, §5a, FC-SB-01): the panels show only the session's sandbox; F5–F8
//! and the content API change only its overlay (through `filecraft-sandbox`, which journals
//! every change); nothing outside the sandbox is reachable (FC-SB-09) and nothing is launched
//! (FC-SB-04, `Context::check`).

use std::sync::Arc;

use filecraft_model::{EntryKind, ErrorCode, FcError, Location, RawPath};
use filecraft_sandbox::{Shared, VPath, WriteOptions};
use serde_json::{Map, Value, json};

use super::{Engine, decode_hex, invalid, is_parent_row, opt_bool};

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
    /// streams files into the overlay. A collision follows `on_collision` (`skip`, `overwrite`
    /// for files); otherwise it fails for that source (no collision dialog yet, step 3b).
    pub(super) fn sandbox_transfer(
        &mut self,
        sources: &[Location],
        dest: &Location,
        policy: filecraft_ops::CollisionPolicy,
        moving: bool,
    ) -> Result<Value, FcError> {
        let sb = self.shared()?;
        let dest_dir = self.sb_path(dest)?;
        if self.vfs.stat(dest)?.kind != EntryKind::Dir {
            return Err(FcError::new(ErrorCode::NotADirectory, "the destination is not a directory"));
        }
        let (mut done, mut skipped, mut failed) = (0, 0, Vec::new());
        for src in sources {
            let result = (|| -> Result<bool, FcError> {
                let name = last_name(src).ok_or_else(|| invalid("a source without a name"))?;
                let target = dest_dir.join(name.as_bytes())?;
                if let Location::Sandbox { .. } = src
                    && target.is_within(&self.sb_path(src)?)
                {
                    return Err(invalid("cannot copy or move a directory into itself"));
                }
                let mut replace = false;
                if let Ok(existing) = sb.with(|s| s.stat(&target)) {
                    match policy {
                        filecraft_ops::CollisionPolicy::Skip => return Ok(false),
                        filecraft_ops::CollisionPolicy::Overwrite if existing.kind != EntryKind::Dir => replace = true,
                        _ => return Err(FcError::new(ErrorCode::AlreadyExists, format!("{} exists in the destination", name.display_lossy()))),
                    }
                }
                if moving {
                    let from = match src {
                        Location::Sandbox { .. } => self.sb_path(src)?,
                        _ => return Err(FcError::new(ErrorCode::Unsupported, "archives are read-only; copy entries out with F5 (FC-VFS-04)")),
                    };
                    if replace {
                        sb.with(|s| s.remove(&target))?;
                    }
                    sb.with(|s| s.rename(&from, &target))?;
                } else {
                    self.copy_into(&sb, src, &target, replace)?;
                }
                Ok(true)
            })();
            match result {
                Ok(true) => done += 1,
                Ok(false) => skipped += 1,
                Err(e) => failed.push(failure(src, &e)),
            }
        }
        if moving {
            for tab in self.session.panels.iter_mut().flat_map(|panel| panel.tabs.iter_mut()) {
                tab.selection.clear();
            }
        }
        self.refresh_all();
        Ok(json!({"state": batch_state(done, failed.len()), "copied": done, "skipped": skipped, "failed": failed}))
    }

    /// Copies `src` (a sandbox entry or an archive entry, a directory with everything below it)
    /// to `target` in the overlay; files stream with their size reserved up front (§5a.5).
    fn copy_into(&self, sb: &Shared, src: &Location, target: &VPath, replace: bool) -> Result<(), FcError> {
        let e = self.vfs.stat(src)?;
        match e.kind {
            EntryKind::Dir => {
                sb.with(|s| s.create_dir(target))?;
                for child in self.vfs.list(src)? {
                    if is_parent_row(&child.name) {
                        continue;
                    }
                    let from = self.vfs.child(src, &child.name)?;
                    self.copy_into(sb, &from, &target.join(child.name.as_bytes())?, false)?;
                }
                Ok(())
            }
            EntryKind::File => {
                let opts =
                    WriteOptions { mode: e.mode.known().unwrap_or(0o644), mtime_ns: e.modified_ns.known(), replace, size_hint: e.size.known() };
                self.vfs.with_reader(src, u64::MAX, &mut |r| sb.with(|s| s.write_file(target, r, &opts)))
            }
            EntryKind::Symlink | EntryKind::Other => {
                Err(FcError::new(ErrorCode::Unsupported, "symbolic links and special files are not copied into a sandbox"))
            }
        }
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
