// Living core skill and needs rules. Functions only; the authority calls them at
// action start (check, duration) and completion (done), and when need rates change.
// `a.actor`, `a.target`, `a.item`, `a.qty`, `a.night`, `a.hour` — see rules/src/script.rs.

// ---- world laws (read once per script revision; parameters for the engine) ----------

fn laws() {
    #{
        fire_warmth: 3.5, shelter_warmth: 2.5,
        gestation_days: 1.0, bond_window_s: 120.0,
        crowd: 6, danger_near: 8.0, danger_far: 12.0,
        repeat_failure_s: 120.0,
        // Whoever strikes, shoots or casts is told how it came out (an `own` experience): a blow's
        // hit, guard or kill when it lands, a missile's when it strikes, is dodged, hits a wall or
        // nothing, or flies out of the shooter's sight (docs/COMBAT_MIND.md §3.1). Off: only
        // notable skills (attack) and failures are told, as before 2026-11-11.
        force_outcomes: true,
        road_speed: 1.4,
        // Steering: where bodies slow down and cut corners, and how often they look again
        // (how each creature turns and keeps apart is its `motion` law).
        slow_radius: 1.2, corner_radius: 0.9,
        steer_s: 2.0, crowd_hz: 3.0, chase_hz: 4.0, combat_hz: 8.0,
        // How often a body smells afresh; between reads it keeps what it last smelled.
        scent_hz: 1.0,
        input_hz: 30.0, input_burst: 15.0,
        // Grass regrowth per grassy tile per growing game hour (0.0015 a real minute on the
        // 12-minute day): about one grazer per 300 grassy tiles (it was one per 70, and the
        // wilds filled with deer).
        pasture_regen_per_h: 0.00075,
        // Someone with no other person within this many tiles is alone (predators dare more).
        alone_within: 6.0,
        // A body within this many radians of facing something already faces it.
        face_slack: 0.35,
        // A flight runs until it is this many tiles farther from the threat than it began.
        flee_clear: 9.0,
        // Seconds a played character stands with no connection of its person before the
        // world's minds take it over (it keeps living; the person takes it back on return).
        takeover_s: 30.0,
        // How long one `follow` lasts before the follower looks again (seconds), and how far
        // `read` with nothing named looks for a sign (metres).
        follow_s: 12.0, read_sign_m: 8.0,
        // A movement held to a creature (follow, keep_distance, circle, close_in, back_off) goes
        // by where it was last seen while it is out of sight, and ends unseen this long (seconds).
        lost_after_s: 2.0,
        // Others of one's kind within this many metres are kin near (`a.actor.kin_near`).
        kin_near_m: 4.0,
        // How long a trade offer can be accepted and a request to join stands (seconds).
        trade_window_s: 180.0, join_window_s: 300.0,
        // Speech to no one in particular is for the only listener within this many metres.
        address_m: 6.0,
        // A sound at least this loud (its spec's `loudness`: a voice 1, a call 2.5, a baby's
        // cry 2.5, the blows of a fight 2) wakes a sleeper within this many metres who hears it.
        wake_loudness: 2.0, wake_reach: 8.0,
        // A creature in a player's sight stays seen until this far beyond it (metres). A chase
        // has no reach of its own: out of sight, the chaser goes to where it last saw them.
        keep_seen_m: 1.0,
        // A body that comes into the world: its hunger and energy.
        spawn_hunger: 25.0, spawn_energy: 85.0,
        // Grazing each grassy or forest tile holds.
        pasture_per_tile: 0.02,
        // A crying infant makes its carers think about it (false: it is only heard). A world
        // sets this in its seed's `rules`, like any law here. Every person has a mind: no law
        // turns minds off (docs/SEEDED_LIVES.md, "Every person a mind").
        cry_prompts_carers: true,
        // Speech records who heard each line, how far and how far off the speaker's facing
        // (the private `audience` table, kept a minute), for the minds' conversation rules
        // (LIVING_GREET, `nearest` by default). Off: nothing is written.
        speech_audience: true,
        // A line to someone who could not have heard it tells the speaker so ("Bram is too far
        // away: they could not have heard you."), never a "No answer" that reads as a refusal.
        // A plan's queued line to someone is not said into the air: dropped when the
        // conversation has moved past it (they spoke to the speaker, or the speaker answered
        // them, since the plan), and told to the speaker instead of said when they are beyond
        // the way's reach as it comes due. Off: the old words, and queued lines said when due.
        speech_truth: true,
        // A grown person longs for a child this many real minutes after its own birth or its
        // youngest child's (the most nurturing sooner, down to a sixth of it), and only while
        // carrying at least `longing_food` food (0: whatever it carries).
        longing_after_min: 20.0, longing_food: 0.0,
        // Sight that depends on facing (`senses(a).field`, docs/PERCEPTION.md). Off: one sees
        // the same distance all round, as before. On: full sight within `fov_focal_deg` of
        // where the body faces, `fov_side_share` of it out to `fov_side_deg`, and all round only
        // within `fov_near_m` (`fov_near_dark_m` in the dark); someone already seen stays seen
        // `fov_margin_deg` past an edge. A light on someone (`glow`) shows them only within the
        // field. Hearing stays all round.
        fov_on: false,
        cover_cliff_step_m: 2.0,
        cover_brush_min_fill: 0.6,
        cover_brush_on: true,
        cover_eye_height_m: 1.6,
        gaze_on: false,
        cover_sight_on: false,
        // Known ground (docs/MOVEMENT_MIND.md): how far ground is seen by day, metres (at night,
        // one's own sight); the most 4 m cells one look marks (0: no cap; the rest come with
        // later looks); whether walks are planned over what each walker has seen instead of the
        // map; and the cost of a metre of unseen ground in such a plan.
        ground_sight_m: 24.0, known_cells_pass: 0.0, nav_belief: false, unknown_cost: 1.5,
        // The wolves' spacing reflex (docs/PACK_MIND.md): their starting instincts carry,
        // beside each hunt, a weighted desire to keep apart from mates while closing on the
        // prey (hold 3-5 m from it, 4 m from other wolves one sees). An instinct, so a wolf's
        // own mind may change it. Read when a wolf's starting graph is installed; a world turns
        // it off with false.
        pack_reflex: true,
        // A body struck this many seconds ago cannot fall asleep; nor while the one who last
        // struck it, in a fight still on, is within `wake_reach` (`sleep_check`, every
        // controller alike).
        alert_after_hit_s: 15.0, alert_while_attacker_near: true,
        // A rest, a sleep, work, eating or play that ends well is still seen until the body's
        // next look, which takes it up again or turns to something else: no blink of doing
        // nothing between two rests (doing-renew). False: seen doing nothing until then.
        renew_in_place: true,
        // Who a behaviour graph's `relation: "stranger"` filter matches (docs/STRANGERS.md).
        // Off: anyone one has no relation row about (feelings the mind wrote), or a relation
        // labelled "stranger". On: anyone whose name one does not know, the rule that names
        // people in scenes, percepts and memory (`perception::knows_name`).
        stranger_by_name: false,
        // What `threatened` (a graph's condition and weight, heed's) reads (perception parity,
        // docs/PERCEPTION_PARITY_AUDIT.md): on, a hostile move winding up at one, or a menace,
        // by someone one perceives (sight, its line, its field), as a player sees it; off, any
        // move aimed at one, seen or not (sight checked only under `fov_on`).
        perceived_threat_on: false,
        // Perception parity: a store's contents known only as seen inside it.
        perceived_holds_on: false,
        // Perception parity: a sound out of sight known only by its way and band, as heard.
        perceived_sound_on: false,
        // Perception parity: no fact a player has no view of (being the only one alive who
        // knows a technique, a person's scent).
        perceived_private_on: false,
        // Perception parity: a commotion only as seen, never through walls.
        perceived_commotion_on: false,
        // What a graph's `can` decides on (perception parity, docs/PERCEPTION_PARITY_AUDIT.md): on,
        // the world as the actor perceives it, as a player's client does (another's health by its
        // band, what it carries assumed to be what is asked, what it knows and its sex unknown, a
        // yield only when seen, whoever struck one only when seen; a predator counts the people it
        // sees by its prey); the act itself is still checked on the truth and refused if wrong.
        perceived_can_on: false,
        // Whom one fights (relation-fight, docs/WORLD_RULES.md "Whom one fights"): a graph's
        // `relation: enemy`/`friend` takes what the character said (`relation_fight`), then a
        // personal relation only when it is clear (trust -25 or less or a hostile word; 25 or more
        // or a friendly word), then the community's stance; minds are told the order and may say
        // `fight` (enemy or spare); a person's own blow says enemy. Off: any personal relation
        // row decides alone and hides the community's stance, as before; nothing is said or told.
        // On since relation-fight-on (2026-11-26, after the paid island comparison,
        // docs/RELATION_ISLAND_PAID.md); a world may set it false.
        relation_fight_on: true,
        // Attention cues (docs/ATTENTION.md): a mind may write what in what it perceives should
        // bring it to think about one of its stances, goals or projects. Off: none is matched.
        // A cue fires once per thing it matched within `cue_cooldown_s`, and a character is
        // brought to think by its cues at most once within `cue_gap_s`.
        // Cues are checked every `cue_check_s` (a world may trade freshness for cost).
        cues_on: false, cue_cooldown_s: 600.0, cue_gap_s: 60.0, cue_check_s: 1.0,
        // What each observer makes of each target (name known, the `perceived_of` answer) is
        // worked out once per transaction and shared by all who ask (`regard_cache`); off, each
        // asker works it out afresh, giving the same answers. `regard_cache_check` (a diagnostic)
        // compares every shared answer with a fresh one and logs any difference.
        regard_cache: true, regard_cache_check: false,
        // Diagnostics, off in play (docs/COMBAT_PHASE.md).
        sweep_keep_memory: false, sweep_keep_check: false,
        // A diagnostic: while profiling, also time the parts of a graph's evaluation.
        profile_detail: false,
        latency_nav_from: 0,
        latency_fast: false,
        // A diagnostic, off in play: each deliberate act's course is logged (docs/INPUT_LATENCY.md).
        latency_acts: false,
        // Whether a mind's deliberate acts replace the act in progress as a player's command does
        // (docs/INPUT_LATENCY.md, "Mind acts replace"); on by default since 2026-11-22, the
        // owner's decision. Off: they wait for it to end, as before.
        mind_act_replaces: true,
        // A replacing act (a player's, or a mind's under the law above) is checked before what is
        // under way is broken off; each act costs an input as moving does; a walk given up for
        // another is noticed; the same act again goes on instead of starting over (on by default
        // since 2026-11-22, the owner's decision) (docs/INPUT_LATENCY.md, "Act replacement gaps").
        act_replace_checks: true,
        act_input_cost: true,
        act_turned_back: true,
        act_same_continues: true,
        // How a fighter's work is done (docs/BATTLE_SCALE.md, battle-cheap), none of it changing what
        // anyone perceives or does: a move's check before it starts given only the fields it reads;
        // the body's alarms answered from the last answer while no field crosses one of their
        // levels. The `_check` laws (diagnostics) also work each out the whole way and count any
        // difference; `warmth_check` likewise for warmth.
        check_ctx_plan: true, check_ctx_check: false, alarm_cells: true, alarm_cells_check: false, warmth_check: false,
        // The body's statuses by their parts; the check asks the whole law too (a diagnostic).
        status_parts: true, status_parts_check: false,
        // A body's scene worked out as far as each reader asks; `scene_lazy_check` (a diagnostic)
        // also works each answer out from the whole scene and counts any difference.
        scene_lazy: true, scene_lazy_check: false,
        // The chronicle's repeat check reads its newest rows first; noticing reads the structures
        // in sight in place. Their `_check` laws (diagnostics) also do each the whole way and
        // count any difference.
        chronicle_recent: true, chronicle_recent_check: false, notice_inplace: true, notice_inplace_check: false,
        // A look checks only the structures new since the last look, or outside its sight then;
        // `notice_delta_check` (a diagnostic) checks that every one skipped was already familiar.
        notice_delta: true, notice_delta_check: false,
        seen_ranges: true, seen_ranges_check: false, seen_ranges_max_pairs: 128.0,
        // How what is near a player, or fighting it, reaches the player's client: as cues at once,
        // behind near copies that follow every 500 ms (on, since frame-views' acceptance), or at the
        // player's frames (off). Delivery only: the client ends on the same rows either way
        // (docs/PERCEPTION.md).
        cue_transport_on: true,
        // Whether what a player sees is split into what is near it and the rest, each delivered
        // apart (on), or delivered together (off; with cue_transport_on off too, as before).
        near_tier_on: true,
        // Whether a player's motion copies reach its client as rows of a table only that player
        // can read (row-level security; on, since bv-defaults-on after the copy-privacy proofs) or
        // only through the motion views (off: the kill switch). The views show the same either
        // way (docs/BATTLE_VIEWERS.md).
        motion_tables_on: true,
        // The same for what a player perceives of the creatures it sees (its `seen_characters`
        // rows mirrored into a table only that player can read; on since bv-defaults-on).
        characters_table_on: true,
        // Whether a player's copies of the fighters it sees (their moves and health bands) reach its
        // client as rows of a table only that player can read (`seen_fighter_copy`, row-level
        // security; on, since combat-defaults: the client reads it, combat-switches) or only
        // through the fighter views (off: the kill switch). The views show the same either way
        // (docs/BATTLE_VIEWERS.md).
        fighter_tables_on: true,
        // What a player's character perceived of fights reaching its client as event rows only
        // that player can read (`combat_feed`, row-level security; on) or only through the
        // `my_combat` view (off: the kill switch). On since combat-defaults, after the client
        // reads it (combat-switches) and the commitlog measurement (docs/BATTLE_VIEWERS.md).
        combat_feed_on: true,
        // Whether a player's experience lines reach its client as rows of a table only that player
        // can read (`experience_copy`, written as lines are released; experience-incremental) as
        // well as through `my_experience`; off: the kill switch. The client reads either the same.
        lines_table_on: true, lines_table_check: false,
        // A measuring aid (off): each tick writes its own time in µs to a private row a watcher
        // reads, to time the steps (docs/TICK_RATE.md "The step marker").
        tick_marker_on: false,
        // A bystander (one who sees an event it is not party to) is woken by what it sees at most
        // once per `witness_wake_ms` (docs/BATTLE_SCALE.md); what it sees is still told at once,
        // in full. 0: woken by each sight, as before.
        witness_wake_ms: 500.0,
        // Battle laws (docs/BATTLE_LAWS.md, prototypes; 0 or the value here is off in play):
        // at most this many creatures a player sees at once (the nearest, engaged first)...
        far_cap: 0.0,
        // ...a player's sweep less often above this many in sight (at most 3x the period)...
        crowd_sweep_n: 0.0,
        // ...the longest interval between its frames in a crowd (ms; 0: the built-in 100)...
        crowd_frame_max_ms: 0.0,
        // ...whether a fighter on the combat cadence is woken by what it sees as a bystander...
        fighter_bystander_wakes: true,
        // ...and the metres a far creature's motion copy may drift before it is rewritten.
        far_motion_tol_m: 0.0,
        // ...and how often one in a fight weighs what to do (docs/BATTLE_LAWS.md (d)): 15, as before.
        combat_eval_hz: 15.0,
        // heed (docs/ATTENTION_BUDGET.md): off until the owner's play-test; the ceiling on every capacity, set from cost;
        // how long a creature that made contact (a blow that landed, was blocked or dodged) stays
        // an individual whatever one heeds.
        heed_on: false, heed_ceiling: 16.0, heed_contact_s: 4.0,
        // ...and the window closing speed is measured over (seconds): smoothed, so one sweep's
        // step does not flip who stands out.
        heed_closing_s: 1.0,
        // A diagnostic, off in play: the authority logs each heed pass, windup and blow of a
        // character with a mind (the verify-core heed scene reads them).
        heed_trace: false,
        familiar_limit: 2048.0, familiar_regard: false,
        // ...and for players too (with heed_on): their perceived set is whom they heed, the rest of
        // their sight a counted throng. Off until its own play-test.
        heed_players: false,
        // docs/NEURAL_BODY.md
        body_delegate_on: false, body_lease_ms: 750.0, body_brief_max_s: 300.0,
        // A test switch (docs/PERCEPTION.md, "Module memory and rollback"), 0 in play: a step the
        // world fails on purpose, to prove nothing kept in module memory outlives a failed one.
        memory_test: 0.0,
        // A diagnostic, off in play (docs/COMBAT_PHASE.md): the clock, the random draws and
        // housekeeping follow the tick count alone, and each tick logs table hashes.
        // Paused player commands use the completed tick's time and per-actor draws.
        // `det_stop` pauses the world at the named tick (0: never).
        det_clock: false, det_stop: 0.0,
        // What an onlooker sees of fights it is not party to is told as one line per
        // `witness_fold_ms` (docs/BATTLE_SCALE.md, fix 4): every blow it could see, by who struck
        // whom, with counts and outcomes, and who fell. A blow at it or by it is told at once.
        // 0: each fight's first blow told at once on its own line, as before.
        witness_fold_ms: 2000.0,
        // The fast lane (docs/FAST_LANE.md): a mind-run character's re-plan between blows, asked
        // on a blow taken or when the same creature is seen to start the same move at it
        // `seen_again_n` times in a fight (counted for the trigger only, never told). Across the
        // world at most `fast_lane_rate` are issued a second and `fast_lane_inflight` at once;
        // a character's start `fast_lane_gap_s` apart; a trigger waiting `fast_lane_stale_s` is dropped.
        fast_lane_on: false, seen_again_n: 3.0, fast_lane_rate: 2.0, fast_lane_inflight: 4.0, fast_lane_gap_s: 6.0, fast_lane_stale_s: 8.0,
        // First sights (docs/FIRST_SIGHT.md): seeing someone one cannot place (whose name one
        // does not know, and who is near enough to make out) for the first time asks one's mind
        // for a thought, at most once within `first_sight_gap_s`. Off: it is only noticed.
        first_sight_thinks: false, first_sight_gap_s: 300.0,
        // A line one's mind decided to say to someone, coming due after one heard another
        // address them since one decided, is not said yet: one is told and thinks again with
        // that line in front of one (docs/FIRST_SIGHT.md, "Crowds"). Off: it is said.
        heard_first_rethinks: false,
        // The think prompt's framing (docs/FRAMING.md): off, a mind starts from why it is
        // thinking now; on, what just happened is shown beside what it perceives, and it thinks
        // about whatever matters to it now (the neutral framing, replayed as N2).
        think_framing: false,
        // Perception parity for outsider/throng/heed relations (off as shipped): on, `outsider`
        // requires known or visible affiliation, `count` skips throng on relation filters, and
        // `heed` gates candidate relations on `made_out`.
        outsider_parity: false,
        // Perception parity for mind prompts: off, prompts carry the full scene and background as
        // before; on, minds' prompts omit or degrade facts a player of the same character cannot
        // perceive (others' hunger and yielded countdown, sub-windup "about to release" timing,
        // private rhythm and join_request tables, structure contents, far kinship, and the global
        // know_how scan behind `sole`; bond offers stay, as players see them in my_bond_offers).
        prompt_parity: false,
        // Earshot (docs/COMMUNICATION.md §17): a person's scene says whom a line said now would
        // reach, at each way, among the people they perceive, and a player's `my_earshot` the
        // same. On as shipped since earshot-on (2026-11-13); off, neither is told.
        earshot: true,
        fov_focal_deg: 70.0, fov_side_deg: 110.0, fov_side_share: 0.3333,
        fov_near_m: 3.0, fov_near_dark_m: 2.0, fov_margin_deg: 10.0,
        // What is heard but not seen (only while the field is on) is told by its distance:
        // near within `heard_near_m`, close within `heard_close_m`, far out to hearing; it
        // lingers `heard_linger_s` after it was last heard.
        heard_near_m: 5.0, heard_close_m: 15.0, heard_linger_s: 2.0,
        // A held look (`human_face`): a change within `look_slack_deg` of the look held (or
        // of where the body stands facing) is nothing new; walking, the body still goes where it
        // is told at full speed, and only its facing (head and chest: what it sees by, where a
        // guard faces) turns toward the look, at most `look_walk_deg` off its way.
        look_slack_deg: 10.0, look_walk_deg: 75.0,
        // Shipped facing turn rate in rad/s. Worlds can raise it with a laws overlay.
        turn_rate: 6.0,
        // Moving and breath (docs/STAMINA.md). A grown person's walk (m/s, before age, genes and
        // tiredness: `walk_base()`; a player's Settings offer 3.0 and 3.4), a person's run as a
        // share of its walk, and the fastest a road takes anyone (m/s; a body faster on its own,
        // a wolf at 5.1, keeps its speed: no one outruns a wolf, even on a road). An exhausted
        // body (energy below 10) walks at `tired_pace` of its pace.
        walk_base: 2.6, run_share: 1.65, run_top: 4.6, tired_pace: 0.8,
        // A wolf's and a deer's run as shares of their walks (3.4 and 3.7 m/s): paired with
        // `run_share`, they decide whether a running person outruns a wolf (docs/STAMINA.md).
        wolf_run: 1.5, deer_run: 1.5,
        // Breath (`stamina`, real seconds, the `pools` law): the most one has rested, what comes
        // back a second from `stamina_delay_s` after the last effort, what a run and a held guard
        // take a second, what a run needs to start (or start again), and the tiredness (energy)
        // each point spent costs.
        stamina_max: 100.0, stamina_regen: 25.0, stamina_delay_s: 1.0, stamina_run: 4.0, stamina_guard: 4.0, stamina_resume: 30.0, stamina_tires: 0.02,
        // The third pool (`focus`; on screen the world's `pool_word("focus")`): its most, what comes
        // back a second, from how long after the last use.
        focus_max: 100.0, focus_regen: 3.0, focus_delay_s: 2.0,
        // What each move takes from its pool (`combat_pool`), paid at its release.
        cost_strike: 20.0, cost_bowshot: 6.0, cost_firebolt: 30.0, cost_heal: 35.0, cost_dodge: 20.0, cost_jump: 10.0, cost_block: 5.0,
        cost_attack: 20.0, cost_throw: 10.0, cost_shoot: 6.0, cost_threaten: 3.0,
        // Health and blows (docs/STAMINA.md, "Fight length"): a grown, whole body's health by
        // kind (read when a body comes into the world), a bare blow by kind, and what each
        // weapon or skill does before strength, skill and armor. Every blow does its full damage.
        // A fight between equals lasts tens of seconds, paced by breath: blows about half what they
        // were (strike 10, wolf 13), a wolf sturdier (55) and a deer as many bites from death as
        // before (40 at 13 a bite).
        hp_person: 100.0, hp_deer: 22.0, hp_wolf: 80.0,
        blow_person: 4.0, blow_deer: 2.0, blow_wolf: 7.0,
        dmg_spear: 9.0, dmg_strike: 5.0, dmg_strike_spear: 8.0, dmg_bowshot: 7.0, dmg_firebolt: 12.0, dmg_throw: 12.0, dmg_shoot: 8.0,
    }
}

// ---- senses (a law per creature, on the hot path) -----------------------------------
// Distances are in tiles, and a tile is one metre. The engine asks `senses(a)` for a creature's
// state and keeps the answer for every creature in the same state: the key is only what the
// law reads (here, whether it is night and whether the creature carries a torch). A passive or
// a skill that changes how far someone sees or hears is a line here, at no cost per look, as
// long as `reach` below still bounds it.

// How far one sees in each light: by day, at night with a lit torch in the pack, at night.
fn sight_in(light) { switch light { "day" => 11.0, "torch" => 9.0, _ => 6.0 } }
// How far speech carries to the ear.
fn hearing_of_people() { 9.0 }
fn light_of(a) { if !a.night { "day" } else if inv(a, "torch") > 0 { "torch" } else { "night" } }

fn senses(a) {
    let s = #{ sight: sight_in(light_of(a)), hearing: hearing_of_people() };
    if law("fov_on") { s.field = sight_field(a); }
    s
}

// ---- heed (docs/ATTENTION_BUDGET.md; read by the authority while its switch law is on) -----
// How many others a creature heeds: keeps track of as individuals; everyone else in sight is a
// throng. Seed content: a world may change every number. The engine clamps the answer to the
// world's heed ceiling (a law). `a.actor.factor` is the inborn knack times practice at the skill
// `heed_knack()` names (1.0 untrained, up to 1.6 with long practice); a world without that skill
// (the shipped ones: `watch` and the `keeping_watch` technique are an overlay's) reads 1.0.
// A person's base is 14 (the owner's decision, 2026-11-23, after docs/ATTENTION_E4.md).
fn heed_knack() { "watch" }
fn heed_capacity(a) {
    let c = switch a.actor.kind { "person" => 14.0, "wolf" => 8.0, "deer" => 6.0, _ => 6.0 };
    c *= switch a.actor.stage { "infant" => 0.3, "child" => 0.7, "elder" => 0.9, _ => 1.0 };
    c *= a.actor.factor;
    // A technique one can learn or be taught (a world that has it: keeping_watch).
    if knows(a, "keeping_watch") { c += 4.0; }
    // Tiredness and pain narrow attention; so does being out of breath.
    if a.actor.energy < 15.0 { c *= 0.6; } else if a.actor.energy < 35.0 { c *= 0.8; }
    let health = a.actor.hp / (max_hp(a.actor.kind) * a.actor.vitality);
    if health < 0.25 { c *= 0.6; } else if health < 0.5 { c *= 0.8; }
    if a.actor.stamina < 10.0 { c *= 0.85; }
    if c < 1.0 { 1.0 } else { c.floor() }
}
fn heed_capacity_law() {
    #{ cadence: "event",
       about: "How many others one keeps track of at once as individuals; everyone else in sight is seen as a throng. Tiredness, wounds and lost breath narrow it." }
}

// Band numbers are stable protocol values: Middle 0, Far 1, Near 2.
fn gaze_bands() {
    [
        #{ share: 1.0, focal_deg: law("fov_focal_deg"), side_deg: law("fov_side_deg") },
        #{ share: 1.30, focal_deg: 35.0, side_deg: 65.0 },
        #{ share: 0.60, focal_deg: 110.0, side_deg: 155.0 },
    ]
}

fn gaze_ceiling(band) {
    let day = sight_in("day");
    let widest = if band == 0 { max(day, declared_glow_cap()) } else { day };
    widest * gaze_bands()[band].share + law("keep_seen_m")
}

// The dispatcher calls this only in enabled worlds. Each world's senses(a) supplies its
// original light cap: the island's light levels or Cullet's daylight and torch floor.
fn gaze_view(a) {
    let s = senses(a);
    let bands = gaze_bands();
    let band = bands[a.gaze_band];
    let light_cap = s.sight;
    let day = sight_in("day");
    let ground = law("ground_sight_m");
    let ground_cap = if light_cap + 0.01 < day { min(light_cap, ground) } else { ground };
    let ground_ceiling = min(ground * band.share, ground);
    s.ground = min(ground_cap * band.share, ground_ceiling);
    s.sight = light_cap * band.share;
    if s.field == () { s.field = sight_field(a); }
    s.field.focal_deg = band.focal_deg;
    s.field.side_deg = band.side_deg;
    s.field.near_m = min(s.field.near_m, s.sight);
    s
}

fn declared_glow_cap() { 0.0 }

// How the view narrows away from facing (the `fov_*` laws); all round within the near ring,
// less of it in the dark.
fn sight_field(a) {
    #{
        focal_deg: law("fov_focal_deg"), side_deg: law("fov_side_deg"), side_share: law("fov_side_share"),
        near_m: if light_of(a) == "night" { law("fov_near_dark_m") } else { law("fov_near_m") },
        margin_deg: law("fov_margin_deg"),
    }
}

// What a creature heard but not seen sounds like (the kind told for it; "creature" where one
// cannot tell).
fn heard_as(kind) { if kind == "person" || kind == "deer" || kind == "wolf" { kind } else { "creature" } }

// The field of view in words, when the world's law turns it on.
fn field_about() {
    if !law("fov_on") { return ""; }
    ` One sees that far only within about ${short(law("fov_focal_deg"))} degrees either side of the way one faces, a third as far out to ${short(law("fov_side_deg"))} degrees, and behind only within ${short(law("fov_near_m"))} m (${short(law("fov_near_dark_m"))} m in the dark): one hears what is behind one, and turns to see it. A light on someone shows them only where one is looking.`
}

// A number for descriptions: at most two decimals, a whole number without its ".0".
fn short(x) { let r = (x * 100.0).round() / 100.0; if r == r.floor() { `${r.to_int()}` } else { `${r}` } }

fn senses_law() {
    let night_most = if sight_in("torch") > sight_in("night") { sight_in("torch") } else { sight_in("night") };
    #{
        cadence: "hot",
        topic: "senses",
        // The farthest anyone sees by day and by night, and hears: the engine gathers onlookers
        // within these before testing each one's own senses, and holds every answer to them.
        reach: #{ day: sight_in("day"), night: night_most, hearing: hearing_of_people() },
        about: `How far a creature sees and hears, in metres (one tile is one metre). By day one sees ${short(sight_in("day"))} m; at night ${short(sight_in("night"))} m, or ${short(sight_in("torch"))} m carrying a torch. Rock, walls and shut gates block the line of sight. Speech carries ${short(hearing_of_people())} m.${field_about()}`,
    }
}

