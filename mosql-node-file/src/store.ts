// Store layer — faithful port of mosql-file/src/store.rs (targets, options,
// resolve/load/persist, command execution, output rendering).

import type { Val } from "./json.ts";
import {
  Obj,
  isObj,
  truthy,
  parse as jsonParse,
  serializeInOrder,
  serialize,
  loadArg,
  stripSignPrefix,
  trimLineEnd,
  raise,
} from "./json.ts";
import type { Format, ReadOpts, WriteOpts, Table } from "./codec.ts";
import {
  decode,
  scanText,
  encode,
  encodeAppend,
  canAppend,
  saveAtomic,
  loadFile,
  extension,
  formatFromExtension,
  readText,
  syncTxtRow,
  removeFileSync,
} from "./codec.ts";
import * as sys from "./sys.ts";
import {
  aggregateWith,
  applyUpdate,
  buildUpsertDoc,
  distinct,
  distinctOne,
  getPath,
  isMatchAll,
  matches,
  project,
  reorderKeys,
  sortDocs,
  parseSort,
} from "./engine.ts";
import type { EngineResult } from "./engine.ts";
import { Schema, ofFile, DEFAULT_SAMPLE } from "./schema.ts";

// ---------------------------------------------------------------------------
// Targets / options / requests
// ---------------------------------------------------------------------------

export type Target =
  | { kind: "db"; dir: string; collection: string }
  | { kind: "file"; path: string };

export function isStdin(t: Target): boolean {
  return t.kind === "file" && t.path === "-";
}

export interface Options {
  select: Val | null;
  sort: Val | null;
  skip: number | null;
  limit: number | null;
  distinct: boolean;
  upsert: boolean;
  allowDeleteAll: boolean;
  returning: Val | null;
  inFormat: Format | null;
  outFormat: Format | null;
  createFormat: Format | null;
  delimiter: string | null;
  noHeader: boolean;
  raw: boolean;
  autoId: boolean;
  noId: boolean;
  dryRun: boolean;
  writeTo: string | null;
  sample: number | null;
}

/** Field-by-field Options copy (no object spread — keeps the static tier). */
export function cloneOptions(o: Options, outFormat: Format | null): Options {
  return {
    select: o.select,
    sort: o.sort,
    skip: o.skip,
    limit: o.limit,
    distinct: o.distinct,
    upsert: o.upsert,
    allowDeleteAll: o.allowDeleteAll,
    returning: o.returning,
    inFormat: o.inFormat,
    outFormat,
    createFormat: o.createFormat,
    delimiter: o.delimiter,
    noHeader: o.noHeader,
    raw: o.raw,
    autoId: o.autoId,
    noId: o.noId,
    dryRun: o.dryRun,
    writeTo: o.writeTo,
    sample: o.sample,
  };
}

export function defaultOptions(): Options {
  return {
    select: null,
    sort: null,
    skip: null,
    limit: null,
    distinct: false,
    upsert: false,
    allowDeleteAll: false,
    returning: null,
    inFormat: null,
    outFormat: null,
    createFormat: null,
    delimiter: null,
    noHeader: false,
    raw: false,
    autoId: false,
    noId: false,
    dryRun: false,
    writeTo: null,
    sample: null,
  };
}

function readOpts(o: Options): ReadOpts {
  return {
    delimiter: o.delimiter,
    noHeader: o.noHeader,
    raw: o.raw,
    rawInputOnly: true,
    maxRows: null,
  };
}

function writeOpts(o: Options): WriteOpts {
  return { delimiter: o.delimiter, header: !o.noHeader };
}

export interface Request {
  target: Target;
  op: string;
  query: Val;
  update: Val | null;
  doc: Val | null;
  docs: Val | null;
  pipeline: Val | null;
  field: string | null;
  opts: Options;
}

