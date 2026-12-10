# FileCraft — HANDOFF

Stav k 2026-12-10, větev **`fc-00`** (hlavní; `draft` je v ní celá obsažená a dál se nepoužívá).
Normativní obsah: `SPEC.md` (rozhodnutí §0.1, poslední D-32), postup `ROADMAP.md`, skutečné výsledky `REPORT.md`, RED/GREEN záznamy `docs/tdd/`.

## Kde jsme

- FC.01–FC.06 hotové, **FC.06a (ADDON Access Policy) hotové včetně release blockeru** — všechny zápisy jdou přes handle adresářů pod připnutým rootem.
- Probíhá **revize kódu (D-32)**, kroky 1–3 hotové, krok 4 zbývá:

| Krok | Obsah | Commity (RED → GREEN) |
|---|---|---|
| 1 | B1 FIFO nezamrzne (jediné neblokující otevírání obsahu), B2 přímý zápis, B4 pravdivý Partial u přesunu, B5 ne-UTF-8 jména, fmt | `1f4add7` → `888d263`, `7e7c918` |
| 2 | P1 I/O relativní k handle pro neomezený i omezený režim, omezení mountů ze startu, P4 jediný validátor (automatizace = `AccessPolicy`), B3, B8, B11, `cargo xtask fs-audit`, stres test, testy jako `nobody`, mounty v `unshare` | `10bbc91` → `d742477` |
| 3 | P3 typované schéma parametrů + validátor před handlerem (B10), P2 strukturované `subject`/`source` na hranici (B6, B9) | `05b092b` → `afe88e8` |
| **4** | **P8: neutrální frontend vrstva** — keymap (klávesa → příkaz) a stavy dialogů (kolize, potvrzení, Multi-Rename, rychlé hledání, hotlist) z `crates/ui-egui/src/app.rs` (2180 řádků) do sdíleného crate, test parity v headless harnessu | — |

Potom **FC.06b TUI** (`ratatui` + `crossterm` schválené D-28; na začátku audit verzí/licencí/velikosti a vendor).

## Pracovní pravidla

- D-12: před každým krokem, který není výslovně odsouhlasený, zastavit a zeptat se.
- Striktní TDD: RED testy v samostatném commitu, výstupy do `docs/tdd/`, pak GREEN. Neoslabovat dřívější testy; každou změnu očekávání zdůvodnit v REPORT.
- Nespustitelné = NOT RUN/BLOCKED, nikdy PASS.
- Žádná nová závislost bez schválení (testkit používá jen `rustix`, který už je v grafu).

## Sestavení a brány

Pinovaný Rust 1.95.0 v tomto prostředí nejde stáhnout → vše běží na **stable 1.97** (`RUSTUP_TOOLCHAIN=stable`), MSRV NOT RUN (zapsáno v REPORT, uživatel ví).

```sh
export RUSTUP_TOOLCHAIN=stable
cargo fmt -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline            # 301 passed / 0 failed / 7 ignored
cargo test --workspace --release --locked --offline  # totéž
cargo xtask layers
cargo xtask fs-audit        # v ops/vfs/engine/ui-egui žádné cestové FS volání bez `// fs-audit: allow (…)`
scripts/verify-vendor.sh
scripts/gui-smoke.sh target/release/filecraft   # Xvfb + Mesa, 6/6
```

Součty testů jsou součty řádků `test result` včetně dětských procesů (crash, mount, `nobody`).

## Architektura, kterou je dobré znát (z revize)

- `filecraft-platform`: `DirHandle` (operace relativní k handle, `publish`/`publish_new`, `remove_tree`, `rename` mezi handle), `Confinement` (omezení cestuje s handle: `openat2` beneath, bez symlinků, jen mounty ze startu), `DirChain`, trait `Scope` + `HostScope`.
- Operace (`ops`, `vfs`) dostávají `Scope` přes `CopyOptions.scope` nebo funkce `*_in` a **otevírají adresáře až když běží** (i ve workeru fronty). Omezená relace: `access::Scope` v enginu.
- Automatizace: `Context::automation(Arc<AccessPolicy>)` s `LaunchKind::Automation`; zápisy se řídí politikou, `direct` je `human_only` ve schématu.
- Katalog: `crates/engine/src/catalog.rs` — každý implementovaný příkaz má `.with(&[...])` parametry; nový příkaz bez schématu shodí test `list_commands_publishes_the_schema_of_every_implemented_command`.
- Testy závodů: body `filecraft_ops::fault("…")` + `filecraft_ops::race::set` (vlákno) / `set_global` (worker; jen v binárce s jedním testem). Pomůcky v testkitu: `fifo()`, `within()`, `unprivileged()`.

## Otevřené body

- **Rozhodnutí uživatele:** P2 je zavedené jen na hranici (uvnitř `Location::Local` = skutečná cesta). Úplné rozdělení typů `HostPath`/`VirtualPath` napříč enginem = samostatný krok, jen pokud ho uživatel chce.
- `async_listing`: jednou selhal v 75 bězích (krok 2), pak 160 běhů bez chyby; výstup se neuložil. Sledovat — při dalším pádu uložit výstup.
- Identita `(dev, ino)` se po smazání může recyklovat (jen náhrada cizího souboru uvnitř zapisovatelné oblasti, žádný únik).
- Journal a obnova po pádu zůstávají cestové (interní služba, jen neomezená relace).
- Traceability validátor (FC-QA-01, mapování požadavek → test) zatím chybí.
- P7 `cargo xtask ci` (jeden příkaz pro všechny brány a generovaná tabulka do REPORT) zatím není; `fs-audit` už v xtask je.
- Z dřívějška: předvolby Multi-Rename, logy FC-SET-03, úklid skrytých pracovních souborů po pádu, Wayland a N4020 NOT RUN.
- Launchery `filecraft-cli` a `filecraft-mcp` jsou kostry (FC.09); jádro je na ně připravené (politika, schéma, hranice).
