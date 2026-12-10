#!/usr/bin/env bash
# Explicit, controlled update of one dependency source (SPEC §1.4.4, §1.4.6).
# Never runs during a normal build. Needs network access; run outside the offline sandbox.
#
#   scripts/update-vendor.sh harvest <egui|winit|craft|softrender> <checkout-dir>
#       Re-harvest from a checkout at the commit pinned in scripts/harvest/<name>.toml
#       (edit `rev` there first to move a pin; egui and winit move together).
#   scripts/update-vendor.sh crate <name> <version>
#       Move one crates.io package to an exact version and re-vendor.
#
# Afterwards: review `git diff`, update the history in DEPENDENCIES.md, then run the full
# regression suite, API checks and benchmarks. An update with a regression is not accepted.
set -euo pipefail
cd "$(dirname "$0")/.."

# The offline source replacement is set aside while the update talks to crates.io.
mv .cargo/config.toml .cargo/config.toml.offline
trap 'mv .cargo/config.toml.offline .cargo/config.toml' EXIT

case "${1:-}" in
  harvest)
    name=${2:?config name}; src=${3:?checkout dir}
    python3 -I scripts/harvest/harvest.py "scripts/harvest/${name}.toml" "$src" "$PWD"
    ;;
  crate)
    pkg=${2:?package}; ver=${3:?version}
    cargo update -p "$pkg" --precise "$ver"
    ;;
  *)
    sed -n '2,15p' "$0"; exit 2 ;;
esac

# Re-vendor exactly what Cargo.lock names, then regenerate the evidence.
cargo vendor --locked --versioned-dirs vendor >/dev/null
mv .cargo/config.toml.offline .cargo/config.toml
trap - EXIT
python3 -I scripts/prune_vendor.py
python3 -I scripts/gen_dependencies.py
scripts/verify-vendor.sh
