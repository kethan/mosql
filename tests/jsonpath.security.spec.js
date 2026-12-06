import assert from 'assert';
import { jsonPath, filter, updateMany } from '../index.js';

// JSON path segments are interpolated into SQL string literals, so a segment
// containing a quote or a closing brace could end the literal and splice SQL:
//
//   filter({ "profile.x') OR 1=1 --": { $gt: 1 } })
//     -> json_extract(profile, '$.x') OR 1=1 --') > 1
//
// Parsed, that is `<expr> OR 1=1 -- comment`, i.e. every row matches. Each test
// below asserts the *structure* cannot change: the builder must throw, and when
// it succeeds the generated SQL must contain the attacker's text only inside a
// quoted literal -- never as SQL tokens.
let pass = 0;
let fail = 0;
const t = (name, fn) => {
  try {
    fn();
    pass++;
    console.log('PASS ' + name);
  } catch (e) {
    fail++;
    console.log('FAIL ' + name + '\n     ' + (e.message || e).split('\n')[0]);
  }
};

const DIALECTS = ['sqlite', 'mysql', 'pg', 'duckdb'];

// Payloads that break out of a single-quoted literal or a `{a,b}` array.
const HOSTILE = [
  "x') OR 1=1 --",
  "x'; DROP TABLE users; --",
  "x' OR '1'='1",
  'x"b',
  'x`b',
  'x\\b',
  'x}b',
  'x{b',
  'x,b',
  'x;b',
  'x)b',
  'x(b',
  'x]b',
  'x[b',
  "x\nb",
  'x\u0000b',
];

for (const payload of HOSTILE) {
  t(`jsonPath rejects ${JSON.stringify(payload)}`, () => {
    for (const db of DIALECTS) {
      assert.throws(
        () => jsonPath(`profile.${payload}`, db),
        /Invalid JSON path segment/,
        `${db} accepted ${JSON.stringify(payload)}`,
      );
    }
  });
}

t('filter rejects a hostile path rather than emitting it', () => {
  for (const db of DIALECTS) {
    assert.throws(
      () => filter({ "profile.x') OR 1=1 --": { $gt: 1 } }, db),
      /Invalid JSON path segment/,
    );
  }
});

t('jsonUpdate path is rejected (updateMany)', () => {
  for (const db of DIALECTS) {
    assert.throws(
      () => updateMany('users', { _id: 1 }, { $set: { "profile.x') OR 1=1 --": 5 } }, db),
      /Invalid JSON path segment/,
    );
  }
});

// Legitimate keys keep working. This is the half that a naive [\w] allowlist
// would break: JSON keys are not identifiers.
t('ordinary nested paths still compile', () => {
  const cases = [
    ['profile.score', 'sqlite', /json_extract\(profile, '\$\.score'\)/],
    ['profile.score', 'mysql', /JSON_EXTRACT\(profile, '\$\.score'\)/],
    ['profile.score', 'pg', /#>> '\{score\}'/],
    ['profile.score', 'duckdb', /->>'score'/],
  ];
  for (const [p, db, re] of cases) {
    const sql = jsonPath(p, db);
    assert.match(sql, re, `${db}: ${sql}`);
  }
});

t('keys with a space or hyphen are allowed and stay inside the literal', () => {
  for (const db of DIALECTS) {
    const sql = jsonPath('profile.a b-c', db);
    // The key text appears, but only inside a quoted literal.
    assert.ok(sql.includes('a b-c'), `${db}: ${sql}`);
    // And no quote was introduced around it.
    assert.ok(!/['"]\s*OR\s/i.test(sql), `${db}: unexpected token boundary`);
  }
});

t('non-ASCII keys are allowed', () => {
  for (const db of DIALECTS) {
    const sql = jsonPath('profile.名前', db);
    assert.ok(sql.includes('名前'), `${db}: ${sql}`);
  }
});

t('a $ inside a key is rejected (ambiguous with path syntax)', () => {
  for (const db of DIALECTS) {
    assert.throws(() => jsonPath('profile.a$b', db), /Invalid JSON path segment/);
  }
});

t('numeric segments still become array indices', () => {
  const sql = jsonPath('items.0.price', 'sqlite');
  assert.match(sql, /\$\.0\.price|\[\$\]/, sql);
});

t('the top-level column is still validated as an identifier', () => {
  assert.throws(() => jsonPath("prof ile.x", 'sqlite'), /Invalid column|Invalid JSON path segment/);
  assert.throws(() => jsonPath("pro'file.x", 'sqlite'), /Invalid column|Invalid JSON path segment/);
});

t('a hostile segment cannot reach the SQL at all', () => {
  // The strongest statement: not "the SQL looks escaped" but "no SQL is
  // produced", so there is nothing to mis-parse downstream.
  let produced = null;
  try {
    produced = filter({ "p.x') OR 1=1 --": { $gt: 1 } }, 'sqlite');
  } catch {
    /* expected */
  }
  assert.strictEqual(produced, null, 'builder emitted SQL for a hostile path: ' + produced);
});

console.log(`\n${pass} passed, ${fail} failed`);
if (fail) process.exit(1);
