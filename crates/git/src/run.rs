//! The only place in FileCraft that starts `git` (SPEC §17.2, §17.4; D-36). Checked by
//! `cargo xtask release-audit`: no `Command::new` elsewhere outside `filecraft-platform`.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};

use crate::{ErrorCode, Git, GitError, Invocation, Result};

/// Fixed search path for the helpers git starts itself (`sh` for `core.sshCommand`).
const PATH: &str = "/usr/local/bin:/usr/bin:/bin";
const MINIMUM: (u32, u32, u32) = (2, 32, 0);

/// `'…'` for `sh`: git runs `core.sshCommand` through the shell. Bytes stay as they are.
fn shell_quote(s: &OsStr) -> OsString {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let mut out = vec![b'\''];
    for &b in s.as_bytes() {
        if b == b'\'' {
            out.extend_from_slice(b"'\\''");
        } else {
            out.push(b);
        }
    }
    out.push(b'\'');
    OsString::from_vec(out)
}

/// How a run of git may reach a server: over SSH with the generated configuration, or over
/// HTTPS with verified TLS (the mount's own CA file, if it names one).
#[derive(Clone, Copy)]
pub(crate) enum Remote<'a> {
    Ssh { program: &'a Path, config: &'a Path },
    Https { ca_file: Option<&'a Path> },
}

/// Parses `git version X.Y[.Z][anything]`.
fn parse_version(out: &str) -> Option<(u32, u32, u32)> {
    let rest = out.lines().next()?.strip_prefix("git version ")?;
    let mut nums = rest.split(|c: char| !c.is_ascii_digit()).take(3).map(|n| n.parse::<u32>().ok());
    let major = nums.next()??;
    let minor = nums.next()??;
    let patch = nums.next().flatten().unwrap_or(0);
    Some((major, minor, patch))
}

/// Turns git's (and ssh's) diagnostics into a stable code; the message is the last lines.
pub(crate) fn classify(stderr: &[u8]) -> GitError {
    let text = String::from_utf8_lossy(stderr);
    let code = if text.contains("server certificate verification failed")
        || text.contains("SSL certificate problem")
        || text.contains("certificate verify failed")
    {
        ErrorCode::CertificateInvalid
    } else if ["returned error: 301", "returned error: 302", "returned error: 303", "returned error: 307", "returned error: 308"]
        .iter()
        .any(|s| text.contains(s))
    {
        ErrorCode::RedirectRefused
    } else if text.contains("Authentication failed")
        || text.contains("could not read Username")
        || text.contains("terminal prompts disabled")
        || text.contains("returned error: 401")
        || text.contains("returned error: 403")
    {
        ErrorCode::AuthenticationRequired
    } else if text.contains("repository '") && text.contains("' not found") {
        ErrorCode::NotFound
    } else if text.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        ErrorCode::HostKeyChanged
    } else if text.contains("Host key verification failed") || text.contains("host key is known") {
        ErrorCode::HostKeyUnknown
    } else if text.contains("Permission denied (") {
        ErrorCode::AuthenticationRequired
    } else if text.contains("transport '") && text.contains("not allowed") {
        ErrorCode::UnsupportedTransport
    } else {
        ErrorCode::Git
    };
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(3)..].join(" | ");
    GitError { code, message: tail.chars().take(500).collect() }
}

