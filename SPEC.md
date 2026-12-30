# FileCraft — SPEC.md

**Verze produktu:** 1.0 | **Revize specifikace:** 0.3 (2026-12-10) | **Stav:** schváleno uživatelem 2026-12-10, žádný aplikační kód

## 0. Normativní pravidla a stav

**Precedence:** Rozhodnutí v §0.1 (diskuze 2026-12-10) přebíjí `ZADANI.md`, dodatek „Povinná izolace závislostí“ a revizi 0.1 této specifikace. Kde se starší text odkazuje na Craft knihovny jako závislost, platí §0.1 a §1.2.

Tento dokument sjednocuje původní zadání a dodatek GUI/UX/File Associations/QA, dodatek o izolaci závislostí, požadavek multiplatformní architektury, požadavek budoucího TUI a zadání SandboxFS s doplňkem Change Review. Všechny položky FC-* jsou požadavky v1.0, není-li uvedeno jinak. Detailní technické mechanismy a číselné rozpočty označené **NÁVRH** jsou předmětem schválení FC.00, nikoli schválená implementace. Každý řádek požadavku má unikátní ID; odpovídající akceptační sada má ID `AT-` + ID požadavku (např. `AT-FC-FS-01`). Více scénářů v řádku znamená více podtestů; jeden triviální test nestačí. Katalog příkazů má navíc samostatné `AT-CMD-<command-id>` pro každý jednotlivý příkaz. Žádný stav PASS není v tomto návrhu deklarován.

### 0.1 Rozhodnutí FC.00 (schváleno uživatelem 2026-12-10)

