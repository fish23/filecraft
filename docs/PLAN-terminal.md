# Plán: příkazová řádka a vestavěný terminál (D-48)

Stav: **schváleno 2026-12-19 (D-48, D-49).** T1–T4 hotové 2026-12-19 (rozhodnutí k T4: SPEC D-51). Odchylky: vložený text s více řádky se spojí do jednoho (bez dotazu, nic se nespustí samo); Ctrl+O schová terminál i s fokusem v panelech; po příkazu se panely neobnovují zvlášť, stačí sledování změn. Uživatel vybral variantu B (vestavěný terminál) s nastavením. Vše platí pro GUI i TUI (D-28).

## Co je ověřené pokusem (mimo repo, 2026-12-19)

| Otázka | Výsledek |
|---|---|
| PTY a řídicí terminál bez `unsafe` (workspace ho zakazuje) | Jde: program spustí sám sebe jako pomocníka, ten přes `rustix` zavolá `setsid` a `TIOCSCTTY` a pak `exec` shellu. `rustix` potřebuje navíc features `pty`, `termios`, `stdio` |
| Poznat, že shell čeká, nebo v něm něco běží | Jde: `tcgetpgrp` na straně master proti PID shellu; ověřeno se `sleep` a Ctrl+C |
| Poznat adresář shellu po `cd`, aliasu, `pushd` | Jde: `/proc/<pid>/cwd` |
| Zvonek, celoobrazovkové programy, historie výstupu | `vt100` 0.18.1 hlásí zvonek, přepnutí na celou obrazovku (vim) i řádky historie |
| Paměť | 10 000 řádků při 80 sloupcích asi 40 MiB, široký terminál víc. Výchozí proto 5 000 |
| Klávesa z mc | Alt+T projde (bajty `1b 74`), Ctrl+O si mc bere sám |
| Dotazy programů na terminál | `vt100` na ně neodpovídá (vim poslal `CSI 6n` a `CSI > c`); odpovědi doplníme sami |

## Chování

### Příkazová řádka
- Jeden řádek pod panely: adresář aktivního panelu a text. Psaní jde do ní.
- **Enter** pošle příkaz do trvalého shellu vestavěného terminálu; aliasy, funkce a proměnné tedy fungují. Je-li shell jinde než panel, nejdřív dostane `cd` s bezpečně uvozenou cestou.
- Po doběhnutí se panely obnoví. Když příkaz změnil adresář shellu, aktivní panel tam přejde.
- Běží-li v terminálu program, další příkaz se neodešle; řádka si text nechá a řekne proč.
- **Prázdná řádka:** všechny klávesy panelů jako dnes. **Neprázdná:** Enter spustí, Esc smaže, mezerník, `+`, `-`, `*`, Backspace, Delete, Left/Right a Home/End patří textu (Delete tedy nikdy nesmaže soubor). Up/Down, Tab, Insert a F-klávesy dál ovládají panely.
- **Alt+P / Alt+N** historie, **Alt+Enter** vloží jméno pod kurzorem nebo označená, **Alt+A** cestu panelu. Jména se uvozují; vložený text s více řádky se nespustí bez potvrzení.
- **Hledání:** Ctrl+S a tlačítko ve stavovém řádku; uvnitř se chová jako dnes.
- Doplňování tabulátorem umí terminál, řádka ne.

### Terminál
- Panel dole pod soubory. **Alt+T** otevře a přepne do něj, podruhé ho schová; shell běží dál. Kliknutí přepíná fokus.
- **Ctrl+O** dělá totéž. Běží-li v terminálu program, Ctrl+O dostane on (v nano znamená uložit); Alt+T platí vždy.
- **Alt+Shift+Up/Down** nebo tažení mění výšku, **Alt+Z** ho zvětší na celé okno. Vim, htop apod. se zvětší samy a po skončení se vrátí rozvržení.
- Při běžícím příkazu má terminál fokus (heslo pro `sudo`, odpověď na dotaz), pak se vrátí panelům.
- `exit` terminál zavře, další otevření spustí nový shell. Ukončení FileCraftu s běžícím programem se zeptá.
- Externí terminál zůstává v menu Tools.

### Nastavení (Tools → Terminal…, v GUI i TUI)

