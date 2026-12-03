# parity-phase1 caught up with main `3ba4aadda` (bond-decline, mind-pacing-test)

Follows 2026-12-02-2315-parity-phase1-main.md. Conflicts in `perceive.rs` (a mind's scene: "asked of you", "you are waiting on") and `mind/talk.rs` (talk's "between"), both over bond offers. Kept: bond-decline's offer handling whole (its wording, the `bond` ids). Changed in `prompt_parity`: main now has the player view `my_bond_offers` (an offer to one's character and its own, both ways), so a bond offer is no longer a fact without a player view, and under the law a mind keeps the bond offers in its scene and talk, and its grammar keeps `"suitor"` and `"courted"` (they read the same offer). `join_request` (no player view), `rhythm`, structure contents and the rest stay omitted. `prompts.rs`'s parity test, the verify-minds `prompts` case and its feature pages say so. Spark, private servers `slop-pp1c-stdb` (`127.0.0.1:3691`) and `slop-pp1c-deta` (det, copies on 3693–3694), SpacetimeDB 2.14.1, builds through `build-slot` on CPUs 0-4,10-14. No paid model calls.

| Check | Result |
|---|---|
| Bindings regenerated over the merged module | unchanged |
| `just living-check` | ok in 921 s, all 8 steps |
| det_compare, every parity law off, against main `3ba4aadda` (`--scripts … --seed cullet`): Cullet, `spawn_battle` 200, 16 players, 3,600 ticks | **identical** (3,600 ticks, 113 tables, 51,318 rows) |
| verify-core (`core-pp1c-030155`, default seed) | `perceived_can` 7/7, `outsider` 6/6, `perceived_commotion` 6/6, `perceived_holds` 10/10, `perceived_sound` 8/8, `perceived_private` 4/4, `bond_decline` 17/17 |
| verify-player `bond_decline.py` (`player-pp1c-031156`) | 13/13 |
| verify-minds (`minds-pp1c-031243`, fake model) | `prompts` 13/13 (law on: the incoming offer stays in "asked of you" with its `bond` id, `suitor`/`courted` stay, `about to release` gone); `bond-decline` pass |
| verify-client `run.py` (`client-pp1c-031601`) | `drive.py` 48/48, `cues.py` 23/23, `near_tier.py` 7/7, `motion_tables.py` 34/34, `combat_feed.py` 17/17, `lines_table.py` 18/18, `tick_marker.py` 5/5; cleanup confirmed |

Audits: every line removed against main is a removal of one of the seven branches, but for the three of the nightly entries; the changed files are the branches' files, `nightly_suite.py` and the validation records.

Evidence: `~/slop-evidence/parity-phase1-bond-20261203.tar.zst` (`.sha256` beside it).

**Not covered:** a real model's use of a bond offer under `prompt_parity`; the Cullet town det template; any parity law on in det.
