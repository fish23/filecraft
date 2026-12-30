#!/usr/bin/env python3
"""Regenerates DEPENDENCIES.md from ORIGIN.md files, Cargo.lock and cargo metadata (SPEC §1.4.3).

The "Historie aktualizací" section of an existing DEPENDENCIES.md is kept verbatim.
"""
import datetime
import hashlib
import json
import os
import re
import subprocess
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "DEPENDENCIES.md")
HIST = "## Historie aktualizací"


def tree_sha(path):
    """SHA-256 over the sorted list of (relative path, file SHA-256) of a directory."""
    h = hashlib.sha256()
    for dirpath, dirnames, files in os.walk(path):
        dirnames.sort()
        for fn in sorted(files):
            full = os.path.join(dirpath, fn)
            fh = hashlib.sha256(open(full, "rb").read()).hexdigest()
            h.update(f"{os.path.relpath(full, path)}\0{fh}\n".encode())
    return h.hexdigest()


def du(path):
    total = 0
    for dirpath, _, files in os.walk(path):
        for fn in files:
            total += os.path.getsize(os.path.join(dirpath, fn))
    return total


def mib(n):
    return f"{n / 1048576:.1f} MiB"


def origin_fields(path):
    text = open(path).read()
    f = dict(re.findall(r"^- (Upstream|Commit|crates.io package [^\n]*|Branch at harvest|Source path|License): ?(.*)$", text, re.M))
    mods = re.findall(r"^- (dependency removed|feature removed|target section removed|patch applied|Cargo.toml regenerated)[^\n]*", text, re.M)
    pkg = re.search(r"crates.io package `([^`]+)`, .crate SHA-256 `([0-9a-f]+)`", text)
    return f, len(mods), pkg


