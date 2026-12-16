#!/usr/bin/env bash
#
# Measure the same work three ways: the tree as it stands now, the tree as
# it stood before a change, and Node.js.
#
#   ./bench/compare.sh                    # the JSON layer and the primitives
#   ./bench/compare.sh json               # just the JSON layer
#   ./bench/compare.sh crypto             # just the primitives
#   ./bench/compare.sh --offline          # without touching the network
#
# The "before" build is a git worktree of the commit named below, so the two
# builds differ only in the implementation and not in anything else. That is
# the whole point: two numbers from two binaries are worth nothing unless
# everything else about them is the same.
#
# The commit is the last one before the JSON layer, the cryptographic
# primitives and the HTTP parser were replaced. Change BASELINE to compare
# against a different one.
#
set -euo pipefail
cd "$(dirname "$0")/../.."

BASELINE="${BASELINE:-d57e468}"
WORKTREE="${WORKTREE:-/tmp/mosql-baseline}"
CARGO_FLAGS=()
what="all"
for a in "$@"; do
  case "$a" in
    --offline) CARGO_FLAGS+=(--offline) ;;
    json|crypto) what="$a" ;;
    *) echo "compare.sh: unknown argument '$a'" >&2; exit 2 ;;
  esac
done

step() { printf '\n\033[1m==> %s\033[0m\n' "$1"; }

# ---------------------------------------------------------------------------
step "the baseline: $BASELINE"
if [ ! -d "$WORKTREE" ]; then
  git worktree add "$WORKTREE" "$BASELINE"
fi

# Build one harness against one tree. The harness's own manifest points at
# the crate in this repository; the baseline build needs its own copy
# pointing at the worktree instead. Each build gets its own target
# directory, so the two binaries do not overwrite each other.
#
#   $1 = the harness directory
#   $2 = the tree it should build against
#   $3 = the label for the target directory
build() {
  local dir="$1" root="$2" label="$3" target
  target="$(cd "$dir" && cargo metadata --format-version 1 --no-deps \
    | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
  cp "$dir/Cargo.toml" "$dir/Cargo.toml.orig"
  sed "s|path = \"../../..\"|path = \"$root/rust\"|; \
       s|path = \"../../../nanobase\"|path = \"$root/nanobase\"|" \
    "$dir/Cargo.toml.orig" > "$dir/Cargo.toml"
  ( cd "$dir" && CARGO_TARGET_DIR="$target-$label" \
      cargo build --release "${CARGO_FLAGS[@]}" >/dev/null 2>&1 ) \
    || { echo "build failed for $dir against $root" >&2; return 1; }
  cp "$dir/Cargo.toml.orig" "$dir/Cargo.toml"
}

run() {
  local dir="$1" label="$2" target bin
  target="$(cd "$dir" && cargo metadata --format-version 1 --no-deps \
    | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
  bin="$(cd "$dir" && cargo metadata --format-version 1 --no-deps \
    | python3 -c 'import json,sys; print(json.load(sys.stdin)["packages"][0]["targets"][0]["name"])')"
  "$target-$label/release/$bin" | sed 's/^/    /'
}

if [ "$what" = "all" ] || [ "$what" = "json" ]; then
  step "the JSON layer"
  build rust/bench/compare/json "$PWD" now
  build rust/bench/compare/json "$WORKTREE" before
  echo "  before (the hand-written scanner):"
  run rust/bench/compare/json before
  echo "  after (serde_json):"
  run rust/bench/compare/json now
  echo "  Node.js $(node --version):"
  node rust/bench/compare/json-node.mjs | sed 's/^/    /'
fi

if [ "$what" = "all" ] || [ "$what" = "crypto" ]; then
  step "the cryptographic primitives"
  build rust/bench/compare/crypto "$PWD" now
  build rust/bench/compare/crypto "$WORKTREE" before
  echo "  before (the hand-written primitives):"
  run rust/bench/compare/crypto before
  echo "  after (RustCrypto):"
  run rust/bench/compare/crypto now
  echo "  Node.js $(node --version) (OpenSSL):"
  node rust/bench/compare/crypto-node.mjs | sed 's/^/    /'
fi

# The harness manifests were rewritten for the baseline build, so put them
# back: the tree should be as it was found.
git checkout -- rust/bench/compare/json/Cargo.toml rust/bench/compare/crypto/Cargo.toml 2>/dev/null || true
rm -f rust/bench/compare/json/Cargo.toml.orig rust/bench/compare/crypto/Cargo.toml.orig
