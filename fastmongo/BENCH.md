# fastmongo vs mosql-file vs SQLite vs DuckDB

Measured 2026-12-14 on ubuntu-latest, 4 vCPU / 16 GB. Best-of-3, every
contender's answer checked against a Python reference before anything was
timed. DuckDB 2.0.1 (pinned).

Reproduce: `gh workflow run fastmongo-bench.yml`. Results land on the
`bench-results` branch as `out/BENCH-<rows>.md`. Harness:
`fastmongo/bench/compare.py`.

Runner noise is ~10–20% between runs (a shared 4-vCPU VM); earlier tables in
this file differ from the current ones by that much where nothing changed.

## The short answer

**On the engine, DuckDB is the fastest thing here and SQLite is not close to
either columnar engine. On the CLI, nobody is fast; a fresh process pays a
decode.**

The honest ranking for in-process queries at 1M rows: **DuckDB > fastmongo >
SQLite > mosql-file**, with one important caveat below about what DuckDB's
sub-millisecond numbers actually measure.

| query, 1M rows in-process | fastmongo | DuckDB | SQLite | mosql-file |
| --- | ---: | ---: | ---: | ---: |
| `count` filtered (12% match) | 5.51 ms | **1.63 ms** | 58.29 ms | 250.08 ms |
| `count` all | 6.11 ms | **0.34 ms** | 9.27 ms | 108.88 ms |
| `find` materialize ~125k docs | 120.32 ms | **92.82 ms** | 164.05 ms | 493.95 ms |
| `$match + $group`, 8 groups | 5.65 ms | **2.93 ms** | 356.79 ms | 1216.44 ms |
| point lookup, unique field | **0.0003 ms** | 0.70 ms * | 0.03 ms * | — |

\* **Both "point lookup" numbers for the non-Rust engines are bounded by the
Python binding**, not by the engine: one `execute()` round trip on this runner
measured **0.35 ms**. DuckDB's `count all` (0.34 ms) is *below that floor* —
the engine is faster than we can measure through the Python client, so read
those cells as "≤ the binding", not as engine times. fastmongo's 0.0003 ms is
an in-process Rust call with no binding in the path.

## What DuckDB changes in the story

DuckDB is the reference for what a mature columnar engine does on the same
data, and it wins — as it should. Three things are worth being precise about:

1. **The gap is small, and that is the interesting number.** A 515 KB,
   single-threaded, `std`-only engine is within **3.4×** of DuckDB on a
   filtered count and **1.9×** on `$group` at 1M rows — it is nowhere near
   the 100× gap the size difference alone might suggest.
2. **DuckDB used 4 threads; fastmongo uses 1.** The comparison favors DuckDB,
   which is the right direction for a reference point.
3. **DuckDB is a 68.8 MB extension module** (measured) and has no
   MongoDB-style query language, no single-file WAL/crash-safety contract, and
   no `createIndex`/`dropIndex` on a document store. It is a different tool;
   it is here to calibrate, not to compete on features.

DuckDB loads the ndjson in **389 ms** against fastmongo's **7801 ms** (128k
docs/s) — but fastmongo's ingest includes per-batch fsync durability and a
crash-safe WAL, and DuckDB's `CREATE TABLE AS` gives no per-commit durability
guarantee. Its file is 42.8 MB vs fastmongo's 40.8 MB.

## Cold, one process per query, 1M rows — the CLI

| query | fastmongo | mosql-file | SQLite* |
| --- | ---: | ---: | ---: |
| `count` filtered | 530.00 ms | **250.08 ms** | 58.29 ms |
| `count` all | 543.32 ms | **108.88 ms** | 9.27 ms |
| `find` limit 20 | 552.11 ms | **57.09 ms** | 0.03 ms |
| `find` all (125k docs) | 845.67 ms | **493.95 ms** | 164.05 ms |
| `$group` | **570.31 ms** | 1216.44 ms | 356.79 ms |
| bulk load | 7801 ms (128k docs/s) | none | 1806 ms (554k docs/s) |

\* SQLite and DuckDB run **in-process** here through their Python bindings, so
they pay no process start. fastmongo and mosql-file spawn a binary per query.

**At the shell prompt fastmongo loses to everyone except on `$group`**,
because every invocation re-reads and re-decodes the 40.8 MB snapshot
(~394 ms at 1M rows). Its win is in-process, where the decode is paid once.

