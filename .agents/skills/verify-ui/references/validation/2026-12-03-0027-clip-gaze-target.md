# clip-gaze target validation

Branch `clip-gaze`, merged with `origin/main` `434f4f550` (head-stage). This record follows [2026-12-03-0010-clip-gaze](2026-12-03-0010-clip-gaze.md). The numbers are in [docs/CHARACTERS.md, "The target: `gaze_target_deg`"](../../../../../docs/CHARACTERS.md#the-target-gaze_target_deg-clip-gaze-laptop-2026-12-03).

**The change:**
- The clip bake's gaze levelling aims at `gaze_target_deg` (in `clips.json`; +8 is a placeholder) rather than at 0.
- The client's feet log gains `head_pitch`, the drawn head's pitch.

There is no authority, rules, table, reducer, view or subscription change.

## Setup

- **Hardware and server:** Apple M4 Pro, macOS, Metal, Bevy 0.20.1. SpacetimeDB 2.14.1 at `http://127.0.0.1:3300`.
- **Client:** a release build of the branch, through `build-slot` (`BUILD_SLOTS=1`), `CARGO_TARGET_DIR=$HOME/.cache/clip-gaze-target`. The island module was built into `$HOME/.cache/clip-gaze-target-wasm`.
- **Assets:**
  - **The stills and strips:** dev-box's pinned set `3bc912330cf8` (main `434f4f550`; `render_set.py check` passes on its files, and reports the set stale only because this branch changes generator inputs). `lookdev` was a folder of links to the set's files, with `anim/own-clips.{glb,clips.json}` the value's bake. `textures`, `envs/*` and `characters/looks.json` were linked to the set, and `lookdev/strands.png` from the main checkout. A first pass, on `a7c606d204bb`, is kept as well. The two sets' character types, pages and look book are byte-identical; they differ in one outfit style (`kerchief.glb`), the clip files and small_city buildings.
  - The head-stage heads are a generator under `living/tools/blender/found/`, whose mixes only the asset view opens. They are not drawn as town residents yet, so the residents wear the set's composed looks.
  - **The look-dev ramp:** `own-man` was built with `CLIPS=none gen_person.sh man`.
- **Bakes:** `GAZE_TARGET_DEG=<0|4|8|12> ONLY=present LOD=near gen_person.sh clips=man`, with `KIMODO_DIR` at the laptop's library home (0 of 84 entries missing) and a Pillow and numpy venv. Each bake has 87 clips.
- **Scratch worlds:** `verify-ui-gztarget` to `verify-ui-gztarget6` (island, fresh module), each deleted through `verify.py cleanup`. The first world paused itself on its inactivity lease between drives. Per the harness, it was cleaned up and a fresh one launched.
- **No reference, play or walk world was used, and no model was called.**

## Drives

- **The final stills and strips** are `target-t<deg>` and `strip-t<deg>` on `verify-ui-gztarget4` (set `3bc912330cf8`). The exception is `target-t0`, from `verify-ui-gztarget6`:
  - **What went wrong:** in the first drive on a fresh world, residents #2 and #3 turned to each other and stayed so, twice (`verify-ui-gztarget4` `target-t0-turned`, `verify-ui-gztarget5`).
  - **The re-shoot:** `verify-ui-gztarget6` ran a +8 warm-up drive first, then t0.
  - **The first pass,** on `a7c606d204bb`, is on `verify-ui-gztarget` (stills) and `verify-ui-gztarget3` (strips).
- **`target-t<deg>`**, one per value:
  - **Scene:** residents #2 and #3 are held 2.5 m in front of the player, facing the camera, at noon. They are turned to face the camera again before each zoom stop, since town life turns them.
  - **Stills:** Middle idle and talk, Far idle (zoom 0, an eye 19 m up), and Near idle and talk. Each is in Classic and Look-dev from one moment (`light:`).
  - **Talk:** an admin `mind_say` by both residents.
  - **The walker:** a second player (verify.py's player identity) walks toward the camera and stops. Its feet log line carries `head_pitch`.
- **`walkstop-t<deg>`** (`verify-ui-gztarget`): four more walk → stop runs per value (walks of 1.6 to 2.5 s), feet log only.
- **`strip-t<deg>`**: the walk → stop strip per value. It starts 13 m north and stops about where the residents stand, with a still every 0.25 s from 0.75 s before the stop to 2.25 s after.
- **`check.py look-walk seat`** (`verify-ui-gztarget2`), with the +8 bake:
  - **First run:** 119 passed, 1 failed. The failure was `seat: on: seated springs wake (Far → Near) where they were drawn (under 5° at waking) and settle without a swing (under 10° a frame)`, with one frame of spring `4840v1` at 10.4°.
  - **The same `seat` again:** 20 of 20 passed. It is a margin case under the 10° limit and has not been seen before. It is noted here, not excused.

## Results

- **Drawn pitch matches the bake** at every value: standing is the baked `idle`'s mean, ±0.5°. Walking is the baked walk's mean, ±0.2°.
- **Walk → stop**, 6 runs per value (the 4 repeats, plus the stills and strip drives on `3bc912330cf8`):
  - **From the stop on,** no frame moves the head more than 1.3°. The larger steps, up to 3.9° a frame, come before the stop, in the gait.
  - **When the client crossfades to idle,** the head stays between −3.2 and +3.2° of the target.
  - **When it plays `walk_stop`** (7 of the 24 runs), the head rises to the target +6.3° for about 0.4 s. That is the take's own motion, the same at every value.
- **foot_slide** (the look-dev ramp, t0 and t8 interleaved, two runs each): every band's slide agrees within the runs' spread, and the floors match.

Evidence, in the main checkout's `.local/living/clip-gaze/target/`:

- `t{0,4,8,12}/`: the bakes, their logs, `gaze.txt`, `marker_check.txt` and `clips_compare`;
- `crosscheck.txt`: `gaze_check.py` against `head_pitch.py`, all 87 clips;
- `pitch-table.txt` and `walkstop.txt`;
- `stills/`: the sheets and the walk strip;
- `verify/`: the drives;
- `check-t8.txt` and `check-t8-seat2.txt`;
- `../foot_slide/target/`;
- `tools/`.

## Not covered

- The other render-group scenarios (`looks`, `hair`, `camera-faces`, `far`) with the new bakes.
- The VRoid bases' clips (`gen_anim.sh`), which take the target from the same `clips.json`.
- A rebuilt render set: `animate.py`, `clips.json` and `gen_person.sh` are generator inputs, so the pinned set reads stale until dev-box rebuilds it.
- The head-stage heads in the town.
