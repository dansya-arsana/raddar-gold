"""Exercise the real HTTP adapters against loopback only, with Python as oracle."""
import asyncio
import json
import math
import sqlite3
import subprocess
import threading
from datetime import datetime, timezone, timedelta
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import parse_qs, urlparse

from apscheduler.schedulers.asyncio import AsyncIOScheduler
from collector.scheduler import register_jobs
from parity import CONFIG, HERE, Store, compare, load_config

BIN = HERE / "target/debug/gold-collector"
FIX = HERE.parent / "tests/fixtures"
NOW = datetime.now(timezone.utc)
MONTH = NOW.date().replace(day=1)
PREV = (MONTH - timedelta(days=1)).replace(day=1)
FILES = {
    "finance.yahoo": "yahoo_spx.json", "stlouisfed": "fred_dgs10.json",
    "bundesbank": "bundesbank_10y.csv", "data-api.ecb": "ecb_3m.csv",
    "db.nomics": "dbnomics_ism.json", "oecd.org": "oecd_cli.csv",
    "cftc.gov": "cftc_vix.json", "cdn.cboe": "cboe_daily.json",
    "aaii.com": "aaii_sentiment.xls", "zyf.ai": "zyfai_safe_base.json",
    "/graphql": "morpho_markets.json", "/books": "midnight_books.json",
    "yields.llama": "llama_chart.json", "apy-history": "pendle_apy_history.json",
    "pendle.finance": "pendle_market.json", "premiumIndex": "binance_premium_index.json",
    "fundingRate": "binance_funding_page.json",
}


def fixture(url, params=None, post=False):
    if "faireconomy" in url:
        return json.dumps([dict(title=t, country=c, impact="High", date=NOW.isoformat())
                           for c, t in [("USD", "Core CPI m/m"), ("EUR", "GDP q/q"),
                                        ("USD", "ADP Non-Farm Employment Change")]]).encode()
    if "eurostat" in url:
        q = f"{MONTH.year}-Q{(MONTH.month-1)//3+1}"
        return json.dumps(dict(id=["time"], size=[1], dimension={"time": {"category": {"index": [q]}}},
                               value={"0": 1.25})).encode()
    if "stlouisfed" in url and "observation_start" in (params or {}):
        return json.dumps({"observations": [dict(date=str(PREV), value="100"),
                                            dict(date=str(MONTH), value="101")]}).encode()
    filename = next((f for k, f in FILES.items() if k in url),
                    "aave_reserve_data.json" if post else "rss_ft.xml")
    data = (FIX / filename).read_bytes()
    if filename == "midnight_books.json":
        body = json.loads(data)
        for row in body["data"]:
            row["maturity"] = int(NOW.timestamp()) + 180 * 86400
        return json.dumps(body).encode()
    return data


class Handler(BaseHTTPRequestHandler):
    calls = []
    mode = "normal"

    def log_message(self, *_):
        pass

    def do_GET(self):
        q = parse_qs(urlparse(self.path).query)
        self.calls.append((self.path, q))
        post = self.command == "POST"
        if post:
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            assert "listed: true" in body.get("query", "") or body["method"] == "eth_call"
        if "api.zapi.ink" in self.path:
            assert self.headers["x-api-key"] == "fixture"
            if self.mode == "paid_down":
                self.send_error(503)
                return
            data = b'{"data":{"candles":[{"date":"2026-01-01","close":123}]}}'
        elif self.mode == "down" or (self.mode in ("fallback", "paid_down") and "finance.yahoo" in self.path):
            self.send_error(429)
            return
        elif self.mode == "empty":
            data = b'{"data":[]}'
        else:
            data = fixture(self.path, q, post)
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    do_POST = do_GET


async def reference(store):
    async def text(url, params=None, **_):
        return fixture(url, params).decode()

    async def binary(url, **_):
        return fixture(url)

    async def post(url, **_):
        return json.loads(fixture(url, post=True))

    scheduler = AsyncIOScheduler()
    register_jobs(scheduler, load_config(CONFIG), store, text, post, binary, "fixture")
    for job in scheduler.get_jobs():
        await job.func()


def snapshot(store):
    result = {}
    for k, v, src in store.conn.execute("SELECT key,payload,source FROM docs"):
        result[k] = json.loads(v), src
    result["points"] = {(k, d): v for k, d, v in store.conn.execute("SELECT * FROM series_points")}
    result["jobs"] = {r["name"]: r["active_source"] for r in store.statuses()}
    return result


