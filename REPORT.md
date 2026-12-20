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

## FC.01 + FC.02 (sloučeno) — první řez (2026-12-10)

Prostředí jako výše (rustc 1.97.0; pinovaný 1.95.0 NOT RUN). Všechny příkazy pod `unshare -rn`, prázdný `CARGO_HOME`.

### TDD evidence (`docs/tdd/`)

| Sada | RED | GREEN |
|---|---|---|
| filecraft-model (location, envelope, opstate, entry/events) | 27 FAILED na `todo!("RED")`, 1 ok (číselník chybových kódů byl napsán celý už se stubem) | 28/28 ok |
| filecraft-platform (Linux) | 8 FAILED na `todo!`, 1 ignored | 8/8 ok, 1 ignored; v 1. GREEN iteraci 1 selhání = chybné očekávání v testu (nesetříděný seznam), opraveno v testu |
| filecraft-engine (katalog/politika, navigace, natural sort) | 22 FAILED na `todo!` | 22/22 ok napoprvé |
| filecraft-tests (headless frontend scénář) | — napsán až po implementaci (charakterizační akceptační test), RED neexistuje | 1/1 ok |

Ignorovaný test `unreadable_directory_is_permission_denied` (root obchází oprávnění) spuštěn zvlášť jako uid 65534 přes `setpriv`: **ok**.

### Brány

| Kontrola | Výsledek |
|---|---|
| `cargo fmt -- --check` (rustfmt.toml dle WordCraftu: max_width 150) | PASS |
| `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` | PASS |
| `cargo test --workspace --locked --offline` | PASS: 59 passed, 0 failed, 1 ignored |
| `cargo test --workspace --release --locked --offline` | PASS: 59 passed, 0 failed, 1 ignored |
| `cargo xtask layers` | PASS: 9 jaderných balíků bez GUI/renderer/windowing/TUI závislostí |
| `scripts/verify-vendor.sh` | PASS |

### Co je hotové

- Model: `Location` (Local/Archive/Sandbox) s bezeztrátovou JSON formou (`path`/`path_bytes_hex`, právě jedna), iterativní parsování vnoření s limitem; `Entry` s Unknown/Error poli; strukturované chyby; obálky příkazů s limity velikosti a hloubky (bez rekurze); automat operace (39 povolených hran, všech 157 ostatních párů odmítnuto); rozhodnutí/průběh/notice nezávislé na frontendu.
- Platforma (Linux): raw cesty, výpis s `lstat` (symlinky se nenásledují), kořeny automatizace mapované po komponentách a otevírané přes `openat2(RESOLVE_BENEATH|NO_MAGICLINKS)`; fail closed bez podpory jádra; handle odolný proti přejmenování (TOCTOU test).
- Engine: jediný katalog 116 příkazů (shoda se SPEC testem), politika z kontextu (UI-only → `unsupported_context`, write/launch/owner/config → `policy_denied`, neimplementované → `unimplemented`, nikdy falešný úspěch); 22 implementovaných příkazů: `list_commands`, `session.inspect`, `panel.focus/swap`, `tab.open/close/activate`, `nav.goto/enter/parent/back/forward/refresh/list`, `cursor.set/move`, `selection.toggle/all/clear/invert`, `view.sort_set/hidden_set`; natural sort; stav relace vlastní engine.
- Headless testovací frontend (FC-ARC-10 f) a `cargo xtask layers`.

### Zbývá z FC.01/FC.02 (NOT RUN / neimplementováno)

- Asynchronní listing ve workeru se zahazováním zastaralé generace a sledování změn (inotify) — FC-PNL-05.
- `nav.mounts`, `selection.mask`, `view.quick_search`, `view.filter_set`.
- Plné typované schéma parametrů každého příkazu a traceability validátor (FC-QA-01).
- Výkonové testy listingu 100k/1M položek (FC-ECO-02).

## FC.02 — výpis na pozadí a sledování změn (2026-12-10)

| Sada | RED | GREEN |
|---|---|---|
| engine `async_listing` (7 testů) | 6 FAILED na `todo!("RED")`; `headless_cli_stays_synchronous` ok už v RED (popisuje existující chování) | 7/7 ok; opakování 30× paralelně + 10× sériově bez selhání |

- Desktop režim: `nav.goto/refresh/back/forward`, `tab.open` vrací `pending` a výsledky doručuje `Engine::pump()`; workery (2) listují po dávkách 1000 položek; zastaralé generace se zahazují, předchozí úloha se ruší; host se budí callbackem (`set_waker`), nic se nedotazuje v cyklu.
- inotify watcher (vlákno blokované v `poll`, ukončení přes pipe): změna adresáře → automatická obnova se zachováním kurzoru/výběru; smazaný aktuální adresář → tab na nejbližšího existujícího předka + upozornění; přetečení fronty → obnova všech tabů.
- CLI/MCP/testy zůstávají synchronní.
- Známé omezení: `inotify_add_watch` běží na vlákně enginu (syscall nad cestou); u zaseklého síťového FS by mohl blokovat — přesun do workeru zvážit v FC.04.

Brány po této změně: fmt PASS, clippy `-D warnings` PASS, `cargo test` debug i release 66 passed / 0 failed / 1 ignored, `xtask layers` PASS, `verify-vendor` PASS.

## FC.03 — první řez: F5 kopírování, F7 nový adresář, kolize (2026-12-10)

| Sada | RED | GREEN |
|---|---|---|
| ops `copy` (14 testů) | 14 FAILED na `todo!("RED")` (10 původních + 4 pravidla kolizí D-20) | 14/14; v 1. GREEN iteraci 2 selhání = chyby fixture v testu (cíl „within“ byl o 1 s novější místo starší; „skip_identical“ správně vyhodnotil 2 shodné podle metadat) — opraveny testy, ne implementace |
| engine `file_ops` (5 testů) | 5 FAILED (příkazy vracely `unimplemented`) | 5/5 napoprvé |

- Kopie: staging vedle cíle → fsync → kontrola otisku zdroje těsně před publikací → publikace bez přepsání (hard link, `write_new_checked`) nebo atomické přepsání (`atomic_write_checked`, ukotvené na handle adresáře). Originál cíle zůstává do commitu; změněný zdroj se nepublikuje (`stale_generation`).
- Kolize dle D-20: overwrite/skip/rename/rename_existing/cancel + pravidla older/newer/different_size/smaller/larger/skip_identical, tolerance času 2 s; dotaz jako `DecisionRequest` s velikostmi, časy a „newer“.
- Symlinky se kopírují jako symlinky, speciální soubory se odmítají (ostatní položky pokračují → `partial`), kopie do sebe / na sebe odmítnuta před jakoukoliv změnou, zrušení mezi bloky i položkami, stav přes automat operace.
- Engine: `file.mkdir`, `file.copy` (výběr → kurzor → explicitní `sources`; cíl = druhý panel nebo `dest`; `on_collision`), panely se obnoví. V automatizaci zápisy zatím `policy_denied` (fail closed do FC.09).
- Zbývá ve FC.03: F6 move/rename (včetně EXDEV), F8 koš, Shift+F8 delete, fronta na pozadí s průběhem pro GUI, journal a obnova po pádu s kill testy, ENOSPC fault injection, výkon kopie (>RAM, srovnání s `cp`).

Brány: fmt PASS, clippy `-D warnings` PASS, `cargo test` debug i release **85 passed / 0 failed / 1 ignored**, `xtask layers` PASS, `verify-vendor` PASS.

## FC.03 — F6 přesun a přejmenování (2026-12-10)

| Sada | RED | GREEN |
|---|---|---|
| ops `moves` (6 testů) | 6 FAILED na `todo!("RED")` | 6/6 napoprvé; přesun mezi souborovými systémy testován reálně (/tmp ext4 → /dev/shm tmpfs) |
| engine `file_ops` (+1 test) | 1 FAILED (`unimplemented`) | 6/6 |

- Stejný FS: `renameat2(RENAME_NOREPLACE)` (nikdy nepřepíše), přepsání jen `overwrite` a jen soubor→soubor atomickým `rename`; identita (inode) zachována.
- Mezi FS (`cross_device`): kopie s ověřenou publikací jako F5, zdroj se smaže až po úplném úspěchu; při jakékoliv chybě zůstává zdroj celý (stav `partial`).
- Přejmenování na místě bez přepsání, validace jména (`/`, `.`, `..`, prázdné), změna jen velikosti písmen; kurzor následuje přejmenovanou položku.
- Engine: `file.move`, `file.rename`; refaktor `run_copy`/`run_move` na společný běh automatu.
- Známé omezení: na case-insensitive FS (Windows/macOS, později) bude změna jen velikosti písmen potřebovat dvoukrokové přejmenování (capability `case_sensitive`).

Brány: fmt PASS, clippy `-D warnings` PASS, `cargo test` debug i release **92 passed / 0 failed / 1 ignored**, `xtask layers` PASS, `verify-vendor` PASS.

## FC.03 — fronta operací, popředí/pozadí, pozastavení (2026-12-10, D-23)

| Sada | RED | GREEN |
|---|---|---|
| model `opstate` (+`Paused`) | chyba kompilace (nová varianta enumu nejde stubovat) | 4/4; 42 povolených hran, ostatní páry odmítnuty |
| ops `pause` (1 test) | 1 FAILED (pauza ignorována) | 15/15 copy + 6/6 moves |
| engine `queue` (7 testů) | 7 FAILED (`unimplemented`) | 7/7 napoprvé; 30× paralelně + 10× sériově bez selhání |

- Desktop: `file.copy`/`file.move` vrací `operation_id` hned (`mode` foreground/background, `start` now/queue, výchozí kolize `ask`); worker vlákno na operaci; fronta postupně, „now“ max. 2 souběžně, operace s překrývajícími se cestami nikdy souběžně; dotaz převede operaci do `waiting_decision_running` a ostatní běží; `operation.list/status/cancel/pause/resume/set_mode/reorder/resolve_collision`; pozastavení na checkpointu (`paused`), pozastavená čekající operace se nespustí; po dokončení obnova panelů; události `operation` přes `pump()` + waker.
- CLI zůstává synchronní (čeká na dokončení).
- Zbývá ve FC.03: F8 koš, Shift+F8 delete, přímý zápis (FC-FS-09), journal a obnova po pádu s kill testy, ENOSPC, výkon.

Brány: fmt PASS, clippy `-D warnings` PASS, `cargo test` debug i release **100 passed / 0 failed / 1 ignored**, `xtask layers` PASS, `verify-vendor` PASS.

## FC.03 — F8 koš, Shift+F8 trvalé mazání (2026-12-10)

- ops `delete`: RED 5 FAILED na `todo!` → GREEN 5/5. Engine: RED chyba kompilace (chybějící `with_trash_dir`) → GREEN.
- Koš dle XDG Trash spec: domácí koš na stejném FS, jinak `$topdir/.Trash/$uid` (sticky) nebo `$topdir/.Trash-$uid` na FS zdroje — nikdy kopie přes disky; jméno rezervuje `.trashinfo` přes `O_EXCL`, pak přesun bez přepsání; kolize jmen `x.2.txt`; nedostupný koš = chyba `trash_unavailable`, nikdy tiché trvalé smazání. Trvalé mazání nenásleduje symlinky; engine vyžaduje `confirm: true`. V desktopu obojí přes frontu.
- Odchylka: `DeletionDate` v UTC (spec uvádí místní čas) — bez databáze časových pásem; k úpravě s nastavením/GUI.
- Brány: fmt, clippy, `cargo test` debug i release **107 passed / 0 failed / 1 ignored**, layers, verify-vendor — PASS.

## FC.03 — crash journal a obnova po pádu (2026-12-10, FC-FS-07)

- ops `recovery` (6 testů + dětský proces): RED 6 FAILED (děti neumíraly, journal neexistoval) → GREEN 6/6. Kill testy jsou skutečné: testovací binárka spustí sama sebe jako dítě s `FILECRAFT_CRASH_AT=<checkpoint>` a to zavolá `abort()` (feature `fault-injection`, jen pro testy).
- Journal: JSON řádky s `fsync` před každým nevratným krokem; úspěšný konec journal smaže; nedočtený poslední řádek se ignoruje.
- Obnova (konzervativní, idempotentní): úklid dočasných souborů v zaznamenaných adresářích; vrácení „staré verze“ na původní jméno; dokončení přesunu mezi disky jen při shodě seznamu souborů a velikostí (jinak oba ponechány a nahlášeno); odstranění osiřelého `.trashinfo`. Journal s nevyřešenou položkou zůstává a nahlásí se znovu.
- Engine: `Context::with_journal_dir`, `operation.recover` (v automatizaci zakázáno), journal i pro frontu. Aplikace nastaví `$XDG_STATE_HOME/filecraft/journal` (FC.04).
- Zbývá: přímý zápis (FC-FS-09), ENOSPC fault injection a výkon kopie.
- Brány: fmt, clippy, `cargo test` debug i release **114 passed / 0 failed / 2 ignored** (oprávnění jako root; dětský proces kill testů), layers, verify-vendor — PASS.

## FC.03 závěr — místo na disku, přímý zápis FC-FS-09, výkon

- **Preflight**: před prvním zápisem se porovná potřeba s `statvfs` (f_bavail·f_frsize) → `insufficient_space` s čísly (`needed`, `free`, `direct_possible`). Cíl zůstane netknutý.
- **ENOSPC/EDQUOT → `no_space`** (errno i io::ErrorKind). Test na reálném 64k tmpfs (`unshare -rm`): Partial/Failed, žádné `.craft_tmp`, každý publikovaný soubor je kompletní.
- **Přímý zápis (FC-FS-09)**: `CopyOptions.direct` / param `"direct": true`. Bez stagingu a ověření, přepis zkrátí cíl na místě, nedokončený nový soubor se smaže. Preflight u přímého přepisu odečte velikost cíle. Test: 150 KiB přes 200 KiB na 256k fs — bezpečná cesta odmítne, přímý zápis projde. Automatizace/MCP se k němu nedostanou (zápisy jsou pro ně zatím zakázané, blokuje vydání).
- **Výkon** (release, 512 MiB, 2 běhy): FileCraft 1219/1222 MiB/s (staging+fsync+ověření) vs `cp`+`sync` 1378/1419 MiB/s → **86–88 % `cp`**. Měřeno v cloudovém kontejneru, ne na N4020.
- Kontroly: fmt PASS, clippy -D warnings PASS, testy debug i release **117 passed / 0 failed / 4 ignored**, layers PASS, verify-vendor PASS.

## FC.04 — M1: první použitelné GUI

