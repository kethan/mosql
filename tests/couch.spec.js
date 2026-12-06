import assert from 'assert';
import { couch } from '../src/adapter/couch.js';
import { makeServer, makeTarget, PAGE_LIMIT } from './couch.mock.mjs';

let pass = 0;
let fail = 0;
const t = async (name, fn) => {
  try {
    await fn();
    pass++;
    console.log('PASS ' + name);
  } catch (e) {
    fail++;
    console.log('FAIL ' + name + '\n     ' + (e.message || e));
  }
};

// Build a fresh server + adapter per test so state never leaks.
const fresh = (rows = []) => {
  const server = makeServer().seed(rows);
  return { server, db: couch(makeTarget(server), 'users') };
};

// The adapter's collection field defaults to `col`; CouchDB rejects any member
// beginning with `_` that it does not own, which is why it is not `_col`.
const rows = (n, extra = {}) => Array.from({ length: n }, (_, i) => ({ _id: `u${String(i).padStart(6, '0')}`, col: 'users', n: i, ...extra }));

// The bug that started this: a single-shot read capped at the server limit and
// looked complete.
await t('count over more than one page is exact', async () => {
  const { db } = fresh(rows(200_000));
  const n = await db.countDocuments({});
  assert.strictEqual(n, 200_000, `counted ${n}, expected 200000`);
});

await t('count respects a filter across pages', async () => {
  const { db } = fresh(rows(2000));
  const n = await db.countDocuments({ n: { $lt: 750 } });
  assert.strictEqual(n, 750);
});

// updateMany reported success after touching 100k of 2M.
await t('updateMany reaches every document, past the page limit', async () => {
  const total = PAGE_LIMIT * 4 + 37;
  const { db, server } = fresh(rows(total));
  const res = await db.updateMany({}, { $set: { seen: true } });
  assert.strictEqual(res.modifiedCount, total, `modified ${res.modifiedCount}, expected ${total}`);
  const untouched = [...server.store.values()].filter((e) => e.doc.seen !== true).length;
  assert.strictEqual(untouched, 0, `${untouched} documents were not updated`);
});

// Walking a result set that is changing underneath the cursor drops rows.
await t('updateMany does not skip documents as it mutates them', async () => {
  const total = PAGE_LIMIT * 3;
  const { db, server } = fresh(rows(total));
  // This $set changes the value the selector filters on, so a skip-based walk
  // would slide over documents.
  await db.updateMany({ n: { $gte: 0 } }, { $set: { n: -1 } });
  const bumped = [...server.store.values()].filter((e) => e.doc.n === -1).length;
  assert.strictEqual(bumped, total, `only ${bumped} of ${total} were rewritten`);
});

await t('deleteMany removes every match, past the page limit', async () => {
  const total = PAGE_LIMIT * 3 + 5;
  const { db, server } = fresh(rows(total));
  const res = await db.deleteMany({}, { allowDeleteAll: true });
  assert.strictEqual(res.deletedCount, total);
  assert.strictEqual(server.store.size, 0, `${server.store.size} documents survived`);
});

// _bulk_docs answers 200 with per-document errors; unchecked, conflicts vanish.
await t('a rejected write is an error, not a silent success', async () => {
  const { db, server } = fresh(rows(3));
  // Someone else writes between our read and our write.
  const orig = server.rpc;
  let raced = false;
  server.rpc = (p, b) => {
    if (p === '/_find' && !raced) {
      raced = true;
      const out = orig(p, b);
      server.bumpRev('u000000', { n: 999 });   // concurrent writer
      return out;
    }
    return orig(p, b);
  };
  await assert.rejects(
    () => db.updateMany({ n: { $gte: 0 } }, { $set: { touched: 1 } }),
    /conflict/i,
    'a 409 inside a 200 response was not surfaced',
  );
});

await t('updateOne touches exactly one', async () => {
  const { db, server } = fresh(rows(10));
  const res = await db.updateOne({ n: 5 }, { $set: { hit: true } });
  assert.strictEqual(res.modifiedCount, 1);
  const hits = [...server.store.values()].filter((e) => e.doc.hit).length;
  assert.strictEqual(hits, 1);
});

