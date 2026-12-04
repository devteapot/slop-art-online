//! Combat on the authority (docs/COMBAT.md): the timing every combat move shares, what a use
//! was meant, accepted and did (`skill_use`), what others can see of a fighter (`fighter`),
//! what each human player perceived (`combat_seen`, through `my_combat`), and missiles.
//!
//! The rules themselves stay where they were: checks, windups and effects in the Rhai skill
//! script, starting, approaching and completing in `act.rs`, blows and defenses in
//! `act::damage`. Players and behavior graphs reach the same `act::begin`; a player's direct
//! input runs as the `act::PLAYER` node (no walking into reach: out of reach is refused).

use crate::act::{self, Resolved};
use crate::common::{self, dist, pos};
use crate::tables::*;
use living_rules::combat::{self as rules, seen, Aim};
use spacetimedb::{Identity, ReducerContext, Table, ViewContext};
use std::cell::RefCell;
use std::collections::HashMap;

/// Uses of combat skills kept per living character in `skill_use`. The rules read only the
/// newest (`open_use`, `act::dodge_too_early`), and a player's `my_skill_uses` shows them.
pub const USES_KEPT: usize = 24;
/// How long a dead character's `skill_use` rows stay after its death (ms): nothing in the
/// world reads them again (its missiles go at death, `died`), but a tool that reads a fight's
/// uses when it ends (trials' `final.json`, 20 s after a subject's death) still finds them.
/// Every finished row went out as a `skill_use_event` already.
pub const DEAD_USES_GRACE_MS: u64 = 120_000;
/// Dead characters' rows drained per housekeeping call at most (64 a second).
const DEAD_USES_PER_CALL: usize = 64;
/// How long a perceived event stays in `combat_seen` for the two involved (ms), as before
/// frames: a subscribed client reads each row once, by id, but a reader that polls (a scripted
/// player, verify-player's combat scenes) reads a second or more after the event, and 1.5 s
/// lost the dodge scene's events on a busy host. Their rows are few (a fighter's own blows and
/// those aimed at it), so the longer window costs little. A refusal stays as long
/// (`REFUSED_MS`), and a death and its witnesses longer, for the death screen. Onlookers' rows
/// stay `frame::ONLOOKER_MS` from their frame.
const SEEN_MS: u64 = 4_000;
const REFUSED_MS: u64 = 4_000;
const DEATH_SEEN_MS: u64 = 120_000;

