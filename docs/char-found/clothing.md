# Character foundation · clothing

The clothing stage of the [character foundation](README.md), after the [head](head.md), the [hair](hair.md) and the [body](body.md). The generator has a split riding tunic with a lined apron, and a short shirt with trousers. [Iteration 2](#iteration-2) records the current fit across the seven figures.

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

Generator `74f3e1fda`. [Figures, budget and moss shirt](cloth-2.png) · [Edges and motion](cloth-2-edges.png) · [Lineup](lineup.png) · [Tile manifest](cloth-2.json) · [Checks and fit trials](evidence/cloth-session-2.json).

**Where the first tunic failed.** At 2.4667 s in the woman's slash, all 182 outside vertices belonged to fingers or the hand against the skirt at upper-thigh height. The man's 11 were on the left thumb. On the elder, the worst frame also caught the right forearm at the hip and the upper arm against the flank. The child's fingers caught the thigh panels and its upper arm reached the chest or cuff. The heavy build had right hand and thumb contacts at the hip, with smaller forearm and upper-arm contacts. The base and slim had no skin crossings. The first-iteration region counts and the intermediate fits are retained in the evidence.

**How the pattern changed.** The riding tunic has a high side vent and separate lower fronts. The underturn at each thigh is sewn into the leggings. The upper hip follows its own thigh progressively toward the side. The hems have 98% influence from their own thigh and 2% from the pelvis. The lined apron falls from the sash in two pieces. In the ground sit the two open sides expose the leggings. The lap close-up shows the turned edge around the thigh. Its inner edge sits closer to the body than the outer edge, and the slit opens toward the tip. This leaves space for the thumb in the slash and for the opposite thigh as the legs cross.

The first test of the free panels with independent thigh weights brought the elder's seated hem p95 down to 0.99×, but up to 147 leggings vertices still emerged. Sewing the underturn removed that sling. Shortening the cuff moved its lip above the inner-elbow fold. The sash, open brass clasp, sleeve cuffs, collar and boot tops now have raised edges. The moss shirt has its own turned hem, gathered trouser legs and a cuff at the boot. Its waistband stays on the pelvis. During the first shirt probe, up to 35 trouser vertices emerged through the shirt in the sit. The medial gusset now follows the waistband progressively toward the crotch, which keeps the trousers below the hem when seated.

**Budget.** The tunic adds 9,472 triangles near and 2,368 far, with one additional material for the lined fronts. The largest increases across the figures are 22.93% near, 20.13% far and 8.33% for materials. The shirt adds 6,144 triangles near and 1,536 far and uses the original 12 materials. Both use two embedded textures and one sidecar. Every figure is within the 25% allowance. Counts on both sheets give the individual increases relative to the body stage.

**Measured motion and repeatability.** All seven tunics and all seven shirts measured zero skin and zero trousers outside at both levels, in walk, run, the ground sit, the slash and the two-arm reach. The elder's near seated hem went from p05/p95 of 0.63/2.02 to 0.966/0.996. The first stepped cuff had an overhead p95 of 1.75× on the child. Giving both sides of the short cuff the same upper-arm attachment removed that stretch. Each exported figure has 82 joints and 15 expressions. For each outfit, Blender played all 87 takes per export, each of 1,218 clip comparisons returned 0.00° and 0.0 cm, and the hands and skeleton checks passed.

Independent regenerations matched byte for byte for all 14 GLBs and all 14 face sidecars of each outfit, including `none`. Every undressed GLB matched its body-stage hash, and the walk and run shoulder percentiles matched the body-stage measurements.

A preliminary sheet completed its photographs and failed while hashing a shirt source that had moved during a rebuild. The sheet now takes its manifest hashes from the staged copies used for rendering and checks those hashes before reusing captures. The release sheet job exited 143 during the far play view. Its retry verified the completed capture groups against their input hashes and regenerated the unfinished views. A preliminary shirt repeat exited 143 before both build extremes. The release repeat covered all seven figures and both levels.

**Scope.** The probe measures posed mesh intersections and registered vertices emerging through their garment, at 13 sample times per take and one staged two-arm reach. It includes the brass trim, leather sash, and the lining of the free panels. The split panels leave the leggings visible between the thighs in the ground sit. The inside elbow remains visible on the elder and slim. These garment tests do not establish that the bare elbow's volume, the man's side-nape waviness or the seated shin–ankle graze have been corrected.
