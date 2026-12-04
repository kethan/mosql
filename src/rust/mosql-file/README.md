# mosql-file

**Zero-dependency Rust companion CLI & flat-file driver for [`mosql`](../..).**

`mosql-file` speaks the MongoDB query language — filters, CRUD, update modifiers and
aggregation pipelines — directly against flat files: `.ndjson`, `.jsonl`, `.json`,
`.csv`, `.tsv` and `.txt`. One static binary, no crates, no runtime, no server.

```text
$ mosql-file --db ./shop users insert '{"name":"Ann","age":30}'
{"insertedCount":1,"insertedIds":["6b1257d4255600018ceaea29"]}

$ mosql-file --db ./shop users find '{age:{$gte:18}}' 'name,age' --sort '{age:-1}'
[{"name":"Ann","age":30}]

$ mosql-file --db ./shop users aggregate '[{"$group":{"_id":null,"avg":{"$avg":"$age"}}}]'
[{"_id":null,"avg":30}]
```

---

## Why it exists

`mosql` already ships an in-memory engine (`umosql/memory`) with the same
`CollectionApi`. `mosql-file` is the **persistent, zero-install sibling**: it stores
collections as plain text files you can edit in `vim`, diff in git, ship to a
colleague, or query with `awk`. It is meant for fixtures, seed data, small tools,
CI jobs and anyone who wants Mongo-style queries on a CSV without running a server.

Two hard constraints shaped the design:

| Constraint | How it is met |
| --- | --- |
| `[dependencies]` completely empty | Pure `core` + `alloc`; every OS call is a handful of `extern "C"` declarations in `src/sys.rs`. |
| Release binary `< 300 KB` | The crate is `#![no_std]` with a custom `#[panic_handler]`, starts at the C `main` symbol (no Rust runtime shim) and is built with `opt-level="z"`, fat LTO, `codegen-units=1`, `strip`, `panic="abort"`. |

`std` alone adds ~290 KB of panic/backtrace machinery to a Linux binary — more than
the whole budget — which is why the crate is `no_std`: JSON, CSV, regex-ish matching,
Rust's own `alloc` and the CLI all live in ~250 KB.

---

## Install & build

```bash
cd src/rust/mosql-file
cargo build --release
ls -l target/release/mosql-file          # 250 KB on x86_64-linux (256,296 bytes)
scripts/check-size.sh                    # enforces < 300 KB + zero deps
```

Tests:

```bash
cargo t                                  # alias for `cargo test --features std-panic`
cargo test --features std-panic          # 58 unit + 11 integration tests
```

(The `std-panic` feature only affects *test* builds: integration tests link
`std`, so the crate's own `#[panic_handler]` must be compiled out. Release
builds never enable it.)

Optional: an even smaller build (~150 KB) by recompiling `core`/`alloc` with
`panic_immediate_abort` via `-Z build-std` (nightly) — see `scripts/smallest.sh`.
The plain `cargo build --release` binary is the supported artifact and already
satisfies the 300 KB budget.

---

## Usage

```text
mosql-file <file | -> <command> [args...] [flags...]
mosql-file --db <dir> <collection> <command> [args...] [flags...]
mosql-file --db <dir> collections
mosql-file --db <dir> drop <collection>
mosql-file --stdio
```

`-` reads the table from stdin. In `--db` mode every `<collection>.<ext>` file in
`<dir>` is a collection; reads resolve in this order:
`ndjson → csv → tsv → json → txt`. Writes create `<dir>` and `<collection>.ndjson`
(unless `--format csv|tsv|json|txt` says otherwise).

### Commands

| Command | Signature | Notes |
| --- | --- | --- |
| `find` | `find [query] [select]` | `select` may be JSON or `a,b` |
| `find-one` | `find-one [query] [select]` | `null` when nothing matches |
| `count` | `count [query]` | respects `--skip/--limit`, `--distinct` dedupes docs |
| `distinct` | `distinct <field> [query]` | arrays are flattened |
| `insert` | `insert <doc_or_array>` | `_id` auto-generated when missing |
| `update` | `update <query> <update>` | all matches |
| `update-one` | `update-one <query> <update>` | first match |
| `delete` | `delete <query>` | refuses `{}` without `--allow-delete-all` |
| `delete-one` | `delete-one <query>` | same guard |
| `aggregate` | `aggregate <pipeline>` | array of stages |
| `collections` | `--db <dir> collections` | JSON array of names |
| `drop` | `--db <dir> drop <collection>` | prints `{"dropped":true}` |

