<div align="center">

# Raddar Gold

**A real-time gold (XAUUSD) market terminal: live prices, macro drivers, judged news on a world map, the Fed's odds,
positioning, heatmaps and an AI trading desk, in one dark screen.**

![License](https://img.shields.io/badge/license-MIT-1e5eea?style=flat-square)
![Python](https://img.shields.io/badge/python-3.12+-1e5eea?style=flat-square)
![Live](https://img.shields.io/badge/data-live-0e9f6e?style=flat-square)

<img src="docs/raddar-gold-overview.png" alt="Raddar Gold: ticker tape, XAUUSD with the automatic gold bias, macro drivers, world index futures, the top story and the desk's key levels" width="900">

</div>

---

Raddar Gold is the market screen of **Raddar**, a private trading app for gold on Exness and MetaTrader 5. It answers
one question for a gold trader: *what is moving gold right now, and what comes next?*

This repository holds its **macro collector**: the service that gathers about 60 free macro and market series (FRED,
CFTC, Yahoo/zapi, ECB, Eurostat, OECD, DBnomics) into SQLite on a schedule and serves them as JSON. The terminal itself
(page, live price stream, news judging, archive, MCP tools and the AI desk) lives in Raddar's private application and
reads this collector on `127.0.0.1`.

## What the terminal shows

| | |
|---|---|
| **Ticker tape** | Gold, silver, DXY, US 10Y and 2Y, VIX, oil, S&P 500, Nasdaq 100, Bitcoin, updated every second |
| **XAUUSD strip** | price, change, the day's range, 48-hour line, and an automatic **gold bias** (judged headlines + macro moves; not a signal) |
| **Gold drivers** | 10Y real yield, breakeven, dollar index, VIX, gold/silver ratio, 2s10s, each marked tailwind or headwind for gold |
| **World indices** | eleven index futures as a live heatmap |
| **News flow** | fast headlines (Reuters, Dow Jones, investingLive, CNBC, MarketWatch, federalreserve.gov), each judged for severity and direction for gold, placed on a world map; Fed / Gold / Geopolitics / Macro filters and a sound for new high-impact news |
| **Calendar** | USD, EUR, CNY, JPY releases; actuals checked every 10 s around high-impact releases |
| **Fed rate odds** | FedWatch-style probabilities for the next three FOMC meetings, from Fed Funds futures |
| **Positioning** | retail long/short (average of brokers) and CFTC COT for gold and silver |
| **Volatility by hour** | XAUUSD's usual range per hour vs this hour |
| **Stock heatmap** | the S&P 500 and the top 120 IDX (IHSG) stocks, sized by market cap, grouped by sector |
| **AI trading desk** | key levels, a daily plan, event briefs before big releases, a daily risk report and weekly research, written by AI agents |
| **Ask** | questions to an AI analyst that reads the same data |

<p align="center">
<img src="docs/raddar-gold-news-map-fed.png" alt="News flow with severity and direction for gold, the event map, and Fed rate odds" width="900">
</p>
<p align="center">
<img src="docs/raddar-gold-heatmap.png" alt="S&P 500 heatmap grouped by sector" width="900">
</p>
<p align="center">
<img src="docs/raddar-gold-mobile.png" alt="Raddar Gold on a phone" width="300">
</p>

Screenshots: real data from 28 and 29 November 2026 (a weekend, so the last session's prices).

## The collector (this repository)

```bash
git clone https://github.com/dansya-arsana/raddar-gold.git && cd raddar-gold
cp .env.example .env        # set FRED_API_KEY (free, https://fred.stlouisfed.org/docs/api/api_key.html)
cd collector && python3 -m venv .venv && .venv/bin/pip install -e '.[dev]'
set -a && . ../.env && set +a
CONFIG_PATH=../config.yaml BIND_HOST=127.0.0.1 BIND_PORT=8840 .venv/bin/python -m collector.main
```

- `GET /api/dashboard`: every panel in one answer; `GET /api/series/<id>?range=1y|5y|10y|max`: one series;
  `GET /healthz`: each fetcher's last run, source and error.
- **Gold additions**: CFTC COT for gold (088691) and silver (084691), a GOLD tab (real rate, breakeven, USD, VIX,
  gold/silver, 10Y-2Y, positioning), and a fallback through zapi.ink for Yahoo series when Yahoo refuses a datacenter
  address (`ZAPI_API_KEY`, `ZAPI_YAHOO_SYMBOLS`).
- `docker compose up --build` still runs the collector with its classic table view on <http://localhost:8080>.

## Data sources

Everything below is free. Only FRED requires registration; everything else is
keyless.

| Source | Provides | Key |
| --- | --- | :---: |
| [FRED](https://fred.stlouisfed.org/) | US/EZ macro series, Treasury yields, credit spreads, NFCI, recession bands and US release prints | free key |
| [DBnomics](https://db.nomics.world/) | ISM manufacturing + services PMI | — |
| [OECD SDMX](https://sdmx.oecd.org/) | Composite leading indicators (US, G4E) | — |
| [CFTC](https://publicreporting.cftc.gov/) | Commitments of Traders positioning | — |
| [CBOE](https://www.cboe.com/) | Daily total + equity put/call ratios | — |
| [AAII](https://www.aaii.com/sentimentsurvey) | Bull-bear sentiment spread (legacy `.xls`) | — |
| [Yahoo Finance](https://finance.yahoo.com/) | Equity index closes and ratio series | — |
| [ECB Data Portal](https://data.ecb.europa.eu/) | Euro-area AAA yield curve (3M) | — |
| [Bundesbank](https://www.bundesbank.de/) | German 10Y benchmark | — |
| ForexFactory mirror | Macro release calendar (times, consensus, previous) | — |
| [Eurostat](https://ec.europa.eu/eurostat) | Euro-area HICP, unemployment and GDP prints | — |
| FT, CNBC, MarketWatch, ECB, Fed | Headlines, via public RSS | — |
| [Morpho](https://morpho.org/) | Morpho Blue markets, Midnight fixed-term book | — |
| [Pendle](https://www.pendle.finance/) | Implied APY and expiry | — |
| [Binance](https://www.binance.com/) | BTC perpetual funding rate | — |
| [DefiLlama](https://defillama.com/) | APY history backfill | — |
| [Zyfai](https://zyf.ai/) | USDC opportunity tiers | — |
| Public RPCs (Base, Ethereum, Arbitrum) | Aave reserve data, read-only `eth_call` | — |

### Data sources and polite use

"Free" here means *free of charge and free of API keys*. It does **not** mean
*licensed for redistribution or commercial use*. The rules the collector holds
itself to:

- **Never impersonate a browser.** Every request goes out as
  `raddar-gold/0.1 (+https://github.com/dansya-arsana/raddar-gold)` — honest, and
  contactable if an operator wants to reach us. No fetcher sends a fake
  Chrome User-Agent, and none should.
- **Never defeat a bot check.** If a source puts its data behind a CAPTCHA or
  a proof-of-work challenge, that is a clear "no" and the source is dropped,
  not worked around. Stooq was removed for exactly this reason.
- **Never fetch a path `robots.txt` disallows.** This is why there is no UK row
  in the bond matrix: the only keyless daily gilt source is the Bank of England
  IADB CSV export, whose path BoE disallows. A row we cannot source politely is
  a row we do without.
- **Every source keeps its own terms.** FRED, OECD, CFTC, ECB, Bundesbank and
  DefiLlama publish open-data terms. Yahoo Finance does not offer a documented
  free API — the collector reads the same public endpoint a browser does, at low
  volume, identifying itself. That is tolerated; it is not a licence.
- **Don't turn this into a public service.** Cadences in `config.yaml` are
  tuned for one instance. Pointing many users at these upstreams through a
  hosted deployment is exactly the abuse the terms exist to prevent.
- **Headlines are titles and links only**, straight from public RSS. No article
  text is stored or served.

## Configuration

Everything is declarative in [`config.yaml`](config.yaml) — no code changes to
add or drop a series:

- `cadences` — seconds between runs, per fetcher
- `indexes`, `fx`, `bonds`, `cb_rates` — instruments and their source IDs
- `sectors` — groups of sector instruments for the SECTORS tab, each a
  `title`, an optional `note` and `rows` like `indexes`
- `series`, `cycle_series` — chart series; exactly one source key each, with an
  optional `transform` (`yoy`, `diff`, `pct_prev`) and `valid_range` guard
- `cycle_tabs` — pure layout; rows reference `cycle_series` ids
- `feeds` — RSS bundle; a dead feed is skipped silently

## Development

```bash
make test    # unit suite, no network (28 test files, 188 tests, HTTP fully faked)
make run     # docker compose up --build
make smoke   # live end-to-end check against a running stack
```

The unit suite never touches the network — fetchers take an injected
`get_text`/`get_bytes`, and tests feed them recorded fixtures from
`collector/tests/fixtures/`. `make smoke` is the only thing that hits real
upstreams, and it is not part of the suite.

## Architecture

```
collector/                 FastAPI + APScheduler, Python 3.12
  src/collector/
    main.py                wiring: config -> store -> jobs -> app
    scheduler.py           per-fetcher cadences
    fetchers/              one module per upstream, pure + injected HTTP
    store.py               SQLite: time series + JSON docs
    panels.py              store -> dashboard JSON
    api.py                 /api/dashboard, /api/series, /healthz
ui/                        static, no build step: ES modules + uPlot, nginx
config.yaml                every instrument, series, tab and cadence
```

Design notes:

- **Fetchers are pure.** HTTP arrives as an injected callable, which is why the
  suite runs offline.
- **Stale beats gone.** A source that fails this run keeps its last-known
  value, with an old timestamp marking it stale, rather than blanking the panel.
- **Fallback chains are per-instrument.** One dead symbol never kills a run.
- **No frontend build.** Plain ES modules and a vendored copy of
  [uPlot](https://github.com/leeoniya/uPlot); edit and reload.

## Credits and license

Raddar Gold's collector began as a fork of [os-bloom](https://github.com/cleyfe/os-bloom) by cleyfe (MIT), a self-hosted
macro terminal on free data. Its fetchers, scheduler and store come from there; the gold work, the deployment and the
terminal on top are Raddar's. MIT licensed: see [LICENSE](LICENSE), which keeps the original copyright notice.

Data: FRED (St. Louis Fed), CFTC, Yahoo Finance, ECB, Eurostat, OECD, DBnomics, AAII, Cboe. Each source's terms apply.
Market data in Raddar Gold is for information only and is not investment advice.
