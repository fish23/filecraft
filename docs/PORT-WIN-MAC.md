# Port na Windows a macOS: co je potřeba

Průzkum z 2026-12-31 nad commitem `a710b35` (1.0.0-rc3). Kód FileCraftu se při něm neměnil.
Navazuje na SPEC §1.3, D-03, D-10, D-15 a D-18.

## 1. Závěr

- **macOS je menší práce než Windows.** Většina unixové vrstvy se použije znovu.
- **Windows potřebuje nový souborový backend**, vlastní terminál (ConPTY) a rozhodnutí o cestách.
- **GUI není překážka.** winit, egui, GL i CPU renderer se přeloží pro oba systémy.
- Přeložit se to dá rychle. Hlavní práce je v chování, které překladač nehlídá (§4).

## 2. Jak se to měřilo

V kopii mimo repozitář byl `cargo check` (Rust 1.100.1) spuštěn pro `x86_64-pc-windows-msvc`,
`aarch64-pc-windows-msvc`, `aarch64-apple-darwin` a `x86_64-apple-darwin`. Backend platformy a
pseudoterminál nahradily prázdné funkce, `std::os::unix` na Windows náhradní traity a kód
z `dormant/` se zapojil.

| Co | Windows | macOS |
|---|---|---|
| `filecraft`, `filecraft-cli`, `filecraft-mcp` s náhradami | přeloží se (x86_64, ARM64) | přeloží se (Apple Silicon, Intel) |
| winit, egui-winit, softrender, glhost | přeloží se | přeloží se |
| `platform`: linuxový backend | nepoužitelný, píše se nový | 24 chyb |
| `platform`: společné soubory (`launch.rs`, `log.rs`) | 13 chyb | 0 |
| `terminal` | 16 chyb, píše se nový | 5 chyb |
| `engine` / `vfs` / `ops` / `git` / `sandbox` | 27 / 23 / 11 / 9 / 4 chyby | 0 |
| `model`, `serve`, `thumbs`, `frontend`, `mcp`, `tui`, `ui-egui`, `apps` | 0 | 0 |

Počty jsou spodní odhad: po opravě prvních chyb může překladač ukázat další.

**NOT RUN:** linkování, spuštění, testy ani okno na Windows a macOS. Přeložený kód není důkaz
funkčnosti (SPEC §1.3).

## 3. Zásahy do kódu

### 3.1 Společná příprava (dělá se na Linuxu, chování se nemění)

| Kde | Co |
|---|---|
| `crates/platform` | Rozdělit `linux.rs` na společnou unixovou část a linuxové zvláštnosti (`openat2`, `statx`, `mountinfo`, inotify). `compile_error!` padne, až budou backendy. |
| `ops`, `engine`, `vfs`, `git`, `sandbox`, `apps/filecraft` | Přesunout `std::os::unix` do `platform`: převod cest a bajtů, „je to pořád náš soubor“ (dnes `dev`+`ino` přes `MetadataExt`), soukromá složka a soubor, práva, `read_at`. |
| `engine/launch.rs`, `context.rs`, `sandbox/lib.rs`, `vfs/lib.rs` | Jedna funkce pro složky nastavení, stavu, cache a dat. Dnes se `XDG_*`/`HOME` čte na několika místech. |
| `platform/caps.rs` | `capabilities()` dnes nevolá nikdo kromě testu. Doplnit `trash`, `atomic_noclobber_rename`, `reparse_points` a začít se podle nich rozhodovat. |
| `xtask/audit.rs` | Audit hledá jen `cfg(...)`. Použití `std::os::unix` a cesty jako `/proc`, `/dev` mu unikají. Doplnit. |
| `testkit` a testy | 63 ze 158 testových souborů používá unixové prostředky (FIFO, `unshare`, `setpriv`, `/bin/sh`, symlinky, práva). Projít a označit, co platí všude a co jen na Linuxu. |

### 3.2 Souborová vrstva (`platform`)

