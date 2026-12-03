# The trial server's disk: deleted databases, their commitlogs, and a plan

## Incident and recovery, 2026-11-13 to 2026-11-18

On 2026-11-13 an agent running a 200-fighter battle trial hit a usage limit about three minutes into the run. Its mind service stopped. The world `verify-minds-flb-b-200-2`, launched by `battle_diag.py` on `slop-trials-stdb`, kept ticking unattended for about three days. SpacetimeDB 2.14.1 retained its old snapshots and commitlog segments. The trial Docker volume reached **466 GB**, filling the host disk. At **12:18 UTC on 2026-11-16**, the server panicked with “No space left on device.” The reference container subsequently crash-looped 3,263 times on the full disk.

On 2026-11-18 the owner's agent recovered space manually, reducing the trial volume from **466 GB to 87 GB**. It retained all 496 replicas during the trim, each replica's latest complete snapshot and its covering commitlog segment. It removed older snapshots, older segments and the Wasmtime cache. The B2 replica had a cut-off last segment and was corrupt. The coordinator deleted it.

**Commitlog call history before the latest snapshot is gone from every trial replica on that server.** The 2026-11-12 archive at `~/slop-evidence/commitlogs-20261112/` preserves 497 earlier paid and no-model commitlogs. The affected runs whose call history is unavailable from that archive include:

- ew2 (strangers earshot) and fs1w.
- R2-fov and R3 (combat), and alert-r4.
- The fast-lane pilots and A1, B1, C1 and B2 battle runs.
- The 200-fighter profile (`minds-prof200c`) and the 30-minute familiar run (`minds-fam30`).
- The four bi1 hamlets, whose kept snapshots preserve their state.

Run-directory evidence for each is archived under `~/slop-evidence/`, including `r3`, `fs1w`, `trials2b-runs` (ew2), `battle-profile`, `battle-exact-2` and `flb-battle-runs-20261118`. No pending analysis requires the lost call history.

## Retention on the trial server

- **Pause orphaned worlds.** Ordinary verification worlds, including verify-ui, use an inactivity lease. Its default is 600 seconds and `VERIFY_LEASE_SECONDS` sets it at launch. Harness reducer calls, SQL and player commands renew it, along with verify-ui actions and its driver. The original parent-PID binding caused short-lived launchers to pause worlds that were still in use. `trials.py run` and `resume` register the batch process itself, which waits for each worker through cleanup. `clean` only pauses and deletes existing worlds. `battle_diag.py` passes its own supervising PID to the shared harness and stays alive through cleanup. For PID-bound runs, 120 seconds without the supervisor or a registered mind triggers a pause. Detached helpers and samplers do not own the guard. Both modes check the database identity and world epoch, call the existing admin `set_paused` reducer, and confirm the paused flag through SQL. If the server is temporarily unavailable, the guard retries. See `world-guard.log` in the run directory. Successful cleanup releases the guard.
- **Archive before logical deletion.** `trials.py run` and `battle_diag.py` stop their processes and preserve their run-directory evidence as part of cleanup. The cleanup pauses the world and confirms the pause, identifies the replica from its module log, streams its `clog/` to a `.tar.zst` under `~/slop-evidence/` and runs `zstd -t` and writes a SHA-256 sidecar. Only after archive success does it delete the database by identity and check that the name is gone. Explicitly kept trial worlds are paused and archived. If archive or cleanup fails, inspect the run's logs and retry the archive before manually deleting the world. A killed driver leaves a paused orphan for that recovery. Plain verification scratch cleanup preserves run-directory evidence and deletes the database without a commitlog archive unless launched with `--archive-commitlog`. The older `trials.py clean` batch command also omits the automatic archive, so archive any remaining trial before using it.
- **Measure hourly.** The coordinator's alarm timer can invoke `living/tools/trial_volume_size.sh`. It emits one decimal GB value on stdout and exits nonzero on error. It measures allocated blocks in the existing `slop-trials-stdb` volume via a network-disabled SpacetimeDB 2.14.1 image with a read-only mount. Alert on the configured volume budget and monitor host free space separately. The timer and thresholds are configured on the host. An hour is too long during a battle: a 216-viewer battle keeps about 12 GB an hour on the volume and writes up to about 9 MB/s of raw log before compression ([BATTLE_DISK.md](BATTLE_DISK.md)). Between two readings the floor below is what stops a run.
- **The disk floor during a run** (since `vol-interval`, 2026-11-21). Every guarded world's orphan guard (`living/tools/world_guard.py`: verification, battle and trial worlds alike) reads the host's free space every 5 s and pauses its world at once when it is under the floor.
  - **The reading:** `statvfs` on `SLOP_GUARD_DISK_PATH`, by default the home directory, where rootless podman keeps its volumes. It costs no subprocess and no server call; only a pause touches the server (the singleton `world` read, the admin `set_paused` write and a read-back, as for an orphan).
  - **The floor:** `SLOP_GUARD_FREE_FLOOR_GB`, 15 GB by default; `0` turns the check off. The value is read when the run arms its guard. 15 GB is about 25 minutes of a 216-viewer battle's raw log, far beyond one 5 s interval (about 50 MB), and leaves room for cleanup's commitlog archive.
  - **Then:** the guard logs `PAUSING: free space … under the floor` and `PAUSED AND VERIFIED by SQL (disk floor)` in `world-guard.log`, writes `world-guard-disk.json` in the run directory (time, free space, floor, path, database), and goes on guarding. A world unpaused while the disk is still low is paused again. The guard never unpauses: a run paused by the floor is not a valid measurement, and its cleanup (archive, then delete) proceeds as usual once space is made.
  - **Where it does not see:** the disk of Docker Desktop's VM on macOS (the host's free space only; `disk_clean.py` reports the VM's), and a server whose volume is on another filesystem unless `SLOP_GUARD_DISK_PATH` names it.
  - **The selftest:** `python3 living/tools/verify_lease_selftest.py` (no server: a fake world over HTTP) covers the pause under the floor, the marker, the pause again after an unpause, and the floor at 0.

