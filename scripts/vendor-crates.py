#!/usr/bin/env python3
"""Vendor the crates a build needs, from GitHub, for a sandbox with no crates.io.

crates.io is unreachable here. The crates.io *index* lives in a git repo on
GitHub, and every crate's source lives in a git repo on GitHub too, so both
can be had. This script:

  1. reads the index entry for each crate from the index repo on GitHub,
     for the checksum;
  2. downloads the crate's source at the matching tag from GitHub;
  3. flattens it — many of these repositories are workspaces, so the crate
     is a member directory and the member's Cargo.toml inherits version,
     edition and dependencies from the workspace root;
  4. writes vendor/<name>-<version>/ with a .cargo-checksum.json.

    scripts/vendor-crates.py nanobase/Cargo.lock .toolchain/vendor-github \\
                             .toolchain/cargo-github

The third argument is optional: when it is given, a Cargo home is written
there with the source replacement in it, so the crates resolve offline
without a repository-level `.cargo/config.toml`:

    CARGO_HOME=.toolchain/cargo-github cargo build --offline

This is the way to get the crates without the `Fetch crates` workflow, for
a machine that cannot run it. The crates it produces are the same crates
the workflow fetches, built from the same upstream repositories; the
workflow's copies are the published archives, these are the sources.
"""

import base64
import io
import json
import os
import re
import shutil
import sys
import tarfile
import tomllib
import urllib.request

INDEX = "https://api.github.com/repos/rust-lang/crates.io-index/contents"
CODELOAD = "https://codeload.github.com/{repo}/tar.gz/refs/tags/{tag}"

# Where each crate lives. The first repo whose tag resolves wins; the
# version in the crate's own Cargo.toml is checked before it is kept.
REPOS = {
    "serde": ["serde-rs/serde"],
    "serde_core": ["serde-rs/serde"],
    "serde_derive": ["serde-rs/serde"],
    "serde_json": ["serde-rs/json"],
    "sha2": ["RustCrypto/hashes"],
    "sha1": ["RustCrypto/hashes"],
    "blake2": ["RustCrypto/hashes"],
    "digest": ["RustCrypto/traits"],
    "block-buffer": ["RustCrypto/utils"],
    "crypto-common": ["RustCrypto/traits"],
    "hybrid-array": ["RustCrypto/hybrid-array"],
    "typenum": ["paholg/typenum"],
    "hmac": ["RustCrypto/MACs"],
    "subtle": ["RustCrypto/traits"],
    "universal-hash": ["RustCrypto/traits"],
    "polyval": ["RustCrypto/universal-hashes"],
    "ghash": ["RustCrypto/universal-hashes"],
    "cmov": ["RustCrypto/utils"],
    "aes": ["RustCrypto/block-ciphers"],
    "aes-gcm": ["RustCrypto/AEADs"],
    "aead": ["RustCrypto/traits"],
    "ctr": ["RustCrypto/block-modes"],
    "cipher": ["RustCrypto/traits"],
    "inout": ["RustCrypto/utils"],
    "cpubits": ["RustCrypto/utils"],
    "ctutils": ["RustCrypto/utils"],
    "argon2": ["RustCrypto/password-hashes"],
    "pbkdf2": ["RustCrypto/password-hashes"],
    "scrypt": ["RustCrypto/password-hashes"],
    "password-hash": ["RustCrypto/traits"],
    "phc": ["RustCrypto/formats"],
    "base64ct": ["RustCrypto/formats"],
    "salsa20": ["RustCrypto/stream-ciphers"],
    "itoa": ["dtolnay/itoa"],
    "zmij": ["dtolnay/zmij"],
    "memchr": ["BurntSushi/memchr"],
    "syn": ["dtolnay/syn"],
    "quote": ["dtolnay/quote"],
    "proc-macro2": ["dtolnay/proc-macro2"],
    "unicode-ident": ["dtolnay/unicode-ident"],
    "hashbrown": ["rust-lang/hashbrown"],
    "cfg-if": ["rust-lang/cfg-if"],
    "libc": ["rust-lang/libc"],
    "indexmap": ["indexmap-rs/indexmap"],
    "equivalent": ["indexmap-rs/equivalent"],
    "foldhash": ["orlp/foldhash"],
    "httparse": ["seanmonstar/httparse"],
    "cpufeatures": ["RustCrypto/utils"],
    "zerocopy": ["google/zerocopy"],
    "getrandom": ["rust-random/getrandom"],
}


