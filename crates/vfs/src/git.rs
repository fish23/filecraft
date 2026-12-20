//! Git mounts in the VFS (SPEC §17.4, D-37): `Location::Git` (mount, commit, path) served from
//! the registered [`filecraft_git::Mount`]s. Read-only; listing never reaches the network, blobs
//! arrive lazily, a copy out fetches all its missing blobs in one connection first.

use std::io::{Read, Write};
use std::sync::Arc;

use filecraft_git::{EntryKind as GitKind, GitError, Mount, Oid, TreeEntry};
use filecraft_model::{Entry, EntryKind, ErrorCode, FcError, Field, GitMountId, Location, RawPath};
use filecraft_platform::{DirChain, DirHandle};

use crate::{ExtractCtl, ExtractReport, Vfs};

/// The structured error of a Git failure (codes of the catalog).
pub fn git_error(e: GitError) -> FcError {
    use filecraft_git::ErrorCode as G;
    let code = match e.code {
        G::GitNotFound | G::GitTooOld | G::UnsupportedTransport => ErrorCode::Unsupported,
        G::InvalidUrl | G::InvalidRevision => ErrorCode::InvalidParams,
        G::NotFound => ErrorCode::NotFound,
        G::HostKeyUnknown => ErrorCode::HostKeyUnknown,
        G::HostKeyChanged => ErrorCode::HostKeyChanged,
        G::AuthenticationRequired => ErrorCode::AuthenticationRequired,
        G::CertificateInvalid => ErrorCode::CertificateInvalid,
        G::RedirectRefused => ErrorCode::RedirectRefused,
        G::Git => ErrorCode::Io,
    };
    FcError::new(code, e.message)
}

/// The mount, commit and path (without the leading `/`, no trailing `/`) of a Git location.
pub(crate) struct GitAt {
    pub mount: Arc<Mount>,
    pub commit: Oid,
    pub path: Vec<u8>,
}

fn invalid_rel() -> FcError {
    FcError::new(ErrorCode::InvalidParams, "invalid path in a Git mount")
}

/// `/a/b` → `a/b`; refuses empty components, `.` and `..`.
pub(crate) fn rel_path(rel: &RawPath) -> Result<Vec<u8>, FcError> {
    let r = rel.as_bytes().strip_prefix(b"/").ok_or_else(invalid_rel)?;
    let r = r.strip_suffix(b"/").unwrap_or(r);
    if !r.is_empty() && r.split(|&b| b == b'/').any(|c| c.is_empty() || c == b"." || c == b"..") {
        return Err(invalid_rel());
    }
    Ok(r.to_vec())
}

fn entry_of(e: &TreeEntry) -> Entry {
    let (kind, mode) = match e.kind {
        GitKind::File => (EntryKind::File, Field::Known(0o644)),
        GitKind::Executable => (EntryKind::File, Field::Known(0o755)),
        GitKind::Symlink => (EntryKind::Symlink, Field::Known(0o777)),
        GitKind::Dir => (EntryKind::Dir, Field::Known(0o755)),
        GitKind::Submodule => (EntryKind::Other, Field::Unknown),
    };
    Entry {
        name: RawPath::from_bytes(e.name.clone()),
        kind,
        size: e.size.map_or(Field::Unknown, Field::Known),
        modified_ns: Field::Unknown,
        mode,
        identity: None,
    }
}

fn split_last(path: &[u8]) -> (&[u8], &[u8]) {
    match path.iter().rposition(|&b| b == b'/') {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => (b"", path),
    }
}

impl Vfs {
    /// Serves `Location::Git` of mount `id` from `mount` (replacing an earlier one).
    pub fn add_git_mount(&self, id: GitMountId, mount: Arc<Mount>) {
        self.git_mounts().insert(id, mount);
    }

    /// Stops serving mount `id`; its locations answer `not_found` afterwards.
    pub fn remove_git_mount(&self, id: GitMountId) -> Option<Arc<Mount>> {
        self.git_mounts().remove(&id)
    }

