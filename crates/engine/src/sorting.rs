//! Filtering and sorting of a listing (FC-ECO-01/02): the order of a small one is built where it
//! is read, the order of a large one by a worker, so the engine (= UI) thread never waits for it.
//! [`crate::session::Tab`] asks for an order and the engine hands it over in `pump`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use filecraft_model::Entry;

use crate::listing::WakerSlot;
use crate::view::{Filter, SortSpec, compare_entries};

/// Listings up to this size are ordered on the spot (a few milliseconds).
pub const INLINE: usize = 5000;
/// The worker looks for a cancellation between pieces of this size.
const PIECE: usize = 50_000;

/// What an order was built from.
#[derive(Clone, PartialEq, Eq)]
pub struct ViewKey {
    pub version: u64,
    pub sort: SortSpec,
    pub show_hidden: bool,
    pub filter: Filter,
}

impl ViewKey {
    pub fn shows(&self, e: &Entry) -> bool {
        (self.show_hidden || !filecraft_platform::is_hidden(&e.name)) && self.filter.accepts(e)
    }
}

/// Positions in `list` of the visible entries, in display order; `None` when cancelled.
pub fn order(list: &[Entry], key: &ViewKey, cancel: &AtomicBool) -> Option<Arc<[u32]>> {
    let visible = list.iter().enumerate().filter(|(_, e)| key.shows(e));
    let mut refs: Vec<(u32, &Entry)> = visible.map(|(i, e)| (u32::try_from(i).unwrap_or(u32::MAX), e)).collect();
    let by = |a: &(u32, &Entry), b: &(u32, &Entry)| compare_entries(a.1, b.1, key.sort);
    if refs.len() > PIECE {
        for piece in refs.chunks_mut(PIECE) {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            piece.sort_by(by);
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    // Sorted pieces are merged: the sort finds the runs.
    refs.sort_by(by);
    Some(refs.into_iter().map(|(i, _)| i).collect())
}

pub struct SortJob {
    pub tab_id: u64,
    pub key: ViewKey,
    pub list: Arc<Vec<Entry>>,
    pub cancel: Arc<AtomicBool>,
}

pub struct Sorted {
    pub tab_id: u64,
    pub key: ViewKey,
    pub list: Arc<Vec<Entry>>,
    pub ids: Arc<[u32]>,
}

/// Hands orders to the worker. The worker ends when the last handle is gone; nobody waits for it
/// (it holds only memory), so closing the window during a long sort is immediate.
#[derive(Clone)]
pub struct Sorter(Sender<SortJob>);

impl Sorter {
    /// `None` when no thread can be started: orders are then built where they are read.
    pub fn start(waker: WakerSlot) -> Option<(Sorter, Receiver<Sorted>)> {
        let (tx, jobs) = channel::<SortJob>();
        let (done, results) = channel();
        std::thread::Builder::new()
            .name("filecraft-sort".into())
            .spawn(move || {
                for job in jobs {
                    let Some(ids) = order(&job.list, &job.key, &job.cancel) else { continue };
                    if done.send(Sorted { tab_id: job.tab_id, key: job.key, list: job.list, ids }).is_err() {
                        return;
                    }
                    waker.wake();
                }
            })
            .ok()?;
        Some((Sorter(tx), results))
    }

    /// `false` when the worker is gone.
    pub fn submit(&self, job: SortJob) -> bool {
        self.0.send(job).is_ok()
    }
}
