// tiny-net.js — single-file Node.js / Bun binding for the tiny-net C-ABI.
//
// Loads the committed dynamic library for the current platform from ./dist/:
//   linux-x64     dist/libtiny_net.so
//   linux-arm64   dist/libtiny_net_arm.so   (build it on an arm64 host)
//   darwin-arm64  dist/libtiny_net.dylib    (build it on a macOS host)
//   darwin-x64     dist/libtiny_net_x64.dylib(build it on a macOS host)
//   win32-x64      dist/libtiny_net.dll
//
// Runtime support — zero config on Bun, one dependency on Node:
//   Bun   → Bun.dlopen (built in)
//   Node  → koffi      (npm install koffi)
//
// The API is a 1:1 port of src/index.ts (the scriptc wrapper), so the same
// mental model works in both worlds: TinyClient (HTTPS via system libcurl),
// serve() (blocking TCP accept loop), TinyFile/streamCopy (filesystem).
//
// Usage (ESM):
//   import { TinyClient, serve } from "./tiny-net.js";
//   const res = new TinyClient("github.com", 443, true, 10_000).get("/");
//   console.log(res.status, res.text().length);
//
// Notes:
//   * serve() BLOCKS the thread (native accept loop) — run it in a child
//     process or worker if the app does anything else.
//   * Strings cross as UTF-8 (ptr,len) pairs; bodies as raw bytes.
//   * Handles and file sizes (C i64) come back as Number — safe, they never
//     approach 2^53. Internally the binding passes them as BigInt.

const ENCODER = new TextEncoder();
const DECODER = new TextDecoder();

// ---------------------------------------------------------------------------
// Library resolution
// ---------------------------------------------------------------------------

const PLATFORM_LIB = {
  "linux-x64": "libtiny_net.so",
  "linux-arm64": "libtiny_net_arm.so",
  "darwin-arm64": "libtiny_net.dylib",
  "darwin-x64": "libtiny_net_x64.dylib",
  "win32-x64": "libtiny_net.dll",
};

function libPath() {
  const key = `${process.platform}-${process.arch}`;
  const name = PLATFORM_LIB[key];
  if (!name) {
    throw new Error(
      `tiny-net: no prebuilt library for ${key} (have: ${Object.keys(PLATFORM_LIB).join(", ")}). ` +
        `Build one with ./build.sh (requires zig).`,
    );
  }
  const url = new URL(`./dist/${name}`, import.meta.url);
  const path = url.pathname.replace(/^\/([A-Za-z]:)/, "$1"); // windows drive letters
  try {
    if (typeof process !== "undefined" && process.getBuiltinModule) {
      const fs = process.getBuiltinModule("node:fs");
      if (!fs.existsSync(path)) throw new Error("missing");
    }
  } catch {
    throw new Error(
      `tiny-net: ${path} not found — run ./build.sh (needs zig) to produce it, ` +
        `or restore the committed file from the repo.`,
    );
  }
  return path;
}

// ---------------------------------------------------------------------------
// FFI loader: Bun.dlopen | koffi
// ---------------------------------------------------------------------------

const IS_BUN = typeof Bun !== "undefined" && typeof Bun.dlopen === "function";

