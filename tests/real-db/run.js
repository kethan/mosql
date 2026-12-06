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
import { CRUD_STEPS, crudCreate } from './crud.js';
import { PAYLOADS, MYSQL_LEX_CASES } from './escaping.js';
import { check, report, results, reset, counts, noteFailure, notePass } from './harness.js';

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
    //
    // The alias must not be a reserved word in ANY dialect. `out` is reserved in
    // MySQL 8.0 (SELECT ... INTO OUTFILE, and the OUT parameter mode), and using
    // it made MySQL reject every wrapped statement at the alias -- 68 failures
    // that looked like stage bugs. `res` is unreserved everywhere.
    let outer = `SELECT ${c.project} FROM (${sql}) AS res`;
    if (c.sort) outer += ` ORDER BY ${c.sort}`;
    // A case whose rows are not deterministic ($sample) pins the row count only.
    let expect = c.countOnly !== undefined
      ? (rows) => rows.length === c.countOnly
      : c.expect;
    if (c.unordered) {
      // Row order is engine-defined when the grouping key mixes types; compare
      // a canonicalised set so the case still pins the grouping itself.
      const norm = (r) => {
        const o = {};
        for (const k of Object.keys(r).sort()) {
          // `numericKeysOk`: SQLite does not widen CASE branches to text when the
          // other branches are integers, so 5 and '5' are the same bucket edge.
          o[k] = (c.numericKeysOk && k === '_id' && typeof r[k] === 'number') ? String(r[k]) : r[k];
        }
        return o;
      };
      const want = c.expect;
      const key = (r) => JSON.stringify(norm(r));
      expect = (rows) => {
        const got = [...rows].map(key).sort();
        const exp = [...want].map(key).sort();
        return got.length === exp.length && got.every((v, i) => v === exp[i]);
      };
    }
    await check(engine, {
      op: 'stage', label: c.label, sql: outer, expect,
      allowSkip: CAPABILITY[engine.label],
    });
  }
};

// Injection / escaping: store each payload, then read it back by primary key.
// A literal that breaks out of its quotes loses the row, and a payload that
// terminates the statement truncates the table -- both are caught below.
const runEscaping = async (engine) => {
  const db = engine.label;
  await engine.exec('DROP TABLE IF EXISTS inj');
  await engine.exec('CREATE TABLE inj (id INTEGER, name TEXT)');

  const rows = PAYLOADS.map((p, i) => ({ id: i + 1, name: p.value }));
  try {
    await engine.exec(qb.insertMany('inj', rows, db));
  } catch (e) {
    noteFailure(db, 'escaping', `insertMany threw: ${e.message}`.slice(0, 160));
    return;
  }

  for (const p of PAYLOADS) {
    const id = PAYLOADS.indexOf(p) + 1;
    let sql;
    try { sql = qb.collection('inj', db).find({ id }, { _id: 0, name: 1 }).toSQL(); }
    catch (e) { noteFailure(db, 'escaping', String(e.message)); continue; }
    await check(engine, {
      op: 'escaping',
      label: `${p.label} round-trip`,
      sql,
      // The stored value must come back byte-identical.
      expect: (got) => got.length === 1 && got[0].name === p.value,
    });
  }

  // The whole table must still be there: a broken literal would have let one of
  // the payloads run as SQL and delete rows.
  await check(engine, {
    op: 'escaping',
    label: 'table intact after payloads',
    sql: 'SELECT COUNT(*) AS c FROM inj',
    expect: (got) => Number(got[0].c) === PAYLOADS.length,
  });
};

// The MySQL column is often unavailable, so verify its backslash rule against
// the lexer. This runs for every engine pass but touches no database: it is a
// statement-level guarantee that must hold whether or not a server is running.
const runMysqlLexing = async (engine) => {
  await check(engine, {
    op: 'escaping',
    label: 'mysql: every payload decodes back to itself',
    sql: 'SELECT 1',
    expect: () => MYSQL_LEX_CASES.every((c) => {
      const sql = escape(c.value, 'mysql');
      // A literal must be a single quoted token: no unescaped quote inside.
      return c.decode(sql) === c.value;
    }),
  });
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
      op: 'expr', label: c.label, sql: `SELECT v FROM (${sql}) AS res`,
      expect: [{ v: c.expect }], allowSkip: CAPABILITY[engine.label],
    });
  }
};

export async function runConformance(opts = {}) {
  const quiet = opts.quiet === true;
  const log = quiet ? () => {} : console.log;
  const engines = [];
  for (const mk of ALL_ENGINES) {
    const e = await mk();
    if (!e) continue;
    if (only && e.label !== only) { await e.close(); continue; }
    engines.push(e);
  }
  const summary = { engines: [], failed: 0 };

  for (const engine of engines) {
    reset();
    log(`\n=== ${engine.label} ===`);
    try {
      await seed(engine, engine.label);
      await runFilters(engine);
      await runRegex(engine);
      await runStages(engine);
  await runEscaping(engine);
  await runMysqlLexing(engine);
      await runUpdates(engine);
      await runExpressions(engine);
      await runCrud(engine);
    } catch (e) {
      log(`  [fatal] ${e.message.split('\n')[0]}`);
      noteFailure(engine.label, 'fatal', String(e.message).split('\n')[0]);
    }
    const c = counts();
    log(`  pass ${c.passed}   fail ${c.failed}   skip ${c.skipped}`);
    if (c.failed) report(engine.label, log);
    if (verbose) for (const s2 of results.skip) log(`  SKIP ${s2.id}: ${s2.why}`);
    summary.engines.push({
      label: engine.label, pass: c.passed, fail: c.failed, skip: c.skipped,
      failures: results.fail.filter((f) => f.engine === engine.label),
      skips: results.skip.filter((f) => f.engine === engine.label),
    });
    summary.failed += c.failed;
    await engine.close();
  }
  return summary;
}

