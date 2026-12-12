// examples/app.ts — scriptc demo entrypoint: exercises the tiny_net FFI
// client, static server routes, and streaming filesystem copy.
//
// Usage: app [port]   (default 8099; a `tiny-net serve` must be running)

import {
  TinyClient,
  TinyFile,
  streamCopy,
  decode,
  encode,
} from "../src/index.ts";

let failures: number = 0;

function check(name: string, ok: boolean, detail: string): void {
  if (ok) {
    console.log("ok - " + name);
  } else {
    failures++;
    console.log("FAIL - " + name + " :: " + detail);
  }
}

function argPort(): number {
  const raw: string[] = process.argv;
  if (raw.length > 2) {
    const n: number = parseInt(raw[2], 10);
    if (!isNaN(n) && n > 0 && n < 65536) return n;
  }
  return 8099;
}

const port: number = argPort();

// --- 1. streaming filesystem copy -----------------------------------------
const copied: bigint = streamCopy("examples/www/index.html", "dist/index.copy.html");
check("stream_copy returns length", copied > 0n, "copied=" + copied.toString());

const a: TinyFile | null = TinyFile.openRead("examples/www/index.html");
const b: TinyFile | null = TinyFile.openRead("dist/index.copy.html");
let sameBytes: boolean = false;
if (a !== null && b !== null) {
  const ba: Uint8Array = a.read(65536);
  const bb: Uint8Array = b.read(65536);
  sameBytes = ba.length === bb.length;
  if (sameBytes) {
    for (let i: number = 0; i < ba.length; i++) {
      if (ba[i] !== bb[i]) {
        sameBytes = false;
        break;
      }
    }
  }
  a.close();
  b.close();
}
check("copied file is byte-identical", sameBytes, "mismatch or missing handles");

// --- 2. HTTP client against the pure-Zig server ----------------------------
const client: TinyClient = new TinyClient("127.0.0.1", port, false, 5000);

const ping = client.get("/ping");
check("GET /ping -> 200 pong", ping.status === 200 && ping.text() === "pong\n",
  "status=" + ping.status + " body=" + ping.text());

const index = client.get("/");
check("GET / -> 200 index.html", index.status === 200 && index.text().indexOf("<h1>tiny_net</h1>") >= 0,
  "status=" + index.status + " len=" + index.fullLength);

const missing = client.get("/no-such-file.txt");
check("GET missing -> 404", missing.status === 404, "status=" + missing.status);

const traversal = client.get("/../secret.txt");
check("GET traversal -> 403", traversal.status === 403, "status=" + traversal.status);

const echoBody: Uint8Array = encode('{"hello":"world"}');
const echo = client.post("/echo", echoBody, "application/json");
check("POST /echo -> 200 round-trip", echo.status === 200 && echo.text() === '{"hello":"world"}',
  "status=" + echo.status + " body=" + echo.text());

const head = client.head("/ping");
check("HEAD /ping -> 200 empty body", head.status === 200 && head.fullLength === 0,
  "status=" + head.status + " full=" + head.fullLength);

const data = client.get("/data.json");
check("GET /data.json -> 200 json mime served",
  data.status === 200 && data.text().indexOf('"tiny":true') >= 0,
  "status=" + data.status + " body=" + data.text());

if (failures > 0) {
  throw new Error(failures + " check(s) failed");
}
console.log("all checks passed (port " + port + ")");
