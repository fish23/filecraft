//! FileCraft desktop binary (D-13 launcher rules).
//!
//! `filecraft [--gui] [--hw | --soft] [--safe-mode] [LEFT_DIR [RIGHT_DIR]]`
//! `--gui` is the default: GL with automatic CPU fallback. `--hw` insists on GL, `--soft` and
//! `--safe-mode` never touch GL. `--tui` is reserved for the post-v1.0 terminal frontend.

use std::path::PathBuf;
use std::process::ExitCode;

use filecraft_engine::{Context, Engine};
use filecraft_ui_egui::{App, HostOptions, ModePref, Renderer};

const USAGE: &str = "usage: filecraft [--gui] [--hw | --soft] [--safe-mode] [LEFT_DIR [RIGHT_DIR]]
  --gui        graphical interface (default): OpenGL, CPU renderer if GL fails
  --hw         OpenGL only; fail instead of falling back
  --soft       CPU renderer only
  --safe-mode  CPU renderer, no GPU code at all
  --appearance=system|dark|light   colour mode (default: follow the system)
  --theme=ID   colour theme: filecraft (default) or a Craft theme (pro, adwaita, nord, tokyo-night, …)
  --tui        terminal interface (not in v1.0)
  --version    print the version";

#[derive(Debug, PartialEq)]
struct Args {
    opts: HostOptions,
    dirs: Vec<PathBuf>,
    mode: ModePref,
    theme: Option<String>,
}

fn parse(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Args, String> {
    let mut opts = HostOptions::default();
    let mut dirs = Vec::new();
    let mut renderer_flag: Option<&str> = None;
    let mut only_paths = false;
    let mut mode = ModePref::System;
    let mut theme = None;
    for a in args {
        let s = a.to_str().unwrap_or("");
        if only_paths || !s.starts_with("--") {
            dirs.push(PathBuf::from(a));
            continue;
        }
        match s {
            "--" => only_paths = true,
            "--gui" => {}
            "--hw" | "--soft" => {
                if renderer_flag.is_some_and(|f| f != s) {
                    return Err("--hw and --soft exclude each other".into());
                }
                renderer_flag = Some(if s == "--hw" { "--hw" } else { "--soft" });
                opts.renderer = if s == "--hw" { Renderer::Hw } else { Renderer::Soft };
            }
            "--safe-mode" => opts.safe_mode = true,
            "--exit-after-frames" => return Err("--exit-after-frames needs =N".into()),
            s if s.starts_with("--exit-after-frames=") => {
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
            "--tui" => return Err("the terminal interface is planned after v1.0 (ROADMAP: TUI)".into()),
            "--version" => return Err(format!("filecraft {}", env!("CARGO_PKG_VERSION"))),
            "--help" | "-h" => return Err(USAGE.into()),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    if opts.safe_mode && opts.renderer == Renderer::Hw {
        return Err("--safe-mode never uses the GPU; drop --hw".into());
    }
    if dirs.len() > 2 {
        return Err("at most two directories (left, right)".into());
    }
    Ok(Args { opts, dirs, mode, theme })
}

fn state_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .map(|p| p.join("filecraft"))
}

fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|p| p.join("filecraft"))
}

fn main() -> ExitCode {
    let args = match parse(std::env::args_os().skip(1)) {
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
    let mut ctx = Context::desktop();
    if let Some(dir) = state_dir().map(|d| d.join("journal")) {
        use std::os::unix::fs::DirBuilderExt;
        if std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).is_ok() {
            ctx = ctx.with_journal_dir(dir);
        }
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
    let mut app = App::new(Engine::new(ctx));
    app.load_look_settings();
    if args.mode != filecraft_ui_egui::ModePref::System {
        app.set_mode(args.mode);
    }
    if let Some(id) = &args.theme {
        // Craft themes are `craft.<name>`; the short name is accepted too.
        let themes = filecraft_ui_egui::theme::themes();
        match themes.iter().find(|t| &t.id == id || t.id.strip_prefix("craft.") == Some(id.as_str())) {
            Some(t) => app.set_theme(&t.id),
            None => {
                let ids: Vec<&str> = themes.iter().map(|t| t.id.strip_prefix("craft.").unwrap_or(&t.id)).collect();
                eprintln!("filecraft: unknown theme {id} (one of: {})", ids.join(", "));
                return ExitCode::from(2);
            }
        }
    }
    // Finish or roll back what an earlier crash left behind (FC-FS-05) before anything else.
    match app.cmd("operation.recover", serde_json::json!({})) {
        Ok(r) if r["reports"].as_array().is_some_and(|a| !a.is_empty()) => {
            app.status = Some(format!("recovered {} interrupted operation(s) from the journal", r["reports"].as_array().map_or(0, Vec::len)));
        }
        Ok(_) => {}
        Err(e) => app.status = Some(format!("recovery: {}", e.message)),
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let abs = |p: &PathBuf| if p.is_absolute() { p.clone() } else { cwd.join(p) };
    let restore = !safe && args.dirs.is_empty() && app.engine().setting("session.restore").and_then(|v| v.as_bool()).unwrap_or(true);
    let restored = restore && app.cmd("session.restore", serde_json::json!({})).ok().and_then(|r| r["restored_tabs"].as_u64()).unwrap_or(0) > 0;
    if !restored {
        let left = args.dirs.first().map(abs).unwrap_or_else(|| cwd.clone());
        let right = args.dirs.get(1).map(abs).unwrap_or_else(|| left.clone());
        app.open(&left, &right);
    }
    match filecraft_ui_egui::run(app, args.opts) {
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
        assert!(p(&["--tui"]).unwrap_err().contains("after v1.0"));
        assert!(p(&["--bogus"]).unwrap_err().starts_with("unknown option"));
        assert_eq!(p(&["a", "--", "--soft"]).unwrap().dirs, vec![PathBuf::from("a"), PathBuf::from("--soft")]);
        assert!(p(&["a", "b", "c"]).is_err());
        assert_eq!(p(&["--exit-after-frames=3"]).unwrap().opts.exit_after_frames, Some(3));
        assert_eq!(p(&["--appearance=light"]).unwrap().mode, ModePref::Light);
        assert_eq!(p(&[]).unwrap().mode, ModePref::System);
        assert!(p(&["--appearance=blue"]).is_err());
        assert_eq!(p(&["--theme=nord"]).unwrap().theme.as_deref(), Some("nord"));
    }
}
