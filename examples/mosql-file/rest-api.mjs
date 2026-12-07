// A REST API in ~80 lines, backed by flat files on disk.
//
//   node examples/mosql-file/rest-api.mjs
//   curl localhost:8787/todos
//   curl -X POST localhost:8787/todos -d '{"title":"ship it","done":false}'
//   curl -X PATCH localhost:8787/todos/<id> -d '{"done":true}'
//
// No database, no ORM, no migration step, no dependencies beyond Node builtins
// and a 240 KB binary. The data is a directory of .ndjson files you can read
// with `cat`, commit to git, or open in a spreadsheet.
//
// Everything goes through one long-lived `--stdio` process, so each request is
// a single JSON line rather than a process spawn.

import { createServer } from 'node:http';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { connect } from './client.mjs';

const DIR = process.env.DB_DIR || mkdtempSync(join(tmpdir(), 'mosql-rest-'));
const PORT = Number(process.env.PORT || 8787);

const db = connect({
  onStderr: (line) => console.error('[mosql-file]', line),
});

/** Send JSON with a status code. */
const send = (res, code, body) => {
  const text = JSON.stringify(body);
  res.writeHead(code, { 'content-type': 'application/json' });
  res.end(text);
};

/** Read and parse a JSON body, tolerating an empty one. */
const body = (req) =>
  new Promise((resolve, reject) => {
    let raw = '';
    req.on('data', (c) => (raw += c));
    req.on('end', () => {
      if (!raw.trim()) return resolve({});
      try {
        resolve(JSON.parse(raw));
      } catch (err) {
        reject(err);
      }
    });
    req.on('error', reject);
  });

const server = createServer(async (req, res) => {
  const url = new URL(req.url, 'http://localhost');
  // /todos or /todos/<id> -> collection "todos"
  const [, collection, id] = url.pathname.split('/');
  if (!collection) return send(res, 400, { error: 'missing collection' });

  const target = { db: DIR, collection };

  try {
    // ---- list -------------------------------------------------------
    if (req.method === 'GET' && !id) {
      const limit = url.searchParams.get('limit');
      const rows = await db.run('find', {
        ...target,
        query: {},
        ...(limit ? { limit: Number(limit) } : {}),
      });
      return send(res, 200, rows);
    }

    // ---- read one ---------------------------------------------------
    if (req.method === 'GET' && id) {
      const doc = await db.run('find-one', { ...target, query: { _id: decodeURIComponent(id) } });
      return send(res, doc ? 200 : 404, doc ?? { error: 'not found' });
    }

    // ---- create -----------------------------------------------------
    if (req.method === 'POST' && !id) {
      const doc = await body(req);
      // The append path means this is a single write, not a full file rewrite.
      const out = await db.run('insert', { ...target, doc });
      return send(res, 201, { _id: out.insertedIds[0], ...doc, _id: out.insertedIds[0] });
    }

    // ---- update -----------------------------------------------------
    if ((req.method === 'PATCH' || req.method === 'PUT') && id) {
      const patch = await body(req);
      const out = await db.run('update-one', {
        ...target,
        query: { _id: decodeURIComponent(id) },
        update: { $set: patch },
        // `returning` gives back the affected document, like `findByIdAndUpdate`.
        returning: '*',
      });
      if (!out.modifiedCount && !out.matchedCount) return send(res, 404, { error: 'not found' });
      return send(res, 200, out.documents?.[0] ?? { updated: out.modifiedCount });
    }

    // ---- delete -----------------------------------------------------
    if (req.method === 'DELETE' && id) {
      const out = await db.run('delete-one', { ...target, query: { _id: decodeURIComponent(id) } });
      return send(res, out.deletedCount ? 200 : 404, out);
    }

    return send(res, 405, { error: `${req.method} not allowed` });
  } catch (err) {
    // Never leak a stack trace; the CLI's message is already user-facing.
    return send(res, 400, { error: err.message });
  }
});

server.listen(PORT, '0.0.0.0', () => {
  console.log(`REST API on http://localhost:${PORT}`);
  console.log(`data directory: ${DIR}`);
  if (!process.env.DB_DIR) {
    console.log('(temporary — set DB_DIR to persist)');
  }
});

const shutdown = () => {
  server.close();
  db.close();
  if (!process.env.DB_DIR) rmSync(DIR, { recursive: true, force: true });
  process.exit(0);
};
process.on('SIGINT', shutdown);
process.on('SIGTERM', shutdown);
