//! Offline Git fixtures (SPEC §17.4): a source repository built with the system `git`, a fake
//! `ssh` that logs its argv and runs the remote command (`git-upload-pack '<path>'`) locally,
//! and a [`filecraft_git::Git`] with a private state directory. No network, no sshd.

#![allow(dead_code)]

use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use filecraft_git::{Git, Mount, Oid, RemoteUrl, SshConfig};
use filecraft_testkit::TempDir;

/// 300 000 deterministic pseudo-random bytes.
pub fn big_content() -> Vec<u8> {
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    (0..300_000)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

/// The non-UTF-8 file name in the fixture.
pub const LATIN1_NAME: &[u8] = b"caf\xe9.txt";

/// The system `git` (a build requirement, README).
pub fn system_git() -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH");
    std::env::split_paths(&path).map(|d| d.join("git")).find(|p| p.is_file()).expect("system git in PATH")
}

/// Runs the system `git` for fixtures only: isolated from the developer's configuration.
pub fn fixture_git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new(system_git())
        .args(["-c", "user.name=Fixture", "-c", "user.email=fixture@example.com", "-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_DATE", "2026-12-12T12:00:00+01:00")
        .env("GIT_COMMITTER_DATE", "2026-12-12T12:00:00+01:00")
        .output()
        .expect("run fixture git");
    assert!(out.status.success(), "fixture git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).expect("utf-8").trim().to_owned()
}

/// What the fake `ssh` does instead of connecting.
pub enum SshMode {
    Serve,
    HostKeyUnknown,
    HostKeyChanged,
    Denied,
}

pub struct Fixture {
    pub tmp: TempDir,
    /// The source ("server") repository.
    pub src: PathBuf,
    /// Commit 1 on `main` (tags `v1` annotated, `light` lightweight).
    pub c1: String,
    /// Commit 2 on `dev`.
    pub c2: String,
    pub git: Git,
    pub ssh: SshConfig,
    /// One line per start of the fake `ssh`: its arguments.
    pub ssh_log: PathBuf,
    mode_file: PathBuf,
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
        let src = tmp.dir("src");
        fixture_git(&src, &["init", "-q"]);
        tmp.file("src/d/a.txt", b"hello\n");
        tmp.file("src/big.bin", &big_content());
        tmp.file("src/run.sh", b"#!/bin/sh\necho run\n");
        std::fs::set_permissions(src.join("run.sh"), std::fs::Permissions::from_mode(0o755)).expect("chmod");
        std::os::unix::fs::symlink("d/a.txt", src.join("link")).expect("symlink");
        std::fs::write(src.join(std::ffi::OsStr::from_bytes(LATIN1_NAME)), b"latin1\n").expect("latin1 name");
        fixture_git(&src, &["add", "-A"]);
        fixture_git(&src, &["update-index", "--add", "--cacheinfo", "160000,1111111111111111111111111111111111111111,sub"]);
        fixture_git(&src, &["commit", "-q", "-m", "one"]);
        let c1 = fixture_git(&src, &["rev-parse", "HEAD"]);
        fixture_git(&src, &["tag", "-a", "v1", "-m", "release one"]);
        fixture_git(&src, &["tag", "light"]);
        fixture_git(&src, &["checkout", "-q", "-b", "dev"]);
        tmp.file("src/dev.txt", b"dev\n");
        // Only dev.txt: `add -A` would drop the gitlink `sub`, which has no directory.
        fixture_git(&src, &["add", "dev.txt"]);
        fixture_git(&src, &["commit", "-q", "-m", "two"]);
        let c2 = fixture_git(&src, &["rev-parse", "HEAD"]);
        fixture_git(&src, &["checkout", "-q", "main"]);

        let ssh_log = tmp.path().join("ssh.log");
        let mode_file = tmp.path().join("ssh.mode");
        let fake = tmp.file(
            "bin/fake-ssh",
            format!(
                r#"#!/bin/sh
printf '%s\n' "$*" >> '{log}'
case "$(cat '{mode}' 2>/dev/null)" in
  unknown) echo "No ED25519 host key is known for fakehost and you have requested strict checking." >&2; echo "Host key verification failed." >&2; exit 255;;
  changed) echo "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @" >&2; echo "Host key verification failed." >&2; exit 255;;
  denied) echo "git@fakehost: Permission denied (publickey)." >&2; exit 255;;
esac
for last; do :; done
GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=uploadpack.allowFilter GIT_CONFIG_VALUE_0=true exec sh -c "$last"
"#,
                log = ssh_log.display(),
                mode = mode_file.display()
            )
            .as_bytes(),
        );
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).expect("chmod fake ssh");
        let state = tmp.dir(state);
        let cache_root = tmp.dir(cache);
        let git = Git::new(&system_git(), &state).expect("system git is supported");
        let ssh = SshConfig { program: fake, known_hosts: tmp.file("known_hosts", b""), identity_agent: None };
        Fixture { tmp, src, c1, c2, git, ssh, ssh_log, mode_file, cache_root }
    }

    pub fn url(&self) -> RemoteUrl {
        RemoteUrl::parse(&format!("ssh://git@fakehost{}", self.src.display())).expect("fixture url")
    }

    pub fn git_dir(&self, name: &str) -> PathBuf {
        self.cache_root.join(format!("{name}.git"))
    }

    pub fn open(&self, name: &str) -> Mount {
        Mount::open(&self.git, &self.ssh, &self.url(), &self.git_dir(name)).expect("open mount")
    }

    pub fn set_mode(&self, mode: SshMode) {
        let text = match mode {
            SshMode::Serve => "",
            SshMode::HostKeyUnknown => "unknown",
            SshMode::HostKeyChanged => "changed",
            SshMode::Denied => "denied",
        };
        std::fs::write(&self.mode_file, text).expect("ssh mode");
    }

    /// The fake `ssh` starts so far, one argument line each.
    pub fn ssh_calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.ssh_log).map(|t| t.lines().map(str::to_owned).collect()).unwrap_or_default()
    }

    /// Adds a commit on `main` in the source repository; returns its id.
    pub fn commit_on_main(&self, file: &str, content: &[u8]) -> String {
        self.tmp.file(format!("src/{file}"), content);
        fixture_git(&self.src, &["add", file]);
        fixture_git(&self.src, &["commit", "-q", "-m", file]);
        fixture_git(&self.src, &["rev-parse", "HEAD"])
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
