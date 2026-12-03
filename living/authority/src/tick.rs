//! Scheduled work. `tick` runs at 60 Hz and touches only due rows (motion events,
//! activity timers, wakes) plus one sixtieth of the population for their 1 Hz behavior
//! evaluation. `housekeeping` runs at 1 Hz for slow world processes.

use crate::tables::*;
use crate::{act, brain, common, motion, seed};
use spacetimedb::rand::Rng;
use spacetimedb::{ReducerContext, Table};
use std::collections::HashSet;

#[spacetimedb::reducer]
pub fn tick(ctx: &ReducerContext, _t: TickTimer) -> Result<(), String> {
    if ctx.sender() != ctx.database_identity() {
        return Err("tick is scheduled only".into());
    }
    // The outgoing module's last call after an update: no table is touched (common::schema_moved).
    if common::schema_moved("tick") {
        return Ok(());
    }
    let w = common::world(ctx);
    if w.paused {
        return Ok(());
    }
    // The `det_clock` law (a diagnostic, crate::det): the clock, the draws and housekeeping
    // follow the tick count alone.
    let det = common::laws(ctx).det_clock;
    let now = if det { common::det_now_ms(ctx) } else { common::now_ms(ctx) };
    if det {
        crate::det::perturb();
    }
    let _draws = det.then(|| crate::seed::Creating::start(crate::det::SEED, common::clock(ctx).tick + 1));
    if det && (common::clock(ctx).tick + 1) % 60 == 0 {
        housekeeping_body(ctx)?;
    }
    let mut k = common::clock(ctx);
    let prev_ms = if k.last_ms != 0 { k.last_ms } else { now };
    if k.last_ms != 0 {
        k.max_gap_ms = k.max_gap_ms.max(now.saturating_sub(k.last_ms) as u32);
    }
    k.tick += 1;
    k.last_ms = now;
    let slot = (k.tick % 60) as u8;
    let k_tick = k.tick;
    common::set_profiling(k.profile);
    common::set_profile_detail(k.profile && common::laws(ctx).profile_detail);
    if common::profiling() {
        common::reset_tick_bystander_stats();
    }
    let _timer = common::span("tick");

    // 1. Steering updates that are due (events and cadence of moving bodies).
    let phase = common::span("tick.motion");
    // By id, each read when its turn comes: an earlier body's update this tick (a push, a
    // death) may have changed or removed it, and a stale copy would overwrite that. Earlier
    // times first; an exact tie in a per-tick fair order (`tie_order`).
    let due = tie_order(ctx.db.body().next_ms().filter(..=now).map(|b| (b.next_ms, b.id)).collect(), k_tick, TIE_MOTION);
    let mut motions = 0u64;
    for id in due {
        let Some(b) = ctx.db.body().id().find(id).filter(|b| b.next_ms <= now) else { continue };
        motions += 1;
        if let Some(ev) = motion::advance(ctx, b, now) {
            act::on_motion(ctx, id, ev, now);
        }
    }
    drop(phase);
    // Walking regions are worked out ahead of the routes that need them, a slice a tick.
    let phase = common::span("tick.routes");
    motion::warm_routes(ctx);
    drop(phase);
    // 2. Activity timers.
    let phase = common::span("tick.activity");
    // By id too: finishing one activity can end, replace or delete another. Earlier ends
    // first; two ending at the same millisecond (two windups begun in one tick) in a per-tick
    // fair order, so neither blow lands first by storage history (`tie_order`).
    let due = tie_order(ctx.db.activity().ends_ms().filter(..=now).map(|a| (a.ends_ms, a.id)).collect(), k_tick, TIE_ACTIVITY);
    for id in due {
        if let Some(a) = ctx.db.activity().id().find(id).filter(|a| a.ends_ms <= now) {
            act::progress(ctx, a, now);
        }
    }
    drop(phase);
    // Missiles in flight are swept along their paths.
    let phase = common::span("tick.missiles");
    crate::combat::missiles(ctx, now);
    crate::fast::tick(ctx, now);
    drop(phase);
    // What onlookers saw of fights since their last line, for those whose window ended
    // (`witness_fold_ms`, docs/BATTLE_SCALE.md fix 4).
    let phase = common::span("tick.fold");
    crate::fold::flush(ctx, prev_ms, now);
    drop(phase);
    // 3. Wakes and this slot's evaluations.
    let phase = common::span("tick.wakes");
    // Bystanders' wakes held back by `witness_wake_ms` whose window has ended.
    let due_wakes = common::detail_span("wake.bystanders_due");
    common::due_bystander_wakes(ctx, now, k_tick);
    drop(due_wakes);
    let mut done = HashSet::new();
    let (mut wakes_eval, mut wakes_fight, mut wakes_calm, mut wakes_rounds) = (0u32, 0u32, 0u32, 0u32);
    for _ in 0..3 {
        let wakes: Vec<u32> = ctx.db.wake().iter().map(|w| w.id).collect();
        if wakes.is_empty() {
            break;
        }
        wakes_rounds += 1;
        common::diag(|| "wake:round", 1);
        for id in wakes {
            ctx.db.wake().id().delete(id);
            if done.insert(id) {
                wakes_eval += 1;
                common::diag(|| "eval:wake", 1);
                // While profiling with detail: woken evaluations of those in a fight (on the
                // combat cadence) apart from the rest.
                let _detail = if common::profiling() {
                    let fighting = ctx.db.mind_state().id().find(id).is_some_and(|m| m.fast_until >= now);
                    if fighting {
                        wakes_fight += 1;
                    } else {
                        wakes_calm += 1;
                    }
                    common::diag(move || if fighting { "eval:wake:fight" } else { "eval:wake:calm" }, 1);
                    common::detail_span(if fighting { "wake.eval.fight" } else { "wake.eval.calm" })
                } else {
                    None
                };
                brain::evaluate(ctx, id, now);
            }
        }
    }
    drop(phase);
    // Combat cadence: creatures in a fight are evaluated `combat_eval_hz` times a second (15,
    // every 4th tick), staggered across ticks so a battle does not land in one tick. Which of the
    // staggered classes goes first turns every second (`cadence_turn`).
    let phase = common::span("tick.combat");
    let every = common::laws(ctx).combat_every_ticks();
    let turn = cadence_turn(k_tick, every);
    let fighting: Vec<u32> = ctx.db.mind_state().fast_until().filter(now..).map(|m| m.id).filter(|id| (turn[(*id as u64 % every) as usize] + k_tick) % every == 0).collect();
    let combat_due = fighting.len() as u32;
    let mut combat_eval = 0u32;
    common::diag(|| "eval:combat_due", fighting.len() as u64);
    for id in fighting {
        if done.insert(id) {
            combat_eval += 1;
            common::diag(|| "eval:combat", 1);
            // While profiling with detail: each cadence evaluation (docs/COMBAT_PHASE.md).
            let _detail = common::detail_span("eval.combat");
            brain::evaluate(ctx, id, now);
        }
    }
    drop(phase);
    // Body controller sessions whose lease ran out lapse before the sweep (docs/NEURAL_BODY.md;
    // nothing read while the `body_delegate_on` law is off and no row is left).
    crate::delegation::tick(ctx, now);
    // What each player's character perceives (docs/PERCEPTION.md), each every 200 ms.
    let phase = common::span("tick.perception");
    let swept = crate::perception::sweep(ctx, now, k_tick);
    drop(phase);
    // The `memory_test` law (a diagnostic, 0 in play): the tick fails, or panics, after its sweep.
    match crate::perception::memory_test(ctx) {
        1 => crate::perception::fail_for_test(ctx, 1, &format!("tick {k_tick}"))?,
        2 => panic!("memory_test 2: tick {k_tick} panics on purpose after its sweep (the instance is replaced)"),
        _ => {}
    }
    // What each player is shown of the others in its scene, at its frame (frame.rs).
    let phase = common::span("tick.frames");
    crate::frame::deliver(ctx, now, swept);
    drop(phase);
    let phase = common::span("tick.slots");
    let slot_ids: Vec<u32> = ctx.db.mind_state().slot().filter(slot).map(|m| m.id).collect();
    let mut slots_eval = 0u32;
    for id in slot_ids {
        if done.insert(id) {
            slots_eval += 1;
            common::diag(|| "eval:slot", 1);
            // While profiling with detail: each slot evaluation, fighters' apart (docs/COMBAT_PHASE.md).
            let _detail = if common::profiling() {
                let fighting = ctx.db.mind_state().id().find(id).is_some_and(|m| m.fast_until >= now);
                common::detail_span(if fighting { "eval.slot.fight" } else { "eval.slot.calm" })
            } else {
                None
            };
            brain::evaluate(ctx, id, now);
        }
    }
    drop(phase);
    common::count(|k| k.motions += motions);
    // One clock write a tick: its stamp and the counts gathered since the last one (nothing
    // else reads the clock row during the tick).
    common::flush_counts(&mut k);
    // The step marker (`tick_marker_on`, off): this tick's count and its timestamp in µs.
    if common::laws(ctx).tick_marker_on {
        let _part = common::span("tick.marker");
        let mark = TickMark { id: 0, tick: k.tick, start_us: ctx.timestamp.to_micros_since_unix_epoch() };
        if ctx.db.tick_mark().id().find(0u8).is_some() {
            ctx.db.tick_mark().id().update(mark);
        } else {
            ctx.db.tick_mark().insert(mark);
        }
    }
    ctx.db.clock().id().update(k);
    if common::profiling() {
        let bw = common::take_tick_bystander_stats();
        log::info!(
            "tick_meta tick={} start_us={} now_ms={} motions={} bw_due={} bw_woken={} bw_cadence={} bw_imm={} bw_def={} wakes={} wakes_fight={} wakes_calm={} wakes_rounds={} combat_due={} combat_eval={} slots_eval={}",
            k_tick,
            ctx.timestamp.to_micros_since_unix_epoch(),
            now,
            motions,
            bw.due,
            bw.woken,
            bw.cadence,
            bw.imm,
            bw.def,
            wakes_eval,
            wakes_fight,
            wakes_calm,
            wakes_rounds,
            combat_due,
            combat_eval,
            slots_eval,
        );
    }
    if det {
        crate::det::trace(ctx, k_tick);
        crate::det::stop_at(ctx, k_tick, common::laws(ctx).det_stop);
    }
    crate::latency::end_tick(ctx, k_tick, now);
    Ok(())
}

