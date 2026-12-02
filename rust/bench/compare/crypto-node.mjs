// The same cryptographic work, done by Node.
//
// Node's crypto is OpenSSL's, which is the third implementation in the
// comparison: the repository's own, RustCrypto's, and OpenSSL's.
import { createHash, createHmac, pbkdf2Sync } from "node:crypto";

const ROUNDS = 7;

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

function bench(label, rounds, f) {
  const ns = bestOf(rounds, f);
  console.log(`${label.padEnd(32)} ${ns.toFixed(0).padStart(14)} ns`);
}

const mib = Buffer.alloc(1024 * 1024, 0x5a);
const kib = Buffer.alloc(4096, 0x5a);
const key = Buffer.from("a key for the hmac");
const password = Buffer.from("correct horse battery staple");
const salt = Buffer.from("a salt for the pbkdf2");

bench("sha256, 4 KiB", ROUNDS, () => createHash("sha256").update(kib).digest());
bench("sha256, 1 MiB", ROUNDS, () => createHash("sha256").update(mib).digest());
bench("hmac-sha256, 4 KiB", ROUNDS, () =>
  createHmac("sha256", key).update(kib).digest(),
);
bench("pbkdf2-sha256, 1,000 rounds", ROUNDS, () =>
  pbkdf2Sync(password, salt, 1000, 32, "sha256"),
);
bench("pbkdf2-sha256, 600,000 rounds", 3, () =>
  pbkdf2Sync(password, salt, 600000, 32, "sha256"),
);