// The words a speaker uses for someone by their relation to them (docs/COMMUNICATION.md §19):
// "Mother" said by a child names that child's parent, and a line said to someone else that uses it
// names the parent for every hearer (the naming detail, and a named hearer's turn). What the one
// named is to the speaker: parent, child, sibling, grandparent, grandchild or partner (the father
// or mother of one's child). Each relation's words by the body sex of the one named (body-sex):
// `female` words name only a woman or girl, `male` words only a man or boy, `any` words anyone in
// the relation. Someone whose sex the world does not hold is named by every word of the relation.
fn kin_terms() {
    #{
        parent: #{ female: ["mother", "mum", "mam", "mama", "mummy", "ma"], male: ["father", "dad", "da", "papa", "daddy", "pa"], any: ["parent"] },
        child: #{ female: ["daughter"], male: ["son"], any: [] },
        sibling: #{ female: ["sister"], male: ["brother"], any: [] },
        grandparent: #{ female: ["gran", "granny", "grandmother", "grandma", "nan", "nana"], male: ["grandfather", "grandpa", "grandad", "granddad"], any: ["grandparent"] },
        grandchild: #{ female: ["granddaughter"], male: ["grandson"], any: [] },
        partner: #{ female: ["wife"], male: ["husband"], any: [] },
    }
}

// ---- ways of speaking (read once per script revision; the speech primitive applies them) ----
// Each `<way>_speech()` is a way to say a line (docs/COMMUNICATION.md). Speech is not a skill: it
// never interrupts what the body is doing. The engine reads these maps when the script compiles
// and refuses a key it does not know, so a way cannot claim what the engine does not do.
//   about        what the way is, for minds (the world text) and players (the talk box).
//   label, order the word a client shows for it, and where it comes among the ways.
//   to           "optional" (the room, or one person) or "required" (one person).
//   words        who receives the words: `hearing` a share of each listener's own hearing,
//                or `within_m` metres (and never beyond the listener's hearing); `only_to:
//                true` gives them to the addressee alone.
//   noticed      who learns only that it was said, between whom: within `within_m`, those who
//                see the speaker (`seen`), as rows of `kind` reading `text` ({a} the speaker,
//                {b} the addressee as each one knows them).
//   said, said_to, heard, heard_to, heard_to_you   the words of the rows, before the line
//                itself (`: "…"` follows): {a} the speaker, {b} the addressee, {d} how far
//                the speaker is from the one who reads it (metres).
//   kind         the kind of the rows that carry the words ("speech").
//   animals      what an animal in range hears ("" nothing).
//   gap_s        seconds between two lines of this way (never under the 2 s speaking limit).
//   max_chars    longer lines are cut short.
//   needs        a technique of `know_how()` the speaker must know.
//   reach        the addressee must be within this many metres.
//   needs_sight  the addressee must be in sight.
//   introduces   a line with the speaker's own name tells it to those who receive the words.
//   names        a line to someone that holds their name tells it to those who receive the
//                words and see whom it was for (default: unless the words are for one ear).
//   salience     #{ addressed, overheard }.
//   loudness     how loud a line is (a voice 1, the default): one at least `wake_loudness` wakes
//                a sleeper within `wake_reach` m who receives the words; a quieter one waits
//                until it wakes and is told then as heard while asleep.
// A way's refusals are its `<way>_check(a)`: "" accepts the line, anything else refuses it in
// those words. The reducer returns exactly them, and the game client, which compiles this
// script, runs the same check before it sends, so a player sees the same words either way.
// `a.target` is the addressee (class "none" for the room; one who is not there, absent or dead,
// is a creature not alive and very far), `a.text` the line, `a.qty` the milliseconds since the
// speaker's last line in this way (4000000000 if never); nothing else (the install refuses a
// check that reads another field, such as the hour, which a client could not give). Both call
// `living_rules::script::speech::check_way`. A way that requires an addressee, a
// reach, a technique or a gap must refuse a line that breaks it (the install tries). Only the
// engine's own refusals are not here: a way it does not know, and two lines within 2 s.
fn say_speech() {
    #{ label: "Say", order: 0, about: "Speak aloud. Everyone within earshot hears you, also when you speak to one person.",
       words: #{ hearing: 1.0 }, to: "optional", gap_s: 2.0, max_chars: 400, loudness: 1.0 }
}
// How far a whisper goes, and how near one sees that someone whispered.
fn whisper_reach() { 1.5 }
fn whisper_noticed_within() { 6.0 }
fn whisper_check(a) {
    if a.target.class == "none" { return "a whisper needs someone to whisper to"; }
    if !a.target.alive || a.target.dist > whisper_reach() { return "too far to whisper: step closer"; }
    ""
}
fn whisper_speech() {
    #{ label: "Whisper", order: 1,
       about: `Whisper to someone beside you (within ${short(whisper_reach())} m). Only they hear the words; people within ${short(whisper_noticed_within())} m who see you may notice that you whispered to them, but not what.`,
       to: "required", reach: whisper_reach(), words: #{ within_m: whisper_reach(), only_to: true }, kind: "whisper",
       noticed: #{ within_m: whisper_noticed_within(), seen: true, kind: "whispered", text: "{a} whispers something to {b}.", salience: 0.3 },
       said: "You whispered", said_to: "You whispered to {b}", heard_to_you: "{a} whispers to you", gap_s: 2.0, max_chars: 400, loudness: 0.2 }
}
// A call carries this many times a voice, to people and animals alike, and comes at most once
// every few seconds.
fn call_carry() { 2.5 }
fn call_gap_s() { 6.0 }
fn call_check(a) {
    if a.qty < (call_gap_s() * 1000.0).to_int() { return "too soon to call out again: wait a few seconds"; }
    ""
}
fn call_speech() {
    #{ label: "Call out", order: 2,
       about: `Call out over a distance: everyone within ${short(hearing_of_people() * call_carry())} m hears you, and animals too (a shout can startle deer or draw wolves). Short lines (80 characters), at most one every ${short(call_gap_s())} s.`,
       to: "optional", words: #{ hearing: call_carry() }, animals: "a person shouting",
       said: "You called out", said_to: "You called out to {b}", heard: "{a} calls out{how} from about {d} m", heard_to: "{a} calls out to {b} from about {d} m", heard_to_you: "{a} calls out to you from about {d} m",
       gap_s: call_gap_s(), max_chars: 80, loudness: call_carry() }
}

// ---- moving (a law per creature, on the hot path) -----------------------------------
// How a creature moves besides its walking pace (`move_speed`): its run, its flight and the
// pace it steps aside at, as shares of its walk; how fast it turns (radians a second) and how
// much of its speed it keeps in the sharpest turns; how far it keeps from other bodies
// (metres) and how strongly that bends its way; how far a wander may turn from the way it was
// heading (radians) and for how long after stopping it still keeps that way (seconds). Asked per creature at every steering step and
// kept per state, like senses: the shipped law reads nothing, so every creature shares it.
// A person runs `run_share` times its walk: 1.65, about 4.3 m/s at the 2.6 walk, the fastest the
// run still reads as a natural run in the game (the laptop's look-dev, 2026-11-11; at 4.8 it
// scurries); animals keep their own
// run (a wolf 5.1 m/s, a deer 5.55). A road speeds no one past `run_top` (m/s), and a run costs
// breath (`pools`).
fn motion(a) {
    #{ run: switch a.actor.kind { "person" => law("run_share"), "wolf" => law("wolf_run"), "deer" => law("deer_run"), _ => 1.5 }, flee: 1.15, aside: 0.8, turn_rate: law("turn_rate"), turn_slow: 0.4, separation: 0.8, separation_weight: 0.9, wander_turn: 1.2, wander_keep_s: 60.0, top: law("run_top"), charge: a.actor.kind == "wolf" }
}

// A grown, rested body of a kind at its normal pace (for descriptions).
fn walk_of(kind) { try { return move_speed(#{ actor: #{ kind: kind, stage: "adult", speed: 1.0, energy: 100.0 } }); } catch { } 0.0 }

fn motion_law() {
    let m = motion(#{ actor: #{ kind: "person", stage: "adult" }, night: false });
    #{
        cadence: "hot",
        topic: "moving",
        covers: ["move_speed", "slowed"],
        about: `How creatures move, in metres a second. Grown people walk ${short(walk_of("person"))}, wolves ${short(walk_of("wolf"))}, deer ${short(walk_of("deer"))}; the young, the old and the exhausted are slower. A person runs ${short(m.run)} times its walk (a wolf ${short(law("wolf_run"))} times, a deer ${short(law("deer_run"))}; no road takes anyone past ${short(m.top)} m/s), at a cost of breath: running is for hurry, flight and fights. A flight runs while breath lasts, else goes ${short(m.flee)} times one's walk; stepping aside is ${short(m.aside)} times. Bodies turn at about ${short(m.turn_rate)} radians a second, slowing in sharp turns, and keep about ${short(m.separation)} m from others when they can. A stroll (wander) keeps roughly the way it was going, turning at most about ${short(m.wander_turn)} radians, even after a stop of up to ${short(m.wander_keep_s)} s.`,
    }
}

// What an observer perceives of a target it sees (docs/PERCEPTION.md). `p.observer` has
// `kind` and `knows`; `p.target` has `kind`, `known` (its name is known to the observer) and
// `revealed` (what a skill use such as `appraise` shows for a while); `p.self`, `p.night`.
// Returns which fields the observer gets: `name` (else a label such as "a stranger") and
// `health` ("band", "exact" or "none").
fn perceived_of(p) {
    let name = p.self || p.target.known || (p.observer.kind != "person" && p.observer.kind == p.target.kind);
    let health = if p.self || p.target.revealed.contains("health") { "exact" } else { "band" };
    #{ name: name, health: health }
}

fn knows(a, t) { a.actor.knows.contains(t) }

fn inv(a, item) {
    let n = a.actor.inv[item];
    if n == () { 0 } else { n }
}

// Every kind of structure, in order, with what it does for those near it (read once when the
// script compiles; docs/WORLD_RULES.md, "Goods, recipes and fuel"):
//   warms   a fire that needs no feeding: near it counts as near a fire (within fire_warmth; a
//           building that warms, a house with its hearth, within shelter_warmth)
//   roof    a roof: near it counts as sheltered (within shelter_warmth)
//   lights  how far it lights the dark (metres: lamplight, `a.actor.lit`); a kind that burns
//           lights only while lit, within the larger of this and its `burns.light`
//   burns   a fire that eats fuel: #{ fuel: the item trait it burns (its number is the units one
//           item gives), rate: units a game hour while lit, warmth and light: metres while lit,
//           holds: the most units it takes }. It is lit only while it holds fuel, warms and
//           lights only while lit, goes out when its fuel is spent and is lit again by feeding
//           it (feed). Its fuel is not an item to take back.
//   holds   a store: the most things it holds in all (store into it, take from it)
//   like    the kind it counts as wherever a kind is asked by name (a world's `store` with
//           `like: "storage"` is found by a graph's `nearest storage`)
//   seeded  only a world's seed places it, with the reason (data for the goods audit,
//           docs/GOODS.md; no rule reads it)
// Other traits are the rules' own data.
fn structures() {
    [
        #{ name: "campfire", warms: true },
        #{ name: "shelter", roof: true },
        #{ name: "storage", holds: 120 }, #{ name: "remains" },
        #{ name: "sign", kept_for: "what is written on it: anyone near who knows writing reads it" }, #{ name: "bush_patch" },
        #{ name: "house", warms: true, roof: true }, #{ name: "gate" }, #{ name: "trap" },
        // A town's common buildings: laid out by its founding plan (the seed's towns), not built
        // by anyone here; a world that builds them adds the recipes (`seeded`, below).
        #{ name: "hall", warms: true, roof: true, seeded: founding_plan() }, #{ name: "workshop", roof: true, seeded: founding_plan() }, #{ name: "market", seeded: founding_plan(), kept_for: "a place to trade: people meet there; no rule reads it" },
        #{ name: "inn", warms: true, roof: true, seeded: founding_plan() },
        // Gives no light in the shipped world; a world's laws say what it burns and lights.
        #{ name: "lamp", seeded: founding_plan() },
    ]
}
// Why a town's common buildings are only placed: a world's founding plan lays them out.
fn founding_plan() { "a town's founding plan lays it out; no recipe builds one in this world" }
fn structure_trait(kind, t) { let k = entry_of("structures", kind); if k == () { () } else { k[t] } }
// A fire: one that needs no feeding (a campfire), or one that burns fuel and warms (a hearth; a
// lamp burns oil for light, and is no fire to cook at).
fn fire_kind(kind) { let k = entry_of("structures", kind); k != () && ((k.burns != () && k.burns.warmth != () && k.burns.warmth > 0.0) || (k.warms == true && k.roof != true)) }
// The fire in reach burns now (a campfire always does; a hearth while it holds fuel).
fn burning(a) { a.target.class == "structure" && fire_kind(a.target.kind) && (burns_of(a.target.kind) == () || a.target.lit) }

// Share of the spoiling rate for food kept in a structure of a kind (a storage, remains): kept
// food lasts three times longer.
fn kept_spoil(kind) { 1.0 / 3.0 }
// How many berries a bush planted by someone grows to.
fn planted_max(kind) { 5.0 }
// What someone of an occupation knows from the start (seeded people; their seed may add more).
fn occupation_knows(occ) {
    switch occ {
        "fisher" => ["spear", "cooking", "fishing"],
        "farmer" => ["planting", "storage"],
        "builder" => ["shelter", "storage", "carpentry", "masonry"],
        "mason" => ["masonry", "toolmaking"],
        "carpenter" => ["shelter", "carpentry", "toolmaking"],
        "guard" => ["spear", "torch"],
        "hunter" => ["spear", "cloak", "torch", "trapping"],
        "cook" => ["cooking", "storage"],
        "scribe" => ["writing"],
        "healer" => ["cooking", "planting", "medicine"],
        "trader" => ["writing", "storage", "basketry"],
        _ => [],
    }
}

// Taking from a store is theft when it is someone else's, they are not of your people and you
// are not their guest: the owner, if it sees, is roused, and onlookers see you take it.
fn theft(a) {
    let o = a.target.owner;
    o != 0 && o != a.actor.id && !(a.actor.community != 0 && a.actor.community == a.target.community) && !a.target.hosts
}

// ---- what things and creatures are (read once when the script compiles) -------------------
// Every item of the world, in order, with its traits. Rules read traits instead of naming items:
//   cooks_to, smokes_to   what cooking or smoking it at a fire makes (`cook`, `smoke`)
//   fuel                  units of fuel one gives a fire that burns `fuel` (`feed`)
//   carry                 what one counts for in a pack against `carry_limit` (none: 1); arrows
//                         and marks are small, a tenth each
//   room                  what carrying one adds to the pack's limit (a basket's 20; the largest
//                         of what is carried counts, not their sum)
// Where an item comes from and what it is for is read from the rules (docs/GOODS.md, the goods
// audit `living-rules` `goods_audit`); an item the world does not make from what it has, or
// one made only to be kept, says so, with the reason (data only):
//   seeded                only a world's seed gives it: why
//   kept_for              what it is kept for when no rule reads it: why
// What a client shows of it (data only: no rule reads them; docs/WORLD_RULES.md lists the ids):
//   icon                  a short stable id the client draws it by
//   label                 its name for players, lower case as in a sentence
//   group                 where a pack or a recipe grid sorts it: food, fuel, material, tool,
//                         weapon, garment, glass, money (`living_rules::ui` ITEM_ICONS and
//                         ITEM_GROUPS hold the names)
// A recipe (`recipes()`) may ask for an item by name or for anything with a trait; a world adds
// traits of its own (`bakes_to`, `alkali`, `oil`) and the recipes and fires that read them.
fn items() {
    [
        #{ name: "berries", icon: "berries", label: "berries", group: "food" },
        #{ name: "fish", cooks_to: "cooked_fish", smokes_to: "smoked_fish", icon: "fish", label: "fish", group: "food" },
        #{ name: "meat", cooks_to: "cooked_meat", smokes_to: "smoked_meat", icon: "meat", label: "meat", group: "food" },
        #{ name: "cooked_fish", icon: "cooked_fish", label: "cooked fish", group: "food" },
        #{ name: "cooked_meat", icon: "cooked_meat", label: "cooked meat", group: "food" },
        #{ name: "wood", fuel: 1.0, icon: "wood", label: "wood", group: "material" },
        #{ name: "stone", icon: "stone", label: "stone", group: "material" },
        #{ name: "fiber", icon: "fiber", label: "fiber", group: "material" },
        #{ name: "spear", icon: "spear", label: "spear", group: "weapon" },
        #{ name: "hide", icon: "hide", label: "hide", group: "material" },
        #{ name: "cloak", icon: "cloak", label: "cloak", group: "garment" },
        #{ name: "torch", icon: "torch", label: "torch", group: "tool" },
        #{ name: "tablet", kept_for: "what is written on it: anyone who knows writing reads it", icon: "tablet", label: "tablet", group: "tool" },
        #{ name: "clay", icon: "clay", label: "clay", group: "material" },
        #{ name: "axe", icon: "axe", label: "axe", group: "tool" },
        #{ name: "pick", icon: "pick", label: "pick", group: "tool" },
        #{ name: "smoked_fish", icon: "smoked_fish", label: "smoked fish", group: "food" },
        #{ name: "smoked_meat", icon: "smoked_meat", label: "smoked meat", group: "food" },
        #{ name: "net", icon: "net", label: "net", group: "tool" },
        #{ name: "basket", room: 20.0, icon: "basket", label: "basket", group: "tool" },
        #{ name: "bow", icon: "bow", label: "bow", group: "weapon" },
        #{ name: "arrow", carry: 0.1, icon: "arrow", label: "arrow", group: "weapon" },
        #{ name: "salve", icon: "salve", label: "salve", group: "tool" },
        #{ name: "leather", icon: "leather", label: "leather", group: "material" },
        #{ name: "armor", icon: "armor", label: "armor", group: "garment" },
        // Money where a settlement uses it: stamped clay tallies, worth what people agree. A
        // world that makes it says how (a recipe); here the seed's towns hold what there is.
        #{ name: "mark", carry: 0.1, seeded: "money: a town's seed holds what there is; a world that mints it adds the recipe",
           kept_for: "money: given and taken in trade, worth what people agree", icon: "mark", label: "mark", group: "money" },
    ]
}
fn item_trait(item, t) { let i = entry_of("items", item); if i == () { () } else { i[t] } }
fn items_with(t) { having("items", t) }

// Every kind of creature, with what the rules ask of a kind (a kind the table does not name is
// taken as the first):
//   grazes                      eats grass where it stands (`graze`)
//   max_hp                      health when grown and whole
//   lunge                       how far a blow still carries past the attack's reach (metres)
//   blow                        the damage of its bare attack, before strength and skill
//   dodge_dist, dodge_speed     its dodge: a dash of so many metres at so many metres a second
//   carcass                     what its body leaves in its remains (items and amounts)
//   remains_h                   game hours its remains lie before they are gone
fn kinds() {
    [
        #{ name: "person", max_hp: law("hp_person"), lunge: 0.6, blow: law("blow_person"), dodge_dist: 2.6, dodge_speed: 5.2, carcass: #{}, remains_h: 120.0 },
        #{ name: "deer", grazes: true, max_hp: law("hp_deer"), lunge: 0.6, blow: law("blow_deer"), dodge_dist: 2.8, dodge_speed: 8.0, carcass: #{ meat: 5, hide: 1 }, remains_h: 60.0 },
        #{ name: "wolf", max_hp: law("hp_wolf"), lunge: 1.8, blow: law("blow_wolf"), dodge_dist: 2.4, dodge_speed: 8.0, carcass: #{ meat: 2, hide: 1 }, remains_h: 60.0 },
    ]
}
fn kind_of(kind) { let all = kinds(); for k in all { if k.name == kind { return k; } } all[0] }
// "a, b or c"
fn or_list(parts) {
    let out = "";
    for i in 0..parts.len() { if i > 0 { out += if i == parts.len() - 1 { " or " } else { ", " }; } out += parts[i]; }
    out
}

// ---- carrying and spoiling -------------------------------------------------

// How much a body can carry (a person's pack; an animal carries a mouthful), counted by each
// item's `carry` (an arrow is a tenth).
fn carry_limit(kind) { switch kind { "person" => 40.0, _ => 6.0 } }
// What one of an item counts for in a pack (its `carry`; 1 when it has none).
fn carry_of(item) { let c = item_trait(item, "carry"); if c == () { 1.0 } else { c } }
// What a pack's items count for together: one each, and the items with a `carry` of their own
// counted again at what they count for.
fn load(inv) {
    let n = 0;
    for k in inv.keys() { n += inv[k]; }
    for k in having("items", "carry") { let q = inv[k]; if q != () { n += q * (carry_of(k) - 1.0); } }
    n
}
fn carried(a) { load(a.actor.inv) }
// The most room what is carried adds (a basket's 20).
fn room_of(inv) {
    let r = 0.0;
    for k in having("items", "room") { let q = inv[k]; if q != () && q > 0 { let x = item_trait(k, "room"); if x > r { r = x; } } }
    r
}
// The limit of a pack holding `inv`.
fn pack_limit(kind, inv) { carry_limit(kind) + room_of(inv) }
// Counted to a ten-thousandth, so ten arrows fill what one stone does.
fn pack_full(a) { carried(a) + 0.0001 >= pack_limit(a.actor.kind, a.actor.inv) }
// Share of a food that spoils in a game hour (the engine turns it into real time for the
// world's day; on the 12-minute day a game hour is half a real minute): raw meat and fish within
// about a day, berries in a few days, cooked food more slowly. A storage keeps food three times
// longer.
fn spoil_per_h(item) {
    switch item {
        "meat" => 0.025,
        "fish" => 0.025,
        "berries" => 0.01,
        "cooked_meat" => 0.006,
        "cooked_fish" => 0.006,
        // Smoked food keeps for weeks: something to carry to another town.
        "smoked_meat" => 0.001,
        "smoked_fish" => 0.001,
        _ => 0.0,
    }
}
// Share of that rate for food an animal carries: a predator gorges at its kill and keeps the
// rest by it, so a deer feeds a wolf for about an hour instead of mostly rotting.
fn carried_spoil(kind) { switch kind { "person" => 1.0, _ => 0.25 } }

fn nutrition(item) {
    switch item {
        "berries" => 12.0,
        "fish" => 16.0,
        "meat" => 20.0,
        "cooked_fish" => 34.0,
        "cooked_meat" => 42.0,
        "smoked_fish" => 24.0,
        "smoked_meat" => 30.0,
        _ => 0.0,
    }
}

// ---- needs -------------------------------------------------------------

fn cold(a) {
    a.night && a.actor.kind == "person" && !a.actor.near_fire && !a.actor.near_shelter && inv(a, "cloak") == 0
}

fn wet(a) { a.raining && a.actor.kind == "person" && !a.actor.near_shelter }

// A cold that hurts (a floor may make every cold one): a winter night, or a night in the rain.
fn freezing(a) { a.season == "winter" || wet(a) }

// Survival is secondary (docs/SEEDED_LIVES.md, "Survival made secondary"): a person feels
// hungry from 50, about 42 real minutes (3.5 game days on the 12-minute day) before starving at 100.
fn body_state(a) {
    let fraction = a.actor.hp / (max_hp(a.actor.kind) * a.actor.vitality);
    #{ cold: cold(a), hungry: a.actor.hunger > 50.0, starving: a.actor.hunger >= 100.0,
       wound: if fraction < 0.15 { "barely alive" } else if fraction < 0.35 { "badly wounded" }
              else if fraction < 0.6 || a.actor.hurt_ago < 5000 { "hurt" } else { "" } }
}

// Need rates per game hour for a body's state (`per: "hour"`): the engine turns them into real
// time for the world's day length (rules/src/script.rs `NeedLaw`), so a world with a longer day
// keeps the same balance per game day. The engine asks this when the state changes and keeps the
// answer for every body in the same state; it then finishes the rates for each body's own
// hunger, energy and genes with the numbers given here:
//   hunger, energy            the state's rates (energy before the tiring gene)
//   starving_at, starving_hp  at or above this hunger, health changes by starving_hp
//   fed_below, rested_above   otherwise, below this hunger and above this energy, health
//   healing_hp                changes by healing_hp, times `healing` (age)
//   spent_at, spent_hp        at or below this energy, health changes by spent_hp as well
//   tiring_gene               a falling energy rate is divided by this gene
//   healing_gene              a rising health rate is multiplied by this gene
//   wet_energy, cold_hp       exposure, added last
//
// Targets for people on the 12-minute day (the island and the labs; docs/TRIALS.md "Fast
// iterations" 11): every person rate below is scaled by `person_pace`, so a person's hunger rises
// 0.6 a game hour awake (14.4 a game day; 1.2 a real minute there): a meal brought down to about
// 5 is wanted again at about 25 every 33 game hours (16–17 real minutes); it feels hungry at 50
// and starves at 100 about 83 game hours (42 minutes) later; starving takes about 167 game hours
// (seven game days) to kill a healthy body. Energy, rest, sleep, healing and exposure are scaled
// alike, so a person spends the same share of its time sleeping. An ordinary night outside is
// uncomfortable (tiring), not harmful; only winter nights and nights in the rain hurt without a
// fire, shelter or a warm cloak. Animals keep their own rates (the ecology is tuned on them).
// These numbers are the per-real-minute ones the 12-minute day had, halved (its game hour is half
// a real minute), so the island's rates in real time are what they were. `person_pace` was set
// to pace people's needs to real time on that day; it is now a share of the game-time rates, so
// a world with another day length sets its people's rates for its own day (a floor overlay).
fn person_pace(x) { 0.3 }
fn rates(a) {
    // A predator feeds big and rarely: a wolf lasts about two game hours on a deer.
    let hunger = switch a.actor.kind { "deer" => 3.0, "wolf" => 0.75, _ => 2.0 };
    let energy = -1.5;
    let act = a.actor.activity;
    if act == "sleep" {
        energy = if a.actor.near_shelter { 13.0 } else { 8.0 };
        hunger *= 0.5;
    } else if act == "rest" {
        energy = 3.0;
    }
    // Elders heal slower and tire sooner; infants get hungry more slowly. (Death of old age
    // comes at each creature's own point late in its lifespan.)
    let healing = 1.0;
    if a.actor.stage == "elder" {
        healing = 0.5;
        energy *= 1.3;
    }
    // A suckling animal lives mostly on its mother's milk (not modelled on the mother).
    if a.actor.stage == "infant" { hunger *= if a.actor.kind == "person" { 0.6 } else { 0.3 }; }
    // Asked once each: a law called with `a` gets its own copy of the whole context, so asking
    // `cold(a)` three times cost three copies (the fuel budget, docs/LIVING_CORE.md).
    let is_cold = cold(a);
    let is_wet = wet(a);
    let r = #{
        per: "hour",
        hunger: hunger, energy: energy,
        // Starving hurts; fed and rested, a body heals; with no energy left, it suffers.
        starving_at: 100.0, starving_hp: -2.0,
        fed_below: 70.0, rested_above: 15.0, healing_hp: 1.5, healing: healing,
        spent_at: 0.0, spent_hp: -1.0,
        // Inborn endurance slows tiring; vitality speeds healing; a big appetite makes one
        // hungry sooner; hardiness divides what cold and wet weather take.
        tiring_gene: "endurance", healing_gene: "vitality", appetite_gene: "appetite", hardiness_gene: "hardiness",
        // Exposure tires: rain soaks people out from under a roof (a cloak keeps some of it
        // off), and a cold night without a fire, shelter or warm cloak is uncomfortable.
        wet_energy: (if is_wet { if inv(a, "cloak") > 0 { -0.5 } else { -1.25 } } else { 0.0 })
            + (if is_cold { -0.75 } else { 0.0 }),
        // A cold night hurts only in winter or in the rain (a storm night).
        cold_hp: if is_cold && freezing(a) { if a.season == "winter" { -1.5 } else { -0.75 } } else { 0.0 },
    };
    if a.actor.kind == "person" {
        let k = person_pace(0);
        for f in ["hunger", "energy", "starving_hp", "healing_hp", "spent_hp", "wet_energy", "cold_hp"] { r[f] = r[f] * k; }
    }
    r
}

// A grown person's walk (m/s), the `walk_base` law: a world (or a player's setting, through
// `set_world_law`) changes it without replacing `move_speed`.
fn walk_base() { law("walk_base") }
fn move_speed(a) {
    let base = switch a.actor.kind { "deer" => 3.7, "wolf" => 3.4, _ => walk_base() };
    if a.actor.stage == "infant" { base *= 0.4; } else if a.actor.stage == "child" { base *= 0.8; } else if a.actor.stage == "elder" { base *= 0.85; }
    base *= a.actor.speed;
    if a.actor.energy < 10.0 { base * law("tired_pace") } else { base }
}
// Why a body walks slower than its pace, in the words its status shows and its mind feels ("":
// it is not slowed). Every slowdown in `move_speed` but age has its words here; `slowed(a)`
// (a skill's context: the scene a mind reads) and `status_of` (the body: a player's pill and the
// mind's felt words) both ask `slow_words`, so a world changes them in one place.
fn slow_words(kind, energy) { if energy < 10.0 { "exhausted, so you walk slower" } else { "" } }
fn slowed(a) { slow_words(a.actor.kind, a.actor.energy) }

