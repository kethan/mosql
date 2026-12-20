# mosql-file

The standalone CLI engine, in two implementations:

- [`rust/`](rust) — the original Rust CLI (`mosql-file`), frozen at 0.9.0.
  Its releases (`mosql-file-v*`) ended at `v0.9.0`.
- [`zig/`](zig) — the Zig port, shipped as the **`mo`** binary.
  Releases are zig-only under `mo-v*`.

Both implement the same MongoDB-compatible query language over flat files
(NDJSON, JSON, CSV, TSV, TXT, TOON, YAML) plus `serve`: a static site and a
JSON API in one binary. The Rust build stays the semantic oracle for the
conformance suite (`zig/conformance.sh`).

See the root [README](../README.md) for usage and install.
