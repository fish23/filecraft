# ServerCraft

Malá samostatná utilita vedle FileCraftu pro Linux, Windows a macOS. Prázdné okno čeká na
složku, `.zip` nebo `index.html` (přetažení, vložená cesta, nebo argument), hned spustí lokální
read-only file server a otevře prohlížeč.

```sh
cd standalone/servercraft
cargo run --release -- [CESTA]
cargo test
```

- Server je v `crates/serve`, společný s FileCraftem. Skryté soubory (tečkové) ostatní zařízení
  nedostanou.
- Ve výchozím stavu poslouchá jen na `127.0.0.1`.
- Port a klíč se pamatují, takže odkaz po restartu platí dál. Obsazený port se jednorázově nahradí
  jiným. „Nový klíč“ zneplatní dříve rozeslané odkazy.
- Sdílený odkaz je i jako QR kód.
- „Live reload“ obnoví stránky po změně souborů ve složce (u ZIPu se sledují rozbalené kopie,
  ne archiv). Sleduje se nejvýš 20 000 položek.
- Volba „Sdílet v místní síti“ zpřístupní obsah zařízením ve stejné síti přes odkaz s tajným
  klíčem. Ta nevidí výpis složek, veřejné adresy jsou odmítnuté, přenos není šifrovaný.
- U `index.html` se servíruje celá jeho složka (kvůli CSS, JS a obrázkům).
- ZIP se rozbalí na disk (`~/.cache`, `~/Library/Caches`, `%LOCALAPPDATA%`, podsložka
  `servercraft`) a soubory se posílají z disku. Nad 300 MB (soubor nebo rozbalený obsah) se
  appka nejdřív zeptá. Rozbalené soubory se smažou po zastavení, po zavření okna, případně
  při dalším startu. Jediná kořenová složka v ZIPu se přeskočí.
- Na Linuxu běží přes X11/XWayland (nativní Wayland v použité verzi winit neumí přetažení).
- Umí HTTP Range (jeden rozsah), takže jde přetáčet video a navazovat stahování.

Projekt je záměrně mimo workspace FileCraftu, který síťový listener mít nesmí, a závislosti
bere z crates.io (ne z `vendor/`).