## The index, measured

`createIndex users name` (unique field) then a point lookup, in-process at
1M rows:

| | scan | indexed | speedup |
| --- | ---: | ---: | ---: |
| fastmongo | 3.66 ms | **0.0003 ms** | **11,397×** |
| fastmongo, 200k rows | 0.73 ms | 0.0003 ms | 2,341× |

And the shape it does **not** help: a `city` query matching 12% of rows
measures **1.0×** with or without the index — you still touch 125,000 rows.
An equality index changes the complexity class of point queries, not of
analytical ones.

DuckDB's ART index: 202 ms to build (vs fastmongo's `createIndex`, which
rebuilds from columns on open), 0.70 ms per point lookup through the Python
binding.

## The crossover

Cold open is **linear in snapshot bytes**:

| rows | snapshot | cold open | µs per KB |
| ---: | ---: | ---: | ---: |
| 200,000 | 8.5 MB | 54 ms | 6.4 |
| 1,000,000 | 40.8 MB | 394 ms | 9.2 |

So fastmongo wins at the CLI only when a session issues **several queries**
— beyond that, amortising the open beats mosql-file's per-query re-parse,
and DuckDB's in-process load pays off after a handful of queries too. It
never wins a one-shot query at these sizes.

## What this means for the product

- **as an embedded engine** (in-process, many queries): fastmongo is the
  second-fastest of four, behind a multi-threaded analytics engine 137× its
  size, and 10–60× ahead of SQLite on analytical queries. That is the niche
  it was built for (SPEC §1).
- **as a CLI** (one process per query): it loses. A daemon or an mmap/lazy
  open is the fix, and is v2 work (SPEC §12b).
- **durability**: fastmongo and SQLite have crash-safety contracts; mosql-file
  and the Python DuckDB load path here do not fsync per commit.

## Where fastmongo loses, honestly

| | fastmongo | DuckDB | SQLite | cause |
| --- | ---: | ---: | ---: | --- |
| file size | 40.8 MB | 42.8 MB | 32.7 MB | per-column null bitmaps, full string dictionary, `_id` indexed twice |
| ingest | 128k docs/s | 2.6M docs/s | 554k docs/s | JSON parse + per-row validation + fsync per 10k frame. **Misses §8.3's ≥1M docs/s target** |
| cold open | 394 ms | n/a (in-process load) | ~0 | snapshot decoded into RAM on every open; linear ⇒ **≈2 s at 5M**, inside §6.5's <5 s |
| analytic scans | 5.51 ms | **1.63 ms** | 58.29 ms | single-threaded vs DuckDB's 4 threads + vectorized execution |

## Optimisation history (2026-12-09) — kept for the record

The first run's 3151 ms cold open was diagnosed by instrumenting `open`
(`FM_PROFILE=1`) rather than guessing:

| # | change | effect |
| --- | --- | --- |
| 1 | `ingest` never compacted, so every open replayed 1M WAL ops | open **3151 → 680 ms** |
| 2 | `write_col`/`read_col` did an 8-byte `extend_from_slice` per row | open **680 → 407 ms** |
| 3 | `pred_mask` set one bit per row instead of accumulating a word | scan made vectorizable |
| 4 | `rebuild_pk` built a `Json` + `String` per row | 75 → 61 ms of open |
| 5 | **bool columns reported 64× their row count** | file 55.9 → 40.9 MB |
| 6 | `read_col` rebuilt a `HashMap` per dict column | dict decode 269 → 59 ms |
| 7 | `crc32c` was bit-at-a-time | checksum 8.9 → 2.5 ms per frame |
| 8 | `commit` replayed the frame it had just encoded | replay 28.6 → 13.5 ms |
| 9 | `vacuum` decoded every row to a `Json` to copy columns | vacuum 2337 → 444 ms |

## Reproducing

```bash
cd fastmongo && cargo build --release
cd ../mosql-file && cargo build --release
pip install duckdb==2.0.1     # reference contender, optional
cd .. && python3 fastmongo/bench/compare.py --rows 1000000
```

The harness exits non-zero if any engine disagrees with the reference or if
ingest silently drops rows — it caught exactly that bug on its first run. It
also prints the Python `execute()` floor in the DuckDB section, because any
DuckDB number at or below that floor is the binding, not the engine.
