//! The keys in effect (FC-UX-03): the built-in ones with the person's own over them, and the
//! editor (Tools → Keys…) both frontends share.

use std::cmp::Reverse;

use filecraft_engine::KeymapDefaults;
use filecraft_model::ErrorCode;
use serde_json::{Value, json};

use crate::keys::{Action, Binding, Input, KEYMAP, Key, MENU, Mods, REVIEW_KEYMAP, action_id, chord_label};
use crate::state::{Dialog, Frontend};

const CONTEXTS: [(&str, &[Binding]); 2] = [("panels", KEYMAP), ("review", REVIEW_KEYMAP)];

/// Keys and actions by context, in two orders.
#[derive(Default)]
pub(crate) struct Keymap {
    /// To find the action of a key: own before built-in, more held keys before fewer, so that a
    /// plain pattern never takes a key that has a more specific one.
    find: [Vec<Binding>; 2],
    /// To name the key of an action: own ones first, then as the built-in table has them.
    show: [Vec<Binding>; 2],
}

/// Reads keys as [`chord_label`] writes them, however they are cased.
pub fn parse_chord(text: &str) -> Option<(Mods, Key)> {
    let mut mods = Mods::NONE;
    let mut rest = text.trim();
    loop {
        let lower = rest.to_ascii_lowercase();
        let (flag, n) = if lower.starts_with("ctrl+") {
            (&mut mods.ctrl, 5)
        } else if lower.starts_with("alt+") {
            (&mut mods.alt, 4)
        } else if lower.starts_with("shift+") {
            (&mut mods.shift, 6)
        } else {
            break;
        };
        *flag = true;
        rest = &rest[n..];
    }
    let mut chars = rest.chars();
    let key = match (chars.next()?, chars.next()) {
        ('+', None) => Key::Plus,
        ('-', None) => Key::Minus,
        (c, None) if c.is_ascii_alphanumeric() => Key::Char(c.to_ascii_lowercase()),
        _ => {
            let named = [
                Key::Up,
                Key::Down,
                Key::Left,
                Key::Right,
                Key::PageUp,
                Key::PageDown,
                Key::Home,
                Key::End,
                Key::Enter,
                Key::Escape,
                Key::Backspace,
                Key::Tab,
                Key::Insert,
                Key::Delete,
                Key::Space,
                Key::NumpadMultiply,
            ];
            let all = named.into_iter().chain((1..=12).map(Key::F));
            all.into_iter().find(|k| chord_label(Mods::NONE, *k).eq_ignore_ascii_case(rest))?
        }
    };
    Some((mods, key))
}

/// Whether a person may give these keys to an action.
fn usable(mods: Mods, key: Key) -> Result<(), String> {
    match key {
        Key::Escape => Err("Escape always closes and cancels".into()),
        Key::Char(_) if !mods.ctrl && !mods.alt => Err("letters and digits are for typing: hold Ctrl or Alt".into()),
        _ => Ok(()),
    }
}

fn canonical(text: &str) -> Result<String, String> {
    let (mods, key) = parse_chord(text).ok_or_else(|| format!("{text}: no such keys (like Ctrl+Shift+F5 or Alt+K)"))?;
    usable(mods, key)?;
    Ok(chord_label(mods, key))
}

