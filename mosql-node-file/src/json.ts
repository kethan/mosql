// Strict + relaxed JSON parser and serializer — faithful port of
// mosql-file/src/json.rs (zero-dependency Rust original).
//
// The parser accepts ordinary RFC-8259 JSON and a friendly "relaxed" dialect:
//   * unquoted object keys   — {status: 'ACTIVE'}
//   * single-quoted strings  — {'name': 'O\'Brien'}
//   * trailing commas        — {"age": 1,}
//   * bare words as strings  — {status: ACTIVE} (fallback only)
//   * // and # line comments
//   * = and => as key/value separators
//
// Numbers are kept as f64; integers are printed back without a fraction.

/// Object storage: insertion-ordered pairs, linear lookup (mirrors Rust `Obj`).
export class Obj {
  pairs: Array<[string, Val]>;

  constructor(pairs?: Array<[string, Val]>) {
    this.pairs = pairs ? pairs : [];
  }

  static new(): Obj {
    return new Obj();
  }

  len(): number {
    return this.pairs.length;
  }

  isEmpty(): boolean {
    return this.pairs.length === 0;
  }

  get(key: string): Val | undefined {
    for (const [k, v] of this.pairs) {
      if (k === key) return v;
    }
    return undefined;
  }

  contains(key: string): boolean {
    return this.get(key) !== undefined;
  }

  /// Insert or overwrite, keeping first-insertion order.
  insert(key: string, val: Val): Val | undefined {
    for (const slot of this.pairs) {
      if (slot[0] === key) {
        const old = slot[1];
        slot[1] = val;
        return old;
      }
    }
    this.pairs.push([key, val]);
    return undefined;
  }

  remove(key: string): Val | undefined {
    for (let i = 0; i < this.pairs.length; i++) {
      if (this.pairs[i][0] === key) {
        const [, v] = this.pairs.splice(i, 1)[0];
        return v;
      }
    }
    return undefined;
  }

  keys(): string[] {
    return this.pairs.map(([k]) => k);
  }

  values(): Val[] {
    return this.pairs.map(([, v]) => v);
  }

  /// Field names in output order: requested projection first, then the rest
  /// alphabetically (the order the map this replaced produced).
  orderedKeys(preferred: string[]): string[] {
    const keys: string[] = [];
    for (const k of preferred) {
      if (this.contains(k) && !keys.includes(k)) keys.push(k);
    }
    const rest: string[] = [];
    for (const k of this.keys()) {
      if (!keys.includes(k)) rest.push(k);
    }
    rest.sort();
    for (const k of rest) keys.push(k);
    return keys;
  }
}

export type Val = null | boolean | number | string | Val[] | Obj;

export function isObj(v: Val): v is Obj {
  return v instanceof Obj;
}

export function isArr(v: Val): v is Val[] {
  return Array.isArray(v);
}

/// Build an object from field/value pairs.
export function object(pairs: Array<[string, Val]>): Obj {
  const m = Obj.new();
  for (const [k, v] of pairs) m.insert(k, v);
  return m;
}

/// MongoDB-style type name.
export function typeName(v: Val): string {
  if (v === null) return "null";
  if (typeof v === "boolean") return "bool";
  if (typeof v === "number") return "number";
  if (typeof v === "string") return "string";
  if (Array.isArray(v)) return "array";
  return "object";
}

/// Truthiness used by `$cond` / `$and` / `$or`: false/0/null/empty are falsy.
export function truthy(v: Val): boolean {
  if (v === null) return false;
  if (typeof v === "boolean") return v;
  if (typeof v === "number") return v !== 0 && !Number.isNaN(v);
  if (typeof v === "string") return v.length !== 0;
  if (Array.isArray(v)) return v.length !== 0;
  return !v.isEmpty();
}

/// Numeric value for arithmetic, decoding a numeric *string* too.
export function numericValue(v: Val): number | undefined {
  if (typeof v === "number") return v;
  if (typeof v === "string") {
    const n = parseF64(v.trim());
    return n === null ? undefined : n;
  }
  return undefined;
}

