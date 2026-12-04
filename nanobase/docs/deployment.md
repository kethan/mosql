# Deploying Nanobase

Nanobase is one binary and one directory. That is the whole deployment:
there is no runtime to install, no application server to configure, and no
database to provision for the platform's own state — the platform's catalog
is a SQLite file beside the applications' data.

This guide covers the container image, the plain binary, the settings an
operator has to decide, and the things that are worth checking before the
traffic arrives.

---

## 1. The container image

The image is built from the repository root, because the platform crate
depends on three siblings by path:

```bash
docker build -f nanobase/Dockerfile -t nanobase:latest .
```

The build stage compiles the platform and the vendored SQLite amalgamation;
the runtime stage carries the binary, `curl` (which is how the platform
speaks HTTPS — it has no TLS stack of its own) and the certificate bundle
that makes an answer from a bucket trustworthy. The image runs as a user of
its own, and writes to one directory.

The repository carries a compose file for the deployment:

```bash
docker compose -f docker-compose.prod.yml up -d --build
docker compose -f docker-compose.prod.yml logs -f nanobase
```

It is kept apart from the ordinary `docker-compose.yml`, which is the
*test* fixture — PostgreSQL, MySQL and MongoDB for the suites.

The published image is `ghcr.io/kethan/mosql:latest`, and every release
tag has its own:

```bash
docker pull ghcr.io/kethan/mosql:v1.0.0
```

---

## 2. The plain binary

A release is a tarball per platform, with a checksum file beside it.

```bash
# Linux
curl -LO https://github.com/kethan/mosql/releases/latest/download/nanobase-linux-x86_64.tar.gz
sha256sum -c SHA256SUMS.txt
tar xzf nanobase-linux-x86_64.tar.gz
sudo install -m 0755 nanobase-linux-x86_64/nanobase /usr/local/bin/nanobase
```

Then:

```bash
nanobase init --data /var/lib/nanobase/nanobase.db
nanobase serve --data /var/lib/nanobase/nanobase.db --host 0.0.0.0 --port 8090
```

`init` asks for the owner's email and password and refuses to run twice: the
platform has exactly one owner account, and that account can do everything.
The password is never stored — what lands in the database is a PBKDF2 hash
with a random salt, and the iteration count is stored beside it so that it
can be raised later without invalidating the passwords already issued.

### As a service

```ini
# /etc/systemd/system/nanobase.service
[Unit]
Description=Nanobase
After=network.target

[Service]
Type=simple
User=nanobase
Group=nanobase
ExecStart=/usr/local/bin/nanobase serve --data /var/lib/nanobase/nanobase.db
Environment=NANOBASE_CORS_ORIGINS=https://app.example.com
Restart=always
RestartSec=2

[Install]
WantedBy=multi-user.target
```

---

## 3. What an operator decides

Everything below is a setting, an environment variable, or a flag. Nothing
below has a default that has to be right for the public internet.

| setting | flag | environment | what it is |
|---|---|---|---|
| the platform's state | `--data` | `NANOBASE_DATA` | the SQLite file. `./data/nanobase.db` by default. |
| the address | `--host` | `NANOBASE_HOST` | `0.0.0.0` by default: this is a server. |
| the port | `--port` | `NANOBASE_PORT` | `8090` by default. |
| the browser's rules | `--cors` | `NANOBASE_CORS_ORIGINS` | a comma-separated list of origins. Empty means the platform's own policy: closed. |
| the rate limit | `--rate-limit` | `NANOBASE_RATE_LIMIT` | requests per minute, per client. `0` is no limit. |
| the console | `--no-console` | — | the console is served unless this is given. |
| the platform's state, elsewhere | `--db-url` | `NANOBASE_DB_URL` | a database reached over the network, instead of the local file. |
| its credential | `--db-token` | `NANOBASE_DB_TOKEN` | the token for that database. |

The secrets an application's document points at are read from the
environment as well, under the name the document names. Every environment
variable beginning with `SECRET_` is available, and these are the ones the
platform fills in by itself when a document does not name them:

| the reference in the document | the environment |
|---|---|
| `${SECRET_DATA_DB_URL}` | the URL of the application's own database |
| `${SECRET_DATA_DB_TOKEN}` | its credential |
| `${SECRET_S3_ACCESS_KEY}` | the bucket's access key |
| `${SECRET_S3_SECRET_KEY}` | the bucket's secret key |
| `${SECRET_JWT_SECRET}` | the secret the application's own tokens are signed with |
| `${SECRET_<PROVIDER>_CLIENT_ID}` | an OAuth provider's client id |
| `${SECRET_<PROVIDER>_CLIENT_SECRET}` | an OAuth provider's client secret |

A document that carries a secret by value is refused by the plan endpoint —
a plan holds no secret — and a reference is kept as the reference it is.

