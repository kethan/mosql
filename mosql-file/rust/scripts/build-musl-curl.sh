#!/usr/bin/env bash
# Builds the static musl OpenSSL + libcurl prefix that `--features remote`
# links on x86_64-unknown-linux-musl (build.rs reads $MOSQL_CURL_MUSL).
#
# Why: the runner's libcurl/libssl dev packages are glibc-built; a musl
# binary cannot link them. Everything here is cross-compiled with `zig cc`
# (zig is already a repo build dependency), so no musl cross toolchain is
# needed. Sources come from GitHub tag tarballs (pinned — bumping a pin
# changes the stamp and rebuilds).
#
# Idempotent: exits immediately when the stamp matches the pins.
# PIC is mandatory: rustc links the musl target with -static-pie, so every
# object in the prefix must be -fPIC (absolute R_X86_64_32S relocs break PIE).
# CI caches $MOSQL_CURL_MUSL keyed on this script's hash.
#
# Requirements: zig (>=0.13), cmake, ninja, make, perl.
#   local: scripts/bootstrap-dev-env.sh puts zig on PATH (cmake/ninja via pip)
#   CI:    ubuntu images ship cmake+ninja; zig comes from the zig setup step
#
# Usage: MOSQL_CURL_MUSL=$HOME/musl-curl mosql-file/scripts/build-musl-curl.sh
set -euo pipefail
# On CI the job log may be unreadable from restricted clients — surface the
# exact failing command as an annotation. Locally it goes to stderr.
trap 'msg="build-musl-curl failed (line $LINENO): $BASH_COMMAND";
      if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
        echo "::error title=build-musl-curl::$msg"
      else
        echo "$msg" >&2
      fi' ERR

CURL_TAG=curl-8_11_1
OPENSSL_TAG=openssl-3.4.0
# Debian, Ubuntu and Alpine all provide this path; curl's compiled-in default
# CAINFO plus CURL_CA_FALLBACK covers hosts that moved it.
CA_BUNDLE=/etc/ssl/certs/ca-certificates.crt
ROOT="${MOSQL_CURL_MUSL:-$HOME/musl-curl}"
ZIG="${ZIG:-zig}"
STAMP="$ROOT/.recipe-stamp"
RECIPE="curl=$CURL_TAG openssl=$OPENSSL_TAG ca=$CA_BUNDLE pic deps-off"

if [ "$(cat "$STAMP" 2>/dev/null || true)" = "$RECIPE" ]; then
  echo "musl libcurl up to date: $ROOT"
  exit 0
fi

for req in cmake ninja make perl curl tar; do
  command -v "$req" >/dev/null || {
    echo "missing $req (CI: apt-get install -y cmake ninja-build; local: pip install cmake ninja)" >&2
    exit 1
  }
done
command -v "$ZIG" >/dev/null || {
  echo "zig not found on PATH (local: scripts/bootstrap-dev-env.sh; set ZIG=...) " >&2
  exit 1
}

# zig cc is memory-hungry (~1 GB peaks on openssl); on small runners the
# parallel build can OOM-kill a compiler mid-write. Cap the job count and
# fall back to serial (make/ninja resume where they stopped).
JOBS="${MUSL_CURL_JOBS:-}"
if [ -z "$JOBS" ]; then
  n="$(nproc)"
  JOBS="$([ "$n" -gt 4 ] && echo 4 || echo "$n")"
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

echo "fetching pinned sources..."
curl -sSL "https://codeload.github.com/openssl/openssl/tar.gz/refs/tags/$OPENSSL_TAG" -o "$WORK/openssl.tgz"
curl -sSL "https://codeload.github.com/curl/curl/tar.gz/refs/tags/$CURL_TAG" -o "$WORK/curl.tgz"
tar xzf "$WORK/openssl.tgz" -C "$WORK"
tar xzf "$WORK/curl.tgz" -C "$WORK"

