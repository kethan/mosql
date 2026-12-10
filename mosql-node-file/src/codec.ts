// File format codecs — faithful port of mosql-file/src/codec.rs.
//
// NDJSON / JSON / CSV / TSV / TXT decode + encode, type coercion, the
// RFC-4180 record splitter, atomic save and the append encoding.

import type { Val } from "./json.ts";
import { Obj, isObj } from "./json.ts";
import {
  parse as jsonParse,
  serialize as jsonSerialize,
  serializePretty as jsonSerializePretty,
  writeNumber,
  parseF64,
} from "./json.ts";
import { readFileSync, writeFileSync, renameSync, rmSync, mkdirSync, statSync } from "node:fs";
import { basename } from "node:path";

// ---------------------------------------------------------------------------
// Format
// ---------------------------------------------------------------------------

export type Format = "ndjson" | "json" | "csv" | "tsv" | "txt";

export function formatFromExtension(ext: string): Format | null {
  const e = ext.toLowerCase();
  if (e === "ndjson" || e === "jsonl") return "ndjson";
  if (e === "json") return "json";
  if (e === "csv") return "csv";
  if (e === "tsv") return "tsv";
  if (e === "txt") return "txt";
  return null;
}

export function formatFromName(name: string): Format | null {
  return formatFromExtension(name);
}

export function formatExtension(f: Format): string {
  return f;
}

/// Formats addressed by rows+header (a "flat table").
export function isFlat(f: Format): boolean {
  return f === "csv" || f === "tsv" || f === "txt";
}

// ---------------------------------------------------------------------------
// Options & Table
// ---------------------------------------------------------------------------

export interface ReadOpts {
  delimiter: string | null; // single char
  noHeader: boolean;
  raw: boolean;
  rawInputOnly: boolean;
  maxRows: number | null;
}

export function defaultReadOpts(): ReadOpts {
  return { delimiter: null, noHeader: false, raw: false, rawInputOnly: true, maxRows: null };
}

export interface WriteOpts {
  delimiter: string | null;
  header: boolean;
}

export function defaultWriteOpts(): WriteOpts {
  return { delimiter: null, header: true };
}

export interface Table {
  docs: Val[];
  header: string[] | null;
  format: Format;
}

function docsOnly(docs: Val[], format: Format): Table {
  return { docs, header: null, format };
}

