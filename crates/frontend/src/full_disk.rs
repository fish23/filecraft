//! D-50, FC-FS-09: what to do when a copy or move does not fit. The safe way writes the new file
//! next to the old one, so it needs room for both; overwriting in place needs none, but has no
//! guarantees. It is offered only when it would fit, and only a person can choose it.

use filecraft_model::ErrorCode;
use serde_json::{Value, json};

use crate::{Dialog, Frontend, Input, Key, Mods, format_size};

/// The text above the tick, the same in both frontends.
pub const EXPLAIN: &str = "The safe way keeps the old file until the new one is complete, and there is no room for both. \
Overwriting in place needs no extra space, but if it is interrupted the file is damaged.";
pub const TICK: &str = "Overwrite in place, without guarantees (F2)";

/// The dialog's first line.
pub fn headline(needed: u64, free: u64) -> String {
    format!("Not enough space: {} B needed, {} B free.", format_size(needed), format_size(free))
}

/// Why the first failed item of a finished operation failed.
pub(crate) fn first_failure(op: &Value) -> Option<&str> {
    let r = &op["report"];
    r["failed"].as_array().or_else(|| r["failures"].as_array())?.first()?["error"]["message"].as_str()
}

impl Frontend {
    /// The question for a finished operation that would fit when written in place.
    pub(crate) fn full_disk_question(op: &Value) -> Option<Dialog> {
        let moving = match op["kind"].as_str()? {
            "copy" => false,
            "move" => true,
            _ => return None,
        };
        let short: Vec<&Value> = op["report"]["failed"]
            .as_array()?
            .iter()
            .filter(|f| f["error"]["code"] == ErrorCode::InsufficientSpace.as_str() && f["error"]["details"]["direct_possible"] == true)
            .collect();
        let d = &short.first()?["error"]["details"];
        Some(Dialog::FullDisk {
            moving,
            // A refused copy did nothing yet: all of it again. A move may have moved a part.
            sources: if moving { short.iter().map(|f| f["source"].clone()).collect() } else { op["sources"].as_array()?.clone() },
            dest: op["dest"].clone(),
            needed: d["needed"].as_u64()?,
            free: d["free"].as_u64()?,
            agreed: false,
        })
    }

    pub(crate) fn full_disk_keys(&mut self, input: &mut dyn Input) -> bool {
        let Some(Dialog::FullDisk { agreed, .. }) = self.dialog.as_mut() else { return false };
        if input.consume(Mods::NONE, Key::F(2)) || input.consume(Mods::NONE, Key::Space) {
            *agreed = !*agreed;
            return true;
        }
        false
    }

    /// The same operation again, straight into the existing files (each is still asked about).
    pub(crate) fn overwrite_in_place(&mut self, moving: bool, sources: &[Value], dest: &Value) -> Result<Value, filecraft_model::FcError> {
        let command = if moving { "file.move" } else { "file.copy" };
        self.cmd(command, json!({"sources": sources, "dest": dest, "on_collision": "ask", "mode": "foreground", "direct": true}))
    }
}
