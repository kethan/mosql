import assert from 'assert';
let bunTest;
try { bunTest = await import('bun:test'); } catch { }

// Thrown by a test body when a backend (pg/mysql/mongodb) is unavailable,
// so specs can be written once for every backend and degrade gracefully.
export class SkipError extends Error {
  constructor(reason) { super(reason || 'backend unavailable'); this.name = 'SkipError'; }
}

let skipCount = 0;
export const getSkipCount = () => skipCount;
export const resetSkipCount = () => { skipCount = 0; };

/// Backends that actually executed at least one assertion.
///
/// Test titles are `<suite>/<backend> ...` (see the unified specs), so the
/// backend is recoverable from the title of any test that passed. A backend
/// that only ever appeared in a SKIP is absent -- which is the whole point:
/// `run-all.js` fails when a backend CI provisioned never ran.
const seenBackends = new Set();
const BACKEND_NAMES = ['pg', 'mysql', 'mongodb', 'sqlite', 'duckdb', 'memory', 'pglite'];
export const getSeenBackends = () => seenBackends;
const recordBackend = (title) => {
  // Two title shapes are in use: `<suite>/<backend> ...` (the /unified\` and
  // /runtime\` families) and `<Suite> <backend> ...` (QB, Unified).
  const slash = /^[^/]*\/([a-z]+)[/ ]/.exec(title) || /^[^/]*\/([a-z]+)$/.exec(title);
  if (slash && BACKEND_NAMES.includes(slash[1])) {
    seenBackends.add(slash[1]);
    return;
  }
  for (const word of title.split(/[^a-z]+/)) {
    if (BACKEND_NAMES.includes(word)) {
      seenBackends.add(word);
      return;
    }
  }
};

export const eq = (a, b, keys, ctor) => a === b || (
  a && b && (ctor = a.constructor) === b.constructor
    ? ctor === Array ? a.length === b.length && a.every((val, idx) => eq(val, b[idx]))
      : ctor === Object && (keys = Object.keys(a)).length === Object.keys(b).length && keys.every((k) => k in b && eq(a[k], b[k]))
    : (a !== a && b !== b)
);

export const normalizeRows = (rows) => rows.map((r) => {
  const obj = {};
  for (const [k, v] of Object.entries(r)) {
    if (typeof v === 'string' && /^-?\d+(\.\d+)?$/.test(v)) obj[k] = parseFloat(v);
    else obj[k] = typeof v === 'number' ? Math.round(v * 1000) / 1000 : v;
  }
  return obj;
});

export const runTest = async (title, exec, expected) => {
  if (bunTest?.test) {
    bunTest.test(title, async () => {
      let actual;
      try {
        actual = normalizeRows(await exec());
      } catch (e) {
        if (e instanceof SkipError) { console.log(`SKIP ${title} (${e.message})`); return; }
        throw e;
      }
      assert.deepStrictEqual(actual, expected);
    });
    return;
  }
  let actual;
  try {
    actual = normalizeRows(await exec());
  } catch (e) {
    if (e instanceof SkipError) { skipCount++; console.log(`SKIP ${title} (${e.message})`); return; }
    throw e;
  }
  assert.deepStrictEqual(actual, expected);
  recordBackend(title);
  console.log('PASS ' + title);
};

export const runStringTest = (title, exec, expected) => {
  if (bunTest?.test) {
    bunTest.test(title, async () => {
      let actual;
      try {
        actual = exec();
      } catch (e) {
        if (e instanceof SkipError) { console.log(`SKIP ${title} (${e.message})`); return; }
        throw e;
      }
      if (expected instanceof RegExp) assert.match(actual, expected);
      else assert.strictEqual(actual, expected);
    });
    return;
  }
  let actual;
  try {
    actual = exec();
  } catch (e) {
    if (e instanceof SkipError) { skipCount++; console.log(`SKIP ${title} (${e.message})`); return; }
    throw e;
  }
  if (expected instanceof RegExp) assert.match(actual, expected);
  else assert.strictEqual(actual, expected);
  recordBackend(title);
  console.log(`PASS ${title}`);
};