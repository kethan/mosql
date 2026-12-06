import { createQueryBuilder, filterOps, exprOps, updateOps, stageHandlers } from '../index.js';
import { escape, jsonPath } from '../src/index.js';
import { runStringTest } from './common.js';

const qb = createQueryBuilder({ filterOps, exprOps, updateOps, stageHandlers });

// MySQL is the only engine that accepts `UPDATE ... LIMIT n`; SQLite and
// Postgres reject it outright. These string expectations used to append
// `LIMIT 1` for every non-pg dialect, which pinned a statement that could
// never execute. The real-database suite caught it.
const ONE_LIMIT = (db) => (db === 'mysql' ? ' LIMIT 1' : '');
// updateOne()/deleteOne() can only be narrowed with LIMIT on MySQL, so the
// expectation for an otherwise identical statement differs per engine.
const withLimit = (fn) => (db) => fn(db) + ONE_LIMIT(db);

// Every dialect the builder emits for. Casing (CHAR/VARCHAR/TEXT), boolean
// spelling (TRUE/1) and the LIMIT-before-OFFSET shape are the only things that
// differ, and the expectations already branch on them -- duckdb had its own
// branches here but was never in the list, so they could not run.
const dbs = ['sqlite', 'pg', 'mysql', 'duckdb'];

const filterCases = [
  { title: '$eq', make: (db) => qb.filter({ age: { $eq: 25 } }, db), expect: (db) => 'age = 25' },
  // MongoDB's $ne also matches a null/missing field, which SQL's `!=` drops:
  // `NULL != 25` is NULL, not true. The generated SQL admits the null case.
  { title: '$ne', make: (db) => qb.filter({ age: { $ne: 25 } }, db), expect: (db) => 'age IS NULL OR age != 25' },
  { title: '$gt', make: (db) => qb.filter({ age: { $gt: 25 } }, db), expect: (db) => 'age > 25' },
  { title: '$gte', make: (db) => qb.filter({ age: { $gte: 25 } }, db), expect: (db) => 'age >= 25' },
  { title: '$lt', make: (db) => qb.filter({ age: { $lt: 25 } }, db), expect: (db) => 'age < 25' },
  { title: '$lte', make: (db) => qb.filter({ age: { $lte: 25 } }, db), expect: (db) => 'age <= 25' },
  { title: '$in', make: (db) => qb.filter({ age: { $in: [25, 30] } }, db), expect: (db) => 'age IN (25, 30)' },
  { title: '$in empty', make: (db) => qb.filter({ age: { $in: [] } }, db), expect: (db) => 'age = 1 AND 1 = 0' },
  // Like $ne: a null field is "not in" the list under MongoDB rules, but
  // `NULL NOT IN (...)` is NULL in SQL, so the null rows are admitted.
  { title: '$nin', make: (db) => qb.filter({ age: { $nin: [25, 30] } }, db), expect: (db) => '(age IS NULL OR age NOT IN (25, 30))' },
  { title: '$nin empty', make: (db) => qb.filter({ age: { $nin: [] } }, db), expect: (db) => 'age = 1 OR 1 = 1' },
  { title: '$like', make: (db) => qb.filter({ name: { $like: '%li%' } }, db), expect: (db) => "name LIKE '%li%'" },
  { title: '$ilike', make: (db) => qb.filter({ name: { $ilike: '%x%' } }, db), // DuckDB, like Postgres, has a native ILIKE; only sqlite and mysql need
  // the LOWER() pair. This expected the LOWER() form for duckdb, which was
  // never actually rendered -- duckdb was not in the loop below.
  expect: (db) => db==='pg' || db==='duckdb' ? "name ILIKE '%x%'" : "LOWER(name) LIKE LOWER('%x%')" },
  { title: '$nlike', make: (db) => qb.filter({ name: { $nlike: '%x%' } }, db), expect: (db) => "name NOT LIKE '%x%'" },
  { title: '$nilike', make: (db) => qb.filter({ name: { $nilike: '%x%' } }, db), expect: (db) => db==='pg' || db==='duckdb' ? "name NOT ILIKE '%x%'" : "LOWER(name) NOT LIKE LOWER('%x%')" },
  { title: '$regex', make: (db) => qb.filter({ name: { $regex: '^A' } }, db), expect: (db) => db==='pg' ? "name ~ '^A'" : db==='sqlite' ? "name LIKE 'A%'" : db==='duckdb' ? "regexp_matches(name, '^A')" : "name REGEXP '^A'" },
  // A relational column always exists, so NULL encodes "not set" and
  // $exists:true is IS NOT NULL -- the same predicate in filter or expression
  // form. (Emitting `1 = 1` matched every row, including absent fields.)
  { title: '$exists true', make: (db) => qb.filter({ age: { $exists: true } }, db), expect: (db) => 'age IS NOT NULL' },
  { title: '$exists false', make: (db) => qb.filter({ age: { $exists: false } }, db), expect: (db) => 'age IS NULL' },
  { title: '$between', make: (db) => qb.filter({ age: { $between: [20,40] } }, db), expect: (db) => 'age BETWEEN 20 AND 40' },
  { title: '$mod', make: (db) => qb.filter({ age: { $mod: [10,0] } }, db), expect: (db) => 'age % 10 = 0' },
  { title: '$and', make: (db) => qb.filter({ $and: [{ age: { $gte: 25 } }, { age: { $lte: 40 } }] }, db), expect: (db) => "(age >= 25 AND age <= 40)" },
  { title: '$or', make: (db) => qb.filter({ $or: [{ age: { $lt: 20 } }, { age: { $gte: 30 } }] }, db), expect: (db) => "(age < 20 OR age >= 30)" },
  { title: '$not', make: (db) => qb.filter({ $not: { age: { $gte: 25 } } }, db), expect: (db) => "NOT (age >= 25)" },
  { title: '$nor', make: (db) => qb.filter({ $nor: [{ age: { $lt: 20 } }, { age: { $gt: 30 } }] }, db), expect: (db) => "NOT (age < 20 OR age > 30)" },
  { title: 'JSON path', make: (db) => qb.filter({ 'profile.score': { $gte: 80 } }, db), expect: (db) => db==='sqlite' ? "json_extract(profile, '$.score') >= 80" : db==='pg' ? "((profile::jsonb #>> '{score}'))::numeric >= 80" : db==='duckdb' ? "((profile->>'score'))::numeric >= 80" : "CAST(JSON_UNQUOTE(JSON_EXTRACT(profile, '$.score')) AS DECIMAL(20,6)) >= 80" },
  { title: '$expr arithmetic', make: (db) => qb.filter({ $expr: { $gt: [{ $add: ['$age', 5] }, 30] } }, db), expect: (db) => "((age + 5) > 30)" },
];

