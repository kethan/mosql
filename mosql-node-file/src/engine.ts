// Query engine — faithful port of mosql-file/src/engine.rs.
//
// Paths, equality/ordering, query filters, aggregation expressions,
// projection, update modifiers, sorting, the pipeline executor and distinct.

import type { Val } from "./json.ts";
import { Obj, isObj, typeName, truthy, numericValue, serialize as jsonSerialize, writeNumber, parse as jsonParse, isDigitString, raise } from "./json.ts";
import { isMatch as patternMatch } from "./pattern.ts";

export type EngineResult<T> = { ok: true; val: T } | { ok: false; err: string };

function ok<T>(val: T): EngineResult<T> {
  return { ok: true, val };
}
function err<T>(msg: string): EngineResult<T> {
  return { ok: false, err: msg };
}
function unwrap<T>(r: EngineResult<T>): T {
  if (!r.ok) raise(r.err);
  return r.val;
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

export function getPath(v: Val, path: string): Val | undefined {
  if (path === "") return v;
  let cur: Val | undefined = v;
  for (const seg of path.split(".")) {
    if (cur === null || cur === undefined) return undefined;
    if (isObj(cur)) {
      cur = cur.get(seg);
    } else if (Array.isArray(cur)) {
      const idx = Number(seg);
      if (!Number.isInteger(idx) || idx < 0 || idx >= cur.length) return undefined;
      cur = cur[idx];
    } else {
      return undefined;
    }
  }
  return cur;
}

function getSegments(v: Val, segs: string[]): Val | undefined {
  let cur: Val | undefined = v;
  for (const seg of segs) {
    if (cur === null || cur === undefined) return undefined;
    if (isObj(cur)) {
      cur = cur.get(seg);
    } else if (Array.isArray(cur)) {
      const idx = Number(seg);
      if (!Number.isInteger(idx) || idx < 0 || idx >= cur.length) return undefined;
      cur = cur[idx];
    } else {
      return undefined;
    }
  }
  return cur;
}

/// Write `val` at `path`, creating intermediate objects/arrays as needed.
export function setPath(v: Val, path: string, val: Val): void {
  setPathSegments(v, path.split("."), val);
}

function setPathSegments(v: Val, segs: string[], val: Val): void {
  if (segs.length === 0) {
    // (caller replaces the root value; unreachable via setPath)
    return;
  }
  const seg = segs[0];
  if (isObj(v)) {
    if (segs.length === 1) {
      v.insert(seg, val);
      return;
    }
    const nextIsIndex = isDigitString(segs[1]);
    let entry = v.get(seg);
    if (entry === undefined) {
      entry = nextIsIndex ? [] : Obj.new();
      v.insert(seg, entry);
    }
    if (!(isObj(entry) || Array.isArray(entry))) {
      entry = nextIsIndex ? [] : Obj.new();
      v.insert(seg, entry);
    }
    setPathSegments(entry, segs.slice(1), val);
  } else if (Array.isArray(v)) {
    let idx = Number(seg);
    if (!Number.isInteger(idx) || idx < 0) idx = 0;
    while (v.length <= idx) v.push(null);
    if (segs.length === 1) {
      v.splice(idx, 1, val);
    } else {
      let child = v[idx];
      if (!(isObj(child) || Array.isArray(child))) {
        child = Obj.new();
        v.splice(idx, 1, child);
      }
      setPathSegments(child, segs.slice(1), val);
    }
  } else {
    // Scalar container: replace with an object and continue — the Rust code
    // mutates through &mut; in TS the caller's reference must be an Obj/Arr.
    raise("internal: set_path hit a scalar root");
  }
}

/// Remove `path`; returns the removed value.
export function unsetPath(v: Val, path: string): Val | undefined {
  if (path === "") return undefined;
  const dot = path.indexOf(".");
  const head = dot >= 0 ? path.slice(0, dot) : path;
  const rest = dot >= 0 ? path.slice(dot + 1) : null;
  if (isObj(v)) {
    if (rest === null) return v.remove(head);
    const child = v.get(head);
    if (child === undefined || child === null) return undefined;
    return unsetPath(child, rest);
  }
  if (Array.isArray(v)) {
    const idx = Number(head);
    if (!Number.isInteger(idx) || idx < 0) return undefined;
    if (rest === null) {
      if (idx < v.length) {
        const [removed] = v.splice(idx, 1);
        return removed;
      }
      return undefined;
    }
    if (idx >= v.length) return undefined;
    return unsetPath(v[idx], rest);
  }
  return undefined;
}

// ---------------------------------------------------------------------------
// Equality & ordering
// ---------------------------------------------------------------------------

/// Structural equality with numeric comparison across int/float (all Num).
export function valuesEqual(a: Val, b: Val): boolean {
  if (typeof a === "number" && typeof b === "number") {
    return a === b || (Number.isNaN(a) && Number.isNaN(b));
  }
  if (Array.isArray(a) && Array.isArray(b)) {
    if (a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) if (!valuesEqual(a[i], b[i])) return false;
    return true;
  }
  if (isObj(a) && isObj(b)) {
    if (a.len() !== b.len()) return false;
    for (const [k, v] of a.pairs) {
      const other = b.get(k);
      if (other === undefined || !valuesEqual(v, other)) return false;
    }
    return true;
  }
  return a === b;
}

/// Ordering used by `$sort` / `$min` / `$max`: numbers, then strings, then
/// booleans; null sorts last (like MongoDB's ascending null placement).
export function compareValues(a: Val, b: Val): number {
  const rank = (v: Val): number => {
    if (v === null) return 5;
    if (typeof v === "number") return 0;
    if (typeof v === "string") return 1;
    if (typeof v === "boolean") return 2;
    if (Array.isArray(v)) return 3;
    return 4;
  };
  const ra = rank(a);
  const rb = rank(b);
  if (ra !== rb) return ra < rb ? -1 : 1;
  if (typeof a === "number" && typeof b === "number") {
    if (a < b) return -1;
    if (a > b) return 1;
    return 0;
  }
  if (typeof a === "string" && typeof b === "string") {
    return compareStrings(a, b);
  }
  if (typeof a === "boolean" && typeof b === "boolean") {
    return a === b ? 0 : a ? 1 : -1;
  }
  return 0;
}

/// Lexicographic compare on UTF-16 code units (what JS `<` on strings does,
/// without pulling the dynamic-tier string-compare builtin).
function compareStrings(a: string, b: string): number {
  const n = a.length < b.length ? a.length : b.length;
  for (let i = 0; i < n; i++) {
    const ca = a.charCodeAt(i);
    const cb = b.charCodeAt(i);
    if (ca !== cb) return ca < cb ? -1 : 1;
  }
  if (a.length === b.length) return 0;
  return a.length < b.length ? -1 : 1;
}

/// Compare two documents on pre-split sort keys (shared by sort and top-k).
function cmpDocs(a: Val, b: Val, keyPaths: Array<{ segs: string[]; desc: boolean }>): number {
  for (const { segs, desc } of keyPaths) {
    const av = getSegments(a, segs);
    const bv = getSegments(b, segs);
    let ord: number;
    if (av === undefined && bv === undefined) ord = 0;
    else if (av === undefined) ord = 1; // None > Some
    else if (bv === undefined) ord = -1;
    else ord = compareValues(av, bv);
    if (ord !== 0) return desc ? -ord : ord;
  }
  return 0;
}

function keyPathsOf(keys: Array<[string, boolean]>): Array<{ segs: string[]; desc: boolean }> {
  return keys.map(([field, desc]) => ({ segs: field.split("."), desc }));
}

/// Stable multi-key sort.
export function sortDocs(docs: Val[], keys: Array<[string, boolean]>): void {
  if (keys.length === 0) return;
  const kp = keyPathsOf(keys);
  stableSort(docs, (a, b) => cmpDocs(a, b, kp));
}

/// Array.prototype.sort is stable in modern JS engines (and required by ES2019).
function stableSort(docs: Val[], cmp: (a: Val, b: Val) => number): void {
  docs.sort(cmp);
}

/// Keep only the first `k` documents under `keys`, in sorted order.
export function topK(docs: Val[], keys: Array<[string, boolean]>, k: number): void {
  if (keys.length === 0 || docs.length <= k) {
    sortDocs(docs, keys);
    if (docs.length > k) docs.length = k;
    return;
  }
  // Correctness first: full sort + truncate. (Rust ships a bounded heap as a
  // memory optimisation; results are identical.)
  sortDocs(docs, keys);
  if (docs.length > k) docs.length = k;
}

// ---------------------------------------------------------------------------
// Query filters
// ---------------------------------------------------------------------------

const LOGICAL_OPS = ["$and", "$or", "$nor", "$not", "$expr", "$where", "$comment"];

function isLogicalOperator(key: string): boolean {
  return LOGICAL_OPS.includes(key);
}

const FIELD_OPS = [
  "$eq",
  "$ne",
  "$gt",
  "$gte",
  "$lt",
  "$lte",
  "$in",
  "$nin",
  "$exists",
  "$type",
  "$size",
  "$regex",
  "$options",
  "$not",
  "$elemMatch",
  "$all",
];

function isFieldOperator(op: string): boolean {
  return FIELD_OPS.includes(op);
}

function guardOperator(op: string): EngineResult<void> {
  if (FIELD_OPS.includes(op) || ["$and", "$or", "$nor", "$expr", "$where"].includes(op)) return ok(undefined);
  return err(`unknown query operator ${op}`);
}

/// True when a filter cannot reject anything, so callers may skip matching.
export function isMatchAll(query: Val): boolean {
  if (query === null) return true;
  if (isObj(query)) {
    if (query.len() === 0) return true;
    if (query.len() === 1) {
      const [k, v] = query.pairs[0];
      if (k === "$expr" && v === true) return true;
      if (k === "$and" && Array.isArray(v) && v.length === 0) return true;
    }
  }
  return false;
}

/// Evaluate a query against a document.
export function matches(doc: Val, query: Val): EngineResult<boolean> {
  if (query === null) return ok(true);
  if (!isObj(query)) return err("query must be a JSON object");
  if (query.len() === 0) return ok(true);
  for (const [key, cond] of query.pairs) {
    if (isLogicalOperator(key)) {
      let good: EngineResult<boolean>;
      switch (key) {
        case "$and": {
          if (!Array.isArray(cond)) return err("$and requires an array");
          let all = true;
          for (const clause of cond) {
            const r = matches(doc, clause);
            if (!r.ok) return err(r.err);
            if (!r.val) {
              all = false;
              break;
            }
          }
          good = ok(all);
          break;
        }
        case "$or": {
          if (!Array.isArray(cond)) return err("$or requires an array");
          let any = false;
          for (const clause of cond) {
            const r = matches(doc, clause);
            if (!r.ok) return err(r.err);
            if (r.val) {
              any = true;
              break;
            }
          }
          good = ok(any);
          break;
        }
        case "$nor": {
          if (!Array.isArray(cond)) return err("$nor requires an array");
          let none = true;
          for (const clause of cond) {
            const r = matches(doc, clause);
            if (!r.ok) return err(r.err);
            if (r.val) {
              none = false;
              break;
            }
          }
          good = ok(none);
          break;
        }
        case "$not": {
          const r = matches(doc, cond);
          if (!r.ok) return err(r.err);
          good = ok(!r.val);
          break;
        }
        case "$expr":
          good = evalExprCond(doc, cond);
          break;
        case "$where":
          return err("$where is not supported by mosql-file");
        default:
          return err(`unknown query operator ${key}`);
      }
      if (!good.ok) return err(good.err);
      if (!good.val) return ok(false);
      continue;
    }
    const actual = getPath(doc, key);
    const r = matchCondition(actual, cond, doc);
    if (!r.ok) return err(r.err);
    if (!r.val) return ok(false);
  }
  return ok(true);
}

/// Convert a query into the `field: value` prefix used by `--upsert`.
export function queryToDoc(query: Val): Val {
  const out = Obj.new();
  collectQueryFields(query, out);
  return out;
}

function collectQueryFields(query: Val, out: Obj): void {
  if (!isObj(query)) return;
  for (const [key, cond] of query.pairs) {
    if (key === "$and") {
      if (Array.isArray(cond)) for (const clause of cond) collectQueryFields(clause, out);
      continue;
    }
    if (key.startsWith("$")) continue;
    // `{field: {$eq: 3}}` contributes field=3; ranges do not.
    if (isObj(cond)) {
      if (cond.len() === 1) {
        const eq = cond.get("$eq");
        if (eq !== undefined) {
          out.insert(key, eq);
          continue;
        }
      }
      continue;
    }
    out.insert(key, cond);
  }
}

function matchCondition(actual: Val | undefined, cond: Val, doc: Val): EngineResult<boolean> {
  // Operator object (any key starting with `$`)?
  if (isObj(cond)) {
    if (cond.pairs.some(([k]) => k.startsWith("$"))) {
      let options: string | null = null;
      const optVal = cond.get("$options");
      if (typeof optVal === "string") options = optVal;
      for (const [op, arg] of cond.pairs) {
        if (op === "$options") continue;
        const g = guardOperator(op);
        if (!g.ok) return err(g.err);
        let good: boolean;
        switch (op) {
          case "$eq":
            good = compareEq(actual, arg);
            break;
          case "$ne":
            good = !compareEq(actual, arg);
            break;
          case "$gt":
            good = compareCmp(actual, arg, (o) => o > 0);
            break;
          case "$gte":
            good = compareCmp(actual, arg, (o) => o >= 0);
            break;
          case "$lt":
            good = compareCmp(actual, arg, (o) => o < 0);
            break;
          case "$lte":
            good = compareCmp(actual, arg, (o) => o <= 0);
            break;
          case "$in":
            good = inList(actual, arg);
            break;
          case "$nin":
            good = !inList(actual, arg);
            break;
          case "$exists": {
            const want = truthy(arg);
            const exists = actual !== undefined && actual !== null;
            good = exists === want;
            break;
          }
          case "$type":
            good = typeMatch(actual, arg);
            break;
          case "$size": {
            good =
              actual !== undefined &&
              Array.isArray(actual) &&
              typeof arg === "number" &&
              actual.length === arg;
            break;
          }
          case "$regex": {
            const r = regexMatch(actual, arg, options);
            if (!r.ok) return err(r.err);
            good = r.val;
            break;
          }
          case "$not": {
            // `{field: {$not: {$gt: 5}}}` and `{$not: "pattern"}`
            if (isObj(arg)) {
              if (arg.pairs.some(([k]) => isFieldOperator(k))) {
                const merged = new Obj(arg.pairs.map(([k, v]): [string, Val] => [k, v]));
                if (options !== null) merged.insert("$options", options);
                const r = matchCondition(actual, merged, doc);
                if (!r.ok) return err(r.err);
                good = !r.val;
              } else {
                const r = matchCondition(actual, arg, doc);
                if (!r.ok) return err(r.err);
                good = !r.val;
              }
            } else if (typeof arg === "string") {
              good = !patternMatch(arg, textOf(actual), options === "i");
            } else {
              const r = matchCondition(actual, arg, doc);
              if (!r.ok) return err(r.err);
              good = !r.val;
            }
            break;
          }
          case "$elemMatch": {
            good = false;
            if (actual !== undefined && Array.isArray(actual)) {
              for (const item of actual) {
                let hit: EngineResult<boolean>;
                if (isObj(arg) && arg.pairs.some(([k]) => isFieldOperator(k))) {
                  hit = matchCondition(item, arg, item);
                } else {
                  hit = matches(item, arg);
                }
                if (!hit.ok) return err(hit.err);
                if (hit.val) {
                  good = true;
                  break;
                }
              }
            }
            break;
          }
          case "$all": {
            good = false;
            if (actual !== undefined && Array.isArray(actual) && Array.isArray(arg)) {
              good = arg.every((w) => actual.some((i) => valuesEqual(i, w)));
            }
            break;
          }
          default:
            return err(`unknown query operator ${op}`);
        }
        if (!good) return ok(false);
      }
      return ok(true);
    }
    return ok(actual !== undefined && valuesEqual(actual, cond));
  }
  if (cond === null) {
    // MongoDB matches missing fields with null as well.
    return ok(actual === undefined || actual === null);
  }
  return ok(actual !== undefined && valuesEqual(actual, cond));
}

function compareEq(actual: Val | undefined, wanted: Val): boolean {
  if (actual === undefined) return wanted === null;
  return valuesEqual(actual, wanted);
}

function compareCmp(actual: Val | undefined, wanted: Val, okOrd: (o: number) => boolean): boolean {
  if (actual === undefined || actual === null) return false;
  // Only comparable values participate in range checks.
  const aIsNum = typeof actual === "number";
  const wIsNum = typeof wanted === "number";
  if (aIsNum && wIsNum) {
    // comparable
  } else if (!aIsNum && !wIsNum) {
    const bothStr = typeof actual === "string" && typeof wanted === "string";
    const bothBool = typeof actual === "boolean" && typeof wanted === "boolean";
    if (!bothStr && !bothBool) return false;
  } else {
    return false;
  }
  return okOrd(compareValues(actual, wanted));
}

function inList(actual: Val | undefined, arg: Val): boolean {
  if (!Array.isArray(arg)) return false;
  if (actual === undefined) return arg.some((v) => v === null);
  return arg.some((v) => valuesEqual(actual, v));
}

function typeMatch(actual: Val | undefined, arg: Val): boolean {
  if (typeof arg !== "string") return false;
  const name = actual === undefined ? "undefined" : typeName(actual);
  switch (arg) {
    case "number":
      return name === "number";
    case "string":
      return name === "string";
    case "bool":
    case "boolean":
      return name === "bool";
    case "array":
      return name === "array";
    case "object":
      return name === "object";
    case "null":
      return name === "null";
    case "undefined":
      return name === "undefined";
    case "double":
    case "int":
    case "long":
    case "decimal":
      return name === "number";
    default:
      return false;
  }
}

function regexMatch(actual: Val | undefined, arg: Val, options: string | null): EngineResult<boolean> {
  const ignoreCase = options !== null && options.includes("i");
  if (typeof arg === "string") return ok(patternMatch(arg, textOf(actual), ignoreCase));
  if (isObj(arg)) {
    const patVal = arg.get("$regex");
    const pat = typeof patVal === "string" ? patVal : "";
    const optVal = arg.get("$options");
    const ic =
      typeof optVal === "string" ? optVal.includes("i") : ignoreCase;
    return ok(patternMatch(pat, textOf(actual), ic));
  }
  return ok(false);
}

/// Text representation used by `$regex`/`$like` comparisons.
export function textOf(actual: Val | undefined): string {
  if (actual === undefined || actual === null) return "";
  if (typeof actual === "string") return actual;
  if (typeof actual === "number") {
    const out: string[] = [];
    writeNumber(out, actual);
    return out.join("");
  }
  if (typeof actual === "boolean") return actual ? "true" : "false";
  return jsonSerialize(actual);
}

// ---------------------------------------------------------------------------
// Expressions ($expr, $project, $group)
// ---------------------------------------------------------------------------

function evalExprCond(doc: Val, expr: Val): EngineResult<boolean> {
  if (!isObj(expr)) return err("$expr requires an object");
  const first = expr.pairs[0];
  if (first === undefined) return err("$expr requires an operator");
  const [op, args] = first;
  if (!expr.contains(op)) return err(`unknown operator ${op}`);
  switch (op) {
    case "$eq":
    case "$ne":
    case "$gt":
    case "$gte":
    case "$lt":
    case "$lte": {
      const pair = twoArgs(args);
      if (!pair.ok) return err(pair.err);
      const l = evalValue(doc, pair.val[0]);
      if (!l.ok) return err(l.err);
      const r = evalValue(doc, pair.val[1]);
      if (!r.ok) return err(r.err);
      const ord = compareValues(l.val, r.val);
      const eq = valuesEqual(l.val, r.val);
      let res: boolean;
      switch (op) {
        case "$eq":
          res = eq;
          break;
        case "$ne":
          res = !eq;
          break;
        case "$gt":
          res = ord > 0;
          break;
        case "$gte":
          res = ord >= 0;
          break;
        case "$lt":
          res = ord < 0;
          break;
        default:
          res = ord <= 0;
      }
      return ok(res);
    }
    case "$and":
    case "$or": {
      if (!Array.isArray(args)) return err(`${op} requires an array`);
      let acc = op === "$and";
      for (const item of args) {
        const v = evalExprCond(doc, item);
        if (!v.ok) return err(v.err);
        if (op === "$and") acc = acc && v.val;
        else acc = acc || v.val;
      }
      return ok(acc);
    }
    case "$not": {
      const v = evalExprCond(doc, args);
      if (!v.ok) return err(v.err);
      return ok(!v.val);
    }
    default: {
      // Fall back to scalar truthiness of the computed value.
      const v = evalValue(doc, expr);
      if (!v.ok) return err(v.err);
      return ok(truthy(v.val));
    }
  }
}

function twoArgs(args: Val): EngineResult<[Val, Val]> {
  if (!Array.isArray(args)) return err("comparison requires a two-element array");
  if (args.length < 2) return err("comparison requires two operands");
  return ok([args[0], args[1]]);
}

/// Evaluate an aggregation expression against `doc`.
export function evalValue(doc: Val, expr: Val): EngineResult<Val> {
  if (typeof expr === "string") {
    // `$$3` addresses the field literally named `$3`; a single `$` strips to
    // the path "3" (doubling escapes so positional columns are reachable).
    if (expr.startsWith("$$")) {
      const v = getPath(doc, expr.slice(1));
      return ok(v === undefined ? null : v);
    }
    if (expr.startsWith("$")) {
      const v = getPath(doc, expr.slice(1));
      return ok(v === undefined ? null : v);
    }
    return ok(expr);
  }
  if (Array.isArray(expr)) {
    const out: Val[] = [];
    for (const item of expr) {
      const v = evalValue(doc, item);
      if (!v.ok) return err(v.err);
      out.push(v.val);
    }
    return ok(out);
  }
  if (isObj(expr)) {
    const first = expr.pairs[0];
    if (first === undefined) return ok(Obj.new());
    const [key, rawArg] = first;
    if (!key.startsWith("$")) {
      // Literal object: evaluate each field.
      const out = Obj.new();
      for (const [k, v] of expr.pairs) {
        const ev = evalValue(doc, v);
        if (!ev.ok) return err(ev.err);
        out.insert(k, ev.val);
      }
      return ok(out);
    }
    const arg = expr.get(key);
    if (arg === undefined) return err(`missing key ${key}`);
    const num = (x: Val): number | null => (typeof x === "number" ? x : null);
    const arglist = (a: Val): Val[] => (Array.isArray(a) ? a : [a]);
    switch (key) {
      case "$concat": {
        let out = "";
        for (const item of arglist(arg)) {
          const v = evalValue(doc, item);
          if (!v.ok) return err(v.err);
          out += textOf(v.val);
        }
        return ok(out);
      }
      case "$toLower": {
        const v = evalValue(doc, firstArg(arg));
        if (!v.ok) return err(v.err);
        return ok(textOf(v.val).toLowerCase());
      }
      case "$toUpper": {
        const v = evalValue(doc, firstArg(arg));
        if (!v.ok) return err(v.err);
        return ok(textOf(v.val).toUpperCase());
      }
      case "$add":
      case "$subtract":
      case "$multiply":
      case "$divide":
      case "$mod": {
        const list = arglist(arg);
        const nums: Array<number | null> = [];
        for (const item of list) {
          const v = evalValue(doc, item);
          if (!v.ok) return err(v.err);
          nums.push(num(v.val));
        }
        switch (key) {
          case "$add":
            return ok(nums.reduce<number>((s, n) => s + (n ?? 0), 0));
          case "$subtract": {
            const a = nums.length > 0 && nums[0] !== null ? nums[0] : 0;
            const b = nums.length > 1 && nums[1] !== null ? nums[1] : 0;
            return ok(a - b);
          }
          case "$multiply": {
            let acc = 1;
            for (const n of nums) acc *= n ?? 0;
            return ok(acc);
          }
          case "$divide": {
            const a = nums.length > 0 && nums[0] !== null ? nums[0] : 0;
            const b = nums.length > 1 && nums[1] !== null ? nums[1] : 0;
            return ok(b === 0 ? null : a / b);
          }
          default: {
            const a = nums.length > 0 && nums[0] !== null ? nums[0] : 0;
            const b = nums.length > 1 && nums[1] !== null ? nums[1] : 0;
            return ok(b === 0 ? null : a % b);
          }
        }
      }
      case "$cond": {
        // Array form [$cond, then, else] or object {if, then, else}.
        if (isObj(arg)) {
          const ifVal = arg.get("if");
          let cond = false;
          if (ifVal !== undefined) {
            const ev = evalValue(doc, ifVal);
            if (!ev.ok) return err(ev.err);
            cond = truthy(ev.val);
          }
          return evalValue(doc, cond ? (arg.get("then") ?? null) : (arg.get("else") ?? null));
        }
        if (!Array.isArray(arg)) return err("$cond requires [$cond, then, else]");
        if (arg.length < 3) return err("$cond requires [$cond, then, else]");
        const c = evalValue(doc, arg[0]);
        if (!c.ok) return err(c.err);
        return truthy(c.val) ? evalValue(doc, arg[1]) : evalValue(doc, arg[2]);
      }
      case "$ifNull": {
        const list = arglist(arg);
        const v = evalValue(doc, list.length > 0 ? list[0] : null);
        if (!v.ok) return err(v.err);
        if (v.val === null) return evalValue(doc, list.length > 1 ? list[1] : null);
        return ok(v.val);
      }
      case "$size": {
        const v = evalValue(doc, firstArg(arg));
        if (!v.ok) return err(v.err);
        return ok(Array.isArray(v.val) ? v.val.length : null);
      }
      case "$literal":
        return ok(arg);
      case "$eq":
      case "$ne":
      case "$gt":
      case "$gte":
      case "$lt":
      case "$lte": {
        const pair = twoArgs(arg);
        if (!pair.ok) return err(pair.err);
        const l = evalValue(doc, pair.val[0]);
        if (!l.ok) return err(l.err);
        const r = evalValue(doc, pair.val[1]);
        if (!r.ok) return err(r.err);
        const eq = valuesEqual(l.val, r.val);
        const ord = compareValues(l.val, r.val);
        let res: boolean;
        switch (key) {
          case "$eq":
            res = eq;
            break;
          case "$ne":
            res = !eq;
            break;
          case "$gt":
            res = ord > 0;
            break;
          case "$gte":
            res = ord >= 0;
            break;
          case "$lt":
            res = ord < 0;
            break;
          default:
            res = ord <= 0;
        }
        return ok(res);
      }
      case "$and":
      case "$or": {
        const list = arglist(arg);
        let acc = key === "$and";
        for (const item of list) {
          const v = evalValue(doc, item);
          if (!v.ok) return err(v.err);
          const t = truthy(v.val);
          if (key === "$and") acc = acc && t;
          else acc = acc || t;
        }
        return ok(acc);
      }
      case "$not": {
        const v = evalValue(doc, firstArg(arg));
        if (!v.ok) return err(v.err);
        return ok(!truthy(v.val));
      }
      default:
        return err(`unsupported expression operator ${key}`);
    }
  }
  return ok(expr);
}

function firstArg(arg: Val): Val {
  if (Array.isArray(arg)) {
    if (arg.length === 0) raise("expression requires an argument");
    return arg[0];
  }
  return arg;
}

// ---------------------------------------------------------------------------
// Projection
// ---------------------------------------------------------------------------

/// Copy the value at dotted `path` into `out`, creating nested containers.
function copyPathInto(doc: Val, path: string, out: Obj): void {
  if (!path.includes(".")) {
    const found = getPath(doc, path);
    if (found !== undefined) out.insert(path, found);
    return;
  }
  // Build {"a":{"b":{"c": value}}} then deep-merge into `out`.
  let nested = getPath(doc, path);
  if (nested === undefined) return;
  const segs = path.split(".");
  for (let i = segs.length - 1; i >= 0; i--) {
    const wrapper = Obj.new();
    wrapper.insert(segs[i], nested);
    nested = wrapper;
  }
  if (isObj(nested)) mergeInto(out, nested);
}

/// Recursively merge `src` into `dst` (objects only; other values overwrite).
function mergeInto(dst: Obj, src: Obj): void {
  for (const [k, v] of src.pairs) {
    const existing = dst.get(k);
    if (existing !== undefined && isObj(existing) && isObj(v)) mergeInto(existing, v);
    else dst.insert(k, v);
  }
}

/// Apply a projection (`{"a":1,"b":0}`, `["a","b"]`, `"a,b"`).
export function project(doc: Val, projection: Val): EngineResult<Val> {
  if (projection === null) return ok(doc);
  if (Array.isArray(projection)) {
    // Arrays are ordered, so apply each entry in sequence.
    let out: Val = Obj.new();
    for (const item of projection) {
      let spec: Val;
      if (typeof item === "string") {
        const m = Obj.new();
        m.insert(item, 1);
        spec = m;
      } else if (isObj(item)) {
        spec = item;
      } else {
        continue;
      }
      const part = project(doc, spec);
      if (!part.ok) return err(part.err);
      if (isObj(out) && isObj(part.val)) {
        for (const [k, v] of part.val.pairs) out.insert(k, v);
      }
    }
    // Re-insert in requested order (merge above is insertion-order, but the
    // Rust map re-sorts; keep the caller's order explicitly).
    const ordered: Array<[string, Val]> = [];
    if (isObj(out)) {
      for (const item of projection) {
        if (typeof item === "string") {
          const v = out.get(item);
          if (v !== undefined) ordered.push([item, v]);
        } else if (isObj(item)) {
          for (const k of item.keys()) {
            const v = out.get(k);
            if (v !== undefined) ordered.push([k, v]);
          }
        }
      }
      for (const [k, v] of out.pairs) {
        if (!ordered.some(([name]) => name === k)) ordered.push([k, v]);
      }
    }
    const finalMap = Obj.new();
    for (const [k, v] of ordered) finalMap.insert(k, v);
    return ok(finalMap);
  }
  if (typeof projection === "string") {
    const m = Obj.new();
    for (const part of projection.split(",")) {
      const name = part.trim();
      if (name !== "") m.insert(name, 1);
    }
    return project(doc, m);
  }
  if (!isObj(projection)) return err("projection must be an object, array or comma list");
  const spec = projection;
  if (spec.len() === 0) return ok(doc);

  // Computed / rename entries: {"alias": "$field"} or {"alias": <expr>}
  const hasComputed = spec.pairs.some(([, v]) => !(typeof v === "number" || typeof v === "boolean"));
  let includeId = true;
  const idSpec = spec.get("_id");
  if (idSpec !== undefined && !truthy(idSpec)) includeId = false;
  const hasInclusion = spec.pairs.some(
    ([k, v]) =>
      k !== "_id" && ((typeof v === "number" && v !== 0) || v === true)
  );

  if (!hasInclusion && !hasComputed) {
    // Pure exclusion.
    const out = doc;
    for (const [k, v] of spec.pairs) {
      if (!truthy(v)) unsetPath(out, k);
    }
    return ok(out);
  }

  const out = Obj.new();
  if (includeId) {
    const id = getPath(doc, "_id");
    if (id !== undefined) out.insert("_id", id);
  }
  for (const [k, v] of spec.pairs) {
    if (k === "_id") continue;
    if (typeof v === "number" && v !== 0) {
      copyPathInto(doc, k, out);
    } else if (v === true) {
      copyPathInto(doc, k, out);
    } else if (typeof v === "number" || typeof v === "boolean") {
      // excluded
    } else {
      const computed = evalValue(doc, v);
      if (!computed.ok) return err(computed.err);
      out.insert(k, computed.val);
    }
  }
  return ok(out);
}

/// Reorder an object's keys: `preferred` names first, then the rest in their
/// existing order.
export function reorderKeys(doc: Val, preferred: string[]): void {
  if (!isObj(doc)) return;
  const ordered: Array<[string, Val]> = [];
  for (const name of preferred) {
    const v = doc.get(name);
    if (v !== undefined) ordered.push([name, v]);
  }
  for (const [k, v] of doc.pairs) {
    if (!ordered.some(([name]) => name === k)) ordered.push([k, v]);
  }
  doc.pairs.length = 0;
  for (const [k, v] of ordered) doc.insert(k, v);
}

// ---------------------------------------------------------------------------
// Updates
// ---------------------------------------------------------------------------

/// Apply an update document (`{$set: {...}, $inc: {...}}` or a whole-object
/// replacement) to `doc` in place. Returns true when something changed.
export function applyUpdate(doc: Val, update: Val): EngineResult<boolean> {
  if (!isObj(update)) return err("update must be a JSON object");
  const spec = update;
  const allOps = spec.len() > 0 && spec.pairs.every(([k]) => k.startsWith("$"));
  if (!allOps) {
    const prev = deepClone(doc);
    const replacement = new Obj(spec.pairs.map(([k, v]): [string, Val] => [k, v]));
    const prevId = getPath(doc, "_id");
    if (prevId !== undefined && !replacement.contains("_id")) replacement.insert("_id", prevId);
    // replace doc contents in place
    if (isObj(doc)) {
      doc.pairs.length = 0;
      for (const [k, v] of replacement.pairs) doc.insert(k, v);
    }
    return ok(!valuesEqual(prev, doc));
  }
  const before = deepClone(doc);
  for (const [op, arg] of spec.pairs) {
    if (!isObj(arg)) return err(`${op} requires an object`);
    const fields = arg;
    switch (op) {
      case "$set":
        for (const [k, v] of fields.pairs) setPath(doc, k, v);
        break;
      case "$unset":
        for (const [k] of fields.pairs) unsetPath(doc, k);
        break;
      case "$inc":
      case "$mul": {
        for (const [k, v] of fields.pairs) {
          if (typeof v !== "number") return err(`${op} value for '${k}' must be numeric`);
          const cur = getPath(doc, k);
          const current = (cur !== undefined ? numericValue(cur) : undefined) ?? 0;
          const next = op === "$inc" ? current + v : current * v;
          setPath(doc, k, next);
        }
        break;
      }
      case "$min":
      case "$max": {
        for (const [k, v] of fields.pairs) {
          const current = getPath(doc, k);
          let replace = false;
          if (current === undefined || current === null) replace = true;
          else {
            const ord = compareValues(current, v);
            replace = op === "$min" ? ord > 0 : ord < 0;
          }
          if (replace) setPath(doc, k, v);
        }
        break;
      }
      case "$rename": {
        for (const [from, to] of fields.pairs) {
          if (typeof to !== "string") return err("$rename target must be a string");
          const v = unsetPath(doc, from);
          if (v !== undefined) setPath(doc, to, v);
        }
        break;
      }
      case "$push": {
        for (const [k, v] of fields.pairs) {
          const cur = getPath(doc, k);
          let arr: Val[];
          if (cur === undefined || cur === null) arr = [];
          else if (Array.isArray(cur)) arr = cur.slice();
          else return err(`field '${k}' is not an array`);
          if (isObj(v) && v.contains("$each")) {
            const rawEach = v.get("$each");
            const eachIsArray = Array.isArray(rawEach);
            if (!eachIsArray) return err("$each requires an array");
            const each: Val[] = eachIsArray ? (rawEach as Val[]) : [];
            const posVal = v.get("$position");
            let position: number | null = null;
            if (typeof posVal === "number") {
              const whole: number = posVal;
              position = Math.trunc(whole);
            }
            if (position !== null && position >= 0) {
              const at = Math.min(position, arr.length);
              const tail = arr.splice(at);
              for (const item of each) arr.push(item);
              for (const item of tail) arr.push(item);
            } else {
              for (const item of each) arr.push(item);
            }
            const sliceVal = v.get("$slice");
            if (typeof sliceVal === "number") {
              const wholeSlice: number = sliceVal;
              const slice = Math.trunc(wholeSlice);
              if (slice >= 0) arr.length = Math.min(arr.length, slice);
              else {
                const keep = -slice;
                if (arr.length > keep) arr.splice(0, arr.length - keep);
              }
            }
            setPath(doc, k, arr);
            continue;
          }
          arr.push(v);
          setPath(doc, k, arr);
        }
        break;
      }
      case "$pull": {
        for (const [k, cond] of fields.pairs) {
          const cur = getPath(doc, k);
          if (cur !== undefined && Array.isArray(cur)) {
            const kept: Val[] = [];
            for (const item of cur) {
              let remove: EngineResult<boolean>;
              if (isObj(cond) && cond.pairs.some(([kk]) => isFieldOperator(kk))) {
                remove = matchCondition(item, cond, doc);
              } else {
                remove = ok(valuesEqual(item, cond));
              }
              if (!remove.ok) return err(remove.err);
              if (!remove.val) kept.push(item);
            }
            setPath(doc, k, kept);
          }
        }
        break;
      }
      case "$addToSet": {
        for (const [k, v] of fields.pairs) {
          const cur = getPath(doc, k);
          let arr: Val[];
          if (cur === undefined || cur === null) arr = [];
          else if (Array.isArray(cur)) arr = cur.slice();
          else return err(`field '${k}' is not an array`);
          let candidates: Val[];
          if (isObj(v) && v.contains("$each")) {
            const each = v.get("$each");
            candidates = Array.isArray(each) ? each.slice() : [];
          } else {
            candidates = [v];
          }
          for (const candidate of candidates) {
            if (!arr.some((i) => valuesEqual(i, candidate))) arr.push(candidate);
          }
          setPath(doc, k, arr);
        }
        break;
      }
      default:
        return err(`unknown update operator ${op}`);
    }
  }
  return ok(!valuesEqual(before, doc));
}

/// Build the document inserted by `--upsert` from the query + update spec.
export function buildUpsertDoc(query: Val, update: Val): EngineResult<Val> {
  const doc = queryToDoc(query);
  if (isObj(update) && update.pairs.every(([k]) => !k.startsWith("$"))) {
    const merged = new Obj(update.pairs.map(([k, v]): [string, Val] => [k, v]));
    if (isObj(doc)) {
      for (const [k, v] of doc.pairs) {
        if (!merged.contains(k)) merged.insert(k, v);
      }
    }
    return ok(merged);
  }
  const r = applyUpdate(doc, update);
  if (!r.ok) return err(r.err);
  return ok(doc);
}

// ---------------------------------------------------------------------------
// Sorting
// ---------------------------------------------------------------------------

/// Parse a sort spec: `{"age": -1}` or `[["age", -1], ["name", 1]]`.
export function parseSort(spec: Val): EngineResult<Array<[string, boolean]>> {
  const keys: Array<[string, boolean]> = [];
  if (spec === null) return ok(keys);
  if (isObj(spec)) {
    for (const [k, v] of spec.pairs) {
      const d = isDesc(v);
      if (!d.ok) return err(d.err);
      keys.push([k, d.val]);
    }
    return ok(keys);
  }
  if (Array.isArray(spec)) {
    for (const item of spec) {
      if (Array.isArray(item) && item.length === 2 && typeof item[0] === "string") {
        const d = isDesc(item[1]);
        if (!d.ok) return err(d.err);
        keys.push([item[0], d.val]);
        continue;
      }
      return err("sort array entries must be [field, 1|-1]");
    }
    return ok(keys);
  }
  if (typeof spec === "string") {
    for (const raw of spec.split(",")) {
      const part = raw.trim();
      if (part === "") continue;
      let name: string;
      let desc: boolean;
      if (part.startsWith("-")) {
        name = part.slice(1).trim();
        desc = true;
      } else {
        name = (part.startsWith("+") ? part.slice(1) : part).trim();
        desc = false;
      }
      keys.push([name, desc]);
    }
    return ok(keys);
  }
  return err("sort must be an object or array");
}

function isDesc(v: Val): EngineResult<boolean> {
  if (typeof v === "number") return ok(v < 0);
  if (typeof v === "string") {
    const s = v.toLowerCase();
    if (s === "desc" || s === "descending" || s === "-1") return ok(true);
    if (s === "asc" || s === "ascending" || s === "1") return ok(false);
    return err(`invalid sort direction '${s}'`);
  }
  if (typeof v === "boolean") return ok(!v);
  return err("sort direction must be 1/-1/asc/desc");
}

// ---------------------------------------------------------------------------
// Aggregation
// ---------------------------------------------------------------------------

/// Execute an aggregation pipeline (no external collections: `$lookup` errors).
export function aggregate(docs: Val[], pipeline: Val): EngineResult<Val[]> {
  return aggregateWith(docs, pipeline, null);
}

/// Execute a pipeline; `join` resolves `$lookup`'s `from` collection.
export function aggregateWith(
  docs: Val[],
  pipeline: Val,
  join: ((collection: string) => Val[]) | null
): EngineResult<Val[]> {
  if (!Array.isArray(pipeline)) return err("pipeline must be a JSON array");
  let current = docs;
  for (const stage of pipeline) {
    if (!isObj(stage)) return err("each pipeline stage must be an object");
    if (stage.len() === 0) return err("empty pipeline stage");
    const [op, arg] = stage.pairs[0];
    let next: Val[];
    switch (op) {
      case "$match": {
        next = [];
        for (const doc of current) {
          const r = matches(doc, arg);
          if (!r.ok) return err(r.err);
          if (r.val) next.push(doc);
        }
        break;
      }
      case "$project": {
        next = [];
        for (const doc of current) {
          const r = project(doc, arg);
          if (!r.ok) return err(r.err);
          next.push(r.val);
        }
        break;
      }
      case "$addFields":
      case "$set": {
        if (!isObj(arg)) return err(`${op} requires an object`);
        next = [];
        for (const doc of current) {
          const cloneR = cloneDoc(doc);
          if (!cloneR.ok) return err(cloneR.err);
          const target = cloneR.val;
          for (const [k, expr] of arg.pairs) {
            const v = evalValue(doc, expr);
            if (!v.ok) return err(v.err);
            setPath(target, k, v.val);
          }
          next.push(target);
        }
        break;
      }
      case "$unset": {
        let names: string[];
        if (Array.isArray(arg)) names = arg.filter((v): v is string => typeof v === "string");
        else if (typeof arg === "string") names = [arg];
        else return err("$unset requires a field name or array");
        next = [];
        for (const doc of current) {
          const cloneR = cloneDoc(doc);
          if (!cloneR.ok) return err(cloneR.err);
          const target = cloneR.val;
          for (const name of names) unsetPath(target, name);
          next.push(target);
        }
        break;
      }
      case "$group": {
        const g = groupStage(current, arg);
        if (!g.ok) return err(g.err);
        next = g.val;
        break;
      }
      case "$sort": {
        const keys = parseSort(arg);
        if (!keys.ok) return err(keys.err);
        sortDocs(current, keys.val);
        next = current;
        break;
      }
      case "$skip": {
        if (typeof arg !== "number") return err("$skip requires an integer");
        const n = Math.max(0, Math.trunc(arg));
        next = current.slice(n);
        break;
      }
      case "$limit": {
        if (typeof arg !== "number") return err("$limit requires an integer");
        const n = Math.max(0, Math.trunc(arg));
        next = current.slice(0, n);
        break;
      }
      case "$unwind": {
        const u = unwindStage(current, arg);
        if (!u.ok) return err(u.err);
        next = u.val;
        break;
      }
      case "$lookup": {
        if (!isObj(arg)) return err("$lookup requires an object");
        if (arg.contains("pipeline") || arg.contains("let")) {
          return err(
            "$lookup supports {from, localField, foreignField, as}; the `let`/`pipeline` form is not implemented"
          );
        }
        const fromV = arg.get("from");
        const localV = arg.get("localField");
        const foreignV = arg.get("foreignField");
        const asV = arg.get("as");
        if (typeof fromV !== "string") return err("$lookup requires a `from` collection name");
        if (typeof localV !== "string") return err("$lookup requires a `localField`");
        if (typeof foreignV !== "string") return err("$lookup requires a `foreignField`");
        if (typeof asV !== "string") return err("$lookup requires an `as` field name");
        if (join === null) return err("$lookup needs a collection to read from (use --db <dir>)");
        // A join failure throws; it propagates to the CLI's top-level catch
        // with the store layer's exact message.
        const foreignDocs = join(fromV);
        // Index by the foreign key: O(n+m).
        const index = new Map<string, Val[]>();
        for (const fdoc of foreignDocs) {
          const key = getPath(fdoc, foreignV);
          if (key === undefined) continue;
          const k = jsonSerialize(key);
          const bucket = index.get(k);
          if (bucket) bucket.push(fdoc);
          else index.set(k, [fdoc]);
        }
        next = [];
        for (const doc of current) {
          const key = getPath(doc, localV);
          const hits = key === undefined ? [] : (index.get(jsonSerialize(key)) ?? []);
          const cloneR = cloneDoc(doc);
          if (!cloneR.ok) return err(cloneR.err);
          setPath(cloneR.val, asV, hits.slice());
          next.push(cloneR.val);
        }
        break;
      }
      case "$count": {
        if (typeof arg !== "string") return err("$count requires a field name string");
        if (arg === "") return err("$count field name must not be empty");
        if (current.length === 0) next = [];
        else {
          const m = Obj.new();
          m.insert(arg, current.length);
          next = [m];
        }
        break;
      }
      default:
        return err(`unsupported pipeline stage ${op}`);
    }
    current = next;
  }
  return ok(current);
}

function cloneDoc(doc: Val): EngineResult<Val> {
  return ok(deepClone(doc));
}

export function deepClone(v: Val): Val {
  if (Array.isArray(v)) return v.map(deepClone);
  if (isObj(v)) {
    const o = Obj.new();
    for (const [k, val] of v.pairs) o.insert(k, deepClone(val));
    return o;
  }
  return v;
}

function groupStage(docs: Val[], spec: Val): EngineResult<Val[]> {
  if (!isObj(spec)) return err("$group requires an object");
  const idExpr = spec.get("_id");
  if (idExpr === undefined) return err("$group requires an _id");

  // Accumulators are validated once, then folded document by document.
  const states: AccState[] = [];
  for (const [name, acc] of spec.pairs) {
    if (name === "_id") continue;
    if (!isObj(acc)) return err(`accumulator '${name}' must be an object`);
    if (acc.len() === 0) return err(`accumulator '${name}' is empty`);
    const [op, arg] = acc.pairs[0];
    const s = newAccState(name, op, arg);
    if (typeof s === "string") return err(s);
    states.push(s);
  }

  // Preserve first-seen group order.
  const groups: Array<{ key: Val; values: Val[] }> = [];
  const index = new Map<string, number>();
  for (const doc of docs) {
    const keyR = evalValue(doc, idExpr);
    if (!keyR.ok) return err(keyR.err);
    const key = keyR.val;
    const rendered = jsonSerialize(key);
    let slot = index.get(rendered);
    if (slot === undefined) {
      slot = groups.length;
      index.set(rendered, slot);
      groups.push({ key, values: states.map((s) => s.initial()) });
    }
    const row = groups[slot].values;
    for (let i = 0; i < states.length; i++) {
      const f = states[i].fold(row[i], doc);
      if (typeof f === "string") return err(f);
      row[i] = f;
    }
  }

  const out: Val[] = [];
  for (const { key, values } of groups) {
    const row = Obj.new();
    row.insert("_id", key);
    for (let i = 0; i < states.length; i++) row.insert(states[i].name, states[i].finish(values[i]));
    out.push(row);
  }
  return ok(out);
}

class AccState {
  name: string;
  op: string;
  arg: Val;
  constructor(name: string, op: string, arg: Val) {
    this.name = name;
    this.op = op;
    this.arg = arg;
  }
  initial(): Val {
    switch (this.op) {
      case "$sum":
        return 0;
      case "$avg": {
        const m = Obj.new();
        m.insert("sum", 0);
        m.insert("count", 0);
        return m;
      }
      case "$count":
        return 0;
      case "$push":
      case "$addToSet":
        return [];
      default:
        return null;
    }
  }
  fold(state: Val, doc: Val): Val | string {
    switch (this.op) {
      case "$sum": {
        const v = evalValue(doc, this.arg);
        if (!v.ok) return v.err;
        const n = typeof v.val === "number" ? v.val : 0;
        const cur = typeof state === "number" ? state : 0;
        return cur + n;
      }
      case "$avg": {
        const v = evalValue(doc, this.arg);
        if (!v.ok) return v.err;
        if (typeof v.val === "number") {
          let sum = 0;
          let count = 0;
          if (isObj(state)) {
            const s = state.get("sum");
            const c = state.get("count");
            sum = typeof s === "number" ? s : 0;
            count = typeof c === "number" ? c : 0;
          }
          const m = Obj.new();
          m.insert("sum", sum + v.val);
          m.insert("count", count + 1);
          return m;
        }
        return state;
      }
      case "$min":
      case "$max": {
        const v = evalValue(doc, this.arg);
        if (!v.ok) return v.err;
        if (v.val === null) return state;
        let replace = false;
        if (state === null) replace = true;
        else {
          const ord = compareValues(v.val, state);
          replace = this.op === "$min" ? ord < 0 : ord > 0;
        }
        return replace ? v.val : state;
      }
      case "$count": {
        const cur = typeof state === "number" ? state : 0;
        return cur + 1;
      }
      case "$first": {
        if (state === null) {
          const v = evalValue(doc, this.arg);
          if (!v.ok) return v.err;
          return v.val;
        }
        return state;
      }
      case "$last": {
        const v = evalValue(doc, this.arg);
        if (!v.ok) return v.err;
        return v.val;
      }
      case "$push": {
        const v = evalValue(doc, this.arg);
        if (!v.ok) return v.err;
        if (Array.isArray(state)) {
          state.push(v.val);
          return state;
        }
        return state;
      }
      case "$addToSet": {
        const v = evalValue(doc, this.arg);
        if (!v.ok) return v.err;
        if (Array.isArray(state)) {
          if (!state.some((x) => valuesEqual(x, v.val))) state.push(v.val);
          return state;
        }
        return state;
      }
      default:
        return state;
    }
  }
  finish(state: Val): Val {
    if (this.op === "$avg") {
      let sum = 0;
      let count = 0;
      if (isObj(state)) {
        const s = state.get("sum");
        const c = state.get("count");
        sum = typeof s === "number" ? s : 0;
        count = typeof c === "number" ? c : 0;
      }
      if (count === 0) return null;
      return sum / count;
    }
    return state;
  }
}

function newAccState(name: string, op: string, arg: Val): AccState | string {
  const valid = ["$sum", "$avg", "$min", "$max", "$count", "$first", "$last", "$push", "$addToSet"];
  if (!valid.includes(op)) return `unsupported accumulator ${op}`;
  return new AccState(name, op, arg);
}

function unwindStage(docs: Val[], arg: Val): EngineResult<Val[]> {
  let path: string;
  let preserve = false;
  let indexField: string | null = null;
  if (typeof arg === "string") {
    path = arg.startsWith("$") ? arg.slice(1) : arg;
  } else if (isObj(arg)) {
    const pathVal = arg.get("path");
    if (typeof pathVal !== "string") return err('$unwind requires {path: "$field"}');
    const presVal = arg.get("preserveNullAndEmptyArrays");
    preserve = presVal !== undefined ? truthy(presVal) : false;
    const idxVal = arg.get("includeArrayIndex");
    indexField = typeof idxVal === "string" ? idxVal : null;
    path = pathVal.startsWith("$") ? pathVal.slice(1) : pathVal;
  } else {
    return err("$unwind requires a field name");
  }
  const out: Val[] = [];
  for (const doc of docs) {
    const cur = getPath(doc, path);
    if (cur !== undefined && Array.isArray(cur)) {
      if (cur.length > 0) {
        for (let i = 0; i < cur.length; i++) {
          const cloneR = cloneDoc(doc);
          if (!cloneR.ok) return err(cloneR.err);
          setPath(cloneR.val, path, cur[i]);
          if (indexField !== null) setPath(cloneR.val, indexField, i);
          out.push(cloneR.val);
        }
      } else if (preserve) {
        const cloneR = cloneDoc(doc);
        if (!cloneR.ok) return err(cloneR.err);
        setPath(cloneR.val, path, null);
        out.push(cloneR.val);
      }
    } else if (cur === undefined) {
      if (preserve) {
        const cloneR = cloneDoc(doc);
        if (!cloneR.ok) return err(cloneR.err);
        setPath(cloneR.val, path, null);
        out.push(cloneR.val);
      }
    } else {
      // Scalar values pass through as a single row.
      out.push(doc);
    }
  }
  return ok(out);
}

// ---------------------------------------------------------------------------
// Distinct
// ---------------------------------------------------------------------------

/// Values contributed by a single document for `distinct` (arrays flattened).
export function distinctOne(doc: Val, field: string): Val[] {
  const v = getPath(doc, field);
  if (v === undefined) return [];
  if (Array.isArray(v)) return v.slice();
  return [v];
}

export function distinct(docs: Val[], field: string): Val[] {
  const out: Val[] = [];
  for (const doc of docs) {
    for (const v of distinctOne(doc, field)) {
      if (!out.some((x) => valuesEqual(x, v))) out.push(v);
    }
  }
  return out;
}
