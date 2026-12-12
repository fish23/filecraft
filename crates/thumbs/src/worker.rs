//! The one thumbnail thread (FC-ECO: one worker), its queue and its cache.

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::{MAX_INPUT, Thumb, decode};

/// Failed files remembered at most.
const MAX_FAILED: usize = 4096;

/// Reads the file's bytes, on the worker thread.
pub type Loader = Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send>;

pub struct Request {
    /// Identity of the content (location, size, time): a changed file has a new key.
    pub key: String,
    pub max: u32,
    pub load: Loader,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Pending,
    Ready(Arc<Thumb>),
    /// Not a picture after all, damaged, too large or unreadable; not tried again.
    Failed,
}

struct Cached {
    /// `None`: failed.
    thumb: Option<Arc<Thumb>>,
    /// The last wish that named it.
    used: u64,
}

#[derive(Default)]
struct Inner {
    queue: VecDeque<Request>,
    queued: HashSet<String>,
    wanted: HashSet<String>,
    working: Option<String>,
    cache: HashMap<String, Cached>,
    bytes: usize,
    stamp: u64,
    news: bool,
    stop: bool,
}

impl Inner {
    /// The least recently wanted entry that is not wanted now.
    fn oldest(&self, ready: bool) -> Option<String> {
        self.cache.iter().filter(|(k, c)| c.thumb.is_some() == ready && !self.wanted.contains(*k)).min_by_key(|(_, c)| c.used).map(|(k, _)| k.clone())
    }

    fn remove(&mut self, key: &str) {
        if let Some(t) = self.cache.remove(key).and_then(|c| c.thumb) {
            self.bytes -= t.rgba.len();
        }
    }

    /// The next request that can be decoded within the budget. What is wanted and does not fit
    /// besides the other wanted ones waits: decoding it would only throw out another visible
    /// one, again and again.
    fn next(&mut self, budget: usize) -> Option<Request> {
        let request = self.queue.pop_front()?;
        let pinned: usize =
            self.cache.iter().filter(|(k, _)| self.wanted.contains(*k)).filter_map(|(_, c)| c.thumb.as_ref()).map(|t| t.rgba.len()).sum();
        let side = request.max as usize;
        if pinned.saturating_add(side * side * 4) > budget {
            self.queue.clear();
            self.queued.clear();
            return None;
        }
        self.queued.remove(&request.key);
        Some(request)
    }

    fn store(&mut self, key: String, thumb: Option<Arc<Thumb>>, budget: usize) {
        self.remove(&key);
        self.bytes += thumb.as_ref().map_or(0, |t| t.rgba.len());
        let used = self.stamp;
        self.cache.insert(key, Cached { thumb, used });
        while self.bytes > budget {
            let Some(old) = self.oldest(true) else { break };
            self.remove(&old);
        }
        while self.cache.values().filter(|c| c.thumb.is_none()).count() > MAX_FAILED {
            let Some(old) = self.oldest(false) else { break };
            self.remove(&old);
        }
    }
}

struct Shared {
    inner: Mutex<Inner>,
    wake_worker: Condvar,
    budget: usize,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn run(shared: &Shared, waker: &(dyn Fn() + Send + Sync)) {
    let mut inner = shared.lock();
    loop {
        if inner.stop {
            return;
        }
        let Some(request) = inner.next(shared.budget) else {
            inner = shared.wake_worker.wait(inner).unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        let Request { key, max, load } = request;
        inner.working = Some(key.clone());
        drop(inner);
        // A hostile file must not take the worker with it.
        let thumb = catch_unwind(AssertUnwindSafe(|| {
            let bytes = load().ok().filter(|b| b.len() as u64 <= MAX_INPUT)?;
            decode(&bytes, max).ok().map(Arc::new)
        }))
        .ok()
        .flatten();
        inner = shared.lock();
        inner.store(key, thumb, shared.budget);
        inner.working = None;
        inner.news = true;
        drop(inner);
        waker();
        inner = shared.lock();
    }
}

/// One worker thread, a queue of what is wanted now, a cache within a byte budget.
pub struct Thumbnailer {
    shared: Arc<Shared>,
}

impl Thumbnailer {
    /// `waker` is called from the worker after each result.
    pub fn new(budget: usize, waker: Arc<dyn Fn() + Send + Sync>) -> Thumbnailer {
        let shared = Arc::new(Shared { inner: Mutex::default(), wake_worker: Condvar::new(), budget });
        let worker = shared.clone();
        // Without a thread nothing is decoded and the icons stay.
        let _ = std::thread::Builder::new().name("filecraft-thumb".into()).spawn(move || run(&worker, &*waker));
        Thumbnailer { shared }
    }

    /// Replaces what is wanted: listed in order of priority; whatever was queued and is not
    /// listed any more is dropped.
    pub fn want(&self, requests: Vec<Request>) {
        let mut inner = self.shared.lock();
        inner.stamp += 1;
        let stamp = inner.stamp;
        inner.queue.clear();
        inner.queued.clear();
        inner.wanted = requests.iter().map(|r| r.key.clone()).collect();
        for r in requests {
            if let Some(c) = inner.cache.get_mut(&r.key) {
                c.used = stamp;
            } else if inner.working.as_ref() != Some(&r.key) && inner.queued.insert(r.key.clone()) {
                inner.queue.push_back(r);
            }
        }
        drop(inner);
        self.shared.wake_worker.notify_one();
    }

    pub fn state(&self, key: &str) -> Option<State> {
        let inner = self.shared.lock();
        if let Some(c) = inner.cache.get(key) {
            return Some(c.thumb.clone().map_or(State::Failed, State::Ready));
        }
        (inner.queued.contains(key) || inner.working.as_deref() == Some(key)).then_some(State::Pending)
    }

    /// Whether results arrived since the last call.
    pub fn poll(&self) -> bool {
        std::mem::take(&mut self.shared.lock().news)
    }

    /// Something is queued or being decoded.
    pub fn busy(&self) -> bool {
        let inner = self.shared.lock();
        inner.working.is_some() || !inner.queue.is_empty()
    }

    pub fn cached_bytes(&self) -> usize {
        self.shared.lock().bytes
    }
}

impl Drop for Thumbnailer {
    fn drop(&mut self) {
        // Not joined: a read that hangs must not hang the program's exit.
        self.shared.lock().stop = true;
        self.shared.wake_worker.notify_one();
    }
}
