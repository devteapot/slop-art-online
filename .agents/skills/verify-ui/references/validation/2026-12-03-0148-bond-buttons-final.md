# bond-buttons (rebased onto main `3ba4aadda`, final `bond-decline` contract)

**Branch** `bond-buttons`, rebased cleanly (zero conflicts) onto `origin/main` (`3ba4aadda`, which carries the Spark's final `bond-decline` contract). Follows [2026-11-27-1519-bond-buttons.md](2026-11-27-1519-bond-buttons.md). Laptop, shared SpacetimeDB `v2.14.1` at `127.0.0.1:3300`. Release `living-game` and authority WASM (`living_authority_verify_ui_bb_1203_0243.wasm`, seed `island`, perception `scoped`, script sha256 `6bc1cf121fb9`) were built in `$HOME/.cache/bond-buttons-target` through `build-slot` (`BUILD_SLOTS=1`) from rebased commit `379cf4d26` (`living/` had no uncommitted changes; only `.agents/skills/verify-ui/` was edited for the `kin` scene and feature map).

**What changed for the final contract.**
- `.agents/skills/verify-ui/scripts/check.py` (`kin`) and `.agents/skills/verify-ui/features/kin.md`:
  - **Out-of-sight withdraw now succeeds:** partner D stays 40 m out of sight throughout the entire drive (`near`/`away` syncs removed; `unseen` leak checks now cover every dump). Clicking `Withdraw` (`person:bond:<D>:0`) deletes `bond_offer` `990001`, produces an `ok` `act_outcome` with `what: "withdraw → person"`, clears the card and button, shows the note `"Withdraw › person (Withdrew your offer to start a family with …)"`, and tells D `"Verifier withdrew their offer to start a family."`.
  - **Genuine refusal case (maker out of sight):** after E's incoming courting offer opens `Person<E>` with `Accept` left of `Decline`, `sync:e_away` moves E 40 m out of sight (`place_at|(mx+40)|(my+1)`). Clicking `Decline` (`person:bond:<E>:1`) is refused truthfully (`code: "unseen"`, `why: "a stranger is not in sight"`, no raw `#N`), the note reads `"A stranger is not in sight"`, and the offer row and card stay.
  - `sync:e_near` brings E back beside the player; clicking `Decline` turns the offer down (`"Decline › person (Declined a stranger's offer to start a family)"`, maker E told `"A stranger declined your offer to start a family."`).
  - Offered again (`sync:court2`), `Accept` (left button) takes the offer up (`expecting` row created) and drops my own standing offer to D.

## Tests

- `cargo test -p living-rules`: **388 passed, 0 failed, 17 ignored**. Includes `the_game_client_names_no_new_skills`, `a_courting_offer_is_answered_by_the_skills_on_bond`, `a_place_may_have_a_label_of_its_own`, `the_rules_are_the_same_without_any_declaration` and `the_shipped_worlds_install_with_their_declarations`.
- `cargo test --release -p living-game`: **269 passed, 0 failed, 1 ignored** (`ik::spots::uneven_ground_spots`). Includes `ui::kin::tests::the_shipped_script_has_the_words_and_the_act`.

## Runs

Scratch island world `verify-ui-bb-1203-0243`, deleted cleanly after the runs (`verify.py cleanup`). Evidence kept in `.local/living/verify/ui-bb-1203-0243/ui/` and copied to `/Users/carlid/dev/slop-art-online/.local/living/parity-kin/bond-buttons-final/`.

- `kin`: **38/38**
  - Out-of-sight withdraw (D #5 at 40 m, unseen): `verbs: Withdraw → {"bond":990001,"do":"decline","target":{"id":5}}`, row gone, `act_outcome` `ok: true, what: "withdraw → person", code: "done"`, note `"Withdraw › person (Withdrew your offer to start a family with Tobin Marrow)"`, D `experience` `"Verifier withdrew their offer to start a family."`.
  - Incoming offer from E (#6): `person:bond:6:0` `"Accept"` left of `:1` `"Decline"`.
  - Out-of-sight decline (`sync:e_away`, E unseen): `verbs: Decline → {"bond":10,"do":"decline","target":{"id":6}}`, `act_outcome` `ok: false, code: "unseen", why: "a stranger is not in sight"` (no `#N`), note `"A stranger is not in sight"`, row 10 and card stayed.
  - Back in sight (`sync:e_near`): `verbs: Decline → {"bond":10,"do":"decline","target":{"id":6}}`, row gone, note `"Decline › person (Declined a stranger's offer to start a family)"`, E `experience` `"A stranger declined your offer to start a family."`.
  - Offered again (id 12) with my own offer to D back: `verbs: Accept → {"bond":12,"do":"conceive","target":{"id":6}}`, child on the way (`expecting`), both offers and cards gone.
- `offers`: **24/24**
- `windows`: **16/16**
- `body-clock`: **37/37**
- **115 passed, 0 failed** in total. Zero `ERROR` lines in any `client.log`.

## Not covered

- The rules' own refusals of a named expired or already-gone offer (`"that offer has expired"`, `"that offer is gone"`); covered by `verify-player` `bond_decline.py`.
- A `det` comparison against main (presentation-only `_ui` `order`/`labels`; `the_rules_are_the_same_without_any_declaration` passes, and authority reads only `label`, which is unchanged).
