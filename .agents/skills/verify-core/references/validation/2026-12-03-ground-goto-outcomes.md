# Ground work follows the authority's completion

The nightly failure was reproduced on a draw with a 20.236 s player clear. The scene
read wood at 13 s, then replaced the still-running activity. The same historical
nightly commit passed with faster work. This change only touches the harness and
gate. The player reads the existing `my_act_outcomes` view with its own identity.
Admin reads of `activity` supply the observed start and scheduled end, not the
player's outcome. The activity deadline includes knack, practice and equipment.

Clear and plant both wait for their own outcome and verify the corresponding
effect. The two graph paths wait for the observed work to stop before checking
effects. The nearby `heed` and `bond_decline` sleeps cover a fight window or bond
expiry, not a work-completion assertion. No related waits were changed there.

Five consecutive fresh default-seed worlds on the final driver (runs
`core-ggfix-uipe8n-3` through `-7`) passed all 17 checks each. In run 4,
the four player clears were scheduled for 13.449, 13.317, 13.190 and
13.067 s and all returned `done` with wood. In run 3, the player plants
took 7.820–8.049 s and all returned `done` with the planting chronicle
row. These were natural draws, with no speed or knack override.

`just living-check` and `living/tools/scene_gate_selftest.py` passed.
The gate test checked that scene-driver, Rhai skill and authority act paths
select `ground_goto` in the acting group. The full merge gate was not run.
