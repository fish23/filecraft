#!/usr/bin/env python3
"""Integrity and consistency of third_party/, dormant/ and vendor/ (SPEC §1.4.4, FC-ARC-08/09).

Run through scripts/verify-vendor.sh. Exit code 0 only when every check passes.
Works offline; needs `cargo` for the licence check (cargo metadata --offline).
"""
import hashlib
import json
import os
import re
import subprocess
import sys
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ALLOWED = {
    "MIT", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause",
    "ISC", "Zlib", "Unicode-3.0", "Unicode-DFS-2016", "BSL-1.0", "CC0-1.0", "MIT-0", "0BSD",
    "Unlicense", "MPL-2.0",  # MPL-2.0 only unmodified and listed in NOTICE (D-09)
}
FORBIDDEN_REGISTRY = re.compile(r"^(egui|egui-winit|egui_glow|eframe|epaint|epaint_default_fonts|emath|ecolor|winit|craft-.*)$")
failures = []


def fail(msg):
    failures.append(msg)
    print(f"FAIL {msg}")


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest()


def check_origins():
    n = 0
    for base in ("third_party", "dormant"):
        for dirpath, _, files in os.walk(os.path.join(ROOT, base)):
            if "ORIGIN.md" not in files:
                continue
            for line in open(os.path.join(dirpath, "ORIGIN.md")):
                m = re.match(r"- `([^`]+)` `([0-9a-f]{64})` → `([0-9a-f]{64}|\(removed\))`", line)
                if not m:
                    continue
                rel, _, want = m.groups()
                path = os.path.join(dirpath, os.path.basename(rel) if rel.startswith("..") else rel)
                if want == "(removed)":
                    continue
                if not os.path.exists(path):
                    fail(f"{os.path.relpath(path, ROOT)} listed in ORIGIN.md is missing")
                elif sha256(path) != want:
                    fail(f"{os.path.relpath(path, ROOT)} differs from ORIGIN.md (edit outside harvest?)")
                n += 1
    print(f"ok   ORIGIN.md checksums: {n} files")


def check_lock_and_vendor():
    lock = tomllib.load(open(os.path.join(ROOT, "Cargo.lock"), "rb"))
    reg = {}
    for p in lock["package"]:
        src = p.get("source")
        if src is None:
            continue
        if not src.startswith("registry+https://github.com/rust-lang/crates.io-index"):
            fail(f"{p['name']} {p['version']} has a non-registry source {src}")
            continue
        if FORBIDDEN_REGISTRY.match(p["name"]):
            fail(f"{p['name']} comes from crates.io; it must be the harvested copy")
        reg[f"{p['name']}-{p['version']}"] = p.get("checksum")
    vdirs = set(os.listdir(os.path.join(ROOT, "vendor")))
    for k in sorted(set(reg) - vdirs):
        fail(f"{k} is in Cargo.lock but not in vendor/")
    for k in sorted(vdirs - set(reg)):
        fail(f"vendor/{k} is not in Cargo.lock")
    for k, cs in reg.items():
        if k not in vdirs:
            continue
        meta = json.load(open(os.path.join(ROOT, "vendor", k, ".cargo-checksum.json")))
        if meta.get("package") != cs:
            fail(f"vendor/{k}: package checksum differs from Cargo.lock")
    print(f"ok   Cargo.lock ↔ vendor/: {len(reg)} registry packages")


def licence_ok(expr):
    if not expr:
        return False
    expr = expr.replace("/", " OR ")
    for alt in re.split(r"\s+OR\s+", expr.replace("(", "").replace(")", "")):
        parts = [x.strip() for x in re.split(r"\s+AND\s+", alt)]
        if all(x in ALLOWED for x in parts):
            return True
    return False


def check_licences():
    out = subprocess.run(["cargo", "metadata", "--locked", "--offline", "--format-version", "1"],
                         cwd=ROOT, capture_output=True, text=True)
    if out.returncode != 0:
        fail("cargo metadata failed: " + out.stderr.strip()[-300:])
        return
    meta = json.loads(out.stdout)
    mpl = []
    for p in meta["packages"]:
        lic = p.get("license")
        if not licence_ok(lic):
            fail(f"licence not allowed: {p['name']} {p['version']}: {lic}")
        elif "MPL-2.0" in (lic or "") and not licence_ok((lic or "").replace("MPL-2.0", "X")):
            mpl.append(f"{p['name']} {p['version']}")
    notice = open(os.path.join(ROOT, "NOTICE")).read()
    for m in mpl:
        if m.split()[0] not in notice:
            fail(f"MPL-2.0 package {m} is not listed in NOTICE")
    print(f"ok   licences: {len(meta['packages'])} packages checked, MPL-only: {mpl or 'none'}")


def check_stubs():
    sys.path.insert(0, os.path.join(ROOT, "scripts"))
    import prune_vendor
    keep = prune_vendor.used_on_linux()
    stubs = [p for p in os.listdir(os.path.join(ROOT, "vendor"))
             if os.path.exists(os.path.join(ROOT, "vendor", p, prune_vendor.STUB_MARK))]
    for p in stubs:
        if p in keep:
            fail(f"vendor/{p} is a stub but a Linux target uses it")
    print(f"ok   vendor stubs: {len(stubs)}, none used on Linux")


def main():
    check_origins()
    check_stubs()
    check_lock_and_vendor()
    check_licences()
    if failures:
        print(f"\n{len(failures)} check(s) failed")
        sys.exit(1)
    print("\nverify-vendor: PASS")


if __name__ == "__main__":
    main()