| ID | Rozhodnutí |
|---|---|
| D-01 | **Žádná závislost na craft-libs ani craft-fonts** (ani git, ani path, ani vendor snapshot celého repozitáře). Z craft-libs se do stromu FileCraftu převezmou („vyzobou“) jen konkrétní potřebné kusy kódu s evidencí původu (§1.4). Šetřit místem. |
| D-02 | **egui a winit nejsou závislosti** v podobě celých knihoven. Potřebný kód se vyzobe z forků **`github.com/storytold`** (nikoli `zbyso23`, viz audit §1.5) na pinovaných SHA do `third_party/` ve stromu FileCraftu. |
| D-03 | Z winitu se berou backendy **Linux (X11 + Wayland), Windows a macOS**. Windows a macOS backendy jsou v repozitáři jako **neaktivní crate mimo Cargo workspace** (nejsou v buildu, lockfile ani vendoru), dokud se nezapojí. Web, Android, iOS, Orbital se neberou. |
| D-04 | **wgpu vyřazeno úplně** (ani egui-wgpu v repozitáři). Renderer je jen **glow** (OpenGL). Video preview je možné nad glow texturami; wgpu se případně vyzobe později ze zapsaného SHA. |
| D-05 | **eframe se nebere**; nahradí ho vlastní malý desktop host (winit + glow). |
| D-06 | **Fonty:** v1 nepoužívá craft-fonts ani fontový build input. Jen latinský výchozí font z `epaint_default_fonts` (pokrývá češtinu); emoji/CJK/systémové fonty jsou TODO. |
| D-07 | **TAR.GZ:** vlastní streamovací TAR reader postavený na parseru hlaviček převzatém z `craft-tar` (upraveném z `&[u8]` na `Read`), dekomprese přes `flate2`. Archiv se nikdy nenačítá celý do RAM ani nerozbaluje celý na disk; přístup k položce = bounded sekvenční průchod (FC-VFS-02/03). |
| D-08 | **Malé závislosti z crates.io jsou povoleny** (např. `zip`, `flate2`, `serde`, `serde_json`, systémové binding crates winitu/glow). Každá nová přímá závislost se eviduje v `DEPENDENCIES.md`; počet a velikost se minimalizují. |
| D-09 | **Licence FileCraftu: MIT OR Apache-2.0.** Převzatý kód (MIT OR Apache-2.0) zachová copyright a atribuce. MPL-2.0 závislosti jen jako samostatné nemodifikované crates s uvedením v NOTICE, nikdy kopírované do kódu FileCraftu. GPL/LGPL jen tam, kde lze zvolit permisivní alternativu (např. `self_cell`, `r-efi`). |
| D-10 | **Multiplatformní architektura je povinná od FC.01**, primární platforma Linux. Windows a macOS buildy, testy a releasy jsou **TODO** (po v1.0 nebo dle samostatného rozhodnutí). |
| D-11 | Snapshoty ve `vendor/` jsou ořezané: jen to, co je v resolvovaném grafu; bez testovacích korpusů, nepoužitých fontů a cizích platforem; licence a atribuce zůstávají (podnět Gemini). |
| D-13 | **Renderer:** glow (OpenGL) je hlavní, **povinný záložní CPU renderer** (FC-UX-06): `softbuffer` z crates.io + rasterizér vyzobaný z `egui_software_backend` / jeho portu na egui 0.37 (MIT OR Apache-2.0) nebo vlastní. GL knihovny jen dynamicky načítané. `softwin` (AGPL) vyloučen. Důvod: safe mode / `nomodeset` / rozbitý GL ovladač nesmí znemožnit start. |
| D-14 | *(změněno D-28: TUI ve v1.0 za FC.06)* **Budoucí TUI frontend** (`filecraft-tui`, dvoupanelový terminálový frontend ve stylu Norton/Volkov Commanderu) je post-v1.0 etapa. Teď se neimplementuje a nepřidávají se žádné TUI závislosti; architektonické invarianty FC-ARC-10 platí od FC.01. |
| D-15 | **Ořez `vendor/` varianta (c):** balíky nepoužívané na Linuxu jako stuby (zůstává `Cargo.toml` a licence), ostatním odebrány `tests/`, `benches/`, `examples/`; checksumy přepsané, `Cargo.lock` beze změny. Při zapojení Windows/macOS se stuby nahradí plnými balíky přes `update-vendor.sh`. |
| D-16 | **SandboxFS + Change Review jsou v rozsahu v1.0** (§5a); backlog SB-B01–SB-B07 post-v1.0 (ROADMAP). Implementace až po schválení SPEC 0.3 a nad otestovaným VFS a operation enginem. |
| D-17 | **Launcher = tři binárky.** `filecraft`: `--gui` (výchozí; HW renderer s automatickým SOFT fallbackem), `--hw` (explicitně GL), `--soft` (skutečný CPU renderer), `--safe-mode` (CPU renderer s bezpečnou výchozí konfigurací), `--tui` (terminálové rozhraní; do realizace TUI etapy jasná chyba „není v této verzi“, exit 2). `filecraft-cli` (`--cli`): neinteraktivní příkazové rozhraní. `filecraft-mcp` (`--mcp`): MCP stdio server. Přepínače se vzájemně vylučují; explicitní režim má přednost před konfigurací i autodetekcí. |
| D-18 | **SandboxFS – schválené návrhy (O-SB-02–07):** architektura multiplatformní hned, akceptace a nativní testy sandboxu ve v1.0 jen Linux (Windows/macOS se zapojením platforem); konflikt base = identita + metadata vždy, SHA-256 obsahu u položek prošlých copy-up, plné hashování volitelně při Validate; rename/move adresáře v sandboxu jen metadatově; výchozí kvóta 2 GiB, rezerva disku max(1 GiB, 5 %), úložiště `$XDG_STATE_HOME/filecraft/sandboxes/`; smazání se při commitu provede do koše; commit/discard z CLI jen s interaktivním TTY potvrzením (opsání ID), bez TTY odmítnout. Ostatní NÁVRHY §5a přijaty jako výchozí kontrakt FC.08. |
| D-19 | **Obsahové API, archivy a hromadné přejmenování v MCP (2026-12-10):** do katalogu `file.read`, `file.write` (+ `write_begin/chunk/commit/abort`), `file.stat`, `file.find` pro GUI/CLI/MCP, v sandboxu i v běžném MCP s write rootem (FC-FILE-01–04); MCP výslovně prochází a čte ZIP/TAR/TAR.GZ včetně vnořených jako MC/Total Commander (FC-MCP-03); hromadné přejmenování přes MCP (FC-MCP-04); identita agenta a odkaz na review v sandboxu (FC-SB-11/12); návod pro nasazení agenta (FC-DOC-01). |
| D-20 | **Kolize při kopírování/přesunu jako v Total Commanderu** (FC-FS-02): podmíněná pravidla starší/novější/jiná velikost/menší/větší/shodné, tolerance času 2 s (nastavitelná, kvůli FAT a síťovým FS); porovnání podle obsahu (hash) je TODO po v1.0. |
| D-21 | **v1.1 Git VFS — Secure Credential Access** (GIT-AUTH-01–11, §17) zapsán jako rozsah v1.1; v1.0 beze změny. Před implementací: specifikace Git VFS a audit závislostí ke schválení. |
| D-22 | **Git v1.1:** jen čtení (výběr commitu / hash), zápis push/PR/větev v další fázi; gitoxide + systémový OpenSSH s generovanou bezpečnou konfigurací, bez `russh`; rustls; credential helpery jen výslovně vybrané (§17.2). |
| D-23 | **Přímý zápis (FC-FS-09)** a **popředí/pozadí/fronta s pozastavením (FC-FS-10)** schváleny 2026-12-10; automat operace rozšířen o `Paused` (Running ↔ Paused, Paused → Cancelling). |
| D-24 | **Vzhled z craft-libs jako data** (schváleno 2026-12-10, mockup uživatele): barevná témata ve formátu Craft tokenů (14 témat, každé `light` a/nebo `dark`), ikony Lucide (ISC) a font Inter (OFL) převzaté byte po bytu do `third_party/craft-assets` (`scripts/harvest/assets.py`, pin craft-libs `cf9e16e0f`). Žádný kód craft-libs, žádná nová závislost: SVG čtečka, triangulace, rozlišení tokenů a kontrastní průchod jsou vlastní kód v `filecraft-ui-egui`. Vlastní téma `filecraft` (tmavé z mockupu, světlé dopočítané) je výchozí. Tmavý i světlý režim jsou rovnocenné; výchozí sleduje systém. Mění D-06: proporcionální písmo je Inter místo Ubuntu-Light (Hack zůstává pro neproporcionální). |
| D-25 | **FC.05 — dočasný spool vnořených položek schválen** (2026-12-10): FC-VFS-02 smí pro TAR.GZ a vnořené archivy použít omezený dočasný soubor v `$XDG_CACHE_HOME/filecraft` s kvótou (FC-VFS-03). **Neschváleno, zůstává NÁVRH:** archivy jen pro čtení (FC-VFS-04) a odmítnutí F4 v archivu (FC-VWR-02) — rozhodnout před implementací FC.05. |
| D-26 | **Zbytky FC.04** (zadáno uživatelem 2026-12-10): řádek `..` v panelu (FC-PNL-06), data v panelech a `DeletionDate` koše v místním čase (FC-PNL-07), `inotify_add_watch` mimo vlákno enginu (FC-PNL-05). Bez nové závislosti. |
| D-27 | **FC.05 — rozhodnutí uživatele (2026-12-10):** TAR a TAR.GZ jen pro čtení; **ZIP volitelně zapisovatelný** (volba „zápis do ZIP“ s upozorněním, výchozí vypnuto; do FC.06 přepínač v menu Tools, od FC.06 v nastavení); **vnořené archivy vždy jen pro čtení**. Zápis do ZIPu = přepsání celého archivu: staging vedle archivu, fsync, kontrola, že se originál mezitím nezměnil, atomické nahrazení — bez dalšího journalu. Operace se ZIPem jen v popředí. F4 v archivu minimálně (rozbalit položku do soukromého dočasného adresáře, zápis zpět jen u zapisovatelného ZIPu po potvrzení). Automatizace/MCP má u ZIPu stejná práva jako člověk (v mezích rootů FC-SEC-01). Limity FC-VFS-03: hloubka vnoření výchozí **5**, nastavitelná 1–10; ostatní podle návrhu (1M položek, metadata 128 MiB, položka 1 GiB, 4 GiB na automatický průchod, spool 1 GiB, poměr 1000:1 jako doplňkový signál). |
| D-28 | **TUI ve v1.0, hned za FC.06** (rozhodnuto uživatelem 2026-12-10, mění D-14): etapa FC.06b `filecraft-tui` (dvoupanelový terminálový frontend ve stylu Norton/Midnight Commanderu nad stejným enginem a katalogem). Od FC.07 se **každá funkce dodává do GUI i TUI současně** a testuje v obou. TUI knihovna `ratatui` + `crossterm` **schválena uživatelem 2026-12-10**; na začátku FC.06b jen audit verzí, licencí a velikosti, vendor a zápis do DEPENDENCIES.md (D-08). `--tui` vynutí TUI, `--gui` GUI. Schváleno uživatelem 2026-12-10: bez parametru TUI, když stdin i stdout jsou terminál a chybí grafická relace (`DISPLAY` i `WAYLAND_DISPLAY`); v nastavení volba „v terminálu vždy TUI“. |
| D-29 | **Editor (F4) — rozhodnutí 2026-12-10 (uživatel delegoval):** vlastní editor se nepíše. F4 ve FC.07 spouští externí editor podle FC-VWR-02: nastavitelný příkaz (argv bez shellu); výchozí v TUI `$VISUAL`, pak `$EDITOR`, pak `nano`/`vi`; v GUI výchozí aplikace XDG pro `text/plain`, jinak totéž v terminálu. Důvod: hotové editory (nano, micro, vim, gedit, Kate, VS Code…) jsou lepší, než co by vzniklo v rozumném čase, a uživatel si nechá svůj. Samostatný projekt „TUI+GUI editor“ se nezakládá; přehodnotit až po v1.0, pokud by externí editory nestačily (např. editace v archivu bez rozbalení). |
| D-30 | **FC.06 — vstupy uživatele 2026-12-10:** (a) Ctrl+M Multi-Rename má mít UI podobné Total Commanderu; předloha od uživatele `docs/mockups/tc-multi-rename.png` (maska jména `[N]`, `[N#-#]`, `[C]`, `[YMD]`, `[hms]`; maska přípony `[E]`, `[E#-#]`, `[C]`; Hledat/Nahradit s volbou RegEx; velká/malá písmena; počítadlo start/krok/číslice; předvolby; tabulka se živým náhledem; Start, Undo, Seznam výsledků, Zavřít). Pluginy `[=?]` mimo rozsah. Závislost `regex` **schválena uživatelem 2026-12-10** jen pro volbu RegEx, která je **ve výchozím stavu vypnutá**; výchozí je prosté hledat/nahradit. Cíl: blízko Total Commanderu, ne vývojářský nástroj. (b) Umístění XDG dle NÁVRHU §9 schváleno: nastavení `$XDG_CONFIG_HOME/filecraft`, relace, journal a logy `$XDG_STATE_HOME/filecraft` (logy 3 × 16 MiB, jen lokálně), cache `$XDG_CACHE_HOME/filecraft`. (c) Automatické TUI dle D-28 schváleno. |
| D-31 | **ADDON Access Policy přijat do plánu (2026-12-10)** — `docs/addons/ACCESS_POLICY_ADDON.md` (FC-AP-01–06, AT-FC-AP-*). Po rozhodnutí otevřených bodů nahradí FC-SEC-01 a příklady CLI/MCP; FC-SEC-02–05 platí dál. Stav: **všechny body rozhodnuty; FC.06a AP.A, AP.B, AP.D implementovány a zápis relativní k handle hotový (revize krok 2, D-32; REPORT.md)** (`docs/addons/ACCESS_POLICY_OPEN_DECISIONS.md`; výtky v REPORT.md). Rozhodnuto: bod 1 (skutečné cesty uvnitř, překlad na hranici, typy `HostPath`/`VirtualPath`, strukturované chyby, test s kanárkem), bod 2 (F8 jen s košem uvnitř write rootu, jinak hláška, nikdy tiché trvalé smazání), bod 4 (symlinky v omezené relaci nenásledovat), body 3, 5, 6 (poziční adresáře panelů uvnitř rootu), 7, 8, 10, 11 podle návrhu, bod 9: ADDON zapracovat do dosavadního kódu, kde to dává smysl, a průběžně do dalších etap; FC.06a před TUI. Navržené zařazení v ROADMAP: FC.06a (AP.A, AP.B, AP.C pro lokální disk a archivy, AP.D v GUI) před TUI; AP.C pro SandboxFS ve FC.08, pro CLI/MCP ve FC.09; AP.E ve FC.11. Kontrola stavu: samostatné CLI a MCP launchery zatím neexistují (kostry), staré `--automation-*` přepínače tedy nejsou implementované a migrace není potřeba. |
| D-32 | **Revize kódu 2026-12-10 — schváleno uživatelem (všechny body podle doporučení):** P1 jediná I/O vrstva relativní k handle (`Dir` + jméno) pro **neomezený i omezený režim** (jedna cesta kódu), vlastní publikace (stage → fsync → kontrola → `linkat`/`renameat`), fc-atomic jen pro nastavení a relaci, fronta vyhodnocuje cíle až ve workeru, `disallowed_methods` proti cestovým voláním; P2 typy `HostPath`/`VirtualPath` a strukturované chyby; P3 typované schéma parametrů v katalogu, **neznámý parametr = `invalid_params`**, `direct` jen pro člověka; P4 jediný validátor (zrušit `platform::Root`, `Context::automation`, `Vfs::rooted`); P5 jediné neblokující otevírání obsahu (FIFO/socket/zařízení odmítnuty hned); P6 deterministické závody přes háčky `fault()`, mounty skutečně přes `unshare -rm`, testy jako `nobody` automaticky, časové limity, RED v samostatném commitu; P7 `cargo xtask ci`; P8 neutrální frontend vrstva (keymap, stavy dialogů) před FC.06b. **Mounty v omezené relaci:** povolit jen mounty existující při startu (identita připnutá z `/proc/self/mountinfo`), nové nebo vyměněné odmítnout. Pořadí: krok 1 rychlé opravy → krok 2 P1+P4+P6 (uzavírá FC.06a) → krok 3 P2+P3 → krok 4 P8, pak FC.06b. Vývoj pokračuje ve větvi `fc-00` (větev `draft` sloučena). **Stav: kroky 1–4 hotové** (REPORT.md); P8 = crate `filecraft-frontend` (GUI-free, v `cargo xtask layers`), egui `App` jen kreslí a překládá vstup; P7 `cargo xtask ci` zatím ne. |
| D-33 | **FC.06b — klávesy a launcher (2026-12-11), uživatel bez námitek („nebudu ti do toho kecat“):** (a) sdílená keymapa GUI i TUI: **F1** nápověda kláves, **Ctrl+L** „Go to“ (cesta, Up/Down historie panelu), **Ctrl+P / Ctrl+B / Ctrl+K** pozastavit/obnovit, pozadí/popředí a zrušit aktuální (nejstarší nedokončenou) operaci, funguje i v dialogu kolize; (b) **F9** v TUI otevře menu se všemi položkami sdílené tabulky `MENU` (GUI má menu lištu ze stejné tabulky); (c) launcher: `--gui` a `--tui` se vylučují, volby rendereru (`--hw`, `--soft`, `--safe-mode`, `--exit-after-frames`) s `--tui` → exit 2; bez přepínače TUI, když stdin i stdout jsou terminál a není `DISPLAY`/`WAYLAND_DISPLAY`, s nastavením `terminal.always_tui` v terminálu vždy; (d) v TUI: znak je klávesa i text (jako egui), F2 přepíná volbu dialogu, Multi-Rename Tab/Enter Start!/Ctrl+Z Undo/F2 RegEx/F4 Aa/F5 velikost písmen; dlouhé cesty v titulku panelu zkrácené zleva. |
| D-34 | **FC.07 — rozhodnutí uživatele 2026-12-11:** (a) spuštění spustitelného souboru (ELF, skript se shebangem, AppImage s právem `x`) Enterem/Smart Open se řídí nastavením **`open.confirm_execute`** (boolean, výchozí `true`): když je zapnuté, GUI i TUI se před spuštěním zeptá, jinak spustí rovnou; chování je stejné v GUI i TUI (TUI spouští v terminálu na popředí a pak se vrátí, GUI na pozadí). (b) F3 na binárním souboru: **hex výpis automaticky**, přepínatelný text/hex, velké soubory po oknech (FC-VWR-01, NÁVRH hex potvrzen). (c) F4 v archivu: **odmítnout** s hláškou a nabídnout rozbalení kopie do druhého panelu, žádný zápis zpět (FC-VWR-02, NÁVRH potvrzen). (d) Na začátku FC.07 v TUI myš, scroll náhledu a editace čítače v Multi-Rename. |
| D-35 | **FC.08 krok 4/5 — rozhodnutí uživatele 2026-12-11:** (1) commit běží v enginu synchronně s vlastním `commit.jsonl`; průběh ve frontě a dialog s Change Review ve FC.10 — **schváleno**; (2) renamy commitu přes soukromý adresář `.filecraft-commit-<id8>` v kořeni base, omezená relace proto potřebuje zápis do kořene base — **schváleno**; (3) do koše jdou **jen smazané položky**, MODIFIED nahrazuje původní soubor atomicky bez koše; (4) uživatel nechal řešení na Claude: **commit sám uvolní overlay** (bloby, staging, index; záznam `sandbox.json` + journal + `commit.jsonl` zůstává, kvóta pak počítá jen jej) a nový owner příkaz **`sandbox.remove {id, confirm}`** smaže záznam sandboxu ve stavu COMMITTED/DISCARDED (jediná hrana ven z těchto stavů, §5a.3), nikdy base; (5) base sandboxu se pro omezeného ownera neověřuje textem cesty, ale **identitou adresáře otevřeného přes scope relace** (pod připnutým rootem, bez symlinků) — opraveno v kroku 5 jako součást SB-T09 (cesta base přes symlink mimo root), ne odloženo. |
| D-36 | **Git v1.1 — systémový `git` místo gitoxide (rozhodnutí uživatele 2026-12-12, mění D-22, WIP):** engine = systémový `git` (≥ 2.32) spouštěný FileCraftem bez shellu, s vyčištěným prostředím a konfigurací jen z příkazové řádky (§17.2); transporty **SSH i HTTPS**, implementuje se **nejdřív SSH**, HTTPS jako samostatný krok hned za ním; SSH přes systémový OpenSSH s generovanou konfigurací (`core.sshCommand="ssh -F <gen> …"`, `ssh.variant=ssh`), HTTPS přes TLS gitu (libcurl v systému), vlastní CA jen explicitně u mountu. **Žádná nová závislost z crates.io** (gitoxide, rustls, `ureq`, `keyring`/zbus odpadají; `zeroize` a `rustix` už v grafu). Persistent tajemství: SSH agent nebo uživatelem výslovně vybraný credential helper; vlastní keyring jen samostatným rozhodnutím. Podklady: `docs/G00-audit.md`. |
| D-37 | **Git mount v1.1 (O-GIT-01) — rozhodnutí uživatele 2026-12-12:** specifikace §17.4 podle návrhu G.0R; výchozí volby schváleny: přihlášení v G.0R jen SSH agent (passphrase, helpery a broker G.01), fetch při připojení + na příkaz (Ctrl+R), cache po odpojení zůstává s kvótou a ručním smazáním. Kroky G.0R: (1) crate `filecraft-git` (runner, adresy, klon, refs, strom, obsah), (2) Git mount ve VFS/enginu + kvóta cache, (3) výběr commitu v GUI/TUI, F3, F5. |
| D-38 | **G.0H krok 1 — anonymní HTTPS (rozhodnutí uživatele 2026-12-12: „free/open“ repa):** Git mount i přes `https://host[:port]/path` bez přihlašovacích údajů (uživatel/heslo/token v adrese = `invalid_params`, `http://` = `unsupported`); TLS gitu s ověřením (`http.sslVerify=true`), důvěra = systémové CA, nebo **jen** CA soubor, který vlastník u mountu výslovně uvede (`git.mount {ca_file}`, absolutní cesta); `http.followRedirects=false` (přesměrování = `redirect_refused`, cíl se nekontaktuje), `http.proxy=` a prostředí bez proxy, `protocol.https.allow` jen pro HTTPS mount (SSH mount HTTPS nesmí a naopak), žádné výzvy (401/403 = `authentication_required` hned). Nové kódy `certificate_invalid`, `redirect_refused`. Tokeny/hesla až s brokerem (G.01). Git ve GUI i TUI = G.0R krok 3 (D-28). |
| D-39 | **Klávesy, bookmarky v2 a launcher (rozhodnutí uživatele 2026-12-15, před G.0R krokem 3):** (0) launcher: `terminal.always_tui` je **výchozí zapnuté** — spuštění v terminálu (stdin i stdout TTY) otevře TUI i v grafické relaci, `--gui` vyhrává; start bez terminálu (správce souborů, menu) otevře GUI; `.desktop` má `Exec=filecraft --gui %f`; GUI bez `DISPLAY`/`WAYLAND_DISPLAY` skončí kódem 1 (2 zůstává pro chybnou konfiguraci) s nápovědou `--tui`. (1) **Alt+I** druhý panel na stejné místo jako aktivní, **Alt+O** adresář pod kurzorem v druhém panelu (MC), Ctrl+U prohodit panely zůstává. (2) Bookmarky v2: druh `path` nebo `git {url, ca_file?, rev?}` (veřejná repa podle D-38), vlastní název; **Ctrl+B** přidat, **Ctrl+D** seznam podle názvu, **D** i **F3** detail pod kurzorem, hledání v seznamu po `/`; „operace do pozadí“ se přesouvá na **Ctrl+Shift+B** a dostane i tlačítko v pásu operace. (3) **Ctrl+O**: TUI pustí `$SHELL` v adresáři aktivního panelu, `exit` = návrat; GUI otevře externí terminál; zakázáno v sandboxu, Change Review, omezené relaci, na Git mountu a v archivu. |
| D-40 | **Výchozí vzhled = DOS Norton Commander (požadavek uživatele 2026-12-15, GUI i TUI):** výchozí motiv `classic-commander` („Norton Commander“), stejný pro světlý i tmavý režim: panely `#0000AA`, jména `#55FFFF`, adresáře `#FFFFFF`, kurzor černě na `#00AAAA`, označené `#FFFF55`, žádné zvýraznění pod myší. Motiv „FileCraft“ (v TUI barvy terminálu) zůstává k výběru v seznamu motivů. |
| D-41 | **Skryté soubory a adresáře viditelné ve výchozím stavu (požadavek uživatele 2026-12-15, GUI i TUI):** nastavení `view.show_hidden` (výchozí `true`) určuje, s čím začínají panely při startu a nové taby; Ctrl+H / menu „Show hidden files“ přepne aktivní tab a volbu uloží do `view.show_hidden` (platí pro nové taby a další start, druhý panel se hned nemění). Uložená relace drží přepínač každého tabu; relace bez něj dostane hodnotu nastavení. |
| D-42 | **Viewer a editor, G.0R krok 3a2 (uživatel 2026-12-15, GUI i TUI):** (a) F3 text: pevné okno velké jako okno FileCraftu, posun X/Y (šipky vlevo/vpravo po 8 sloupcích), **F2 zalamování** (výchozí vypnuto), **F4 hex** uvnitř vieweru (binární soubory se otevřou v hexu); mimo viewer F4 = editor. (b) F4 v terminálu: nastavení `editor`, pak `$VISUAL`/`$EDITOR`, pak první nainstalovaný z **vim → nano → emacs → vi**; žádný = chyba; v GUI systémová aplikace pro soubor (opener). (c) F3 na obrázku v GUI: větší než okno = přizpůsobit oknu, menší = 100 %; PNG, JPEG (i progresivní), GIF (**animovaný se přehrává**), WebP; dekodéry **`image-webp` a `zune-jpeg`** (crates.io, schváleno 2026-12-15). (d) Video viewer (fullscreen, šipky nebo `,`/`.` −5/+5 s, se Shiftem −30/+30 s) a video preview = **TODO** (ROADMAP). |
| D-43 | **Rychlé opravy (uživatel 2026-12-15, GUI i TUI):** (a) v prázdném adresáři stojí kurzor na „..“; (b) dokončené operace (completed, failed, cancelled, partial, recovery_required) zmizí z pruhu operací, jejich výsledek jde do stavového řádku (engine je dál vrací v `operation.list`); (c) **+ / -** = výběr / zrušení výběru podle masky (`*`, `abc.*`, víc masek oddělených `;` nebo mezerou, prázdná = `*`), ve výchozím stavu jen soubory, F2 i adresáře; „..“ nikdy; Ctrl+A dál vybere vše; engine `selection.mask {target?, mask, select, dirs?}` → `matched`. |
| D-44 | **F7 a virtuální disky (uživatel 2026-12-15, GUI i TUI):** (a) po F7 stojí kurzor na novém adresáři (kurzor, ne výběr). (b) **Disky C: až Z:** = bookmark s písmenem (`drive`, velké písmeno C–Z, jedno písmeno patří nejvýš jednomu bookmarku; přiřazení písmene, které má jiný, ho tomu přesune; `null` písmeno zruší); `bookmark.add`/`bookmark.edit` přijímají `drive`, `bookmark.list` ho vrací. **Alt+F1** = výběr disku pro levý panel, **Alt+F2** pro pravý (řádky podle písmene; písmeno nebo Enter otevře, Esc zavře; bez disků se dialog neotevře a stavový řádek řekne, jak je vytvořit). V seznamu bookmarků (Ctrl+D) **F2** a písmeno přiřadí disk řádku pod kurzorem, Delete ho zruší, Esc nechá být. |
| D-45 | **G.0R krok 3b/3c (uživatel 2026-12-15: „dokonči“, klávesy vybrat sám):** (b) **Alt+C** na Git panelu = výběr commitu: větve a tagy podle jména, pak commity z `git.log`; psaním se zužuje (jméno, zpráva, autor bez ohledu na velikost písmen, hash podle prefixu), Enter = `git.open`. `git.log {mount, query?, limit?=200 (1–1000)}` → `{commits: [{commit, time, author, subject, refs}], more}`; jen z lokální cache (žádné spojení), nejvýš 10 000 nejnovějších commitů větví a tagů, dotaz je jen text k porovnání (nikdy syntaxe gitu); scope `read`. (c) **Alt+G** = Git mounty a cache: řádky cache (připojeno/v cache, adresa, velikost) a kvóta; Enter otevře (připojený: `git.open` na výchozí větev; jen v cache: `git.mount`), **P** stáhne soubory adresáře, který ukazuje aktivní panel (`git.prefetch`), **U** odpojí (`busy`, dokud ho panel ukazuje), **Del** dvakrát smaže cache (`git.cache_remove`). |
| D-46 | **Git bookmark s commitem a adresářem; posun pohledu (uživatel 2026-12-15):** (a) bookmark z Git panelu (Ctrl+B, `bookmark.add` s Git lokací) se uloží jako `git {url, rev: <celý hash commitu>, path: "/adresář", ca_file?}` (cesta k CA z připojení), ne jako id mountu, takže přežije restart. (b) Otevření Git bookmarku bez připojeného mountu použije **lokální cache bez spojení** (`git.mount {fetch: false}`); fetch jen když cache není nebo commit v ní chybí; novinky ze serveru Ctrl+R. Neexistující adresář = kořen commitu. (c) Bookmark s `ca_file`, jehož adresa není připojená: GUI/TUI se zeptá dialogem Mount Git předvyplněným adresou a CA (Enter připojí a otevře commit a adresář bookmarku, Esc nic); `bookmark.open` přijímá `ca_file` (přepíše uložený). Disky (Alt+F1/F2) se chovají stejně. (d) Když dorazí výpis s kurzorem (návrat z podadresáře), pohled se posune na kurzor hned, ne až po další klávese. |
| D-47 | **Předěl panelů a nápověda kláves (uživatel 2026-12-19, GUI i TUI):** (a) **Alt+Shift+Left/Right** (jako MC) a tažení myší posouvá předěl, **Alt+E** nebo dvojklik = 50:50, poměr se ukládá do `panels.split` (tisíciny, 50–950) a přežije restart; panel nejméně 20 sloupců / 240 px. (b) **Alt+Z** aktivní panel přes celé okno a zpět na původní poměr (neukládá se); Tab ukáže druhý; Quick View a Change Review potřebují oba. (c) **F1** má sekce, první je „Panels“ (Ctrl+U prohodit, Alt+I stejný adresář vedle), posouvá se a psaním hledá. (d) Vnitřní terminál a příkazová řádka: D-48. |
| D-48 | **Příkazová řádka a vestavěný terminál (uživatel 2026-12-19, GUI i TUI):** varianta B, terminál jako panel dole i přes celé okno, s nastavením (zvonek, posun historie atd.); psaní jde do příkazové řádky, hledání pod tlačítko a Ctrl+S; druhá klávesa Alt+T, protože Ctrl+O si bere mc. Podrobnosti a kroky T1–T4 v `docs/PLAN-terminal.md`; plán i závislosti `vt100` + `vte` **schváleny 2026-12-19**, patří do v1.0. |
| D-49 | **Rust 1.97 a pořadí práce (uživatel 2026-12-19):** projekt se staví nainstalovaným `stable`, nejméně 1.97; MSRV 1.95 se už nesleduje. Pořadí do v1.0: (1) terminál T1–T4, (2) všech 13 požadavků s chybějící funkcí (nic se nepřesouvá do v1.1), (3) chybějící testy. Editor asociací jednoduchý: pět skupin (dokumenty, zdrojáky, obrázky, audio, video), každá jeden program. |
| D-50 | **Plný disk (podnět uživatele 2026-12-19, řešení navrhl Claude):** co nepotřebuje nové místo, musí projít i na plném disku. (1) Crash journal se zakládá až s prvním záznamem; přejmenování na jednom disku ho nepotřebuje. (2) Journal nikdy nebere poslední místo: na svém disku nechá místo pro kopírovaná data a 64 KiB navrch, jinak se nezapisuje. (3) Je-li disk journalu plný, kopie, přesun a koš pokračují bez něj (výjimka z „žádný journal, žádný krok“): zdroj se maže až po úplné uložené kopii, pád tedy data neztratí, může zůstat jen dočasný soubor, kopie i zdroj zároveň, nebo odsunutá stará verze. Jiná chyba journalu krok dál odmítne a Multi-Rename záznam vyžaduje vždy. (4) Přímý zápis (FC-FS-09) nabízí dialog po odmítnutí, jen když by se vešel, se zaškrtnutím „without guarantees“. |
| D-51 | **T4 terminálu a asociace (2026-12-19, dle plánu D-48 a D-49):** (1) označený text kopíruje pravé tlačítko, Ctrl+Shift+C (okno) nebo hned (`terminal.copy_on_select`); v TUI se předá vnějšímu terminálu přes OSC 52, vložení pravým tlačítkem umí jen okno. (2) Program, který si řekne o myš, ji dostane; se Shiftem se i tak označuje. (3) Kurzor nebliká (šetří CPU); tvar, o který si řekne program, má přednost. (4) Asociace mají pět skupin `open.documents/source/images/audio/video`, každá jeden program; pořadí: vlastní pravidla (`association.*`, „Always open“), skupina, systém. Terminálové editory (vim, nano…) se v TUI spustí na obrazovce, z okna v systémovém terminálu. |
| D-52 | **13 chybějících funkcí (2026-12-19, dle D-49; podrobnosti rozhodl Claude):** (1) vlastní klávesy: nastavení `keymap` drží jen rozdíly, konflikt se ptá, písmena bez Ctrl/Alt a Escape nejdou; `keymap.*` potřebuje okno nebo TUI. (2) Synchronní navigace: Alt+S, kořeny = co panely právě ukazují; chybějící protějšek druhý panel nemění. (3) Klávesy: Alt+Y jméno, Alt+Shift+Y cesta do schránky, Ctrl+Shift+PageUp/PageDown pořadí tabů; Alt+F1/F2 ukazuje i připojené disky. Uživatel je může změnit. (4) `sandbox.open` je pro vlastníka jen ke čtení, zapisovatel je vždy samostatný program (`--sandbox-open`). (5) Log `$XDG_STATE_HOME/filecraft/log`, 4× 1 MiB, bez jmen, cest a obsahu. (6) Nastavení `renderer`, přepínač má přednost. (7) V TUI se obrázky kreslí půlbloky a F3 je ukáže, F4 bajty (mění D-42 c pro terminál). (8) Snímek z videa dělá systémový `ffmpeg`, bez sítě a nejvýš 5 s; bez něj ikona. (9) Safe mode nespouští žádné programy, ani terminál. |
| D-53 | **Chybějící testy a co odhalily (2026-12-20):** (1) Žurnál běžící operace drží její proces zamčený; obnova (i automatická při startu) ho nechá být a uklízí jen staging soubory procesu, který spadl. (2) Streamovaný zápis: nepoužitý handle končí po 10 minutách, po pádu jeho staging uklidí `operation.recover`, chyba bloku ukončí celý zápis; volitelný `offset` odmítne blok poslaný dvakrát. (3) Rozbalení a kopie z Gitu nikdy nenechají soubor kratší, než má být. (4) Nový kód chyby `cancelled`; `notifications/cancelled` v MCP ukončí běžící i čekající požadavek bez odpovědi. Opuštěný archiv se přestane číst. (5) `file.find` s kořenem, který nejde otevřít, vrátí chybu. (6) Soubor nastavení z novější verze si verzi i obsah nechá; migrace jsou kroky v `settings.rs`. (7) Shell vestavěného terminálu dostane signály ve výchozím stavu, i když je FileCraft spuštěný na pozadí. (8) Brána `scripts/isolated.sh`. |
| D-54 | **Slučování složek (uživatel 2026-12-20: „hodně základ pro devops“):** přesun (F6), rozbalení (Alt+F9) i kopie a přesun v sandboxu slučují složku do existující složky téhož jména stejně jako F5. Na složku se program neptá, pravidlo kolize platí pro jednotlivé soubory. Co se přeskočilo nebo selhalo, zůstane ve zdroji; zdrojová složka zmizí, jen když je prázdná. Cílová složka si nechá svá práva. Symlink na složku není složka, nic neprochází skrz něj. |
| D-12 | Pracovní pravidlo: před každým dalším krokem, který není výslovně odsouhlasen, **zastavit a zeptat se**. |
| D-55 | **Lokální web server (uživatel 2026-12-30), mění dřívější „žádný network listener“:** **Alt+W** (menu Tools → Web server…) nad adresářem aktivního panelu otevře nastavení (sdílení v místní síti, live reload, nový klíč, port) a spustí read-only server; stejná zkratka ho zastaví. Jeden server na session, skončí s programem. Výchozí je jen `127.0.0.1`; pro místní síť jen privátní adresy, tajný klíč v odkazu (QR), bez výpisu složek a bez tečkových souborů, bez šifrování. Port a klíč se pamatují v konfiguračním adresáři. Příkazy `serve.*` mají scope `owner` (MCP, sandbox a omezená relace nikdy). Jádro serveru je `crates/serve` (jen standardní knihovna, sdílí ho ServerCraft); nová závislost `qrcode` 0.15 bez features. Jiný síťový listener program nemá. |

## 1. Architektura a repozitář

