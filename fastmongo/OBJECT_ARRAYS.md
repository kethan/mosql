# Object arrays: storage and compatibility decision

**Status: accepted and implemented.** This document records the storage and
compatibility contract that underpins object `$elemMatch`, `$unwind`, and
scoped equality `$lookup`. It is intentionally a useful Mongo-style subset,
not a promise of full MongoDB compatibility.

## Supported shape for the first implementation

- A field's array shape is established by its first non-empty value: scalar
  array or object array. Existing type-conflict semantics apply if a later row
  supplies the other shape (that cell becomes null/absent; it is not coerced).
  Empty arrays are neutral until a non-empty value establishes the shape.
- Object array elements may contain scalar fields and nested objects; nested
  objects are flattened to paths relative to the element, as for top-level
  documents.
- Arrays inside object elements and arrays nested inside arrays remain
  rejected. Mixed object/scalar elements are rejected.
- Empty array `[]` remains distinct from the parent column's null mask.
  Missing and explicit `null` parent fields already collapse under the current
  storage semantics and remain so. Object order is preserved. Within object
  elements, missing and explicit `null` fields also follow current null
  semantics (not distinguished on round-trip); adding presence bitmaps would
  be a separate compatibility and semantics change.
- If a field contains only empty arrays, retain the existing scalar-array
  representation.
- Field type stability remains collection-wide, including each flattened
  object-element path. A type conflict follows the existing documented
  behavior and is represented as null/absent, not coerced.

Object-array columns support `$exists`, `$size`, and field-based `$elemMatch`.
The latter evaluates every condition against the same object element, including
dotted paths through nested objects. Whole-object equality remains unsupported.

## In-memory representation

Keep the current parent collection row space and scalar `Col::Arr` unchanged.
Add an object-array column variant with:

- one parent-row null bitmap;
- CSR-style `start` offsets of length `parent_rows + 1` into an element row
  space; offsets preserve order and empty arrays (`start[r] == start[r+1]`);
- child columns keyed by flattened field path, each aligned to the total number
  of object elements, with the usual typed values and null mask.

This is a list-of-structs representation, not a JSON blob per parent row and
not independent parent-level dotted columns. Keeping fields grouped by element
is required so `$elemMatch` can require multiple predicates to match the same
object. Decoding/reconstruction walks the offsets and child columns back into
ordered JSON objects.

## Snapshot and WAL compatibility

- Bump the **snapshot format** from 2 to 3 for the object-array column record.
  The existing outer codec/WAL version and scalar-array record do not change.
- Snapshot format 3 adds a distinct object-array column tag. Its record carries
  the parent null mask, the `parent_rows + 1` offsets, the child element count,
  and the named child columns. Decoder validation must check monotonic offsets,
  first offset zero, final offset equal to child count, each child column's row
  count equal to child count, and all lengths before allocating or slicing.
- New builds read formats 1 and 2 unchanged and read/write format 3. Compaction
  of a format-1/2 file writes format 3. Older builds reject format 3 at header
  validation, before WAL replay; they must never silently interpret the new
  column or discard its WAL frame.
- The JSON WAL payload already represents nested objects and arrays, so no WAL
  tag is needed. **Before the first transaction containing an object-array
  write is appended, upgrade/compact the database to snapshot format 3.** This
  moves the compatibility marker ahead of the feature-bearing WAL frame. If
  upgrade fails, append nothing. A crash after upgrade but before the user
  transaction is safe: the database is format 3 and the old binary refuses it.
- This is an explicit one-way compatibility boundary: old files remain
  readable by new code; a file that has used object arrays is not readable by
  old binaries. There is no automatic downgrade or data-loss conversion.

## Storage and query acceptance tests

1. Round-trip scalar array and object array in the same collection and in the
   same document; preserve missing, null, empty, order, and typed values.
2. Cover empty arrays before and after the first non-empty object array, and
   reject mixed array shapes and nested arrays without mutating the collection.
3. Insert, update, delete, vacuum, compaction, reopen, and WAL replay for object
   arrays; compare decoded JSON to the input reference.
4. Reject malformed format-3 offsets, lengths, and child-row counts as
   `Corrupt` without panic or partial open.
5. Verify formats 1/2 still open and upgrade on compaction; verify an object
   array cannot be committed until the v3 marker is durable; verify a simulated
   old reader rejects v3 before replaying the WAL.
6. Test `$elemMatch` element identity against two objects whose different
   elements separately satisfy the two predicates; that query must not match.

The storage invariants and element-identity test gate pipeline work. The
implemented pipeline subset adds `$unwind` followed by same-database equality
`$lookup` through a document-materializing executor; broader aggregation stages
remain outside this design.
