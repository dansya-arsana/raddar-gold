"""Daily market-cycle job: one series list, seven source kinds, per-series
isolation (a bad id or a dead file URL degrades that series only — the
summary error raises at the end so /healthz surfaces it)."""
from __future__ import annotations

from datetime import date

from collector.config import CycleSeriesCfg
from collector.fetchers import aaii, cboe, cftc, dbnomics, fred, oecd, yahoo
from collector.http import GetBytes, GetText
from collector.store import Store


OPTIONAL = {"aaii-spread": 7, **{f"cot-{s}": 4 for s in ("gold", "silver", "usd", "gbp", "vix", "crude")}}


async def _fetch_one(
    cfg: CycleSeriesCfg,
    fred_api_key: str,
    get_text: GetText,
    get_bytes: GetBytes,
    today: date | None,
) -> list[tuple[date, float]]:
    if cfg.fred:
        return await fred.fetch_series(cfg.fred, fred_api_key, get_text)
    if cfg.dbnomics:
        return await dbnomics.fetch_series(cfg.dbnomics, get_text)
    if cfg.oecd:
        return await oecd.fetch_series(cfg.oecd, get_text)
    if cfg.cftc:
        return await cftc.fetch_net_noncommercial(cfg.cftc, get_text)
    if cfg.cboe:
        return await cboe.fetch_ratio_history(cfg.cboe, get_text, today=today)
    if cfg.aaii:
        return await aaii.fetch_spread(get_bytes)
    if cfg.yahoo_ratio:
        num, den = cfg.yahoo_ratio
        a = await yahoo.fetch_chart(num, get_text, range_="10y")
        b = await yahoo.fetch_chart(den, get_text, range_="10y")
        return yahoo.ratio_points(a.closes, b.closes)
    raise ValueError("no source configured")


async def fetch_cycle(
    series: list[CycleSeriesCfg],
    store: Store,
    fred_api_key: str,
    get_text: GetText,
    get_bytes: GetBytes,
    today: date | None = None,
) -> str:
    errors: list[str] = []
    missing = []
    for cfg in series:
        try:
            pts = await _fetch_one(cfg, fred_api_key, get_text, get_bytes, today)
            if cfg.id in OPTIONAL and not pts:
                raise ValueError("empty optional series")
        except Exception as exc:
            if cfg.id in OPTIONAL:
                missing.append(cfg.id)
            else:
                errors.append(f"{cfg.id}: {exc}")
            continue
        try:
            if cfg.valid_range:
                lo, hi = cfg.valid_range
                pts = [(d, v) for d, v in pts if lo <= v <= hi]
                store.prune_outside_range(f"cycle:{cfg.id}", lo, hi)
            store.upsert_points(f"cycle:{cfg.id}", pts)
        except Exception as exc:  # noqa: BLE001 — per-series isolation
            errors.append(f"{cfg.id}: {exc}")
    if errors:
        raise RuntimeError(f"{len(errors)}/{len(series)} cycle series failed: {'; '.join(errors)}")
    return "limited:" + ",".join(missing) if missing else "cycle"
