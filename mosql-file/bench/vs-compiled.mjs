// Does the CLI still win once the other side is *compiled*?
//
// Run:  MOSQL_FILE=/path/to/mosql-file node bench/vs-compiled.mjs [rows]
//
// Compiles bench/native/{count.go,count.zig,count.c} and times them against
// mosql-file on the same file and the same question. A compiler for a language
// that is not installed is skipped with a note -- the script runs anywhere.
//
// Each language appears twice, because the language is not what decides this:
//
//   count_<lang>        the obvious version: bufio.Scanner + encoding/json in
//                       Go, std.json.Value in Zig. Builds a document per line.
//   count_tuned.<lang>  the same job without building a document: walk the
//                       bytes / tokens and compare the one field in place.
//
// Both are ~40 lines of standard library in their own language. The gap
// between the two rows is the cost of the parser, not of Go or Zig -- and it
// is the gap mosql-file lives in.
//
// Rust gets one extra row. mosql-file IS the Rust entry, but it is compiled
// with opt-level="z" because it is in a 300 KB size budget, so its time is not
// "Rust's speed". Set MOSQL_FILE_SPEED to the same source built with
// opt-level=3 to see both, and count.rs gives Rust the same scope as count.c.

import { execFileSync, execSync } from 'node:child_process';
import { readFileSync, writeFileSync, statSync, mkdtempSync, rmSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROWS = Number(process.argv[2] || 200_000);
const BIN = process.env.MOSQL_FILE || 'mosql-file';
const BIN_SPEED = process.env.MOSQL_FILE_SPEED || '';
const SRC = join(dirname(fileURLToPath(import.meta.url)), 'native');
const CITIES = ['Pune', 'Mumbai', 'Chennai', 'Delhi', 'Bengaluru'];
const WANT = 'Pune';

const work = mkdtempSync(join(tmpdir(), 'mosql-compiled-'));
const file = join(work, 'rows.ndjson');

// Tight separators: what a machine writes. json.dumps' default ", " separators
// inflate the file by ~60% and every parser pays for it equally, so this just
// keeps the file realistic instead of padded.
{
  const out = [];
  for (let i = 0; i < ROWS; i++) {
    out.push(`{"id":${i},"city":"${CITIES[i % 5]}","amount":${(i % 1000) / 10}}`);
  }
  writeFileSync(file, out.join('\n') + '\n');
}
const mb = (statSync(file).size / 1048576).toFixed(1);

const now = () => Number(process.hrtime.bigint()) / 1e6;
const median = (xs) => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];
const time = (fn, n = 7) => {
  const xs = [];
  for (let i = 0; i < n; i++) {
    const t0 = now();
    fn();
    xs.push(now() - t0);
  }
  return median(xs);
};

const have = (cmd) => {
  try {
    execSync(`command -v ${cmd}`, { stdio: 'ignore' });
    return true;
  } catch {
    return false;
  }
};

// ------------------------------------------------------------------ build ---
const built = [];
const build = (lang, bin, cmds) => {
  for (const [cmd, args] of cmds) {
    try {
      execFileSync(cmd, args, { cwd: work, stdio: 'pipe' });
      built.push(lang);
      return join(work, bin);
    } catch (e) {
      const why = (e.stderr?.toString() || e.message).split('\n').find((l) => /error/.test(l)) || 'failed';
      console.log(`  ${lang.padEnd(4)} not built: ${why.trim()}`);
      return null;
    }
  }
};

console.log(`\ncorpus: ${ROWS.toLocaleString()} rows, ${mb} MB ndjson`);
console.log(`query:  count {city:"${WANT}"}\n`);

const exe = (s) => (process.platform === 'win32' ? s + '.exe' : s);
const bins = {};

if (have('go')) {
  bins.go = build('go', exe('count_go'), [['go', ['build', '-o', exe('count_go'), join(SRC, 'count.go')]]]);
  bins['go tuned'] = build('go tuned', exe('count_tuned_go'), [
    ['go', ['build', '-o', exe('count_tuned_go'), join(SRC, 'count_tuned.go')]],
  ]);
} else console.log('  go   not built: no `go` on PATH');