thread_local! {
    /// Living characters a person controls (not a mind, not the database), by id: the only
    /// viewers `combat_seen` is written for. Rebuilt after a join or a death, with the stamp of
    /// the transaction that read it.
    static HUMANS: RefCell<Option<(i64, HashMap<u32, Identity>)>> = const { RefCell::new(None) };
    /// The transaction that last changed who is a player (`invalidate_humans`). A map read in
    /// it holds for it alone: if it failed, its rows were rolled back, and module memory is not
    /// (docs/PERCEPTION.md, "Module memory and rollback"), so the next transaction reads again.
    static HUMANS_CHANGED: std::cell::Cell<i64> = const { std::cell::Cell::new(i64::MIN) };
    /// Character currently mid-`act::die` (between `character.alive = false` and `remove_human`,
    /// where `combat::died` still queries `human(ctx, id)` to flush/forget the dying viewer).
    /// Keyed by transaction stamp so a failed death never leaks across transactions.
    static DYING_HUMAN: std::cell::Cell<(i64, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// Mark `id` as entering `act::die` so `regard_cache_check` knows `HUMANS` intentionally retains
/// `id` until `combat::died` calls `remove_human`.
pub(crate) fn begin_death(ctx: &ReducerContext, id: u32) {
    DYING_HUMAN.with(|d| d.set((common::stamp(ctx), id)));
}

/// Who is a player changed in this transaction (a join, a death, a hand-over).
pub fn invalidate_humans(ctx: &ReducerContext) {
    HUMANS.with(|h| *h.borrow_mut() = None);
    HUMANS_CHANGED.with(|c| c.set(common::stamp(ctx)));
}

/// Remove a dying character from the cached living-humans map in place while still marking the
/// transaction dirty (`HUMANS_CHANGED = now`), so rollback safety across transactions is preserved
/// without forcing a full living-character scan inside the same death tick.
fn remove_human(ctx: &ReducerContext, id: u32) {
    let now = common::stamp(ctx);
    DYING_HUMAN.with(|d| {
        if d.get().1 == id {
            d.set((0, 0));
        }
    });
    let prev_changed = HUMANS_CHANGED.with(|c| c.replace(now));
    HUMANS.with(|h| remove_human_entry(&mut h.borrow_mut(), prev_changed, now, id));
    if common::laws(ctx).regard_cache_check {
        let db = ctx.database_identity();
        let admin = common::world(ctx).admin;
        let fresh: HashMap<u32, Identity> = ctx
            .db
            .character()
            .alive()
            .filter(true)
            .filter(|c| !c.ai && c.controller != db && c.controller != admin)
            .map(|c| (c.id, c.controller))
            .collect();
        let cached = HUMANS.with(|h| h.borrow().as_ref().map(|(_, m)| m.clone()));
        if let Some(cached) = cached {
            let ok = cached == fresh;
            common::note_cache_check(common::CacheKind::Humans, ok);
            if !ok {
                log::error!("tick cache check: HUMANS(after remove_human={id}) cached len={} != fresh len={}", cached.len(), fresh.len());
            }
        }
    }
}

fn remove_human_entry(h: &mut Option<(i64, HashMap<u32, Identity>)>, prev_changed: i64, now: i64, id: u32) {
    if h.as_ref().is_some_and(|(read, _)| *read == prev_changed && *read != now) {
        *h = None;
        return;
    }
    if let Some((read, map)) = h.as_mut() {
        map.remove(&id);
        *read = now;
    }
}

/// Character id of a player-equivalent viewer given their identity (`perception::gone`), without
/// cloning the whole `viewers` map on every death.
pub fn viewer_id_by_identity(ctx: &ReducerContext, who: Identity) -> Option<u32> {
    human(ctx, 0);
    if let Some(id) = HUMANS.with(|h| h.borrow().as_ref().and_then(|(_, m)| m.iter().find(|(_, v)| **v == who).map(|(id, _)| *id))) {
        return Some(id);
    }
    crate::delegation::viewers(ctx).into_iter().find(|(_, v)| *v == who).map(|(id, _)| id)
}

/// The player of character `id`, if a person controls it (alive, not a mind's).
pub fn human(ctx: &ReducerContext, id: u32) -> Option<Identity> {
    let now = common::stamp(ctx);
    let changed = HUMANS_CHANGED.with(|c| c.get());
    let out = HUMANS.with(|h| {
        let mut h = h.borrow_mut();
        if h.as_ref().is_some_and(|(read, _)| *read == changed && *read != now) {
            *h = None;
        }
        let (_, map) = h.get_or_insert_with(|| {
            let db = ctx.database_identity();
            let admin = common::world(ctx).admin;
            // The living only, through the `alive` index: the dead keep their rows and grow with
            // every death, so a walk over the whole table grew with the run (the 216 gate's
            // 30-minute decline, 2026-11-23). The same characters, the same map.
            let _span = common::detail_span("combat.humans");
            (now, ctx.db.character().alive().filter(true).filter(|c| !c.ai && c.controller != db && c.controller != admin).map(|c| (c.id, c.controller)).collect())
        });
        map.get(&id).copied()
    });
    if id != 0 && common::laws(ctx).regard_cache_check {
        let mid_death = DYING_HUMAN.with(|d| d.get() == (now, id));
        if !mid_death {
            let db = ctx.database_identity();
            let admin = common::world(ctx).admin;
            let fresh = ctx.db.character().id().find(id).filter(|c| c.alive && !c.ai && c.controller != db && c.controller != admin).map(|c| c.controller);
            let ok = out == fresh;
            common::note_cache_check(common::CacheKind::Humans, ok);
            if !ok {
                log::error!("tick cache check: HUMANS(id={id}) cached {out:?} != fresh {fresh:?}");
            }
        }
    }
    out
}

/// Who perceives as a player for character `id`: its person, else the identity of a live body
/// controller session (docs/NEURAL_BODY.md; never while the `body_delegate_on` law is off). The
/// sweep, the combat feed and frames serve these; `human` keeps meaning a person.
pub fn viewer(ctx: &ReducerContext, id: u32) -> Option<Identity> {
    human(ctx, id).or_else(|| crate::delegation::viewer(ctx, id))
}

/// Every player-equivalent viewer: the people's characters (`humans`), then live body sessions.
pub fn viewers(ctx: &ReducerContext) -> Vec<(u32, Identity)> {
    let mut v = humans(ctx);
    v.extend(crate::delegation::viewers(ctx));
    v
}

/// The living characters people control, with their players' identities.
pub fn humans(ctx: &ReducerContext) -> Vec<(u32, Identity)> {
    human(ctx, 0);
    HUMANS.with(|h| h.borrow().as_ref().map(|(_, m)| m.iter().map(|(id, who)| (*id, *who)).collect()).unwrap_or_default())
}

fn any_humans(ctx: &ReducerContext) -> bool {
    human(ctx, 0);
    HUMANS.with(|h| h.borrow().as_ref().is_some_and(|(_, m)| !m.is_empty())) || !crate::delegation::viewers(ctx).is_empty()
}

/// Whether any human player or live body-controller session is active.
pub fn any_viewers(ctx: &ReducerContext) -> bool {
    any_humans(ctx)
}

// ---- what players perceive ------------------------------------------------------------

/// One perceived event (see `living_rules::combat::seen`).
#[derive(Clone, Default)]
pub struct Seen {
    pub kind: u8,
    pub actor: u32,
    pub target: u32,
    pub skill: u8,
    pub at: (f32, f32),
    pub dir: (f32, f32),
    pub amount: f32,
    pub ms: u32,
    pub note: String,
    /// The actor is not where it happened (a missile's shooter): each player is given the
    /// actor only if its character sees them, else 0 (`show`).
    pub far_actor: bool,
    /// A death by a killer the dead did not see: the dead's own row carries 0 for the target
    /// (the killer), and each onlooker the killer only if it sees them (`show`).
    pub far_target: bool,
}

/// One feed row for a viewer (no frame bookkeeping); returns its id.
pub fn feed_row(ctx: &ReducerContext, viewer: Identity, now: u64, ev: &Seen, amount: f32, keep_ms: u64) -> u64 {
    let row = ctx.db.combat_seen().insert(CombatSeen {
        id: 0,
        viewer,
        expires_ms: now + keep_ms,
        at_ms: now,
        kind: ev.kind,
        actor: ev.actor,
        target: ev.target,
        skill: ev.skill,
        x: ev.at.0,
        y: ev.at.1,
        dx: ev.dir.0,
        dy: ev.dir.1,
        amount,
        ms: ev.ms,
        note: ev.note.clone(),
    });
    // Views step 2: the same row as an event for its viewer alone, while the law is on.
    if common::laws(ctx).combat_feed_on {
        ctx.db.combat_feed().insert(CombatFeed::of(&row));
    }
    row.id
}

/// A feed row for character `id`'s player at once (the two involved, a death, a refusal).
fn insert(ctx: &ReducerContext, id: u32, viewer: Identity, now: u64, ev: &Seen, amount: f32, keep_ms: u64) {
    let row = feed_row(ctx, viewer, now, ev, amount, keep_ms);
    crate::frame::fed(id, viewer, now + keep_ms, row);
}

/// Tell every human player whose character can see `ev.at` (within its sight) what
/// happened. The two involved (actor and target) always learn of it, with the amount, at once;
/// onlookers see that it happened, not the numbers, at their next frame (`frame.rs`), except
/// a death, which leaves with the body in the same update so the client keeps the corpse.
pub fn show(ctx: &ReducerContext, now: u64, ev: Seen) {
    show_with_onlookers(ctx, now, ev, None);
}

fn show_with_onlookers(ctx: &ReducerContext, now: u64, ev: Seen, precomputed: Option<&[(u32, Identity)]>) {
    let _detail = common::detail_span("combat.show");
    if !any_humans(ctx) {
        return;
    }
    // A far actor (a missile's shooter) only to those who see them.
    let masked = |id: u32| -> std::borrow::Cow<'_, Seen> {
        let hide_actor = ev.far_actor && ev.actor != 0 && id != ev.actor && !crate::perception::sees_creature(ctx, id, ev.actor, now);
        // The dead has no body by now: its own row follows what it saw when the blow came.
        let hide_target = ev.far_target && ev.target != 0 && id != ev.target && (id == ev.actor || !crate::perception::sees_creature(ctx, id, ev.target, now));
        if hide_actor || hide_target {
            std::borrow::Cow::Owned(Seen { actor: if hide_actor { 0 } else { ev.actor }, target: if hide_target { 0 } else { ev.target }, ..ev.clone() })
        } else {
            std::borrow::Cow::Borrowed(&ev)
        }
    };
    let mut told: Vec<u32> = Vec::new();
    for id in [ev.actor, ev.target] {
        if id != 0 && !told.contains(&id) {
            if let Some(viewer) = viewer(ctx, id) {
                // The one who died keeps its death for the death screen; everyone else needs a
                // death only as it happens (the corpse).
                let keep = if ev.kind == seen::DEATH && id == ev.actor { DEATH_SEEN_MS } else { SEEN_MS };
                insert(ctx, id, viewer, now, &masked(id), ev.amount, keep);
            }
            told.push(id);
        }
    }
    let emit_onlooker = |told: &mut Vec<u32>, cid: u32, viewer: Identity| {
        if told.contains(&cid) {
            return;
        }
        // The feed's rule on every path (docs/ATTENTION_BUDGET.md "Built"): an onlooker's row goes
        // only to a viewer whose individual set holds the actor or the target; throng blows reach it
        // as `seen_throng` counts (the player side). Always true while heed does not apply to it.
        let (ind_actor, ind_target) = (crate::heed::individual(ctx, cid, ev.actor, now), ev.target != 0 && crate::heed::individual(ctx, cid, ev.target, now));
        if !ind_actor && !ind_target {
            return;
        }
        told.push(cid);
        let amount = if ev.kind == seen::LAUNCH { ev.amount } else { 0.0 };
        let mut ev = masked(cid);
        // The party in its throng stays unnamed (players under heed; never while it does not apply).
        if !ind_actor || (ev.target != 0 && !ind_target) {
            let e = ev.to_mut();
            if !ind_actor {
                e.actor = 0;
            }
            if !ind_target {
                e.target = 0;
            }
        }
        if ev.kind == seen::DEATH {
            insert(ctx, cid, viewer, now, &ev, amount, SEEN_MS);
        } else {
            crate::frame::witness(cid, viewer, &ev, amount);
        }
    };
    if let Some(onlookers) = precomputed {
        for &(cid, viewer) in onlookers {
            emit_onlooker(&mut told, cid, viewer);
        }
        return;
    }
    if ev.kind == seen::DEATH {
        common::diag(|| "sight:death_scan", 1);
    }
    let w = common::world(ctx);
    let reach = crate::perception::widest_sight(ctx, &w, now);
    let map = common::map(ctx);
    let mut target_glow: Option<f32> = None;
    for c in common::creatures_near(ctx, ev.at, reach, now) {
        if told.contains(&c.id) {
            continue;
        }
        let Some(viewer) = viewer(ctx, c.id) else { continue };
        // The onlooker's own sight, and a clear sight line to where it happened.
        if !crate::perception::in_sight_with_glow(ctx, &map, c.id, c.pos, c.facing, ev.actor, ev.at, c.dist, &w, now, &mut target_glow) {
            continue;
        }
        emit_onlooker(&mut told, c.id, viewer);
    }
}

/// Tell one character's player only (a refusal, a witness of their own death).
pub fn show_to(ctx: &ReducerContext, id: u32, now: u64, ev: Seen) {
    if let Some(viewer) = viewer(ctx, id) {
        let keep = match ev.kind {
            seen::WITNESS => DEATH_SEEN_MS,
            seen::REFUSED => REFUSED_MS,
            _ => SEEN_MS,
        };
        insert(ctx, id, viewer, now, &ev, ev.amount, keep);
    }
}

/// A player (re)takes a character (a join, a return): what its previous character perceived,
/// its death screen included, is gone from its feed.
pub fn clear_feed(ctx: &ReducerContext, viewer: Identity) {
    for id in ctx.db.combat_seen().viewer().filter(viewer).map(|r| r.id).collect::<Vec<_>>() {
        ctx.db.combat_seen().id().delete(id);
    }
}

/// Perceived events are dropped at their viewer's frame (`frame.rs`); this catches the rest
/// (rows of a module instance since replaced, of players gone): once a second, those more than
/// a second past their time (index range).
pub fn expire(ctx: &ReducerContext, now: u64) {
    let old: Vec<u64> = ctx.db.combat_seen().expires_ms().filter(..=now.saturating_sub(1_000)).map(|r| r.id).collect();
    for id in old {
        ctx.db.combat_seen().id().delete(id);
    }
}

// ---- timing ---------------------------------------------------------------------------

fn readiness(ctx: &ReducerContext, id: u32) -> Readiness {
    ctx.db.readiness().id().find(id).unwrap_or(Readiness { id, ready: Vec::new(), busy_until: 0, move_pending: false, move_dx: 0.0, move_dy: 0.0, move_run: false })
}

fn save(ctx: &ReducerContext, r: Readiness) {
    if ctx.db.readiness().id().find(r.id).is_some() {
        ctx.db.readiness().id().update(r);
    } else {
        ctx.db.readiness().insert(r);
    }
}

/// Whether `a` is a committed move under way (its `<skill>_combat()` says `committed`): a windup
/// being performed, or a dash. It runs its whole course whoever controls the body: nothing but
/// its own timing or something physical (death, a wall in a dash's way) ends it, never its
/// controller's reason going (combat minds §3.2, committed-moves).
pub fn committed(sc: &living_rules::script::Scripts, a: &Activity) -> bool {
    sc.shapes().get(&a.skill).is_some_and(|s| s.committed && (a.phase == 1 || s.aim == Aim::Dash))
}

/// What a committed move under way (`cur`) leaves the body free to start: nothing, except a dash
/// cutting in on a committed windup (as a dash cuts in on any windup). `Err` names the move.
pub fn held_by(sc: &living_rules::script::Scripts, cur: &Activity, skill: &str) -> Result<(), String> {
    if !committed(sc, cur) {
        return Ok(());
    }
    let dash = |s: &str| sc.shapes().get(s).is_some_and(|x| x.aim == Aim::Dash);
    if dash(skill) && !dash(&cur.skill) {
        return Ok(());
    }
    Err(format!("in the middle of a {}", cur.skill))
}

/// Whether a move may start now: not while a committed move runs its course (a dash may cut in
/// on a committed windup), not while another one winds up (a dodge excepted), not during the
/// recovery after a release (a dodge excepted), not before its cooldown ends.
pub fn gate(ctx: &ReducerContext, id: u32, skill: &str, cur: Option<&Activity>, now: u64) -> Result<(), String> {
    let sc = common::scripts(ctx);
    if let Some(a) = cur {
        held_by(&sc, a, skill)?;
    }
    let shapes = sc.shapes();
    let Some(shape) = shapes.get(skill).filter(|s| s.timed) else { return Ok(()) };
    // A dash may cut in anywhere; a raised guard does not hold up the next move.
    let dash = shape.aim == Aim::Dash;
    if !dash {
        if let Some(a) = cur.filter(|a| a.phase == 1 && shapes.get(&a.skill).is_some_and(|s| s.timed && s.aim != Aim::Facing)) {
            return Err(format!("already in the middle of a {}", a.skill));
        }
    }
    let Some(r) = ctx.db.readiness().id().find(id) else { return Ok(()) };
    if !dash && r.busy_until > now {
        return Err("still recovering from your last move".into());
    }
    if let Some(t) = r.ready.iter().find(|t| t.skill == skill).filter(|t| t.at_ms > now) {
        return Err(format!("{skill} is not ready yet ({:.1} s)", (t.at_ms - now) as f32 / 1000.0));
    }
    Ok(())
}

/// A move started: its cooldown runs from now.
pub fn started(ctx: &ReducerContext, id: u32, skill: &str, now: u64) {
    let cd = common::scripts(ctx).num_of("combat_cooldown", skill, 0.0).max(0.0) as u64;
    let mut r = readiness(ctx, id);
    r.ready.retain(|t| t.skill != skill && t.at_ms > now);
    if cd > 0 {
        r.ready.push(Ready { skill: skill.into(), from_ms: now, at_ms: now + cd });
    }
    save(ctx, r);
}

/// A move released: the recovery after it. Returns when it ends.
pub fn recovering(ctx: &ReducerContext, id: u32, skill: &str, now: u64) -> u64 {
    let _detail = common::detail_span("combat.recovering");
    let rec = common::scripts(ctx).num_of("combat_recover", skill, 0.0).max(0.0) as u64;
    let until = now + rec;
    if rec > 0 {
        let mut r = readiness(ctx, id);
        r.busy_until = r.busy_until.max(until);
        save(ctx, r);
    }
    until
}

/// A player moved while rooted in a move: the movement waits until the move ends.
pub fn defer_move(ctx: &ReducerContext, id: u32, dx: f32, dy: f32, run: bool) {
    let mut r = readiness(ctx, id);
    r.move_pending = true;
    r.move_dx = dx;
    r.move_dy = dy;
    r.move_run = run;
    save(ctx, r);
}

/// The movement a player asked for while rooted, once the move is over.
pub fn resume_move(ctx: &ReducerContext, id: u32, now: u64) {
    let Some(mut r) = ctx.db.readiness().id().find(id).filter(|r| r.move_pending) else { return };
    r.move_pending = false;
    let (dx, dy, run) = (r.move_dx, r.move_dy, r.move_run);
    ctx.db.readiness().id().update(r);
    // Only for a body a person plays now (one handed back to its mind meanwhile drops it), or one a
    // body controller drives under a delegated leaf (docs/NEURAL_BODY.md).
    if ctx.db.character().id().find(id).is_none_or(|c| c.ai && !crate::delegation::driving(ctx, id)) {
        return;
    }
    let dir = (dx != 0.0 || dy != 0.0).then_some((dx, dy));
    if let Err(e) = crate::motion::intent(ctx, id, dir, run, || act::walk_speed(ctx, id, now), now) {
        log::debug!("resume move {id}: {e}");
    }
}

/// Whether a player's movement must wait: a rooted move winds up, a dash dashes, or a committed
/// move runs its course (the same rule a graph's change of mind meets, `committed`).
pub fn rooted_now(ctx: &ReducerContext, id: u32) -> bool {
    let Some(a) = ctx.db.activity().id().find(id) else { return false };
    // A dash that can no longer end holds nothing: it is broken off (`act::unstick`).
    if act::unstick(ctx, &a, common::now_ms(ctx)) {
        return false;
    }
    let sc = common::scripts(ctx);
    committed(&sc, &a) || (a.node == act::PLAYER && sc.combat(&a.skill).is_some_and(|s| (a.phase == 1 && s.rooted) || s.aim == Aim::Dash))
}

// ---- what others see of a fighter ---------------------------------------------------------

fn fighter(ctx: &ReducerContext, id: u32, now: u64) -> Fighter {
    ctx.db.fighter().id().find(id).unwrap_or_else(|| Fighter { id, band: band_now(ctx, id, now), act: 0, act_ms: 0, release_ms: 0, until_ms: 0, target: 0, aim_x: 0.0, aim_y: 0.0 })
}

fn put_fighter(ctx: &ReducerContext, f: Fighter) {
    crate::frame::fought(f.id);
    match ctx.db.fighter().id().find(f.id) {
        Some(old) if old == f => {}
        Some(_) => {
            ctx.db.fighter().id().update(f);
        }
        None => {
            ctx.db.fighter().insert(f);
        }
    }
}

fn band_now(ctx: &ReducerContext, id: u32, now: u64) -> u8 {
    ctx.db.vitals().id().find(id).map_or(4, |v| rules::band(common::needs(&v, now).hp, v.max_hp))
}

/// A move under way: what it is, its timing and where it faces.
#[allow(clippy::too_many_arguments)]
pub fn set_act(ctx: &ReducerContext, id: u32, skill: &str, now: u64, release_ms: u64, until_ms: u64, target: u32, aim: (f32, f32)) {
    let mut f = fighter(ctx, id, now);
    f.act = common::scripts(ctx).shapes().code(skill);
    f.act_ms = now;
    f.release_ms = release_ms;
    f.until_ms = until_ms;
    f.target = target;
    f.aim_x = aim.0;
    f.aim_y = aim.1;
    put_fighter(ctx, f);
}

/// The move ends (or its recovery is now known) at `until`.
pub fn act_until(ctx: &ReducerContext, id: u32, until: u64) {
    if let Some(mut f) = ctx.db.fighter().id().find(id) {
        if f.until_ms != until {
            f.until_ms = until;
            crate::frame::fought(id);
            ctx.db.fighter().id().update(f);
        }
    }
}

/// Health changed (a blow, a heal): the band others see follows, written only when it moves;
/// a first blow gives the character its `fighter` row.
pub fn refresh_band(ctx: &ReducerContext, id: u32, now: u64) {
    let _detail = common::detail_span("combat.band");
    crate::perception::health_moved(ctx, id, now);
    let b = band_now(ctx, id, now);
    match ctx.db.fighter().id().find(id) {
        Some(mut f) if f.band != b => {
            f.band = b;
            ctx.db.fighter().id().update(f);
        }
        Some(_) => {}
        None => {
            let mut f = fighter(ctx, id, now);
            f.band = b;
            crate::frame::fought(id);
            ctx.db.fighter().insert(f);
        }
    }
}

/// Once a second: bands follow healing and wasting between blows.
pub fn housekeeping(ctx: &ReducerContext, now: u64) {
    let rows: Vec<Fighter> = ctx.db.fighter().iter().collect();
    for f in rows {
        let b = band_now(ctx, f.id, now);
        if b != f.band {
            crate::perception::health_moved(ctx, f.id, now);
            ctx.db.fighter().id().update(Fighter { band: b, ..f });
        }
    }
}

// ---- what a use was meant, accepted and did ---------------------------------------------

/// An attempt: what was asked, before the rules weigh it.
pub fn attempt(ctx: &ReducerContext, actor: u32, skill: &str, source: &str, target: u32, aim: (f32, f32), now: u64) -> u64 {
    let row = ctx.db.skill_use().insert(SkillUse { id: 0, actor, skill: skill.into(), source: source.into(), at_ms: now, target, aim_x: aim.0, aim_y: aim.1, accepted_ms: 0, released_ms: 0, outcome: String::new(), outcome_ms: 0 });
    let mut rows: Vec<SkillUse> = ctx.db.skill_use().actor().filter(actor).collect();
    if rows.len() > USES_KEPT {
        rows.sort_unstable_by_key(|u| u.id);
        for u in rows.drain(..rows.len() - USES_KEPT) {
            ctx.db.skill_use().id().delete(u.id);
            if unfinished(&u) {
                sent(ctx, "trimmed", u, now);
            }
        }
    }
    row.id
}

/// A row that never had its outcome event: no outcome yet, or a missile still in flight.
fn unfinished(u: &SkillUse) -> bool {
    u.outcome.is_empty() || u.outcome == IN_FLIGHT
}

const IN_FLIGHT: &str = "in flight";

/// Send a `skill_use` row's state to exporters (`skill_use_event`).
pub fn sent(ctx: &ReducerContext, why: &str, u: SkillUse, now: u64) {
    ctx.db.skill_use_event().insert(SkillUseEvent { why: why.into(), sent_ms: now, skill_use: u });
}

/// A character died: its `skill_use` rows go after [`DEAD_USES_GRACE_MS`].
pub fn uses_died(ctx: &ReducerContext, actor: u32, now: u64) {
    if ctx.db.skill_use().actor().filter(actor).next().is_none() {
        return;
    }
    ctx.db.dead_skill_use_due().actor().delete(actor);
    ctx.db.dead_skill_use_due().insert(DeadSkillUseDue { actor, due_ms: now + DEAD_USES_GRACE_MS });
}

/// Once a second: the `skill_use` rows of the dead whose grace is over go, by index (rows that
/// never had an outcome event are sent first, "drained"). Reads only the due rows.
pub fn drain_dead_uses(ctx: &ReducerContext, now: u64) {
    let _timer = common::span("housekeeping.dead_uses");
    let due: Vec<u32> = ctx.db.dead_skill_use_due().due_ms().filter(..=now).take(DEAD_USES_PER_CALL).map(|d| d.actor).collect();
    for actor in due {
        for u in ctx.db.skill_use().actor().filter(actor).filter(unfinished) {
            sent(ctx, "drained", u, now);
        }
        ctx.db.skill_use().actor().delete(actor);
        ctx.db.dead_skill_use_due().actor().delete(actor);
    }
}

fn open_use(ctx: &ReducerContext, actor: u32, skill: &str) -> Option<SkillUse> {
    ctx.db.skill_use().actor().filter(actor).filter(|u| u.skill == skill && u.outcome.is_empty()).max_by_key(|u| u.id)
}

fn open_accepted(ctx: &ReducerContext, actor: u32, skill: &str) -> Option<SkillUse> {
    ctx.db.skill_use().actor().filter(actor).filter(|u| u.skill == skill && u.accepted_ms != 0 && u.outcome.is_empty()).max_by_key(|u| u.id)
}

/// The rules accepted it: the windup (or dash) starts. A graph's or act's use is recorded
/// from here (its refusals go back to its graph leaf or act, as before).
pub fn accepted(ctx: &ReducerContext, a: &Activity, now: u64) {
    let source = match a.node {
        act::PLAYER => {
            if crate::delegation::viewer(ctx, a.id).is_some() {
                crate::delegation::SOURCE
            } else {
                "player"
            }
        }
        act::ACT => "act",
        _ => "graph",
    };
    let mut u = match open_use(ctx, a.id, &a.skill).filter(|u| u.accepted_ms == 0) {
        Some(u) => u,
        None => {
            let creature = if a.target.class == 3 { a.target.id as u32 } else { 0 };
            let id = attempt(ctx, a.id, &a.skill, source, creature, (a.target.x, a.target.y), now);
            match ctx.db.skill_use().id().find(id) {
                Some(u) => u,
                None => return,
            }
        }
    };
    u.accepted_ms = now;
    ctx.db.skill_use().id().update(u);
    // Seen by its victim, a move counts toward the fast lane's repeat trigger (never told).
    crate::fast::move_started(ctx, a, now);
}

pub fn released(ctx: &ReducerContext, actor: u32, skill: &str, now: u64) {
    let _detail = common::detail_span("combat.released");
    if let Some(mut u) = open_accepted(ctx, actor, skill) {
        u.released_ms = now;
        ctx.db.skill_use().id().update(u);
    }
}

/// What happened (or why it was refused or broken off).
pub fn outcome(ctx: &ReducerContext, actor: u32, skill: &str, text: &str, now: u64) {
    let _detail = common::detail_span("combat.outcome");
    if let Some(mut u) = open_accepted(ctx, actor, skill) {
        u.outcome = if text.is_empty() { "done".into() } else { text.chars().take(200).collect() };
        u.outcome_ms = now;
        let u = ctx.db.skill_use().id().update(u);
        sent(ctx, "outcome", u, now);
    }
}

/// A use's outcome by its id. Empty text is a missile's launch (`launch` writes "in flight"
/// next): no outcome event until the missile's own.
fn outcome_of(ctx: &ReducerContext, use_id: u64, text: &str, now: u64) {
    if let Some(mut u) = ctx.db.skill_use().id().find(use_id) {
        u.outcome = text.chars().take(200).collect();
        u.outcome_ms = now;
        let u = ctx.db.skill_use().id().update(u);
        if !text.is_empty() {
            sent(ctx, "outcome", u, now);
        }
    }
}

// ---- missiles ------------------------------------------------------------------------------

/// Sweep cadence: every tick (the performance contract's 60 Hz combat).
const SWEEP_MS: u64 = 16;

/// Loose a missile from `from` along `dir` (unit).
pub fn launch(ctx: &ReducerContext, owner: u32, skill: &str, from: (f32, f32), dir: (f32, f32), spec: rules::MissileSpec, now: u64) {
    let use_id = open_accepted(ctx, owner, skill).map_or(0, |u| u.id);
    // It leaves from just in front of the body, so it does not strike its owner.
    let start = (from.0 + dir.0 * 0.5, from.1 + dir.1 * 0.5);
    ctx.db.missile().insert(Missile { id: 0, owner, skill: skill.into(), x: start.0, y: start.1, t_ms: now, dx: dir.0, dy: dir.1, speed: spec.speed, left: spec.range - 0.5, radius: spec.radius, next_ms: now + SWEEP_MS, use_id });
    show(ctx, now, Seen { kind: seen::LAUNCH, actor: owner, skill: common::scripts(ctx).shapes().code(skill), at: start, dir, amount: spec.speed, ms: ((spec.range - 0.5) / spec.speed * 1000.0) as u32, ..Default::default() });
    if use_id != 0 {
        outcome_of(ctx, use_id, "", now);
        if let Some(mut u) = ctx.db.skill_use().id().find(use_id) {
            u.outcome = IN_FLIGHT.into();
            ctx.db.skill_use().id().update(u);
        }
    }
}

/// Move every due missile along its path since its last sweep and strike the first body
/// (or wall) it meets.
pub fn missiles(ctx: &ReducerContext, now: u64) {
    let due: Vec<Missile> = ctx.db.missile().next_ms().filter(..=now).collect();
    if due.is_empty() {
        return;
    }
    let map = common::map(ctx);
    let sc = common::scripts(ctx);
    for due_m in due {
        // An earlier strike in this same sweep may have killed this missile's owner, and a death
        // deletes the dead one's missiles (`died`): re-read it, so a gone missile is skipped
        // rather than updated (which panicked and rolled the whole tick back).
        let Some(mut m) = ctx.db.missile().id().find(due_m.id) else { continue };
        let step = (m.speed * now.saturating_sub(m.t_ms) as f32 / 1000.0).min(m.left);
        let a = (m.x, m.y);
        let b = (m.x + m.dx * step, m.y + m.dy * step);
        // The first creature along the step (its body radius added to the missile's).
        let mid = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
        let mut first: Option<(f32, u32, (f32, f32))> = None;
        for c in common::creatures_near(ctx, mid, step * 0.5 + m.radius + 1.0, now) {
            if c.id == m.owner {
                continue;
            }
            if let Some(t) = rules::sweep(a, b, c.pos, m.radius + rules::body_radius(&c.kind)) {
                if first.is_none_or(|(ft, _, _)| t < ft) {
                    first = Some((t, c.id, c.pos));
                }
            }
        }
        // A wall, rock or shut gate before it stops the missile there.
        let wall = wall_along(&map, a, b);
        match (first, wall) {
            (Some((t, victim, _)), w) if w.is_none_or(|wt| t <= wt) => {
                let at = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                ctx.db.missile().id().delete(m.id);
                strike(ctx, &m, victim, at, now);
            }
            (_, Some(wt)) => {
                let at = (a.0 + (b.0 - a.0) * wt, a.1 + (b.1 - a.1) * wt);
                ctx.db.missile().id().delete(m.id);
                show(ctx, now, Seen { kind: seen::IMPACT, actor: m.owner, skill: sc.shapes().code(&m.skill), at, dir: (m.dx, m.dy), far_actor: true, ..Default::default() });
                outcome_of(ctx, m.use_id, "struck a wall", now);
                act::missile_told(ctx, m.owner, &m.skill, 0, act::Far::Wall, at, None, now);
            }
            _ => {
                m.left -= step;
                if m.left <= 0.01 {
                    ctx.db.missile().id().delete(m.id);
                    show(ctx, now, Seen { kind: seen::IMPACT, actor: m.owner, skill: sc.shapes().code(&m.skill), at: b, dir: (m.dx, m.dy), far_actor: true, ..Default::default() });
                    outcome_of(ctx, m.use_id, "hit nothing", now);
                    act::missile_told(ctx, m.owner, &m.skill, 0, act::Far::Nothing, b, None, now);
                } else {
                    m.x = b.0;
                    m.y = b.1;
                    m.t_ms = now;
                    m.next_ms = now + SWEEP_MS;
                    ctx.db.missile().id().update(m);
                }
            }
        }
    }
}

/// Where along `a → b` (fraction) a missile first meets a tile it cannot fly through.
fn wall_along(map: &living_rules::map::Map, a: (f32, f32), b: (f32, f32)) -> Option<f32> {
    let len = dist(a, b);
    let n = (len / 0.25).ceil().max(1.0) as u32;
    (1..=n).map(|i| i as f32 / n as f32).find(|t| {
        let p = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        !map.passable_missile(p.0, p.1)
    })
}

/// A missile reached a creature: the skill's `_hit` effects apply to it, through the same
/// blow and defense rules as any other (a dodge lets it pass, a guard in front takes most).
fn strike(ctx: &ReducerContext, m: &Missile, victim: u32, at: (f32, f32), now: u64) {
    let sc = common::scripts(ctx);
    let code = sc.shapes().code(&m.skill);
    // A dash that evades (a dodge) lets it pass through, but it is spent all the same.
    if ctx.db.activity().id().find(victim).is_some_and(|a| sc.combat(&a.skill).is_some_and(|s| s.evades)) {
        show(ctx, now, Seen { kind: seen::DODGED, actor: m.owner, target: victim, skill: code, at, dir: (m.dx, m.dy), far_actor: true, ..Default::default() });
        show(ctx, now, Seen { kind: seen::IMPACT, actor: m.owner, target: 0, skill: code, at, dir: (m.dx, m.dy), far_actor: true, ..Default::default() });
        outcome_of(ctx, m.use_id, "dodged", now);
        act::missile_told(ctx, m.owner, &m.skill, victim, act::Far::Dodged, at, None, now);
        return;
    }
    let effects = match act::missile_effects(ctx, m.owner, &m.skill, victim, now) {
        Ok(e) => e,
        Err(why) => {
            show(ctx, now, Seen { kind: seen::IMPACT, actor: m.owner, target: victim, skill: code, at, dir: (m.dx, m.dy), far_actor: true, ..Default::default() });
            outcome_of(ctx, m.use_id, &why, now);
            act::missile_told(ctx, m.owner, &m.skill, victim, act::Far::Refused(&why), at, None, now);
            return;
        }
    };
    show(ctx, now, Seen { kind: seen::IMPACT, actor: m.owner, target: victim, skill: code, at, dir: (m.dx, m.dy), far_actor: true, ..Default::default() });
    // The blow comes from behind the missile's path.
    let from = (at.0 - m.dx * 2.0, at.1 - m.dy * 2.0);
    // The one struck as the shooter perceives them, read before the blow (a kill removes the body,
    // and the far label reads distance): the shooter's own record (`my_skill_uses`) and its line.
    let seen = ctx.db.character().id().find(m.owner).map(|c| common::label_for(ctx, &c, victim)).unwrap_or_else(|| "someone".into());
    let called = sc.missile_called(&m.skill);
    let mut dealt = String::new();
    for e in effects {
        if let living_rules::script::Effect::Damage { amount } = e {
            dealt = act::damage(ctx, m.owner, victim, amount, &m.skill, Some(&called), from, now);
        }
    }
    outcome_of(ctx, m.use_id, &format!("struck {seen}: {dealt}"), now);
    let killed = ctx.db.character().id().find(victim).is_some_and(|v| !v.alive);
    act::missile_told(ctx, m.owner, &m.skill, victim, if killed { act::Far::Killed } else if dealt.is_empty() { act::Far::Struck("it did no harm") } else { act::Far::Struck(&dealt) }, at, Some(&seen), now);
}

/// A death: everyone who could see it is told, and the one who died learns who saw it.
/// `unseen`: the dead did not see its killer (a shooter out of its sight): its own death row
/// carries no killer (0), and an onlooker's carries the killer only if it sees them.
/// Reuses `sight` resolved during `perceive::witnessed_death` when available.
pub fn died(ctx: &ReducerContext, id: u32, killer: u32, at: (f32, f32), now: u64, unseen: bool, sight: Option<&crate::perceive::DeathWitnesses>) {
    let _detail = common::detail_span("combat.died");
    show_with_onlookers(ctx, now, Seen { kind: seen::DEATH, actor: id, target: killer, at, far_target: unseen, ..Default::default() }, sight.and_then(|s| s.human_onlookers.as_deref()));
    let dead_viewer = human(ctx, id);
    if let Some(viewer) = dead_viewer {
        let feed_on = common::laws(ctx).combat_feed_on;
        let emit_witness = |cid: u32, cpos: (f32, f32)| {
            let row = ctx.db.combat_seen().insert(CombatSeen {
                id: 0,
                viewer,
                expires_ms: now + DEATH_SEEN_MS,
                at_ms: now,
                kind: seen::WITNESS,
                actor: cid,
                target: id,
                skill: 0,
                x: cpos.0,
                y: cpos.1,
                dx: 0.0,
                dy: 0.0,
                amount: 0.0,
                ms: 0,
                note: String::new(),
            });
            if feed_on {
                ctx.db.combat_feed().insert(CombatFeed::of(&row));
            }
            crate::frame::fed(id, viewer, now + DEATH_SEEN_MS, row.id);
        };
        if let Some(all) = sight.and_then(|s| s.all_witnesses.as_deref()) {
            for &(cid, cpos) in all {
                emit_witness(cid, cpos);
            }
        } else {
            common::diag(|| "sight:death_scan", 1);
            let w = common::world(ctx);
            let r = crate::perception::widest_sight(ctx, &w, now);
            let map = common::map(ctx);
            let senses_reader = common::SensesReader::new(ctx, &w, now);
            let mut target_glow: Option<f32> = None;
            for c in common::creatures_near(ctx, at, r, now) {
                if c.id == id || !crate::perception::in_sight_with_readers(ctx, &map, &senses_reader, c.id, c.pos, c.facing, id, at, c.dist, &w, now, &mut target_glow) {
                    continue;
                }
                emit_witness(c.id, c.pos);
            }
        }
    }
    ctx.db.fighter().id().delete(id);
    crate::frame::fought(id);
    ctx.db.readiness().id().delete(id);
    if ctx.db.missile().count() > 0 {
        for m in ctx.db.missile().iter().filter(|m| m.owner == id).map(|m| m.id).collect::<Vec<_>>() {
            ctx.db.missile().id().delete(m);
        }
    }
    if let Some(viewer) = dead_viewer {
        crate::perception::forget(ctx, id, viewer);
    }
    crate::perception::gone(ctx, id);
    remove_human(ctx, id);
}

// ---- the rules' numbers for clients ------------------------------------------------------

/// Rewrite `skill_card` from a skill script: one row per combat skill (a person's numbers,
/// as a newcomer has them), with its code, its place on the bar and how it is aimed. Rows of
/// skills the script no longer has go.
pub fn cards(ctx: &ReducerContext, sc: &living_rules::script::Scripts) {
    let shapes = sc.shapes();
    for old in ctx.db.skill_card().iter().filter(|c| shapes.get(&c.skill).is_none()).map(|c| c.skill).collect::<Vec<_>>() {
        ctx.db.skill_card().skill().delete(old);
    }
    for (skill, shape) in shapes.iter() {
        let c = living_rules::script::SkillCtx { actor: living_rules::script::ActorFacts { kind: "person".into(), stamina: 100.0, focus: 100.0, ..Default::default() }, skill: skill.to_string(), qty: shape.hold_ms, ..Default::default() };
        let missile = if shape.missile { sc.missile(skill, &c).ok() } else { None };
        let timing = sc.timing(skill).unwrap_or_default();
        let reach = match (missile, shape.aim) {
            (Some(m), _) => m.range,
            (None, Aim::Dash) => sc.num_of(&format!("{skill}_dist"), "person", 0.0) as f32,
            _ => sc.skills().get(skill).map_or(0.0, |k| k.reach) + if shape.melee { sc.num_of("lunge", "person", 0.0) as f32 } else { 0.0 },
        };
        let card = SkillCard {
            skill: skill.to_string(),
            slot: shapes.bar().iter().position(|b| b == skill).map_or(NOT_ON_BAR, |i| i as u8),
            cost: sc.num_of("combat_cost", skill, 0.0) as f32,
            windup_ms: timing.windup_ms,
            recover_ms: timing.recover_ms,
            cooldown_ms: timing.cooldown_ms,
            reach,
            code: shape.code,
            aim: shape.aim.as_str().into(),
            radius: missile.map_or(0.0, |m| m.radius),
            arc: shape.arc,
            needs: shape.needs.join(","),
            knows: shape.knows.join(","),
            pool: sc.text_of("combat_pool", skill).filter(|p| !p.is_empty()).unwrap_or_else(|| "stamina".into()),
        };
        if ctx.db.skill_card().skill().find(card.skill.clone()).is_some() {
            ctx.db.skill_card().skill().update(card);
        } else {
            ctx.db.skill_card().insert(card);
        }
    }
}

/// `skill_card.slot` of a combat skill that is not on the bar.
pub const NOT_ON_BAR: u8 = u8::MAX;

// ---- the player's skill input ------------------------------------------------------------

/// Use a skill on the bar (the rules' `skill_bar()`; `skill_card.slot`): `target` is the creature
/// aimed at (0 for none: a heal then means yourself), `(x, y)` the ground point aimed at
/// (tiles; skillshots fly that way, a dodge dashes that way, a guard faces it). The attempt,
/// whether the rules accepted it, and what happened are recorded in `skill_use`; a refusal is
/// told back through `my_combat` (`REFUSED`), so the reducer itself succeeds.
#[spacetimedb::reducer]
pub fn use_skill(ctx: &ReducerContext, skill: String, target: u32, x: f32, y: f32) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    // A person's character, or one a body controller drives under a delegated leaf, the skill within
    // the leaf's scope (docs/NEURAL_BODY.md): the same checks, budget, costs and outcomes.
    let (me, driver) = crate::delegation::input_for(ctx, Some(&skill))?;
    let _det = if driver == crate::delegation::Driver::Player { crate::det::player_input(ctx, Some(me.id)) } else { None };
    let sc = common::scripts(ctx);
    let Some(shape) = sc.combat(&skill).filter(|_| sc.shapes().on_bar(&skill)) else {
        return Err(format!("{skill} is not on the skill bar"));
    };
    if !x.is_finite() || !y.is_finite() {
        return Err("aim must be finite".into());
    }
    let now = common::now_ms(ctx);
    if !crate::motion::spend_input(ctx, me.id, now) {
        return Err("too many inputs".into());
    }
    let source = if driver == crate::delegation::Driver::Body { crate::delegation::SOURCE } else { "player" };
    let use_id = attempt(ctx, me.id, &skill, source, target, (x, y), now);
    let refuse = |why: String| {
        outcome_of(ctx, use_id, &format!("refused: {why}"), now);
        let at = ctx.db.body().id().find(me.id).map(|b| pos(&b, now)).unwrap_or((x, y));
        show_to(ctx, me.id, now, Seen { kind: seen::REFUSED, actor: me.id, target, skill: shape.code, at, note: why.chars().take(120).collect(), ..Default::default() });
        Ok(())
    };
    let Some(body) = ctx.db.body().id().find(me.id) else { return refuse("you have no body".into()) };
    let here = pos(&body, now);
    let aim = rules::unit(x - here.0, y - here.1);
    // How the rules say the skill is aimed (its `<skill>_combat()`), not which skill it is.
    let resolved = match shape.aim {
        Aim::Creature => match creature(ctx, target, now) {
            Some(t) => t,
            None => return refuse(format!("no one there to {skill}")),
        },
        Aim::SelfOrAlly => match if target == 0 { creature(ctx, me.id, now) } else { creature(ctx, target, now) } {
            Some(t) => t,
            None => return refuse(format!("no one there to {skill}")),
        },
        Aim::Point => {
            let Some(d) = aim.or_else(|| creature(ctx, target, now).and_then(|t| rules::unit(t.at.0 - here.0, t.at.1 - here.1))) else { return refuse("aim somewhere".into()) };
            Resolved::point((here.0 + d.0 * 4.0, here.1 + d.1 * 4.0))
        }
        Aim::Facing => {
            // Unaimed, a guard goes up the way the body faces (its held look), not its travel.
            let f = common::facing_at(&body, now);
            Resolved::point(aim.map_or((here.0 + f.cos(), here.1 + f.sin()), |d| (here.0 + d.0, here.1 + d.1)))
        }
        // A dash goes the way it is aimed, else away from what is coming.
        Aim::Dash | Aim::None => aim.map_or_else(Resolved::none, |d| Resolved::point((here.0 + d.0, here.1 + d.1))),
    };
    // Taking the controls: the plan becomes waiting, as for movement (a body controller acts within
    // the plan's delegated step instead). A walk under way resumes once a rooting move or a dash is over.
    if driver == crate::delegation::Driver::Player {
        crate::player_controls(ctx, me.id, now)?;
    }
    let mut deferred = false;
    if (shape.rooted || shape.aim == Aim::Dash) && !rooted_now(ctx, me.id) {
        if let Some(st) = ctx.db.steer().id().find(me.id).filter(|st| st.goal == crate::motion::GOAL_DIRECTION) {
            defer_move(ctx, me.id, st.gx, st.gy, st.flags & crate::motion::FLAG_RUN != 0);
            deferred = true;
        }
    }
    // A guard is held until let go, at most as long as the rules allow.
    let qty = shape.hold_ms;
    match act::begin(ctx, me.id, act::PLAYER, 0, &skill, resolved, "", qty, "", "", ("", 0), (0, 0, 0), None, Default::default(), now) {
        Ok(()) => Ok(()),
        Err(why) => {
            // Nothing started, so the walk under way simply goes on.
            if let Some(mut r) = ctx.db.readiness().id().find(me.id).filter(|r| deferred && r.move_pending) {
                r.move_pending = false;
                ctx.db.readiness().id().update(r);
            }
            refuse(why)
        }
    }
}

