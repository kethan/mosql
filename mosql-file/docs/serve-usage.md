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
With [`serve --target`](#target-mode-serve-a-serverless-db) the same routes
answer from a serverless DB instead of a local file.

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

## REST — Feathers / uflite compatible

`/api/v1` speaks the same wire format as a uflite or Feathers service, so a
client written against those drops straight in:

| Method | Path | Engine op | Success |
| --- | --- | --- | --- |
| `GET` | `/api/v1/health` | — | `200` `{"ok":true,…}` |
| `GET` | `/api/v1/{c}` | `find` | `200` plain array |
| `POST` | `/api/v1/{c}` | `insert` | `201` created doc (`_id` assigned) |
| `GET` | `/api/v1/{c}/{id}` | `find-one {_id}` | `200` row |
| `PUT` | `/api/v1/{c}/{id}` | `update-one` full replace | `200` replaced row |
| `PATCH` | `/api/v1/{c}/{id}` | `update-one` `$set` | `200` patched row |
| `DELETE` | `/api/v1/{c}/{id}` | `delete-one {_id}` | `200` removed row |

**Query params** — Feathers flat syntax on the collection/item routes:

```text
GET /api/v1/notes?$limit=10&$skip=20&$sort[createdAt]=-1&$select[]=title
GET /api/v1/notes?status=open&age[$gte]=18&tag[$in]=a&tag[$in]=b
GET /api/v1/notes?$or[0][status][$ne]=done&$or[1][assignee]=me
```

* `field=v` equality · `field[$op]=v` (`$eq $ne $gt $gte $lt $lte $in $nin
  $regex $exists …`) · repeated keys become arrays
* `$limit` `$skip` `$sort[field]=±1` `$select[]=f` are window/projection;
  everything else is the filter document the engine already evaluates
  (`$or`, `$and`, `$regex`, …)
* Values coerce: `"18"` → number, `"true"` → bool, `"007"` stays a string;
  `$regex`/`$type` values never coerce. Exact string matching stays one
  `POST /query` away.

**Pagination** — opt-in, matching Feathers' `paginate` object: start serve
with `--paginate <default>` (and optionally `--paginate-max <max>`) and
`find` answers with a page object instead of a plain array:

```json
{"total":42,"limit":10,"skip":20,"data":[…]}
```

`total` counts records matching the query **before** `$skip`/`$limit`,
`limit` is the effective page size (`$limit`, falling back to `--paginate`,
clamped to `--paginate-max`), and `$limit=0` stays count-only: `data: []`
with the total intact. Without `--paginate` the plain array — the uflite
default — is unchanged.

**Collections** are single path segments, resolved like `--db` does: a known
extension (`.ndjson .jsonl .json .csv .tsv .txt`) is used as-is, otherwise
`name.{ndjson,jsonl,csv,tsv,json,txt}` is probed; a brand-new collection
defaults to `.ndjson`. Rows need `_id` to be reachable by `/{id}`
(auto-assigned on insert; CSV rows without one are list-only).

**Errors** carry the Feathers envelope and a real status:

```json
{"name":"NotFound","message":"not found","code":404}
```

`400` bad body/query · `404` missing row/collection · `405` known path, wrong
verb (with `Allow`) · `500` IO. `PUT` replaces in **one** atomic rewrite
(`$set` = body, `$unset` = every other field, `_id` preserved) and answers
`404` when the row does not exist — creates are `POST`. Extra filters on
`/{id}` routes act as additional match criteria (Feathers `params.query`).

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

With `serve --target` the served subset is `find · find-one · count ·
insert · update · delete` (and their REST equivalents); every other op
answers `… is not supported with --target yet` instead of guessing.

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

## Target mode: serve a serverless DB

`--target <name>` flips the engine: instead of reading a file, every
request runs over HTTP against a serverless database — Turso, Neon,
Cloudflare D1, PlanetScale or Layerbase. The routes, request shapes and
response shapes do not change; only where the rows live does.

```bash
mosql-file serve --target lb-prod --static public
# POST /query and /api/v1/* now answer from the "lb-prod" entry
```

The connection is read from `./mosql-targets.json` — the file next to
where you start `serve` — so credentials never appear in `argv`, shell
history or process listings:

```json
{
  "lb-prod":    {"type":"layerbase","url":"https://cloud.layerbase.dev/v1/databases/<uuid>","token":"sk_…","dialect":"postgres"},
  "turso-prod": {"type":"turso","url":"https://db-org.turso.io","token":"…"},
  "neon-prod":  {"type":"neon","url":"https://ep-x.y.aws.neon.tech/sql","token":"postgresql://…"},
  "d1-prod":    {"type":"d1","url":"https://api.cloudflare.com/client/v4/accounts/<acct>/d1/database/<db>","token":"…"},
  "ps-prod":    {"type":"planetscale","url":"https://user:pw@aws.connect.psdb.cloud"}
}
```

* **`file` becomes the collection/table name.** Column lists are
  discovered once per table and cached process-wide; a schema that changes
  under you self-heals on the next write.
* **Reads retry, writes don't.** Transient connection failures on reads
  re-establish and retry; a failed write is reported as-is (it may have
  applied — the usual HTTP caveat). One request flies at a time; a
  concurrent one gets an immediate `http client busy` error rather than
  queueing behind a hidden handle.
* **The dashboard browses** (`find`/`insert`/`update`/`delete` all work);
  its schema strip and collections pills use ops target mode does not
  serve yet.
* **Builds:** release binaries ship the `remote` feature; a build without
  `--features remote` does not recognize `--target`. `--target` with
  `--stdio` is refused (`not supported with --stdio yet`).
* **Still no auth.** Loopback stays the trust boundary — `chmod 600` the
  targets file; bearer-token auth remains out of scope.
* CI exercises this end-to-end on every push: `serve --target` REST
  list/get + `/query` over a layerbase-wire mock.

A copy-paste tour lives in
[`examples/mosql-file/serve-target`](../../examples/mosql-file/serve-target/).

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
