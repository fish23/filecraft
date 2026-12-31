//! A program on a pseudoterminal, without `unsafe`: the program is started through a helper
//! (`filecraft --pty-child`, [`child_main`]) that makes itself the leader of a new session with
//! the pseudoterminal as its controlling terminal and then becomes the program, so shells have
//! job control.
//!
//! Three threads serve one terminal: output to a bounded queue, input from a queue, the wait for
//! the end. All of them watch a pipe; closing it stops them, which closes the pseudoterminal,
//! and the kernel hangs up on whatever still runs there.

use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{Mode, OFlags};
use rustix::io::{FdFlags, fcntl_setfd};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{LocalModes, Winsize, tcgetattr, tcgetpgrp, tcsetwinsize};

use crate::Options;

/// The launcher's flag that turns it into the helper.
pub const CHILD_FLAG: &str = "--pty-child";

/// One piece of output, and how many wait before the program has to.
const PIECE: usize = 16 << 10;
const QUEUE: usize = 16;
/// How long a shell may take to end after the hang-up before it is killed.
const GRACE: Duration = Duration::from_secs(2);

pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// `filecraft --pty-child PROGRAM ARGS…`: becomes PROGRAM; returns only the reason why not.
pub fn child_main(argv: &[OsString]) -> std::io::Error {
    let Some((program, args)) = argv.split_first() else { return std::io::ErrorKind::InvalidInput.into() };
    if let Err(e) = rustix::process::setsid().and_then(|_| rustix::process::ioctl_tiocsctty(std::io::stdin())) {
        return e.into();
    }
    // What does not exist is left to the plain start below, whose error names it.
    let there = |p: &std::path::Path| std::fs::metadata(p).is_ok_and(|m| m.is_file());
    let found = there(program.as_ref())
        || !program.as_encoded_bytes().contains(&b'/')
            && std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|d| there(&d.join(program))));
    if found && ignored_signals() != 0 && !program.as_encoded_bytes().contains(&b'=') {
        let reset = |c: &mut Command| {
            c.arg("--default-signal=HUP,INT,QUIT,TERM,CHLD,TSTP,TTIN,TTOU");
        };
        // An `env` without this option (before coreutils 8.31, busybox) must not cost the shell.
        let mut probe = Command::new("env");
        reset(&mut probe);
        if probe.arg("true").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) {
            let mut env = Command::new("env");
            reset(&mut env);
            return env.arg(program).args(args).exec();
        }
    }
    Command::new(program).args(args).exec()
}

/// Signals of the terminal and of job control this process ignores. Started by a script in the
/// background (`filecraft &`) or by `nohup`, FileCraft inherits that, and a shell that inherits
/// it from here cannot be given back its Ctrl+C: programs keep what was ignored at their start.
fn ignored_signals() -> u64 {
    const OURS: u64 = {
        // HUP INT QUIT, TERM CHLD, TSTP TTIN TTOU (the same numbers on x86-64 and ARM64).
        0b111 | 1 << 14 | 1 << 16 | 0b111 << 19
    };
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let mask = status.lines().find_map(|l| l.strip_prefix("SigIgn:")).and_then(|v| u64::from_str_radix(v.trim(), 16).ok());
    mask.unwrap_or(0) & OURS
}

/// Where the process `pid` is.
pub(crate) fn working_directory(pid: u32) -> Option<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    return filecraft_macsys::working_directory(pid);
    // fs-audit: allow (the process's own entry in /proc, not a user path)
    #[cfg(not(target_os = "macos"))]
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

pub struct Pty {
    master: OwnedFd,
    pid: u32,
    input: Sender<Vec<u8>>,
    pub output: Receiver<Vec<u8>>,
    /// The program ended / everything it wrote was read.
    ended: Arc<AtomicBool>,
    drained: Arc<AtomicBool>,
    /// The shell edits its line itself (bash, zsh, fish), seen at a prompt.
    edits: AtomicBool,
    /// Dropping it stops the threads.
    _stop: OwnedFd,
}

