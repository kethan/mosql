#!/usr/bin/env bash
# Rebuilds the local dev toolchain (sandbox /tmp does not survive restarts).
# Idempotent: safe to run after every workspace restart.
#   - python venv with ziglang (zig cc / zig build-obj) + pyyaml (yaml lint)
#   - clang shim on PATH so zig's cc driver resolves system headers/libs
#   - scriptc@0.5.2 for the zig test harness
#   - libcurl.so symlink for the FFI harness (libcurl.so.4 -> libcurl.so)
# Usage: PATH-bootstrap.sh   (then: PATH="/tmp/zigenv/bin:$PATH" ./build.sh|./test.sh)
set -euo pipefail

if ! [ -x /tmp/zigenv/bin/zig ]; then
  python3 -m venv /tmp/zigenv
  /tmp/zigenv/bin/pip install --quiet ziglang==0.17.1 pyyaml
fi

# the ziglang wheel ships `python-zig`; expose it as `zig` for build.sh/cmake.
if ! [ -e /tmp/zigenv/bin/zig ]; then
  ln -sf python-zig /tmp/zigenv/bin/zig
fi

# clang shim: zig's cc driver calls `clang -target <triple>`; point it at the
# host clang with the triple rewritten to the host glibc triple, and add the
# libcurl include/lib hints for the harness link.
if ! [ -e /tmp/zigenv/bin/clang ]; then
  cat > /tmp/zigenv/bin/clang <<'SH'
#!/usr/bin/env bash
args=()
for a in "$@"; do
  case "$a" in
    -target) args+=(-target x86_64-unknown-linux-gnu) ;;
    *) args+=("$a") ;;
  esac
done
exec /usr/bin/clang -I/usr/include/x86_64-linux-gnu -L/usr/lib/x86_64-linux-gnu "${args[@]}"
SH
  chmod +x /tmp/zigenv/bin/clang
fi

if ! command -v scriptc >/dev/null 2>&1; then
  npm install -g scriptc@0.5.2 >/dev/null
fi

if ! [ -e /usr/lib/x86_64-linux-gnu/libcurl.so ]; then
  sudo ln -sf libcurl.so.4 /usr/lib/x86_64-linux-gnu/libcurl.so
fi

echo "toolchain ready: $(/tmp/zigenv/bin/zig version)"
