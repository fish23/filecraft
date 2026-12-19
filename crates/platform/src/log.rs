//! The local log (FC-SET-03): one private file with rotation. Nothing is ever sent anywhere, and
//! writing it never fails the program: a log that cannot be written is simply not written.
//! Callers give no names, paths or contents.

use std::fmt::Display;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

impl Level {
    /// `None`: no log.
    pub fn parse(s: &str) -> Option<Level> {
        Some(match s {
            "error" => Level::Error,
            "warn" => Level::Warn,
            "info" => Level::Info,
            "debug" => Level::Debug,
            _ => return None,
        })
    }
}

/// A file grows to this size, then it is `filecraft.log.1`, and the oldest goes.
const MAX: u64 = 1 << 20;
const KEEP: u32 = 3;
const LINE: usize = 500;
/// The same line again within this time is not written.
const REPEAT: Duration = Duration::from_secs(1);

pub struct Log {
    path: PathBuf,
    max: u64,
    level: Mutex<Option<Level>>,
    last: Mutex<Option<(String, Instant)>>,
}

impl Log {
    /// Logs into `dir`, which is made private when it does not exist.
    pub fn new(dir: &Path, level: Option<Level>) -> Log {
        Log::with_size(dir, level, MAX)
    }

    pub fn with_size(dir: &Path, level: Option<Level>, max: u64) -> Log {
        use std::os::unix::fs::DirBuilderExt;
        let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir);
        Log { path: dir.join("filecraft.log"), max, level: Mutex::new(level), last: Mutex::new(None) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn set_level(&self, level: Option<Level>) {
        *self.level.lock().unwrap_or_else(PoisonError::into_inner) = level;
    }

    pub fn write(&self, level: Level, text: impl Display) {
        if self.level.lock().unwrap_or_else(PoisonError::into_inner).is_none_or(|most| level > most) {
            return;
        }
        let text: String = text.to_string().chars().map(|c| if c.is_control() { ' ' } else { c }).take(LINE).collect();
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if last.as_ref().is_some_and(|(t, at)| *t == text && at.elapsed() < REPEAT) {
            return;
        }
        // Held while writing: lines of two threads do not mix, and only one rotates.
        *last = Some((text.clone(), Instant::now()));
        if std::fs::symlink_metadata(&self.path).is_ok_and(|m| m.is_file() && m.len() >= self.max) {
            self.rotate();
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
        let (y, m, d, hh, mm, ss) = crate::tz::civil(now);
        let line =
            format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z {:<5} [{}] {text}\n", format!("{level:?}").to_uppercase(), std::process::id());
        // Never through a link somebody put there.
        let flags = i32::try_from(rustix::fs::OFlags::NOFOLLOW.bits() | rustix::fs::OFlags::NONBLOCK.bits()).unwrap_or(0);
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).mode(0o600).custom_flags(flags).open(&self.path) {
            let _ = f.write_all(line.as_bytes());
        }
    }

    fn rotate(&self) {
        let nth = |n: u32| self.path.with_extension(format!("log.{n}"));
        for n in (1..KEEP).rev() {
            let _ = std::fs::rename(nth(n), nth(n + 1));
        }
        let _ = std::fs::rename(&self.path, nth(1));
    }
}
