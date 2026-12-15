# fastmongo

Embedded, crash-safe, single-file document database with a vectorized
MongoDB-style query engine. **The contract is [`SPEC.md`](SPEC.md); read that
first.**

```bash
cargo test --release          # 53 integration + 29 unit + 3 gate tests
cargo build --release         # 515 KB stripped (target < 550 KB, gate < 750 KB)
./target/release/fastmongo --file app.fdb -e 'insert clicks {"_id":1,"city":"Pune"}'
./target/release/fastmongo --file app.fdb -e 'find clicks {"city":"Pune"}'
./target/release/fastmongo --file app.fdb -e 'updateOne clicks {"_id":1} {"$set":{"city":"Mumbai"}}'
./target/release/fastmongo --file app.fdb -e 'deleteOne clicks {"_id":1}'
./target/release/fastmongo --file app.fdb -e 'aggregate clicks [{"$group":{"_id":"$city","n":{"$sum":1}}}]'
./target/release/fastmongo --file app.fdb ingest data.ndjson --coll clicks
./target/release/fastmongo --file app.fdb -e 'createIndex clicks city'
./target/release/fastmongo --file app.fdb -e 'find clicks {"tags":{"$elemMatch":{"$gt":1}}}'
./target/release/fastmongo --file app.fdb compact
```

One dependency (`libc`, for `flock` and directory `fsync`); everything else is
`std`: the JSON parser, the column store, the 1,024-bit masks, the WAL with
CRC32C frames, and atomic compaction.

## Why not just use mosql-file?

`mosql-file` is excellent at what it does: query CSV/NDJSON/JSON files with
Mongo syntax, zero install, 300 KB, and the data stays a text file you can
`git diff`. If that is your problem, **use mosql-file** — fastmongo is not a
better version of it.

They differ in what happens after the first write.

| | mosql-file | fastmongo |
| --- | --- | --- |
| Storage | your text file, in place | its own binary snapshot + WAL |
| `fsync` | **none anywhere** (`grep fsync src/sys.rs` = 0) | per commit, per compaction step |
| Crash safety | atomic rename only; asserted by inspection, *"no crash-safety tests"* (its README) | WAL frames with CRC-32C, torn-tail truncation, 10 fault-injection tests |
| `_id` uniqueness | **not enforced** on the append path (its README) | pk index, `DuplicateId` |
| Concurrent writers | *"not coordinated"* (its README) | cross-process `flock`, tested with a real child process |
| Repeated queries | re-parses the file every time | decode once, then ~5 ms per filter |
| Update/delete cost | rewrites the whole file | tombstone + WAL frame |

The rename is meaningfully atomic — a reader never sees a half-written file.
Without `fsync` it does not survive power loss: the rename can land while the
data does not, leaving an empty or truncated file. That is a deliberate
trade (speed, zero dependencies) and the README is honest about it.

**Choose fastmongo when** the data is a database rather than a file you edit
by hand: you need uniqueness, durability across a power cut, concurrent
safety, and more than a couple of queries against the same data.

**Choose mosql-file when** the file *is* the deliverable, or you need CSV
interop, one-shot queries, or a 300 KB binary.

## What this is not

A 5M-document analytics engine. The single-file, single-writer design targets
working sets of ~50–250 MB. `SPEC.md` §9 lists what is deliberately deferred
(zone maps/range indexes, compression, `$facet`, mmap) with the reason for each.

## Status

The object-array snapshot format v3 stores ordered object elements in child
columns, retains readers for formats 1 and 2, and upgrades old files before
object-array writes. Object `$elemMatch` evaluates all predicates against the
same element. The scoped aggregation subset now includes `$unwind` and
same-database equality `$lookup`; these stages materialize documents, while
pipelines without them retain the columnar match/group path. Nested arrays,
`$facet`, and broader MongoDB semantics remain out of scope. `bench/compare.py`
is measured in [`BENCH.md`](BENCH.md) against mosql-file, SQLite and DuckDB.
Streaming ingest (§4.2) and the 5M benchmark harness (§8.4) remain tracked in
SPEC §12a.
