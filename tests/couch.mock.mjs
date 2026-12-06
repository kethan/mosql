// A CouchDB stand-in that enforces the rules that broke the original adapter.
//
// It is not a CouchDB emulator: it implements exactly the surface the adapter
// uses (_find, _index, _bulk_docs) and, importantly, the *constraints*:
//   * `_rev` must match on update or the document is rejected with a conflict
//     reported inside a 200 response, the way CouchDB does it.
//   * `limit` is honoured, so a caller that sends 100000 over 200000 matching
//     documents silently loses half unless it pages.
//   * A `_find` never returns more than PAGE_LIMIT documents no matter what is
//     asked, which is the behaviour that makes single-shot reads wrong.
export const PAGE_LIMIT = 500;

const eq = (a, b) => {
  if (a === b) return true;
  if (!a || !b || typeof a !== 'object' || typeof b !== 'object') return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  if (Array.isArray(a)) return a.length === b.length && a.every((x, i) => eq(x, b[i]));
  const ka = Object.keys(a);
  return ka.length === Object.keys(b).length && ka.every((k) => eq(a[k], b[k]));
};

const match = (doc, sel) => Object.entries(sel || {}).every(([k, cond]) => {
  if (k === '$and') return cond.every((c) => match(doc, c));
  if (k === '$or') return cond.some((c) => match(doc, c));
  if (k === '$nor') return !cond.some((c) => match(doc, c));
  const cur = k.split('.').reduce((a, x) => a?.[x], doc);
  if (cond === null || typeof cond !== 'object' || Array.isArray(cond)) return eq(cur, cond);
  return Object.entries(cond).every(([op, v]) => {
    if (op === '$eq') return eq(cur, v);
    if (op === '$gt') return cur > v;
    if (op === '$gte') return cur >= v;
    if (op === '$lt') return cur < v;
    if (op === '$lte') return cur <= v;
    if (op === '$ne') return !eq(cur, v);
    if (op === '$in') return v.some((x) => eq(cur, x));
    if (op === '$exists') return (cur !== undefined) === !!v;
    if (op === '$regex') return typeof cur === 'string' && new RegExp(v).test(cur);
    if (op === '$not') return !Object.entries(v).every(([o2, v2]) => match({ v: cur }, { v: { [o2]: v2 } }));
    throw new Error('mock: unsupported operator ' + op);
  });
});

export const makeServer = () => {
  // _id -> { doc, rev }
  const store = new Map();
  let revSeq = 0;
  const stats = { findCalls: 0, bulkCalls: 0, conflicts: 0, rejected: 0 };

  const find = (body) => {
    stats.findCalls++;
    const sel = body.selector || {};
    let rows = [...store.values()]
      .filter((e) => match(e.doc, sel))
      .map((e) => e.doc);
    if (body.sort) {
      for (const s of [...body.sort].reverse()) {
        const [k, dir] = Object.entries(s)[0];
        rows.sort((a, b) => {
          const av = a[k];
          const bv = b[k];
          if (av === bv) return 0;
          const r = av > bv ? 1 : -1;
          return dir === 'desc' ? -r : r;
        });
      }
    }
    const skip = body.skip || 0;
    // The server's own ceiling, regardless of what was asked for.
    const limit = Math.min(body.limit ?? PAGE_LIMIT, PAGE_LIMIT);
    const start = body.bookmark ? Number(body.bookmark) : skip;
    const page = rows.slice(start, start + limit);
    const out = page.map((d) => structuredClone(d));
    // A real CouchDB returns a bookmark; this one is an index so paging is
    // observable and a paging bug shows up as duplicate or missing rows.
    const next = start + page.length;
    return {
      docs: out,
      bookmark: next < rows.length ? String(next) : undefined,
      total: rows.length,
    };
  };

  const bulkDocs = (docs) => {
    stats.bulkCalls++;
    return (docs || []).map((d) => {
      const prev = store.get(d._id);
      if (d._deleted) {
        if (prev && d._rev && prev.rev !== d._rev) {
          stats.conflicts++;
          stats.rejected++;
          return { _id: d._id, error: 'conflict', reason: 'Document update conflict.' };
        }
        store.delete(d._id);
        return { _id: d._id, ok: true };
      }
      if (prev && prev.rev !== d._rev) {
        stats.conflicts++;
        stats.rejected++;
        return { _id: d._id, error: 'conflict', reason: 'Document update conflict.' };
      }
      const rev = `1-${++revSeq}`;
      store.set(d._id, { doc: { ...d, _rev: rev }, rev });
      return { _id: d._id, ok: true, rev };
    });
  };

  const rpc = (p, b) => {
    if (p === '/_find') return find(b);
    if (p === '/_index') return { result: 'created' };
    if (p === '/_bulk_docs') return bulkDocs(b.docs);
    throw new Error('mock: unknown endpoint ' + p);
  };

  return {
    stats,
    rpc,
    store,
    seed(rows) {
      for (const r of rows) {
        const rev = `1-${++revSeq}`;
        store.set(r._id, { doc: { ...r, _rev: rev }, rev });
      }
      return this;
    },
    // patch a doc behind the adapter's back, to simulate a concurrent writer
    bumpRev(id, patch) {
      const e = store.get(id);
      const rev = `1-${++revSeq}`;
      store.set(id, { doc: { ...e.doc, ...patch, _rev: rev }, rev });
    },
  };
};

// The adapter takes a `fetch`-shaped target for CouchDB, or an object with
// `find`/`bulkDocs`/`createIndex` for PouchDB. This gives the CouchDB shape on
// top of the mock, so the real fetch path is what gets exercised.
export const makeTarget = (server) => ({
  url: 'http://mock',
  db: 'test',
  fetch: async (url, init) => {
    const p = url.replace(/^.*\/test/, '');
    const body = JSON.parse(init.body);
    const out = server.rpc(p, body);
    return { ok: true, status: 200, json: async () => out, statusText: 'OK' };
  },
});
