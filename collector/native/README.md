# Gold Terminal read API

An isolated Rust reader for the collector's existing SQLite schema. The Python
collector still owns migrations, scheduled fetches, validation and writes.
The reader does not start collectors or change the default service.

Run these commands from `collector/native` with the collector test environment
installed. The HTTP comparison uses two disposable snapshots, first empty,
then populated. It uses loopback and no upstream market feeds.

```sh
cargo build --locked
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
../.venv/bin/python parity.py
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
to discard the reader. The Python service needs no changes.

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
- Python still supplies upstream HTTP fetchers, API authorization, source
  fallback logic and normalization for other raw formats. This fixture
  worker does not switch or disable any live sources. Its per-job rollback
  differs from Python's incremental writes on partial failure.
