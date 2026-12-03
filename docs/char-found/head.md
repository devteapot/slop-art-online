# Character foundation · modelled head

The head stage's final state (2026-12-03): the polish pass after iteration 2. Generator commit `a70b31e82`. Iteration 1 (`fe0ea6b7a`) scored 63 against the baseline's 33; iteration 2 (`0df51eb94`) scored 84 and passed the stage. This replaces the fitted head of the [earlier checkpoint](head-checkpoint.md), which gave every mix one face.

[Judging sheet, near heads](head-sheet.png) ([manifest](head-sheet.json)) · [Same sheet, far heads](head-sheet-far.png) ([manifest](head-sheet-far.json)) · [Lineup](lineup.png) · [Live blink and speech](live-face.png) · [Idle clip in profile](idle-profile.png) · [Bald crown, both shading paths](crown.png) · [Counts and checks](evidence/head-session-3.json) ([iteration 2](evidence/head-session-2.json), [iteration 1](evidence/head-session-1.json)) · [Baseline sheet](head-baseline.png)

## What the head is

[head.py](../../living/tools/blender/found/head.py) builds the head from a parameter set (`BASE`) with numpy and Pillow. It reads only the generated body. It uses no outside mesh or texture and no Blender step.

- **Skin:** a loft of rings from the crown to the neck. Each ring has a front, a side and a back point joined by superellipse quarters. The jaw line is one ring of the mesh, from the chin through the jaw's corner to the nape.
- **Openings:** each eye and the mouth replace a window of the grid with rings that end on the lid and lip lines. An expression is the same build with those lines moved, so the 15 `Fcl_*` targets are differences of two builds.
- **Parts:** eye whites, oval irises whose top fifth sits under the upper lid, lashes with a wing, lid creases, brows, the mouth line, upper teeth behind the upper lip and ears with a rim, fold and bowl are modelled shapes. The whites and irises lie on a plane that turns aside 0.7 times as far as the face does at the eye (`EYE_FLAT`), so the inner corner is set deep and the far eye keeps the near eye's gaze in three-quarter.
- **Identity:** each of the body's nine morphs moves the head's parameters (`MORPHS`): skull, jaw corner and chin, eye size, height and tilt, nose, lips, brow weight, cheek, ears, and the painted age lines, blush, lip colour and stubble. A morph target is the build at that morph minus the base build.
- **Paint:** one 1024 px atlas per mix, painted from each texel's place on the head, and a 192 px iris.
- **Lighting:** the whole skull carries the designed normals of one proxy: near-cylindrical for the face, an ellipsoid above the brow, leaning up round the back (`CROWN_LIFT`). A high sun lights the cranium whole, and the shade begins low on the occiput, where the neck's begins. The nape and partly the ears keep their own normals. The under-jaw and neck are the body's skin material with their own normals, so the jaw's edge is a change of plane from the chin to the jaw's corner; behind the corner the jaw ring shares one normal with the neck.
- **Face shadow map:** the game's character path shades the face from the `.face.png` map of [face_normals.py](../../living/tools/face_normals.py), made for a face under hair. On a whole skull it shaded the far half round to the back's midline. `close_shadow_map` in head.py ends the face's shade in one arc over the temple and behind the ear; the crown and the back stay lit by the map.
- **Far head:** `--far` builds the same head on a coarser lattice (2,318 triangles against 4,886). Every feature row stays, so the outline, atlas and expressions match.

## Regenerating

```bash
living/tools/blender/found/mixes.sh living/game/assets/view/found .local/found/work
python3 living/tools/blender/found/head_sheet.py \
  living/game/assets/view/found/near docs/char-found/head-sheet.png
python3 living/tools/blender/found/head_sheet.py \
  living/game/assets/view/found/far docs/char-found/head-sheet-far.png
```

`mixes.sh` runs `body.py`, `head.py` and `hands.py --size 1.135` for the five mixes at both levels. It writes `near/MIX.glb` (L2) and `far/MIX.glb` (L1), each with its `.face.png`. `REUSE_BODIES=1` keeps bodies already in the work folder. A repeat generation of elder L2 was byte-identical.

The lineup photographs the near files front and at 90° with the idle clip at 1 s, level orthographic at 900 px per 1.96 m, camera height 0.94 m, with plates, and composes them with [lineup.py](../../living/tools/blender/found/lineup.py); [lineup.sh](../../living/tools/blender/found/lineup.sh) does both.

```bash
python3 living/tools/blender/found/live_face.py \
  living/game/assets/view/found/near/woman.glb docs/char-found/live-face.png --y 1.50
```

[live_face.py](../../living/tools/blender/found/live_face.py) opens the file in the asset view's bind mode, where the game's face driver runs. It takes 240 frames of the blinking face and 50 with the Talk act, then picks the open-eyed frame, the frame with the least eye white and the widest mouth. [Its record](live-face.json) lists the frames and their measurements; the blink frame shows no eye white and the least of anything else between the lids.

