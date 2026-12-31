//! Directory change notifications (FC-PNL-05) on macOS (FSEvents) and Windows
//! (`ReadDirectoryChangesW`), through `notify`: a safe interface, called back on a thread of its
//! own, nothing is polled.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use filecraft_model::{ErrorCode, FcError, RawPath};
use notify::{Event, RecursiveMode, Watcher as _};

/// A watched directory. The same directory watched twice shares an ID.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct WatchId(i32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WatchEvent {
    /// Something inside the directory, or the directory itself, changed.
    Changed(WatchId),
    /// Events were dropped: anything may have changed.
    Overflow,
}

#[cfg(feature = "fault-injection")]
static WATCH_DELAY_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Test hook: every [`Watcher::watch`] sleeps this long first, like a hung network mount.
#[cfg(feature = "fault-injection")]
pub fn set_watch_delay_for_tests(ms: u64) {
    WATCH_DELAY_MS.store(ms, std::sync::atomic::Ordering::Relaxed);
}

#[derive(Default)]
struct Table {
    /// Directory (as the system reports it: links resolved) to its ID and reference count.
    dirs: HashMap<PathBuf, (i32, usize)>,
    /// What the system watches, and for how many of `dirs`.
    watched: HashMap<PathBuf, usize>,
    next: i32,
}

/// FSEvents watches all directories with one stream, which every change of the list starts anew:
/// what happened just then is not told. So every directory counts as changed after that.
const ONE_STREAM: bool = cfg!(target_os = "macos");

/// Where the news of `dir` come from: from itself, and that it was removed or renamed itself from
/// its parent.
fn places(dir: &Path) -> impl Iterator<Item = &Path> {
    std::iter::once(dir).chain(dir.parent())
}

type Callback = Arc<Mutex<dyn Fn(WatchEvent) + Send>>;

pub struct Watcher {
    on_event: Callback,
    /// Declared (and locked) before `table`, which the callback locks.
    inner: Mutex<notify::RecommendedWatcher>,
    table: Arc<Mutex<Table>>,
}

fn io(e: &dyn std::fmt::Display) -> FcError {
    FcError::new(ErrorCode::Io, format!("watch: {e}"))
}

impl Watcher {
    /// `on_event` runs on another thread and must be cheap (send to a channel and wake the
    /// host).
    pub fn new(on_event: impl Fn(WatchEvent) + Send + 'static) -> Result<Watcher, FcError> {
        let on_event: Callback = Arc::new(Mutex::new(on_event));
        let tell = on_event.clone();
        let table: Arc<Mutex<Table>> = Arc::default();
        let seen = table.clone();
        let inner = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let on_event = |e| tell.lock().unwrap_or_else(PoisonError::into_inner)(e);
            let Ok(event) = event else { return on_event(WatchEvent::Overflow) };
            if event.need_rescan() {
                return on_event(WatchEvent::Overflow);
            }
            let mut ids: Vec<i32> = Vec::new();
            {
                let table = seen.lock().unwrap_or_else(PoisonError::into_inner);
                for path in &event.paths {
                    // In the directory, itself, or above it: a whole tree that went away may be
                    // told as one event of its top.
                    let hit = |dir: &Path| path.parent() == Some(dir) || dir.starts_with(path);
                    for (id, _) in table.dirs.iter().filter(|(dir, _)| hit(dir)).map(|(_, v)| v) {
                        if !ids.contains(id) {
                            ids.push(*id);
                        }
                    }
                }
            }
            for id in ids {
                on_event(WatchEvent::Changed(WatchId(id)));
            }
        })
        .map_err(|e| io(&e))?;
        Ok(Watcher { on_event, inner: Mutex::new(inner), table })
    }

    /// Watches a directory (reference counted per directory). Resolves the path, so it can block
    /// on a stuck file system: call it off the UI/engine thread.
    pub fn watch(&self, dir: &RawPath) -> Result<WatchId, FcError> {
        #[cfg(feature = "fault-injection")]
        std::thread::sleep(std::time::Duration::from_millis(WATCH_DELAY_MS.load(std::sync::atomic::Ordering::Relaxed)));
        let path = crate::raw_to_path(dir).canonicalize().map_err(|e| io(&e))?;
        if !path.is_dir() {
            return Err(FcError::new(ErrorCode::Io, "watch: not a directory"));
        }
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let id = {
            let mut table = self.table.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((id, n)) = table.dirs.get_mut(&path) {
                *n += 1;
                return Ok(WatchId(*id));
            }
            table.next += 1;
            let id = table.next;
            table.dirs.insert(path.clone(), (id, 1));
            id
        };
        // The table is free here: starting the stream may wait for the callback's thread.
        for (n, place) in places(&path).enumerate() {
            let first = {
                let mut table = self.table.lock().unwrap_or_else(PoisonError::into_inner);
                let uses = table.watched.entry(place.to_path_buf()).or_insert(0);
                *uses += 1;
                *uses == 1
            };
            // The parent only adds to it: one that cannot be watched is no failure.
            if first
                && let Err(e) = inner.watch(place, RecursiveMode::NonRecursive)
                && n == 0
            {
                let mut table = self.table.lock().unwrap_or_else(PoisonError::into_inner);
                table.dirs.remove(&path);
                table.watched.remove(place);
                return Err(io(&e));
            }
        }
        self.after_restart();
        Ok(WatchId(id))
    }

    fn after_restart(&self) {
        if !ONE_STREAM {
            return;
        }
        let ids: Vec<i32> = self.table.lock().unwrap_or_else(PoisonError::into_inner).dirs.values().map(|(id, _)| *id).collect();
        for id in ids {
            self.on_event.lock().unwrap_or_else(PoisonError::into_inner)(WatchEvent::Changed(WatchId(id)));
        }
    }

    /// Directories watched now, and the sum of their reference counts (diagnostics, tests).
    pub fn usage(&self) -> (usize, usize) {
        let table = self.table.lock().unwrap_or_else(PoisonError::into_inner);
        (table.dirs.len(), table.dirs.values().map(|(_, n)| n).sum())
    }

    pub fn unwatch(&self, id: WatchId) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let gone = {
            let mut table = self.table.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(path) = table.dirs.iter().find(|(_, (i, _))| *i == id.0).map(|(p, _)| p.clone()) else { return };
            match table.dirs.get_mut(&path) {
                Some((_, n)) if *n > 1 => {
                    *n -= 1;
                    return;
                }
                _ => table.dirs.remove(&path),
            };
            path
        };
        for place in places(&gone) {
            let last = {
                let mut table = self.table.lock().unwrap_or_else(PoisonError::into_inner);
                match table.watched.get_mut(place) {
                    Some(n) if *n > 1 => {
                        *n -= 1;
                        false
                    }
                    _ => table.watched.remove(place).is_some(),
                }
            };
            if last {
                // The directory may already be gone: ignore.
                let _ = inner.unwatch(place);
            }
        }
        self.after_restart();
    }
}
