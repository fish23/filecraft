# FileCraft — ROADMAP.md

Pořadí etap a stav. Normativní obsah je v `SPEC.md` (etapy §14, rozhodnutí §0.1); tento soubor jen sleduje postup. Etapa začíná až po výslovném souhlasu uživatele (D-12).

## v1.0 (Linux)

| Etapa | Obsah | Gate | Stav |
|---|---|---|---|
| FC.00 | Audit forků a knihoven, piny, rozhodnutí D-01–D-18, SPEC 0.3 (SandboxFS, launcher) | schválení SPEC | SPEC 0.3 schváleno 2026-12-10 (D-01–D-18) |
| FC.00b | Vyzobání `third_party/` + `dormant/`, `vendor/`, `DEPENDENCIES.md`, `ORIGIN.md`, LICENSE/NOTICE, skripty, prázdná kostra workspace | offline build v izolované síti, `verify-vendor.sh`, report velikostí, STOP | hotovo; vendor ořezán variantou (c), 105 MiB (REPORT.md) |
| FC.01 | Test harness, model, schémata příkazů, katalog s politikou, stavové automaty, `DecisionRequest`/`ProgressEvent`, natural sort, headless testovací frontend (FC-ARC-10) — **slučováno s FC.02** | headless, raw path & schema tests | hotovo; schéma parametrů v revizi krok 3 (D-32); zbývá traceability validátor |
| FC.02 | Platform capability rozhraní + Linux backend, fd policy, local VFS, listing/watch, `nav.*` přes engine | hostile root/path/TOCTOU tests | async listing + inotify hotové; zbývá `nav.mounts` |
| FC.03 | Fronta, F5 copy, F6 move/rename, F7 mkdir, F8 trash, Shift+F8 delete, kolize, journal/recovery | crash/fault tests, no data loss | první řez: F5 copy, F7 mkdir, kolize D-20 hotové; zbývá move/trash/delete, fronta, journal |
| FC.04 ✅ | **M1 – první použitelné GUI:** egui host (glow + CPU fallback, `--gui/--hw/--soft/--safe-mode`), dva panely, taby, klávesnice, Full/Brief, řazení, quick search, F3 interní text viewer, kolizní dialogy, progress/cancel | reálné UI interakce, renderer fallback | — |
| FC.04c ✅ | Zbytky FC.04 (D-26): řádek `..`, místní čas v panelech a koši, `inotify_add_watch` ve workeru | GUI + engine testy, fault injection | hotovo (REPORT.md) |
| FC.05 ✅ | Archive VFS (ZIP, streamovaný TAR/TAR.GZ), vnoření, pack/unpack, volitelný zápis do ZIPu (D-27) | hostile & memory budgets | hotovo (REPORT.md); F4 v archivu přesunuto do FC.07 |
| FC.06 ✅ | Multi-Rename, settings/bookmarks, session, obsahové API `file.read/write/stat/find` | cycle/recovery/atomic tests | hotovo (REPORT.md); zbývá: předvolby Multi-Rename, logy FC-SET-03, úklid pracovních souborů po pádu |
| FC.06a ✅ | **Access Policy (ADDON, D-31) — AP.A, AP.B, AP.D hotové; zápis relativní k handle hotový v revizi krok 2 (D-32):** AP.A parser `--root/--read-root/--write-root/--restrictive-root` + jediný neměnný Context + startup gate; AP.B virtuální kořen, handles, pending granty, oprávnění pro frontu a workery; AP.C pro lokální disk a archivy; AP.D indikátor `RESTRICTED SESSION` v GUI | AT-FC-AP-01A–04C, 05A, 06A/B, REG | hotovo (REPORT.md); AT-FC-AP-05B (sandbox) ve FC.08, 06C (CLI/MCP inspect) ve FC.09 |
| REV | **Revize kódu (D-32):** krok 1 rychlé opravy B1/P5, B2, B4, B5 + fmt; krok 2 I/O relativní k handle (P1, P4, P6; uzavírá release blocker FC.06a); krok 3 typová hranice a schéma parametrů (P2, P3); krok 4 neutrální frontend vrstva (P8) | RED/GREEN, hostile a race testy | hotovo — kroky 1–4 (REPORT.md); krok 4: crate `filecraft-frontend`, sdílené scénáře a test parity GUI ↔ headless |
| FC.06b | **TUI** `filecraft-tui` (D-28): dvoupanelový terminálový frontend nad stejným enginem a sdílenou vrstvou `filecraft-frontend` (keymapa, stavy dialogů, D-32 P8); parita se ověřuje stejnými scénáři jako GUI (`tests/harness/src/scenarios.rs`); `--tui`, automatické spuštění v terminálu bez grafické relace; od FC.07 každá funkce do GUI i TUI současně | TUI interakční testy (headless terminál), parita s GUI pro FC.01–FC.06 | **hotovo 2026-12-11** — `filecraft-tui`, parita TUI ↔ headless ↔ GUI (15 sdílených scénářů, každá vazba keymapy), `scripts/tui-smoke.py` v pseudoterminálu; mimo bránu zatím myš a editace čítače Multi-Rename (REPORT.md, D-33) |
| FC.07 | Smart Open, asociace, plný viewer (hex, velké soubory) | security/streaming tests | **hotovo 2026-12-11** — Smart Open (spouštění s potvrzením `open.confirm_execute`, asociace, opener, nic z archivů), prohlížeč po oknech s hexem, F4 editor a Open With v GUI i TUI; TUI myš (REPORT.md, D-34) |
| FC.08 ✅ | SandboxFS (§5a); Access Policy AP.C pro sandbox (AT-FC-AP-05B) | SB-T02–T07, SB-T09/T10 (Linux) | **hotovo 2026-12-11** — jádro `filecraft-sandbox`, kvóta a místo, sandboxová session v GUI/TUI/enginu (No Execution), pack/unpack/Multi-Rename/kolize/streamované zápisy, root + sandbox, diff/validate/commit/discard a obnova commitu, SB-T09 (hostile cesty, TOCTOU, hardlinky, archivy), SB-T10 (velké soubory, jiný FS, mount v base), úklid po commitu a `sandbox.remove`, base podle identity pro omezeného ownera (D-35, REPORT.md) |
| FC.09 ✅ | CLI, MCP, automation adaptéry včetně sandboxu, archivů a hromadného přejmenování; Access Policy AP.C pro CLI/MCP, inspect parity (AT-FC-AP-06C); návod „Agent v sandboxu“ (FC-DOC-01) | parity, protocol, permissions, SB-T01, SB-T08, doc test | **hotovo 2026-12-12** — `filecraft-cli`, `filecraft-mcp` (dual-era 2026-07-28 / 2025-11-25 / 2025-06-18), akceptace přes skutečného MCP klienta, `docs/AGENT_SANDBOX.md` s testem, který spouští jeho příkazy (REPORT.md) |
| FC.10 | Zbylé view modes, theme editor, thumbnails, Quick View, toolbar, Change Review (§5a); **zbytky kroku 2 se dokončí v FC.10:** dialog filtru v GUI/TUI, úprava pořadí a šířky sloupců z UI, persistence sloupců, výška řádku a velikost ikon, barvy podle typu | GUI regrese X11/Wayland, SB-CR-T01–T09 | **technicky hotovo 2026-12-12** — Change Review, view modes, thumbnaily, Quick View, témata s editorem, toolbar, kontextové menu; X11 a SB-CR PASS, **Wayland NOT RUN** (REPORT.md) |
| FC.11 | ECO benchmarky (N4020, GL i CPU renderer, sandbox), traceability, release readiness; Access Policy AP.E (end-to-end, hostile, ECO velkých seznamů grantů) | všechny gates | **provedeno 2026-12-12, neuzavřeno** — trace, měření, AP.E, balíček; `trace` FAIL (37 částečně, 2 chybí), N4020 BLOCKED; **řazení mimo vlákno UI hotové 2026-12-19** (REPORT „FC.11c“) |

