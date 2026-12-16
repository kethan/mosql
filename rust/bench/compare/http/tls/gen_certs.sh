#!/bin/sh
# A certificate authority and a server certificate for the TLS
# measurement.
#
# The certificate is signed by a local authority, and the authority is
# handed to the clients through `SSL_CERT_FILE`, so both the child
# process and the in-process library verify the server properly rather
# than being told to trust anything. A benchmark that skipped the
# verification would not be measuring the client an operator runs.
set -eu

dir="${1:-/tmp/http-bench-tls}"
mkdir -p "$dir"
cd "$dir"

if [ ! -f ca.pem ]; then
  openssl req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.pem \
    -days 3650 -subj "/CN=mosql benchmark authority" 2>/dev/null
  openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr \
    -subj "/CN=127.0.0.1" 2>/dev/null
  printf 'subjectAltName=IP:127.0.0.1,DNS:localhost\nextendedKeyUsage=serverAuth\n' > ext.cnf
  openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial \
    -out server.pem -days 3650 -extfile ext.cnf 2>/dev/null
fi

echo "$dir"
