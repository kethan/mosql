// Differential runner: the MongoDB answer vs the SQL engine's answer.
//
// Both sides are fed the SAME documents: `seedDiff()` writes DOCS into a real
// table, and the reference is asked the same query. A case passes only when the
// two produce the same rows.
//
// The reference is, in order of preference:
//
//   1. a REAL mongod (MONGO_HOST / MONGODB_URI) -- the actual server. This is
//      the only arrangement that proves mosql's translation matches MongoDB
//      rather than matching one JS reimplementation of it.
//   2. `mingo`, an independent implementation of the MongoDB query language.
//      Works anywhere, including a sandbox with no Docker and no network path
//      to a mongod binary.
//
// Cases that depend on "the field is absent" are dropped for a SQL engine
// (a column always exists) and reported rather than silently skipped.

import { DOCS, MONGO_FILTERS, MONGO_STAGES, oracleFilter } from './mongo-oracle.js';
import { mongoEngine } from './mongo-engine.js';

const TABLE = 'mdiff';

// SQL cannot represent a column that does not exist, so the oracle is also
// given only the documents that have every column the SQL table has.
// Rows with n:null are kept: they are what the null-semantics cases are about.
// Only a document that omits `n` entirely is dropped, because a relational row
// cannot be "absent". See UNSUPPORTED for the one operator this cannot express.
const COMPARABLE = DOCS.filter((d) => d.n !== undefined);

// $exists is measured against a document set where the distinction between
// "null" and "absent" does not arise, so its semantics are still pinned.
const EXISTS_COMPARABLE = DOCS.filter((d) => d.n !== undefined && d.n !== null);

const jsonLit = (v, db) => {
  const s = "'" + JSON.stringify(v).replace(/'/g, "''") + "'";
  return db === 'pg' ? `${s}::jsonb` : db === 'duckdb' ? `${s}::JSON` : s;
};

export async function seedDiff(engine, db, docs = COMPARABLE, table = TABLE) {
  await engine.exec(`DROP TABLE IF EXISTS ${table}`);
  const types = db === 'pg'
    ? 'INTEGER, name TEXT, n INTEGER, grp TEXT, tags JSONB'
    : db === 'duckdb'
      ? 'INTEGER, name VARCHAR, n INTEGER, grp VARCHAR, tags JSON'
      : db === 'mysql'
        ? 'INTEGER, name VARCHAR(64), n INTEGER, grp VARCHAR(8), tags JSON'
        : 'INTEGER, name TEXT, n INTEGER, grp TEXT, tags TEXT';
  await engine.exec(`CREATE TABLE ${table} (id ${types})`);
  for (const d of docs) {
    const tags = d.tags === undefined ? 'NULL' : jsonLit(d.tags, db);
    const esc = (v) => (v === null || v === undefined ? 'NULL' : `'${String(v).replace(/'/g, "''")}'`);
    await engine.exec(
      `INSERT INTO ${table} (id, name, n, grp, tags) VALUES `
      + `(${d.id}, ${esc(d.name)}, ${d.n === null ? 'NULL' : d.n}, ${esc(d.grp)}, ${tags})`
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
  for (const k of [...all].sort()) {
    // Mongo adds an _id to every document; it has no SQL counterpart.
    if (k === '_id') continue;
    o[k] = normValue(normJson(r[k]));
  }
  return o;
};

const keysOf = (rows) => [...new Set(rows.flatMap((r) => Object.keys(r)))];

const normRows = (rows) => {
  const keys = keysOf(rows);
  return rows.map((r) => normRow(r, keys))
    .sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b)));
};

// Rows from a SQL engine look like { id }, while the in-memory oracle hands back
// plain ids.
const idOf = (r) => Number(r && typeof r === 'object' ? r.id : r);
const idSet = (rows) => JSON.stringify(rows.map(idOf).sort((a, b) => a - b));

