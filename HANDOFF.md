# FileCraft — HANDOFF

Stav k 2026-12-20 (po chybějících testech, D-53; předtím plný disk, D-50; předtím T3 příkazová řádka; předtím 2026-12-15 po D-39 krocích 0–3, D-40 a D-41; dřív 2026-12-12 po G.0R kroku 1), větev **`fc-00`** (hlavní; `draft` je v ní celá obsažená a dál se nepoužívá).
Normativní obsah: `SPEC.md` (rozhodnutí §0.1, poslední D-35), postup `ROADMAP.md`, skutečné výsledky `REPORT.md`, RED/GREEN záznamy `docs/tdd/`.

## Kde jsme

- FC.01–FC.06 hotové, **FC.06a (ADDON Access Policy) hotové včetně release blockeru** — všechny zápisy jdou přes handle adresářů pod připnutým rootem.
- **Revize kódu (D-32) hotová**, kroky 1–4:

| Krok | Obsah | Commity (RED → GREEN) |
|---|---|---|
| 1 | B1 FIFO nezamrzne (jediné neblokující otevírání obsahu), B2 přímý zápis, B4 pravdivý Partial u přesunu, B5 ne-UTF-8 jména, fmt | `1f4add7` → `888d263`, `7e7c918` |
| 2 | P1 I/O relativní k handle pro neomezený i omezený režim, omezení mountů ze startu, P4 jediný validátor (automatizace = `AccessPolicy`), B3, B8, B11, `cargo xtask fs-audit`, stres test, testy jako `nobody`, mounty v `unshare` | `10bbc91` → `d742477` |
| 3 | P3 typované schéma parametrů + validátor před handlerem (B10), P2 strukturované `subject`/`source` na hranici (B6, B9) | `05b092b` → `afe88e8` |
| 4 | P8: crate `filecraft-frontend` (keymapa, akce, stavy dialogů a nástrojů), egui `App` jen kreslí; sdílené scénáře + parita GUI ↔ headless; oprava Shift+F6 (posílal neznámý `name`) | `cb2593a` → `74beb2b` |

- **FC.06b TUI hotové** (D-28, návrhy kláves a launcheru D-33 čekají na potvrzení uživatelem):

| Část | Obsah | Commity |
|---|---|---|
| audit + vendor | `ratatui` 0.30.2 (bez default features, jen `crossterm`) + `crossterm` 0.29.0, vendor 109.7 → 118.6 MiB | `b33fdc6` |
| TUI | `crates/tui` (`Tui` nad `Frontend`, ratatui kreslení, `run()`), launcher `--tui`/`--gui` + automatika, F1, sdílené `MENU`, `xtask layers` GUI↔TUI, `scripts/tui-smoke.py` | `fb0a15c` → `6071f31` |
| parita | Ctrl+L Go to (historie), Ctrl+P/B/K ovládání operace (i v dialogu kolize), zrušená operace hned nenabízí kolizi | `480ffa7` → `127d577` |

- **FC.07 hotové** (D-34): krok 1 TUI myš a Multi-Rename (`bd4b0a9` → `9b126ca`), krok 2 Smart Open (`318b91d` → `c3e535b`), krok 3 prohlížeč po oknech s hexem a krok 4 F4/Open With (`cee7980` → `6c2befd` → `dd2a92f`).
- **FC.08 SandboxFS hotové** (D-35). Kroky: 1 jádro `crates/sandbox` (`c8613df` → `14dd2ec`), 2 kvóta a místo (`f727512` → `6a6b951`), 3a sandboxová session (`70e7099` → `da3d134`), 3b pack/unpack, Multi-Rename, kolize, streamované zápisy, `--root` + sandbox (`1274d70` → `b4d0056`), 4 diff/validate/commit/discard a obnova commitu (`9248916` → `ae13947`), 5 SB-T09/T10, úklid po commitu + `sandbox.remove`, base podle identity (`dbc969b` → `505aaf2`). Body kroku 4 rozhodnuty uživatelem 2026-12-11 (D-35). Odchylky kroku 1 (`sandbox.json`, `flock`, CRC-32) bez námitky.
- **FC.09 kroky 1–4 hotové** (CLI, MCP dual-era, SB-T01/SB-T08/FC-SB-11/AT-FC-AP-06C, krok 4 = `docs/AGENT_SANDBOX.md` + `apps/filecraft-mcp/tests/doc.rs`), viz REPORT. **FC.09 uzavřené** (brány všechny PASS, 505 testů, release binárka `filecraft` v kořeni repa podle SYNC). **FC.10 technicky hotové** (2026-12-12): Change Review, view modes a sloupce, thumbnaily a Quick View, témata s editorem, toolbar, kontextové menu, klikací cesta. Brány viz REPORT „FC.10 uzavření“ (629 testů, gui-smoke 8/8, tui-smoke 27/27). **Otevřené:** Wayland regrese NOT RUN, vizuální kontrola obrazovky a DPI NOT RUN, TODO asynchronní `tree.children`.

