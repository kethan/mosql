// The duckdb *dialect* is covered by tests/duckdb.spec.js (string output) and
// by the real-db conformance suite (rows from a raw DuckDB connection). What
// neither covers is the client transport: createSchemalessClient('duckdb'),
// which is the only way a user actually reaches it.
//
// Everything here is about that boundary -- the things a generic SQL adapter
// assumes and DuckDB does differently: no AUTOINCREMENT, a catalog exposed as
// table functions rather than sqlite_master/PRAGMA, and BIGINT aggregates.
import { createSchemalessClient } from '../src/client.js';
import { runTest } from './common.js';

const main = async () => {
  let client;
  try {
    client = await createSchemalessClient('duckdb');
  } catch (e) {
    console.log(`[duckdb.client] unavailable, skipping (${String(e.message).slice(0, 80)})`);
    return;
  }

  const users = client.db('main').collection('duckdb_client_users');

  await runTest('duckdb insertMany assigns ids via a sequence', async () => {
    const r = await users.insertMany([
      { name: 'Alice', age: 25, active: true, profile: { city: 'Paris' } },
      { name: 'Bob', age: 30, active: false, profile: { city: 'Rome' } },
      { name: 'Cara', age: 41, active: true, profile: { city: 'Paris' } },
    ]);
    return [{ n: r.insertedIds.length, ids: r.insertedIds.every((x) => x != null) }];
  }, [{ n: 3, ids: true }]);

  // BIGINT aggregates must arrive as JS numbers, or JSON.stringify breaks and
  // `$sum` results cannot be compared with === against small integers.
  await runTest('duckdb COUNT/SUM narrow BIGINT to number', async () => {
    const rows = await users.aggregate([
      { $match: { active: true } },
      { $group: { _id: '$profile.city', total: { $sum: '$age' }, n: { $sum: 1 } } },
      { $sort: { _id: 1 } },
    ]);
    return [{ ...rows[0], types: [typeof rows[0].total, typeof rows[0].n] }];
  }, [{ _id: 'Paris', total: 66, n: 2, types: ['number', 'number'] }]);

  await runTest('duckdb find honours sort/limit/projection', async () => {
    const cursor = await users.find({ age: { $gte: 26 } }, { _id: 0, name: 1, age: 1 });
    return await cursor.sort({ age: -1 }).limit(2).toArray();
  }, [{ name: 'Cara', age: 41 }, { name: 'Bob', age: 30 }]);

  await runTest('duckdb json path filter', async () => {
    const rows = await (await users.find({ 'profile.city': 'Paris' }, { _id: 0, name: 1 })).toArray();
    return rows.sort((a, b) => a.name.localeCompare(b.name));
  }, [{ name: 'Alice' }, { name: 'Cara' }]);

  // Without rowsChanged wired through, every write reports 0 changed.
  await runTest('duckdb updateOne reports matched/modified counts', async () => {
    const r = await users.updateOne({ name: 'Bob' }, { $set: { name: 'Bobby' }, $inc: { age: 1 } });
    const row = await users.findOne({ name: 'Bobby' }, { _id: 0, name: 1, age: 1 });
    return [{ matched: r.matchedCount, modified: r.modifiedCount, row }];
  }, [{ matched: 1, modified: 1, row: { name: 'Bobby', age: 31 } }]);

  await runTest('duckdb deleteOne reports deletedCount', async () => {
    const d = await users.deleteOne({ name: 'Cara' });
    return [{ deleted: d.deletedCount, remaining: await users.countDocuments({}) }];
  }, [{ deleted: 1, remaining: 2 }]);

  // DuckDB has no sqlite_master; these two go through duckdb_tables()/duckdb_columns().
  await runTest('duckdb lists collections and reports column types', async () => {
    const adapter = client.db('main').adapter;
    const tables = await adapter.listCollections();
    const schema = await adapter.getTableSchema('duckdb_client_users');
    return [{ listed: tables.includes('duckdb_client_users'), active: schema.columns.active, profile: schema.columns.profile }];
  }, [{ listed: true, active: 'BOOLEAN', profile: 'JSON' }]);

  await runTest('duckdb distinct', async () => {

    const d = await users.distinct('profile.city');
    // runTest normalizes each element as a row object, so wrap the scalars.
    return d.slice().sort().map((city) => ({ city }));
  }, [{ city: 'Paris' }, { city: 'Rome' }]);

  await runTest('duckdb close is clean', async () => {
    await client.close();
    return [{ ok: true }];
  }, [{ ok: true }]);
};

await main();
