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
  echo "no cargo on PATH. CI remains the only build channel here;" >&2
  echo "run .github/workflows/fastmongo-bench.yml, or install Rust." >&2
  exit 1
}

echo "building ..."
(cd "$ROOT/fastmongo" && cargo build --release --quiet)
(cd "$ROOT/mosql-file" && cargo build --release --quiet)

exec python3 "$ROOT/fastmongo/bench/compare.py" --rows "$ROWS"