**FC.11 provedené, ale neuzavřené** (2026-12-12, REPORT „FC.11“): `trace`, `release-audit`, benchmarky (`docs/bench/FC11.md`), AP.E, balíček. **Blokuje vydání:** `cargo xtask trace` FAIL (37 částečně, 1 chybí; seznam v `docs/TRACEABILITY.md`), N4020 BLOCKED, Wayland NOT RUN. Release binárku neměnit do G.03 (SYNC).

**`v1.0.0-rc1`** (2026-12-12, rozhodnutí uživatele): kandidát = commit `2deb63e` ve `fc-00` (git tagy se nepoužívají), finální `v1.0.0` až po blokerech výše. **G.00 hotové (2026-12-12), rozhodnutí D-36 (WIP):** Git v1.1 přes **systémový `git` ≥ 2.32**, SSH i HTTPS, **nejdřív SSH** (G.0R), HTTPS v G.0H; žádná nová závislost. Izolace ověřena `docs/g00/git-isolation.sh` (11/11 PASS, git 2.43; skutečný OpenSSH NOT RUN). Pravidla volání v SPEC §17.2 (env -i, config jen `-c`, `--git-dir` + cwd mimo repa, `protocol.allow`). Gitoxide audit v `docs/G00-audit.md` je jen podklad. Runtime závislost `git` (a OpenSSH) zapsat do `DEPENDENCIES.md` (generuje `scripts/gen_dependencies.py`) spolu s kódem G.0R. **G.0R krok 1 hotový (2026-12-12, D-37, SPEC §17.4):** crate `crates/git` (`filecraft-git`) — runner, SSH adresy, generovaná `-F` konfigurace, částečný klon, fetch, refs, revize, strom, bloby; 20 testů s falešným `ssh` (`crates/git/tests/common`). Výpis stromu nikdy nesahá na síť, velikost jen u blobů v cache (REPORT „G.0R krok 1“). Brána `release-audit` hlídá `Command::new` mimo `crates/git/src/run.rs`.

**G.0R krok 2 hotový (2026-12-12):** `Location::Git` ve VFS a enginu, příkazy `git.mount/open/refs/fetch/prefetch/mounts/unmount/cache_remove`, F3/F5, kvóta cache (REPORT „G.0R krok 2“). Testy enginu `crates/engine/tests/git_mount.rs`, sdílený fixture `filecraft_testkit::git::GitServer` (falešný ssh + lokální upload-pack).

**G.0H krok 1 hotový (2026-12-12, D-38):** anonymní HTTPS mounty (`git.mount {url: https://…, ca_file?}`), ověřené TLS, žádná přesměrování ani přihlašovací údaje; testy s `TestCa` + `HttpsServer` v testkitu (openssl, python3).

**D-39 hotové (2026-12-15):** krok 0 v terminálu výchozí TUI (`terminal.always_tui` = true, `.desktop` s `--gui`), krok 1 Alt+I/Alt+O (`nav.goto {cursor}`, `nav.enter {into}`), krok 2 bookmarky v2 (cesta i veřejné Git repo, Ctrl+B, Ctrl+D s `/` a D/F3 detailem; operace do pozadí Ctrl+Shift+B), krok 3 Ctrl+O (`shell.open`, `terminal.program`). Viz REPORT „D-39 krok 0–3“.

**D-40 hotové (2026-12-15):** výchozí motiv Norton Commander v GUI i TUI. **D-41 hotové (2026-12-15):** skryté soubory a adresáře viditelné ve výchozím stavu (`view.show_hidden` = true, Ctrl+H přepne tab a volbu uloží). Viz REPORT.

**G.0R krok 3a hotový (2026-12-15):** Ctrl+G dialog „Mount Git“, indikátor Git panelu (jen pro čtení), Ctrl+R = `git.fetch`; sdílený scénář s falešným `ssh` (`scenarios::context`, `GitServer::new_in`, adresa `git@fakehost:src`). Klávesy čekají na potvrzení. Viz REPORT.

