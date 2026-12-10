# FileCraft — ADDON: Virtual Root & Filesystem Access Policy

**Cílová verze:** v1.0 (Linux); společný kontrakt i pro budoucí TUI, Windows a macOS.  
**Typ:** doplněk ZADANI.md a normativní změna SPEC.md.  
**Úkol pro Claude:** integrovat do aktuálního projektu a ROADMAP.md, implementovat metodou TDD ve schválené etapě; nepřeskakovat stávající release gates.  
**Priorita:** bezpečnostní invarianty jádra, nikoliv nový subsystém nebo změna produktového rozsahu.

## 0. Kontext a precedence

Zavádíme čtyři jednoduché startovní parametry pro člověka, automatizaci i MCP: `--root`, `--read-root`, `--write-root`, `--restrictive-root`. FileCraft musí být stejně použitelný pro správce serveru, lokálního AI agenta a člověka organizujícího rodinné fotografie.

Tento ADDON nahrazuje konfliktní části FC-SEC-01, příklady CLI/MCP a starou sémantiku read/write roots v aktuálním SPEC.md. FC-SEC-02–05, FC-OPEN-05, existující SandboxFS, Change Review, recovery, Credential Broker a další bezpečnostní požadavky zůstávají platné. Staré `--automation-read-root` / `--automation-write-root` nejsou druhou přístupovou politikou. Pokud již existují, buď je migruj na nový kontrakt, nebo odmítni s jasnou nápovědou; žádný implicitní root, žádná skrytá kompatibilní výjimka. Nedrž dva nezávislé validátory. Aktualizuj příklady, help, schémata, testy i release blocker pro bezpečný zápis.

Referenční podklady: původní SPEC/ZADANI, SandboxFS ADDON, Change Review ADDON; v dostupném archivu `filecraft-fc-00.zip` roadmapa uvádí FC.04c, bezpečný automatizační zápis je stále release blocker. Aktuální lokální Claude checkout může být dál: nejprve zkontroluj skutečný stav; tento ADDON není pokyn k přepsání novějšího kódu ani návratu na starý archiv. Zachovej read-only omezení archivů a ostatní již schválený rozsah.

## 1. FC-AP-01 — CLI kontrakt a fail-fast

| Parametr | Význam |
|---|---|
| `--root <PATH>` | Skutečný virtuální kořen relace. Povinný pro libovolný z dalších tří parametrů. |
| `--read-root <PATH> [PATH ...]` | Povolené oblasti samostatného čtení. |
| `--write-root <PATH> [PATH ...]` | Povolené oblasti zápisu, vždy současně čtení. |
| `--restrictive-root[=BOOL]` | Vyžaduje existenci všech explicitně povolených kořenů při startu. Default `false`. |

Pravidla pro všechny launchery, GUI HW/SOFT, CLI, MCP a budoucí TUI:

- Jakýkoliv výskyt `--read-root`, `--write-root` nebo `--restrictive-root` bez explicitního `--root` = chyba při startu. Platí také pro prázdnou hodnotu, `"*"`, `false` a `0`. Žádný fallback na cwd, home, `/`, předchozí session nebo sandboxový base.
- `--root` samotný musí fungovat jako plnohodnotný správce souborů uvnitř zvoleného adresáře. Nevyžaduje seznam read/write roots.
- `--root` musí být neprázdná cesta k existujícímu adresáři, i při `restrictive_root=false`. `--root .` je legitimní explicitní volba; `--root /` je systémový kořen Linuxu. `--root "*"` není wildcard, odmítnout jako neplatnou root volbu. Relativní `--root` se vyhodnotí vůči startovnímu cwd, nikoliv vůči panelu. Povolený existující root se bezpečně otevře a fixuje jeho identita.
- Chybná inicializace skončí řízeně, bez paniky, s exit code `2` a diagnostikou na stderr (`invalid_params` pro neplatnou konfiguraci). Před otevřením GUI, startem MCP protokolu, workerů, obnovou relace nebo jakoukoliv uživatelskou mutací filesystemu. Validace nutně může bezpečně číst metadata.
- Při runtime porušení politiky vrať `policy_denied` (CLI exit code `3`); zachovej existující kódy pro I/O chyby, partial/recovery apod. Nezaměňuj chybu FS za úspěšnou operaci. MCP stdout výhradně protokol.

