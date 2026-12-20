# mosql-file — internals, benchmarks & design notes

Technical companion to the [README](../README.md). Everything here explains
**how and why** mosql-file is built the way it is: the zero-dependency
constraint, the size budget, the architecture, the benchmark tables, and what
the test suite does (and does not) prove. For usage, start at the
[README](../README.md); for the HTTP protocol, see
[serve-usage.md](serve-usage.md).

## Contents

- [Why zero dependencies is a hard constraint](#why-zero-dependencies-is-a-hard-constraint)
- [Build from source, in detail](#build-from-source-in-detail)
- [Performance](#performance)
- [Is the CLI faster than doing it in your language?](#is-the-cli-faster-than-doing-it-in-your-language)
- [And against compiled languages?](#and-against-compiled-languages)
- [Architecture](#architecture)
- [What the tests do and do not prove](#what-the-tests-do-and-do-not-prove)
- [Scope: what v1 deliberately does not do](#scope-what-v1-deliberately-does-not-do)

---

## Why zero dependencies is a hard constraint

`mosql` already ships an in-memory engine (`umosql/memory`) with the same
`CollectionApi`. `mosql-file` is the **persistent, zero-install sibling**: it
stores collections as plain text files you can edit in `vim`, diff in git, ship
to a colleague, or query with `awk`. It is meant for fixtures, seed data, small
tools, CI jobs and anyone who wants Mongo-style queries on a CSV without
running a server.

Two hard constraints shaped the design:

| Constraint | How it is met |
| --- | --- |
| `[dependencies]` completely empty | Pure `core` + `alloc`; every OS call is a handful of `extern "C"` declarations in `src/sys.rs`. |
| Release binary `< 350 KB` | The crate is `#![no_std]` with a custom `#[panic_handler]`, starts at the C `main` symbol (no Rust runtime shim) and is built with `opt-level="z"`, fat LTO, `codegen-units=1`, `strip`, `panic="abort"`. |

`std` alone blows the budget before a single line of our code is linked:

| Build | Size |
| --- | --- |
| `fn main() {}` with `std` (same release profile) | 299,680 B |
| `std` + `TcpListener` echo server | 316,064 B |
| this crate, linked against `std` (`--features std-panic`) | 529,088 B |
| **this crate, `no_std` + `alloc` (shipped)** | **298,048 B** |

So "zero dependencies" is enforced literally (`[dependencies]` is empty,
`Cargo.lock` has one package) and the crate is `#![no_std]` on top of `alloc`:
JSON, CSV, regex-ish matching, the allocator and the CLI all fit in 300 KB
(298,048 B on x86_64-linux — 249,744 B with `--no-default-features`,
i.e. without the HTTP serve surface; CI publishes a symbol-level size
report on every run). Deeper cuts are possible with a nightly
`-Zbuild-std` + `panic_immediate_abort` build (see
[`../scripts/smallest.sh`](../scripts/smallest.sh)), which is optional and not
required by the size gate.

---

## Build from source, in detail

```bash
cd mosql-file
cargo build --release
ls -l target/release/mosql-file          # 291 KB on x86_64-linux (298,048 bytes)
scripts/check-size.sh                    # enforces < 350 KB + zero deps
```

Tests:

```bash
cargo test                               # unit suite (incl. the size gate)
cargo t                                  # + 32 integration tests
cargo test --features std-panic          # same thing, spelled out
```

The `std-panic` feature only affects *test* builds: integration tests link
`std`, so the crate's own `#[panic_handler]` must be compiled out. Release
builds never enable it. `cargo t` is the alias for exactly that
(`.cargo/config.toml`).

Optional: an even smaller build (~150 KB) by recompiling `core`/`alloc` with
`panic_immediate_abort` via `-Z build-std` (nightly) — see
[`../scripts/smallest.sh`](../scripts/smallest.sh). The plain
`cargo build --release` binary is the supported artifact and already satisfies
the 350 KB budget.

Link-time size knobs (`--gc-sections`, pinned 4 KB page size) live in
`.cargo/config.toml` and are documented there; they pay for the
flat-object/arena parser without growing the binary. CI additionally
strips `.eh_frame`/`.eh_frame_hdr` (~50 KB of unwind data a
`panic=abort` crate never uses) *after* linking — see
[`scripts/strip-eh.sh`](../scripts/strip-eh.sh); rust-lld rejects
`--remove-section`, so no link flag can do it.

---

## Performance

Measured on a 1,000,000-row NDJSON file (66 MB), x86_64, warm page cache,
`bench/run.sh` (regenerate the corpus with
`python3 bench/gen.py /tmp/mosql-bench 1000000`):

| Operation | Time | Peak RSS |
| --- | --- | --- |
| `find --limit 20` (early exit) | 0.21 s | 0.9 MB |
| `find-one` | 0.21 s | 0.9 MB |
| `count` with filter | 0.22 s | 0.9 MB |
| `count {}` (full scan) | 0.10 s | 0.9 MB |
| `distinct city` | 0.24 s | 0.9 MB |
| `aggregate $group` | 1.01 s | 0.9 MB |
| `$match` → `$count` | 0.21 s | 0.9 MB |
| `find --sort … --limit 5` (top-K) | 1.03 s | 2.4 MB |

### 2,000,000 rows, three independent runs

The table above is one 1 M-row NDJSON run. The numbers below are the CSV and
NDJSON paths on a 2 M-row corpus (235 MB), from `bench/gen.py`, measured on
GitHub's `ubuntu-latest` runners. Each cell is the **median of three whole
runs**, with the spread shown, because a shared runner is noisy: the same
binary measured 18 s and 31 s for the same nine queries on two runs.

| Query | Before | Median | Spread |
| --- | --- | --- | --- |
| csv `count {}` | 1681 ms | **200 ms** | 167–273 |
| csv `count {city:"Pune"}` | 812 ms | **639 ms** | 468–861 |
| csv `find-one {id:500}` | 471 ms | **3 ms** | 3–4 |
| csv `find-one {amount:{$gt:899.99}}` | 216 ms | **157 ms** | 117–219 |
| csv `$group` by city | 2134 ms | **1684 ms** | 1338–2295 |
| csv `count {id:{$lt:1000}}` | 576 ms | **460 ms** | 335–631 |
| ndjson `count {}` | 221 ms | **178 ms** | 144–204 |
| ndjson `count {city:"Pune"}` | 435 ms | **385 ms** | 308–488 |
| ndjson `$group` by city | 2075 ms | **1845 ms** | 1418–2452 |

Two are worth calling out. `count {}` on CSV is **8.4x** faster because
counting records only needs to know where records end, so the byte counter
never builds a cell, an object, or a `Val` (`count_delimited`). `find-one` on
a unique column is **157x** faster because it now stops at the match instead
of reading to EOF.

The rest are 1.1–1.4x. That is the honest picture: a full filtered scan or a
`$group` is dominated by the work every matching row requires, and no amount
of stopping early changes a scan that has to touch every row. Where a target
number was not met, it is stated rather than rounded up — `$group` at 1684 ms
against a 250–450 ms goal is 3.7x over, and that gap is the parser and the
hash-map insert per row, not scheduling.

Filters get the same answers as before but usually never parse the documents:
the query is compiled into a **prefilter** of literal needles (field names and
string values), which is tested against raw line bytes in 256 KB windows with
an SSE2-anchored search. Only lines that can match are framed and decoded — for
`{"city":"Pune"}` that is 125 k of 1 M rows.

Five design choices produce these numbers:

* **Streaming / windowed scans.** Flat formats are read in large buffers and
  fed straight into a callback; a document exists only while it is being
  matched. Memory is O(1) in rows instead of ~14× the file size.
* **Query prefilter.** Impossible lines are rejected on bytes alone, before any
  JSON work. It is one-sided by construction: a false positive only costs a
  parse, and a differential test (`prefilter::tests::never_changes_results`)
  pins that a rejected line never matches.
* **Early exit.** Without `--sort`/`--distinct`, `find`/`find-one`/`count`
  stop decoding as soon as the requested window is full.
* **Flat, arena-backed documents.** Objects are a flat `Vec` of pairs (not a
  tree map: linear beats B-tree search at 4–8 fields), and a whole document's
  strings come out of one bump allocation instead of one heap block per field.
  On this allocator a small `malloc` costs ~100 ns, so that is the difference
  between 1.8 µs and 0.6 µs per parsed row.
* **Bounded top-K.** `--sort` together with `--limit` keeps a `k`-element heap
  instead of sorting the table, so `--sort … --limit 5` costs 2.4 MB, not
  1.6 GB.

`count {}` skips decoding entirely (one pass over line bytes). A full parse is
~0.6 µs per row; `sort` *without* a limit still has to hold every row (O(n)
memory) — that is inherent to sorting. `$group` is the slowest path because it
evaluates the group key and accumulators per row in addition to parsing.

### CSV/TSV scans

Delimited files get two more shortcuts, because on those formats the row split
itself is the whole cost of a scan:

* **Quote-free split.** A line with no `"` in it needs no RFC-4180 state
  machine, so it is split directly. A differential test
  (`columns_tests::plain_splitter_agrees_with_rfc4180`) pins the two readers
  together, including CRLF and the lone-CR case the shortcut declines.
* **Column projection.** The query's field names are resolved to column
  indices once, after the header, and a row is judged by walking delimiters
  only as far as the last column it needs — the rest of the line is never
  split, and no document is built for a row that cannot match.

Simulating both algorithms on 2,000,000 rows / 55 MB (`{city:"Chennai"}`, one
of four columns) gives:

| Row pipeline | Time |
| --- | --- |
| per-char quote state machine, object built per row | 1097 ms |
| split every cell, scratch document | 626 ms |
| **split only up to the queried column** | **136 ms** |

so the end-to-end change is **~8×** over the previous delimited scan. The
projection is exact rather than approximate: anything it cannot judge from the
raw text (a quoted line, a lone CR, a row too short to tell an absent field
from a null one) falls back to the full split, and a differential test pins
the projected result to the unprojected one for every query shape.

---

## Is the CLI faster than doing it in your language?

Fair question, and it depends on the workload. Benchmark:
[`../bench/vs-native.mjs`](../bench/vs-native.mjs), one self-contained script,
same question and same file for every contender, all answers cross-checked
before anything is timed.

```bash
MOSQL_FILE=/path/to/mosql-file node bench/vs-native.mjs 200000
```

GitHub `ubuntu-latest`, 200,000 rows / 8.3 MB, median of 5 runs:

| Workload | mosql-file | native Node | native Python |
| --- | --- | --- | --- |
| one cold `count {city:"Pune"}` | **26 ms** | 62 ms (stream) / 54 ms (bulk) | 226 ms |
| same query 20×, per query | **20 ms** (`--stdio`) | 51 ms (re-reads) | — |
| data already in a JS array | — | **2 ms** | — |
| 1,000 rows, one cold query | 3 ms | **0.3 ms** | — |

The first row is the case the CLI is for: a cold query over a file your
process never parsed. A compiled reader with a byte-level prefilter does in
one pass what `JSON.parse` does in two, so it wins by **2–9×** on the same
bytes, and it wins biggest against Python.

The last two rows are where the CLI loses, and they are the common cases in a
long-running app. If the records are already objects in memory, a CLI has to
serialize a request, start a process and re-read the file to answer a question
`rows.filter(...)` answers in 2 ms. Under ~1,000 rows even a JSON parse costs
less than a process spawn. Use the CLI to fetch or pre-aggregate, then answer
repeated questions from memory — `--stdio` keeps one process alive and removes
the spawn (20 ms vs 26 ms), but it cannot remove the file read.

---

## And against compiled languages?

Same question, same 8.3 MB / 200 k-row file, each language compiled and run
with its own optimiser flags (`go build`, `zig build-exe -O ReleaseFast`,
`cc -O2`) — [`../bench/vs-compiled.mjs`](../bench/vs-compiled.mjs). Sources in
[`../bench/native/`](../bench/native/); each language is written twice, naive
and tuned.

| Contender | Time | What it does |
| --- | --- | --- |
| go tuned | **12 ms** | scans bytes for `"city"`, compares in place |
| rust | **13 ms** | same scanner as C, same scope, `rustc -O` |
| C | **15 ms** | hand-written scanner, never allocates (130 lines) |
| mosql-file `-O3` | 30 ms | **the same engine, built for speed instead of size** |
| zig tuned | 40 ms | `std.json.Scanner` tokens, no tree per line |
| **mosql-file** | 45 ms | the shipped build: `opt-level="z"`, 280 KB |
| go | 195 ms | `encoding/json` into a struct per line |
| zig | 224 ms | `std.json.Value` tree per line |

Rust is not slower than C. At the same scope, `rust` and `c` are 13 and 15 ms
— a difference smaller than this runner's run-to-run noise (C measured 10 and
12 ms on earlier runs of the same commit). What looked like C beating Rust was
C beating *a different program*: `mosql-file` is a general engine compiled with
`opt-level="z"` to stay inside a 350 KB budget, so its time is the price of
that decision, not of the language. Building the identical source at
`opt-level=3` moves it from 45 ms to 30 ms — the size budget costs about a
third of the speed, which is a trade worth knowing and easy to measure.

Read the gaps, not the ranking. The spread **inside** one language (go 12 ms
vs 195 ms; zig 40 ms vs 224 ms) is 5–16×, far larger than the spread between
languages. Both versions of each are ~40 lines of stdlib. What decides the
number is whether you build a document per row: the CLI and the tuned versions
scan and compare in place, the naive versions allocate a tree and throw it
away.

So the honest summary is **the CLI is not faster than a well-written compiled
program — it is faster than the obvious one, and it is already written**. It
lands within noise of tuned Zig and 2.5–3× off tuned Go, Rust and C, while the
naive Go/Zig idiom it replaces is 4–5× slower than it. That is the trade: you
write no scanner, and you get CSV, `$group`, `$lookup`, `--sort` and error
handling for free.

One caution on the tuned rows, since they are the ones that make the CLI look
average: each was written by someone who already knew where the cost was, after
measuring the naive one — and `rust`/`c` reuse the same byte-offset shortcut.
`count_tuned.go` also compares `"city":` by byte offset, which holds for this
corpus but not for `{"city" : "Pune"}` with a space, or a nested object that
happens to contain the same key. The CLI has to be right about all of that;
these 40-line programs do not. Comparing them is fair on speed and generous to
the native side on scope.

---

## Architecture

```text
mosql-file/
├── Cargo.toml          0 dependencies + size-optimised profiles
├── tests/spec.rs       integration tests for every spec-mandated behaviour
├── src/
│   ├── main.rs         no_std entry point (C `main`, no Rust runtime shim)
│   ├── lib.rs          crate root (`#![no_std]`, `extern crate alloc`)
│   ├── cli.rs          argv grammar, flag parsing, dispatch, --help
│   ├── json.rs         `Val` + strict/relaxed parser + JS-style serializer
│   ├── pattern.rs      compact `$regex` matcher (anchors/wildcards/case)
│   ├── codec.rs        streaming reader + codecs + atomic writer + $group stream
│   ├── engine.rs       filters, `$expr`, projections, updates, `$group`, top-K
│   ├── store.rs        target resolution (--db vs file vs stdin) + executor
│   ├── stdio.rs        persistent JSON-RPC loop
│   ├── serve.rs        HTTP/1.1 server: POST /query, static files, /health
│   └── sys.rs          libc (unix) / kernel32 (windows) FFI, allocator, panic
├── bench/
│   ├── gen.py          deterministic 200k/1M-row corpus generator
│   ├── run.sh          times the common access patterns
│   ├── native/         the same query in Go, Zig and C (naive + tuned)
│   ├── vs-native.mjs   CLI vs the same query in Node/Python
│   └── vs-compiled.mjs CLI vs the same query compiled
└── scripts/
    ├── check-size.sh   verifies zero deps + < 350 KB (and runs the test suite)
    └── smallest.sh     optional nightly build-std size recipe
```

`sys.rs` is the only place with `unsafe`: a `malloc`-backed `GlobalAlloc`,
file and directory primitives, stdin/stdout/stderr, `clock_gettime` for `_id`
generation and `getpid`. Windows uses `kernel32` (`CreateFileW`,
`MoveFileExW`, `FindFirstFileW`, …) with UTF-16 conversion, so paths with
non-ASCII characters work.

---

## What the tests do and do not prove

The suite is roughly a hundred unit tests plus 32 integration tests. They run
on Ubuntu, macOS and Windows; the last full run was green on all three.

Where it is strong:

* **Differential tests against the slow path.** The delimiter splitter, the
  record counter and the column projection are each checked against an
  independent RFC-4180 reader on the same 13-odd awkward bodies: quoted
  newlines, escaped quotes, CRLF, blank lines, a whitespace-only line, an
  empty file, and a final line with no trailing newline.
  `scripts/sim/csv.test.mjs` holds JavaScript mirrors of the same routines so
  the *algorithm* can be exercised without a Rust toolchain.
* **"Never changes the answer" properties.** `find`/`find-one`/`count` results
  are compared with and without the prefilter, with and without the
  projection, and with 25 skip/limit combinations. These are the tests that
  pay for themselves — every real bug in this session was found by one of
  them.
* **Lint for the CI mistakes that actually happened**, in `scripts/lint.py`: a
  workflow `if:` that references `matrix`, a `#[test]` that takes arguments, a
  module that is not declared, and a `cap` used with no `max_rows` in scope.

Where it is weak, stated plainly:

* **No property/fuzz testing.** Everything is example-based. The hangs and the
  short-page bug were all found by specific bodies someone thought to write; a
  random byte generator over the delimited readers would have found the
  unterminated-last-line hang on its own.
* **No concurrency or crash-safety tests.** Atomic writes are asserted by
  inspection, not by killing the process mid-write.
* **Timing is not tested.** The benchmarks are measured out of tree, so a
  regression in throughput is invisible to `cargo test`.
* **The 2 M-row corpus is not in CI by default** — it is 235 MB and runs only
  on dispatch. A speed regression therefore ships silently until someone runs
  the benchmark.
* **Format coverage is finite.** CSV/TSV, NDJSON, JSON array and text are
  covered; there is no cross-format equivalence harness that replays one
  logical corpus through all of them and compares every query result — which
  is the test that would best pin "same answers everywhere".

---

## Scope: what v1 deliberately does not do

These were considered and are **out of scope for v1** — the engine, CLI and
`--stdio` modes are unaffected, and nothing here is a stub in the code:

* **No auth token or REST-route sugar on `serve`.** The HTTP server itself
  shipped: a single-threaded `accept` loop, `GET /health`, `POST /query`,
  static files from `--static`, request bodies capped at 1 MB. What is
  deliberately *not* in it: `--token` bearer auth (loopback is the trust
  boundary), `GET /collections`, and TLS. Reverse-proxy it if it ever leaves
  the host.
* **No BSON, no S3.** Local paths and `-` (stdin) only — plus
  `serve --target` serverless DBs over HTTP (Turso/Neon/D1/PlanetScale/
  Layerbase) in `--features remote` builds.
* **No heavy regex engine.** `$regex` is the wildcard/anchored matcher in
  `pattern.rs`; `^ $ . * ? [...]` and the `i` option, nothing more.
* **No concurrent writers.** Two processes writing the same file
  last-write-wins.

---

Back to the [README](../README.md).
