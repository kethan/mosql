#!/usr/bin/env bash
# Smoke suite for mo M1 — every expectation hand-derived from the
# Rust semantics read in engine.rs / store.rs (see BATTLE.md checkpoints).
set -u
cd "$(dirname "$0")"
BIN=${BIN:-zig-out/bin/mo}
FIX=tests/people.ndjson
pass=0; fail=0

check() { # check <name> <expected> <actual>
  if [ "$2" = "$3" ]; then pass=$((pass+1)); else
    fail=$((fail+1)); echo "FAIL: $1"
    echo "  expected: $2"
    echo "  actual:   $3"
  fi
}

# --- version/help/usage exit codes ---
"$BIN" --version >/dev/null; check "version exit" "0" "$?"
"$BIN" >/dev/null 2>&1; check "no-args exit (usage)" "2" "$?"
"$BIN" "$FIX" >/dev/null 2>&1; check "missing-cmd exit (usage)" "2" "$?"
"$BIN" "$FIX" frobnicate >/dev/null 2>&1; check "unknown-cmd exit" "2" "$?"
"$BIN" "$FIX" find --bogus >/dev/null 2>&1; check "unknown-flag exit" "2" "$?"
"$BIN" missing.ndjson find >/dev/null 2>&1; check "missing-file exit (empty, rust parity)" "0" "$?"
# rust relaxed-parses `notjson` as a bare-word string; matches() then
# rejects it: `query must be a JSON object`, exit 1.
"$BIN" "$FIX" find 'notjson' >/dev/null 2>&1; check "bad query type exit" "1" "$?"

