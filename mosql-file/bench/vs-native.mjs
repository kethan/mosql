// Is the CLI faster than doing the same work natively in Node?
//
// Run:  MOSQL_FILE=/path/to/mosql-file node bench/vs-native.mjs [rows]
//
// Contenders, all answering the same question over the same NDJSON file:
//
//   native-stream  fresh node, read the file, JSON.parse line by line
//   native-bulk    fresh node, read the file, split, JSON.parse, filter
//   cli-spawn      mosql-file <file> count ...   (one process per query)
//   python-stream  fresh python3, read the file, json.loads line by line
//   cli-stdio      one long-lived `mosql-file --stdio`, one query per line
//   native-memory  data already parsed into a JS array (no file at all)
//
// Every contender is checked against the others before anything is timed.
//
// native-memory is the ceiling for "an implementation in the language": once
// the data is live in JS, nothing beats it, and it is not a competitor to a
// tool that reads a file. It is here because most real apps DO hold the data
// already -- which is precisely when a CLI is the wrong tool, and the numbers
// below say how wrong.

import { spawn, execFileSync } from 'node:child_process';
import { createInterface } from 'node:readline';
import { createReadStream, readFileSync, writeFileSync, statSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const ROWS = Number(process.argv[2] || 200_000);
const BIN = process.env.MOSQL_FILE || 'mosql-file';
const CITIES = ['Pune', 'Mumbai', 'Chennai', 'Delhi', 'Bengaluru'];
const QUERY = { city: 'Pune' };

const dir = mkdtempSync(join(tmpdir(), 'mosql-bench-'));
const file = join(dir, 'rows.ndjson');
const fmt = (ms) => (ms < 1 ? ms.toFixed(3) : ms.toFixed(0));

// ---------------------------------------------------------------- corpus ----
// Written here, not read from bench/gen.py, so this file stands alone.
{
  const out = [];
  for (let i = 0; i < ROWS; i++) {
    out.push(JSON.stringify({ id: i, city: CITIES[i % 5], amount: (i % 1000) / 10 }));
  }
  writeFileSync(file, out.join('\n') + '\n');
}
const mb = (statSync(file).size / 1048576).toFixed(1);

// --------------------------------------------------------------- helpers ----
const now = () => Number(process.hrtime.bigint()) / 1e6;
const median = (xs) => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];
// Time fn, ignoring what it returns -- the return value is an answer, not a
// duration. (Median the answers by accident and every contender "takes"
// 40000 ms, which is exactly how many rows matched.)
const time = async (fn, n = 5) => {
  const xs = [];
  for (let i = 0; i < n; i++) {
    const t0 = now();
    await fn();
    xs.push(now() - t0);
  }
  return median(xs);
};

const results = new Map();
const record = (group, name, ms, note = '') => {
  results.set(`${group}/${name}`, ms);
  console.log(`  ${name.padEnd(15)} ${fmt(ms).padStart(9)} ms  ${note}`);
};

// ------------------------------------------------------------ contenders ----

const nativeStream = () =>
  new Promise((resolve) => {
    let hits = 0;
    const rl = createInterface({ input: createReadStream(file) });
    rl.on('line', (line) => {
      if (JSON.parse(line).city === QUERY.city) hits++;
    });
    rl.on('close', () => resolve(hits));
  });

const nativeBulk = () => {
  const text = readFileSync(file, 'utf8');
  let hits = 0;
  for (const line of text.split('\n')) {
    if (line && JSON.parse(line).city === QUERY.city) hits++;
  }
  return hits;
};

const cliSpawn = (f = file) =>
  Number(execFileSync(BIN, [f, 'count', JSON.stringify(QUERY)], { encoding: 'utf8' }));

// the same query in Python, as a script someone would actually write
const PY = `
import json, sys
n = 0
for line in open(sys.argv[1], encoding="utf-8"):
    if line.strip() and json.loads(line)["city"] == sys.argv[2]:
        n += 1
print(n)`;
const hasPython = (() => {
  try {
    execFileSync('python3', ['-c', 'import json'], { stdio: 'ignore' });
    return true;
  } catch {
    return false;
  }
})();
const pythonStream = () =>
  Number(execFileSync('python3', ['-c', PY, file, QUERY.city], { encoding: 'utf8' }));