impl Git {
    /// Runs `git --version` isolated; creates `state_dir/home` and `state_dir/work`.
    pub fn new(program: &Path, state_dir: &Path) -> Result<Git> {
        let not_found = |why: String| GitError { code: ErrorCode::GitNotFound, message: why };
        if !program.is_file() {
            return Err(not_found(format!("no git at {}", program.display())));
        }
        for d in ["home", "work"] {
            std::fs::create_dir_all(state_dir.join(d))
                .map_err(|e| GitError { code: ErrorCode::Git, message: format!("cannot create {}: {e}", state_dir.join(d).display()) })?;
        }
        let mut git = Git { program: program.to_owned(), version: (0, 0, 0), state: state_dir.to_owned() };
        let out = git
            .command(&git.invocation_for(None, None, &[OsString::from("--version")], true))
            .stdin(Stdio::null())
            .output()
            .map_err(|e| not_found(format!("cannot start {}: {e}", program.display())))?;
        let version = parse_version(&String::from_utf8_lossy(&out.stdout))
            .filter(|_| out.status.success())
            .ok_or_else(|| not_found(format!("{} is not git", program.display())))?;
        if version < MINIMUM {
            return Err(GitError {
                code: ErrorCode::GitTooOld,
                message: format!("git {}.{}.{} is older than 2.32", version.0, version.1, version.2),
            });
        }
        git.version = version;
        Ok(git)
    }

    /// The invocation of `git <args>` for the repository `git_dir` (if any) over SSH (`ssh`:
    /// the program and the generated configuration file).
    pub fn invocation(&self, ssh: Option<(&Path, &Path)>, git_dir: Option<&Path>, args: &[OsString]) -> Invocation {
        self.invocation_for(ssh.map(|(program, config)| Remote::Ssh { program, config }), git_dir, args, true)
    }

    /// The invocation of `git <args>` for an HTTPS mount (`ca_file`: the only CA trusted).
    pub fn invocation_https(&self, ca_file: Option<&Path>, git_dir: Option<&Path>, args: &[OsString]) -> Invocation {
        self.invocation_for(Some(Remote::Https { ca_file }), git_dir, args, true)
    }

    /// `lazy = false` forbids fetching missing objects (`GIT_NO_LAZY_FETCH`): local reads never
    /// reach the network.
    pub(crate) fn invocation_for(&self, remote: Option<Remote<'_>>, git_dir: Option<&Path>, args: &[OsString], lazy: bool) -> Invocation {
        let mut a: Vec<OsString> = Vec::new();
        let mut config = |kv: OsString| {
            a.push("-c".into());
            a.push(kv);
        };
        // No background maintenance or gc processes outside our control.
        for kv in
            ["protocol.allow=never", "credential.helper=", "core.hooksPath=/dev/null", "core.fsmonitor=false", "maintenance.auto=false", "gc.auto=0"]
        {
            config(kv.into());
        }
        match remote {
            Some(Remote::Ssh { program, config: file }) => {
                config("protocol.ssh.allow=always".into());
                let mut cmd = OsString::from("core.sshCommand=");
                cmd.push(shell_quote(program.as_os_str()));
                cmd.push(" -F ");
                cmd.push(shell_quote(file.as_os_str()));
                config(cmd);
                config("ssh.variant=ssh".into());
            }
            Some(Remote::Https { ca_file }) => {
                for kv in ["protocol.https.allow=always", "http.followRedirects=false", "http.sslVerify=true", "http.proxy="] {
                    config(kv.into());
                }
                if let Some(ca) = ca_file {
                    let mut kv = OsString::from("http.sslCAInfo=");
                    kv.push(ca);
                    config(kv);
                }
            }
            None => {}
        }
        if let Some(d) = git_dir {
            let mut g = OsString::from("--git-dir=");
            g.push(d);
            a.push(g);
        }
        a.extend(args.iter().cloned());
        let home = self.state.join("home");
        let mut env: Vec<(OsString, OsString)> = vec![
            ("PATH".into(), PATH.into()),
            ("LANG".into(), "C".into()),
            ("LC_ALL".into(), "C".into()),
            ("HOME".into(), home.clone().into()),
            ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            ("GIT_CONFIG_SYSTEM".into(), "/dev/null".into()),
            ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
            ("GIT_TERMINAL_PROMPT".into(), "0".into()),
            ("GIT_CEILING_DIRECTORIES".into(), self.state.clone().into()),
        ];
        if !lazy {
            env.push(("GIT_NO_LAZY_FETCH".into(), "1".into()));
        }
        Invocation { program: self.program.clone(), args: a, env, cwd: self.state.join("work") }
    }