const exprCases = [
  { title: '$add', make: (db) => qb.expression({ $add: ['$age', 5] }, db), expect: (db) => '(age + 5)' },
  { title: '$subtract', make: (db) => qb.expression({ $subtract: ['$age', 5] }, db), expect: (db) => '(age - 5)' },
  { title: '$multiply', make: (db) => qb.expression({ $multiply: ['$age', 2] }, db), expect: (db) => '(age * 2)' },
  { title: '$divide', make: (db) => qb.expression({ $divide: ['$age', 2] }, db), expect: (db) => '(age * 1.0 / NULLIF(2, 0))' },
  { title: '$mod', make: (db) => qb.expression({ $mod: ['$age', 2] }, db), expect: (db) => '(age % 2)' },
  { title: '$abs', make: (db) => qb.expression({ $abs: ['$age'] }, db), expect: (db) => 'ABS(age)' },
  { title: '$ceil', make: (db) => qb.expression({ $ceil: ['$age'] }, db), expect: (db) => 'CEIL(age)' },
  { title: '$floor', make: (db) => qb.expression({ $floor: ['$age'] }, db), expect: (db) => 'FLOOR(age)' },
  { title: '$round', make: (db) => qb.expression({ $round: ['$age', 1] }, db), expect: (db) => /^ROUND\(age(?:,\s*1)?\)$/ },
  { title: '$pow', make: (db) => qb.expression({ $pow: ['$age', 2] }, db), expect: (db) => 'POWER(age, 2)' },
  { title: '$sqrt', make: (db) => qb.expression({ $sqrt: ['$age'] }, db), expect: (db) => 'SQRT(age)' },
  { title: '$concat', make: (db) => qb.expression({ $concat: ['$name', '!', '$city'] }, db), expect: (db) => db==='sqlite' ? "(name || '!' || city)" : `CONCAT(name, '!', city)` },
  { title: '$upper', make: (db) => qb.expression({ $upper: ['$name'] }, db), expect: (db) => 'UPPER(name)' },
  { title: '$lower', make: (db) => qb.expression({ $lower: ['$name'] }, db), expect: (db) => 'LOWER(name)' },
  { title: '$substr', make: (db) => qb.expression({ $substr: ['$name', 1, 2] }, db), expect: (db) => 'SUBSTRING(name, (1 + 1), 2)' },
  { title: '$strLen', make: (db) => qb.expression({ $strLen: ['$name'] }, db), expect: (db) => 'LENGTH(name)' },
  { title: '$replace', make: (db) => qb.expression({ $replace: ['$name', 'a', 'x'] }, db), expect: (db) => "REPLACE(name, 'a', 'x')" },
  { title: '$sum', make: (db) => qb.expression({ $sum: ['$age'] }, db), expect: (db) => 'SUM(age)' },
  { title: '$avg', make: (db) => qb.expression({ $avg: ['$age'] }, db), expect: (db) => db==='mysql' ? 'CAST(AVG(age) AS DOUBLE)' : 'AVG(age)' },
  { title: '$stdDevPop', make: (db) => qb.expression({ $stdDevPop: ['$age'] }, db), expect: (db) => 'STDDEV_POP(age)' },
  { title: '$stdDevSamp', make: (db) => qb.expression({ $stdDevSamp: ['$age'] }, db), expect: (db) => 'STDDEV_SAMP(age)' },
  { title: '$min', make: (db) => qb.expression({ $min: ['$age'] }, db), expect: (db) => 'MIN(age)' },
  { title: '$max', make: (db) => qb.expression({ $max: ['$age'] }, db), expect: (db) => 'MAX(age)' },
  { title: '$count', make: (db) => qb.expression({ $count: [] }, db), expect: (db) => 'COUNT(*)' },
  { title: '$eq', make: (db) => qb.expression({ $eq: ['$age', 25] }, db), expect: (db) => '(age = 25)' },
  { title: '$ne', make: (db) => qb.expression({ $ne: ['$age', 25] }, db), expect: (db) => '(age <> 25)' },
  { title: '$gt', make: (db) => qb.expression({ $gt: ['$age', 25] }, db), expect: (db) => '(age > 25)' },
  { title: '$gte', make: (db) => qb.expression({ $gte: ['$age', 25] }, db), expect: (db) => '(age >= 25)' },
  { title: '$lt', make: (db) => qb.expression({ $lt: ['$age', 25] }, db), expect: (db) => '(age < 25)' },
  { title: '$lte', make: (db) => qb.expression({ $lte: ['$age', 25] }, db), expect: (db) => '(age <= 25)' },
  { title: '$cmp', make: (db) => qb.expression({ $cmp: ['$age', 25] }, db), expect: (db) => 'CASE WHEN age < 25 THEN -1 WHEN age > 25 THEN 1 ELSE 0 END' },
  { title: '$in', make: (db) => qb.expression({ $in: ['$status', ['a','b']] }, db), expect: (db) => "(status IN ('a', 'b'))" },
  { title: '$nin', make: (db) => qb.expression({ $nin: ['$status', ['a','b']] }, db), expect: (db) => "(status NOT IN ('a', 'b'))" },
  { title: '$size', make: (db) => qb.expression({ $size: ['$items'] }, db), expect: (db) => db==='pg' ? 'jsonb_array_length(items::jsonb)' : db==='mysql' ? 'JSON_LENGTH(items)' : db==='duckdb' ? 'json_array_length(items::JSON)' : 'json_array_length(items)' },
  { title: '$and', make: (db) => qb.expression({ $and: [ true, { $gt: ['$age', 20] } ] }, db), expect: (db) => `(${db==='pg' || db==='duckdb' ? 'TRUE' : '1'} AND (age > 20))` },
  { title: '$or', make: (db) => qb.expression({ $or: [ { $gt: ['$age', 20] }, { $lt: ['$age', 50] } ] }, db), expect: (db) => '((age > 20) OR (age < 50))' },
  { title: '$not', make: (db) => qb.expression({ $not: [ { $gt: ['$age', 20] } ] }, db), expect: (db) => '(NOT (age > 20))' },
  { title: '$cond', make: (db) => qb.expression({ $cond: [ { $gt: ['$age', 20] }, 'A', 'B' ] }, db), expect: (db) => "CASE WHEN (age > 20) THEN 'A' ELSE 'B' END" },
  { title: '$ifNull', make: (db) => qb.expression({ $ifNull: ['$x', 0] }, db), expect: (db) => 'COALESCE(x, 0)' },
  { title: '$switch', make: (db) => qb.expression({ $switch: [{ branches: [ { case: { $gt: ['$age', 30] }, then: 'A' } ], default: 'B' }] }, db), expect: (db) => "CASE WHEN (age > 30) THEN 'A' ELSE 'B' END" },
  { title: '$exists expr', make: (db) => qb.expression({ $exists: ['$age', true] }, db), expect: (db) => '(age IS NOT NULL)' },
  { title: '$year', make: (db) => qb.expression({ $year: ['$createdAt'] }, db), expect: (db) => db==='pg' || db==='duckdb' ? 'EXTRACT(YEAR FROM createdAt)' : db==='mysql' ? 'YEAR(createdAt)' : "CAST(strftime('%Y', createdAt) AS INTEGER)" },
  { title: '$month', make: (db) => qb.expression({ $month: ['$createdAt'] }, db), expect: (db) => db==='pg' || db==='duckdb' ? 'EXTRACT(MONTH FROM createdAt)' : db==='mysql' ? 'MONTH(createdAt)' : "CAST(strftime('%m', createdAt) AS INTEGER)" },
  { title: '$dayOfMonth', make: (db) => qb.expression({ $dayOfMonth: ['$createdAt'] }, db), expect: (db) => db==='pg' || db==='duckdb' ? 'EXTRACT(DAY FROM createdAt)' : db==='mysql' ? 'DAY(createdAt)' : "CAST(strftime('%d', createdAt) AS INTEGER)" },
  { title: '$dayOfWeek', make: (db) => qb.expression({ $dayOfWeek: ['$createdAt'] }, db), expect: (db) => db==='pg' || db==='duckdb' ? 'EXTRACT(DOW FROM createdAt) + 1' : db==='mysql' ? 'DAYOFWEEK(createdAt)' : "CAST(strftime('%w', createdAt) AS INTEGER) + 1" },
  { title: '$hour', make: (db) => qb.expression({ $hour: ['$createdAt'] }, db), expect: (db) => db==='pg' || db==='duckdb' ? 'EXTRACT(HOUR FROM createdAt)' : db==='mysql' ? 'HOUR(createdAt)' : "CAST(strftime('%H', createdAt) AS INTEGER)" },
  { title: '$minute', make: (db) => qb.expression({ $minute: ['$createdAt'] }, db), expect: (db) => db==='pg' || db==='duckdb' ? 'EXTRACT(MINUTE FROM createdAt)' : db==='mysql' ? 'MINUTE(createdAt)' : "CAST(strftime('%M', createdAt) AS INTEGER)" },
  { title: '$second', make: (db) => qb.expression({ $second: ['$createdAt'] }, db), expect: (db) => db==='pg' || db==='duckdb' ? 'EXTRACT(SECOND FROM createdAt)' : db==='mysql' ? 'SECOND(createdAt)' : "CAST(strftime('%S', createdAt) AS INTEGER)" },
  { title: '$week', make: (db) => qb.expression({ $week: ['$createdAt'] }, db), expect: (db) => db==='pg' || db==='duckdb' ? 'EXTRACT(WEEK FROM createdAt)' : db==='mysql' ? 'WEEK(createdAt)' : "CAST(strftime('%W', createdAt) AS INTEGER)" },
  { title: '$toString', make: (db) => qb.expression({ $toString: ['$age'] }, db), expect: (db) => db==='mysql' ? 'CAST(age AS CHAR)' : 'CAST(age AS TEXT)' },
  { title: '$toInt', make: (db) => qb.expression({ $toInt: ['$age'] }, db), expect: (db) => db==='mysql' ? 'CAST(age AS SIGNED)' : 'CAST(age AS INTEGER)' },
  { title: '$toDouble', make: (db) => qb.expression({ $toDouble: ['$age'] }, db), expect: (db) => db==='pg' || db==='duckdb' ? 'CAST(age AS DOUBLE PRECISION)' : db==='mysql' ? 'CAST(age AS DECIMAL(20,6))' : 'CAST(age AS REAL)' },
  { title: '$toBool', make: (db) => qb.expression({ $toBool: ['$age'] }, db), expect: (db) => db==='mysql' ? 'IF(age, 1, 0)' : 'CAST(age AS BOOLEAN)' },
  { title: '$toDate', make: (db) => qb.expression({ $toDate: ['$age'] }, db), expect: (db) => db === 'sqlite' ? "datetime(age)" : db === 'mysql' ? 'CAST(age AS DATETIME)' : 'CAST(age AS TIMESTAMP)' },
  { title: '$literal', make: (db) => qb.expression({ $literal: ['$x'] }, db), expect: (db) => "'$x'" },
  { title: '$trim', make: (db) => qb.expression({ $trim: ['$name'] }, db), expect: (db) => 'TRIM(name)' },
  { title: '$ltrim', make: (db) => qb.expression({ $ltrim: ['$name'] }, db), expect: (db) => 'LTRIM(name)' },
  { title: '$rtrim', make: (db) => qb.expression({ $rtrim: ['$name'] }, db), expect: (db) => 'RTRIM(name)' },
];

