# Gold Terminal native backend

The UI is unchanged. Both POSIX schedulers now share an advisory lock. The Rust worker and reader use
the same config and SQLite file. Neither requires a Python runtime.

## Integration for the coordinated cutover

Use the same absolute CONFIG and DB arguments for both programs. Resolve
CONFIG_PATH and DB_PATH explicitly in the supervisor. Use a consistent SQLite
backup and rehearse on a disposable copy. These are separate process roles.

- `gold-collector CONFIG DB --migrate` creates the three Store tables if
  missing and checks the expected columns and upsert keys in one transaction.
  Existing Python tables have no version marker. Their rows stay in place.
  An incompatible schema fails startup. This does not repair corruption.
- `gold-collector CONFIG DB --watch` also runs initialization, then starts
  network collection immediately. Run exactly one writer, with the previous
  Python scheduler stopped. Each job has its own thread and SQLite connection.
  Missed ticks coalesce with 30 seconds of grace. Calendar and actuals share
  a lock to protect the history merge. A failed series does not undo successful
  series. Quotes reserve the write lock before reading previous quotes.
- `gold-reader CONFIG DB PORT` serves the existing GET contract on loopback.
  Point the existing proxy at PORT. Keep static file serving in the existing
  UI host. No SERVE_UI development server or generated OpenAPI route is included.
  Check all expected job names and timestamps alongside /healthz. An empty
  status table can report ok before startup finishes. Check the eleven panels,
  series and recession bands. Roll back by stopping the native pair and
  resuming the original service on the compatible database or its backup.

In standalone mode only the worker needs FRED_API_KEY. Radar instead
injects keys in its restricted socket gateway. See RELEASE.md for optional
Cycle availability, freshness and the default-off ZAPI_CFTC switch. Yahoo runs first. ZAPI_API_KEY enables
fallback only for ZAPI_YAHOO_SYMBOLS (default DX-Y.NYB,GC=F,SI=F). Empty
allowlist disables fallback. Positive ZAPI_YAHOO_TTL defaults to 900 seconds
per symbol and range in memory. Restarts clear the cache. Failed paid attempts
also consume the cooldown, a stricter rule than Python. Credentialed requests
reject redirects. HTTP errors omit URLs. There is no Jev integration or AI
timer in this repo. Keep Jev on demand in the calling application.

## Offline checks and release builds

Run these commands from `collector/native` with the collector test environment
installed. The HTTP comparison uses two disposable snapshots, first empty,
then populated. It uses loopback and no upstream market feeds.

```sh
cargo build --locked
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
../.venv/bin/python parity.py
../.venv/bin/python ingest_parity.py
../.venv/bin/python live_parity.py
cargo build --release --locked
cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.35
```

For manual evaluation with a test database initialized by the Python Store,
pass the config file, database file and optionally the port (default 8787).
The database path is mandatory. This command ignores DB_PATH and the YAML
database path.

```sh
cargo run --locked -- ../../config.yaml /path/to/fixture.db 8787
```

The server binds to 127.0.0.1. As in the collector, CORS allows all origins
for GET. Use only non-sensitive fixture data. Each request opens a read-only
SQLite connection and reads a single transaction snapshot. Stop the process
to discard the reader. Use the updated Python entry point for mutual exclusion.

- GET /api/dashboard returns all eleven panels.
- GET /api/series/{id} accepts range=1y, 5y, 10y (default) or max.
- GET /api/recessions returns USREC intervals.
- GET /healthz returns fetcher statuses.

The parity script compares successful JSON bodies except the generated
dashboard timestamp. It compares both status and body for 404 and 422. Timestamp parsing expects RFC 3339 for
calendar entries. The sample checks do not establish production concurrency,
database contention, coverage of every malformed input or performance.

## Offline ingestion

Run `../.venv/bin/python ingest_parity.py` after building both binaries.
The replay command creates a new database, refuses existing files and never
contacts providers. For example, save this synthetic input as fixture.json.

```json
{
  "news": {"source": "fixture", "docs": {"news": {"items": []}}},
  "cycle": {"source": "cycle", "points": {"cycle:usrec": [["2026-01-01", 0]]}},
  "macro_history": {"source": "fred", "points": {
    "macro:us-cpi-yoy": {"observations": [{"date": "2026-01-01", "value": "100"}]}
  }}
}
```

```sh
cargo run --locked --bin gold-ingest -- ../../config.yaml new.db fixture.json
```

Add `--watch` to reread the file and replay supplied jobs at configured
intervals. All fourteen job names are available with the repository config.
The single worker runs jobs immediately on startup, coalesces missed runs
and skips runs over 30 seconds late. Omitted jobs never write. A malformed
file aborts the replay. Within a valid file a failed job rolls back its own
batch, records the failure and allows other jobs to continue.

- Normalized documents and dated points use collector storage keys. The
  parser accepts FRED observations, ISO date/value arrays and objects with
  a yahoo_ratio pair of Yahoo chart responses.
- The equity, fx and sectors jobs also accept a yahoo object keyed by
  display symbol with Yahoo chart response bodies. Unavailable symbols
  retain the prior quote on partial success.

## Coverage and limitations

live_parity.py serves local responses for all fourteen jobs, compares stored
documents, source names and points against the Python scheduler callbacks,
then compares the readers on the same database for all populated chart IDs
and four ranges. It also checks migration rollback, idle release polling,
stale data, recovery, quota and concurrent startup. Use only disposable DBs
with --mock PORT [JOBS...] or --mock-parallel PORT. Both modes write to DB,
route upstream requests to loopback with dummy credentials, disable proxies
and redirects and exit after one pass.

Generated storage timestamps and actual_at are excluded from cross-writer
comparisons. Midnight values tolerate 0.001 absolute difference for elapsed
time. Live provider schemas, credentials, quotas, TLS, prolonged contention,
Linux runtime and production integration remain unverified. Error messages
are shorter. RSS parsing and malformed payload handling may differ, especially
dates without offsets. The worker caps decoded responses at 32 MiB. Use UTC
for comparison with the Python CBOE date. Config checks cover the repository
schema and actual rules, not every malformed YAML variant.

## Release checks

See RELEASE.md for the rollout gate. After the above builds, run these
from collector/native with no DB_PATH or CONFIG_PATH overrides.

```sh
../.venv/bin/python smoke.py
../.venv/bin/python recovery.py
env -u FRED_API_KEY -u ZAPI_API_KEY cargo test --locked --test public -- --ignored --nocapture
sh package.sh
```

The optional public test uses the repository calendar, RSS and Yahoo FX
GETs in memory. Each group can pass with partial coverage. Recovery uses
a synthetic Python Store with uncheckpointed WAL changes, SQLite backups,
both lock directions, kill/restart during a blocked mock request, three
parallel startup rounds under dashboard traffic and a restored Python Store.
Both native roles check the original column layout, types, nullability,
primary keys and SQLite quick_check at startup. Extra columns fail closed.
The optional smoke and readiness helpers use Python 3.10+ standard library.
