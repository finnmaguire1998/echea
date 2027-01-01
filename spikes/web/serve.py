"""Shows the folder given as the first argument to browsers on this computer."""

import sys
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer

PORT = 8011


class Handler(SimpleHTTPRequestHandler):
    def end_headers(self):
        # Otherwise a browser could test files from an earlier build.
        self.send_header("Cache-Control", "no-store")
        super().end_headers()


try:
    server = ThreadingHTTPServer(("127.0.0.1", PORT), partial(Handler, directory=sys.argv[1]))
except OSError as error:
    sys.exit(f"Cannot use port {PORT}: {error.strerror}. Is another copy of this page running?")

# Not "localhost", which could reach a different program on the same port.
print(f"Open http://127.0.0.1:{PORT} (press Ctrl-C to stop)", flush=True)
try:
    server.serve_forever()
except KeyboardInterrupt:
    pass
