# G.00 — audit závislostí pro Git VFS (v1.1)

## Rozhodnutí (D-36, uživatel 2026-12-12, WIP)

**Engine = systémový `git` (≥ 2.32), transporty SSH i HTTPS, implementuje se nejdřív SSH (G.0R), HTTPS hned za ním (G.0H). Žádná nová závislost z crates.io.** Varianty s gitoxide níže (A–E) se nepoužijí. Zůstávají jako podklad, proč: i nejmenší síťový gix je +85 balíků, HTTPS přes gix +17 až +83 balíků a C (`ring`, `aws-lc-sys`, libcurl), Secret Service +62. Se systémovým gitem je HTTPS bez závislostí; cena se přesouvá do helperu brokeru a testovací HTTPS infrastruktury (G.01, G.0H).

### Ověření izolace systémového gitu

`docs/g00/git-isolation.sh` (offline, bez sshd; falešný `ssh` loguje argv a spouští lokální `git-upload-pack`; stejný postup poslouží testům G.0R). Git 2.43.0: **11/11 PASS**:

- konfigurace jen z příkazové řádky (`env -i`, `GIT_CONFIG_NOSYSTEM`/`GIT_CONFIG_SYSTEM`/`GIT_CONFIG_GLOBAL=/dev/null`, prázdný `HOME`); otrávený `~/.gitconfig` (sshCommand, `!` helper) se neuplatní;
- **past:** git spuštěný uvnitř cizího repozitáře čte jeho `.git/config` (`core.sshCommand` útočníka) → vždy `--git-dir=<cache>`, pracovní adresář mimo repa a `GIT_CEILING_DIRECTORIES`;
- `core.sshCommand="<ssh> -F <gen> -o BatchMode=yes"` + `ssh.variant=ssh`: ssh dostane `-F <gen> -o BatchMode=yes -o SendEnv=GIT_PROTOCOL host git-upload-pack '<path>'`, **`ssh -G` se nespouští**;
- `clone --bare --filter=blob:none` přes `ssh://` (server musí mít `uploadpack.allowFilter`; jinak git filtr s varováním ignoruje a stáhne vše), `ls-tree -r -l -z`, `cat-file --batch` s líným dotažením blobu (každé dotažení = nové spojení ssh → pro F5 mnoha souborů dávkové dotažení);
- `protocol.allow=never` + `protocol.ssh.allow=always`: `file://` i `ext::` odmítnuty, žádný sentinel nevznikl.

Minimální verze **2.32** (v ní přibyly `GIT_CONFIG_GLOBAL` a `GIT_CONFIG_SYSTEM`; Ubuntu 22.04 má 2.34, Debian 12 2.39). Verzi kontrolovat při startu mountu (`git --version`), starší = strukturovaná chyba, ne pokus.

**NOT RUN:** skutečný OpenSSH (`ssh` ani `sshd` v prostředí nejsou) — `-F` s generovanou konfigurací, host key, agent, `SSH_ASKPASS`; HTTPS; git < 2.43; aarch64; N4020.

Další body pro G.0R/G.01: `GIT_NO_LAZY_FETCH=1` pro čtení bez sítě (ověřeno, chybějící blob = chyba, ne pokus o spojení); `core.sshCommand` git spouští přes `sh`, takže cesty v něm musí být bez speciálních znaků (generovat jen z vlastního cache adresáře) nebo použít `GIT_SSH` s vlastní obálkou; `credential.helper=` vyprázdní seznam helperů (pro HTTPS pak jen helper brokeru absolutní cestou).

---

## Původní audit závislostí (gitoxide) — překonán D-36

Stav k 2026-12-12. Podklad k rozhodnutí uživatele (D-08, D-21, D-22, SPEC §17). **Nic se nevendoruje ani nepřidává do workspace, dokud to uživatel neschválí.** Graf FileCraftu (`Cargo.lock`, `vendor/`) se tímto krokem nemění.

## Metoda

- Varianta = samostatný projekt mimo repo s danými závislostmi; `cargo generate-lockfile` + `cargo metadata --filter-platform x86_64-unknown-linux-gnu`, jen normální a build závislosti (bez dev-deps).
- „Nové“ = dvojice (jméno, verze), která v `Cargo.lock` FileCraftu ještě není. „Jiná verze“ = balík už máme, ale v jiné verzi (duplikát v grafu).
- Velikost = zdrojové soubory nových balíků z crates.io; „po prořezu“ = bez `tests/`, `benches/`, `examples/` (jako `scripts/prune_vendor.py`). Stuby jiných platforem nejsou započtené (v `vendor/` by přibyly jen jako `Cargo.toml` a licence).
- „C kód“ = balík `*-sys` nebo build skript přes `cc`/`cmake`/`pkg-config`.
- Skript: `scripts/g00_measure.py` (spouštět mimo repo, potřebuje crates.io). Surová data: `docs/g00/measure.json`.
- Sonda `docs/g00/probe.rs` (+ `probe.Cargo.toml`) s doporučenou sadou: `gix::open_opts(…, Options::isolated())`, strom HEAD commitu, SSH `ref_map` s `with_credentials(|_| Ok(None))`, `ureq` + `rustls`/`ring` s `proxy(None)`, Secret Service store, `zeroize`. **Release build PASS** (stable 1.97), běh nad mělkým klonem FileCraftu vypsal strom HEAD. `ldd`: jen `libc`, `libgcc_s`.
- **NOT RUN:** MSRV 1.95 (toolchain nejde stáhnout), skutečné spojení SSH/HTTPS (G.0R/G.02), Secret Service proti běžícímu démonovi, aarch64, ECO měření na N4020.

