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
4. Start `./gold-reader CONFIG CANDIDATE PORT` on a spare loopback port.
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
