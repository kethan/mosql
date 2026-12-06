// DuckDB shares the Postgres dialect for JSON, booleans, timestamps and
// RETURNING, but has no jsonb type, no jsonb_set/#- and no infix regex
// operator. These tests pin the differences, and pin that nothing else moved.
import { createQueryBuilder, filterOps, exprOps, updateOps, stageHandlers } from '../index.js';
import { escape, jsonPath } from '../src/index.js';
import { runStringTest } from './common.js';
import { createSchemalessAdapter } from '../src/schemaless.js';

const qb = createQueryBuilder({ filterOps, exprOps, updateOps, stageHandlers });
const db = 'duckdb';
const find = (q) => qb.collection('users', db).find(q).toSQL();
const update = (u) => qb.updateMany('users', { id: 1 }, u, db);

// ---------------------------------------------------------------- CRUD

runStringTest('duckdb find uses TRUE like pg',
  () => find({ active: true }),
  'SELECT * FROM users WHERE active = TRUE');

runStringTest('duckdb find dotted path reads with ->>',
  () => find({ 'profile.city': 'Paris' }),
  "SELECT * FROM users WHERE (profile->>'city') = 'Paris'");

runStringTest('duckdb find nested path chains ->>',
  () => find({ 'a.b.c': 1 }),
  "SELECT * FROM users WHERE ((a->>'b'->>'c'))::numeric = 1");

runStringTest('duckdb jsonPath casts to numeric',
  () => jsonPath('a.b', db, 'numeric'),
  "((a->>'b'))::numeric");

runStringTest('duckdb insert escapes objects as ::JSON',
  () => qb.insertMany('users', [{ profile: { a: 1 } }], db),
  'INSERT INTO users (profile) VALUES (\'{"a":1}\'::JSON)');

runStringTest('duckdb insert escapes dates as ::timestamp',
  () => qb.insertMany('users', [{ d: new Date('2020-01-02T03:04:05Z') }], db),
  "INSERT INTO users (d) VALUES ('2020-01-02T03:04:05.000Z'::timestamp)");

runStringTest('duckdb update supports RETURNING',
  () => qb.updateMany('users', { id: 1 }, { $set: { a: 1 } }, db, { returning: '*' }),
  'UPDATE users SET a = 1 WHERE id = 1 RETURNING *');

runStringTest('duckdb delete supports RETURNING',
  () => qb.deleteMany('users', { id: 1 }, db, { returning: '*' }),
  'DELETE FROM users WHERE id = 1 RETURNING *');

// len() counts characters of the serialised JSON ('["x","y"]' -> 9), so $size
// silently returned the text length. The real-database suite executed it and
// caught it; json_array_length is the correct function.
runStringTest('duckdb $size uses json_array_length()',
  () => qb.expression({ $size: ['$tags'] }, db),
  'json_array_length(tags::JSON)');

runStringTest('duckdb escape booleans as TRUE/FALSE',
  () => escape(true, db) + '/' + escape(false, db),
  'TRUE/FALSE');

// ------------------------------------------------- quoted file paths

// Every extension and table function the dialect accepts.
for (const src of [
  "'sales.parquet'", "'sales.csv'", "'sales.tsv'", "'rows.json'",
  "'rows.ndjson'", "'rows.jsonl'",
  "read_parquet('sales.parquet')", "read_csv('sales.csv')",
  "read_csv_auto('sales.csv')", "read_json('rows.ndjson')",
  "read_json_auto('rows.ndjson')",
]) {
  runStringTest(`duckdb file source ${src}`,
    () => qb.collection(src, db).find({ x: 1 }).toSQL(),
    `SELECT * FROM ${src} WHERE x = 1`);
}

