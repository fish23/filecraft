//! The keymap: neutral keys and modifiers, the actions they trigger, and the input source a
//! frontend implements (egui events in the GUI, terminal events in the TUI, a script in tests).

/// A key as every frontend can report it. Letters and digits are [`Key::Char`] in lowercase.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    Escape,
    Backspace,
    Tab,
    Insert,
    Delete,
    Space,
    Plus,
    Minus,
    NumpadMultiply,
    /// F1–F12.
    F(u8),
    /// `a`–`z`, `0`–`9`.
    Char(char),
}

/// Held modifiers. Ctrl is the command key on Linux.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Mods {
    pub const NONE: Mods = Mods { ctrl: false, shift: false, alt: false };
    pub const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false };
    pub const SHIFT: Mods = Mods { ctrl: false, shift: true, alt: false };
    pub const ALT: Mods = Mods { ctrl: false, shift: false, alt: true };
    pub const CTRL_SHIFT: Mods = Mods { ctrl: true, shift: true, alt: false };

    /// Whether held modifiers `self` trigger a binding with `pattern`: Ctrl must match exactly,
    /// extra Shift or Alt are tolerated (they are needed to type some keys, e.g. `+`). Bindings
    /// are therefore tried most specific first (egui's `consume_key` semantics).
    pub fn matches_logically(self, pattern: Mods) -> bool {
        (!pattern.alt || self.alt) && (!pattern.shift || self.shift) && self.ctrl == pattern.ctrl
    }
}