export function newRequest(target: Target, op: string): Request {
  return {
    target,
    op,
    query: Obj.new(),
    update: null,
    doc: null,
    docs: null,
    pipeline: null,
    field: null,
    opts: defaultOptions(),
  };
}

interface Loaded {
  path: string | null;
  table: Table;
}

const COLLECTIONS_COMMAND = "collections";
const DROP_COMMAND = "drop";

export const RESOLVE_ORDER: Format[] = ["ndjson", "csv", "tsv", "json", "txt"];

// ---------------------------------------------------------------------------
// Collections
// ---------------------------------------------------------------------------

export function listCollections(dir: string): Val {
  if (!sys.isDir(dir)) raise(`database directory '${dir}' does not exist`);
  const names: string[] = [];
  for (const entry of sys.listDir(dir)) {
    const ext = extension(entry);
    if (formatFromExtension(ext) === null) continue;
    // list_dir yields bare names; strip the collection extension.
    const base = stripExtension(basename(entry));
    if (base.endsWith(".tmp") || base.includes(".tmp.")) continue;
    if (!names.includes(base)) names.push(base);
  }
  names.sort();
  return names.map((n) => n as Val);
}

function basename(p: string): string {
  const at = Math.max(p.lastIndexOf("/"), p.lastIndexOf("\\"));
  return at >= 0 ? p.slice(at + 1) : p;
}

function stripExtension(name: string): string {
  const at = name.lastIndexOf(".");
  return at <= 0 ? name : name.slice(0, at);
}

export function dropCollection(dir: string, collection: string): Val {
  const p = resolveExisting(dir, collection);
  if (p === null) raise(`collection '${collection}' not found in '${dir}'`);
  removeFileSync(p);
  const o = Obj.new();
  o.insert("dropped", true);
  return o;
}

function resolveExisting(dir: string, collection: string): string | null {
  if (collection === "") raise("collection name must not be empty");
  for (const format of RESOLVE_ORDER) {
    const candidate = sys.join(dir, `${collection}.${extensionOf(format)}`);
    if (sys.isFile(candidate)) return candidate;
  }
  return null;
}

function extensionOf(f: Format): string {
  return f === "ndjson" ? "ndjson" : f === "json" ? "json" : f === "csv" ? "csv" : f === "tsv" ? "tsv" : "txt";
}

// ---------------------------------------------------------------------------
// Resolve / load / persist
// ---------------------------------------------------------------------------

function resolve(state: Request): { path: string | null; format: Format; exists: boolean } {
  const t = state.target;
  if (t.kind === "file" && t.path === "-") {
    const format =
      state.opts.inFormat ?? state.opts.createFormat ?? state.opts.outFormat ?? "ndjson";
    return { path: null, format, exists: true };
  }
  if (t.kind === "file") {
    const ext = extension(t.path);
    const format =
      formatFromExtension(ext) ?? state.opts.createFormat ?? state.opts.inFormat;
    if (format === undefined || format === null) {
      raise(
        `cannot infer format of '${t.path}' (use --format ndjson|json|csv|tsv|txt)`
      );
    }
    return { path: t.path, format, exists: sys.isFile(t.path) };
  }
  // db target
  const found = resolveExisting(t.dir, t.collection);
  if (found !== null) {
    const format = formatFromExtension(extension(found)) ?? "ndjson";
    return { path: found, format, exists: true };
  }
  const format = state.opts.createFormat ?? "ndjson";
  const path = sys.join(t.dir, `${t.collection}.${extensionOf(format)}`);
  return { path, format, exists: false };
}

function load(state: Request): Loaded {
  const { path, format, exists } = resolve(state);
  const opts = readOpts(state.opts);
  if (!exists) return { path, table: { docs: [], header: null, format } };
  let text: string;
  if (path === null) text = sys.readStdin();
  else text = readText(path);
  const table = decode(text, format, opts);
  return { path, table };
}

