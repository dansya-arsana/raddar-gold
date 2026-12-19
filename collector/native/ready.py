"""Read-only cutover gate for the shipped config. Arguments are PORT and startup epoch."""
import json
import sys
import time
from datetime import datetime
from urllib.request import ProxyHandler, build_opener

JOBS = set("equity bonds macro actuals news macro_history defi midnight refs refs_history morpho cycle fx sectors".split())


def verify(port, started):
    opener = build_opener(ProxyHandler({}))

    def get(path):
        with opener.open(f"http://127.0.0.1:{port}{path}", timeout=10) as response:
            return json.load(response)

    health = get("/healthz")
    now = time.time()
    if not 0 < started <= now:
        raise SystemExit("invalid startup epoch")
    fresh = set()
    for row in health["fetchers"]:
        if row["last_success"]:
            t = datetime.fromisoformat(row["last_success"].replace("Z", "+00:00")).timestamp()
            if started <= t <= now:
                fresh.add(row["name"])
    if not health["ok"] or JOBS - fresh:
        raise SystemExit(f"unhealthy or pending, missing fresh successes {sorted(JOBS - fresh)}")
    dash = get("/api/dashboard")
    panels = dash["panels"]
    if not dash.get("as_of") or len(panels) != 11:
        raise SystemExit("panel count mismatch")
    if not {"gold", "credit", "pos", "econ"} <= {tab["id"] for tab in panels["cycle"]["tabs"]}:
        raise SystemExit("missing Radar cycle tabs")
    if not any(row["symbol"] == "DXY" and row.get("last") is not None for row in panels["fx"]["rows"]):
        raise SystemExit("missing DXY")
    for symbol in ("real-10y", "breakeven-10y", "vix", "gold-silver", "t10y2y", "DXY"):
        series = get(f"/api/series/{symbol}?range=1y")
        if series["id"] != symbol or not isinstance(series["points"], list):
            raise SystemExit(f"bad series contract for {symbol}")
        if not get(f"/api/series/{symbol}?range=max")["points"]:
            raise SystemExit(f"missing history for {symbol}")
    print("Radar dashboard, DXY, four tabs and six series contracts passed")
    if not get("/api/series/SPX?range=max")["points"] or not get("/api/recessions")["bands"]:
        raise SystemExit("missing chart history")
    print("14 jobs succeeded since start, 11 panels, SPX and recession history available")


if __name__ == "__main__":
    verify(int(sys.argv[1]), int(sys.argv[2]))
