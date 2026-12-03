# Sight-Edge Hysteresis: Measurement and Design Note

**Status:** design note with measurement (2026-12-03, Spark off X925, no change to `main`). Any sight-rule change requires general coordinator and owner approval before building for `main`.

## Summary and Recommendation

**Recommendation: do not add sight-edge hysteresis beyond shipped `keep_seen_m = 1.0 m` and `fov_margin_deg = 10°`; close the `docs/TODO.md` item.**

1. **`origin/main` already has sight hysteresis for players** (`keep_seen_m = 1.0 m`, `fov_margin_deg = 10°` in `living/rules/src/sight.rs:122-160`). Compared against zero hysteresis, it already cuts sight-edge exits by 20% and 1-sweep bounce-backs by 45%.
2. **In the Cullet 200-fighter + 16-player battle, extra hysteresis saves ~0% net delivery bytes without leaking behind FOV/cover.** Cullet enables `fov_on`, `gaze_on`, and `cover_sight_on` (`living/seeds/worlds/cullet/laws.rhai:12-20`), so 62% of exits are FOV angle turns, 20% are the 3+1 m behind-you near ring, 13% are cover occlusion, 4% are deaths, 0.7% are side-vision distance (16+1 m), and **0.0% are focal distance (48+1 m)**. Radius `+5%`/`+10%` saves `≤2%` bytes; safe distance-only `N=2` sweeps saves `0%`; even FOV-leaking `N=2` raises bytes per unit raw sight density (`KB/cf +6.1%`) because holding ~10 extra out-of-sight bodies/viewer keeps sending live motion/fighter updates that offset avoided enter/exit rows.
3. **Client spike urgency is gone:** `battle-simplify` (`912acfc8a`) removed `battle-spikes`'s (`e29ce862d`) 6 s hidden-body reuse after proving single `clip_root` parsing was the actual frame-spike fix.
4. **Parity & leaks:** player-only hysteresis widens an existing player-vs-mind gap (`perceived` is players-only; minds call `sight::sees` with `kept = None`), while N-sweep grace leaks live windups/movement behind walls (`146/s` occluded) or behind a turning player's back (`650/s` FOV).

## 1. Measurement (Cullet, 200 Fighters + 16 Players)

**Fixture:** `living/tools/battle_viewers.py` on Cullet (`origin/main` `849769191`, prototype branch `sight-hysteresis-proto` `5a20d626b`), 200 sustained AI fighters (`--keep-fighters 1`), 16 walking players (`--ring 10,10`, `--keep-alive 0.5`, shipped `--tiers --cues --motion-tables --character-tables --fighter-tables --combat-feed`), 20 s warmup + 60 s window, L1 `--detail --full-log`, private `clockworklabs/spacetime:v2.14.1` pinned off X925 (A725 CPUs `0-4,10-14`). `combat_feed` (`cf`) uses `in_sight(..., kept=false)` (`combat.rs:198`), so `KB/cf` normalizes for run-to-run battle clump drift.

**Baseline (`base-main`, 2-rep mean):** `7.41` drops/sweep (`590.6/s` across 16 viewers, `79.6` sweeps/s, `seen_mean = 128.3`); `82.5%` (`487.1/s`) re-enter within 6 s (`51.7/s` after 1 sweep/200 ms, `52.0/s` after 2 sweeps/400 ms, `87/s` in 3–5 sweeps, `296/s` in 6–30 sweeps as viewers walk 1.5 s circles). Exits by cause: **FOV** `365.7/s` (61.9%), **near distance (4 m)** `118.1/s` (20.0%), **occlusion** `79.2/s` (13.4%), **death** `23.3/s` (3.9%), **side distance (17 m)** `4.3/s` (0.7%), **focal distance (49 m)** `0.0/s` (0.0%). Delivery (`/v1/metrics`): `1,200.5 KB/s` (`75.0 KB/s`/viewer), `4,936` copy inserts/s (`seen_body_copy` 1,655, `seen_character_copy` 745, `seen_fighter_copy` 2,537), `heard` 801/s, `seen_doing_{near,far}` views `34.0 calls/s` (`0.91 ms/s`), `tick.perception` `78.5 ms/s`. On `--ring 26,32` (`seen_mean = 47.1`): `3.41` drops/sweep (`269.9/s`), `469.3 KB/s` — 69.7% FOV, 25.0% occlusion, 3.3% death, 2.0% distance (`0.0%` focal).