// ---------------------------------------------------------------------------
// parse_f64 — mirrors the Rust u128-mantissa implementation exactly
// ---------------------------------------------------------------------------

/// Locale-independent f64 parser (same algorithm as json.rs: 38-digit u128
/// mantissa, extra digits scale the value, binary-exponentiation pow10).
export function parseF64(s: string): number | null {
  const b = s;
  if (b.length === 0) return null;
  let i = 0;
  let neg = false;
  const c0 = b.charCodeAt(i);
  if (c0 === 0x2d /* - */) {
    neg = true;
    i += 1;
  } else if (c0 === 0x2b /* + */) {
    i += 1;
  }
  let mant = 0; // u128 exact up to 38 digits; JS doubles are exact < 2^53
  let digits = 0;
  let any = false;
  let extraExp = 0;
  while (i < b.length && isDigit(b, i)) {
    any = true;
    if (digits < 38) {
      mant = mant * 10 + (b.charCodeAt(i) - 48);
      digits += 1;
    } else {
      extraExp += 1;
    }
    i += 1;
  }
  let fracScale = 1.0;
  if (i < b.length && b.charCodeAt(i) === 0x2e /* . */) {
    i += 1;
    while (i < b.length && isDigit(b, i)) {
      any = true;
      if (digits < 38) {
        mant = mant * 10 + (b.charCodeAt(i) - 48);
        digits += 1;
        fracScale *= 10.0;
      }
      i += 1;
    }
  }
  if (!any) return null;
  let value = mant / fracScale;
  for (let k = 0; k < extraExp; k++) value *= 10.0;
  if (i < b.length && (b.charCodeAt(i) === 0x65 || b.charCodeAt(i) === 0x45)) {
    i += 1;
    let expNeg = false;
    if (i < b.length && b.charCodeAt(i) === 0x2d) {
      expNeg = true;
      i += 1;
    } else if (i < b.length && b.charCodeAt(i) === 0x2b) {
      i += 1;
    }
    let exp = 0;
    let expDigits = 0;
    while (i < b.length && isDigit(b, i)) {
      if (exp < 100000) exp = exp * 10 + (b.charCodeAt(i) - 48);
      expDigits += 1;
      i += 1;
    }
    if (expDigits === 0) return null;
    if (expNeg) exp = -exp;
    value *= pow10(exp);
  }
  if (i !== b.length) return null;
  return neg ? -value : value;
}

function isDigit(s: string, i: number): boolean {
  const c = s.charCodeAt(i);
  return c >= 0x30 && c <= 0x39;
}

