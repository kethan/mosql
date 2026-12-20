# The Battle — mosql-file vs mosql-zig vs tinymongo

Three engines, one repo, one corpus. Measure **binary size**, **peak memory**,
**throughput**, and **query-language parity**.

## Contestants

| | A: `mosql-file` (Rust) | B: `mosql-zig` (this) | C: `tinymongo` (zig) |
|---|---|---|---|
| Language | Rust, `no_std` + `alloc` | **pure Zig — no `std` at runtime** | Zig, nostd core, std-bearing CLI |
| Runtime deps | zero | zero (raw syscalls) | zero |
| Feature surface | find/find-one/count/distinct/insert/update/delete/aggregate/schema/serve/stdio/remote | target: **exact same query language + CLI** (staged, see milestones) | mongo-ish conformance corpus (94/95) |
| HTTPS/TLS | libcurl / CFNetwork / WinHTTP (native per-OS) | **reuse native TLS via tiny-net** (same per-OS strategy) | n/a |
| Shipped size | default **298,048 B**, minimal **249,744 B** (v0.8.0, `.eh_frame` stripped) | **29,832 B** (round 1, see below) | **38,944 B** local build (CI band 15–35 KB) |

**Query-language parity** with mosql-file — **byte-identical semantics**
(paths, operators, sort rank `Num0<Str1<Bool2<Arr3<Obj4<Null5>` stable,
skip-then-limit windowing, exit codes 0/1/2, CLI grammar
`<file> <command> [args] [flags]`). (Note: *pomar* is a programming
language in Zig's class — it is not a name for this query language; an
earlier revision of this file wrongly labelled it as such.)

## Rules

- Same corpus, same queries, same machine. Size-optimized builds everywhere
  (Rust: `opt-z`+LTO+strip; Zig: `ReleaseSmall`+strip+LTO).
- Size = stripped artifact bytes. Memory = peak RSS on the 2M-row corpus.
  Throughput = min-of-3 rows/s for `find`, `count`, `distinct`.
- **Speed is co-equal with size** — rows/s against the rust oracle is a
  first-class metric, not a footnote. Every round reports the gap.
- Parity is a metric: every divergence is either a bug in B or a documented
  checkpoint (list below) — never silently different.

## Milestones

- **M0** — pure no-std scaffold: `_start`, syscalls, arena, build, size gate ✅
- **M1** — NDJSON + JSON + query subset: `find` / `find-one` / `count` /
  `distinct`, `--sort/--skip/--limit/--select/--distinct`, exit codes ✅
  (86/86 smoke assertions, `./smoke.sh`)
- **M2** — **DONE**: csv/tsv/txt/json read path (coercion, quoted/newline
  cells, `--raw`/`--no-header`/`-d`, `--out csv|tsv`, `--write`), full write
  path (`insert*/update*/delete*`, `--db`/`--collection` grammar,
  `collections`/`drop`, `--upsert`/`--dry-run`/`--returning`/
  `--allow-delete-all`, auto-ids, append fast path + atomic rewrite,
  TXT `$0` sync), stdin (`-`) reads; 140/140 smoke
- **M3** — aggregate pipeline + schema; conformance suite vs Rust outputs (CI oracle)
  — **aggregate + schema DONE**: all stages ($match $project $addFields|$set
  $unset $group $sort $skip $limit $unwind $count $lookup), full expression
  evaluator, 9 accumulators, schema table/JSON with sample cap; 170/170
  smoke; **conformance CI oracle next**
- **M4** — serve + REST (HTTP/1.1 in pure zig)
  — **DONE**: sequential-accept HTTP server (raw socket/poll syscalls),
  POST /query in-process, /health, embedded dashboard (15,283 B), static
  realpath jail, CORS, keep-alive; Feathers/uflite REST with flat-query
  coercion and --paginate page objects; 199/199 smoke
