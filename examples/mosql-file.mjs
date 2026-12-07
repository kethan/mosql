// mosql-file: the zero-dependency Rust CLI, driven from Node.
//
// This is the file-mode counterpart to `memory.js`: same Mongo-style query
// language, but the data lives on disk and the engine is the `mosql-file`
// binary (240 KB, no Node, no server, no database).
//
//   node examples/mosql-file.mjs
//
// Requires the binary on PATH or at $MOSQL_FILE. It exits with a clear message
// rather than failing obscurely when it is missing:
//
//   curl -fsSL -o /usr/local/bin/mosql-file \
//     https://github.com/kethan/mosql/releases/download/mosql-file-v0.3.0/mosql-file-linux-x86_64-static
//   chmod +x /usr/local/bin/mosql-file
//
// Nothing here needs network access or a running database.

import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const BIN = process.env.MOSQL_FILE || 'mosql-file';
const dir = mkdtempSync(join(tmpdir(), 'mosql-file-example-'));

/** Run the CLI and return stdout as text. Throws with stderr attached. */
const run = (...args) => {
  try {
    return execFileSync(BIN, args, { encoding: 'utf8' }).trimEnd();
  } catch (err) {
    if (err.code === 'ENOENT') {
      console.error(`\nmosql-file not found (${BIN}).`);
      console.error('Install it first — see the header of this file.\n');
      process.exit(1);
    }
    throw new Error(`mosql-file ${args.join(' ')}\n${err.stderr || err.message}`);
  }
};

const section = (title) => console.log(`\n── ${title} ` + '─'.repeat(Math.max(0, 58 - title.length)));

try {
  // ---------------------------------------------------------------- file mode
  // 1. Append, not rewrite. `insert` adds one record at the end of an NDJSON
  //    file; every other mutation still rewrites atomically.
  section('append (O(1) insert)');
  const users = join(dir, 'users.ndjson');
  writeFileSync(users, '{"_id":"u1","name":"Alice","age":25}\n');
  const before = readFileSync(users, 'utf8').length;
  console.log(run(users, 'insert', '{"_id":"u2","name":"Bob","age":30}'));
  const after = readFileSync(users, 'utf8').length;
  console.log(`file grew ${before} -> ${after} bytes; existing bytes untouched`);
  console.log('count ->', run(users, 'count', '{}'));

  // 2. The same Mongo-style filters, over the file.
  section('find / sort / project');
  console.log(run(users, 'find', '{"age":{"$gte":18}}', 'name,age', '--sort', '{"age":-1}'));

  // 3. Format conversion in one atomic command: the extension picks the format
  //    for --write, so `--out` is not needed (and a conflict is an error).
  section('convert with --write');
  const csv = join(dir, 'users.csv');
  run(users, 'find', '{}', '--write', csv);
  console.log(readFileSync(csv, 'utf8').trimEnd());

  // ---------------------------------------------------------- database mode
  // 4. --db <dir> turns a directory of files into collections, with $lookup
  //    joining across them. The foreign side is indexed once (O(n+m)).
  section('$lookup across collections');
  const db = join(dir, 'shop');
  const insert = (collection, doc) => run('--db', db, collection, 'insert', doc);
  insert('customers', '{"_id":"c1","name":"Alice","tier":"pro"}');
  insert('customers', '{"_id":"c2","name":"Bob","tier":"free"}');
  insert('orders', '{"customer":"c1","total":120}');
  insert('orders', '{"customer":"c1","total":30}');
  insert('orders', '{"customer":"c2","total":15}');

  const joined = run(
    '--db', db, 'orders', 'aggregate',
    '[{"$lookup":{"from":"customers","localField":"customer","foreignField":"_id","as":"buyer"}},' +
      // `as` yields an array, and dot paths index arrays numerically, so the
      // joined name is $buyer.0.name -- not $buyer.name, which is null.
      '{"$match":{"buyer.0.tier":"pro"}},' +
      '{"$group":{"_id":"$buyer.0.name","orders":{"$sum":1},"revenue":{"$sum":"$total"}}}]',
  );
  console.log(joined);

  // 5. A plain aggregation, on the same data.
  section('$group without a join');
  console.log(run(
    '--db', db, 'orders', 'aggregate',
    '[{"$group":{"_id":null,"total":{"$sum":"$total"},"avg":{"$avg":"$total"}}}]',
  ));

  // 6. Mutations rewrite the file atomically: data goes to
  //    <path>.tmp.<pid> and is renamed over the target, so a crash mid-write
  //    cannot leave a half-written collection.
  section('update ($set)');
  console.log(run('--db', db, 'customers', 'update', '{"_id":"c2"}', '{"$set":{"tier":"pro"}}'));
  console.log(run('--db', db, 'customers', 'find', '{"tier":"pro"}', 'name'));

  section('collections in the directory');
  console.log(run('--db', db, 'collections'));
} finally {
  rmSync(dir, { recursive: true, force: true });
}
