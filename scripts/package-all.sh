#!/usr/bin/env bash
#
# Package every crate, the way `cargo publish` would build it.
#
#   ./scripts/package-all.sh            # package, and rebuild from the tarball
#   ./scripts/package-all.sh --offline  # package without touching the network
#   ./scripts/package-all.sh --fast     # package only, no rebuild
#
# The problem this solves: a crate that depends on another crate *in this
# repository* publishes a manifest that names the dependency by version
# and not by path. `cargo package` therefore has to resolve that version
# against the registry, and the crate is not on crates.io yet — so
# packaging the second crate fails until the first one is published.
#
# The fix is Cargo's own: `[patch.crates-io]`. A patch points the
# resolution of a registry name back at a directory in this repository,
# which is exactly what the published crate will resolve to once it is
# on crates.io. So the tarball that is built here is the tarball that
# would be published — the same sources, the same manifest rewrite, the
# same resolution, with the path filled in by the crate that is about to
# be published.
#
# The patch is given to `cargo package` on the command line rather than
# written into `.cargo/config.toml`, for two reasons: the tree's own
# builds must not be patched, and the lock files must not drift.
#
# The rebuild is the point. `cargo package` extracts the tarball it just
# built and compiles it there, so a file left out of `include`, a
# dependency the published manifest forgot, or a build script that
# needs something the tarball does not carry — all of them fail here
# rather than on the consumer's machine.
#
set -euo pipefail
cd "$(dirname "$0")/.."

CARGO_FLAGS=()
VERIFY=1
for a in "$@"; do
  case "$a" in
    --offline) CARGO_FLAGS+=(--offline) ;;
    --fast)    VERIFY=0 ;;
    *) echo "package-all: unknown argument '$a'" >&2; exit 2 ;;
  esac
done
if (( ! VERIFY )); then
  CARGO_FLAGS+=(--no-verify)
fi

# Each crate: the directory it lives in, the name it publishes under, and
# the path dependencies it names. The names are the package names, not the
# directory names: `schemaless/` publishes as `mosql-schemaless` and
# `worker/` as `mosql-worker`.
#
# The path dependencies are the ones that have to be patched: the normal
# ones and the development ones alike, because Cargo resolves the whole
# graph — dev dependencies included — when it packages a crate.
#
#   directory | published name | path dependencies
CRATES=(
  "rust|mosql|"
  "uflite|uflite|mosql"
  "schemaless|mosql-schemaless|mosql,uflite"
  "mosql-core|mosql-core|mosql"
  "nanobase|nanobase|mosql,uflite,mosql-core"
  "better-auth-core|better-auth-core|mosql,uflite,nanobase,mosql-core"
  "worker|mosql-worker|mosql,nanobase,better-auth-core,mosql-core"
  "mosql-native|mosql-native|mosql,better-auth-core,nanobase,mosql-core"
  "mosql-native-sqlite|mosql-native-sqlite|mosql-native,mosql-core,better-auth-core,mosql"
  "mosql-native-postgres|mosql-native-postgres|mosql-native,mosql-core,better-auth-core,mosql"
  "mosql-native-mysql|mosql-native-mysql|mosql-native,mosql-core,better-auth-core,mosql"
)

# Where each published name lives, for the patch.
declare -A DIRS=(
  [mosql]="rust"
  [uflite]="uflite"
  [mosql-schemaless]="schemaless"
  [mosql-core]="mosql-core"
  [nanobase]="nanobase"
  [better-auth-core]="better-auth-core"
  [mosql-worker]="worker"
  [mosql-native]="mosql-native"
  [mosql-native-sqlite]="mosql-native-sqlite"
  [mosql-native-postgres]="mosql-native-postgres"
  [mosql-native-mysql]="mosql-native-mysql"
)

failed=0
for entry in "${CRATES[@]}"; do
  IFS='|' read -r dir name deps <<< "$entry"

  config=()
  if [[ -n "$deps" ]]; then
    IFS=',' read -r -a dep_list <<< "$deps"
    for dep in "${dep_list[@]}"; do
      [[ -n "$dep" ]] || continue
      config+=(--config "patch.crates-io.${dep}.path=\"${DIRS[$dep]}\"")
    done
  fi

  printf '%-18s ' "$name"
  if output="$(cargo package "${CARGO_FLAGS[@]}" --allow-dirty \
      "${config[@]}" --manifest-path "${dir}/Cargo.toml" 2>&1)"; then
    echo "$output" | grep -o 'Packaged.*' | head -1
  else
    echo "FAILED"
    echo "$output" | sed 's/^/    /' | tail -20
    # The failure is also an annotation, so that it can be read through the
    # API even where the log cannot be: the lines that name the problem
    # are the ones worth having.
    {
      echo "$output" | sed 's/\x1b\[[0-9;]*[a-zA-Z]//g' \
        | grep -E -A2 '^(error|warning)(\[|:)|failed to|Could not find|no matching package'
    } | grep -vE '^--$' | head -n 8 \
      | sed "s/^/::error title=package $name::/" >&2 || true
    failed=1
  fi
done

if (( failed )); then
  echo "package-all: one or more crates did not package" >&2
  exit 1
fi

echo "package-all: ok"
