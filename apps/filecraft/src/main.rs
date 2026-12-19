//! FileCraft desktop binary (D-13 launcher rules).
//!
//! `filecraft [--gui | --tui] [--hw | --soft] [--safe-mode] [ACCESS] [LEFT_DIR [RIGHT_DIR]]`
//! The GUI: GL with automatic CPU fallback; `--hw` insists on GL, `--soft` and `--safe-mode`
//! never touch GL. `--tui` is the terminal interface (FC.06b, D-28); without `--gui`/`--tui` the
//! TUI starts when stdin and stdout are terminals (setting `terminal.always_tui`, on by default,
//! D-39; off: only without a graphical session); a file manager or menu start opens the GUI.
//!
//! `--sandbox DIR` / `--sandbox-open ID` (§5a.8) open a sandbox session: both panels show only
//! the sandbox, changes go to its overlay, nothing is launched (FC-SB-04).
//!
//! ACCESS (ADDON Access Policy, D-31) is checked first, before the journal, settings, session,
//! workers or any window: a bad configuration ends with exit code 2 and nothing touched.

use std::path::PathBuf;
use std::process::ExitCode;

use filecraft_engine::access::{AccessPolicy, LaunchKind, VirtualPath};
use filecraft_engine::launch::{self, SandboxArg, cache_dir, config_dir, parse_size, state_dir};
use filecraft_engine::{Context, Engine};
use filecraft_ui_egui::{App, HostOptions, ModePref, Renderer};

const USAGE: &str = "usage: filecraft [--gui | --tui] [--hw | --soft] [--safe-mode] [LEFT_DIR [RIGHT_DIR]]
  --gui        graphical interface: OpenGL, CPU renderer if GL fails
  --tui        terminal interface
               neither: the terminal interface in a terminal (setting terminal.always_tui,
               on by default; off: only without a graphical session), else the GUI
  --hw         OpenGL only; fail instead of falling back
  --soft       CPU renderer only
  --safe-mode  CPU renderer, no GPU code at all
  --appearance=system|dark|light   colour mode (default: follow the system)
  --theme=ID   show a theme for this run: filecraft, classic-commander, high-contrast, a Craft
               theme (pro, adwaita, nord, tokyo-night, …) or one of yours
  --version    print the version

restricted session (ADDON Access Policy):
  --root DIR                 the session sees DIR as its virtual `/`
  --read-root PATH...        only these subtrees are readable (relative to --root)
  --write-root PATH...       only these subtrees are writable (and readable)
  --restrictive-root[=BOOL]  every listed root must already exist
  `*` = the whole root, \"\" = nothing. End a list with `--` before LEFT_DIR/RIGHT_DIR.
  With --root, LEFT_DIR and RIGHT_DIR are paths inside the root.

sandbox session (SandboxFS, changes stay in the sandbox; nothing is launched):
  --sandbox DIR [--quota SIZE] [--label TEXT]   new sandbox over DIR (quota default 2GiB)
  --sandbox-open ID                             continue the sandbox ID
  --review ID                                   Change Review: the original and the sandbox ID side
                                                by side; F2 validate, F9 commit, Shift+F9 discard
  Sandboxes live in $XDG_STATE_HOME/filecraft/sandboxes.";

/// Which interface the user asked for (D-28): `--gui`, `--tui`, or neither (decided at start).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ui {
    Gui,
    Tui,
}

#[derive(Debug, PartialEq)]
struct Args {
    /// `--hw` or `--soft` was given: the setting does not count.
    renderer_given: bool,
    ui: Option<Ui>,
    opts: HostOptions,
    dirs: Vec<PathBuf>,
    mode: ModePref,
    theme: Option<String>,
    sandbox: Option<SandboxArg>,
    /// `--review ID`: Change Review of a sandbox (FC-SBCR-01).
    review: Option<String>,
}

