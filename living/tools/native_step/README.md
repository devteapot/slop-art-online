# Native Stepping Prototype (`spacetimedb::test_utils::TestContext`)

Prototype for stepping `living-authority` natively in-process on the real SpacetimeDB 2.14.1 relational datastore (`spacetimedb-test-datastore`), through the authority's own `tick` and reducers, with **zero second simulator**.

Branch: `native-stepping-proto` (branched from `origin/main` `849769191`). Not merged to `main` (merging `rlib`/`test-utils` and `det_input` staging is an owner-level decision).

---

## 1. SpacetimeDB 2.14.1 Documentation & Versioned-Source Check

### Official Documentation Links
- Overview: <https://spacetimedb.com/docs/>
- Unit Testing (`TestContext`, since 2.12.0): <https://spacetimedb.com/docs/how-to/unit-testing>
- Tables & Storage: <https://spacetimedb.com/docs/tables/>
- Table Indexes: <https://spacetimedb.com/docs/tables/indexes/>
- Table Performance: <https://spacetimedb.com/docs/tables/performance/>
- Event Tables: <https://spacetimedb.com/docs/tables/event-tables/>
- Auto-Increment Sequences: <https://spacetimedb.com/docs/tables/auto-increment/>
- Reducers: <https://spacetimedb.com/docs/functions/reducers/>
- Views: <https://spacetimedb.com/docs/functions/views/>
- Client Subscriptions: <https://spacetimedb.com/docs/clients/subscriptions/>

### Versioned 2.14.1 Source Verified
- `spacetimedb-2.14.1`: `Cargo.toml`, `src/test_utils.rs`, `src/table.rs`, `src/rng.rs`, `src/lib.rs`, `src/rt.rs`, `tests/test_utils.rs`
- `spacetimedb-bindings-macro-2.14.1`: `src/util.rs`, `src/table.rs`, `src/reducer.rs`, `src/view.rs`
- `spacetimedb-test-datastore-2.14.1`: `Cargo.toml`, `src/lib.rs`
- `spacetimedb-datastore-2.14.1`: `src/locking_tx_datastore/mut_tx.rs`
- `spacetimedb-core-2.14.1`: `Cargo.toml`

### What `spacetimedb::test_utils::TestContext` (2.14.1) Guarantees vs Does NOT Guarantee