/// Document formats have no explicit header, but the discovered key order is
/// still tracked so CLI output can follow the file's field order.
function withHeader(docs: Val[], order: string[], format: Format): Table {
  return { docs, header: order.length === 0 ? null : order, format };
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Extension of a path (lowercased); "" when there is none.
export function extension(path: string): string {
  const nameStart = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1;
  const name = path.slice(nameStart);
  const at = name.lastIndexOf(".");
  if (at > 0 && at + 1 < name.length) return name.slice(at + 1).toLowerCase();
  return "";
}

export function readFileSyncBytes(path: string): Buffer {
  try {
    return readFileSync(path);
  } catch {
    throw new Error(`cannot open ${path}`);
  }
}

export function readText(path: string): string {
  return stripBom(readFileSyncBytes(path).toString("utf8"));
}

export function stripBom(text: string): string {
  return text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
}

export function writeFileSyncBytes(path: string, data: Buffer | string): void {
  try {
    writeFileSync(path, data);
  } catch {
    throw new Error(`cannot write ${path}`);
  }
}

export function renameFileSync(from: string, to: string): void {
  try {
    renameSync(from, to);
  } catch {
    throw new Error(`cannot rename ${from} -> ${to}`);
  }
}

export function removeFileSync(path: string): void {
  try {
    rmSync(path, { force: true });
  } catch {
    throw new Error(`cannot delete ${path}`);
  }
}

export function createDirAll(path: string): void {
  if (path === "" || path === "." || path === "/") return;
  try {
    if (statSync(path).isDirectory()) return;
  } catch {
    /* not a directory yet */
  }
  try {
    mkdirSync(path, { recursive: true });
  } catch {
    throw new Error(`cannot create directory ${path}`);
  }
}

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

/// Type coercion for CSV/TSV/TXT cells (disabled by `--raw`).
export function coerceCell(cell: string): Val {
  const t = cell.trim();
  if (t === "") return null;
  if (t.toLowerCase() === "true") return true;
  if (t.toLowerCase() === "false") return false;
  if (t.toLowerCase() === "null") return null;
  const n = parseF64(t);
  if (n !== null) return n;
  return t;
}

export function coerceCellRaw(cell: string, raw: boolean): Val {
  return raw ? cell : coerceCell(cell);
}

/// Documents must be objects; bare scalars get wrapped as `{"$0": v}`.
export function normalizeDoc(v: Val): Val {
  if (isObj(v)) return v;
  const m = Obj.new();
  m.insert("$0", v);
  return m;
}

/// Decode raw file text in `format`.
export function decode(text: string, format: Format, opts: ReadOpts): Table {
  text = stripBom(text);
  if (format === "ndjson" || format === "csv" || format === "tsv" || format === "txt") {
    const docs: Val[] = [];
    const scan = scanText(text, format, opts, null, (doc) => {
      docs.push(doc);
      return true; // continue
    });
    return { docs, header: scan.header, format };
  }
  return decodeJson(text);
}

function decodeJson(text: string): Table {
  if (text.trim() === "") return docsOnly([], "json");
  const v = jsonParse(text);
  const docs: Val[] = Array.isArray(v) ? v.map(normalizeDoc) : [normalizeDoc(v)];
  const order: string[] = [];
  for (const doc of docs) {
    if (isObj(doc)) {
      for (const k of doc.keys().slice().sort()) {
        if (!order.includes(k)) order.push(k);
      }
    }
  }
  return withHeader(docs, order, "json");
}

export interface ScanResult {
  header: string[] | null;
  visited: number;
  complete: boolean;
}

/// Scan decoded text line-by-line; `onDoc` returns false to stop early.
export function scanText(
  text: string,
  format: Format,
  opts: ReadOpts,
  maxRows: number | null,
  onDoc: (doc: Val) => boolean
): ScanResult {
  const cap = maxRows === null ? opts.maxRows : maxRows;
  let header: string[] | null = null;
  let visited = 0;
  let truncated = false;
  let lineNo = 0;
  let idx = 0;
  let sawContent = false;

  if (format === "json") {
    const table = decodeJson(text);
    const total = table.docs.length;
    for (const doc of table.docs) {
      if (!onDoc(doc)) {
        return { header: table.header, visited, complete: false };
      }
    }
    return { header: table.header, visited: total, complete: true };
  }

  const lines = text.split("\n");
  // A trailing newline produces a final empty piece — drop it (split keeps it).
  if (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();

  if (format === "ndjson") {
    for (const rawLine of lines) {
      lineNo += 1;
      let line = rawLine.replace(/[\r\n]+$/, "");
      if (!sawContent && line.charCodeAt(0) === 0xfeff) line = line.slice(1);
      if (line === "") continue;
      sawContent = true;
      let v: Val;
      try {
        v = jsonParse(line);
      } catch (e) {
        // A crash mid-append leaves a half-written final record with no
        // trailing newline: it never completed, so it never existed — drop it.
        const msg = `line ${lineNo}: ${e instanceof Error ? e.message : e}`;
        // (no further lines: torn tail)
        const isLast = lineNo >= lines.length;
        if (isLast) continue;
        throw new Error(msg);
      }
      const doc = normalizeDoc(v);
      if (header === null && isObj(doc)) header = doc.keys().slice().sort();
      visited += 1;
      if (!onDoc(doc)) {
        truncated = true;
        break;
      }
      idx += 1;
      if (cap !== null && cap > 0 && idx >= cap) {
        truncated = true;
        break;
      }
    }
    return { header, visited, complete: !truncated };
  }

  if (format === "csv" || format === "tsv") {
    const delimiter = format === "tsv" ? "\t" : opts.delimiter !== null ? opts.delimiter : ",";
    let fieldNames: string[] = [];
    let pending: string[][] = [];
    let pendingWidth = 0;
    for (const rawLine of lines) {
      lineNo += 1;
      let line = rawLine.replace(/[\r\n]+$/, "");
      if (!sawContent && line.charCodeAt(0) === 0xfeff) line = line.slice(1);
      if (line === "") continue;
      sawContent = true;
      // Stitch quoted cells containing newlines until quotes balance.
      let chunk = line;
      while (!quotesBalanced(chunk)) {
        const more = lines[lineNo] !== undefined ? lines[lineNo].replace(/[\r\n]+$/, "") : null;
        if (more === null) break;
        lineNo += 1;
        chunk += "\n" + more;
      }
      const rowsNow = parseDelimited(chunk, delimiter);
      pendingWidth = Math.max(pendingWidth, ...rowsNow.map((r) => r.length));
      pending = pending.concat(rowsNow);
      // First record is the header unless --no-header.
      if (header === null) {
        const first = pending.length > 0 ? pending[0] : undefined;
        if (first !== undefined && !opts.noHeader) {
          fieldNames = first;
          pending = pending.slice(1);
        } else if (first !== undefined) {
          const width = pending.reduce((w, r) => Math.max(w, r.length), 0);
          fieldNames = [];
          for (let i = 1; i <= width; i++) fieldNames.push("$" + i);
        }
        header = fieldNames.slice();
      }
      for (const row of pending) {
        pending = [];
        if (row.length === 1 && row[0] === "") continue;
        const m = Obj.new();
        for (let i = 0; i < row.length; i++) {
          const key = i < fieldNames.length ? fieldNames[i] : "$" + (i + 1);
          m.insert(key, opts.raw ? row[i] : coerceCell(row[i]));
        }
        visited += 1;
        if (!onDoc(m)) {
          truncated = true;
          break;
        }
        idx += 1;
      }
      if (truncated) break;
      if (cap !== null && cap > 0 && idx >= cap) {
        truncated = true;
        break;
      }
    }
    return { header, visited, complete: !truncated };
  }

  // format === "txt"
  for (const rawLine of lines) {
    lineNo += 1;
    let line = rawLine.replace(/[\r\n]+$/, "");
    if (!sawContent && line.charCodeAt(0) === 0xfeff) line = line.slice(1);
    if (line === "") continue;
    sawContent = true;
    const m = Obj.new();
    m.insert("$0", line);
    const fields =
      opts.delimiter !== null ? line.split(opts.delimiter) : line.split(/\s+/).filter((s) => s !== "");
    for (let i = 0; i < fields.length; i++) {
      m.insert("$" + (i + 1), opts.raw ? fields[i] : coerceCell(fields[i]));
    }
    visited += 1;
    if (!onDoc(m)) {
      truncated = true;
      break;
    }
    idx += 1;
    if (cap !== null && cap > 0 && idx >= cap) {
      truncated = true;
      break;
    }
  }
  return { header, visited, complete: !truncated };
}

function quotesBalanced(text: string): boolean {
  let quoted = false;
  let i = 0;
  while (i < text.length) {
    if (text.charCodeAt(i) === 34) {
      if (i + 1 < text.length && text.charCodeAt(i + 1) === 34) {
        i += 2;
        continue;
      }
      quoted = !quoted;
    }
    i += 1;
  }
  return !quoted;
}

function hasLoneCr(text: string): boolean {
  for (let i = 0; i < text.length; i++) {
    if (text.charCodeAt(i) === 13 && text.charCodeAt(i + 1) !== 10) return true;
  }
  return false;
}

/// Split unquoted delimited text, without the RFC-4180 machinery.
function parseDelimitedPlain(text: string, delimiter: string): string[][] {
  const rows: string[][] = [];
  // split_terminator drops only the empty piece after a trailing newline.
  const pieces = text.split("\n");
  if (pieces.length > 0 && pieces[pieces.length - 1] === "") pieces.pop();
  for (const piece of pieces) {
    const line = piece.endsWith("\r") ? piece.slice(0, -1) : piece;
    rows.push(line.split(delimiter));
  }
  return rows;
}

/// RFC-4180 record splitter. Returns rows of raw cell text.
export function parseDelimited(text: string, delimiter: string): string[][] {
  if (!text.includes('"') && !hasLoneCr(text)) return parseDelimitedPlain(text, delimiter);
  const rows: string[][] = [];
  let row: string[] = [];
  let cell = "";
  let inQuotes = false;
  let fieldStarted = false;
  let i = 0;
  while (i < text.length) {
    const c = text.charAt(i);
    if (inQuotes) {
      if (c === '"') {
        if (text.charAt(i + 1) === '"') {
          cell += '"';
          i += 2;
          continue;
        }
        inQuotes = false;
        i += 1;
        continue;
      }
      cell += c;
      i += 1;
      continue;
    }
    if (c === '"' && !fieldStarted) {
      inQuotes = true;
      fieldStarted = true;
      i += 1;
      continue;
    }
    if (c === delimiter) {
      row.push(cell);
      cell = "";
      fieldStarted = false;
      i += 1;
      continue;
    }
    if (c === "\r") {
      if (text.charAt(i + 1) === "\n") i += 1;
      row.push(cell);
      cell = "";
      rows.push(row);
      row = [];
      fieldStarted = false;
      i += 1;
      continue;
    }
    if (c === "\n") {
      row.push(cell);
      cell = "";
      rows.push(row);
      row = [];
      fieldStarted = false;
      i += 1;
      continue;
    }
    cell += c;
    fieldStarted = true;
    i += 1;
  }
  if (cell !== "" || row.length > 0) {
    row.push(cell);
    rows.push(row);
  }
  return rows;
}

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

/// Encode a table to the text that will be written to disk.
export function encode(table: Table, opts: WriteOpts): string {
  switch (table.format) {
    case "ndjson":
      return encodeNdjson(table.docs);
    case "json":
      return encodeJson(table.docs);
    case "csv":
      return encodeDelimited(table.docs, table.header, ",", opts);
    case "tsv":
      return encodeDelimited(table.docs, table.header, "\t", opts);
    case "txt":
      return encodeTxt(table.docs, opts);
  }
}

export function encodeNdjson(docs: Val[]): string {
  let out = "";
  for (const doc of docs) {
    out += jsonSerialize(doc);
    out += "\n";
  }
  return out;
}

function encodeJson(docs: Val[]): string {
  if (docs.length === 0) return "[]\n";
  let out = "[\n";
  for (let i = 0; i < docs.length; i++) {
    out += jsonSerializePretty(docs[i], 2);
    if (i + 1 < docs.length) out += ",";
    out += "\n";
  }
  out += "]\n";
  return out;
}

/// Header used for a flat table: the stored header (if any) plus every new
/// field discovered in the documents, in first-seen order.
export function unionHeader(docs: Val[], stored: string[] | null): string[] {
  const header: string[] = [];
  if (stored) {
    for (const k of stored) {
      if (!header.includes(k)) header.push(k);
    }
  }
  for (const doc of docs) {
    if (isObj(doc)) {
      for (const k of doc.keys()) {
        if (!header.includes(k)) header.push(k);
      }
    }
  }
  return header;
}

function encodeDelimited(
  docs: Val[],
  storedHeader: string[] | null,
  delimiter: string,
  opts: WriteOpts
): string {
  const header = unionHeader(docs, storedHeader);
  let out = "";
  if (opts.header) {
    out += header.map((h) => quoteCell(h, delimiter)).join(delimiter);
    out += "\n";
  }
  for (const doc of docs) {
    const cells = header.map((k) => quoteCell(cellText(getPath(doc, k)), delimiter));
    out += cells.join(delimiter);
    out += "\n";
  }
  return out;
}

/// Render a cell value as text (booleans lowercase, null empty, numbers plain).
export function cellText(v: Val | undefined): string {
  if (v === undefined || v === null) return "";
  if (v === true) return "true";
  if (v === false) return "false";
  if (typeof v === "number") {
    const out: string[] = [];
    writeNumber(out, v);
    return out.join("");
  }
  if (typeof v === "string") return v;
  return jsonSerialize(v);
}

export function quoteCell(text: string, delimiter: string): string {
  const needsQuotes =
    text.includes(delimiter) || text.includes('"') || text.includes("\n") || text.includes("\r");
  if (!needsQuotes) return text;
  let out = '"';
  for (const ch of text) {
    if (ch === '"') out += '"';
    out += ch;
  }
  out += '"';
  return out;
}

function encodeTxt(docs: Val[], opts: WriteOpts): string {
  const delim = opts.delimiter !== null ? opts.delimiter : " ";
  let out = "";
  for (const doc of docs) {
    if (isObj(doc)) {
      const raw = doc.get("$0");
      if (typeof raw === "string") {
        out += raw;
        out += "\n";
      } else {
        out += txtCells(doc).join(delim);
        out += "\n";
      }
    } else {
      out += cellText(doc);
      out += "\n";
    }
  }
  return out;
}

function isPositionalKey(k: string): boolean {
  return k.length > 1 && k.charCodeAt(0) === 36 /* $ */ && /^[0-9]+$/.test(k.slice(1));
}

/// The `$1..$n` values of a TXT row, in field order (`$0` excluded).
function txtFieldValues(map: Obj): Val[] {
  const fields = map.pairs.filter(([k]) => k !== "$0" && isPositionalKey(k));
  fields.sort((a, b) => parseInt(a[0].slice(1), 10) - parseInt(b[0].slice(1), 10));
  return fields.map(([, v]) => v);
}

function txtCells(map: Obj): string[] {
  return txtFieldValues(map).map((v) => cellText(v));
}

/// Rebuild a TXT row's `$0` line from its `$1..$n` cells after a mutation.
export function syncTxtRow(doc: Val, delimiter: string | null): void {
  const delim = delimiter !== null ? delimiter : " ";
  if (!isObj(doc)) return;
  const rawVal = doc.get("$0");
  if (typeof rawVal !== "string") return;
  const values = txtFieldValues(doc);
  if (values.length === 0) return;
  const original = splitLine(rawVal, delim, delimiter !== null);
  const cells: string[] = [];
  for (let i = 0; i < values.length; i++) {
    const raw = i < original.length ? original[i] : undefined;
    if (raw !== undefined && valEq(coerceCell(raw), values[i])) cells.push(raw);
    else cells.push(cellText(values[i]));
  }
  doc.insert("$0", cells.join(delim));
}

function valEq(a: Val, b: Val): boolean {
  if (a === b) return true;
  if (typeof a === "number" && typeof b === "number") return a === b;
  if (Array.isArray(a) && Array.isArray(b)) {
    if (a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) if (!valEq(a[i], b[i])) return false;
    return true;
  }
  if (isObj(a) && isObj(b)) {
    if (a.len() !== b.len()) return false;
    for (const [k, v] of a.pairs) {
      const other = b.get(k);
      if (other === undefined || !valEq(v, other)) return false;
    }
    return true;
  }
  return false;
}

function splitLine(line: string, delim: string, explicit: boolean): string[] {
  if (explicit) return line.split(delim);
  return line.split(/\s+/).filter((s) => s !== "");
}

// ---------------------------------------------------------------------------
// Loading & atomic saving
// ---------------------------------------------------------------------------

/// Load `path` detecting the format from its extension.
export function loadFile(path: string, opts: ReadOpts): Table {
  const ext = extension(path);
  const format = formatFromExtension(ext);
  if (format === null) {
    throw new Error(
      `unsupported file extension '.${ext}' (expected ndjson, jsonl, json, csv, tsv or txt)`
    );
  }
  const text = readFileSyncBytes(path).toString("utf8");
  return decode(text, format, opts);
}

function txtHasNamedFields(docs: Val[]): boolean {
  for (const doc of docs) {
    if (isObj(doc)) {
      for (const [k] of doc.pairs) {
        if (!(k === "$0" || isPositionalKey(k))) return true;
      }
    }
  }
  return false;
}

/// True when appending rows to this format is a pure suffix write.
export function canAppend(format: Format): boolean {
  return format === "ndjson" || format === "csv" || format === "tsv";
}

/// Encode `docs` as **rows only**, for appending to an existing file.
export function encodeAppend(
  docs: Val[],
  format: Format,
  header: string[] | null,
  opts: WriteOpts
): string {
  const rowsOnly: WriteOpts = { delimiter: opts.delimiter, header: false };
  switch (format) {
    case "ndjson":
      return encodeNdjson(docs);
    case "csv":
      return encodeDelimited(docs, header, ",", rowsOnly);
    case "tsv":
      return encodeDelimited(docs, header, "\t", rowsOnly);
    default:
      return ""; // `canAppend` gates this; TXT is positional, JSON is an array.
  }
}

/// Persist `table` atomically: write `<path>.tmp.<pid>`, flush, then rename.
export function saveAtomic(path: string, table: Table, opts: WriteOpts): void {
  if (table.format === "txt" && txtHasNamedFields(table.docs)) {
    throw new Error(
      "cannot write named fields to a .txt file: TXT is positional ($0 raw line, $1..$n cells). " +
        "Write ndjson, json, csv or tsv instead, or keep the -d delimiter form."
    );
  }
  const data = encode(table, opts);
  const tmp = path + ".tmp." + String(process.pid);
  writeFileSyncBytes(tmp, data);
  try {
    renameFileSync(tmp, path);
  } catch {
    // Windows can refuse to replace an existing target — remove and retry.
    removeFileSync(path);
    try {
      renameFileSync(tmp, path);
    } catch (e2) {
      removeFileSync(tmp);
      throw e2;
    }
  }
}

/// Dotted-path field access used by projections and CSV cell rendering.
export function getPath(doc: Val, path: string): Val | undefined {
  if (path === "") return undefined;
  let cur: Val | undefined = doc;
  if (path.charCodeAt(0) === 36 && /^[0-9]+$/.test(path)) {
    // positional TXT keys are plain fields
  }
  const parts = path.split(".");
  for (const part of parts) {
    if (cur === null || cur === undefined) return undefined;
    if (isObj(cur)) {
      cur = cur.get(part);
    } else if (Array.isArray(cur)) {
      const idx = Number(part);
      if (!Number.isInteger(idx)) return undefined;
      cur = idx >= 0 && idx < cur.length ? cur[idx] : undefined;
    } else {
      return undefined;
    }
  }
  return cur;
}

export { basename };
