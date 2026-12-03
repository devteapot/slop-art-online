---
name: verify
description: "Entry point for verifying Slop Art Online's living core. Picks the surface skill for a change or a symptom (core, generation, client, player, ui, minds, llm, knowledge) and owns the shared harness: launch, doctor, scratch verify-* databases, SQL, the player identity, the observer, cleanup, evidence and validation records, and the scene gate. Use before claiming living-core behavior works, when a change touches a surface, or to find which layer an error comes from."
---

# Verify the living core

The living core (`living/`, see `docs/LIVING_CORE.md`) is verified surface by surface. Each surface has its own skill and feature map, so a failure can be traced to the layer that owns it. This skill holds what they share: the harness, the safety rules, the evidence conventions and the map from changes and symptoms to surfaces.

## Surfaces

| Surface | Skill | What it proves | Free tier | Opt-in tier |
| --- | --- | --- | --- | --- |
| Core rules and loop | `verify-core` | 60 Hz tick, behavior graphs, skills (declared in the script) and laws, needs, life course, wildlife, combat, deliberate acts, the world's records and hooks (agreements, demands, regard) | scripted scenes and cargo tests | – |
| World generation | `verify-generation` | worlds built from seeds, compiled in or given to a floor module at runtime (`create_floor`, staged `genesis`): map, settlements, people, animals, resources; authored-world compilation | publishes and compiles | model drafting of authored worlds |
| Client protocol | `verify-client` | what a connecting client sees and may do: subscriptions, table and view visibility, reducer permissions per identity | WebSocket probe client | – |
| Human player | `verify-player` | a person's character: join, move, act, speak, fight (the skill bar), refusals, death and rejoin | player identity over HTTP | – |
| Game interface | `verify-ui` | the game client's interface D: windows, talking, names on screen, items on people, the skill bar, offers, the wheel, the recipe grid, facing sight, themes, the cursor while the view turns or zooms, a crowd's drawing | the real client headless through its live script on `verify-ui-*` worlds, `check.py` scenarios | – |
| Internal agents (minds) | `verify-minds` | the mind service turns requests into installed behavior, speech and consolidated memory; trials (one mind in a scripted or open-ended world, `living/tools/trials.py`) | real mind service against a fake model server; `trials.py run --fake` | real models: a short smoke check, and trial batches |
| LLM integration | `verify-llm` | model routing, overflow, outage gate, JSON repair, journaling | fake provider scenarios | one live check per provider |
| Knowledge | `verify-knowledge` | know-how, tablets, teaching, learning; the personal memory graph, recall and fading | scripted scenes, scratch Neo4j runs | – |

The browser observer (`living/viewer`) has no verification skill: it is a simple developer client that the game's interface replaces. Until then, `verify-core` covers the viewer's display sync (`living/viewer/src/sync.rs` tests), and `$V observer shot` takes a screenshot of a scratch world.

External agents (a provider-agnostic connector) are not implemented yet. When the connector exists, `verify-agent-external` gets a scripted tier and a real-agent tier.

Opt-in tiers make paid model calls. Run them only after the user authorizes that specific run.

## Which surface to verify

- **For a change:** run the skill of every surface the change touches.
  - Tables, reducers, subscriptions or views also touch `verify-client`.
  - A rule that minds rely on also touches `verify-minds`.
  - Viewer display sync touches `verify-core`. Viewer controls and panels have no skill until the proper UI exists; check them by hand with `$V observer start` and a browser.