/// Let go of a held skill (the guard).
#[spacetimedb::reducer]
pub fn release_skill(ctx: &ReducerContext, skill: String) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    // Letting go is always within scope (docs/NEURAL_BODY.md).
    let (me, driver) = crate::delegation::input_for(ctx, None)?;
    let _det = if driver == crate::delegation::Driver::Player { crate::det::player_input(ctx, Some(me.id)) } else { None };
    let now = common::now_ms(ctx);
    if let Some(a) = ctx.db.activity().id().find(me.id).filter(|a| a.skill == skill && a.node == act::PLAYER) {
        act::let_go(ctx, a, now);
    }
    Ok(())
}

/// A creature as a target, if it has a body.
fn creature(ctx: &ReducerContext, id: u32, now: u64) -> Option<Resolved> {
    if id == 0 {
        return None;
    }
    let c = ctx.db.character().id().find(id).filter(|c| c.alive)?;
    let b = ctx.db.body().id().find(id)?;
    Some(Resolved { class: 3, id: id as u64, at: pos(&b, now), kind: c.kind, name: c.name })
}

// ---- views for the controller -------------------------------------------------------------

/// What my character perceived of fights, for the next few seconds (my viewer rows only).
#[spacetimedb::view(accessor = my_combat, public)]
pub fn my_combat(ctx: &ViewContext) -> Vec<CombatSeen> {
    ctx.db.combat_seen().viewer().filter(ctx.sender()).collect()
}

