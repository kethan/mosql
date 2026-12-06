// Differential conformance against the MongoDB query language.
//
// WHY THIS SHAPE
// --------------
// `mongodb-memory-server` is the obvious way to get a real MongoDB, but it
// downloads a mongod binary from fastdl.mongodb.org at first use. That host is
// not reachable here, and there is no Docker socket, so a live server cannot be
// started in this environment. `MONGODB_URI` is honoured when one is available.
//
// A live server would be wasted anyway on the *adapter*: src/adapter/mongodb
// forwards every call to the official driver, so running a query through it
// returns exactly what mongod computed. It would be the server grading itself.
//
// The translation is what needs a reference, and that lives on the SQL side.
// So server semantics are pinned here instead: `mingo` implements the MongoDB
// query and aggregation language on plain JS objects. It is not mongod, but it
// is an independent implementation, and every case below is also asserted
// against documented MongoDB behaviour -- if the two ever disagreed, the case
// would be marked unsupported rather than quietly trusting the oracle.
//
// Each case carries its own documents, so the SQL fixture and the oracle see
// identical input.

import { Query, aggregate } from 'mingo';

// Documents deliberately include: an explicit null, a missing field, duplicate
// values, gaps, and mixed case. These are exactly where Mongo and SQL diverge.
export const DOCS = [
  { id: 1, name: 'Alice', n: 10, grp: 'a', tags: ['x', 'y'] },
  { id: 2, name: 'bob', n: 5, grp: 'a', tags: ['y'] },
  { id: 3, name: 'Carol', n: null, grp: 'b', tags: [] },
  { id: 4, name: 'dave', n: 20, grp: 'b', tags: ['x', 'z'] },
  { id: 5, name: 'Eve', n: 5, grp: 'c' },
];

// Cases whose meaning depends on "the field is absent" cannot be expressed in
// SQL at all: a column always exists, and NULL is the only stand-in. Those are
// listed in `UNSUPPORTED` with the reason, and are reported rather than skipped
// silently.
export const UNSUPPORTED = [
  ['$exists:false', 'SQL has no absent column; NULL conflates absent with null'],
  // MongoDB treats `n: null` as PRESENT (so $exists:true matches it) and a
  // missing field as ABSENT. A relational column collapses both into NULL,
  // which $exists:true excludes. The fixture has n:null in row 3, so the two
  // disagree by exactly that row -- a representational limit, not a bug.
  ['$exists:true with an explicit null', 'NULL conflates present-null with absent'],
];

// --- filters -----------------------------------------------------------
// Each runs through the oracle as `Query`, then through mosql + a real engine.
export const MONGO_FILTERS = [
  { label: '$eq', q: { n: { $eq: 10 } } },
  { label: '$ne', q: { n: { $ne: 10 } } },
  { label: '$ne null', q: { n: { $ne: null } } },
  { label: '$eq null', q: { n: { $eq: null } } },
  { label: 'raw null', q: { n: null } },
  { label: '$gt', q: { n: { $gt: 5 } } },
  { label: '$gte', q: { n: { $gte: 5 } } },
  { label: '$lt', q: { n: { $lt: 5 } } },
  { label: '$lte', q: { n: { $lte: 5 } } },
  { label: '$in', q: { n: { $in: [5, 20] } } },
  { label: '$in with null', q: { n: { $in: [10, null] } } },
  { label: '$nin', q: { n: { $nin: [10] } } },
  { label: '$nin with null', q: { n: { $nin: [10, null] } } },
  { label: '$exists true', q: { n: { $exists: true } } },
  { label: 'implicit AND', q: { n: { $gt: 5, $lt: 20 } } },
  { label: '$and', q: { $and: [{ n: { $gt: 5 } }, { grp: 'a' }] } },
  { label: '$or', q: { $or: [{ n: 5 }, { grp: 'c' }] } },
  { label: '$not', q: { n: { $not: { $gt: 5 } } } },
  // Nested forms where $not wraps a null-admitting operator. $nin already
  // matches null values, so negating it must NOT re-admit them, while $in/$gt
  // exclude null and so $not has to include it.
  { label: '$not $in', q: { n: { $not: { $in: [5] } } } },
  { label: '$not $nin', q: { n: { $not: { $nin: [5] } } } },
];

// --- aggregation stages ------------------------------------------------
export const MONGO_STAGES = [
  { label: '$match', pipeline: [{ $match: { n: { $gte: 5 } } }] },
  { label: '$sort', pipeline: [{ $sort: { n: -1, id: 1 } }] },
  { label: '$limit', pipeline: [{ $sort: { id: 1 } }, { $limit: 2 }] },
  { label: '$skip', pipeline: [{ $sort: { id: 1 } }, { $skip: 3 }] },
  { label: '$project include', pipeline: [{ $match: { id: 1 } }, { $project: { _id: 0, id: 1, name: 1 } }] },
  { label: '$addFields', pipeline: [{ $match: { id: 1 } }, { $addFields: { double: { $multiply: ['$n', 2] } } }] },
  { label: '$count', pipeline: [{ $count: 'total' }] },
  {
    label: '$group sum',
    pipeline: [{ $group: { _id: '$grp', total: { $sum: '$n' } } }],
  },
  {
    label: '$group avg/min/max',
    pipeline: [{ $group: { _id: '$grp', avg: { $avg: '$n' }, lo: { $min: '$n' }, hi: { $max: '$n' } } }],
  },
  { label: '$sortByCount', pipeline: [{ $sortByCount: '$grp' }] },
];

// The oracle's answer for a filter, as a sorted id list.
export const oracleFilter = (q, docs = DOCS) =>
  [...new Query(q).find(docs)].map((d) => d.id).sort((a, b) => a - b);

// The oracle's answer for a pipeline.
export const oraclePipeline = (pipeline, docs = DOCS) => aggregate(docs, pipeline);