const stageCases = [
  { title: '$project', make: (db) => qb.aggregate([ { $project: { name: 1, nextAge: { $add: ['$age', 1] } } } ])('users', db), expect: (db) => `SELECT name AS name, (${jsonPath('age', db, 'text')} + ${escape(1, db)}) AS nextAge FROM (SELECT * FROM users) AS t1` },
  { title: '$addFields', make: (db) => qb.aggregate([ { $addFields: { isAdult: { $gte: ['$age', 18] } } } ])('users', db), expect: (db) => `SELECT *, (${jsonPath('age', db, 'text')} >= ${escape(18, db)}) AS isAdult FROM (SELECT * FROM users) AS t1` },
  { title: '$set', make: (db) => qb.aggregate([ { $set: { flag: true } } ])('users', db), expect: (db) => `SELECT *, ${escape(true, db)} AS flag FROM (SELECT * FROM users) AS t1` },
  { title: '$group', make: (db) => qb.aggregate([ { $group: { _id: '$city', avgAge: { $avg: '$age' } } } ])('users', db), expect: (db) => `SELECT city AS _id, ${db==='mysql' ? 'CAST(AVG(age) AS DOUBLE)' : 'AVG(age)'} AS avgAge FROM (SELECT * FROM users) AS t1 GROUP BY city` },
  { title: '$sort', make: (db) => qb.aggregate([ { $group: { _id: '$city', avgAge: { $avg: '$age' } } }, { $sort: { avgAge: 1 } } ])('users', db), expect: (db) => new RegExp(`^SELECT city AS _id, ${db==='mysql' ? 'CAST\\(AVG\\(age\\) AS DOUBLE\\)' : 'AVG\\(age\\)'} AS avgAge FROM \\(SELECT \\* FROM users\\) AS t1 GROUP BY city ORDER BY (avgAge|AVG\\(age\\)|CAST\\(AVG\\(age\\) AS DOUBLE\\)) ASC$`) },
  { title: '$limit', make: (db) => qb.aggregate([ { $limit: 5 } ])('users', db), expect: (db) => 'SELECT * FROM users LIMIT 5' },
  // SQLite and MySQL both reject OFFSET without LIMIT. SQLite spells "no limit"
  // as -1; MySQL uses its documented all-rows value. This expectation demanded
  // the bare form for every dialect, which is precisely what a real mysqld
  // refused.
  { title: '$skip', make: (db) => qb.aggregate([ { $skip: 2 } ])('users', db), expect: (db) => db === 'sqlite' ? 'SELECT * FROM users LIMIT -1 OFFSET 2' : db === 'mysql' ? 'SELECT * FROM users LIMIT 18446744073709551615 OFFSET 2' : 'SELECT * FROM users OFFSET 2' },
  { title: '$count', make: (db) => qb.aggregate([ { $count: 'total' } ])('users', db), expect: (db) => 'SELECT COUNT(*) AS total FROM (SELECT * FROM users) AS t1' },
  { title: '$sample', make: (db) => qb.aggregate([ { $sample: { size: 3 } } ])('users', db), expect: (db) => `SELECT * FROM (SELECT * FROM users) AS t1 ORDER BY ${db==='mysql' ? 'RAND()' : 'RANDOM()'} LIMIT 3` },
  { title: '$sortByCount', make: (db) => qb.aggregate([ { $sortByCount: '$city' } ])('users', db), expect: (db) => 'SELECT city AS _id, COUNT(*) AS count FROM (SELECT * FROM users) AS t1 GROUP BY city ORDER BY count DESC' },
  { title: '$bucket', make: (db) => qb.aggregate([ { $bucket: { groupBy: '$age', boundaries: [0,30,40], default: 'other' } } ])('users', db), expect: (db) => `SELECT CASE WHEN age >= 0 AND age < 30 THEN CAST(0 AS ${db === 'mysql' ? 'CHAR' : db === 'duckdb' ? 'VARCHAR' : 'TEXT'}) WHEN age >= 30 AND age < 40 THEN CAST(30 AS ${db === 'mysql' ? 'CHAR' : db === 'duckdb' ? 'VARCHAR' : 'TEXT'}) ELSE CAST('other' AS ${db === 'mysql' ? 'CHAR' : db === 'duckdb' ? 'VARCHAR' : 'TEXT'}) END AS _id, COUNT(*) AS count FROM (SELECT * FROM users) AS t1 GROUP BY CASE WHEN age >= 0 AND age < 30 THEN CAST(0 AS ${db === 'mysql' ? 'CHAR' : db === 'duckdb' ? 'VARCHAR' : 'TEXT'}) WHEN age >= 30 AND age < 40 THEN CAST(30 AS ${db === 'mysql' ? 'CHAR' : db === 'duckdb' ? 'VARCHAR' : 'TEXT'}) ELSE CAST('other' AS ${db === 'mysql' ? 'CHAR' : db === 'duckdb' ? 'VARCHAR' : 'TEXT'}) END` },
];