### 1.1 Vícehodnotová syntaxe

```sh
filecraft --mcp --root . --read-root ./src ./data --write-root ./output ./temp
filecraft --mcp --root . --read-root ./src --read-root ./data --write-root ./output
filecraft --mcp --root=. --read-root=./src --write-root=./output
```

Podporovat všechny uvedené formy, včetně jejich kombinace. `--root` bere právě jednu hodnotu; jeho opakování odmítnout jako chybu (konzervativní parser). `--read-root` / `--write-root` berou nejméně jednu hodnotu, opakování seznamy sjednocuje. Deduplikace až po bezpečné normalizaci. V `--option=value` je právě jedna hodnota. Oddělené hodnoty spotřebovávat do dalšího option tokenu nebo `--`; pokud následuje poziční příkaz/cesta, oddělit jej `--` nebo použít existující jednoznačný subcommand launcher. Parser nesmí potichu považovat neznámou option za cestu. Pro názvy začínající pomlčkou použít `--read-root=./-name` nebo explicitní relativní cestu. Nezpracovávat argv opakovaným shell splittingem. Zachovat OS-native cesty a existující raw-path schéma.

JSON pole v CLI (`--read-root='["./src","./data"]'`) **není nová podporovaná syntaxe**; není důvod přidávat druhý formát. Literální řetězec se neinterpretuje jako seznam; pokud je použit omylem a neodpovídá povolené cestě, odmítne jej validace. Strukturovaná důvěryhodná startovní konfigurace může interně používat pole; MCP tool payload není zdrojem oprávnění. Žádné nové crate kvůli parseru.

### 1.2 Boolean syntaxe

| Zápis | Hodnota |
|---|---|
| `--restrictive-root` | true |
| `--restrictive-root=true` | true |
| `--restrictive-root=1` | true |
| `--restrictive-root=false` | false |
| `--restrictive-root=0` | false |
| neuvedeno | false |

Jiné explicitní hodnoty (např. `yes`, `2`, `ture`, prázdná hodnota) odmítnout. Konfliktní opakování odmítnout; shodné opakování lze přijmout. Samostatný token `false` za holým flagem není boolean syntaxe; dokumentuj jednoznačný parser. Přítomnost flagu musí být evidována nezávisle na jeho výsledné hodnotě.

## 2. FC-AP-02 — Virtuální namespace a efektivní práva

`filecraft --gui --root /home/user/Documents` ukazuje Documents jako virtuální `/`. Oba panely, taby, adresní řádek, návrat, bookmarks a historie pracují v tomto prostoru. Nelze se dostat nad `/`, přepnout na host disk mimo něj ani obejít hranici pomocí VFS mountu.

