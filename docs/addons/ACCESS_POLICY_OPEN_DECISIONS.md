# ADDON Access Policy — co je třeba rozstřihnout

Stav k 2026-12-10, větev `draft`. ADDON: `docs/addons/ACCESS_POLICY_ADDON.md`, SPEC D-31, ROADMAP FC.06a. Výtky v plném znění: REPORT.md, oddíl „ADDON Access Policy — výtky a otevřené body“.

## Rozhodnuto

| Bod | Rozhodnutí |
|---|---|
| 9 | ADDON zapracovat do dosavadního kódu všude, kde to už teď dává smysl, a do dalších etap průběžně. FC.06a jde **před** TUI (FC.06b), takže TUI dostane stejnou sémantiku a indikátor rovnou. |

## Otevřené

| Bod | Otázka | Návrh |
|---|---|---|
| 1 | Virtuální cesty (`/src`) v příkazech a výstupech vs. dnešní `Location` se skutečnými cestami | Uvnitř dál skutečné cesty pod ukotvenými handles; překlad skutečná ↔ virtuální jen na hranici (GUI adresní řádek, historie, taby, záložky; CLI/MCP vstup a výstup; inspect; události, průběh, kolizní otázky, chybové hlášky). Důvody níže. |
| 2 | Koš v omezené relaci (XDG koš leží mimo root) | Koš = interní služba s pevným umístěním (ADDON §4 to připouští), použitelná v lidské i automatizační relaci; obnova jen do cesty, kam aktuální politika smí zapisovat. Nikdy ne náhrada trvalým smazáním. |
| 3 | Hardlinky (víc odkazů na jeden inode) | Unlink a rename povolit; odmítnout jen změnu obsahu nebo metadat na místě (FileCraft dnes žádnou takovou operaci nemá — vždy staging + rename). |
| 4 | Symlinky uvnitř rootu | První řez: v omezené relaci nenásledovat ani uvnitř rootu; v UI srozumitelná hláška. Vědomé omezení (např. odkaz na album uvnitř `Pictures` se neotevře). |
| 5 | Relace a záložky jsou společné pro běžné i omezené spuštění | Omezená relace relaci neobnovuje ani neukládá; záložky mimo root nezobrazuje (nic se nemaže). |
| 6 | `filecraft --gui --root X A B` | A a B jsou virtuální cesty uvnitř X (relativní k X); mimo X = startovní chyba (exit 2). |
| 7 | Kdy vytvořit chybějící zápisový kořen (`restrictive_root=false`) | Až při první zapisující operaci do něj, ne při startu. |
| 8 | Testy vyžadující práva (bind mount, výměna mountu, neprivilegované účty) | Hlásit BLOCKED/NOT RUN, ne PASS. Sandbox (AT-FC-AP-05B) až s FC.08, CLI/MCP parity (AT-FC-AP-06C) až s launchery ve FC.09. |
| 10 | Rozsah a rozstřižení | FC.06a = AP.A (parser, Context, startup gate) + AP.B (virtuální kořen, handles, pending granty, oprávnění ve frontě a workerech) + AP.C pro lokální disk a archivy + AP.D (indikátor v GUI). Zbytek AP.C do FC.08/FC.09, AP.E do FC.11. Odhad: srovnatelné s FC.05 + FC.06. |
| 11 | Launcher u `--tui` hlásí „planned after v1.0“ | Neplatí po D-28; opravit s FC.06a nebo FC.06b. |

## Proč u bodu 1 skutečné cesty uvnitř

1. **Jádro zná jen skutečné cesty a otevřené adresáře.** Ochrana stojí na tom, že se každý soubor otevírá relativně k ukotvenému kořeni (`openat2` s `RESOLVE_BENEATH`). Virtuální `/src` je jen jiný popisek téhož místa; bezpečnost na něm nezávisí.
2. **Některá data skutečné cesty potřebují.** `.trashinfo` v koši nese podle XDG původní cestu; journal musí po pádu najít skutečné soubory i v příští relaci (s jiným kořenem nebo bez něj); inotify a spool vnořených archivů pracují se skutečnými cestami.
3. **Jedna pravda místo dvou.** Přepis vnitřku na virtuální cesty by zasáhl každý modul a vytvořil dvě reprezentace téhož místa.
4. **Hranice jde ohlídat.** Překlad dělá jedna dvojice funkcí; všechno, co jde ven, projde jedním místem, kde test ověří, že neunikla skutečná cesta ani jména mimo povolené větve.

Pracná část je dohledat všechny výstupy, kudy cesty odcházejí (včetně chybových hlášek vzniklých hluboko v operacích), ne samotný překlad.

**Alternativa:** virtuální cesty i uvnitř — konzistentnější na papíře, ale přepis většiny hotového kódu, a koš, journal a obnova by stejně potřebovaly skutečné cesty.
