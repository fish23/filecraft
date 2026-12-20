#!/usr/bin/env bash
# FC-ARC-05, FC-ARC-08: FileCraft in a network namespace without any network (`unshare -n`; the
# user stays who they are, because some tests drop root to `nobody`).
#
#   scripts/isolated.sh           the programs run there under strace: not one may as much as open
#                                 an internet socket; then the tests that need root and a loop device
#   scripts/isolated.sh --build   also SPEC §1.4.5 there: both builds, both test runs and
#                                 `cargo tree`, with an empty CARGO_HOME and a target of their own
#
# Needs unshare, strace, xvfb-run, python3 and release programs in target/release.
set -uo pipefail
cd "$(dirname "$0")/.."
if [[ "${1:-}" != --inside ]]; then
  for t in unshare strace xvfb-run python3; do command -v "$t" >/dev/null || { echo "NOT RUN: $t is missing"; exit 1; }; done
  # Only the loopback works there: tests talk to a server of their own on 127.0.0.1.
  lo_up='import fcntl,os,socket,struct,sys
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
fcntl.ioctl(s, 0x8914, struct.pack("16sH14x", b"lo", 1))  # SIOCSIFFLAGS, IFF_UP
os.execvp(sys.argv[1], sys.argv[1:])'
  alone=(unshare -n python3 -I -c "$lo_up")
  [[ $(id -u) == 0 ]] || alone=(unshare -rn python3 -I -c "$lo_up" unshare -U --map-user="$(id -u)" --map-group="$(id -g)")
  OLD_HOME=$HOME "${alone[@]}" "$0" --inside "${1:-}" || exit 1
  if [[ $(id -u) == 0 && -e /dev/loop-control ]]; then
    cargo test --locked --offline -p filecraft-ops --test broken_disk -- --ignored a_device >/dev/null 2>&1 \
      && echo "PASS device unplugged during a move" || { echo "FAIL device unplugged during a move"; exit 1; }
  else
    echo "NOT RUN: device unplugged during a move (needs root and a loop device)"
  fi
  exit 0
fi

fail=0
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
pass() { echo "PASS $1"; }
bad() { echo "FAIL $1"; fail=1; }
# One trace per process tree; the internet families only (X11 and D-Bus are unix sockets).
traced() { local log=$1; shift; strace -f -qq -e trace=socket,connect,sendto,sendmsg -o "$work/$log" "$@"; }
internet() { grep -hE 'AF_INET|PF_INET' "$work/$1" 2>/dev/null; }

# The check must be able to fail: a program that tries is caught, and gets nowhere.
probe='import socket
s = socket.socket(); s.settimeout(3)
try:
    s.connect(("192.0.2.1", 80)); print("connected")
except OSError: print("no network")'
if [[ $(traced probe python3 -I -c "$probe") == "no network" && -n $(internet probe) ]]; then pass "no network here, and an attempt is seen"
else bad "the namespace has a network, or attempts are not seen"; exit 1; fi

unset CARGO_HOME
export HOME=$work/home XDG_CONFIG_HOME=$work/c XDG_STATE_HOME=$work/s XDG_CACHE_HOME=$work/k XDG_DATA_HOME=$work/d
mkdir -p "$HOME" "$work/files/sub"; echo text > "$work/files/a.txt"
export FILECRAFT_REPORT=1
bin=$PWD/target/release
quiet() { # name, trace
  if [[ -n $(internet "$2") ]]; then bad "$1: $(internet "$2" | head -1)"; else pass "$1: no internet socket"; fi
}
traced cli "$bin/filecraft-cli" --root "$work/files" --read-root '*' -- list-commands >/dev/null || bad "cli runs"
quiet cli cli
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"execute","arguments":{"command":"theme.list","params":{}}}}' \
  '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"execute","arguments":{"command":"file.find","params":{"root":{"kind":"local","path":"/"}}}}}' \
  | traced mcp "$bin/filecraft-mcp" --root "$work/files" --read-root '*' > "$work/mcp.out"
[[ $(wc -l < "$work/mcp.out") == 3 ]] || bad "mcp answers"
quiet mcp mcp
for mode in --hw --soft; do
  traced "gui$mode" timeout 120 xvfb-run -a -s "-screen 0 1280x800x24 -nolisten tcp" "$bin/filecraft" --gui "$mode" --exit-after-frames=20 "$work/files" > "$work/gui.out" 2>&1
  grep -q "frames=20" "$work/gui.out" || bad "window $mode draws: $(tail -1 "$work/gui.out")"
  quiet "window $mode" "gui$mode"
done
cat > "$work/filecraft" <<W
#!/bin/sh
exec strace -f -qq -e trace=socket,connect,sendto,sendmsg -A -o "$work/tui" "$bin/filecraft" "\$@"
W
chmod +x "$work/filecraft"
python3 -I scripts/tui-smoke.py "$work/filecraft" > "$work/tui.out" 2>&1 && pass "terminal smoke test" || bad "terminal smoke test: $(tail -2 "$work/tui.out")"
quiet terminal tui

if [[ "${2:-}" == --build ]]; then
  # Its own target, removed at the end; without debug information it takes about 8 GB, not 20.
  export CARGO_HOME=$work/cargo CARGO_TARGET_DIR=$PWD/target/isolated HOME=$OLD_HOME
  export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
  trap 'rm -rf "$work" "$CARGO_TARGET_DIR"' EXIT
  mkdir -p "$CARGO_HOME"
  for c in "build --workspace" "build --workspace --release" "test --workspace --no-fail-fast" "test --workspace --release --no-fail-fast" "tree --workspace"; do
    # shellcheck disable=SC2086
    if cargo ${c} --locked --offline > "$work/cargo.out" 2>&1; then pass "cargo $c"; else bad "cargo $c"; grep -E "FAILED|panicked|^error" "$work/cargo.out" | head; tail -20 "$work/cargo.out"; fi
  done
fi
exit $fail
