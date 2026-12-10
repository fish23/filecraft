//! Directory change notifications (FC-PNL-05) with inotify. Event-driven: one thread blocks in
//! `poll` on the inotify fd and a wake-up pipe; no periodic polling (FC-ECO-01).

use std::collections::HashMap;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use filecraft_model::{ErrorCode, FcError, RawPath};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;

/// A watched directory. The same directory watched twice shares an ID (the kernel's `wd`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct WatchId(i32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WatchEvent {
    /// Something inside the directory, or the directory itself, changed.
    Changed(WatchId),
    /// The kernel queue overflowed: anything may have changed.
    Overflow,
}

const FLAGS: WatchFlags = WatchFlags::CREATE
    .union(WatchFlags::DELETE)
    .union(WatchFlags::MOVED_FROM)
    .union(WatchFlags::MOVED_TO)
    .union(WatchFlags::CLOSE_WRITE)
    .union(WatchFlags::ATTRIB)
    .union(WatchFlags::DELETE_SELF)
    .union(WatchFlags::MOVE_SELF)
    .union(WatchFlags::ONLYDIR);

pub struct Watcher {
    fd: Arc<OwnedFd>,
    stop: Option<OwnedFd>,
    thread: Option<JoinHandle<()>>,
    refs: Mutex<HashMap<i32, usize>>,
}

impl Watcher {
    /// Starts the watcher thread; `on_event` runs on that thread and must be cheap (send to a
    /// channel and wake the host).
    pub fn new(on_event: impl Fn(WatchEvent) + Send + 'static) -> Result<Watcher, FcError> {
        let io = |e: Errno| FcError::new(ErrorCode::Io, format!("inotify: {e}"));
        let fd = Arc::new(inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).map_err(io)?);
        let (stop_read, stop_write) = rustix::pipe::pipe().map_err(io)?;
        let thread_fd = fd.clone();
        let thread = std::thread::Builder::new()
            .name("filecraft-watch".into())
            .spawn(move || watch_loop(&thread_fd, &stop_read, &on_event))
            .map_err(|e| FcError::new(ErrorCode::Io, format!("watch thread: {e}")))?;
        Ok(Watcher { fd, stop: Some(stop_write), thread: Some(thread), refs: Mutex::new(HashMap::new()) })
    }

    /// Watches a directory (reference counted per directory).
    pub fn watch(&self, dir: &RawPath) -> Result<WatchId, FcError> {
        let wd = inotify::add_watch(&*self.fd, dir.as_bytes(), FLAGS).map_err(|e| FcError::new(ErrorCode::Io, format!("inotify_add_watch: {e}")))?;
        *self.refs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).entry(wd).or_insert(0) += 1;
        Ok(WatchId(wd))
    }

    pub fn unwatch(&self, id: WatchId) {
        let mut refs = self.refs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(n) = refs.get_mut(&id.0) {
            *n -= 1;
            if *n == 0 {
                refs.remove(&id.0);
                // The directory may already be gone (the kernel dropped the watch): ignore.
                let _ = inotify::remove_watch(&*self.fd, id.0);
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        drop(self.stop.take()); // closing the write end wakes the thread with POLLHUP
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn watch_loop(fd: &OwnedFd, stop: &OwnedFd, on_event: &dyn Fn(WatchEvent)) {
    let mut buf = [MaybeUninit::<u8>::uninit(); 8192];
    loop {
        let mut fds = [PollFd::new(fd, PollFlags::IN), PollFd::new(stop, PollFlags::IN)];
        match poll(&mut fds, None) {
            Ok(_) => {}
            Err(Errno::INTR) => continue,
            Err(_) => return,
        }
        if !fds[1].revents().is_empty() {
            return;
        }
        let mut changed: Vec<i32> = Vec::new();
        let mut overflow = false;
        let mut reader = inotify::Reader::new(fd, &mut buf);
        loop {
            match reader.next() {
                Ok(ev) => {
                    if ev.events().contains(ReadFlags::QUEUE_OVERFLOW) {
                        overflow = true;
                    } else if !changed.contains(&ev.wd()) {
                        changed.push(ev.wd());
                    }
                }
                Err(Errno::AGAIN) => break,
                Err(Errno::INTR) => continue,
                Err(_) => return,
            }
        }
        if overflow {
            on_event(WatchEvent::Overflow);
        }
        for wd in changed {
            on_event(WatchEvent::Changed(WatchId(wd)));
        }
    }
}
