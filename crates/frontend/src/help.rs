//! The key reference (F1): sections, the everyday keys of the two panels first; typing finds.

use crate::{Frontend, Input, Key, Mods};

/// One section: its title and the rows (keys, what they do). Every binding of the keymaps is
/// here under its [`crate::chord_label`] (a test checks it).
pub type KeySection = (&'static str, &'static [(&'static str, &'static str)]);

pub const KEYS: &[KeySection] = &[
    (
        "Panels",
        &[
            ("Tab", "go to the other panel"),
            ("Ctrl+U", "swap the panels"),
            ("Alt+I", "same directory in the other panel"),
            ("Alt+S", "the panels go together (synchronous navigation)"),
            ("Alt+O", "directory under the cursor in the other panel"),
            ("Alt+Z", "one panel over the whole window / both"),
            ("Alt+E", "both panels equal (50:50)"),
            ("Alt+Shift+Left / Alt+Shift+Right", "move the line between the panels"),
        ],
    ),
    (
        "Moving around",
        &[
            ("Enter", "open the directory or file"),
            ("Backspace", "up one directory"),
            ("Alt+Left / Alt+Right", "back / forward"),
            ("Ctrl+L", "go to a path (Up/Down: history)"),
            ("Ctrl+D", "bookmarks (/ find, F3 detail, F2 drive letter)"),
            ("Ctrl+B", "add a bookmark: this place or a Git address"),
            ("Alt+F1 / Alt+F2", "drives C: to Z: and mounted disks, left / right panel"),
            ("Ctrl+S", "quick search: type a name (Esc ends)"),
            ("Ctrl+R", "refresh (Git panel: fetch)"),
            ("Up / Down / PageUp / PageDown / Home / End", "move the cursor"),
            ("Right / Left", "Tree: open / fold a directory"),
        ],
    ),
    (
        "Files",
        &[
            ("F3", "view (F4 hex, F2 wrap)"),
            ("F4", "edit"),
            ("F5", "copy"),
            ("F6", "move"),
            ("Shift+F6", "rename"),
            ("F7", "new directory"),
            ("F8 / Delete", "move to the trash"),
            ("Shift+F8 / Shift+Delete", "delete permanently"),
            ("Ctrl+M", "Multi-Rename"),
            ("Alt+F5 / Alt+F9", "pack / unpack"),
            ("Shift+Enter", "open with…"),
            ("Shift+F10", "context menu (also Shift+right click)"),
        ],
    ),
    (
        "Selecting",
        &[
            ("Insert", "select and go down"),
            ("Space", "select (also right click)"),
            ("Ctrl+Space", "size of a directory, or of an archive unpacked"),
            ("Ctrl+A", "select all"),
            ("+ / -", "select / unselect by mask (*, abc.*)"),
            ("Num *", "invert the selection"),
            ("Alt+Y / Alt+Shift+Y", "names / whole paths to the clipboard"),
        ],
    ),
    (
        "Tabs and views",
        &[
            ("Ctrl+T / Ctrl+W", "new / close tab"),
            ("Ctrl+Tab / Ctrl+Shift+Tab", "next / previous tab"),
            ("Ctrl+Shift+PageUp / Ctrl+Shift+PageDown", "move the tab left / right"),
            ("Ctrl+F1 / Ctrl+F2", "Brief / Full"),
            ("Ctrl+F7 / Ctrl+F8 / Ctrl+F9", "File List / Custom Columns / Tree"),
            ("Ctrl+Shift+F1", "Thumbnails"),
            ("Ctrl+Q", "Quick View in the other panel"),
            ("Ctrl+F3 / Ctrl+F4", "sort by name / extension"),
            ("Ctrl+F5 / Ctrl+F6", "sort by date / size"),
            ("Ctrl+F", "filter the panel (Up/Down: type)"),
            ("Ctrl+H", "show or hide hidden files"),
        ],
    ),
    ("Web server", &[("Alt+W", "serve this directory (archive, Git: a copy) / stop the server")]),
    ("Git", &[("Ctrl+G", "mount a repository read-only"), ("Alt+C", "choose a commit"), ("Alt+G", "mounts and cache (P download, U unmount)")]),
    (
        "Command line and terminal",
        &[
            ("letters", "type a command; Enter runs it in this directory"),
            ("Alt+Enter", "put the name (or the selected ones) into the command"),
            ("Alt+A", "put the panel's path into the command"),
            ("Alt+P / Alt+N", "command before / after (history)"),
            ("Alt+T", "terminal: open, go to, hide"),
            ("Ctrl+O", "terminal: show / hide (a running program gets it)"),
            ("Alt+Z", "in the terminal: whole window / back"),
            ("Alt+Shift+Up / Alt+Shift+Down", "taller / shorter"),
            ("Shift+PageUp / Shift+PageDown", "its history (also the wheel)"),
            ("Ctrl+Shift+V", "paste (window)"),
        ],
    ),
    (
        "Running operation",
        &[
            ("Ctrl+P", "pause / resume"),
            ("Ctrl+Shift+B", "to the background / foreground"),
            ("Ctrl+K", "cancel"),
            ("1-9, A", "existing target: option, apply to all"),
        ],
    ),
    (
        "Program",
        &[
            ("F1", "this key reference"),
            ("F9", "menu with every command (terminal)"),
            ("Ctrl+I", "access policy of a restricted session"),
            ("F10 / Alt+F4", "quit"),
        ],
    ),
    (
        "Sandbox review",
        &[
            ("F2", "validate"),
            ("F9", "commit (the sandbox ID is typed to confirm)"),
            ("Shift+F9", "discard (likewise)"),
            ("Ctrl+F", "all entries / changes only"),
            ("Ctrl+J", "journal"),
            ("Escape", "close the review"),
        ],
    ),
];

