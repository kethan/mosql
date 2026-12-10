#!/usr/bin/env bash
# Compile the TypeScript CLI to a native binary with scriptc.
set -euo pipefail
cd "$(dirname "$0")"
scriptc build src/main.ts --strip -o mosql-file
echo "built: $(dirname "$0")/mosql-file"
