// Fixture shared by the real-database conformance suite.
//
// The dataset is deliberately small but built so that every operator produces a
// distinguishable subset: gaps in numbers, mixed-case names, NULLs, duplicates,
// a JSON column and an array column.
//
// Rows (id, name, n, grp, p, tags):
//   1  Alice   10  a   {"city":"Paris","zip":"75001"}      ["x","y"]
//   2  bob      5  a   {"city":"Lyon"}                     ["y"]
//   3  Carol   NULL b  {"city":"Paris","zip":"75002"}      ["x","z"]
//   4  dave    20  b   {"nested":{"depth":{"v":7}}}        []
//   5  Eve      5  c   NULL                                NULL

export const ROWS = [
  { id: 1, name: 'Alice', n: 10, grp: 'a', p: { city: 'Paris', zip: '75001' }, tags: ['x', 'y'] },
  { id: 2, name: 'bob', n: 5, grp: 'a', p: { city: 'Lyon' }, tags: ['y'] },
  { id: 3, name: 'Carol', n: null, grp: 'b', p: { city: 'Paris', zip: '75002' }, tags: ['x', 'z'] },
  { id: 4, name: 'dave', n: 20, grp: 'b', p: { nested: { depth: { v: 7 } } }, tags: [] },
  { id: 5, name: 'Eve', n: 5, grp: 'c', p: null, tags: null },
];

// Column types per dialect. DuckDB and Postgres both accept JSON/INTEGER, but
// DuckDB has no unbounded TEXT for JSON use, so the payload is JSON everywhere
// and the array is stored as JSON too.
const sqlString = (v) => "'" + String(v).replace(/'/g, "''") + "'";
const jsonLit = (v, db) => (v === null ? 'NULL'
  : db === 'pg' ? `${sqlString(JSON.stringify(v))}::jsonb`
    : db === 'duckdb' ? `${sqlString(JSON.stringify(v))}::JSON`
      : db === 'mysql' ? `${sqlString(JSON.stringify(v))}`
        : sqlString(JSON.stringify(v)));

export async function seed(engine, db) {
  await engine.exec('DROP TABLE IF EXISTS conf');
  const t = db === 'pg' ? 'INTEGER, name TEXT, n INTEGER, grp TEXT, p JSONB, tags JSONB, stamp TIMESTAMP, label TEXT'
    : db === 'duckdb' ? 'INTEGER, name VARCHAR, n INTEGER, grp VARCHAR, p JSON, tags JSON, stamp TIMESTAMP, label VARCHAR'
      : db === 'mysql' ? 'INTEGER, name VARCHAR(64), n INTEGER, grp VARCHAR(8), p JSON, tags JSON, stamp DATETIME, label VARCHAR(64)'
        : 'INTEGER, name TEXT, n INTEGER, grp TEXT, p TEXT, tags TEXT, stamp TEXT, label TEXT';
  await engine.exec(`CREATE TABLE conf (id ${t})`);
  for (const r of ROWS) {
    await engine.exec(
      `INSERT INTO conf (id, name, n, grp, p, tags) VALUES (`
      + `${r.id}, ${sqlString(r.name)}, ${r.n === null ? 'NULL' : r.n}, ${sqlString(r.grp)}, `
      + `${jsonLit(r.p, db)}, ${jsonLit(r.tags, db)})`
    );
  }
  return engine;
}

// The one table every generated statement targets.
export const TABLE = 'conf';