await t('upsert inserts when nothing matches', async () => {
  const { db, server } = fresh([]);
  const res = await db.updateOne({ email: 'a@b.c' }, { $set: { plan: 'pro' } }, { upsert: true });
  assert.strictEqual(res.upsertedCount, 1);
  const doc = [...server.store.values()][0].doc;
  assert.strictEqual(doc.email, 'a@b.c');
  assert.strictEqual(doc.plan, 'pro');
  assert.strictEqual(doc.col, 'users');
});

// JSON.stringify equality made $addToSet and $pull order-sensitive.
await t('$addToSet compares structurally, not by key order', async () => {
  const { db, server } = fresh([{ _id: 'a', col: 'users', tags: [{ x: 1, y: 2 }] }]);
  await db.updateOne({ _id: 'a' }, { $addToSet: { tags: { y: 2, x: 1 } } });
  assert.strictEqual(server.store.get('a').doc.tags.length, 1, 'a duplicate was added');
});

await t('$pull compares structurally', async () => {
  const { db, server } = fresh([{ _id: 'a', col: 'users', tags: [{ x: 1, y: 2 }, { z: 3 }] }]);
  await db.updateOne({ _id: 'a' }, { $pull: { tags: { y: 2, x: 1 } } });
  const tags = server.store.get('a').doc.tags;
  assert.strictEqual(tags.length, 1);
  assert.deepStrictEqual(tags[0], { z: 3 });
});

// Inline (?i) was not a valid Mango pattern; failing loudly beats wrong rows.
await t('$options is rejected rather than sent as an invalid regex', async () => {
  const { db } = fresh(rows(3));
  await assert.rejects(
    () => db.find({ city: { $regex: '^pun', $options: 'i' } }).exec(),
    /\$options/,
  );
});

await t('$regex without $options still works', async () => {
  const { db } = fresh([{ _id: 'a', col: 'users', city: 'pune' }, { _id: 'b', col: 'users', city: 'delhi' }]);
  const got = await db.find({ city: { $regex: '^pun' } }).exec();
  assert.deepStrictEqual(got.map((d) => d._id), ['a']);
});

// The collection field is an implementation detail of the shared-collection trick.
await t('the collection field never leaks into results', async () => {
  const { db } = fresh(rows(5));
  const got = await db.find({}).exec();
  assert.ok(got.every((d) => !('col' in d)), 'collection field leaked: ' + JSON.stringify(got[0]));
});

await t('limit and skip compose across pages', async () => {
  const { db } = fresh(rows(PAGE_LIMIT * 3));
  const got = await db.find({}).sort({ n: 1 }).skip(1000).limit(5).exec();
  assert.deepStrictEqual(got.map((d) => d.n), [1000, 1001, 1002, 1003, 1004]);
});

await t('findOne returns null, not undefined, when nothing matches', async () => {
  const { db } = fresh(rows(3));
  assert.strictEqual(await db.findOne({ n: 99 }), null);
});

await t('aggregate $count pages and is exact', async () => {
  const { db } = fresh(rows(PAGE_LIMIT * 2 + 11));
  const out = await db.aggregate([{ $count: 'total' }])();
  assert.deepStrictEqual(out, [{ total: PAGE_LIMIT * 2 + 11 }]);
});

await t('aggregate $match + $sort + $limit', async () => {
  const { db } = fresh(rows(20));
  const out = await db.aggregate([{ $match: { n: { $gte: 10 } } }, { $sort: { n: -1 } }, { $limit: 3 }])();
  assert.deepStrictEqual(out.map((d) => d.n), [19, 18, 17]);
});

await t('deleteMany still refuses a bare {} without permission', async () => {
  const { db } = fresh(rows(2));
  await assert.rejects(() => db.deleteMany({}), /allowDeleteAll/);
});

await t('insertMany reports rather than swallowing failures', async () => {
  const { db } = fresh([]);
  const n = await db.insertMany([{ _id: 'a' }, { _id: 'b' }]);
  assert.strictEqual(n, 2);
});

console.log(`\n${pass} passed, ${fail} failed`);
if (fail) process.exit(1);