/// pow10 via binary exponentiation — the exact multiplication sequence the
/// Rust implementation uses (IEEE multiplication is not associative, so the
/// order matters for bit-identical results).
function pow10(exp: number): number {
  let result = 1.0;
  let base = 10.0;
  let e = Math.abs(exp);
  while (e > 0) {
    if (e & 1) result *= base;
    base *= base;
    e >>>= 1;
  }
  return exp < 0 ? 1.0 / result : result;
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// Parse strict or relaxed JSON. Returns a labeled error string on failure.
// Error side-channel: `raise` records the message so binding-less `catch {}`
// blocks can report it without reading the caught value (which would pull the
// dynamic tier back in).
let lastThrown = "";

/** Throw `msg`, recording it for the nearest binding-less catch. */
export function raise(msg: string): never {
  lastThrown = msg;
  throw new Error(msg);
}

/** Message recorded by the most recent `raise` / `Parser.fail`. */
export function lastThrownMessage(): string {
  return lastThrown;
}

/** Clear the side-channel (called at CLI entry). */
export function resetThrown(): void {
  lastThrown = "";
}

export function parse(text: string): Val {
  return parseWith(text, null);
}

/// Parse, returning a helpful error string (Rust `Result<Val, String>`).
export function tryParse(text: string): { ok: true; val: Val } | { ok: false; err: string } {
  try {
    return { ok: true, val: parse(text) };
  } catch {
    return { ok: false, err: lastThrownMessage() };
  }
}

export function parseLabeled(text: string, label: string): Val {
  return parseWith(text, label);
}

function parseWith(text: string, label: string | null): Val {
  const p = new Parser(text, label);
  p.skipWs();
  const v = p.parseValue();
  p.skipWs();
  if (p.i < p.s.length) p.fail("trailing characters after JSON value");
  return v;
}

class JsonError extends Error {}

class Parser {
  s: string;
  i: number;
  label: string | null;

  constructor(text: string, label: string | null) {
    this.s = text;
    this.i = 0;
    this.label = label;
  }

  fail(msg: string): never {
    const body = `invalid JSON at byte ${this.i}: ${msg}`;
    const full = this.label !== null ? `${this.label}: ${body}` : body;
    lastThrown = full;
    throw new JsonError(full);
  }

  peek(): number {
    return this.i < this.s.length ? this.s.charCodeAt(this.i) : -1;
  }

  at(k: number): number {
    return this.i + k < this.s.length ? this.s.charCodeAt(this.i + k) : -1;
  }

  bump(): number {
    const c = this.peek();
    if (c >= 0) this.i += 1;
    return c;
  }

  skipWs(): void {
    while (this.i < this.s.length) {
      const c = this.s.charCodeAt(this.i);
      if (c === 32 || c === 9 || c === 10 || c === 13) {
        this.i += 1;
      } else if (c === 47 /* / */ && this.at(1) === 47) {
        // tolerate // line comments (relaxed mode convenience)
        while (this.i < this.s.length) {
          this.i += 1;
          if (this.s.charCodeAt(this.i - 1) === 10) break;
        }
      } else if (c === 35 /* # */) {
        while (this.i < this.s.length) {
          this.i += 1;
          if (this.s.charCodeAt(this.i - 1) === 10) break;
        }
      } else {
        break;
      }
    }
  }

  parseValue(): Val {
    if (this.i >= this.s.length) this.fail("unexpected end of input");
    const c = this.peek();
    if (c === 123 /* { */) return this.parseObject();
    if (c === 91 /* [ */) return this.parseArray();
    if (c === 34 /* " */ || c === 39 /* ' */) return this.parseString();
    if (c === 116 || c === 84) return this.parseLiteral("true", true);
    if (c === 102 || c === 70) return this.parseLiteral("false", false);
    if (c === 110 || c === 78) return this.parseNull();
    if (c === 45 || c === 43 || c === 46 || (c >= 48 && c <= 57)) return this.parseNumber();
    // Bare word: relaxed mode treats it as a string.
    const word = this.parseBareWord();
    if (word.length === 0) this.fail("unexpected character");
    return word;
  }

  parseLiteral(word: string, val: Val): Val {
    const start = this.i;
    for (let k = 0; k < word.length; k++) {
      const c = this.bump();
      const expected = word.charCodeAt(k);
      const ok =
        c >= 0 &&
        (c === expected ||
          (c >= 65 && c <= 90 && c + 32 === expected) ||
          (expected >= 65 && expected <= 90 && c + 32 === expected));
      if (!ok) {
        this.i = start;
        const bare = this.parseBareWord();
        if (bare.length === 0) this.fail("invalid literal");
        return bare;
      }
    }
    return val;
  }

  parseNull(): Val {
    const start = this.i;
    for (const expected of [110, 117, 108, 108]) {
      const c = this.bump();
      if (!(c === expected || c === expected - 32)) {
        this.i = start;
        const bare = this.parseBareWord();
        if (bare.length === 0) this.fail("invalid literal");
        return bare;
      }
    }
    return null;
  }

  parseBareWord(): string {
    const start = this.i;
    while (this.i < this.s.length) {
      const c = this.s.charCodeAt(this.i);
      const alnum =
        (c >= 48 && c <= 57) || (c >= 65 && c <= 90) || (c >= 97 && c <= 122);
      if (alnum || c === 95 || c === 36 || c === 45 || c === 46 || c === 43) {
        this.i += 1;
      } else if (c >= 0x80) {
        // pass multi-byte UTF-8 through untouched (char codes, not bytes:
        // JS strings are UTF-16 — surrogate pairs advance together)
        this.i += 1;
        const cc = this.s.charCodeAt(this.i);
        if (cc >= 0xdc00 && cc <= 0xdfff) this.i += 1;
      } else {
        break;
      }
    }
    return this.s.slice(start, this.i);
  }

  parseNumber(): Val {
    const start = this.i;
    let c = this.peek();
    if (c === 43 || c === 45) {
      this.i += 1;
    }
    let seenDot = false;
    let seenExp = false;
    while (this.i < this.s.length) {
      c = this.peek();
      if (c >= 48 && c <= 57) {
        this.i += 1;
      } else if (c === 46 && !seenDot && !seenExp) {
        seenDot = true;
        this.i += 1;
      } else if ((c === 101 || c === 69) && !seenExp) {
        seenExp = true;
        this.i += 1;
        const n = this.peek();
        if (n === 43 || n === 45) this.i += 1;
      } else {
        break;
      }
    }
    const text = this.s.slice(start, this.i);
    const n = parseF64(text);
    if (n === null) this.fail("invalid number");
    return n;
  }

  parseObject(): Obj {
    this.bump(); // {
    const map = Obj.new();
    for (;;) {
      this.skipWs();
      if (this.i >= this.s.length) this.fail("unterminated object");
      if (this.peek() === 125 /* } */) {
        this.bump();
        return map;
      }
      let key: string;
      const kc = this.peek();
      if (kc === 34 || kc === 39) {
        key = this.parseString();
      } else {
        const w = this.parseBareWord();
        if (w.length === 0) this.fail("expected object key");
        // `1` or `true` used as a key still works as text.
        const t = w.trim();
        key = t.length === w.length ? w : t;
      }
      this.skipWs();
      const sep = this.peek();
      if (sep === 58 /* : */) {
        this.bump();
      } else if (sep === 61 /* = */) {
        this.bump();
        const n = this.peek();
        if (n === 62 /* > */ || n === 61 /* = */) this.bump();
      } else {
        this.fail("expected ':' after object key");
      }
      this.skipWs();
      const val = this.parseValue();
      map.insert(key, val);
      this.skipWs();
      const next = this.peek();
      if (next === 44 /* , */) {
        this.bump();
      } else if (next === 125 /* } */) {
        this.bump();
        return map;
      } else {
        this.fail("expected ',' or '}' in object");
      }
    }
  }

  parseArray(): Val[] {
    this.bump(); // [
    const items: Val[] = [];
    for (;;) {
      this.skipWs();
      if (this.i >= this.s.length) this.fail("unterminated array");
      if (this.peek() === 93 /* ] */) {
        this.bump();
        return items;
      }
      const val = this.parseValue();
      items.push(val);
      this.skipWs();
      const next = this.peek();
      if (next === 44 /* , */) {
        this.bump();
      } else if (next === 93 /* ] */) {
        this.bump();
        return items;
      } else {
        this.fail("expected ',' or ']' in array");
      }
    }
  }

  parseString(): string {
    const quote = this.bump();
    let out = "";
    for (;;) {
      if (this.i >= this.s.length) this.fail("unterminated string");
      const c = this.s.charCodeAt(this.i);
      if (c === quote) {
        this.i += 1;
        return out;
      }
      if (c === 92 /* \ */) {
        this.i += 1;
        if (this.i >= this.s.length) this.fail("unterminated escape");
        const esc = this.s.charCodeAt(this.i);
        this.i += 1;
        if (esc === 34) out += '"';
        else if (esc === 39) out += "'";
        else if (esc === 92) out += "\\";
        else if (esc === 47) out += "/";
        else if (esc === 110) out += "\n";
        else if (esc === 116) out += "\t";
        else if (esc === 114) out += "\r";
        else if (esc === 98) out += "\b";
        else if (esc === 102) out += "\f";
        else if (esc === 117 /* u */) {
          const cp = this.readHex4();
          if (cp >= 0xd800 && cp < 0xdc00) {
            // high surrogate — expect a matching low surrogate
            let low = 0;
            if (this.peek() === 92 && this.at(1) === 117) {
              this.i += 2;
              low = this.readHex4();
            }
            let combined: number;
            if (low >= 0xdc00 && low < 0xe000) {
              combined = 0x10000 + ((cp - 0xd800) << 10) + (low - 0xdc00);
            } else {
              combined = 0xfffd;
            }
            out += String.fromCodePoint(combined);
          } else {
            out += String.fromCodePoint(cp <= 0x10ffff ? cp : 0xfffd);
          }
        } else if (esc === 48 /*0 */) {
          out += "\0";
        } else {
          // Unknown escape: keep the escaped char literally.
          out += String.fromCharCode(esc);
        }
        continue;
      }
      // Regular character (including multi-byte: JS strings are UTF-16, so
      // surrogate pairs come through as two char codes in order).
      out += this.s.charAt(this.i);
      this.i += 1;
    }
  }

  readHex4(): number {
    let v = 0;
    for (let k = 0; k < 4; k++) {
      if (this.i >= this.s.length) this.fail("truncated \\u escape");
      const c = this.s.charCodeAt(this.i);
      this.i += 1;
      let d: number;
      if (c >= 48 && c <= 57) d = c - 48;
      else if (c >= 97 && c <= 102) d = c - 97 + 10;
      else if (c >= 65 && c <= 70) d = c - 65 + 10;
      else this.fail("invalid \\u escape");
      v = (v << 4) | d;
    }
    return v;
  }
}

// ---------------------------------------------------------------------------
// Serialization
// ---------------------------------------------------------------------------

/// Compact serialization (objects in insertion order for nested, alphabetical
/// at the top level of `serialize` — mirrors Rust `write_value`).
export function serialize(v: Val): string {
  const out: string[] = [];
  writeValue(out, v);
  return out.join("");
}

/// Compact serialization that respects the field order recorded by
/// `setOutputOrder` (falls back to alphabetical).
export function serializeOrdered(v: Val): string {
  const out: string[] = [];
  writeOrdered(out, v);
  return out.join("");
}

/// Pretty serialization that respects the recorded field order.
export function serializePrettyOrdered(v: Val, indent: number): string {
  const out: string[] = [];
  writePrettyOrdered(out, v, indent);
  return out.join("");
}

/// Serialize using an explicit key order: top-level keys are taken from
/// `order`, nested objects keep their own (recorded) order.
export function serializeInOrder(v: Val, order: string[]): string {
  const out: string[] = [];
  writeTopOrdered(out, v, order);
  return out.join("");
}

/// Pretty variant of `serializeInOrder`.
export function serializePrettyInOrder(v: Val, order: string[], indent: number): string {
  const out: string[] = [];
  writeTopPrettyOrdered(out, v, order, indent);
  return out.join("");
}

/// Pretty JSON serialization with two-space indentation.
export function serializePretty(v: Val, indent: number): string {
  const out: string[] = [];
  writePretty(out, v, indent);
  return out.join("");
}

// Recorded field order for subsequent serializeOrdered calls (the file's
// column order, set while decoding a table).
let OUTPUT_ORDER: string[] = [];

export function setOutputOrder(order: string[]): void {
  OUTPUT_ORDER = order;
}

export function getOutputOrder(): string[] {
  return OUTPUT_ORDER;
}

function orderedKeys(map: Obj): string[] {
  return map.orderedKeys(OUTPUT_ORDER);
}

function writePrettyOrdered(out: string[], v: Val, indent: number): void {
  if (Array.isArray(v) && v.length > 0) {
    out.push("[\n");
    for (let i = 0; i < v.length; i++) {
      pushIndent(out, indent + 2);
      writePrettyOrdered(out, v[i], indent + 2);
      if (i + 1 < v.length) out.push(",");
      out.push("\n");
    }
    pushIndent(out, indent);
    out.push("]");
  } else if (isObj(v) && !v.isEmpty()) {
    const keys = orderedKeys(v);
    out.push("{\n");
    for (let i = 0; i < keys.length; i++) {
      pushIndent(out, indent + 2);
      writeString(out, keys[i]);
      out.push(": ");
      writePrettyOrdered(out, v.get(keys[i]) ?? null, indent + 2);
      if (i + 1 < keys.length) out.push(",");
      out.push("\n");
    }
    pushIndent(out, indent);
    out.push("}");
  } else {
    writeValue(out, v);
  }
}

function writeOrdered(out: string[], v: Val): void {
  if (Array.isArray(v)) {
    out.push("[");
    for (let i = 0; i < v.length; i++) {
      if (i > 0) out.push(",");
      writeOrdered(out, v[i]);
    }
    out.push("]");
  } else if (isObj(v)) {
    out.push("{");
    const keys = orderedKeys(v);
    for (let i = 0; i < keys.length; i++) {
      if (i > 0) out.push(",");
      writeString(out, keys[i]);
      out.push(":");
      writeOrdered(out, v.get(keys[i]) ?? null);
    }
    out.push("}");
  } else {
    writeValue(out, v);
  }
}

function writeTopOrdered(out: string[], v: Val, order: string[]): void {
  if (Array.isArray(v)) {
    out.push("[");
    for (let i = 0; i < v.length; i++) {
      if (i > 0) out.push(",");
      writeTopOrdered(out, v[i], order);
    }
    out.push("]");
  } else if (isObj(v)) {
    out.push("{");
    const keys = v.orderedKeys(order);
    for (let i = 0; i < keys.length; i++) {
      if (i > 0) out.push(",");
      writeString(out, keys[i]);
      out.push(":");
      writeOrdered(out, v.get(keys[i]) ?? null);
    }
    out.push("}");
  } else {
    writeValue(out, v);
  }
}

function writeTopPrettyOrdered(out: string[], v: Val, order: string[], indent: number): void {
  if (Array.isArray(v) && v.length > 0) {
    out.push("[\n");
    for (let i = 0; i < v.length; i++) {
      pushIndent(out, indent + 2);
      writeTopPrettyOrdered(out, v[i], order, indent + 2);
      if (i + 1 < v.length) out.push(",");
      out.push("\n");
    }
    pushIndent(out, indent);
    out.push("]");
  } else if (isObj(v) && !v.isEmpty()) {
    const keys = v.orderedKeys(order);
    out.push("{\n");
    for (let i = 0; i < keys.length; i++) {
      pushIndent(out, indent + 2);
      writeString(out, keys[i]);
      out.push(": ");
      writeTopPrettyOrdered(out, v.get(keys[i]) ?? null, order, indent + 2);
      if (i + 1 < keys.length) out.push(",");
      out.push("\n");
    }
    pushIndent(out, indent);
    out.push("}");
  } else {
    writeValue(out, v);
  }
}

function writePretty(out: string[], v: Val, indent: number): void {
  if (Array.isArray(v) && v.length > 0) {
    out.push("[\n");
    for (let i = 0; i < v.length; i++) {
      pushIndent(out, indent + 2);
      writePretty(out, v[i], indent + 2);
      if (i + 1 < v.length) out.push(",");
      out.push("\n");
    }
    pushIndent(out, indent);
    out.push("]");
  } else if (isObj(v) && !v.isEmpty()) {
    out.push("{\n");
    for (let i = 0; i < v.pairs.length; i++) {
      pushIndent(out, indent + 2);
      writeString(out, v.pairs[i][0]);
      out.push(": ");
      writePretty(out, v.pairs[i][1], indent + 2);
      if (i + 1 < v.pairs.length) out.push(",");
      out.push("\n");
    }
    pushIndent(out, indent);
    out.push("}");
  } else {
    writeValue(out, v);
  }
}

function pushIndent(out: string[], n: number): void {
  for (let i = 0; i < n; i++) out.push(" ");
}

function writeValue(out: string[], v: Val): void {
  if (v === null) {
    out.push("null");
  } else if (typeof v === "boolean") {
    out.push(v ? "true" : "false");
  } else if (typeof v === "number") {
    writeNumber(out, v);
  } else if (typeof v === "string") {
    writeString(out, v);
  } else if (Array.isArray(v)) {
    out.push("[");
    for (let i = 0; i < v.length; i++) {
      if (i > 0) out.push(",");
      writeValue(out, v[i]);
    }
    out.push("]");
  } else {
    out.push("{");
    // Alphabetical, matching the ordered map this replaced, so output stays
    // byte-identical to earlier versions.
    const order = v.keys();
    order.sort();
    for (let i = 0; i < order.length; i++) {
      if (i > 0) out.push(",");
      writeString(out, order[i]);
      out.push(":");
      writeValue(out, v.get(order[i]) ?? null);
    }
    out.push("}");
  }
}

/// Print a number the way JavaScript/MongoDB shells do: integers stay
/// integers, everything else round-trips through f64.
export function writeNumber(out: string[], n: number): void {
  if (!Number.isFinite(n)) {
    out.push("null");
    return;
  }
  if (n === 0) {
    out.push("0");
    return;
  }
  if (Math.trunc(n) === n && Math.abs(n) < 1e15) {
    out.push(String(Math.trunc(n)));
    return;
  }
  // Fixed notation for everyday magnitudes, scientific for extremes.
  const abs = Math.abs(n);
  if (abs >= 1e-7 && abs < 1e21) {
    out.push(fmtFixed(n, 15));
  } else {
    out.push(fmtScientific(n));
  }
}

/// Equivalent to `format!("{:.p$}", x)` with trailing-zero trimming — the
/// same round-then-carry algorithm as Rust's FmtBuf::fixed.
export function fmtFixed(x: number, fracDigits: number): string {
  let neg = false;
  let ax = x;
  if (ax < 0) {
    neg = true;
    ax = -ax;
  }
  let intPart = Math.trunc(ax);
  const frac = ax - intPart;
  // Round to the requested precision.
  const scale = pow10u64(fracDigits);
  let scaledFrac = Math.round(frac * scale);
  if (scaledFrac >= scale) {
    scaledFrac = 0;
    intPart += 1;
  }
  if (intPart >= 1e18) {
    // Fall back to scientific for very large magnitudes.
    return fmtScientific(x);
  }
  let s = neg ? "-" : "";
  s += String(intPart);
  // Trim trailing zeros of the fractional part.
  const digits = String(scaledFrac).padStart(fracDigits, "0");
  let end = fracDigits;
  while (end > 0 && digits.charCodeAt(end - 1) === 48) end -= 1;
  if (end > 0) s += "." + digits.slice(0, end);
  return s;
}

/// Scientific rendering like `1.234e18` (used for |x| outside the fixed range).
export function fmtScientific(x: number): string {
  if (x === 0) return "0";
  let exp = 0;
  let m = x;
  while (Math.abs(m) >= 10.0) {
    m /= 10.0;
    exp += 1;
  }
  while (Math.abs(m) < 1.0) {
    m *= 10.0;
    exp -= 1;
  }
  let s = fmtFixed(m, 6);
  s += "e";
  if (exp >= 0) s += "+";
  s += String(Math.abs(exp));
  return s;
}

function pow10u64(exp: number): number {
  let v = 1;
  for (let i = 0; i < exp; i++) v *= 10;
  return v;
}

/// JSON string escaping.
export function writeString(out: string[], s: string): void {
  out.push('"');
  for (const ch of s) {
    const c = ch.codePointAt(0)!;
    if (c === 34) out.push('\\"');
    else if (c === 92) out.push("\\\\");
    else if (c === 10) out.push("\\n");
    else if (c === 13) out.push("\\r");
    else if (c === 9) out.push("\\t");
    else if (c === 8) out.push("\\b");
    else if (c === 12) out.push("\\f");
    else if (c < 0x20) {
      out.push("\\u" + c.toString(16).padStart(4, "0"));
    } else {
      out.push(ch);
    }
  }
  out.push('"');
}

export function quote(s: string): string {
  const out: string[] = [];
  writeString(out, s);
  return out.join("");
}

// ---------------------------------------------------------------------------
// CLI arguments: every JSON CLI argument may start with `@` to load from file
// ---------------------------------------------------------------------------

export function loadArg(arg: string): Val {
  if (arg.startsWith("@")) {
    const path = arg.slice(1);
    const text = readFileSyncCompat(path);
    return parseLabeled(text, path);
  }
  return parse(arg);
}

// File reads go through the fs shim so scriptc's coverage sees a supported
// API (node:fs is in the supported set).
import { readFileSync, existsSync, statSync } from "node:fs";

function readFileSyncCompat(path: string): string {
  // Rust `sys::read_file` detail without reading any caught value.
  if (!existsSync(path)) {
    raise(`cannot read JSON file (${path}): No such file or directory (os error 2)`);
  }
  try {
    return readFileSync(path, "utf8");
  } catch {
    if (statIsDirectory(path)) {
      raise(`cannot read JSON file (${path}): Is a directory (os error 21)`);
    }
    raise(`cannot read JSON file (${path}): Permission denied (os error 13)`);
  }
}

function statIsDirectory(path: string): boolean {
  try {
    return statSync(path).isDirectory();
  } catch {
    return false;
  }
}

// ---------------------------------------------------------------------------
// Text helpers - hand-rolled replacements for the regex literals, so the
// binary never links the regexp runtime (parity with the Rust implementation,
// which has no regex crate either).
// ---------------------------------------------------------------------------

/** `^[0-9]+$` - at least one ASCII digit, nothing else. */
export function isDigitString(s: string): boolean {
  if (s.length === 0) return false;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c < 48 || c > 57) return false;
  }
  return true;
}

