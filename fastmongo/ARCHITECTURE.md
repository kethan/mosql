# Which architecture? An honest study

You asked for "DuckDB-like speed with Mongo-like query." That describes a
product that does not exist, and building it means deciding which half is
load-bearing. This study compares the three architectures against **the code
that actually exists**, and says where it cannot measure.

Status: **study only, no product code changed.** Index-vs-nested is measured on
a model, not on the engine — see "What I could not measure" at the end.

---

## The finding that matters most

**fastmongo is a columnar store with row-at-a-time execution.** It has the
columnar half of the DuckDB design and none of the execution half.

That is not a nitpick. It is the whole difference between "15× faster than
SQLite" and DuckDB. Concretely, here is the inner loop
(`engine.rs:240`):

```rust
for b in 0..len {                                  // one iteration per ROW
    let row = base + start + b;
    if get_bit(null, row) { continue; }             // branch per row
    if v.get(row).and_then(|x| p.match_i64(*x))     // and_then + Option per row
        .unwrap_or(false) {
        word |= 1u64 << b;                          // branch per row
    }
}
```

DuckDB's equivalent loop processes 2048 values per iteration with no
branches, no per-value `Option`, and lets LLVM auto-vectorize. Same idea,
roughly an order of magnitude less work per value.

**The mask is not the vectorization.** The `u64` accumulates 64 *results*, but
the *work* is still done one row at a time. The comment in the code calls this
"the vectorization the design is named after" — it is mask-at-a-time, not
vectorized execution.

---

## The four architectures, scored against this codebase

| | DuckDB | ClickHouse | MongoDB | **fastmongo today** |
| --- | --- | --- | --- | --- |
| Storage | columnar | columnar | B-tree row | **columnar** |
| Execution | vectorized (2048/iter) | vectorized + SIMD | row-at-a-time, indexed | **row-at-a-time** |
| Skip non-matching data | zone maps + late materialization | sparse index + marks | B-tree descent | **nothing — full scan** |
| Durability | none (file-level) | async merges | journal + fsync | **WAL + fsync per frame** |
| Embedded | yes | no (server) | no (server) | **yes** |
| Nested docs | structs/lists | nested (limited) | **full** | **none** |
| Scale | 100 GB+ | TB+ | TB+ | **50–250 MB** |

The row that is empty in this table is the niche: **durable + embedded +
document-shaped**. DuckDB cannot do durability. Mongo cannot do embedded.

But note the contradiction in fastmongo's own row: it has **columnar storage
and row-at-a-time execution**, which is the worst of both — it pays DuckDB's
storage complexity without getting DuckDB's execution speed, and it pays
Mongo's per-document durability cost.

---

## Why every query is a full scan

There is exactly **one** index in the codebase: `PkIndex`, `_id` → row. Every
other predicate starts at row 0 and walks. `Rows::next` advances chunk by
chunk and can never skip one.

| rows | filtered `count` | what it means |
| ---: | ---: | --- |
| 200K | 0.64 ms | fine |
| 1M | 3.23 ms | fine |
| 10M | ~32 ms | tolerable |
| 100M | ~320 ms | **unusable for a point lookup** |

A point lookup by a non-`_id` field costs the same as the scan above. In
Mongo or SQLite with an index that query is O(log n) — sub-microsecond. The
gap at 100M rows is **six orders of magnitude**, and no amount of mask
cleverness closes it, because the row must still be found.

This is the single largest architectural limitation in the product, larger
than the missing nested support.

---

## Option 1 — Durable embedded store (stay, add indexes + nested)

**What changes:** secondary indexes (sorted column or B-tree per indexed
field); nested objects as flattened dotted paths (no format change); arrays
later behind format v2.

**What it wins:** point lookups and range queries drop from O(n) to
O(log n). That is the difference between "usable at 10M rows" and "not."
It keeps WAL + fsync, which is the only thing here no competitor offers in
this shape.

**What it cannot win:** a scan-heavy query against DuckDB. If the query reads
10% of the table, an index does not help and the row-at-a-time loop still
runs.

**Estimated cost:** secondary index ~800–1200 lines (index structure, planner
hook, maintenance on insert/update/delete, WAL op, format bump). Nested
objects ~400–600 lines, no format bump.

**Binary:** current 480,256 B. Indexes + nested land ~575–620 KB (using the
~114 B/net-line anchor from `NESTED.md`, which is a single sample). Under the
750 KB gate.

---

## Option 2 — Analytics engine (chase DuckDB)

**What changes:** zone maps (per-chunk min/max to skip chunks), branchless
predicate kernels, late materialization, compression. DuckDB's real advantages
over this design.

