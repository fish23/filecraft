# FileCraft — DEPENDENCIES.md

Evidence všech zdrojů třetích stran (SPEC §1.4.3). Generováno `scripts/gen_dependencies.py`; sekce historie se ručně doplňuje.
Kontrola integrity: `scripts/verify-vendor.sh`. Aktualizace výhradně `scripts/update-vendor.sh` (SPEC §1.4.6).

## Toolchain a systém

- Rust: `rust-toolchain.toml` → `stable` (rustfmt, clippy); workspace `rust-version = 1.97`, edition 2024, resolver 3.
- Build na Linuxu: `cc` (linker), `git`, `python3`, `patch` (jen harvest). Žádné `-dev` balíčky: X11, xkbcommon, Wayland a EGL/GLX se načítají dynamicky.
- Runtime Linux: libX11, libXcursor, libXrandr, libXi, libxcb, libxkbcommon(-x11) pro X11; libwayland-client/-cursor/-egl pro Wayland; libEGL/libGL (Mesa) jen pro GL renderer — bez nich běží CPU renderer (FC-UX-06). Ověřuje `scripts/bootstrap.sh`.
- Testy Git mountů navíc: `openssl(1)` (testovací CA) a `python3` (lokální HTTPS server nad `git http-backend`); bez nich HTTPS testy selžou s hlášením, ne PASS.
- Runtime pro Git mounty (v1.1, D-36): systémový `git` ≥ 2.32 (pro HTTPS s TLS podporou, běžně libcurl) a pro SSH OpenSSH klient `ssh`; spouští je jen `crates/git/src/run.rs` (bez shellu, izolované prostředí). Bez nich Git mount hlásí `git_not_found`, zbytek FileCraftu běží.

## Vyzobaný kód (`third_party/`, `dormant/`)

| Crate | Upstream | Pin | Licence | Lok. úpravy | Velikost | SHA-256 snapshotu |
|---|---|---|---|---|---|---|
| `third_party/craft-assets` | https://github.com/storytold/craft-libs | `cf9e16e0f7b067f48f786d9a4ef4077021d15534` (main) | MIT OR Apache-2.0 (themes); ISC (Lucide); OFL-1.1 (Inter) | 0 (viz ORIGIN.md) | 0.5 MiB | `d046148e5284a14d…` |
| `third_party/craft-bits/atomic` | https://github.com/zbyso23/craft-libs | `cf9e16e0f7b067f48f786d9a4ef4077021d15534` (main) | MIT OR Apache-2.0 | 1 (viz ORIGIN.md) | 0.1 MiB | `76b6478399a6ef72…` |
| `third_party/craft-bits/sniff` | https://github.com/zbyso23/craft-libs | `cf9e16e0f7b067f48f786d9a4ef4077021d15534` (main) | MIT OR Apache-2.0 | 0 (viz ORIGIN.md) | 0.0 MiB | `bde9dfd69b4d814f…` |
| `third_party/craft-bits/tar` | https://github.com/zbyso23/craft-libs | `cf9e16e0f7b067f48f786d9a4ef4077021d15534` (main) | MIT OR Apache-2.0 | 3 (viz ORIGIN.md) | 0.0 MiB | `9f51dfddba51a7c7…` |
| `third_party/craft-bits/zip` | https://github.com/zbyso23/craft-libs | `cf9e16e0f7b067f48f786d9a4ef4077021d15534` (main) | MIT OR Apache-2.0 | 12 (viz ORIGIN.md) | 0.1 MiB | `bb7bfcec58498439…` |
| `third_party/ecolor` | https://github.com/storytold/egui | `c4550042e06a4bb43b2c453464b21e247e295dff` (next) | MIT OR Apache-2.0 | 4 (viz ORIGIN.md) | 0.1 MiB | `5319e50414a92a5b…` |
| `third_party/egui` | https://github.com/storytold/egui | `c4550042e06a4bb43b2c453464b21e247e295dff` (next) | MIT OR Apache-2.0 | 12 (viz ORIGIN.md) | 2.3 MiB | `6fecd446b9f26d67…` |
| `third_party/egui-winit` | https://github.com/storytold/egui | `c4550042e06a4bb43b2c453464b21e247e295dff` (next) | MIT OR Apache-2.0 | 16 (viz ORIGIN.md) | 0.6 MiB | `8982cfc77de89008…` |
| `third_party/egui_glow` | https://github.com/storytold/egui | `c4550042e06a4bb43b2c453464b21e247e295dff` (next) | MIT OR Apache-2.0 | 2 (viz ORIGIN.md) | 0.1 MiB | `606b7337ae13e2d2…` |
| `third_party/emath` | https://github.com/storytold/egui | `c4550042e06a4bb43b2c453464b21e247e295dff` (next) | MIT OR Apache-2.0 | 3 (viz ORIGIN.md) | 0.1 MiB | `5edd86eff43f23dd…` |
| `third_party/epaint` | https://github.com/storytold/egui | `c4550042e06a4bb43b2c453464b21e247e295dff` (next) | MIT OR Apache-2.0 | 10 (viz ORIGIN.md) | 0.8 MiB | `1c402e6536fcecc8…` |
| `third_party/epaint_default_fonts` | https://github.com/storytold/egui | `c4550042e06a4bb43b2c453464b21e247e295dff` (next) | MIT OR Apache-2.0 | 5 (viz ORIGIN.md) | 0.7 MiB | `632c21c5d6baa59f…` |
| `third_party/glhost` | https://github.com/storytold/egui | `c4550042e06a4bb43b2c453464b21e247e295dff` (next) | MIT OR Apache-2.0 (copies of both licences in this folder) | 0 (viz ORIGIN.md) | 0.0 MiB | `eb1221413e446e35…` |
| `third_party/softrender` | https://crates.io/crates/hdrshot-egui-backend (repo https://github.com/snaketech-tu/hdrshot; original https://github.com/DGriffin91/egui_software_backend) | `hdrshot-egui-backend 0.2.0` .crate `088cf499827bfe1f…` | MIT OR Apache-2.0 | 0 (viz ORIGIN.md) | 0.1 MiB | `f320f45159f701a8…` |
| `third_party/winit` | https://github.com/storytold/winit | `3fd7ae64762f82a73b78bd24f453f82c4291067d` (craft/0.30.13) | Apache-2.0 | 19 (viz ORIGIN.md) | 2.0 MiB | `cb27b9c77a46fc19…` |
| `dormant/egui-winit-platforms` | https://github.com/storytold/egui | `c4550042e06a4bb43b2c453464b21e247e295dff` (next) | MIT OR Apache-2.0 | 0 (viz ORIGIN.md) | 0.0 MiB | `58c4b1096895ec36…` |
| `dormant/fc-atomic-platforms` | https://github.com/zbyso23/craft-libs | `cf9e16e0f7b067f48f786d9a4ef4077021d15534` (main) | MIT OR Apache-2.0 | 0 (viz ORIGIN.md) | 0.0 MiB | `e8e09a986ab6d141…` |
| `dormant/winit-platforms` | https://github.com/storytold/winit | `3fd7ae64762f82a73b78bd24f453f82c4291067d` (craft/0.30.13) | Apache-2.0 | 0 (viz ORIGIN.md) | 0.4 MiB | `aa95d20089d79982…` |

Datum snapshotu: 2026-12-31. Seznam souborů s kontrolními součty upstream → FileCraft je v `ORIGIN.md` každého crate.

## crates.io (`vendor/`)

309 balíků, 196.5 MiB celkem; z toho používané na Linuxu 119.6 MiB. Balíky „jen macOS“ a „jen Windows“ potřebuje jen build pro ten systém. Balíky „ne (stub)“ jsou v `Cargo.lock` jen kvůli jiným platformám nebo vypnutým features: zůstal jejich `Cargo.toml` a licence, zdroje nahradil prázdný stub (`scripts/prune_vendor.py`). Ostatním balíkům byly odebrány `tests/`, `benches/`, `examples/` (SPEC §1.4.2, varianta c).
Kontrolní součet každého balíku = `checksum` v `Cargo.lock` = `package` v `vendor/<crate>/.cargo-checksum.json`.