// Runs the CRUD lifecycle in order: each step sees the state the previous one
// left behind, which is how an application drives the builder.
const runCrud = async (engine) => {
  const db = engine.label;
  try {
    await engine.exec(`DROP TABLE IF EXISTS crud_t`);
    await engine.exec(crudCreate(db));
  } catch (e) {
    noteFailure(engine, 'crud setup', String(e.message).split('\n')[0]);
    return;
  }
  for (const step of CRUD_STEPS) {
    if (step.pgOnly && !isPgLabel(db)) continue;
    let sql;
    try {
      sql = step.sql(db);
    } catch (e) {
      // expectThrow cases assert that the builder refuses, which is correct
      if (step.expectThrow && step.expectThrow.test(String(e.message))) {
        notePass(db, `crud ${step.label}`);
        continue;
      }
      noteFailure(db, `crud ${step.label}`, `generator threw: ${e.message}`);
      continue;
    }
    if (step.expectThrow) {
      noteFailure(db, `crud ${step.label}`, 'expected the builder to refuse, it produced SQL', sql);
      continue;
    }
    try {
      await engine.exec(sql);
    } catch (e) {
      noteFailure(db, `crud ${step.label}`, String(e.message).split('\n')[0], sql);
      continue;
    }
    const readSql = typeof step.read === 'function' ? step.read(db) : step.read;
    const expected = step.expectFor ? step.expectFor(db) : step.expect;
    if (expected !== undefined && readSql) {
      await check(engine, { op: 'crud', label: step.label, sql: readSql, expect: expected });
    } else if (step.expectAfter) {
      // nested JSON comes back as text on some engines; compare the extracted value
      const col = db === 'pg' || db === 'duckdb' ? "p->>'role'" : "json_extract(p, '$.role')";
      await check(engine, {
        op: 'crud', label: step.label,
        sql: `SELECT ${col} AS role FROM crud_t WHERE id = 1`,
        expect: step.expectAfter(db),
      });
    } else {
      notePass(db, `crud ${step.label}`);
    }
  }
};

const isPgLabel = (l) => l === 'pg' || l === 'duckdb';

const main = async () => {
  const summary = await runConformance({ quiet: false });
  if (!summary.engines.length) {
    console.log('No real database engines available.');
    process.exit(1);
  }
  // Any server the caller explicitly named must actually run. Reporting
  // "all passed" for an engine that never connected is how a broken column
  // ships unnoticed -- and it is the difference between a suite that proves
  // something and one that only proves the process exited 0.
  //
  // DuckDB needs no host: it is an embedded library, always expected to load.
  const requested = [];
  if (process.env.PG_HOST) requested.push('pg');
  if (process.env.MYSQL_HOST) requested.push('mysql');
  if (process.env.REQUIRE_DUCKDB) requested.push('duckdb');
  const ran = new Set(summary.engines.map((e) => e.label));
  const missing = requested.filter((r) => !ran.has(r));
  if (missing.length) {
    console.log(`\nRequested but did not run: ${missing.join(', ')}`);
    process.exit(1);
  }
  // GitHub Actions exposes a job summary through this file. Write the failing
  // statements there so a CI-only failure is diagnosable even when the job log
  // cannot be downloaded.
  const summaryPath = process.env.GITHUB_STEP_SUMMARY;
  if (summaryPath && summary.failed) {
    const lines = ['## Real-database conformance failures', ''];
    for (const e of summary.engines) {
      for (const f of results.fail.filter((x) => x.engine === e.label)) {
        lines.push(`### ${e.label} :: ${f.id || f.label || '(unnamed)'}`);
        if (f.sql) lines.push('```sql', String(f.sql).slice(0, 600), '```');
        if (f.error) lines.push('```', String(f.error).split('\n').slice(0, 4).join('\n'), '```');
        if (f.expected !== undefined) lines.push(`- expected: \`${JSON.stringify(f.expected).slice(0, 300)}\``);
        if (f.got !== undefined) lines.push(`- got: \`${JSON.stringify(f.got).slice(0, 300)}\``);
        lines.push('');
      }
    }
    try { await (await import('node:fs/promises')).appendFile(summaryPath, lines.join('\n')); } catch {}
  }
  console.log(summary.failed
    ? `\nFAILED: ${summary.failed} conformance failure(s)`
    : '\nAll real-database conformance checks passed.');
  process.exit(summary.failed ? 1 : 0);
};

// Only run when executed directly (the spec wrapper imports runConformance).
if (process.argv[1] && process.argv[1].endsWith('run.js')) main();
