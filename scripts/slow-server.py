"""A deliberately slow web server for testing the browser's loading indicator and Stop button.

    python scripts/slow-server.py [port]

/slow.html sends a known-length page one chunk every half second (about a minute in all);
/hang accepts the request and never answers.
"""
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Slow(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/hang"):
            time.sleep(600)
            return
        chunk = b"<p>slow paragraph of text that keeps the page growing as it downloads.</p>\n" * 130
        chunks = 120
        body_start = b"<!doctype html><title>slow page</title><body><h1>Finally loaded</h1>\n"
        total = len(body_start) + len(chunk) * chunks
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(total))
        self.end_headers()
        self.wfile.write(body_start)
        for _ in range(chunks):
            time.sleep(0.5)
            try:
                self.wfile.write(chunk)
                self.wfile.flush()
            except OSError:
                return

    def log_message(self, *args):
        pass


port = int(sys.argv[1]) if len(sys.argv) > 1 else 8766
ThreadingHTTPServer(("127.0.0.1", port), Slow).serve_forever()
