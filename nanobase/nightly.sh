#!/usr/bin/env bash
# The nightly run of the generated app documents.
#
# The ordinary test run uses twenty fixed seeds — twenty covering
# arrays, each pairwise covering on its own, each a different set of
# combinations. The nightly run uses five hundred, which is twenty-five
# times the ordinary run, and takes about half a minute.
#
#   ./nightly.sh              500 seeds
#   ./nightly.sh 1000         a thousand seeds
#
# When a seed finds a failure, the case is shrunk to the smallest one
# that still breaks, and written into `tests/corpus/` where it stays.
# The corpus test then fails until the bug is fixed — which is the
# point: a case that broke once does not quietly start working.
set -euo pipefail
cd "$(dirname "$0")"

SEEDS="${1:-500}"

echo "== the seeded sweep: ${SEEDS} seeds =="
NANOBASE_SEEDS="$SEEDS" cargo test --test config_matrix -- --nocapture

echo "== the golden suite =="
cargo test --test golden

echo "== the schema contract =="
cargo test --test schema

echo "nightly: ok (${SEEDS} seeds)"