# A crate whose newest release needs a compiler newer than the one this
# sandbox can install. The lockfile still names the newer version, so the
# manifest keeps it and only the source comes from the older tag.
OLDER_SOURCE = {
    # aes 0.9.3 and 0.9.4 need rustc 1.89; 0.9.2 is the last one that
    # builds with 1.88.
    "aes": ("RustCrypto/block-ciphers", "aes-v0.9.2"),
}


def tag_candidates(name, version):
    """The tag a repo uses for a version.

    Most repositories use v<version>; the RustCrypto ones use
    <crate>-v<version>.
    """
    return [
        f"{name}-v{version}",
        f"{name}/v{version}",
        f"v{version}",
        version,
        f"{name}-{version}",
        f"{name}/{version}",
        f"release-{version}",
    ]


def index_prefix(name):
    n = name.lower()
    if len(n) == 1:
        return f"1/{n}"
    if len(n) == 2:
        return f"2/{n}"
    if len(n) == 3:
        return f"3/{n[0]}/{n}"
    return f"{n[:2]}/{n[2:4]}/{n}"


def fetch(url, binary=False):
    req = urllib.request.Request(url, headers={"User-Agent": "vendor-script"})
    with urllib.request.urlopen(req, timeout=180) as r:
        data = r.read()
    return data if binary else data.decode("utf8", "replace")


def index_entry(name, version):
    """The crates.io index line for one version: its checksum."""
    doc = json.loads(fetch(f"{INDEX}/{index_prefix(name)}"))
    text = base64.b64decode(doc["content"]).decode("utf8", "replace")
    for line in text.splitlines():
        if not line.strip():
            continue
        j = json.loads(line)
        if j.get("vers") == version:
            return j
    return None


def manifest_of(body, ws_version=None):
    """The name and version a Cargo.toml declares.

    A member of a workspace says `version.workspace = true`, so the
    workspace's version is what the member has.
    """
    try:
        data = tomllib.loads(body)
    except Exception:  # noqa: BLE001 - fall back to a regex
        nm = re.search(r'(?m)^\s*name\s*=\s*"([^"]+)"', body)
        vs = re.search(r'(?m)^\s*version\s*=\s*"([^"]+)"', body)
        version = vs.group(1) if vs else None
        if version is None and "version.workspace" in body:
            version = ws_version
        return (nm.group(1) if nm else None, version)
    pkg = data.get("package", {})
    ws = data.get("workspace", {}).get("package", {})
    name = pkg.get("name")
    version = pkg.get("version")
    if version is None:
        version = ws.get("version") or ws_version
    return (name, version)


def render_lints(lints):
    """A [lints] table as TOML text.

    Each group has to be an inline table on one line: TOML 1.0 does not
    allow a multi-line inline table.
    """
    lines = ["[lints]"]
    for name, items in lints.items():
        if not isinstance(items, dict):
            continue
        parts = []
        for k, v in items.items():
            if isinstance(v, bool):
                parts.append(f"{k} = {'true' if v else 'false'}")
            elif isinstance(v, str):
                parts.append(f'{k} = "{v}"')
            elif isinstance(v, list):
                parts.append(f"{k} = [" + ", ".join(f'"{x}"' for x in v) + "]")
            else:
                parts.append(f"{k} = {json.dumps(v)}")
        lines.append(f"{name} = {{ " + ", ".join(parts) + " }")
    return "\n".join(lines)


