// Behavioural checks mirroring src/columns_tests.rs, runnable with plain node.
import assert from 'node:assert/strict';
import { parseDelimitedPlain, hasLoneCr, countDelimited, tryLine, splitLines } from './csv.mjs';

let n = 0;
const t = (name, fn) => { fn(); n++; console.log('ok ' + name); };

// reference reader (the RFC-4180 state machine the fast path must match)
function rfc(text, delim = ',') {
  const rows = []; let row = [], cell = '', q = false, started = false;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (q) { if (c === '"') { if (text[i + 1] === '"') { cell += '"'; i++; } else q = false; } else cell += c; continue; }
    if (c === '"' && !started) { q = true; started = true; continue; }
    if (c === delim) { row.push(cell); cell = ''; started = false; continue; }
    if (c === '\r' || c === '\n') {
      if (c === '\r' && text[i + 1] === '\n') i++;
      row.push(cell); cell = ''; rows.push(row); row = []; started = false; continue;
    }
    cell += c; started = true;
  }
  if (cell !== '' || row.length) { row.push(cell); rows.push(row); }
  return rows;
}

t('plain splitter agrees with RFC 4180', () => {
  const plain = 'a,b,c\n1,2,3\n4,,6\n\n7,8,9\n';
  const quoted = 'a,b,c\n"1",2,3\n4,,6\n\n7,8,9\n';
  assert.deepEqual(parseDelimitedPlain(plain, ','), rfc(quoted, ','));
  assert.deepEqual(parseDelimitedPlain('a,b\r\n1,2\r\n', ','), [['a', 'b'], ['1', '2']]);
  assert.equal(parseDelimitedPlain('a,b\n1,2', ',').length, 2);
});

t('lone CR is detected', () => {
  assert.equal(hasLoneCr('a,b\r1,2'), true);
  assert.equal(hasLoneCr('a,b\r\n1,2'), false);
  assert.equal(hasLoneCr('a,b\n1,2'), false);
});

t('count_delimited agrees with the RFC reader', () => {
  const cases = [
    ['a,b\n1,2\n3,4\n', 2], ['a,b\n1,2\n3,4', 2], ['a,b\r\n1,2\r\n', 1],
    ['a,b\n"x\ny",2\n', 1], ['a,b\n"he said ""hi""",2\n', 1], ['a,b\n\n1,2\n', 1],
    ['\n\na,b\n1,2\n', 1], ['a\n1\n2\n3\n', 3], ['a,b,c\n', 0], ['', 0],
    ['a,b\n1,\n', 1], ['a,b\n , \n', 1], ['a,b\n"q",2\n"r",3\n', 2],
  ];
  for (const [body, want] of cases) {
    const ref = Math.max(0, rfc(body).filter((r) => !(r.length === 1 && r[0] === '')).length - 1);
    assert.equal(countDelimited(body, true), want, JSON.stringify(body));
    assert.equal(countDelimited(body, true), ref, 'vs rfc: ' + JSON.stringify(body));
  }
});

t('try_line agrees with a full split', () => {
  const lines = ['500,Chennai,CANCELLED,3600', '1,Bengaluru,PENDING,117', '1,Chennai',
    '500,Chennai,CANCELLED', '500,Chennai,,3600', ',Chennai,CANCELLED,3600', '500,"Chennai",X,3600'];
  for (const indices of [[0], [1], [2], [0, 2], [1, 3]]) {
    const maxIndex = Math.max(...indices);
    for (const line of lines) {
      const got = tryLine(indices, maxIndex, ',', line);
      if (got === null) continue;                 // declined: no claim made
      const ref = line.split(',');
      assert.deepEqual(indices.map((i) => got[i]), indices.map((i) => ref[i] ?? ''),
        `indices=${indices} line=${line}`);
    }
  }
});

t('try_line declines ambiguous lines', () => {
  assert.equal(tryLine([3], 3, ',', '1,Chennai,X,"3600"'), null);   // quoted
  assert.equal(tryLine([3], 3, ',', '1,Chennai,X'), null);          // short
  assert.equal(tryLine([3], 3, ',', '1,Chennai,X,3600')[3], '3600');
});

t('BOM is stripped from the first content line only', () => {
  const BOM = '\uFEFF';
  assert.deepEqual(splitLines(BOM + 'id,city\n1,Chennai\n'), ['id,city', '1,Chennai']);
  // a BOM-only first line must not consume the real header's strip
  assert.deepEqual(splitLines(BOM + '\nid,city\n1,Chennai\n'), ['id,city', '1,Chennai']);
  // a BOM later in the file is data
  assert.deepEqual(splitLines('id\n' + BOM + 'x\n'), ['id', BOM + 'x']);
});

console.log(`\n${n} simulation groups passed`);
