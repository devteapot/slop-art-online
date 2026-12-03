# Character foundation · clothing

The clothing stage of the [character foundation](README.md), after the [head](head.md), the [hair](hair.md) and the [body](body.md). The generator has a pleated tunic over leggings and a vented shirt over trousers. The [iteration 5 sheet](cloth-5.png) shows both outfits on the seven figures.

## Baseline

The baseline is what the figures wear today, photographed once with this stage's sheet so the critic scores it first.

[Baseline, the figures](cloth-baseline.png) · [Baseline, the edges and the motion](cloth-baseline-edges.png) · [manifest](cloth-baseline.json)

Today's singlet and shorts are paint, not garments. They are material tags (`top`, `shorts`, `shoes`) on the body cage's own faces in [cage.py](../../living/tools/blender/found/cage.py): no thickness, no hem, no collar, no folds, and their edges are the cage's ring lines. The baseline figures are the body stage's final exports (generator `5eacfd3e5`, the tree at `d620e1259`), byte for byte before and after the photographs; the manifest lists their hashes.

- **The figures:** the five mixes and the base at the two build extremes, whole, at one scale, level orthographic: front, side and back, shaded and in silhouette. An orange line on each silhouette is the undressed body's outline, so what a garment adds shows; on the baseline the two coincide. Then the play camera, 58° down, at Near and Middle at the screen's own pixels, and the far level whole and at Middle.
- **The edges and the motion:** the neckline, the sleeves and armpits, the waist, the lower hem at the thigh and the shoe tops, close up. Then the frames where cloth fails first: the arm at its highest (`sword_overhead`, `wave`), the widest stride of walk and run, the ground sit, the furthest twist of `sword_slash`; and the far level's walk and sit.
- **The light** is the look-dev scene's, as for the [body](body.md#baseline). The [lineup](lineup.png) is the body stage's last: taken again for this baseline, it came out the same file, byte for byte.

## Agreed rubric

Neon scored the placeholder 40/100 (design 3, fit 9, motion 10, craft 4, far 14). The pass is 80/100 with a floor of 14/20 on every criterion.

1. Design and silhouette. Judge separation of tunic, belt, leggings and shoes at level and Middle, including breaks outside the undressed outline.
2. Fit. Preserve each figure's identity under the ease. Inspect the long hairstyle and ponytail against the collar.
3. Motion. Target zero near skin vertices outside the garment. Inspect garment strain and the centre of the skirt for webbing and pinching.
4. Toon craft. Inspect hull lines at hems and belt steps, double lines, blobs and cel shadows on folds.
5. Far parity and budget. Judge the far garment alongside near, with the per-figure counts and +25% flags on the sheet.

## Baseline proposal for the first garment

One plain villager's outfit of our own design: a short-sleeved tunic to the upper thigh, a belt, close leggings and the shoes there are.

**Built in the cage,** on the path the body takes, so subdivision, skin weights, the morph shapes and the shoulder normals come from code that already passes the checks, and every morph fits by construction.

- **Hugging parts** (chest, shoulders, upper sleeve, leggings) are the body's own rings pushed out by an ease and tagged as cloth. The skin under them is replaced, not doubled: nothing can poke through, and they cost no triangles.
- **Free parts** are new rings: a skirt of three rings below the hip ring, one tube around both thighs; a flared ring at each sleeve's hem; a lip at the collar; the belt as two edge loops with a step; an inward lip at each free hem, so no inside face shows from a level view.
- **Folds are geometry at the hem:** a wave on the ring's own points (the torso has 16 a ring, so eight lobes at most), growing toward the hem. No textures.
- **The placeholder stays** as the generator's undressed output (`--outfit none`) and must regenerate byte-identical to the body stage; it is the sheet's `--body` reference.

**Parameters:** `tunic_len` (the hem along the thigh, first 0.30), `sleeve_len` (along the upper arm, first 0.45), `ease_chest`, `ease_waist` and `ease_skirt` in millimetres (the waist blouses over the belt), `hem_flare`, `hem_lobes`, `hem_wave`, `neck_width`, `neck_depth`, `belt_height`, `belt_width`, `legging_len`, and the cloth's, trim's and leggings' colours.

**The risk is the skirt.** No bone may be added to the 82, so it is weighted like wide shorts: each side follows its thigh, more toward the hem, blended across the middle. That is why the first hem is short. The ground sit stretches the middle panel, and that is the number to watch.

