#!/usr/bin/env bash
# Tour every `POST /query` op against a running `mosql-file serve`.
#
#   cd examples/mosql-file/serve-app
#   mosql-file serve --static . &        # or: mosql-file serve
#   ./api-tour.sh
#
# Targets `tour.ndjson` (created here, cleaned up at the end) so the notes
# app's data stays untouched. The server resolves file paths against its own
# working directory — run it from this folder.
set -euo pipefail

URL="${MOSQL_URL:-http://127.0.0.1:8787}"
FILE="tour.ndjson"

Q() { # Q '<json request>' — print request and response
  printf '\n→ %s\n' "$1"
  curl -sS "$URL/query" -H 'content-type: application/json' -d "$1"
  printf '\n'
}

echo "=== health ==="
curl -sS "$URL/health"; echo

echo "=== insert-many ==="
Q "{\"id\":1,\"file\":\"$FILE\",\"op\":\"insert-many\",\"docs\":[
  {\"_id\":\"t1\",\"city\":\"Pune\",\"amount\":899,\"paid\":true},
  {\"_id\":\"t2\",\"city\":\"Chennai\",\"amount\":1200,\"paid\":false},
  {\"_id\":\"t3\",\"city\":\"Pune\",\"amount\":300,\"paid\":true},
  {\"_id\":\"t4\",\"city\":\"Kochi\",\"amount\":450,\"paid\":true}]}"

echo "=== find (query operators + select/sort/limit) ==="
Q "{\"id\":2,\"file\":\"$FILE\",\"op\":\"find\",
  \"query\":{\"paid\":true,\"amount\":{\"\$gte\":400}},
  \"select\":[\"city\",\"amount\"],\"sort\":{\"amount\":-1},\"limit\":5}"

echo "=== find-one ==="
Q "{\"id\":3,\"file\":\"$FILE\",\"op\":\"find-one\",\"query\":{\"_id\":\"t2\"}}"

echo "=== count ==="
Q "{\"id\":4,\"file\":\"$FILE\",\"op\":\"count\",\"query\":{\"city\":\"Pune\"}}"

echo "=== distinct ==="
Q "{\"id\":5,\"file\":\"$FILE\",\"op\":\"distinct\",\"field\":\"city\"}"

echo "=== update (\$set + returning) ==="
Q "{\"id\":6,\"file\":\"$FILE\",\"op\":\"update\",
  \"query\":{\"_id\":\"t2\"},\"update\":{\"\$set\":{\"paid\":true}},\"returning\":\"paid\"}"

echo "=== aggregate (\$group) ==="
Q "{\"id\":7,\"file\":\"$FILE\",\"op\":\"aggregate\",\"pipeline\":[
  {\"\$group\":{\"_id\":\"\$city\",\"total\":{\"\$sum\":\"\$amount\"}}},
  {\"\$sort\":{\"total\":-1}}]}"

echo "=== schema (one-pass per-field stats) ==="
Q "{\"id\":8,\"file\":\"$FILE\",\"op\":\"schema\"}"

echo "=== db mode: collections + drop ==="
Q "{\"id\":9,\"db\":\"./tour-db\",\"collection\":\"scratch\",
  \"op\":\"insert\",\"doc\":{\"x\":1}}"
Q "{\"id\":10,\"db\":\"./tour-db\",\"op\":\"collections\"}"
Q "{\"id\":11,\"db\":\"./tour-db\",\"collection\":\"scratch\",\"op\":\"drop\"}"

echo "=== cleanup ==="
Q "{\"id\":12,\"file\":\"$FILE\",\"op\":\"delete\",\"query\":{\"_id\":{\"\$in\":[\"t1\",\"t2\",\"t3\",\"t4\"]}},\"allowDeleteAll\":true}"
rm -rf tour-db

echo
echo "✓ tour complete — restart the server or reload the notes app."