fn parse(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Args, String> {
    let mut args = args;
    let mut opts = HostOptions::default();
    let mut dirs = Vec::new();
    let mut renderer_flag: Option<&str> = None;
    let mut only_paths = false;
    let mut mode = ModePref::System;
    let mut theme = None;
    let mut ui = None;
    let mut gui_only: Option<String> = None;
    let (mut sandbox_dir, mut sandbox_open, mut quota, mut label): (Option<PathBuf>, Option<String>, Option<u64>, Option<String>) =
        (None, None, None, None);
    let mut review: Option<String> = None;
    while let Some(a) = args.next() {
        let s = a.to_str().unwrap_or("").to_owned();
        if only_paths || !s.starts_with("--") {
            dirs.push(PathBuf::from(a));
            continue;
        }
        // `--flag VALUE` or `--flag=VALUE` for the sandbox options (§5a.8).
        let (flag, inline) = match s.split_once('=') {
            Some((f, v)) => (f.to_owned(), Some(std::ffi::OsString::from(v))),
            None => (s.clone(), None),
        };
        if matches!(flag.as_str(), "--sandbox" | "--sandbox-open" | "--quota" | "--label" | "--review") {
            let v = match inline {
                Some(v) => v,
                None => args.next().filter(|v| !v.to_str().is_some_and(|t| t.starts_with("--"))).ok_or_else(|| format!("{flag} needs a value"))?,
            };
            let text = || v.to_str().map(str::to_owned).ok_or_else(|| format!("{flag}: not valid UTF-8"));
            match flag.as_str() {
                "--sandbox" => sandbox_dir = Some(PathBuf::from(&v)),
                "--sandbox-open" => sandbox_open = Some(text()?),
                "--quota" => quota = Some(parse_size(&text()?).ok_or_else(|| format!("--quota: not a size: {}", v.to_string_lossy()))?),
                "--label" => label = Some(text()?),
                _ => {
                    let id = text()?;
                    filecraft_model::SandboxId::parse(&id).ok_or_else(|| format!("--review: not a sandbox ID: {id}"))?;
                    review = Some(id);
                }
            }
            continue;
        }
        match s.as_str() {
            "--" => only_paths = true,
            "--gui" | "--tui" => {
                let want = if s == "--gui" { Ui::Gui } else { Ui::Tui };
                if ui.is_some_and(|u| u != want) {
                    return Err("--gui and --tui exclude each other".into());
                }
                ui = Some(want);
            }
            "--hw" | "--soft" => {
                gui_only = Some(s.to_owned());
                if renderer_flag.is_some_and(|f| f != s) {
                    return Err("--hw and --soft exclude each other".into());
                }
                renderer_flag = Some(if s == "--hw" { "--hw" } else { "--soft" });
                opts.renderer = if s == "--hw" { Renderer::Hw } else { Renderer::Soft };
            }
            "--safe-mode" => {
                gui_only = Some(s.to_owned());
                opts.safe_mode = true;
            }
            "--exit-after-frames" => return Err("--exit-after-frames needs =N".into()),
            s if s.starts_with("--exit-after-frames=") => {
                gui_only = Some("--exit-after-frames".to_owned());
                opts.exit_after_frames = Some(s["--exit-after-frames=".len()..].parse().map_err(|_| "bad frame count")?);
            }
            s if s.starts_with("--appearance=") => {
                mode = match &s["--appearance=".len()..] {
                    "system" => ModePref::System,
                    "dark" => ModePref::Dark,
                    "light" => ModePref::Light,
                    other => return Err(format!("unknown appearance {other} (system, dark, light)")),
                };
            }
            s if s.starts_with("--theme=") => theme = Some(s["--theme=".len()..].to_owned()),
            "--version" => return Err(format!("filecraft {}", env!("CARGO_PKG_VERSION"))),
            "--help" | "-h" => return Err(USAGE.into()),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    if let (Some(Ui::Tui), Some(flag)) = (ui, &gui_only) {
        return Err(format!("{flag} is a GUI renderer option; --tui draws in the terminal"));
    }
    if opts.safe_mode && opts.renderer == Renderer::Hw {
        return Err("--safe-mode never uses the GPU; drop --hw".into());
    }
    if dirs.len() > 2 {
        return Err("at most two directories (left, right)".into());
    }
    let review_with_options = review.is_some() && (quota.is_some() || label.is_some());
    if review_with_options {
        return Err("--quota and --label need --sandbox DIR".into());
    }
    let sandbox = match (sandbox_dir, sandbox_open) {
        (Some(_), Some(_)) => return Err("--sandbox and --sandbox-open exclude each other".into()),
        (Some(base), None) => Some(SandboxArg::Create { base, quota: quota.unwrap_or(filecraft_sandbox::DEFAULT_QUOTA), label }),
        (None, Some(id)) => {
            if quota.is_some() || label.is_some() {
                return Err("--quota and --label belong to a new sandbox (--sandbox DIR)".into());
            }
            Some(SandboxArg::Open { id: filecraft_model::SandboxId::parse(&id).ok_or_else(|| format!("--sandbox-open: not a sandbox ID: {id}"))? })
        }
        (None, None) if review.is_none() && (quota.is_some() || label.is_some()) => return Err("--quota and --label need --sandbox DIR".into()),
        (None, None) => None,
    };
    if review.is_some() && (sandbox.is_some() || !dirs.is_empty()) {
        return Err("--review shows one sandbox against its original; no --sandbox, --sandbox-open or LEFT_DIR/RIGHT_DIR".into());
    }
    if sandbox.is_some() && !dirs.is_empty() {
        return Err("a sandbox session starts both panels at the sandbox root; no LEFT_DIR/RIGHT_DIR".into());
    }
    Ok(Args { ui, renderer_given: renderer_flag.is_some(), opts, dirs, mode, theme, sandbox, review })
}

/// Start directories of the two panels (decision 6). `Ok(None)`: no directories were given and
/// there is no root — the launcher restores the session or opens the start directory. With a
/// root, LEFT/RIGHT are virtual paths inside it (relative or `/`-based, never `..`); without
/// them both panels start at the root. The session is never restored then (decision 5).
fn start_dirs(policy: Option<&AccessPolicy>, dirs: &[PathBuf], cwd: &std::path::Path) -> Result<Option<(PathBuf, PathBuf)>, String> {
    use std::os::unix::ffi::OsStrExt;
    let Some(policy) = policy else {
        if dirs.is_empty() {
            return Ok(None);
        }
        let abs = |p: &PathBuf| if p.is_absolute() { p.clone() } else { cwd.join(p) };
        let left = abs(&dirs[0]);
        let right = dirs.get(1).map(abs).unwrap_or_else(|| left.clone());
        return Ok(Some((left, right)));
    };
    let inside = |p: &PathBuf| -> Result<PathBuf, String> {
        let v = VirtualPath::parse(p.as_os_str().as_bytes()).map_err(|e| format!("invalid_params: {}: {}", p.display(), e.message))?;
        let mut host = policy.root_host();
        for c in v.components() {
            host.push(std::ffi::OsStr::from_bytes(c));
        }
        Ok(host)
    };
    let left = dirs.first().map(inside).transpose()?.unwrap_or_else(|| policy.root_host());
    let right = dirs.get(1).map(inside).transpose()?.unwrap_or_else(|| left.clone());
    Ok(Some((left, right)))
}

/// D-28: the TUI when asked for, or without a flag when stdin and stdout are terminals and there
/// is no graphical session (`always_tui`: the setting "in a terminal always TUI", default on, D-39).
fn wants_tui(flag: Option<Ui>, stdin_tty: bool, stdout_tty: bool, graphical: bool, always_tui: bool) -> bool {
    match flag {
        Some(ui) => ui == Ui::Tui,
        None => stdin_tty && stdout_tty && (!graphical || always_tui),
    }
}

/// Why the GUI cannot start here: the choice fell on the GUI (a flag or no terminal) but no
/// graphical session is reachable. `None` = go ahead (D-39).
fn gui_unavailable(graphical: bool) -> Option<String> {
    (!graphical).then(|| "no graphical session (neither DISPLAY nor WAYLAND_DISPLAY is set); in a terminal run filecraft --tui".to_owned())
}

/// Whether a graphical session is reachable (X11 or Wayland).
fn graphical_session() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()))
}