    pub(crate) fn command(&self, inv: &Invocation) -> Command {
        let mut c = Command::new(&inv.program);
        c.args(&inv.args).env_clear().envs(inv.env.iter().map(|(k, v)| (k, v))).current_dir(&inv.cwd);
        c
    }

    /// Runs to the end; stdout on success, a classified error otherwise.
    pub(crate) fn output(&self, inv: &Invocation) -> Result<Vec<u8>> {
        let out = self
            .command(inv)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| GitError { code: ErrorCode::GitNotFound, message: format!("cannot start git: {e}") })?;
        if out.status.success() { Ok(out.stdout) } else { Err(classify(&out.stderr)) }
    }

    /// Runs with `input` on stdin (written by a thread, so a full stdout never blocks it).
    pub(crate) fn output_with_input(&self, inv: &Invocation, input: Vec<u8>) -> Result<Vec<u8>> {
        use std::io::Write;
        let start = |e: std::io::Error| GitError { code: ErrorCode::GitNotFound, message: format!("cannot start git: {e}") };
        let mut child = self.command(inv).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(start)?;
        let mut stdin = child.stdin.take();
        let writer = std::thread::Builder::new()
            .name("filecraft-git-stdin".into())
            .spawn(move || {
                if let Some(s) = stdin.as_mut() {
                    let _ = s.write_all(&input);
                }
            })
            .map_err(|e| GitError { code: ErrorCode::Git, message: format!("cannot start a thread: {e}") })?;
        let out = child.wait_with_output().map_err(start)?;
        let _ = writer.join();
        if out.status.success() { Ok(out.stdout) } else { Err(classify(&out.stderr)) }
    }

    /// Starts with stdout as a stream; stderr is collected by a thread (it never blocks git).
    pub(crate) fn stream(&self, inv: &Invocation) -> Result<Stream> {
        let mut child = self
            .command(inv)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| GitError { code: ErrorCode::GitNotFound, message: format!("cannot start git: {e}") })?;
        let stdout = child.stdout.take();
        let mut stderr = child.stderr.take();
        let errors = std::thread::Builder::new()
            .name("filecraft-git-stderr".into())
            .spawn(move || {
                let mut v = Vec::new();
                if let Some(s) = stderr.as_mut() {
                    let _ = s.read_to_end(&mut v);
                }
                v
            })
            .map_err(|e| GitError { code: ErrorCode::Git, message: format!("cannot start a thread: {e}") })?;
        Ok(Stream { child: Some(child), stdout, errors: Some(errors) })
    }
}

/// A running git whose stdout is read as a stream; finished (and reaped) at EOF or on drop.
pub(crate) struct Stream {
    child: Option<Child>,
    stdout: Option<ChildStdout>,
    errors: Option<std::thread::JoinHandle<Vec<u8>>>,
}

impl Stream {
    fn finish(&mut self) -> std::io::Result<()> {
        self.stdout = None;
        let Some(mut child) = self.child.take() else { return Ok(()) };
        let status = child.wait()?;
        let stderr = self.errors.take().and_then(|h| h.join().ok()).unwrap_or_default();
        if status.success() { Ok(()) } else { Err(std::io::Error::other(classify(&stderr))) }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let Some(out) = self.stdout.as_mut() else { return Ok(0) };
        let n = out.read(buf)?;
        if n == 0 && !buf.is_empty() {
            self.finish()?;
        }
        Ok(n)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stdout = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(h) = self.errors.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_parse() {
        assert_eq!(parse_version("git version 2.43.0\n"), Some((2, 43, 0)));
        assert_eq!(parse_version("git version 2.32"), Some((2, 32, 0)));
        assert_eq!(parse_version("git version 2.39.3 (Apple Git-146)"), Some((2, 39, 3)));
        assert_eq!(parse_version("hello"), None);
    }

    #[test]
    fn shell_quoting_survives_quotes() {
        assert_eq!(shell_quote(OsStr::new("/a b/c'd")), OsString::from("'/a b/c'\\''d'"));
    }
}