| Crate | Verze | Licence | Linux | Features | Velikost | SHA-256 (.crate) |
|---|---|---|---|---|---|---|
| ab_glyph | 0.2.32 | Apache-2.0 | ano | default, gvar-alloc, std, variable-fonts | 0.1 MiB | `01c0457472c38ea5…` |
| ab_glyph_rasterizer | 0.1.10 | Apache-2.0 | ano | default, std | 0.0 MiB | `366ffbaa4442f468…` |
| accesskit | 0.25.2 | MIT OR Apache-2.0 | ano | — | 0.2 MiB | `4e883d1d28c5fd55…` |
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 | ano | — | 0.0 MiB | `320119579fcad9c2…` |
| ahash | 0.8.17 | MIT OR Apache-2.0 | ano | default, getrandom, no-rng, runtime-rng, std | 0.2 MiB | `ee2b2e91eb5db869…` |
| aho-corasick | 1.1.5 | Unlicense OR MIT | ne (stub) | std | 0.0 MiB | `c982642fa9e86060…` |
| allocator-api2 | 0.2.22 | MIT OR Apache-2.0 | ano | alloc | 0.3 MiB | `57b212daf2e827b1…` |
| approx | 0.5.1 | Apache-2.0 | ne (stub) | std | 0.0 MiB | `cab112f0a86d568e…` |
| arboard | 3.7.0 | MIT OR Apache-2.0 | ano | wayland-data-control, wl-clipboard-rs | 0.2 MiB | `aeb9553e62312c87…` |
| arrayref | 0.3.9 | BSD-2-Clause | ano | — | 0.0 MiB | `76a2e8124351fda1…` |
| arrayvec | 0.7.9 | MIT OR Apache-2.0 | ano | — | 0.1 MiB | `47a64a0fd06e123e…` |
| as-raw-xcb-connection | 1.0.1 | MIT OR Apache-2.0 | ano | alloc, default | 0.0 MiB | `175571dd1d178ced…` |
| autocfg | 1.5.1 | Apache-2.0 OR MIT | ano | — | 0.0 MiB | `f2032f911046de80…` |
| bitflags | 1.3.2 | MIT/Apache-2.0 | jen macOS | default | 0.1 MiB | `bef38d45163c2f1d…` |
| bitflags | 2.13.2 | MIT OR Apache-2.0 | ano | std | 0.2 MiB | `3ded4057c258ba19…` |
| block2 | 0.5.1 | MIT | jen macOS | alloc, default, std | 0.1 MiB | `2c132eebf10f5cad…` |
| block2 | 0.6.2 | MIT | jen macOS | alloc, default, std | 0.1 MiB | `cdeb9d8705160014…` |
| bumpalo | 3.20.4 | MIT OR Apache-2.0 | ne (stub) | default | 0.0 MiB | `87a0cf66fd1eb2fb…` |
| by_address | 1.2.1 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `64fa3c856b712db6…` |
| bytemuck | 1.25.2 | Zlib OR Apache-2.0 OR MIT | ano | aarch64_simd, bytemuck_derive, derive, extern_crate_alloc, min_const_generics | 0.2 MiB | `95832e849adfb211…` |
| bytemuck_derive | 1.12.0 | Zlib OR Apache-2.0 OR MIT | ano | — | 0.1 MiB | `fc0e56a716f1e132…` |
| byteorder-lite | 0.1.0 | Unlicense OR MIT | ano | default, std | 0.1 MiB | `8f1fe948ff07f4bd…` |
| calloop | 0.13.0 | MIT | ano | — | 0.3 MiB | `b99da2f8558ca23c…` |
| calloop-wayland-source | 0.3.0 | MIT | ano | — | 0.0 MiB | `95a66a987056935f…` |
| castaway | 0.2.4 | MIT | ano | alloc | 0.0 MiB | `dec551ab6e757881…` |
| cc | 1.13.0 | MIT OR Apache-2.0 | ano | — | 0.6 MiB | `53b4e5299ae8fd0d…` |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 | ano | — | 0.0 MiB | `4e7648175b45a9a4…` |
| cfg_aliases | 0.2.2 | MIT | ano | — | 0.0 MiB | `f079e83a288787bc…` |
| cgl | 0.3.2 | MIT / Apache-2.0 | jen macOS | — | 0.0 MiB | `0ced0551234e87af…` |
| clipboard-win | 5.5.0 | BSL-1.0 | jen Windows | std | 0.1 MiB | `9b76efc7832e7f5d…` |
| color | 0.3.3 | Apache-2.0 OR MIT | ano | bytemuck, std | 0.3 MiB | `2ec7c5eb7a16992b…` |
| compact_str | 0.9.1 | MIT | ano | std | 0.4 MiB | `9dfdd1c2274d9aa3…` |
| concurrent-queue | 2.5.0 | Apache-2.0 OR MIT | ne (stub) | default, std | 0.0 MiB | `4ca0197aee26d1ae…` |
| constant_time_eq | 0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 | ano | default, std | 0.1 MiB | `144e7f1de0879842…` |
| constify | 0.0.1 | MIT OR Apache-2.0 | ano | — | 0.0 MiB | `c3efe35846d8965e…` |
| convert_case | 0.10.0 | MIT | ano | — | 0.1 MiB | `633458d4ef8c78b7…` |
| core-foundation | 0.9.4 | MIT OR Apache-2.0 | jen macOS | default, link | 0.1 MiB | `91e195e091a93c46…` |
| core-foundation-sys | 0.8.7 | MIT OR Apache-2.0 | jen macOS | link | 0.2 MiB | `773648b94d0e5d62…` |
| core-graphics | 0.23.2 | MIT OR Apache-2.0 | jen macOS | default, link | 0.1 MiB | `c07782be35f9e114…` |
| core-graphics-types | 0.1.3 | MIT OR Apache-2.0 | jen macOS | link | 0.0 MiB | `45390e6114f68f71…` |
| crc32fast | 1.5.6 | MIT OR Apache-2.0 | ano | default, std | 0.1 MiB | `fd9ae8fcb3ea71b0…` |
| crossbeam-utils | 0.8.23 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `a31eee39dddec833…` |
| crossterm | 0.29.0 | MIT | ano | bracketed-paste, default, derive-more, events, windows | 0.5 MiB | `d8b9f2e4c67f833b…` |
| crossterm_winapi | 0.9.1 | MIT | jen Windows | — | 0.1 MiB | `acdd7c62a3665c7f…` |
| ctor | 0.10.1 | Apache-2.0 OR MIT | ano | std | 0.1 MiB | `83cf0d42651b16c6…` |
| cursor-icon | 1.2.0 | MIT OR Apache-2.0 OR Zlib | ano | alloc, default, std | 0.0 MiB | `f27ae1dd37df8621…` |
| darling | 0.24.1 | MIT | ano | default, suggestions | 0.1 MiB | `ed17f5901b6630b9…` |
| darling_core | 0.24.1 | MIT | ano | strsim, suggestions | 0.4 MiB | `6837e2cf7485aaae…` |
| darling_macro | 0.24.1 | MIT | ano | — | 0.0 MiB | `2ac7135c3ef02b2f…` |
| deranged | 0.5.9 | MIT OR Apache-2.0 | ne (stub) | default | 0.0 MiB | `9e9de72ce2ad1f90…` |
| derive_more | 2.1.1 | MIT | ano | default, is_variant, std | 0.1 MiB | `d751e9e49156b02b…` |
| derive_more-impl | 2.1.1 | MIT | ano | default, is_variant | 0.5 MiB | `799a97264921d862…` |
| dispatch | 0.2.0 | MIT | jen macOS | — | 0.0 MiB | `bd0c93bb4b0c6d9b…` |
| dispatch2 | 0.3.1 | Zlib OR Apache-2.0 OR MIT | jen macOS | alloc, objc2, std | 0.3 MiB | `1e0e367e4e7da845…` |
| dlib | 0.5.3 | MIT | ano | — | 0.0 MiB | `ab8ecd87370524b4…` |
| document-features | 0.2.12 | MIT OR Apache-2.0 | ano | default | 0.0 MiB | `d4b8a88685455ed2…` |
| downcast-rs | 1.2.1 | MIT/Apache-2.0 | ano | default, std | 0.0 MiB | `75b325c5dbd37f80…` |
| dpi | 0.1.2 | Apache-2.0 AND MIT | ano | default, std | 0.1 MiB | `d8b14ccef22fc6f5…` |
| dtor | 0.8.1 | Apache-2.0 OR MIT | ne (stub) | std | 0.0 MiB | `edf234dd1594d6dd…` |
| either | 1.19.0 | MIT OR Apache-2.0 | ano | std, use_std | 0.1 MiB | `0e9c71c2167ca323…` |
| equivalent | 1.0.3 | Apache-2.0 OR MIT | ano | — | 0.0 MiB | `00d174d5400e5e8f…` |
| errno | 0.3.15 | MIT OR Apache-2.0 | ano | default, std | 0.0 MiB | `e35d6e78f4cebb90…` |
| error-code | 3.4.0 | BSL-1.0 | jen Windows | std | 0.0 MiB | `0b5343afd4a8365a…` |
| euclid | 0.22.14 | MIT OR Apache-2.0 | ano | std | 0.5 MiB | `f1a05365e3b1c6d1…` |
| fastrand | 2.5.0 | Apache-2.0 OR MIT | ano | alloc, default, std | 0.1 MiB | `da7c62ceae207dd3…` |
| fearless_simd | 0.4.1 | Apache-2.0 OR MIT | ano | std | 2.9 MiB | `b97b65636e5b9ef3…` |
| find-msvc-tools | 0.1.17 | MIT OR Apache-2.0 | ano | — | 0.1 MiB | `f35b0b9b788e7109…` |
| fixedbitset | 0.5.9 | MIT OR Apache-2.0 | ano | — | 0.1 MiB | `5905ec755cc8386d…` |
| flate2 | 1.1.11 | MIT OR Apache-2.0 | ano | any_impl, miniz_oxide, rust_backend | 0.3 MiB | `626d4928326b646e…` |
| foldhash | 0.1.5 | Zlib | ano | — | 0.1 MiB | `d9c4f5dac5e15c24…` |
| foldhash | 0.2.0 | Zlib | ano | std | 0.1 MiB | `77ce24cb58228fbb…` |
| font-types | 0.12.7 | MIT OR Apache-2.0 | ano | bytemuck, std | 0.1 MiB | `835ae9d781464a79…` |
| foreign-types | 0.5.0 | MIT/Apache-2.0 | jen macOS | default, std | 0.0 MiB | `d737d9aa519fb7b7…` |
| foreign-types-macros | 0.2.4 | MIT/Apache-2.0 | jen macOS | std | 0.0 MiB | `ea5190182e6915eb…` |
| foreign-types-shared | 0.3.1 | MIT/Apache-2.0 | jen macOS | — | 0.0 MiB | `aa9a19cbb55df587…` |
| futures-core | 0.3.34 | MIT OR Apache-2.0 | ne (stub) | alloc, std | 0.0 MiB | `92d699e522242e69…` |
| futures-task | 0.3.34 | MIT OR Apache-2.0 | ne (stub) | alloc, std | 0.0 MiB | `cd417de3d1d015fc…` |
| futures-util | 0.3.34 | MIT OR Apache-2.0 | ne (stub) | alloc, slab, std | 0.0 MiB | `0d50a92467f8ba5d…` |
| gethostname | 1.1.0 | Apache-2.0 | ano | — | 0.0 MiB | `1bd49230192a3797…` |
| getrandom | 0.4.4 | MIT OR Apache-2.0 | ano | wasm_js | 0.2 MiB | `5f75376cdd048a77…` |
| gl_generator | 0.14.0 | Apache-2.0 | ano | — | 0.1 MiB | `1a95dfc23a2b4a9a…` |
| glifo | 0.3.0 | Apache-2.0 OR MIT | ne (stub) | std | 0.0 MiB | `282a26c1e23de04b…` |
| glow | 0.17.0 | MIT OR Apache-2.0 OR Zlib | ano | — | 2.0 MiB | `29038e1c483364cc…` |
| glutin | 0.32.3 | Apache-2.0 | ano | egl, glutin_egl_sys, glutin_glx_sys, glx, libloading, wayland, wayland-sys, x11, x11-dl | 0.3 MiB | `12124de845cacfeb…` |
| glutin-winit | 0.5.0 | MIT | ano | egl, glx, wayland, x11 | 0.0 MiB | `85edca7075f8fc72…` |
| glutin_egl_sys | 0.7.1 | Apache-2.0 | ano | — | 0.0 MiB | `4c4680ba6195f424…` |
| glutin_glx_sys | 0.6.1 | Apache-2.0 | ano | — | 0.0 MiB | `8a7bb2938045a88b…` |
| guillotiere | 0.7.0 | MIT/Apache-2.0 | ano | — | 0.1 MiB | `6b17e70c989c36ba…` |
| harfrust | 0.12.0 | MIT | ano | default, std | 1.5 MiB | `c03d949a14aa089b…` |
| hashbrown | 0.15.5 | MIT OR Apache-2.0 | ano | default-hasher, inline-more | 0.8 MiB | `9229cfe53dfd69f0…` |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 | ano | allocator-api2, default, default-hasher, equivalent, inline-more, raw-entry | 0.8 MiB | `735eaa21a6a5ffb2…` |
| heck | 0.5.0 | MIT OR Apache-2.0 | ano | — | 0.0 MiB | `2304e00983f87ffb…` |
| hermit-abi | 0.5.3 | MIT OR Apache-2.0 | ne (stub) | default | 0.0 MiB | `e17592d60ebacc7d…` |
| ident_case | 1.0.1 | MIT/Apache-2.0 | ano | — | 0.0 MiB | `b9e0384b61958566…` |
| image-webp | 0.2.5 | MIT OR Apache-2.0 | ano | — | 0.4 MiB | `7c8d2831f3eb9706…` |
| indexmap | 2.14.2 | Apache-2.0 OR MIT | ano | default, std | 0.5 MiB | `cc4e190f5d26ca70…` |
| indoc | 2.0.8 | MIT OR Apache-2.0 | ano | — | 0.0 MiB | `a37b2691796cffeb…` |
| inotify | 0.11.5 | ISC | ne (stub) | — | 0.0 MiB | `4cc00ea907cab495…` |
| inotify-sys | 0.1.8 | ISC | ne (stub) | — | 0.0 MiB | `c033f80b2c113cdf…` |
| instability | 0.3.14 | MIT | ano | — | 0.1 MiB | `4c3b5acc1e2fd937…` |
| itertools | 0.14.0 | MIT OR Apache-2.0 | ano | use_alloc, use_std | 0.5 MiB | `2b192c782037fadd…` |
| itertools | 0.15.0 | MIT OR Apache-2.0 | ano | default, use_alloc, use_std | 0.5 MiB | `8b4baf93f58d4425…` |
| itoa | 1.0.19 | MIT OR Apache-2.0 | ano | — | 0.0 MiB | `3bd1574e617a9a6c…` |
| jni-sys | 0.3.1 | MIT OR Apache-2.0 | ne (stub) | default | 0.0 MiB | `41a652e1f9b6e027…` |
| jni-sys | 0.4.1 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `c6377a88cb3910be…` |
| jni-sys-macros | 0.4.1 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `38c0b942f458fe50…` |
| js-sys | 0.3.107 | MIT OR Apache-2.0 | ne (stub) | default, std, unsafe-eval | 0.0 MiB | `8dc09d2154098bbf…` |
| kasuari | 0.4.13 | MIT OR Apache-2.0 | ano | std | 0.1 MiB | `72f14c90e40a6133…` |
| khronos_api | 3.1.0 | Apache-2.0 | ano | — | 6.3 MiB | `e2db585e1d738fc7…` |
| kqueue | 1.2.1 | MIT | ne (stub) | — | 0.0 MiB | `8d763e5b24120b4d…` |
| kqueue-sys | 1.1.2 | MIT | ne (stub) | — | 0.0 MiB | `07293a4e297ac234…` |
| kurbo | 0.13.1 | Apache-2.0 OR MIT | ano | std | 0.6 MiB | `4b60dfc32f652b92…` |
| libc | 0.2.191 | MIT OR Apache-2.0 | ano | default, extra_traits, std | 4.4 MiB | `65cd87c9a6d60536…` |
| libloading | 0.8.9 | ISC | ano | — | 0.1 MiB | `d7c4b02199fee7c5…` |
| libm | 0.2.16 | MIT | ne (stub) | — | 0.0 MiB | `b6d2cec3eae94f9f…` |
| line-clipping | 0.3.8 | MIT OR Apache-2.0 | ano | — | 0.1 MiB | `e752191d037c44ad…` |
| linebender_resource_handle | 0.1.1 | Apache-2.0 OR MIT | ano | std | 0.0 MiB | `d4a5ff6bcca6c486…` |
| linux-raw-sys | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | ano | auxvec, elf, errno, general, if_ether, ioctl, net, netlink, no_std, prctl, system, xdp | 16.2 MiB | `32a66949e030da00…` |
| linux-raw-sys | 0.4.15 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | ano | elf, errno, general, ioctl, no_std, prctl, system | 11.4 MiB | `d26c52dbd32dccf2…` |
| litrs | 1.1.0 | MIT OR Apache-2.0 | ano | — | 0.2 MiB | `02b614978e47ce52…` |
| lock_api | 0.4.14 | MIT OR Apache-2.0 | ano | atomic_usize, default | 0.2 MiB | `224399e74b87b5f3…` |
| log | 0.4.35 | MIT OR Apache-2.0 | ano | alloc, std | 0.2 MiB | `5d15f86d12da44cd…` |
| lru | 0.18.5 | MIT | ano | default, hashbrown | 0.1 MiB | `ef9ac18847474e63…` |
| memchr | 2.8.4 | Unlicense OR MIT | ano | alloc, default, std | 0.6 MiB | `4566d79b1fa17cb1…` |
| memmap2 | 0.9.12 | MIT OR Apache-2.0 | ano | — | 0.2 MiB | `6b0ca1155a9ecc25…` |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 | ano | default, simd, simd-adler32, with-alloc | 0.3 MiB | `b63fbc4a50860e98…` |
| mio | 1.2.5 | MIT | ano | default, log, net, os-ext, os-poll | 0.5 MiB | `20521a903f02b0a5…` |
| ndk | 0.9.0 | MIT OR Apache-2.0 | ne (stub) | default, rwh_06 | 0.0 MiB | `c3f42e7bbe13d351…` |
| ndk-sys | 0.6.0+11769913 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `ee6cda3051665f1f…` |
| nix | 0.32.0 | MIT | jen macOS | fs | 1.7 MiB | `77730ed34f01f499…` |
| nohash-hasher | 0.2.0 | Apache-2.0 OR MIT | ano | default, std | 0.0 MiB | `2bf50223579dc7cd…` |
| nom | 8.0.0 | MIT | ano | alloc, default, std | 0.7 MiB | `df9761775871bdef…` |
| notify | 8.2.2 | CC0-1.0 | jen macOS | fsevent-sys, macos_fsevent, objc2-core-foundation, objc2-core-services | 0.3 MiB | `c41a04a5f59df932…` |
| notify-types | 2.3.1 | MIT OR Apache-2.0 | jen macOS | — | 0.1 MiB | `cbd044e85df3d939…` |
| num-conv | 0.2.2 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `521739c6d2bac4aa…` |
| num-traits | 0.2.19 | MIT OR Apache-2.0 | ano | std | 0.3 MiB | `071dfc062690e90b…` |
| num_enum | 0.7.6 | BSD-3-Clause OR MIT OR Apache-2.0 | ne (stub) | default, std | 0.0 MiB | `5d0bca838442ec21…` |
| num_enum_derive | 0.7.6 | BSD-3-Clause OR MIT OR Apache-2.0 | ne (stub) | proc-macro-crate, std | 0.0 MiB | `680998035259dcfc…` |
| num_threads | 0.1.8 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `cabcc654086861f9…` |
| objc-sys | 0.3.5 | MIT | jen macOS | alloc, std | 0.1 MiB | `cdb91bdd390c7ce1…` |
| objc2 | 0.5.3 | MIT | jen macOS | alloc, default, relax-sign-encoding, std | 0.8 MiB | `19d5490aaf8f1d7c…` |
| objc2 | 0.6.5 | MIT | jen macOS | alloc, default, std | 1.1 MiB | `08849bbd4767dfae…` |
| objc2-app-kit | 0.2.2 | MIT | jen macOS | NSAppearance, NSApplication, NSBitmapImageRep, NSButton, NSColor, NSControl, NSCursor, NSDragging, NSEvent, NSGraphics, NSGraphicsContext, NSImage, NSImageRep, NSMenu, NSMenuItem, NSOpenGLView, NSPasteboard, NSResponder, NSRunningApplication, NSScreen, NSTextInputClient, NSTextInputContext, NSView, NSWindow, NSWindowScripting, NSWindowTabGroup, alloc, bitflags, default, std | 2.9 MiB | `e4e89ad9e3d7d297…` |
| objc2-app-kit | 0.3.2 | Zlib OR Apache-2.0 OR MIT | jen macOS | NSApplication, NSEvent, NSImage, NSOpenGL, NSOpenGLView, NSPasteboard, NSPasteboardItem, NSResponder, NSView, NSWindow, alloc, bitflags, block2, objc2-core-foundation, objc2-core-graphics, std | 4.5 MiB | `d49e936b501e5c5b…` |
| objc2-core-data | 0.2.2 | MIT | ne (stub) | alloc, bitflags, std | 0.0 MiB | `617fbf49e071c178…` |
| objc2-core-foundation | 0.3.2 | Zlib OR Apache-2.0 OR MIT | jen macOS | CFArray, CFAttributedString, CFBase, CFBundle, CFCGTypes, CFCalendar, CFCharacterSet, CFData, CFDate, CFDictionary, CFError, CFFileSecurity, CFLocale, CFMachPort, CFMessagePort, CFRunLoop, CFSet, CFStream, CFString, CFURL, CFUUID, alloc, bitflags, objc2, std | 1.5 MiB | `2a180dd8642fa45c…` |
| objc2-core-graphics | 0.3.2 | Zlib OR Apache-2.0 OR MIT | jen macOS | CGColor, CGColorSpace, CGContext, CGDataProvider, CGDirectDisplay, CGEventTypes, CGFont, CGImage, CGPath, alloc, bitflags, objc2, std | 0.8 MiB | `e022c9d066895efa…` |
| objc2-core-image | 0.2.2 | MIT | ne (stub) | CIColor, CIContext, CIImage, alloc, std | 0.0 MiB | `55260963a527c99f…` |
| objc2-core-services | 0.3.2 | Zlib OR Apache-2.0 OR MIT | jen macOS | FSEvents, alloc, libc, std | 1.0 MiB | `583300ad934cba24…` |
| objc2-encode | 4.1.0 | MIT | jen macOS | alloc, std | 0.1 MiB | `ef25abbcd74fb260…` |
| objc2-foundation | 0.2.2 | MIT | jen macOS | NSArray, NSAttributedString, NSBundle, NSCoder, NSData, NSDate, NSDictionary, NSDistributedNotificationCenter, NSEnumerator, NSError, NSException, NSFileWrapper, NSFormatter, NSGeometry, NSItemProvider, NSKeyValueObserving, NSLocale, NSNotification, NSNull, NSObjCRuntime, NSObject, NSPathUtilities, NSProcessInfo, NSRange, NSRunLoop, NSScriptCommand, NSScriptStandardSuiteCommands, NSSet, NSString, NSThread, NSURL, NSUndoManager, NSUserActivity, NSValue, NSZone, alloc, bitflags, block2, default, dispatch, std | 2.1 MiB | `0ee638a5da379932…` |
| objc2-foundation | 0.3.2 | MIT | jen macOS | NSArray, NSAttributedString, NSBundle, NSCoder, NSData, NSDate, NSDictionary, NSEnumerator, NSError, NSException, NSFileManager, NSFileWrapper, NSGeometry, NSItemProvider, NSKeyValueObserving, NSLocale, NSLock, NSNotification, NSNull, NSObjCRuntime, NSObject, NSRange, NSSet, NSString, NSThread, NSURL, NSUndoManager, NSUserActivity, NSValue, alloc, bitflags, objc2-core-foundation, std | 2.9 MiB | `e3e0adef53c21f88…` |
| objc2-io-surface | 0.3.2 | Zlib OR Apache-2.0 OR MIT | ne (stub) | IOSurfaceRef, bitflags, objc2 | 0.0 MiB | `180788110936d59b…` |
| objc2-metal | 0.2.2 | MIT | ne (stub) | MTLCommandQueue, MTLDevice, MTLResource, MTLTexture, alloc, bitflags, std | 0.0 MiB | `dd0cba1276f60239…` |
| objc2-quartz-core | 0.2.2 | MIT | ne (stub) | CALayer, alloc, bitflags, std | 0.0 MiB | `e42bee7bff906b14…` |
| objc2-quartz-core | 0.3.2 | Zlib OR Apache-2.0 OR MIT | jen macOS | CALayer, CATransaction, alloc, bitflags, objc2-core-foundation, std | 0.3 MiB | `96c1358452b371bf…` |
| once_cell | 1.21.4 | MIT OR Apache-2.0 | ano | alloc, default, race, std | 0.1 MiB | `9f7c3e4beb33f85d…` |
| os_pipe | 1.2.4 | MIT | ano | io_safety | 0.0 MiB | `54a351c59c9045df…` |
| owned_ttf_parser | 0.25.1 | Apache-2.0 | ano | apple-layout, default, glyph-names, gvar-alloc, opentype-layout, std, variable-fonts | 0.0 MiB | `36820e9051aca101…` |
| palette | 0.7.7 | MIT OR Apache-2.0 | ne (stub) | alloc, libm, std | 0.0 MiB | `ddeed8580d347d2a…` |
| palette_derive | 0.7.7 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `88537020289b719d…` |
| palette_math | 0.7.7 | MIT OR Apache-2.0 | ne (stub) | alloc, libm, std | 0.0 MiB | `6e6eb142958d6433…` |
| parking_lot | 0.12.5 | MIT OR Apache-2.0 | ano | default | 0.2 MiB | `93857453250e3077…` |
| parking_lot_core | 0.9.12 | MIT OR Apache-2.0 | ano | — | 0.1 MiB | `2621685985a2ebf1…` |
| peniko | 0.6.1 | Apache-2.0 OR MIT | ano | bytemuck, std | 0.1 MiB | `839c8299360d2e99…` |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 | ano | alloc, default, std | 0.0 MiB | `9b4f627cb1b25917…` |
| petgraph | 0.8.3 | MIT OR Apache-2.0 | ano | — | 1.4 MiB | `8701b58ea97060d5…` |
| pin-project-lite | 0.2.19 | Apache-2.0 OR MIT | ano | — | 0.1 MiB | `f120c8d5021b34ab…` |
| pkg-config | 0.3.34 | MIT OR Apache-2.0 | ano | — | 0.1 MiB | `f6b464fbc74e149a…` |
| polling | 3.12.0 | Apache-2.0 OR MIT | ano | — | 0.2 MiB | `7ef68681b8567f89…` |
| polycool | 0.4.0 | MIT OR Apache-2.0 | ano | std | 0.1 MiB | `50596ddc09eb5ad5…` |
| portable-atomic | 1.15.0 | Apache-2.0 OR MIT | ne (stub) | require-cas, std | 0.0 MiB | `05c8b63e8d9609db…` |
| powerfmt | 0.2.1 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `4a6394b9e965e73d…` |
| proc-macro-crate | 3.5.0 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `e67ba7e9b2b56446…` |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | ano | default, proc-macro | 0.2 MiB | `985e7ec9bb745e6c…` |
| profiling | 1.0.18 | MIT OR Apache-2.0 | ano | — | 0.0 MiB | `3d595e54a326bc53…` |
| qrcode | 0.15.0 | MIT OR Apache-2.0 | ano | — | 0.3 MiB | `ace1a365f5500429…` |
| quick-error | 2.0.1 | MIT/Apache-2.0 | ano | — | 0.1 MiB | `a993555f31e5a609…` |
| quick-xml | 0.41.0 | MIT | ano | default | 1.3 MiB | `e660451e55124f79…` |
| quote | 1.0.47 | MIT OR Apache-2.0 | ano | default, proc-macro | 0.1 MiB | `1fbf4db142a473a8…` |
| r-efi | 7.2.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | ne (stub) | — | 0.0 MiB | `985ede7b27e96936…` |
| ratatui | 0.30.2 | MIT | ano | crossterm, std | 0.2 MiB | `3274ba0a2c5e1bca…` |
| ratatui-core | 0.1.2 | MIT | ano | default, std, underline-color | 1.0 MiB | `cbb175c433c8e28a…` |
| ratatui-crossterm | 0.1.2 | MIT | ano | crossterm_0_29, default, underline-color | 0.1 MiB | `567584a3b0e6a820…` |
| ratatui-widgets | 0.3.2 | MIT | ano | std | 1.1 MiB | `66e3d19bcc9130ca…` |
| raw-window-handle | 0.6.2 | MIT OR Apache-2.0 OR Zlib | ano | alloc, std | 0.1 MiB | `20675572f6f24e9e…` |
| read-fonts | 0.41.0 | MIT OR Apache-2.0 | ano | experimental_font_api, std | 3.6 MiB | `046a7d674daf4598…` |
| redox_syscall | 0.5.18 | MIT | ne (stub) | default, userspace | 0.0 MiB | `ed2bf2547551a705…` |
| regex | 1.13.2 | MIT OR Apache-2.0 | ano | std, unicode, unicode-age, unicode-bool, unicode-case, unicode-gencat, unicode-perl, unicode-script, unicode-segment | 0.7 MiB | `9807af0e638c12e7…` |
| regex-automata | 0.4.19 | MIT OR Apache-2.0 | ano | alloc, meta, nfa-pikevm, nfa-thompson, std, syntax, unicode, unicode-age, unicode-bool, unicode-case, unicode-gencat, unicode-perl, unicode-script, unicode-segment, unicode-word-boundary | 2.5 MiB | `41d60ef07df45750…` |
| regex-syntax | 0.8.12 | MIT OR Apache-2.0 | ano | std, unicode, unicode-age, unicode-bool, unicode-case, unicode-gencat, unicode-perl, unicode-script, unicode-segment | 1.6 MiB | `d902046e6a28a1e4…` |
| rustc_version | 0.4.1 | MIT OR Apache-2.0 | ano | — | 0.0 MiB | `cfcb3a22ef46e85b…` |
| rustix | 0.38.44 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | ano | alloc, default, event, fs, libc-extra-traits, pipe, process, shm, std, system, thread, use-libc-auxv | 2.1 MiB | `fdb5bc1ae2baa591…` |
| rustix | 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | ano | alloc, default, event, fs, mm, net, pipe, process, pty, shm, std, stdio, system, termios, time | 2.3 MiB | `e5e76742e5294153…` |
| rustversion | 1.0.23 | MIT OR Apache-2.0 | ano | — | 0.1 MiB | `cf54715a573b99ac…` |
| ryu | 1.0.23 | Apache-2.0 OR BSL-1.0 | ano | — | 0.1 MiB | `9774ba4a74de5f7b…` |
| same-file | 1.0.6 | Unlicense/MIT | jen macOS | — | 0.0 MiB | `93fc1dc3aaa9bfed…` |
| scoped-tls | 1.0.1 | MIT/Apache-2.0 | ano | — | 0.0 MiB | `e1cf6437eb19a8f4…` |
| scopeguard | 1.2.0 | MIT OR Apache-2.0 | ano | — | 0.0 MiB | `94143f37725109f9…` |
| sctk-adwaita | 0.10.1 | MIT | ano | ab_glyph, memmap2 | 0.1 MiB | `b6277f0217056f77…` |
| self_cell | 1.3.0 | Apache-2.0 OR GPL-2.0-only | ano | — | 0.1 MiB | `2ab42ca02749e120…` |
| semver | 1.0.28 | MIT OR Apache-2.0 | ano | default, std | 0.1 MiB | `8a7852d02fc84898…` |
| serde | 1.0.230 | MIT OR Apache-2.0 | ano | default, derive, serde_derive, std | 0.5 MiB | `8437a8b4601ee770…` |
| serde_core | 1.0.230 | MIT OR Apache-2.0 | ano | alloc, result, std | 0.4 MiB | `10d1b8f4d9b0d838…` |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 | ano | default | 0.3 MiB | `b0ae7ca74a3d1f19…` |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | ano | default, std | 0.6 MiB | `debc07d7854b58df…` |
| shlex | 2.0.1 | MIT OR Apache-2.0 | ano | default, std | 0.1 MiB | `f8fadd59c855ef20…` |
| signal-hook | 0.3.18 | Apache-2.0/MIT | ano | channel, default, iterator | 0.1 MiB | `d881a16cf4426aa5…` |
| signal-hook-mio | 0.2.5 | MIT OR Apache-2.0 | ano | mio-1_0, support-v1_0 | 0.0 MiB | `b75a19a7a740b25b…` |
| signal-hook-registry | 1.4.9 | MIT OR Apache-2.0 | ano | — | 0.1 MiB | `e8688983a5d291cd…` |
| simd-adler32 | 0.3.10 | MIT | ano | — | 0.1 MiB | `3a219298ac11a56e…` |
| skrifa | 0.44.0 | MIT OR Apache-2.0 | ano | autohint_shaping, std | 1.4 MiB | `819ab7d62b1d3e72…` |
| slab | 0.4.12 | MIT | ano | default, std | 0.1 MiB | `0c790de23124f9ab…` |
| slotmap | 1.1.1 | Zlib | ne (stub) | default, std | 0.0 MiB | `bdd58c3c93c3d278…` |
| smallvec | 1.16.6 | MIT OR Apache-2.0 | ano | const_generics, const_new, union | 0.1 MiB | `3244542535d5de95…` |
| smithay-client-toolkit | 0.19.2 | MIT | ano | calloop, calloop-wayland-source | 0.5 MiB | `3457dea1f0eb631b…` |
| smithay-clipboard | 0.7.2 | MIT | ano | default, dlopen | 0.1 MiB | `cc8216eec463674a…` |
| smol_str | 0.2.2 | MIT OR Apache-2.0 | ano | default, std | 0.0 MiB | `dd538fb6910ac109…` |
| softbuffer | 0.4.8 | MIT OR Apache-2.0 | ano | as-raw-xcb-connection, bytemuck, fastrand, memmap2, rustix, tiny-xlib, wayland, wayland-backend, wayland-client, wayland-dlopen, wayland-sys, x11, x11-dlopen, x11rb | 0.2 MiB | `aac18da81ebbf051…` |
| static_assertions | 1.1.0 | MIT OR Apache-2.0 | ano | — | 0.1 MiB | `a2eb9349b6444b32…` |
| strength_reduce | 0.2.4 | MIT OR Apache-2.0 | ano | — | 0.1 MiB | `fe895eb47f22e2dd…` |
| strict-num | 0.1.1 | MIT | ano | — | 0.0 MiB | `6637bab7722d379c…` |
| strsim | 0.11.1 | MIT | ano | — | 0.0 MiB | `7da8b5736845d9f2…` |
| strum | 0.28.0 | MIT | ano | derive, std, strum_macros | 0.0 MiB | `9628de9b8791db39…` |
| strum_macros | 0.28.0 | MIT | ano | — | 0.1 MiB | `ab85eea0270ee175…` |
| syn | 2.0.119 | MIT OR Apache-2.0 | ano | clone-impls, default, derive, extra-traits, full, parsing, printing, proc-macro, visit | 1.7 MiB | `872831b642d1a079…` |
| syn | 3.0.10 | MIT OR Apache-2.0 | ano | clone-impls, default, derive, extra-traits, full, parsing, printing, proc-macro, visit, visit-mut | 1.8 MiB | `4ae9ccbea3a7b0b0…` |
| thiserror | 1.0.69 | MIT OR Apache-2.0 | ano | — | 0.0 MiB | `b6aaf5339b578ea8…` |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | ano | default, std | 0.1 MiB | `09e52cb86a36cede…` |
| thiserror-impl | 1.0.69 | MIT OR Apache-2.0 | ano | — | 0.1 MiB | `4fee6c4efc90059e…` |
| thiserror-impl | 2.0.21 | MIT OR Apache-2.0 | ano | — | 0.1 MiB | `fe5197923287db20…` |
| time | 0.3.55 | MIT OR Apache-2.0 | ne (stub) | alloc, local-offset, std | 0.0 MiB | `cdb87b95ec50ddfa…` |
| time-core | 0.1.9 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `9e1c906769ad99c8…` |
| tiny-skia | 0.11.4 | BSD-3-Clause | ano | simd, std | 0.5 MiB | `83d13394d44dae32…` |
| tiny-skia-path | 0.11.4 | BSD-3-Clause | ano | std | 0.2 MiB | `9c9e7fc0c2e86a30…` |
| tiny-xlib | 0.2.5 | MIT OR Apache-2.0 OR Zlib | ano | default, dlopen, libloading, tracing | 0.1 MiB | `a90a0ca3ee6a69f2…` |
| toml_datetime | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 | ne (stub) | alloc, default, std | 0.0 MiB | `173f25c883cd2176…` |
| toml_edit | 0.25.21+spec-1.1.0 | MIT OR Apache-2.0 | ne (stub) | parse | 0.0 MiB | `88497dab46de5bf3…` |
| toml_parser | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 | ne (stub) | alloc, default, std | 0.0 MiB | `0bb28d6e049a9766…` |
| tracing | 0.1.44 | MIT | ano | — | 9.2 MiB | `63e71662fa4b2a2c…` |
| tracing-core | 0.1.36 | MIT | ano | — | 0.2 MiB | `db97caf9d906fbde…` |
| tree_magic_mini | 3.2.2 | MIT | ano | — | 0.0 MiB | `b8765b90061cba6c…` |
| ttf-parser | 0.25.1 | MIT OR Apache-2.0 | ano | apple-layout, glyph-names, gvar-alloc, opentype-layout, std, variable-fonts | 0.8 MiB | `d2df906b07856748…` |
| typed-path | 0.13.0 | MIT OR Apache-2.0 | ano | — | 0.7 MiB | `9ce898823d8cd0f0…` |
| unicode-bidi | 0.3.18 | MIT OR Apache-2.0 | ano | hardcoded-data, std | 0.3 MiB | `5c1cb5db39152898…` |
| unicode-general-category | 1.1.0 | Apache-2.0 | ano | — | 0.2 MiB | `0b993bddc193ae5b…` |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | ano | — | 0.1 MiB | `a2c754d6c33795a1…` |
| unicode-properties | 0.1.5 | (MIT OR Apache-2.0) AND Unicode-3.0 | ano | emoji | 0.3 MiB | `993ad287eb20e8ba…` |
| unicode-segmentation | 1.14.0 | MIT OR Apache-2.0 | ano | — | 0.4 MiB | `8d309bcbf7a8c8c9…` |
| unicode-truncate | 2.0.1 | MIT OR Apache-2.0 | ano | std | 0.1 MiB | `16b380a1238663e5…` |
| unicode-width | 0.2.3 | MIT OR Apache-2.0 | ano | cjk, default | 1.5 MiB | `ca71847187699205…` |
| uuid | 1.29.3 | Apache-2.0 OR MIT | ano | — | 0.4 MiB | `3c14b15dffa2f4bd…` |
| vello_common | 0.2.0 | Apache-2.0 OR MIT | ano | std | 0.5 MiB | `bbb2141a2bca6e6d…` |
| vello_cpu | 0.2.0 | Apache-2.0 OR MIT | ano | f32_pipeline, std, u8_pipeline | 0.5 MiB | `ace506ca41454896…` |
| version_check | 0.9.5 | MIT/Apache-2.0 | ano | — | 0.1 MiB | `0b928f33d975fc6a…` |
| vt100 | 0.18.1 | MIT | ano | default, std | 0.2 MiB | `eb05cdd19ae8707b…` |
| vte | 0.15.0 | Apache-2.0 OR MIT | ano | std | 0.3 MiB | `a5924018406ce006…` |
| walkdir | 2.5.1 | Unlicense/MIT | jen macOS | — | 0.1 MiB | `b42e295b7452c460…` |
| wasi | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | ne (stub) | default, std | 0.0 MiB | `ccf3ec651a847eb0…` |
| wasm-bindgen | 0.2.130 | MIT OR Apache-2.0 | ne (stub) | default, std | 0.0 MiB | `a0181c14ddd6c7b8…` |
| wasm-bindgen-macro | 0.2.130 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `6e931a02a39abdbf…` |
| wasm-bindgen-macro-support | 0.2.130 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `2ca4b54280e455bd…` |
| wasm-bindgen-shared | 0.2.130 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `3b1f9c3798725016…` |
| wayland-backend | 0.3.17 | MIT | ano | client_system, dlopen | 0.4 MiB | `38a91b4eaddff87b…` |
| wayland-client | 0.31.15 | MIT | ano | — | 0.3 MiB | `e3c36a0f861ad76d…` |
| wayland-csd-frame | 0.3.0 | MIT | ano | — | 0.0 MiB | `625c5029dbd43d25…` |
| wayland-cursor | 0.31.14 | MIT | ano | — | 0.0 MiB | `4a52d18780be9b13…` |
| wayland-protocols | 0.32.13 | MIT | ano | client, staging, unstable, wayland-client | 0.8 MiB | `23d0c813de3daa2e…` |
| wayland-protocols-wlr | 0.3.12 | MIT | ano | client, wayland-client | 0.1 MiB | `eb04e52f7836d7c7…` |
| wayland-scanner | 0.31.11 | MIT | ano | — | 0.1 MiB | `338e30461b3a2b67…` |
| wayland-sys | 0.31.11 | MIT | ano | client, dlopen, egl, once_cell | 0.0 MiB | `d8eab23fefc9e41f…` |
| web-sys | 0.3.107 | MIT OR Apache-2.0 | ne (stub) | AngleInstancedArrays, CanvasRenderingContext2d, Document, Element, EventTarget, ExtBlendMinmax, ExtColorBufferFloat, ExtColorBufferHalfFloat, ExtDisjointTimerQuery, ExtFragDepth, ExtSRgb, ExtShaderTextureLod, ExtTextureFilterAnisotropic, HtmlCanvasElement, HtmlElement, HtmlImageElement, HtmlMediaElement, HtmlVideoElement, ImageBitmap, ImageData, Node, OesElementIndexUint, OesStandardDerivatives, OesTextureFloat, OesTextureFloatLinear, OesTextureHalfFloat, OesTextureHalfFloatLinear, OesVertexArrayObject, OffscreenCanvas, OffscreenCanvasRenderingContext2d, OvrMultiview2, VideoFrame, WebGl2RenderingContext, WebGlActiveInfo, WebGlBuffer, WebGlFramebuffer, WebGlProgram, WebGlQuery, WebGlRenderbuffer, WebGlRenderingContext, WebGlSampler, WebGlShader, WebGlShaderPrecisionFormat, WebGlSync, WebGlTexture, WebGlTransformFeedback, WebGlUniformLocation, WebGlVertexArrayObject, WebglColorBufferFloat, WebglCompressedTextureAstc, WebglCompressedTextureEtc, WebglCompressedTextureEtc1, WebglCompressedTexturePvrtc, WebglCompressedTextureS3tc, WebglCompressedTextureS3tcSrgb, WebglDebugRendererInfo, WebglDebugShaders, WebglDepthTexture, WebglDrawBuffers, WebglLoseContext, Window, default, std | 0.1 MiB | `d7d179596ff5ec0f…` |
| web-time | 1.1.0 | MIT OR Apache-2.0 | ano | — | 0.1 MiB | `5a6580f308b1fad9…` |
| winapi | 0.3.9 | MIT/Apache-2.0 | jen Windows | consoleapi, handleapi, impl-default, processenv, synchapi, winbase, winerror, winuser | 6.7 MiB | `5c839a674fcd7a98…` |
| winapi-i686-pc-windows-gnu | 0.4.0 | MIT/Apache-2.0 | ne (stub) | — | 0.0 MiB | `ac3b87c63620426d…` |
| winapi-util | 0.1.11 | Unlicense OR MIT | ne (stub) | — | 0.0 MiB | `c2a7b1c03c876122…` |
| winapi-x86_64-pc-windows-gnu | 0.4.0 | MIT/Apache-2.0 | ne (stub) | — | 0.0 MiB | `712e227841d057c1…` |
| windows-link | 0.101.0 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `f4e57b2aae53a240…` |
| windows-link | 0.2.1 | MIT OR Apache-2.0 | jen Windows | — | 0.0 MiB | `f0805222e57f7521…` |
| windows-sys | 0.101.0 | MIT OR Apache-2.0 | ne (stub) | Wdk, Wdk_Foundation, Wdk_Storage, Wdk_Storage_FileSystem, Win32, Win32_Foundation, Win32_Networking, Win32_Networking_WinSock, Win32_Security, Win32_Storage, Win32_Storage_FileSystem, Win32_System, Win32_System_IO, Win32_System_LibraryLoader, Win32_System_Pipes, Win32_System_Threading, Win32_System_WindowsProgramming, default | 0.0 MiB | `eed2df9f5f458664…` |
| windows-sys | 0.52.0 | MIT OR Apache-2.0 | jen Windows | Win32, Win32_Foundation, Win32_Graphics, Win32_Graphics_Gdi, default | 20.6 MiB | `282be5f36a8ce781…` |
| windows-sys | 0.59.0 | MIT OR Apache-2.0 | ne (stub) | Win32, Win32_Foundation, Win32_NetworkManagement, Win32_NetworkManagement_IpHelper, Win32_Networking, Win32_Networking_WinSock, Win32_System, Win32_System_Threading, default | 0.0 MiB | `1e38bc4d79ed67fd…` |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 | jen Windows | Wdk, Wdk_Foundation, Wdk_Storage, Wdk_Storage_FileSystem, Wdk_System, Wdk_System_IO, Win32, Win32_Foundation, Win32_Graphics, Win32_Graphics_Gdi, Win32_Networking, Win32_Networking_WinSock, Win32_Security, Win32_Security_Authorization, Win32_Storage, Win32_Storage_FileSystem, Win32_System, Win32_System_Console, Win32_System_DataExchange, Win32_System_Diagnostics, Win32_System_Diagnostics_Debug, Win32_System_IO, Win32_System_Ioctl, Win32_System_Memory, Win32_System_Ole, Win32_System_Pipes, Win32_System_SystemInformation, Win32_System_Threading, Win32_System_WindowsProgramming, Win32_UI, Win32_UI_Shell, Win32_UI_WindowsAndMessaging, default | 17.4 MiB | `ae137229bcbd6cdf…` |
| windows-targets | 0.52.6 | MIT OR Apache-2.0 | jen Windows | — | 0.0 MiB | `9b724f72796e036a…` |
| windows_aarch64_gnullvm | 0.52.6 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `32a4622180e7a0ec…` |
| windows_aarch64_msvc | 0.52.6 | MIT OR Apache-2.0 | ne | — | 5.0 MiB | `09ec2a7bb152e225…` |
| windows_i686_gnu | 0.52.6 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `8e9b5ad5ab802e97…` |
| windows_i686_gnullvm | 0.52.6 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `0eee52d38c090b3c…` |
| windows_i686_msvc | 0.52.6 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `240948bc05c5e7c6…` |
| windows_x86_64_gnu | 0.52.6 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `147a5c80aabfbf0c…` |
| windows_x86_64_gnullvm | 0.52.6 | MIT OR Apache-2.0 | ne (stub) | — | 0.0 MiB | `24d5b23dc4174126…` |
| windows_x86_64_msvc | 0.52.6 | MIT OR Apache-2.0 | jen Windows | — | 5.0 MiB | `589f6da84c646204…` |
| winnow | 1.0.5 | MIT | ne (stub) | alloc, ascii, binary, default, parser, std | 0.0 MiB | `8c3b93199df0ab87…` |
| wl-clipboard-rs | 0.9.5 | MIT OR Apache-2.0 | ano | — | 0.2 MiB | `959c7ac3b8afde86…` |
| x11-dl | 2.21.0 | MIT | ano | — | 0.4 MiB | `38735924fedd5314…` |
| x11rb | 0.13.2 | MIT OR Apache-2.0 | ano | allow-unsafe-code, as-raw-xcb-connection, dl-libxcb, libc, libloading, once_cell, randr, render, resource_manager, shape, shm, xfixes, xinput, xkb | 1.1 MiB | `9993aa5be5a26815…` |
| x11rb-protocol | 0.13.2 | MIT OR Apache-2.0 | ano | randr, render, resource_manager, shape, shm, std, xfixes, xinput, xkb | 5.4 MiB | `ea6fc2961e4ef194…` |
| xcursor | 0.3.12 | MIT | ano | — | 0.0 MiB | `083a6e8d274c0502…` |
| xkbcommon-dl | 0.4.2 | MIT | ano | x11 | 0.0 MiB | `d039de8032a9a885…` |
| xkeysym | 0.2.1 | MIT OR Apache-2.0 OR Zlib | ano | — | 0.7 MiB | `b9cc00251562a284…` |
| xml-rs | 0.8.29 | MIT | ano | — | 0.2 MiB | `e450f9b2ed1dff33…` |
| zerocopy | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | ano | simd | 1.4 MiB | `cba8a86aee14fc8c…` |
| zerocopy-derive | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | ne (stub) | — | 0.0 MiB | `f89bca3b96ceb3cf…` |
| zeroize | 1.9.2 | Apache-2.0 OR MIT | ano | alloc, default, derive, zeroize_derive | 0.1 MiB | `85ccff8a4805aba1…` |
| zeroize_derive | 1.5.0 | Apache-2.0 OR MIT | ano | — | 0.0 MiB | `3c50655cbb0fe3fc…` |
| zip | 9.9.0 | MIT | ano | _deflate-any, deflate-flate2 | 1.2 MiB | `07db37dec4a7c468…` |
| zmij | 1.0.23 | MIT | ano | — | 0.1 MiB | `29666d0abbfad1e3…` |
| zune-core | 0.5.4 | MIT OR Apache-2.0 OR Zlib | ano | std | 0.1 MiB | `c1a65ee146f41cb4…` |
| zune-jpeg | 0.5.15 | MIT OR Apache-2.0 OR Zlib | ano | std, x86 | 0.4 MiB | `27bc9d5b815bc103…` |