- **For a symptom, find the lowest layer that still reproduces it.** Do not stop at the first layer that shows the failure; an authority defect shows in the observer too. At each boundary, check that layer's input and output, and keep going down while the failure persists:
  1. **Screen.** Does the game client show something other than the rows it receives? `verify-ui` drives it and dumps its state; the observer by hand or with `$V observer shot`.
  2. **Client.** Does a real client fail to receive or call what it should? Subscribe to the exact rows with `.agents/skills/verify-client/scripts/drive.py --run <run> --query "<SQL>" --seconds 10 --save <name>` (add `--as-player` for the player's view); see `verify-client` "Check one query during triage".
  3. **Who acted.** For something a player did, `verify-player`. For something an AI character did or said, `verify-minds`, then `verify-llm` for what the model was sent and returned, and `verify-knowledge` when it concerns what a character knows or remembers.
  4. **Rules.** `verify-core` for the rule's effect, and `verify-generation` when the world was built wrong.

  Example: a speech line missing from the UI. If the client receives the `chronicle` row, the viewer owns the bug. If no row exists, check who should have spoken. A player's `human_say` is covered by `verify-player`. A mind's line is covered by `verify-minds`; that line exists only if the model replied, which `verify-llm` checks. Only when the reducer was called and still wrote nothing is it `verify-core`.
- **After a surface's shape changes** (its tables, reducers, protocol, controls, seed or config format), run `maintain-verification-skill` on that surface's skill in the same change.

## Shared harness

All surface skills use `scripts/verify.py` (Python standard library only), run from the repository root. Let `V=.agents/skills/verify/scripts/verify.py`. A surface skill may ship its own scripts in its own `scripts/` directory, but launch, cleanup and identity handling stay here.

Every run has a name (`--run <run>`) and a directory `.local/living/verify/<run>/` (git-ignored) holding `state.json`, `actions.log`, saved SQL snapshots and screenshots. Use a distinct run name per surface and attempt, for example `core-0412`, so concurrent runs never share a database.

### Launch

```bash
$V launch --run <run> [--seed world]
```

- Starts the SpacetimeDB container `sao-living_spacetimedb_1` (`http://127.0.0.1:3300`, image `v2.14.1`) if it is down, without Neo4j, and records that the run started it. Startup takes 1–2 minutes. The helper polls `/v1/ping` because `docker compose up --wait` can hang under podman-compose. The same name holds under Docker Compose (Docker Desktop on the laptop), because `compose.yml` pins `container_name`; the `/wasm` mount's `/host_mnt` prefix there is stripped.
- Builds the module from the working tree. The default seed is `living/seeds/world.json` (`realm-4`: 512×512 tiles, about 190 people and 80 animals). Another `--seed <name>` builds in `living/target/verify-<seed>` and leaves the active module alone.
- The module is built `scoped` by default: the tables behind the perception views are private (docs/PERCEPTION.md). `LIVING_PERCEPTION=open` in the environment builds it with those nine tables public, for diagnostics and for verify-client's second build. The run's `state.json` records it as `perception`, and the launch log line names it.
- A detached orphan guard gives the run a 10-minute inactivity lease. Set `VERIFY_LEASE_SECONDS` at launch to change it (integer seconds, at least 2). Each `verify.py call`, `player` or `sql` command renews the lease, as do verify-ui actions and the driver while its client runs. The wrapper shell can exit between launch and the next command. Battle diagnostics supply their own supervising PID with `--driver-pid`, switching those runs to the 120-second process guard. When the lease expires, the guard checks ownership, pauses the world, confirms the pause through SQL and exits. See `world-guard.log` in the run directory. The guard also pauses the world at once when the host's free space is under `SLOP_GUARD_FREE_FLOOR_GB` (15; `0` turns it off), read every 5 s, writes `world-guard-disk.json` and goes on guarding; a world it paused that way is not a valid run (docs/TRIAL_DISK.md, "The disk floor during a run"). Clean up an expired run and launch a fresh one. Launch checks the recorded database identity before updating or resetting an existing name. Use a new name for older scratch worlds without that record.
- Verify-ui reads the pause flag and samples the authority's live tick counter one second apart at scenario start and before using perception results. A paused world or stationary tick fails the scenario immediately.
- Publishes a fresh `verify-<run>` (or resets a recorded run with `--delete-data`) and installs `living/scripts/skills.rhai`, except for a seed with its own laws (`laws` or `laws_file`, e.g. Cullet's `worlds/cullet/laws.rhai`, docs/CULLET_RULES.md): its world installed them composed over the shipped script when it was created, and the plain script would drop them (hearths burning no fuel, needs pacing, trades and life stages off) while the seeded state still reflects them (`state.json` records `seed_laws`). The world ticks at 60 Hz right away. AI characters run their instinct graphs until a mind connects.
- Waits until the world is made before anything calls it (staged genesis, docs/STAGED_GENESIS.md: the world is made by scheduled steps after the publish returns; `living/tools/genesis_wait.py`, timeout `LIVING_GENESIS_TIMEOUT_S`, default 900 s), and `doctor` reports a world still being made (`world is made (genesis …)`).
- Either way, launch then reads the `script` row back and stops unless it is the seed's script: the shipped script with the seed's laws composed over it exactly as `floors::compose` does, or the shipped script alone. The composition is `living/tools/install_script.py`'s `seed_script` (the one Python copy, shared with `trials.py`). The log line names what happened and the script's sha256 (`state.json`: `script_sha256`). A `--keep-data` update of a world with laws keeps its creation's script, so after an edit of `skills.rhai` or the laws the read-back stops the launch; `python3 living/tools/install_script.py verify-<run> --seed <seed>` installs the composed script. `--seed none` (a floor module) gets the shipped script; `create_floor` composes the laws of the seed it is given.
- Since 2026-11-11 the install goes over HTTP as the world admin: the script is past the 128 KiB one command-line argument may hold, so `spacetime call ... install_script` cannot carry it. `$V call ... install_script @FILE` reads the arguments from a file, and `living/tools/install_script.py DB [SCRIPT] [--seed SEED]` installs any script, with a seed's laws composed over it when given `--seed`.
- `--keep-data` updates the run's existing database in place instead, as `just living-publish` does for the active world. Use it to prove that minds and clients recover from a module update with their data intact.
- **Update notes** (since look-1, docs/LOOK.md §7 "The update panic, traced"): SpacetimeDB 2.14.1 lets the outgoing module fire one more scheduled reducer after an update commits. When the update rewrote a table that call reads first (a column appended to `world`), the old module's cached index id is gone and it logs one `PANIC: tick … No such index`. That call is rolled back and harmless, and the new module ticks on. A module with the update guard (`common::schema_moved`, in every scheduled reducer) skips that call instead and logs "the database's tables changed under this module instance". So a world on a module without the guard takes the guard first (an update with no schema change), then the schema change. `verify-core`'s `scripts/updates.py` drives chains of updates and counts both.
- On the default seed, a `CARGO_TARGET_DIR` in the environment is the build directory, so the module published is the one just built there and not whatever another checkout left in `living/target` (other sessions overwrite it).
- **Your own server.** A worker that must not share the server runs its own `clockworklabs/spacetime:v2.14.1` container with its own volume, a `/wasm` mount and a port reachable on 127.0.0.1 (published on `127.0.0.1` or on every interface, as the Spark's trial server `slop-trials-stdb` is). It then sets `LIVING_STDB_CONTAINER` to the container's name and `LIVING_STDB_URL` to `http://127.0.0.1:<port>` for every command. `verify.py` and `living/tools/stdb` then use that container: publishing and HTTP must reach the same server, so the URL must name its port. The helper never starts or stops such a container. `verify-generation`, `verify-llm`, `verify-minds`, `verify-client`, `verify-ui`'s `drive.py` (since `layout-1`) and `verify-knowledge`'s `verify_knowledge.py`, `facts_mind.py` and `player_memory.py` read the same variables (`verify-knowledge` ran this way on 2026-11-11, `knowledge-20261111-132650`); its paid `residents_real.py` still hardcodes `:3300`.
- **Parallel first launches on a fresh server** (found 2026-11-21, `verify-wolf-w1-3` on a new `wf-stdb`, 16:53:57 +0100; fixed on branch `launch-login-lock`). `spacetime login --server-issued-login local` asks the server for a **new** identity (`POST /v1/identity`) and overwrites the container CLI's `cli.toml` every time it runs (seen in the pinned 2.14.1 image; the CLI reference does not document the flag). Launch used to check whether the CLI was logged in and log it in if not, with nothing between the two: four launches on a just-created container each logged in, kept the token of their own login, and published through the CLI as whichever identity was written last, so one world's install, sent with its launch's token, was refused (`install_script failed: 530 admin only`). Now `living/tools/cli_login.py` takes the first login once: a launch that finds the CLI not logged in takes an exclusive lock for that container (`~/.cache/slop-cli-login/<container>.lock`, shared by every checkout), checks again, and only then logs in; `trials.py up` uses it too. `python3 living/tools/cli_login_selftest.py` checks it with a fake CLI (8 at once: one login, one identity), and `--server CONTAINER --url URL` on a fresh scratch container (4 parallel `admin_token(initialize=True)`: one token, the CLI's own).
- `--target-dir DIR` builds the module in `DIR`, for example `.local/living/verify/<run>/target`, so a run never shares a build directory with another run. The module is copied into the server's `/wasm` mount as `living_authority_verify_<run>.wasm`, and cleanup removes the copy. The helper reads the mount from the container, so a run from a git worktree also publishes its own build this way instead of the main checkout's. Before publishing, `launch` refuses a module that holds a host path (`/home/`, `/Users/`, `CARGO_HOME`, the checkout; [`living/tools/host_paths.py`](../../../living/tools/host_paths.py)), naming its first paths: it was built around `living/tools/rustc-remap`, usually through a `RUSTC` in the environment or an older copy of `sccache-rustc` as `RUSTC_WRAPPER` ([TOOLING.md](../../../docs/TOOLING.md#byte-identical-wasm)).

### Doctor

```bash
$V doctor --run <run>
```

Read-only. It confirms:

- the container is up and answers `/v1/ping`;
- the image is `v2.14.1`;
- `verify-<run>` exists, is not paused, and its `stats.ticks` advances (read as the owner; `stats` is private);
- the world runs its seed's laws: the installed `script` row ends with the seed's overlay (`installed script carries seed cullet's laws`), or has no overlay for a seed without laws, and a seed's `day_minutes` is the world's `day_ms`. A scene that installed its own script since launch fails this on purpose; reinstall with `python3 living/tools/install_script.py verify-<run> --seed <seed>`;
- the module is newer than the authority sources;
- the observer answers, when this run started it.

Run it before the first drive and after anything surprising.

### Identities and state

- `$V call --run <run> REDUCER 'ARGS_JSON' [--as-player | --as-admin] [--expect-refusal TEXT]` calls any reducer over HTTP. Without a flag it calls anonymously. `--expect-refusal TEXT` succeeds only if the call is refused with `TEXT` in the error, which proves a permission without putting a token on the command line, for example `$V call --run <run> set_paused '[true]' --as-player --expect-refusal "admin only"`.
- `$V player --run <run> join|move|act|say …` calls the player reducers (`join`, `human_move`, `human_act`, `human_say`). It uses a fresh non-admin identity from `POST /v1/identity`, kept in private run state.
- `$V sql --run <run> "<query>" [--as-player | --anonymous] [--save NAME]` runs SQL over HTTP.
  - With no flag it uses the world admin's token (the database owner), read from the container's CLI and kept in memory, as the observer and the mind service read. Since 2026-11-09 most tables are private developer truth (docs/PERCEPTION.md): `thought`, `persona`, `belief`, `brain`, `chronicle`, `stats` and the rest, and in a `scoped` build `body`, `character`, `vitals` and `experience` too. Use it to inspect state, never to prove a permission. `--as-admin` is accepted and means the same.
  - `--as-player` uses the run's player identity; a player reads its own state through views (`SELECT * FROM my_characters`, `my_experience`, `seen_bodies`, …).
  - `--anonymous` uses no identity and sees only public tables.
  - `--save` writes the rows to `<run>/NAME.json`.
- **The world's own law values.** A script reads them with `own_laws(query)` from `living/tools/law_values.py`: `sys.path.insert(0, str(ROOT / "living/tools"))`, then `from law_values import own_laws`. `query` is the script's own owner SQL helper, taking a query and returning rows as dicts; the result is `{name: value as JSON text}`. Since `law-override` (docs/LAW_OVERRIDE.md) the values are in the public `law_override` table, and `world_law` is no longer written. The helper lays `law_override` over `world_law`, so it also reads a module from before that branch: main's before arms and older trial wasm tags. Never read `world_law` alone: on a current module it holds only values copied at migration, never a later edit. `python3 living/tools/law_values_selftest.py` checks the helper.
- Admin calls go through `living/tools/stdb` (the in-container CLI identity is the world admin), for example `living/tools/stdb call -s local verify-<run> place_near 12 40`. Admin calls only set up scenes; they never prove what a player or client can do.

### Observer

```bash
$V observer --run <run> start            # trunk serve on :8330; the first build can take minutes
$V observer --run <run> shot <name>      # headless Chromium screenshot of ?db=verify-<run>
```

The observer reads private tables as the database owner. `shot` hands it the owner's token in the page's fragment (`#token=…`, never sent to a server and left out of the log); a browser opened by hand needs the same fragment (`$V sql` does not print the token: take it from `living/tools/stdb login show --token`). One observer on `:8330` serves every run. `.local/living/verify/observer.json` records its process (pid and start time) and the runs using it. A second run's `start` joins it; each run's cleanup leaves it running until the last user leaves. An observer started outside verification is used but never stopped.

### Cleanup

```bash
$V cleanup --run <run> [--keep-db]
```

- Leaves the observer if other runs still use it; otherwise stops it.
- Requires the scratch database name, server and identity recorded at launch. Cleanup refuses unrecorded databases, older records without an identity, reference names and the kept play and walk worlds.
- A publish the server refused (a seed's `init` error, an `init` out of energy) raises in the world guard and leaves no database. Launch removes the module copy then, and records the attempt (`publish_attempted` in `state.json`) before publishing, so a driver can tell a refused publish from none, and cleanup of such a run removes the guard's lease (and any module copy) once SQL answers 404 for the database; it refuses if the database answers. The server's error is in the run's `world-guard.log` (since `law-compose`, 2026-11-20).
- The epoch check detects a world reset in place under the same database identity. Set the clock through owner SQL using `$V sql --run <run> "UPDATE world SET epoch_ms = <milliseconds> WHERE id = 0"`. This records the new epoch for cleanup and the orphan guard in both guard modes. The verify-ui noon fixtures use this command. An epoch changed outside the harness still causes cleanup to refuse.
- Pauses and verifies the pause before deleting `verify-<run>` (the one shared rule, `living/tools/world_delete.py` `pause_confirmed`, through `trial_archive.finish`; self-test `python3 living/tools/world_delete_test.py`, with a fake HTTP server: no delete without a confirmed pause). Launch with `--archive-commitlog` to save and validate a compressed commitlog and SHA-256 sidecar under `~/slop-evidence/` before deletion. With `--keep-db`, the world stays paused. Battle diagnostics enable archiving. See `docs/TRIAL_DISK.md`.
- Stops the SpacetimeDB container only if this run started it and no other `verify-*` database is live, with a 60 s grace period. Exit code 137 means podman forced the stop with SIGKILL; report it as forced. The server runs as PID 1 and handles SIGINT but not SIGTERM. Cleanup therefore sends SIGINT, and `living/deploy/compose.yml` sets `stop_signal: SIGINT`; a clean stop exits 0 within a second.
- Drops the player and bystander tokens. The evidence directory is kept.

Run cleanup after failed attempts too.

## Scene gate

`living/tools/scene_gate.py` (`just living-scene-gate`, and `just living-merge <branch> --scenes`, docs/TOOLING.md) runs a fixed set of this harness's cases on scratch `verify-gate-<stamp>-*` databases when a change touches behaviour: verify-core `tick`, `sight`, `senses`, `refusal`, `skirmish`, and, only when a merge touches the battle fixture, the stance records, a graph's relation filter, blows or the scene (`lib.rs`, `records.rs`, `brain.rs`, `combat.rs`, `living/rules/src/records.rs`, `battle_viewers.py`, `scenes.py`: `SIDES_BATTLE_PATHS`), `sides_battle` (a Cullet world: `spawn_battle_sides` 60 in 2 sides, fallen within 30 s, no use at a resident or one's own side, no resident dead in 60 s); since gate-say-path (2026-11-23), only when a merge touches speech, `say`, `heard_first` and `audience` and verify-player's `speak` and `told` on a fresh default-seed world of their own (the speech group: `SPEECH_PATHS`, `speech.rs`, `earshot.rs`, `mind.rs`, the rules' `normalize.rs`, `saying.rs`, `ways.rs`, `graph.rs`, `script/speech.rs`; or a changed hunk of `brain.rs`, `perceive.rs` or `skills.rhai` naming speech, `SPEECH_WORDS`), and only when it touches steering (`motion.rs`, the rules' `steer.rs`, `steer_drive.rs`, `nav.rs`: `STEERING_PATHS`), `flee_wall` and `pursue_last_seen` on another (the steering group); only when it touches acts (`ACTS_PATHS`: the authority's `acts.rs`, `outcomes.rs`, the rules' `acts.rs`, `outcome.rs`), `act_gaps`, `act_replace` and `truthful_refusals` (the acting group); only when it touches blows (`COMBAT_PATHS`: the authority's `combat.rs`, `codes.rs`, the rules' `combat.rs`), `committed`, `dodge_told`, `health_seen` and `seize` (the fight group) and `outcomes` on its own island world; the speech, steering, acting, fight and outcomes groups run as a second wave after the existing groups finish. `LIVING_GATE_GROUPS` caps each wave separately (default 10, 0 for all groups within a wave); verify-minds `roundtrip`, `acts`, `dealings`, `conversation` (`--no-unit-tests`: the check ran them); verify-player `combat --scene all` (`combat.py` names each check's `scene`); verify-client `cues` (`cues.py` on a default-seed world: row-level security keeps each cue to its viewer, and the `cue_transport_on` law off writes none; with `near_tier.py`) and `motion_tables` (`motion_tables.py` on the same world: the public copy tables, `seen_body_copy` and `seen_character_copy`, reach only their viewer, and each law off empties its table at once; the gate builds the SDK probe first) `combat_feed` (`combat_feed.py` on the same world: a player's combat feed as event rows reaches only its viewer, equals `my_combat`'s rows and death screen, and the `combat_feed_on` law off writes none), and, only when a merge touches `frame.rs`, `perception.rs`, `tables.rs`, `combat.rs` or its drivers (`COPY_PRIVACY_PATHS`), `copy_privacy` (`battle_viewers.py --privacy`: 16 viewers round a 60-fighter battle on an island module, every copy row each viewer receives its own, side probes, paused table-equals-view and the kill switch; it builds `gate-load` and the probe); `mind-unit`, living-mind's cargo tests. Fake model only, no Neo4j; the trial server `slop-trials-stdb` by default. The drivers accept `gate-*` run names for it (`scenes.py`, `verify_minds.py`, `verify_llm.Run`). A failing case runs again once on a fresh world. A passing rerun excuses it only when every failed part matches the case's recorded flake (`CASES[c]["flaky"]["parts"]` in `scene_gate.py`); any other first failure blocks as `fail-unrecorded-flake`. To excuse a real flake, record it in the skill's validation records and add its exact part there. A case that fails twice blocks when it passes on main; red on main too is reported and kept on the red-on-main list (`just living-scene-gate reds`; `reds --add/--drop/--owner`, `recheck` on origin/main). The list is shared through git so every machine's gate sees it (the Spark's and dev-box's, each on its own server): the branch `red-on-main` holds one file, `red-on-main.json`, and is never merged into main. Every gate command fetches it first; every change is a commit pushed to it without force, fetched and retried when another writer got there first (one writer per clone at a time). The local file (`LIVING_GATE_REDS`, `~/slop-mq/red-on-main.json` on the Spark) is only a cache: when the fetch fails the gate says so and reads the cache, and a change made then fails without changing anything. `python3 living/tools/scene_gate_selftest.py` proves both directions between two clones, racing writers and the fallback. A listed part (`living-mind::<test>`, `combat:<scene>`) that fails is reported without failing its case. Known flakes under load, from the validation records: minds `dealings` (the demand or the rules' ask late), core `tick` (the pause after the giver's wait), player `combat` (staged fights in town geometry; its `kill` scene, listed), minds `conversation` (the talk-turn count once), living-mind's timing tests (`unreachable_provider_holds_calls`, listed); they get the same one retry, never a silent pass. Evidence: `.local/living/verify/gate-<stamp>/` (`gate.json`, each group's log) and each case's own run folder, printed per case. A change to one of these cases' drivers or names changes the gate: keep `CASES` in `scene_gate.py` in step.

The render group (docs/TOOLING.md, [the render group](../../../docs/TOOLING.md#the-render-group)) runs verify-ui's drawing and HUD cases when a merge changes how the client draws or its HUD: split by path into three halves. Character drawing (`characters/**`, `characters.rs`, `handmade.rs`, `compose.rs`, `lookdev.rs`, `looks.rs`, `style.rs`, `bodies.rs`, `anim.rs`, `gait.rs`, `ik.rs`, `twist.rs`, `mouth.rs`, `facing.rs`, `post.rs`, hair files) runs the character half: `looks` (Cullet), `hair`, `seat` (island). The camera, LOD and sight (`camera.rs`, `perf.rs`, `fade.rs`, `envs.rs`, `sightfield.rs`, `sightedge.rs`) run the camera half: `camera-faces`, `camera-lod`, `far` (island). The HUD (`ui/**`, `.agents/skills/verify-ui/features/body-clock.md`) runs the `ui` half: `body-clock` (island). Shaders (`living/game/src/*.wesl`), the client's manifest, or the verify-ui drivers run all seven. `check.py` runs them one at a time after every other group; `--render-only --force` runs all seven (`--render-split` is retired: the split is automatic). It needs the pinned render asset set (`living/tools/render_set.py`; `LIVING_GATE_RENDER_ASSETS`, default `~/slop-assets/current`, on dev-box): `render_set.py check` corrupt or stale fails setup (exit 2), then `render_set.py link`. A case fails on `check.py`'s exit and on its client logs' shader/pipeline, asset (`bevy_asset`) or panic ERROR lines, each named in its note; WARN never fails; a log saying the book lacks a key or the world's generation is "asset set stale" (exit 2). Without a set (the Spark) the gate runs `render-smoke` (VRoid bases, the look-dev tour, one live drive; shader and panic lines) and refuses the merge, printing `render: not run here; needs a pinned asset set (dev-box)`, unless dev-box recorded a pass for the same content on the `render-passes` branch covering every half the merge needs (`run --render-only` there; a character-half pass does not cover a camera or ui change; a full pass from before the split covers character and camera; a case recorded red on main covers only while the red-on-main list holds it, and is reported `recorded-red-on-main`, never passed). The gate records the host's 1-minute load at the start and end of each render and render-smoke run and warns over 8 (`LIVING_GATE_LOAD_WARN`), for its own runs and for a recorded pass's. When `LIVING_GATE_RENDER_LOCK` is set (a path, or `1` for `SLOP_RENDER_LOCK` / `~/.local/state/slop-build/render.lock`; unset or `0` disables it), the gate holds that lock exclusively around the render group's cases only (including `--render-only`), touching `<lock>.pending` while waiting so shared render holders queue behind it; callers must not also wrap `scene_gate.py` in `flock -x` on the same lock or it deadlocks (docs/TOOLING.md, [Render work and render gates](../../../docs/TOOLING.md#render-work-and-render-gates)). Evidence: `gate-<stamp>-<tag>-cul`/`-isl` run folders, `ui/checks-<case>.json` and each drive's `client.log`.

Before running those scenes, the gate measures genesis fuel: it publishes fresh
`verify-gate-<stamp>-fuel-<seed>` worlds for island, Cullet, cullet-laws, plan-test and the
default world, reads `init`'s Wasmtime fuel per run from the server's `/v1/metrics` (two runs on a
fresh publish) and deletes them through `cleanup`. Over 90% of the 120e9 budget fails, a missing
metric fails, and a seed with a baseline for this rustc in `living/tools/genesis_fuel_baselines.json`
may not rise more than 0.1% above it. When the staged-genesis reporter `living/tools/genesis_fuel.py`
exists, each scheduled step is also checked against its own budget. Each seed prints a
`scene-gate: genesis <seed>: …` line and gets a record in `genesis.json` and `gate.json`. Genesis
failures block before the scenes, with no retry or red-on-main exception.
The verify-generation cases `generation-default`, `generation-island` and `generation-cullet`
(`generation.py --smoke`) read the world, island, cullet and cullet-laws genesis worlds before
they are deleted; a failing check is a part `<case>:<seed>:<check>` the red-on-main list can hold.
`just living-scene-gate seeds` (and `living-merge`, before the check) compares every compiled seed
with its `living/seeds/worlds/<world>/` sources, files only; see [seed
freshness](../../../docs/TOOLING.md#seed-freshness).
`just living-scene-gate run --genesis-only` measures without scenes; `just living-scene-gate
genesis-baseline <genesis.json> <seed>` records a baseline. See [genesis fuel in the tooling
guide](../../../docs/TOOLING.md#genesis-fuel) for the rules, toolchains and overrides.

## Safety rules

- Only publish or delete `verify-*` databases. The same server holds paused reference worlds (`aske-coast*`, `stage*`). Never publish, reset, pause or delete them, and never run `living/tools/lab.py --reclaim`.
- Keep run names short: a database name of 64 characters or more breaks SpacetimeDB 2.14.1's `/names` route, and with it `spacetime list` for every database on the server. `verify.py launch` refuses names over 63 characters (docs/TRIAL_DISK.md).
- `just living-reset` and `just living-publish` target the active world. Do not use them for verification.
- Kill only processes your run started, by pid. Never `pkill -f` a pattern that also appears in your own command line.
- Neo4j: `:7689` (A) is full and holds the paused worlds' minds; never write to it. Mind-side checks use run names starting with `verify-`, and their cleanup removes only nodes with that run.
- The public observer (`sao-observer-web`, `sao-tunnel`, `https://sos.carlid.dev`) was retired on 2026-11-09; its services are stopped and disabled on the dev-box. Do not start them again during verification.
- Concurrent runs share the SpacetimeDB server and the observer. Cleanup stops the container only if its own run started it and no other `verify-*` database is live. It stops the observer only when it is the last run using it.
- `LIVING_STDB_URL` may only name a local container: the shared one (`http://127.0.0.1:3300`) or a worker's own, named with `LIVING_STDB_CONTAINER` ("Your own server" above). Publishing goes through that container's CLI, so the URL must be the same server's port on 127.0.0.1; any other URL would split one proof across two servers.

## Evidence

Logs never contain tokens. Reconnect credentials for players and the scratch Neo4j password are kept in mode 0600 files under `${XDG_STATE_HOME:-$HOME/.local/state}/slop-art-online/verify/<checkout>/`, outside the evidence tree. Cleanup drops those credentials. The gate and soak game clients use a mode 0600 token file in an OS temporary directory for the lifetime of the run.

A proof contains three things:

- **the action:** `actions.log`, with each reducer call and its status;
- **the resulting state:** before and after snapshots from the authority;
- **the visible result:** a screenshot or client log, for changes a user sees.

Proof standards:

- Exercise the real path for the surface. A player acts through the player identity; a client proof uses a real client connection; a mind proof uses the real `living-mind` binary.
- A `200` response proves acceptance, not effect. Check the effect in the tables.
- Record refusals with their error text when a refusal is the behavior under test.
- Name the commit and whether `living/` had uncommitted changes; `launch` logs both.
- Say what was not covered.
- These skills do not establish performance or scale. Those claims follow `AGENTS.md` and `docs/PERFORMANCE_CONTRACT.md`.

Each surface skill has `features/README.md` (its map) and `references/validation/` (its records). This directory's `references/validation/` records the harness's own runs.

### Validation records

- Write one new file per validated run, `references/validation/<YYYY-MM-DD>-<HHMM>-<branch-or-run>.md` (UTC), in each surface skill the run covered. Never edit an existing record: a rerun, a pass after merging main or a correction gets its own file that names the record it follows. Two branches then never edit the same lines.
- The newest files are the last validated runs. `python3 .agents/skills/verify/scripts/latest_validation.py` lists the newest record of every surface (`--surface core -n 5` for more).
- `history.md` beside them is the single record kept until 2026-11-12, and it is closed.
- A branch that still edits `references/validation.md`: merge main, then run `latest_validation.py --split`. It moves the sections main lacks into a new `<stamp>-<branch>.md` per skill and restores `history.md`. `latest_validation.py --check` fails while a `validation.md`, a misnamed record or an edited `history.md` remains.