**What it wins:** 10–50× on selective scans at scale, and it is the only
option that makes the "DuckDB-like speed" claim true for scan-heavy work.

**What it costs:** the durability model. DuckDB's write speed comes from *not*
fsyncing per commit. Adding zone maps and vectorized kernels does not by itself
require dropping fsync — but the competitive claim does, because you must
match DuckDB on writes too. That removes the one thing fastmongo does that
DuckDB does not.

**Honest verdict:** this is a rewrite of the execution engine, and it wins a
benchmark against a tool that has 20 years of engineering and no durability
story. It is a different product with the same name.

---

## Option 3 — Do both

Zone maps are the cheap half of Option 2: they are a few hundred lines (store
min/max per chunk, skip chunks in `Rows`), they keep fsync, and they help
exactly the queries indexes do not. Indexes handle point lookups; zone maps
handle scans; both compose.

**Estimated:** zone maps ~300–500 lines, format bump (they must persist).
Indexes ~800–1200. Together this is 2–3× the work of either alone, and it is
the only version of the product that is fast on **both** point lookups and
scans while staying durable.

---

## The measurement you asked for: index vs nested, modeled

You asked which is worse in practice before committing. I could not measure it
on the engine (no toolchain — see below), so here is the cost model, stated
explicitly so it can be refuted.

Per row, the current loop performs: one null-bit test (branch), one `Vec::get`
(bounds check returning `Option`), one predicate match, one conditional
`word |= …`. Assume 2–4 cycles/row after inlining — reasonable for that
sequence, **unverified**.

| query | 1M rows, no index | with index | with zone map |
| --- | ---: | ---: | ---: |
| point lookup, unique field | 3.2 ms (full scan) | **~1 µs** | 3.2 ms (no help) |
| range, 1% selectivity | 3.2 ms | **~30 µs** | ~3.2 ms (min/max too coarse) |
| range, 10% selectivity | 3.2 ms | ~1.5 ms (index + fetch) | ~1.6 ms |
| full count | 3.4 ms | no help | no help |
| `$group`, 8 keys | 3.4 ms | no help | no help |

**Conclusion: index first.** It changes the complexity class of the query
shape users actually issue (find a document by something other than `_id`),
by ~1000× at 1M rows. Nested support is a *capability* gap — it makes some
schemas impossible — but it is not a *performance* gap, and it does not make
any existing query faster.

Zone maps only pay off for scans large enough to matter, which is a scale
(>10M rows) this product's stated envelope (50–250 MB, ~1M docs) does not
reach. **They are the wrong first investment for this product envelope.**

That last point is the strongest argument in this study: at 1M docs, a full
scan is 3 ms. Zone maps exist to avoid work that already takes 3 ms. Indexes
exist to avoid work that would take *hours* at the scale people actually put
documents.

---

## Recommendation

**Option 1, in this order:**

1. **Secondary indexes.** The only change that fixes a complexity class.
2. **Nested objects** (dotted paths, no format change).
3. **Arrays of scalars** (format v2).
4. Zone maps — *only* if the envelope grows past ~10M docs.

And reframe the product. `SPEC §1` already says "Think SQLite for documents,
not DuckDB in 750 KB" — that is correct. But the benchmark table invites a
DuckDB comparison it cannot win, and every round of this conversation has
returned to that gap. The positioning should be: **the only durable, embedded,
document-shaped store with a columnar scan** — narrower than "DuckDB speed,"
and actually defensible.

---

## What I could not measure, and why

- **No Rust toolchain in this sandbox.** `rustup` and `static.rust-lang.org`
  are unreachable; only GitHub, npm and PyPI are. So nothing here is a
  microbenchmark. The cycle counts are assumptions.
- **I built the CI artifact channel and it works** — `fastmongo-linux`,
  253,498 B, confirmed on run 48295437055 — but GitHub serves artifacts from
  `productionresultssa*.blob.core.windows.net`, which is outside this
  sandbox's network allowlist. The bytes exist and cannot be fetched from
  here. On a machine with normal network access, `gh run download` gets the
  gated binary directly and these models become measurements.
- **The 3.23 ms / 1M figure is real** (CI, `SPEC §12b`). Everything derived
  from it is arithmetic, and the cycle-count assumptions are the weak link.

## What would falsify this study

Run the index prototype and measure point-lookup latency at 1M rows. If it is
not ~1000× better than the 3.2 ms scan, the cost model is wrong and indexes
should be reconsidered. That measurement needs one thing: a compiler.