/// My characters' cooldowns and recovery.
#[spacetimedb::view(accessor = my_readiness, public)]
pub fn my_readiness(ctx: &ViewContext) -> Vec<Readiness> {
    crate::perception::living(ctx).and_then(|c| ctx.db.readiness().id().find(c.id)).into_iter().collect()
}

/// My characters' recent combat skill uses: what I tried, what the rules accepted and what
/// happened.
#[spacetimedb::view(accessor = my_skill_uses, public)]
pub fn my_skill_uses(ctx: &ViewContext) -> Vec<SkillUse> {
    crate::perception::living(ctx).map(|c| ctx.db.skill_use().actor().filter(c.id).collect()).unwrap_or_default()
}

#[cfg(test)]
mod committed_tests {
    use super::{committed, held_by};
    use crate::tables::{Activity, TargetRef};

    fn act(skill: &str, phase: u8) -> Activity {
        Activity { id: 1, skill: skill.into(), phase, node: 3, revision: 1, target: TargetRef { class: 0, id: 0, x: 0.0, y: 0.0 }, item: String::new(), qty: 0, started_ms: 0, ends_ms: 0, label: String::new(), text: String::new(), topic: String::new(), victim: 0, want: String::new(), want_qty: 0, offer: 0, record: 0 }
    }

