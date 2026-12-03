//! Perception: what witnesses experience, speech, and requests for the mind to deliberate.
//! Only characters within sight/hearing of an event receive a percept; the mind never
//! reads world tables for its characters' context.

use crate::tables::*;
use crate::common::{self, dist, direction, pos};
use serde_json::{json, Map as JMap, Value};
use spacetimedb::{ReducerContext, Table};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

/// Experiences kept per character (older ones leave the hot window).
const WINDOW: usize = 400;

/// Rollback-safe per-observer cache of `experience` row IDs for `told_inner`'s `WINDOW` prune
/// (`BTreeMap`: no `RandomState`). Across transactions, a single O(1) `experience().id().find`
/// of `probe` (an uncommitted insert from the prior transaction) verifies atomically whether the
/// prior transaction committed; on rollback (or if `probe` was cleared), every observer touched
/// in that transaction is dropped and reloaded from SpacetimeDB on its next `window_due`.
struct ExpIdCache {
    tx: i64,
    dirty: BTreeSet<u32>,
    probe: Option<(u32, u64)>,
    ids: BTreeMap<u32, Vec<u64>>,
}

impl ExpIdCache {
    const fn new() -> Self {
        Self { tx: 0, dirty: BTreeSet::new(), probe: None, ids: BTreeMap::new() }
    }

    fn sync_with(&mut self, now_tx: i64, probe_exists: impl FnOnce(u64) -> bool) {
        if self.tx == now_tx {
            return;
        }
        if !self.dirty.is_empty() {
            let committed = self.probe.is_some_and(|(_, pid)| probe_exists(pid));
            if !committed {
                for obs in &self.dirty {
                    self.ids.remove(obs);
                }
            }
            self.dirty.clear();
            self.probe = None;
        }
        self.tx = now_tx;
    }

    fn sync(&mut self, ctx: &ReducerContext) {
        self.sync_with(common::stamp(ctx), |pid| ctx.db.experience().id().find(pid).is_some());
    }
}

thread_local! {
    static EXP_IDS: RefCell<ExpIdCache> = const { RefCell::new(ExpIdCache::new()) };
}

/// Drop `observer`'s cached experience IDs when rows are deleted outside `told_inner`
/// (`act::forget_dead`, `mind::mind_consolidated`).
pub fn forget_exp_cache(ctx: &ReducerContext, observer: u32) {
    EXP_IDS.with(|c| {
        let mut c = c.borrow_mut();
        c.sync(ctx);
        c.ids.remove(&observer);
        if c.probe.is_some_and(|(o, _)| o == observer) {
            c.probe = None;
        }
    });
}

fn exp_ids_fresh(ctx: &ReducerContext, observer: u32) -> Vec<u64> {
    let mut ids: Vec<u64> = ctx.db.experience().observer().filter(observer).map(|p| p.id).collect();
    ids.sort_unstable();
    ids
}

fn exp_record_insert(ctx: &ReducerContext, observer: u32, row_id: u64) {
    let check = common::laws(ctx).regard_cache_check;
    let checked_vec: Option<Vec<u64>> = EXP_IDS.with(|c| {
        let mut c = c.borrow_mut();
        c.sync(ctx);
        let snap = if let Some(v) = c.ids.get_mut(&observer) {
            v.push(row_id);
            Some(if check { Some(v.clone()) } else { None })
        } else {
            None
        };
        if let Some(s) = snap {
            c.dirty.insert(observer);
            c.probe = Some((observer, row_id));
            return s;
        }
        None
    });
    if let Some(cached) = checked_vec {
        let fresh = exp_ids_fresh(ctx, observer);
        let ok = cached == fresh;
        common::note_cache_check(common::CacheKind::ExpIds, ok);
        if !ok {
            log::error!(
                "tick cache check: ExpIdCache(observer={observer}, insert={row_id}) len cached={} fresh={}",
                cached.len(),
                fresh.len()
            );
        }
    }
}

fn exp_prune_window(ctx: &ReducerContext, observer: u32, just_inserted_id: u64) {
    let check = common::laws(ctx).regard_cache_check;
    let (to_delete, pre_cached): (Vec<u64>, Option<Vec<u64>>) = EXP_IDS.with(|c| {
        let mut c = c.borrow_mut();
        c.sync(ctx);
        let was_hit = c.ids.contains_key(&observer);
        if !was_hit {
            if c.ids.len() >= 1024 {
                c.ids.clear();
            }
            let ids = exp_ids_fresh(ctx, observer);
            c.ids.insert(observer, ids);
            c.dirty.insert(observer);
            c.probe = Some((observer, just_inserted_id));
        }
        let v = c.ids.get_mut(&observer).unwrap();
        let snap = if check && was_hit { Some(v.clone()) } else { None };
        let drop_ids = if v.len() > WINDOW {
            let cut = v.len() - WINDOW;
            let drop_ids: Vec<u64> = v.drain(..cut).collect();
            c.dirty.insert(observer);
            c.probe = Some((observer, just_inserted_id));
            drop_ids
        } else {
            Vec::new()
        };
        (drop_ids, snap)
    });
    if let Some(cached) = pre_cached {
        let fresh = exp_ids_fresh(ctx, observer);
        let ok = cached == fresh;
        common::note_cache_check(common::CacheKind::ExpIds, ok);
        if !ok {
            log::error!(
                "tick cache check: ExpIdCache(observer={observer}, prune) len cached={} fresh={}",
                cached.len(),
                fresh.len()
            );
        }
    }
    for id in to_delete {
        ctx.db.experience().id().delete(id);
        crate::speech::forget_line(ctx, id);
    }
}

/// Write an experience row for `observer`; its id, or `None` when nobody would read it.
pub fn percept(ctx: &ReducerContext, observer: &Character, now: u64, kind: &str, subject: u32, object: u32, at: (f32, f32), text: String, salience: f32) -> Option<u64> {
    let _detail = common::detail_span("perceive.percept");
    told(ctx, observer, now, kind, subject, object, at, text, salience, Some(true), true)
}

/// `percept` for what `observer` saw of an event: written at once and in full either way; a
/// salient one wakes a party to it (`party`: its subject or object, the one it was done or aimed
/// at) at once, and a bystander at most once per `witness_wake_ms` (`common::wake_bystander`).
#[allow(clippy::too_many_arguments)]
pub fn percept_seen(ctx: &ReducerContext, observer: &Character, now: u64, kind: &str, subject: u32, object: u32, at: (f32, f32), text: String, salience: f32, party: bool) -> Option<u64> {
    told(ctx, observer, now, kind, subject, object, at, text, salience, Some(party), true)
}

/// `percept` that wakes no one whatever its salience: a folded line of fights watched, whose
/// first blow woke the onlooker when it landed (`fold`).
#[allow(clippy::too_many_arguments)]
pub fn percept_quiet(ctx: &ReducerContext, observer: &Character, now: u64, kind: &str, subject: u32, object: u32, at: (f32, f32), text: String, salience: f32) -> Option<u64> {
    let _detail = common::detail_span("perceive.percept_quiet");
    told(ctx, observer, now, kind, subject, object, at, text, salience, None, true)
}

/// A percept about something a person owns (a structure noticed, a theft from a store), whose
/// `owner` is not a figure in sight: the owner is its subject or object only when the line names
/// them (`common::owner_label` gave the name), by their id and never by a far handle, since
/// whether one can make someone out is about the person in sight, not their things
/// (house-owner-label). An owner the line does not name is not tied to it (0): that the house of
/// an unknown owner and a stranger once seen are one person is nothing the character perceived.
#[allow(clippy::too_many_arguments)]
pub fn percept_owned(ctx: &ReducerContext, observer: &Character, now: u64, kind: &str, subject: u32, object: u32, at: (f32, f32), text: String, salience: f32) -> Option<u64> {
    told(ctx, observer, now, kind, subject, object, at, text, salience, Some(true), false)
}

/// An experience row for `observer`; a salient one wakes it: at once when `wake` is `Some(true)`
/// (a party), as a bystander when `Some(false)`, not at all when `None`. `far_handles`: a mind's
/// character names people it cannot make out by the sighting's handle (`percept_owned` not).
#[allow(clippy::too_many_arguments)]
fn told(ctx: &ReducerContext, observer: &Character, now: u64, kind: &str, subject: u32, object: u32, at: (f32, f32), text: String, salience: f32, wake: Option<bool>, far_handles: bool) -> Option<u64> {
    // Only minds and human players consume percepts. Infants have no mind yet to form
    // memories; a benchmark crowd's bodies (`common::instinct_only`) have no reader.
    if !observer.alive || observer.stage == 0 || common::instinct_only(ctx, observer) {
        return None;
    }
    let is_human = crate::combat::human(ctx, observer.id).is_some();
    // A mind's character names a person it cannot make out by the sighting's handle, not their
    // id (far-handle); a player's client draws by id and keeps it.
    let (subject, object) = if far_handles && !is_human {
        let map = |id: u32| match (id, ctx.db.character().id().find(id)) {
            (0, _) => 0,
            (id, _) if id == observer.id || crate::far::is_handle(id) => id,
            (_, Some(t)) => crate::far::id_for(ctx, observer, &t, now),
            (id, None) => id,
        };
        (map(subject), map(object))
    } else {
        (subject, object)
    };
    told_inner(ctx, observer, is_human, now, kind, subject, object, at, text, salience, wake)
}

/// Write an already-resolved experience row for a living non-infant, non-instinct-only `observer`.
#[allow(clippy::too_many_arguments)]
fn told_inner(ctx: &ReducerContext, observer: &Character, is_human: bool, now: u64, kind: &str, subject: u32, object: u32, at: (f32, f32), text: String, salience: f32, wake: Option<bool>) -> Option<u64> {
    let row = ctx.db.experience().insert(Experience {
        id: 0,
        observer: observer.id,
        controller: observer.controller,
        at_ms: now,
        kind: kind.into(),
        subject,
        object,
        x: at.0,
        y: at.1,
        text,
        salience,
    });
    crate::latency::nav(ctx, observer.id, "experience_written", row.id, format_args!("{kind} {subject} {object}"));
    exp_record_insert(ctx, observer.id, row.id);
    common::count(|k| k.percepts += 1);
    // A player's line reaches its client at the character's next frame (`frame.rs`).
    if is_human {
        crate::frame::line(ctx, &row);
    }
    // Bound the per-character window (checked periodically, not on every insert).
    if crate::det::window_due(ctx, row.id) {
        exp_prune_window(ctx, observer.id, row.id);
    }
    common::diag(|| format!("percept:{kind}"), 1);
    if salience >= 0.6 {
        match wake {
            Some(true) => common::wake(ctx, observer.id),
            Some(false) => common::wake_bystander(ctx, observer.id, now),
            None => {}
        }
        if wake.is_some() {
            common::diag(|| format!("woke:{kind}"), 1);
        }
    }
    Some(row.id)
}

/// `(pos, facing)` of a `NearCreature` from `creatures_near`: reuses its cached pose when
/// `cached_body_current` guarantees it matches the DB row, falling back to a DB lookup only for
/// bodies written since `CHUNK_BODIES` loaded in this transaction.
pub(crate) fn eye_heading(ctx: &ReducerContext, c: &common::NearCreature, now: u64) -> Option<((f32, f32), f32)> {
    if common::cached_body_current(c.id, now) {
        Some((c.pos, c.facing))
    } else {
        ctx.db.body().id().find(c.id).map(|b| (pos(&b, now), common::facing_at(&b, now)))
    }
}

/// Candidate gathered in distance order during a lethal `fold::blow` scan, reusable by
/// [`witnessed_death`] in the same tick when target glow and bodies are unchanged.
pub enum DeathCand {
    /// Already passed `in_sight` in `fold::blow` with the blow's target glow.
    Seen { ch: Character, near: common::NearCreature, eye: (f32, f32) },
    /// Skipped by `fold::blow`'s sight test (`attacker`, or `stage == 0` / `!alive`), kept at its
    /// exact `creatures_near` distance-order slot so `witnessed_death` tests it in order.
    Untested { ch: Character, near: common::NearCreature },
    /// `instinct_only` creature (or missing `character` row), kept only when the dead is a human
    /// player so `combat::died`'s `WITNESS` feed matches `creatures_near` in exact order.
    InstinctOnly(common::NearCreature),
}

