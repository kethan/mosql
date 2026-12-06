import assert from 'assert';
import { couch } from '../src/adapter/couch.js';

// Exercises the adapter against a real CouchDB-protocol server. `pouchdb-server
// --in-memory -p 5984` is the zero-install way to get one:
//
//   npx pouchdb-server --in-memory -p 5984 &
//   COUCH_URL=http://127.0.0.1:5984 node tests/couch.real.spec.js
//
// It skips (it does not fail) when no server is reachable, the same way the
// pg/mysql/mongodb specs behave, so `node tests/run-all.js` stays green on a
// machine with nothing installed.
const BASE = process.env.COUCH_URL || 'http://127.0.0.1:5984';
const DB = `mosql_couch_${process.pid}`;

const reachable = async () => {
  try {
    const r = await fetch(BASE, { signal: AbortSignal.timeout(1500) });
    return r.ok || r.status < 500;
  } catch {
    return false;
  }
};

const main = async () => {
  if (!(await reachable())) {
    console.log(`SKIP couch real server (none at ${BASE})`);
    return;
  }

  const db = couch({ url: BASE, db: DB }, 'users');
  const http = async (p, m = 'GET', b) => {
    const r = await fetch(`${BASE}/${DB}${p}`, {
      method: m,
      headers: { 'Content-Type': 'application/json' },
      body: b === undefined ? undefined : JSON.stringify(b),
    });
    return r.json().catch(() => ({}));
  };

  await http('', 'PUT');
  let pass = 0;
  const t = async (name, fn) => {
    await fn();
    pass++;
    console.log('PASS ' + name);
  };

  const seed = (n) => Array.from({ length: n }, (_, i) => ({ _id: `u${String(i).padStart(6, '0')}`, n: i }));

  try {
    await t('count over 3 pages is exact', async () => {
      await db.insertMany(seed(1500));
      // A single _find is capped by the server; this must be the true total.
      assert.strictEqual(await db.countDocuments({}), 1500);
    });

    await t('count with a filter across pages', async () => {
      assert.strictEqual(await db.countDocuments({ n: { $lt: 400 } }), 400);
    });

    await t('updateMany writes every document', async () => {
      await db.updateMany({ n: { $gte: 0 } }, { $set: { seen: true } });
      assert.strictEqual(await db.countDocuments({ seen: true }), 1500);
    });

    await t('updateMany does not skip rows it mutates', async () => {
      // Changes the value the selector tests, which is what slides a
      // skip-based cursor over documents.
      await db.updateMany({ n: { $gte: 0 } }, { $inc: { n: 10000 } });
      assert.strictEqual(await db.countDocuments({ n: { $gte: 10000 } }), 1500);
    });

    await t('sort / skip / limit compose', async () => {
      const got = await db.find({}).sort({ n: 1 }).skip(10).limit(3).exec();
      assert.deepStrictEqual(got.map((d) => d.n), [10010, 10011, 10012]);
    });

    await t('the collection field never leaks into results', async () => {
      const got = await db.find({}).limit(1).exec();
      assert.ok(!('col' in got[0]), 'discriminator leaked: ' + JSON.stringify(got[0]));
    });

    await t('$addToSet is structural', async () => {
      await db.updateOne({ n: 10001 }, { $addToSet: { tags: { x: 1, y: 2 } } });
      await db.updateOne({ n: 10001 }, { $addToSet: { tags: { y: 2, x: 1 } } });
      const d = await db.findOne({ n: 10001 });
      assert.strictEqual((d.tags || []).length, 1, 'a structurally equal member was added twice');
    });

    await t('aggregate $count is exact', async () => {
      const out = await db.aggregate([{ $count: 'total' }])();
      assert.deepStrictEqual(out, [{ total: 1500 }]);
    });

    await t('upsert creates the document', async () => {
      await db.updateOne({ email: 'x@y.z' }, { $set: { plan: 'pro' } }, { upsert: true });
      const d = await db.findOne({ email: 'x@y.z' });
      assert.strictEqual(d.plan, 'pro');
    });

    await t('findOne returns null on no match', async () => {
      assert.strictEqual(await db.findOne({ n: -1 }), null);
    });

    await t('deleteMany removes every document', async () => {
      await db.deleteMany({}, { allowDeleteAll: true });
      assert.strictEqual(await db.countDocuments({}), 0);
    });

    console.log(`\n${pass} passed (real couch protocol at ${BASE})`);
  } finally {
    await http('', 'DELETE');
  }
};

await main();