- Absolutní cesta v **startovních argumentech** `--root`, `--read-root`, `--write-root` je nativní host cesta. Relativní read/write root se vyhodnocuje vůči explicitnímu `--root`. Absolutní povolený kořen musí být bezpečně prokázán uvnitř root. Mimo root = startovní chyba, nikoliv implicitní připojení nebo oříznutí. V **příkazech relace** jsou cesty virtuální (`/src`, `./src` dle command semantics); nepřepínají se podle toho, zda náhodou existují na hostu. Pokud staré Location API nese host cestu, explicitní adapter ji musí bezpečně mapovat nebo odmítnout; žádné dvojznačné fallbacky.
- `"*"` v read/write roots = celý virtuální root, nikdy celý host mimo root; v shellu se musí citovat. `""` / prázdný seznam = žádné oprávnění daného typu. Kombinace speciálního tokenu s normálními cestami nebo s druhým speciálním tokenem stejného typu = chyba; duplicitní stejný token lze normalizovat.
- `.` a `./` = celý root pro startovní read/write roots. `.ssh`, `.git`, `backup..zip` jsou platné názvy. Žádné globy, regexy, textové prefixy ani automatické rozbalování shell proměnných enginem. Hvězdička uvnitř skutečného názvu není glob.
- `W => R`: efektivní read množina je sjednocení explicitního read a write. Práva dědí podstrom; komponentové porovnání je nutné, avšak samo o sobě nestačí jako bezpečnostní kontrola.
- Virtuální předci autorizovaných podstromů mohou být navigační syntetické uzly: ukazují pouze autorizované větve, nikoliv skutečný listing sourozenců, jejich metadata, počet nebo jména. Vyhledávání a inspect respektují totéž. Samotné navigační právo k předkovi neuděluje čtení ani zápis jeho skutečného obsahu.

### 2.1 Defaulty a matice

| Režim / argumenty | Výsledek |
|---|---|
| GUI/TUI/lokální CLI bez root parametrů | Stávající standardní režim; OS práva a ostatní politiky platí. |
| Lokální GUI/TUI/CLI `--root .` | RW v celém virtuálním root. |
| Lokální GUI/TUI/CLI `--root . --restrictive-root` | RW v root, flag je true; root již musí existovat. |
| `--root . --read-root ./src` | RO src, vše ostatní deny (kromě syntetické navigace). |
| `--root . --write-root ./output` | RW output, vše ostatní deny. |
| `--root . --read-root "" --write-root ""` | deny-all. |
| `--root . --read-root "*" --write-root ""` | RO celý virtuální root. |
| `--root . --read-root "*" --write-root ./output` | RO root, RW output. |
| `--root . --read-root "" --write-root "*"` | RW root. |
| `--root . --read-root "*" --write-root "*"` | RW root. |
| `--mcp --root .` (bez read/write) | deny-all; žádný implicitní grant. |
| `--mcp` bez root i bez autorizovaného sandboxu | Zachovat existující fail-fast pro chybějící scope. |
| Kterýkoliv ze tří dependent flags bez `--root` | fail-fast ve všech režimech. |

**Rozhodnutí doplňující zadání (konzervativní výchozí návrh):** MCP se samotným rootem nezískává automaticky RW; explicitní `--write-root "*"` jej udělí v rámci root. Přítomnost read nebo write parametru v lokálním režimu aktivuje explicitní politiku, chybějící druhý typ = deny. `restrictive-root` samo o sobě nemění oprávnění. Pokud aktuální SPEC rozlišuje zvláštní automation CLI, jeho default nesmí zdědit neomezené lidské oprávnění; použij stejný fail-closed princip jako MCP. Původní explicitně autorizovaný SandboxFS launch bez těchto čtyř flagů zachovej (scope je důvěryhodně uložená sandbox policy). Jakmile je uveden kterýkoliv ze tří dependent flags, explicitní root je povinný i tam. Žádný implicitní rozšiřující grant při kombinaci sandboxu a root politiky.

## 3. FC-AP-03 — Inicializace a restrictive_root

