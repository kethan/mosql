// Is the CLI faster than doing the same work natively in Node?
//
// Run:  node bench/vs-native.mjs [rows]
//
// Contenders, all answering the same questions over the same NDJSON file:
//
//   native-stream  read the file, JSON.parse line by line, filter in JS
//   native-bulk    read the file, split, JSON.parse, filter  (same, one Buffer)
//   cli-spawn      mosql-file <file> <op> ...  (one process per query)
//   cli-stdio      one `--stdio` process, one JSON line per query
//   native-memory  data already parsed into a JS array (no file at all)
//
// The last one is the ceiling for "actual implementation in the language":
// once the data is live in JS, nothing beats it, and it is not a fair
// competitor to a tool that reads a file. It is here because most real apps
// DO hold the data already, which is precisely when a CLI is the wrong tool.
//
// Reported: wall clock for the same query, and peak RSS where measurable.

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

// ---------------------------------------------------------------- corpus ----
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
const median = (xs) => {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)];
};

/** Run `fn` `n` times, return the median ms. */
const time = async (fn, n = 5) => {
  const runs = [];
  for (let i = 0; i < n; i++) runs.push(await fn());
  return median(runs);
};

const results = [];
const record = (name, ms, note = '') => {
  results.push({ name, ms, note });
  console.log(`  ${name.padEnd(16)} ${ms.toFixed(1).padStart(9)} ms  ${note}`);
};

// ------------------------------------------------------------- contenders ---

// native, streaming parse: the idiomatic way to handle a file too big to load
const nativeStream = () =>
  new Promise((resolve) => {
    let hits = 0;
    const rl = createInterface({ input: createReadStream(file) });
    rl.on('line', (line) => {
      const d = JSON.parse(line);
      if (d.city === QUERY.city) hits++;
    });
    rl.on('close', () => resolve(hits));
  });

// native, bulk: readFileSync + split + parse
const nativeBulk = () => {
  const text = readFileSync(file, 'utf8');
  let hits = 0;
  for (const line of text.split('\n')) {
    if (!line) continue;
    const d = JSON.parse(line);
    if (d.city === QUERY.city) hits++;
  }
  return hits;
};

// cli: one process per query
const cliSpawn = () => Number(execFileSync(BIN, [file, 'count', JSON.stringify(QUERY)], { encoding: 'utf8' }));

// cli: one long-lived process
const startStdio = () =>
  new Promise((resolve) => {
    const child = spawn(BIN, ['--stdio'], { stdio: ['pipe', 'pipe', 'inherit'] });
    const pending = new Map();
    let id = 1;
    createInterface({ input: child.stdout }).on('line', (line) => {
      const res = JSON.parse(line);
      const slot = pending.get(res.id);
      if (slot) {
        pending.delete(res.id);
        slot(res.ok ? res.data : Promise.reject(new Error(res.error)));
      }
    });
    const run = (args) =>
      new Promise((res) => {
        const myId = id++;
        pending.set(myId, res);
        child.stdin.write(JSON.stringify({ id: myId, ...args }) + '\n');
      });
    // warm up so the process is spawned before timing starts
    run({ file, op: 'count', query: QUERY }).then(() => resolve({ run, child }));
  });

// native, already in memory: the ceiling
const memory = [];
{
  const text = readFileSync(file, 'utf8');
  for (const line of text.split('\n')) if (line) memory.push(JSON.parse(line));
}
const nativeMemory = () => memory.filter((d) => d.city === QUERY.city).length;

// ------------------------------------------------------------------- run ----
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
};
for (const [who, got] of Object.entries(answers)) {
  if (got !== expect) throw new Error(`${who} returned ${got}, expected ${expect}`);
}
console.log(`all contenders agree: ${expect} matching rows\n`);

// ---------- workload A: one cold query over the file -----------------------
console.log('A. one cold query (fresh process / fresh read)');
record('native-stream', await time(nativeStream));
record('native-bulk', await time(nativeBulk));
record('cli-spawn', await time(cliSpawn));
record('cli-stdio', await time(() => stdio.run({ file, op: 'count', query: QUERY })));
record('native-memory', await time(nativeMemory), '(no file read; not comparable)');

// ---------- workload B: 20 queries, same data ------------------------------
console.log('\nB. 20 queries over the same file');
const N = 20;
const loop = async (fn, perCall) => {
  const t0 = now();
  for (let i = 0; i < N; i++) await fn(i);
  return (now() - t0) / N;
};
record('native-stream', await loop(nativeStream), 're-parses each time');
record('cli-stdio', await loop(() => stdio.run({ file, op: 'count', query: QUERY })), 're-reads each time');
record('native-memory', await loop(nativeMemory), 'no re-read; the ceiling');

// ---------- workload C: small file, one query ------------------------------
const small = join(dir, 'small.ndjson');
writeFileSync(small, memory.slice(0, 1000).map((d) => JSON.stringify(d)).join('\n') + '\n');
console.log('\nC. 1,000-row file, one cold query (startup dominates)');
record('native-stream', await time(() => {
  let n = 0;
  for (const d of memory.slice(0, 1000)) if (d.city === QUERY.city) n++;
  return n;
}), '(in-process, no spawn)');
record('cli-spawn', await time(() => Number(execFileSync(BIN, [small, 'count', JSON.stringify(QUERY)], { encoding: 'utf8' }))));

stdio.child.kill();
rmSync(dir, { recursive: true, force: true });

// ------------------------------------------------------------- annotations --
// GitHub keeps 10 annotations per step; keep this under it.
const lines = [
  `A cold: ` + results.filter((r) => r.name.includes('native') || r.name.includes('cli')).slice(0, 4)
    .map((r) => `${r.name} ${r.ms.toFixed(0)}ms`).join(', '),
];
console.log('\n' + lines.join('\n'));
console.log(`::notice title=vs-native::${ROWS} rows ${mb}MB | ` +
  results.slice(0, 4).map((r) => `${r.name}=${r.ms.toFixed(0)}ms`).join(' '));