---

## 4. Behind a reverse proxy

The platform speaks plain HTTP and expects something in front of it to
terminate TLS. The two things that matter in the proxy's configuration are
the body size and the timeout.

```nginx
server {
    listen 443 ssl http2;
    server_name api.example.com;

    ssl_certificate     /etc/letsencrypt/live/api.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/api.example.com/privkey.pem;

    # The upload limit is the application's own, but the proxy has to
    # allow what the application allows.
    client_max_body_size 25m;

    location / {
        proxy_pass         http://127.0.0.1:8090;
        proxy_http_version 1.1;
        proxy_set_header   Host $host;
        proxy_set_header   X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header   X-Forwarded-Proto $scheme;
        proxy_read_timeout 300s;
    }
}
```

The console is served by the same process, at `/`. It is the platform's own
administration surface, so it is worth deciding whether it is reachable from
the internet at all; `--no-console` turns it off, and the proxy can refuse
`/` while passing everything else.

---

## 5. The state, and the backup

The platform's own state and an application's rows are two decisions, and
they are separate:

* the platform's catalog — one SQLite file, named by `--data`;
* an application's rows and files — beside it, under `apps/<app id>/`, or
  wherever that application's own configuration says.

With the default layout, one directory holds everything, and a backup is one
`tar`:

```bash
docker run --rm -v nanobase-data:/data -v "$PWD":/backup alpine \
  tar czf /backup/nanobase-backup.tgz -C /data .
```

To restore, put the archive back and start the platform again.

The catalog can also live in a database reached over the network — a
serverless PostgreSQL, a Turso, a D1 — with `NANOBASE_DB_URL`. That is the
answer for a deployment with more than one process: the SQLite file is
written by one process at a time, and the file lock is what keeps two of
them apart.

---

## 6. Health, and what it says

`GET /api/health` answers without a credential:

```bash
$ curl -fsS http://127.0.0.1:8090/api/health
{"status":"ok","version":"..."}
```

That is what the container's health check asks, and what a load balancer
should ask. It says the process is up and serving; it does not say that
every application behind it can reach its own database. For that, the
platform has a check of its own —
`POST /api/v1/management/config/check` answers whether a proposed
configuration is valid and whether the services it touches answer, apart.

---

## 7. Releasing

A release is a tag:

```bash
git tag v1.0.0 && git push origin v1.0.0
```

The release workflow builds the binary for Linux (x86-64 and arm64), macOS
(x86-64 and arm64) and Windows, builds the container image, and writes a
GitHub release with the archives and their checksums. The image is pushed to
`ghcr.io/kethan/mosql` with the version and with `latest`.

The crates.io publication is a separate step and comes first: the platform
crate depends on two sibling crates by path, and `cargo publish` will not
publish a crate whose dependencies are not on the registry yet.

```bash
./scripts/publish-all.sh              # every crate, in order
./scripts/publish-all.sh --dry-run    # what cargo would do
./scripts/publish-all.sh --skip-taken # the crates whose names are free
```

The order is the point: each crate waits for the registry to say the one
before it is there, because the next one will not resolve until it is.
The credential is the one cargo already has — `~/.cargo/credentials.toml`
or `CARGO_REGISTRY_TOKEN`.

One crate cannot be published under its own name: `better-auth-core`
belongs to somebody else. `mosql-auth` is free, and the rename changes
the package name and every `use better_auth_core::` — so it is the
decision to make, not one to make here. `--skip-taken` publishes the
five crates that do not depend on it.

The image is built before the tag as well: the image workflow builds it,
starts it, and asks it for its health — so a Dockerfile that does not
build, or a binary that does not start, is caught while it can still be
changed rather than at the moment somebody cuts a release.

---

## 8. Before the traffic arrives

A short list, in the order that catches the most:

- [ ] **The owner has a real password.** `nanobase init` asks for it, and
      it is the only credential that can do everything.
- [ ] **The platform is not reachable as an anonymous admin.** The owner's
      session token is a bearer token; it belongs in a secret manager and
      nowhere else.
- [ ] **CORS says who may call the API.** The default is closed, which is
      right for a server-to-server deployment and wrong for a browser one.
- [ ] **The rate limit is set.** `NANOBASE_RATE_LIMIT=600` is a reasonable
      first number; `0` is no limit at all.
- [ ] **The catalog is on a volume that is backed up**, or in a database
      that is.
- [ ] **The health check is wired to the orchestrator**, so that a
      platform that has stopped answering is taken out of rotation.
- [ ] **The console is decided about**: reachable, or refused by the proxy.
- [ ] **The secrets are in the environment, not in the documents.** A
      document that carries a secret by value is refused by the plan
      endpoint on purpose.
- [ ] **TLS is terminated in front**, and the proxy's body limit is at
      least the upload limit the applications ask for.
