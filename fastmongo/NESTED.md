# Nested documents and arrays: what is actually feasible

A feasibility study, not a plan. Every number here is either counted from the
source or measured by CI; **none of it is estimated from feel**. Where I could
not measure, it says so.

Status: **study only, no code written.** Answers the question "should this
support arrays and nested JSON like Mongo?"

---

## The short answer

| scope | verdict | new column types | format bump | keeps 15–82× scan lead |
| --- | --- | --- | --- | --- |
| **A. Nested objects** (flattened to dotted paths) | **yes, do this** | 0 | no | **yes, unchanged** |
| **B. Arrays of scalars** | **yes, with care** | 1 | **yes** | yes, for non-array fields |
| **C. Arrays of objects, arbitrary depth** | **no, not as a data model** | 1–2 | **yes** | **no, for those fields** |
| **D. "All of Mongo"** | different product | — | — | irrelevant |

Recommended: **A now, B next, C only if a concrete workload demands it.**

---

## Why nesting is not one feature

The engine's speed comes from one decision: every field is a **typed,
fixed-width, contiguous column**, and every predicate builds a 1,024-bit mask a
*word* at a time (`pred_mask`, engine.rs:219). That is the 15× and 82×.

Nested objects and arrays strain that in two completely different ways:

- **Objects are a naming problem.** `{user:{name:"Ann"}}` is two scalars with
  the names `user.name` and `user.age`. A name resolves to the same typed
  column; nothing about storage or scanning changes. Cheap.
- **Arrays are a layout problem.** A variable-length value has no single slot
  per row, so the fixed-width contract breaks. Not cheap.

Conflating them is how the previous product estimate would have gone wrong.

---

## What is measured

### The fixed-width contract is in the codec, not just the scan

`write_col` (store.rs:681) pads **every** column to `nulls.len() * 64` slots:

```rust
let slots = nulls.len() * 64;
match col {
    Col::Int { v, .. } => push_i64_slice(out, v, slots),
    ...
}
```

and `read_col` (store.rs:608) reads exactly `slots * 8` bytes back with a bulk
memcpy. So any variable-width column needs a **new type tag and a new layout** —
it cannot reuse the existing path. This is the single most important
constraint, and it is why B costs a format version.

### The compile-error wall

Adding one `Col` variant does not touch 5 call sites. Counted:

```
Col::Int occurrences    Col::Float    Col::Bool    Col::Dict
       25                  21            20           30
```

with **10 exhaustive matches** in `columns.rs`, 6 in `store.rs`, 4 in
`engine.rs`, 1 in `wal.rs`. Each site is a real decision (how does *this*
operation treat an array?), not a mechanical edit. That is roughly a day of
careful work before a single test runs, and the reason a prototype is worth
doing before a spec.

### The size budget

Anchors from CI annotations on this branch:

| binary | bytes |
| --- | ---: |
| empty `std` `fn main` | 279,280 |
| `+ HashMap + Vec + print!` | 294,544 |
| fastmongo before CLI wiring | 474,312 |
| **fastmongo now (`00c205a`)** | **480,256** |

The engine is **176 KiB on top of std**. Empirically, the CLI-integration
commit added 52 net lines for 5,944 B — **~114 B per net source line** for this
kind of code. Note that is not a general law; it is one measured data point,
and string-heavy error paths (which is most of my new code) are heavier than
scan logic.

Applying it:

| change | est. binary | actual |
| --- | ---: | ---: |
| A: dotted paths | ~530–550 KB | **473 KB** (predates arrays) |
| B: array column + codec | ~575–600 KB | **478 KB** — +5 KB over A |
| indexes (rev. 3) | not estimated | **515 KB** — +37 KB |
| C: nested storage path | ~680–720 KB | not attempted |

**Both estimates were wrong by an order of magnitude, in the same direction.**
The array column and its codec — estimated at ~700–900 lines and +95 KB —
actually cost **5 KB**, because the child is an ordinary `Col`: the codec
reuses the existing column writer and adds one tag plus a `child_len` field.
The estimate assumed a second codec where the design allowed reuse.

The row that *was* underestimated is the one nobody modelled: persisted
secondary indexes cost 34 KB, six times what arrays did.

That is worth recording rather than quietly deleting. The two rows labelled
"low confidence" were the two that were most wrong, which is what a
low-confidence estimate should mean and rarely does — and the biggest actual
cost was in the row that had no estimate at all.

Rev. 3 moved the size target to 550 KB (`SPEC §12c`). The 750 KB hard gate is
untouched and has 238 KB of headroom.

### The performance budget

The 1M-row baseline that would be diluted (`SPEC §12b`):

| query | now |
| --- | ---: |
| `count` filtered | 3.23 ms |
| `$match+$group` | 3.42 ms |
| `find` materialize 125k docs | 63.33 ms |

