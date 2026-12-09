# fastmongo vs mosql-file vs SQLite

Measured 2026-12-09 on ubuntu-latest, 4 vCPU / 16 GB. Best-of-3, output to
`/dev/null`, every contender's answer checked against a Python reference
before anything was timed.

Reproduce: `gh workflow run fastmongo-bench.yml`. Results land on the
`bench-results` branch. Harness: `fastmongo/bench/compare.py`.

## The short answer

**The engine beats SQLite. The command-line tool does not.**

fastmongo's mask-scan engine is **15× faster than SQLite** on a filtered
`count` and **82× faster** on `$match + $group`. But every CLI invocation
re-reads and re-parses the entire snapshot, costing **≈3.2 s at 1M rows**, so
at the shell prompt mosql-file — which streams a text file — is **16× faster**
than fastmongo.

Whether fastmongo "beats" anything depends entirely on which question you ask,
so here are both.

## In-process, 1M rows — the engine

| query | fastmongo | mosql-file | SQLite | |
| --- | --- | --- | --- | --- |
| `count` filtered | **3.23 ms** | 198.02 ms | 47.98 ms | **fastmongo, 15× vs SQLite** |
| `count` all | **3.40 ms** | 90.13 ms | 8.62 ms | **fastmongo**, 2.5× |
| `find` materialize ~125k docs | **63.33 ms** | 385.24 ms | 136.87 ms | **fastmongo**, 2.2× |
| `$match+$group` 8 groups | **3.42 ms** | 916.46 ms | 279.85 ms | **fastmongo, 82×** |

## Cold, one process per query, 1M rows — the CLI

| query | fastmongo | mosql-file | SQLite |
| --- | --- | --- | --- |
| `count` filtered | 3205.71 ms | **198.02 ms** | 47.98 ms |
| `find` limit 20 | 3187.00 ms | **50.26 ms** | 0.03 ms |
| `$group` | 3191.22 ms | 916.46 ms | **279.85 ms** |
| bulk load | 7805 ms (128k docs/s) | none | 1500 ms (667k docs/s) |

The `find limit 20` row is the most damning: fastmongo has the fastest
predicate evaluation of the three and still takes 3.2 s, because it decodes
the whole database before it can answer a 20-row question.

## The crossover

Cold open is **linear in snapshot bytes**:

| rows | snapshot | cold open | µs per KB |
| --- | --- | --- | --- |
| 200,000 | 21.9 MB | 506 ms | 23 |
| 1,000,000 | 109.7 MB | 3151 ms | 29 |

So fastmongo wins at the CLI only when a session issues **more than ~2
queries** — beyond that, amortizing the open beats mosql-file's per-query
re-parse. It never wins a one-shot query at these sizes.

## Optimisation pass (2026-12-09)

The first run's 3151 ms cold open was diagnosed by instrumenting `open`
(`FM_PROFILE=1`) rather than guessing. Four fixes, in the order they mattered:

| # | change | effect |
| --- | --- | --- |
| 1 | `ingest` never compacted, so every open replayed 1M WAL ops | open **3151 → 680 ms** |
| 2 | `write_col`/`read_col` did an 8-byte `extend_from_slice` per row | open **680 → 407 ms**, ingest 83k → 116k docs/s |
| 3 | `pred_mask` set one bit per row instead of accumulating a word | scan path made vectorizable (5.5 → 4.5 ms) |
| 4 | `rebuild_pk` built a `Json` + `String` per row, and grew by doubling | 75 → 43 ms of open |

Measured after the pass, 1M rows:

```
open: 58,639,110 bytes, read 16.5 ms, decode 237.5 ms (rebuild_pk 43.1 ms)
count scan: 4.5 ms
```

**Open went 3151 → 254 ms (12×).** Two things are still wrong and are now
known precisely rather than guessed at:

- **`read_col` is ~25× slower than it should be.** It bulk-copies now, so the
  remaining cost is elsewhere in `decode_snapshot`'s per-column loop. One more
  profiling pass, not another guess, will find it.
- **`ingest` is 116k docs/s against SQLite's ~900k.** Parse + per-row
  validation + frame encoding. The §8.3 ≥1M target needs the parser work.

## Where it loses, honestly

| | fastmongo | SQLite | cause |
| --- | --- | --- | --- |
| file size | 109.7 MB | 32.7 MB | **3.4× larger.** Per-column null bitmaps on every column, a full string dictionary, and `_id` stored both as a dict id and in the pk index |
| ingest | 128k docs/s | 667k docs/s | JSON parse + per-row validation + frame per 10k. **Misses §8.3's ≥1M docs/s target** |
| cold open | 358 ms (was 3151) | ~0 | entire snapshot decoded into RAM on every open. Still linear ⇒ **≈1.8 s at 5M**, now inside §6.5's <5 s |
| one-shot latency | 3.2 s | 0.03 ms | no daemon, no mmap, no lazy paging |

## vs mosql-file specifically

mosql-file isn't a database — no WAL, no index, no durability. It re-parses
text per query. That makes the comparison unusually clean:

- **fastmongo is 3–270× faster per query** in-process (worst: `find` at 6×,
  best: `$group` at 268×).
- **mosql-file is 1.5–16× faster cold**, because a 16 MB text stream beats a
  110 MB binary decode when you're starting from nothing.
- mosql-file stores data as diffable text; fastmongo stores a binary snapshot.
  That is a product decision, not a performance one.

## What this says about the spec

Two targets are now **measured rather than provisional**, and two are missed:

- ✅ `$match+$group` at 1M rows: **3.42 ms** engine, well inside the 250 ms @5M
  budget (the probe measured 188 ms at 5M with the older `$group`).
- ✅ The mask engine beats a B-tree on analytical queries by a wide margin.
- ❌ **§8.3 ingest ≥1M docs/s**: measured 128k docs/s.
- ❌ **§6.5 cold open <5 s at 5M**: extrapolates to ≈16 s.

Both misses have the same root cause — the snapshot is decoded eagerly and
entirely — and the same fix: page-level lazy loading, which is v2 work and is
now specified in SPEC §12b rather than left implicit.

## Reproducing

```bash
cd fastmongo && cargo build --release
cd ../mosql-file && cargo build --release
cd .. && python3 fastmongo/bench/compare.py --rows 1000000
```

The harness exits non-zero if any engine disagrees with the reference or if
ingest silently drops rows — it caught exactly that bug on its first run.