## Budget

Measured from the hair stage, whose +25% is the flag.

| | Hair stage | +25% | The first garment, estimated |
|---|---|---|---|
| Near triangles | 41,302 to 42,402 | about +10,300 | about +5,100 (+12%) |
| Far triangles | 11,762 to 11,886 | about +2,900 | about +1,300 (+11%) |
| Materials | 12 | 15 | 12, or 13 with a trim colour |
| Textures | 2 embedded, 1 sidecar | | unchanged |

The estimate is about 160 more cage quads (skirt and lip 64, sleeve hems 32, collar 16, belt 32, cuffs 16); a cage quad is 32 triangles near and 8 far. The outfit takes over the `top`, `shorts`, `band` and `shoes` materials. About half the room is left for a second layer.

## Skeleton, clips, strain and the far level

- **Skeleton and clips:** no new joints; a garment weighs to the 82 only, so `skeleton_check` and `clips_compare` are untouched, and the joint scales (the child's limbs, the elder's chest and arm, `ARM`) apply to cloth as to skin.
- **Head and hands:** the collar stays below the ring [head.py](../../living/tools/blender/found/head.py) zips the neck onto, and a short sleeve ends well before the wrist ring [hands.py](../../living/tools/blender/found/hands.py) replaces. A long sleeve is a later design and needs hands.py to know of it. The collar is checked against the bob and the long hair at the nape.
- **Strain:** a dressed export changes which edges fall in [strain.py](../../living/tools/blender/found/strain.py)'s regions, so it is not compared with the hand checkpoint. Strain runs twice: undressed, which must stay the body stage's; and dressed, with regions of the garment's own (skirt hem, sleeve hem, waist) whose bands are set from the first measured run.
- **Poke-through,** a new check: the count of skin vertices outside the garment at sampled frames of walk, run, `sit_ground`, `sword_slash` and `wave`. The target is none at the near level; the far level's count is reported.
- **Far level:** a garment subdivides with the body at level 1. The hem's wave sits on the cage's points, so it survives as a softer wave. The game's outline is a hull from the normals, so a free hem is outlined as the body is.

Left from the body stage for the session that takes this up: the waviness at the side of the man's nape, the inner elbow's volume on the elder and the slim build in the run (the elder's shoulder strain is 0.7013 against the band's 0.70), and the shin and ankle graze in the ground sit.

## Regenerating

```bash
living/tools/blender/found/mixes.sh living/game/assets/view/found .local/found/work
living/tools/blender/found/builds.sh living/game/assets/view/found .local/found/work
python3 living/tools/blender/found/cloth_sheet.py \
  living/game/assets/view/found docs/char-found/cloth-baseline.png
```

