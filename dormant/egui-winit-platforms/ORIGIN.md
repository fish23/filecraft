# ORIGIN — egui-winit-platforms

- Upstream: https://github.com/storytold/egui
- Commit: `c4550042e06a4bb43b2c453464b21e247e295dff`
- Branch at harvest: `next`
- Source path: `crates/egui-winit`
- License: MIT OR Apache-2.0
- Harvest config: `scripts/harvest/egui.toml`

## Local modifications

- `Cargo.toml` regenerated: workspace inheritance resolved, dev-dependencies/examples/benches/tests dropped, `publish = false`.
- Only Cargo.fragment.toml: the macOS/Windows sources of egui-winit are in third_party/egui-winit/src behind cfg.
- Not a Cargo package; outside the workspace (SPEC D-03).

## Files (SHA-256 upstream → SHA-256 in FileCraft)

