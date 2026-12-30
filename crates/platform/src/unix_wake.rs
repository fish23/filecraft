//! Waiting for the keyboard and for FileCraft's own threads at once (the TUI's main loop, D-48):
//! without it output of the built-in terminal would show only at the next tick.

use std::io::IsTerminal;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::{FdFlags, fcntl_setfd};

pub struct WakePipe {
    read: OwnedFd,
    write: Arc<OwnedFd>,
}

impl WakePipe {
    pub fn new() -> std::io::Result<WakePipe> {
        // Not `pipe2`, which macOS does not have.
        let (read, write) = rustix::pipe::pipe()?;
        for end in [&read, &write] {
            fcntl_setfd(end, FdFlags::CLOEXEC)?;
            fcntl_setfl(end, fcntl_getfl(end)? | OFlags::NONBLOCK)?;
        }
        Ok(WakePipe { read, write: Arc::new(write) })
    }

    /// Ends the current or the next [`WakePipe::wait`]; callable from any thread.
    pub fn waker(&self) -> Arc<dyn Fn() + Send + Sync> {
        let write = self.write.clone();
        // A full pipe is as good as one more byte.
        Arc::new(move || {
            let _ = rustix::io::write(&*write, &[1]);
        })
    }

    /// Waits for input on the terminal at stdin, a wake-up, a signal or `limit`. `false` when
    /// stdin is no terminal (the caller waits its own way).
    pub fn wait(&self, limit: Duration) -> bool {
        let stdin = std::io::stdin();
        if !stdin.is_terminal() {
            return false;
        }
        let limit = Timespec { tv_sec: i64::try_from(limit.as_secs()).unwrap_or(i64::MAX), tv_nsec: i64::from(limit.subsec_nanos()) };
        let mut fds = [PollFd::new(&stdin, PollFlags::IN), PollFd::new(&self.read, PollFlags::IN)];
        let _ = poll(&mut fds, Some(&limit));
        let mut buf = [0u8; 64];
        while rustix::io::read(&self.read, &mut buf).is_ok_and(|n| n == buf.len()) {}
        true
    }
}
