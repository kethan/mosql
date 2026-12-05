// Expression operators, executed on real databases.
//
// Each case is evaluated through a `$addFields`-style projection on a single
// row so the operator's value is directly comparable. `expect` is the value the
// expression must produce for that row.
//
// Skip reasons are declared per case via `skipOn`, because several operators
// are intentionally dialect-specific (e.g. SQLite has no STDDEV, DuckDB has no
// $toString that matches Postgres formatting).
export const EXPR_CASES = [
  // --- arithmetic -------------------------------------------------------
  { label: '$add', expr: { $add: ['$n', 5] }, row: 1, expect: 15 },
  { label: '$subtract', expr: { $subtract: ['$n', 5] }, row: 1, expect: 5 },
  { label: '$multiply', expr: { $multiply: ['$n', 2] }, row: 1, expect: 20 },
  { label: '$divide', expr: { $divide: ['$n', 4] }, row: 1, expect: 2.5 },
  { label: '$mod', expr: { $mod: ['$n', 3] }, row: 1, expect: 1 },
  { label: '$abs', expr: { $abs: { $subtract: [0, '$n'] } }, row: 1, expect: 10 },
  { label: '$ceil', expr: { $ceil: 2.3 }, row: 1, expect: 3 },
  { label: '$floor', expr: { $floor: 2.7 }, row: 1, expect: 2 },
  { label: '$round', expr: { $round: [2.567, 1] }, row: 1, expect: 2.6 },
  { label: '$pow', expr: { $pow: ['$n', 2] }, row: 1, expect: 100 },
  { label: '$sqrt', expr: { $sqrt: '$n' }, row: 4, expect: 4.472136 },

  // --- strings ----------------------------------------------------------
  { label: '$concat', expr: { $concat: ['$name', '!'] }, row: 1, expect: 'Alice!' },
  { label: '$upper', expr: { $upper: '$name' }, row: 1, expect: 'ALICE' },
  { label: '$lower', expr: { $lower: '$name' }, row: 1, expect: 'alice' },
  { label: '$strLen', expr: { $strLen: '$name' }, row: 1, expect: 5 },
  { label: '$substr', expr: { $substr: ['$name', 1, 3] }, row: 1, expect: 'lic' },
  { label: '$trim', expr: { $trim: '  x  ' }, row: 1, expect: 'x' },
  { label: '$ltrim', expr: { $ltrim: '  x' }, row: 1, expect: 'x' },
  { label: '$rtrim', expr: { $rtrim: 'x  ' }, row: 1, expect: 'x' },
  { label: '$replace', expr: { $replace: ['$name', 'A', 'Z'] }, row: 1, expect: 'Zlice' },

  // --- comparison / logic ----------------------------------------------
  { label: '$eq expr', expr: { $eq: ['$n', 10] }, row: 1, expect: true },
  { label: '$ne expr', expr: { $ne: ['$n', 10] }, row: 1, expect: false },
  { label: '$gt expr', expr: { $gt: ['$n', 5] }, row: 1, expect: true },
  { label: '$gte expr', expr: { $gte: ['$n', 10] }, row: 1, expect: true },
  { label: '$lt expr', expr: { $lt: ['$n', 10] }, row: 1, expect: false },
  { label: '$lte expr', expr: { $lte: ['$n', 10] }, row: 1, expect: true },
  { label: '$and expr', expr: { $and: [{ $gt: ['$n', 5] }, { $lt: ['$n', 20] }] }, row: 1, expect: true },
  { label: '$or expr', expr: { $or: [{ $gt: ['$n', 100] }, { $lt: ['$n', 20] }] }, row: 1, expect: true },
  { label: '$not expr', expr: { $not: { $gt: ['$n', 100] } }, row: 1, expect: true },
  { label: '$cond', expr: { $cond: [{ $gt: ['$n', 5] }, 'big', 'small'] }, row: 1, expect: 'big' },
  { label: '$ifNull', expr: { $ifNull: ['$n', 0] }, row: 1, expect: 10 },
  { label: '$switch', expr: { $switch: { branches: [{ case: { $gt: ['$n', 5] }, then: 'big' }], default: 'small' } }, row: 1, expect: 'big' },
  { label: '$literal', expr: { $literal: 42 }, row: 1, expect: 42 },

  // --- date parts -------------------------------------------------------
  { label: '$year', expr: { $year: { $toDate: '2021-06-15T10:30:45Z' } }, row: 1, expect: 2021 },
  { label: '$month', expr: { $month: { $toDate: '2021-06-15T10:30:45Z' } }, row: 1, expect: 6 },
  { label: '$dayOfMonth', expr: { $dayOfMonth: { $toDate: '2021-06-15T10:30:45Z' } }, row: 1, expect: 15 },
  { label: '$hour', expr: { $hour: { $toDate: '2021-06-15T10:30:45Z' } }, row: 1, expect: 10 },
  { label: '$minute', expr: { $minute: { $toDate: '2021-06-15T10:30:45Z' } }, row: 1, expect: 30 },
  { label: '$second', expr: { $second: { $toDate: '2021-06-15T10:30:45Z' } }, row: 1, expect: 45 },

  // --- gaps closed after the coverage audit -----------------------------
  { label: '$cmp less', expr: { $cmp: ['$n', 99] }, row: 2, expect: -1 },
  { label: '$cmp equal', expr: { $cmp: ['$n', 5] }, row: 2, expect: 0 },
  { label: '$cmp greater', expr: { $cmp: ['$n', 0] }, row: 2, expect: 1 },
  { label: '$size array', expr: { $size: '$tags' }, row: 1, expect: 2 },
  { label: '$size empty array', expr: { $size: '$tags' }, row: 4, expect: 0 },
  { label: '$dayOfWeek', expr: { $dayOfWeek: { $toDate: '2021-06-15T10:30:45Z' } }, row: 1, expect: 3 },
  // 2021-06-15 is ISO week 24
  { label: '$week', expr: { $week: { $toDate: '2021-06-15T10:30:45Z' } }, row: 1, expect: 24 },
  { label: '$toString', expr: { $toString: '$n' }, row: 2, expect: '5' },
  { label: '$toBool true', expr: { $toBool: 1 }, row: 1, expect: true },
  { label: '$toBool false', expr: { $toBool: 0 }, row: 1, expect: false },

  // --- conversion -------------------------------------------------------
  { label: '$toInt', expr: { $toInt: '42' }, row: 1, expect: 42 },
  { label: '$toDouble', expr: { $toDouble: '2.5' }, row: 1, expect: 2.5 },
];
