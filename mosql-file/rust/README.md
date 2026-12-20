# mosql-file

**Zero-dependency Rust companion CLI & flat-file driver for [`mosql`](..).**

`mosql-file` speaks the MongoDB query language — filters, CRUD, update
modifiers and aggregation pipelines — directly against flat files: `.ndjson`,
`.jsonl`, `.json`, `.csv`, `.tsv` and `.txt`. One static binary, no crates, no
runtime — plus an optional built-in HTTP server (`serve`) that hosts a static
site and the same query API for offline, single-user apps.

```text
$ mosql-file --db ./shop users insert '{"name":"Ann","age":30}'
{"insertedCount":1,"insertedIds":["6b1257d4255600018ceaea29"]}

$ mosql-file --db ./shop users find '{age:{$gte:18}}' 'name,age' --sort '{age:-1}'
[{"name":"Ann","age":30}]

$ mosql-file --db ./shop users aggregate '[{"$group":{"_id":null,"avg":{"$avg":"$age"}}}]'
[{"_id":null,"avg":30}]
```

## Contents

- [Install](#install)
- [Minimal sample app](#minimal-sample-app)
- [Choosing a target](#choosing-a-target)
- [File formats](#file-formats)
- [Commands](#commands)
- [Flags](#flags)
- [Query language](#query-language)
- [Updates and upserts](#updates-and-upserts)
- [Aggregation](#aggregation)
- [CSV, TSV and TXT](#csv-tsv-and-txt)
- [Inspecting files with schema](#inspecting-files-with-schema)
- [Format conversion](#format-conversion)
- [Driving from a program](#driving-from-a-program)
- [Serving over HTTP](#serving-over-http)
- [Guarantees and limits](#guarantees-and-limits)
- [Performance](#performance)
- [Examples in this repo](#examples-in-this-repo)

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

Every published binary is checked against the 350 KB budget per target
during the build (see `.github/workflows/release.yml`). The macOS builds
are unsigned, so
Gatekeeper needs `xattr -d com.apple.quarantine mosql-file` before the first
run.

Build from source:

```bash
cd mosql-file
cargo build --release          # 298,048 B on x86_64-linux (serve + REST in)
cargo build --release --no-default-features  # 249,744 B — minimal CLI + stdio
scripts/check-size.sh          # enforces zero deps + < 350 KB
cargo test                     # unit suite
cargo t                        # + 32 integration tests
```

(`cargo t` is the alias for `cargo test --features std-panic`: integration
tests link `std`, so the crate's own panic handler is compiled out of test
builds only. Release builds never enable it. Size rationale and the deeper
build notes live in [`docs/internals.md`](docs/internals.md).)

On Windows the console is switched to UTF-8 while a command runs (and put back
afterwards), so `…` and other non-ASCII output renders instead of CP437
mojibake; redirected output is UTF-8 either way.

---

## Minimal sample app

A complete end-to-end session — a task tracker, from empty directory to
queries, to a program, to a browser. Copy-paste the whole block:

```bash
# 1. install (~240 KB, no dependencies)
curl -fsSL -o mosql-file \
  https://github.com/kethan/mosql/releases/latest/download/mosql-file-linux-x86_64-static
chmod +x mosql-file

# 2. the data file IS the database — no server, no init, no migrations
./mosql-file tasks.ndjson insert '[
  {"title":"write docs",  "tag":"work", "done":false, "prio":2},
  {"title":"buy milk",    "tag":"home", "done":true,  "prio":1},
  {"title":"ship release","tag":"work", "done":false, "prio":3}
]'
# {"insertedCount":3,"insertedIds":["…","…","…"]}

# 3. query it — MongoDB filter syntax, relaxed JSON is fine in shell quotes
./mosql-file tasks.ndjson find '{done:false, prio:{$gte:2}}' 'title,prio' --sort '{prio:-1}'
# [{"title":"ship release","prio":3},{"title":"write docs","prio":2}]

# 4. change it (all matches; use update-one for the first)
./mosql-file tasks.ndjson update '{"title":"buy milk"}' '{"$set":{"done":false}}'
# {"matchedCount":1,"modifiedCount":1}

# 5. aggregate it
./mosql-file tasks.ndjson aggregate '[{"$group":{"_id":"$tag","tasks":{"$sum":1}}}]'
# [{"_id":"work","tasks":2},{"_id":"home","tasks":1}]

# 6. inspect a file you did not create
./mosql-file tasks.ndjson schema

# 7. put it in a browser — dashboard + JSON API, still one binary
./mosql-file serve --static .
# → http://127.0.0.1:8787/        (browse, filter, edit rows)
# → http://127.0.0.1:8787/health
```

The same data from a program — one long-lived process, no per-query spawn
(this is the whole client; no dependencies beyond Node builtins):

```js
// app.mjs — node app.mjs
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";

const proc = spawn("mosql-file", ["--stdio"]);
const rl = createInterface({ input: proc.stdout });
const pending = new Map();
rl.on("line", (line) => {
  const msg = JSON.parse(line);
  pending.get(msg.id)?.(msg);       // {"id":1,"ok":true,"data":[…]}
  pending.delete(msg.id);
});

let nextId = 0;
const call = (req) => new Promise((resolve) => {
  const id = ++nextId;
  pending.set(id, resolve);
  proc.stdin.write(JSON.stringify({ id, ...req }) + "\n");
});

const open = await call({
  file: "tasks.ndjson", op: "find",
  query: { done: false }, sort: { prio: -1 }, limit: 5,
});
console.log(open.ok ? open.data : open.error);

const added = await call({
  file: "tasks.ndjson", op: "insert",
  doc: { title: "water plants", tag: "home", done: false, prio: 1 },
});
console.log(added.data);            // {"insertedCount":1,"insertedIds":["…"]}

proc.kill();
```

For a finished browser app on the same API — notes UI, footer counts as live
queries, `curl` tour — run
[`examples/mosql-file/serve-app`](../examples/mosql-file/serve-app/):

```bash
cd ../examples/mosql-file/serve-app
/path/to/mosql-file serve --static .
# open http://127.0.0.1:8787/
```

---

## Choosing a target

Every command reads one of three targets:

```text
mosql-file <file | -> <command> [args...] [flags...] # one file, or stdin
mosql-file --db <dir> <collection> <command> … # a directory of collections
mosql-file --db <dir> collections                   # list them
mosql-file --db <dir> drop <collection>             # (or: <collection> drop)
mosql-file --stdio                                  # persistent JSON-RPC
mosql-file serve [--addr ip:port] [--static dir] [--target name] [--paginate n]
```

* **A file** — `users.ndjson`, `sales.csv`, `log.txt`. The format comes from
  the extension (override with `--in`, or `--format` for extensionless names).
* **`--db <dir>`** — every `<collection>.<ext>` file in `<dir>` is a
  collection. Reads resolve in order
  `ndjson → csv → tsv → json → txt`; writes create `<dir>` and
  `<collection>.ndjson` (unless `--format csv|tsv|json|txt` says otherwise).
* **`-` (stdin)** — the table is piped in:
  `cat users.csv | mosql-file - --format csv count '{}'`.

Every JSON argument accepts **relaxed JSON** — unquoted keys, single quotes,
trailing commas, `//` or `#` comments — so shell quoting never fights you:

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
| `.txt` | split on `-d <char>` or whitespace → `$0` (raw line), `$1`, `$2`, … | re-joined from `$0` | never |

* CSV/TSV/TXT cells are type-coerced on read: `1` → number, `true`/`false` →
  bool, empty → `null`; `--raw` keeps everything as strings.
* A UTF-8 BOM is stripped before the header is read, so `id` is `id` and not
  `<BOM>id`. Writes never add one.
* Writes are atomic: data goes to `<path>.tmp.<pid>`, is flushed, then renamed
  over the target. `--dry-run` computes the result and touches nothing.
* `insert` into an existing `ndjson`/`csv`/`tsv` **appends** instead of
  rewriting — one row into a 6 MB file measures 3–5 ms against 150–294 ms for
  a full rewrite. A final line missing its newline is repaired, not corrupted.
  `.json` (an array) and `.txt` (positional) still rewrite.
* TXT is positional, so inserting documents with *named* fields into a `.txt`
  target is refused rather than written as empty lines — see
  [CSV, TSV and TXT](#csv-tsv-and-txt).

---

## Commands

| Command | Signature | Notes |
| --- | --- | --- |
| `find` | `find [query] [select]` | `select` may be JSON or `a,b` |
| `find-one` | `find-one [query] [select]` | `null` when nothing matches |
| `count` | `count [query]` | respects `--skip/--limit`; `--distinct` dedupes |
| `distinct` | `distinct <field> [query]` | arrays are flattened |
| `insert` | `insert <doc_or_array>` | also `insert-one`, `insert-many`; `_id` auto-generated |
| `update` | `update <query> <update>` | all matches |
| `update-one` | `update-one <query> <update>` | first match |
| `delete` | `delete <query>` | refuses `{}` without `--allow-delete-all` |
| `delete-one` | `delete-one <query>` | same guard |
| `aggregate` | `aggregate <pipeline>` | array of stages |
| `schema` | `schema` | describe the file: types, presence, ranges, distincts |
| `collections` | `--db <dir> collections` | JSON array of names |
| `drop` | `--db <dir> drop <collection>` | prints `{"dropped":true}` |
| `serve` | `serve [flags]` | HTTP server — see [Serving over HTTP](#serving-over-http) |

---

## Flags

| Flag | Meaning |
| --- | --- |
| `--db <dir>` | database directory |
| `--select <json\|a,b>` | projection, e.g. `'{"a":1,"b":0}'` or `name,age` |
| `--sort <json>` | `{"age":-1}` / `{"age":"desc"}` / `[["age",-1]]` |
| `--skip <n>` `--limit <n>` | windowing (after sorting, after `--distinct` dedupe) |
| `--distinct` | dedupe `find`/`find-one` results (before `--skip/--limit`), count unique docs |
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
| `--stdio` | persistent JSON-RPC mode — see [Driving from a program](#driving-from-a-program) |
| `--addr` `--static` `--paginate` `--paginate-max` | `serve` options |
| `--target <name>` | `serve` from a serverless DB (release binaries ship the `remote` feature) |

---

## Query language

* **Comparison** `$eq $ne $gt $gte $lt $lte $in $nin $exists $type $size`,
  plus `$regex`/`$options`, `$elemMatch`, `$all`, `$not`.
* **Logical** `$and $or $nor $not`.
* **Dot notation** for nested objects and array indexes:
  `{"user.address.city":"Chennai"}`, `{"items.0.price":{"$lt":10}}`.
* **Field-to-field** comparisons through `$expr`:
  `{"$expr":{"$gt":["$spent","$budget"]}}` (`$eq $ne $gt $gte $lt $lte`,
  `$and $or $not`).
* **`$regex`** is a compact wildcard matcher, not an NFA: `^`/`$` anchors, `.`,
  `*`, `?`, `+`, `[a-z]`, `[^0-9]`, escapes, and `i` for case-insensitive.
  That is ~60 lines of code and keeps the binary small; anything fancier would
  need a regex engine, which this tool deliberately does not carry (no
  backreferences, alternation or `\d`/`\w` shorthands).

Examples:

```bash
mosql-file users.ndjson find '{"tags":"vip","age":{"$in":[20,30]}}'
mosql-file users.ndjson find '{"$or":[{"city":"Chennai"},{"city":"Pune"}]}' --limit 5
mosql-file users.ndjson find '{"$expr":{"$gt":["$spent","$budget"]}}'
mosql-file users.ndjson find '{"email":{"$regex":"^a.*@example","$options":"i"}}'
```

---

## Updates and upserts

Modifiers: `$set $unset $inc $mul $min $max $rename $push $pull $addToSet`,
with `$each`, `$position` and `$slice` inside `$push`.

```bash
# bump a counter, add to a list, rename a field — one call
mosql-file users.ndjson update '{"_id":"u1"}' '{
  "$inc": {"loginCount": 1},
  "$push": {"tags": {"$each": ["beta", "vip"], "$slice": -5}},
  "$rename": {"mail": "email"}
}'

# see what would change without touching the file
mosql-file users.ndjson update '{age:{$lt:18}}' '{"$set":{"group":"minor"}}' --dry-run

# return the affected documents, not just counts
mosql-file users.ndjson update '{done:false}' '{"$set":{"done:true}}' --returning title,done
```

**Match-or-create** with `--upsert`: when nothing matches, the new document is
built from the query's equality predicates plus the update document (an
`$inc` starts from zero):

```bash
mosql-file users.ndjson update '{"_id":"a1"}' '{"$set":{"name":"Zed"},"$inc":{"visits":1}}' --upsert
```

`delete` with an empty `{}` query exits non-zero unless `--allow-delete-all`
is given — a reflex guard against dropping a whole file by accident.

---

## Aggregation

Stages: `$match $project $group $sort $skip $limit $unwind $count $lookup`.

* **`$project`** — include (`1`/`true`), exclude (`0`/`false`), rename
  (`"$other"`) and computed expressions: `$concat $toLower $toUpper $add
  $subtract $multiply $divide $mod $cond $ifNull`.
* **`$group`** — `_id` may be `null`, `"$field"` or a composite object;
  accumulators `$sum $avg $min $max $count $first $last $push $addToSet`.
* **`$sort`** — `1 | -1 | "asc" | "desc"`, multi-key.
* **`$unwind`** — `"$tags"` or `{path, preserveNullAndEmptyArrays,
  includeArrayIndex}`.
* **`$lookup`** — the equality form, joining another collection in the same
  `--db` directory:

  ```bash
  mosql-file --db ./shop orders aggregate '[
      {"$lookup":{"from":"users","localField":"user","foreignField":"_id","as":"buyer"}},
      {"$group":{"_id":"$buyer.0.name","orders":{"$sum":1},"revenue":{"$sum":"$total"}}}
    ]'
  ```

  The foreign side is indexed once, so the join is O(n+m) rather than a scan
  per document. `as` always produces an **array** (as in MongoDB) — hence
  `$buyer.0.name`. `from` is a collection name, so `$lookup` needs a `--db`
  directory; a single-file target reports that rather than returning an empty
  join. The `let`/`pipeline` sub-lookup form is rejected by name — it is not
  implemented, and an empty array would be a lie.

A full pipeline in one call:

```bash
mosql-file sales.ndjson aggregate '[
  {"$match": {"region": "APAC"}},
  {"$group": {"_id": "$city", "total": {"$sum": "$amount"}}},
  {"$sort": {"total": -1}},
  {"$limit": 5}
]'
```

---

## CSV, TSV and TXT

Delimited files behave like any other collection — with three specifics.

**Headerless rows** (`--no-header`, and always for `.txt`) get positional
keys: `$0` is the entire raw line, `$1`, `$2`, … are the cells:

```text
$ cat access.txt
2026-12-05 ERROR 503 /api/checkout
2026-12-05 INFO  200 /api/health

$ mosql-file access.txt find '{"$2":"ERROR"}'
{"$0":"2026-12-05 ERROR 503 /api/checkout","$1":"2026-12-05","$2":"ERROR","$3":503,"$4":"/api/checkout"}
```

`-d` takes a single character, so colon- and pipe-separated exports work too
(`-d ':'` for `/etc/passwd`, `-d '|'` for ledgers). A file with no extension
at all (`.env`, `Makefile`) gets the format from `--format`:

```bash
mosql-file .env --format txt -d '=' find '{"$1":"MAX_RETRIES"}'
```

**`$$n` inside expressions.** In an aggregation stage or computed `$project`,
a single leading `$` means "field reference" and is stripped first — so a
positional column needs a doubled dollar:

```bash
mosql-file access.txt aggregate \
  '[{"$group":{"_id":"$$3","count":{"$count":1}}},{"$sort":{"_id":1}}]'
# {"_id":200,"count":1}  {"_id":503,"count":1}
```

In a *filter* the quoting is literal, so `{"$3":{"$gte":500}}` is correct — no
doubling needed. `$1`, `$2` are ordinary document keys everywhere else:
`--select`, `--sort`, `$set` and `$unset` work on them unchanged.

**Writing back.** An update that changes a cell rebuilds `$0` from the cells;
a row nobody touched keeps its original line byte-for-byte (including spacing
that would not survive a re-split). When a row *is* rebuilt, only the edited
cell is re-rendered — the others keep their original spelling, so `250.00`
stays `250.00` instead of collapsing to `250`.

---

## Inspecting files with schema

The first question about any file you did not write is "what is in it?".
`schema` reads the file once and reports, per top-level field: its type (with
a `mixed(...)` breakdown when the file disagrees with itself), how often the
field appears, the numeric range, the distinct string values, and a sample.

```text
$ mosql-file stock.ndjson schema
4 rows
  name   string                always   "ACME" | "Anvil" | "Belt" | "Rocket"
  price  number                always   1.25 … 24
  stock  number                always   0 … 12
  tags   array                 75%      [1 items]
```

Fields are ordered by presence (`always` = at least 99.95% of rows).
Strings list every distinct value up to 25 (beyond that: `>25 distinct`),
numbers show `min … max`, everything else shows a sample value. One streaming
pass, memory proportional to field count; by default it reads at most 20000
rows (`--sample <n>` changes that, the header then says `(sampled)`).

For pipes, `--out json` returns the same numbers as an object:

```bash
mosql-file stock.ndjson schema --out json
# {"rows":4,"sampled":false,"fields":[{"field":"name","type":"string",…}, …]}
```

`schema` needs a file on disk; reading from stdin (`-`) is refused, because
there is nothing to come back to.

---

## Format conversion

`--write <path>` sends the result of any read command to a file, choosing the
format from that file's extension — the one-step form of `--out` plus a shell
redirect, and atomic (temp file + rename), so an interrupted conversion cannot
leave a partial file:

```bash
# NDJSON in, CSV out, no shell redirect
mosql-file dump.ndjson find '{"paid":true}' --write paid.csv

# CSV in, NDJSON out
mosql-file sales.csv find '{"region":"APAC"}' --write apac.ndjson
```

The extension must be one of the five formats; an extensionless path is
refused rather than guessed. Combining `--write out.csv` with a conflicting
`--out ndjson` is an error rather than a silent mismatch:

```text
$ mosql-file sales.csv find '{}' --out ndjson --write out.csv
mosql-file: --write 'out.csv' is csv but --out says ndjson: drop one of them
$ echo $?
2
```

A refused `--write` leaves no file behind.

---

## Driving from a program

One JSON command per line in, one JSON response per line out — ideal for
driving the file driver from Node, Python or any other `mosql` process
without spawning a CLI per query (the difference between ~3 ms and ~30 ms for
small reads on Linux).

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

`"file": "./users.csv"` works instead of `"db"` + `"collection"`. Accepted
keys: `id`, `db`, `collection`, `file`, `op`, `query`, `update`, `doc`,
`docs`, `pipeline`, `field`, `select`, `sort`, `skip`, `limit`, `distinct`,
`upsert`, `allowDeleteAll`, `returning`, `noId`, `autoId`, `raw`,
`noHeader`, `delimiter`, `format`, `dryRun`.

Example session — two requests piped in, two responses piped out:

```bash
printf '%s\n' \
 '{"id":1,"db":"./shop","collection":"sales","op":"insert","docs":[{"region":"east","amount":10},{"region":"east","amount":25}]}' \
 '{"id":2,"db":"./shop","collection":"sales","op":"aggregate","pipeline":[{"$group":{"_id":"$region","total":{"$sum":"$amount"}}}]}' \
 | mosql-file --stdio
```

The ops are exactly the [Commands](#commands) table plus `insert-one`,
`insert-many`, `collections` and `drop`. A ready-made Node client (spawn +
readline, no dependencies) is
[`examples/mosql-file/client.mjs`](../examples/mosql-file/client.mjs); the
[Minimal sample app](#minimal-sample-app) shows the same protocol inline.
The HTTP server below speaks this identical protocol.

---

## Serving over HTTP

`serve` is a third front door: one process hosts a static site **and**
answers the same JSON protocol over `POST /query` — the backend for an
offline, single-user app with no Node and no daemon.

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

What it serves:

* **`POST /query`** — every op, request body = one `--stdio` request
  (`file` or `db`+`collection` targeting), CORS `*`.
* **`GET|HEAD /health`** — liveness probe.
* **`GET|POST|PUT|PATCH|DELETE /api/v1/{collection}[/{id}]`** —
  Feathers/uflite-style REST (find · get · create · update · patch · remove)
  over the same engine: flat `field[$op]` query params, real status codes,
  Feathers error envelope. Drop-in for a uflite service client:

  ```bash
  curl -s 'localhost:8787/api/v1/notes?$limit=10&$sort[createdAt]=-1'
  curl -s -X POST localhost:8787/api/v1/notes -d '{"title":"ship it"}'
  curl -s -X PATCH localhost:8787/api/v1/notes/<id> -d '{"done":true}'
  ```

  `--paginate <n>` (and `--paginate-max`) switch find to Feathers
  `{total,limit,skip,data}` page objects.
* **`GET|HEAD /dashboard`** — a built-in table UI compiled into the binary:
  browse, sort and filter any file, schema strip, row inspector, add & delete
  rows, auto-refresh. Also served at `/` when `--static` is unset.
* **`GET|HEAD /…`** — static files from `--static`: percent-decoded,
  `..`-rejected, symlink-jailed, `/dir` → `index.html`.
* **`--target <name>`** — serve the same `POST /query` + `/api/v1` routes
  from a serverless DB (Turso · Neon · D1 · PlanetScale · Layerbase) instead
  of a local file; the connection comes from `./mosql-targets.json` (keep it
  out of git, `chmod 600`). Release binaries ship the `remote` feature. The
  supported subset is `find · find-one · count · insert · update · delete`
  and their REST equivalents. See
  [`docs/serve-usage.md`](docs/serve-usage.md#target-mode-serve-a-serverless-db)
  and the runnable
  [`examples/mosql-file/serve-target`](../examples/mosql-file/serve-target/)
  (with an assertive `e2e-test.sh`).
* Loopback by default (`--addr 127.0.0.1:8787`), IPv4 literal, no TLS,
  sequential accept, bodies ≤ 1 MB — a local single-user tool, not an
  internet-facing server.

Full protocol, op table, REST query-param syntax and curl tour:
[`docs/serve-usage.md`](docs/serve-usage.md).

---

## Guarantees and limits

* Mutations are **atomic per file** and **fsynced** before they report
  success: a power cut leaves the old version or the new one, never a
  truncated one. Concurrent writers are not coordinated — two processes
  writing the same file last-write-wins.
* A **torn final record** (a crash while appending) is skipped on read and
  rewritten away by the next insert; a bad line anywhere *else* still fails
  loudly with its line number. Keep append targets NDJSON — a CSV row cut in
  half is indistinguishable from a short row.
* **`_id` is not unique.** The append path cannot check for an existing `_id`
  without reading the whole file, which is the cost it exists to avoid.
  Appending a duplicate `_id` succeeds, where MongoDB would return `E11000`.
  Use `update … --upsert` when you need match-or-create semantics. This is
  the deliberate trade: *file tool, not database*.
* `delete`/`delete-one` with `{}` require `--allow-delete-all`.
* `$regex` is the wildcard subset described in
  [Query language](#query-language) — no backreferences or alternation.
* Documents are held in `BTreeMap`, so in-memory objects are alphabetical;
  field order is carried separately (CSV/TSV header, or key order discovered
  while decoding) and is what the CLI and `--out json|csv|tsv` render.
* The CLI is single-process, single-threaded by design.
* `--sort` without `--limit` materialises the full result set; add `--limit`
  (or `$limit`) for bounded memory on large files.

---

## Performance

On a 1,000,000-row NDJSON file (66 MB), warm cache: `find --limit 20` in
**0.21 s**, `count` with a filter in **0.22 s**, both at **0.9 MB** peak RSS —
queries are compiled into a byte-level prefilter, so only lines that can match
are ever parsed. Delimited files add quote-free splitting and column
projection (~8× on filtered CSV scans), and `insert` appends instead of
rewriting.

The full tables (1 M and 2 M rows), the comparison against hand-written Go/C/Zig
scanners, and the design write-up are in
[`docs/internals.md`](docs/internals.md#performance).

---

## Examples in this repo

| Example | What it shows |
| --- | --- |
| [`examples/mosql-file.mjs`](../examples/mosql-file.mjs) | guided tour of every command from Node |
| [`examples/mosql-file/serve-app`](../examples/mosql-file/serve-app/) | complete browser notes app on `serve --static` + `api-tour.sh` |
| [`examples/mosql-file/rest-api.mjs`](../examples/mosql-file/rest-api.mjs) | a REST API in ~80 lines, backed by flat files, via `--stdio` |
| [`examples/mosql-file/client.mjs`](../examples/mosql-file/client.mjs) | dependency-free `--stdio` client for Node |
| [`examples/mosql-file/ingest-pipeline.mjs`](../examples/mosql-file/ingest-pipeline.mjs) | incremental CSV → NDJSON ingest (append is O(new rows)) |
| [`examples/mosql-file/serve-target`](../examples/mosql-file/serve-target/) | `serve --target` against a serverless DB, with `e2e-test.sh` |
| [`bench/`](bench/) | corpus generators and the benchmark scripts (see [internals](docs/internals.md)) |

---

## License

ISC — same as `mosql`.
