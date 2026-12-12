//! The `theme.*` commands (FC-THM-01..03): which theme is shown, cloning and editing user themes,
//! import/export and reset. File access for import/export goes through the engine's ordinary file
//! commands; this module only handles the configuration.

use filecraft_model::{ErrorCode, FcError};
use serde_json::{Map, Value, json};

use crate::settings::Settings;
use crate::theme::{DEFAULT_THEME, METRICS, TOKENS, Theme, builtin, builtins, check_metric, valid_id, valid_name};
use crate::theme_store::{ThemeStore, parse};

fn invalid(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::InvalidParams, msg)
}

fn exists(id: &str) -> FcError {
    FcError::new(ErrorCode::AlreadyExists, format!("the theme {id} exists"))
}

fn text<'a>(p: &'a Map<String, Value>, key: &str) -> Result<&'a str, FcError> {
    p.get(key).and_then(Value::as_str).ok_or_else(|| invalid(format!("{key} required")))
}

pub struct Themes {
    store: ThemeStore,
    /// Shown instead of the saved theme until applied or dropped; never saved.
    preview: Option<String>,
    generation: u64,
}

impl Themes {
    pub fn new(config_dir: Option<&std::path::Path>) -> Themes {
        Themes { store: ThemeStore::new(config_dir), preview: None, generation: 0 }
    }