### Scheduled replica reclaim

Run `python3 living/tools/trial_reclaim.py --dry-run` to write the per-directory JSON and readable listing under `~/slop-evidence/reclaim-dryrun-<UTC date>.{json,txt}` and append the totals to `~/slop-mq/reclaim.log`. The inventory uses a read-only copy and can show a plan when the quiet-window gates are closed. Its **BLOCKED** lines mean an apply would refuse. The pause check reads the singleton `world` row once per hosted database per check. There are no subscriptions or reducer calls in the inventory. The initial deployment is dry-run only pending GC review.

The checked-in [user timer](../living/deploy/systemd/slop-trial-reclaim.timer) wakes its [oneshot service](../living/deploy/systemd/slop-trial-reclaim.service) hourly at :20 local time. The service attempts reclaim at 04:20 or when the latest reading in `~/slop-mq/trial-volume.log` exceeds 140 GB and is no more than 90 minutes old. Point the service working directory at the coordinator's checkout before installing it. The timer waits for the next hourly activation after a missed window. [systemd timer scheduling](https://www.freedesktop.org/software/systemd/man/latest/systemd.timer.html).

Scheduled reclaim takes the nonblocking `battle.lock`, queue and drainer locks, and exclusive trial activity lock for the full run. It logs and skips if a lock is held, a merge or trial driver is active on the trial server (below), the queue is nonempty without `HOLD`, a hosted world cannot be confirmed paused, or the one-minute load exceeds 2.0. It checks load again before the stop. Trial, battle and scene drivers use the corresponding shared activity lock. Keep direct Docker and database administration outside the maintenance window.

**Which processes block.** `blockers()` in `trial_reclaim.py` reads `/proc` before the inventory and again before the stop. Runs on private SpacetimeDB servers do not block. A process blocks when:

- it is the merge queue (`drain.sh`, `merge2.sh`), which runs the scene gate on the trial server. These always block;
- it holds `~/slop-mq/trial-activity.lock`, shared or exclusive. This covers any process: a granted entry in `/proc/locks`, or an open file on the lock while another process holds it, such as the child of `flock -s`. The reclaim's own lock and the waiters behind it do not count;
- it is `verify.py`, `battle_diag.py`, `scene_gate.py` or `trials.py` and targets the trial server. Its arguments or environment (`/proc/<pid>/environ`) name `slop-trials-stdb`, `127.0.0.1:3320` (or `localhost`, `0.0.0.0`, `[::1]`), or a `TRIALS_STDB_*` value `slop-trials-stdb` or `3320`. The tool's default counts when the variable is unset:

  | Tool | Server variables | Default |
  |---|---|---|
  | `scene_gate.py` | `--stdb-container`/`--stdb-url`, else `LIVING_GATE_STDB_CONTAINER`/`LIVING_GATE_STDB_URL` | trial server: blocks unless both are overridden |
  | `trials.py` | `TRIALS_STDB_CONTAINER`, `TRIALS_STDB_PORT` | trial server: blocks unless both are overridden |
  | `verify.py`, `battle_diag.py` | `LIVING_STDB_CONTAINER`, `LIVING_STDB_URL` | the shared server on 3300: does not block |

- one of those four tools, or any of its descendants, has an established TCP connection to `127.0.0.1:3320`. The check reads `/proc/net/tcp{,6}` and maps socket inodes through `/proc/<pid>/fd`;
- one of those four tools has an environment that cannot be read, for example a process of another user.

`python3 living/tools/trial_reclaim_selftest.py` covers these cases against a fake `/proc` without touching real processes.

