// Full CRUD lifecycle against a real engine.
//
// Each step is executed in order against a scratch table and verified, so the
// suite covers the sequences an application actually performs rather than
// isolated statements: insert many -> read back -> update -> delete -> count.
import { createQueryBuilder, filterOps, exprOps, updateOps, stageHandlers } from '../../src/index.js';

const qb = createQueryBuilder({ filterOps, exprOps, updateOps, stageHandlers });

const TABLE = 'crud_t';

// pg and duckdb support `... RETURNING`, so the RETURNING insert adds a 4th row
// that the other engines never see. Expectations below branch on this instead
// of hard-coding 'pg'. Keep in sync with isPgLabel() in run.js.
const hasReturning = (db) => db === 'pg' || db === 'duckdb';

const create = (db) => {
  const t = db === 'pg' ? 'SERIAL PRIMARY KEY, name TEXT, n INTEGER, p JSONB'
    : db === 'duckdb' ? 'INTEGER PRIMARY KEY, name VARCHAR, n INTEGER, p JSON'
      : db === 'mysql' ? 'INTEGER PRIMARY KEY, name VARCHAR(64), n INTEGER, p JSON'
        : 'INTEGER PRIMARY KEY, name TEXT, n INTEGER, p TEXT';
  return `CREATE TABLE ${TABLE} (id ${t})`;
};

// Every step is { label, sql, read?, expect? }. `read` is run after `sql` and
// compared with `expect` when present.
export const CRUD_STEPS = [
  {
    label: 'insertMany',
    sql: (db) => {
      const rows = [
        { id: 1, name: 'Ada', n: 1, p: { role: 'admin' } },
        { id: 2, name: 'Bob', n: 2, p: { role: 'user' } },
        { id: 3, name: 'Cyd', n: 3, p: { role: 'user' } },
      ];
      return qb.insertMany(TABLE, rows, db);
    },
    read: (db) => qb.collection(TABLE, db).find({}, { _id: 0, id: 1 }).sort({ id: 1 }).toSQL(),
    expect: [{ id: 1 }, { id: 2 }, { id: 3 }],
  },
  {
    label: 'insertMany with RETURNING',
    pgOnly: true,
    sql: (db) => qb.insertMany(TABLE, [{ id: 4, name: 'Dee', n: 40, p: { role: 'user' } }], db, { returning: '*' }),
  },
  {
    label: 'findOne',
    sql: (db) => qb.collection(TABLE, db).findOne({ name: 'Ada' }, { _id: 0, id: 1, name: 1 }).toSQL(),
    expect: [{ id: 1, name: 'Ada' }],
  },
  {
    label: 'find with $gt',
    sql: (db) => qb.collection(TABLE, db).find({ n: { $gt: 1 } }, { _id: 0, id: 1 }).sort({ id: 1 }).toSQL(),
    // row 4 exists only on pg (its insert uses RETURNING)
    expectFor: (db) => (hasReturning(db) ? [{ id: 2 }, { id: 3 }, { id: 4 }] : [{ id: 2 }, { id: 3 }]),
  },
  {
    label: 'find with sort + limit',
    sql: (db) => qb.collection(TABLE, db).find({}, { _id: 0, id: 1 }).sort({ n: -1 }).limit(2).toSQL(),
    expectFor: (db) => (hasReturning(db) ? [{ id: 4 }, { id: 3 }] : [{ id: 3 }, { id: 2 }]),
  },
  {
    label: 'find with skip',
    sql: (db) => qb.collection(TABLE, db).find({}, { _id: 0, id: 1 }).sort({ id: 1 }).skip(2).toSQL(),
    expectFor: (db) => (hasReturning(db) ? [{ id: 3 }, { id: 4 }] : [{ id: 3 }]),
  },
  {
    label: 'update $set',
    sql: (db) => qb.updateMany(TABLE, { id: 2 }, { $set: { name: 'Bobby' } }, db),
    read: (db) => qb.collection(TABLE, db).find({ id: 2 }, { _id: 0, name: 1 }).toSQL(),
    expect: [{ name: 'Bobby' }],
  },
  {
    label: 'update $inc',
    sql: (db) => qb.updateMany(TABLE, { id: 2 }, { $inc: { n: 10 } }, db),
    read: (db) => qb.collection(TABLE, db).find({ id: 2 }, { _id: 0, n: 1 }).toSQL(),
    expect: [{ n: 12 }],
  },
  {
    label: 'update nested JSON (string value)',
    sql: (db) => qb.updateMany(TABLE, { id: 1 }, { $set: { 'p.role': 'owner' } }, db),
    read: (db) => (db === 'pg' || db === 'duckdb'
      ? qb.collection(TABLE, db).find({ id: 1 }, { _id: 0 }).toSQL()
      : qb.collection(TABLE, db).find({ id: 1 }, { _id: 0 }).toSQL()),
    expectAfter: (db) => [{ role: 'owner' }],
  },
  {
    label: 'update with RETURNING',
    pgOnly: true,
    sql: (db) => qb.updateMany(TABLE, { id: 2 }, { $set: { n: 20 } }, db, { returning: '*' }),
  },
  {
    label: 'deleteOne',
    // id 3 exists on every engine (the RETURNING insert above is pg-only)
    sql: (db) => qb.collection(TABLE, db).deleteOne({ id: 3 }),
    read: (db) => qb.collection(TABLE, db).find({}, { _id: 0, id: 1 }).sort({ id: 1 }).toSQL(),
    expectFor: (db) => (hasReturning(db) ? [{ id: 1 }, { id: 2 }, { id: 4 }] : [{ id: 1 }, { id: 2 }]),
  },
  {
    label: 'count after deleteOne',
    sql: (db) => qb.collection(TABLE, db).find({}).count().toSQL(),
    expectFor: (db) => [{ count: hasReturning(db) ? 3 : 2 }],
  },
  {
    label: 'deleteMany',
    sql: (db) => qb.deleteMany(TABLE, { id: { $gte: 2 } }, db),
    read: (db) => qb.collection(TABLE, db).find({}, { _id: 0, id: 1 }).sort({ id: 1 }).toSQL(),
    expect: [{ id: 1 }],
  },
  {
    label: 'count after deleteMany',
    sql: (db) => qb.collection(TABLE, db).find({}).count().toSQL(),
    expect: [{ count: 1 }],
  },
  {
    label: 'deleteMany() with no filter is refused',
    sql: (db) => qb.deleteMany(TABLE, {}, db),
    expectThrow: /allowDeleteAll|empty/i,
  },
];

export const crudCreate = create;