// Anything that could break out of the quoted string must be rejected, as
// must a file type we do not allow.
for (const bad of [
  "'sales.parquet'; DROP TABLE users",       // statement injection
  "'sales.parquet' OR 1=1",                  // predicate injection
  "read_parquet('a.parquet'); DROP TABLE u", // injection inside the call
  "'evil.exe'",                              // extension not in the list
  "'sales.xlsx'",                            // extension not in the list
  "read_parquet(\"a.parquet\")",             // double quotes, not single
  "drop_table('x')",                         // not a read_* function
  "'a\\b.parquet'",                          // backslash escape
]) {
  runStringTest(`duckdb rejects ${bad}`,
    () => { try { qb.collection(bad, db); return 'ACCEPTED'; } catch { return 'REJECTED'; } },
    'REJECTED');
}
// The two that need bespoke escaping can't go through the loop above.
runStringTest('duckdb rejects quote inside path',
  () => { try { qb.collection("'a'b.parquet'", db); return 'ACCEPTED'; } catch { return 'REJECTED'; } },
  'REJECTED');
runStringTest('duckdb rejects quote in read_parquet arg',
  () => { try { qb.collection("read_parquet('a'b.parquet')", db); return 'ACCEPTED'; } catch { return 'REJECTED'; } },
  'REJECTED');

// The same validation must not loosen identifiers for other dialects.
for (const other of ['sqlite', 'pg', 'mysql']) {
  runStringTest(`${other} still rejects file paths`,
    () => { try { qb.collection("'sales.parquet'", other); return 'ACCEPTED'; } catch { return 'REJECTED'; } },
    'REJECTED');
}

// ------------------------------------------------------------- $regex

runStringTest('duckdb $regex uses regexp_matches',
  () => find({ name: { $regex: '^a' } }),
  "SELECT * FROM users WHERE regexp_matches(name, '^a')");

runStringTest('duckdb $regex honours $options i',
  () => find({ name: { $regex: '^a', $options: 'i' } }),
  "SELECT * FROM users WHERE regexp_matches(name, '^a', 'i')");

runStringTest('duckdb $regex honours an /i RegExp',
  () => find({ name: { $regex: /^a/i } }),
  "SELECT * FROM users WHERE regexp_matches(name, '^a', 'i')");

runStringTest('duckdb $regex without i takes no flag',
  () => find({ name: { $regex: '^a', $options: 'm' } }),
  "SELECT * FROM users WHERE regexp_matches(name, '^a')");

runStringTest('duckdb $regex on a dotted path names the column',
  () => find({ 'p.name': { $regex: '^a' } }),
  "SELECT * FROM users WHERE regexp_matches((p->>'name'), '^a')");

// Other dialects keep their infix operator and still reject $options.
runStringTest('pg $regex still uses ~',
  () => qb.filter({ name: { $regex: '^a' } }, 'pg'),
  "name ~ '^a'");
runStringTest('mysql $regex still uses REGEXP',
  () => qb.filter({ name: { $regex: '^a' } }, 'mysql'),
  "name REGEXP '^a'");

// ------------------------------------------------- nested JSON update

runStringTest('duckdb $set merges a nested object',
  () => update({ $set: { 'profile.city': 'Lyon' } }),
  "UPDATE users SET profile = json_merge_patch(COALESCE(profile, '{}'::JSON), json_object('city', 'Lyon'))::JSON WHERE id = 1");

runStringTest('duckdb $set nests one json_object per level',
  () => update({ $set: { 'a.b.c': 'x' } }),
  "UPDATE users SET a = json_merge_patch(COALESCE(a, '{}'::JSON), json_object('b', json_object('c', 'x')))::JSON WHERE id = 1");

runStringTest('duckdb $unset merges a null leaf',
  () => update({ $unset: { 'profile.city': 1 } }),
  "UPDATE users SET profile = json_merge_patch(COALESCE(profile, '{}'::JSON), json_object('city', NULL))::JSON WHERE id = 1");

runStringTest('duckdb $inc wraps the numeric expression',
  () => update({ $inc: { 'stats.n': 2 } }),
  "UPDATE users SET stats = json_merge_patch(COALESCE(stats, '{}'::JSON), json_object('n', (COALESCE(((stats->>'n'))::numeric, 0) + 2)))::JSON WHERE id = 1");