function persist(state: Request, loaded: Loaded, docs: Val[], header: string[] | null): void {
  if (state.opts.dryRun) return;
  const path = loaded.path;
  if (path === null) raise("cannot write to stdin");
  if (state.target.kind === "db") sys.createDirAll(state.target.dir);
  const table: Table = { docs, header, format: loaded.table.format };
  saveAtomic(path, table, writeOpts(state.opts));
}

export function isEmptyQuery(query: Val): boolean {
  if (query === null) return true;
  if (isObj(query)) return query.len() === 0;
  return false;
}

function normalizeProjection(spec: Val | null): Val | null {
  if (spec === null || spec === undefined) return null;
  if (typeof spec === "string") {
    const trimmed = spec.trim();
    if (trimmed === "*") return null;
    if (trimmed.startsWith("{") || trimmed.startsWith("[")) {
      try {
        return jsonParse(trimmed);
      } catch {
        /* fall through to the comma list */
      }
    }
    const names: Val[] = [];
    for (const part of trimmed.split(",")) {
      const name = part.trim();
      if (name !== "") names.push(name);
    }
    if (names.length === 0) return null;
    if (names.length === 1 && typeof names[0] === "string") {
      const m = Obj.new();
      m.insert(names[0], 1);
      return m;
    }
    return names;
  }
  if (Array.isArray(spec) || isObj(spec)) return spec;
  return null;
}

function returningProjection(opts: Options): Val | null {
  return normalizeProjection(opts.returning);
}

function wantsReturning(opts: Options): boolean {
  return opts.returning !== null;
}

// ---------------------------------------------------------------------------
// Ids
// ---------------------------------------------------------------------------

let idCounter = 0;

function pushHex(out: string[], value: number, width: number): string {
  let s = "";
  for (let i = width - 1; i >= 0; i--) {
    s += "0123456789abcdef"[(Math.floor(value / Math.pow(16, i)) & 0xf) >>> 0];
  }
  return s;
}

/// Generate a 24-character lowercase hex id (timestamp + pid + counter + mix).
export function genId(): string {
  const millis = sys.nowMillis();
  idCounter = (idCounter + 1) >>> 0;
  const counter = idCounter;
  const pid = sys.pid();
  // All arithmetic below matches Rust's u64 wrapping math closely enough for
  // id generation (the exact bit pattern is not part of any contract).
  const mix = Math.floor(
    (millis * 0x9e3779b9 + pid * 0xc2b2ae3d + counter * 0x165667b1) >>> 0
  );
  let out = "";
  out += pushHex([], Math.floor(millis / 1000) >>> 0, 8);
  out += pushHex([], pid & 0xffff, 4);
  out += pushHex([], counter & 0xffff, 4);
  out += pushHex([], Math.floor(mix / 0x100000000) >>> 0, 4);
  const mix2 = Math.imul(mix ^ (mix >>> 29), 0xbf58476d) >>> 0;
  out += pushHex([], Math.floor(mix2 / 0x100000000) >>> 0, 4);
  return out;
}

function autoIdEnabled(state: Request, loaded: Loaded): boolean {
  if (state.opts.noId) return false;
  if (state.opts.autoId) return true;
  switch (loaded.table.format) {
    case "ndjson":
    case "json":
      return true;
    case "csv":
    case "tsv":
      return loaded.table.header !== null && loaded.table.header.includes("_id");
    case "txt":
      return false;
  }
}

function ensureId(state: Request, loaded: Loaded, doc: Val): void {
  if (!autoIdEnabled(state, loaded)) return;
  if (isObj(doc)) {
    const existing = doc.get("_id");
    const needs = existing === undefined || existing === null;
    if (needs) doc.insert("_id", genId());
  }
}

// ---------------------------------------------------------------------------
// Select / window
// ---------------------------------------------------------------------------