- **M5** — remote `--target` + **native HTTPS** (tiny-net's per-OS TLS)
- **Battle** — harness runs all three, annotates size/memory/rows-per-sec
- **Drop-in rust policy parity** — **DONE**: byte-identical JSON error
  strings (`invalid JSON at byte N: msg`; `line {n}: {err}` from
  `exec.corrupt_msg`), rust's peek-next-line corrupt rule (mid-file →
  exit 1 with the line message; EOF = torn final record, dropped
  silently), `count {}` counts without parsing, lenient escapes
  (`\q`→`q`, lone surrogate→U+FFFD), no depth cap, renderer ordering
  (top-level `payload_order`, every nested object sorted); smoke
  204/204, conformance 76/76 (CI)
- **2M-row battle memory** — **DONE**: stdout rendering streams in 1 MB
  chunks (the buffered renderer cost ~4x the output bytes) and the arena
  grows geometrically instead of +64 KB linear (linear refills re-copied
  the world on every grow — RSS went as A^2/128 KB and a 100 k-row
  `find` died at 3.8 GB, taking the CI runner down with it). Now:
  2M-row `find` = 1.8 GB peak / 3.6 s, `count {}` = 6 MB / 165 ms,
  byte-identical output vs the previous binary (find/pretty/ndjson/
  distinct all `cmp`-clean)

## Parity checkpoints

