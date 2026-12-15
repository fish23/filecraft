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
    /// Alt+I (MC): the other panel shows the active panel's place, same cursor (D-39).
    MirrorPanel,
    /// Alt+O (MC): the directory under the cursor opens in the other panel (D-39).
    OpenInOther,
    /// Insert: select and move down.
    SelectAdvance,
    /// Space: select without moving.
    SelectToggle,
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
    /// Alt+F1 / Alt+F2: the drive list for the left / right panel (D-44).
    DrivesLeft,
    DrivesRight,
    /// Ctrl+G: mount a Git repository (G.0R step 3).
    GitMount,
    /// Ctrl+O (MC): a shell in the active panel's directory (D-39).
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

/// The panel keymap, most specific first (Alt+F5 before F5, Ctrl+Shift+Tab before Ctrl+Tab).
/// The first binding whose key is pressed with logically matching modifiers wins.
pub const KEYMAP: &[Binding] = &[
    b(N, Key::Up, Action::CursorUp),
    b(N, Key::Down, Action::CursorDown),
    b(N, Key::PageUp, Action::PageUp),
    b(N, Key::PageDown, Action::PageDown),
    b(N, Key::Home, Action::CursorFirst),
    b(N, Key::End, Action::CursorLast),
    b(S, Key::Enter, Action::OpenWith),
    b(N, Key::Enter, Action::Enter),
    b(N, Key::Backspace, Action::Parent),
    b(A, Key::Left, Action::Back),
    b(A, Key::Right, Action::Forward),
    b(N, Key::Tab, Action::OtherPanel),
    b(N, Key::Insert, Action::SelectAdvance),
    b(N, Key::Space, Action::SelectToggle),
    b(C, Key::Char('a'), Action::SelectAll),
    b(N, Key::Plus, Action::SelectMask),
    b(N, Key::Minus, Action::UnselectMask),
    b(N, Key::NumpadMultiply, Action::SelectInvert),
    b(C, Key::Char('t'), Action::TabNew),
    b(C, Key::Char('w'), Action::TabClose),
    b(Mods::CTRL_SHIFT, Key::Tab, Action::TabPrev),
    b(C, Key::Tab, Action::TabNext),
    b(C, Key::Char('u'), Action::SwapPanels),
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
    b(A, Key::F(1), Action::DrivesLeft),
    b(A, Key::F(2), Action::DrivesRight),
    b(C, Key::Char('o'), Action::Shell),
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

/// The first key of `action` in the keymap, as shown in menus (`""` for menu-only actions).
pub fn shortcut(action: Action) -> String {
    KEYMAP.iter().find(|b| b.action == action).map(|b| chord_label(b.mods, b.key)).unwrap_or_default()
}

/// The key reference shown by Help → Keyboard.
pub const KEYS: &[(&str, &str)] = &[
    ("Arrows, PgUp/PgDn, Home/End", "move the cursor"),
    ("Enter / Backspace", "open / go up"),
    ("Alt+Left / Alt+Right", "back / forward"),
    ("Tab", "other panel"),
    ("Insert, Space, right click", "select"),
    ("+  -  Num *", "select / unselect by mask (*, abc.*), invert"),
    ("Ctrl+A", "select all"),
    ("letters", "quick search (Esc ends)"),
    ("Ctrl+T / Ctrl+W / Ctrl+Tab", "new / close / next tab"),
    ("Ctrl+U", "swap panels"),
    ("Alt+I / Alt+O", "other panel: same place / directory under the cursor"),
    ("Ctrl+L", "go to a path (Up/Down: history)"),
    ("Ctrl+F", "filter the panel (Up/Down: type)"),
    ("Ctrl+P / Ctrl+Shift+B / Ctrl+K", "operation: pause / background / cancel"),
    ("Ctrl+R / Ctrl+H", "refresh (Git panel: fetch) / hidden files"),
    ("Ctrl+G", "mount a Git repository read-only"),
    ("Alt+C / Alt+G", "Git: choose a commit / mounts and cache (P download, U unmount, Del remove)"),
    ("Alt+F1 / Alt+F2", "drive C: to Z: for the left / right panel (Ctrl+D, F2: give a bookmark a letter)"),
    ("Ctrl+F1 / F2 / F7 / F8 / F9", "Brief / Full / File List / Custom Columns / Tree"),
    ("Ctrl+Shift+F1 / Ctrl+Q", "Thumbnails / Quick View in the other panel"),
    ("Right / Left (Tree)", "open / fold a directory, Left again goes up"),
    ("Ctrl+F3 … Ctrl+F6", "sort by name, extension, date, size"),
    ("F1", "this key reference"),
    ("F3", "view (in the viewer: F4 hex/text, F2 wrap, Left/Right scroll; pictures in the GUI)"),
    ("F4", "edit with the external editor"),
    ("Shift+Enter", "open with…"),
    ("F5 / F6 / Shift+F6", "copy / move / rename"),
    ("F7", "new directory"),
    ("F8 / Shift+F8", "trash / delete permanently"),
    ("Alt+F5 / Alt+F9", "pack / unpack"),
    ("Ctrl+M", "Multi-Rename"),
    ("Ctrl+O", "shell in this directory (exit returns); in the window: a terminal"),
    ("Ctrl+B", "add a bookmark: this place, or a Git address (Tab switches the field)"),
    ("Ctrl+D", "bookmarks: Enter open, / find by name, D or F3 detail, A add, Del remove"),
    ("1-9, A", "collision dialog: option, apply to all"),
    ("F2 / F9 / Shift+F9", "review: validate / commit / discard (the sandbox ID is typed to confirm)"),
    ("Ctrl+F / Ctrl+J / Esc", "review: All or Changes only / journal / close"),
    ("Shift+F10, Shift+right click", "context menu"),
    ("F10", "quit"),
];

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
            ("Quit", Action::Quit),
        ],
    ),
    ("Edit", &[("Select all", Action::SelectAll), ("Select none", Action::SelectNone), ("Invert selection", Action::SelectInvert)]),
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
        ],
    ),
    (
        "Go",
        &[
            ("Go to…", Action::GoTo),
            ("Back", Action::Back),
            ("Forward", Action::Forward),
            ("Up", Action::Parent),
            ("Home", Action::Home),
            ("Refresh", Action::Refresh),
            ("Other panel", Action::OtherPanel),
            ("Swap panels", Action::SwapPanels),
            ("Same place in the other panel", Action::MirrorPanel),
            ("Open in the other panel", Action::OpenInOther),
        ],
    ),
    // G.0R step 3: Git sits with the bookmarks, which can hold Git addresses (D-39).
    (
        "Bookmarks",
        &[("Bookmarks…", Action::Hotlist), ("Add bookmark…", Action::BookmarkAdd), ("Home", Action::Home), ("Mount Git…", Action::GitMount)],
    ),
    (
        "Tools",
        &[
            ("Swap panels", Action::SwapPanels),
            ("Shell here", Action::Shell),
            ("Multi-Rename…", Action::MultiRename),
            ("Recover interrupted operations", Action::Recover),
            ("Allow writing into ZIP archives…", Action::ZipWrite),
            ("Access policy…", Action::AccessPolicy),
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

    fn discard_text(&mut self) {
        self.events.retain(|e| !matches!(e, InputEvent::Text(_)));
    }
}