    /// The registered mount `id`.
    pub fn git_mount(&self, id: GitMountId) -> Result<Arc<Mount>, FcError> {
        self.git_mounts().get(&id).cloned().ok_or_else(|| FcError::new(ErrorCode::NotFound, format!("no Git mount {}", id.as_hex())))
    }

    fn git_mounts(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<GitMountId, Arc<Mount>>> {
        self.git.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn git_at(&self, loc: &Location) -> Result<GitAt, FcError> {
        let Location::Git(g) = loc else { return Err(FcError::new(ErrorCode::InvalidParams, "not a Git location")) };
        let m = self.git_mount(g.mount)?;
        let commit = Oid::parse(&g.commit).map_err(git_error)?;
        Ok(GitAt { mount: m, commit, path: rel_path(&g.rel)? })
    }

    /// The tree entry of `at` (`None` for the commit's root).
    fn git_entry(at: &GitAt) -> Result<Option<TreeEntry>, FcError> {
        if at.path.is_empty() {
            return Ok(None);
        }
        let (dir, name) = split_last(&at.path);
        let list = at.mount.tree(&at.commit, dir).map_err(git_error)?;
        list.into_iter().find(|e| e.name == name).map(Some).ok_or_else(|| FcError::new(ErrorCode::NotFound, "no such entry in the commit"))
    }

    pub(crate) fn git_list(&self, loc: &Location) -> Result<Vec<Entry>, FcError> {
        let at = self.git_at(loc)?;
        Ok(at.mount.tree(&at.commit, &at.path).map_err(git_error)?.iter().map(entry_of).collect())
    }

    pub(crate) fn git_stat(&self, loc: &Location) -> Result<Entry, FcError> {
        let at = self.git_at(loc)?;
        match Self::git_entry(&at)? {
            Some(e) => Ok(entry_of(&e)),
            None => Ok(Entry {
                name: RawPath::from_bytes(b"/".to_vec()),
                kind: EntryKind::Dir,
                size: Field::Unknown,
                modified_ns: Field::Unknown,
                mode: Field::Unknown,
                identity: None,
            }),
        }
    }

    pub(crate) fn git_child(loc: &Location, name: &RawPath) -> Result<Location, FcError> {
        let Location::Git(g) = loc else { return Err(FcError::new(ErrorCode::InvalidParams, "not a Git location")) };
        let n = name.as_bytes();
        if n.is_empty() || n.contains(&b'/') || n.contains(&0) || n == b"." || n == b".." {
            return Err(FcError::new(ErrorCode::InvalidParams, "invalid entry name"));
        }
        let mut p = vec![b'/'];
        p.extend(rel_path(&g.rel)?);
        if p.len() > 1 {
            p.push(b'/');
        }
        p.extend_from_slice(n);
        Ok(Location::git(g.mount, g.commit.clone(), RawPath::from_bytes(p)))
    }

    /// The commit root has no parent (SPEC §17.4).
    pub(crate) fn git_parent(loc: &Location) -> Option<(Location, RawPath)> {
        let Location::Git(g) = loc else { return None };
        let path = rel_path(&g.rel).ok()?;
        if path.is_empty() {
            return None;
        }
        let (dir, name) = split_last(&path);
        let up = [b"/", dir].concat();
        Some((Location::git(g.mount, g.commit.clone(), RawPath::from_bytes(up)), RawPath::from_bytes(name.to_vec())))
    }

    pub(crate) fn git_read<T>(&self, loc: &Location, f: &mut dyn FnMut(&mut dyn Read) -> Result<T, FcError>) -> Result<T, FcError> {
        let at = self.git_at(loc)?;
        let entry = Self::git_entry(&at)?.ok_or_else(|| FcError::new(ErrorCode::InvalidParams, "the commit root is not a file"))?;
        if !matches!(entry.kind, GitKind::File | GitKind::Executable | GitKind::Symlink) {
            return Err(FcError::new(ErrorCode::InvalidParams, "not a file"));
        }
        let mut blob = at.mount.open_blob(&entry.oid).map_err(git_error)?;
        let r = f(&mut blob)?;
        // Read to the end so a failure of git (a missing blob) is not mistaken for a short file.
        std::io::copy(&mut blob, &mut std::io::sink()).map_err(|e| FcError::new(ErrorCode::NotFound, e.to_string()))?;
        Ok(r)
    }

    /// Fetches the missing blobs of a directory (not below it) or of one file in one
    /// connection; returns how many there were.
    pub fn git_prefetch(&self, loc: &Location) -> Result<usize, FcError> {
        let at = self.git_at(loc)?;
        let missing = match Self::git_entry(&at)? {
            None => at.mount.missing_blobs(&at.commit, b"", false).map_err(git_error)?,
            Some(e) if e.kind == GitKind::Dir => at.mount.missing_blobs(&at.commit, &at.path, false).map_err(git_error)?,
            Some(e) if e.size.is_none() && e.kind != GitKind::Submodule => vec![e.oid],
            Some(_) => Vec::new(),
        };
        at.mount.prefetch(&missing).map_err(git_error)
    }

    /// Fetches every missing blob of the Git `sources` (files, directories with everything
    /// below them) before a copy: one connection per mount instead of one per source.
    pub fn git_prefetch_for_copy(&self, sources: &[Location]) -> Result<usize, FcError> {
        let mut per_mount: std::collections::HashMap<GitMountId, (Arc<Mount>, Vec<Oid>)> = std::collections::HashMap::new();
        for src in sources {
            let Location::Git(g) = src else { continue };
            let mount = &g.mount;
            let at = self.git_at(src)?;
            let missing = match Self::git_entry(&at)? {
                Some(e) if e.kind == GitKind::Dir => at.mount.missing_blobs(&at.commit, &at.path, true).map_err(git_error)?,
                None => at.mount.missing_blobs(&at.commit, b"", true).map_err(git_error)?,
                Some(e) if e.size.is_none() && e.kind != GitKind::Submodule => vec![e.oid],
                Some(_) => Vec::new(),
            };
            per_mount.entry(*mount).or_insert_with(|| (at.mount.clone(), Vec::new())).1.extend(missing);
        }
        let mut n = 0;
        for (_, (m, mut oids)) in per_mount {
            oids.sort();
            oids.dedup();
            n += m.prefetch(&oids).map_err(git_error)?;
        }
        Ok(n)
    }

    /// Copies a Git entry (a file, or a directory with everything below it) into `dest` (a new,
    /// private staging directory): every missing blob is fetched first in one connection, then
    /// written through handles like an archive extraction. Submodules are reported, not copied.
    pub(crate) fn git_extract(&self, loc: &Location, dest: &Arc<DirHandle>, ctl: &mut dyn ExtractCtl) -> Result<ExtractReport, FcError> {
        let at = self.git_at(loc)?;
        let top = Self::git_entry(&at)?;
        // (path below dest, entry) of every item to write; directories first.
        let mut items: Vec<(Vec<RawPath>, TreeEntry)> = Vec::new();
        let mut missing: Vec<Oid> = Vec::new();
        match &top {
            Some(e) if e.kind != GitKind::Dir => {
                if e.size.is_none() && e.kind != GitKind::Submodule {
                    missing.push(e.oid.clone());
                }
                items.push((vec![RawPath::from_bytes(e.name.clone())], e.clone()));
            }
            _ => {
                missing = at.mount.missing_blobs(&at.commit, &at.path, true).map_err(git_error)?;
                let base: Vec<RawPath> = match &top {
                    Some(e) => vec![RawPath::from_bytes(e.name.clone())],
                    None => Vec::new(),
                };
                if let Some(e) = &top {
                    items.push((base.clone(), e.clone()));
                }
                let mut stack = vec![(at.path.clone(), base)];
                while let Some((path, comps)) = stack.pop() {
                    for e in at.mount.tree(&at.commit, &path).map_err(git_error)? {
                        let mut c = comps.clone();
                        c.push(RawPath::from_bytes(e.name.clone()));
                        if e.kind == GitKind::Dir {
                            let sub = if path.is_empty() { e.name.clone() } else { [&path[..], b"/", &e.name].concat() };
                            stack.push((sub, c.clone()));
                        }
                        items.push((c, e));
                    }
                }
            }
        }
        at.mount.prefetch(&missing).map_err(git_error)?;
        let mut report = ExtractReport::default();
        let mut chain = DirChain::new(dest.clone());
        let mut written = 0u64;
        let mut links: Vec<(Vec<RawPath>, TreeEntry)> = Vec::new();
        items.sort_by_key(|(c, e)| (e.kind != GitKind::Dir, c.len()));
        for (comps, e) in items {
            if ctl.cancelled() {
                report.cancelled = true;
                break;
            }
            let shown = RawPath::from_bytes(comps.iter().map(|c| c.as_bytes()).collect::<Vec<_>>().join(&b'/'));
            match e.kind {
                GitKind::Dir => {
                    chain.at(&comps, true)?;
                }
                GitKind::Symlink => links.push((comps, e)),
                GitKind::Submodule => {
                    report.failed.push((shown, FcError::new(ErrorCode::Unsupported, "submodules are not copied out of a Git mount")));
                }
                GitKind::File | GitKind::Executable => {
                    let Some((name, parent)) = comps.split_last() else { continue };
                    let dir = chain.at(parent, true)?;
                    let mode = if e.kind == GitKind::Executable { 0o755 } else { 0o644 };
                    let mut created = false;
                    let r = (|| -> Result<u64, FcError> {
                        let mut out = dir.create_file(name, mode)?;
                        created = true;
                        let mut blob = at.mount.open_blob(&e.oid).map_err(git_error)?;
                        let mut buf = vec![0u8; 256 << 10];
                        let mut n_total = 0u64;
                        loop {
                            let n = match blob.read(&mut buf) {
                                Ok(0) => break,
                                Ok(n) => n,
                                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                                Err(err) => return Err(FcError::new(ErrorCode::NotFound, err.to_string())),
                            };
                            out.write_all(&buf[..n]).map_err(|err| filecraft_platform::io_error(&err, "write file"))?;
                            n_total += n as u64;
                            ctl.progress(written + n_total);
                        }
                        out.sync_all().map_err(|err| filecraft_platform::io_error(&err, "fsync"))?;
                        Ok(n_total)
                    })();
                    match r {
                        Ok(n) => {
                            written += n;
                            report.files += 1;
                            report.bytes += n;
                        }
                        Err(err) => {
                            // Never a file cut short under its real name: the caller moves what is here.
                            if created {
                                let _ = dir.unlink(name);
                            }
                            report.failed.push((shown, err));
                        }
                    }
                }
            }
        }
        if !report.cancelled {
            for (comps, e) in links {
                let Some((name, parent)) = comps.split_last() else { continue };
                let mut target = Vec::new();
                let r = at
                    .mount
                    .open_blob(&e.oid)
                    .map_err(git_error)
                    .and_then(|mut b| b.read_to_end(&mut target).map_err(|err| FcError::new(ErrorCode::NotFound, err.to_string())))
                    .and_then(|_| chain.at(parent, true))
                    .and_then(|dir| dir.symlink(&RawPath::from_bytes(target.clone()), name));
                if let Err(err) = r {
                    report.failed.push((RawPath::from_bytes(comps.iter().map(|c| c.as_bytes()).collect::<Vec<_>>().join(&b'/')), err));
                }
            }
        }
        Ok(report)
    }
}