    #[test]
    fn a_committed_move_holds_the_body_but_a_dash_cuts_in_on_a_windup() {
        let sc = living_rules::script::Scripts::new(crate::seed::SKILLS).expect("shipped script");
        // A windup being performed and a dash are committed; walking into reach is not, nor a guard.
        assert!(committed(&sc, &act("strike", 1)) && committed(&sc, &act("attack", 1)) && committed(&sc, &act("dodge", 0)) && committed(&sc, &act("jump", 0)));
        assert!(committed(&sc, &act("throw", 1)));
        assert!(!committed(&sc, &act("strike", 0)) && !committed(&sc, &act("block", 1)) && !committed(&sc, &act("goto", 0)));
        // Nothing starts over a committed move but a dash over a windup.
        assert!(held_by(&sc, &act("dodge", 0), "block").is_err() && held_by(&sc, &act("dodge", 0), "wait").is_err() && held_by(&sc, &act("dodge", 0), "jump").is_err());
        assert_eq!(held_by(&sc, &act("strike", 1), "goto").unwrap_err(), "in the middle of a strike");
        assert!(held_by(&sc, &act("strike", 1), "dodge").is_ok() && held_by(&sc, &act("attack", 1), "jump").is_ok());
        // What is not committed holds nothing.
        assert!(held_by(&sc, &act("block", 1), "strike").is_ok() && held_by(&sc, &act("strike", 0), "wait").is_ok());
    }

