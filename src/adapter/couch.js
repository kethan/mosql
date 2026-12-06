// CouchDB / PouchDB adapter over Mango (`_find` + `_bulk_docs`).
//
// Deliberately thin: every read is a `_find`, every write a `_bulk_docs`, and
// nothing claims to support what Mango cannot express.
//
// Three correctness rules, because Mango has no cursor and no count endpoint:
//   * Reads page until the result is exhausted. A single `limit: 100000` looks
//     like a complete answer and is not -- that is how `updateMany` once
//     reported success after touching 100k of 2M documents.
//   * Updates and deletes page by `_id`, not by skip/bookmark. Mutating the
//     result set while walking it with a cursor skips documents.
//   * A write is checked. `_bulk_docs` reports per-document errors in a 200
//     response, so an unchecked call turns 409 conflicts into silence.

const PAGE = 500;

// Structural equality. `JSON.stringify` is not one: key order decides, so
// `{a:1,b:2}` never equals `{b:2,a:1}` and `$addToSet`/`$pull` misbehave.
const eq = (a, b) => {
  if (a === b) return true;
  if (!a || !b || typeof a !== 'object' || typeof b !== 'object') return a !== a && b !== b;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  if (Array.isArray(a)) return a.length === b.length && a.every((x, i) => eq(x, b[i]));
  const ka = Object.keys(a);
  const kb = Object.keys(b);
  return ka.length === kb.length && ka.every((k) => k in b && eq(a[k], b[k]));
};

const getP = (o, p) => p.split('.').reduce((a, k) => a?.[k], o);

const setP = (o, p, v) => {
  const ks = p.split('.');
  ks.slice(0, -1).reduce((a, k) => (a[k] = a[k] && typeof a[k] === 'object' ? a[k] : {}), o)[ks.at(-1)] = v;
};

const delP = (o, p) => {
  const ks = p.split('.');
  const t = ks.slice(0, -1).reduce((a, k) => a?.[k], o);
  if (t && typeof t === 'object') delete t[ks.at(-1)];
};

// Mango takes a plain string for $regex and has no $options. Neither CouchDB's
// Erlang regex nor JS RegExp understands an inline `(?i)`, so rewriting the
// flag produced patterns the server rejected. Fail loudly instead of quietly
// returning the wrong rows.
const norm = (q) => {
  if (!q || typeof q !== 'object') return {};
  const out = {};
  for (const [k, v] of Object.entries(q)) {
    if (k === '$and' || k === '$or' || k === '$nor') {
      out[k] = (Array.isArray(v) ? v : [v]).map(norm);
    } else if (v && typeof v === 'object' && !Array.isArray(v)) {
      const c = { ...v };
      if (c.$options) throw new Error('$options is not supported by CouchDB Mango; write the pattern explicitly');
      if (c.$not && typeof c.$not === 'object') c.$not = norm(c.$not);
      out[k] = c;
    } else out[k] = v;
  }
  return out;
};

const mutate = (doc, upd) => {
  const d = structuredClone(doc);
  // Replacement form: no `$` key means "this document becomes that".
  if (!Object.keys(upd).some((k) => k.startsWith('$'))) {
    return { ...upd, _id: d._id, _rev: d._rev, [field]: d[field] };
  }
  for (const [op, f] of Object.entries(upd)) {
    for (const [k, v] of Object.entries(f)) {
      const cur = getP(d, k);
      if (op === '$set') setP(d, k, v);
      else if (op === '$unset') delP(d, k);
      else if (op === '$inc') setP(d, k, (Number(cur) || 0) + Number(v));
      else if (op === '$mul') setP(d, k, (Number(cur) || 0) * Number(v));
      else if (op === '$min') setP(d, k, cur === undefined || v < cur ? v : cur);
      else if (op === '$max') setP(d, k, cur === undefined || v > cur ? v : cur);
      else if (op === '$rename' && cur !== undefined) {
        delP(d, k);
        setP(d, v, cur);
      } else if (op === '$push') setP(d, k, [...(Array.isArray(cur) ? cur : []), v]);
      else if (op === '$addToSet') {
        const arr = Array.isArray(cur) ? [...cur] : [];
        if (!arr.some((x) => eq(x, v))) arr.push(v);
        setP(d, k, arr);
      } else if (op === '$pull' && Array.isArray(cur)) {
        setP(d, k, cur.filter((x) => !eq(x, v)));
      }
    }
  }
  return d;
};

// btoa throws on any code point above U+00FF, so a password with an accent
// failed at construction time. Encode to bytes first -- with a loop, because
// `String.fromCharCode(...bytes)` hits the same argument limit that caps a
// 2M-row array.
const b64 = (s) => {
  const bytes = new TextEncoder().encode(s);
  if (typeof btoa !== 'function') return Buffer.from(bytes).toString('base64');
  let bin = '';
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin);
};

const parseProj = (p) => {
  if (!p) return {};
  if (typeof p === 'string') return { inc: p.split(/[\s,]+/).filter(Boolean) };
  if (Array.isArray(p)) return { inc: p };
  const inc = [];
  const exc = [];
  for (const [k, v] of Object.entries(p)) (v === 0 || v === false ? exc : inc).push(k);
  return { ...(inc.length ? { inc } : {}), ...(exc.length ? { exc } : {}) };
};

