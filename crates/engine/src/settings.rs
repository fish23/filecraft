//! Settings and bookmarks (FC-SET-01/02, D-30): `$XDG_CONFIG_HOME/filecraft/settings.json`.
//!
//! Known keys are validated; keys this version does not know (from a newer one) are kept on save.
//! Saves are atomic (fc-atomic: stage, fsync, rename, fsync dir). A file that does not parse is
//! moved aside as `settings.json.corrupt-<time>` for diagnosis and never overwritten in place.

use std::path::{Path, PathBuf};

use filecraft_model::{ErrorCode, FcError, Location};
use serde_json::{Map, Value, json};

pub const SCHEMA: u64 = 1;

/// One step of the file's format: the first raises version 1 to 2, and so on. A change that an
/// older file does not survive (a renamed key, another shape of a value) raises [`SCHEMA`] and
/// adds its step here; a new key with a default needs neither.
type Migration = fn(&mut Map<String, Value>);
const MIGRATIONS: &[Migration] = &[];
const _: () = assert!(MIGRATIONS.len() as u64 + 1 == SCHEMA);

/// The version of a file; one without it is the first.
fn version(data: &Map<String, Value>) -> u64 {
    data.get("schema").and_then(Value::as_u64).unwrap_or(1).max(1)
}

/// Raises `data` to the version after the last of `steps`. A newer file stays as it is: the keys
/// this version knows work, the rest is kept.
fn migrate(data: &mut Map<String, Value>, steps: &[Migration]) {
    let from = version(data);
    for step in steps.iter().skip(usize::try_from(from - 1).unwrap_or(usize::MAX)) {
        step(data);
    }
    data.insert("schema".into(), json!(from.max(steps.len() as u64 + 1)));
}

/// A save that was cut off by a crash leaves its staging file; one this old is no one's.
const STALE_STAGE: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// Removes what interrupted saves left in a configuration directory.
pub(crate) fn sweep(dir: &Path) {
    let _ = fc_atomic::sweep_temp_files(dir, STALE_STAGE);
}

fn invalid(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::InvalidParams, msg)
}

/// A setting's default and its validation.
type Spec = (Value, fn(&Value) -> bool);