**Podmínky vydání v1.0 (release blockers):**
- ~~Zápisy v automatizaci vynucené jádrem přes handle kořene místo odmítnutí `policy_denied`~~ — **v jádře hotovo** (revize krok 2, D-32: všechny zápisy přes handle, `openat2`, mounty ze startu, závodové a stres testy). Zapojeno do launcherů CLI/MCP (FC.09) i sandboxu (FC.08).
- ADDON Access Policy (D-31) celý: virtuální kořen, read/write roots, startup gate, indikátor.
- Zbývá po FC.11: brána `trace` (FC-SET-03 a 37 částečných), N4020, Wayland. ~~FC-PNL-02 předěl a maximalizace~~ — hotovo 2026-12-19 (D-47). ~~Řazení velkých adresářů mimo vlákno UI~~ — hotovo 2026-12-19.

**`v1.0.0-rc1`** (commit `2deb63e` ve `fc-00`, bez git tagu; 2026-12-12): zmrazený stav po FC.11, testy 640 / 0 / 18 (REPORT „v1.0.0-rc1“). Finální `v1.0.0` po splnění podmínek výše.

Milník **M1** = konec FC.04: denně použitelný dvoupanelový správce lokálního disku. Kopírování a mazání se do GUI dostanou až s otestovaným journalem a recovery (FC.03). Pořadí schváleno uživatelem 2026-12-10; etapy lze slučovat, kde to dává smysl.