/// Field order implied by a projection (array order preserved; objects
/// alphabetical because JSON objects are unordered).
function projectionOrder(proj: Val): string[] {
  if (Array.isArray(proj)) return proj.filter((v): v is string => typeof v === "string");
  if (isObj(proj)) return proj.keys().slice().sort();
  return [];
}

function applySelect(state: Request, docs: Val[], header: string[] | null): Val[] {
  const norm = normalizeProjection(state.opts.select);
  let out: Val[];
  if (norm === null) {
    out = docs;
  } else {
    const preferred = projectionOrder(norm);
    out = [];
    for (const doc of docs) {
      const r = project(doc, norm);
      if (!r.ok) raise(r.err);
      const projected = r.val;
      if (preferred.length > 0) reorderKeys(projected, preferred);
      out.push(projected);
    }
  }
  if (state.opts.select === null) {
    // Keep the on-disk column order for flat files and the discovered key
    // order for document formats.
    if (header && header.length > 0) {
      for (const doc of out) reorderKeys(doc, header);
    }
  }
  return out;
}

function applyWindow(state: Request, docs: Val[]): Val[] {
  let out = docs;
  if (state.opts.sort !== null) {
    const keys = parseSort(state.opts.sort);
    if (!keys.ok) raise(keys.err);
    sortDocs(out, keys.val);
  }
  if (state.opts.skip !== null && state.opts.skip > 0) out = out.slice(state.opts.skip);
  if (state.opts.limit !== null && state.opts.limit >= 0) out = out.slice(0, state.opts.limit);
  return out;
}

// ---------------------------------------------------------------------------
// Outcomes
// ---------------------------------------------------------------------------

export interface Outcome {
  data: Val;
  order: string[] | null;
  schema: Schema | null;
}

function plain(data: Val): Outcome {
  return { data, order: null, schema: null };
}

function withSchema(summary: Schema): Outcome {
  return { data: summary.toVal(), order: null, schema: summary };
}

function ordered(data: Val, order: string[] | null): Outcome {
  return { data, order, schema: null };
}

// ---------------------------------------------------------------------------
// Dispatch
// ---------------------------------------------------------------------------

export function execute(state: Request): Val {
  return executeFull(state).data;
}

export function executeFull(state: Request): Outcome {
  const op = state.op;
  if (op === COLLECTIONS_COMMAND || op === DROP_COMMAND) {
    if (state.target.kind !== "db") {
      raise(`'${op}' requires --db <directory> (got file target '${(state.target as any).path}')`);
    }
    const dir = state.target.dir;
    const data =
      op === COLLECTIONS_COMMAND
        ? listCollections(dir)
        : dropCollection(dir, state.target.collection);
    return plain(data);
  }
  if (op === "find" || op === "find-one" || op === "count" || op === "distinct") {
    return readOp(state);
  }
  if (op === "schema") return schemaOp(state);
  if (op === "aggregate") return aggregateOp(state);
  if (op === "insert" || op === "insert-one" || op === "insert-many") return insertOp(state);
  if (op === "update" || op === "update-one") return updateOp(state, op === "update-one");
  if (op === "delete" || op === "delete-one") return deleteOp(state, op === "delete-one");
  raise(`unknown command '${op}'`);
}

/// Field order implied by a projection: the caller's order for arrays and
/// comma lists; alphabetical for JSON objects.
function selectOrder(spec: Val | null): string[] | null {
  if (spec === null) return null;
  const order: string[] = [];
  if (Array.isArray(spec)) {
    for (const item of spec) {
      if (typeof item === "string") order.push(stripSignPrefix(item));
    }
    return order;
  }
  if (isObj(spec)) return spec.keys().slice().sort();
  if (typeof spec === "string") {
    if (spec.trim() === "*") return null;
    for (const part of spec.split(",")) {
      const name = stripSignPrefix(part.trim()).trim();
      if (name !== "") order.push(name);
    }
    return order;
  }
  return null;
}

// ---------------------------------------------------------------------------
// schema
// ---------------------------------------------------------------------------

