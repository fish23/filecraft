# ORIGIN — fc-atomic-platforms

- Upstream: https://github.com/zbyso23/craft-libs
- Commit: `cf9e16e0f7b067f48f786d9a4ef4077021d15534`
- Branch at harvest: `main`
- Source path: `crates/atomic`
- License: MIT OR Apache-2.0
- Harvest config: `scripts/harvest/craft.toml`

## Local modifications

- `Cargo.toml` regenerated: workspace inheritance resolved, dev-dependencies/examples/benches/tests dropped, `publish = false`.
- Only Cargo.fragment.toml: macOS/Windows code of fc-atomic stays in its sources behind cfg.
- Not a Cargo package; outside the workspace (SPEC D-03).

## Files (SHA-256 upstream → SHA-256 in FileCraft)