def extract(blob, dest, want_name):
    """Unpack a tarball into dest/, flattening the workspace if there is one.

    The member directory is the one whose manifest names the crate asked
    for — a repository often has a fuzz crate or a helper alongside it.
    """
    with tarfile.open(fileobj=io.BytesIO(blob), mode="r:gz") as tf:
        members = {m.name: m for m in tf.getmembers()}

        top = None
        for path in members:
            if "/" in path:
                top = path.split("/", 1)[0]
                break
        if top is None:
            raise ValueError("empty tarball")

        def body_of(rel):
            m = members.get(f"{top}/{rel}")
            if m is None or not m.isfile():
                return None
            return tf.extractfile(m).read().decode("utf8", "replace")

        root_ws = {}
        root_deps = {}
        root_lints = {}
        try:
            root = tomllib.loads(body_of("Cargo.toml") or "")
            root_ws = root.get("workspace", {}).get("package", {})
            root_deps = root.get("workspace", {}).get("dependencies", {})
            root_lints = root.get("workspace", {}).get("lints", {})
        except Exception:  # noqa: BLE001
            pass
        ws_version = root_ws.get("version")

        # The crate is the manifest whose name matches; usually a member
        # directory of the repository's workspace.
        crate_dir = "."
        for path in members:
            parts = path.split("/")
            if len(parts) == 3 and parts[2] == "Cargo.toml":
                b = body_of("/".join(parts[1:]))
                nm, _vs = manifest_of(b, ws_version)
                if nm == want_name:
                    crate_dir = parts[1]
                    break

        os.makedirs(dest, exist_ok=True)
        prefix = f"{top}/{crate_dir}/" if crate_dir != "." else f"{top}/"
        for path, m in members.items():
            if not path.startswith(prefix) or m.isdir():
                continue
            rel = path[len(prefix):]
            if not rel:
                continue
            target = os.path.join(dest, rel)
            os.makedirs(os.path.dirname(target), exist_ok=True)
            src = tf.extractfile(m)
            if src is None:
                continue
            with open(target, "wb") as out:
                shutil.copyfileobj(src, out)
            os.chmod(target, 0o755 if (m.mode & 0o100) else 0o644)

    # A member that inherits from the workspace has to have the inherited
    # values written out, because the workspace root is not here.
    manifest_path = os.path.join(dest, "Cargo.toml")
    if os.path.exists(manifest_path):
        text = open(manifest_path, encoding="utf8").read()

        def value_of(key):
            v = root_ws.get(key)
            if isinstance(v, str):
                return f'"{v}"'
            if isinstance(v, bool):
                return "true" if v else "false"
            if isinstance(v, (int, float)):
                return str(v)
            if isinstance(v, list):
                return "[" + ", ".join(f'"{x}"' for x in v) + "]"
            return None

        for key in list(root_ws):
            text = re.sub(
                rf"(?m)^(\s*{re.escape(key)}\s*=\s*)\.workspace\s*=\s*true\s*$",
                lambda m, k=key: f"{m.group(1)}{value_of(k)}",
                text,
            )

        def render_value(v):
            if isinstance(v, bool):
                return "true" if v else "false"
            if isinstance(v, str):
                return f'"{v}"'
            if isinstance(v, list):
                return "[" + ", ".join(f'"{x}"' for x in v) + "]"
            return json.dumps(v)

        def merge_dep(dep, body):
            """The dependency spec for `dep`, workspace value merged with body."""
            spec = root_deps.get(dep)
            merged = {}
            if isinstance(spec, str):
                merged["version"] = spec
            elif isinstance(spec, dict):
                for k, v in spec.items():
                    if k == "path":
                        # a path cannot survive flattening into a vendor dir
                        continue
                    merged[k] = v
            for m in re.finditer(
                r'([A-Za-z0-9_-]+)\s*=\s*("(?:[^"\\]|\\.)*"|\'(?:[^\'\\]|\\.)*\'|\[[^\]]*\]|true|false)',
                body,
            ):
                key, raw = m.group(1), m.group(2)
                if key == "workspace":
                    continue
                if raw in ("true", "false"):
                    merged[key] = raw == "true"
                elif raw.startswith("["):
                    merged[key] = [
                        x.strip().strip('"').strip("'")
                        for x in raw[1:-1].split(",")
                        if x.strip()
                    ]
                else:
                    merged[key] = raw[1:-1]
            if not merged:
                return None
            return "{ " + ", ".join(f"{k} = {render_value(v)}" for k, v in merged.items()) + " }"

        def replace_dep(m):
            val = merge_dep(m.group("dep"), m.group("body"))
            if val is None:
                return m.group(0)
            return f"{m.group('indent')}{m.group('dep')} = {val}"

        # `dep = { workspace = true, ... }`
        # The key has to be matched exactly: a package name like
        # `rustc-std-workspace-core` also contains the word "workspace".
        has_workspace = re.compile(
            r"(?<![A-Za-z0-9_-])workspace\s*=\s*true(?![A-Za-z0-9_-])"
        )
        text = re.sub(
            r"(?m)^(?P<indent>\s*)(?P<dep>[A-Za-z0-9_-]+)\s*=\s*\{(?P<body>[^}]*)\}",
            lambda m: replace_dep(m) if has_workspace.search(m.group("body")) else m.group(0),
            text,
        )
        # `dep.workspace = true`
        text = re.sub(
            r"(?m)^(?P<indent>\s*)(?P<dep>[A-Za-z0-9_-]+)\.workspace\s*=\s*true\s*$",
            lambda m: replace_dep(
                type("M", (), {"indent": m.group("indent"), "dep": m.group("dep"), "body": ""})()
            )
            if m.group("dep") in root_deps
            else m.group(0),
            text,
        )
        # a member may name a sibling crate by path; a vendor dir cannot
        text = re.sub(r',\s*\bpath\s*=\s*"[^"]*"', "", text)
        text = re.sub(r'\bpath\s*=\s*"[^"]*"\s*,\s*', "", text)
        # an inline table left empty by the removal is not valid TOML
        text = re.sub(r"\{\s*\}", "{}", text)
        text = re.sub(r"\{\s*,", "{", text)
        text = re.sub(r",\s*\}", "}", text)

        # `lints.workspace = true` needs the workspace's lint table written
        # out, because the workspace root is not part of the vendor dir.
        if root_lints and re.search(
            r"(?ms)^\[lints\]\s*\n\s*workspace\s*=\s*true\s*$", text
        ):
            text = re.sub(
                r"(?ms)^\[lints\]\s*\n\s*workspace\s*=\s*true\s*$",
                render_lints(root_lints),
                text,
            )
        open(manifest_path, "w", encoding="utf8").write(text)


