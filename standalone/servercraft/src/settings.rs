//! What has to survive a restart so that the shared link stays the same: port and key.

use std::hash::{BuildHasher, RandomState};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
pub struct Settings {
    /// 0 until the first server has started.
    pub port: u16,
    pub key: String,
}

pub fn new_key() -> String {
    // RandomState is seeded by the operating system.
    format!("{:016x}", RandomState::new().hash_one(std::time::SystemTime::now()))
}

pub fn path() -> PathBuf {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("servercraft/settings")
}

/// A missing or damaged file gives a fresh key and no port.
pub fn load(path: &Path) -> Settings {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut words = text.split_whitespace();
    let port = words.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let key = words.next().filter(|k| k.len() == 16 && k.bytes().all(|b| b.is_ascii_hexdigit()));
    Settings { port, key: key.map_or_else(new_key, str::to_owned) }
}

pub fn save(path: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    // The key is a secret.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    write!(options.open(path)?, "{} {}", settings.port, settings.key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("servercraft-settings-{}", std::process::id()));
        let file = dir.join("settings");
        let mut settings = load(&file);
        assert_eq!((settings.port, settings.key.len()), (0, 16));
        settings.port = 4321;
        save(&file, &settings).unwrap();
        assert_eq!(load(&file), settings);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
