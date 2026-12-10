#!/usr/bin/env python3
"""Reproducible harvest of third-party code into FileCraft (SPEC §1.2, §1.4).

Usage: harvest.py <config.toml> <source-checkout-root> <filecraft-root>

The config names one upstream repository at one pinned commit and lists the
crates to take from it. For every crate the script copies the listed files,
rewrites Cargo.toml (resolves workspace inheritance, drops dev/bench/example
sections, removes listed dependencies, features and target sections), applies
local patches from third_party/patches/<crate>/*.patch and writes ORIGIN.md
with SHA-256 checksums of every source and result file.
"""
import fnmatch
import hashlib
import os
import shutil
import subprocess
import sys
import tomllib


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest()


# ---------------------------------------------------------------- TOML emitter
def q(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def val(v):
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return str(v)
    if isinstance(v, str):
        return q(v)
    if isinstance(v, list):
        return "[" + ", ".join(val(x) for x in v) + "]"
    if isinstance(v, dict):
        return "{ " + ", ".join(f"{key(k)} = {val(x)}" for k, x in v.items()) + " }"
    raise TypeError(v)


def key(k):
    ok = all(c.isalnum() or c in "-_" for c in k)
    return k if ok and k else q(k)


def table(name, d):
    out = [f"[{name}]"]
    for k, v in d.items():
        out.append(f"{key(k)} = {val(v)}")
    return "\n".join(out) + "\n"


# ------------------------------------------------------------- manifest logic
def dep_name(spec_name, spec):
    if isinstance(spec, dict) and "package" in spec:
        return spec_name
    return spec_name


def resolve(name, spec, ws_deps, crate_paths):
    """Resolve `workspace = true` and sibling paths into a standalone spec."""
    if isinstance(spec, str):
        spec = {"version": spec}
    spec = dict(spec)
    if spec.pop("workspace", False):
        base = ws_deps[name]
        base = {"version": base} if isinstance(base, str) else dict(base)
        feats = list(base.get("features", [])) + list(spec.pop("features", []))
        merged = {**base, **spec}
        if feats:
            merged["features"] = sorted(set(feats))
        spec = merged
    if name in crate_paths:
        spec.pop("path", None)
        spec["path"] = crate_paths[name]
        spec.pop("version", None)
    elif "path" in spec:
        raise SystemExit(f"dependency {name} has a path outside the harvested set")
    return spec


def filter_features(features, rm_deps, rm_feats, sibling_feats, strip_deps=frozenset()):
    """Drop features that enable a removed dependency; strip dangling references.

    A feature is dropped when it is listed in rm_feats or when one of its entries
    enables a removed dependency (`dep:x`, `x`, `x/f`). Weak entries (`x?/f`) of a
    removed dependency, references to dropped features and to features a
    harvested sibling no longer has are stripped. Repeated to a fixpoint.
    """
    feats = {f: list(v) for f, v in features.items()}
    changed = True
    while changed:
        changed = False
        for f in list(feats):
            items = feats[f]
            if f in rm_feats or f in rm_deps:
                del feats[f]
                changed = True
                continue
            new = []
            drop = False
            for it in items:
                base, _, sub = it.partition("/")
                weak = base.endswith("?")
                name = base.removeprefix("dep:").rstrip("?")
                if name in strip_deps and sub:
                    continue
                if name in rm_deps:
                    if weak:
                        continue
                    drop = True
                    break
                if sub and name in sibling_feats and sub not in sibling_feats[name]:
                    continue
                if not sub and not base.startswith("dep:") and name not in feats and name not in features:
                    new.append(it)  # an optional dependency enabled implicitly
                    continue
                if not sub and not base.startswith("dep:") and name in features and name not in feats:
                    continue  # reference to a dropped feature
                new.append(it)
            if drop:
                del feats[f]
                changed = True
            elif new != items:
                feats[f] = new
                changed = True
    return feats


def rewrite_manifest(src_manifest, ws, cfg, crate_paths, sibling_feats):
    m = tomllib.load(open(src_manifest, "rb"))
    wp = ws.get("workspace", {}).get("package", {})
    pkg = {}
    for k, v in m["package"].items():
        if isinstance(v, dict) and v.get("workspace"):
            v = wp[k]
        if k in ("include", "exclude", "metadata", "autoexamples", "autobenches", "autotests", "readme", "documentation", "homepage"):
            continue
        pkg[k] = v
    if cfg.get("package_name"):
        pkg["name"] = cfg["package_name"]
    if cfg.get("description"):
        pkg["description"] = cfg["description"]
    pkg["publish"] = False
    pkg["autoexamples"] = False
    pkg["autobenches"] = False
    pkg["autotests"] = False
    ws_deps = ws.get("workspace", {}).get("dependencies", {})
    rm_deps = set(cfg.get("remove_deps", []))
    rm_feats = set(cfg.get("remove_features", []))
    keep_targets = cfg.get("keep_targets", [])
    out = [table("package", pkg)]
    if "lib" in m:
        out.append(table("lib", m["lib"]))
    keep_targets = cfg.get("keep_targets", [])
    live = set(m.get("dependencies", {})) | set(m.get("build-dependencies", {}))
    for tk, sec in m.get("target", {}).items():
        if tk in keep_targets:
            live |= set(sec.get("dependencies", {})) | set(sec.get("build-dependencies", {}))
    gone = set()
    for tk, sec in m.get("target", {}).items():
        if tk not in keep_targets:
            gone |= set(sec.get("dependencies", {}))
    feats = filter_features(m.get("features", {}), rm_deps, rm_feats, sibling_feats, frozenset(gone - live))
    # Features a sibling exposes: explicit ones plus implicit features of kept optional deps.
    implicit = {n for sec in [m.get("dependencies", {})] + [s.get("dependencies", {}) for tk, s in m.get("target", {}).items() if tk in keep_targets]
                for n, s in sec.items() if isinstance(s, dict) and s.get("optional") and n not in rm_deps}
    exposed = set(feats) | implicit
    sibling_feats[m["package"]["name"]] = exposed
    sibling_feats[pkg["name"]] = exposed
    if feats:
        out.append(table("features", feats))

    def deps_section(title, deps):
        kept = {}
        for n, s in deps.items():
            if n in rm_deps:
                continue
            r = resolve(n, s, ws_deps, crate_paths)
            strip = set(cfg.get("dep_feature_strip", {}).get(n, []))
            if strip and "features" in r:
                r["features"] = [x for x in r["features"] if x not in strip]
            kept[n] = r
        if kept:
            out.append(table(title, kept))

    deps_section("dependencies", m.get("dependencies", {}))
    deps_section("build-dependencies", m.get("build-dependencies", {}))
    removed_targets = []
    for t, sec in m.get("target", {}).items():
        if t not in keep_targets:
            removed_targets.append(t)
            continue
        for kind in ("dependencies", "build-dependencies"):
            if kind in sec:
                deps_section(f"target.{q(t)}.{kind}", sec[kind])
    out.append(table("lints.rust", {"unexpected_cfgs": "allow", **cfg.get("lints_rust", {})}))
    return "\n".join(out), removed_targets


def copy_tree(src_root, dst_root, includes, excludes):
    copied = []
    for dirpath, dirnames, filenames in os.walk(src_root):
        dirnames.sort()
        for fn in sorted(filenames):
            full = os.path.join(dirpath, fn)
            rel = os.path.relpath(full, src_root)
            if not any(fnmatch.fnmatch(rel, g) for g in includes):
                continue
            if any(fnmatch.fnmatch(rel, g) for g in excludes):
                continue
            dst = os.path.join(dst_root, rel)
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            shutil.copy2(full, dst)
            copied.append(rel)
    return copied


def main():
    cfg_path, src_repo, fc_root = sys.argv[1:4]
    cfg = tomllib.load(open(cfg_path, "rb"))
    up = cfg["upstream"]
    if up.get("kind") == "crate":
        # A crates.io package: the pin is the SHA-256 of the .crate file (as in Cargo.lock).
        import glob
        files = glob.glob(os.path.expanduser(up["crate_file"]))
        if len(files) != 1 or sha256(files[0]) != up["sha256"]:
            raise SystemExit(f"{up['crate_file']}: missing or checksum differs from {up['sha256']}")
    else:
        head = subprocess.check_output(["git", "-C", src_repo, "rev-parse", "HEAD"], text=True).strip()
        if head != up["rev"]:
            raise SystemExit(f"{src_repo} is at {head}, config pins {up['rev']}")
    ws = tomllib.load(open(os.path.join(src_repo, up.get("workspace_manifest", "Cargo.toml")), "rb"))
    crate_paths = {c["name"]: f"../{c['dest']}" for c in cfg.get("crate", [])}
    crate_paths.update(cfg.get("external_paths", {}))
    sibling_feats = {}
    for d in cfg.get("dormant", []):
        harvest_dormant(d, up, src_repo, fc_root)
    for c in cfg.get("crate", []):
        src = os.path.join(src_repo, c["src"])
        dst = os.path.join(fc_root, c["into"], c["dest"])
        if os.path.exists(dst):
            shutil.rmtree(dst)
        os.makedirs(dst)
        copied = copy_tree(src, dst, c.get("include", ["src/*", "build.rs"]), c.get("exclude", []))
        for extra in c.get("extra_files", []):
            shutil.copy2(os.path.join(src_repo, extra), os.path.join(dst, os.path.basename(extra)))
            copied.append("../" * c["src"].count("/") + "../" + extra if c["src"] else extra)
        manifest, removed_targets = rewrite_manifest(os.path.join(src, "Cargo.toml"), ws, c, crate_paths, sibling_feats)
        with open(os.path.join(dst, "Cargo.toml"), "w") as f:
            f.write(f"# Harvested from {up['url']} @ {up.get('rev') or up['package']} ({c['src'] or '.'}); see ORIGIN.md.\n")
            f.write("# Generated by scripts/harvest/harvest.py - do not edit by hand.\n\n")
            f.write(manifest)
        patch_dir = os.path.join(fc_root, "third_party", "patches", c["dest"])
        patches = sorted(p for p in os.listdir(patch_dir)) if os.path.isdir(patch_dir) else []
        for p in patches:
            subprocess.check_call(["patch", "-s", "-p1", "-d", dst, "-i", os.path.join(patch_dir, p)])
        write_origin(dst, up, c, src, copied, removed_targets, patches)
        print(f"{c['dest']}: {len(copied)} files, {len(patches)} patches, {len(removed_targets)} target sections dropped")


def harvest_dormant(d, up, src_repo, fc_root):
    """Copy code kept out of the build (SPEC D-03) and its dropped manifest sections."""
    dst = os.path.join(fc_root, "dormant", d["dest"])
    if os.path.exists(dst):
        shutil.rmtree(dst)
    os.makedirs(dst)
    src = os.path.join(src_repo, d["src"])
    copied = copy_tree(src, dst, d["include"], d.get("exclude", []))
    m = tomllib.load(open(os.path.join(src, "Cargo.toml"), "rb"))
    frag = ["# Manifest sections of the upstream crate needed to re-activate this code.", ""]
    for tk in d.get("targets", []):
        sec = m["target"][tk]
        for kind, deps in sec.items():
            frag.append(table(f"target.{q(tk)}.{kind}", deps))
    with open(os.path.join(dst, "Cargo.fragment.toml"), "w") as f:
        f.write("\n".join(frag))
    write_origin(dst, up, {"dest": d["dest"], "src": d["src"], "notes": d.get("notes", []) + ["Not a Cargo package; outside the workspace (SPEC D-03)."]}, src, copied, [], [])
    print(f"dormant/{d['dest']}: {len(copied)} files")


def write_origin(dst, up, c, src, copied, removed_targets, patches):
    lines = [
        f"# ORIGIN — {c['dest']}",
        "",
        f"- Upstream: {up['url']}",
        f"- Commit: `{up['rev']}`" if "rev" in up else f"- crates.io package `{up['package']}`, .crate SHA-256 `{up['sha256']}`",
        f"- Branch at harvest: `{up.get('branch', '?')}`",
        f"- Source path: `{c['src'] or '.'}`",
        f"- License: {c.get('license', up.get('license', '?'))}",
        f"- Harvest config: `scripts/harvest/{os.path.basename(sys.argv[1])}`",
        "",
        "## Local modifications",
        "",
        "- `Cargo.toml` regenerated: workspace inheritance resolved, dev-dependencies/examples/benches/tests dropped, `publish = false`.",
    ]
    for d in c.get("remove_deps", []):
        lines.append(f"- dependency removed: `{d}`")
    for f in c.get("remove_features", []):
        lines.append(f"- feature removed: `{f}`")
    for t in removed_targets:
        lines.append(f"- target section removed: `{t}`")
    for p in patches:
        lines.append(f"- patch applied: `third_party/patches/{c['dest']}/{p}`")
    for n in c.get("notes", []):
        lines.append(f"- {n}")
    lines += ["", "## Files (SHA-256 upstream → SHA-256 in FileCraft)", ""]
    for rel in copied:
        up_path = os.path.normpath(os.path.join(src, rel))
        fc_path = os.path.normpath(os.path.join(dst, rel)) if not rel.startswith("..") else os.path.join(dst, os.path.basename(rel))
        a = sha256(up_path)
        b = sha256(fc_path) if os.path.exists(fc_path) else "(removed)"
        mark = "" if a == b else "  **modified**"
        lines.append(f"- `{rel}` `{a}` → `{b}`{mark}")
    with open(os.path.join(dst, "ORIGIN.md"), "w") as f:
        f.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