export const couch = (target, col, { field = 'col' } = {}) => {
  // CouchDB rejects any top-level member starting with `_` that is not one of
  // its own ("Bad special document member: _col"), so the collection
  // discriminator cannot be `_col`. It also cannot be a nested object, because
  // Mango indexes and sorts only on top-level fields. Hence a plain `col`.
  // Configurable because PouchDB permits `_col` and existing databases use it.
  if (field.startsWith('_')) {
    throw new Error(`collection field "${field}" is reserved by CouchDB; use a name without a leading underscore`);
  }
  const isPouch = typeof target?.find === 'function';
  const auth = target?.auth ? { Authorization: 'Basic ' + b64(`${target.auth.username}:${target.auth.password}`) } : {};
  const hdrs = { 'Content-Type': 'application/json', ...auth };

  const rpc = isPouch
    ? (p, b) => (p === '/_find' ? target.find(b) : p === '/_index' ? target.createIndex(b) : target.bulkDocs(b.docs))
    // `target.fetch` exists so the transport can be swapped in tests; without
    // it the global is used.
    : async (p, b) => {
        const f = target.fetch || fetch;
        const r = await f(`${target.url}/${target.db}${p}`, { method: 'POST', headers: hdrs, body: JSON.stringify(b) });
        const j = await r.json().catch(() => ({}));
        if (!r.ok) throw new Error(j.reason || r.statusText);
        return j;
      };

  const sel = (q) => ({ [field]: col, ...norm(q) });

  // `_bulk_docs` answers 200 with per-document failures, so every write checks.
  const bulk = async (docs) => {
    if (!docs.length) return 0;
    const res = await rpc('/_bulk_docs', { docs });
    const rows = Array.isArray(res) ? res : res.docs || [];
    const failed = rows.filter((r) => r && r.error);
    if (failed.length) {
      throw new Error(`write failed: ${failed[0].error}${failed[0].reason ? ` (${failed[0].reason})` : ''} — ${failed.length} of ${docs.length} rejected`);
    }
    return rows.length;
  };

  // Walk a selector by `_id`. Used by update/delete, where the result set
  // changes underneath us: skipping or bookmarking over a shrinking set drops
  // documents. `_id` is immutable, so a `$gt` cursor is stable.
  const eachId = async (selector, fn) => {
    let last;
    let seen = 0;
    for (;;) {
      const s = last ? { $and: [selector, { _id: { $gt: last } }] } : selector;
      const res = await rpc('/_find', { selector: s, limit: PAGE, sort: [{ _id: 'asc' }] });
      const docs = res.docs || [];
      if (!docs.length) return seen;
      // Advance the cursor *before* fn runs. `fn` deletes or rewrites these
      // documents, so afterwards the page is no longer evidence of where the
      // next one starts -- and a short page is not evidence of the end: after
      // deleting 500 of 1500 the next query legitimately returns fewer than
      // PAGE while one document still lies beyond the cursor. Only an empty
      // page proves exhaustion. (This is why "deleted 1500" left one behind.)
      last = docs[docs.length - 1]._id;
      await fn(docs);
      seen += docs.length;
    }
  };

  const idx = new Set();
  const sortSpec = async (sort) => {
    const entries = Object.entries(sort);
    const dir = (v) => (v === -1 || v === 'desc' ? 'desc' : 'asc');
    const fields = [field, ...entries.map(([k]) => k)];
    const key = fields.join('\u0000');
    if (!idx.has(key)) {
      idx.add(key);
      await rpc('/_index', { index: { fields } });
    }
    // The discriminator leads so the selector stays on the index.
    return [{ [field]: dir(entries[0]?.[1]) }, ...entries.map(([k, v]) => ({ [k]: dir(v) }))];
  };

  const makeFind = (q = {}, proj, isOne = 0) => {
    const s = { fields: proj, sort: null, skip: 0, limit: isOne ? 1 : Infinity, cnt: 0, dist: 0 };

    const exec = async () => {
      const { inc, exc } = parseProj(s.fields);
      const body = { selector: sel(q) };
      if (s.cnt) body.fields = ['_id'];
      else if (inc && !exc) body.fields = inc;
      if (s.sort) body.sort = await sortSpec(s.sort);

      // Page until the requested window is in hand. `want` is the number of
      // matching rows needed before slicing; for a count there is no window, so
      // the whole result set is walked.
      const want = s.cnt ? Infinity : s.skip + s.limit;
      const docs = [];
      let bookmark;
      let offset = 0;
      for (;;) {
        const n = want === Infinity ? PAGE : Math.min(PAGE, want - docs.length);
        if (n <= 0) break;
        const req = { ...body, limit: n };
        // Prefer the server bookmark; fall back to `skip` on engines that do not
        // return one (older PouchDB). Slower, still correct.
        if (bookmark !== undefined) req.bookmark = bookmark;
        else if (offset) req.skip = offset;
        const res = await rpc('/_find', req);
        const got = res.docs || [];
        for (const d of got) delete d[field];
        docs.push(...got);
        offset += got.length;
        if (got.length < n) break;
        // Same bookmark twice means the server cannot page; stop rather than
        // spin. Falling back to skip keeps the answer correct.
        if (res.bookmark !== undefined && res.bookmark !== bookmark) bookmark = res.bookmark;
        else bookmark = undefined;
      }

      const window = s.skip ? docs.slice(s.skip) : docs;
      const out = s.limit === Infinity ? window : window.slice(0, s.limit);
      if (s.cnt) return out.length;
      if (exc) for (const d of out) for (const k of exc) delP(d, k);
      if (s.dist) return [...new Map(out.map((d) => [JSON.stringify(d), d])).values()];
      return isOne ? (out[0] ?? null) : out;
    };

    const b = {
      select: (p) => ((s.fields = p), b),
      sort: (o) => ((s.sort = o), b),
      skip: (n) => ((s.skip = n), b),
      limit: (n) => ((s.limit = n), b),
      distinct: () => ((s.dist = 1), b),
      count: () => ((s.cnt = 1), b),
      exec,
      then: (ok, err) => exec().then(ok, err),
    };
    return b;
  };

  const replaceOrApply = (q, u) => {
    // Upsert base: equality fields only. Operators and nested conditions cannot
    // be turned into a document.
    const base = Object.fromEntries(Object.entries(q || {}).filter(([k, v]) => !k.startsWith('$') && (v === null || typeof v !== 'object')));
    return mutate({ ...base, [field]: col }, u);
  };

  const api = {
    find: (q, p) => makeFind(q, p, 0),
    findOne: (q, p) => makeFind(q, p, 1),
    countDocuments: (q) => makeFind(q).count().exec(),
    distinct: async (f, q = {}) => {
      const rows = await makeFind(q, [f]).exec();
      return [...new Set(rows.map((d) => getP(d, f)).filter((v) => v !== undefined))];
    },
    insertOne: (doc) => bulk([{ ...doc, [field]: col }]),
    insertMany: (docs) => bulk(docs.map((d) => ({ ...d, [field]: col }))),

    updateMany: async (q, u, { upsert } = {}, single) => {
      const selector = sel(q);
      if (single) {
        const res = await rpc('/_find', { selector, limit: 1 });
        const docs = res.docs || [];
        if (!docs.length) {
          if (!upsert) return { matchedCount: 0, modifiedCount: 0 };
          await bulk([replaceOrApply(q, u)]);
          return { matchedCount: 0, modifiedCount: 0, upsertedCount: 1 };
        }
        await bulk(docs.map((d) => mutate(d, u)));
        return { matchedCount: 1, modifiedCount: 1 };
      }
      const modified = await eachId(selector, (docs) => bulk(docs.map((d) => mutate(d, u))));
      if (upsert && !modified) {
        await bulk([replaceOrApply(q, u)]);
        return { matchedCount: 0, modifiedCount: 0, upsertedCount: 1 };
      }
      return { matchedCount: modified, modifiedCount: modified };
    },

    deleteMany: async (q, { allowDeleteAll } = {}, single) => {
      if (!Object.keys(q || {}).length && !allowDeleteAll) throw new Error('allowDeleteAll required');
      const selector = sel(q);
      const kill = (docs) => bulk(docs.map(({ _id, _rev }) => ({ _id, _rev, _deleted: true })));
      if (single) {
        const res = await rpc('/_find', { selector, limit: 1 });
        const docs = res.docs || [];
        if (!docs.length) return { deletedCount: 0 };
        await kill(docs);
        return { deletedCount: 1 };
      }
      return { deletedCount: await eachId(selector, kill) };
    },

    aggregate: (pipeline = []) => async () => {
      let q = {};
      let sort = null;
      let skip = 0;
      let limit = Infinity;
      let proj = null;
      let cntField = null;
      for (const stage of pipeline) {
        const [op, spec] = Object.entries(stage)[0] || [];
        if (op === '$match') q = Object.keys(q).length ? { $and: [q, spec] } : spec;
        else if (op === '$sort') sort = spec;
        else if (op === '$skip') skip = Number(spec);
        else if (op === '$limit') limit = Number(spec);
        else if (op === '$project') {
          if (Object.values(spec).some((v) => v !== 0 && v !== 1 && typeof v !== 'boolean')) {
            throw new Error('Computed $project expressions are not supported in CouchDB/PouchDB');
          }
          proj = spec;
        } else if (op === '$count') cntField = String(spec);
        else throw new Error(`Stage ${op} is not natively supported in CouchDB/PouchDB _find`);
      }
      if (cntField) {
        const n = await makeFind(q).skip(skip).limit(limit).count().exec();
        return [{ [cntField]: n }];
      }
      let chain = makeFind(q, proj);
      if (sort) chain = chain.sort(sort);
      if (skip) chain = chain.skip(skip);
      if (limit !== Infinity) chain = chain.limit(limit);
      return chain.exec();
    },
  };

  api.updateOne = (q, u, o) => api.updateMany(q, u, o, 1);
  api.deleteOne = (q, o) => api.deleteMany(q, o, 1);
  return api;
};
