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
- Parity is a metric: every divergence is either a bug in B or a documented
  checkpoint (list below) — never silently different.

## Milestones

- **M0** — pure no-std scaffold: `_start`, syscalls, arena, build, size gate ✅
- **M1** — NDJSON + JSON + query subset: `find` / `find-one` / `count` /
  `distinct`, `--sort/--skip/--limit/--select/--distinct`, exit codes ✅
  (72/72 smoke assertions, `./smoke.sh`)
- **M2** — CSV/TSV/TXT formats, `--db`, insert/update/delete (durable writes)
- **M3** — aggregate pipeline + schema; conformance suite vs Rust outputs (CI oracle)
- **M4** — serve + REST (HTTP/1.1 in pure zig)
- **M5** — remote `--target` + **native HTTPS** (tiny-net's per-OS TLS)
- **Battle** — harness runs all three, annotates size/memory/rows-per-sec

## Parity checkpoints

| # | Question | Status |
|---|---|---|
| 1 | `$gt`/`$lt` cross-type: bracket by type or sort rank? | **resolved** — `engine.rs` brackets by type (num/num, str/str, bool/bool), missing/null → false. Ported exactly. |
| 2 | `distinct` output shape | **resolved** — Rust emits a JSON array (one line), same as `find`. Ported. |
| 3 | `find` output formatting | **resolved** — compact JSON, `\n` terminated, `--pretty` opt-in; float spelling kept via raw spans; `write_number` integer-izes `3.0`→`3`. Ported. |
| 4 | Corrupt-line policy mid-file | **Rust CI oracle** — zig implements: torn final record dropped with warning `mosql-zig: dropping torn final record at line N`, mid-file corrupt → exit 1 `mosql-zig: invalid JSON record (not the final line)`; smoke asserts both, byte-compat to be confirmed against Rust in CI. |
| 5 | String collation | **resolved** — byte-wise (`std::cmp::Ord` on str). Ported. |
| 6 | `count --distinct` memory strategy | **resolved** — Rust dedupes via `BTreeSet` of serialized docs (streaming set, O(unique)); zig mirrors with the same serialize-into-key set. |
| 7 | Arena lifetime for collected docs | **resolved** — matched docs are deep-copied out of the per-line scratch arena with exact sizing (rust moves the doc and drops the line buffer; an arena can't free, so the copy is the equivalent move). |

## Round 1 results (2026-12-18)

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

| op | mosql-zig | rust (CI runner) | tinymongo |
| --- | --- | --- | --- |
| `count {}` | 1.38 s · **10 MB** | **0.18 s** (that bench times only) | no `count` command |
| `count {"city":"Pune"}` | 1.50 s · **10 MB** | **0.34 s** | no `count` command |
| `find {}` (all 2M docs) | 3.80 s · 1,126 MB | not benched | **cannot open the file** (`OutOfMemory`) |
| `find {"age":{"$gt":60}}` | 2.28 s · 351 MB | not benched | same open failure |
| `find-one {"name":"user999999"}` | 0.73 s · **10 MB** | not benched (csv find-one 2 ms) | same |
| `distinct city` | 1.82 s · 235 MB | not benched | no `distinct` |
| `find --sort {"age":-1} --limit 100` | 7.88 s · 784 MB | not benched | no sort |

Rust source: `::notice title=bench::` annotations from the dispatch run of
`rust.yml` (run 50254880379, Linux job green). mosql-zig source:
`bench/battle.py` (re-runnable: corpus via `bench/gen.py`, then
`python3 bench/battle.py` from `mosql-zig/`).

Headlines:

- **count is the streaming showcase**: 10 MB flat on a 172 MB file. Rust is
  ~5–7x faster at it — the gap is parser throughput, not the pipeline
  (checkpoint: documented, attack in the M3 perf pass).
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

- 2026-12-18: battle declared; M0+M1 implemented; 72/72 smoke; round-1
  numbers above; three OOM classes found and fixed; commit ac90688.
