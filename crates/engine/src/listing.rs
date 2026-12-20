//! Background listing (FC-PNL-05, FC-ARC-03): bounded workers list directories off the UI
//! thread and stream batches back; superseded jobs are cancelled and their late results dropped
//! by generation. The host is woken through a callback instead of polling (FC-ECO-01).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use filecraft_model::{Entry, ErrorCode, FcError, Location};
use filecraft_platform::{WatchId, Watcher};
use filecraft_vfs::Vfs;

pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Shared, replaceable wake-up callback.
#[derive(Clone, Default)]
pub struct WakerSlot(Arc<Mutex<Option<Waker>>>);

impl WakerSlot {
    pub fn set(&self, w: Waker) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(w);
    }

    pub fn wake(&self) {
        let w = self.0.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(w) = w {
            w();
        }
    }
}

pub struct Job {
    pub tab_id: u64,
    pub generation: u64,
    /// Tried in order; the first that lists wins (one entry for navigation, the ancestors of a
    /// vanished directory for relocation).
    pub candidates: Vec<Location>,
    pub cancel: Arc<AtomicBool>,
}

pub enum JobResult {
    /// The last batch carries the directory's watch, added by the worker before listing (so
    /// no change is missed) and never on the engine thread: the call can hang on a stuck mount.
    /// Whoever drops such a result must [`Watcher::unwatch`] it.
    Batch {
        tab_id: u64,
        generation: u64,
        location: Location,
        entries: Vec<Entry>,
        first: bool,
        last: bool,
        watch: Option<WatchId>,
        /// With the last batch: free and total bytes of the disk.
        space: Option<(u64, u64)>,
    },
    Failed {
        tab_id: u64,
        generation: u64,
        error: FcError,
    },
}

/// Free and total bytes where `loc` lies. Never on the UI thread: a lost network disk hangs.
pub fn space_of(loc: &Location) -> Option<(u64, u64)> {
    match loc {
        Location::Local(p) => filecraft_platform::fs_space(p).ok(),
        _ => None,
    }
}

pub const BATCH: usize = 1000;
const WORKERS: usize = 2;

pub struct ListingService {
    jobs: Option<Sender<Job>>,
    pub results: Receiver<JobResult>,
    workers: Vec<JoinHandle<()>>,
}

impl ListingService {
    pub fn new(vfs: Arc<Vfs>, waker: WakerSlot, watcher: Option<Arc<Watcher>>) -> ListingService {
        let (job_tx, job_rx) = channel::<Job>();
        let job_rx = Arc::new(Mutex::new(job_rx));
        let (res_tx, results) = channel();
        let workers = (0..WORKERS)
            .filter_map(|i| {
                let (vfs, job_rx, res_tx, waker, watcher) = (vfs.clone(), job_rx.clone(), res_tx.clone(), waker.clone(), watcher.clone());
                std::thread::Builder::new()
                    .name(format!("filecraft-list-{i}"))
                    .spawn(move || worker(&vfs, watcher.as_deref(), &job_rx, &res_tx, &waker))
                    .ok()
            })
            .collect();
        ListingService { jobs: Some(job_tx), results, workers }
    }

    pub fn submit(&self, job: Job) {
        if let Some(tx) = &self.jobs {
            let _ = tx.send(job);
        }
    }
}

impl Drop for ListingService {
    fn drop(&mut self) {
        drop(self.jobs.take());
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

fn worker(vfs: &Vfs, watcher: Option<&Watcher>, jobs: &Mutex<Receiver<Job>>, results: &Sender<JobResult>, waker: &WakerSlot) {
    loop {
        let job = match jobs.lock().unwrap_or_else(PoisonError::into_inner).recv() {
            Ok(job) => job,
            Err(_) => return,
        };
        run_job(vfs, watcher, &job, results, waker);
    }
}

/// A watch that is released unless handed over with a result.
struct HeldWatch<'a>(Option<&'a Watcher>, Option<WatchId>);

impl HeldWatch<'_> {
    fn take(&mut self) -> Option<WatchId> {
        self.1.take()
    }
}

impl Drop for HeldWatch<'_> {
    fn drop(&mut self) {
        if let (Some(w), Some(id)) = (self.0, self.1.take()) {
            w.unwatch(id);
        }
    }
}

fn run_job(vfs: &Vfs, watcher: Option<&Watcher>, job: &Job, results: &Sender<JobResult>, waker: &WakerSlot) {
    let mut first_error = None;
    for location in &job.candidates {
        if job.cancel.load(Ordering::Relaxed) {
            return;
        }
        // Without a watch (limits, unsupported FS) the panel still works; refresh is manual.
        let id = match (watcher, location) {
            (Some(w), Location::Local(path)) => w.watch(path).ok(),
            _ => None,
        };
        let mut watch = HeldWatch(watcher, id);
        let mut first = true;
        let mut sent_any = false;
        // A scan of a large archive stops when the panel has gone elsewhere.
        let stop = filecraft_vfs::Stop::new(job.cancel.clone());
        let outcome = filecraft_vfs::stoppable(stop, || {
            vfs.list_batches(location, BATCH, |entries| {
                if job.cancel.load(Ordering::Relaxed) {
                    return false;
                }
                sent_any = true;
                let msg = JobResult::Batch {
                    tab_id: job.tab_id,
                    generation: job.generation,
                    location: location.clone(),
                    entries,
                    first,
                    last: false,
                    watch: None,
                    space: None,
                };
                first = false;
                let delivered = results.send(msg).is_ok();
                waker.wake();
                delivered
            })
        });
        match outcome {
            Ok(()) => {
                if !job.cancel.load(Ordering::Relaxed) {
                    let last = JobResult::Batch {
                        tab_id: job.tab_id,
                        generation: job.generation,
                        location: location.clone(),
                        entries: Vec::new(),
                        first: !sent_any,
                        last: true,
                        watch: watch.take(),
                        space: space_of(location),
                    };
                    if let Err(std::sync::mpsc::SendError(JobResult::Batch { watch: Some(id), .. })) = results.send(last)
                        && let Some(w) = watcher
                    {
                        w.unwatch(id); // the engine is gone
                    }
                    waker.wake();
                }
                return;
            }
            Err(e) if sent_any => {
                let _ = results.send(JobResult::Failed { tab_id: job.tab_id, generation: job.generation, error: e });
                waker.wake();
                return;
            }
            Err(e) => {
                let retry = matches!(e.code, ErrorCode::NotFound | ErrorCode::NotADirectory);
                first_error.get_or_insert(e);
                if !retry {
                    break;
                }
            }
        }
    }
    let error = first_error.unwrap_or_else(|| FcError::new(ErrorCode::NotFound, "nothing to list"));
    let _ = results.send(JobResult::Failed { tab_id: job.tab_id, generation: job.generation, error });
    waker.wake();
}
