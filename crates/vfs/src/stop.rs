//! Ending long reads early (FC-VFS-02, FC-FILE-04): a TAR.GZ is read from its start to list or
//! reach anything in it, which can take long. Whoever starts such work on a thread says when it
//! should stop; the archive readers on that thread ask before every read.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use filecraft_model::{ErrorCode, FcError};

#[derive(Clone)]
pub struct Stop {
    flag: Arc<AtomicBool>,
    until: Option<Instant>,
}

impl Stop {
    /// Stops once `flag` is set.
    pub fn new(flag: Arc<AtomicBool>) -> Stop {
        Stop { flag, until: None }
    }

    /// And also at `deadline`.
    pub fn until(mut self, deadline: Instant) -> Stop {
        self.until = Some(deadline);
        self
    }
}

thread_local! {
    static STOPS: RefCell<Vec<Stop>> = const { RefCell::new(Vec::new()) };
}

struct Popped;

impl Drop for Popped {
    fn drop(&mut self) {
        STOPS.with(|s| s.borrow_mut().pop());
    }
}

/// Runs `f`; archive reads in it on this thread fail with `cancelled` once `stop` says so. Calls
/// nest: every stop around counts.
pub fn stoppable<T>(stop: Stop, f: impl FnOnce() -> T) -> T {
    STOPS.with(|s| s.borrow_mut().push(stop));
    let _popped = Popped;
    f()
}

/// The error of a read that should go no further.
pub(crate) fn check() -> Result<(), FcError> {
    let stopped = STOPS.with(|s| s.borrow().iter().any(|s| s.flag.load(Ordering::Relaxed) || s.until.is_some_and(|t| Instant::now() >= t)));
    if stopped { Err(FcError::new(ErrorCode::Cancelled, "cancelled")) } else { Ok(()) }
}