# --- find all: JSON array, one line, first-seen key order ---
out=$("$BIN" "$FIX" find)
check "find count" "5" "$(printf '%s' "$out" | grep -o 'name' | wc -l | tr -d ' ')"
check "find is one line" "1" "$(echo "$out" | wc -l | tr -d ' ')"
check "find first key" "[" "$(printf '%s' "$out" | head -c1)"
exp='{"name":"alice","age":30,"tags":["a","b"],"score":9.5,"active":true,"addr":{"city":"Paris"}}'
check "key order prefix" "$exp" "$(printf '%s' "$out" | tail -c +2 | head -c "${#exp}")"

# --- count ---
check "count all" "5" "$("$BIN" "$FIX" count)"
check "count age=30" "2" "$("$BIN" "$FIX" count '{"age":30}')"
check "count empty query" "5" "$("$BIN" "$FIX" count '{}')"
check "count null query (match-all)" "5" "$("$BIN" "$FIX" count 'null')"

# --- comparisons & type gating (engine.rs compare_cmp) ---
check "count age>30" "1" "$("$BIN" "$FIX" count '{"age":{"$gt":30}}')"
check "count age>=30" "3" "$("$BIN" "$FIX" count '{"age":{"$gte":30}}')"
check "count age<30" "1" "$("$BIN" "$FIX" count '{"age":{"$lt":30}}')"
check "count age!=30" "3" "$("$BIN" "$FIX" count '{"age":{"$ne":30}}')"
# null never satisfies ranges (compare_cmp: None|Null => false)
check "count age>null never" "0" "$("$BIN" "$FIX" count '{"age":{"$gt":null}}')"
# cross-type range is false (type gate)
check "count age>\"x\" false" "0" "$("$BIN" "$FIX" count '{"age":{"$gt":"x"}}')"
# missing == null for equality (compare_eq)
check "count missing==null" "5" "$("$BIN" "$FIX" count '{"nope":null}')"

# --- $in / $nin / $exists / $type / $size ---
check "count name in [alice,eve]" "2" "$("$BIN" "$FIX" count '{"name":{"$in":["alice","eve"]}}')"
check 'count $nin' '3' "$("$BIN" "$FIX" count '{"name":{"$nin":["alice","eve"]}}')"
# $exists: explicit null counts as NOT existing (engine quirk)
check "count age exists" "4" "$("$BIN" "$FIX" count '{"age":{"$exists":true}}')"
check "count age exists=false" "1" "$("$BIN" "$FIX" count '{"age":{"$exists":false}}')"
check 'count $type string' "5" "$("$BIN" "$FIX" count '{"name":{"$type":"string"}}')"
check 'count $type number (null not number)' "4" "$("$BIN" "$FIX" count '{"age":{"$type":"number"}}')"
check 'count $size tags=0' "1" "$("$BIN" "$FIX" count '{"tags":{"$size":0}}')"

# --- logical operators ---
check "count \$and" "1" "$("$BIN" "$FIX" count '{"$and":[{"age":30},{"name":"alice"}]}')"
check "count \$or" "3" "$("$BIN" "$FIX" count '{"$or":[{"age":30},{"age":25}]}')"
check "count \$nor" "2" "$("$BIN" "$FIX" count '{"$nor":[{"age":30},{"age":25}]}')"
check "count \$not field" "2" "$("$BIN" "$FIX" count '{"active":{"$not":{"$eq":true}}}')"
# \$where: rust's exact message, exit 1 (engine Err -> execute Err -> fail 1)
wmsg=$("$BIN" "$FIX" count '{"$where":"x"}' 2>&1 >/dev/null); wexit=$?
check "where exit" "1" "$wexit"
check "where msg" "mo: \$where is not supported by mo" "$wmsg"
# unknown top-level op message
umsg=$("$BIN" "$FIX" count '{"name":{"$bogus":1}}' 2>&1 >/dev/null); uexit=$?
check "unknown-op exit" "1" "$uexit"
check "unknown-op msg" "mo: unknown query operator \$bogus" "$umsg"

# --- dotted paths + array index (get_path) ---
check "count addr.city=Paris" "1" "$("$BIN" "$FIX" count '{"addr.city":"Paris"}')"
check "count tags.0=a" "3" "$("$BIN" "$FIX" count '{"tags.0":"a"}')"

# --- sort (rank: num<str<bool<arr<obj<null; missing greater; stable) ---
s=$("$BIN" "$FIX" find '{}' --sort '{"age":1}' | grep -o '"name":"[a-z]*"' | head -1)
check "sort age asc first (null last)" '"name":"bob"' "$s"
s=$("$BIN" "$FIX" find '{}' --sort '{"age":-1}' | grep -o '"name":"[a-z]*"' | head -1)
check "sort age desc first (null first: rank inverted)" '"name":"eve"' "$s"
# stable: age=30 group keeps file order alice,dave
s=$("$BIN" "$FIX" find '{"age":30}' --sort '{"age":1}' | grep -o '"name":"[a-z]*"' | tr '\n' ',')
check "sort stable for ties" '"name":"alice","name":"dave",' "$s"
# string sort direction forms
s=$("$BIN" "$FIX" find '{}' --sort 'name' | grep -o '"name":"[a-z]*"' | head -1)
check "sort string form asc" '"name":"alice"' "$s"

# --- skip/limit windowing ---
check "count skip 1" "4" "$("$BIN" "$FIX" count '{}' --skip 1)"
check "count limit 2" "2" "$("$BIN" "$FIX" count '{}' --limit 2)"
check "count skip+limit" "2" "$("$BIN" "$FIX" count '{}' --skip 1 --limit 2)"
check "count skip past end" "0" "$("$BIN" "$FIX" count '{}' --skip 99)"
check "count limit -1 (ALL)" "5" "$("$BIN" "$FIX" count '{}' --limit -1)"
# find window: file order, skip 1 drops alice
f=$("$BIN" "$FIX" find '{}' --skip 1 | grep -o '"name":"[a-z]*"' | head -1)
check "find skip 1 first=bob" '"name":"bob"' "$f"
f=$("$BIN" "$FIX" find '{}' --limit 2 | grep -o '"name":"[a-z]*"' | tr '\n' ',')
check "find limit 2" '"name":"alice","name":"bob",' "$f"

# --- find-one ---
check "find-one no match" "null" "$("$BIN" "$FIX" find-one '{"age":999}')"
f=$("$BIN" "$FIX" find-one '{"age":30}' | grep -o '"name":"[a-z]*"')
check "find-one first match" '"name":"alice"' "$f"
f=$("$BIN" "$FIX" find-one '{"age":30}' --skip 1 | grep -o '"name":"[a-z]*"')
check "find-one honors skip" '"name":"dave"' "$f"
check "find-one --limit 0" "null" "$("$BIN" "$FIX" find-one '{}' --limit 0)"

# --- distinct ---
d=$("$BIN" "$FIX" distinct active)
check "distinct active" '[false,true]' "$d"
d=$("$BIN" "$FIX" distinct age)
check "distinct age (null included)" '[25,30,35,null]' "$d"
d=$("$BIN" "$FIX" distinct addr.city '{"age":{"$gt":20}}')
check "distinct with query" '["Berlin","Lyon","Nice","Paris"]' "$d"

# --- --distinct dedupe on find/count ---
check "no array-contains (values_equal)" "0" "$("$BIN" "$FIX" count '{"tags":"a"}')"
printf '{"name":"z","age":1}\n{"name":"z","age":1}\n{"name":"z","age":1}\n{"name":"y","age":2}\n' > /tmp/mz-dup.ndjson
check "count --distinct dedupes" "2" "$("$BIN" /tmp/mz-dup.ndjson count '{}' --distinct)"
rm -f /tmp/mz-dup.ndjson

# --- select ---
s=$("$BIN" "$FIX" find '{"age":30}' --select '{"name":1}' | head -c 60)
check "select include" '[{"name":"alice"},{"name":"dave"}]' "$s"
s=$("$BIN" "$FIX" find '{"name":"bob"}' --select 'name,age' | head -c 40)
check "select comma list" '[{"name":"bob","age":25}]' "$s"
s=$("$BIN" "$FIX" find '{"name":"bob"}' --select '{"tags":0,"addr":0,"score":0,"active":0,"age":0}' | head -c 30)
check "select exclude" '[{"name":"bob"}]' "$s"
s=$("$BIN" "$FIX" find '{"name":"bob"}' --select '{"name":1,"age":0}' 2>&1 >/dev/null); sexit=$?
check "select mix exit" "2" "$sexit"

# --- output formats ---
n=$("$BIN" "$FIX" find '{"age":30}' --out ndjson | wc -l | tr -d ' ')
check "out ndjson lines" "2" "$n"
p=$("$BIN" "$FIX" find '{"name":"bob"}' --pretty | head -3 | tr '\n' '|')
check "pretty shape" '[|  {|    "name": "bob",|' "$p"

# --- corrupt/torn policies (rust codec.rs oracle) ---
# count match-all = count_records: counts non-blank lines, never parses,
# never errors — the torn final line is counted, no warning is printed.
printf '{"name":"x","age":1}\n{"name":"y",' > /tmp/mz-torn.ndjson
t=$("$BIN" /tmp/mz-torn.ndjson count 2>/dev/null); terr=$("$BIN" /tmp/mz-torn.ndjson count 2>&1 >/dev/null)
check "torn tail count counts it" "2" "$t"
check "torn tail count silent" "" "$terr"
# scans drop the torn final record, silently (rust peeks: EOF = torn).
f=$("$BIN" /tmp/mz-torn.ndjson find '{}' 2>/dev/null); ferr=$("$BIN" /tmp/mz-torn.ndjson find '{}' 2>&1 >/dev/null)
check "torn tail find drops it" '[{"name":"x","age":1}]' "$f"
check "torn tail find silent" "" "$ferr"
# structurally broken mid-file line: rust reports `line {n}: {parse err}`.
printf '{"a":1}\n{"x"\n{"a":2}\n' > /tmp/mz-bad.ndjson
c=$("$BIN" /tmp/mz-bad.ndjson find '{}' 2>&1 >/dev/null); cexit=$?
check "mid corrupt exit" "1" "$cexit"
check "mid corrupt msg" "mo: line 2: invalid JSON at byte 4: expected ':' after object key" "$c"
# ...while count match-all still counts the garbage lines (no parse).
check "mid corrupt count" "3" "$("$BIN" /tmp/mz-bad.ndjson count)"
# bare-word lines are valid rust JSON (relaxed parser): counted and scanned.
printf '{"a":1}\nNOTJSON\n{"a":2}\n' > /tmp/mz-word.ndjson
check "bare word count" "3" "$("$BIN" /tmp/mz-word.ndjson count)"
rm -f /tmp/mz-torn.ndjson /tmp/mz-bad.ndjson /tmp/mz-word.ndjson

# --- $expr / $regex staged errors ---
e=$("$BIN" "$FIX" count '{"$expr":{"$eq":1}}' 2>&1 >/dev/null); eexit=$?
check "expr exit" "1" "$eexit"
check "expr cond" "4" "$("$BIN" "$FIX" count '{"$expr":{"$gt":["$age",25]}}')"
check "expr missing op" "1" "$("$BIN" "$FIX" count '{"$expr":{}}' 2>&1 >/dev/null | grep -c 'requires an operator')"
check "expr not object" "1" "$("$BIN" "$FIX" count '{"$expr":5}' 2>&1 >/dev/null | grep -c 'requires an object')"
r=$("$BIN" "$FIX" count '{"name":{"$regex":"a"}}' 2>&1 >/dev/null); rexit=$?
check "regex exit" "1" "$rexit"


# --- relaxed parse acceptance (rust json.rs oracle) ------------------
# The parser is byte-lenient like rust: bare-word lines parse as strings,
# \q keeps a literal q, lone surrogates degrade to U+FFFD, [1,] parses,
# garbage lines never fail a count (rust counts without parsing).
PDIR=$(mktemp -d)
trap 'rm -rf "$PDIR"' EXIT
mkdir -p "$PDIR"
i=0
while IFS= read -r bad; do
  i=$((i+1))
  f="$PDIR/p$i.ndjson"
  printf '%s\n{"ok":1}\n' "$bad" > "$f"
  "$BIN" "$f" count '{}' >/dev/null 2>&1; a=$?
  check "relaxed[$i] count accepts" "0" "$a"
done <<'CASES'
{"a":1} x
{"a":"\q"}
{"a":1
0123
{"a":"\ud800"}
tru
1e
{"a":"xy"}
nul
1.2.3
{"a":}
[1,]
CASES
# scans accept the lenient cases too (rust parses, never errors on \q)
f="$PDIR/p2.ndjson"   # {"a":"\q"} — unknown escape keeps a literal q
check "relaxed escape scan" '[{"a":"q"},{"ok":1}]' "$("$BIN" "$f" find '{}')"
# no depth cap anywhere in rust: 130 nested arrays parse in both paths
python3 -c "print('['*130 + ']'*130)" > "$PDIR/deep.ndjson"
printf '{"ok":1}\n' >> "$PDIR/deep.ndjson"
"$BIN" "$PDIR/deep.ndjson" count '{}' >/dev/null 2>&1; check "deep count accepts" "0" "$?"
"$BIN" "$PDIR/deep.ndjson" find '{}' >/dev/null 2>&1; check "deep find accepts" "0" "$?"


# --- M2 formats: csv/tsv/txt/json ------------------------------------
F2=$(mktemp -d)
trap 'rm -rf "$F2"' EXIT
printf 'name,age,city\nalice,30,Paris\n"bob, jr",25,Lyon\ncarol,35,Nice\n' > "$F2/t.csv"
printf 'name\nalice\nbob\n' > "$F2/t.tsv"
printf 'alpha beta 3.5\ngamma true\n' > "$F2/t.txt"
printf '[{"a":1},{"a":2},5]\n' > "$F2/t.json"
printf 'a,b\n1,2\n3,4\n' > "$F2/nh.csv"
printf 'x=1\ny=2\n' > "$F2/d.txt"

check "csv find all" "3" "$("$BIN" "$F2/t.csv" find '{}' | python3 -c 'import json,sys; print(len(json.load(sys.stdin)))')"
check "csv quoted cell" 'bob, jr' "$("$BIN" "$F2/t.csv" find-one '{"name":"bob, jr"}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["name"])')"
check "csv count age>26" "2" "$("$BIN" "$F2/t.csv" count '{"age":{"$gt":26}}')"
check "csv coerced int" "1" "$("$BIN" "$F2/t.csv" count '{"age":30}')"
check "csv sort desc" "carol" "$("$BIN" "$F2/t.csv" find '{}' --sort '{"age":-1}' | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["name"])')"
check "csv distinct" '["Lyon","Nice","Paris"]' "$("$BIN" "$F2/t.csv" distinct city)"
check "csv raw str match" "1" "$("$BIN" "$F2/t.csv" count '{"age":"30"}' --raw)"
check "csv no-header keys" '$1' "$("$BIN" "$F2/nh.csv" find '{}' --no-header | python3 -c 'import json,sys; print(list(json.load(sys.stdin)[0])[0])')"
check "tsv find" "2" "$("$BIN" "$F2/t.tsv" find '{}' | python3 -c 'import json,sys; print(len(json.load(sys.stdin)))')"
check "tsv count" "1" "$("$BIN" "$F2/t.tsv" count '{"name":"alice"}')"
check "txt positional" "1" "$("$BIN" "$F2/t.txt" count '{"$3":3.5}')"
check "txt \$0 raw line" "alpha beta 3.5" "$("$BIN" "$F2/t.txt" find-one '{"$1":"alpha"}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["$0"])')"
check "txt -d split" "1" "$("$BIN" "$F2/d.txt" count '{"$2":1}' -d '=')"
check "json array find" "3" "$("$BIN" "$F2/t.json" find '{}' | python3 -c 'import json,sys; print(len(json.load(sys.stdin)))')"
check "json scalar wrap" '{"$0":5}' "$("$BIN" "$F2/t.json" find-one '{"$0":5}')"
check "ndjson scalar wrap" '{"$0":5}' "$(printf '5\n{"a":1}\n' | "$BIN" - find-one '{"$0":5}')"
check "out csv header" "name,age,city" "$("$BIN" "$F2/t.csv" find '{}' --out csv | head -1)"
if [ ! -f "$F2/out.csv" ]; then "$BIN" "$F2/t.csv" find '{}' --write "$F2/out.csv" >/dev/null; fi
check "write csv lands" "4" "$(wc -l < "$F2/out.csv" | tr -d ' ')"
check "write no ext exit" "2" "$("$BIN" "$F2/t.csv" find '{}' --write "$F2/noext" 2>/dev/null; echo $?)"


# --- M2 writes: db target, insert/update/delete, collections/drop ------
F3=$(mktemp -d)
# git-bash rewrites POSIX-looking args for native Windows binaries; mo then
# prints the converted path in messages, so expectations must match it.
F3e="$F3"
if command -v cygpath >/dev/null 2>&1; then F3e="$(cygpath -m "$F3")"; fi
trap 'rm -rf "$F2" "$F3"' EXIT

check "db insert envelope" "insertedCount" "$("$BIN" --db "$F3" users insert '{"name":"alice","age":30}' | python3 -c 'import json,sys; print("insertedCount" in json.load(sys.stdin))' | sed 's/True/insertedCount/')"
check "db insert id len" "24" "$("$BIN" --db "$F3" users insert '{"name":"bob","age":25}' | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["insertedIds"][0]))')"
check "db count" "2" "$("$BIN" --db "$F3" users count '{}')"
check "db sort" "alice" "$("$BIN" --db "$F3" users find '{}' --sort '{"age":-1}' | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["name"])')"
check "db update set+inc" '{"matchedCount":1,"modifiedCount":1,"upsertedCount":0}' "$("$BIN" --db "$F3" users update '{"name":"alice"}' '{"$set":{"age":31},"$inc":{"n":1}}')"
check "db update persisted" "31" "$("$BIN" --db "$F3" users find-one '{"name":"alice"}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["age"])')"
check "db update-one single" '{"matchedCount":1,"modifiedCount":1,"upsertedCount":0}' "$("$BIN" --db "$F3" users update-one '{}' '{"$set":{"tag":"x"}}')"
check "db upsert miss" '{"matchedCount":0,"modifiedCount":0,"upsertedCount":1}' "$("$BIN" --db "$F3" users update '{"name":"zed"}' '{"$set":{"age":99}}' --upsert)"
check "db upsert doc" "zed" "$("$BIN" --db "$F3" users find-one '{"name":"zed"}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["name"])')"
check "delete guard exit" "1" "$("$BIN" --db "$F3" users delete '{}' 2>/dev/null; echo $?)"
check "delete guarded msg" "refusing to delete with an empty query — pass --allow-delete-all to confirm" "$("$BIN" --db "$F3" users delete '{}' 2>&1 >/dev/null | sed 's/^mo: //')"
check "delete-one" '{"deletedCount":1}' "$("$BIN" --db "$F3" users delete-one '{"name":"zed"}')"
check "dry-run no persist" "2" "$("$BIN" --db "$F3" users insert '{"name":"ghost","age":1}' --dry-run >/dev/null; "$BIN" --db "$F3" users count '{}')"
check "dry-run flag in envelope" "dryRun" "$("$BIN" --db "$F3" users insert '{"name":"g2"}' --dry-run | grep -o dryRun)"
check "returning documents" "1" "$("$BIN" --db "$F3" users insert '{"name":"ann"}' --returning | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["documents"]))')"
check "collections lists" '["users"]' "$("$BIN" --db "$F3" collections)"
check "collections missing dir" "database directory '$F3e/nope' does not exist" "$("$BIN" --db "$F3/nope" collections 2>&1 >/dev/null | sed 's/^mo: //')"
check "drop removes" '{"dropped":true}' "$("$BIN" --db "$F3" drop users)"
check "drop not found" "collection 'users' not found in '$F3e'" "$("$BIN" --db "$F3" drop users 2>&1 >/dev/null | sed 's/^mo: //')"
check "file-target collections guard" "2" "$("$BIN" "$F2/t.csv" collections 2>/dev/null; echo $?)"
# csv collection: no auto _id without header, append, coerced update
mkdir -p "$F3/csvdb"
printf 'name,age\nalice,30\n' > "$F3/csvdb/p.csv"
check "csv insert no auto id" "3" "$("$BIN" --db "$F3/csvdb" p insert '{"name":"bob","age":25}' >/dev/null; wc -l < "$F3/csvdb/p.csv" | tr -d ' ')"
check "csv no _id column" "name,age" "$(head -1 "$F3/csvdb/p.csv")"
check "csv coerced update" '{"matchedCount":1,"modifiedCount":1,"upsertedCount":0}' "$("$BIN" --db "$F3/csvdb" p update '{"age":30}' '{"$set":{"age":31}}')"
check "csv appended row" "bob" "$("$BIN" --db "$F3/csvdb" p find-one '{"name":"bob"}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["name"])')"
# txt $0 sync
mkdir -p "$F3/txtdb"
printf 'alpha 3\ngamma 4\n' > "$F3/txtdb/t.txt"
check "txt update syncs \$0" "alpha 30" "$("$BIN" --db "$F3/txtdb" t update '{"$1":"alpha"}' '{"$set":{"$2":30}}' >/dev/null; head -1 "$F3/txtdb/t.txt")"
check "txt update find" "30" "$("$BIN" --db "$F3/txtdb" t find-one '{"$1":"alpha"}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["$2"])')"
# stdin read + write guard
check "stdin read" "1" "$(printf '{"a":1}\n' | "$BIN" - count '{}')"
check "stdin write guard" "cannot write to stdin" "$(printf '{"a":1}\n' | "$BIN" - insert '{"b":2}' 2>&1 >/dev/null | sed 's/^mo: //')"
# insert guards
check "insert needs doc" "2" "$("$BIN" "$F2/t.csv" insert 2>/dev/null; echo $?)"
check "insert non-object" "insert documents must be JSON objects" "$("$BIN" "$F2/t.csv" insert '[1,2]' 2>&1 >/dev/null | sed 's/^mo: //')"
check "update needs two args" "2" "$("$BIN" "$F2/t.csv" update '{}' 2>/dev/null; echo $?)"
check "extra arg exit" "2" "$("$BIN" "$F2/t.csv" count '{}' extra 2>/dev/null; echo $?)"
check "missing target exit" "2" "$("$BIN" insert '{"a":1}' 2>/dev/null; echo $?)"
check "missing command exit" "2" "$("$BIN" "$F2/t.csv" 2>/dev/null; echo $?)"
check "db grammar collection+cmd" "2" "$("$BIN" --db "$F3" users count '{' 2>/dev/null; echo $?)"


# --- M3: aggregate + schema --------------------------------------------
F4=$(mktemp -d)
F4e="$F4"
if command -v cygpath >/dev/null 2>&1; then F4e="$(cygpath -m "$F4")"; fi
trap 'rm -rf "$F2" "$F3" "$F4"' EXIT
printf '{"name":"alice","city":"Pune","salary":100,"year":2024,"role":"eng","tags":["a","b"]}\n{"name":"bob","city":"Pune","salary":200,"year":2024,"role":"pm","tags":["b"]}\n{"name":"carol","city":"Delhi","salary":150,"year":2023,"role":"eng","tags":[]}\n' > "$F4/emp.ndjson"
printf '{"id":1,"city":"Pune"}\n{"id":2,"city":"Delhi"}\n' > "$F4/loc.ndjson"

check "agg group sum" '[{"_id":"Pune","total":300,"count":2},{"_id":"Delhi","total":150,"count":1}]' "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$group":{"_id":"$city","total":{"$sum":"$salary"},"count":{"$sum":1}}}]')"
check "agg match+group+sort+limit" '[{"_id":"pm","total":200,"avg":200,"count":1}]' "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$match":{"year":2024}},{"$group":{"_id":"$role","total":{"$sum":"$salary"},"avg":{"$avg":"$salary"},"count":{"$sum":1}}},{"$sort":{"total":-1}},{"$limit":1}]')"
check "agg unwind+count" '[{"total":3}]' "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$unwind":"$tags"},{"$count":"total"}]')"
check "agg sort skip limit" "carol" "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$sort":{"salary":"desc"}},{"$skip":1},{"$limit":1}]' | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["name"])')"
check "agg project computed" "200" "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$project":{"_id":0,"name":1,"double":{"$multiply":["$salary",2]}}}]' | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["double"])')"
check "agg addFields" "50" "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$addFields":{"bonus":50}}]' | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["bonus"])')"
check "agg unset" "0" "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$unset":"tags"}]' | python3 -c 'import json,sys; print(1 if "tags" in json.load(sys.stdin)[0] else 0)')"
check "agg count stage" '[{"n":3}]' "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$count":"n"}]')"
check "agg cond expr" "[{'_id': 'other', 'n': 1}]" "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$group":{"_id":{"$cond":[{"$eq":["$year",2024]},"y","other"]},"n":{"$sum":1}}}]' | python3 -c 'import json,sys; d=json.load(sys.stdin); print([{"_id":d[1]["_id"],"n":d[1]["n"]}])')"
check "agg concat" "ALICE" "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$project":{"n":{"$toUpper":"$name"}}}]' | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["n"])')"
check "agg ifNull" "x" "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$project":{"v":{"$ifNull":["$missing","x"]}}}]' | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["v"])')"
check "agg size" "2" "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$project":{"s":{"$size":"$tags"}}}]' | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["s"])')"
check "agg select flag" "alice" "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$limit":1}]' --select name | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["name"])')"
check "agg empty pipeline stage" "1" "$("$BIN" "$F4/emp.ndjson" aggregate '[{}]' 2>/dev/null; echo $?)"
check "agg unsupported stage" "1" "$("$BIN" "$F4/emp.ndjson" aggregate '[{"$facet":{}}]' 2>/dev/null; echo $?)"
check "agg pipeline not array" "1" "$("$BIN" "$F4/emp.ndjson" aggregate '{}' 2>&1 >/dev/null | grep -c 'pipeline must be a JSON array')"
check "agg needs arg" "2" "$("$BIN" "$F4/emp.ndjson" aggregate 2>/dev/null; echo $?)"
# lookup needs db
check "agg lookup" "1" "$("$BIN" --db "$F4" emp aggregate '[{"$lookup":{"from":"loc","localField":"city","foreignField":"city","as":"geo"}}]' --select 'name,geo' | python3 -c 'import json,sys; print(len(json.load(sys.stdin)[0]["geo"]))')"
check "agg lookup missing" "1" "$("$BIN" --db "$F4" emp aggregate '[{"$lookup":{"from":"nope","localField":"city","foreignField":"city","as":"g"}}]' 2>&1 >/dev/null | grep -c "collection 'nope' not found")"