/// Everything a key, a menu item or a key-bar button can ask for. Each is carried out by
/// [`crate::Frontend::act`] the same way in every frontend.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Action {
    CursorUp,
    CursorDown,
    PageUp,
    PageDown,
    CursorFirst,
    CursorLast,
    /// Open the directory or archive under the cursor, view a file.
    Enter,
    Parent,
    Back,
    Forward,
    Home,
    Refresh,
    OtherPanel,
    SwapPanels,
    /// Alt+Shift+Left/Right (MC): the line between the panels; Alt+E: 50:50 (FC-PNL-02).
    SplitLeft,
    SplitRight,
    SplitEqual,
    /// Alt+Z: the active panel over the whole window, and back.
    OnePanel,
    /// Alt+I (MC): the other panel shows the active panel's place, same cursor (D-39).
    MirrorPanel,
    /// Alt+O (MC): the directory under the cursor opens in the other panel (D-39).
    OpenInOther,
    /// Insert: select and move down.
    SelectAdvance,
    /// Space: select without moving.
    SelectToggle,
    /// Ctrl+Space: the size of a directory or what an archive holds.
    MeasureSize,
    SelectAll,
    SelectNone,
    SelectInvert,
    /// `+` / `-`: select or unselect by mask (D-43); keys only, the TUI menu (100×30) has no
    /// room for more rows.
    SelectMask,
    UnselectMask,
    TabNew,
    TabClose,
    TabNext,
    TabPrev,
    /// Ctrl+Shift+PageUp/PageDown: the tab's place among the panel's tabs (FC-PNL-01).
    TabLeft,
    TabRight,
    /// Alt+S: synchronous navigation, from what the panels show now (FC-PNL-03).
    SyncPanels,
    /// Alt+Y / Alt+Shift+Y: names or whole paths into the clipboard (FC-UX-02).
    CopyName,
    CopyPath,
    ToggleHidden,
    ViewBrief,
    ViewFull,
    /// File List: names only (FC-VIEW-01).
    ViewList,
    /// Custom Columns: the tab's own columns (FC-VIEW-02).
    ViewCustom,
    /// Tree: the directories from the root to the location (FC-VIEW-01).
    ViewTree,
    /// Thumbnails: a grid of pictures (FC-VIEW-01/04).
    ViewThumbnails,
    /// Ctrl+Q: the other panel previews the entry under the cursor (FC-VIEW-01).
    QuickView,
    /// Ctrl+F: filter the panel by name mask and type (FC-VIEW-03).
    Filter,
    /// Order, visibility and widths of Custom Columns (FC-VIEW-02).
    Columns,
    /// Colouring by type on or off (FC-VIEW-03).
    Colors,
    /// The theme list and editor (FC-THM).
    Themes,
    /// Tools → Settings…
    Settings,
    /// Tools → Keys…: the keymap editor (FC-UX-03).
    Keys,
    /// Which buttons the toolbar shows, and their order (FC-UX-01).
    Toolbar,
    /// Shift+F10 (or Shift+right click): what can be done with the entry under the cursor.
    ContextMenu,
    /// Row height and icon size (FC-VIEW-02).
    RowsTaller,
    RowsShorter,
    IconsLarger,
    IconsSmaller,
    /// Right / Left in the tree: open the directory, fold it (or go up).
    TreeExpand,
    TreeCollapse,
    /// Show or hide a column of the tab's custom set.
    ColumnExtension,
    ColumnSize,
    ColumnDate,
    ColumnPermissions,
    SortName,
    SortExtension,
    SortDate,
    SortSize,
    SortPermissions,
    View,
    Copy,
    Move,
    Rename,
    Mkdir,
    Trash,
    Delete,
    Pack,
    Unpack,
    MultiRename,
    Hotlist,
    /// Ctrl+B: add a bookmark, a place or a public Git repository, under a name (D-39).
    BookmarkAdd,
    /// Alt+C: choose a commit of the Git panel; Alt+G: Git mounts and cache (G.0R step 3b, 3c).
    GitCommits,
    GitMounts,
    /// Alt+W (D-55): the local web server of the active panel's directory.
    WebServer,
    /// Alt+F1 / Alt+F2: the drive list for the left / right panel (D-44).
    DrivesLeft,
    DrivesRight,
    /// Ctrl+G: mount a Git repository (G.0R step 3).
    GitMount,
    /// Alt+T, Ctrl+O: the built-in terminal (D-48); Alt+Shift+Up/Down: its height.
    Terminal,
    /// Ctrl+O (MC): hides or shows it whoever has the keys.
    TerminalShow,
    TerminalTaller,
    TerminalShorter,
    /// Tools → Terminal settings…, Associations… (T4, FC-OPEN-02).
    TerminalSettings,
    Associations,
    /// Ctrl+S: find a name by typing (D-48; without a command line typing alone does it).
    QuickSearch,
    /// Alt+Enter / Alt+A: names or the panel's path into the command line.
    InsertName,
    InsertPath,
    /// Alt+P / Alt+N: the command line's history.
    HistoryBack,
    HistoryForward,
    /// The desktop's terminal, or the whole screen for a shell (D-39); menu only since D-48.
    Shell,
    AccessPolicy,
    Recover,
    ZipWrite,
    KeysHelp,
    /// F4: edit with the external editor (D-29).
    Edit,
    /// Shift+Enter: open with a program typed in (Open With / Always Open With).
    OpenWith,
    /// Ctrl+L: type a path or pick one from the panel's history.
    GoTo,
    /// The current operation (the oldest one not finished): pause or resume it,
    OpPause,
    /// switch it between foreground and background,
    OpBackground,
    /// or cancel it.
    OpCancel,
    /// Change Review (FC.10): Esc leaves it,
    ReviewClose,
    /// F2 checks the sandbox against the original,
    ReviewValidate,
    /// F9 / Shift+F9 commit or discard the whole sandbox (the sandbox ID is typed to confirm),
    ReviewCommit,
    ReviewDiscard,
    /// Ctrl+F switches All / Changes only,
    ReviewFilter,
    /// Ctrl+J shows the journal (the history, not the diff).
    ReviewJournal,
    Quit,
}

/// One key binding.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Binding {
    pub mods: Mods,
    pub key: Key,
    pub action: Action,
}

const fn b(mods: Mods, key: Key, action: Action) -> Binding {
    Binding { mods, key, action }
}

const N: Mods = Mods::NONE;
const C: Mods = Mods::CTRL;
const S: Mods = Mods::SHIFT;
const A: Mods = Mods::ALT;
const AS: Mods = Mods { ctrl: false, shift: true, alt: true };