## v1.1 — Git VFS (SPEC §17, D-21)

| Etapa | Obsah | Předpoklad |
|---|---|---|
| G.00 ✅ | Audit závislostí (gitoxide + rustls, `keyring`, `zeroize`) a izolace systémového gitu, napojení `ssh -F`, vypnutí implicitních helperů (D-22, D-36) | **hotovo 2026-12-12** (`docs/G00-audit.md`): rozhodnuto D-36 — systémový `git`, SSH i HTTPS (SSH první), žádná nová závislost |
| G.0R | Git disk jen pro čtení přes izolovaný systémový `git` a **SSH**: holý částečný klon do cache, výběr commitu / hash, strom commitu jako VFS, F3, F5 ven; testy s lokálním `git-upload-pack` za falešným `ssh` | G.00, §17.4 (D-37) — **krok 1 hotový 2026-12-12** (`crates/git`: runner, adresy, klon, refs, revize, strom, bloby); **krok 2 hotový 2026-12-12** (`Location::Git`, VFS, `git.*` příkazy, F3/F5, prefetch, kvóta); **krok 3 hotový 2026-12-15** (GUI/TUI: Ctrl+G, indikátor, Ctrl+R fetch, Alt+C výběr commitu s `git.log`, Alt+G mounty a cache) |
| G.0H | HTTPS transport: TLS gitu, `followRedirects=false`, vlastní CA mountu, helper brokeru; lokální HTTPS server s testovací CA nad `git http-backend` | **krok 1 hotový 2026-12-12 (D-38): anonymní HTTPS pro veřejná repa**; krok 2 (tokeny/hesla přes helper brokeru) až s G.01 |
| G.01 | Credential Broker, politiky Persistent / Session only, ochrana tajemství, izolace účtů a mountů (GIT-AUTH-01–05) | G.00 |
| G.02 | Transport security, automat připojení, MCP izolace, GUI/TUI/CLI zadávání (GIT-AUTH-06–09) | G.01, v1.0 MCP a SandboxFS |
| G.03 | Native SSH Identity Discovery (GIT-AUTH-11) | G.01 |

## Po v1.0 (pořadí rozhodne uživatel)

