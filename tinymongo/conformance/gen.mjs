// Generates the committed conformance vectors by running the reference
// engine. Run after editing cases or the reference:
//     node tinymongo/conformance/gen.mjs
// then commit the regenerated *.json (see ../README.md for the schema).
import assert from 'node:assert/strict';
import { writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { runCase, stable } from './harness.mjs';

const here = dirname(fileURLToPath(import.meta.url));

// ---------------------------------------------------------------------------
// Fixtures — plain JSON only (no Dates, no RegExp, no functions: the zig
// engine only ever sees JSON bytes).
// ---------------------------------------------------------------------------

const users = [
    { _id: 1, name: 'Alice', age: 30, city: 'Delhi', email: 'a@x.com', tags: ['a', 'b'], user: { profile: { city: 'Paris' }, age: 28 }, scores: [85, 92, 70] },
    { _id: 2, name: 'Bob', age: 22, city: 'Chennai', tags: ['b'], user: { profile: { city: 'Berlin' }, age: 35 }, scores: [55, 61] },
    { _id: 3, name: 'Carol', age: 35, city: 'Delhi', phone: null, tags: ['a', 'b', 'c'], user: { profile: { city: 'Paris' } }, scores: [88, 91] },
    { _id: 4, name: 'Dan', age: 28, city: 'Mumbai', email: 'd@x.com', tags: [], user: { profile: { city: 'Tokyo' }, age: 40 }, scores: [45] },
    { _id: 5, name: 'Eve', age: 17, city: 'Chennai', tags: ['c'], user: { profile: { city: 'Delhi' } }, scores: [] },
];

const twelve = Array.from({ length: 12 }, (_, i) => ({ _id: i + 1, age: i + 1 }));

// ---------------------------------------------------------------------------
// Case definitions
// ---------------------------------------------------------------------------

const findCases = [
    { name: 'find/eq-literal', op: 'find', docs: users, args: { query: { age: 30 } } },
    { name: 'find/eq-nested-dot', op: 'find', docs: users, args: { query: { 'user.profile.city': 'Paris' } } },
    { name: 'find/gt-number', op: 'find', docs: users, args: { query: { age: { $gt: 25 } } } },
    { name: 'find/gte-lte-range', op: 'find', docs: users, args: { query: { age: { $gte: 20, $lte: 30 } } } },
    { name: 'find/lt-string', op: 'find', docs: users, args: { query: { name: { $lt: 'C' } } } },
    { name: 'find/ne', op: 'find', docs: users, args: { query: { age: { $ne: 30 } } } },
    { name: 'find/in-list', op: 'find', docs: users, args: { query: { _id: { $in: [1, 3] } } } },
    { name: 'find/nin-list', op: 'find', docs: users, args: { query: { _id: { $nin: [1, 3] } } } },
    { name: 'find/exists-true', op: 'find', docs: users, args: { query: { email: { $exists: true } } } },
    { name: 'find/exists-false', op: 'find', docs: users, args: { query: { email: { $exists: false } } } },
    { name: 'find/type-string', op: 'find', docs: users, args: { query: { name: { $type: 'string' } } } },
    { name: 'find/type-array', op: 'find', docs: users, args: { query: { tags: { $type: 'array' } } } },
    { name: 'find/type-null', op: 'find', docs: users, args: { query: { phone: { $type: 'null' } } } },
    { name: 'find/and-top', op: 'find', docs: users, args: { query: { $and: [{ age: { $gt: 20 } }, { city: 'Delhi' }] } } },
    { name: 'find/or-top', op: 'find', docs: users, args: { query: { $or: [{ age: { $lt: 18 } }, { city: 'Mumbai' }] } } },
    { name: 'find/nor-top', op: 'find', docs: users, args: { query: { $nor: [{ city: 'Delhi' }, { age: { $lt: 18 } }] } } },
    { name: 'find/not-field', op: 'find', docs: users, args: { query: { age: { $not: { $gt: 25 } } } } },
    { name: 'find/regex', op: 'find', docs: users, args: { query: { name: { $regex: '^A' } } } },
    { name: 'find/like-wildcard', op: 'find', docs: users, args: { query: { city: { $like: 'C%' } } } },
    { name: 'find/ilike-wildcard', op: 'find', docs: users, args: { query: { city: { $ilike: 'd%' } } } },
    { name: 'find/mod', op: 'find', docs: users, args: { query: { age: { $mod: [2, 0] } } } },
    { name: 'find/between', op: 'find', docs: users, args: { query: { age: { $between: [20, 30] } } } },
    { name: 'find/elem-match', op: 'find', docs: users, args: { query: { scores: { $elemMatch: { $gt: 80, $lt: 90 } } } } },
    { name: 'find/all', op: 'find', docs: users, args: { query: { tags: { $all: ['a', 'b'] } } } },
    { name: 'find/size', op: 'find', docs: users, args: { query: { tags: { $size: 2 } } } },
    { name: 'find/expr', op: 'find', docs: users, args: { query: { $expr: { $gt: ['$age', 25] } } } },
    { name: 'find/implicit-and', op: 'find', docs: users, args: { query: { city: 'Delhi', age: { $lt: 30 } } } },
    { name: 'find/sort-asc', op: 'find', docs: users, args: { query: {}, sort: { age: 1 } } },
    { name: 'find/sort-desc', op: 'find', docs: users, args: { query: {}, sort: { age: -1 } } },
    { name: 'find/sort-multi', op: 'find', docs: users, args: { query: {}, sort: { city: 1, age: -1 } } },
    { name: 'find/skip-limit', op: 'find', docs: users, args: { query: {}, skip: 1, limit: 2 } },
    { name: 'find/limit-zero', op: 'find', docs: users, args: { query: {}, limit: 0 } },
    { name: 'find/proj-inclusion', op: 'find', docs: users, args: { query: {}, projection: { name: 1, age: 1 } } },
    { name: 'find/proj-exclusion', op: 'find', docs: users, args: { query: {}, projection: { age: 0 } } },
    { name: 'find/proj-nested-inclusion', op: 'find', docs: users, args: { query: {}, projection: { 'user.profile.city': 1 } } },
    { name: 'find/proj-nested-exclusion', op: 'find', docs: users, args: { query: {}, projection: { 'user.age': 0 } } },
    { name: 'find/count-all', op: 'count', docs: users, args: {} },
    { name: 'find/count-filtered', op: 'count', docs: users, args: { query: { city: 'Delhi' } } },
    { name: 'find/distinct', op: 'distinct', docs: users, args: { field: 'city' } },
    { name: 'find/distinct-filtered', op: 'distinct', docs: users, args: { field: 'city', query: { age: { $gt: 25 } } } },
];

const updateCases = [
    { name: 'update/set-field', op: 'updateOne', docs: users, args: { query: { name: 'Alice' }, update: { $set: { age: 31 } } } },
    { name: 'update/set-nested', op: 'updateOne', docs: users, args: { query: { name: 'Bob' }, update: { $set: { 'user.profile.city': 'Pune' } } } },
    { name: 'update/unset', op: 'updateOne', docs: users, args: { query: { name: 'Alice' }, update: { $unset: { email: '' } } } },
    { name: 'update/inc', op: 'updateOne', docs: users, args: { query: { name: 'Bob' }, update: { $inc: { age: 1 } } } },
    { name: 'update/inc-missing', op: 'updateOne', docs: users, args: { query: { name: 'Eve' }, update: { $inc: { score: 5 } } } },
    { name: 'update/mul', op: 'updateOne', docs: users, args: { query: { name: 'Dan' }, update: { $mul: { age: 2 } } } },
    { name: 'update/min', op: 'updateOne', docs: users, args: { query: { name: 'Alice' }, update: { $min: { age: 25 } } } },
    { name: 'update/max', op: 'updateOne', docs: users, args: { query: { name: 'Eve' }, update: { $max: { age: 25 } } } },
    { name: 'update/push-plain', op: 'updateOne', docs: users, args: { query: { name: 'Dan' }, update: { $push: { tags: 'z' } } } },
    { name: 'update/push-each', op: 'updateOne', docs: users, args: { query: { name: 'Bob' }, update: { $push: { tags: { $each: ['x', 'y'] } } } } },
    {
        name: 'update/push-each-sort-slice', op: 'updateOne',
        docs: [{ _id: 1, nums: [3, 1] }],
        args: { query: {}, update: { $push: { nums: { $each: [9, 5], $sort: 1, $slice: 3 } } } },
    },
    {
        name: 'update/push-position', op: 'updateOne',
        docs: [{ _id: 1, tags: ['a', 'c'] }],
        args: { query: {}, update: { $push: { tags: { $each: ['b'], $position: 1 } } } },
    },
    { name: 'update/pull-value', op: 'updateOne', docs: users, args: { query: { name: 'Carol' }, update: { $pull: { tags: 'b' } } } },
    { name: 'update/pull-selector', op: 'updateOne', docs: users, args: { query: { name: 'Bob' }, update: { $pull: { scores: { $lt: 60 } } } } },
    { name: 'update/pullAll', op: 'updateOne', docs: users, args: { query: { name: 'Carol' }, update: { $pullAll: { tags: ['a', 'b'] } } } },
    { name: 'update/addToSet', op: 'updateOne', docs: users, args: { query: { name: 'Dan' }, update: { $addToSet: { tags: 'a' } } } },
    { name: 'update/addToSet-each', op: 'updateOne', docs: users, args: { query: { name: 'Alice' }, update: { $addToSet: { tags: { $each: ['a', 'd'] } } } } },
    { name: 'update/pop-last', op: 'updateOne', docs: users, args: { query: { name: 'Carol' }, update: { $pop: { tags: 1 } } } },
    { name: 'update/pop-first', op: 'updateOne', docs: users, args: { query: { name: 'Carol' }, update: { $pop: { tags: -1 } } } },
    { name: 'update/rename', op: 'updateOne', docs: users, args: { query: { name: 'Alice' }, update: { $rename: { email: 'mailbox' } } } },
    { name: 'update/setOnInsert-ignored', op: 'updateOne', docs: users, args: { query: { name: 'Alice' }, update: { $set: { age: 1 }, $setOnInsert: { b: 2 } } } },
    { name: 'update/upsert-set', op: 'updateOne', docs: [], strip_id: true, args: { query: { name: 'Nobody' }, update: { $set: { age: 1 } }, options: { upsert: true } } },
    { name: 'update/upsert-setOnInsert', op: 'updateOne', docs: [], strip_id: true, args: { query: { name: 'New' }, update: { $set: { a: 1 }, $setOnInsert: { b: 2 } }, options: { upsert: true } } },
    { name: 'update/updateMany', op: 'updateMany', docs: users, args: { query: { city: 'Delhi' }, update: { $set: { city: 'Pune' } } } },
    { name: 'update/delete-one', op: 'deleteOne', docs: users, args: { query: { city: 'Delhi' } } },
    { name: 'update/delete-many', op: 'deleteMany', docs: users, args: { query: { age: { $lt: 20 } } } },
    { name: 'update/replace-one', op: 'replaceOne', docs: users, args: { query: { name: 'Bob' }, replacement: { name: 'Bobby', age: 23 } } },
    { name: 'update/insert-one', op: 'insertOne', docs: [], strip_id: true, args: { doc: { name: 'New' } } },
    { name: 'update/insert-many', op: 'insertMany', docs: [], strip_id: true, args: { docs: [{ name: 'A' }, { name: 'B' }] } },
    { name: 'update/no-match', op: 'updateOne', docs: users, args: { query: { name: 'Zed' }, update: { $set: { age: 1 } } } },
];

const aggCases = [
    { name: 'agg/match', op: 'aggregate', docs: users, args: { pipeline: [{ $match: { age: { $gt: 25 } } }] } },
    { name: 'agg/project-inclusion', op: 'aggregate', docs: users, args: { pipeline: [{ $project: { name: 1, age: 1 } }] } },
    { name: 'agg/project-exclusion', op: 'aggregate', docs: users, args: { pipeline: [{ $project: { age: 0 } }] } },
    { name: 'agg/project-computed', op: 'aggregate', docs: users, args: { pipeline: [{ $project: { name: 1, plusOne: { $add: ['$age', 1] } } }] } },
    { name: 'agg/add-fields', op: 'aggregate', docs: users, args: { pipeline: [{ $addFields: { nextYear: { $add: ['$age', 1] } } }] } },
    { name: 'agg/unset', op: 'aggregate', docs: users, args: { pipeline: [{ $unset: 'email' }] } },
    { name: 'agg/group-sum', op: 'aggregate', docs: users, args: { pipeline: [{ $group: { _id: '$city', total: { $sum: '$age' } } }] } },
    { name: 'agg/group-avg-min-max', op: 'aggregate', docs: users, args: { pipeline: [{ $group: { _id: '$city', avg: { $avg: '$age' }, min: { $min: '$age' }, max: { $max: '$age' } } }] } },
    {
        name: 'agg/group-accumulators', op: 'aggregate',
        docs: [{ _id: 1, g: 'x', v: 1 }, { _id: 2, g: 'x', v: 2 }, { _id: 3, g: 'y', v: 5 }],
        args: {
            pipeline: [{
                $group: {
                    _id: '$g', sum: { $sum: '$v' }, first: { $first: '$v' },
                    last: { $last: '$v' }, vals: { $push: '$v' }, uniq: { $addToSet: '$v' },
                },
            }],
        },
    },
    { name: 'agg/group-id-null', op: 'aggregate', docs: users, args: { pipeline: [{ $group: { _id: null, n: { $sum: 1 } } }] } },
    { name: 'agg/sort-skip-limit', op: 'aggregate', docs: users, args: { pipeline: [{ $sort: { age: -1 } }, { $skip: 1 }, { $limit: 2 }] } },
    { name: 'agg/count-stage', op: 'aggregate', docs: users, args: { pipeline: [{ $match: {} }, { $count: 'total' }] } },
    {
        name: 'agg/unwind', op: 'aggregate',
        docs: [{ _id: 1, tags: ['a', 'b'] }, { _id: 2, tags: ['c'] }],
        args: { pipeline: [{ $unwind: '$tags' }] },
    },
    {
        name: 'agg/unwind-preserve', op: 'aggregate',
        docs: [{ _id: 1, tags: ['a'] }, { _id: 2, tags: [] }, { _id: 3 }],
        args: { pipeline: [{ $unwind: { path: '$tags', preserveNullAndEmptyArrays: true } }] },
    },
    {
        name: 'agg/unwind-index', op: 'aggregate',
        docs: [{ _id: 1, tags: ['a', 'b'] }],
        args: { pipeline: [{ $unwind: { path: '$tags', includeArrayIndex: 'i' } }] },
    },
    {
        name: 'agg/bucket', op: 'aggregate',
        docs: [{ _id: 1, age: 10 }, { _id: 2, age: 25 }, { _id: 3, age: 40 }, { _id: 4, age: 99 }],
        args: {
            pipeline: [{
                $bucket: {
                    groupBy: '$age', boundaries: [0, 18, 30, 120], default: 'other',
                    output: { n: { $sum: 1 } },
                },
            }],
        },
    },
    { name: 'agg/sort-by-count', op: 'aggregate', docs: users, args: { pipeline: [{ $sortByCount: '$city' }] } },
    { name: 'agg/project-boolean-expr', op: 'aggregate', docs: users, args: { pipeline: [{ $project: { city: 1, adult: { $gte: ['$age', 18] } } }] } },
];

// Cases where the reference engine and real MongoDB disagree. `expect` is
// what the JS reference does today; `mongo_expect` is what MongoDB (and
// therefore the zig tinymongo engine) must do. `issue` documents why.
const compatCases = [
    {
        name: 'compat/array-containment-eq', op: 'find',
        docs: [{ _id: 1, tags: ['x', 'y'] }, { _id: 2, tags: ['y'] }],
        args: { query: { tags: 'x' } },
        issue: 'equality does not match array elements; mongo matches {tags:"x"} against tags arrays containing "x"',
        expect_note: 'js: no match', mongo: [{ _id: 1, tags: ['x', 'y'] }],
    },
    {
        name: 'compat/type-bracketing-gt', op: 'find',
        docs: [{ _id: 1, a: '10' }, { _id: 2, a: 5 }, { _id: 3, a: 7 }],
        args: { query: { a: { $gt: 6 } } },
        issue: 'JS coerces "10" > 6 to true; mongo compares only within a type (string never matches number)',
        expect_note: 'js: [1,3]', mongo: [{ _id: 3, a: 7 }],
    },
    {
        name: 'compat/count-with-skip', op: 'find',
        docs: twelve, args: { query: {}, skip: 10, limit: 5, count: true },
        issue: 'early-exit count() returns skip+limit matches instead of the window size',
        expect_note: 'js: 12', mongo: [{ count: 2 }],
    },
    {
        name: 'compat/sort-null-asc', op: 'find',
        docs: [{ _id: 1, a: 2 }, { _id: 2, a: null }, { _id: 3, a: 1 }],
        args: { query: {}, sort: { a: 1 } },
        issue: 'reference sorts nulls last ascending; mongo sorts null first ascending (last descending)',
        expect_note: 'js: [3,1,2]', mongo: [{ _id: 2, a: null }, { _id: 3, a: 1 }, { _id: 1, a: 2 }],
    },
    {
        name: 'compat/pull-partial-doc', op: 'updateOne',
        docs: [{ _id: 1, arr: [{ x: 1, y: 2 }, { x: 1 }] }],
        args: { query: {}, update: { $pull: { arr: { x: 1 } } } },
        issue: 'reference runs a plain object $pull as a selector (removes both); mongo removes only exact document matches',
        expect_note: 'js: arr=[]', mongo: { result: { modifiedCount: 1, matchedCount: 1, acknowledged: true }, docs: [{ _id: 1, arr: [{ x: 1, y: 2 }] }] },
    },
    {
        name: 'compat/upsert-operator-query', op: 'updateOne',
        docs: [], strip_id: true,
        args: { query: { $and: [{ a: 1 }] }, update: { $set: { b: 2 } }, options: { upsert: true } },
        issue: 'reference spreads the raw query into the new doc ($and key leaks); mongo extracts equality fields (a:1). _id omitted: JS auto-int vs mongo ObjectId vs zig hex',
        expect_note: 'js: {$and:[{a:1}],b:2}', mongo: { result: { modifiedCount: 0, upsertedCount: 1, acknowledged: true }, docs: [{ a: 1, b: 2 }] },
    },
    {
        name: 'compat/project-literal-object', op: 'aggregate',
        docs: [{ _id: 1, c: 9 }],
        args: { pipeline: [{ $project: { x: { b: 1 } } }] },
        issue: 'reference throws on a literal object in $project; mongo evaluates it as {b:1} (or use $literal)',
        expect_note: 'js: throws', mongo: [{ _id: 1, x: { b: 1 } }],
    },
];

// ---------------------------------------------------------------------------
// Emit + sanity checks
// ---------------------------------------------------------------------------

function emit(file, rows) {
    const text = JSON.stringify(rows, null, 2) + '\n';
    writeFileSync(join(here, file), text);
    console.log(`${file}: ${rows.length} cases, ${text.length} bytes`);
}

function emitFind(file, cases) {
    const rows = cases.map(c => ({ name: c.name, op: c.op, docs: c.docs, args: c.args, expect: runCase(c) }));
    // Wiring sanity: a wrong harness call would silently produce [] here.
    const by = Object.fromEntries(rows.map(r => [r.name, r]));
    assert.equal(by['find/gt-number'].expect.length, 3, 'gt-number');
    assert.equal(by['find/eq-literal'].expect.length, 1, 'eq-literal');
    assert.equal(by['find/implicit-and'].expect.length, 0, 'implicit-and (empty result)');
    assert.equal(by['find/sort-asc'].expect[0]._id, 5, 'sort-asc first = Eve(17)');
    assert.equal(by['find/count-all'].expect, 5, 'count-all');
    assert.deepEqual(by['find/distinct'].expect.slice(0, 1), ['Delhi'], 'distinct first = Delhi');
    assert.equal(by['find/limit-zero'].expect.length, 0, 'limit-zero');
    emit(file, rows);
}

function emitUpdate(file, cases) {
    const rows = cases.map(c => {
        const { name, op, docs, args, strip_id, options } = c;
        const row = { name, op, docs, args };
        if (options) row.options = options;
        if (strip_id) row.strip_id = true;
        row.expect = runCase(c);
        return row;
    });
    const by = Object.fromEntries(rows.map(r => [r.name, r]));
    assert.equal(by['update/set-field'].expect.result.modifiedCount, 1, 'set-field modified');
    assert.equal(by['update/set-field'].expect.docs.find(d => d.name === 'Alice').age, 31, 'set-field age');
    assert.equal(by['update/updateMany'].expect.result.modifiedCount, 2, 'updateMany');
    assert.equal(by['update/delete-many'].expect.result.deletedCount, 1, 'delete-many');
    assert.equal(by['update/no-match'].expect.result.modifiedCount, 0, 'no-match');
    emit(file, rows);
}

function emitAgg(file, cases) {
    const rows = cases.map(c => ({ name: c.name, op: c.op, docs: c.docs, args: c.args, expect: runCase(c) }));
    const by = Object.fromEntries(rows.map(r => [r.name, r]));
    const gsum = by['agg/group-sum'].expect;
    assert.equal(gsum.length, 3, 'group-sum 3 cities');
    assert.equal(gsum.find(g => g._id === 'Delhi').total, 65, 'Delhi total 30+35');
    assert.equal(by['agg/count-stage'].expect[0].total, 5, 'count-stage');
    const bucket = by['agg/bucket'].expect;
    assert.equal(bucket.length, 3, 'bucket 3 buckets');
    assert.equal(bucket[2].n, 2, 'bucket [30,120) holds 40+99');
    emit(file, rows);
}

function emitCompat(file, cases) {
    const rows = cases.map(c => {
        const { name, op, docs, args, strip_id, issue, expect_note, mongo } = c;
        const row = { name, op, docs, args, issue };
        if (strip_id) row.strip_id = true;
        row.expect = runCase(c);
        row.expect_note = expect_note;
        row.mongo_expect = mongo;
        return row;
    });
    const by = Object.fromEntries(rows.map(r => [r.name, r]));
    assert.deepEqual(by['compat/count-with-skip'].expect, [{ count: 12 }], 'count-with-skip js=12');
    assert.deepEqual(by['compat/sort-null-asc'].expect.map(d => d._id), [3, 1, 2], 'nulls last in js');
    assert.ok(by['compat/project-literal-object'].expect.error, 'literal project throws in js');
    for (const r of rows) {
        assert.ok(r.issue && r.mongo_expect !== undefined, `${r.name}: needs issue + mongo_expect`);
        // The recorded js expectation must match a fresh run.
        assert.equal(stable(r.expect), stable(runCase(r)), `${r.name}: stale expect_note/expect`);
    }
    emit(file, rows);
}

emitFind('find.json', findCases);
emitUpdate('update.json', updateCases);
emitAgg('aggregate.json', aggCases);
emitCompat('mongo_compat.json', compatCases);
console.log('done');