SHA-256 stromu `vendor/`: `8f23decead66bba686623893a75204a13dd875714d958941a1da955fb45f58aa`

## Historie aktualizací

| Datum | Změna | Ověření |
|---|---|---|
| 2026-12-10 | Počáteční snapshot (FC.00b) | offline build v izolované síti, verify-vendor |
| 2026-12-10 | FC.05: `zip` 9.9.0 (už ve vendoru přes fc-zip) jako přímá závislost `filecraft-vfs` — pack a přepis ZIPu (D-27); `third_party/patches/zip/0001-entry-meta.patch` (`SeekableArchive::entry_meta`). Žádný nový balík, Cargo.lock beze změny verzí. | offline build, verify-vendor |
| 2026-12-10 | FC.06: `regex` 1.13.2 (+ `regex-automata` 0.4.19, `regex-syntax` 0.8.12; `aho-corasick` 1.1.5 jen stub) pro volbu RegEx v Multi-Rename, `default-features = false`, `std` + `unicode` (D-30, schváleno uživatelem). Cargo.lock: jen přidané balíky, ostatní beze změny. | `cargo vendor --locked`, prune, verify-vendor, offline build |
| 2026-12-10 | FC.06b: `ratatui` 0.30.2 (MIT, MSRV 1.88) s `default-features = false`, jen feature `crossterm` → `ratatui-core` 0.1.2, `ratatui-widgets` 0.3.2, `ratatui-crossterm` 0.1.2, `crossterm` 0.29.0 (MIT; používá se jen přes `ratatui::crossterm`, jediná kopie) a jejich závislosti (D-28, schváleno uživatelem). Na Linuxu se nově sestavuje 38 balíků (mj. `mio`, `signal-hook*`, `unicode-width`, `unicode-truncate`, `compact_str`, `kasuari`, `lru`, `strum`, `itertools` 0.14, proc-macra `darling`, `derive_more`, `instability`, `indoc`); `rustix` 1.1.6 sdílený se zbytkem grafu (+ features `stdio`, `termios`). Nová duplicita: `itertools` 0.14 (ratatui) vedle 0.15 (egui). `errno` 0.3.15 už není stub (potřebuje ho `signal-hook-registry`). Cargo.lock: 56 přidaných balíků, žádná existující verze se nezměnila. Vendor 109.7 → 118.6 MiB (+8.9 MiB, z toho 16 nových stubů jiných platforem/vypnutých features). Licence MIT, MIT OR Apache-2.0, Apache-2.0 OR BSL-1.0 (`ryu`); MPL-only žádná. Zkušební binárka s jedním ratatui oknem: 0.8 MB (0.63 MB po strip). `xtask layers`: ratatui/crossterm dál zakázané v core balíčcích. | `cargo vendor --locked`, prune, verify-vendor, offline build `--locked`, `cargo xtask layers` |
| 2026-12-15 | G.0R krok 3a2 (D-42 c): `image-webp` 0.2.5 (MIT OR Apache-2.0; + `byteorder-lite` 0.1.0, `quick-error` 2.0.1) a `zune-jpeg` 0.5.15 (MIT OR Apache-2.0 OR Zlib; `default-features = false`, `std` + `x86`; + `zune-core` 0.5.4) pro F3 prohlížeč obrázků: WebP (ztrátový, bezeztrátový, animovaný) a plný JPEG včetně progresivního; jen `filecraft-thumbs`, schváleno uživatelem 2026-12-15. Cargo.lock: 5 přidaných balíků, žádná existující verze se nezměnila. Vendor +1.4 MiB. Pinned toolchain 1.95.0 se v této relaci nedal stáhnout, `cargo vendor` a build běžely se `stable`. | `cargo vendor --locked`, prune, verify-vendor PASS, offline build |
| 2026-12-19 | T1 vestavěný terminál (D-48): `vt100` 0.18.1 (MIT) a jeho `vte` 0.15.0 (Apache-2.0 OR MIT; uvnitř `unsafe`) jen v `filecraft-terminal`; `rustix` nově s features `pty`, `termios`, `stdio` v tomtéž crate. Schváleno uživatelem 2026-12-19. Cargo.lock: 2 přidané balíky, žádná existující verze se nezměnila. | `cargo vendor --locked`, prune, verify-vendor PASS, offline build |