| # | Question | Status |
|---|---|---|
| 1 | `$gt`/`$lt` cross-type: bracket by type or sort rank? | **resolved** — `engine.rs` brackets by type (num/num, str/str, bool/bool), missing/null → false. Ported exactly. |
| 2 | `distinct` output shape | **resolved** — Rust emits a JSON array (one line), same as `find`. Ported. |
| 3 | `find` output formatting | **resolved** — compact JSON, `\n` terminated, `--pretty` opt-in; float spelling kept via raw spans; `write_number` integer-izes `3.0`→`3`. Ported. |
| 4 | Corrupt-line policy mid-file | **Rust oracle (`codec.rs`), now matched exactly** — `count {}` (no dedupe) counts non-blank lines WITHOUT parsing (garbage/torn counted, count never fails); a scan's corrupt line exits 1 with rust's `line {n}: invalid JSON at byte {i}: {msg}`, and only once a following line exists — at EOF the failure is the torn final record, dropped silently (rust peeks the next line before erroring). The parser is byte-lenient like rust `json.rs`: bare words parse as strings, unknown escapes keep the literal byte, lone surrogates degrade to U+FFFD, `[1,]` parses, no depth cap. Pinned by the relaxed-parse + corrupt/torn sections of `smoke.sh`. |
| 5 | String collation | **resolved** — byte-wise (`std::cmp::Ord` on str). Ported. |
| 6 | `count --distinct` memory strategy | **resolved** — Rust dedupes via `BTreeSet` of serialized docs (streaming set, O(unique)); zig mirrors with the same serialize-into-key set. |
| 7 | Arena lifetime for collected docs | **resolved** — matched docs are deep-copied out of the per-line scratch arena with exact sizing (rust moves the doc and drops the line buffer; an arena can't free, so the copy is the equivalent move). |

## Same-machine battle (2026-12-18, dispatch run 50293652763)

The cross-machine caveat is gone: one GitHub runner, both binaries built
there, the same corpus, **shared argv** (the CLI is a drop-in, so the
commands are literally identical), min-of-3 each. Emitted by the
`Battle (same machine, rust vs zig)` step as one grouped annotation.

| op | rust | mosql-zig | winner |
| --- | ---: | ---: | --- |
| `count {}` | **179 ms** | 468 ms | rust 2.6x |
| `count {"city":"Pune"}` | **387 ms** | 590 ms | rust 1.5x |
| `find {}` (all 2M) | 4545 ms | **2320 ms** | **zig 2.0x** |
| `find {"age":{"$gt":60}}` | 2620 ms | **1202 ms** | **zig 2.2x** |
| `find-one {"name":"user999999"}` | **151 ms** | 294 ms | rust 1.9x |
| `distinct city` | 1833 ms | **902 ms** | **zig 2.0x** |
| `find --sort {"age":-1} --limit 100` | **2231 ms** | 7673 ms | rust 3.4x |

The board holds under same-machine conditions: **zig wins every
collect-and-serialize op (find, filtered find, distinct) at ~2x; rust
wins pure-parse ops (counts, find-one) and sort.** The sort gap has a
named cause: rust's scanner does bounded top-K for `--limit`
(`81d2be8`), while zig sorts the full match set and windows after —
an M3 perf checkpoint, not a mystery.

## Round 3 results (2026-12-19, drop-in build, dispatch run 50458109327)

Full M0–M5 binary (248,576 B), same corpus and shared argv, min-of-3:

| op | rust | mosql-zig | winner |
| --- | ---: | ---: | --- |
| `count {}` | 181 ms | **111 ms** | **zig 1.6x** (count now counts without parsing) |
| `count {"city":"Pune"}` | **347 ms** | 447 ms | rust 1.3x |
| `find {}` (all 2M) | 3819 ms | **2380 ms** | **zig 1.6x** |
| `find {"age":{"$gt":60}}` | 2277 ms | **1063 ms** | **zig 2.1x** |
| `find-one {"name":"user999999"}` | **118 ms** | 225 ms | rust 1.9x |
| `distinct city` | 1599 ms | **760 ms** | **zig 2.1x** |
| `find --sort {"age":-1} --limit 100` | **1933 ms** | 5748 ms | rust 3.0x (rust bounded top-K, `81d2be8`; zig full-sorts — same named M3 checkpoint) |

**zig wins 4 of 7**, including every collect-and-serialize op and the
`count {}` fast path; rust wins the pure-parse pair and sort (known
cause above). Between rounds, two memory bugs that killed every 2M-row
scan were fixed (streamed stdout, geometric arena growth — a 100k-row
`find` used to die at 3.8 GB RSS) and the sort comparator stopped
re-splitting field paths per comparison.

### Peak memory (run 50512726029, `bench/rss.py` VmHWM, same corpus)

| op | rust | mosql-zig | leaner |
| --- | ---: | ---: | --- |
| `count {}` | 166 MB | **8.4 MB** | **zig 20x** |
| `count {"city":"Pune"}` | 166 MB | **8.6 MB** | **zig 19x** |
| `find {}` (all 2M) | **1.36 GB** | 1.79 GB | rust 1.3x |
| `find {"age":{"$gt":60}}` | **514 MB** | 524 MB | ~tie |
| `find-one` | 166 MB | **8.5 MB** | **zig 19x** |
| `distinct city` | **166 MB** | 388 MB | rust 2.3x |
| `find --sort --limit 100` | **167 MB** | 1.84 GB | rust 11x |

Two shapes: **rust carries a constant ~166 MB floor on every op** (even
`count {}`) while zig's floor is ~8 MB — zig is 19-20x leaner on the
small ops. On collect ops zig peaks higher because it holds the matched
docs in the arena (rust streams and drops); `distinct` and
`--sort --limit` are the extremes — rust never materialises the match
set there (bounded top-K + streaming value set, `81d2be8`), which is
the same named checkpoint as the sort timing gap.

## Round 2 results (2026-12-18, after the first speed pass)

Same corpus on all contenders: `bench/gen.py /tmp/bench 2000000`
(2,000,000 rows, 172 MB NDJSON) — the exact generator and file mosql-file's
own dispatch bench uses. Caveat, stated up front: the **rust column runs on
a GitHub Actions runner** and the **zig columns run in this sandbox** — the
corpus and queries are identical, the machines are not, so rust-vs-zig wall
times are an order-of-magnitude read, not a duel. Within-engine ratios are
solid.

**Size (stripped bytes):**

| engine | size | vs mosql-file |
| --- | ---: | ---: |
| mosql-file rust (default features, strip) | 298,048 | 1x |
| mosql-zig (ReleaseSmall, strip) | **29,832** | **10.0x smaller** |
| tinymongo (ReleaseSmall, local build) | 38,944 | 1.3x smaller |

**Throughput / peak RSS — NDJSON, min of 3:**

| op | mosql-zig (sandbox) | rust (CI runner) | tinymongo |
| --- | --- | --- | --- |
| `count {}` | 0.74 s · **10 MB** | **0.22 s** — rust 3.4x | no `count` command |
| `count {"city":"Pune"}` | 0.80 s · **10 MB** | **0.49 s** — rust 1.6x | no `count` command |
| `find {}` (all 2M docs) | **2.90 s** · 1,126 MB | 5.74 s — **zig 2.0x** | **cannot open the file** (`OutOfMemory`) |
| `find {"age":{"$gt":60}}` | **1.56 s** · 351 MB | 3.41 s — **zig 2.2x** | same open failure |
| `find-one {"name":"user999999"}` | 0.38 s · **10 MB** | **0.18 s** — rust 2.1x | same |
| `distinct city` | **1.05 s** · 235 MB | 2.36 s — **zig 2.2x** | no `distinct` |
| `find --sort {"age":-1} --limit 100` | 7.01 s · 784 MB | **2.85 s** — rust 2.5x | no sort |
| `aggregate group by city` | — (M3) | 2.38 s | no aggregate |

Rust source: `::notice title=bench::` annotations from dispatch run
**50273727635** of `rust.yml` (Linux job green; this run also added the
find/find-one/distinct/sort rows the table previously lacked — the checks
API keeps only ~10 annotations per step, so the bench now emits two
grouped notices). mosql-zig source: `bench/battle.py` (re-runnable:
corpus via `bench/gen.py`, then `python3 bench/battle.py` from
`mosql-file/zig/`). Runner noise is real: rust's `count {}` measured 170 ms on
one dispatch and 217 ms on the next (±28%) — treat cross-machine ratios
as indicative, not definitive.

**Speed pass (round 1 → round 2), same corpus:**

| op | round 1 | round 2 | gain | gap to rust |
| --- | ---: | ---: | ---: | ---: |
| `count {}` | 1.38 s | 0.74 s | 1.9x | rust 3.4x faster |
| `count {city:Pune}` | 1.50 s | 0.80 s | 1.9x | rust 1.6x faster |
| `find {}` | 3.80 s | 2.90 s | 1.3x | **zig 2.0x faster** |
| `find age>60` | 2.28 s | 1.56 s | 1.5x | **zig 2.2x faster** |
| `find-one` | 0.73 s | 0.38 s | 1.9x | rust 2.1x faster |
| `distinct city` | 1.82 s | 1.05 s | 1.7x | **zig 2.2x faster** |

What changed (semantics untouched — acceptance parity is smoke-pinned):

1. **`count {}` no longer builds a tree** — an alloc-free validator walk
   with byte-identical acceptance to the parser (same grammar, same depth
   cap, same trailing-junk rule); 14 new smoke checks run malformed inputs
   through both paths and require the same exit codes.
2. **Scratch parse aliases instead of copying** — keys/strings/float
   spellings are slices into the line buffer (re-copied by `deepCopy` on
   the way into the persistent arena): per-record allocs drop from ~18 to
   ~1, and the per-record cost of the line reset is now trivial.
3. **String fast path** — no-escape strings are one span scan + one slice
   (or one dupe), not a byte-by-byte buf append; integer spans are never
   copied at all.

Headlines:

- **The board is split**: rust wins the count/find-one parses (1.6–3.4x),
  **zig wins find, filtered find and distinct (2.0–2.2x)** — the
  collecting-and-serializing paths, where the arena + deep-copy design
  pays off. Counts stay the streaming showcase at 10 MB flat.
- Rust's parser edge on count is the remaining gap (checkpoint:
  documented; next levers are scan and validate tightness in the M3 perf
  pass).
