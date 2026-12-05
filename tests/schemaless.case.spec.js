// Postgres folds an unquoted identifier to lower case, so a column created as
// `tstzrangeCol` is reported by information_schema as `tstzrangecol`. The
// schema map used to be keyed only by the reported spelling, so a caller
// looking up the camelCase name it had just created saw "missing" and issued
// ALTER TABLE ... ADD COLUMN, which fails with SQLSTATE 42701 "column ...
// already exists". Every migrate() re-attempted it.
//
// The same map also dropped any column whose name merely started with
// `created_`/`updated_`, so a user column named `created_by` was invisible.
import { createSchemalessAdapter } from '../src/schemaless.js';
import Database from 'better-sqlite3';
import { runTest } from './common.js';

const { adapter } = createSchemalessAdapter(new Database(':memory:'), 'sqlite');

const main = async () => {
  // A camelCase column must be found under the name it was created with.
  const mixed = adapter.collection('mixed_case', { schema: { tstzrangeCol: 'TEXT' } });
  mixed.schema = { tstzrangeCol: 'TEXT' };
  await mixed.insertOne({ tstzrangeCol: 'x' });

  await runTest('schema lookup finds a camelCase column', async () => {
    const s = await adapter.getTableSchema('mixed_case');
    return [{ hit: !!s.columns.tstzrangeCol, lower: s.columns.tstzrangecol }];
  }, [ { hit: true, lower: 'TEXT' } ]);

  // migrate() must not try to re-add a column that already exists.
  await runTest('migrate does not re-add an existing camelCase column', async () => {
    const c = adapter.collection('mixed_case2', { schema: { daterangeCol: 'TEXT' } });
    c.schema = { daterangeCol: 'TEXT' };
    await c.insertOne({ daterangeCol: 'v' });
    c.tableSchema = await adapter.getTableSchema('mixed_case2');
    let added = 0;
    const orig = adapter.execute;
    adapter.execute = async (sql) => {
      if (/ADD COLUMN/i.test(sql)) added++;
      return orig.call(adapter, sql);
    };
    await c.migrate({ daterangeCol: 'v2' });
    adapter.execute = orig;
    return [{ added }];
  }, [ { added: 0 } ]);

  // A user column with an ORM-ish prefix must still be reported.
  const pref = adapter.collection('prefixed');
  pref.schema = {};
  await pref.insertOne({ created_by: 'alice', updated_note: 'n' });

  await runTest('user columns are not filtered by ORM prefix', async () => {
    const s = await adapter.getTableSchema('prefixed');
    return [{ by: s.columns.created_by, note: s.columns.updated_note }];
  }, [ { by: 'TEXT', note: 'TEXT' } ]);

  // The real pg situation: information_schema reports the folded spelling, and
  // the camelCase name cannot be recovered from it. This drives the lookup
  // against a map that only has lower-case keys -- exactly what postgres
  // returns for `tstzrangeCol`.
  await runTest('migrate resolves a folded (postgres) column map', async () => {
    const c = adapter.collection('folded', { schema: { tstzrangeCol: 'TEXT', daterangeCol: 'TEXT' } });
    c.schema = { tstzrangeCol: 'TEXT', daterangeCol: 'TEXT' };
    await c.insertOne({ tstzrangeCol: 'seed', daterangeCol: 'seed' });
    // migrate() re-reads the schema itself, so the stub has to live on the
    // adapter. The map below holds ONLY folded keys -- what postgres returns
    // for columns created as `tstzrangeCol` / `daterangeCol`.
    const realGet = adapter.getTableSchema;
    adapter.getTableSchema = async (t) => (t === 'folded'
      ? { columns: { tstzrangecol: 'TEXT', daterangecol: 'TEXT' }, originalNames: {} }
      : realGet.call(adapter, t));
    let added = 0;
    const orig = adapter.execute;
    adapter.execute = async (sql) => { if (/ADD COLUMN/i.test(sql)) added++; return orig.call(adapter, sql); };
    try {
      await c.migrate({ tstzrangeCol: 'a', daterangeCol: 'b' });
    } finally {
      adapter.execute = orig;
      adapter.getTableSchema = realGet;
    }
    return [{ added }];
  }, [ { added: 0 } ]);

  // A camelCase spelling not in a folded map must still be added, or a real
  // migration would be silently skipped.
  await runTest('a genuinely new camelCase column is still added', async () => {
    const c = adapter.collection('folded2', { schema: { tstzrangeCol: 'TEXT' } });
    c.schema = { brandNewCol: 'TEXT' };
    await c.insertOne({ tstzrangecol: 'seed' });
    c.tableSchema = { columns: { tstzrangecol: 'TEXT' } };
    await c.migrate({ brandNewCol: 'v' });
    const s = await adapter.getTableSchema('folded2');
    // sqlite is case-preserving, so the column lands under its given spelling.
    return [{ present: !!s.columns.brandNewCol }];
  }, [ { present: true } ]);

  // The real timestamp columns are still hidden from the schema map.
  await runTest('adapter timestamp columns stay hidden', async () => {
    const s = await adapter.getTableSchema('prefixed');
    return [{ created_at: s.columns.created_at, updated_at: s.columns.updated_at }];
  }, [ { created_at: undefined, updated_at: undefined } ]);

  // Looking up a column that genuinely does not exist must still miss.
  await runTest('a genuinely absent column still misses', async () => {
    const s = await adapter.getTableSchema('mixed_case');
    return [{ absent: s.columns.nopeCol }];
  }, [ { absent: undefined } ]);
};

await main();
