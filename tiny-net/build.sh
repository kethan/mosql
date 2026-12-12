#!/usr/bin/env bash
# build.sh — build both tiny_net targets and print their sizes.
#   1) pure Zig binary (host)           2) scriptc TypeScript binary + FFI object
# Twin of build.ps1 (Windows). Requires: zig (or `pip install ziglang`), scriptc.
set -euo pipefail
cd "$(dirname "$0")"

if command -v zig >/dev/null 2>&1; then
  ZIG=(zig)
elif python3 -c "import ziglang" 2>/dev/null; then
  ZIG=(python3 -m ziglang)
elif [ -x /tmp/zigenv/bin/python ] && /tmp/zigenv/bin/python -c "import ziglang" 2>/dev/null; then
  ZIG=(/tmp/zigenv/bin/python -m ziglang)
else
  echo "zig not found - install with: pip install ziglang  (needs Zig 0.17.1+)" >&2
  exit 1
fi

mkdir -p dist lib

# --- libcurl link name -----------------------------------------------------
# Minimal systems ship only libcurl.so.N (no dev symlink, no root): expose a
# local lib/libcurl.so and point the linker at it via LIBRARY_PATH.
if [ ! -e lib/libcurl.so ]; then
  sys_curl="$(ls /usr/lib/*/libcurl.so.* /usr/lib/libcurl.so.* 2>/dev/null | head -1 || true)"
  if [ -n "$sys_curl" ]; then
    ln -sf "$sys_curl" lib/libcurl.so
    echo "link: lib/libcurl.so -> $sys_curl"
  fi
fi
export LIBRARY_PATH="$PWD/lib${LIBRARY_PATH:+:$LIBRARY_PATH}"

# --- 1) C-ABI objects: all five targets compile from any host ---------------
"${ZIG[@]}" build-obj src/tiny_net.zig -target x86_64-linux-gnu -lc -O ReleaseSmall -fstrip -femit-bin=dist/tiny_net_linux.o
"${ZIG[@]}" build-obj src/tiny_net.zig -target aarch64-linux-gnu -lc -O ReleaseSmall -fstrip -femit-bin=dist/tiny_net_linux_arm.o
"${ZIG[@]}" build-obj src/tiny_net.zig -target x86_64-windows-gnu    -O ReleaseSmall -fstrip -femit-bin=dist/tiny_net_win.o
"${ZIG[@]}" build-obj src/tiny_net.zig -target aarch64-macos      -lc -O ReleaseSmall -fstrip -femit-bin=dist/tiny_net_mac.o
"${ZIG[@]}" build-obj src/tiny_net.zig -target x86_64-macos       -lc -O ReleaseSmall -fstrip -femit-bin=dist/tiny_net_mac_x64.o
echo "objects: dist/tiny_net_{linux,linux_arm,win,mac,mac_x64}.o"

# CI freshness check rebuilds only the committed artifacts (no demo binary,
# no scriptc): OBJECTS_ONLY=1 ./build.sh && git diff --exit-code dist/
if [ "${OBJECTS_ONLY:-0}" = "1" ]; then
  echo "objects-only: skipping demo binary and scriptc builds"
  exit 0
fi

# --- 2) pure Zig demo binary (host target) ---------------------------------
case "$(uname -s)" in
  Linux)  "${ZIG[@]}" build-exe src/main.zig -lc -L"$PWD/lib" -lcurl -O ReleaseSmall -fstrip -femit-bin=dist/tiny-net ;;
  Darwin) "${ZIG[@]}" build-exe src/main.zig -lc -O ReleaseSmall -fstrip -femit-bin=dist/tiny-net ;;
  *)      "${ZIG[@]}" build-exe src/main.zig -O ReleaseSmall -fstrip -femit-bin=dist/tiny-net ;;
esac

# --- 3) scriptc TypeScript binary + FFI manifest (host target) -------------
case "$(uname -s)" in
  Darwin) FFI_MANIFEST="ffi/macos.json" ;;
  *)      FFI_MANIFEST="ffi/linux.json" ;;
esac
scriptc coverage examples/app.ts --ffi "$FFI_MANIFEST"
scriptc build examples/app.ts --ffi "$FFI_MANIFEST" -o dist/tiny-net-app

# --- 4) sizes ---------------------------------------------------------------
pure_bytes=$(stat -c%s dist/tiny-net 2>/dev/null || stat -f%z dist/tiny-net)
app_bytes=$(stat -c%s dist/tiny-net-app 2>/dev/null || stat -f%z dist/tiny-net-app)
obj_bytes=$(stat -c%s dist/tiny_net_*.o | awk '{s+=$1} END {print s}')
kb() { awk -v b="$1" 'BEGIN { printf "%.1f", b / 1024 }'; }
echo ""
echo "=== tiny_net sizes ==="
echo "pure Zig binary:        ${pure_bytes} bytes ($(kb "$pure_bytes") KB)"
echo "scriptc + FFI binary:   ${app_bytes} bytes ($(kb "$app_bytes") KB)"
echo "zig C-ABI objects (x5): ${obj_bytes} bytes"
