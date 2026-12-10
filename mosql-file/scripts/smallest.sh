#!/usr/bin/env bash
# Smaller build via `-Z build-std` + `panic_immediate_abort` (~150 KB).
#
# The supported artifact is the plain `cargo build --release` binary produced by
# scripts/check-size.sh (already < 430 KB). This script is optional and needs:
#   * a nightly toolchain            (rustup toolchain install nightly)
#   * the `rust-src` component       (rustup component add rust-src)
#   * a copy of the library/ sources with the `panic_immediate_abort` feature
#     forwarded to `core`/`alloc` (stock std does not forward it).
#
# Usage: scripts/smallest.sh [/path/to/patched/library]
set -euo pipefail
cd "$(dirname "$0")/.."

LIBRARY="${1:-}"
if [ -z "$LIBRARY" ]; then
  echo "usage: $0 /path/to/patched/library" >&2
  echo "  (copy \$(rustc --print sysroot)/lib/rustlib/src/rust/library, then add" >&2
  echo "   \"panic_immediate_abort\", \"optimize_for_size\" to the default features)" >&2
  exit 2
fi

export RUSTC_BOOTSTRAP=1
export __CARGO_TESTS_ONLY_SRC_ROOT="$LIBRARY"
cat >> .cargo/config.toml <<'CFG'

[unstable]
build-std = ["core", "alloc"]
build-std-features = ["panic_immediate_abort", "optimize_for_size"]
CFG

cargo build --release
ls -l target/release/mosql-file