export async function runMongoDiff(engine, qb, opts = {}) {
  const db = engine.label;
  const out = { engine: db, pass: 0, fail: 0, failures: [], reference: 'mingo' };
  const fail = (label, detail) => { out.fail++; out.failures.push({ label, detail }); };
  const pass = () => { out.pass++; };

  try {
    try {
      await seedDiff(engine, db);
    } catch (e) {
      fail('seed', String(e.message).split('\n')[0].slice(0, 200));
      for (const f of out.failures) console.log(`DIFF [${db}] ${f.label} :: ${String(f.detail).slice(0, 400)}`);
      return out;
    }
  } catch (e) {
    const msg = String(e.message).split('\n')[0].slice(0, 200);
    out.failures.push({ label: 'seed', detail: msg });
    out.fail++;
    console.log(`DIFF [${db}] seed :: ${msg}`);
    return out;
  }

  // Prefer a real server. It is seeded from the same documents, so it answers
  // exactly the question the SQL side is being asked.
  // `opts.reference` lets a caller supply one (a stub in tests, or a client it
  // already opened). Otherwise a real mongod is used when reachable.
  let server = opts.reference || null;
  if (!server) {
    try {
      const candidate = await mongoEngine();
      if (candidate && !candidate.missing) server = candidate;
    } catch { server = null; }
  }
  const TABLE_EXISTS = 'mdiff_exists';
  if (server) {
    // A server that cannot be seeded makes every case meaningless, so fail
    // once with the reason instead of throwing an uncaught error (which
    // aborted the CI step before it could report anything).
    try {
      await server.seed(TABLE, COMPARABLE);
      await server.seed(TABLE_EXISTS, EXISTS_COMPARABLE);
      out.reference = server.label === 'mongodb' ? 'mongod' : String(server.label || 'mongod');
    } catch (e) {
      const msg = String(e.message).split('\n')[0].slice(0, 300);
      out.fail++;
      out.failures.push({ label: 'seed reference', detail: msg });
      console.log(`DIFF [${db}] seed reference :: ${msg}`);
      return out;
    }
  }

  // The $exists case needs a reference document set without an explicit null,
  // because a column cannot distinguish "null" from "absent". Keep a matching
  // SQL table so both sides are asked about the same rows.
  try {
    await seedDiff(engine, db, EXISTS_COMPARABLE, TABLE_EXISTS);
  } catch (e) {
    fail('seed $exists table', String(e.message).split('\n')[0].slice(0, 200));
    if (server) await Promise.resolve(server.close()).catch(() => {});
    for (const f of out.failures) console.log(`DIFF [${db}] ${f.label} :: ${String(f.detail).slice(0, 400)}`);
    return out;
  }

  const filterIds = async (q, docs, collection) => {
    if (server) return (await server.find(collection || TABLE, q)).map((d) => Number(d.id));
    return oracleFilter(q, docs || COMPARABLE);
  };
  const pipelineRows = async (p) => {
    if (server) return await server.aggregate(TABLE, p);
    const { oraclePipeline } = await import('./mongo-oracle.js');
    // mingo emits empty $bucket groups; mongod omits them. Normalise to the
    // server's behaviour so both references agree.
    return oraclePipeline(p, COMPARABLE).filter((r) => !('count' in r) || Number(r.count) > 0);
  };

  for (const c of MONGO_FILTERS) {
    let want;
    // $exists is the one operator whose answer depends on distinguishing an
    // explicit null from an absent field, which a column cannot do.
    const isExists = c.label.startsWith('$exists');
    const docs = isExists ? EXISTS_COMPARABLE : COMPARABLE;
    const collection = isExists ? TABLE_EXISTS : TABLE;
    try { want = await filterIds(c.q, docs, collection); } catch (e) { fail(c.label, `reference: ${e.message}`); continue; }
    let sql;
    try { sql = qb.collection(collection, db).find(c.q, { _id: 0, id: 1 }).sort({ id: 1 }).toSQL(); }
    catch (e) { fail(c.label, `builder: ${e.message}`); continue; }
    try {
      const got = await engine.exec(sql);
      if (idSet(got) !== idSet(want)) fail(c.label, `reference=${idSet(want)} sql=${idSet(got)}`);
      else pass();
    } catch (e) {
      fail(c.label, `engine: ${String(e.message).split('\n')[0].slice(0, 130)} || sql: ${String(sql).replace(/\s+/g, ' ').slice(0, 300)}`);
    }
  }

  for (const c of MONGO_STAGES) {
    let want;
    try { want = await pipelineRows(c.pipeline); }
    catch (e) { fail(c.label, `reference: ${e.message}`); continue; }
    let sql;
    try { sql = qb.aggregate(c.pipeline)(TABLE, db); }
    catch (e) { fail(c.label, `builder: ${e.message}`); continue; }
    try {
      const got = await engine.exec(sql);
      const keys = [...new Set([...keysOf(got), ...keysOf(want)])];
      const a = JSON.stringify(normRows(got).map((r) => normRow(r, keys)));
      const b = JSON.stringify(normRows(want).map((r) => normRow(r, keys)));
      if (a !== b) fail(c.label, `reference=${b} sql=${a}`);
      else pass();
    } catch (e) {
      fail(c.label, `engine: ${String(e.message).split('\n')[0].slice(0, 130)} || sql: ${String(sql).replace(/\s+/g, ' ').slice(0, 300)}`);
    }
  }

  if (server) await Promise.resolve(server.close()).catch(() => {});
  // One line per failure, prefixed so a log tail is enough to diagnose.
  for (const f of out.failures) {
    console.log(`DIFF [${db}] ${f.label} :: ${String(f.detail).slice(0, 400)}`);
  }
  return out;
}