/// The panel keymap, most specific first (Alt+F5 before F5, Ctrl+Shift+Tab before Ctrl+Tab).
/// The first binding whose key is pressed with logically matching modifiers wins.
pub const KEYMAP: &[Binding] = &[
    // Before the plain arrows, which take any Shift and Alt.
    b(AS, Key::Up, Action::TerminalTaller),
    b(AS, Key::Down, Action::TerminalShorter),
    b(N, Key::Up, Action::CursorUp),
    b(N, Key::Down, Action::CursorDown),
    b(N, Key::PageUp, Action::PageUp),
    b(N, Key::PageDown, Action::PageDown),
    b(N, Key::Home, Action::CursorFirst),
    b(N, Key::End, Action::CursorLast),
    b(S, Key::Enter, Action::OpenWith),
    b(A, Key::Enter, Action::InsertName),
    b(N, Key::Enter, Action::Enter),
    b(N, Key::Backspace, Action::Parent),
    // Alt+Shift before Alt: an unshifted binding also takes the shifted key.
    b(AS, Key::Left, Action::SplitLeft),
    b(AS, Key::Right, Action::SplitRight),
    b(A, Key::Char('e'), Action::SplitEqual),
    b(A, Key::Char('z'), Action::OnePanel),
    b(A, Key::Left, Action::Back),
    b(A, Key::Right, Action::Forward),
    b(N, Key::Tab, Action::OtherPanel),
    b(N, Key::Insert, Action::SelectAdvance),
    b(C, Key::Space, Action::MeasureSize),
    b(N, Key::Space, Action::SelectToggle),
    b(C, Key::Char('a'), Action::SelectAll),
    b(N, Key::Plus, Action::SelectMask),
    b(N, Key::Minus, Action::UnselectMask),
    b(N, Key::NumpadMultiply, Action::SelectInvert),
    b(C, Key::Char('t'), Action::TabNew),
    b(C, Key::Char('w'), Action::TabClose),
    b(Mods::CTRL_SHIFT, Key::Tab, Action::TabPrev),
    b(C, Key::Tab, Action::TabNext),
    b(Mods::CTRL_SHIFT, Key::PageUp, Action::TabLeft),
    b(Mods::CTRL_SHIFT, Key::PageDown, Action::TabRight),
    b(C, Key::Char('u'), Action::SwapPanels),
    b(A, Key::Char('s'), Action::SyncPanels),
    b(AS, Key::Char('y'), Action::CopyPath),
    b(A, Key::Char('y'), Action::CopyName),
    b(A, Key::Char('i'), Action::MirrorPanel),
    b(A, Key::Char('o'), Action::OpenInOther),
    b(C, Key::Char('r'), Action::Refresh),
    b(C, Key::Char('i'), Action::AccessPolicy),
    b(C, Key::Char('m'), Action::MultiRename),
    b(C, Key::Char('d'), Action::Hotlist),
    b(C, Key::Char('h'), Action::ToggleHidden),
    b(C, Key::Char('l'), Action::GoTo),
    b(C, Key::Char('f'), Action::Filter),
    b(C, Key::Char('q'), Action::QuickView),
    b(C, Key::Char('p'), Action::OpPause),
    // D-39: Ctrl+Shift+B before Ctrl+B (an unshifted binding also takes the shifted key).
    b(Mods::CTRL_SHIFT, Key::Char('b'), Action::OpBackground),
    b(C, Key::Char('b'), Action::BookmarkAdd),
    b(C, Key::Char('g'), Action::GitMount),
    b(A, Key::Char('c'), Action::GitCommits),
    b(A, Key::Char('g'), Action::GitMounts),
    b(A, Key::Char('w'), Action::WebServer),
    b(A, Key::F(1), Action::DrivesLeft),
    b(A, Key::F(2), Action::DrivesRight),
    // Alt+T first: menus show it, and Ctrl+O never arrives inside Midnight Commander.
    b(A, Key::Char('t'), Action::Terminal),
    b(C, Key::Char('o'), Action::TerminalShow),
    b(C, Key::Char('s'), Action::QuickSearch),
    b(A, Key::Char('a'), Action::InsertPath),
    b(A, Key::Char('p'), Action::HistoryBack),
    b(A, Key::Char('n'), Action::HistoryForward),
    b(C, Key::Char('k'), Action::OpCancel),
    b(Mods::CTRL_SHIFT, Key::F(1), Action::ViewThumbnails),
    b(C, Key::F(1), Action::ViewBrief),
    b(C, Key::F(2), Action::ViewFull),
    b(C, Key::F(7), Action::ViewList),
    b(C, Key::F(8), Action::ViewCustom),
    b(C, Key::F(9), Action::ViewTree),
    b(N, Key::Right, Action::TreeExpand),
    b(N, Key::Left, Action::TreeCollapse),
    b(C, Key::F(3), Action::SortName),
    b(C, Key::F(4), Action::SortExtension),
    b(C, Key::F(5), Action::SortDate),
    b(C, Key::F(6), Action::SortSize),
    b(N, Key::F(1), Action::KeysHelp),
    b(N, Key::F(3), Action::View),
    // Shift+F10 before F10: an unshifted binding also takes the shifted key.
    b(S, Key::F(10), Action::ContextMenu),
    // F10 first: menus and the key bar show the first key of an action.
    b(N, Key::F(10), Action::Quit),
    b(A, Key::F(4), Action::Quit),
    b(N, Key::F(4), Action::Edit),
    b(A, Key::F(5), Action::Pack),
    b(A, Key::F(9), Action::Unpack),
    b(N, Key::F(5), Action::Copy),
    b(S, Key::F(6), Action::Rename),
    b(N, Key::F(6), Action::Move),
    b(N, Key::F(7), Action::Mkdir),
    b(S, Key::F(8), Action::Delete),
    b(S, Key::Delete, Action::Delete),
    b(N, Key::F(8), Action::Trash),
    b(N, Key::Delete, Action::Trash),
];

