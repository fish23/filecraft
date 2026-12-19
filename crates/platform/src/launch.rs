//! Starting external programs (FC-OPEN-03): an exact argv, never a shell.

use std::ffi::OsString;
use std::path::PathBuf;

/// A program to start: `argv[0]` is the program, the rest its arguments, each passed as is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub argv: Vec<OsString>,
    /// Working directory; `None` keeps the caller's.
    pub cwd: Option<PathBuf>,
}

fn command(l: &Launch) -> std::io::Result<std::process::Command> {
    let (program, args) = l.argv.split_first().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "empty argv"))?;
    let mut c = std::process::Command::new(program);
    c.args(args);
    if let Some(d) = &l.cwd {
        c.current_dir(d);
    }
    Ok(c)
}

/// Starts `l` in the background: no shell, no terminal (stdin/stdout/stderr are /dev/null), in
/// a process group of its own (Ctrl+C in a terminal frontend does not reach it). A thread waits
/// for it, so it never lingers as a zombie. Returns the process id.
pub fn spawn_detached(l: &Launch) -> std::io::Result<u32> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    let mut c = command(l)?;
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
    let mut child = c.spawn()?;
    let id = child.id();
    std::thread::Builder::new().name("filecraft-reap".into()).spawn(move || {
        let _ = child.wait();
    })?;
    Ok(id)
}

/// What `l` writes to its standard output, at most `max` bytes, within `limit`; it sees no
/// input and no terminal, and is killed when it takes longer or writes more.
pub fn run_captured(l: &Launch, max: u64, limit: std::time::Duration) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    use std::process::Stdio;
    let mut c = command(l)?;
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let out = child.stdout.take();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("filecraft-capture".into()).spawn(move || {
        let mut bytes = Vec::new();
        let read = out.map(|o| o.take(max + 1).read_to_end(&mut bytes));
        let _ = tx.send(read.transpose().map(|_| bytes));
    })?;
    let got = rx.recv_timeout(limit);
    let ended = matches!(&got, Ok(Ok(b)) if b.len() as u64 <= max);
    if !ended {
        let _ = child.kill();
    }
    let _ = child.wait();
    match got {
        Ok(Ok(bytes)) if ended => Ok(bytes),
        Ok(Err(e)) => Err(e),
        _ => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "took too long or wrote too much")),
    }
}

/// Runs `l` in the caller's terminal and waits for it (a terminal frontend that has handed the
/// terminal over first).
pub fn run_foreground(l: &Launch) -> std::io::Result<std::process::ExitStatus> {
    command(l)?.status()
}

/// The first `name` in `$PATH` that is an executable file (`name` with a `/` is taken as is).
pub fn find_program(name: &str) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let runnable = |p: &std::path::Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if name.contains('/') {
        let p = std::path::PathBuf::from(name);
        return runnable(&p).then_some(p);
    }
    std::env::var_os("PATH").and_then(|path| std::env::split_paths(&path).map(|d| d.join(name)).find(|p| runnable(p)))
}

/// Whether two paths lead to the same directory (symbolic links resolved).
pub fn same_dir(a: &std::path::Path, b: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |p: &std::path::Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    a == b || id(a).is_some_and(|x| id(b) == Some(x))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_argv_is_refused_and_a_missing_program_named() {
        assert!(spawn_detached(&Launch { argv: Vec::new(), cwd: None }).is_err());
        let e = spawn_detached(&Launch { argv: vec!["/nonexistent/prog".into()], cwd: None }).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
        let st = run_foreground(&Launch { argv: vec!["/bin/sh".into(), "-c".into(), "exit 3".into()], cwd: None }).unwrap();
        assert_eq!(st.code(), Some(3));
    }
}
