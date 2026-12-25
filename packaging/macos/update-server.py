#!/usr/bin/env python3
"""A local stand-in for GitHub's releases, for the updater's test build
(packaging/macos/ci-update.sh; docs/updater.md, "macOS"):

    update-server.py <folder> <port file> <log file>

Serves the files under <folder> by their paths on 127.0.0.1, at a port
the system picks, which it writes to <port file> once it listens. A file
<folder>/.redirects holds lines `<path> <address>`: a GET of <path> is
answered with a redirect there (302). Every request is written to <log
file> as `GET <path>`, with the headers a client sends that could tell
one user from another (User-Agent, Accept, Accept-Language,
Accept-Encoding, Cookie), so that the tests can tell what was asked and
what was sent. Anything not there is a 404. Runs until it is ended.

Standard library only; it serves only on the loopback interface.
"""

import http.server
import os
import sys


def main(arguments):
    if len(arguments) != 3:
        print(__doc__.strip().splitlines()[4].strip(), file=sys.stderr)
        return 2
    root, port_file, log_file = (os.path.abspath(a) for a in arguments)

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, form, *args):
            pass

        def do_GET(self):
            path = self.path.split("?", 1)[0]
            with open(log_file, "a", encoding="utf-8") as log:
                log.write(f"GET {path}\n")
                for name in ("User-Agent", "Accept", "Accept-Language", "Accept-Encoding", "Cookie"):
                    log.write(f"  {name}: {self.headers.get(name, '(none)')}\n")
            redirects = {}
            try:
                with open(os.path.join(root, ".redirects"), encoding="utf-8") as file:
                    for line in file:
                        if " " in line.strip():
                            source, target = line.strip().split(" ", 1)
                            redirects[source] = target
            except FileNotFoundError:
                pass
            if path in redirects:
                self.send_response(302)
                self.send_header("Location", redirects[path])
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            full = os.path.normpath(os.path.join(root, path.lstrip("/")))
            if not full.startswith(root + os.sep) or not os.path.isfile(full):
                self.send_response(404)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            with open(full, "rb") as file:
                body = file.read()
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    with open(port_file + ".new", "w", encoding="ascii") as file:
        file.write(f"{server.server_address[1]}\n")
    os.replace(port_file + ".new", port_file)
    server.serve_forever()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