# schema
check "schema rows" "3 rows" "$("$BIN" "$F4/emp.ndjson" schema | head -1)"
check "schema table field" "1" "$("$BIN" "$F4/emp.ndjson" schema | grep -c salary)"
check "schema json rows" "3" "$("$BIN" "$F4/emp.ndjson" schema --out json | python3 -c 'import json,sys; print(json.load(sys.stdin)["rows"])')"
check "schema json distinct sorted" "['alice', 'bob', 'carol']" "$("$BIN" "$F4/emp.ndjson" schema --out json | python3 -c 'import json,sys; print(json.load(sys.stdin)["fields"][0]["distinct"])')"
check "schema min max" "[100, 200]" "$("$BIN" "$F4/emp.ndjson" schema --out json | python3 -c 'import json,sys; f=[x for x in json.load(sys.stdin)["fields"] if x["field"]=="salary"][0]; print([f["min"],f["max"]])')"
check "schema sample cap" "1 row (sampled)" "$("$BIN" "$F4/emp.ndjson" schema --sample 1 | head -1)"
check "schema sample 0 exit" "1" "$("$BIN" "$F4/emp.ndjson" schema --sample 0 2>/dev/null; echo $?)"
check "schema missing exit" "1" "$("$BIN" "$F4/nope.ndjson" schema 2>/dev/null; echo $?)"
check "schema stdin exit" "1" "$(printf '{}' | "$BIN" - schema 2>/dev/null; echo $?)"
check "schema no such msg" "no such file: '$F4e/nope.ndjson'" "$(printf '{}' | "$BIN" "$F4/nope.ndjson" schema 2>&1 >/dev/null | sed 's/^mo: //')"
# dry-run tags object payloads (rust cli behavior)
check "find-one dry-run tag" "true" "$("$BIN" "$F4/emp.ndjson" find-one '{}' --dry-run | python3 -c 'import json,sys; print(str(json.load(sys.stdin).get("dryRun")).lower())')"