function schemaOp(state: Request): Outcome {
  const { path, format, exists } = resolve(state);
  if (!exists) raise(`no such file: '${path ?? ""}'`);
  if (path === null) raise("schema requires a file on disk (not stdin)");
  let sample: number;
  if (state.opts.sample !== null) {
    if (state.opts.sample > 0) sample = state.opts.sample;
    else raise("--sample expects a positive number of rows");
  } else {
    sample = DEFAULT_SAMPLE;
  }
  const summary = ofFile(path, format, readOpts(state.opts), sample);
  return withSchema(summary);
}

// ---------------------------------------------------------------------------
// find / find-one / count / distinct
// ---------------------------------------------------------------------------

function headerOf(path: string, format: Format, opts: ReadOpts): string[] | null {
  if (format !== "csv" && format !== "tsv") return null;
  try {
    const text = readText(path);
    const r = scanText(text, format, opts, 1, () => true);
    if (r.header !== null) return r.header;
    const t = decode(text, format, opts);
    return t.header;
  } catch {
    return null;
  }
}

function readOp(state: Request): Outcome {
  const { path, format, exists } = resolve(state);
  const opts = readOpts(state.opts);
  const headerHint = path !== null && exists ? headerOf(path, format, opts) : null;
  const order = selectOrder(state.opts.select) ?? (headerHint ? headerHint.slice() : null);
  const query = state.query;

  const fullLoad = (): Outcome => {
    const loaded = load(state);
    const matched: Val[] = [];
    for (const doc of loaded.table.docs) {
      const r = matches(doc, query);
      if (!r.ok) raise(r.err);
      if (r.val) matched.push(doc);
    }
    return finishWindowed(state, matched, order, loaded.table.header, headerHint);
  };

  // Everything that does not stream: `--distinct`, sorts without a limit,
  // and stdin. (Rust streams; loading fully is behaviourally identical.)
  if (needsAllDocs(state)) return fullLoad();
  if (!exists) return finishWindowed(state, [], order, headerHint, headerHint);
  if (path === null) return fullLoad();

  const effectiveLimit =
    state.op === "find-one"
      ? Math.min(state.opts.limit ?? 1, 1)
      : state.opts.limit;

  // count of everything only needs the number of records.
  if (state.op === "count" && isMatchAll(query) && !state.opts.distinct) {
    const table = load(state);
    let n = table.table.docs.length;
    if (state.opts.limit !== null && state.opts.limit >= 0) n = Math.min(n, state.opts.limit);
    return plain(n);
  }

  // Distinct streams into a JSON-string ordered set when the command does
  // not need every document anyway — that ordering is observable, so
  // replicate it (sort/limit do not apply on this path in mosql-file either).
  if (state.op === "distinct" && !needsAllDocs(state)) {
    const loaded = load(state);
    const hist = new Set<string>();
    for (const doc of loaded.table.docs) {
      const r = matches(doc, query);
      if (!r.ok) raise(r.err);
      if (r.val) {
        const field = state.field ?? "";
        for (const v of distinctOne(doc, field)) hist.add(serialize(v));
      }
    }
    const keys = Array.from(hist).sort();
    const vals: Val[] = [];
    for (const k of keys) {
      try {
        vals.push(jsonParse(k));
      } catch {
        /* skip unparseable */
      }
    }
    return plain(vals);
  }

  // Plain path: load, filter, window.
  const loaded = load(state);
  const matched: Val[] = [];
  for (const doc of loaded.table.docs) {
    const r = matches(doc, query);
    if (!r.ok) raise(r.err);
    if (r.val) matched.push(doc);
  }
  return finishWindowed(state, matched, order, loaded.table.header, headerHint);
}

/// Does this command need every matching document in memory at once?
function needsAllDocs(state: Request): boolean {
  const sortWithLimit =
    state.opts.sort !== null && !state.opts.distinct && state.opts.limit !== null && state.opts.limit >= 0;
  return !sortWithLimit && (state.opts.sort !== null || state.opts.distinct);
}

