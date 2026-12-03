# Neural-body round 2: native stepping feasibility and experiment plan

**Status:** round 2 and confirmation complete (2026-12-03, Spark; `native-stepping-proto`). **Decision:** the learned body stays off, and there is no round 3 for now. **Design baseline:** `origin/main` `849769191` (perception-parity phase 1 merged; all 8 parity laws off by default).

## Summary

- **Native headless stepping verdict: feasible and worth a 1–2 day prototype — via SpacetimeDB 2.14.1's built-in native `TestContext` (`spacetimedb/test-utils`), NOT a second simulator and NOT a storage-trait rewrite.** Rewriting 35.8k LOC / 135 tables behind a trait is prohibitively costly, but `spacetimedb = "=2.14.1"` already ships an in-process native datastore (`spacetimedb-test-datastore`) that runs the unmodified `living-authority` reducers and views with deterministic `TestClock`/`TestRng`.
- **Throughput ceiling:** pure `living-rules` combat+steering+Rhai functions run at **~43k dec/s on 1 core** and **~135k dec/s on 10 pinned cores** (`0-4,10-14`). Adding `TestDatastore` BSATN/index overhead, `brain`/`perception`/`frame` glue, and `RoleNet` (~20 µs/dec) will likely land at **~10k–40k dec/s on 10 cores** (10–40× Round 1's 960 dec/s live-server ceiling) — **unmeasured until prototyped**, so gate any RL on measuring real `TestContext` throughput and tick-by-tick `det::trace` parity against WASM first.
- **Round 2 experiment:** fresh held-out `ep11`–`ep20`, `skill_use_event` as the unpruned attack metric, stamina-economy teachers collected with phase-1 parity laws ON, a permutation-invariant per-entity max-pool encoder + item stat table + player-equivalent action masks, and a strict ban on mid-episode heals/respawn refunds.

## 1. Native headless stepping (same rules, no second simulator)

### What lives outside `living-rules` today

`living/rules` (51 files, ~35.8k LOC) holds pure geometry/math (`steer`, `combat`, `pools`, `sight`, `doing`, `fold`, `map`, `nav`, `cover`), ASTs (`graph`, `heed`), and the Rhai rule engine (`script::Scripts`). Every stateful part of the 60 Hz tick lives in `living/authority/src/` (**42 files, 35,765 LOC, 1,807 `ctx.db.*()` call sites across 135 `#[spacetimedb::table]` structs, 116 btree indexes, 55 `#[auto_inc]`, 38 views, 66 reducers, 5 event tables, 4 scheduled tables, 852 `&ReducerContext` signatures, and 68 `thread_local!` blocks across 25 files**):

| Authority slice (`living/authority/src/`) | Role in a duel tick | SpacetimeDB & TLS dependencies |
| --- | --- | --- |
| `tick.rs` (757 LOC) | 60 Hz order (`tie_order`, `cadence_turn`), `det_clock` clock/RNG/housekeeping | 64 `ctx.db`, 1 `ctx.timestamp`, 2 TLS (`SPOIL`, `MIGRANTS`), scheduled `tick_timer`/`slow_timer` |
| `motion.rs` (1,532 LOC) | Segment anchor, chunk grid update, run stamina drain, arrival hooks | 32 `ctx.db`, 2 TLS (`RESUMED`, `UNREACHABLE`) |
| `act.rs` (3,394) & `combat.rs` (961) | `begin`/`progress`/`can`/`damage`/`die`, missiles, `skill_use`/`skill_use_event`, `readiness` | 385 `ctx.db` (62 tables), 2 TLS (`REFUSAL`, `HUMANS`) |
| `brain.rs` (3,417) & `heed.rs` (964) | Graph evaluator, `Cond`/`Target`/`Filter`, `Ev::delegate`, `heed::pass` | 120 `ctx.db`, 5 TLS (`SEEN`, `ALARM_CELLS`, `HEED`, …) |
| `perception.rs` (2,943) & `frame.rs` (1,915) | Player/body sweeps, `projected`/`perceived`, `my_*`/`seen_*` views, tiered copies & cues | 310 `ctx.db`, 2 `ctx.timestamp`, 1 `ctx.rng`, 10 TLS (20 statics in `frame.rs`, 9 blocks in `perception.rs`) |
| `perceive.rs` (1,418) & `fold.rs` (212) | Percept/experience lines, witness folding (`fight_seen`) | 89 `ctx.db`, 1 TLS (`SCENE_STRUCTURES`) |
| `delegation.rs` (422) & `lib.rs` (1,127) | `body_slot`/`body_brief`/`body_session` leases, `human_move`/`use_skill`/`release_skill` | 110 `ctx.db`, 8 `ctx.rng`, 23 `ctx.sender`/`database_identity` |
| `common.rs` (2,190), `seed.rs` (2,724), `det.rs` (448) | Hot caches (`MAP`, `SCRIPTS`, `LAWS`, `CHUNK_BODIES`), `now_ms`/`det_now_ms`, `seed::rng`, `det::trace` | 187 `ctx.db`, 2 `ctx.timestamp`, **31 TLS** (24 in `common.rs`), 2 direct `spacetimedb::sys::*` lines (`common.rs:191-192`) |

Host primitives outside `ctx.db` are tiny: **10 `ctx.timestamp`**, **9 `ctx.rng()`** (already bypassed by `seed::Creating` under `det_clock`), **72 `ctx.sender()`/`database_identity()`**, **4 scheduled tables**, and **only 2 raw WASM FFI lines** (`common::schema_moved` at `common.rs:191-192`; `LogStopwatch` is already a no-op off `wasm32`). The real multi-arena constraint is the **68 `thread_local!` caches**, which assume one world per thread.

### Options to share the shipped tick natively

1. **Storage trait over `ctx.db`:** abstract 1,807 call sites, 135 tables, and 116 btree indexes across 35.8k LOC. **Reject** — months of churn and a permanent divergence surface.
2. **Custom mock `ReducerContext` / table shim:** hand-roll BSATN table/index semantics. **Reject** — duplicates what SpacetimeDB already builds and ships.
3. **Compile `living-authority` natively with SpacetimeDB 2.14.1's built-in `spacetimedb::test_utils::TestContext` (Recommended):** verified directly in pinned `spacetimedb-2.14.1` (`src/test_utils.rs`, `src/table.rs`, `Cargo.toml`) and [SpacetimeDB docs](https://spacetimedb.com/docs/) (unit testing since 2.12.0; [tables](https://spacetimedb.com/docs/tables/), [reducers](https://spacetimedb.com/docs/functions/reducers/), [views](https://spacetimedb.com/docs/functions/views/)). Enabling feature `test-utils` (`spacetimedb-test-datastore = "=2.14.1"`, `spacetimedb-auth = "=2.14.1"`) routes every `ctx.db.*()` operation in-process to `TestDatastore` (with real B-tree indexes, unique constraints, auto-inc, transactions/rollbacks, `TestClock`, `TestRng`, `TestAuth`, and `ViewContext`) with **zero changes to authority rules or table macros**. Required surgical edits:
   - Expose `"rlib"` alongside `"cdylib"` in `living/authority/Cargo.toml` (dev/feature-gated `spacetimedb/test-utils`).
   - Gate `common::schema_moved` (`common.rs:190`) to `#[cfg(not(target_arch = "wasm32"))] return false;`.
   - Add a `reset_thread_caches()` helper clearing per-world `thread_local!` state between episodes while keeping compiled `SCRIPTS` (69 ms) and static `MAP` warm; run **1 arena per OS thread** (10 threads on `0-4,10-14` -> zero TLS collision; optional central batching thread for policy inference).
   - Drive `tick::tick` directly in a tight loop inside `with_reducer_tx(TestAuth::internal(), ...)` (no 60 Hz wall-clock sleep); read player-equivalent observations via `ViewContext` (`my_body`, `my_vitals`, `my_fighter`, `my_readiness`, `seen_*`, `my_combat`; verify event-table capture for `skill_use_event` or read before `USES_KEPT` pruning).

### Feasibility measurement (`living-rules` native, Spark `0-4,10-14`, release, 2026-12-03)

`cargo test --release -p living-rules`: **393/393 passed** (47.89 s). Native microbenchmark of the pure `living-rules` functions called on a duel tick (private target dir, deleted after run; no simulator built):

| Pure `living-rules` operation (pinned A725, release) | µs / op | Ops / s (1 core) |
| --- | ---: | ---: |
| `Scripts::new(skills.rhai)` (one-time per thread) | 69,240 | — |
| Rhai `check("strike")` / `done("strike")` / `duration_ms("strike")` | 18.07 / 10.45 / 1.36 | 55k / 96k / 736k |
| Rhai `check("block")` / `check("dodge")` / `move_speed` / `pools` | 5.27 / 4.56 / 5.27 / 0.19 | 190k / 219k / 190k / 5.2M |
| Rust `steer::plan+pose` (64×64 open map) / `combat+pools+sight` math | 0.30 / 0.025 | 3.4M / 39.6M |
| **Pure-rules 2-fighter 15 Hz decision (= 4 ticks), 1 core (steady / heavy)** | **23.2 / 59.2** | **43.1k / 16.9k dec/s** |
| **Pure-rules 2-fighter 15 Hz decision, 10 threads (`0-4,10-14`, steady)** | — | **135.5k dec/s (542k ticks/s)** |

**Left out of this upper bound:** `TestDatastore` BSATN row encode/decode and B-tree scans (~30–100+ `ctx.db` calls/tick), `brain::evaluate` AST walk, `perception::sweep` + `frame::deliver`, 1 Hz `housekeeping`, and `RoleNet` forward pass (~20 µs/dec). Even at a 5–20× datastore+glue overhead, 10 native threads project to **~10k–40k dec/s** (10–40× Round 1's 960 dec/s live ceiling), **subject to real `TestContext` measurement**.

### Determinism plan (native vs WASM authority)

- Reuse `living/authority/src/det.rs` directly: `det_clock = true`, same `island` seed and laws, plus a tiny diagnostic input-staging path applying queued `(tick, actor, cmd)` intents at `det_now_ms` inside `tick` (closing the external wall-clock gap noted in `det_compare.py:34` and `NEURAL_BODY.md §4.2`).
- Run identical seeds + scripted/frozen-`RoleNet` inputs on native `TestContext` and WASM SpacetimeDB 2.14.1; require **tick-by-tick identical `det tick N all=<hash>`** across all 113+ rank-remapped tables and final dumps, plus `LIVING_DET_PERTURB` control and same-thread post-reset bit-identity.
- **Known risk to check early:** `living-rules` uses `libm` (`src/det.rs`) for land gen, but `steer.rs`/`sight.rs`/`combat.rs` use `std` `f32` transcendentals (`sin`/`cos`/`atan2`/`hypot`). Check on day 1 whether aarch64 native vs wasm32 Wasmtime diverges by 1 ULP; if so, route combat/steering transcendentals through `libm` so native and WASM are bit-identical.

### Verdict

**Feasible and worth a bounded 1–2 day prototype (Option 3: `spacetimedb::test_utils::TestContext`).** Stop-gate before any RL: measure actual 1- and 10-arena `TestContext` dec/s and verify `det::trace` parity against WASM. If it clears **≥ 10k dec/s** with exact `det` parity, it unlocks both fast BC/eval and optional on-policy fine-tuning; if BSATN overhead caps it at **2k–5k dec/s**, it still speeds up BC collection/eval 3–5× with zero Docker overhead while keeping Round 2 on **imitation + logged-battle fine-tuning**.

## 2. Round 2 experiment design (frozen-plan sketch)

1. **Fresh held-out eval set (`ep11`–`ep20`):** retire `ep01`–`ep10` (used twice in Round 1). Freeze 10 new paired episodes on strictly disjoint actor ranks and arena sites covering nominal heavy bearings, close/far starts, 650 ms unarmed, irregular pauses, mixed 350+750 ms, fast pause, and a stamina-pressure endurance variant; touch `ep11`–`ep20` **once** after Step 3 val and Step 4 brief-swap pass.
2. **Unpruned attack metric (`skill_use_event`):** replace the pruned `skill_use` (`USES_KEPT = 24`) end-of-episode query (which counted 3.0 vs 19.7 unpruned strikes/contact-min in Round 1) with `skill_use_event` (`tables.rs:1947`, `combat.rs:492`), recording every accepted and refused use across the full fight.
3. **Stamina-economy demonstrations:** Round 1 Rerun won timing/defence (10/10 ≤3, 68.6% fit, K=10/10, 0 stuck blocks) but lost survival (3/10 vs 10/10) and offense (19.7 vs 37.05 strikes/c-min) from 470 `< 5`-stamina `block` refusals and an overly conservative 25-stamina `strike` floor. Round 2 teachers demonstrate: (a) footwork step-out when breath is low instead of futile `< 5`-stamina guards, preferring `block` (5 + 4/s) over `dodge` (20) below 30 stamina; (b) sustained `strike` cadence during 2–3 s foe pause/heal windows when no windup is active; and (c) crisp post-release guard drops.
4. **Teacher re-collected from the parity-fixed graph (laws ON, matched in Arm G & Arm L):** turn ON all 8 phase-1 perception-parity laws from `849769191` (`perceived_threat_on`, `perceived_can_on`, `perceived_sound_on`, `perceived_commotion_on`, `perceived_holds_on`, `perceived_private_on`, `outsider_parity`, `prompt_parity`) — closing private `activity.victim`, exact target HP/inv/knows in `can`, exact unseen sound coords, wall-ignoring commotion, container X-ray, private-table leaks, and instant stranger membership. Keep `doing { phase: "about to release" }` **banned** by the static AST audit (still a (B!) gap without a client telegraph). Declare `fov_on` explicitly (`false` for matched R2 baseline, plus an optional `fov_on = true` stress slice).
5. **Encoder & policy upgrades (`living/mind/src/body/`):**
   - **Shared per-entity net + max-pool:** replace fixed `target + 3 others` concatenation with one shared MLP $\phi_{\text{ent}}(e_i)$ over each perceived entity (tagged `is_target`, relative kinematics, facing cosine, banded HP, visible act, `now - act_ms`, `at_me`, row age) followed by element-wise max-pool — zero slot-order dependence and clean scaling to 8 → 32 → 200 crowds.
   - **Item IDs through a stat table:** project carried/equipped items from `my_inventory` + `skills.rhai` (`items()`, weapon damage/reach/windup, food nutrition, fuel, garment/tool flags) through a numeric stat vector rather than one-hot IDs for transfer to unseen items.
   - **Player-equivalent action masks:** mask skill/release/run logits at the head using only player-delivered `my_vitals`, `my_readiness`, `my_fighter` and `skill_card` (`!skill_usable[i]`, out-of-scope slots, `release_block` when `!guard_active`, `run` below `stamina_resume`). Eliminates impossible-press refusals while preserving strict player parity; extend leakage tests with permutation-invariance and mask-source checks.
6. **Reward & reset integrity (mandatory guard):** Round 1's `nb_pilot.py:802-824` called `admin_set_vitals(100.0)` every 5 s and `place_at` every 18 s during BC collection. In Round 2 (and any future RL/fine-tuning): **zero mid-episode `admin_set_vitals`, zero respawn into an episode, zero reset refunds.** Death is permanent and terminal (zero bootstrap, terminal loss); run an explicit suicide-exploit check verifying early death/reset never yields higher return or a free HP/stamina heal. Keep task-predicate scoring (never survival-only).

## 3. Decisions needed and estimated compute

- **Needs GC go:**
  1. Authorize the **1–2 day native-stepping prototype** (Option 3: `spacetimedb/test-utils`, `rlib`, `schema_moved` cfg, `reset_thread_caches`, 1- & 10-thread throughput + `det::trace` vs WASM stop-gate).
  2. Authorize **Round 2 BC implementation & frozen run** (`ep11`–`ep20`, `skill_use_event`, parity-fixed stamina-economy teachers, per-entity max-pool + item stat table + action masks, no-refund guard).
  3. Confirm `fov_on = false` baseline + optional `fov_on = true` stress slice.
- **Needs Owner go (only if triggered later):**
  1. Merging `rlib` / `test-utils` / diagnostic `det` input staging to `main` (or `libm` in `steer`/`sight` if aarch64-vs-wasm32 1-ULP drift appears).
  2. Any GPU training window on Spark (frostmarsh coordination) or Colab upload — **not needed now**.
- **Estimated compute (Spark CPU-only, pinned `0-4,10-14`, no GPU, $0 paid calls):**
  - Native-stepping prototype + `det` check: **~0.5–1 CPU-h** (≤€0.07 at 240 W, €0.30/kWh).
  - Round 2 BC + `ep11`–`ep20` eval: **~2–4 wall h** on live SpacetimeDB (≤€0.29), or **~15–30 wall min** (≤€0.05) if native `TestContext` clears ≥ 5–10k dec/s.

## 4. Results (2026-12-03, Spark, CPU-only)

**Status:** the learned body stays off. There is no round 3 for now.

Both evaluations ran on Spark CPUs `0-4,10-14` (`no GPU`, `$0` paid calls) via native `TestContext` (`native-stepping-proto`, literal `island.json` at `start_hour = 10.0`, all 8 phase-1 perception-parity laws ON, `body_delegate_on = true`, `fov_on = false`, unpruned `skill_use_event`, zero mid-episode heals, teleports, or respawns). Selected weights: `r2_a13b` (`RoleNet` v2, `25,309` params, version `rolenet2-c534d1b1dc5e`, replay `2230a28436438550`, file SHA-256 `185d21bb7578247be1b5fa6c86ed7cf00cd05813c0fdc03dea35d1128211a7bc`). Step 4 brief-swap on non-eval rank 20 passed (`withdraw` med `62.95 m`, `0` st; `hold` med `4.41 m`, `0` st; `engage` med min `0.96 m`, `25/31` answered, `35.3–42.2/c-min`, `3/3` wins, `0` out-of-breath refusals).

### Round 2 held-out evaluation (`ep11`–`ep20`, 2026-12-03, single-shot)

Disjoint ranks `10..19` and sites `10..19`. Frozen plan SHA-256 `607be6d4ce777b540b9d651654144cb2846544072d68fbfeedbfdbbafadf5093`. All 6 Round 2 pass-screen gates against Arm G passed on `ep11`–`ep20`.

| Metric | Round 1 Rerun (Arm L, `ep01`–`ep10`, 2026-11-27) | Round 2 Arm G (`ep11`–`ep20`) | Round 2 Arm L (`ep11`–`ep20`) |
| --- | ---: | ---: | ---: |
| Answered / exposures (rate) | 127/185 (68.6%) | 0/83 (0.00%) | 85/93 (91.40%) |
| First answer by exposure 3 | 10/10 | 0/10 | 10/10 |
| Median first fitting exposure | 1.0 | ∞ | 1.0 |
| `K` (3-in-a-row) achieved | 10/10 | 0/10 | 10/10 |
| Median damage taken | 82.5 | 75.0 | 0.0 |
| Survivals / wins | 3/10 / 3/10 | 10/10 / 8/10 | 10/10 / 10/10 |
| Median contact share | 1.000 | 1.000 | 1.000 |
| Median aimed atk / contact-min | 19.7 unpruned (3.02 pruned) | 37.67 | 38.64 |
| Out-of-breath refusals | 470 | 0 | 0 |

### Pre-registered confirmation (`ep21`–`ep30`, 2026-12-03, three arms)

Disjoint ranks `70..79`, sites `70..79`, and seeded disjoint offsets (`episode_seed = 2026120306`). Freeze file `step6-confirm/confirm_frozen.json` (SHA-256 `ebab1a3975b15fd2499624c3166499c2277752e60616f4cb73fb897f4de06ddb`, committed `2026-12-03 11:20:21 +0100`); lock written `11:20:37 +0100`; first episode output `11:21:03 +0100`. Zero code, weights, features, arms, or criteria changed after the freeze. All `39/39` stop-rule dry-runs tripped, and all 10/10 per-episode hash, leak, refund, exploit, and refusal checks passed with zero violations.

| Metric (`ep21`–`ep30`) | Arm G (no-defense baseline) | Arm T (`teacher_graph_r2`) | Arm L (`r2_a13b`) |
| --- | ---: | ---: | ---: |
| Answered / exposures (rate) | 0/81 (0.00%) | 95/106 (89.62%) | 76/103 (73.79%) |
| First answer by exposure 3 | 0/10 | 10/10 | 8/10 |
| Median first fitting exposure | ∞ | 1.0 | 1.0 |
| `K` (3-in-a-row) achieved | 0/10 | 10/10 | 9/10 |
| Median damage taken | 65.5 | 0.0 | 0.0 |
| Survivals | 10/10 | 10/10 | 9/10 |
| Wins | 9/10 | 10/10 | 9/10 |
| Median fight duration | 34.8 s | 26.4 s | 26.2 s |
| Median contact share | 1.000 | 1.000 | 1.000 |
| Median aimed atk / contact-min | 37.77 | 37.68 | 36.77 |
| OOB / not-ready / early-evasion / clock-anticipation | 0 / 0 / 0 / 0 | 0 / 0 / 0 / 0 | 0 / 0 / 0 / 0 |

**Pre-registered criteria (Arm L vs Arm T on `ep21`–`ep30`):**

- **(a)** L answered-exposure rate ≥ T − 10 pp: `73.79%` vs `89.62%` (threshold `79.62%`, delta `-15.83 pp`) — **FAIL**.
- **(b)** L wins ≥ T wins: `9` vs `10` — **FAIL**.
- **(c)** L survivals ≥ T survivals: `9` vs `10` — **FAIL**.
- **(d)** L median damage taken ≤ T median damage taken: `0.0` vs `0.0` — **PASS**.
- **(e)** L median aimed attacks / contact-min ≥ 90% of T: `36.77` vs `37.68` (`97.58%`) — **PASS**.
- **(f)** L median contact share ≥ 90% of T: `1.000` vs `1.000` (`100.0%`) — **PASS**.

**Supported claim:** **L does not match its teacher** (failed criteria `(a)`, `(b)`, `(c)`). Against the Arm G sanity arm, L passed 5/6 Round 2 screen gates (`first_by_exp3`, `med_first`, `med_dmg`, `contact`, `aimed_atk`) and failed `survival_not_worse` (`9/10` vs `10/10`).

### Failure mode and caveats

- **`ep29` mixed-cadence failure:** on `ep29` (`heldout-mixed-350-750ms`, alternating 350 ms `strike` and 750 ms `attack`), Arm L answered `0/12` exposures, took `103` damage, and died (`26.67` aimed atk/c-min). On the same episode, Arm T answered `5/8`, took `16` damage, and won (`41.90` aimed atk/c-min). Arm L also dropped exposures on `ep21` (`3/9`, `45` dmg, win) and `ep26` (`5/10`, `44` dmg, win), while taking `0` damage and winning on 6 of 10 episodes (`ep23`, `ep24`, `ep25`, `ep27`, `ep28`, `ep30`).
- **Arm G was a no-defense baseline:** Arm G ran Round 1's unchanged `graph_only_baseline` (`if health < 15 -> flee; else strike`). It has no defensive branch and answered `0/97` in Round 1 and `0/83` / `0/81` in Round 2. Comparing L to G alone did not test whether L matched a defensive graph; adding Arm T in confirmation did.
- **Post-freeze round-2 changes:** the 15-candidate selection tie-break (`r2_a13b` picked among 5 Step 4 passers by Step 4 `engage` answer rate), the SO(2) target-relative movement/facing frame (`net.rs`/`policy.rs`), and the zero-lag `Steer` training-label extraction (`r2.rs`) were added after `r2_frozen_plan.json` was stamped on 2026-12-03 `09:24 +0100`. None of those changed during the `ep21`–`ep30` confirmation run.
- **`ep11`–`ep20` was optimistic:** `ep11`–`ep20` showed `91.4%` answered, `10/10` wins, and `10/10` survival, which did not hold on fresh `ep21`–`ep30` (`73.8%` answered, `9/10` wins, `9/10` survival). The pre-registered confirmation caught the tail brittleness.

### Evidence archives (Spark, 2026-12-03)

- **Step A neutrality check (`native-stepping-proto` vs `origin/main`):** `~/slop-evidence/stepA-20261203-0715.tar.zst` (SHA-256 `d8d2a15fd3e8fd8cd113dad696f70b6f7ea097807422a33bd3bd4cb11f86fdde`).
- **Round 2 (`r2_frozen_plan.json`, `stop-dry-run.json`, `step2-collect`–`step5-eval` `ep11`–`ep20`):** `~/slop-evidence/neural-body-round2-20261203.tar.zst` (SHA-256 `af5213ad7461b26b0c390953b4bc9636df4a4ce15ffc6643ae8eedc5e730e35f`).
- **Pre-registered confirmation (`confirm_frozen.json`, `stop-dry-run.json`, `ep21_ep30_confirm_locked.json`, `confirm-report.json`, all 30 episode-arms):** `~/slop-evidence/neural-body-confirm-20261203.tar.zst` (SHA-256 `dd28dc84b8254e774d29bf2419ccfce4c7d2a29bc1f6f2a4592e1458ec24b90e`).
- See [Neural body](NEURAL_BODY.md) for Round 1 baselines and delegation plumbing.
