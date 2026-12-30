//! `serve.start`, `serve.stop`, `serve.status` (D-55): one local web server per session over a
//! directory. A directory in an archive or a Git mount is served from a private copy in the cache,
//! removed when the server stops. Scope `owner`: never automation, a sandbox or a restricted session.

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use filecraft_model::{ErrorCode, FcError, Location, RawPath};
use filecraft_platform::DirHandle;
use filecraft_serve::{Options, Server, store};
use filecraft_vfs::ExtractCtl;
use serde_json::{Map, Value, json};

use super::{Engine, invalid, opt_bool, opt_u64};

/// A copy larger than this is made only when confirmed.
const ASK_ABOVE: u64 = 300 << 20;
/// Free space that must be left beside the copy.
const SPARE: u64 = 1 << 20;

/// The running server and what it serves.
pub(super) struct Web {
    /// First, so that it stops before its files go away.
    server: Server,
    dir: String,
    copy: Option<Snapshot>,
}

/// The private copy of an archive or Git directory: `<spool>/serve/<name>/{lock, files/}`. The lock
/// is held while the server runs; a copy left by a crash has none and is removed by the next one.
struct Snapshot {
    base: PathBuf,
    _lock: File,
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        // fs-audit: allow (the web server's private copy in the cache, D-55)
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// Stops an extraction before it passes `limit` bytes (sizes are not always known beforehand).
struct Ctl {
    limit: u64,
    over: bool,
}

impl ExtractCtl for Ctl {
    fn cancelled(&self) -> bool {
        self.over
    }

    fn progress(&mut self, bytes: u64) {
        self.over |= bytes > self.limit;
    }
}

fn source(loc: &Location) -> &'static str {
    match loc {
        Location::Archive { .. } => "archive",
        Location::Git(_) => "git",
        _ => "directory",
    }
}

fn no_space(bytes: u64, free: u64) -> FcError {
    FcError::new(ErrorCode::InsufficientSpace, format!("the copy to serve needs more than {bytes} bytes, {free} free: not started"))
}

impl Engine {
    fn web_json(&self) -> Value {
        match &self.web {
            Some(w) => json!({
                "running": true, "dir": w.dir, "copy": w.copy.is_some(),
                "port": w.server.port, "url": w.server.url, "lan_url": w.server.lan_url,
            }),
            None => {
                let port = self.ctx.config_dir.as_ref().map_or(0, |d| store::load(&d.join("serve")).port);
                json!({"running": false, "port": port})
            }
        }
    }

