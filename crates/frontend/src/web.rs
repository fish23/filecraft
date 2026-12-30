//! The local web server in the shared frontend (D-55): Alt+W sets it up for the active panel's
//! directory and, while it runs, stops it. GUI and TUI only draw this.

use serde_json::{Value, json};

use crate::state::{Dialog, Frontend};
use crate::{Input, Key, Mods};

/// The rows of the set-up dialog; the last one is the port field.
pub const WEB_OPTIONS: [&str; 3] = ["Share on the local network", "Live reload (pages refresh after a change)", "New key (old links stop working)"];
pub const WEB_PORT_ROW: usize = WEB_OPTIONS.len();
pub const WEB_WARNING: &str = "Anyone on this network who has the link can read these files. Nothing is encrypted.";

/// What the running server is reachable at.
#[derive(Clone, PartialEq, Debug)]
pub struct WebRunning {
    pub dir: String,
    pub url: String,
    pub lan_url: Option<String>,
}

impl Frontend {
    /// The running server, for the status line and the info dialog.
    pub fn web_running(&self) -> Option<&WebRunning> {
        self.web.as_ref()
    }

    /// Alt+W: stops the running server, else asks how to start one.
    pub(crate) fn web_toggle(&mut self) {
        let status = match self.cmd("serve.status", json!({})) {
            Ok(v) => v,
            Err(e) => {
                self.status = Some(e.message);
                return;
            }
        };
        if status["running"] == true {
            match self.cmd("serve.stop", json!({})) {
                Ok(_) => {
                    self.web = None;
                    self.status = Some("Web server stopped".into());
                }
                Err(e) => self.status = Some(e.message),
            }
            return;
        }
        let port = status["port"].as_u64().filter(|p| *p != 0).map(|p| p.to_string()).unwrap_or_default();
        self.dialog = Some(Dialog::WebServer { on: [false; 3], port, row: 0 });
    }

    /// Up, Down, Tab, Space and the port's digits; Enter and Esc are the dialog's own.
    pub(crate) fn web_keys(&mut self, input: &mut dyn Input) -> bool {
        const N: Mods = Mods::NONE;
        let Some(Dialog::WebServer { on, port, row }) = self.dialog.as_mut() else { return false };
        if input.consume(N, Key::Up) || input.consume(Mods::SHIFT, Key::Tab) {
            *row = row.checked_sub(1).unwrap_or(WEB_PORT_ROW);
        } else if input.consume(N, Key::Down) || input.consume(N, Key::Tab) {
            *row = if *row >= WEB_PORT_ROW { 0 } else { *row + 1 };
        } else if *row < WEB_PORT_ROW && input.consume(N, Key::Space) {
            on[*row] = !on[*row];
        } else if *row == WEB_PORT_ROW {
            if input.consume(N, Key::Backspace) {
                port.pop();
            }
            port.push_str(&input.take_text(&mut |text| text.bytes().all(|b| b.is_ascii_digit())));
            port.truncate(5);
            return false;
        } else {
            return false;
        }
        input.discard_text();
        true
    }

    /// Enter in the set-up dialog; it stays open on an error.
    pub(crate) fn web_start(&mut self, target: Value, on: [bool; 3], port: String, row: usize) {
        let mut params = json!({"target": target, "share": on[0], "live": on[1], "new_key": on[2]});
        let result = match port.trim() {
            "" => self.cmd("serve.start", params),
            text => match text.parse::<u16>() {
                Ok(n) => {
                    params["port"] = json!(n);
                    self.cmd("serve.start", params)
                }
                Err(_) => {
                    self.status = Some("Port is a number up to 65535 (empty: any free one)".into());
                    self.dialog = Some(Dialog::WebServer { on, port, row });
                    return;
                }
            },
        };
        match result {
            Ok(v) => {
                let text = |key: &str| v[key].as_str().map(str::to_owned);
                self.web = Some(WebRunning { dir: text("dir").unwrap_or_default(), url: text("url").unwrap_or_default(), lan_url: text("lan_url") });
                self.dialog = Some(Dialog::WebInfo);
            }
            Err(e) => {
                self.status = Some(e.message);
                self.dialog = Some(Dialog::WebServer { on, port, row });
            }
        }
    }

    /// The QR code of the network link, dark modules `true`, without the quiet zone.
    pub fn web_qr(&self) -> Option<Vec<Vec<bool>>> {
        let code = qrcode::QrCode::new(self.web.as_ref()?.lan_url.as_ref()?).ok()?;
        Some(code.to_colors().chunks(code.width()).map(|row| row.iter().map(|c| *c == qrcode::Color::Dark).collect()).collect())
    }
}