| Surface | Guaranteed in 2.14.1 `TestContext` | NOT Guaranteed / Differences vs WASM Server |
| --- | --- | --- |
| **Datastore & Transactions** | Real in-memory `spacetimedb_core::RelationalDB` (`TestDB::in_memory()`), created from the module's native `.init_array` macro registrations (`module_def_for_tests()`). Real BSATN row serialization, B-tree point/range indexes, unique constraints, auto-increment columns, and ACID `with_reducer_tx` commit on `Ok` / rollback on `Err` or panic unwind. Auto-inc sequences even run the same `should_simulate_sequence_reallocation` logic (`mut_tx.rs:2261`). Event tables (`#[table(..., event)]`) are transaction-scoped: queryable inside `with_reducer_tx`, cleared on commit, and panic if accessed outside a tx (`table.rs:88-103`). | Purely in-memory: no WAL, no commitlog, no snapshot/durability, no crash recovery, no 120B WASM fuel metering, and no automatic WASM instance teardown between runs (module `thread_local!` caches persist on the OS thread until explicitly cleared via `reset_thread_caches`). **2.14.1 SDK bug (`spacetimedb-2.14.1/src/table.rs:440-459`):** `Table::delete(&self, row)` and `Table::clear(&self)` bypass `self.__backend()` and call `sys::datastore_delete_all_by_eq_bsatn` / `sys::datastore_clear` directly, panicking on native `TestContext` (`Failed to get table with name: ...`). B-tree index deletes (`viewer_body().delete(...)` / `viewer().delete(...)`) dispatch properly through `TableHandleBackend::Test` / `TestTx`; all 4 `seen_body_copy().delete(...)` sites in `frame.rs`/`perception.rs` were switched to indexed deletes. |
| **Scheduling** | Schedule tables (`tick_timer`, `slow_timer`, `genesis_timer`, `cover_timer`) exist as normal tables and store inserted `ScheduleAt` rows. | **No background scheduler, no timers, no automatic firing.** Lifecycle reducers (`init`, `client_connected`, `client_disconnected`) and scheduled reducers (`genesis_step`, `tick`, `housekeeping`, `cover_step`) never run automatically; the harness must invoke them explicitly inside `with_reducer_tx(TestAuth::internal(), ...)`. |
| **Reducer Ordering** | Reducers execute synchronously in the exact order the harness calls `with_reducer_tx`, with strict serial isolation per transaction. | **No host reducer queue, no concurrent client ingress, no pre-queue timestamping.** In production (`module_host.rs`), a client reducer is stamped on arrival before queueing behind ticks; in `TestContext`, there is no queue and timestamps are entirely harness-driven. |
| **Scheduled-Tick Path** | `TestAuth::internal()` sets `ctx.sender() == ctx.database_identity()`, `ctx.connection_id() == None`, and `ctx.sender_auth().is_internal() == true` (`test_utils.rs:192`). Calling `tick::tick(ctx, TickTimer { ... })` executes the unmodified 60 Hz authority tick. Under `det_clock = true`, `tick` also invokes `housekeeping_body(ctx)` every 60th tick inline (`tick.rs:32`). | Two differences must be handled: (1) `common::schema_moved` calls raw `spacetimedb::sys::*` FFI (`common.rs:191-192`) and is gated to `false` off `wasm32`; (2) when `det_clock = false`, `slow_timer` does not auto-fire, so the harness must call `tick::housekeeping` every 60 ticks. |
| **Views** | `test.view_context(auth)` and `test.anonymous_view_context()` provide real read-only `ViewContext` / `AnonymousViewContext` backed by `LocalReadOnly::__test(datastore.clone())` with `ctx.sender()` derived from `TestAuth` (JWT claims or `internal_identity`). Every player-facing `my_*` / `seen_*` view in `living-authority` runs unmodified. `test.run_query(q)` runs real SQL `SELECT` compilation/execution against `TestDatastore`. | **2.14.1 caveat (`spacetimedb-2.14.1/src/lib.rs:1080, 1280, 1285`):** `ViewContext::as_anonymous()`, `ReducerContext::as_read_only()`, and `ReducerContext::as_anonymous_read_only()` return `LocalReadOnly::__host()` instead of forwarding the test datastore (`living-authority` calls none of these). `test.run_query` executes with `database_identity` auth, not client RLS. |
| **`ctx.timestamp`** | Deterministic `TestClock` (`test.clock.set(...)` / `test.clock.advance(...)`), passed directly into every `ReducerContext` created by `with_reducer_tx`. | Starts at `Timestamp::UNIX_EPOCH` (`0`) and **never advances automatically**. `TestClock` holds `Rc<Cell<Timestamp>>` (`!Send + !Sync`), so `TestContext` is `!Send + !Sync` and must live on one OS thread (one arena per OS thread). |
| **`ctx.rng`** | Deterministic `TestRng` (`test.rng.set_seed(...)`), drawing a fresh `StdRng` seed per `with_reducer_tx` call (`test_utils.rs:616`, `rng.rs:149-157`). | **CRITICAL DIFFERENCE vs WASM host:** On WASM (`rng.rs:49-51, 168-173`), `ctx.rng()` is lazily seeded from `ctx.timestamp.to_micros_since_unix_epoch() as u64`. In `TestContext`, `ctx.rng()` is pre-seeded from `TestRng` (default root seed `0`), **not** from `ctx.timestamp`! Any reducer calling `ctx.rng()` directly would diverge from WASM unless `seed::Creating` overrides `seed::rng(ctx)` (as `det_clock` ticks and `genesis` steps do). |
| **Subscriptions & RLS** | None. | **No WebSocket transport, no subscription engine, no delta push, no `#[client_visibility_filter]` RLS evaluation, no client SDK cache.** Player/body observations are pulled directly via `ViewContext` (`my_body`, `my_vitals`, `my_fighter`, `my_readiness`, `seen_*`, `my_combat`) or captured from event tables inside a transaction. |

