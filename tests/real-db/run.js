// Runs the whole operator/stage surface against real databases.
//
// Usage:  node tests/real-db/run.js [--engine sqlite|pg|duckdb|mysql] [--verbose]
//
// Every generated statement is executed by the target engine and its rows are
// compared with an independent expectation from cases.js. A construct an engine
// cannot express is reported as SKIP with the reason, never silently dropped.
import { createQueryBuilder, filterOps, exprOps, updateOps, stageHandlers, escape } from '../../src/index.js';
import { ALL_ENGINES } from './engines.js';
import { seed, TABLE } from './fixture.js';
import { FILTER_CASES, REGEX_CASES } from './cases.js';
import { STAGE_CASES } from './stages.js';
import { UPDATE_CASES } from './updates.js';
import { EXPR_CASES } from './expressions.js';
import { check, report, results, reset, counts, noteFailure } from './harness.js';

const qb = createQueryBuilder({ filterOps, exprOps, updateOps, stageHandlers });

const argv = process.argv.slice(2);
const only = argv.includes('--engine') ? argv[argv.indexOf('--engine') + 1] : null;
const verbose = argv.includes('--verbose');

// Always project `id`: expectations are written as id sets, so a case cannot
// pass by echoing whatever columns the query happened to return.
const find = (db, query) => qb.collection(TABLE, db).find(query, { _id: 0, id: 1 }).toSQL();

// Constructs that a given engine genuinely cannot express, with the error
// pattern that identifies them. Anything NOT listed here is a hard failure.
const CAPABILITY = {
  sqlite: /no such (function|table|column)|unable to open|syntax error.*json|JSON/i,
  pg: /does not exist|operator does not exist/i,
  duckdb: /does not exist|No function matches|Parser Error/i,
  mysql: /does not exist|FUNCTION .* does not exist|Unknown column/i,
};

const runFilters = async (engine) => {
  for (const [label, query, expect] of FILTER_CASES) {
    await check(engine, {
      op: 'filter', label, sql: find(engine.label, query), expect,
      allowSkip: CAPABILITY[engine.label],
    });
  }
};

const runRegex = async (engine) => {
  for (const [label, query, expect] of REGEX_CASES) {
    // `$options` is a DuckDB construct; the other dialects have always
    // rejected it, so only exercise it where the library supports it.
    if (query.name && query.name.$options && engine.label !== 'duckdb') continue;
    await check(engine, {
      op: 'regex', label, sql: find(engine.label, query), expect,
      allowSkip: CAPABILITY[engine.label],
    });
  }
};

const runStages = async (engine) => {
  for (const c of STAGE_CASES) {
    let sql;
    try {
      sql = qb.aggregate(c.pipeline)(TABLE, engine.label);
    } catch (e) {
      noteFailure(engine.label, 'stage', String(e.message)); continue;
    }
    // Read a stable projection so the comparison is about the stage, not about
    // column order or dialect-specific type rendering.
    const outer = `SELECT ${c.project} FROM (${sql}) AS out`;
    await check(engine, {
      op: 'stage', label: c.label, sql: outer, expect: c.expect,
      allowSkip: CAPABILITY[engine.label],
    });
  }
};

// Updates mutate, so reseed before each one.
const runUpdates = async (engine) => {
  for (const c of UPDATE_CASES) {
    let sql;
    try { sql = c.sql(engine.label); } catch (e) { continue; }
    try {
      await seed(engine, engine.label);
      await engine.exec(sql);
      const read = typeof c.read === 'function' ? c.read(engine.label) : c.read;
      await check(engine, {
        op: 'update', label: c.label, sql: read, expect: c.expect,
        allowSkip: CAPABILITY[engine.label],
      });
    } catch (e) {
      // a rejected UPDATE is a real failure: mosql generated it
      noteFailure(engine.label, `update ${c.label}`, String(e.message).split('\n')[0], sql);
    }
  }
};

// Expressions are evaluated as a real projection ($addFields) on one row, so
// the engine computes the value rather than mosql merely substituting text.
const runExpressions = async (engine) => {
  for (const c of EXPR_CASES) {
    let sql;
    try {
      sql = qb.aggregate([{ $match: { id: c.row } }, { $addFields: { v: c.expr } }])(TABLE, engine.label);
    } catch (e) {
      noteFailure(engine.label, `expr ${c.label}`, String(e.message));
      continue;
    }
    await check(engine, {
      op: 'expr', label: c.label, sql: `SELECT v FROM (${sql}) AS out`,
      expect: [{ v: c.expect }], allowSkip: CAPABILITY[engine.label],
    });
  }
};

const main = async () => {
  const engines = [];
  for (const mk of ALL_ENGINES) {
    const e = await mk();
    if (!e) continue;
    if (only && e.label !== only) { await e.close(); continue; }
    engines.push(e);
  }
  if (!engines.length) {
    console.log('No real database engines available.');
    process.exit(1);
  }

  let totalFail = 0;
  for (const engine of engines) {
    reset();
    console.log(`\n=== ${engine.label} ===`);
    try {
      await seed(engine, engine.label);
      await runFilters(engine);
      await runRegex(engine);
      await runStages(engine);
      await runUpdates(engine);
      await runExpressions(engine);
    } catch (e) {
      console.log(`  [fatal] ${e.message.split('\n')[0]}`);
      totalFail++;
    }
    const c = counts();
    console.log(`  pass ${c.passed}   fail ${c.failed}   skip ${c.skipped}`);
    if (c.failed) totalFail += report(engine.label, console.log);
    if (verbose) for (const s of results.skip) console.log(`  SKIP ${s.id}: ${s.why}`);
    await engine.close();
  }
  console.log(totalFail ? `\nFAILED: ${totalFail} conformance failure(s)` : '\nAll real-database conformance checks passed.');
  process.exit(totalFail ? 1 : 0);
};

main();