/// Salts of the draws (`tie_draw`): one per due list and one for the cadence's turn, so their
/// coins are unrelated.
const TIE_MOTION: u64 = 0x6d6f_7469_6f6e;
const TIE_ACTIVITY: u64 = 0x6163_7469_7669;
const TIE_CADENCE: u64 = 0x6361_6465_6e63;

/// The order due rows are handled in this tick: by their due time (`ends_ms`, `next_ms`), and
/// rows due at the same millisecond in an order drawn from (id, tick) alone. Two blows ending at
/// once then resolve in a fair, deterministic coin that turns every tick (docs/COMBAT.md, "Two
/// blows due at the same millisecond"), the same under `det_clock` replay and whatever the
/// storage holds; an index returns equal keys in the order they were last written (SpacetimeDB
/// 2.14.1, `same_key_entry`), and in no fixed order once more than 512 rows share one. Only this
/// tick's due rows are sorted. A build compiled with `LIVING_DET_NOTIEBREAK` set keeps the
/// index's order, the control for det_compare.
fn tie_order(mut due: Vec<(u64, u32)>, tick: u64, salt: u64) -> Vec<u32> {
    if option_env!("LIVING_DET_NOTIEBREAK").is_none() {
        due.sort_unstable_by_key(|&(at, id)| (at, tie_draw(id, tick, salt)));
    }
    due.into_iter().map(|(_, id)| id).collect()
}

