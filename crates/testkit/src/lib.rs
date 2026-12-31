//! Hermetic fixtures (FC-QA-04): every test works in its own temporary directory, never in user
//! data. Only `rustix` (already in the graph) for hostile fixtures such as FIFOs.

pub mod git;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A unique temporary directory removed on drop (best effort; permissions are restored first).
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(tag: &str) -> TempDir {
        TempDir::new_in(&std::env::temp_dir(), tag)
    }

    /// A temporary directory under `base` (e.g. another filesystem for cross-device tests).
    pub fn new_in(base: &Path, tag: &str) -> TempDir {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        // Without links: macOS has its temporary directories behind one.
        let base = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
        let path = base.join(format!("filecraft-test-{tag}-{}-{n}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("create temp dir");
        TempDir { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Creates a file with the given content, creating parent directories.
    pub fn file(&self, rel: impl AsRef<Path>, content: &[u8]) -> PathBuf {
        let p = self.path.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(&p, content).expect("write file");
        p
    }

    pub fn dir(&self, rel: impl AsRef<Path>) -> PathBuf {
        let p = self.path.join(rel);
        std::fs::create_dir_all(&p).expect("create dir");
        p
    }

    /// A named pipe (FIFO), creating parent directories. Opening it for reading blocks until a
    /// writer appears, which makes it the hostile fixture for "never hang on special files".
    pub fn fifo(&self, rel: impl AsRef<Path>) -> PathBuf {
        let p = self.path.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        // mkfifo(1): macOS has no `mknodat` to call.
        let made = std::process::Command::new("mkfifo").arg(&p).status().expect("mkfifo(1)");
        assert!(made.success(), "mkfifo {}", p.display());
        p
    }
}

/// Runs `f` on its own thread and fails the test when it does not finish within `limit`: a hang
/// becomes a failure instead of a frozen test run. The stuck thread is left behind (the test
/// process ends with the run).
pub fn within<T: Send + 'static>(limit: std::time::Duration, what: &str, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    match rx.recv_timeout(limit) {
        Ok(v) => v,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("{what}: did not finish within {limit:?} (hang)"),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("{what}: panicked"),
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Runs the test `test` of this test binary as the unprivileged user `nobody` when the current
/// user is root (who bypasses directory permissions), instead of leaving such a test ignored
/// (review P6). Returns `true` in the process that should run the test body: an unprivileged
/// user, or the re-executed child. Without `setpriv(1)` the test fails as BLOCKED.
pub fn unprivileged(test: &str) -> bool {
    const CHILD: &str = "FC_UNPRIVILEGED_CHILD";
    if std::env::var_os(CHILD).is_some() || rustix::process::geteuid().as_raw() != 0 {
        return true;
    }
    let exe = std::env::current_exe().expect("test binary");
    let status = std::process::Command::new("setpriv")
        .args(["--reuid=65534", "--regid=65534", "--clear-groups", "--"])
        .arg(exe)
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .status()
        .expect("BLOCKED: setpriv(1) is needed to drop root for this test");
    assert!(status.success(), "{test} failed as user nobody (see its output above)");
    false
}

/// A stand-in for `filecraft --pty-child ARGV…` in tests of the built-in terminal (D-48): the test
/// binary must not start itself. util-linux `setsid --ctty` makes the program the leader of a
/// session whose terminal is its stdin, with the same process ID. Like the launcher it gives back
/// the signals that a test run started in the background ignores.
pub fn pty_helper(dir: &std::path::Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("pty-helper");
    if cfg!(target_os = "macos") {
        // No setsid(1) there; 0x20007461 is TIOCSCTTY.
        let text = "#!/usr/bin/perl\nuse POSIX;\nshift;\nsetsid();\nioctl(STDIN, 0x20007461, 0);\nexec { $ARGV[0] } @ARGV or die \"cannot start $ARGV[0]: $!\\n\";\n";
        std::fs::write(&path, text).expect("helper script");
    } else {
        std::fs::write(&path, "#!/bin/sh\nshift\nexec env --default-signal=HUP,INT,QUIT,TERM,CHLD,TSTP,TTIN,TTOU setsid --ctty \"$@\"\n")
            .expect("helper script");
    }
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("helper mode");
    path
}