/** Raw C function table; both runtimes expose { fnName(...args) }. */
const raw = (() => {
  const path = libPath();

  if (IS_BUN) {
    const lib = Bun.dlopen(path, {
      // fs
      tn_fs_open_read: { args: ["void*", "unsigned long long"], returns: "long long" },
      tn_fs_open_write: { args: ["void*", "unsigned long long"], returns: "long long" },
      tn_fs_read: { args: ["long long", "void*", "unsigned long long"], returns: "int" },
      tn_fs_write: { args: ["long long", "void*", "unsigned long long"], returns: "int" },
      tn_fs_close: { args: ["long long"], returns: "void" },
      tn_fs_stream_copy: {
        args: ["void*", "unsigned long long", "void*", "unsigned long long"],
        returns: "long long",
      },
      // http client
      tn_http_request: {
        args: [
          "void*", // method (ptr,len)
          "unsigned long long",
          "bool", // is_https
          "void*", // host
          "unsigned long long",
          "unsigned int", // port
          "void*", // path
          "unsigned long long",
          "void*", // headers
          "unsigned long long",
          "void*", // body
          "unsigned long long",
          "unsigned int", // timeout_ms
          "void*", // out
          "unsigned long long", // out_cap
        ],
        returns: "int",
      },
      tn_http_last_body_len: { args: [], returns: "int" },
      // server
      tn_server_listen: { args: ["unsigned int"], returns: "long long" },
      tn_server_accept: { args: ["long long"], returns: "long long" },
      tn_server_recv_request: {
        args: [
          "long long",
          "void*",
          "unsigned long long",
          "void*",
          "unsigned long long",
          "void*",
          "unsigned long long",
          "void*",
          "unsigned long long",
        ],
        returns: "int",
      },
      tn_server_respond: {
        args: ["long long", "unsigned int", "void*", "unsigned long long"],
        returns: "int",
      },
      tn_server_respond_typed: {
        args: ["long long", "unsigned int", "void*", "unsigned long long", "void*", "unsigned long long"],
        returns: "int",
      },
      tn_server_send_file: {
        args: ["long long", "void*", "unsigned long long", "void*", "unsigned long long", "bool"],
        returns: "int",
      },
      tn_server_close: { args: ["long long"], returns: "void" },
    });
    return lib.symbols;
  }

  // Node: koffi (one optional dependency — npm install koffi)
  let koffi;
  try {
    const { createRequire } = process.getBuiltinModule("node:module");
    koffi = createRequire(import.meta.url)("koffi");
  } catch (e) {
    throw new Error(
      "tiny-net on Node.js needs koffi: npm install koffi  " +
        `(Bun needs nothing — Bun.dlopen is built in.) [${e.message}]`,
    );
  }
  const lib = koffi.load(path);
  const P = "void*";
  const U64 = "uint64";
  const U32 = "uint32";
  const I32 = "int32";
  const I64 = "int64";
  return {
    tn_fs_open_read: lib.func("tn_fs_open_read", I64, [P, U64]),
    tn_fs_open_write: lib.func("tn_fs_open_write", I64, [P, U64]),
    tn_fs_read: lib.func("tn_fs_read", I32, [I64, P, U64]),
    tn_fs_write: lib.func("tn_fs_write", I32, [I64, P, U64]),
    tn_fs_close: lib.func("tn_fs_close", "void", [I64]),
    tn_fs_stream_copy: lib.func("tn_fs_stream_copy", I64, [P, U64, P, U64]),
    tn_http_request: lib.func("tn_http_request", I32, [
      P, U64, "bool", P, U64, U32, P, U64, P, U64, P, U64, U32, P, U64,
    ]),
    tn_http_last_body_len: lib.func("tn_http_last_body_len", I32, []),
    tn_server_listen: lib.func("tn_server_listen", I64, [U32]),
    tn_server_accept: lib.func("tn_server_accept", I64, [I64]),
    tn_server_recv_request: lib.func("tn_server_recv_request", I32, [
      I64, P, U64, P, U64, P, U64, P, U64,
    ]),
    tn_server_respond: lib.func("tn_server_respond", I32, [I64, U32, P, U64]),
    tn_server_respond_typed: lib.func("tn_server_respond_typed", I32, [I64, U32, P, U64, P, U64]),
    tn_server_send_file: lib.func("tn_server_send_file", I32, [I64, P, U64, P, U64, "bool"]),
    tn_server_close: lib.func("tn_server_close", "void", [I64]),
  };
})();

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/** UTF-8 encode a string into a fresh byte array. */
export function encode(s) {
  return ENCODER.encode(s);
}

/** Decode bytes as UTF-8. */
export function decode(b) {
  return DECODER.decode(b);
}

