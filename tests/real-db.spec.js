// Real-database conformance, wired into the normal `npm test` run.
//
// The heavy lifting lives in tests/real-db/ (engines + runner); this wrapper
// exposes it as a spec and registers one assertion per engine so failures show
// up in the suite's PASS/FAIL stream with a useful name.
//
// Engines start in-process, so this needs no Docker: SQLite via node:sqlite,
// PostgreSQL via pglite (Wasm), DuckDB via @duckdb/node-api. MySQL is skipped
// when its portable server binary cannot be downloaded; set MYSQL_HOST to run
// that column against a real server.
import { runConformance } from './real-db/run.js';
import { runStringTest } from './common.js';

// One blocking pass: start every engine, run the matrix, report per engine.
const summary = await runConformance({ quiet: true });

for (const engine of summary.engines) {
  runStringTest(
    `real-db ${engine.label}: ${engine.pass} conformance checks`,
    () => engine.fail,
    0
  );
}

if (!summary.engines.length) {
  runStringTest('real-db: at least one engine available', () => 'none', 'available');
}
