# ORIGIN — atomic

- Upstream: https://github.com/zbyso23/craft-libs
- Commit: `cf9e16e0f7b067f48f786d9a4ef4077021d15534`
- Branch at harvest: `main`
- Source path: `crates/atomic`
- License: MIT OR Apache-2.0
- Harvest config: `scripts/harvest/craft.toml`

## Local modifications

- `Cargo.toml` regenerated: workspace inheritance resolved, dev-dependencies/examples/benches/tests dropped, `publish = false`.
- target section removed: `cfg(target_vendor = "apple")`
- target section removed: `cfg(windows)`
- Crash-safe file publish (FC-FS-03, FC-SET-01). Unit and integration tests not taken.

## Files (SHA-256 upstream → SHA-256 in FileCraft)

- `src/acl.rs` `3a7d5302729ec12614636f5ff3671102fea7573a7fe836305d7796739881f87d` → `3a7d5302729ec12614636f5ff3671102fea7573a7fe836305d7796739881f87d`
- `src/anchored.rs` `1d712bed5102507119f297d7d93470629dd48d645a9e65fbe7969e691a5edd38` → `1d712bed5102507119f297d7d93470629dd48d645a9e65fbe7969e691a5edd38`
- `src/lib.rs` `a0099a762a5ef06b3944269563e391aa8f37817a42231c54b1daef6b097f8c98` → `a0099a762a5ef06b3944269563e391aa8f37817a42231c54b1daef6b097f8c98`
