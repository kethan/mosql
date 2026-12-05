// Conformance harness: run every SQL form mosql can emit against a REAL
// database and compare the rows it returns with the rows the same operation
// produces in the in-memory reference engine.
//
// The point is not that the SQL parses (string tests already cover that) but
// that the generated SQL means the same thing. The in-memory engine is the
// semantic oracle: it implements the same operator set on plain JS objects.
//
// Each case is:
//   { op, label, filter?, expr?, stage?, update?, setup?, docs?, expect? }
//
// and produces one of:
//   PASS   rows match the oracle
//   FAIL   rows differ, or the engine rejected SQL the generator produced
//   SKIP   this engine legitimately cannot express the construct
//          (e.g. $size on a non-JSON column) — recorded, never silent
import { eq } from '../common.js';

let passed = 0, failed = 0, skipped = 0;
export const results = { pass: [], fail: [], skip: [] };
export const reset = () => { passed = failed = skipped = 0; results.pass = []; results.fail = []; results.skip = []; };
export const counts = () => ({ passed, failed, skipped });

// Engines disagree about return types for the same value: DuckDB hands back
// BigInt for COUNT, and pglite returns NUMERIC as a decimal *string*. Normalise
// both so a case compares values, not driver quirks.
const coerce = (v) => {
  if (typeof v === 'bigint') return Number(v);
  if (typeof v === 'number') return Number.isInteger(v) ? v : Math.round(v * 1e6) / 1e6;
  // Engines differ on how they surface exact numerics. pglite returns DECIMAL
  // and the result of CEIL/FLOOR/EXTRACT as strings ('3', '2021') while still
  // returning float8 as a number; DuckDB returns BigInt for COUNT. Coerce a
  // numeric-looking string to a number so a case compares SQL semantics rather
  // than the driver's choice of JS type. Integer strings stay exact.
  if (typeof v === 'string' && /^-?\d+(\.\d+)?$/.test(v)) {
    const n = Number(v);
    if (Number.isFinite(n)) return Number.isInteger(n) ? n : Math.round(n * 1e6) / 1e6;
  }
  // SQLite has no boolean type and returns 1/0 where the statement means
  // TRUE/FALSE. Coerce only in a boolean context (see expectBool below) so
  // genuine numeric results are untouched.
  if (v === null || v === undefined) return null;
  return v;
};

// SQLite stores booleans as 1/0 and pglite may hand back 't'/'f'; normalise
// those to real booleans before comparing so a case can say `expect: true`.
const asBool = (v) => v === true || v === 1 || v === 't' || v === 'true' ? true
  : v === false || v === 0 || v === 'f' || v === 'false' ? false : v;

// DuckDB hands back DECIMAL columns as { width, scale, value } rather than a
// JS number; decode to the numeric value the SQL expression denotes.
const fromDecimal = (v) => (v && typeof v === 'object' && typeof v.scale === 'number' && 'value' in v
  ? Number(v.value) / Math.pow(10, v.scale) : v);

const norm = (rows) => rows.map((r) => {
  const o = {};
  for (const [k, v] of Object.entries(r)) o[k] = asBool(coerce(fromDecimal(v)));
  return o;
}).sort((a, b) => (JSON.stringify(a) < JSON.stringify(b) ? -1 : 1));

const key = (op, label) => `${op} ${label}`;

/**
 * Compare one generated statement's real rows against expected rows.
 * `expect` may be a value, a predicate, or a list of rows.
 */
export async function check(engine, { op, label, sql, expect, allowSkip }) {
  const id = key(op, label);
  let got;
  try {
    got = norm(await engine.exec(sql));
  } catch (e) {
    const msg = String(e?.message || e).split('\n')[0];
    // A construct the engine genuinely does not support is a skip, provided
    // the case declared that possibility; anything else is a hard failure
    // because mosql emitted SQL the target cannot run.
    if (allowSkip && allowSkip.test(msg)) {
      skipped++; results.skip.push({ engine: engine.label, id, sql, why: msg });
      return 'skip';
    }
    failed++;
    results.fail.push({ engine: engine.label, id, sql, error: msg });
    return 'fail';
  }

  const matches = typeof expect === 'function' ? expect(got) : eq(norm(expect), got);
  if (matches) {
    passed++; results.pass.push({ engine: engine.label, id });
    return 'pass';
  }
  failed++;
  results.fail.push({ engine: engine.label, id, sql, expected: expect, got });
  return 'fail';
}

// Record a failure found outside check() (e.g. the dialect rejected the SQL
// before it could be compared).
export function noteFailure(engine, id, error, sql = '') {
  failed++; results.fail.push({ engine, id, sql, error });
}

// BigInt (DuckDB COUNT) and undefined both blow up JSON.stringify in the
// failure report; render them as plain values instead of crashing the run.
const show = (v) => JSON.stringify(v, (_, x) => typeof x === 'bigint' ? Number(x) : x);

export function report(engine, log = console.log) {
  const f = results.fail.filter((x) => x.engine === engine);
  for (const x of f.slice(0, 40)) {
    log(`FAIL [${engine}] ${x.id}`);
    log(`     sql: ${x.sql}`);
    if (x.error) log(`     err: ${x.error}`);
    else log(`     expected: ${show(x.expected)}\n     got:      ${show(x.got)}`);
  }
  if (f.length > 40) log(`... and ${f.length - 40} more failures`);
  return f.length;
}