    /// Copies the directory at `loc` into the cache and returns where to serve from, or the size
    /// to confirm first.
    fn snapshot(&mut self, loc: &Location, confirmed: bool) -> Result<Result<(Snapshot, PathBuf), u64>, FcError> {
        let io = |e: std::io::Error| filecraft_platform::io_error(&e, "copy to serve");
        let spool = self.ctx.spool_dir.clone().ok_or_else(|| FcError::new(ErrorCode::UnsupportedContext, "no private cache directory"))?;
        let all = spool.join("serve");
        // fs-audit: allow (the web server's private copy in the cache, D-55)
        std::fs::create_dir_all(&all).map_err(io)?;
        // fs-audit: allow (the web server's private copy in the cache, D-55)
        for old in std::fs::read_dir(&all).map_err(io)?.flatten() {
            // fs-audit: allow (the web server's private copy in the cache, D-55)
            if File::open(old.path().join("lock")).is_ok_and(|f| f.try_lock().is_ok()) {
                // fs-audit: allow (the web server's private copy in the cache, D-55)
                let _ = std::fs::remove_dir_all(old.path());
            }
        }
        // Git: what is missing comes in one connection, and only then are the sizes known.
        self.vfs.git_prefetch_for_copy(std::slice::from_ref(loc))?;
        let size = crate::measure::walk(&self.vfs, loc.clone(), &AtomicBool::new(false))?.bytes;
        let free = DirHandle::open(&filecraft_platform::path_to_raw(&all))?.free_bytes()?;
        if size.saturating_add(SPARE) > free {
            return Err(no_space(size, free));
        }
        if size > ASK_ABOVE && !confirmed {
            return Ok(Err(size));
        }

        static SEQ: AtomicU64 = AtomicU64::new(0);
        let base = all.join(format!("{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        // fs-audit: allow (the web server's private copy in the cache, D-55)
        let mut private = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
        // fs-audit: allow (the web server's private copy in the cache, D-55)
        private.create(&base).map_err(io)?;
        // fs-audit: allow (the web server's private copy in the cache, D-55)
        let lock = File::create(base.join("lock")).map_err(io)?;
        lock.try_lock().map_err(|e| io(e.into()))?;
        let copy = Snapshot { base, _lock: lock };
        let files = copy.base.join("files");
        // fs-audit: allow (the web server's private copy in the cache, D-55)
        private.create(&files).map_err(io)?;

        let limit = (free - SPARE).min(if confirmed { u64::MAX } else { ASK_ABOVE });
        let mut ctl = Ctl { limit, over: false };
        let dest = Arc::new(DirHandle::open(&filecraft_platform::path_to_raw(&files))?);
        let report = self.vfs.extract_into(loc, &dest, &mut ctl)?;
        if ctl.over {
            return if limit == ASK_ABOVE { Ok(Err(limit + 1)) } else { Err(no_space(limit, free)) };
        }
        if report.files == 0 && !report.failed.is_empty() {
            return Err(report.failed[0].1.clone());
        }
        // A directory inside is extracted under its own name; the root of an archive or commit is not.
        let inside = match loc {
            Location::Archive { entry, .. } => entry.as_bytes(),
            Location::Git(g) => g.rel.as_bytes(),
            _ => b"",
        };
        let name = inside.split(|&b| b == b'/').rfind(|c| !c.is_empty());
        let root = name.map_or_else(|| files.clone(), |n| files.join(filecraft_platform::raw_to_path(&RawPath::from_bytes(n.to_vec()))));
        Ok(Ok((copy, root)))
    }

    pub(super) fn serve_command(&mut self, id: &str, p: &Map<String, Value>) -> Result<Value, FcError> {
        match id {
            "serve.status" => {
                let mut status = self.web_json();
                status["source"] = json!(self.current(p).ok().as_ref().map(source));
                return Ok(status);
            }
            "serve.stop" => {
                self.web.take().ok_or_else(|| FcError::new(ErrorCode::NotFound, "no web server is running"))?;
                return Ok(self.web_json());
            }
            _ => {}
        }
        if self.web.is_some() {
            return Err(FcError::new(ErrorCode::AlreadyExists, "a web server is running already (serve.stop)"));
        }
        let loc = self.current(p)?;
        let port = opt_u64(p, "port")?.map(|n| u16::try_from(n).map_err(|_| invalid("port is 0 to 65535"))).transpose()?;
        let (copy, dir) = match &loc {
            Location::Local(raw) => (None, filecraft_platform::raw_to_path(raw)),
            Location::Archive { .. } | Location::Git(_) => match self.snapshot(&loc, opt_bool(p, "confirm")?.unwrap_or(false))? {
                Ok((copy, root)) => (Some(copy), root),
                Err(bytes) => return Ok(json!({"running": false, "needs_confirm": bytes})),
            },
            Location::Sandbox { .. } => return Err(FcError::new(ErrorCode::UnsupportedContext, "a sandbox cannot be served")),
        };

        // Port and key survive restarts, so a link that was shared keeps working.
        let file = self.ctx.config_dir.as_ref().map(|d| d.join("serve"));
        let mut saved = file.as_deref().map_or_else(|| store::Settings { port: 0, key: store::new_key() }, store::load);
        if opt_bool(p, "new_key")?.unwrap_or(false) {
            saved.key = store::new_key();
        }
        if let Some(port) = port {
            saved.port = port;
        }
        let options =
            Options { share: opt_bool(p, "share")?.unwrap_or(false), port: saved.port, key: saved.key.clone(), live: std::sync::Arc::default() };
        // A copy never changes, so there is nothing to reload.
        options.live.store(copy.is_none() && opt_bool(p, "live")?.unwrap_or(false), Ordering::SeqCst);
        let server = Server::start(&dir, &options).map_err(|e| FcError::new(ErrorCode::Io, e))?;
        if saved.port == 0 {
            saved.port = server.port;
        }
        if let Some(file) = &file {
            store::save(file, &saved, filecraft_platform::private_file_options())
                .map_err(|e| filecraft_platform::io_error(&e, "save the web server's port and key"))?;
        }
        let dir = self.display_location(&loc);
        self.web = Some(Web { server, dir, copy });
        Ok(self.web_json())
    }
}