/// Known keys.
fn known(key: &str) -> Option<Spec> {
    let is_bool: fn(&Value) -> bool = Value::is_boolean;
    Some(match key {
        "appearance" => (json!("system"), |v| matches!(v.as_str(), Some("system" | "dark" | "light"))),
        // FC-UX-01: the toolbar's buttons as action names; the frontends skip ones they do not know.
        "toolbar" => (json!([]), valid_toolbar),
        // FC-UX-03: the person's own keys, only what differs from the built-in ones.
        "keymap" => (json!({}), crate::engine::keymap::valid),
        // D-40: Norton Commander colours unless the user picks another theme.
        "theme" => (json!("classic-commander"), |v| v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 64)),
        "archives.zip_write" => (json!(false), is_bool),
        "archives.max_depth" => (json!(5), |v| v.as_u64().is_some_and(|d| (1..=10).contains(&d))),
        // D-39: a terminal start opens the TUI even inside a desktop; `--gui` overrides.
        "terminal.always_tui" => (json!(true), is_bool),
        // D-48: the built-in terminal.
        "terminal.shell" => {
            (json!([]), |v| v.as_array().is_some_and(|a| a.len() <= 64 && a.iter().all(|x| x.as_str().is_some_and(|s| !s.is_empty()))))
        }
        "terminal.height" => (json!(35), |v| v.as_u64().is_some_and(|n| (10..=90).contains(&n))),
        "terminal.scrollback" => (json!(5000), |v| v.as_u64().is_some_and(|n| n <= 100_000)),
        "terminal.fullscreen_apps" | "terminal.confirm_close" | "terminal.follow_panel" | "terminal.follow_shell" | "terminal.focus_running" => {
            (json!(true), is_bool)
        }
        // T4: the bell, scrolling, the cursor, copying.
        "terminal.bell" => (json!("visual"), |v| matches!(v.as_str(), Some("off" | "visual" | "alert"))),
        "terminal.cursor" => (json!("block"), |v| matches!(v.as_str(), Some("block" | "bar" | "underline"))),
        "terminal.scroll_step" => (json!(3), |v| v.as_u64().is_some_and(|n| (1..=20).contains(&n))),
        "terminal.font_size" => (json!(14), |v| v.as_u64().is_some_and(|n| (8..=32).contains(&n))),
        "terminal.scroll_on_key" => (json!(true), is_bool),
        "terminal.scroll_on_output" | "terminal.copy_on_select" => (json!(false), is_bool),
        // FC-OPEN-02, D-49: one program per group of files (`%f` the file); empty: the system's.
        "open.documents" | "open.source" | "open.images" | "open.audio" | "open.video" => {
            (json!([]), |v| v.as_array().is_some_and(|a| a.len() <= 64 && a.iter().all(|x| x.as_str().is_some_and(|s| !s.is_empty()))))
        }
        // T3: the command line; off: typing searches.
        "commandline.enabled" => (json!(true), is_bool),
        "commandline.history" => (json!(1000), |v| v.as_u64().is_some_and(|n| n <= 10_000)),
        "session.restore" => (json!(true), is_bool),
        // FC-SET-03: how much the local log keeps.
        "log.level" => (json!("info"), |v| matches!(v.as_str(), Some("off" | "error" | "warn" | "info" | "debug"))),
        // FC-UX-06: what `--hw` and `--soft` say for one start.
        "renderer" => (json!("auto"), |v| matches!(v.as_str(), Some("auto" | "hw" | "soft"))),
        // D-34 a: ask before Smart Open runs a program.
        "open.confirm_execute" => (json!(true), is_bool),
        // D-29: the F4 editor as an argv (`%f` the file); empty = the default.
        // D-39: the GUI's terminal for Ctrl+O as an argv; empty = `$TERMINAL` or a known one.
        "terminal.program" => {
            (json!([]), |v| v.as_array().is_some_and(|a| a.len() <= 64 && a.iter().all(|x| x.as_str().is_some_and(|s| !s.is_empty()))))
        }
        "editor" => (json!([]), |v| v.as_array().is_some_and(|a| a.len() <= 64 && a.iter().all(|x| x.as_str().is_some_and(|s| !s.is_empty())))),
        // FC-OPEN-02: user associations, first match wins: `{match, argv}`, `match` a name mask
        // (`*.md`) or a media type (`text/markdown`), `%f` in `argv` the file.
        "associations" => (json!([]), valid_associations),
        // FC-VIEW-02: the columns a new tab starts with (empty: the built-in set), and sizes.
        "view.columns" => (json!([]), |v| crate::view::arrange_columns(&crate::view::default_columns(), v).is_ok()),
        // D-41: new tabs and the start panels show hidden entries unless the user turns it off.
        "view.show_hidden" => (json!(true), is_bool),
        // FC-PNL-02: the left panel's share of the window in thousandths.
        "panels.split" => (json!(500), |v| v.as_u64().is_some_and(|n| (50..=950).contains(&n))),
        "view.row_height" => (json!(30), |v| v.as_u64().is_some_and(|n| (18..=96).contains(&n))),
        "view.icon_size" => (json!(22), |v| v.as_u64().is_some_and(|n| (12..=64).contains(&n))),
        "view.thumbnail_size" => (json!(128), |v| v.as_u64().is_some_and(|n| (48..=512).contains(&n))),
        // FC-VIEW-03: optional colouring by type.
        "view.colors" => (json!({"enabled": false, "rules": crate::view::default_color_rules()}), |v| {
            v.as_object().is_some_and(|o| o.len() == 2) && v["enabled"].is_boolean() && crate::view::valid_color_rules(&v["rules"])
        }),
        _ => return None,
    })
}

/// The default of a known setting (the launcher reads it before any settings file, D-39).
pub fn default_of(key: &str) -> Option<Value> {
    known(key).map(|(v, _)| v)
}

pub const KEYS: &[&str] = &[
    "appearance",
    "theme",
    "toolbar",
    "keymap",
    "archives.zip_write",
    "archives.max_depth",
    "terminal.always_tui",
    "session.restore",
    "log.level",
    "renderer",
    "open.confirm_execute",
    "associations",
    "editor",
    "terminal.program",
    "terminal.shell",
    "terminal.height",
    "terminal.scrollback",
    "terminal.fullscreen_apps",
    "terminal.confirm_close",
    "terminal.follow_panel",
    "terminal.follow_shell",
    "terminal.focus_running",
    "terminal.bell",
    "terminal.cursor",
    "terminal.scroll_step",
    "terminal.scroll_on_key",
    "terminal.scroll_on_output",
    "terminal.copy_on_select",
    "terminal.font_size",
    "commandline.enabled",
    "commandline.history",
    "open.documents",
    "open.source",
    "open.images",
    "open.audio",
    "open.video",
    "panels.split",
    "view.columns",
    "view.show_hidden",
    "view.row_height",
    "view.icon_size",
    "view.thumbnail_size",
    "view.colors",
];

/// At most 32 different action names.
fn valid_toolbar(v: &Value) -> bool {
    v.as_array().is_some_and(|a| {
        a.len() <= 32
            && a.iter().enumerate().all(|(i, x)| {
                x.as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= 40 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
                    && !a[..i].contains(x)
            })
    })
}