### Dependency & Build Note (Owner-Level Context for `main`)
Enabling `native-step = ["spacetimedb/test-utils"]` in `living/authority/Cargo.toml` pulls `spacetimedb-test-datastore = "=2.14.1"` -> `spacetimedb-core = "=2.14.1"` (`features = ["test"]`), which transitively adds ~265 optional crates (including `wasmtime 39` and `v8 145.0.0`, +3,465 lines in `living/Cargo.lock` even when the feature is disabled, because Cargo's workspace resolver resolves optional features into the lockfile). Furthermore, `v8 145.0.0` -> `temporal_rs 0.1.2` enables `icu_calendar`'s `unstable` feature (which broke in `icu_calendar >= 2.2`), conflicting with `living-mind`'s `idna_adapter 1.2.2 -> icu_normalizer ^2.2` inside `living/Cargo.lock`. Keeping `living/tools/native_step` as a standalone Cargo workspace (like `living/tools/script_bench`) with `icu_calendar = "=2.1.1"`, `icu_locale = "=2.1.1"`, `icu_collections = "=2.1.1"` resolves and builds cleanly. Before merging to `main`, the owner can decide whether to accept the `living/Cargo.lock` expansion or keep `test-utils` strictly out of `living/authority/Cargo.toml` (e.g. via a separate harness crate or upstream SpacetimeDB splitting `test-datastore` off `v8`/`wasmtime`).

---

## 2. Diagnostic `det_input` Table Design (SpacetimeDB Data Path)

To close the external wall-clock gap between WASM and native runs (`det_compare.py:34`), the prototype adds a private diagnostic table `det_input` and admin reducer `det_stage_input`:
- **Schema:** `id: u64` (`#[primary_key] #[auto_inc]`), `tick: u64` (`#[index(btree)]`), `seq: u32`, `actor: u32`, `kind: String`, `payload: String`.
- **Access pattern:** Only queried inside `tick` when `laws(ctx).det_clock == true`, via indexed point scan `ctx.db.det_input().tick().filter(k_tick)` sorted by `(seq, id)`.
- **Retention & fan-out:** Executed rows are deleted immediately inside the same tick (0 retained rows after execution). Table is private (0 subscription recipients; admin-only writes). Zero reads/writes when `det_clock == false`.
- **Execution:** Staged inputs dispatch into the exact same authority helpers (`human_move_as`, `human_face_as`, `use_skill_as`, `release_skill_as`, `delegation::input_for_actor`, `arena_heavy_setup`) under `det_now_ms` and `Creating::start(det::SEED, k_tick)` — no reimplementation.

---

## 3. Running the Prototype & Frozen Stop-Gate

```bash
# Build native harness + island WASM (through build-slot, pinned CPUs 0-4,10-14)
# Dry-run stop-gate (500 ticks) before full 10,000-tick gate:
python3 living/tools/native_step/stop_gate.py --ticks 500 --dry-run

# Full frozen stop-gate:
# (a) host vs wasm32 steer/sight float probe + 10,000-tick det::trace parity vs WASM container
# (b) 1-arena and N-arena (pinned 0-4,10-14) throughput measurement (>= 5,000 decisions/s gate)
python3 living/tools/native_step/stop_gate.py --ticks 10000
```

---

## 4. Dry-Run & Stop-Gate Findings

### Unpatched Baseline Dry-Run (`dryrun-20261203-052320`, before `Det`/`u32` RNG fixes)
Two real cross-target (`aarch64` native vs `wasm32`) divergences were caught immediately by the frozen stop-gate dry-run:
1. **Explicit float probe (`steer.pose`) diverged:** `host_hash=2f733e51df5942f9` vs `wasm_hash=cb6a06bfada792dd` (`steer` overall `257280cff7bba616` vs `38bcdf15f3272531`; `sight` matched `7a7869d0ea052a98`). Cause: `living-rules::steer` called `std` `f32::sin/cos` (aarch64 glibc `sinf/cosf` vs wasm32 bundled `libm`).
2. **Tick 1 `det::trace` diverged across 17 tables** (`resource_node` 66,934 on WASM vs 66,989 on native; `genome`, `character`, `body`, `brain`, `vitals`, `activity`, `steer`, ...). Cause: 7 `usize` `gen_range` calls in `seed.rs` (plus 1 in `tick.rs`) call `next_u32()` on 32-bit `wasm32` vs `next_u64()` on 64-bit `aarch64`, consuming different ChaCha stream widths during genesis; `genes.rs`/`seed.rs` also called `std` `ln`/`cos`.

### Patched Dry-Run (`dryrun-20261203-053129`, with `living_rules::det::Det` + `u32` `gen_range`)
- **Float probe:** PASS (`steer=38bcdf15f3272531` matched WASM's pre-patch hash bit-for-bit; `sight=7a7869d0ea052a98`; 0 op diffs).
- **200-tick `det::trace` vs WASM 2.14.1 container:** **200/200 ticks bit-identical** across all 113 traced tables (`det tick 200 all=e076eeeb28111fcb`), `reset_parity_ok=true`, `resource_node=66934`, `subject=311`, `foe=9`, `hits=1`, `dodged=1`, `evals=1636`, `skill_uses=124`.
- **Offline checks:** `cargo test -p living-rules --lib` -> **393 passed, 0 failed** (including `host::tests::pinned_digests_hold`); `cargo check -p living-mind` -> clean; `living-authority --target wasm32-unknown-unknown --release` -> clean.

### Full Frozen Stop-Gate (`~/slop-evidence/native-stepping-proto-full-20261203-055653`)
Run on pinned CPUs `0-4,10-14` (`WINDOW-216` absent; `nightly_suite.py` functional scenes running at ~0.23 CPU on `slop-nightly-2026-12-03`):
- **Gate (a) det parity:** **PASS — 10,000/10,000 ticks bit-identical** against private WASM SpacetimeDB 2.14.1 container (`det tick 10000 all=2a10194cd0841dd7`, 63,508 evals, 15,244 motions, 1,548 skill uses, 627 staged `det_input` rows); explicit `steer`/`sight` float probe PASS (`steer=38bcdf15f3272531`, `sight=7a7869d0ea052a98`, 0 op diffs); same-thread post-reset 200/200 ticks bit-identical (`reset_parity_ok=true`). WASM 10k ticks: `1,073.9 s`; native 10k ticks (concurrent): `756.7 s`.
- **Gate (b) throughput (unmodified 311-char `island` worlds, 180 warmup + 1,200 measured ticks/arena):**

| Config (`0-4,10-14`) | Ticks/s | Body dec/s | Graph dec/s | Total dec/s |
| --- | ---: | ---: | ---: | ---: |
| 1 arena, 1 pair (delegated) | 214.8 | 53.7 | 1,371.4 | 1,425.1 |
| 1 arena, 16 pairs (delegated) | 109.3 | 355.3 | 1,209.9 | 1,565.2 |
| 4 arenas, 1 pair (delegated) | 844.4 | 211.1 | 5,393.3 | 5,604.4 |
| 4 arenas, 16 pairs (delegated) | 540.2 | 1,755.7 | 5,978.8 | 7,734.5 |
| 8 arenas, 1 pair (delegated) | 1,861.5 | 465.4 | 11,884.4 | 12,349.7 |
| 8 arenas, 16 pairs (delegated) | 999.5 | 3,248.2 | 11,065.9 | 14,314.2 |
| 10 arenas, 1 pair (delegated) | 2,262.8 | 565.7 | 14,446.1 | 15,011.8 |
| 10 arenas, 16 pairs (delegated) | 1,203.9 | 3,912.8 | 13,324.6 | **17,237.4** |
| 10 arenas, 1 pair (graph-only) | 2,153.7 | 0.0 | 13,342.2 | 13,342.2 |

Total decisions/s clears the `>= 5,000 dec/s` gate from 4 arenas upward, peaking at **17,237 dec/s** on 10 threads (body-only decisions/s peaks at **3,913 dec/s** with 16 pairs/arena on full 311-resident `island`; a duel-only seed without 310 background residents is the natural next step if >5k body-only dec/s is wanted).
