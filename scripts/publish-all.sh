#!/usr/bin/env bash
#
# Publish every crate to crates.io, in the order the dependencies allow.
#
#   ./scripts/publish-all.sh              # publish
#   ./scripts/publish-all.sh --dry-run    # ask cargo what it would do
#   ./scripts/publish-all.sh --skip-taken # publish what can be published
#
# The order is the point. `cargo publish` will not publish a crate whose
# dependencies are not on the registry yet, and the registry does not
# say a crate is there until a little while after it has been published.
# So each crate waits for the one before it to appear before the next
# is sent.
#
# The credential is the one cargo already has: `~/.cargo/credentials.toml`,
# or `CARGO_REGISTRY_TOKEN` in the environment.
#
# One name cannot be published: `better-auth-core` belongs to somebody
# else. The script says so and stops, rather than failing with a name
# that means nothing. `mosql-auth` is free, and renaming the crate to
# that is the decision left to make — it changes the crate's name and
# every `use` of it, so it is not made here.
#
# `--skip-taken` publishes the crates that do not depend on it: the
# query builder, the SQLite engine, the schema-less layer, the core
# and the platform itself.
#
set -euo pipefail
cd "$(dirname "$0")/.."

DRY_RUN=0
SKIP_TAKEN=0
for a in "$@"; do
  case "$a" in
    --dry-run)   DRY_RUN=1 ;;
    --skip-taken) SKIP_TAKEN=1 ;;
    *) echo "publish-all: unknown argument '$a'" >&2; exit 2 ;;
  esac
done

# The crates, in the order they can be published in. Each line is the
# directory it lives in and the name it publishes under — the name is
# the package name, which is not always the directory's name.
#
# The order is a topological one: every crate comes after the ones it
# depends on.
#
#   directory | published name | depends on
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

# The one name that is somebody else's.
TAKEN_NAME="better-auth-core"

# The published tarball is built from the working directory, so an
# uncommitted change would ship without ever having been reviewed or
# tested. Scoped to the crates: unrelated files elsewhere in the
# repository are not a crate's concern.
if [[ -n "$(git status --porcelain --untracked-files=all -- rust uflite schemaless mosql-core nanobase better-auth-core worker mosql-native mosql-native-sqlite mosql-native-postgres mosql-native-mysql)" ]]; then
  echo "publish-all: refusing to publish: the crates have uncommitted or" >&2
  echo "              untracked files:" >&2
  git --no-pager status --short --untracked-files=all -- rust uflite schemaless mosql-core nanobase better-auth-core worker mosql-native mosql-native-sqlite mosql-native-postgres mosql-native-mysql >&2
  echo "              Commit them first — the tarball is built from exactly" >&2
  echo "              these files." >&2
  exit 1
fi

# Wait until the registry says the crate is there. The index is not
# told at once, and the crate that depends on this one will not resolve
# until it is.
wait_for_registry() {
  local name="$1" version="$2" waited=0
  while (( waited < 60 )); do
    if cargo search --limit 1 "$name" 2>/dev/null | grep -q "version = \"${version}\""; then
      return 0
    fi
    sleep 10
    waited=$(( waited + 10 ))
  done
  return 1
}

publish_one() {
  local dir="$1" name="$2"
  local version
  version="$(grep -m1 '^version' "$dir/Cargo.toml" | cut -d'"' -f2)"

  printf '%-24s %-8s ' "$name" "$version"
  local args=(publish --manifest-path "$dir/Cargo.toml")
  (( DRY_RUN )) && args+=(--dry-run)
  if [[ -n "${CARGO_REGISTRY_TOKEN:-}" ]]; then
    args+=(--token "$CARGO_REGISTRY_TOKEN")
  fi

  local output
  if ! output="$(cargo "${args[@]}" 2>&1)"; then
    echo "FAILED"
    echo "$output" | sed 's/^/    /' | tail -20
    return 1
  fi
  echo "published"

  if (( DRY_RUN )); then
    return 0
  fi

  printf '%-24s %-8s ' "$name" "$version"
  if wait_for_registry "$name" "$version"; then
    echo "on the registry"
  else
    echo "NOT on the registry after ten minutes"
    return 1
  fi
}

skipped=()
for entry in "${CRATES[@]}"; do
  IFS='|' read -r dir name deps <<< "$entry"

  if [[ "$name" == "$TAKEN_NAME" ]]; then
    if (( SKIP_TAKEN )); then
      skipped+=("$name")
      echo "$name: skipped — the name belongs to somebody else"
      # Everything that depends on it cannot be published either.
      for later in "${CRATES[@]}"; do
        IFS='|' read -r _ later_name later_deps <<< "$later"
        if [[ ",$later_deps," == *",$name,"* ]]; then
          skipped+=("$later_name")
          echo "$later_name: skipped — it depends on $name"
        fi
      done
      break
    fi
    echo "" >&2
    echo "publish-all: '$name' cannot be published: the name belongs to" >&2
    echo "              somebody else. 'mosql-auth' is free." >&2
    echo "              Rename the crate to that — it changes the package" >&2
    echo "              name and every 'use better_auth_core::' — and run" >&2
    echo "              this again. Or pass --skip-taken to publish the" >&2
    echo "              crates that do not depend on it." >&2
    exit 1
  fi

  publish_one "$dir" "$name"
done

if (( ${#skipped[@]} )); then
  echo ""
  echo "publish-all: ${#skipped[@]} crate(s) were not published: ${skipped[*]}"
fi
echo "publish-all: ok"
