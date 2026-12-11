# mosql-file

**Zero-dependency Rust companion CLI & flat-file driver for [`mosql`](..).**

`mosql-file` speaks the MongoDB query language — filters, CRUD, update modifiers and
aggregation pipelines — directly against flat files: `.ndjson`, `.jsonl`, `.json`,
`.csv`, `.tsv` and `.txt`. One static binary, no crates, no runtime — plus an
optional built-in HTTP server (`serve`) that hosts a static site and this same
query API for offline, single-user apps.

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
| Release binary `< 350 KB` | The crate is `#![no_std]` with a custom `#[panic_handler]`, starts at the C `main` symbol (no Rust runtime shim) and is built with `opt-level="z"`, fat LTO, `codegen-units=1`, `strip`, `panic="abort"`. |

`std` alone blows the budget before a single line of our code is linked:

| Build | Size |
| --- | --- |
| `fn main() {}` with `std` (same release profile) | 299,680 B |
| `std` + `TcpListener` echo server | 316,064 B |
| this crate, linked against `std` (`--features std-panic`) | 529,088 B |
| **this crate, `no_std` + `alloc` (shipped)** | **245,760 B** |

So "zero dependencies" is enforced literally (`[dependencies]` is empty, `Cargo.lock`
has one package) and the crate is `#![no_std]` on top of `alloc`: JSON, CSV,
regex-ish matching, the allocator and the CLI all fit in 240 KB (245,760 B on x86_64-linux). Deeper cuts are
possible with a nightly `-Zbuild-std` + `panic_immediate_abort` build (see
`scripts/smallest.sh`), which is optional and not required by the size gate.

---

## Install

