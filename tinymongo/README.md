# tinymongo — conformance corpus

Behavior spec for the tinymongo engine (brainstorm: nostd Zig, ~35 KB,
six storage formats, linux/macos/windows). The corpus is generated from the in-memory JS
reference and consumed by **two** runners:

- **JS reference** (this repo, Node) — `conformance/run.mjs` gates the
  reference against the committed vectors.
- **zig tinymongo** — reads the same `*.json`, runs each case against
  its engine (`zig build test`), compares with the rules below. No Node
  needed at test time.

## Layout

| Path | What |
|---|---|
| `ref/memory-db.mjs` | vendored snapshot of the in-memory Mongo-like engine (filter/expression/update/stage ops + collection API) |
| `conformance/harness.mjs` | runs one case; `stable()` comparison; `strip_id` rules |
| `conformance/gen.mjs` | case definitions + expectation generator — **edit cases here** |
| `conformance/run.mjs` | self-check: committed vectors still match the reference |
| `conformance/find.json` | read-only cases: query operators, sort/skip/limit, projection, count, distinct |
| `conformance/update.json` | CRUD: update ops, upsert, replace, delete, insert |
| `conformance/aggregate.json` | pipeline stages: $match/$project/$group/$sort/$unwind/$bucket/… |
| `conformance/mongo_compat.json` | known reference-vs-Mongo divergences (see below) |

Regenerate after any case/reference change:

```
node tinymongo/conformance/gen.mjs && node tinymongo/conformance/run.mjs
```

## Case schema

```jsonc
{
  "name": "find/gt-number",
  "op": "find",                  // find | count | distinct | insertOne | insertMany
                                 // updateOne | updateMany | replaceOne
                                 // deleteOne | deleteMany | aggregate
  "docs": [ /* input documents */ ],
  "args": { /* op arguments: query, projection, sort, skip, limit, count,
               distinct, field, pipeline, update, replacement, options,
               doc / docs for inserts */ },
  "options": { /* optional collection options (idStrategy, idColumn) */ },
  "strip_id": true,              // optional: generated ids are engine-specific
  "expect": /* reference output; on throw: { "error": "message" } */
}
```

`mongo_compat.json` adds `issue` (what differs and why), `expect_note`
(plain-English reference behavior), and `mongo_expect` (the behavior the
**zig engine must implement**).

## Comparison rules (both runners)

1. **Object key order is insignificant** — compare structurally with
   sorted keys (`stable()` in `harness.mjs`).
2. **Array order is significant** — engines must emit result arrays in
   the same order (document order for unsorted finds, engine order for
   stages like `$group` first-seen keys).
3. **`strip_id` cases** — drop the top-level `_id` (and insert results)
   before comparing: JS generates auto-int ids, zig generates hex ids.
   Non-generated `_id`s (explicit in input docs) are always compared.
4. **Errors are outputs** — `{error: "message"}` is compared by message
   text; a case that throws in the reference may legitimately produce the
   same error in zig.
5. **`mongo_compat.json`** — run `expect` against the JS reference, but
   `mongo_expect` against the zig engine. Where the two disagree, Mongo
   semantics win for zig; the JS `expect` records today's behavior so
   regressions in either are visible.

## Deliberately excluded

- **Dates / RegExp / functions** — the zig engine only sees JSON bytes;
  `$where`, `$currentDate`, `$type:"date"` and RegExp-valued `$regex`
  are out of corpus (string `$regex`/`$like` patterns are in).
- **Key-order-sensitive cases** — `distinct` whole-document dedup and
  `stats()` depend on `JSON.stringify` key order; not portable.
- **`$where` and `$expr` with functions** — not JSON.

## Adding a case

1. Add an entry to the matching array in `conformance/gen.mjs`
   (inputs only — no expected values).
2. `node tinymongo/conformance/gen.mjs` — computes `expect` from the
   reference; sanity asserts fire if the harness is miswired.
3. `node tinymongo/conformance/run.mjs` — green.
4. Commit the regenerated `*.json` together with `gen.mjs`.

## Usage