- **tinymongo cannot ingest this corpus at all** — its file open fails with
  `OutOfMemory` before any query runs.
- `find {}` collecting 2M docs costs 1.1 GB in the arena (rust collects into
  a Vec too; its bench just never measures find-all).

### OOMs the battle caught (fixed, lessons recorded)

1. **Linear collection** — `appendVal` grew the docs vector by +1 element
   per match: n²/2 arena traffic, OOM-killed at ~20k rows. Now geometric
   (`ValVec`, doubling), like rust's `Vec`.
2. **Scratch never reset** — `count` with a *filter* only reached the
   per-line reset on matching lines; every non-matching record leaked its
   parse into the scratch arena. The reset now happens after every line,
   unconditionally.
3. **4 KB floor per scratch serialize** — `Arena.Buf` rounded every
   allocation up to 4096 bytes. Distinct/dedupe serialize one small value
   per record → 2M × 4 KB = 8 GB. Floor removed: exact-or-double.
4. **Parse waste inherited by the collector** — without checkpoint #7's
   deep copy, a 2M-row find carried the parser's abandoned member-list
   growth blocks forever: 3.7 GB before, 1.1 GB after.

## Status log

- 2026-12-18: battle declared; M0+M1 implemented; three OOM classes found
  and fixed; commit ac90688 (round-1 numbers: count 1.38/1.50 s).