Prebuilt binaries are attached to each
[`mosql-file-v*` release](https://github.com/kethan/mosql/releases) — no Rust
toolchain needed:

| platform | asset |
| --- | --- |
| Linux x86-64 (static, recommended) | `mosql-file-linux-x86_64-static` |
| Linux x86-64 (glibc) | `mosql-file-linux-x86_64` |
| Linux arm64 | `mosql-file-linux-aarch64` |
| macOS Apple Silicon | `mosql-file-macos-arm64` |
| macOS Intel | `mosql-file-macos-x86_64` |
| Windows x86-64 | `mosql-file-windows-x86_64.exe` |

```bash
curl -fsSL -o mosql-file \
  https://github.com/kethan/mosql/releases/latest/download/mosql-file-linux-x86_64-static
chmod +x mosql-file
./mosql-file --version
```

Every published binary is under 300 KB, checked per target during the build
(see `.github/workflows/release.yml`). The macOS builds are unsigned, so
Gatekeeper needs `xattr -d com.apple.quarantine mosql-file` before the first
run.

## Build from source

```bash
cd mosql-file
cargo build --release
ls -l target/release/mosql-file          # 240 KB on x86_64-linux (245,760 bytes)
scripts/check-size.sh                    # enforces < 350 KB + zero deps
```

Tests:

```bash
cargo test                               # 77 unit tests (incl. the size gate)
cargo t                                  # + 32 integration tests
cargo test --features std-panic          # same thing, spelled out
```

(The `std-panic` feature only affects *test* builds: integration tests link
`std`, so the crate's own `#[panic_handler]` must be compiled out. Release
builds never enable it.)

Optional: an even smaller build (~150 KB) by recompiling `core`/`alloc` with
`panic_immediate_abort` via `-Z build-std` (nightly) — see `scripts/smallest.sh`.
The plain `cargo build --release` binary is the supported artifact and already
satisfies the 350 KB budget.

---

## Usage

```text
mosql-file <file | -> <command> [args...] [flags...]
mosql-file --db <dir> <collection> <command> [args...] [flags...]
mosql-file --db <dir> collections
mosql-file --db <dir> drop <collection>
mosql-file --db <dir> <collection> drop          # same thing
mosql-file --stdio
mosql-file serve [--addr ip:port] [--static dir] [--target name]
```

On Windows the console is switched to UTF-8 while the command runs (and put
back afterwards), so `…` and other non-ASCII output renders instead of the
CP437 mojibake (`ΓÇª`) a default OEM console would show; redirected output is
UTF-8 either way.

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
| `schema` | `schema` | describe the file: types, presence, ranges, distinct values |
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
| `--write <path>` | write results to `<path>` instead of stdout (format from its extension) |
| `--dry-run` | compute the mutation, print the result, touch nothing |
| `--sample <n>` | rows `schema` reads before it stops (default 20000) |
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

## Serving over HTTP: `serve`

`serve` is a third front door: one process hosts a static site **and**
answers the same JSON protocol as `--stdio` over `POST /query` — the
backend for an offline, single-user app with no Node and no daemon.

```bash
cd examples/mosql-file/serve-app     # a complete notes app: UI + data file
mosql-file serve --static .          # http://127.0.0.1:8787/
```

```bash
$ curl -s localhost:8787/health
{"ok":true,"service":"mosql-file"}

$ curl -s localhost:8787/query -H 'content-type: application/json' \
    -d '{"id":1,"file":"notes.ndjson","op":"count","query":{}}'
{"id":1,"ok":true,"data":4}
```

* **`POST /query`** — any of the 15 ops above, request body = one `--stdio`
  request (`file` or `db`+`collection` targeting), CORS `*`.
* **`GET|HEAD /health`** — liveness probe.
* **`GET|POST|PUT|PATCH|DELETE /api/v1/{collection}[/{id}]`** —
  Feathers/uflite-style REST (find · get · create · update · patch · remove)
  over the same engine: flat `field[$op]` query params, real status codes,
  Feathers error envelope. Drop-in for a uflite service client. `--paginate`
  (and `--paginate-max`) switch find to Feathers `{total,limit,skip,data}`
  page objects.
* **`GET|HEAD /dashboard`** — the built-in table UI, compiled into the binary.
* **`GET|HEAD /…`** — static files from `--static`: percent-decoded,
  `..`-rejected, symlink-jailed, `/dir` → `index.html`.
* **`--target <name>`** — serve the same `POST /query` + `/api/v1` routes
  from a serverless DB (Turso · Neon · D1 · PlanetScale · Layerbase)
  instead of a local file; the connection comes from
  `./mosql-targets.json`. Needs a `--features remote` build — release
  binaries ship it. See [`docs/serve-usage.md`](docs/serve-usage.md#target-mode-serve-a-serverless-db).
* Loopback by default (`--addr 127.0.0.1:8787`), IPv4 literal, no TLS,
  sequential accept, bodies ≤ 1 MB — a local single-user tool, not an
  internet-facing server.

Full protocol, op table and curl tour:
[`docs/serve-usage.md`](docs/serve-usage.md). Runnable example:
[`examples/mosql-file/serve-app`](../examples/mosql-file/serve-app/).

---

## File formats

| Format | Read | Write | `_id` |
| --- | --- | --- | --- |
| `.ndjson` / `.jsonl` | one object per line | one object per line | auto (24-hex) |
| `.json` | array, or a single object (wrapped) | array | auto (24-hex) |
| `.csv` | RFC-4180 (quoted commas, `""`, embedded newlines) | RFC-4180, header auto-expands for new fields | only if `_id` column exists or `--auto-id` |
| `.tsv` | same, tab-separated | same | same as CSV |
| `.txt` | split on `-d <char>` or whitespace → `$0` (raw line), `$1`, `$2`, … | re-joined from `$0` | never |

TXT is positional, so a mutated TXT collection can only be re-written from
rows that were read out of it. Inserting documents with named fields into a
`.txt` target is refused rather than written as empty lines; use ndjson, json,
csv or tsv for data with field names.

CSV/TSV/TXT cells are type-coerced on read: `1` → number, `true`/`false` → bool,
empty/null → `null`; pass `--raw` to keep everything as strings.

A UTF-8 BOM at the start of a file is stripped before the header row is read, so
`id` is `id` and not `<BOM>id` — a BOM never becomes part of the first column's
name or its first value. (Encoding on write does not add one.)

Writes are atomic: data goes to `<path>.tmp.<pid>`, is flushed, then renamed over
the target (with a remove-and-retry fallback for Windows). `--dry-run` skips the
write entirely. `insert` into an existing `ndjson`/`csv`/`tsv` skips this path
and appends instead — see [Guarantees & limits](#guarantees--limits).

### Converting between formats

`--write <path>` sends the result of any read command to a file, choosing the
format from that file's extension. It is the one-step form of `--out` + a shell
redirect, and it is atomic:

```bash
# NDJSON in, CSV out, no shell redirect
mosql-file dump.ndjson find '{"paid":true}' --write paid.csv

# CSV in, NDJSON out
mosql-file sales.csv find '{"region":"APAC"}' --write apac.ndjson
```

The extension must be one of the five formats; an extensionless path is refused
rather than guessed. Combining `--write out.csv` with a conflicting `--out ndjson`
is an error rather than a silent mismatch.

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

`$match $project $group $sort $skip $limit $unwind $count $lookup`

* `$project`: include (`1`/`true`), exclude (`0`/`false`), rename (`"$other"`) and
  computed expressions — `$concat $toLower $toUpper $add $subtract $multiply
  $divide $mod $cond $ifNull`.
* `$group`: `_id` may be `null`, `"$field"` or a composite object;
  accumulators `$sum $avg $min $max $count $first $last $push $addToSet`.
* `$sort`: `1 | -1 | "asc" | "desc"`, multi-key.
* `$unwind`: `"$tags"` or `{path, preserveNullAndEmptyArrays, includeArrayIndex}`.
* `$lookup`: `{from, localField, foreignField, as}` — the equality form, joining
  another collection in the same `--db` directory. The foreign side is indexed
  once, so the join is O(n+m) rather than a scan per document:

  ```bash
  mosql-file --db ./shop orders aggregate \
    '[{"$lookup":{"from":"users","localField":"user","foreignField":"_id","as":"buyer"}}]'
  ```

  The `let`/`pipeline` sub-lookup form is not implemented and is rejected by
  name rather than silently returning an empty array. `$lookup` needs a `--db`
  directory (a single-file target has no collection to read).

---

## Headerless files and positional fields

A `.txt` file has no column names, so mosql-file gives every row positional keys:

| key | value |
| --- | --- |
| `$0` | the entire raw line, as written |
| `$1`, `$2`, … | the cells, split on `-d <char>` (default: whitespace) |

```
$ cat access.txt
2026-12-05 ERROR 503 /api/checkout
2026-12-05 INFO  200 /api/health

$ mosql-file access.txt find '{"$2":"ERROR"}'
{"$0":"2026-12-05 ERROR 503 /api/checkout","$1":"2026-12-05","$2":"ERROR","$3":503,"$4":"/api/checkout"}
```

Cells are type-coerced on read (`503` → number, `true`/`false` → bool, empty →
`null`); pass `--raw` to keep them as strings. Because `-d` takes a single
character, colon- and pipe-separated exports (`/etc/passwd`, ledger dumps) work
with `-d ':'` or `-d '|'`.

A file whose name has no extension — `.env`, `Makefile`, `/etc/passwd` — cannot
infer a format from its name, so name it explicitly:

```sh
mosql-file .env --format txt -d '=' find '{"$1":"MAX_RETRIES"}'
```

(`.env` is a dotfile, not an extension: the leading dot is part of the name.) Because `$1`, `$2` are ordinary
document keys, the filter operators, `--select`, `--sort`, `$set`, and `$unset`
all work on them without any special syntax. The same applies to CSV/TSV read
with `--no-header`.

### `$$n` in expressions

Inside an *expression* (an aggregation stage, or a computed `$project`), a single
leading `$` means "field reference" and is stripped before the lookup — `"$3"`
becomes the path `3`, which is not a key. To address a positional column there,
double the dollar:

```
$ mosql-file access.txt aggregate \
    '[{"$group":{"_id":"$$3","count":{"$count":1}}},{"$sort":{"_id":1}}]'
{"_id":200,"count":1}
{"_id":503,"count":1}
```

`"$$1"` is the date column and `"$$0"` is the raw line. In a *filter* the
quoting is literal, so `{"$3":{"$gte":500}}` is correct — no doubling needed.

### Writing back to `.txt`

`$0` and `$1..$n` are two views of one row, so a mutation has to keep them in
step. An update that changes a cell rebuilds `$0` from the cells; a row nobody
touched keeps its original line byte-for-byte (including spacing that would not
survive a re-split).

When a row is rebuilt, only the cell you edited is re-rendered — the others keep
their original spelling. This matters because a value cannot reproduce how it was
written: `250.00` reads as the number 250, and `007` as 7, so re-rendering every
cell would quietly reformat the row. Edit `$5` and `250.00` stays `250.00`.

TXT is positional, so a row can only be written back from cells that came out of
the file. Inserting documents with *named* fields into a `.txt` target is
refused rather than written as empty lines; use ndjson, json, csv or tsv for data
that has field names.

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

## Describing a file you did not create

The first question about any file you did not write is "what is in it?", and
`find --limit 1` only answers it for the first row. `schema` reads the file
once and reports, per top-level field: its type (with a `mixed(...)` breakdown
when the file disagrees with itself), how often the field appears, the numeric
range, the distinct string values, and a sample value.

```text
$ mosql-file stock.ndjson schema
4 rows
  name   string                always   "ACME" | "Anvil" | "Belt" | "Rocket"
  price  number                always   1.25 … 24
  stock  number                always   0 … 12
  tags   array                 75%      [1 items]
```

Fields are ordered by presence, so the ones that are always there come first.
`always` means at least 99.95% of rows; anything less shows its percentage.
Strings list every distinct value up to 25 (beyond that: `>25 distinct`),
numbers show `min … max`, everything else shows a sample value.

It is one streaming pass with memory proportional to field count — the rows
themselves are never held. By default it reads at most 20000 rows (`--sample
<n>` changes that), and the header says `(sampled)` when the file was longer.

For pipes, `--out json` (or `--stdio`) returns the same numbers as an object:

```text
$ mosql-file stock.ndjson schema --out json
{"rows":4,"sampled":false,"fields":[{"field":"name","type":"string","percent":100,
 "distinct":["ACME","Anvil","Belt","Rocket"],"sample":"\"Anvil\""}, ...]}
```

`schema` needs a file on disk; reading from stdin (`-`) is refused, because
there is nothing to come back to.

---

## Recipes: the three features added in 0.3.0

The append, `$lookup` and `--write` examples are exercised by CI against the
real binary on Linux, macOS and Windows — see the "Smoke test" step in
`.github/workflows/rust.yml`. The edge cases (the `--out` conflict message
below) are covered by unit tests rather than the smoke run.

### Appending instead of rewriting

`insert` adds records at end-of-file for `ndjson`, `csv` and `tsv`, instead of
reading and re-encoding the whole file. One insert into a 6 MB file measured
**3–5 ms**, against **150–294 ms** to rewrite it.

```bash
# a file that does not exist yet gets created, header and all
$ mosql-file users.ndjson insert '{"name":"Ann","age":30}'
{"insertedCount":1,"insertedIds":["6b1257d4255600018ceaea29"]}

$ mosql-file users.ndjson insert '[{"name":"Bob","age":41},{"name":"Cid","age":33}]'
{"insertedCount":2,"insertedIds":["...","..."]}

# present in both
$ mosql-file users.ndjson count '{}'
3
```

CSV appends reuse the on-disk header and never repeat it:

```bash
$ mosql-file sales.csv insert '{"city":"Pune","amount":899}'
$ head -2 sales.csv
city,amount
Pune,899
```

A file whose last line is missing its newline is repaired rather than corrupted:
appending to `{"a":1}` would otherwise weld two records into one line, which
parses as a single object and silently loses a row. `.json` (an array) and
`.txt` (positional) still rewrite, because a record cannot be appended to them.

**`_id` is not unique.** Checking for a duplicate needs a full scan — the exact
cost the append path removes. Use `update … --upsert` when you need
match-or-create:

```bash
$ mosql-file users.ndjson update '{"_id":"a1"}' '{"$set":{"name":"Zed"}}' --upsert
```

### Joining collections with `$lookup`

The equality form joins another collection in the same `--db` directory. The
foreign side is indexed once, so the join is O(n+m) rather than a scan per
document.

```bash
$ mosql-file --db ./shop customers insert '{"_id":"c1","name":"Alice","tier":"pro"}'
$ mosql-file --db ./shop orders    insert '{"customer":"c1","total":120}'
$ mosql-file --db ./shop orders    insert '{"customer":"c1","total":30}'

$ mosql-file --db ./shop orders aggregate '[
    {"$lookup":{"from":"customers","localField":"customer","foreignField":"_id","as":"buyer"}},
    {"$group":{"_id":"$buyer.0.name","orders":{"$sum":1},"revenue":{"$sum":"$total"}}}
  ]'
[{"_id":"Alice","orders":2,"revenue":150}]
```

Note `$buyer.0.name`: `as` always produces an **array** (as in MongoDB), and
dot paths index arrays numerically — a non-numeric segment on an array resolves
to `null`, not to "first element". `from` is a collection name, so this needs
`--db`; a single-file target reports that rather than returning an empty join. The `let`/`pipeline` sub-lookup form
is rejected by name — it is not implemented, and an empty array would be a lie.

### Converting formats with `--write`

The extension of the destination picks the format, and the write is atomic
(temp file + rename), so an interrupted conversion cannot leave a partial file.

```bash
$ mosql-file sales.csv find '{"amount":{"$gt":500}}' --write big.ndjson
$ mosql-file dump.ndjson find '{"paid":true}' --write paid.csv
```

It is the one-step form of `--out` plus a shell redirect. Asking for both is an
error rather than a silent mismatch:

```bash
$ mosql-file sales.csv find '{}' --out ndjson --write out.csv
mosql-file: --write 'out.csv' is csv but --out says ndjson: drop one of them
$ echo $?
2
```

An extensionless destination is refused instead of guessed, and a refused
`--write` leaves no file behind.

## Is the CLI faster than doing it in your language?

Fair question, and it depends on the workload. Benchmark:
[`bench/vs-native.mjs`](bench/vs-native.mjs), one self-contained script, same
question and same file for every contender, all answers cross-checked before
anything is timed.

```bash
MOSQL_FILE=/path/to/mosql-file node bench/vs-native.mjs 200000
```

GitHub `ubuntu-latest`, 200,000 rows / 8.3 MB, median of 5 runs:

| Workload | mosql-file | native Node | native Python |
| --- | --- | --- | --- |
| one cold `count {city:"Pune"}` | **26 ms** | 62 ms (stream) / 54 ms (bulk) | 226 ms |
| same query 20×, per query | **20 ms** (`--stdio`) | 51 ms (re-reads) | — |
| data already in a JS array | — | **2 ms** | — |
| 1,000 rows, one cold query | 3 ms | **0.3 ms** | — |

The first row is the case the CLI is for: a cold query over a file your process
never parsed. A compiled reader with a byte-level prefilter does in one pass what
`JSON.parse` does in two, so it wins by **2–9×** on the same bytes, and it wins
biggest against Python.

The last two rows are where the CLI loses, and they are the common cases in a
long-running app. If the records are already objects in memory, a CLI has to
serialize a request, start a process and re-read the file to answer a question
`rows.filter(...)` answers in 2 ms. Under ~1,000 rows even a JSON parse costs
less than a process spawn. Use the CLI to fetch or pre-aggregate, then answer
repeated questions from memory — `--stdio` keeps one process alive and removes
the spawn (20 ms vs 26 ms), but it cannot remove the file read.

### And against compiled languages?

Same question, same 8.3 MB / 200 k-row file, each language compiled and run with
its own optimiser flags (`go build`, `zig build-exe -O ReleaseFast`, `cc -O2`) —
`bench/vs-compiled.mjs`. Sources in `bench/native/`; each language is written
twice, naive and tuned.

| Contender | Time | What it does |
| --- | --- | --- |
| go tuned | **12 ms** | scans bytes for `"city"`, compares in place |
| rust | **13 ms** | same scanner as C, same scope, `rustc -O` |
| C | **15 ms** | hand-written scanner, never allocates (130 lines) |
| mosql-file `-O3` | 30 ms | **the same engine, built for speed instead of size** |
| zig tuned | 40 ms | `std.json.Scanner` tokens, no tree per line |
| **mosql-file** | **45 ms** | the shipped build: `opt-level="z"`, 280 KB |
| go | 195 ms | `encoding/json` into a struct per line |
| zig | 224 ms | `std.json.Value` tree per line |

Rust is not slower than C. At the same scope, `rust` and `c` are 13 and 15 ms —
a difference smaller than this runner's run-to-run noise (C measured 10 and
12 ms on earlier runs of the same commit). What looked like C beating Rust was
C beating *a different program*: `mosql-file` is a general engine compiled with
`opt-level="z"` to stay inside a 350 KB budget, so its time is the price of
that decision, not of the language. Building the identical source at
`opt-level=3` moves it from 45 ms to 30 ms — the size budget costs about a
third of the speed, which is a trade worth knowing and easy to measure.

Read the gaps, not the ranking. The spread **inside** one language (go 12 ms vs
195 ms; zig 40 ms vs 224 ms) is 5–16×, far larger than the spread between
languages. Both versions of each are ~40 lines of stdlib. What decides the
number is whether you build a document per row: the CLI and the tuned versions
scan and compare in place, the naive versions allocate a tree and throw it away.

So the honest summary is **the CLI is not faster than a well-written compiled
program — it is faster than the obvious one, and it is already written**. It
lands within noise of tuned Zig and 2.5–3× off tuned Go, Rust and C, while the
naive Go/Zig idiom it replaces is 4–5× slower than it. That is the trade: you write no
scanner, and you get CSV, `$group`, `$lookup`, `--sort` and error handling for
free.

One caution on the tuned rows, since they are the ones that make the CLI look
average: each was written by someone who already knew where the cost was, after
measuring the naive one — and `rust`/`c` reuse the same byte-offset shortcut. `count_tuned.go` also compares `"city":` by byte offset,
which holds for this corpus but not for `{"city" : "Pune"}` with a space,
or a nested object that happens to contain the same key. The CLI has to be right
about all of that; these 40-line programs do not. Comparing them is fair on
speed and generous to the native side on scope.

## Performance

Measured on a 1,000,000-row NDJSON file (66 MB), x86_64, warm page cache,
`bench/run.sh` (regenerate the corpus with `python3 bench/gen.py /tmp/mosql-bench 1000000`):

| Operation | Time | Peak RSS |
| --- | --- | --- |
| `find --limit 20` (early exit) | 0.21 s | 0.9 MB |
| `find-one` | 0.21 s | 0.9 MB |
| `count` with filter | 0.22 s | 0.9 MB |
| `count {}` (full scan) | 0.10 s | 0.9 MB |
| `distinct city` | 0.24 s | 0.9 MB |
| `aggregate $group` | 1.01 s | 0.9 MB |
| `$match` → `$count` | 0.21 s | 0.9 MB |
| `find --sort … --limit 5` (top-K) | 1.03 s | 2.4 MB |

### 2,000,000 rows, three independent runs

The table above is one 1 M-row NDJSON run. The numbers below are the CSV and
NDJSON paths on a 2 M-row corpus (235 MB), from `bench/gen.py`, measured on
GitHub's `ubuntu-latest` runners. Each cell is the **median of three whole runs**,
with the spread shown, because a shared runner is noisy: the same binary
measured 18 s and 31 s for the same nine queries on two runs.

| Query | Before | Median | Spread |
| --- | --- | --- | --- |
| csv `count {}` | 1681 ms | **200 ms** | 167–273 |
| csv `count {city:"Pune"}` | 812 ms | **639 ms** | 468–861 |
| csv `find-one {id:500}` | 471 ms | **3 ms** | 3–4 |
| csv `find-one {amount:{$gt:899.99}}` | 216 ms | **157 ms** | 117–219 |
| csv `$group` by city | 2134 ms | **1684 ms** | 1338–2295 |
| csv `count {id:{$lt:1000}}` | 576 ms | **460 ms** | 335–631 |
| ndjson `count {}` | 221 ms | **178 ms** | 144–204 |
| ndjson `count {city:"Pune"}` | 435 ms | **385 ms** | 308–488 |
| ndjson `$group` by city | 2075 ms | **1845 ms** | 1418–2452 |

Two are worth calling out. `count {}` on CSV is **8.4x** faster because counting
records only needs to know where records end, so the byte counter never builds a
cell, an object, or a `Val` (`count_delimited`). `find-one` on a unique column
is **157x** faster because it now stops at the match instead of reading to EOF.

The rest are 1.1–1.4x. That is the honest picture: a full filtered scan or a
`$group` is dominated by the work every matching row requires, and no amount of
stopping early changes a scan that has to touch every row. Where a target
number was not met, it is stated rather than rounded up — `$group` at 1684 ms
against a 250–450 ms goal is 3.7x over, and that gap is the parser and the
hash-map insert per row, not scheduling.

Filters get the same answers as before but usually never parse the documents:
the query is compiled into a **prefilter** of literal needles (field names and
string values), which is tested against raw line bytes in 256 KB windows with an
SSE2-anchored search. Only lines that can match are framed and decoded — for
`{"city":"Pune"}` that is 125 k of 1 M rows.

Five design choices produce these numbers:

* **Streaming / windowed scans.** Flat formats are read in large buffers and fed
  straight into a callback; a document exists only while it is being matched.
  Memory is O(1) in rows instead of ~14× the file size.
* **Query prefilter.** Impossible lines are rejected on bytes alone, before any
  JSON work. It is one-sided by construction: a false positive only costs a
  parse, and a differential test (`prefilter::tests::never_changes_results`)
  pins that a rejected line never matches.
* **Early exit.** Without `--sort`/`--distinct`, `find`/`find-one`/`count` stop
  decoding as soon as the requested window is full.
* **Flat, arena-backed documents.** Objects are a flat `Vec` of pairs (not a
  tree map: linear beats B-tree search at 4–8 fields), and a whole document's
  strings come out of one bump allocation instead of one heap block per field.
  On this allocator a small `malloc` costs ~100 ns, so that is the difference
  between 1.8 µs and 0.6 µs per parsed row.
* **Bounded top-K.** `--sort` together with `--limit` keeps a `k`-element heap
  instead of sorting the table, so `--sort … --limit 5` costs 2.4 MB, not 1.6 GB.

`count {}` skips decoding entirely (one pass over line bytes). A full parse is
~0.6 µs per row; `sort` *without* a limit still has to hold every row (O(n)
memory) — that is inherent to sorting. `$group` is the slowest path because it
evaluates the group key and accumulators per row in addition to parsing.

### CSV/TSV scans

Delimited files get two more shortcuts, because on those formats the row split
itself is the whole cost of a scan:

* **Quote-free split.** A line with no `"` in it needs no RFC-4180 state
  machine, so it is split directly. A differential test
  (`columns_tests::plain_splitter_agrees_with_rfc4180`) pins the two readers
  together, including CRLF and the lone-CR case the shortcut declines.
* **Column projection.** The query's field names are resolved to column indices
  once, after the header, and a row is judged by walking delimiters only as far
  as the last column it needs — the rest of the line is never split, and no
  document is built for a row that cannot match.

Simulating both algorithms on 2,000,000 rows / 55 MB (`{city:"Chennai"}`, one
of four columns) gives:

| Row pipeline | Time |
| --- | --- |
| per-char quote state machine, object built per row | 1097 ms |
| split every cell, scratch document | 626 ms |
| **split only up to the queried column** | **136 ms** |

so the end-to-end change is **~8×** over the previous delimited scan. The
projection is exact rather than approximate: anything it cannot judge from the
raw text (a quoted line, a lone CR, a row too short to tell an absent field from
a null one) falls back to the full split, and a differential test pins the
projected result to the unprojected one for every query shape.

## Scope: what v1 deliberately does not do

These were considered and are **out of scope for v1** — the engine, CLI and
`--stdio` modes are unaffected, and nothing here is a stub in the code:

* **No auth token or REST-route sugar on `serve`.** The HTTP server itself
  shipped (see [Serving over HTTP](#serving-over-http-serve)): a
  single-threaded `accept` loop exactly as planned, `GET /health`,
  `POST /query`, static files from `--static`, request bodies capped at
  1 MB. What is deliberately *not* in it: `--token` bearer auth (loopback
  is the trust boundary), `POST /:collection/:op` REST sugar (one route
  covers every op), `GET /collections`, and TLS. Reverse-proxy it if it
  ever leaves the host.
* **No BSON, no S3.** Local paths and `-` (stdin) only — plus
  `serve --target` serverless DBs over HTTP (Turso/Neon/D1/PlanetScale/
  Layerbase) in `--features remote` builds.
* **No heavy regex engine.** `$regex` is the wildcard/anchored matcher in
  `pattern.rs`; `^ $ . * ? [...]` and the `i` option, nothing more.
* **No concurrent writers.** Two processes writing the same file last-write-wins.

## Architecture

```text
mosql-file/
├── Cargo.toml          0 dependencies + size-optimised profiles
├── tests/spec.rs       integration tests for every spec-mandated behaviour
├── src/
│   ├── main.rs         no_std entry point (C `main`, no Rust runtime shim)
│   ├── lib.rs          crate root (`#![no_std]`, `extern crate alloc`)
│   ├── cli.rs          argv grammar, flag parsing, dispatch, --help
│   ├── json.rs         `Val` + strict/relaxed parser + JS-style serializer
│   ├── pattern.rs      compact `$regex` matcher (anchors/wildcards/case)
│   ├── codec.rs        streaming reader + codecs + atomic writer + $group stream
│   ├── engine.rs       filters, `$expr`, projections, updates, `$group`, top-K
│   ├── store.rs        target resolution (--db vs file vs stdin) + executor
│   ├── stdio.rs        persistent JSON-RPC loop
│   ├── serve.rs        HTTP/1.1 server: POST /query, static files, /health
│   └── sys.rs          libc (unix) / kernel32 (windows) FFI, allocator, panic
├── bench/
│   ├── gen.py          deterministic 200k/1M-row corpus generator
│   ├── run.sh          times the common access patterns
│   ├── native/         the same query in Go, Zig and C (naive + tuned)
│   ├── vs-native.mjs   CLI vs the same query in Node/Python
│   └── vs-compiled.mjs CLI vs the same query compiled
└── scripts/
    ├── check-size.sh   verifies zero deps + < 350 KB (and runs the test suite)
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
* Writes are **fsynced** before they report success, and the directory entry
  is flushed after a rename, so a power cut cannot leave a half-written file:
  you get the old version or the new one, never a truncated one.
* A **torn final record** (a crash while appending) is skipped on read and
  rewritten away by the next insert; a bad line anywhere *else* still fails
  loudly with its line number. This applies to NDJSON — a CSV row cut in half
  is indistinguishable from a short row, so keep append targets NDJSON.
* `insert` appends rather than rewrites for `ndjson`, `csv` and `tsv`, so adding
  one row to a large file costs one `write` instead of a full read + rewrite.
  `.json` (an array) and `.txt` (positional) still rewrite, and `--dry-run`
  never touches the file.
* **`_id` is not unique.** The append path cannot check for an existing `_id`
  without reading the whole file, which is the cost it exists to avoid.
  Appending a document whose `_id` already exists succeeds and produces a
  duplicate, where MongoDB would return `E11000`. Use `update ... --upsert`
  when you need match-or-create semantics. This is the deliberate trade:
  *file tool, not database*.
* `$regex` is the wildcard subset above — no backreferences, alternation or
  character-class shorthands (`\d`, `\w`).
* Documents are held in `BTreeMap` (O(log n) lookups), so in-memory objects are
  alphabetical. Field order is carried separately (CSV/TSV header, or the key
  order discovered while decoding NDJSON/JSON) and is what the CLI, `--out
  json|csv|tsv` and the `--stdio` replies render — `--select a,b` also keeps the
  listed order.
* The CLI is single-process, single-threaded by design.
* `--sort` without `--limit` materialises the full result set; add `--limit` (or
  `$limit`) for bounded memory on large files.

### What the tests do and do not prove

The suite is 102 unit tests plus a handful of CLI integration tests. They run on
Ubuntu, macOS and Windows; the last full run was green on all three.

Where it is strong:

* **Differential tests against the slow path.** The delimiter splitter, the
  record counter and the column projection are each checked against an
  independent RFC-4180 reader on the same 13-odd awkward bodies: quoted
  newlines, escaped quotes, CRLF, blank lines, a whitespace-only line, an empty
  file, and a final line with no trailing newline. `scripts/sim/csv.test.mjs`
  holds JavaScript mirrors of the same routines so the *algorithm* can be
  exercised without a Rust toolchain.
* **"Never changes the answer" properties.** `find`/`find-one`/`count` results
  are compared with and without the prefilter, with and without the projection,
  and with 25 skip/limit combinations. These are the tests that pay for
  themselves — every real bug in this session was found by one of them.
* **Lint for the CI mistakes that actually happened**, in `scripts/lint.py`: a
  workflow `if:` that references `matrix`, a `#[test]` that takes arguments, a
  module that is not declared, and a `cap` used with no `max_rows` in scope.

Where it is weak, stated plainly:

* **No property/fuzz testing.** Everything is example-based. The hangs and the
  short-page bug were all found by specific bodies someone thought to write; a
  random byte generator over the delimited readers would have found the
  unterminated-last-line hang on its own.
* **No concurrency or crash-safety tests.** Atomic writes are asserted by
  inspection, not by killing the process mid-write.
* **Timing is not tested.** The benchmarks are measured out of tree, so a
  regression in throughput is invisible to `cargo test`.
* **The 2 M-row corpus is not in CI by default** — it is 235 MB and runs only on
  dispatch. A speed regression therefore ships silently until someone runs the
  benchmark.
* **Format coverage is finite.** CSV/TSV, NDJSON, JSON array and text are
  covered; there is no cross-format equivalence harness that replays one logical
  corpus through all of them and compares every query result — which is the test
  that would best pin "same answers everywhere".

---

## License

ISC — same as `mosql`.
