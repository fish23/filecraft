//! Smart Open (FC-OPEN-01–05, D-34 a): what Enter does with a file, and user associations.
//!
//! A program (the executable bit and an ELF header or a `#!` line) runs, after a question while
//! `open.confirm_execute` is on; anything else is a document for the first matching user
//! association, else the system opener. Every launch is an exact argv without a shell. Nothing
//! is ever run from inside an archive; a document there opens as a read-only private copy.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use filecraft_model::{EntryKind, ErrorCode, FcError, Location, RawPath};
use filecraft_platform::Launch;
use serde_json::{Map, Value, json};

use super::{Engine, default_terminal_editor, glob, invalid, is_parent_row};

/// Bytes read to tell a program from a document.
const HEAD: u64 = 4096;

/// Largest archive entry copied out to be opened by another program.
const COPY_LIMIT: u64 = 512 << 20;

/// The five groups of the association editor (D-49) and what belongs to them.
const GROUPS: [(&str, &[&str]); 5] = [
    (
        "open.documents",
        &[
            "pdf", "txt", "md", "markdown", "rst", "rtf", "doc", "docx", "odt", "xls", "xlsx", "ods", "csv", "ppt", "pptx", "odp", "epub", "djvu",
            "ps", "tex", "log",
        ],
    ),
    (
        "open.source",
        &[
            "rs", "c", "h", "cc", "cpp", "cxx", "hh", "hpp", "cs", "java", "kt", "go", "py", "rb", "pl", "php", "js", "mjs", "ts", "tsx", "jsx",
            "lua", "swift", "scala", "hs", "ml", "zig", "asm", "s", "sh", "bash", "zsh", "fish", "sql", "r", "html", "htm", "css", "scss", "xml",
            "json", "toml", "yaml", "yml", "ini", "cfg", "conf", "cmake", "mk", "diff", "patch",
        ],
    ),
    ("open.images", &["png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "svg", "ico", "avif", "heic", "jxl", "xcf", "psd"]),
    ("open.audio", &["mp3", "ogg", "oga", "opus", "flac", "wav", "m4a", "aac", "wma", "aiff", "mid", "midi"]),
    ("open.video", &["mp4", "m4v", "mkv", "webm", "avi", "mov", "mpg", "mpeg", "wmv", "flv", "ogv", "3gp", "m2ts"]),
];

/// The setting of the group a file name belongs to.
fn group_of(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    if matches!(name.as_str(), "makefile" | "dockerfile" | "cmakelists.txt") {
        return Some("open.source");
    }
    let ext = name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty())?.1;
    GROUPS.iter().find(|(_, all)| all.contains(&ext)).map(|(key, _)| *key)
}

/// Programs that draw in a terminal: they need one, wherever they are started from.
fn needs_terminal(argv0: &OsString) -> bool {
    const KNOWN: [&str; 18] = [
        "vi",
        "vim",
        "nvim",
        "nano",
        "pico",
        "micro",
        "hx",
        "helix",
        "kak",
        "joe",
        "ne",
        "mcedit",
        "mcview",
        "less",
        "more",
        "most",
        "w3m",
        "emacs-nox",
    ];
    Path::new(argv0).file_name().and_then(|n| n.to_str()).is_some_and(|n| KNOWN.contains(&n))
}

fn is_program(head: &[u8]) -> bool {
    head.starts_with(b"#!") || fc_sniff::identify(head) == Some(fc_sniff::Kind::Elf)
}

fn denied(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::PolicyDenied, msg)
}

fn launch_error(argv0: &OsString, e: &std::io::Error) -> FcError {
    let what = Path::new(argv0).display();
    let code = if e.kind() == std::io::ErrorKind::NotFound { ErrorCode::NotFound } else { ErrorCode::Io };
    FcError::new(code, format!("cannot start {what}: {e}"))
}