1. Zvalidovat konfiguraci a syntaxi cest před filesystem I/O. Odmítnout komponentu `..` před normalizací (ne pouhý substring). Nikdy `trim_start_matches(['.', '/'])`: ničí skryté názvy, absolutní cesty i důkaz traversal. V příkazových parametrech platí totéž; UI akce Parent se překládá na ověřenou navigaci a na rootu nedělá nic.
2. Otevřít a ukotvit existující root, prověřit typ a identitu; validovat read/write seznamy a jejich přístupnost pod root. Kanonizaci použít pro startup identifikaci a diagnostiku, ne jako jedinou ochranu před provedením operace. Ošetřit platformní prefixes, drive-relative, UNC/device/reparse varianty; bezpečně neřešitelné vstupy odmítnout.
3. `restrictive_root=true`: každý konkrétní grant je existující adresář, bezpečně dosažitelný a ukotvený. Chybějící, nedostupný, neadresářový, unikající nebo bezpečně neřešitelný kořen = startup fail.
4. `restrictive_root=false`: pokud grant dosud neexistuje, najít skutečně existující ověřený adresářový předek uvnitř root, fixovat jeho identitu a uložit zbývající komponenty jako pending grant. Vypsat lokální warning (MCP stderr). Pending grant nepovoluje přístup k obsahu předka, sourozencům ani jiným větvím. Read grant nevytváří adresáře; RW grant smí bezpečně materializovat výhradně svou deklarovanou cestu (včetně nutných chybějících adresářů na této přesné cestě). Kolize, symlink, změna identity, permission denied nebo jiná I/O chyba nesmí být interpretována jako „neexistuje“.
5. Při materializaci pending grantu kontrolovat každou komponentu vůči stabilním handles; nově vytvořený/bezpečně otevřený grant ukotvit. Po záměně či odstranění již ukotveného grantu nevytvářet potichu nový grant; odmítnout a vyžádat novou důvěryhodnou inicializaci. `restrictive_root=false` není vypnutí symlink kontroly, není UNSAFE MODE.

## 4. FC-AP-04 — Engine, VFS a platformní enforcement

**Invariant:** žádný příkaz, frontend, provider, worker, batch, recovery ani provozní režim nesmí rozšířit autorizovaný Context.

Použít jedinou normalizovanou immutable session policy (např. `RootSet::DenyAll | AllWithinRoot | Paths`, stabilní handles a oddělené pending grants). Skutečná jména typů přizpůsobit projektu. Context je vytvořen důvěryhodným launcherem, nikoliv příchozím MCP payloadem. Policy lze inspectovat, ne měnit v relaci. Žádný přenos práv mezi session, žádná změna přes settings, attach, keymap, generic execute, batch nebo změnu panelu. Interní runtime stav identit a pending grantů lze bezpečně materializovat, nikoliv měnit deklarovaná oprávnění.

```text
GUI HW/SOFT | CLI | MCP | TUI (future)
                ↓
Immutable authorized session Context
                ↓
Command Engine: typy, capabilities, deklarace přístupů
                ↓
Scoped VFS / platform handles: skutečné I/O enforcement
                ↓
LocalFS / ArchiveFS / SandboxFS
```

Kontrolovat při každém I/O, ne pouze při přijetí commandu. Plán, queue, async worker, watcher, preview, thumbnail, search, archive entry, recovery a commit nesmí pracovat s neověřenou host cestou. Používat stabilní handles/descriptor-relative operace; na Linuxu existující platform layer a vhodné `openat2`, `openat`, `mkdirat`, `unlinkat`, `renameat2` apod. Způsob resoluce musí odpovídat deklarované politice, včetně kontroly mount boundaries a no-follow. Bezpečný fallback pouze po ověření ekvivalentních invariantů; jinak fail closed. `canonicalize` → `starts_with` → běžné path-based otevření není dostatečné. Kanonické komponentové porovnání lze využít při mapování a preflightu, ne jako záruku TOCTOU.

Konzervativní implementační profil v1.0:

- V omezené relaci nepřecházet symlinky/junction/reparse points, pokud nelze bezpečně prokázat a vynutit povolenou resoluci. Pro první řez zakázat následování symlinků i uvnitř root; odkazy směřující ven, dangling odkazy a magic links se nesmí využít k přístupu. Mutace samotného odkazu mířícího ven nebo neověřitelného odkazu odmítnout. Žádná tichá změna chování neomezeného režimu.
- Mount/bind mount je samostatná hranice: žádný implicitní průchod v omezeném režimu. Povolí-li jej explicitní grant, platforma musí umět bezpečně připnout jeho identitu a kontrolovat hranice; jinak odmítnout. Detekovat změnu identity root/grantu/předků. Hardlinky: nepřepisovat ani neměnit metadata sdíleného inode; v prvním řezu konzervativně odmítnout mutace víceodkazových souborů, bezpečnost čtení takových položek samostatně vyhodnotit a dokumentovat (path policy sama neprokazuje původ inode). Bez zvláštní autorizace nevytvářet hardlinky ani speciální soubory v omezené relaci; zařízení, FIFO a sockets neotevírat jako běžný obsah.
- Závody s nepřátelským host procesem (rename předka, přesun otevřeného adresáře, výměna mountu, link swap) zahrnout do threat modelu. Použití handle samo nezaručuje neměnnou polohu adresáře ve jmenném prostoru. Revalidace, kernel guarantees a fail closed, kde nelze bezpečně provést konkrétní operaci; dokumentovat hranici garancí proti externí souběžné mutaci. Nesmí se deklarovat plná OS izolace na základě prosté path kontroly.
- Rekurzivní copy/move/delete, multi-rename, globální search, archive unpack: ověřovat jednotlivé položky a skutečné zdroje/cíle. Preflight pokud možné; zpracování nikdy nezapisuje mimo scope. Pokud již proběhly autorizované kroky, vrátit pravdivý Partial/RecoveryRequired dle existujícího modelu, ne předstírat globální rollback.
- Interní cache, journal, konfigurace, privátní staging a trash vyžadují explicitně oddělenou interní službu, pevné lokace, žádné uživatelsky ovládané host cesty a žádné zpřístupnění přes MCP. Trash nesmí fungovat jako obecná výjimka pro zápis mimo root; pokud není bezpečný scoped trash možný, odmítnout (nikdy fallback na permanent delete). Obnova z koše a journalu musí respektovat původní i efektivní aktuální autorizaci; nesmí se obnovovat staré joby pod jinou politikou implicitně.
- Root policy se aplikuje na logické VFS cesty i fyzické hranice provideru. ArchiveFS ověřuje kontejner i entry path, nested archive, staging a extrakční cíl. SandboxFS omezuje base/overlay odděleně; při commit navíc explicitní lidská autorizace a write scope cílové session. Git VFS (budoucí etapa) nepřipojovat implicitně mimo root; žádná změna schváleného Git rozsahu.

### 4.1 Permission matrix

| Operace | Minimum |
|---|---|
| list/stat/read/find/view/metadata | R; syntetické ancestors jen filtrovaná navigace |
| copy | R source + W destination |
| move/rename | W source + W destination (W implikuje R) |
| mkdir/create/write/delete/trash | W dotčené cesty a autorizované provedení přes parent handle |
| multi-rename | W všechny skutečné zdroje/cíle |
| archive pack/unpack | R vstup + W výstup; všechny entries a container policy |
| změna existujícího archivu | pouze pokud již podporováno; W container + entry policy |
| SandboxFS commit | zvláštní lidská capability + write policy cíle + stávající validace/recovery |
| external launch | samostatná capability; v SandboxFS zákaz; ne implicitně z R/W |

W grantu konkrétního podstromu neuděluje obecné W jeho rodiči ani povolení posunout či smazat samotný ukotvený root/grant. Parent handles používat pouze jako interní mechaniku schválených operací; žádné rozšíření přístupových práv. Zakázaná jména nezpřístupňovat přes chybové hlášky, metadata, historii ani progress.

## 5. FC-AP-05 — Oddělené bezpečnostní vrstvy

| Vrstva | Odpovědnost |
|---|---|
| Virtual root / Access Policy | Kde smí relace navigovat, číst a zapisovat. |
| Capability Policy | Jaké typy operací smí provést. |
| SandboxFS | Kam se promítnou změny; CoW, journal, quota, commit/discard. |
| Safe / Unsafe režimy | Renderer/recovery/provozní garance dle již schválené definice. |
| OS permissions | Skutečná oprávnění procesu; FileCraft je nezvyšuje. |

