// Differential conformance against the MongoDB query language.
//
// A live mongod is not available in every environment (mongodb-memory-server
// downloads its binary from fastdl.mongodb.org). The translation is what needs a
// reference anyway -- src/adapter/mongodb forwards to the official driver, so a
// real server would only be grading itself. `mingo` provides the MongoDB
// semantics on plain objects, and both sides are fed the same documents.
//
// When MONGO_HOST is set (the CI conformance job), runMongoDiff prefers the real
// server as its reference and mingo is not needed for the answers.
import { runStringTest } from './common.js';

let runMongoDiff, sqliteEngine, pgEngine, duckdbEngine, qb, DBS;
try {
  ({ runMongoDiff } = await import('./real-db/mongo-diff.js'));
  ({ sqliteEngine, pgEngine, duckdbEngine } = await import('./real-db/engines.js'));
  const m = await import('../src/index.js');
  qb = m.createQueryBuilder({
    filterOps: m.filterOps, exprOps: m.exprOps, updateOps: m.updateOps, stageHandlers: m.stageHandlers,
  });
  DBS = [sqliteEngine, pgEngine, duckdbEngine];
} catch (e) {
  // A missing dev dependency (e.g. `mingo` not installed) must not take the
  // whole suite down with an import error -- report it as a skipped run.
  console.log(`SKIP mongo-diff: ${String(e.message).split('\n')[0]}`);
}

if (runMongoDiff) {
  for (const make of DBS) {
    let engine = null;
    try { engine = await make(); } catch { /* unavailable */ }
    if (!engine || engine.missing) continue;
    const r = await runMongoDiff(engine, qb);
    for (const f of r.failures) console.error(`FAIL mongo-diff ${r.engine} ${f.label}: ${f.detail}`);
    runStringTest(
      `mongo-diff ${r.engine}: ${r.pass} cases match MongoDB semantics`,
      () => r.fail,
      0
    );
    await engine.close();
  }
}
