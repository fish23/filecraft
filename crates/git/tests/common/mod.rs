//! Offline Git fixtures (SPEC §17.4) on top of `filecraft_testkit::git`: a [`GitServer`] reached
//! through a fake `ssh`, and a [`filecraft_git::Git`] with a private state directory.

#![allow(dead_code)]

use std::path::PathBuf;

use filecraft_git::{Git, Mount, Oid, RemoteUrl, SshConfig};
#[allow(unused_imports)]
pub use filecraft_testkit::git::{LATIN1_NAME, SshMode, big_content, fixture_git, system_git};
use filecraft_testkit::TempDir;
use filecraft_testkit::git::GitServer;

pub struct Fixture {
    pub tmp: TempDir,
    pub server: GitServer,
    /// The source ("server") repository.
    pub src: PathBuf,
    /// Commit 1 on `main` (tags `v1` annotated, `light` lightweight).
    pub c1: String,
    /// Commit 2 on `dev`.
    pub c2: String,
    pub git: Git,
    pub ssh: SshConfig,
    /// Where caches go (`<cache_root>/<name>.git`).
    pub cache_root: PathBuf,
}

impl Fixture {
    pub fn new(tag: &str) -> Fixture {
        Fixture::with_dirs(tag, "state", "cache")
    }

    /// `state` and `cache` are relative to the temporary directory and may contain spaces or
    /// quotes (the SSH command goes through git's `sh`).
    pub fn with_dirs(tag: &str, state: &str, cache: &str) -> Fixture {
        let tmp = TempDir::new(tag);
        let server = GitServer::new(&tmp, "src");
        let state = tmp.dir(state);
        let cache_root = tmp.dir(cache);
        let git = Git::new(&system_git(), &state).expect("system git is supported");
        let ssh = SshConfig { program: server.ssh.clone(), known_hosts: tmp.file("known_hosts", b""), identity_agent: None };
        let (src, c1, c2) = (server.src.clone(), server.c1.clone(), server.c2.clone());
        Fixture { tmp, server, src, c1, c2, git, ssh, cache_root }
    }

    pub fn url(&self) -> RemoteUrl {
        RemoteUrl::parse(&self.server.url()).expect("fixture url")
    }

    pub fn git_dir(&self, name: &str) -> PathBuf {
        self.cache_root.join(format!("{name}.git"))
    }

    pub fn open(&self, name: &str) -> Mount {
        Mount::open(&self.git, &self.ssh, &self.url(), &self.git_dir(name)).expect("open mount")
    }

    pub fn set_mode(&self, mode: SshMode) {
        self.server.set_mode(mode);
    }

    /// The fake `ssh` starts so far, one argument line each.
    pub fn ssh_calls(&self) -> Vec<String> {
        self.server.ssh_calls()
    }

    /// Adds a commit on `main` in the source repository; returns its id.
    pub fn commit_on_main(&self, file: &str, content: &[u8]) -> String {
        self.server.commit_on_main(file, content)
    }
}

pub fn oid(hex: &str, m: &Mount) -> Oid {
    m.resolve(hex).expect("resolve fixture commit")
}

pub fn read_all(mut r: impl std::io::Read) -> std::io::Result<Vec<u8>> {
    let mut v = Vec::new();
    r.read_to_end(&mut v)?;
    Ok(v)
}
