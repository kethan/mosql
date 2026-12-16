# The platform as an image.
#
# Two stages: one that compiles the binary, and one that carries it.
# The runtime stage holds the platform and the two things it needs from
# the operating system — `curl`, which is how the build talks HTTPS
# without a TLS stack of its own, and the certificate bundle `curl` needs
# to trust an answer.
#
# The build context is the **repository root**, not this directory: the
# crate depends on three siblings by path — `rust/`, `uflite/` and
# `mosql-core/` — and a context that does not carry them cannot build it.
#
#   docker build -f nanobase/Dockerfile -t nanobase:latest .
#   docker run --rm -p 8090:8090 -v nanobase-data:/data nanobase:latest
#
# The SQLite engine is compiled from the vendored amalgamation in
# `nanobase/vendor/`, so the build stage needs a C compiler and `ar` —
# both of which the Rust image has.

# ------------------------------------------------------------------ build ---
FROM rust:1-bookworm AS build

WORKDIR /src

# The whole tree first, and the dependencies fetched from it. The sources
# are copied again below, so this layer is about the registry: the
# cryptographic primitives and the HTTP request parser are downloaded
# once and kept, however often the platform's own source changes.
#
# `--locked` is deliberate: the lock file is committed, and a build that
# resolves a different version of a dependency is not the build that was
# tested.
COPY rust/ /src/rust/
COPY uflite/ /src/uflite/
COPY mosql-core/ /src/mosql-core/
COPY nanobase/ /src/nanobase/
RUN cargo fetch --locked --manifest-path /src/nanobase/Cargo.toml

# The sources, and the build. The binary is the whole platform.
COPY rust/ /src/rust/
COPY uflite/ /src/uflite/
COPY mosql-core/ /src/mosql-core/
COPY nanobase/ /src/nanobase/
RUN cargo build --locked --release --manifest-path /src/nanobase/Cargo.toml --bin nanobase

# ---------------------------------------------------------------- runtime ---
FROM debian:bookworm-slim AS runtime

# `curl` is the platform's HTTPS client — the build has no TLS stack of
# its own, and every server has `curl`. `ca-certificates` is what makes
# an answer from a bucket trustworthy. `tini` is the init: the platform
# runs a listener and a thread, and a signal that reaches the process
# group rather than the process is what lets it shut down in order.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl tini \
    && rm -rf /var/lib/apt/lists/*

# The platform runs as a user of its own: it writes its state to a
# volume, and a root-owned file in a mounted volume is a nuisance for
# whoever has to read it.
RUN useradd --system --create-home --home-dir /home/nanobase --uid 10001 nanobase

COPY --from=build /src/nanobase/target/release/nanobase /usr/local/bin/nanobase

# The state: the platform's own catalog, and each app's rows and files
# beside it. One volume, one directory, so that a backup is one `tar`.
ENV NANOBASE_DATA=/data/nanobase.db \
    NANOBASE_HOST=0.0.0.0 \
    NANOBASE_PORT=8090
RUN mkdir -p /data && chown -R nanobase:nanobase /data
VOLUME ["/data"]

USER nanobase
WORKDIR /data

# The health check is the platform's own: `/api/health` answers without
# a credential, and a service that answers it is up.
EXPOSE 8090

HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
    CMD curl -fsS "http://127.0.0.1:${NANOBASE_PORT}/api/health" || exit 1

ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/nanobase"]
CMD ["serve"]