impl Engine {
    /// `location`, else the entry under the cursor (no directories).
    fn file_location(&self, p: &Map<String, Value>) -> Result<(Location, RawPath), FcError> {
        let loc = match p.get("location") {
            Some(v) => Location::from_json(v)?,
            None => {
                let name = self.tab(p)?.cursor.clone().ok_or_else(|| invalid("no entry under the cursor"))?;
                if is_parent_row(&name) {
                    return Err(invalid("`..` is not a file"));
                }
                self.vfs.child(&self.current(p)?, &name)?
            }
        };
        let name = match &loc {
            Location::Local(raw) => RawPath::from_bytes(raw.as_bytes().rsplit(|b| *b == b'/').next().unwrap_or_default().to_vec()),
            Location::Archive { entry, .. } => RawPath::from_bytes(entry.as_bytes().rsplit(|b| *b == b'/').next().unwrap_or_default().to_vec()),
            #[allow(unreachable_patterns)]
            _ => return Err(denied("only local files and archive entries can be opened")),
        };
        if self.vfs.stat(&loc).is_ok_and(|e| e.kind == EntryKind::Dir) {
            return Err(invalid("a directory is entered, not opened"));
        }
        Ok((loc, name))
    }

    /// Replaces `%f` arguments by `file`, or appends it.
    fn with_file(mut argv: Vec<OsString>, file: &Path) -> Vec<OsString> {
        let file = file.as_os_str().to_owned();
        if argv.iter().skip(1).any(|a| a == "%f") {
            for a in argv.iter_mut().skip(1) {
                if a == "%f" {
                    a.clone_from(&file);
                }
            }
        } else {
            argv.push(file);
        }
        argv
    }

    /// Runs `argv` in the terminal frontend (foreground) or in the background.
    fn start(&mut self, argv: Vec<OsString>, cwd: Option<PathBuf>, terminal: bool) -> Result<Value, FcError> {
        let l = Launch { argv, cwd };
        if terminal {
            self.foreground = Some(l);
            return Ok(json!({"opened": "run_here"}));
        }
        filecraft_platform::spawn_detached(&l).map_err(|e| launch_error(&l.argv[0], &e))?;
        Ok(json!({"opened": "launched", "program": Path::new(&l.argv[0]).display().to_string()}))
    }

