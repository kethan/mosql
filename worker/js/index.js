// The Worker: the host half of the deployment.
//
// The authentication engine is a WebAssembly module, imported here at
// source phase so the platform compiles it once and hands over a
// `WebAssembly.Module`. The module has no bindings of its own — it cannot
// have any — so this script is what reaches the database, the cache, the
// bucket and the network on its behalf.
//
// The engine asks for things rather than doing them: it hands over a
// question, this script answers it, and the engine continues. The loop
// below is that conversation.
//
// Two imports are given to the module, under the name `host`:
// `host_now_ms` and `host_random`. They are the clock and the randomness,
// which a Worker has no other way to get.
//
// # What the deployment has
//
// The environment says what is bound, and the configuration below turns
// that into the three capabilities the engine knows about:
//
// | capability | the environment says | the engine gets |
// | --- | --- | --- |
// | database | `DATABASE_URL`, or a D1 binding | a serverless database, or D1 |
// | cache | `REDIS_URL`, or a KV binding | Redis, KV, or nothing |
// | blobs | `S3_BUCKET`, or an R2 binding | S3, R2, or nothing |
//
// The engine is told which, and asks for the operations it needs. What
// the host does with them is the host's business: KV is KV, R2 is R2, and
// an S3 request is signed here, where the credentials are.

import wasmModule from "./mosql_worker.wasm";

const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** The module, and the engine inside it, built once per isolate. */
let runtime = null;

/** The statuses the module answers with. */
const DONE = 0;
const ASK = 1;

/**
 * Build the module, and the engine inside it.
 *
 * The bindings are read from the environment the first time a request
 * arrives, because a Worker has no environment of its own until then.
 */
async function getRuntime(env) {
  if (runtime) return runtime;

  const instance = await WebAssembly.instantiate(wasmModule, {
    host: {
      host_now_ms: () => Date.now(),
      host_random: (ptr, len) => {
        // `getRandomValues` refuses a buffer of more than 64 KiB, so a
        // long buffer is filled in pieces.
        const memory = new Uint8Array(instance.exports.memory.buffer, ptr, len);
        for (let offset = 0; offset < len; offset += 65536) {
          crypto.getRandomValues(memory.subarray(offset, Math.min(offset + 65536, len)));
        }
      },
    },
  });
  const exports = instance.exports;

  const status = call(exports, "mosql_worker_init", JSON.stringify(configOf(env)));
  if (status !== DONE) {
    throw new Error(`the engine did not start: ${read(exports)}`);
  }
  runtime = { exports };
  return runtime;
}

/**
 * The configuration, as the engine reads it.
 *
 * Each of the three capabilities names its kind, and the host is what
 * turns that into a binding or a service.
 */
function configOf(env) {
  return {
    baseUrl: env.AUTH_BASE_URL || env.BETTER_AUTH_URL || "http://localhost:8787",
    secret: env.AUTH_SECRET || env.BETTER_AUTH_SECRET || "",
    allowedOrigins: (env.ALLOWED_ORIGINS || "")
      .split(",")
      .map((origin) => origin.trim())
      .filter(Boolean),
    database: databaseOf(env),
    cache: cacheOf(env),
    blobs: blobsOf(env),
  };
}

/** The database the deployment has. */
function databaseOf(env) {
  // A serverless database is named by its URL, and the engine speaks the
  // provider's protocol itself.
  if (env.DATABASE_URL) {
    return { kind: "sql", url: env.DATABASE_URL };
  }
  return { kind: "d1", binding: "DB" };
}

/** The cache the deployment has. */
function cacheOf(env) {
  if (env.REDIS_URL) {
    return { kind: "redis", url: env.REDIS_URL };
  }
  if (env.CACHE) {
    return { kind: "kv", binding: "CACHE" };
  }
  return { kind: "none" };
}

/** The bucket the deployment has. */
function blobsOf(env) {
  if (env.S3_BUCKET) {
    return { kind: "s3", store: "S3" };
  }
  if (env.BUCKET) {
    return { kind: "r2", binding: "BUCKET" };
  }
  return { kind: "none" };
}