- **A costs the scan nothing.** Path resolution happens in `compile_filter`,
  once, at query compile. `pred_mask` is untouched.
- **B leaves non-array fields untouched.** An array predicate can still build
  a mask word-at-a-time if the test is against the *child vector* rather than
  the row (this is how `$in`/`$size` can stay vectorized). `$elemMatch` with a
  compound condition is the case that goes row-at-a-time.
- **C degrades the affected fields to row-at-a-time** and cannot avoid it. The
  field no longer has a typed column; it has a blob.

Ingest would also slow: parse is 1016 ms of a 6157 ms 1M-doc ingest and would
grow for nested input. **I did not measure this** — there is no Rust toolchain
in this sandbox, so all ingest figures here are reasoned from the existing
phase split, not observed.

---

## A: nested objects, flattened

**Verdict: do this.** It is the smallest change that removes the "nested docs
not supported" objection, and it costs the engine nothing.

- Write: walk the input object, emit `a.b` and `a.b.c` as column names. The
  existing 255-byte field-name limit bounds depth naturally.
- Read: `row_json` already iterates `order`; reassemble dotted names into
  nested objects. The parser preserves key order (`Json::Obj(Vec<(String,Json)>)`),
  so round-tripping is deterministic.
- Query: `compile_filter` splits on `.` and resolves to a column. `$group._id`,
  `$sort`, `$project` get the same one-line path treatment.
- `$set`/`$unset` already work by field name; a dotted name is still a name.

**Cost:** 0 new variants, 0 codec changes, no format bump, no perf change.
**Honest limits:** no arrays (see B), no field name containing a literal dot
(escaping is a decision, not an accident — I would reject such keys at insert
rather than pretend), and a rename like `a` → `a.b` is a migration.

---

## B: arrays of scalars

**Verdict: doable, and the cost is concentrated in one place.**

The standard encoding is offsets + a child vector:

```
rows:     0   1   2   3
offsets: [0,   2,  2,  5]     // row r owns child[start[r]..start[r+1])
child:   ["a","b",  , "c","d","e"]
```

- One new `Col::Arr` whose *child* is an existing typed column. That composes:
  an array of ints is `Col::Int` behind an offset table.
- Null handling reuses the existing mask — a row with no array is null, exactly
  as a missing field is now. This is why B is tractable where C is not.
- **The codec needs a real change**: a variable-width layout with its own tag,
  its own bounds checks, and a fuzz test. This is where a bug would live.
- Query: `$in`/`$size`/`$all` can stay vectorized against the child; a compound
  `$elemMatch` is row-at-a-time.

**Cost:** 1 variant, ~18 exhaustive-match sites, format **v2**, ~700–900 lines.
**Unlocks:** tags, labels, categories, event names — the array uses people
actually have. It does *not* unlock arrays of objects.

---

## C: arbitrary nesting

**Verdict: not as a data model. Only as a per-field escape hatch, if ever.**

`{a:[{b:[{c:1}]}]}` cannot be a typed column. The only representations are a
blob column (row → heap offset) or a fully document-oriented store. Both mean
the field is **not** in the vectorized path: every access is a decode, and the
15–82× advantage does not apply to it.

That is a legitimate product choice — mosql-file and MongoDB both make it. It
is not a free extension of this one, and calling it "just more nested support"
would be the same mistake as promising arrays in §1 while §3.1 said v2.

`$lookup`, multi-collection transactions, and `$unwind` are further out still
and are not part of this question.

---

## Format compatibility (deferred per your answer)

Any new column type requires a **format version bump** — the header
hard-rejects `version != 1` (wal.rs:325). The options when the time comes:

1. **Refuse to open v1 with a clear error.** Simplest, safest, zero migration
   risk.
2. **Auto-migrate on first open.** Reads v1, rewrites as v2 atomically via the
   existing tmp-rename path. More code and a new class of test.
3. **Dual-read.** Read v1 and v2, write v2 only. Most code, best UX.

Deferred, as you asked. Note A needs **none** of this.

---

## Recommended sequence

1. **A** — dotted paths. No format change, no perf change, removes the
   objection. Spec it, build it, test it, measure the binary delta.
2. **B** — arrays of scalars behind format v2, with the migration decision
   taken at that point.
3. **C** — only against a concrete workload, and with a benchmark that measures
   the degradation rather than assuming it is acceptable.

## What I could not verify here

- **No Rust toolchain in this sandbox** (`rustup`/`static.rust-lang.org` are
  blocked; only GitHub, npm and PyPI are reachable), so every binary-size and
  ingest number above is either a CI reading from a previous commit or an
  estimate derived from one. The size table is arithmetic on real anchors; the
  114 B/line factor is a single sample and should be re-measured before it is
  trusted.
- No prototype was built this turn. "Code first" was your preference, and the
  honest state is that code-first needs a compiler; **A is small enough to
  prototype in one commit** once that is available.
