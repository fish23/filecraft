#!/usr/bin/env python3
"""G.00: měří, co by varianta závislostí přidala proti Cargo.lock FileCraftu (jen Linux, bez dev-deps).

Použití (mimo repo, potřebuje síť na crates.io):
  python3 -I scripts/g00_measure.py '{"nazev": "gix = { version = \"0.91\" }"}' /tmp/g00-variants
"""
import json, subprocess, sys, os, tomllib, pathlib
FC = pathlib.Path(__file__).resolve().parents[1] / "Cargo.lock"
have = {(p["name"], p["version"]) for p in tomllib.loads(FC.read_text())["package"]}
have_names = {n for n, _ in have}
variants = json.loads(sys.argv[1])
base = pathlib.Path(sys.argv[2]); base.mkdir(exist_ok=True)
out = {}
for name, deps in variants.items():
    d = base / name
    (d / "src").mkdir(parents=True, exist_ok=True)
    (d / "src/lib.rs").write_text("")
    (d / "Cargo.toml").write_text(f'[package]\nname="v_{name.replace("-","_")}"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n{deps}\n')
    subprocess.run(["cargo", "generate-lockfile", "-q"], cwd=d, check=True)
    meta = json.loads(subprocess.run(["cargo", "metadata", "-q", "--format-version=1", "--filter-platform", "x86_64-unknown-linux-gnu"], cwd=d, check=True, capture_output=True).stdout)
    used = {meta["resolve"]["root"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    stack = [meta["resolve"]["root"]]
    while stack:
        for dep in nodes[stack.pop()]["deps"]:
            if any(k["kind"] in (None, "build") for k in dep["dep_kinds"]) and dep["pkg"] not in used:
                used.add(dep["pkg"]); stack.append(dep["pkg"])
    pk = {p["id"]: p for p in meta["packages"]}
    pkgs = [pk[i] for i in used if pk[i]["source"]]
    new = [p for p in pkgs if (p["name"], p["version"]) not in have]
    size = 0; sysc = []; ccb = []
    for p in new:
        root = pathlib.Path(p["manifest_path"]).parent
        size += sum(f.stat().st_size for f in root.rglob("*") if f.is_file())
        if p["name"].endswith("-sys"): sysc.append(p["name"])
        if any(dd["name"] in ("cc", "cmake", "pkg-config") and dd["kind"] == "build" for dd in p["dependencies"]): ccb.append(p["name"])
    lic = sorted({p["license"] or "?" for p in new})
    out[name] = dict(total=len(pkgs), new=len(new), new_upgrade=sum(1 for p in new if p["name"] in have_names), mib=round(size/2**20,1), sys=sorted(sysc), cc=sorted(ccb), licenses=lic, names=sorted(f'{p["name"]} {p["version"]}' for p in new))
json.dump(out, open(pathlib.Path(sys.argv[2]) / "measure.json", "w"), indent=1)
for k, v in out.items():
    print(f'{k}: total {v["total"]}, new {v["new"]} (z toho jiná verze {v["new_upgrade"]}), {v["mib"]} MiB, sys={v["sys"]}, cc={v["cc"]}')
    print("   lic:", v["licenses"])