| Arm (all `--ring 10,10` except last) | Reps | Seen | Drops/sw | Drops/s (Δ) | Copy ins/s (Δ) | Wire KB/s (Δ) | KB/cf | `heard`/s | `perc` ms/s | Held out-of-sight/s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| `zero-hyst` (`keep=0, margin=0°`) | 1 | 116.3 | 9.22 | 737.8 (+24.9%) | 5,005 (+1.4%) | 1,214.9 (+1.2%) | 0.879 | 993 | 84.3 | — |
| **`base-main` (`1 m, 10°`, shipped)** | **2** | **128.3** | **7.41** | **590.6 (0%)** | **4,936 (0%)** | **1,200.5 (0%)** | **0.851** | **801** | **78.5** | **—** |
| (a1) `rad-5pct` (+5% exit radius) | 2 | 130.3 | 7.73 | 610.5 (+3.4%) | 5,070 (+2.7%) | 1,221.0 (+1.7%) | 0.863 | 849 | 81.5 | 58/s extra kept |
| (a2) `rad-10pct` (+10% exit radius) | 2 | 125.8 | 6.95 | 553.2 (−6.3%) | 4,835 (−2.0%) | 1,173.9 (−2.2%) | 0.857 | 763 | 79.2 | 101/s extra kept |
| (b1) `sw-1-noocc` (N=1, occ imm.) | 2 | 143.8 | 7.00 | 556.5 (−5.8%) | 5,261 (+6.6%) | 1,264.3 (+5.3%) | 0.855 | 701 | 78.2 | 539/s (407 FOV, 132 dist) |
| (b2) `sw-2-noocc` (N=2, occ imm.) | 2 | 128.3 | 5.82 | 460.9 (−22.0%) | 4,714 (−4.5%) | 1,125.7 (−6.2%) | 0.903 | 498 | 70.7 | 848/s (650 FOV, 198 dist) |
| (b2d) `sw-2-distonly` (occ+FOV imm.) | 1 | 125.5 | 7.32 | 579.4 (−1.9%) | 5,029 (+1.9%) | 1,206.8 (+0.5%) | 0.876 | 710 | 76.9 | 227/s (dist only) |
| (b2n) `sw-2-naive` (incl. occlusion) | 1 | 143.3 | 5.94 | 463.7 (−21.5%) | 4,838 (−2.0%) | 1,175.8 (−2.1%) | 0.853 | 510 | 74.6 | 1,094/s (**146 occ**, 717 FOV) |
| `ring26-main` (`--ring 26,32`) | 1 | 47.1 | 3.41 | 269.9 (−54.3%) | 2,012 (−59.2%) | 469.3 (−60.9%) | 0.910 | 61 | 35.1 | — |

**Why wire bytes do not drop:** one avoided exit+re-entry saves ~664 B (`seen_body_copy` ~194 B + `seen_character_copy` ~290 B + `seen_fighter_copy` ~180 B), so even eliminating all 1+2-sweep returns (`104/s`) caps savings at ~69 KB/s (~5.7%). Meanwhile, every genuine exit held for 1–2 extra sweeps (200–400 ms) continues receiving live frame updates (~4 frames at `FRAME_MAX_MS=100 ms`), erasing the saving (`KB/cf` stays flat or worsens across every arm).

## 2. SpacetimeDB 2.14.1 Subscription & View Check

