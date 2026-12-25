#!/usr/bin/env python3
"""scripts/download.sh, tried against a small https server that fails
(docs/ci.md, "Downloads").

    python3 -I -B scripts/ci-download-test.py

Each case is what the server answers, one entry a request, and what
download.sh has to make of it: whether the file is there, how long it waited
before each try, how often it asked. Over HTTP/2 and HTTP/1.1, because curl
8.7.1, which macOS has, ends differently after the same answer. The waits
are written down instead of waited. Then scripts/fetch-model.sh, whole, and
`git fetch`. Needs bash, curl, git and openssl; asks nothing outside this
machine.
"""

import concurrent.futures
import datetime
import email.utils
import hashlib
import os
import shutil
import socket
import ssl
import struct
import subprocess
import sys
import tempfile
import threading

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
GOOD = b"tsubame\n" * 5000
ALL_WAITS = [5, 10, 20, 40, 80]
# Nothing listens on port 1. (A port taken without listening on it will not
# do: Linux refuses the connection, macOS says nothing.)
AWAY = "https://localhost:1"


def answer(status, body=b"an error page\n", ends="whole", **headers):
    """`ends`: `whole`, `cut` after half of the body, or `still` there after
    its first bytes."""
    sent = {"whole": len(body), "cut": len(body) // 2, "still": 10}[ends]
    return status, body, sent, ends, {name.replace("_", "-"): value for name, value in headers.items()}


OK = answer(200, GOOD)
CUT = answer(200, GOOD, "cut")
STILL = answer(200, GOOD, "still")


class Server:
    """Answers each request with the next of `answers`, the last one again
    and again; or, when they are used up and `folder` is given, with the
    file asked for."""

    def __init__(self, folder, protocol, answers, files=None):
        self.answers, self.files, self.asked = list(answers), files, 0
        self.context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        self.context.load_cert_chain(f"{folder}/cert.pem", f"{folder}/key.pem")
        self.context.set_alpn_protocols([protocol])
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.url = f"https://localhost:{self.listener.getsockname()[1]}"
        threading.Thread(target=self.listen, daemon=True).start()

    def listen(self):
        while True:
            try:
                connection, _ = self.listener.accept()
            except OSError:
                return
            threading.Thread(target=self.serve, args=(connection,), daemon=True).start()

    def serve(self, connection):
        try:
            with self.context.wrap_socket(connection, server_side=True) as tls:
                (self.http2 if tls.selected_alpn_protocol() == "h2" else self.http1)(tls)
        except OSError:
            pass  # curl hung up, as it does when it does not trust the server

    def next(self, path=None):
        self.asked += 1
        if self.files and self.asked > len(self.answers):
            file = os.path.join(self.files, path.split("?")[0].lstrip("/"))
            if not os.path.isfile(file):
                return answer(404)
            with open(file, "rb") as opened:
                return answer(200, opened.read())
        return self.answers[min(self.asked, len(self.answers)) - 1]

    def http1(self, tls):
        with tls.makefile("rb") as reader:
            while line := reader.readline():
                while reader.readline().strip():
                    pass
                status, body, sent, ends, headers = self.next(line.split()[1].decode())
                head = "".join(f"{name}: {value}\r\n" for name, value in headers.items())
                tls.sendall(f"HTTP/1.1 {status} x\r\nContent-Length: {len(body)}\r\n{head}\r\n".encode())
                tls.sendall(body[:sent])
                if ends == "still":
                    reader.read(1)
                if ends != "whole":
                    return

    def http2(self, tls):
        def frame(kind, flags, stream, payload):
            tls.sendall(struct.pack(">I", len(payload))[1:] + bytes([kind, flags]) + struct.pack(">I", stream) + payload)

        def field(name, value):  # a literal, not indexed, not compressed
            return b"\0" + b"".join(bytes([len(text)]) + text.encode() for text in (name, value))

        with tls.makefile("rb") as reader:
            reader.read(24)
            frame(4, 0, 0, b"")
            while len(header := reader.read(9)) == 9:
                stream = struct.unpack(">I", header[5:])[0]
                reader.read(int.from_bytes(header[:3], "big"))
                if header[3] == 4 and not header[4] & 1:
                    frame(4, 1, 0, b"")
                if header[3] != 1:
                    continue
                status, body, sent, ends, headers = self.next()
                fields = {":status": str(status), "content-length": str(len(body)), **headers}
                frame(1, 4, stream, b"".join(field(name, value) for name, value in fields.items()))
                for start in range(0, sent, 16000):
                    piece = body[start : min(start + 16000, sent)]
                    frame(0, int(ends == "whole" and start + 16000 >= len(body)), stream, piece)
                if ends == "cut":
                    frame(3, 0, stream, struct.pack(">I", 2))


def run(work, script, *arguments, trusted=True):
    """The script with download.sh, its waits written down: whether it
    passed, the waits, and all it said."""
    handle, waits = tempfile.mkstemp(dir=work)
    os.close(handle)
    environment = {**os.environ, "WAITS": waits, "BASH_ENV": f"{work}/sleep.sh", "GIT_SSL_CAINFO": f"{work}/cert.pem"}
    environment.pop("CURL_CA_BUNDLE", None)
    if trusted:
        environment["CURL_CA_BUNDLE"] = f"{work}/cert.pem"
    try:
        result = subprocess.run(
            ["bash", "-c", f"set -euo pipefail\n. '{ROOT}/scripts/download.sh'\n{script}", "test", *arguments],
            env=environment, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=60,
        )
        passed, said = result.returncode == 0, result.stdout
    except subprocess.TimeoutExpired as error:
        passed, said = None, f"no end after 60 s: {error.stdout}"
    with open(waits) as file:
        return passed, [int(line) for line in file], said


def main():
    print(subprocess.run(["curl", "--version"], capture_output=True, text=True, check=True).stdout.splitlines()[0])
    work = tempfile.mkdtemp()
    try:
        tried, wrong = test(work)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    if wrong:
        print("\n".join(["", *wrong]))
        return f"self-test: {len(wrong)} of {tried} downloads did not do what they should (above)"
    print(f"self-test: {tried} downloads stopped, waited and went on as they should")
    return 0


def test(work):
    with open(f"{work}/sleep.sh", "w") as file:
        file.write('sleep() { echo "$1" >> "$WAITS"; }\n')
    with open(f"{work}/openssl.cnf", "w") as file:
        file.write("[req]\ndistinguished_name = dn\nprompt = no\nx509_extensions = ext\n[dn]\nCN = localhost\n"
                   "[ext]\nbasicConstraints = critical,CA:TRUE\nsubjectAltName = DNS:localhost\n")
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-config", f"{work}/openssl.cnf",
                    "-keyout", f"{work}/key.pem", "-out", f"{work}/cert.pem"], check=True, capture_output=True)
    in_a_minute = email.utils.format_datetime(datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(seconds=90), usegmt=True)
    one, two = 'download "$1" "$2" --speed-time 1', 'download "$1" "$2"; download "$1" "$2"'
    # What the server answers; the waits; how often it is asked, if not once
    # more than there were waits; whether the file is there in the end.
    cases = [
        ("nothing goes wrong", one, [OK], [], None, True),
        ("429", one, [answer(429), answer(429), OK], [5, 10], None, True),
        ("429 that asks for a longer wait", one, [answer(429, retry_after="30"), OK], [30], None, True),
        ("429 that asks for a shorter one", one, [answer(429, retry_after="1"), OK], [5], None, True),
        ("429 that names the time", one, [answer(429, retry_after=in_a_minute), OK], range(60, 91), None, True),
        ("429 that asks for too long a wait", one, [answer(429, retry_after="3600")], [], None, False),
        ("Retry-After that is no time", one, [answer(429, retry_after="$(false) soon"), OK], [5], None, True),
        ("waits that are too long together", two, [answer(429, retry_after="400"), OK, answer(429, retry_after="400")], [400], 3, False),
        ("503", one, [answer(503), answer(502), answer(500), answer(504), answer(408), OK], ALL_WAITS, None, True),
        ("503 that does not end", one, [answer(503)], ALL_WAITS, None, False),
        ("a transfer that breaks off", one, [CUT, CUT, OK], [5, 10], None, True),
        ("a transfer that always breaks off", one, [CUT], ALL_WAITS, None, False),
        ("a transfer that stands still", one, [STILL, OK], [5], None, True),
        ("404", one, [answer(404)], [], None, False),
        ("404 with Retry-After", one, [answer(404, retry_after="1")], [], None, False),
        ("403", one, [answer(403)], [], None, False),
        ("404 after 503", one, [answer(503), answer(404)], [5], None, False),
        ("a redirect to http", one, [answer(302, location="http://localhost:1/")], [], None, False),
    ]
    tried, wrong = [], []

    # Every case is tried, whatever went wrong before it: what differs on
    # macOS is seen in CI alone.
    def check(what, got, waits, asked, well, file=True):
        passed, waited, said = got
        tried.append(what)
        right = len(waited) == 1 and waited[0] in waits if isinstance(waits, range) else waited == waits
        if not (passed == well and right and asked[0] == asked[1] and file):
            wrong.append(f"{what}: passed: {passed}, not {well}; waited {waited}, not {waits}; asked {asked[0]} times, not {asked[1]}; "
                         f"the file is right: {file}. It said:\n{said}")

    def case(number, protocol, what, script, answers, waits, asked, well):
        server, path = Server(work, protocol, answers), f"{work}/file{number}"
        got = run(work, script, f"{server.url}/file", path)
        file = os.path.exists(path) == well and (not well or open(path, "rb").read() == GOOD)
        check(f"{protocol}: {what}", got, waits, (server.asked, asked or (1 if isinstance(waits, range) else len(waits)) + 1), well, file)

    every = [(protocol, *rest) for protocol in ("h2", "http/1.1") for rest in cases]
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        list(pool.map(lambda numbered: case(numbered[0], *numbered[1]), enumerate(every)))
    path = f"{work}/file"
    server = Server(work, "h2", [OK])
    more = [
        ("a server that is not trusted", run(work, one, f"{server.url}/file", path, trusted=False), [], (server.asked, 0), False),
        ("a server that is not there", run(work, one, f"{AWAY}/file", path), ALL_WAITS, (0, 0), False),
        ("http", run(work, one, "http://localhost:1/file", path), [], (0, 0), False),
    ]
    for each in more:
        check(*each)

    # A script that fetches, whole: what came is checked, and other contents
    # than the pinned ones are not asked for again, nor kept.
    os.makedirs(f"{work}/repository/scripts")
    os.makedirs(f"{work}/repository/crates/tsubame-neural")
    for name in ("download.sh", "fetch-model.sh"):
        shutil.copy(f"{ROOT}/scripts/{name}", f"{work}/repository/scripts")
    for what, answers, waits, well in (
        ("fetch-model.sh: 429", [answer(429), OK], [5], True),
        ("fetch-model.sh: other contents", [answer(200, GOOD[::-1])], [], False),
        ("fetch-model.sh: more than there should be", [answer(200, GOOD * 2)], [], False),
    ):
        server = Server(work, "h2", answers)
        with open(f"{work}/repository/crates/tsubame-neural/models.lock", "w") as file:
            file.write(f"model format {len(GOOD)} {hashlib.sha256(GOOD).hexdigest()} {server.url}/model\n")
        shutil.rmtree(f"{work}/models", ignore_errors=True)
        got = run(work, '"$1" model "$2"', f"{work}/repository/scripts/fetch-model.sh", f"{work}/models")
        left = os.listdir(f"{work}/models")
        check(what, got, waits, (server.asked, len(waits) + 1), well, left == (["model.gguf"] if well else []))

    # git, from a repository served as files.
    def git(*arguments):
        subprocess.run(["git", "-c", "user.name=test", "-c", "user.email=test@localhost", *arguments], check=True, capture_output=True)

    git("init", "--quiet", "--bare", f"{work}/served/repository")
    git("init", "--quiet", f"{work}/source")
    git("-C", f"{work}/source", "commit", "--quiet", "--allow-empty", "--message", "one")
    git("-C", f"{work}/source", "push", "--quiet", f"{work}/served/repository", "HEAD:refs/heads/main")
    git("-C", f"{work}/served/repository", "update-server-info")
    fetch = 'download_git -C "$2" fetch --quiet "$1" main'
    for number, (what, answers, waits, well) in enumerate((
        ("git: 429", [answer(429, retry_after="30"), answer(503)], [30, 10], True),
        ("git: 429 that does not end", [answer(429)] * 9, ALL_WAITS, False),
        ("git: 404", [answer(404)] * 9, [], False),
    )):
        server = Server(work, "http/1.1", answers, f"{work}/served")
        git("init", "--quiet", "--bare", f"{work}/fetched{number}")
        got = run(work, fetch, f"{server.url}/repository", f"{work}/fetched{number}")
        check(what, got, waits, (server.asked >= len(waits) + 1, True), well)
    check("git: a server that is not there", run(work, fetch, f"{AWAY}/repository", f"{work}/fetched0"), ALL_WAITS, (0, 0), False)
    return len(tried), wrong


if __name__ == "__main__":
    sys.exit(main())
