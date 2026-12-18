# mosql-file — Recreation Spec

**Goal:** this document is a self-contained specification for recreating
`mosql-file` from scratch — in another language, or by another agent — with
behavioural parity. It covers every externally visible surface: the CLI, the
file formats, the query/update/aggregation language, the stdio protocol, the
HTTP serve protocol (including the REST/Feathers dialect), and the
**remote `--target` option** (serverless-DB backends).

**Source of truth:** the working implementation in this repository
(`mosql-file/src/…`, ~19.8k LOC). Where this doc says "must", the behaviour
is observable and tested; where it says "free", any implementation choice is
fine. Line references drift — grep the quoted identifiers instead.

**Version this describes:** mosql-file 0.8.0 (feature set as of PR #26).

---

## 1. What mosql-file is

A single static binary that queries JSON/CSV/TSV/TXT files with a
MongoDB-flavoured syntax, embeddable in Node/Bun, scriptable over stdio JSON
RPC, servable over HTTP with a Feathers/LoopBack REST dialect — and (the
`remote` feature) able to front five serverless SQL databases with the same
Mongo-shaped commands.

Five surfaces, one engine:

| Surface | Entry | Typical use |
|---|---|---|
| CLI | `mosql-file <target> <command> [args] [flags]` | shell pipelines, docs, batch jobs |
| stdio RPC | `--stdio` | in-process embedding (Node/Bun binding uses it) |
| HTTP server | `serve` | local REST API + dashboard |
| REST dialect | `serve` → `/api/v1/...` | Feathers/LoopBack clients (e.g. ng-admin) |
| Remote | `--target <name>` (CLI or `serve`) | front Turso/Neon/D1/PlanetScale/Layerbase |

## 2. Hard constraints (why it looks the way it does)

1. **Zero dependencies.** `Cargo.toml` declares no `[dependencies]`.
   Everything — JSON parser, HTTP parser, CSV, regex-subset matcher, glob
   matcher, sorting, aggregation — lives in the crate. Rust std is only used
   under feature `std-panic` (backtrace) and in tests. The core is
   `#![no_std]` + `alloc` (`src/lib.rs`, `src/sys.rs` = OS shims).
2. **Size.** Release profile: `opt-level="z"`, `lto="fat"`,
   `codegen-units=1`, `panic="abort"`, `strip=true`, no debug info, and
   `.eh_frame`/`.eh_frame_hdr` stripped post-link (`scripts/strip-eh.sh`
   — ~50 KB of unwind data a never-unwinding `panic=abort` binary does
   not use; rust-lld rejects `--remove-section`, hence the objcopy step).
   Measured release binary = **298,048 B** (x86_64-linux; `.text` 252,193 ·
   `.rodata` 35,444) with the serve surface in; `--no-default-features`
   (minimal CLI + stdio) = **249,744 B** — the serve delta is **48,304 B**.
   CI enforces `check-size.sh` ≤ **350 KB** (headroom ≈ 52 KB — the gate
   has been raised once already, 300 → 350, so treat size as a live
   constraint; every CI run publishes a symbol-level size report as job
   annotations). A recreation should stay in the same ballpark (a Go
   implementation will be 2–4 MB; that is fine if the *code* stays
   dependency-free — the gate exists to catch bloat, not to define
   correctness).
3. **Portability.** Linux/macOS/Windows x86_64, Linux aarch64, plus a
   `wasm32-wasi` build for the file formats + query language (no serve, no
   remote). No architecture-specific code.
4. **Behavioural parity with MongoDB** for the query language, and with
   Feathers for the REST dialect — modulo the documented gaps (§12).
5. **Secrets never in argv, never in logs.** Remote targets live in
   `./mosql-targets.json` (chmod 600), passed as `--target <name>` only.

Feature flags (Cargo): **`default = ["serve"]`** — `serve` gates the HTTP
server, REST dialect and embedded dashboard (§10); `--no-default-features`
yields the minimal CLI + stdio binary (CI's size report prints the delta).
`std-panic` is off by default (enables std-linked test builds); `remote` is
off by default (builds against system libcurl on Linux/macOS/Windows —
see §11; release binaries for the remote matrix entries ship it on).

---

## 3. Architecture (module map)

| Module | LOC | Responsibility | Recreation notes |
|---|---|---|---|
| `main.rs` | 44 | argv → `cli::run` → exit code | |
| `cli.rs` | 870 | argv grammar, flag parsing, output formatting, `--stdio`/`serve` dispatch | |
| `json.rs` | 1,423 | strict RFC-8259 **+ relaxed JSON** parser/serializer; `Val`/`Obj` types | `Obj` is an insertion-ordered flat `Vec<(String,Val)>` — deliberately not a tree map |
| `store.rs` | 1,706 | file/db/stdin targets, read/write/append, `_id` generation, atomic writes, `Request`/`Options` types | |
| `engine.rs` | 1,986 | match, projection, sort, update modifiers, aggregation, `$expr` | pure functions over `Val` |
| `pattern.rs` | 301 | `$regex` subset matcher (~60 LOC backtracking) | §6.4 |
| `prefilter.rs` | 573 | indexable-predicate → bitmask prefilter over records | §13 |
| `columns.rs` | 258 | per-record header → column set (CSV) | |
| `codec.rs` | 1,788 | ndjson / json-array / csv / tsv / txt codecs | |
| `schema.rs` | 406 | field inference for `schema` command | |
| `stdio.rs` | 359 | line-delimited JSON-RPC loop | §9 |
| `serve.rs` | 981 | `no_std` HTTP/1.1 server (own parser), limits, keep-alive, static, dashboard — feature `serve` (default) | §10 |
| `rest.rs` | 1,202 | Feathers/LoopBack `GET/POST/PATCH/DELETE /api/v1/:coll` dialect — feature `serve` (default) | §10.4 |
| `sys.rs` | 2,644 | OS shims: files, sockets, TLS-free I/O, time, pid, atomic rename | the portability layer |
| `remote/` | ~4,500 | `--target` backends (§11) | behind `feature = "remote"` |
| `wasm.rs` | 202 | `extern "C"` exports for wasi builds | |
| `binding/` | 1,891 | Node addon + JS | zig FFI, not part of the core spec |

**Process flow (CLI):** parse argv → resolve `Target` (file/dir/stdin) →
build `Request{op, query, update, doc(s), opts}` → `store::…` loads +
`engine::…` evaluates → `cli::emit` prints JSON (`--format json` default,
`csv`/`tsv` optional) → exit code.

---

## 4. Data model, targets and file formats

### 4.1 Value model

`Val ∈ { Null, Bool, Num(f64), Str, Arr, Obj }`. Numbers are `f64` end to
end; integers print without a fraction. `Obj` preserves key insertion order
(affects `--format csv` header order and `$group` doc key order — sort is
explicit when order matters).

**Cross-type ordering** (used by sort and `$expr` comparisons), from
`engine::compare_values`:

```
Num(0) < Str(1) < Bool(2) < Arr(3) < Obj(4) < Null(5)
```

same rank → numeric / byte-wise string / bool compare; mixed ranks inside
`Arr`/`Obj` compare `Equal`. (MongoDB order differs — this is mosql's
documented contract.)

### 4.2 Targets

| Form | Resolves to |
|---|---|
| `--db ./shop` | **db target**: directory of collections, one `<name>.ndjson` file each (`collections`, `schema`, `drop` act on the directory) |
| `./users.ndjson` (positional) | **file target**: single data file, format auto-detected |
| `-` or `--stdin` | read-only stdin |
| `./users.csv`, `./x.tsv`, `./x.txt` | file target, format by extension |
| `./x.json` | file target, JSON-array format |
| `--db shop.ndjson` | also valid: `--db` accepts a single file path (same as positional) |

A missing db directory / missing `--create` file → error. `--create`
makes missing targets; `--init '{"field":"kind"}'` seeds a schema file
`./.mosql-schema.json` beside the db.

### 4.3 Formats

| ext | format | notes |
|---|---|---|
| `.ndjson`, `.jsonl` | one JSON doc per line | default; append-friendly; **BOM skipped on read**; a torn final record is dropped with a warning (data loss on corrupt file), earlier corruption aborts |
| `.json` | whole-file JSON array | rewritten in full on every write; **no incremental append** |
| `.csv` | RFC-4180 CSV, `"` quoting, CRLF tolerated | header row required (or `--header`/`--skip-lines`); first row can be `#comment` |
| `.tsv` | tab-separated, minimal quoting | |
| `.txt` | delimiter-sniffed (`\t`, `\|`, `  `), header optional | headerless columns are named `$1…$n` |

**Type inference on read** (`json` module): empty → `null`; `true/false`
→ bool; integer-looking & in i64 & round-trips → int; else float; else
string. **Write-back coercion** in CSV/TSV/TXT: `null`→empty,
bool→`true|false`, num→shortest round-trip, str→raw, nested→JSON text.

### 4.4 Writes & atomicity

* Full writes go **temp file in the same directory + rename**
  (`sys::atomic_replace`) — a crash leaves the old file, never a torn one.
* Append path (only when appending to an existing ndjson/jsonl and no
  rewrite needed) appends records directly with an fsync-then-rename of the
  directory entry where the platform allows.
* Every doc gets `_id` (24 lowercase hex chars) **unless** it already has
  one or `--no-id` is set: `8 hex unix-seconds | 4 hex pid | 4 hex per-process
  counter | 8 hex mix` (`store::gen_id`). Uniqueness is best-effort — the
  append fast path **does not verify existing `_id`s** (documented trade-off;
  use `compact` to rebuild, which also dedupes `_id`s, splits into
  `--part-size` chunks, and sorts by `_id`).

---

## 5. CLI grammar

```
mosql-file [<target>] [--db <path>] [--target <name>] [--stdio | serve]
           [--init <json>] [--create] [--no-id] [--allow-delete-all]
           [--dry-run] [--limit n] [--skip n] [--select json] [--sort json]
           [--distinct] [--update <json>] [--project <json>] [--returning <json>]
           [--part-size n] [--header] [--skip-lines n] [--delimiter c] [--tsv]
           [--format json|csv|tsv] [--max-query n] [--max-read n] [--pretty]
           [--quiet] [--version] [--help]
           <command> [command args]
```

* Parse order: `--version/--help` early-exit; targets first; flags can
  appear anywhere; unknown flag or missing command → usage error (**exit 2**).
* Command args are **relaxed JSON** (§5.2). Bare `10` / `10.5` are numbers.
  `@path` (a whole arg starting with `@`) reads that file as JSON.
  Multiple docs for `insert`/`update` may come from successive args.
* Output: one JSON document (or CSV/TSV with `--format`), `--pretty` for
  2-space indented; `--quiet` suppresses non-essential stderr notes.
* **Exit codes:** `0` success · `1` runtime/data error · `2` usage error.
  Errors print `mosql-file: <message>` to stderr.

### 5.1 Commands (15)

| Command | Args | Meaning |
|---|---|---|
| `find [query] [select]` | relaxed JSON | all matches (respects `--limit/--skip/--sort/--distinct/--select`) |
| `find-one [query] [select]` | | first match or `null` |
| `count [query]` | | walks the same window as `find`: dedupe (with `--distinct`) → `--skip` → `--limit` |
| `insert <doc…>` | `{"a":1}` or array or bare `a=1` | generates `_id`; `--returning` projects inserted docs |
| `update <query> <modifiers> [--update <json>]` | | see §7 |
| `delete <query>` | | refuses empty query without `--allow-delete-all` |
| `schema` | | field→type map of the first N records + `rows` |
| `collections` | | db target: `.ndjson/.jsonl` basenames |
| `aggregate <pipeline>` | see §8 | **file/stdin/db only** |
| `convert [--init json] [--part-size n] [--header] …` | `--tsv`, `--to-ndjson` | ingest CSV/TSV/TXT/JSON → `.ndjson` |
| `drop` | | remove data file / db directory |
| `compact [--part-size n]` | | rebuild sorted by `_id`, dedupe, drop torn tail, split chunks |
| `help` / `--help` | | full usage (exit 0) |
| `--stdio` | | JSON-RPC loop (§9) |
| `serve [--addr ip:port] [--static dir] [--paginate n] [--target name]` | | HTTP server (§10, §11.7) |

### 5.2 Relaxed JSON (shell-friendly dialect)

Accepted in addition to RFC-8259 (from `json.rs` docs):

* unquoted keys — `{status:'ACTIVE'}`
* single-quoted strings — `{'name':'O\'Brien'}`
* trailing commas — `{"age":1,}`
* bare words as strings (fallback only) — `{status: ACTIVE}`

Same dialect accepted by `--init`, `--update`, `--select`, stdio requests
(a superset of strict JSON).

---

## 6. Query language (match)

`query` is a JSON object. Keys starting with `$` (except known top-level
logical operators) are **field names** — headerless CSV columns are `$1…`,
so `$`-prefixed fields must keep working.

### 6.1 Field conditions

| Form | Semantics |
|---|---|
| `{f: v}` | equality; `{f: null}` matches missing **or** null |
| `{f:{$eq|$ne|$gt|$gte|$lt|$lte: v}}` | comparisons; `NaN` never matches (except `$ne` of NaN) |
| `{f:{$in: [...]}}` / `{f:{$nin: [...]}}` | membership; **empty `$in` matches nothing, empty `$nin` matches everything** |
| `{f:{$exists: true\|false}}` | field presence |
| `{f:{$regex: pat, $options: 'i'}}` | subset regex, §6.4 |
| `{f: {$gt:{$expr:…}}}` etc. | comparison against an expression (field vs field: `{a:{$gt:{$expr:'$b'}}}`) |
| `{f:{$not: cond}}` | negation of a condition |
| `{$and:[...]}` / `{$or:[...]}` | **empty `$and` matches all, empty `$or` matches none** (Mongo parity) |
| `{f: {$size: n}}` | array length (file mode) |
| `{f: {$elemMatch: {...}}}` | at least one array element matches (file mode) |
| `{$expr: expr}` | whole-document expression, truthy → match (§6.3) |
| `{f: v}` where f has dots | dot path: `{address.city: 'x'}`, arrays auto-traverse (`a.b` matches `[{b:1}]`) |

**Containment:** an object condition matches by containment (field value
⊇ condition for plain values), arrays match if **any element** matches
(unless the condition is itself an array → exact array equality).

### 6.2 Projection & sort

* `--select` / `select`: array of fields, or object `{field:1}` inclusion /
  `{field:0}` exclusion (mixing `1`s and `0`s except `_id` → error).
  Dotted paths allowed. Result keeps the **input document's key order**.
* `--sort` / `sort`: `{field: 1|-1}` or `[["field",-1],…]` (stable sort —
  ties keep input order). Numbered keys `$1,$2` sort numerically, names
  alphabetically, numbered before named (`sort_numbered_keys`). Cross-type
  order per §4.1. `--sort "$1"` (a bare string) sorts by that field ASC.
* `--skip n` / `--limit n`: non-negative; window applies **after** match,
  **before** projection. The order is one pipeline on every engine (file,
  stdio, REST, `--target`): **sort → dedupe (`--distinct`, whole docs by
  serialized value) → skip → limit** — SQL `SELECT DISTINCT` order, so
  `--limit n` returns n unique docs and `find-one --distinct --skip`
  lands on the same row everywhere.
* `count` walks that same window (README: count respects
  `--skip/--limit`): fast path, streaming path, stdin/db loads, REST and
  remote all apply skip-then-limit over the matches.

### 6.3 `$expr` expressions

Supported operators: comparisons `$eq $ne $gt $gte $lt $lte`, arithmetic
`$add $sub $mul $div $mod $floor $ceil $abs $sqrt`, strings `$toLower
$toUpper $concat`, misc `$size $not $and $or`.

* Operands: numbers, strings, `true/false`, `null`, dotted field paths
  (`'$age'` → the document's `age`).
* `$and`/`$or` take **arrays**; `$not` takes one operand; results are booleans.
* Reserved bare words (would otherwise be strings): `now`, `today`, and
  date parts `year quarter month week day hour minute second` — used as
  `{year: {$year: '$ts'}}`-style paths or literals; when a bare word is a
  plain string it must be quoted.
* Division by zero → `null`; `NaN`/`∞` never match a comparison.
* Arithmetic coercion: numeric strings convert; `bool → 0/1`; others → 0
  (`$div`/`$mod` are float ops; `$floor/$ceil/$abs/$sqrt` return numbers).

### 6.4 `$regex` subset (pattern.rs)

Not a regex engine — a greedy backtracker supporting:

```
^ $            anchors (only first/last position)
.              any one char
* ? +          quantifiers after an atom (leading quantifier = literal)
[abc] [a-z] [^x]   classes
\x             escape
```

`$options: 'i'` → ASCII case-insensitive. No alternation `|`, no groups,
no backreferences, no `{m,n}` repetition. Invalid patterns fall back to
**literal substring** matching (never an error).

---

## 7. Updates

`update <query> <update> [--update <json>]` — update object contains one
or more modifiers:

| Modifier | Semantics |
|---|---|
| `{$set:{f:v, 'd.f':v}}` | set (creates/overwrites; dotted paths create parents) |
| `{$unset:{f:''}}` | remove field (dotted paths allowed) |
| `{$inc:{f:n}}` | add (string + number → numeric add; `bool+bool` → XOR; null → n) |
| `{$mul:{f:n}}` | multiply (`null*0 → 0`) |
| `{$min:{$expr:…}\|v}` / `{$max:…}` | keep smaller/larger (numbers, strings, dates) |
| `{$rename:{a:'b'}}` | move field (dotted paths; delete source; target already exists → **error**) |
| `{$push:{f:v\|{$each:[…],$slice:n,$position:i}}}` | append to array (`$slice` negative → last n) |
| `{$addToSet:{f:v\|{$each:[…]}}}` | append if absent (deep equality) |
| `{$pull:{f:v}}` | remove array elements equal to `v` (or matching `$expr`/query on the element) |

Guards: `$push`/`$addToSet` on non-array → **error** (Mongo creates; mosql
refuses); non-object update → error; query `{}` without
`--allow-delete-all` for delete; `$unset` of missing field is a no-op.

Semantics: matching docs are modified **in memory** by the same engine as
file mode (operators are never "translated" — this is what gives remote mode
full operator parity, §11.5), counts are `{matchedCount, modifiedCount,
upsertedCount}` (+ `documents` with `--returning`, `dryRun:true` with
`--dry-run`). `--update-one` stops after the first match.

**Upsert:** no match → build a doc from the query's *equality* conditions
(plain `f:v` pairs and `$eq`; **$-operators in the upsert doc are refused**)
+ `$set`/`$inc`/… applied; `_id` generated when absent.

---

## 8. Aggregation

`aggregate <pipeline>` — **file / db / stdin targets only** (CLI + stdio;
refused by `serve --target`). Pipeline stages, in execution order:

| Stage | Spec |
|---|---|
| `{$project:{out: expr, …}}` | build new docs; `1/0` flags for pass-through; dotted input paths |
| `{$match: query}` | same language as §6 |
| `{$sort: …}` / `{$skip:n}` / `{$limit:n}` / `{$count:'name'}` | as §6.2 |
| `{$group:{_id: expr, name:{acc: expr}}}` | `_id`: `"$field"` (dotted ok), object of exprs, literal, `null`; accumulators below; default null group for missing `_id` |
| `{$unwind:'$path'}` or `{path:'$p', includeArrayIndex:'i', preserveNullAndEmptyArrays:true}` | |
| `{$lookup:{from, localField, foreignField, as, pipeline?}}` | foreign collection = **same directory** (db target) or **same file** (file target); `pipeline` sub-pipeline optional |
| `{$out:'name'}` / `{$merge:{into, on, whenMatched}}` | write result collection/file — **file-mode only** |

Accumulators: `$sum $avg $min $max $first $last $push $addToSet`
(`$avg`/`$first`/`$last`/`$push`/`$addToSet` over a field path; `$sum`
accepts `1` for counts). Expression operators = §6.3 plus literal values.

Stage not in the table, or `aggregate` with `--target` → clear error.

---

## 9. stdio JSON-RPC (`--stdio`)

Line-oriented: **one JSON request per line in, one JSON response per
line out** (NDJSON). Loop until EOF; `handle_line` never crashes the loop —
a bad line answers `{"error": …}`.

**Request keys** (from `stdio::build_request`):

| Key | Type | Meaning |
|---|---|---|
| `id` | any | echoed in the response (optional) |
| `file` | string | file target — **or** — |
| `db` + `collection` | string | db target + collection name |
| `op` | string | one of the 15 commands (`find`, `insert`, … `aggregate`, `schema`, `collections`, `drop`) |
| `query` | object | match query |
| `update` | object | update modifiers |
| `doc` / `docs` | object/array | insert payload |
| `pipeline` | array | aggregation |
| `select`, `sort`, `skip`, `limit`, `distinct`, `project`, `returning`, `allowDeleteAll` | | same meaning as CLI flags |
| `options` | object | umbrella form of the above |

**Response:** `{"id": …, "data": …}` on success; `{"id": …, "error":
"<message>"}` on failure (HTTP-style numeric codes are not used here).
`data` shapes per command: `find`→array, `count`→number,
`insert`→`{insertedCount, insertedIds, …}`, `update`→counts,
`delete`→`{deletedCount}`, `schema`→`{fields, rows}`,
`collections`→array, `aggregate`→array.

The Node/Bun binding (`mosql-file.mjs`) spawns the binary with `--stdio`
and speaks exactly this protocol — a recreation can be validated against it
line-for-line.

---

## 10. HTTP serve

`mosql-file serve [--addr 127.0.0.1:8787] [--static dir] [--paginate n]
[--paginate-max n] [--target name]` — a **zero-dependency HTTP/1.1
server** in `serve.rs` (own parser, no TLS, no auth; loopback by default).

### 10.1 Endpoints

| Method+path | Behaviour |
|---|---|
| `POST /query` | the JSON-RPC protocol of §9 as an HTTP body (CORS `*`) — the primary API |
| `GET/HEAD /health` | `{"status":"ok"}` |
| `GET /` | embedded dashboard when `--static` is unset; otherwise the static dir's `index.html` |
| `GET /dashboard` | built-in table UI (one HTML page compiled into the binary, ~15 KB) — always available |
| `OPTIONS *` | `204`, `Access-Control-Allow-*` echo |
| `GET /api/v1/...`, `POST /api/v1/...`, `PATCH/DELETE /api/v1/...` | REST dialect §10.4 (always mounted) |
| anything else | 404 |

### 10.2 Limits & connection handling (exact numbers)

| Limit | Value | Violation |
|---|---|---|
| request body | 4 MB (`--max-query`) | **413** |
| header block | 8 KB | **431** |
| `Transfer-Encoding: chunked` | unsupported | **501** |
| keep-alive | 15 s idle, 300 ms between requests, max 100 req/conn | close |
| read window | `--max-read` (default 50 MB) per query | error |
| `Connection: close` | honoured | close after response |

One connection served at a time (sequential accept) — intentional; no
threading. Error responses are JSON: `{"name","message","code"}`.

### 10.3 `/query` protocol

Request = a stdio request object (§9) as the JSON body. Response =
`{"data": …}` (HTTP 200) or `{"error": …}` with 400 (bad request JSON /
unknown op) / 404 (unknown route) / 405 (method) / 500 (engine error) /
413 / 431 / 501. Status codes mirror the stdio errors so clients can branch
on either.

### 10.4 REST dialect — Feathers/LoopBack (`/api/v1`)

Routes (`rest.rs`):

| Route | Maps to |
|---|---|
| `GET /api/v1/:coll` | `find` (list) |
| `GET /api/v1/:coll/:id` | `find-one {_id: id}` |
| `POST /api/v1/:coll` | `insert` (body = doc or `[docs]`) |
| `PATCH /api/v1/:coll` | `update` many (query from params) |
| `PATCH /api/v1/:coll/:id` | `update-one {_id: id}` |
| `DELETE /api/v1/:coll` | `delete` many (needs `allow_delete_all`) |
| `DELETE /api/v1/:coll/:id` | `delete-one {_id: id}` |

**Query parameters (flat Feathers operators):** `$eq $ne $gt $gte $lt
$lte $in $nin $exists $regex $and $or` (e.g. `age[$gte]=18&name[$regex]=^A`);
plus `$limit`, `$skip`, `$sort=name,-age`, `$select=name,age` (comma
lists). `DELETE`/`PATCH` routes **disallow `$regex`** (service-wide choice).
Unknown `$op` → 400 with a message naming the operator.

**Pagination response** (list routes): `{"total": n, "limit": n, "skip": n,
"data": [...]}`. Single-doc routes return the doc directly. Errors:
`{"name": "(error)","message": "...", "code": <http status>}`.

**Why it exists:** this exact shape is what Feathers clients
(e.g. ng-admin) speak — a recreation must match field names, not just
semantics, to be a drop-in.

---

## 11. Remote option (`--target`) — serverless SQL backends

Build with `feature = "remote"` (release binaries include it; a build
without it must reject `--target` with *"…not supported"*). One command
surface over **five providers**, all reached over plain HTTP(S) with an
in-crate transport.

```
mosql-file <table> --target <name> <command> [args]   # CLI
mosql-file serve --target <name>                      # HTTP: /query + /api/v1
```

The **positional slot becomes the table name** (the file grammar is kept).
`--target` + `--stdio` is refused; `--target` + `--db` is refused; a
missing table name errors with the full usage hint.

### 11.1 Target configuration — `./mosql-targets.json`

Looked up **relative to the current working directory** (not the binary).
JSON object, one entry per target:

```json
{
  "turso-prod":   {"type":"turso","url":"https://db-org.turso.io","token":"…"},
  "neon-prod":    {"type":"neon","url":"https://ep-x.y.aws.neon.tech/sql","token":"postgresql://…"},
  "xata-prod":    {"type":"neon","url":"https://<workspace>.<region>.xata.sh/db/<db>:/sql","token":"…"},
  "d1-prod":      {"type":"d1","url":"https://api.cloudflare.com/client/v4/accounts/<acct>/d1/database/<db>","token":"…"},
  "ps-prod":      {"type":"planetscale","url":"https://aws.connect.psdb.cloud","user":"…","password":"…"},
  "lb-prod":      {"type":"layerbase","url":"https://cloud.layerbase.dev/v1/databases/<uuid>","token":"sk_…","dialect":"postgres"}
}
```

| Field | Required | Notes |
|---|---|---|
| `type` | no (default `turso`) | `turso \| neon \| d1 \| planetscale \| layerbase` |
| `url` | yes | must start `http://` or `https://`; no IPv6 literals; trailing `/` trimmed; `user:pass@` userinfo in the url is split out |
| `token` | all except planetscale | `Authorization: Bearer …` |
| `user` / `password` | planetscale | Basic auth (or `user:pass@` in url) |
| `dialect` | layerbase only | `postgres` (default) \| `mysql`/`mariadb` \| `sqlite`/`libsql`/`sqlite3` |

**Security contract:** recommend `chmod 600`; never pass secrets via argv;
secrets are stripped of CR/LF before header use (`clean_secret` — header
injection hygiene); tokens are never logged in errors (errors carry
status + first 200 bytes of body only).

### 11.2 Provider wires (byte-level)

Common: POST, JSON body, 30 s timeout, response cap 8 MB (reads may grow
the buffer and retry; **mutations never retry**), initial buffer 256 KB,
one request in flight (a concurrent second call → `busy` error,
`http client busy`).

| type | URL suffix | Request | Auth | Parameters |
|---|---|---|---|---|
| `turso` | `/v2/pipeline` | `{"requests":[{"type":"execute","stmt":{"sql":…,"args":[{"type":"integer\|float\|text\|null","value":"…"}]}},{"type":"close"}]}` | Bearer | **typed args**; ints/floats ride as strings to avoid f64 precision loss; bool→`integer 1/0`; arrays/objects→text (serialized JSON) |
| `neon` | `/sql` (or url already ends `/sql`) | single: `{"query":sql,"params":[…]}`; batch: `{"queries":[{…},…]}` (one transaction) | Bearer, or `Neon-Connection-String:` when token is a `postgres://` url | `$1..$n`; request headers `Neon-Array-Mode: true`, `Neon-Raw-Text-Output: true` → rows arrive as arrays of **text**, cast client-side by `dataTypeID` |
| `d1` | `/query` | single: `{"sql":…,"params":[…]}`; batch: `{"batch":[…]}` | Bearer | **string params** (null rides as JSON null); SQLite affinity converts back |
| `planetscale` | `/psdb.v1alpha1.Database/Execute` | `{"query":"<complete SQL>","session":null}` | `Authorization: Basic base64(user:pass)` | **SQL inlined** (official driver rejects placeholders) |
| `layerbase` | `/databases/:id/query` | `{"query":"<complete SQL>"}` | Bearer `sk_…` | **SQL inlined**; service caps queries at **10,240 characters** — checked before sending |

Response shapes (each parsed defensively, raw-or-wrapped cells normalised):

* turso: `{results:[{response:{rows:[[cell,…]],…}}]}` — cells raw or
  `{type,value}` wrapped (both seen in the wild).
* neon: `{rows:[[…]], fields:[{name,dataTypeID}…], rowCount}`.
* d1: `{results:[{results:[{columns:[…], rows:[[…]]}]}]}` (batch nests).
* planetscale: Connect-RPC `{result:{rows:[{fields:[{name,type}],
  rows:[{lengths:[…], values:"<base64>"}]}]}}` — negative length = NULL;
  cast by field type like database-js (`INT64`/`DECIMAL`/dates stay
  strings, small ints/floats → numbers, `JSON` parsed).
* layerbase: `{columns:[…], rows:[[…]], rowCount:N}`.

Row → document: columns paired with cells; nested `columns` unwrapped;
the column list is what `SELECT *` returned.

### 11.3 Transport (native.rs)

Three per-platform backends, same contract as the old zig `tiny-net`:

* **Linux** — system libcurl (one process-lifetime easy handle,
  `curl_easy_reset` between calls keeps DNS/connection caches);
* **macOS** — CFNetwork (`CFHTTPMessage`/`CFReadStream`);
* **Windows** — WinHTTP.

`request(method, https, host, port, path, headers, body, timeout, out) →
(status, full_len)`: `status ≥ 100` = HTTP status, `-1` init failed,
`-2` URL too long (2048-byte cap), `-3` network failure (reads retry up to
2× by re-establishing; mutations surface the error — a network error after
a write is ambiguous and must not be retried), `-4` status unreadable,
`-5` no status, `-6` busy. The body lands in `out` (truncated to its
length); `full_len` is how the caller knows to grow and retry (reads only).

### 11.4 Dialects & SQL rendering

| Provider | Dialect | Identifier quotes | "no limit" with OFFSET | booleans | empty insert |
|---|---|---|---|---|---|
| turso, d1 | sqlite | `"` | `LIMIT -1` | `1`/`0` | `INSERT INTO t DEFAULT VALUES` |
| neon | postgres | `"` | `LIMIT ALL` | `TRUE`/`FALSE` | same |
| planetscale | mysql | `` ` `` | `LIMIT 18446744073709551615` | `1`/`0` | `INSERT INTO t () VALUES ()` |
| layerbase | config (default postgres) | as above | as above | as above | as above |

* Identifier quoting: `qi` doubles the quote char inside the name.
* String literals: `'…'` with `''` doubling; MySQL additionally escapes
  backslash (`\\`). Numbers: integer-valued f64 within i64 → integer text,
  else shortest round-trip float. `null`→`NULL`. Arrays/objects → quoted
  serialized JSON.
* Placeholder map: statements are built with `?`; `map_placeholders`
  rewrites them **outside quoted regions only** — to `$n` for neon, or to
  escaped literals (`inline_stmt`) for planetscale/layerbase; a
  placeholder/argument count mismatch is an internal error.

### 11.5 Query push-down & command semantics

Supported ops (everything else → *"command 'X' is not supported with
--target yet"*): `find`, `find-one`, `count`, `insert` (+`-one`/`-many`),
`update` (+`-one`), `delete` (+`-one`) — plus the REST equivalents in
serve mode. **Refused:** `aggregate`, `distinct` (as a command), `schema`,
`collections`, `drop`, `convert`, `compact` (file-only features),
`count --distinct`.

**WHERE translation** (`where_clause`/`field_cond`) — predicates push
down; everything else is refused rather than silently fetched:

| Query | SQL |
|---|---|
| `{f: v}` | `"f" = ?` (v = null → `"f" IS NULL`) |
| `$eq $ne $gt $gte $lt $lte` | `= <> > >= < <=` with `?` |
| `$in` / `$nin` | `IN (?,?,…)` / `NOT IN (…)`; **empty `$in` → `0` (matches nothing), empty `$nin` → `1`** |
| `$exists: true/false` | `IS NOT NULL` / `IS NULL` |
| `$and` / `$or` (arrays) | `(…) AND/OR (…)`; **empty `$and` → `1`, empty `$or` → `0`** |
| other `$…` key (query level or inside a condition) | error `query operator '…' is not supported with --target yet` |

* `find`: `SELECT * FROM t [WHERE …] [ORDER BY …] [LIMIT n [OFFSET m]]` —
  window pushed down in file-mode order (match → window). `find-one` adds
  `LIMIT 1 [OFFSET m]` (unless distinct, where the window runs client-side).
  `--select` projects client-side after fetch (same `engine::project` as
  file mode). `--distinct` fetches, then runs the shared pipeline —
  dedupe (`store::dedupe`, BTreeSet) → skip → limit — client-side, exactly
  like file mode. Sort spec must be an object (`--sort` errors otherwise).
* `count`: `SELECT COUNT(*) … WHERE …`, then the same window client-side
  (skip-then-limit, saturating at 0); `count --distinct` refused.
* `insert`: docs must be objects; every key must already be a **column of
  the table** (`document key 'x' is not a column of table 't'` — remote mode
  does not alter schemas); `_id` auto-generated like file mode
  (`ensure_remote_id`) unless `--no-id`; one `INSERT` per doc; result
  `{insertedCount, insertedIds[, documents]}`; `--dry-run` returns the
  result without sending anything.
* `update` — **read-modify-write**: (1) `fetch_docs` with the same WHERE/ORDER
  as find; (2) the *file-mode engine* applies modifiers to the matched docs
  (full operator parity — `plan_update` produces matched/modified/upserted
  counts, changed rows, optional upsert doc); (3) each changed row is written
  back as `UPDATE t SET <every column except _id> = ? … WHERE "_id" = ?`
  (SET covers all columns so the row mirrors file-mode replace semantics,
  including `$unset` → NULL; a changed `_id` updates the key itself).
  The table **must have an `_id` column** (`table 't' needs an _id column
  for update with --target`). Upsert → `INSERT` of the built doc. Multi-row
  updates send statements sequentially (each provider batches differently —
  see gaps).
* `delete`: refuses an empty query without `--allow-delete-all`; fetches
  matches first (to report `deletedCount`/`--returning`), then issues one
  `DELETE FROM t WHERE …` (bulk) — or, for `delete-one`, a precise
  `DELETE … WHERE "_id" = ?` (SQLite has no `DELETE … LIMIT`; rows without
  `_id` cannot be single-deleted). `--dry-run` stops before the DELETE.

**Column discovery & cache** (`table_columns`): one query per family —
sqlite `PRAGMA table_info(t)`; postgres/mysql
`SELECT column_name FROM information_schema.columns WHERE table_schema
= 'public'|DATABASE() AND table_name = ? ORDER BY ordinal_position`.
Results cached process-wide per (connection base url, table), cap **64**
entries. **Self-heal:** a schema-shaped error (unknown column, missing
table…) busts the entry and retries **once**; execute-retries are
single-statement only so a partially applied multi-statement batch can
never repeat; build retries are always safe (nothing sent yet).

### 11.6 Known gaps / parity deviations (must be documented, are tested)

1. `$ne` / `$nin` exclude SQL `NULL` rows where MongoDB matches missing
   fields (SQL three-valued logic).
2. `count --distinct` refused (fetch-and-count not implemented).
3. `aggregate`, `distinct`, `schema`, `serve`-only extras are file-mode.
4. **planetscale & layerbase run multi-statement writes sequentially — not
   one transaction** (neon batches = one transaction; turso/d1 batch APIs).
5. layerbase queries capped at 10,240 chars by the service.
6. One HTTP request in flight (`http client busy` on concurrency).
7. No IPv6 hosts in target urls yet.

### 11.7 Integration with serve

`serve --target <name>` flips `POST /query` **and all of `/api/v1/*`** to
the remote (the REST dialect builds op-objects through
`stdio::build_request`, which dispatch through `exec_conn` — tested
contract). Dashboard browsing works against remote; the schema strip and
"collections" pills do not (file-only). CLI tests run against an in-process
**mock HTTP server** (`mock_one`) with a canned provider response — a
recreation should do the same: keep `exec_conn(conn, table, req)` pure w.r.t.
`mosql-targets.json` so it is unit-testable.

---

## 12. Guarantees, error model, limits

**Guarantees**

* Crash-safe writes (temp + rename); readers never see torn files.
* Stable sort; deterministic output for the same input/flags.
* Query engine is pure — prefilter/arena optimizations never change
  results (differential-tested, §13).
* Exit codes: 0 / 1 (runtime) / 2 (usage); errors on stderr as
  `mosql-file: …`.

**Limits (defaults)**

| Limit | Default | Flag |
|---|---|---|
| query body (serve) | 4 MB | `--max-query` |
| response/read window | 50 MB | `--max-read` |
| header block (serve) | 8 KB | — |
| keep-alive | 15 s / 300 ms / 100 req | — |
| remote HTTP timeout | 30 s | — |
| remote response cap | 8 MB (reads grow+retry) | — |
| layerbase SQL | 10,240 chars | — |
| schema cache | 64 (target,table) pairs | — |

**Documented trade-offs (do not "fix" silently)**

* `_id` uniqueness is best-effort on the append path (§4.4).
* No fsync on every append (durability = rename atomicity).
* `$regex` is a subset matcher with literal fallback (never errors).
* Remote: `$ne/$nin` NULL semantics, no cross-statement transactions on
  two providers (§11.6).
* Serve is loopback-only by default with **no TLS/auth** — a
  network-reachable deployment must be fronted by something else.

---

## 13. Performance internals (behaviour-relevant)

A recreation does not need identical numbers, but these are observable
contracts:

1. **Prefilter** (`prefilter.rs`): predicates on `int`, `bool`, `string`,
   `date` fields compile to per-record type bitmask + min/max or
   equality-signature checks evaluated **while reading**, so non-matching
   records never reach the JSON parser. Nested fields, arrays, `$or` (union),
   `$and`/`$in` (intersection), `!$ne`/`!$nin`/`!$exists` (inverted) are
   indexed; regex/`$expr` are not. The prefilter must be a **sound
   over-approximation** — `prefilter_result` ⊆ actual match set is false;
   only "prefilter says no ⇒ definitely no match" is allowed.
2. **Streaming windows**: skip/limit match without materialising the whole
   file; `distinct` needs full scan (documented).
3. **Arena documents**: docs freed from a region after the read window —
   never hold doc pointers past their record.
4. **Top-K**: limit without sort → bounded heap (no full sort); with sort →
   full sort of matches.
5. Measured (1.16 M records, `count age>=50`, cold): baseline 24.6 ms →
   prefilter 4.3 ms; 145 MB read+count 2.69 s; 10.5 M record scan 0.58 s;
   100 M record streaming test 10.2 s. `find` on 2.8 MB / 200k docs 6 ms.

---

## 14. Testing & CI strategy for a recreation

Port in this order (highest leverage first):

1. **`spec.rs` differential tests** (~800): CLI runs against tiny fixture
   files, stdout compared to exact expected JSON + exit code. This *is* the
   behavioural spec — every operator, guard, edge (`$and []`, empty `$in`,
   NaN, upsert cases, projection mixes, sort ties…).
2. **`serve_http.rs`**: in-process server + raw socket client → exact
   status codes, headers, `/query` shapes, REST pagination/errors, limits
   (413/431/501), keep-alive behaviour.
3. **`remote` unit tests**: `exec_conn` against `mock_one` HTTP servers —
   one canned response per provider wire; URL parsing; inline/literal
   rendering; schema-cache self-heal; retry rules (reads retry, writes
   don't).
4. **`stdio` round-trips**: request → response pairs for all 15 ops.
5. **Size gate**: release build ≤ 350 KB (`check-size.sh`).
6. **CI matrix**: Linux/macOS/Windows × stable Rust; `cargo test
   --features remote`; `cargo check --target wasm32-wasi --no-default-features`;
   size + lint jobs. (This repo has no local Rust — CI is the build.)

Fixtures: `examples/test/` (`people.ndjson`, `events.jsonl`,
`users.csv`, `db/*.ndjson`, `big.ndjson`) + `mosql-file/tests/`.

---

## 15. Non-goals (v1 — do not build)

Multi-process concurrent writes · JSON Pointer · BSON types · `$where`
· regex backreferences/lookaround · full POSIX regex · TLS/auth in serve ·
background sync · aggregation on remote targets · `$regex` on remote
push-down (it is not in the WHERE table — reject, do not fetch-and-filter
unless you document a deviation).

---

## Appendix A — quick parity checklist

- [ ] relaxed JSON dialect + `@file` args + bare numbers
- [ ] 6 formats, inference/coercion rules, BOM, torn-tail repair
- [ ] `_id` format + append-path trade-off + `compact`
- [ ] 15 commands, exit codes 0/1/2, `mosql-file: ` error prefix
- [ ] query ops incl. edge cases (`$and []`=all, `$or []`=none, `$in []`=none)
- [ ] cross-type sort rank (Num<Str<Bool<Arr<Obj<Null>), stable ties
- [ ] `$expr` op set + reserved words; `$regex` subset + literal fallback
- [ ] update modifiers + guards + upsert-from-equality-only
- [ ] aggregation stages/accumulators + file-only `$out/$merge/$lookup`
- [ ] stdio keys (`file` | `db`+`collection`, `op`, …) + `{id,data|error}`
- [ ] serve endpoints, limits (4 MB/8 KB/15 s/300 ms/100), CORS, 413/431/501
- [ ] REST flat operators, `$limit/$skip/$sort/$select`,
      `{total,limit,skip,data}`, `{name,message,code}`
- [ ] `--target`: targets file schema, 5 wires, dialect quoting, WHERE
      push-down table, RMW update, schema cache self-heal, read-retry /
      write-no-retry, busy error, supported-op subset + refused list,
      §11.6 gaps
- [ ] size gate + differential CI matrix