Výsledná oprávnění jsou průnikem relevantních vrstev, nikoliv sjednocením. UNSAFE MODE nesmí vypnout root, read/write, sandbox, capability, credential nebo commit policy. Pokud uživatel spustí FileCraft s vyššími OS právy, nevzniká automaticky vyšší aplikační grant. Aplikační izolace se nevztahuje na jiné nástroje agenta, externí shell, síť ani jiné procesy. Pro omezené relace žádné implicitní externí otevírání; i samostatně autorizovaný externí proces není automaticky izolován FileCraftem. Žádná telemetrie, žádné nové služby nebo závislosti.

## 6. FC-AP-06 — Permanentní indikátor, kompaktní UI

V každé relaci s root/access omezením musí v horní nebo spodní liště po celou dobu svítit jediný kompaktní, kliknutelný indikátor, například `RESTRICTED SESSION ▾`. Označení nesmí být závislé na `restrictive_root=true`: i false může znamenat přísně omezený scope. Indikátor nesmí skrýt téma, přepnutí panelu, tab, resize ani běžný layout. Safe Mode, SandboxFS a UNSAFE indikátory zůstávají nezávislé.

```text
┌ FileCraft ─────────────── [ RESTRICTED SESSION ▾ ] ┐
│ /src [RO]                 │ /output [RW]           │
│ ...                       │ ...                    │
└ F3 View  F4 Edit  F5 Copy  F6 Move  F7 Mkdir ...    ┘

Po rozkliknutí / klávesové aktivaci:
┌ Access Policy ──────────────────────────────────┐
│ ROOT                  /home/user/Documents     │
│ READ ROOTS (2)         ./src                     │
│                       ./data                    │
│ WRITE ROOTS (1)        ./output [pending]        │
│ RESTRICTIVE ROOT      FALSE                     │
│ Write implies read.  Session policy: read-only. │
│                                       [Close]   │
└─────────────────────────────────────────────────┘
```

- Není třeba trvale vypisovat všechny cesty do lišty. Detail až po rozkliknutí, zavíratelný, pouze read-only, přístupný klávesnicí; layout respektuje existující UI toolkit a téma. Žádný nový nezávislý GUI systém.
- Detail ukazuje root, úplné read/write seznamy (ne nepravdivý výřez), `restrictive_root` true/false, případně pending stav a skutečné efektivní defaulty (`ALL WITHIN ROOT`, `NONE`). Explicitní read a implicitní read díky write rozlišit. Kompaktní souhrn může uvádět počty, není povinný.
- Počítat se stovkami až tisíci cest: bounded scrollovatelný detail, virtualizace dlouhých seznamů, zobrazení celé dlouhé cesty (horizontální scroll/wrap/detail), bez deformace panelů. Nealokovat render prvky pro celý velký seznam na každý frame.
- Panel zobrazuje RO/RW/DENIED podle skutečně dosažitelné lokace; syntetický předek není RW. Indikátor a detail čtou jeden engine snapshot skutečné policy, nikoliv samostatně parsované argv. UI může nabídnout disabled actions, ale enforcement zůstává v jádře.
- Povinné HW/SOFT v v1.0; TUI až ve schválené TUI etapě, se stejnou sémantikou. CLI `inspect` a MCP `inspect_state` poskytují ekvivalentní strukturovaná data, případně paginovaná. MCP nesmí zbytečně vystavovat fyzické host cesty, privátní handles/cache nebo údaje o nepovolených větvích; ukazuje virtuální root a logické grants. Lidský lokální detail ukazuje skutečný zvolený root. Neznečistit MCP stdout bannerem.

## 7. Příklady akceptačního použití

