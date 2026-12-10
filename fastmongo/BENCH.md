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

Final numbers after the optimisation pass:

| query | fastmongo | mosql-file | SQLite |
| --- | --- | --- | --- |
| `count` filtered | **153.04 ms** | 220.21 ms | 46.43 ms* |
| `count` all | 151.99 ms | **100.00 ms** | 5.57 ms* |
| `find` limit 20 | 147.74 ms | **46.00 ms** | 0.02 ms* |
| `find` all (125k docs) | **345.65 ms** | 413.97 ms | 141.71 ms* |
| `$group` | **152.45 ms** | 1023.35 ms | 294.51 ms* |
| bulk load | **6402 ms (156k docs/s)** | none | 1566 ms (638k docs/s) |

\* SQLite runs **in-process** here through the Python binding, so it pays no
process start. fastmongo and mosql-file spawn a binary per query. The SQLite
column is a lower bound for what a daemon-backed store would cost.

**fastmongo beats mosql-file on 3 of 5 query shapes**, and loses on `find
limit 20` and unfiltered `count` — both of which mosql-file answers by
stopping early, while fastmongo decodes the whole snapshot first.

Bulk load is still 4× behind SQLite (156k vs 638k docs/s), but it is now
within 6.4 s of a 1M-document load rather than 11 s, and the remaining cost is
the durability contract rather than waste.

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
| 4 | `rebuild_pk` built a `Json` + `String` per row, and grew by doubling | 75 → 61 ms of open |
| 5 | **bool columns reported 64× their row count** (capacity vs length) | file 55.9 → 40.9 MB, open −15 ms |
| 6 | `read_col` rebuilt a `HashMap` per dict column (1M entries for `name`) | dict decode 269 → 59 ms |
| 7 | `crc32c` was bit-at-a-time (8 rounds/byte) | checksum 8.9 → 2.5 ms per frame |
| 8 | `commit` replayed (re-decoded) the frame it had just encoded | replay 28.6 → 13.5 ms per frame |
| 9 | `vacuum` decoded every row to a `Json` just to copy columns | vacuum 2337 → 444 ms |

Measured after the pass, 1M rows:

```
open: 42,888,114 bytes, read 21.4 ms, decode 133.0 ms (rebuild_pk 61.1 ms)
col _id     int    rows 1000000    3.9 ms
col name    dict   rows 1000000   58.6 ms
col age     int    rows 1000000    3.9 ms
col city    dict   rows 1000000    2.0 ms
col role    dict   rows 1000000    2.0 ms
col active  bool   rows 1000000    0.2 ms
count scan: 5.2 ms
```

**Open went 3151 → 186 ms (17×) and the file 55.9 → 40.9 MB.**

The per-column breakdown was what finally cracked it: timing the *total*
decode hid the fact that one column (`name`, 1M distinct strings) was 76% of
it, and that `active` was claiming 64,000,000 rows. Guessing at memcpy
bandwidth had sent the previous two attempts in the wrong direction.

### Ingest: 91k → 162k docs/s

Ingest was profiled the same way, and again the bottleneck was not where I
expected:

```
ingest: 1000000 docs
  parse          1016.4 ms (983,879 docs/s)   <- already at the §8.3 target
  validate+id     436.6 ms
  stage            25.6 ms
  commit         3475.3 ms (287,745 docs/s)   <- the bottleneck
  compact        1075.2 ms
  total          6156.7 ms (162,425 docs/s)
```

The **parser was never the problem** — it runs at ~1M docs/s, which *meets*
§8.3 on its own. Three things were:

- **`commit` replayed the frame it had just encoded.** `commit_ops` called
  `wal::replay(frame)` after writing it, so every op was decoded twice.
  Applying the staged ops directly is the same transition without the round
  trip (28.6 → 13.5 ms per frame).
- **`crc32c` was bit-at-a-time** — 8 shift/xor rounds per byte, 8.9 ms to
  checksum a 1 MB frame. Now a compile-time 256-entry table (8.9 → 2.5 ms).
- **`vacuum` decoded every row to a `Json` and re-inserted it**, allocating a
  document per row purely to move bytes between columns. It now copies column
  slots directly and renumbers dictionaries (2337 → 444 ms).

Ingest is still below the ≥1M docs/s target, but the remaining cost is
honest: ~1 s of parsing (at target), ~0.44 s of validation, ~3.5 s of
commit. Commit is now the largest term and is bounded by the durability
contract — one CRC and one fsync per 10,000-doc frame.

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
