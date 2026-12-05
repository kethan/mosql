// Shared expectations for the conformance matrix, expressed as the set of row
// ids an operation must return. Keeping the oracle here (rather than reading it
// from the generated SQL) means a wrong WHERE clause cannot pass by agreeing
// with itself.
export const ids = (...v) => v.map((x) => ({ id: x }));

// What each filter must match on the fixture in fixture.js.
export const FILTER_CASES = [
  ['$eq', { grp: { $eq: 'a' } }, ids(1, 2)],
  ['$ne', { grp: { $ne: 'a' } }, ids(3, 4, 5)],
  ['$gt', { n: { $gt: 10 } }, ids(4)],
  ['$gte', { n: { $gte: 10 } }, ids(1, 4)],
  ['$lt', { n: { $lt: 10 } }, ids(2, 5)],
  ['$lte', { n: { $lte: 10 } }, ids(1, 2, 5)],
  ['$in', { grp: { $in: ['a', 'c'] } }, ids(1, 2, 5)],
  ['$nin', { grp: { $nin: ['a', 'c'] } }, ids(3, 4)],
  ['$like', { name: { $like: 'A%' } }, ids(1)],
  ['$nlike', { name: { $nlike: 'A%' } }, ids(2, 3, 4, 5)],
  ['$ilike', { name: { $ilike: 'a%' } }, ids(1)],
  ['$nilike', { name: { $nilike: 'a%' } }, ids(2, 3, 4, 5)],
  ['$between', { n: { $between: [5, 10] } }, ids(1, 2, 5)],
  ['$mod', { id: { $mod: [2, 0] } }, ids(2, 4)],
  // $exists is "the field is present", which is true for a null value too --
  // row 3 has n = NULL but the column exists. This previously expected 1,2,4,5
  // because the operator was mapped to IS NOT NULL.
  ['$exists', { n: { $exists: true } }, ids(1, 2, 3, 4, 5)],
  ['$and', { $and: [{ grp: 'a' }, { n: { $gt: 5 } }] }, ids(1)],
  ['$or', { $or: [{ grp: 'c' }, { n: 20 }] }, ids(4, 5)],
  ['$nor', { $nor: [{ grp: 'a' }, { grp: 'b' }] }, ids(5)],
  ['$not', { $not: { grp: 'a' } }, ids(3, 4, 5)],
  // nested JSON path equality
  ['dotpath', { 'p.city': 'Paris' }, ids(1, 3)],
  // comparison on a JSON path is typed (numeric), not textual
  ['dotpath numeric', { 'p.nested.depth.v': { $gt: 5 } }, ids(4)],
];

// $regex semantics differ per dialect and are covered separately, since SQLite
// has no regex engine and degrades to LIKE.
export const REGEX_CASES = [
  ['$regex case-sensitive', { name: { $regex: '^A' } }, ids(1)],
  ['$regex with i', { name: { $regex: '^a', $options: 'i' } }, ids(1)],
];

// Aggregation stages that must work on every engine.
export const STAGE_CASES = [];

// Update operators: [op, update, then read the column and expect]
export const UPDATE_CASES = [];
