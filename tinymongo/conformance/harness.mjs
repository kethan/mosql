// Shared harness: runs one conformance case against the reference engine
// and provides the comparison rules both engines must follow (see README).
import { collection } from '../ref/memory-db.mjs';

// Key-order-insensitive comparison of JSON values. Object key order is NOT
// significant; array order IS (generators emit arrays in engine order).
export const stable = (v) => {
    if (v === undefined) return 'null';
    if (Array.isArray(v)) return '[' + v.map(stable).join(',') + ']';
    if (v && typeof v === 'object') {
        return '{' + Object.keys(v).sort().map(k => JSON.stringify(k) + ':' + stable(v[k])).join(',') + '}';
    }
    return JSON.stringify(v);
};

const strip1 = (d) => {
    if (d && typeof d === 'object' && !Array.isArray(d)) {
        const { _id, ...rest } = d;
        return rest;
    }
    return d;
};

// strip_id cases: generated ids differ by design (JS auto-int, zig hex),
// so runners drop the top-level _id before comparing. Insert results
// (insertedId) are likewise engine-specific and are omitted by the
// caller; update/delete results are engine-neutral and always kept.
export const applyStrip = (c, out) => {
    if (!c.strip_id) return out;
    if (Array.isArray(out)) return out.map(strip1);
    if (out && typeof out === 'object' && out.docs) {
        return { ...out, docs: out.docs.map(strip1) };
    }
    return out;
};

// Execute one vector case. Output shapes:
//   find        -> [docs] | [{count:n}]        (count/distinct flags)
//   count       -> n
//   distinct    -> [values]
//   insert*     -> {docs} when strip_id, else {result, docs}
//   update*/delete*/replace* -> {result, docs}
//   aggregate   -> [docs]
// Any engine throw -> {error: message} (a valid, comparable outcome).
export function runCase(c) {
    const coll = collection('c', structuredClone(c.docs), c.options);
    try {
        const a = c.args || {};
        switch (c.op) {
            case 'find': {
                let fq = coll.find(a.query ?? {}, a.projection ?? null);
                if (a.sort) fq.sort(a.sort);
                if (a.skip) fq.skip(a.skip);
                if (a.limit != null) fq.limit(a.limit);
                if (a.count) fq.count();
                if (a.distinct) fq.distinct();
                return applyStrip(c, fq.toArray());
            }
            case 'count':
                return coll.countDocuments(a.query ?? {});
            case 'distinct':
                return coll.distinct(a.field, a.query ?? {});
            case 'insertOne': {
                const result = coll.insertOne(structuredClone(a.doc));
                return applyStrip(c, c.strip_id ? { docs: coll.getAll() } : { result, docs: coll.getAll() });
            }
            case 'insertMany': {
                const result = coll.insertMany(structuredClone(a.docs));
                return applyStrip(c, c.strip_id ? { docs: coll.getAll() } : { result, docs: coll.getAll() });
            }
            case 'updateOne':
            case 'updateMany':
            case 'replaceOne': {
                const upd = a.update ?? a.replacement;
                const result = coll[c.op](a.query, structuredClone(upd), a.options ?? {});
                return applyStrip(c, { result, docs: coll.getAll() });
            }
            case 'deleteOne':
            case 'deleteMany': {
                const result = coll[c.op](a.query);
                return applyStrip(c, { result, docs: coll.getAll() });
            }
            case 'aggregate':
                return coll.aggregate(a.pipeline);
            default:
                throw new Error(`unknown op ${c.op}`);
        }
    } catch (e) {
        return { error: String((e && e.message) || e) };
    }
}