```sh
# Táta: obyčejný správce souborů, jen vlastní fotografie
filecraft --gui --root "$HOME/Pictures"

# AI třídí kopie fotografií; originaly nesmí měnit
filecraft --mcp --root "$HOME/Pictures" \
  --read-root ./Originals --write-root ./Organized

# Lokální Llama / code audit: jen čtení projektu
filecraft --mcp --root "$HOME/projects/FileCraft" --read-root '*'

# DevOps: pouze existující vstup a výstup
filecraft --mcp --root /srv/jobs --read-root ./input ./docs \
  --write-root ./output --restrictive-root

# Plné RW uvnitř explicitně zvoleného projektu
filecraft --mcp --root . --write-root '*'

# Chyba při startu, včetně false
filecraft --mcp --read-root ./src
filecraft --gui --restrictive-root=false
```

Příklady předpokládají aktuální unified launcher; pokud jsou binárky oddělené, zachovat jejich schválené jméno/dispatch a stejný kontrakt. FileCraft není AI fotoanalytik: agent používá existující metadata/obsahové nástroje; nový EXIF analyzátor, deduplikátor ani AI engine tímto nejsou zadány.

## 8. Povinné TDD / akceptační testy

Každý řádek = skupina samostatných pozitivních a negativních testů, skutečně registrovaných v Cargo harnessu. Použít dočasné adresáře, oddělené sentinel files a neprivilegované testovací účty/fixtures; žádný test nad skutečnými soukromými adresáři. Tam, kde chybí kernel feature či oprávnění, reportovat BLOCKED/NOT RUN, nikoliv PASS.

| Test ID | Scénáře a očekávání |
|---|---|
| AT-FC-AP-01A | Všechny dependent flags bez root, včetně `false`, `0`, `""`, `"*"`; exit 2, bez inicializace worker/GUI/MCP, žádná mutace. Root-only, chybějící/neadresářový root, neplatná root syntaxe. |
| AT-FC-AP-01B | Vícehodnotové, opakované a equals formy; mix, whitespace v cestě, raw OS path, názvy s pomlčkou, `--`, neznámý flag, duplicitní root, konfliktní wildcard/empty, chybějící hodnota. |
| AT-FC-AP-01C | Všech pět boolean zápisů, default, shodné/konfliktní opakování, neplatné hodnoty, žádný shell/JSON reinterpretation. |
| AT-FC-AP-02A | Celá matice §2.1, W=>R, implicitní defaulty, prefix sibling `src` vs `src2`, wildcard relativní k root; absolutní grant mimo root odmítnut. |
| AT-FC-AP-02B | Root-only GUI dva panely, Parent na `/`, taby, disk switch, address bar, historie, bookmarks, saved session; žádný escape. Syntetická navigace do povoleného hlubokého podstromu bez úniku sousedů a metadat. |
| AT-FC-AP-03A | `.ssh`, `.git`, `backup..zip`, `.`, root `/`, traversal komponenty, absolutní/relativní cesty; OS-specific prefixes dle backendu; žádné trimování významu cesty. |
| AT-FC-AP-03B | Restrictive true: existující grant PASS, neexistující/nedostupný/neadresářový FAIL. False: pending grant, warning, přesná materializace více úrovní, odmítnutí sibling mkdir/delete, nedostupnost není missing, R-only nevytváří. |
| AT-FC-AP-04A | Symlink dovnitř/ven dle zvoleného profilu, dangling a magic link, symlink v předku, odkaz jako cíl delete/copy, hardlink mutace a speciální soubor, mount/bind mount a změna root identity. |
| AT-FC-AP-04B | Deterministická race injection mezi plánem a I/O + reálný TOCTOU stress: symlink swap, rename parent/root, pending grant swap, destination swap, mount identity; externí sentinel nezměněn a nečten v rámci deklarovaného threat modelu. |
| AT-FC-AP-04C | Copy R→W pozitivní, W→R move zakázaný, rename source i dest, delete, mkdir, trash/restore, archive container a entry traversal, nested archive, recursive job, multi-rename, partial/cancel a recovery. |
| AT-FC-AP-05A | Pokusy změnit Context přes MCP params, generic execute, batch, config, attach, spoofed session, queue/restart, UNSAFE a safe mode. Bez rozšíření práv. |
| AT-FC-AP-05B | Sandbox overlay, quota, commit/discard, explicitní root + sandbox scope intersection, nepovolený commit, external launch capability, interní staging neviditelný; dosavadní sandbox-only launcher regresní test. |
| AT-FC-AP-06A | Reálné HW/SOFT GUI interakce: indikátor permanentní, detail otevřít/zavřít myší i klávesnicí, přesná data z Context, RO/RW, resize/theme/tabs, false stále restricted, nelze upravit. |
| AT-FC-AP-06B | Stovky/tisíce grants, dlouhé cesty, scroll až na poslední, virtualizace, rozumné alokace a nezablokovaná UI. Budoucí TUI kontrakt přes headless harness; reálný TUI test až v TUI etapě. |
| AT-FC-AP-06C | CLI/MCP inspect parity, paginace, redakce interních/host údajů, čisté MCP stdout při warning a chybě, denied příkazy bez úniku metadata. |
| AT-FC-AP-REG | Všechny existující testy; neomezený file manager, oba renderery, safe mode, low disk/UNSAFE, existing operations, sandbox, archive read-only, launcher dispatch. Žádné oslabení stávajících testů. |

