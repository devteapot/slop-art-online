# parity-phase1 caught up with main `368db973d` (all parity laws off)

Follows 2026-11-27-1745-parity-phase1.md. `parity-phase1` merged origin/main `368db973d` (neural-body-clone-2, notice-remains-fast, gate-tick-load, nightly-scenes and the laptop's client work). Conflicts kept both sides: `Laws` has `outsider_parity` beside `body_delegate_on`, `body_lease_ms` and `body_brief_max_s` (their defaults, parses and `VALUE_ONLY` entries, 40, merged cleanly); `verify_minds.py` has `prompts` beside `delegate-body`. `nightly_suite.py` gains entries for `perceived_can`, `outsider`, `perceived_commotion`, `perceived_holds`, `perceived_sound`, `perceived_private` and verify-minds `prompts` (a `minds-*` driver entry); `plan` lists none unplanned and `selftest` passes. Spark, private servers `slop-pp1b-stdb` (`127.0.0.1:3691`) and `slop-pp1b-deta` (det, copies on 3693–3694), SpacetimeDB 2.14.1, builds through `build-slot` on CPUs 0-4,10-14. No paid model calls.

| Check | Result |
|---|---|
| Bindings regenerated over the merged module | unchanged |
| `just living-check` | ok in 1,451 s, all 8 steps |
| det_compare against main `368db973d` (`--scripts … --seed cullet`): Cullet, `spawn_battle` 200, 16 players, 3,600 ticks | first run: differs from tick 2412 in `last_look.max_structure` and `seen_structures` only (structure ids 4138 in the base copy, 244 in the candidate, positions equal: the sequence-skip artifact); the same pair again: **identical** (3,600 ticks, 113 tables, 50,501 rows) |
| verify-core scenes (`core-pp1b-223242`, default seed) | `perceived_can` 7/7, `outsider` 6/6, `perceived_commotion` 6/6, `perceived_sound` 8/8, `perceived_private` 4/4; `perceived_holds` stopped after 3/3 on a 20 s wait (law on, S just emptied by H, W's probe gave no answer); on a fresh world (`core-pp1bh-224332`) **10/10** |
| verify-minds `prompts` (`minds-pp1b-224700`) | 13/13 |
| verify-client `run.py` (`client-pp1b-224947`) | `drive.py` 48/48, `cues.py` 23/23, `near_tier.py` 7/7, `motion_tables.py` 34/34, `combat_feed.py` 17/17, `lines_table.py` 18/18, `tick_marker.py` 5/5; cleanup confirmed |

Audits: of the 112 lines the branch removes against main, all but the three of the nightly entries it rewrote are removals the seven branches make; the files it changes are the branches' files, `nightly_suite.py` and the validation records.

Evidence: `~/slop-evidence/parity-phase1-main-20261202.tar.zst` (`.sha256` beside it).

**Not covered:** the cause of the first `perceived_holds` timeout (not reproduced); det of the Cullet town template this round; any law on.
