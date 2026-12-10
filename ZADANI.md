# FileCraft — ZADÁNÍ PRO CLAUDE

**Produkt:** FileCraft | **Cíl:** v1.0 | **Stav:** návrh před schválením, bez implementace

## 1. Mise

Vytvoř moderní, bleskově rychlý dvoupanelový správce souborů pro Linux v Rustu, od zelené louky, inspirovaný ergonomií Total Commanderu, nikoli jeho zdrojovým kódem. FileCraft patří architektonicky do rodiny ArtCraft / WordCraft. Prioritou jsou bezpečnost dat, klávesnicové ovládání, nízká spotřeba a použitelnost i na Intel Celeron N4020. GUI, CLI a MCP musí využívat stejné command-driven jádro. Žádná telemetrie.

## 2. Závazné zdroje

- https://github.com/zbyso23/craft-libs — relevantní knihovny Craft, zejména UI, témata, keymap, settings, atomic, zip, tar, naming, browse, automation, testkit.
- https://github.com/zbyso23/craft-fonts — volitelný build input `CRAFT_FONTS_DIR`, dle `docs/integration.md`; nikoli přímá povinná Cargo závislost. Ověř případný `craft-fonts-build` helper a jeho zdroj.
- https://github.com/zbyso23/egui a https://github.com/zbyso23/winit — povinné forky.
- https://github.com/storytold/wordcraft — architektonický referenční projekt, ne zdroj závislosti aplikace.

Nezaměňuj uživatelovy forky za upstream. Žádné nové externí závislosti bez zdůvodnění a předchozího schválení. Použití systémových Linux/XDG služeb je součástí zadání; nesmí vzniknout skrytá závislost na jiném správci souborů nebo shellovém skriptování jádra.

## 3. Jediná technická specifikace

Doprovodný `SPEC.md` obsahuje původní zadání i celé rozšíření GUI, ergonomie, Smart Open, ECO a QA. Po vložení do repozitáře používej kanonické názvy `ZADANI.md` a `SPEC.md` (časové postfixy jsou pouze pro distribuci). Nezakládej paralelní specifikace, které by měly odlišnou normativní platnost. Návrhové volby výslovně označené v SPEC vyžadují schválení; žádný navrhovaný parametr není již schválenou hodnotou.

## 4. První úkol — FC.00, bez aplikačního kódu

1. Prozkoumej všechny povinné repozitáře v konkrétním checkoutu. Zaznamenej revize, licence, MSRV, workspace, linty, feature flags, skutečné signatury použitých API a transitive git zdroje. Přečti `AGENTS.md`, dokumentaci frameworku, CLI/MCP a kontrolního protokolu WordCraftu. Prověř zejména streamovací možnosti ZIP/TAR a bezpečnostní limity.
2. Připrav ověřený návrh workspace a root `Cargo.toml`: konkrétní plné SHA, všechny potřebné egui/winit patche včetně patchování git zdrojů, audit duplicity a GUI-free core. Žádné vymyšlené API, revize ani package verze. Proveď metadata/feature audit v izolovaném ověřovacím prostředí, pokud je dostupné, bez zahájení vývoje aplikace.
3. Zkontroluj a zpřesni předaný SPEC, hlavně katalog příkazů, datové kontrakty, stavové automaty, bezpečnostní pravidla, měřitelné benchmarky, mapování požadavek → test. Vypiš rozdíly, otevřená rozhodnutí a alternativy. Připrav návrh ROADMAP a gate FC.00.
4. Zastav. Předlož SPEC a výsledky auditu uživateli. Bez výslovného schválení nezačínej psát aplikační kód ani přidávat nové závislosti.

## 5. Po schválení — striktní TDD

Nejdřív reprodukovatelné integrační, hostile, fuzz, fault-injection a akceptační testy. Ověř, že nové behaviorální testy selhávají z očekávaného důvodu (RED), poté nejmenší implementace (GREEN) a refactor při zachování testů. Neprohlašuj neexistující implementaci za PASS; kompilující testovací scaffold a skutečné behaviorální selhání rozlišuj. Jádro a bezpečnostní brány před plnohodnotným egui frontendem, GUI následně stejným TDD způsobem. Zachovávej předchozí testy; žádné oslabování očekávání kvůli zelenému výsledku.

Každá etapa dodá implementaci, spustitelné testy, aktualizované SPEC.md, ROADMAP.md, REPORT.md, skutečné výstupy testů a benchmarků, známá omezení a nevyřešené problémy. Povinné příkazy: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test --workspace --release`; dále kompatibilní feature kombinace, hostile/fuzz a GUI včetně X11/Wayland. Nespustitelné testy označ NOT RUN/BLOCKED, nikdy PASS.

## 6. Rozsah a zákaz scope creep

Celý rozsah SPEC je v1.0, s jedinou explicitní výjimkou drag-and-drop ven do jiných linuxových oken (TODO po v1.0). Není autorizováno přidávání cloudového syncu, FTP/SFTP, disk editoru, síťových protokolů, vzdáleného serveru nebo účtů. Není autorizováno zmenšení MVP kvůli náročnosti testování. Případná změna rozsahu vyžaduje rozhodnutí uživatele.