/// A list of `{match, argv}`: a non-empty match, a non-empty argv of non-empty strings.
pub fn valid_associations(v: &Value) -> bool {
    v.as_array().is_some_and(|a| {
        a.len() <= 1000
            && a.iter().all(|r| {
                r["match"].as_str().is_some_and(|m| !m.trim().is_empty() && m.len() <= 256)
                    && r["argv"]
                        .as_array()
                        .is_some_and(|argv| !argv.is_empty() && argv.len() <= 64 && argv.iter().all(|x| x.as_str().is_some_and(|s| !s.is_empty())))
                    && r.as_object().is_some_and(|o| o.len() == 2)
            })
    })
}

pub struct Settings {
    path: Option<PathBuf>,
    data: Map<String, Value>,
}

impl Settings {
    /// Loads from `dir` (none: in memory only). The string is a notice for the user.
    pub fn load(dir: Option<&Path>) -> (Settings, Option<String>) {
        let Some(dir) = dir else { return (Settings { path: None, data: Map::new() }, None) };
        sweep(dir);
        let path = dir.join("settings.json");
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Settings { path: Some(path), data: Map::new() }, None),
            Err(e) => {
                return (
                    Settings { path: None, data: Map::new() },
                    Some(format!("settings unreadable ({e}); using defaults, nothing will be saved")),
                );
            }
        };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(mut data)) => {
                migrate(&mut data, MIGRATIONS);
                (Settings { path: Some(path), data }, None)
            }
            _ => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                let aside = dir.join(format!("settings.json.corrupt-{now}"));
                match std::fs::rename(&path, &aside) {
                    Ok(()) => (
                        Settings { path: Some(path), data: Map::new() },
                        // The file name only: the configuration directory is not shown to automation (B9).
                        Some(format!(
                            "settings were corrupt; kept beside them as {} and defaults are used",
                            aside.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                        )),
                    ),
                    // Cannot move it: keep it untouched and do not save over it.
                    Err(_) => {
                        (Settings { path: None, data: Map::new() }, Some("settings were corrupt; defaults are used and nothing will be saved".into()))
                    }
                }
            }
        }
    }

    /// What is wrong with the settings in `dir`, only read (safe mode, FC-UX-07).
    pub fn diagnose(dir: &Path) -> Vec<String> {
        let bytes = match std::fs::read(dir.join("settings.json")) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Err(e) => return vec![format!("settings.json cannot be read: {e}")],
        };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(data)) => data
                .iter()
                .filter(|(k, v)| known(k).is_some_and(|(_, valid)| !valid(v)))
                .map(|(k, _)| format!("the setting {k} has a value that is not valid"))
                .collect(),
            Ok(_) => vec!["settings.json is not a settings file".into()],
            Err(e) => vec![format!("settings.json is damaged at line {}", e.line())],
        }
    }

    pub fn get(&self, key: &str) -> Result<Value, FcError> {
        let (default, valid) = known(key).ok_or_else(|| invalid(format!("unknown setting {key}")))?;
        Ok(self.data.get(key).filter(|v| valid(v)).cloned().unwrap_or(default))
    }

    pub fn all(&self) -> Value {
        Value::Object(KEYS.iter().filter_map(|k| self.get(k).ok().map(|v| ((*k).to_owned(), v))).collect())
    }

    pub fn set(&mut self, key: &str, value: Value) -> Result<(), FcError> {
        let (_, valid) = known(key).ok_or_else(|| invalid(format!("unknown setting {key}")))?;
        if !valid(&value) {
            return Err(invalid(format!("invalid value for {key}")));
        }
        self.data.insert(key.to_owned(), value);
        self.save()
    }

    /// Sets several keys at once: every value is checked before any is changed.
    pub fn set_all(&mut self, values: Vec<(&str, Value)>) -> Result<(), FcError> {
        for (key, value) in &values {
            let (_, valid) = known(key).ok_or_else(|| invalid(format!("unknown setting {key}")))?;
            if !valid(value) {
                return Err(invalid(format!("invalid value for {key}")));
            }
        }
        if values.is_empty() {
            return Ok(());
        }
        for (key, value) in values {
            self.data.insert(key.to_owned(), value);
        }
        self.save()
    }

    pub fn reset(&mut self, key: Option<&str>) -> Result<(), FcError> {
        match key {
            Some(k) => {
                known(k).ok_or_else(|| invalid(format!("unknown setting {k}")))?;
                self.data.remove(k);
            }
            None => {
                for k in KEYS {
                    self.data.remove(*k);
                }
            }
        }
        self.save()
    }

    fn save(&mut self) -> Result<(), FcError> {
        let Some(path) = &self.path else { return Ok(()) };
        self.data.entry("schema").or_insert(json!(SCHEMA));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| filecraft_platform::io_error(&e, "create config directory"))?;
        }
        let bytes = serde_json::to_vec_pretty(&Value::Object(self.data.clone())).map_err(|e| invalid(e.to_string()))?;
        fc_atomic::atomic_write(path, &bytes).map_err(|e| filecraft_platform::io_error(&e, "save settings"))
    }

    // --- bookmarks (FC-SET-01) ------------------------------------------------------------

    fn with_bookmarks(&mut self, f: impl FnOnce(&mut Vec<Value>)) {
        let mut list = match self.data.remove("bookmarks") {
            Some(Value::Array(a)) => a,
            _ => Vec::new(),
        };
        f(&mut list);
        self.data.insert("bookmarks".into(), Value::Array(list));
    }

    pub fn bookmarks(&self) -> Vec<Value> {
        self.data
            .get("bookmarks")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter(|b| b["id"].is_string() && (Location::from_json(&b["location"]).is_ok() || b["git"]["url"].is_string()))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn bookmark_add(&mut self, label: &str, location: &Location) -> Result<String, FcError> {
        self.bookmark_add_target(label, "location", location.to_json())
    }

    /// D-39: a bookmark of a public Git repository, `{url, ca_file?, rev?}` (checked by the engine).
    pub fn bookmark_add_git(&mut self, label: &str, git: Value) -> Result<String, FcError> {
        self.bookmark_add_target(label, "git", git)
    }

    fn bookmark_add_target(&mut self, label: &str, key: &str, target: Value) -> Result<String, FcError> {
        let n = self.bookmarks().iter().filter_map(|b| b["id"].as_str()?.strip_prefix('b')?.parse::<u64>().ok()).max().unwrap_or(0) + 1;
        let id = format!("b{n}");
        let mut entry = json!({"id": id, "label": label});
        entry[key] = target;
        self.with_bookmarks(|list| list.push(entry));
        self.save()?;
        Ok(id)
    }

    pub fn bookmark(&self, id: &str) -> Result<Value, FcError> {
        self.bookmarks().into_iter().find(|b| b["id"] == id).ok_or_else(|| FcError::new(ErrorCode::NotFound, format!("no bookmark {id}")))
    }

    pub fn bookmark_edit(&mut self, id: &str, label: Option<&str>, location: Option<&Location>) -> Result<(), FcError> {
        self.bookmark(id)?;
        let location = location.map(Location::to_json);
        self.with_bookmarks(|list| {
            for b in list.iter_mut().filter(|b| b["id"] == id) {
                if let Some(l) = label {
                    b["label"] = json!(l);
                }
                if let Some(loc) = &location {
                    b["location"] = loc.clone();
                }
            }
        });
        self.save()
    }

    /// D-44: gives bookmark `id` the drive letter (`None` takes it away); a bookmark that had the
    /// letter loses it.
    pub fn bookmark_set_drive(&mut self, id: &str, drive: Option<char>) -> Result<(), FcError> {
        self.bookmark(id)?;
        self.with_bookmarks(|list| {
            for b in list.iter_mut() {
                let mine = b["id"] == id;
                let same = drive.is_some_and(|d| b["drive"].as_str() == Some(d.to_string().as_str()));
                if let Some(o) = b.as_object_mut() {
                    if mine {
                        match drive {
                            Some(d) => {
                                o.insert("drive".into(), json!(d.to_string()));
                            }
                            None => {
                                o.remove("drive");
                            }
                        }
                    } else if same {
                        o.remove("drive");
                    }
                }
            }
        });
        self.save()
    }

    pub fn bookmark_remove(&mut self, id: &str) -> Result<(), FcError> {
        self.bookmark(id)?;
        self.with_bookmarks(|list| list.retain(|b| b["id"] != id));
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_run_in_order_from_the_files_version() {
        // Two steps as a later version could have them: a renamed key, then another shape.
        let steps: &[Migration] = &[
            |d| {
                if let Some(v) = d.remove("colour") {
                    d.insert("theme".into(), v);
                }
            },
            |d| {
                if let Some(v) = d.remove("theme") {
                    d.insert("theme".into(), json!({"id": v}));
                }
            },
        ];
        let after = |v: Value| {
            let mut d = v.as_object().cloned().unwrap_or_default();
            migrate(&mut d, steps);
            Value::Object(d)
        };
        let new = json!({"schema": 3, "theme": {"id": "nc"}, "kept": 1});
        assert_eq!(after(json!({"schema": 1, "colour": "nc", "kept": 1})), new);
        assert_eq!(after(json!({"colour": "nc", "kept": 1})), new, "no version: the first");
        assert_eq!(after(json!({"schema": 2, "theme": "nc", "kept": 1})), new);
        assert_eq!(after(new.clone()), new, "nothing twice");
        let newer = json!({"schema": 9, "theme": [1]});
        assert_eq!(after(newer.clone()), newer, "a newer file is not touched");
    }
}