| Klíč | Výchozí | Volby |
|---|---|---|
| `terminal.bell` | `visual` | `off`, `visual` (blikne rámeček), `alert` (TUI pošle zvonek dál, GUI označí okno v liště) |
| `terminal.scrollback` | 5000 | 0–100 000 řádků |
| `terminal.scroll_step` | 3 | 1–20 řádků na krok kolečka |
| `terminal.scroll_on_output` | ne | skočit dolů při novém výstupu |
| `terminal.scroll_on_key` | ano | skočit dolů při psaní |
| `terminal.height` | 35 % | 10–90 % okna |
| `terminal.fullscreen_apps` | ano | zvětšit pro vim, htop apod. |
| `terminal.focus_running` | ano | fokus terminálu, dokud příkaz běží |
| `terminal.follow_panel` | ano | před příkazem `cd` do adresáře panelu |
| `terminal.follow_shell` | ano | panel přejde za `cd` v shellu |
| `terminal.shell` | prázdné | argv; prázdné = `$SHELL`, jinak `/bin/sh` |
| `terminal.cursor` | `block` | `block`, `bar`, `underline`; blikání zvlášť |
| `terminal.copy_on_select` | ne | jen GUI |
| `terminal.font_size` | 14 | 8–32, jen GUI |
| `terminal.confirm_close` | ano | zeptat se při běžícím programu |
| `commandline.enabled` | ano | ne = psaní hledá jako dnes |
| `commandline.history` | 1000 | 0–10 000; 0 neukládá |

GUI nepřehrává zvuk, vyžadovalo by to další knihovnu. Příkaz začínající mezerou se do historie neuloží; soubor historie má práva 0600.

## Bezpečnost

- Terminál ani řádka nejsou v omezené relaci, sandboxu a Change Review: shell by obešel Access Policy i sandbox. Tam psaní dál hledá.
- Nejsou dostupné přes CLI ani MCP (scope `launch`, jen člověk).
- FileCraft sám žádný příkaz neskládá (SPEC FC-OPEN-03 platí); do shellu jde jen text uživatele a uvozená jména. Jména s řídicími znaky a mimo UTF-8 mají vlastní testy.
- Výstup programu nesmí zapisovat do schránky (OSC 52) ani ji číst; titulek okna se jen zobrazí očištěný.
- V archivu a na Git panelu se příkaz nespustí, řádka řekne proč.

## Kroky

Každý má RED a GREEN commit, GUI i TUI a všechny brány. Jádro terminálu jde před příkazovou řádkou, aby nevzniklo dočasné spouštění, které by se hned zahodilo (hlavně v GUI).

| Krok | Obsah | Hotovo, když |
|---|---|---|
| **T1 Jádro** | crate `crates/terminal`: PTY, pomocník, čtecí vlákno s omezenou frontou, `vt100`, odpovědi na dotazy, změna velikosti, stav běží/čeká. Vendor, licence, `DEPENDENCIES.md`, `release-audit` | testy se skutečným `sh` a `bash`: job control, Ctrl+C, velikost, záplava výstupu nezamrzne, po ukončení nezůstane proces |
| **T2 Terminál** | panel dole v GUI i TUI, Alt+T/Ctrl+O, klávesy do programu, barvy z motivu, výška, celé okno, `exit` a dotaz při ukončení | vim a nano použitelné; Alt+T funguje z mc (tmux test v `tui-smoke`); bez výstupu 0 % CPU |
| **T3 Příkazová řádka** | řádka, historie, vkládání jmen, `cd` oběma směry, hledání na Ctrl+S a tlačítko | sdílené scénáře GUI ↔ TUI; testy uvozování nepřátelských jmen; Delete s textem nesmaže soubor |
| **T4 Pohodlí** | historie výstupu a kolečko, výběr a kopírování, myš do programů, zvonek, dialog nastavení | každá volba má test účinku a přežije restart |

T3 mění dnešní psaní = hledání, takže se upraví i stávající testy rychlého hledání (zdůvodnit v REPORT).

## Rizika

- **`vt100` při zúžení ořízne už vypsané řádky natrvalo** (ověřeno: 20 → 10 → 40 sloupců konce řádků nevrátí). Týká se jen zúžení celého okna; terminál je přes celou šířku, takže předěl panelů ani změna výšky vliv nemají. Nový výstup je v pořádku. První verze to přijme; kdyby to vadilo, náhradou je `alacritty_terminal` (Apache-2.0, víc závislostí), proto bude emulátor v `crates/terminal` za vlastním rozhraním.
- **Rozepsaný text v promptu shellu** by se spojil s příkazem z řádky; před odesláním se řádek shellu smaže, ověřit v bash, zsh a fish.
- **Některé terminály neposílají Alt+Enter nebo Alt+Shift+šipky**; vše půjde i z menu F9.
- **Ctrl+S** v některých nastaveních zastavuje výstup (XOFF); TUI běží v raw režimu, ověřit v tmux a mc.
- Wayland a N4020 tu nejde vyzkoušet (NOT RUN).

## Závislosti (schváleno, D-08)

`vt100` 0.18.1 (MIT) a `vte` 0.15.0 (Apache-2.0 OR MIT), zdrojáky dohromady asi 0,6 MiB. Ostatní, co potřebují, už ve `vendor/` je. `vte` uvnitř obsahuje `unsafe`.
