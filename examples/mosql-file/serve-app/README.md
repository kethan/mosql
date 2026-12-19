# serve-app — offline notes app on `mosql-file serve`

One binary serves this page **and** answers the JSON queries it makes —
no Node, no framework, no daemon. The data is `notes.ndjson`, a plain file
you can `cat`, `grep`, `git diff` or back up with `cp`.

```
serve-app/
├── index.html     the whole UI (fetch → POST /query)
├── notes.ndjson   the database (one JSON object per line)
├── api-tour.sh    curl tour of every op
└── README.md
```

## Run

```bash
# grab a binary (or: cargo build --release in mosql-file/)
curl -fsSL -o mosql-file \
  https://github.com/kethan/mosql/releases/latest/download/mosql-file-linux-x86_64-static
chmod +x mosql-file

cd examples/mosql-file/serve-app
../path/to/mosql-file serve --static .
# mosql-serve: http://127.0.0.1:8787/query + static /…/serve-app
```

Open <http://127.0.0.1:8787/> — add, toggle and delete notes; the footer
counts and distinct tags are live queries. Edit `notes.ndjson` in your
editor and reload: the file *is* the database.

## API tour

With the server still running from this directory:

```bash
./api-tour.sh
```

walks every op — `insert-many · find · find-one · count · distinct ·
update · aggregate · schema · collections · drop` — plus `/health`.

## How it lines up

* The page and the API are same-origin, so no CORS dance is needed —
  though the server sends `access-control-allow-origin: *` anyway, so the
  same `index.html` also works opened straight from `file://` against a
  server running elsewhere.
* Every request body is the exact JSON protocol of `mosql-file --stdio`
  (see `mosql-file/docs/serve-usage.md`), so anything you write against
  the HTTP API also works over stdin, and vice versa.
* File paths (`"file": "notes.ndjson"`) resolve against the **server's
  working directory** — that is why the quickstart `cd`s here first.

## Limits (by design)

Loopback-only by default, sequential accept (perfect for one user),
bodies up to 1 MB, no TLS. It is a local, single-user tool — not an
internet-facing server.