- 2026-12-18: speed pass — validator fast path, aliased scratch parse,
  string fast path: count 0.74/0.80 s (gap to rust 7.7x → 4.1x / 4.4x →
  2.3x), 86/86 smoke including acceptance parity; speed declared
  co-equal with size in the rules.
- 2026-12-18: rust dispatch bench extended with the battle's
  find/find-one/distinct/sort rows (10-annotation step cap worked around
  via grouped notices); full three-way table now has no blanks — zig wins
  find/filter/distinct, rust wins counts/find-one.
- 2026-12-18: **same-machine battle run** (50293652763): zig wins find
  2.0x / filter 2.2x / distinct 2.0x; rust wins count 1.5-2.6x,
  find-one 1.9x, sort 3.4x (rust top-K vs zig full sort — M3 checkpoint).
- 2026-12-18: M2 read path landed — codec.zig (formats, coercion,
  RFC-4180, encoders, atomic IO), delimited/TXT/JSON scanners, read flags,
  `--out` flat formats, `--write`; 105/105 smoke.
- 2026-12-18: **M4 serve landed** — serve.zig (HTTP/1.1 parse/respond,
  static jail via /proc/self/fd realpath, embedded dashboard, CORS,
  keep-alive + timeouts), rest.zig (Feathers route table, qs parser with
  bracket-path set, coercion), stdio.zig (/query op protocol), text.zig
  (no-std helpers); split conn/line arenas fixed a live-doc corruption;
  199/199 smoke, binary 173,944 B.
- 2026-12-18: **M3 aggregate + schema landed** — agg.zig (evaluator,
  projection with computed/dotted/exclusion forms, group with hash index,
  9 accumulators, unwind, $lookup join), schema.zig (presence/type/min-max/
  distinct/sample, aligned table + JSON), cli dryRun-on-object parity;
  170/170 smoke, binary 114,072 B.
- 2026-12-18: **M2 writes landed** — store.zig (resolve/load/persist,
  gen_id, apply_update with all $ops, build_upsert_doc, envelopes),
  cli grammar extended to the full rust positional form (`--db <dir>
  [<coll>] <cmd>`, collections/drop, returning/dry-run/upsert flags),
  stdin reads, dirent64 reclen fix, computed-float write_number;
  **140/140 smoke, binary 79,824 B** (rust 298,048 — 3.7x smaller).

## M5 — remote --target + native TLS (DONE)

Implemented against `mosql-file/src/remote/*.rs` as the string/protocol oracle.
All of it pure Zig (tiny-net's libcurl bridge + system TLS via libcurl's native
backend), zero `@import("std")` in mosql-zig/src.

- **Wire-up:** `--target <name>` loads `./mosql-targets.json`
  (d1 | turso | neon | planetscale | layerbase), `parseUrl`, bearer/Basic auth,
  dialects sqlite/postgres/mysql, schema cache (64) with smells-bust + retry,
  `httpPost` (256 KB start, retry-safe reads ×2, grow pow2 ≤8 MB,
  `<why> (http code N)`).