fn winsize(rows: u16, cols: u16) -> Winsize {
    Winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 }
}

/// Waits until `fd` is ready; `false` when the terminal is being closed.
fn ready(fd: &OwnedFd, want: PollFlags, stop: &OwnedFd) -> bool {
    loop {
        let mut fds = [PollFd::new(fd, want), PollFd::new(stop, PollFlags::IN)];
        match poll(&mut fds, None) {
            Err(rustix::io::Errno::INTR) => {}
            Err(_) => return false,
            Ok(_) if !fds[1].revents().is_empty() => return false,
            Ok(_) if !fds[0].revents().is_empty() => return true,
            Ok(_) => {}
        }
    }
}

/// A pipe no started program inherits (not `pipe2`, which macOS does not have).
fn private_pipe() -> std::io::Result<(OwnedFd, OwnedFd)> {
    let (read, write) = rustix::pipe::pipe()?;
    fcntl_setfd(&read, FdFlags::CLOEXEC)?;
    fcntl_setfd(&write, FdFlags::CLOEXEC)?;
    Ok((read, write))
}

fn thread(name: &str, f: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    std::thread::Builder::new().name(name.into()).spawn(f).map(drop)
}

impl Pty {
    pub fn spawn(o: &Options, wake: Wake) -> std::io::Result<Pty> {
        if o.argv.is_empty() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "no program to run in the terminal"));
        }
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
        fcntl_setfd(&master, FdFlags::CLOEXEC)?;
        grantpt(&master)?;
        unlockpt(&master)?;
        let slave = rustix::fs::open(ptsname(&master, Vec::new())?, OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC, Mode::empty())?;
        // On the program's side, after it is open: macOS gives the size no place before that.
        tcsetwinsize(&slave, winsize(o.rows, o.cols))?;
        rustix::io::ioctl_fionbio(&master, true)?;
        let (stopped, stop) = private_pipe()?;

        let mut c = Command::new(&o.helper);
        c.arg(CHILD_FLAG).args(&o.argv);
        // What another terminal said about itself does not hold here.
        for k in ["COLUMNS", "LINES", "TERMCAP", "WINDOWID", "VTE_VERSION", "TERM_PROGRAM_VERSION"] {
            c.env_remove(k);
        }
        c.env("TERM", "xterm-256color").env("COLORTERM", "truecolor").env("TERM_PROGRAM", "FileCraft").envs(o.env.iter().cloned());
        if let Some(d) = &o.cwd {
            c.current_dir(d).env("PWD", d);
        }
        c.stdin(Stdio::from(slave.try_clone()?)).stdout(Stdio::from(slave.try_clone()?)).stderr(Stdio::from(slave));
        let child = c.spawn()?;
        drop(c); // and with it our copies of the program's side

        let pid = child.id();
        let (out_tx, output) = sync_channel(QUEUE);
        let (input, in_rx) = channel();
        let (ended, drained) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        wait_for(child, master.try_clone()?, stopped.try_clone()?, ended.clone(), wake.clone())?;
        let reader = (master.try_clone()?, stopped.try_clone()?, drained.clone());
        thread("filecraft-term-out", move || {
            read_output(reader.0, &reader.1, &out_tx, &wake);
            reader.2.store(true, Ordering::SeqCst);
            wake();
        })?;
        let writer = master.try_clone()?;
        thread("filecraft-term-in", move || write_input(writer, &stopped, &in_rx))?;
        Ok(Pty { master, pid, input, output, ended, drained, edits: AtomicBool::new(false), _stop: stop })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Closes the terminal and waits up to `limit` for the program to end (when FileCraft itself
    /// is about to: its threads would not live to see it).
    pub fn close(self, limit: Duration) {
        let ended = self.ended.clone();
        drop(self);
        let start = std::time::Instant::now();
        while !ended.load(Ordering::SeqCst) && start.elapsed() < limit {
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Hands `bytes` to the program; never waits for it.
    pub fn write(&self, bytes: Vec<u8>) {
        let _ = self.input.send(bytes);
    }

    pub fn resize(&self, rows: u16, cols: u16) {
        let _ = tcsetwinsize(&self.master, winsize(rows, cols));
    }

    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    pub fn drained(&self) -> bool {
        self.drained.load(Ordering::SeqCst)
    }

    /// The shell does not wait at its prompt: another program has the terminal's foreground, or
    /// the shell itself runs something (`read`, a loop). A shell that edits its line switches the
    /// terminal's own line editing off at the prompt and on again for whatever it runs.
    pub fn busy(&self) -> bool {
        if self.ended() {
            return false;
        }
        if tcgetpgrp(&self.master).is_ok_and(|g| g.as_raw_nonzero().get().unsigned_abs() != self.pid) {
            return true;
        }
        let at_prompt = tcgetattr(&self.master).is_ok_and(|t| !t.local_modes.contains(LocalModes::ICANON));
        if at_prompt {
            self.edits.store(true, Ordering::Relaxed);
        }
        !at_prompt && self.edits.load(Ordering::Relaxed)
    }
}

fn read_output(master: OwnedFd, stop: &OwnedFd, out: &SyncSender<Vec<u8>>, wake: &Wake) {
    let mut master = File::from(master);
    let mut buf = vec![0u8; PIECE];
    loop {
        match master.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => {
                // A full queue holds the program up, as a slow terminal does.
                if out.send(buf[..n].to_vec()).is_err() {
                    return;
                }
                wake();
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                let Ok(fd) = master.as_fd().try_clone_to_owned() else { return };
                if !ready(&fd, PollFlags::IN, stop) {
                    return;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return, // EIO: nobody has the terminal open any more
        }
    }
}

fn write_input(master: OwnedFd, stop: &OwnedFd, input: &Receiver<Vec<u8>>) {
    let Ok(fd) = master.try_clone() else { return };
    let mut master = File::from(master);
    for bytes in input {
        let mut rest = &bytes[..];
        while !rest.is_empty() {
            match master.write(rest) {
                Ok(n) => rest = &rest[n..],
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if !ready(&fd, PollFlags::OUT, stop) {
                        return;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return,
            }
        }
    }
}

/// Waits for the program on a thread of its own. When the terminal is closed the program is told
/// first (SIGHUP) and keeps the terminal until it ended, at most [`GRACE`], so a shell can end in
/// order. Then `master`, the last handle, goes, and the kernel hangs up on whatever is left.
fn wait_for(mut child: Child, master: OwnedFd, stop: OwnedFd, ended: Arc<AtomicBool>, wake: Wake) -> std::io::Result<()> {
    use rustix::process::{Signal, kill_process};
    let pid = i32::try_from(child.id()).ok().and_then(rustix::process::Pid::from_raw);
    // The program is waited for on a thread that only looks (`WNOWAIT`): its number stays taken
    // until `child.wait()` below, so the signal never reaches another program. Works without
    // Linux's `pidfd`. When it is over, the pipe's other end closes.
    let (over, running) = private_pipe()?;
    if let Some(pid) = pid {
        thread("filecraft-term-pid", move || {
            use rustix::process::{WaitId, WaitIdOptions, waitid};
            while matches!(waitid(WaitId::Pid(pid), WaitIdOptions::EXITED | WaitIdOptions::NOWAIT), Err(rustix::io::Errno::INTR)) {}
            drop(running);
        })?;
    }
    thread("filecraft-term-end", move || {
        if let Some(pid) = pid
            && !ready(&over, PollFlags::IN, &stop)
        {
            let _ = kill_process(pid, Signal::HUP);
            let limit = Timespec { tv_sec: GRACE.as_secs() as i64, tv_nsec: 0 };
            if !poll(&mut [PollFd::new(&over, PollFlags::IN)], Some(&limit)).is_ok_and(|n| n > 0) {
                let _ = child.kill();
            }
        }
        let _ = child.wait();
        drop(master);
        ended.store(true, Ordering::SeqCst);
        wake();
    })
}
