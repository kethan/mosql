#!/usr/bin/env bash
# Run the comparison locally. This is the fast loop: no CI, no network.
#
#   fastmongo/bench/run.sh            # 1M rows
#   fastmongo/bench/run.sh 200000     # 200k rows
#
# Requires a Rust toolchain. CI exists only to run the same harness on a
# runner, not to be the place where performance is measured. A shared
# 4-vCPU runner is noisy; your own machine is the reference.
set -euo pipefail

ROWS=${1:-1000000}
ROOT=$(cd "$(dirname "$0")/../.." && pwd)

command -v cargo >/dev/null || {
  cat >&2 <<'MSG'
no cargo on PATH.

Install Rust for the fast loop:   https://rustup.rs
Or, if you cannot install anything, run the same harness on a GitHub runner:
    gh api -X POST repos/kethan/mosql/actions/workflows/fastmongo-bench.yml/dispatches \
      -f ref=main
  Results are committed to the `bench-results` branch as out/BENCH.md.

CI is a fallback for measuring, not the plan: shared runners are noisy and
each round trip costs minutes. Use it to confirm, not to explore.
MSG
  exit 1
}

echo "building ..."
(cd "$ROOT/fastmongo" && cargo build --release --quiet)
(cd "$ROOT/mosql-file" && cargo build --release --quiet)

exec python3 "$ROOT/fastmongo/bench/compare.py" --rows "$ROWS"
