# ORIGIN — epaint_default_fonts

- Upstream: https://github.com/storytold/egui
- Commit: `c4550042e06a4bb43b2c453464b21e247e295dff`
- Branch at harvest: `next`
- Source path: `crates/epaint_default_fonts`
- License: MIT OR Apache-2.0
- Harvest config: `scripts/harvest/egui.toml`

## Local modifications

- `Cargo.toml` regenerated: workspace inheritance resolved, dev-dependencies/examples/benches/tests dropped, `publish = false`.
- dependency removed: `brotli`
- dependency removed: `brotli-decompressor`
- feature removed: `monochrome_emoji_fonts`
- target section removed: `cfg(target_arch = "wasm32")`
- patch applied: `third_party/patches/epaint_default_fonts/0001-compressed-fonts-wasm-only.patch`
- Emoji fonts (NotoEmoji-Regular, emoji-icon-font) not taken (D-06).
- build.rs not taken: it only brotli-packs fonts for wasm builds; the compressed module is limited to wasm32 by patch.
- Hack-Regular kept: monospace face for the internal viewer and hex mode (FC-VWR-01).

## Files (SHA-256 upstream → SHA-256 in FileCraft)

- `fonts/Hack-Regular.ttf` `15f55cc0c85a2988d2b4b3a8cdb5d77fdfbaf319e1bb5309d725db9818fb7125` → `15f55cc0c85a2988d2b4b3a8cdb5d77fdfbaf319e1bb5309d725db9818fb7125`
- `fonts/Hack-Regular.txt` `47c0cccbeec7e8614548cc485588b28149e7874188df5f41b36efebcee285c87` → `47c0cccbeec7e8614548cc485588b28149e7874188df5f41b36efebcee285c87`
- `fonts/OFL.txt` `6a73f9541c2de74158c0e7cf6b0a58ef774f5a780bf191f2d7ec9cc53efe2bf2` → `6a73f9541c2de74158c0e7cf6b0a58ef774f5a780bf191f2d7ec9cc53efe2bf2`
- `fonts/UFL.txt` `2f0015108d68627bd788d313f529c21ff4da2c2c42a5e1f3883acc83480f9002` → `2f0015108d68627bd788d313f529c21ff4da2c2c42a5e1f3883acc83480f9002`
- `fonts/Ubuntu-Light.ttf` `80307b8da7649aa4ee4d484b232140e3ce1ec0ca093073d3c53c8f5a5ced7a70` → `80307b8da7649aa4ee4d484b232140e3ce1ec0ca093073d3c53c8f5a5ced7a70`
- `fonts/egui-icons.ttf` `122806555c73df7cef55aa1d945289ae27fbc4dbbd31abbb4204ee0cda829cc8` → `122806555c73df7cef55aa1d945289ae27fbc4dbbd31abbb4204ee0cda829cc8`
- `fonts/egui-icons.txt` `36dbbfd79d73974f864116879c17dd11559e1340277385f1ac52d8d29a5f5c79` → `36dbbfd79d73974f864116879c17dd11559e1340277385f1ac52d8d29a5f5c79`
- `fonts/emoji-icon-font-mit-license.txt` `b9d2c1d909aa149996fd4c91dcb92b2362a04431640c1d200959da94caf8cde1` → `b9d2c1d909aa149996fd4c91dcb92b2362a04431640c1d200959da94caf8cde1`
- `src/compressed.rs` `5285ae771dddc67ba9f141776aa53ee1cdc07e4d2df177577f0294883d215e12` → `5285ae771dddc67ba9f141776aa53ee1cdc07e4d2df177577f0294883d215e12`
- `src/lib.rs` `403ed17e16239f2e7e08f7fe7d531408255fd8962f30f40bf95f9010078d589c` → `012066bacbac2d6237aed4aa7a34b9f6efb269b7827f28ccd88f7979f7ca72b8`  **modified**
- `src/special_emojis.rs` `224bd21126bfe96e3fe6805a990be5e23a52e05a4b1403ccce8a1b867ca07726` → `224bd21126bfe96e3fe6805a990be5e23a52e05a4b1403ccce8a1b867ca07726`