    #[test]
    fn a_world_that_makes_a_dodge_uncommitted_lets_it_be_broken_off() {
        // The world's own laws (`floors::compose`): the dodge is no longer committed, so a guard,
        // a wait (a graph's next branch) or a player's movement no longer waits on it; a jump is.
        let src = living_rules::floors::compose(crate::seed::SKILLS, "fn dodge_combat() { let s = base_dodge_combat(); s.committed = false; s }").unwrap();
        let sc = living_rules::script::Scripts::new(&src).expect("composed script");
        assert!(!committed(&sc, &act("dodge", 0)) && committed(&sc, &act("jump", 0)));
        assert!(held_by(&sc, &act("dodge", 0), "block").is_ok() && held_by(&sc, &act("dodge", 0), "wait").is_ok());
        assert!(held_by(&sc, &act("jump", 0), "block").is_err());
    }

    #[test]
    fn remove_human_drops_stale_map_after_prior_dirty_tx_rollback() {
        let mut map = super::HashMap::new();
        map.insert(5, super::Identity::from_byte_array([5; 32]));
        map.insert(6, super::Identity::from_byte_array([6; 32]));
        let mut h = Some((10, map));
        // Tx 20 removes 5 in place (dirty at 20), then rolls back.
        super::remove_human_entry(&mut h, 0, 20, 5);
        assert_eq!(h.as_ref().map(|(r, m)| (*r, m.contains_key(&5), m.contains_key(&6))), Some((20, false, true)));
        // Tx 30 removes 6 before reading; prior dirty tx 20 != 30 must clear the map instead of
        // carrying over rolled-back removal of 5.
        super::remove_human_entry(&mut h, 20, 30, 6);
        assert!(h.is_none());
    }
}
