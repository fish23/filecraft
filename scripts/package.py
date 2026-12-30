#!/usr/bin/env python3
"""Builds a Linux release archive (FC.11): the three programs, a .desktop entry, the licence
texts of everything linked into them, and SHA-256 sums; then unpacks it and checks it.

    python3 -I scripts/package.py --target riscv64gc-unknown-linux-gnu   # cross build; the check needs binfmt/qemu
    python3 -I scripts/package.py            # writes target/dist/filecraft-<version>-<commit>-<arch>.tar.gz

Nothing outside target/ is written; the binary kept in the repository root is not touched.
"""
import gzip
import hashlib
import io
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BINARIES = ["filecraft", "filecraft-cli", "filecraft-mcp"]
LICENCE_FILE = re.compile(r"^(licen[cs]e|copying|notice|unlicense|ofl|ufl|copyright)", re.IGNORECASE)

DESKTOP = """[Desktop Entry]
Type=Application
Name=FileCraft
GenericName=File Manager
Comment=Two-panel file manager
Exec=filecraft --gui %f
Terminal=false
Categories=System;FileTools;FileManager;
"""


def run(*args):
    return subprocess.run(args, cwd=ROOT, check=True, capture_output=True, text=True).stdout


# Set by --target; empty for the host.
TARGET = sys.argv[2] if len(sys.argv) == 3 and sys.argv[1] == "--target" else ""
TARGET_ARGS = ["--target", TARGET] if TARGET else []


def linked_packages():
    """(name, version, directory) of every package compiled into the three programs."""
    meta = json.loads(run("cargo", "metadata", "--format-version=1", "--offline", "--locked"))
    where = {(p["name"], p["version"]): os.path.dirname(p["manifest_path"]) for p in meta["packages"]}
    found = set()
    for binary in BINARIES:
        out = run("cargo", "tree", "--offline", "--locked", "-p", binary, "-e", "normal", *TARGET_ARGS, "--prefix", "none", "--format", "{p}")
        for line in out.splitlines():
            m = re.match(r"(\S+) v(\S+)", line)
            if m and (m[1], m[2]) in where and not m[1].startswith("filecraft"):
                found.add((m[1], m[2], where[(m[1], m[2])]))
    return sorted(found)


def licence_texts():
    """Archive path -> bytes; and the packages that carry no licence file of their own."""
    files, without = {}, []
    for name, version, directory in linked_packages():
        texts = []
        for base, dirs, names in os.walk(directory):
            dirs.sort()
            texts += [os.path.join(base, n) for n in sorted(names) if LICENCE_FILE.match(n) and not n.endswith(".rs")]
        if not texts:
            without.append(f"{name} {version}")
        for path in texts:
            rel = os.path.relpath(path, directory).replace(os.sep, "_")
            files[f"licenses/{name}-{version}/{rel}"] = open(path, "rb").read()
    fonts = os.path.join(ROOT, "third_party/epaint_default_fonts/fonts")
    for n in sorted(os.listdir(fonts)):
        if n.endswith(".txt"):
            files[f"licenses/fonts/{n}"] = open(os.path.join(fonts, n), "rb").read()
    return files, without


def main():
    run("cargo", "build", "--release", "--offline", "--locked", *TARGET_ARGS, *[a for b in BINARIES for a in ("-p", b)])
    version = re.search(r'^version = "([^"]+)"', open(os.path.join(ROOT, "Cargo.toml")).read(), re.M)[1]
    arch = TARGET.split("-")[0].replace("riscv64gc", "riscv64") if TARGET else platform.machine()
    commit = run("git", "rev-parse", "--short", "HEAD").strip()
    dirty = "-dirty" if run("git", "status", "--porcelain", "--untracked-files=no").strip() else ""
    name = f"filecraft-{version}-{commit}{dirty}-{arch}-linux"

    files = {}
    for binary in BINARIES:
        files[f"bin/{binary}"] = open(os.path.join(ROOT, "target", TARGET, "release", binary), "rb").read()
    files["share/applications/filecraft.desktop"] = DESKTOP.encode()
    for doc in ["README.md", "LICENSE-MIT", "LICENSE-APACHE", "NOTICE", "DEPENDENCIES.md", "docs/AGENT_SANDBOX.md"]:
        files[os.path.basename(doc)] = open(os.path.join(ROOT, doc), "rb").read()
    texts, without = licence_texts()
    files.update(texts)
    if without:
        note = "These packages ship no licence file; DEPENDENCIES.md names their licences:\n" + "".join(f"- {p}\n" for p in without)
        files["licenses/WITHOUT-FILE.txt"] = note.encode()
    files["SHA256SUMS"] = "".join(f"{hashlib.sha256(files[p]).hexdigest()}  {p}\n" for p in sorted(files)).encode()

    dist = os.path.join(ROOT, "target/dist")
    os.makedirs(dist, exist_ok=True)
    archive = os.path.join(dist, name + ".tar.gz")
    # The same input gives the same bytes: fixed order, owner and times.
    with open(archive, "wb") as out, gzip.GzipFile(filename="", fileobj=out, mode="wb", mtime=0) as gz:
        with tarfile.open(fileobj=gz, mode="w", format=tarfile.USTAR_FORMAT) as tar:
            for path in sorted(files):
                info = tarfile.TarInfo(f"{name}/{path}")
                info.size = len(files[path])
                info.mode = 0o755 if path.startswith("bin/") else 0o644
                tar.addfile(info, io.BytesIO(files[path]))
    with open(archive + ".sha256", "w") as f:
        f.write(f"{hashlib.sha256(open(archive, 'rb').read()).hexdigest()}  {name}.tar.gz\n")

    # The check: unpack, verify every sum, start what can start without a display.
    work = tempfile.mkdtemp(prefix="fc-package-")
    try:
        subprocess.run(["tar", "-xzf", archive, "-C", work], check=True)
        top = os.path.join(work, name)
        subprocess.run(["sha256sum", "--check", "--quiet", "SHA256SUMS"], cwd=top, check=True)
        env = dict(os.environ, HOME=work, XDG_STATE_HOME=os.path.join(work, "state"), XDG_CONFIG_HOME=os.path.join(work, "config"))
        for binary in BINARIES:
            done = subprocess.run([os.path.join(top, "bin", binary), "--help"], env=env, capture_output=True, timeout=60)
            text = (done.stdout + done.stderr).decode(errors="replace")
            if "sage" not in text:
                sys.exit(f"FAIL {binary} --help: {text!r}")
        listed = subprocess.run([os.path.join(top, "bin", "filecraft-cli"), "list-commands"], env=env, capture_output=True, check=True, timeout=60)
        assert b"nav.goto" in listed.stdout
    finally:
        shutil.rmtree(work, ignore_errors=True)
    size = os.path.getsize(archive) / 1048576
    print(f"package: PASS {os.path.relpath(archive, ROOT)} ({size:.1f} MiB, {len(files)} files, {len(without)} packages without a licence file)")


main()
