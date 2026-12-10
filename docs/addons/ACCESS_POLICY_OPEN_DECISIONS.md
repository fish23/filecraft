# ADDON Access Policy — co je třeba rozstřihnout

Stav k 2026-12-10, větev `draft` (rozhodnuty všechny body). ADDON: `docs/addons/ACCESS_POLICY_ADDON.md`, SPEC D-31, ROADMAP FC.06a. Výtky v plném znění: REPORT.md, oddíl „ADDON Access Policy — výtky a otevřené body“.

## Rozhodnuto

| Bod | Rozhodnutí |
|---|---|
| 1 | Uvnitř dál skutečné cesty pod ukotvenými handles; překlad skutečná ↔ virtuální jen na hranici (GUI adresní řádek, historie, taby, záložky; CLI/MCP vstup a výstup; inspect; události, průběh, kolizní otázky, chybové hlášky). **Zpřísnění:** (a) oddělené typy `HostPath` / `VirtualPath`; do odpovědí, událostí, průběhu a chyb smí jen `VirtualPath`, únik hlídá překladač; (b) chyby nesou strukturované místo, text se skládá až na hranici (žádný `io::Error` s cestou ven); (c) test s kanárkem: root s unikátním jménem, test prohledá všechny výstupy (odpovědi, události, průběh, chyby, inspect, logy). Rešerše níže. |
| 2 | Koš (F8) v omezené relaci jen tehdy, když cílový koš (`~/.local/share/Trash` nebo `$topdir/.Trash-UID`) leží uvnitř write rootu; jinak F8 hlásí „Koš není v této relaci dostupný“ a **nikdy** potichu nepřejde na trvalé smazání (Shift+F8 dál s potvrzením). Kdo koš chce, povolí ho výslovně, např. `--write-root ~/.local/share/Trash`. Žádná interní služba se zápisem mimo povolené kořeny. Obnova z koše jen do cesty, kam politika smí zapisovat. |
| 3 | Unlink a rename povolit; odmítnout jen změnu obsahu nebo metadat na místě (FileCraft dnes žádnou takovou operaci nemá — vždy staging + rename). |
| 4 | Symlinky v omezené relaci nenásledovat ani uvnitř rootu; v UI srozumitelná hláška. Otevírání přes `openat2` s `RESOLVE_BENEATH \| RESOLVE_NO_SYMLINKS \| RESOLVE_NO_MAGICLINKS` (ne `RESOLVE_IN_ROOT`, který absolutní odkazy tiše přesměrovává dovnitř). |
| 5 | Omezená relace relaci neobnovuje ani neukládá; záložky mimo root nezobrazuje (nic se nemaže). |
| 6 | `filecraft --gui --root X A B`: A a B jsou startovní adresáře panelů jako virtuální cesty uvnitř X (relativní k X); mimo X = startovní chyba (exit 2). Jen A → oba panely v A (jako dnes). **Bez A a B:** s `--root` oba panely v kořeni X (virtuální `/`; relace se neobnovuje, bod 5); bez `--root` beze změny — obnova relace, jinak adresář, odkud se spouští (cwd). `--root` sám bere právě jednu hodnotu (ADDON §1), opakování = chyba. Kvůli vícehodnotovým `--read-root`/`--write-root` oddělit poziční adresáře `--`, jinak parser nehádá. |
| 7 | Až při první zapisující operaci do něj, ne při startu. Typicky skript nebo agent s `--write-root ./output`, který do výstupu zatím nic nezapsal. |
| 8 | Hlásit BLOCKED/NOT RUN, ne PASS. Sandbox (AT-FC-AP-05B) až s FC.08, CLI/MCP parity (AT-FC-AP-06C) až s launchery ve FC.09. |
| 9 | ADDON zapracovat do dosavadního kódu všude, kde to už teď dává smysl, a do dalších etap průběžně. FC.06a jde **před** TUI (FC.06b), takže TUI dostane stejnou sémantiku a indikátor rovnou. |
| 10 | FC.06a = AP.A (parser, Context, startup gate) + AP.B (virtuální kořen, handles, pending granty, oprávnění ve frontě a workerech) + AP.C pro lokální disk a archivy + AP.D (indikátor v GUI). Zbytek AP.C do FC.08/FC.09, AP.E do FC.11. Odhad: srovnatelné s FC.05 + FC.06. |
| 11 | Neplatí po D-28; opravit s FC.06a nebo FC.06b. |

## Otevřené

Žádné.

## Proč u bodu 1 skutečné cesty uvnitř (rozhodnuto)

1. **Jádro zná jen skutečné cesty a otevřené adresáře.** Ochrana stojí na tom, že se každý soubor otevírá relativně k ukotvenému kořeni (`openat2` s `RESOLVE_BENEATH`). Virtuální `/src` je jen jiný popisek téhož místa; bezpečnost na něm nezávisí.
2. **Některá data skutečné cesty potřebují.** `.trashinfo` v koši nese podle XDG původní cestu; journal musí po pádu najít skutečné soubory i v příští relaci (s jiným kořenem nebo bez něj); inotify a spool vnořených archivů pracují se skutečnými cestami.
3. **Jedna pravda místo dvou.** Přepis vnitřku na virtuální cesty by zasáhl každý modul a vytvořil dvě reprezentace téhož místa.
4. **Hranice jde ohlídat.** Překlad dělá jedna dvojice funkcí; všechno, co jde ven, projde jedním místem, kde test ověří, že neunikla skutečná cesta ani jména mimo povolené větve.

Pracná část je dohledat všechny výstupy, kudy cesty odcházejí (včetně chybových hlášek vzniklých hluboko v operacích), ne samotný překlad.

**Zamítnutá alternativa:** virtuální cesty i uvnitř — konzistentnější na papíře, ale přepis většiny hotového kódu, a koš, journal a obnova by stejně potřebovaly skutečné cesty.

### Rešerše (2026-12-10): jak to řeší jinde

- **WASI (wasmtime, Node `node:wasi`, wasi-virt):** program vidí jen virtuální jméno předotevřeného adresáře (`/data`), hostitel drží skutečný adresář jako handle; wasi-libc převádí `open("/sandbox/x")` na `path_open(dirfd, "x")`, hostitel absolutní cestu od programu nedostane.
- **SFTP servery s jailem:** MySecureShell drží u cesty dvojici `realPath` + `exposedPath`; puressh (Rust) má volbu skrýt jail v `realpath` a lexikální jail označuje jen za doplňkovou obranu, ne náhradu chrootu.
- **sandlock-core (Rust):** otevírá přes `openat2(RESOLVE_IN_ROOT)` (symlinky, `..` a úniky řeší jádro bez TOCTOU) a vrací dvojici `(host_path, virtual_path)`.
- **MCP roots:** od protokolu 2026-07-28 zastaralé; výslovně jen informativní vodítko, ne řízení přístupu — vynucení musí být na straně serveru (FileCraft).

Společný vzor: uvnitř skutečné místo pod otevřeným handle, ven jen virtuální jméno, překlad na jednom místě na hranici. Odtud zpřísnění (a)–(c) v tabulce.