/// Exact sight scan captured during a lethal `fold::blow`, handed to `die_unseen` -> `witnessed_death`.
pub struct DeathSight {
    pub at: (f32, f32),
    pub seen_by: u32,
    pub glow: Option<f32>,
    pub body_seq: u64,
    pub has_instinct_only: bool,
    pub cands: Vec<DeathCand>,
}

/// Exact witnesses resolved during [`witnessed_death`], reused by `combat::died` after the dead
/// body is deleted (avoiding a post-`invalidate_bodies` body-chunk reload and duplicate scans).
pub struct DeathWitnesses {
    /// Player-equivalent onlookers (`id != dead && id != killer`) that passed `in_sight`, in exact
    /// `creatures_near` order (`None` only on the degenerate tie fallback).
    pub human_onlookers: Option<Vec<(u32, spacetimedb::Identity)>>,
    /// Every creature (`id != dead`) that passed `in_sight`, in exact `creatures_near` order;
    /// populated only when the dead is a human player and no body in the chunk cache is stale.
    pub all_witnesses: Option<Vec<(u32, (f32, f32))>>,
}

/// People within `r` of `at` (excluding `exclude`).
pub fn people_near(ctx: &ReducerContext, at: (f32, f32), r: f32, now: u64, exclude: &[u32]) -> Vec<(Character, f32)> {
    common::creatures_near(ctx, at, r, now)
        .into_iter()
        .filter(|c| &*c.kind == "person" && !exclude.contains(&c.id))
        .filter_map(|c| ctx.db.character().id().find(c.id).map(|ch| (ch, c.dist)))
        .collect()
}

/// Minds (people and animals) and players within `r` of `at`.
pub fn minds_near(ctx: &ReducerContext, at: (f32, f32), r: f32, now: u64, exclude: &[u32]) -> Vec<(Character, f32)> {
    common::creatures_near(ctx, at, r, now)
        .into_iter()
        .filter(|c| !exclude.contains(&c.id))
        .filter_map(|c| ctx.db.character().id().find(c.id).map(|ch| (ch, c.dist)))
        .filter(|(ch, _)| !common::instinct_only(ctx, ch))
        .collect()
}

/// Minds and players within `r` of `at`, keeping their `NearCreature` pose.
fn minds_near_full(ctx: &ReducerContext, at: (f32, f32), r: f32, now: u64, exclude: &[u32]) -> Vec<(Character, common::NearCreature)> {
    common::creatures_near(ctx, at, r, now)
        .into_iter()
        .filter(|c| !exclude.contains(&c.id))
        .filter_map(|c| ctx.db.character().id().find(c.id).map(|ch| (ch, c)))
        .filter(|(ch, _)| !common::instinct_only(ctx, ch))
        .collect()
}

/// Everyone who can see `at` receives a percept: within their own sight, with a clear sight
/// line (`perception::in_sight`, the rule players' perceived sets use). `{a}` and `{b}` in
/// `template` become how each observer refers to `subject` and `object` (its projection's
/// label: the name when it knows it).
pub fn witnessed(ctx: &ReducerContext, now: u64, at: (f32, f32), kind: &str, subject: u32, object: u32, template: &str, salience: f32, exclude: &[u32]) {
    let _detail = common::detail_span("perceive.witnessed");
    witnessed_as(ctx, now, at, kind, subject, object, template, salience, exclude, None)
}

/// `witnessed` for a deed done to something someone owns ("{a} took 4 berries from {b}'s
/// storage"): `{b}` is the owner of a structure of kind `owned`, named as whose a thing is
/// (`common::owner_label`, owner-known: whether the onlooker knows them, never where they stand
/// now), else as a stranger by their kind and stage.
#[allow(clippy::too_many_arguments)]
pub fn witnessed_owned(ctx: &ReducerContext, now: u64, at: (f32, f32), kind: &str, subject: u32, owner: u32, owned: &str, template: &str, salience: f32, exclude: &[u32]) {
    witnessed_as(ctx, now, at, kind, subject, owner, template, salience, exclude, Some(owned))
}

/// Per-event data hoisted once across all onlookers of a `witnessed` call.
struct WitnessCtx<'a> {
    now: u64,
    at: (f32, f32),
    kind: &'a str,
    subject: u32,
    object: u32,
    template: &'a str,
    salience: f32,
    owned: Option<&'a str>,
    has_a: bool,
    has_b: bool,
    heed_on: bool,
    reads_dist: bool,
    sc: Rc<living_rules::script::Scripts>,
    is_night: bool,
    subject_ch: Option<Character>,
    object_ch: Option<Character>,
    subject_pos: Option<(f32, f32)>,
    object_pos: Option<(f32, f32)>,
}

impl<'a> WitnessCtx<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(ctx: &ReducerContext, w: &World, now: u64, at: (f32, f32), kind: &'a str, subject: u32, object: u32, template: &'a str, salience: f32, owned: Option<&'a str>) -> Self {
        let sc = common::scripts(ctx);
        let reads_dist = sc.regard_reads_dist();
        let is_night = common::night(ctx, w, now);
        let subject_ch = if subject != 0 { ctx.db.character().id().find(subject) } else { None };
        let object_ch = if object != 0 { ctx.db.character().id().find(object) } else { None };
        let subject_pos = if reads_dist && subject != 0 { ctx.db.body().id().find(subject).map(|b| pos(&b, now)) } else { None };
        let object_pos = if reads_dist && object != 0 { ctx.db.body().id().find(object).map(|b| pos(&b, now)) } else { None };
        Self {
            now,
            at,
            kind,
            subject,
            object,
            template,
            salience,
            owned,
            has_a: template.contains("{a}"),
            has_b: template.contains("{b}"),
            heed_on: crate::heed::on(ctx),
            reads_dist,
            sc,
            is_night,
            subject_ch,
            object_ch,
            subject_pos,
            object_pos,
        }
    }

    fn dist_to(&self, observer: u32, target: u32, eye: (f32, f32), tpos: Option<(f32, f32)>) -> u16 {
        if !self.reads_dist || observer == target {
            return 0;
        }
        match tpos {
            Some(p) => dist(eye, p).ceil().clamp(0.0, u16::MAX as f32) as u16,
            None => 0,
        }
    }

    /// Emit one onlooker's witnessed percept using hoisted target rows and distances.
    fn tell(&self, ctx: &ReducerContext, c: &Character, eye: (f32, f32)) {
        let now = self.now;
        // Under heed, someone in the onlooker's throng is no one in particular: told as such,
        // and not named by id on the line (nothing when the law is off).
        let (mask_a, mask_b) = if self.heed_on && crate::heed::applies(ctx, c.id) {
            (
                crate::heed::masked(ctx, c, self.subject, now),
                self.object != 0 && crate::heed::masked(ctx, c, self.object, now),
            )
        } else {
            (false, false)
        };
        // The combat feed's rule, the same on every path (docs/ATTENTION_BUDGET.md "Built"): a fight
        // or a death between members of the onlooker's throng reaches it only as its throng lines.
        if matches!(self.kind, "fight" | "death") && mask_a && (self.object == 0 || mask_b) {
            return;
        }
        let mut reg_a = None;
        let a = if mask_a {
            crate::heed::throng_label(ctx, c.id, self.subject, now)
        } else {
            match &self.subject_ch {
                Some(t) => {
                    let r = crate::perception::regard_with_dist_hoisted(ctx, &self.sc, self.is_night, c, t, self.dist_to(c.id, t.id, eye, self.subject_pos), now);
                    reg_a = Some(r);
                    if r.name { t.name.clone() } else { crate::perception::unnamed(t, r.far) }
                }
                None => "someone".into(),
            }
        };
        let mut reg_b = None;
        let b = if !self.has_b {
            String::new()
        } else if mask_b && self.owned.is_none() {
            crate::heed::throng_label(ctx, c.id, self.object, now)
        } else {
            match &self.object_ch {
                Some(t) => {
                    let r = crate::perception::regard_with_dist_hoisted(ctx, &self.sc, self.is_night, c, t, self.dist_to(c.id, t.id, eye, self.object_pos), now);
                    reg_b = Some(r);
                    if r.name { t.name.clone() } else { crate::perception::unnamed(t, r.far) }
                }
                None => "someone".into(),
            }
        };
        let (subject, object) = (if mask_a { 0 } else { self.subject }, if mask_b && self.owned.is_none() { 0 } else { self.object });
        let whose = self.owned.map(|k| common::owner_label(ctx, c, object, k));
        let b = match &whose {
            Some(Some(name)) => name.clone(),
            Some(None) => self.object_ch.as_ref().map(|t| crate::perception::unnamed(t, false)).unwrap_or(b),
            None => b,
        };
        let text = rendered(self.template, &a, &b, object != 0 && c.id == object);
        // Animals notice people's and other species' affairs less keenly than their own kind's.
        let sal = if &*c.kind != "person" && !self.has_a { self.salience * 0.5 } else { self.salience };
        let is_human = crate::combat::human(ctx, c.id).is_some();
        match whose {
            // The doer is seen (its handle when far); the owner only as the line names them.
            Some(named) => {
                let doer = if subject == 0 || subject == c.id || crate::far::is_handle(subject) || is_human {
                    subject
                } else {
                    match &self.subject_ch {
                        Some(t) => {
                            let far = reg_a.unwrap_or_else(|| crate::perception::regard_with_dist(ctx, c, t, self.dist_to(c.id, t.id, eye, self.subject_pos), now)).far;
                            crate::far::id_for_far(ctx, c, t, far, now)
                        }
                        None => subject,
                    }
                };
                let owner = if named.is_some() || c.id == object { object } else { 0 };
                if c.alive && c.stage != 0 {
                    told_inner(ctx, c, is_human, now, self.kind, doer, owner, self.at, text, sal, Some(true));
                }
            }
            None => {
                // Woken at once if party to it (its subject or the one it was done to), else as a
                // bystander (`witness_wake_ms`); told at once and in full either way.
                if c.alive && c.stage != 0 {
                    let party = c.id == subject || (object != 0 && c.id == object);
                    let (mapped_sub, mapped_obj) = if !is_human {
                        let s = if subject == 0 || subject == c.id || crate::far::is_handle(subject) {
                            subject
                        } else {
                            match &self.subject_ch {
                                Some(t) => {
                                    let far = reg_a.unwrap_or_else(|| crate::perception::regard_with_dist(ctx, c, t, self.dist_to(c.id, t.id, eye, self.subject_pos), now)).far;
                                    crate::far::id_for_far(ctx, c, t, far, now)
                                }
                                None => subject,
                            }
                        };
                        let o = if object == 0 || object == c.id || crate::far::is_handle(object) {
                            object
                        } else {
                            match &self.object_ch {
                                Some(t) => {
                                    let far = reg_b.unwrap_or_else(|| crate::perception::regard_with_dist(ctx, c, t, self.dist_to(c.id, t.id, eye, self.object_pos), now)).far;
                                    crate::far::id_for_far(ctx, c, t, far, now)
                                }
                                None => object,
                            }
                        };
                        (s, o)
                    } else {
                        (subject, object)
                    };
                    told_inner(ctx, c, is_human, now, self.kind, mapped_sub, mapped_obj, self.at, text, sal, Some(party));
                }
            }
        }
        common::diag(|| format!("onlookers:{}", self.kind), 1);
    }
}

#[allow(clippy::too_many_arguments)]
fn witnessed_as(ctx: &ReducerContext, now: u64, at: (f32, f32), kind: &str, subject: u32, object: u32, template: &str, salience: f32, exclude: &[u32], owned: Option<&str>) {
    let w = common::world(ctx);
    let map = common::map(ctx);
    let r = crate::perception::widest_sight(ctx, &w, now);
    let wctx = WitnessCtx::new(ctx, &w, now, at, kind, subject, object, template, salience, owned);
    let senses_reader = common::SensesReader::new(ctx, &w, now);
    let mut target_glow: Option<f32> = None;
    for (c, near) in minds_near_full(ctx, at, r, now, exclude) {
        let Some((eye, heading)) = eye_heading(ctx, &near, now) else { continue };
        if !crate::perception::in_sight_with_readers(ctx, &map, &senses_reader, c.id, eye, heading, subject, at, near.dist, &w, now, &mut target_glow) {
            continue;
        }
        wctx.tell(ctx, &c, eye);
    }
    common::diag(|| format!("witnessed:{kind}"), 1);
}