const startStdio = () =>
  new Promise((resolve, reject) => {
    const child = spawn(BIN, ['--stdio'], { stdio: ['pipe', 'pipe', 'inherit'] });
    const pending = new Map();
    let id = 1;
    createInterface({ input: child.stdout }).on('line', (line) => {
      const res = JSON.parse(line);
      const slot = pending.get(res.id);
      if (!slot) return;
      pending.delete(res.id);
      res.ok ? slot(res.data) : slot(Promise.reject(new Error(res.error)));
    });
    const run = (args) =>
      new Promise((res) => {
        const myId = id++;
        pending.set(myId, res);
        child.stdin.write(JSON.stringify({ id: myId, ...args }) + '\n');
      });
    run({ file, op: 'count', query: QUERY })
      .then(() => resolve({ run, child }))
      .catch(reject);
  });

// the ceiling: data already parsed, no file I/O at all
const memory = [];
for (const line of readFileSync(file, 'utf8').split('\n')) if (line) memory.push(JSON.parse(line));
const nativeMemory = () => memory.filter((d) => d.city === QUERY.city).length;

// ------------------------------------------------------------------ run -----
console.log(`\ncorpus: ${ROWS.toLocaleString()} rows, ${mb} MB ndjson`);
console.log(`query:  count {city:"${QUERY.city}"}\n`);

const stdio = await startStdio();

// correctness first: a benchmark with wrong answers is worthless
const expect = await nativeStream();
const answers = {
  'native-bulk': nativeBulk(),
  'cli-spawn': cliSpawn(),
  'cli-stdio': await stdio.run({ file, op: 'count', query: QUERY }),
  'native-memory': nativeMemory(),
  ...(hasPython ? { 'python-stream': pythonStream() } : {}),
};
for (const [who, got] of Object.entries(answers)) {
  if (got !== expect) {
    stdio.child.kill();
    console.log(`\n::error title=vs-native FAILED::${who} returned ${got}, expected ${expect}`);
    process.exit(1);
  }
}
console.log(`all contenders agree: ${expect} matching rows${hasPython ? '' : ' (no python3: skipped)'}\n`);

// A. one cold query: pay process startup + full file read, once
console.log('A. one cold query (fresh process, fresh read)');
record('A', 'native-stream', await time(nativeStream));
record('A', 'native-bulk', await time(nativeBulk));
record('A', 'cli-spawn', await time(cliSpawn));
record('A', 'cli-stdio', await time(() => stdio.run({ file, op: 'count', query: QUERY })));
if (hasPython) record('A', 'python-stream', await time(pythonStream));
record('A', 'native-memory', await time(nativeMemory), '(no file read; not comparable)');

// B. the same query 20x: does re-reading the file each time still beat it?
console.log('\nB. same query 20x (per query)');
const N = 20;
const loop = async (fn) => {
  const t0 = now();
  for (let i = 0; i < N; i++) await fn();
  return (now() - t0) / N;
};
record('B', 'native-stream', await loop(nativeStream), 're-parses every time');
record('B', 'cli-stdio', await loop(() => stdio.run({ file, op: 'count', query: QUERY })), 're-reads every time');
if (hasPython) record('B', 'python-stream', await loop(pythonStream), 're-parses every time');
record('B', 'native-memory', await loop(nativeMemory), 'no re-read; the ceiling');

// C. 1,000 rows: both sides pay a cold start, the file is trivial
const small = join(dir, 'small.ndjson');
writeFileSync(small, memory.slice(0, 1000).map((d) => JSON.stringify(d)).join('\n') + '\n');
console.log('\nC. 1,000-row file, one cold query');
record('C', 'native-bulk', await time(() => {
  let n = 0;
  for (const line of readFileSync(small, 'utf8').split('\n')) {
    if (line && JSON.parse(line).city === QUERY.city) n++;
  }
  return n;
}));
record('C', 'cli-spawn', await time(() => cliSpawn(small)));
record('C', 'native-memory', await time(nativeMemory), '(already loaded; not comparable)');

stdio.child.kill();
rmSync(dir, { recursive: true, force: true });

// ------------------------------------------------------------- annotations --
// GitHub keeps 10 annotations per step; this script emits exactly one.
const r = (g, n) => fmt(results.get(`${g}/${n}`));
console.log(
  `\n::notice title=vs-native::${ROWS} rows ${mb}MB | ` +
    `cold count: cli-spawn ${r('A', 'cli-spawn')}ms native-stream ${r('A', 'native-stream')}ms native-bulk ${r('A', 'native-bulk')}ms` +
    (hasPython ? ` python ${r('A', 'python-stream')}ms` : '') + ` | ` +
    `20x same query: cli-stdio ${r('B', 'cli-stdio')}ms native-stream ${r('B', 'native-stream')}ms native-memory ${r('B', 'native-memory')}ms | ` +
    `1k rows cold: cli-spawn ${r('C', 'cli-spawn')}ms native-bulk ${r('C', 'native-bulk')}ms`
);