/// What an action is called: its menu item, else its name.
pub fn action_label(action: Action) -> String {
    if let Some((label, _)) = MENU.iter().flat_map(|(_, items)| items.iter()).find(|(_, a)| *a == action) {
        return label.trim_end_matches('…').to_owned();
    }
    let name = action_id(action).replace('_', " ");
    let mut c = name.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// Every action a key can have, menus first.
fn actions() -> Vec<Action> {
    let mut all: Vec<Action> = Vec::new();
    let keys = KEYMAP.iter().chain(REVIEW_KEYMAP).map(|b| b.action);
    for a in MENU.iter().flat_map(|(_, items)| items.iter().map(|(_, a)| *a)).chain(keys) {
        if !all.contains(&a) {
            all.push(a);
        }
    }
    all
}

pub(crate) fn defaults() -> KeymapDefaults {
    KeymapDefaults {
        contexts: CONTEXTS.iter().map(|(c, keys)| (*c, keys.iter().map(|b| (chord_label(b.mods, b.key), action_id(b.action))).collect())).collect(),
        actions: actions().into_iter().map(|a| (action_id(a), action_label(a))).collect(),
        canonical,
    }
}

impl Keymap {
    pub(crate) fn read(setting: &Value) -> Keymap {
        let known = actions();
        let mut map = Keymap::default();
        for (i, (context, built_in)) in CONTEXTS.iter().enumerate() {
            let own = setting[context].as_object();
            let mut show: Vec<Binding> = own
                .into_iter()
                .flatten()
                .filter_map(|(chord, action)| {
                    let (mods, key) = parse_chord(chord)?;
                    usable(mods, key).ok()?;
                    let action = known.iter().find(|a| Some(action_id(**a).as_str()) == action.as_str())?;
                    Some(Binding { mods, key, action: *action })
                })
                .collect();
            show.extend(built_in.iter().filter(|b| own.is_none_or(|o| !o.contains_key(&chord_label(b.mods, b.key)))));
            let mut find = show.clone();
            find.sort_by_key(|b| Reverse(u8::from(b.mods.alt) + u8::from(b.mods.shift)));
            map.find[i] = find;
            map.show[i] = show;
        }
        map
    }

    pub(crate) fn panels(&self) -> &[Binding] {
        &self.find[0]
    }

    pub(crate) fn review(&self) -> &[Binding] {
        &self.find[1]
    }

    pub(crate) fn lookup(&self, mods: Mods, key: Key) -> Option<Action> {
        self.panels().iter().find(|b| b.key == key && mods.matches_logically(b.mods)).map(|b| b.action)
    }
}

/// One row of the editor: an action and its keys.
#[derive(Clone, PartialEq, Debug)]
pub struct KeyRow {
    pub context: &'static str,
    pub action: Action,
    pub label: String,
    pub keys: Vec<String>,
    /// Not as built in.
    pub own: bool,
}

pub const HELP: &str = "Type to find · Enter new key · Insert another key · Delete none · F5 as built in · F8 all as built in · Esc close";

impl Frontend {
    /// The key to show for an action (`""`: none).
    pub fn shortcut(&self, action: Action) -> String {
        let at = usize::from(action.is_review());
        self.keymap.show[at].iter().find(|b| b.action == action).map(|b| chord_label(b.mods, b.key)).unwrap_or_default()
    }

    /// The key shown for `action` is the built-in one.
    pub fn is_usual(&self, action: Action) -> bool {
        let built_in = CONTEXTS[usize::from(action.is_review())].1;
        let first = built_in.iter().find(|b| b.action == action).map(|b| chord_label(b.mods, b.key)).unwrap_or_default();
        self.shortcut(action) == first
    }

    /// The changed keys, for the key reference: keys and what they do now.
    pub fn own_keys(&self) -> Vec<(String, String)> {
        let own = self.engine().setting("keymap").unwrap_or_default();
        let row = |(chord, action): (&String, &Value)| {
            let label = actions().into_iter().find(|a| Some(action_id(*a).as_str()) == action.as_str()).map_or("nothing".to_owned(), action_label);
            (chord.clone(), label)
        };
        CONTEXTS.iter().flat_map(|(c, _)| own[c].as_object().into_iter().flatten().map(row).collect::<Vec<_>>()).collect()
    }

    pub fn key_rows(&self, filter: &str) -> Vec<KeyRow> {
        let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        let rows = |i: usize| {
            let (context, built_in) = CONTEXTS[i];
            let keys = |of: &[Binding], a: Action| of.iter().filter(|b| b.action == a).map(|b| chord_label(b.mods, b.key)).collect::<Vec<_>>();
            actions().into_iter().filter(move |a| a.is_review() == (i == 1)).map(move |action| {
                let now = keys(&self.keymap.show[i], action);
                let mut before = keys(built_in, action);
                let mut sorted = now.clone();
                before.sort();
                sorted.sort();
                KeyRow { context, action, label: action_label(action), own: sorted != before, keys: now }
            })
        };
        rows(0)
            .chain(rows(1))
            .filter(|r| {
                let text = format!("{} {}", r.label, r.keys.join(" ")).to_lowercase();
                words.iter().all(|w| text.contains(w))
            })
            .collect()
    }

    pub(crate) fn keys_dialog(&mut self) {
        self.dialog = Some(Dialog::Keys { cursor: 0, filter: String::new(), ask: None, note: None });
    }

    /// The editor owns the keyboard.
    pub(crate) fn key_editor_keys(&mut self, input: &mut dyn Input) -> bool {
        const N: Mods = Mods::NONE;
        let Some(Dialog::Keys { cursor, filter, ask, .. }) = self.dialog.clone() else { return false };
        let set = |fe: &mut Frontend, cursor: usize, filter: String, ask: Option<KeyAsk>, note: Option<String>| {
            fe.dialog = Some(Dialog::Keys { cursor, filter, ask, note });
        };
        let rows = self.key_rows(&filter);
        let cursor = cursor.min(rows.len().saturating_sub(1));
        if let Some(ask) = ask {
            let Some((mods, key)) = input.take_key() else {
                input.discard_text();
                return true;
            };
            while input.take_key().is_some() {}
            input.discard_text();
            if key == Key::Escape {
                set(self, cursor, filter, None, None);
                return true;
            }
            let Some(row) = rows.get(cursor) else { return true };
            let chord = chord_label(mods, key);
            let taken = ask.taken.as_deref() == Some(chord.as_str());
            let (next, note) = match self.give_key(row, &chord, ask.another, taken) {
                Ok(()) => (None, None),
                Err(e) if e.code == ErrorCode::AlreadyExists => {
                    (Some(KeyAsk { taken: Some(chord), ..ask }), Some(format!("{}; press it again to take it, Esc leaves it", e.message)))
                }
                Err(e) => (Some(KeyAsk { taken: None, ..ask }), Some(e.message)),
            };
            set(self, cursor, filter, next, note);
            return true;
        }
        let last = rows.len().saturating_sub(1);
        let to = if input.consume(N, Key::Up) {
            Some(cursor.saturating_sub(1))
        } else if input.consume(N, Key::Down) {
            Some((cursor + 1).min(last))
        } else if input.consume(N, Key::PageUp) {
            Some(cursor.saturating_sub(10))
        } else if input.consume(N, Key::PageDown) {
            Some((cursor + 10).min(last))
        } else if input.consume(N, Key::Home) {
            Some(0)
        } else if input.consume(N, Key::End) {
            Some(last)
        } else {
            None
        };
        if let Some(to) = to {
            set(self, to, filter, None, None);
        } else if input.consume(N, Key::Escape) {
            self.dialog = None;
        } else if let Some(another) = if input.consume(N, Key::Enter) { Some(false) } else { input.consume(N, Key::Insert).then_some(true) } {
            if !rows.is_empty() {
                set(self, cursor, filter, Some(KeyAsk { another, taken: None }), Some("Press the new key".into()));
            }
        } else if input.consume(N, Key::F(8)) {
            let r = self.cmd("keymap.reset", json!({}));
            set(self, cursor, filter, None, Some(r.map_or_else(|e| e.message, |_| "All keys are as built in".into())));
        } else if let Some(clear) = if input.consume(N, Key::Delete) { Some(true) } else { input.consume(N, Key::F(5)).then_some(false) } {
            let note = rows.get(cursor).and_then(|r| if clear { self.clear_keys(r) } else { self.built_in_keys(r) }.err()).map(|e| e.message);
            set(self, cursor, filter, None, note);
        } else {
            let back = input.consume(N, Key::Backspace);
            let typed = input.take_text(&mut |_| true);
            if back || !typed.is_empty() {
                let mut filter = filter;
                if back {
                    filter.pop();
                }
                filter.push_str(&typed);
                set(self, 0, filter, None, None);
            }
        }
        input.discard_text();
        true
    }

    fn give_key(&mut self, row: &KeyRow, chord: &str, another: bool, replace: bool) -> Result<(), filecraft_model::FcError> {
        self.cmd("keymap.bind", json!({"context": row.context, "keys": chord, "action": action_id(row.action), "replace": replace}))?;
        if !another {
            for old in row.keys.iter().filter(|k| *k != chord) {
                self.cmd("keymap.unbind", json!({"context": row.context, "keys": old}))?;
            }
        }
        Ok(())
    }

    fn clear_keys(&mut self, row: &KeyRow) -> Result<(), filecraft_model::FcError> {
        row.keys.iter().try_for_each(|k| self.cmd("keymap.unbind", json!({"context": row.context, "keys": k})).map(|_| ()))
    }

    fn built_in_keys(&mut self, row: &KeyRow) -> Result<(), filecraft_model::FcError> {
        self.clear_keys(row)?;
        let built_in = CONTEXTS.iter().find(|(c, _)| *c == row.context).map(|(_, k)| *k).unwrap_or_default();
        built_in.iter().filter(|b| b.action == row.action).try_for_each(|b| {
            let keys = json!({"context": row.context, "keys": chord_label(b.mods, b.key), "action": action_id(row.action), "replace": true});
            self.cmd("keymap.bind", keys).map(|_| ())
        })
    }
}

/// The editor waits for a key.
#[derive(Clone, PartialEq, Debug)]
pub struct KeyAsk {
    /// One more, the others stay.
    pub another: bool,
    /// These belong to another action; pressed again they change hands.
    pub taken: Option<String>,
}

impl Action {
    /// Works only in a Change Review.
    pub fn is_review(self) -> bool {
        REVIEW_KEYMAP.iter().any(|b| b.action == self)
    }
}