/** (ptr,len) argument pair — null for empty so zig never sees a dangling ptr. */
function cbytes(u8) {
  return u8 && u8.length > 0 ? [u8, u8.length] : [null, 0];
}

function cstr(s) {
  return cbytes(ENCODER.encode(s));
}

/**
 * (ptr,len) pair for the HTTP method: the buffer carries a trailing NUL so the
 * core can hand method.ptr straight to curl/CFNetwork as a C string, while the
 * reported length stays exact so `eql(method, "HEAD")` checks keep working.
 */
function cmethod(s) {
  const b = ENCODER.encode(s);
  const padded = new Uint8Array(b.length + 1); // last byte is already 0
  padded.set(b);
  return [padded, b.length];
}

/** Measure a NUL-terminated field inside a fixed recv buffer. */
function cstrlen(buf) {
  let n = 0;
  while (n < buf.length && buf[n] !== 0) n++;
  return n;
}

// ---------------------------------------------------------------------------
// Filesystem (C-ABI backed)
// ---------------------------------------------------------------------------

export class TinyFile {
  /** @param {bigint} handle */
  constructor(handle) {
    this.handle = handle;
  }

  /** @param {string} path */
  static openRead(path) {
    const [p, n] = cstr(path);
    const h = Number(raw.tn_fs_open_read(p, BigInt(n)));
    return h < 0 ? null : new TinyFile(h);
  }

  /** @param {string} path */
  static openWrite(path) {
    const [p, n] = cstr(path);
    const h = Number(raw.tn_fs_open_write(p, BigInt(n)));
    return h < 0 ? null : new TinyFile(h);
  }

  /** @param {number} cap @returns {Uint8Array} */
  read(cap) {
    const buf = new Uint8Array(cap);
    const n = raw.tn_fs_read(BigInt(this.handle), buf, BigInt(cap));
    return n <= 0 ? new Uint8Array(0) : buf.subarray(0, n);
  }

  /** @param {Uint8Array} data */
  writeAll(data) {
    const [p, n] = cbytes(data);
    return raw.tn_fs_write(BigInt(this.handle), p, BigInt(n)) === data.length;
  }

  close() {
    raw.tn_fs_close(BigInt(this.handle));
    this.handle = -1;
  }
}

/** Zero-copy streaming copy (128 KB sequential buffer inside the core). */
export function streamCopy(src, dst) {
  const [sp, sn] = cstr(src);
  const [dp, dn] = cstr(dst);
  return Number(raw.tn_fs_stream_copy(sp, BigInt(sn), dp, BigInt(dn)));
}

// ---------------------------------------------------------------------------
// HTTP client (system libcurl does the TLS)
// ---------------------------------------------------------------------------

export class HttpResponse {
  /** @param {number} status @param {Uint8Array} body @param {number} fullLength */
  constructor(status, body, fullLength) {
    this.status = status;
    this.body = body;
    this.fullLength = fullLength;
  }

  get truncated() {
    return this.fullLength > this.body.length;
  }

  text() {
    return decode(this.body);
  }
}

export class TinyClient {
  /**
   * @param {string} host @param {number} port @param {boolean} secure
   * @param {number} timeoutMs
   */
  constructor(host, port, secure, timeoutMs) {
    this.host = host;
    this.port = port;
    this.secure = secure;
    this.timeoutMs = timeoutMs;
  }

  /**
   * @param {string} method @param {string} path @param {string} headers
   * @param {Uint8Array} body @param {number} outCap
   * @returns {HttpResponse}
   */
  request(method, path, headers, body, outCap) {
    const out = new Uint8Array(outCap);
    const [mp, mn] = cmethod(method);
    const [hp, hn] = cstr(this.host);
    const [pp, pn] = cstr(path);
    const [gp, gn] = cstr(headers);
    const [bp, bn] = cbytes(body);
    const status = raw.tn_http_request(
      mp, BigInt(mn),
      this.secure,
      hp, BigInt(hn),
      this.port >>> 0,
      pp, BigInt(pn),
      gp, BigInt(gn),
      bp, BigInt(bn),
      this.timeoutMs >>> 0,
      out, BigInt(outCap),
    );
    const full = raw.tn_http_last_body_len();
    if (status < 100) return new HttpResponse(status, new Uint8Array(0), 0);
    const n = full < outCap ? full : outCap;
    return new HttpResponse(status, out.subarray(0, n), full);
  }

