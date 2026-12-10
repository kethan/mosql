// `schema`: one streaming pass that describes a file — port of
// mosql-file/src/schema.rs.

import type { Val } from "./json.ts";
import { Obj, isObj, typeName, fmtFixed, fmtScientific } from "./json.ts";
import type { Format, ReadOpts } from "./codec.ts";
import { scanText, readText } from "./codec.ts";

/// Rows sampled for the "does the type change" question.
export const DEFAULT_SAMPLE = 20000;

/// How many distinct values to remember per string field.
const MAX_DISTINCT = 25;

class Field {
  seen = 0;
  present = 0;
  types = new Map<string, number>();
  distinct: string[] = [];
  distinctOverflow = false;
  min: number | null = null;
  max: number | null = null;
  sample: string | null = null;

  observe(v: Val): void {
    this.seen += 1;
    if (v === null) return;
    this.present += 1;
    const t = typeName(v);
    this.types.set(t, (this.types.get(t) ?? 0) + 1);
    if (this.sample === null) this.sample = short(v);
    if (typeof v === "number") {
      if (this.min === null || v < this.min) this.min = v;
      if (this.max === null || v > this.max) this.max = v;
    } else if (typeof v === "string") {
      if (!this.distinctOverflow) {
        if (!this.distinct.includes(v)) {
          this.distinct.push(v);
          if (this.distinct.length > MAX_DISTINCT) {
            this.distinctOverflow = true;
            this.distinct = [];
          }
        }
      }
    }
  }

  typeLabel(): string {
    if (this.types.size === 1) {
      return this.types.keys().next().value as string;
    }
    if (this.types.size === 0) return "null";
    const parts: string[] = [];
    for (const [name, n] of this.types) parts.push(`${name}:${n}`);
    return `mixed(${parts.join(",")})`;
  }
}

function short(v: Val): string {
  if (typeof v === "string") {
    const chars = Array.from(v);
    const cut = chars.slice(0, 28).join("");
    return chars.length > cut.length ? `"${cut}…"` : `"${cut}"`;
  }
  if (typeof v === "number") return formatNum(v);
  if (typeof v === "boolean") return v ? "true" : "false";
  if (v === null) return "null";
  if (Array.isArray(v)) return `[${v.length} items]`;
  if (isObj(v)) return `{${v.len()} fields}`;
  return String(v);
}

/// Integers print without a trailing `.0`; everything else keeps up to two
/// decimals. |n| >= 1e15 goes to scientific notation.
export function formatNum(n: number): string {
  if (Math.abs(n) >= 1e15) return fmtScientific(n);
  return fmtFixed(n, 2);
}

export class Schema {
  rows: number;
  sampled: boolean;
  fields: Array<[string, Field]>;

  constructor(rows: number, sampled: boolean, fields: Array<[string, Field]>) {
    this.rows = rows;
    this.sampled = sampled;
    this.fields = fields;
  }

  /// Sort fields by how often they appear, keeping first-seen order for ties
  /// (JS Array.sort is stable, like Rust's slice::sort_by).
  ordered(): Array<[string, Field]> {
    return this.fields.slice().sort((a, b) => b[1].present - a[1].present);
  }

  toVal(): Val {
    const list: Val[] = [];
    for (const [name, f] of this.ordered()) {
      const o = Obj.new();
      o.insert("field", name);
      o.insert("type", f.typeLabel());
      o.insert("percent", this.rows === 0 ? 0 : (f.seen * 100) / this.rows);
      if (f.min !== null && f.max !== null) {
        o.insert("min", f.min);
        o.insert("max", f.max);
      }
      if (f.distinct.length > 0) {
        const sorted = f.distinct.slice().sort();
        const vals: Val[] = [];
        for (const s of sorted) vals.push(s);
        o.insert("distinct", vals);
      } else if (f.distinctOverflow) {
        o.insert("distinct", `>${MAX_DISTINCT}`);
      }
      if (f.sample !== null) o.insert("sample", f.sample);
      list.push(o);
    }
    const top = Obj.new();
    top.insert("rows", this.rows);
    top.insert("sampled", this.sampled);
    top.insert("fields", list);
    return top;
  }

  toText(): string {
    let out = "";
    const rows = this.rows;
    out += `${rows} row${rows === 1 ? "" : "s"}${this.sampled ? " (sampled)" : ""}\n`;
    if (this.fields.length === 0) {
      out += "  (no object fields)\n";
      return out;
    }
    const ordered = this.ordered();
    let width = 0;
    for (const [n] of ordered) width = Math.max(width, Array.from(n).length);
    width = Math.min(Math.max(width, 3), 19);

    for (const [name, f] of ordered) {
      const pct = rows === 0 ? 0 : (f.seen * 100) / rows;
      let presence: string;
      if (pct >= 99.95) presence = "always";
      else if (pct < 0.05 && f.seen > 0) presence = "<0.1%";
      else presence = `${fmtFixed(pct, 0)}%`;
      out += "  ";
      out += pushPadded(name, width);
      out += "  ";
      out += pushPadded(f.typeLabel(), 20);
      out += "  ";
      out += pushPadded(presence, 7);
      out += "  ";
      out += describe(f);
      out += "\n";
    }
    return out;
  }
}

function pushPadded(s: string, width: number): string {
  let out = s;
  for (let i = Array.from(s).length; i < width; i++) out += " ";
  return out;
}

function describe(f: Field): string {
  if (f.present === 0) return "all null";
  if (f.min !== null && f.max !== null) return `${formatNum(f.min)} … ${formatNum(f.max)}`;
  if (f.distinctOverflow) return `>${MAX_DISTINCT} distinct`;
  if (f.distinct.length > 0) {
    const vals = f.distinct.slice().sort();
    const joined = vals
      .map((s) => {
        const chars = Array.from(s);
        return chars.length > 20 ? `"${chars.slice(0, 20).join("")}…"` : `"${s}"`;
      })
      .join(" | ");
    return joined;
  }
  return f.sample ?? "";
}

/// Read `path` and summarise it. `sample` caps the rows visited.
export function ofFile(path: string, format: Format, opts: ReadOpts, sample: number): Schema {
  const text = readText(path);
  const fields: Array<[string, Field]> = [];
  const index = new Map<string, number>();
  const result = scanText(
    text,
    format,
    opts,
    sample,
    (doc) => {
      if (isObj(doc)) {
        // Rust iterates the BTreeMap in sorted order; match that so the
        // first-seen field order is identical.
        const keys = doc.keys().slice().sort();
        for (const k of keys) {
          const v = doc.get(k);
          if (v === undefined) continue;
          let slot = index.get(k);
          if (slot === undefined) {
            slot = fields.length;
            fields.push([k, new Field()]);
            index.set(k, slot);
          }
          fields[slot][1].observe(v);
        }
      }
      return true;
    }
  );
  return new Schema(result.visited, !result.complete, fields);
}