function finishWindowed(
  state: Request,
  matched: Val[],
  order: string[] | null,
  header: string[] | null,
  headerOwned: string[] | null
): Outcome {
  if (state.op === "count") {
    let window = applyWindow(state, matched);
    if (state.opts.distinct) window = dedupe(window);
    return plain(window.length);
  }
  if (state.op === "distinct") {
    if (state.field === null) raise("distinct requires a field name");
    const window = applyWindow(state, matched);
    return plain(distinct(window, state.field));
  }
  if (state.op === "find-one") {
    const window = applyWindow(state, matched);
    if (window.length === 0) return ordered(null, order ?? headerOwned);
    const projected = applySelect(state, window.slice(0, 1), header);
    return ordered(projected.length > 0 ? projected[0] : null, order ?? headerOwned);
  }
  let window = applyWindow(state, matched);
  if (state.opts.distinct) window = dedupe(window);
  const projected = applySelect(state, window, header);
  return ordered(projected, order ?? headerOwned);
}

function dedupe(docs: Val[]): Val[] {
  const seen = new Set<string>();
  const kept: Val[] = [];
  for (const doc of docs) {
    const key = serialize(doc);
    if (!seen.has(key)) {
      seen.add(key);
      kept.push(doc);
    }
  }
  return kept;
}

// ---------------------------------------------------------------------------
// aggregate
// ---------------------------------------------------------------------------

function lookupDocs(dir: string | null, opts: ReadOpts, collection: string): Val[] {
  if (dir === null) raise("$lookup needs --db <dir> to find the `from` collection");
  const found = resolveExisting(dir, collection);
  if (found === null) raise(`$lookup: collection '${collection}' not found in '${dir}'`);
  return loadFile(found, opts).docs;
}

function aggregateOp(state: Request): Outcome {
  if (state.pipeline === null) raise("aggregate requires a pipeline array");
  const pipeline = state.pipeline;
  const order = selectOrder(state.opts.select);
  const { path, format, exists } = resolve(state);
  const dir = state.target.kind === "db" ? state.target.dir : null;
  const opts = readOpts(state.opts);

  const join = (c: string): Val[] => lookupDocs(dir, opts, c);
  if (!exists) {
    const outR = aggregateWith([], pipeline, join);
    if (!outR.ok) raise(outR.err);
    return ordered(outR.val, order);
  }
  const loaded = load(state);
  const header = loaded.table.header;
  const outR = aggregateWith(loaded.table.docs, pipeline, join);
  if (!outR.ok) raise(outR.err);
  const selected = applySelect(state, outR.val, header);
  return ordered(selected, order);
}

// ---------------------------------------------------------------------------
// insert
// ---------------------------------------------------------------------------

function collectInsertDocs(state: Request): Val[] {
  const docs: Val[] = [];
  if (state.docs !== null) pushDocs(docs, state.docs);
  if (state.doc !== null) pushDocs(docs, state.doc);
  if (docs.length === 0) raise("insert requires a document or an array of documents");
  return docs;
}

function pushDocs(out: Val[], v: Val): void {
  if (Array.isArray(v)) {
    for (const item of v) {
      if (!isObj(item)) raise("insert documents must be JSON objects");
      out.push(item);
    }
  } else if (isObj(v)) {
    out.push(v);
  } else {
    raise("insert documents must be JSON objects");
  }
}