  /** @param {string} path */
  get(path) {
    return this.request("GET", path, "", new Uint8Array(0), 65536);
  }

  /** @param {string} path */
  head(path) {
    return this.request("HEAD", path, "", new Uint8Array(0), 1024);
  }

  /**
   * @param {string} path @param {Uint8Array} body @param {string} contentType
   */
  post(path, body, contentType) {
    return this.request("POST", path, "Content-Type: " + contentType + "\r\n", body, 65536);
  }
}

// ---------------------------------------------------------------------------
// HTTP server (blocking accept loop)
// ---------------------------------------------------------------------------

export class NetRequest {
  /**
   * @param {bigint} client @param {string} method @param {string} path
   * @param {string} query @param {Uint8Array} body @param {string} root
   */
  constructor(client, method, path, query, body, root) {
    this.client = client;
    this.method = method;
    this.path = path;
    this.query = query;
    this.body = body;
    this.root = root;
  }

  /** @param {number} status @param {string} body */
  text(status, body) {
    const [bp, bn] = cstr(body);
    raw.tn_server_respond_typed(this.client, status >>> 0, bp, BigInt(bn), ...cstr("text/plain; charset=utf-8"));
  }

  /** @param {number} status @param {string} body */
  json(status, body) {
    const [bp, bn] = cstr(body);
    raw.tn_server_respond_typed(this.client, status >>> 0, bp, BigInt(bn), ...cstr("application/json; charset=utf-8"));
  }

  /** Serve a file from root with MIME + traversal protection. */
  serveStatic() {
    const [rp, rn] = cstr(this.root);
    const [pp, pn] = cstr(this.path);
    raw.tn_server_send_file(this.client, rp, BigInt(rn), pp, BigInt(pn), this.method === "HEAD");
  }
}

/**
 * Blocking accept loop. The handler receives one NetRequest per connection
 * and must answer it (text/json/serveStatic). Returns only on accept failure.
 * @param {number} port
 * @param {string} root
 * @param {(req: NetRequest) => void} handler
 * @returns {number}
 */
export function serve(port, root, handler) {
  const listener = raw.tn_server_listen(port >>> 0);
  if (listener < 0n) return -1;
  const methodBuf = new Uint8Array(16);
  const pathBuf = new Uint8Array(2048);
  const queryBuf = new Uint8Array(1024);
  const bodyBuf = new Uint8Array(65536);
  for (;;) {
    const client = raw.tn_server_accept(listener);
    if (client < 0n) {
      raw.tn_server_close(listener);
      return -2;
    }
    const rc = raw.tn_server_recv_request(
      client,
      methodBuf, BigInt(methodBuf.length),
      pathBuf, BigInt(pathBuf.length),
      queryBuf, BigInt(queryBuf.length),
      bodyBuf, BigInt(bodyBuf.length),
    );
    if (rc < 0) {
      const [bp, bn] = cstr("bad request\n");
      raw.tn_server_respond(client, 400, bp, BigInt(bn));
      raw.tn_server_close(client);
      continue;
    }
    const req = new NetRequest(
      client,
      decode(methodBuf.subarray(0, cstrlen(methodBuf))),
      decode(pathBuf.subarray(0, cstrlen(pathBuf))),
      decode(queryBuf.subarray(0, cstrlen(queryBuf))),
      bodyBuf.subarray(0, rc),
      root,
    );
    handler(req);
    raw.tn_server_close(client);
  }
}