// ---- breath and focus (a law per creature, kept per state) ---------------------------------
// Two short pools in real seconds, beside tiredness (`energy`, the needs): breath (`stamina`) for
// running and every bodily move, and `focus` for hurling fire and closing wounds by hand. Each
// comes back by itself `delay_ms` after its last use at `regen_per_s`. The engine caps breath by
// tiredness: full from `rested_at` energy, `spent_share` of `max` at none, and refills it at
// `exhausted_regen` of the rate below `exhausted_below`. A run takes `run_per_s` and stops when
// breath runs out (it starts again at `resume`); a held guard takes `guard_per_s` and drops; each
// point spent costs `tires_per_point` energy. Elders get their breath back slower; deer have more.
fn pools(a) {
    let regen = law("stamina_regen");
    if a.actor.stage == "elder" { regen *= 0.7; }
    let most = law("stamina_max");
    if a.actor.kind == "deer" { most *= 1.2; }
    #{
        stamina: #{ max: most, regen_per_s: regen, delay_ms: law("stamina_delay_s") * 1000.0, run_per_s: law("stamina_run"), guard_per_s: law("stamina_guard"),
                    resume: law("stamina_resume"), tires_per_point: law("stamina_tires"), rested_at: 35.0, spent_share: 0.5, exhausted_below: 10.0, exhausted_regen: 0.5 },
        focus: #{ max: law("focus_max"), regen_per_s: law("focus_regen"), delay_ms: law("focus_delay_s") * 1000.0 },
    }
}
// What a pool is called where people read it (a player's bar, the minds' words): a world's word.
fn pool_word(pool) { switch pool { "focus" => "mana", _ => pool } }
fn pools_law() {
    let p = pools(#{ actor: #{ kind: "person", stage: "adult" } });
    let b = p.stamina;
    #{ cadence: "hot", topic: "moving",
       about: `Stamina (breath) is short: running takes ${short(b.run_per_s)} a second and every fighting move some. It comes back by itself ${short(b.delay_ms / 1000.0)} s after your last effort, ${short(b.regen_per_s)} a second (empty to full in ${short(b.max / b.regen_per_s)} s), slower when you are old or exhausted, and being tired leaves you less of it (exhausted, only short bursts). Out of breath, a run slows to a walk (it starts again once you have ${short(b.resume)}) and you cannot strike, dodge, jump, shoot or guard until it comes back. Every bit spent tires you a little. ${pool_word("focus")} pays for hurling fire and closing wounds by hand, and comes back slowly, ${short(p.focus.regen_per_s)} a second.` }
}

// ---- gathering and food ------------------------------------------------

