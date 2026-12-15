//! Git mounts through the command catalog (SPEC §17.4, D-37): `git.mount`, `git.open`,
//! `git.refs`, `git.fetch`, `git.prefetch`, `git.mounts`, `git.unmount`, `git.cache_remove`.
//!
//! Mounting, fetching and the cache are owner actions (scope `owner`): never for automation, a
//! sandbox agent or a restricted session. The panels see a mount through `Location::Git`.

use std::sync::Arc;

use filecraft_git::{Git, HttpsConfig, Mount, RemoteUrl, SshConfig, Transport, cache};
use filecraft_model::{ErrorCode, FcError, GitMountId, Location, RawPath};
use filecraft_vfs::git_error;
use serde_json::{Map, Value, json};

use super::{Engine, invalid};
use crate::context::GitSetup;

fn unsupported(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::Unsupported, msg)
}

fn mount_param(p: &Map<String, Value>) -> Result<GitMountId, FcError> {
    let s = p.get("mount").and_then(Value::as_str).ok_or_else(|| invalid("mount required"))?;
    GitMountId::parse(s).ok_or_else(|| invalid("mount: 16 lower-case hex digits"))
}

fn refs_json(refs: &filecraft_git::Refs) -> Value {
    let list: Vec<Value> = refs
        .list
        .iter()
        .map(|r| {
            let kind = match r.kind {
                filecraft_git::RefKind::Branch => "branch",
                filecraft_git::RefKind::Tag => "tag",
            };
            json!({"name": r.name, "kind": kind, "commit": r.commit.as_str()})
        })
        .collect();
    json!({"head": refs.head, "refs": list})
}