/** Read what the module last said. */
function read(exports) {
  const length = exports.mosql_worker_alloc(4);
  const pointer = exports.mosql_worker_take(length);
  const size = new Uint32Array(exports.memory.buffer, length, 1)[0];
  if (!size) {
    exports.mosql_worker_free(length, 4);
    return "";
  }
  const text = decoder.decode(new Uint8Array(exports.memory.buffer, pointer, size));
  exports.mosql_worker_free(length, 4);
  return text;
}

/** Call one of the module's functions with a string, and say what it said. */
function call(exports, name, text) {
  const bytes = encoder.encode(text);
  const pointer = exports.mosql_worker_alloc(bytes.length);
  new Uint8Array(exports.memory.buffer, pointer, bytes.length).set(bytes);
  const status = exports[name](pointer, bytes.length);
  exports.mosql_worker_free(pointer, bytes.length);
  return status;
}

/** Call one of the module's functions with a string, and read the answer. */
function callAndRead(exports, name, text) {
  const bytes = encoder.encode(text);
  const pointer = exports.mosql_worker_alloc(bytes.length);
  new Uint8Array(exports.memory.buffer, pointer, bytes.length).set(bytes);
  const status = exports[name](pointer, bytes.length);
  exports.mosql_worker_free(pointer, bytes.length);
  return { status, text: read(exports) };
}

/** Answer the engine's question. */
async function answer(env, op) {
  try {
    return await perform(env, op);
  } catch (error) {
    // A failure is an answer: the engine decides what to do with it. The
    // cache treats one as a miss; the database turns one into an error.
    return { error: String(error && error.message ? error.message : error) };
  }
}

/** Answer the engine's question, and let a failure through. */
async function perform(env, op) {
  switch (op.kind) {
    case "query":
      return query(env, op);
    case "fetch":
      return fetchAnswer(op);
    case "cacheGet":
      return cacheGet(env, op);
    case "cachePut":
      return cachePut(env, op);
    case "cacheDelete":
      return cacheDelete(env, op);
    case "cacheList":
      return cacheList(env, op);
    case "blobGet":
      return blobGet(env, op);
    case "blobPut":
      return blobPut(env, op);
    case "blobDelete":
      return blobDelete(env, op);
    case "blobList":
      return blobList(env, op);
    case "socketConnect":
      return socketConnect(op);
    case "socketWrite":
      return socketWrite(op);
    case "socketRead":
      return socketRead();
    default:
      return { error: `the engine asked for something unknown: ${op.kind}` };
  }
}

// ------------------------------------------------------------------- cache ---

/** The KV namespace the engine named. */
function kvOf(env, op) {
  const namespace = env[op.cache];
  if (!namespace) {
    throw new Error(`this deployment has no ${op.cache} namespace`);
  }
  return namespace;
}

/** Read a cached value. */
async function cacheGet(env, op) {
  const namespace = kvOf(env, op);
  return { value: (await namespace.get(op.key, "text")) ?? null };
}

/** Write a cached value. */
async function cachePut(env, op) {
  const namespace = kvOf(env, op);
  await namespace.put(op.key, op.value, { expirationTtl: op.ttl });
  return {};
}

/** Remove a cached value. */
async function cacheDelete(env, op) {
  const namespace = kvOf(env, op);
  await namespace.delete(op.key);
  return {};
}

/** The keys under a prefix. */
async function cacheList(env, op) {
  const namespace = kvOf(env, op);
  const entries = await namespace.list({ prefix: op.prefix });
  return { keys: entries.keys.map((key) => key.name) };
}

// ------------------------------------------------------------------- blobs ---

/** The name of the S3 store, as the engine knows it. */
const S3_STORE = "S3";

/**
 * Is this the S3 store, rather than a bucket binding?
 *
 * A bucket binding is an object with `get`, `put` and `delete` on it.
 * The S3 store is a name the engine uses to say "sign it yourself".
 */
function isS3(op) {
  return op.store === S3_STORE;
}

