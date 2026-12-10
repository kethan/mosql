# TOON conformance fixtures

Vendored from the official TOON specification repository
<https://github.com/toon-format/spec> — MIT License, © Johann Schopplich.
Spec version: **v4.4 working draft** (the version `mosql-file/src/toon.rs`
implements).

- `decode/` — parser cases: `{version, category, tests: [{name, input,
  expected, shouldError?, options?}]}`.
- `encode/` — encoder cases: `{tests: [{name, input, expected}]}`.

Driven by `tests/spec.rs::toon_official_conformance_fixtures`. Cases with
non-default options (`indentSize != 2`, `strict != true`, `delimiter != ","`)
are skipped: mosql's codec hard-codes the canonical defaults. Object key order
is compared order-insensitively; encode output is compared as exact text
(modulo a trailing newline).
