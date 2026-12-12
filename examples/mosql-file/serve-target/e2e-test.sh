#!/usr/bin/env bash
# End-to-end test of `serve --target` (the `remote` feature) against a REAL
# serverless DB, on your laptop. Starts the server itself, asserts every op
# over both doors (/query and REST), then cleans up after itself.
#
#   Preconditions
#     * ./mosql-targets.json in the directory you run this from (copy
#       mosql-targets.example.json, fill in url+token, chmod 600)
#     * the collection exists in the target — target mode has no DDL, so
#       create it once via your provider console or SQL:
#         CREATE TABLE notes (_id TEXT PRIMARY KEY, title TEXT, done BOOLEAN);
#     * a binary with `remote`: a release download, or
#       `cargo build --release --features remote` in mosql-file/
#
#   Usage
#     ./e2e-test.sh <target-name> [collection]      # default: notes
#     MOSQL_BIN=/path/to/mosql-file MOSQL_PORT=9000 ./e2e-test.sh turso-prod
#
# Rows are written with unique `_id e2e-*` markers and deleted again (both
# doors' delete paths are exercised), so a re-run stays idempotent against
# real data. Sequential only — the target client serves one request at a
# time by design.
set -euo pipefail

TARGET="${1:-}"
COLL="${2:-notes}"
PORT="${MOSQL_PORT:-8787}"
URL="${MOSQL_URL:-http://127.0.0.1:$PORT}"
if [ -z "$TARGET" ]; then
  echo "usage: $0 <target-name> [collection]   (target from ./mosql-targets.json)" >&2
  exit 2
fi

# --- locate a binary built with the remote feature ------------------------
BIN="${MOSQL_BIN:-}"
if [ -z "$BIN" ]; then
  for c in ./mosql-file mosql-file \
           ../../../mosql-file/target/release/mosql-file \
           ../../../target/release/mosql-file; do
    if [ -x "$c" ] || command -v "$c" >/dev/null 2>&1; then BIN="$c"; break; fi
  done
fi
if [ -z "$BIN" ]; then
  echo "no mosql-file binary found — set MOSQL_BIN=... or build with:" >&2
  echo "  (cd mosql-file && cargo build --release --features remote)" >&2
  exit 2
fi

[ -f ./mosql-targets.json ] || {
  echo "./mosql-targets.json not found in $(pwd)." >&2
  echo "Copy mosql-targets.example.json here, fill it in, chmod 600." >&2
  exit 2
}

# --- unique markers for this run (cleanup targets) ------------------------
M="e2e-$(date +%s)-$$"
ID1="$M-1"; ID2="$M-2"; ID3="$M-3"
T1="alpha-$M"; T2="beta-$M"; T3="gamma-$M"

# --- server lifecycle -----------------------------------------------------
LOG="$(mktemp)"
SRV=""
cleanup() {
  # Best-effort: remove any rows this run left behind, then stop the server.
  if [ -n "$SRV" ]; then
    curl -sS -m 5 -X POST "$URL/query" -H 'content-type: application/json' \
      -d "{\"file\":\"$COLL\",\"op\":\"delete\",\"query\":{\"_id\":\"\$in\":[\"$ID1\",\"$ID2\",\"$ID3\"]},\"allowDeleteAll\":true}" \
      >/dev/null 2>&1 || true
    kill "$SRV" 2>/dev/null || true
    wait "$SRV" 2>/dev/null || true
  fi
  rm -f "$LOG"
}
trap cleanup EXIT

echo "== starting: $BIN serve --target $TARGET --addr 127.0.0.1:$PORT"
"$BIN" serve --target "$TARGET" --addr "127.0.0.1:$PORT" >"$LOG" 2>&1 &
SRV=$!

# Wait for /health; if the process dies first, show why (a binary built
# without `--features remote` exits here with "--target" unrecognized).
CODE=000
for _ in $(seq 1 50); do
  CODE=$(curl -sS -m 2 -o /dev/null -w '%{http_code}' "$URL/health" 2>/dev/null || echo 000)
  [ "$CODE" = "200" ] && break
  if ! kill -0 "$SRV" 2>/dev/null; then
    echo "server exited before /health answered:" >&2
    sed 's/^/  | /' "$LOG" >&2
    exit 1
  fi
  sleep 0.2
done
[ "$CODE" = "200" ] || { echo "/health never answered (last: $CODE)" >&2; sed 's/^/  | /' "$LOG" >&2; exit 1; }
echo "== server up on $URL (pid $SRV)"

