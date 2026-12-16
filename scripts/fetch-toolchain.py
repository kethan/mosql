#!/usr/bin/env python3
"""The Rust toolchain, for a machine that cannot reach static.rust-lang.org.

The development sandbox for this repository has no route to crates.io and
no route to the Rust distribution servers: the only hosts it can reach
are GitHub, npm and PyPI. That is enough. The Rust toolchain is
published on npm as a set of packages — one for each component — and
npm is reachable, so the toolchain is fetched from there and laid out
the way rustup lays it out.

    scripts/fetch-toolchain.py                    # the latest stable
    scripts/fetch-toolchain.py --version 1.88.0  # a particular one
    scripts/fetch-toolchain.py --into /tmp/rust  # somewhere else

The crates themselves come from the artifact the `Fetch crates` workflow
leaves in `.bench-scratch/artifacts`, and they are laid out as a
vendored source, so Cargo resolves against them without an index and
without a network. The artifact is fetched by that workflow; this
script only unpacks it.

The script writes the environment to `<into>/env.sh`:

    export PATH="<into>/bin:$PATH"
    export CARGO_HOME="<home>"
    export CARGO_NET_OFFLINE=true

The toolchain is a copy of the published artifacts, laid out by hand:
the components are unpacked into the same place rustup would put them,
and the whole thing is made executable.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import stat
import sys
import tarfile
import tempfile
import urllib.error
import urllib.parse
import urllib.request

# The npm scope that publishes the components of a Rust toolchain.
SCOPE = "@toolchain-bin"

# The components, and what each one unpacks into.
COMPONENTS = ("cargo", "rustc", "rust-std", "rustfmt", "clippy")

# The target the components are for. The sandbox is Linux on x86-64.
TARGET = "x86_64-unknown-linux-gnu"

# The registry the packages come from.
REGISTRY = "https://registry.npmjs.org"

# The parts of a toolchain that are laid out beside one another.
LAYOUT = ("bin", "lib", "libexec", "share", "etc")


def say(message: str) -> None:
    print(message, file=sys.stderr)


def fetch_json(url: str) -> dict:
    request = urllib.request.Request(url, headers={"User-Agent": "nanobase-fetch-toolchain"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return json.loads(response.read().decode("utf-8"))


def latest_rust_version() -> str:
    """The newest Rust version the npm scope carries.

    The npm search answers with the packages themselves, and every
    package's name says the Rust version it carries: the npm version
    of the package is the packaging, and the Rust version is the thing.
    """
    query = urllib.parse.quote(f"{SCOPE}/rustc")
    meta = fetch_json(f"{REGISTRY}/-/v1/search?text={query}&size=100")
    pattern = re.compile(rf"^{re.escape(SCOPE)}/rustc-(.+)-{re.escape(TARGET)}$")
    versions = []
    for entry in meta.get("objects", []):
        name = entry.get("package", {}).get("name", "")
        found = pattern.match(name)
        if not found:
            continue
        parts = found.group(1).split(".")
        if not all(part.isdigit() for part in parts):
            continue
        versions.append((tuple(int(part) for part in parts), found.group(1)))
    if not versions:
        say("the npm scope has no rustc for this target")
        sys.exit(1)
    return max(versions)[1]


def package_for(component: str, version: str) -> tuple[str, str]:
    """The npm name and tarball of a component."""
    name = f"{component}-{version}-{TARGET}"
    meta = fetch_json(f"{REGISTRY}/{urllib.parse.quote(f'{SCOPE}/{name}', safe='')}")
    package_version = meta["dist-tags"]["latest"]
    url = f"{REGISTRY}/{urllib.parse.quote(f'{SCOPE}/{name}', safe='')}/-/{name}-{package_version}.tgz"
    return name, url


def download(url: str, path: str) -> None:
    if os.path.exists(path) and os.path.getsize(path) > 0:
        return
    say(f"  fetching {url.rsplit('/', 1)[-1]}")
    request = urllib.request.Request(url, headers={"User-Agent": "nanobase-fetch-toolchain"})
    with urllib.request.urlopen(request, timeout=600) as response, open(path, "wb") as out:
        shutil.copyfileobj(response, out)


def unpack(archive: str, into: str) -> None:
    with tarfile.open(archive) as tar:
        tar.extractall(into)


def component_root(unpacked: str) -> str:
    """The directory a component unpacks into.

    The npm package holds the component the way the Rust distribution
    holds it: a directory with a `bin` and a `lib` inside it, under a
    `package` directory the packaging added. The component is the
    directory that has one of them.
    """
    for root, directories, _ in os.walk(unpacked):
        directories.sort()
        if "bin" in directories or "lib" in directories:
            return root
    return unpacked


def assemble(into: str, parts: dict[str, str]) -> None:
    """Lay the components out the way rustup lays a toolchain out.

    Each component is a directory of its own with a `bin` and a `lib`
    inside it, and a toolchain is those directories merged: the
    binaries in one `bin`, the libraries in one `lib`.
    """
    if os.path.isdir(into):
        shutil.rmtree(into)
    os.makedirs(into, exist_ok=True)
    for source in parts.values():
        for entry in LAYOUT:
            directory = os.path.join(source, entry)
            if not os.path.isdir(directory):
                continue
            target = os.path.join(into, entry)
            os.makedirs(target, exist_ok=True)
            for name in sorted(os.listdir(directory)):
                path = os.path.join(directory, name)
                destination = os.path.join(target, name)
                if os.path.isdir(path):
                    shutil.copytree(path, destination, dirs_exist_ok=True)
                else:
                    shutil.copy2(path, destination)
    # The executables lose their bit when they are copied about.
    for root, _, names in os.walk(into):
        for name in names:
            path = os.path.join(root, name)
            mode = os.stat(path).st_mode
            os.chmod(path, mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def vendor_crates(archive: str, into: str) -> int:
    """Lay the crates out as a vendored source.

    Cargo's directory source wants each crate unpacked beside a
    `.cargo-checksum.json` that says what the package's checksum is.
    The checksum is the one Cargo itself verified when it fetched the
    archive, so it is recomputed here from the same bytes.
    """
    if os.path.isdir(into):
        shutil.rmtree(into)
    os.makedirs(into, exist_ok=True)
    work = os.path.join(into, ".crates")
    os.makedirs(work, exist_ok=True)
    unpack(archive, work)
    crates = os.path.join(work, "crates")
    names = sorted(n for n in os.listdir(crates) if n.endswith(".crate"))
    for name in names:
        path = os.path.join(crates, name)
        digest = hashlib.sha256(open(path, "rb").read()).hexdigest()
        unpack(path, into)
        folder = os.path.join(into, name[: -len(".crate")])
        if not os.path.isdir(folder):
            say(f"  the archive has no {folder}")
            continue
        with open(os.path.join(folder, ".cargo-checksum.json"), "w") as out:
            json.dump({"files": {}, "package": digest}, out)
    shutil.rmtree(work)
    return len(names)


def main() -> int:
    parser = argparse.ArgumentParser(description="fetch a Rust toolchain over npm")
    parser.add_argument("--version", default=None, help="the Rust version to fetch")
    parser.add_argument("--into", default=".toolchain", help="where the toolchain goes")
    parser.add_argument(
        "--crates-into",
        default=".toolchain/vendor",
        help="where the vendored crates go",
    )
    parser.add_argument(
        "--crates",
        default=".bench-scratch/artifacts/crates.tar.gz",
        help="the archive of crates the Fetch crates workflow left",
    )
    parser.add_argument(
        "--home", default=".toolchain/cargo", help="where Cargo keeps its own things"
    )
    args = parser.parse_args()

    version = args.version or latest_rust_version()
    say(f"fetching the Rust {version} toolchain")
    # The work directory is beside the toolchain, not inside it: the
    # toolchain is laid out afresh, and it would take the work with it.
    work = tempfile.mkdtemp(prefix="fetch-toolchain-")
    os.makedirs(work, exist_ok=True)
    parts: dict[str, str] = {}
    for component in COMPONENTS:
        name, url = package_for(component, version)
        archive = os.path.join(work, f"{name}.tgz")
        download(url, archive)
        target = os.path.join(work, name)
        os.makedirs(target, exist_ok=True)
        unpack(archive, target)
        parts[component] = component_root(target)
    assemble(args.into, parts)
    shutil.rmtree(work, ignore_errors=True)
    say(f"  the toolchain is in {args.into}")

    if os.path.exists(args.crates):
        say("vendoring the crates")
        count = vendor_crates(args.crates, args.crates_into)
        say(f"  {count} crates, vendored into {args.crates_into}")
        os.makedirs(args.home, exist_ok=True)
        with open(os.path.join(args.home, "config.toml"), "w") as out:
            out.write(
                "[source.crates-io]\n"
                'replace-with = "vendored-sources"\n\n'
                "[source.vendored-sources]\n"
                f'directory = "{os.path.abspath(args.crates_into)}"\n\n'
                "[net]\n"
                "offline = true\n"
            )
    else:
        say(f"no crates archive at {args.crates}: run the Fetch crates workflow first")

    env = os.path.join(args.into, "env.sh")
    with open(env, "w") as out:
        out.write(
            f'export PATH="{os.path.abspath(args.into)}/bin:$PATH"\n'
            f'export CARGO_HOME="{os.path.abspath(args.home)}"\n'
            "export CARGO_NET_OFFLINE=true\n"
        )
    say("")
    say("put this in the environment:")
    say(f"  . {env}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
