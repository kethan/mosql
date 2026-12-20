#!/usr/bin/env python3
"""Mock Cloudflare D1 endpoint backed by sqlite3 — parity harness for
mosql-zig --target remote mode (protocol shape mirrors d1.rs)."""
import json
import sqlite3
import sys
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer

DB = sqlite3.connect(":memory:", check_same_thread=False)
DB.execute("CREATE TABLE users (_id TEXT PRIMARY KEY, name TEXT, age INT)")
DB.execute("INSERT INTO users VALUES ('u1','ann',30),('u2','bob',15)")
DB.commit()

def run_one(sql, params):
    cur = DB.execute(sql, params)
    if sql.strip().upper().startswith(("SELECT", "PRAGMA")):
        cols = [d[0] for d in cur.description or []]
        rows = [dict(zip(cols, r)) for r in cur.fetchall()]
        return {"results": rows, "meta": {"changes": 0}, "success": True}
    DB.commit()
    return {"results": [], "meta": {"changes": cur.rowcount}, "success": True}

class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass
    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0))
        body = json.loads(self.rfile.read(n) or b"{}")
        try:
            if "batch" in body:
                results = [run_one(b["sql"], b.get("params") or []) for b in body["batch"]]
            else:
                results = [run_one(body["sql"], body.get("params") or [])]
        except sqlite3.Error as e:
            out = json.dumps({"errors": [{"code": 1000, "message": str(e)}],
                              "messages": [], "success": False}).encode()
            self.send_response(404)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(out)))
            self.end_headers()
            self.wfile.write(out)
            return
        out = json.dumps({"errors": [], "messages": [], "success": True,
                          "result": results}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

port = int(sys.argv[1])
HTTPServer(("127.0.0.1", port), H).serve_forever()