# --- assertion helpers (curl + grep only; no jq required) ------------------
PASS=0; FAIL=0
CODE=000; BODY=""
ok()  { PASS=$((PASS + 1)); echo "  ok  $1"; }
bad() { FAIL=$((FAIL + 1)); echo "  FAIL $1"; }
req() { # req METHOD PATH [json-body] -> $CODE / $BODY (status is last line)
  local m="$1" p="$2" data="${3:-}"
  local out
  if [ -n "$data" ]; then
    out=$(curl -sS -m 30 -w $'\n%{http_code}' -X "$m" "$URL$p" \
      -H 'content-type: application/json' -d "$data" 2>&1) || out=$'\n'"000"
  else
    out=$(curl -sS -m 30 -w $'\n%{http_code}' -X "$m" "$URL$p" \
      -H 'content-type: application/json' 2>&1) || out=$'\n'"000"
  fi
  CODE=${out##*$'\n'}
  BODY=${out%$'\n'*}
}
is2xx() { [ "$CODE" -ge 200 ] 2>/dev/null && [ "$CODE" -lt 300 ] 2>/dev/null; }
expect2xx() { if is2xx; then ok "$1 (HTTP $CODE)"; else bad "$1 (HTTP $CODE): $BODY"; fi; }
expect_no_error() {
  case "$BODY" in
    *'"error"'*) bad "$1 — error body: $BODY" ;;
    *) ok "$1" ;;
  esac
}
expect_has() { # expect_has "label" "substring"
  case "$BODY" in
    *"$2"*) ok "$1" ;;
    *) bad "$1 — expected '$2' in: $BODY" ;;
  esac
}
expect_lacks() {
  case "$BODY" in
    *"$2"*) bad "$1 — unexpected '$2' in: $BODY" ;;
    *) ok "$1" ;;
  esac
}
Q() { # Q id json-request-payload
  req POST /query "{\"id\":$1,\"file\":\"$COLL\",$2}"
}

echo "== /health"
req GET /health
expect2xx "health"
expect_no_error "health body"

echo "== preflight: target + collection reachable"
Q 0 '"op":"find","query":{"_id":"'"$M"'-none"},"limit":1'
expect2xx "preflight find"
if case "$BODY" in *'"error"'*) true ;; *) false ;; esac; then
  echo "target/collection preflight failed: $BODY" >&2
  echo "hints:" >&2
  echo "  - ./mosql-targets.json has the right name ('$TARGET') and token" >&2
  echo "  - table '$COLL' exists? (target mode has no DDL):" >&2
  echo "      CREATE TABLE $COLL (_id TEXT PRIMARY KEY, title TEXT, done BOOLEAN);" >&2
  exit 1
fi
ok "preflight passed"

echo "== REST door: create · get · list · patch · delete"
req POST "/api/v1/$COLL" "{\"_id\":\"$ID1\",\"title\":\"$T1\",\"done\":false}"
expect2xx "REST create"
expect_no_error "REST create body"
req GET "/api/v1/$COLL/$ID1"
expect2xx "REST get"
expect_has "REST get returns the row" "$T1"
req GET "/api/v1/$COLL"
expect2xx "REST list"
expect_has "list contains the row" "$T1"
req PATCH "/api/v1/$COLL/$ID1" '{"done":true}'
expect2xx "REST patch"
expect_no_error "REST patch body"
req GET "/api/v1/$COLL/$ID1"
expect2xx "REST get after patch"
expect_has "row survives patch" "$T1"

echo "== /query door: insert-many · find · find-one · count · update"
Q 1 '"op":"insert-many","docs":[
  {"_id":"'"$ID2"'","title":"'"$T2"'","done":true},
  {"_id":"'"$ID3"'","title":"'"$T3"'","done":false}]}'
expect2xx "insert-many"
expect_no_error "insert-many body"
Q 2 '"op":"find","query":{"_id":{"$in":["'"$ID1"'","'"$ID2"'","'"$ID3"'"]}}'
expect2xx "find"
expect_has "find returns row 1" "$T1"
expect_has "find returns row 2" "$T2"
expect_has "find returns row 3" "$T3"
Q 3 '"op":"find-one","query":{"_id":"'"$ID2"'"}'
expect2xx "find-one"
expect_has "find-one returns row 2" "$T2"
Q 4 '"op":"count","query":{"_id":{"$in":["'"$ID1"'","'"$ID2"'","'"$ID3"'"]}}'
expect2xx "count"
expect_no_error "count body"
Q 5 '"op":"update","query":{"_id":"'"$ID2"'"},"update":{"$set":{"title":"'"$T2"'-upd"}},"returning":"title"'
expect2xx "update"
expect_no_error "update body"
Q 6 '"op":"find-one","query":{"_id":"'"$ID2"'"}'
expect2xx "find after update"
expect_has "updated title is visible" "$T2-upd"

echo "== cleanup through both doors + verify gone"
req DELETE "/api/v1/$COLL/$ID1"
expect2xx "REST delete row 1"
Q 7 '"op":"delete","query":{"_id":{"$in":["'"$ID2"'","'"$ID3"'"]}},"allowDeleteAll":true'
expect2xx "query delete rows 2+3"
expect_no_error "query delete body"
Q 8 '"op":"find","query":{"_id":{"$in":["'"$ID1"'","'"$ID2"'","'"$ID3"'"]}}'
expect2xx "verify find"
expect_lacks "no test rows remain" "$T1"
expect_lacks "no test rows remain (2)" "$T2-upd"

echo
echo "remote e2e: $PASS passed, $FAIL failed  (target=$TARGET collection=$COLL)"
[ "$FAIL" -eq 0 ]
