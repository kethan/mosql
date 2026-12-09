// The same document, parsed and written by Node's own JSON.
//
// The repository's benchmark measures the Rust crate against this
// implementation; this file is the JavaScript half of the JSON
// comparison — the same document, the same two operations, the same
// best-of-N method.
const ROUNDS = Number(process.env.ROUNDS ?? 7);
const N = 2000;

function document() {
  return (
    '{"id":"u_8f2a91c4","name":"Ada Lovelace","email":"ada@example.com",' +
    '"active":true,"score":99.5,"count":42,"big":9007199254740993,"neg":-17,' +
    '"nothing":null,"tags":["math","engine","analysis"],' +
    '"address":{"city":"London","postcode":"NW1 6XE","geo":{"lat":51.5237,"lon":-0.1585}},' +
    '"bio":"She wrote the first algorithm intended for a machine.\\nLine two.\\tTabbed.",' +
    '"quotes":["Let us compute the Riemann sum","\\"quoted\\""],' +
    '"meta":{"createdAt":"2026-01-02T03:04:05Z","updatedAt":"2026-01-02T03:04:05Z"}}'
  );
}

function bestOf(rounds, f) {
  let best = Infinity;
  for (let i = 0; i < rounds; i++) {
    const t = process.hrtime.bigint();
    f();
    const ns = Number(process.hrtime.bigint() - t);
    if (ns < best) best = ns;
  }
  return best;
}

const text = document();

const parseNs = bestOf(ROUNDS, () => {
  for (let i = 0; i < N; i++) JSON.parse(text);
}) / N;

const value = JSON.parse(text);

const writeNs = bestOf(ROUNDS, () => {
  for (let i = 0; i < N; i++) JSON.stringify(value);
}) / N;

console.log(
  `parse: ${parseNs.toFixed(0)} ns | write: ${writeNs.toFixed(0)} ns | doc: ${text.length} B`,
);
