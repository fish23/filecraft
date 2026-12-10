# ORIGIN — glhost

- Upstream: https://github.com/storytold/egui
- Commit: `c4550042e06a4bb43b2c453464b21e247e295dff`
- Branch at harvest: `next`
- Source path: `crates/egui_glow/examples/pure_glow.rs` (`GlutinWindowContext`, `create_display`; upstream notes they come from `eframe`), sha256 `b0148400017588905089ac6f088d87d0e243755f1e5e2947a46f5a6297419425`
- License: MIT OR Apache-2.0 (copies of both licences in this folder)
- Harvest config: none (single file, adapted by hand; same pin as `scripts/harvest/egui.toml`)

## Local modifications

- Errors returned as `Result<_, String>` instead of `expect`/`unwrap`; the caller falls back to the CPU renderer (FC-UX-06, D-13).
- Window attributes come from the caller; no event loop and no egui code (those live in `filecraft-ui-egui`).
- `Cargo.toml` written for FileCraft (`fc-glhost`, `publish = false`).

## unsafe

The three glutin/glow calls that create the context, the window surface and the GL function loader. Audited exception, SPEC §1.4.1; no other unsafe in this crate. This keeps `unsafe_code = "forbid"` intact for `crates/*` and `apps/*`.
