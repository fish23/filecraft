# FileCraft

Rychlý dvoupanelový správce souborů v Rustu, primárně pro Linux (X11 i Wayland), s ergonomií
Total Commanderu, bezpečností dat na prvním místě a nízkou spotřebou (cíl: Intel Celeron N4020).
GUI, CLI i MCP server používají stejné jádro a stejný katalog příkazů. Žádná telemetrie.
Klíčová funkce: **SandboxFS**, kde agent (MCP) nebo člověk pracuje v izolované vrstvě nad
skutečným adresářem a uživatel pak změny zkontroluje ve dvou panelech a sám rozhodne o commitu.

> Stav: vývoj, etapy FC.01–FC.02. Okno GUI zatím neexistuje (přijde v FC.04, milník M1).
> Podrobnosti v [ROADMAP.md](ROADMAP.md) a [REPORT.md](REPORT.md).

## Dokumenty

| Soubor | Obsah |
|---|---|
| [ZADANI.md](ZADANI.md) | původní zadání |
| [SPEC.md](SPEC.md) | závazná specifikace a všechna rozhodnutí (§0.1) |
| [ROADMAP.md](ROADMAP.md) | etapy a jejich stav |
| [REPORT.md](REPORT.md) | skutečné výsledky testů a bran |
| [DEPENDENCIES.md](DEPENDENCIES.md) | evidence veškerého cizího kódu a balíků |
| `docs/tdd/` | záznamy RED → GREEN |

## Získání kódu

Repozitář: <https://github.com/fish23/filecraft> (vývojová větev `fc-00`).

```bash
git clone -b fc-00 https://github.com/fish23/filecraft.git FileCraft
cd FileCraft
git pull                                 # později: stáhne nové commity
```

### Záložní cesta: git bundle

**Git bundle** (`*.bundle`) je celý git repozitář (commity, větve, historie) v jednom souboru;
git s ním pracuje jako se vzdáleným repozitářem. Hodí se, když není dostupný server.

```bash
git bundle verify FileCraft-fc-00.bundle          # kontrola, že soubor je celý a platný
git clone FileCraft-fc-00.bundle -b fc-00 FileCraft
git pull ~/Downloads/FileCraft-fc-00.bundle fc-00 # aktualizace z novějšího bundlu
```

## Sestavení a testy

Požadavky: Linux, `rustup`, `cc`, `git`, `python3`. Pinovaná verze Rustu je v
`rust-toolchain.toml` (1.95.0) a rustup ji použije automaticky. Kontrola prostředí:

```bash
scripts/bootstrap.sh                     # co chybí; --install-toolchain doinstaluje Rust
```

Sestavení je **offline**: všechny závislosti jsou ve stromu (`third_party/`, `vendor/`) a
`.cargo/config.toml` zakazuje síť. Po instalaci toolchainu tedy funguje i bez internetu:

```bash
cargo build --workspace --locked --offline
cargo test --workspace --locked --offline
cargo test --workspace --release --locked --offline
cargo fmt -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo xtask layers                       # jádro nesmí záviset na GUI/rendereru/TUI
scripts/verify-vendor.sh                 # integrita a licence cizího kódu
```

Binárky (zatím kostry bez funkcí): `filecraft` (GUI), `filecraft-cli` (CLI), `filecraft-mcp` (MCP server).

## Struktura

```text
crates/      model, platform, vfs, ops, engine, mcp, ui-egui, testkit   — kód FileCraftu
apps/        filecraft, filecraft-cli, filecraft-mcp                    — tři binárky
tests/       harness: headless testovací frontend a scénáře
third_party/ vyzobaný cizí kód (egui, winit, části craft-libs, CPU renderer) s ORIGIN.md
dormant/     kód pro Windows/macOS mimo build (zapojí se později)
vendor/      balíky z crates.io pro offline build (ořezané)
scripts/     bootstrap, vyzobání, aktualizace a kontrola závislostí
xtask/       kontrolní brány (cargo xtask)
```

## Závislosti

Cizí kód se nikdy neaktualizuje automaticky. Přidat nebo posunout závislost jde jen přes
`scripts/update-vendor.sh`, se zápisem do `DEPENDENCIES.md` a plnou regresí (SPEC §1.4).

## Licence

MIT OR Apache-2.0 ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)). Převzatý kód si
ponechává své licence a copyrighty, viz [NOTICE](NOTICE).
