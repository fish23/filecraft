#!/bin/sh
# FC-ECO benchmarks (AT-FC-ECO-01/02/03): raw results on stdout, each measurement in its own
# release process. Needs about 6 GiB of free space; FC_BENCH_SIZES and FC_BENCH_SANDBOX set
# the listing and sandbox sizes.
set -eu
cd "$(dirname "$0")/.."
SIZES=${FC_BENCH_SIZES:-"1000 100000 1000000"}
SANDBOX=${FC_BENCH_SANDBOX:-"10000 30000"}
FC_BENCH_DIR=$(mktemp -d); export FC_BENCH_DIR
trap 'rm -rf "$FC_BENCH_DIR"' EXIT

echo "# $(date -u +%Y-%m-%dT%H:%MZ) commit $(git rev-parse --short HEAD)"
echo "# $(uname -sr); $(nproc) x $(lscpu | sed -n 's/^Model name: *//p'); $(free -m | awk '/^Mem:/{print $2}') MiB RAM"
echo "# file system: $(df -PT "${TMPDIR:-/tmp}" | awk 'NR==2{print $2}'); $(rustc --version); profile release"

build() { cargo test --release --offline --locked -q -p "$1" --test "$2" --no-run >&2; }
bench() { # package test-binary filter
    out=$(cargo test --release --offline --locked -q -p "$1" --test "$2" -- --ignored --exact "$3" --nocapture --test-threads=1) ||
        { echo "$out" >&2; echo "FAILED $3"; return 1; }
    echo "$out" | grep -o 'BENCH.*'
}
build filecraft-engine bench; build filecraft-sandbox bench; build filecraft-ops copy; build filecraft-ui-egui bench
cargo build --release --offline --locked -q -p filecraft >&2

for n in $SIZES; do FC_BENCH_N=$n bench filecraft-engine bench bench_listing; done
bench filecraft-ui-egui bench bench_key_to_frame
bench filecraft-engine bench bench_cancellation
bench filecraft-engine bench bench_large_copy_memory
bench filecraft-ops copy bench_copy_large_file_vs_cp
bench filecraft-engine bench bench_large_grant_list
for n in $SANDBOX; do FC_BENCH_N=$n bench filecraft-sandbox bench bench_sandbox; done
bench filecraft-sandbox bench bench_sandbox_stream
python3 -I scripts/bench_app.py target/release/filecraft
