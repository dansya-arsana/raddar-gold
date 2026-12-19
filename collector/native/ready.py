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
    if len(get("/api/dashboard")["panels"]) != 11:
        raise SystemExit("panel count mismatch")
    if not get("/api/series/SPX?range=max")["points"] or not get("/api/recessions")["bands"]:
        raise SystemExit("missing chart history")
    print("14 jobs succeeded since start, 11 panels, SPX and recession history available")


if __name__ == "__main__":
    verify(int(sys.argv[1]), int(sys.argv[2]))
