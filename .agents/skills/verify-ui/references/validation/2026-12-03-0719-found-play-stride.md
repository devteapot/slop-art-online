# found-play child stride validation

Branch `found-play`, follow-up commit on top of `8101e0965` (`origin/main` base `20a5a2a07`).

## Scope

Narrow `lookdev/found/` stride fix in `living/game/src/characters/found.rs` and `living/game/src/characters.rs`:
- `found::hips_scale_from_json` / `found::hips_scale` reads the product of ancestor node Y scales strictly above `J_Bip_C_Hips` (`"Foundation height"` × `"Armature"`). On `child.glb`, `0.7021226 × 0.83 = 0.5827617` (`J_Bip_C_Hips`'s own reciprocal `1/0.83` scale is excluded, while `UpperLeg` re-applies `0.83`, so both animated hip travel and swinging legs share `k × hips_scale`).
- `found::stride(root_scale, hips_scale, clips_height)` computes `(root_scale * hips_scale * clips_height / 1.75).max(0.05)` and is invoked in `characters.rs::shape` only when `found::is_found_file(&model.file)` is true.
- No skeleton, clip, GLB, or non-found character stride path was changed.

## Setup

- **Server:** scratch SpacetimeDB 2.14.1 container `fp-stdb` on `127.0.0.1:3347` (`systemd-run --user --scope`), stopped cleanly on SIGINT (`exit=0`) and removed along with its volume `fp-stdb-vol` after cleanup.
- **Assets:** pinned render set `~/slop-assets/77840236b857`, linked via `render_set.py link`. For the switch-set drive, worktree-local `living/game/assets/lookdev` was temporarily replaced by per-entry symlinks plus the unpacked haired `.local/found/found-play-8101e096.tar.gz`, without modifying `~/slop-assets/current`, then restored via `render_set.py link`.
- **Render lock:** every `verify-ui` scenario and `drive.py` run executed under its own `~/.local/share/slop-tools/render-shared` invocation.
- **Scratch world:** `verify-ui-fp-stride` (`--seed cullet`), verified by `verify.py doctor` before driving and deleted via `verify.py cleanup` afterwards. No reference, play, or walk world was touched; no paid model call.

## Unit tests

- `cargo test --release --manifest-path living/Cargo.toml -p living-game`: **278 passed, 0 failed, 1 ignored**, including 2 new known-answer tests in `characters::found::tests`:
  - `is_found_file_matches_only_found_dir`
  - `hips_scale_and_stride_match_found_mix_hierarchies` (`child` `hips_scale ≈ 0.58276`, `stride ≈ 0.5944`; `woman` `0.9538`, `base` `1.0245`, `man` `1.0668`, `elder` `1.0040`; unscaled/missing nodes default to `1.0`).
- `cargo test --release --manifest-path living/Cargo.toml -p living-rules -- the_game_client_names_no_new_skills`: **1 passed, 0 failed**.

## Switch UNSET (`verify-ui`, proving non-found characters unchanged)

| Scenario | World | Render Set | Result | Client log `ERROR` | Evidence |
| --- | --- | --- | --- | --- | --- |
| `looks` | `ui-fp-stride` | `77840236b857` | **PASS 14/14** | 0 | `.local/living/verify/ui-fp-stride/ui/checks.json` |

## Switch SET (`LIVING_GAME_FOUND=me=child`, walking drive)

- **Drive:** `found-child-walk` (`.local/living/verify/ui-fp-stride/ui/found-child-walk/`): `client exit 0`, `me #65`, **0 `ERROR` and 0 `WARN` lines**.
- **Logged stride (`client.log`):**
  - `found:child 1.20 m (×0.986), hips ×1.000, stride 0.59` (was `1.02` before the fix).
  - Non-found residents in the same session unchanged: `lk_b1c0decbba41ef37 1.63 m (×0.897), hips ×1.056, stride 0.98`, `lk_001fdb2dba91f6df 1.74 m (×0.965), hips ×1.000, stride 1.00`.
- **Quantitative foot slide (`python3 living/tools/foot_slide.py feet.jsonl --skip 1`):**
  - `walk_v34` (5.1 s, body `2.67 m/s`, cycle `0.433 s`, `4.62 steps/s`, `0.58 m/step`): median slide **`0.112 m/s` (`0.041` of body speed)**, drift per contact median `2.6 cm` over 23 contacts.
  - `walk_back` (4.3 s, body `2.588 m/s`, cycle `0.508 s`, `3.93 steps/s`, `0.66 m/step`): median slide **`0.048 m/s` (`0.019` of body speed)**, drift per contact median `0.5 cm`, p90 `0.6 cm` over 33 contacts.
  - By speed bin `2.5–3.0 m/s` (`7.7 s`, `42 contacts`): supporting foot `99%`, median slide **`0.071 m/s` (`0.026` of body)**, median drift **`0.7 cm`**, p90 `3.8 cm`.
  - Foot floors (`--floors`): toe `0.0036 m`, ankle `0.0410 m`.
  - JSON summary: `.local/living/verify/ui-fp-stride/ui/found-child-walk/foot_slide.json`.
- **Visual strip:** 12-frame side-profile walk burst `w01.png`..`w12.png` (`0.08 s` step intervals) composed into `.local/living/verify/ui-fp-stride/ui/found-child-walk/child_walk_strip.png`; inspected visually — planted feet stay anchored against the paving/grass landmarks across consecutive frames while the swing leg advances cleanly.

## Not covered

- Real window/trackpad hardware play-test (headless only).
- Full `just living-check` (runs in merge gate).
