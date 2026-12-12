// Zero-bloat pattern matcher used by `$regex` — faithful port of
// mosql-file/src/pattern.rs (deliberately *not* a regular-expression engine).
//
//   ^            start anchor (only meaningful as the first character)
//   $            end anchor   (only meaningful as the last character)
//   .            any single character
//   *            zero or more of the previous character
//   ?            zero or one of the previous character
//   +            one or more of the previous character
//   literal      any other rune matches itself
//   \x           escapes the next rune (\* matches a literal '*')
//   [abc] [a-z] [^x]   simple character classes
//
// With `i` in `$options` the comparison is ASCII case-insensitive.

type Atom =
  | { kind: "any" }
  | { kind: "lit"; ch: string }
  | { kind: "class"; ranges: Array<[string, string]>; negated: boolean };

type Quant = "one" | "zeroOrOne" | "zeroOrMore" | "oneOrMore";

const enum Q {
  One,
  ZeroOrOne,
  ZeroOrMore,
  OneOrMore,
}

/// Match `pattern` against `text` honouring `^`/`$` anchors.
export function isMatch(pattern: string, text: string, ignoreCase: boolean): boolean {
  const pat = Array.from(pattern);
  const { pat: body, startAnchor, endAnchor } = stripAnchors(pat);
  const hay = Array.from(text);

  if (startAnchor && endAnchor) return matchHere(body, 0, hay, 0, ignoreCase, true);
  if (startAnchor) return matchHere(body, 0, hay, 0, ignoreCase, false);
  if (endAnchor) {
    for (let start = 0; start <= hay.length; start++) {
      if (matchHere(body, 0, hay, start, ignoreCase, true)) return true;
    }
    return false;
  }
  for (let start = 0; start <= hay.length; start++) {
    if (matchHere(body, 0, hay, start, ignoreCase, false)) return true;
  }
  return false;
}

function stripAnchors(pat: string[]): { pat: string[]; startAnchor: boolean; endAnchor: boolean } {
  let slice = pat;
  let start = false;
  let end = false;
  if (slice.length > 0 && slice[0] === "^") {
    start = true;
    slice = slice.slice(1);
  }
  if (slice.length > 0 && slice[slice.length - 1] === "$") {
    const rest = slice.slice(0, -1);
    if (rest.length > 0 && rest[rest.length - 1] !== "\\") {
      end = true;
      slice = rest;
    } else if (rest.length === 0) {
      // `$` as the only character: Rust's split_last gives rest=[] which is
      // empty, so the `!rest.is_empty()` guard keeps `$` literal.
    }
  }
  return { pat: slice, startAnchor: start, endAnchor: end };
}

/// `(atom, next index, atom came from syntax that accepts a quantifier)`.
function atomAt(pat: string[], idx: number): { atom: Atom; next: number; meta: boolean } {
  const c = pat[idx];
  // A stray quantifier only reaches here when it follows another quantifier
  // (`a*?`); treat it as a literal to stay predictable.
  if (c === "*" || c === "+" || c === "?") return { atom: { kind: "lit", ch: c }, next: idx + 1, meta: true };
  if (c === ".") return { atom: { kind: "any" }, next: idx + 1, meta: true };
  if (c === "[") {
    let i = idx + 1;
    let negated = false;
    if (i < pat.length && pat[i] === "^") {
      negated = true;
      i += 1;
    }
    const ranges: Array<[string, string]> = [];
    while (i < pat.length && pat[i] !== "]") {
      let lo: string;
      if (pat[i] === "\\" && i + 1 < pat.length) {
        i += 1;
        lo = pat[i];
      } else {
        lo = pat[i];
      }
      i += 1;
      if (i + 1 < pat.length && pat[i] === "-" && pat[i + 1] !== "]") {
        const hi = pat[i + 1];
        ranges.push([lo, hi]);
        i += 2;
      } else {
        ranges.push([lo, lo]);
      }
    }
    if (i < pat.length) i += 1; // consume ']'
    return { atom: { kind: "class", ranges, negated }, next: i, meta: true };
  }
  if (c === "\\" && idx + 1 < pat.length) {
    return { atom: { kind: "lit", ch: pat[idx + 1] }, next: idx + 2, meta: true };
  }
  return { atom: { kind: "lit", ch: c }, next: idx + 1, meta: true };
}

