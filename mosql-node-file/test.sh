#!/usr/bin/env bash
# Build the binary, then run the spec suite (port of mosql-file/tests/spec.rs).
set -euo pipefail
cd "$(dirname "$0")"
./build.sh
scriptc run tests/spec.ts