| ID | Požadavek / navržený kontrakt | Akceptace |
|---|---|---|
| FC-ARC-01 | Rust, Linux, greenfield; Cargo workspace; jádro bez GUI a windowing závislostí včetně transitivních. | Audit cargo metadata/tree, headless build a test bez GUI backendu. |
| FC-ARC-02 | Jediný katalog typovaných příkazů pro GUI, keymap, CLI, MCP; deterministická validace a přechody stavu při stejném vstupu a stejných pozorováních okolí. I/O není samo o sobě deterministické; injektovat filesystem, hodiny, ID, policy a události v testech. | Shodné příkazy a chyby napříč adaptéry; replay s fixture. |
| FC-ARC-03 | Oddělit model, VFS, operace a engine, CLI/MCP od UI; komunikovat přes snapshots, delta events, command results, omezené kanály; UI neprovádí diskové I/O. | Test hranic vrstev a zablokovaného workeru bez zablokování UI. |
| FC-ARC-04 | Bez Craft závislostí; egui/winit a vybrané kusy craft-libs vyzobané do `third_party/` z pinovaných SHA (D-01–D-05); `Cargo.lock` verzovaný; žádné git ani registry zdroje egui/winit v grafu; nové externí závislosti jen po evidenci (D-08); lint konvence převzaté z WordCraftu (`unsafe_code = forbid` mimo vyzobaný kód, viz §1.4). | Audit `cargo metadata --locked`: žádný balík `egui*`/`epaint*`/`emath`/`ecolor`/`winit`/`craft-*` ze zdroje `registry+`/`git+`; `cargo tree -d` bez nevysvětlených duplicit; locked offline build. |
| FC-ARC-05 | Lokální provoz bez telemetrie, analytiky, automatického crash reportu či automatického odesílání diagnostiky; žádný implicitní síťový font/theme fetch. | Síťově izolovaný provoz, audit feature a pokusů o spojení; lokální diagnostika. |
| FC-ARC-06 | Fonty v1: jen vestavěné fonty (D-06, D-24: Inter + Hack), žádný fontový build input, žádné načítání fontů ze sítě. Font musí pokrýt češtinu a znaky UI. | Glyph test české abecedy a symbolů UI; audit, že build nečte žádnou proměnnou prostředí pro fonty. |
| FC-ARC-10 | **Frontend-neutrální jádro (příprava na TUI, D-14):** (a) jádro (model, VFS, platform, ops, engine) zcela nezávislé na GUI, rendereru a windowing systému; (b) všechny aplikační funkce dostupné přes centrální katalog příkazů (FC-CMD-01), frontend nesmí mít vlastní aplikační logiku; (c) stav panelů, tabů, výběru, kurzoru, navigace, historie a souborových operací vlastní engine (`Session`/`Tab`/`Operation`), egui vrstva drží jen prezentační stav (layout, scroll v pixelech, fokus widgetu, animace); (d) dialogy, potvrzení, řešení kolizí, Open With, chyby a progress jsou strukturované požadavky a události enginu (`DecisionRequest`/`DecisionResponse`, `ProgressEvent`, `Notice`) se stabilním schématem, které jen zobrazuje frontend, GUI, TUI, CLI i MCP stejně; (e) engine se sestavuje a testuje bez grafických knihoven; (f) přidání `filecraft-tui` nesmí vyžadovat zásadní refaktoring jádra; (g) žádné TUI závislosti ani terminálový renderer do v1.0. | Audit `cargo tree` jádra bez egui/winit/glow/softbuffer a bez TUI crates; headless build/test enginu; test, že každý GUI dialog odpovídá `DecisionRequest` a je řešitelný přes CLI/MCP bez GUI; test „druhý frontend“: headless testovací frontend v `tests/harness` projde klíčové scénáře (navigace, kopie s kolizí, cancel, progress) jen přes katalog příkazů a události; zdrojový audit, že `filecraft-ui-egui` nevlastní doménový stav. |
| FC-ARC-07 | Multiplatformní architektura (§1.3): jeden zdrojový strom, jedno jádro/GUI/CLI/MCP; platformně specifický kód jen ve `filecraft-platform` a bootstrapu hostu; deklarované capabilities místo duplikované logiky. | Zdrojový audit `cfg(target_os/unix/windows)` mimo povolené moduly; `filecraft-platform` capability testy; Linux build/test. Windows/macOS build a test TODO (D-10). |
| FC-ARC-08 | Reprodukovatelné offline sestavení (§1.4): vendored zdroje ve verzovaném stromu, `Cargo.lock`, `rust-toolchain.toml`, řízené aktualizace skripty, žádná automatická aktualizace při buildu. | Akceptační příkazy §1.4.5 ve skutečně síťově izolovaném prostředí (`unshare -rn`), `verify-vendor.sh` PASS. |
| FC-ARC-09 | Licence a atribuce (D-09): `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`, per-soubor hlavička původu u vyzobaného kódu, licence všech crates v grafu evidované. | Licenční skript: povolené licence, žádný chybějící notice, žádná GPL/LGPL bez permisivní alternativy. |

### 1.1 Navržený workspace (FC-ARC-01/03)

```text
FileCraft/
  Cargo.toml  Cargo.lock  rust-toolchain.toml  .cargo/config.toml
  ZADANI.md  SPEC.md  ROADMAP.md  REPORT.md  AGENTS.md  DEPENDENCIES.md
  LICENSE-MIT  LICENSE-APACHE  NOTICE
  third_party/      # vyzobaný kód (D-01–D-05), každý crate s ORIGIN.md
    egui/ epaint/ emath/ ecolor/ epaint_default_fonts/   # z storytold/egui
    egui-winit/ egui_glow/                                # z storytold/egui
    winit/          # storytold/winit, aktivní jen Linux X11/Wayland
    craft-bits/     # minimální kusy z craft-libs (§1.2.3)
  dormant/          # mimo workspace: winit Windows/macOS backendy (D-03)
  vendor/           # crates.io závislosti pro offline build (cargo vendor, ořez dle D-11)
  scripts/          # bootstrap.sh, update-vendor.sh, verify-vendor.sh
  crates/
    model/          filecraft-model       # ID, path, command schema, session data
    vfs/            filecraft-vfs         # local, ZIP/TAR, read streams
    platform/       filecraft-platform    # capabilities + impl: Linux (fd I/O, XDG, MIME, mounts, watch, launch); Win/macOS TODO
    ops/            filecraft-ops         # plan, queue, journal, recovery
    engine/         filecraft-engine      # state, commands, orchestration, policy
    mcp/            filecraft-mcp-adapter # stdio protocol, policy adapter
    ui-egui/        filecraft-ui-egui     # GUI, vlastní host (winit+glow), témata
  apps/
    filecraft/      filecraft             # desktop binary
    filecraft-cli/  filecraft-cli         # neinteraktivní CLI (--cli)
    filecraft-mcp/  filecraft-mcp         # MCP stdio server (--mcp)
  tests/            # cross-component harness, fixtures, hostile, GUI, perf
  fuzz/             # bounded parsers / model transitions, approved runner
  xtask/            # gate, coverage, benchmark wrappers (proposal)
  docs/             # API audit, protocol/schema details derived from SPEC
```

Směr závislostí: model je list; platform a VFS používají model (VFS může používat platform); ops používá model/VFS/platform; engine používá nižší vrstvy; UI/MCP/CLI používají engine. Desktop host může zapojit omezený automation adapter. Budoucí `filecraft-tui` (D-14) bude další adaptér na úrovni UI/CLI/MCP nad stejným enginem; interaktivní frontendy (GUI, TUI) sdílejí prezentační vrstvu `filecraft-frontend` (keymapa, akce, stavy dialogů a nástrojů, rychlé hledání, kolize; D-32 P8), která nesmí záviset na GUI ani terminálových knihovnách; žádná vrstva pod adaptéry nesmí předpokládat konkrétní frontend (FC-ARC-10). Žádné cykly; platformní clipboard nebo dialog API s GUI závislostmi zůstává v prezentačním adaptéru. Integrační testy pod kořenovým `tests/` musí být skutečně registrované jako Cargo targets (např. samostatný test harness package), ne ignorované adresáře.

### 1.2 Zdroje a vyzobání kódu (FC-ARC-04/06, D-01–D-08)

#### 1.2.1 Zdroje a piny (audit 2026-12-10)