### Flags

| Flag | Meaning |
| --- | --- |
| `--db <dir>` | database directory |
| `--select <json\|a,b>` | projection, e.g. `'{"a":1,"b":0}'` or `name,age` |
| `--sort <json>` | `{"age":-1}` / `{"age":"desc"}` / `[["age",-1]]` |
| `--skip <n>` `--limit <n>` | windowing (applied after sorting) |
| `--distinct` | dedupe `find`/`find-one` results, count unique docs |
| `--upsert` | `update`/`update-one`: insert when nothing matches |
| `--allow-delete-all` | required to delete with an empty `{}` query |
| `--returning [*\|f1,f2]` | return affected documents alongside counts (bare = all fields) |
| `--in <fmt>` `--out <fmt>` | override input format / render output as `json`, `ndjson`, `csv`, `tsv` |
| `-d <char>` | TXT field delimiter (default: whitespace) |
| `--no-header` | CSV/TSV rows without a header → fields `$1`, `$2`, … |
| `--raw` | keep CSV/TSV/TXT cells as strings (no type coercion) |
| `--auto-id` / `--no-id` | force / forbid `_id` generation |
| `--format <ext>` | format used when creating a collection |
| `--dry-run` | compute the mutation, print the result, touch nothing |
| `--pretty` | pretty-print JSON output |
| `--stdio` | persistent JSON-RPC mode (see below) |

Every JSON argument accepts **relaxed JSON** — unquoted keys, single quotes,
trailing commas, `//` or `#` comments — so Windows CMD/PowerShell users do not
have to fight quote escaping:

```bash
mosql-file users.ndjson find "{status: 'ACTIVE', age: {$gte: 18}}"
```

A leading `@` loads the payload from a file:

```bash
mosql-file users.ndjson find @query.json
```

---

## File formats

| Format | Read | Write | `_id` |
| --- | --- | --- | --- |
| `.ndjson` / `.jsonl` | one object per line | one object per line | auto (24-hex) |
| `.json` | array, or a single object (wrapped) | array | auto (24-hex) |
| `.csv` | RFC-4180 (quoted commas, `""`, embedded newlines) | RFC-4180, header auto-expands for new fields | only if `_id` column exists or `--auto-id` |
| `.tsv` | same, tab-separated | same | same as CSV |
| `.txt` | split on `-d <char>` or whitespace → `$0` (raw line), `$1`, `$2`, … | re-joined | never |

CSV/TSV/TXT cells are type-coerced on read: `1` → number, `true`/`false` → bool,
empty/null → `null`; pass `--raw` to keep everything as strings.

Writes are atomic: data goes to `<path>.tmp.<pid>`, is flushed, then renamed over
the target (with a remove-and-retry fallback for Windows). `--dry-run` skips the
write entirely.

---

## Query language

* **Comparison** `$eq $ne $gt $gte $lt $lte $in $nin $exists $type $size`,
  plus `$regex`/`$options`, `$elemMatch`, `$all`, `$not`.
* **Logical** `$and $or $nor $not`.
* **Dot notation** for nested objects and array indexes:
  `{"user.address.city":"Chennai"}`, `{"items.0.price":{"$lt":10}}`.
* **Field-to-field** comparisons through `$expr`:
  `{"$expr":{"$gt":["$spent","$budget"]}}` (`$eq $ne $gt $gte $lt $lte`, `$and $or $not`).
* **`$regex`** is a compact wildcard matcher, not an NFA: `^`/`$` anchors, `.`, `*`,
  `?`, `+`, `[a-z]`, `[^0-9]`, escapes, and `i` for case-insensitive. That is ~60
  lines of code and keeps the binary small; anything fancier would need a regex
  engine, which this tool deliberately does not carry.

### Updates

`$set $unset $inc $mul $min $max $rename $push $pull $addToSet`, with `$each`,
`$position` and `$slice` inside `$push`.

With `--upsert`, a missing match is built from the query's equality predicates plus
the update document (e.g. `{$set:{...},"$inc":{...}}` starts from zero).

### Aggregation stages

`$match $project $group $sort $skip $limit $unwind $count`

* `$project`: include (`1`/`true`), exclude (`0`/`false`), rename (`"$other"`) and
  computed expressions — `$concat $toLower $toUpper $add $subtract $multiply
  $divide $mod $cond $ifNull`.
