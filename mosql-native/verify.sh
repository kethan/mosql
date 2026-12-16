#!/usr/bin/env bash
# The gate for the native stack: the common core and the three variants.
#
#   ./verify.sh            every stage
#   ./verify.sh fmt        one stage
#
# Stages: fmt, clippy, test, deps
#
# The stages are separately addressable so that CI can give each one its
# own step: a red X next to "clippy" is worth more than one next to the
# whole job. And a failure is also written as an annotation, so that it
# can be read through the API even where the log cannot be.
set -euo pipefail
cd "$(dirname "$0")/.."

STAGES=(fmt clippy test deps)
ONLY=()

for arg in "$@"; do
  case "$arg" in
    fmt|clippy|test|deps) ONLY+=("$arg") ;;
    *) echo "verify: unknown argument '$arg'" >&2; exit 2 ;;
  esac
done
(( ${#ONLY[@]} )) || ONLY=("${STAGES[@]}")

run() { [[ " ${ONLY[*]} " == *" $1 "* ]]; }

# The four crates: the common core, and the three drivers.
CRATES=(mosql-native mosql-native-sqlite mosql-native-postgres mosql-native-mysql)

# The dependencies each of them names from a registry. The path
# dependencies are the repository's own crates: they are in the tree, and
# a change to one of them is a change to this repository.
#
# The check prints the whole graph as well, so the number of crates the
# driver brings with it is visible rather than implied — and a
# dependency added to a manifest fails here.
allow_list() {
  case "$1" in
    mosql-native)
      printf 'tokio ^1' ;;
    mosql-native-sqlite)
      printf 'rusqlite ^0.43\ntokio ^1' ;;
    mosql-native-postgres)
      printf 'deadpool-postgres ^0.15\nrustls ^0.23\ntokio-postgres ^0.7\ntokio-postgres-rustls ^0.14\nwebpki-roots ^1' ;;
    mosql-native-mysql)
      printf 'mysql_async ^0.37' ;;
  esac
}

# Run one stage's command in one crate, keeping what it printed. On
# failure the lines that name the problem are repeated as annotations.
stage() {
  local name="$1" crate="$2"
  shift 2
  local log status
  log=$(mktemp)
  set +e
  ( cd "$crate" && "$@" ) 2>&1 | tee "$log"
  status=${PIPESTATUS[0]}
  set -e
  if (( status != 0 )); then
    # The colour codes have to go first: Actions runs cargo in colour, and
    # a line that begins with an escape sequence matches nothing at all.
    sed -i 's/\x1b\[[0-9;]*[a-zA-Z]//g' "$log"
    local important errors
    important='fatal error|error C[0-9]+|LNK[0-9]+|Could not find|cannot open|not recognized|^test .* \.\.\. FAILED|^---- |panicked at|assertion .*failed|^  (left|right):|unexpected:|missing:|not the ones expected'
    errors='^(error|warning)(\[|:)'
    { grep -E -A1 "$important" "$log"; grep -E -A3 "$errors" "$log"; } \
      | grep -vE '^--$|^$|^ *note: run with|^ *= note:|^ *\||^[0-9]+ *\|' \
      | tr -d '`' \
      | awk '!seen[$0]++' | head -n 10 \
      | sed "s/^/::error title=$name ($crate)::/" >&2 || true
    exit "$status"
  fi
  rm -f "$log"
}

for crate in "${CRATES[@]}"; do
  if run fmt; then
    echo "== fmt: $crate =="
    stage "fmt" "$crate" cargo fmt --check
  fi
done

for crate in "${CRATES[@]}"; do
  if run clippy; then
    echo "== clippy: $crate =="
    stage "clippy" "$crate" cargo clippy --all-targets -- -D warnings
  fi
done

for crate in "${CRATES[@]}"; do
  if run test; then
    echo "== test: $crate =="
    # The container suites need Docker. Where there is none they say so
    # and stop, so the suite is green either way — and the CI job that
    # runs them has Docker, so they really run there.
    stage "test" "$crate" cargo test
  fi
done

for crate in "${CRATES[@]}"; do
  if run deps; then
    echo "== dependencies: $crate =="
    stage "deps" "$crate" python3 ../scripts/deps-check.py "$(allow_list "$crate")"
  fi
done

echo "verify: ok"
