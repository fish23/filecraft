# FileCraft — REPORT.md

## FC.00b — izolace závislostí a kostra workspace (2026-12-10)

- Commit: žádný (strom připraven, commit čeká na schválení uživatelem).
- Prostředí: Linux 6.18 x86_64, 2 CPU, rustc **1.97.0** (pinovaný 1.95.0 nešel v ověřovacím prostředí stáhnout → MSRV NOT RUN).
- Aplikační kód: žádný. Crates FileCraftu jsou prázdné kostry (`lib.rs`/`main.rs` jen s doc komentářem).

### Akceptační příkazy (SPEC §1.4.5) pod `unshare -rn`, `CARGO_HOME` prázdný

| Příkaz | Exit | Čas | Výsledek |
|---|---|---|---|
| `cargo build --workspace --locked --offline` | 0 | 88 s | Finished |
| `cargo build --workspace --release --locked --offline` | 0 | 190 s | Finished |
| `cargo test --workspace --locked --offline` | 0 | 1 s | 19× `test result: ok`, 0 testů (kostra) |
| `cargo test --workspace --release --locked --offline` | 0 | 1 s | 19× `test result: ok`, 0 testů (kostra) |
| `cargo tree --workspace --locked --offline` | 0 | <1 s | OK |

Síťová izolace ověřena: `curl https://crates.io` v namespace selhal.

### Další brány

| Kontrola | Výsledek |
|---|---|
| `cargo fmt -- --check` | PASS |
| `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` | PASS |
| `scripts/verify-vendor.sh` | PASS: 432 souborů dle ORIGIN.md, 213 balíků Cargo.lock ↔ vendor, licence 237 balíků OK, MPL-only 0 |
| verify-vendor negativní test (změněný `third_party/egui/src/lib.rs`) | FAIL podle očekávání |
| Reprodukovatelnost vyzobání (2. běh harvest) | bajtově shodný strom |
| Jádro bez GUI crates (`cargo tree`, FC-ARC-01/10) | PASS pro model, platform, vfs, ops, engine, mcp, cli, tests |
| `scripts/bootstrap.sh` | MISS Rust 1.95.0 (správně hlášeno), runtime knihovny jen varování |

### Velikosti

| Část | Velikost |
|---|---|
| `third_party/` | 6,8 MiB |
| `dormant/` | 0,7 MiB |
| `vendor/` | **105 MiB** po ořezu (c): 213 balíků, z toho 60 stubů; před ořezem 273 MiB |
| Graf celkem | 237 balíků (dříve 529 s celými Craft knihovnami) |

### NOT RUN / BLOCKED

- MSRV 1.95.0 — toolchain nelze stáhnout (static.rust-lang.org blokován). NOT RUN.
- Spuštění okna (X11/Wayland, GL i CPU renderer) — žádný aplikační kód. NOT RUN.
- Windows/macOS — TODO (D-10).

### Známé problémy / k rozhodnutí

- Tranzitivní duplicity `rustix`, `thiserror`, `hashbrown`, `syn` (SPEC §1.6 B5).
- `cargo fmt --all` prochází i `third_party/`; DoD proto používá `cargo fmt -- --check`.
- `update-vendor.sh harvest softrender` potřebuje `.crate` v cache Cargo (zdrojem je balík z crates.io, ne git).

### Ořez vendoru, varianta (c) (2026-12-10, D-15)

`scripts/prune_vendor.py`: 60 stubů, 119 adresářů tests/benches/examples odebráno, 273,3 → 104,9 MiB. Opakované ověření od čistého `target/` pod `unshare -rn` s prázdným `CARGO_HOME`:

| Příkaz | Exit | Čas |
|---|---|---|
| `cargo build --workspace --locked --offline` | 0 | 89 s |
| `cargo build --workspace --release --locked --offline` | 0 | 184 s |
| `cargo test --workspace --locked --offline` | 0 | 1 s (0 testů) |
| `cargo test --workspace --release --locked --offline` | 0 | <1 s (0 testů) |
| `cargo tree --workspace --locked --offline` | 0 | 1 s |
| `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` | 0 | 33 s |
| `cargo fmt -- --check` | 0 | — |
| `scripts/verify-vendor.sh` | PASS (60 stubů, žádný nepoužitý na Linuxu) | — |
