# Agent v sandboxu

> **Upozornění: izolace platí jen tehdy, když je FileCraft jediný souborový nástroj agenta.**
> SandboxFS je aplikační izolace virtuálního souborového systému, ne sandbox procesu a ne bezpečnostní
> hranice operačního systému. Agent, který má vedle FileCraftu jiný nástroj se souborovým systémem
> nebo shellem (vlastní čtení a zápis souborů, terminál, jiný MCP server), originál obejde, a
> to včetně spuštění `filecraft-cli` jako vlastník. Než agentovi dáte originální data, ověřte, že mu
> FileCraft zůstal jediným způsobem, jak se k nim dostat.

Tento návod ukazuje, jak nechat AI agenta pracovat v kopii adresáře bez potvrzování každé operace
a jak pak jako člověk zkontrolovat výsledek a rozhodnout o změně originálu. Princip:
**uvnitř autonomie, rozhodnutí venku.** Agent mění jen vrstvu nad originálem; originál se změní
až vaším výslovným commitem.

Všechny bloky s označením `doctest=…` spouští automatický test (`cargo test -p filecraft-mcp --test doc`)
proti skutečným programům. `<id>` je identifikátor sandboxu a `/path/to/Workspace` adresář, který
si vyberete.

## 1. Spuštění serveru

Sandbox vznikne nad adresářem (base) a server se na něj naváže při startu procesu. Agent nemá
žádný příkaz, kterým by se přepnul jinam.

```bash doctest=start
filecraft-mcp --sandbox /path/to/Workspace --quota 2GiB --label night-01
```

- `--quota` je pevný limit velikosti sandboxu (výchozí 2 GiB, nejméně 64 MiB). Agent ho nemůže zvýšit.
- `--label` je popisek pro vás, aby se sandboxy daly rozlišit.
- Server mluví MCP přes stdin/stdout, nemá síťový port a nic neodesílá. Diagnostika jde na stderr.
- ID nového sandboxu vrací nástroj `inspect_state` (`sandbox.id`), ukazuje ho i `filecraft-cli sandbox list`.

## 2. Konfigurace MCP klienta

Většina klientů čte konfiguraci ve stejném tvaru `mcpServers`. Klient server spouští sám, takže
v konfiguraci je příkaz a argumenty z předchozího kroku:

```json doctest=config
{
  "mcpServers": {
    "filecraft-sandbox": {
      "command": "filecraft-mcp",
      "args": ["--sandbox", "/path/to/Workspace", "--label", "night-01"]
    }
  }
}
```

Kam soubor patří, závisí na klientovi a jeho verzi (u Claude Desktop jde o `claude_desktop_config.json`).
Claude Code přidá stejný server příkazem (tento řádek test nespouští, protože `claude` není součástí FileCraftu):

```bash
claude mcp add filecraft-sandbox -- filecraft-mcp --sandbox /path/to/Workspace
```

`filecraft-mcp` musí být v `PATH` klienta; jinak uveďte v `command` celou cestu.

Každé spuštění serveru s `--sandbox` vytvoří **nový** sandbox. Má-li agent pokračovat v rozdělané práci,
použijte `--sandbox-open <id>` (krok 4).

## 3. Co agent dělá

Agent má čtyři nástroje: `list_commands`, `execute`, `batch` a `inspect_state`. Cesty v sandboxu
mají tvar `{"kind": "sandbox", "id": "<id>", "rel": "cesta/v/sandboxu"}`. Jedna řádka níže je jedno
volání `tools/call`, tak, jak ho posílá klient:

```json doctest=agent-calls
{"name": "execute", "arguments": {"command": "file.mkdir", "params": {"parent": {"kind": "sandbox", "id": "<id>", "rel": "."}, "name": "report"}}}
{"name": "execute", "arguments": {"command": "file.write", "params": {"location": {"kind": "sandbox", "id": "<id>", "rel": "report/summary.md"}, "text": "# Souhrn\n"}}}
{"name": "execute", "arguments": {"command": "file.rename", "params": {"source": {"kind": "sandbox", "id": "<id>", "rel": "a.txt"}, "new_name": "alpha.txt"}}}
{"name": "inspect_state", "arguments": {}}
```