**G.0R krok 3a2 hotový (2026-12-15, D-42):** viewer přes celé okno s posunem X/Y a F2 zalamováním, F4 hex; F4 editor vim → nano → emacs → vi; F3 prohlížeč obrázků v GUI (fit/100 %, animovaný GIF/WebP, `image-webp` + `zune-jpeg`). Video = TODO. Viz REPORT.

**D-43 hotové (2026-12-15):** „..“ v prázdném adresáři, dokončené operace mizí z pruhu (výsledek ve stavovém řádku), +/- výběr podle masky (`selection.mask`).

**D-44 hotové (2026-12-15):** kurzor na novém adresáři po F7; virtuální disky C:–Z: (bookmark s písmenem, Alt+F1/Alt+F2, F2 v Ctrl+D).

**D-46 hotové (2026-12-15):** Git bookmark = adresa + commit + adresář (+ CA), po restartu se otevře z cache bez sítě, s CA se zeptá předvyplněným Mount Git; pohled se posune na kurzor po návratu z adresáře.

**G.0R krok 3 hotový (2026-12-15, D-45):** Alt+C výběr commitu (`git.log`), Alt+G mounty a cache (P prefetch, U odpojit, Del smazat). Další podle uživatele: FC.11.

**Původní plán kroku 3 (uživatel 2026-12-12: „vše git samozřejmě v TUI i GUI“, D-28; uživatel 2026-12-15: pokračovat):** G.0R krok 3b výběr commitu s hledáním, 3c prefetch / odpojení / správa cache. Celý obsah kroku 3: Git v GUI i TUI přes sdílenou vrstvu `crates/frontend`: dialog „Připojit Git“ (adresa, volitelně CA soubor), výběr commitu s hledáním (větve, tagy, hash; zpráva/autor), Ctrl+R = `git.fetch`, prefetch adresáře, odpojení a správa cache, indikátor Git panelu (jen pro čtení); scénář v `tests/harness/src/scenarios.rs` pro headless, GUI i TUI. Pak G.01 (broker, tokeny pro HTTPS, passphrase SSH). Uzavřeno pro dnešek na žádost uživatele.

**FC.11c hotové (2026-12-19):** velké výpisy (nad 5000 položek) řadí na desktopu worker (`crates/engine/src/sorting.rs`), vlákno UI nečeká. Nový kód, který potřebuje jen viditelné položky, má použít `Tab::visible()` / `Tab::selected()` (přesné hned), ne `view()` / `rows()` (ty ukazují poslední hotové pořadí). **FC.11d hotové (2026-12-19, D-47):** předěl panelů, jeden panel přes okno (`crates/frontend/src/split.rs`), nápověda F1 se sekcemi a hledáním (`help.rs`; test hlídá, že obsahuje každou klávesu keymapy). Z FC.11 zbývá: FC-SET-03 (logy), 37 částečných, N4020, Wayland.

**D-50 hotové (2026-12-19):** plný disk (REPORT „Plný disk“). Journal v `crates/ops` se zakládá líně přes `Runner::jrec`; nový krok ho má volat stejně, nikdy `Journal::begin` přímo. **T4 a 13 chybějících funkcí hotové (2026-12-19, D-51, D-52).** Klávesy čti přes `Frontend::shortcut` a `self.keymap`, ne přes konstantu `KEYMAP` (ta je jen výchozí). UI příkazy enginu vyřizuje `crates/frontend/src/ui_request.rs`. **Další:** chybějící testy (seznam v `docs/TRACEABILITY.md`, stav „částečně“).

**Chybějící testy hotové (2026-12-20, D-53, REPORT „Chybějící testy“):** `trace` hlásí 11 částečných požadavků, jen prostředí a proces. Nový příkaz katalogu hlídají testy v `tests/harness/tests/catalogue.rs` samy. Dlouhé čtení archivů obaluj `filecraft_vfs::stoppable`. Kdo maže po pádu, musí respektovat zámek žurnálu. Nová brána `scripts/isolated.sh` (před vydáním s `--build`, asi 15 minut a 5 GB). **Na rozhodnutí uživatele:** slučování složek při přesunu a rozbalení.

## Pracovní pravidla

- **SYNC (uživatel, 2026-12-11):** binárka v repu je buď aktuální, nebo tam není. Od konce FC.09 je v kořeni repa `filecraft` (release); další výměna až po G.03, do té doby ji při změně kódu neaktualizovat bez domluvy. Kdo spouští FileCraft lokálně, sestaví si ho: `cargo build --release -p filecraft` → `target/release/filecraft`.