/// `witnessed` for a death: reuses `fold_sight` (from the lethal `fold::blow` in the same tick)
/// whenever target glow and bodies match, and returns [`DeathWitnesses`] for `combat::died` so
/// the onlooker sight scan runs once per death instead of 3–4 times.
#[allow(clippy::too_many_arguments)]
pub fn witnessed_death(
    ctx: &ReducerContext,
    now: u64,
    at: (f32, f32),
    subject: u32,
    object: u32,
    template: &str,
    salience: f32,
    fold_sight: Option<DeathSight>,
) -> DeathWitnesses {
    let _detail = common::detail_span("perceive.witnessed");
    let w = common::world(ctx);
    let map = common::map(ctx);
    let r = crate::perception::widest_sight(ctx, &w, now);
    let wctx = WitnessCtx::new(ctx, &w, now, at, "death", subject, object, template, salience, None);
    let senses_reader = common::SensesReader::new(ctx, &w, now);

    // Check whether `fold_sight` can be reused verbatim: same `at`, no intervening body writes,
    // and identical target glow (evaluated here, after inventory deletion, when glow mattered).
    let mut target_glow: Option<f32> = None;
    let reusable = fold_sight.filter(|ds| {
        if ds.at != at || ds.body_seq != common::body_writes_seq() {
            return false;
        }
        if ds.seen_by == subject {
            target_glow = ds.glow;
            return true;
        }
        match ds.glow {
            None => true,
            Some(fg) => {
                let vg = common::glow_of(ctx, subject, &w, now);
                target_glow = Some(vg);
                vg == fg
            }
        }
    });

    let any_viewers = crate::combat::any_viewers(ctx);
    let dead_is_human = any_viewers && crate::combat::human(ctx, subject).is_some();
    let mut human_onlookers: Vec<(u32, spacetimedb::Identity, f32)> = Vec::new();
    let mut all_witnesses: Option<Vec<(u32, (f32, f32))>> = None;

    if let Some(ds) = reusable {
        let capture_all = dead_is_human && ds.has_instinct_only && !common::any_body_written(now);
        if capture_all {
            all_witnesses = Some(Vec::new());
        }
        for cand in ds.cands {
            match cand {
                DeathCand::Seen { ch, near, eye } => {
                    if any_viewers && ch.id != object {
                        if let Some(viewer) = crate::combat::viewer(ctx, ch.id) {
                            if common::cached_body_current(ch.id, now) {
                                human_onlookers.push((ch.id, viewer, near.dist));
                            }
                        }
                    }
                    if let Some(all) = all_witnesses.as_mut() {
                        all.push((near.id, near.pos));
                    }
                    wctx.tell(ctx, &ch, eye);
                }
                DeathCand::Untested { ch, near } => {
                    let Some((eye, heading)) = eye_heading(ctx, &near, now) else { continue };
                    if !crate::perception::in_sight_with_readers(ctx, &map, &senses_reader, ch.id, eye, heading, subject, at, near.dist, &w, now, &mut target_glow) {
                        continue;
                    }
                    if any_viewers && ch.id != object {
                        if let Some(viewer) = crate::combat::viewer(ctx, ch.id) {
                            if common::cached_body_current(ch.id, now) {
                                human_onlookers.push((ch.id, viewer, near.dist));
                            }
                        }
                    }
                    if let Some(all) = all_witnesses.as_mut() {
                        all.push((near.id, near.pos));
                    }
                    wctx.tell(ctx, &ch, eye);
                }
                DeathCand::InstinctOnly(near) => {
                    if let Some(all) = all_witnesses.as_mut() {
                        if crate::perception::in_sight_with_readers(ctx, &map, &senses_reader, near.id, near.pos, near.facing, subject, at, near.dist, &w, now, &mut target_glow) {
                            all.push((near.id, near.pos));
                        }
                    }
                }
            }
        }
    } else {
        common::diag(|| "sight:death_scan", 1);
        let near_all = common::creatures_near(ctx, at, r, now);
        let capture_all = dead_is_human && !common::any_body_written(now);
        if capture_all {
            all_witnesses = Some(Vec::new());
        }
        for near in near_all {
            if near.id == subject {
                continue;
            }
            let ch = ctx.db.character().id().find(near.id);
            let is_mind = ch.as_ref().is_some_and(|c| !common::instinct_only(ctx, c));
            if !is_mind {
                if let Some(all) = all_witnesses.as_mut() {
                    if crate::perception::in_sight_with_readers(ctx, &map, &senses_reader, near.id, near.pos, near.facing, subject, at, near.dist, &w, now, &mut target_glow) {
                        all.push((near.id, near.pos));
                    }
                }
                continue;
            }
            let c = ch.unwrap();
            let Some((eye, heading)) = eye_heading(ctx, &near, now) else { continue };
            if !crate::perception::in_sight_with_readers(ctx, &map, &senses_reader, c.id, eye, heading, subject, at, near.dist, &w, now, &mut target_glow) {
                continue;
            }
            if any_viewers && c.id != object {
                if let Some(viewer) = crate::combat::viewer(ctx, c.id) {
                    if common::cached_body_current(c.id, now) {
                        human_onlookers.push((c.id, viewer, near.dist));
                    }
                }
            }
            if let Some(all) = all_witnesses.as_mut() {
                all.push((near.id, near.pos));
            }
            wctx.tell(ctx, &c, eye);
        }
    }
    common::diag(|| "witnessed:death", 1);

    // Reconcile any player-equivalent viewer whose body was written since `CHUNK_BODIES` loaded,
    // so `combat::died` gets the exact post-`invalidate_bodies` set and distance order without
    // reloading all 216 bodies from SpacetimeDB.
    let human_onlookers = if !any_viewers {
        Some(Vec::new())
    } else if !common::any_body_written(now) {
        Some(human_onlookers.into_iter().map(|(cid, v, _)| (cid, v)).collect())
    } else {
        let written_viewers: Vec<(u32, spacetimedb::Identity)> = crate::combat::viewers(ctx)
            .into_iter()
            .filter(|(cid, _)| *cid != subject && *cid != object && !common::cached_body_current(*cid, now))
            .collect();
        if written_viewers.is_empty() {
            Some(human_onlookers.into_iter().map(|(cid, v, _)| (cid, v)).collect())
        } else {
            let chunks = living_rules::map::chunks_around(at.0, at.1, r);
            for &(cid, viewer) in &written_viewers {
                let Some(b) = ctx.db.body().id().find(cid) else { continue };
                if !chunks.contains(&b.chunk) {
                    continue;
                }
                let p = pos(&b, now);
                let d = dist(at, p);
                if d <= r && crate::perception::in_sight_with_readers(ctx, &map, &senses_reader, cid, p, common::facing_at(&b, now), subject, at, d, &w, now, &mut target_glow) {
                    human_onlookers.push((cid, viewer, d));
                }
            }
            human_onlookers.sort_by(|a, b| a.2.total_cmp(&b.2));
            let tied = human_onlookers.windows(2).any(|w| w[0].2 == w[1].2 && written_viewers.iter().any(|(id, _)| *id == w[0].0 || *id == w[1].0));
            if tied {
                None
            } else {
                Some(human_onlookers.into_iter().map(|(cid, v, _)| (cid, v)).collect())
            }
        }
    };

    DeathWitnesses { human_onlookers, all_witnesses }
}

/// A missile striking `object` at `at`, shot by `subject`: everyone who sees where it struck
/// is told, by `seen` when it also sees the shooter ("{a} shot {b} with an arrow"), else by
/// `unseen`, which names only the one struck ("An arrow struck {b}"; the percept's subject 0).
/// The sight rule and the labels are `witnessed`'s.
#[allow(clippy::too_many_arguments)]
pub fn witnessed_shot(ctx: &ReducerContext, now: u64, at: (f32, f32), kind: &str, subject: u32, object: u32, seen: &str, unseen: &str, salience: f32, exclude: &[u32]) {
    let w = common::world(ctx);
    let map = common::map(ctx);
    let r = crate::perception::widest_sight(ctx, &w, now);
    let mut target_glow: Option<f32> = None;
    for (c, near) in minds_near_full(ctx, at, r, now, exclude) {
        let Some((eye, heading)) = eye_heading(ctx, &near, now) else { continue };
        if !crate::perception::in_sight_with_glow(ctx, &map, c.id, eye, heading, object, at, near.dist, &w, now, &mut target_glow) {
            continue;
        }
        let sees_shooter = crate::perception::sees_creature(ctx, c.id, subject, now);
        let (template, ids) = if sees_shooter { (seen, vec![subject, object]) } else { (unseen, vec![object]) };
        let mut named = crate::perception::labels(ctx, &c, &ids, now).into_iter();
        let (a, b) = if sees_shooter { (named.next().unwrap_or_default(), named.next().unwrap_or_default()) } else { (String::new(), named.next().unwrap_or_default()) };
        // Under heed, someone in the onlooker's throng is no one in particular (nothing when off).
        let (mask_a, mask_b) = (sees_shooter && crate::heed::masked(ctx, &c, subject, now), crate::heed::masked(ctx, &c, object, now));
        // The combat feed's rule: a shot whose shooter (unseen, or seen in the throng) and target are
        // both no one in particular to the onlooker reaches it only as its throng lines.
        if kind == "fight" && mask_b && (!sees_shooter || mask_a) {
            continue;
        }
        let a = if mask_a { crate::heed::throng_label(ctx, c.id, subject, now) } else { a };
        let b = if mask_b { crate::heed::throng_label(ctx, c.id, object, now) } else { b };
        let (subject, object) = (if mask_a { 0 } else { subject }, if mask_b { 0 } else { object });
        let text = rendered(template, &a, &b, object != 0 && c.id == object);
        let sal = if &*c.kind != "person" { salience * 0.5 } else { salience };
        let party = c.id == subject || (object != 0 && c.id == object);
        percept_seen(ctx, &c, now, kind, if sees_shooter { subject } else { 0 }, object, at, text, sal, party);
        common::diag(|| format!("onlookers:{kind}_shot"), 1);
    }
    common::diag(|| format!("witnessed:{kind}_shot"), 1);
}

/// A witnessed event's words for one onlooker: `{a}` and `{b}` become `a` and `b` (the first
/// `{a}` capitalized when it begins the sentence). The one it was done to reads it as done to
/// them: "was killed by you", "from your storage", not their own name in the third person.
fn rendered(template: &str, a: &str, b: &str, to_object: bool) -> String {
    let t = if to_object { template.replace("{b}'s", "your").replace("{b}", "you") } else { template.to_string() };
    let first = if t.starts_with("{a}") { common::capitalized(a) } else { a.to_string() };
    t.replacen("{a}", &first, 1).replace("{a}", a).replace("{b}", b)
}

