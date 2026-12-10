#!/usr/bin/env bash
# Everything that can be verified without a Rust toolchain.
#
# CI is the only place this crate actually compiles, and runner minutes are
# finite. This script runs first, locally, so a CI round trip is spent on
# things only CI can answer (does it compile, does the binary fit the budget)
# rather than on a syntax error or a broken invariant.
#
#   ./scripts/check.sh            # syntax + behavioural simulations
#   ./scripts/check.sh --fast     # syntax only
set -euo pipefail
cd "$(dirname "$0")/.."

fail=0
say() { printf '%s\n' "$*"; }

# ---------------------------------------------------------------- syntax ----
# tree-sitter parses Rust with the real grammar, so this catches unmatched
# braces, malformed match arms and truncation -- the failures that would
# otherwise cost a full CI round trip. It does NOT type-check.
if python3 -c 'import tree_sitter_rust' 2>/dev/null; then
  python3 - <<'PY'
import sys, glob, tree_sitter, tree_sitter_rust
from tree_sitter import Parser, Language
parser = Parser(Language(tree_sitter_rust.language()))
bad = 0
for path in sorted(glob.glob('src/*.rs') + glob.glob('tests/*.rs')):
    src = open(path, 'rb').read()
    tree = parser.parse(src)
    errs = []
    def walk(n):
        if n.type == 'ERROR' or n.is_missing:
            errs.append(n)
        for c in n.children:
            walk(c)
    walk(tree.root_node)
    if errs:
        bad += 1
        print(f'SYNTAX FAIL {path}')
        for n in errs[:5]:
            print(f'  {n.start_point[0]+1}:{n.start_point[1]+1} {n.type} '
                  f'{src[n.start_byte:n.end_byte][:80]!r}')
    else:
        print(f'syntax ok   {path}')
sys.exit(1 if bad else 0)
PY
else
  say "tree-sitter-rust not installed, skipping syntax check"
  say "  python3 -m venv .venv && .venv/bin/pip install tree_sitter tree_sitter_rust"
fi || fail=1

[ "${1:-}" = "--fast" ] && exit "$fail"

# ------------------------------------------------------------ invariants ----
# Things that must stay true and need no compiler to check.
say ""
say "-- invariants --"

if grep -qE '^\s*[a-z0-9_-]+\s*=' <(awk '/^\[dependencies\]/{d=1;next} /^\[/{d=0} d' Cargo.toml); then
  say "FAIL zero dependencies: Cargo.toml [dependencies] is not empty"
  fail=1
else
  say "ok   zero dependencies"
fi

if grep -q '^#!\[no_std\]' src/lib.rs; then
  say "ok   crate is #![no_std]"
else
  say "FAIL crate lost #![no_std] (the 365 KB budget depends on it)"
  fail=1
fi

if grep -qE 'use std::|std::collections::HashMap' src/*.rs | grep -v '^src/lib.rs'; then
  say "FAIL std:: used in the no_std library (only lib.rs may cfg-gate it)"
  fail=1
else
  say "ok   no unconditional std:: in the library"
fi

# The scan must never build a row it cannot use: the projection is what keeps
# delimited scans near disk speed, so its call sites matter.
if grep -q 'try_line' src/codec.rs && grep -q 'Projection::compile' src/codec.rs; then
  say "ok   column projection is wired into the delimited scan"
else
  say "FAIL column projection missing from the delimited scan"
  fail=1
fi

# ---------------------------------------------------------------- lint ----
# Targeted static checks for mistakes this crate has already made once.
if python3 scripts/lint.py; then
  say "ok   lint"
else
  say "FAIL lint"
  fail=1
fi

# ----------------------------------------------------------- behaviour ----
# Transpiled copies of the hot paths, exercised against the same cases the
# Rust unit tests use. This is a logic check, not a compile check: it catches a
# wrong answer in the scanning code without spending a CI run.
say ""
if command -v node >/dev/null 2>&1; then
  if node scripts/sim/csv.test.mjs; then
    say "ok   behavioural simulation"
  else
    say "FAIL behavioural simulation"
    fail=1
  fi
else
  say "node not found, skipping behavioural simulation"
fi

say ""
[ "$fail" -eq 0 ] && say "all local checks passed" || say "LOCAL CHECKS FAILED"
exit "$fail"
