// Mirrors of the Rust hot paths in src/codec.rs and src/columns.rs.
//
// These exist because the crate only compiles in CI. A transpiled copy of the
// *algorithm* catches logic regressions locally; it cannot catch a type error.
// Each function names the Rust function it mirrors, and every behavioural test
// in src/columns_tests.rs has a counterpart here.

// --- codec::parse_delimited (quote-free fast path) -------------------------
export function parseDelimitedPlain(text, delim) {
  const rows = [];
  const parts = text.endsWith('\n') ? text.slice(0, -1).split('\n') : text.split('\n');
  for (let line of parts) {
    if (line.endsWith('\r')) line = line.slice(0, -1);
    rows.push(line.split(delim));
  }
  return rows;
}

// --- codec::has_lone_cr ---------------------------------------------------
export function hasLoneCr(str) {
  // Rust takes &[u8]; a JS string is compared through char codes so the mirror
  // sees the same CR bytes.
  for (let i = 0; i < str.length; i++) {
    if (str.charCodeAt(i) === 13 && str.charCodeAt(i + 1) !== 10) return true;
  }
  return false;
}

// --- codec::count_delimited ----------------------------------------------
export function countDelimited(data, header) {
  let n = 0, quoted = false, inRecord = false, i = 0;
  while (i < data.length) {
    const b = data[i];
    if (b === '"') {
      if (quoted && i + 1 < data.length && data[i + 1] === '"') { i += 2; continue; }
      quoted = !quoted; inRecord = true;
    } else if ((b === '\n' || b === '\r') && !quoted) {
      if (b === '\r' && i + 1 < data.length && data[i + 1] === '\n') i++;
      if (inRecord) { n++; inRecord = false; }
    } else { inRecord = true; }
    i++;
  }
  if (inRecord) n++;
  return header && n > 0 ? n - 1 : n;
}

// --- columns::Projection::try_line ---------------------------------------
export function tryLine(indices, maxIndex, delim, line) {
  if (line.includes('"') || hasLoneCr(line)) return null;
  const cells = [];
  let field = 0, start = 0, i = 0;
  while (i <= line.length) {
    if (i === line.length || line[i] === delim) {
      if (indices.includes(field)) {
        while (cells.length <= field) cells.push('');
        cells[field] = line.slice(start, i);
      }
      if (i === line.length) break;
      field++; start = i + 1;
      if (field > maxIndex) break;
    }
    i++;
  }
  if (field < maxIndex) return null;
  return cells;
}

// --- codec BOM stripping (first content line) -----------------------------
export function splitLines(text) {
  const out = [];
  let sawContent = false;
  for (let raw of text.split('\n')) {
    let line = raw.replace(/^[\r\n]+|[\r\n]+$/g, '');
    if (!sawContent) line = line.replace(/^\uFEFF/, '');
    if (line === '') continue;
    sawContent = true;
    out.push(line);
  }
  return out;
}