| Zdroj | Pin (plné SHA) | Větev / verze | Úloha v1 |
|---|---|---|---|
| [storytold/egui](https://github.com/storytold/egui) | `c4550042e06a4bb43b2c453464b21e247e295dff` | `next`; egui 0.37.0 | vyzobat GUI jádro + egui-winit + egui_glow |
| [storytold/winit](https://github.com/storytold/winit) | `3fd7ae64762f82a73b78bd24f453f82c4291067d` | `craft/0.30.13`; winit 0.30.13 + Craft patche (`PATCHES.md`) | vyzobat; aktivní Linux, Win/macOS dormant |
| [zbyso23/craft-libs](https://github.com/zbyso23/craft-libs) | `cf9e16e0f7b067f48f786d9a4ef4077021d15534` | `main`, 2026-12-09 | jen vybrané kusy kódu (§1.2.3) |
| [zbyso23/craft-fonts](https://github.com/zbyso23/craft-fonts) | `a47c57f4325656580517b601d8c5437812080725` | `main` | v1 nepoužito (D-06) |
| [storytold/wordcraft](https://github.com/storytold/wordcraft) | `089d07c67219248c635fff0d5e06ba60d81f3bc8` | `main` | jen architektonický vzor, nic se nekopíruje bez evidence |
| zbyso23/egui, zbyso23/winit | `9b9b6620…`, `7f66c996…` | `main` / `master` | **nepoužito** – nekompatibilní, viz §1.5 |

Pin egui a winit musí zůstat svázané: egui-winit na `c4550042` volá `with_tool_window`, které přidává winit `3fd7ae64`. Přesun jednoho pinu znamená přesun obou.

#### 1.2.2 Vyzobání egui a winit

| Zdroj (cesta v repo) | Bere se | Nebere se / vypíná se |
|---|---|---|
| `crates/egui`, `epaint`, `emath`, `ecolor` | jádro GUI, layout, tessellation, text | `accesskit`, `serde`/persistence, `image` loadery, `log` jen pokud nutné; widgety se neprořezávají (riziko > přínos) |
| `crates/epaint_default_fonts` | jen latinský UI font a jeho licence | emoji a ostatní fonty |
| `crates/egui-winit` | vstup, IME, clipboard propojení | accesskit, `arboard` pokud lze nahradit clipboardem winit forku (ověřit) |
| `crates/egui_glow` | OpenGL renderer | web/wasm cesty |
| `crates/eframe` | nic | celý; nahrazuje vlastní host `filecraft-ui-egui` (winit + glow přes `glutin`/`glutin-winit`, nebo CPU renderer přes `softbuffer`, D-13) |
| `crates/egui-wgpu`, wgpu | nic | celý (D-04) |
| winit `src/platform_impl/linux` + společný kód | aktivní | — |
| winit `src/platform_impl/windows`, `macos` | do `dormant/winit-platforms/` mimo workspace | jejich target-závislosti nejsou v `Cargo.lock` |
| winit `web`, `android`, `ios`, `orbital` | nic | — |

V aktivním `third_party/winit/Cargo.toml` se odstraní target-sekce Windows/macOS/web/Android/iOS, aby se jejich crates nedostaly do lockfile. Zapojení dormant backendů je samostatná změna se stejným procesem aktualizace (§1.4.6).

#### 1.2.3 Kusy z craft-libs (minimální stopa)

| Zdroj | Co | Proč | Závislosti |
|---|---|---|---|
| `crates/atomic` | jen atomický zápis souboru (stage → fsync → rename → fsync dir) a nutné pomocné typy; ACL/anchored jen pokud je potřebuje FC-FS-03/FC-SET-01 | crash-safe settings a publish kopie | std |
| `crates/zip` | `seekable` reader (`Read + Seek`, streamovaný `EntryReader`), `preflight`, limity/budget | ZIP VFS bez načtení archivu do RAM | `zip` (jen `deflate-flate2`), `flate2`; bez bzip2/lzma/zstd v v1 – nepodporovaná metoda = jasná chyba `Unsupported` |
| `crates/tar` | parser hlaviček (ustar, GNU long names, base-256, pax) | základ streamovací čtečky D-07 | žádné (serde jen pro testy – nebrat) |
| `crates/sniff` | signatury ELF, ZIP/TAR/GZ, obrázky, PDF dle potřeby FC-OPEN-01 | detekce typu z hlavičky | std |

Settings, témata, keymap, naming masky, automation/MCP, testkit a UI widgety FileCraft implementuje sám, minimálně, podle konvencí WordCraftu. Přesný seznam souborů a funkcí se uzavře při vyzobání a zapíše do `ORIGIN.md`; rozšíření nad tuto tabulku vyžaduje schválení.

#### 1.2.4 Cargo šablona (po vyzobání ověřit)

```toml
[workspace]
resolver = "3"
members = ["crates/*", "apps/*", "third_party/*", "tests/harness", "xtask"]
exclude = ["dormant"]

[workspace.package]
edition = "2024"
rust-version = "1.97"
license = "MIT OR Apache-2.0"

[workspace.dependencies]
filecraft-model = { path = "crates/model" }
egui = { path = "third_party/egui", default-features = false }
winit = { path = "third_party/winit", default-features = false, features = ["x11", "wayland", "wayland-dlopen"] }
# crates.io (D-08), přesné verze dle Cargo.lock:
zip = { version = "<verified>", default-features = false, features = ["deflate-flate2"] }
flate2 = { version = "<verified>", default-features = false, features = ["rust_backend"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"

# [patch.crates-io] pro egui/winit family jen pokud nějaká crates.io závislost
# požaduje egui/winit; jinak žádný patch (cíl: nulový výskyt registry egui/winit).
```

`.cargo/config.toml` přesměruje `crates-io` na `vendor/` (source replacement, výstup `cargo vendor`).

#### 1.2.5 Toolchain a systémové závislosti Linuxu

- `rust-toolchain.toml`: `channel = "stable"`, komponenty `rustfmt`, `clippy`; MSRV workspace 1.97 (D-49, dřív pin 1.95.0). V auditu NOT RUN: toolchain 1.95.0 nešel v ověřovacím prostředí stáhnout (k dispozici 1.97.0).
- Build: winit používá `x11-dl`, `xkbcommon-dl` a `wayland-dlopen`, tedy bez `-dev` balíčků při buildu (ověřit spolu s GL kontextem). Nástroje: `git`, `cc` linker, `pkg-config` jen pokud ho vyžádá zvolený GL kontext.
- Runtime (Linux): `libX11`, `libXcursor`, `libXrandr`, `libXi`, `libxkbcommon`, `libxkbcommon-x11`, `libwayland-client`, `libwayland-cursor`, `libwayland-egl`, `libEGL`/`libGL` (Mesa). Přesný seznam potvrdí `bootstrap.sh` a smoke test na X11 i Waylandu; uloží se do `DEPENDENCIES.md`.

### 1.3 Multiplatformní architektura (FC-ARC-07, D-10)

Cílové platformy: Linux (X11, Wayland) – primární pro vývoj, UX a benchmarky (N4020); Windows (x86-64, ARM64) a macOS (Intel, Apple Silicon) – architektonicky povinné, build/test/release **TODO** dle samostatného rozhodnutí.

Invarianty (platí od FC.01):

- Jeden zdrojový strom; jedno jádro, GUI, CLI a MCP; žádné produktové forky pro OS.
- Platformně specifické operace jen ve `filecraft-platform`; `cfg(target_os/unix/windows)` jen tam a v nezbytném bootstrapu hostu. Lint/xtask audit to vynucuje.
- Datový model, VFS a command engine bez linuxových předpokladů. Nativní cesty bezeztrátově (`OsString`/`PathBuf`; JSON forma dle FC-MOD-01 musí umět i Windows WTF-16: NÁVRH `path_wide_hex` vedle `path_bytes_hex`), bez předpokladu validního UTF-8 a bez předpokladu `/` jako jediného oddělovače.
- Rozdíly FS (oprávnění, zamykání souborů, symlinky, reparse points/junctions, atomický rename/no-clobber, case-insensitivita, koš, MIME/asociace, mount points) se vyjadřují **deklarovanými capabilities** platformy (např. `fd_relative_open`, `atomic_noclobber_rename`, `trash`, `posix_mode`, `symlink_create`, `reparse_points`, `case_sensitive`), ne duplikací logiky. Engine se rozhoduje podle capabilities; chybějící capability = explicitní chyba nebo degradovaný, zdokumentovaný režim, nikdy tiché oslabení bezpečnosti (FC-SEC-02).
- Stejná ergonomie a funkční rozsah napříč OS, pokud to OS nebrání; každý rozdíl dokumentovat a testovat.
- Úspěšná kompilace není důkaz funkčnosti na cílovém OS.

v1 (Linux): implementace a testy jen Linux backendu `filecraft-platform`; Windows/macOS backend jako TODO s kompilovatelnou kostrou capability rozhraní až při jejich zapojení. Cross-compilation matrix a nativní CI pro Windows/macOS: TODO, připravit s jejich zapojením (vyžaduje toolchain targety a dormant winit backendy).

### 1.4 Izolace závislostí a reprodukovatelnost (FC-ARC-08/09, dodatek upravený dle D-01–D-11)

FileCraft musí být dlouhodobě sestavitelný nezávisle na vývoji projektů ekosystému Craft a dostupnosti GitHubu.

#### 1.4.1 `third_party/` – vyzobaný kód

- Každý crate má `ORIGIN.md`: URL, plné SHA, zdrojové cesty, seznam převzatých souborů, licence, lokální modifikace, SHA-256 originálních a výsledných souborů, historie aktualizací.
- Každý převzatý soubor nese hlavičku s původem a copyrightem; licenční texty a NOTICE se zachovávají.
- Vyzobaný egui/winit obsahuje `unsafe` (zejména winit FFI); `unsafe_code = "forbid"` platí pro `crates/*` a `apps/*`, `third_party/*` má výjimku auditovanou v `DEPENDENCIES.md`. Kód z craft-libs je bez `unsafe`.
- `dormant/` je mimo workspace, ale verzovaný a evidovaný stejně.

#### 1.4.2 `vendor/` – crates.io závislosti

- `cargo vendor --locked --versioned-dirs vendor/`, výstup source replacement do `.cargo/config.toml`; `vendor/` je verzovaný, ne ignorovaný.
- Ořez (D-11): v grafu jen to, co je potřeba; odstranění target-sekcí ve vyzobaném winitu drží Windows/macOS crates mimo lockfile. Zbytkové non-Linux crates (target-závislosti jiných crates, např. `windows-sys`) se po vyzobání **změří**; pokud budou významné, navrhne se řešení (např. stubování s upravenými `.cargo-checksum.json`) k samostatnému schválení. Mazání souborů z vendored crates bez úpravy checksumů je zakázané. Ořez provádí výhradně `scripts/prune_vendor.py` (D-15), spouštěný z `update-vendor.sh` po každém `cargo vendor`; `verify-vendor.sh` kontroluje, že žádný stub Linux nepoužívá.
- Velikost `vendor/` + `third_party/` se reportuje v REPORT.md při každé změně.

#### 1.4.3 `DEPENDENCIES.md`

Pro každý zdroj (third_party crate i crates.io balík): původní URL, přesné SHA / verze + checksum z lockfile, datum snapshotu, licence, použité crates a features, lokální modifikace, historie aktualizací, kontrolní součty snapshotu. Navíc toolchain a systémové závislosti Linuxu (§1.2.5).

#### 1.4.4 Skripty

- `scripts/bootstrap.sh` – ověří toolchain dle `rust-toolchain.toml`, systémové nástroje a runtime knihovny; nic nestahuje mimo toolchain.
- `scripts/update-vendor.sh <zdroj> <SHA|verze>` – explicitní aktualizace jedné položky: vyzobání/`cargo vendor`, diff proti předchozímu SHA, aktualizace `ORIGIN.md`/`DEPENDENCIES.md`/checksumů. Nikdy neběží při běžném buildu.
- `scripts/verify-vendor.sh` – checksumy third_party a vendor, shoda s `ORIGIN.md`/`DEPENDENCIES.md`/`Cargo.lock`, žádný `git+`/`registry+` zdroj mimo vendor, žádné egui/winit/craft-* z cizího zdroje, licence (FC-ARC-09).

#### 1.4.5 Akceptační kritéria (FC.00b)

```bash
cargo build --workspace --locked --offline
cargo build --workspace --release --locked --offline
cargo test --workspace --locked --offline
cargo test --workspace --release --locked --offline
cargo tree --workspace --locked --offline
```

Všechny ověřit i ve skutečně síťově izolovaném prostředí (`unshare -rn`, prázdný `CARGO_HOME` kromě toolchainu). Samotná existence `Cargo.lock` není dostatečný důkaz offline a reprodukovatelného sestavení.

#### 1.4.6 Řízené aktualizace

Závislosti se nikdy neaktualizují automaticky. Každá aktualizace projde kompletním regresním testováním, kontrolou API kompatibility a relevantními benchmarky (FC-ECO); aktualizace s regresí se nepřijme. Pin egui a winit se mění vždy společně (§1.2.1).

### 1.5 Audit FC.00 – výsledky (2026-12-10)

Ověřovací probe mimo FileCraft repo, žádný aplikační kód.

| # | Zjištění | Důkaz | Dopad |
|---|---|---|---|
| A1 | `zbyso23/egui@main` (0.37.0, `9b9b6620`) je 224 commitů za `storytold/egui@c4550042`, na který jsou pinované craft-libs i WordCraft. | `git rev-list`; `cargo check` craft-ui: 169 chyb (chybí `RecordShift`, `ImeResetId`, `FontCacheRevision`…). | zbyso23 egui nepoužitelný → D-02 storytold. |
| A2 | `zbyso23/winit@master` je 0.31.0-beta.3; egui 0.37 vyžaduje winit 0.30.13. | `[[patch.unused]] winit 0.31.0-beta.3`; Cargo tiše použil `winit 0.30.13` z crates.io. | Přesně zakázaný upstream fallback → D-02. |
| A3 | `storytold/egui@c4550042` + `storytold/winit@3fd7ae64` (oba na větvích) dávají jediný winit v grafu; craft-ui stack kompiluje. | `cargo check --locked` OK (1.97.0). | Piny v §1.2.1. |
| A4 | Celý craft-ui stack = 43 craft crates (~50 MiB), 529 crates.io balíků; `cargo vendor` 865 MiB (všechny targety, včetně wgpu). wgpu + závislosti: Linux 60 crates/52 MiB, všechny targety 109/208 MiB; winit + závislosti: Linux 29/61 MiB, všechny targety 115/255 MiB. | `cargo metadata`, `cargo tree --target`, `du` (velikosti zdrojů crates, překryvy nededuplikovány). | D-01, D-03, D-04, D-11. |
| A5 | Kandidáti GUI-free (zip, tar, naming, settings, atomic, sniff, mime, testkit, gzip, automation, browse, keymap, theme, theme-store, mcp-server) bez egui/winit/wgpu/glow ve výchozích features. | `cargo tree -e normal,build`. | Potvrzuje oddělitelnost; v1 bere jen §1.2.3. |
| A6 | `craft-zip` má `SeekableArchive<R: Read+Seek>` se streamovaným `EntryReader`; `craft-tar` pracuje jen nad `&[u8]`; `craft-gzip` umí jen zápis. | zdrojové signatury. | D-07. |
| A7 | Licence grafu: vše permisivní nebo s permisivní volbou; MPL-2.0 `option-ext` (přes `dirs`, pravděpodobně zmizí bez craft-libs); `self_cell` Apache-2.0 OR GPL-2.0; `r-efi` MIT OR Apache OR LGPL; fonty OFL-1.1. craft-libs NOTICE/ATTRIBUTION: převzaté části `crates/zip/src/lenient` a `crates/tar` mají vlastní atribuce (MIT OR Apache-2.0) – přenést do NOTICE. | `cargo metadata` license, NOTICE, ATTRIBUTION.md. | D-09. |
| A8 | Duplicita `skrifa` 0.44 + 0.47 a `craft-pdf` tažený přes `craft-ui-patterns`. | `cargo tree`. | Odpadá s D-01. |
| A9 | craft-fonts výslovně není Cargo závislost (build input `CRAFT_FONTS_DIR`); 82 MiB fontů. | `docs/integration.md`. | D-06. |
| A10 | WordCraft konvence: vrstvy s `cargo xtask layers` (nic pod UI nesmí záviset na egui/eframe/winit), `CommandSpec` registry v engine, `unsafe` zakázán, CLI `mcp --headless` s povinnými read/write roots. | `AGENTS.md`, `Cargo.toml`. | Převzít jako konvence (xtask layers, registry, roots) bez kopírování kódu. |

### 1.6 Výsledky FC.00b (2026-12-10)

| # | Výsledek |
|---|---|
| B1 | Vyzobáno skriptem `scripts/harvest/harvest.py` z konfigurací `scripts/harvest/*.toml`; druhý běh dává bajtově shodný strom (reprodukovatelné). `third_party/` 6,8 MiB, `dormant/` 0,7 MiB. |
| B2 | Graf: 237 balíků, 213 z crates.io (dříve 529 se celými Craft knihovnami). egui/winit jen z `third_party/` (`[patch.crates-io] winit` kvůli `glutin-winit`), žádný `git+` zdroj, žádné `patch.unused`. |
| B3 | Jádro (`model`, `platform`, `vfs`, `ops`, `engine`, `mcp`, `filecraft-cli`, `tests`) bez egui/winit/glow/glutin/softbuffer/wayland/x11 v `cargo tree` (FC-ARC-01/10). |
| B4 | Lokální patche: `epaint_default_fonts` (komprimované fonty jen pro wasm, bez build.rs/brotli), `egui-winit` (clipboard jen text, arboard bez `image-data` → bez crate `image`). Lockfile sladěn s egui forkem: `smithay-clipboard =0.7.2`, `bytemuck_derive =1.12.0`. |
| B5 | Zbylé tranzitivní duplicity (shodné s egui forkem): `rustix` 0.38/1.1 (+ `linux-raw-sys`), `thiserror` 1/2, `hashbrown` 0.15/0.17, `foldhash`, `syn` 2/3 (proc-macro). |
| B6 | `vendor/` po `cargo vendor` 273 MiB; po ořezu variantou (c) (D-15) **105 MiB**: 60 stubů balíků, které Linux (x86_64 i aarch64, normal/build/dev hrany) nepoužívá, a odebrané `tests/`/`benches/`/`examples/` ve 119 balících. `Cargo.lock` beze změny, checksumy přepsané `scripts/prune_vendor.py`; akceptační příkazy §1.4.5 znovu PASS od čistého `target/`. |
| B7 | Akceptační příkazy §1.4.5: všech 5 exit 0 pod `unshare -rn` (síť ověřeně nedostupná) s prázdným `CARGO_HOME`; `cargo fmt -- --check` OK, `cargo clippy --workspace --all-targets -D warnings` OK; `verify-vendor.sh` PASS (432 souborů ORIGIN, 213 balíků, licence OK, MPL-only žádný) a negativní test (změněný soubor → FAIL). Toolchain 1.97.0, ne 1.95.0 (viz níže). |

NOT RUN / BLOCKED v ověřovacím prostředí: síťově izolovaný offline build (zahájen, přerušen na pokyn uživatele; `unshare -rn` dostupný a izoluje síť), MSRV 1.95.0 (toolchain nelze stáhnout), Windows/macOS targety (nelze stáhnout; D-10 TODO), velikosti skutečného grafu FileCraftu (měřit po vyzobání). Žádná z těchto položek není PASS.

## 2. Datové modely a invariants

| ID | Požadavek / navržený kontrakt | Akceptace |
|---|---|---|
| FC-MOD-01 | `Location = Local(raw_path) / Archive(container_location, entry_path) / Sandbox(sandbox_id, rel_path)` (§5a.2); vnoření strukturou, nikoli nejednoznačným řetězcem. Linux cesty zachovat byte-exact přes OsString/PathBuf; JSON tagged form s hex raw bytes (NÁVRH) a display string jen informativní. | Roundtrip non-UTF8, mezery, Unicode, oddělovače, zanoření; žádné aliasy přes lossy display. |
| FC-MOD-02 | `Entry`: stabilní session ID, parent, raw name, typ (file/dir/symlink/other/archive), metadata s Unknown/Error, size/time/mode, případně dev/inode a generation. Identity nesmí zaručovat trvalou inode unikátnost; destruktivní akce revalidují. | Rename, inode reuse, externí změny, missing metadata, hardlinks. |
| FC-MOD-03 | `Session`: active panel, left/right, per-panel active tab; `Tab`: location, history+index, cursor, selection, sort/filter/view, scroll anchor, generation. Fokus a výběr odděleny. | Nezávislé taby, reorder, swap, návraty a změny režimu. |
| FC-MOD-04 | `Operation`: id, immutable plan, source identities, destination, policy, state, progress, errors, cancel token, journal checkpoints; `CommandEnvelope`: schema, request id, command id, params, session/target a context od adaptéru. | Schéma, nevalidní parametry, restart, stale generation, event ordering. |
| FC-MOD-05 | Verzovaná persistence a schémata; structured errors (code, message, retryable, operation id, bezpečné detaily). UI řádky nikdy autoritativní identitou souboru. | Migrace, stale selection, chyby bez ztráty raw path. |

## 3. Panely, taby a layout

| ID | Požadavek | Akceptace |
|---|---|---|
| FC-PNL-01 | Dva nezávislé panely, libovolné taby v mezích zdrojů, klávesnice/myš, vlastní cesty/historie/řazení/filtry/view/kurzor/výběr. Obnova kurzoru při návratu do parentu, back/forward. | Dva panely, více tabů, history branch, zmizelá položka, návrat, focus. |
| FC-PNL-02 | 50:50 default, myší posuvný vertikální splitter, doubleclick reset, uložený poměr; maximalizace jednoho a obnova původního poměru, swap panelů. | Resize, min widths, restart, max/restore/swap, různé DPI. |
| FC-PNL-03 | Volitelná synchronizovaná navigace. NÁVRH: relativní navigace vůči dvěma párovým kořenům, při chybě protější panel nezměnit, zobrazit nesoulad, zabránit rekurzi eventů. | Zap/vyp, chybějící protějšek, archivy, žádná smyčka. |
| FC-PNL-04 | Aktivní/neaktivní panel jednoznačně odlišen, responzivní bez blikání; plně klávesnicové ovládání včetně splitteru/max/restore. | Keyboard-only workflow, vizuální a interakční testy. |
| FC-PNL-05 | Asynchronní listing, postupné výsledky, discard stale generation; sledovat změny adresáře, ruční refresh, zachovat výběr/kurzor dle platné identity. Sledování (`inotify_add_watch`, rozlišuje cestu, může viset na zaseklém FS) se registruje ve workeru výpisu před čtením adresáře, nikdy na vlákně enginu; watch zahozeného výsledku se uvolní. | Rapid navigation, watch overflow, externí rename/delete, 100k/1M položek, zaseklé `inotify_add_watch` (fault injection) neblokuje engine, počty watchů po zahozených výpisech. |
| FC-PNL-06 | Řádek `..` (TC): v interaktivním kontextu (desktop, později TUI) panel začíná řádkem `..`, pokud existuje rodič; kurzor na něm stojí po vstupu do adresáře; Enter/dvojklik = `nav.parent` s kurzorem na adresáři, odkud se přišlo; nikdy není ve výběru ani zdrojem operace (F5/F6/F8/Shift+F6). Stav vlastní engine (`Tab::rows`), `nav.list` pro CLI/MCP ho neobsahuje. | Kurzor, Enter, výběr, operace, kořen `/`, refresh, CLI bez řádku; GUI klávesy. |
| FC-PNL-07 | Data v panelech v místním čase: `TZ` (jméno zóny, absolutní cesta TZif, POSIX pravidlo), jinak `/etc/localtime`, jinak UTC; vlastní čtečka TZif v1–v4 a POSIX pravidel (bez nové závislosti), odolná vůči poškozeným souborům. `DeletionDate` v `.trashinfo` také místně (XDG Trash spec). | Přechody CET/CEST, jižní polokoule, US, Julian, poškozené TZif, systémová databáze (srovnání se všemi zónami), původ zóny. |

## 4. Panel View Modes

| ID | Požadavek | Akceptace |
|---|---|---|
| FC-VIEW-01 | Brief: kompaktní vícesloupcové názvy; Full: název, přípona, velikost, datum, oprávnění; Tree: strom adresářů; Thumbnails: obrázky a podporovaná média; Quick View: soubor z protějšího panelu; Custom Columns: definovatelné sloupce; File List: jednosloupcové názvy. Nezávisle per tab/panel. | Každý režim, velký adresář, přepnutí bez ztráty cesty/výběru/kurzoru; Quick View po swapu. |
| FC-VIEW-02 | Nastavit šířku, pořadí a viditelnost sloupců, výšku řádku, velikost ikon a thumbnailů. | Změny, persistence, validace rozměrů, DPI. |
| FC-VIEW-03 | Řazení podle všech relevantních atributů, natural sort (`file2` před `file10`), volitelně adresáře první; filtry jméno/přípona/typ/maska; volitelné barvy podle typu, přípony, oprávnění, custom rule. | Numerická posloupnost, deterministické tie-break, hidden, Unicode, kombinace filtrů. |
| FC-VIEW-04 | Virtualizovat relevantní pohledy, lazy metadata, asynchronní thumbnail generation, cache s omezeným rozpočtem, prioritizovat viditelné položky. | Počet vykreslených widgetů, cancellation, eviction, velké/hostile obrázky, no execution. |

## 5. VFS a archivy

| ID | Požadavek / navržený kontrakt | Akceptace |
|---|---|---|
| FC-VFS-01 | Local/ZIP/TAR/TAR.GZ transparentní pro navigaci, listing, metadata, stream open a kopírování ven; Enter otevře archive root, parent se vrací ke kontejneru. Vnořené archivy. | ZIP/TAR/TGZ, multi-depth, empty dirs, návrat, bookmark v archivu. |
| FC-VFS-02 | Bez rozbalení celého archivu na disk. ZIP seek/index dle ověřeného API; TAR.GZ je sekvenční, povolit bounded streaming/rescan a dočasný spool konkrétní vnořené položky; neprohlašovat komprimovaný TAR za náhodně seekovatelný. | Obří archiv, měření RAM/temp, cancel rescan, nested budget. |
| FC-VFS-03 | Všechny archive vstupy hostile: limity skutečně přečtených/dekomprimovaných bajtů, položek, depth, metadata, čas/práce, temp disk a celkový session budget; path traversal, absolutní cesty, duplicate names, poškozené indexy, CRC, symlinks/hardlinks a special files. | Zip/TAR bomb, forged sizes, CRC, traversal, sparse/duplicate, nested bomb, cancellation. |
| FC-VFS-04 | TAR/TAR.GZ a vnořené archivy jen pro čtení (D-27): zápis, přejmenování, mazání uvnitř → `unsupported` s nápovědou; změny přes pack/unpack nebo kopii ven (F5). Lokální ZIP zapisovatelný jen se zapnutou volbou (D-27). Běžný dokument lze předat externí aplikaci jen přes bezpečnou extrakci jedné položky. Spustitelné soubory z VFS nespouštět. | Odmítnutí zápisu a executable, temp izolace, stale archive generation, ZIP zápis jen s volbou. |

Budgety (D-27 mění hloubku na 5, nastavitelnou 1–10; ostatní schváleno): depth 4, max 1M entries s metadata cap 128 MiB, max 1 GiB na položku a 4 GiB kumulativně pro automatický náhled/nested VFS session, temp cap 1 GiB, poměr 1000:1 jako doplňkový signál, nikoli jediná ochrana. Explicitní velké extrakce mají separátní potvrzený budget, kontrolu volného místa, streaming a cancel. Po překročení fail closed s jasným důvodem, bez částečného výsledku vydávaného za kompletní. Čísla a legitimní výjimky schválit v FC.00; API, které nejde bezpečně omezit před alokací, je blocker.

## 5a. SandboxFS a Change Review (D-16)

Zdroj: `FileCraft_SANDBOX_ZADANI_20261210110100.md` a `FileCraft_SANDBOX_CHANGE_REVIEW_ADDON_20261210110610.md`, zapracované sem. Princip: **Autonomy inside. Authority outside.** Člověk nebo MCP agent pracuje v sandboxu bez potvrzování běžných operací; originál se mění jen explicitním commitem oprávněného uživatele. V1.0 je jednoduchý, persistentní a omezený pracovní prostor, ne orchestrátor agentů.

Úpravy proti zdrojovému textu (vlivem dřívějších rozhodnutí): `craft-automation` a „Craft Theme Engine“ → vlastní automation adaptér a tokenová témata FileCraftu (D-01); „HW/SOFT“ = GL a CPU renderer (D-13, FC-UX-06); multiplatformnost SB.10 viz O-SB-02; `specctl.py` v projektu zaveden není.

### 5a.1 Požadavky

| ID | Požadavek / navržený kontrakt | Akceptace |
|---|---|---|
| FC-SB-01 | SandboxFS je **VFS provider** nad existujícím VFS (ne samostatný engine, FUSE ani driver), společný pro GUI (GL i CPU renderer), CLI a MCP, připravený pro TUI (FC-ARC-10). Používá katalog příkazů, frontu operací, journal a platformní capabilities. | SB-T01 |
| FC-SB-02 | Copy-on-Write: base (zvolený adresář) je pro sandbox jen ke čtení; zápis, přesun, rename, smazání, pack a extrakce mění jen overlay. Žádná úplná kopie base při startu; nezměněná data se čtou živě z base (není to snapshot). | SB-T02 |
| FC-SB-03 | Persistent Journal: crash-safe evidence změn, konzistentní obnova po pádu a znovuotevření; potvrzená změna se nikdy tiše neztratí. Journal není systém verzovaných checkpointů (SB-B01). | SB-T03 |
| FC-SB-04 | No Execution: v sandboxové session nelze spustit žádný externí program, přímo ani nepřímo (Smart Open spustitelných souborů a skriptů, externí prohlížeče/přehrávače, F4 editor, asociace, Open With, `file.execute`, batch). Interní viewer a interní operace zůstávají. | SB-T04 |
| FC-SB-05 | Storage Quota: pevný limit vynucovaný enginem; zahrnuje overlay data, metadata/index, journal, staging a dočasná data sandboxu; rezervace před zápisem, průběžná kontrola při streamování, uvolnění rezervace; platí i pro extrakci a souběžné workery. Navíc kontrola volného místa disku s bezpečnou rezervou a ošetření ENOSPC. | SB-T05 |
| FC-SB-06 | Diff / Review: výsledné změny (CREATED, MODIFIED, RENAMED/MOVED, DELETED, UNCHANGED, příznak CONFLICT) odděleně od historie operací (journal); create→delete se ruší, řetěz renamů se skládá. Rozšíření Change Review: FC-SBCR-01–09. | SB-T06, SB-CR-T03/T04 |
| FC-SB-07 | Commit / Discard celého sandboxu jen explicitně oprávněným uživatelem mimo sandboxového MCP klienta. Commit přes existující operation engine a recovery journal, s revalidací base; neúplný commit se nikdy nevydává za úspěšný. Discard maže jen overlay a interní data, nikdy base; při nedokončeném commitu nejdřív recovery. | SB-T07, SB-CR-T06/T07 |
| FC-SB-08 | MCP: běžné povolené operace nad sandboxem bez jednotlivých potvrzení; žádný přístup k originálům mimo base vrstvu sandboxu; klient nemůže přepnout do LIVE, změnit base, zvýšit kvótu, získat commit/discard ani obejít politiku přes generické execute/batch. | SB-T08 |
| FC-SB-09 | Izolace cest, oprávnění a dat: absolutní cesty, `..`, symlinky, hardlinky, reparse points, vnořené archivy a extrakce respektují hranici sandboxu; fd-relative přístup (FC-SEC-02), ne textový prefix; overlay a journal mimo virtuální jmenný prostor a needitovatelné agentem; žádná změna originálu přes sdílený inode, metadata, odkazy ani externí aplikaci; porušení = bezpečné odmítnutí bez vedlejšího účinku. | SB-T09 |
| FC-SB-10 | Multiplatformní implementace přes capabilities (FC-ARC-07); automatizované akceptační, hostile a recovery testy; velké soubory streamovaně. Nativní běh Windows/macOS viz O-SB-02. | SB-T10 |
| FC-SBCR-01 | Change Review pro jedno persistentní ID: levý panel ORIGINAL = živý base (LocalFS, read-only), pravý SANDBOX = merged view (read-only); viditelné ID, stav, kvóta a označení providerů; nelze zaměnit s LIVE. | SB-CR-T01 |
| FC-SBCR-02 | Výchozí synchronizovaná navigace podle relativní cesty (FC-PNL-03); chybějící protějšek = jednoznačný prázdný stav, nic se nevytváří; žádná navigace mimo kořeny; po ukončení review obnova předchozí relace panelů a tabů. | SB-CR-T02 |
| FC-SBCR-03 | Značky změn (+ M R D !) a tombstone místo existujícího souboru; u RENAMED/MOVED původní i cílová cesta podle identity evidované v journalu, nikdy odhadem; značky čitelné i v monochromatickém a High Contrast tématu. | SB-CR-T03 |
| FC-SBCR-04 | Přepínač All / Changes only; počty změn a konfliktů a využití kvóty z enginu (ne z viditelných řádků); přístup k journalu; journal ≠ diff. | SB-CR-T03/T04 |
| FC-SBCR-05 | F3/Quick View jen interním viewerem (FC-VWR-01) pro původní i výslednou položku; žádné externí aplikace, F4, Smart Open execution ani editace; žádný nový obsahový diff engine. | SB-CR-T05 |
| FC-SBCR-06 | Validate = předběžná kontrola existujícím enginem (změny base proti evidovanému výchozímu stavu, kolize, oprávnění, kapacita, bezpečnost cest); konflikty s důvody; výsledek se zneplatní při změně generace sandboxu nebo pozorované změně base. | SB-CR-T06 |
| FC-SBCR-07 | Commit a Discard jen pro celý sandbox, s explicitním potvrzením oprávněného uživatele; review stav ani GUI příkaz nepředávají oprávnění MCP klientovi. | SB-CR-T06/T07 |
| FC-SBCR-08 | Review vyžaduje konzistentní generaci a žádného aktivního zapisovatele; pokud agent zapisuje, UI zobrazí stav a čeká na bezpečné ukončení zápisů (nevynucuje). Jeden zapisující vlastník. | SB-CR-T06/T08 |
| FC-SBCR-09 | Event-driven, virtualizace, asynchronní diff (stránkovaný), žádné I/O v UI threadu, žádné automatické hashování celého base; parita GL/CPU rendereru; review model nezávislý na prezentaci (připravený pro TUI). | SB-CR-T09 |
| FC-SB-11 | **Identita agenta:** `clientInfo` (název, verze) z MCP initialize a čas připojení se zapíše do metadat sandboxu a do každého journal záznamu; review hlavička ukazuje „Agent: <název verze>“. Jde o údaj deklarovaný klientem, ne o ověření identity; tak se i zobrazuje. | Záznam a zobrazení, chybějící/obří/nevalidní `clientInfo` (omezení délky, sanitizace), více připojení za sebou. |
| FC-SB-12 | **Cesta zpět k člověku:** `sandbox.inspect` vrací i přesný příkaz pro review (`filecraft --review <id>`) a pro CLI diff, aby je agent mohl na konci práce předat uživateli. | Výstup inspect obsahuje platný příkaz, který otevře správný sandbox. |
| FC-DOC-01 | **Návod „Agent v sandboxu“** (docs/): spuštění `filecraft-mcp --sandbox`, ukázky konfigurace MCP klientů, review a commit, a výrazné upozornění, že izolace platí jen tehdy, když je FileCraft jediný souborový nástroj agenta. | Příkazy z návodu se spouští v CI (doc test / skript): `apps/filecraft-mcp/tests/doc.rs` bere bloky `doctest=NAME` z `docs/AGENT_SANDBOX.md` a spouští je proti skutečným binárkám (start serveru, konfigurace klienta, volání agenta, pokračování, review, commit/discard/remove na terminálu); varování stojí před prvním blokem kódu. **Hotovo (FC.09 krok 4).** |

### 5a.2 Datový model a úložiště (NÁVRH)

- `Location` (FC-MOD-01) rozšířen o `Sandbox(sandbox_id, rel_path)`; `rel_path` je bezeztrátová relativní cesta vůči kořeni sandboxu, nikdy absolutní.
- **Sandbox:** trvalé ID (náhodné 128 bit, zobrazované zkráceně + volitelný label), reference na base (cesta + identita adresáře dev/inode při vytvoření), kvóta, stav, generace (monotónní čítač potvrzených mutací), zapisující vlastník.
- **Úložiště:** `$XDG_STATE_HOME/filecraft/sandboxes/<id>/` (ne cache, ne uvnitř base): `sandbox.toml` (konfigurace, atomický zápis), `journal/` (append-only segmenty), `index` (kompaktovaný stav, atomicky publikovaný), `blobs/` (obsah overlay souborů pod interními ID), `staging/`, `lock`. Agent k nim nemá cestu ve virtuálním jmenném prostoru.
- **Index uzlů:** virtuální cesta → `Base{rel_path, base_fingerprint}` | `Overlay{blob_id, metadata}` | `Dir{origin: Base|Overlay, children overrides}` | `Tombstone{base_fingerprint}`. Rename/move adresáře z base je **jen metadatová operace** (přesměrování uzlu, bez kopírování obsahu; O-SB-04). Copy-up obsahu nastává až při modifikaci souboru.
- **Base fingerprint** se zaznamená při prvním dotyku položky (čtení pro copy-up, modifikace, delete, rename): dev, inode, typ, velikost, mtime/ctime (ns), mode; u copy-up navíc SHA-256 obsahu spočtený během kopírování (bez extra čtení). Commit/Validate porovnává s ním (O-SB-03).
- **Pořadí trvalosti mutace:** (1) rezervace kvóty; (2) data do `staging/` (fsync); (3) přesun blobu do `blobs/` (rename, fsync adresáře); (4) journal záznam s kontrolním součtem (fsync) = commit point; (5) aktualizace indexu v paměti, odpověď klientovi; (6) průběžná kompaktace indexu atomickým zápisem (fc-atomic). Recovery: replay journalu nad posledním indexem; bloby bez journal záznamu jsou sirotci a uklidí se; poškozený konec journalu se ořízne jen za posledním platným záznamem; poškození uprostřed → RECOVERY_REQUIRED, nic se nezahazuje.

### 5a.3 Stavový automat sandboxu

```text
(create) -> ACTIVE
ACTIVE   -> CLOSED            zapisovatel se odpojí, journal synchronizován
CLOSED   -> ACTIVE            open pro zápis, získán write lock
CLOSED   -> REVIEW            vstup do Change Review, review lock, žádný zapisovatel
REVIEW   -> CLOSED            ukončení review
REVIEW   -> COMMITTING        autorizovaný commit, revalidace OK
COMMITTING -> COMMITTED       všechny kroky potvrzeny
COMMITTING -> REVIEW          revalidace při commitu selhala před první mutací originálu
COMMITTING -> RECOVERY_REQUIRED  přerušení / chyba po první mutaci originálu
RECOVERY_REQUIRED -> COMMITTING  obnovení commitu (operation.recover)
RECOVERY_REQUIRED -> REVIEW      recovery prokáže, že originál nebyl změněn
CLOSED | REVIEW -> DISCARDED     autorizovaný discard
ACTIVE | CLOSED  -> RECOVERY_REQUIRED  journal/index nelze konzistentně obnovit
```

- Zakázané: ACTIVE → REVIEW/COMMITTING/DISCARDED (nejdřív ukončit zápisy), DISCARDED/COMMITTED → cokoliv kromě smazání interních dat, discard v COMMITTING/RECOVERY_REQUIRED.
- Smazání interních dat (D-35): přechodem do COMMITTED commit sám uvolní obsah overlay (bloby, staging, index); `sandbox.remove` smaže zbylý záznam COMMITTED/DISCARDED sandboxu (nejdřív přejmenování mimo jmenný prostor ID, pak smazání).
- Pád v ACTIVE: při dalším otevření replay journalu → CLOSED (nebo RECOVERY_REQUIRED). Pád v COMMITTING → RECOVERY_REQUIRED.
- **Zámky** (capability `advisory_lock`, Linux OFD lock na `lock`): write lock exkluzivní (jeden zapisovatel), review/commit/discard exkluzivní; čtení `sandbox.inspect`/`sandbox.diff` bez zámku nad konzistentní generací. Zámek drží proces; při pádu ho OS uvolní a stav určuje journal.
- Každou hranu i zakázaný přechod pokrývá test (FC-QA-01).

### 5a.4 Oprávnění (NÁVRH, bez nového tokenového systému)

| Role | Kdo | Smí | Nesmí |
|---|---|---|---|
| `sandbox-agent` | MCP server / CLI spuštěné v sandboxovém režimu (sandbox svázán při startu procesu) | běžné read/write příkazy nad sandboxem, `sandbox.inspect`, `sandbox.diff`, `sandbox.journal` | LIVE, jiný sandbox, změna base/kvóty, commit, discard, review, recover, jakákoli exekuce |
| `owner` | interaktivní uživatel v GUI, nebo CLI s interaktivním potvrzením na TTY | create, open, review, validate, commit, discard, recover; s explicitním potvrzením | obejít revalidaci; spustit commit z MCP |

- Role určuje adaptér a režim procesu na straně serveru (FC-SEC-04), nikdy payload. Sandboxový MCP server příkazy `owner` vůbec nevystavuje v `list_commands` a engine je odmítne i přes `execute`/`batch` (`PolicyDenied`).
- Sandboxová session má `launch = deny` nezávisle na asociacích a nastavení (FC-SB-04); Enter na běžném souboru v sandboxu otevře interní viewer.
- **Dokumentovaná hranice:** jde o aplikační izolaci VFS, ne o sandbox procesu ani bezpečnostní hranici OS. Agent s jiným neomezeným filesystem/shell nástrojem (včetně spuštění `filecraft-cli` jako `owner`) FileCraft obejde. OS-level izolace není součástí v1.0.

### 5a.5 Kvóta a místo na disku (NÁVRH výchozích hodnot)

- Výchozí kvóta 2 GiB (`--quota`), minimum 64 MiB; účtuje se `max(logická velikost, alokované bloky)` souborů v `blobs/`, `staging/`, `journal/`, `index` a dočasných dat sandboxu.
- Rezervace: známá velikost (kopie, pack) předem celá; streaming (extrakce, neznámá velikost) po blocích 4 MiB; překročení = bezpečné přerušení, rezervace uvolněna, overlay konzistentní, chyba `QuotaExceeded` s čísly.
- Fyzický disk: před každou rezervací volné místo ≥ max(1 GiB, 5 % FS) mimo rezervaci; ENOSPC během zápisu → přerušení jako u kvóty. Kvóta nechrání před zaplněním disku jinými procesy.
- Archivové budgety FC-VFS-03 platí uvnitř sandboxu navíc ke kvótě.

### 5a.6 Diff a Validate

- Diff se počítá z indexu sandboxu (ne z porovnání viditelných řádků): stránkovaný, s celkovými počty z enginu, generací a filtrem. Tvar položky: `{kind, from_rel?, to_rel, entry_kind, size_before?, size_after?, conflict?}`; `RENAMED/MOVED` jen tam, kde identitu nese journal.
- Validate/commit kontroluje pro každou dotčenou položku: base fingerprint vs. aktuální stav (identita + metadata; obsah jen pokud byl zaznamenán), kolize v cílových cestách, oprávnění, kapacitu cílového FS, bezpečnost cest (fd-relative). Konflikt = odmítnutí s důvodem; automatické slučování není.
- Commit = plán operací (copy-from-overlay, rename, mkdir, delete-to-trash/permanent dle O-SB-06) spuštěný stávající frontou s journalem FC-FS-07; per-item stav a `operation.recover`. Globální atomicita se neslibuje.

### 5a.7 Příkazy (doplnění katalogu §11.1)

| Command ID | Parametry / výsledek | Role / poznámka |
|---|---|---|
| `sandbox.create` | base, quota?, label? → sandbox id | owner |
| `sandbox.open` | id, mode `write`/`read` | owner (agent dostane sandbox při startu procesu) |
| `sandbox.close` | id | owner, nebo agent pro svůj sandbox |
| `sandbox.list` | page | owner |
| `sandbox.inspect` | id → stav, generace, kvóta, zapisovatel, agent (FC-SB-11), příkaz pro review (FC-SB-12) | agent (vlastní), owner |
| `sandbox.diff` | id, filter `all`/`changes`, page, generation? | agent (vlastní), owner |
| `sandbox.journal` | id, page | agent (vlastní, jen čtení), owner |
| `sandbox.validate` | id, generation → validation id, konflikty | owner |
| `sandbox.commit` | id, generation, confirmation → job id | owner; vždy znovu validuje |
| `sandbox.discard` | id, confirmation | owner |
| `sandbox.remove` | id, confirmation | owner; jen COMMITTED/DISCARDED, smaže zbylý záznam sandboxu, nikdy base (D-35) |
| `review.open`, `review.close` | sandbox id / — | owner; UI-only, headless `UnsupportedContext` |
| `review.filter_set` | `all` / `changes` | owner, session |

Navigace v review používá stávající `nav.*`, `panel.sync_set`, `viewer.*`; recovery commitu stávající `operation.status`/`operation.recover`. Během review vrací mutující příkazy pro oba panely `PolicyDenied` na úrovni session policy (ne jen vypnutým tlačítkem); samostatný oprávněný LIVE provoz jiných tabů tím blokován není.

### 5a.8 Launcher (dle D-17)

```bash
filecraft-mcp --sandbox ./Workspace [--quota 2GiB] [--label night-01]       # vytvoří a sváže sandbox
filecraft-mcp --sandbox-open <id>                                             # agent pokračuje ve stejném sandboxu
filecraft-cli --sandbox-open <id> run --cmd '...'                             # CLI v roli agenta
filecraft-cli sandbox list|inspect|diff|validate|commit|discard <id>         # owner; commit/discard s TTY potvrzením
filecraft [--gui|--hw|--soft|--safe-mode] --sandbox ./Workspace | --sandbox-open <id> | --review <id>   # GUI
```

Sandboxový režim nahrazuje `--automation-read-root/--automation-write-root` (roots odvozené ze sandboxu; MCP bez sandboxu ani roots dál odmítne start). Explicitní režim má přednost před autodetekcí. Žádný síťový listener (kromě D-55, které automatizaci nepatří), stdio protokol, žádná telemetrie.

### 5a.9 Benchmarky (doplnění FC-ECO)

Otevření sandboxu (index 100k uzlů), RSS sandboxu, diff 100k změn (první stránka p95, celkový čas), latence zápisu s journalem (fsync), streamovaná kopie/extrakce >RAM v overlay, režie účtování kvóty, review 1M položek base.

### 5a.10 Rozhodnutí SandboxFS

O-SB-01 rozhodnuto D-17 (tři binárky), O-SB-02–07 rozhodnuty D-18 dle návrhů.

## 6. Filesystem engine a fronta

| ID | Požadavek / navržený kontrakt | Akceptace |
|---|---|---|
| FC-FS-01 | F5 copy, F6 move/rename, F7 mkdir, F8 trash, Shift+F8 permanent delete; asynchronní fronta, progress, cancellation. | Každá operace na fixture, cancel queued/running, permission failures. |
| FC-FS-02 | Kolize (D-20): dialog ukáže velikost, čas a která strana je novější; volby pro položku overwrite / skip / rename (kopie `a (2).txt`) / rename_existing (stará verze → `a (old).txt`) / cancel; pravidla pro zbytek dávky overwrite_all, skip_all, rename_all, overwrite_older, overwrite_newer, overwrite_different_size, overwrite_smaller, overwrite_larger (podmínka platí → přepsat, jinak přeskočit) a skip_identical (shodné přeskočit, rozdílné se zeptat / v neinteraktivním režimu selhat); porovnání času s tolerancí (výchozí 2 s, nastavitelné); žádné implicitní přepsání; source==dest a target uvnitř source tree odmítnout. Stejná pravidla pro GUI, CLI (`--on-collision`) i MCP. | Race vytvoření cíle, file/dir mismatch, collision policy, self-copy. |
| FC-FS-03 | Stream copy do unikátního staging souboru na cílovém filesystemu; validace zdroje a integrity, fsync a bezpečný publish; u overwrite zachovat původní cíl až do commit. Disk free preflight, ošetření ENOSPC během zápisu, odpojení zařízení, změny zdroje/oprávnění. | Fault injection před/po fsync, rename, disk full, short write, disconnect, mutable source. |
| FC-FS-04 | Move stejný FS rename s bezpečnou collision policy; cross-FS copy→ověřený commit→teprve poté odstranění původního souboru; partial/recovery state, žádná ztráta dat. | EXDEV, pád mezi commit a unlink, změněný zdroj, cancel. |
| FC-FS-05 | Symlink bez implicitního následování při rekurzi (NÁVRH); detekce cyklů; odmítnout nebezpečné special files; zachování relevantních metadat dle schválené policy. | Cyclic symlink, dangling links, FIFO/device, permission, timestamp. |
| FC-FS-06 | Koš přes platformní capability `trash`; v1 Linux/XDG trash policy včetně mountů; při nedostupném koši nesmazat natrvalo bez samostatného souhlasu. Permanent delete explicitní a nevratný, potvrzení. | Home i jiný mount, trash failure, confirmation, cancel a přesný partial report. |
| FC-FS-07 | Crash journal pro vícekrokové změny; konzervativní recovery bez automatického přepsání cizích změn, zachování dat, idempotentní re-entry. | Kill procesu v každém checkpointu, restart dvakrát, external conflict. |
| FC-FS-08 | Bezpečná souběžnost: omezit workery, koordinovat konfliktní operace, neblokovat UI, stale plan revalidate; report per item. | Dvě operace na překrývajících se cestách, cancel, queue ordering, no deadlock. |
| FC-FS-09 | **Přímý zápis (bez záruk)** pro nouzi (plný disk): kopie/přepis rovnou do cíle bez stagingu, trvalé smazání bez journalu; jen výslovnou volbou člověka v dialogu, který ukáže volné vs. potřebné místo a riziko; nikdy automaticky, nikdy pro MCP/automatizaci/sandbox; viditelné označení „bez záruk“ a záznam v logu; po přerušení úklid nedokončeného nového souboru (best effort), u přepisu výslovně „data mohou být poškozená“. V `--safe-mode` dostupné a nabízené už při nedostatku místa. | Plný disk (omezený FS): bezpečná cesta odmítne s čísly, přímá projde; MCP/sandbox odmítnuto; přerušení přímého zápisu; log. |
| FC-FS-10 | **Popředí / pozadí / fronta:** operace nikdy neběží ve vlákně UI; popředí = okno průběhu (rychlost, ETA, soubor) s Zrušit / Pozastavit / Do pozadí; pozadí = fronta (jako F2 v TC) s indikátorem a panelem fronty (pozastavit, pokračovat, zrušit, pořadí, do popředí). Fronta běží postupně; „spustit hned“ paralelně max. do 2 I/O workerů (ECO); operace s překrývajícími se cestami nikdy souběžně (FC-FS-08). Dotaz operace na pozadí ji převede do čekání na rozhodnutí a ostatní běží dál. Pozastavení na bezpečném checkpointu (stav `Paused`). Ukončení aplikace s běžícími operacemi se ptá; po pádu journal. CLI čeká na dokončení, MCP dostává handle (FC-MCP-02). Backlog: omezení rychlosti operací na pozadí. | Pozadí vrací handle hned; fronta postupně; konfliktní operace serializované; rozhodnutí na pozadí neblokuje jiné operace; pozastavení/pokračování/zrušení ve frontě i za běhu; obnovení panelů po dokončení. |
| FC-FILE-01 | `file.read`: čtení obsahu po rozsazích s limitem na volání, streamovaně (bez načtení souboru do RAM), i z archivů; sdílí engine s interním viewerem; `text` jen pro validní UTF-8 (žádná lossy konverze), jinak `bytes`. | Rozsahy, EOF, >RAM soubor, binární/nevalidní UTF-8, položka v (vnořeném) archivu, roots, sandbox (čte merged view). |
| FC-FILE-02 | `file.write` a streamovaná varianta `write_begin/chunk/commit/abort`: vytvoření nebo přepis jen explicitně (`create`/`overwrite`), volitelná optimistická kontrola `expected` fingerprintu, staging + fsync + atomický publish (FC-FS-03), žádné implicitní vytváření rodičovských adresářů; v sandboxu zápis do overlay s rezervací kvóty; zápis do archivu `Unsupported`, kromě lokálního ZIPu se zapnutým zápisem (D-27). | Create/overwrite/kolize, expected mismatch, kill během chunků a commitu, ENOSPC, kvóta, osiřelý handle, roots/prefix sibling, symlink v cestě, JSON limity FC-SEC-05. |
| FC-FILE-03 | `file.stat`: metadata jedné položky (`Entry`) včetně Unknown/Error polí, i v archivu a sandboxu. | Soubor, adresář, symlink, chybějící, nepřístupný, archiv, tombstone v sandboxu. |
| FC-FILE-04 | `file.find`: hledání podle jména/masky s omezením počtu, hloubky a času, stránkováno; archivy jen na vyžádání; bez fulltextu v obsahu (případně backlog). | Maska, rekurze, limity, zrušení, archivy, cykly symlinků, roots. |

### 6.1 Stavový automat operace (FC-FS-01/03/04/07/08)

```text
Queued -> Planning -> [WaitingDecision -> Planning] -> Ready -> Running
Running -> [WaitingDecision -> Running (revalidate)] -> Committing -> Completed
Queued/Planning/WaitingDecision/Ready/Running -> Cancelling -> Cancelled | Partial
Committing -> Completed | Partial | RecoveryRequired
Planning/Ready/Running -> Failed | Partial | RecoveryRequired
RecoveryRequired -> Recovering -> Completed | Partial | Failed | RecoveryRequired
```

NÁVRH: `Cancelling` po safe checkpointu, commit point nelze předstírat jako zrušený; rušení během Committing se projeví před další položkou. `Completed` = plán dokončen včetně explicitně skipped items; `Cancelled` = bez dokončených mutací, `Partial` = některé mutace již commitnuté nebo bezpečně zachované duplicity, `Failed` = žádná commitnutá mutace a bez nejistého stavu. `RecoveryRequired` = nejistá/incomplete durable transakce. Stavový diagram je minimální; všechny přesné povolené hrany (včetně cancel/error při planning a waiting) formalizovat FC.00 a testovat každou hranu i zakázané přechody. Per-item fáze planned/staged/verified/published/source-removed a journal před nevratnou změnou. Atomický commit souboru není atomický commit celého stromu. Nikdy neslibovat rollback nevratného delete; přerušení nesmí poškodit zbývající data.

## 7. Pack / Unpack a Multi-Rename

| ID | Požadavek | Akceptace |
|---|---|---|
| FC-PACK-01 | Alt+F5 pack do ZIP/TAR.GZ, Alt+F9 unpack; background job, progress/cancel; formát a cíl explicitní, stage + commit; kolize a VFS bezpečnostní pravidla. | Oba formáty roundtrip, cancellation, ENOSPC, hostile extraction, preserved target. |
| FC-REN-01 | Ctrl+M live preview, masky `[N]`, `[N1-5]`, `[E]`, `[C]`, datum; find/replace literal i regex, case conversion, vlastní implementace masek (craft-naming nepoužit, D-01); preview bez I/O mutací. | Masky, počítadlo, regex valid/invalid, Unicode, non-UTF8 policy, deterministické pořadí. |
| FC-REN-02 | Předem detekovat kolize výsledných názvů, s neoznačenými soubory, nevalidní názvy a stale plán; safe dvoufázový rename přes unikátní temp jména, cykly a swap a↔b; journal a recovery/rollback při chybě. | 2/3-way cycle, case-only, external interference, kill at each phase, rollback conflict. |

NÁVRH: `[N]` stem bez poslední přípony, `[E]` přípona bez tečky, `[N1-5]` inkluzivní 1-based Unicode scalar range pro validní UTF-8, `[C]` od 1 s konfigurovatelným startem/krokem/padding, `[YMD]` datum z explicitního zdroje a fixní timestamp pro preview i apply. Dotfiles a chybějící přípona definovat testy; pro nevalidní UTF-8 odmítnout transformace, které by měnily bajty lossy, umožnit bezpečnou byte-preserving variantu. Regex omezená velikost patternu/výstupu/práce; zákaz separatorů, NUL, `.` a `..` ve výsledném leaf. Schválit syntaxi a výchozí transformace. Rename state: Draft→PreviewValidated→Revalidated→Phase1Temp→Phase2Final→Completed; při chybě Rollback→RolledBack nebo RecoveryRequired; při stale před mutací návrat do Draft. Konflikt při rollbacku nepřepisovat; recovery journal eviduje mapu originál/temp/final a identity.

## 8. Smart Open, viewer a editor

| ID | Požadavek | Akceptace |
|---|---|---|
| FC-OPEN-01 | Enter/doubleclick Smart Open dle objektu (tabulka níže), MIME/extension/header/atributy; ELF identifikovat hlavičkou, ne příponou; explicitní launch, ne při výběru nebo preview. | Fixture pro každý typ v tabulce, fake ELF, executable bit, malformed header. |
| FC-OPEN-02 | Systémové asociace přes platformní capability; v1 Linux MIME/XDG, např. xdg-open; uživatelská asociace před systémovou podle přípony/MIME/masky; Open With/Always Open With/editor asociací/list/set/remove/reset. | Precedence, persistence, missing program, reset, invalid config. |
| FC-OPEN-03 | Neblokující launch s argv bez shellové interpolace, raw cesty s mezerami, Unicode a non-UTF8, respektovat executable bit a oprávnění, validní interpreter, AppImage; žádný auto chmod, žádná eskalace. | Argument injection, fake command, permission errors, exact argv, no spawn from preview. |
| FC-OPEN-04 | VFS executable nikdy nespouštět, ani přes Open With; běžný dokument jen po kontrolované extrakci požadované položky do soukromého temp adresáře; explicitní lifetime cleanup, žádné nebezpečné auto write-back. | VFS launch denial, one-item extraction, symlink escape, temp budget/cleanup. |
| FC-OPEN-05 | CLI/MCP execution/externí otevření/edit default deny; samostatná explicitní launch capability nezávislá na read/write, omezit konkrétní programy/argv a session; uživatelské asociace nesmí obcházet policy. | CLI/MCP denial včetně indirect file.open, file.edit, association.set; allowlist pozitivní test. |
| FC-VWR-01 | F3 vždy interní viewer nezávisle na asociaci; velké soubory streamovat/okna, bez načtení celého do RAM; text/binary/encoding, hex fallback (NÁVRH); Quick View sdílí omezený viewer engine. | >RAM file, binary, invalid encoding, offsets, cancel, preview untrusted. |
| FC-VWR-02 | F4 nakonfigurovaný externí editor, bezpečné argv a čitelné chyby; read-only archive dokument bez implicitní editace archivu (NÁVRH: odmítnout F4 v archive VFS a nabídnout explicitní extract). | Editor configured/missing, archive policy, launch permissions. |

| Typ objektu | Smart Open výchozí akce |
|---|---|
| Adresář | navigace |
| ZIP/TAR/TAR.GZ | archive VFS |
| Spustitelný ELF | spustit přímo s oprávněním |
| Spustitelný skript | spustit podle platného interpretu |
| AppImage | spustit s potřebnými oprávněními |
| PNG/JPEG/GIF/WebP/BMP/SVG | systémový image viewer |
| MP3/WAV/FLAC/OGG/AAC | systémový audio player |
| MP4/MKV/AVI/WebM/MOV | systémový video player |
| PDF | systémový PDF viewer |
| TXT/MD/JSON/zdrojové soubory | asociovaná aplikace |
| HTML | webový prohlížeč |
| Kancelářské dokumenty | asociovaná kancelářská aplikace |
| Neznámý typ | Open With |

NÁVRH precedence: dir/archive navigation a bezpečnostní invarianty jsou neobejitelné; explicitní Open With pro běžný soubor, uživatelská pravidla v definovaném pořadí (první match), pak systémové MIME/XDG. FileCraft nikdy nepoužije `sh -c` ke konstrukci příkazu; launch skriptu přes validní OS shebang/interpreter bez shellové interpolace FileCraftu. Shell jako uživatelský program v automatizaci není povolený implicitně. External process není sandboxován jen tím, že FileCraft ověřil cestu; vyžaduje oddělenou důvěru/capability. Detekce typu čte jen bounded prefix, náhled neaktivuje externí programy ani externí zdroje SVG/HTML.

## 9. Nastavení, témata, ergonomie

| ID | Požadavek | Akceptace |
|---|---|---|
| FC-SET-01 | Ctrl+D bookmarky včetně archive paths; list/add/remove/edit/open; settings a crash-safe atomic save (atomický zápis převzatý z craft-atomic, §1.2.3; vlastní settings store). | Non-UTF8 bookmark, nested archive, missing target, crash, migration. |
| FC-SET-02 | Obnova relace/tabů, splitter, sort/filter/view, keymap, theme/association; schema version, bezpečný fallback při corruption; nespustit operace nebo programy pouhou obnovou. | Roundtrip, invalid/old config, interrupted write, missing mount. |
| FC-SET-03 | XDG logy s rotací; lokální bounded diagnostika, bez raw citlivého obsahu a automatického odesílání; oddělit stdout protokolu od stderr/logů. | Rotation cap, permissions, stdout čisté, corrupted log path. |
| FC-THM-01 | Datově definovaná Light, Dark, System (pokud dostupné), Classic Commander a High Contrast témata ve vlastním tokenovém modelu (D-01); žádné rozptýlené hardcoded UI barvy. | Každé téma, system change/fallback, kontrast, audit palette. |
| FC-THM-02 | Theme editor: pozadí aplikace/panelů, active/inactive, cursor/selected, text/dir/filetype, buttons/menu/dialog/toolbar, error/progress, font/size/density, icon size, borders/radius. | Každá skupina tokenů mění cílový prvek; DPI a layout. |
| FC-THM-03 | Live preview, clone existing, import/export, reset, validate, safe fallback, atomic persistence. | Invalid theme, roundtrip, live no restart, crash, no network fetch. |
| FC-UX-01 | Editovatelný address bar, breadcrumbs, quick search psaním názvu, context menu, configurable toolbar, funkční lišta F3–F8. | Každý prvek, keyboard access, invalid address, menu command parity. |
| FC-UX-02 | Status: count files/dirs/selected a size, free/total disk, seznam mount points, copy name/full path to clipboard. | Mount/unmount, unknown size, raw path display, clipboard errors. |
| FC-UX-03 | Výběr klávesnicí, myší a maskami, invert; hidden files, refresh; vlastní keymap plně konfigurovatelný, detekce konfliktů, per context. | Každá default zkratka, remap, konflikt, keyboard-only, selection masks. |
| FC-UX-04 | X11/Wayland backend volitelný, event-driven vyzobaný egui + vlastní host winit/glow (D-02–D-05), smoke na obou, UI fallback při nedostupném backendu s jasnou chybou. | Skutečné X11 a Wayland runs, backend selection, resize, DPI. |
| FC-UX-06 | Renderer podle přepínačů `filecraft` (D-17): `--gui` (výchozí: GL, při selhání vytvoření kontextu CPU), `--hw` (jen GL, jinak srozumitelná chyba a nenulový exit), `--soft` (skutečný CPU renderer), `--safe-mode` (CPU renderer + bezpečná výchozí konfigurace, FC-UX-07); odpovídající nastavení v konfiguraci, přepínač má přednost; aktivní renderer viditelný v UI a logu. Binárka nelinkuje `libEGL`/`libGL` (dynamické načtení), start bez Mesa/GPU ovladače musí fungovat. CPU renderer je plnohodnotný: vlastní výkonový budget na N4020, stejné UI suites; deterministický výstup slouží pro vizuální regresi. | Start bez `libEGL`/`libGL` v systému, s nefunkčním GL (např. falešný ICD, `LIBGL_ALWAYS_SOFTWARE`/chybějící driver), vynucené `--soft`/`--hw`, `--hw` bez GL = chyba, fallback hláška; X11 i Wayland; frame time/idle CPU v CPU režimu; pixelové snapshoty. |
| FC-UX-07 | `--safe-mode` (NÁVRH): CPU renderer; výchozí téma, keymap a layout místo uživatelských; bez obnovy relace a bez automatického otevírání tabů/sandboxů; uživatelské asociace a externí spouštění vypnuté (jen interní viewer); thumbnaily a náhledy médií vypnuté; uživatelská konfigurace se čte jen pro diagnostiku a **nepřepisuje se**; zřetelný banner „Safe mode“; podrobnější lokální log. | Start s poškozenou konfigurací, bez GL, bez Mesa; žádný zápis do konfigurace; žádný spawn; banner; návrat do běžného režimu dalším startem. |
| FC-UX-05 | Drag-and-drop ven do jiných linuxových oken není součástí v1.0; TODO, žádná falešná funkčnost. | Scope audit, žádný misleading UI affordance. |

Platí pro Linux backend `filecraft-platform`; Windows/macOS umístění TODO (D-10). NÁVRH XDG: config v `$XDG_CONFIG_HOME/filecraft` (fallback `~/.config/filecraft`), recovery/logy v `$XDG_STATE_HOME/filecraft`, cache v `$XDG_CACHE_HOME/filecraft`; logs 16 MiB × 3 files, local-only. Journal nesmí být v cache. Nastavení ukládat bez ztráty neznámých údajů podle schválené migrační policy; poškozený originál zachovat pro diagnostiku, ne automaticky přepsat.

## 10. Bezpečnost a automation policy

| ID | Požadavek / navržený kontrakt | Akceptace |
|---|---|---|
| FC-SEC-01 | *(bude nahrazeno ADDONem Access Policy, D-31)* CLI/MCP `--automation-read-root`, `--automation-write-root` explicitně; MCP bez obou odmítne start, žádné implicitní `/` ani inherit GUI práv. Omezit inspect, listing, metadata, paths, bookmarks, jobs, archive container a temp data; pro move vyžadovat read+write source a write dest. | Missing roots, outside root, prefix sibling, write-only read, state leak, batch bypass. |
| FC-SEC-02 | Ověření a I/O vůči stabilním directory fd/capabilities; nepoužívat check canonicalize→open path jako jedinou ochranu. Capability `fd_relative_open` (§1.3); NÁVRH Linux openat2 s RESOLVE_BENEATH/NO_MAGICLINKS a přiměřenou no-symlink politikou; bezpečný fd-relative fallback nebo fail closed. Revalidace identity pro změny, atomické no-clobber dle možností FS; explicitně dokumentovat hranice záruk při hostile souběžných mutacích. | Symlink swap, parent rename, symlink/magic link escape, mount change, TOCTOU stress. |
| FC-SEC-03 | Archive path traversal/hostile budgets (FC-VFS-03), žádný unsafe shell, oddělená execution capability (FC-OPEN-05), no privilege escalation. | Pozitivní i negativní test každého invariantu, indirect command aliases. |
| FC-SEC-04 | Automation scope je odvozen ze serverové konfigurace, nikoli z payloadu; scoped session, žádné libovolné přepínání do desktop session. GUI attach jen explicitně povolený lokální kanál s autentizací a stejnými roots. | Spoofed context, session confusion, attach unauthorized, list/inspect redaction. |
| FC-SEC-05 | Omezit command JSON velikost/depth, batch, queue, event buffers a response pagination; fail closed, žádné paniky nebo neomezené resource usage. | Fuzz schema, huge batch, deep JSON, queue saturation, malformed protocol. |

Root policy se aplikuje na skutečné operace včetně dočasných souborů, recovery, external launch a archive extrakce, nikoli pouze na vstupní text. NÁVRH: serverem řízené privátní staging/cache výjimky pouze pod vlastním adresářem bez uživatelsky ovládaných cest; žádné zpřístupnění interních rootů MCP. Destruktivní operace používají explicitní policy/confirmation; žádný nebezpečný default. Read root neznamená právo spustit, write root neznamená obecný read. Read/write překryv a handling GUI attach (vlastní lokální kanál po vzoru WordCraft control protokolu: autentizace tokenem, stejné roots) ověřit FC.00. Přímý CLI v interaktivním lidském režimu vs. automation režimu vyžaduje explicitní pravidla; žádné oslabení automation roots přes CLI.

## 11. Centrální katalog příkazů a protokol

| ID | Požadavek | Akceptace |
|---|---|---|
| FC-CMD-01 | Registry s ID, schema params/results, scope (read/write/launch/UI), validation, preconditions, handler, errors, keymap metadata; jediný zdroj pro list_commands. Každý příkaz samostatně otestovat. | Unique IDs, schema parity, all commands happy/error/policy, no bypass by GUI. |
| FC-CLI-01 | Standalone neinteraktivní `filecraft-cli` s run --cmd, script/batch, inspect JSON, list-commands, documented exit codes; headless session. MCP je samostatná binárka `filecraft-mcp` (D-17). | CLI args, JSON, command parity, exit codes, batch errors. |
| FC-MCP-01 | Stdio MCP standard dle ověřené verze, tools list_commands, execute, batch, inspect_state a navigace/souborové operace přes registry; vlastní automation adapter dle konvencí WordCraftu (D-01). | Initialize, negotiate, tools list/call, errors, stdout, protocol tests. |
| FC-MCP-02 | Async operation handles, status/cancel, bounded pagination; batch ordered, explicit error policy, no implied transactional rollback. | Pending→terminal, batch fail/continue, cancel, malformed calls. |
| FC-MCP-03 | **Archivy přes MCP jako v MC/Total Commanderu:** `nav.list`, `nav.goto`, `file.stat`, `file.read`, `file.find` přijímají `Location::Archive` včetně vnoření (ZIP/TAR/TAR.GZ); `file.copy` a `archive.unpack` z archivu ven (do sandboxu = do overlay s kvótou); `archive.pack` pro vytvoření. Zápis dovnitř archivu, rename/delete v archivu → `Unsupported` s nápovědou (FC-VFS-04), kromě lokálního ZIPu se zapnutým zápisem — tam stejná práva jako člověk (D-27). Platí archivové budgety FC-VFS-03 a roots FC-SEC-01 pro kontejner i výstup. | Reálný MCP klient: listing, vnořený archiv, čtení položky po rozsazích, kopie ven, odmítnutí zápisu dovnitř, archive bomb a traversal přes MCP, sandbox + kvóta. |
| FC-MCP-04 | **Hromadné přejmenování přes MCP:** `rename.preview` (výběr/maska položek, pravidla masek `[N]`, `[N1-5]`, `[E]`, `[C]`, datum, find/replace literal/regex, case) vrací plán s tokenem, výslednými jmény, kolizemi a chybami bez jakékoli mutace; `rename.apply` přijme jen platný token (stale plán → `StalePlan`); bezpečný dvoufázový rename a journal dle FC-REN-02; v sandboxu jen metadatová změna overlay. | Preview bez mutace, apply s tokenem, stale token, kolize, cyklus a↔b, regex limity, v sandboxu i LIVE, kill během apply. |

### 11.1 Navržený katalog v1.0

Všechny níže uvedené ID mají individuální automatizované testy `AT-CMD-<ID>`, nejméně validní a nevalidní parametry, stavové preconditions a oprávnění. Parametry v tabulce jsou návrh tvarů, nikoli existující Rust API. UI-only příkazy mají schema a vracejí `UnsupportedContext` v headless režimu místo simulované úspěšnosti. `target` = explicitní panel/tab nebo stabilní entry IDs s generation; automatizace nepřebírá neurčitý aktivní panel jiné session. Typy raw path dle FC-MOD-01.

| Command IDs (oddělené čárkou jsou jednotlivé příkazy) | Parametry / výsledek | Scope / default shortcut |
|---|---|---|
| `panel.focus`, `panel.swap`, `panel.resize`, `panel.reset_split`, `panel.maximize`, `panel.restore`, `panel.sync_set` | panel, ratio, enabled/paired roots dle akce | session/UI; Tab přepíná focus (NÁVRH) |
| `tab.open`, `tab.close`, `tab.activate`, `tab.reorder` | panel, tab, location/index | session + read pro open |
| `nav.goto`, `nav.enter`, `nav.parent`, `nav.back`, `nav.forward`, `nav.refresh` | target, location/entry | read; Enter je `file.open` dispatcher, Backspace parent (NÁVRH) |
| `nav.mounts`, `nav.mount_open`, `nav.list` | target, page token, mount | read, scoped metadata |
| `selection.set`, `selection.toggle`, `selection.all`, `selection.clear`, `selection.invert`, `selection.mask`, `cursor.move`, `cursor.set` | target, IDs/mask/direction | session; Insert/Space (NÁVRH) |
| `view.mode_set`, `view.sort_set`, `view.filter_set`, `view.hidden_set`, `view.columns_set`, `view.density_set`, `view.colors_set`, `view.quick_search` | target, mode/config/query | session |
| `tree.children` | location, hidden?, limit? | podadresáře jednoho umístění pro režim Tree (FC-VIEW-01): jen skutečné adresáře (symlink není uzel), přirozené řazení, `truncated` při oříznutí | read |
| `file.copy`, `file.move`, `file.rename`, `file.mkdir`, `file.trash`, `file.delete` | source/target/dest/policy/confirmation, job ID | write (+read dle operace); F5/F6/F6/F7/F8/Shift+F8 |
| `operation.list`, `operation.status`, `operation.cancel`, `operation.pause`, `operation.resume`, `operation.set_mode`, `operation.reorder`, `operation.resolve_collision`, `operation.recover` | job, decision, mode `foreground`/`background`, queue index, item/page | scoped jobs; recover/mutation write |
| `archive.pack`, `archive.unpack` | sources/container, dest, format/policy | read+write; Alt+F5/Alt+F9 |
| `rename.preview`, `rename.apply` | selection, mask/rules, plan token | read / write; Ctrl+M otevře dialog |
| `nav.goto {cursor?}`, `nav.enter {into?}` | name, target | D-39: Alt+I (druhý panel na stejné místo, kurzor na stejném jménu), Alt+O (adresář/archiv pod kurzorem v panelu `into`, zdroj zůstává; obyčejný soubor = `invalid_params`) |
| `bookmark.list`, `bookmark.add`, `bookmark.edit`, `bookmark.remove`, `bookmark.open` | id, label, location **nebo** git `{url, ca_file?, rev?}` (D-39) | scoped session/config; Ctrl+B přidat, Ctrl+D seznam podle názvu (`kind` path/git); Git bookmark se otevře přes `git.mount`, otevřený mount stejné adresy se použije znovu bez spojení; v omezené relaci, sandboxu a automatizaci je Git bookmark skrytý nebo `policy_denied` |
| `file.read` | location (i v archivu), offset, length (NÁVRH max 1 MiB na volání), format `text` (UTF-8, odmítne nevalidní místo lossy) / `bytes` (base64) → data, eof, total_size, generation | read |
| `file.write` | location, content (NÁVRH inline max 1 MiB, `text`/`bytes`), mode `create` (selže, existuje-li) / `overwrite` (s volitelným `expected` fingerprintem proti souběžné změně) → entry | write; staging + atomický publish (FC-FS-03); v sandboxu overlay + kvóta; do archivu `Unsupported` |
| `file.write_begin`, `file.write_chunk`, `file.write_commit`, `file.write_abort` | location, mode, expected? / handle, offset?, text nebo bytes_hex (max 1 MiB, sekvenčně) / handle | write; velké soubory streamovaně, rezervace kvóty po blocích, nedokončený handle se po timeoutu nebo pádu uklidí |
| `file.stat` | location (i v archivu) → `Entry` (FC-MOD-02) | read |
| `file.find` | root, maska/glob jména, recursive, include_archives (výchozí ne), max_depth, page → stránkované výsledky | read; omezení počtu položek, hloubky a času; bez hledání v obsahu |
| `file.open`, `file.open_with`, `file.execute`, `file.view`, `file.edit` | entry, application id/argv template, offset as applicable | read; launch capability pro všechny externí akce; Enter/F3/F4 |
| `shell.open` | target, terminal | launch (D-39): Ctrl+O; v TUI `$SHELL` (jinak `/bin/sh`) v popředí v adresáři panelu, `exit` = návrat bez pauzy; v GUI terminál (`terminal.program`, `$TERMINAL`, nebo první známý); jen lokální adresář, ne archiv/Git, ne Change Review; omezená relace, sandbox a automatizace `policy_denied` |
| `serve.start` / `serve.stop` / `serve.status` | target, share?, live?, port?, new_key?, confirm? | owner (D-55): lokální web server nad adresářem panelu; druhé spuštění `already_exists`, zastavení bez serveru `not_found`; archiv a Git mount se servírují z dočasné kopie v cache (bez live reload, smaže se se zastavením), nad 300 MB jen s `confirm` (`needs_confirm` v odpovědi), velikost + 1 MB nad volné místo = `insufficient_space`; sandbox `unsupported_context` |
| `association.list`, `association.set`, `association.remove`, `association.reset` | rule ID, match, app/argv template | scoped config; změna launch policy nikoli přes association API |
| `viewer.read`, `viewer.close`, `viewer.mode_set`, `viewer.goto` | viewer id, range/mode | read / session |
| `theme.list`, `theme.get`, `theme.apply`, `theme.preview`, `theme.clone`, `theme.set_token`, `theme.import`, `theme.export`, `theme.reset` | theme ID/data/path | config; read/write pro file I/O |
| `settings.get`, `settings.set`, `settings.reset`, `session.restore`, `session.save` | allowed config, version | scoped config; no arbitrary filesystem path |
| `keymap.list`, `keymap.bind`, `keymap.unbind`, `keymap.reset` | context, shortcut, command | config; no security policy changes |
| `clipboard.copy_name`, `clipboard.copy_path`, `toolbar.configure`, `ui.dialog_open`, `ui.dialog_close` | entry, toolbar spec/dialog kind | UI; clipboard scoped |

F6 UI: jeden vybraný soubor může nabídnout rename nebo move; explicitní cílová cesta a operation action, nesmí svévolně odhadovat. GUI dialogy slouží k přípravě parametrů příkazů, nesmějí mít vlastní filesystem logiku. Rozšíření katalogu při FC.00 je povoleno pro pokrytí všech požadavků, nikoli pro scope creep.

### 11.2 CLI a MCP – příklady navrhovaného rozhraní

```bash
filecraft-cli list-commands
filecraft-cli --automation-read-root /tmp/fc-in --automation-write-root /tmp/fc-out inspect
filecraft-cli --automation-read-root /tmp/fc-in --automation-write-root /tmp/fc-out run --cmd 'nav.goto={"target":"left","location":{"kind":"local","path":"/tmp/fc-in"}}'
filecraft-cli --automation-read-root /tmp/fc-in --automation-write-root /tmp/fc-out run --script job.json
filecraft-mcp --automation-read-root /tmp/fc-in --automation-write-root /tmp/fc-out
```

NÁVRH JSON: local `path` pouze pro validní UTF-8; alternativně `path_bytes_hex`, právě jedna reprezentace. Archive `{kind:"archive",container:<Location>,entry_bytes_hex:"..."}`. Command `{schema:1,request_id:"r1",command:"nav.goto",params:{...}}`; result `{schema:1,request_id:"r1",status:"ok|accepted|error",data:{...},error:{...}}` s mutually exclusive fields. Async accepted obsahuje operation ID; state/inspect paginovaný, nečte neomezený listing. CLI `run` default čeká na terminal job (NÁVRH), batch ordered stop-on-error default; optional continue explicit. Exit codes NÁVRH: 0 success, 1 operational failure, 2 usage/schema, 3 policy denial, 4 partial/cancelled/recovery-required. MCP tool error rozlišit od JSON-RPC protocol error; stdio stdout jen protocol. `list_commands` vrací schema a dostupnost dle contextu; UI-only příkazy jasně označit. Jediný network listener je lokální web server D-55, spouštěný jen uživatelem.

## 12. Performance & ECO Engineering

| ID | Požadavek | Akceptace |
|---|---|---|
| FC-ECO-01 | N4020 class, event-driven GUI a žádný zbytečný polling či permanentní idle CPU; žádný disk I/O na UI threadu. | Idle CPU/wakeup měření, zablokovaný disk, input latency. |
| FC-ECO-02 | Progressive 100k/1M listing, filtrování a řazení výpisů nad 5000 položek ve workeru (desktop; panel do té doby drží poslední hotové pořadí, výběr a filtr jsou přesné hned, událost `view` = nové pořadí, `sorting` v `session.inspect`), virtualizace, lazy metadata, visible priority, cancel a bounded workers/caches; stream files >RAM. | Scale benchmark a RSS, cancellation, widget count, queue limits. |
| FC-ECO-03 | Před implementací schválit měřitelné cíle a referenční benchmarky; skutečné měření, ne odhady. | Reprodukovatelný harness, raw výsledky, HW/OS/FS/backend a PASS/FAIL. |

**NÁVRH počátečních cílů**, k odsouhlasení v FC.00 (nikoliv naměřené hodnoty):

| Metrika | Cíl / podmínky |
|---|---|
| Idle CPU | ≤1 % jednoho logického jádra v 60s ustáleném idle, bez thumbnail jobs; měřit wakeups a RSS |
| Cold start | ≤2 s po první interaktivní frame na N4020/SSD, local empty/small dir |
| Input latency | p95 ≤50 ms od vstupu k frame s reakcí při aktivním listingu/queue, ne čekání na disk |
| Listing | první viditelné položky p95 ≤300 ms u warm local 100k fixture; 1M nezablokuje UI, report full listing time a sort time zvlášť |
| RAM | idle RSS ≤150 MiB (bez volitelných velkých fontových assetů); 100k listing RSS ≤300 MiB, 1M ≤600 MiB nebo bounded paging; ověřit realistické model/storage overhead |
| Cache a workers | thumbnails 32 MiB CPU + 32 MiB GPU, viewer window cache 8 MiB, max 2 I/O workers a 1 thumbnail worker ECO; měřit skutečné limity |
| Copy | soubor >RAM, buffer ≤4 MiB na job; throughput ≥75 % referenčního lokálního cp ve shodném durable režimu; report I/O a fsync odděleně |
| Cancellation | p95 ≤250 ms na safe checkpoint u normálního lokálního I/O; blokující kernel syscall a neodpojitelný commit explicitně reportovat, ne slibovat hard deadline |

Benchmark fixtures: 1k/100k/1M položek, cold/warm, short/long/non-UTF8 names, HDD/SSD pokud dostupné, tmpfs jen pro CPU baseline; sparse i skutečně alokované >RAM file, nested archives, rapid key navigation, resize, thumbnails, concurrent copy, X11/Wayland. Uvést CPU, RAM, filesystem, kernel, build flags, font profile, warmup, opakování, p50/p95/max, failures a měřicí metodiku. N4020 skutečný benchmark je release gate; pokud není hardware, označit BLOCKED a uvést náhradní měření bez vydávání za N4020.

## 13. TDD, testovací matice a release gates

| ID | Požadavek | Akceptace |
|---|---|---|
| FC-QA-01 | 100 % funkčních požadavků → automatizované akceptační testy, 100 % public commands, 100 % definovaných hran kritických automatů; bezpečnost positive+negative; line/branch coverage měřit, není náhrada. | Traceability validator odmítne missing test mapping, report coverage a test results. |
| FC-QA-02 | TDD red→green→refactor, vlastní test harness (craft-testkit nepoužit, D-01); regression pro každou chybu, žádné oslabování/odstranění testů kvůli PASS. | CI gate, evidence RED/GREEN, regression IDs. |
| FC-QA-03 | GUI headless pokud fork umožňuje, simulated keyboard/mouse, layout resolution/DPI, visual regression kde proveditelné, Light/Dark/Custom, reálné X11/Wayland smoke, resize/splitter, keyboard-only. | Spustitelné UI suites a raw report pro každý scénář; nepodporované NOT RUN/BLOCKED. |
| FC-QA-04 | Hostile/fuzz a fault injection (seeds, corpus, bounded runs), recovery a katastrofické scénáře; hermetické fixtures mimo skutečná uživatelská data. | Fuzz run report, replay seeds, fault checkpoints, subprocess kill tests. |
| FC-QA-05 | Každá etapa: implementace, runnable tests, SPEC/ROADMAP/REPORT, benchmarky, známé problémy; fmt/clippy/debug+release tests a kompatibilní features. | Gate kontrola artefaktů a skutečných výsledků; FAIL/BLOCKED nikdy PASS. |

### 13.1 Matice povinných oblastí (rozšíření původního zadání)

| Oblast | Minimální suites / vazba na požadavky |
|---|---|
| Core/Commands | FC-ARC, FC-MOD, FC-CMD; každý příkaz a všechny stavové hrany |
| Filesystem/Copy/Move | FC-FS, FC-SEC; symlinks, permission, raw paths, collisions, cancel |
| VFS/Pack | FC-VFS, FC-PACK; nested, corrupt, hostile, traversal |
| Multi-Rename | FC-REN; regex, collisions, cycles, rollback |
| File Associations/Viewer | FC-OPEN, FC-VWR; MIME/ELF, injection, big files, binary/encoding |
| Panels/Layout/View Modes | FC-PNL, FC-VIEW; independence, virtualized layout, resize/max/split |
| Themes/Keymap/Settings | FC-THM, FC-UX-03, FC-SET; live/import/export/conflicts/atomic/migrate |
| CLI/MCP | FC-CLI, FC-MCP, FC-SEC, FC-FILE; protocol, catalog, roots, session isolation, exit codes, obsahové API, archivy (FC-MCP-03), hromadné přejmenování (FC-MCP-04) |
| SandboxFS | FC-SB-01–10: SB-T01–SB-T10 (CoW, journal recovery s kill testy, no-exec, kvóta/ENOSPC, diff, commit/discard/konflikt/recovery, reálný MCP stdio klient, hostile cesty/TOCTOU/archivy, platformní rozdíly, velké soubory) |
| Change Review | FC-SBCR-01–09: SB-CR-T01–SB-CR-T09 (read-only policy, sync navigace, diff a počty mimo viewport, journal vs. diff, viewer bez exekuce, stale validace a závod s agentem, commit/discard celku, obnova relace, GL/CPU parita, High Contrast, ECO) |
| GUI | FC-QA-03, FC-UX, FC-PNL, FC-VIEW, FC-THM; reálné interakce, dialogs, visual regression |
| Performance | FC-ECO; CPU/RAM/latency/large directories |
| Security/Recovery | FC-SEC, FC-FS-07, FC-REN-02, FC-SET; negative+positive, crash/restart |

### 13.2 Povinné katastrofické testy

| Scénář | Test suite |
|---|---|
| Disk plný při copy, odpojení externího disku, zdroj změněn, oprávnění změněno | AT-FC-FS-03/04 |
| Pád při config write, pád při hromadném rename | AT-FC-SET-01/02, AT-FC-REN-02 |
| Cyklické symlinky, ZIP/TAR bomb, traversal, symlink escape | AT-FC-FS-05, AT-FC-VFS-03, AT-FC-SEC-02 |
| Nevalidní UTF-8, 100k/1M položek, file > RAM, souběžné externí změny | AT-FC-MOD-01, AT-FC-PNL-05, AT-FC-ECO-02, AT-FC-VWR-01 |
| Škodlivé asociace/argv, MCP root escape, TOCTOU | AT-FC-OPEN-03/05, AT-FC-SEC-01/02/04 |
| Neplatná/poškozená témata | AT-FC-THM-03 |
| Kill při zápisu dat/journalu sandboxu, pád uprostřed commitu sandboxu, kvóta/ENOSPC při extrakci, escape ze sandboxu | SB-T03, SB-T05, SB-T07, SB-T09, SB-CR-T07 |

Testovací harness musí umět fake FS/clock pro determinismus i skutečný Linux filesystem pro syscall/race semantics. ENOSPC simulovat fault injection i izolovaným omezeným filesystemem, disconnect simulovaným I/O fault a tam, kde je dostupný bezpečný test mount, reálným odpojením fixture. Nevyžadovat root v běžném suite; privileged tests oddělit a neoznačovat nespustěné za PASS. Fuzz vstupů VFS, paths, naming masks, association templates, theme import, CLI JSON, MCP, viewer metadata a model transition sequences; přesný runner a jeho závislosti schválit. Testy musí běžet reprodukovatelně, žádný hidden network requirement.

### 13.3 Definition of Done

```bash
cargo fmt -- --check          # jen členové workspace; --all by procházel i third_party
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --workspace --release
```

Navíc všechny příkazy §1.4.5 (`--locked --offline`, i v síťově izolovaném prostředí), `scripts/verify-vendor.sh`, licenční kontrola (FC-ARC-09), audit `cfg` mimo platformní vrstvu (FC-ARC-07), headless-only, X11-only, Wayland-only, kompatibilní kombinace, layering/source checks, hostile/fuzz, UI suites, skutečné smoke a benchmarky. Přesné příkazy a feature jména odvodit po auditovaném Cargo návrhu. REPORT: datum, commit, command, exit code, počty passed/failed/ignored, NOT RUN/BLOCKED s důvodem, coverage, benchmark raw data, environment, známá omezení. Žádný release bez schválených gates; nesplněný gate pouze po explicitním rozhodnutí uživatele.

## 14. Navržená implementační roadmapa

| Etapa | Obsah | Gate |
|---|---|---|
| FC.00 | Audit forků, API, piny, schémata, test matrix, benchmark budget, SPEC approval (§1.5 hotovo) | STOP, schválení SPEC 0.2 uživatelem; žádný aplikační kód |
| FC.00b | Po schválení: vyzobání `third_party/` + `dormant/`, `cargo vendor`, `DEPENDENCIES.md`, `ORIGIN.md`, LICENSE/NOTICE, skripty §1.4.4, prázdná kostra workspace bez aplikační logiky, měření velikostí | §1.4.5 offline + izolovaná síť, `verify-vendor.sh`; STOP, report velikostí a schválení |
| FC.01 | Testkit/harness, model, path/command schemas, state transitions (sloučeno s FC.02) | headless, raw path & schema tests |
| FC.02 | Platform capabilities + Linux backend, fd policy, VFS local, listing/watch | hostile root/path/TOCTOU tests |
| FC.03 | Queue, copy/move/trash/delete/mkdir, journal/recovery | crash/fault tests, no data loss |
| FC.04 | **M1 GUI:** egui host (GL + CPU fallback, D-17), panely/taby/klávesnice/Full+Brief/řazení/quick search/F3 text viewer/kolize/progress | real UI interactions, renderer fallback |
| FC.05 | Archive VFS, nested, pack/unpack | hostile & memory budgets |
| FC.06 | Multi-Rename, settings/bookmarks, session, obsahové API (FC-FILE) | cycle/recovery/atomic tests |
| FC.07 | Smart Open, association engine, full viewer | security/streaming tests |
| FC.08 | SandboxFS (§5a) | SB-T02–T07, SB-T09/T10 |
| FC.09 | CLI, MCP, automation adapters (sandbox, archivy, rename) | parity, protocol, permissions, SB-T01, SB-T08 |
| FC.10 | Zbylé view modes, theme editor, thumbnails, Quick View, toolbar, Change Review | GUI regression X11/Wayland, SB-CR-T01–T09 |
| FC.11 | ECO benchmarky (včetně sandboxu), full traceability, packaging/release readiness | all gates, known issues reviewed |

Post-v1.0 etapy (pořadí rozhodne uživatel): TUI frontend `filecraft-tui` (D-14); Windows a macOS (D-10); sandbox backlog SB-B01–SB-B07; viz `ROADMAP.md`.

Roadmap je návrh pořadí, nikoli oprávnění zahájit práci. FC.01–03 testují presentation-neutral state před GUI; od FC.04 (M1) se každá další funkce dodává až do GUI a UI se testuje před implementací každé funkce. FC.10 není první okamžik pro performance testy.

## 15. Otevřená rozhodnutí před schválením FC.00

- ~~Přesné SHA, forky, renderer, licence~~ – rozhodnuto (§0.1, §1.2.1, §1.5). Zbývá: přesný seznam vyzobaných souborů/funkcí a velikost výsledného `vendor/` (FC.00b, ke schválení); případné stubování non-Linux crates ve vendoru (§1.4.2); volba GL kontext crate pro vlastní host (`glutin` nebo alternativa).
- Ověřit Linux build bez `-dev` balíčků v prostředí, kde lze toolchain stáhnout.
- ~~Ořez `vendor/`~~ – rozhodnuto variantou (c), D-15.
- ~~Read-only archive VFS, F4 v archivu, spool a kvóty~~ – rozhodnuto (D-25, D-27).
- Potvrdit metadata policy (mode, timestamps, ownership, ACL/xattr, hardlink/sparse semantics), symlink copy policy a hranice záruk vůči souběžným cizím změnám; implementace nesmí tiše tvrdit úplnou metadata věrnost.
- Potvrdit výchozí keymap nad rámec explicitně zadaných F-keys a Ctrl+D/Ctrl+M, sync navigation a masky datum/indexace/dotfiles/non-UTF8; jazyk UI a distribuční formát nejsou určeny.
- Potvrdit CLI session lifetime, human vs. automation permission model, GUI attach a oddělenou launch allowlist; nepovolit obecné spouštění jako vedlejší efekt.
- Potvrdit výkonové cíle/kvóty, XDG log location a rotaci; skutečný N4020 hardware dostupný pro release gate?
- Před zahájením implementace doplnit plný typed schema každého příkazu, přesnou state transition tabulku, odpovídající test cases a audit výsledky. Tento draft není finální schválený technický kontrakt.

## 16. Rozsah mimo v1.0

Explicitní TODO: omezení rychlosti operací na pozadí (FC-FS-10); porovnání kolizí podle obsahu (hash) „Přeskočit shodné podle obsahu“; sandbox backlog SB-B01–SB-B07 (checkpointy, časový a operační budget, forking, porovnání sandboxů A vs. B, selektivní commit, pokročilé reporty), OS-level izolace procesů, mountovatelný virtuální disk, více souběžných zapisovatelů sandboxu; TUI frontend `filecraft-tui` (post-v1.0 etapa, D-14, architektonicky připraveno FC-ARC-10); drag-and-drop z FileCraft do jiných linuxových oken; Windows a macOS build/test/release (architektura povinná, D-10); wgpu renderer (D-04); emoji/CJK/systémové fonty a craft-fonts (D-06); ZIP metody bzip2/lzma/zstd. Ostatní nevyžádané funkce (síťové VFS, cloud, disk editor, plugin marketplace apod.) nejsou součástí tohoto návrhu. Žádné rozšiřování scope bez schválení.

## 17. v1.1 — Git VFS: bezpečný přístup k přihlašovacím údajům (D-21)

Zdroj: zadání „FileCraft v1.1 — Git VFS Secure Credential Access“ (GIT-AUTH-01–10) a doplněk GIT-AUTH-11 (2026-12-10). **Rozsah v1.1, nemění v1.0.** Implementace až po schválení specifikace samotného Git VFS (O-GIT-01) a po auditu závislostí (O-GIT-02–05).

### 17.1 Požadavky

| ID | Požadavek | Akceptace |
|---|---|---|
| GIT-AUTH-01 | Credential Broker v platformní vrstvě (`filecraft-platform`), platformně nezávislé rozhraní; tajemství nejsou dostupná MCP, SandboxFS ani veřejnému Command API. Žádný vlastní password manager, vlastní kryptografie ani pluginový systém. | Zdrojový audit hranic; žádný příkaz katalogu nevrací tajemství. |
| GIT-AUTH-02 | Metody: HTTPS jméno/heslo (kde to server podporuje), HTTPS PAT, SSH agent, SSH klíč s volitelnou passphrase, SSH certifikát + klíč, explicitně nakonfigurovaný bezpečný Git credential helper, anonymní přístup. | Test každé metody proti lokální infrastruktuře. |
| GIT-AUTH-03 | Politika životnosti per Git mount. **Persistent:** systémová úložiště (Linux Secret Service/libsecret, Windows Credential Manager, macOS Keychain, SSH agent, credential helper s bezpečným backendem); v konfiguraci jen metadata a neprůhledné `credential_ref`. **Dev / Session only:** tajemství jen v RAM po dobu připojení; žádné dočasné soubory, keyring, persistentní helper ani automatické přidání do SSH agenta; při odpojení/ukončení aplikace zahozeno a neobnovuje se; selhání autentizace nikdy nepřepne do Persistent; Dev Mode nevypíná žádný bezpečnostní mechanismus. | Persistent, Dev bez zápisu na disk, opakované operace bez nového zadání, odpojení, restart bez obnovy, nedostupný keyring, zákaz automatického persistentního uložení. |
| GIT-AUTH-04 | Tajemství nikdy v `config.toml`, Git URL, argumentech CLI, proměnných prostředí, logu/diagnostice, MCP, Persistent Journal, SandboxFS, Git cache ani exportu konfigurace. Citlivé typy bez nechráněného `Debug`/`Display`/serializace; minimum kopií v RAM a vynulování při uvolnění; kde to platforma umí, ochrana před swapem a crash dumpem. **Bez slibu absolutní ochrany** proti privilegovaným procesům, kompromitovanému OS a kopiím v systémových knihovnách. | Únikové testy: tajemství-sentinel se nesmí objevit v žádném z uvedených míst (grep přes soubory, logy, MCP transcript). |
| GIT-AUTH-05 | Autentizovaná relace svázaná s mount ID, protokolem, serverem, účtem, credential identity a povoleným rozsahem repozitářů; odpojení jednoho mountu neovlivní jiné; žádné předání údajů jinému serveru/repozitáři/účtu (včetně přesměrování). | Více účtů na stejném serveru, více mountů, redirect na cizí host. |
| GIT-AUTH-06 | MCP smí použít již autorizovanou relaci, nikdy tajemství: nečte/neexportuje tajemství, nemění politiku, nezakládá identity, nezíská přístup k SSH agent socketu, nezvýší si oprávnění, **sám neautorizuje push** (push = owner, §5a.4), nespouští helpery ani příkazy. Bez autentizace strukturovaná chyba `authentication_required`. Zadání údajů jen v důvěryhodném UI mimo MCP. | Pokusy MCP o tajemství, změnu oprávnění, neautorizovaný push. |
| GIT-AUTH-07 | Povinná validace TLS a identity SSH serveru; žádné automatické přijetí změněného host key; žádné vypnutí validace v Dev Mode; žádný downgrade transportu; vlastní CA a vlastní SSH servery jen explicitní konfigurací důvěry. | Neplatný certifikát, změněný host key, pokus o downgrade. |
| GIT-AUTH-08 | Automat `Disconnected → Connecting → AuthenticationRequired → Authenticating → Connected → Disconnecting → Disconnected` + `AuthenticationFailed`, `ConnectionLost`, `SecurityError`; odpojení: zablokovat nové operace → dokončit/přerušit běžící → ukončit transport → smazat session credentials → uvolnit zdroje. Persistentní SandboxFS přežije odpojení i výpadek a po nové autentizaci se pokračuje. | Každá hrana a zakázané přechody; sandbox po odpojení. |
| GIT-AUTH-09 | GUI i budoucí TUI: výběr metody a politiky, skryté zadávání tajemství; CLI: interaktivní zadání v terminálu bez echo; **žádné heslo/token jako argument**; MCP nikdy nečeká na heslo ve stdio. | UI testy, CLI bez echo, odmítnutí argumentu s tajemstvím. |
| GIT-AUTH-10 | Povinné TDD dle seznamu zadání; jen lokální infrastruktura (lokální Git/SSH/HTTPS server s testovací CA) a mock credential providers, bez internetu. | Celá sada offline. |
| GIT-AUTH-11 | **Native SSH Identity Discovery:** zjistit `~/.ssh/` (domovský adresář platformním mechanismem), `~/.ssh/config`, páry veřejný/soukromý klíč, certifikáty, SSH agenta a jeho identity, `known_hosts`; Linux, Windows s OpenSSH, macOS. Nabídnout nalezené identity, preferovat konfiguraci odpovídající serveru, explicitní výběr, nikdy automatická autorizace, zapamatování identity pro mount nebo jen pro relaci. Bezpečnost: discovery **nečte obsah soukromých klíčů** (jen veřejné klíče, fingerprinty, metadata), klíče nekopíruje ani nemění, respektuje passphrase, nemění oprávnění SSH souborů, nemodifikuje `config` ani `known_hosts`, žádný agent forwarding, nebezpečné direktivy (`ProxyCommand`, `LocalCommand`, `Match exec`, a další spouštějící příkazy) se nepřebírají slepě, MCP identity neprochází, discovery bez síťové komunikace. | Chybějící `.ssh`, více identit, více účtů na serveru, Host aliasy, klíče s passphrase, nedostupný agent, poškozený config, nebezpečné direktivy, smazaná dříve vybraná identita, pokus MCP o klíč, Session Only bez persistence. |

### 17.2 Rozhodnutí v1.1 (2026-12-10, D-22; engine a HTTPS změněny D-36 2026-12-12)

- **Git mount v1.1 = vzdálený repozitář jako disk jen pro čtení:** výběr commitu ve výběrovém poli s vyhledáváním (větve, tagy, zpráva, autor) nebo zadáním hashe; panel ukazuje strom commitu; navigace, F3, kopie ven (F5), porovnání s druhým panelem. Zápis (push, PR, nová větev) je **další fáze** (v1.2+), cestou SandboxFS → Change Review → commit/push autorizovaný člověkem.
- ~~**Engine: gitoxide.**~~ **Engine: systémový `git` (D-36).** SSH transport přes **systémový OpenSSH** s konfigurací generovanou FileCraftem (`ssh -F <generovaná>`): vlastní parser `~/.ssh/config` vyhodnotí Host alias (HostName, User, Port, IdentityFile, CertificateFile, IdentityAgent, UserKnownHostsFile…); direktivy spouštějící příkazy (`ProxyCommand`, `LocalCommand`, `Match exec`, `KnownHostsCommand` a další) se nepřenesou a uživatel je uvidí; vynuceno `StrictHostKeyChecking=yes`, `ForwardAgent=no`, `ClearAllForwardings=yes`, `PermitLocalCommand=no`, `UpdateHostKeys=no`, `BatchMode=yes`; passphrase Session-only přes `SSH_ASKPASS` napojený na FileCraft (předání rourou z paměti brokeru, bez souboru a bez tajemství v prostředí); nový host key potvrzuje uživatel v UI, změněný se odmítá. **`russh` se nepoužije.** Napojení (D-36): `git -c core.sshCommand="<ssh> -F <gen> …" -c ssh.variant=ssh` — git pak nespouští `ssh -G` (ověřeno G.00).
- ~~**HTTPS: rustls** (žádné C TLS)~~ **HTTPS: TLS systémového gitu (D-36)**, `http.sslVerify` nelze vypnout, `http.followRedirects=false`, proxy jen z konfigurace mountu (zatím žádná); vlastní CA jen explicitní konfigurací důvěry (`http.sslCAInfo` mountu). **Anonymní HTTPS hotové v G.0H kroku 1 (D-38).**
- **Izolace volání gitu (D-36, ověřeno G.00):** vždy argv bez shellu, prázdné prostředí kromě `PATH`, `LANG=C`, `HOME`/`XDG_CONFIG_HOME` = prázdný adresář FileCraftu, `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_SYSTEM=/dev/null`, `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_TERMINAL_PROMPT=0`; vždy explicitní `--git-dir=<cache mountu>` a pracovní adresář mimo jakýkoli repozitář (+ `GIT_CEILING_DIRECTORIES`), jinak git čte `.git/config` repa, ve kterém běží (ověřeno G.00); konfigurace jen `-c`: `protocol.allow=never` + `protocol.ssh.allow=always` (a `protocol.https.allow=always` až s HTTPS), `credential.helper=` (vyprázdnit) a případně jen helper brokeru absolutní cestou, `core.hooksPath=/dev/null`, `core.fsmonitor=false`. Cache mountu = holý částečný klon `--bare --filter=blob:none`; strom `ls-tree -z`, obsah `cat-file --batch` (líné dotažení blobů stejným izolovaným voláním).
- **Dev Mode ≠ Secure mode:** Dev Mode je pohodlný režim *životnosti* údajů pro vývoj (jen RAM, po dobu připojení, bez opakovaného zadávání), nikoli zpřísněný bezpečnostní režim. Nic neubírá ani nepřidává: běžné mechanismy (TLS, ověření host key, izolace MCP, žádné tajemství na disku) platí stejně jako v Persistent Mode. Odmítnutí helperu `store` a podobných existuje proto, aby RAM-only povaha Dev Mode zůstala zachována.
- **Credential helpery:** git (dříve gitoxide) nesmí číst a spouštět helpery z git konfigurace sám; tajemství dodává broker. Helper jen výslovně vybraný uživatelem pro konkrétní Git mount; `store` (plaintext) a shellové `!` helpery se odmítají.
- *(Překonáno D-36: žádná z níže navržených nových závislostí se nepřidává; vlastní `Secret`, parser `ssh_config` a klient agenta platí dál.)* **Návrh k auditu G.00 (nové závislosti ke schválení):** `keyring` (Secret Service čistě v Rustu přes D-Bus / Windows Credential Manager / macOS Keychain), `zeroize`; vlastní typ `Secret` (`mlock` + `MADV_DONTDUMP` přes `rustix`, vynulování, `Debug` = `Secret(***)`, bez serializace); vlastní minimální parser `ssh_config` (bez `ssh -G`) a klient SSH agenta jen pro výpis identit; discovery čte jen `*.pub`, certifikáty a metadata. Ověřit: napojení transportu gitoxide na `ssh -F`, vypnutí implicitních helperů, velikost grafu gitoxide + rustls.

### 17.3 Otevřená rozhodnutí v1.1 (původní seznam, stav)

- ~~O-GIT-01~~, ~~O-GIT-02~~ rozhodnuty v §17.2 (D-22; O-GIT-02 změněno D-36 na variantu (c) systémový `git`); O-GIT-03–05 mají návrh v §17.2, čekají na audit G.00.
- ~~**O-GIT-01 Co je Git mount:**~~ *(rozhodnuto §17.4, D-37)* zadání předpokládá Git VFS, který ve SPEC zatím popsaný není (procházení vzdáleného repozitáře jako VFS? pracovní kopie? strom konkrétního commitu? push ze sandboxu?). Nejdřív specifikace Git VFS, pak broker.
- **O-GIT-02 Git engine:** (a) čistě Rust `gitoxide` (`gix`), (b) `git2` nad C knihovnou libgit2 (+ libssh2/OpenSSL), (c) systémový `git`. Kritéria: velikost grafu (D-08, D-11), žádné C v kritické cestě vs. kompatibilita, kontrola nad tím, co se spouští. Ověřit, zda SSH transport zvoleného enginu spouští systémový `ssh` (pak by uživatelský `ProxyCommand`/`Match exec` běžel mimo naši kontrolu, rozpor s GIT-AUTH-11 → generovat vlastní bezpečnou konfiguraci nebo vlastní SSH transport).
- **O-GIT-03 Úložiště tajemství:** Secret Service přes D-Bus (čistě Rust klient vs. libsecret), Windows/macOS dle zapojení platforem (D-10).
- **O-GIT-04 Ochrana paměti:** `zeroize`-styl vynulování, `mlock` a `MADV_DONTDUMP` přes `rustix` (již v grafu); bez vlastní kryptografie.
- **O-GIT-05 SSH agent a config:** klient agent protokolu a parser `ssh_config` (vlastní minimální vs. crate); `ssh -G` nepoužívat (vyhodnocuje `Match exec`).
- Všechny nové závislosti a přesná platformní API se předloží ke schválení po auditu (D-08).

### 17.4 Git mount v1.1 (O-GIT-01, D-37)

Rozhodnutí uživatele 2026-12-12 (návrh G.0R schválen včetně tří výchozích voleb).

- **Adresa:** `ssh://[user@]host[:port]/path`, `[user@]host:path` (scp tvar) nebo `https://host[:port]/path` (anonymně, D-38; přihlašovací údaje, `?` ani `#` v adrese nejsou dovolené). Ostatní schémata (`http`, `file`, `git`, `ext::`, cokoli s `::`) se odmítají kódem `unsupported_transport`. Host, uživatel ani cesta nesmí začínat `-`, obsahovat řídicí znaky, mezery v hostu ani `'`; jinak `invalid_url`.
- **Cache:** holý částečný klon `<cache>/git/<mount-id>.git` (`clone --bare --filter=blob:none`), `<cache>` = `$XDG_CACHE_HOME/filecraft` (výchozí `~/.cache/filecraft`). Bloby se dotahují líně při čtení. Po odpojení **cache zůstává**; velikost hlídá kvóta (výchozí návrh 2 GiB na všechny Git mounty, nastavitelná) a uživatel ji může smazat ručně (`git.cache_remove`). Kvóta a mazání = G.0R krok 2.
- **Aktualizace:** `fetch` při připojení a na příkaz (Ctrl+R / `git.fetch`); jinak žádná síť kromě líného dotažení blobů.
- **Přihlášení v G.0R:** jen **SSH agent** uživatele (`IdentityAgent <SSH_AUTH_SOCK>` v generované konfiguraci) nebo anonymně; klíče s passphrase, helpery a broker až G.01. Ověření hostitele: `StrictHostKeyChecking yes` proti `~/.ssh/known_hosts` uživatele jen pro čtení; neznámý nebo změněný klíč = chyba `host_key_unknown` / `host_key_changed` (potvrzení nového klíče v UI = G.02). Uživatelský `~/.ssh/config` se v G.0R nečte (`-F` generovaná), aliasy hostů až s parserem v G.03.
- **Výběr commitu:** větve, tagy (anotované se rozbalí na commit), výchozí větev (HEAD vzdáleného repa), plný nebo jednoznačný zkrácený hash. Revize od uživatele se nikdy nepředává gitu jako volná syntaxe: přijme se jen jméno z výpisu refs nebo hex hash (4–64 znaků), jinak `invalid_revision`. Hledání ve zprávě a autorovi = krok 3.
- **Panel:** strom commitu jako VFS **jen pro čtení** (zápis = `read_only` jako u archivů); jména jsou bajty (bez ztráty ne-UTF-8); druhy: soubor, spustitelný soubor, symlink (cíl = obsah blobu, nesleduje se), adresář, submodul (zobrazí se, nevstupuje se do něj). Výpis adresáře **nikdy nesahá na síť**: velikost souboru je známá, jen když je jeho blob v cache (jinak „neznámá“ až do prvního čtení; `ls-tree -l` by v částečném klonu stahoval každý blob zvlášť). Hromadné dotažení velikostí/obsahu adresáře = krok 2, jen na příkaz.
- **Obsah:** F3 streamem z `cat-file` (žádné celé načtení do RAM), F5 ven stávajícím kopírovacím enginem; porovnání s druhým panelem beze změny.
- **Kód:** crate `filecraft-git` (bez nových závislostí); **jediné místo, které spouští `git`**, je jeho runner podle pravidel §17.2 (D-36), kontroluje brána `cargo xtask release-audit` (žádné `Command::new` mimo povolené soubory).
- **Lokace a příkazy (G.0R krok 2):** `{"kind": "git", "mount": "<16 hex>", "commit": "<40|64 hex>", "rel": "/…"}`; id mountu = FNV-1a 64 normalizované adresy (stejná adresa = stejná cache, kolize = `conflict`). Katalog: `git.mount {url, revision?, target?}` (klon nebo fetch, panel na výchozí větev), `git.open {mount, revision, target?}`, `git.refs {mount}`, `git.log {mount, query?, limit?}` (krok 3b, D-45), `git.fetch {mount}`, `git.prefetch {location}` (chybějící bloby adresáře jedním spojením), `git.mounts` (mounty, cache s velikostí, kvóta), `git.unmount {mount}` (`busy`, dokud ho ukazuje panel), `git.cache_remove {mount, confirm=mount}` (`busy`, dokud je připojený). Scope `owner` pro vše, co sahá na síť nebo mění cache (nikdy automatizace, sandbox ani omezená relace); `git.open`, `git.refs`, `git.log`, `git.mounts` = `read`. Kvóta: po `git.mount`/`git.fetch` se mažou nejdéle nepoužité **nepřipojené** cache, dokud se vše nevejde (`evicted` ve výsledku). F5 ven stáhne předem chybějící bloby všech zdrojů jedním spojením na mount; submoduly se nekopírují (hlášeno). Kódy chyb: `authentication_required`, `host_key_unknown`, `host_key_changed`; chybějící/starý git a jiný transport = `unsupported`, špatná adresa/revize = `invalid_params`.
- **Testy:** offline, falešný `ssh` (loguje argv a spouští lokální `git-upload-pack`) nad lokálními repozitáři v dočasném adresáři; skutečný OpenSSH/sshd test je NOT RUN, dokud prostředí `sshd` nemá.