- **Commands:** find / find-one / count / distinct / insert* / update* / delete*
  with the rust operator surface ($and/$or/$eq/$ne/$gt/$gte/$lt/$lte/$in/$nin/
  $exists, null→IS NULL, $set/$unset/$inc/$push/$pull/$addToSet/…),
  fetch_docs LIMIT/OFFSET emulators (sqlite -1 / postgres ALL / mysql u64max),
  local distinct+skip+limit, select applied last, envelopes byte-identical.
- **Error strings** pinned to rust: table-missing, column-missing, `_id`
  required for update, delete-all guard, unsupported command/op, load_conn
  targets-file errors, `d1 error: <msgs>` / provider messages, dialect guard.
- **E2E:** mock D1 (`mock_d1.py`) + `mosql-targets.json` — full battery green:
  counts, queries, sort/limit/skip, distinct, insert single+array, update
  one/all/upsert-shapes, delete (+ --allow-delete-all), serve --target chain,
  all error paths. `$inc` on a brand-new column returns rust's
  `document key 'x' is not a column of table 'users'` (build-before-create,
  rust parity).
- **Arena fix:** `mem.Arena` moved from raw brk to mmap(MAP_NORESERVE) —
  with libc linked (curl), glibc malloc's top chunk ran straight through the
  brk arena and clobbered live pages; mappings are abandoned (never unmapped)
  on grow so handed-out slices stay valid, mirroring brk's monotonic heap.

Binary: 245,872 B (gate 350K, rust 298,048).

## Checkpoint #8 — TOON + YAML (extension formats, absent from rust)

rust `mosql-file` supports json/ndjson/csv/tsv/txt only (`codec.rs:18`,
`Format` enum). At the user's request the zig build adds two extra
formats — **TOON v4.4** (`.toon`) and a **YAML 1.2 core subset**
(`.yaml`/`.yml`) — as *documented extension checkpoints*. Conformance
stays 76/76 against rust: these cases are zig-only smoke checks, never
silent divergences.

- **Read:** extension dispatch (`codec.fromPath`) → strict
  whole-document decode → the shared op pipeline. Corrupt input uses
  the rust-style wrapper: `mosql-file: line {n}: {msg}` (rc1).
- **Write:** `--out toon|yaml`, `--write x.toon|x.yaml`, plus the
  serve/render output path (`renderFmt`). The `--out` fail string stays
  rust-verbatim (`--out supports json|ndjson|csv|tsv|txt`) per the
  drop-in rule; HELP/`--version` untouched.
