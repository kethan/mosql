#!/usr/bin/env bash
# Differential conformance oracle: every case runs the SAME argv against both
# binaries on a freshly prepared fixture and compares stdout + exit code
# byte-for-byte (stderr after normalising the binary-name prefix, and hex
# ids which are per-process by design).
#
#   R=/path/mosql-file Z=/path/to/mo ./conformance.sh
#
# Exit 0 only when every case matches. Used by the CI battle workflow and
# runnable anywhere both binaries exist.
set -u

R=${R:?set R= path to the rust mosql-file binary}
Z=${Z:?set Z= path to the mo binary}
# run_one cds into per-case dirs — relative binary paths must resolve
# against the invocation directory, not the temp dir.
case "$R" in /*) ;; *) R="$PWD/$R" ;; esac
case "$Z" in /*) ;; *) Z="$PWD/$Z" ;; esac
[ -x "$R" ] || { echo "R not executable: $R"; exit 2; }
[ -x "$Z" ] || { echo "Z not executable: $Z"; exit 2; }

pass=0
fail=0
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# ---------------------------------------------------------------- fixtures
prep() { # $1 = dir
    rm -rf "$1"
    mkdir -p "$1"
    cat > "$1/people.ndjson" <<'NDJSON'
{"name":"alice","age":30,"city":"Pune","tags":["a","b"]}
{"name":"bob","age":25,"city":"Delhi","tags":["b"]}
{"name":"carol","age":35,"city":"Pune","tags":[]}
{"name":"dave","age":30,"city":"Chennai","tags":["a"]}
{"name":"eve","city":"Pune"}
NDJSON
    cat > "$1/sales.csv" <<'CSV'
region,amount,quarter
north,100,Q1
south,200,Q2
north,150,Q2
south,50,Q3
CSV
    cat > "$1/log.txt" <<'TXT'
$1 $2
1 first entry
2 second entry
3 third entry
TXT
    printf '{"id":1,"city":"Pune"}\n{"id":2,"city":"Delhi"}\n{"id":3,"city":"Chennai"}\n' > "$1/cities.ndjson"
}

# ---------------------------------------------------------------- runner
norm() { # stdin → normalised stderr
    sed -e 's/^mosql-file: /PREFIX: /' -e 's/^mo: /PREFIX: /' \
        -e 's/^mosql-serve: /PREFIX-serve: /' -e 's/^mo-serve: /PREFIX-serve: /' \
        -e 's/^mosql-zig: /PREFIX: /' \
        -e 's/mosql-file/BRAND/g' -e 's/\bmo\b/BRAND/g'
}

run_one() { # $1=bin $2=dir $3=out_file — argv follows; sets rc
    local bin="$1" dir="$2" out="$3"
    shift 3
    (cd "$dir" && "$bin" "$@" >"$out.raw" 2>"$out.err")
    rc=$?
    # stdout: mask per-process ids (24 hex) — insert ids are time|pid|counter
    sed -e 's/\b[0-9a-f]\{24\}\b/ID/g' \
        -e 's/mosql-file/BRAND/g' -e 's/mosql-serve/BRAND-serve/g' \
        -e 's/\bmo\b/BRAND/g' -e 's/0\.9\.[0-9][0-9]*/VER/g' \
        "$out.raw" > "$out"
}

check() { # $1 = label, rest = argv
    local label="$1"
    shift
    local d_r="$work/r" d_z="$work/z"
    local o_r="$work/out.r" o_z="$work/out.z"
    prep "$d_r"
    prep "$d_z"
    local rc_r rc_z
    run_one "$R" "$d_r" "$o_r" "$@"
    rc_r=$rc
    run_one "$Z" "$d_z" "$o_z" "$@"
    rc_z=$rc
    local ok=1 why=""
    if ! cmp -s "$o_r" "$o_z"; then
        ok=0
        why="stdout: rust=[$(tr '\n' '|' < "$o_r")] zig=[$(tr '\n' '|' < "$o_z")]"
    fi
    if [ "$rc_r" != "$rc_z" ]; then
        ok=0
        why="$why exit: rust=$rc_r zig=$rc_z"
    fi
    # stderr: compare message text after prefix normalisation, ignoring the
    # torn-record warning (line numbers identical, prefix handled by norm)
    norm <"$o_r.err" >"$o_r.nerr"
    norm <"$o_z.err" >"$o_z.nerr"
    if ! cmp -s "$o_r.nerr" "$o_z.nerr"; then
        ok=0
        why="$why stderr: rust=[$(tr '\n' '|' < "$o_r.nerr")] zig=[$(tr '\n' '|' < "$o_z.nerr")]"
    fi
    if [ "$ok" = 1 ]; then
        pass=$((pass + 1))
    else
        fail=$((fail + 1))
        echo "FAIL: $label"
        echo "  argv: $*"
        echo "  $why"
    fi
}