| Etapa | Obsah | Předpoklady už ve v1.0 |
|---|---|---|
| ~~TUI~~ | přesunuto do v1.0 jako FC.06b (D-28). Původně: `filecraft-tui`: plnohodnotný dvoupanelový terminálový frontend ve stylu Norton/Volkov Commanderu nad stejným enginem a katalogem příkazů. Výběr TUI knihoven až v této etapě, se schválením. | FC-ARC-10: frontend-neutrální engine, stav v enginu, strukturované dialogy/progress, headless testovací frontend. Žádné TUI závislosti do v1.0. |
| Windows | Zapojení `dormant/winit-platforms` (Windows), `filecraft-platform` backend, nativní CI a testy x86-64 + ARM64 | FC-ARC-07, capabilities, bezeztrátové cesty |
| macOS | Zapojení `dormant/winit-platforms` (macOS), backend, nativní CI Intel + Apple Silicon; posoudit dlouhodobé riziko OpenGL na macOS | dtto |
| Git zápis (v1.2+) | push, PR, nová větev přes SandboxFS → Change Review → autorizace člověkem | v1.1 Git VFS, SandboxFS |
| Fonty | Emoji, CJK, systémové fonty, případně craft-fonts | D-06 |
| Sandbox backlog | SB-B01 Automatic Checkpoints / Restore; SB-B02 Time Budget; SB-B03 Operation Budget; SB-B04 Sandbox Forking; SB-B05 Sandbox Comparison (Sandbox A vs. B, např. výsledky dvou agentů); SB-B06 Selective Commit a pokročilé slučování; SB-B07 Advanced Reporting. Návrhy bez schválení: obsahové diff nástroje, automatické slučování, vizualizace historie. | Persistent Journal (není checkpointový systém), Change Review model nezávislý na prezentaci |
| Mimo plán | OS-level izolace procesů, mountovatelný virtuální disk, více souběžných zapisovatelů sandboxu — ani post-v1.0 nejsou automaticky schválené | — |
| Ostatní TODO | **Video (D-42 d):** F3 na videu v GUI s fullscreenem, seek šipkami nebo `,`/`.` −5/+5 s, se Shiftem −30/+30 s; video preview. Kolize: „Přeskočit shodné podle obsahu“ (hash, D-20); drag-and-drop ven do jiných oken; ZIP metody bzip2/lzma/zstd; wgpu jen při doložené potřebě; `tree.children` asynchronně (dnes běží synchronně ve vlákně enginu, pomalý FS může zdržet UI) a Tree v restriktivní/sandbox/review relaci | — |

## Návrh: příkazová řádka a vnitřní terminál (2026-12-19, čeká na rozhodnutí uživatele)

Zadání uživatele: chybí příkazová řádka jako v TC/MC/NC, psaní dnes spouští hledání (to schovat pod tlačítko a zkratku); Ctrl+O nestačí a nefunguje, když FileCraft běží v mc. Jen návrh, nic neimplementováno.

- **Zjištěno:** mc se subshellem zachytí Ctrl+O sám a přepne na své panely, FileCraft klávesu nedostane (ověřeno s mc 4.8.30 v tmux; v `mc -u` a v bashi funguje). Nutná druhá klávesa, návrh Alt+T.
- **Krok 1, příkazová řádka** pod panely v GUI i TUI: psaní jde do ní, Enter spustí přes `$SHELL` v adresáři aktivního panelu, `cd` mění panel, historie, vložení jména pod kurzorem. Prázdná řádka = klávesy panelu jako dnes. Hledání: tlačítko a Ctrl+S.
- **Krok 2, terminál:** A) jako MC, jen přepnutí celé obrazovky na jeden trvalý shell; B) vestavěný panel dole i přes celé okno, GUI i TUI (doporučeno); C) jen nová klávesa, GUI dál externí terminál.
- **Závislosti pro B (a pro A v GUI):** `vt100` 0.18.1 (MIT) + `vte` 0.15; PTY umí už používaný `rustix` (feature `pty`). `alacritty_terminal` 0.26 (Apache-2.0) je úplnější, ale přináší víc závislostí. Schválení podle D-08.
- **Omezení:** v omezené a sandboxové relaci musí zůstat vypnuté, shell by obešel Access Policy i sandbox.
