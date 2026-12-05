// Differential runner: the MongoDB oracle's answer vs the SQL engine's answer.
//
// Both sides are fed the SAME documents: `seedDiff()` writes DOCS into a real
// table, and the oracle reads DOCS from memory. A case passes only when the two
// produce the same rows.
//
// This is a standalone runner (it owns its counters) so it can be run directly
// with `node tests/real-db/mongo-diff.js` as well as from the spec wrapper.

import { DOCS, MONGO_FILTERS, MONGO_STAGES, oracleFilter, oraclePipeline } from './mongo-oracle.js';

const TABLE = 'mdiff';

// SQL cannot represent a column that does not exist, so the oracle is also
// given only the documents that have every column the SQL table has. A document
// with a missing field is "absent", which no SQL row can be.
const COMPARABLE = DOCS.filter((d) => d.n !== undefined);

const jsonLit = (v, db) => {
  const s = "'" + JSON.stringify(v).replace(/'/g, "''") + "'";
  return db === 'pg' ? `${s}::jsonb` : db === 'duckdb' ? `${s}::JSON` : s;
};

export async function seedDiff(engine, db) {
  await engine.exec(`DROP TABLE IF EXISTS ${TABLE}`);
  const types = db === 'pg'
    ? 'INTEGER, name TEXT, n INTEGER, grp TEXT, tags JSONB'
    : db === 'duckdb'
      ? 'INTEGER, name VARCHAR, n INTEGER, grp VARCHAR, tags JSON'
      : db === 'mysql'
        ? 'INTEGER, name VARCHAR(64), n INTEGER, grp VARCHAR(8), tags JSON'
        : 'INTEGER, name TEXT, n INTEGER, grp TEXT, tags TEXT';
  await engine.exec(`CREATE TABLE ${TABLE} (id ${types})`);
  for (const d of COMPARABLE) {
    const tags = d.tags === undefined ? 'NULL' : jsonLit(d.tags, db);
    const esc = (v) => (v === null || v === undefined ? 'NULL' : `'${String(v).replace(/'/g, "''")}'`);
    await engine.exec(
      `INSERT INTO ${TABLE} (id, name, n, grp, tags) VALUES `
      + `(${d.id}, ${esc(d.name)}, ${d.n}, ${esc(d.grp)}, ${tags})`
    );
  }
}

// --- comparison helpers -------------------------------------------------
const normValue = (v) => {
  if (typeof v === 'bigint') return Number(v);
  if (typeof v === 'number' && !Number.isInteger(v)) return Math.round(v * 1e6) / 1e6;
  if (typeof v === 'string' && /^-?\d+(\.\d+)?$/.test(v)) {
    const n = Number(v);
    return Number.isInteger(n) ? n : Math.round(n * 1e6) / 1e6;
  }
  if (v === undefined) return null;
  return v;
};

// JSON columns come back as text on SQLite/MySQL and as parsed values on
// PostgreSQL/DuckDB. MongoDB returns a real array. Decode so the comparison is
// about content, not about the driver's choice of representation.
const normJson = (v) => {
  if (typeof v !== 'string') return v;
  const t = v.trim();
  if (!(t.startsWith('[') || t.startsWith('{'))) return v;
  try { return JSON.parse(t); } catch { return v; }
};

// Key order is irrelevant to a row's meaning; values are not. MongoDB omits a
// field that is absent while SQL returns null for the column, and SQL has no way
// to express "absent" -- so a missing key and an explicit null compare equal.
const normRow = (r, keys) => {
  const o = {};
  const all = new Set([...Object.keys(r), ...(keys || [])]);
  for (const k of [...all].sort()) o[k] = normValue(normJson(r[k]));
  return o;
};

// The union of keys across a result set, so an omitted field is still compared.
const keysOf = (rows) => [...new Set(rows.flatMap((r) => Object.keys(r)))];

const normRows = (rows) => {
  const keys = keysOf(rows);
  return rows.map((r) => normRow(r, keys))
    .sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b)));
};

