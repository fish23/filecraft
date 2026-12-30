//! Read-only local file server (SPEC D-55): a folder or an HTML file on this computer, on request
//! also for the local network with a secret key. Used by FileCraft (`serve.*`) and ServerCraft.

mod server;
pub mod store;

pub use server::{Options, Server, extension};
