"""Compare a Rust-written database with the Python collector's own offline parsers."""
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

from collector.fetchers import fred, yahoo
from collector.store import Store
from parity import CONFIG, HERE, compare

chart = {"chart": {"result": [{
    "timestamp": [1704153600, 1704067200, 1704240000],
    "indicators": {"quote": [{"close": [101., 98., None]}]},
    "meta": {"regularMarketPrice": 102., "regularMarketTime": 1704241000},
}]}}
obs = {"observations": [{"date": "2024-01-01", "value": "101.5"},
                        {"date": "2024-02-01", "value": "."}]}
news = {"items": [{"headline": "example"}]}
fixture = {
    "equity": {"yahoo": {"SPX": chart}},
    "macro_history": {"source": "fred", "points": {"macro:us-cpi-yoy": obs}},
    "news": {"source": "example", "docs": {"news": news}},
    "cycle": {"source": "cycle", "points": {"cycle:usrec": [["2024-01-01", 1]]}},
}


def check():
    with TemporaryDirectory() as folder:
        db = Path(folder) / "new.db"
        path = Path(folder) / "fixture.json"
        path.write_text(json.dumps(fixture))
        cmd = [HERE / "target/debug/gold-ingest", CONFIG, db, path]
        subprocess.run(cmd, check=True)
        before = db.read_bytes()
        assert subprocess.run(cmd, capture_output=True).returncode != 0
        assert db.read_bytes() == before
        store = Store(db)
        quote = yahoo.parse_chart(json.dumps(chart))
        assert store.points("idx:SPX") == dict(quote.closes)
        assert store.doc("equity_quotes").payload["SPX"] == dict(
            ts=quote.last_ts, last=quote.last, delayed=True, source="yahoo")
        assert store.points("macro:us-cpi-yoy") == dict(fred.parse_observations(json.dumps(obs)))
        assert store.doc("news").payload == news
        assert {s["name"] for s in store.statuses() if s["last_success"]} == set(fixture)
        compare(store, db)
        store.conn.close()
        print("Rust writer, existing-file refusal, Python parsers and 13 HTTP checks passed")


if __name__ == "__main__":
    check()