/// A species signal: heard by every mind within the signal's range.
pub fn signal(ctx: &ReducerContext, from: u32, name: &str, now: u64) -> Result<String, String> {
    let me = ctx.db.character().id().find(from).ok_or("no body")?;
    let sp = common::species(&me.kind).ok_or("unknown species")?;
    let sig = sp.signals.get(name).ok_or_else(|| format!("a {} has no `{name}` signal", me.kind))?;
    let at = ctx.db.body().id().find(from).map(|b| pos(&b, now)).ok_or("no body")?;
    if name == "cry" && me.kind == "person" && me.stage == 0 && common::scripts(ctx).has("body_state") {
        return infant_cry(ctx, &me, at, sig.range, sig.loudness, now);
    }
    // Calling the same call again within 45 s is still the same call, not news.
    if let Some(mut st) = ctx.db.mind_state().id().find(from) {
        // Its own band (`marks::SIGNALS`): at 0xD000–0xDFFF a howl met the turn counter.
        let key = crate::marks::signal_key(name);
        if st.marks.iter().any(|m| m.node == key && now.saturating_sub(m.at_ms) < 45_000) {
            return Ok(format!("kept making {}", sig.sound));
        }
        st.marks.retain(|m| m.node != key);
        st.marks.push(Mark { node: key, at_ms: now });
        if st.marks.len() > 24 {
            st.marks.remove(0);
        }
        ctx.db.mind_state().id().update(st);
    }
    // Each hearer names the signaller as it perceives them (a name it knows, "a stranger", "a
    // baby", the far label), never by a name it was not told.
    let heard_by = |c: &Character| {
        let who = common::label_for(ctx, c, from);
        let line = if sig.heard.is_empty() { format!("{who} makes {}", sig.sound) } else { sig.heard.replace("{name}", &who) };
        // "{name}, a baby, is crying" for one who does not know the baby: "a baby is crying".
        common::capitalized(&line.replace(&format!("{who}, {who}, "), &format!("{who} ")))
    };
    // Who cares about the signaller: its parents, its siblings, anyone with feelings about it.
    let cares = |c: &Character| {
        me.parent_a == c.id
            || me.parent_b == c.id
            || (me.parent_a != 0 && (c.parent_a == me.parent_a || c.parent_b == me.parent_a))
            || ctx.db.relation().by_pair().filter((c.id, from)).next().is_some()
    };
    // How far it carries: its own range, or its loudness times each listener's own hearing
    // (`Signal::reach`), gathered within the widest hearing any listener has.
    let w = common::world(ctx);
    for (c, d) in minds_near(ctx, at, sig.reach(common::widest_hearing(ctx)), now, &[from]) {
        if sig.range <= 0.0 && d > sig.reach(common::senses_of(ctx, c.id, &w, now).hearing) {
            continue;
        }
        let dir = ctx.db.body().id().find(c.id).map(|b| direction(pos(&b, now), at)).unwrap_or("nearby");
        let heard = heard_by(&c);
        let (text, sal) = if c.kind == me.kind {
            (format!("{heard} ({name}), {dir}."), sig.salience)
        } else {
            (format!("You hear {} from a {}, {dir}.", sig.sound, me.kind), (sig.salience * 0.8).min(0.7))
        };
        // A loud signal wakes a sleeper near enough (its spec's `loudness`), whoever plays it.
        if wakes(ctx, d, sig.loudness) && asleep(ctx, c.id) {
            request_waking(ctx, c.id, &text, now, Wake::Sound);
        }
        percept(ctx, &c, now, "signal", from, 0, at, text, sal);
        if c.kind == me.kind && sig.salience >= 0.7 && c.ai && (!sig.kin_only || cares(&c)) {
            request_deliberation(ctx, c.id, &format!("{heard} ({name}), {dir}."), now);
        }
    }
    Ok(format!("made {}", sig.sound))
}

const CRY_REMINDER_MS: u64 = 120_000;

fn infant_needs(state: living_rules::script::BodyState) -> Vec<InfantNeed> {
    let mut needs = Vec::new();
    if state.starving { needs.push(InfantNeed::Starving); }
    else if state.hungry { needs.push(InfantNeed::Hungry); }
    if state.cold { needs.push(InfantNeed::Cold); }
    match state.wound {
        living_rules::script::Wound::None => {},
        living_rules::script::Wound::Hurt => needs.push(InfantNeed::Hurt),
        living_rules::script::Wound::BadlyWounded => needs.push(InfantNeed::BadlyWounded),
        living_rules::script::Wound::BarelyAlive => needs.push(InfantNeed::BarelyAlive),
    }
    if needs.is_empty() { needs.push(InfantNeed::Unsettled); }
    needs
}

fn cry_carers(nearby: &[(u32, f32, bool, bool)]) -> Vec<u32> {
    let parents: Vec<_> = nearby.iter().filter(|c| c.2).map(|c| c.0).collect();
    if !parents.is_empty() { return parents; }
    nearby.iter().filter(|c| c.3).min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
        .map(|c| vec![c.0]).unwrap_or_default()
}

/// The crying baby's name as a listener knows it; `None` when it does not (it hears "a baby").
fn baby_known(ctx: &ReducerContext, listener: &Character, baby: &Character) -> Option<String> {
    let l = common::label_for(ctx, listener, baby.id);
    (l == baby.name).then_some(l)
}

/// A seen cry, in the listener's terms: "Mira, a baby, is crying and looks hungry" or "A baby
/// is crying and looks hungry".
fn cry_seen(known: Option<&str>, looks: &str) -> String {
    match known {
        Some(n) => format!("{n}, a baby, is crying and looks {looks}"),
        None => format!("A baby is crying and looks {looks}"),
    }
}

/// A cry heard and not seen: "You hear Mira crying" or "You hear a baby crying".
fn cry_unseen(known: Option<&str>) -> String {
    match known {
        Some(n) => format!("You hear {n} crying"),
        None => "You hear a baby crying".into(),
    }
}

fn pending_infant_cry(reason: &str, known: Option<&str>) -> bool {
    let seen = match known {
        Some(n) => format!("{n}, a baby, is crying and looks "),
        None => "A baby is crying and looks ".into(),
    };
    reason.contains(&seen) || reason.contains(&format!("{}.", cry_unseen(known)))
}

fn cry_prompt_due(state: &InfantCry, carer: u32, now: u64, pending_cry: bool) -> bool {
    match state.prompted.iter().find(|p| p.carer == carer) {
        None => true,
        Some(p) => !pending_cry && now.saturating_sub(p.at_ms) >= CRY_REMINDER_MS,
    }
}

fn record_cry_prompt(cry: &mut InfantCry, carer: u32, now: u64) {
    if let Some(p) = cry.prompted.iter_mut().find(|p| p.carer == carer) { p.at_ms = now; }
    else { cry.prompted.push(CryPrompt { carer, at_ms: now }); }
}

fn cry_state(old: Option<&InfantCry>, infant: u32, needs: Vec<InfantNeed>) -> InfantCry {
    old.filter(|r| r.needs == needs).cloned().unwrap_or(InfantCry {
        infant, needs, heard_ms: 0, prompted: Vec::new(),
    })
}

pub fn infant_distress(ctx: &ReducerContext, baby: &Character, at: (f32, f32), now: u64) {
    if baby.kind != "person" || baby.stage != 0 { return; }
    let Ok(state) = crate::act::body_state(ctx, baby.id, now) else { return };
    if state.cold || state.starving || state.wound != living_rules::script::Wound::None {
        if let Some(sig) = common::species(&baby.kind).and_then(|s| s.signals.get("cry").cloned()) {
            let _ = infant_cry(ctx, baby, at, sig.range, sig.loudness, now);
        }
    } else if ctx.db.infant_cry().infant().find(baby.id).is_some_and(|r| r.needs != infant_needs(state)) {
        ctx.db.infant_cry().infant().delete(baby.id);
    }
}

fn infant_cry(ctx: &ReducerContext, baby: &Character, at: (f32, f32), range: f32, loudness: f32, now: u64) -> Result<String, String> {
    let state = crate::act::body_state(ctx, baby.id, now)?;
    let needs = infant_needs(state);
    let old = ctx.db.infant_cry().infant().find(baby.id);
    let mut cry = cry_state(old.as_ref(), baby.id, needs);
    let looks = state.looks();
    let nearby = people_near(ctx, at, range, now, &[baby.id]);
    let carers = cry_carers(&nearby.iter().filter(|(c, _)| c.stage >= 2).map(|(c, d)| {
        let parent = baby.parent_a == c.id || baby.parent_b == c.id;
        let caring = (baby.parent_a != 0 && (c.parent_a == baby.parent_a || c.parent_b == baby.parent_a))
            || ctx.db.relation().by_pair().filter((c.id, baby.id)).any(|r| r.affinity > 0.0);
        (c.id, *d, parent, caring)
    }).collect::<Vec<_>>());
    let emit = cry.heard_ms == 0 || now.saturating_sub(cry.heard_ms) >= 45_000;
    if emit {
        cry.heard_ms = now;
        for (c, d) in minds_near(ctx, at, range, now, &[baby.id]) {
            let dir = ctx.db.body().id().find(c.id).map(|b| direction(pos(&b, now), at)).unwrap_or("nearby");
            let text = if c.kind == "person" {
                let visible = ctx.db.body().id().find(c.id).is_some_and(|b| crate::perception::sees(ctx, c.id, &b, at, &common::world(ctx), &common::map(ctx), now));
                let known = baby_known(ctx, &c, baby);
                if visible { format!("{}, {dir}.", cry_seen(known.as_deref(), &looks)) }
                else { format!("{}, {dir}.", cry_unseen(known.as_deref())) }
            } else { format!("You hear a baby crying, {dir}.") };
            // A cry is loud: it wakes a sleeper near enough, whoever's baby it is.
            if wakes(ctx, d, loudness) && asleep(ctx, c.id) {
                request_waking(ctx, c.id, &text, now, Wake::Sound);
            }
            percept(ctx, &c, now, "signal", baby.id, 0, at, text, if c.kind == "person" { 0.8 } else { 0.64 });
        }
    }
    if !common::laws(ctx).cry_prompts_carers {
        // The cry is only a percept (above): no mind is made to think about it, and
        // whether a culture attends to its infants is left to the minds themselves.
        if old.as_ref() != Some(&cry) {
            if old.is_some() { ctx.db.infant_cry().infant().update(cry); }
            else { ctx.db.infant_cry().insert(cry); }
        }
        return Ok("made a baby crying".into());
    }
    cry.prompted.retain(|p| carers.contains(&p.carer) || now.saturating_sub(p.at_ms) < CRY_REMINDER_MS);
    for carer in carers {
        let pending = ctx.db.deliberation().actor().find(carer);
        let known = ctx.db.character().id().find(carer).and_then(|cc| baby_known(ctx, &cc, baby));
        let pending_cry = pending.as_ref().is_some_and(|d| pending_infant_cry(&d.reason, known.as_deref()));
        if cry_prompt_due(&cry, carer, now, pending_cry) {
            let visible = ctx.db.body().id().find(carer).is_some_and(|b| crate::perception::sees(ctx, carer, &b, at, &common::world(ctx), &common::map(ctx), now));
            let reason = if visible { cry_seen(known.as_deref(), &looks) } else { format!("{}.", cry_unseen(known.as_deref())) };
            if pending.as_ref().is_some_and(|d| d.reason.contains(&reason)) { continue; }
            let urgent = state.cold || state.starving || state.wound != living_rules::script::Wound::None;
            // (a carer the cry did not wake, above, is asked when it wakes)
            if request(ctx, carer, &reason, now, urgent, None) {
                record_cry_prompt(&mut cry, carer, now);
            }
        }
    }
    if old.as_ref() != Some(&cry) {
        if old.is_some() { ctx.db.infant_cry().infant().update(cry); }
        else { ctx.db.infant_cry().insert(cry); }
    }
    Ok("made a baby crying".into())
}

/// Ask the mind to reconsider. Reasons merge while a request is pending. A sleeper's reason
/// waits until it wakes (`Slumber`); being attacked wakes it (`Wake::Attack`).
pub fn request_deliberation(ctx: &ReducerContext, id: u32, reason: &str, now: u64) {
    request(ctx, id, reason, now, false, None);
}

/// What wakes a sleeping body (whoever plays it), so that its mind thinks on it at once. Every
/// other reason to think waits in the sleeper's `Slumber` row until it wakes. An attention cue
/// does not wake: a sleeping body is not watching, so a cue's thought (`ask_to_think`) waits too.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wake {
    /// Being attacked (also told by the reason's words, "… is attacking you", "The fight with").
    Attack,
    /// An alarm of one's own body that asks for a thought (brain.rs, `alerts`).
    Body,
    /// A sound loud and near enough (`wakes`): a call or a shout, a baby's cry, a fight.
    Sound,
}

/// Whether a sound of `loudness` (its spec's: a way's, a signal's, a blow's; a voice is 1),
/// `d` metres away, wakes a sleeper who hears it (the `wake_loudness` and `wake_reach` laws).
pub fn wakes(ctx: &ReducerContext, d: f32, loudness: f32) -> bool {
    let l = common::laws(ctx);
    loudness > 0.0 && loudness >= l.wake_loudness && d <= l.wake_reach
}

