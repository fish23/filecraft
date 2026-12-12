//! The cache directory of Git mounts (SPEC §17.4): `<dir>/<id>.git` (bare partial clone),
//! `<id>.git.ssh_config` (generated SSH configuration) and `<id>.url` (the address; its mtime
//! is the last use, for the quota). An internal service with a fixed location, like the journal.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::{ErrorCode, GitError, RemoteUrl, Result};

/// The mount id of an address: FNV-1a (64 bits) of its normalised form, so the same address
/// always finds the same cache.
pub fn mount_id(url: &RemoteUrl) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.to_git_arg().bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn hex(id: u64) -> String {
    format!("{id:016x}")
}

/// Where the clone of mount `id` lives.
pub fn git_dir(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("{}.git", hex(id)))
}

fn url_file(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("{}.url", hex(id)))
}

fn io(what: &str, p: &Path, e: std::io::Error) -> GitError {
    GitError { code: ErrorCode::Git, message: format!("{what} {}: {e}", p.display()) }
}

/// One cache in the directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheEntry {
    pub id: u64,
    pub url: String,
    /// Bytes on disk (clone and configuration).
    pub bytes: u64,
    pub last_used: SystemTime,
}

/// Whether mount `id` has a complete clone.
pub fn is_cached(dir: &Path, id: u64) -> bool {
    git_dir(dir, id).join("HEAD").is_file()
}

/// The address recorded for `id`, if any.
pub fn recorded_url(dir: &Path, id: u64) -> Option<String> {
    std::fs::read_to_string(url_file(dir, id)).ok().map(|s| s.trim_end_matches('\n').to_owned())
}

/// Records that mount `id` (address `url`) was used now. A different address under the same
/// id (a hash collision) is refused instead of mixing two repositories.
pub fn record_use(dir: &Path, id: u64, url: &str) -> Result<()> {
    if let Some(other) = recorded_url(dir, id).filter(|u| u != url) {
        return Err(GitError { code: ErrorCode::Git, message: format!("the cache {} belongs to {other}", hex(id)) });
    }
    std::fs::create_dir_all(dir).map_err(|e| io("cannot create", dir, e))?;
    let f = url_file(dir, id);
    std::fs::write(&f, format!("{url}\n")).map_err(|e| io("cannot write", &f, e))
}

/// Bytes below `p`, without following symbolic links.
fn size_of(p: &Path) -> u64 {
    let Ok(m) = std::fs::symlink_metadata(p) else { return 0 };
    if !m.is_dir() {
        return m.len();
    }
    std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| size_of(&e.path())).sum()).unwrap_or(0)
}

/// Every cache with a recorded address, least recently used first.
pub fn caches(dir: &Path) -> Result<Vec<CacheEntry>> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io("cannot list", dir, e)),
    };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".url")) else { continue };
        let Some(id) = (stem.len() == 16).then(|| u64::from_str_radix(stem, 16).ok()).flatten() else { continue };
        let Some(url) = recorded_url(dir, id) else { continue };
        let last_used = e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        let g = git_dir(dir, id);
        let bytes = size_of(&g) + size_of(&g.with_extension("git.ssh_config"));
        out.push(CacheEntry { id, url, bytes, last_used });
    }
    out.sort_by_key(|c| (c.last_used, c.id));
    Ok(out)
}

/// Removes everything of mount `id`; `NotFound` when there is nothing.
pub fn remove(dir: &Path, id: u64) -> Result<()> {
    let g = git_dir(dir, id);
    let cfg = g.with_extension("git.ssh_config");
    let url = url_file(dir, id);
    if !g.exists() && !url.exists() && !cfg.exists() {
        return Err(GitError { code: ErrorCode::NotFound, message: format!("no cache {}", hex(id)) });
    }
    if g.exists() {
        std::fs::remove_dir_all(&g).map_err(|e| io("cannot remove", &g, e))?;
    }
    for f in [cfg, url] {
        if f.exists() {
            std::fs::remove_file(&f).map_err(|e| io("cannot remove", &f, e))?;
        }
    }
    Ok(())
}