/// Recovery, then the saved session or the start directories: the same for GUI and TUI. A
/// sandbox session opens both panels at the sandbox root, without recovery or session.
fn prepare(fe: &mut filecraft_frontend::Frontend, restricted: bool, safe: bool, start: Option<(PathBuf, PathBuf)>, cwd: &std::path::Path) {
    // The built-in terminal's shell starts through this program (D-48).
    fe.terminal_helper = Some("/proc/self/exe".into());
    // FC-UX-07: safe mode decodes no pictures; the internal viewer stays.
    fe.previews = !safe;
    fe.safe_mode = safe;
    prepare_session(fe, restricted, safe, start, cwd);
}

/// `--review ID`: the panels open on the sandbox and its original; Esc leaves the program.
/// Without a session restore or recovery: a review only looks (FC-SBCR-01).
fn start_review(fe: &mut filecraft_frontend::Frontend, id: &str, cwd: &std::path::Path) -> Result<(), String> {
    fe.open(cwd, cwd);
    fe.open_review(id);
    // Nothing is drawn yet: a sandbox that cannot be reviewed ends the program here.
    while fe.review_opening() {
        fe.pump();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    if fe.review().is_none() && fe.review_waiting().is_none() {
        return Err(fe.status.take().unwrap_or_else(|| "review could not be opened".into()));
    }
    fe.review_exit = true;
    Ok(())
}

fn prepare_session(fe: &mut filecraft_frontend::Frontend, restricted: bool, safe: bool, start: Option<(PathBuf, PathBuf)>, cwd: &std::path::Path) {
    if let Some(root) = fe.engine().sandbox_root() {
        fe.open_locations(&root, &root);
        return;
    }
    // Finish or roll back what an earlier crash left behind (FC-FS-05) before anything else.
    // Not in a restricted session: those jobs may lie outside its root (ADDON §4).
    let recovered = if restricted { Ok(serde_json::json!({})) } else { fe.cmd("operation.recover", serde_json::json!({})) };
    match recovered {
        Ok(r) if r["reports"].as_array().is_some_and(|a| !a.is_empty()) => {
            fe.status = Some(format!("recovered {} interrupted operation(s) from the journal", r["reports"].as_array().map_or(0, Vec::len)));
        }
        Ok(_) => {}
        Err(e) => fe.status = Some(format!("recovery: {}", e.message)),
    }
    let restore = !safe && start.is_none() && fe.engine().setting("session.restore").and_then(|v| v.as_bool()).unwrap_or(true);
    let restored = restore && fe.cmd("session.restore", serde_json::json!({})).ok().and_then(|r| r["restored_tabs"].as_u64()).unwrap_or(0) > 0;
    if !restored {
        let (left, right) = start.unwrap_or_else(|| (cwd.to_path_buf(), cwd.to_path_buf()));
        fe.open(&left, &right);
    }
}

/// Access flags first (ADDON §1): exit 2 on any error, before anything else starts.
fn access_gate(argv: Vec<std::ffi::OsString>, cwd: &std::path::Path) -> Result<(Option<AccessPolicy>, Vec<std::ffi::OsString>), String> {
    launch::access_gate(argv, cwd, LaunchKind::Local).map_err(|e| format!("{}: {}", e.code.as_str(), e.message))
}

/// Opens the sandbox of a sandbox session before anything else starts (§5a.8).
fn open_sandbox(arg: &SandboxArg, cwd: &std::path::Path, policy: Option<&AccessPolicy>) -> Result<std::sync::Arc<filecraft_sandbox::Shared>, String> {
    let opened = launch::open_sandbox(arg, cwd, policy).map_err(|e| format!("{}: {}", e.code.as_str(), e.message))?;
    if let (true, SandboxArg::Create { base, .. }) = (opened.created, arg) {
        eprintln!("filecraft: sandbox {} over {} (continue with --sandbox-open {0})", opened.shared.id().as_hex(), base.display());
    }
    Ok(opened.shared)
}

fn main() -> ExitCode {
    // The built-in terminal's helper (D-48): this process becomes the shell. Before everything
    // else, the arguments are the shell's.
    let argv: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if argv.first().is_some_and(|a| a == filecraft_terminal::CHILD_FLAG) {
        let program = argv.get(1).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        eprintln!("filecraft: cannot start {program}: {}", filecraft_terminal::child_main(&argv[1..]));
        return ExitCode::from(127);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let (policy, rest) = match access_gate(std::env::args_os().skip(1).collect(), &cwd) {
        Ok(r) => r,
        Err(msg) => {
            eprintln!("filecraft: {msg}");
            return ExitCode::from(2);
        }
    };
    let args = match parse(rest.into_iter()) {
        Ok(a) => a,
        Err(msg) => {
            let ok = msg.starts_with("filecraft ") || msg.starts_with("usage:");
            if ok {
                println!("{msg}");
                return ExitCode::SUCCESS;
            }
            eprintln!("filecraft: {msg}");
            return ExitCode::from(2);
        }
    };
    let start = match start_dirs(policy.as_ref(), &args.dirs, &cwd) {
        Ok(s) => s,
        Err(msg) => {
            eprintln!("filecraft: {msg}");
            return ExitCode::from(2);
        }
    };
    if let Some(policy) = &policy {
        for w in policy.warnings() {
            eprintln!("filecraft: warning: {w}");
        }
    }
    let restricted = policy.is_some();
    let sandbox = match &args.sandbox {
        None => None,
        Some(arg) => match open_sandbox(arg, &cwd, policy.as_ref()) {
            Ok(sb) => Some(sb),
            Err(msg) => {
                eprintln!("filecraft: {msg}");
                return ExitCode::from(2);
            }
        },
    };
    let mut ctx = Context::desktop();
    if sandbox.is_none()
        && let Some(dir) = filecraft_sandbox::Store::default_dir()
    {
        // The owner's sandbox commands (diff, validate, commit, discard; review in FC.10). A
        // sandbox session never gets the store: it is the writer, not the owner.
        ctx = ctx.with_sandbox_store(dir);
    }
    // Git mounts (SPEC §17.4) for the owner's sessions; the engine refuses them in sandbox and
    // restricted sessions.
    if let Some(git) = filecraft_engine::GitSetup::from_environment() {
        ctx = ctx.with_git(git);
    }
    if let Some(sb) = sandbox {
        // FC-SB-04: no launch capability; FC-SB-09: only the sandbox is reachable. A root stays
        // attached (indicator, and the commit's write scope later): AT-FC-AP-05B.
        ctx = ctx.with_sandbox(sb);
        if let Some(policy) = policy {
            ctx = ctx.with_access(std::sync::Arc::new(policy));
        }
    } else if let Some(policy) = policy {
        ctx = ctx.with_access(std::sync::Arc::new(policy));
    } else {
        // Smart Open (FC-OPEN-02): documents without a user association go to the desktop's
        // opener. A restricted session gets no launch capability (the engine refuses it anyway),
        // nor does safe mode (FC-UX-07): only the internal viewer, no terminal.
        if !args.opts.safe_mode {
            ctx = ctx.with_launch(vec!["xdg-open".into()]);
        }
    }
    if let Some(dir) = cache_dir().and_then(launch::private_dir) {
        ctx = ctx.with_spool_dir(dir);
    }
    if let Some(dir) = state_dir().map(|d| d.join("journal")).and_then(launch::private_dir) {
        ctx = ctx.with_journal_dir(dir);
    }
    // Safe mode (FC-UX-07): user settings and the saved session are neither read nor written.
    let safe = args.opts.safe_mode;
    if !safe {
        if let Some(dir) = config_dir() {
            ctx = ctx.with_config_dir(dir);
        }
        if let Some(dir) = state_dir() {
            ctx = ctx.with_state_dir(dir);
        }
    }
    let log = launch::log();
    if let Some(log) = &log {
        ctx = ctx.with_log(log.clone());
    }
    let engine = Engine::new(ctx);
    engine.log(
        filecraft_engine::LogLevel::Info,
        format_args!("filecraft {} starts{}", env!("CARGO_PKG_VERSION"), if safe { ", safe mode" } else { "" }),
    );
    if safe {
        for what in config_dir().map(|d| filecraft_engine::settings::Settings::diagnose(&d)).unwrap_or_default() {
            engine.log(filecraft_engine::LogLevel::Warn, &what);
            eprintln!("filecraft: {what}");
        }
    }
    let always_tui = engine.setting("terminal.always_tui").and_then(|v| v.as_bool()).unwrap_or(true);
    {
        use std::io::IsTerminal;
        if wants_tui(args.ui, std::io::stdin().is_terminal(), std::io::stdout().is_terminal(), graphical_session(), always_tui) {
            let mut tui = filecraft_tui::Tui::new(engine);
            if let Some(id) = &args.review {
                if let Err(e) = start_review(&mut tui, id, &cwd) {
                    eprintln!("filecraft: {e}");
                    return ExitCode::from(2);
                }
            } else {
                prepare(&mut tui, restricted, safe, start, &cwd);
            }
            return match filecraft_tui::run(tui) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("filecraft: terminal: {e}");
                    ExitCode::FAILURE
                }
            };
        }
    }
    if let Some(why) = gui_unavailable(graphical_session()) {
        // Exit 1 like any failed start; 2 stays for a bad configuration (startup gate).
        eprintln!("filecraft: {why}");
        return ExitCode::FAILURE;
    }
    let mut opts = args.opts;
    if !args.renderer_given && !safe {
        // FC-UX-06: the setting, unless the command line says otherwise.
        opts.renderer = match engine.setting("renderer").as_ref().and_then(|v| v.as_str()) {
            Some("hw") => Renderer::Hw,
            Some("soft") => Renderer::Soft,
            _ => Renderer::Auto,
        };
    }
    let mut app = App::new(engine);
    app.load_look_settings();
    if args.mode != filecraft_ui_egui::ModePref::System {
        app.set_mode(args.mode);
    }
    if let Some(id) = &args.theme {
        // Craft themes are `craft.<name>`; the short name is accepted too.
        let themes = app.frontend().engine().themes();
        match themes.iter().find(|t| &t.id == id || t.id.strip_prefix("craft.") == Some(id.as_str())) {
            Some(t) => app.set_theme(&t.id),
            None => {
                let ids: Vec<&str> = themes.iter().map(|t| t.id.strip_prefix("craft.").unwrap_or(&t.id)).collect();
                eprintln!("filecraft: unknown theme {id} (one of: {})", ids.join(", "));
                return ExitCode::from(2);
            }
        }
    }
    if let Some(id) = &args.review {
        if let Err(e) = start_review(&mut app, id, &cwd) {
            eprintln!("filecraft: {e}");
            return ExitCode::from(2);
        }
    } else {
        prepare(&mut app, restricted, safe, start, &cwd);
    }
    match filecraft_ui_egui::run(app, opts) {
        Ok(report) => {
            if std::env::var_os("FILECRAFT_REPORT").is_some() {
                eprintln!(
                    "filecraft: renderer={} frames={} fallback={}",
                    report.renderer.unwrap_or("none"),
                    report.frames,
                    report.fallback_reason.as_deref().unwrap_or("-")
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("filecraft: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Result<Args, String> {
        parse(a.iter().map(std::ffi::OsString::from))
    }

    #[test]
    fn launcher_flags_follow_d13() {
        assert_eq!(p(&[]).unwrap().opts.renderer, Renderer::Auto);
        assert_eq!(p(&["--gui"]).unwrap().opts.renderer, Renderer::Auto);
        assert_eq!(p(&["--hw"]).unwrap().opts.renderer, Renderer::Hw);
        assert_eq!(p(&["--soft"]).unwrap().opts.renderer, Renderer::Soft);
        let safe = p(&["--safe-mode"]).unwrap().opts;
        assert!(safe.safe_mode && safe.renderer == Renderer::Auto, "safe mode is a separate switch; the host never tries GL with it");
        assert!(p(&["--hw", "--soft"]).is_err());
        assert!(p(&["--safe-mode", "--hw"]).unwrap_err().contains("never uses the GPU"));
        assert_eq!(p(&["--tui"]).map(|a| a.ui), Ok(Some(Ui::Tui)), "D-28: --tui starts the terminal interface");
        assert_eq!(p(&["--gui"]).unwrap().ui, Some(Ui::Gui));
        assert_eq!(p(&[]).unwrap().ui, None);
        assert!(p(&["--tui", "--gui"]).is_err(), "one interface");
        assert!(p(&["--tui", "--soft"]).unwrap_err().contains("--tui"), "renderer options belong to the GUI");
        assert!(p(&["--bogus"]).unwrap_err().starts_with("unknown option"));
        assert_eq!(p(&["a", "--", "--soft"]).unwrap().dirs, vec![PathBuf::from("a"), PathBuf::from("--soft")]);
        assert!(p(&["a", "b", "c"]).is_err());
        assert_eq!(p(&["--exit-after-frames=3"]).unwrap().opts.exit_after_frames, Some(3));
        assert_eq!(p(&["--appearance=light"]).unwrap().mode, ModePref::Light);
        assert_eq!(p(&[]).unwrap().mode, ModePref::System);
        assert!(p(&["--appearance=blue"]).is_err());
        assert_eq!(p(&["--theme=nord"]).unwrap().theme.as_deref(), Some("nord"));
    }

    /// FC-UX-07: in safe mode no picture is decoded, in either interface.
    #[test]
    fn safe_mode_turns_pictures_off() {
        let t = filecraft_testkit::TempDir::new("launcher-safe");
        let a = t.dir("a");
        for (safe, want) in [(true, false), (false, true)] {
            let ctx = Context::desktop().synchronous();
            let mut fe = filecraft_frontend::Frontend::new(Engine::new(ctx));
            prepare(&mut fe, false, safe, Some((a.clone(), a.clone())), t.path());
            assert_eq!(fe.previews, want, "safe = {safe}");
        }
    }

    fn gate(a: &[&str], cwd: &std::path::Path) -> Result<(Option<AccessPolicy>, Vec<std::ffi::OsString>), String> {
        access_gate(a.iter().map(std::ffi::OsString::from).collect(), cwd)
    }

    #[test]
    fn access_flags_are_checked_before_the_launcher_options() {
        let cwd = std::env::temp_dir();
        let e = gate(&["--soft", "--read-root", "./x"], &cwd).unwrap_err();
        assert!(e.starts_with("invalid_params") && e.contains("--root"), "{e}");
        let e = gate(&["--restrictive-root=false"], &cwd).unwrap_err();
        assert!(e.starts_with("invalid_params"), "false still needs a root: {e}");
        let (pol, rest) = gate(&["--soft", "a"], &cwd).unwrap();
        assert!(pol.is_none());
        assert_eq!(p(&rest.iter().map(|s| s.to_str().unwrap()).collect::<Vec<_>>()).unwrap().dirs, vec![PathBuf::from("a")]);
    }

    /// Decision 6 and its follow-up: panels start inside the root, or at the root without dirs.
    #[test]
    fn start_directories_with_and_without_root() {
        let t = std::env::temp_dir().join(format!("fc-launcher-{}", std::process::id()));
        std::fs::create_dir_all(t.join("2024")).unwrap();
        let cwd = PathBuf::from("/somewhere");
        assert_eq!(start_dirs(None, &[], &cwd).unwrap(), None, "no root, no dirs: session or start directory");
        assert_eq!(start_dirs(None, &[PathBuf::from("a")], &cwd).unwrap(), Some((cwd.join("a"), cwd.join("a"))));
        let (pol, _) = gate(&["--root", t.to_str().unwrap()], &cwd).unwrap();
        let pol = pol.unwrap();
        assert_eq!(start_dirs(Some(&pol), &[], &cwd).unwrap(), Some((t.clone(), t.clone())), "both panels at the root");
        let dirs = [PathBuf::from("2024"), PathBuf::from("/2025")];
        assert_eq!(start_dirs(Some(&pol), &dirs, &cwd).unwrap(), Some((t.join("2024"), t.join("2025"))), "relative and `/`-based are both inside");
        let e = start_dirs(Some(&pol), &[PathBuf::from("../etc")], &cwd).unwrap_err();
        assert!(e.starts_with("invalid_params"), "no way out of the root: {e}");
        let (pol2, rest) = gate(&["--root", t.to_str().unwrap(), "--read-root", "2024", "--", "2024"], &cwd).unwrap();
        assert!(pol2.is_some());
        assert_eq!(p(&rest.iter().map(|s| s.to_str().unwrap()).collect::<Vec<_>>()).unwrap().dirs, vec![PathBuf::from("2024")], "`--` ends the list");
        let _ = std::fs::remove_dir_all(&t);
    }

    /// §5a.8 (D-17): `--sandbox DIR [--quota SIZE] [--label TEXT]`, `--sandbox-open ID`;
    /// `--review ID` is Change Review (FC.10).
    #[test]
    fn sandbox_flags_follow_5a8() {
        let id = "0123456789abcdef0123456789abcdef";
        let a = p(&["--sandbox", "W", "--quota", "512MiB", "--label", "night-01"]).unwrap();
        assert_eq!(a.sandbox, Some(SandboxArg::Create { base: PathBuf::from("W"), quota: 512 << 20, label: Some("night-01".into()) }));
        let a = p(&["--tui", "--sandbox=W"]).unwrap();
        assert_eq!(a.sandbox, Some(SandboxArg::Create { base: PathBuf::from("W"), quota: 2 << 30, label: None }), "default quota 2 GiB (D-18)");
        assert_eq!(a.ui, Some(Ui::Tui));
        let a = p(&["--sandbox-open", id]).unwrap();
        assert_eq!(a.sandbox, Some(SandboxArg::Open { id: filecraft_model::SandboxId::parse(id).unwrap() }));
        for (q, n) in
            [("2GiB", 2u64 << 30), ("64MiB", 64 << 20), ("4096KiB", 4 << 20), ("1G", 1 << 30), ("100M", 100 << 20), ("70000000", 70_000_000)]
        {
            let a = p(&["--sandbox", "W", "--quota", q]).unwrap();
            assert!(matches!(a.sandbox, Some(SandboxArg::Create { quota, .. }) if quota == n), "{q}");
        }
        for bad in [
            &["--sandbox"][..],
            &["--sandbox", "W", "--sandbox-open", id],
            &["--quota", "1GiB"],
            &["--label", "x"],
            &["--sandbox", "W", "--quota", "2XB"],
            &["--sandbox", "W", "--quota", "-1"],
            &["--sandbox-open", "XYZ"],
            &["--sandbox-open", id, "--quota", "1GiB"],
            &["--sandbox", "W", "left"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} accepted");
        }
        assert_eq!(p(&["--review", id]).unwrap().review.as_deref(), Some(id), "FC-SBCR-01");
        assert!(p(&["--tui", "--review="]).is_err());
        for bad in [
            &["--review", "XYZ"][..],
            &["--review", id, "--sandbox", "W"],
            &["--review", id, "left"],
            &["--review", id, "--quota", "1GiB"],
            &["--review"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} accepted");
        }
        assert!(p(&["--sandbox", "W", "--", "--label"]).is_err(), "`--` does not turn a flag value into a directory here");
    }

    #[test]
    fn interface_choice_follows_d28() {
        // Flags win.
        assert!(wants_tui(Some(Ui::Tui), false, false, true, false));
        assert!(!wants_tui(Some(Ui::Gui), true, true, false, true));
        // No flag: TUI in a terminal without a graphical session.
        assert!(wants_tui(None, true, true, false, false));
        assert!(!wants_tui(None, true, true, true, false), "a terminal inside a desktop opens the GUI");
        assert!(!wants_tui(None, true, false, false, false), "stdout redirected: not a terminal session");
        assert!(!wants_tui(None, false, true, false, false));
        // The setting: in a terminal always the TUI, even inside a desktop.
        assert!(wants_tui(None, true, true, true, true));
        assert!(!wants_tui(None, false, false, true, true), "the setting is about terminals only");
    }

    #[test]
    fn a_terminal_opens_the_tui_by_default_d39() {
        // D-39: `terminal.always_tui` is on by default, so a terminal inside a desktop gets the TUI.
        let default = filecraft_engine::settings::default_of("terminal.always_tui").and_then(|v| v.as_bool());
        assert_eq!(default, Some(true), "D-39: in a terminal always the TUI unless --gui");
        assert!(wants_tui(None, true, true, true, default.unwrap_or(false)));
        assert!(!wants_tui(Some(Ui::Gui), true, true, true, true), "--gui still wins");
        assert!(!wants_tui(None, false, false, true, true), "a file manager or menu (no terminal) opens the GUI");
        // The GUI without any graphical session: a clear message instead of a winit error.
        let why = gui_unavailable(false).expect("no DISPLAY/WAYLAND_DISPLAY: the GUI cannot start");
        assert!(why.contains("--tui"), "{why}");
        assert_eq!(gui_unavailable(true), None);
    }

    #[test]
    fn the_desktop_entry_asks_for_the_gui_d39() {
        let package = include_str!("../../../scripts/package.py");
        assert!(package.contains("\nExec=filecraft --gui %f\n"), "a menu or file manager start never depends on inherited stdin");
        assert!(package.contains("\nTerminal=false\n"));
    }
}