/// The combat cadence's phases for this second: a fighter of class `id % every` is evaluated in
/// the ticks where `(turn[class] + tick) % every == 0`. The classes keep their share of the ticks
/// (each class is one phase), but which phase each holds is a permutation drawn from the second
/// (`tick / 60`) alone. With fixed phases (`id + tick`), two fighters ready in the same tick were
/// evaluated in the same order every time: one id gap (1 mod 4) let the higher id wind up a tick
/// ahead, another (3 mod 4) the lower, in most exchanges and every second (docs/COMBAT.md, "The
/// combat cadence's order turns every second"). Within a second every fighter keeps its exact
/// rhythm; a phase moves only at a second's turn (one interval of 1 to `2 * every - 1` ticks). A
/// build compiled with `LIVING_DET_NOCADENCETURN` set keeps the fixed phases (`turn[c] = c`), the
/// control for det_compare.
fn cadence_turn(tick: u64, every: u64) -> Vec<u64> {
    let mut turn: Vec<u64> = (0..every).collect();
    if every < 2 || option_env!("LIVING_DET_NOCADENCETURN").is_some() {
        return turn;
    }
    let second = tick / 60;
    for i in (1..turn.len()).rev() {
        let j = (tie_draw(i as u32, second, TIE_CADENCE) % (i as u64 + 1)) as usize;
        turn.swap(i, j);
    }
    turn
}