/// The keys that only work in a Change Review, before the panel [`KEYMAP`] (FC-SBCR-04/06/07).
pub const REVIEW_KEYMAP: &[Binding] = &[
    b(N, Key::Escape, Action::ReviewClose),
    b(N, Key::F(2), Action::ReviewValidate),
    b(S, Key::F(9), Action::ReviewDiscard),
    b(N, Key::F(9), Action::ReviewCommit),
    b(C, Key::Char('f'), Action::ReviewFilter),
    b(C, Key::Char('j'), Action::ReviewJournal),
];

/// The action a key pressed with `mods` triggers in the panels.
pub fn lookup(mods: Mods, key: Key) -> Option<Action> {
    KEYMAP.iter().find(|b| b.key == key && mods.matches_logically(b.mods)).map(|b| b.action)
}

/// The stable name of an action in the settings (`ViewThumbnails` is `view_thumbnails`).
pub fn action_id(action: Action) -> String {
    let mut id = String::new();
    for c in format!("{action:?}").chars() {
        if c.is_ascii_uppercase() && !id.is_empty() {
            id.push('_');
        }
        id.push(c.to_ascii_lowercase());
    }
    id
}

/// The action of a stored name, with the menu's label (without its ellipsis). Only menu actions
/// can be named.
pub fn action_from_id(id: &str) -> Option<(Action, &'static str)> {
    MENU.iter().flat_map(|(_, items)| items.iter()).find(|(_, a)| action_id(*a) == id).map(|(label, a)| (*a, label.trim_end_matches('…')))
}

/// Human-readable form of a binding (`Shift+F8`, `Ctrl+T`), for menus and the key bar.
pub fn chord_label(mods: Mods, key: Key) -> String {
    let mut s = String::new();
    for (on, name) in [(mods.ctrl, "Ctrl+"), (mods.alt, "Alt+"), (mods.shift, "Shift+")] {
        if on {
            s.push_str(name);
        }
    }
    match key {
        Key::F(n) => s.push_str(&format!("F{n}")),
        Key::Char(c) => s.extend(c.to_uppercase()),
        Key::NumpadMultiply => s.push_str("Num *"),
        Key::Plus => s.push('+'),
        Key::Minus => s.push('-'),
        other => s.push_str(&format!("{other:?}")),
    }
    s
}

/// The first built-in key of `action` (`""` for menu-only actions); frontends show
/// [`crate::Frontend::shortcut`], which knows the person's own keys.
pub fn shortcut(action: Action) -> String {
    KEYMAP.iter().find(|b| b.action == action).map(|b| chord_label(b.mods, b.key)).unwrap_or_default()
}

