# Why the 216 gate case collapses in a 30-minute run

Status: **diagnosis and mechanical fixes, 2026-11-23, Spark (X925).** The measuring code is on branches `growth-diag-main` (main's direct arm with the human-fighter driver) and `growth-fix-relay` (the recorded relay build with the fixes), never for main. The fixes are on `growth-fix`, on main `62fccc74b` (which has `humans-map`).

The gate case passes 60 s windows on X925 ([HUMAN_FIGHTER_COST.md](HUMAN_FIGHTER_COST.md) §9), but a 30-minute run degraded and then collapsed in both earlier tries: ticks/s by 5-minute block 59.7 → 58.3 → 57.3 → 56.1 → 52.8 → 16.5.

## Bottom line

**Two effects, both from corpses piling up in the battle's chunks and hot paths that walk every structure near a spot.** Each death leaves a `remains` structure where the body fell (`act.rs:3082`). A person's remains last 48 game hours in Cullet (`seeds/worlds/cullet/laws.rhai:273`), which is 96 real minutes. At the fixture's ~2 deaths a second, the battle's few chunks held ~3,000 remains by minute 24 of the window.

1. **The collapse is dusk, not a slow crash.** A Cullet day is 48 real minutes and the world starts at 07:00. Dusk eases in from 19:00 (`laws.rhai` `night_hours`), about 24–26 real minutes after the world is made, which falls at minute 22–24 of the window in every run.
   - **The path:** from dusk, Cullet's `glow(a)` law (`laws.rhai:131`) reads `a.actor.lit` for every target of every sight test.
   - **The cost:** each read, once per creature per tick, is `common::lit_at` (`common.rs:1289`). It called `structures_near(at, widest_light)`, which copies every structure in the chunks round the spot, corpses included, sorts them, and keeps the lamps.
   - **Measured, relay arm, minute 22 → 26 → 28:**
     - `sight.player_candidates` per call: 28 → 138 → 222 µs;
     - minds' `scene.sensed`: 54 → 2,351 → 1,614 µs;
     - `join.sweep`: 0.7 → 29 ms;
     - DB thread: 546 → 962 → 958 ms/s;
     - ticks/s: 55.2 → 12.3 → 12.7.
2. **The decline before dusk (59.9 → 55.7 ticks/s, DB 495 → 570 ms/s) is the same pattern by day, in smaller amounts.** These parts grow in step with the `structure` row count:
   - `known::remember_gates` (`known.rs:177`): every structure in 48 m sight copied to find the gates (`known.mark` 9 → 35 ms/s);
   - the skill context's `lit` (`act.rs:312`/`350` → `lit_at`), for skill checks (`act.skill_ctx` 9 → 26, `check.ctx` 5 → 18);
   - minds' and graphs' noticing over every structure in sight (`noticed.structures` 5 → 29; by design, it notices remains);
   - residents' calm evaluations (`wake.eval.calm` 23 → 55, `brain.after` 28 → 80, which holds `known.mark`).
3. **The tables that grow with the dead are mostly memory, not CPU.**
   - Every reader of `line_seen` (+7.6k rows/min), `skill_use` (+2.7k/min), `sex_seen` (+5.5k/min) and `familiar` (+3.1k/min, bounded per actor) goes through a btree index by observer or actor.
   - The server's rows scanned per minute stayed flat (~16 M/min) while the DB thread doubled.
   - The `character` walks are small: `combat::human()` (fixed on main by `humans-map`, ~1 ms a rebuild at 3,400 rows) and housekeeping's once-a-second count (~1 ms/s at 3,800 rows, fixed here).

**What is the fixture's and what a real battle does too.**
- **The fixture's:**
  - the rate, ~2 deaths a second for 30 minutes, each followed 3 s later by a fresh character (gate-load's battle role);
  - all of it in one plaza.
- **Real play does the same at its own rate:**
  - **Remains:** death is permanent, each death leaves remains for 96 minutes in Cullet, and a long battle at a city site builds them up.
  - **Dusk:** it comes every 48 minutes in every Cullet session. From dusk every sight test reads lamplight.
  - **The dead keep rows:** `line_seen` until the person plays another character, and `skill_use` (24 per character) forever.
- **A real 200-character battle with permanent death** leaves at most its own dead, about 200 remains rather than 3,000. The cost per remains was the same. With lamps and houses nearby, the copying of every structure was a cost before any remains.

## 1. Method

**The case:** HUMAN_FIGHTER_COST §6, Cullet: 100 human fighters plus 116 walkers.
- The players read `experience_copy`.
- `series.sh` flags as recorded, `--seconds 1800`, plus `--law tick_marker_on=true --tick-marker --law profile_detail=true`.

**Arms:**
- **Relay, as recorded:** npc-measure `b18402236`, the same binaries as `gate216-marker` (sha256 in `binaries.sha256`).
  - The relay is not on main; it needs the npc-measure/gate-remeasure prototype.
- **Main's direct arm:** main `c5056f2e5` plus gate-driver-main's human-fighter driver (`growth-diag-main` `cd589a5ea`).
- **Relay with the fixes:** `growth-fix-relay` `c2e410ff9`. That is the recorded build plus `humans-map` plus both `growth-fix` commits; the same gate-load and relay binaries.

**Per minute** (`prof.py`):
- A 10 s window with `set_profile` on (L2 spans, `profile_detail`), from second 20 of each minute.
- `/v1/metrics` snapshots before and after it: every table's rows and bytes, reducer wasm time, rows scanned, inserted and deleted, jemalloc, the server's thread CPU by name, cgroup memory.
- The 50 s between windows is unprofiled. Its ticks/s and DB-thread CPU are the figures in the tables.
- `spans.py` gives each window's spans in ms/s; `ticks.py` splits each tick's spans and compares the slowest 5% of ticks with all of them.

**Host:**
- Private `clockworklabs/spacetime:v2.14.1` (`slop-growth-diag`), pinned to the X925 cores 5–9 and 15–19. Drivers, samplers and the poller ran on the A725 cores.
- `battle.lock` held per series, `trial-activity.lock` shared per run.
- The server was stopped by SIGINT between runs, never forced, and its log read first.

**What disturbed the runs:**
- **Relay arm:** minute 9's load reached 26 from outside.
- **Main's direct arm:** an unpinned ML job of another project ran on the X925 cores from minute 2 to about 13. Its own fighters also killed 56 of Cullet's 64 minded residents by minute 13 (they aim at the nearest perceived person). So its growth before minute 14 is not comparable. It is reported as context only.

**Profiling's own cost:** L2 slows the profiled 10 s. The spans are read as relative growth, minute by minute, and the ticks/s and DB-thread CPU come from the unprofiled 50 s.

## 2. The relay arm, minute by minute (as recorded, npc-measure `b18402236`)

Spans are ms/s of profiled window. Ticks/s and DB thread are the unprofiled 50 s before each window. Rows are at the window's start.

| Min | Ticks/s | DB ms/s | Tick p99 ms | `tick` | `sight.player_candidates` | `scene.sensed` | `tick.wakes` | `brain.after` | `known.mark` | `noticed.structures` | `act.skill_ctx` | `check.ctx` | `join.sweep` | `housekeeping` | `structure` rows | `character` rows | `line_seen` rows | `skill_use` rows | `sex_seen` rows | jemalloc MB |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 59.86 | 495 | 12.9 | 409 | 30 | 14 | 43 | 28 | 9 | 5 | 9 | 5 | 1 | 1 | 261 | 405 | 14,807 | 5,156 | 8,349 | 348 |
| 3 | 59.38 | 501 | 13.74 | 412 | 30 | 9 | 52 | 36 | 11 | 8 | 12 | 6 | 1 | 1 | 509 | 655 | 30,676 | 11,089 | 18,443 | 380 |
| 5 | 58.88 | 516 | 13.32 | 412 | 31 | 10 | 51 | 39 | 14 | 10 | 13 | 7 | 1 | 1 | 769 | 907 | 47,131 | 16,898 | 30,042 | 408 |
| 7 | 58.76 | 514 | 18.14 | 423 | 29 | 12 | 62 | 47 | 16 | 15 | 16 | 9 | 1 | 1 | 978 | 1,121 | 60,788 | 22,039 | 39,122 | 443 |
| 9 | 57.51 | 518 | 19.67 | 420 | 30 | 9 | 61 | 47 | 19 | 14 | 17 | 9 | 1 | 1 | 1,223 | 1,364 | 76,151 | 27,472 | 49,201 | 467 |
| 11 | 57.82 | 520 | 20.41 | 414 | 29 | 9 | 64 | 52 | 21 | 17 | 18 | 10 | 1 | 1 | 1,468 | 1,607 | 91,724 | 33,129 | 54,405 | 486 |
| 13 | 57.3 | 535 | 23.94 | 424 | 29 | 8 | 74 | 59 | 23 | 20 | 20 | 12 | 1 | 1 | 1,710 | 1,848 | 107,187 | 38,726 | 64,236 | 505 |
| 15 | 57.31 | 530 | 22.64 | 440 | 29 | 9 | 76 | 64 | 26 | 23 | 22 | 14 | 1 | 1 | 1,965 | 2,102 | 123,656 | 44,568 | 74,655 | 526 |
| 17 | 55.99 | 557 | 28.38 | 439 | 29 | 8 | 77 | 66 | 29 | 21 | 24 | 15 | 2 | 1 | 2,180 | 2,319 | 137,195 | 49,387 | 83,572 | 549 |
| 19 | 56.38 | 548 | 25.99 | 457 | 29 | 9 | 82 | 73 | 32 | 26 | 27 | 16 | 1 | 1 | 2,426 | 2,561 | 152,864 | 55,005 | 89,108 | 578 |
| 21 | 56.69 | 542 | 24.93 | 449 | 29 | 8 | 87 | 77 | 33 | 28 | 27 | 17 | 1 | 1 | 2,671 | 2,805 | 168,292 | 60,532 | 98,595 | 606 |
| 22 | 55.21 | 546 | 32.77 | 467 | 30 | 7 | 87 | 78 | 36 | 26 | 31 | 18 | 1 | 1 | 2,789 | 2,926 | 175,960 | 63,401 | 100,581 | 621 |
| 23 | 55.69 | 570 | 30.4 | 447 | 29 | 7 | 88 | 80 | 35 | 29 | 26 | 18 | 1 | 1 | 2,912 | 3,050 | 183,814 | 66,180 | 105,378 | 623 |
| 24 | 36.98 | 760 | 56.83 | 583 | 31 | 8 | 109 | 83 | 38 | 28 | 43 | 21 | 1 | 3 | 3,041 | 3,173 | 191,893 | 69,088 | 107,333 | 633 |
| 25 | 14.43 | 948 | 116.85 | 737 | 130 | 188 | 275 | 82 | 32 | 31 | 30 | 19 | 48 | 3 | 3,156 | 3,292 | 199,614 | 71,849 | 112,356 | 643 |
| 26 | 12.31 | 962 | 93.92 | 720 | 143 | 230 | 263 | 60 | 27 | 19 | 30 | 20 | 57 | 3 | 3,276 | 3,412 | 206,978 | 74,772 | 111,047 | 651 |
| 27 | 12.23 | 941 | 98.82 | 716 | 226 | 149 | 237 | 58 | 28 | 15 | 30 | 20 | 58 | 3 | 3,406 | 3,538 | 214,934 | 77,513 | 109,296 | 660 |
| 28 | 12.69 | 958 | 99.69 | 749 | 232 | 148 | 236 | 59 | 29 | 16 | 30 | 20 | 35 | 2 | 3,524 | 3,658 | 222,310 | 80,232 | 113,640 | 667 |
| 29 | 11.96 | 967 | 106.04 | 714 | 244 | 125 | 212 | 62 | 29 | 17 | 30 | 21 | 62 | 3 | 3,642 | 3,773 | 230,056 | 82,934 | 114,226 | 674 |

- **Minute 9:** load 26 from outside, one minute.
- **Dusk:** from minute ~22 (19:00 world time); 20:00, half light, falls at about minute 24–25.
- **The collapse's minutes (24–29):** every per-call cost rises. The sight paths rise ×5–40: `sight.player_candidates` per call 28 → 222 µs at the same ~10.5k calls, and `scene.sensed` 54 → 1,614–2,351 µs.
- **Rows scanned:** the server's `spacetime_num_rows_scanned_total` stayed at 15.4–16.5 M a minute until the collapse, and fell with the ticks after it. The earlier `gate216-confirm` run read the same. The growth was not in table scans; it was in walks of module-memory copies of the chunk structure lists.

## 3. Main's direct arm (context)

| Min | Ticks/s | DB ms/s | Tick p99 ms | `tick` | `sight.player_candidates` | `scene.sensed` | `tick.wakes` | `brain.after` | `known.mark` | `noticed.structures` | `act.skill_ctx` | `check.ctx` | `join.sweep` | `housekeeping` | `structure` rows | `character` rows | `line_seen` rows | `skill_use` rows | `sex_seen` rows | jemalloc MB |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 58.56 | 573 | 13.85 | 422 | 31 | 16 | 43 | 27 | 8 | 6 | 9 | 5 | 0 | 3 | 260 | 402 | 14,982 | 5,463 | 7,161 | 373 |
| 3 | 34.83 | 766 | 30.33 | 499 | 32 | 5 | 46 | 31 | 11 | 8 | 16 | 6 | 0 | 5 | 511 | 629 | 30,193 | 10,856 | 5,642 | 426 |
| 5 | 33.68 | 780 | 31.39 | 509 | 30 | 5 | 54 | 33 | 13 | 9 | 19 | 7 | 0 | 4 | 740 | 861 | 44,928 | 16,146 | 12,459 | 466 |
| 7 | 31.72 | 791 | 32.25 | 516 | 29 | 4 | 55 | 36 | 15 | 9 | 23 | 9 | 0 | 5 | 984 | 1,104 | 60,336 | 21,511 | 18,715 | 483 |
| 9 | 27.79 | 834 | 44.49 | 456 | 24 | 3 | 52 | 32 | 16 | 7 | 26 | 10 | 0 | 4 | 1,227 | 1,334 | 75,499 | 26,794 | 14,587 | 598 |
| 11 | 32.45 | 701 | 35.32 | 489 | 32 | 1 | 41 | 30 | 21 | 1 | 26 | 12 | 0 | 5 | 1,449 | 1,540 | 88,279 | 31,595 | 4,313 | 675 |
| 13 | 41.28 | 726 | 15.82 | 406 | 28 | 0 | 32 | 30 | 21 | 0 | 21 | 12 | 0 | 4 | 1,675 | 1,765 | 102,956 | 36,669 | 46 | 735 |
| 14 | 57.89 | 509 | 14.22 | 373 | 25 | 0 | 28 | 29 | 21 | 0 | 18 | 11 | 0 | 4 | 1,796 | 1,889 | 110,194 | 39,291 | 46 | 732 |
| 15 | 58.01 | 530 | 13.81 | 369 | 25 | 0 | 30 | 29 | 21 | 0 | 19 | 11 | 0 | 3 | 1,910 | 2,001 | 117,610 | 41,810 | 46 | 739 |
| 17 | 57.14 | 542 | 13.98 | 386 | 25 | 0 | 31 | 31 | 23 | 0 | 21 | 13 | 0 | 4 | 2,141 | 2,232 | 132,520 | 47,222 | 46 | 752 |
| 19 | 57.69 | 556 | 15.01 | 393 | 25 | 0 | 33 | 33 | 25 | 0 | 23 | 14 | 0 | 4 | 2,385 | 2,477 | 148,175 | 52,675 | 52 | 783 |
| 21 | 57.62 | 555 | 14.28 | 388 | 25 | 0 | 35 | 35 | 27 | 0 | 24 | 15 | 0 | 4 | 2,634 | 2,727 | 163,555 | 58,116 | 56 | 792 |
| 23 | 55.58 | 554 | 15.13 | 398 | 24 | 0 | 38 | 37 | 28 | 1 | 26 | 17 | 0 | 4 | 2,860 | 2,950 | 178,692 | 63,435 | 84 | 794 |
| 24 | 50.5 | 626 | 20.76 | 451 | 24 | 0 | 43 | 40 | 32 | 0 | 32 | 19 | 0 | 5 | 2,991 | 3,077 | 186,413 | 66,078 | 86 | 798 |
| 25 | 21.13 | 844 | 114.46 | 538 | 289 | 32 | 70 | 23 | 19 | 0 | 21 | 15 | 0 | 3 | 3,110 | 3,200 | 194,843 | 69,031 | 87 | 819 |
| 26 | 17.87 | 876 | 60.3 | 674 | 377 | 60 | 85 | 24 | 20 | 0 | 23 | 16 | 0 | 3 | 3,230 | 3,322 | 202,351 | 71,821 | 247 | 852 |
| 27 | 18.42 | 898 | 57.39 | 692 | 447 | 0 | 36 | 25 | 22 | 0 | 23 | 16 | 0 | 4 | 3,358 | 3,445 | 210,197 | 74,507 | 357 | 889 |
| 28 | 18.24 | 898 | 53.57 | 689 | 427 | 42 | 81 | 26 | 22 | 0 | 23 | 19 | 0 | 3 | 3,469 | 3,556 | 217,492 | 77,121 | 371 | 911 |
| 29 | 17.68 | 900 | 54.42 | 700 | 427 | 40 | 78 | 26 | 22 | 0 | 22 | 17 | 0 | 4 | 3,593 | 3,683 | 225,290 | 79,878 | 393 | 933 |

- **Disturbed minutes 2–13:** an unpinned ML job of another project ran on the X925 cores. This arm's own fighters also killed 56 of the 64 minded residents by minute 13: gate-driver-main's battle role aims at the nearest perceived person, while the relay arm's aims from the relay stream. From minute 14 the residents' graphs are mostly gone.
- **The dusk step is the same:** `sight.player_candidates` 24 → 289 → 427 ms/s at minute 25–29, and the DB thread 554 → 900 ms/s. So the step is in the players' sweep (`lit_at` per target), not only in the minds.

## 4. The fixes

### 4.1 Mechanical: the same answers, no walk of every structure (`growth-fix` `e4a83859d`)

- **`common::lit_at`** walks a per-chunk list of the kinds that give light (`common::chunk_few(ctx, chunk, Few::Lights)`).
  - **How the list is kept:** drawn from the chunk's cached structure list, and drawn again when that list is (the same `Rc`) or the script revision changes. That is the pattern `common::chunk_warming` set for warmth (BATTLE_SCALE.md, "Warmth without copying").
  - **Why the answer is the same:** a light reaches no farther than the widest light, and `any` does not depend on order.
- **`known::remember_gates`** walks the gates in sight only (`common::few_near(.., Few::Gates)`).
  - **Why the order is the same:** nearest first, a stable sort of the same subsequence that the full list's stable sort gave.
- **Housekeeping's population count** walks the living through the `alive` index (main, `humans-map`), in id order.
  - **`stats.deaths`** reads a new private `census` row, counted in `act::die_unseen`, the only place a character dies, in the death's own transaction.
  - **Made once:** where the row is missing (a new world, or one from before this table), it is made by a walk of the dead through the index.
  - **Order:** the id order replaces the table's scan order for the old-age and life-stage loop. The two differ only when two such events fall in one second.

### 4.2 Retention: `line_seen` per person, not per character played (`growth-fix` `191ab3fc8`, reported before merge)

- **What `line_seen` holds:** the copies of a player character's last 64 experience lines that its client is shown.
- **What happened to the dead's rows:** they stayed for every character a person ever played, while the `experience` rows they copy already go at death (`act::forget_dead`).
- **The only reader:** `my_experience`, for the person's current character, which is the dead one until they play another (the death screen).
- **The change:** they now go in `perception::set_player` when the person plays another character, beside `outcomes::forget`, which is the same rule `act_outcome` follows (PERCEPTION.md, "Retention").
- **Not evidence:** a trial records experiences from `experience` while it runs (`trials.py`), and no tool reads `line_seen`.
- **Not det-identical** where a scene rejoins with a new character, since the table is hashed.

### 4.3 Proposed, not built

- **`skill_use` of the dead: keep** (the general coordinator's decision, 2026-11-23).
  - **Future work:** a bounded-retention design for long worlds. 24 rows for every character that ever lived grows without bound over months.
  - **Why keep:** it is read as evidence after the fact. `trials.py` reads `skill_use WHERE actor = S` at a trial's end, and `arena_report.py` builds exposures from it.
  - **What it is now:** bounded per character (`USES_KEPT`, 24), with no scan over it, about 260 B a row.
  - **If memory matters:** move a character's rows at death into a same-type history table (the archive pattern of the [tables page](https://spacetimedb.com/docs/tables/)), or have long runs export them to the journal.
- **Noticing and minds' scene structures over remains.** `brain::new_structures_in_place` and `perceive::select_scene_structures` walk every structure in sight by design, since remains are noticed and counted. A per-chunk count of stranger remains, or a structure revision per chunk instead of one global, would bound them. That changes no rule but needs its own known-answer check (`notice_delta_check` exists).
- **`sex_seen`:** a mind's row per person whose body it has seen, kept for the observer's life. It is memory by design, but it is unbounded per observer, unlike `familiar` (bounded per actor). Propose a bound by age like `familiar`'s, as a design decision.
- **The global structures revision.** Every death bumps `STRUCTURES_REVISION` and clears every chunk's cache and every viewer's cached scene structures (`perceive::scene_structures`). A per-chunk revision would keep the battle's neighbours' caches.

### 4.4 The follow-up (`growth-fix-2`, the general coordinator's decisions of 2026-11-23)

1. **The players' sweep order** (`4caac784d`): the due players are swept in id order, starting at `tick mod n` (`common::tick_rotation`, the bystander wakes' rule).
   - **Before:** they went in `combat::humans()`'s std `HashMap` order. On wasm32 that order follows memory addresses, so it differed between runs and builds (§5.2).
   - **Why a rotation:** a plain id order would put the lowest ids first in every tick, the bias fair-ties removed.
2. **Structures in sight without copying every row** (`b67061d42`). The same values in the same order:
   - Chunk caches hold `Rc<Structure>` (`common::ChunkList`), so `structures_near`, `few_near` and the filtered lists share rows. A graph's scene list (`brain.scene.structures`, which `brain.target` and `brain.nearest` build when first asked) no longer copies the thousands of remains in sight.
   - **Per-chunk invalidation:** remains made at a death or gone at their time invalidate only their own chunk's list (`invalidate_structures_in`). The structures revision moves as before.
   - **Noticing** (`notice_delta`) passes a whole chunk when every row in it would be passed one by one (`common::chunk_brief`):
     - its highest id is no newer than the last look's;
     - the box round its rows lies inside the last look's disc, with a 5 cm margin.
   - That chunk's ids in sight still count for the look's highest id. Only without the check laws, which list every passed row.
3. **`sex_seen` bounded like the knowledge it belongs to** (`38a30b878`, rules-visible):
   - a dead person's rows go when their remains are gone (`tick::expire_remains`, through a new index on `sex_seen.known`);
   - an observer's row about someone goes when `prune_familiar` forgets that creature.
4. **A mind-side cost found on the way** (changed later, on `mind-sex-seen-keyed`, 2026-11-26: the mind keeps a pair map from `sex_seen`'s row callbacks in its `Index` and reads the one row by `id`): the mind service subscribes to the whole `sex_seen` table and finds a pair with `conn.db.sex_seen().iter().find(..)` (`living/mind/src/mind.rs:640`).
   - That clones the whole SDK cache under its lock on every lookup, the pattern that collapsed battles before ([INPUT_LATENCY.md](INPUT_LATENCY.md#mind-dispatch-profile-fast-dispatch-2026-11-20)).
   - With the table now bounded it grows less. A keyed index in the mind's own `Index` would remove it.

## 5. The fixes measured at 30 minutes

**The clean run** (`long-relayfix2`, 11:41–12:12):
- the relay arm with `growth-fix-relay` `c2e410ff9`, the same flags as §2;
- host load 3.3–5.4, except a burst of outside work at minute ~19 (every core busy for about 2 minutes, load 34) and light outside load to minute ~25.

**The first try** (`long-relayfix`, 10:12–10:43) was disturbed from minute 11 to 25: two unpinned ML processes of another project ran at 100% each on the X925 cores the server uses. When they stopped at minute ~26, it held 57.4–57.9 ticks/s through dusk under full A725 load. Its record is kept, not used.

**On the step marker, the unprofiled 48 s of each minute only.** The `profile_detail` windows slow their own ticks. The method is `marker_steps.py` `e16a43e5e`, unmodified, in `unprof_marker.py`. The idle p99 is the X925 session's 17.88 ms (bound 18.38), since no idle world was run today.

| 5-min block | Recorded build: ticks/s, p99 ms, % over 25 ms | Fixed: ticks/s, p99 ms, % over 25 ms |
|---|---|---|
| 0–5 | 59.47, 17.63, 0.88 | 59.80, 17.62, 0.34 |
| 5–10 | 58.41, 17.68, 2.61 | 59.55, 17.60, 0.71 |
| 10–15 | 57.60, 17.81, 4.15 | 59.06, 17.56, 1.55 |
| 15–20 | 56.50, 17.82, 5.91 | 58.14, 17.74, 3.10 |
| 20–25 | 47.27, 84.56, 17.28 | 58.03, 17.80, 3.31 |
| 25–30 | 12.16, 118.35, 100 | 58.55, 17.67, 2.41 |

The recorded build reproduces the earlier finding (59.7 → 58.3 → 57.3 → 56.1 → 52.8 → 16.5).

**Per minute, the fixed build** (same columns as §2):

| Min | Ticks/s | DB ms/s | Tick p99 ms | `tick` | `sight.player_candidates` | `scene.sensed` | `tick.wakes` | `brain.after` | `known.mark` | `noticed.structures` | `act.skill_ctx` | `check.ctx` | `join.sweep` | `housekeeping` | `structure` rows | `character` rows | `line_seen` rows | `skill_use` rows | `sex_seen` rows | jemalloc MB |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 59.94 | 470 | 11.37 | 403 | 30 | 12 | 41 | 28 | 7 | 7 | 9 | 4 | 1 | 0 | 285 | 429 | 6,957 | 5,683 | 7,619 | 323 |
| 3 | 59.74 | 493 | 14.18 | 434 | 30 | 12 | 48 | 34 | 7 | 10 | 10 | 4 | 1 | 0 | 525 | 672 | 6,964 | 11,404 | 20,263 | 349 |
| 5 | 59.77 | 506 | 13.78 | 429 | 30 | 13 | 52 | 34 | 7 | 12 | 9 | 4 | 1 | 0 | 767 | 916 | 7,068 | 17,210 | 32,164 | 363 |
| 7 | 59.61 | 494 | 15.2 | 415 | 31 | 10 | 55 | 38 | 6 | 16 | 9 | 3 | 1 | 0 | 982 | 1,125 | 7,294 | 22,232 | 42,515 | 387 |
| 9 | 59.53 | 506 | 16.96 | 427 | 31 | 11 | 59 | 42 | 7 | 19 | 11 | 4 | 2 | 0 | 1,220 | 1,364 | 7,174 | 27,633 | 52,330 | 400 |
| 11 | 58.96 | 491 | 16.04 | 405 | 31 | 10 | 60 | 41 | 6 | 19 | 9 | 3 | 1 | 0 | 1,461 | 1,601 | 7,488 | 33,176 | 63,771 | 407 |
| 13 | 58.9 | 486 | 19.49 | 395 | 30 | 10 | 61 | 45 | 6 | 23 | 10 | 3 | 1 | 0 | 1,709 | 1,851 | 7,105 | 38,858 | 74,163 | 420 |
| 15 | 58.88 | 486 | 18.56 | 396 | 31 | 10 | 60 | 45 | 6 | 24 | 10 | 3 | 1 | 0 | 1,965 | 2,102 | 7,293 | 44,652 | 82,219 | 426 |
| 17 | 58.88 | 500 | 20.86 | 436 | 31 | 9 | 70 | 54 | 7 | 29 | 12 | 4 | 2 | 0 | 2,222 | 2,362 | 7,219 | 50,665 | 93,941 | 438 |
| 19 | 57.25 | 528 | 24.77 | 454 | 31 | 14 | 77 | 55 | 7 | 30 | 12 | 4 | 1 | 0 | 2,438 | 2,571 | 7,368 | 55,882 | 98,636 | 458 |
| 21 | 57.81 | 536 | 20.96 | 433 | 31 | 9 | 74 | 57 | 7 | 32 | 12 | 4 | 2 | 0 | 2,676 | 2,811 | 7,406 | 61,169 | 104,294 | 480 |
| 22 | 58.76 | 509 | 20.59 | 427 | 31 | 9 | 79 | 62 | 7 | 37 | 11 | 4 | 2 | 0 | 2,804 | 2,938 | 7,471 | 64,004 | 109,509 | 495 |
| 23 | 58.13 | 524 | 19.86 | 434 | 31 | 10 | 73 | 60 | 7 | 36 | 11 | 4 | 1 | 0 | 2,923 | 3,062 | 7,261 | 66,833 | 114,652 | 504 |
| 24 | 58.01 | 527 | 19.2 | 437 | 28 | 10 | 79 | 64 | 7 | 38 | 12 | 4 | 1 | 0 | 3,046 | 3,181 | 7,367 | 69,590 | 117,240 | 513 |
| 25 | 56.61 | 575 | 21.52 | 472 | 67 | 20 | 89 | 63 | 7 | 39 | 11 | 4 | 3 | 0 | 3,169 | 3,300 | 7,313 | 72,329 | 116,266 | 518 |
| 26 | 58.32 | 539 | 17.69 | 438 | 52 | 35 | 68 | 37 | 4 | 18 | 11 | 4 | 2 | 0 | 3,288 | 3,417 | 7,451 | 75,190 | 121,131 | 522 |
| 27 | 59.11 | 536 | 17.62 | 416 | 59 | 25 | 66 | 33 | 4 | 14 | 10 | 4 | 2 | 0 | 3,407 | 3,540 | 7,054 | 77,808 | 119,330 | 521 |
| 28 | 59.11 | 518 | 14.9 | 425 | 66 | 19 | 61 | 30 | 3 | 13 | 10 | 4 | 1 | 0 | 3,535 | 3,660 | 7,253 | 80,576 | 124,167 | 524 |
| 29 | 58.58 | 524 | 23.49 | 424 | 66 | 18 | 67 | 38 | 4 | 18 | 11 | 4 | 2 | 1 | 3,661 | 3,788 | 7,065 | 83,478 | 129,123 | 527 |

**What changed:**
- **No dusk collapse.** At minutes 26–29, with 3,288–3,661 structures, `sight.player_candidates` is 52–67 ms/s against 143–244, and `scene.sensed` 18–35 against 125–230. The DB thread is 518–539 ms/s against 941–967.
- **The day-time growers are flat:**
  - `known.mark` 7 → 7 (recorded 9 → 35);
  - `check.ctx` 4 → 4 (5 → 18);
  - `act.skill_ctx` 9 → 11 (9 → 26).
- **Memory:** `line_seen` holds 7.0–7.5k rows throughout (230k recorded), and jemalloc ends at 527 MB against 674.

**What still grows**, and keeps the case under the line after minute ~10:
- `noticed.structures` 7 → 38 ms/s;
- `brain.after` 28 → 64;
- `tick.wakes` 41 → 89.

These are minds' and graphs' noticing over every structure in sight (remains included, by design) and residents' calm evaluations (§4.3). Ticks/s falls about 1.7 over the run; the p99 stays within 17.8 ms.

### 5.2 det_compare (main `62fccc74b` against `growth-fix`, Cullet, 200 fighters plus 16 players, 1,800 ticks)

- **The control:** main against itself is identical (113 tables, every tick).
- **growth-fix against main:**
  - 112 of 113 tables are identical in every tick.
  - `seen_stock` differs only in its auto-increment ids. At the stop, its two differing rows are the same rows with ids 135 and 136 swapped: two players' sweeps in one tick inserted theirs in the other order.
- **Why the order moves:**
  - The order of the players' sweeps in a tick is the iteration order of `combat::humans()`'s std `HashMap` (`perception.rs:1127`). Its hash keys come from std's per-thread `RandomState` counter, which every `HashMap` or `HashSet` made in the instance advances.
  - **Variant B,** main plus one unused `HashMap::new()` in `lit_at`, gives the same difference with the same two hashes at tick 8.
  - **Variant A,** the light and gate change alone without the housekeeping part, also gives it.
  - The base's own hash at that tick also swapped between runs. So this is the comparison's sensitivity to the sweep order, not a rule's result.
- **growth-fix's own new map:** its cache is a `BTreeMap` for this reason (`fab19a631`).
- **Proposed separately:** a deterministic sweep order, a per-tick rotation over the id-sorted players (on `growth-fix-2`). A plain id order would bring back the low-id-first bias that fair-ties removed.

**After the rebase onto main `6b71513d5`** (heed merged; growth-fix `655fb7550`), the same fixture, two runs each:
- **growth-fix against main: identical, both times** (113 tables, all 1,800 ticks).
- **Main against a byte-identical copy of itself: not identical, both times.** Only `seen_stock` ids differ, the same rows once the id is ignored.

So the `seen_stock` difference is the sweep-order noise of the comparison itself, found between copies of one binary too.

**On growth-fix-2**, a fixture with many remains: `det_compare prepare --remains 1500`, which spawns 1,500 fighters where the battle will be and kills them first. Then the battle of 200 with 16 players, Cullet, 1,800 ticks, 61k rows compared:

| Base | Candidate | Result |
|---|---|---|
| sweep rotation (`4caac784d`) | a byte-identical copy, twice | identical both times: the order noise is gone |
| sweep rotation | + structures without copies (`b67061d42`) | identical: what is noticed and what minds' scenes hold are unchanged |
| sweep rotation | + `sex_seen` bounded (`38a30b878`) | identical in 30 s: no remains expire and no familiarity is evicted in that time; see verify-core `sex_seen_bound` |

### 5.3 Checks

- **`just living-check`:** ok, 2,716 s on `c4ffa3559`, then ok again in 786 s on the final code (`fab19a631`).
- **Bindings:** regenerated with the pinned image, a one-off `docker run` of `clockworklabs/spacetime:v2.14.1` as `LIVING_GENERATE_CMD`. Only `census_table.rs`, `census_type.rs` and `mod.rs` change.
- **verify-core `laws` on a `cullet-laws` world** (`core-gf-laws2`):
  - 15 parts pass, 1 skipped, the same staging skip as its last passing record (2026-11-13).
  - At night, someone standing in lamplight is seen from 28 m (21 m off), that is `lit_at` through the lights list. A carried light is seen from 48 m, and the dark's sight is 14 m.
  - The scene's own check of the installed script compared the overlay with the authority's appended world-law values included, and failed at its second check. It now compares without them (`install_script.without_world_laws`).

- **verify-core `known_ground` and `nav_belief`** (default seed, `core-gf-1`): both pass. They cover the gates remembered through `few_near`.
- **verify-player** (`player-gf-1`, default seed; `player-gf-3`, island):
  - `outcomes.py` passes, 14 checks: a death and the next join, the `set_player` path that now drops the former character's lines.
  - `combat.py --scene death --fresh` on an island world passes 4 of 4, twice: death, told, codes, and rejoin with a new identity and only the newcomer's kit.
  - On the default seed (`player-gf-1`) the death scene's player was never killed (its staging; `features/combat.md` runs it on `--seed island`).
- **verify-client `run.py`** (`client-gf-1`, `client-gf-2`): 44 parts pass in each run.
  - The private-table inventory check passes with `census` listed.
  - One timing-bound part failed in each, a different one each time, and each passed in the other run.
    - "combat feed scoped to its viewer": player-2's feed rows, kept 4 s, were gone before its probe while builds ran alongside; recorded twice before in `history.md`.
    - "per-character queries": the AI character's `routine_stat` rows within a 2 s probe.
- **Not covered:**
  - a paid model run;
  - the game client UI;
  - a scene that watches a lamp burn out (as before, `features/goods.md`);
  - main's direct arm with the fixes at 30 minutes;
  - the final 30-minute re-measure on main after all three fixes land (the coordinator's).

## 6. SpacetimeDB documentation and source consulted

- **Pages** (version 2.0.0 as shown on 2026-11-23; the pinned server is 2.14.1):
  - [Tables](https://spacetimedb.com/docs/tables/): "organize data by access pattern"; the archive pattern ("Move old records to an archive table while keeping the same schema").
  - [Performance](https://spacetimedb.com/docs/tables/performance/): "prefer indexed lookups over full table scans"; "Archive or delete old records".
  - [Indexes](https://spacetimedb.com/docs/tables/indexes/): prefix and trailing-range filters on multi-column btrees.
  - [Automatic migrations](https://spacetimedb.com/docs/databases/automatic-migrations/): adding a table is allowed; `census` is a new private table, so no column changes and no client disconnects.
- **The tables page also says:** "tables keep their data resident in memory". So growth in `line_seen`, `skill_use` and the other tables of the dead is memory held for the database's life.
- **Source** (tag `v2.14.1`, `crates/table/src/table_index/same_key_entry.rs`): a non-unique btree key keeps its rows in a `SmallVec` up to 512 entries and a `HashSet` beyond. So the rows under one key, such as `alive = true`, come in no fixed order. Housekeeping therefore sorts the living by id.
- **Design implications:**
  - Per-chunk lists in module memory, not new tables, for the light and gate reads. They follow the chunk cache, which follows the `structure` table through `invalidate_structures`.
  - One new private one-row table for the dead count.
  - No subscription, view or client-facing table changes.

## 7. Data paths

| Path | Reads | Writes | Index | Recipients | Rate | Retained |
|---|---|---|---|---|---|---|
| `lit_at` | the chunk's cached structures, filtered once per chunk-list revision | none | `structure.chunk` (cache fill) | none | per creature per tick from dusk (glow law), per skill check | module memory, per chunk |
| `remember_gates` | the chunk's cached gates | `remembered` as before | as before | none (private) | per look | as before |
| housekeeping count | the living (`character.alive` = true), the `census` row | `stats` as before | `alive` btree | none (private) | 1 Hz | one row |
| `die_unseen` | `census` | `census` +1 | pk | none | per death | one row |
| `set_player` | `line_seen` (`by_observer_shown`, the old character, both values) | deletes them | `by_observer_shown` | the person's `my_experience` (already moved) | per join with another character | ≤ 64 rows per person |

## 8. Spark X925 relay re-measure after both growth fixes

On 2026-11-26, the Cullet relay arm at `e2cb6cbec` used 100 human fighters and 116 walkers,
with profiling off and the server marker on. The relay accepted 216 clients. The fighters
sent 302.4 inputs/s, with 3,570 deaths and 3,566 rejoins in the measured window.
The private SpacetimeDB 2.14.1 server ran on CPUs 5–9 and 15–19 (X925). The driver,
clients, relay and samplers ran on CPUs 0–4 and 10–14 (A725).

The same-session idle reference had 64 residents, no load clients, 60.01 ticks/s and
17.909 ms marker p99. The bound from the unchanged `marker_steps.py` at `e16a43e5e`
was 18.409 ms. First two idle attempts were rejected for load rises of 2.34 and 1.40
and outside activity on X925.

| 5-min block | Recorded build §5: ticks/s, p99 ms, % over 25 ms | Earlier fixed build §5 | Relay 1, host-disturbed | Relay 2, host-disturbed | Relay 3, host-disturbed |
|---|---|---|---|---|---|
| 0–5 | 59.47, 17.63, 0.88 | 59.80, 17.62, 0.34 | 56.26, 33.919, 6.606 | 56.72, 33.886, 5.760 | 56.49, 33.939, 6.173 |
| 5–10 | 58.41, 17.68, 2.61 | 59.55, 17.60, 0.71 | 54.81, 34.235, 9.317 | 55.49, 34.216, 7.953 | 54.91, 34.144, 9.040 |
| 10–15 | 57.60, 17.81, 4.15 | 59.06, 17.56, 1.55 | 54.41, 34.261, 10.012 | 55.07, 34.155, 8.771 | 54.33, 34.326, 10.234 |
| 15–20 | 56.50, 17.82, 5.91 | 58.14, 17.74, 3.10 | 54.30, 34.272, 10.278 | 54.35, 34.315, 10.200 | 53.73, 34.513, 11.292 |
| 20–25 | 47.27, 84.56, 17.28 | 58.03, 17.80, 3.31 | 54.72, 34.170, 9.468 | 53.88, 34.336, 11.106 | 52.93, 34.571, 12.828 |
| 25–30 | 12.16, 118.35, 100 | 58.55, 17.67, 2.41 | 55.10, 34.103, 8.712 | 54.18, 34.296, 10.546 | 53.93, 34.416, 10.935 |

Relay 1 measured 54.93 ticks/s, 34.169 ms p99 and 9.051% of intervals over 25 ms.
It missed all three cadence thresholds (59.9 ticks/s, 18.409 ms, 0.5%).
Zero of 30 one-minute windows passed. Cadence held above 54 ticks/s in all five-minute
blocks despite the late decline in the recorded build. Host load started at 3.60
and ran at 5.93–12.75 in the measured window, ending at 7.52 with a 6.82 rise
above its running minimum. Snapshots placed Frostmarsh PID 3493788 and Python
PID 3393902 on the X925 cores.

Relay 2 measured 54.95 ticks/s, 34.210 ms p99 and 9.025% over 25 ms. It also
missed all three thresholds, with zero of 30 one-minute windows passing. Load
started at 3.83 and ranged from 5.31 to 13.61 in the measured window. It ended
at 7.35 with an 8.30 rise above its running minimum. The same outside PIDs
showed X925 activity.

Relay 3 measured 54.39 ticks/s, 34.339 ms p99 and 10.041% over 25 ms.
It missed all three thresholds, with zero of 30 one-minute windows passing.
Load started at 3.89, ranged from 6.32 to 16.65, and ended at 9.36.
Its maximum rise was 10.33. The same outside PIDs showed X925 activity.
All three relay runs are diagnostic evidence. The quiet-start deadline
passed during Relay 3, and the battle lock was released at 18:01:13 CET.
All six private server stops exited 0 after SIGINT. The optional memory-off arm was omitted.

From first to last in-window sample, server RSS rose from 867.0 to 1,022.6 MiB,
server cgroup memory from 968.1 to 3,158.8 MiB (3,340.4 MiB peak), and combined
relay/checker/client RSS from 84.7 to 134.9 MiB. The gate-load processes grew
from 762.9 to 919.7 MiB RSS. SpacetimeDB table-row gauges showed
`character` 280 → 3,728, `structure` 130 → 3,591, `line_seen` 3,564 → 6,710,
`sex_seen` 4,635 → 85,859 and `skill_use` 1,694 → 81,856.
In Relay 2, server RSS rose from 783.4 to 981.3 MiB (984.4 MiB peak)
and cgroup memory from 886.3 to 3,391.0 MiB (3,580.7 MiB peak). Table gauges
showed `character` 280 → 3,752, `structure` 128 → 3,604, `line_seen` 3,620 → 6,878,
`sex_seen` 4,572 → 97,277 and `skill_use` 1,837 → 82,564.

In Relay 3, server RSS rose from 833.4 to 988.6 MiB (993.7 MiB peak)
and cgroup memory from 944.9 to 3,363.7 MiB (3,597.2 MiB peak). Table gauges
showed `character` 280 → 3,755, `structure` 132 → 3,617, `line_seen` 3,653 → 7,211,
`sex_seen` 4,676 → 90,979 and `skill_use` 1,691 → 82,750.

The 60-second and five-minute cuts and all changed gauges are in
`relay-{1,2,3}.long_windows.json`. All three runs were entirely unprofiled, so
`relay-{1,2,3}.unprof_marker.json` covers all 300 seconds of each block.
The raw runs, host samples, build and analysis are archived in
`~/slop-evidence/gate216-growth-remeasure-20261126.tar.zst` with a SHA-256 file beside it.

## 9. Spark X925 re-measure interrupted by Frostmarsh (2026-11-26)

Build `9b55342ac` combines current main `fa2dbc3a6` with the relay
prototype descended from `b18402236` and both growth fixes. The source
used by the measurement binaries is identical to `02c4d94b0`. The later
upstream merge updates the separate mind service. Cullet was compiled in,
bindings were regenerated with SpacetimeDB 2.14.1, and `just living-check`
passed. The loaded fixture used 100 scripted human fighters, 116 walkers
and owner marker subscriptions. The private server ran on X925 CPUs
5–9 and 15–19. The driver, relay and sampling processes ran on A725 CPUs
0–4 and 10–14. Detailed profiling and paid inference were off.

The 60 s idle control passed host-quality checks at **60.00 ticks/s**,
**17.909 ms marker p99** and **0.000% over 25 ms**. The unmodified
`marker_steps.py` at `e16a43e5e` gives a loaded-arm p99 limit of
**18.409 ms**, alongside the fixed 59.9 ticks/s and 0.5% over-25-ms limits.

The relay attempt started at 20:59:22 CET. During measurement, 1-minute
load rose by 4.33 from its running minimum, from 1.56 to a peak of 5.89.
At 21:21:21 CET the guard saw Frostmarsh-related compiler PID `636462`
and stopped the attempt after approximately 21m 17s of measured traffic.
Later preflights found intermittent Frostmarsh build and Python activity.
At 21:48:41 CET the retry preflight recorded Frostmarsh server PID
`706732` and Python PID `706179`. The coordinator confirmed both the
server and GPU daemon had restarted and stopped the series.

The cadence figures below are diagnostic. The start comes from the first
detail load sample and the end from the last marker before the interruption.
Rates use counted server markers because the driver stopped before writing the
final reducer-counter sample. The host-load rule disqualifies the attempt.

| Window | Ticks/s | Marker p99 ms | Over 25 ms | Numerical line |
|---|---:|---:|---:|---|
| 0–5 min | 59.91 | 18.034 | 0.150% | meets |
| 5–10 min | 59.56 | 19.630 | 0.694% | misses |
| 10–15 min | 59.59 | 19.140 | 0.649% | misses |
| 15–20 min | 59.43 | 20.675 | 0.909% | misses |
| 20–21.28 min | 59.17 | 32.366 | 1.189% | misses |
| Entire partial window | 59.59 | 19.185 | 0.636% | misses |

Four of 21 complete 60 s windows met the numerical line. The first
20 minutes stayed at 59.43–59.91 ticks/s, above the 53.73–56.49 range
in the corresponding blocks of §8's disturbed runs. The first four
blocks are close to the earlier fixed build in §5, with higher p99
intervals in this attempt. The interruption came before the original
dusk collapse in §5. Neither loaded arm has a clean 30-minute verdict,
and the memory-off arm did not start.

The table shows gauges nearest each five-minute checkpoint and the last
sample. The structure gauge combines remains and other structures.

| Table sample min | RSS sample min | Server RSS MiB | Structure | Character | Line seen | Sex seen | Skill use | Experience | Experience copy |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0.30 | 0.13 | 824.3 | 156 | 295 | 6,290 | 5,264 | 2,570 | 15,040 | 6,090 |
| 5.30 | 4.97 | 886.3 | 768 | 910 | 7,169 | 28,226 | 16,814 | 33,850 | 6,878 |
| 10.30 | 9.97 | 910.5 | 1,373 | 1,516 | 6,933 | 56,442 | 30,807 | 36,533 | 6,816 |
| 15.30 | 14.97 | 940.7 | 1,960 | 2,100 | 7,321 | 80,895 | 44,541 | 37,559 | 7,018 |
| 20.30 | 19.97 | 972.4 | 2,557 | 2,699 | 7,034 | 91,975 | 58,386 | 37,200 | 6,950 |
| — | 21.13 | 973.6 | — | — | — | — | — | — | — |

The idle and relay worlds were paused, confirmed by SQL and deleted.
The retry server had an empty database list. All three private servers
exited 0 after SIGINT. The battle lock was released at **21:49:11 CET**.
The raw evidence, partial-window analyses, RSS and table-row CSVs, build
logs and binary hashes are in `~/slop-evidence/gate216-clean-remeasure-20261126.tar.zst`
with a SHA-256 sidecar.

## 10. Spark X925 relay re-measure on current main (2026-11-27)

The Cullet relay build `5dfab0cef` merges `origin/main` `0ad2e13da` into the
previous measurement branch (§9), which descends from the relay prototype
`b18402236`. It includes main's growth and retention fixes, including
the familiar and seen-structure limits, far-handle death cleanup,
relation-fight pruning, and draining tracked skill uses. The relay uses
the delivery laws in §8 and keeps main's defaults for the other laws.
Bindings were regenerated with SpacetimeDB 2.14.1 and `just living-check`
passed. The arms differ by `memory_off=1`, which
suppresses players' witness lines about others' fights in the tick.

The pinned SpacetimeDB 2.14.1 server ran on X925 CPUs 5–9 and 15–19 with
a fresh private database per arm. The driver, relay and sampling processes
ran on A725 CPUs 0–4 and 10–14. The Docker-managed loopback proxy retained
its host affinity. The loaded arms each used 100 human fighters,
116 walkers and the driver's two owner clock connections. Each run had a
20 s warm-up. The 60 s idle control had zero added fighters, humans or
walkers. World rules and seed residents continued throughout. Detailed
profiling and model calls were off.

The gate requires at least 59.9 ticks/s, a server-marker p99 no higher than
max(17.5 ms, idle p99 + 0.5 ms), and at most 0.5% of intervals over 25 ms.
Idle measured 59.99 ticks/s, 17.861 ms p99 and
0.000% over 25 ms, setting the p99 bound to
**18.361 ms**. Whole-run tick rate comes from the server counter.
Block and one-minute rates come from counted server markers.
The marker analysis is `e16a43e5e`, unchanged.

| Window | §5 recorded | §5 earlier fixes | Relay 2 | Relay 3 | Memory off |
|---|---:|---:|---:|---:|---:|
| 0–5 min | 59.47 / 17.63 / 0.88% | 59.80 / 17.62 / 0.34% | 59.77 / 18.279 / 0.379% · fail | 59.72 / 18.292 / 0.463% · fail | 59.92 / 18.074 / 0.139% · pass |
| 5–10 min | 58.41 / 17.68 / 2.61% | 59.55 / 17.60 / 0.71% | 59.46 / 20.074 / 0.835% · fail | 59.41 / 20.936 / 0.954% · fail | 59.78 / 18.169 / 0.368% · fail |
| 10–15 min | 57.60 / 17.81 / 4.15% | 59.06 / 17.56 / 1.55% | 59.31 / 32.427 / 1.113% · fail | 58.34 / 33.304 / 2.794% · fail | 59.70 / 18.365 / 0.480% · fail |
| 15–20 min | 56.50 / 17.82 / 5.91% | 58.14 / 17.74 / 3.10% | 59.09 / 32.794 / 1.484% · fail | 58.20 / 33.463 / 3.030% · fail | 59.85 / 18.107 / 0.251% · fail |
| 20–25 min | 47.27 / 84.56 / 17.28% | 58.03 / 17.80 / 3.31% | 59.00 / 32.850 / 1.554% · fail | 58.16 / 33.454 / 3.072% · fail | 59.76 / 18.111 / 0.374% · fail |
| 25–30 min | 12.16 / 118.35 / 100% | 58.55 / 17.67 / 2.41% | 59.36 / 30.180 / 1.028% · fail | 58.34 / 33.320 / 2.703% · fail | 59.82 / 18.142 / 0.295% · fail |
| Whole run | — | — | 59.33 / 32.070 / 1.065% · fail | 58.70 / 33.175 / 2.159% · fail | 59.81 / 18.139 / 0.318% · fail |
| 60 s windows passing | — | — | 0/30 | 1/30 | 6/30 |

Cells give ticks/s, p99 in ms and the percentage of intervals over 25 ms.
§5 uses the unprofiled portions of each minute on the earlier builds. §8's
three disturbed runs gave 54.39–54.95 ticks/s whole-run, with p99
34.169–34.339 ms and 9.025–10.041% of steps over 25 ms. The interrupted
§9 relay attempt measured 59.59 ticks/s, 19.185 ms p99 and 0.636% over
25 ms in 21.28 minutes, with 4 of 21 minute windows meeting its numerical
line. Its host-load rise of 4.33 disqualified that attempt.

Both valid relay runs missed all three whole-run limits. Memory off
passed p99 and the over-25-ms limit and missed tick rate by 0.09 ticks/s.
It met the line in the opening five-minute block and in 6 of 30 individual
minutes. The third five-minute memory-off block exceeded the p99 bound by
0.004 ms. None of today's valid runs showed the dusk collapse from §5.
At 25–30 minutes, they held 58.34–59.82 ticks/s, versus 12.16 on the
recorded build and 58.55 with the earlier fixes. The valid relay runs'
p99 climbed above 30 ms from minute 10 onward. The Nov 26 partial relay
run stayed below 21 ms through the first four complete blocks, with
higher cadence in each of those blocks.

At the last table sample, there were 3,643–3,661 structures, close to
the 3,661 in §5 at minute 29. Retained skill uses stayed around 8,000
after minute 5, versus 83,478 at minute 29 in §5 and 58,386 by minute
20.3 in §9. The memory-off run peaked at 850.4 MiB RSS, versus
933.1 and 1,021.6 MiB for the valid relay runs. These fresh-world samples
show growth over 30 minutes. An operating range for a longer world
remains unmeasured.

The row counts and RSS below use the nearest observed sample to each
five-minute checkpoint.

**Relay 2.** The driver recorded 302.00 fighter
inputs/s and 3,595 fighter deaths, with 3,589
rejoins. The relay accepted 216 clients. The fresh-world
server RSS samples and table-row gauges follow. `structure` includes remains
and other structures. The server exports their combined row count in this
gauge.

| Table sample min | RSS sample min | Server RSS MiB | Character | Structure | Line seen | Sex seen | Skill use | Experience | Experience copy | Familiar | Far handle | Relation fight |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0.25 | 0.08 | 803.7 | 291 | 144 | 5,792 | 5,345 | 2,504 | 14,017 | 5,581 | 5,540 | 2,148 | 379 |
| 5.25 | 4.92 | 860.1 | 886 | 738 | 6,916 | 29,498 | 7,754 | 34,466 | 6,830 | 29,920 | 2,778 | 437 |
| 10.25 | 9.92 | 898.1 | 1,483 | 1,342 | 7,222 | 54,152 | 8,030 | 36,980 | 7,066 | 54,593 | 2,766 | 414 |
| 15.25 | 14.92 | 894.4 | 2,081 | 1,937 | 7,199 | 81,741 | 7,972 | 38,273 | 7,132 | 82,209 | 2,780 | 470 |
| 20.25 | 19.92 | 923.0 | 2,681 | 2,544 | 7,119 | 81,502 | 8,131 | 36,372 | 6,944 | 81,814 | 2,509 | 417 |
| 25.25 | 24.92 | 933.1 | 3,296 | 3,159 | 7,315 | 78,490 | 8,449 | 36,710 | 7,123 | 78,853 | 2,394 | 465 |
| 29.25 | 29.92 | 930.3 | 3,780 | 3,643 | 6,828 | 77,798 | 8,184 | 36,117 | 6,727 | 78,215 | 2,445 | 449 |

Peak in-window server RSS was 933.1 MiB.
Server cgroup memory ranged from 911.2 MiB at the first sample
to 2,452.8 MiB at the last, with a 3,270.0 MiB peak.

**Relay 3.** The driver recorded 302.10 fighter
inputs/s and 3,624 fighter deaths, with 3,620
rejoins. The relay accepted 216 clients. The fresh-world
server RSS samples and table-row gauges follow. `structure` includes remains
and other structures. The server exports their combined row count in this
gauge.

| Table sample min | RSS sample min | Server RSS MiB | Character | Structure | Line seen | Sex seen | Skill use | Experience | Experience copy | Familiar | Far handle | Relation fight |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0.30 | 0.14 | 874.4 | 297 | 154 | 5,989 | 5,499 | 2,601 | 14,418 | 5,766 | 5,694 | 1,983 | 333 |
| 5.30 | 4.97 | 924.5 | 910 | 765 | 6,999 | 32,360 | 7,880 | 33,503 | 6,848 | 32,780 | 2,719 | 503 |
| 10.30 | 9.97 | 971.5 | 1,516 | 1,370 | 6,901 | 60,845 | 7,996 | 37,315 | 6,750 | 61,293 | 2,753 | 435 |
| 15.30 | 14.97 | 966.9 | 2,122 | 1,978 | 7,008 | 90,077 | 8,083 | 37,321 | 6,935 | 90,537 | 2,768 | 392 |
| 20.30 | 19.97 | 1,006.9 | 2,722 | 2,577 | 7,273 | 99,615 | 8,236 | 38,697 | 7,147 | 99,943 | 2,778 | 443 |
| 25.30 | 24.97 | 1,001.4 | 3,336 | 3,191 | 7,161 | 101,492 | 8,434 | 39,926 | 6,936 | 101,834 | 2,861 | 439 |
| 29.30 | 29.97 | 1,017.2 | 3,809 | 3,661 | 6,730 | 102,247 | 8,335 | 39,951 | 6,661 | 102,645 | 2,961 | 482 |

Peak in-window server RSS was 1,021.6 MiB.
Server cgroup memory ranged from 987.7 MiB at the first sample
to 2,602.4 MiB at the last, with a 3,638.7 MiB peak.

**Memory off.** The driver recorded 301.70 fighter
inputs/s and 3,589 fighter deaths, with 3,583
rejoins. The relay accepted 216 clients. The fresh-world
server RSS samples and table-row gauges follow. `structure` includes remains
and other structures. The server exports their combined row count in this
gauge.

| Table sample min | RSS sample min | Server RSS MiB | Character | Structure | Line seen | Sex seen | Skill use | Experience | Experience copy | Familiar | Far handle | Relation fight |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0.30 | 0.14 | 762.5 | 297 | 153 | 4,324 | 5,181 | 2,589 | 12,723 | 4,193 | 5,374 | 2,057 | 330 |
| 5.30 | 4.97 | 798.8 | 900 | 757 | 6,374 | 29,814 | 8,078 | 30,749 | 6,295 | 30,256 | 2,806 | 461 |
| 10.30 | 9.97 | 813.4 | 1,498 | 1,359 | 6,520 | 53,161 | 8,123 | 31,595 | 6,408 | 53,614 | 2,649 | 547 |
| 15.30 | 14.97 | 847.0 | 2,116 | 1,977 | 6,090 | 71,056 | 8,126 | 31,689 | 6,051 | 71,492 | 2,365 | 449 |
| 20.31 | 19.97 | 839.8 | 2,702 | 2,570 | 6,401 | 72,123 | 8,040 | 30,897 | 6,321 | 72,416 | 2,122 | 475 |
| 25.31 | 24.97 | 833.8 | 3,291 | 3,167 | 6,638 | 58,769 | 7,968 | 29,146 | 6,580 | 59,077 | 1,792 | 433 |
| 29.31 | 29.97 | 828.1 | 3,774 | 3,653 | 6,435 | 57,687 | 7,979 | 28,680 | 6,300 | 58,032 | 1,731 | 458 |

Peak in-window server RSS was 850.4 MiB.
Server cgroup memory ranged from 853.7 MiB at the first sample
to 2,353.8 MiB at the last, with a 2,353.8 MiB peak.

X925 preflights sampled each core for 150 s. Each launch had under 10%
mean busy on every X925 core and 1-minute load below 4. Frostmarsh checks
stayed clear. The original in-window raw-load rule rejected the first idle
control and the first two relay runs. The coordinator clarified that the
loaded fixture's own activity can raise host load. For the loaded arms the
disturbance test therefore uses attributable outside X925 CPU time.

The table pairs consecutive 30 s snapshots and counts the change in a
thread's whole-second CPU counter if both processor observations were on
X925. The private server, its loopback proxy and driver are fixture work.
The acceptance cutoff used here is at most 0.15 outside cores on average
and at most 0.35 in any paired window, across 10 authority cores.
Unassigned time is the gap to per-CPU aggregate busy sampled each second.
Thread migration, short-lived processes, whole-second counters and kernel
activity limit attribution. The respective raw-load rises were 26.89, 5.92, 4.47 and 4.83.

| Attempt | X925 busy mean, cores | Fixture mean | Outside mean | Outside 30 s peak | Unassigned mean | Host verdict |
|---|---:|---:|---:|---:|---:|---|
| relay-1 | 1.091 | 0.706 | 0.244 | 0.532 | 0.141 | rejected |
| relay-2 | 0.866 | 0.684 | 0.140 | 0.266 | 0.042 | valid |
| relay-3 | 0.840 | 0.688 | 0.136 | 0.299 | 0.016 | valid |
| memory-off-1 | 0.787 | 0.629 | 0.134 | 0.332 | 0.025 | valid |

The first relay attempt had outside work from the concurrent
`slop-bond-decline-20261127` and `slop-psp-stdb` servers on X925.
The host also ran `slop-bond-decline-det-tpl-x` and
`slop-bond-decline-det-tpl-y` and Cargo builds during its load spikes.
It measured 59.07 ticks/s, 32.862 ms p99 and 1.507% over 25 ms.
The second idle control was the session baseline. Its load rise was
0.47, after 1.29 on the first idle attempt, with another server observed
on X925 during the first control. The rejected runs are in the archive.

Whole-host runner sampling began at the end of relay 3. It has no
earlier coverage. The difference from paired fixture process CPU
counts includes other CPU activity and kernel work.

- Relay 3 had 30 s of coverage. Mean host busy was 1.595 cores, with
  1.240 attributable to the fixture and 0.354 remaining.
- Memory off had 1,771 s of coverage. Mean host busy was 1.462 cores,
  with 1.240 attributable to the fixture and 0.223 remaining. The sampler
  found zero GitHub runner processes in either covered period.

The battle lock was released at `2026-11-27T16:56:24+01:00` after the last private
server shutdown. The archive contains host preflights and 30 s process
snapshots, the driver and server logs, build hashes, block and minute
verdicts, RSS samples at 10 s and all table-row gauges at 60 s. All six
private servers exited 0 on SIGINT. Each created world was paused,
checked by SQL, and deleted.
See `~/slop-evidence/gate216-relay-20261127.tar.zst` and its
SHA-256 sidecar. This series tests server cadence and growth on the relay
prototype with scripted inputs. It leaves full product acceptance open.

## 11. Spark X925 re-measure after notice-remains-fast (2026-12-02 to 2026-12-03)

Cullet relay build `1d244a96c` merges main `368db973d`, including
`524f7f8ab` (notice-remains-fast), into the §10 measuring branch.
The merge preserves the chunk helpers, tick rotation, remains fast path
and chunk brief's in-memory ID index. It keeps main's authorization in the
public input reducers and the measuring branch's internal NPC hooks.
Bindings were regenerated with the pinned SpacetimeDB 2.14.1 image.
See the official [reducer](https://spacetimedb.com/docs/functions/reducers/)
and [index](https://spacetimedb.com/docs/tables/indexes/) guidance. This
merge did not add a new database index or subscription for the fix.

The 60 s idle world had no added fighters, humans or walkers. Each loaded
arm ran 100 human fighters and 116 walkers for 30 minutes. The driver
used two owner watcher connections as in §10. All arms ran with a 20 s
warm-up, no detailed profiling and no model calls. The private authority
ran on X925 (5–9, 15–19), and the drivers, relay and samplers ran on A725
(0–4, 10–14). The second loaded arm suppressed player witness lines
with `memory_off=1`. Every arm started from a fresh world.

The preregistered line is ≥59.9 ticks/s, marker p99 ≤max(17.5 ms, idle
p99 + 0.5 ms), and ≤0.5% of intervals over 25 ms. Idle was
**60.00 ticks/s, 17.902 ms p99,
0.000% over 25 ms**, giving a **18.402 ms** bound.
Whole runs use the server counter for ticks/s. Blocks and 60 s windows
count markers. The marker analyzer from `e16a43e5e` is unchanged.

| Window | Relay + marker | Relay + marker + memory off |
|---|---:|---:|
| 0–5 min | 59.71 / 18.238 / 0.491% · FAIL | 59.88 / 18.019 / 0.200% · FAIL |
| 5–10 min | 59.49 / 19.743 / 0.812% · FAIL | 59.73 / 18.143 / 0.458% · FAIL |
| 10–15 min | 59.45 / 20.374 / 0.880% · FAIL | 59.75 / 18.168 / 0.402% · FAIL |
| 15–20 min | 59.23 / 32.459 / 1.244% · FAIL | 59.68 / 18.742 / 0.536% · FAIL |
| 20–25 min | 59.12 / 32.682 / 1.427% · FAIL | 59.58 / 19.299 / 0.683% · FAIL |
| 25–30 min | 59.31 / 32.256 / 1.113% · FAIL | 59.62 / 19.608 / 0.632% · FAIL |
| Whole | 59.39 / 22.279 / 0.994% · FAIL | 59.70 / 18.412 / 0.485% · FAIL |
| Passing 60 s windows | 1/30 | 2/30 |

Cells report ticks/s, p99 in ms, and the share over 25 ms.

The two valid November 27 relay runs measured 59.33 and 58.70 ticks/s,
with p99 at 32–33 ms from about minute 10. Memory off measured 59.81
ticks/s with 18.14 ms p99. Its idle-based bound was 18.361 ms.

- **Relay** changed by +0.06 ticks/s versus the faster prior relay run. Final 5-minute p99 was 32.256 ms. The driver recorded 302.10 fighter inputs/s, 3610 deaths and 3605 rejoins.
- **Memory off** changed by -0.11 ticks/s versus the prior memory-off run. Final 5-minute p99 was 19.608 ms. The driver recorded 302.70 fighter inputs/s, 3589 deaths and 3582 rejoins.

The relay's first five-minute block above 30 ms p99 started at minute 15, versus minute 10 in both November 27 relay runs. The lower whole-run p99 does not mean the late tail disappeared. This re-measure does not attribute the remaining tail to any particular authority path.

**Relay.** Server RSS was 846.5 → 998.9 MiB, peaking at 1004.0 MiB.
Server cgroup memory was 964.4 → 2593.0 MiB, peaking at 3320.5 MiB.

| Sample min | character | structure | line_seen | sex_seen | skill_use | experience | experience_copy | familiar | far_handle | relation_fight |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0.33 | 301 | 156 | 6,036 | 5,365 | 2,614 | 14,982 | 5,929 | 5,556 | 1,974 | 339 |
| 5.33 | 917 | 773 | 6,812 | 33,205 | 7,768 | 33,904 | 6,619 | 33,639 | 2,561 | 396 |
| 10.33 | 1,514 | 1,370 | 7,140 | 60,107 | 7,823 | 36,976 | 6,984 | 60,563 | 2,615 | 413 |
| 15.33 | 2,115 | 1,969 | 6,957 | 83,504 | 7,858 | 37,467 | 6,789 | 83,957 | 2,554 | 501 |
| 20.33 | 2,721 | 2,579 | 7,118 | 90,959 | 8,224 | 38,271 | 6,959 | 91,310 | 2,583 | 341 |
| 25.33 | 3,317 | 3,173 | 7,178 | 91,925 | 8,217 | 40,413 | 7,057 | 92,335 | 2,717 | 441 |
| 29.33 | 3,799 | 3,659 | 7,058 | 94,630 | 8,294 | 39,662 | 6,885 | 95,109 | 2,822 | 421 |

**Memory off.** Server RSS was 874.1 → 962.3 MiB, peaking at 969.1 MiB.
Server cgroup memory was 968.3 → 2619.7 MiB, peaking at 2619.7 MiB.

| Sample min | character | structure | line_seen | sex_seen | skill_use | experience | experience_copy | familiar | far_handle | relation_fight |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0.32 | 297 | 151 | 4,718 | 5,179 | 2,701 | 13,468 | 4,546 | 5,369 | 2,059 | 414 |
| 5.32 | 910 | 762 | 6,068 | 32,959 | 7,833 | 31,542 | 5,927 | 33,391 | 2,861 | 412 |
| 10.32 | 1,509 | 1,364 | 6,087 | 58,587 | 8,086 | 32,579 | 5,995 | 59,034 | 2,816 | 481 |
| 15.32 | 2,093 | 1,946 | 6,224 | 85,542 | 8,433 | 33,817 | 6,168 | 86,001 | 2,820 | 533 |
| 20.32 | 2,702 | 2,559 | 6,560 | 95,944 | 8,397 | 35,444 | 6,326 | 96,266 | 2,821 | 454 |
| 25.32 | 3,296 | 3,156 | 6,782 | 96,769 | 8,311 | 37,003 | 6,682 | 97,135 | 3,035 | 464 |
| 29.32 | 3,773 | 3,633 | 6,493 | 96,743 | 8,283 | 36,195 | 6,257 | 97,165 | 3,003 | 426 |

The table counts are the nearest samples to the five-minute checkpoints.
The `structure` gauge does not separate remains from other structures.
Thirty-minute RSS and row growth do not establish a bounded long-run
operating range.

The preflight recorded 150 s of X925 per-CPU samples and GPU utilization,
with `nvidia-smi` snapshots. In-window CPU disturbance was judged by
outside X925 CPU time, not load average. The §10 method uses paired 30 s
process snapshots and can miss migration and short-lived work. The
outside CPU limits are 0.150 cores on average and 0.350 cores in any
pair. The GPU preflight and measurement limit was 5% utilization.
The dedicated Docker loopback proxy's threads were pinned to A725
before each window, separately from the server container.

- `idle-1` had 0.067 outside X925 cores on average and a 0.067-core 30 s peak. GPU 60 samples, peak 0%.
  Marker evidence is `evidence/runs/idle-1/ticks-watch.csv` in the archive.
- `relay-2` had 0.147 outside X925 cores on average and a 0.332-core 30 s peak. GPU 1799 samples, peak 0%.
  Marker evidence is `evidence/runs/relay-2/ticks-watch.csv` in the archive.
- `memory-off-2` had 0.121 outside X925 cores on average and a 0.299-core 30 s peak. GPU 1800 samples, peak 0%.
  Marker evidence is `evidence/runs/memory-off-2/ticks-watch.csv` in the archive.

Contaminated attempts were excluded without a cadence verdict: memory-off-1, relay-1.
- `relay-1` had 0.165 outside X925 cores on average and a 0.299-core 30 s peak.

The initial memory-off attempt was stopped on a measured 0.366-core outside peak. Its intermediate battle lock release was `2026-12-03T00:41:00+01:00`. The coordinator paused six abandoned scratch worlds on the two competing test servers. The memory-off retry acquired the lock again and repeated the quiet preflight. The accepted relay retry was retained under the same X925 disturbance limits.

The battle lock was released at `2026-12-03T01:14:48+01:00`. Raw evidence and analyses
are in `~/slop-evidence/gate216-remains-fast-20261202.tar.zst` with a SHA-256 sidecar.
This is a scripted authority cadence and growth measurement, not full
product acceptance.

### Timing of intervals over 25 ms

This follow-up uses the accepted windows and the unchanged marker
deduplication and consecutive-tick rules. It assigns each interval to
its earlier server dispatch timestamp. The 500 ms bins use absolute
server time modulo 500 ms. Minute bins use time since the start of the
measurement window. Counts reconcile to 1,062 / 106,893 intervals for
relay and 521 / 107,468 for memory off.

| Interval start modulo 500 ms | Relay | Memory off |
|---|---:|---:|
| 0–50 ms | 90 | 39 |
| 50–100 ms | 124 | 55 |
| 100–150 ms | 100 | 52 |
| 150–200 ms | 96 | 51 |
| 200–250 ms | 119 | 67 |
| 250–300 ms | 99 | 45 |
| 300–350 ms | 108 | 54 |
| 350–400 ms | 114 | 57 |
| 400–450 ms | 82 | 37 |
| 450–500 ms | 130 | 64 |

Each phase bin contains about 10,700 measured intervals. Late steps occur
in every bin. The peaks hold only 12.2% and 12.9% of each arm's late
steps, and moving the timestamp to the end of the gap shifts the peaks.
Of successive late-step gaps, 37 of 1,061 (relay) and 10 of 520 (memory
off) were within 25 ms of 500 ms. This does not show a dominant
wall-clock 500 ms phase. It does not rule out a wake schedule with its
own phase or a wake that takes effect across ticks.

| Elapsed minute | Relay | Memory off |
|---:|---:|---:|
| 1 | 5 | 2 |
| 2 | 16 | 4 |
| 3 | 28 | 9 |
| 4 | 17 | 7 |
| 5 | 22 | 14 |
| 6 | 29 | 11 |
| 7 | 33 | 19 |
| 8 | 33 | 31 |
| 9 | 26 | 12 |
| 10 | 24 | 9 |
| 11 | 25 | 13 |
| 12 | 35 | 10 |
| 13 | 33 | 15 |
| 14 | 24 | 13 |
| 15 | 40 | 21 |
| 16 | 37 | 13 |
| 17 | 35 | 22 |
| 18 | 50 | 19 |
| 19 | 43 | 21 |
| 20 | 56 | 21 |
| 21 | 35 | 24 |
| 22 | 56 | 29 |
| 23 | 60 | 17 |
| 24 | 41 | 18 |
| 25 | 61 | 34 |
| 26 | 68 | 37 |
| 27 | 23 | 16 |
| 28 | 36 | 20 |
| 29 | 35 | 22 |
| 30 | 36 | 18 |

The second half contains 672 of relay's 1,062 late steps and 331 of
memory off's 521, about 63% in both. Both peaked in minute 26 (68 and 37).
In relay, 211 late steps were in runs of at least two consecutive late
intervals, versus 72 in memory off. Grouping by starts no more than
500 ms apart instead gives 578 and 165 steps in multi-step bursts.
Most late steps were not on adjacent ticks.

Within ±1 s of elapsed minute boundaries, relay had 31 late intervals
out of 3,568 (0.87%), and memory off had 10 of 3,588 (0.28%). UTC
wall-clock minute boundaries had somewhat higher rates, 46 of 3,553
(1.29%) and 25 of 3,576 (0.70%), but accounted for fewer than 5% of
late steps in either arm. No recurring elapsed-minute boundary spike
accounts for the late tail.

The dispatch markers do not label authority systems or split execution
from queue wait, and these unprofiled arms have no span records. The
500 ms histogram cannot assign any late step to bystander wakes.
Attribution would require a separate matched diagnostic with tick IDs
on named phase spans, wake timestamps and counts, and ideally reducer
execution and queue timing, correlated to the unchanged marker. It
should retain an unprofiled control to check the instrumentation cost.

### Per-minute cadence and growth

Intervals are assigned to the minute containing their earlier server
dispatch marker, including intervals that end in the following minute.
The structure and RSS gauges use the nearest available in-window
sample to each minute's midpoint, independently. These are point
samples, not minute averages.

| Elapsed min | Relay late | p99 ms | Structures | RSS MiB | Memory-off late | p99 ms | Structures | RSS MiB |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0–1 | 5 | 18.027 | 156 | 859.9 | 2 | 17.989 | 151 | 882.5 |
| 1–2 | 16 | 18.084 | 285 | 884.5 | 4 | 18.063 | 283 | 894.0 |
| 2–3 | 28 | 18.945 | 410 | 888.9 | 9 | 18.043 | 405 | 898.8 |
| 3–4 | 17 | 18.265 | 528 | 896.5 | 7 | 17.995 | 526 | 891.7 |
| 4–5 | 22 | 19.023 | 648 | 897.6 | 14 | 18.053 | 643 | 896.3 |
| 5–6 | 29 | 20.217 | 773 | 903.3 | 11 | 18.192 | 762 | 901.7 |
| 6–7 | 33 | 20.604 | 894 | 933.5 | 19 | 18.150 | 881 | 901.9 |
| 7–8 | 33 | 20.522 | 1,006 | 941.8 | 31 | 19.344 | 996 | 905.2 |
| 8–9 | 26 | 18.612 | 1,127 | 949.1 | 12 | 18.017 | 1,122 | 908.6 |
| 9–10 | 24 | 19.131 | 1,245 | 952.5 | 9 | 18.025 | 1,245 | 909.4 |
| 10–11 | 25 | 18.730 | 1,370 | 956.1 | 13 | 18.071 | 1,364 | 914.5 |
| 11–12 | 35 | 21.263 | 1,492 | 956.0 | 10 | 18.024 | 1,480 | 930.6 |
| 12–13 | 33 | 20.976 | 1,611 | 956.0 | 15 | 18.099 | 1,593 | 937.0 |
| 13–14 | 24 | 19.489 | 1,728 | 956.0 | 13 | 18.286 | 1,706 | 939.5 |
| 14–15 | 40 | 32.428 | 1,846 | 954.1 | 21 | 18.699 | 1,838 | 942.7 |
| 15–16 | 37 | 32.161 | 1,969 | 954.8 | 13 | 18.259 | 1,946 | 944.5 |
| 16–17 | 35 | 22.279 | 2,092 | 956.1 | 22 | 19.086 | 2,071 | 942.8 |
| 17–18 | 50 | 32.514 | 2,207 | 973.2 | 19 | 18.995 | 2,197 | 944.4 |
| 18–19 | 43 | 32.573 | 2,331 | 985.9 | 21 | 18.926 | 2,313 | 942.2 |
| 19–20 | 56 | 32.913 | 2,458 | 994.0 | 21 | 18.617 | 2,439 | 941.7 |
| 20–21 | 35 | 21.739 | 2,579 | 998.1 | 24 | 19.339 | 2,559 | 943.1 |
| 21–22 | 56 | 32.658 | 2,694 | 1000.6 | 29 | 20.413 | 2,685 | 961.3 |
| 22–23 | 60 | 32.902 | 2,815 | 1001.5 | 17 | 18.594 | 2,808 | 963.2 |
| 23–24 | 41 | 32.430 | 2,936 | 1002.0 | 18 | 18.392 | 2,921 | 967.4 |
| 24–25 | 61 | 33.133 | 3,056 | 1004.0 | 34 | 21.129 | 3,045 | 969.1 |
| 25–26 | 68 | 33.058 | 3,173 | 1001.5 | 37 | 32.033 | 3,156 | 968.4 |
| 26–27 | 23 | 19.515 | 3,294 | 996.9 | 16 | 19.334 | 3,279 | 966.8 |
| 27–28 | 36 | 28.547 | 3,415 | 994.3 | 20 | 19.489 | 3,399 | 964.2 |
| 28–29 | 35 | 22.653 | 3,542 | 997.6 | 22 | 19.755 | 3,515 | 962.8 |
| 29–30 | 36 | 29.426 | 3,659 | 997.7 | 18 | 18.650 | 3,633 | 962.1 |

The pattern is consistent with a growing workload amplifying the tail,
but neither structure count nor RSS explains a fixed threshold. Relay
first reached 32 ms minute p99 at 14–15 min, when structures went from
1,728 to 1,846 across the aligned samples and RSS actually dipped from
956.0 to 954.1 MiB. At comparable structure counts, memory off stayed at
18–19 ms. Both arms peaked in late-step count at 25–26 min, then improved
in the following minute while structure counts continued to grow. Relay
p99 went from 33.058 to 19.515 ms and memory off from 32.033 to 19.334 ms.
RSS was slightly lower in both, but it had already peaked a minute
before the late-step count peak. Neither a shared row-count threshold
nor a shared RSS threshold explains the onset and recovery.

Pooling minutes 14–26 did not reveal a dominant absolute 500 ms phase.
The busiest 50 ms bin held 71 of 582 relay late steps (12.2%) and 39 of
276 memory-off late steps (14.1%), and the busiest bins differed.
Memory off did have a local concentration in its peak minute (13 of
37 in the 200–250 ms bin), but relay did not share that peak phase.
This is evidence against a sustained wall-clock phase lock, not a
direct test of bystander wakes. Growth, elapsed world conditions and
the changing workload co-vary here. Establishing causation or an
interaction requires tick-linked wake measurements and a comparison
that varies starting structure load independently of elapsed time.

## Evidence

- **Runs:** `~/slop-growth-diag/out/runs/{long-relay,long-main,long-relayfix,smoke-main}/`. Each holds `prof.jsonl`, `spans.json`, `ticks.json`, `mem.jsonl`, `cores.jsonl`, `ticks-watch.csv` (the marker), `battle-viewers.json` and the replica's module logs. Plus `out/driver.log` and the server logs.
- **Archive:** `~/slop-evidence/growth-diag-20261123.tar.zst` (sha256 beside it).
- **Tools:** `prof.py`, `spans.py`, `ticks.py`, `diag.py`, `table.py`, `driver.sh` and `driver-b.sh`, in the archive.
