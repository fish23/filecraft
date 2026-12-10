# ORIGIN — tar

- Upstream: https://github.com/zbyso23/craft-libs
- Commit: `cf9e16e0f7b067f48f786d9a4ef4077021d15534`
- Branch at harvest: `main`
- Source path: `crates/tar`
- License: MIT OR Apache-2.0
- Harvest config: `scripts/harvest/craft.toml`

## Local modifications

- `Cargo.toml` regenerated: workspace inheritance resolved, dev-dependencies/examples/benches/tests dropped, `publish = false`.
- dependency removed: `serde`
- dependency removed: `craft-testkit`
- feature removed: `serde`
- Header parser for the streaming TAR reader (D-07); adaptation from &[u8] to Read happens in FC.04 under TDD.

## Files (SHA-256 upstream → SHA-256 in FileCraft)

- `src/lib.rs` `ef6be39e7fd952b113eb49fd403d3c52e54f35d7e8bfaff9e448c96db9efd61f` → `ef6be39e7fd952b113eb49fd403d3c52e54f35d7e8bfaff9e448c96db9efd61f`
