#!/usr/bin/env bash
# Checks the development environment for FileCraft (SPEC §1.2.5, §1.4.4).
# Downloads nothing unless --install-toolchain is given (then only the pinned Rust toolchain).
set -uo pipefail
cd "$(dirname "$0")/.."

status=0
ok()   { printf 'ok    %s\n' "$*"; }
miss() { printf 'MISS  %s\n' "$*"; status=1; }
warn() { printf 'warn  %s\n' "$*"; }

channel=$(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml)
if command -v rustup >/dev/null; then
  if rustup toolchain list | grep -q "^${channel}"; then
    ok "Rust toolchain ${channel}"
  elif [[ "${1:-}" == "--install-toolchain" ]]; then
    rustup toolchain install "${channel}" --profile minimal -c rustfmt -c clippy || miss "Rust toolchain ${channel} (install failed)"
  else
    miss "Rust toolchain ${channel} (run: scripts/bootstrap.sh --install-toolchain)"
  fi
else
  miss "rustup"
fi

for tool in git cc python3 patch; do
  command -v "$tool" >/dev/null && ok "$tool" || miss "$tool"
done

# Runtime libraries (loaded with dlopen; not needed to build). Missing GL libraries are
# allowed: FileCraft falls back to the CPU renderer (FC-UX-06).
check_lib() { ldconfig -p 2>/dev/null | grep -q "$1" && ok "runtime $1" || "$2" "runtime $1 not found${3:+ ($3)}"; }
for l in libX11.so libXcursor.so libXrandr.so libXi.so libxkbcommon.so libxkbcommon-x11.so libxcb.so; do check_lib "$l" warn "needed for X11"; done
for l in libwayland-client.so libwayland-cursor.so libwayland-egl.so; do check_lib "$l" warn "needed for Wayland"; done
for l in libEGL.so libGL.so; do check_lib "$l" warn "GL renderer; CPU fallback works without it"; done

[[ -d vendor && -f .cargo/config.toml ]] && ok "vendor/ and source replacement" || miss "vendor/ or .cargo/config.toml"
exit $status
