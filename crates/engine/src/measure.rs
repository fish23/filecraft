//! Ctrl+Space: the bytes under a directory, or inside an archive once unpacked. A worker thread
//! walks through the session's VFS, so the access policy holds; nothing is fetched from a network
//! (a Git mount knows only the sizes of what it has cached).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use filecraft_model::{EntryKind, FcError, Location, RawPath};
use filecraft_vfs::{Stop, Vfs, stoppable};

use crate::Engine;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Measured {
    pub bytes: u64,
    pub files: u64,
    /// Something could not be read or has no known size: the real total is at least `bytes`.
    pub partial: bool,
}

/// A walk in progress. Dropping it stops the worker.
pub struct Measure {
    result: Arc<Mutex<Option<Result<Measured, FcError>>>>,
    stop: Arc<AtomicBool>,
}

impl Measure {
    /// The total, once the walk is over.
    pub fn result(&self) -> Option<Result<Measured, FcError>> {
        self.result.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for Measure {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn walk(vfs: &Vfs, root: Location, stop: &AtomicBool) -> Result<Measured, FcError> {
    let mut total = Measured::default();
    let mut todo = vec![root];
    let mut first = true;
    while let Some(dir) = todo.pop() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let entries = match vfs.list(&dir) {
            Ok(e) => e,
            Err(e) if first => return Err(e),
            Err(_) => {
                total.partial = true;
                continue;
            }
        };
        first = false;
        for e in entries {
            match e.kind {
                // Links are not followed, so nothing is counted twice and no loop is entered.
                EntryKind::Dir => match vfs.child(&dir, &e.name) {
                    Ok(child) => todo.push(child),
                    Err(_) => total.partial = true,
                },
                EntryKind::File => {
                    total.files += 1;
                    match e.size.known() {
                        Some(n) => total.bytes = total.bytes.saturating_add(n),
                        None => total.partial = true,
                    }
                }
                _ => {}
            }
        }
    }
    Ok(total)
}

impl Engine {
    /// Starts measuring `loc`: a directory, or with `archive` the archive file there.
    pub fn measure(&self, loc: Location, archive: bool) -> Result<Measure, FcError> {
        self.guard_read(&loc)?;
        let root = if archive { Location::Archive { container: Box::new(loc), entry: RawPath::from_bytes(b"/".to_vec()) } } else { loc };
        let result = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let (vfs, out, flag, wake) = (self.vfs_handle(), result.clone(), stop.clone(), self.waker_fn());
        std::thread::Builder::new()
            .name("filecraft-measure".into())
            .spawn(move || {
                let r = stoppable(Stop::new(flag.clone()), || walk(&vfs, root, &flag));
                *out.lock().unwrap_or_else(PoisonError::into_inner) = Some(r);
                wake();
            })
            .map_err(|e| FcError::new(filecraft_model::ErrorCode::Io, e.to_string()))?;
        Ok(Measure { result, stop })
    }
}
