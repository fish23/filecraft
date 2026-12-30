//! What has to survive a restart so that the shared link stays the same: port and key.

use std::hash::{BuildHasher, RandomState};
use std::io::Write;
use std::path::Path;

#[derive(Debug, PartialEq)]
pub struct Settings {
    /// The port the user asked for; 0 for the usual ones.
    pub port: u16,
    pub key: String,
}

pub fn new_key() -> String {
    // RandomState is seeded by the operating system.
    format!("{:016x}", RandomState::new().hash_one(std::time::SystemTime::now()))
}

/// A missing or damaged file gives a fresh key and no port.
pub fn load(path: &Path) -> Settings {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut words = text.split_whitespace();
    // Older versions remembered whatever free port the system gave them (32768 and up): forget those.
    let port = words.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let key = words.next().filter(|k| k.len() == 16 && k.bytes().all(|b| b.is_ascii_hexdigit()));
    let port = if words.next() == Some("v2") || port < 32768 { port } else { 0 };
    Settings { port, key: key.map_or_else(new_key, str::to_owned) }
}

/// `options` come from the caller, which knows how its system keeps a file private (the key is a secret).
pub fn save(path: &Path, settings: &Settings, mut options: std::fs::OpenOptions) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    options.write(true).create(true).truncate(true);
    write!(options.open(path)?, "{} {} v2", settings.port, settings.key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("filecraft-serve-store-{}", std::process::id()));
        let file = dir.join("settings");
        let mut settings = load(&file);
        assert_eq!((settings.port, settings.key.len()), (0, 16));
        settings.port = 4321;
        save(&file, &settings, std::fs::OpenOptions::new()).unwrap();
        assert_eq!(load(&file), settings);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
