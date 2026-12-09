#!/bin/sh
# The TLS measurement: the same clients, against a server that speaks
# TLS, so the cost of a handshake is in the number.
#
# The certificate authority is handed to the clients through
# `CURL_CA_BUNDLE` and `SSL_CERT_FILE`, which the child process
# inherits, and through `BENCH_CA_FILE`, which the clients that carry
# their own root certificates read. Every client therefore verifies the
# server the way it would in production.
set -eu

here="$(cd "$(dirname "$0")" && pwd)"
work="${1:-/tmp/http-bench-tls}"
requests="${2:-200}"
binary="${3:-$here/../target/release/http-compare}"

sh "$here/gen_certs.sh" "$work" >/dev/null

log="$work/connections.log"
port_file="$work/port"
: >"$log"
rm -f "$port_file"

python3 "$here/server.py" \
  --cert "$work/server.pem" \
  --key "$work/server.key" \
  --connection-log "$log" \
  --port-file "$port_file" &
server_pid=$!
trap 'kill $server_pid 2>/dev/null || true' EXIT

# Wait for the port.
for _ in $(seq 1 100); do
  [ -s "$port_file" ] && break
  sleep 0.1
done
port="$(cat "$port_file")"

CURL_CA_BUNDLE="$work/ca.pem" \
SSL_CERT_FILE="$work/ca.pem" \
BENCH_CA_FILE="$work/ca.pem" \
  "$binary" \
  --url "https://127.0.0.1:$port/hello" \
  --connection-log "$log" \
  -n "$requests"