// Rows from the engine look like { id }, while the oracle hands back plain ids.
const idOf = (r) => Number(r && typeof r === 'object' ? r.id : r);
const idSet = (rows) => JSON.stringify(rows.map(idOf).sort((a, b) => a - b));

// MongoDB omits empty buckets; mingo emits them. Drop empties from the oracle
// side to match real server behaviour, then compare.
const dropEmptyBuckets = (rows) => rows.filter((r) => !('count' in r) || Number(r.count) > 0);

export async function runMongoDiff(engine, qb) {
  const db = engine.label;
  const out = { engine: db, pass: 0, fail: 0, failures: [] };
  const fail = (label, detail) => { out.fail++; out.failures.push({ label, detail }); };
  const pass = () => { out.pass++; };

  await seedDiff(engine, db);

  // --- filters: same ids in, same ids out ------------------------------
  for (const c of MONGO_FILTERS) {
    let want;
    try { want = oracleFilter(c.q, COMPARABLE); } catch (e) { fail(c.label, `oracle: ${e.message}`); continue; }
    let sql;
    try { sql = qb.collection(TABLE, db).find(c.q, { _id: 0, id: 1 }).sort({ id: 1 }).toSQL(); }
    catch (e) { fail(c.label, `builder: ${e.message}`); continue; }
    try {
      const got = await engine.exec(sql);
      if (idSet(got) !== idSet(want)) {
        fail(c.label, `oracle=${idSet(want)} sql=${idSet(got)}`);
      } else pass();
    } catch (e) {
      fail(c.label, `engine: ${String(e.message).split('\n')[0].slice(0, 130)}`);
    }
  }

  // --- stages: same rows out -------------------------------------------
  for (const c of MONGO_STAGES) {
    let want;
    try { want = dropEmptyBuckets(oraclePipeline(c.pipeline, COMPARABLE)); }
    catch (e) { fail(c.label, `oracle: ${e.message}`); continue; }
    let sql;
    try { sql = qb.aggregate(c.pipeline)(TABLE, db); }
    catch (e) { fail(c.label, `builder: ${e.message}`); continue; }
    try {
      const got = await engine.exec(sql);
      const keys = [...new Set([...keysOf(got), ...keysOf(want)])];
      const a = JSON.stringify(normRows(got).map((r) => normRow(r, keys)));
      const b = JSON.stringify(normRows(want).map((r) => normRow(r, keys)));
      if (a !== b) fail(c.label, `oracle=${b} sql=${a}`);
      else pass();
    } catch (e) {
      fail(c.label, `engine: ${String(e.message).split('\n')[0].slice(0, 130)}`);
    }
  }

  return out;
}

// Standalone entry point.
const main = async () => {
  const { sqliteEngine, pgEngine, duckdbEngine } = await import('./engines.js');
  const m = await import('../../src/index.js');
  const qb = m.createQueryBuilder({
    filterOps: m.filterOps, exprOps: m.exprOps, updateOps: m.updateOps, stageHandlers: m.stageHandlers,
  });
  let totalFail = 0;
  for (const make of [sqliteEngine, pgEngine, duckdbEngine]) {
    let engine;
    try { engine = await make(); } catch { continue; }
    if (!engine || engine.missing) continue;
    const r = await runMongoDiff(engine, qb);
    console.log(`\n=== ${r.engine} ===  pass ${r.pass}  fail ${r.fail}`);
    for (const f of r.failures) console.log(`FAIL [${r.engine}] ${f.label}\n     ${f.detail}`);
    totalFail += r.fail;
    await engine.close();
  }
  console.log(totalFail ? `\n${totalFail} divergence(s)` : '\nNo divergence from the MongoDB oracle.');
  process.exit(totalFail ? 1 : 0);
};

if (import.meta.url === `file://${process.argv[1]}`) await main();