/** Read a blob. */
async function blobGet(env, op) {
  if (isS3(op)) {
    const response = await s3Request(env, "GET", s3Path(env, op.key), null, null);
    if (response.status === 404) return { body: null };
    if (response.status >= 400) return { error: `the store answered ${response.status}` };
    return {
      body: toBase64(new Uint8Array(await response.arrayBuffer())),
      contentType: response.headers.get("content-type") || undefined,
    };
  }
  const bucket = bucketOf(env, op);
  const object = await bucket.get(op.key);
  if (!object) return { body: null };
  return {
    body: toBase64(new Uint8Array(await object.arrayBuffer())),
    contentType: object.httpMetadata ? object.httpMetadata.contentType : undefined,
  };
}

/** Write a blob. */
async function blobPut(env, op) {
  const body = fromBase64(op.body || "");
  if (isS3(op)) {
    const response = await s3Request(env, "PUT", s3Path(env, op.key), null, body, op.contentType);
    if (response.status >= 400) return { error: `the store answered ${response.status}` };
    return {};
  }
  const bucket = bucketOf(env, op);
  await bucket.put(op.key, body, {
    httpMetadata: op.contentType ? { contentType: op.contentType } : undefined,
  });
  return {};
}

/** Remove a blob. */
async function blobDelete(env, op) {
  if (isS3(op)) {
    const response = await s3Request(env, "DELETE", s3Path(env, op.key), null, null);
    if (response.status >= 400 && response.status !== 404) {
      return { error: `the store answered ${response.status}` };
    }
    return {};
  }
  const bucket = bucketOf(env, op);
  await bucket.delete(op.key);
  return {};
}

/** The keys under a prefix. */
async function blobList(env, op) {
  if (isS3(op)) {
    const query = `list-type=2&prefix=${encodeRfc3986(op.prefix || "")}`;
    const response = await s3Request(env, "GET", s3BucketPath(env), query, null, null);
    if (response.status >= 400) return { error: `the store answered ${response.status}` };
    const text = await response.text();
    // The listing is XML, and the keys are the only `<Key>` elements in
    // it: `<KeyCount>` and `<MaxKeys>` are different tags.
    const keys = [...text.matchAll(/<Key>([^<]*)<\/Key>/g)].map((match) => decodeXml(match[1]));
    return { keys };
  }
  const bucket = bucketOf(env, op);
  const objects = await bucket.list({ prefix: op.prefix });
  return { keys: objects.objects.map((object) => object.key) };
}

/** The bucket the engine named. */
function bucketOf(env, op) {
  const bucket = env[op.store];
  if (!bucket) {
    throw new Error(`this deployment has no ${op.store} bucket`);
  }
  return bucket;
}

// ---------------------------------------------------------------------- S3 ---

/** The path of the bucket, in the S3 service. */
function s3BucketPath(env) {
  return `/${encodeRfc3986(env.S3_BUCKET || "")}`;
}

/** The path of a key, in the S3 service. */
function s3Path(env, key) {
  const encoded = String(key || "")
    .split("/")
    .map(encodeRfc3986)
    .join("/");
  return `${s3BucketPath(env)}/${encoded}`;
}

/**
 * Make a signed request to an S3 service.
 *
 * The signature is the one Amazon calls Signature Version 4: a hash of
 * the request, a hash of that hash under a key that is itself derived
 * from the secret, and the result in an `Authorization` header. The
 * credentials never leave this file — the engine asks for a blob, and
 * the host signs the request that gets it.
 */
