# serve-target — `mosql-file serve` over a serverless DB

`serve --target <name>` answers the **same REST + `/query` API** as the
local-file server, but every request runs over HTTP against Turso, Neon,
Cloudflare D1, PlanetScale or Layerbase. No local data file: the `file`
field in each request names a **collection/table** in the target.

```
serve-target/
├── mosql-targets.example.json   connection template — copy, fill in, keep out of git
├── api-tour.sh                  curl tour of every supported op (prints, no asserts)
├── e2e-test.sh                  assertive end-to-end test — starts the server, checks
│                                every op over both doors, cleans up, exit 0 = pass
└── README.md
```

## Run

```bash
# 1. copy the template next to where you'll start the server
cp mosql-targets.example.json ../mosql-targets.json   # or ./mosql-targets.json
$EDITOR ../mosql-targets.json                         # real url + token
chmod 600 ../mosql-targets.json                       # it holds secrets

# 2. serve (release binaries ship the `remote` feature;
#    from source: cargo build --release --features remote)
mosql-file serve --target lb-prod --addr 127.0.0.1:8787

# 3. the API is live — from another shell, in this directory:
./api-tour.sh notes        # collection must exist in the target
```

## Test it end to end (laptop)

`e2e-test.sh` is the pass/fail version of the tour: it starts `serve
--target` itself, asserts every op over both doors (health · preflight ·
REST create/get/list/patch/delete · `/query` insert-many/find/find-one/
count/update/delete · rows really gone), then stops the server and removes
the rows it wrote. **Exit 0 means the whole remote path works against your
real target.**

```bash
# from this directory — needs ./mosql-targets.json (see Run above)
# and the collection pre-created (target mode has no DDL):
./e2e-test.sh lb-prod notes

# non-default binary/port:
MOSQL_BIN=/path/to/mosql-file MOSQL_PORT=9000 ./e2e-test.sh lb-prod notes
```

No credentials at hand? The wiring still gets exercised offline the way CI
does it — from `mosql-file/`:

```bash
cargo test --features std-panic,remote --lib          # mock-target tests
cargo test --features std-panic,remote --lib t_remote_rtt_bench -- --ignored --nocapture
```

## What is served

| Route | Over the target |
| --- | --- |
| `POST /query` | `find · find-one · count · insert · update · delete` |
| `GET /api/v1/{c}` … `DELETE /api/v1/{c}/{id}` | list · get · create · replace · patch · remove |
| `GET /health`, `GET /dashboard`, `OPTIONS` (CORS) | unchanged |

Anything else (`aggregate`, `schema`, `collections`, `drop`) answers
`… is not supported with --target yet` — the target wire has no
equivalent, and guessing is worse than refusing.

## Notes

* **Secrets never touch argv.** The provider token lives only in
  `mosql-targets.json`; `--target` takes a *name*.
* **Reads retry, writes don't** — a failed write is reported as-is (it
  may have applied). One request flies at a time; a concurrent request
  gets an immediate `http client busy` error.
* **Column lists are cached** per table for the life of the process, so
  inserts cost one round trip, not two; a schema that changes under you
  self-heals on the next write.
* **Loopback by default, no auth** — same trust boundary as plain
  `serve`. `chmod 600` the targets file; don't bind `--addr 0.0.0.0`
  without a proxy in front.
* CI runs this end-to-end every push (`serve --target` REST list/get +
  `/query` over a layerbase-wire mock), so the wiring is exercised even
  without live credentials.

Full protocol: [`mosql-file/docs/serve-usage.md`](../../mosql-file/docs/serve-usage.md).
