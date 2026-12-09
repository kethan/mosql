# `mosql-file serve` — usage

`serve` turns the binary into a self-hosted backend for a **single-user,
offline app**: one process serves your static files, answers JSON queries
against plain files on disk, and reports liveness. Same query language as
the CLI, same JSON protocol as `--stdio` — no Node, no framework, no
daemon.

```bash
cd my-app                      # folder with public/ and data/
mosql-file serve --static public --addr 127.0.0.1:8787
# mosql-serve: http://127.0.0.1:8787/query + static /abs/path/my-app/public
```

A runnable example lives at
[`examples/mosql-file/serve-app`](../../examples/mosql-file/serve-app/).

---

## Endpoints

| Method | Path | What it does |
| --- | --- | --- |
| `POST` | `/query` | One JSON request body → the engine (all 15 ops). `access-control-allow-origin: *`, preflight answered. |
| `GET`, `HEAD` | `/health` | `{"ok":true,"service":"mosql-file"}` |
| `GET`, `HEAD` | `/dashboard` | Built-in dashboard — one HTML page compiled into the binary: browse/sort/filter any file, schema strip, row inspector, add & delete rows, auto-refresh. Also served at `/` when `--static` is unset. |
| `GET`, `HEAD` | `/…` | Static files from `--static` (percent-decoded, `..`-rejected, symlink-jailed, `/dir` → `index.html`) |
| `OPTIONS` | any | CORS preflight (`204`) |

Without `--static`, `/` serves the embedded dashboard; other non-health paths
return `{"ok":false,"error":"not found (no --static dir configured)"}` with 404.

## Request / response protocol

The body of `POST /query` is exactly one `--stdio` request:

```jsonc
// request
{"id": 1, "file": "notes.ndjson", "op": "find",
 "query": {"done": false}, "sort": {"title": 1}, "limit": 10}

// success
{"id": 1, "ok": true, "data": [ … ]}

// failure
{"id": 1, "ok": false, "error": "unknown query operator $foo"}
```

Targeting — one of:

* `"file": "notes.ndjson"` — a single file (ndjson/json/csv/tsv/txt),
  path relative to the **server's working directory**
* `"db": "./data", "collection": "notes"` — a directory of collections

Accepted keys are the `--stdio` set: `id`, `db`, `collection`, `file`,
`op`, `query`, `update`, `doc`, `docs`, `pipeline`, `field`, `select`,
`sort`, `skip`, `limit`, `distinct`, `upsert`, `allowDeleteAll`,
`returning`, `noId`, `autoId`, `raw`, `noHeader`, `delimiter`, `format`,
`dryRun`.

## The ops

| Op | Shape |
| --- | --- |
| `find` / `find-one` | `query`, `select`, `sort`, `skip`, `limit` |
| `count` | `query` (result `data` is a number) |
| `distinct` | `field` (+ optional `query`) |
| `insert` / `insert-one` / `insert-many` | `doc` / `docs` (`_id` auto) |
| `update` / `update-one` | `query` + `update` (`$set $unset $inc …`), `upsert`, `returning` |
| `delete` / `delete-one` | `query` (empty `{}` needs `allowDeleteAll`) |
| `aggregate` | `pipeline` (`$match $project $group $sort $skip $limit $unwind $count $lookup`) |
| `schema` | one-pass per-field stats for the target |
| `collections` / `drop` | db-directory level (`collection` optional for `collections`) |

Filters support `$eq $ne $gt $gte $lt $lte $in $nin $exists $type $size
$regex $elemMatch $all $not`, logical `$and $or $nor`, dot paths and
`$expr` — the full language documented in the
[README](../README.md#query-language).

## curl tour

```bash
Q() { curl -s localhost:8787/query -H 'content-type: application/json' -d "$1"; }

# write
Q '{"id":1,"file":"notes.ndjson","op":"insert","doc":{"title":"buy milk","tag":"home","done":false}}'
Q '{"id":2,"file":"notes.ndjson","op":"insert-many","docs":[{"title":"ship","tag":"work"}]}'

# read
Q '{"id":3,"file":"notes.ndjson","op":"find","query":{"done":false,"tag":{"$in":["work","home"]}},"select":["title","tag"],"sort":{"title":1},"limit":10}'
Q '{"id":4,"file":"notes.ndjson","op":"count","query":{"done":false}}'
Q '{"id":5,"file":"notes.ndjson","op":"distinct","field":"tag"}'

# change / remove
Q '{"id":6,"file":"notes.ndjson","op":"update","query":{"title":"gym"},"update":{"$set":{"done":true}},"returning":"done"}'
Q '{"id":7,"file":"notes.ndjson","op":"delete","query":{"done":true}}'

# analyse
Q '{"id":8,"file":"notes.ndjson","op":"aggregate","pipeline":[{"$group":{"_id":"$tag","n":{"$sum":1}}},{"$sort":{"n":-1}}]}'
Q '{"id":9,"file":"notes.ndjson","op":"schema"}'

# db directory
Q '{"id":10,"db":"./data","op":"collections"}'
Q '{"id":11,"db":"./data","collection":"old","op":"drop"}'
```

The scripted version of this tour is
[`examples/mosql-file/serve-app/api-tour.sh`](../../examples/mosql-file/serve-app/api-tour.sh).

## Browser

Same origin as the page it serves — plain `fetch`:

```js
const data = await fetch('/query', {
  method: 'POST',
  headers: { 'content-type': 'application/json' },
  body: JSON.stringify({ id: 1, file: 'notes.ndjson', op: 'find', query: {} }),
}).then(r => r.json()).then(r => { if (!r.ok) throw new Error(r.error); return r.data; });
```

CORS is `*`, so the identical page also works from `file://` or a dev
server on another port. A complete UI (add / toggle / delete / live
counts) is [`examples/mosql-file/serve-app/index.html`](../../examples/mosql-file/serve-app/index.html).

## Scripts and other languages

Everything above is also available without HTTP — the same protocol over
stdin:

```bash
printf '%s\n' \
  '{"id":1,"file":"notes.ndjson","op":"count","query":{}}' \
  | mosql-file --stdio
```

See the README's [`--stdio` section](../README.md#persistent---stdio-mode)
for the client pattern (one process, one JSON per line).

## Design limits (deliberate)

| Limit | Value | Why |
| --- | --- | --- |
| Bind address | `127.0.0.1:8787` default, IPv4 literal only | loopback unless you explicitly opt out |
| TLS | none | local/offline; reverse-proxy if it ever leaves the host |
| Accept model | sequential, one connection at a time | single-user tool; backlogged connects are absorbed (300 ms keep-alive idle so accept keeps cycling) |
| Request body | ≤ 1 MB (`413`), headers ≤ 8 KB (`431`) | bounded memory |
| Chunked requests | `501` | browsers never send them |
| Keep-alive | 15 s first header, 300 ms between requests, 100 requests/conn | hot connections reuse; idle ones yield to the next client |
| Auth | none (`--token` not implemented) | loopback trust; add a proxy if you need more |

Compared with nginx/caddy on raw static throughput, `serve` is the
convenience door for your own local app, not a CDN edge — see the
`market` CI job for the measured numbers.