def equal(a, b, path=""):
    if isinstance(a, dict):
        assert a.keys() == b.keys(), (path, a.keys() ^ b.keys())
        for k in a:
            if k != "actual_at":
                equal(a[k], b[k], f"{path}/{k}")
    elif isinstance(a, (list, tuple)):
        assert len(a) == len(b), (path, len(a), len(b))
        for i, (x, y) in enumerate(zip(a, b)):
            equal(x, y, f"{path}/{i}")
    elif isinstance(a, float):
        tol = 0.001 if "midnight_curve" in path else 1e-10
        assert math.isclose(a, b, abs_tol=tol, rel_tol=1e-12), (path, a, b)
    else:
        assert a == b, (path, a, b)


def test(folder, port):
    db = folder / "test.db"
    expected, actual = Store(":memory:"), Store(db)
    asyncio.run(reference(expected))
    assert all(r["last_success"] for r in expected.statuses()), expected.statuses()
    actual.put_doc("sentinel", {"keep": 1}, "legacy")
    for _ in range(2):
        subprocess.run([BIN, CONFIG, db, "--migrate"], check=True)
    assert actual.doc("sentinel").payload == {"keep": 1}
    expected.put_doc("sentinel", {"keep": 1}, "legacy")

    def run(*jobs, success=True):
        p = subprocess.run([BIN, CONFIG, db, "--mock", str(port), *jobs],
                           env={"ZAPI_YAHOO_TTL": "900"}, capture_output=True, timeout=60)
        assert (p.returncode == 0) == success, p.stderr
        assert b"api_key" not in p.stderr
        return p

    run()
    equal(snapshot(expected), snapshot(actual))
    ids = [k.split(":", 1)[1] + ("CB" if k.startswith("cb:") else "")
           for k in sorted({k for k, _ in snapshot(actual)["points"]})
           if not k.startswith(("defi:", "mkt-"))]
    cfg = load_config(CONFIG)
    assert set(ids) >= {r.id for r in cfg.cycle_series + cfg.series}
    extra = [f"/api/series/{k}?range={span}" for k in ids for span in ("1y", "5y", "10y", "max")]
    compare(actual, db, extra)
    parallel = folder / "parallel.db"
    subprocess.run([BIN, CONFIG, parallel, "--mock-parallel", str(port)], check=True, timeout=60)
    other = Store(parallel)
    assert len(other.statuses()) == 14 and all(r["last_success"] for r in other.statuses()), other.statuses()
    other.conn.close()
    Handler.calls.clear()
    run("macro", "actuals")
    assert not Handler.calls
    old = snapshot(actual)
    Handler.mode = "empty"
    run("defi")
    Handler.mode = "down"
    run("news", "equity", "refs", "macro_history", success=False)
    assert old == snapshot(actual)
    assert all(r["last_error"] and r["last_success"] for r in actual.statuses()
               if r["name"] in {"news", "equity", "refs", "macro_history"})
    Handler.mode = "fallback"
    run("fx", "fx")
    assert [q["symbol"] for url, q in Handler.calls if "api.zapi.ink" in url] == [["DX-Y.NYB"]]
    fx = actual.doc("fx_quotes").payload
    assert fx["DXY"]["last"] == 123 and fx["EURUSD"]["last"] == 6240.1
    Handler.calls.clear()
    Handler.mode = "paid_down"
    run("fx", "fx", success=False)
    assert sum("api.zapi.ink" in url for url, _ in Handler.calls) == 1
    assert actual.doc("fx_quotes").payload == fx
    Handler.mode = "normal"
    run("news", "equity", "refs", "macro_history", "fx")
    assert all(r["last_success"] > (r["last_error_at"] or "") for r in actual.statuses())
    expected.conn.close()
    actual.conn.close()
    bad = folder / "bad.db"
    with sqlite3.connect(bad) as conn:
        conn.execute("CREATE TABLE docs(key TEXT)")
        assert subprocess.run([BIN, CONFIG, bad, "--migrate"], capture_output=True).returncode
        assert conn.execute("SELECT name FROM sqlite_master").fetchall() == [("docs",)]
    conn.close()
    print(f"14 jobs match, {len(ids)} series, {len(extra)+13} API checks, migration, failure, idle and quota checks passed")


if __name__ == "__main__":
    HTTPServer.request_queue_size = 64
    with TemporaryDirectory() as folder, HTTPServer(("127.0.0.1", 0), Handler) as server:
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            test(Path(folder), server.server_port)
        finally:
            server.shutdown()
            worker.join()
