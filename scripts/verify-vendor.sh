#!/usr/bin/env bash
# Integrity and consistency of third_party/, dormant/ and vendor/ (SPEC §1.4.4).
set -euo pipefail
cd "$(dirname "$0")/.."
exec python3 -I scripts/verify_vendor.py "$@"