# --- M4: serve (HTTP/REST) --------------------------------------------
if command -v curl >/dev/null 2>&1; then
    SD=$(mktemp -d)
    trap 'rm -rf "$F2" "$F3" "$F4" "$SD"' EXIT
    printf '{"_id":"u1","name":"ann","age":30}\n{"_id":"u2","name":"bob","age":15}\n' > "$SD/users.ndjson"
    mkdir -p "$SD/www"
    echo '<html>static-ok</html>' > "$SD/www/index.html"
    PORT=$((8810 + $$ % 100))
    ABIN="$(pwd)/$BIN"
    (cd "$SD" && exec "$ABIN" serve --addr "127.0.0.1:$PORT") > "$SD/srv.log" 2>&1 &
    SRVPID=$!
    sleep 0.5
    check "serve health" '{"ok":true,"service":"mo"}' "$(curl -gs --max-time 2 "http://127.0.0.1:$PORT/health")"
    check "serve query" '2' "$(curl -gs --max-time 2 -X POST "http://127.0.0.1:$PORT/query" -d '{"op":"count","file":"users.ndjson","query":{}}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["data"])')"
    check "serve query bad op" 'false' "$(curl -gs --max-time 2 -X POST "http://127.0.0.1:$PORT/query" -d '{"id":7,"op":"find"}' | python3 -c 'import json,sys; print(str(json.load(sys.stdin)["ok"]).lower())')"
    check "serve rest find" '2' "$(curl -gs --max-time 2 "http://127.0.0.1:$PORT/api/v1/users" | python3 -c 'import json,sys; print(len(json.load(sys.stdin)))')"
    check "serve rest filter" '1' "$(curl -gs --max-time 2 "http://127.0.0.1:$PORT/api/v1/users?age[\$gte]=18" | python3 -c 'import json,sys; print(len(json.load(sys.stdin)))')"
    check "serve rest sort" 'ann' "$(curl -gs --max-time 2 "http://127.0.0.1:$PORT/api/v1/users?\$sort[age]=-1" | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["name"])')"
    check "serve rest select" "[{'name': 'ann'}, {'name': 'bob'}]" "$(curl -gs --max-time 2 "http://127.0.0.1:$PORT/api/v1/users?\$select[]=name" | python3 -c 'import json,sys; print(json.load(sys.stdin))')"
    check "serve rest get" 'ann' "$(curl -gs --max-time 2 "http://127.0.0.1:$PORT/api/v1/users/u1" | python3 -c 'import json,sys; print(json.load(sys.stdin)["name"])')"
    check "serve rest create" '201' "$(curl -gs --max-time 2 -o /dev/null -w '%{http_code}' -X POST "http://127.0.0.1:$PORT/api/v1/users" -d '{"name":"cyd","age":40}')"
    check "serve rest patch" '16' "$(curl -gs --max-time 2 -X PATCH "http://127.0.0.1:$PORT/api/v1/users/u2" -d '{"age":16}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["age"])')"
    check "serve rest delete" '200' "$(curl -gs --max-time 2 -o /dev/null -w '%{http_code}' -X DELETE "http://127.0.0.1:$PORT/api/v1/users/u2")"
    check "serve rest 404" '404' "$(curl -gs --max-time 2 -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/api/v1/users/nope")"
    check "serve rest 405" '405' "$(curl -gs --max-time 2 -o /dev/null -w '%{http_code}' -X PUT "http://127.0.0.1:$PORT/api/v1/users")"
    check "serve options" '204' "$(curl -gs --max-time 2 -o /dev/null -w '%{http_code}' -X OPTIONS "http://127.0.0.1:$PORT/query")"
    check "serve dashboard" '200' "$(curl -gs --max-time 2 -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/dashboard")"
    check "serve root dashboard" '200' "$(curl -gs --max-time 2 -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/")"
    check "serve traversal" '404' "$(curl -gs --max-time 2 --path-as-is -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/../users.ndjson")"
    check "serve limit param" '1' "$(curl -gs --max-time 2 "http://127.0.0.1:$PORT/api/v1/users?\$limit=1" | python3 -c 'import json,sys; print(len(json.load(sys.stdin)))')"
    kill "$SRVPID" 2>/dev/null || true
    # static dir + jail
    PORT2=$((PORT + 1))
    (cd "$SD" && exec "$ABIN" serve --addr "127.0.0.1:$PORT2" --static "$SD/www") > "$SD/srv2.log" 2>&1 &
    SRV2=$!
    sleep 0.5
    check "serve static index" '<html>static-ok</html>' "$(curl -gs --max-time 2 "http://127.0.0.1:$PORT2/")"
    check "serve static 404" '404' "$(curl -gs --max-time 2 --path-as-is -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT2/../users.ndjson")"
    kill "$SRV2" 2>/dev/null || true
    # addr errors (exit 1, rust wording)
    check "serve bad host" "1" "$("$BIN" serve --addr localhost:80 2>/dev/null; echo $?)"
    check "serve bad host msg" "mo-serve: --addr 'localhost' is not an IPv4 literal like 127.0.0.1" "$("$BIN" serve --addr localhost:80 2>&1 | head -1)"
    check "serve zero port" "1" "$("$BIN" serve --addr 127.0.0.1:0 2>/dev/null; echo $?)"
    # Feathers pagination mode
    PORT3=$((PORT + 2))
    (cd "$SD" && exec "$ABIN" serve --addr "127.0.0.1:$PORT3" --paginate 1 --paginate-max 2) > "$SD/srv3.log" 2>&1 &
    SRV3=$!
    sleep 0.5
    check "serve paginate page" '[2, 1, 0]' "$(curl -gs --max-time 2 "http://127.0.0.1:$PORT3/api/v1/users" | python3 -c 'import json,sys; d=json.load(sys.stdin); print([d["total"],d["limit"],d["skip"]])')"
    check "serve paginate max cap" '2' "$(curl -gs --max-time 2 "http://127.0.0.1:$PORT3/api/v1/users?\$limit=99" | python3 -c 'import json,sys; print(json.load(sys.stdin)["limit"])')"
    kill "$SRV3" 2>/dev/null || true
    check "serve paginate-max needs paginate" "2" "$("$BIN" serve --paginate-max 5 >/dev/null 2>&1; echo $?)"
    check "serve paginate err msg" "mo: --paginate-max requires --paginate <n>" "$("$BIN" serve --paginate-max 5 2>&1 | head -1)"