[cloth_sheet.py](../../living/tools/blender/found/cloth_sheet.py) runs the game six times (still, motion, the reach with its taller frame, far, play, play at the far level) and takes the [render lock](hair.md#regenerating) for each; with `--body DIR` it photographs the undressed figures once more for the outline. Its photographs and tiles are [body_sheet.py](../../living/tools/blender/found/body_sheet.py)'s.


## Iteration 1

Neon scored iteration 1 **61/100**, up from 40. Design 12, fit 14, motion 7, craft 11, far 17. The woman’s arms-down slash and the elder’s seated lap were the two worst frames.

Generator `d98db9699`. [Figures and budget](cloth-1.png) · [Edges and motion](cloth-1-edges.png) · [Lineup at iteration 1](https://github.com/devteapot/slop-art-online/blob/a8e0bfc67/docs/char-found/lineup.png) · [Tile manifest](cloth-1.json) · [Measured poses and checks](evidence/cloth-session-1.json).

The madder tunic has two separate thigh panels, each with a turned hem and a slit at the front and back centre. Each follows its own thigh. Sleeve ease and the blouse above the sash scale with the local morphed ring. The woad shirt and trousers use the same fitted sleeves, belt, leggings and shoes, with the skirt panels removed. The final row of the figures sheet shows this alternative on all seven figures. Each export selects its own cloth, trim, hose and leather swatches through a palette.

Run the existing mixes and builds scripts with `OUTFIT=tunic PALETTE=madder` or `OUTFIT=shirt PALETTE=woad`, specifying distinct asset and work directories. The same choices are available per figure through body.py's `--outfit` and `--palette` (`madder`, `woad`, `moss`). The default is `--outfit none`.

**Rig and repeats.** Both dressed outfits passed checks.sh on seven figures at two levels. Each tunic export has 82 joints, 87 takes, 15 facial expressions and matching hand fits. All 1,218 clip comparisons returned 0.00° and 0.0 cm. Independent repeats of the tunic and undressed GLBs and face sidecars matched byte for byte. All 14 undressed GLBs matched the body-stage hashes, and the walk and run shoulder percentiles matched the body-stage evidence. The elder's undressed near run p05 is still 0.7013.

**Budget.** The tunic adds 2,048 triangles near and 512 far per figure. All 14 exports retain 12 materials, two embedded textures and one sidecar each. The largest triangle increases are 4.96% near and 4.35% far.

**Motion.** These are maximum distinct outside vertices in one sampled pose across the seven figures. The probe counts skin (including the neck) against the tunic and trim, and leggings against the lower tunic separately.

| Pose | Skin near | Skin far | Leggings near | Leggings far |
|---|---:|---:|---:|---:|
| Walk | 134 | 69 | 0 | 0 |
| Run | 73 | 42 | 0 | 2 |
| Ground sit | 0 | 0 | 82 | 47 |
| Sword slash | 182 | 93 | 0 | 3 |
| Both arms overhead | 0 | 0 | 0 | 0 |

[cloth_probe.py](../../living/tools/blender/found/cloth_probe.py) applies the export's morphs, skin weights and joint transforms at 13 sample times per take (nearest authored key per channel) and one symmetric reach. It registers vertices within 4 cm under a garment triangle at bind and tests their signed position against that triangle at the sample. It also finds fresh triangle crossings in Blender's BVH and counts their outside vertices. The union removes duplicates. The known-answer test covers a single crossing, a fully inside triangle and a registered triangle emerging completely. The measurements cover the sampled poses. The diagnostic reach exists only on the sheet's staged copies.

For a probe run, invoke Blender with `-b -t 3 --python-exit-code 1 -P living/tools/blender/found/cloth_probe.py -- FIGURE.glb OUTPUT.json` through render_lock.py. Omitting both paths after `--` runs the selftest alone. The sheets take `--body` for the outline, `--long` for a long-haired base GLB, `--shirt` for the shirt's near directory and `--evidence` for the printed measurements. The long-haired base uses the tunic body and the regular head and hands steps, with `--hair long` on the head step.

**Open for review.** Skin exceeds the zero-near target on the woman, man, elder, child and heavy. All seven have leggings outside the panels in the ground sit. The elder's near seated skirt-hem p95 reaches 2.02 times its resting edge length. The short sleeves leave the elder's and slim figure's inner elbows exposed. The original man's side-nape waviness and the seated shin–ankle graze remain open. The leggings cover the lower legs but do not change their separation.


## Iteration 2

Generator `74f3e1fda`. [Figures, budget and moss shirt](cloth-2.png) · [Edges and motion](cloth-2-edges.png) · [Lineup at iteration 2](https://github.com/devteapot/slop-art-online/blob/41155d89b/docs/char-found/lineup.png) · [Tile manifest](cloth-2.json) · [Checks and fit trials](evidence/cloth-session-2.json).

**Where the first tunic failed.** At 2.4667 s in the woman's slash, all 182 outside vertices belonged to fingers or the hand against the skirt at upper-thigh height. The man's 11 were on the left thumb. On the elder, the worst frame also caught the right forearm at the hip and the upper arm against the flank. The child's fingers caught the thigh panels and its upper arm reached the chest or cuff. The heavy build had right hand and thumb contacts at the hip, with smaller forearm and upper-arm contacts. The base and slim had no skin crossings. The first-iteration region counts and the intermediate fits are retained in the evidence.

**How the pattern changed.** The riding tunic has a high side vent and separate lower fronts. The underturn at each thigh is sewn into the leggings. The upper hip follows its own thigh progressively toward the side. The hems have 98% influence from their own thigh and 2% from the pelvis. The lined apron falls from the sash in two pieces. In the ground sit the two open sides expose the leggings. The lap close-up shows the turned edge around the thigh. Its inner edge sits closer to the body than the outer edge, and the slit opens toward the tip. This leaves space for the thumb in the slash and for the opposite thigh as the legs cross.

The first test of the free panels with independent thigh weights brought the elder's seated hem p95 down to 0.99×, but up to 147 leggings vertices still emerged. Sewing the underturn removed that sling. Shortening the cuff moved its lip above the inner-elbow fold. The sash, open brass clasp, sleeve cuffs, collar and boot tops now have raised edges. The moss shirt has its own turned hem, gathered trouser legs and a cuff at the boot. Its waistband stays on the pelvis. During the first shirt probe, up to 35 trouser vertices emerged through the shirt in the sit. The medial gusset now follows the waistband progressively toward the crotch, which keeps the trousers below the hem when seated.

**Budget.** The tunic adds 9,472 triangles near and 2,368 far, with one additional material for the lined fronts. The largest increases across the figures are 22.93% near, 20.13% far and 8.33% for materials. The shirt adds 6,144 triangles near and 1,536 far and uses the original 12 materials. Both use two embedded textures and one sidecar. Every figure is within the 25% allowance. Counts on both sheets give the individual increases relative to the body stage.

**Measured motion and repeatability.** All seven tunics and all seven shirts measured zero skin and zero trousers outside at both levels, in walk, run, the ground sit, the slash and the two-arm reach. The elder's near seated hem went from p05/p95 of 0.63/2.02 to 0.966/0.996. The first stepped cuff had an overhead p95 of 1.75× on the child. Giving both sides of the short cuff the same upper-arm attachment removed that stretch. Each exported figure has 82 joints and 15 expressions. For each outfit, Blender played all 87 takes per export, each of 1,218 clip comparisons returned 0.00° and 0.0 cm, and the hands and skeleton checks passed.

Independent regenerations matched byte for byte for all 14 GLBs and all 14 face sidecars of each outfit, including `none`. Every undressed GLB matched its body-stage hash, and the walk and run shoulder percentiles matched the body-stage measurements.

A preliminary sheet completed its photographs and failed while hashing a shirt source that had moved during a rebuild. The sheet now takes its manifest hashes from the staged copies used for rendering and checks those hashes before reusing captures. The release sheet job exited 143 during the far play view. Its retry verified the completed capture groups against their input hashes and regenerated the unfinished views. A preliminary shirt repeat exited 143 before both build extremes. The release repeat covered all seven figures and both levels.

**Scope.** The probe measures posed mesh intersections and registered vertices emerging through their garment, at 13 sample times per take and one staged two-arm reach. It includes the brass trim, leather sash, and the lining of the free panels. The split panels leave the leggings visible between the thighs in the ground sit. The inside elbow remains visible on the elder and slim. These garment tests do not establish that the bare elbow's volume, the man's side-nape waviness or the seated shin–ankle graze have been corrected.

## Iteration 3 — hip coverage and clip controls

Tunic pattern `ff07fbfc9`, final shirt and generator `1a69f4b19`. [Figures, silhouettes and alternate outfit](cloth-3.png) · [Edges, lap and motion](cloth-3-edges.png) · [Lineup at iteration 3](https://github.com/devteapot/slop-art-online/blob/c795cf0a6/docs/char-found/lineup.png) · [Tile manifest](cloth-3.json) · [Pose measurements, checks and fit trials](evidence/cloth-session-3.json).

Iteration 2 received 69/100. Its narrowed waist and outer thigh cleared the hands but left the standing tunic inside the bare silhouette. This pattern restores the upper hip and lets the hem flare below it. The side panels follow their own thigh. Four overlapping front and rear pieces share the fabric material. Their free edges carry 74% of their own thigh and 26% of the pelvis, and the bound edges share weights with the cloth immediately above. When I attached the free pieces entirely to the thighs, the woman's seated forearms crossed them. The pelvic share and a shorter centre edge cleared that contact in the trial. A trouser-shaped trial without overlapping pieces also left a visible crotch gap from front and back.

The shirt uses the moss palette. Its waist sits above a separately turned hem. The added support loop can pull the hip out to the unsmoothed cage corner, so its lateral arc follows the local curvature and rises at the side. The front trouser gusset stays closer to the pelvis as the knees rise in the ground sit. The figures page includes a shirt outline against the undressed body from the front and side, a run, and a ground sit.

**Clip control.** The branch includes the idle-elbows merge `54b2e0524`. The library is asset set `49f8c5b91ac4`, with SHA-256 `3a600c0a3909027305d29bf252fe243f9615506a5635fb7563a73f96e9ab9d71` for `own-clips.glb`. Applying both libraries to the same early woman meshes isolated the clip change. At slash 2.4667 s the undressed arm count fell from 149 to zero and the raw dressed count fell from 126 to zero. Walk 0.1667 s stayed at 99 undressed. Its 97 early dressed hits included 34 matches and 63 additional vertices.

The split probe measures the same pose on both meshes and matches the vertex's bind position to a micrometre, its dominant joint and the region it crosses. A bare collision elsewhere on the limb cannot cancel a clothing collision. Arms and legs have distinct controls. In particular, a shin that already crosses the same thigh in the undressed ground sit is reported independently of any additional leggings vertex. The JSON retains the raw numbers at each sampled time, matched and garment-caused counts, region labels and edge strain. A known-answer surface fixture has two crossing fingertips, one already crossing the narrower bare surface and one crossing only the wider cloth.


On the submission tunic, all 99 dressed hits at walk 0.1667 s on the woman match the bare control. All 88 at slash 0.6167 s also match. The woman's near slash has three additional vertices at 0.8222 s. The largest near tunic residual is the man's left fingers at the thigh, 58 additional vertices at 0.8222 s. In the ground sit the heavy has 23 additional skin vertices and eight additional lower-layer vertices. All seven tunics clear the garment-caused walk, run and two-arm reach at both levels.

The tunic hem p95 stays at or below 1.000× across the sampled poses. The elder's near seated p05/p95 is 0.732/1.000. The lower percentile measures compression across the overlapping pieces. The first release shirt reached 1.1272× at the slim far hem. Both sides of the binding now follow the waistband. The exposed inner elbows of the elder and slim, the man's side-nape waviness and the seated shin–ankle graze remain open body-stage items. The leg control here tests shin against thigh in the garment's footprint.


**Verification and budget.** All 14 exports of each outfit carry 82 joints, 15 expressions, two embedded textures and one face sidecar. Each played 87 clips. All 1,218 clip comparisons per outfit had zero rotation and translation difference, and both skeleton and hand checks passed. Independent tunic and shirt regenerations matched their GLBs and face sidecars byte for byte. All 14 current undressed GLBs and sidecars matched the independent body-stage generator rebuilt on the pinned clips. The undressed shoulder strain percentiles matched the body-stage measurements on that same library.

| Figures | Tunic near / far triangles | Shirt near / far triangles |
|---|---:|---:|
| Base, child, heavy, slim | 46,242 / 12,846 | 45,346 / 12,622 |
| Woman | 45,142 / 12,722 | 44,246 / 12,498 |
| Man, elder | 45,954 / 12,766 | 45,058 / 12,542 |

Both outfits use the body stage's 12 materials. Maximum near triangle growth is 9.30% for the tunic and 7.13% for the shirt. No figure exceeds the 25% budget flag. The final shirt hem measured 1.000 at p05 and p95 in every sampled motion at both levels. Its only additional contact was the woman’s forearm against the hip in walk, six vertices near and three far. All measurements use 13 samples per take and the staged reach.

The undressed cells give peak hand and forearm vertices and the first zero-based clip frame attaining that peak. Every take uses a shared 30 Hz time axis for its joints. The overhead reach is a staged pose.

| Figure | Walk | Run | Ground sit | Sword slash | Two-arm reach |
|---|---:|---:|---:|---:|---:|
| Base | 0 | 0 | 85 @ 0 | 77 @ 25 | 0 |
| Woman | 99 @ 5 | 0 | 82 @ 0 | 91 @ 25 | 0 |
| Man | 0 | 0 | 91 @ 0 | 106 @ 25 | 0 |
| Elder | 0 | 0 | 146 @ 0 | 78 @ 25 | 0 |
| Child | 33 @ 5 | 0 | 0 | 75 @ 25 | 0 |
| Heavy | 0 | 0 | 117 @ 0 | 114 @ 25 | 0 |
| Slim | 0 | 0 | 46 @ 0 | 77 @ 25 | 0 |

**Garment-caused contacts, near.** Each pair gives skin / lower-layer vertices. The two peaks are taken independently over the samples of the named clip.

| Figure and outfit | Walk | Run | Ground sit | Sword slash | Two-arm reach |
|---|---:|---:|---:|---:|---:|
| Base tunic | 0/0 | 0/0 | 18/4 | 26/0 | 0/0 |
| Base shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Woman tunic | 0/0 | 0/0 | 0/5 | 3/0 | 0/0 |
| Woman shirt | 6/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Man tunic | 0/0 | 0/0 | 21/3 | 58/0 | 0/0 |
| Man shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Elder tunic | 0/0 | 0/0 | 0/3 | 19/0 | 0/0 |
| Elder shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Child tunic | 0/0 | 0/0 | 0/5 | 0/0 | 0/0 |
| Child shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Heavy tunic | 0/0 | 0/0 | 23/8 | 25/0 | 0/0 |
| Heavy shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Slim tunic | 0/0 | 0/0 | 9/3 | 34/0 | 0/0 |
| Slim shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |

**Garment-caused contacts, far.** Each pair gives skin / lower-layer vertices. The two peaks are taken independently over the samples of the named clip.

| Figure and outfit | Walk | Run | Ground sit | Sword slash | Two-arm reach |
|---|---:|---:|---:|---:|---:|
| Base tunic | 0/0 | 0/0 | 5/1 | 6/0 | 0/0 |
| Base shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Woman tunic | 0/0 | 0/0 | 0/2 | 0/0 | 0/0 |
| Woman shirt | 3/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Man tunic | 0/0 | 0/0 | 10/0 | 22/0 | 0/0 |
| Man shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Elder tunic | 0/0 | 0/0 | 0/0 | 5/0 | 0/0 |
| Elder shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Child tunic | 0/0 | 0/0 | 0/1 | 0/0 | 0/0 |
| Child shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Heavy tunic | 0/0 | 0/0 | 10/4 | 8/0 | 0/0 |
| Heavy shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Slim tunic | 0/0 | 0/0 | 3/1 | 7/0 | 0/0 |
| Slim shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |

## Iteration 4 — skirt binding, centre facing and shirt tails

The generator is `e2ef29ee0`. The photographed tree is `3223d0ac1`, which merges the arm-clearance client from main at `4ff25c4c6`. The renderer used asset set `57513442ed24`. Its own-clips GLB and clip metadata are byte-identical to the iteration 3 set `49f8c5b91ac4`. [Figures and budget](cloth-4.png) · [Edges and motion](cloth-4-edges.png) · [Lineup at iteration 4](https://github.com/devteapot/slop-art-online/blob/2bc4f59a7/docs/char-found/lineup.png) · [Tile manifest](cloth-4.json) · [Checks, fit trials and pose samples](evidence/cloth-session-4.json).

Four short pleats follow their own thigh around a recessed front and back facing. The facing closes the standing centre and carries the centre binding on the pelvis. The side binding is cut on the subdivided thigh surface. Its back curves away from the hanging fingers, and the rear pleats face outward in the renderer. The far mesh ends the binding before its medial tip. The longer curved binding in an earlier far trial reached 1.125× at the elder’s seated hem and added one leggings contact on the heavy. A deeper wrap and broader centre folds introduced contacts in walk and run.

In the merged renderer, the facing is visible between the pleats from both sides. At Near, two red tips still hang below the centre binding, and the rear pleats cast a triangular shadow. The gold trim reads as separate stretches there.

The moss shirt extends 31 mm at the front and back and adds 6 mm of outward ease. Its side vents turn upward. The right vent was fitted to the undressed walking hip, with an 8 mm cap on displacement. The trousers have 5.5–7% radial ease and the leggings follow the thigh silhouette. Neither outfit has a wide, rigid trouser leg weighted entirely to UpperLeg.

**Raw clips.** Across both outfits and both levels, every sampled pose had zero garment-caused skin crossings. The only lower-layer crossings were one vertex on the child and one on the slim, both near, where the right lower leg touches the right upper thigh in the ground sit. The elder’s seated near hem rose from 0.732× to 0.953× at p05. Its p95 of 1.046× was the largest on any tunic. All seven far tunics had a seated p95 of 1.000×, and every shirt hem measured 1.000× at both percentiles across the sampled motions.

**Runtime arm clearance.** On the merged client’s `arm_clear.py --clearance` nearest-key test, the undressed near man and woman had zero crossings throughout. In the dressed control the man’s right forearm crossed the tunic thigh surface at 25 vertices in sit (frame 60). The woman’s left hand and fingers crossed the shirt hip and thigh surfaces at 98 vertices in slash (frame 25). With 60 Hz interpolated playback and smoothing, the sampled peaks were 24 vertices at frame 438 for the man and 80 at frame 49 for the woman. All four dressed peaks had zero vertices inside the closed skin. These are measurements of the clearance solver on the exported figures. The raw-clip tables below use the pose-matched undressed control without the solver.

**Verification.** Each outfit played 87 clips on each of 14 exports. All 1,218 clip comparisons per outfit had 0.00° rotation and 0.0 cm translation difference. Each export had 82 joints, 15 facial expressions, 12 materials, two embedded textures and one face sidecar. Skeleton and hand checks passed. Regenerated GLBs and face sidecars matched byte for byte, and the undressed exports and shoulder strain matched the independent body-stage control on the same clips.

| Figures | Hair/body near / far triangles | Tunic near / far | Moss shirt near / far |
|---|---:|---:|---:|
| Base, child, heavy, slim | 42,402 / 11,886 | 47,666 / 13,294 | 45,346 / 12,622 |
| Woman | 41,302 / 11,762 | 46,566 / 13,170 | 44,246 / 12,498 |
| Man, elder | 42,114 / 11,806 | 47,378 / 13,214 | 45,058 / 12,542 |

Maximum triangle growth was 12.75% for the tunic and 7.13% for the shirt. All figures stayed below the 25% flag. The exposed inner elbows of the elder and slim, the man’s side nape, and the seated shin–ankle graze remain open body-stage findings.

The undressed cells give peak hand and forearm vertices and the first zero-based clip frame attaining that peak. Every take uses a shared 30 Hz time axis for its joints. The overhead reach is a staged pose.

| Figure | Walk | Run | Ground sit | Sword slash | Two-arm reach |
|---|---:|---:|---:|---:|---:|
| Base | 0 | 0 | 85 @ 0 | 77 @ 25 | 0 |
| Woman | 99 @ 5 | 0 | 82 @ 0 | 91 @ 25 | 0 |
| Man | 0 | 0 | 91 @ 0 | 106 @ 25 | 0 |
| Elder | 0 | 0 | 146 @ 0 | 78 @ 25 | 0 |
| Child | 33 @ 5 | 0 | 0 | 75 @ 25 | 0 |
| Heavy | 0 | 0 | 117 @ 0 | 114 @ 25 | 0 |
| Slim | 0 | 0 | 46 @ 0 | 77 @ 25 | 0 |

**Garment-caused contacts, near.** Each pair gives skin / lower-layer vertices. The two peaks are taken independently over the samples of the named clip.

| Figure and outfit | Walk | Run | Ground sit | Sword slash | Two-arm reach |
|---|---:|---:|---:|---:|---:|
| Base tunic | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Base shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Woman tunic | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Woman shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Man tunic | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Man shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Elder tunic | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Elder shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Child tunic | 0/0 | 0/0 | 0/1 | 0/0 | 0/0 |
| Child shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Heavy tunic | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Heavy shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Slim tunic | 0/0 | 0/0 | 0/1 | 0/0 | 0/0 |
| Slim shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |

**Garment-caused contacts, far.** Each pair gives skin / lower-layer vertices. The two peaks are taken independently over the samples of the named clip.

| Figure and outfit | Walk | Run | Ground sit | Sword slash | Two-arm reach |
|---|---:|---:|---:|---:|---:|
| Base tunic | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Base shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Woman tunic | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Woman shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Man tunic | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Man shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Elder tunic | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Elder shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Child tunic | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Child shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Heavy tunic | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Heavy shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Slim tunic | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |
| Slim shirt | 0/0 | 0/0 | 0/0 | 0/0 | 0/0 |

## Iteration 5 — woven tunic border and elder collar

Neon scored iteration 4 at 79/100, with 16 design, 16 fit, 17 motion, 13 craft and 17 far. The tunic generator changes are `deccdccaa` and `52a43207a`. The latter is the photographed tree. [Figures and budget](cloth-5.png) · [Edges and motion](cloth-5-edges.png) · [Lineup](lineup.png) · [Tile manifest](cloth-5.json) · [Checks and pose samples](evidence/cloth-session-5.json).

The near front leaves turn inward at the tip, and the free pleat ends finish 13 mm higher on the base cage. The far leaves keep their original fit to clear the woman’s left hand at 0.6167 s in the slash. The gold border follows the lower edges of the panels and centre facing, sampled separately from the front and back of each standing figure. Each export writes its cloth and trim colours into a spare strip of the existing face atlas. The binding uses the existing skin weights and triangles at both detail levels. The rear pleats and their identity morphs blend toward the facing normal at their inner edges. On the elder, the collar retains its seated clearance and its front shading follows the slope of the upper chest.

A trial that cut the skirt horizontally gave a straighter binding but stretched the seated hem and introduced lower-layer contacts. Bringing the collar inward caused up to 13 neck crossings in the elder’s ground sit. Moving the rear facing outward introduced lower-layer crossings in the run. Lowering its binding by 22 mm also added crossings in the walk and run. The trial measurements are included in the evidence JSON.


**Motion and counts.** Every sampled tunic skin and lower-layer count matched iteration 4, including every sit and slash sample on all seven figures at both levels. Garment-caused skin crossings were zero. The only lower-layer contacts were one vertex each on the near child and slim in the ground sit. The pose-matched intrinsic counts also reproduced the [iteration 4 tables](#iteration-4--skirt-binding-centre-facing-and-shirt-tails). The elder's near seated hem measured 0.953× at p05 and 1.046× at p95. The gold is widest where the front leaves overlap the centre facing. A shaded rear fold remains in back three-quarter. The running man still shows a short pleat tip in profile above his forward thigh.

| Figures | Body and hair near / far | Tunic near / far | Moss shirt near / far |
|---|---:|---:|---:|
| Base, child, heavy, slim | 42,402 / 11,886 | 47,666 / 13,294 | 45,346 / 12,622 |
| Woman | 41,302 / 11,762 | 46,566 / 13,170 | 44,246 / 12,498 |
| Man, elder | 42,114 / 11,806 | 47,378 / 13,214 | 45,058 / 12,542 |

All 14 tunic exports passed skeleton, hand, strain and clip checks. Each has 82 joints, 15 expressions, 12 materials, two embedded textures and a face sidecar. Each played 87 clips. All 1,218 clip comparisons gave 0.00° and 0.0 cm. Independent tunic repeats matched every GLB and sidecar byte for byte. All 14 regenerated shirts and all 14 undressed figures matched their previously checked exports, including their sidecars. The matching shirts carry the iteration 4 clip and motion evidence. The undressed shoulder strain matches the body stage. Maximum triangle growth remains 12.75% for the tunic and 7.13% for the shirt.

## Result and open list

Neon scored iteration 5 at 82/100 and passed the stage: 16 design, 16 fit, 17 motion, 15 craft and 18 far, with no criterion below the floor of 14. The scores across the session were 40 (baseline), 61, 69, 76, 79 and 82. The stage merged into main as `2a261192f` on 2026-12-03.

The play preview's tarball dresses base, woman and elder in the madder tunic and man and child in the moss shirt. These are the two outfit and palette pairs verified on all five mixes at the pass. Woad and the other pairings have no iteration 5 verification.

**Open, not scheduled.** These become the next character stage's brief after the owner has seen the clothed characters in play-test 12; the owner's reaction sets their order.

- The man's short front pleat tip shows above the forward thigh in the run.
- The gold border widens into uneven wedges where it crosses the centre overlap.
- A faint seam bleed shows at the bottom of the belt on the base figure's back.
- In the ground sit, the pelvis-weighted centre facing hangs vertically below the seat (elder, child, slim).
- On the front lineup, the facing's gold lower edge and the gap between the thighs read together as a pale vertical slit (base, woman, man, elder). Neon judged it acceptable for play: from the 58° Near camera, only a 1×2 px gold fleck over a hem notch of about 2 px shows, and it disappears at Middle.
- One lower-layer vertex each on the near child and slim in the ground sit, where the lower leg meets the thigh.
- Carried over from the body stage: the man's side nape, the exposed inner elbows of the elder and slim, and the seated shin–ankle graze.
- With the runtime arm clearance (`arm_clear.py`, main `4ff25c4c6`), the man's forearm meets the tunic's thigh surface in the sit (24 vertices at frame 438), and the woman's hand meets the shirt's hip and thigh in the slash (80 vertices at frame 49). Neither enters the closed skin. A wide, rigid legwear weighted entirely to UpperLeg would count as thigh for the clearance; spot-check such outfits with `arm_clear.py`.
