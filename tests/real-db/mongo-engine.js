// A real MongoDB column for the differential suite.
//
// The other engines take SQL strings, so this one accepts the *Mongo* query and
// answers it against a real server through the official driver. That keeps one
// shape for the runner: give it the query, get the rows.
//
// The comparison is deliberately end-to-end:
//
//   query ──> mosql translation ──> SQL ──> SQL engine ──┐
//     │                                                   ├─> same rows?
//     └──────────── official driver ──> mongod ───────────┘
//
// so a translation bug shows up as a difference between the two answers. This
// is NOT how the MongoDB *adapter* is tested -- that adapter forwards to the
// driver, so there is nothing to compare. Here mongod is the reference the SQL
// is measured against.
//
// Available when MONGO_HOST is set (the CI workflow's mongo:6.0 service does
// this) or MONGODB_URI points at a server. Without one the column is skipped,
// and skipped loudly: the runner records why.

const pick = (mod, name) => mod?.[name] ?? mod?.default?.[name];

export function mongoUri() {
  if (process.env.MONGODB_URI) return process.env.MONGODB_URI;
  const host = process.env.MONGO_HOST;
  if (!host) return null;
  const port = process.env.MONGO_PORT || 27017;
  const user = process.env.MONGO_USER;
  const pass = process.env.MONGO_PASSWORD;
  const auth = user && pass ? `${encodeURIComponent(user)}:${encodeURIComponent(pass)}@` : '';
  // Credentials live in the admin database for the CI service container.
  const opts = process.env.MONGO_AUTH_SOURCE ? `?authSource=${process.env.MONGO_AUTH_SOURCE}` : '';
  return `mongodb://${auth}${host}:${port}/${opts}`;
}

export async function mongoEngine() {
  const uri = mongoUri();
  if (!uri) return { missing: 'mongo', reason: 'set MONGO_HOST or MONGODB_URI to run the MongoDB column' };

  let mod;
  try {
    mod = await import('mongodb');
  } catch (e) {
    return { missing: 'mongo', reason: `mongodb driver unavailable: ${e.message}` };
  }

  const MongoClient = pick(mod, 'MongoClient');
  const client = new MongoClient(uri, { serverSelectionTimeoutMS: 5000 });
  try {
    await client.connect();
    await client.db('admin').command({ ping: 1 });
  } catch (e) {
    await client.close().catch(() => {});
    return { missing: 'mongo', reason: `cannot reach ${uri.replace(/\/\/[^@]*@/, '//***@')}: ${String(e.message).split('\n')[0].slice(0, 100)}` };
  }

  const dbName = process.env.MONGO_DB || 'mosql_conformance';
  const db = client.db(dbName);

  return {
    label: 'mongodb',
    kind: 'mongo',
    db,
    client,
    // Same three verbs the SQL adapters expose, so a caller can treat the
    // columns uniformly.
    async seed(collection, docs) {
      await db.collection(collection).drop().catch(() => {});
      if (docs.length) await db.collection(collection).insertMany(docs.map((d) => ({ ...d })));
    },
    async find(collection, query) {
      return await db.collection(collection).find(query).toArray();
    },
    async aggregate(collection, pipeline) {
      return await db.collection(collection).aggregate(pipeline).toArray();
    },
    async close() {
      await client.close().catch(() => {});
    },
  };
}
