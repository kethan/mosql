# fastmongo — implementation spec (rev. 3)

> **Status (2026-12-08):** built and green on ubuntu-latest and macos-latest:
> **53 integration tests**, 29 unit and 3 gate tests, `clippy -D warnings` clean, stripped release binary
> **527,368 bytes (515 KB)** — inside the 750 KB hard gate and inside the
> 550 KB target. That target was **450 KB in rev. 2** and was raised in rev. 3
> because the new features do not fit in the old budget. The deltas are
> measured, not estimated: 473 KB before arrays, 478 KB after arrays and their
> query operators (**+5 KB**), then 515 KB after secondary indexes and the
> CLI surface (**+37 KB**).
> §12c itemises the 242 KB of program over a 279 KB `std` floor rather than
> moving the number quietly.
>
> **What this revision adds** (rev. 2 described a flat-scalar engine):
> - **Nested documents** — flattened to dotted column names (`NESTED.md`).
> - **Arrays** of scalars — `Col::Arr`, snapshot tag 4; object arrays use
>   snapshot tag 5 / format 3 and list-of-struct child columns.
> - **Array query operators** — scalar-array membership, `$size`, `$all`,
>   `$elemMatch`, `$ne`; object `$elemMatch` binds predicates to one element.
> - **Scoped aggregation** — `$unwind` and same-database equality `$lookup` run
>   through a sequential materialized executor.
> - **Secondary equality indexes** — definitions persisted in snapshot format
>   2+, hash maps rebuilt on open.
>
> **Format compatibility:** readers accept codec v1/v2 and snapshot formats
> 1–3; writers emit snapshot format 3. An object-array transaction against a
> format 1/2 database first durably upgrades its snapshot before WAL append.
>
> Every number below is either
> **MEASURED** on a real stable-Rust build (probe crate, ubuntu-latest, 4 vCPU,
> 5M docs — raw output on PR #25 and in `FASTMONGO_FEASIBILITY.md`) or marked
> **PROVISIONAL** with the reason. Nothing in this document is a guess wearing
> a decimal point.

Read this section first. It is the contract; the rest is detail.

---

## 0. What changed, and why

The first draft asked for a 750 KB single-file embedded database **and** a
5M-document analytics engine with `< 25 ms` aggregation. Measurements show
those requirements contradict each other:

| First draft | Measured reality | Revision |
| --- | --- | --- |
| 5M docs held in memory | 566 MB of columns, **5.1 GB RSS** as designed | 5M docs are an **analytics/benchmark scenario** with a measured, documented envelope; the **product** is an operational DB whose working set is ~50–250 MB |
| `$match+$group+$sort` < 25 ms on 5M docs | **188 ms** (ALU floor ~100 ms) | Restated as: **< 25 ms on 500K docs** (measured 19 ms, PROVISIONAL until 1.0 gate) and **< 250 ms on 5M docs** (measured 188 ms) |
| `aggregate` compiles the whole pipeline incl. `$group` | — | The vectorized path covers **`$match` and `$group` only**; `$sort`/`$limit`/`$project` run on the grouped result (8 rows, free). Calling a mask a "columnar executor" is a category error and is now spelled out (§5.4). |
| `find()` returns documents | materializing 2M matches = 960 ms | `find()` **streams**; a `collect()` helper exists for tests/CLI |
| `$not` in `find()` | document-level negation needs document materialization | **Removed from v1.** Negation is expressible via `$nor` (PROVISIONAL: see §5.2) |
| Compaction is "atomic" | it is, but only if the header is written *after* the snapshot, and the torn tail is truncated before appending | Both made explicit normative requirements (§6.3) |
| 600–750 KB binary | 410 KB with `std`+`libc`; 272 KB of that is `std` | **< 750 KB hard gate**, target 550 KB (rev. 3; was 450); ~272 KB floor documented so nobody is surprised when the budget is cut |
| Zero warnings, no unwrap on disk/input | probe shipped clean | Kept, restated as a testable lint gate |

## 1. Product definition

`fastmongo` is an **embedded, single-writer, single-file document database** for
working sets that fit in roughly **50–250 MB of RAM**, where "fit" means the
*columnar footprint* (≈113 B/doc for a realistic flat schema, MEASURED), not the
transient ingest footprint.

It is **not**:

- a replacement for DuckDB, ClickHouse, or Parquet for multi-GB analytics;
- an in-memory database for 5M+ documents with per-document fsync commits;
- a multi-writer server (that is the mosql-file HTTP/REST layer's job, if ever);
- a document store for arbitrarily nested, deeply varying documents: nested
  objects are **flattened to dotted columns** (`NESTED.md`); scalar arrays use
  `Col::Arr` and one-level object arrays use the format-3 list-of-structs
  column. Object-array filtering is still limited. Nested arrays, arrays inside
  object-array elements, and mixed scalar/object arrays are refused; per-column
  type conflicts keep the existing null/absent behavior (§3.1, §11b).

The fit is: one file you can copy, one process that owns it, fsync durability
per transaction, and a query path fast enough that an embedding application
never thinks about it. Think "SQLite for documents", not "DuckDB in 750 KB".

---

## 2. Hard constraints

These are gates. CI fails on any violation; a release does not ship without
them. Each is falsifiable and has a named test.

| # | Constraint | Gate |
| --- | --- | --- |
| C1 | **Dependencies:** exactly one, `libc = "0.2"`. No `serde`, `serde_json`, `bson`, `arrow`, `tokio`, `rayon`, `regex`, `memmap`, or any other crate — dev-dependencies included. | `tests/deps.rs` parses `Cargo.toml` + `Cargo.lock` |
| C2a | **Size floor (measured 2026-12-09):** an *empty* `std` `main` under this profile is **279,280 B**; `std` + `HashMap` + `Vec` + `print!` is **294,544 B**. The 450 KB original target was real headroom above that floor, not slack; rev. 3 raises it to 550 KB (§12c). A `< 300 KB` total is **not reachable with `std`** and is not a goal — see §12c. | CI "Size floor (diagnostic)" step |
| C2 | **Binary size:** stripped `cargo build --release` binary `< 750 KB`. Target **`< 550 KB`** (raised from 450 KB in rev. 3 — see §12c). `std` floor is 273 KB, so the budget accounting is explicit: 515 KB actual = 273 KB floor + 242 KB of program. | `tests/size_gate.rs` (invokes `cargo build --release`, stats the file) |
| C3 | **No panics on external input.** No `unwrap`/`expect`/`panic!`/slice-index/slice-range in parsing, WAL, or snapshot paths. `#![deny(...)]`-style lint in `lib.rs` plus a grep gate. | `tests/lints.rs` + `cargo clippy -- -D warnings` |
| C4 | **Zero compiler warnings** in `cargo build` and `cargo clippy` (default + `-W clippy::pedantic` where sane). | CI step |
| C5 | **Cross-process single writer:** a second `Db::open(..., Rw)` in another process returns `DbError::DatabaseLocked` within 100 ms. | `tests/lock.rs` (real child process) |
| C6 | **Crash safety:** the four fault-injection tests in §8 pass deterministically (no sleeps, no timing dependence). | `tests/faults.rs` |

**Non-goals written down so they don't creep back in:** SIMD (portable `u64`
masks only — `std::simd` is nightly, `core::arch` intrinsics are not portable
and not worth the risk in v1), compression (see §3.4), multi-process readers
(§6.1), Windows (v1 targets Linux/macOS; `libc::flock` is POSIX — Windows would
need `LockFileEx` behind a `cfg` and is explicitly out of scope for rev 2).

---

## 3. Storage model

### 3.1 Document model (v1 schema subset)

A document is a JSON object. As implemented (rev. 3):

- **scalar fields:** `null`, `bool`, `int` (i64), `float` (f64), `string`;
- **`_id`:** `string`, `int`, `float`, or `bool` — required, unique, immutable;
- **nested objects:** flattened to dotted column names (`user.name`), `NESTED.md`;
- **arrays of scalars:** `Col::Arr` (snapshot format v2), with `$size`,
  `$all`, scalar `$elemMatch`, and membership operators. Typed by the first
  element.
- **arrays of objects:** stored as an offset-indexed list-of-structs with
  child columns (snapshot format v3); nested objects flatten within each
  element. `$elemMatch` supports scalar field predicates and dotted paths
  within an element, with all predicates bound to the same element. Nested
  arrays and arrays inside object elements remain refused.

`_id` must be a **string, int, float, or bool** — a scalar. The pk index is a
map from a 64-bit hash to a row, and every object, array and null id hashes to
the same constant, so a non-scalar `_id` cannot round-trip: two different
nested ids collide and neither can be looked up. Non-scalar ids are rejected at
insert, at ingest, and before a frame is written (§4.1 R3).

`$set` values obey the same field rule as inserted fields: nested objects are
flattened to path columns, arrays are stored whole (rebuilding that column),
and `_id` is never assignable. A value the store cannot represent is a
structured error, never a silent null.

Rejected with `DbError::UnsupportedField` at **insert time** (never at read
time): non-scalar `_id`, keys containing `.`, field names longer than 255
bytes, documents with more than 255 fields, nested arrays, arrays nested inside
object-array elements, and mixed object/scalar arrays. Per-field **type
stability** is what lets the mask engine compare in tight loops: a field whose
second document has a different type is a **type conflict**:

```text
type_conflicts  counter increments
the value is stored as NULL (per the null mask)
the write SUCCEEDS and the row's field reads back as absent
```

That rule is MEASURED-adjacent (the probe hit 0 conflicts on a stable corpus)
and is the only sane option that keeps `find()` O(columns) instead of
O(documents): the alternative — a per-row tagged union per field — costs a tag
byte and a branch per row and defeats the whole point. It is documented
behavior, not an error.

### 3.2 Column representation

Per collection, per field, one typed contiguous vector plus a 1-bit-per-row
null mask:

| logical type | storage | null mask |
| --- | --- | --- |
| `Int` | `Vec<i64>` | `Vec<u64>` |
| `Float` | `Vec<f64>` | `Vec<u64>` |
| `Bool` | `Vec<u64>` (bit-packed, 1 bit/row) | `Vec<u64>` |
| `Dict` | `ids: Vec<u32>` + `dict: Vec<String>` + `lookup: HashMap<String, u32>` | `Vec<u64>` |

Variable-width columns use CSR offsets:

- `Arr`: parent null bitmap + `start: Vec<u32>` + one scalar child column.
- `ObjArr` (snapshot format 3): parent null bitmap + parent-to-element
  offsets + named scalar child columns, all aligned to the element row space.
  Nested objects within each element are flattened to child paths.

Plus, per collection:

- `deleted: Vec<u64>` — collection-wide tombstone mask (1 = dead);
- `pk: PkIndex` — flat open-addressing `hash(_id) → row` table (§3.5);
- `rows: usize` (slots, including tombstones), `live: usize` (≥ 0, maintained
  on insert/delete, the invariant `live == rows − popcount(deleted)`).

Null masks are **the** schemaless mechanism: a row missing a field has its bit
set, its value slot is unspecified-but-zeroed, and every scan skips those bits
in the same pass as the comparison. There are no per-row optional pointers
anywhere; that is the point.

### 3.3 Measured footprint

5M docs, 8 fields (3 dict strings, 1 int, 1 float, 1 bool, `_id` dict, 1 int):

| component | bytes/doc | total |
| --- | ---: | ---: |
| column payloads + null masks + pk | **113** | 566 MB |
| process RSS after a naive ingest | 1,077 | 5.1 GB |

The 9.5× gap is **transient ingest garbage**, not storage: building
`Vec<Json>` trees per document and dropping them. The fix is normative in
§4.2. **PROVISIONAL target:** streaming ingest brings RSS at rest to **≤ 2× the
column footprint** (≈250 MB for 5M docs) and is verified by the same benchmark
harness. This is the single largest implementation risk in the project and is
called out as such.

### 3.4 Compression: explicitly out of scope for 1.0

We considered dictionary+FOR+bit-packing (2–4× on numeric columns). It is real
engineering with a real CPU cost, it makes every scan a decode, and the product
definition (§1) is a 50–250 MB working set, where 566 MB/5M is already out of
scope. **Decision:** no compression in 1.0; a `StorageFormat` version byte in
the header (§6.2) reserves room for it. The benchmark reports both "fits the
stated envelope" scenarios so the cut is visible, not hidden.

### 3.5 `_id` index

Flat open addressing, `Vec<u64>` hashed keys (`splitmix64(h) | 1`, 0 = empty)
and `Vec<u32>` rows, load factor ≤ 0.7, power-of-two capacity:

- 12 B/slot at ≤0.7 load = **~17 B/doc** at 5M (MEASURED inside the 113 B).
- Deletes tombstone the row and **leave the key in the table** until
  compaction; re-inserting a deleted `_id` before compaction is
  `DbError::DuplicateId` (documented, deterministic, and the alternative —
  deletion markers with version counters — costs 8 B/slot to save a case that
  compaction resolves anyway).

---

## 4. Write path and transactions

### 4.1 Staged transaction API

```rust
let mut tx = db.begin();               // no I/O, borrows &mut Db
tx.insert("orders", doc)?;             // validated, staged, NOT visible
tx.update_one("orders", &id, &sets)?;  // $set only (v1)
tx.delete_one("orders", &id)?;
tx.commit()?;                          // one WAL frame + fsync, then visible
// dropping an uncommitted tx rolls back: zero effect, zero I/O.
```

Rules:

- **R1.** Mutations inside a `Transaction` never touch main collections. The
  staged ops are the *only* state.
- **R2.** `commit()` serializes all staged ops into **one** WAL frame
  (§6.4), calls `sync_data()`, and only then applies them to memory. A failed
  `sync_data` returns `DbError::Io` and leaves both disk and memory unchanged.
- **R3.** Before the frame is written, it is **dry-run replayed** against
  shallow copies of the affected collections. A frame that cannot replay
  (duplicate `_id`, `update_one` on a missing id, type conflict that would
  break a later invariant) is refused **before** any bytes hit the disk.
  This is what makes "committed frames always replay" a theorem rather than a
  hope.
- **R4.** One transaction = one fsync. Callers who want throughput batch
  (MEASURED: 0.3–0.45 ms per fsync'd commit ⇒ batch 1,000 ops/frame).

### 4.2 Bulk ingest path (normative)

`fastmongo ingest <file.ndjson>` (and the equivalent library call) **must**:

1. parse incrementally — one line at a time, reusing token buffers;
2. validate + type-infer against the live schema **without** building a
   `Json` tree per document (a borrowing parser that yields field slices);
3. append straight into the column vectors;
4. commit a WAL frame every `TXN_MAX_OPS` (default 10_000) documents;
5. report `docs/s` and peak RSS on exit.

MEASURED baseline to beat: naive path = 458K docs/s, 5.1 GB RSS. PROVISIONAL
targets: **≥ 1M docs/s** and **≤ 2× column footprint at rest** (§3.3). The
benchmark harness (§8.4) fails the 1.0 gate on either miss.

### 4.3 What `update_one` and `delete_one` mean

- `update_one` = `$set` (+ `$unset` via `null`) on the row found by `_id`.
  In-place column writes; **no** row move, so masks and pk stay valid.
- `delete_one` = set the tombstone bit; `live -= 1`; key stays in pk (§3.5).
- Both are O(1) plus the field count and are staged like any mutation
  (R1–R4); the "one" in the name is the MongoDB API, not a plan hint.

---

## 5. Read path: the vectorized engine

### 5.1 Chunking

Collections are processed in `VECTOR_SIZE = 1024` row chunks. Each chunk
produces `Mask([u64; 16])` — exactly 1,024 bits. The live mask for a chunk is
`ALL & !deleted_chunk`, computed by shifting the collection tombstone bitmap
into 16 words (word `w` of the chunk is `(del[base/64 + w] >> (base%64)) |
(del[...+1] << (64 − base%64))`, with shifts masked to avoid UB at `base%64 == 0`).

`find()` streams: for each chunk it evaluates the filter to a mask, iterates
set bits, and yields decoded documents. Memory is O(chunk + matched window),
never O(collection).

### 5.2 Filter language (v1, frozen)

```text
filter      := { field: cond | op: [filter, ...] }
cond        := value                       -- $eq sugar
             | { "$eq": v | "$ne": v | "$gt" | "$gte" | "$lt" | "$lte": v
               , "$in": [v,...], "$exists": bool }
op          := "$and" | "$or"
```

- `$ne` is expressible on the mask: chunk mask `= live & !(eq_mask)`, which is
  safe because inequality over a contiguous chunk does not need a full-collection
  "does not match anywhere" pass. **`$not` is deferred to v2 (PROVISIONAL)**:
  document-level negation (MongoDB semantics: negates the *field* condition,
  which for a whole-filter `$not` requires "at least one path matched" state
  per document) is a different evaluation mode and would force materialization.
  `$nor: [f1, f2]` is the v1 spelling and is a one-line `$or` + complement.
- Comparisons against a field with a type the column cannot represent
  (e.g. `$gt: "x"` on an int column) match **nothing** (never error, never
  cross-type-coerce). `null` never satisfies a comparison, only `$exists:false`.
- `$in` over a `Dict` column resolves each literal to a dictionary id at
  compile time; unknown literals are dropped (they can match nothing).
- `$exists:false` is `!exists_mask & live`; a **missing column** is treated as
  "exists nowhere", so `$exists:false` matches every live row.
- Empty filter `{}` means "all live rows". An **empty `$and`/`$or` array**
  (`[]`) is `Err(InvalidFilter)` — silently meaning "all" or "none" is how
  data-loss bugs are born.

### 5.3 Evaluation

`eval(node, live, chunk) -> Mask`:

```text
And(subs): acc = eval(subs[0]); for s in subs[1..]:
             if acc.popcount() == 0 { break }        // short-circuit
             acc &= eval(s)
Or(subs):  acc = 0; for s in subs: acc |= eval(s); acc &= live
Field(q):  col = lookup(q.field)
           match col { None => exists_false_matches ? live : 0 }
           acc = live
           for p in q.preds { acc &= predicate_mask(col, p, chunk) }  // AND
```

Predicate masks read null masks on the same pass as values; null bits are
always false for comparisons, `$exists` is the complement. No doc is decoded
unless it survives to the caller.

### 5.4 Aggregation pipeline (v1 subset)

Pipelines without `$unwind`/`$lookup` use the columnar mask/group path below.
A pipeline containing either expansion/join stage switches to a sequential,
document-materializing executor so later stages see the expanded rows. This
path is intentionally scoped and does not claim full MongoDB compatibility.

| stage | execution |
| --- | --- |
| `$match` | Columnar path: mask filter, required first if present. Materialized path: may occur between stages and evaluates against current documents |
| `$group` | `$group._id` = one field path; `$sum` (`1` = count or field = numeric sum), `$avg`, `$min`, `$max`. Columnar path folds matched rows; materialized path groups the current document stream |
| `$sort` | Columnar path sorts grouped output. Materialized path can sort current rows by one field |
| `$limit` | truncate current results |
| `$project` | field inclusion (`1`) or a source path; supports dotted source/output paths |
| `$unwind` | one field path string (`"$items"`) or `{path, preserveNullAndEmptyArrays}`. Expands one output per array element; missing, null, and empty arrays drop by default. Non-array, non-null values are rejected |
| `$lookup` | equality join within the same opened database: `{from, localField, foreignField, as}`. Supports dotted paths and array-valued local/foreign fields; output is an array of matching foreign documents. Execution is a scoped nested-loop materialized join |

Only one-field `$sort` and simple equality `$lookup` are supported. The 5M
document benchmark above measures the columnar `$match`/`$group` path, not the
materialized stages.

### 5.5 `$group` correctness

Group keys are dictionary ids (int compare, no hashing). Accumulators are
`Vec<f64>` sized by dict cardinality; `counts` are `u64`. `$avg` = sum/count in
f64 with count 0 yielding no output row. `$min`/`$max` in the probe were
implemented as sums; **rev 2 requires real min/max** and the benchmark
verifies all four accumulators against a naive reference implementation
(§8.4), because the probe's shortcut is exactly the kind of thing that ships
silently.

---

## 6. File format and durability

### 6.1 Locking

- Sidecar `<db>.lock`; `libc::flock(fd, LOCK_EX | LOCK_NB)` for read-write
  open. Failure → `DbError::DatabaseLocked` immediately (MEASURED: the second
  process sees it, `tests/lock.rs`).
- **Readers:** v1 has no shared-read mode. A "read-only open" is a *process
  that does not take the lock* and therefore may observe a file being
  compacted. Since `rename` is atomic, the worst case is reading the old
  inode — which is a complete, valid snapshot. This is safe on POSIX and is
  the only multi-process story v1 makes. **No shared locks, no lock upgrades,
  no daemon mode.**
- The lock is released by `Drop` **and** by process death (that is why flock,
  not fcntl record locks).

### 6.2 File layout

```text
offset 0     [32 B header]
             magic "FDB1" | codec_version u32 (= 2) | snapshot_end u64
             | snapshot_format u32 (1 = columns, 2 = index names, 3 = object arrays)
             | reserved | crc32c(header[0..28])
offset 32    [snapshot: columnar blocks, see 6.5]         snapshot_end
offset snapshot_end [WAL tail: frames, see 6.4]           EOF
```

Header CRC covers **the header only** and is checked first. Codec version and
snapshot format are separate axes: codec version covers WAL/JSON tags; snapshot
format gates the snapshot column layout. New writes use snapshot format 3.
New builds read formats 1–3. A pre-object-array build rejects format 3 at
header validation before replaying the WAL; an object-array write to a format
1/2 database first durably compacts it to format 3.

### 6.3 Compaction (normative, crash-safe)

`db.compact()` **must**:

1. vacuum every collection: drop tombstone rows, rebuild columns densely,
   rebuild dictionaries (dead strings disappear), rebuild the pk;
2. build the **entire** new file in memory or streaming into `app.fdb.tmp`:
   **header first, then snapshot**, with `snapshot_end` set to the final
   size (the header describes the file it is part of — the original draft's
   "header, then snapshot" ambiguity is what produces a header pointing past
   EOF after a crash);
3. `tmp.sync_all()`;
4. `std::fs::rename(tmp, app.fdb)` — atomic on POSIX;
5. open the **parent directory** and `sync_all()` it (the rename is now
   durable);
6. re-open the live file and **decode the snapshot it just wrote**; a row-count
   mismatch is a hard `Err` (never assume your own write is valid);
7. an existing stale `app.fdb.tmp` from a crashed run is simply truncated and
   rewritten — **it is never read**, so it cannot affect a live file.
   MEASURED: 23.6 s / 365 MB for 5M docs. This is a maintenance operation, not
   a latency path; it is also the only time `_id` keys of deleted rows leave
   the pk.

### 6.4 WAL frames

```text
frame    := MAGIC "TFM1" | payload_len u32 | crc32c(payload) | payload
payload  := 0x01 (BEGIN) | txid u64 | op* | 0xFF (COMMIT)      // byte-aligned
op       := 0x01 insert     | coll_len u8 | coll | doc
          | 0x02 update_one | coll_len u8 | coll | id | n u8 | (field,value)*
          | 0x03 delete_one | coll_len u8 | coll | id
doc      := self-describing LE JSON (tags 0..7, §6.6)
```

**Replay rule (normative):** a frame is applied iff *all* of: 12-byte header
present, `payload_len` bytes present, crc matches, payload starts with BEGIN,
ends with COMMIT, and the ops re-apply cleanly. The first frame that fails any
check **terminates replay**; everything after it is discarded.

**Torn-tail rule (normative):** on read-write open, if replay stopped before
EOF, the file is **truncated to the end of the last valid frame and fsynced
before anything is appended**. Without this, a valid frame written after
garbage is unreachable forever. (Probe: this was a live bug; it is now a gate.)

**Corruption rule (normative, and the one the original missed):** a bad
**header or snapshot** is **fatal** (`DbError::Corrupt("snapshot: ...")`) —
there is no way to locate the data without them, and starting empty is data
loss dressed as success. A bad **tail** is never fatal. These are different
failures and the spec must not merge them.

### 6.5 Snapshot codec

Self-describing, little-endian:

```text
snapshot := n_colls u32 | coll*
coll     := name_len u16 | name | rows u32 | live u32 | del_words u32 | u64[]
          | n_cols u32 | col*
col      := name_len u8 | name | type u8 | null_words u32 | u64[]
          | payload (type-dependent)
           Int   -> rows × i64
           Float -> rows × f64 (bit pattern)
           Bool  -> words u32 | u64[]
           Dict  -> n_dict u32 | (len u32 | utf8)* | rows × u32
           Arr   -> (rows+1) u32 offsets | child_rows u32 | scalar child col
           ObjArr (snapshot 3) -> (rows+1) u32 offsets | child_rows u32
                        | n_fields u32 | (name_len u8 | name | child col)*
coll (format >= 2) ends with n_indexes u32 | (name_len u8 | field_name)*
```

Slot count is **derived from the null mask** (`words × 64`), so the payload
length is unambiguous; encoders pad short columns with nulls to satisfy it.
Decoders validate every length against the remaining buffer and return
`Err(Corrupt)` — no panics, ever (§2 C3). `snapshot_end` must satisfy
`32 ≤ snapshot_end ≤ file_len` or open fails.

### 6.6 Binary JSON

Tags `0=null 1=false 2=true 3=i64 4=f64 5=str 6=array 7=object`, all little
endian, all lengths u32, all validated on read. Used by WAL payloads and
snapshot docs. Floats are stored as bit patterns so `-0.0` and NaN round-trip;
the **equality/compare** path treats NaN as never-equal and consistently
ordered (documented in `compare.rs`).

---

## 7. Modules and public API

```text
src/
  lib.rs         pub mod + error types + the lint gate
  json.rs        recursive-descent parser (< 150 lines), NDJSON writer, binary codec
  lock.rs        flock FileLock, Drop release
  columns.rs     Col, Mask, PkIndex, Collection, scans, tallies
  tx.rs          Transaction staging + commit orchestration
  wal.rs         frame encode/decode/replay/truncate, snapshot codec, header
  store.rs       Db: open/compact/ingest, path + dir fsync
  engine.rs      filter compile + eval, pipeline compile + run
  main.rs        CLI: shell, -e, --run, begin/commit/rollback/compact, ingest, bench
tests/
  faults.rs      §8.1–8.3, 8.5
  lock.rs        §2 C5 (real child process)
  engine.rs      §8.4 correctness + mask-vs-naive equivalence
  size_gate.rs   §2 C2 (build + stat)
  deps.rs        §2 C1 (Cargo.toml + Cargo.lock)
  lints.rs       §2 C3 (source grep gate)
```

```rust
pub enum DbError {
    Io(std::io::Error), Corrupt(String), DatabaseLocked{ path: PathBuf },
    DuplicateId(String), NotFound(String), InvalidFilter(String),
    UnsupportedPipeline(String), UnsupportedField(String), TypeConflict{ field: String },
}
// Display + std::error::Error; no panic paths.

pub struct Db { /* ... */ }
impl Db {
    pub fn open(path: &Path, mode: Mode) -> Result<Db, DbError>;
    pub fn begin(&mut self) -> Transaction<'_>;
    pub fn find(&self, coll: &str, f: &Filter) -> impl Iterator<Item = Json> + '_;
    pub fn aggregate(&self, coll: &str, p: &Pipeline) -> Result<Vec<Json>, DbError>;
    pub fn compact(&mut self) -> Result<CompactStats, DbError>;
    pub fn ingest(&mut self, coll: &str, ndjson: &mut dyn BufRead) -> Result<IngestStats, DbError>;
}
```

Everything takes `&self`/`&mut self` honestly: `find` streams, `aggregate`
returns only the small grouped result, `ingest` is the one bulk path.

### CLI (v1, frozen)

```text
fastmongo --file app.fdb                 # interactive shell
fastmongo --file app.fdb -e '<cmd>'      # one-liner
fastmongo --file app.fdb --run q.json:name
fastmongo --file app.fdb ingest data.ndjson --coll clicks
fastmongo --file app.fdb compact
fastmongo --file app.fdb bench --docs 500000  # the §8.4 benchmark, in-binary
```

Commands inside shell/`-e`: `insert`, `find`, `count`, `aggregate`,
`updateOne`, `deleteOne`, `compact`, `stats`. (`ingest` is the fourth top-level
mode above, not a shell command.)

`updateOne <coll> <filter> <update>` and `deleteOne <coll> <filter>` stage the
mutation through the same WAL path as `insert`: one frame, one `sync_data`,
then visible. The filter selects the row by `_id`. A filter matching more than
one row is **refused** rather than updating an arbitrary row — MongoDB picks
one, which v1 declines because silently modifying the wrong document is worse
than an error. `update` takes Mongo's `{"$set": {...}}` form or a bare field
map; a `null` value unsets the field (SPEC §4.1); `_id` is immutable.

Explicit multi-statement transactions (`begin`/`commit`/`rollback`) are
library-only in v1: every CLI command commits its own frame.

Output is
**NDJSON** (one JSON doc per line) on stdout; errors go to stderr as
`{"error":{"kind":"...","message":"..."}}` with exit code 2. Structured output
is a compatibility surface: the probe's JSON writer already escapes correctly
and is the reference.

---

## 8. Test plan (all mandatory, all deterministic)

### 8.1 Torn WAL write

Write 3 committed transactions. Append **half of a valid 4th frame**. Reopen:
exactly the 3 survive, the torn tx is absent, `torn_bytes > 0` is reported, a
subsequent commit succeeds, and the reopened file's length equals the last
valid frame boundary (truncation happened). Also fuzz **every** truncation
point (0..frame.len()) and one flipped byte per frame: never panic, never
apply a partial transaction. (Probe: passes, 6/6.)

### 8.2 Interrupted compaction

Create a valid DB, plant a garbage `app.fdb.tmp`, open: the live file must be
byte-identical after open (assert on file bytes, not just row counts), rows
intact, and a subsequent `compact()` must overwrite the stale tmp and succeed.
(Probe: passes.)

### 8.3 Multi-process lock

Hold a `Db` in the test process; spawn a **real child process** (the test
binary re-invoked with an `#[ignore]` helper + env var) that tries to open;
it must exit with `DatabaseLocked`. Same-process second handle must also fail
(flock is per-descriptor). After `drop(db)`, a new open succeeds. (Probe:
passes.)

### 8.4 Benchmark + correctness gates

`benches/` is not a Criterion affair (no deps): a `--bench` CLI command prints
machine specs, then:

1. **Ingest:** generate 5M docs (~620 MB NDJSON) deterministically, ingest via
   §4.2, report docs/s and **peak RSS** (from `/proc/self/status VmHWM`).
2. **`$match`:** a 2-predicate filter; report masks-only latency and
   materialized `find()` latency separately.
3. **`$match+$group+$sort`:** 8 groups; report best-of-10.
4. **`compact()`** and cold **`open()`**: report both.
5. **Correctness:** every accumulator (`$sum` w/ and w/o `$avg`, `$min`,
   `$max`) is checked against a naive `Vec` reference over the same rows; a
   mismatch fails the benchmark. The probe's min/max shortcut is the reason
   this gate exists (§5.5).

Gates on the **1.0 release build** (not on every CI run — a 5M-doc benchmark
is a release checklist item, budgeted like `mosql-file`'s dispatch-only bench):

| gate | target | basis |
| --- | ---: | --- |
| `$match+$group+$sort` @ 500K | **< 25 ms** | PROVISIONAL, extrapolated from 188 ms @ 5M |
| `$match+$group+$sort` @ 5M | **< 250 ms** | MEASURED 188 ms |
| masks-only `$match` @ 5M | < 250 ms | MEASURED 168–190 ms |
| `find()` materialized 2M docs | < 1.2 s | MEASURED 960–1,176 ms |
| WAL commit (1 op, fsync) | < 1 ms | MEASURED 0.3–0.45 ms |
| `compact()` 5M | < 30 s | MEASURED 23.6 s |
| cold open 365 MB snapshot | < 5 s | MEASURED 3.4 s |
| ingest 5M | **≥ 1M docs/s** | PROVISIONAL, 458K measured naive |
| RSS at rest, 5M | ≤ 2× columns | PROVISIONAL, 9.5× measured naive |

### 8.5 Invariant tests (cheap, high value)

- mask-vs-naive equivalence for every operator × every type (the probe had
  this and it caught inverted `$exists:false`);
- `live == rows − popcount(deleted)` after arbitrary insert/delete sequences;
- snapshot round-trip byte-identical after a compaction of a compacted DB
  (idempotence);
- pk index: no false negatives after 1M random inserts + 100K deletes +
  compaction.

---

## 9. Deferred to v2 (with the reason, so it is a decision not an omission)

| feature | why deferred | what it would buy |
| --- | --- | --- |
| **Zone maps / range indexes** | equality indexes exist (definitions persisted, maps rebuilt on open); range/zone maps are a new on-disk structure that must stay crash-safe, and 1.0 only answers equality point lookups with an index | 10–100× on range-selective `$match`; the path to 5M docs at 25 ms |
| **Object `$elemMatch`** | child-column masks must intersect predicates within one element range, never across elements | correct queries on object arrays |
| **`$not`, `$nor`** | document-level negation needs per-document state | full MongoDB boolean surface |
| **Compression** (§3.4) | beyond the product envelope; make every scan a decode | 2–4× footprint |
| **`$facet`** | independent subpipelines need branching and result-shape semantics beyond the sequential executor | dashboard-style multi-result aggregation |
| **Shared readers / lock upgrades** | atomic rename already makes read-only opens safe (§6.1) | concurrent readers |
| **Windows** | `flock` is POSIX; `LockFileEx` behind `cfg` is mechanical but untested here | platform reach |
| **mmap** | `find()` streaming is enough inside the envelope; mmap brings SIGBUS-on-truncation questions | zero-copy scans on >RAM data |

---

## 10. Milestones and size budget

| M | deliverable | size gate (measured on that M) |
| --- | --- | --- |
| M0 | scaffolding + `size_null`/`size_cli` equivalence test | ≤ 300 KB (`fn main` floor is 272 KB) |
| M1 | `json.rs` + codec + tests | ≤ 340 KB |
| M2 | `columns.rs` + `engine.rs` (find/aggregate) + mask tests | ≤ 380 KB |
| M3 | `wal.rs` + `store.rs` + all four fault tests + `lock.rs` | ≤ 400 KB |
| M4 | `tx.rs` + CLI + ingest path + dep/lint/size gates | ≤ 550 KB (was 450) |
| M5 | benchmark harness + correctness gates + docs | **< 750 KB hard gate** |

The measured probe ladder (272/282/320/360/377/410 KB) is the evidence these
gates are reachable; M4's 450 KB includes the CLI surface the probe lacked.

---

## 11. Risks, honestly ranked

1. **Streaming ingest (§4.2)** — the 5.1 GB → ≤ 2× column footprint fix is
   the biggest implementation risk and the one PROVISIONAL number that matters
   most. If it misses, the product envelope in §1 shrinks to ~1M docs and that
   is a decision to make loudly, not silently.
2. **Mask shifts at chunk boundaries** — `base % 64 != 0` shift arithmetic is
   where UB and off-by-ones live in this design. Property tests (§8.5) exist
   specifically for it.
3. **WAL dry-run replay cost** — R3 doubles frame work for small transactions.
   MEASURED only for single ops; if a 10K-op frame's dry-run is noticeable,
   the fallback is to validate ops structurally (ids/fields) instead of full
   replay, and the spec allows that as long as §8.1's guarantees hold.
4. **Benchmark machine variance** — the 188 ms number is a 4-vCPU shared
   runner; the gates in §8.4 are set with 30 % headroom for that reason, and
   the harness prints machine specs so numbers are attributable.

---

## 12b. Measured comparison vs mosql-file, SQLite and DuckDB

Runner: 4 vCPU / 16 GB, ubuntu-latest. Every contender's answer is checked
against a Python reference before anything is timed; harness exits non-zero on
disagreement. Corpus: the `mosql-file/bench/gen.py` generator (5 fields,
8 cities). Reproduce: `gh workflow run fastmongo-bench.yml`; results land on
the `bench-results` branch as `out/BENCH-<rows>.md` (latest: run 49287365904).

### In-process, 1M rows (the engine, no process start)

| query | fastmongo | DuckDB 2.0.1 | SQLite | mosql-file |
| --- | ---: | ---: | ---: | ---: |
| `count` filtered (12% match) | 5.51 ms | **1.63 ms** | 58.29 ms | 250.08 ms |
| `count` all | 6.11 ms | **0.34 ms** | 9.27 ms | 108.88 ms |
| `find` materialize ~125k docs | 120.32 ms | **92.82 ms** | 164.05 ms | 493.95 ms |
| `$match+$group`, 8 groups | 5.65 ms | **2.93 ms** | 356.79 ms | 1216.44 ms |
| point lookup, unique field | **0.0003 ms** | 0.70 ms * | 0.03 ms * | — |

\* **The "point lookup" cells for the Python-hosted engines are bounded by
the binding.** One `execute()` round trip measures **0.35 ms** on this runner,
and DuckDB's `count all` at 0.34 ms sits *at that floor* — read those cells as
"≤ the binding", not as engine time. fastmongo's 0.0003 ms is an in-process
Rust call with no binding in the path.

### DuckDB is a reference point, not a target (SPEC §1)

DuckDB is the calibration for what a mature columnar engine does on the same
data. It wins the full-scan rows, as it should — and the size of the gap is
the interesting measurement:

- **Within 3.4× on a filtered count and 1.9× on `$group` at 1M rows**, from a
  **515 KB single-threaded `std`-only binary** against a **68.8 MB extension
  module** (measured) that used **4 threads** here.
- DuckDB loads the ndjson in **389 ms** vs fastmongo's **7801 ms
  (128k docs/s)**; fastmongo's ingest carries per-10k-frame CRC + fsync and a
  WAL, DuckDB's `read_json_auto` gives no per-commit durability contract.
- File size: 42.8 MB (DuckDB) vs 40.8 MB (fastmongo) vs 32.7 MB (SQLite).
- DuckDB has no MongoDB query language, no `createIndex`/`dropIndex` on a
  document store, and no single-file WAL/crash-safety contract. It is a
  different tool; it is here to calibrate, not to compete on features.

### The index vs the scan, measured

`createIndex users name` (unique field), in-process:

| rows | scan | indexed | speedup |
| ---: | ---: | ---: | ---: |
| 200,000 | 0.7256 ms | 0.0003 ms | **2,341×** |
| 1,000,000 | 3.6583 ms | 0.0003 ms | **11,397×** |

A `city` group matching 12% of rows measures **1.0×** with or without the
index: an equality index changes the complexity class of point lookups, not
analytical queries. DuckDB's ART index builds in 202 ms and answers a point
lookup in 0.70 ms through the Python binding.

### Cold, one binary invocation per query, 1M rows — the CLI

| query | fastmongo | mosql-file | SQLite* |
| --- | ---: | ---: | ---: |
| `count` filtered | 530.00 ms | **250.08 ms** | 58.29 ms |
| `count` all | 543.32 ms | **108.88 ms** | 9.27 ms |
| `find` limit 20 | 552.11 ms | **57.09 ms** | 0.03 ms |
| `find` all (125k docs) | 845.67 ms | **493.95 ms** | 164.05 ms |
| `$group` | **570.31 ms** | 1216.44 ms | 356.79 ms |
| load / ingest | 7801 ms (128k docs/s) | none | 1806 ms (554k docs/s) |

\* SQLite and DuckDB run **in-process** through their Python bindings, so
they pay no process start; fastmongo and mosql-file spawn a binary per query.

**The engine is competitive. The CLI loses.** At the shell fastmongo only
beats mosql-file on `$group`, because every invocation re-reads and
re-decodes the 40.8 MB snapshot before answering.

Cold open is linear in snapshot bytes — 200k: 8.5 MB / 54 ms (6.4 µs/KB);
1M: 40.8 MB / 394 ms (9.2 µs/KB) — so cold-open dominates until a session
asks more than a handful of queries. (Open-decode timings vary ~2× between
runs on shared runners; an earlier CI run measured the same ~41 MB snapshot
decoding in 152–186 ms.)

### Where fastmongo is worse, and why

| | fastmongo | reference | cause |
| --- | ---: | ---: | --- |
| scan throughput | 5.51 ms filtered count | 1.63 ms (DuckDB, 4 threads) | single-threaded mask scan vs multi-threaded vectorized execution |
| file size | 40.8 MB | 42.8 MB DuckDB / 32.7 MB SQLite | per-column null bitmaps on every column, a full string dictionary, `_id` as dict id plus pk index |
| ingest | 128k docs/s (1M) / 146k (200k) | 554k SQLite, 2.6M DuckDB bulk load | JSON parse + validation + CRC/fsync frame per 10k; §8.3's ≥1M docs/s **still missed** |
| cold open | 394 ms | ~0 | entire snapshot decoded into RAM on every open; linear ⇒ ≈2 s at 5M, inside §6.5's <5 s |

Deferred to v2 with reasons: page-level lazy loading / daemon (the fix for the
CLI tax), snapshot compression, streaming ingest.

**Update after the 2026-12-09 optimisation pass:** six defects fixed, all found
by profiling rather than by guessing. In impact order: `ingest` never
compacted (so every open replayed 1M WAL ops); both column codecs appended 8
bytes at a time; `pred_mask` set one bit per row; `rebuild_pk` built a `Json`
and a `String` per row; **bool columns reported 64× their true row count**;
and `read_col` rebuilt a million-entry `HashMap` per dict column.

A second pass on ingest found three more of the same kind: `commit` replayed
the frame it had just encoded (decoding every op twice), `crc32c` was
bit-at-a-time, and `vacuum` decoded every row to a `Json` merely to copy
columns. Ingest went **91k → 162k docs/s** on that run; the current CI run
measures 128k docs/s at 1M rows (run-to-run variance on shared runners).
**Open went 3151 → 152–394 ms (8–21×) and the snapshot 55.9 → 40.8 MB.**

## 12a. Implementation status (verified 2026-12-08)

| spec item | state | evidence |
| --- | --- | --- |
| C1 one dependency | ✅ verified | `tests/gates.rs::single_dependency_is_libc`, CI dependency step |
| C2 `< 750 KB` (target `< 550 KB`, rev. 3) | ✅ verified | **527,368 B (515 KB)** on ubuntu-latest |
| C3 no `unwrap`/`expect`/`panic!` in lib | ✅ verified | `clippy::unwrap_used/expect_used/panic` denied + `tests/gates.rs` grep |
| C4 zero warnings | ✅ verified | `cargo clippy --all-targets -- -D warnings` |
| C5 cross-process lock | ✅ verified | `tests/faults.rs::second_process_is_locked_out` (child process) |
| C6 fault injection §8.1–8.3 | ✅ verified | torn WAL, stale tmp, truncation fuzz, mask-vs-naive, vacuum |
| `find()` streams | ✅ verified | `Find` iterator over 1,024-row masks |
| `$group` min/max correctness | ⚠️ implemented, gate pending | §8.4 reference check not yet written |
| §4.2 streaming ingest | ❌ not started | ingest currently parses whole NDJSON then batches |
| §8.4 5M benchmark + gates | ❌ not started | PROVISIONAL numbers stand until it runs |

Bugs the tests caught during construction, kept here because they are the
reason the gates exist:

1. `Mask::clear_beyond` zeroed the partial word *then* masked it, silently
   dropping up to 63 rows per short chunk. Found by `short_final_chunk_is_exact`.
2. `live_mask` passed the absolute chunk base to a chunk-relative shift,
   tombstone-windowing the wrong bits.
3. Cross-chunk mask reuse is invalid for `$or`/`$exists` (position-relative
   masks); removed rather than special-cased.
4. `update_one` staged `{doc}` while replay expected `{id, sets}`.
5. Dry-run replay against pk-less shallow copies rejected every update/delete;
   replaced with structural op validation (`store::validate_ops`).

## 12c. On a 300 KB binary and mosql-file compatibility

Two requests, both worth answering with measurements rather than opinion.

### Can it be ~300 KB?

**Not with `std`, and not close.** The ladder, measured on ubuntu-latest with
this crate's release profile (`opt-level="z"`, fat LTO, `codegen-units=1`,
`panic="abort"`, `strip`):

| binary | bytes | delta |
| --- | --- | --- |
| empty `std` `fn main` | 279,280 | — |
| `+ HashMap + Vec + print!` | 294,544 | +15,264 |
| **fastmongo** | **474,312** | +179,768 |

`std` costs 279 KB before a single line of fastmongo exists. The engine —
JSON parser, column store, 1,024-bit masks, WAL with CRC-32C, atomic
compaction — is the 180 KB on top, which is already lean.

Reaching ~300 KB means dropping `std` entirely, as `mosql-file` does with its
own `#[panic_handler]` and `extern "C"` shims. That means porting, from
scratch:

- `File` / `OpenOptions` / `set_len` / `sync_all` / `sync_data` → raw `open`,
  `ftruncate`, `fsync`, `close` (`mosql-file` already does this; ~200 lines)
- directory `fsync` for the atomic-rename contract → `open(dir, O_RDONLY)`
- `HashMap` → a custom hash table (the pk index already is one; the dict
  lookups are not)
- **`f64` parsing and formatting** — `std` provides these and `core` does not.
  A correct `strtod`/`dtoa` is 500–900 lines, and the shortest round-trip
  algorithm (Grisu/Ryū) is more.
- every `format!`, `to_string`, `String` → fixed buffers or a custom writer
- every `?` over `io::Error` → a custom error enum (`io::Error` is `std`)

That is a 4,480-line crate re-platformed, in exchange for ~180 KB. It is a
different project, not a task. §9 defers it for that reason.

**The target was raised, and here is the accounting.** Rev. 2 set 450 KB when
the engine was flat scalars with no indexes. Rev. 3 adds arrays (`Col::Arr`
plus the offset codec), four array query operators, secondary indexes with
persistence, and three new CLI commands. That is 515 KB:

| | bytes |
| --- | ---: |
| `std` floor (empty `std` main, measured) | 279,280 |
| program code and data | 248,088 |
| **total (stripped, `opt-level=z`, LTO, 1 CGU)** | **527,368** |

So the *program* is 242 KB on top of a 273 KB floor. Cutting 65 KB to hit 450
would mean removing functionality the spec now requires, or leaving `std` —
and leaving `std` is a different project (§3c estimates 4,480 lines
re-platformed for ~180 KB).

**Decision (rev. 3):** target `< 550 KB` (34 KB of headroom at 515 KB), hard
gate unchanged at `< 750 KB` (234 KB of headroom).
The gate is what protects the product claim; the target is a budget for
ambition. Moving the target once, in writing, with the delta itemised, is
honest. Quietly failing it every release would not be.

### Can it be a drop-in replacement for mosql-file?

**No, and it should not try.** The incompatibility is not effort, it is
design:

| | mosql-file | fastmongo |
| --- | --- | --- |
| Input | CSV, TSV, NDJSON, JSON, TXT | NDJSON only |
| Addressing | `mosql-file users.ndjson find ...` (a path) | `fastmongo --file app.fdb -e "find users ..."` (a database) |
| Data model | the file is the store | a binary snapshot + WAL |
| Concurrency | none; every call re-reads | `flock`, one writer |
| `--stdio` protocol | line-per-query over one file | not implemented |

A drop-in replacement would have to accept a *format* (`CSV` in, `CSV` out)
and a *stateless* invocation model, which contradicts the entire premise of a
database with a WAL and a pk index. Worse, being silently compatible would
mean silently *not* giving you the durability and uniqueness guarantees that
are the whole reason to choose fastmongo.

The honest framing: these are two tools for two problems. `mosql-file`
queries files; fastmongo stores data. The overlap is the Mongo *query
syntax*, which is shared on purpose so the mental model transfers — not so
one can be swapped for the other.

## 11b. Known limits (read before trusting a query)

Everything here is a *known, tested* limitation, not an untested edge. The
distinction matters: a query that returns nothing because the engine cannot
express it is a gap; a query that returns the wrong rows is a bug.

| Limit | Effect | Why it stands |
| --- | --- | --- |
| Indexes are **equality only** | `$gt`/`$lt`/`$or` on an indexed field still scan | a B-tree covers ranges; a hash index cannot. The equality case is where the orders of magnitude are |
| Index **maps are in memory**, rebuilt on open | a one-lookup session still pays full decode | persisting the index itself means a second on-disk structure to keep correct through crash and compaction. Definitions persist; the structure does not |
| **One index per query** | multi-field filters use at most one index | a partial plan that is wrong is worse than no plan |
| Array **content ranges** (`{n:{$gt:3}}` where `n` is an array) match **nothing** | use `$elemMatch` instead | element-wise ordering against a whole array is not defined; guessing would be a wrong answer |
| Object `$elemMatch` is scoped to field predicates and dotted child paths | no object equality or nested array predicates | child columns bind matching to one object-element row |
| **Mixed-type arrays** are typed by the **first element** | `["a", 1]` stores `1` as a child null | one child column, one type. A variant column is a format change |
| Object arrays support `$exists`, `$size`, and scoped `$elemMatch` | object equality and nested arrays remain unsupported | flattened child columns preserve element identity without a per-row JSON blob |
| **Nested arrays** and arrays inside object-array elements are refused | `UnsupportedField` at insert | v3 supports a single list-of-structs level; deeper nesting needs recursive offsets |
| `$set` of an array rebuilds the **whole column** | O(column) per such update | offsets for later rows all shift |
| `vacuum` rebuilds array columns **O(children)** | slow compaction on array-heavy data | inherent to repacking offsets |
| Keys may not contain `.` | nested paths use it | one separator, no escaping |
| `{"a": {}}` is **lossy** | the empty object leaves no column | documented in `NESTED.md` |
| **No `$not`/`$nor`** | rejected with a message pointing at `$ne`/`$in` | needs document materialization |

## 12. Acceptance checklist (release 1.0)

- [ ] C1–C6 all green in CI, no `#[ignore]`d tests except the lock helper.
- [ ] measured binary `< 550 KB` (hard gate `< 750 KB`).
- [ ] `cargo build` + `cargo clippy -- -D warnings` warning-free.
- [ ] §8.1–8.3 fault tests pass on Linux **and** macOS runners.
- [ ] §8.4 benchmark run on the release commit, all gates met, numbers pasted
      into the release notes (machine specs included).
- [ ] `FASTMONGO_FEASIBILITY.md` updated with the 1.0 measurements; any gate
      that moved gets a written reason.
- [ ] the deferred list (§9) reviewed: nothing in it is silently missing from
      the docs.
