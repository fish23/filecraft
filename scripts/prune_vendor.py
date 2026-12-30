#!/usr/bin/env python3
"""Prunes vendor/ after `cargo vendor` (SPEC §1.4.2, variant (c) approved 2026-12-10).

1. Packages in Cargo.lock that no target (Linux, macOS, Windows) uses (target-only dependencies of other
   platforms, or optional dependencies no enabled feature turns on) become stubs: their
   Cargo.toml and licence files stay (so Cargo.lock stays valid), the sources are replaced by
   an empty library and, when the manifest names one, an empty build script.
2. In every other package, top-level tests/, benches/ and examples/ are removed.
3. .cargo-checksum.json is rewritten to list exactly the files left, so Cargo still verifies
   every vendored file.

A stub that a later change needs fails the build loudly; scripts/update-vendor.sh re-runs this
script after every `cargo vendor`, so the set follows Cargo.lock.
"""
import hashlib
import json
import os
import re
import shutil
import subprocess
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
VENDOR = os.path.join(ROOT, "vendor")
TARGETS = ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "riscv64gc-unknown-linux-gnu",
           "aarch64-apple-darwin", "x86_64-apple-darwin",
           "x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"]
LICENCE = re.compile(r"^(LICEN[CS]E|COPYING|NOTICE|UNLICENSE|COPYRIGHT|AUTHORS)", re.I)
STUB_MARK = ".filecraft-stub"
STUB_TEXT = "// FileCraft vendor stub: this package is not used on Linux (SPEC §1.4.2).\n"


def sha256(path):
    return hashlib.sha256(open(path, "rb").read()).hexdigest()


def used_somewhere():
    keep = set()
    for t in TARGETS:
        out = subprocess.check_output(
            ["cargo", "tree", "--workspace", "--locked", "--offline", "--target", t,
             "-e", "normal,build,dev", "--prefix", "none"], cwd=ROOT, text=True)
        for line in out.splitlines():
            parts = line.split()
            if len(parts) >= 2 and parts[1].startswith("v") and not (len(parts) > 2 and parts[2].startswith("(/")):
                keep.add(f"{parts[0]}-{parts[1][1:]}")
    return keep


def rewrite_checksum(pkg_dir):
    path = os.path.join(pkg_dir, ".cargo-checksum.json")
    meta = json.load(open(path))
    files = {}
    for dirpath, _, names in os.walk(pkg_dir):
        for n in names:
            full = os.path.join(dirpath, n)
            rel = os.path.relpath(full, pkg_dir)
            if rel == ".cargo-checksum.json":
                continue
            files[rel.replace(os.sep, "/")] = sha256(full)
    meta["files"] = dict(sorted(files.items()))
    json.dump(meta, open(path, "w"), separators=(",", ":"))


def stub(pkg_dir):
    manifest = tomllib.load(open(os.path.join(pkg_dir, "Cargo.toml"), "rb"))
    for entry in os.listdir(pkg_dir):
        if entry in ("Cargo.toml", ".cargo-checksum.json") or LICENCE.match(entry):
            continue
        full = os.path.join(pkg_dir, entry)
        shutil.rmtree(full) if os.path.isdir(full) else os.remove(full)
    lib = manifest.get("lib", {}).get("path", "src/lib.rs")
    os.makedirs(os.path.dirname(os.path.join(pkg_dir, lib)), exist_ok=True)
    open(os.path.join(pkg_dir, lib), "w").write(STUB_TEXT)
    build = manifest.get("package", {}).get("build")
    if isinstance(build, str):
        open(os.path.join(pkg_dir, build), "w").write(STUB_TEXT + "fn main() {}\n")
    open(os.path.join(pkg_dir, STUB_MARK), "w").write("stub\n")


def included(pkg_dir, name):
    for dirpath, _, files in os.walk(os.path.join(pkg_dir, "src")):
        for f in files:
            if f.endswith(".rs") and re.search(rf'include[a-z_]*!\("[./]*/{name}/', open(os.path.join(dirpath, f), encoding="utf-8").read()):
                return True
    return False


def strip_extras(pkg_dir):
    removed = 0
    for d in ("tests", "benches", "examples"):
        full = os.path.join(pkg_dir, d)
        # Some sources include their examples into the documentation (objc2).
        if os.path.isdir(full) and not included(pkg_dir, d):
            shutil.rmtree(full)
            removed += 1
    return removed


def size(path):
    return sum(os.path.getsize(os.path.join(dp, f)) for dp, _, fs in os.walk(path) for f in fs)


def main():
    keep = used_somewhere()
    before = size(VENDOR)
    stubs, stripped = [], 0
    for pkg in sorted(os.listdir(VENDOR)):
        d = os.path.join(VENDOR, pkg)
        if os.path.exists(os.path.join(d, STUB_MARK)):
            if pkg in keep:
                raise SystemExit(f"{pkg} is a stub but a target needs it: re-run `cargo vendor` first")
            stubs.append(pkg)
            continue
        if pkg not in keep:
            stub(d)
            stubs.append(pkg)
        else:
            stripped += strip_extras(d)
        rewrite_checksum(d)
    after = size(VENDOR)
    print(f"prune-vendor: {len(stubs)} stubs, {stripped} tests/benches/examples dirs removed, "
          f"{before / 1048576:.1f} MiB -> {after / 1048576:.1f} MiB")


if __name__ == "__main__":
    main()