/// The noise of something at `at` as loud as `loudness` (a blow landing: the noise of a fight),
/// heard within `range`: every sleeper it wakes (`wakes`) wakes, whoever plays it, told by
/// `told` (given the sleeper and the direction of the noise). Not `exclude`.
pub fn noise(ctx: &ReducerContext, at: (f32, f32), loudness: f32, range: f32, exclude: &[u32], told: impl Fn(&Character, &str) -> String, now: u64) {
    let _detail = common::detail_span("perceive.noise");
    let l = common::laws(ctx);
    if loudness <= 0.0 || loudness < l.wake_loudness {
        return;
    }
    let sleeping_acts = common::sleeping_acts(ctx);
    let has_slumber = ctx.db.slumber().count() > 0;
    if !has_slumber && sleeping_acts.is_empty() {
        return;
    }
    let mut sleepers: BTreeSet<u32> = sleeping_acts.iter().copied().collect();
    if has_slumber {
        for s in ctx.db.slumber().iter() {
            sleepers.insert(s.actor);
        }
    }
    for near in common::creatures_near(ctx, at, range.min(l.wake_reach), now) {
        if !sleepers.contains(&near.id) || exclude.contains(&near.id) {
            continue;
        }
        let Some(c) = ctx.db.character().id().find(near.id) else { continue };
        if common::instinct_only(ctx, &c) {
            continue;
        }
        if asleep(ctx, c.id) {
            let dir = ctx.db.body().id().find(c.id).map(|b| direction(pos(&b, now), at)).unwrap_or("nearby");
            request_waking(ctx, c.id, &told(&c, dir), now, Wake::Sound);
        }
    }
}

/// How many lines heard while asleep a sleeper keeps for its waking (the latest).
pub const HEARD_ASLEEP_KEPT: usize = 20;

/// A line whose words reached `c` while it slept and did not wake it (`heard`, in its terms):
/// kept for its waking, with a reason for its mind to think on then. Not told now.
#[allow(clippy::too_many_arguments)]
pub fn heard_asleep(ctx: &ReducerContext, c: &Character, speaker: u32, to: u32, at: (f32, f32), heard: &str, salience: f32, now: u64) {
    ctx.db.heard_asleep().insert(HeardAsleep { id: 0, actor: c.id, speaker, to, x: at.0, y: at.1, text: heard.to_string(), salience, at_ms: now });
    let mut kept: Vec<HeardAsleep> = ctx.db.heard_asleep().actor().filter(c.id).collect();
    if kept.len() > HEARD_ASLEEP_KEPT {
        kept.sort_by_key(|r| r.id);
        for r in &kept[..kept.len() - HEARD_ASLEEP_KEPT] {
            ctx.db.heard_asleep().id().delete(r.id);
        }
    }
    // (asleep, so it waits in its `Slumber`)
    request_deliberation(ctx, c.id, &format!("While you slept, you heard: {heard}"), now);
}

/// What `c` heard while asleep, told now that it is awake (whoever plays it), as heard then.
pub fn heard_on_waking(ctx: &ReducerContext, c: &Character, now: u64) {
    let mut rows: Vec<HeardAsleep> = ctx.db.heard_asleep().actor().filter(c.id).collect();
    rows.sort_by_key(|r| r.id);
    for r in rows {
        ctx.db.heard_asleep().id().delete(r.id);
        percept(ctx, c, now, "heard_asleep", r.speaker, r.to, (r.x, r.y), format!("While you slept, you heard: {}", r.text), r.salience * 0.5);
    }
}

/// Ask the mind to reconsider for a reason that wakes a sleeping body (`Wake`): a sleeper wakes,
/// is told why, and thinks on it with the reasons that waited while it slept.
pub fn request_waking(ctx: &ReducerContext, id: u32, reason: &str, now: u64, wake: Wake) {
    let _detail = common::detail_span("perceive.request_waking");
    request(ctx, id, reason, now, false, Some(wake));
}

/// A blow landed on `id`: if it sleeps, it wakes, whoever plays it, is told why, and a mind is
/// asked with what waited (as `request_waking` with `Wake::Attack`). Awake, nothing: the first
/// blow of a fight already asked its mind, and the later ones are the fight report's.
pub fn wake_struck(ctx: &ReducerContext, id: u32, why: &str, now: u64) {
    let _detail = common::detail_span("perceive.wake_struck");
    if asleep(ctx, id) {
        request_waking(ctx, id, why, now, Wake::Attack);
    }
}

/// Whether `id` sleeps: in a sleep act, or between two sleeps of one rest (`Slumber`).
pub fn asleep(ctx: &ReducerContext, id: u32) -> bool {
    ctx.db.slumber().actor().find(id).is_some() || ctx.db.activity().id().find(id).is_some_and(|a| a.skill == "sleep")
}

/// Wake `c` if it sleeps, whoever plays it: its sleep stops and it is told why ("You woke up:
/// …"). Returns the reasons that waited while it slept, `None` if it was awake.
fn wake_body(ctx: &ReducerContext, c: &Character, why: &str, now: u64) -> Option<(String, String)> {
    let row = ctx.db.slumber().actor().find(c.id);
    let act = ctx.db.activity().id().find(c.id).filter(|a| a.skill == "sleep");
    if row.is_none() && act.is_none() {
        return None;
    }
    ctx.db.slumber().actor().delete(c.id);
    if let Some(a) = act {
        crate::act::cancel(ctx, a, now, None);
    }
    common::wake(ctx, c.id);
    let at = ctx.db.body().id().find(c.id).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
    let why = why.lines().next().unwrap_or("").trim();
    percept(ctx, c, now, "body", c.id, 0, at, format!("You woke up: {why}"), 0.5);
    heard_on_waking(ctx, c, now);
    Some(row.map(|r| (r.reason, r.arrived)).unwrap_or_default())
}

/// How long a body whose sleep ended unrested lies between that sleep and the next one of the
/// same rest (sleep_duration in the script: a sleeper not yet rested sleeps again).
pub const SLEEP_GAP_MS: u64 = 3_000;

/// Keep a body's `Slumber` in step with its acts, at the end of each of its evaluations: a body
/// that began to sleep is asleep; one asleep that no longer sleeps has woken (its sleep broken
/// off, something else begun, or no next sleep within `SLEEP_GAP_MS` of the last one ending), is
/// told so and, with a mind, is asked to think on the reasons that waited.
///
/// `id` is a character's (its row exists: characters are never deleted). Its row is read only when
/// it has woken, the one case that tells it anything (docs/COMBAT_PHASE.md step 3: every
/// evaluation ends here, and most change nothing).
///
/// `act` is the body's activity row as it is now, read by the caller in this transaction with
/// nothing written to it since.
pub fn slept_with(ctx: &ReducerContext, id: u32, now: u64, act: Option<Activity>) {
    let sleep = act.as_ref().filter(|a| a.skill == "sleep");
    let row = ctx.db.slumber().actor().find(id);
    match (sleep, row) {
        (Some(a), None) => {
            ctx.db.slumber().insert(Slumber { actor: id, since_ms: now, until_ms: a.ends_ms, reason: String::new(), arrived: String::new() });
        }
        (Some(a), Some(mut r)) => {
            if r.until_ms != a.ends_ms {
                r.until_ms = a.ends_ms;
                ctx.db.slumber().actor().update(r);
            }
        }
        (None, Some(r)) => {
            let woke = act.is_some() || now < r.until_ms || now >= r.until_ms + SLEEP_GAP_MS;
            if !woke {
                return;
            }
            ctx.db.slumber().actor().delete(id);
            let Some(c) = ctx.db.character().id().find(id) else { return };
            let c = &c;
            let at = ctx.db.body().id().find(c.id).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
            percept(ctx, c, now, "body", c.id, 0, at, "You woke up.".into(), 0.2);
            heard_on_waking(ctx, c, now);
            if !r.reason.is_empty() {
                let mut reason = "You woke up.".to_string();
                let mut arrived = living_rules::reasons::first(&reason, now);
                for (line, _) in living_rules::reasons::lines(&r.reason, &r.arrived) {
                    living_rules::reasons::add(&mut reason, &mut arrived, &line, now);
                }
                request(ctx, c.id, &reason, now, false, None);
            }
        }
        (None, None) => {}
    }
}

/// As `request_deliberation`, saying whether the request was taken (false: no mind, or a mind
/// asked again within its species' `think_min_s` of its last thought with nothing pending). A
/// sleeper's is taken and waits in its `Slumber` until it wakes (the cue matcher's: a cue does
/// not wake the body).
pub fn ask_to_think(ctx: &ReducerContext, id: u32, reason: &str, now: u64) -> bool {
    request(ctx, id, reason, now, false, None)
}

/// A reason's class for the diagnostic counts (`common::diag`): its fixed words, not its names.
fn reason_class(reason: &str) -> &'static str {
    const CLASSES: &[(&str, &str)] = &[("attacking you", "attacked"), ("The fight with", "fight_report"), ("threatening you", "threatened"), ("I finished my plan", "plan_done"),
        ("Nothing in my current plan works", "plan_none"), ("My actions keep failing", "failing"), ("A quiet moment", "quiet"), ("You feel something", "feeling"), ("Your body", "body"),
        ("A new day begins", "new_day"), ("you watch for this", "cue"), ("You hear", "heard"), ("asks", "asked"), ("offer", "offer"), ("You are taking in", "start")];
    CLASSES.iter().find(|(k, _)| reason.contains(k)).map_or("other", |(_, v)| v)
}

/// Ask the mind again about a decision of its own that could not be carried out as decided (a
/// line held because another spoke first, `speech::held_for_another`): not refused within
/// `think_min_s`, since the decision it would protect is the one being undone. A sleeper's waits.
pub fn ask_again(ctx: &ReducerContext, id: u32, reason: &str, now: u64) -> bool {
    request(ctx, id, reason, now, true, None)
}

fn request(ctx: &ReducerContext, id: u32, reason: &str, now: u64, urgent: bool, wake: Option<Wake>) -> bool {
    common::diag(|| format!("request:{}", reason_class(reason)), 1);
    let Some(c) = ctx.db.character().id().find(id) else { return false };
    if !c.alive {
        return false;
    }
    let wake = wake.or_else(|| (reason.contains("attacking you") || reason.starts_with("The fight with")).then_some(Wake::Attack));
    // What wakes a sleeper wakes it whoever plays it; its mind then thinks on why it woke and
    // on what waited while it slept.
    let woke = wake.and_then(|_| wake_body(ctx, &c, reason, now));
    let mut owned;
    let reason = match &woke {
        Some((waited, arrived)) => {
            owned = format!("You woke up: {reason}");
            let mut at = living_rules::reasons::first(&owned, now);
            for (line, _) in living_rules::reasons::lines(waited, arrived) {
                living_rules::reasons::add(&mut owned, &mut at, &line, now);
            }
            owned.as_str()
        }
        None => reason,
    };
    // Infants run on their instincts; they get a mind when they become children.
    if !c.ai || c.stage == 0 {
        return false;
    }
    // A sleeper thinks only on what wakes it: any other reason waits until it wakes (`slept`).
    if wake.is_none() && asleep(ctx, id) {
        let mut row = ctx.db.slumber().actor().find(id).unwrap_or_else(|| Slumber { actor: id, since_ms: now, until_ms: ctx.db.activity().id().find(id).map_or(now, |a| a.ends_ms), reason: String::new(), arrived: String::new() });
        if row.reason.is_empty() {
            row.reason = reason.to_string();
            row.arrived = living_rules::reasons::first(reason, now);
        } else {
            living_rules::reasons::add(&mut row.reason, &mut row.arrived, reason, now);
        }
        if ctx.db.slumber().actor().find(id).is_some() {
            ctx.db.slumber().actor().update(row);
        } else {
            ctx.db.slumber().insert(row);
        }
        return true;
    }
    // Minds of other species think less often; being attacked is always worth a thought, and
    // so is whatever woke one.
    let urgent = urgent || wake == Some(Wake::Attack) || woke.is_some();
    // Away from people an animal lives by its instincts: its mind is for encounters
    // (and for being attacked). Keeps thinking where the world is being lived and watched.
    if c.kind != "person" && !urgent {
        let at = ctx.db.body().id().find(id).map(|b| common::pos(&b, now)).unwrap_or((0.0, 0.0));
        if !common::creatures_near(ctx, at, 25.0, now).iter().any(|x| &*x.kind == "person") {
            return false;
        }
    }
    if let Some(sp) = common::species(&c.kind) {
        let min = sp.cognition.think_min_s * 1000;
        let recent = ctx.db.mind_state().id().find(id).map_or(false, |s| now.saturating_sub(s.deliberated_ms) < min);
        if min > 0 && recent && !urgent && ctx.db.deliberation().actor().find(id).is_none() {
            return false;
        }
    }
    let revision = ctx.db.brain().id().find(id).map(|b| b.revision).unwrap_or(0);
    let scene = scene_json(ctx, id, now);
    if let Some(mut d) = ctx.db.deliberation().actor().find(id) {
        living_rules::reasons::add(&mut d.reason, &mut d.arrived, reason, now);
        d.scene = scene;
        d.revision = revision;
        d.updated_ms = now;
        ctx.db.deliberation().actor().update(d);
    } else {
        ctx.db.deliberation().insert(Deliberation { actor: id, controller: c.controller, reason: reason.into(), requested_ms: now, updated_ms: now, scene, revision, arrived: living_rules::reasons::first(reason, now) });
        common::count(|k| k.deliberations += 1);
    }
    true
}

