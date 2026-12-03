# pipeline-prewarm-3 validation

Branch `pipeline-prewarm-3` from `origin/main` 28f6e7c55. The prewarm people's and scenery's meshes skip frustum culling, so they compile in the camera's view wherever the player's character is (`loading::mark_meshes`). Also new: `LIVING_GAME_PERF=prewarmseen` (`loading::seen`).

## Setup

- **Laptop:** shared local SpacetimeDB 2.14.1. Private `CARGO_TARGET_DIR`, builds through `build-slot` with `BUILD_SLOTS=1`. No mind service and no model calls.
- **Assets:** pinned render set `~/slop-assets/967595453195`, with `lookdev/` as per-entry links plus `found-play-28f6e7c5` unpacked into `lookdev/found/`.

## Scenarios on the head binary (`LIVING_GAME_PERF=hitch=33`, switch unset)

| Scenario | World | Result |
| --- | --- | --- |
| `camera` + `battle-views` | island `verify-ui-pw3si-102857` | **204 passed, 0 failed** |
| `looks` | Cullet `verify-ui-pw3sc-102857` | **14 passed, 0 failed** |
| `preparing` | its own `verify-ui-pw3sp-102857` | **9 passed, 0 failed** |

No `ERROR` or panic line in any client log.

## Drives (walks with `LIVING_GAME_PERF=hitch,pipedefs,prewarmseen`)

Classic and Look-dev, with `LIVING_GAME_FOUND=me=woman,residents=3` and without, on Cullet (plaza loop) and the island (the shadow-bias prewarm plan).

**Pipelines after the cover, main → branch:**

| Look | Found | Cullet | Island |
| --- | --- | --- | --- |
| Look-dev | on | 13 in 3 → 0 | 3 → 0 |
| Look-dev | off | 4 in 2 → 0 | 0 → 0 |
| Classic | on | 1 → 0 | 0 → 0 |
| Classic | off | 1 → 0 | 0 → 0 |

- Never-drawn prewarm meshes went from all of them (a returning player) to 0.
- The warm cover lifts 0.1–0.3 s later.

Evidence: `/Users/carlid/dev/slop-art-online/.local/living/battle-spikes/laptop/prewarm3/README.md`. All six scratch worlds are deleted.

## Not covered

- **A cold Metal cache:** not cleared, by rule.
- **A world thing first met after a 380 m scripted teleport:** a double-sided vertex-colour mesh, 5 pipelines, 41 ms warm. It is not a person and is left as a follow-up (README, "The residue").
- **A real window.**
