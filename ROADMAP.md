# FileCraft — ROADMAP.md

Pořadí etap a stav. Normativní obsah je v `SPEC.md` (etapy §14, rozhodnutí §0.1); tento soubor jen sleduje postup. Etapa začíná až po výslovném souhlasu uživatele (D-12).

## v1.0 (Linux)

| Etapa | Obsah | Gate | Stav |
|---|---|---|---|
| FC.00 | Audit forků a knihoven, piny, rozhodnutí D-01–D-18, SPEC 0.3 (SandboxFS, launcher) | schválení SPEC | SPEC 0.3 schváleno 2026-12-10 (D-01–D-18) |
| FC.00b | Vyzobání `third_party/` + `dormant/`, `vendor/`, `DEPENDENCIES.md`, `ORIGIN.md`, LICENSE/NOTICE, skripty, prázdná kostra workspace | offline build v izolované síti, `verify-vendor.sh`, report velikostí, STOP | hotovo; vendor ořezán variantou (c), 105 MiB (REPORT.md) |
| FC.01 | Test harness, model, path/command schemas, stavové automaty, `DecisionRequest`/`ProgressEvent` schémata, headless testovací frontend (FC-ARC-10) | headless, raw path & schema tests | — |
| FC.02 | Platform capability rozhraní + Linux backend, fd policy, local VFS, listing/watch | hostile root/path/TOCTOU tests | — |
| FC.03 | Fronta, copy/move/trash/delete/mkdir, journal/recovery | crash/fault tests, no data loss | — |
| FC.04 | Archive VFS (ZIP, streamovaný TAR/TAR.GZ), vnoření, pack/unpack | hostile & memory budgets | — |
| FC.05 | Multi-Rename, settings/bookmarks, session | cycle/recovery/atomic tests | — |
| FC.06 | Smart Open, asociace, viewer | security/streaming tests | — |
| FC.07 | SandboxFS (§5a): provider, overlay, journal/recovery, kvóta, no-exec, diff, validate/commit/discard přes frontu | SB-T02–T07, SB-T09/T10 (Linux) | — |
| FC.08 | CLI, MCP, automation adaptéry včetně sandboxového režimu | parity, protocol, permissions, SB-T01, SB-T08 | — |
| FC.09 | egui host (glow + CPU fallback, FC-UX-06), panely/taby/layout/keymap/view modes | reálné UI interakce, renderer fallback | — |
| FC.10 | Theme editor, thumbnails, Quick View, toolbar, dokončení UX, Change Review (§5a) | GUI regrese X11/Wayland, SB-CR-T01–T09 | — |
| FC.11 | ECO benchmarky (N4020, GL i CPU renderer, sandbox), traceability, release readiness | všechny gates | — |

## Po v1.0 (pořadí rozhodne uživatel)

| Etapa | Obsah | Předpoklady už ve v1.0 |
|---|---|---|
| TUI | `filecraft-tui`: plnohodnotný dvoupanelový terminálový frontend ve stylu Norton/Volkov Commanderu nad stejným enginem a katalogem příkazů. Výběr TUI knihoven až v této etapě, se schválením. | FC-ARC-10: frontend-neutrální engine, stav v enginu, strukturované dialogy/progress, headless testovací frontend. Žádné TUI závislosti do v1.0. |
| Windows | Zapojení `dormant/winit-platforms` (Windows), `filecraft-platform` backend, nativní CI a testy x86-64 + ARM64 | FC-ARC-07, capabilities, bezeztrátové cesty |
| macOS | Zapojení `dormant/winit-platforms` (macOS), backend, nativní CI Intel + Apple Silicon; posoudit dlouhodobé riziko OpenGL na macOS | dtto |
| Fonty | Emoji, CJK, systémové fonty, případně craft-fonts | D-06 |
| Sandbox backlog | SB-B01 Automatic Checkpoints / Restore; SB-B02 Time Budget; SB-B03 Operation Budget; SB-B04 Sandbox Forking; SB-B05 Sandbox Comparison (Sandbox A vs. B, např. výsledky dvou agentů); SB-B06 Selective Commit a pokročilé slučování; SB-B07 Advanced Reporting. Návrhy bez schválení: obsahové diff nástroje, automatické slučování, vizualizace historie. | Persistent Journal (není checkpointový systém), Change Review model nezávislý na prezentaci |
| Mimo plán | OS-level izolace procesů, mountovatelný virtuální disk, více souběžných zapisovatelů sandboxu — ani post-v1.0 nejsou automaticky schválené | — |
| Ostatní TODO | Drag-and-drop ven do jiných oken; ZIP metody bzip2/lzma/zstd; wgpu jen při doložené potřebě | — |