impl Frontend {
    /// Version, renderer and log (FC-UX-06, FC-SET-03).
    fn about(&self) -> Vec<(String, String)> {
        let mut rows = vec![("Version".to_owned(), env!("CARGO_PKG_VERSION").to_owned())];
        rows.push(("Drawn by".to_owned(), self.renderer.unwrap_or("the terminal").to_owned()));
        if let Some(p) = self.engine().log_path() {
            rows.push(("Log".to_owned(), p.display().to_string()));
        }
        if self.safe_mode {
            rows.push(("Safe mode".to_owned(), "your settings are not used or changed, no program is started".to_owned()));
        }
        rows
    }

    pub(crate) fn open_help(&mut self) {
        self.show_keys = true;
        self.help_filter.clear();
        self.help_step = 0;
    }

    /// The sections with the rows that contain every typed word.
    /// Keys the person changed come first, under their own title.
    pub fn help_sections(&self) -> Vec<(&'static str, Vec<(String, String)>)> {
        let filter = self.help_filter.to_lowercase();
        let wanted = |text: &str| filter.split_whitespace().all(|w| text.contains(w));
        let built_in = KEYS.iter().map(|(title, rows)| (*title, rows.iter().map(|(k, what)| ((*k).to_owned(), (*what).to_owned())).collect()));
        std::iter::once(("Your own keys (Tools, Keys…)", self.own_keys()))
            .chain(built_in)
            .chain(std::iter::once(("This program", self.about())))
            .map(|(title, rows): (_, Vec<(String, String)>)| {
                (title, rows.into_iter().filter(|(k, what)| wanted(&format!("{k} {what}").to_lowercase())).collect::<Vec<_>>())
            })
            .filter(|(_, rows)| !rows.is_empty())
            .collect()
    }

    /// The help owns the keyboard: Escape or F1 closes, arrows scroll, text finds.
    pub(crate) fn help_keys(&mut self, input: &mut dyn Input) {
        const N: Mods = Mods::NONE;
        if input.consume(N, Key::Escape) || input.consume(N, Key::F(1)) {
            self.show_keys = false;
            input.discard_text();
            return;
        }
        for (key, by) in [(Key::Down, 1), (Key::Up, -1), (Key::PageDown, 15), (Key::PageUp, -15), (Key::End, 10_000), (Key::Home, -10_000)] {
            if input.consume(N, key) {
                self.help_step += by;
            }
        }
        let back = input.consume(N, Key::Backspace);
        let typed = input.take_text(&mut |_| true);
        if back {
            self.help_filter.pop();
        }
        self.help_filter.push_str(&typed);
        if back || !typed.is_empty() {
            self.help_step = -10_000; // what was found is at the top
        }
    }
}