# zig cc needs the musl triple spelled out; cmake wants a single executable,
# so wrap it.
cat > "$WORK/zig-cc-musl" <<EOF
#!/usr/bin/env bash
exec $(command -v "$ZIG") cc -target x86_64-linux-musl "\$@"
EOF
chmod +x "$WORK/zig-cc-musl"

echo "building OpenSSL (static, musl)..."
(
  cd "$WORK"/openssl-*
  ./Configure linux-x86_64 no-shared no-tests no-zlib \
    CC="$WORK/zig-cc-musl" AR="$(command -v "$ZIG") ar" RANLIB="$(command -v "$ZIG") ranlib" \
    --libdir=lib --prefix="$ROOT"
  make -j"$JOBS" install_sw || make -j1 install_sw
)

echo "building libcurl (static, musl, OpenSSL backend)..."
(
  cd "$WORK"/curl-*
  # The GitHub tag tarball ships no ./configure (it is generated for the
  # release tarballs), so build with CMake. Every optional backend is OFF
  # explicitly: CI runners ship those dev packages, and a found-but-unlinked
  # dependency only surfaces as undefined refs in the final rustc link
  # (libssh2 did exactly that). PKGCONFIG off kills system-.pc discovery;
  # DISABLE_FIND_PACKAGE flags are a second layer — the final link (build.rs
  # + a real run in CI) is the backstop.
  cmake -S . -B build -G Ninja \
    -DCMAKE_SYSTEM_NAME=Linux -DCMAKE_SYSTEM_PROCESSOR=x86_64 \
    -DCMAKE_C_COMPILER="$WORK/zig-cc-musl" \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_POSITION_INDEPENDENT_CODE=ON \
    -DBUILD_SHARED_LIBS=OFF -DBUILD_STATIC_LIBS=ON \
    -DBUILD_CURL_EXE=OFF -DBUILD_TESTING=OFF \
    -DCURL_USE_OPENSSL=ON \
    -DOPENSSL_ROOT_DIR="$ROOT" -DCMAKE_PREFIX_PATH="$ROOT" \
    -DCMAKE_INSTALL_PREFIX="$ROOT" \
    -DCMAKE_DISABLE_FIND_PACKAGE_Zlib=ON \
    -DCMAKE_DISABLE_FIND_PACKAGE_ZLIB=ON \
    -DCMAKE_DISABLE_FIND_PACKAGE_Brotli=ON \
    -DCMAKE_DISABLE_FIND_PACKAGE_Zstd=ON \
    -DCMAKE_DISABLE_FIND_PACKAGE_NGHTTP2=ON \
    -DCMAKE_DISABLE_FIND_PACKAGE_LibPSL=ON \
    -DCMAKE_DISABLE_FIND_PACKAGE_LibSSH2=ON \
    -DCMAKE_DISABLE_FIND_PACKAGE_Libidn2=ON \
    -DCMAKE_DISABLE_FIND_PACKAGE_LibIdn2=ON \
    -DCURL_DISABLE_LDAP=ON -DCURL_DISABLE_LDAPS=ON \
    -DCURL_USE_PKGCONFIG=OFF \
    -DCURL_USE_LIBSSH2=OFF -DCURL_USE_LIBSSH=OFF -DCURL_USE_WOLFSSH=OFF \
    -DUSE_NGHTTP2=OFF -DCURL_USE_LIBPSL=OFF \
    -DCURL_BROTLI=OFF -DCURL_ZSTD=OFF \
    -DCURL_USE_GSASL=OFF -DCURL_USE_GSSAPI=OFF \
    -DCURL_CA_BUNDLE="$CA_BUNDLE" \
    -DCURL_CA_FALLBACK=ON
  ninja -C build || ninja -C build -j1
  ninja -C build install
)

test -f "$ROOT/lib/libcurl.a" || { echo "libcurl.a missing after install" >&2; exit 1; }
echo "$RECIPE" > "$STAMP"
echo "musl libcurl ready: $ROOT/lib/libcurl.a"
