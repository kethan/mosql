"""The TLS server the clients are measured against.

A plain HTTP/1.1 server with TLS on the front, and one line written to
the connection log for every connection it accepts. The count is what
proves whether a client kept its connection or opened a new one.
"""

import argparse
import ssl
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

BODY = b'{"ok":true}'


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    # No delayed acknowledgements, for the same reason the Rust server
    # sets it: a server that leaves Nagle on makes a client that keeps
    # its connection look forty milliseconds slower than it is, and the
    # benchmark would be measuring the server's setting rather than the
    # client's.
    disable_nagle_algorithm = True

    def do_GET(self):
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(BODY)))
        self.send_header("connection", "keep-alive")
        self.end_headers()
        self.wfile.write(BODY)

    def log_message(self, *args):
        pass


class Counting(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, address, handler, log_path):
        self.log_path = log_path
        super().__init__(address, handler)

    def get_request(self):
        sock, address = super().get_request()
        with open(self.log_path, "a") as log:
            log.write("C\n")
        return sock, address


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--cert", required=True)
    parser.add_argument("--key", required=True)
    parser.add_argument("--connection-log", required=True)
    parser.add_argument("--port-file", required=True)
    arguments = parser.parse_args()

    server = Counting(("127.0.0.1", arguments.port), Handler, arguments.connection_log)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(arguments.cert, arguments.key)
    server.socket = context.wrap_socket(server.socket, server_side=True)

    with open(arguments.port_file, "w") as port_file:
        port_file.write(str(server.server_address[1]))
    sys.stdout.write("listening\n")
    sys.stdout.flush()
    server.serve_forever()


if __name__ == "__main__":
    main()