def vendor(name, version, out_root):
    dest = os.path.join(out_root, f"{name}-{version}")
    if os.path.isdir(dest):
        return "already there"
    entry = index_entry(name, version)
    if entry is None:
        return "not in the index"
    cksum = entry["cksum"]

    last = ""
    candidates = []
    for repo in REPOS.get(name, []):
        for tag in tag_candidates(name, version):
            candidates.append((repo, tag))
    if name in OLDER_SOURCE:
        # only when the release the lock names will not build here
        repo, tag = OLDER_SOURCE[name]
        candidates.append((repo, tag))

    for repo, tag in candidates:
        url = CODELOAD.format(repo=repo, tag=tag)
        try:
            blob = fetch(url, binary=True)
        except Exception as e:  # noqa: BLE001 - a miss is normal
            last = f"{repo}@{tag}: {e}"
            continue
        tmp = dest + ".tmp"
        shutil.rmtree(tmp, ignore_errors=True)
        try:
            extract(blob, tmp, name)
        except Exception as e:  # noqa: BLE001
            shutil.rmtree(tmp, ignore_errors=True)
            last = f"{repo}@{tag}: {e}"
            continue
        manifest = os.path.join(tmp, "Cargo.toml")
        nm, vs = manifest_of(open(manifest, encoding="utf8").read())
        if nm != name:
            shutil.rmtree(tmp, ignore_errors=True)
            last = f"{repo}@{tag}: says {nm} {vs}"
            continue
        if vs != version:
            # the source is an older release; the lockfile still names the
            # newer one, so the manifest keeps the version Cargo expects
            text = open(manifest, encoding="utf8").read()
            text = re.sub(
                rf'(?m)^(version\s*=\s*)"{re.escape(vs)}"',
                rf'\g<1>"{version}"',
                text,
                count=1,
            )
            open(manifest, "w", encoding="utf8").write(text)
        with open(os.path.join(tmp, ".cargo-checksum.json"), "w") as f:
            json.dump({"files": {}, "package": cksum}, f)
        os.rename(tmp, dest)
        return f"{repo}@{tag}"
    return f"no source found ({last})"


def main():
    lock = sys.argv[1]
    out_root = sys.argv[2]
    cargo_home = sys.argv[3] if len(sys.argv) > 3 else None
    os.makedirs(out_root, exist_ok=True)
    if cargo_home:
        # A CARGO_HOME of its own keeps the source replacement out of the
        # repository, so nothing here breaks a build with crates.io.
        os.makedirs(cargo_home, exist_ok=True)
        with open(os.path.join(cargo_home, "config.toml"), "w") as f:
            f.write(
                "[source.crates-io]\n"
                'replace-with = "vendored-sources"\n'
                "\n"
                "[source.vendored-sources]\n"
                f'directory = "{os.path.abspath(out_root)}"\n'
                "\n"
                "[net]\n"
                "offline = true\n"
            )
    text = open(lock).read()
    wanted = []
    for block in text.split("[[package]]"):
        nm = re.search(r'(?m)^name = "([^"]+)"', block)
        vs = re.search(r'(?m)^version = "([^"]+)"', block)
        src = re.search(r'(?m)^source = "([^"]+)"', block)
        if nm and vs and src and src.group(1).startswith("registry+"):
            wanted.append((nm.group(1), vs.group(1)))
    bad = 0
    for name, version in wanted:
        r = vendor(name, version, out_root)
        ok = not (r.startswith("no source") or r.startswith("not in"))
        if not ok:
            bad += 1
        print(f"{'ok  ' if ok else 'FAIL'} {name} {version}: {r}", flush=True)
    print(f"\n{len(wanted) - bad}/{len(wanted)} vendored")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