def main():
    today = os.environ.get("SNAPSHOT_DATE", datetime.date.today().isoformat())
    history = ""
    if os.path.exists(OUT):
        old = open(OUT).read()
        if HIST in old:
            history = old[old.index(HIST):]
    if not history:
        history = f"{HIST}\n\n| Datum | Změna | Ověření |\n|---|---|---|\n| {today} | Počáteční snapshot (FC.00b) | offline build v izolované síti, verify-vendor |\n"

    meta = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--offline", "--format-version", "1"], cwd=ROOT))
    feats = {n["id"]: n["features"] for n in meta["resolve"]["nodes"]}
    def used(target):
        out = subprocess.run(["cargo", "tree", "--locked", "--offline", "--target", target,
                              "-e", "normal,build", "--prefix", "none"], cwd=ROOT, capture_output=True, text=True).stdout
        return {f"{a}-{b[1:]}" for a, b, *_ in (l.split() for l in out.splitlines() if l.strip())}
    linux, mac, win = used("x86_64-unknown-linux-gnu"), used("aarch64-apple-darwin"), used("x86_64-pc-windows-msvc")
    lock = tomllib.load(open(os.path.join(ROOT, "Cargo.lock"), "rb"))
    checksum = {f"{p['name']}-{p['version']}": p.get("checksum") for p in lock["package"]}

    L = [
        "# FileCraft — DEPENDENCIES.md",
        "",
        "Evidence všech zdrojů třetích stran (SPEC §1.4.3). Generováno `scripts/gen_dependencies.py`; sekce historie se ručně doplňuje.",
        "Kontrola integrity: `scripts/verify-vendor.sh`. Aktualizace výhradně `scripts/update-vendor.sh` (SPEC §1.4.6).",
        "",
        "## Toolchain a systém",
        "",
        "- Rust: `rust-toolchain.toml` → `stable` (rustfmt, clippy); workspace `rust-version = 1.97`, edition 2024, resolver 3.",
        "- Build na Linuxu: `cc` (linker), `git`, `python3`, `patch` (jen harvest). Žádné `-dev` balíčky: X11, xkbcommon, Wayland a EGL/GLX se načítají dynamicky.",
        "- Runtime Linux: libX11, libXcursor, libXrandr, libXi, libxcb, libxkbcommon(-x11) pro X11; libwayland-client/-cursor/-egl pro Wayland; libEGL/libGL (Mesa) jen pro GL renderer — bez nich běží CPU renderer (FC-UX-06). Ověřuje `scripts/bootstrap.sh`.",
        "- Testy Git mountů navíc: `openssl(1)` (testovací CA) a `python3` (lokální HTTPS server nad `git http-backend`); bez nich HTTPS testy selžou s hlášením, ne PASS.",
        "- Runtime pro Git mounty (v1.1, D-36): systémový `git` ≥ 2.32 (pro HTTPS s TLS podporou, běžně libcurl) a pro SSH OpenSSH klient `ssh`; spouští je jen `crates/git/src/run.rs` (bez shellu, izolované prostředí). Bez nich Git mount hlásí `git_not_found`, zbytek FileCraftu běží.",
        "",
        "## Vyzobaný kód (`third_party/`, `dormant/`)",
        "",
        "| Crate | Upstream | Pin | Licence | Lok. úpravy | Velikost | SHA-256 snapshotu |",
        "|---|---|---|---|---|---|---|",
    ]
    for base in ("third_party", "dormant"):
        for dirpath, dirnames, files in sorted(os.walk(os.path.join(ROOT, base))):
            dirnames.sort()
            if "ORIGIN.md" not in files:
                continue
            f, nmods, pkg = origin_fields(os.path.join(dirpath, "ORIGIN.md"))
            pin = f"`{f['Commit'].strip('`')}` ({f.get('Branch at harvest', '').strip('`')})" if "Commit" in f else f"`{pkg.group(1)}` .crate `{pkg.group(2)[:16]}…`"
            rel = os.path.relpath(dirpath, ROOT)
            L.append(f"| `{rel}` | {f.get('Upstream', '?')} | {pin} | {f.get('License', '?')} | {nmods} (viz ORIGIN.md) | {mib(du(dirpath))} | `{tree_sha(dirpath)[:16]}…` |")
    L += ["", f"Datum snapshotu: {today}. Seznam souborů s kontrolními součty upstream → FileCraft je v `ORIGIN.md` každého crate.", ""]

    vend = os.path.join(ROOT, "vendor")
    rows, tot, tot_lin = [], 0, 0
    for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
        if not (p.get("source") or "").startswith("registry+"):
            continue
        k = f"{p['name']}-{p['version']}"
        size = du(os.path.join(vend, k))
        tot += size
        is_lin = k in linux
        tot_lin += size if is_lin else 0
        fs = ", ".join(feats.get(p["id"], [])) or "—"
        is_stub = os.path.exists(os.path.join(vend, k, ".filecraft-stub"))
        rows.append(f"| {p['name']} | {p['version']} | {p.get('license')} | {'ano' if is_lin else ('jen macOS a Windows' if k in mac and k in win else 'jen macOS' if k in mac else 'jen Windows' if k in win else ('ne (stub)' if is_stub else 'ne'))} | {fs} | {mib(size)} | `{(checksum.get(k) or '')[:16]}…` |")
    L += [
        "## crates.io (`vendor/`)",
        "",
        f"{len(rows)} balíků, {mib(tot)} celkem; z toho používané na Linuxu {mib(tot_lin)}. Balíky „jen macOS“ a „jen Windows“ potřebuje jen build pro ten systém. Balíky „ne (stub)“ jsou v `Cargo.lock` jen kvůli jiným platformám nebo vypnutým features: zůstal jejich `Cargo.toml` a licence, zdroje nahradil prázdný stub (`scripts/prune_vendor.py`). Ostatním balíkům byly odebrány `tests/`, `benches/`, `examples/` (SPEC §1.4.2, varianta c).",
        "Kontrolní součet každého balíku = `checksum` v `Cargo.lock` = `package` v `vendor/<crate>/.cargo-checksum.json`.",
        "",
        "| Crate | Verze | Licence | Linux | Features | Velikost | SHA-256 (.crate) |",
        "|---|---|---|---|---|---|---|",
        *rows,
        "",
        f"SHA-256 stromu `vendor/`: `{tree_sha(vend)}`",
        "",
        history.rstrip() + "\n",
    ]
    open(OUT, "w").write("\n".join(L))
    print(f"DEPENDENCIES.md: {len(rows)} crates.io packages, vendor {mib(tot)} (Linux {mib(tot_lin)})")


if __name__ == "__main__":
    main()