runStringTest('duckdb $mul defaults to 1 not 0',
  () => update({ $mul: { 'stats.n': 3 } }),
  "UPDATE users SET stats = json_merge_patch(COALESCE(stats, '{}'::JSON), json_object('n', (COALESCE(((stats->>'n'))::numeric, 1) * 3)))::JSON WHERE id = 1");

runStringTest('duckdb multi-key $set folds into one merge',
  () => update({ $set: { 'p.x': 1, 'p.y.z': 's' } }),
  "UPDATE users SET p = json_merge_patch(json_merge_patch(COALESCE(p, '{}'::JSON), json_object('x', 1)), json_object('y', json_object('z', 's')))::JSON WHERE id = 1");

runStringTest('duckdb never emits jsonb_set or #-',
  () => {
    const all = [
      update({ $set: { 'p.a': 1 } }), update({ $unset: { 'p.a': 1 } }),
      update({ $inc: { 'p.a': 1 } }), update({ $mul: { 'p.a': 2 } }),
      update({ $set: { 'p.a': 1, 'p.b': 2 } }),
    ].join(' ');
    return /jsonb_set|#-|::jsonb/.test(all) ? 'LEAKED' : 'CLEAN';
  },
  'CLEAN');

// ------------------------------------------------- regression guards

// The whole point of the shared predicate: pg output must not have moved.
runStringTest('pg still uses jsonb_set',
  () => qb.updateMany('users', { id: 1 }, { $set: { 'p.a': 1 } }, 'pg'),
  "UPDATE users SET p = jsonb_set(COALESCE(p::jsonb, '{}'::jsonb), '{a}', to_jsonb(1), true) WHERE id = 1");

runStringTest('pg still uses #- for remove',
  () => qb.updateMany('users', { id: 1 }, { $unset: { 'p.a': 1 } }, 'pg'),
  "UPDATE users SET p = p::jsonb #- '{a}' WHERE id = 1");

runStringTest('pg still casts objects to ::jsonb',
  () => qb.insertMany('users', [{ o: { a: 1 } }], 'pg'),
  'INSERT INTO users (o) VALUES (\'{"a":1}\'::jsonb)');

// `$exists` compares a path against NULL. It must never cast the path to the
// operand's type: `$exists: true` carries a boolean operand, and casting a
// numeric JSON member to BOOLEAN makes DuckDB raise
// "Could not convert string '90' to BOOL" (Postgres rejects it too).
runStringTest('duckdb $exists does not cast the path to boolean',
  () => find({ 'profile.score': { $exists: true } }),
  "SELECT * FROM users WHERE (profile->>'score') IS NOT NULL");

runStringTest('duckdb $exists:false does not cast either',
  () => find({ 'profile.score': { $exists: false } }),
  "SELECT * FROM users WHERE (profile->>'score') IS NULL");

runStringTest('pg $exists does not cast the path to boolean',
  () => qb.collection('users', 'pg').find({ 'profile.score': { $exists: true } }).toSQL(),
  "SELECT * FROM users WHERE (profile::jsonb #>> '{score}') IS NOT NULL");

// DuckDB rejects keywords as bare identifiers, so a field called `at` or
// `order` has to be double-quoted everywhere it appears. Unquoted this is a
// hard `Parser Error: syntax error at or near "at"`, not a wrong answer.
runStringTest('duckdb quotes a reserved word in INSERT',
  () => qb.insertMany('t', [{ order: 1, at: 2 }], 'duckdb'),
  'INSERT INTO t ("order", "at") VALUES (1, 2)');

runStringTest('duckdb quotes a reserved word in a filter',
  () => qb.filter({ order: 1 }, 'duckdb'),
  '"order" = 1');

runStringTest('duckdb quotes a reserved word in ORDER BY',
  () => qb.collection('t', 'duckdb').find({}).sort({ order: 1 }).toSQL(),
  'SELECT * FROM t ORDER BY "order" ASC NULLS FIRST');

runStringTest('duckdb quotes a reserved word in SET',
  () => qb.updateMany('t', { order: 1 }, { $set: { at: 2 } }, 'duckdb'),
  'UPDATE t SET "at" = 2 WHERE "order" = 1');