* `$group`: `_id` may be `null`, `"$field"` or a composite object;
  accumulators `$sum $avg $min $max $count $first $last $push $addToSet`.
* `$sort`: `1 | -1 | "asc" | "desc"`, multi-key.
* `$unwind`: `"$tags"` or `{path, preserveNullAndEmptyArrays, includeArrayIndex}`.

---

## Persistent `--stdio` mode

One JSON command per line in, one JSON response per line out — ideal for driving the
file driver from Node, Python or any other `mosql` process without spawning a CLI per
query.

```jsonc
// request
{"id": 1, "db": "./shop", "collection": "users", "op": "find",
 "query": {"age": {"$gte": 18}}, "select": ["name", "age"],
 "sort": {"age": -1}, "skip": 0, "limit": 10}

// success
{"id": 1, "ok": true, "data": [{"name": "Ann", "age": 30}]}

// failure
{"id": 1, "ok": false, "error": "unknown query operator $foo"}
```

`"file": "./users.csv"` works instead of `"db"` + `"collection"`. Accepted keys:
`id`, `db`, `collection`, `file`, `op`, `query`, `update`, `doc`, `docs`, `pipeline`,
`field`, `select`, `sort`, `skip`, `limit`, `distinct`, `upsert`, `allowDeleteAll`,
`returning`, `noId`, `autoId`, `raw`, `noHeader`, `delimiter`, `format`, `dryRun`.

Example session:

```bash
printf '%s\n' \
 '{"id":1,"db":"./shop","collection":"sales","op":"insert","docs":[{"region":"east","amount":10},{"region":"east","amount":25}]}' \
 '{"id":2,"db":"./shop","collection":"sales","op":"aggregate","pipeline":[{"$group":{"_id":"$region","total":{"$sum":"$amount"}}}]}' \
 | mosql-file --stdio
```

---

## Architecture

```text
src/rust/mosql-file/
├── Cargo.toml          0 dependencies + size-optimised profiles
├── tests/spec.rs       integration tests for every spec-mandated behaviour
├── src/
│   ├── main.rs         no_std entry point (C `main`, no Rust runtime shim)
│   ├── lib.rs          crate root (`#![no_std]`, `extern crate alloc`)
│   ├── cli.rs          argv grammar, flag parsing, dispatch, --help
│   ├── json.rs         `Val` + strict/relaxed parser + JS-style serializer
│   ├── pattern.rs      compact `$regex` matcher (anchors/wildcards/case)
│   ├── codec.rs        NDJSON/JSON/CSV/TSV/TXT decode+encode, atomic writer
│   ├── engine.rs       filters, `$expr`, projections, updates, aggregation
│   ├── store.rs        target resolution (--db vs file vs stdin) + executor
│   ├── stdio.rs        persistent JSON-RPC loop
│   └── sys.rs          libc (unix) / kernel32 (windows) FFI, allocator, panic
└── scripts/
    ├── check-size.sh   verifies zero deps + < 300 KB (and runs the test suite)
    └── smallest.sh     optional nightly build-std size recipe
```

`sys.rs` is the only place with `unsafe`: a `malloc`-backed `GlobalAlloc`, file and
directory primitives, stdin/stdout/stderr, `clock_gettime` for `_id` generation and
`getpid`. Windows uses `kernel32` (`CreateFileW`, `MoveFileExW`, `FindFirstFileW`, …)
with UTF-16 conversion, so paths with non-ASCII characters work.

---

## Guarantees & limits

* `delete` / `delete-one` with an empty `{}` query exit non-zero unless
  `--allow-delete-all` is given (verified in `cli::tests` and `store::tests`).
* Mutations are atomic per file; concurrent writers are not coordinated.
* `$regex` is the wildcard subset above — no backreferences, alternation or
  character-class shorthands (`\d`, `\w`).
* Documents are held in `BTreeMap` (O(log n) lookups), so in-memory objects are
  alphabetical. Field order is carried separately (CSV/TSV header, or the key
  order discovered while decoding NDJSON/JSON) and is what the CLI, `--out
  json|csv|tsv` and the `--stdio` replies render — `--select a,b` also keeps the
  listed order.
* The CLI is single-process, single-threaded by design (the `--stdio` loop keeps
  everything in memory between commands).

---

## License

ISC — same as `mosql`.