impl Engine {
    /// D-39: checks a Git bookmark `{url, ca_file?, rev?}` as `git.mount` would its parameters
    /// (D-38: no credentials in the address, HTTPS or SSH only) and returns it cleaned.
    pub(super) fn git_bookmark_target(v: &Value) -> Result<Value, FcError> {
        let o = v.as_object().ok_or_else(|| invalid("git: an object {url, ca_file?, rev?, path?}"))?;
        if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "url" | "ca_file" | "rev" | "path")) {
            return Err(invalid(format!("git: unknown field `{k}`")));
        }
        let url = o.get("url").and_then(Value::as_str).ok_or_else(|| invalid("git.url required"))?;
        let parsed = RemoteUrl::parse(url).map_err(git_error)?;
        let mut out = json!({"url": url});
        if let Some(ca) = o.get("ca_file") {
            let ca = ca.as_str().filter(|s| s.starts_with('/')).ok_or_else(|| invalid("git.ca_file: an absolute path"))?;
            if parsed.transport() != Transport::Https {
                return Err(invalid("ca_file is for HTTPS addresses only"));
            }
            out["ca_file"] = json!(ca);
        }
        if let Some(rev) = o.get("rev") {
            let rev = rev.as_str().filter(|s| !s.is_empty()).ok_or_else(|| invalid("git.rev: a branch, tag or commit"))?;
            out["rev"] = json!(rev);
        }
        // D-46: the directory inside the commit, `/…`.
        if let Some(path) = o.get("path") {
            let path = path.as_str().filter(|s| s.starts_with('/')).ok_or_else(|| invalid("git.path: a directory of the commit, /…"))?;
            out["path"] = json!(path);
        }
        Ok(out)
    }

    /// D-46: the bookmark target of a Git location: address, full commit, directory and the CA
    /// the mount trusts, so the bookmark outlives the mount (a restart).
    pub(super) fn git_bookmark_of(&self, loc: &Location) -> Result<Option<Value>, FcError> {
        let Location::Git(g) = loc else { return Ok(None) };
        let url = self.git_mounts.get(&g.mount).ok_or_else(|| FcError::new(ErrorCode::NotFound, "that Git mount is not open"))?;
        let mut out = json!({"url": url, "rev": g.commit});
        let rel = g.rel.display_lossy();
        if rel != "/" {
            out["path"] = json!(rel.trim_end_matches('/'));
        }
        if let Some(ca) = self.mounted(g.mount)?.ca_file() {
            out["ca_file"] = json!(ca.display().to_string());
        }
        Ok(Some(out))
    }

    /// D-39: opens a Git bookmark in the target panel. An open mount of the same address is
    /// reused without connecting (Ctrl+R fetches); otherwise it is mounted as `git.mount` does.
    pub(super) fn git_bookmark_open(&mut self, p: &Map<String, Value>, git: &Value) -> Result<Value, FcError> {
        self.git_setup()?;
        let text = git["url"].as_str().ok_or_else(|| invalid("bookmark without an address"))?;
        let url = RemoteUrl::parse(text).map_err(git_error)?;
        let id = GitMountId::from_u64(cache::mount_id(&url));
        let path = git["path"].as_str().unwrap_or("/");
        if self.git_mounts.contains_key(&id) {
            let mount = self.mounted(id)?;
            let revision = match git["rev"].as_str() {
                Some(r) => r.to_owned(),
                None => {
                    let refs = mount.refs().map_err(git_error)?;
                    refs.head
                        .or_else(|| refs.list.first().map(|r| r.name.clone()))
                        .ok_or_else(|| FcError::new(ErrorCode::NotFound, "the repository has no branch or tag"))?
                }
            };
            let commit = match mount.resolve(&revision) {
                Err(e) if e.code == filecraft_git::ErrorCode::NotFound => {
                    // D-46: a commit the cache does not have yet: fetch once.
                    mount.fetch().map_err(git_error)?;
                    mount.resolve(&revision).map_err(git_error)?
                }
                r => r.map_err(git_error)?,
            };
            self.git_show_at(p, id, &commit, path)?;
            return Ok(json!({"mount": id.as_hex(), "commit": commit.as_str(), "reused": true}));
        }
        let mut q = p.clone();
        q.insert("url".into(), json!(text));
        if let Some(r) = git["rev"].as_str() {
            q.insert("revision".into(), json!(r));
        }
        // `ca_file` given to `bookmark.open` (the confirmed dialog) wins over the stored one.
        if let Some(c) = p.get("ca_file").and_then(Value::as_str).or_else(|| git["ca_file"].as_str()) {
            q.insert("ca_file".into(), json!(c));
        }
        // D-46: from the cache as it is; Ctrl+R brings the server's state.
        q.insert("fetch".into(), json!(false));
        q.insert("path".into(), json!(path));
        q.remove("id");
        self.git_mount(&q)
    }

    fn git_setup(&self) -> Result<&GitSetup, FcError> {
        if self.ctx.automation || self.ctx.access.is_some() || self.in_sandbox() {
            return Err(FcError::new(ErrorCode::PolicyDenied, "Git mounts are not available in this session"));
        }
        self.ctx.git.as_ref().ok_or_else(|| unsupported("Git mounts are not set up in this session (no git configuration)"))
    }

    /// The system git, checked once (version ≥ 2.32).
    fn git_tool(&mut self) -> Result<Arc<Git>, FcError> {
        if let Some(g) = &self.git_tool {
            return Ok(g.clone());
        }
        let setup = self.git_setup()?;
        let g = Arc::new(
            Git::new(&setup.git, &setup.state_dir).map_err(|e| unsupported(format!("Git mounts need the system git ≥ 2.32: {}", e.message)))?,
        );
        self.git_tool = Some(g.clone());
        Ok(g)
    }

    fn mounted(&self, id: GitMountId) -> Result<Arc<Mount>, FcError> {
        self.vfs.git_mount(id)
    }

    /// Navigates the target panel to the root of `commit` in mount `id`.
    fn git_show(&mut self, p: &Map<String, Value>, id: GitMountId, commit: &filecraft_git::Oid) -> Result<(), FcError> {
        self.git_show_at(p, id, commit, "/")
    }

    /// The commit's directory `path` in the target panel; its root when the directory is gone.
    fn git_show_at(&mut self, p: &Map<String, Value>, id: GitMountId, commit: &filecraft_git::Oid, path: &str) -> Result<(), FcError> {
        if path != "/" {
            let loc = Location::git(id, commit.as_str(), RawPath::from_bytes(path.as_bytes().to_vec()));
            if self.navigate(p, loc, None, true).is_ok() {
                return Ok(());
            }
        }
        let loc = Location::git(id, commit.as_str(), RawPath::from_bytes(b"/".to_vec()));
        self.navigate(p, loc, None, true).map(drop)
    }

    /// Removes least recently used caches that are not mounted until all fit into the quota.
    fn git_enforce_quota(&self, setup: &GitSetup) -> Result<Vec<String>, FcError> {
        let caches = cache::caches(&setup.cache_dir).map_err(git_error)?;
        let mut total: u64 = caches.iter().map(|c| c.bytes).sum();
        let mut evicted = Vec::new();
        for c in &caches {
            if total <= setup.quota_bytes {
                break;
            }
            let id = GitMountId::from_u64(c.id);
            if self.git_mounts.contains_key(&id) {
                continue;
            }
            cache::remove(&setup.cache_dir, c.id).map_err(git_error)?;
            total = total.saturating_sub(c.bytes);
            evicted.push(id.as_hex());
        }
        Ok(evicted)
    }

    pub(super) fn git_mount(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let text = p.get("url").and_then(Value::as_str).ok_or_else(|| invalid("url required"))?;
        self.git_setup()?;
        let url = RemoteUrl::parse(text).map_err(git_error)?;
        let git = self.git_tool()?;
        let setup = self.git_setup()?.clone();
        let raw_id = cache::mount_id(&url);
        let id = GitMountId::from_u64(raw_id);
        let address = url.to_git_arg();
        if let Some(other) = cache::recorded_url(&setup.cache_dir, raw_id).filter(|u| *u != address) {
            return Err(FcError::new(ErrorCode::Conflict, format!("the cache {} belongs to {other}", id.as_hex())));
        }
        let cached = cache::is_cached(&setup.cache_dir, raw_id);
        let ca_file = match p.get("ca_file") {
            None => None,
            Some(v) => Some(std::path::PathBuf::from(v.as_str().ok_or_else(|| invalid("ca_file must be a string"))?)),
        };
        let dir = cache::git_dir(&setup.cache_dir, raw_id);
        // D-46: `fetch: false` uses an existing cache as it is (a bookmark after a restart).
        let fetch = p.get("fetch").and_then(Value::as_bool).unwrap_or(true);
        let ssh = SshConfig { program: setup.ssh.clone(), known_hosts: setup.known_hosts.clone(), identity_agent: setup.identity_agent.clone() };
        let mount = match url.transport() {
            Transport::Ssh if ca_file.is_some() => return Err(invalid("ca_file is for HTTPS addresses only")),
            _ if !fetch => Mount::open_cached(&git, &ssh, &HttpsConfig { ca_file }, &url, &dir),
            // Anonymous HTTPS (D-38): the system CAs, or only the CA the owner names here.
            Transport::Https => Mount::open_https(&git, &HttpsConfig { ca_file }, &url, &dir),
            Transport::Ssh => Mount::open(&git, &ssh, &url, &dir),
        };
        let mount = Arc::new(mount.map_err(git_error)?);
        cache::record_use(&setup.cache_dir, raw_id, &address).map_err(git_error)?;
        self.vfs.add_git_mount(id, mount.clone());
        self.git_mounts.insert(id, address.clone());
        let evicted = self.git_enforce_quota(&setup)?;
        let refs = mount.refs().map_err(git_error)?;
        let revision = match p.get("revision").and_then(Value::as_str) {
            Some(r) => r.to_owned(),
            None => refs
                .head
                .clone()
                .or_else(|| refs.list.first().map(|r| r.name.clone()))
                .ok_or_else(|| FcError::new(ErrorCode::NotFound, "the repository has no branch or tag"))?,
        };
        let commit = match mount.resolve(&revision) {
            Err(e) if !fetch && cached && e.code == filecraft_git::ErrorCode::NotFound => {
                // The cache does not have that commit yet: fetch once after all.
                mount.fetch().map_err(git_error)?;
                mount.resolve(&revision).map_err(git_error)?
            }
            r => r.map_err(git_error)?,
        };
        let path = p.get("path").and_then(Value::as_str).unwrap_or("/");
        self.git_show_at(p, id, &commit, path)?;
        let mut out = refs_json(&refs);
        out["mount"] = json!(id.as_hex());
        out["url"] = json!(address);
        out["commit"] = json!(commit.as_str());
        out["cached"] = json!(cached);
        out["evicted"] = json!(evicted);
        Ok(out)
    }

    pub(super) fn git_open(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let id = mount_param(p)?;
        let revision = p.get("revision").and_then(Value::as_str).ok_or_else(|| invalid("revision required"))?;
        let mount = self.mounted(id)?;
        let commit = mount.resolve(revision).map_err(git_error)?;
        self.git_show(p, id, &commit)?;
        Ok(json!({"commit": commit.as_str()}))
    }

    pub(super) fn git_refs(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let mount = self.mounted(mount_param(p)?)?;
        Ok(refs_json(&mount.refs().map_err(git_error)?))
    }

    /// G.0R step 3b: commits of the cache, newest first, narrowed by `query` (message or author,
    /// case aside, or a hash prefix). The query is matched here, never handed to git.
    pub(super) fn git_log(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        const SCAN: usize = 10_000;
        let mount = self.mounted(mount_param(p)?)?;
        let limit = match p.get("limit") {
            None => 200,
            Some(v) => v.as_u64().filter(|n| (1..=1000).contains(n)).ok_or_else(|| invalid("limit must be 1 to 1000"))? as usize,
        };
        let query = p.get("query").and_then(Value::as_str).unwrap_or("").trim().to_lowercase();
        let refs = mount.refs().map_err(git_error)?;
        let hex = query.len() >= 4 && query.bytes().all(|b| b.is_ascii_hexdigit());
        let mut out = Vec::new();
        let mut more = false;
        for c in mount.log(SCAN).map_err(git_error)? {
            let hit = query.is_empty()
                || c.subject.to_lowercase().contains(&query)
                || c.author.to_lowercase().contains(&query)
                || (hex && c.commit.as_str().starts_with(&query));
            if !hit {
                continue;
            }
            if out.len() == limit {
                more = true;
                break;
            }
            let names: Vec<&str> = refs
                .list
                .iter()
                .filter(|r| r.commit == c.commit)
                .map(|r| r.name.strip_prefix("refs/heads/").or_else(|| r.name.strip_prefix("refs/tags/")).unwrap_or(&r.name))
                .collect();
            out.push(json!({"commit": c.commit.as_str(), "time": c.time, "author": c.author, "subject": c.subject, "refs": names}));
        }
        Ok(json!({"commits": out, "more": more}))
    }

    pub(super) fn git_fetch(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let setup = self.git_setup()?.clone();
        let id = mount_param(p)?;
        let mount = self.mounted(id)?;
        mount.fetch().map_err(git_error)?;
        if let Some(url) = self.git_mounts.get(&id) {
            cache::record_use(&setup.cache_dir, id.as_u64(), url).map_err(git_error)?;
        }
        let evicted = self.git_enforce_quota(&setup)?;
        let mut out = refs_json(&mount.refs().map_err(git_error)?);
        out["evicted"] = json!(evicted);
        Ok(out)
    }

    pub(super) fn git_prefetch(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        self.git_setup()?;
        let loc = Location::from_json(p.get("location").ok_or_else(|| invalid("location required"))?)?;
        if !matches!(loc, Location::Git(_)) {
            return Err(invalid("not a location in a Git mount"));
        }
        let n = self.vfs.git_prefetch(&loc)?;
        Ok(json!({"blobs": n}))
    }

    pub(super) fn git_list_mounts(&mut self) -> Result<Value, FcError> {
        let mounts: Vec<Value> = self.git_mounts.iter().map(|(id, url)| json!({"mount": id.as_hex(), "url": url})).collect();
        let (caches, quota) = match &self.ctx.git {
            Some(s) => (cache::caches(&s.cache_dir).map_err(git_error)?, json!(s.quota_bytes)),
            None => (Vec::new(), Value::Null),
        };
        let caches: Vec<Value> = caches
            .iter()
            .map(|c| {
                let id = GitMountId::from_u64(c.id);
                let used = c.last_used.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
                json!({"mount": id.as_hex(), "url": c.url, "bytes": c.bytes, "mounted": self.git_mounts.contains_key(&id), "last_used_ns": used})
            })
            .collect();
        Ok(json!({"mounts": mounts, "caches": caches, "quota_bytes": quota}))
    }

    /// Whether any tab of either panel shows mount `id`.
    fn git_shown(&self, id: GitMountId) -> bool {
        self.session.panels.iter().flat_map(|panel| panel.tabs.iter()).any(|t| matches!(&t.location, Some(Location::Git(g)) if g.mount == id))
    }

    pub(super) fn git_unmount(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        self.git_setup()?;
        let id = mount_param(p)?;
        if !self.git_mounts.contains_key(&id) {
            return Err(FcError::new(ErrorCode::NotFound, format!("no Git mount {}", id.as_hex())));
        }
        if self.git_shown(id) {
            return Err(FcError::new(ErrorCode::Busy, "a panel still shows this Git mount; go elsewhere first"));
        }
        self.vfs.remove_git_mount(id);
        self.git_mounts.remove(&id);
        Ok(json!({}))
    }

    pub(super) fn git_cache_remove(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let setup = self.git_setup()?.clone();
        let id = mount_param(p)?;
        if p.get("confirm").and_then(Value::as_str) != Some(id.as_hex().as_str()) {
            return Err(invalid("confirm must repeat the mount id"));
        }
        if self.git_mounts.contains_key(&id) {
            return Err(FcError::new(ErrorCode::Busy, "the cache is mounted; unmount it first"));
        }
        cache::remove(&setup.cache_dir, id.as_u64()).map_err(git_error)?;
        Ok(json!({}))
    }
}