for (const db of dbs) {
  for (const c of filterCases) runStringTest(`Filter ${db} ${c.title}`, () => c.make(db), c.expect(db));
  for (const c of exprCases) runStringTest(`Expr ${db} ${c.title}`, () => c.make(db), c.expect(db));
  for (const c of stageCases) runStringTest(`Stage ${db} ${c.title}`, () => c.make(db), c.expect(db));
}

// Update operator SQL cases
const updateCases = [
  { title: '$set scalar', make: (db) => qb.collection('users', db).updateOne({ name: 'Alice' }, { $set: { age: 26 } }), expect: withLimit(() => "UPDATE users SET age = 26 WHERE name = 'Alice'") },
  { title: '$set JSON', make: (db) => qb.collection('users', db).updateOne({ name: 'Alice' }, { $set: { 'profile.score': 100 } }), expect: withLimit((db) => db==='pg' ? "UPDATE users SET profile = jsonb_set(COALESCE(profile::jsonb, '{}'::jsonb), '{score}', to_jsonb(100), true) WHERE name = 'Alice'" : db==='mysql' ? "UPDATE users SET profile = JSON_SET(COALESCE(profile, '{}'), '$.score', 100) WHERE name = 'Alice'" : db==='duckdb' ? "UPDATE users SET profile = json_merge_patch(COALESCE(profile, '{}'::JSON), json_object('score', 100))::JSON WHERE name = 'Alice'" : "UPDATE users SET profile = json_set(COALESCE(profile, '{}'), '$.score', 100) WHERE name = 'Alice'") },
  { title: '$inc JSON', make: (db) => qb.collection('users', db).updateOne({ name: 'Alice' }, { $inc: { 'profile.score': 1 } }), expect: withLimit((db) => db==='pg' ? "UPDATE users SET profile = jsonb_set(profile::jsonb, '{score}', to_jsonb(COALESCE((profile::jsonb #>> '{score}')::numeric, 0) + 1), true) WHERE name = 'Alice'" : db==='mysql' ? "UPDATE users SET profile = JSON_SET(profile, '$.score', COALESCE(JSON_EXTRACT(profile, '$.score'), 0) + 1) WHERE name = 'Alice'" : db==='duckdb' ? "UPDATE users SET profile = json_merge_patch(COALESCE(profile, '{}'::JSON), json_object('score', (COALESCE(((profile->>'score'))::numeric, 0) + 1)))::JSON WHERE name = 'Alice'" : "UPDATE users SET profile = json_set(profile, '$.score', COALESCE(json_extract(profile, '$.score'), 0) + 1) WHERE name = 'Alice'") },
  { title: '$mul JSON', make: (db) => qb.collection('users', db).updateOne({ name: 'Alice' }, { $mul: { 'profile.score': 2 } }), expect: withLimit((db) => db==='pg' ? "UPDATE users SET profile = jsonb_set(profile::jsonb, '{score}', to_jsonb(COALESCE((profile::jsonb #>> '{score}')::numeric, 1) * 2), true) WHERE name = 'Alice'" : db==='mysql' ? "UPDATE users SET profile = JSON_SET(profile, '$.score', COALESCE(JSON_EXTRACT(profile, '$.score'), 1) * 2) WHERE name = 'Alice'" : db==='duckdb' ? "UPDATE users SET profile = json_merge_patch(COALESCE(profile, '{}'::JSON), json_object('score', (COALESCE(((profile->>'score'))::numeric, 1) * 2)))::JSON WHERE name = 'Alice'" : "UPDATE users SET profile = json_set(profile, '$.score', COALESCE(json_extract(profile, '$.score'), 1) * 2) WHERE name = 'Alice'") },
  { title: '$min scalar', make: (db) => qb.collection('users', db).updateOne({ name: 'Alice' }, { $min: { age: 26 } }), expect: withLimit((db) => db==='sqlite' ? "UPDATE users SET age = MIN(age, 26) WHERE name = 'Alice'" : "UPDATE users SET age = LEAST(age, 26) WHERE name = 'Alice'") },
  { title: '$max scalar', make: (db) => qb.collection('users', db).updateOne({ name: 'Alice' }, { $max: { age: 26 } }), expect: withLimit((db) => db==='sqlite' ? "UPDATE users SET age = MAX(age, 26) WHERE name = 'Alice'" : "UPDATE users SET age = GREATEST(age, 26) WHERE name = 'Alice'") },
  { title: '$unset JSON', make: (db) => qb.collection('users', db).updateOne({ name: 'Alice' }, { $unset: { 'profile.score': 0 } }), expect: withLimit((db) => db==='pg' ? "UPDATE users SET profile = profile::jsonb #- '{score}' WHERE name = 'Alice'" : db==='mysql' ? "UPDATE users SET profile = JSON_REMOVE(profile, '$.score') WHERE name = 'Alice'" : db==='duckdb' ? "UPDATE users SET profile = json_merge_patch(COALESCE(profile, '{}'::JSON), json_object('score', NULL))::JSON WHERE name = 'Alice'" : "UPDATE users SET profile = json_remove(profile, '$.score') WHERE name = 'Alice'") },
  { title: '$currentDate', make: (db) => qb.collection('users', db).updateOne({ name: 'Alice' }, { $currentDate: { updatedAt: true } }), expect: withLimit((db) => db==='pg' || db==='duckdb' ? "UPDATE users SET updatedAt = CURRENT_TIMESTAMP WHERE name = 'Alice'" : db==='mysql' ? "UPDATE users SET updatedAt = NOW() WHERE name = 'Alice'" : "UPDATE users SET updatedAt = datetime('now') WHERE name = 'Alice'") },
  { title: '$rename', make: (db) => qb.collection('users', db).updateOne({ name: 'Alice' }, { $rename: { oldField: 'newField' } }), expect: withLimit((db) => db==='pg' ? "UPDATE users SET newField = oldField, oldField = NULL WHERE name = 'Alice'" : "UPDATE users SET newField = oldField, oldField = NULL WHERE name = 'Alice'") },
];

for (const db of dbs) {
  for (const c of updateCases) runStringTest(`Update ${db} ${c.title}`, () => c.make(db), c.expect(db));
}