The service creates `~/slop-mq/HOLD` if needed, stops `slop-timer-check.timer` before `slop-disk-clean.timer`, and confirms both timers and the disk-clean service are inactive. On success or failure it starts `slop-disk-clean.service`, restarts both timers, checks their NEXT activations, and removes only the HOLD it created. If a timer cannot be verified, the service retains its HOLD and logs the failure. Scheduled reclaim only removes independently classified verification scratch, fake, or no-model replicas. It archives each eligible commitlog before removal and holds paid and uncertain replicas even when their archives exist. A successful run confirms the kept worlds remain paused and runs the scratch publish, SQL, pause, archive and delete smoke. It logs measured volume GB freed and skips to both `~/slop-mq/disk-alarm.log` and syslog. [systemctl timer inspection](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html) · [SpacetimeDB database HTTP API](https://spacetimedb.com/docs/http/database/).

The Spark never-touch list includes `~/slop-evidence/reclaim-archives-20261119/` and every `~/slop-evidence/commitlogs-*` tree. Cleanup and reclaim tools must never remove these archives. Reclaim refuses any removal path under `~/slop-evidence` and accepts only individual numeric replica directories on the stopped trial volume. The Spark disk cleaner also protects the evidence root through `~/.config/slop-disk/protect.txt`.

The first reclaim uses `--reviewed-inventory ~/slop-evidence/reclaim-dryrun-20261119-2.json` after the coordinator's **reclaim go**. Its selection covers the original deletion classes and the 53 subsequently archived no-model replicas. After restart, confirm all four bi1 hamlets are paused by SQL and run a scratch merge-gate reachability check. Report the measured space freed.

Only after those checks pass and the coordinator says **reclaim go 2**, use `--reviewed-inventory ~/slop-evidence/reclaim-dryrun-20261119-paid-selection.json`. This separate selection contains only the 35 paid and 18 uncertain replicas with exact-compare archives. The tool re-inventories offline and rechecks each archive before deleting a replica. Keep the archive files, report the space freed by this run separately, and leave scheduling disabled until the coordinator approves it.

The 2.14.1 standalone control DB is sled 0.34.7. The `database` and `database_by_identity` indexes give the hosted database IDs and identities. The `replica` tree gives the exact replica ID and its database ID. The server resolves module log storage by replica ID. On database deletion it removes the database rows and replica rows while leaving the replica files. Therefore a missing live row alone does not qualify a directory for deletion. [Control DB reads and layout](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/standalone/src/control_db.rs#L338-L475), [database deletion transaction](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/standalone/src/control_db/environment.rs#L256-L278), [standalone lookup and deletion](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/standalone/src/lib.rs#L394-L408), [replica deletion](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/standalone/src/lib.rs#L656-L686).

**First-pass copy failure, 2026-11-19.** The volume mount was correct. Mounting the trial volume at `/v` makes its data root `/v/.local/share/spacetime/data`, the offline counterpart of `/home/spacetime/.local/share/spacetime/data`. The file listing found `control-db`, but the offline `docker run` lacked `-i`, so the NUL-delimited file list never reached `tar -T -`. Tar produced an empty archive. The reader then opened an empty private directory and reported a missing tree. The 2.14.1 standalone opens persistent sled at the control directory and reads the named `database` and `replica` trees from it. The fixed copy keeps stdin attached and requires nonempty sled `conf` and `db` files before opening it. [2.14.1 control DB open](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/standalone/src/control_db.rs#L69-L77), [tree reads](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/standalone/src/control_db.rs#L338-L420), [Docker stdin](https://docs.docker.com/reference/cli/docker/container/run/#interactive).

For a retired directory, the tool requires checksum-verified snapshot manifests that agree on the embedded replica ID and database identity. The tool joins the identity to the control DB's reverse DNS and keeps missing, corrupt, conflicting, or unnamed mappings. It protects every current database and replica, every directory belonging to a live identity including older incarnations, and `verify-trial-bi1-hamlet-*`. Repeat `--keep NAME_OR_GLOB` to protect more names. [Snapshot metadata layout](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/snapshot/src/lib.rs#L330-L358), [snapshot hash checks](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/snapshot/src/lib.rs#L495-L541), [reverse DNS](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/standalone/src/control_db.rs#L104-L121), [SQL and database management](https://spacetimedb.com/docs/http/database/).

For archived runs the tool checks matching manifest or archive records, SHA-256, zstd integrity, and the exact commitlog file checksums against the replica. It uses the prior archival manifest for paid, no-model, fake, and verification classifications where the replica and authoritative database name agree. Dedicated no-model verification prefixes are classed as verification scratch. A named paid or unknown replica without a verified archive stays as `needs archive`. An eligible known no-model, fake or verification replica may be marked `delete-after-archive`. Apply creates its commitlog archive before the stop and verifies the archived bytes again offline before deletion. Neither the mapping nor the decisions use log timestamps.

Apply sends SIGINT to the trial server's PID 1 and requires exit 0. It reads the control directory again from the stopped volume and requires the same inventory, then revalidates each eligible replica and its archive before removing that directory. It restarts the same container, reapplies `docker exec -u 1000 slop-trials-stdb prlimit --pid 1 --nofile=65536:524288`, and confirms the kept worlds are paused. The JSON records actual removals and the log records the path, eligibility, and pre-removal allocated bytes for each. The underlying standalone volume retains physical files after logical deletion. [Standalone data directory](https://spacetimedb.com/docs/cli-reference/standalone-config/).

### Offline snapshot and commitlog pruning

The official CLI and standalone configuration expose no supported snapshot or commitlog retention command or size cap. Segment size controls rotation. The documented commitlog stores segment start offsets in filenames. SpacetimeDB 2.14.1 can compress older snapshots, but its recovery code requires a readable snapshot connected to the retained log when the first offset is above zero. Deleting a database drops it from the control database and releases the running module, while replica files remain on disk. [CLI reference](https://spacetimedb.com/docs/reference/cli-reference/), [standalone configuration](https://spacetimedb.com/docs/cli-reference/standalone-config/), [commitlog format](https://spacetimedb.com/docs/reference/internals/commitlog/), [2.14.1 snapshot worker](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/engine/src/snapshot.rs), [2.14.1 snapshot repository](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/snapshot/src/lib.rs), [2.14.1 recovery](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/engine/src/relational_db.rs#L652-L743), [2.14.1 standalone database lifecycle](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/standalone/src/lib.rs).

Manual pruning is a maintenance-window recovery operation for this pinned release. It was measured on an hour-long 216-viewer battle world, in place, with `living/tools/clog_prune_trial.py --in-place --archive`: stop 0.3 s, archive 46 s, prune 1.7 s, recovery 9.7 s, 6.9 GB down to 1.06 GB ([BATTLE_DISK.md](BATTLE_DISK.md#offline-prune-at-a-maintenance-window-measured)). 2.14.1 also snapshots at each segment rotation and compresses older segments in place at about 0.34 of raw.

1. Finish active trials, confirm pause for kept worlds, stop the standalone server cleanly and confirm it has exited. Map databases to replicas before stopping. Take a cold backup of the volume including control metadata, module bytes, snapshots and commitlogs. Preserve full call history off-volume and verify archive checksums and `zstd -t` before making changes.
2. Validate the latest complete snapshot per retained replica and identify its transaction offset. Keep the snapshot with all objects it references. Keep the commitlog segment covering that offset and **every newer segment** with corresponding indexes. Verify offset continuity and the durable end of the log. If a usable covering segment or snapshot cannot be established, retain the replica unchanged and investigate. Leave unidentified replicas intact.
3. On a copy, remove only snapshots older than the validated snapshot and log segments wholly before the covering segment. Test recovery with the pinned server on a separate volume and check the expected database identity, paused state and representative rows. Only apply the validated plan to the stopped trial server with the cold backup available for rollback. If recovery reports a corrupt or incomplete tail, restore from the backup or retain the replica for separate recovery.

The guard uses the official database HTTP reducer and SQL routes. The normal path polls process state locally. After the grace period the server performs a singleton `world` read and, if needed, a single admin pause write followed by read-back. It adds no subscriptions or authority tables. [SpacetimeDB database HTTP API](https://spacetimedb.com/docs/http/database/), [2.14.1 HTTP routes](https://github.com/clockworklabs/SpacetimeDB/blob/v2.14.1/crates/client-api/src/routes/database.rs).

The retention self-test is `python3 living/tools/trials_retention_selftest.py /tmp/retention.RUN --port PORT`. Start a dedicated `slop-retention-stdb` container from the 2.14.1 image, bind `PORT` on loopback, log its CLI in with `spacetime login --server-issued-login local`, and copy a compiled living authority to `/tmp/retention.wasm` in that container. The default test uses the production grace for driver loss and a shorter grace for mind loss. It preserves archives and logs in the supplied directory.

The following sections record the 2026-11-12 investigation and its proposed procedure.

## What is on disk (read 2026-11-12, `slop-trials-stdb`, SpacetimeDB 2.14.1)

| Part | Size |
|---|---:|
| Data directory `/home/spacetime/.local/share/spacetime/data` | **262 GB** |
| `replicas/` (1,771 directories) | 243.6 GB |
| `cache/` (wasmtime's compiled modules; regenerated on demand) | 11 GB |
| `program-bytes/` (229 module binaries, by hash) | 7.0 GB |
| `logs/` | 1.1 GB |
| `control-db/` | 3.1 MB |

The host disk is 93% full: 67 GB free of 917 GB.

**Live databases: 6, all listed.** `spacetime list` and `GET /v1/identity/<owner>/databases` agree. The owner is the container CLI's identity `c200cb3b…`, which also publishes every trial database. Each live database was mapped to its replica directory by its module log:

| Database | Replica | Size | State |
|---|---|---:|---|
| `verify-trial-bi1-hamlet-default-r1` | 4002239 | 407 MB | paused (kept evidence) |
| `verify-trial-bi1-hamlet-spaced-default-r1` | 4002245 | 1.0 GB | paused (kept evidence) |
| `verify-trial-bi1-hamlet-provided-default-r1` | 4002247 | 1.0 GB | paused (kept evidence) |
| `verify-trial-bi1-hamlet-longing-default-r1` | 4002249 | 969 MB | paused (kept evidence) |
| `verify-core-mainbs-192010` | 6001371 | 66 MB | ticking (another session's scratch) |
| `verify-minds-way6-11121809-speech` | 6001373 | – | ticking (another session's scratch) |

- **b3f is no longer hosted.** Its name answers 404, and its last action was `set_paused`.
- **The other 1,766 directories (240.2 GB) are deleted databases.** Their replica directories stayed on disk.

## Why deleted databases stay on disk

- **Known in SpacetimeDB's own source, with no supported cleanup.** At tag `v2.14.1`, `crates/standalone/src/lib.rs`:
  - `delete_database` drops the control-DB rows and calls `delete_replica`;
  - `on_delete_replica` says, verbatim: "This will just drop them from memory, but will not remove them from disk. We need some kind of database lifecycle manager long term." It then exits the module host.
- **The docs.** The [databases page](https://spacetimedb.com/docs/databases) (labelled 2.0.0) says only "Deleting a database is permanent and cannot be undone. All data will be lost."
  - The [CLI reference](https://spacetimedb.com/docs/cli-reference) has no garbage-collection or prune command.
  - The [standalone config](https://spacetimedb.com/docs/cli-reference/standalone-config) has no cleanup option.
  - The only bulk command, `spacetime server clear`, deletes all local databases.
- **No GitHub issue** about it was found (searched 2026-11-12, without login).
- **Republishing adds more.** Every `publish --delete-data` to an existing name also leaves the old replica (`living/tools/reclaim_disk.sh`'s header). Our runs publish once per instance, but verify scenes republish.

**Why the list looked empty: a database name of 64 characters or more breaks it.** Tested on a scratch fake run, 2026-11-12.
- **The reproduction.** SpacetimeDB 2.14.1 publishes a database named `verify-trial-trtestlong…-wolves-default-r1` (68 characters), and lookup by that name answers 200. But `GET /v1/database/<identity>/names` then answers 500: "Domain name parts must be shorter than 64 characters".
- **Its effect.** `spacetime list` fails as a whole ("Error: … 500 Internal Server Error") and lists nothing for any database, while such a database exists.
- **fs1e is exactly this.** Its database was named `verify-trial-fs1e-strangers-2b-c-strangers-first-sight-hf-earshot-r1`, 68 characters. While it lived (17:55–18:16), every consumer of the list saw no databases: `trials.py clean` and `down`, the tick samplers, `verify.py cleanup` and `speech.py`'s metrics.
- **Otherwise the list was sound.** A deleted database leaves the list at once: each trial run pauses and deletes its own database at its end. The fs1c, fs1f and fs1h samplers saw theirs after the 12:53 restart.

## The 1,766 deleted directories, by kind

Each directory's `db.lock` time is its database's publish time. It was matched to a trial instance's `actions.log` "published …" line (within 40 s), or to a verify run's evidence folder (within 120 s). The "verify" and "unknown" rows are time matches, so they are approximate.

| Kind | Directories | Size |
|---|---:|---:|
| **paid** (a trial run with real model tokens in its journals) | 130 | 20.4 GB |
| **no-model** (real runs without model calls: the `instinct` pack and battle batches pkb*, pkc*, pkr*, pk*) | 208 | 39.9 GB |
| fake runs | 82 | 10.3 GB |
| verify scratch (matched to verify runs' times) | 1,254 | 159.7 GB |
| unknown | 92 | 9.9 GB |

### The paid batches: what else holds their record

The run record is the batch folder in its checkout: journals (every model exchange), summaries, samples, the subject's rows and graphs, and in all-minds batches `thoughts_all`/`experiences_all`.

| Batch | Dirs | Size | Archived beyond its checkout |
|---|---:|---:|---|
| r2d | 15 | 3.00 GB | no |
| r2b | 10 | 2.70 GB | no |
| ar2 | 27 | 2.19 GB | no |
| r2e | 9 | 1.87 GB | no |
| gl1 | 6 | 1.81 GB | no |
| ar1 | 30 | 1.80 GB | no |
| st1 | 8 | 1.68 GB | no |
| gr2 | 8 | 1.29 GB | **store** (`batches/spark/gr2`) |
| st2b | 5 | 1.26 GB | **`~/archive/trials/st2b-20261112.tar.gz`** |
| st2 | 3 | 0.89 GB | no |
| bi1 (other than the 4 kept hamlets) | 2 | 0.77 GB | no |
| fs1e, fs1c, fs1h | 2, 1, 1 | 0.41, 0.30, 0.28 GB | **`~/archive/trials/fs1e-…`, `fs1-…`, `fs1h-…`** |
| es1 | 2 | 0.09 GB | no |
| r2c | 1 | 0.04 GB | no |

More directories than instances (r2d 15 for 10 runs, ar1 30) mostly means a republish or a retried start, each leaving a replica.

**What exists only in the commitlog.** A replica's commitlog (`clog/`, about 93% of each directory) holds every committed transaction: each reducer call with its arguments, caller and time, and every row inserted or deleted. The run records keep the model side completely (journals) but the authority side only in part. Only in the commitlog:
- **every resident's installed graphs and routines over time**, with the authority's acceptance or refusal of each `mind_install`, `mind_patch` and `mind_act` (`graphs.jsonl` and `mind_rows.jsonl` hold the subject's only);
- **every body's motion, vitals and inventory** between the samples, for everyone, not just the subject;
- **experiences consumed and deleted** once integrated, in batches without `experiences_all` (the r2 arenas, ar1);
- **the exact order and time of admin, mind and scripted-player calls.** The commitlog reader can export a player's exact reducer calls from it.

The r2 arenas (one minded subject and a scripted fixture) lose the least. The all-minds batches (ar1, ar2, st1, st2, st2b, bi1, fs1, es1, gr2, gl1) lose the most: 62 of 63 residents' authority-side histories are nowhere else.

Decoding a commitlog later needs the module that wrote it. It is in `program-bytes/` by hash, and as the trial `.wasm` in each checkout's `.local/living/trials/wasm/`. Keep one copy per batch beside the commitlog.

## The proposed shape, priced

**Compression (sampled 2026-11-12: 4 MB slices, in memory, under a second; measure fully after the window):**
- a 20-minute run's single commitlog segment: **gzip 0.19–0.27, xz 0.06–0.21**;
- a long run's first segment (bi1): 0.93, so that segment is already compressed;
- **estimate:** about 0.2–0.3 of the commitlog for paid trial runs.

| Group | Now | Shape | After |
|---|---:|---|---:|
| paid (130) | 20.4 GB (commitlog ≈ 19.0 GB) | keep each commitlog compressed, plus its module, in `~/slop-evidence/commitlogs/<batch>/`; remove the rest of the replica (snapshots, module logs) | **≈ 3.8–5.7 GB** in `~/slop-evidence` |
| fake (82) and verify scratch (1,254) | 170.0 GB | remove whole | 0 |
| no-model (208): not covered by the shape | 39.9 GB | **to decide:** keep compressed like paid (≈ 7.4–11 GB), or remove whole (their reports and measures stay in their checkouts; regenerable only by hours of re-running) | 0 or ≈ 7.4–11 GB |
| unknown (92) | 9.9 GB | **to decide:** hold until identified, or treat as scratch | 9.9 GB or 0 |
| live (6) | ≈ 3.5 GB | untouched | ≈ 3.5 GB |

**Before and after.**
- **Now:** the data directory is 262 GB, and the host has 67 GB free.
- **After the shape as given** (no-model removed, unknown held): the data directory is about 32 GB, plus 4–6 GB of archived commitlogs. That **frees about 225 GB** (host about 290 GB free).
- **With the no-model commitlogs kept too:** another 7–11 GB is kept.

## The reviewed removal list (2026-11-12, owner-approved shape)

The list is [`docs/trial-disk/removal-list-20261112.tsv`](trial-disk/removal-list-20261112.tsv), one row per replica directory: replica, class, action, size, commitlog size, lock time, and what it was. It was made by `trials.py reclaim --json` and `trial_disk.py list` after gl2 ended, with only the four bi1 hamlets and the merge gate's world hosted.

| Class | Dirs | Size | Commitlogs | Action |
|---|---:|---:|---:|---|
| live (hosted, or written in the 15 minutes before the list) | 11 | 4.0 GB | 3.7 GB | keep |
| paid | 224 | 32.5 GB | 27.1 GB | archive the commitlog (with its module), then remove |
| no-model | 273 | 51.2 GB | 41.6 GB | archive the commitlog (with its module), then remove |
| fake | 77 | 9.6 GB | 7.7 GB | remove |
| verify scratch (`verify-gate-*` of finished merges included) | 1,157 | 157.9 GB | 120.7 GB | remove |
| unknown | 181 | 15.7 GB | 10.9 GB | hold, untouched |

**Totals:**
- **Remove:** 1,731 directories, 251.2 GB.
- **Archive first:** 497 commitlogs, 68.7 GB before compression. Expect about 4–21 GB, since zstd -6 gave 0.063 on a gl1 commitlog, and the plan's sample range was 0.06–0.3.

**Where it differs from the plan's read-only tally:**
- **The matching is now conservative.** A directory whose lock time is within 40 s of any real trial run's publish is archived, even when a verify publish is as near. This moves directories from verify into paid and no-model.
- **More runs are counted.** gl2, pkp1 and ew1 have run since, and every checkout on the machine was scanned.
- **unknown is 181 directories (15.7 GB), not 92 (9.9 GB):** verify runs are now matched only by their own publish lines, not by folder times. All 181 are held.
- **The two ticking verify worlds of the plan have since ended.** The live rows are the four bi1 hamlets, the merge gate's world, and six directories written in the last 15 minutes. All are kept.

## Done (2026-11-12 22:58 to 2026-11-13 00:2x)

The owner approved the plan with the general coordinator's two recommendations (keep the no-model commitlogs too; hold the unknown directories). It was run as written.

1. **Waited.** At the stop, the server hosted only the four paused bi1 hamlets. No directory on the list had been written since the list was made; the one new directory (6001679) was not on the list. The merge queue was held (the Spark coordinator's lock, 22:55:40).
2. **Stopped `slop-trials-stdb` only** (SIGINT, then `docker stop`; exit 0 at 22:58:56). The trial Neo4j and the `sao-living` containers were untouched.
3. **Archived through read-only `alpine` mounts:** 497 of 497 commitlogs (the paid and no-model classes), each with its `module_logs` and `db.lock`.
   - **Where:** `~/slop-evidence/commitlogs-20261112/<batch>/<instance>-<replica>.tar.zst`, **6.8 GB** from 68.7 GB.
   - **Checks:** each was tested with `zstd -t`, and its tar listing was compared with the source's files and byte sizes before the next one started. All 497 passed.
   - **Modules:** the module that wrote each batch's commitlogs (34 modules for 32 batches), copied from the trial server's served copies (exact names) by `trial_disk_modules.py`, recorded in `MODULES.jsonl`. The first pass looked only in each checkout's `wasm/` under the served name and found 8; nothing was missing after the second.
   - **Records:** `MANIFEST.jsonl` (one row per commitlog: replica, class, batch, instance, sha256, sizes, lock time) and `SHA256SUMS` (539 entries). `sha256sum -c SHA256SUMS` passed in full before the first removal.
   - The archive log is [`trial-disk/archive-20261112.log`](trial-disk/archive-20261112.log).
4. **Removed exactly the list** (`trial_disk.py remove`, server stopped): 1,731 directories.
   - **Left:** 194 directories, the 192 kept as listed (11 live, 181 unknown held) plus the 2 created after the list.
   - **The data directory** is now 39.3 GB, from 262 GB.
5. **Restarted.**
   - **File limit:** the soft open-file limit had reset to 1024, so the stack record's `prlimit --pid 1 --nofile=65536:524288` was applied (65,536 since).
   - **The four bi1 hamlets** answer SQL, read `paused` true, and keep their worlds: about 1.3 million ticks, with 15, 10, 7 and 11 people alive.
   - `spacetime list` works.

**Free space** on the host went from 207 GB before the removal (58 GB at the stop; other work freed the rest meanwhile) to **483 GB** after.

## How it would be done (once the owner approves; not before)

1. **In a quiet window.** Announce it, because the two ticking verify worlds belong to other sessions. Stop the trial server (`trials.py down`; SIGINT, then stop).
   - The server keeps a file open for every database it has hosted, deleted ones too. Files removed while it runs would not free space until a restart.
2. **Archive the paid commitlogs.**
   - **How:** a one-off container reads the volume read-only: `docker run --rm -v slop-trials-stdb:/data:ro …`, then `tar` with `zstd` (or `xz`) per batch, plus the module, into `~/slop-evidence/commitlogs/<batch>/`.
   - **What it writes:** each archive's sha256, and a manifest of replica, batch, instance and database.
   - **Checks:** test-decompress each archive and compare file sizes.
3. **Remove the listed directories only.** That is the reviewed `reclaim --json` list, minus live and held directories, removed from the stopped volume. Then start the server.
4. **Check after:**
   - the four bi1 hamlets answer SQL and read `paused` true;
   - `spacetime list` shows the same six;
   - the data directory and host free space are as estimated.

The commitlog archives can go to the store later as their own unit, once the owner allows.

## Changes on this branch (written, not yet run)

- **`trials.py`:**
  - **At publish:** each instance records `database_identity` (by name, `GET /v1/database/<name>`) and `replica` (by its module log, among replicas newer than the publish) in `state.json` and `summary.json`, and logs them.
  - **`clean`** deletes the batch's databases from its own records (`batch_databases`), each paused first and read back as paused by SQL through `delete_db` and the shared `world_delete.py`; `spacetime list` is only a backstop.
  - **`dbs --batch B [--json]`:** a batch's databases, identities and replicas, for samplers.
  - **`reclaim` is now a classifier that removes nothing.** It covers every replica directory (live, paid, no-model, fake, verify, unknown), with sizes, commitlog sizes and lock times, and `--json`. It replaces the earlier `reclaim`, which deleted every idle replica with the server running, paid commitlogs included.
- **`trial_scale.py`:** the batch's databases from its records.
- **`battle_diag.py`:** the identity by name, not from the list.
- **Not changed here, but worth knowing:**
  - the verify harness (`verify.py cleanup`, `verify-core/scripts/speech.py`) also reads `spacetime list`;
  - `living/tools/reclaim_disk.sh` removes idle replicas in the `sao-living` reference container and must not be run there while the reference worlds are kept.

- **Names of 64 characters or more are refused** before anything is published: `trials.py run` (`MAX_DB_NAME` 63) and `verify.py launch`.
  - `databases()` raises when `spacetime list` fails, instead of returning an empty list. `clean` and `down` then fall back to the records.
  - `verify.py cleanup` treats a failed listing as "other databases may be live" and leaves the server up.
  - `verify-core/scripts/speech.py` looks the identity up by name.
- **`living/tools/reclaim_disk.sh` refuses.**
  - It refuses unless run with `--owner-approved`.
  - It refuses whenever the server it targets holds a kept reference world (`aske-coast*`, `stage*`), or its listing fails, so the reference worlds cannot be ruled out.

## Tested (2026-11-12, after the battle quiet window)

- **Records.** A fake batch (`trtest1`, wolves, 2 minutes, `--keep-db`) recorded `database_identity` and `replica` 6001417 in `state.json` and `summary.json`, and logged them. `trials.py dbs --batch trtest1` printed them.
- **`clean` from the records.** It deleted the kept database: the world was paused first, then deleted (SQL 404), and the Neo4j minds were removed.
- **The 68-character name.** A fake run under that name was published and kept. `spacetime list` failed as above while it existed. `clean` deleted it from the records (SQL 404), and the listing worked again.
  - Now `trials.py run` refuses the same name before publishing: "database names over 63 characters break the server's listing: … (68)".
- **`reclaim` (dry run).**
  - **Classified:** 1,820 directories. It found 12 live databases by their module logs: the four bi1 hamlets, fs1n's running database, and seven verify worlds of other sessions.
  - **Totals:**

    | Class | Directories | Size |
    |---|---:|---:|
    | live | 12 | 4.3 GB |
    | paid | 180 | 25.6 GB |
    | no-model | 272 | 51.2 GB |
    | fake | 159 | 28.5 GB |
    | verify | 1,195 | 148.5 GB |

    These are larger than the read-only tally above: more of the machine's checkouts were scanned, and more runs have happened since.
  - **Nothing removed.**
- **`reclaim_disk.sh`** without the flag printed its refusal and exited 1, before any docker call. The reference-world check was not run: it would read the `sao-living` server, which this work must not touch.
- **Archived run records** (the checkout-only paid batches): r2b, r2c, r2d, r2e, ar1, ar2, st1, st2, es1, bi1 and gl1, as `tar` + `zstd` in `~/slop-evidence/trial-records-20261112/`.
  - Each archive has a per-file sha256 manifest (`<batch>.files.sha256`) and its own sha256.
  - A test decompress listed the same file count as the source for all 11.
  - They total 93 MB, from 1.5 GB of records.
- **Not run:** `speech.py`'s metrics path (the change is a lookup by name; the verify-core speech scene was not driven). The full compression measurement of the paid commitlogs also waits for the owner's decision on the plan.

## 2026-12-03 MAINTENANCE — Spark trial server

This was a maintenance window for `slop-trials-stdb` on SpacetimeDB 2.14.1, not a performance result. The merge queue was held and the nightly suite was inactive. The initial empty CLI list prompted a pause. The 03:00 deletion record confirmed that zero was expected. Before reclaim, no replica had been modified in the preceding two hours, 11,718 database write counters matched across two metrics scrapes, and the control metadata independently listed no databases or registered replicas.

| Measurement | Before | After |
| --- | ---: | ---: |
| Data volume (`du -sh`) | 226 GiB | 130 GiB |
| Docker memory usage | 21.09 GiB | 47.37 MiB |
| Server VmRSS | 21,295,644 KiB | 62,900 KiB |
| Server open FDs | 1,315 | 13 |
| Databases in control metadata | 0 | 0 |
| Server nofile, soft / hard | 65,536 / 524,288 | 65,536 / 524,288 |
| Root disk (`df -h /`) | 814 GiB used, 56 GiB available (94%) | 727 GiB used, 144 GiB available (84%) |

The table uses the pre-apply sample at 11:04 and the final sample at 11:42 CET. The initial pre-inventory sample at 11:01 showed 19.61 GiB in Docker and 19,751,936 KiB VmRSS. Host free space is shared and is not an isolated measure of reclaim.

The first guarded batch was capped by the available archive staging space. Both stops were graceful SIGINT exits with code 0. No forced stop was used. The last 2,000 pre-stop log lines had no error-level entries or panics and 96 warnings, most of them WebSocket resets. Docker emitted no lines in either shutdown interval. After the final restart, `/v1/ping` returned HTTP 200, the reapplied nofile limit verified, and a fresh control read found no databases to query.

The two `trial_reclaim.py` applies removed 217 and 1,350 verification replicas, respectively. All 1,567 commitlogs were archived and checked against the stopped volume before removal. Reclaim accounted for **103,196,217,344 allocated bytes** removed. The compressed commitlog archives occupy 11,291,927,963 bytes separately. All 623 unclassified replicas were retained, including nine with archive matches. No live replica or Docker volume was removed.

Evidence is in `~/slop-evidence/trials-maintenance-20261203.tar.zst` with its adjacent `.sha256`. The per-replica commitlog archives and checksums remain separately under `~/slop-evidence`.