Povinné regresní testy s konkrétními očekáváními, ne pouze mock vracející PASS. Testy skutečného filesystemu oddělit od fake FS a fault injection. Chování, které nelze bezpečně vynutit, nesmí být exponováno jako funkční restricted operation. Nepoužívat odmítnutí všech operací jako náhradu za požadovaný pozitivní use case.

## 9. Implementační plán a výstupy

Zachovat aktuální číslování a pořadí roadmapy; níže jsou pracovní řezy ADDONu, nikoliv nové schválené hlavní etapy:

1. **AP.A — Contract & parser:** aktualizovat SPEC, identifikovat dosavadní root policy, testy parseru a defaultů; zavést jediný typ Contextu a startup gate.
2. **AP.B — Local enforcement:** root namespace, stabilní handles, pending roots, oprávnění, queue/worker integrace a hostile testy. Linux první. Zachovat bezpečný standardní režim.
3. **AP.C — Provider parity:** aplikovat scope na existující VFS, SandboxFS, archive, CLI/MCP a inspect ve stávajících etapách. Nepředbíhat vývoj neschválených providerů.
4. **AP.D — UI:** permanentní kompaktní indikátor, detail/scroll, HW/SOFT, testy. TUI pouze frontend-neutral data a budoucí TODO.
5. **AP.E — Release gate:** end-to-end pozitivní a negativní scénáře, hostile testy, regresní testy, ECO měření běžné navigace/copy a velkých grant seznamů. Žádné nové externí závislosti bez souhlasu.

Podle dostupné roadmapy zasahuje AP.A/B do FC.01–03 a již dokončeného GUI řezu (regrese), AP.C navazuje na FC.05–09, AP.D do GUI a FC.10, AP.E do FC.11. Claude upraví přiřazení podle aktuálního checkoutu a popíše rozdíl. Root/access policy je v1.0 release blocker; TUI, Windows/macOS a Git fáze tímto nepřesouváme do Linux v1.0.

Dodej změny zdrojů, aktualizované `SPEC.md`, `ROADMAP.md`, `REPORT.md`, skutečně spustitelné testy (RED/GREEN evidence), seznam změněných modulů a případné migrace CLI/konfigurace. Povinné standardní checks dle stávajícího ZADANI: fmt, clippy, workspace debug/release testy, relevantní feature/renderer kombinace a offline build; uvést skutečné příkazy, výsledky, známé limity a blokery. Neoznačovat NOT RUN jako PASS. Změny mimo tento ADDON neprovádět. Pokud bezpečnostní/ergonomický konflikt nelze vyřešit v daném threat modelu bez změny kontraktu, reportuj konkrétní problém a navrhni řešení ke schválení, ne tiše oslabit scope.

**One Engine. Explicit Root. Least Privilege. No Surprises.**