fn gather_check(a) {
    if a.target.class != "resource" { return "that is not something to gather"; }
    if a.target.amount < 1.0 { return `the ${a.target.kind} is depleted`; }
    if a.actor.kind != "person" { return "only people gather"; }
    if a.actor.stage == "infant" { return "too small to gather"; }
    if pack_full(a) { return "your pack is full (eat, store, give or drop some first)"; }
    ""
}
fn gather_duration(a) {
    switch a.target.kind {
        "berry_bush" => 2000,
        "reeds" => 2500,
        "tree" => if inv(a, "axe") > 0 { 2000 } else { 4000 },
        "boulder" => if inv(a, "pick") > 0 { 2500 } else { 5000 },
        "clay_bank" => 3000,
        "fishing_spot" => if inv(a, "spear") > 0 { 3000 } else { 6500 },
        _ => { let r = entry_of("resources", a.target.kind); if r == () || r.gather_ms == () { 3000 } else { r.gather_ms } },
    }
}
// Every kind of resource, in order (read once when the script compiles):
//   yields      what one gathering gives
//   regrow_per_h  units it regrows a game hour of growing time, up to its max
//   regrow_by_season  the share of that rate in each season, #{ spring, summer, autumn,
//               winter } (a season left out, or no trait: full, and none in winter)
//   max         units a node of it holds when full
//   ground      the ground a settlement's promised nodes of it are placed on (`resources` in a
//               town of the seed), and by_water: only beside water
//   gather_ms   how long one gathering takes without a tool (`gather_duration`)
fn resources() {
    [
        #{ name: "berry_bush", yields: "berries", regrow_per_h: 0.6, max: 5.0, ground: ["grass"], gather_ms: 2000 },
        #{ name: "tree", yields: "wood", regrow_per_h: 0.25, max: 8.0, ground: ["forest", "grass"], gather_ms: 4000 },
        #{ name: "boulder", yields: "stone", regrow_per_h: 0.1, max: 6.0, ground: ["grass", "dirt"], gather_ms: 5000 },
        #{ name: "reeds", yields: "fiber", regrow_per_h: 0.5, max: 4.0, ground: ["sand", "grass"], by_water: true, gather_ms: 2500 },
        #{ name: "fishing_spot", yields: "fish", regrow_per_h: 0.7, max: 5.0, ground: ["sand", "grass"], by_water: true, gather_ms: 6500 },
        #{ name: "clay_bank", yields: "clay", regrow_per_h: 0.3, max: 6.0, ground: ["grass"], by_water: true, gather_ms: 3000 },
    ]
}
// What one gathering at each resource yields.
fn yield_of(kind) { let r = entry_of("resources", kind); if r == () || r.yields == () { "" } else { r.yields } }
fn gather_done(a) {
    // A net brings in two fish at a time.
    let n = if a.target.kind == "fishing_spot" && inv(a, "net") > 0 { 2 } else { 1 };
    [#{ op: "harvest", qty: n }, #{ op: "add", item: yield_of(a.target.kind), qty: n }, #{ op: "vitals", energy: -1.0 }]
}

fn eat_check(a) {
    if nutrition(a.item) <= 0.0 { return `${a.item} is not food`; }
    if inv(a, a.item) < 1 { return `no ${a.item} in your pack (${a.item}: ${source_of(a.item)})`; }
    ""
}
// A meal: up to `qty` (default 1) of the item, as many as bring hunger down to about 5.
fn meal(a) {
    let n = amount(a);
    let have = inv(a, a.item);
    if n > have { n = have; }
    let want = ((a.actor.hunger - 5.0) / nutrition(a.item)).ceiling().to_int();
    if want < 1 { want = 1; }
    if n > want { n = want; }
    n
}
fn eat_duration(a) { 1500 * meal(a) }
fn eat_done(a) {
    let n = meal(a);
    [#{ op: "remove", item: a.item, qty: n }, #{ op: "vitals", hunger: -nutrition(a.item) * n, hp: 1.0 * n }]
}

// Cooking and smoking are recipes (`recipes()`: `cook` and `smoke`, by trait), made by the
// one making mechanism below (`making_check`); the item named is the raw food.
fn cook_check(a) { making_check(a, "cook", cook_making()) }
fn cook_duration(a) { making_duration(a, "cook", cook_making()) }
fn cook_done(a) { making_done(a, "cook", cook_making()) }

fn smoke_check(a) { making_check(a, "smoke", smoke_making()) }
fn smoke_duration(a) { making_duration(a, "smoke", smoke_making()) }
fn smoke_done(a) { making_done(a, "smoke", smoke_making()) }

// Clearing forest: the tile becomes open ground, and yields wood.
fn clear_check(a) {
    if a.actor.kind != "person" || young(a) { return "you cannot clear land"; }
    if a.actor.terrain != "forest" { return "there is no forest to clear where you stand"; }
    if pack_full(a) { return "your pack is full (eat, store, give or drop some first)"; }
    ""
}
fn clear_duration(a) { if inv(a, "axe") > 0 { 6000 } else { 12000 } }
fn clear_done(a) { [#{ op: "build", kind: "clearing" }, #{ op: "add", item: "wood", qty: 2 }, #{ op: "vitals", energy: -3.0 }] }

fn graze_check(a) {
    if kind_of(a.actor.kind).grazes != true { return "only grazing animals graze"; }
    if a.actor.terrain != "grass" && a.actor.terrain != "forest" { return "no grass here"; }
    if a.actor.pasture < 1.0 { return "the grass here is grazed bare"; }
    ""
}
fn graze_duration(a) { 4000 }
// Each grazing eats a share of the chunk's grass (see pasture); bare ground feeds nothing.
fn graze_done(a) { [#{ op: "vitals", hunger: -14.0 }, #{ op: "graze" }] }

// ---- rest ---------------------------------------------------------------

// How long one sleep lasts: until rested at a sleeper's unpaced rate a game hour (13 beside a
// shelter, 8 without), at least 5 s and at most 150 s of real time; a sleeper not yet rested
// sleeps again.
fn sleep_duration(a) {
    let rate = if a.actor.near_shelter { 13.0 } else { 8.0 };
    let need = 100.0 - a.actor.energy;
    let ms = need / rate * hour_ms();
    if ms < 5000.0 { 5000 } else if ms > 150000.0 { 150000 } else { ms.to_int() }
}
fn rest_duration(a) { 8000 }
fn wait_duration(a) { if a.qty > 0 { if a.qty > 120 { 120000 } else { a.qty * 1000 } } else { 3000 } }

// ---- building and crafting --------------------------------------------

// A recipe that builds (`build`) or paves (`pave`).
fn builds(r) { r.by == "build" || r.by == "pave" }
// What is built: its recipe (`recipes()`, by "build"), or `()`.
fn build_recipe(kind) { let r = entry_of("recipes", kind); if r == () || r.by != "build" { () } else { r } }
// What is built, in the table's order.
fn built() { entries_where("recipes", "by", "build", "") }
// What a structure (or a road) takes to build: its recipe's `takes` (by "build" or "pave").
fn cost(kind) {
    let r = entry_of("recipes", kind);
    if r == () || (r.by != "build" && r.by != "pave") { () } else { r.takes }
}
fn afford(a, kind) {
    let c = cost(kind);
    if c == () { return `cannot make ${kind}`; }
    for k in c.keys() {
        if inv(a, k) < c[k] { return `need ${c[k]} ${k} for a ${kind} (${k}: ${source_of(k)})`; }
    }
    ""
}
fn pay(kind) {
    let c = cost(kind);
    let out = [];
    for k in c.keys() { out.push(#{ op: "remove", item: k, qty: c[k] }); }
    out
}

fn build_check(a) {
    if a.actor.kind == "person" && young(a) { return "too young to build"; }
    let r = build_recipe(a.item);
    if r == () { return `cannot build ${a.item}`; }
    if r.knows != () && !knows(a, r.knows) { return `you don't know how to build a ${a.item}` + learn_how(r.knows); }
    if r.beside == true {
        if a.target.class != "place" { return `point at the tile beside you where the ${a.item} goes`; }
    } else if a.actor.terrain == "water" || a.actor.terrain == "rock" || a.actor.terrain == "wall" { return "cannot build here"; }
    if r.apart == "fire" && a.actor.near_fire { return `a ${a.item} already burns right here`; }
    if r.apart == "shelter" && a.actor.near_shelter { return `there is already a ${a.item} right here`; }
    afford(a, a.item)
}
fn build_duration(a) { let r = build_recipe(a.item); if r == () || r.ms == () { 10000 } else { r.ms } }

// A trap catches small game over time: one meat about every 8 game hours (4 real minutes on the
// 12-minute day), holding at most 3.
fn trap_every_h(x) { 8.0 }
fn trap_holds(x) { 3.0 }
fn build_done(a) {
    // Place first: if the spot turns out unusable, nothing is spent.
    let fx = [#{ op: "build", kind: a.item }];
    fx += pay(a.item);
    fx.push(#{ op: "vitals", energy: -4.0 });
    fx
}

// Tools, weapons and garments are recipes (`recipes()`, by "craft"), made by the one making
// mechanism below; the item named is what is made.
fn craft_check(a) { making_check(a, "craft", craft_making()) }
fn craft_duration(a) { making_duration(a, "craft", craft_making()) }
fn craft_done(a) { making_done(a, "craft", craft_making()) }

// ---- fires and recipes (docs/WORLD_RULES.md, "Goods, recipes and fuel") -----------------
// A fire that burns fuel (a structure whose kind `burns`) is fed from the pack: each item worth
// its fuel trait in units. It burns them at its rate while lit and goes out when they are
// spent; feeding an out fire lights it again, which takes knowing fire. What a fire burns is
// whatever has its fuel trait, not a list.

fn burns_of(kind) { structure_trait(kind, "burns") }
// The item fed: the one named, or for "fuel" the first in the pack that burns here.
fn fuel_item(a, b) {
    if a.item != "fuel" { return a.item; }
    for k in having("items", b.fuel) { if inv(a, k) > 0 { return k; } }
    ""
}
fn feed_check(a) {
    if a.target.class != "structure" { return "feed a fire beside you that burns fuel"; }
    let b = burns_of(a.target.kind);
    if b == () { return `the ${a.target.kind} burns no fuel`; }
    let item = fuel_item(a, b);
    if item == "" { return `no fuel for the ${a.target.kind} in your pack (it burns ${or_list(having("items", b.fuel))})`; }
    let worth = item_trait(item, b.fuel);
    if worth == () { return `${item} is not fuel for the ${a.target.kind} (it burns ${or_list(having("items", b.fuel))})`; }
    if inv(a, item) < amount(a) { return `not enough ${item} (${item}: ${source_of(item)})`; }
    if b.holds != () && a.target.fuel + worth * amount(a) > b.holds + 0.001 { return `the ${a.target.kind} holds at most ${short(b.holds)} units of fuel; it has ${short(a.target.fuel)}`; }
    if !a.target.lit && !knows(a, "fire") { return `the ${a.target.kind} is out, and you don't know how to light a fire` + learn_how("fire"); }
    ""
}
fn feed_duration(a) { 1500 }
fn feed_done(a) { [#{ op: "fuel", item: fuel_item(a, burns_of(a.target.kind)), qty: amount(a) }] }

// Everything a character makes, in every world, is a recipe here (read once when the script
// compiles), and one mechanism makes them all (`making_check`, `making_duration`,
// `making_done`). Each recipe:
//   by             the skill that makes it: "make" (none: make), "craft", "cook", "smoke", or a
//                  world's own way (a skill with a `<skill>_making()` below)
//   gives, makes   the item made (the recipe's name by default) and how many (1)
//   takes          what it uses from the pack: #{ name or trait: qty }; a name is that item,
//                  a trait is anything carrying it (`alkali: 1` takes ash, or any other alkali)
//   turns          instead of gives and takes: an item trait naming what an item becomes
//                  (`smokes_to`): the item made is that trait's value, and one of the item is used
//   at             the structure kind it is made at, or "fire" for any fire (none: anywhere)
//   lit            the fire must be burning
//   fuel           units of fuel the heat takes from the fire it is made at (a fire that needs no
//                  feeding gives its heat for nothing)
//   tools          what it needs held in the pack and does not use up: #{ name or trait: qty }
//                  (a blowpipe; `vessel: 1` is any item with the trait `vessel`)
//   knows          the technique it needs;  ms  how long it takes (8000)
//   icon, label    how it looks in a client, over its product item's (`recipe_look`; data only)
// A world adds its own after these (`base_recipes() + [...]`): a world's recipes() that leaves
// them out leaves its people nothing to craft, cook or smoke.
fn recipes() {
    [
        // At any fire burning beside you, raw food becomes what its `cooks_to` or `smokes_to`
        // names.
        #{ name: "cook", by: "cook", turns: "cooks_to", at: "fire", lit: true, knows: "cooking", ms: 4000 },
        #{ name: "smoke", by: "smoke", turns: "smokes_to", at: "fire", lit: true, knows: "smoking", ms: 10000 },
        // Tools, weapons and garments, crafted anywhere from the pack.
        #{ name: "spear", by: "craft", takes: #{ wood: 2, stone: 1 }, knows: "spear" },
        #{ name: "cloak", by: "craft", takes: #{ hide: 2, fiber: 1 }, knows: "cloak" },
        #{ name: "torch", by: "craft", takes: #{ wood: 1, fiber: 1 }, knows: "torch" },
        #{ name: "axe", by: "craft", takes: #{ wood: 2, stone: 1 }, knows: "toolmaking" },
        #{ name: "pick", by: "craft", takes: #{ wood: 2, stone: 2 }, knows: "toolmaking" },
        #{ name: "net", by: "craft", takes: #{ fiber: 3 }, knows: "fishing" },
        #{ name: "basket", by: "craft", takes: #{ fiber: 2, wood: 1 }, knows: "basketry" },
        #{ name: "bow", by: "craft", takes: #{ wood: 2, fiber: 1 }, knows: "archery" },
        // Arrows come three at a time.
        #{ name: "arrow", by: "craft", takes: #{ wood: 1, stone: 1 }, makes: 3, knows: "archery" },
        #{ name: "salve", by: "craft", takes: #{ berries: 2, fiber: 1 }, knows: "medicine" },
        #{ name: "leather", by: "craft", takes: #{ hide: 1 }, knows: "tanning" },
        #{ name: "armor", by: "craft", takes: #{ leather: 3, fiber: 1 }, knows: "tanning" },
        // Structures, built where one stands (or, `beside`, on the tile beside one that one
        // points at), and the road paved underfoot (`build`, `pave`; not a way of making: the
        // product is a structure, a wall or road, not an item). `apart`: not where one already
        // is near a fire (a campfire) or a shelter.
        #{ name: "campfire", by: "build", takes: #{ wood: 3 }, knows: "fire", ms: 6000, apart: "fire" },
        #{ name: "shelter", by: "build", takes: #{ wood: 6, fiber: 3 }, knows: "shelter", ms: 20000, apart: "shelter" },
        #{ name: "storage", by: "build", takes: #{ wood: 4 }, knows: "storage", ms: 10000 },
        #{ name: "house", by: "build", takes: #{ wood: 6, clay: 4, stone: 2 }, knows: "carpentry", ms: 40000 },
        #{ name: "wall", by: "build", takes: #{ stone: 2 }, knows: "masonry", ms: 6000, beside: true },
        #{ name: "gate", by: "build", takes: #{ wood: 4 }, knows: "carpentry", ms: 15000, beside: true },
        #{ name: "trap", by: "build", takes: #{ wood: 2, fiber: 2 }, knows: "trapping", ms: 8000 },
        #{ name: "bridge", by: "build", takes: #{ wood: 4, stone: 2 }, knows: "bridging", ms: 20000, beside: true },
        #{ name: "road", by: "pave", takes: #{ stone: 1 }, ms: 4000 },
    ]
}

// The ways into making: a skill that makes recipes declares `<skill>_making()`, and its
// `_check`, `_duration` and `_done` are the mechanism's. A way says:
//   item    what the act's item names: "product" (what is made) or "input" (the item a recipe
//           that `turns` uses: `cook fish`)
//   who     who may: "person" (grown people), "grown" (anyone not young); none: anyone
//   tires   the energy it costs (none: nothing)
//   words   its own words: who, nothing (it makes nothing here), none (not one of its
//           recipes), knows, at, at_fire, takes, tools (a tool it keeps is missing: `{a}` is
//           "a blowpipe"), and source (how something it makes is come by,
//           for `source_of`; none: the recipe's words). `{item}`, `{n}`, `{k}` and the others
//           are filled in (`fill`).
// A way whose item is the input and which has one recipe asks that recipe's knowing and place
// before the item: you are told you do not know how to cook before what cannot be cooked.
fn make_making() {
    #{ item: "product", who: "person", tires: 1.0,
       words: #{ who: "you cannot make things", nothing: "nothing is made here", none: "no one makes {item} at a workplace{how}",
                 knows: "you don't know how to make {item}", at: "{item} is made at a {at}", at_fire: "{item} is made at a fire",
                 takes: "{item} takes {n} {k} ({k}: {source})", tools: "{item} is made with {a} in your pack, not used up ({k}: {source})" } }
}
fn craft_making() {
    #{ item: "product", who: "grown",
       words: #{ who: "too young to craft", none: "cannot craft {item}", knows: "you don't know how to make a {item}",
                 at: "{item} is made at a {at}", at_fire: "{item} is made at a fire",
                 takes: "need {n} {k} for a {item} ({k}: {source})", tools: "need {a} in your pack to make a {item}, not used up ({k}: {source})", source: "craft it ({takes})" } }
}
fn cook_making() {
    #{ item: "input",
       words: #{ none: "only raw {inputs} can be cooked", knows: "you don't know how to cook", at: "cooking needs a campfire",
                 takes: "no {k} in your pack ({k}: {source})", source: "cook {input} at a campfire" } }
}
fn smoke_making() {
    #{ item: "input",
       words: #{ none: "only raw {inputs} can be smoked", knows: "you don't know how to smoke food", at: "smoking needs a campfire",
                 takes: "no {k} in your pack ({k}: {source})", source: "smoke {input} at a campfire (knowing smoking), or trade for it" } }
}
// A way's declaration, by its skill's name (`()`: no such way).
fn making_of(skill) { if skill == "" { return (); } try { return call(Fn(`${skill}_making`)); } catch { } () }

// Words with their `{name}` parts filled in from `v`.
fn fill(t, v) {
    let s = t;
    for k in v.keys() { s.replace(`{${k}}`, `${v[k]}`); }
    s
}
// The first item whose trait `t` names `product` (`turned_into("cooks_to", "cooked_fish")`:
// fish), or `()`.
fn turned_into(t, product) {
    if product == "" { return (); }
    let from = entries_where("items", t, product, "");
    if from.len() == 0 { () } else { from[0].name }
}
fn by_of(r) { if r.by == () { "make" } else { r.by } }
fn gives_of(r) { if r.gives == () { r.name } else { r.gives } }
// A way's recipes, in the table's order.
fn way_recipes(skill) { entries_where("recipes", "by", skill, "make") }
// What a way makes: each recipe's product, or each product of a recipe that turns items.
fn products_of(skill) {
    let out = [];
    for r in way_recipes(skill) {
        if r.turns == () { out.push(if r.gives == () { r.name } else { r.gives }); } else { for i in having("items", r.turns) { out.push(item_trait(i, r.turns)); } }
    }
    out
}
// What a way's recipes that turn items take: the items with their traits.
fn inputs_of(skill) {
    let out = [];
    for r in way_recipes(skill) { if r.turns != () { for i in having("items", r.turns) { if !out.contains(i) { out.push(i); } } } }
    out
}
// What an act of a way names to make a product: the product, or the item it is made from.
fn making_item(skill, w, product) {
    if w.item != "input" { return product; }
    for r in way_recipes(skill) { if r.turns != () { let i = turned_into(r.turns, product); if i != () { return i; } } }
    ""
}
// What a recipe grid shows of a product as data (`Scripts::recipe_parts`): what the act names,
// what is used up (`takes`) and held but not used up (`tools`, `#{ name or trait: qty }`),
// where, whether the fire must burn, the fuel it draws, the technique, how long, how many.
fn recipe_parts(skill, w, product) {
    let item = making_item(skill, w, product);
    let m = making_for(skill, w, item);
    if m == () { return (); }
    let r = m.r;
    #{ item: item, takes: takes_of(m), tools: tools_of(r),
       at: if r.at == () { "" } else { r.at }, lit: r.lit == true || r.fuel != (), fuel: if r.fuel == () { 0.0 } else { r.fuel },
       knows: if r.knows == () { "" } else { r.knows }, ms: if r.ms == () { 8000 } else { r.ms }, makes: if r.makes == () { 1 } else { r.makes } }
}
// The recipe of a way for an act's item: #{ r, input, product } (input: the item it turns).
fn making_for(skill, w, item) {
    if item == () { return (); }
    if w.item != "input" {
        // The way's recipe named for the product, else one that `gives` it, else one that turns
        // an item into it.
        let r = entry_of("recipes", item);
        if r != () && r.turns == () && by_of(r) == skill && gives_of(r) == item { return #{ r: r, input: (), product: item }; }
        for r in entries_where("recipes", "gives", item, "\n") { if r.turns == () && by_of(r) == skill { return #{ r: r, input: (), product: item }; } }
        for n in having("recipes", "turns") {
            let r = entry_of("recipes", n);
            if by_of(r) != skill { continue; }
            let i = turned_into(r.turns, item);
            if i != () { return #{ r: r, input: i, product: item }; }
        }
        return ();
    }
    for r in way_recipes(skill) {
        if r.turns != () {
            let p = item_trait(item, r.turns);
            if p != () { return #{ r: r, input: item, product: p }; }
        }
    }
    ()
}
// The recipe a way is, when its item is the input and it has only one.
fn making_only(skill, w) {
    if w.item != "input" { return (); }
    let all = way_recipes(skill);
    if all.len() == 1 { all[0] } else { () }
}
// A way makes nothing in this world: it has no recipe, or each turns items no item becomes.
fn makes_nothing(skill) {
    for r in way_recipes(skill) { if r.turns == () || having("items", r.turns).len() > 0 { return false; } }
    true
}
fn making_none(skill, w, item) {
    let say = w.words;
    if say.nothing != () && makes_nothing(skill) { return fill(say.nothing, #{ item: item }); }
    let v = #{ item: item };
    if say.none.contains("{products}") { v.products = or_list(products_of(skill)); }
    if say.none.contains("{inputs}") { v.inputs = or_list(inputs_of(skill)); }
    // How an item that is not made here is come by (nothing for what is no item: "food").
    if say.none.contains("{how}") { v.how = if entry_of("items", item) == () { "" } else { ` (${item}: ${source_of(item)})` }; }
    fill(say.none, v)
}
// The recipe that makes an item, by any way, and the item it turns (for a recipe that `turns`):
// the recipe named for it, else the first that `gives` it, else the first that turns an item
// into it. What is built (a structure, a wall, a road) is no item: building's own rule reads it.
fn recipe_for(product) {
    let r = entry_of("recipes", product);
    if r != () && r.turns == () && gives_of(r) == product && !builds(r) { return #{ r: r, input: () }; }
    for r in entries_where("recipes", "gives", product, "\n") { if r.turns == () && !builds(r) { return #{ r: r, input: () }; } }
    for n in having("recipes", "turns") {
        let r = entry_of("recipes", n);
        let i = turned_into(r.turns, product);
        if i != () { return #{ r: r, input: i }; }
    }
    ()
}
// How an item looks in a client: its `icon`, `label` and `group` (an item without them: its name
// as the icon and, with spaces, as the label; no group).
fn item_look(item) {
    let i = entry_of("items", item);
    if i == () { i = #{}; }
    let label = item;
    label.replace("_", " ");
    #{ icon: if i.icon == () { item } else { i.icon }, label: if i.label == () { label } else { i.label }, group: if i.group == () { "" } else { i.group } }
}
// How what a recipe makes looks in a recipe grid: its product item's look, with the recipe's own
// `icon` and `label` over it where the recipe sets them (data only; making does not read them).
fn recipe_look(product) {
    let look = item_look(product);
    let m = recipe_for(product);
    if m != () {
        if m.r.icon != () { look.icon = m.r.icon; }
        if m.r.label != () { look.label = m.r.label; }
    }
    look
}
// What the pack holds of a recipe's input: the item of that name, or everything with that trait.
fn holding(a, k) {
    if entry_of("items", k) != () { return inv(a, k); }
    let n = 0;
    for i in having("items", k) { n += inv(a, i); }
    n
}
fn takes_of(m) { let t = m.r.takes; if m.input != () { t = #{}; t[m.input] = 1; } else if t == () { t = #{}; } t }

// The one making mechanism: a way's check, duration and effects.
fn making_check(a, skill, w) {
    let say = w.words;
    if w.who == "person" && (a.actor.kind != "person" || young(a)) { return say.who; }
    if w.who == "grown" && young(a) { return say.who; }
    let m = making_for(skill, w, a.item);
    let r = if m != () { m.r } else { making_only(skill, w) };
    if r == () { return making_none(skill, w, a.item); }
    if r.knows != () && !knows(a, r.knows) { return fill(say.knows, #{ item: a.item }) + learn_how(r.knows); }
    if r.at != () {
        let here = a.target.class == "structure" && (a.target.kind == r.at || (r.at == "fire" && fire_kind(a.target.kind)));
        if !here { return fill(if r.at == "fire" && say.at_fire != () { say.at_fire } else { say.at }, #{ item: a.item, at: r.at }); }
        if (r.lit == true || r.fuel != ()) && !burning(a) { return `the ${a.target.kind} is out: feed it first`; }
        if r.fuel != () && burns_of(a.target.kind) != () && a.target.fuel + 0.001 < r.fuel { return `the ${a.target.kind} has too little fuel left for it (it takes ${short(r.fuel)}, it has ${short(a.target.fuel)}): feed it first`; }
    }
    if m == () { return making_none(skill, w, a.item); }
    let t = takes_of(m);
    for k in t.keys() {
        if holding(a, k) < t[k] { return fill(say.takes, #{ item: a.item, n: t[k], k: k, source: source_of(k) }); }
    }
    // What it is made with and keeps: a tool held in the pack, by name or by trait.
    let held = tools_of(m.r);
    for k in held.keys() {
        if holding(a, k) < held[k] {
            let words = if say.tools == () { "{item} is made with {a} in your pack, not used up ({k}: {source})" } else { say.tools };
            return fill(words, #{ item: a.item, n: held[k], k: k, a: a_or_n(held[k], k), source: source_of(k) });
        }
    }
    ""
}
// A recipe's tools (`#{}` when it has none).
fn tools_of(r) { if r.tools == () { #{} } else { r.tools } }
// "a blowpipe", "2 moulds".
fn a_or_n(n, k) { if n == 1 { `a ${k}` } else { `${n} ${k}` } }
fn making_duration(a, skill, w) {
    let m = making_for(skill, w, a.item);
    let r = if m != () { m.r } else { making_only(skill, w) };
    if r == () || r.ms == () { 8000 } else { r.ms }
}
fn making_done(a, skill, w) {
    let m = making_for(skill, w, a.item);
    let fx = [];
    let t = takes_of(m);
    for k in t.keys() {
        let left = t[k];
        if entry_of("items", k) != () { fx.push(#{ op: "remove", item: k, qty: left }); continue; }
        for i in having("items", k) {
            if left <= 0 { break; }
            let n = inv(a, i);
            if n > left { n = left; }
            if n > 0 { fx.push(#{ op: "remove", item: i, qty: n }); left -= n; }
        }
    }
    if m.r.fuel != () && a.target.class == "structure" && burns_of(a.target.kind) != () { fx.push(#{ op: "burn", units: m.r.fuel }); }
    fx.push(#{ op: "add", item: m.product, qty: if m.r.makes == () { 1 } else { m.r.makes } });
    if w.tires != () { fx.push(#{ op: "vitals", energy: -w.tires }); }
    fx
}

// Making at a workplace (goods-1): the world's own recipes, by "make".
fn make_check(a) { making_check(a, "make", make_making()) }
fn make_duration(a) { making_duration(a, "make", make_making()) }
fn make_done(a) { making_done(a, "make", make_making()) }

// ---- exchange -----------------------------------------------------------

fn amount(a) { if a.qty < 1 { 1 } else { a.qty } }

fn drop_check(a) {
    if inv(a, a.item) < 1 { return `you carry no ${a.item}`; }
    ""
}
fn drop_duration(a) { 500 }
fn drop_done(a) {
    let n = amount(a);
    let have = inv(a, a.item);
    if n > have { n = have; }
    [#{ op: "remove", item: a.item, qty: n }]
}

fn give_check(a) {
    if a.target.class != "creature" || !a.target.alive { return "no one to give to"; }
    if a.target.id == a.actor.id { return "cannot give to yourself"; }
    if inv(a, a.item) < amount(a) { return `not enough ${a.item} (${a.item}: ${source_of(a.item)})`; }
    // What someone is given has to fit in their pack; a baby can hold only a few things.
    let held = load(a.target.inv);
    let room = if a.target.stage == "infant" { 4.0 } else { pack_limit(a.target.kind, a.target.inv) };
    if held + amount(a) * carry_of(a.item) > room + 0.0001 { return if a.target.stage == "infant" { `a baby can hold only ${room} things; give food a little at a time` } else { "their pack is full" }; }
    ""
}
fn give_duration(a) { 1000 }
fn give_done(a) { [#{ op: "give", item: a.item, qty: amount(a) }] }

// A store holds what its kind `holds` in all (a storage 120 things); a full one takes no more.
// () for a kind that is no store.
fn holds_of(kind) { structure_trait(kind, "holds") }
fn store_check(a) {
    let room = holds_of(a.target.kind);
    if room == () { return "can only store in a storage"; }
    let held = 0;
    for k in a.target.inv.keys() { held += a.target.inv[k]; }
    if held + amount(a) > room { return `the storage is full (it holds ${held} of ${room} things)`; }
    if inv(a, a.item) < amount(a) { return `not enough ${a.item} (${a.item}: ${source_of(a.item)})`; }
    ""
}
fn store_duration(a) { 1000 }
fn store_done(a) { [#{ op: "store", item: a.item, qty: amount(a) }] }

fn take_check(a) {
    if holds_of(a.target.kind) == () && a.target.kind != "remains" && a.target.kind != "trap" { return "nothing to take from"; }
    let have = a.target.inv[a.item];
    if have == () || have < 1 { return `no ${a.item} there`; }
    if pack_full(a) { return "your pack is full (eat, store, give or drop some first)"; }
    ""
}
fn take_duration(a) { 1000 }
fn take_done(a) {
    let have = a.target.inv[a.item];
    let n = amount(a);
    if n > have { n = have; }
    [#{ op: "take", item: a.item, qty: n }]
}

// ---- conflict -----------------------------------------------------------
// A blow, missile or effect does its damage; when health reaches 0 the creature dies. There
// is no way to hold a blow back: to frighten someone without harming them, threaten.
// Threatening does no harm; yielding stops resisting.

// How long a yield holds: the one who yielded does not strike back (ms). Striking them
// meanwhile is not prevented, but whoever does is seen striking someone who gave in.
fn yield_ms(kind) { 20000.0 }

fn within(ago, ms) { ago != () && ago < ms }
fn yielding(a) { within(a.actor.yielded_ago, yield_ms(a.actor.kind)) }
fn sensed(a, kind) { let n = a.actor.sensed[kind]; if n == () { 0 } else { n } }
// How the actor refers to its target.
fn who(a) { if a.target.kind == a.actor.kind || a.target.name == "" { a.target.name } else { "the " + a.target.kind } }

// Predators and people. A predator fears people: it attacks a person only when desperate
// (starving with no prey in sight or smell), when the person is easy prey (a child, badly
// hurt, asleep away from a fire, or alone at night away from a fire), or to fight back.
fn prey_of(kind) { switch kind { "wolf" => ["deer"], _ => [] } }
fn desperate_hunger(kind) { 85.0 }
// A person below this share of full health is easy prey.
fn easy_hurt(kind) { 0.35 }
// A predator fights back against whoever hurt it this recently (ms).
fn fight_back_ms(kind) { 10000.0 }
fn dares(a) {
    if a.actor.kind == "person" || a.target.kind != "person" { return ""; }
    // A hostile pack (the seed's `bold` animals) has lost its fear of people.
    if a.actor.bold { return ""; }
    if a.actor.hurt_by == a.target.id && within(a.actor.hurt_ago, fight_back_ms(a.actor.kind)) { return ""; }
    let prey = 0;
    for k in prey_of(a.actor.kind) { prey += sensed(a, k); }
    if a.actor.hunger >= desperate_hunger(a.actor.kind) && prey == 0 { return ""; }
    let t = a.target;
    if t.stage == "infant" || t.stage == "child" { return ""; }
    if t.max_hp > 0.0 && t.hp < easy_hurt(a.actor.kind) * t.max_hp { return ""; }
    if !t.near_fire && (t.activity == "sleep" || (a.night && t.company == 0)) { return ""; }
    "you do not dare: people are dangerous"
}

fn attack_check(a) {
    if a.actor.kind == "person" && young(a) { return "too young to fight"; }
    if a.target.class != "creature" || !a.target.alive { return "nothing to attack"; }
    if a.target.id == a.actor.id { return "cannot attack yourself"; }
    if yielding(a) { return "you have yielded: you do not strike back while it holds"; }
    let wary = dares(a);
    if wary != "" { return wary; }
    winded(a)
}
// The windup: time the target has to see it coming and react.
fn attack_duration(a) { switch a.actor.kind { "wolf" => 550, _ => if inv(a, "spear") > 0 { 750 } else { 650 } } }
// How far a blow still carries at the end of its windup, beyond the attack's reach (tiles):
// a wolf leaps, a person steps into a thrust. Out of reach by more than this, it misses.
fn lunge(kind) { kind_of(kind).lunge }
fn attack_done(a) {
    let dmg = if a.actor.kind == "person" && inv(a, "spear") > 0 { law("dmg_spear") } else { kind_of(a.actor.kind).blow };
    // Strength and skill at fighting (knack × practice) make blows count.
    let dmg = dmg * a.actor.strength * a.actor.factor * armor(a);
    [#{ op: "damage", amount: dmg }] + spent("attack")
}
// Leather armor takes the edge off a blow.
fn armor(a) { let n = a.target.inv["armor"]; if n == () || n < 1 { 1.0 } else { 0.65 } }

// Menacing someone in reach (weapon raised, closing in): no harm done, but they see it.
fn threaten_check(a) {
    if a.actor.kind != "person" { return "only people threaten"; }
    if a.actor.stage == "infant" { return "too small to threaten anyone"; }
    // A child can frighten another child, not a grown-up.
    if a.actor.stage == "child" && a.target.stage != "child" && a.target.stage != "infant" { return "you are too small to frighten a grown-up; ask them instead (say)"; }
    if a.target.class != "creature" || !a.target.alive { return "no one to threaten"; }
    if a.target.id == a.actor.id { return "cannot threaten yourself"; }
    winded(a)
}
fn threaten_duration(a) { 2000 }
fn threaten_done(a) { spent("threaten") }

// Taking by force without killing: from someone who has yielded, or who is badly hurt.
fn seize_check(a) {
    if a.actor.kind != "person" { return "only people seize things"; }
    if young(a) { return "too young to take things by force"; }
    if a.target.class != "creature" || !a.target.alive || a.target.kind != "person" { return "no one to take from"; }
    if a.target.id == a.actor.id { return "cannot take from yourself"; }
    let beaten = a.target.max_hp > 0.0 && a.target.hp < easy_hurt(a.actor.kind) * a.target.max_hp;
    if !within(a.target.yielded_ago, yield_ms(a.target.kind)) && !beaten { return `${who(a)} has not given in: they would have to yield first (or be badly hurt)`; }
    let has = 0;
    for k in a.target.inv.keys() { if k == a.item { has = a.target.inv[k]; } }
    if has < amount(a) { return `${who(a)} does not have ${amount(a)} ${a.item}`; }
    ""
}
fn seize_duration(a) { 1500 }
fn seize_done(a) { [#{ op: "seize", item: a.item, qty: amount(a) }] }

// Giving in: guard down, hands up.
fn yield_check(a) {
    if a.actor.kind != "person" { return "only people yield"; }
    if a.actor.stage == "infant" { return "too small to yield"; }
    if a.target.class == "creature" && a.target.id == a.actor.id { return "cannot yield to yourself"; }
    if yielding(a) { return "you have already yielded"; }
    ""
}
fn yield_duration(a) { 1000 }
fn yield_done(a) { [#{ op: "yield" }] }

// What a creature's body leaves in its remains when it dies, however it died, beside what it
// carried (its kind's `carcass`), and how long the remains lie in game hours (its kind's
// `remains_h`).
fn carcass(kind) { let c = kind_of(kind).carcass; if c == () { #{} } else { c } }
fn remains_h(kind) { kind_of(kind).remains_h }

fn max_hp(kind) { kind_of(kind).max_hp }

// Regrowth a game hour of growing time for resource kinds (their `regrow_per_h`).
fn regrow_per_h(kind) { let r = entry_of("resources", kind); if r == () || r.regrow_per_h == () { 0.0 } else { r.regrow_per_h } }

// ---- life course --------------------------------------------------------

fn young(a) { a.actor.stage == "infant" || a.actor.stage == "child" }
fn grown(a) { !young(a) }

// Laws of starting a family. The shipped values ask nothing beyond adulthood, a willing
// partner and not being hungry; a world may ask more of a body (docs/TRIALS.md, "Births that
// keep a settlement's numbers"):
//   conceive_food  food the two partners carry between them, at least (0: none asked)
//   conceive_roof  whether one must stand under a roof (a shelter or a house) to start a family
//   conceive_needs_pair  whether a family is started only by a woman and a man (body-sex; off as
//                        shipped: the owner has not decided, and births trials compare across it)
fn conceive_food() { 0 }
fn conceive_roof() { false }
fn conceive_needs_pair() { false }
fn food_carried(inv) {
    let n = 0;
    for k in inv.keys() { if nutrition(k) > 0.0 { n += inv[k]; } }
    n
}
fn conceive_more() {
    let more = "";
    if conceive_roof() { more += ", under a roof"; }
    if conceive_food() > 0 { more += `, with at least ${conceive_food()} food carried between you`; }
    if conceive_needs_pair() { more += ", a woman with a man"; }
    more
}

fn conceive_check(a) {
    if a.actor.stage != "adult" { return "not of an age to start a family"; }
    if a.target.class != "creature" || a.target.kind != a.actor.kind || !a.target.alive { return "no partner"; }
    if a.target.id == a.actor.id { return "cannot do that alone"; }
    if a.target.stage != "adult" { return "they are not of an age for it"; }
    if a.actor.hunger > 60.0 { return "too hungry to think of a family"; }
    // A body whose sex the world does not hold is not refused for it (a world from before sex).
    if conceive_needs_pair() && a.actor.sex != "" && a.actor.sex == a.target.sex { return "a family is started by a woman and a man"; }
    if conceive_roof() && !a.actor.near_shelter { return "not under a roof: a family is started under a shelter or in a house"; }
    if conceive_food() > 0 {
        let food = food_carried(a.actor.inv) + food_carried(a.target.inv);
        if food < conceive_food() { return `not enough food put by for a child: the two of you carry ${food}, a family needs ${conceive_food()}`; }
    }
    ""
}
fn conceive_duration(a) { 3000 }
fn conceive_done(a) { [#{ op: "bond" }] }

// ---- signals (species vocabulary is checked by the engine) --------------

fn signal_duration(a) { 800 }
fn signal_done(a) { [#{ op: "signal" }] }

// ---- know-how -----------------------------------------------------------------

// Every technique there is, in order (read once when the script compiles): what one is told it
// is (`help`), what must be known first (`requires`), and the few words the minds' world text
// gives it (`brief`; none: its name alone, `know_how_law`). What it lets one do is the skills'.
fn know_how() {
    [
        #{ name: "fire", help: "build a campfire (3 wood)", brief: "campfire" },
        #{ name: "cooking", help: "cook raw fish or meat at a campfire", requires: ["fire"] },
        #{ name: "spear", help: "craft a spear (2 wood, 1 stone)" },
        #{ name: "shelter", help: "build a shelter (6 wood, 3 fiber)" },
        #{ name: "storage", help: "build a storage (4 wood)" },
        #{ name: "cloak", help: "craft a warm cloak (2 hide, 1 fiber) that keeps the night cold off", brief: "2 hides from hunted deer + 1 fiber; keeps you warm at night" },
        #{ name: "torch", help: "craft a torch (1 wood, 1 fiber) that lights the night", brief: "lights the night, you see farther", requires: ["fire"] },
        #{ name: "planting", help: "plant berries to grow new berry bushes", brief: "grow new berry bushes" },
        #{ name: "writing", help: "write and read tablets and signs", brief: "write and read tablets and signs" },
        #{ name: "masonry", help: "build walls (2 stone per tile)", brief: "walls" },
        #{ name: "carpentry", help: "build houses (6 wood, 4 clay, 2 stone; warm like a shelter and a fire) and gates (4 wood)", brief: "houses and gates; needs shelter", requires: ["shelter"] },
        #{ name: "fishing", help: "craft a net (3 fiber) that brings in two fish at a time" },
        #{ name: "smoking", help: "smoke raw fish or meat at a campfire so it keeps for weeks", requires: ["fire"] },
        #{ name: "basketry", help: "craft a basket (2 fiber, 1 wood) to carry 20 more" },
        #{ name: "archery", help: "craft a bow (2 wood, 1 fiber) and arrows (1 wood, 1 stone for 3) and shoot from afar" },
        #{ name: "tanning", help: "craft leather from hide, and armor (3 leather, 1 fiber) that softens blows" },
        #{ name: "medicine", help: "craft a salve (2 berries, 1 fiber); tending with a salve heals far more" },
        #{ name: "trapping", help: "build a trap (2 wood, 2 fiber) that catches small game over time" },
        #{ name: "bridging", help: "build a bridge (4 wood, 2 stone) over water beside you", requires: ["carpentry"] },
        #{ name: "fire_bolt", help: "hurl a bolt of fire (firebolt) that burns the first creature in its path" },
        #{ name: "wound_tending", help: "close wounds quickly with your hands (the heal skill), your own or an ally's, even in a fight; not mending things" },
        #{ name: "toolmaking", help: "craft an axe (2 wood, 1 stone; cuts wood twice as fast) or a pick (2 wood, 2 stone; breaks stone twice as fast)", brief: "axe, pick" },
    ]
}
fn requires(t) { let k = entry_of("know_how", t); if k == () || k.requires == () { [] } else { k.requires } }

// ---- roads and gates ------------------------------------------------------

fn pave_check(a) {
    if a.actor.kind != "person" || young(a) { return "you cannot lay road"; }
    if a.actor.terrain == "road" { return "this is already road"; }
    if a.actor.terrain == "water" || a.actor.terrain == "rock" { return "cannot lay road here"; }
    afford(a, "road")
}
fn pave_duration(a) { 4000 }
fn pave_done(a) { let fx = [#{ op: "build", kind: "road" }]; fx += pay("road"); fx }

fn open_check(a) { if a.target.kind != "gate" { return "that is not a gate"; } "" }
fn open_duration(a) { 1500 }
fn open_done(a) { [#{ op: "gate", open: 1.0 }] }
fn close_check(a) { if a.target.kind != "gate" { return "that is not a gate"; } "" }
fn close_duration(a) { 1500 }
fn close_done(a) { [#{ op: "gate", open: 0.0 }] }

// Every technique there is: the world's know-how table (its own entries included, such as a
// seed's glassmaking), not only what experimenting with a material can reveal (`discoveries`):
// fire_bolt and wound_tending are learned only from someone or from writing.
fn techniques() { names_of("know_how") }
// The technique a crafted thing needs (`()`: it is not crafted).
fn made_by(item) { let m = making_for("craft", craft_making(), item); if m == () { () } else { m.r.knows } }
fn teach_check(a) {
    let all = techniques();
    if !all.contains(a.item) {
        let by = made_by(a.item);
        if by != () { return `${a.item} is a thing, not a technique: it is made with ${by}`; }
        let names = "";
        for t in all { names += if names == "" { t } else { `, ${t}` }; }
        return `there is no technique called ${a.item} (the techniques are: ${names})`;
    }
    if !knows(a, a.item) { return `you don't know ${a.item} yourself`; }
    if a.target.class != "creature" || a.target.kind != "person" || !a.target.alive { return "no one to teach"; }
    if a.target.knows.contains(a.item) { return `they already know ${a.item}`; }
    for r in requires(a.item) { if !a.target.knows.contains(r) { return `they must first learn ${r}`; } }
    ""
}
fn teach_duration(a) { 15000 }
fn teach_done(a) { [#{ op: "teach", technique: a.item }] }

// How a technique one lacks can be learned, for failure feedback: from someone who knows
// it, from writing, or (when a material can reveal it) by experimenting with that material.
fn learn_how(t) {
    let from = "";
    for m in ["stone", "wood", "clay", "fiber", "hide", "berries", "meat", "fish"] {
        if discoveries(m).contains(t) { from += if from == "" { m } else { ` or ${m}` }; }
    }
    let tail = if from == "" { "" } else { `, or work it out by experimenting with ${from}` };
    ` (${t}: learn it from someone who knows it or from writing${tail})`
}

// What tinkering with a material can reveal.
fn discoveries(m) {
    switch m {
        "stone" => ["spear", "fire", "masonry", "toolmaking"],
        "wood" => ["fire", "storage", "writing", "torch", "carpentry", "toolmaking", "archery", "trapping", "bridging"],
        "clay" => ["carpentry", "masonry"],
        "fiber" => ["shelter", "torch", "cloak", "fishing", "basketry"],
        "hide" => ["cloak", "tanning"],
        "berries" => ["planting", "medicine"],
        "meat" => ["cooking", "smoking"],
        "fish" => ["cooking", "smoking"],
        _ => [],
    }
}
fn experiment_check(a) {
    if a.actor.kind != "person" || young(a) { return "you cannot experiment"; }
    if inv(a, a.item) < 1 { return `no ${a.item} to experiment with`; }
    ""
}
fn experiment_duration(a) { 10000 }
fn experiment_done(a) {
    let fx = [#{ op: "remove", item: a.item, qty: 1 }];
    let open = [];
    for t in discoveries(a.item) {
        if knows(a, t) { continue; }
        let ok = true;
        for r in requires(t) { if !knows(a, r) { ok = false; } }
        if (t == "cooking" || t == "smoking") && !a.actor.near_fire { ok = false; }
        if ok { open.push(t); }
    }
    if open.len() > 0 && a.roll < 0.3 {
        let i = (a.roll / 0.3 * open.len()).to_int();
        if i >= open.len() { i = open.len() - 1; }
        fx.push(#{ op: "learn", technique: open[i] });
    }
    fx
}

fn write_check(a) {
    if !knows(a, "writing") { return "you don't know how to write" + learn_how("writing"); }
    if a.item != "tablet" && a.item != "sign" { return "you can write a tablet or a sign"; }
    if inv(a, "wood") < 1 { return `writing needs 1 wood (wood: ${source_of("wood")})`; }
    if a.text == "" { return "nothing to write"; }
    if a.topic != "" && !knows(a, a.topic) { return `you can't describe ${a.topic}: you don't know it`; }
    ""
}
fn write_duration(a) { 12000 }
fn write_done(a) { [#{ op: "remove", item: "wood", qty: 1 }, #{ op: "write" }] }

// Tending wounds: anyone can do it; it takes a while and needs the patient to hold still.
fn tend_check(a) {
    if a.target.class != "creature" || a.target.kind != "person" || !a.target.alive { return "no one to tend"; }
    if a.target.hp >= a.target.max_hp - 1.0 { return "they are not hurt"; }
    if a.target.hurt_ago < 10000 { return "they won't hold still in a fight"; }
    ""
}
fn tend_duration(a) { 6000 }
fn tend_done(a) {
    // Knowing medicine, a salve heals far more (and is used up).
    if knows(a, "medicine") && inv(a, "salve") > 0 {
        return [#{ op: "remove", item: "salve", qty: 1 }, #{ op: "heal", amount: 25.0 * a.actor.factor }, #{ op: "vitals", energy: -1.0 }];
    }
    [#{ op: "heal", amount: 10.0 * a.actor.factor }, #{ op: "vitals", energy: -1.0 }]
}

fn read_check(a) {
    if !knows(a, "writing") { return "you can't read"; }
    ""
}
fn read_duration(a) { 6000 }
fn read_done(a) { [#{ op: "read" }] }

fn plant_check(a) {
    if !knows(a, "planting") { return "you don't know how to plant" + learn_how("planting"); }
    if inv(a, "berries") < 2 { return `planting needs 2 berries (berries: ${source_of("berries")})`; }
    if a.actor.terrain != "grass" && a.actor.terrain != "dirt" { return "nothing grows here"; }
    if a.season == "winter" { return "the ground is frozen"; }
    ""
}
fn plant_duration(a) { 5000 }
fn plant_done(a) { [#{ op: "remove", item: "berries", qty: 2 }, #{ op: "plant" }] }

// ---- reworking one's ways ------------------------------------------------------
// A way (routine) is changed by sitting down to rework it, and only once it has been lived
// with: tried a few times, failed a couple of times, or kept for a while. A new way can be
// worked out at any time. The top level (what one weighs) changes more slowly still.

fn rework_check(a) {
    if a.actor.kind != "person" { return "only people rework their ways"; }
    if young(a) && a.actor.stage == "infant" { return "too small to change your ways"; }
    if a.text == "" { return "no new way in mind"; }
    let r = a.routine;
    if !r.exists { return if a.text == "retire" { `you have no way called "${a.item}"` } else { "" }; }
    if a.item == "top level" {
        if r.changed_s < 1440.0 { return `you changed how you live only ${(r.changed_s / 60.0).to_int()} minutes ago: live with it for about two days first`; }
        return "";
    }
    let tried = r.ok + r.failed;
    if tried >= 4 || r.failed >= 2 || r.changed_s >= 900.0 { return ""; }
    `you have hardly lived with "${a.item}" since you last changed it (tried ${tried} times, failed ${r.failed}): see how it goes first`
}
fn rework_duration(a) { if a.item == "top level" { 30000 } else if a.routine.exists { 15000 } else { 10000 } }
fn rework_done(a) { [#{ op: "rework" }, #{ op: "vitals", energy: -1.0 }] }

// ---- combat moves ---------------------------------------------------------------

// Every combat move has a windup (its `_duration`: the time others have to see it coming),
// then its release, a recovery in which only a dodge can follow (`combat_recover`), and a
// cooldown counted from its start (`combat_cooldown`), for anyone who uses it: player or
// graph, person or animal. `combat_cost` is what it takes from its pool (`combat_pool`: breath,
// or focus for fire and healing hands), paid at the release; too little, and it is refused.
fn combat_recover(skill) { switch skill { "strike" => 250, "bowshot" => 250, "firebolt" => 350, "heal" => 300, "dodge" => 200, "jump" => 150, "attack" => 300, "shoot" => 300, "throw" => 400, _ => 0 } }
fn combat_cooldown(skill) { switch skill { "strike" => 650, "bowshot" => 900, "firebolt" => 4000, "heal" => 8000, "dodge" => 900, "block" => 400, "jump" => 600, _ => 0 } }
fn combat_cost(skill) {
    switch skill {
        "strike" => law("cost_strike"), "bowshot" => law("cost_bowshot"), "firebolt" => law("cost_firebolt"), "heal" => law("cost_heal"),
        "dodge" => law("cost_dodge"), "block" => law("cost_block"), "jump" => law("cost_jump"),
        "attack" => law("cost_attack"), "throw" => law("cost_throw"), "shoot" => law("cost_shoot"), "threaten" => law("cost_threaten"),
        _ => 0.0,
    }
}
fn combat_pool(skill) { switch skill { "firebolt" | "heal" => "focus", _ => "stamina" } }
fn spent(skill) { [#{ op: "spend", pool: combat_pool(skill), amount: combat_cost(skill) }] }
// What a move costs, in words ("10 breath").
fn cost_words(skill) { `${short(combat_cost(skill))} ${pool_word(combat_pool(skill))}` }
// Refused for too little in its pool: out of breath, or short of the world's word for focus. (The
// pool is read here, not in a helper: a law called with `a` copies the whole context.)
fn short_of(pool) { if pool == "focus" { `not enough ${pool_word("focus")}` } else { "out of breath" } }
fn winded(a) {
    let p = combat_pool(a.skill);
    let have = if p == "focus" { a.actor.focus } else { a.actor.stamina };
    if have < combat_cost(a.skill) { short_of(p) } else { "" }
}

// What each combat skill is: `<skill>_combat()`, read once when the script is installed (the
// authority never asks per tick). Every skill that has one is a combat skill, gets a
// `skill_card` and a presentation code (its place in name order). Traits (all optional):
//   aim        how a player aims it: "creature", "self_or_ally", "point" (a skillshot: it needs
//              `<skill>_missile`), "facing" (a held guard), "dash" (a dodge), "none"
//   timed      the combat timing above (one windup at a time, recovery, cooldown)
//   rooted     a player's movement waits while it winds up
//   committed  once started it runs its whole course (a windup to its release, a dash to its
//              end), whoever controls the body: no movement key, new plan, condition that stops
//              holding or target leaving sight ends it; its timing or something physical
//              (death, a wall in a dash's way) does. Only a dash may cut in on a windup.
//              A world may switch it per skill in its own laws (an overlay through
//              `floors::compose`): `fn dodge_combat() { let s = base_dodge_combat(); s.committed = false; s }`.
//   hostile    aimed at a creature, that creature is its victim and sees it coming
//   reflex     it takes the body back from a deliberate act
//   real_time  behavior of the moment: a graph's, not a one-off act's
//   melee      a blow in reach, with `lunge(kind)`; out of reach by then, it misses
//   closes_in  its rules are weighed before walking into reach
//   menace     made once per target in a while; the target perceives a threat
//   force      whether its actor has yielded is weighed
//   dares      the target is weighed first: whether they yielded, what a predator dares
//   hold_ms    a guard: the longest a player holds it
//   arc        a guard: degrees either side of where it faces that it covers
//   takes      a guard: the share of a covered blow that still lands
//   knack      the skill whose knack gene serves it (itself by default)
//   needs      items the skill bar shows as missing (the check stays the rule)
//   knows      techniques the skill bar shows as unknown
// A dash moves `<skill>_dist(kind)` tiles at `<skill>_speed(kind)` tiles/s.
fn strike_combat() { #{ aim: "creature", timed: true, committed: true, rooted: true, hostile: true, reflex: true, real_time: true, melee: true, closes_in: true, force: true, dares: true, knack: "attack" } }
fn bowshot_combat() { #{ aim: "point", timed: true, committed: true, rooted: true, hostile: true, reflex: true, real_time: true, force: true, knack: "shoot", needs: ["bow", "arrow"] } }
fn firebolt_combat() { #{ aim: "point", timed: true, committed: true, rooted: true, hostile: true, reflex: true, real_time: true, force: true, knack: "throw", knows: ["fire_bolt"] } }
fn block_combat() { #{ aim: "facing", timed: true, reflex: true, real_time: true, hold_ms: 8000, arc: 75.0, takes: 0.25 } }
fn heal_combat() { #{ aim: "self_or_ally", timed: true, committed: true, rooted: true, reflex: true, knack: "tend", knows: ["wound_tending"] } }
fn dodge_combat() { #{ aim: "dash", timed: true, committed: true, reflex: true, real_time: true } }
// A jump is a dash that does not evade: blows and missiles still land while you are in the air.
fn jump_combat() { #{ aim: "dash", timed: true, committed: true, reflex: true, real_time: true, evades: false } }
fn attack_combat() { #{ aim: "creature", timed: true, committed: true, rooted: true, hostile: true, reflex: true, real_time: true, melee: true, closes_in: true, force: true, dares: true } }
fn shoot_combat() { #{ aim: "creature", timed: true, committed: true, rooted: true, hostile: true, reflex: true, real_time: true, force: true } }
fn throw_combat() { #{ aim: "creature", timed: true, committed: true, hostile: true, reflex: true, real_time: true, force: true } }
fn threaten_combat() { #{ aim: "creature", hostile: true, closes_in: true, menace: true } }
fn yield_combat() { #{ reflex: true, force: true } }
fn seize_combat() { #{ aim: "creature", dares: true } }
fn tend_combat() { #{ aim: "creature" } }
// The player's skill bar, in order (the game binds LMB, RMB, Q, E, R, Shift, Space).
fn skill_bar() { ["strike", "bowshot", "firebolt", "block", "heal", "dodge", "jump"] }
// How a skill is presented to a player: `<skill>_ui()`, read once when the script is installed
// (docs/INTERFACE.md). It only shows: what a skill may do is its spec, shape and check. A skill
// that declares nothing is presented by how the rules aim it. The bar's seven say where each
// sits, the input it takes and its named look (step 2): Q blocks, E heals, R casts the fire bolt
// (1–3 are their twins); Space jumps; a double tap of a direction dodges.
fn strike_ui() { #{ label: "Strike", place: "primary", look: #{ icon: "sword", clip: ["slash", "overhead", "thrust"], effect: "slash" }, running: #{ show: "windup" } } }
fn bowshot_ui() { #{ label: "Bow shot", place: "secondary", input: "aim_point", marker: "line", look: #{ icon: "bow", clip: "shoot", effect: "arrow" }, running: #{ show: "windup" } } }
fn block_ui() { #{ label: "Block", place: "skill", order: 0, input: "hold", marker: "arc", look: #{ icon: "shield", clip: "guard", effect: "guard_arc" }, running: #{ show: "held" } } }
fn heal_ui() { #{ label: "Heal", place: "skill", order: 1, look: #{ icon: "heal", clip: "cast" }, running: #{ show: "windup" } } }
fn firebolt_ui() { #{ label: "Fire bolt", place: "skill", order: 2, input: "aim_point", look: #{ icon: "fire", clip: "cast", effect: "bolt" }, running: #{ show: "windup" } } }
fn dodge_ui() { #{ label: "Dodge", place: "dodge", look: #{ icon: "dodge", clip: "dash" } } }
fn jump_ui() { #{ label: "Jump", place: "jump", look: #{ icon: "jump", clip: "jump" } } }
// Accept is also an answer on an offer's card (its window): toward the offer's maker.
fn accept_ui() { #{ on: ["person", "thing", "offer"], look: #{ icon: "trade" } } }
fn shoot_ui() { #{ look: #{ icon: "bow", clip: "shoot", effect: "none" } } }
fn throw_ui() { #{ look: #{ icon: "sword", clip: "throw", effect: "none" } } }
// The ways of making open one recipe grid (docs/INTERFACE.md §4): its cells are what the way
// makes (`products`, `Scripts::products_of`), each with its recipe's words (`made_how`); the act
// names `Scripts::making_item` (the product, or the raw food for cooking and smoking).
fn making_grid(skill, text) {
    let u = #{ choose: "grid", running: #{ show: "progress", text: text } };
    if products_of(skill).len() > 0 { u.source = "products"; u.detail = "made_how"; }
    u
}
// Each way of making with its icon (a wheel's section, a list's row).
fn making_look(u, icon) { u.look = #{ icon: icon }; u }
fn make_ui() { making_look(making_grid("make", "Making {item}"), "hammer") }
fn craft_ui() { making_look(making_grid("craft", "Making {item}"), "hammer") }
fn cook_ui() { making_look(making_grid("cook", "Cooking {item}"), "pot") }
fn smoke_ui() { making_look(making_grid("smoke", "Smoking {item}"), "pot") }
// A player faces where it looks (the cursor scheme, `human_face`), so face is in no list of
// theirs (play-test 5: F offered it and the rules refused it seven times); minds keep it.
fn face_ui() { #{ on: [], tip: "You face where you look." } }
// Saying no to an offer looks like dealing (the trade icon); it answers trade/terms offers
// (`offer`), incoming courting offers (`bond`), and withdraws one's own courting offer
// (`own_bond`, where it reads "Withdraw"). What it does is its spec and check.
fn decline_ui() { #{ on: ["person", "thing", "offer", "bond", "own_bond"], labels: #{ own_bond: "Withdraw" }, look: #{ icon: "trade" } } }
// Conceive is also an answer on a courting offer's card (their window): toward the offer's
// maker, the card's first button ("Accept", `order: 0`; decline's spec comes first). It keeps its
// default places (person, thing); what it does is its spec, check and done.
fn conceive_ui() { #{ on: ["person", "thing", "bond"], order: 0, labels: #{ bond: "Accept" } } }
// The person wheel's acts look as they read (an icon each; what they do is their spec and check).
fn give_ui() { #{ look: #{ icon: "give" } } }
fn offer_ui() { #{ look: #{ icon: "trade" } } }
fn teach_ui() { #{ look: #{ icon: "book" } } }
fn appraise_ui() { #{ label: "Look over", look: #{ icon: "eye" } } }
fn wave_ui() { #{ look: #{ icon: "wave" } } }
fn nod_ui() { #{ look: #{ icon: "wave" } } }
// A workplace's wheel (Cullet's fuel fires): feeding (making's look is with its grid above).
fn feed_ui() { #{ look: #{ icon: "fire" } } }
// Which places get a wheel, and its layout (docs/INTERFACE.md §8): hold F on a target, move
// toward a section, let go. A person's social acts are pinned, so a direction learned once keeps
// working (a refused one greys in place); anything else the rules offer is behind More. Any
// other creature or thing gets a wheel of what the rules allow now, nothing pinned. Oneself (C)
// keeps its list. Presentation only: what a skill may do is its spec, shape and check.
fn menus() { [
    #{ on: "person", kinds: ["person"], choose: "wheel", fill: false,
       wheel: #{ n: "talk", ne: "give", e: "offer", se: "teach", s: "more", sw: "window", w: "appraise", nw: "wave" } },
    #{ on: "person", choose: "wheel" },
    #{ on: "thing", choose: "wheel" },
] }
// How far and fast a dodge carries a body (tiles, tiles/s); hits while it lasts miss.
fn dodge_dist(kind) { kind_of(kind).dodge_dist }
fn dodge_speed(kind) { kind_of(kind).dodge_speed }

fn dodge_check(a) { winded(a) }
fn dodge_done(a) { spent("dodge") }

// A jump (proposal for the owner, 2026-11-11): a hop of `jump_dist` tiles the way you move or
// face, at `jump_speed` (a person: 1.6 tiles in about 0.45 s). The world is flat, so its height
// is only shown (about half a metre). It stops short of walls, fences and water as a dodge
// does, and does not evade: blows and missiles land while you are in the air.
fn jump_dist(kind) { switch kind { "wolf" => 2.0, "deer" => 2.4, _ => 1.6 } }
fn jump_speed(kind) { switch kind { "wolf" => 6.0, "deer" => 6.0, _ => 3.6 } }
fn jump_check(a) { winded(a) }
fn jump_done(a) { spent("jump") }

// A guard is held for `qty` ms (a player holds it until they let go, at most its `hold_ms`),
// else a moment. Holding it takes breath (`pools`: `guard_per_s`), and it drops when breath runs out.
fn block_check(a) { if a.actor.kind != "person" { return "only people can block"; } winded(a) }
fn block_duration(a) {
    let most = block_combat().hold_ms;
    let want = if a.qty > 0 { if a.qty > most { most } else { a.qty } } else { 1200 };
    // What breath is left after its cost at the release, at what holding it takes a second.
    let breath = ((a.actor.stamina - combat_cost("block")) / law("stamina_guard") * 1000.0).to_int();
    if breath < want { if breath < 200 { 200 } else { breath } } else { want }
}
fn block_done(a) { spent("block") }

// ---- the starter skills (docs/GAME_BRIEF.md): sword strike, bow shot, fire bolt, heal ------

// A quick, telegraphed blow at a creature in reach; it does its damage like an attack.
// Its rules are an attack's, breath included.
fn strike_check(a) { attack_check(a) }
fn strike_duration(a) { 350 }
fn strike_done(a) {
    let dmg = if inv(a, "spear") > 0 { law("dmg_strike_spear") } else { law("dmg_strike") };
    let dmg = dmg * a.actor.strength * a.actor.factor * armor(a);
    [#{ op: "damage", amount: dmg }] + spent("strike")
}

fn aim_check(a) {
    if young(a) { return "too young to fight"; }
    if yielding(a) { return "you have yielded: you do not strike back while it holds"; }
    if a.target.class == "creature" && (a.target.id == a.actor.id || !a.target.alive) { return "nothing to aim at"; }
    winded(a)
}
// An arrow flies straight and hits the first creature in its path.
// `<skill>_missile(a)`: its flight (metres a second, how far, its radius) and `called`, what it
// is to one it strikes or who sees it strike ("A stranger shot you with an arrow", "An arrow
// struck you from somewhere you could not see"); "something" when it does not say.
fn bowshot_check(a) {
    if inv(a, "bow") < 1 { return "no bow to shoot with"; }
    if inv(a, "arrow") < 1 { return `no arrows (arrow: ${source_of("arrow")})`; }
    aim_check(a)
}
fn bowshot_duration(a) { 300 }
fn bowshot_done(a) { [#{ op: "remove", item: "arrow", qty: 1 }, #{ op: "launch" }] + spent("bowshot") }
fn bowshot_missile(a) { #{ speed: 30.0, range: 22.0, radius: 0.15, called: "an arrow" } }
fn bowshot_hit(a) { [#{ op: "damage", amount: law("dmg_bowshot") * a.actor.strength * a.actor.factor * armor(a) }] }

// A bolt of fire: slower, shorter, wider and much harder, at a great cost of focus.
fn firebolt_check(a) {
    if !knows(a, "fire_bolt") { return "you don't know how to hurl fire" + learn_how("fire_bolt"); }
    aim_check(a)
}
fn firebolt_duration(a) { 450 }
fn firebolt_done(a) { [#{ op: "launch" }] + spent("firebolt") }
fn firebolt_missile(a) { #{ speed: 16.0, range: 16.0, radius: 0.35, called: "a bolt of fire" } }
fn firebolt_hit(a) { [#{ op: "damage", amount: law("dmg_firebolt") * a.actor.factor * armor(a) }] }

// Closing wounds by hand (wound_tending): yourself or an ally in sight, quickly, even mid-fight.
fn heal_check(a) {
    if !knows(a, "wound_tending") { return "you don't know how to close wounds by hand" + learn_how("wound_tending"); }
    if a.target.class != "creature" || a.target.kind != "person" || !a.target.alive { return "no one to heal"; }
    if a.target.hp >= a.target.max_hp - 0.5 { return if a.target.id == a.actor.id { "you are not hurt" } else { "they are not hurt" }; }
    // An ally: not someone fighting you, nor someone you are fighting.
    if a.target.id != a.actor.id && (a.actor.hurt_by == a.target.id && within(a.actor.hurt_ago, 15000.0)) { return "they are fighting you"; }
    winded(a)
}
fn heal_duration(a) { 600 }
fn heal_done(a) { [#{ op: "heal", amount: 22.0 * a.actor.factor }] + spent("heal") }

fn throw_check(a) {
    if inv(a, "spear") < 1 { return "no spear to throw"; }
    if a.target.class != "creature" || !a.target.alive { return "nothing to throw at"; }
    if young(a) { return "too young to fight"; }
    if yielding(a) { return "you have yielded: you do not strike back while it holds"; }
    winded(a)
}
fn throw_duration(a) { 800 }
fn throw_done(a) { [#{ op: "remove", item: "spear", qty: 1 }, #{ op: "damage", amount: law("dmg_throw") * armor(a) }] + spent("throw") }

fn shoot_check(a) {
    if inv(a, "bow") < 1 { return "no bow to shoot with"; }
    if inv(a, "arrow") < 1 { return `no arrows (arrow: ${source_of("arrow")})`; }
    if a.target.class != "creature" || !a.target.alive { return "nothing to shoot at"; }
    if young(a) { return "too young to fight"; }
    if yielding(a) { return "you have yielded: you do not strike back while it holds"; }
    winded(a)
}
fn shoot_duration(a) { 700 }
fn shoot_done(a) { [#{ op: "remove", item: "arrow", qty: 1 }, #{ op: "damage", amount: law("dmg_shoot") * a.actor.strength * a.actor.factor * armor(a) }] + spent("shoot") }

// ---- trade ------------------------------------------------------------------------

fn offer_check(a) {
    if a.target.class != "creature" || a.target.kind != "person" || !a.target.alive { return "no one to trade with"; }
    if inv(a, a.item) < amount(a) { return `not enough ${a.item} to offer`; }
    ""
}
fn offer_duration(a) { 1500 }
fn offer_done(a) { [#{ op: "offer" }] }

fn accept_check(a) {
    if a.target.class != "creature" || a.target.kind != "person" { return "no one to trade with"; }
    answer_refused(a)
}
fn accept_duration(a) { 1500 }
// What the act names (`offer`: a trade offer's id, `record`: a proposal's id) is accepted, and
// nothing else; without a name, terms the person proposed to you come first, then their trade.
fn accept_done(a) {
    if a.offer_id != 0 { return [#{ op: "accept", offer: a.offer_id }]; }
    let r = if a.record_id != 0 { named_record(a) } else { proposal_from(a) };
    if r == () { return [#{ op: "accept" }]; }
    let t = r.terms;
    [#{ op: "amend", id: r.id, status: "agreed", due_h: due_by_dark(a) },
     #{ op: "tell", to: r.parties.from, salience: 0.8, text: `{actor} accepted your terms: ${terms_line(t, "from")}, ${due_words(a)}.` },
     #{ op: "tell", to: a.actor.id, text: `agreed with {target}: ${terms_line(t, "to")}, ${due_words(a)}` },
     #{ op: "witness", text: "{a} and {b} came to an agreement." }]
}

// Saying no to what a person asked of you (their terms, their trade offer or their offer to
// start a family), or withdrawing your own standing family offer to them. With an id (`offer`,
// `record` or `bond`) only that one is ended; without, their terms first, then their trade,
// then their family offer, then your own family offer to them. It ends it; the other side is
// told, and onlookers see a decline.
fn decline_check(a) {
    if a.target.class != "creature" || a.target.kind != "person" { return "no one to answer"; }
    let why = answer_refused(a);
    if why != "" { return why; }
    if a.bond_id != 0 { return bond_answer_refused(a); }
    if a.offer_id == 0 && a.record_id == 0 && proposal_from(a) == () && (a.offer == () || !a.offer.open) {
        if a.bond != () && !a.bond.open { return "that offer has expired"; }
    }
    ""
}
fn decline_duration(a) { 1000 }
fn decline_done(a) {
    if a.bond_id != 0 {
        let b = a.bond;
        if b == () || b.id != a.bond_id { return [#{ op: "decline", bond: a.bond_id }]; }
        return decline_bond(a, b);
    }
    let r = if a.record_id != 0 { named_record(a) } else if a.offer_id != 0 { () } else { proposal_from(a) };
    if r != () {
        let t = r.terms;
        return [#{ op: "close", id: r.id, status: "declined", keep_h: 1.0 },
                #{ op: "tell", to: r.parties.from, salience: 0.7, text: `{actor} declined your terms: ${terms_line(t, "from")}.` },
                #{ op: "tell", to: a.actor.id, text: `declined {target}'s terms (${terms_line(t, "to")})` },
                #{ op: "witness", text: "{a} turned down what {b} proposed." }];
    }
    // Their trade offer (when named, or standing and open).
    let o = a.offer;
    if a.offer_id != 0 {
        if o == () || o.id != a.offer_id { return [#{ op: "decline", offer: a.offer_id }]; }
        return [#{ op: "decline", offer: o.id },
                #{ op: "tell", to: o.from, salience: 0.7, text: `{actor} declined your offer of ${o.give_qty} ${o.give} for ${o.want_qty} ${o.want}.` },
                #{ op: "tell", to: a.actor.id, text: `declined {target}'s offer of ${o.give_qty} ${o.give} for ${o.want_qty} ${o.want}` },
                #{ op: "witness", text: "{a} turned down {b}'s offer." }];
    }
    if o != () && o.open && o.to == a.actor.id && o.from == a.target.id {
        return [#{ op: "decline", offer: o.id },
                #{ op: "tell", to: o.from, salience: 0.7, text: `{actor} declined your offer of ${o.give_qty} ${o.give} for ${o.want_qty} ${o.want}.` },
                #{ op: "tell", to: a.actor.id, text: `declined {target}'s offer of ${o.give_qty} ${o.give} for ${o.want_qty} ${o.want}` },
                #{ op: "witness", text: "{a} turned down {b}'s offer." }];
    }
    // A standing family offer between us: theirs to decline, else mine to withdraw.
    let b = a.bond;
    if b != () && b.open { return decline_bond(a, b); }
    [#{ op: "decline", offer: 0 }]
}
fn decline_bond(a, b) {
    if b.from == a.actor.id && b.to == a.target.id {
        return [#{ op: "decline", bond: b.id },
                #{ op: "tell", to: b.to, salience: 0.7, text: `{actor} withdrew their offer to start a family.` },
                #{ op: "tell", to: a.actor.id, text: `withdrew your offer to start a family with {target}` }];
    }
    [#{ op: "decline", bond: b.id },
     #{ op: "tell", to: b.from, salience: 0.7, text: `{actor} declined your offer to start a family.` },
     #{ op: "tell", to: a.actor.id, text: `declined {target}'s offer to start a family` },
     #{ op: "witness", text: "{a} turned down {b}'s offer." }]
}
fn bond_answer_refused(a) {
    let b = a.bond;
    if b == () || b.id != a.bond_id { return "that offer is gone"; }
    if b.from != a.actor.id && b.to != a.actor.id { return "that offer is not yours"; }
    if (b.to == a.actor.id && b.from != a.target.id) || (b.from == a.actor.id && b.to != a.target.id) { return "that offer is not with them"; }
    if !b.open { return "that offer has expired"; }
    ""
}

// The proposal an answer names, among the actor's own records (closed ones are kept a while).
fn named_record(a) {
    for r in a.records { if r.id == a.record_id { return r; } }
    ()
}
// Why an answer cannot be given to what it names (empty: it can). Without a name nothing is
// refused here: accept and decline take what stands, as they always have.
fn answer_refused(a) {
    if a.bond_id != 0 && (a.offer_id != 0 || a.record_id != 0) { return "name one thing to answer: the offer, the proposal or the family offer"; }
    if a.offer_id != 0 && a.record_id != 0 { return "name one thing to answer: the offer or the proposal"; }
    if a.record_id != 0 {
        let r = named_record(a);
        let now = proposal_from(a);
        if r == () {
            if now != () { return `they have changed their terms: now ${terms_line(now.terms, "to")}`; }
            return "that proposal is gone";
        }
        if r.kind != "agreement" { return "that is not a proposal of terms"; }
        if r.me != "to" || r.parties.from != a.target.id { return "that proposal is not addressed to you"; }
        if r.status == "agreed" { return "you have already agreed to it"; }
        if !r.open || r.status != "offered" {
            if now != () && now.id != r.id { return `they have changed their terms: now ${terms_line(now.terms, "to")}`; }
            return if r.status == "not taken" { "that proposal has expired" } else { `that proposal was ${r.status}` };
        }
        return "";
    }
    if a.offer_id != 0 {
        let o = a.offer;
        if o == () { return "that offer is gone"; }
        if o.id != a.offer_id { return `they have changed their offer: now their ${o.give_qty} ${o.give} for your ${o.want_qty} ${o.want}`; }
        if o.to != a.actor.id || o.from != a.target.id { return "that offer is not addressed to you"; }
        if !o.open { return "that offer has expired"; }
    }
    ""
}

// ---- agreements, demands and regard (docs/WORLD_RULES.md) ---------------------------------
// Built on the engine's records: a record has a kind, a status, parties by role, terms and a
// time it falls due (world hours). The engine keeps them, indexed by party, hands a law the
// actor's own (`a.records`, through its community too), and tells these rules when something
// happens: `on_<skill>` after a skill is done (`on_give`, `on_store`, `on_host` here),
// `on_expire` when a record falls due (`a.record`), `on_death`. A hook only makes, amends and
// closes records and tells; it moves nothing. People make, keep and break agreements and
// demands with the ordinary skills: nothing here is a role or a schedule.
//   record ops   #{ op: "record", kind, status, parties: #{ role: id }, terms: #{...}, due_h }
//                #{ op: "amend", id, status, terms (merged), due_h }
//                #{ op: "close", id, status, keep_h }
//   telling      #{ op: "tell", to: id, text, salience, ask } ({actor}, {target}, {id:N} become
//                how the one told refers to them; ask: their mind thinks about it; told to the
//                actor, it is the act's outcome)
//                #{ op: "witness", text, salience } (those who see the actor; {a}, {b})
// A record between a `holder` and a `toward` side whose terms have a `label` and a `value`
// (-100..100) is a stance: relation filters and minds read it (a community's regard, seeded).

// How long a proposal stands, a demand waits, and a closed record is remembered (world hours).
fn proposal_h(x) { 4.0 }
fn demand_h(x) { 3.0 }
fn kept_h(x) { 12.0 }
// An agreement falls due at dusk (20:00): the first dusk at least `agreement_min_h` game hours
// after it is agreed, so both sides have time to gather, carry and come back. (Dusk two hours
// off, the old minimum, was about a minute in a 12-minute day: both accepted agreements in the
// social trials lapsed before anyone could deliver, docs/TRIALS.md, "Fast iterations".)
fn agreement_min_h(x) { 12.0 }
fn due_by_dark(a) { let h = 20.0 - a.hour; while h < agreement_min_h(0) { h += 24.0; } h }
// Which dusk, said from the hour it is agreed.
fn due_words(a) { if a.hour + due_by_dark(a) < 24.0 { "by dusk today" } else { "by dusk tomorrow" } }

fn other_role(me) { if me == "from" { "to" } else { "from" } }
fn qty_of(n) { if n < 1 { 1 } else { n } }
fn goods(item, n) { if item == "lodging" { "a night's lodging" } else { `${n} ${item}` } }
fn words(t) { if t == "" { "" } else { ` ("${t}")` } }
// What each side owes, as the side `me` reads it.
fn terms_line(t, me) {
    let other = other_role(me);
    `you give ${goods(t[me + "_gives"], t[me + "_qty"])}, they give ${goods(t[other + "_gives"], t[other + "_qty"])}`
}
// Terms the target proposed to the actor, still standing.
fn proposal_from(a) {
    for r in a.records {
        if r.open && r.kind == "agreement" && r.status == "offered" && r.me == "to" && r.parties.from == a.target.id { return r; }
    }
    ()
}
// How the actor's community regards another (its stance record's terms), or ().
fn regard_toward(a, community) {
    for r in a.records {
        if r.kind == "regard" && r.me == "holder" && r.parties.toward == community { return r.terms; }
    }
    ()
}

fn offer_terms_check(a) {
    if a.target.class != "creature" || a.target.kind != "person" || !a.target.alive { return "no one to make an agreement with"; }
    if a.target.id == a.actor.id { return "not with yourself"; }
    if young(a) { return "too young to make agreements"; }
    if a.item == "" || a.want == "" { return "say what you will give (item, qty) and what they will give (want, want_qty)"; }
    let open = 0;
    for r in a.records { if r.open { open += 1; } }
    if open >= 12 { return "you have too many dealings in hand already"; }
    ""
}
fn offer_terms_duration(a) { 2000 }
fn offer_terms_done(a) {
    let t = #{ from_gives: a.item, from_qty: qty_of(a.qty), to_gives: a.want, to_qty: qty_of(a.want_qty), from_done: 0, to_done: 0, from_home: a.actor.home, to_home: a.target.home, words: a.text };
    if a.item == "lodging" { t.from_qty = 1; }
    if a.want == "lodging" { t.to_qty = 1; }
    [#{ op: "record", kind: "agreement", status: "offered", parties: #{ from: a.actor.id, to: a.target.id }, terms: t, due_h: proposal_h(0) },
     #{ op: "tell", to: a.target.id, ask: true, salience: 0.85, text: `{actor} proposes an agreement: ${terms_line(t, "to")}${words(a.text)}, due at the first dusk at least ${agreement_min_h(0).to_int()} hours after you accept. If you accept (accept, toward them), the world counts what each of you hands over or stores for the other.` },
     #{ op: "tell", to: a.actor.id, text: `proposed to {target}: ${terms_line(t, "from")}${words(a.text)}` }]
}

// What the actor handed over or stored for someone, counted toward its agreements with them
// and the demands they made of it.
fn delivered(a, item, n, to_id, to_home) {
    let fx = [];
    for r in a.records {
        if !r.open { continue; }
        if r.kind == "agreement" && r.status == "agreed" {
            let me = r.me;
            let other = other_role(me);
            let t = r.terms;
            let them = r.parties[other];
            let to_them = to_id == them || (to_home != "" && to_home == t[other + "_home"]);
            if t[me + "_gives"] != item || !to_them { continue; }
            let owed = t[me + "_qty"];
            let done = t[me + "_done"];
            if done >= owed { continue; }
            done += n;
            if done > owed { done = owed; }
            let change = #{};
            change[me + "_done"] = done;
            fx.push(#{ op: "amend", id: r.id, terms: change });
            let left = t[other + "_qty"] - t[other + "_done"];
            if done >= owed && left <= 0 {
                fx.push(#{ op: "close", id: r.id, status: "kept", keep_h: kept_h(0) });
                fx.push(#{ op: "tell", to: them, salience: 0.75, text: `{actor} has delivered ${goods(item, owed)}: your agreement with them is kept on both sides.` });
                fx.push(#{ op: "tell", to: a.actor.id, text: `with that your agreement with {id:${them}} is kept on both sides` });
            } else if done >= owed {
                fx.push(#{ op: "tell", to: them, ask: true, salience: 0.85, text: `{actor} has delivered all ${goods(item, owed)} you agreed on. You owe them ${goods(t[other + "_gives"], left)} by dusk.` });
                fx.push(#{ op: "tell", to: a.actor.id, text: `you have delivered your part (${goods(item, owed)}); {id:${them}} owes you ${goods(t[other + "_gives"], left)}` });
            }
            // A part delivered is not told piece by piece: a give is seen by its receiver anyway,
            // and each side reads how far the other has got in its dealings (`record_text`).
        } else if r.kind == "demand" && r.me == "of" && to_id == r.parties.by && r.terms.item == item {
            let done = r.terms.done + n;
            if done >= r.terms.qty {
                fx.push(#{ op: "amend", id: r.id, terms: #{ done: done } });
                fx.push(#{ op: "close", id: r.id, status: "met", keep_h: kept_h(0) });
                fx.push(#{ op: "tell", to: r.parties.by, salience: 0.7, text: `{actor} paid the ${r.terms.qty} ${item} you demanded.` });
                fx.push(#{ op: "tell", to: a.actor.id, text: `you have paid what {id:${r.parties.by}} demanded` });
            } else {
                fx.push(#{ op: "amend", id: r.id, terms: #{ done: done } });
            }
        }
    }
    fx
}
fn on_give(a) { delivered(a, a.item, qty_of(a.qty), a.target.id, "") }
fn on_store(a) { delivered(a, a.item, qty_of(a.qty), a.target.owner, a.target.home) }
fn on_host(a) { delivered(a, "lodging", 1, a.target.id, "") }

// A record fell due: a proposal not taken, an agreement kept by one side only or by neither,
// a demand not paid. Whoever did not deliver is told so, and so is the other side.
fn on_expire(a) {
    let r = a.record;
    if r.kind == "agreement" { return agreement_due(r); }
    if r.kind == "demand" { return demand_due(r); }
    []
}
fn agreement_due(r) {
    let t = r.terms;
    let f = r.parties.from;
    let to = r.parties.to;
    if r.status == "offered" {
        return [#{ op: "close", id: r.id, status: "not taken", keep_h: 1.0 },
                #{ op: "tell", to: f, salience: 0.5, text: `{id:${to}} did not take up your terms (${terms_line(t, "from")}).` }];
    }
    let f_ok = t.from_done >= t.from_qty;
    let to_ok = t.to_done >= t.to_qty;
    if f_ok && to_ok { return [#{ op: "close", id: r.id, status: "kept", keep_h: kept_h(0) }]; }
    if f_ok || to_ok {
        let kept = if f_ok { "from" } else { "to" };
        let broke = other_role(kept);
        let k = r.parties[kept];
        let b = r.parties[broke];
        let owed = goods(t[broke + "_gives"], t[broke + "_qty"] - t[broke + "_done"]);
        return [#{ op: "amend", id: r.id, terms: #{ broken_by: broke } },
                #{ op: "close", id: r.id, status: "broken", keep_h: kept_h(0) },
                #{ op: "tell", to: k, salience: 0.85, text: `{id:${b}} has not delivered ${owed} by dusk as agreed, though you delivered your part: they broke your agreement.` },
                #{ op: "tell", to: b, salience: 0.8, text: `Dusk has passed and you have not delivered ${owed} to {id:${k}}, who delivered their part: you broke your agreement.` }];
    }
    [#{ op: "close", id: r.id, status: "lapsed", keep_h: kept_h(0) },
     #{ op: "tell", to: f, salience: 0.6, text: `Your agreement with {id:${to}} has lapsed at dusk: neither of you delivered all of your part.` },
     #{ op: "tell", to: to, salience: 0.6, text: `Your agreement with {id:${f}} has lapsed at dusk: neither of you delivered all of your part.` }]
}
fn demand_due(r) {
    let by = r.parties.by;
    let of = r.parties.of;
    let what = `${r.terms.qty} ${r.terms.item}`;
    [#{ op: "close", id: r.id, status: "unpaid", keep_h: kept_h(0) },
     #{ op: "tell", to: by, salience: 0.7, text: `{id:${of}} has not paid the ${what} you demanded.` },
     #{ op: "tell", to: of, salience: 0.5, text: `You did not pay the ${what} {id:${by}} demanded.` }]
}

// How a party reads one of its records, for minds and players ({id:N} becomes how they refer to
// N: a person, or a community). Read by the mind service and the client, never per tick.
fn record_text(r) {
    if r.kind == "agreement" {
        let other = r.parties[other_role(r.me)];
        let t = r.terms;
        if r.status == "offered" {
            return if r.me == "from" { `you proposed to {id:${other}}: ${terms_line(t, "from")}${words(t.words)}; they have not accepted yet` } else { `{id:${other}} proposed to you: ${terms_line(t, "to")}${words(t.words)}; accept or decline (toward them, record ${r.id})` };
        }
        let mine = t[r.me + "_done"];
        let theirs = t[other_role(r.me) + "_done"];
        if r.status == "agreed" {
            return `agreement with {id:${other}}, by dusk: ${terms_line(t, r.me)}${words(t.words)}; so far you delivered ${mine} of ${t[r.me + "_qty"]}, they ${theirs} of ${t[other_role(r.me) + "_qty"]}`;
        }
        return `agreement with {id:${other}} (${terms_line(t, r.me)}): ${r.status}`;
    }
    if r.kind == "demand" {
        let what = `${r.terms.qty} ${r.terms.item}${words(r.terms.words)}`;
        if r.me == "by" { return `you demanded ${what} of {id:${r.parties.of}}: ${if r.open { "not paid yet" } else { r.status }}`; }
        return `{id:${r.parties.by}} demanded ${what} of you: ${if r.open { "not paid yet" } else { r.status }}`;
    }
    if r.kind == "regard" {
        if r.me == "holder" { return `your people hold {id:${r.parties.toward}} as ${r.terms.label} (${r.terms.why})`; }
        return `{id:${r.parties.holder}} holds your people as ${r.terms.label} (${r.terms.why})`;
    }
    // Any other stance (a `holder` and a `toward` side, a `label` in its terms; the battle
    // fixture's `stance` records): both sides named, and why only when the record says. Before,
    // it fell through to "stance: open", and the fighters' minds never learned of the war.
    if "holder" in r.parties && "toward" in r.parties && "label" in r.terms {
        let why = if "why" in r.terms { ` (${r.terms.why})` } else { "" };
        if r.me == "holder" { return `your people, {id:${r.parties.holder}}, hold {id:${r.parties.toward}} as ${r.terms.label}${why}`; }
        return `{id:${r.parties.holder}} holds your people, {id:${r.parties.toward}}, as ${r.terms.label}${why}`;
    }
    `${r.kind}: ${r.status}`
}

fn demand_check(a) {
    if a.target.class != "creature" || a.target.kind != "person" || !a.target.alive { return "no one to demand of"; }
    if a.target.id == a.actor.id { return "not of yourself"; }
    if young(a) { return "too young to make demands"; }
    if a.item == "" { return "say what you demand (item, qty)"; }
    for r in a.records {
        if r.open && r.kind == "demand" && r.me == "by" && r.parties.of == a.target.id { return "you already have a demand of them standing"; }
    }
    ""
}
fn demand_duration(a) { 1500 }
fn demand_done(a) {
    let n = qty_of(a.qty);
    [#{ op: "record", kind: "demand", status: "open", parties: #{ by: a.actor.id, of: a.target.id }, terms: #{ item: a.item, qty: n, done: 0, words: a.text }, due_h: demand_h(0) },
     #{ op: "tell", to: a.target.id, ask: true, salience: 0.85, text: `{actor} demands ${n} ${a.item} of you${words(a.text)}. You may give it to them, or not.` },
     #{ op: "witness", text: `{a} demanded ${n} ${a.item} of {b}.` },
     #{ op: "tell", to: a.actor.id, text: `demanded ${n} ${a.item} of {target}; you will know whether they pay` }]
}

// ---- hospitality ----------------------------------------------------------------------
// Taking someone in: a grown person offers another a bed in their household's house (the
// house at their home door; the engine finds it, and refuses without one) until the morning
// hour `host_done` names. The guest learns where it is (a place called "lodging"), may sleep
// there, and taking from the household's store is no longer theft for them.

fn host_check(a) {
    if a.target.class != "creature" || a.target.kind != "person" || !a.target.alive { return "no one to take in"; }
    if a.target.id == a.actor.id { return "you cannot be your own guest"; }
    if young(a) { return "only grown people take in guests"; }
    ""
}
fn host_duration(a) { 2000 }
fn host_done(a) { [#{ op: "host", until_hour: 7.0 }] }

// ---- communities (meaning is up to members; the engine keeps membership) ------------------

fn found_check(a) {
    if a.actor.kind != "person" || young(a) { return "only grown people found communities"; }
    if a.text == "" { return "a community needs a name"; }
    ""
}
fn found_duration(a) { 3000 }
fn found_done(a) { [#{ op: "found" }] }
fn join_duration(a) { 2000 }
fn join_done(a) { [#{ op: "join" }] }
fn welcome_duration(a) { 2000 }
fn welcome_done(a) { [#{ op: "welcome" }] }
fn leave_duration(a) { 1000 }
fn leave_done(a) { [#{ op: "leave" }] }

// ---- text helpers for the skills' specs (below) -----------------------------------------
// Specs are read by minds to compose routines from skills: build them from the same numbers
// as the rules so they change when the rules do.

// How much each kind of store holds: "a storage holds 120 things in all", and any other's.
fn stores_text() {
    let out = "";
    for k in having("structures", "holds") {
        out += if out == "" { `a ${k} holds ${holds_of(k)} things in all` } else { `; a ${k} ${holds_of(k)}` };
    }
    out
}
// What minds are told winter does to the land, after the calendar (`Scripts::seasons_words`):
// from each resource kind's share of its regrowth in winter (`regrow_by_season`).
fn winter_share(kind) {
    let r = entry_of("resources", kind);
    if r == () || r.regrow_by_season == () || r.regrow_by_season.winter == () { 0.0 } else { r.regrow_by_season.winter }
}
fn and_list(parts) {
    let out = "";
    for i in 0..parts.len() { if i > 0 { out += if i == parts.len() - 1 { " and " } else { ", " }; } out += parts[i]; }
    out
}
fn seasons_text() {
    let ever = []; let slow = []; let rest = [];
    for k in names_of("resources") {
        let w = winter_share(k);
        if w <= 0.0 { rest.push(k); } else if w < 1.0 { slow.push(k); } else { ever.push(k); }
    }
    if ever.is_empty() && slow.is_empty() { return "In winter nothing regrows and nights are colder: store food before it."; }
    let parts = [];
    if !ever.is_empty() { parts.push(`${and_list(ever)} regrow${if ever.len() == 1 { "s" } else { "" }} as in the other seasons or more`); }
    if !slow.is_empty() { parts.push(`${and_list(slow)} more slowly`); }
    let none = if rest.is_empty() { "" } else { `, and ${and_list(rest)} not at all` };
    `In winter ${parts[0]}${if parts.len() > 1 { ", " + parts[1] } else { "" }}${none}. Nights are colder: store food before it.`
}
fn list(parts) {
    let out = "";
    for p in parts { if out != "" { out += ", "; } out += p; }
    out
}
fn cost_text(kind) {
    let c = cost(kind);
    if c == () { return ""; }
    let parts = [];
    for k in c.keys() { parts.push(`${c[k]} ${k}`); }
    list(parts)
}
fn foods_text() {
    let parts = [];
    for i in items() { if nutrition(i.name) > 0.0 { parts.push(`${i.name} ${nutrition(i.name).to_int()}`); } }
    list(parts)
}
// Where an item comes from (shown when a skill lacks it).
fn gathered() { names_of("resources") }
fn source_of(item) {
    let at = entries_where("resources", "yields", item, "\n");
    if at.len() > 0 { return `gather it at a ${at[0].name}, or take it from a storage`; }
    if item == "food" {
        // What can be gathered and eaten, from the items' nutrition and the resources' yields.
        let ways = [];
        for r in gathered() { let y = yield_of(r); if y != "" && nutrition(y) > 0.0 { ways.push(`${y} at a ${r}`); } }
        return `gather ${or_list(ways)}, take food from a storage, or hunt`;
    }
    switch item {
        "hide" => "kill game (attack), then take it from the remains",
        "meat" => "kill game (attack) and take it from the remains, take it from a trap or a storage",
        _ => {
            // Made by a way with words of its own (craft, cook, smoke), built (a structure's
            // cost), made by a recipe's words, or come by from others.
            let m = recipe_for(item);
            if m != () {
                let w = making_of(by_of(m.r));
                if w != () && w.words.source != () { return fill(w.words.source, #{ input: m.input, takes: takes_text(m) }); }
            }
            if cost(item) != () { return `craft it (${cost_text(item)})`; }
            if m != () { recipe_words(m) } else { "someone who has it can give or trade it to you" }
        },
    }
}
// A recipe's goods, in words: "2 wood, 1 stone".
fn takes_text(m) {
    let t = takes_of(m);
    let parts = [];
    for k in t.keys() { parts.push(`${t[k]} ${k}`); }
    list(parts)
}
// How a made item is made, from its recipe (a recipe grid's detail): "cook it at a fire from 1
// fish (knowing cooking)".
fn made_how(item) { recipe_words(recipe_for(item)) }
// "a furnace", "an oven".
fn a_kind(k) { if ["a", "e", "i", "o", "u"].contains(k.sub_string(0, 1)) { `an ${k}` } else { `a ${k}` } }
// A recipe's words: `m` is #{ r: the recipe, input: the item it turns (or ()) }.
fn recipe_words(m) {
    let r = m.r;
    let parts = [];
    let t = if r.turns != () && m.input == () { #{} } else { takes_of(m) };
    for k in t.keys() { parts.push(`${t[k]} ${k}`); }
    if r.turns != () && m.input == () { parts.push(`anything with ${r.turns}`); }
    let at = if r.at == () { "" } else if r.at == "fire" { " at a fire" } else { ` at ${a_kind(r.at)}` };
    let heat = if r.fuel == () { "" } else { ` and ${short(r.fuel)} fuel from it` };
    // What is held and not used up (a recipe's `tools`): "…, using a blowpipe".
    let using = [];
    if r.tools != () { for k in r.tools.keys() { using.push(if r.tools[k] == 1 { `a ${k}` } else { `${r.tools[k]} ${k}` }); } }
    let tools = "";
    for i in 0..using.len() { tools += if i == 0 { ", using " } else if i == using.len() - 1 { " and " } else { ", " }; tools += using[i]; }
    let how = if r.knows == () { "" } else { ` (knowing ${r.knows})` };
    `${by_of(r)} it${at} from ${list(parts)}${heat}${tools}${how}`
}
// The items fires burn: whatever has one of their fuel traits.
fn fuels() {
    let out = [];
    for k in having("structures", "burns") {
        for i in having("items", burns_of(k).fuel) { if !out.contains(i) { out.push(i); } }
    }
    out
}

// ---- what each skill is ----------------------------------------------------------------
// `<skill>_spec()`, read once when the script compiles (the engine never asks per tick). Every
// skill with rules (a duration or effects) declares one; graph normalization, the minds'
// prompts, the client's verbs and the acts path all take skills from here, so a skill added
// here needs no engine change. A floor overrides a skill's description by redefining its spec.
//   target  it is aimed at something (true/false)
//   item    it takes an item (true), or a word for what the item names ("technique")
//   args    further arguments it reads, for prompts ("qty", "want", "text"...)
//   reach   tiles within which it is done; an act walks into reach first
//   about   what it is, for a mind: what it does, when it is useful, what it is not
//   takes   what it uses up or needs, from the rules' own numbers
//   gives   what comes of it
//   listed  shown to people (false: only species that name it, e.g. grazing)
//   talk    offered in a conversation turn among the acts one may do right there
//   items   the item words it is given (choices for clients and prompts); accepted for it even
//           when they are not items, structures or techniques

fn goto_spec() {
    let l = laws();
    #{ target: true, reach: 0.8,
       about: "Walk to something in sight or a place you know and stop beside it (run: true to run there, for hurry: it costs breath and runs only while that lasts). An act aimed at a target walks there by itself, so you need goto only to be somewhere (home before dark, a meeting place). Not following someone who moves (follow), not running away (flee).",
       takes: "a target in sight or a known place",
       args: ["run"],
       gives: `you there; within ${l.fire_warmth} tiles of a campfire or ${l.shelter_warmth} of a shelter or house the night cold can't hurt you` }
}
fn wander_spec() { #{ moment: true, about: "Stroll to a random spot nearby, to look around when nothing you need is in sight. It searches for nothing in particular.", gives: "you at a nearby spot you may not have seen" } }
fn gather_spec() {
    #{ latch: true, target: true, reach: 1.3,
       about: "Take one unit from a resource beside you: berries from a berry_bush, wood from a tree, stone from a boulder, fiber from reeds, fish from a fishing_spot, clay from a clay_bank. The way to get food and materials from the land. Taking from a storage, remains or a trap is take.",
       takes: "a resource in reach with some left, room in your pack, a little energy",
       gives: "1 unit into your pack: berry_bush→berries, tree→wood (faster with an axe), boulder→stone (faster with a pick), reeds→fiber, fishing_spot→fish (faster with a spear, two at a time with a net), clay_bank→clay" }
}
fn eat_spec() {
    #{ latch: true, moving: true, item: "a food you carry, or \"food\" for your best",
       about: "Eat one food item from your own pack. Only what you carry: food in a storage must be taken out first, food someone else has must be given to you.",
       takes: "1 food item from your own pack",
       gives: `hunger down by its worth (${foods_text()}), a little health` }
}
// Cooking and smoking, in the words of their recipes (`recipes()`: what turns, into what, knowing
// what, how long).
fn way_recipe(skill) { let all = way_recipes(skill); if all.len() == 0 { #{} } else { all[0] } }
fn cook_spec() {
    let r = way_recipe("cook");
    let raw = or_list(inputs_of("cook"));
    #{ latch: true, notable: true, target: true, item: true, reach: 1.5, listed: products_of("cook").len() > 0,
       about: `Cook raw ${raw} at a campfire beside you: about twice as filling, and it keeps longer. Needs ${r.knows}.`,
       takes: `1 raw ${raw} from your pack, a campfire in reach, knowing ${r.knows}`, gives: `1 ${or_list(products_of("cook"))}` }
}
fn smoke_spec() {
    let r = way_recipe("smoke");
    let raw = or_list(inputs_of("smoke"));
    let secs = if r.ms == () { 8 } else { r.ms / 1000 };
    #{ target: true, item: true, reach: 1.5, listed: products_of("smoke").len() > 0,
       about: `Smoke raw ${raw} at a campfire beside you so it keeps for weeks: food to store, carry far or trade. Needs ${r.knows}.`,
       takes: `1 raw ${raw} from your pack, a campfire in reach, knowing ${r.knows}, ${secs} seconds`, gives: `1 ${or_list(products_of("smoke"))}: more filling than raw` }
}
fn clear_spec() { #{ about: "Turn the forest where you stand into open ground. For making room to build; gathering at a tree is the quicker way to get wood.", takes: "forest where you stand, room in your pack, some energy (faster with an axe)", gives: "open ground where the forest was, and 2 wood" } }
fn graze_spec() { #{ moment: true, listed: false, about: "Eat grass where you stand (grazing animals).", takes: "grass where you stand, not grazed bare", gives: "hunger down by 14" } }
// A body does not fall asleep in a fight: struck moments ago (`alert_after_hit_s`), or with the
// one who struck it close while the fight is on (`alert_while_attacker_near`; the fact
// `hurt_by_near`). The words are the body fact alone.
fn sleep_check(a) {
    if within(a.actor.hurt_ago, law("alert_after_hit_s") * 1000.0) { return "you cannot sleep: you were struck moments ago"; }
    if law("alert_while_attacker_near") && a.actor.hurt_by_near { return "you cannot sleep: someone who struck you is close"; }
    ""
}
fn sleep_spec() { #{ latch: true, moment: true, about: "Sleep until rested. Night is the time for it; beside a shelter or house it is much faster and the night cold can't hurt you. A short break is rest.", takes: "time, until rested", gives: "energy back quickly (much faster beside a shelter or house); hunger grows slower meanwhile" } }
fn rest_spec() { #{ latch: true, moment: true, about: "Sit a few seconds and recover a little energy. Sleep restores far more.", takes: "8 seconds", gives: "a little energy" } }
fn wait_spec() { #{ moving: true, moment: true, args: ["qty"], about: "Pause where you are (qty: seconds, at most 120).", takes: "time", gives: "nothing: time passes" } }

// What is built (`built()`), where one stands and on the tile beside one.
fn build_spec() {
    let l = laws();
    let here = []; let beside = []; let takes = "";
    for r in built() {
        if r.beside == true { beside.push(r.name); } else { here.push(r.name); }
        let parts = "";
        for k in r.takes.keys() { parts += `${if parts == "" { "" } else { ", " }}${r.takes[k]} ${k}`; }
        takes += `${if takes == "" { "" } else { "; " }}${r.name} ${parts}`;
    }
    #{ latch: true, notable: true, item: true, items: here + beside, reach: 1.5, listed: here.len() + beside.len() > 0,
       about: `Build a structure where you stand (${list(here)}), or a ${or_list(beside)} on the tile beside you that you point at (target {"at": [x, y]}; a bridge goes on water). There is no repairing or mending of anything: a structure stands until it is gone.`,
       takes: `its materials from your pack (${takes}) and knowing its technique`,
       gives: `the structure here: a campfire warms within ${l.fire_warmth} tiles at night, a shelter or house within ${l.shelter_warmth} and makes sleep restful, a storage keeps items (food spoils slower), a trap catches game over time (take the meat from it), a bridge makes the water tile beside you a way across` }
}
fn pave_spec() { #{ about: "Lay road on the tile you stand on. Walking on road is faster: worth it on ways walked often.", takes: cost_text("road"), gives: "road under you" } }
fn open_spec() { #{ target: true, reach: 1.8, about: "Open a gate. Only members of the gate's community may; anyone else must ask one of them.", takes: "a gate in reach, belonging to your community", gives: "the gate open: anyone may pass" } }
fn close_spec() { #{ target: true, reach: 1.8, about: "Close a gate: closed, it blocks the way like a wall. Only members of its community may.", takes: "a gate in reach, belonging to your community", gives: "the gate shut" } }
fn craft_spec() {
    let made = [];
    let parts = "";
    for r in way_recipes("craft") {
        let p = gives_of(r);
        made.push(p);
        let n = if r.makes == () { 1 } else { r.makes };
        parts += `${if parts == "" { "" } else { "; " }}${p} ${takes_text(#{ r: r, input: () })}${if n > 1 { ` for ${n}` } else { "" }}`;
    }
    #{ latch: true, notable: true, item: true, items: made, listed: made.len() > 0,
       about: "Make a tool, weapon or garment from materials in your pack. Each needs its technique. Structures are built (build); nothing is repaired.",
       takes: `its materials from your pack (${parts}) and knowing how`,
       gives: "the item in your pack: a spear hits harder, a cloak keeps the night cold off, a torch lights the night, an axe or pick gathers faster, a net catches two fish at a time, a basket carries 20 more, a bow shoots arrows, a salve helps tending, armor softens blows" }
}

fn give_spec() {
    #{ latch: true, notable: true, target: true, item: true, args: ["qty"], reach: 1.8, talk: true,
       about: "Hand items from your pack to someone beside you. Nothing is asked in return; for an exchange now, offer. It is also how you pay what you agreed to or what is demanded of you: the world counts it.",
       takes: "the items from your pack, room in their pack", gives: "the items in their pack" }
}
fn store_spec() {
    #{ latch: true, notable: true, target: true, item: true, args: ["qty"], reach: 1.5,
       about: "Put items from your pack into a storage beside you. Storing into someone's household store is how goods are delivered to them while they are away.",
       takes: `the items from your pack, a storage in reach with room (${stores_text()})`, gives: "the items in the storage" }
}
fn take_spec() {
    #{ latch: true, notable: true, target: true, item: true, args: ["qty"], reach: 1.5,
       about: "Take items from a storage, remains or a trap beside you. From another household's store, unless you are their guest or of their community, it is theft: its owner and anyone watching see it.",
       takes: "items in a storage, remains or a trap in reach, room in your pack", gives: "the items in your pack" }
}
fn feed_spec() {
    #{ latch: true, notable: true, target: true, item: true, items: ["fuel"] + fuels(), args: ["qty"], reach: 1.5, listed: having("structures", "burns").len() > 0,
       about: "Put fuel from your pack on a fire beside you that burns it (a hearth, an oven, a furnace): it burns only while it has fuel, and goes out when the fuel is spent. Feeding an out fire lights it again, which takes knowing fire. A campfire needs no feeding. Item \"fuel\" puts on the first fuel you carry.",
       takes: "fuel from your pack (anything that fire burns), a fire in reach with room for it", gives: "the fire burning longer, or lit again" }
}
fn make_spec() {
    #{ latch: true, notable: true, target: true, item: true, items: products_of("make"), reach: 1.5, listed: products_of("make").len() > 0,
       about: "Make goods from what you carry at the place they are made (target it: a furnace, an oven, a fire...), by the world's recipes: some need the fire there burning and use some of its fuel, some a technique. Tools and garments are crafted (craft); structures are built (build).",
       takes: "the recipe's goods from your pack, its workplace in reach (lit, with fuel, when it needs heat)", gives: "the goods made, in your pack" }
}
fn drop_spec() { #{ item: true, args: ["qty"], about: "Set items down where you stand and leave them, e.g. to free your pack. What is dropped is kept for no one.", takes: "the items from your pack", gives: "room in your pack; the items are left behind" } }

fn attack_spec() {
    #{ loudness: 2.0, notable: true, target: true, reach: 1.4,
       about: "Strike a creature beside you. Every blow does its full damage and whoever reaches 0 health dies; there is no holding back. To frighten someone without harm, threaten. Killing game yields meat and hide.",
       takes: `a creature in reach, ${cost_words("attack")}`, args: ["run"],
       gives: "a blow (harder with a spear, strength and practice); a creature killed leaves remains with meat and hide to take" }
}
fn strike_spec() {
    #{ loudness: 2.0, target: true, reach: 1.6,
       about: "A quick blow at a creature in reach, after a short windup they can see. It does its full damage like any blow; 0 health is death.",
       takes: `a creature within reach, ${cost_words("strike")}; ready again ${combat_cooldown("strike")} ms after you start`,
       gives: "a quick blow (harder with a spear, strength and practice); out of reach by then, it misses; a raised guard in front of them takes most of it" }
}
fn bowshot_spec() {
    #{ loudness: 2.0, target: true, reach: 22.0,
       about: "Loose an arrow toward a creature or a point (target {\"at\": [x, y]}): it flies straight and hits the first creature in its path, whoever that is.",
       takes: `a bow and 1 arrow, ${cost_words("bowshot")}, a creature or a point to aim at (up to 22 tiles)`,
       gives: "a hit at range (softened by armor); the arrow is spent" }
}
fn firebolt_spec() {
    #{ loudness: 2.0, target: true, reach: 16.0,
       about: "Hurl a bolt of fire toward a creature or a point: it burns the first creature it meets, hard. Needs the fire_bolt technique.",
       takes: `knowing fire_bolt, ${cost_words("firebolt")}, a creature or a point to aim at (up to 16 tiles); ready again after ${combat_cooldown("firebolt") / 1000} s`,
       gives: "a bolt of fire that burns the first creature it meets" }
}
fn throw_spec() { #{ loudness: 2.0, target: true, reach: 7.0, about: "Throw your spear at a creature up to 7 tiles away. The spear is gone afterwards.", takes: `your spear, ${cost_words("throw")}`, gives: "a hard hit at range" } }
fn shoot_spec() { #{ loudness: 2.0, target: true, reach: 9.0, about: "Shoot an arrow from your bow at a creature up to 9 tiles away.", takes: `a bow and 1 arrow, a creature within 9 tiles, ${cost_words("shoot")}`, gives: "a hit at range (softened by armor); the arrow is spent" } }
fn threaten_spec() {
    #{ notable: true, target: true, reach: 3.0,
       about: "Menace a creature within a few tiles for 2 s, weapon raised. No harm is done, but they and anyone watching see it: a way to make a warning or a demand felt without a blow.",
       takes: `a creature within a few tiles, 2 seconds, ${cost_words("threaten")}`, args: ["run"], gives: "no harm: they see you menacing them, and so does anyone watching" }
}
fn seize_spec() {
    #{ target: true, item: true, args: ["qty"], reach: 1.8,
       about: "Take items from a person's pack against their will: only from someone who has yielded to you or is badly hurt. Everyone who sees it knows it was taken by force.",
       takes: "a person in reach who has yielded to force or is badly hurt, the items in their pack", gives: "the items in your pack; they and anyone watching see you take them" }
}
fn yield_spec() {
    #{ notable: true, reach: 12.0,
       about: "Give in: guard down, hands up (target: whom you yield to; without one, whoever last hurt you). It says you surrender; it does not stop blows by itself.",
       takes: "a second",
       gives: `for ${(yield_ms("person") / 1000.0).to_int()} seconds you do not strike back. Blows still land on you, but whoever strikes you meanwhile is seen striking someone who gave in` }
}
fn dodge_spec() { #{ about: "Dash out of the way (away from what is coming, or toward a point you aim at); a blow or missile landing while you dash misses. For fights, not travel.", takes: cost_words("dodge"), gives: "a quick dash of a few tiles" } }
fn jump_spec() { #{ about: "Jump: a short hop the way you move or face. It does not clear walls, fences or water, and blows still land while you are in the air (it is not a dodge).", takes: `${cost_words("jump")}; ready again after ${combat_cooldown("jump") / 1000.0} s`, gives: "you a hop of a tile or two along" } }
fn block_spec() { #{ args: ["qty"], about: "Raise your guard toward what threatens you (or a point you aim at) for a moment (qty: ms to hold it). Blows from the front do a quarter of their damage; from behind it does not help.", takes: `${cost_words("block")}, and ${short(law("stamina_guard"))} ${pool_word("stamina")} a second while you hold it (it drops when you run out), holding still`, gives: "a guard in front of you" } }
fn heal_spec() {
    #{ reach: 8.0,
       about: "Close wounds at once with your hands, your own or an ally's in sight within 8 tiles, even in a fight. Needs the wound_tending technique. It heals bodies only: it does not mend tools, hinges, nets or anything else.",
       takes: `knowing wound_tending, ${cost_words("heal")}, yourself or a hurt ally in sight within 8 tiles; ready again after ${combat_cooldown("heal") / 1000} s`,
       gives: "their wounds closed at once" }
}
fn tend_spec() {
    #{ target: true, reach: 1.5,
       about: "Tend someone's wounds by hand (a person beside you, or \"self\"): slow, and not while they are fighting. Anyone can tend; a salve helps if you know medicine. heal is the quick way, for those who know wound_tending.",
       takes: "a hurt person in reach who is not fighting, a little energy (and a salve, if you know medicine)", gives: "their wounds healed some (far more with a salve)" }
}

fn follow_spec() {
    let l = laws();
    #{ moment: true, target: true, reach: 2.0, args: ["distance", "run", "qty"],
       about: `Walk alongside a creature for a while, keeping up as it moves: to go somewhere together or keep watch on someone. distance: how near to keep, in metres (default 2); qty: seconds (default ${short(l.follow_s)}). ${intent_pace()} It does not make them follow you.`,
       takes: intent_sight(), gives: "you beside them as they go" }
}
// Movement intents (keep_distance, close_in, circle, back_off, and follow above): ways to move
// relative to a creature one perceives, re-aimed at it at every steering step, under the same
// steering, speeds, breath and facing as a player's keys (`living_rules::steer`). They are moves,
// not tactics: when to use one is the mover's own choice.
fn intent_pace() {
    let m = motion(#{ actor: #{ kind: "person", stage: "adult" }, night: false });
    `It moves you at your walk (a grown person ${short(walk_of("person"))} m/s), or with run: true at ${short(m.run)} times your walk while your breath lasts, then at a walk until you have breath again: the speeds your own legs give anyone who walks or runs.`
}
fn intent_sight() {
    let l = laws();
    `a creature in sight (or smelled); out of sight, you go by where you last saw it, and stop (lost sight of them) once it has been out of sight for ${short(l.lost_after_s)} s`
}
fn keep_distance_spec() {
    let l = laws();
    #{ moment: true, target: true, target_class: "creature", args: ["min", "max", "run", "qty", "apart"],
       about: `Stay between min and max metres from a creature as it moves: step back when it comes nearer than min, go toward it when it is farther than max, stand facing it in between (either edge alone is fine: min only keeps it at least that far, max only keeps within it; with neither, the distance you are at when you start, a metre either way). qty: seconds to keep at it (default ${short(l.follow_s)}). apart: keep that many metres (1 to 12) from others of your own kind that you see while you do it, moving away from any nearer (none by default). ${intent_pace()} Backed against something with nowhere to go, it ends: cornered.`,
       takes: intent_sight(), gives: "you between min and max metres from it, facing it" }
}
fn close_in_spec() {
    #{ target: true, target_class: "creature", args: ["distance", "run", "apart"],
       about: `Go toward a creature until you are within distance metres of it (default 1), heading for where it is as it moves, and stop facing it. apart: keep that many metres (1 to 12) from others of your own kind that you see while you do it, moving away from any nearer (none by default). ${intent_pace()} To do something to it when you get there, do that instead: an act aimed at someone walks into reach by itself.`,
       takes: intent_sight(), gives: "you within that distance of it" }
}
fn circle_spec() {
    let l = laws();
    #{ moment: true, target: true, target_class: "creature", args: ["radius", "side", "run", "qty", "apart"],
       about: `Go round a creature at radius metres (default: as far as you are when you start), to your left or right as you face it (side: "left" or "right", default left), keeping it in view as it moves. qty: seconds to keep going round (default ${short(l.follow_s)}). apart: keep that many metres (1 to 12) from others of your own kind that you see while you do it, moving away from any nearer (none by default). ${intent_pace()} Walking round, you face at most ${short(l.look_walk_deg)} degrees off your way, as anyone does.`,
       takes: intent_sight(), gives: "you going round it at that distance" }
}
fn back_off_spec() {
    #{ target: true, args: ["distance", "run"],
       about: `Step back from a creature or a place until you are distance metres from it (default 4), facing it as far as you can while you go, and stop facing it. From a creature that moves, it backs away from where it is now. ${intent_pace()} Not running away (flee): it ends at that distance. With nowhere to go, it ends: cornered.`,
       takes: "something in sight to back away from; breath if you run", gives: "you that far from it, facing it" }
}
fn flee_spec() { #{ reflex: true, moment: true, target: true, args: ["run"], about: "Run away from a creature or place until you are clear of it. It runs while your breath lasts (run: false to slip away at a quick walk instead).", takes: "something to run from; breath while you run", gives: "distance between you and it" } }

fn offer_spec() {
    #{ target: true, item: true, args: ["qty", "want", "want_qty"], reach: 3.0, talk: true,
       about: "Propose a swap now to a person beside you: item × qty you give for want × want_qty you ask. If they accept, both sides change hands at once. For goods in hand; for work, or for something delivered later, offer_terms.",
       takes: "the goods in your pack when they accept", gives: "their goods in your pack, if they accept" }
}
fn accept_spec() {
    #{ target: true, args: ["offer", "record"], reach: 3.0, talk: true,
       about: "Accept what a person beside you proposed to you: their terms (offer_terms: it becomes an agreement the world keeps count of; you then owe what they asked of you, and they owe what they offered you), or their swap (both sides change hands at once, if both still have the goods). offer: the id of the trade offer, or record: the id of the proposal, you are accepting; with one, exactly that is accepted, or refused if it no longer stands as it was. Without, their terms come first, then their swap.",
       takes: "a standing proposal from them to you", gives: "the swap done, or the agreement made" }
}
fn decline_spec() {
    #{ target: true, args: ["offer", "record", "bond"], reach: 3.0, talk: true,
       about: "Say no to what a person beside you proposed to you — their swap (offer), their terms (offer_terms), or their offer to start a family (conceive) — or withdraw your own family offer to them. It ends that offer, and the other person is told. offer, record or bond: the id of the one you end; without, their terms first, then their swap, then their family offer, then your own family offer to them. Not answering lets an offer run out; declining says so now.",
       takes: "a standing proposal between you and them", gives: "it ended; the other person is told" }
}
fn offer_terms_spec() {
    #{ target: true, item: true, items: ["lodging"], args: ["qty", "want", "want_qty", "text"], reach: 3.0, talk: true,
       about: `Propose an agreement to a person beside you, kept over time. item × qty is what YOU will deliver to them; want × want_qty is what THEY will deliver to you. To be given a bed for your goods or work, put what you will bring in item and "lodging" in want; put "lodging" in item only if you have a house and will take them in. text: the terms in your words ("stack it at my store"). A delivery is handing it to them or storing it in their household's store; "lodging" is delivered by taking the guest in (host). It falls due at the first dusk at least ${agreement_min_h(0).to_int()} hours after they accept; the world keeps count and tells you both when it is kept, or broken or lapsed then. For a swap of goods in hand now, offer.`,
       takes: "a person beside you who accepts", gives: "an agreement both of you are told the outcome of" }
}
fn demand_spec() {
    #{ target: true, item: true, args: ["qty", "text"], reach: 6.0, talk: true,
       about: "Demand items of a person near you: a toll, a due, rent or a debt (text: why, in your words). They are told and may give them to you; refusing is simply not paying, and the world tells you when they have paid or have not, after a while. What you do then is up to you: a demand takes nothing by itself.",
       takes: "a person near you", gives: "your demand, which they may pay" }
}
fn found_spec() { #{ args: ["text"], about: "Found a community with its home where you stand (text: its name); you become its first member.", takes: "a name, not being in a community", gives: "a new community of one" } }
fn join_spec() { #{ target: true, reach: 3.0, about: "Ask a member of a community to let you join it; a member must welcome you.", takes: "a member beside you", gives: "your request, which they may answer" } }
fn welcome_spec() { #{ target: true, reach: 3.0, talk: true, about: "Welcome into your community a person who asked to join it.", takes: "a person beside you who asked to join", gives: "they are a member" } }
fn leave_spec() { #{ about: "Leave your community.", takes: "", gives: "you belong to no community" } }
fn host_spec() {
    #{ target: true, reach: 3.0, talk: true,
       about: "Take a person in as your household's guest until morning: a bed in your house and food from its store. Needs a house at your home door.",
       takes: "a person beside you, and a house of your household's (at your home door), 2 s",
       gives: "they are your guest until 7 in the morning: they know where your house is (their place \"lodging\"), may sleep there, and may take from your household's store" }
}

fn conceive_spec() { #{ notable: true, target: true, reach: 2.0, talk: true, about: `Start a family with a willing adult partner: it happens when both of you choose it toward each other within 2 minutes, while fed${conceive_more()}.`, takes: `a willing adult partner choosing it too, both fed${conceive_more()}`, gives: "a child in time" } }
fn teach_spec() { #{ latch: true, target: true, item: "technique", reach: 2.0, talk: true, about: "Teach a technique you know to a person beside you. It takes a while and both must stay close; afterwards they know it and you still do.", takes: "a technique you know, a person beside you staying close for a while", gives: "they know it too" } }
fn experiment_spec() { #{ latch: true, item: "material", about: "Tinker with a material from your pack hoping to work out a new technique. It uses up the material and often fails; learning from someone who knows is surer.", takes: "1 of the material", gives: "sometimes a new technique" } }
fn write_spec() { #{ latch: true, item: true, items: ["tablet", "sign"], args: ["text", "topic"], about: "Write on a tablet you keep or a sign you leave here (text: your words; topic: a technique you know, so that readers can learn it). Needs writing.", takes: "1 wood, knowing writing", gives: "a tablet you keep or a sign left here, with your words" } }
fn read_spec() { #{ latch: true, reach: 1.5, about: "Read a tablet you carry, or a sign beside you (target {\"nearest\": \"sign\"}). Needs writing.", takes: "a tablet you carry or a sign here, knowing writing", gives: "its words; a tablet describing a technique can teach it" } }
fn plant_spec() { #{ latch: true, about: "Plant 2 berries where you stand to grow a new berry bush. Needs planting.", takes: "2 berries, open grass or dirt outside winter, knowing planting", gives: "a new berry bush in time" } }
fn signal_spec() { #{ moving: true, item: "signal name", about: "Make one of your species' signals; others nearby hear it.", takes: "a moment", gives: "your call, heard by those nearby" } }
fn rework_spec() {
    #{ item: "a routine's name, or \"top level\"", args: ["graph", "retire"],
       about: "Sit and rework one of your ways (graph: the new version, or retire: true to drop it). It takes a while, and the old way must have been lived with first.",
       takes: "a while sitting still; an old way must have been tried about 4 times, failed twice or kept 15 minutes (the top level: about two days)",
       gives: "that way replaced by your new version (or dropped); how it goes starts counting afresh" }
}

fn wave_spec() { #{ target: true, on_the_move: true, reach: 12.0, about: "Wave to someone you can see: a greeting, a farewell or an answer to one. They see it and may answer.", takes: "someone in sight within 12 tiles, 1.2 s", gives: "they see you wave at them" } }
fn nod_spec() { #{ target: true, on_the_move: true, reach: 6.0, about: "Nod to someone near you: a quiet greeting or a yes. They see it and may answer.", takes: "someone within 6 tiles, 0.7 s", gives: "they see you nod at them" } }
fn appraise_spec() { #{ target: true, target_class: "creature", reach: 6.0, about: "Look someone (a person or an animal) over closely: for a while you see exactly how hurt they are.", takes: "someone within 6 tiles, 1.5 s", gives: "for 20 s you see exactly how hurt they are" } }
fn face_spec() { #{ target: true, reach: 15.0, about: "Turn where you stand to face someone or something you can see (a person coming up to you or speaking, a fight, a sound).", takes: "something or someone in sight", gives: "you turn to face it" } }
fn step_aside_spec() { #{ target: true, reach: 3.0, about: "Step a pace aside to let someone coming toward you pass, in a narrow street or a doorway.", takes: "someone coming at you where there is little room", gives: "a pace to the side, out of their way" } }
fn keep_spec() { #{ about: "Keep your post a while (a stall, a workshop, a gate, a door): stand at it and attend to whoever comes by.", takes: "10 seconds at your post", gives: "you are seen at work there" } }
fn play_spec() { #{ about: "Play a little while where you are (run about, skip, make up a game).", takes: "4 seconds, not a baby", gives: "a little fun; tires a little" } }

// ---- gestures and town life (docs/TOWN_LIFE.md) ---------------------------------------
// What one is told when moving broke off something one was doing before it was done (a skill
// without `on_the_move`, for every controller): the act by its noun.
fn moved_off(skill) {
    let noun = switch skill { "appraise" => "look", "step_aside" => "step aside", _ => { let n = skill; n.replace("_", " "); n } };
    `the ${noun} stopped: you moved off before it was done`
}
// A gesture is seen, not heard: its target must be in sight within the gesture's reach.
// `hail` lets the one it is made at see that it was made at them (they may answer).
fn gesture_check(a, reach) {
    if a.target.class != "creature" || !a.target.alive { return "no one there"; }
    if a.target.id == a.actor.id { return "not to yourself"; }
    if a.actor.stage == "infant" { return "too small"; }
    if a.actor.activity == "sleep" { return "you are asleep"; }
    if a.target.dist > reach { return "too far for them to see it"; }
    ""
}
fn wave_check(a) { gesture_check(a, 12.0) }
fn wave_duration(a) { 1200 }
fn wave_done(a) { [#{ op: "hail" }] }
// Appraising: looking someone over closely shows exactly how hurt they are, for a while.
fn appraise_check(a) {
    if a.target.class != "creature" || !a.target.alive { return "no one there"; }
    if a.target.id == a.actor.id { return "you know how you feel"; }
    if a.actor.activity == "sleep" { return "you are asleep"; }
    if a.target.dist > 6.0 { return "too far to look them over"; }
    ""
}
fn appraise_duration(a) { 1500 }
fn appraise_done(a) { [#{ op: "reveal", what: "health", secs: 20.0 }] }
fn nod_check(a) { gesture_check(a, 6.0) }
fn nod_duration(a) { 700 }
fn nod_done(a) { [#{ op: "hail" }] }
// Turning where one stands to face what one sees (already facing it within the `face_slack`
// law, the engine refuses it before asking: there is nothing to do).
fn face_check(a) {
    if a.target.class == "none" { return "nothing to face"; }
    if a.target.class == "creature" && a.target.id == a.actor.id { return "not yourself"; }
    ""
}
fn face_duration(a) { 600 }
fn face_done(a) { [] }
// Making way: a pace aside for someone coming at you where there is little room to pass.
fn step_aside_check(a) {
    if a.target.class != "creature" || a.target.id == a.actor.id { return "no one to make way for"; }
    if a.target.closing < 0.5 { return "no one is coming your way"; }
    if a.actor.room > 19 { return "there is room enough to pass"; }
    ""
}
fn step_aside_dist(kind) { 1.2 }
// Keeping one's post: standing at a stall, a workshop or a gate, attending to who comes.
fn keep_check(a) { if young(a) { return "too young to keep a post"; } if a.actor.activity == "sleep" { return "you are asleep"; } "" }
fn keep_duration(a) { 10000 }
fn keep_done(a) { [#{ op: "vitals", energy: -0.3 }] }
fn play_check(a) { if a.actor.stage == "infant" { return "too small to play"; } "" }
fn play_duration(a) { 4000 }
fn play_done(a) { [#{ op: "vitals", energy: -0.5 }] }

// What others see of a skill: `<skill>_shows()`, read once when the script is installed.
// Every skill with one gets an `act_card` and a presentation code (its place in name order),
// and while it is performed a `doing` row anyone in view can see. Traits:
//   look    how it looks (clients draw a skill they know by name, any other by its look)
//   faces   the body turns where it stands to face the skill's target when it starts
//   turn    turning is all it does: facing its target already (`face_slack`), it is refused
//           before its rules are asked
//   aside   a short walk to the side of the creature it targets (`<skill>_dist(kind)`), only
//           while that creature is coming toward the actor
//   record  each use is kept in `skill_use`, from intention to outcome, like a combat move
fn wave_shows() { #{ look: "gesture", faces: true, record: true } }
fn nod_shows() { #{ look: "gesture", faces: true, record: true } }
fn appraise_shows() { #{ look: "gesture", faces: true, record: true } }
fn face_shows() { #{ look: "turn", faces: true, turn: true, record: true } }
fn step_aside_shows() { #{ look: "step", aside: true, record: true } }
fn play_shows() { #{ look: "play" } }
fn keep_shows() { #{ look: "work" } }
fn gather_shows() { #{ look: "work" } }
fn plant_shows() { #{ look: "work" } }
fn cook_shows() { #{ look: "work" } }
fn store_shows() { #{ look: "work" } }
fn take_shows() { #{ look: "work" } }
fn craft_shows() { #{ look: "work" } }
// Working at a workplace and feeding a fire: `doing.x/y` is the fire or workplace.
fn make_shows() { #{ look: "work" } }
fn feed_shows() { #{ look: "work" } }
fn read_shows() { #{ look: "work" } }
fn tend_shows() { #{ look: "work" } }
fn eat_shows() { #{ look: "eat" } }
// Grazing looks like eating to a client that does not know it by name.
fn graze_shows() { #{ look: "eat" } }
fn sleep_shows() { #{ look: "sleep" } }
fn rest_shows() { #{ look: "rest" } }

// ---- laws: what each is, for minds (read once when the script compiles) --------------------
// Every law the engine asks is declared by a `<name>_law()`: `about` says what it is for a mind
// (the minds' world text is built from these, so it follows the rules), `cadence` how often
// the engine runs it, `topic` the section of the world text it belongs to, and `covers` the
// functions it declares besides its own name. A law with no function of its own states a rule
// the engine keeps (the calendar, death). Numbers in the texts come from the laws themselves.

// The sections of the minds' world text, in order: [topic, heading]. `seasons` and `life` are
// the world's own (its calendar and its people's life table) and come from the seed.
fn world_topics() {
    [["time", ""], ["senses", "SENSES"], ["speech", "SPEAKING"], ["moving", "MOVING"], ["seasons", "SEASONS"], ["body", "BODY"], ["know_how", "KNOW-HOW"],
     ["food", "FOOD"], ["making", "MAKING"], ["settlements", "SETTLEMENTS"], ["life", "LIFE"], ["combat", "COMBAT"], ["force", "FORCE"],
     ["communities", "COMMUNITIES"], ["purpose", "TIME"], ["others", "OTHERS"]]
}

// A person in a state, as the needs law reads one (for descriptions).
fn person_now(act, night) { #{ actor: #{ kind: "person", stage: "adult", activity: act, near_fire: false, near_shelter: false, inv: #{} }, night: night, season: "summer", raining: false } }

// When night falls and ends (hours of the day) and how long dusk and dawn take (game hours;
// 0: the light turns at once). The shipped day turns at once at 06:00 and 20:00.
fn night_hours() { #{ dusk: 20.0, dawn: 6.0, twilight: 0.0 } }
// 0 to 1 along a smooth step.
fn ease(x) { let t = if x < 0.0 { 0.0 } else if x > 1.0 { 1.0 } else { x }; t * t * (3.0 - 2.0 * t) }
// How light it is at an hour of the day (0..24): 0 is night, 1 full day; night is less than half
// light. With a twilight the light eases over it, half at dusk and at dawn. The engine reads it
// once per game minute of the day and keeps it (rules/src/script.rs `Scripts::daylight`), so it
// costs nothing per tick. Cold (`a.night`), sight (`light_of`; a floor may read `a.daylight`) and
// sleepiness (the graphs' `night` weight, the darkness) follow it.
fn daylight(hour) {
    let n = night_hours();
    if n.twilight <= 0.0 { return if hour >= n.dawn && hour < n.dusk { 1.0 } else { 0.0 }; }
    let half = n.twilight / 2.0;
    if hour < (n.dawn + n.dusk) / 2.0 { ease((hour - n.dawn + half) / n.twilight) } else { 1.0 - ease((hour - n.dusk + half) / n.twilight) }
}

// An hour of the day as "06:00".
fn clock_text(h) { let m = (h * 60.0).round().to_int(); let hh = m / 60; let mm = m % 60; (if hh < 10 { "0" } else { "" }) + `${hh}:` + (if mm < 10 { "0" } else { "" }) + `${mm}` }
fn calendar_law() {
    let n = night_hours();
    let dusk = if n.twilight > 0.0 { ` Dusk and dawn each take about ${short(n.twilight)} hour${if n.twilight == 1.0 { "" } else { "s" }}: the light goes and comes slowly.` } else { "" };
    #{ cadence: "hot", topic: "time", covers: ["daylight", "night_hours"], about: `One day lasts ${short(day_minutes())} real minutes; night is ${clock_text(n.dusk)}-${clock_text(n.dawn)}.${dusk}` }
}

// The need rates of a grown person awake by day (for descriptions); () when the rates law
// cannot say (a world's own rates, or rates given finished).
fn rates_awake() {
    try { let r = rates(person_now("", false)); if r.starving_at != () { return r; } } catch { }
    ()
}

// ---- the body's meters and statuses (players' screens and minds' words alike) ----------------
// `meters()`: the bars a body has, each naming fields of its `my_vitals` row: `value`, and `max`
// a field or a number; `shown: false` keeps a meter off the screen while it still bounds its
// value and feeds the statuses. A world that adds a vital adds its column and a row here.
// Breath is a bar under health, always; focus a bar under the world's word for it, always too
// (the owner, play-test 6: "why not always visible ?"); tiredness (`energy`) is no bar: its statuses are pills (docs/STAMINA.md).
fn meters() {
    let w = pool_word("focus");
    [
        #{ name: "health", value: "hp", max: "max_hp", order: 0 },
        #{ name: "stamina", value: "stamina", max: "stamina_max", order: 1 },
        #{ name: "focus", value: "focus", max: "focus_max", order: 2, label: w.sub_string(0, 1).to_upper() + w.sub_string(1) },
        #{ name: "energy", value: "energy", max: 100.0, order: 3, shown: false },
        #{ name: "hunger", value: "hunger", max: 100.0, order: 4, shown: false },
    ]
}

// How a body is: one set of thresholds for the players' screens, the minds' words about their
// bodies and their bodily alarms. `a` is the body, not a skill's context: each my_vitals field by
// name as it stands now (a rate moved along it; whole numbers), `hurt_ago_s` (-1: never hurt; at
// most 120), `share` (each meter over its max: `a.share.health`), `kind`, `stage` and `night`.
// Each status is `#{ name, tone, text }` (tone: good, warn, bad or plain; text for a screen), with
// `meter` (the meter it speaks of), `felt` (a mind's words) and an alarm told once each time it
// begins: `alarm`, `salience`, `think` (always, no_food or never: whether it makes the mind think)
// and `routine` (the want whose routine is quoted when it does).
fn hunger_status(h) {
    if h >= 97.0 {
        #{ name: "starving", tone: "bad", text: "Starving", meter: "hunger", felt: "starving, your body wasting away",
           alarm: "You are starving: your body is wasting away.", salience: 0.8, think: "always", routine: "food" }
    } else if h >= 80.0 {
        #{ name: "very_hungry", tone: "warn", text: "Very hungry", meter: "hunger", felt: "very hungry",
           alarm: "You are very hungry.", salience: 0.5, think: "no_food" }
    } else if h > 55.0 { #{ name: "hungry", tone: "warn", text: "Hungry", meter: "hunger", felt: "hungry" } }
    else if h > 40.0 { #{ name: "peckish", tone: "plain", text: "Peckish", meter: "hunger", felt: "beginning to feel hungry" } }
    else if h <= 15.0 { #{ name: "fed", tone: "good", text: "Well fed", meter: "hunger", felt: "well fed" } }
    else { #{ name: "not_hungry", tone: "plain", text: "Not hungry", meter: "hunger", felt: "not hungry" } }
}
fn energy_status(e) {
    if e <= 0.0 {
        #{ name: "spent", tone: "bad", text: "Spent", meter: "energy", felt: "utterly spent", alarm: "You are exhausted.", salience: 0.4 }
    } else if e < 12.0 {
        #{ name: "exhausted", tone: "bad", text: "Exhausted", meter: "energy", felt: "exhausted", alarm: "You are exhausted.", salience: 0.4 }
    } else if e < 30.0 { #{ name: "tired", tone: "warn", text: "Tired", meter: "energy", felt: "tired" } }
    else if e < 50.0 { #{ name: "a_little_tired", tone: "plain", text: "A little tired", meter: "energy", felt: "a little tired" } }
    else if e >= 85.0 { #{ name: "well_rested", tone: "good", text: "Well rested", meter: "energy", felt: "well rested" } }
    else { #{ name: "rested", tone: "plain", text: "Rested", meter: "energy", felt: "rested" } }
}
// By the share of full health.
fn health_status(f) {
    if f < 0.15 {
        #{ name: "barely_alive", tone: "bad", text: "Barely alive", meter: "health", felt: "barely alive", alarm: "You are badly hurt.", salience: 0.7, think: "always" }
    } else if f < 0.35 {
        #{ name: "badly_hurt", tone: "bad", text: "Badly hurt", meter: "health", felt: "badly wounded", alarm: "You are badly hurt.", salience: 0.7, think: "always" }
    } else if f < 0.6 { #{ name: "hurt", tone: "warn", text: "Hurt", meter: "health", felt: "hurt" } }
    else if f < 0.9 { #{ name: "a_little_hurt", tone: "plain", text: "A little hurt", meter: "health", felt: "a little hurt" } }
    else { #{ name: "unhurt", tone: "plain", text: "Unhurt", meter: "health", felt: "unhurt" } }
}
// The parts of how a body is, in order; each kept on what it reads, `status_of` their join
// (docs/STATUS_PARTS.md).
fn status_parts() { ["hunger_part", "energy_part", "health_part", "cold_part", "combat_part", "breath_part", "slowed_part", "mending_part"] }
fn hunger_part(a) { if a.hunger != () { [hunger_status(a.hunger)] } else { [] } }
fn energy_part(a) { if a.energy != () { [energy_status(a.energy)] } else { [] } }
fn health_part(a) { let f = a.share.health; if f != () { [health_status(f)] } else { [] } }
// Losing health in the night air without starving: the cold (an alarm the mind acts on).
fn cold_part(a) {
    let falling = if a.hp_rate == () { 0.0 } else { a.hp_rate };
    if a.night && a.kind == "person" && falling < 0.0 && a.hunger != () && a.hunger < 100.0 {
        [#{ name: "freezing", tone: "bad", text: "Freezing", alarm: "You are freezing in the night air; you need a fire or shelter.", salience: 0.6, think: "always" }]
    } else { [] }
}
fn combat_part(a) { if a.hurt_ago_s != () && a.hurt_ago_s >= 0.0 && a.hurt_ago_s < 15.0 { [#{ name: "in_combat", tone: "bad", text: "In combat" }] } else { [] } }
// Breath: short of it after a run or in a fight (the refusal's words); slowed, and why.
fn breath_part(a) { if a.stamina != () && a.stamina < 20.0 { [#{ name: "out_of_breath", tone: "warn", text: "Out of breath", meter: "stamina", felt: "out of breath" }] } else { [] } }
fn slowed_part(a) {
    if a.energy != () && slow_words(a.kind, a.energy) != "" { [#{ name: "slowed", tone: "warn", text: "Walking slower", meter: "energy", felt: "walking slower" }] } else { [] }
}
fn mending_part(a) {
    let falling = if a.hp_rate == () { 0.0 } else { a.hp_rate };
    let f = a.share.health;
    if falling < -0.01 { [#{ name: "wasting", tone: "bad", text: "Wasting", felt: "you are growing weaker" }] }
    else if falling > 0.01 && f != () && f < 0.99 { [#{ name: "recovering", tone: "good", text: "Recovering", felt: "your wounds are mending" }] }
    else { [] }
}
fn status_of(a) {
    hunger_part(a) + energy_part(a) + health_part(a) + cold_part(a) + combat_part(a) + breath_part(a) + slowed_part(a) + mending_part(a)
}

// A rate of the rates law in real minutes, as the engine turns it (`per`: a game hour or a minute).
fn per_real_minute(r, x) { if r.per == "hour" { x * 60000.0 / hour_ms() } else { x } }

fn needs_law() {
    let awake = rates_awake();
    let l = laws();
    let rise = if awake == () { "hunger rises over time (100 = starving, which drains health); energy falls" } else { `hunger rises ~${short(per_real_minute(awake, awake.hunger))}/min (${short(awake.starving_at)} = starving, which drains health); energy falls ~${short(-per_real_minute(awake, awake.energy))}/min` };
    #{ cadence: "event", topic: "body", covers: ["rates", "body_state", "freezing", "meters", "status_of", "status_parts"],
       about: `${rise} awake and recovers while sleeping (faster within ${short(l.shelter_warmth)} m of a shelter or house). At night, people farther than ${short(l.fire_warmth)} m from a campfire and ${short(l.shelter_warmth)} m from a shelter or house, and without a warm cloak, are cold: it tires them, and on winter nights or in the rain it also costs health. Health recovers slowly when fed and rested. Death is permanent.` }
}

// Every technique of the world's know-how table, with its `brief` where it has one.
fn know_how_text() {
    let parts = [];
    for n in names_of("know_how") {
        let b = entry_of("know_how", n).brief;
        parts.push(if b == () || b == "" { n } else { `${n} (${b})` });
    }
    let out = "";
    for p in parts { out += if out == "" { p } else { `, ${p}` }; }
    out
}
fn know_how_law() {
    #{ cadence: "event", topic: "know_how",
       about: `you can only do techniques you know: ${know_how_text()}. Others may know what you don't: ask them to teach you (teach takes time beside each other), read what someone wrote, or experiment with materials to work something out yourself. What only one person knows dies with them unless they teach it or write it down.` }
}

// What counts for less (or more) than one thing in a pack, from the items' `carry`: " (an arrow
// counts as 0.1, a mark 0.1)". (`a_kind`: "a" or "an" before a name.)
fn carry_text() {
    let parts = [];
    for i in having("items", "carry") {
        let c = carry_of(i);
        if c != 1.0 { parts.push(if parts.is_empty() { `${a_kind(i)} counts as ${short(c)}` } else { `${a_kind(i)} ${short(c)}` }); }
    }
    if parts.is_empty() { "" } else { ` (${list(parts)})` }
}
fn food_law() {
    #{ cadence: "compile", topic: "food", covers: ["nutrition", "spoil_per_h", "carried_spoil", "kept_spoil", "carry_limit", "carry_of", "source_of", "items"],
       about: `${foods_text()} (hunger points). Cook raw ${or_list(inputs_of("cook"))} at a campfire (needs cooking). Food spoils: raw meat and fish within about a day, berries in a few days, cooked food more slowly; a storage keeps it ${short(1.0 / kept_spoil("storage"))} times longer. A pack holds about ${short(carry_limit("person"))} things${carry_text()}. Berry bushes, reeds, fishing spots, trees, boulders and clay banks (along rivers) regrow slowly after harvesting; stone is plentiful in the western hills and scarce in the east. Deer can be hunted (${carcass("deer").meat} meat); wolves roam forests and hunt deer; they fear people, and attack a person only when starving with no prey near, or when the person is easy prey (a child, badly hurt, asleep away from a fire, or alone at night away from a fire).` }
}

// The world's recipes and fires in words, for the making law (empty when it has none).
fn recipes_text() {
    let parts = [];
    for r in way_recipes("make") {
        let what = if r.turns == () { gives_of(r) } else { `${r.name} (what has ${r.turns})` };
        parts.push(`${what}: ${recipe_words(#{ r: r, input: () })}`);
    }
    if parts.len() == 0 { "" } else { ` Made at workplaces (make): ${list(parts)}.` }
}
fn fires_text() {
    let parts = [];
    for k in having("structures", "burns") {
        let b = burns_of(k);
        let warms = if b.warmth == () || b.warmth <= 0.0 { "" } else { ` and warms within ${short(b.warmth)} m while lit` };
        parts.push(`a ${k} burns ${short(b.rate)} ${b.fuel} a game hour (${or_list(having("items", b.fuel))})${warms}`);
    }
    if parts.len() == 0 { "" } else { ` Fires that burn fuel (feed them): ${list(parts)}; one goes out when its fuel is spent and is lit again by feeding it.` }
}

fn making_law() {
    let parts = [];
    for k in ["campfire", "shelter", "storage", "spear", "cloak", "torch", "house", "gate", "wall", "road", "axe", "pick"] {
        // What is built has a cost; what is crafted, a recipe.
        let c = cost(k);
        if c == () { c = takes_of(making_for("craft", craft_making(), k)); }
        let need = "";
        for m in c.keys() { if need != "" { need += " + "; } need += `${c[m]} ${m}`; }
        parts.push(`${k} = ${need}`);
    }
    #{ cadence: "event", topic: "making", covers: ["structures", "resources", "regrow_per_h", "planted_max", "trap_every_h", "trap_holds"],
       about: `${list(parts)} (a wall and a road per tile; a tablet or sign is 1 wood, to write on). A spear hits much harder and fishes faster; an axe cuts wood and a pick breaks stone twice as fast; a cloak keeps the night cold off; a house is a home, warm like a shelter and a fire; walking on road is faster; anyone can take from a storage.` }
}

// The world's fires that burn fuel and its recipes, for minds; a world with neither says
// nothing of them.
fn workplaces_law() {
    let t = fires_text() + recipes_text();
    t.trim();
    #{ cadence: "event", topic: if t == "" { "" } else { "making" }, covers: ["recipes"],
       about: if t == "" { "Fires that burn fuel, and recipes made at workplaces: this world has none." } else { t } }
}

fn settlements_law() {
    #{ cadence: "event", topic: "settlements",
       about: "walls block the way; a gate lets people through while open, and only the members of the community that keeps it may open or shut it. Who is let in, when gates are shut and who keeps watch is for each community to decide." }
}

fn theft_law() {
    #{ cadence: "event", topic: "settlements",
       about: "Taking from someone else's store when you are not of their people and not their guest is theft: if the owner sees it, they are roused, and anyone watching sees you take it." }
}

fn remains_law() {
    #{ cadence: "event", topic: "food", covers: ["carcass", "remains_h"],
       about: `Whatever dies leaves remains where it fell: what it carried, and what its body gives (a deer ${carcass("deer").meat} meat and ${carcass("deer").hide} hide, a wolf ${carcass("wolf").meat} meat and ${carcass("wolf").hide} hide). A kill does not fill the killer's pack: whoever is beside the remains, the hunter, its pack or anyone else, takes from them (take). Remains are gone after about ${short(remains_h("deer") * hour_ms() / 60000.0)} minutes (a person's after ${short(remains_h("person") * hour_ms() / 60000.0)}), with whatever is left in them, unless they hold a tablet or sign.` }
}

fn combat_law() {
    #{ cadence: "event", topic: "combat", covers: ["combat_cooldown", "combat_recover", "combat_cost", "combat_pool", "lunge", "max_hp", "dodge_dist", "dodge_speed", "step_aside_dist", "kinds"],
       about: `fights are fast. A person's attack winds up for {windup:attack} before it lands; the target can see it coming ({"threatened": true}). dodge = a quick dash (an attack landing during it misses); block = raise your guard (hits do a quarter of the damage, but you cannot act meanwhile); throw = hurl your spear (you lose it). A blow lands only if you are still within reach (about ${short(attack_spec().reach + lunge("person"))} m; a wolf's leap about ${short(attack_spec().reach + lunge("wolf"))}) when its windup ends: stepping back or running as it winds up makes it miss, but whoever swings stands still meanwhile. You can outrun a person who keeps stopping to swing, not a wolf (a wolf catches the young, old, tired or surprised). Every move takes stamina (fire and healing hands take mana instead), so a fight is paced by breath: about ten blows or five dodges from fresh, then a few seconds to get it back. While fighting, your graph is checked about 15 times a second; you can patch a single labeled branch mid-fight.` }
}

fn force_law() {
    #{ cadence: "event", topic: "force", covers: ["yield_ms"],
       about: `every blow, shot or bolt does its full damage, and whoever reaches 0 health dies; a blow cannot be held back. threaten = menace someone within a few tiles with harm for 2 s (no harm yet; they see it coming, as {"threatened": true}, and so does anyone watching). It is a threat of violence: to ask, wake, urge or call someone, speak (say) instead. seize = take items from a person's pack against their will, only from someone who has yielded to force or is badly hurt (to get goods by force you need not kill). yield = give in, guard down and hands up: for ${short(yield_ms("person") / 1000.0)} s you do not strike back. Blows still land on you, but whoever strikes you meanwhile is seen striking someone who gave in. Everyone nearby sees which force was used.` }
}

fn communities_law() {
    #{ cadence: "event", topic: "communities", about: `people can found a community (the act {"do": "found", "text": "its name"}), ask a member to join it (join), welcome someone who asked (welcome), or leave. What a community means, who does what and how it treats others is up to its members.` }
}

fn purpose_law() { #{ cadence: "event", topic: "purpose", about: "beyond staying alive, how you spend your days is yours to decide, from who you are and what you want." } }

// Whether an observer is told whose a structure is ("Agnes Fenner's house"): `o.knows`, it knows
// the owner's name; `o.shows`, the structure shows its owner (its kind's `shows_owner` in
// `structures()`, a sign or marker); `o.kind`, the structure's kind. A world may extend it.
fn owner_shown(o) { o.knows || o.shows }
fn owner_shown_law() {
    #{ cadence: "event", topic: "",
       about: "whose a building or a thing is shows only to one who knows the owner by name, or when it shows its owner (a sign); otherwise it is just a house, a store, a hearth." }
}

fn perceived_of_law() {
    #{ cadence: "event", topic: "others",
       about: "You cannot read minds; what others say may be false. You only know what you perceived or were told. You know someone's name once they say it, or you are family, of one community, or close; until then they are a stranger to you." }
}

// ---- a person's look (docs/LOOK.md) ---------------------------------------------------------
// Which of their lines a person wears: an infant's, a child's until `youth` years, a youth's until
// `adult` years (a child or a grown person), an adult's, an elder's (life stages 0 and 3). Read
// when a look is written (at a birth, a stage change, a band's due time); a world whose people
// look grown sooner or later changes the ages.
fn look_bands() { #{ youth: 12.0, adult: 18.0 } }
fn look_bands_law() {
    let b = look_bands();
    #{ cadence: "event", topic: "",
       about: `People look like children until ${short(b.youth)} years old, like youths until ${short(b.adult)}, then like adults until they grow old.` }
}

// ---- body sex (body-sex; docs/LIVING_CORE.md, "Body sex") ----
// A person's body is female or male, a world fact set when they come into the world and never
// changed. A seed says it for the people it writes; for everyone else (a birth, a newcomer, a
// player who does not choose, a band member the seed leaves open) the world picks, female with
// this share.
fn female_share() { 0.5 }
fn female_share_law() {
    #{ cadence: "event", topic: "",
       about: `A person born or arriving is a girl or woman about ${short(female_share() * 100.0)} times in a hundred, else a boy or man.` }
}
// The words for a body by its sex and life stage (infant, child, adult, elder): what one is told
// of oneself, of others in sight (near or far: build and clothes show it at any distance one sees
// a person) and of the people one knows.
fn sex_words() {
    #{ female: ["baby girl", "girl", "woman", "old woman"], male: ["baby boy", "boy", "man", "old man"] }
}
fn sex_words_law() {
    #{ cadence: "event", topic: "",
       about: "Everyone is a woman or a man (as a child a girl or a boy), and anyone who sees them can tell which, near or far." }
}

// Whom a mind's scene describes by look: "unnamed" (strangers and figures too far away to make
// out), "all" (everyone in the scene) or "none".
fn appearance_in_scene() { "unnamed" }
fn appearance_in_scene_law() {
    #{ cadence: "event", topic: "",
       about: "You see how people look: their build, their clothes and, close enough, their hair; at a distance only a figure's height, build and clothes." }
}

fn dealings_law() {
    #{ cadence: "event", covers: ["record_text", "on_give", "on_store", "on_host", "on_expire", "due_by_dark"],
       about: "Agreements and demands are kept by the world: it counts what each side hands over, stores or hosts for the other, and tells both sides when an agreement is kept, broken or lapses at its dusk, and when a demand is met or goes unpaid." }
}

fn occupations_law() {
    #{ cadence: "compile", covers: ["occupation_knows"], about: "What someone of an occupation knows from the start of the world: a fisher spears and cooks, a builder builds shelters and houses, and so on." }
}

// What a world constant (`laws()`) is, given the values: every key needs a text. One law at a
// time (the engine asks for each by name and joins them), so no string the rules build grows
// with the number of laws (docs/WORLD_RULES.md, "World constants"). An overlay adds or changes one:
// `fn law_about(l, name) { if name == "x" { `...` } else { base_law_about(l, name) } }`.
fn law_about(l, name) {
    switch name {
        "fire_warmth" => `a campfire warms those within ${short(l.fire_warmth)} m`,
        "shelter_warmth" => `a shelter or a house shelters (and a house warms) those within ${short(l.shelter_warmth)} m`,
        "gestation_days" => `a child is carried about ${short(l.gestation_days)} days (the species' life table may say otherwise)`,
        "bond_window_s" => `two adults who both choose to start a family do so within ${short(l.bond_window_s)} s of each other`,
        "crowd" => `more than ${short(l.crowd)} people in sight is a crowd`,
        "danger_near" => `a predator within ${short(l.danger_near)} m is a danger near`,
        "danger_far" => `a predator within ${short(l.danger_far)} m is noticed as a danger`,
        "repeat_failure_s" => `the same failure within ${short(l.repeat_failure_s)} s is not news again`,
        "road_speed" => `walking on road is ${short(l.road_speed)} times as fast`,
        "slow_radius" => `walkers slow down within ${short(l.slow_radius)} m of where they are going`,
        "corner_radius" => `walkers cut a corner from ${short(l.corner_radius)} m before it`,
        "steer_s" => `a walker alone looks again at least every ${short(l.steer_s)} s`,
        "crowd_hz" => `among others a walker looks again ${short(l.crowd_hz)} times a second`,
        "chase_hz" => `a chaser or follower looks again ${short(l.chase_hz)} times a second`,
        "combat_hz" => `in a fight a body looks again ${short(l.combat_hz)} times a second`,
        "input_hz" => `a player may send ${short(l.input_hz)} movement inputs a second`,
        "input_burst" => `and ${short(l.input_burst)} in a burst`,
        "pasture_regen_per_h" => `grass regrows ${l.pasture_regen_per_h} grazing units per grassy tile per growing game hour`,
        "alone_within" => `someone with no other person within ${short(l.alone_within)} m is alone`,
        "face_slack" => `a body within ${short(l.face_slack)} radians of facing something already faces it`,
        "flee_clear" => `a flight ends ${short(l.flee_clear)} m farther from the threat than it began`,
        "scent_hz" => `a creature smells afresh ${short(l.scent_hz)} times a second at most (or when it has moved a few metres); in between it keeps what it last smelled`,
        "takeover_s" => `a played character with no connection of its person for ${short(l.takeover_s)} s lives on under the world's minds`,
        "follow_s" => `one follow lasts ${short(l.follow_s)} s before the follower looks again`,
        "lost_after_s" => `a movement held to someone (follow, keep_distance, circle, close_in, back_off) goes by where they were last seen while they are out of sight, and ends once they have been out of sight for ${short(l.lost_after_s)} s`,
        "read_sign_m" => `reading with nothing named reads the nearest sign within ${short(l.read_sign_m)} m`,
        "kin_near_m" => `others of one's kind within ${short(l.kin_near_m)} m are kin near`,
        "trade_window_s" => `a trade offer can be accepted for ${short(l.trade_window_s)} s`,
        "join_window_s" => `a request to join a community stands ${short(l.join_window_s)} s`,
        "address_m" => `speech to no one in particular is for the only listener within ${short(l.address_m)} m`,
        "wake_loudness" => "a sleeper wakes for a sound as loud as a shout, a baby crying or a fight (not for talk or a whisper)",
        "wake_reach" => `when it is within ${short(l.wake_reach)} m`,
        "keep_seen_m" => `a creature in a player's sight stays seen until ${short(l.keep_seen_m)} m beyond it`,
        "spawn_hunger" => `a body comes into the world with hunger ${short(l.spawn_hunger)}`,
        "spawn_energy" => `and energy ${short(l.spawn_energy)}`,
        "pasture_per_tile" => `each grassy tile holds ${l.pasture_per_tile} grazing units`,
        "cry_prompts_carers" => if l.cry_prompts_carers { "a crying infant makes its carers think about it" } else { "a crying infant is only heard" },
        "speech_audience" => if l.speech_audience { "who heard each line, and how they stood toward the speaker, is kept for a minute" } else { "who heard a line is not kept" },
        "speech_truth" => if l.speech_truth { "a speaker learns when the one they spoke to could not have heard them, and a planned line is not said to someone out of earshot or after the talk has moved on" } else { "a speaker whose words did not reach the one they spoke to, unseen, gets no answer, and a planned line is said when it comes due" },
        "longing_after_min" => `a grown person longs for a child ${short(l.longing_after_min)} minutes after its own birth or its youngest child's (the most nurturing sooner)`,
        "longing_food" => if l.longing_food > 0.0 { `and only while carrying at least ${short(l.longing_food)} food` } else { "whatever food it carries" },
        "relation_fight_on" => if l.relation_fight_on { "whom one fights: what one said (enemy or spare) first, then a clear feeling about them, then how one's people stand with theirs" } else { "whom one fights: how one feels about someone, if one has any feeling about them, else how one's people stand with theirs" },
        "perceived_holds_on" => if l.perceived_holds_on { "one knows what a store holds only from looking inside it" } else { "one knows what every store holds" },
        "perceived_sound_on" => if l.perceived_sound_on { "a sound out of sight is known only by its way and how far, as one hears it" } else { "a sound out of sight is known exactly where it is" },
        "perceived_private_on" => if l.perceived_private_on { "no one knows whether anyone else alive knows what they know, and people do not smell" } else { "one knows whether anyone else alive knows what one knows" },
        "perceived_commotion_on" => if l.perceived_commotion_on { "a fight or death draws only those who see it" } else { "a fight or death draws anyone within sight of it, walls or not" },
        "stranger_by_name" => if l.stranger_by_name { "in a routine, a stranger is someone whose name one does not know" } else { "in a routine, a stranger is someone one has no feelings about yet" },
        "cues_on" => if l.cues_on { "what one wrote one would watch for brings one to think when one perceives it" } else { "one thinks when something happens to one, not because one watches for it" },
        "cue_cooldown_s" => `the same thing seen again brings no new thought from what one watches for within ${short(l.cue_cooldown_s)} s`,
        "cue_gap_s" => `what one watches for brings one to think at most once in ${short(l.cue_gap_s)} s`,
        "first_sight_thinks" => if l.first_sight_thinks { "seeing someone you cannot place for the first time brings you to think" } else { "one thinks when something happens to one; a first sight is noticed, not thought over" },
        "earshot" => if l.earshot { "one knows whom one's words would reach if one spoke now, among the people one sees" } else { "one judges for oneself whom one's words would reach" },
        "first_sight_gap_s" => `a first sight brings one to think at most once in ${short(l.first_sight_gap_s)} s`,
        "think_framing" => if l.think_framing { "a mind is shown what just happened and thinks about whatever matters to it now" } else { "a mind starts from why one is thinking now" },
        "outsider_parity" => if l.outsider_parity { "outsider and crowd relation checks use only known or visible affiliation" } else { "outsider checks membership directly as before" },
        "prompt_parity" => if l.prompt_parity { "a mind's prompts keep to what a player of the same character could perceive" } else { "a mind's prompts carry the full scene and background as before" },
        "heard_first_rethinks" => if l.heard_first_rethinks { "a line you decided to say to someone, when you hear another address them before you speak, waits while you think again" } else { "a line you decided to say is said when it comes due, whoever spoke to them meanwhile" },
        "cue_check_s" => `what one watches for is looked for every ${short(l.cue_check_s)} s`,
        "witness_fold_ms" => if l.witness_fold_ms > 0.0 { `what one watches of others' fights is told together every ${short(l.witness_fold_ms)} ms: every blow seen, who struck whom, how many landed, and who fell` } else { "of others' fights one is told each fight's first blow, at once" },
        "memory_test" => "A test switch that makes one step of the world fail on purpose; it is off in play.",
        "det_clock" => "Makes time and chance follow world steps, off in play. While paused, every player command uses the completed step's time and a seed for that step and character. Joining uses the caller instead, until there is a character.",
        "det_stop" => "A test switch that pauses the world at a given step; it is off in play.",
        "heed_on" => if l.heed_on { "one keeps track of only so many others as individuals; everyone else in sight is a throng" } else { "everyone in sight is perceived as an individual" },
        "heed_ceiling" => `no one keeps track of more than ${short(l.heed_ceiling)} others as individuals at once`,
        "heed_closing_s" => `whether someone is coming toward one is judged over ${short(l.heed_closing_s)} s, not a glance`,
        "heed_contact_s" => `someone whose blow reached one stays an individual to one for ${short(l.heed_contact_s)} s, whatever one heeds`,
        "familiar_limit" => `one keeps about ${short(l.familiar_limit)} faces, places and things familiar`,
        "familiar_regard" => if l.familiar_regard { "strangers are forgotten first, the known never" } else { "the oldest is forgotten first" },
        "heed_trace" => "A test switch that logs how each mind's character keeps track of others in a fight; it is off in play.",
        "heed_players" => if l.heed_players { "a player keeps track of only so many others as individuals too; everyone else in sight is a throng" } else { "a player perceives everyone in sight as an individual" },
        "body_delegate_on" => if l.body_delegate_on { "a plan may hand a step's moves to the body" } else { "a plan makes its own moves" },
        "body_lease_ms" => `a body unheard ${short(l.body_lease_ms)} ms stands`,
        "body_brief_max_s" => `a body's brief lasts ${short(l.body_brief_max_s)} s at most`,
        "far_cap" => if l.far_cap > 0.0 { `a player sees at most ${short(l.far_cap)} others at once, the nearest` } else { "a player sees everyone in sight" },
        "crowd_sweep_n" => if l.crowd_sweep_n > 0.0 { `what a player sees is looked at again less often in a crowd of more than ${short(l.crowd_sweep_n)}` } else { "what a player sees is looked at again at the same pace in any crowd" },
        "crowd_frame_max_ms" => if l.crowd_frame_max_ms > 0.0 { `in a crowd, a player's view of others follows at least every ${short(l.crowd_frame_max_ms)} ms` } else { "in a crowd, a player's view of others follows at least every 100 ms" },
        "fighter_bystander_wakes" => if l.fighter_bystander_wakes { "a fighter turns to what it sees around it at once" } else { "a fighter turns to what it sees around it at its next beat in the fight" },
        "far_motion_tol_m" => if l.far_motion_tol_m > 0.0 { `how a far creature moves follows when it would be ${short(l.far_motion_tol_m)} m off` } else { "how a far creature moves follows every change" },
        "combat_eval_hz" => `one in a fight weighs what to do ${short(l.combat_eval_hz)} times a second`,
        "witness_wake_ms" => if l.witness_wake_ms > 0.0 { `a bystander turns to what it sees at most every ${short(l.witness_wake_ms)} ms` } else { "a bystander turns to each thing it sees at once" },
        "regard_cache" => if l.regard_cache { "what each one makes of another is worked out once a moment and shared" } else { "what each one makes of another is worked out afresh each time it is asked" },
        // How the work is done, not what anyone perceives: plain words (no condition), so the
        // descriptions stay within the engine's operations.
        "check_ctx_plan" => "a move is weighed on what its rules read",
        "check_ctx_check" => "a diagnostic: each move is weighed both ways and compared",
        "alarm_cells" => "the body's alarms are worked out again only when something they read can change",
        "alarm_cells_check" => "a diagnostic: each kept alarm answer is worked out afresh and compared",
        "status_parts" => "how a body is, is worked out part by part, each part again only when something it reads has changed",
        "status_parts_check" => "a diagnostic: how a body is, is also worked out whole and compared",
        "near_tier_on" => if l.near_tier_on { "what is near a player is kept apart from the rest of what it sees, and follows on its own" } else { "what a player sees is kept together" },
        "characters_table_on" => if l.characters_table_on { "what each player perceives of others reaches it as rows meant for that player alone" } else { "what each player perceives of others reaches it through what it may look at" },
        "fighter_tables_on" => if l.fighter_tables_on { "how the fighters a player sees move and fare reaches it as rows meant for that player alone" } else { "how the fighters a player sees move and fare reaches it through what it may look at" },
        "lines_table_on" => if l.lines_table_on { "what reaches each player's senses reaches it as rows meant for that player alone" } else { "what reaches each player's senses reaches it through what it may look at" },
        "lines_table_check" => "a diagnostic: each player's lines as rows are checked against what it may look at",
        "tick_marker_on" => "a measuring aid: each tick notes its own time in microseconds for a watcher",
        "combat_feed_on" => if l.combat_feed_on { "what each player sees of fights reaches it as rows meant for that player alone" } else { "what each player sees of fights reaches it through what it may look at" },
        "motion_tables_on" => if l.motion_tables_on { "how others move reaches each player as rows meant for that player alone" } else { "how others move reaches each player through what it may look at" },
        "cue_transport_on" => if l.cue_transport_on { "what is near a player, or fighting it, reaches the player's screen at once" } else { "what is near a player reaches the player's screen with the rest of what it sees" },
        "warmth_check" => "a diagnostic: warmth is worked out both ways and compared",
        "scene_lazy" => "what is in sight is worked out as far as what one looks for needs",
        "scene_lazy_check" => "a diagnostic: each look is also worked out from all that is in sight and compared",
        "chronicle_recent" => "a repeated event is matched against the newest entries of the record first",
        "chronicle_recent_check" => "a diagnostic: each match is also made against two minutes of the record and compared",
        "notice_inplace" => "what is new in sight is looked for without listing all that is in sight",
        "notice_inplace_check" => "a diagnostic: each look is also made from the full list and compared",
        "notice_delta" => "a look for what is new looks only at what is new since the last look or has come into sight",
        "notice_delta_check" => "a diagnostic: what a look passes over is checked to be already familiar",
        "seen_ranges" => "remember which structures were seen in ranges of ids by block",
        "seen_ranges_check" => "a diagnostic: compare structure newness with familiarity",
        "seen_ranges_max_pairs" => `cap seen-structure pairs per block at ${short(l.seen_ranges_max_pairs)} (0: none)`,
        "latency_nav_from" => if l.latency_nav_from == 0 { "navigation latency logging is off" } else { "navigation latency logging starts at the chosen character id" },
        "latency_fast" => if l.latency_fast { "the fast lane's authority stages are logged" } else { "fast lane latency logging is off" },
        "latency_acts" => if l.latency_acts { "the course of each deliberate act is logged" } else { "deliberate act logging is off" },
        "act_replace_checks" => if l.act_replace_checks { "a new act is checked before what is under way is broken off" } else { "what is under way is broken off before a new act is checked" },
        "act_input_cost" => if l.act_input_cost { "each act costs an input, as moving does" } else { "acts cost no input" },
        "act_turned_back" => if l.act_turned_back { "a walk given up for another act's walk is noticed" } else { "a walk given up for another act's walk is not noticed" },
        "act_same_continues" => if l.act_same_continues { "the same act again continues it" } else { "the same act again starts it over" },
        "mind_act_replaces" => if l.mind_act_replaces { "what a mind decides to do replaces what it is doing, as a player's command does" } else { "what a mind decides to do waits until what it is doing ends" },
        "profile_detail" => if l.profile_detail { "while profiling, the parts of each behaviour's evaluation are timed" } else { "profiling times each behaviour's evaluation whole" },
        "sweep_keep_memory" => "a diagnostic: what each player hears and how others' health stands are remembered from one moment to the next",
        "sweep_keep_check" => "a diagnostic: each remembered sound and health is checked against the record",
        "regard_cache_check" => if l.regard_cache_check { "every shared answer about another is checked against a fresh one" } else { "shared answers about another are not checked" },
        "fast_lane_on" => if l.fast_lane_on { "a mind may revise its fighting quickly between blows" } else { "a mind revises its fighting only when it thinks" },
        "seen_again_n" => `seeing the same move started at one ${short(l.seen_again_n)} times in a fight is reason for a quick revision`,
        "fast_lane_rate" => `at most ${short(l.fast_lane_rate)} quick revisions begin each second across the world`,
        "fast_lane_inflight" => `and at most ${short(l.fast_lane_inflight)} are under way at once`,
        "fast_lane_gap_s" => `one's quick revisions begin at least ${short(l.fast_lane_gap_s)} s apart`,
        "fast_lane_stale_s" => `a reason for one that waits ${short(l.fast_lane_stale_s)} s is let go`,
        "force_outcomes" => if l.force_outcomes { "whoever strikes, shoots or casts learns how it came out, as far as they see" } else { "a blow, shot or bolt tells its maker how it came out only when it fails, or for a few skills" },
        "alert_after_hit_s" => `a body struck within the last ${short(l.alert_after_hit_s)} s cannot fall asleep`,
        "perceived_threat_on" => if l.perceived_threat_on { "one sees a blow or a threat coming only from someone one sees" } else { "one knows of every blow or threat aimed at one, seen or not" },
        "perceived_can_on" => if l.perceived_can_on { "one judges what one can do to another from what one sees of them" } else { "one judges what one can do to another from what is true of them" },
        "renew_in_place" => if l.renew_in_place { "a rest, a sleep or work is still seen while it is taken up again" } else { "between one rest, sleep or piece of work and the next, nothing is seen for a moment" },
        "alert_while_attacker_near" => if l.alert_while_attacker_near { "nor while the one who struck it is close and the fight is on" } else { "even with the one who struck it close by" },
        "gaze_on" => "whether creatures can change their gaze band",
        "cover_sight_on" => "whether cover hides people",
        "cover_eye_height_m" => "the standing eye height in metres",
        "cover_brush_on" => "whether dense brush hides people",
        "cover_brush_min_fill" => "minimum fill for brush concealment",
        "cover_cliff_step_m" => "the minimum cliff step in metres",
        "fov_on" => if l.fov_on { "one sees fully only the way one faces" } else { "one sees as far in every direction" },
        "ground_sight_m" => `ground is seen ${short(l.ground_sight_m)} m off by day, as far as one sees by night`,
        "known_cells_pass" => if l.known_cells_pass > 0.0 { `one look takes in at most ${short(l.known_cells_pass)} patches of ground` } else { "one look takes in all the ground in view" },
        "nav_belief" => if l.nav_belief { "one finds one's way over the ground one has seen, guessing at the rest" } else { "one's way is found over the land as it is" },
        "unknown_cost" => `unseen ground is reckoned ${short(l.unknown_cost)} times as long to cross as known ground`,
        "pack_reflex" => if l.pack_reflex { "wolves are born keeping apart from their pack mates as they close on prey" } else { "wolves close on prey with no thought for where their pack mates are" },
        "fov_focal_deg" => `full sight within ${short(l.fov_focal_deg)} degrees of facing (when sight depends on facing)`,
        "fov_side_deg" => `side vision out to ${short(l.fov_side_deg)} degrees`,
        "fov_side_share" => `side vision reaches ${short(l.fov_side_share)} of one's sight`,
        "fov_near_m" => `one sees all round within ${short(l.fov_near_m)} m`,
        "fov_near_dark_m" => `and within ${short(l.fov_near_dark_m)} m in the dark`,
        "fov_margin_deg" => `someone already seen stays seen ${short(l.fov_margin_deg)} degrees past the edge of the view`,
        "heard_near_m" => `a sound within ${short(l.heard_near_m)} m is near`,
        "heard_close_m" => `within ${short(l.heard_close_m)} m it is close, farther it is far`,
        "heard_linger_s" => `a sound is kept in mind ${short(l.heard_linger_s)} s after it was last heard`,
        "look_slack_deg" => `a player's look within ${short(l.look_slack_deg)} degrees of the last is the same look`,
        "look_walk_deg" => `walking, one goes where one is going and faces where one looks, at most ${short(l.look_walk_deg)} degrees off one's way`,
        "turn_rate" => `bodies turn to face at ${short(l.turn_rate)} radians a second`,
        "walk_base" => `a grown person walks ${l.walk_base} m/s`,
        "run_share" => `and runs ${l.run_share} times that`,
        "run_top" => `no road takes anyone past ${l.run_top} m/s`,
        "tired_pace" => `the exhausted walk at ${l.tired_pace} of their pace`,
        "wolf_run" => `a wolf runs ${l.wolf_run} times its walk`,
        "deer_run" => `a deer ${l.deer_run} times its`,
        "stamina_max" => `stamina holds ${l.stamina_max} rested`,
        "stamina_regen" => `and comes back ${l.stamina_regen} a second`,
        "stamina_delay_s" => `from ${l.stamina_delay_s} s after the last effort`,
        "stamina_run" => `a run takes ${l.stamina_run} a second`,
        "stamina_guard" => `a held guard ${l.stamina_guard} a second`,
        "stamina_resume" => `a run starts with ${l.stamina_resume} at least`,
        "stamina_tires" => `each point spent tires by ${l.stamina_tires}`,
        "focus_max" => `mana holds ${l.focus_max}`,
        "focus_regen" => `and comes back ${l.focus_regen} a second`,
        "focus_delay_s" => `from ${l.focus_delay_s} s after the last use`,
        "cost_strike" => `a strike takes ${l.cost_strike}`,
        "cost_bowshot" => `a bow shot ${l.cost_bowshot}`,
        "cost_firebolt" => `a fire bolt ${l.cost_firebolt} mana`,
        "cost_heal" => `a heal ${l.cost_heal} mana`,
        "cost_dodge" => `a dodge ${l.cost_dodge}`,
        "cost_jump" => `a jump ${l.cost_jump}`,
        "cost_block" => `a guard ${l.cost_block}`,
        "cost_attack" => `an attack ${l.cost_attack}`,
        "cost_throw" => `a throw ${l.cost_throw}`,
        "cost_shoot" => `a shot ${l.cost_shoot}`,
        "cost_threaten" => `a threat ${l.cost_threaten}`,
        "hp_person" => `a grown person has ${l.hp_person} health`,
        "hp_deer" => `a deer ${l.hp_deer}`,
        "hp_wolf" => `a wolf ${l.hp_wolf}`,
        "blow_person" => `a bare blow does ${l.blow_person}`,
        "blow_deer" => `a deer's ${l.blow_deer}`,
        "blow_wolf" => `a wolf's bite ${l.blow_wolf}`,
        "dmg_spear" => `a spear thrust ${l.dmg_spear}`,
        "dmg_strike" => `a sword strike ${l.dmg_strike}`,
        "dmg_strike_spear" => `with a spear ${l.dmg_strike_spear}`,
        "dmg_bowshot" => `an arrow ${l.dmg_bowshot}`,
        "dmg_firebolt" => `a fire bolt ${l.dmg_firebolt}`,
        "dmg_throw" => `a thrown spear ${l.dmg_throw}`,
        "dmg_shoot" => `a shot ${l.dmg_shoot}`,
        _ => ()
    }
}