`head_sheet.py` now keeps the body's vertices in the face-only variant and hides its triangles. Before, the viewer grounded the bare head by its bind bounds, the posed head of a short mix dipped below the ground, and the ground's edge shadowed the face. That was the red band on the child's face-only tile.

## Counts

| | L1 (far) | L2 (near) | Checkpoint L1 / L2 |
|---|---|---|---|
| Body | 5,440 | 21,760 | 5,440 / 21,760 |
| Hands | 2,816 | 11,088 | 2,816 / 11,088 |
| Head | 2,318 | 4,886 | 7,028 / 7,028 |
| Hair | 0 | 0 | 0 / 0 |
| Total | 10,574 | 37,734 | 15,284 / 39,908 |

All five mixes have the same counts. Each export has 11 materials (six body, five head), 2 embedded textures and 1 sidecar; the checkpoint had 11 materials, 3 embedded textures and 1 sidecar. Both totals are below the checkpoint. The polish pass changed no count. Against iteration 1 the near head is 40% larger (3,478 to 4,886) for the denser lattice, the nose and chin rows, the teeth and the ears; the far head is 13% larger (2,050 to 2,318).

## Checks

- All ten exports played all 87 takes in Blender with `clip_check.py --bind-scales`.
- `skeleton_check.py` found no bone away from the pinned `own-clips.glb` in any of the ten.
- `clips_compare.py` reported 0.00° rotation and 0.0 cm translation drift on all ten.
- `strain.py` matches [the hands checkpoint](evidence/hand-strain.json) exactly in all 20 shared regions per export. The shoulder p05–p95 envelope remains 0.7115–1.2453 in walk and 0.7123–1.2248 in run.
- Each export has 82 joints, the 15 `Fcl_*` targets and 15 VRM expression groups. `hand_check.py` passed on all ten.

## Head pitch in the clips

[head_pitch.py](../../living/tools/blender/found/head_pitch.py) measures how far each take pitches `J_Bip_C_Head` away from its bind orientation.

| Take | Gaze above level (median) | Range | Of which the head joint's own turn |
|---|---|---|---|
| `idle` | +14.6° | +13.9° to +16.1° | +17.2° |
| `talk` | +15.0° | +5.5° to +20.4° | +18.2° |
| `walk` | +2.7° | +0.9° to +6.8° | +7.7° |
| `run` | +3.4° | +0.5° to +9.4° | +15.1° |
| `walk_v30` | +10.6° | +7.0° to +14.8° | +17.2° |
| `run_v48` | +12.5° | +8.3° to +14.5° | +19.8° |

The head joint's own turn is more than 10° up in 75 of the 87 takes, with a median of 18.5°. The tilt belongs to the shared clips: the head is modelled level on the neck and stays so. The values are the same on `own-clips.glb` and on an export. [The idle clip in profile](idle-profile.png) shows it.

## Known gaps

- In the character path the face's shade still ends in a crisp arc on the far temple. Hair covers it on most heads.
- The top of the neck shows as a soft step under the man's chin in profile. The body's neck ring sits close behind the chin, which is the body stage's to change.
- The jaw's corners still show beside the neck from behind.
- The brows and lashes are flat shapes just off the skin; their tails now lie about 0.3 to 0.4 mm off it.

## Play-test 12 checklist (`LIVING_GAME_FOUND`)

There is no separate play-test 12 checklist document under `docs/`; this section holds the checklist steps for judging the head stage in live play alongside composed townspeople (`found-play`, presentation-only, off by default).

1. **Unpack the packed mixes** into the play client's `living/game/assets/` folder (do not touch the pinned render set):
   ```bash
   tar -xzf found-play-<sha8>.tar.gz -C living/game/assets/
   ```
   Confirm `living/game/assets/lookdev/found/{base,woman,man,elder,child}.{glb,face.png}` exist alongside `lookdev/anim/own-clips.{glb,clips.json}`.
2. **Launch with the opt-in switch** (unset keeps normal composed characters everywhere):
   ```bash
   LIVING_GAME_FOUND=me=woman,residents=3 ...
   ```
   Grammar: comma-separated `me=<mix>`, `residents=<n>` (first `n` perceived residents in ascending entity-id order, stable for the session), and `<entity id>=<mix>`. Mixes: `base`, `woman`, `man`, `elder`, `child`. Malformed tokens or missing files warn once and fall back to the normal recipe.
3. **Check in Cullet's plaza** (Near and Middle camera distances):
   - Your character and the matched residents draw as char-found mixes beside composed townspeople, with shared clips (idle, walk, run, turns, sit) and facial animation (blinking and mouth movement while speaking).
   - Stranger labels, colour chips and `sex_seen` still come from the untouched look book (`looks.rs`), not the temporary singlet/shorts swap.
   - Note the honest current-stage mismatches expected before clothing and springs land: flat singlet and shorts, stiffer hair (no spring chains yet), and outline floors.
   - Check the client log for zero `ERROR`, clip-binding or shader warnings.
