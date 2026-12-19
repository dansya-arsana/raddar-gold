"""Offline release rehearsal. Python 3.10+ standard library, local temporary files only."""
import json
import socket
import sqlite3
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.request import ProxyHandler, build_opener

ROOT = Path(__file__).resolve().parent
BIN = ROOT if (ROOT / "config.yaml").exists() else ROOT / "target" / "release"
if __name__ == "__main__" and len(sys.argv) > 1:
    BIN = Path(sys.argv[1]).resolve()
CONFIG = ROOT / "config.yaml" if BIN == ROOT else ROOT.parents[1] / "config.yaml"
WORKER = BIN / "gold-collector"
READER = BIN / "gold-reader"


@contextmanager
def process(*args):
    p = subprocess.Popen(args, env={}, stdout=subprocess.PIPE, text=True)
    try:
        yield p
    finally:
        if p.poll() is None:
            p.kill()
        p.wait(timeout=5)
        p.stdout.close()


def run(*args, error=None):
    p = subprocess.run(args, env={}, timeout=12, capture_output=True)
    if error:
        assert p.returncode > 0 and error in p.stderr, p
    else:
        assert p.returncode == 0, p.stderr


def copy_db(src, dst):
    assert not dst.exists()
    with closing(sqlite3.connect(dst)) as target:
        src.backup(target)
        assert target.execute("PRAGMA integrity_check").fetchall() == [("ok",)]


def stress(root, db, legacy=None):
    alias = root / "alias.db"
    alias.symlink_to(db.resolve())
    with socket.socket() as server:
        server.bind(("127.0.0.1", 0))
        server.listen()
        server.settimeout(8)
        port = str(server.getsockname()[1])
        with process(WORKER, CONFIG, db, "--mock", port, "news") as writer:
            with closing(server.accept()[0]):
                assert writer.poll() is None
                run(WORKER, CONFIG, alias, "--migrate", error=b"collector lock unavailable")
                if legacy:
                    legacy(alias)
                with process(READER, CONFIG, db, "0") as reader:
                    url = "http://" + reader.stdout.readline().strip()
                    def check(i):
                        path = ["/healthz", "/api/dashboard", "/api/recessions",
                                "/api/series/SPX?range=max"][i % 4]
                        with build_opener(ProxyHandler({})).open(url + path, timeout=5) as res:
                            body = json.load(res)
                            assert res.status == 200 and isinstance(body, dict)
                            if i % 4 == 1:
                                assert len(body["panels"]) == 11
                    with ThreadPoolExecutor(12) as pool:
                        list(pool.map(check, range(240)))
                assert writer.poll() is None
    run(WORKER, CONFIG, db, "--migrate")
    with closing(sqlite3.connect(db)) as conn:
        assert conn.execute("PRAGMA integrity_check").fetchone() == ("ok",)
    print("240 GETs, duplicate exclusion via symlink, forced exit and restart passed")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("run without -O")
    with TemporaryDirectory() as tmp:
        root = Path(tmp)
        db = root / "test.db"
        run(WORKER, CONFIG, db, "--migrate")
        stress(root, db)
        with closing(sqlite3.connect(db)) as conn:
            conn.execute("ALTER TABLE docs ADD COLUMN unexpected TEXT NOT NULL")
            conn.commit()
        run(WORKER, CONFIG, db, "--migrate", error=b"incompatible docs")
        run(READER, CONFIG, db, "0", error=b"incompatible docs")
        print("incompatible schema refused by both roles")
