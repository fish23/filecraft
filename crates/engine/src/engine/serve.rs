//! `serve.start`, `serve.stop`, `serve.status` (D-55): one local web server per session over a
//! directory on disk. Scope `owner`: never automation, a sandbox or a restricted session.

use std::sync::atomic::Ordering;

use filecraft_model::{ErrorCode, FcError, Location};
use filecraft_serve::{Options, Server, store};
use serde_json::{Map, Value, json};

use super::{Engine, invalid, opt_bool, opt_u64};

/// The running server and what it serves.
pub(super) struct Web {
    server: Server,
    dir: String,
}

impl Engine {
    fn web_json(&self) -> Value {
        match &self.web {
            Some(w) => json!({"running": true, "dir": w.dir, "port": w.server.port, "url": w.server.url, "lan_url": w.server.lan_url}),
            None => {
                let port = self.ctx.config_dir.as_ref().map_or(0, |d| store::load(&d.join("serve")).port);
                json!({"running": false, "port": port})
            }
        }
    }

    pub(super) fn serve_command(&mut self, id: &str, p: &Map<String, Value>) -> Result<Value, FcError> {
        match id {
            "serve.status" => return Ok(self.web_json()),
            "serve.stop" => {
                self.web.take().ok_or_else(|| FcError::new(ErrorCode::NotFound, "no web server is running"))?;
                return Ok(self.web_json());
            }
            _ => {}
        }
        if self.web.is_some() {
            return Err(FcError::new(ErrorCode::AlreadyExists, "a web server is running already (serve.stop)"));
        }
        let Location::Local(raw) = self.current(p)? else {
            return Err(FcError::new(ErrorCode::UnsupportedContext, "only a directory on disk can be served, not an archive or a Git mount"));
        };
        let dir = filecraft_platform::raw_to_path(&raw);
        let port = opt_u64(p, "port")?.map(|n| u16::try_from(n).map_err(|_| invalid("port is 0 to 65535"))).transpose()?;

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
        options.live.store(opt_bool(p, "live")?.unwrap_or(false), Ordering::SeqCst);
        let server = Server::start(&dir, &options).map_err(|e| FcError::new(ErrorCode::Io, e))?;
        if saved.port == 0 {
            saved.port = server.port;
        }
        if let Some(file) = &file {
            store::save(file, &saved, filecraft_platform::private_file_options())
                .map_err(|e| filecraft_platform::io_error(&e, "save the web server's port and key"))?;
        }
        self.web = Some(Web { server, dir: dir.display().to_string() });
        Ok(self.web_json())
    }
}