**Hotovo**
- `filecraft` spouštěč podle D-13: `--gui` (GL s CPU fallbackem), `--hw`, `--soft`, `--safe-mode`, `--tui` (odmítne: po v1.0), adresáře levého/pravého panelu. Journal v `$XDG_STATE_HOME/filecraft/journal` (0700), `operation.recover` při startu.
- Host (`crates/ui-egui/src/host.rs`): winit + egui-winit; renderer glow nebo CPU (`fc-softrender` do softbufferu). Bez vlákna navíc a bez pollingu: spí do vstupu, probuzení enginu nebo termínu překreslení z egui.
- `third_party/glhost`: vytvoření GL kontextu z `pure_glow.rs` pinnutého egui (MIT/Apache, ORIGIN.md). Jediné `unsafe` GL cesty je tam; `crates/*` a `apps/*` zůstávají `forbid(unsafe_code)`.
- GUI (`app.rs`, jen prezentační stav; vše jde přes příkazy enginu jako u CLI/MCP): dva panely, taby, Full/Brief, řazení klávesou i klikem na hlavičku, rychlé hledání, výběr (Insert, mezerník, +/-/*, pravé tlačítko, Ctrl+klik), F3 textový prohlížeč (načítá ve vlákně, max 16 MiB do FC.07), F5/F6 dialog s cílem a během na pozadí, Shift+F6 přejmenování, F7, F8 koš, Shift+F8 trvalé smazání s potvrzením, kolizní dialog (myš i klávesy 1–9/A), lišta operací s průběhem, pauzou, zrušením a přepínáním popředí/pozadí.
- Nalezená a opravená chyba: kolizní dialog mohl ukázat již zodpovězenou otázku znovu, dokud worker odpověď nepřevzal. GUI si pamatuje zodpovězený dotaz (`pending_decision`). Projevilo se to jako občasný pád testu (6/25), po opravě 40/40.

**Ověření**
- 15 GUI testů (`crates/ui-egui/tests/gui.rs`) řídí skutečné snímky egui syntetickými klávesami nad desktopovým enginem (asynchronní výpis, fronta, journal, koš): navigace, historie, taby, prohození panelů, rychlé hledání, výběr, řazení a režimy, F5/F6/F7/F8/Shift+F8, kolize přeskočit/přepsat, F3, F10. 40× za sebou bez chyby.
- `scripts/gui-smoke.sh` na skutečném X serveru (Xvfb + Mesa llvmpipe), debug i release: `--gui`/`--hw` → gl, `--soft`/`--safe-mode` → soft, s rozbitým GL `--gui` → soft s důvodem fallbacku, `--hw` → chyba. 6/6 PASS.
- ECO nečinnost: 0 tiků CPU za 5 s (soft i gl, Xvfb).
- Snímky: `docs/screenshots/fc04-gl.png`, `fc04-soft.png`.
- Kontroly: fmt PASS, clippy -D warnings PASS, testy debug i release **133 passed / 0 failed / 4 ignored**, layers PASS, verify-vendor PASS. Žádný nový externí crate (glow, bytemuck už v grafu).

**NOT RUN / omezení**
- Wayland jen přeložený, nespuštěný (v kontejneru není kompozitor). N4020 neměřen.
- Časy v UTC (místní zóna přijde s nastavením). Chybí položka `..` v panelu (Backspace funguje). Velikost písma, barvy, ikony a panel nástrojů až FC.10.
- Rychlé hledání je v GUI (stav prezentace), do katalogu příkazů `quick_search` přijde se zbytkem FC.02.

## FC.04b — vzhled podle mockupu (D-24)

**Hotovo**
- Z craft-libs (pin `cf9e16e0f`) převzato jako data do `third_party/craft-assets` (`scripts/harvest/assets.py`, 44 souborů, 724 KiB, SHA-256 v ORIGIN.md): 14 barevných témat (každé `light` a/nebo `dark`), 27 ikon Lucide (ISC), Inter Regular + SemiBold (OFL). Kód z craft-libs nepřevzat, nová závislost žádná.
- Vlastní kód v `ui-egui`: čtení tokenů Craft témat včetně odkazů `{token}`, kontrastní průchod (text 4,5:1, slabý text 3:1, text na řádku pod kurzorem `text` nebo `on_accent`), malá SVG čtečka (path M/L/H/V/C/S/Q/T/A/Z, circle, rect s rx, line, polyline, polygon), ear clipping pro plnou ikonu složky, ikony typů souborů (složka, archiv, kód, markdown, obrázek, text, PDF).
- Téma `filecraft`: tmavé s barvami navzorkovanými z mockupu, k němu světlé. Výchozí režim sleduje systém. `--appearance=system|dark|light`, `--theme=ID` a menu View → Appearance / Theme.
- Rozvržení podle mockupu: menu (File, Edit, View, Go, Bookmarks, Tools, Help), panely jako karty se zvýrazněným aktivním panelem, lišta zpět/vpřed/nahoru, editovatelná cesta s historií, obnovit, Full/Brief, hlavička se šipkou řazení, ikony, střídání řádků, stavový řádek s ikonou, F-klávesy jako odznaky. Help → Keyboard ukazuje přehled kláves.
- Nalezeno testy a opraveno: Classic (light) má plnou tmavou barvu výběru, takže text pod kurzorem byl nečitelný (1,47:1). Solarized Dark měl text na panelu 4,11:1.

**Ověření**
- 7 nových testů. Témata: všech 15 se rozliší v každém deklarovaném režimu a splní kontrast; světlý režim má 8+ témat. Ikony: všechny Lucide ikony leží v rámečku 24 jednotek, oblouky končí přesně v koncovém bodě, triangulace složky dává n−2 trojúhelníků. Druhy souborů. Přepínání tmavý/světlý/téma v GUI. Glyfy češtiny v Inter, Inter SemiBold i Hack (FC-ARC-06).
- GUI testy 20× bez chyby. `gui-smoke.sh` 6/6 PASS (release). Nečinnost: 0 tiků CPU za 5 s (soft i gl).
- Kontroly: fmt PASS, clippy -D warnings PASS, testy debug i release **141 passed / 0 failed / 4 ignored**, layers PASS, verify-vendor PASS.
- Snímky: `docs/screenshots/fc04-gl.png` (tmavé, GL), `fc04-light.png` (světlé, CPU), `fc04-soft-nord.png` (Craft Nord, CPU).

**Omezení**
- Volba tématu a režimu se zatím neukládá (nastavení FC.06). Záložky jsou v menu jen jako „Home“.
- Titulek okna kreslí správce oken (mockup ukazuje dekoraci systému).

## FC.04c — zbytky FC.04 (2026-12-10, D-26)

Prostředí: Linux x86_64, 2 CPU, rustc 1.97.0 (pinovaný 1.95.0 nejde stáhnout, MSRV NOT RUN), offline (`--locked --offline`).

| Sada | RED | GREEN |
|---|---|---|
| engine `parent_row` (6 testů) | 5 FAILED (`not_found` pro `..`, `todo!("RED")` v `Tab::rows`); `without_the_option_there_is_no_parent_row` ok už v RED (popisuje dosavadní chování) | 6/6 |
| GUI `..` (1 nový + 3 upravené) | nový test FAILED (Enter na `..` nic neudělal) | 19/19 |
| platform `tz` (8 testů) | 8 FAILED na `todo!("RED")` | 7/8 v 1. iteraci: na okamžiku posledního přechodu se použilo pravidlo z patičky místo typu přechodu (RFC 8536 §3.3: patička platí až *po* posledním přechodu) — opravena implementace; pak 8/8 |
| GUI datum v místním čase | mutace (vykreslení přes UTC) FAILED | ok |
| engine `watch_offthread` (1 test, fault injection) | FAILED: vlákno enginu blokováno 1,50 s při zpoždění watch 1,5 s | ok, nejdelší volání enginu < 300 ms |
| engine `async_listing` +1 (uvolnění watchů) | — (nový test nad hotovou změnou); mutace bez uvolnění zahozeného watche FAILED 2/3 běhů | 8/8 |

**Hotovo**
- **Řádek `..`** (FC-PNL-06): stav vlastní engine (`Tab::rows`, `Context::with_parent_row`, desktop zapnuto, CLI/MCP vypnuto). Kurzor na `..` po vstupu do adresáře jako v TC; Enter/dvojklik = nahoru s kurzorem na adresáři, odkud se přišlo; `..` nejde vybrat (Insert jen posune kurzor), není zdrojem F5/F6/F8/Shift+F6; v `/` chybí; refresh kurzor na `..` zachová; `nav.list` ho nikdy neobsahuje.
- **Místní čas** (FC-PNL-07): vlastní čtečka TZif v1–v4 a POSIX pravidel (`M`, `J`, `n`, čas pravidla až ±167 h, jména `<+03>`) ve `filecraft-platform` (`TimeZone`, `local_time_zone`); `TZ` jako glibc (`:` prefix, jméno v `$TZDIR`/`/usr/share/zoneinfo` bez `..`, absolutní cesta, POSIX pravidlo), jinak `/etc/localtime`, jinak UTC. Panel ukazuje místní čas (hlavička „Date“), `DeletionDate` v koši také — odchylka z FC.03 odstraněna.
- **Watch mimo vlákno enginu** (FC-PNL-05): `inotify_add_watch` volá worker výpisu *před* čtením adresáře (žádná změna mezi výpisem a registrací se neztratí) a předá watch s posledním výsledkem; zahozený, zrušený nebo neúspěšný výpis watch uvolní. Engine volá jen `inotify_rm_watch` (bez cesty).

**Ověření**
- Čtečka zón porovnána se všemi 599 zónami systémové databáze proti Pythonu `zoneinfo` ve 12 okamžicích (1906–2096): 7188 porovnání, 0 rozdílů (jednorázový běh, ne součást testů — potřebuje Python).
- GUI testy 19/19 a engine `async_listing`+`parent_row`+`watch_offthread` 15× za sebou bez chyby; snímek `docs/screenshots/fc04-parent-row.png` (CPU renderer, Xvfb, `TZ=Europe/Prague`).
- `scripts/gui-smoke.sh` (release): 6/6 PASS.
- Kontroly: `cargo fmt -- --check` PASS, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` PASS, `cargo test --workspace` debug i release **160 passed / 0 failed / 4 ignored**, `cargo xtask layers` PASS, `scripts/verify-vendor.sh` PASS. Žádná nová závislost.

**Změny dřívějších testů**: tři GUI testy čekaly kurzor na první skutečné položce; podle FC-PNL-06 (TC) stojí kurzor nejdřív na `..`. Očekávání posunuta o jeden řádek, nic nebylo oslabeno.

**Omezení / NOT RUN**
- Zóna se čte jednou při startu (GUI) a jednou za běh procesu (koš); změnu `/etc/localtime` za běhu nezachytí.
- Wayland, N4020 — NOT RUN (jako FC.04).
- FC-VFS-04 (archivy jen pro čtení) a FC-VWR-02 (F4 v archivu) zůstávají NÁVRH; rozhodnutí potřeba před FC.05 (D-25).

## FC.05 — první řez: archivy jako adresáře (2026-12-10, D-25, D-27)

| Sada | RED | GREEN |
|---|---|---|
| vfs `archive` (12 testů) | 12 FAILED (`todo!("RED")` ve stubech API; dosavadní VFS vracela pro archivy `unimplemented`) | 12/12 napoprvé |
| engine `archives` (6 testů) | chyba kompilace proti dosavadnímu enginu (`with_spool_dir`, `read_task` neexistují) | 5/6 v 1. iteraci — chyba fixture v testu (soubor vytvořen po výpisu panelu, chyběl refresh); opraven test |
| GUI (1 test) | mutace (Enter na archivu nevstoupí) FAILED | ok |

**Hotovo**
- ZIP (seek, central directory přes `fc-zip`), TAR (seek přes data), TAR.GZ (vlastní streamovací TAR čtečka nad `Read`, D-07; hlavičky ověřuje vyzobaný `fc_tar::tar_header_ok`): ustar prefix, GNU long name/link, base-256, pax `path`/`linkpath`/`size`/`mtime`; jména jako surové bajty. Adresáře bez vlastní položky se dopočítají.
- `Location::Archive` v enginu: Enter na `*.zip|*.tar|*.tar.gz|*.tgz` vstoupí, `..`/Backspace z kořene archivu vrátí do adresáře s kurzorem na archivu; vnořené archivy přes spool (soubor se hned po vytvoření odlinkuje — po pádu nic nezůstane), index v cache podle identity souboru (dev, inode, velikost, mtime).
- Limity (D-27): hloubka 5 (nastavitelná 1–10 přes `ArchiveLimits::with_depth`, do nastavení FC.06 výchozí), 1M položek, 128 MiB metadat, 1 GiB na položku, 4 GiB na automatický průchod, spool 1 GiB, poměr komprese 1000:1. Překročení = `limit_exceeded`.
- Nepřátelská jména: `..` zahozeno, absolutní jméno relativní, duplicity — vyhrává pozdější (jako tar). Rozbalování: soubory `O_CREAT|O_EXCL`, symlinky až nakonec, nic se nezapíše pod symlink ani speciální položku archivu; hardlinky a speciální soubory se nerozbalují (hlášeno).
- F5 z archivu ven: rozbalení do soukromého adresáře vedle cíle a pak běžný přesun s pravidly kolizí (D-20) a journalem; desktop přes frontu, CLI synchronně. F3 čte i položky archivu (mimo vlákno UI). Zápis do archivu (F6, F7, F8, Shift+F6, F5 dovnitř) → nový kód `unsupported`.
- Automatizace (MCP/CLI s rooty) čte archivy jako člověk; kontejner se otevírá pod handle rootu bez následování symlinku (`DirHandle::open_file`).
- `fc-zip` záplata `0001-entry-meta.patch` (čas, Unix mode, symlink položky) zapsaná v ORIGIN.md.

**Ověření**
- Mimo jiné: průchod skutečným výstupem GNU `tar -czf` (pokud je `tar` k dispozici), zkrácení všech tří formátů po 7 bajtech a poškození každého 13. bajtu bez paniky, ZIP/TAR.GZ bomby, poměr komprese, příliš mnoho položek, hloubka 5/6/7, archiv mimo root.
- Kontroly: fmt PASS, clippy -D warnings PASS, `cargo test --workspace` debug i release **179 passed / 0 failed / 4 ignored**, layers PASS, verify-vendor PASS.

**Omezení / zbývá ve FC.05**
- Pack/unpack (Alt+F5/Alt+F9), volitelný zápis do ZIPu (D-27), F4 v archivu.
- Seznam TAR.GZ se při Ctrl+R nebo změně souboru čte znovu celý (sekvenční formát); zrušení výpisu archivu se projeví až po dočtení indexu.
- Časy v ZIPu (DOS, bez zóny) se čtou jako místní čas.

## FC.05 — druhý řez: pack/unpack a zápis do ZIPu (2026-12-10, D-27)

| Sada | RED | GREEN |
|---|---|---|
| vfs `archive_write` (6 testů) | chyba kompilace (`pack`, `zip_edit`, `ZipEdit`, `Choice`, `PackFormat` neexistují) | 6/6 napoprvé |
| engine `archives` (+3 testy) | — (psáno nad hotovým API v jednom kroku; RED nezaznamenán) | 8/9 v 1. iteraci — chybné očekávání testu (rozbalení do podadresáře `proj` vedle existujícího `proj` je správně kolize); opraven test |
| GUI (+1 test) | — | ok po opravě testu (stejná kolize) |

**Hotovo**
- **Pack** (Alt+F5, `archive.pack`): ZIP nebo TAR.GZ do druhého panelu; zachová časy, práva a symlinky; nikdy nepřepíše existující soubor; nejdřív projde zdroje, pak píše do skrytého `.<jméno>.filecraft-pack-…` vedle cíle, fsync, `renameat2(NOREPLACE)`. Zrušení nic nezanechá. Archiv uvnitř balených adresářů nezabalí sám sebe.
- **Unpack** (Alt+F9, `archive.unpack`): celý archiv (i vnořený) do zvoleného adresáře, volitelně do podadresáře podle jména archivu; kolize podle D-20 (desktop se ptá).
- **Zápis do ZIPu** (D-27): vypnuto ve výchozím stavu; Tools → „Allow writing into ZIP archives…“ s upozorněním (do FC.06, pak nastavení), `Context::with_zip_write` pro CLI/MCP. F5/F6 dovnitř, F7, Shift+F6, F8/Shift+F8 (smazání z archivu), F6 ven (kopie ven, pak smazání z archivu). Kolize při vkládání: přepsat / přeskočit / zrušit (s „pro všechny“). Jen v popředí (`operation.set_mode` na pozadí → `unsupported`).
- **Bezpečnost přepisu ZIPu**: nový archiv vedle originálu (nezměněné položky se kopírují bez rozbalení), fsync, kontrolní otevření, ověření, že se originál mezitím nezměnil (dev, inode, velikost, mtime; jinak `stale_generation` a nic se nenahradí), zachování práv, atomické `rename`. Bez journalu (D-27).
- TAR, TAR.GZ a vnořené archivy zůstávají jen pro čtení i se zapnutým zápisem (`unsupported` s vysvětlením).
- Nová závislost žádná: `zip` (už ve vendoru) přímo ve `filecraft-vfs`.

**Ověření**
- Kontroly: fmt PASS, clippy -D warnings PASS, `cargo test --workspace` debug i release **189 passed / 0 failed / 4 ignored**, layers PASS, verify-vendor PASS, `gui-smoke.sh` (release) 6/6 PASS; GUI testy a engine `archives` 10× za sebou bez chyby.
- Změna dřívějšího testu: harness `headless_frontend` používal `archive.pack` jako příklad neimplementovaného příkazu; teď je implementovaný, příklad je `file.find` (pořád `unimplemented`). Očekávání se nezměnilo.

**Omezení / zbývá**
- F4 v archivu: externí editor zatím neexistuje (FC.07); přesouvá se tam (D-27 „minimálně“).
- Po pádu během přepisu ZIPu zůstane skrytý `.…filecraft-zip-…` soubor vedle archivu (originál je celý); úklid ručně nebo v FC.06 při startu.
- Přesun do ZIPu smaže lokální zdroje jen tehdy, když prošlo všechno (nic přeskočeno ani selhané).
- Automatizace: zápisy (včetně pack/unpack a ZIPu) dál `policy_denied` až do FC.09 (release blocker beze změny); pak stejná práva jako člověk.

## FC.06 — nastavení, záložky, relace, Multi-Rename, obsahové API (2026-12-10, D-30)

| Sada | RED | GREEN |
|---|---|---|
| engine `settings` (5 testů) | chyba kompilace (`Context::with_config_dir` neexistuje) | 5/5 napoprvé |
| ops `rename` (7 testů + dětský proces) | — psáno spolu s implementací, RED nezaznamenán | 6/7 v 1. iteraci: náhled nehlásil kolizi u druhé položky (první už byla přepsána na chybu) — opravena implementace |
| engine `multi_rename` (3 testy) | — | 2/3: chybné očekávání v testu (prostý text `(` není chyba) — opraven test |
| engine `content_api` (4 testy) | — psáno spolu s implementací | 4/4 |
| GUI (+2: Ctrl+D, Ctrl+M) | — | ok |

**Hotovo**
- **Nastavení** (`settings.get/set/reset`): `appearance`, `theme`, `archives.zip_write`, `archives.max_depth` (1–10, platí hned), `terminal.always_tui` (pro FC.06b), `session.restore`. Soubor `$XDG_CONFIG_HOME/filecraft/settings.json`, atomický zápis (fc-atomic), neznámé klíče se zachovají, poškozený soubor se přesune na `settings.json.corrupt-<čas>` a nikdy se nepřepíše. Automatizace konfiguraci měnit nesmí. Safe mode nečte ani nezapisuje.
- **Záložky** (`bookmark.*`, Ctrl+D „Directory hotlist“: 1–9 otevře, A přidá aktuální adresář), i umístění v archivech.
- **Relace**: uloží se při zavření okna (`$XDG_STATE_HOME/filecraft/session.json`), při startu bez adresářů se obnoví (panely, taby, aktivní tab a panel, řazení, skryté soubory); chybějící adresář → nejbližší existující rodič; nic se nespouští.
- **Multi-Rename** (Ctrl+M, `rename.preview`/`rename.apply`) podle předlohy uživatele (`docs/mockups/tc-multi-rename.png` → `docs/screenshots/fc06-multi-rename.png`): masky TC, hledat/nahradit jako prostý text, RegEx jen zaškrtnutím (výchozí vypnuto, D-30), velikost písmen, počítadlo, živá tabulka, Start!, Undo, Seznam výsledků. Dvoufázové přejmenování přes dočasná jména (prohození a↔b i cykly), žádné přepsání, zastaralý plán odmítnut, chyba = návrat všeho zpět, po pádu journal vrátí původní jména (kill test).
- **Obsahové API** (FC-FILE-01–04): `file.stat`, `file.read` (rozsahy do 1 MiB, `text` jen pro platné UTF-8, jinak `bytes_hex`, i z archivů), `file.find` (masky `*`/`?`, víc masek přes `;`, limity počtu/hloubky/času, archivy jen na vyžádání), `file.write` a `write_begin/chunk/commit/abort` (create/overwrite výslovně, `expected` otisk, staging + fsync + publikace bez přepsání nebo atomicky, žádné implicitní adresáře).

**Ověření**
- Kontroly: fmt PASS, clippy -D warnings PASS, `cargo test --workspace` debug i release **210 passed / 0 failed / 6 ignored**, layers PASS, verify-vendor PASS (nový `regex`), `gui-smoke.sh` (release) 6/6 PASS.
- Změna dřívějšího testu: harness používal `file.find` jako příklad neimplementovaného příkazu; teď je to `sandbox.create`.

**Omezení / zbývá**
- Předvolby (rozbalovací seznam `<default>` z předlohy) v Multi-Rename zatím nejsou.
- Logy s rotací (FC-SET-03) zatím nejsou.
- Skryté pracovní soubory po pádu (`.…filecraft-zip-…`, `-pack-`, `-write-`) se zatím automaticky neuklízejí (originály jsou celé); úklid při startu vyžaduje jejich evidenci v journalu — k doplnění.
- Zápis přes automatizaci (`file.write`, `rename.apply` …) dál `policy_denied` až do FC.09.
- Zápis do položky ZIPu přes `file.write` → `unsupported` (zápis do ZIPu jde přes F5/F6/F7/Shift+F6/F8).

## ADDON Access Policy — výtky a otevřené body (2026-12-10, D-31)

Kontrola skutečného stavu checkoutu (commit `1f4ab2e`): FC.01–FC.06 hotové. Samostatné CLI a MCP launchery jsou dosud kostry (`fn main() {}`); přepínače `--automation-read-root/--automation-write-root` existují jen v SPEC a v `Context::automation` pro testy. Migrace CLI není potřeba. Zjištěná mezera dnešního stavu: `Context::automation` nepřidává write roots do čtení (chybí W ⇒ R); ADDON to opravuje.

**Výtky (k rozhodnutí před implementací)**
1. **Virtuální cesty vs. dnešní `Location`.** Celý engine, journal, relace, záložky, fronta i odpovědi pracují s hostitelskými absolutními cestami. FC-AP-02 chce v příkazech virtuální cesty (`/src`) a MCP nesmí vidět hostitelské cesty. Návrh: interně dál hostitelské cesty pod handles; překlad host ↔ virtuální jen na hranici (GUI adresní řádek a titulky, CLI/MCP vstup i výstup, inspect). Je to největší položka ADDONu.
2. **Koš v omezené relaci.** `filecraft --gui --root ~/Pictures`: XDG koš leží mimo root (`~/.local/share/Trash` nebo `$topdir/.Trash-UID`). Doslovně podle FC-AP-04 by F8 skončilo odmítnutím. Návrh: koš je interní služba s pevným umístěním (ADDON to v §4 připouští), smí se použít v lidské i automatizační relaci; obnova z koše jen do cesty, kterou aktuální politika dovoluje zapsat.
3. **Hardlinky.** „Odmítnout mutace víceodkazových souborů“ by v omezené relaci zablokovalo i mazání a přejmenování v zálohách se sdílenými inode (rsnapshot, Time Machine styl). FileCraft obsah nikdy nepřepisuje na místě (vždy staging + rename), práva ani vlastníka nemění. Návrh: unlink a rename povolit, odmítnout jen změnu obsahu nebo metadat na místě (dnes žádná operace takovou nemá).
4. **Symlinky uvnitř rootu.** Zákaz následování i uvnitř rootu znamená, že „Táta s `--root ~/Pictures`“ neotevře odkaz na album uvnitř Pictures. Pro první řez přijatelné; jen ať je to vědomé rozhodnutí a v UI srozumitelná hláška.
5. **Relace a záložky ze sdílených nastavení.** Nastavení i relace jsou společné pro neomezené a omezené spuštění. V omezené relaci: obnovu relace přeskočit (nebo obnovit jen místa uvnitř rootu, přeložená do virtuálních cest) a záložky mimo root nezobrazovat; nic se nemaže. Ukládat relaci z omezeného běhu? Návrh: neukládat, aby nepřepsala běžnou.
6. **Poziční adresáře GUI s `--root`.** `filecraft --gui --root X A B`: A a B jako virtuální cesty uvnitř X (relativní k X), mimo X = startovní chyba. Potvrdit.
7. **Testy, které tu nepůjdou.** Bind mount, výměna mountu, neprivilegované testovací účty (AT-FC-AP-04A/04B) potřebují práva, která sandbox nemá → BLOCKED/NOT RUN, ne PASS. SandboxFS (AT-FC-AP-05B) až s FC.08, CLI/MCP parity (AT-FC-AP-06C) až s launchery ve FC.09.
8. **Kdy materializovat pending grant.** FC-AP-03 bod 4: navrhuji až při první zapisující operaci do grantu (ne při startu), aby se nic nevytvářelo jen spuštěním.
9. **TUI.** ADDON počítá s TUI po v1.0, ale D-28 ho přesunulo do v1.0 (FC.06b). Pokud FC.06a půjde před TUI, TUI dostane indikátor a stejnou sémantiku rovnou.
10. **Rozsah.** Odhadem srovnatelné s FC.05 + FC.06 dohromady (hlavně bod 1 a AT-FC-AP-04B). Návrh rozstřižení: FC.06a = AP.A + AP.B + AP.C (lokální disk a archivy) + AP.D (GUI); zbytek AP.C do FC.08/FC.09, AP.E do FC.11.
11. Drobnost: launcher dnes u `--tui` hlásí „planned after v1.0“ — po D-28 neplatí; opraví se s FC.06a nebo FC.06b.

## FC.06a — první řez AP.A: parser, politika, startovní brána (2026-12-10, D-31)

Rozhodnutí 1–11 viz `docs/addons/ACCESS_POLICY_OPEN_DECISIONS.md`.

**Prostředí:** připnutý toolchain 1.95.0 nebylo možné stáhnout (static.rust-lang.org mimo povolenou síť této relace); kontroly běžely s místním **stable 1.97.0**. `cargo fmt --all -- --check` hlásí rozdíly jen v `third_party/` (jiná verze rustfmt; převzatý kód se neformátuje); kód FileCraftu je naformátovaný.

| Testy | RED | GREEN |
|---|---|---|
| engine `access_policy` (22 testů, AT-FC-AP-01A/B/C, 02A, 03A, 03B) | kostra API vracející prázdné výsledky: **0/22 passed, 22 failed** (behaviorální selhání) | 21/21 napoprvé + 1 ignorovaný (práva, viz níže) |
| launcher `startup_gate` (2 testy na skutečné binárce) + 2 unit testy | — psáno spolu s implementací, RED nezaznamenán | 4/4 |
| launcher `launcher_flags_follow_d13` | změněné očekávání: `--tui` už nehlásí „after v1.0“, ale FC.06b (D-28, bod 11) | ok |

**Hotovo**
- `filecraft_engine::access`: `AccessArgs::extract` (konzervativní parser: `--root` právě jedna hodnota, opakování = chyba; `--read-root`/`--write-root` vícehodnotové, opakování se sjednocuje, `=` forma má jednu hodnotu, seznam končí další volbou nebo `--`; boolean `--restrictive-root[=true|1|false|0]`, konfliktní opakování = chyba, samostatné `false` není hodnota; překlepy typu `--read-roots` = chyba; žádný JSON ani shell splitting).
- `AccessPolicy::resolve`: syntaxe před I/O (`..` odmítnuto před normalizací, `*`/`""` se nemíchají s cestami ani spolu), root otevřen a připnut (dev/ino), každý grant procházen pod handle rootu po komponentách přes `openat2(RESOLVE_BENEATH | NO_SYMLINKS | NO_MAGICLINKS)` (bod 4); symlink, soubor v cestě nebo permission denied = chyba (nedostupnost není „neexistuje“); chybějící grant → pending s varováním a bez vytváření (bod 7), s `--restrictive-root` chyba. Absolutní grant jen uvnitř rootu (lexikálně i kanonicky), jinak chyba. Matice §2.1 včetně W ⇒ R, `.`/`./` = celý root, root-only lokálně RW / automatizace nic.
- `VirtualPath` (bod 1): jediná forma cesty, která smí ven z omezené relace; komponentové porovnání (`src` vs `src2`), syntetičtí předci jen pro navigaci (`navigable`, `visible_children`).
- `to_json(redact)`: snímek pro indikátor a inspect; redigovaná forma ukazuje kořen jako `/`.
- Platforma: `DirHandle::identity`, `DirHandle::open_dir_nofollow` (fail closed bez `openat2`).
- Launcher: brána běží jako první (před journalem, nastavením, relací, obnovou, GUI); chyba = exit 2 a `invalid_params` na stderr, nic se nevytvoří (ověřeno na skutečné binárce). Poziční adresáře s `--root` jsou virtuální cesty uvnitř rootu, bez nich oba panely v kořeni, relace se neobnovuje (body 5, 6).
- **Platná omezená relace se zatím odmítne** (`unsupported_context`, exit 2): engine politiku ještě nevynucuje (AP.B), a co nejde vynutit, se nesmí nabízet jako funkční (ADDON §8).

**Ověření:** clippy -D warnings PASS; `cargo test --workspace` **235 passed / 0 failed / 7 ignored**. Ignorovaný `unreadable_ancestor_is_not_missing` vyžaduje neprivilegovaného uživatele (root obchází práva adresářů): ručně spuštěn jako `nobody` → PASS.

**Zbývá v FC.06a:** AP.B (vynucení v enginu, frontě a workerech, překlad cest na hranici, koš, relace/záložky, materializace pending grantů, test s kanárkem), AP.D (indikátor v GUI).

## FC.06a — druhý řez AP.B: vynucení v enginu (2026-12-10, D-31)

| Testy | RED | GREEN |
|---|---|---|
| engine `access_enforce` (13 testů: AT-FC-AP-02B, 04A, 04C, 05A, kanárek) | `Context::with_access` jen ukládá politiku: **0/13 passed** (dva testy nejdřív prošly naprázdno — kanárek a pending read; zpřísněny, aby vyžadovaly úspěšné operace, pak 0/13) | 12/13 v 1. iteraci: symlink jako poslední komponenta vracel `not_a_directory` (`O_NOFOLLOW` s `O_DIRECTORY`) místo `policy_denied` — opravena implementace (jen `RESOLVE_NO_SYMLINKS`) |
| `desktop_workers_list_and_copy_within_the_policy`, `display_and_user_input_are_virtual` | — psáno spolu s implementací | 2/2 |
| launcher `valid_restricted_session_passes_the_gate` | změněné očekávání: platná relace už se neodmítá (`unsupported_context` z AP.A) | ok |
| ops `copy.rs` | jen nové pole `no_symlinks` v inicializaci `CopyOptions` | ok |

**Hotovo**
- **Čtení** (`filecraft_vfs::ReadScope`, implementace `access::Scope`): každý lokální adresář a soubor se otevírá pod připnutým rootem po komponentách bez symlinků; jen kde politika dovoluje číst. Syntetičtí předci vypisují jen povolené větve (bez metadat, jen existující). Platí pro výpis (i na pozadí), `file.stat/read/find`, archivy (kontejner), náhled F3.
- **Zápisy:** kontrola v handlerech před jakoukoli operací — zdroj kopie/balení R, zdroj přesunu/přejmenování/mazání W, cíl W (pending grant se vytvoří přesně po deklarované cestě, bod 7), nový záznam W a nikdy přes symlink; root a samotný grant nelze přesunout ani smazat (ADDON §4.1); samotný symlink se v omezené relaci nemění (ADDON §4); Multi-Rename kontroluje každé staré i nové jméno; zápis do ZIPu = změna kontejneru.
- **Identita:** grant připnutý při startu se při každém průchodu ověřuje (dev/ino); vyměněný grant = odmítnutí s výzvou k novému spuštění.
- **Symlinky se nevytvářejí:** kopírování (i v pracovních vláknech fronty a při přesunu přes zařízení) a rozbalování archivů je v omezené relaci vynechají a nahlásí (`CopyOptions::no_symlinks`).
- **Koš (bod 2):** F8 jen do koše uvnitř zapisovatelné části a na stejném svazku jako zdroje; jinak `trash_unavailable` a nic se nesmaže.
- **Relace a záložky (bod 5):** `session.save/restore` odmítnuto, záložky mimo root se nevypisují (nic se nemaže). **Recovery** v omezené relaci neběží (joby mohou ležet mimo root).
- **Hranice cest (bod 1):** `execute_json` překládá virtuální ↔ skutečné cesty (vstup: každý `{"kind":"local"}`; výstup: lokace převedeny, mimo root `redacted`, kořen vymazán ze všech textů); `pump` totéž; `execute` (GUI) čistí texty chyb. GUI ukazuje a přijímá cesty přes `Engine::display_location` / `user_location` (adresní řádek, historie, taby, dialogy F5/F6/Alt+F9, záložky); „Domů“ v omezené relaci = virtuální `/`.
- **Launcher:** platná omezená relace se spustí (dřív `unsupported_context`); bez obnovy relace a bez recovery.

**Ověření:** clippy -D warnings PASS; `cargo test --workspace` **250 passed / 0 failed / 7 ignored**.

**Známá omezení (zůstávají release blocker FC-SEC-02 / AT-FC-AP-04B):**
- Samotné zápisové operace (`filecraft-ops`, zápis ZIPu, balení) dál pracují s cestami; kontrola pod handle rootu proběhne těsně před odesláním operace, operace ve frontě může běžet později. Souběžný nepřátelský proces může v tom okně vyměnit adresář za symlink. Přepis zápisů na operace relativní k handle (`openat`/`mkdirat`/`renameat2` od rootu) je další krok; do té doby AT-FC-AP-04B **NOT RUN**.
- Rekurzivní mazání/přesun adresáře odstraní nebo přesune i symlinky uvnitř (cíl odkazu se nemění); odmítá se jen změna symlinku na nejvyšší úrovni.
- Hranice mountů (bind mount, výměna mountu) se zvlášť nevynucuje (`RESOLVE_NO_XDEV` nepoužito) — AT-FC-AP-04A pro mounty **NOT RUN** (vyžaduje práva).
- Čištění textů nahrazuje text kořene; virtuální cesta, která text kořene opakuje (např. root `/srv` a adresář `srv` v něm), se ve zprávě zkrátí (kosmetické, nic neuniká).
- Syntetický předek pending grantu se ukáže až po jeho vytvoření.

## FC.06a — třetí řez AP.D: indikátor RESTRICTED SESSION (2026-12-10, D-31)

| Testy | RED | GREEN |
|---|---|---|
| ui-egui `access_indicator` (4 testy, AT-FC-AP-06A/06B) + 1 ruční screenshot (ignored) | — psáno spolu s implementací, RED nezaznamenán | 4/4 napoprvé |

**Hotovo**
- V horní liště trvalý kliknutelný `RESTRICTED SESSION ▾` v každé omezené relaci (i s `restrictive_root=false`), jen jeden, při 640×480 až 1920×1080; mimo omezenou relaci není.
- Detail (klik nebo **Ctrl+I**, zavře Esc / Enter / Close): ROOT (skutečný root, jen lokální lidský detail), READ/WRITE (`ALL WITHIN ROOT` / `NONE` / počet), RESTRICTIVE ROOT TRUE/FALSE, „Write implies read“, úplný seznam grantů s `[pending]`. Jen čtení, data z jednoho snímku `AccessPolicy::to_json` v enginu (ne z argv); řádky se formátují jednou při otevření, kreslí se jen viditelné (`show_rows`), dlouhé cesty se posouvají vodorovně. 3000 grantů: < 100 řádků na snímek, poslední dosažitelný kolečkem.
- Panel: štítek `[RW]` / `[RO]` / `[DENIED]` u adresního řádku (`Engine::access_label`; syntetický předek = DENIED); okno neukazuje skutečný root (test s kanárkem na všech vykreslených textech).

**Ověření:** clippy -D warnings PASS; `cargo test --workspace` **254 passed / 0 failed / 8 ignored**. Release build, `gui-smoke.sh` a screenshot v této relaci **NOT RUN** (došel čas).

**FC.06a stav:** AP.A, AP.B, AP.D hotové; otevřené: zápisy relativní k handle (release blocker, AT-FC-AP-04B), mounty (AT-FC-AP-04A část), `cargo test --release`, gui-smoke.

## Revize kódu — krok 1: rychlé opravy (2026-12-10, D-32)

Prostředí: Linux x86_64, 2 CPU, rustc **1.97.0** (pinovaný 1.95.0 nejde stáhnout, MSRV NOT RUN), offline.

Výchozí stav před revizí (HEAD `ae13d8f`): debug i release 254 passed / 0 failed / 8 ignored, clippy PASS, **`cargo fmt -- --check` FAIL** (`crates/ops/tests/copy.rs:268`; předchozí záznam „kód FileCraftu je naformátovaný“ pro tento commit neplatil).

| Nález | Testy (RED commit `1f4add7`) | RED | GREEN |
|---|---|---|---|
| B1 zamrznutí na FIFO (`file.read`, F3, „archiv“, kopie) | platform/vfs/engine `special_files` (8 testů, časový limit 5 s) | 7 FAILED: „did not finish within 5s (hang)“; `a_regular_file_still_opens…` ok už v RED (popisuje existující chování) | 8/8 |
| B2 přímý zápis (FC-FS-09) | ops `hostile` (2) | 2 FAILED: cizí souběžně vytvořený soubor smazán; přepis prošel přes podstrčený symlink a **přepsal sentinel mimo cíl** | 2/2 |
| B4 přesun s mizejícím zdrojem; „rename existing“ bez journalu | ops `hostile` (1), `recovery` (+1, skutečný `abort()`) | 2 FAILED: `Err(NotFound)` místo reportu Partial; po pádu zůstal jen `a (old).txt` | 2/2 |
| B5 ne-UTF-8 jména | ops `hostile` (2) | 2 FAILED: jméno přepsáno na U+FFFD (`n\xEF\xBF\xBD.txt`) | 2/2 v 2. iteraci: v 1. iteraci 1 selhání = chybné očekávání v testu (pořadí seřazených bajtů `.2` < `.t`), opraven test, ne implementace |

Výstupy: `docs/tdd/REV1-hostile-RED.txt`, `docs/tdd/REV1-hostile-GREEN.txt`.

**Hotovo**
- `filecraft-platform`: jediné otevírání obsahu (`statat` → `openat` s `O_NONBLOCK|O_NOCTTY` (+`O_NOFOLLOW`) → `fstat` → vypnutí `O_NONBLOCK`); FIFO, socket i zařízení se odmítnou hned (`invalid_params`), nikdy se neotevřou ani nečeká. `open_file_follow` pro navigaci uživatele, `open_existing_for_overwrite` pro přímý přepis (jen tentýž soubor jako při kontrole kolize, jinak `stale_generation`).
- `filecraft-vfs`: neomezený výpis/čtení archivu a přepis ZIPu přes totéž (u ZIPu ověřena identita).
- `filecraft-ops`: přímý zápis nikdy přes symlink, nezkrátí podstrčený soubor, maže jen to, co sám vytvořil; `run_move` vrací pravdivý Partial a uzavře journal, „rename existing“ je v journalu a při neúspěchu se vrátí; jména kolizí a koše po bajtech.
- Testkit: `fifo()`, `within()`; ops: háčky závodů na bodech `fault()` (jen feature `fault-injection`, vázané na vlákno).
- Nová závislost žádná (`rustix` už v grafu; `Cargo.lock` jen nová hrana testkit → rustix).

**Brány:** `cargo fmt -- --check` PASS, `cargo clippy --workspace --all-targets --offline -- -D warnings` PASS, `cargo test --workspace` debug **268 passed / 0 failed / 8 ignored**, release **268 / 0 / 8**, `cargo xtask layers` PASS, `scripts/verify-vendor.sh` PASS. `gui-smoke.sh` NOT RUN (beze změny GUI).

**Zbývá (krok 2):** B3 (fc-atomic následuje symlink v cíli přepisu), B8 (připnutí pending grantů), B11 (fronta bez nové kontroly), přechod ops/VFS na I/O relativní k handle; nastavení práv a času adresářů po kopii (`File::open` adresáře) se přepíše tam.

## Revize kódu — krok 2: I/O relativní k handle, jeden validátor (2026-12-10, D-32)

Prostředí: Linux x86_64, 2 CPU, rustc **1.97.0** (pinovaný 1.95.0 nejde stáhnout, MSRV NOT RUN), offline, `--locked`.

| Testy | RED (commit `10bbc91`) | GREEN |
|---|---|---|
| engine `race` (13: AT-FC-AP-04B pro copy zdroj/cíl, move, delete, trash, mkdir, rename, Multi-Rename, pack, unpack, streamovaný zápis; B8 ×2) | **12 FAILED** — každá zápisová operace omezené relace po výměně adresáře za symlink zapsala, přesunula, přejmenovala nebo smazala **mimo root** (copy načetl obsah zvenku); pending grant i jeho předek šly vyměnit. `a_streamed_write_never_publishes_outside_after_a_swap` ok už v RED (staging se dohledával cestou, únik nenastal; zůstává jako regresní test) | 13/13 napoprvé |
| engine `race_queue` (B11: výměna mezi přijetím operace a startem workeru, globální háček) | FAILED: worker zapsal mimo root | ok |
| engine `mounts` (AT-FC-AP-04A mounty, skutečně v `unshare -rm`) | FAILED: mount připojený po startu relace byl průchozí | ok |
| ops `hostile` +1 (B3: bezpečný přepis s podstrčeným symlinkem) | FAILED: **přepsán sentinel mimo cíl** (fc-atomic následoval odkaz) | ok |
| platform `handles` (6, nové API) | — psáno spolu s implementací | 6/6 v 2. iteraci: test publikace s náhradou počítal s jinou identitou, ale smazaný soubor a nový dostaly **stejné číslo inode**; opraven test (starý soubor zůstává naživu), omezení zapsáno níže |
| engine `race_stress` (AT-FC-AP-04B reálný stres: vlákno 1,5 s prohazuje adresář se symlinkem ven, relace mezitím kopíruje, zakládá, zapisuje, přejmenovává, maže, dává do koše) | mutace: spuštěn proti kódu commitu `10bbc91` → **FAILED** (zápis mimo root) | ok, 3× debug + 1× release: 17–62 tisíc operací proti 14–18 tisícům výměn |

Výstupy: `docs/tdd/REV2-race-RED.txt`, `docs/tdd/REV2-race-GREEN.txt`.

**Hotovo**
- **P1 — jediná I/O vrstva relativní k handle.** `filecraft-platform`: `DirHandle` umí `create_dir`, `create_file(_rw)` (`O_EXCL|O_NOFOLLOW`), `open_file(_stamped)`, `open_for_overwrite`, `stamp`/`entry`, `unlink`, `remove_tree` (jen přes handle, symlinky maže, nenásleduje), `rename` mezi handle (`renameat2`, NOREPLACE nebo náhrada), `link`, `symlink`/`read_link`, `sync`, `free_bytes` (`fstatvfs`), `set_mode_and_mtime` a vlastní **publikaci** (`publish`: stage → fsync → kontrola → `linkat` bez přepsání / atomický rename **jen dokud je cíl tentýž soubor**; `publish_new`). `DirChain` drží otevřené adresáře po cestě (deskriptorů nejvýš hloubka stromu). Trait `Scope` (`dir`/`entry` s `Need`/`EntryNeed`) a `HostScope` pro neomezenou relaci; **stejný kód pro oba režimy**.
- **Omezení cestuje s handle** (`Confinement`): potomci omezeného handle se otevírají jen `openat2(RESOLVE_BENEATH|NO_SYMLINKS|NO_MAGICLINKS)` a jen na mountech, které existovaly při startu (ID mountů ze `/proc/self/mountinfo`, `statx(STATX_MNT_ID)`); soubory také. Bez podpory jádra se omezená relace nespustí (fail closed).
- `filecraft-ops`: F5, F6 (i přes zařízení), F7, F8, Shift+F8, Shift+F6 a Multi-Rename resolvují své adresáře přes `Scope` **až když běží** (i ve workeru fronty, B11), pod nimi jen handle a jednotlivá jména; plán drží jména, ne cesty k otevření. fc-atomic se pro operace nepoužívá (B3), zůstává pro nastavení a relaci. Kontrola „do sebe“ podle identity adresáře (kopie), u přesunu preflight + jádro.
- `filecraft-vfs`: rozbalování (`extract_into`), balení (`pack_in`) a přepis ZIPu (`zip_edit_in`) přes handle; staging rozbalování se zakládá, plní i maže přes handle cíle.
- `filecraft-engine`: politika přístupu implementuje `Scope` (strážci i operace sdílí jednu implementaci); **B8** — pending grant se připne při prvním dosažení a předek, ke kterému byl ukotven, se kontroluje; streamovaný zápis drží handle adresáře od `write_begin` po `commit` a přepíše jen soubor prozkoumaný na začátku.
- **P4 — jediný validátor:** odstraněny `platform::Root`, `Vfs::rooted`, `Context::read_only_automation` a starý `Context::automation(read, write)`. Automatizace = `Context::automation(AccessPolicy s LaunchKind::Automation)`. Ruční seznam zápisových příkazů zakázaných automatizaci zrušen: **zápisy automatizace se řídí politikou** (release blocker FC-SEC-02 / ADDON zvednut v jádře; launchery CLI/MCP přijdou ve FC.09). Relace bez jakéhokoli zápisového grantu odmítá zápisové příkazy už kontextem. `direct: true` je pro automatizaci `policy_denied`.
- **P6:** dva dříve `#[ignore]` testy (oprávnění adresářů) běží automaticky jako `nobody` (`testkit::unprivileged`, `setpriv`); mounty skutečně v `unshare -rm`; globální háčky závodů pro workery.
- **`cargo xtask fs-audit`**: v `ops`, `vfs`, `engine` a `ui-egui` nesmí být cestové volání souborového systému mimo interní služby (journal, nastavení) a řádky s `// fs-audit: allow (důvod)` (12 výjimek: relace, spool, mapování rootu při startu, čtení v neomezené navigaci, `HostScope`, preflight). Mutace (přidané `std::fs::remove_file`) → FAIL.

**Změny dřívějších testů** (kontrakt podle ADDONu / P4, nic neoslabeno):
- `archives`, `navigation`, `content_api`, `multi_rename`, `file_ops`, `settings`, `catalog_policy`: automatizace přes `AccessPolicy` a virtuální cesty; `outside_root` → `policy_denied` (mimo root se v omezené relaci nedá ani adresovat). Testy, které čekaly, že automatizace „zatím nezapisuje“, teď ověřují zápis **přesně tam, kde je grant**, a odmítnutí jinde.
- Odstraněny testy starého `Root` (4 v platform, 1 ve vfs); vlastnosti pokrývají `VirtualPath`/`access_policy`, `handles` a engine `archives`.
- `ops/tests/copy.rs`: inicializace `CopyOptions` přes `..default()` (nové pole `scope`).

**Brány:** `cargo fmt -- --check` PASS, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` PASS, `cargo test --workspace --locked` debug **291 passed / 0 failed / 7 ignored**, release **291 / 0 / 7** (součty řádků `test result`, včetně dětských procesů crash/mount/`nobody` testů), `cargo xtask layers` PASS, `cargo xtask fs-audit` PASS, `scripts/verify-vendor.sh` PASS, `scripts/gui-smoke.sh` (release) **6/6 PASS**, omezená relace `--soft --root` na Xvfb spuštěna. Opakování: `race`, `race_queue`, `mounts`, `queue` 15× bez chyby, GUI testy 10× bez chyby.

**Známá omezení / otevřené**
- `async_listing`: 1 selhání v 75 bězích (běh 4 z 15 sekvenčních), výstup se neuložil; v dalších 150 bězích (30 sekvenčně, 120 pod paralelní zátěží) se nezopakovalo. Sledovat; neprohlašuji za vyřešené.
- Identita `(dev, ino)` se po smazání souboru může recyklovat: „přepiš jen prozkoumaný soubor“ nerozliší soubor smazaný a nový se stejným inode. Únik mimo root to nedovolí (jde o jména v tomtéž handle), jen náhradu cizího souboru uvnitř zapisovatelné oblasti.
- Neomezená relace otevírá **zadané** cesty tak, jak je uživatel vidí (symlinky v nich následuje, `HostScope`); pod nimi už jen handle.
- Journal a obnova po pádu zůstávají cestové (interní služba, běží jen v neomezené relaci).
- Hardlinky: beze změny (rozhodnutí 3). Bind mount uvnitř rootu, který existoval při startu, je průchozí (D-32).
- Pending grant vytvořený někým jiným před prvním použitím se připne při prvním dosažení.

## Revize kódu — krok 3: schéma parametrů a strukturovaná hranice (2026-12-10, D-32)

Prostředí: Linux x86_64, 2 CPU, rustc **1.97.0** (pinovaný 1.95.0 nejde stáhnout, MSRV NOT RUN), offline, `--locked`.

| Testy | RED (commit `05b092b`) | GREEN |
|---|---|---|
| engine `schema` (4, P3/B10) | 3 FAILED: **překlep `dset` zkopíroval soubor do druhého panelu**; neznámé parametry tiše ignorovány; `list_commands` bez schématu. `parameter_types_are_checked_before_the_handler` ok už v RED (handlery typy kontrolovaly; zůstává jako charakterizace) | 4/4 napoprvé |
| engine `boundary` (4, P2/B6/B9) | 4 FAILED: neúspěšné zdroje jako ztrátový text (`p\u{FFFD}`), v omezené relaci řetězec místo lokace, chyby bez `subject` (cesta jen v textu), **hlášení o poškozeném nastavení poslalo automatizaci hostitelskou cestu ke konfiguraci** | 4/4 napoprvé |
| engine `access_policy` +1 (čištění rootu na hranici komponenty) | — psáno spolu s opravou; stará implementace dávala pro root `/srv` a `/srv/srv/a` výsledek `//a` | ok |
| engine `access_enforce` `payloads_cannot_widen_the_context` | regrese po zavedení schématu: podvržené parametry (`root`, `read_roots`, `policy`) teď odmítne schéma (`invalid_params`) dřív než politika | upraveno: podvržený požadavek odmítnut a nic nevrací, **a** tentýž požadavek bez podvrhu dál `policy_denied` — nic oslabeno |

Výstupy: `docs/tdd/REV3-schema-boundary-RED.txt`, `docs/tdd/REV3-schema-boundary-GREEN.txt`.

**Hotovo**
- **P3 — typované schéma parametrů** (FC-QA-01): každý z 60 implementovaných příkazů v katalogu deklaruje parametry (`location`, `locations`, `target`, `name` = text nebo `_bytes_hex`, `string`, `bool`, `uint`, `int`, `object`, `array`, `any`; povinné; `human_only`). `catalog::validate` běží v `Engine::execute` po kontrole kontextu a před handlerem, pro GUI, CLI i MCP stejně: neznámý nebo překlepnutý parametr, chybějící povinný, špatný typ, `name` i `name_bytes_hex` současně → `invalid_params` (zpráva jmenuje parametr a přijímané); `human_only` (`direct` u copy/move) z automatizace → `policy_denied` (dosavadní ruční kontrola v handleru odstraněna, jeden validátor). `list_commands` publikuje schéma (podklad pro MCP `tools/list` ve FC.09).
- **Hranice jen podle schématu:** `execute_json` překládá virtuální cesty pouze v parametrech deklarovaných jako lokace; nic jiného se neinterpretuje podle tvaru JSON.
- **P2 — strukturované místo:** `FcError.subject` (lokace; ven jako `"subject"`, v omezené relaci virtuální, bajtově přesná). Kolize, „cíl existuje“, nevrácená stará verze, koš, balení a rozbalování dávají místo do `subject`, text zprávy cestu nenese. Dotaz na kolizi nese místo jen v `subject` a GUI ho ukazuje přes `display_location`. Reporty pack/unpack/zip/kopie z archivu uvádějí `source` jako lokaci (B6); u položek archivu je zdroj soubor archivu a `subject` lokace položky. Hlášení o poškozeném nastavení uvádí jen jméno souboru (B9). Upozornění „adresář zmizel“ jde přes `display_location`.
- **Čištění textů (B9):** text rootu se nahrazuje jen jako celý prefix cesty (`access::scrub_root`), virtuální cesta opakující text rootu zůstane.

**Odchylka od návrhu P2 (k posouzení):** samostatné typy `HostPath`/`VirtualPath` pro *všechny* vnitřní lokace nejsou zavedené. Uvnitř enginu je `Location::Local` dál skutečná cesta (rozhodnutí 1), `VirtualPath` existuje jen na hranici a jediné cesty ven z automatizace (`execute_json`, `pump`) jdou přes překladač. Únik hlídají strukturované `subject`/`source`, kanárkový test a nové testy hranice. Úplné typové rozdělení by zasáhlo většinu kódu enginu a frontendů bez dalšího bezpečnostního přínosu nad tuto hranici; pokud ho chceš, je to samostatný krok.

**Brány:** `cargo fmt -- --check` PASS, clippy `-D warnings` PASS, `cargo test --workspace --locked` debug **301 passed / 0 failed / 7 ignored**, release **301 / 0 / 7** (součty řádků `test result` včetně dětských procesů), `cargo xtask layers` PASS, `cargo xtask fs-audit` PASS, `scripts/verify-vendor.sh` PASS, `scripts/gui-smoke.sh` (release) **6/6 PASS**. GUI testy a `async_listing` 10× bez chyby (pád `async_listing` z kroku 2 se nezopakoval; zůstává sledovaný).

**Změny chování:** dosud tiše ignorované nadbytečné parametry jsou chybou — žádný frontend ani test kromě uvedeného je neposílal.

## Revize kódu — krok 4: neutrální frontend vrstva (2026-12-10, D-32 P8)

Prostředí: Linux x86_64, 2 CPU, rustc **1.97.0** (pinovaný 1.95.0 nejde stáhnout, MSRV NOT RUN), offline, `--locked`.

| Testy | RED (commit `cb2593a`) | GREEN |
|---|---|---|
| harness `frontend_keys` (2): sdílené scénáře headless, keymapa jako jediná jednoznačná tabulka | 2 FAILED: kostra `filecraft-frontend` (prázdná keymapa, `handle_input`/`act` nedělají nic), všech 12 scénářů selhalo | 2/2 |
| ui-egui `parity` (2 v RED, 3 v GREEN): stejné scénáře jako skutečné egui snímky + headless, srovnání snímků; každá ze 46 vazeb keymapy v GUI i headless; překlad kláves GUI (přidán v GREEN) | 2 FAILED: headless nic nedělá; **v GUI selhalo Shift+F6 přejmenování** (viz níže) | 3/3, 12× za sebou bez chyby |

Výstupy: `docs/tdd/REV4-frontend-RED.txt`, `docs/tdd/REV4-frontend-GREEN.txt`. Stávající GUI testy (`gui`, `access_indicator`, `look`) beze změny a zelené.

**Hotovo**
- Nový crate **`filecraft-frontend`** (bez GUI a terminálových závislostí, zařazený do `cargo xtask layers` i `fs-audit`): `Key`/`Mods` (sémantika `consume_key` z egui: Ctrl přesně, Shift/Alt navíc tolerované, vazby od nejspecifičtější), `Action`, `KEYMAP` (46 vazeb), `KEYS` (nápověda), `KEY_BAR`, trait `Input` (zdroj vstupu jednoho snímku) a `ScriptInput` pro testy a přehrávání; `Frontend` vlastní engine a celý prezentační stav: dialogy (`Dialog::field_mut` pro frontend bez textových widgetů), rychlé hledání, kolize (odpověď, „použít na vše“), Multi-Rename, prohlížeč, hotlist, detail access policy, stav pohledu Brief/Full; `handle_input` (modální pořadí jako dosud v GUI), `act(Action)` (klávesa, menu i tlačítko jdou stejnou cestou), `tick()` (náhled Multi-Rename za snímek).
- `filecraft-ui-egui::App` jen kreslí a překládá egui vstup (`EguiInput`, `egui_key`, `egui_mods`); `Deref<Target = Frontend>` zachovává dosavadní API (`app.dialog`, `app.pump()` …). `app.rs` 2185 → 1216 řádků. Vlastní stav GUI zůstal: téma a paleta, fonty, editace pole cesty.
- `tests/harness/src/scenarios.rs`: 13 sdílených scénářů (fixture, kroky, kontrola nad snímkem) a snímek stavu (`session.inspect` s cestami `<root>/…`, dialog, rychlé hledání, pohled, status, prohlížeč, soubory na disku). TUI (FC.06b) se do srovnání přidá stejnými scénáři.

**Nalezená chyba (opraveno):** Shift+F6 (přejmenování v GUI) posílal `file.rename` navíc parametr `name`, který od kroku 3 (P3) jádro odmítá jako `invalid_params` — **přejmenování z GUI od kroku 3 nefungovalo** a žádný GUI test ho nepokrýval. Opraveno v `Frontend::confirm_dialog`, pokryto scénářem „F7 mkdir and Shift+F6 rename“. **Oprava tvrzení z kroku 3:** „žádný frontend … nadbytečné parametry neposílal“ neplatilo.

**Rozhodnutí v testu:** ve snímku pro srovnání GUI ↔ headless se vynechává `generation` tabu (počet přenačtení výpisu). Kolik událostí inotify se sloučí do jednoho přenačtení, záleží na časování, ne na frontendu; 2 z 5 běhů se lišily jen v tomto čísle (po přesunu do koše). Vše ostatní ve snímku zůstává.

**Změny chování:** zkratky v menu se berou z keymapy (`shortcut(Action)`), takže „Select all“ ukazuje `Ctrl+A` místo `+` (obě klávesy fungují dál). Esc v nápovědě kláves obsluhuje sdílená vrstva místo kreslení okna. Jinak beze změny; parita všech 46 vazeb se starým GUI byla ověřena ještě před přepojením (RED běh s plnou logikou crate, viz commit RED).

**Brány:** `cargo fmt -- --check` PASS, clippy `-D warnings` PASS, `cargo test --workspace --locked` debug **306 passed / 0 failed / 7 ignored**, release **306 / 0 / 7**, `cargo xtask layers` PASS (10 core balíčků), `cargo xtask fs-audit` PASS, `scripts/verify-vendor.sh` PASS, `scripts/gui-smoke.sh` (release) **6/6 PASS**.

## FC.06b — audit a vendor ratatui/crossterm (2026-12-10, D-28)

- `ratatui` 0.30.2 (MIT, MSRV 1.88 ≤ pin 1.95), `default-features = false`, jen `crossterm` → `crossterm` 0.29.0 (MIT), používaný jen přes `ratatui::crossterm`, takže je v grafu jednou. Vypnuté jsou kalendář, makra a layout cache.
- Na Linuxu se nově sestavuje 38 balíků. `rustix` 1.1.6 je sdílený (přibyly features `stdio`, `termios`). Jediná nová duplicita je `itertools` 0.14 vedle 0.15 (egui). `errno` 0.3.15 přestal být stub (`signal-hook-registry`).
- Cargo.lock: +56 balíků, žádná existující verze se nezměnila. Lock je nezávislý na platformě: závislosti Windows/wasm a vypnutých features (16 nových) jsou ve vendoru jen stuby (Cargo.toml + licence).
- Vendor 109.7 → 118.6 MiB. Licence MIT / MIT OR Apache-2.0 / Apache-2.0 OR BSL-1.0, žádná MPL-only. Zkušební binárka s jedním oknem ratatui má 0.8 MB (0.63 MB po strip).
- Brány: `verify-vendor` PASS, offline build `--locked` PASS, `cargo xtask layers` PASS (ratatui/crossterm dál zakázané v 10 core balíčcích). `filecraft-tui` je zatím kostra.

## FC.06b — TUI, první část (2026-12-11, D-28)

| Testy | RED (`fb0a15c`) | GREEN |
|---|---|---|
| `crates/tui/tests/screen.rs` (9): panely a lišta kláves, dialogy s editací pole, kolize s číslovanými volbami, prohlížeč se scrollem, rychlé hledání + F1, hotlist, Multi-Rename (editace masky, Start), F9 menu, indikátor RESTRICTED SESSION + Ctrl+I, malé terminály | 8 FAILED, malé terminály prošly naprázdno (nic se nekreslilo) | 9/9 |
| `crates/tui/tests/parity.rs` (2): 13 sdílených scénářů a 44 vazeb keymapy, které terminál umí poslat, TUI ↔ headless | 2 FAILED | 2/2, 5× za sebou |
| `apps/filecraft` launcher (2 nové/změněné): `--tui`/`--gui`, volba podle D-28 | 2 FAILED | 4/4 |
| GUI `parity` (+1): menu GUI je sdílená tabulka `MENU` | — | 4/4 |

Výstupy: `docs/tdd/FC06b-tui-RED.txt`, `docs/tdd/FC06b-tui-GREEN.txt`.

**Hotovo**
- `filecraft-tui`: `Tui` nad sdíleným `Frontend` (stejně jako egui `App`). Každá událost crossterm je jeden snímek vstupu (`input_of`): tisknutelná klávesa je klávesa i text (jako v egui) a BackTab je Shift+Tab. Co sdílená vrstva nechá, patří ovládacím prvkům otevřeného okna: pole dialogu, F2 přepínač (pozadí / ZIP↔TAR.GZ / podadresář), scroll prohlížeče a access policy, hotlist (šipky, Enter, Del), Multi-Rename (Tab mezi poli, Enter Start!, Ctrl+Z Undo, F2 RegEx, F4 Aa, F5 velikost písmen).
- Vykreslení ve stylu MC: titulek s indikátorem omezené relace, dva panely (Full: Name/Size/Date se šipkou řazení, Brief: sloupce), štítky [RW]/[RO], počítadlo tabů, dlouhá cesta zkrácená zleva, kurzor a výběr, řádky operací, stavový řádek s rychlým hledáním a lišta kláves. Popupy: dialogy, kolize, prohlížeč, hotlist, access policy, nápověda kláves, Multi-Rename a F9 menu (všechny položky sdílené tabulky `MENU` v jednom listu).
- `run()`: ratatui `try_init` (raw režim, alternativní obrazovka, obnovení i při panice), smyčka pump → draw → poll (50 ms při práci, jinak 250 ms), při ukončení `restore` a `session.save`.
- Sdílená vrstva: **F1 = nápověda kláves** (nová vazba, platí i v GUI) a `MENU`. Menu GUI se staví ze stejné tabulky (Appearance a Theme zůstávají jen v GUI; „Access policy…“ se ukáže jen v omezené relaci).
- Launcher: `--tui`, `--gui` (navzájem se vylučují); `--hw/--soft/--safe-mode/--exit-after-frames` s `--tui` → exit 2. Bez přepínače se spustí TUI, když jsou stdin i stdout terminál a není `DISPLAY`/`WAYLAND_DISPLAY`, nebo v terminálu vždy s nastavením `terminal.always_tui`. Obnova z journalu a relace je společná funkce `prepare` pro GUI i TUI.
- `xtask layers`: `filecraft-tui` nesmí mít GUI balíky, `filecraft-ui-egui` nesmí mít terminálové.
- `scripts/tui-smoke.py`: skutečná binárka ve skutečném pseudoterminálu (100×30), s `--tui` i bez přepínače v terminálu bez grafiky. Ověřuje vykreslení, F7 + jméno + Enter vytvoří adresář, F10 skončí s exit 0 a obnoví terminál; `--tui --soft` skončí s exit 2.

**Změna očekávání:** launcher test „`--tui` → chyba FC.06b“ (zachycoval stav před TUI) nahrazen „`--tui` spustí TUI“. Test panelu z RED čekal celou cestu v titulku 100sloupcového terminálu. Cesta v testu má přes 50 znaků a panel 48, takže nově se na úzkém terminálu kontroluje konec cesty s „…“ a na 240 sloupcích celá cesta. Výchozí ořez zprava schovával právě jméno adresáře, a to byla skutečná vada.

**Mezery v paritě (doplní se v další části FC.06b):** zadání cesty a historie (v GUI pole cesty) a ovládání běžících operací (Pause/Resume, Cancel, Background; v GUI tlačítka). V TUI zatím chybí myš a v Multi-Rename editace čítače.

**Brány:** fmt PASS, clippy `-D warnings` PASS, testy debug **319 / 0 / 7**, release **319 / 0 / 7**, `layers` PASS, `fs-audit` PASS, `verify-vendor` PASS, `gui-smoke` (release) 6/6, `tui-smoke` (release) **9/9**. Release binárka `filecraft` (GUI + TUI) má 20.6 MB bez strip. MSRV 1.95 NOT RUN.

## FC.06b — parita TUI s GUI: Go to a ovládání operací (2026-12-11)

| Testy | RED (`480ffa7`) | GREEN |
|---|---|---|
| harness: scénáře „Ctrl+L goes to a directory from the history“ a „operation keys pause, background and cancel the current operation“; vazby F1, Ctrl+L/P/B/K | selhaly headless, v GUI i v TUI; vyhledání v keymapě selhalo | 2/2 |
| TUI `screen` (+1): Go to ukazuje historii, řádek operace stav, stavový řádek klávesy | FAILED | 10/10 |
| TUI a GUI `parity` | nové scénáře selhaly | 2/2 a 4/4, 5× za sebou |

Výstupy: `docs/tdd/FC06b-parity-RED.txt`, `docs/tdd/FC06b-parity-GREEN.txt`. Snímek pro srovnání obsahuje nově operace (stav, pauza, režim).

**Hotovo:** Ctrl+L otevře „Go to“: pole cesty s aktuálním umístěním, Up/Down projde historii panelu (nejnovější první, bez opakování a bez aktuálního místa), Enter přejde přes `goto_typed` (v omezené relaci virtuální cesta, jako pole cesty v GUI). Ctrl+P/B/K pozastaví/obnoví, přepne pozadí/popředí a zruší aktuální operaci (nejstarší nedokončenou). Fungují i v dialogu kolize, protože v GUI zůstává pás operací klikací. Menu má položky „Go to…“ a „Operations“. V TUI je stav operace vidět v jejím řádku (paused, background, značka › u aktuální) a klávesy ve stavovém řádku.

**Opravené chování (nalezeno testem):** po Ctrl+K zůstával dialog kolize zrušené operace otevřený, dokud worker zrušení nepřevzal. Frontend si teď rušené operace pamatuje a jejich rozhodnutí nenabízí. Headless test to odhalil jako mezistav „waiting_decision_running“.

**Brány:** fmt, clippy `-D warnings`, testy debug **320 / 0 / 7** a release **320 / 0 / 7**, `layers`, `fs-audit`, `verify-vendor`, `gui-smoke` 6/6, `tui-smoke` 9/9 — vše PASS. MSRV 1.95 NOT RUN.

**Stav FC.06b:** brána ROADMAP (interakční testy TUI v headless terminálu, parita s GUI pro FC.01–FC.06) splněná. Mimo bránu: myš v TUI, editace čítače v Multi-Rename v TUI. Klávesy a pravidla launcheru jsou v D-33 jako návrh k potvrzení.

## FC.07 krok 1 — TUI: myš, scroll a čítač v Multi-Rename (2026-12-11, D-34 d)

| Testy | RED (`bd4b0a9`) | GREEN |
|---|---|---|
| `crates/tui/tests/mouse.rs` (5): klik zaměří panel a posune kurzor, dvojklik otevře, pravé tlačítko vybírá, kolečko posouvá kurzor a roluje prohlížeč, lišta kláves a položky F9 menu jsou klikací, Multi-Rename roluje náhled (PgDn/Home) a Tab vede na čítač (start/krok/číslice) | 5 FAILED | 5/5 |
| `scripts/tui-smoke.py` (+2): skutečný klik myší (SGR) na „F10 Quit“ v pseudoterminálu ukončí program; zachytávání myši se zapne a při ukončení vypne | — | 11/11 |

Výstupy: `docs/tdd/FC07-tui-mouse-RED.txt`, `docs/tdd/FC07-tui-mouse-GREEN.txt`.

**Hotovo:** mapa klikacích oblastí se staví při každém vykreslení (řádky panelů ve Full i Brief, panel, lišta kláves, položky menu). Dokud je otevřené modální okno, kliky do panelů nic nedělají, stejně jako v GUI. Dvojklik je druhý klik na stejný řádek do 500 ms. Kolečko posouvá kurzor o 3 řádky v panelu pod myší, v otevřeném prohlížeči nebo náhledu Multi-Rename roluje o 3 řádky. `run()` zapíná zachytávání myši a při ukončení ho vypne. Multi-Rename v TUI má 7 polí (Tab/Shift+Tab): maska jména, maska přípony, hledat, nahradit, start, krok a číslice čítače. Čísla berou jen číslice, krok i minus; číslic je nejvýš 20. Náhled se roluje šipkami, PgUp/PgDn, Home/End a kolečkem, s ukazateli „… N above / more“.

**Oprava testu z RED:** test čekal po PgDn řádek `f3…`, ale stránka má 20 řádků, takže je vidět `f17`–`f29`. Očekávání opraveno na `f20.dat`, chování je správné.

**Brány:** fmt, clippy `-D warnings`, testy debug **325 / 0 / 7** a release **325 / 0 / 7**, `layers`, `fs-audit`, `gui-smoke` 6/6, `tui-smoke` 11/11 — vše PASS.

## FC.07 krok 2 — Smart Open, asociace, schopnost spouštět (2026-12-11, D-34 a)

| Testy | RED (`318b91d`) | GREEN |
|---|---|---|
| engine `smart_open.rs` (10): přesné argv (mezery, Unicode, `--help; rm -rf x`); text s `x` a ELF bez `x` jsou dokumenty; program se ve výchozím stavu ptá, spustí se po potvrzení nebo hned s vypnutým `open.confirm_execute`; terminálový režim předá program frontendu; čitelné chyby (rozbitý ELF, chybějící program); uživatelská asociace má přednost před openerem (maska bez ohledu na velikost písmen, `%f`, set/list/remove/reset, prázdné argv odmítnuto); z archivu se nic nespouští a dokument se otevře jako soukromá kopie jen pro čtení; spouštění je samostatná schopnost (CLI, desktop bez openeru, omezená relace, automatizace nemění asociace) | 10 FAILED | 10/10 |
| harness `smart_open_frontend.rs` (5): Enter na programu se zeptá, Esc nespustí, Enter spustí; s vypnutým potvrzením hned; v terminálovém frontendu čeká na TUI; dokument jde do openeru; bez schopnosti spouštět vestavěný prohlížeč | 4 FAILED, 1 prošel (dosavadní chování) | 5/5 |
| TUI `screen` (+1), GUI `parity` (+1): dialog „Run program?“ | FAILED | PASS |
| platform `launch` (1): prázdné argv, chybějící program, exit kód na popředí | — | 1/1 |
| `scripts/tui-smoke.py` (+3): ve skutečném pseudoterminálu Enter na skriptu zobrazí dotaz, Enter skript spustí v terminálu (výstup je vidět), Enter vrátí do FileCraftu a F10 skončí s 0 | — | 14/14 |

Výstupy: `docs/tdd/FC07-open-RED.txt`, `docs/tdd/FC07-open-GREEN.txt`. Testy nikdy nespouštějí `xdg-open`: opener i asociace jsou skripty, které zapíšou své argv.

**Hotovo**
- `platform::launch`: `Launch {argv, cwd}`, `spawn_detached` (bez shellu, stdio na /dev/null, vlastní skupina procesů, takže Ctrl+C v TUI ho nezasáhne; potomka sklízí vlákno) a `run_foreground`.
- Engine `file.open` (dispatcher Enteru, SPEC §11): adresář, `..` a archiv → `nav.enter`. Program = právo `x` a zároveň ELF hlavička (`fc-sniff`) nebo `#!` (čte se nejvýš 4 KiB). Pokud je `open.confirm_execute` zapnuté (výchozí `true`, D-34 a), engine bez `confirmed` vrátí `{confirm}`. S `terminal` program uloží pro frontend (`take_foreground`), jinak ho spustí na pozadí. Dokument jde na první uživatelskou asociaci (maska jména, nebo MIME, když `match` obsahuje `/`), jinak na opener (launcher: `xdg-open`). Argument `%f` je cesta, bez `%f` se cesta přidá na konec.
- `association.list/set/remove/reset` (Config, automatizace je nesmí měnit); nastavení `associations` s validací.
- FC-OPEN-04: program uvnitř archivu → `policy_denied`; dokument → kopie (nejvýš 512 MiB) v `$XDG_CACHE_HOME/filecraft/open/<unikátní adresář 0700>/jméno`, práva 0444, žádný zápis zpět.
- Schopnost spouštět: `Context::with_launch(opener)`. V omezené relaci se nespouští nikdy, protože externí program není omezený rootem (ADDON „external launch: samostatná capability“). Konzervativní volba, při potřebě k rozhodnutí uživatele.
- Frontend: Enter na souboru → `file.open`, s dialogem „Run program?“ (Enter spustí, Esc zruší). Bez schopnosti spouštět, tedy v testech a v omezené relaci, otevře Enter jako dřív vestavěný prohlížeč. TUI (`terminal = true`) program spustí v terminálu na popředí jako MC: uloží obrazovku, ukáže `$ příkaz`, po skončení „Press Enter to return to FileCraft“ a obnoví TUI včetně myši. GUI spouští na pozadí.
- Launcher: neomezená relace dostane `with_launch(["xdg-open"])` a `$XDG_CACHE_HOME/filecraft` (0700) jako spool.

**Nalezeno smoke testem v pseudoterminálu:** po návratu z programu `terminal.clear()` čekal na odpověď terminálu na dotaz o pozici kurzoru a FileCraft skončil chybou. Volání je odstraněné, nový terminál vykreslí celou obrazovku sám.

**Zatím chybí (další kroky FC.07):** UI pro Open With / Always Open With (příkazy asociací už existují), plný prohlížeč (hex, velké soubory po oknech, D-34 b) a F4 editor (D-29, D-34 c).

**Brány:** fmt, clippy `-D warnings`, testy debug **343 / 0 / 7** a release **343 / 0 / 7**, `layers`, `fs-audit` (po přesunu zdůvodnění nad volání), `verify-vendor`, `gui-smoke` 6/6, `tui-smoke` **14/14** — vše PASS.

## FC.07 krok 3 — prohlížeč po oknech s hexem (2026-12-11, FC-VWR-01, D-34 b)

| Testy | RED (`cee7980`) | GREEN (`6c2befd`) |
|---|---|---|
| harness `viewer.rs` (6): text po řádcích, PgDn/PgUp/Home/End a kolečko; binární soubor rovnou v hexu (offsety, ASCII), F4 přepíná; neplatné UTF-8 jako U+FFFD; řádek o 100 KB v omezených řádcích; 8GiB řídký soubor: End na poslední řádek pod 5 s, v paměti nejvýš 512 KiB; zavření během načítání; položka v archivu | 5 FAILED, neplatné UTF-8 prošlo (ztrátové dekódování zůstává) | 6/6 |
| TUI `screen` (+1): hex vykreslený, F4 přepne | FAILED | PASS |

**Hotovo:** `vfs::read_at` (lokální soubor seek, archiv průchodem), `Engine::window_reader`/`size_of` a modul `frontend::viewer`. V paměti je jen okno 256 KiB kolem zobrazeného místa, čtené mimo UI vlákno. Textové řádky končí u `\n` nebo po 2 KiB. Binární soubor se pozná podle NUL, nebo když je v prvních 8 KiB víc než 10 % neplatných či řídicích bajtů, a otevře se v hexu. Ovládání (šipky, PgUp/PgDn, mezerník, Home/End, F4, kolečko) je sdílené, GUI i TUI kreslí `rows(page)`. Limit 16 MiB z M1 (`VIEWER_LIMIT`) je pryč.

**Změny testů:** dva testy GUI četly odstraněný seznam `lines`, teď čtou `rows(20)`; očekávané řádky se nezměnily. Test 8GiB souboru z RED měl soubor skoro celý z NUL bajtů, který automatická detekce otevře v hexu, a to je správně. Začátek souboru je teď 16 KiB textu, aby šlo ověřit textový režim.

## FC.07 krok 4 — F4 editor, Open With (2026-12-11, FC-VWR-02, FC-OPEN-02, D-29, D-34 c)

| Testy | RED (`6c2befd`) | GREEN |
|---|---|---|
| engine `edit_open_with.rs` (8): nastavený editor s přesnou cestou (`%f`), v terminálu na popředí; bez nastavení GUI použije opener; výběr terminálového editoru `$VISUAL` → `$EDITOR` → `nano` → `vi`; v archivu odmítnuto s radou zkopírovat; Open With jednou a „Always“ (asociace `*.txt`, další Enter ji použije); program z archivu ani přes Open With, dokument jako soukromá kopie; bez schopnosti spouštět odmítnuto; dělení příkazové řádky bez shellu (uvozovky, `\`, nic se nerozvine) | 7 FAILED, test schopnosti prošel (kontrola scope už existovala) | 8/8 |
| harness `edit_frontend.rs` (3): F4 s nastaveným editorem, v terminálovém frontendu na popředí; F4 v archivu nabídne „Edit a copy?“ a Enter zkopíruje do druhého panelu; Shift+Enter Open With s „Always“ | 3 FAILED | 3/3 |
| TUI `screen` (+1): Open With z F9 menu s volbou Always, F4 v liště kláves | FAILED | PASS |
| `scripts/tui-smoke.py` (+2): F4 spustí `$EDITOR` na souboru ve skutečném pseudoterminálu a FileCraft se vrátí | — | 16/16 |

**Hotovo:** `file.edit` a `file.open_with` (Launch scope). F4 vezme nastavení `editor` (argv); v TUI pak `$VISUAL`, `$EDITOR`, `nano` (když je v `PATH`), jinak `vi`, vše na popředí v terminálu. V GUI bez nastavení použije opener (`xdg-open`), tedy aplikaci podle typu souboru; pevný editor jde nastavit přes `editor`. F4 v archivu otevře dialog „Edit a copy?“ a Enter zkopíruje soubor do druhého panelu se zprávou, že se edituje tam (D-34 c, nic se nezapisuje zpět). Shift+Enter (a menu File → „Open with…“) otevře dialog s příkazem, který se rozdělí jako v shellu, ale bez shellu, a s volbou „Always“, která uloží asociaci `*.přípona`, nebo přesné jméno u souboru bez přípony. Nová vazba F4 = Edit; F10 v keymapě stojí před Alt+F4, aby menu a lišta ukazovaly F10. Lišta kláves má „F4 Edit“.

**Omezení:** výchozí editor v GUI je `xdg-open`, ne přímo aplikace XDG pro `text/plain`: soubor typu HTML se tak otevře v prohlížeči. Vyřeší to nastavení `editor`; přímé hledání aplikace XDG pro `text/plain` přes `.desktop` soubory zůstává otevřené.

**Brány (kroky 3 a 4):** fmt, clippy `-D warnings` (po přesunu `find_program` nad testovací modul), testy debug **362 / 0 / 7** a release **362 / 0 / 7**, `layers`, `fs-audit`, `verify-vendor`, `gui-smoke` 6/6, `tui-smoke` **16/16** — vše PASS. MSRV 1.95 NOT RUN.

**Stav FC.07:** brána ROADMAP (security a streaming testy) splněná. Otevřené zůstávají výchozí editor GUI přes aplikaci XDG pro `text/plain` (viz omezení) a Quick View (FC-VIEW-01, panelový režim; sdílí `frontend::viewer`).

## FC.08 krok 1 — jádro SandboxFS (2026-12-11, §5a, D-16–D-18)

| Testy | RED (`c8613df`) | GREEN (`14dd2ec`) |
|---|---|---|
| `cow.rs` (8, SB-T02): nový sandbox ukáže base a nic nekopíruje (base 4 MiB, sandbox < 64 KiB); zápis, přepsání, mkdir, smazání souboru i adresáře, rename adresáře a souboru, zápis do přesunutého adresáře — otisk base (typ, velikost, mode, mtime, inode, počet odkazů, obsah) beze změny; druhé jméno hardlinku si drží obsah; nezměněné položky se čtou živě z base (není to snímek), smazané zůstanou smazané i po znovuvytvoření v base; rename adresáře se 4 MiB obsahu jen v metadatech (O-SB-04); složené renamy, mkdir na místě smazaného adresáře neukáže starý obsah; metadata overlay položek, žádné `identity` hostitele; odmítnuté změny bez účinku a beze změny generace; úložiště a base se nesmí obsahovat | 8 FAILED | 8/8 |
| `journal.rs` (10 + dítě, SB-T03): změny přežijí zavření i neukončeného zapisovatele; kill (`abort()` v dětském procesu) po `staging` a po přesunu blobu → změna není, staging prázdný, sirotčí blob pryč (test nejdřív ověří, že pád smetí opravdu nechal); kill po zápisu do journalu → změna je (zápis i rename); kill nečinného zapisovatele → zámek uvolní OS, stav ACTIVE na disku, otevření ho obnoví; kill při kompaktaci indexu → nic se neztratí; utržený konec se ořízne přesně za posledním platným záznamem; poškození uprostřed → `recovery_required`, stav RECOVERY_REQUIRED, nic se nesmaže ani nezmění; poškozený index se postaví znovu z journalu; seznam sandboxů ignoruje cizí položky | 10 FAILED | 10/10 |
| `state.rs` (7, §5a.3): create → ACTIVE, close → CLOSED, open → ACTIVE; jeden zapisovatel (`busy`), po jeho konci znovu volno; čtenář bez zámku vidí potvrzené změny a nic nezmění (`policy_denied`), stav nechá být; náhodná 128bit ID, neznámé ID `not_found`; kvóta a label uložené a ověřené (minimum 64 MiB, label 1–128 bajtů bez řídicích znaků); base musí být existující absolutní adresář; base vyměněný za jiný adresář se stejnou cestou se neotevře | 7 FAILED | 7/7 |
| `state.rs` (+1, nalezeno v release běhu GREEN): zavření uvolní zámek hned, i když jiné vlákno procesu právě spouští programy (400 cyklů open/close) | s vypnutým explicitním `unlock` 158–291 × `busy` z 400 (`docs/tdd/FC08-lock-race-RED.txt`) | 0 × `busy`, opakovaně |
| `paths.rs` (5, SB-T09 první část): jen kanonické relativní cesty (`/`, `..`, `.`, `//`, koncové `/`, NUL odmítnuty), bajtově přesné; symlinky v base vypsané, nikdy nenásledované (list, stat, čtení, zápis skrz ně `policy_denied`), přepsání linku vytvoří soubor v overlay, rename linku přesune link, nic mimo base se nezmění; adresář vyměněný za symlink po vytvoření sandboxu se nenásleduje; FIFO vypsané, otevření okamžitě odmítnuté; ne-UTF-8 jména | 5 FAILED | 5/5 |
| jednotkové (2): CRC-32 kontrolní hodnota, kódování záznamu a třídění poškození (konec / uprostřed / mezera v číslování) | — | 2/2 |

**Hotovo:** nový crate `filecraft-sandbox` (jádro, bez GUI; v `cargo xtask layers` i `fs-audit`), bez nové závislosti. `Store` (`$XDG_STATE_HOME/filecraft/sandboxes`, 0700) s `create` / `open_sandbox(id, Write|Read)` / `info` / `list`; `Sandbox` s `list`, `stat`, `open_read`, `write_file`, `create_dir`, `remove`, `rename`, `close`.

- **Index** (`model.rs`): uzly jen pro to, co se liší od base — `Dir{from}` (adresář z base, i přesunutý, nebo nový neprůhledný), `File{blob}`, `Base{from}` (ne-adresář z base pod jiným jménem), `Gone` (tombstone). Předkové uzlu mají vždy uzel, takže změny nezávisí na tom, jestli base ještě drží adresáře nad nimi. `apply` je jediná cesta změny indexu, živě i při replay, a nečte nic kromě záznamu.
- **Pořadí trvalosti** podle §5a.2: data do `staging/` (fsync) → rename do `blobs/` (fsync adresáře) → záznam journalu s CRC-32 (fsync, commit point) → index v paměti. Index se kompaktuje atomicky při `close`. Recovery: replay journalu nad posledním platným indexem, úklid `staging/` a sirotčích blobů; utržený konec ořízne, poškození uprostřed (nebo neaplikovatelný záznam) = RECOVERY_REQUIRED bez mazání. Čtenář nic neořezává ani neuklízí.
- **Base** se čte přes handle po jedné komponentě bez následování symlinků (`open_dir_nofollow`, `open_file` jen běžné soubory); identita base (dev, ino) se ověří při každém otevření. Fingerprint base položky (dev, ino, typ, velikost, mtime, ctime, mode) se zapíše do záznamu při prvním dotyku (O-SB-03), pro Validate/Commit v kroku 4.
- Nový chybový kód `recovery_required`; `DirHandle::open_append` v platformě (journal).
- **Závod zámku s `fork`** (první release běh GREEN: `busy` při znovuotevření hned po zavření): `flock` patří k open file description a proces vzniklý `fork` v jiném vlákně drží kopii deskriptoru až do `exec`, i když má `O_CLOEXEC`. Zavření deskriptoru tak zámek chvíli neuvolní. `WriterLock` proto při zániku volá `unlock` (ten platí pro description, ať drží kopii kdokoli). Totéž by potkalo `fcntl` OFD zámek; týká se i FileCraftu, který spouští programy (Smart Open).

**Odchylky od NÁVRHU §5a.2 bez nové závislosti (ke kontrole uživatelem):** `sandbox.json` místo `sandbox.toml` (formát jako `settings.json`; TOML parser by byla nová závislost); zámek `flock` přes std `File::try_lock` místo `fcntl(F_OFD_SETLK)` — také vázaný na open file description a uvolněný OS při pádu; kontrolní součet záznamů CRC-32 (vlastní, 20 řádků). SHA-256 obsahu (O-SB-03) přijde s prvním copy-up (zatím žádná operace obsah z base nekopíruje: zápis nahrazuje celý soubor), vlastní implementace s vektory FIPS 180-4.

**Brány:** fmt, clippy `-D warnings`, testy debug **395 / 0 / 8** a release **395 / 0 / 8** (+33 sandbox, +1 ignorovaný dětský proces), `layers` (11 jádrových balíků, nově `filecraft-sandbox`), `fs-audit` (32 souborů, nově `crates/sandbox/src`, 3 zdůvodněné výjimky: úložiště, `/dev/urandom`, kontrola vnoření úložiště a base), `verify-vendor`, `gui-smoke` 6/6, `tui-smoke` 16/16 — vše PASS. MSRV 1.95 NOT RUN.

**Zbývá z FC.08:** kvóta a místo (krok 2, SB-T05), zapojení do VFS/enginu, sandboxová session a No Execution (krok 3, SB-T04, AT-FC-AP-05B), diff/validate/commit/discard (krok 4, SB-T06/T07), dokončení SB-T09/T10 (krok 5).

## FC.08 krok 2 — kvóta a místo na disku (2026-12-11, FC-SB-05, §5a.5, D-18)

| Testy | RED (`f727512`) | GREEN (`6a6b951`) |
|---|---|---|
| `quota.rs` (10 + dítě, SB-T05): `used` pokryje vše, co sandbox drží na disku (bloby, journal, index, metadata), živě i po zavření a znovuotevření; známá velikost nad kvótou odmítnuta před čtením dat (`quota_exceeded` s `quota`/`used`/`needed`), beze změny generace, blobů i `staging/`; proud bez velikosti se zastaví do jednoho 4MiB bloku od kvóty, rezervace uvolněna, místo hned znovu k dispozici; uvolněné místo (smazání, přepsání) se odečte; 16 vláken rezervuje souběžně a dostane přesně tolik, kolik se vejde; rezerva disku max(1 GiB, 5 %) — zápis i záznam bez dat odmítnuty s `insufficient_space` (`needed`/`free`/`reserve`), čtení dál funguje; výchozí hodnoty podle D-18; skutečný ENOSPC na 16MiB tmpfs v `unshare -rm`: (a) jiný zapisovatel zaplní disk mezi dvěma kontrolami → `no_space`, `staging/` prázdný, nic rezervováno, další zápis projde, sandbox se znovu otevře; (b) proud přerůstající disk zastaví kontrola po blocích dřív než jádro; (c) známá velikost větší než volné místo odmítnuta předem | 6 FAILED; prošly 2: skutečný ENOSPC (úklid `staging/` byl už z kroku 1) a odečet uvolněného místa (ve scaffoldu triviálně, `used` = 0) | 10/10 |

**Hotovo:** `Quota` (sdílená, `Arc<Mutex>`) s `reserve` → `Reservation` (uvolní se při zániku; `settle` ji ukončí a zapíše novou spotřebu v jednom kroku, aby mezi tím nikdo nepředběhl). Zápis rezervuje předem celou známou velikost, jinak po blocích 4 MiB, plus režii záznamu a růstu indexu; operace bez dat rezervují jen režii. Účtuje se `max(velikost, alokované bloky)` všech souborů sandboxu (změřeno při otevření, pak průběžně: blob po fsync, journal po zápisu, uvolněné bloby) a index jako větší z velikosti na disku a průběžného horního odhadu (`Model::est_bytes`, udržovaný při každé změně uzlu). Rezerva disku (`DiskReserve`, výchozí 1 GiB / 5 %) se kontroluje před každou rezervací a při každém dalším bloku proudu. ENOSPC přeruší zápis bez záznamu, `staging/` se uklidí. V platformě `DirHandle::fs_space` a `allocated`; nový chybový kód `quota_exceeded`.

**Změny testů:** literál `WriteOptions` v `cow.rs` dostal `..WriteOptions::default()` (nové pole `size_hint`); sdílený fixture sandboxových testů má nulovou rezervu disku, aby testy nezávisely na zaplnění disku stroje (FC-QA-04) — rezerva sama se testuje v `quota.rs`. Scénář skutečného ENOSPC z RED: kontrola po blocích teď zastaví proud dřív než jádro, takže test nově simuluje jiného zapisovatele, který disk zaplní až po kontrole (ENOSPC uvnitř bloku); původní průběh je samostatný test (b) s očekáváním `insufficient_space`.

**Brány:** fmt, clippy `-D warnings`, testy debug **405 / 0 / 9** a release **405 / 0 / 9**, `layers`, `fs-audit`, `verify-vendor`, `gui-smoke` 6/6, `tui-smoke` 16/16 — vše PASS. MSRV 1.95 NOT RUN.

**Omezení:** souběžnost je zatím jen na úrovni kvóty (rezervace z více vláken); zápis do sandboxu drží `&mut Sandbox`, takže workery enginu (krok 3) se na zápisu řadí. ENOSPC přímo při zápisu záznamu journalu je ošetřený (oříznutí zpět na předchozí délku), ale bez vlastního testu.

## FC.08 krok 3a — sandboxová session (2026-12-11, FC-SB-01/04/09/12, §5a.4, §5a.8)

Rozhodnutí uživatele 2026-12-11 (návrhy schváleny): v GUI/TUI s `--sandbox` jsou **oba panely jen v sandboxu**; **F8 i Shift+F8** v sandboxu = tombstone v overlay bez koše, s běžným potvrzením (koš až při commitu, D-18); kořen sandboxu v JSON `Location` je **`"rel": "."`**. Krok 3 rozdělen na 3a (tento) a 3b (pack/unpack, Multi-Rename, kolizní dialog, streamované zápisy, průnik s `--root` = AT-FC-AP-05B).

| Testy | RED (`70e7099`) | GREEN (`da3d134`) |
|---|---|---|
| engine `sandbox_session.rs` (8): panely jen v sandboxu (zobrazení `/`, `/docs`, rodič kořene nedosažitelný); LIVE, archiv na LIVE a cizí sandbox `policy_denied`, F5 ven `policy_denied`; F7/F2/F8/Shift+F8 jen v overlay, base beze změny, koš nepoužit; F5 souboru i stromu, F6 jako rename, kolize `already_exists` / `skip`; archiv v sandboxu procházet, číst, F5 z něj; `file.write` create/overwrite/`not_found`, `file.stat`, `size_of` pro prohlížeč; **SB-T04**: `can_launch` false a `file.open`/`edit`/`open_with` nedostupné i když session dostala opener (obě pořadí), skript nic nespustil; `sandbox.inspect` s `review_command` (FC-SB-12); normální session bez sandboxu | 8 FAILED | 8/8 |
| TUI `screen` (+1): indikátor „SANDBOX night-01“, base v panelu, Enter na skriptu otevře interní prohlížeč, nic neběží | FAILED | PASS |
| GUI `access_indicator` (+1): trvalý indikátor „SANDBOX night-01“ místo RESTRICTED, sandbox v panelu | FAILED | PASS |
| launcher (+1): `--sandbox DIR [--quota SIZE] [--label TEXT]`, `--sandbox=DIR`, `--sandbox-open ID`, velikosti (`2GiB`, `64MiB`, `1G`, bajty), chyby (chybějící hodnota, obě volby, `--quota`/`--label` bez `--sandbox`, špatné ID, adresáře panelů se sandboxem), `--review` → FC.10 | FAILED | PASS |
| `startup_gate` (+1, **přidáno během GREEN, bez RED**): chybějící base, soubor místo adresáře, neznámé ID, `--root` se sandboxem, kvóta pod minimem, `--review` → exit 2 s kódem | — | PASS |
| `scripts/tui-smoke.py` (+8, **přidáno během GREEN, bez RED**): skutečný pseudoterminál: indikátor a base, F7 jen v overlay, Enter na skriptu nic nespustí, F10 exit 0 a sandbox CLOSED, `--sandbox-open` pokračuje (vidí `made`), chybějící base exit 2 | — | 24/24 |

**Hotovo:** VFS obsluhuje `Location::Sandbox` session (list, stat, child, parent, čtení, okna prohlížeče, archivy uvnitř sandboxu jako kontejner); `NoLocal` odmítne každé lokální čtení. `Context::with_sandbox` (jen launcher): engine má `NoHost` scope (žádná hostitelská cesta), každý požadavek se před handlerem projde na umístění mimo sandbox, `Launch` je zakázaný i po pozdějším `with_launch`. Modul `engine/sandbox.rs`: mkdir, odstranění, rename, F5/F6 (kopie streamuje se známou velikostí do kvóty, přesun = rename), `file.write`, `sandbox.inspect`, Ctrl+L jako cesta v sandboxu. `operation.recover` a `session.save/restore` v sandboxové session odmítnuty. `filecraft-sandbox::Shared` (zámek na volání, zavření při konci session → CLOSED). Launcher otevře/vytvoří sandbox před čímkoli dalším (ID vypíše na stderr), panely na kořen, bez recovery a relace.

**Změny testů (chyby testů z RED):** `nav.list` nevrací `location` — test teď porovná výpis po `nav.parent` s kořenem; GUI kreslí jméno a příponu ve zvláštních sloupcích — test hledá `notes` místo `notes.txt`.

**Omezení (3b):** kolize v sandboxu bez dialogu (jen `skip`/`overwrite`/selhání), `file.write_begin…` (streamované zápisy, MCP) ani pack/unpack/Multi-Rename v sandboxu zatím nejsou (`unsupported`), symlinky se do sandboxu nekopírují, kombinace s `--root` končí exit 2.

**Brány:** fmt, clippy `-D warnings`, testy debug **417 / 0 / 9** a release **417 / 0 / 9**, `layers`, `fs-audit`, `verify-vendor`, `gui-smoke` 6/6, `tui-smoke` **24/24** — vše PASS. MSRV 1.95 NOT RUN.

## FC.08 krok 3b — dávkový rename, streamované zápisy, pack/unpack, Multi-Rename, kolize, root + sandbox (2026-12-11, AT-FC-AP-05B)

| Testy | RED (`1274d70`) | GREEN (`b4d0056`) |
|---|---|---|
| `crates/sandbox/tests/batch.rs` (8): prohození dvou jmen jako jedna změna bez dočasných jmen (i po znovuotevření); cyklus s adresářem a novým jménem; odmítnuté dávky (cíl dvakrát, zdroj dvakrát, cíl, který zůstává, chybějící zdroj, cíl uvnitř zdroje, chybějící rodič) beze změny generace, prázdná dávka nic nezapíše; streamovaný zápis neviditelný do commitu, jedna změna, rezervace vrácena, `staging/` prázdný; zahozený zápis nezanechá nic; begin i commit kontrolují cíl (create nikdy nepřepíše, co mezitím vzniklo; rodič zmizel → `not_found`; odmítnutý commit uklidí); zápis umí `seek` jako soubor; proud zastaví kvóta (`io::ErrorKind::QuotaExceeded`) | 8 FAILED | 8/8 |
| engine `sandbox_session.rs` (+3): `file.write_begin/chunk/commit/abort` do overlay (neviditelné do commitu, `already_exists`, abort, `expected` → `stale_generation` když se soubor mezitím změnil); `archive.unpack` ZIP do podadresáře a `archive.pack` ZIP i TAR.GZ uvnitř sandboxu (čitelné jako archiv, existující cíl `already_exists`), base beze změny; Multi-Rename (`rename.preview/apply`) jako jedna změna a jeho undo | 3 FAILED | 3/3 |
| engine `sandbox_queue.rs` (1): v interaktivní session je F5/F6 operace fronty; kolize se ptá dialogem o cestě v sandboxu (overwrite/skip/cancel), odpovědi se provedou, report počítá kopie a přeskočení, selhání nesou sandboxové umístění | FAILED | PASS |
| TUI `screen` (+1), GUI `access_indicator` (+1): root + sandbox → oba indikátory nezávisle; v TUI F7 pod read-only rootem jde do overlay | FAILED | PASS |
| `startup_gate` (změněn): `--root` + `--sandbox` mimo čitelnou oblast rootu a `--sandbox-open` sandboxu s base mimo root → exit 2 `policy_denied` (dřív: kombinace vždy exit 2) | FAILED | PASS |
| `tui-smoke.py` (+3): `--root W --sandbox a` ve skutečném terminálu — oba indikátory, F7 jen v overlay, F10 exit 0 | 2 FAIL | 27/27 |

**Hotovo:**
- `filecraft-sandbox`: `rename_batch` — celá dávka je jeden záznam journalu (`renames`); `apply` nejdřív vyjme všechny zdroje i s podstromy, pak skryje uvolněná místa a vloží cíle, takže prohození ani cyklus nepotřebují dočasná jména a nic nezůstane napůl. `Staged` (`begin_write` → `Write`/`Seek` → `commit_write`): soukromý soubor ve `staging/`, rezervace kvóty předem nebo po 4 MiB, kontrola rezervy disku, při zahození úklid. `write_file` je teď `begin_write` + kopie + `commit_write` — stejné body pádu a stejné testy pádů i kvóty jako dřív (všechny dál zelené).
- engine: F5/F6 do sandboxu jako job fronty (`SbCopy`) s kolizním dialogem (overwrite/skip/cancel, „platí pro zbytek“); bez frontendu okamžitě jako dosud. `Report` má nově `located` (selhání podle umístění), takže selhání v sandboxu se neukazují jako hostitelské cesty. Streamované zápisy, `archive.pack` (`filecraft_vfs::pack_locations` píše archiv čtený přes VFS do libovolného `Write + Seek`, tady do `Staged`), `archive.unpack` (F5 vrchních položek archivu, volitelně do podadresáře), Multi-Rename přes `rename_batch` včetně undo.
- AT-FC-AP-05B: `--root …` + `--sandbox DIR` / `--sandbox-open ID` — base musí ležet v čitelné oblasti rootu (kanonická cesta), jinak exit 2 `policy_denied`; sandbox nikdy nerozšíří root. Politika zůstává v Contextu (indikátor, později write scope commitu), ale v sandboxové session nesnižuje zápis do overlay. GUI i TUI ukazují RESTRICTED SESSION a SANDBOX nezávisle vedle sebe.

**Změny testů:** `sandbox_queue.rs` — první release běh GREEN odhalil chybu synchronizace testu: hned po odpovědi může operace ještě hlásit `waiting_decision`, i když stará otázka už zmizela; test teď čeká na další otázku samotnou (subjekt `dst/b.txt`), pak 5× za sebou zeleně v release. Jednoprvková smyčka ve `startup_gate.rs` přepsaná kvůli clippy (beze změny významu).

**Brány:** fmt, clippy `-D warnings`, testy debug **431 / 0 / 9** a release **431 / 0 / 9**, `layers`, `fs-audit`, `verify-vendor`, `gui-smoke` 6/6, `tui-smoke` **27/27** — vše PASS. MSRV 1.95 NOT RUN.

**Omezení:** kolizní dialog v sandboxu nabízí jen overwrite/skip/cancel (podmíněné varianty lokálního dialogu potřebují fakta, která kopie do sandboxu zatím nesbírá); symlinky a speciální soubory se do sandboxu nekopírují ani nebalí; Multi-Rename v sandboxu běží synchronně (jen metadata, jeden záznam). Commit s write scope rootu, „nepovolený commit“ a „interní staging neviditelný“ z AT-FC-AP-05B patří do kroku 4.

## FC.08 krok 4 — diff, validate, commit, discard, obnova commitu (2026-12-11, FC-SB-06/07, §5a.3/§5a.6/§5a.7, SB-T06, SB-T07, AT-FC-AP-05B)

| Testy | RED (`9248916`) | GREEN (`ae13947`) |
|---|---|---|
| `crates/sandbox/tests/diff.rs` (8, SB-T06): nový sandbox bez změn, `All` ukáže base jako UNCHANGED s velikostmi; každý druh změny jednou (CREATED soubor/adresář, MODIFIED s velikostí před/po, DELETED soubor i adresář jako jedna změna, RENAMED soubor do nového adresáře a adresář bez výpisu obsahu) s počty; create→delete se ruší (i přes rename a smazání nového adresáře), journal přitom drží celou historii (journal ≠ diff); řetěz renamů se skládá (a→b→c = a→c, k→k2→k = nic, přejmenovaný adresář a soubor z něj vystěhovaný); MODIFIED uvnitř přejmenovaného adresáře nese původní cestu; smazáno a znovu zapsáno = MODIFIED, adresář nahrazený souborem = DELETED + CREATED, přejmenováno a staré jméno nově obsazené = RENAMED + CREATED, prohození = dva RENAMED; smazaný adresář s dítětem vystěhovaným ven = DELETED + RENAMED; stránkování, `next`, celkové počty z enginu, řazení podle cesty, čtenář vidí stejný diff, `journal` po stránkách | 8 FAILED | 8/8 |
| `crates/sandbox/tests/commit.rs` (14 + dítě, SB-T07): commit udělá z base přesně to, co sandbox ukazoval (žádné zbytky stagingu), přejmenovaný adresář má stále stejný inode (rename, ne kopie), smazané v koši; prohození a cyklus s adresářem i se soubory v různé hloubce; MODIFIED nese mode a mtime ze sandboxu; konflikty (soubor změněný v base, cílové jméno mezitím vzniklé v base, zdroj smazaný v base) s kódy a cestami → `conflict`, base beze změny, zpět REVIEW a po zavření CLOSED; nesouvisející změny base nejsou konflikt a přežijí; write scope a koš zkontrolované předem (`policy_denied`, `trash_unavailable`); writer a review se vylučují (`busy`), review po spadlém writeru nejdřív přehraje journal, `stale_generation` pro starší i novější generaci, zahozená review = CLOSED; prázdný commit; discard smaže overlay, journal a index, nikdy base, stav DISCARDED, další otevření `invalid_transition`; selhání před první změnou → REVIEW, po ní → RECOVERY_REQUIRED (nikdy úspěch) a `recover` dokončí; **skutečný kill** dítěte po druhém kroku (krok proveden, nezapsán) → COMMITTING, otevření/review → RECOVERY_REQUIRED, `recover` dokončí přesně do stavu sandboxu; kill po zápisu plánu, před první změnou → `recover` vrátí CLOSED, base beze změny, sandbox pokračuje | 14 FAILED | 14/14 |
| engine `sandbox_commit.rs` (7): owner `sandbox.list/diff/journal/validate/commit` přes katalog (počty, `from_rel`/`to_rel`, potvrzení opsáním ID — chybí/špatně `invalid_params`, `stale_generation`), smazané do XDG koše s `.trashinfo`; konflikt s důvody v `details`, stav zůstane CLOSED; discard s potvrzením; **sandboxová session nikdy necommituje ani nezahazuje sama sebe** (`policy_denied` pro list/validate/commit/discard/`operation.recover`, v `list_commands` nedostupné; vlastní diff a journal ano, cizí sandbox ne); bez úložiště `unsupported_context`, chybějící/špatné/neznámé ID; zapisovatel drží zámek → `busy`, diff čte bez zámku; **AT-FC-AP-05B**: omezený owner (`--root R --read-root ./work --write-root ./work/out`) — změna mimo write scope je konflikt `policy_denied` a nic se nezmění, smazání potřebuje koš uvnitř zapisovatelné oblasti (`trash_unavailable`), uvnitř scope commit projde; sandbox nad base mimo root není vidět v `sandbox.list` a validate/commit/discard dostanou `policy_denied`; žádná hostitelská cesta na drátě | 7 FAILED | 7/7 |
| jednotkový `steps_round_trip` (plán commitu ↔ JSON, předci a hloubka cest) | — | PASS |

**Hotovo:**
- **Diff** (`Sandbox::diff`, `filecraft-sandbox/src/review.rs`) se počítá jen z indexu: identita položky base = její cesta v base. Uzel `Dir{from}`/`Base{from}` na jiném místě, než kam by `from` přirozeně patřil (`Model::natural`), je RENAMED; uzel, který na svém místě ukazuje něco jiného, skrývá přirozenou položku base — ta je DELETED, pokud ji neukazuje jiný uzel a sandbox ji při první změně viděl (otisk O-SB-03; bez otisku tam nic nebylo, proto se create→delete ruší). Soubor na místě souboru, který nic jiného neukazuje, je MODIFIED, jinak CREATED. Renamy se skládají, protože uzel nese identitu, ne historii. `All` přidá UNCHANGED (čte base). `journal` vrací historii po stránkách (cesty jako text).
- **Validate** (`Review::validate`): otisky dotčených položek base a adresářů nad nimi (identita vždy; velikost, mtime, ctime a mode u ne-adresářů — adresáře jen identita, protože sandbox base ukazuje živě), cíle, kde mezitím něco vzniklo, renamy přes hranici souborového systému, místo na disku base, právo měnit položky v dotčených adresářích (`DirHandle::can_change_entries`, `faccessat(AT_EACCESS)`), write scope a koš volajícího (`CommitEnv`).
- **Plán commitu**: fáze 1 od nejhlubší cesty base na původních cestách — přejmenované položky do soukromého adresáře `.filecraft-commit-<id8>` v kořeni base, smazané do koše (dítě vystěhované ze smazaného adresáře je hlouběji, takže je venku dřív); fáze 2 od nejmělčí cesty na cílových cestách — umístění a nové adresáře; fáze 3 obsah souborů přes soukromý soubor vedle cíle (fsync, mode, mtime) a `rename` (MODIFIED) nebo `linkat` bez přepsání (CREATED). Přejmenovaný adresář zůstává stejný inode.
- **Commit** (`Review::commit`): stav REVIEW, kontrola generace, znovu validace, plán do `commit.jsonl` (CRC jako journal) a teprve pak COMMITTING; každý hotový krok má záznam. Každý krok umí poznat, že už proběhl, takže `Store::recover` (`operation.recover {sandbox}`) pokračuje po pádu i po chybě; když se base nezměnila, vrátí sandbox do CLOSED. Selhání před první změnou → REVIEW, po ní → RECOVERY_REQUIRED s `done`/`steps` v detailu. Body pádu `sandbox.commit_planned`, `sandbox.commit_step<i>`.
- **Automat** (§5a.3): `Store::review` (CLOSED → REVIEW, výhradní zámek; ACTIVE/REVIEW po mrtvém procesu = zastaralý stav, journal se přehraje), zahozená/zavřená review → CLOSED, COMMITTING se zámkem volným (proces umřel) → RECOVERY_REQUIRED, discard jen z REVIEW (overlay, journal, index, plán pryč; `sandbox.json` zůstává se stavem DISCARDED).
- **Engine**: `sandbox.list`, `sandbox.diff`, `sandbox.journal` (v sandboxové session vlastní sandbox), `sandbox.validate`, `sandbox.commit`, `sandbox.discard` (owner, potvrzení = opsané ID), `operation.recover {sandbox}`; `Context::with_sandbox_store`, launcher ho dává běžné (ne sandboxové) relaci. Scope `Owner` je v sandboxové session vždy odepřen. Omezený owner: jen sandboxy nad base v čitelné oblasti rootu, každý krok commitu projde write scope (`AccessPolicy::allows(Write)`, deklarovaný grant se nepřesouvá ani nemaže), koš jen uvnitř zapisovatelné oblasti. Nový chybový kód `conflict`.

**Odchylky a body k rozhodnutí uživatele:**
Rozhodnuto uživatelem 2026-12-11 (D-35): body 1 a 2 schváleny, 3 jen smazané do koše, 4 a 5 vyřešeny v kroku 5.

1. Commit běží v enginu **synchronně** s vlastním journalem commitu (`commit.jsonl` v úložišti sandboxu), ne jako job fronty FC-FS-07; mazání jde přes `filecraft_ops::trash_in` (s journalem koše). Průběh ve frontě a dialog patří k Change Review (FC.10).
2. Renamy během commitu jdou přes soukromý adresář v **kořeni base** → omezená relace potřebuje zápis do kořene base, jinak Validate hlásí `policy_denied` u `.filecraft-commit-…`.
3. MODIFIED **nahrazuje původní soubor atomicky bez koše** (koš jen pro DELETED, D-18). Případně lze původní verzi dávat do koše také.
4. Po commitu zůstávají data sandboxu v úložišti (stav COMMITTED); příkaz na smazání interních dat zatím není.
5. Base v `sandbox.list` omezeného ownera se porovnává lexikálně s rootem (jako `virtual_of`); kroky commitu jdou přes vlastní handle sandboxu (po komponentách bez symlinků), ne přes omezený handle rootu.

**Brány:** fmt, clippy `-D warnings`, testy debug **461 / 0 / 10** a release **461 / 0 / 10** (+29 nových testů, +1 jednotkový, +1 ignorované dítě), `layers`, `fs-audit` (34 souborů), `verify-vendor`, `gui-smoke` 6/6, `tui-smoke` 27/27 — vše PASS. MSRV 1.95 NOT RUN.

**Zbývá z FC.08:** krok 5 — SB-T09 (hostile cesty, TOCTOU, hardlinky, archivy), SB-T10 (velké soubory, platformní rozdíly) a dokumenty. Z kroku 3b dál platí: kolizní dialog v sandboxu bez podmíněných variant, symlinky se do sandboxu nekopírují ani nebalí, Multi-Rename v sandboxu synchronně.

## FC.08 krok 5 — SB-T09, SB-T10, úklid po commitu, base přes symlink (2026-12-11, FC-SB-09/10, D-35)

Rozhodnutí uživatele k bodům kroku 4 (D-35): 1 a 2 schváleno; 3 — do koše jen smazané položky (beze změny); 4 — řešení nechal na Claude; 5 — „pokud je to bloker, teď, jinak na konec FC.09“: RED test ukázal skutečnou mezeru (cesta base přes symlink uvnitř rootu ven z něj → omezený owner sandbox viděl a commitnul by mimo root), a protože patří přímo do SB-T09, je opravená v tomto kroku.

| Testy | RED (`dbc969b`) | GREEN (`505aaf2`) |
|---|---|---|
| `crates/sandbox/tests/hostile.rs` (4, SB-T09): adresář v base vyměněný za symlink ven **před** commitem → Validate i commit `conflict`, venku nic; **během** commitu (hook v bodě `sandbox.commit_planned`, po poslední validaci) → commit selže, nikdy COMMITTED, venku nic, do koše nic; hardlinky base ↔ venek: MODIFIED je nový inode (druhé jméno venku i v base drží starý obsah), smazání do koše nezmění venkovní jméno; jména bajt po bajtu (ne-UTF-8, nový řádek, `\:*`, mezery, 255 bajtů, Unicode, rename do ne-UTF-8 adresáře) | 4/4 PASS (chování už bylo správné) | 4/4 |
| `crates/sandbox/tests/large.rs` (1, SB-T10): 384 MiB proudem do sandboxu, zpět ven, rename jen v metadatech, commit do base; každý bajt ověřen, `VmHWM` procesu naroste < 64 MiB | PASS | PASS |
| `crates/sandbox/tests/platform.rs` (2 + dítě, SB-T10): base na tmpfs (jiný FS než úložiště) s dalším tmpfs uvnitř, v `unshare -rm` — celý cyklus včetně zápisu na vnitřní mount; rename přes vnitřní mount oběma směry = 2× `cross_device`, commit `conflict`, nic nezměněno | 2/2 PASS | 2/2 |
| `crates/sandbox/tests/retention.rs` (3, D-35 bod 4): commit uvolní bloby, staging a index, zůstane `sandbox.json` + journal + `commit.jsonl`, `used` < 64 KiB; totéž po `recover` přerušeného commitu; `Store::remove` — writer drží → `busy`, CLOSED → `invalid_transition`, DISCARDED a COMMITTED → adresář pryč, base beze změny, výsledek commitu v base zůstává, podruhé `not_found` | 3 FAILED | 3/3 |
| engine `sandbox_commit.rs` (+3): **base přes symlink mimo root** — omezený owner ho nevidí v `sandbox.list`, diff/validate/commit/discard/recover `policy_denied`, venku nic, tentýž owner commitne sandbox nad skutečnou cestou v rootu; `sandbox.remove` s potvrzením (CLOSED `invalid_transition`, bez/špatné potvrzení `invalid_params`, po commitu `used` < 64 KiB, `removed: true`, `not_found`, i po discard); sandboxová session `sandbox.remove` `policy_denied` a v `list_commands` nedostupný | 3 FAILED | 3/3 |
| engine `sandbox_session.rs` (+2, SB-T09): hostile TAR rozbalený v sandboxu (`..`, absolutní jméno, symlink ven a soubor skrz něj, hardlink, FIFO) — v overlay jen `good.txt`/`abs.txt`/…, žádný `..`, symlink ani FIFO, nic skrz link, base a okolí beze změny; hostile umístění (`../`, `/`, `a/../../`, `//`, `./`, koncové `/`) a jména (`..`, `.`, `a/b`, `../up`, prázdné) odmítnuta bez účinku, cizí sandbox `policy_denied` | 2/2 PASS | 2/2 |

**Hotovo:**
- **Úklid po commitu (D-35 bod 4):** přechodem do COMMITTED (commit i `recover`) sandbox uvolní obsah overlay — bloby, staging, index; obsah už je v base. Úklid je best effort, commit je hotový tak jako tak. Nový `Store::remove` a owner příkaz **`sandbox.remove {id, confirm}`** (potvrzení = opsané ID) smaže záznam COMMITTED/DISCARDED sandboxu: nejdřív zámek (`busy`), pak přejmenování adresáře mimo jmenný prostor ID (`.removing-<id>`), pak smazání; zbytky po pádu uklidí další `remove`. Base nikdy. SPEC §5a.3 a §5a.7 doplněny.
- **Base podle identity (D-35 bod 5):** `Info` nese `base_id`; omezený owner otevře base přes scope relace (pod připnutým rootem, `openat2` bez symlinků, právo čtení) a porovná identitu s tou, nad kterou sandbox vznikl. Textové porovnání cest (`virtual_of`) zůstává jen jako první síto. Write scope commitu (`may_write`) je pak lexikálně správný, protože cesta base je ověřeně bez symlinků pod rootem.
- Testovací hooky `filecraft_sandbox::race::{set, clear}` v bodech pádu (jen feature `fault-injection`).

**Změny testů:** `catalog_policy.rs` — seznam příkazů ze SPEC rozšířen o `sandbox.remove` (nový příkaz ve SPEC §5a.7, D-35; rozšíření, ne oslabení). `tests/common` sandboxu má sdílené `TrashEnv` (přidáno, nic nezměněno).

**Omezení:** úklid po COMMITTED nemá vlastní test pádu uprostřed (zbytky řeší `remove`); mezi kontrolou identity base a commitem může base z rootu přesunout jen jiný proces s přístupem k hostiteli (aplikační izolace, §5a.4). Nativní Windows/macOS NOT RUN (O-SB-02, D-18).

**Brány:** fmt, clippy `-D warnings`, testy debug **476 / 0 / 11** a release **476 / 0 / 11** (+15 testů, +1 ignorované dítě), `layers`, `fs-audit` (34 souborů), `verify-vendor`, `gui-smoke` 6/6, `tui-smoke` 27/27 — vše PASS. MSRV 1.95 NOT RUN.

**FC.08 hotové.** Přenáší se dál: kolizní dialog v sandboxu bez podmíněných variant, symlinky se do sandboxu nekopírují ani nebalí, Multi-Rename v sandboxu synchronně, průběh commitu ve frontě a Change Review (FC.10), SB-T01/SB-T08 a FC-DOC-01 (FC.09).


## FC.09 krok 1 — `filecraft-cli` a společný inspect (2026-12-11, FC-CLI-01, §5a.4, §5a.8, AT-FC-AP-06C část)

Krok odsouhlasený uživatelem 2026-12-11 („pokročíš dál? Další je FC.09“) spolu s plánem čtyř kroků FC.09.

| Testy | RED (`7fbb72e`) | GREEN |
|---|---|---|
| `apps/filecraft-cli/tests/cli.rs` (9, skutečná binárka): `list-commands` jako jedna odpověď (schéma, dostupnost: `file.open` a UI příkazy nedostupné), `run --cmd` v pořadí s `cli-N` request ID, třídy exit kódů (2 použití/schéma včetně `unsupported_context`, 1 provozní chyba, 3 politika, 4 partial, `--help`/`--version` = 0), script (pole i JSON Lines ze stdin, stop-on-error, `--continue`, žádný rollback, vlastní `request_id`), vadný nebo příliš velký script nespustí nic (neplatný JSON, neznámé pole, hloubka, 10 001 příkazů, příkaz > 1 MiB), access gate před vším (exit 2, nic nevytvořeno) a omezený běh jen ve virtuálních cestách (kanárek rootu na stdout nikdy), `inspect` s politikou, `--sandbox-open` = role agenta (merged view od kořene sandboxu, base netknutá, host/launch/commit/discard `policy_denied`, owner příkazy exit 2, druhý zapisovatel `busy` exit 1, `--sandbox` a špatné ID exit 2), owner `sandbox list/inspect/diff/journal/validate` a `commit/discard/remove` jen s potvrzením na terminálu (bez TTY `policy_denied` exit 3 i s ID na stdin; v pseudoterminálu `script(1)` špatná odpověď = exit 4 a nic, správné ID = commit, pak `remove`) | 9 FAILED | 9/9 |
| engine `inspect.rs` (2): `session.inspect` nese `access` (virtuální root `/`, logické granty, pending, `launch`) a `sandbox` (ID, label, `review_command`, `diff_command`, FC-SB-12); automation bez hostitelské cesty, inspect nic nematerializuje; agent `sandbox.inspect` jen vlastní (cizí `policy_denied`), owner podle ID bez zámku (i ACTIVE), bez ID/špatné ID `invalid_params`, neznámé `not_found` | 2 FAILED | 2/2 |

**Hotovo:**
- **`filecraft-cli`**: `[ACCESS] [--sandbox-open ID] list-commands | inspect | run (--cmd ID[=JSON])… | run --script FILE|- [--continue] | sandbox …`. Na stdout jen řádky odpovědí (envelope), diagnostika a upozornění na stderr. Exit kódy podle návrhu §11.2: 0 / 1 provozní (i `state: failed`) / 2 použití a schéma (`invalid_request`, `unknown_command`, `invalid_params`, `unsupported_context`, `unimplemented`) / 3 `policy_denied` / 4 `partial`, `cancelled`, `recovery_required`. Celý vstup (script nebo všechny `--cmd`) se zkontroluje dřív, než běží první příkaz (velikost 1 MiB na příkaz, hloubka, 10 000 příkazů, 64 MiB scriptu). CLI čeká na každou operaci (synchronní běh).
- Bez rootu běží CLI jako lokální člověk (standardní režim, bez spouštění programů), s `--root` omezeně (`LaunchKind::Local`, ADDON tabulka). Volby patří před příkaz: první slovo příkazu (nebo `--`) ukončí seznam `--read-root`/`--write-root`.
- **Owner:** `sandbox list|inspect|diff|journal|validate`; `commit|discard|remove` jen na terminálu (stdin i stderr TTY), po souhrnu změn (počty a prvních 20 položek) se opisuje ID; commit si generaci vezme z validate těsně předtím a při konfliktu nic nedělá.
- **Agent:** `--sandbox-open ID` otevře sandbox jako jediný zapisovatel, oba panely na kořeni sandboxu (stejně jako GUI/TUI).
- Engine: `session.inspect` vrací i `access` a `sandbox` (jeden inspect pro CLI `inspect` a MCP `inspect_state`); `sandbox.inspect` bere volitelné `id` (owner čte bez zámku). Nový modul `filecraft_engine::launch` (XDG adresáře, access gate, otevření sandboxu, `parse_size`) sdílený třemi launchery; desktop launcher ho používá místo vlastních kopií. `filecraft_model::json_depth_exceeds` je veřejné (kontrola celých vstupů adaptérů).

**Změny testů a odchylky:**
1. RED testy čekaly v CLI `inspect` skutečný root pro lokální (lidské) spuštění. Hranice drátu ale převádí na virtuální cesty a čistí hostitelské rooty ze všeho textu, a ADDON chce paritu CLI `inspect` ↔ MCP `inspect_state`; skutečný root zůstává jen v detailu indikátoru desktopu. Oba testy upraveny před GREEN (`root: "/"`).
2. RED test čekal, že kolize bez odpovědi zruší kopii (exit 4). Neinteraktivní běh ji ale od FC.03 hlásí jako selhání položky (`already_exists`, `state: failed` → exit 1); exit 4 ověřuje kopie dvou položek, z nichž jedna koliduje (`partial`). Chování enginu beze změny.
3. **K rozhodnutí:** potvrzení owner akcí = opsat celé ID na terminálu; neinteraktivní cesta (např. `--yes`) záměrně není (§5a.4).

**Brány:** testy debug **487 / 0 / 11**, release **487 / 0 / 11** (+11), clippy `-D warnings`, fmt, `layers`, `fs-audit` (35 souborů) — PASS. Úplná sada bran (gui/tui smoke, verify-vendor) na konci kroku 2.

## FC.09 krok 2 — `filecraft-mcp` (2026-12-11, FC-MCP-01/02, FC-SEC-05, ADDON FC-AP-01)

**Verze protokolu (ověřeno 2026-12-11 na modelcontextprotocol.io):** aktuální revize MCP je **2026-07-28** — bezstavová, bez `initialize`, každý požadavek nese v `_meta` `io.modelcontextprotocol/protocolVersion`, `clientInfo` a `clientCapabilities`, server musí umět `server/discover`, nepodporovanou verzi hlásí `-32022` se seznamem podporovaných, výsledky nesou `resultType`, `tools/list` navíc `ttlMs` a `cacheScope`. Starší revize se zahajují `initialize`. FileCraft je **dual-era**: 2026-07-28 bezstavově a 2025-11-25 / 2025-06-18 po `initialize` (zbytek procesu).

| Testy | RED (`80e3bbf`) | GREEN |
|---|---|---|
| `apps/filecraft-mcp/tests/protocol.rs` (8, skutečný stdio klient `tests/common`): start jen s rootem nebo sandboxem (jinak exit 2, nic nevytvořeno, nic na stdout), `--help`, konec stdin = exit 0; `server/discover` (verze, schopnosti, `serverInfo` v `_meta`, instrukce), `tools/list` (4 nástroje abecedně, `inputSchema`, `ttlMs`/`cacheScope`), `list_commands` (samotný root nedává MCP zápis, žádné spouštění ani konfigurace), `execute` ve virtuálních cestách, `inspect_state` bez hostitelské cesty; neznámá verze `-32022` s `supported`/`requested`, starší verze v `_meta` taky, požadavek bez verze a bez `initialize` `-32600` se seznamem verzí; `initialize` 2025-06-18 (starý tvar výsledku, `notifications/initialized` bez odpovědi, `ping`), neznámá starší verze → 2025-11-25; JSON-RPC chyby zvlášť od chyb nástroje (`-32700`, dávka JSON-RPC `-32600`, `jsonrpc` 1.0, `-32601`, neznámý nástroj a špatné argumenty `-32602`, chyba enginu = `isError` se strukturovanou chybou), zpráva > 8 MiB a hloubka 200 odmítnuty a server běží dál; `batch` v pořadí, stop-on-error s `stopped_at`, `on_error: continue`, bez rollbacku, max 100; **operace jako handle** (kopie 8 MiB → `operation_id` → `completed`; kolize s `on_collision: ask` čeká na rozhodnutí, agent odpoví `operation.resolve_collision`; zrušení během čekání nic nezmění; `operation.list` jen joby relace); varování pending grantu na stderr, stdout jen protokol | 8 FAILED | 8/8 |

**Hotovo:**
- **`filecraft-mcp-adapter`** (`crates/mcp`): JSON-RPC 2.0 nad engine bez MCP SDK (bez nové závislosti). Nástroje `list_commands`, `execute` (`{command, params?, request_id?}` → envelope; `isError` = `status: error`), `batch` (≤ 100, `on_error: stop|continue`, celý tvar zkontrolován předem), `inspect_state` (= `session.inspect`). Výsledek nástroje nese envelope jako `structuredContent` i jako text. Řádek ze stdin se čte omezeně (8 MiB; delší se zahodí s `-32600`), hloubka JSON 64, žádné JSON-RPC dávky. Odpovídá jen na požadavky (notifikace bez odpovědi); hlášení enginu jdou na stderr.
- **`filecraft-mcp`**: `[ACCESS] [--sandbox DIR [--quota SIZE] [--label TEXT] | --sandbox-open ID]`. Access gate s `LaunchKind::Automation` (samotný root = jen čtení podle ADDON; zápis až s `--write-root`), bez rootu i sandboxu exit 2. Kontext `Context::automation` (nebo `Context::sandbox_agent`, krok 3) + **operace na pozadí**.
- Engine: `Context::with_background_operations()` — souborové operace (kopie, přesun, koš, mazání, balení, rozbalení, zápis do ZIPu, Multi-Rename) vracejí `operation_id` jako na desktopu, výpisy zůstávají synchronní; `on_collision: ask` je dovolené, kde operace běží na pozadí (klient odpovídá přes `operation.resolve_collision`), výchozí politika mimo desktop zůstává `fail`. `Context::sandbox_agent(sb)` (role `sandbox-agent`, §5a.4) — připraveno pro krok 3.

**Body k rozhodnutí:**
1. Verze protokolu: 2026-07-28 + 2025-11-25 + 2025-06-18 (dual-era). Starší (2025-03-26, 2024-11-05) nepodporuji — dostanou nabídku 2025-11-25.
2. Žádné MCP Tasks extension (`io.modelcontextprotocol/tasks`): asynchronní operace jsou handle v katalogu (`operation.status/cancel`), jak chce FC-MCP-02. Notifikace průběhu (`notifications/progress`) zatím neposílám — klient se ptá `operation.status`.
3. Limity: zpráva 8 MiB (obsahové API má max 1 MiB dat, hex/base64 to zdvojí), hloubka 64, `batch` 100.

**Brány:** fmt, clippy `-D warnings`, testy debug **495 / 0 / 11** a release **495 / 0 / 11** (+8), `layers`, `fs-audit` (35 souborů), `verify-vendor`, `gui-smoke` 6/6, `tui-smoke` 27/27 — vše PASS. MSRV 1.95 NOT RUN.

## FC.09 krok 3 — akceptace přes skutečného MCP klienta (2026-12-11, SB-T01, SB-T08, FC-SB-11, FC-MCP-03/04, AT-FC-AP-06C)

| Testy | RED (`598d332`) | GREEN (`c4de2e7`) |
|---|---|---|
| `apps/filecraft-mcp/tests/sb_t01.rs` (SB-T01): stejná práce (F7, Shift+F6, F8) klávesami ve sdílené vrstvě `filecraft-frontend`, přes `filecraft-cli --sandbox-open` a přes `filecraft-mcp --sandbox-open` → stejný diff i merged view, base netknutá | 1 FAILED — **skutečná chyba:** Shift+F6 v sandboxu (i v archivu) potichu nic neudělal | 1/1 |
| `sandbox_agent.rs` (5): SB-T08 (agent pracuje bez potvrzení jen v overlay; host, cizí sandbox, owner příkazy, spouštění, `direct`, recovery, konfigurace = `policy_denied` přes `execute` i schované v `batch`; kvóta 64 MiB drží, nic ji nezvýší), jeden zapisovatel + SIGKILL serveru bez ztráty, **FC-SB-11** (clientInfo moderní i legacy, sanitizace, délka 64, záznam v `sandbox.json` a v každém journal záznamu), archivy přes MCP (vnoření, čtení po rozsazích, kopie ven, zápis dovnitř odmítnut), Multi-Rename přes MCP v LIVE i v sandboxu | 1 FAILED (FC-SB-11), 4 PASS (chování už bylo) | 5/5 |
| `ap_06c.rs` (2, AT-FC-AP-06C, psáno po RED): parita CLI `inspect` ↔ MCP `inspect_state` (liší se jen `launch`), bez hostitelských cest, stránkování, odmítnutí mimo granty bez orákula existence | — | 2/2 napoprvé |

**Hotovo:** `filecraft_sandbox::Agent` + `Sandbox::declare_agent`, `agent` v `sandbox.inspect`/`sandbox.list` (`declared: true`) a v `sandbox.journal`; MCP server zapíše klienta při každé změně `clientInfo`; frontend Shift+F6 posílá `source` přes `Engine::child_location` pro jakékoli místo.

**Brány:** clippy, fmt, testy debug **503 / 0 / 11**, release **503 / 0 / 11**. gui/tui smoke a verify-vendor tento krok NOT RUN (běží na konci FC.09).

## FC.09 krok 4 — návod „Agent v sandboxu“ (2026-12-12, FC-DOC-01)

| Testy | RED (`fed4f82`) | GREEN (`0cf0d04`) |
|---|---|---|
| `apps/filecraft-mcp/tests/doc.rs` (2): varování před prvním blokem kódu a všechny povinné bloky `doctest=…`; příkazy z `docs/AGENT_SANDBOX.md` běží v pořadí návodu proti skutečným binárkám: start `filecraft-mcp --sandbox`, konfigurace klienta (`mcpServers` se skutečně spustí), volání agenta, originál netknutý, `--sandbox-open`, review (`list/inspect/diff/journal/validate`), commit, `remove` a `discard` na terminálu (`script(1)`) | 2 FAILED (návod neexistuje) | 2/2 |

**Hotovo:** `docs/AGENT_SANDBOX.md`, odkaz v README, FC-DOC-01 a ROADMAP (FC.09 ✅) aktualizované.

**Opravený test:** `run_stdin` v `apps/filecraft-cli/tests/cli.rs` občas padal na BrokenPipe, když proces skončil dřív, než přečetl stdin (test `owner_sandbox_commands_need_a_confirmation_on_a_terminal`, 1 ze 3 běhů). Zápis do stdin teď chybu ignoruje; kontrola se nezměnila.

**Brány (uzavření FC.09, 2026-12-12):** fmt, clippy `-D warnings`, `layers`, `fs-audit` (35 souborů), `verify-vendor`, testy debug **505 / 0 / 11**, release **505 / 0 / 11**, `gui-smoke` 6/6, `tui-smoke` 27/27 — vše PASS. MSRV 1.95 NOT RUN (stable 1.97). Release binárka `filecraft` (z `cargo build --release -p filecraft`, 20,6 MiB) commitnuta do kořene repa podle SYNC; `filecraft-cli` a `filecraft-mcp` se sestavují lokálně. **FC.09 hotové.**

## FC.10 krok 1 — Change Review (2026-12-12)

Hotovo (TDD RED→GREEN, výstupy v `docs/tdd/FC10-1*-review-*.txt`, `fc10-step1-review-GREEN.txt`):
- **1a engine:** `review.open/close/filter_set`, brána review (jen čtení), synchronní navigace s prázdným protějškem, commit/discard ukončí review.
- **1b frontend:** model `Review` (počty z enginu, značky `+ M R D !`, tombstony, validace se `stale`, journal, čekání na zapisujícího agenta).
- **1c prezentace:** klávesy (Esc, F2 Validate, F9 Commit, Shift+F9 Discard, Ctrl+F filtr, Ctrl+J journal), hlavička + souhrn, štítky ORIGINAL/SANDBOX, key bar bez klávesy měnících soubory, potvrzení commitu opsáním ID — GUI i TUI; `filecraft --review <id>` (Esc ukončí program; neplatné ID/neexistující sandbox = exit 2).

Brány: fmt, clippy `-D warnings`, `xtask layers`, `fs-audit` (37 souborů), `verify-vendor`, testy 529/0/11, `tui-smoke`, `gui-smoke` — PASS. MSRV 1.95 NOT RUN (toolchain nejde stáhnout). Wayland NOT RUN.

Doplněno po krocích 1c (2026-12-12): testy FC-SBCR-05 (F3 původní i výsledek, F4/Enter/F5–F8 nic neotevřou ani nezmění; **našla se díra: GUI otevíralo dialog Copy v review** — `Frontend::act` teď mutující akce v review ignoruje a Enter v review jde do vieweru), značky jako glyfy v textu (světlý i tmavý vzhled), `gui-smoke` s `--review` na GL i CPU rendereru (SB-CR-T09). Zbývá: High Contrast téma neexistuje (přijde s theme editorem, krok 4); Wayland NOT RUN.

## FC.10 krok 2 — view modes a sloupce (2026-12-12)

Hotovo (TDD RED→GREEN, `docs/tdd/FC10-2a-*`, `FC10-2b-*`, `FC10-2c-*`):
- **2a engine:** `view.filter_set` (maska `*`/`?` odělená `;`, přípony, typ file/dir/link; masky a přípony se týkají jen souborů, adresáře zůstávají pro navigaci; výběr se zužuje na viditelné) a `view.columns_set` (pořadí, viditelnost, šířka 24–2000; `name` se neskrývá) — per tab, validace, dostupné i z CLI/MCP.
- **2b frontend, TUI, GUI:** režimy File List (Ctrl+F7) a Custom Columns (Ctrl+F8), sloupec oprávnění (`-rw-r--r--`) ve Full; sloupce řídí `Frontend::columns/cell`, obě UI kreslí totéž; přepínání sloupců v menu View.
- **2c Tree (Ctrl+F9):** engine `tree.children` (jen skutečné adresáře, přirozené řazení, `truncated`), model `TreeRow` ve frontendu (Right otevře, Left sbalí/jde nahoru, Enter přepíná, pohyb kurzoru naviguje, klik = přejít, dvojklik/šipka = přepnout), kreslení v GUI i TUI.

Omezení (poctivě):
- Tree jen v nerestriktivní lokální relaci (ne v restricted/sandbox/review/archivu); jinak stavový řádek řekne proč.
- `tree.children` běží synchronně ve vlákně enginu (jako ostatní metadata příkazy); pomalý FS může UI zdržet — asynchronní varianta je otevřená.
- Chybí ještě: dialog filtru v UI (příkaz existuje, v GUI/TUI zatím bez dialogu), změna pořadí/šířek sloupců z UI (jen API), persistence sloupců mezi spuštěními, výška řádku/velikost ikon (FC-VIEW-02), barvy podle typu (FC-VIEW-03), Tree v TUI bez přepínání sloupců myší.
- Brány po kroku 2: clippy `-D warnings` čisté, testy 554/0; `tui-smoke` 27/27, `gui-smoke` 8/8, `layers`, `fs-audit` (38 souborů) PASS; Wayland a MSRV NOT RUN.

## FC.10 krok 2d/2e — zbytky view modes (2026-12-12)

Hotovo (TDD RED→GREEN, `docs/tdd/FC10-2d-*`, `FC10-2e-*`):
- **2d engine:** režim zobrazení v tabu (`view.mode_set`, nový tab dědí), sloupce/filtr/režim se ukládají do session, výchozí sloupce v nastavení, `view.density_set` (výška řádku, velikost ikon), `view.colors_set` (pravidla barev podle typu).
- **2e UI:** dialog filtru (Ctrl+F) a dialog sloupců (pořadí, viditelnost, šířka) v GUI i TUI, barvy podle typu, výška řádku a velikost ikon v GUI. TUI menu teče do sloupců (nové položky se nevešly pod sebe).

Změněné očekávání: jen ve vlastním RED testu 2d (tvar `session.inspect`: `panels` je pole, ne objekt).

## FC.10 krok 3 — thumbnaily a Quick View (2026-12-12, FC-VIEW-04, FC-VWR-01)

Hotovo (`docs/tdd/FC10-3a-*` až `3d-*`):
- **`filecraft-thumbs`** (nový crate, bez nové závislosti): dekodéry PNG, JPEG, GIF, BMP, PPM/PGM; limity 32 MiB vstupu a 40 Mpx ověřené před alokací; jeden worker na pozadí a cache s rozpočtem. Poškozené a useknuté soubory testované.
- Režim **Thumbnails** (Ctrl+Shift+F1) a **Quick View** (Ctrl+Q) v GUI; TUI ukazuje v Quick View text a Thumbnails jako seznam s vysvětlením. Náhledy se dekódují jen pro viditelné položky.
- **Nalezené a opravené chyby GUI ve velkém adresáři:** End a skok rychlým hledáním neposunuly seznam ke kurzoru; režim Brief kreslil všechny položky.
- Bezpečný režim náhledy vypíná (FC-UX-07).

Omezení: žádné náhledy WebP, SVG ani videa, žádné uvnitř archivů a v Change Review seznamu; stav Quick View se mezi spuštěními neukládá; TUI obrázky nekreslí.

## FC.10 krok 4 — témata, toolbar, kontextové menu, cesta (2026-12-12, FC-THM-01–03, FC-UX-01)

Hotovo (`docs/tdd/FC10-4a-*` až `4d-*`):
- **4a engine:** tokenový model témat v enginu (`theme.rs`), vestavěná `filecraft`, nové `classic-commander` a `high-contrast`, 14 Craft témat; uživatelská témata v `config/themes/*.json` (limit 64 KiB, validace, atomický zápis, vadný soubor se jen nahlásí); příkazy `theme.list/get/apply/preview/clone/set_token/import/export/reset`.
- **4b UI:** View → Themes… se živým náhledem, klonováním, editorem tokenů a metrik (písmo, velikost, rohy, rámečky), importem, exportem a resetem v GUI i TUI.
- **4c UI:** konfigurovatelná lišta (`toolbar.configure`, Tools → Toolbar…), kontextové menu (Shift+F10, Shift+pravý klik), klikací cesta v GUI i TUI.
- **4d:** barvy ikon souborů jsou tokeny `icon.*`; pojmenované barvy podle typu v TUI se řídí tématem. Audit: v GUI ani TUI nezbyla barva, kterou by téma nemohlo změnit (výjimka: barvy, které si uživatel sám zadá v pravidlech podle typu).

Změněná očekávání a proč:
- `crates/ui-egui/tests/look.rs`: počet témat 15 → 17 (FC-THM-01 přidává Classic Commander a High Contrast).
- `crates/engine/tests/catalog_policy.rs`: `SPEC_IDS` doplněné o `theme.get` a `theme.set_token`; oba příkazy jsou zapsané i v SPEC §11 (potřebuje je editor a čtení tématu).
- Vlastní RED test 4c: drobek cesty v GUI se jmenuje `/a`, ne `a` (dřívější test indikátoru přístupu hledá celý text `/src`).

Omezení: hustota řádků a velikost ikon jsou nastavení zobrazení, ne součást editoru tématu; TUI nepoužívá rohy, tloušťku rámečků a plochy `dialog`/`sunken`.

## FC.10 uzavření — brány (2026-12-12)

| Brána | Výsledek |
|---|---|
| `cargo fmt -- --check`, clippy `-D warnings` | PASS |
| testy debug / release | **629 / 0 / 11** / **629 / 0 / 11** |
| `xtask layers`, `xtask fs-audit` (51 souborů, 21 výjimek) | PASS |
| `scripts/verify-vendor.sh` | PASS |
| `gui-smoke` (Xvfb, GL i CPU, review) | 8/8 PASS |
| `tui-smoke` | 27/27 PASS |
| MSRV 1.95 | NOT RUN (toolchain nejde stáhnout, stable 1.97) |
| Wayland (požaduje gate FC.10) | **NOT RUN** (v prostředí není kompozitor) |
| Vizuální kontrola snímků obrazovky, DPI škálování | NOT RUN |
| N4020 | NOT RUN (hardware není k dispozici) |

Release binárka v kořeni repa se neměnila (SYNC: až po G.03), je tedy starší než kód FC.10.

Nález mimo FC.10: `scripts/__pycache__/prune_vendor.cpython-313.pyc` je omylem v gitu (commit FC.09) a `verify-vendor.sh` ho při běhu přepíše. Zatím neodstraněno.

**FC.10 technicky hotové**, gate „GUI regrese Wayland“ zůstává otevřený.

## FC.11 — dohledatelnost, měření, AP.E, příprava vydání (2026-12-12)

**1. Dohledatelnost (FC-QA-01).** `docs/TRACEABILITY.md` + `cargo xtask trace` (`--report` ověří jen tabulku). `cargo xtask release-audit`: žádný síťový balík v `Cargo.lock`, licence, žádné podmínky na OS mimo `filecraft-platform`, žádné napevno zapsané barvy. TDD: `docs/tdd/FC11-a-*`.
Stav: **149 požadavků: 109 pokrytých, 38 částečně, 2 chybí** (FC-PNL-02 splitter a maximalizace, FC-SET-03 logy). Všech 93 implementovaných příkazů se v testech vyskytuje, 28 příkazů katalogu je `unimplemented`. Pokrytí řádků a větví se neměří (chybí `llvm-tools`).

**2. Měření (FC-ECO, §5a.9):** `scripts/bench.sh`, výsledky a tabulka PASS/FAIL v `docs/bench/FC11.md`.
- **Nalezená a opravená chyba:** se 100 000 soubory trval posun kurzoru 476 ms (výpis se třídil při každé klávese i překreslení). Po opravě 0,29 ms (`docs/tdd/FC11-b-*`).
- **FAIL:** první řazení po načtení nebo změně řazení běží ve vlákně UI: 100k 0,35 s, 1M 5,2 s. Neopraveno.
- Ostatní měřené hodnoty vyhovují navrženým cílům (neschváleným). **N4020 BLOCKED**.
- TUI se v klidu budí 4× za sekundu (0,05 % CPU), protože terminálovou smyčku engine neumí probudit.

**3. Access Policy AP.E:** `apps/filecraft-mcp/tests/ap_e.rs` — omezená relace skutečných binárek `filecraft-mcp` a `filecraft-cli`: povolená práce, 14 odmítnutí, symlink ven, nepřátelský ZIP, sentinel beze změny, žádná skutečná cesta klientovi. Testy ověřují existující chování a prošly napoprvé (nejde o RED→GREEN). Grant seznam 10 000 položek změřen.

**4. Balíček:** `python3 -I scripts/package.py` → `target/dist/filecraft-0.0.0-<commit>-x86_64-linux.tar.gz` (tři binárky, `.desktop`, licence, `SHA256SUMS`; po sestavení se rozbalí a ověří). 13 balíků nemá vlastní licenční soubor (egui a příbuzné, `fc-*`, accesskit, constify, profiling); jsou vypsané v `licenses/WITHOUT-FILE.txt`. **Licenční úplnost balíčku nebyla právně zkontrolovaná.** Verze je `0.0.0`.

| Brána | Výsledek |
|---|---|
| fmt, clippy `-D warnings` | PASS |
| testy debug / release | **640 / 0 / 18** / **640 / 0 / 18** (ignorované: benchmarky, dětské procesy, ruční snímky) |
| `layers`, `fs-audit` (51 souborů), `release-audit`, `verify-vendor` | PASS |
| `gui-smoke` / `tui-smoke` | 8/8 / 27/27 PASS |
| `package` | PASS |
| `trace` | **FAIL** (38 částečně, 2 chybí) |
| MSRV 1.95, Wayland, DPI, vizuální kontrola, N4020 | NOT RUN / BLOCKED |

**FC.11 není uzavřené a v1.0 není připravená k vydání:** brána `trace` neprochází, řazení velkých adresářů blokuje UI a N4020 i Wayland nejsou ověřené.

Poznámka k prostředí: během testů klesl volný disk pod 5% rezervu sandboxu (48 GiB v `target/`), tři MCP testy tehdy správně hlásily `insufficient_space`. Po `cargo clean` prošly.

## v1.0.0-rc1 — zmrazení stavu (2026-12-12)

Rozhodnutí uživatele 2026-12-12: současný stav `fc-00` se označí jako kandidát `v1.0.0-rc1` = commit `2deb63e` ve `fc-00` (git tagy se podle uživatele nepoužívají); finální `v1.0.0` až po odstranění blokerů níže. Kód se proti FC.11 nemění, `version` v `Cargo.toml` zůstává `0.0.0` a release binárka v kořeni repa se nemění (SYNC).

Ověření před tagem (čistý klon, stable 1.97): `cargo test --workspace --locked --offline` **640 / 0 / 18** — shodné s FC.11. Ostatní brány znovu nespuštěny, platí výsledky FC.11.

**Zbývá do v1.0.0:** `trace` FAIL (38 částečně, 2 chybí: FC-PNL-02 splitter/maximalizace, FC-SET-03 XDG logy), první řazení velkého adresáře ve vlákně UI (1M 5,2 s), N4020 BLOCKED, Wayland, DPI a MSRV 1.95 NOT RUN.

## G.00 — audit závislostí Git VFS (2026-12-12)

Zpráva a návrh ke schválení: `docs/G00-audit.md`. Graf FileCraftu beze změny. Sonda s doporučenou sadou (`docs/g00/probe.rs`): release build PASS (stable 1.97), čtení stromu HEAD z mělkého klonu PASS, `ldd` jen libc/libgcc. NOT RUN: MSRV 1.95, skutečné SSH/HTTPS spojení, Secret Service proti démonovi, N4020. Brány po kroku: `release-audit` PASS, `trace --report` TABLE OK (beze změny 109/38/2).

**G.00 — systémový git (D-36, 2026-12-12):** `sh docs/g00/git-isolation.sh` **11/11 PASS** (git 2.43.0, falešný ssh + lokální `git-upload-pack`): izolace konfigurace, past cizího `.git/config` (→ `--git-dir` a cwd mimo repo), `-F` předán, `ssh -G` se nespouští, částečný klon, `ls-tree -z`, `cat-file --batch` s líným dotažením, `file://` a `ext::` odmítnuty. NOT RUN: skutečný OpenSSH, HTTPS, jiné verze gitu.

## G.0R krok 1 — crate `filecraft-git` (2026-12-12)

Rozhodnutí D-37 (SPEC §17.4). TDD: `docs/tdd/G0R-1-git-RED.txt` (commit `c96718c`, 19 testů padá na `unimplemented!`) → `docs/tdd/G0R-1-git-GREEN.txt`.

- `crates/git`: `Git` (jediné spouštění gitu: argv bez shellu, `env_clear` + 10 pevných proměnných, konfigurace jen `-c`, `--git-dir`, cwd = soukromý `work/`, kontrola verze ≥ 2.32), `RemoteUrl` (jen SSH, odmítá volby `-…`, `'`, řídicí znaky a jiné transporty), `SshConfig::render` (generovaná `-F` konfigurace), `Mount` (holý částečný klon přes dočasný adresář + rename, `fetch --prune`, refs s rozbalenými tagy, revize jen jména z výpisu nebo hex, strom s bajtovými jmény, streamované bloby s líným dotažením). Bez nové závislosti; v `Cargo.lock` jen nový path crate.
- Brána: `release-audit` nově hlásí `Command::new` mimo `crates/git/src/run.rs` (platforma a testkit se kontrolují jako dřív, tj. vynechané); `layers` zná `filecraft-git`. Runtime `git` ≥ 2.32 a `ssh` zapsány v `DEPENDENCIES.md` (+ generátor).
- **Změny očekávání oproti RED (zdůvodnění):**
  1. `Git::invocation` bere `Some((ssh_program, ssh_config))` místo jen cesty ke konfiguraci: bez programu by `core.sshCommand` nešlo sestavit a git by použil výchozí `ssh` s uživatelskou konfigurací. Aserce testu beze změny.
  2. Velikosti ve výpisu stromu: RED čekal velikosti všech souborů hned po klonu. V částečném klonu by to znamenalo stáhnout každý blob zvlášť (`ls-tree -l`) při pouhém otevření adresáře. Nově: výpis **nikdy nesahá na síť** (`GIT_NO_LAZY_FETCH`), velikost je jen u blobů v cache (zjištěno `rev-list --missing=print` + `cat-file --batch-check`, protože `--batch-check` v částečném klonu u chybějícího objektu končí chybou). Test nyní ověřuje `None` před čtením, žádné spojení při výpisu a správné velikosti po přečtení — přísnější vůči síti. SPEC §17.4 upraven; hromadné dotažení na příkaz = krok 2.
  3. Oprava fixture: na větvi `dev` `git add -A` vyřazoval gitlink `sub` (nemá adresář) → přidává se jen `dev.txt`; očekávaných 7 položek beze změny.
- Testy `filecraft-git` 5× po sobě PASS (žádná nestabilita).

| Brána | Výsledek |
|---|---|
| fmt, clippy `-D warnings` | PASS |
| testy debug / release | **661 / 0 / 18** / **661 / 0 / 18** (640 + 20 `filecraft-git` + 1 xtask) |
| `layers` (13 balíků), `fs-audit`, `release-audit` (71 souborů) | PASS |
| `trace --report` | TABLE OK (beze změny; požadavky GIT-* zatím nejsou v `docs/TRACEABILITY.md`) |
| `docs/g00/git-isolation.sh` | 11/11 PASS |
| skutečný OpenSSH/sshd, HTTPS, git < 2.43, MSRV 1.95 | NOT RUN |

`crates/git` pracuje se svou cache cestami (interní služba s pevným umístěním jako journal); do `fs-audit` adresářů zařazen není.

## G.0R krok 2 — Git mount ve VFS a enginu (2026-12-12)

SPEC §17.4 (doplněno: lokace, příkazy, kvóta, F5). TDD: `docs/tdd/G0R-2-git-mount-RED.txt` (commit `5782842`, 16 testů padá) → `docs/tdd/G0R-2-git-mount-GREEN.txt`. Test `git_error_codes_have_stable_names` procházel už v RED: nové kódy chyb musely jako varianty enumu vzniknout, aby se RED přeložil.

- **Model:** `Location::Git(Box<GitLocation>)` (`mount` 16 hex, `commit` 40/64 hex, `rel` od `/`), `GitMountId`, `Location::git(…)`; JSON `kind: "git"`, ne-UTF-8 přes `rel_bytes_hex`. Kódy chyb `authentication_required`, `host_key_unknown`, `host_key_changed`.
- **`filecraft-git`:** `Mount::missing_blobs(commit, cesta, rekurzivně)` (bez sítě, `rev-list --missing=print`), `Mount::prefetch(oids)` (jedno spojení, `fetch --stdin` s `negotiationAlgorithm=noop`), modul `cache` (id = FNV-1a 64 adresy, `<id>.git`, `<id>.git.ssh_config`, `<id>.url` = adresa + čas použití, seznam, mazání). Runner nově `maintenance.auto=false`, `gc.auto=0` (žádné procesy na pozadí).
- **VFS:** registr mountů; výpis, stat, child/parent (kořen commitu nemá rodiče), čtení (`with_reader`/`read_at`, dočtení do konce, aby chyba gitu nevypadala jako krátký soubor), `extract_into` (adresáře, soubory s módy 0644/0755, symlinky na konci, submoduly hlášeny), `git_prefetch`, `git_prefetch_for_copy`. Archivy uvnitř Git mountu: `unsupported` („zkopírujte ven“).
- **Engine:** `GitSetup` (+ `from_environment()`: `git`/`ssh` z `PATH`, `~/.ssh/known_hosts`, `SSH_AUTH_SOCK`, `$XDG_STATE_HOME`/`$XDG_CACHE_HOME`, kvóta 2 GiB), `Context::with_git`; příkazy `git.mount`, `git.open`, `git.refs`, `git.fetch`, `git.prefetch`, `git.mounts`, `git.unmount`, `git.cache_remove` (`engine/git.rs`); guardy: zápis/přesun/mazání v Git mountu = `unsupported`, Git v omezené relaci nebo sandboxu = `policy_denied`; F5 z Git mountu jde cestou kopírování z archivů (staging + move s kolizními pravidly). Aplikace `filecraft` a `filecraft-cli` nastavují Git z prostředí, `filecraft-mcp` ne.
- **Změny očekávání oproti RED (zdůvodnění):**
  1. `Mount::prefetch` v RED sám přeskakoval bloby v cache. Spolehlivá kontrola přítomnosti jednotlivého objektu v částečném klonu ale není: `cat-file --batch-check` u chybějícího objektu končí chybou a `-c remote.origin.promisor=false` objekt přesto stáhne ze sítě (ověřeno). Nově `missing_blobs` (jedním procesem pro celý podstrom) + `prefetch` přesně zadaných. Test ověřuje stejné počty spojení (1 na vše, 0 když nic nechybí) a navíc rekurzivní/nerekurzivní hledání a chybějící cestu.
  2. `a_git_mount_is_read_only`: `file.delete` vyžaduje `confirm: true` dřív, než dojde na guard — test ho posílá, aby ověřoval read-only, ne potvrzení.
  3. `file_read_streams_the_blob_once`: `file.stat` vrací `{"entry": …}` — oprava cesty v testu.
  4. `catalog_policy.rs` (`SPEC_IDS`): doplněno 8 příkazů `git.*` ze SPEC §17.4.
  5. Konstrukce `Location::Git { … }` v testu modelu → `Location::git(…)`: varianta je zabalená v `Box`, aby `FcError` (nese `Location`) nepřekročil 128 B (clippy `result_large_err`).
- Implementace F5 opravena podle testu: stahování chybějících blobů všech zdrojů jedním spojením na mount (původně jedno na zdroj).

| Brána | Výsledek |
|---|---|
| fmt, clippy `-D warnings` | PASS |
| testy debug / release | **678 / 0 / 18** / **678 / 0 / 18** (661 + 3 model + 1 git + 13 engine) |
| `layers`, `fs-audit` (53 souborů), `release-audit` (74 souborů), `verify-vendor` | PASS |
| `trace --report` | TABLE OK (beze změny) |
| `docs/g00/git-isolation.sh` | 11/11 PASS |
| skutečný OpenSSH/sshd, HTTPS, GUI/TUI pro Git (krok 3), git < 2.43, MSRV 1.95 | NOT RUN |

## G.0H krok 1 — anonymní HTTPS (2026-12-12)

Rozhodnutí D-38 (uživatel: „free/open“ HTTPS repa). TDD: `docs/tdd/G0H-1-https-RED.txt` (commit `9044e19`, 9 testů padá) → `docs/tdd/G0H-1-https-GREEN.txt`.

- **`filecraft-git`:** `RemoteUrl` přijímá `https://host[:port]/path` (`Transport::Https`); uživatel/heslo/token v adrese, `?`, `#`, mezera = `invalid_url`. `HttpsConfig { ca_file }`, `Mount::open_https` (CA soubor jen absolutní cesta k souboru); `Mount::open` s HTTPS adresou = systémové CA. Runner podle transportu: SSH mount dostane `protocol.ssh.allow` + `core.sshCommand`, HTTPS mount `protocol.https.allow=always`, `http.followRedirects=false`, `http.sslVerify=true`, `http.proxy=` a případně `http.sslCAInfo` — nikdy obojí. Klasifikace: `certificate_invalid` (ověření certifikátu), `redirect_refused` (30x), `authentication_required` (401/403, výzvy vypnuté), `not_found` (repo neexistuje).
- **Engine:** `git.mount {url, ca_file?}` (SSH adresa s `ca_file` = `invalid_params`); kódy `certificate_invalid`, `redirect_refused` v modelu.
- **Testkit:** `TestCa` (openssl: CA + certifikát pro 127.0.0.1/localhost) a `HttpsServer` (python3 + `git http-backend` za TLS, log požadavků, volitelné 301, `401` pod `/private/`).
- **Změny očekávání oproti dřívějším krokům (zdůvodnění: D-38 mění specifikaci):** `url.rs::other_transports_are_unsupported` už nevede `https://…` (nově podporováno; `http://` zůstává nepodporované) a `git_mount.rs::ssh_and_address_failures…` místo `https://github.com/…` → `unsupported` ověřuje `http://…` → `unsupported` a nově `https://u:p@…` → `invalid_params`.
- Testy ověřují: částečný klon a líné bloby přes HTTPS, `fetch`, žádná SSH konfigurace u HTTPS mountu, cizí/žádná CA = odmítnutí bez cache, přesměrování neprovedeno a cíl **nekontaktován** (log cílového serveru prázdný), 401 bez čekání na výzvu, F5 ven z HTTPS mountu.

| Brána | Výsledek |
|---|---|
| fmt, clippy `-D warnings` | PASS |
| testy debug / release | **686 / 0 / 18** / **686 / 0 / 18** (678 + 4 https + 1 runner + 1 url + 2 engine) |
| `layers`, `fs-audit`, `release-audit`, `verify-vendor` | PASS |
| skutečné veřejné HTTPS repo (síť) a systémové CA, proxy, tokeny (G.01), GUI/TUI (G.0R krok 3) | NOT RUN / později |

## D-39 krok 0 — launcher: v terminálu TUI (2026-12-15)

- `terminal.always_tui` výchozí `true`: start v terminálu otevře TUI i v grafické relaci, `--gui` vyhrává, start ze správce souborů nebo menu (bez TTY) otevře GUI. Uložené `false` platí dál (uživatel to výslovně zvolil).
- `.desktop` v balíčku: `Exec=filecraft --gui %f`.
- GUI bez `DISPLAY`/`WAYLAND_DISPLAY`: hláška s `--tui` a exit 1 místo chyby winitu (2 zůstává pro chybnou konfiguraci; `startup_gate` to hlídá).
- Změna očekávání: `crates/engine/tests/settings.rs` výchozí `terminal.always_tui` `false` → `true` (D-39).
- RED `3e1cefb` (`docs/tdd/D39-0-launcher-RED.txt`), GREEN `docs/tdd/D39-0-launcher-GREEN.txt`.
- Brány: fmt PASS, clippy `-p filecraft -p filecraft-engine` PASS, testy `filecraft`, `filecraft-engine`, `filecraft-frontend`, `filecraft-tui` PASS (312 + 11). Celý workspace, release testy, gui-smoke a tui-smoke NOT RUN (změna jen v launcheru a výchozím nastavení); release binárku podle SYNC neměním.

## D-39 krok 1 — Alt+I, Alt+O (2026-12-15)

- Engine: `nav.goto` má volitelný `cursor` (jméno), `nav.enter` volitelný `into` (cílový panel): adresář, symlink, archiv nebo `..` pod kurzorem se otevře v druhém panelu, zdroj se nemění; obyčejný soubor = `invalid_params`. Navigace jde přes stejné `navigate` (scope omezené relace, review, async listing).
- Frontend: akce `MirrorPanel` (Alt+I) a `OpenInOther` (Alt+O; na souboru = Alt+I), menu Navigace, F1. Ctrl+U beze změny (scénář „tabs and panels“).
- Sdílený scénář „Alt+O and Alt+I“ prošel headless, GUI (egui parita) i TUI.
- RED `23e4d11` (`docs/tdd/D39-1-panels-RED.txt`), GREEN `docs/tdd/D39-1-panels-GREEN.txt`. Brány: fmt, clippy (engine, frontend, tui, tests, ui-egui) PASS, testy těchto crate 392 / 0. Celý workspace, release, smoke NOT RUN.

## D-39 krok 2 — bookmarky v2 (2026-12-15)

- Engine: bookmark je `location` nebo `git {url, ca_file?, rev?}` (kontrola jako `git.mount` podle D-38: bez údajů v adrese, `ca_file` jen absolutní a jen pro HTTPS); prázdný název = `invalid_params`; `bookmark.list` řadí podle názvu (bez ohledu na velikost písmen, čísla přirozeně) a doplňuje `kind`. `bookmark.open` u Gitu: otevřený mount stejné adresy se použije znovu bez spojení (Ctrl+R stahuje), jinak `git.mount` s `revision`/`ca_file`. Starý formát (jen `location`) platí beze změny, migrace není potřeba.
- Frontend: Ctrl+B dialog „Add bookmark“ (název; Git adresa, Tab přepíná pole; prázdný název = jméno adresáře/repa), Ctrl+D seznam: šipky, Enter, 1-9, `/` hledání podle názvu (Esc konec, Backspace), D i F3 detail (druh, cesta/adresa, revize, CA, stav cache), A/Insert přidat aktuální místo, Del smazat. Stav seznamu ve sdíleném `Frontend::hotlist`; TUI ztratilo vlastní kurzor hotlistu.
- „Operace do pozadí“: Ctrl+Shift+B (i v dialogu kolize); tlačítko Background/Foreground v pásu operace GUI už bylo, TUI ukazuje novou zkratku z keymapy.
- Změny očekávání: `frontend_keys` (Ctrl+B = BookmarkAdd, Ctrl+Shift+B = OpBackground), scénář operací a `crates/tui/tests/screen.rs` (Ctrl+Shift+B; titulek „Bookmarks“ místo „Directory hotlist“, přidaná kontrola detailu) — vše podle D-39.
- RED `5f9e599` (`docs/tdd/D39-2-bookmarks-RED.txt`), GREEN `docs/tdd/D39-2-bookmarks-GREEN.txt`. Brány: fmt PASS, clippy celý workspace PASS, testy engine/frontend/tui/tests/ui-egui/filecraft/cli/mcp PASS. Release testy, gui-smoke, tui-smoke NOT RUN.
- Otevřené: úprava bookmarku (název/adresa) zatím jen přes `bookmark.edit` pro `label`/`location`; F4 editace v seznamu nebyla v zadání.

## D-39 krok 3 — Ctrl+O shell (2026-12-15)

- Engine: příkaz `shell.open {target, terminal}` (scope `launch`): v terminálovém frontendu `$SHELL` (jinak `/bin/sh`) bez argumentů v adresáři panelu, předaný TUI k běhu v popředí; v GUI terminál podle nastavení `terminal.program` (nové, argv), `$TERMINAL`, nebo první nalezený z `x-terminal-emulator`, `xfce4-terminal`, `gnome-terminal`, `konsole`, `kitty`, `alacritty`, `foot`, `wezterm`, `xterm` (xfce4/gnome dostanou `--working-directory=`, konsole `--workdir`). Odmítnuto (`policy_denied`): archiv, Git mount, Change Review; omezená relace, sandbox a automatizace přes scope `launch`.
- TUI: po Ctrl+O vypíše „FileCraft: shell in … type exit to return“, po `exit` se vrátí bez „Press Enter“ a obnoví oba panely. Menu Tools → „Shell here“, F1.
- Změna očekávání: `catalog_policy` (seznam SPEC příkazů + `shell.open`), D-39.
- `tui-smoke.py`: nově Ctrl+O (pwd v pty = adresář panelu, `exit`, F10 = 0) a start bez přepínače v terminálu s `DISPLAY` (krok 0) — 34/34 PASS s debug binárkou. `gui-smoke.sh` 8/8 PASS s debug binárkou.
- RED `5276d69` (`docs/tdd/D39-3-shell-RED.txt`), GREEN `docs/tdd/D39-3-shell-GREEN.txt`. Brány: fmt, clippy celý workspace PASS; testy engine/frontend/tui/tests/ui-egui/filecraft/cli/mcp PASS (436). Release testy, `xtask` brány a release binárka (SYNC: až po G.03) NOT RUN.

## D-40 — výchozí barvy Norton Commander (2026-12-15)

- Výchozí motiv `classic-commander` (název „Norton Commander“) s paletou NC pro oba režimy: modré panely #0000AA, světle tyrkysová jména, bílé adresáře, kurzor černě na #00AAAA, označené žlutě, bez hover zvýraznění. TUI ho kreslí true colour přes celou obrazovku, GUI vyplní řádek kurzoru tyrkysovou.
- Změny očekávání: testy, které popisují výchozí motiv (engine `themes.rs`), mají `classic-commander`; testy seznamu/editoru motivů a barev podle typu (frontend, TUI, GUI) si na začátku výslovně nastaví motiv „FileCraft“, protože ověřují mechaniku, ne výchozí vzhled; náhled Classic Commanderu je teď #0000AA místo #000084; světlá sada NC je modrá.
- Nové testy: engine (paleta a výchozí), TUI (pozadí a kurzor na obrazovce), GUI (paleta po prvním snímku v obou režimech). Snímek GUI pod Xvfb: `docs/tdd/D40-nc-gui.png`.
- RED `87d289c`, GREEN `docs/tdd/D40-nc-colours-GREEN.txt`. Brány: fmt, clippy workspace PASS, testy 439 / 0. Release a smoke po změně NOT RUN.

## D-41 — skryté soubory viditelné ve výchozím stavu (2026-12-15)

- Engine: nové nastavení `view.show_hidden` (výchozí `true`); panely při startu i nové taby (`tab.open`) začínají jeho hodnotou, `view.hidden_set` dál přepíná jeden tab. Obnovená relace drží přepínač každého tabu; tab bez `show_hidden` (starší `session.json`) dostane hodnotu nastavení místo `false`.
- Frontend (GUI i TUI): Ctrl+H / menu „Show hidden files“ přepne aktivní tab a volbu uloží do `view.show_hidden` (nové taby, další start); druhý panel se hned nemění.
- Nové testy: `crates/engine/tests/hidden_default.rs` (3), `crates/frontend/tests/hidden.rs` (1). Oprava v RED testu po RED commitu: `tab.open` bez místa v panelu je `invalid_params`, test nejdřív panel otevře.
- Změny očekávání (D-41): testy mechaniky v `navigation.rs`, `view_cache.rs` a `view_columns_filter.rs` si na začátku nastaví `view.hidden_set false` (počítají pohled bez teček, ověřují řazení, stránkování, filtr, ne výchozí vzhled); sdílený scénář „view mode and sorting“ a `crates/tui/tests/mouse.rs`: Ctrl+H / položka menu teď skryté soubory **skryje**.
- `scripts/tui-smoke.py`: kontrola „Enter on a program asks first“ selhávala už od D-40 (ověřeno na `08902e5`): ratatui vynechá buňku s mezerou stejné barvy, takže „Run program?“ nebylo v proudu doslova. Kontrola teď porovnává text bez escape sekvencí a mezer.
- RED `b0f83c9` (`docs/tdd/D41-hidden-RED.txt`), GREEN `docs/tdd/D41-hidden-GREEN.txt`. Brány: fmt, clippy workspace, `xtask layers` PASS; testy workspace 700 / 0 (debug); tui-smoke 34/34 a gui-smoke PASS s debug binárkou. Release testy a release binárka (SYNC: až po G.03) NOT RUN.

## G.0R krok 3a — Git v GUI i TUI: připojení, indikátor, fetch (2026-12-15)

- Sdílená vrstva `crates/frontend/src/git.rs`: **Ctrl+G** dialog „Mount Git (read-only)“ (adresa SSH/scp/HTTPS, volitelný CA soubor jen pro HTTPS; Tab/Up/Down přepíná pole); Enter = `git.mount` do aktivního panelu, při chybě dialog zůstane otevřený s textem a důvod je ve stavovém řádku. Menu Bookmarks → „Mount Git…“, F1.
- Indikátor Git panelu `Frontend::git_label`: „Git (read-only): <adresa> @ <větve a tagy na commitu> <12 hex>“ (výchozí větev první). Texty se počítají v `pump` / po `git.mount` a `git.fetch` (spouštějí `git`), nikdy při kreslení. GUI ho ukazuje nad panelem, TUI v titulku `[GIT RO main, light, v1 23cb098aeff6]`.
- **Ctrl+R na Git panelu = `git.fetch`** (pak `nav.refresh`); panel zůstává na zobrazeném commitu, indikátor se přepočítá (po fetchi už neukazuje `main`, pokud se větev posunula). Stav „Fetched: N branches and tags“.
- Testy: sdílený scénář „Ctrl+G mounts Git read-only, Ctrl+R fetches“ (headless, GUI, TUI, shodné snímky), `tests/harness/tests/git_frontend.rs` (3), `crates/tui/tests/git.rs` (kreslení dialogu a titulku). Pro scénáře: `GitServer::new_in` (falešný `ssh` běží v kořeni fixture, takže pevná adresa `git@fakehost:src` jde napsat jako klávesy), sdílený `scenarios::context` (desktop + Git setup) ve všech třech runnerech, snímek obsahuje indikátory, adresář `git/` fixture se do seznamu souborů nepočítá. Úprava testu po RED: `git_frontend.rs` čeká na dokončení výpisu (`settle`) místo jednoho `pump`.
- Klávesy (Ctrl+G, Ctrl+R na Gitu) a umístění v menu Bookmarks = návrh, čeká na potvrzení uživatelem.
- RED `4677dee` (`docs/tdd/G0R-3a-git-ui-RED.txt`), GREEN `docs/tdd/G0R-3a-git-ui-GREEN.txt`. Brány: fmt, clippy workspace, `xtask layers`, `xtask release-audit` PASS; testy workspace 704 / 0 (debug); tui-smoke 34/34, gui-smoke 8/8 s debug binárkou. Release testy NOT RUN.
- Zbývá z kroku 3: **3b** výběr commitu s hledáním (větve, tagy, hash; zpráva/autor — v enginu chybí výpis commitů), **3c** prefetch adresáře, odpojení a správa cache (dialog nad `git.mounts`).

## G.0R krok 3a2-1 — textový viewer přes celé okno, F2 zalamování, F4 editor vim → nano → emacs → vi (2026-12-15, D-42 a, b)

- Sdílený viewer (`crates/frontend/src/viewer.rs`): šířka řádku (`set_width`), posun do strany (`scroll_x`, Left/Right po 8 sloupcích, nejdál o kolik potřebuje nejdelší řádek stránky), **F2 zalamování** (výchozí vypnuto; dolů/nahoru po řádcích obrazovky i uvnitř dlouhého řádku), F4 hex beze změny; hex a zalomený text se do strany neposouvají. Quick View šířku nenastavuje (řádky celé jako dřív). Řádek delší než `MAX_LINE` (2048 B) dál pokračuje dalším řádkem.
- GUI: viewer je pevné okno přes celé okno FileCraftu (dříve modální 92 %), šířka = sloupce monospace, tlačítko Wrap (F2), „col N“ při posunu. TUI: šířka z rámu, titulek `TEXT · WRAP` / `col N`, nápověda F2.
- F4 v terminálu: `editor`, `$VISUAL`, `$EDITOR`, pak první nainstalovaný z vim, nano, emacs, vi; když není žádný, `file.edit` vrátí čitelnou chybu (dříve naslepo `vi`). GUI beze změny: systémová aplikace pro soubor (opener).
- Testy: `crates/frontend/tests/viewer.rs` (4), `crates/tui/tests/viewer.rs`, `crates/ui-egui/tests/gui.rs::f3_viewer_fills_the_window_scrolls_sideways_and_wraps`, upravený `edit_open_with.rs` (pořadí editorů; změna očekávání: bez editoru prázdné argv místo `vi`). RED commit měl clippy chybu (`let mut` v testu), opraveno v GREEN.
- RED `c2d4200`, GREEN `docs/tdd/G0R-3a2-1-viewer-editor-GREEN.txt`. Brány: fmt, clippy workspace PASS; testy workspace 708 / 0 + nové GUI/TUI testy (debug); tui-smoke 34/34, gui-smoke 8/8 (debug). Release testy NOT RUN.
- Další: 3a2-2 obrázky v GUI (fit / 100 %, PNG, JPEG, animovaný GIF, WebP přes `image-webp` + `zune-jpeg`).

## G.0R krok 3a2-2 — F3 prohlížeč obrázků v GUI (2026-12-15, D-42 c)

- `filecraft-thumbs::decode_picture`: celé obrázky v plné velikosti (strop jako u náhledů: 40 Mpx, strana 30 000). PNG, BMP, PNM vlastními dekodéry (Scaler bez zmenšení drží řádky přímo, bez 40 B/px součtů); **JPEG přes `zune-jpeg`** (i progresivní v plném rozlišení); **GIF všechny snímky** složené na plátno (disposal 1/2/3, průhlednost, prokládání, zpoždění; useknutý soubor nechá snímky před řezem); **WebP přes `image-webp`** (ztrátový, bezeztrátový s alfou, animovaný). Animace max. 256 MiB dekódovaných snímků. Náhledy a Quick View teď umí i WebP (první snímek).
- Sdílený `PictureView` (`crates/frontend/src/picture.rs`): čtení (max 128 MiB) a dekódování mimo UI vlákno, chyba čitelně v okně, animace podle zpoždění snímků (0 ms = 100 ms jako prohlížeče) ve smyčce, `scale_for` = přizpůsobit oknu, když je větší, jinak 100 % (nikdy nezvětšuje). F3 na obrázku v GUI (`terminal == false`, přípona png/jpg/jpeg/gif/webp/bmp/ppm/pgm) ho otevře; TUI dál ukazuje hex. Esc/F3/F10 zavře.
- GUI: okno přes celé okno FileCraftu, obrázek uprostřed, rozměry v titulku, textury snímků se nahrávají při prvním zobrazení, překreslení podle zpoždění snímku. Barvy z palety (release-audit).
- Závislosti: `image-webp` 0.2.5, `zune-jpeg` 0.5.15 (+ `byteorder-lite`, `quick-error`, `zune-core`), DEPENDENCIES.md, verify-vendor PASS. Fixtures z PIL: `anim.gif`, `overlay.gif`, `lossy.webp`, `lossless.webp`, `anim.webp`, `wide-progressive.jpg`.
- Testy: `crates/thumbs/tests/picture.rs` (4), `crates/frontend/tests/picture.rs` (4), `crates/ui-egui/tests/gui.rs::f3_on_a_picture_fits_large_ones_and_shows_small_ones_at_100_percent` (geometrie vykreslené textury 1600×1200 → do okna se zachovaným poměrem; 4×2 → 100 %).
- RED `898d0f8`, GREEN `docs/tdd/G0R-3a2-2-pictures-GREEN.txt`. Brány: fmt, clippy, `xtask layers`, `xtask release-audit` PASS; testy workspace 719 / 0 (debug); tui-smoke 34/34, gui-smoke 8/8 (debug). Vizuální kontrola na skutečném displeji a release testy NOT RUN. Video (D-42 d) je v ROADMAP jako TODO.

## D-43 — rychlé opravy: „..“ v prázdném adresáři, dokončené operace, +/- podle masky (2026-12-15)

- **Prázdný adresář:** kurzor stojí na „..“ (frontend dřív kurzor nastavoval jen při neprázdném výpisu; teď podle řádků včetně „..“). Enter na „..“ vrátí kurzor na adresář, odkud se přišlo.
- **Operace:** pruh operací (GUI i TUI) ukazuje jen nedokončené (`Frontend::shown_operations`); dokončená operace jednou ohlásí výsledek ve stavovém řádku („Copy done“, „… cancelled“, „… failed: …“, „… done with N failure(s)“, „… interrupted: Tools → Recover interrupted operations“). Prosté „done“ nepřepíše zprávu nastavenou mezitím (F4 v archivu), problémy ano. `recovery_required` se počítá jako skončená (dřív `busy()` zůstávalo pravdivé a pruh ji držel jako běžící). Engine je dál vrací v `operation.list`.
- **+ / -:** dialog masky (prázdná = `*`, `abc.*`, víc masek přes `;` nebo mezeru, bez ohledu na velikost písmen), ve výchozím stavu jen soubory, F2 i adresáře, „..“ nikdy. Engine: `selection.mask {target?, mask, select, dirs?}` → `matched` (dřív v katalogu jako neimplementovaný). Ctrl+A dál vybere vše. V menu položka není: TUI menu ve 100×30 nemá místo pro další řádek (ověřeno testy menu); klávesy jsou v F1.
- Změny očekávání (D-43): sdílený scénář „selection keys“ (Ctrl+A, `-` F2 Enter místo `+`/`-` = vše/nic), `gui.rs::insert_selects_and_advances_minus_and_plus_by_mask_ctrl_a_all`, `crates/tui/tests/mouse.rs` (Ctrl+A místo `+`).
- Testy: `tests/harness/tests/quick_fixes.rs` (4). RED `1d2b40b` (měl clippy chybu v doc komentáři, opraveno v GREEN), GREEN `docs/tdd/D43-quick-fixes-GREEN.txt`. Brány: fmt, clippy, `xtask release-audit` PASS; testy workspace 723 / 0 (debug); tui-smoke 34/34, gui-smoke 8/8 (debug). Release testy NOT RUN.

## D-44 — kurzor na novém adresáři, virtuální disky C:–Z: (2026-12-15)

- **F7:** po vytvoření stojí kurzor na novém adresáři (engine `file.mkdir` bez `parent` nastaví kurzor cílového panelu; výpis, který následuje, ho drží). Výběr se nemění.
- **Disky:** bookmark má volitelné písmeno `drive` C–Z (velké; jedno písmeno má nejvýš jeden bookmark, přiřazení ho jinému vezme; `null` ruší; A, B, víc znaků a jiné typy = `invalid_params`). `bookmark.add` / `bookmark.edit` přijímají `drive`, `bookmark.list` ho vrací. Disk míří kamkoli, kam bookmark (adresář, archiv, Git).
- **Alt+F1 / Alt+F2:** seznam disků podle písmene pro levý / pravý panel; písmeno nebo Enter otevře disk v tom panelu a panel se stane aktivním; šipky, Home/End, Esc. Bez disků se seznam neotevře a stavový řádek řekne, jak disk vytvořit. GUI i TUI kreslí totéž; v seznamu bookmarků je písmeno před názvem.
- **Ctrl+D, F2:** další písmeno C–Z přiřadí disk řádku pod kurzorem, Delete/Backspace ho zruší, Esc nechá být; jiné písmeno ohlásí, že disk je C až Z.
- Pozor: Alt+F1 a Alt+F2 si v některých desktopech (GNOME: přehled / spuštění příkazu) bere správce oken dřív, než se dostanou k FileCraftu; v terminálu fungují, pokud je terminál propustí.
- Testy: `tests/harness/tests/drives.rs` (4), `crates/tui/tests/drives.rs`. Úprava testu po RED: ve scénáři prázdného seznamu se nejdřív zavře seznam bookmarků (ten drží klávesnici). RED `6d2847a`, GREEN `docs/tdd/D44-drives-mkdir-GREEN.txt`. Brány: fmt, clippy, `xtask release-audit` PASS; testy workspace 727 / 0 + TUI test (debug); tui-smoke 34/34, gui-smoke 8/8 (debug). Release testy NOT RUN.

## G.0R krok 3b/3c — výběr commitu, mounty a cache v GUI i TUI (2026-12-15, D-45)

- Engine: `git.log {mount, query?, limit?}` (scope `read`): nejvýš 10 000 nejnovějších commitů větví a tagů (`git log --branches --tags --date-order` jen nad lokální cache, bez spojení), hledání v Rustu: zpráva a autor bez ohledu na velikost písmen, hash podle prefixu (4+ hex); `{commits: [{commit, time, author, subject, refs}], more}`. `filecraft-git::Mount::log`.
- **Alt+C** (Git panel): větve, tagy, pak commity (1000 nejnovějších, načtené při otevření, psaní zužuje v paměti, git neběží při psaní ani kreslení); řádek commitu = zpráva, 12 hex, datum, autor; Enter / klik = `git.open`, indikátor panelu se přepočítá. Mimo Git panel jen hláška ve stavovém řádku.
- **Alt+G**: cache (připojeno / v cache, adresa, velikost) a kvóta; **Enter** otevře (připojený na výchozí větev bez sítě, jen v cache přes `git.mount`), **P** stáhne soubory adresáře aktivního Git panelu (`git.prefetch`, „Downloaded N file(s)“), **U** odpojí (když ho panel ukazuje, engine odmítne a stavový řádek řekne proč), **Del** podruhé smaže cache (připojenou ne: „U unmounts“), jiná klávesa potvrzení zruší.
- Sdílený scénář „Alt+C picks a commit by its message, Alt+G lists the cache“ (headless, GUI, TUI se shodnými snímky), `tests/harness/tests/git_frontend.rs` (+4), `crates/tui/tests/git.rs` (+1), katalog/SPEC (`git.log`), `git_mount.rs` (scope `git.log`). Úprava testu po RED: Backspace v poli je věc frontendu (TUI pole, GUI textové pole), sdílený test ho nepoužívá.
- `edit_frontend::f4_edits_with_the_configured_editor` jednou selhal při plném běhu (souběh čtení souboru falešného editoru), 3× samostatně PASS — známá nestabilita, k prověření.
- RED `c12c35b`, GREEN `docs/tdd/G0R-3bc-git-picker-mounts-GREEN.txt`. Brány: fmt, clippy, `xtask layers`, `xtask release-audit` PASS; testy workspace 732 / 0 (debug); tui-smoke 34/34, gui-smoke 8/8 (debug). Release testy NOT RUN. **G.0R krok 3 je tím hotový**; zbývá G.01–G.03 (přihlašování) a G.0H krok 2.

## D-46 — Git bookmark s commitem a adresářem, obnova z cache; posun pohledu po návratu (2026-12-15)

- **Bookmark z Git panelu** (Ctrl+B, i `bookmark.add` s Git lokací z CLI/MCP) se uloží jako `git {url, rev: <celý hash>, path: "/adresář", ca_file?}` — dřív se ukládala lokace s id mountu, která po restartu nešla otevřít. `ca_file` se vezme z připojení (`Mount::ca_file`).
- **Otevření po restartu:** nepřipojená adresa se připojí z **lokální cache bez spojení** (`git.mount {fetch: false}`, `Mount::open_cached`); síť jen když cache chybí (klon) nebo v ní commit není (jeden fetch). Panel ukáže commit a adresář bookmarku (adresář, který v commitu není, = kořen). Ctrl+R stáhne stav serveru. Připojená adresa se použije bez spojení jako dřív (+ adresář).
- **CA:** bookmark s `ca_file`, jehož adresa není připojená, otevře v GUI i TUI dialog Mount Git předvyplněný adresou a CA; Enter otevře bookmark (s CA z dialogu, `bookmark.open {ca_file}`), chyba nechá dialog otevřený, Esc nic. Totéž z disků (Alt+F1/F2).
- **Posun pohledu:** když dorazí výpis panelu (návrat z adresáře, kurzor na adresáři, odkud se přišlo), frontend požádá o posun na kurzor hned. Jen při příchodu výpisu: opakované žádosti během animace posunu přestřelily (ověřeno `virtualized.rs`).
- Testy: `git_frontend.rs` (+2: restart a otevření z cache bez volání falešného ssh, Ctrl+R pak spojí; CA dialog), `quick_fixes.rs` (+1). RED `4eeb8ef`, GREEN `docs/tdd/D46-git-bookmark-scroll-GREEN.txt`. Brány: fmt, clippy, `xtask release-audit` PASS; testy workspace 736 / 0 (debug); tui-smoke 34/34, gui-smoke 8/8 (debug). Release testy NOT RUN.

## FC.11c — řazení velkých adresářů mimo vlákno UI (2026-12-19)

- **Problém (blokátor vydání z FC.11):** filtr a řazení výpisu běžely ve vlákně, které kreslí: 100k položek 0,35 s, 1M 5,2 s při každé změně řazení a po načtení.
- **Řešení:** `crates/engine/src/sorting.rs`. Na desktopu (GUI i TUI) staví pořadí výpisů nad 5000 položek worker `filecraft-sort`, menší se řadí na místě. Výsledek se převezme jen v `Engine::pump` (událost `view`). Do té doby panel drží poslední hotové pořadí; po vstupu do nového adresáře ukazuje prvních 5000 položek. Novější změna rozpracované řazení zruší. CLI a MCP řadí dál synchronně.
- **Přesnost příkazů:** `selection.all/invert/mask`, `view.filter_set`, Multi-Rename berou viditelné položky přímo z výpisu, ne z kresleného pořadí, takže platí hned i během řazení. Obnovení výpisu s velkým výběrem už neprochází výpis pro každé označené jméno.
- **Frontend:** TUI píše „sorting…“ v titulku panelu, GUI „· loading…“ / „· sorting…“ ve stavovém řádku; po dokončení pohled skočí na kurzor. V TUI dlouhá cesta dřív vytlačila z titulku i „loading…“, opraveno.
- **Měření (release, 2× Xeon 2,30 GHz):** nejdelší zdržení UI při změně řazení 100k 0,6 ms, 1M 2,9 ms; při načítání 1M 32 ms. Samotné seřazení 1M trvá dál asi 5,7 s, ale na pozadí. RAM s 1M 272 MiB (dřív 222 až 308 MiB podle běhu). N4020 BLOCKED.
- **Benchmark:** `bench_listing` od D-41 selhával (značka `.complete` se počítala jako viditelná položka); opraveno, přidáno měření zdržení UI.
- Testy: `crates/engine/tests/view_offthread.rs` (7), `crates/tui/tests/sorting.rs` (1). Test `an_order_dropped_on_arrival_is_built_again_when_wanted_again` přibyl až při implementaci (našel, že zahozené pořadí by se už nikdy nevyžádalo; před opravou selhal).
- RED `docs/tdd/FC11-c-sort-offthread-RED.txt`, GREEN `docs/tdd/FC11-c-sort-offthread-GREEN.txt`. Brány: fmt, clippy workspace, `layers`, `fs-audit`, `release-audit` PASS; testy workspace **744 / 0 / 18** debug i release; tui-smoke PASS, gui-smoke 8/8 (debug binárka). `trace` **FAIL** (37 částečně, 2 chybí). Wayland, N4020, MSRV a vizuální kontrola NOT RUN. GUI popisek nemá vlastní test.
- D-41 ověřeno na dotaz uživatele: skryté soubory jsou ve výchozím stavu vidět, volba je v nastavení `view.show_hidden`, přepíná ji Ctrl+H a menu View; beze změny kódu.

## FC.11d — předěl panelů a nápověda kláves (2026-12-19, D-47)

- **Předěl** (`crates/frontend/src/split.rs`, GUI i TUI): Alt+Shift+Left/Right, tažení myší, Alt+E nebo dvojklik 50:50, poměr v `panels.split`. **Alt+Z** jeden panel přes okno a zpět.
- **F1** (`crates/frontend/src/help.rs`): devět sekcí, první „Panels“; šipky, PgUp/PgDn a kolečko posouvají, psaní hledá. Nový test vyžaduje, aby v ní byla každá klávesa z `KEYMAP` i `REVIEW_KEYMAP`.
- **Menu:** do Go přibylo „One panel / both“ a „Equal panels (50:50)“. Aby se menu TUI vešlo do 100×30, zmizely dvě duplicity: „Swap panels“ z Tools a „Home“ z Bookmarks (obojí zůstává v Go).
- **Opravené chyby nalezené cestou:** (1) D-46: pohled se po návratu z adresáře neposunul na kurzor, když výpis dorazil před prvním `pump`; existující test proto selhával asi ve 13 % běhů, teď 0 ze 400. (2) GUI: zkratka s Alt stisknutá a puštěná v jednom snímku se vzala jako psaný text a spustila hledání (nalezeno na Xvfb s xdotool).
- Testy: `crates/tui/tests/split.rs` (6), `crates/ui-egui/tests/split.rs` (4), `frontend_keys.rs` (+1), sdílený scénář parity. Test zkratky v jednom snímku a test úplnosti nápovědy vznikly až při implementaci.
- RED `docs/tdd/FC11-d-split-help-RED.txt`, GREEN `docs/tdd/FC11-d-split-help-GREEN.txt`. Brány: fmt, clippy, `layers`, `fs-audit`, `release-audit` PASS; release **755 / 0 / 18**; poslední celý běh debug 754 / 1 / 18, selhal nahodilý test ZIPu (viz HANDOFF, stejná četnost i na `c2561b5`). tui-smoke 34/34, gui-smoke 8/8 (release). Předěl, Alt+Z a F1 prohlédnuty na snímcích z Xvfb a v tmux. `trace` **FAIL** (37 částečně, 1 chybí). Různá DPI, Wayland a N4020 NOT RUN.

## T1 + T2 — vestavěný terminál (2026-12-19, D-48, D-49)

- **Rust:** `rust-toolchain.toml` = `stable`, `rust-version` 1.97; stačí `cargo …`, nic se nestahuje. MSRV 1.95 se nesleduje.
- **T1 jádro** (`crates/terminal`): PTY bez `unsafe` přes pomocníka `filecraft --pty-child`, tři vlákna (výstup s omezenou frontou, vstup, konec), emulátor `vt100`, odpovědi na dotazy (kurzor, stav, DA1, DA2), zvonek, titulek bez řídicích znaků. Schránku (OSC 52) výstup číst ani psát nemůže. Testy opakovaně 0 selhání ze 150 běhů; první verze dvou testů byla nahodilá (signál mezi fork a exec bashe), commit `T1 GREEN` s nimi odešel předčasně, opraveno hned dalším.
- **T2 v GUI i TUI:** Alt+T a Ctrl+O otevřou, přepnou a schovají; Ctrl+O jde do programu, když nějaký běží. Alt+Z celé okno, Alt+Shift+Up/Down nebo tažení výška (`terminal.height`), vim apod. přes celé okno (`terminal.fullscreen_apps`), Shift+PgUp/PgDn a kolečko historie, vložení textu najednou (bracketed paste; v GUI Ctrl+Shift+V), dotaz při ukončení s běžícím programem. „Shell here“ je v menu jako „External terminal“, bez klávesy.
- **Změněná očekávání testů:** Ctrl+O = `Action::Terminal` (dřív `Shell`), `tui-smoke` ověřuje vestavěný terminál místo předání obrazovky shellu. Externí shell v TUI tak nemá smoke test, jen testy enginu.
- **Opraveno cestou:** roura sledování složek (`linux_watch.rs`) neměla `CLOEXEC`, dědil ji každý spuštěný program a dlouho běžící program mohl zablokovat ukončení FileCraftu. Menu F9 vynechá mezery mezi skupinami, když by kvůli nim přibyl sloupec.
- **TUI smyčka** čeká na klávesy i vlastní vlákna najednou (`WakePipe`), tik 1 s místo 250 ms.
- **Číslované barvy** se na pozadí motivu zesvětlí na čitelný kontrast; přesné barvy a barvy na vlastním pozadí programu zůstávají.
- **Ověřeno živě:** mc 4.8.30 v tmux (Alt+T, vim, ukončení bez zbylých procesů), okno na Xvfb (vim, čeština, barvy, 0 % CPU v klidu).
- RED `docs/tdd/T1-terminal-core-RED.txt`, `T2-terminal-ui-RED.txt`, GREEN tamtéž. Brány: fmt, clippy, `layers`, `fs-audit`, `release-audit`, `verify-vendor` PASS; testy **785 / 0 / 18** debug i release; tui-smoke 39/39, gui-smoke 8/8. `trace` FAIL (37 částečně, 1 chybí). Wayland, N4020, zsh a fish NOT RUN.

## T3 — příkazová řádka (2026-12-19, D-48)

- Řádek pod panely v GUI i TUI (`crates/frontend/src/cmdline.rs`). Enter dá příkaz trvalému shellu vestavěného terminálu; je-li shell jinde než panel, nejdřív `cd`, a příkaz se pošle teprve, když tam shell opravdu je. Nepodaří-li se to, text se vrátí do řádky a nic se nespustí.
- `cd` v shellu přesune aktivní panel. Běžící program dostane klávesy a po skončení se vrátí panelům. Běží-li něco, další příkaz počká v řádce.
- Prázdná řádka = klávesy panelů jako dřív; s textem patří Delete, Shift+Delete, mezerník, `+ - *`, Backspace a šipky vlevo/vpravo textu. Alt+Enter jména, Alt+A cesta, Alt+P/Alt+N historie (`command-history.json`, 0600, bez řádků začínajících mezerou), Ctrl+W slovo.
- Jména se uvozují (`quote`): test se jmény `$(touch pwned)`, s novým řádkem, apostrofem, úvodní pomlčkou a mimo UTF-8.
- **Hledání** na Ctrl+S a tlačítku ve stavovém řádku. Vypnutím `commandline.enabled` psaní zase hledá.
- **Shell čeká / pracuje** se pozná i u vestavěných příkazů (`read`, smyčky): podle režimu terminálu, ne jen podle skupiny procesů.
- Ověřeno živě v bash, zsh, fish a dash (včetně rozepsaného textu v promptu), v mc a v okně na Xvfb.
- Změněná očekávání: tři kontroly v testech T2 a dvě místa v `tui-smoke` (psaní už nehledá). RED `docs/tdd/T3-command-line-RED.txt`.
- Brány: fmt, clippy, `layers`, `fs-audit`, `release-audit` PASS; testy **797 / 0 / 18** debug i release, terminálové sady navíc 15× bez selhání; tui-smoke 41/41, gui-smoke 8/8.

## Plný disk — kopírování a přesun (2026-12-19, D-50)

Podnět uživatele: na disku se 14 kB volnými nešlo soubor zkopírovat ani přesunout. Zopakováno na skutečných malých discích (ext4, 0 a 14 kB volných) a porovnáno s `cp` a `mv`.

- **Příčina 1:** každá operace nejdřív psala crash journal. Když byl jeho disk plný, odmítla se i věc, která místo nepotřebuje: přesun v rámci disku, kopie a přesun jinam, koš.
- **Příčina 2:** journal sám zabral poslední bloky (4 až 8 kB), takže se nevešel soubor, který by se vešel.
- **Příčina 3:** přepis souboru bezpečnou cestou chce místo pro starou i novou verzi. Přímý zápis (FC-FS-09) uměl engine, ale **žádné okno ho nenabízelo**; TRACEABILITY ho přesto vedla jako hotový.
- **Příčina 4:** stavový řádek hlásil jen „Copy failed“ bez důvodu.
- **Opraveno:** viz D-50 ve SPEC; dialog „Not enough space“ v GUI i TUI (`crates/frontend/src/full_disk.rs`, F2 zaškrtne), důvod první chyby ve stavovém řádku, u koše rada Shift+F8. Multi-Rename při selhání journalu uprostřed vrátí už přejmenované soubory (dřív zůstaly s dočasnými jmény do obnovy).
- **Nejde a nepůjde:** nový soubor větší než volné místo. Na úplně zaplněném btrfs odmítá přejmenování samo jádro.
- **Neověřeno:** btrfs s přepisem na místě (kopie při zápisu místo potřebuje), XFS, kvóty.
- **Změněný význam:** `direct_possible` je pravda jen tehdy, když by se přímý zápis vešel (dřív vždy).
- Zápis do logu, který FC-FS-09 chce, čeká na logy (FC-SET-03).
- RED `docs/tdd/D50-full-disk-RED.txt`, GREEN `D50-full-disk-GREEN.txt`. Brány: fmt, clippy, `layers`, `fs-audit`, `release-audit`, `verify-vendor`, tui-smoke, gui-smoke PASS; testy **803 / 0 / 18** debug i release; nové sady 15× bez selhání; živě v tmux na disku s 0 kB. `trace` FAIL jako dřív.

## T4 — pohodlí terminálu a editor asociací (2026-12-19, D-51, FC-OPEN-02)

- **Tools → Terminal settings…** a **Associations…** v GUI i TUI, jeden sdílený dialog (`crates/frontend/src/settings_dialog.rs`): nic se neuloží před Enter, vadné číslo se ohlásí a neuloží se nic.
- **Myš:** tažení označí i přes historii, dvojklik slovo nebo cestu, pravé tlačítko kopíruje. Programy s myší (vim, htop, mc) ji dostanou, `less` bez myši dostane šipky. Kódování v `crates/terminal/src/mouse.rs`.
- **Nastavení:** `terminal.bell`, `cursor`, `scroll_step`, `scroll_on_output`, `scroll_on_key`, `copy_on_select`, `font_size`. Každé má test účinku; `scrollback` platí pro nový terminál.
- **Asociace:** pět skupin, pořadí pravidlo → skupina → systém.
- Testy **815 / 0 / 18**; terminálové sady 8× bez selhání. fmt, clippy, `layers`, `fs-audit`, `release-audit` PASS.
- NOT RUN: Wayland, skutečné upozornění okna v liště, OSC 52 v různých terminálech.

## 13 chybějících funkcí (2026-12-19, D-49, D-52)

| Požadavek | Co přibylo |
|---|---|
| FC-OPEN-02 | editor asociací s pěti skupinami (viz T4) |
| FC-PNL-01 | pořadí tabů: klávesy, menu, v okně tažení |
| FC-PNL-03 | synchronní navigace i do archivů, značka SYNC |
| FC-UX-02 | volné místo ve stavovém řádku, připojené disky, jména a cesty do schránky |
| FC-UX-03, FC-SET-02 | vlastní klávesy, Tools → Keys… |
| FC-VIEW-01 | obrázky v TUI (mřížka, Quick View, F3), snímek z videa |
| FC-VIEW-03 | řazení a barvy podle oprávnění |
| FC-UX-06 | nastavení `renderer`, kdo kreslí je v F1, menu Help a logu |
| FC-UX-07 | nápis SAFE MODE, kontrola nastavení bez zápisu, nic se nespouští |
| FC-SET-03 | log s rotací |
| FC-SBCR-09 | otevření review i porovnání na pozadí |
| FC-CMD-01 | všech 27 dosud neimplementovaných příkazů |

- Navíc **Tools → Settings…** a F9 menu, které se v malém terminálu posouvá po sloupcích (Left/Right skáče po nabídkách).
- **Změněná očekávání testů:** F9 menu v 100 sloupcích ukáže tři sloupce místo čtyř; prázdný seznam disků už neexistuje; F3 na obrázku v TUI ukáže obrázek místo hexu; kontrola „neimplementovaný příkaz to přizná“ nahrazena kontrolou, že žádný takový není.
- **Opraveno cestou:** `sort by` na sloupci oprávnění v okně nereagoval; safe mode dřív mohl spustit program přes Enter.
- Nahodilý test v terminálu (hledal „98“, které bylo i v názvu dočasné složky) opraven, pak 0/25.
- Testy **843 / 0 / 18** v debug i release; fmt, clippy, `layers`, `fs-audit`, `release-audit`, `verify-vendor`, tui-smoke a gui-smoke (nově 15 kontrol) PASS. Živě okno na Xvfb a TUI v tmux.
- NOT RUN: Wayland, N4020, DPI, schránka na skutečné ploše. Odezva review se 100k změnami znovu neměřena.

## Chybějící testy (2026-12-20, D-53)

Mezery z `docs/TRACEABILITY.md`: z 27 částečných požadavků zbylo 11, samé prostředí (Wayland, DPI, N4020) a procesní položky. Testy našly skutečné chyby:

| Chyba | Projev | Oprava |
|---|---|---|
| Obnova po pádu nepoznala žurnál běžící operace | druhý spuštěný FileCraft při startu rozbil právě běžící kopírování prvního | žurnál je zamčený procesem, uklízejí se jen soubory procesu, který spadl |
| Rozbalení a kopie z Gitu na plný disk | v cíli zůstaly prázdné nebo useknuté soubory pod pravými jmény; s „přepsat“ by nahradily dobré | nedopsaný soubor se smaže a ohlásí |
| `file.write_chunk` po chybě zápisu | v rozepsaném souboru zůstala část bloku, opakování by data zdvojilo | chyba ukončí celý zápis |
| Opuštěný velký TAR.GZ se četl dál | dva takové zabraly oba pracovní procesy a panely čekaly | čtení se zastaví |
| Rozepsaný zápis bez pokračování | staging soubor zůstal navždy (SPEC §11.1 slibuje úklid) | konec po 10 minutách, při ukončení i po pádu |
| `file.read` na konci obřího souboru | četl od začátku | přeskočí na místo |
| `file.find` s neplatným kořenem | „nic nenalezeno“ | chyba |
| Zbytky po pádu při ukládání nastavení | `.craft_tmp` zůstávaly | po dni se uklidí |
| Chybová hláška knihovny ZIP na stderr | přepsala obrazovku TUI | potlačena, chybu hlásí FileCraft |
| FileCraft spuštěný skriptem na pozadí nebo přes `nohup` | v jeho terminálu nefungovalo Ctrl+C | shell dostane signály ve výchozím stavu (pomocí `env --default-signal`, coreutils 8.31+) |
| MCP ignorovalo `notifications/cancelled` | dlouhé hledání nešlo zrušit | ruší běžící i čekající požadavek |

- **Nahodilý test ZIPu v GUI** (3–5 %): výpis operací už hlásil konec, ale engine ho ještě nezpracoval a panel nebyl obnovený. `busy()` to teď počítá; 0 selhání z 200.
- **Nové sady:** `streamed_writes`, `config_crash`, `large_and_endless`, `pack_space`, `watch_overflow` (engine), `broken_disk` a dvě obnovy (ops), `cancel` (MCP), `catalogue` a `fuzz` (celý katalog, korpus `tests/harness/corpus`), neplatná adresa (GUI), plný disk u Gitu.
- **Fuzz:** 300 000 změněných vstupů na každý ze čtyř cílů bez nálezu; běžně 3 000 až 40 000.
- **Nová brána `scripts/isolated.sh`:** CLI, MCP, okno a TUI bez sítě pod strace, odpojení disku během přesunu; s `--build` i celé §1.4.5.
- **Prošlo bez opravy:** krátký zápis, chyba čtení zdroje, odpojený disk, plný disk při balení, přetečení inotify, cykly symlinků, pád při ukládání nastavení a tématu.
- RED `docs/tdd/D53-missing-tests-RED.txt`.

**Omezení:** staging soubor balení (`.<jméno>.filecraft-pack-…`) po zabití procesu zůstane, uklidí ho jen normální konec nebo chyba.

## Slučování složek (2026-12-20, D-54)

- F6, Alt+F9 a kopie i přesun v sandboxu slučují do existující složky; dřív „přeskočit“ přeskočilo celou složku a „přepsat“ skončilo chybou.
- Testy `crates/ops/tests/merge.rs` (jeden i dva disky, všechna pravidla, výsledek stejný jako u F5, zrušení, symlink a soubor proti složce, `x/x` o úroveň výš), `crates/engine/tests/merge.rs` (ZIP, TAR.GZ, sandbox), pád uprostřed v `recovery.rs`. Před opravou 7 z 8 testů `ops` selhalo.
- **Změněné očekávání:** `archives.rs::pack_and_unpack_through_commands` čekal přeskočení celé složky; teď čeká sloučení a přeskočení jednotlivých souborů.