- **Commit a push (uživatel, 2026-12-15):** po každém dokončeném kroku (RED i GREEN commit, brány zelené) automaticky `git push` do hlavní větve `fc-00`, bez ptaní.
- D-12: před každým krokem, který není výslovně odsouhlasený, zastavit a zeptat se.
- Dlouhé buildy a testy pouštět na pozadí a stav kontrolovat po ~90 s (`sleep 90`), ne po 540 s (uživatel, 2026-12-11).
- Striktní TDD: RED testy v samostatném commitu, výstupy do `docs/tdd/`, pak GREEN. Neoslabovat dřívější testy; každou změnu očekávání zdůvodnit v REPORT.
- Nespustitelné = NOT RUN/BLOCKED, nikdy PASS.
- Žádná nová závislost bez schválení (testkit používá jen `rustix`, který už je v grafu).

## Sestavení a brány

Rust: nainstalovaný `stable`, nejméně 1.97 (D-49). Nic se nestahuje ani nenastavuje, stačí `cargo …`.

```sh
cargo fmt -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline            # viz poslední řádek „Brány“ v REPORT.md
cargo test --workspace --release --locked --offline  # totéž
cargo xtask layers
cargo xtask release-audit
cargo xtask trace           # FAIL, dokud něco v docs/TRACEABILITY.md chybí; --report jen ověří tabulku
sh scripts/bench.sh         # měření, asi 12 min
python3 -I scripts/package.py
cargo xtask fs-audit        # v ops/vfs/engine/ui-egui žádné cestové FS volání bez `// fs-audit: allow (…)`
bash scripts/verify-vendor.sh    # přepíše sledovaný scripts/__pycache__/*.pyc; vrátit přes git checkout
sh scripts/gui-smoke.sh target/release/filecraft   # Xvfb + Mesa, 8/8
python3 -I scripts/tui-smoke.py target/release/filecraft   # skutečný pseudoterminál, 27/27
```

Součty testů jsou součty řádků `test result` včetně dětských procesů (crash, mount, `nobody`).

## Architektura, kterou je dobré znát (z revize)

- SandboxFS (`crates/sandbox`, FC.08): `Store` → `Sandbox` (Write = jediný zapisovatel přes `flock`, Read bez zámku). Index `model.rs` drží jen rozdíly proti base (`Dir{from}`/`File{blob}`/`Base{from}`/`Gone`), předkové uzlu mají vždy uzel; `Model::apply` je jediná změna indexu (živě i replay). Diff/Validate/Commit v `review.rs`: identita položky base = cesta v base, `Model::natural` = co by místo ukazovalo bez uzlu; commit = plán ve 3 fázích v `commit.jsonl`, každý krok pozná, že už proběhl (obnova `Store::recover`); `Store::review` = REVIEW se zámkem. Journal `journal/00000001.jsonl`: řádek `<json> <crc32>`, `g` = 1, 2, 3… Po COMMITTED commit uvolní bloby/staging/index, `Store::remove` (`sandbox.remove`) smaže záznam COMMITTED/DISCARDED sandboxu; omezený owner ověřuje base identitou přes svůj scope (`owner_sees`). Testovací hooky `filecraft_sandbox::race::set` v bodech pádu. Body pádu `sandbox.staged`, `sandbox.blob`, `sandbox.journaled`, `sandbox.index_staged`, `sandbox.meta_staged`, `sandbox.commit_planned`, `sandbox.commit_step<i>` (feature `fault-injection`, `FILECRAFT_CRASH_AT`).

- `filecraft-platform`: `DirHandle` (operace relativní k handle, `publish`/`publish_new`, `remove_tree`, `rename` mezi handle), `Confinement` (omezení cestuje s handle: `openat2` beneath, bez symlinků, jen mounty ze startu), `DirChain`, trait `Scope` + `HostScope`.
- Operace (`ops`, `vfs`) dostávají `Scope` přes `CopyOptions.scope` nebo funkce `*_in` a **otevírají adresáře až když běží** (i ve workeru fronty). Omezená relace: `access::Scope` v enginu.
- Automatizace: `Context::automation(Arc<AccessPolicy>)` s `LaunchKind::Automation`; zápisy se řídí politikou, `direct` je `human_only` ve schématu.
- Frontend: `crates/frontend` — `Frontend` (stav + engine), `KEYMAP`/`Action`/`Input`; nová klávesa = řádek v `KEYMAP` + větev v `Frontend::act`, test parity ji pak sám prověří v GUI i headless. Ve srovnávacím snímku se vynechává `generation` (časování inotify).
- TUI: `crates/tui` — `Tui` (Deref na `Frontend`), `input_of` (crossterm událost → snímek vstupu; znak = klávesa + text), zbytek vstupu po `handle_input` patří otevřenému oknu (pole dialogu, scroll, Multi-Rename). Testy: `tests/screen.rs` (TestBackend), `tests/parity.rs` (stejné scénáře jako GUI). Nová funkce = sdílená akce/dialog ve `frontend`, kreslení v obou frontendech, scénář v `tests/harness/src/scenarios.rs` (projde headless, GUI i TUI).
- Katalog: `crates/engine/src/catalog.rs` — každý implementovaný příkaz má `.with(&[...])` parametry; nový příkaz bez schématu shodí test `list_commands_publishes_the_schema_of_every_implemented_command`.
- Testy závodů: body `filecraft_ops::fault("…")` + `filecraft_ops::race::set` (vlákno) / `set_global` (worker; jen v binárce s jedním testem). Pomůcky v testkitu: `fifo()`, `within()`, `unprivileged()`.

## Otevřené body

- **Terminál (D-48):** T1 jádro (`crates/terminal`) a T2 terminál v GUI i TUI hotové 2026-12-19 (`crates/frontend/src/terminal.rs` = stav a klávesy, `crates/tui/src/term.rs`, `crates/ui-egui/src/term.rs` = kreslení). Shell startuje přes `filecraft --pty-child`; testy používají `testkit::pty_helper` (testovací binárka nesmí spouštět sama sebe). **T3 příkazová řádka hotová** (`crates/frontend/src/cmdline.rs`): psaní jde do ní, hledání Ctrl+S; bez práva spouštět programy (omezená relace, sandbox, review, testy bez `with_launch` nebo `terminal_helper`) psaní dál hledá. **Zbývá T4:** dialog nastavení, zvonek (`terminal.bell`), výběr a kopírování textu, myš do programů, kurzor, velikost písma. Pak 13 funkcí (D-49) a testy.
- **Další krok:** vestavěný terminál a příkazová řádka (D-48, varianta B), plán `docs/PLAN-terminal.md`; schváleno. Pořadí (D-49): terminál T1–T4 → 13 požadavků s chybějící funkcí (skupina „chybějící funkce“: FC-SET-03, FC-UX-02, FC-UX-03 + FC-SET-02, FC-OPEN-02, FC-PNL-01, FC-PNL-03, FC-VIEW-01, FC-VIEW-03, FC-UX-06, FC-UX-07, FC-SBCR-09, FC-CMD-01) → chybějící testy.
- Nahodilé selhání `gui.rs::alt_f5_packs_alt_f9_unpacks_and_zip_writing_needs_the_warning` asi 3–5 % běhů, i před FC.11c: po kopii do ZIPu panel občas neukáže nový soubor. Nevyšetřeno, může to být chyba obnovení výpisu v archivu.
- **Rozhodnutí uživatele:** P2 je zavedené jen na hranici (uvnitř `Location::Local` = skutečná cesta). Úplné rozdělení typů `HostPath`/`VirtualPath` napříč enginem = samostatný krok, jen pokud ho uživatel chce.
- `async_listing`: jednou selhal v 75 bězích (krok 2), pak 160 běhů bez chyby; výstup se neuložil. Sledovat — při dalším pádu uložit výstup.
- Identita `(dev, ino)` se po smazání může recyklovat (jen náhrada cizího souboru uvnitř zapisovatelné oblasti, žádný únik).
- Journal a obnova po pádu zůstávají cestové (interní služba, jen neomezená relace).
- `target/` naroste na desítky GiB; pod 5 % volného disku sandbox testy hlásí `insufficient_space` (`cargo clean`).
- GUI tlačítko Cancel v pásu operací nepoužívá `cancelling` (dialog kolize zmizí až po převzetí workerem).
- Menu ukazuje zkratky z keymapy (Select all = `Ctrl+A` místo `+`) — drobná změna vzhledu, případně přidat do `KEYMAP` popisek.
- P7 `cargo xtask ci` (jeden příkaz pro všechny brány a generovaná tabulka do REPORT) zatím není; `fs-audit` už v xtask je.
- Z dřívějška: předvolby Multi-Rename, logy FC-SET-03, úklid skrytých pracovních souborů po pádu, Wayland a N4020 NOT RUN.
- Launchery `filecraft-cli` a `filecraft-mcp` jsou kostry (FC.09); jádro je na ně připravené (politika, schéma, hranice).