    /// F4 (FC-VWR-02, D-29, D-34 c, D-42 b): the `editor` setting, else in a terminal `$VISUAL`,
    /// `$EDITOR`, vim, nano, emacs, vi, else the desktop's application for the file. Never in an archive.
    pub(super) fn file_edit(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let terminal = p.get("terminal").and_then(Value::as_bool).unwrap_or(false);
        let (loc, name) = self.file_location(p)?;
        let Location::Local(raw) = &loc else {
            return Err(denied(format!(
                "{} is inside an archive; archives are not edited here, copy it out (F5) and edit the copy",
                name.display_lossy()
            )));
        };
        let path = filecraft_platform::raw_to_path(raw);
        let configured: Vec<OsString> = self
            .settings
            .get("editor")
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_str)
            .map(OsString::from)
            .collect();
        let argv = if !configured.is_empty() {
            configured
        } else if terminal {
            let env = |k: &str| std::env::var(k).ok();
            default_terminal_editor(env("VISUAL").as_deref(), env("EDITOR").as_deref(), &|n| filecraft_platform::find_program(n).is_some())
                .into_iter()
                .map(OsString::from)
                .collect()
        } else {
            self.ctx.opener.clone()
        };
        if argv.is_empty() {
            return Err(denied(if terminal {
                "no terminal editor found (vim, nano, emacs, vi); set one in settings: editor"
            } else {
                "no editor is set up (settings: editor)"
            }));
        }
        let argv = Self::with_file(argv, &path);
        self.start(argv, path.parent().map(Path::to_path_buf), terminal)
    }

    /// Ctrl+O (D-39, MC): a shell in the target panel's directory. A terminal frontend runs
    /// `$SHELL` (else `/bin/sh`) itself; a graphical one starts a terminal there
    /// (`terminal.program`, `$TERMINAL`, or the first known terminal found). Only on a local
    /// directory, never in a Change Review (scope `launch` already keeps out restricted
    /// sessions, sandboxes and automation).
    pub(super) fn shell_open(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let terminal = p.get("terminal").and_then(Value::as_bool).unwrap_or(false);
        if self.review.is_some() {
            return Err(denied("a Change Review runs no programs"));
        }
        let Location::Local(raw) = self.current(p)? else {
            return Err(denied("a shell opens only in a directory on disk, not in an archive or a Git mount"));
        };
        let dir = filecraft_platform::raw_to_path(&raw);
        if terminal {
            let shell = std::env::var_os("SHELL").filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
            return self.start(vec![shell], Some(dir), true);
        }
        let configured: Vec<OsString> = self
            .settings
            .get("terminal.program")
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_str)
            .map(OsString::from)
            .collect();
        let argv = if configured.is_empty() { Self::default_terminal(&dir) } else { configured };
        if argv.is_empty() {
            return Err(FcError::new(ErrorCode::NotFound, "no terminal found (settings: terminal.program, or $TERMINAL)"));
        }
        self.start(argv, Some(dir), false)
    }

    /// Alt+T (D-48): the shell for the frontend's built-in terminal: `terminal.shell`, else
    /// `$SHELL`, else `/bin/sh`, in the target panel's directory; where the panel shows no
    /// directory on disk, in the home directory. Never in a Change Review.
    pub(super) fn terminal_open(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        if self.review.is_some() {
            return Err(denied("a Change Review runs no programs"));
        }
        let cwd = match self.current(p) {
            Ok(Location::Local(raw)) => filecraft_platform::raw_to_path(&raw),
            _ => std::env::var_os("HOME").filter(|h| !h.is_empty()).map_or_else(|| PathBuf::from("/"), PathBuf::from),
        };
        let mut argv: Vec<OsString> =
            self.settings.get("terminal.shell")?.as_array().into_iter().flatten().filter_map(Value::as_str).map(OsString::from).collect();
        if argv.is_empty() {
            argv.push(std::env::var_os("SHELL").filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into()));
        }
        self.terminal = Some(Launch { argv, cwd: Some(cwd) });
        Ok(json!({"opened": "terminal"}))
    }

    /// `$TERMINAL`, else the first known terminal on `PATH`; terminals that keep one process
    /// for all windows are told the directory, the rest start in it.
    fn default_terminal(dir: &Path) -> Vec<OsString> {
        if let Some(t) = std::env::var_os("TERMINAL").filter(|t| !t.is_empty()) {
            return vec![t];
        }
        const KNOWN: [&str; 9] =
            ["x-terminal-emulator", "xfce4-terminal", "gnome-terminal", "konsole", "kitty", "alacritty", "foot", "wezterm", "xterm"];
        let Some((name, path)) = KNOWN.iter().find_map(|n| filecraft_platform::find_program(n).map(|p| (*n, p))) else { return Vec::new() };
        let mut argv = vec![path.into_os_string()];
        match name {
            "xfce4-terminal" | "gnome-terminal" => {
                let mut a = OsString::from("--working-directory=");
                a.push(dir.as_os_str());
                argv.push(a);
            }
            "konsole" => argv.extend([OsString::from("--workdir"), dir.as_os_str().to_owned()]),
            _ => {}
        }
        argv
    }

    /// The program that takes a picture out of a video, when this session may start programs.
    pub fn video_tool(&self) -> Option<PathBuf> {
        if !self.can_launch() {
            return None;
        }
        self.ctx.video_tool.clone().or_else(|| {
            static FOUND: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
            FOUND.get_or_init(|| filecraft_platform::find_program("ffmpeg")).clone()
        })
    }

    /// A task for a worker: one picture (PNG) of a local video, for at most `side` pixels. The
    /// file is untrusted: no network, a few seconds at most, bounded output.
    pub fn video_frame_task(&self, loc: &Location, side: u32) -> Option<impl FnOnce() -> Result<Vec<u8>, FcError> + Send + 'static> {
        let Location::Local(raw) = loc else { return None };
        let tool = self.video_tool()?;
        let mut input = OsString::from("file:");
        input.push(filecraft_platform::raw_to_path(raw));
        Some(move || {
            // A moment after the start (it is often black), else the very first picture.
            for at in ["3", "0"] {
                let scale = format!("scale=w={side}:h={side}:force_original_aspect_ratio=decrease");
                let mut argv: Vec<OsString> = vec![tool.clone().into_os_string()];
                argv.extend(["-nostdin", "-v", "error", "-protocol_whitelist", "file,pipe", "-ss", at, "-i"].map(OsString::from));
                argv.push(input.clone());
                argv.extend(["-an", "-sn", "-dn", "-frames:v", "1", "-vf", &scale, "-f", "image2pipe", "-c:v", "png", "pipe:1"].map(OsString::from));
                let l = Launch { argv, cwd: None };
                let png = filecraft_platform::launch::run_captured(&l, 16 << 20, std::time::Duration::from_secs(5))
                    .map_err(|e| FcError::new(ErrorCode::Io, format!("video: {e}")))?;
                if !png.is_empty() {
                    return Ok(png);
                }
            }
            Err(FcError::new(ErrorCode::Unsupported, "no picture could be taken from this video"))
        })
    }

    /// `argv` in a terminal window: the way the known terminals are told a command.
    fn in_a_terminal(argv: Vec<OsString>, dir: &Path) -> Result<Vec<OsString>, FcError> {
        let mut t = Self::default_terminal(dir);
        let Some(first) = t.first() else {
            return Err(FcError::new(ErrorCode::NotFound, "this program needs a terminal window and none was found ($TERMINAL)"));
        };
        match Path::new(first).file_name().and_then(|n| n.to_str()).unwrap_or_default() {
            "gnome-terminal" => t.push("--".into()),
            "wezterm" => t.extend(["start".into(), "--".into()]),
            "kitty" | "foot" => {}
            "xfce4-terminal" => t.push("-x".into()),
            _ => t.push("-e".into()),
        }
        t.extend(argv);
        Ok(t)
    }

    /// Open With / Always Open With (FC-OPEN-02): the given argv for this file; `always` keeps
    /// it as the association for the file's extension (or exact name).
    pub(super) fn file_open_with(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let terminal = p.get("terminal").and_then(Value::as_bool).unwrap_or(false);
        let argv: Vec<String> = p.get("argv").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
        if argv.is_empty() || argv.iter().any(String::is_empty) {
            return Err(invalid("argv must be a non-empty list of non-empty strings (no shell: each item is one argument)"));
        }
        let (loc, name) = self.file_location(p)?;
        let (head, _) = self.read_task(loc.clone(), HEAD)()?;
        let path = match &loc {
            Location::Archive { .. } if is_program(&head) => {
                return Err(denied(format!(
                    "{} is a program inside an archive; programs are never run from archives, extract it first",
                    name.display_lossy()
                )));
            }
            Location::Archive { .. } => self.private_copy(&loc, &name)?,
            Location::Local(raw) => filecraft_platform::raw_to_path(raw),
            #[allow(unreachable_patterns)]
            _ => return Err(denied("only local files and archive entries can be opened")),
        };
        if p.get("always").and_then(Value::as_bool).unwrap_or(false) {
            let shown = name.display_lossy();
            let mask = match shown.rfind('.') {
                Some(i) if i > 0 && i + 1 < shown.len() => format!("*{}", shown[i..].to_lowercase()),
                _ => shown.clone(),
            };
            let mut q = Map::new();
            q.insert("match".into(), json!(mask));
            q.insert("argv".into(), json!(argv));
            self.association("association.set", &q)?;
        }
        let argv = Self::with_file(argv.into_iter().map(OsString::from).collect(), &path);
        let cwd = path.parent().map(Path::to_path_buf);
        self.start(argv, cwd, terminal)
    }

    pub(super) fn file_open(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let confirmed = p.get("confirmed").and_then(Value::as_bool).unwrap_or(false);
        let terminal = p.get("terminal").and_then(Value::as_bool).unwrap_or(false);
        let loc = match p.get("location") {
            Some(v) => Location::from_json(v)?,
            None => {
                let name = self.tab(p)?.cursor.clone().ok_or_else(|| invalid("no entry under the cursor"))?;
                let entry = self.tab(p)?.entries.iter().find(|e| e.name == name).cloned();
                // Directories, `..` and archives are entered: Enter dispatches (SPEC §11).
                let archive = crate::archive_format(name.as_bytes());
                if is_parent_row(&name) || entry.as_ref().is_some_and(|e| matches!(e.kind, EntryKind::Dir | EntryKind::Symlink) || archive) {
                    self.enter(p)?;
                    return Ok(json!({"opened": "navigate"}));
                }
                self.vfs.child(&self.current(p)?, &name)?
            }
        };
        let name = match &loc {
            Location::Local(raw) => RawPath::from_bytes(raw.as_bytes().rsplit(|b| *b == b'/').next().unwrap_or_default().to_vec()),
            Location::Archive { entry, .. } => RawPath::from_bytes(entry.as_bytes().rsplit(|b| *b == b'/').next().unwrap_or_default().to_vec()),
            #[allow(unreachable_patterns)]
            _ => return Err(denied("only local files and archive entries can be opened")),
        };
        let (head, _) = self.read_task(loc.clone(), HEAD)()?;
        match &loc {
            Location::Archive { .. } => {
                // FC-OPEN-04: never run from an archive, whatever the entry says about itself.
                if is_program(&head) {
                    return Err(denied(format!(
                        "{} is a program inside an archive; programs are never run from archives, extract it first",
                        name.display_lossy()
                    )));
                }
                let copy = self.private_copy(&loc, &name)?;
                self.launch_document(&copy, &name, &head, terminal)
            }
            Location::Local(raw) => {
                let entry = self.vfs.stat(&loc)?;
                if entry.kind == EntryKind::Dir {
                    return Err(invalid("a directory is entered, not opened"));
                }
                let path = filecraft_platform::raw_to_path(raw);
                let executable = entry.mode.known().is_some_and(|m| m & 0o111 != 0);
                if executable && is_program(&head) {
                    let ask = self.settings.get("open.confirm_execute").ok().and_then(|v| v.as_bool()).unwrap_or(true);
                    if ask && !confirmed {
                        return Ok(json!({"confirm": {"kind": "execute", "name": name.display_lossy(), "path": path.display().to_string()}}));
                    }
                    let l = Launch { argv: vec![path.clone().into_os_string()], cwd: path.parent().map(Path::to_path_buf) };
                    if terminal {
                        self.foreground = Some(l);
                        return Ok(json!({"opened": "run_here"}));
                    }
                    filecraft_platform::spawn_detached(&l).map_err(|e| launch_error(&l.argv[0], &e))?;
                    return Ok(json!({"opened": "executed"}));
                }
                self.launch_document(&path, &name, &head, terminal)
            }
            #[allow(unreachable_patterns)]
            _ => Err(denied("only local files and archive entries can be opened")),
        }
    }

    /// `file.execute`: runs the program at the location with `args`, exactly as given and without
    /// a shell. Enter (`file.open`) decides what a file is; this one only runs programs.
    pub(super) fn file_execute(&mut self, p: &Map<String, Value>) -> Result<Value, FcError> {
        let (loc, name) = self.file_location(p)?;
        let Location::Local(raw) = &loc else {
            return Err(denied("programs are never run from archives, extract it first"));
        };
        let args: Vec<&str> = p.get("args").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
        if args.len() != p.get("args").and_then(Value::as_array).map_or(0, Vec::len) {
            return Err(invalid("args must be a list of strings (no shell: each item is one argument)"));
        }
        let (head, _) = self.read_task(loc.clone(), HEAD)()?;
        if !self.vfs.stat(&loc)?.mode.known().is_some_and(|m| m & 0o111 != 0) || !is_program(&head) {
            return Err(invalid(format!("{} is not a program (the executable bit and an ELF or #! start)", name.display_lossy())));
        }
        let path = filecraft_platform::raw_to_path(raw);
        let ask = self.settings.get("open.confirm_execute").ok().and_then(|v| v.as_bool()).unwrap_or(true);
        if ask && p.get("confirmed").and_then(Value::as_bool) != Some(true) {
            return Ok(json!({"confirm": {"kind": "execute", "name": name.display_lossy(), "path": path.display().to_string()}}));
        }
        let cwd = path.parent().map(Path::to_path_buf);
        let argv = std::iter::once(path.into_os_string()).chain(args.into_iter().map(OsString::from)).collect();
        self.start(argv, cwd, p.get("terminal").and_then(Value::as_bool).unwrap_or(false))
    }

    /// The first user association whose mask (name) or media type (header) matches, else the
    /// program of the file's group (D-49), else the system opener; `%f` arguments become the path, without one the path is appended.
    fn launch_document(&mut self, path: &Path, name: &RawPath, head: &[u8], terminal: bool) -> Result<Value, FcError> {
        let lower: Vec<char> = name.display_lossy().to_lowercase().chars().collect();
        let mime = fc_sniff::identify(head).map(|k| k.mime_type());
        let rules = self.settings.get("associations").ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let rule = rules.iter().find(|r| {
            let m = r["match"].as_str().unwrap_or("").trim().to_lowercase();
            if m.contains('/') { Some(m.as_str()) == mime } else { glob(&m.chars().collect::<Vec<char>>(), &lower) }
        });
        let words = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).map(OsString::from).collect::<Vec<_>>();
        let mut argv = match rule {
            Some(r) => words(&r["argv"]),
            None => group_of(&name.display_lossy()).and_then(|key| self.settings.get(key).ok()).map(|v| words(&v)).unwrap_or_default(),
        };
        let chosen = !argv.is_empty();
        if !chosen {
            argv.clone_from(&self.ctx.opener);
        }
        if argv.is_empty() {
            return Err(denied("no program is set up to open documents"));
        }
        argv = Self::with_file(argv, path);
        let cwd = path.parent().map(Path::to_path_buf);
        if chosen && needs_terminal(&argv[0]) {
            if terminal {
                return self.start(argv, cwd, true);
            }
            argv = Self::in_a_terminal(argv, cwd.as_deref().unwrap_or(Path::new("/")))?;
        }
        let l = Launch { argv, cwd };
        filecraft_platform::spawn_detached(&l).map_err(|e| launch_error(&l.argv[0], &e))?;
        Ok(json!({"opened": "launched", "program": Path::new(&l.argv[0]).display().to_string()}))
    }

    /// FC-OPEN-04: one archive entry copied to a fresh private directory in the cache, read-only
    /// (nothing is written back into the archive).
    fn private_copy(&self, loc: &Location, name: &RawPath) -> Result<PathBuf, FcError> {
        let spool = self.ctx.spool_dir.clone().ok_or_else(|| denied("no private cache directory for opening archive entries"))?;
        let (bytes, truncated) = self.read_task(loc.clone(), COPY_LIMIT)()?;
        if truncated {
            return Err(FcError::new(
                ErrorCode::LimitExceeded,
                format!("{} is larger than {} MiB; extract it first", name.display_lossy(), COPY_LIMIT >> 20),
            ));
        }
        let io = |e: std::io::Error| FcError::new(ErrorCode::Io, format!("private copy: {e}"));
        let base = spool.join("open");
        // fs-audit: allow (private copy of one archive entry in the cache, FC-OPEN-04)
        std::fs::create_dir_all(&base).map_err(io)?;
        let dir = tempdir_in(&base).map_err(io)?;
        let safe = name.as_bytes().iter().copied().filter(|b| *b != b'/' && *b != 0).collect::<Vec<u8>>();
        let file = dir.join(std::ffi::OsString::from_vec(if safe.is_empty() { b"file".to_vec() } else { safe }));
        // fs-audit: allow (private copy of one archive entry in the cache, FC-OPEN-04)
        std::fs::write(&file, &bytes).map_err(io)?;
        // fs-audit: allow (private copy of one archive entry in the cache, FC-OPEN-04)
        std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o444)).map_err(io)?;
        Ok(file)
    }

    pub(super) fn association(&mut self, id: &str, p: &Map<String, Value>) -> Result<Value, FcError> {
        let mut rules = self.settings.get("associations")?.as_array().cloned().unwrap_or_default();
        let key = |p: &Map<String, Value>| {
            p.get("match").and_then(Value::as_str).map(|m| m.trim().to_owned()).filter(|m| !m.is_empty()).ok_or_else(|| invalid("match required"))
        };
        match id {
            "association.list" => return Ok(json!({"associations": rules})),
            "association.set" => {
                let m = key(p)?;
                let rule = json!({"match": m, "argv": p.get("argv").cloned().unwrap_or(Value::Null)});
                if !crate::settings::valid_associations(&json!([rule.clone()])) {
                    return Err(invalid("argv must be a non-empty list of non-empty strings (no shell: each item is one argument)"));
                }
                match rules.iter_mut().find(|r| r["match"] == m.as_str()) {
                    Some(r) => *r = rule,
                    None => rules.push(rule),
                }
            }
            "association.remove" => {
                let m = key(p)?;
                rules.retain(|r| r["match"] != m.as_str());
            }
            _ => rules.clear(),
        }
        self.settings.set("associations", Value::Array(rules))?;
        Ok(json!({}))
    }
}

/// A new directory with a unique name under `base`, private to the user.
fn tempdir_in(base: &Path) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    for n in 0..1000u32 {
        let dir = base.join(format!("{}-{nanos}-{n}", std::process::id()));
        // fs-audit: allow (private copy of one archive entry in the cache, FC-OPEN-04)
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            // fs-audit: allow (private copy of one archive entry in the cache, FC-OPEN-04)
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free private directory name"))
}
