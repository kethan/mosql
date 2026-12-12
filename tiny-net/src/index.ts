// index.ts — 100% static TypeScript wrapper for the tiny_net C-ABI object.
//
// Every declaration maps 1:1 to a scriptc FFI manifest ABI class:
//   string -> UTF-8 (ptr,len) pair, bytes/mutable-bytes -> Uint8Array (ptr,len),
//   i64 -> bigint (ffi_format 7), bool -> uint8, u32/i32 -> number.
//
// Coverage rule: `scriptc coverage <entry> --ffi <manifest>` must stay at
// 100% static with zero dynamic-tier statements.

declare function tn_fs_open_read(path: string): bigint;
declare function tn_fs_open_write(path: string): bigint;
declare function tn_fs_read(handle: bigint, buf: Uint8Array): number;
declare function tn_fs_write(handle: bigint, data: Uint8Array): number;
declare function tn_fs_close(handle: bigint): void;
declare function tn_fs_stream_copy(src: string, dst: string): bigint;

declare function tn_http_request(
  method: string,
  is_https: boolean,
  host: string,
  port: number,
  path: string,
  headers: string,
  body: Uint8Array,
  timeout_ms: number,
  out: Uint8Array,
): number;
declare function tn_http_last_body_len(): number;

declare function tn_server_listen(port: number): bigint;
declare function tn_server_accept(listen_handle: bigint): bigint;
declare function tn_server_recv_request(
  client: bigint,
  method_buf: Uint8Array,
  path_buf: Uint8Array,
  query_buf: Uint8Array,
  body_buf: Uint8Array,
): number;
declare function tn_server_respond(client: bigint, status: number, body: Uint8Array): number;
declare function tn_server_respond_typed(
  client: bigint,
  status: number,
  body: Uint8Array,
  content_type: string,
): number;
declare function tn_server_send_file(
  client: bigint,
  root: string,
  path: string,
  is_head: boolean,
): number;
declare function tn_server_close(handle: bigint): void;

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

const ENCODER = new TextEncoder();
const DECODER = new TextDecoder();

/** UTF-8 encode a string into a fresh byte array. */
export function encode(s: string): Uint8Array {
  return ENCODER.encode(s);
}

/** Decode bytes as UTF-8. */
export function decode(b: Uint8Array): string {
  return DECODER.decode(b);
}

/** Measure a NUL-terminated field inside a fixed recv buffer. */
function cstrlen(buf: Uint8Array): number {
  let n: number = 0;
  while (n < buf.length && buf[n] !== 0) n++;
  return n;
}

// ---------------------------------------------------------------------------
// Filesystem (C-ABI backed)
// ---------------------------------------------------------------------------

export class TinyFile {
  handle: bigint;

  constructor(handle: bigint) {
    this.handle = handle;
  }

  static openRead(path: string): TinyFile | null {
    const h: bigint = tn_fs_open_read(path);
    if (h < 0n) return null;
    return new TinyFile(h);
  }

  static openWrite(path: string): TinyFile | null {
    const h: bigint = tn_fs_open_write(path);
    if (h < 0n) return null;
    return new TinyFile(h);
  }

  read(cap: number): Uint8Array {
    const buf: Uint8Array = new Uint8Array(cap);
    const n: number = tn_fs_read(this.handle, buf);
    if (n <= 0) return new Uint8Array(0);
    return buf.subarray(0, n);
  }

  writeAll(data: Uint8Array): boolean {
    return tn_fs_write(this.handle, data) === data.length;
  }

  close(): void {
    tn_fs_close(this.handle);
    this.handle = -1n;
  }
}

/** Zero-copy streaming copy (128 KB sequential buffer inside the core). */
export function streamCopy(src: string, dst: string): bigint {
  return tn_fs_stream_copy(src, dst);
}

// ---------------------------------------------------------------------------
// HTTP client
// ---------------------------------------------------------------------------

export class HttpResponse {
  status: number;
  body: Uint8Array;
  fullLength: number;

