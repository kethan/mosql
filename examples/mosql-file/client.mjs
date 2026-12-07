// A thin client for `mosql-file --stdio`.
//
// `--stdio` keeps ONE process alive and answers one JSON command per line, so
// an app does not pay process startup per query (which is the difference
// between ~3 ms and ~30 ms for small reads on Linux).
//
// Protocol (verified against mosql-file/src/stdio.rs):
//   request : {"id":1,"db":"./shop","collection":"users","op":"find","query":{...}}
//   success : {"id":1,"ok":true,"data":[...]}
//   error   : {"id":1,"ok":false,"error":"..."}
//
// `"file": "./users.csv"` may replace `"db"` + `"collection"`.
//
// No dependencies: child_process + readline are Node builtins.

import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';

/**
 * Start a `--stdio` session.
 *
 * @param {{ bin?: string, onStderr?: (s: string) => void }} [opts]
 * @returns {{ run: (op: string, args?: object) => Promise<any>, close: () => void }}
 */
export function connect(opts = {}) {
  const bin = opts.bin || process.env.MOSQL_FILE || 'mosql-file';
  const child = spawn(bin, ['--stdio'], { stdio: ['pipe', 'pipe', 'pipe'] });

  const pending = new Map();
  let nextId = 1;
  let died = null;

  const rl = createInterface({ input: child.stdout });
  rl.on('line', (line) => {
    let res;
    try {
      res = JSON.parse(line);
    } catch {
      return; // not a protocol line; ignore
    }
    const slot = pending.get(res.id);
    if (!slot) return;
    pending.delete(res.id);
    if (res.ok) slot.resolve(res.data);
    else slot.reject(new Error(res.error));
  });

  // A binary that is missing or crashes must reject in-flight calls instead of
  // leaving them pending forever.
  child.on('error', (err) => {
    died = err;
    for (const [, slot] of pending) slot.reject(err);
    pending.clear();
  });
  child.on('exit', (code, signal) => {
    const why = died || new Error(`mosql-file exited (code ${code}, signal ${signal})`);
    for (const [, slot] of pending) slot.reject(why);
    pending.clear();
  });

  if (opts.onStderr) {
    createInterface({ input: child.stderr }).on('line', opts.onStderr);
  }

  return {
    /** Run one command; resolves with the `data` payload. */
    run(op, args = {}) {
      if (died) return Promise.reject(died);
      const id = nextId++;
      return new Promise((resolve, reject) => {
        pending.set(id, { resolve, reject });
        child.stdin.write(JSON.stringify({ id, ...args, op }) + '\n');
      });
    },
    close() {
      child.stdin.end();
      child.kill();
    },
  };
}
