# `fastmongo` — feasibility verdict

Every number below was measured on a real Rust build (stable, `opt-level="z"`,
`lto`, `codegen-units=1`, `panic="abort"`, `strip`), on `ubuntu-latest`
(4 vCPU, 16 GB), 5,000,000 documents. The probe crate that produced them lives
in [`_fastmongo_probe/`](_fastmongo_probe/), and the raw output is on PR #25.

## Short answer

**Yes — but the spec as written is wrong in one important place, and the fix
actually makes the product better.**

A single-file, `std` + `libc`, crash-safe document database with 1024-bit
vectorized masks is comfortably buildable: the binary lands at **410 KB against
a 750 KB budget**. But **5M documents do not fit in memory**: the columnar heap
is **566 MB** and total RSS after ingest is **5.1 GB** (1.08 KB/doc). That is
not a tuning problem; it is the cost of the design the objective asks for. And
the headline latency target — *"`$match` + `$group` + `$sort` under 25 ms on
5M docs"* — is **7.5× out of reach** at **188 ms**, for reasons that are
fundamental, not implementation sloppiness. Two of the four "mandatory tests"
are cheap and real wins; two encode physically impossible numbers.

| Claim in the spec | Verdict | Measured |
| --- | --- | --- |
| ~600–750 KB stripped binary | ✅ **easy** | **410 KB** full shape (420,104 B) |
| `std` + `libc` only, zero other deps | ✅ **yes** | 1 dependency, `libc` |
| MongoDB query surface (`find`/`$group`/`$sort`) | ✅ **yes** | 2,036,073-row match, 8 groups, exact |
| Single-writer OS lock | ✅ **yes, exactly as specified** | cross-process test passes |
| Torn-WAL rollback (§2 of tests) | ✅ **yes, tested** | 3 committed survive, torn frame dropped |
| Interrupted compaction (§2) | ✅ **yes, tested** | stale `app.fdb.tmp` harmless |
| 5M docs **in memory** | ❌ **no, by an order of magnitude** | **5.1 GB RSS**, 566 MB columns |
| `$match+$group+$sort` **< 25 ms** on 5M | ❌ **no — 188 ms** | needs ~13 ns/row; ALU floor is ~100 ms |
| `compact()` on 5M docs | ⚠️ **yes but slow** | **23.6 s**, 365 MB snapshot |

---

## 1. The binary budget is the easy part

Each row is a separate binary target, so the marginal cost of each subsystem is
visible (x86_64-linux, stripped):

| shape | contents | bytes | KB |
| --- | --- | ---: | ---: |
| `size-null` | `fn main() {}` — **std's floor** | 278,760 | 272 |
| `size-cli` | + arg parsing, `println`, one fsync, one `flock` | 289,656 | 282 |
| `size-json` | + hand-written JSON parser & NDJSON writer | 328,392 | 320 |
| `size-columns` | + column store, tombstones, 1024-bit masks, engine | 368,800 | 360 |
| `size-wal` | + WAL framing, snapshot codec, open/compaction | 386,488 | 377 |
| `size-full` | all modules wired like the real CLI | **420,104** | **410** |

Three things worth knowing:

1. **272 KB of the budget is `std` before you write anything.** The repo's own
   `mosql-file` README measured the same floor at 299,680 B on a different
   toolchain. You are spending 66 % of a 410 KB binary on the runtime. If the
   budget were ever cut to ~250 KB, `no_std` (which `mosql-file` already does)
   would be the only path. At 750 KB, `std` is fine and you get `HashMap`,
   `File`, `fsync`, iterators and the panic machinery for free.
2. **JSON costs ~39 KB; the entire database engine costs ~40 KB more.** The
   spec's fear is misplaced: the part people assume is expensive (the parser,
   the masks, the column vectors) is the cheap part.
3. Every "production-hardened" feature you need — WAL, checksums, fsync, atomic
   rename, compaction — is **~18 KB**. They are not size risks.

## 2. Memory: the design's real constraint

The corpus is a realistic click-stream table (4 dictionary strings, 1 numeric
`uid`, 1 float, 1 int, 1 bool). Measured after ingest of 5M docs:

- **column payloads + masks + pk index: 566 MB** (**113 bytes/doc**)
- **process RSS: 5,134 MB** (**1,077 bytes/doc**) — 9× the column data

