# ORIGIN — softrender

- Upstream: https://crates.io/crates/hdrshot-egui-backend (repo https://github.com/snaketech-tu/hdrshot; original https://github.com/DGriffin91/egui_software_backend)
- crates.io package `hdrshot-egui-backend 0.2.0`, .crate SHA-256 `088cf499827bfe1ffd6d6c860d1e3c31f52543a7fcc0f1f1734e8d92e79b9319`
- Branch at harvest: `?`
- Source path: `.`
- License: MIT OR Apache-2.0
- Harvest config: `scripts/harvest/softrender.toml`

## Local modifications

- `Cargo.toml` regenerated: workspace inheritance resolved, dev-dependencies/examples/benches/tests dropped, `publish = false`.
- unsafe is limited to SIMD colour paths (SSE4.1/AVX2/NEON, runtime-detected) and render.rs; audited exception, SPEC §1.4.1.
- N4020 has SSE4.1/4.2 but no AVX2: the SSE4.1 path is the one benchmarked (FC-ECO).

## Files (SHA-256 upstream → SHA-256 in FileCraft)

- `LICENSE-APACHE` `a6cba85bc92e0cff7a450b1d873c0eaa2e9fc96bf472df0247a26bec77bf3ff9` → `a6cba85bc92e0cff7a450b1d873c0eaa2e9fc96bf472df0247a26bec77bf3ff9`
- `LICENSE-MIT` `508a77d2e7b51d98adeed32648ad124b7b30241a8e70b2e72c99f92d8e5874d1` → `508a77d2e7b51d98adeed32648ad124b7b30241a8e70b2e72c99f92d8e5874d1`
- `README.md` `0fd7b0d1f32733f89aef1b8993cc6d21afc03e4a49395abee247621d6f1e7a55` → `0fd7b0d1f32733f89aef1b8993cc6d21afc03e4a49395abee247621d6f1e7a55`
- `src/egui_texture.rs` `178dff179b7333c8bc3d39551e85c7b018c568332cbb8a164b766013efbd3e29` → `178dff179b7333c8bc3d39551e85c7b018c568332cbb8a164b766013efbd3e29`
- `src/hash.rs` `a754c542a6403236091853e66dd6e2a78d5f1d2485beeb70218e751ba46ffb4c` → `a754c542a6403236091853e66dd6e2a78d5f1d2485beeb70218e751ba46ffb4c`
- `src/lib.rs` `cf52a87145956f463288e5a83aabdc007ab7cd723d352feb4465ac009680c76f` → `cf52a87145956f463288e5a83aabdc007ab7cd723d352feb4465ac009680c76f`
- `src/render.rs` `f9c77b1c68659d22eb1e7f07b2dcf9a8e6b2da2461d20079898b069901b86c28` → `f9c77b1c68659d22eb1e7f07b2dcf9a8e6b2da2461d20079898b069901b86c28`
- `src/color/avx2.rs` `8fd148afc0682092ee0dc0a22a26c8d7864699fb1d0586677b9c02de7f977e19` → `8fd148afc0682092ee0dc0a22a26c8d7864699fb1d0586677b9c02de7f977e19`
- `src/color/mod.rs` `d88ad554ac5f868f3043ad067ff4f484892519f498a207daadd5600abd215dc0` → `d88ad554ac5f868f3043ad067ff4f484892519f498a207daadd5600abd215dc0`
- `src/color/neon.rs` `d601712eef7a20d782735a82e96aa222b70106b96a1f79e0210d7614b6799b87` → `d601712eef7a20d782735a82e96aa222b70106b96a1f79e0210d7614b6799b87`
- `src/color/sse41.rs` `c535b8b577803961d8c612791f44b24dab65c46bd4f195e740b8172312dedf66` → `c535b8b577803961d8c612791f44b24dab65c46bd4f195e740b8172312dedf66`
- `src/math/i64vec2.rs` `1da8ee1c280ad8acf1d7c33acb77ba7ecada861b10d49b16570878a1e37ddad1` → `1da8ee1c280ad8acf1d7c33acb77ba7ecada861b10d49b16570878a1e37ddad1`
- `src/math/mod.rs` `766fbefab33d2a257aa41a86425c07809ba8d9b9425095fb34130f265785ac67` → `766fbefab33d2a257aa41a86425c07809ba8d9b9425095fb34130f265785ac67`
- `src/math/vec4.rs` `594e828b3e3208454d7441d6d5a9d9cedc36c801389d4e8976af94a6bdaf690d` → `594e828b3e3208454d7441d6d5a9d9cedc36c801389d4e8976af94a6bdaf690d`
- `src/raster/bary.rs` `e6e2e4a5955fe1802cdf95379a4f0d844928e436ce392ea0260881d9fe4596a0` → `e6e2e4a5955fe1802cdf95379a4f0d844928e436ce392ea0260881d9fe4596a0`
- `src/raster/mod.rs` `e69691265ff567c25c6feee066ccb7e9a47406542a12f01dbbf8bc172d77b839` → `e69691265ff567c25c6feee066ccb7e9a47406542a12f01dbbf8bc172d77b839`
- `src/raster/rect.rs` `737178a5a825921e683803b1963349934ad921a3489f809cfefdaf98232c60e2` → `737178a5a825921e683803b1963349934ad921a3489f809cfefdaf98232c60e2`
- `src/raster/span.rs` `3177b1d8f1bb2c5ef2ec3ed36b532ea05656d8e08cc26b16bb2602b0e7f66d1b` → `3177b1d8f1bb2c5ef2ec3ed36b532ea05656d8e08cc26b16bb2602b0e7f66d1b`
- `src/raster/tri.rs` `1284bff371c204c70a9c1fe46105f09c97e96b881130c8798edc673252d5d31d` → `1284bff371c204c70a9c1fe46105f09c97e96b881130c8798edc673252d5d31d`
