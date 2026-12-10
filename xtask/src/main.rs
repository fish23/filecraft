//! FileCraft gates (SPEC §13). `cargo xtask layers` checks the layering rules:
//!
//! - FC-ARC-01/10: model, platform, vfs, ops, engine, mcp-adapter, cli, mcp binary and the test
//!   harness have no GUI, renderer, windowing or TUI package anywhere in their dependency tree;
//! - no crate below `filecraft-ui-egui` depends on it.
//!
//! Uses `cargo metadata --offline` (vendored sources), no extra dependencies.

use std::collections::{BTreeMap, BTreeSet};
use std::process::{Command, ExitCode};

const CORE: &[&str] = &[
    "filecraft-model",
    "filecraft-platform",
    "filecraft-vfs",
    "filecraft-ops",
    "filecraft-engine",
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
        _ => {
            eprintln!("usage: cargo xtask layers");
            ExitCode::from(2)
        }
    }
}

/// Minimal extraction from `cargo metadata` JSON without a JSON dependency would be fragile, so
/// the check uses `cargo tree` per core package, which prints one package per line.
fn layers() -> ExitCode {
    let mut failures = BTreeMap::<&str, BTreeSet<String>>::new();
    for pkg in CORE {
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
                && FORBIDDEN.contains(&name)
            {
                failures.entry(pkg).or_default().insert(name.to_owned());
            }
        }
    }
    if failures.is_empty() {
        println!("layers: PASS ({} core packages free of GUI/renderer/windowing/TUI dependencies)", CORE.len());
        ExitCode::SUCCESS
    } else {
        for (pkg, bad) in failures {
            println!("layers: FAIL {pkg} depends on {}", bad.into_iter().collect::<Vec<_>>().join(", "));
        }
        ExitCode::FAILURE
    }
}