function tryAppend(state: Request, docs: Val[]): boolean {
  if (state.opts.dryRun) return false;
  const { path, format, exists } = resolve(state);
  if (path === null) return false;
  if (!canAppend(format)) return false;
  if (state.target.kind === "db") sys.createDirAll(state.target.dir);
  const wo = writeOpts(state.opts);
  const existingHeader = exists ? headerOf(path, format, readOpts(state.opts)) : null;
  let payload: string;
  if (exists && sys.fileSize(path) > 0) {
    payload = encodeAppend(docs, format, existingHeader, wo);
  } else {
    const table: Table = { docs: docs.slice(), header: existingHeader, format };
    payload = encode(table, wo);
  }
  if (exists && sys.fileSize(path) > 0 && sys.tailByte(path) !== 0x0a) {
    if (format === "ndjson" && !lastRecordParses(path)) return false;
    payload = "\n" + payload;
  }
  sys.appendFileSync(path, payload);
  return true;
}

/// Does the unterminated final record of an NDJSON file parse?
function lastRecordParses(path: string): boolean {
  let data: string;
  try {
    data = readText(path);
  } catch {
    return true;
  }
  const at = data.lastIndexOf("\n");
  let seg = at >= 0 ? data.slice(at + 1) : data;
  seg = trimLineEnd(seg);
  if (seg === "") return true;
  try {
    jsonParse(seg);
    return true;
  } catch {
    return false;
  }
}

function insertOp(state: Request): Outcome {
  const docs = collectInsertDocs(state);
  const { path, format, exists } = resolve(state);
  const probeHeader = path !== null && exists ? headerOf(path, format, readOpts(state.opts)) : null;
  const probe: Loaded = { path: null, table: { docs: [], header: probeHeader, format } };
  for (const doc of docs) ensureId(state, probe, doc);
  const ids: Val[] = docs.map((d) => {
    const v = getPath(d, "_id");
    return v === undefined ? null : v;
  });
  const returning = returningProjection(state.opts);
  let inserted: Val[];
  if (returning !== null) {
    inserted = [];
    for (const doc of docs) {
      const r = project(doc, returning);
      if (!r.ok) raise(r.err);
      inserted.push(r.val);
    }
  } else {
    inserted = docs.slice();
  }
  const result = Obj.new();
  result.insert("insertedCount", ids.length);
  result.insert("insertedIds", ids);
  if (wantsReturning(state.opts)) result.insert("documents", inserted);
  if (state.opts.dryRun) {
    result.insert("dryRun", true);
    return plain(result);
  }
  if (tryAppend(state, docs)) return plain(result);

  const loaded = load(state);
  for (const doc of docs) ensureId(state, loaded, doc);
  const all = loaded.table.docs.concat(docs);
  persist(state, loaded, all, loaded.table.header);
  return plain(result);
}

// ---------------------------------------------------------------------------
// update / delete
// ---------------------------------------------------------------------------

function updateOp(state: Request, single: boolean): Outcome {
  if (state.update === null) raise("update requires an update document");
  const update = state.update;
  // Updates with an empty query are allowed by MongoDB; the safety guard
  // only covers deletes.
  const loaded = load(state);
  const returning = returningProjection(state.opts);
  const docs = loaded.table.docs;
  let matched = 0;
  let modified = 0;
  const affected: Val[] = [];

  for (let i = 0; i < docs.length; i++) {
    const r = matches(docs[i], state.query);
    if (!r.ok) raise(r.err);
    if (!r.val) continue;
    matched += 1;
    if (single && matched > 1) {
      matched -= 1;
      break;
    }
    const next = docs[i];
    const changedR = applyUpdate(next, update);
    if (!changedR.ok) raise(changedR.err);
    if (changedR.val) {
      modified += 1;
      if (loaded.table.format === "txt") syncTxtRow(next, state.opts.delimiter);
    }
    if (returning !== null) {
      const p = project(next, returning);
      if (!p.ok) raise(p.err);
      affected.push(p.val);
    } else {
      affected.push(next);
    }
  }

  let upserted = 0;
  if (matched === 0 && state.opts.upsert) {
    const newDocR = buildUpsertDoc(state.query, update);
    if (!newDocR.ok) raise(newDocR.err);
    const newDoc = newDocR.val;
    ensureId(state, loaded, newDoc);
    if (returning !== null) {
      const p = project(newDoc, returning);
      if (!p.ok) raise(p.err);
      affected.push(p.val);
    } else {
      affected.push(newDoc);
    }
    docs.push(newDoc);
    upserted = 1;
  }

  persist(state, loaded, docs, loaded.table.header);

  const result = Obj.new();
  result.insert("matchedCount", matched);
  result.insert("modifiedCount", modified);
  result.insert("upsertedCount", upserted);
  if (wantsReturning(state.opts)) result.insert("documents", affected);
  if (state.opts.dryRun) result.insert("dryRun", true);
  return plain(result);
}