/// The menus: title and items (label, action). The GUI adds Appearance and Theme to View; a
/// menu shows each item's key from [`shortcut`].
pub const MENU: &[(&str, &[(&str, Action)])] = &[
    (
        "File",
        &[
            ("New tab", Action::TabNew),
            ("Close tab", Action::TabClose),
            ("View", Action::View),
            ("Edit", Action::Edit),
            ("Open with…", Action::OpenWith),
            ("Copy…", Action::Copy),
            ("Move…", Action::Move),
            ("Rename…", Action::Rename),
            ("New directory…", Action::Mkdir),
            ("Pack…", Action::Pack),
            ("Unpack…", Action::Unpack),
            ("Move to trash…", Action::Trash),
            ("Delete permanently…", Action::Delete),
            ("Calculate size", Action::MeasureSize),
            ("Quit", Action::Quit),
        ],
    ),
    (
        "Edit",
        &[
            ("Select all", Action::SelectAll),
            ("Select none", Action::SelectNone),
            ("Invert selection", Action::SelectInvert),
            ("Copy name to clipboard", Action::CopyName),
            ("Copy path to clipboard", Action::CopyPath),
        ],
    ),
    (
        "View",
        &[
            ("Brief", Action::ViewBrief),
            ("Full", Action::ViewFull),
            ("File List", Action::ViewList),
            ("Custom Columns", Action::ViewCustom),
            ("Tree", Action::ViewTree),
            ("Thumbnails", Action::ViewThumbnails),
            ("Quick View", Action::QuickView),
            ("Column: Extension", Action::ColumnExtension),
            ("Column: Size", Action::ColumnSize),
            ("Column: Date", Action::ColumnDate),
            ("Column: Permissions", Action::ColumnPermissions),
            ("Columns…", Action::Columns),
            ("Filter…", Action::Filter),
            ("Colours by type", Action::Colors),
            ("Themes…", Action::Themes),
            ("Taller rows", Action::RowsTaller),
            ("Shorter rows", Action::RowsShorter),
            ("Larger icons", Action::IconsLarger),
            ("Smaller icons", Action::IconsSmaller),
            ("Show hidden files", Action::ToggleHidden),
            ("Sort by name", Action::SortName),
            ("Sort by extension", Action::SortExtension),
            ("Sort by date", Action::SortDate),
            ("Sort by size", Action::SortSize),
            ("Sort by permissions", Action::SortPermissions),
        ],
    ),
    (
        "Go",
        &[
            ("Go to…", Action::GoTo),
            ("Quick search", Action::QuickSearch),
            ("Back", Action::Back),
            ("Forward", Action::Forward),
            ("Up", Action::Parent),
            ("Home", Action::Home),
            ("Refresh", Action::Refresh),
            ("Other panel", Action::OtherPanel),
            ("Swap panels", Action::SwapPanels),
            ("Same place in the other panel", Action::MirrorPanel),
            ("Open in the other panel", Action::OpenInOther),
            ("Synchronous navigation", Action::SyncPanels),
            ("One panel / both", Action::OnePanel),
            ("Equal panels (50:50)", Action::SplitEqual),
        ],
    ),
    // G.0R step 3: Git sits with the bookmarks, which can hold Git addresses (D-39).
    ("Bookmarks", &[("Bookmarks…", Action::Hotlist), ("Add bookmark…", Action::BookmarkAdd), ("Mount Git…", Action::GitMount)]),
    (
        "Tools",
        &[
            ("Web server…", Action::WebServer),
            ("Terminal", Action::Terminal),
            ("External terminal", Action::Shell),
            ("Multi-Rename…", Action::MultiRename),
            ("Recover interrupted operations", Action::Recover),
            ("Allow writing into ZIP archives…", Action::ZipWrite),
            ("Access policy…", Action::AccessPolicy),
            ("Settings…", Action::Settings),
            ("Terminal settings…", Action::TerminalSettings),
            ("Associations…", Action::Associations),
            ("Keys…", Action::Keys),
            ("Toolbar…", Action::Toolbar),
            ("Context menu", Action::ContextMenu),
        ],
    ),
    ("Operations", &[("Pause / resume", Action::OpPause), ("Background / foreground", Action::OpBackground), ("Cancel", Action::OpCancel)]),
    ("Help", &[("Keyboard", Action::KeysHelp)]),
];

