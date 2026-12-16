// wasm smoke: load zig-out/lib/tinymongo.wasm under node:wasi and run
// the full tm_* lifecycle against a preopened directory.
//
//   node tests/wasm-smoke.mjs [path-to.wasm]
//
// The module is a wasm *shared* library (-dynamic is what exports the
// tm_* surface), so the host supplies memory/table/PIC globals, calls
// __wasm_apply_data_relocs, then talks raw WASI for file I/O.
import fs from "node:fs";
import path from "node:path";
import { WASI } from "node:wasi";

const wasmPath = process.argv[2] ?? "zig-out/lib/tinymongo.wasm";
const home = fs.mkdtempSync("/tmp/tinymongo-wasm-");

const wasi = new WASI({
  version: "preview1",
  args: ["wasm-smoke"],
  env: {},
  preopens: { "/": home },
  returnOnExit: true,
});

const buf = fs.readFileSync(wasmPath);

// Memory map (PIC data sits at __memory_base = 0):
//   0 .. 1 MiB   module data
//   1 MiB        strings
//   2 MiB        8 MiB arena
//  10 MiB        2 MiB find output
//  64 MiB        stack top (grows down; barely used)
const P = 65536;
const memory = new WebAssembly.Memory({ initial: 1024 }); // 64 MiB
const table = new WebAssembly.Table({ initial: 256, element: "anyfunc" });
const g32 = (v, mutable = false) => new WebAssembly.Global({ value: "i32", mutable }, v);

const imports = {
  env: {
    memory,
    __indirect_function_table: table,
    __stack_pointer: g32(64 * 1024 * 1024, true),
    __memory_base: g32(0),
    __table_base: g32(0),
  },
  ...wasi.getImportObject(),
};

const { instance } = await WebAssembly.instantiate(buf, imports);
const ex = instance.exports;
if (typeof ex.__wasm_apply_data_relocs === "function") ex.__wasm_apply_data_relocs();
// reactor module: initialize() activates the WASI context (node refuses
// syscalls until start()/initialize() has run). The shared-lib module
// imports its memory instead of exporting it, so hand wasi a shim whose
// exports include it (same Memory object the module uses).
wasi.initialize({ exports: { ...ex, memory } });

const enc = new TextEncoder();
const dec = new TextDecoder();
const u8 = new Uint8Array(memory.buffer);

let strAt = 1024 * 1024; // 1 MiB
function putStr(s) {
  const b = enc.encode(s);
  u8.set(b, strAt);
  const at = strAt;
  strAt += b.length + 1;
  return [at, b.length];
}

const ARENA = 2 * 1024 * 1024;
const ARENA_LEN = 8 * 1024 * 1024;
const OUT = 10 * 1024 * 1024;
const OUT_LEN = 2 * 1024 * 1024;

function check(label, got, want) {
  const ok = typeof want === "function" ? want(got) : got === want;
  if (!ok) {
    console.error(`FAIL ${label}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
    process.exit(1);
  }
  console.log(`ok   ${label} -> ${JSON.stringify(got).slice(0, 100)}`);
}

// -- ndjson lifecycle -------------------------------------------------
{
  const [p, pl] = putStr("/smoke.ndjson"); // guest path: "/" preopen = home
  const h = ex.tm_open(p, pl, ARENA, ARENA_LEN);
  check("tm_open", h, (v) => v >= 0);

  for (const doc of [
    '{"_id":1,"name":"Ada","age":36}',
    '{"_id":2,"name":"Bob","age":22}',
  ]) {
    const [dp, dl] = putStr(doc);
    check(`tm_insert ${doc.slice(0, 18)}...`, ex.tm_insert(h, dp, dl), 0);
  }

  const [qp, ql] = putStr('{"selector":{"age":{"$gte":30}}}');
  const n = ex.tm_find(h, qp, ql, OUT, OUT_LEN);
  check("tm_find $gte30", n, (v) => v > 0);
  const found = dec.decode(u8.subarray(OUT, OUT + n));
  check("find result", found, '[{"_id":1,"name":"Ada","age":36}]');

  const [fp, fl] = putStr('{"_id":2}');
  const [up, ul] = putStr('{"$set":{"age":23}}');
  check("tm_update", ex.tm_update(h, fp, fl, up, ul), 1);

  const [dp2, dl2] = putStr('{"_id":1}');
  check("tm_delete", ex.tm_delete(h, dp2, dl2), 1);

  check("tm_compact", ex.tm_compact(h), 0);

  const [qp2, ql2] = putStr('{"selector":{}}');
  const n2 = ex.tm_find(h, qp2, ql2, OUT, OUT_LEN);
  check("find after delete", dec.decode(u8.subarray(OUT, OUT + n2)), '[{"_id":2,"name":"Bob","age":23}]');

  ex.tm_close(h);
}

// -- csv roundtrip (type inference through the wasm vfs) --------------
{
  const [p, pl] = putStr("/smoke.csv");
  const h = ex.tm_open(p, pl, ARENA, ARENA_LEN);
  check("tm_open csv", h, (v) => v >= 0);
  const [dp, dl] = putStr('{"_id":1,"name":"Ada","age":36}');
  check("csv insert", ex.tm_insert(h, dp, dl), 0);
  ex.tm_close(h);

  const h2 = ex.tm_open(p, pl, ARENA, ARENA_LEN);
  check("csv reopen", h2, (v) => v >= 0);
  const [qp, ql] = putStr('{"selector":{"age":{"$gte":30}}}');
  const n = ex.tm_find(h2, qp, ql, OUT, OUT_LEN);
  check("csv find (int inference)", dec.decode(u8.subarray(OUT, OUT + n)), '[{"_id":1,"name":"Ada","age":36}]');
  ex.tm_close(h2);

  console.log("--- file on disk ---");
  console.log(fs.readFileSync(path.join(home, "smoke.csv"), "utf8").trim()); // host view
}

console.log("wasm smoke: all green");
