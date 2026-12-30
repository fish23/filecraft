//! Read-only local file server (SPEC D-55): a folder or an HTML file on this computer, on request
//! also for the local network with a secret key. Used by FileCraft (`serve.*`) and ServerCraft.

mod server;
pub mod store;

pub use server::{Options, Server, extension};

/// Address and port of a link this server gave out (`http://address:port/…`), for copying apart.
pub fn host_port(url: &str) -> (&str, &str) {
    let host = url.trim_start_matches("http://").split('/').next().unwrap_or_default();
    host.rsplit_once(':').unwrap_or((host, ""))
}