/// The key bar at the bottom of the window (and of the terminal).
pub const KEY_BAR: &[(&str, &str, Action)] = &[
    ("F3", "View", Action::View),
    ("F4", "Edit", Action::Edit),
    ("F5", "Copy", Action::Copy),
    ("F6", "Move", Action::Move),
    ("F7", "MkDir", Action::Mkdir),
    ("F8", "Trash", Action::Trash),
    ("Shift+F8", "Delete", Action::Delete),
    ("F10", "Quit", Action::Quit),
];

/// The key bar while the built-in terminal has the keys (D-48).
pub const TERMINAL_KEY_BAR: &[(&str, &str, Action)] = &[("Alt+T", "Hide", Action::Terminal), ("Alt+Z", "Whole window / back", Action::OnePanel)];

/// The key bar of a Change Review: nothing that changes files is offered.
pub const REVIEW_KEY_BAR: &[(&str, &str, Action)] = &[
    ("F2", "Validate", Action::ReviewValidate),
    ("F3", "View", Action::View),
    ("F9", "Commit", Action::ReviewCommit),
    ("Shift+F9", "Discard", Action::ReviewDiscard),
    ("Ctrl+F", "Filter", Action::ReviewFilter),
    ("Ctrl+J", "Journal", Action::ReviewJournal),
    ("Esc", "Close", Action::ReviewClose),
    ("F10", "Quit", Action::Quit),
];

/// Where a frontend's keyboard input comes from during one frame.
pub trait Input {
    /// Consumes one press of `key` held with modifiers that match `mods` logically
    /// ([`Mods::matches_logically`]). Returns whether there was one.
    fn consume(&mut self, mods: Mods, key: Key) -> bool;
    /// Removes and returns the typed text that `accept` takes. Text typed while Ctrl or Alt is
    /// held is never returned.
    fn take_text(&mut self, accept: &mut dyn FnMut(&str) -> bool) -> String;
    /// Removes and returns one key press, whatever it is (asking for a new key).
    fn take_key(&mut self) -> Option<(Mods, Key)>;
    /// Drops all typed text of this frame (a modal dialog owns the keyboard).
    fn discard_text(&mut self);
}

/// One input event of a [`ScriptInput`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum InputEvent {
    Key(Mods, Key),
    Text(String),
}

/// A recorded frame of input: for tests, and for replaying input in any frontend.
#[derive(Clone, Default, Debug)]
pub struct ScriptInput {
    pub events: Vec<InputEvent>,
    /// The modifiers held while the text was typed.
    pub mods: Mods,
}

impl ScriptInput {
    pub fn key(mods: Mods, key: Key) -> ScriptInput {
        ScriptInput { events: vec![InputEvent::Key(mods, key)], mods }
    }

    pub fn text(s: &str) -> ScriptInput {
        ScriptInput { events: vec![InputEvent::Text(s.to_owned())], mods: Mods::NONE }
    }
}

impl Input for ScriptInput {
    fn consume(&mut self, mods: Mods, key: Key) -> bool {
        let hit = self.events.iter().position(|e| matches!(e, InputEvent::Key(m, k) if *k == key && m.matches_logically(mods)));
        hit.map(|i| self.events.remove(i)).is_some()
    }

    fn take_text(&mut self, accept: &mut dyn FnMut(&str) -> bool) -> String {
        let mut s = String::new();
        if self.mods.ctrl || self.mods.alt {
            return s;
        }
        self.events.retain(|e| match e {
            InputEvent::Text(t) if accept(t) => {
                s.push_str(t);
                false
            }
            _ => true,
        });
        s
    }

    fn take_key(&mut self) -> Option<(Mods, Key)> {
        let at = self.events.iter().position(|e| matches!(e, InputEvent::Key(..)))?;
        match self.events.remove(at) {
            InputEvent::Key(m, k) => Some((m, k)),
            InputEvent::Text(_) => None,
        }
    }

    fn discard_text(&mut self) {
        self.events.retain(|e| !matches!(e, InputEvent::Text(_)));
    }
}
