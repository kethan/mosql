// Self-check: the committed vectors still match the reference engine.
//   node tinymongo/conformance/run.mjs
// Exits non-zero on any mismatch. The zig engine consumes the same *.json
// files (see ../README.md).
import { readFileSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { runCase, stable } from './harness.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const files = readdirSync(here).filter(f => f.endsWith('.json')).sort();

let cases = 0;
let failed = 0;

for (const f of files) {
    const rows = JSON.parse(readFileSync(join(here, f), 'utf8'));
    for (const c of rows) {
        cases++;
        const actual = runCase(c);
        if (stable(actual) !== stable(c.expect)) {
            failed++;
            console.error(`FAIL ${f} :: ${c.name}`);
            console.error(`  committed: ${stable(c.expect)}`);
            console.error(`  actual:    ${stable(actual)}`);
        }
        if (f === 'mongo_compat.json') {
            if (typeof c.issue !== 'string' || !c.issue || c.mongo_expect === undefined) {
                failed++;
                console.error(`FAIL ${f} :: ${c.name}: missing issue/mongo_expect`);
            }
        }
    }
}

if (failed) {
    console.error(`\n${failed}/${cases} cases failed`);
    process.exit(1);
}
console.log(`ok: ${cases} cases across ${files.length} files match the reference engine`);