# ---------------------------------------------------------------- reads
check "find all"        people.ndjson find '{}'
check "find filter"     people.ndjson find '{"city":"Pune"}'
check "find gt"         people.ndjson find '{"age":{"$gt":25}}'
check "find or"         people.ndjson find '{"$or":[{"city":"Delhi"},{"name":"dave"}]}'
check "find expr"       people.ndjson find '{"$expr":{"$gt":["$age",28]}}'
check "find select"     people.ndjson find '{}' name,age
check "find skip limit" people.ndjson find '{}' '{"name":1}' '{"age":-1}' --skip 1 --limit 2
check "find pretty"     people.ndjson find '{}' --pretty
check "find-one"        people.ndjson find-one '{"name":"alice"}'
check "find-one miss"   people.ndjson find-one '{"name":"nobody"}'
check "count all"       people.ndjson count '{}'
check "count cond"      people.ndjson count '{"city":"Pune"}'
check "count missing"   people.ndjson count '{"age":{"$exists":true}}'
check "distinct"        people.ndjson distinct city
check "distinct query"  people.ndjson distinct name '{"city":"Pune"}'
check "bad query"       people.ndjson find '{oops}'
check "bad flag"        people.ndjson find '{}' --nope
check "missing cmd"     people.ndjson
check "bad field expr"  people.ndjson find '{"$expr":{}}'
check "where"           people.ndjson find '{}' --where
check "out json"        people.ndjson find '{}' --out json --pretty
check "out ndjson"      people.ndjson find '{}' --out ndjson
check "out csv"         people.ndjson find '{}' --out csv
check "out tsv"         people.ndjson find '{}' --out tsv
check "out txt"         people.ndjson find '{}' --out txt
check "csv read"        sales.csv find '{"region":"north"}'
check "csv distinct"    sales.csv distinct quarter
check "csv count"       sales.csv count '{}'
check "txt read"        log.txt find '{}'
check "txt out csv"     log.txt find '{}' --out csv
check "missing file"    nope.ndjson find '{}'
check "bad format"      nope find '{}'
check "version"         --version
check "help"            --help

# ---------------------------------------------------------------- aggregate
check "agg group sum"   people.ndjson aggregate '[{"$group":{"_id":"$city","n":{"$sum":1},"avg_age":{"$avg":"$age"}}}]'
check "agg match sort"  people.ndjson aggregate '[{"$match":{"city":"Pune"}},{"$sort":{"age":-1}},{"$project":{"_id":0,"name":1}}]'
check "agg unwind"      people.ndjson aggregate '[{"$unwind":"$tags"},{"$count":"t"}]'
check "agg skip limit"  people.ndjson aggregate '[{"$sort":{"name":1}},{"$skip":1},{"$limit":2}]'
check "agg project"     people.ndjson aggregate '[{"$project":{"_id":0,"name":1,"next":{"$add":["$age",1]}}}]'
check "agg addfields"   people.ndjson aggregate '[{"$addFields":{"band":{"$toLower":"$city"}}}]'
check "agg count stage" people.ndjson aggregate '[{"$count":"total"}]'
check "agg min max"     people.ndjson aggregate '[{"$group":{"_id":null,"lo":{"$min":"$age"},"hi":{"$max":"$age"}}}]'
check "agg pipeline not arr" people.ndjson aggregate '{}'
check "agg stage not obj"    people.ndjson aggregate '[1]'
check "agg unknown stage"    people.ndjson aggregate '[{"$facet":{}}]'
check "agg unknown acc"      people.ndjson aggregate '[{"$group":{"_id":null,"x":{"$median":1}}}]'
check "agg needs arg"        people.ndjson aggregate
check "agg select flag"      people.ndjson aggregate '[{"$limit":1}]' --select name
check "agg empty stage"      people.ndjson aggregate '[{}]'

# ---------------------------------------------------------------- schema
check "schema table"    people.ndjson schema
check "schema json"     people.ndjson schema --out json
check "schema ndjson"   people.ndjson schema --out ndjson
check "schema csv"      sales.csv schema
check "schema sample"   people.ndjson schema --sample 2
check "schema sample 0" people.ndjson schema --sample 0
check "schema missing"  nope.ndjson schema
check "schema stdin"    - schema

# ---------------------------------------------------------------- writes (db)
check "collections empty"  --db cities.ndjson collections
check "collections db"     --db . collections
check "insert one"         people.ndjson insert '{"name":"zed","age":9}' --dry-run
check "insert array"       people.ndjson insert '[{"name":"a1"},{"name":"a2"}]' --dry-run
insert_out=$("$Z" people.ndjson insert '{"name":"count-only"}' 2>/dev/null)
check "insert real"        people.ndjson insert '{"name":"x1"}'
check "insert bad doc"     people.ndjson insert '"str"'
check "insert needs doc"   people.ndjson insert
check "update dry"         people.ndjson update '{"name":"alice"}' '{"$set":{"age":31}}' --dry-run
check "update real"        people.ndjson update '{"name":"alice"}' '{"$set":{"age":31}}'
check "update replace"     people.ndjson update '{"name":"bob"}' '{"name":"bobby","age":26}' --dry-run
check "update needs args"  people.ndjson update '{"name":"x"}'
check "update unknown op"  people.ndjson update '{"name":"x"}' '{"$frob":{}}'
check "delete guard"       people.ndjson delete '{}'
check "delete allow"       people.ndjson delete '{}' --allow-delete-all
check "delete dry"         people.ndjson delete '{"name":"eve"}' --dry-run
check "delete returning"   people.ndjson delete '{"name":"eve"}' --returning
check "drop missing"       --db . drop nosuch
check "drop unnamed"       --db . drop
check "bad out txt write"  people.ndjson find '{}' --write out.txt

# ---------------------------------------------------------------- summary
echo "conformance: $pass passed, $fail failed"
[ "$fail" -eq 0 ]