/// splitmix64 of (id, tick, salt): a draw that orders two ids independently in every tick.
fn tie_draw(id: u32, tick: u64, salt: u64) -> u64 {
    let mut z = (tick << 32 | id as u64) ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

const NAMES: &[&str] = &[
    "Ada", "Bryn", "Cato", "Dara", "Eli", "Faye", "Gil", "Hana", "Ivo", "Juno", "Kit", "Lark", "Moss", "Nell", "Odo", "Pia",
    "Quill", "Rhea", "Sol", "Tam", "Uma", "Vale", "Wren", "Yara", "Zev", "Ash", "Bee", "Cove", "Dell", "Ember", "Fern", "Gale",
    "Hollis", "Ione", "Jory", "Kestrel", "Linden", "Marlo", "Nia", "Orrin", "Perrin", "Rook", "Sage", "Teal", "Ulla", "Vesper",
];

/// Housekeeping calls (one a second) in which every stack is checked once for spoilage.
const SPOIL_SLICES: u32 = 60;

thread_local! {
    /// Rolling spoilage pass: the owner to resume from, the call within the current minute
    /// and the rows to take per call (fixed at the start of each minute).
    static SPOIL: std::cell::Cell<(u64, u32, u64)> = const { std::cell::Cell::new((0, 0, 0)) };
}

thread_local! {
    /// Species kept from dying out by newcomers from beyond the map (`migrate` in species.json).
    static MIGRANTS: Vec<(String, living_rules::species::Migrate)> =
        living_rules::species::parse(&common::species_json())
            .map(|all| all.into_iter().filter_map(|(k, s)| s.migrate.map(|m| (k, m))).collect())
            .unwrap_or_default();
    /// The minute in which migration was last considered.
    static MIGRATION_MINUTE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The wilds beyond the map: once a minute, a species that has lived here and is down to
/// fewer than its floor gets a group of newcomers at an edge, unless newcomers (or the
/// world's first animals) came within its interval. When they last came is read from the
/// characters themselves (animals without parents are founders or newcomers), so it
/// survives module updates without a table. Scans the kind's rows only while below the floor.
fn migration(ctx: &ReducerContext, alive: &[(String, u32)], now: u64) {
    let minute = now / 60_000;
    if MIGRATION_MINUTE.with(|m| m.replace(minute)) == minute {
        return;
    }
    MIGRANTS.with(|all| {
        for (kind, m) in all {
            let n = alive.iter().find(|(k, _)| k == kind).map_or(0, |(_, n)| *n);
            if n >= m.below {
                continue;
            }
            // A kind that never lived in this world does not start arriving.
            let Some(last) = ctx.db.character().kind().filter(kind.as_str()).filter(|c| c.parent_a == 0 && c.parent_b == 0).map(|c| c.born_ms).max() else { continue };
            if m.due(n, last, now) {
                crate::seed::migrate(ctx, kind, m, now);
            }
        }
    });
}

/// Food spoils: each minute a share of every perishable stack is lost (rates from the skill
/// script; a storage keeps food three times longer). Owners notice what they lose.
/// The pass rolls through the inventory by owner over the minute's 60 housekeeping calls
/// (an owner's stacks together), so each stack is still checked once a minute but no call
/// walks the whole table; the minute's last call takes whatever is left.
/// Remains whose time is up (`rot` rows due by now) are gone, with what is left in them. Remains
/// holding an artifact stay, as before remains expired. Reads only the due rows.
fn expire_remains(ctx: &ReducerContext, now: u64) {
    let _timer = common::span("housekeeping.remains");
    let due: Vec<Rot> = ctx.db.rot().due_ms().filter(..=now).collect();
    if due.is_empty() {
        return;
    }
    let mut missing = false;
    for r in due {
        ctx.db.rot().structure().delete(r.structure);
        let owner = STRUCTURE_BIT | r.structure;
        if ctx.db.artifact().holder().filter(owner).next().is_some() {
            continue;
        }
        for i in ctx.db.inventory().owner().filter(owner).map(|i| i.id).collect::<Vec<_>>() {
            ctx.db.inventory().id().delete(i);
        }
        common::invalidate_remains_label(ctx, r.structure);
        match ctx.db.structure().id().find(r.structure) {
            Some(st) => {
                common::invalidate_structures_in(ctx, st.chunk);
                // With a person's remains goes what minds remembered of their body.
                let dead = ctx.db.character().id().find(st.owner).filter(|c| !c.alive);
                if st.kind == "remains" && dead.as_ref().is_some_and(|c| c.kind == "person") {
                    crate::sex::forget_known(ctx, st.owner);
                }
                // And, under `familiar_regard`, everyone's familiarity with the dead (familiar-cap).
                if st.kind == "remains" && dead.is_some() && common::laws(ctx).familiar_regard {
                    ctx.db.familiar().thing().delete(FAM_CREATURE | st.owner as u64);
                }
            }
            None => missing = true,
        }
        ctx.db.structure().id().delete(r.structure);
    }
    // A rot row whose structure was already gone: the whole map, as before.
    if missing {
        common::invalidate_structures(ctx);
    }
}

fn spoil(ctx: &ReducerContext, now: u64) {
    let _timer = common::span("housekeeping.spoil");
    let (cursor, call, mut quota) = SPOIL.with(|c| c.get());
    if call == 0 || quota == 0 {
        quota = ctx.db.inventory().count().div_ceil(SPOIL_SLICES as u64).max(1);
    }
    let last = call + 1 >= SPOIL_SLICES;
    let mut rows: Vec<Inventory> = Vec::new();
    let mut resume = u64::MAX;
    for r in ctx.db.inventory().owner().filter(cursor..) {
        if !last && rows.len() as u64 >= quota && rows.last().map_or(true, |p| p.owner != r.owner) {
            resume = r.owner;
            break;
        }
        rows.push(r);
    }
    SPOIL.with(|c| c.set(if last { (0, 0, quota) } else { (resume, call + 1, quota) }));
    let sc = common::scripts(ctx);
    let mut rates: std::collections::HashMap<String, f32> = std::collections::HashMap::new();
    // A carrier's share of the rate by kind (an animal keeps its kill by it), looked up once
    // per owner with something perishable (an owner's stacks come together).
    let mut shares: std::collections::HashMap<String, f32> = std::collections::HashMap::new();
    let mut kept: std::collections::HashMap<String, f32> = std::collections::HashMap::new();
    let mut carrier: (u64, f32) = (u64::MAX, 1.0);
    for mut r in rows.into_iter().filter(|r| r.qty > 0) {
        let rate = *rates.entry(r.item.clone()).or_insert_with(|| sc.spoil_per_min(&r.item) as f32);
        if rate <= 0.0 {
            continue;
        }
        let rate = if r.owner & STRUCTURE_BIT != 0 {
            // Kept in a structure: the `kept_spoil` law's share for its kind.
            let kind = ctx.db.structure().id().find(r.owner & !STRUCTURE_BIT).map(|s| s.kind).unwrap_or_default();
            rate * *kept.entry(kind.clone()).or_insert_with(|| sc.num_of("kept_spoil", &kind, 1.0 / 3.0) as f32)
        } else {
            if carrier.0 != r.owner {
                let share = ctx.db.character().id().find(r.owner as u32).map_or(1.0, |c| *shares.entry(c.kind.clone()).or_insert_with(|| sc.num_of("carried_spoil", &c.kind, 1.0) as f32));
                carrier = (r.owner, share);
            }
            rate * carrier.1
        };
        let expect = r.qty as f32 * rate;
        let mut lost = expect.floor() as u32;
        if crate::seed::rng(ctx).gen::<f32>() < expect.fract() {
            lost += 1;
        }
        let lost = lost.min(r.qty);
        if lost == 0 {
            continue;
        }
        let (owner, item) = (r.owner, r.item.clone());
        r.qty -= lost;
        if r.qty == 0 {
            ctx.db.inventory().id().delete(r.id);
        } else {
            ctx.db.inventory().id().update(r);
        }
        if owner & STRUCTURE_BIT == 0 {
            if let (Some(c), Some(b)) = (ctx.db.character().id().find(owner as u32), ctx.db.body().id().find(owner as u32)) {
                let at = common::pos(&b, now);
                crate::perceive::percept(ctx, &c, now, "body", c.id, 0, at, format!("Some of your {item} spoiled ({lost} lost)."), 0.25);
            }
        }
    }
}

/// A character enters a new stage of life.
fn grew(ctx: &ReducerContext, c: &Character, stage: u8, now: u64) {
    let Some(mut row) = ctx.db.character().id().find(c.id) else { return };
    row.stage = stage;
    ctx.db.character().id().update(row);
    // Players who see them see a new stage ("a child", "an old stranger").
    crate::perception::character_changed(c.id);
    // The look follows in the same transaction (a new band at a stage change: docs/LOOK.md §4).
    crate::look::refresh(ctx, c.id, now, "grew");
    if stage != 0 {
        ctx.db.infant_cry().infant().delete(c.id);
    }
    // A person who outgrows infancy starts from a child's way of life (theirs to change).
    if c.kind == "person" && c.stage == 0 && stage == 1 {
        if !seed::grow_into_ways(ctx, c.id, now) {
            seed::give_repertoire(ctx, c.id, "child", now);
        }
    }
    // A weaned animal leaves its young instinct (follow a parent, eat what it holds) for its
    // species' ways, so a young wolf hunts before it can breed; grown, it takes them afresh.
    if c.kind != "person" && stage >= 1 && stage <= 2 && c.stage < stage {
        if !seed::grow_into_ways(ctx, c.id, now) {
            seed::give_ways(ctx, c.id, &c.kind, now);
        }
    }
    let at = ctx.db.body().id().find(c.id).map(|b| common::pos(&b, now)).unwrap_or((0.0, 0.0));
    let (story, feel) = match (c.kind.as_str(), stage) {
        ("person", 1) => (format!("{} is no longer a baby", c.name), "You can walk, talk and do things on your own now, though you are still small."),
        ("person", 2) => (format!("{} has grown up", c.name), "You have grown up: you are an adult now."),
        ("person", 3) => (format!("{} has grown old", c.name), "You are growing old: your body tires sooner and heals slower."),
        (_, 2) => (String::new(), "You are grown."),
        _ => (String::new(), ""),
    };
    if !story.is_empty() {
        common::chronicle(ctx, now, "life", c.id, 0, at, story);
    }
    if !feel.is_empty() {
        if let Some(fresh) = ctx.db.character().id().find(c.id) {
            crate::perceive::percept(ctx, &fresh, now, "life", c.id, 0, at, feel.to_string(), 0.8);
            crate::perceive::request_deliberation(ctx, c.id, feel, now);
        }
    }
}

fn birth(ctx: &ReducerContext, a: u32, b: u32, now: u64) {
    let parents: Vec<Character> = [a, b].iter().filter_map(|id| ctx.db.character().id().find(*id)).filter(|c| c.alive).collect();
    let (Some(first), Some(pa), Some(pb)) = (parents.first(), ctx.db.character().id().find(a), ctx.db.character().id().find(b)) else {
        common::chronicle(ctx, now, "family", a, b, (0.0, 0.0), format!("The child of {} and {} was never born", common::name_of(ctx, a), common::name_of(ctx, b)));
        for id in [a, b] {
            crate::act::retire(ctx, id);
        }
        return;
    };
    let Some(at) = ctx.db.body().id().find(first.id).map(|bd| common::pos(&bd, now)) else { return };
    let kind = first.kind.clone();
    let litter = crate::seed::rng(ctx).gen_range(1..=common::life_of(ctx, &kind).litter.max(1));
    let (controller, minded) = if first.ai { (first.controller, true) } else { common::mind_controller(ctx) };
    let mut names = Vec::new();
    for _ in 0..litter {
        let id = if kind == "person" {
            let used: Vec<String> = ctx.db.character().kind().filter("person").map(|c| c.name).collect();
            let pick = crate::seed::rng(ctx).gen_range(0..NAMES.len());
            let name = (0..NAMES.len()).map(|i| NAMES[(pick + i) % NAMES.len()]).find(|n| !used.iter().any(|u| u == n)).map(String::from).unwrap_or_else(|| format!("Child{}", used.len()));
            seed::spawn_with(ctx, &name, "person", controller, minded, at, now, 0.0, (pa.id, pb.id))
        } else {
            seed::spawn_young(ctx, &kind, at, now, (pa.id, pb.id))
        };
        seed::inherit_ways(ctx, id, pa.id, pb.id, now);
        names.push((id, common::name_of(ctx, id)));
    }
    // The parents know their children (and each other, through them).
    crate::perception::knowledge_changed(ctx, Some(pa.id));
    crate::perception::knowledge_changed(ctx, Some(pb.id));
    // A parent who died before the birth kept what the child inherits until now.
    for p in [&pa, &pb].into_iter().filter(|p| !p.alive) {
        crate::act::retire(ctx, p.id);
    }
    let list = names.iter().map(|(_, n)| n.clone()).collect::<Vec<_>>().join(" and ");
    if kind == "person" {
        common::chronicle(ctx, now, "birth", names[0].0, first.id, at, format!("{list} was born to {} and {}", pa.name, pb.name));
        for p in &parents {
            crate::perceive::percept(ctx, p, now, "birth", names[0].0, p.id, at, format!("Your child {list} was born."), 1.0);
        }
        crate::perceive::witnessed(ctx, now, at, "birth", names[0].0, first.id, "A child was born to {b}", 0.5, &[a, b, names[0].0]);
    } else {
        for p in &parents {
            crate::perceive::percept(ctx, p, now, "birth", names[0].0, p.id, at, format!("Your young were born: {list}."), 1.0);
        }
    }
    if let Some(mut s) = ctx.db.stats().id().find(0) {
        s.births += names.len() as u32;
        ctx.db.stats().id().update(s);
    }
}

#[spacetimedb::reducer]
pub fn housekeeping(ctx: &ReducerContext, _t: SlowTimer) -> Result<(), String> {
    if ctx.sender() != ctx.database_identity() {
        return Err("housekeeping is scheduled only".into());
    }
    if common::schema_moved("housekeeping") {
        return Ok(());
    }
    // Under the `det_clock` law housekeeping runs inside every 60th tick instead (crate::det).
    if common::world(ctx).paused || common::laws(ctx).det_clock {
        return Ok(());
    }
    housekeeping_body(ctx)
}

/// Housekeeping's work: on its own schedule, or inside a tick under the `det_clock` law.
fn housekeeping_body(ctx: &ReducerContext) -> Result<(), String> {
    let w = common::world(ctx);
    let now = common::now_ms(ctx);
    let mut k = common::clock(ctx);
    common::set_profiling(k.profile);
    let _timer = common::span("housekeeping");
    common::report_scenes();
    crate::perception::report_answers(ctx);
    crate::perception::report_kept(ctx);
    common::report_diag();
    crate::town::refresh_weather(ctx, now);
    crate::presence::housekeeping(ctx, now);
    crate::town::guests_leave(ctx, now);
    crate::perception::expire(ctx, now);
    crate::combat::expire(ctx, now);
    crate::records::housekeeping(ctx, now);
    let hour = common::hour(&w, now) as u8;
    if hour != k.last_hour {
        let day = living_rules::day_of(now, w.epoch_ms, w.day_ms);
        if hour == 20 {
            common::chronicle(ctx, now, "time", 0, 0, (0.0, 0.0), format!("Night falls on day {day}."));
        } else if hour == 6 {
            common::chronicle(ctx, now, "time", 0, 0, (0.0, 0.0), format!("Dawn of day {day}."));
            // No one is asked to think at dawn: each person's new day begins at its own rising
            // (brain.rs, `rhythm.last_day`).
        }
        k.last_hour = hour;
    }

    spoil(ctx, now);
    expire_remains(ctx, now);
    crate::combat::housekeeping(ctx, now);
    crate::combat::drain_dead_uses(ctx, now);
    crate::fast::pump(ctx, now);

    // One pass over the living: population counts for the stats row. The dead keep their rows
    // and grow with every death, so they are counted as they die (`census`), not walked here.
    // The living in id order: the `alive` index gives no fixed order among equal keys.
    let mut alive_people = 0u32;
    let mut deer = 0u32;
    let mut wolves = 0u32;
    let mut alive: Vec<Character> = ctx.db.character().alive().filter(true).collect();
    alive.sort_unstable_by_key(|c| c.id);
    let mut kinds: Vec<(String, u32)> = Vec::new();
    for c in &alive {
        match c.kind.as_str() {
            "person" => alive_people += 1,
            "deer" => deer += 1,
            "wolf" => wolves += 1,
            _ => {}
        }
        match kinds.iter_mut().find(|(k, _)| *k == c.kind) {
            Some((_, n)) => *n += 1,
            None => kinds.push((c.kind.clone(), 1)),
        }
    }
    // Animals breed, age and die like everyone else; only a species down to its floor gets
    // newcomers from beyond the map (the living are counted before this second's deaths).
    migration(ctx, &kinds, now);
    // Life stages and deaths of old age, at the world's pace.
    for c in alive {
        let life = common::life_of(ctx, &c.kind);
        let age = common::age_days(&c, &w, now);
        if life.fraction(age, common::pace(&w)) >= life.deathline(c.id) {
            crate::act::die(ctx, c.id, "old age", now, 0, living_rules::outcome::death::OLD_AGE);
            continue;
        }
        let stage = common::stage_code(life.stage(age, common::pace(&w)));
        if stage != c.stage {
            grew(ctx, &c, stage, now);
        }
    }
    // Looks whose band changes now by age alone (12 and 18 years): an index range of the due
    // rows only, after the stage changes above have rewritten theirs.
    crate::look::due(ctx, now);

    // Births.
    let due: Vec<Expecting> = ctx.db.expecting().due_ms().filter(..=now).collect();
    for e in due {
        ctx.db.expecting().id().delete(e.id);
        birth(ctx, e.a, e.b, now);
        let w = common::world(ctx);
        let kind = ctx.db.character().id().find(e.a).map(|c| c.kind).unwrap_or_default();
        let until = now + (common::life_of(ctx, &kind).interbirth_days(common::pace(&w)) * w.day_ms as f32) as u64;
        for id in [e.a, e.b] {
            ctx.db.rearing().id().delete(id);
            if ctx.db.character().id().find(id).is_some_and(|c| c.alive) {
                ctx.db.rearing().insert(Rearing { id, until_ms: until });
            }
        }
    }
    // Bond offers are dropped a minute after they can no longer be taken up (the laws'
    // window). Trade offers go as soon as they end, so `my_offers` stops showing them
    // within this second.
    let laws = common::laws(ctx);
    let bond_ms = (laws.bond_window_s * 1000.0) as u64 + 60_000;
    for o in ctx.db.bond_offer().iter().filter(|o| now.saturating_sub(o.at_ms) > bond_ms).map(|o| o.id).collect::<Vec<_>>() {
        ctx.db.bond_offer().id().delete(o);
    }
    for o in ctx.db.trade_offer().iter().filter(|o| now > o.ends_ms(laws.trade_window_s)).map(|o| o.id).collect::<Vec<_>>() {
        ctx.db.trade_offer().id().delete(o);
    }
    // An offer made before `until_ms` existed gets its end from the law's window.
    for mut o in ctx.db.trade_offer().iter().filter(|o| o.until_ms == 0).collect::<Vec<_>>() {
        o.until_ms = o.ends_ms(laws.trade_window_s);
        ctx.db.trade_offer().id().update(o);
    }

    // Bound the story feed.
    let n = ctx.db.chronicle().count();
    if n > 4_000 {
        let old: Vec<u64> = ctx.db.chronicle().at_ms().filter(0u64..).take((n - 3_500) as usize).map(|c| c.id).collect();
        for id in old {
            ctx.db.chronicle().id().delete(id);
        }
    }

    common::flush_counts(&mut k);
    let prev = ctx.db.stats().id().find(0);
    // Every dead person, those of old age above included (counted by `act::die_unseen`).
    let deaths = common::dead_people(ctx);
    let row = Stats {
        id: 0,
        at_ms: now,
        ticks: k.tick,
        evals: k.evals,
        motions: k.motions,
        completions: k.completions,
        percepts: k.percepts,
        deliberations: k.deliberations,
        alive_people,
        alive_animals: deer + wolves,
        births: prev.as_ref().map(|p| p.births).unwrap_or(0),
        deaths,
        max_tick_gap_ms: k.max_gap_ms,
        hits: k.hits,
        dodged: k.dodged,
        blocked: k.blocked,
        missed: k.missed,
    };
    k.max_gap_ms = 0;
    ctx.db.clock().id().update(k);
    if prev.is_some() {
        ctx.db.stats().id().update(row);
    } else {
        ctx.db.stats().insert(row);
    }
    Ok(())
}

#[cfg(test)]
mod tie_tests {
    use super::*;

    #[test]
    fn earlier_due_times_go_first() {
        for tick in 0..200 {
            let order = tie_order(vec![(30, 1), (10, 2), (20, 3), (10, 4)], tick, TIE_ACTIVITY);
            assert_eq!(&order[2..], &[3, 1], "tick {tick}: {order:?}");
            assert!(order[..2].contains(&2) && order[..2].contains(&4));
        }
    }

    #[test]
    fn a_tie_ignores_the_order_rows_came_in() {
        for tick in 0..200 {
            let a = tie_order(vec![(5, 7), (5, 3), (5, 11)], tick, TIE_MOTION);
            let b = tie_order(vec![(5, 11), (5, 7), (5, 3)], tick, TIE_MOTION);
            assert_eq!(a, b, "tick {tick}");
        }
    }

    #[test]
    fn a_tie_is_a_fair_coin_for_any_pair() {
        // Neighbouring ids, ids a cadence class apart and far apart: the lower id goes first
        // in about half the ticks, and not in a fixed pattern (runs of the same winner are short).
        for (lo, hi) in [(1u32, 2u32), (40, 44), (41, 43), (7, 90_001)] {
            let n = 20_000u64;
            let mut first = 0u64;
            let mut flips = 0u64;
            let mut last = None;
            for tick in 0..n {
                let w = tie_order(vec![(0, hi), (0, lo)], tick, TIE_ACTIVITY)[0] == lo;
                first += w as u64;
                flips += last.is_some_and(|l| l != w) as u64;
                last = Some(w);
            }
            let share = first as f64 / n as f64;
            assert!((share - 0.5).abs() < 0.02, "{lo} vs {hi}: lower first in {share}");
            let flip = flips as f64 / (n - 1) as f64;
            assert!((flip - 0.5).abs() < 0.03, "{lo} vs {hi}: winner changes in {flip} of ticks");
        }
    }

    /// The ticks of one second in which a fighter of id `id` is evaluated on the cadence.
    fn evaluated(id: u32, second: u64, every: u64) -> Vec<u64> {
        (second * 60..second * 60 + 60).filter(|&t| (cadence_turn(t, every)[(id as u64 % every) as usize] + t) % every == 0).collect()
    }

    #[test]
    fn the_cadence_keeps_each_fighters_rhythm_within_a_second() {
        for every in [2u64, 3, 4, 6, 8] {
            for second in 0..50 {
                let turn = cadence_turn(second * 60, every);
                let mut sorted = turn.clone();
                sorted.sort_unstable();
                assert_eq!(sorted, (0..every).collect::<Vec<_>>(), "a permutation of the phases");
                for id in 0..every as u32 * 3 {
                    let at = evaluated(id, second, every);
                    assert!(at.windows(2).all(|w| w[1] - w[0] == every), "every {every}, second {second}, id {id}: {at:?}");
                    assert!(at.len() as u64 >= 60 / every, "{at:?}");
                }
            }
        }
    }

    #[test]
    fn no_id_gap_leads_the_cadence() {
        // Two fighters ready in the same tick: who is evaluated first, over many seconds and
        // every ready tick of the second, for each id gap. Fixed phases gave one side 3 of 4.
        let every = 4u64;
        for gap in 1..=3u32 {
            let (lo, hi) = (40u32, 40 + gap);
            let (mut lo_first, mut hi_first) = (0u64, 0u64);
            for second in 0..4000u64 {
                for ready in (second * 60..second * 60 + 56).step_by(7) {
                    let next = |id: u32| (ready..).find(|&t| (cadence_turn(t, every)[(id as u64 % every) as usize] + t) % every == 0).unwrap();
                    match next(lo).cmp(&next(hi)) {
                        std::cmp::Ordering::Less => lo_first += 1,
                        std::cmp::Ordering::Greater => hi_first += 1,
                        std::cmp::Ordering::Equal => unreachable!("different classes"),
                    }
                }
            }
            let share = lo_first as f64 / (lo_first + hi_first) as f64;
            assert!((share - 0.5).abs() < 0.02, "gap {gap}: the lower id first in {share}");
        }
    }
}
