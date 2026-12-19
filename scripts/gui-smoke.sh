#!/bin/sh
# FC.04 renderer smoke test on a real X server (Xvfb + Mesa): every launcher mode paints frames,
# and a broken GL stack falls back to the CPU renderer under --gui but fails under --hw (D-13).
set -eu
BIN=${1:-target/debug/filecraft}
export XDG_STATE_HOME="${TMPDIR:-/tmp}/fc-smoke-state" FILECRAFT_REPORT=1
run() { timeout 60 xvfb-run -a -s "-screen 0 1280x800x24" "$BIN" "$@" --exit-after-frames=5 / 2>&1 | grep '^filecraft:'; }
fail=0
check() { if echo "$2" | grep -q "$3"; then echo "PASS $1: $2"; else echo "FAIL $1: $2"; fail=1; fi; }
check gui "$(run --gui)" "renderer=gl frames=5"
check hw "$(run --hw)" "renderer=gl frames=5"
check soft "$(run --soft)" "renderer=soft frames=5"
check safe-mode "$(run --safe-mode)" "renderer=soft frames=5"
# FC-UX-06/07, FC-SET-03: the renderer setting counts without a flag; safe mode leaves damaged
# settings as they are, writes no session, and the log says what ran.
cfg=$(mktemp -d); mkdir -p "$cfg/c/filecraft"
printf '{"renderer": "soft"}' > "$cfg/c/filecraft/settings.json"
check setting "$(XDG_CONFIG_HOME="$cfg/c" run --gui)" "renderer=soft frames=5"
check flag-wins "$(XDG_CONFIG_HOME="$cfg/c" run --hw)" "renderer=gl frames=5"
printf '{"theme": ' > "$cfg/c/filecraft/settings.json"
check safe-diagnosis "$(XDG_CONFIG_HOME="$cfg/c" XDG_STATE_HOME="$cfg/s" run --safe-mode)" "settings.json is damaged at line 1"
check safe-untouched "$(ls "$cfg/c/filecraft"; cat "$cfg/c/filecraft/settings.json"; ls "$cfg/s/filecraft"/session* 2>&1)" "theme"
if [ "$(ls "$cfg/c/filecraft")" != settings.json ] || ls "$cfg/s/filecraft"/session* >/dev/null 2>&1; then echo "FAIL safe-writes"; fail=1; else echo "PASS safe-writes"; fi
check log "$(cat "$cfg/s/filecraft/log/filecraft.log")" "starts, safe mode"
check log-renderer "$(cat "$cfg/s/filecraft/log/filecraft.log")" "window drawn by the processor"
# SB-CR-T09: a Change Review paints on both renderers (a sandbox made first, then looked at).
rvdir=$(mktemp -d); mkdir -p "$rvdir/base"; echo one > "$rvdir/base/a.txt"
rvid=$(timeout 60 xvfb-run -a -s "-screen 0 1280x800x24" "$BIN" --gui --sandbox "$rvdir/base" --exit-after-frames=3 2>&1 | sed -n 's/^filecraft: sandbox \([0-9a-f]\{32\}\) .*/\1/p' | head -1)
runr() { timeout 60 xvfb-run -a -s "-screen 0 1280x800x24" "$BIN" --review "$rvid" "$@" --exit-after-frames=5 2>&1 | grep '^filecraft:'; }
check review-gl "$(runr --hw)" "renderer=gl frames=5"
check review-soft "$(runr --soft)" "renderer=soft frames=5"
export __EGL_VENDOR_LIBRARY_FILENAMES=/nonexistent.json __GLX_VENDOR_LIBRARY_NAME=nonexistent LIBGL_DRIVERS_PATH=/nonexistent
check gui-without-gl "$(run --gui)" "renderer=soft frames=5 fallback=no usable GL"
check hw-without-gl "$(run --hw || true)" "no usable GL configuration"
exit $fail