```
zig build -Doptimize=ReleaseSmall        # libtinymongo.so + tinymongo CLI
zig build -Doptimize=ReleaseSmall -Dtarget=wasm32-wasi   # tinymongo.wasm
node tests/wasm-smoke.mjs                # full tm_* lifecycle under node:wasi
zig build test                           # conformance (94/95) + storage tests

tinymongo <file> insert '{"_id":1,"age":30}'
tinymongo <file> find    '{"selector":{"age":{"$gte":25}},"fields":["_id","age"],"limit":10}'
tinymongo <file> update  '{"age":30}' '{"$set":{"age":31}}'
tinymongo <file> delete  '{"age":31}'
tinymongo <file> compact
```

Format is chosen by extension: `.ndjson` (line-delimited JSON), `.json`
(single array), `.db` (compact `TMY1` records — header + put/delete
frames), `.csv` / `.tsv` (header row + one record per row; cells are
type-inferred so numeric selectors work — `"30"` reloads as `30`,
`"007"` stays a string, quoted fields per RFC 4180, empty cell =
field absent, `null` cell = `null`), and `.txt` (one line = one
record: `_id` = line number, `text` = the line; only `text` survives a
rewrite). One process owns the file (v1, single-threaded).

The C ABI (`tm_open/insert/find/update/delete/compact/close`) operates
on one caller-provided arena, serializes results to JSON, and is what
Node/Bun will bind to.

## Implementation status

**Storage milestone — done (2026-12):**

| Piece | State |
|---|---|
| Nostd engine (`src/`: arena, JSON, query, update, pipeline) | ✅ `zig build test` green: **94/95 vectors pass across all four files** (find 39, update 30, aggregate 18, mongo_compat 7), 1 skipped (`$regex`, not implemented) |
| Committed vectors | ✅ `conformance/*.json` are the source of truth; zig reads them directly, no node at test time. `mongo_compat.json` is compared against `mongo_expect` (mongo semantics win for zig) |
| File storage (`src/store.zig` + `src/vfs.zig`) | ✅ `.ndjson`/`.json`/`.db`/`.csv`/`.tsv`/`.txt` load, insert, updateMany, deleteMany, find, compact; tests round-trip all six formats + CSV type-inference/quoting + txt line-ids (`tests/storage.zig`, 13/13 green) |
| Dynamic lib (`libtinymongo.so`) | ✅ 7 real `tm_*` exports over the store (JSON in/out, negative errno codes, `-5` buffer-too-small); **38,992 B (38.1 KiB)** — raw Linux syscalls in `vfs_posix`, no std.Io, no unwind tables, under the 40 KB gate |
| CLI (`tinymongo`) | ✅ `insert\|find\|update\|delete\|compact` on a real file; usage on bare invocation exits 0 (CI smoke). **38,944 B (38.0 KiB)** — nostd: own `_start` (linux/x86_64), argv off the kernel stack, raw `write(2)`, hand-rolled number formatting, static `.bss` buffers, LTO. Down from 186 KB; the csv/tsv/txt parser + writer added ~3.9 KB (band was 15–35 KB, gate is on the lib) |
| Size gate | ✅ CI fails if the shared lib ≥ 40960 bytes (linux job) |
| CI | ✅ `.github/workflows/tinymongo.yml` — matrix ubuntu + macos + windows (ziglang pinned, same as tiny-net); tests run on all three, size gate + artifact upload on linux |
| wasm module (`tinymongo.wasm`) | ✅ `zig build -Dtarget=wasm32-wasi` → shared wasm with all 7 `tm_*` exports (45 KB); file I/O via raw WASI syscalls in `vfs_wasi.zig` (no wasi-libc — it isn't PIC); host supplies memory/table/PIC globals, calls `__wasm_apply_data_relocs`, then `wasi.initialize()` → `_initialize`; `tests/wasm-smoke.mjs` runs the full lifecycle under node:wasi (ndjson + csv, green) |
| Cross-platform vfs | ✅ `vfs_posix.zig` (linux raw syscalls), `vfs_libc.zig` (macos/bsd via libc), `vfs_windows.zig` (kernel32); `vfs.native()` comptime-dispatches. CLI: `cli_linux.zig` raw `_start` on linux/x86_64, std `main(Minimal)` everywhere else |

**Next:** the engine is conformance-locked (every KB is tested
behavior); further CLI shrinkage would need feature-flagged engine
variants — not worth it before real bindings land.
