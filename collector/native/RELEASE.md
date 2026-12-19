# Gold Terminal coordinated release

This package contains the backend only. Keep the UI, proxy routes and on-demand
Jev behavior unchanged. Stage with the matching Radar release. Never switch
one component ahead of the rest. Require Linux rehearsal before promotion.

1. Check the external SHA-256 against the release record before extracting to
   a new directory. On Linux x86_64 with glibc 2.35 or newer, run
   `sha256sum -c SHA256SUMS` inside it, then `python3 smoke.py` as the
   service user. This uses a disposable DB and loopback. Do not continue
   on failure. Preserve old binaries, service definitions, config and routes.
2. Use one local filesystem and one absolute canonical DB path. Reserve write
   access to the service user. No hard links, URI paths, network filesystems,
   lock file removal, DB replacement while open or separate container mounts
   for the lock. Both native writers and the updated POSIX Python build()
   hold DB.collector.lock with nonblocking flock until exit. Older Python
   versions do not participate. Configure mutual exclusion and ordering
   between the old unit and the new pair in the supervisor. Disable automatic
   restart of the old unit during the switch. Rate-limit native restarts
   because paid fallback cache is process-local.
3. In the common maintenance window, drain traffic. Stop Python and verify
   no scheduler or old DB connection remains. Take a SQLite online backup
   using sqlite3 .backup to a fresh path. Run PRAGMA integrity_check on the
   backup and require a single ok. Keep that backup immutable. Use .backup
   again to create a separate candidate from it. Keep original DB untouched.
   Compare counts in docs, series_points and fetcher_status before and after
   `./gold-collector CONFIG CANDIDATE --migrate`. Abort on any mismatch.
4. Start `./gold-reader CONFIG CANDIDATE PORT` on the vacated loopback port 8840.
   Record UTC epoch seconds immediately before starting one supervised
   `./gold-collector CONFIG CANDIDATE --watch`. Set TZ=UTC. Give only
   the worker the existing approved FRED credential and optional ZAPI
   settings. Omit ZAPI_API_KEY to disable paid fallback. Never pass secrets
   on the command line. Keep traffic drained while warming up.
5. Run `python3 ready.py PORT START_EPOCH` against the shipped job set.
   Require exit zero after the first complete run. An empty or old health
   response is insufficient. Check individual symbol dates against market
   sessions and prior results because partial success may retain stale quotes.
   Check the integrated Radar proxy, charts and remaining release gates.
   If any fail or the maintenance window expires, roll back. Otherwise
   activate the whole release and routes together. Monitor errors, quota,
   DB growth and advancing job timestamps against config cadences.

## Rollback

Drain traffic and disable native automatic restarts. Stop both native roles,
verify exit and preserve the candidate with its SQLite sidecars for diagnosis.
Restore the previous coordinated release, routes, environment and original DB
path. If the original fails integrity_check, restore the verified backup with
.backup to another fresh path and select that path explicitly. Never mix
WAL/SHM files between copies. Start only the old Python service. Confirm
fresh jobs, dashboard, SPX, recession history and proxy access before reopening.
Candidate-only observations are absent after rollback. Keep the candidate
for reconciliation. Do not run a second writer for backfill.

## Radar unit mapping for the combined release

These are supervisor instructions for the authorized release window only.
The service commands above describe the units. Do not also launch them by hand.
Do not run the legacy Radar deploy.sh terminal action. It installs Python,
rewrites terminal.env and re-enables radar-terminal.service.

- Check the extracted archive with `python3 unit_switch.py` in isolation.
  This substitutes a mock source and a legacy health responder on a temporary
  port, checks the new unit arguments and rejects a second writer. It never
  starts systemd. Use `systemd-analyze verify units/*.service` after staging
  the executable paths. Keep a copy of the old unit and its enablement state.
- Use a versioned extraction outside the legacy tree with a stable link at
  /opt/radar-terminal/native. Keep the old Python environment and config.
  Compare the shipped config.yaml to /opt/radar-terminal/config.yaml before
  switching. Resolve any local overrides explicitly and repeat contract tests.
  Both units use /opt/radar-terminal/native/config.yaml and explicit arguments,
  ignoring DB_PATH, CONFIG_PATH, BIND_HOST and BIND_PORT. Only the collector
  loads /etc/radar/terminal.env. Check its availability without logging secrets.
- While drained, disable and stop radar-terminal.service. Confirm no independent
  Python scheduler remains and port 8840 is free. Keep the original
  /var/lib/radar-terminal/bloom.db. Use /var/lib/radar-terminal/native.db for
  the fresh candidate, owned by radar with writable parent for SQLite and
  the lock. Archive any prior candidate separately before reuse. Run migration
  as radar. The two DB paths have different locks, so ordering is essential.
- Install both units from units/ into /etc/systemd/system and reload the manager.
  Start radar-gold-reader.service, record epoch seconds, then start
  radar-gold-collector.service. Confirm both active and the legacy unit inactive.
  Use `python3 ready.py 8840 START_EPOCH` with the recorded time, repeating
  from the latest worker start on any restart. Verify recent 1y observations
  separately. The gate checks current mandatory observations and nonempty max histories.
- Leave RADAR_TERMINAL_COLLECTOR unset or exactly http://127.0.0.1:8840
  without a trailing slash. The Rust provider accepts a numeric loopback port.
  Check the authorized Radar route /api/terminal/series?id=DXY&range=5y
  and /api/terminal/feed through Radar before reopening. Radar defaults to
  5y and sends an explicit range. Gold defaults to 10y when queried directly.
  Radar owns feed assembly, authentication and UI. Its Rust archive route
  must independently supply any required macro tiles and tabs. Gold readiness
  cannot validate these. Never expose the raw loopback reader via Caddy.
- Enable both new units only after all gates pass. For rollback, stop and
  disable both, verify 8840 is free, restore the previous Radar release and
  restore radar-terminal.service to its previous enablement and active state.
  Confirm it uses the original DB. Keep the native pair disabled.

## Partial Cycle availability

Only aaii-spread and cot-{gold,silver,usd,gbp,crude,vix} are optional.
A failed download, missing point, future date or excessive age clears the
summary values. Check status=limited and observed_on on those dashboard rows.
Historical points remain available for charts. The cycle job timestamp records
a poll, never the observation date. AAII allows 7 calendar days and COT 4.
Health and ready.py check six mandatory daily series and the actual DXY
quote timestamp against UTC (4 calendar days maximum, no future dates).
Retain the independent account, news and release gates.

ZAPI_CFTC=1 opts in to the Legacy futures-only fallback on a failed, empty
or old CFTC result. It requests the last 730 days, up to 1000 positions per
contract on page 1. Existing older history remains available locally.
Each of six codes has an in-memory six-hour cooldown including failures.
Restarts clear it. Default is off. Python rollback does not call this fallback.