Verze ke dni měření: gix 0.91.0 (gix-transport 0.63.0), ureq 3.6.0, rustls 0.23.49, ring 0.17.14, rustls-webpki 0.103.17, rustls-native-certs 0.8.5, keyring-core 1.1.0, zbus-secret-service-keyring-store 1.0.1, secret-service 5.2.0, zbus 5.19.0; `zeroize` 1.9.2 už v grafu je.

## Výsledky

| Varianta | Nových balíků (jiná verze) | Velikost / po prořezu | C kód | Poznámka |
|---|---|---|---|---|
| **gix, jen SSH + file** (`blocking-network-client`, `sha1`, `revision`, bez default) | 85 (6) | 27,3 / 26,5 MiB | žádný | zlib přes čistě rustové `zlib-rs`, SHA-1 přes `sha1dc` |
| gix + HTTPS přes `reqwest` + rustls | 168 (12) | 129,9 / 122,4 MiB | `aws-lc-sys`, `ring` | tokio, hyper, h2, quinn (HTTP/3), ICU |
| gix + HTTPS přes `curl` + rustls | 112 (9) | 119,2 / 118,1 MiB | `curl-sys`, `libz-sys`, `aws-lc-sys`, `ring` | libcurl v C |
| gix SSH + **vlastní `Http` nad `ureq` + rustls/`ring`** | 102 (9) | 40,4 / 39,3 MiB | `ring` | HTTPS samo přidá 17 balíků, ~13 MiB |
| rustls/`ring` + `rustls-native-certs` samotné | 11 (3) | 10,7 / 10,6 MiB | `ring` | `ring` 7,4 MiB |
| Secret Service: `keyring-core` + zbus store, **bez šifrování** | 46 (2) | 7,6 / 6,1 MiB | žádný | tajemství po D-Bus v „plain“ session — **nevhodné** |
| **Secret Service: zbus store + `rt-async-io-crypto-rust`** | 62 (2) | 9,5 / 7,6 MiB | žádný | DH + AES-CBC + HKDF (RustCrypto); runtime async-io (ne tokio) |
| Secret Service přes `libdbus` (`dbus-secret-service-keyring-store`) | 5 (0) | 5,6 / 5,5 MiB | `libdbus-sys` | C knihovna + `-dev` hlavičky při buildu |
| kernel keyutils (`linux-keyutils-keyring-store`) | 3 (0) | 0,3 MiB | žádný | není persistentní přes restart; pro Persistent nestačí |
| **Doporučená sada celkem** (řádky tučně + `zeroize`) | **164 (11)** | **49,9 / 46,9 MiB** | jen `ring` | licence vše MIT/Apache/ISC/BSD-3/Zlib/Unicode-3.0/Unlicense-OR-MIT |

- Vendor dnes 118,6 MiB → s doporučenou sadou odhadem **~165 MiB** (+40 %).
- Sonda: stripped binárka 8,0 MiB (prázdný Rust program 0,33 MiB) → odhad přírůstku binárky **≤ 7,7 MiB** (horní mez; FileCraft už část sdílí). Dnešní `filecraft` 20,6 MiB.
- Duplikáty verzí (doporučená sada): `bitflags` 1.3.2, `hashbrown` 0.14.5 a 0.16.1, `getrandom` 0.2.17 (z `ring`), `parking_lot` 0.13 / `parking_lot_core` 0.10 / `lock_api` 0.5, drobné posuny `cc`, `find-msvc-tools`, `indexmap`, `tracing-core`. Část zmizí sjednocením verzí při vendoringu.
- Největší nové balíky: `ring` 7,4 MiB, `gix-encoding` 6,0 MiB (tabulky kódování přes `gix-filter`/atributy), `jiff` 3,6 MiB, `gix` 1,8, `rustls` 1,7, `bstr` 1,6, `typenum` 1,2.
- `ring` obsahuje C a assembler (kryptografická primitiva, ne TLS); potřebuje jen `cc`, které build už vyžaduje. Čistě rustový poskytovatel kryptografie pro rustls zatím není produkční. „Žádné C TLS“ z D-22 je tím splněno (TLS = rustls), ale ne „žádné C vůbec“.

## Zjištění k bezpečnostním požadavkům (§17)

