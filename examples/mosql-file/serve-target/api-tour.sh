#!/usr/bin/env bash
# Tour every op `serve --target` serves, over both doors (/query and REST).
#
#   cp mosql-targets.example.json ../mosql-targets.json && $EDITOR ../mosql-targets.json
#   mosql-file serve --target lb-prod &
#   ./api-tour.sh [collection]        # default: tour_notes
#
# The collection must already exist in the target, with at least the
# columns this tour writes: _id (text), title (text), done (boolean/0-1).
# Target mode has no DDL op — create the table once via your provider's
# console or SQL.
#
# Rows are written with _id tour-* and deleted again at the end, so a
# re-run stays idempotent against real data.
set -euo pipefail

URL="${MOSQL_URL:-http://127.0.0.1:8787}"
COLL="${1:-tour_notes}"

Q() { # Q '<json request>' — print request and response
  printf '\n→ %s\n' "$1"
  curl -sS "$URL/query" -H 'content-type: application/json' -d "$1"
  printf '\n'
}
R() { # R METHOD /path [json] — REST call
  printf '\n→ %s %s%s\n' "$1" "$2" "${3:+  $3}"
  if [ "$#" -ge 3 ]; then
    curl -sS -X "$1" "$URL$2" -H 'content-type: application/json' -d "$3"
  else
    curl -sS -X "$1" "$URL$2"
  fi
  printf '\n'
}

echo "=== health ==="
curl -sS "$URL/health"; echo

echo "=== REST: create + list + get ==="
R POST  "/api/v1/$COLL" '{"_id":"tour-1","title":"walk the dog","done":false}'
R GET   "/api/v1/$COLL"
R GET   "/api/v1/$COLL/tour-1"

echo "=== REST: patch + replace + remove ==="
R PATCH "/api/v1/$COLL/tour-1" '{"done":true}'
R PUT   "/api/v1/$COLL/tour-1" '{"_id":"tour-1","title":"walk the dog (again)","done":false}'
R DELETE "/api/v1/$COLL/tour-1"

echo "=== /query: insert-many ==="
Q "{\"id\":1,\"file\":\"$COLL\",\"op\":\"insert-many\",\"docs\":[
  {\"_id\":\"tour-1\",\"title\":\"alpha\",\"done\":true},
  {\"_id\":\"tour-2\",\"title\":\"beta\",\"done\":false},
  {\"_id\":\"tour-3\",\"title\":\"gamma\",\"done\":true}]}"

echo "=== /query: find (query + select + sort + limit) ==="
Q "{\"id\":2,\"file\":\"$COLL\",\"op\":\"find\",
  \"query\":{\"done\":true},\"select\":[\"title\"],\"sort\":{\"title\":1},\"limit\":5}"

echo "=== /query: find-one ==="
Q "{\"id\":3,\"file\":\"$COLL\",\"op\":\"find-one\",\"query\":{\"_id\":\"tour-2\"}}"

echo "=== /query: count ==="
Q "{\"id\":4,\"file\":\"$COLL\",\"op\":\"count\",\"query\":{\"done\":true}}"

echo "=== /query: update (\$set + returning) ==="
Q "{\"id\":5,\"file\":\"$COLL\",\"op\":\"update\",
  \"query\":{\"_id\":\"tour-2\"},\"update\":{\"\$set\":{\"done\":true}},\"returning\":\"done\"}"

echo "=== /query: delete (cleanup) ==="
Q "{\"id\":6,\"file\":\"$COLL\",\"op\":\"delete\",\"query\":{\"_id\":{\"\$in\":[\"tour-1\",\"tour-2\",\"tour-3\"]}},\"allowDeleteAll\":true}"

echo
echo "done — every supported op answered over $URL against '$COLL'."