| Funkce | Linux dnes | macOS | Windows |
|---|---|---|---|
| Otevření relativně ke složce | `openat`, omezeně `openat2` | `openat` + `O_NOFOLLOW` po jedné složce; `openat2` neexistuje | `NtCreateFile` s `RootDirectory` |
| Nenásledovat odkazy | `O_NOFOLLOW` | stejné | otevřít samotný reparse point a zkontrolovat jeho typ (symlink, junction, připojený svazek) |
| Omezená relace: jen původní mounty | ID mountu ze `statx` | ID není; snímek svazků a porovnání zařízení | svazek ve složce je reparse point, odmítne se |
| Přejmenování bez přepsání | `renameat2(NOREPLACE)` | `renameatx_np(RENAME_EXCL)`, už v `rustix` | `FileRenameInformationEx` |
| Přepsání otevřeného cíle | funguje | funguje | jen s `FILE_RENAME_POSIX_SEMANTICS`, jinak selže |
| Zápis na disk | `fsync` | `fsync` nestačí, je třeba `F_FULLFSYNC` (`fcntl_fullfsync`) | `FlushFileBuffers`; pro složky jiné záruky |
| Identita souboru | `dev`+`ino` | stejné | sériové číslo svazku + ID souboru; ReFS má 128bitové ID, `FileIdentity` má 64 |
| Výpis složky | `getdents` + `statat` | stejné | dávkově i s ID a časy, jinak bude pomalý |
| Sledování změn | inotify | kqueue nebo FSEvents | `ReadDirectoryChangesW` |
| Místa a disky | `mountinfo` | `getfsstat`, `/Volumes` | písmena disků, síťové cesty |
| Koš | XDG v `ops` | `NSFileManager.trashItem` | `IFileOperation` |
| Časové pásmo | `/etc/localtime` | stejné | registr/WinAPI; mapování na `TimeZone` |

Systémový koš na obou systémech bere **cestu, ne handle**. To nesplňuje dnešní pravidlo „jen
handle + jméno“, takže v omezené relaci má být nedostupný (`TrashUnavailable`).

### 3.3 Ostatní vrstvy

| Oblast | macOS | Windows |
|---|---|---|
| Terminál (`terminal/pty.rs`) | Nahradit `pipe2`, `TIOCGPTPEER`, `pidfd`; helper zůstává | Nový backend nad ConPTY, bez helperu |
| „Shell něco dělá“, „kde je shell“ | první funguje, složka shellu se nečte z `/proc` | ani jedno nemá přímou náhradu, viz rozhodnutí R5 |
| Vlastní cesta (`/proc/self/exe`) | `current_exe()` | `current_exe()` |
| Volba GUI/TUI (`graphical_session`) | dnes hledá `DISPLAY`, GUI by se odmítlo spustit | totéž, navíc R4 |
| Otevření dokumentu (`xdg-open`) | `open` | `ShellExecuteEx` |
| Shell a terminál (`$SHELL`, `/bin/sh`) | funguje | PowerShell / `cmd` |
| Hledání programů | aplikace z Finderu má krátký `PATH`, Homebrew v něm není | `PATHEXT` místo spustitelného bitu |
| Git (`git/run.rs`) | pevný `PATH` nezahrnuje `/opt/homebrew/bin` | pevný `PATH` a `/usr/bin`, `/dev/null`, uvozovky pro `sh`; po `env_clear` chybí `SystemRoot`; ssh agent je pojmenovaná roura |
| Skryté soubory | tečka + příznak `hidden` | atribut souboru, `is_hidden(jméno)` nestačí |
| Klávesy | Option píše znaky, takže zkratky s Altem potřebují jiné mapování; F-klávesy a Ctrl+šipky bere systém | bez zásadní změny |

### 3.4 Závislosti a stavba

- Zapojit `dormant/winit-platforms` a doplnit závislosti do `egui-winit` a `fc-atomic`.
- Úplné místo prázdných balíků ve `vendor/`: Windows 9, macOS 10, a k tomu nové balíky.
  Celkem přibližně +80 MiB (dnes 145 MiB), z toho polovina je `windows-sys` ve dvou verzích.
- `prune_vendor.py`, `update-vendor.sh` a `verify-vendor.sh` znají jen linuxové cíle.
- `scripts/package.py` skládá linuxový archiv. Windows potřebuje `.zip` s ikonou, macOS `.app`.

## 4. Co se přeloží, ale bude se chovat špatně

Tohle je nejnebezpečnější část. Každý bod potřebuje test napsaný předem.

1. **Velikost písmen.** Windows i macOS obvykle nerozlišují `Soubor` a `soubor`. Sandbox porovnává
   cesty po bajtech, takže by `soubor` vedl jako nový vedle `Soubor` v originálu a commit by ho
   mohl přepsat bez hlášeného konfliktu. Přístupová pravidla jsou výčet povoleného, tam jiné
   písmo přístup spíš odepře.
2. **Unicode v názvech.** Na macOS může být stejný název zapsaný dvěma způsoby (`é` jako jeden
   nebo dva znaky). Totéž riziko jako u bodu 1.