1. **`ssh -G` (O-GIT-05):** gix ho spustí jen pro neznámý SSH program bez nastaveného `kind`. Výchozí `ssh` → `ProgramKind::Ssh` bez `-G`. Konstruktor SSH transportu v gixu je ale `pub(crate)` a **`-F <generovaná>` předat neumí**. Řešení bez forku: FileCraft sám spustí `ssh -F <gen> … host git-upload-pack '<path>'` (bez shellu) a rourky předá `gix_transport::client::git::blocking_io::Connection::new` → `Remote::to_connection_with_transport`. Tím drží celý příkazový řádek a prostředí procesu.
2. **Credential helpery (GIT-AUTH-04, §17.2):** `blocking-network-client` povinně táhne `gix-credentials` a `gix-prompt` (umí spouštět helpery a askpass). Spustí se jen přes `configured_credentials`. Ochrana: repozitář otevírat `gix::open::Options::isolated()` (žádný systémový/globální config ani proměnné prostředí) a vždy `Connection::with_credentials(broker)`. Doporučený test: zakázaný helper v izolované konfiguraci a sentinel, že se nespustil.
3. **HTTPS:** obě vestavěné HTTP cesty gixu porušují cíle D-08/D-22 (reqwest ~122 MiB s tokiem a `aws-lc-sys`; curl = C). Navrhuji vlastní implementaci traitu `gix_transport::…::http::Http` (GET/POST, 401 → `AuthenticationRequired`) nad `ureq` s `rustls`/`ring`. Napojení `connect_http(..)` → `to_connection_with_transport`. Přesměrování gix-transport validuje proti `base_url` (GIT-AUTH-05), test na redirect na cizí host je nutný.
4. **`ureq` čte proxy z prostředí** (`Proxy::try_from_env()` ve výchozí konfiguraci) → nastavovat `proxy(None)`, případně proxy jen z explicitní konfigurace mountu (GIT-AUTH-04/07).
5. **Kořenové CA:** `rustls-native-certs` čte systémové úložiště (čisté Rust, `openssl-probe` jen hledá cesty). Vlastní CA jen explicitní konfigurací (GIT-AUTH-07) = přidání do `RootCertStore` mountu.
6. **Secret Service (O-GIT-03):** zbus store bez crypto feature posílá tajemství nešifrovaně po session busu → zapnout `rt-async-io-crypto-rust`. Runtime je async-io (vlákno uvnitř zbus), ne tokio. Zbus je velký (≈ 60 balíků), ale čistý Rust; libdbus varianta je malá, ale C + `-dev` balík při buildu (proti DEPENDENCIES „žádné -dev balíky“).
7. **Ochrana paměti (O-GIT-04):** `zeroize` už v grafu; `mlock` + `MADV_DONTDUMP` přes `rustix` bez nové závislosti. `keyring-core` vrací heslo jako `String`/`Vec<u8>`, broker ho musí hned přesunout do `Secret` a originál vynulovat (kopie uvnitř zbus/secret-service nevyčistíme — zapsat jako omezení, „bez slibu absolutní ochrany“).
8. **SSH agent a `ssh_config` (O-GIT-05):** žádná nová závislost není nutná (vlastní minimální parser a výpis identit agenta), jak navrhuje §17.2.
9. **MSRV:** gix 0.91 vyžaduje Rust 1.95 = pin projektu (bez rezervy: další verze gixu může MSRV zvednout). ureq 1.85, keyring-core 1.85, zbus store 1.88, zbus 1.87.
10. **Údržba:** gix je 0.x s častými breaking releases (~měsíčně) → pinovat a aktualizovat jen přes `scripts/update-vendor.sh` po vlastním kroku.

## Návrh ke schválení (D-08)

| # | Rozhodnutí | Návrh |
|---|---|---|
| A | Git engine | `gix` 0.91, `default-features = false`, features `blocking-network-client`, `sha1`, `revision`; vlastní SSH spawn (bod 1) a vlastní HTTP (bod 3). |
| B | HTTPS | `ureq` 3 (`rustls-no-provider`) + `rustls` 0.23 (`ring`, `std`, `tls12`) + `rustls-native-certs` 0.8. Odmítnout `reqwest` i `curl`. |
| C | Persistent tajemství na Linuxu | `keyring-core` 1 + `zbus-secret-service-keyring-store` 1 s `rt-async-io-crypto-rust`. Alternativa C2: libdbus (menší, ale C). |
| D | Paměť | `zeroize` (už máme) + `rustix`; žádná nová závislost. |
| E | Rozsah G.0R | Začít jen SSH + file (85 balíků, bez C) a HTTPS přidat v G.02 — umožní schválit A dřív než B/C. |

Celkem při A+B+C: +164 balíků, ~47 MiB ve `vendor/`, binárka +≤ 7,7 MiB, jediný C kód `ring`. Jen A (varianta E): +85 balíků, ~27 MiB, bez C.

**Čeká na uživatele:** schválení A–E (nebo úpravy). Po schválení: SPEC §17.2 doplnit o rozhodnutí (nové D-36), vendoring přes `scripts/update-vendor.sh`, `DEPENDENCIES.md`, `verify-vendor`, `release-audit`, a pak G.0R striktně TDD.
