"""Offline unit rehearsal on an isolated host, using a private DB and loopback only."""
import configparser
import fcntl
import json
import shlex
import socket
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.request import build_opener, ProxyHandler

from smoke import process, run, CONFIG, BIN
from ready import verify

OLD = "radar-terminal.service"


def unit(role, db, port):
    cfg = configparser.ConfigParser(interpolation=None)
    cfg.read(Path(__file__).parent / "units" / f"radar-gold-{role}.service")
    assert OLD in cfg["Unit"]["Conflicts"].split() and OLD in cfg["Unit"]["After"].split()
    service = cfg["Service"]
    assert service["User"] == service["Group"] == "radar"
    assert service["ExecStartPre"] == "/usr/bin/test -s /var/lib/radar-terminal/native.db"
    assert service.get("EnvironmentFile") == ("/etc/radar/terminal.env" if role == "collector" else None)
    argv = shlex.split(service["ExecStart"])
    base = "/opt/radar-terminal/native/"
    assert argv == [base + "gold-" + role, base + "config.yaml", "/var/lib/radar-terminal/native.db",
                    "8840" if role == "reader" else "--watch"]
    return [BIN / Path(argv[0]).name, CONFIG, db, str(port) if role == "reader" else "--watch"]


class Legacy(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b'{"legacy":true}')

    def log_message(self, *_):
        pass


def legacy(port, db):
    # Simulate the updated Python scheduler lock plus the original listener.
    with HTTPServer(("127.0.0.1", port), Legacy) as srv, open(str(db) + ".collector.lock", "ab") as lease:
        fcntl.flock(lease, fcntl.LOCK_EX | fcntl.LOCK_NB)
        run(*unit("collector", db, port)[:-1], "--migrate", error=b"collector lock unavailable")
        srv.timeout = 5
        th = threading.Thread(target=srv.handle_request)
        th.start()
        try:
            assert read(srv.server_port, "/healthz") == {"legacy": True}
        finally:
            th.join()
        return srv.server_port


def read(port, path):
    with build_opener(ProxyHandler({})).open(f"http://127.0.0.1:{port}{path}", timeout=8) as r:
        return json.load(r)


def switch(folder, port):
    original = folder / "bloom.db"
    candidate = folder / "native.db"
    run(BIN / "gold-collector", CONFIG, original, "--migrate")
    before = original.read_bytes()
    port = legacy(port, original)
    # Original is closed and has no WAL in this fixture.
    candidate.write_bytes(before)
    worker = unit("collector", candidate, port)
    run(*worker[:-1], "--migrate")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        sock.listen()
        sock.settimeout(10)
        # Replace watch with a blocked loopback request, never contact a provider.
        mock = [*worker[:-1], "--mock", str(sock.getsockname()[1]), "news"]
        with process(*mock) as writer, process(*unit("reader", candidate, port)) as reader:
            with sock.accept()[0]:
                assert reader.stdout.readline().strip() == f"127.0.0.1:{port}"
                run(*mock, error=b"collector lock unavailable")
                assert writer.poll() is None
                assert read(port, "/healthz") == {"ok": True, "fetchers": []}
                try:
                    verify(port, 1)
                except SystemExit as exc:
                    assert "pending" in str(exc)
                else:
                    raise AssertionError("accepted empty health")
    assert original.read_bytes() == before
    legacy(port, original)
    print(f"mock legacy -> native -> legacy on port {port}, duplicate refused, empty health gated")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("run without -O")
    with TemporaryDirectory() as folder:
        switch(Path(folder), int(sys.argv[1]) if len(sys.argv) == 2 else 0)