/// A quantifier must always follow a literal, `.`, a class or an escape.
function quantAfter(pat: string[], idx: number, atomWasMeta: boolean): { quant: Q; next: number } {
  if (!atomWasMeta) return { quant: Q.One, next: idx };
  const c = pat[idx];
  if (c === "?") return { quant: Q.ZeroOrOne, next: idx + 1 };
  if (c === "*") {
    let i = idx + 1;
    if (pat[i] === "?") i += 1;
    return { quant: Q.ZeroOrMore, next: i };
  }
  if (c === "+") {
    let i = idx + 1;
    if (pat[i] === "?") i += 1;
    return { quant: Q.OneOrMore, next: i };
  }
  return { quant: Q.One, next: idx };
}

function charEq(a: string, b: string, ignoreCase: boolean): boolean {
  if (a === b) return true;
  if (ignoreCase) return foldChar(a) === foldChar(b);
  return false;
}

/// ASCII case folding; non-ASCII uses Unicode simple case mapping when it
/// lands in the same "kind" of case.
function foldChar(c: string): string {
  if (c.charCodeAt(0) < 128) return c.toLowerCase();
  const lower = c.toLowerCase();
  return Array.from(lower).length === 1 ? lower : c;
}

function atomMatches(atom: Atom, c: string, ignoreCase: boolean): boolean {
  switch (atom.kind) {
    case "any":
      return true;
    case "lit":
      return charEq(atom.ch, c, ignoreCase);
    case "class": {
      const cc = ignoreCase ? foldChar(c) : c;
      let hit = false;
      for (const range of atom.ranges) {
        const lo = ignoreCase ? foldChar(range[0]) : range[0];
        const hi = ignoreCase ? foldChar(range[1]) : range[1];
        const ccN = cc.codePointAt(0);
        const loN = lo.codePointAt(0);
        const hiN = hi.codePointAt(0);
        if (ccN !== undefined && loN !== undefined && hiN !== undefined && ccN >= loN && ccN <= hiN) {
          hit = true;
          break;
        }
      }
      return hit !== atom.negated;
    }
  }
}

function matchHere(
  pat: string[],
  p: number,
  hay: string[],
  h: number,
  ic: boolean,
  mustEnd: boolean
): boolean {
  if (p >= pat.length) return !mustEnd || h === hay.length;
  const a = atomAt(pat, p);
  const q = quantAfter(pat, a.next, a.meta);
  const next = q.next;

  switch (q.quant) {
    case Q.One:
      return (
        h < hay.length && atomMatches(a.atom, hay[h], ic) && matchHere(pat, next, hay, h + 1, ic, mustEnd)
      );
    case Q.ZeroOrOne:
      if (h < hay.length && atomMatches(a.atom, hay[h], ic) && matchHere(pat, next, hay, h + 1, ic, mustEnd)) {
        return true;
      }
      return matchHere(pat, next, hay, h, ic, mustEnd);
    case Q.ZeroOrMore:
    case Q.OneOrMore: {
      // Greedy: consume all, then backtrack.
      const min = q.quant === Q.OneOrMore ? 1 : 0;
      let count = 0;
      while (h + count < hay.length && atomMatches(a.atom, hay[h + count], ic)) count += 1;
      if (count < min) return false;
      for (;;) {
        if (matchHere(pat, next, hay, h + count, ic, mustEnd)) return true;
        if (count === min) return false;
        count -= 1;
      }
    }
  }
}