/** Rust `str::parse::<i64>()` shape: optional sign, at least one digit. */
export function isIntegerString(s: string): boolean {
  let i = 0;
  if (s.length > 0 && (s.charCodeAt(0) === 45 || s.charCodeAt(0) === 43)) i = 1;
  if (i >= s.length) return false;
  for (; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c < 48 || c > 57) return false;
  }
  return true;
}

/** Strip one trailing run of CR/LF (the `[\r\n]+$` trim). */
export function trimLineEnd(s: string): string {
  let end = s.length;
  while (end > 0) {
    const c = s.charCodeAt(end - 1);
    if (c !== 10 && c !== 13) break;
    end -= 1;
  }
  return end === s.length ? s : s.slice(0, end);
}

const WHITESPACE = " \t\n\v\f\r\u00a0\u1680\u2000\u2001\u2002\u2003\u2004\u2005\u2006\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000\ufeff";

/** `s.split(/\s+/).filter((x) => x !== "")` - same semantics, no regexp. */
export function splitWhitespace(s: string): string[] {
  const out: string[] = [];
  let current = "";
  let sawAny = false;
  for (let i = 0; i < s.length; i++) {
    const c = s.charAt(i);
    if (WHITESPACE.indexOf(c) >= 0) {
      if (sawAny) {
        out.push(current);
        current = "";
        sawAny = false;
      }
    } else {
      current += c;
      sawAny = true;
    }
  }
  if (sawAny) out.push(current);
  return out;
}

/** Strip one leading `-` or `+` (the `^[-+]` replace). */
export function stripSignPrefix(s: string): string {
  if (s.length > 0) {
    const c = s.charCodeAt(0);
    if (c === 45 || c === 43) return s.slice(1);
  }
  return s;
}
