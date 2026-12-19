//! Commands of the catalogue only a frontend can carry out (scope `ui`): the engine checked them
//! and left them; they are done right after the command, so its result says whether they worked.

use filecraft_engine::UiRequest;
use filecraft_model::{ErrorCode, FcError};

use crate::keys::{Action, MENU, action_id};
use crate::state::Frontend;

/// The dialogs `ui.dialog_open` knows: the menu items that end with an ellipsis, by action name.
pub fn dialog_names() -> Vec<String> {
    MENU.iter().flat_map(|(_, items)| items.iter()).filter(|(label, _)| label.ends_with('…')).map(|(_, a)| action_id(*a)).collect()
}

impl Frontend {
    pub(crate) fn ui_requested(&mut self) -> Result<(), FcError> {
        for UiRequest { command, params } in self.engine_mut().take_ui_requests() {
            match command.as_str() {
                "clipboard" => {
                    self.clipboard = params["text"].as_str().map(str::to_owned);
                    self.status = Some(
                        if params["exact"] == true {
                            "Copied to the clipboard"
                        } else {
                            "Copied; a name that is not text has \u{fffd} for some bytes"
                        }
                        .into(),
                    );
                }
                "panel.resize" => {
                    if let Some(p) = params["percent"].as_u64() {
                        self.split_set(p * 10);
                    }
                }
                "panel.reset_split" => self.split_equal(),
                "panel.maximize" | "panel.restore" => {
                    if let Some(side) =
                        params.get("target").and_then(|t| t["panel"].as_str()).and_then(|s| ["left", "right"].iter().position(|x| *x == s))
                    {
                        self.focus(side);
                    }
                    if self.one_panel() != (command == "panel.maximize") {
                        self.toggle_one_panel();
                    }
                }
                "view.quick_search" => {
                    self.terminal_focus(false);
                    let text = params.get("text").and_then(|t| t.as_str()).unwrap_or_default().to_owned();
                    self.quick_jump(&text);
                    self.quick = Some(text);
                }
                "ui.dialog_close" => self.close_dialog(),
                "ui.dialog_open" => {
                    let name = params["dialog"].as_str().unwrap_or_default();
                    let known: Option<Action> = MENU
                        .iter()
                        .flat_map(|(_, items)| items.iter())
                        .find(|(label, a)| label.ends_with('…') && action_id(*a) == name)
                        .map(|(_, a)| *a);
                    let Some(action) = known else {
                        return Err(FcError::new(ErrorCode::InvalidParams, format!("no dialog {name} (there are: {})", dialog_names().join(", "))));
                    };
                    self.act(action);
                }
                _ => {}
            }
        }
        Ok(())
    }
}
