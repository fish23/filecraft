# FileCraft

Rychlý dvoupanelový správce souborů v Rustu, primárně pro Linux (X11 i Wayland), s ergonomií
Total Commanderu, bezpečností dat na prvním místě a nízkou spotřebou (cíl: Intel Celeron N4020).
GUI, CLI i MCP server používají stejné jádro a stejný katalog příkazů. Žádná telemetrie.
Klíčová funkce: **SandboxFS**, kde agent (MCP) nebo člověk pracuje v izolované vrstvě nad
skutečným adresářem a uživatel pak změny zkontroluje ve dvou panelech a sám rozhodne o commitu.

> Stav: vývoj. Hotové FC.01–FC.10: GUI i TUI, archivy, hromadné přejmenování, Smart Open a prohlížeč, SandboxFS, CLI a MCP server, Change Review, režimy zobrazení, náhledy a témata (Wayland zatím neověřen). FC.11 (výkon, dohledatelnost požadavků, balíček) je provedená, ale vydání zatím blokují nedokončené požadavky ([docs/TRACEABILITY.md](docs/TRACEABILITY.md)).
> Podrobnosti v [ROADMAP.md](ROADMAP.md) a [REPORT.md](REPORT.md).

## Dokumenty

| Soubor | Obsah |
|---|---|
| [ZADANI.md](ZADANI.md) | původní zadání |
| [SPEC.md](SPEC.md) | závazná specifikace a všechna rozhodnutí (§0.1) |
| [ROADMAP.md](ROADMAP.md) | etapy a jejich stav |
| [REPORT.md](REPORT.md) | skutečné výsledky testů a bran |
| [DEPENDENCIES.md](DEPENDENCIES.md) | evidence veškerého cizího kódu a balíků |
| [HANDOFF.md](HANDOFF.md) | předávka: kde jsme, další krok, otevřené body |
| [docs/AGENT_SANDBOX.md](docs/AGENT_SANDBOX.md) | návod: AI agent v sandboxu, review a commit (příkazy z něj běží v testu) |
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
`rust-toolchain.toml` (`stable`, nejméně 1.97) a rustup ji použije automaticky. Kontrola prostředí:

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
cargo xtask release-audit                # síť, licence, OS podmínky, barvy
cargo xtask trace --report               # požadavek → test
sh scripts/bench.sh                      # výkonová měření
python3 -I scripts/package.py            # instalační archiv v target/dist
```

Binárky: `filecraft` (GUI i TUI), `filecraft-cli` a `filecraft-mcp`.

## Spuštění

```sh
cargo run --release -p filecraft -- [--gui | --hw | --soft | --safe-mode] [LEVÝ_ADRESÁŘ [PRAVÝ_ADRESÁŘ]]
```

- Vzhled: `--appearance=system|dark|light` (výchozí podle systému) a `--theme=ID` (`filecraft` výchozí, `classic-commander`, `high-contrast`, nebo Craft témata `pro`, `adwaita`, `breeze`, `nord`, `tokyo-night`, `one-dark`, …). Obojí jde přepnout i v menu View; View → Themes… nabízí náhled, vlastní kopie, editor barev, import a export.
- `--tui`: stejné funkce v terminálu (spustí se i samo, když není grafická relace). Obrázky terminál nekreslí.
- `--review=ID` nebo `--review ID`: kontrola změn sandboxu ve dvou panelech.
- `--gui` (výchozí): OpenGL, při selhání automaticky CPU renderer. `--hw`: jen OpenGL. `--soft`: jen CPU. `--safe-mode`: CPU, GPU se vůbec nedotkne.
- Klávesy (Total Commander): šipky/PgUp/PgDn/Home/End, Enter vstup (na řádku `..` nahoru), Backspace nahoru, Alt+←/→ historie, Tab druhý panel, Insert/mezerník výběr, `+`/`-`/Num`*` vybrat vše/nic/invertovat, psaní písmen = rychlé hledání, Ctrl+T/W/Tab taby, Ctrl+U prohodit panely, Ctrl+R obnovit, Ctrl+H skryté soubory, Ctrl+F1/F2 Brief/Full, Ctrl+F3–F6 řazení (jméno, přípona, čas, velikost), F3 prohlížeč, F5 kopírovat, F6 přesunout, Shift+F6 přejmenovat, F7 nový adresář, F8/Delete koš, Shift+F8 trvalé smazání, Alt+F5 zabalit, Alt+F9 rozbalit, Ctrl+M hromadné přejmenování, Ctrl+D záložky, Ctrl+L přejít na cestu, Ctrl+F filtr, Ctrl+F7 seznam souborů, Ctrl+F8 vlastní sloupce, Ctrl+F9 strom, Ctrl+Shift+F1 náhledy, Ctrl+Q rychlé zobrazení, F4 editor, Shift+F10 kontextové menu, F10 konec. Lištu tlačítek nastavuje Tools → Toolbar…. V kolizním dialogu volí klávesy 1–9, A = „pro všechny“.
- Web server (Alt+W, Tools → Web server…): zpřístupní adresář aktivního panelu v prohlížeči, volitelně i zařízením v místní síti (odkaz s klíčem a QR kód) a s automatickým obnovením stránek. Stejná zkratka ho zastaví. Funguje i uvnitř archivu a Git mountu (dočasná kopie).
- Archivy: Enter na `.zip`, `.tar`, `.tar.gz`/`.tgz` vstoupí dovnitř (i vnořené, do hloubky 5), F3 prohlíží, F5 kopíruje ven. TAR a TAR.GZ jsou jen pro čtení; zápis do ZIPu jde zapnout v Tools (s upozorněním, celý archiv se přepíše).
- Nastavení: `~/.config/filecraft/settings.json`; relace (panely a taby) se uloží při zavření a obnoví při startu bez adresářů: `~/.local/state/filecraft/session.json`.
- Data v panelech jsou v místním čase (`TZ`, jinak `/etc/localtime`).
- Journal kopírování leží v `$XDG_STATE_HOME/filecraft/journal`; po pádu se při startu dokončí nebo vrátí.
- Smoke test rendererů na X11: `scripts/gui-smoke.sh` (potřebuje Xvfb a Mesa).

## Struktura

```text
crates/      model, platform, vfs, ops, sandbox, engine, frontend, thumbs, mcp, ui-egui, tui, testkit — kód FileCraftu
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
