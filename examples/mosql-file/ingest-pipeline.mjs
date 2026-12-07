// Ingest CSV exports into a queryable collection, incrementally.
//
//   node examples/mosql-file/ingest-pipeline.mjs
//
// The pattern: a nightly export lands as CSV, you append it to an NDJSON
// collection, then query it with Mongo syntax. Because `insert` appends, the
// ingest is O(rows added) rather than O(rows already present) — re-running it
// 100 times costs 100 small writes, not 100 full rewrites.
//
// This is the case a spreadsheet and `jq` both handle badly:
//   * jq    can filter, but cannot update or append in place
//   * a CSR can filter, but cannot join across two files
//   * DuckDB can do both, but is 65 MB and needs installing

import { execFileSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, rmSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const BIN = process.env.MOSQL_FILE || 'mosql-file';
const dir = mkdtempSync(join(tmpdir(), 'mosql-ingest-'));

const run = (...args) => {
  try {
    return execFileSync(BIN, args, { encoding: 'utf8' }).trimEnd();
  } catch (err) {
    if (err.code === 'ENOENT') {
      console.error(`mosql-file not found (${BIN}) — see examples/mosql-file.mjs`);
      process.exit(1);
    }
    throw new Error(err.stderr || err.message);
  }
};

const step = (n, msg) => console.log(`\n${n}. ${msg}`);

try {
  // ---- 1. two "nightly exports" -------------------------------------
  step(1, 'two CSV exports arrive from different systems');
  const jan = join(dir, 'orders-2026-01.csv');
  const feb = join(dir, 'orders-2026-02.csv');
  writeFileSync(jan, [
    'order_id,customer,total,status',
    'o1,acme,120,paid',
    'o2,globex,80,paid',
    'o3,acme,15,refunded',
  ].join('\n'));
  writeFileSync(feb, [
    'order_id,customer,total,status',
    'o4,acme,200,paid',
    'o5,initech,50,pending',
  ].join('\n'));
  console.log(`   ${jan.split('/').pop()}: 3 rows, ${feb.split('/').pop()}: 2 rows`);

  // ---- 2. normalise into one collection -----------------------------
  // Read each export as documents and append them to a single NDJSON
  // collection. `--out ndjson` makes the CLI emit one document per line,
  // which is exactly the shape the collection stores.
  step(2, 'normalise both into one NDJSON collection');
  const db = join(dir, 'reporting');
  for (const csv of [jan, feb]) {
    const docs = JSON.parse(run(csv, 'find', '{}', '--out', 'json'));
    run('--db', db, 'orders', 'insert', JSON.stringify(docs));
    console.log(`   appended ${docs.length} docs from ${csv.split('/').pop()}`);
  }
  console.log('   total ->', run('--db', db, 'orders', 'count', '{}'));

  // ---- 3. the file is inspectable -----------------------------------
  step(3, 'the "database" is a file you can read, diff and commit');
  const file = join(db, 'orders.ndjson');
  console.log('   first line:', readFileSync(file, 'utf8').split('\n')[0]);

  // ---- 4. aggressive, with Mongo syntax ------------------------------
  step(4, 'revenue by customer, paid only');
  console.log(run('--db', db, 'orders', 'aggregate', JSON.stringify([
    { $match: { status: 'paid' } },
    { $group: { _id: '$customer', orders: { $sum: 1 }, revenue: { $sum: '$total' } } },
    { $sort: { revenue: -1 } },
  ])));

  // ---- 5. incremental update, not a re-import -----------------------
  step(5, 'mark a batch as shipped (an in-place mutation)');
  console.log(run('--db', db, 'orders', 'update',
    '{"status":"paid"}', '{"$set":{"shipped":true}}'));

  // ---- 6. join against a second collection --------------------------
  step(6, 'join to a customers collection with $lookup');
  run('--db', db, 'customers', 'insert', JSON.stringify([
    { _id: 'acme', tier: 'gold' },
    { _id: 'globex', tier: 'silver' },
    { _id: 'initech', tier: 'new' },
  ]));
  console.log(run('--db', db, 'orders', 'aggregate', JSON.stringify([
    { $lookup: { from: 'customers', localField: 'customer', foreignField: '_id', as: 'c' } },
    { $match: { 'c.0.tier': 'gold' } },
    { $group: { _id: '$c.0.tier', orders: { $sum: 1 }, revenue: { $sum: '$total' } } },
  ])));

  // ---- 7. hand a filtered slice to anything else --------------------
  step(7, 'export a filtered slice for another tool');
  const out = join(dir, 'gold.csv');
  run('--db', db, 'orders', 'find', '{"customer":"acme","status":"paid"}', '--write', out);
  console.log('   wrote', out);
  console.log(readFileSync(out, 'utf8').trimEnd().split('\n').map((l) => '   ' + l).join('\n'));
} finally {
  rmSync(dir, { recursive: true, force: true });
}
