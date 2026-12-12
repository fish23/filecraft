//! FileCraft gates (SPEC §13).
//!
//! `cargo xtask fs-audit` (review P1, D-32): the core (ops, vfs, engine) and the GUI never reach
//! the filesystem by path; they go through directory handles of `filecraft-platform`. A
//! path-based call is allowed only in the internal services listed in `FS_AUDIT_FILES` or on a
//! line right after `// fs-audit: allow (<reason>)`.
//!
//! `cargo xtask layers` checks the layering rules:
//!
//! - FC-ARC-01/10: model, platform, vfs, ops, engine, frontend (D-32 P8), mcp-adapter, cli, mcp binary and the test
//!   harness have no GUI, renderer, windowing or TUI package anywhere in their dependency tree;
//! - no crate below `filecraft-ui-egui` depends on it;
//! - the two interactive frontends stay apart (FC.06b): `filecraft-tui` has no GUI package,
//!   `filecraft-ui-egui` no terminal package.
//!
//! Uses `cargo metadata --offline` (vendored sources), no extra dependencies.

mod audit;
mod trace;

use std::collections::{BTreeMap, BTreeSet};
use std::process::{Command, ExitCode};

const CORE: &[&str] = &[
    "filecraft-model",
    "filecraft-platform",
    "filecraft-thumbs",
    "filecraft-vfs",
    "filecraft-sandbox",
    "filecraft-ops",
    "filecraft-engine",
    "filecraft-frontend",
    "filecraft-mcp-adapter",
    "filecraft-cli",
    "filecraft-mcp",
    "filecraft-tests",
];

const FORBIDDEN: &[&str] = &[
    "egui",
    "egui-winit",
    "egui_glow",
    "epaint",
    "emath",
    "ecolor",
    "winit",
    "glow",
    "glutin",
    "glutin-winit",
    "softbuffer",
    "fc-softrender",
    "filecraft-ui-egui",
    "wayland-client",
    "x11rb",
    "x11-dl",
    "arboard",
    "smithay-clipboard",
    "ratatui",
    "crossterm",
    "termion",
];

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("layers") => layers(),
        Some("fs-audit") => fs_audit(),
        _ => {
            eprintln!("usage: cargo xtask layers | fs-audit");
            ExitCode::from(2)
        }
    }
}

/// Where path-based filesystem calls are not allowed.
const FS_AUDIT_DIRS: &[&str] = &[
    "crates/ops/src",
    "crates/vfs/src",
    "crates/sandbox/src",
    "crates/engine/src",
    "crates/frontend/src",
    "crates/ui-egui/src",
    "crates/thumbs/src",
];

/// Internal services with fixed locations, outside any session's scope (ADDON §4): the crash
/// journal and recovery (unrestricted sessions only), and the settings file.
const FS_AUDIT_FILES: &[&str] = &["crates/ops/src/journal.rs", "crates/engine/src/settings.rs", "crates/engine/src/theme_store.rs"];

/// Calls that resolve a path (instead of a directory handle and a single name).
const FS_AUDIT_CALLS: &[&str] = &[
    "std::fs::read(",
    "std::fs::read_to_string(",
    "std::fs::write(",
    "std::fs::rename(",
    "std::fs::copy(",
    "std::fs::hard_link(",
    "std::fs::remove_file(",
    "std::fs::remove_dir(",
    "std::fs::remove_dir_all(",
    "std::fs::create_dir(",
    "std::fs::create_dir_all(",
    "std::fs::read_dir(",
    "std::fs::read_link(",
    "std::fs::metadata(",
    "std::fs::symlink_metadata(",
    "std::fs::canonicalize(",
    "std::fs::set_permissions(",
    "std::fs::OpenOptions::new(",
    "std::fs::DirBuilder::new(",
    "File::open(",
    "File::create(",
    "std::os::unix::fs::symlink(",
    "filecraft_platform::rename_noreplace(",
    "filecraft_platform::rename_replace(",
    "filecraft_platform::open_file_nofollow(",
    "filecraft_platform::open_file_follow(",
    "filecraft_platform::open_existing_for_overwrite(",
    "filecraft_platform::lstat_stamp(",
    "filecraft_platform::free_bytes(",
];

fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

fn fs_audit() -> ExitCode {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap_or(std::path::Path::new("."));
    let mut files = Vec::new();
    for d in FS_AUDIT_DIRS {
        rust_files(&root.join(d), &mut files);
    }
    files.sort();
    let mut findings = Vec::new();
    let mut allowed = 0usize;
    for f in &files {
        let rel = f.strip_prefix(root).unwrap_or(f).to_string_lossy().into_owned();
        if FS_AUDIT_FILES.contains(&rel.as_str()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        let mut prev = "";
        for (i, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            if let Some(call) = FS_AUDIT_CALLS.iter().find(|c| code.contains(*c)) {
                if prev.trim_start().starts_with("// fs-audit: allow (") {
                    allowed += 1;
                } else {
                    findings
                        .push(format!("{rel}:{}: path-based `{call}` (use a directory handle, or justify with `// fs-audit: allow (...)`)", i + 1));
                }
            }
            if !line.trim().is_empty() {
                prev = line;
            }
        }
    }
    if findings.is_empty() {
        println!("fs-audit: PASS ({} files, {allowed} justified exceptions, internal services: {})", files.len(), FS_AUDIT_FILES.join(", "));
        ExitCode::SUCCESS
    } else {
        for f in &findings {
            println!("fs-audit: FAIL {f}");
        }
        ExitCode::FAILURE
    }
}

/// Minimal extraction from `cargo metadata` JSON without a JSON dependency would be fragile, so
/// the check uses `cargo tree` per core package, which prints one package per line.
/// Terminal UI packages: forbidden in the GUI crate, the only UI packages the TUI may use.
const TERMINAL: &[&str] = &["ratatui", "ratatui-core", "ratatui-widgets", "ratatui-crossterm", "crossterm", "termion", "filecraft-tui"];

fn layers() -> ExitCode {
    let gui_only: Vec<&str> = FORBIDDEN.iter().copied().filter(|p| !TERMINAL.contains(p)).collect();
    let rules: [(&[&str], Vec<&str>); 3] =
        [(CORE, FORBIDDEN.iter().chain(TERMINAL).copied().collect()), (&["filecraft-tui"], gui_only), (&["filecraft-ui-egui"], TERMINAL.to_vec())];
    let mut failures = BTreeMap::<&str, BTreeSet<String>>::new();
    for (pkg, forbidden) in rules.iter().flat_map(|(pkgs, f)| pkgs.iter().map(move |p| (*p, f))) {
        let out = Command::new(env!("CARGO"))
            .args(["tree", "--locked", "--offline", "-p", pkg, "-e", "normal,build", "--prefix", "none", "--target", "all"])
            .output();
        let out = match out {
            Ok(o) if o.status.success() => o,
            Ok(o) => {
                eprintln!("cargo tree -p {pkg} failed: {}", String::from_utf8_lossy(&o.stderr));
                return ExitCode::FAILURE;
            }
            Err(e) => {
                eprintln!("cannot run cargo: {e}");
                return ExitCode::FAILURE;
            }
        };
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some(name) = line.split_whitespace().next()
                && forbidden.contains(&name)
                && name != pkg
            {
                failures.entry(pkg).or_default().insert(name.to_owned());
            }
        }
    }
    if failures.is_empty() {
        println!(
            "layers: PASS ({} core packages free of GUI/renderer/windowing/TUI dependencies; TUI without GUI packages, GUI without terminal packages)",
            CORE.len()
        );
        ExitCode::SUCCESS
    } else {
        for (pkg, bad) in failures {
            println!("layers: FAIL {pkg} depends on {}", bad.into_iter().collect::<Vec<_>>().join(", "));
        }
        ExitCode::FAILURE
    }
}