Consulted [subscriptions](https://spacetimedb.com/docs/clients/subscriptions/), [views](https://spacetimedb.com/docs/functions/views/), [performance](https://spacetimedb.com/docs/tables/performance/), [indexes](https://spacetimedb.com/docs/tables/indexes/), and [event tables](https://spacetimedb.com/docs/tables/event-tables/), cross-checked against pinned `v2.14.1` source (`docs/VIEWER_FLOOR.md` §5.2):
- **Public copy tables with RLS on indexed `viewer`** (`seen_body_copy`, `seen_character_copy`, `seen_fighter_copy`; `tables.rs:2436-2532`): evaluated incrementally via `SearchArguments` + `DeltaTableIndexes` on the single database thread (`eval_updates_sequential`, `txn_type="Update"`). Each sight-edge exit/re-entry costs 1 delete + 1 insert per copy table for that viewer only.
- **Per-user `ViewContext` views** (`seen_doing_{near,far}`, `heard_sounds`; `perception.rs:2653-2691`): no incremental views in 2.14.1 — any write re-runs the view whole inside the writing transaction (`call_views_with_tx`). `seen_doing` cost is tiny here (`0.91 ms/s` total); `heard_sounds` (subscribed by `living/game`, not `gate-load`) is driven by FOV exits into hearing range (`801/s` writes on `base-main`) and is already better solved by hearing buckets (`docs/VIEWER_FLOOR.md` §4) or off-thread delivery (`docs/BATTLE_DELIVERY_PATHS.md`).

## 3. Perception Parity (Players vs. Minds)

- **Players** run `perception::sweep_one` (`perception.rs:1351`) over `combat::viewers`, maintaining `perceived` (`tables.rs:2166`) with `kept = Some(keep_seen_m)` (`1.0 m`, `fov_margin_deg = 10°`). Player acts (`act.rs:881,1239`) and player `heed` (`perception.rs:1413`) read this kept set.
- **Minds and behaviour graphs** do **not** read `perceived`. `perceive.rs:983` (`sensed`), `brain.rs:375` (`Sensing::new` → `perception.rs:434`), `heed.rs:181,237`, witnessing (`perceive.rs:169,228`, `combat.rs:198,734`, `fold.rs:68`), and speech (`speech.rs:254,317,349`) all call `sight::sees` with **`kept = None/false`**.
- **Consequence:** adding more hysteresis only in `sweep_one` leaves mind scenes unchanged but **widens an existing player-vs-mind parity gap** (players keep seeing and targeting fighters that minds on the same tile already lost). Matching minds would require a persistent per-AI seen/streak set (~200+ fighters × 100+ neighbors), changing mind scenes, graph evaluations, and `det_compare` while adding WASM state/CPU cost.

## 4. Leaks by Exit Type

- **Occlusion (`!map.sight_clear` — walls, rock, shut gates, trees, hedges, brush, cliffs under `cover_sight_on`):** distance hysteresis (`within && sight_clear`, `sight.rs:143`) never leaks behind cover. Naive N-sweep (`sw-2-naive`) leaked **`146.1` occluded creature-sweeps/s**, delivering live motion/fighter/cue updates for up to 400 ms (`1.56 m` of running at `3.9 m/s`) behind opaque walls. **Occlusion exits must always remain immediate.**
- **FOV (`±70°+10°`, `±110°+10°`):** `sw-2-noocc` held **`650` out-of-FOV creature-sweeps/s** (~8 bodies/viewer). At `turn_rate = 6.0 rad/s` (`344°/s`, `skills.rhai:321`), 200–400 ms of grace exposes live strike windups **`69°–138°` further behind a turning player's back**, undermining `fov_on` backstabs (`docs/COMBAT.md`).
- **Distance (clear LOS inside FOV):** no wall-hack or backstab leak, only extra range and parity drift — and when both occlusion and FOV stay immediate (`sw-2-distonly`), saving is zero (`+0.5%` bytes).

## Evidence

- Prototype commit (scratch only, never for `main`): `sight-hysteresis-proto` `5a20d626b` (patch archived).
- Archive: `~/slop-evidence/sight-hysteresis-20261203.tar.zst` (49 MB, sha256 `b2083feec023ed4629a49d50c053e31ae39e825259be54a0ba3395c9ccc9ddbe`): `summary-all.json`, all 14 run `metrics.json`/`result.json`/`threads.json`/`module.log`, scripts, and prototype patch.