3. **Názvy na Windows.** `CON`, `NUL`, tečka nebo mezera na konci, `soubor:proud`, krátké názvy
   8.3 a `\` jako oddělovač. `single_name()` dnes odmítá jen `/`, NUL, `.` a `..`.
4. **Ztracená metadata.** Kopírování nepřenáší rozšířené atributy. Na macOS tím zmizí značky
   a karanténa, na Windows značka „staženo z internetu“, tedy bezpečnostní ochrana.
5. **Náhodná čísla.** `sandbox/lib.rs` čte `/dev/urandom`, na Windows sandbox nevznikne.
6. **Obnova po pádu.** `ops/journal.rs` v záložní větvi hledá proces v `/proc`. Jinde vyjde
   „neběží“ a obnova by mohla sáhnout na rozdělanou práci.
7. **Zamčené soubory.** Na Windows může přejmenování i mazání selhat kvůli antiviru nebo
   indexování. `fc-atomic` opakování má, `DirHandle` ne.
8. **Soubory v cloudu.** OneDrive a iCloud mají zástupné soubory. Výpočet velikosti, náhledy nebo
   hledání by je mohly začít stahovat.
9. **Práva.** Windows nemá `mode`. Sloupec práv, kopírování práv a „soukromý soubor“ potřebují
   vlastní chování, ne tiché vynechání.
10. **Soukromí na macOS.** Přístup do Plochy, Dokumentů a Stažených povoluje uživatel. Odmítnutí
    se musí ukázat jako vysvětlená chyba, ne jako prázdná složka.

## 5. Rozhodnutí, která je potřeba udělat

| # | Otázka | Doporučení |
|---|---|---|
| R1 | `crates/*` mají `unsafe_code = "forbid"`. Volání WinAPI i `kevent` na macOS jsou `unsafe`; bezpečné `std::fs::Dir` je v Rustu 1.100 stále nestabilní. | Malý oddělený crate s bezpečným rozhraním, auditovaný jako dnes `glhost`. Zbytek zůstane bez `unsafe`. |
| R2 | Jak uvnitř zapisovat cesty na Windows. Lomítko a kořen `/` se řeší ve 40 souborech. | Uvnitř dál `/C:/Users/…`, převod jen na hranici `platform`. Kořen `/` ukáže disky. Zásah do ostatních vrstev bude výrazně menší. |
| R3 | Názvy, které nejsou platné UTF-16 | WTF-8 v `RawPath`; v JSON `path_wide_hex` podle SPEC §1.3. |
| R4 | Na Windows je program buď konzolový, nebo okenní. FileCraft je obojí. | Dva spustitelné soubory: `filecraft.exe` (okno) a `filecraft-tui.exe`. |
| R5 | Vestavěný terminál (Alt+T) na Windows | **Rozhodnuto 2026-12-31 (uživatel): první verze pro Windows bude bez něj**, ConPTY až v další. Příkaz do té doby vrátí výslovnou chybu. |
| R6 | Podepisování | macOS: účet Apple Developer a notarizace. Bez ní musí uživatel aplikaci povolit v nastavení. Windows: bez podpisu varuje SmartScreen. |
| R7 | Rozsah první verze | Nejdřív bez sandboxu a omezené relace. Zapnout je až s vlastními testy (SPEC D-18), do té doby výslovná chyba. |

## 6. Postup

Stav 2026-12-31:

- **macOS:** backend, terminál, systémový koš, sledování změn (FSEvents) a okno jsou zapojené a
  testy na skutečném macOS procházejí (`.github/workflows/filecraft-macos.yml`). 68 testů se tam
  přeskakuje: většinou omezená relace a sandbox (R7), zbytek jsou linuxové pomůcky testů. Sandbox,
  omezená relace a tedy i MCP server zatím výslovně odmítnou start. **NOT RUN:** okno na
  obrazovce, zkratky s Optionem, `.app`, podepsání.
- **Windows:** hotové `crates/winfs` (jediné místo s `unsafe` pro Windows) a nad ním
  `filecraft-platform`: disky, výpisy, publikování souborů, mazání, sledování změn, časové pásmo;
  testováno na x86_64 (`winfs` i na ARM64). **Chybí:** Koš (do té doby výslovná chyba), převod
  `vfs`, `ops`, `git`, `sandbox`, `engine` a aplikací z `std::os::unix`, okno.
- Jediný další `unsafe` je `crates/macsys` (složka shellu ve vestavěném terminálu na macOS).

1. **Příprava na Linuxu** (§3.1). Všechny dnešní brány musí zůstat PASS.
2. **macOS jádro:** souborová vrstva, CLI a TUI, testy na `macos-latest`.
3. **macOS GUI:** okno, koš, klávesy, terminál, `.app`.
4. **Windows jádro:** R1–R3, souborový backend, CLI, testy na `windows-latest`.
5. **Windows GUI:** okno, koš, TUI, `.zip`. Bez vestavěného terminálu (R5).
6. **Sandbox a omezená relace** na obou systémech, s testy z §4.
7. **ARM64 pro Windows, Intel pro macOS a vydání.** Nejdřív jako pre-release.

Každý krok jde samostatně do `fc-00`. Do kroku 7 se vydávají jen linuxové balíčky.
