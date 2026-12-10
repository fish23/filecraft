# ORIGIN — zip

- Upstream: https://github.com/zbyso23/craft-libs
- Commit: `cf9e16e0f7b067f48f786d9a4ef4077021d15534`
- Branch at harvest: `main`
- Source path: `crates/zip`
- License: MIT OR Apache-2.0
- Harvest config: `scripts/harvest/craft.toml`

## Local modifications

- `Cargo.toml` regenerated: workspace inheritance resolved, dev-dependencies/examples/benches/tests dropped, `publish = false`.
- dependency removed: `miniz_oxide`
- dependency removed: `bzip2-rs`
- dependency removed: `lzma-rs`
- dependency removed: `ruzstd`
- dependency removed: `serde`
- feature removed: `lenient`
- feature removed: `lenient-bzip2`
- feature removed: `lenient-lzma`
- feature removed: `lenient-zstd`
- feature removed: `serde`
- feature removed: `test-support`
- patch applied: `third_party/patches/zip/0001-entry-meta.patch` (FC.05: `SeekableArchive::entry_meta` — mtime, Unix mode, symlink flag for listings)
- Seekable bounded reader, preflight, writer (FC-VFS, FC-PACK). The lenient raw-bytes reader (bzip2/lzma/zstd) is not taken.

## Files (SHA-256 upstream → SHA-256 in FileCraft)

- `src/archive.rs` `af3f198aa5683249d5a63790bdcf975c609b4af5990fcd63b3a71c709a293a0c` → `af3f198aa5683249d5a63790bdcf975c609b4af5990fcd63b3a71c709a293a0c`
- `src/entry.rs` `aeb319d20864c6edc73ba32603141d424d9d50e65e72550c667952373f6c26c5` → `aeb319d20864c6edc73ba32603141d424d9d50e65e72550c667952373f6c26c5`
- `src/guard.rs` `9e778cc620e0a119b82f5eb4c4d4a29346a073411c3eee8c350fe602e6043ba1` → `9e778cc620e0a119b82f5eb4c4d4a29346a073411c3eee8c350fe602e6043ba1`
- `src/lib.rs` `56307cf4e72fa15bbae21147f1d682d838701e33f642c022ec4ed79bda99f3b0` → `fb01e30d5c71f33045cc32a3cb33538b811b1c82f2da66fc4bb1d5098d98cf37`
- `src/metadata_reader.rs` `8534fa8f2bea1bc51a12b930bb32ef4e25634daaa94e1ea6d42bfb451d3310e9` → `8534fa8f2bea1bc51a12b930bb32ef4e25634daaa94e1ea6d42bfb451d3310e9`
- `src/preflight.rs` `1c09117762bffd4715e708e76e946b184f3d21a53befae33d79e9044221b0b22` → `1c09117762bffd4715e708e76e946b184f3d21a53befae33d79e9044221b0b22`
- `src/seekable.rs` `6cb2c9cd7717a675d4e7cc5dd3ce82bb16938ce9d6b50d5bd5eec20a5a495acd` → `0ab041c2cd6ce9dd529de57787dcda005b71918d6bbd8e99efe28b91bbeda373`
- `src/write.rs` `1cd8538a423d19ea70f352cb2f28ad3cdd12d7949f5cd99c9397c25af6fcbadf` → `1cd8538a423d19ea70f352cb2f28ad3cdd12d7949f5cd99c9397c25af6fcbadf`
- `src/preflight/tests.rs` `1ca18af9da49ad211aabe11fb657616655d955f899884d4faf92feab0ce6cbda` → `1ca18af9da49ad211aabe11fb657616655d955f899884d4faf92feab0ce6cbda`