async function s3Request(env, method, path, query, body, contentType) {
  const region = env.S3_REGION || "us-east-1";
  const base = (env.S3_ENDPOINT || `https://s3.${region}.amazonaws.com`).replace(/\/+$/, "");
  const url = `${base}${path}${query ? `?${query}` : ""}`;
  const accessKeyId = env.S3_ACCESS_KEY_ID || "";
  const secretAccessKey = env.S3_SECRET_ACCESS_KEY || "";

  // The body is bytes: a blob is not text, and the service is given
  // exactly the bytes that were stored.
  const payload = body == null ? new Uint8Array(0) : body;
  const payloadHash = await sha256Hex(payload);
  const amzDate = new Date().toISOString().replace(/[:-]|\.\d{3}/g, "");
  const dateStamp = amzDate.slice(0, 8);

  const headers = {
    "x-amz-content-sha256": payloadHash,
    "x-amz-date": amzDate,
  };
  if (contentType) headers["content-type"] = contentType;
  const names = Object.keys(headers).sort();
  // The host is signed, but it is not sent: the runtime sets it from the
  // URL, and the service reads the same value off the request line.
  const signedHeaders = ["host", ...names].join(";");
  const canonicalHeaders = [
    `host:${new URL(url).host}`,
    ...names.map((name) => `${name}:${headers[name]}`),
  ]
    .map((line) => `${line}\n`)
    .join("");

  const canonicalRequest = [
    method,
    path,
    query || "",
    canonicalHeaders,
    signedHeaders,
    payloadHash,
  ].join("\n");

  const scope = `${dateStamp}/${region}/s3/aws4_request`;
  const stringToSign = [
    "AWS4-HMAC-SHA256",
    amzDate,
    scope,
    await sha256Hex(encoder.encode(canonicalRequest)),
  ].join("\n");

  const key = await hmac(encoder.encode(`AWS4${secretAccessKey}`), encoder.encode(dateStamp));
  const regional = await hmac(key, encoder.encode(region));
  const service = await hmac(regional, encoder.encode("s3"));
  const signing = await hmac(service, encoder.encode("aws4_request"));
  const signature = toHex(await hmac(signing, encoder.encode(stringToSign)));

  const authorization =
    `AWS4-HMAC-SHA256 Credential=${accessKeyId}/${scope}, ` +
    `SignedHeaders=${signedHeaders}, Signature=${signature}`;

  return fetch(url, {
    method,
    headers: { ...headers, authorization },
    body: method === "GET" || method === "DELETE" ? undefined : payload,
  });
}

/** The SHA-256 of some bytes, as hex. */
async function sha256Hex(bytes) {
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return toHex(new Uint8Array(digest));
}

/** An HMAC-SHA-256 of some bytes. */
async function hmac(key, data) {
  const cryptoKey = await crypto.subtle.importKey(
    "raw",
    key,
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"]
  );
  return new Uint8Array(await crypto.subtle.sign("HMAC", cryptoKey, data));
}