  constructor(status: number, body: Uint8Array, fullLength: number) {
    this.status = status;
    this.body = body;
    this.fullLength = fullLength;
  }

  get truncated(): boolean {
    return this.fullLength > this.body.length;
  }

  text(): string {
    return decode(this.body);
  }
}

export class TinyClient {
  host: string;
  port: number;
  secure: boolean;
  timeoutMs: number;

  constructor(host: string, port: number, secure: boolean, timeoutMs: number) {
    this.host = host;
    this.port = port;
    this.secure = secure;
    this.timeoutMs = timeoutMs;
  }

  request(
    method: string,
    path: string,
    headers: string,
    body: Uint8Array,
    outCap: number,
  ): HttpResponse {
    const out: Uint8Array = new Uint8Array(outCap);
    const status: number = tn_http_request(
      method,
      this.secure,
      this.host,
      this.port,
      path,
      headers,
      body,
      this.timeoutMs,
      out,
    );
    const full: number = tn_http_last_body_len();
    if (status < 100) {
      return new HttpResponse(status, new Uint8Array(0), 0);
    }
    const n: number = full < outCap ? full : outCap;
    return new HttpResponse(status, out.subarray(0, n), full);
  }

  get(path: string): HttpResponse {
    return this.request("GET", path, "", new Uint8Array(0), 65536);
  }

  head(path: string): HttpResponse {
    return this.request("HEAD", path, "", new Uint8Array(0), 1024);
  }

  post(path: string, body: Uint8Array, contentType: string): HttpResponse {
    const headers: string = "Content-Type: " + contentType + "\r\n";
    return this.request("POST", path, headers, body, 65536);
  }
}

// ---------------------------------------------------------------------------
// HTTP server
// ---------------------------------------------------------------------------

export class NetRequest {
  client: bigint;
  method: string;
  path: string;
  query: string;
  body: Uint8Array;
  root: string;

  constructor(
    client: bigint,
    method: string,
    path: string,
    query: string,
    body: Uint8Array,
    root: string,
  ) {
    this.client = client;
    this.method = method;
    this.path = path;
    this.query = query;
    this.body = body;
    this.root = root;
  }

  text(status: number, body: string): void {
    tn_server_respond_typed(this.client, status, encode(body), "text/plain; charset=utf-8");
  }

  json(status: number, body: string): void {
    tn_server_respond_typed(this.client, status, encode(body), "application/json; charset=utf-8");
  }

  /** Serve a file from root with MIME + traversal protection. */
  serveStatic(): void {
    tn_server_send_file(this.client, this.root, this.path, this.method === "HEAD");
  }
}

/**
 * Blocking accept loop. The handler receives one NetRequest per connection
 * and must answer it (text/json/serveStatic). Returns only on accept failure.
 */
export function serve(
  port: number,
  root: string,
  handler: (req: NetRequest) => void,
): number {
  const listener: bigint = tn_server_listen(port);
  if (listener < 0n) return -1;
  const methodBuf: Uint8Array = new Uint8Array(16);
  const pathBuf: Uint8Array = new Uint8Array(2048);
  const queryBuf: Uint8Array = new Uint8Array(1024);
  const bodyBuf: Uint8Array = new Uint8Array(65536);
  while (true) {
    const client: bigint = tn_server_accept(listener);
    if (client < 0n) {
      tn_server_close(listener);
      return -2;
    }
    const rc: number = tn_server_recv_request(client, methodBuf, pathBuf, queryBuf, bodyBuf);
    if (rc < 0) {
      tn_server_respond(client, 400, encode("bad request\n"));
      tn_server_close(client);
      continue;
    }
    const method: string = decode(methodBuf.subarray(0, cstrlen(methodBuf)));
    const path: string = decode(pathBuf.subarray(0, cstrlen(pathBuf)));
    const query: string = decode(queryBuf.subarray(0, cstrlen(queryBuf)));
    const req: NetRequest = new NetRequest(
      client,
      method,
      path,
      query,
      bodyBuf.subarray(0, rc),
      root,
    );
    handler(req);
    tn_server_close(client);
  }
}
