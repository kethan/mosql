# tiny-net

Zero-install networking core (filesystem + HTTP client + TCP server) behind a
stable C ABI. The Zig core lives in `src/tiny_net.zig`; this directory carries
the compiled artifacts and the JavaScript binding.

## Use it from Node.js / Bun — one file

```js
import { TinyClient, TinyFile, streamCopy, serve } from "./tiny-net.js";
```

| runtime | loader        | dependency        |
| ------- | ------------- | ----------------- |
| Bun     | `Bun.dlopen`  | none              |
| Node    | koffi         | `npm install koffi` |

Both runtimes pass the same test suite — fs roundtrip, HTTPS client, TCP
server (13/13 assertions each under node v22 + koffi and bun 1.4.5).

### HTTPS client (system libcurl does the TLS)

```js
const res = new TinyClient("example.com", 443, true, 10_000).get("/");
console.log(res.status, res.text());      // 200, "<!doctype html>..."
console.log(res.truncated);               // body capped at 64 KiB?
```

`head()`, `post(path, bodyBytes, contentType)` are also available.

### TCP server (blocking — run it in a child/worker)

```js
const rc = serve(8080, "./public", (req) => {
  if (req.method === "GET" && req.path === "/health") req.text(200, "ok");
  else req.serveStatic();                 // MIME + traversal protection
});
```

### Filesystem

```js
const f = TinyFile.openWrite("/tmp/x.bin");
f.writeAll(new TextEncoder().encode("hello"));
f.close();
streamCopy("/tmp/x.bin", "/tmp/y.bin");   // 128 KB sequential, native
```

## Platform libraries (`dist/`)

| platform      | file                     | produced by                    |
| ------------- | ------------------------ | ------------------------------ |
| linux x64     | `libtiny_net.so`         | `./build.sh` (committed)       |
| linux arm64   | `libtiny_net_arm.so`     | `./build.sh` on arm64          |
| macOS arm64   | `libtiny_net.dylib`      | `./build.sh` on macOS          |
| macOS x64     | `libtiny_net_x64.dylib`  | `./build.sh` on macOS          |
| windows x64   | `libtiny_net.dll`        | `./build.sh` (committed)       |

Rebuild everything with `./build.sh` (needs [zig](https://ziglang.org) 0.17.x;
curl headers come from the vendored `lib/` symlink setup in that script).
`.github/workflows/tiny-net.yml` rebuilds the objects **and** the dynamic
libraries on every change to `tiny-net/**` (ubuntu + macos legs) and fails if
the committed artifacts are stale. The macOS dylibs are produced by the CI
macOS leg itself and committed back to the branch on first bootstrap.

## Notes

- CA certificates are **not** bundled — HTTPS uses the host trust store
  (curl defaults / macOS Keychain / Windows cert store).
- `serve()` blocks the calling thread; use a child process or worker if the
  app has other work.
- The API mirrors `src/index.ts` (the scriptc wrapper), so the examples in
  `examples/app.ts` translate directly.