function deleteOp(state: Request, single: boolean): Outcome {
  if (isEmptyQuery(state.query) && !state.opts.allowDeleteAll) {
    raise("refusing to delete with an empty query — pass --allow-delete-all to confirm");
  }
  const loaded = load(state);
  const returning = returningProjection(state.opts);
  const docs = loaded.table.docs;
  const kept: Val[] = [];
  const removed: Val[] = [];
  for (const doc of docs) {
    const r = matches(doc, state.query);
    if (!r.ok) raise(r.err);
    if (r.val && (!single || removed.length === 0)) {
      if (returning !== null) {
        const p = project(doc, returning);
        if (!p.ok) raise(p.err);
        removed.push(p.val);
      } else {
        removed.push(doc);
      }
    } else {
      kept.push(doc);
    }
  }
  const deleted = removed.length;
  persist(state, loaded, kept, loaded.table.header);

  const result = Obj.new();
  result.insert("deletedCount", deleted);
  if (wantsReturning(state.opts)) result.insert("documents", removed);
  if (state.opts.dryRun) result.insert("dryRun", true);
  return plain(result);
}

// ---------------------------------------------------------------------------
// Output rendering
// ---------------------------------------------------------------------------

/// Field order for CLI output: first-seen document order for arrays, with
/// each document's keys visited in sorted order (BTreeMap parity), sorted
/// keys for object payloads.
export function payloadOrder(data: Val): string[] {
  const order: string[] = [];
  const add = (map: Obj) => {
    const keys = map.keys().slice().sort();
    for (const k of keys) if (!order.includes(k)) order.push(k);
  };
  if (Array.isArray(data)) {
    for (const item of data) if (isObj(item)) add(item);
  } else if (isObj(data)) {
    add(data);
  }
  return order;
}

export function renderOutput(data: Val, opts: Options): string {
  return renderOutputOrdered(data, opts, null);
}

/// Render with an explicit field order (falls back to `payloadOrder`).
export function renderOutputOrdered(data: Val, opts: Options, order: string[] | null): string {
  const format = opts.outFormat ?? "json";
  const base = order ? order.slice() : payloadOrder(data);
  // Make sure every key present in the payload is represented (sorted).
  const extra = (map: Obj) => {
    const keys = map.keys().slice().sort();
    for (const k of keys) if (!base.includes(k)) base.push(k);
  };
  if (Array.isArray(data)) {
    for (const item of data) if (isObj(item)) extra(item);
  } else if (isObj(data)) {
    extra(data);
  }
  let text = "";
  if (format === "json") {
    text = serializeInOrder(data, base) + "\n";
  } else if (format === "ndjson") {
    if (Array.isArray(data)) {
      for (const item of data) text += serializeInOrder(item, base) + "\n";
    } else {
      text += serializeInOrder(data, base) + "\n";
    }
  } else if (format === "csv" || format === "tsv") {
    const docs: Val[] = Array.isArray(data) ? data.slice() : [data];
    const table: Table = { docs, header: base.slice(), format: format === "csv" ? "csv" : "tsv" };
    text = encode(table, writeOpts(opts));
  } else {
    raise("--out supports json, ndjson, csv and tsv");
  }
  return text;
}