fn round(v: f32) -> f64 {
    (v as f64 * 10.0).round() / 10.0
}

/// What the character currently perceives, as compact JSON for the mind.
/// The scene's list of one's remembered places, with bearings.
pub const PLACES: &str = "places";
/// How many remembered places a scene lists (nearest first).
const PLACES_SHOWN: usize = 12;

const STRUCTURE_LIMIT: usize = 10;

struct SceneStructures {
    individual: Vec<(Structure, f32, bool)>,
    aggregate: Option<(usize, Value)>,
}

#[derive(Default)]
struct SceneStructureCache {
    stamp: i64,
    structures: u64,
    names: u64,
    by_observer: std::collections::HashMap<u32, ((f32, f32), f32, std::rc::Rc<SceneStructures>)>,
}

thread_local! {
    static SCENE_STRUCTURES: std::cell::RefCell<SceneStructureCache> = Default::default();
}

/// Repeated requests at the same position and radius in one transaction share the exact
/// selection. The renderer still reads live contents and fire state for the selected IDs.
fn scene_structures(ctx: &ReducerContext, me: &Character, at: (f32, f32), r: f32) -> std::rc::Rc<SceneStructures> {
    let Some(names) = crate::perception::answers_generation() else {
        return std::rc::Rc::new(select_scene_structures(ctx, me, at, r));
    };
    SCENE_STRUCTURES.with(|cache| {
        let mut cache = cache.borrow_mut();
        let stamp = common::stamp(ctx);
        let structures = common::structures_revision();
        if (cache.stamp, cache.structures, cache.names) != (stamp, structures, names) {
            cache.by_observer.clear();
            (cache.stamp, cache.structures, cache.names) = (stamp, structures, names);
        }
        if let Some((position, radius, selection)) = cache.by_observer.get(&me.id) {
            if (*position, *radius) == (at, r) {
                common::diag(|| "scene.structures:hit", 1);
                return selection.clone();
            }
        }
        common::diag(|| "scene.structures:miss", 1);
        let selection = std::rc::Rc::new(select_scene_structures(ctx, me, at, r));
        cache.by_observer.insert(me.id, (at, r, selection.clone()));
        selection
    })
}

fn select_scene_structures(ctx: &ReducerContext, me: &Character, at: (f32, f32), r: f32) -> SceneStructures {
    let mut individual = Vec::<(Structure, f32, bool)>::with_capacity(STRUCTURE_LIMIT);
    let mut known = None;
    // Group in the same stable distance order as the individual structure list.
    let mut groups = Vec::<(std::rc::Rc<str>, usize, (f32, f32), f32, usize)>::new();
    let mut ordinal = 0;
    common::for_structures_near(ctx, at, r, |s, dist| {
        ordinal += 1;
        let mut named = false;
        if s.kind == "remains" {
            let (kind, readable) = common::remains_label(ctx, s.id, s.owner);
            named = &*kind == "person" && known.get_or_insert_with(|| crate::perception::known_name_ids(ctx, me)).contains(&s.owner);
            if !named && !readable {
                let label = if &*kind == "person" { "stranger" } else { &kind };
                if let Some(group) = groups.iter_mut().find(|group| &*group.0 == label) {
                    group.1 += 1;
                    if dist < group.3 {
                        (group.2, group.3, group.4) = ((s.x, s.y), dist, ordinal);
                    }
                } else {
                    groups.push((std::rc::Rc::from(label), 1, (s.x, s.y), dist, ordinal));
                }
                return;
            }
        }
        let index = individual.partition_point(|(_, earlier, _)| *earlier <= dist);
        if index < STRUCTURE_LIMIT {
            if individual.len() == STRUCTURE_LIMIT {
                individual.pop();
            }
            individual.insert(index, (s.clone(), dist, named));
        }
    });
    if !groups.is_empty() {
        individual.truncate(STRUCTURE_LIMIT - 1);
    }

    groups.sort_by(|a, b| a.3.total_cmp(&b.3).then(a.4.cmp(&b.4)));
    let aggregate = groups.first().map(|(_, _, nearest, distance, _)| {
        let counts: Vec<_> = groups.iter().map(|(label, n, ..)| (&**label, *n)).collect();
        let dir = direction(at, *nearest);
        let text = living_rules::remains::counted_scene(&counts, (*distance, dir));
        let index = individual.partition_point(|(_, earlier, _)| earlier <= distance);
        (index, json!({
            "kind": "counted_remains", "at": [round(nearest.0), round(nearest.1)],
            "dist": round(*distance), "dir": dir, "text": text,
        }))
    });
    SceneStructures { individual, aggregate }
}