// A dotted path resolves to JSON extraction, and the column segment inside it
// is quoted too -- the operator could not parse `order->>'id'` at all.
runStringTest('duckdb quotes the column segment inside a JSON path',
  () => qb.filter({ 'order.id': 5 }, 'duckdb'),
  `(("order"->>'id'))::numeric = 5`);

runStringTest('duckdb leaves ordinary columns bare',
  () => qb.filter({ name: 'x', age: { $gte: 18 } }, 'duckdb'),
  "name = 'x' AND age >= 18");

// ------------------------------------------------- DDL (driver-free)

// The duckdb adapter only needs something with `conn.runAndReadAll`, so DDL can
// be asserted without installing @duckdb/node-api.
const duckAdapter = () => {
  const seen = [];
  const conn = {
    runAndReadAll: async (sql) => {
      seen.push(sql);
      if (/information_schema\.tables/.test(sql)) return { getRowObjects: () => [{ exists: true }] };
      if (/information_schema\.columns/.test(sql)) return { getRowObjects: () => [{ column_name: '_id', data_type: 'BIGINT' }] };
      return { getRowObjects: () => [], getRowObjectsJson: () => [], rowsChanged: 0 };
    },
  };
  return { adapter: createSchemalessAdapter({ conn }, 'duckdb').adapter, seen };
};

// runStringTest is synchronous, so run the async DDL once here and assert on
// the captured text.
const ddl = {};
{
  const a = duckAdapter(); await a.adapter.modifyColumn('t', 'a', 'BIGINT');
  ddl.plain = a.seen.at(-1);
  const b = duckAdapter(); await b.adapter.modifyColumn('t', 'a', 'BIGINT', { required: true });
  ddl.required = b.seen.at(-1);
  const c = duckAdapter(); await c.adapter.modifyColumn('t', 'a', 'BIGINT', { unique: true, default: 7 });
  ddl.uniqDef = c.seen.at(-1);
  const d = duckAdapter();
  await d.adapter.createTableWithSchema('sc', { properties: {
    at: { type: 'string', format: 'date-time' }, who: { type: 'string', maxLength: 20 },
    ok: { type: 'boolean' }, meta: { type: 'object' }, amt: { type: 'number' },
  } });
  ddl.schema = d.seen.filter((x) => /ADD COLUMN/.test(x)).join(' | ');
}

// `ALTER TABLE ... MODIFY COLUMN` is MySQL syntax; DuckDB rejects it outright
// and has no equivalent, so the type change uses the pg spelling.
runStringTest('duckdb modifyColumn uses ALTER COLUMN ... TYPE',
  () => ddl.plain,
  'ALTER TABLE t ALTER COLUMN a TYPE BIGINT');

// DuckDB cannot fold these into the type change, so they follow as their own
// statements -- a constraint failure must not leave the new type half-applied.
runStringTest('duckdb modifyColumn adds NOT NULL separately',
  () => ddl.required,
  'ALTER TABLE t ALTER COLUMN a TYPE BIGINT; ALTER TABLE t ALTER COLUMN a SET NOT NULL');

runStringTest('duckdb modifyColumn adds UNIQUE and DEFAULT separately',
  () => ddl.uniqDef,
  'ALTER TABLE t ALTER COLUMN a TYPE BIGINT; ALTER TABLE t ADD CONSTRAINT uq_t_a UNIQUE (a); ALTER TABLE t ALTER COLUMN a SET DEFAULT 7');

// createTableWithSchema had no duckdb branch, so date-time/object/boolean fell
// through to TEXT/TEXT/INTEGER. Every type below is verified against a live
// DuckDB 2.0.1.
runStringTest('duckdb createTableWithSchema maps pg-style types',
  // `at` is a reserved word, so it is quoted -- that quoting is asserted separately above.
  () => [/"at" TIMESTAMP/, /ok BOOLEAN/, /meta JSON/, /who VARCHAR\(20\)/, /amt DECIMAL\(20,6\)/].every((re) => re.test(ddl.schema)) ? 'MAPPED' : ddl.schema,
  'MAPPED');