    /// Changes whenever the theme to show may have changed.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn changed(&mut self) {
        self.generation += 1;
    }

    pub fn find(&self, id: &str) -> Option<Theme> {
        builtin(id).cloned().or_else(|| self.store.get(id))
    }

    fn require(&self, id: &str) -> Result<Theme, FcError> {
        self.find(id).ok_or_else(|| FcError::new(ErrorCode::NotFound, format!("no theme {id}")))
    }

    /// The saved choice, or FileCraft's theme if that one is missing or damaged.
    fn chosen(&self, settings: &Settings) -> Theme {
        let id = settings.get("theme").ok();
        id.as_ref()
            .and_then(Value::as_str)
            .and_then(|id| self.find(id))
            .unwrap_or_else(|| builtin(DEFAULT_THEME).expect("FileCraft's theme is built in").clone())
    }

    /// The theme to show now.
    pub fn active(&self, settings: &Settings) -> Theme {
        self.preview.as_deref().and_then(|id| self.find(id)).unwrap_or_else(|| self.chosen(settings))
    }

    /// The built-in themes, then the user's.
    pub fn all(&self) -> Vec<Theme> {
        builtins().iter().cloned().chain(self.store.load().themes).collect()
    }

    pub fn list(&self, settings: &Settings) -> Value {
        let user = self.store.load();
        let themes: Vec<Value> = builtins()
            .iter()
            .chain(&user.themes)
            .map(|t| json!({"id": t.id, "name": t.name, "dark": t.has_dark, "light": t.has_light, "builtin": t.builtin}))
            .collect();
        let bad: Vec<Value> = user.invalid.into_iter().map(|(file, reason)| json!({"file": file, "reason": reason})).collect();
        json!({"themes": themes, "current": self.chosen(settings).id, "preview": self.preview, "invalid": bad})
    }

    pub fn get(&self, p: &Map<String, Value>, settings: &Settings) -> Result<Value, FcError> {
        let theme = match p.get("id") {
            Some(_) => self.require(text(p, "id")?)?,
            None => self.active(settings),
        };
        Ok(theme.describe())
    }

    pub fn apply(&mut self, p: &Map<String, Value>, settings: &mut Settings) -> Result<Value, FcError> {
        let theme = self.require(text(p, "id")?)?;
        settings.set("theme", json!(theme.id))?;
        self.preview = None;
        self.changed();
        Ok(json!({"id": theme.id}))
    }

    pub fn preview(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        self.preview = match p.get("id") {
            Some(_) => Some(self.require(text(p, "id")?)?.id),
            None => None,
        };
        self.changed();
        Ok(json!({"preview": self.preview}))
    }

    /// A free id for a copy of `id`.
    fn free_id(&self, id: &str) -> Result<String, FcError> {
        let stem: String = id.chars().take(52).collect();
        (1..1000)
            .map(|n| if n == 1 { format!("{stem}-copy") } else { format!("{stem}-copy-{n}") })
            .find(|c| !self.store.exists(c))
            .ok_or_else(|| invalid("too many copies; give a new_id"))
    }

    /// The document of a user theme made from `source`.
    fn derived(source: &Theme, id: &str, name: &str, base: Option<&str>) -> Value {
        let mut doc = source.json().clone();
        doc["schema"] = json!("craft-theme");
        doc["schema_version"] = json!(1);
        doc["id"] = json!(id);
        doc["name"] = json!(name);
        if let Some(o) = doc.as_object_mut() {
            match base {
                Some(b) => o.insert("base".into(), json!(b)),
                None => o.remove("base"),
            };
        }
        doc
    }

    /// The built-in theme a theme descends from.
    fn base_of(theme: &Theme) -> Option<&'static Theme> {
        match theme.builtin {
            true => builtin(&theme.id),
            false => theme.json()["base"].as_str().and_then(builtin),
        }
    }

    fn store_new(&mut self, id: &str, doc: Value) -> Result<Value, FcError> {
        let theme = Theme::validate(doc)?;
        self.store.save(&theme)?;
        self.changed();
        Ok(json!({"id": id, "name": theme.name}))
    }

    pub fn clone_theme(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let source = self.require(text(p, "id")?)?;
        let id = match p.get("new_id") {
            Some(_) => {
                let id = text(p, "new_id")?;
                if !valid_id(id) || builtin(id).is_some() {
                    return Err(invalid("new_id: 1-64 of a-z, 0-9, '.', '_', '-', not a built-in id"));
                }
                if self.store.exists(id) {
                    return Err(exists(id));
                }
                id.to_owned()
            }
            None => self.free_id(&source.id)?,
        };
        let name = match p.get("name") {
            Some(_) => {
                let n = text(p, "name")?;
                if !valid_name(n) {
                    return Err(invalid("name: 1-80 characters"));
                }
                n.to_owned()
            }
            None => format!("{} copy", source.name.chars().take(75).collect::<String>()),
        };
        let base = Self::base_of(&source).map(|b| b.id.as_str());
        let doc = Self::derived(&source, &id, &name, base);
        self.store_new(&id, doc)
    }

    fn editable(&self, id: &str) -> Result<Theme, FcError> {
        let theme = self.require(id)?;
        if theme.builtin {
            return Err(invalid("built-in themes are read-only; clone it first"));
        }
        Ok(theme)
    }

    /// One token or metric of a user theme; `value: null` returns it to the base theme's.
    pub fn set_token(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let theme = self.editable(text(p, "id")?)?;
        let (mode, token) = (text(p, "mode")?, text(p, "token")?);
        let value = p.get("value").ok_or_else(|| invalid("value required"))?;
        match mode {
            "dark" | "light" => {
                if !TOKENS.iter().any(|t| t.0 == token) {
                    return Err(invalid(format!("unknown token {token}")));
                }
                if !theme.has(mode == "dark") {
                    return Err(invalid(format!("this theme has no {mode} set")));
                }
            }
            "metrics" => {
                if token != "font" && !METRICS.iter().any(|m| m.0 == token) {
                    return Err(invalid(format!("unknown metric {token}")));
                }
                if !value.is_null() {
                    check_metric(token, value)?;
                }
            }
            _ => return Err(invalid("mode must be dark, light or metrics")),
        }
        let new = match value {
            Value::Null => Self::base_of(&theme).and_then(|b| b.json()[mode].get(token).cloned()),
            v => Some(v.clone()),
        };
        let mut doc = theme.json().clone();
        if !doc[mode].is_object() {
            doc[mode] = json!({});
        }
        if let Some(set) = doc[mode].as_object_mut() {
            match new {
                Some(v) => set.insert(token.to_owned(), v),
                None => set.remove(token),
            };
        }
        // The whole document is checked again: bad colours and reference cycles stop here.
        let theme = Theme::validate(doc)?;
        self.store.save(&theme)?;
        self.changed();
        Ok(json!({}))
    }

    /// A theme file's content, stored as a user theme.
    pub fn import(&mut self, bytes: &[u8], new_id: Option<&str>) -> Result<Value, FcError> {
        let theme = parse(bytes)?;
        let id = new_id.unwrap_or(&theme.id).to_owned();
        if !valid_id(&id) || builtin(&id).is_some() {
            return Err(invalid(format!("{id} cannot be a user theme's id; give another id")));
        }
        if self.store.exists(&id) {
            return Err(exists(&id));
        }
        let base = theme.json()["base"].as_str().and_then(builtin).map(|b| b.id.as_str());
        let doc = Self::derived(&theme, &id, &theme.name, base);
        self.store_new(&id, doc)
    }

    pub fn export(&self, id: &str) -> Result<String, FcError> {
        Ok(self.require(id)?.to_text())
    }

    /// With an id: that user theme back to its built-in base. Without: the default look.
    pub fn reset(&mut self, p: &Map<String, Value>, settings: &mut Settings) -> Result<Value, FcError> {
        match p.get("id") {
            Some(_) => {
                let theme = self.editable(text(p, "id")?)?;
                let base = Self::base_of(&theme).ok_or_else(|| invalid("this theme has no built-in base to return to"))?;
                let doc = Self::derived(base, &theme.id, &theme.name, Some(&base.id));
                self.store.save(&Theme::validate(doc)?)?;
            }
            None => {
                settings.reset(Some("theme"))?;
                settings.reset(Some("appearance"))?;
                self.preview = None;
            }
        }
        self.changed();
        Ok(json!({}))
    }
}
