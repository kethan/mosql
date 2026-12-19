#!/usr/bin/env bash
# test.sh — end-to-end: build both targets, run the pure-Zig server, drive it
# with the scriptc FFI client, and verify the streaming file copy.
set -euo pipefail
cd "$(dirname "$0")"

./build.sh

PORT=9109

# --- pure-Zig file copy ------------------------------------------------------
rm -f dist/index.copy.html
./dist/tiny-net copy examples/www/index.html dist/index.copy.html
cmp examples/www/index.html dist/index.copy.html
echo "ok - pure zig stream copy (cmp)"

# --- pure-Zig server, scriptc FFI client ------------------------------------
./dist/tiny-net serve "$PORT" examples/www &
SRV=$!
trap 'kill "$SRV" 2>/dev/null || true' EXIT

up=""
for _ in $(seq 1 40); do
  if curl -sf "http://127.0.0.1:$PORT/ping" >/dev/null 2>&1; then up=1; break; fi
  sleep 0.25
done
if [ -z "$up" ]; then
  echo "FAIL - server did not come up on :$PORT"
  exit 1
fi
echo "ok - pure zig server is up (:$PORT)"

./dist/tiny-net-app "$PORT"
rc=$?
kill "$SRV" 2>/dev/null || true
trap - EXIT
echo "test.sh: all green (client rc=$rc)"