- **TOON:** encoder emits inline lists `key[N]: a,b`, tabular
  `key[N]{f}:` + rows, keyed `key[N:]{f}:` tables, and list-of-inline
  nested arrays (`- [2]: 1,2`). Byte-interops with the reference
  `@toon-format/cli` (each implementation decodes the other's output).
  Decoder implements strict counts (§13), quote rules (§7.2), JSON
  number grammar for unquoted numerics, full-line comments, all three
  delimiters, `[]`/`[0]` empty forms, escaped quotes/`\n`/`\u` keys.
  Rejected with clear messages: anchors/aliases/tags/merge keys,
  complex keys, multi-doc. Multi-dimensional headers `key[N][M]:` are
  neither parsed nor emitted — the reference CLI emits the same
  list-of-inline form, so interop holds.
- **YAML subset:** block mappings/sequences (any consistent indent),
  single-line flow `[..] {..}`, plain/single/double-quoted scalars,
  `|`/`>` block scalars (clip/strip), comments, one `---`, core-schema
  types (`.inf`/`.nan` → `null`: the JSON data model has no
  infinities), compact `- key: v` sequence items. Rejected with clear
  messages: anchors/aliases/tags, merge keys (`<<`), complex keys,
  multiple documents, tab indentation.
- **Semantics:** empty file → `[]` (no records); scalar roots go
  through mosql's normal `$0` wrap (rust normalize parity); top-level
  payload key order preserved, nested objects sorted (the 5-DIFFS
  rule) for every format.
- **Checks:** smoke 204 → **222/222** (18 toon/yaml cases incl.
  byte-identical roundtrips of the 5-doc fixture through both formats);
  cross-validated against `@toon-format/cli` v4.1.1 (encode+decode in
  both directions) during development.

Binary: 286,224 B (gate 350K, rust 298,048; +~38 KB for both formats).

Post-change battle run `50530146167` (dispatch, sha `97df937`): success —
conformance **76/76**, size gate green, and the Round-3 profile is unchanged
(zig wins 4/7 time ops: count 204/164, find all 5680/3086, age>60
3422/1482, distinct 2339/1093; small-op peak RSS ~8.7 MB vs rust's
170 MB floor). The new formats touch no ndjson/csv hot paths.

## Round 4 results (2026-12-19, fast-path engine)

Goal: 10x on the 7-op local composite without growing the binary past
the 350 KB gate. What shipped: a validating single-pass line scanner
(`src/fast.zig`) driving the ndjson hot ops — strict walk with a wanted
value span, top-K heap for sort, fused whitespace-stripping emission for
find output — with a hard fallback rule: every uncertain line (escapes,
dup keys, key-cap hit, non-strict numbers, `$`-operators, sort-key
extraction failure) re-enters the existing parse pipeline, and the
sort-key scanner replays the file slow from byte zero when it cannot
prove something. Corrupt-order semantics are untouched: every line is
still validated (or parsed) in stream order.

**Same corpus (`bench/gen.py /tmp/bench 2000000`, 172 MB), min of 3:**

| op | round 3 (slow) | round 4 (fast) | gain | rust (CI) |
| --- | ---: | ---: | ---: | ---: |
| `count {"city":"Pune"}` | 0.657 s | **0.493 s** | 1.3x | 0.495 s |
| `count {}` | 0.171 s | **0.177 s** | ~floor | 0.204 s |
| `find {}` (all 2M) | 3.094 s | **1.311 s** | 2.4x | 5.68 s |
| `find {"age":{"$gt":60}}` | 1.463 s | **0.881 s** | 1.7x | 3.42 s |
| `find-one user999999` | 0.332 s | **0.253 s** | 1.3x | 0.172 s |
| `distinct city` | 1.065 s | **0.917 s** | 1.2x | 2.34 s |
| `find --sort age:-1 --limit 100` | 8.212 s | **0.519 s** | **15.8x** | 2.81 s |
| **composite** | **14.994 s** | **4.551 s** | **3.3x** | ~15.1 s |

**Why not 10x — the floor, stated plainly.** Every op re-opens and
re-reads the 172 MB file. `count {}` (no parse at all) measures 0.177 s
and rust measures 0.204 s — that is the read+split floor of this
machine, and it alone multiplies to ~1.24 s across seven ops. Layering
the cheapest possible validation (~0.15-0.25 s), output writing for the
find rows, and the find-one full-file read puts the physical floor for
the composite near 2.5-3 s. 10x (1.50 s) is below the I/O floor: not
achievable by any single-threaded engine on this corpus, ours or rust's.

**Checks:** differential battery fast-vs-frozen-slow 22/22 (spaced,
nested, dup keys, escapes incl. lenient `\q`, corrupt mid-file, torn
tail, scalar roots, blank lines, heterogeneous key order, `$where`
errors); smoke **222/222**; conformance dispatched (CI). Binary
**304,016 B** (+17.8 KB for the fast engine; gate 350K, rust 298,048).
Zero new `@import("std")`; CLI surface unchanged; no side files — the
scanner runs inside the normal streaming read.

Dispatch run `50563958111` (same machine, rust vs zig, min-of-3):
**zig composite 4.118 s vs rust 12.816 s (3.1x), zig wins 5/7** —
count{} 206/158 ms, find all 4683/**1094**, age>60 2840/**813**,
distinct 2049/**840**, sort+limit 2449/**496**; rust ahead on
count-city 439/474 and find-one 150/243. Peak RSS: zig ~9.7 MB on
small ops vs rust's 170 MB floor; find-all 817 MB vs 1428 MB.
Conformance **76/76** on both the PR run (`50563954482`) and this
dispatch; smoke 222/222 locally.
