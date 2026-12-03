# arm-clearance pass 2 validation

Branch `arm-clearance` (pass 2 on `5bdd5c3fd`), laptop. It follows [2026-12-03-1530-arm-clearance.md](2026-12-03-1530-arm-clearance.md), whose stamp is local time (12:30 UTC): it is the older record. Pass 2 adds smoothing in time (`ik::approach`), leaves loose cloth out of the measured parts (`ARM_SLACK`), refuses poses that take a sample deeper (`ARM_DEEPER`) and fades the elbow's share before its limit. See docs/CHARACTERS.md, "Pass 2".

## Setup

- **Assets:** the pinned render set `~/slop-assets/49f8c5b91ac4`; `living/game/assets/lookdev` linked to it for the scenarios. For the asset-view stills it was per-entry links plus a `found/` folder, put back afterwards.
- **Client:** the working tree, built into a private `CARGO_TARGET_DIR` through `build-slot`.
- **Server:** the laptop's SpacetimeDB at `127.0.0.1:3300`.
- **Scratch worlds:** `verify-ui-ac2-isl` (island) and `verify-ui-ac2-cul` (Cullet), launched with `verify.py launch`, checked with `doctor` and deleted with `cleanup`. No reference, play or walk world was touched, and no model was called.

## Scenarios

| Scenario | World | Result |
| --- | --- | --- |
| `look-walk` | `ui-ac2-isl` | PASS 100/100 (head 28, chest 28, loose 28, cursor 6, others 7, settings 3) |
| `seat` | `ui-ac2-isl` | PASS 20/20 |
| `battle-views` | `ui-ac2-isl` | PASS 144/144 |
| `looks` | `ui-ac2-cul` | PASS 14/14 |

No client log has an ERROR or panic line. Evidence: `.local/living/verify/ui-ac2-isl/ui/`, `.local/living/verify/ui-ac2-cul/ui/`.

## Offline

- `cargo test --release -p living-game`: 285 passed, 0 failed, 1 ignored. New `ik::tests`: `the_shown_correction_eases_in_time_not_frames`, `the_clearance_never_takes_a_point_deeper`, `the_elbow_gives_way_to_the_shoulder_gradually`, `loose_cloth_does_not_widen_a_thigh`.
- `cargo test -p living-rules`: 394 passed, 0 failed.
- `arm_clear.py --self-test`: ok, with the numbers `ik::tests` shares.

## Not covered

- Real hardware: no window, trackpad or play-test.
- Battle-scale cost of pass 2: measured only on the 64-person look-dev crowd (86–88 µs a frame against pass 1's 90–96 µs, back to back).
- Composed residents' spring-bone skirts and coats: their vertices belong to `J_Sec_*` bones, which are not parts.