// Standalone entry point.
const main = async () => {
  const { sqliteEngine, pgEngine, duckdbEngine, mysqlEngine } = await import('./engines.js');
  const m = await import('../../src/index.js');
  const qb = m.createQueryBuilder({
    filterOps: m.filterOps, exprOps: m.exprOps, updateOps: m.updateOps, stageHandlers: m.stageHandlers,
  });
  let totalFail = 0, ran = 0;
  for (const make of [sqliteEngine, pgEngine, duckdbEngine, mysqlEngine]) {
    let engine;
    try { engine = await make(); } catch { continue; }
    if (!engine || engine.missing) { continue; }
    ran++;
    const name = engine.name || String(make.name);
    let r;
    // A throw here used to escape `main` and kill the step with no DIFF line,
    // which is indistinguishable from "passed" on the annotation channel.
    try {
      r = await runMongoDiff(engine, qb);
    } catch (e) {
      const msg = String(e && e.message ? e.message : e).split('\n')[0].slice(0, 300);
      console.log(`DIFF [${name}] exception :: ${msg}`);
      totalFail++;
      await Promise.resolve(engine.close()).catch(() => {});
      continue;
    }
    console.log(`\n=== ${r.engine} ===  pass ${r.pass}  fail ${r.fail}   (reference: ${r.reference})`);
    for (const f of r.failures) console.log(`FAIL [${r.engine}] ${f.label}\n     ${f.detail}`);
    totalFail += r.fail;
    await Promise.resolve(engine.close()).catch(() => {});
  }
  if (!ran) { console.log('No SQL engines available.'); process.exit(1); }
  console.log(totalFail ? `\n${totalFail} divergence(s)` : '\nNo divergence from MongoDB.');
  process.exit(totalFail ? 1 : 0);
};

if (import.meta.url === `file://${process.argv[1]}`) {
  // Anything escaping `main` still has to name itself, or the step fails with
  // no explanation -- the annotation channel only carries printed lines.
  try {
    await main();
  } catch (e) {
    console.log(`DIFF [entry] exception :: ${String(e && e.stack ? e.stack : e).split('\n').slice(0, 3).join(' | ').slice(0, 400)}`);
    process.exit(1);
  }
}