/** Some bytes, as hex. */
function toHex(bytes) {
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

// ------------------------------------------------------------------ base64 ---

/** The base64 alphabet, RFC 4648. */
const BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/**
 * Some bytes, as base64.
 *
 * A blob is bytes, and the line to the engine is JSON — which is text.
 * So the body travels as base64, and a byte that is not a character
 * survives the trip unchanged.
 *
 * The alphabet is written out here rather than reached for through
 * `btoa`, so that the encoding is the same everywhere the host runs.
 */
function toBase64(bytes) {
  let out = "";
  for (let index = 0; index < bytes.length; index += 3) {
    const rest = bytes.length - index;
    const n = (bytes[index] << 16) | ((rest > 1 ? bytes[index + 1] : 0) << 8) | (rest > 2 ? bytes[index + 2] : 0);
    out += BASE64[(n >> 18) & 63];
    out += BASE64[(n >> 12) & 63];
    out += rest > 1 ? BASE64[(n >> 6) & 63] : "=";
    out += rest > 2 ? BASE64[n & 63] : "=";
  }
  return out;
}

/** Some base64, as bytes. */
function fromBase64(text) {
  const bytes = new Uint8Array(Math.floor((text.length * 3) / 4));
  let written = 0;
  let buffer = 0;
  let bits = 0;
  for (const character of text) {
    if (character === "=") break;
    const value = BASE64.indexOf(character);
    if (value < 0) continue;
    buffer = (buffer << 6) | value;
    bits += 6;
    if (bits >= 8) {
      bits -= 8;
      bytes[written] = (buffer >> bits) & 0xff;
      written += 1;
    }
  }
  return bytes.subarray(0, written);
}

/** Percent-encode a name the way RFC 3986 says. */
function encodeRfc3986(text) {
  return encodeURIComponent(text).replace(
    /[!'()*]/g,
    (character) => `%${character.charCodeAt(0).toString(16).toUpperCase()}`
  );
}

/** The five XML entities, and the numbers. */
function decodeXml(text) {
  return text
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&");
}

// --------------------------------------------------------------- database ---

/** Run a statement against the database. */
async function query(env, op) {
  const database = env[op.database];
  if (!database) {
    return { error: `this deployment has no ${op.database} database` };
  }
  const statement = database.prepare(op.sql);
  const bound = op.params && op.params.length ? statement.bind(...op.params.map(bindable)) : statement;
  try {
    if (op.rows) {
      const result = await bound.all();
      const rows = (result.results || []).map((row) => ({
        columns: Object.keys(row),
        values: Object.values(row),
      }));
      return { rows, changes: changesOf(result) };
    }
    const result = await bound.run();
    return { rows: [], changes: changesOf(result) };
  } catch (error) {
    return { error: String(error && error.message ? error.message : error) };
  }
}

/** How many rows a statement changed. */
function changesOf(result) {
  const changes = result && result.meta ? result.meta.changes : undefined;
  return typeof changes === "number" ? changes : 0;
}

/** A value the database will accept. */
function bindable(value) {
  if (value === null || value === undefined) return null;
  if (typeof value === "boolean" || typeof value === "number" || typeof value === "string") {
    return value;
  }
  return JSON.stringify(value);
}

// ----------------------------------------------------------------- socket ---

/** The open socket, if there is one. */
let socket = null;

/** Open a socket to a host. */
async function socketConnect(op) {
  // The socket API is imported lazily, so a deployment that never uses
  // Redis does not need it.
  const { connect } = await import("cloudflare:sockets");
  socket = connect(`${op.host}:${op.port}`);
  socket.opened.catch(() => {});
  return {};
}

/** Write some bytes to the socket. */
async function socketWrite(op) {
  if (!socket) {
    return { error: "no socket is open" };
  }
  const writer = socket.writable.getWriter();
  await writer.write(encoder.encode(op.data || ""));
  writer.releaseLock();
  return {};
}

/** Read whatever the socket has. */
async function socketRead() {
  if (!socket) {
    return { error: "no socket is open" };
  }
  const reader = socket.readable.getReader();
  const { value, done } = await reader.read();
  reader.releaseLock();
  if (done || !value) {
    return { data: "", eof: true };
  }
  return { data: decoder.decode(value), eof: false };
}

// ------------------------------------------------------------------ fetch ---

/** Make an outbound request. */
async function fetchAnswer(op) {
  try {
    const response = await fetch(op.url, {
      method: op.method || "GET",
      headers: Object.fromEntries(op.headers || []),
      body: op.body ? op.body : undefined,
    });
    return {
      status: response.status,
      headers: [...response.headers].map(([name, value]) => [name, value]),
      body: await response.text(),
    };
  } catch (error) {
    return { error: String(error && error.message ? error.message : error) };
  }
}

export default {
  async fetch(request, env) {
    const { exports } = await getRuntime(env);
    const url = new URL(request.url);
    const payload = {
      method: request.method,
      path: url.pathname,
      query: [...url.searchParams].map(([name, value]) => [name, value]),
      headers: [...request.headers].map(([name, value]) => [name, value]),
      body: await request.text(),
      remote: remoteOf(request),
    };

    let { status, text } = callAndRead(exports, "mosql_worker_run", JSON.stringify(payload));
    while (status === ASK) {
      const op = JSON.parse(text);
      const reply = await answer(env, op);
      ({ status, text } = callAndRead(exports, "mosql_worker_resume", JSON.stringify(reply)));
    }
    if (status !== DONE) {
      return Response.json({ code: "INTERNAL_ERROR", message: text || "the engine failed" }, { status: 500 });
    }

    const response = JSON.parse(text);
    const headers = new Headers(response.headers || []);
    if (!headers.has("content-type")) {
      headers.set("content-type", "application/json");
    }
    return new Response(response.body ?? "", {
      status: response.status,
      headers,
    });
  },
};

/** Where the request came from. */
function remoteOf(request) {
  const address = request.headers.get("cf-connecting-ip") || request.headers.get("x-forwarded-for");
  if (!address) return "0.0.0.0:0";
  const first = address.split(",")[0].trim();
  // An IPv6 address needs brackets before a port can be added to it.
  return first.includes(":") ? `[${first}]:0` : `${first}:0`;
}
