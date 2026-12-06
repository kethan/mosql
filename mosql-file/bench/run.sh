#!/usr/bin/env bash
# Time the common access patterns against a generated corpus.
#   ./scripts/check-size.sh && bench/run.sh [corpus-dir] [rows]
set -euo pipefail
cd "$(dirname "$0")/.."
BIN=target/release/mosql-file
[ -x "$BIN" ] || { echo "build first: cargo build --release" >&2; exit 1; }

CORPUS=${1:-/tmp/mosql-bench}
ROWS=${2:-200000}
[ -f "$CORPUS/users.ndjson" ] || python3 bench/gen.py "$CORPUS" "$ROWS"

bench() {
  local label="$1"; shift
  local best=999999
  for _ in 1 2 3; do
    local t0 t1 ms
    t0=$(date +%s%N); "$@" > /dev/null; t1=$(date +%s%N)
    ms=$(( (t1 - t0) / 1000000 ))
    [ "$ms" -lt "$best" ] && best=$ms
  done
  printf '%-46s %6d ms\n' "$label" "$best"
}

echo "corpus: $CORPUS ($(du -sh "$CORPUS" | cut -f1))"
bench "find  + filter + limit 20   (ndjson)"  "$BIN" "$CORPUS/users.ndjson" find   '{"city":"Pune","age":{"$gte":40}}' --limit 20
bench "find-one                      (ndjson)" "$BIN" "$CORPUS/users.ndjson" find-one '{"city":"Pune"}'
bench "count + filter               (ndjson)"  "$BIN" "$CORPUS/users.ndjson" count  '{"city":"Pune"}'
bench "count all                    (ndjson)"  "$BIN" "$CORPUS/users.ndjson" count  '{}'
bench "distinct city                (ndjson)"  "$BIN" "$CORPUS/users.ndjson" distinct city
bench "aggregate \$group             (ndjson)" "$BIN" "$CORPUS/users.ndjson" aggregate '[{"$group":{"_id":"$city","n":{"$sum":1}}}]'
bench "count + filter               (csv)"     "$BIN" "$CORPUS/big.csv" count '{"city":"Pune"}'
bench "sort + limit 10              (ndjson)"  "$BIN" "$CORPUS/users.ndjson" find '{}' --sort '{"age":-1}' --limit 10