if (have('zig')) {
  bins.zig = build('zig', exe('count_zig'), [
    ['zig', ['build-exe', '-O', 'ReleaseFast', '-femit-bin=' + exe('count_zig'), join(SRC, 'count.zig')]],
  ]);
  bins['zig tuned'] = build('zig tuned', exe('count_tuned_zig'), [
    ['zig', ['build-exe', '-O', 'ReleaseFast', '-femit-bin=' + exe('count_tuned_zig'), join(SRC, 'count_tuned.zig')]],
  ]);
} else console.log('  zig  not built: no `zig` on PATH');

if (have('cc')) {
  bins.c = build('c', exe('count_c'), [['cc', ['-O2', '-o', exe('count_c'), join(SRC, 'count.c')]]]);
} else console.log('  c    not built: no `cc` on PATH');

if (have('rustc')) {
  bins.rust = build('rust', exe('count_rust'), [
    ['rustc', ['-O', '-C', 'codegen-units=1', '-o', exe('count_rust'), join(SRC, 'count.rs')]],
  ]);
} else console.log('  rust not built: no `rustc` on PATH');

// ------------------------------------------------------------------ check ---
// Same rule as the other benchmark: correctness before timing, or the numbers
// are meaningless.
const expect = (() => {
  let n = 0;
  for (const line of readFileSync(file, 'utf8').split('\n')) {
    if (line && JSON.parse(line).city === WANT) n++;
  }
  return n;
})();

const cli = () => Number(execFileSync(BIN, [file, 'count', JSON.stringify({ city: WANT })], { encoding: 'utf8' }));

for (const [lang, bin] of Object.entries(bins)) {
  const got = Number(execFileSync(bin, [file, WANT], { encoding: 'utf8' }));
  if (got !== expect) {
    rmSync(work, { recursive: true, force: true });
    console.log(`\n::error title=vs-compiled FAILED::${lang} returned ${got}, expected ${expect}`);
    process.exit(1);
  }
}
if (BIN_SPEED && existsSync(BIN_SPEED)) {
  const got = Number(execFileSync(BIN_SPEED, [file, 'count', JSON.stringify({ city: WANT })], { encoding: 'utf8' }));
  if (got !== expect) {
    rmSync(work, { recursive: true, force: true });
    console.log(`\n::error title=vs-compiled FAILED::mosql-file -O3 returned ${got}`);
    process.exit(1);
  }
}
if (cli() !== expect) {
  rmSync(work, { recursive: true, force: true });
  console.log(`\n::error title=vs-compiled FAILED::mosql-file disagreed`);
  process.exit(1);
}
console.log(`all contenders agree: ${expect} matching rows\n`);

// -------------------------------------------------------------------- run ---
console.log('one cold query: start, read the file, answer');
const rows = [];
for (const [lang, bin] of Object.entries(bins)) {
  rows.push([lang, time(() => execFileSync(bin, [file, WANT], { stdio: 'ignore' }))]);
}
rows.push(['mosql-file', time(() => execFileSync(BIN, [file, 'count', JSON.stringify({ city: WANT })], { stdio: 'ignore' }))]);
if (BIN_SPEED && existsSync(BIN_SPEED)) {
  rows.push(['mosql-file -O3', time(() => execFileSync(BIN_SPEED, [file, 'count', JSON.stringify({ city: WANT })], { stdio: 'ignore' }))]);
}
rows.sort((a, b) => a[1] - b[1]);

const fastest = rows[0];
for (const [lang, ms] of rows) {
  const rel = ms === fastest[1] ? 'fastest' : `${(ms / fastest[1]).toFixed(1)}x slower`;
  console.log(`  ${lang.padEnd(14)} ${ms.toFixed(0).padStart(6)} ms   ${rel}`);
}

rmSync(work, { recursive: true, force: true });

console.log(
  `\n::notice title=vs-compiled::${ROWS} rows ${mb}MB cold count | ` +
    rows.map(([n, ms]) => `${n} ${ms.toFixed(0)}ms`).join(' | ')
);