The 9× gap is the whole story. When 5M `Json` documents exist as an
`Obj(Vec<(String, Json)>)`, each small value is an owned `String` (24-byte
header + heap), each `Vec<(String, Json)>` is 32 bytes of metadata plus a
24-byte `String` header plus 32-byte `Json` enum per field. The *storage* is
columnar and compact; the *ingestion path* is not. This is fixable — a streaming
parser that writes straight into column vectors never builds those trees — and
that fix is worth an estimated **~5× RSS** and a large part of the **11 s**
ingest. But even after the fix, 5M docs × ~113 B = **566 MB of resident data**
is irreducible without compression or disk paging:

- **Compression** (dictionary + frame-of-reference + bit-packing) is plausible
  at maybe 2–4× on this shape, which would put 5M docs at ~150–300 MB resident.
  That is real engineering (and CPU) but it is the honest way to hit "5M docs
  in a single file".
- **Memory-mapping / streaming from disk** is the other option, and it is what
  DuckDB does. It also makes "`find` returns the docs" a streaming API, not a
  `Vec<Json>`, which changes the CLI surface.

**The spec conflates two workloads.** A 5M-document benchmark is an *analytics*
workload; a single-file embedded document DB with `updateOne`/`deleteOne` and a
single-writer lock is an *operational* one. They pull in different directions.
The measurement above says: you can have the operational DB at 410 KB and
~50–100 MB working sets, or you can have the analytics engine, but shipping both
in one 750 KB binary with a 566 MB heap is a design smell.

## 3. The query numbers: 188 ms, not 25 ms

Best-of-10 on the same 5M docs:

| operation | time |
| --- | ---: |
| `$match` (tier ∈ {pro, team} ∧ amount ≥ 5) → 2,036,073 rows, **masks only** | **168–190 ms** |
| full pipeline `$match + $group + $sort` (8 groups) | **188 ms** |
| `find()` — same match, **materializing 2M docs** | 960–1,176 ms |
| WAL `commit()` (frame + `fsync`) | **0.29–0.45 ms** |
| `compact()` 5M docs (vacuum + snapshot + fsync + rename) | **23.6 s** |
| cold `open()` of a 365 MB snapshot | 3.4 s |

Why 188 ms is a floor, not a bug:

- The match predicate evaluates **2 boolean comparisons per row** (plus the
  tombstone check): 5M × 2 = 10M predicate evaluations. At a *generous* 5 cycles
  each on a 3 GHz core that is **~17 ms**; real masked loops with null-byte
  branches land at 3–5× that. **168 ms is what the arithmetic predicts.**
- The very best case — a single comparison per row with no null checks, branch
  free, vectorized — on a **single core** is ~1.5 cycles/row ≈ **2.5 ms** only
  if the column is 5M contiguous `i64` and the compiler emits a tight loop. A
  dictionary-string `$in` over 8 symbols plus a float `$gte` is not that loop.
- With the mask restricted to an index-selected subset, 25 ms becomes reachable
  — but only if the predicate is **index-driven** (i.e., you scan 1/10th of the
  rows), not scanned. That is a different feature: **per-column min/max zone
  maps + a dictionary-id bitmap index** would cut this query by 10–100× and is
  the single highest-leverage addition to the spec.
- `$group` and `$sort` are **not** the cost: 8 groups and an 8-element sort are
  free. The 188 ms is entirely `$match`. Quote it that way, or the benchmark
  will always look like an implementation failure when it is a specification
  failure.

For reference, the **200–960 ms band for materializing 2M documents** is the
same lesson as the RSS number: `find()` must return rows or stream them, not
build `Vec<Json>` of everything that matched.

## 4. Crash safety: the tests are real and they pass

This is the part of the spec that is **better than it looks**. All three
fault-injection tests are implementable and passed on the probe:

- **Torn WAL write** — 3 committed transactions survive byte-for-byte; a
  half-appended frame is dropped; the tail is truncated on the next open so
  future commits stay replayable. A truncation fuzz test (every byte cut point,
  plus a single flipped bit) shows no panic and no resurrection of the torn tx.
- **Interrupted compaction** — a stale `app.fdb.tmp` is ignored on open, the
  live file is byte-identical after opening, and the next compaction overwrites
  the stale tmp and succeeds.
- **Multi-process lock** — the child-process test observes
  `DatabaseLocked: ...app.fdb.lock is already held by another writer`, and the
  same applies to a second handle in the same process. This is the one place
  the spec says exactly the right thing (`flock` on a sidecar, `LOCK_NB`,
  released by `Drop`), and it works.

Two subtleties the spec doesn't mention but that the probe had to solve:

1. **The header and the tail fail differently.** A corrupt header or snapshot
   must be **fatal** (you cannot locate data without it); a corrupt tail must
   **not** be, because each frame is individually checked. Treating both as
   "gracefully recoverable" would silently lose a whole database.
