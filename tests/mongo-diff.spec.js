// Differential conformance against the MongoDB query language.
//
// A live mongod is not available in every environment (mongodb-memory-server
// downloads its binary from fastdl.mongodb.org). The translation is what needs a
// reference anyway -- src/adapter/mongodb forwards to the official driver, so a
// real server would only be grading itself. `mingo` provides the MongoDB
// semantics on plain objects, and both sides are fed the same documents.
import { runMongoDiff } from './real-db/mongo-diff.js';
import { sqliteEngine, pgEngine, duckdbEngine } from './real-db/engines.js';
import { createQueryBuilder, filterOps, exprOps, updateOps, stageHandlers } from '../src/index.js';
import { runStringTest } from './common.js';

const qb = createQueryBuilder({ filterOps, exprOps, updateOps, stageHandlers });

for (const make of [sqliteEngine, pgEngine, duckdbEngine]) {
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
