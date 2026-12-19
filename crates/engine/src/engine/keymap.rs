//! `keymap.*` (FC-UX-03): the person's own keys over the frontend's. The frontend says what the
//! keys and actions are ([`Engine::set_keymap_defaults`]); the setting `keymap` keeps only what
//! differs: `{context: {keys: action | null}}`, `null` = the key does nothing.

use filecraft_model::{ErrorCode, FcError};
use serde_json::{Map, Value, json};

use super::{Engine, invalid};

/// The keys and actions of a frontend.
pub struct KeymapDefaults {
    /// Per context (`panels`, `review`): keys and action, most specific first.
    pub contexts: Vec<(&'static str, Vec<(String, String)>)>,
    /// Every action: name and label.
    pub actions: Vec<(String, String)>,
    /// The usual spelling of typed keys (`ctrl+k` is `Ctrl+K`); why it cannot be used else.
    pub canonical: fn(&str) -> Result<String, String>,
}

pub fn valid(v: &Value) -> bool {
    let action = |a: &Value| {
        a.is_null()
            || a.as_str()
                .is_some_and(|s| !s.is_empty() && s.len() <= 40 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
    };
    v.as_object().is_some_and(|contexts| {
        contexts.iter().all(|(name, keys)| {
            matches!(name.as_str(), "panels" | "review")
                && keys.as_object().is_some_and(|k| k.len() <= 500 && k.iter().all(|(chord, a)| !chord.is_empty() && chord.len() <= 40 && action(a)))
        })
    })
}

impl Engine {
    pub fn set_keymap_defaults(&mut self, d: KeymapDefaults) {
        self.keymap = Some(d);
    }

    fn keymap_defaults(&self) -> Result<&KeymapDefaults, FcError> {
        self.keymap.as_ref().ok_or_else(|| FcError::new(ErrorCode::UnsupportedContext, "keys belong to a window or terminal interface"))
    }

    /// Keys and actions of `context` in effect; `true`: the person's own.
    fn keys_of(&self, d: &KeymapDefaults, context: &str) -> Vec<(String, String, bool)> {
        let own = self.settings.get("keymap").unwrap_or_default();
        let own = own[context].as_object().cloned().unwrap_or_default();
        let defaults = d.contexts.iter().find(|(c, _)| *c == context).map(|(_, k)| k.as_slice()).unwrap_or_default();
        let mut out: Vec<(String, String, bool)> =
            defaults.iter().filter(|(chord, _)| !own.contains_key(chord)).map(|(c, a)| (c.clone(), a.clone(), false)).collect();
        out.extend(own.iter().filter_map(|(c, a)| Some((c.clone(), a.as_str()?.to_owned(), true))));
        out
    }

    pub(super) fn keymap_command(&mut self, id: &str, p: &Map<String, Value>) -> Result<Value, FcError> {
        let d = self.keymap_defaults()?;
        let text = |key: &str| p.get(key).and_then(Value::as_str);
        let context = text("context").unwrap_or("panels").to_owned();
        if !d.contexts.iter().any(|(c, _)| *c == context) {
            return Err(invalid(format!("unknown context {context}")));
        }
        if id == "keymap.list" {
            let bindings: Vec<Value> = d
                .contexts
                .iter()
                .flat_map(|(c, _)| {
                    self.keys_of(d, c).into_iter().map(move |(keys, action, own)| json!({"context": c, "keys": keys, "action": action, "own": own}))
                })
                .collect();
            let actions: Vec<Value> = d.actions.iter().map(|(id, label)| json!({"id": id, "label": label})).collect();
            return Ok(json!({"bindings": bindings, "actions": actions}));
        }
        let mut all = self.settings.get("keymap")?.as_object().cloned().unwrap_or_default();
        if id == "keymap.reset" {
            if text("context").is_some() {
                all.remove(&context);
            } else {
                all.clear();
            }
            self.settings.set("keymap", Value::Object(all))?;
            return Ok(json!({}));
        }
        let keys = (d.canonical)(text("keys").ok_or_else(|| invalid("keys required"))?).map_err(invalid)?;
        let default = d.contexts.iter().find(|(c, _)| *c == context).and_then(|(_, k)| k.iter().find(|(c, _)| *c == keys)).map(|(_, a)| a.clone());
        let now = self.keys_of(d, &context).into_iter().find(|(c, ..)| *c == keys).map(|(_, a, _)| a);
        let value = if id == "keymap.bind" {
            let action = text("action").ok_or_else(|| invalid("action required"))?.to_owned();
            if !d.actions.iter().any(|(a, _)| *a == action) {
                return Err(invalid(format!("unknown action {action} (keymap.list has them)")));
            }
            let replace = p.get("replace").and_then(Value::as_bool).unwrap_or(false);
            if let Some(other) = now.filter(|a| *a != action && !replace) {
                let label = d.actions.iter().find(|(a, _)| *a == other).map_or(other.as_str(), |(_, l)| l.as_str());
                return Err(FcError::new(ErrorCode::AlreadyExists, format!("{keys} is \"{label}\" already"))
                    .with_details(json!({"keys": keys, "action": other})));
            }
            (default.as_deref() != Some(action.as_str())).then(|| json!(action))
        } else {
            if now.is_none() {
                return Err(FcError::new(ErrorCode::NotFound, format!("{keys} does nothing already")));
            }
            default.is_some().then_some(Value::Null)
        };
        // Only differences are kept: a later version's new defaults still arrive.
        let own = all.entry(context).or_insert_with(|| json!({}));
        if let Some(own) = own.as_object_mut() {
            match value {
                Some(v) => own.insert(keys.clone(), v),
                None => own.remove(&keys),
            };
        }
        self.settings.set("keymap", Value::Object(all))?;
        Ok(json!({"keys": keys}))
    }
}
