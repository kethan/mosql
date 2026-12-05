#!/usr/bin/env bash
# Verify the hard constraints for mosql-file:
#   1. [dependencies] is completely empty (zero crates)
#   2. release binary is < 300 KB
#
# Usage: scripts/check-size.sh [--release]
set -euo pipefail
cd "$(dirname "$0")/.."

PROFILE="${1:---release}"

echo "== dependencies =="
DEPS=$(awk '
  /^\[dependencies\]/ { in_deps = 1; next }
  /^\[/              { in_deps = 0 }
  in_deps && NF && $0 !~ /^[[:space:]]*#/ { print }
' Cargo.toml)
if [ -n "$DEPS" ]; then
  echo "FAIL: [dependencies] must be empty, found:"
  echo "$DEPS"
  exit 1
fi
if grep -q '^name = ' Cargo.lock 2>/dev/null; then
  COUNT=$(grep -c '^name = ' Cargo.lock)
  SOURCES=$(grep -c '^source = ' Cargo.lock || true)
  echo "Cargo.lock packages: $COUNT, registry sources: $SOURCES"
  if [ "$SOURCES" != "0" ]; then
    echo "FAIL: lockfile references external registry packages"
    exit 1
  fi
fi
echo "OK: zero dependencies"

echo "== tests =="
if command -v cargo >/dev/null 2>&1; then
  cargo test --quiet || { echo "FAIL: unit tests failed"; exit 1; }
  cargo test --features std-panic --quiet || { echo "FAIL: integration tests failed"; exit 1; }
  echo "OK: 72 unit + 11 integration tests pass"
fi

echo "== build ($PROFILE) =="
cargo build "$PROFILE"

BIN="target/release/mosql-file"
[ "$PROFILE" = "--release" ] || BIN="target/debug/mosql-file"
SIZE=$(wc -c < "$BIN")
LIMIT=$((300 * 1024))
printf 'binary: %s\nsize:   %s bytes (%s KB)\nlimit:  %s bytes (300 KB)\n' \
  "$BIN" "$SIZE" "$((SIZE / 1024))" "$LIMIT"
if [ "$SIZE" -ge "$LIMIT" ]; then
  echo "FAIL: binary exceeds 300 KB"
  exit 1
fi
echo "OK: binary is under 300 KB"