Žádná z těchto operací nepotřebuje potvrzení a žádná se nedotkne originálu. Čtení nezměněných
souborů jde živě z originálu, změny se ukládají do vrstvy sandboxu.

Agent **nemůže**: sáhnout mimo sandbox, spustit program, změnit základní adresář nebo kvótu,
provést commit nebo discard. Tyto příkazy server nenabízí a engine je odmítne (`policy_denied`)
i tehdy, když je agent pošle přes `execute` nebo schová do `batch`.

Na konci práce má agent předat vám příkazy pro kontrolu; `inspect_state` je vrací
(`review_command`: `filecraft --review <id>`, `diff_command`: `filecraft-cli sandbox diff <id>`).

Agent se při připojení představuje jménem a verzí klienta (`clientInfo`). FileCraft ho zapíše do
sandboxu a do každého záznamu journalu a ukazuje ho při kontrole. Je to údaj, který klient o sobě
tvrdí, ne ověřená identita.

## 4. Pokračování v práci

Sandbox přežije konec serveru i pád procesu. Další relace agenta naváže na stejný sandbox
(smí v něm psát jen jeden proces najednou):

```bash doctest=resume
filecraft-mcp --sandbox-open <id>
```

## 5. Kontrola výsledku (vy)

Kontrola je jen čtení a nepotřebuje terminál:

```bash doctest=review
filecraft-cli sandbox list
filecraft-cli sandbox inspect <id>
filecraft-cli sandbox diff <id>
filecraft-cli sandbox journal <id>
filecraft-cli sandbox validate <id>
```

- `diff` ukazuje výsledné změny (`created`, `modified`, `renamed`, `deleted`), ne historii operací; ta je v `journal`.
- `validate` předem zkontroluje, jestli se originál mezitím nezměnil a jestli půjde změny použít.
- V grafickém rozhraní dá totéž dvoupanelová kontrola, vlevo originál, vpravo sandbox:
  `filecraft --review <id>`.

## 6. Commit a discard

Obě rozhodnutí patří jen vám a vyžadují **terminál**: program vypíše souhrn změn a chce, abyste
opsali celé ID sandboxu. Bez terminálu (skript, pipe, agent) skončí `policy_denied`; špatná odpověď
nic nezmění.

```bash doctest=commit
filecraft-cli sandbox commit <id>
```

Commit vždy znovu zkontroluje originál. Při konfliktu nic neudělá a vypíše důvod. Smazané položky
jdou do koše, upravené soubory se nahradí atomicky. Přeruší-li commit pád, další spuštění ho dokončí
nebo vrátí do konzistentního stavu a neúplný commit se nikdy nevydává za úspěšný.

Změny zahodíte takto (originál se nedotkne):

```bash doctest=discard
filecraft-cli sandbox discard <id>
```

Po commitu nebo discardu zůstane záznam sandboxu. Smažete ho (originál se nedotkne):

```bash doctest=remove
filecraft-cli sandbox remove <id>
```

## 7. Hranice, které je dobré znát

- **Jediný souborový nástroj.** Viz upozornění nahoře. FileCraft nehlídá proces agenta, hlídá jen
  to, co agent dělá přes FileCraft.
- **Symlinky** se do sandboxu nekopírují a neodkazují ven; absolutní cesty, `..` a pokusy o únik jsou
  odmítnuty bez vedlejšího účinku.
- **Kvóta** chrání sandbox, ne disk před jinými procesy.
- **Jeden zapisovatel.** Druhý agent nad stejným sandboxem dostane `busy`.
- **Telemetrie** žádná.
