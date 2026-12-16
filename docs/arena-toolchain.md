# The Rust toolchain in the Arena sandbox

The sandbox this repository is developed in cannot reach `static.rust-lang.org`,
`crates.io` or `static.crates.io`, and its Debian mirror is unreachable too, so
`sh.rustup.rs` and `apt-get install rustc` both fail. GitHub, npm and PyPI are
reachable, and that is enough for the whole toolchain.

## What is reachable

| Host | Reachable | Used for |
| --- | --- | --- |
| `registry.npmjs.org` | yes | the Rust components, published as npm packages |
| `api.github.com` | yes | the crates.io index, and the crates' own repositories |
| `codeload.github.com` | yes | the crates' sources, as tarballs |
| `pypi.org` | yes | not needed |
| `static.rust-lang.org` | no | — |
| `crates.io`, `static.crates.io` | no | — |
| `deb.debian.org` | no | — |

## Installing the compiler and Cargo

`scripts/fetch-toolchain.py` does it: it takes the published Rust components
off npm and lays them out the way rustup lays a toolchain out.

```sh
# a toolchain for this repository
python3 scripts/fetch-toolchain.py --version 1.99.0 --into .toolchain

# or one for the shell, everywhere
python3 scripts/fetch-toolchain.py --version 1.99.0 \
    --into "$HOME/.local/rust-1.99.0" --home "$HOME/.cargo" --crates /nonexistent

export PATH="$HOME/.local/rust-1.99.0/bin:$HOME/.cargo/bin:$PATH"
```

`--crates /nonexistent` is there to say "do not touch the crates"; the script
otherwise unpacks the crates archive the `Fetch crates` workflow leaves in
`.bench-scratch/artifacts` and writes a Cargo home that points at them.

The npm scope the components come from is `@toolchain-bin`, and it carries
`rustc`, `rust-std`, `cargo`, `rustfmt` and `clippy` for
`x86_64-unknown-linux-gnu`. The version is the Rust version, not the npm
version: `cargo` 1.99.0 is published as npm version `0.100.0`.

Rust 1.99.0 is the version this repository builds against: `aes` 0.9.4, which
`aes-gcm` pulls in, needs rustc 1.89.

## Getting the crates

Cargo itself does not need the network. The crates do, and there are two ways
to have them.

### From the workflow's artifact (the published archives)

The `Fetch crates` workflow runs on a GitHub runner, where crates.io is
reachable, fetches the crates, and hands the archives back over git. The
script above unpacks them into a vendored source, so Cargo resolves against a
directory and never touches the network.

```sh
python3 scripts/fetch-toolchain.py --into .toolchain
. .toolchain/env.sh
cd nanobase && cargo build --offline
```

### From GitHub, without the workflow

Every crate's source is in a git repository on GitHub, and the crates.io index
is a git repository on GitHub too. `scripts/vendor-crates.py` reads the index
for the checksums, fetches each crate at the tag that carries its version,
flattens the workspace members, and writes a vendored source.

```sh
python3 scripts/vendor-crates.py nanobase/Cargo.lock \
    .toolchain/vendor-github .toolchain/cargo-github

PATH="$PWD/.toolchain/bin:$PATH" \
CARGO_HOME="$PWD/.toolchain/cargo-github" \
    cargo build --offline
```

The third argument writes a Cargo home with the source replacement in it, so
nothing has to be committed and a build with crates.io is untouched.

Two of the crates need a note. `aes` 0.9.3 and 0.9.4 need rustc 1.89, and the
sandbox's newest npm-published compiler is 1.99.0, so they build; the script
falls back to the 0.9.2 sources if the release the lock names will not
compile. The RustCrypto repositories are workspaces: `traits` holds `aead`,
`cipher`, `digest` and `password-hash`, `hashes` holds `sha2` and `blake2`,
`MACs` holds `hmac`, `universal-hashes` holds `ghash` and `polyval`, and so
on. The versions in this repository's lockfile are the RustCrypto 0.11/0.13
generation.

## Checking that it works

```sh
rustc --version
cargo --version
cargo new /home/user/cargo-smoke && cd /home/user/cargo-smoke && cargo build --offline
```

The repository's own suites, offline:

```sh
. .toolchain/env.sh
for c in nanobase better-auth-core rust mosql-core uflite; do
    (cd "$c" && cargo test --offline)
done
```
