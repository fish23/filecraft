//! User themes (FC-THM-01/03): `$XDG_CONFIG_HOME/filecraft/themes/<id>.json`. Configuration of the
//! local user, never reachable by automation (the `config` scope). Files are opened so that a FIFO
//! or a device cannot block, are size-limited and fully validated; a bad one is reported by name
//! and left as it is. Saves are atomic (fc-atomic). Without a configuration directory the themes
//! live in memory.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use filecraft_model::{ErrorCode, FcError};

use crate::theme::{MAX_THEME_BYTES, Theme};

/// More files than this in the directory are not read.
const MAX_FILES: usize = 200;

pub struct ThemeStore {
    dir: Option<PathBuf>,
    memory: BTreeMap<String, String>,
}

/// The user's themes by id, and the files that are not themes: `(file name, why)`.
#[derive(Default)]
pub struct UserThemes {
    pub themes: Vec<Theme>,
    pub invalid: Vec<(String, String)>,
}

fn read_theme(path: &std::path::Path, stem: &str) -> Result<Theme, String> {
    let (file, _) = filecraft_platform::open_file_follow(path).map_err(|e| e.message)?;
    let mut bytes = Vec::new();
    file.take(MAX_THEME_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    let theme = parse(&bytes).map_err(|e| e.message)?;
    if theme.id != stem {
        return Err(format!("the id {} does not match the file name", theme.id));
    }
    Ok(theme)
}

/// A theme document from bytes: size, JSON and content checked.
pub fn parse(bytes: &[u8]) -> Result<Theme, FcError> {
    let invalid = |m: String| FcError::new(ErrorCode::InvalidParams, m);
    if bytes.len() > MAX_THEME_BYTES {
        return Err(invalid(format!("a theme is at most {} KiB", MAX_THEME_BYTES / 1024)));
    }
    Theme::validate(serde_json::from_slice(bytes).map_err(|e| invalid(format!("not JSON: {e}")))?)
}

impl ThemeStore {
    pub fn new(config_dir: Option<&std::path::Path>) -> ThemeStore {
        ThemeStore { dir: config_dir.map(|d| d.join("themes")), memory: BTreeMap::new() }
    }

    pub fn load(&self) -> UserThemes {
        let mut out = UserThemes::default();
        let Some(dir) = &self.dir else {
            out.themes = self.memory.values().filter_map(|t| parse(t.as_bytes()).ok()).collect();
            return out;
        };
        crate::settings::sweep(dir);
        let Ok(entries) = std::fs::read_dir(dir) else { return out };
        let mut names: Vec<_> = entries.filter_map(Result::ok).map(|e| e.file_name()).collect();
        names.sort();
        for name in names.into_iter().take(MAX_FILES) {
            let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".json")) else { continue };
            // A built-in id cannot be taken over by a file.
            if crate::theme::builtin(stem).is_some() {
                out.invalid.push((format!("{stem}.json"), "a built-in theme has this id".into()));
                continue;
            }
            match read_theme(&dir.join(&name), stem) {
                Ok(t) => out.themes.push(t),
                Err(why) => out.invalid.push((format!("{stem}.json"), why)),
            }
        }
        out
    }

    pub fn get(&self, id: &str) -> Option<Theme> {
        if !crate::theme::valid_id(id) {
            return None;
        }
        match &self.dir {
            Some(dir) => read_theme(&dir.join(format!("{id}.json")), id).ok(),
            None => self.memory.get(id).and_then(|t| parse(t.as_bytes()).ok()),
        }
    }

    /// Whether the id is taken, even by a file that does not parse (it is never overwritten by a
    /// new theme).
    pub fn exists(&self, id: &str) -> bool {
        match &self.dir {
            Some(dir) => std::fs::symlink_metadata(dir.join(format!("{id}.json"))).is_ok(),
            None => self.memory.contains_key(id),
        }
    }

    pub fn save(&mut self, theme: &Theme) -> Result<(), FcError> {
        let text = theme.to_text();
        parse(text.as_bytes())?;
        match &self.dir {
            Some(dir) => {
                std::fs::create_dir_all(dir).map_err(|e| filecraft_platform::io_error(&e, "create themes directory"))?;
                fc_atomic::atomic_write(&dir.join(format!("{}.json", theme.id)), text.as_bytes())
                    .map_err(|e| filecraft_platform::io_error(&e, "save theme"))
            }
            None => {
                self.memory.insert(theme.id.clone(), text);
                Ok(())
            }
        }
    }
}
