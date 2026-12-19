"""Exercise both service entry points without starting Python scheduler or using external HTTP."""
import os
import sqlite3
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from urllib.request import ProxyHandler, build_opener
from ready import verify
from smoke import process, READER
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from collector.main import build
from live_parity import Handler, HTTPServer
from parity import Store, fixtures, compare
from smoke import WORKER, CONFIG, run, stress, copy_db


def rows(c):
    return [c.execute(f"SELECT * FROM {table} ORDER BY 1,2").fetchall()
            for table in ("docs", "series_points", "fetcher_status")]


def reject_python(path):
    proc = subprocess.run([sys.executable, "-c", "from collector.main import build; build()"],
                          env={"CONFIG_PATH": str(CONFIG), "DB_PATH": str(path)},
                          timeout=6, capture_output=True)
    assert proc.returncode and b"collector lock unavailable" in proc.stderr


def test(root):
    old = Store(root / "old.db")
    old.conn.execute("PRAGMA journal_mode=WAL")
    fixtures(old)
    old.record_success("quote", "fixture")
    before = rows(old.conn)
    backup, db = root / "snapshot.db", root / "candidate.db"
    copy_db(old.conn, backup)
    old.conn.close()
    with closing(sqlite3.connect(backup)) as src:
        copy_db(src, db)
    for _ in range(2):
        run(WORKER, CONFIG, db, "--migrate")
    stress(root, db, reject_python)
    with closing(sqlite3.connect(db)) as conn:
        assert rows(conn) == before
    HTTPServer.request_queue_size = 64
    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            with process(READER, CONFIG, db, "0") as reader:
                addr = reader.stdout.readline().strip()
                port = int(addr.split(":")[-1])
                start = int(time.time())
                try:
                    verify(port, start)
                except SystemExit as exc:
                    assert "pending" in str(exc)
                else:
                    raise AssertionError("accepted missing status rows")
                def check(_):
                    with build_opener(ProxyHandler({})).open("http://" + addr + "/api/dashboard", timeout=6) as res:
                        assert res.status == 200 and res.read()
                with ThreadPoolExecutor(12) as pool:
                    for _ in range(3):
                        reads = pool.map(check, range(120))
                        run(WORKER, CONFIG, db, "--mock-parallel", str(server.server_port))
                        list(reads)
                verify(port, start)
        finally:
            server.shutdown()
            worker.join()
    candidate = Store(db)
    assert rows(candidate.conn) != before
    compare(candidate, db)
    candidate.conn.close()
    with patch.dict(os.environ, {"CONFIG_PATH": str(CONFIG), "DB_PATH": str(db)}, clear=True):
        app, scheduler = build()
        assert len(scheduler.get_jobs()) == 14
        run(WORKER, CONFIG, db, "--migrate", error=b"collector lock unavailable")
        app.state.collector_lock.close()
    restored = root / "restored.db"
    with closing(sqlite3.connect(backup)) as src:
        copy_db(src, restored)
    legacy = Store(restored)
    assert rows(legacy.conn) == before
    compare(legacy, restored)
    legacy.put_doc("rollback", {}, "legacy")
    assert legacy.doc("rollback").source == "legacy"
    legacy.conn.close()
    print("WAL backup, migration x2, Python/Rust exclusion both ways, 26 GETs and rollback passed")


if __name__ == "__main__":
    with TemporaryDirectory() as tmp:
        test(Path(tmp))
