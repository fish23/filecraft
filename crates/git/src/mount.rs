//! A Git mount's cache (SPEC §17.4): bare partial clone, refs, revisions, trees, blobs.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::run::Remote;
use crate::{
    Blob, EntryKind, ErrorCode, Git, GitError, HttpsConfig, Mount, Oid, Ref, RefKind, Refs, RemoteUrl, Result, SshConfig, Transport, TreeEntry,
};

fn io_err(what: &str, p: &Path, e: std::io::Error) -> GitError {
    GitError { code: ErrorCode::Git, message: format!("{what} {}: {e}", p.display()) }
}

fn os(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Writes the generated configuration atomically, readable by the user only.
fn write_config(path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = with_suffix(path, &format!(".tmp-{}", std::process::id()));
    let mut f =
        std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp).map_err(|e| io_err("cannot write", &tmp, e))?;
    f.write_all(text.as_bytes()).and_then(|()| f.sync_all()).map_err(|e| io_err("cannot write", &tmp, e))?;
    std::fs::rename(&tmp, path).map_err(|e| io_err("cannot write", path, e))
}

/// How a mount reaches its server (owned; see [`Remote`]).
#[derive(Clone, Debug)]
pub(crate) enum Access {
    Ssh { program: PathBuf, config: PathBuf },
    Https { ca_file: Option<PathBuf> },
}

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Mount {
    /// [`Mount::open`] for an HTTPS address with its trust (`https`): the system CAs, or only
    /// the CA file the owner named (an absolute path to a file).
    pub fn open_https(git: &Git, https: &HttpsConfig, url: &RemoteUrl, git_dir: &Path) -> Result<Mount> {
        if url.transport() != Transport::Https {
            return Err(GitError { code: ErrorCode::InvalidUrl, message: "not an HTTPS address".into() });
        }
        if let Some(ca) = &https.ca_file
            && !(ca.is_absolute() && ca.is_file())
        {
            return Err(GitError {
                code: ErrorCode::InvalidUrl,
                message: format!("the CA file must be an absolute path to a file: {}", ca.display()),
            });
        }
        Mount::open_with(git, Access::Https { ca_file: https.ca_file.clone() }, url, git_dir, true)
    }

    /// Clones `url` into `git_dir` (a missing directory) or, when the cache exists, fetches. A
    /// failed clone leaves no `git_dir` behind. An HTTPS address trusts the system CAs (see
    /// [`Mount::open_https`]); `ssh` is used for SSH addresses only.
    pub fn open(git: &Git, ssh: &SshConfig, url: &RemoteUrl, git_dir: &Path) -> Result<Mount> {
        if url.transport() == Transport::Https {
            return Mount::open_https(git, &HttpsConfig::default(), url, git_dir);
        }
        let ssh_config = with_suffix(git_dir, ".ssh_config");
        if let Some(parent) = git_dir.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io_err("cannot create", parent, e))?;
        }
        write_config(&ssh_config, &ssh.render()?)?;
        Mount::open_with(git, Access::Ssh { program: ssh.program.clone(), config: ssh_config }, url, git_dir, true)
    }

    /// D-46: like [`Mount::open`] / [`Mount::open_https`], but an existing cache is used as it is,
    /// without connecting (only a missing cache is cloned).
    pub fn open_cached(git: &Git, ssh: &SshConfig, https: &HttpsConfig, url: &RemoteUrl, git_dir: &Path) -> Result<Mount> {
        if url.transport() == Transport::Https {
            if !git_dir.join("HEAD").is_file() {
                return Mount::open_https(git, https, url, git_dir);
            }
            return Mount::open_with(git, Access::Https { ca_file: https.ca_file.clone() }, url, git_dir, false);
        }
        let ssh_config = with_suffix(git_dir, ".ssh_config");
        if let Some(parent) = git_dir.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io_err("cannot create", parent, e))?;
        }
        write_config(&ssh_config, &ssh.render()?)?;
        Mount::open_with(git, Access::Ssh { program: ssh.program.clone(), config: ssh_config }, url, git_dir, false)
    }

    /// The CA file an HTTPS mount trusts (D-46: kept in a bookmark).
    pub fn ca_file(&self) -> Option<&Path> {
        match &self.access {
            Access::Https { ca_file } => ca_file.as_deref(),
            Access::Ssh { .. } => None,
        }
    }

    fn open_with(git: &Git, access: Access, url: &RemoteUrl, git_dir: &Path, fetch: bool) -> Result<Mount> {
        if let Some(parent) = git_dir.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io_err("cannot create", parent, e))?;
        }
        let m = Mount { git: git.clone(), git_dir: git_dir.to_owned(), access };
        if git_dir.join("HEAD").is_file() {
            if fetch {
                m.fetch()?;
            }
            return Ok(m);
        }
        if git_dir.exists() {
            return Err(GitError { code: ErrorCode::Git, message: format!("{} exists and is not a Git cache", git_dir.display()) });
        }
        // Clone next to the target and rename: an interrupted clone never looks like a cache.
        let partial = with_suffix(git_dir, &format!(".partial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&partial);
        let mut args = os(&["clone", "--quiet", "--bare", "--filter=blob:none", "--"]);
        args.push(url.to_git_arg().into());
        args.push(partial.clone().into());
        let cloned = m
            .git
            .output(&m.git.invocation_for(Some(m.remote()), None, &args, true))
            .and_then(|_| {
                let inside = Mount { git_dir: partial.clone(), ..m.clone_handles() };
                inside.local(&["config", "--replace-all", "remote.origin.fetch", "+refs/heads/*:refs/heads/*"])?;
                inside.local(&["config", "--add", "remote.origin.fetch", "+refs/tags/*:refs/tags/*"])?;
                Ok(())
            })
            .and_then(|()| std::fs::rename(&partial, git_dir).map_err(|e| io_err("cannot move the clone to", git_dir, e)));
        if let Err(e) = cloned {
            let _ = std::fs::remove_dir_all(&partial);
            return Err(e);
        }
        Ok(m)
    }

    fn clone_handles(&self) -> Mount {
        Mount { git: self.git.clone(), git_dir: self.git_dir.clone(), access: self.access.clone() }
    }

    fn remote(&self) -> Remote<'_> {
        match &self.access {
            Access::Ssh { program, config } => Remote::Ssh { program, config },
            Access::Https { ca_file } => Remote::Https { ca_file: ca_file.as_deref() },
        }
    }

    /// A local command in the cache: never reaches the network (no lazy fetch).
    fn local_os(&self, args: &[OsString]) -> Result<Vec<u8>> {
        self.git.output(&self.git.invocation_for(Some(self.remote()), Some(&self.git_dir), args, false))
    }

    fn local(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.local_os(&os(args))
    }

    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// Updates branches and tags from the server (`--prune`).
    pub fn fetch(&self) -> Result<()> {
        let args = os(&["fetch", "--quiet", "--prune", "origin"]);
        self.git.output(&self.git.invocation_for(Some(self.remote()), Some(&self.git_dir), &args, true)).map(|_| ())
    }

    pub fn refs(&self) -> Result<Refs> {
        let head = self.local(&["symbolic-ref", "--quiet", "HEAD"]).ok().map(|o| String::from_utf8_lossy(&o).trim().to_owned());
        let out = self.local(&[
            "for-each-ref",
            "--format=%(refname)%00%(objecttype)%00%(objectname)%00%(*objecttype)%00%(*objectname)",
            "refs/heads",
            "refs/tags",
        ])?;
        let mut list = Vec::new();
        for line in String::from_utf8_lossy(&out).lines() {
            let f: Vec<&str> = line.split('\0').collect();
            let [name, kind, id, peeled_kind, peeled] = f[..] else { continue };
            let commit = match (kind, peeled_kind) {
                ("commit", _) => id,
                ("tag", "commit") => peeled,
                _ => continue,
            };
            let kind = if name.starts_with("refs/heads/") { RefKind::Branch } else { RefKind::Tag };
            list.push(Ref { name: name.to_owned(), kind, commit: Oid(commit.to_owned()) });
        }
        let head = head.filter(|h| list.iter().any(|r| &r.name == h));
        Ok(Refs { head, list })
    }

    /// The newest `max` commits reachable from the branches and tags, newest first; from the
    /// cache only (G.0R step 3b). Nothing the user typed reaches git: matching is the caller's.
    pub fn log(&self, max: usize) -> Result<Vec<crate::CommitInfo>> {
        let count = format!("--max-count={max}");
        let out =
            self.local(&["log", "--branches", "--tags", "--date-order", "--no-show-signature", "--format=%H%x00%at%x00%an%x00%s%x1e", &count])?;
        let text = String::from_utf8_lossy(&out);
        Ok(text
            .split('\x1e')
            .filter_map(|rec| {
                let f: Vec<&str> = rec.trim_start_matches('\n').split('\0').collect();
                let [id, time, author, subject] = f[..] else { return None };
                Some(crate::CommitInfo {
                    commit: Oid(id.to_owned()),
                    time: time.parse().unwrap_or(0),
                    author: author.to_owned(),
                    subject: subject.to_owned(),
                })
            })
            .collect())
    }

    /// A branch or tag name (short or full) from [`Mount::refs`], or a hexadecimal object name
    /// (4–64 digits) of a commit; nothing else reaches git.
    pub fn resolve(&self, revision: &str) -> Result<Oid> {
        let invalid = || GitError { code: ErrorCode::InvalidRevision, message: format!("not a branch, tag or commit id: {revision:?}") };
        if revision.is_empty() {
            return Err(invalid());
        }
        let refs = self.refs()?;
        for candidate in [revision.to_owned(), format!("refs/heads/{revision}"), format!("refs/tags/{revision}")] {
            if let Some(r) = refs.list.iter().find(|r| r.name == candidate) {
                return Ok(r.commit.clone());
            }
        }
        if !(4..=64).contains(&revision.len()) || !is_hex(revision) {
            return Err(invalid());
        }
        let spec = format!("{}^{{commit}}", revision.to_ascii_lowercase());
        match self.local(&["rev-parse", "--verify", "--quiet", "--end-of-options", &spec]) {
            Ok(out) => Ok(Oid(String::from_utf8_lossy(&out).trim().to_owned())),
            Err(_) => Err(GitError { code: ErrorCode::NotFound, message: format!("no commit {revision}") }),
        }
    }

    /// The entries of the directory `path` (raw, `/`-separated, empty = root) in `commit`.
    pub fn tree(&self, commit: &Oid, path: &[u8]) -> Result<Vec<TreeEntry>> {
        use std::os::unix::ffi::OsStringExt;
        let not_found =
            || GitError { code: ErrorCode::NotFound, message: format!("no directory {:?} in {}", String::from_utf8_lossy(path), commit.0) };
        let trimmed = path.strip_suffix(b"/").unwrap_or(path);
        if !trimmed.is_empty() && trimmed.split(|&b| b == b'/').any(|c| c.is_empty() || c == b"." || c == b"..") {
            return Err(not_found());
        }
        let mut treeish = commit.0.as_bytes().to_vec();
        if trimmed.is_empty() {
            treeish.extend_from_slice(b"^{tree}");
        } else {
            treeish.push(b':');
            treeish.extend_from_slice(trimmed);
        }
        // No `-l`: sizes would need the blobs, which a partial clone fetches only when read.
        let treeish = OsString::from_vec(treeish);
        let args = vec![OsString::from("ls-tree"), "-z".into(), treeish.clone()];
        let out = self.local_os(&args).map_err(|_| not_found())?;
        let mut entries = Vec::new();
        for record in out.split(|&b| b == 0).filter(|r| !r.is_empty()) {
            let Some(tab) = record.iter().position(|&b| b == b'\t') else { continue };
            let (meta, name) = (String::from_utf8_lossy(&record[..tab]), &record[tab + 1..]);
            let fields: Vec<&str> = meta.split_whitespace().collect();
            let [mode, _kind, id] = fields[..] else { continue };
            let kind = match mode {
                "100755" => EntryKind::Executable,
                "100644" | "100664" => EntryKind::File,
                "120000" => EntryKind::Symlink,
                "040000" => EntryKind::Dir,
                "160000" => EntryKind::Submodule,
                _ => continue,
            };
            entries.push(TreeEntry { name: name.to_vec(), kind, oid: Oid(id.to_owned()), size: None });
        }
        // Sizes of the blobs already in the cache, without any network access: `rev-list
        // --missing=print` tells which are present (`cat-file --batch-check` stops at the first
        // missing one in a partial clone), `cat-file` then reads their sizes.
        let walk = vec![OsString::from("rev-list"), "--objects".into(), "--missing=print".into(), "--filter=tree:2".into(), treeish];
        let listed = self.local_os(&walk)?;
        let present: std::collections::HashSet<&[u8]> =
            listed.split(|&b| b == b'\n').filter(|l| !l.is_empty() && l[0] != b'?').map(|l| l.split(|&b| b == b' ').next().unwrap_or(l)).collect();
        let blobs: Vec<usize> = (0..entries.len())
            .filter(|&i| matches!(entries[i].kind, EntryKind::File | EntryKind::Executable | EntryKind::Symlink))
            .filter(|&i| present.contains(entries[i].oid.0.as_bytes()))
            .collect();
        if !blobs.is_empty() {
            let input: Vec<u8> = blobs.iter().flat_map(|&i| format!("{}\n", entries[i].oid.0).into_bytes()).collect();
            let args = os(&["cat-file", "--batch-check=%(objectname) %(objectsize)"]);
            let out = self.git.output_with_input(&self.git.invocation_for(Some(self.remote()), Some(&self.git_dir), &args, false), input)?;
            for (line, &i) in String::from_utf8_lossy(&out).lines().zip(&blobs) {
                let mut f = line.split(' ');
                if f.next() == Some(entries[i].oid.0.as_str()) {
                    entries[i].size = f.next().and_then(|s| s.parse().ok());
                }
            }
        }
        Ok(entries)
    }

    /// The blobs of the directory `path` in `commit` (with everything below it when
    /// `recursive`) that are not in the cache; never reaches the network.
    pub fn missing_blobs(&self, commit: &Oid, path: &[u8], recursive: bool) -> Result<Vec<Oid>> {
        let direct = self.tree(commit, path)?;
        let mut treeish = commit.0.as_bytes().to_vec();
        let trimmed = path.strip_suffix(b"/").unwrap_or(path);
        if trimmed.is_empty() {
            treeish.extend_from_slice(b"^{tree}");
        } else {
            treeish.push(b':');
            treeish.extend_from_slice(trimmed);
        }
        use std::os::unix::ffi::OsStringExt;
        let mut walk = vec![OsString::from("rev-list"), "--objects".into(), "--missing=print".into()];
        if !recursive {
            walk.push("--filter=tree:2".into());
        }
        walk.push(OsString::from_vec(treeish));
        let listed = self.local_os(&walk)?;
        let mut missing: Vec<Oid> =
            listed.split(|&b| b == b'\n').filter_map(|l| l.strip_prefix(b"?")).map(|o| Oid(String::from_utf8_lossy(o).trim().to_owned())).collect();
        if !recursive {
            let here: std::collections::HashSet<&str> = direct.iter().map(|e| e.oid.as_str()).collect();
            missing.retain(|o| here.contains(o.as_str()));
        }
        missing.sort();
        missing.dedup();
        Ok(missing)
    }

    /// Fetches the blobs `oids` (see [`Mount::missing_blobs`]) in one connection; returns how
    /// many were asked for (no connection for none).
    pub fn prefetch(&self, oids: &[Oid]) -> Result<usize> {
        if oids.is_empty() {
            return Ok(0);
        }
        let args = os(&[
            "-c",
            "fetch.negotiationAlgorithm=noop",
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--recurse-submodules=no",
            "--no-auto-maintenance",
            "--filter=blob:none",
            "--stdin",
            "origin",
        ]);
        let input: Vec<u8> = oids.iter().flat_map(|o| format!("{}\n", o.0).into_bytes()).collect();
        self.git.output_with_input(&self.git.invocation_for(Some(self.remote()), Some(&self.git_dir), &args, true), input)?;
        Ok(oids.len())
    }

    /// Streams the blob `oid`; a missing blob is fetched lazily from the server.
    pub fn open_blob(&self, oid: &Oid) -> Result<Blob> {
        let args = os(&["cat-file", "blob", oid.as_str()]);
        let stream = self.git.stream(&self.git.invocation_for(Some(self.remote()), Some(&self.git_dir), &args, true))?;
        Ok(Blob { stream })
    }
}