pub fn scene_json(ctx: &ReducerContext, id: u32, now: u64) -> String {
    let _span = common::span("perceive.scene_json");
    common::diag(|| "scene_json", 1);
    let w = common::world(ctx);
    let Some(me) = ctx.db.character().id().find(id) else { return "{}".into() };
    let Some(b) = ctx.db.body().id().find(id) else { return "{}".into() };
    let at = pos(&b, now);
    let map = common::map(ctx);
    let mut you = JMap::new();
    you.insert("id".into(), json!(id));
    you.insert("name".into(), json!(me.name));
    you.insert("kind".into(), json!(me.kind));
    if let Some(form) = crate::sex::word(ctx, &me) {
        you.insert("form".into(), json!(form));
    }
    you.insert("at".into(), json!([round(at.0), round(at.1)]));
    you.insert("terrain".into(), json!(map.at(at.0, at.1).name()));
    if let Some(sp) = common::species(&me.kind).filter(|s| !s.eats.is_empty()) {
        you.insert("you eat".into(), json!(sp.eats));
    }
    {
        let w = common::world(ctx);
        let life = common::life_of(ctx, &me.kind);
        let years = life.years_old(common::age_days(&me, &w, now), common::pace(&w));
        you.insert("age".into(), json!(format!("{:.0} years ({})", years.floor(), common::stage_of(ctx, &me, &w, now).name())));
    }
    // What one knows of one's own body and skill (inborn and practised).
    let body = living_rules::genes::notable(&common::genes_of(ctx, id));
    if !body.is_empty() {
        you.insert("your body".into(), json!(body.join(", ")));
    }
    let skills: JMap<String, Value> = common::practice_of(ctx, id).into_iter().filter(|(_, n)| *n >= 10).map(|(s, n)| (s, json!(living_rules::genes::practised(n)))).collect();
    if !skills.is_empty() {
        you.insert("your skills".into(), Value::Object(skills));
    }
    let partner = ctx
        .db
        .character()
        .parent_a()
        .filter(id)
        .chain(ctx.db.character().parent_b().filter(id))
        .max_by_key(|c| c.born_ms)
        .map(|c| if c.parent_a == id { c.parent_b } else { c.parent_a })
        .filter(|p| *p != 0);
    if let Some(v) = ctx.db.vitals().id().find(id) {
        let n = common::needs(&v, now);
        you.insert("health".into(), json!(n.hp.round()));
        you.insert("hunger".into(), json!(n.hunger.round()));
        you.insert("energy".into(), json!(n.energy.round()));
        // Breath and focus now, and why one walks slower if one does (the rules' words,
        // which a player's status shows too).
        let (breath, focus) = crate::breath::levels(&v, now);
        you.insert("stamina".into(), json!(breath.round()));
        if focus < v.focus_max - 0.5 {
            you.insert(common::scripts(ctx).text_of("pool_word", "focus").unwrap_or_else(|| "focus".into()), json!(focus.round()));
        }
        let slowed = common::scripts(ctx).slowed(&living_rules::script::SkillCtx { actor: crate::act::facts(ctx, id, now), ..Default::default() });
        if !slowed.is_empty() {
            you.insert("slowed".into(), json!(slowed));
        }
    }
    let pack: JMap<String, Value> = common::inv_list(ctx, id as u64).into_iter().map(|(k, q)| (k, json!(q))).collect();
    you.insert("pack".into(), Value::Object(pack));
    let my_community = ctx.db.membership().member().find(id).map(|m| m.community);
    if let Some(c) = my_community.and_then(|c| ctx.db.community().id().find(c)) {
        you.insert("community".into(), json!({"name": c.name, "home": [round(c.home_x), round(c.home_y)]}));
    }
    if me.kind == "person" {
        you.insert("knows_how_to".into(), json!(common::knows(ctx, id)));
        let tablets: Vec<Value> = ctx.db.artifact().holder().filter(id as u64).map(|a| json!({"by": a.author_name, "topic": a.topic})).collect();
        if !tablets.is_empty() {
            you.insert("tablets".into(), Value::Array(tablets));
        }
    }
    if let Some(a) = ctx.db.activity().id().find(id) {
        let decided = if a.node == crate::act::ACT { " (as you decided)" } else { "" };
        you.insert("doing".into(), json!(format!("{}{decided}", a.label)));
    }
    // Having given in is a social fact both sides know.
    let hold = common::scripts(ctx).num_of("yield_ms", "person", 20_000.0) as f32;
    let gave_in = |who: u32| crate::act::yielded_ago(ctx, who, now).filter(|ago| *ago < hold).map(|ago| (ago / 1000.0).round());
    if let Some(s) = gave_in(id) {
        you.insert("yielded".into(), json!(format!("you gave in {s:.0}s ago: while it holds ({:.0}s) you do not strike back", hold / 1000.0)));
    }
    let waiting: Vec<String> = ctx.db.act_queue().actor().filter(id).filter_map(|p| living_rules::acts::from_json(&p.node).ok()).map(|a| living_rules::graph::describe(&living_rules::graph::Node::Do(a))).collect();
    if !waiting.is_empty() {
        you.insert("decided, not yet done".into(), json!(waiting));
    }
    // Standing proposals between you and others (social facts both sides know).
    // Under `prompt_parity`, the private `join_request` table (which has no player view) is
    // omitted from the scene; bond offers stay (players have `my_bond_offers`, both ways) as
    // trade offers do (`my_offers`).
    let laws = common::laws(ctx);
    let parity = laws.prompt_parity;
    let ago = |t: u64| format!("{}s ago", now.saturating_sub(t) / 1000);
    let window = (laws.bond_window_s * 1000.0) as u64;
    let mut asked = Vec::new();
    for o in ctx.db.bond_offer().to().filter(id).filter(|o| now.saturating_sub(o.at_ms) <= window) {
        asked.push(json!({"from": o.from, "name": common::label_for(ctx, &me, o.from), "asks": "to start a family with you (conceive toward them to accept, or decline)", "bond": o.id, "when": ago(o.at_ms)}));
    }
    let join_ms = (laws.join_window_s * 1000.0) as u64;
    for o in ctx.db.trade_offer().to().filter(id).filter(|o| now <= o.ends_ms(laws.trade_window_s)) {
        asked.push(json!({"from": o.from, "name": common::label_for(ctx, &me, o.from), "asks": format!("a trade: their {} {} for your {} {} (accept to exchange, or decline)", o.give_qty, o.give_item, o.want_qty, o.want_item), "offer": o.id, "when": ago(o.at_ms)}));
    }
    if !parity {
        if let Some(m) = ctx.db.membership().member().find(id) {
            for r in ctx.db.join_request().iter().filter(|r| r.community == m.community && now.saturating_sub(r.at_ms) <= join_ms) {
                asked.push(json!({"from": r.asker, "name": common::label_for(ctx, &me, r.asker), "asks": "to join your community (welcome them to let them in)", "when": ago(r.at_ms)}));
            }
        }
    }
    if !asked.is_empty() {
        you.insert("asked of you".into(), Value::Array(asked));
    }
    let mut mine = Vec::new();
    for o in ctx.db.bond_offer().from().filter(id).filter(|o| now.saturating_sub(o.at_ms) <= window) {
        mine.push(json!({"to": o.to, "name": common::label_for(ctx, &me, o.to), "you asked": "to start a family (decline toward them to withdraw)", "bond": o.id, "when": ago(o.at_ms)}));
    }
    for o in ctx.db.trade_offer().from().filter(id).filter(|o| now <= o.ends_ms(laws.trade_window_s)) {
        mine.push(json!({"to": o.to, "name": common::label_for(ctx, &me, o.to), "you asked": format!("a trade: your {} {} for their {} {}", o.give_qty, o.give_item, o.want_qty, o.want_item), "offer": o.id, "when": ago(o.at_ms)}));
    }
    if !mine.is_empty() {
        you.insert("you are waiting on".into(), Value::Array(mine));
    }
    let hour = common::hour(&w, now);
    let senses = common::senses_of(ctx, id, &w, now);
    let r = senses.sight;
    if let Some(gaze) = senses.gaze {
        you.insert("gaze".into(), json!(gaze.band.name()));
    }
    let time = json!({"day": living_rules::day_of(now, w.epoch_ms, w.day_ms), "hour": round(hour), "night": common::scripts(ctx).is_night(hour), "season": common::season(ctx, now), "sight": r});

    let mut creatures = Vec::new();
    // Each person listed, by the id the scene shows them under (a far figure's handle).
    let mut shown_as: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    // What the character sees (sight and a clear sight line), each as it perceives them (the
    // `perceived_of` projection a player's view carries too).
    let (in_sight, heard_now) = crate::perception::sensed(ctx, id, at, now);
    // Under heed (an AI character, the law on): the individuals are listed in full and the rest
    // of what it sees is its throng, told as anonymous lines (`throngs`); the hidden 14-nearest
    // cap is gone (docs/ATTENTION_BUDGET.md §7). Earshot still reads sight (speech consent).
    let heed = crate::heed::applies(ctx, id);
    let (in_sight, throng) = if heed { crate::heed::split(ctx, &me, at, in_sight, now) } else { (in_sight, Vec::new()) };
    let sc = common::scripts(ctx);
    for c in &in_sight {
        let Some(ch) = ctx.db.character().id().find(c.id) else { continue };
        let seen = crate::perception::project(ctx, &me, &ch, now);
        // Too far away to make out: neither who they are nor whose community (far-label).
        let far = ch.kind == "person" && seen.name.is_empty() && seen.label == living_rules::script::FAR_PERSON;
        let mut o = JMap::new();
        // A figure too far away to make out is named by its sighting's handle, never its id
        // (far-handle); a person made out joins any handle the mind had for them.
        let shown = if far { crate::far::handle_for(ctx, me.id, c.id, now) } else {
            if ch.kind == "person" && ch.id != me.id {
                crate::far::made_out(ctx, &me, c.id, now);
                // Made out at full sight: the mind remembers their body's sex with them.
                crate::sex::remember(ctx, &me, &ch, now);
            }
            c.id
        };
        o.insert("id".into(), json!(shown));
        if ch.kind == "person" {
            shown_as.insert(c.id, shown);
        }
        if !seen.name.is_empty() {
            o.insert("name".into(), json!(seen.name));
        } else if ch.kind == "person" {
            o.insert("who".into(), json!(seen.label));
        }
        if !far && my_community.is_some() && ctx.db.membership().member().find(c.id).map(|m| m.community) == my_community {
            o.insert("community".into(), json!("yours"));
        }
        o.insert("kind".into(), json!(ch.kind));
        // Their body's form by sex and stage, the rules' word (`sex_words()`; body-sex): seen
        // near or far, as a player's screen draws them in full at any distance they are seen.
        if let Some(form) = crate::sex::word(ctx, &ch) {
            o.insert("form".into(), json!(form));
        }
        match ch.stage {
            0 => {
                o.insert("age".into(), json!(if ch.kind == "person" { "baby" } else { "newborn" }));
            }
            1 => {
                o.insert("age".into(), json!(if ch.kind == "person" { "child" } else { "young" }));
            }
            3 => {
                o.insert("age".into(), json!("old"));
            }
            _ => {}
        }
        if !parity || !far {
            if ch.parent_a == id || ch.parent_b == id {
                o.insert("family".into(), json!("your child"));
            } else if me.parent_a == ch.id || me.parent_b == ch.id {
                o.insert("family".into(), json!("your parent"));
            } else if partner == Some(ch.id) {
                o.insert("family".into(), json!("your partner (you have children together)"));
            }
        }
        o.insert("dist".into(), json!(round(c.dist)));
        o.insert("dir".into(), json!(direction(at, c.pos)));
        if let Some(doing) = crate::perception::doing_of(ctx, c.id, (id, &me.kind, at), &in_sight, now) {
            o.insert("doing".into(), json!(doing));
        }
        // What their body visibly shows, and how far into it (docs/PERCEPTION.md, "What someone is
        // visibly doing"): the move or act a player sees drawn, its phase, and whom it is aimed
        // at when that is me or someone I see. Under `prompt_parity`, `about to release` degrades
        // to the visible `winding up` phase a player sees.
        if let Some(v) = crate::perception::visibly(ctx, &sc, c.id, now) {
            let mut m = JMap::new();
            m.insert("is".into(), json!(v.skill));
            let phase = if parity && v.phase == living_rules::doing::Phase::AboutToRelease {
                living_rules::doing::Phase::WindingUp
            } else {
                v.phase
            };
            m.insert("phase".into(), json!(phase.word()));
            if v.at(id, at, c.pos) {
                m.insert("at".into(), json!("you"));
            } else if v.target != 0 && in_sight.iter().any(|x| x.id == v.target) {
                m.insert("at".into(), json!(v.target));
            }
            o.insert("visibly".into(), Value::Object(m));
        }
        if !parity && ch.kind == "person" {
            if let Some(s) = gave_in(c.id) {
                o.insert("yielded".into(), json!(format!("gave in {s:.0}s ago")));
            }
        }
        if seen.hp >= 0.0 {
            o.insert("health".into(), json!(format!("{:.0} of {:.0}", seen.hp, seen.max_hp)));
        }
        if let Some(v) = ctx.db.vitals().id().find(c.id) {
            let n = common::needs(&v, now);
            // The wound one can tell: the projection's band (none when the law hides health).
            let wound = match seen.band {
                0 => "barely alive",
                1 => "badly wounded",
                2 => "hurt",
                _ => "",
            };
            // Hunger shows too when `prompt_parity` is off; under `prompt_parity`, players see
            // only wounds on `seen_characters` (no hunger or cold on other bodies).
            let hunger = if parity {
                ""
            } else if n.hunger >= 85.0 {
                "starving"
            } else if n.hunger >= 60.0 && ch.stage <= 1 {
                "hungry"
            } else {
                ""
            };
            let looks = [wound, hunger].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
            if !looks.is_empty() {
                o.insert("looks".into(), json!(looks));
            }
            if !parity && ch.kind == "person" && ch.stage == 0 {
                if let Ok(state) = crate::act::body_state(ctx, ch.id, now) {
                    o.insert("looks".into(), json!(state.looks()));
                }
            }
        }
        creatures.push(Value::Object(o));
        if !heed && creatures.len() >= 14 {
            break;
        }
    }

    // Creatures smelled beyond sight: only kind, rough direction and distance (and an id to
    // go after), at most the 3 nearest of each kind.
    let mut smelled = Vec::new();
    let mut per_kind: Vec<(std::rc::Rc<str>, u32)> = Vec::new();
    for c in common::smelled_near(ctx, id, &me.kind, at, r, now) {
        if c.id == id {
            continue;
        }
        let n = match per_kind.iter_mut().find(|k| k.0 == c.kind) {
            Some(k) => {
                k.1 += 1;
                k.1
            }
            None => {
                per_kind.push((c.kind.clone(), 1));
                1
            }
        };
        if n <= 3 {
            let far = if c.dist < 25.0 { "not far" } else if c.dist < 45.0 { "far" } else { "very far" };
            smelled.push(json!({"kind": &*c.kind, "id": c.id, "dir": direction(at, c.pos), "dist": format!("{far}, about {:.0} tiles", (c.dist / 10.0).round() * 10.0)}));
        }
    }

    let mut groups: Vec<(String, u32, Value)> = Vec::new();
    for (n, d) in common::resources_near(ctx, at, r) {
        let amount = common::amount_now(ctx, &common::stock_of(ctx, &n), now).floor();
        if let Some(g) = groups.iter_mut().find(|g| g.0 == n.kind) {
            g.1 += 1;
            continue;
        }
        groups.push((n.kind.clone(), 1, json!({"id": n.id, "at": [round(n.x), round(n.y)], "dist": round(d), "dir": direction(at, (n.x, n.y)), "amount": amount})));
    }
    let resources: Vec<Value> = groups.into_iter().map(|(k, n, near)| json!({"kind": k, "count": n, "nearest": near})).collect();

    let selection = scene_structures(ctx, &me, at, r);
    let mut structures = Vec::with_capacity(STRUCTURE_LIMIT);
    for (s, d, named) in &selection.individual {
        let d = *d;
        let remains = s.kind == "remains";
        let mut o = json!({"id": s.id, "kind": s.kind, "at": [round(s.x), round(s.y)], "dist": round(d), "dir": direction(at, (s.x, s.y))});
        if remains {
            let label = ctx.db.character().id().find(s.owner).map_or_else(
                || "a stranger".to_owned(),
                |dead| if *named {
                    dead.name
                } else {
                    crate::perception::unnamed(&dead, false)
                },
            );
            o["of"] = json!(label);
        } else if let Some(by) = common::owner_label(ctx, &me, s.owner, &s.kind) {
            o["by"] = json!(by);
        }
        // A fire that needs no feeding burns; one that burns fuel burns while it has fuel (what
        // anyone near it sees: the flames, and roughly how much is left on it).
        let sc = common::scripts(ctx);
        let t = sc.structure(&s.kind);
        if let Some(b) = &t.burns {
            let (lit, fuel) = crate::act::fire_state(ctx, &s, now);
            o["state"] = json!(if lit { format!("burning, about {:.0} hours of {} left on it", (fuel / b.rate).max(0.5), b.fuel) } else { "out".to_string() });
        } else if t.fire() {
            o["state"] = json!("burning");
        }
        if s.kind == "sign" {
            if let Some(a) = ctx.db.artifact().holder().filter(STRUCTURE_BIT | s.id).next() {
                o["by"] = json!(a.author_name);
                o["note"] = json!("a written sign; read it to know what it says");
            }
        }
        if s.kind == "gate" {
            if let Some(g) = ctx.db.gate().id().find(s.id) {
                o["state"] = json!(if g.open { "open" } else { "shut" });
                if let Some(c) = ctx.db.community().id().find(g.community) {
                    o["kept_by"] = json!(c.name);
                }
            }
        }
        if s.kind == "house" {
            if let Some(whose) = common::owner_label(ctx, &me, s.owner, &s.kind) {
                o["home_of"] = json!(whose);
            }
        }
        if s.kind == "remains" || t.holds.is_some() {
            // Under `perceived_holds_on`, beyond arm's length only what one saw inside it, and when.
            // Under `prompt_parity` alone, a store's contents are omitted; with `perceived_holds_on`
            // too, what one saw inside it is what a player's `my_seen_stores` shows, so it stays.
            let holds_law = common::laws(ctx).perceived_holds_on;
            if holds_law && d > crate::stores::LOOK_M {
                match crate::stores::remembered(ctx, id, s.id) {
                    Some(r) => {
                        o["contents"] = Value::Object(r.items.into_iter().zip(r.qty).map(|(k, q)| (k, json!(q))).collect());
                        o["contents_seen"] = json!(living_rules::day_clock(r.seen_ms, w.epoch_ms, w.day_ms));
                    }
                    None => o["contents"] = json!("not looked into"),
                }
            } else if holds_law || !parity {
                let inv: JMap<String, Value> = common::inv_list(ctx, STRUCTURE_BIT | s.id).into_iter().map(|(k, q)| (k, json!(q))).collect();
                o["contents"] = Value::Object(inv);
            }
        }
        structures.push(o);
    }
    if let Some((index, entry)) = &selection.aggregate {
        structures.insert(*index, entry.clone());
    }

    // Nearest notable terrain within sight.
    let mut terrain = JMap::new();
    let (tx, ty) = (at.0.floor() as i32, at.1.floor() as i32);
    let ri = r as i32;
    use living_rules::map::Terrain;
    for kind in [Terrain::Water, Terrain::Forest, Terrain::Rock, Terrain::Road, Terrain::Wall, Terrain::Drop, Terrain::Low] {
        let mut best: Option<(f32, (f32, f32))> = None;
        for dy in -ri..=ri {
            for dx in -ri..=ri {
                if map.get(tx + dx, ty + dy) == kind {
                    let p = ((tx + dx) as f32 + 0.5, (ty + dy) as f32 + 0.5);
                    let d = dist(at, p);
                    if d <= r && best.map_or(true, |b| d < b.0) {
                        best = Some((d, p));
                    }
                }
            }
        }
        if let Some((d, p)) = best {
            // A class whose name does not say what it does is told in words, with how it meets
            // the foot and the eye ("south 5, a drop to ground at another level (...): you can
            // see past it but not walk through it").
            let said = match kind.words() {
                Some(w) => format!("{} {:.0}, {w}: {}", direction(at, p), d, kind.passage()),
                None => format!("{} {:.0}", direction(at, p), d),
            };
            terrain.insert(kind.name().into(), json!(said));
        }
    }

    let mut scene = json!({"you": you, "time": time, "creatures": creatures, "resources": resources, "structures": structures, "terrain_near": terrain});
    if heed {
        // The throng in its own array, never among `creatures` (no ids: recall builds no key
        // from it), and how many players are in it for the mind service's level of detail
        // (`_stage`, which the service strips before any prompt: a player in a mind's throng
        // keeps it on stage; docs/ATTENTION_BUDGET.md v2.1 point 4).
        if !throng.is_empty() {
            scene["throngs"] = Value::Array(crate::heed::throng_lines(ctx, id, at, &throng, now));
            let players = crate::heed::players_in(ctx, &throng);
            if players > 0 {
                scene["_stage"] = json!({"throng_players": players});
            }
        }
        // The character's own heed for its mind (`_heed`: capacity, by its own policy or its
        // instinct, the rules' whys, the last refusal), which the service renders as its own
        // prompt section and strips from the scene.
        if let Some(n) = crate::heed::scene_note(ctx, &me, now) {
            scene["_heed"] = n;
        }
    }
    // What the character's mind reads of its body (`_body`: the accepted brief and its time left, the
    // delegated step, whether a body controller holds it; docs/NEURAL_BODY.md), rendered by the mind
    // service as its own prompt section and stripped from the scene. Never while the law is off.
    if let Some(n) = crate::delegation::scene_note(ctx, id, now) {
        scene["_body"] = n;
    }
    // Whom a line said now would reach, at each way, among the people listed above (earshot;
    // the rule speech gives the words by), each as the scene shows them. Under heed it reads
    // sight (speech consent): someone in the throng counts, told as someone in the throng.
    if me.kind == "person" && common::laws(ctx).earshot {
        let in_throng = |x: u32| throng.iter().any(|c| c.id == x);
        let ways = crate::earshot::reach(ctx, id, at, |x| shown_as.contains_key(&x) || in_throng(x), now);
        let words = crate::earshot::words(&ways, |x| if in_throng(x) { crate::heed::throng_label(ctx, id, x, now) } else { format!("{} (#{})", common::label_for(ctx, &me, x), shown_as.get(&x).copied().unwrap_or(x)) });
        if !words.is_empty() {
            scene[living_rules::script::speech::EARSHOT] = json!(words);
        }
    }
    if !smelled.is_empty() {
        scene[living_rules::species::SMELLED] = Value::Array(smelled);
    }
    // Remembered places (docs/MOVEMENT_MIND.md, step 3): each of one's own places, which way and
    // how far from here, in the words used for what is in sight (`living_rules::bearing`, shared
    // with the mind's talk-turn place lists), nearest first. Only one's own: a place one does not
    // know is not listed. A deliberation's place list leaves the way to this.
    let mut places: Vec<(f32, Value)> = ctx
        .db
        .place()
        .actor()
        .filter(id)
        .map(|p| {
            let d = common::dist(at, (p.x, p.y));
            (d, json!({"name": p.name, "dir": common::direction(at, (p.x, p.y)), "dist": living_rules::bearing::rough_dist(d)}))
        })
        .collect();
    if !places.is_empty() {
        places.sort_by(|a, b| a.0.total_cmp(&b.0));
        scene[PLACES] = Value::Array(places.into_iter().take(PLACES_SHOWN).map(|(_, v)| v).collect());
    }
    // While sight has a field (the `fov_on` law): which way one faces, and what one hears but
    // cannot see, in a person's words (what it sounds like, where from the way one faces and by
    // the compass, how far), never who it is.
    if common::senses_of(ctx, id, &w, now).field.is_some() {
        let heading = ctx.db.body().id().find(id).map_or(0.0, |b| common::facing_at(&b, now));
        scene["you"]["facing"] = json!(living_rules::sight::COMPASS8[living_rules::sight::compass8(at, (at.0 + heading.cos(), at.1 + heading.sin())) as usize]);
        let laws = common::laws(ctx);
        let heard: Vec<Value> = heard_now
            .iter()
            .take(8)
            .map(|c| {
                let band = living_rules::sight::heard_band(c.dist, laws.heard_near_m, laws.heard_close_m);
                let (what, wh, far) = living_rules::sight::heard_words(&crate::perception::heard_kind(ctx, &c.kind), at, heading, c.pos, band);
                json!({"what": what, "where": wh, "how far": far})
            })
            .collect();
        if !heard.is_empty() {
            scene[living_rules::sight::HEARD] = Value::Array(heard);
        }
    }
    scene.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cries_prompt_parents_then_one_nearest_caring_adult() {
        let adults = [(1, 4.0, true, true), (2, 5.0, true, true), (3, 1.0, false, true), (4, 0.5, false, false)];
        assert_eq!(cry_carers(&adults), vec![1, 2]);
        assert_eq!(cry_carers(&adults[2..]), vec![3]);
        assert!(cry_carers(&adults[3..]).is_empty());
        assert_eq!(cry_carers(&[(4, 2.0, false, true), (3, 2.0, false, true)]), vec![3]);
    }

    #[test]
    fn same_cause_merges_pending_and_limits_completed_reminders() {
        let mut cry = cry_state(None, 9, vec![InfantNeed::Hungry]);
        assert!(cry_prompt_due(&cry, 1, 10_000, true), "an unrelated pending reason still receives the cry");
        cry.prompted.push(CryPrompt { carer: 1, at_ms: 10_000 });
        assert!(!cry_prompt_due(&cry, 1, 55_000, false));
        assert!(!cry_prompt_due(&cry, 1, 130_000, true), "pending cry never retriggers");
        assert!(cry_prompt_due(&cry, 1, 130_000, false));
        assert!(cry_prompt_due(&cry, 2, 11_000, false), "a newly responsible parent can respond");
        let changed = cry_state(Some(&cry), 9, vec![InfantNeed::Hungry, InfantNeed::Cold]);
        assert!(cry_prompt_due(&changed, 1, 11_000, true), "new distress merges immediately");
        let starving = cry_state(Some(&cry), 9, vec![InfantNeed::Starving]);
        assert!(cry_prompt_due(&starving, 1, 11_000, false));
        let wounded = cry_state(Some(&cry), 9, vec![InfantNeed::Hungry, InfantNeed::BadlyWounded]);
        let critical = cry_state(Some(&wounded), 9, vec![InfantNeed::Hungry, InfantNeed::BarelyAlive]);
        assert!(cry_prompt_due(&critical, 1, 11_000, true));
        assert_eq!(cry_state(Some(&cry), 9, vec![InfantNeed::Hungry]), cry);
    }

    #[test]
    fn cries_keep_each_physical_cause() {
        use living_rules::script::BodyState;
        assert_eq!(infant_needs(BodyState::default()), vec![InfantNeed::Unsettled]);
        assert_eq!(infant_needs(BodyState { hungry: true, cold: true, wound: living_rules::script::Wound::Hurt, starving: false }),
            vec![InfantNeed::Hungry, InfantNeed::Cold, InfantNeed::Hurt]);
        assert_eq!(infant_needs(BodyState { hungry: true, starving: true, ..Default::default() }), vec![InfantNeed::Starving]);
    }

    #[test]
    fn due_reminder_merges_unrelated_pending_reason_but_preserves_pending_cry() {
        let mut cry = cry_state(None, 9, vec![InfantNeed::Hungry]);
        record_cry_prompt(&mut cry, 1, 10_000);
        for (reason, due) in [
            ("A new day. You long for another child.", true),
            ("A new day.\nMira, a baby, is crying and looks hungry, cold", false),
            ("A new day.\nYou hear Mira crying.", false),
            ("Nora, a baby, is crying and looks hungry", true),
            ("You hear Nora crying.", true),
        ] {
            let pending = Some(reason);
            let pending_cry = pending.is_some_and(|reason| pending_infant_cry(reason, Some("Mira")));
            assert_eq!(cry_prompt_due(&cry, 1, 130_000, pending_cry), due, "{reason}");
        }
        // A carer who does not know the baby's name was told "a baby" and matches that.
        assert!(pending_infant_cry("A new day.\nA baby is crying and looks hungry", None));
        assert!(pending_infant_cry("You hear a baby crying.", None));
        assert!(!pending_infant_cry("You hear Mira crying.", None));
    }

    #[test]
    fn one_parents_reminder_preserves_the_others_pending_cry() {
        let mut cry = cry_state(None, 9, vec![InfantNeed::Hungry]);
        record_cry_prompt(&mut cry, 1, 10_000);
        record_cry_prompt(&mut cry, 2, 10_000);
        assert!(cry_prompt_due(&cry, 1, 130_000, false));
        record_cry_prompt(&mut cry, 1, 130_000);
        assert!(!cry_prompt_due(&cry, 2, 130_000, true));
        assert!(!cry_prompt_due(&cry, 2, 250_000, true));
        assert!(cry_prompt_due(&cry, 2, 130_000, false));
    }

    #[test]
    fn the_one_an_event_was_done_to_reads_it_as_done_to_them() {
        let death = "{a} was killed by {b} after yielding";
        assert_eq!(rendered(death, "a stranger", "Bram", false), "A stranger was killed by Bram after yielding");
        assert_eq!(rendered(death, "Edda", "a stranger", false), "Edda was killed by a stranger after yielding");
        assert_eq!(rendered(death, "a stranger", "Bram", true), "A stranger was killed by you after yielding");
        assert_eq!(rendered("{a} was killed by {b}", "Edda", "Bram", true), "Edda was killed by you");
        let took = "{a} took 4 berries from {b}'s storage";
        assert_eq!(rendered(took, "a stranger", "Bortha", false), "A stranger took 4 berries from Bortha's storage");
        assert_eq!(rendered(took, "a stranger", "Bortha", true), "A stranger took 4 berries from your storage");
        assert_eq!(rendered("{a} gives in, guard down and hands raised", "a child", "", false), "A child gives in, guard down and hands raised");
    }

    #[test]
    fn exp_id_cache_drops_dirty_observers_on_rollback_and_keeps_on_commit() {
        let mut c = ExpIdCache::new();
        c.sync_with(10, |_| true);
        c.ids.insert(1, vec![1, 2, 3]);
        c.ids.insert(2, vec![10]);
        // Tx 20 mutates observer 1 with probe (1, 4), then commits.
        c.sync_with(20, |_| true);
        c.ids.get_mut(&1).unwrap().push(4);
        c.dirty.insert(1);
        c.probe = Some((1, 4));
        // Tx 30 sees probe 4 exists -> observer 1 kept.
        c.sync_with(30, |pid| pid == 4);
        assert_eq!(c.ids.get(&1).map(|v| v.as_slice()), Some(&[1, 2, 3, 4][..]));
        // Tx 30 mutates observer 1 with probe (1, 5) and rolls back.
        c.ids.get_mut(&1).unwrap().push(5);
        c.dirty.insert(1);
        c.probe = Some((1, 5));
        // Tx 40 sees probe 5 missing -> dirty observer 1 dropped, clean observer 2 kept.
        c.sync_with(40, |_| false);
        assert!(!c.ids.contains_key(&1));
        assert_eq!(c.ids.get(&2).map(|v| v.as_slice()), Some(&[10][..]));
        // Tx 40 mutates observer 2, then forgets observer 2 (clearing probe) -> tx 50 drops any remaining dirty observer safely.
        c.ids.insert(3, vec![30]);
        c.dirty.insert(3);
        c.probe = Some((2, 99));
        c.ids.remove(&2);
        c.probe = None;
        c.sync_with(50, |_| true);
        assert!(!c.ids.contains_key(&3));
    }
}
