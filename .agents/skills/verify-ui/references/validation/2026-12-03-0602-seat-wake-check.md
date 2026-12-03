# seat-wake-check validation

Branch `seat-wake-check`, from `origin/main` `32674a941`.

## Root causes investigated

1. **Empty failure list (`([])`) on dev-box merge gate (`gate-1203050200`):**
   - **Reporting bug (`check.py`):** `wakes and max(a) < 5.0 and max(b) < 10.0` with detail `f"{wakes}"` evaluated to falsy `[]` and logged detail `([])` with no explanation when 0 seated spring wakes occurred in the seated window.
   - **Why 0 wakes occurred (`gate-1203050200/seat-on/client.log`):** at `OURS_FIXED` Far zoom (`height = 19.0`, `pitch = 58°`, `fov = 46°`), seated residents in the 2.2 m ring have projected head size ~11.2–12.5 px, just above `FarModels::far_below_px = 11.0`. Sitters only drop to Far LOD when bystanders bump them out of the 8-character near cap (`DEFAULT_CAP = 8`). In `gate-1203050200/seat-on`, three seated cloth entities (`2268v1`, `3664v1`, `2103v1`) never left the cap; the fourth (`2578v1`) went Far on Far 2, stayed bumped out on Near 2 by incumbent hysteresis (`+1.7 px` in `FarModels::rank`), and woke at `04:24:48.319` — 0.14 s after `sync:up` (`04:24:48.179`, `0.0°` at waking, `3.0°` after), outside `seated_log`.
2. **10.4° settle swing (`4840v1`) on `clip-gaze` (`ui-gztarget2/ui/seat-on-1`):**
   - `seat-on-1/frames.csv` shows a **155.01 ms** frame spike at `t = 21.521 s` (also reported as `worst 155.0 ms` in `island perf`), coinciding with frame 2 of `4840v1`'s wake (`00:13:00.519`, ~0.5 s after the spike).
   - Because `springwake` previously logged raw per-frame degrees without dividing by elapsed frame time, a 155 ms frame (9.3× a 60 Hz step, advancing `WAKE_EASE_S = 0.3 s` by >50% and running `MAX_STEPS = 3` physics steps in one frame) turned a smooth ~67°/s settle into a `10.4°` single-frame delta. `4840v1`'s clean `Far → Near` wake at normal frame times was `0.0°` at waking, `4.0°` after.

## Changes

- **`living/game/src/characters.rs` (`LIVING_GAME_PERF=springwake` diagnostic log only):** records `(turn_deg, now_s)` per stepped frame and logs peak angular rate `°/s` (`turn / dt.max(STEP)`) alongside the existing per-frame degrees. No physics, rendering, or gameplay change.
- **`.agents/skills/verify-ui/scripts/check.py` (`seat` scenario):**
  - Checks angular rate `< 600°/s` (exact equivalent of `10°` per 60 Hz step, falling back to `< 10°` if an older binary omits `°/s`). No assertion weakened.
  - Replaces the 5 s idle wait before `dump:renewed` with a 3rd `Far → Near` cycle (`notches:-30;wait:2;notches:30;wait:3`, same 5 s duration).
  - Retries an arm once (bounded, archiving attempt 1 to `seat-<arm>-attempt1/`) if the client joined and seated residents yet 0 seated springs woke.
  - Emits an explicit failure reason `no seated spring woke in the window (seated cloth entities: N, springwake lines in seated window: M, seated wakes outside window: K, attempts: A)` when `wakes` is empty.
- **`.agents/skills/verify-ui/features/seat.md`:** updated `wake` sub-feature description.
- `scene_gate.py`: unchanged (`seat` is not added to the flaky list because both root causes are fixed).

## Setup

- **Hardware and server:** Apple M4 Pro, macOS, Metal, Bevy 0.20.1, SpacetimeDB 2.14.1 (`http://127.0.0.1:3300`).
- **Assets:** pinned render set `~/slop-assets/3bc912330cf8` linked via `render_set.py link`.
- **Build:** release `living-game` and island wasm module built into private `~/.cache/seat-check-target` through `build-slot` (`BUILD_SLOTS=1`), deleted afterwards.
- **Scratch worlds:** `verify-ui-swk1` and `verify-ui-swk2` (island, fresh modules), both deleted via `verify.py cleanup`. No reference, play, or walk world was touched; no paid model call.

## Runs and results

| Run | World | Load (1m) | Condition | Result | `on` wakes (`deg`, `°/s`, attempts) | `off` wakes (`deg`, `°/s`, attempts) |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | `ui-swk1` | 9.38 | Normal | **PASS 20/20** | 6 wakes, max 2.5° / 125°/s (att 1) | 3 wakes, max 2.5° / 150°/s (att 1) |
| 2 | `ui-swk1` | 7.65 | Normal | **PASS 20/20** | 4 wakes, max 2.2° / 117°/s (att 1) | 5 wakes, max 3.2° / 180°/s (att 1) |
| 3 | `ui-swk1` | 5.83 | Normal | **PASS 20/20** | 4 wakes, max 2.0° / 101°/s (att 1) | 4 wakes, max 2.1° / 117°/s (att 1) |
| 4 | `ui-swk2` | 8.34 → 30.83 | 14 CPU workers + `nice -n 10` (p99 102–113 ms) | **PASS 20/20** | 3 wakes, max 5.6° / 137°/s (att 1) | 2 wakes, max **10.7°** / **198°/s** (att 1; old 10°/frame would have failed) |
| 5 | `ui-swk2` | 30.83 | 14 CPU workers + `nice -n 10` (21 fps, 158 ms spikes) | `on` PASS; `off` FAIL 19/20 | PASS | `2413v1`: 17.1° / 893°/s at frame 24 (~1.2 s post-wake, after 158 ms spike whipped hair collider; frames 0–22 ≤ 4.8°) |
| 6 | `ui-swk2` | 12.73 → 13.56 | 8 CPU workers + `nice -n 5` (~dev-box gate load 14.72, p99 12 ms) | **PASS 20/20** | 3 wakes, max 3.5° / 166°/s (att 1) | 3 wakes, max 2.3° / 104°/s (att 1) |

- **Forced no-wake test (`ui-swk2`, `seat-nowake`, shortened 0.5 s seated window with no Far → Near zoom):**
  - `verdict ok: False`
  - `verdict detail: no seated spring woke in the window (seated cloth entities: 4, springwake lines in seated window: 0, seated wakes outside window: 4, attempts: 2)`
- **Offline check on `gate-1203050200/seat-on/client.log`:**
  - `verdict ok: False`
  - `verdict detail: no seated spring woke in the window (seated cloth entities: 5, springwake lines in seated window: 8, seated wakes outside window: 7, attempts: 1)`
- **Unit tests:** `cargo test --release -p living-game` 269 passed, 0 failed (1 ignored); `drive.py --self-test` PASS.

## Not covered

- Other `verify-ui` render scenarios (`looks`, `hair`, `camera-faces`, `camera-lod`, `far`, `body-clock`).
- Full `just living-check` (excluded per task rules).
