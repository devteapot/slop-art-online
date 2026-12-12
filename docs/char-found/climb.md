# Character climb

## 1 · Harbour oilskin

The split coat uses the shirt cage. A high collar and an ochre storm flap widen the shoulders above rolled cuffs. The flap drops to a point between the shoulder blades. A diagonal fly, turned boot tops and an offset canvas apron carry the design through the front and profile. Removing the apron also removes its rear knot and ties.

[Lineup](climb-1-lineup.png) · [Crowd at 58° Middle](climb-1-crowd.png) · [Four cuts in grey](climb-1-grey.png) · [Near](climb-1.png) · [Far](climb-1-far.png) · [Turns](climb-1-turns.png) · [Edges and tunic controls](climb-1-edges.png) · [Motion L2](climb-1-motion.png) · [Motion L1](climb-1-motion-far.png) · [Corrected reach](climb-1-reach.png) · [Checks and tile record](evidence/climb-1.json)

Set `OUTFIT=oilskin` for [mixes.sh](../../living/tools/blender/found/mixes.sh) and [builds.sh](../../living/tools/blender/found/builds.sh). The default palette is `tide`. Set `APRON=0` for the coat alone. [outfit_batch.sh](../../living/tools/blender/found/outfit_batch.sh) rebuilds the study against `bd988b1cb` and prints the photography commands. All three original cuts repeat byte for byte.

On seven bodies at both levels, 53 samples per export found no oilskin-caused skin, trouser or canvas crossings. The woman's walk retains 16 near and 9 far crossings already present on the same undressed vertices. With clearance at 60 Hz the sampled sit and slash peaks fell from 16 and 80 on main to zero in either apron state. The earlier tunic at `3223d0ac1` reproduces the published 24.

**Floor flag.** Foot joint heights, travel and airborne intervals match main. The seated mesh reaches 7–12 mm below the floor, 1–7 mm less than the shirt. Relative to the shirt, the tails dip up to 20 mm farther in `sit_ground_down_f` and the man's shoulder flap reaches 24 mm farther in `death`. The rig, face, hair and hands are unchanged.

## 2 · Waxed coat and split tails

The sleeves now turn back below the elbow. The storm flap sits closer to the shoulder. An ochre edge follows the longer split tails, and the canvas wraps around the waist into wider rear ties. The collar moves partway with the jaw. The bob and optional long cut clear the rim on this coat.

[Lineup](climb-2-lineup.png) · [Crowd at 58° Middle](climb-2-crowd.png) · [Four cuts in grey](climb-2-grey.png) · [Near](climb-2.png) · [Far](climb-2-far.png) · [Turns](climb-2-turns.png) · [Edges and tunic controls](climb-2-edges.png) · [Motion L2](climb-2-motion.png) · [Motion L1](climb-2-motion-far.png) · [Corrected reach](climb-2-reach.png) · [Finishes and long hair](climb-2-finishes.png) · [Floor](climb-2-ground.png) · [Checks and tile record](evidence/climb-2.json)

The finish pairs hold geometry, colour and sun fixed. Wax, leather, brass and canvas use roughness 0.48, 0.58, 0.32 and 0.95 respectively. Only brass has metalness (0.85). The oilskin uses all 12 material slots, one more active draw than before. Default cuts stay within 25% of each bare mesh. With long hair, both near examples and the far woman exceed that limit against their default hair. All four stay below it against matching long hair.

Neither apron state had skin, trouser, sleeve or canvas crossings in 53 poses per export. The corrected sit and slash also cleared. Against the shirt, the minimum in `sit_ground_down_f` is now 0–5 mm higher and `death` is level. Both clips still go below the floor by 31–47 mm and 53–90 mm respectively. The worst remaining difference below the shirt is 3 mm in a sideways step. Foot motion matches main.

Run [outfit_batch.sh](../../living/tools/blender/found/outfit_batch.sh) with `bd988b1cb` and a fresh study name. Follow its four printed commands, adding `--previous docs/char-found/evidence/climb-1.json` to the last for the comparison with the kept coat. The evidence also preserves the private fittings and a separate viewer repeat.