else
    echo "note: curl not found — serve checks skipped"
fi

# --- TOON + YAML (extension formats; BATTLE.md checkpoint #8) ---
TD="$(mktemp -d)"
printf '[2]{name,age}:\n  Ada, 36\n  Bob, 41\n' > "$TD/p.toon"
check "toon tabular count" "2" "$("$BIN" "$TD/p.toon" count '{}')"
check "toon tabular find" '[{"name":"Ada","age":36},{"name":"Bob","age":41}]' "$("$BIN" "$TD/p.toon" find '{}')"
printf 'k[2]: x, y\n' > "$TD/i.toon"
check "toon inline list" '[{"k":["x","y"]}]' "$("$BIN" "$TD/i.toon" find '{}')"
printf 'm[2:]{v}:\n  a: 1\n  b: 2\n' > "$TD/m.toon"
check "toon keyed table" '[{"m":{"a":{"v":1},"b":{"v":2}}}]' "$("$BIN" "$TD/m.toon" find '{}')"
printf '[1]:\n  - a: 1\n    b[2]: x, y\n' > "$TD/n.toon"
check "toon nested in list" '[{"a":1,"b":["x","y"]}]' "$("$BIN" "$TD/n.toon" find '{}')"
printf '# comment\na: 1 # trailing kept\n' > "$TD/c.toon"
check "toon comments" '[{"a":"1 # trailing kept"}]' "$("$BIN" "$TD/c.toon" find '{}')"
printf 'people[2]{name}:\n  Ada\n' > "$TD/bad.toon"
check "toon corrupt exit" "1" "$("$BIN" "$TD/bad.toon" find '{}' >/dev/null 2>&1; echo $?)"
check "toon corrupt msg" "mo: line 1: row count does not match declared length" "$("$BIN" "$TD/bad.toon" find '{}' 2>&1)"
printf 'name: Ada\nage: 36\ntags:\n  - a\n  - b\nnest:\n  x: [1, 2]\n' > "$TD/y.yaml"
check "yaml read" '[{"name":"Ada","age":36,"tags":["a","b"],"nest":{"x":[1,2]}}]' "$("$BIN" "$TD/y.yaml" find '{}')"
check "yaml count" "1" "$("$BIN" "$TD/y.yaml" count '{}')"
printf 'a: {b: 1, c: two}\nd: "q # not comment"\n' > "$TD/f.yaml"
check "yaml flow+quoted" '[{"a":{"b":1,"c":"two"},"d":"q # not comment"}]' "$("$BIN" "$TD/f.yaml" find '{}')"
J="$("$BIN" "$FIX" find '{}')"
"$BIN" "$FIX" find '{}' --out toon > "$TD/r.toon" 2>/dev/null
check "toon roundtrip" "$J" "$("$BIN" "$TD/r.toon" find '{}')"
"$BIN" "$FIX" find '{}' --out yaml > "$TD/r.yaml" 2>/dev/null
check "yaml roundtrip" "$J" "$("$BIN" "$TD/r.yaml" find '{}')"
: > "$TD/e.toon"
check "toon empty file" "[]" "$("$BIN" "$TD/e.toon" find '{}')"
: > "$TD/e.yaml"
check "yaml empty file" "[]" "$("$BIN" "$TD/e.yaml" find '{}')"
check "write ext toon" "0" "$("$BIN" "$FIX" count '{}' --write "$TD/w.toon" >/dev/null 2>&1; echo $?)"
check "write ext yaml" "0" "$("$BIN" "$FIX" count '{}' --write "$TD/w.yaml" >/dev/null 2>&1; echo $?)"
check "out bad-format msg" "mo: --out supports json|ndjson|csv|tsv|txt" "$("$BIN" "$FIX" find --out bogon 2>&1 | head -1)"
rm -rf "$TD"

echo
echo "smoke: $pass passed, $fail failed"
[ "$fail" -eq 0 ]