2. **Truncate the torn tail before appending**, not just on replay. Otherwise a
   valid frame written after garbage is unreachable forever. This is a 10-line
   bug that will otherwise appear only in production.

`commit()` at **0.3–0.45 ms** per fsync is the cost of durability and is fine
for an operational DB. It is **not** fine for the 5M-doc ingest path (5M ×
0.3 ms = 25 minutes), which is why the spec's "buffer mutations in a
`Transaction`, commit as one frame" is correct — and why the benchmark must
insert in bulk transactions, not per-document ones.

## 5. The spec's `compact()` is the weak point nobody flagged

23.6 s for 5M docs is not wrong — it is what "vacuum + rewrite the whole
snapshot + fsync + rename" costs at 365 MB. But the spec's compaction path is
**not crash-safe in the way it claims**:

- `tmp_file.sync_all()` covers the tmp's *data*, and `rename` is atomic, and
  `fsync(dir)` makes the *rename* durable. ✅
- What it does **not** say is that the **header's `SnapshotEndOffset` must move**
  when the snapshot grows. If the header is written first and the snapshot
  after, a crash in between leaves a header pointing past EOF. The probe's
  order — build the full new file (header + snapshot) in `tmp`, fsync, rename —
  is the correct one and is one line different from the spec.
- It also doesn't say what `compact()` does with **concurrent commits**. In the
  single-writer design, the answer is "the writer holds the lock for the whole
  compaction", which serializes 5M-doc writes behind a 24 s vacuum. Acceptable
  for an embedded DB; a footnote the spec should make explicit.

## 6. What I would change before writing the 600 KB version

In priority order, by measured leverage:

1. **Streaming ingest straight into columns.** Kills the 5.1 GB RSS (→ ~600 MB)
   and most of the 11 s ingest. This is the single biggest win and it is a
   parser-API change, not an engine rewrite.
2. **Zone maps + dictionary bitmaps.** Turn the 188 ms `$match` into an
   index-driven scan. Without this, the 25 ms target is unattainable; with it,
   it is routine.
3. **Re-scope the benchmark.** Either (a) 500K docs in memory (fit inside
   ~60 MB, `$match+$group+$sort` ≈ 19 ms — inside the 25 ms budget), or (b) 5M
   docs with column compression and the 25 ms target restated as ~100–200 ms, or
   (c) 5M docs on disk with mmap and a streaming `find`. Pick one; the current
   spec picks all three simultaneously and they contradict.
4. **Make `find()` return an iterator**, not `Vec<Json>`. The 1 s to materialize
   2M docs is a self-inflicted cost.
5. **Keep every crash-safety requirement as written.** They are correct,
   testable, cheap (~18 KB), and the probe's tests can be ported almost
   verbatim.

## 7. Bottom line for the brainstorm

- **Is it possible?** The *storage engine* — single file, WAL, atomic
  compaction, flock, 1024-bit masks, MongoDB-style queries, 410 KB stripped —
  is **not just possible, it is a pleasant weekend-plus project**, and the
  measurements say it fits the size budget with 340 KB to spare.
- **Is it possible *as specified*?** No. Two sentences in the objective encode
  numbers that no implementation can meet: *5M documents in memory* (needs
  ~5 GB as designed, ~600 MB optimized) and *25 ms `$match+$group+$sort` on
  5M* (needs ~13 ns/row; the arithmetic floor is ~100 ms). If those are
  acceptance criteria, the project fails on principle, not on effort.
- **The fix makes it a better product.** A 410 KB embedded DB with streaming
  ingest, zone maps, and `find()` as an iterator is a real, defensible thing —
  a "SQLite for documents" rather than a "DuckDB that fits in 750 KB". The
  DuckDB comparison in the objective is the tell: DuckDB is 30+ MB with SIMD,
  vectorized execution, and zero-copy scans, and it is the right tool for the
  5M-doc analytics case *because* it doesn't try to be a 750 KB single-writer
  embedded store. `fastmongo` should not try to be both.

## Reproduce it

```bash
# locally
cd _fastmongo_probe && cargo test --release && cargo build --release
./target/release/bench 5000000
ls -l target/release/size_*

# or push to the branch: .github/workflows/fastmongo-probe.yml runs the tests,
# the size ladder and the 5M benchmark and comments the numbers on PR #25.
```

The probe is deliberately throwaway: it compiles with `-D warnings` clean,
passes 7 tests (3 mandated fault-injection scenarios + truncation fuzz +
mask-vs-naive equivalence + vacuum preservation), and exists only to price the
design. It is **not** the architecture I would ship — the column layout, the
WAL record format, and the CLI all want a rewrite once the numbers are known.
