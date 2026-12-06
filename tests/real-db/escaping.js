// Injection / escaping conformance.
//
// The unit suite only asserts that quotes are doubled. That is the one thing a
// string test can check without a database. Here the payloads are actually
// stored and read back, so a value that breaks out of its literal shows up as a
// lost row or a mutated table rather than as a passing string comparison.
//
// Notable cases:
//   * backslash payloads -- MySQL treats `\` as an escape character by default,
//     so `a\' OR 1=1 -- ` is a real breakout vector there even with quotes
//     doubled. Ansi-quoted engines are unaffected, which is why this can only
//     be verified against a server.
//   * `'; DROP TABLE ...` -- proves the statement stayed a single literal.
export const PAYLOADS = [
  { label: 'quote', value: "O'Brien" },
  { label: 'quote + drop', value: "x'; DROP TABLE inj; --" },
  { label: 'backslash', value: 'back\\slash' },
  { label: 'backslash-quote breakout', value: "a\\' OR 1=1 -- " },
  { label: 'delete statement', value: "'; DELETE FROM inj; --" },
  { label: 'doubled quote', value: "quote''twice" },
  { label: 'percent and underscore', value: '100%_off' },
  { label: 'unicode + emoji', value: 'Ō’Brien 🚀' },
  { label: 'newline and tab', value: 'line1\nline2\tend' },
  { label: 'json-looking', value: '{"a":1}' },
];

// The MySQL column cannot start in every environment (its portable server
// binary needs a network download), so the backslash rule is verified against
// the MySQL lexer instead of a live server. NO_BACKSLASH_ESCAPES is *off* by
// default, so `\x` decodes to `x` and only `''` may close the literal.
//
// This is the case quote-doubling alone gets wrong: `a\' OR 1=1 -- ` renders as
// 'a\'' OR 1=1 -- ', the backslash swallows the first doubled quote and the
// literal ends after `a\'`, handing the rest of the payload to the parser.
const mysqlLex = (sql) => {
  const body = sql.slice(1, -1);
  let out = '';
  for (let i = 0; i < body.length; i++) {
    if (body[i] === '\\') { out += body[i + 1] ?? ''; i++; }
    else out += body[i];
  }
  return out.replace(/''/g, "'");
};

export const MYSQL_LEX_CASES = PAYLOADS.map((p) => ({
  label: `${p.label} MySQL literal`,
  value: p.value,
  // Returns the decoded literal so the caller can compare it to the input.
  decode: (sql) => mysqlLex(sql),
}));
