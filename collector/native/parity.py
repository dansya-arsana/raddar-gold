"""Run after cargo build with the collector test environment. Uses a disposable database."""
import json
import subprocess
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.error import HTTPError
from urllib.request import build_opener, ProxyHandler

from fastapi.testclient import TestClient

from collector.api import create_app
from collector.config import load_config
from collector.store import Store

HERE = Path(__file__).resolve().parent
CONFIG = HERE.parents[1] / "config.yaml"


def fixtures(store):
    today = datetime.now(timezone.utc).date()
    quote = dict(ts=f"{today}T00:00:00Z", last=105, source="test", delayed=False)
    for panel, symbol in (("equity", "SPX"), ("fx", "EURUSD"), ("sector", "XLK")):
        store.put_doc(panel + "_quotes", {symbol: quote}, "test")
    store.put_doc("bond_quotes", {
        "US10Y": dict(country="US", tenor="10Y", ts=quote["ts"], yield_pct=3.6),
        "USCB": dict(country="US", yield_pct=3.5, label="FED"),
        "US3M": dict(country="US", tenor="3M", yield_pct=3.35),
    }, "test")
    store.put_doc("rate_refs", {"rows": [
        dict(id="aave-base-usdc-supply", label="Test", value_pct=3.7),
    ]}, "test")
    store.put_doc("macro_calendar", {"releases": [{"time": "TBD"}]}, "test")
    store.put_doc("macro_history", {"releases": [{"time": quote["ts"]}]}, "test")
    store.put_doc("news", {"items": [{"headline": "Fixture"}]}, "test")
    for key in ["morpho_markets", "defi_pools", "midnight_curve"]:
        store.put_doc(key, {"rows": [{"id": "example"}]}, "test")
    for key in ("idx:SPX", "fx:EURUSD", "sec:XLK", "yield:US10Y", "ref:aave-base-usdc-supply"):
        store.upsert_points(key, [(today - timedelta(days=d), x) for d, x in [
            (370, 3.1), (7, 3.2), (2, 3.3), (0, 3.5)
        ]])
    store.upsert_points("cycle:usrec", [(date(y, 1, 1), float(y % 2)) for y in range(2020, 2026)])
    store.upsert_points("macro:us-cpi-yoy", [(date(y, 1, 1), y - 1900.) for y in range(2020, 2026)])
    store.record_error("quote", "test")
    store.record_success("cycle", "fixture")


def compare(store, path, extra=()):
    client = TestClient(create_app(store, load_config(CONFIG)))
    proc = subprocess.Popen([HERE / "target/debug/gold-reader", CONFIG, path, "0"],
                            stdout=subprocess.PIPE, text=True)
    opener = build_opener(ProxyHandler({}))
    try:
        url = "http://" + proc.stdout.readline().strip()
        for endpoint in ["/healthz", "/api/dashboard", "/api/recessions"] + [
            "/api/series/" + s for s in (
                "SPX", "EURUSD", "XLK", "USCB", "US10Y", "aave-base-usdc-supply",
                "us-cpi-yoy?range=max", "usrec?range=1y", "unknown", "SPX?range=bad",
            )
        ] + list(extra):
            expected = client.get(endpoint)
            try:
                with opener.open(url + endpoint, timeout=5) as response:
                    assert response.status == expected.status_code
                    actual = json.load(response)
            except HTTPError as error:
                assert error.code == expected.status_code and error.code in (404, 422)
                assert json.load(error) == expected.json()
                continue
            body = expected.json()
            if endpoint == "/api/dashboard":
                body.pop("as_of")
                actual.pop("as_of")
            assert body == actual, endpoint
    finally:
        proc.terminate()
        proc.wait(timeout=5)


if __name__ == "__main__":
    with TemporaryDirectory() as folder:
        db = Path(folder) / "sample.db"
        store = Store(db)
        compare(store, db)
        fixtures(store)
        compare(store, db)
        store.conn.close()
        print("26 HTTP fixture checks passed")
