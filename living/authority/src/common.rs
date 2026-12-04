//! Shared authority helpers: caches, time, positions, needs, inventory, spatial queries.

use crate::tables::*;
use living_rules::graph::Node;
use living_rules::map::{chunks_around, Map};
use living_rules::script::Scripts;
use spacetimedb::{ReducerContext, Table};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

thread_local! {
    static MAP: RefCell<Option<Rc<Map>>> = const { RefCell::new(None) };
    /// The compiled scripts, by the script revision and the law revision whose values they hold
    /// (`None`: written in this transaction or one that may have rolled back; laid over again).
    static SCRIPTS: RefCell<Option<(u32, Option<u32>, Rc<Scripts>)>> = const { RefCell::new(None) };
    static GRAPHS: RefCell<HashMap<u32, (u32, Rc<Compiled>)>> = RefCell::new(HashMap::new());
    /// Genes never change after birth.
    static GENES: RefCell<HashMap<u32, Rc<living_rules::genes::Genes>>> = RefCell::new(HashMap::new());
}

/// Drop a dead character's cached genes, compiled graph, and per-character caches.
pub fn forget_cached(id: u32) {
    GENES.with(|c| c.borrow_mut().remove(&id));
    GRAPHS.with(|g| g.borrow_mut().remove(&id));
    CHAR_BRIEF.with(|c| c.borrow_mut().drop_entry(&id));
    crate::perception::forget_cached(id);
}

/// A character's genes (cached; empty, i.e. all ordinary, when it has none).
pub fn genes_of(ctx: &ReducerContext, id: u32) -> Rc<living_rules::genes::Genes> {
    if let Some(g) = GENES.with(|c| c.borrow().get(&id).cloned()) {
        return g;
    }
    let Some(row) = ctx.db.genome().id().find(id) else { return Rc::new(Default::default()) };
    let g: Rc<living_rules::genes::Genes> = Rc::new(serde_json::from_str(&row.genes).unwrap_or_default());
    GENES.with(|c| c.borrow_mut().insert(id, g.clone()));
    g
}

/// Uses per skill.
pub fn practice_of(ctx: &ReducerContext, id: u32) -> std::collections::BTreeMap<String, u32> {
    ctx.db.practice().actor().filter(id).map(|p| (p.skill, p.uses)).collect()
}

/// One more successful use of a skill.
pub fn practise(ctx: &ReducerContext, id: u32, skill: &str) {
    let _detail = detail_span("common.practise");
    if !living_rules::genes::is_skilled(skill) {
        return;
    }
    match ctx.db.practice().by_actor_skill().filter((id, skill)).next() {
        Some(mut p) => {
            p.uses += 1;
            ctx.db.practice().id().update(p);
        }
        None => {
            ctx.db.practice().insert(Practice { id: 0, actor: id, skill: skill.into(), uses: 1 });
        }
    }
}

thread_local! {
    /// Benchmark profiling (the clock's `profile` flag, read at the start of each scheduled reducer).
    static PROFILE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn set_profiling(on: bool) {
    PROFILE.with(|p| p.set(on));
}

thread_local! {
    /// While profiling with the `profile_detail` law: the parts of an evaluation are timed too.
    static DETAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Set at each tick from `set_profile` and the `profile_detail` law.
pub fn set_profile_detail(on: bool) {
    DETAIL.with(|p| p.set(on));
}

/// A span for a part of an evaluation: timed only while profiling with `profile_detail`.
pub fn detail_span(name: &str) -> Option<spacetimedb::log_stopwatch::LogStopwatch> {
    (DETAIL.with(|p| p.get()) && PROFILE.with(|p| p.get())).then(|| spacetimedb::log_stopwatch::LogStopwatch::new(name))
}

thread_local! {
    /// While profiling: graph scenes built since the last report, the creatures they saw in
    /// all, and the most one saw.
    static SCENES: std::cell::Cell<(u64, u64, u64)> = const { std::cell::Cell::new((0, 0, 0)) };
}

/// While profiling: a behaviour graph's scene saw `n` creatures (`tools/bench.py` reports the
/// mean per scene).
pub fn note_scene(n: usize) {
    if PROFILE.with(|p| p.get()) {
        SCENES.with(|s| {
            let (b, t, m) = s.get();
            s.set((b + 1, t + n as u64, m.max(n as u64)));
        });
    }
}

thread_local! {
    /// Diagnostic counts while profiling (docs/BATTLE_SCALE.md): percepts by kind and how many
    /// woke their observer, onlookers per witnessed event, requests to think by reason, graph
    /// evaluations by trigger, wakes. Logged once a second by `report_diag`, then cleared.
    static DIAG: RefCell<std::collections::BTreeMap<std::borrow::Cow<'static, str>, u64>> = const { RefCell::new(std::collections::BTreeMap::new()) };
}

/// Count `n` under the key `key()` while profiling (no work otherwise). A fixed key (`|| "wake"`)
/// costs no allocation, so counting in hot loops does not weigh on what is measured.
pub fn diag<K: Into<std::borrow::Cow<'static, str>>>(key: impl FnOnce() -> K, n: u64) {
    if PROFILE.with(|p| p.get()) {
        DIAG.with(|d| *d.borrow_mut().entry(key().into()).or_default() += n);
    }
}

/// One line a second while profiling: the counts since the last report.
pub fn report_diag() {
    // The rules' script call counts (`living_rules::script::calls`), taken every second so a
    // window's first report holds only that second's calls.
    let calls = living_rules::script::calls::take();
    if PROFILE.with(|p| p.get()) {
        use living_rules::script::calls as c;
        let named = [
            ("eval:script_calls", c::SKILL),
            ("eval:status_calls", c::STATUS_ASKED),
            ("eval:status_memo", c::STATUS_MEMO),
            ("eval:status_run", c::STATUS_RUN),
            ("eval:status_parts_asked", c::PARTS_ASKED),
            ("eval:status_parts_joined", c::PARTS_JOINED),
            ("eval:status_part_memo", c::PART_MEMO),
            ("eval:status_part_run", c::PART_RUN),
            ("status_parts:checked", c::STATUS_CHECKED),
            ("status_parts:differed", c::STATUS_DIFFERED),
        ];
        for (k, i) in named {
            if calls[i] > 0 {
                diag(|| k, calls[i]);
            }
        }
        // Runs of each part by its place in `status_parts()`.
        for i in 0..living_rules::script::body::MAX_PARTS {
            let n = calls[c::PART_RUN_BY + i];
            if n > 0 {
                diag(|| format!("eval:status_part_run:{i}"), n);
            }
        }
        let m = DIAG.with(|d| std::mem::take(&mut *d.borrow_mut()));
        if !m.is_empty() {
            log::info!("diag: {}", serde_json::to_string(&m).unwrap_or_default());
        }
    }
}

/// While profiling, once a second: what graph scenes saw since the last report, one log line.
pub fn report_scenes() {
    if PROFILE.with(|p| p.get()) {
        let (b, t, m) = SCENES.with(|s| s.replace((0, 0, 0)));
        log::info!("scene seen: builds={b} seen={t} max={m}");
    }
}

/// A named timing span logged by the host while profiling is on (see `tools/bench.py`).
/// Whether spans are being logged (a profiling window is open).
pub fn profiling() -> bool {
    PROFILE.with(|p| p.get())
}

pub fn span(name: &str) -> Option<spacetimedb::log_stopwatch::LogStopwatch> {
    PROFILE.with(|p| p.get()).then(|| spacetimedb::log_stopwatch::LogStopwatch::new(name))
}

// ---- a module updated under a running instance (docs/LOOK.md §7, "The update panic") ------

thread_local! {
    /// A fingerprint of the database's list of tables (`st_table`) as this instance first saw it,
    /// at its first scheduled call (0: not yet), and whether it has said it was replaced.
    static SCHEMA: std::cell::Cell<(u64, bool)> = const { std::cell::Cell::new((0, false)) };
}

/// Whether the database's tables have changed under this module instance since its first
/// scheduled call: a module update with a schema change was published while this instance (the
/// old module's) still runs. SpacetimeDB 2.14.1 lets the outgoing module fire one more scheduled
/// reducer after the update has committed, and the bindings keep each table's and index's id in
/// a `static` resolved once per instance, so a table the update rewrote (a column appended: a new
/// table id and new index ids) makes that call's first lookup panic with "No such index". A
/// scheduled reducer that sees this returns at once, touching no table; the new module's own
/// instances (whose first call takes the fingerprint afresh) carry on. One scan of `st_table`
/// (about 150 short rows) through the host's uncached calls.
pub fn schema_moved(reducer: &str) -> bool {
    let Ok(st_table) = spacetimedb::sys::table_id_from_name("st_table") else { return false };
    let Ok(mut rows) = spacetimedb::sys::datastore_table_scan_bsatn(st_table) else { return false };
    let mut buf = Vec::with_capacity(16 * 1024);
    while !rows.is_exhausted() {
        rows.read(&mut buf);
    }
    // FNV-1a over the rows' bytes (never 0, so 0 means "not yet taken").
    let h = buf.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3)) | 1;
    SCHEMA.with(|s| {
        let (seen, told) = s.get();
        if seen == 0 {
            s.set((h, false));
            return false;
        }
        if seen == h {
            return false;
        }
        if !told {
            log::warn!("{reducer}: the database's tables changed under this module instance (a module update was published); this call does nothing, and the new module carries on");
            s.set((seen, true));
        }
        true
    })
}

thread_local! {
    /// The transaction whose `now` was last asked for: its stamp, its `now`, a sequence number
    /// unique to it (the key of caches valid within one transaction), and the latest `now` any
    /// transaction has used.
    static TX: std::cell::Cell<(i64, u64, u64, u64)> = const { std::cell::Cell::new((0, 0, 0, 0)) };
}

/// The transaction's time in ms, never earlier than a time an earlier transaction already used.
///
/// A client's reducer is stamped when the host receives it, before the database's queue
/// (2.14.1 `module_host.rs` `call_reducer_params`), so a call that waited behind a tick runs
/// with a time older than the tick's. Its writes would then begin in the past: `motion::anchor`
/// restamps a body's segment earlier than where the tick left it (the body jumps ahead by its
/// speed times the wait), and readiness and the input bucket are judged at a time already
/// passed. The world has moved on to the tick's time, so a late call acts at that time.
pub fn now_ms(ctx: &ReducerContext) -> u64 {
    let received = (ctx.timestamp.to_micros_since_unix_epoch() / 1000) as u64;
    let st = stamp(ctx);
    TX.with(|t| {
        let (s, now, seq, latest) = t.get();
        if s == st {
            return now;
        }
        let now = received.max(latest);
        t.set((st, now, seq + 1, now));
        now
    })
}

/// The tick's time under the `det_clock` law (crate::det): the last tick's time plus 1/60 s, set
/// as this transaction's time, so every `now_ms` in it gives the same.
pub fn det_now_ms(ctx: &ReducerContext) -> u64 {
    let k = clock(ctx);
    let last = if k.last_ms == 0 { crate::det::completed_ms(&world(ctx), &k) } else { k.last_ms };
    let now = crate::det::next_ms(last, k.tick);
    set_det_ms(ctx, now);
    now
}

pub(crate) fn set_det_ms(ctx: &ReducerContext, now: u64) {
    let st = stamp(ctx);
    TX.with(|t| {
        let (_, _, seq, _) = t.get();
        t.set((st, now, seq + 1, now));
    });
}

/// The current transaction's time as `now_ms` last gave it (0 before any): for stamps taken
/// where no context is at hand (`frame`'s change marks, profiling only).
pub fn tx_now() -> u64 {
    TX.with(|t| t.get().1)
}

/// A number unique to the current transaction (after its first `now_ms`): the key of module
/// caches valid within one transaction, which `now` alone no longer distinguishes.
pub fn tx_seq() -> u64 {
    TX.with(|t| t.get().2)
}

/// The transaction's timestamp in microseconds: the key of caches that are valid only
/// within one reducer call (a later call, or one rolled back, has another timestamp).
pub(crate) fn stamp(ctx: &ReducerContext) -> i64 {
    ctx.timestamp.to_micros_since_unix_epoch()
}

thread_local! {
    /// The world row, read once per transaction (it changes only through admin reducers,
    /// which call `invalidate_world`).
    static WORLD: RefCell<Option<(i64, World)>> = const { RefCell::new(None) };
    /// The world's law revision (`law_revision`), read once per transaction.
    static LAW_REV: std::cell::Cell<Option<(i64, u32)>> = const { std::cell::Cell::new(None) };
    /// The installed script revision, read once per transaction.
    static SCRIPTS_REV: std::cell::Cell<Option<(i64, u32)>> = const { std::cell::Cell::new(None) };
    /// Work counters for the `stats` row, added to the clock row once per tick instead of
    /// rewriting it for every evaluation and experience.
    static COUNTS: std::cell::Cell<Counts> = const { std::cell::Cell::new(Counts::ZERO) };
}

pub fn world(ctx: &ReducerContext) -> World {
    let t = stamp(ctx);
    if let Some(w) = WORLD.with(|c| c.borrow().as_ref().filter(|(s, _)| *s == t).map(|(_, w)| w.clone())) {
        return w;
    }
    let w = ctx.db.world().id().find(0).expect("world initialized");
    WORLD.with(|c| *c.borrow_mut() = Some((t, w.clone())));
    // A floor module's seed lives in a row; this instance takes it before anything reads it.
    crate::seed::load(ctx);
    w
}

/// Call after writing the world row.
pub fn invalidate_world() {
    WORLD.with(|c| *c.borrow_mut() = None);
}

pub fn clock(ctx: &ReducerContext) -> Clock {
    ctx.db.clock().id().find(0).expect("clock initialized")
}

/// Revision of the installed skill script (cached for the transaction).
pub fn scripts_rev(ctx: &ReducerContext) -> u32 {
    let t = stamp(ctx);
    if let Some((_, rev)) = SCRIPTS_REV.with(|c| c.get()).filter(|(s, _)| *s == t) {
        return rev;
    }
    let rev = clock(ctx).scripts_rev;
    SCRIPTS_REV.with(|c| c.set(Some((t, rev))));
    rev
}

/// Call after writing the clock's `scripts_rev`. The compiled scripts and laws go too: they are
/// kept by revision, and a transaction that wrote a revision and then failed leaves its
/// compilation in module memory under a number the next install takes again (docs/PERCEPTION.md,
/// "Module memory and rollback").
pub fn invalidate_scripts_rev() {
    SCRIPTS_REV.with(|c| c.set(None));
    SCRIPTS.with(|s| *s.borrow_mut() = None);
    invalidate_law_rev();
}

/// The world's law revision (`law_revision`), read once per transaction. A world without the
/// row has its `world_law` rows copied into `law_override` first, once (the first transaction
/// on a module with the table that reads the laws: the tick, within a frame of an update).
pub fn law_rev(ctx: &ReducerContext) -> u32 {
    let t = stamp(ctx);
    if let Some((_, rev)) = LAW_REV.with(|c| c.get()).filter(|(s, _)| *s == t) {
        return rev;
    }
    let rev = match ctx.db.law_revision().id().find(0) {
        Some(r) => r.revision,
        None => migrate_world_laws(ctx),
    };
    LAW_REV.with(|c| c.set(Some((t, rev))));
    rev
}

/// Copy a world's `world_law` rows (before `law_override`) into `law_override`, once.
fn migrate_world_laws(ctx: &ReducerContext) -> u32 {
    let mut n = 0;
    for w in ctx.db.world_law().iter().collect::<Vec<_>>() {
        if ctx.db.law_override().name().find(&w.name).is_none() {
            ctx.db.law_override().insert(LawOverride { name: w.name, value: w.value, revision: 1 });
            n += 1;
        }
    }
    ctx.db.law_revision().insert(LawRevision { id: 0, revision: 1 });
    if n > 0 {
        log::info!("law_override: {n} world laws copied from world_law (law revision 1)");
    }
    1
}

/// The world's own law values (`law_override`), by name.
pub fn overrides(ctx: &ReducerContext) -> Vec<(String, serde_json::Value)> {
    let rows: Vec<LawOverride> = ctx.db.law_override().iter().collect();
    living_rules::script::overrides_of(rows.iter().map(|r| (r.name.as_str(), r.value.as_str())))
}

/// Write a world's own value of a law (`law_override`, JSON) with the next law revision, which
/// it returns; the laws in force follow at their next read (`scripts`, `laws`).
pub fn set_law_override(ctx: &ReducerContext, name: &str, value: &str) -> u32 {
    let rev = law_rev(ctx) + 1;
    let row = LawOverride { name: name.to_string(), value: value.to_string(), revision: rev };
    if ctx.db.law_override().name().find(&row.name).is_some() {
        ctx.db.law_override().name().update(row);
    } else {
        ctx.db.law_override().insert(row);
    }
    ctx.db.law_revision().id().update(LawRevision { id: 0, revision: rev });
    invalidate_law_rev();
    rev
}

/// A new law revision with no value changed: what is kept in memory by the law revision is
/// computed again (the cover geometry's last step: the cover in force changed).
pub fn bump_law_rev(ctx: &ReducerContext) -> u32 {
    let rev = law_rev(ctx) + 1;
    ctx.db.law_revision().id().update(LawRevision { id: 0, revision: rev });
    invalidate_law_rev();
    rev
}

/// Call after writing `law_override`: the laws in force are laid over again at their next read.
/// Whatever module memory holds by a law revision goes too, since a transaction that wrote one
/// and then failed leaves it under a number the next write takes again (docs/LAW_OVERRIDE.md).
pub fn invalidate_law_rev() {
    LAW_REV.with(|c| c.set(None));
    LAWS.with(|l| l.set(None));
    SCRIPTS.with(|s| {
        if let Some(e) = s.borrow_mut().as_mut() {
            e.1 = None;
        }
    });
    COVER_FOR.with(|c| c.set(None));
    SENSES_PLAN.with(|c| *c.borrow_mut() = (u32::MAX, u32::MAX, SensesPlan::General));
    SENSES_BASE.with(|b| b.borrow_mut().clear());
    crate::perception::invalidate_regards();
}

/// Cross-tick module-memory caches verified when `laws.regard_cache_check` is on.
#[derive(Clone, Copy)]
pub(crate) enum CacheKind {
    MemberComm = 0,
    Acquaintances = 1,
    Coparents = 2,
    Techniques = 3,
    Reveals = 4,
    Regards = 5,
    ExpIds = 6,
    Senses = 7,
    CharBrief = 8,
    SleepingActs = 9,
    Humans = 10,
}

const CACHE_KINDS: usize = 11;

thread_local! {
    /// Per-cache `(checked, differed)` counts since the last `report_tick_caches`.
    static CACHE_CHECK_COUNTS: std::cell::Cell<[(u64, u64); CACHE_KINDS]> = const { std::cell::Cell::new([(0, 0); CACHE_KINDS]) };
}

pub(crate) fn note_cache_check(kind: CacheKind, ok: bool) {
    CACHE_CHECK_COUNTS.with(|c| {
        let mut arr = c.get();
        let slot = &mut arr[kind as usize];
        slot.0 += 1;
        if !ok {
            slot.1 += 1;
        }
        c.set(arr);
    });
}

/// One log line a second while `regard_cache_check` holds: per-cache `checked/differed` counts.
pub fn report_tick_caches(ctx: &ReducerContext) {
    if !laws(ctx).regard_cache_check {
        return;
    }
    let arr = CACHE_CHECK_COUNTS.with(|c| c.replace([(0, 0); CACHE_KINDS]));
    if arr.iter().any(|(checked, _)| *checked > 0) {
        log::info!(
            "tick cache check: member_comm={}/{} acquaintances={}/{} coparents={}/{} techniques={}/{} reveals={}/{} regards={}/{} exp_ids={}/{} senses={}/{} char_brief={}/{} sleeping_acts={}/{} humans={}/{}",
            arr[0].0, arr[0].1,
            arr[1].0, arr[1].1,
            arr[2].0, arr[2].1,
            arr[3].0, arr[3].1,
            arr[4].0, arr[4].1,
            arr[5].0, arr[5].1,
            arr[6].0, arr[6].1,
            arr[7].0, arr[7].1,
            arr[8].0, arr[8].1,
            arr[9].0, arr[9].1,
            arr[10].0, arr[10].1,
        );
    }
}

#[derive(Clone, Copy, Default)]
pub struct Counts {
    pub evals: u64,
    pub motions: u64,
    pub completions: u64,
    pub percepts: u64,
    pub deliberations: u64,
    pub hits: u64,
    pub dodged: u64,
    pub blocked: u64,
    pub missed: u64,
}

impl Counts {
    const ZERO: Counts = Counts { evals: 0, motions: 0, completions: 0, percepts: 0, deliberations: 0, hits: 0, dodged: 0, blocked: 0, missed: 0 };
}

/// Count work for the stats row (flushed into the clock by `flush_counts`).
pub fn count(f: impl FnOnce(&mut Counts)) {
    COUNTS.with(|c| {
        let mut v = c.get();
        f(&mut v);
        c.set(v);
    });
}

/// Add pending counters to a clock row about to be written; false if there were none.
/// (Counts from a reducer call that later failed are kept: they are diagnostics.)
pub fn flush_counts(k: &mut Clock) -> bool {
    let c = COUNTS.with(|c| c.replace(Counts::ZERO));
    let any = c.evals | c.motions | c.completions | c.percepts | c.deliberations | c.hits | c.dodged | c.blocked | c.missed != 0;
    k.evals += c.evals;
    k.motions += c.motions;
    k.completions += c.completions;
    k.percepts += c.percepts;
    k.deliberations += c.deliberations;
    k.hits += c.hits;
    k.dodged += c.dodged;
    k.blocked += c.blocked;
    k.missed += c.missed;
    any
}

/// Who controls a seeded or newborn character that has no player: the admin's minds, which
/// deliberate and receive experiences. Every person has a mind; animals' are cheap (the mind
/// service's species routes) and asked only near people.
pub fn mind_controller(ctx: &ReducerContext) -> (spacetimedb::Identity, bool) {
    (world(ctx).admin, true)
}

/// Lives on its behaviour graph alone, with no mind to read its experiences: only the
/// benchmark crowds the admin spawns for load (`spawn_battle`, `spawn_skirmish`,
/// `spawn_crowd` with `minded` false). Seeded and newborn characters always have a mind.
pub fn instinct_only(ctx: &ReducerContext, c: &Character) -> bool {
    !c.ai && c.controller == ctx.database_identity()
}

thread_local! {
    /// Chunks whose tiles a transaction patched in the cached map, with its timestamp. A later
    /// transaction reloads just those rows (the patching one may have rolled back) instead of
    /// rebuilding the whole map: on a 2048 m world that is 16,384 rows and 4 MiB.
    static MAP_PATCHED: RefCell<(i64, Vec<u32>)> = const { RefCell::new((0, Vec::new())) };
    /// Timestamp of the last transaction that opened or shut a gate (0 = none pending).
    static GATES_CHANGED: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

/// Closed gates block like walls.
fn gate_blocks(ctx: &ReducerContext, w: u32, h: u32) -> std::collections::HashSet<u32> {
    ctx.db
        .gate()
        .iter()
        .filter(|g| !g.open && g.x >= 0 && g.y >= 0 && (g.x as u32) < w && (g.y as u32) < h)
        .map(|g| g.y as u32 * w + g.x as u32)
        .collect()
}

/// The cover policy in force, as the cover mask is compiled under it and `cover_law` publishes it.
pub fn cover_law_of(l: &living_rules::script::Laws) -> CoverLaw {
    CoverLaw { id: 0, cover_sight_on: l.cover_sight_on,
        cover_eye_height_m: l.cover_eye_height_m, cover_brush_on: l.cover_brush_on,
        cover_brush_min_fill: l.cover_brush_min_fill, cover_cliff_step_m: l.cover_cliff_step_m }
}

/// The cover in force: the laws' cover policy, with cover sight on only once the land's cover
/// geometry is complete (`geometry::ready`; a world switched on later derives it in steps).
pub fn cover_in_force(ctx: &ReducerContext, l: &living_rules::script::Laws) -> CoverLaw {
    let mut row = cover_law_of(l);
    row.cover_sight_on = row.cover_sight_on && crate::geometry::ready(ctx);
    row
}

/// Publish the cover policy in force (`cover_law`, one row; [`cover_in_force`]). The cached
/// map's cover mask follows by itself (`map`, `COVER_FOR`): the terrain is kept.
pub fn publish_cover_law(ctx: &ReducerContext, l: living_rules::script::Laws) {
    let row = cover_in_force(ctx, &l);
    match ctx.db.cover_law().id().find(0) {
        None => { ctx.db.cover_law().insert(row); }
        Some(old) if old != row => { ctx.db.cover_law().id().update(row); }
        Some(_) => {}
    }
}

thread_local! {
    /// The revisions (script, law) the cached map's cover mask was last checked at: a new
    /// revision (or none, after a law write) compares the policy in force with `COVER_BUILT`.
    static COVER_FOR: std::cell::Cell<Option<(u32, u32)>> = const { std::cell::Cell::new(None) };
    /// The policy the cached map's cover mask was compiled under (a fact about the mask in
    /// memory, whatever revision is committed): only a different policy compiles it again,
    /// with the terrain and gates kept.
    static COVER_BUILT: std::cell::Cell<Option<CoverLaw>> = const { std::cell::Cell::new(None) };
}

thread_local! {
    /// The land's cover geometry as one ground array and its candidates, read once from the
    /// complete `cover_ground` bands (or handed over by the derivation that sampled them): a
    /// cover policy change compiles the mask from it without reading every band again. The
    /// bands never change once complete, so it holds for the instance; world creation drops it.
    static COVER_GEOMETRY: RefCell<Option<(std::sync::Arc<[i16]>, std::sync::Arc<[u32]>)>> = const { RefCell::new(None) };
}

/// The derivation's last step hands over what it sampled (`geometry`): the same values as the
/// bands it kept.
pub fn keep_cover_geometry(ground: std::sync::Arc<[i16]>, candidates: std::sync::Arc<[u32]>) {
    COVER_GEOMETRY.with(|g| *g.borrow_mut() = Some((ground, candidates)));
}

fn cover_geometry(ctx: &ReducerContext, tiles: usize) -> (std::sync::Arc<[i16]>, std::sync::Arc<[u32]>) {
    if let Some(g) = COVER_GEOMETRY.with(|g| g.borrow().clone()).filter(|g| g.0.len() == tiles) {
        return g;
    }
    let _span = spacetimedb::log_stopwatch::LogStopwatch::new("map.cover_read");
    let mut bands: Vec<_> = ctx.db.cover_ground().iter().collect();
    bands.sort_unstable_by_key(|b| b.id);
    let mut ground = Vec::with_capacity(tiles);
    let mut candidates = Vec::new();
    for b in &bands {
        ground.extend_from_slice(&b.heights);
        candidates.extend_from_slice(&b.candidates);
    }
    let g: (std::sync::Arc<[i16]>, std::sync::Arc<[u32]>) = (ground.into(), candidates.into());
    COVER_GEOMETRY.with(|c| *c.borrow_mut() = Some(g.clone()));
    g
}

fn cover_mask(ctx: &ReducerContext, map: &Map) -> Option<std::sync::Arc<living_rules::cover::Mask>> {
    let law = laws(ctx);
    if !law.cover_sight_on { return None; }
    if !crate::geometry::ready(ctx) {
        // Not this land's yet (`geometry`): sight without cover until every band is kept.
        log::info!("cover: on, but this land's cover geometry is not complete; none until it is");
        return None;
    }
    let _span = spacetimedb::log_stopwatch::LogStopwatch::new("map.cover");
    let recipe = ctx.db.land_plan().id().find(0).and_then(|p| serde_json::from_str(&p.params).ok()).unwrap_or_default();
    let (ground, candidates) = cover_geometry(ctx, map.w as usize * map.h as usize);
    let mask = living_rules::cover::compile_candidates(map.w, map.h, candidates.iter().copied(), ground, &recipe, living_rules::cover::Policy {
        eye_height_m: law.cover_eye_height_m, brush_on: law.cover_brush_on,
        brush_min_fill: law.cover_brush_min_fill, cliff_step_m: law.cover_cliff_step_m,
    });
    let (m, g) = mask.geometry_bytes();
    log::info!("cover: {m} mask bytes, {g} ground bytes");
    Some(std::sync::Arc::new(mask))
}

pub fn map(ctx: &ReducerContext) -> Rc<Map> {
    MAP.with(|m| {
        let t = stamp(ctx);
        let mut cached = m.borrow_mut();
        if let Some(map) = cached.as_mut() {
            // Revalidate what earlier transactions changed (committed or rolled back alike).
            let reload = MAP_PATCHED.with(|p| {
                let mut p = p.borrow_mut();
                if p.0 != 0 && p.0 != t {
                    p.0 = 0;
                    std::mem::take(&mut p.1)
                } else {
                    Vec::new()
                }
            });
            if !reload.is_empty() {
                let mm = Rc::make_mut(map);
                for id in reload {
                    if let Some(row) = ctx.db.terrain_chunk().id().find(id) {
                        mm.put_chunk(id, &row.tiles);
                    }
                }
            }
            let g = GATES_CHANGED.with(|g| g.get());
            if g != 0 {
                let mm = Rc::make_mut(map);
                let blocked = gate_blocks(ctx, mm.w, mm.h);
                mm.set_blocked(blocked);
                if g != t {
                    GATES_CHANGED.with(|c| c.set(0));
                }
            }
            // The cover policy in force: the mask again only when it changed (a cover law's value).
            let revs = (scripts_rev(ctx), law_rev(ctx));
            if COVER_FOR.with(|c| c.get()) != Some(revs) {
                let policy = cover_in_force(ctx, &laws(ctx));
                if COVER_BUILT.with(|c| c.get()) != Some(policy) {
                    let mm = Rc::make_mut(map);
                    mm.cover = cover_mask(ctx, mm);
                    COVER_BUILT.with(|c| c.set(Some(policy)));
                }
                COVER_FOR.with(|c| c.set(Some(revs)));
            }
            return map.clone();
        }
        // The whole map, once per module instance (and after world creation): every chunk row.
        let _t = spacetimedb::log_stopwatch::LogStopwatch::new("map.rebuild");
        let w = world(ctx);
        let mut map = Map::from_chunks(w.width, w.height, ctx.db.terrain_chunk().iter().map(|c| (c.id, c.tiles)));
        map.set_blocked(gate_blocks(ctx, w.width, w.height));
        map.cover = cover_mask(ctx, &map);
        COVER_FOR.with(|c| c.set(Some((scripts_rev(ctx), law_rev(ctx)))));
        COVER_BUILT.with(|c| c.set(Some(cover_in_force(ctx, &laws(ctx)))));
        let map = Rc::new(map);
        *cached = Some(map.clone());
        map
    })
}

/// Drop the whole cached map (world creation; the next read rebuilds it from every chunk).
pub fn invalidate_map() {
    MAP.with(|m| *m.borrow_mut() = None);
    COVER_GEOMETRY.with(|g| *g.borrow_mut() = None);
    COVER_FOR.with(|c| c.set(None));
    COVER_BUILT.with(|c| c.set(None));
    MAP_PATCHED.with(|p| *p.borrow_mut() = (0, Vec::new()));
    GATES_CHANGED.with(|g| g.set(0));
}

/// Call after a gate opens or shuts: the cached map re-reads the gate rows (a handful), not the
/// terrain.
pub fn invalidate_gates(ctx: &ReducerContext) {
    GATES_CHANGED.with(|g| g.set(stamp(ctx)));
}

/// Change one terrain tile (a road laid, a wall built) and persist its chunk row.
pub fn set_tile(ctx: &ReducerContext, x: i32, y: i32, t: living_rules::map::Terrain) -> Result<(), String> {
    // Revalidate earlier transactions' patches first, so only this one's stay pending.
    let _ = map(ctx);
    let w = world(ctx);
    if x < 0 || y < 0 || x as u32 >= w.width || y as u32 >= w.height {
        return Err("outside the world".into());
    }
    let chunk = living_rules::map::chunk_of(x as f32, y as f32);
    let mut row = ctx.db.terrain_chunk().id().find(chunk).ok_or("no terrain there")?;
    let (lx, ly) = (x as u32 % living_rules::map::CHUNK, y as u32 % living_rules::map::CHUNK);
    let i = (ly * living_rules::map::CHUNK + lx) as usize;
    if i >= row.tiles.len() {
        return Err("no terrain there".into());
    }
    let before = row.tiles[i];
    row.tiles[i] = t as u8;
    ctx.db.terrain_chunk().id().update(row);
    if before != t as u8 {
        // Known ground: who saw this tile before keeps believing it was `before`.
        crate::known::record_edit(ctx, x, y, before, now_ms(ctx));
    }
    // Patch the cached map in place and remember the chunk, so a later transaction re-reads
    // that one row if this one rolls back.
    let st = stamp(ctx);
    MAP.with(|m| {
        if let Some(map) = m.borrow_mut().as_mut() {
            Rc::make_mut(map).set(x, y, t);
        }
    });
    MAP_PATCHED.with(|p| {
        let mut p = p.borrow_mut();
        if !p.1.contains(&chunk) {
            p.1.push(chunk);
        }
        p.0 = st;
    });
    Ok(())
}

/// World laws in force: the installed script's, with the world's own values over them (its
/// seed's `rules`, `set_world_law`: `law_override`), as the scripts lay them over (`scripts`).
/// Kept by the script and law revisions, so a transaction reads one snapshot throughout (a tick
/// sees a value edit at its start or not at all).
pub fn laws(ctx: &ReducerContext) -> living_rules::script::Laws {
    let rev = (scripts_rev(ctx), law_rev(ctx));
    if let Some(l) = LAWS.with(|l| l.get().filter(|(r, _)| *r == rev).map(|(_, l)| l)) {
        return l;
    }
    let l = scripts(ctx).laws();
    LAWS.with(|c| c.set(Some((rev, l))));
    l
}

thread_local! {
    static LAWS: std::cell::Cell<Option<((u32, u32), living_rules::script::Laws)>> = const { std::cell::Cell::new(None) };
}

/// The installed script, compiled once per script revision, with the world's own law values laid
/// over it (`law_override`). A new law revision on the same script lays the values over the
/// compiled script in place (`Scripts::apply_overrides`: value-only laws, no compile, no
/// validation); a new script revision compiles it again.
pub fn scripts(ctx: &ReducerContext) -> Rc<Scripts> {
    try_scripts(ctx).expect("installed skills script compiles with the world's laws")
}

/// [`scripts`], or why the world's law values cannot be laid over the installed script (a
/// value-only edit's derived check, `set_world_law` refuses it).
pub fn try_scripts(ctx: &ReducerContext) -> Result<Rc<Scripts>, String> {
    let rev = scripts_rev(ctx);
    let lrev = law_rev(ctx);
    let kept = SCRIPTS.with(|s| s.borrow_mut().take());
    if let Some((r, l, sc)) = kept {
        if r == rev && l == Some(lrev) {
            SCRIPTS.with(|s| *s.borrow_mut() = Some((r, l, sc.clone())));
            return Ok(sc);
        }
        if r == rev {
            // The same script; the world's values moved (a value-only edit, or one rolled back).
            let over = overrides(ctx);
            match sc.apply_overrides(&over) {
                Ok(a) => {
                    if !a.changed.is_empty() {
                        log::info!("laws in force: {:?} laid over the compiled script (law revision {lrev})", a.changed);
                    }
                    SCRIPTS.with(|s| *s.borrow_mut() = Some((r, Some(lrev), sc.clone())));
                    return Ok(sc);
                }
                // Left as it was (a law that is not value-only here, or a derived check that
                // refuses the value): compiled again with the values, which refuses them too.
                Err(e) => log::info!("laws in force: {e}; compiling the script with the world's values (law revision {lrev})"),
            }
        }
    }
    let src = ctx.db.script().name().find("skills".to_string()).map(|s| s.source).unwrap_or_default();
    // Laws written per game hour run on this world's day (its seed's `day_minutes`).
    let mut sc = Scripts::with_overrides(&src, world(ctx).day_ms, &overrides(ctx))?;
    crate::codes::apply(ctx, &mut sc);
    // Graph normalization and validation take the world's skills from its script.
    living_rules::catalog::set_skills(sc.skills().clone());
    let sc = Rc::new(sc);
    SCRIPTS.with(|s| *s.borrow_mut() = Some((rev, Some(lrev), sc.clone())));
    Ok(sc)
}

/// A validated graph with its routines inlined: preorder subtree sizes, and for each node
/// the routine it belongs to (for attributing outcomes).
pub struct Compiled {
    pub root: Node,
    pub sizes: Vec<u16>,
    pub routine_of: Vec<Option<u64>>,
}

fn sizes(root: &Node) -> Vec<u16> {
    fn go(n: &Node, out: &mut Vec<u16>) -> u16 {
        let me = out.len();
        out.push(1);
        let mut total = 1u16;
        match n {
            Node::First(c) | Node::Seq(c) => {
                for ch in &c.children {
                    total += go(ch, out);
                }
            }
            Node::If(i) => {
                total += go(&i.then, out);
                if let Some(e) = &i.otherwise {
                    total += go(e, out);
                }
            }
            Node::Desires(ds) => {
                for d in ds {
                    total += go(&d.body, out);
                }
            }
            _ => {}
        }
        out[me] = total;
        total
    }
    let mut out = Vec::new();
    go(root, &mut out);
    out
}

/// For each node in preorder, the routine whose inlined branch contains it.
fn owners(root: &Node, mine: &[Routine]) -> Vec<Option<u64>> {
    fn go(n: &Node, cur: Option<u64>, mine: &[Routine], out: &mut Vec<Option<u64>>) {
        let here = match n {
            Node::First(c) => c.label.as_deref().and_then(|l| l.strip_prefix("routine:")).and_then(|name| mine.iter().find(|r| same_routine(&r.name, name)).map(|r| r.id)).or(cur),
            _ => cur,
        };
        out.push(here);
        match n {
            Node::First(c) | Node::Seq(c) => c.children.iter().for_each(|ch| go(ch, here, mine, out)),
            Node::If(i) => {
                go(&i.then, here, mine, out);
                if let Some(e) = &i.otherwise {
                    go(e, here, mine, out);
                }
            }
            Node::Desires(ds) => ds.iter().for_each(|d| go(&d.body, here, mine, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    go(root, None, mine, &mut out);
    out
}

pub fn compiled(ctx: &ReducerContext, id: u32, revision: u32) -> Option<Rc<Compiled>> {
    if let Some(c) = GRAPHS.with(|g| g.borrow().get(&id).filter(|(r, _)| *r == revision).map(|(_, c)| c.clone())) {
        return Some(c);
    }
    let brain = ctx.db.brain().id().find(id)?;
    let graph = living_rules::graph::parse(&brain.graph).ok()?;
    // Inline the character's routines (only when the graph calls any).
    let (root, routine_of) = if living_rules::graph::preorder(&graph.root).iter().any(|n| matches!(n, Node::Routine(_))) {
        let mine: Vec<Routine> = ctx.db.routine().actor().filter(id).collect();
        let lookup = |name: &str| mine.iter().find(|r| same_routine(&r.name, name)).and_then(|r| living_rules::graph::parse(&r.graph).ok()).map(|g| g.root);
        let expanded = living_rules::graph::expand(&graph.root, &lookup);
        let root = living_rules::graph::validate_compiled(expanded).map(|g| g.root).unwrap_or(graph.root);
        let owners = owners(&root, &mine);
        (root, owners)
    } else {
        let n = living_rules::graph::preorder(&graph.root).len();
        (graph.root, vec![None; n])
    };
    let c = Rc::new(Compiled { sizes: sizes(&root), root, routine_of });
    GRAPHS.with(|g| g.borrow_mut().insert(id, (brain.revision, c.clone())));
    if brain.revision == revision {
        Some(c)
    } else {
        None
    }
}

// ---- time ----------------------------------------------------------------------

pub fn hour(w: &World, now: u64) -> f32 {
    living_rules::hour_of(now, w.epoch_ms, w.day_ms)
}

/// Whether it is night now: the script's `daylight` law below one half (read per game minute
/// and kept for the script revision, so this costs a lookup).
pub fn night(ctx: &ReducerContext, w: &World, now: u64) -> bool {
    scripts(ctx).is_night(hour(w, now))
}

/// How dark it is now, 0 (day) to 1 (night), in the steps laws see (`SkillCtx::dark`).
pub fn dark(ctx: &ReducerContext, w: &World, now: u64) -> f32 {
    scripts(ctx).dark(hour(w, now))
}

/// Draws in [0, 1) that depend only on a character and a purpose (splitmix64), so drawing a
/// person's own differences (rhythm, constitution) leaves the world's random stream alone.
pub fn hashed_draws(id: u32, salt: u64) -> impl FnMut() -> f32 {
    let mut x = (id as u64) ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    move || {
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// A rhythm row's hours (`living_rules::rhythm`).
pub fn hours_of(r: &Rhythm) -> living_rules::rhythm::Hours {
    living_rules::rhythm::Hours { rise_h: r.rise_h, bed_h: r.bed_h, evening_h: r.evening_h, work_from_h: r.work_from_h, work_to_h: r.work_to_h, nap_from_h: r.nap_from_h, nap_to_h: r.nap_to_h }
}

/// Where a body is in its own day at `hour`: its bedtime, its evening and its working hours. A
/// person's rhythm row says when it rises and goes to bed, how long its evening is, its working
/// hours and any second sleep (`living_rules::rhythm`); without one, bedtime is the world's
/// night, the evening 18:00 to 22:00 and working hours the rest of the day.
pub fn day_phase(ctx: &ReducerContext, id: u32, hour: f32) -> living_rules::rhythm::Phase {
    match ctx.db.rhythm().id().find(id) {
        Some(r) => hours_of(&r).phase(hour),
        None => {
            let (bedtime, evening) = (scripts(ctx).is_night(hour), (18.0..22.0).contains(&hour));
            living_rules::rhythm::Phase { bedtime, evening, work: !bedtime && !evening }
        }
    }
}

/// A species' life table as `species.json` gives it.
pub fn species_life(kind: &str) -> living_rules::life::Life {
    species(kind).map(|s| s.life).unwrap_or_default()
}

/// A species' life table (lifespan and stages) under the world's rules: its species data, as a
/// world's `life_years` law changes it (docs/CULLET_RULES.md); without the law, the data.
pub fn life_of(ctx: &ReducerContext, kind: &str) -> living_rules::life::Life {
    scripts(ctx).life(kind, species_life(kind))
}

/// The world's time for lives: days per year and pace.
pub fn pace(w: &World) -> living_rules::life::Pace {
    living_rules::life::Pace { year_days: w.year_days.max(1) as f32, pace: w.life_pace }
}

/// Life stage of a character now, at the world's pace.
pub fn stage_of(ctx: &ReducerContext, c: &Character, w: &World, now: u64) -> living_rules::life::Stage {
    life_of(ctx, &c.kind).stage(age_days(c, w, now), pace(w))
}

/// A life stage's name from its code (`stage_code`).
pub fn stage_name(code: u8) -> &'static str {
    match code {
        0 => "infant",
        1 => "child",
        3 => "elder",
        _ => "adult",
    }
}

pub fn stage_code(s: living_rules::life::Stage) -> u8 {
    match s {
        living_rules::life::Stage::Infant => 0,
        living_rules::life::Stage::Child => 1,
        living_rules::life::Stage::Adult => 2,
        living_rules::life::Stage::Elder => 3,
    }
}

pub fn age_days(c: &Character, w: &World, now: u64) -> f32 {
    c.birth_age_days + now.saturating_sub(c.born_ms) as f32 / w.day_ms.max(1) as f32
}

/// The farthest anyone sees now (the `senses` law's reach by day or by night): onlookers are
/// gathered within it before each one's own sight is tested.
pub fn widest_sight(ctx: &ReducerContext, w: &World, now: u64) -> f32 {
    let sc = scripts(ctx);
    sc.reach().seen(dark(ctx, w, now)).max(sc.gaze_reach())
}

/// The farthest anyone hears.
pub fn widest_hearing(ctx: &ReducerContext) -> f32 {
    scripts(ctx).reach().hearing
}

// ---- bodies ---------------------------------------------------------------------

/// Where a body is at `now`: along its segment (straight or an arc) until `next_ms`.
pub fn pos(b: &Body, now: u64) -> (f32, f32) {
    if b.vx == 0.0 && b.vy == 0.0 {
        return (b.x, b.y);
    }
    let t = now.min(b.next_ms).saturating_sub(b.t_ms) as f32 / 1000.0;
    if b.turn == 0.0 || b.turn_s <= 0.0 {
        return (b.x + b.vx * t, b.y + b.vy * t);
    }
    let (x, y, _) = living_rules::steer::pose(b.x, b.y, b.heading, (b.vx * b.vx + b.vy * b.vy).sqrt(), b.turn, b.turn_s, t);
    (x, y)
}

/// Which way a body travels at `now` (`body.heading` along its segment: a turn under way,
/// standing or walking; `steer::pose`): where its legs go. Steering, separation and the pose
/// read it. Where the body looks is [`facing_at`].
pub fn heading_at(b: &Body, now: u64) -> f32 {
    if b.turn == 0.0 || b.turn_s <= 0.0 {
        return b.heading;
    }
    let t = now.min(b.next_ms).saturating_sub(b.t_ms) as f32 / 1000.0;
    living_rules::steer::wrap(b.heading + b.turn * t.min(b.turn_s))
}

/// Which way a body faces at `now`: its travel heading plus its facing offset
/// (`body.face_*`, `steer::facing`), the one facing that facing sight (`fov_on`), what is heard
/// from which side, "you face", a guard's default and an aim at the facing read. A held look
/// (`human_face`) turns it; with none it is the heading. Clients evaluate it the same way.
pub fn facing_at(b: &Body, now: u64) -> f32 {
    let t = now.min(b.next_ms).saturating_sub(b.t_ms) as f32 / 1000.0;
    living_rules::steer::facing(heading_at(b, now), b.face_off, b.face_turn, b.face_turn_s, t)
}

pub fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// The scene's compass word (one source with the mind's place lists: `living_rules::bearing`).
pub use living_rules::bearing::direction;

// ---- needs ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct Needs {
    pub hp: f32,
    pub hunger: f32,
    pub energy: f32,
}

pub fn needs(v: &Vitals, now: u64) -> Needs {
    let m = now.saturating_sub(v.at_ms) as f32 / 60_000.0;
    Needs {
        hp: (v.hp + v.hp_rate * m).clamp(0.0, v.max_hp),
        hunger: (v.hunger + v.hunger_rate * m).clamp(0.0, 100.0),
        energy: (v.energy + v.energy_rate * m).clamp(0.0, 100.0),
    }
}

/// Re-anchor needs and the short pools at `now` (breath a drain took since the last anchor
/// tires the body; `crate::breath::settle`).
pub fn settle(ctx: &ReducerContext, v: &mut Vitals, now: u64) {
    let n = needs(v, now);
    let p = pools_of(ctx, v.id, now);
    v.hp = n.hp;
    v.hunger = n.hunger;
    v.energy = crate::breath::settle(v, &p, n.energy, now);
    v.at_ms = now;
}

// ---- inventory ------------------------------------------------------------------

/// Rollback-safe cache of `inv_count(owner, item)` keyed by item then owner (`BTreeMap`: no
/// `RandomState`, see `CHUNK_FEW`). Entries loaded in a transaction that wrote to inventory are
/// tagged with its timestamp so a rollback never leaks uncommitted counts; clean reads are
/// tagged `0` and stand until that `(owner, item)` (or `owner`) is invalidated.
struct InvCountCache {
    rows: std::collections::BTreeMap<String, std::collections::BTreeMap<u64, (u32, i64)>>,
    wrote: i64,
    entries: usize,
}

impl InvCountCache {
    const fn new() -> Self {
        Self { rows: std::collections::BTreeMap::new(), wrote: 0, entries: 0 }
    }

    fn get(&self, t: i64, owner: u64, item: &str) -> Option<u32> {
        self.rows
            .get(item)
            .and_then(|m| m.get(&owner))
            .filter(|&&(_, tag)| tag == 0 || tag == t)
            .map(|&(v, _)| v)
    }

    fn insert(&mut self, t: i64, owner: u64, item: &str, v: u32) {
        if self.entries >= 16_384 {
            self.rows.clear();
            self.entries = 0;
        }
        let tag = if self.wrote == t { t } else { 0 };
        let map = if let Some(m) = self.rows.get_mut(item) {
            m
        } else {
            self.rows.entry(item.to_string()).or_default()
        };
        if map.insert(owner, (v, tag)).is_none() {
            self.entries += 1;
        }
    }

    fn invalidate_item(&mut self, t: i64, owner: u64, item: &str) {
        self.wrote = t;
        if let Some(m) = self.rows.get_mut(item) {
            if m.remove(&owner).is_some() {
                self.entries -= 1;
            }
        }
    }

    fn invalidate_owner(&mut self, t: i64, owner: u64) {
        self.wrote = t;
        for m in self.rows.values_mut() {
            if m.remove(&owner).is_some() {
                self.entries -= 1;
            }
        }
    }
}

thread_local! {
    static INV_COUNT: RefCell<InvCountCache> = const { RefCell::new(InvCountCache::new()) };
}

/// Call before updating or deleting one `(owner, item)` row in `inventory`.
pub fn invalidate_inv_item(ctx: &ReducerContext, owner: u64, item: &str) {
    let t = stamp(ctx);
    INV_COUNT.with(|c| c.borrow_mut().invalidate_item(t, owner, item));
}

/// Call before deleting an owner's rows from `inventory`.
pub fn invalidate_inv_owner(ctx: &ReducerContext, owner: u64) {
    let t = stamp(ctx);
    INV_COUNT.with(|c| c.borrow_mut().invalidate_owner(t, owner));
}

pub fn inv_list(ctx: &ReducerContext, owner: u64) -> Vec<(String, u32)> {
    let mut v: Vec<(String, u32)> = ctx.db.inventory().owner().filter(owner).filter(|r| r.qty > 0).map(|r| (r.item, r.qty)).collect();
    v.sort();
    v
}

fn inv_count_at(ctx: &ReducerContext, t: i64, owner: u64, item: &str) -> u32 {
    if let Some(v) = INV_COUNT.with(|c| c.borrow().get(t, owner, item)) {
        return v;
    }
    let v: u32 = ctx.db.inventory().by_owner_item().filter((owner, item)).map(|r| r.qty).sum();
    INV_COUNT.with(|c| c.borrow_mut().insert(t, owner, item, v));
    v
}

pub fn inv_count(ctx: &ReducerContext, owner: u64, item: &str) -> u32 {
    inv_count_at(ctx, stamp(ctx), owner, item)
}

pub fn inv_add(ctx: &ReducerContext, owner: u64, item: &str, qty: u32) {
    if qty == 0 {
        return;
    }
    invalidate_inv_item(ctx, owner, item);
    if let Some(mut r) = ctx.db.inventory().by_owner_item().filter((owner, item)).next() {
        r.qty += qty;
        ctx.db.inventory().id().update(r);
    } else {
        ctx.db.inventory().insert(Inventory { id: 0, owner, item: item.to_string(), qty });
    }
}

pub fn inv_remove(ctx: &ReducerContext, owner: u64, item: &str, qty: u32) -> Result<(), String> {
    let Some(mut r) = ctx.db.inventory().by_owner_item().filter((owner, item)).next() else {
        return Err(format!("no {item}"));
    };
    if r.qty < qty {
        return Err(format!("only {} {item}", r.qty));
    }
    invalidate_inv_item(ctx, owner, item);
    r.qty -= qty;
    if r.qty == 0 {
        ctx.db.inventory().id().delete(r.id);
    } else {
        ctx.db.inventory().id().update(r);
    }
    Ok(())
}

/// What an item feeds, by the rules' `nutrition(item)`: food is whatever has nutrition.
pub fn nutrition(sc: &living_rules::script::Scripts, item: &str) -> f64 {
    sc.num_of("nutrition", item, 0.0)
}

/// The most nourishing food held (cooked food feeds most in the rules), by name on a tie.
pub fn best_food(ctx: &ReducerContext, owner: u64) -> Option<String> {
    let sc = scripts(ctx);
    inv_list(ctx, owner)
        .into_iter()
        .map(|(i, _)| (nutrition(&sc, &i), i))
        .filter(|(n, _)| *n > 0.0)
        .max_by(|a, b| a.0.total_cmp(&b.0).then_with(|| b.1.cmp(&a.1)))
        .map(|(_, i)| i)
}

pub fn food_count(ctx: &ReducerContext, owner: u64) -> u32 {
    let sc = scripts(ctx);
    inv_list(ctx, owner).into_iter().filter(|(i, _)| nutrition(&sc, i) > 0.0).map(|(_, q)| q).sum()
}

// ---- resources ----------------------------------------------------------------

/// A chunk's pasture: grazing per grassy tile it holds (`pasture_per_tile`) and its regrowth per
/// minute of growing time (`pasture_regen`), both world laws.
fn pasture_row(ctx: &ReducerContext, chunk: u32, now: u64) -> Pasture {
    if let Some(p) = ctx.db.pasture().chunk().find(chunk) {
        return p;
    }
    let map = map(ctx);
    let (cx, cy) = living_rules::map::chunk_xy(chunk);
    let n = living_rules::map::CHUNK as i32;
    let mut tiles = 0u32;
    for y in 0..n {
        for x in 0..n {
            if matches!(map.get(cx as i32 * n + x, cy as i32 * n + y), living_rules::map::Terrain::Grass | living_rules::map::Terrain::Forest) {
                tiles += 1;
            }
        }
    }
    let max = tiles as f32 * laws(ctx).pasture_per_tile;
    Pasture { chunk, amount: max, max, regen: tiles as f32 * laws(ctx).pasture_regen, at_ms: now }
}

/// Grazing left in a chunk now.
pub fn pasture_now(ctx: &ReducerContext, chunk: u32, now: u64) -> f32 {
    let p = pasture_row(ctx, chunk, now);
    let (epoch, day, year) = calendar(ctx);
    // Regrowth follows the current rules (the row keeps the chunk's grassy tiles as its max).
    let regen = p.max / laws(ctx).pasture_per_tile.max(1e-6) * laws(ctx).pasture_regen;
    (p.amount + regen * living_rules::growing_ms(p.at_ms, now, epoch, day, year) as f32 / 60_000.0).min(p.max)
}

/// One grazing eaten from a chunk.
pub fn graze_pasture(ctx: &ReducerContext, chunk: u32, now: u64) {
    let amount = (pasture_now(ctx, chunk, now) - 1.0).max(0.0);
    let mut p = pasture_row(ctx, chunk, now);
    p.amount = amount;
    p.at_ms = now;
    if ctx.db.pasture().chunk().find(chunk).is_some() {
        ctx.db.pasture().chunk().update(p);
    } else {
        ctx.db.pasture().insert(p);
    }
}

/// The node whose stock a resource node draws on: its pool's (a fishing ground's spots share
/// one limit), or itself.
pub fn stock_of(ctx: &ReducerContext, r: &ResourceNode) -> ResourceNode {
    if r.pool == 0 || r.pool == r.id {
        return r.clone();
    }
    ctx.db.resource_node().id().find(r.pool).unwrap_or_else(|| r.clone())
}

/// A node's amount now: what it held at `at_ms` and its regrowth since, at its kind's share of
/// the rate in each season (`regrow_by_season`; none: full, and none in winter, as before).
pub fn amount_now(ctx: &ReducerContext, r: &ResourceNode, now: u64) -> f32 {
    let (epoch, day, year) = calendar(ctx);
    let by = scripts(ctx).regrow_seasons(&r.kind);
    (r.amount + r.regen * living_rules::regrowth_ms(r.at_ms, now, epoch, day, year, &by) / 60_000.0).min(r.max)
}

thread_local! {
    static CALENDAR: std::cell::Cell<Option<(u64, u64, u64)>> = const { std::cell::Cell::new(None) };
}

/// The world's epoch, day length and days per year (cached; cleared when the world row changes).
pub fn calendar(ctx: &ReducerContext) -> (u64, u64, u64) {
    CALENDAR.with(|c| {
        if let Some(v) = c.get() {
            return v;
        }
        let w = world(ctx);
        let v = (w.epoch_ms, w.day_ms, w.year_days.max(4) as u64);
        c.set(Some(v));
        v
    })
}

pub fn epoch_day(ctx: &ReducerContext) -> (u64, u64) {
    let (e, d, _) = calendar(ctx);
    (e, d)
}

pub fn invalidate_calendar() {
    CALENDAR.with(|c| c.set(None));
}

pub fn season(ctx: &ReducerContext, now: u64) -> &'static str {
    let (epoch, day, year) = calendar(ctx);
    living_rules::SEASONS[living_rules::season_of(now, epoch, day, year)]
}

/// How far a creature sees now (the `senses` law: day, night, a torch, whatever the world's
/// rules say).
pub fn sight_for(ctx: &ReducerContext, id: u32, w: &World, now: u64) -> f32 {
    senses_of(ctx, id, w, now).sight
}

/// How far a creature hears now.
pub fn hearing_for(ctx: &ReducerContext, id: u32, w: &World, now: u64) -> f32 {
    senses_of(ctx, id, w, now).hearing
}

/// A creature's answers from the laws asked per creature on the hot path, for one moment.
#[derive(Clone, Copy, Default)]
struct Hot {
    senses: Option<living_rules::script::Senses>,
    moves: Option<living_rules::script::Moves>,
    pools: Option<living_rules::pools::Pools>,
    glow: Option<f32>,
}

thread_local! {
    /// The hot laws' answers by creature for one moment (`now`): every look and step in a tick
    /// asks the same few creatures again. Keyed by transaction, moment and scripts revision.
    static HOT: RefCell<((i64, u64, u32, u32), HashMap<u32, Hot>)> = RefCell::new(((0, 0, 0, 0), HashMap::new()));
}

/// A hot law's answer for creature `id` now: kept for this moment here, else the law over the
/// few facts it reads (gathered by its plan), kept per state by the scripts.
fn hot<T: Copy>(ctx: &ReducerContext, id: u32, w: &World, now: u64, law: &str, slot: fn(&mut Hot) -> &mut Option<T>, ask: impl FnOnce(&Scripts, &living_rules::script::SkillCtx) -> T) -> T {
    let key = (stamp(ctx), now, scripts_rev(ctx), law_rev(ctx));
    if let Some(v) = HOT.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != key {
            return None;
        }
        c.1.get_mut(&id).and_then(|h| *slot(h))
    }) {
        return v;
    }
    let sc = scripts(ctx);
    let senses = law == "senses";
    let f = if senses { sc.senses_function() } else { law };
    let mut c = crate::act::law_ctx(ctx, id, w, now, &sc.law_plan(f));
    if senses && sc.gaze_enabled() {
        c.gaze_band = crate::attention::band(ctx, id);
    }
    let v = ask(&sc, &c);
    HOT.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != key {
            *c = (key, HashMap::new());
        }
        *slot(c.1.entry(id).or_default()) = Some(v);
    });
    v
}

/// Drop the current answer after a same-transaction attention change.
pub fn invalidate_senses(id: u32) {
    HOT.with(|c| {
        if let Some(h) = c.borrow_mut().1.get_mut(&id) {
            h.senses = None;
        }
    });
}

#[derive(Clone)]
enum SensesPlan {
    Simple { inv_keys: Rc<[String]>, gaze: bool },
    General,
}

thread_local! {
    /// Cached `senses` plan summary per `(script_rev, law_rev)` (cleared on `invalidate_law_rev`).
    static SENSES_PLAN: RefCell<(u32, u32, SensesPlan)> = const { RefCell::new((u32::MAX, u32::MAX, SensesPlan::General)) };
    /// Cached `senses(a)` answers for an actor with empty tracked pack keys when the `senses` law
    /// only reads `{night, daylight, gaze_band, actor.inv[keys]}`. Keyed by `(sc_rev, law_rev,
    /// night, dark.to_bits(), gaze_band)` in a `BTreeMap` (no `RandomState`; cleared on
    /// `invalidate_law_rev`).
    static SENSES_BASE: RefCell<std::collections::BTreeMap<(u32, u32, bool, u32, u8), living_rules::script::Senses>> = const { RefCell::new(std::collections::BTreeMap::new()) };
}

fn senses_plan_cached(ctx: &ReducerContext, rev: u32, l_rev: u32) -> SensesPlan {
    if let Some(p) = SENSES_PLAN.with(|c| {
        let c = c.borrow();
        (c.0 == rev && c.1 == l_rev).then(|| c.2.clone())
    }) {
        return p;
    }
    let sc = scripts(ctx);
    let lp = sc.law_plan(sc.senses_function());
    use living_rules::script::context::{Keys, ACTOR, TOP};
    let top_bit = |f: &str| 1u32 << TOP.iter().position(|t| *t == f).expect("a top-level field");
    let actor_bit = |f: &str| 1u64 << ACTOR.iter().position(|t| *t == f).expect("an actor field");
    let allowed_top = top_bit("actor") | top_bit("night") | top_bit("daylight") | top_bit("gaze_band");
    let inv_bit = actor_bit("inv");
    let simple = (lp.top & !allowed_top) == 0
        && (lp.actor & !inv_bit) == 0
        && ((lp.actor & inv_bit) == 0 || matches!(lp.actor_inv, Keys::Only(_)));
    let plan = if simple {
        let reads_inv = (lp.top & top_bit("actor")) != 0 && (lp.actor & inv_bit) != 0;
        let inv_keys: Rc<[String]> = match &lp.actor_inv {
            Keys::Only(keys) if reads_inv => Rc::from(keys.as_slice()),
            _ => Rc::from([]),
        };
        SensesPlan::Simple { inv_keys, gaze: sc.gaze_enabled() }
    } else {
        SensesPlan::General
    };
    SENSES_PLAN.with(|c| *c.borrow_mut() = (rev, l_rev, plan.clone()));
    plan
}

fn senses_fresh(ctx: &ReducerContext, id: u32, w: &World, now: u64) -> living_rules::script::Senses {
    let sc = scripts(ctx);
    let f = sc.senses_function();
    let mut c = crate::act::law_ctx(ctx, id, w, now, &sc.law_plan(f));
    if sc.gaze_enabled() {
        c.gaze_band = crate::attention::band(ctx, id);
    }
    sc.senses(&c).unwrap_or_else(|e| {
        log::warn!("senses fresh for {id}: {e}");
        let r = sc.reach();
        if sc.gaze_enabled() {
            let mut blind = living_rules::script::Senses::round(0.0, r.hearing);
            blind.gaze = Some(living_rules::sight::Gaze { band: c.gaze_band, ceiling: 0.0, ground: 0.0, glow: 0.0 });
            blind
        } else {
            living_rules::script::Senses::round(r.sight(c.dark), r.hearing)
        }
    })
}

fn check_senses(ctx: &ReducerContext, id: u32, w: &World, now: u64, cached: living_rules::script::Senses) {
    let fresh = senses_fresh(ctx, id, w, now);
    let ok = cached == fresh;
    note_cache_check(CacheKind::Senses, ok);
    if !ok {
        log::error!("tick cache check: SENSES_BASE(actor={id}) cached {cached:?} != fresh {fresh:?}");
    }
}

fn eval_senses_base(ctx: &ReducerContext, sc_rev: u32, l_rev: u32, is_night: bool, dark_val: f32, gaze_band: living_rules::sight::GazeBand) -> living_rules::script::Senses {
    let key = (sc_rev, l_rev, is_night, dark_val.to_bits(), gaze_band as u8);
    if let Some(v) = SENSES_BASE.with(|b| b.borrow().get(&key).copied()) {
        return v;
    }
    let sc = scripts(ctx);
    let c = living_rules::script::SkillCtx { night: is_night, dark: dark_val, gaze_band, ..Default::default() };
    let v = sc.senses(&c).unwrap_or_else(|e| {
        log::warn!("senses base: {e}");
        let r = sc.reach();
        if sc.gaze_enabled() {
            let mut blind = living_rules::script::Senses::round(0.0, r.hearing);
            blind.gaze = Some(living_rules::sight::Gaze { band: gaze_band, ceiling: 0.0, ground: 0.0, glow: 0.0 });
            blind
        } else {
            living_rules::script::Senses::round(r.sight(dark_val), r.hearing)
        }
    });
    SENSES_BASE.with(|b| {
        let mut b = b.borrow_mut();
        if b.len() >= 64 {
            b.clear();
        }
        b.insert(key, v);
    });
    v
}

/// A creature's senses now.
pub fn senses_of(ctx: &ReducerContext, id: u32, w: &World, now: u64) -> living_rules::script::Senses {
    let sc_rev = scripts_rev(ctx);
    let l_rev = law_rev(ctx);
    if let SensesPlan::Simple { inv_keys, gaze } = senses_plan_cached(ctx, sc_rev, l_rev) {
        let t = stamp(ctx);
        let has_inv = inv_keys.iter().any(|k| inv_count_at(ctx, t, id as u64, k) > 0);
        if !has_inv {
            let band = if gaze && crate::attention::any(ctx) { crate::attention::band(ctx, id) } else { living_rules::sight::GazeBand::Middle };
            let v = eval_senses_base(ctx, sc_rev, l_rev, night(ctx, w, now), dark(ctx, w, now), band);
            if laws(ctx).regard_cache_check {
                check_senses(ctx, id, w, now, v);
            }
            return v;
        }
    }
    hot(ctx, id, w, now, "senses", |h| &mut h.senses, |sc, c| {
        sc.senses(c).unwrap_or_else(|e| {
            log::warn!("senses for {id}: {e}");
            let r = sc.reach();
            if sc.gaze_enabled() {
                let mut blind = living_rules::script::Senses::round(0.0, r.hearing);
                blind.gaze = Some(living_rules::sight::Gaze { band: c.gaze_band, ceiling: 0.0, ground: 0.0, glow: 0.0 });
                blind
            } else {
                living_rules::script::Senses::round(r.sight(c.dark), r.hearing)
            }
        })
    })
}

/// Fast per-loop reader for `senses_of` across an onlooker scan (`fold::blow`, `witnessed_death`):
/// hoists `scripts_rev`, `law_rev`, `night`, `dark`, `SensesPlan` and the default (`GazeBand::Middle`,
/// torchless) senses answer once outside the loop while returning bit-identical values.
pub struct SensesReader {
    plan: SensesPlan,
    any_attention: bool,
    t: i64,
    now: u64,
    sc_rev: u32,
    l_rev: u32,
    is_night: bool,
    dark_val: f32,
    base_band0: Option<living_rules::script::Senses>,
    check: bool,
}

impl SensesReader {
    pub fn new(ctx: &ReducerContext, w: &World, now: u64) -> Self {
        let sc_rev = scripts_rev(ctx);
        let l_rev = law_rev(ctx);
        let plan = senses_plan_cached(ctx, sc_rev, l_rev);
        let any_attention = matches!(&plan, SensesPlan::Simple { gaze: true, .. }) && crate::attention::any(ctx);
        let is_night = night(ctx, w, now);
        let dark_val = dark(ctx, w, now);
        let base_band0 = match &plan {
            SensesPlan::Simple { .. } => Some(eval_senses_base(ctx, sc_rev, l_rev, is_night, dark_val, living_rules::sight::GazeBand::Middle)),
            SensesPlan::General => None,
        };
        let check = laws(ctx).regard_cache_check;
        Self { plan, any_attention, t: stamp(ctx), now, sc_rev, l_rev, is_night, dark_val, base_band0, check }
    }

    pub fn senses_of(&self, ctx: &ReducerContext, id: u32, w: &World) -> living_rules::script::Senses {
        if let SensesPlan::Simple { inv_keys, .. } = &self.plan {
            let has_inv = inv_keys.iter().any(|k| inv_count_at(ctx, self.t, id as u64, k) > 0);
            if !has_inv {
                let band = if self.any_attention { crate::attention::band(ctx, id) } else { living_rules::sight::GazeBand::Middle };
                let v = if band == living_rules::sight::GazeBand::Middle {
                    if let Some(b) = self.base_band0 {
                        b
                    } else {
                        eval_senses_base(ctx, self.sc_rev, self.l_rev, self.is_night, self.dark_val, band)
                    }
                } else {
                    eval_senses_base(ctx, self.sc_rev, self.l_rev, self.is_night, self.dark_val, band)
                };
                if self.check {
                    check_senses(ctx, id, w, self.now, v);
                }
                return v;
            }
        }
        senses_of(ctx, id, w, self.now)
    }
}

#[derive(Clone)]
enum GlowPlan {
    Zero,
    Simple { reads_lit: bool, inv_keys: Rc<[String]>, widest: f32 },
    General,
}

thread_local! {
    /// Per-tick cached `glow(a)` answer for an unlit actor with empty tracked pack keys when the
    /// `glow` law only reads `{night, daylight, actor.lit, actor.inv[keys]}`.
    static GLOW_BASE: RefCell<((i64, u64, u32, u32), Option<f32>)> = const { RefCell::new(((0, 0, 0, 0), None)) };
    /// Cached `widest_light` per script revision (avoids scanning `structures.values()` per call).
    static WIDEST_LIGHT: std::cell::Cell<(u32, f32)> = const { std::cell::Cell::new((u32::MAX, 0.0)) };
    /// Cached `glow` plan summary per script revision.
    static GLOW_PLAN: RefCell<(u32, GlowPlan)> = const { RefCell::new((u32::MAX, GlowPlan::Zero)) };
}

fn widest_light_cached(ctx: &ReducerContext, rev: u32) -> f32 {
    let (cached_rev, cached_val) = WIDEST_LIGHT.with(std::cell::Cell::get);
    if cached_rev == rev {
        return cached_val;
    }
    let w = scripts(ctx).widest_light();
    WIDEST_LIGHT.with(|c| c.set((rev, w)));
    w
}

fn glow_plan_cached(ctx: &ReducerContext, rev: u32) -> GlowPlan {
    if let Some(p) = GLOW_PLAN.with(|c| {
        let c = c.borrow();
        (c.0 == rev).then(|| c.1.clone())
    }) {
        return p;
    }
    let sc = scripts(ctx);
    let plan = if sc.reach().glow <= 0.0 {
        GlowPlan::Zero
    } else {
        let lp = sc.law_plan("glow");
        use living_rules::script::context::{Keys, ACTOR, TOP};
        let top_bit = |f: &str| 1u32 << TOP.iter().position(|t| *t == f).expect("a top-level field");
        let actor_bit = |f: &str| 1u64 << ACTOR.iter().position(|t| *t == f).expect("an actor field");
        let allowed_top = top_bit("actor") | top_bit("night") | top_bit("daylight");
        let lit_bit = actor_bit("lit");
        let inv_bit = actor_bit("inv");
        let simple = (lp.top & !allowed_top) == 0
            && (lp.actor & !(lit_bit | inv_bit)) == 0
            && ((lp.actor & inv_bit) == 0 || matches!(lp.actor_inv, Keys::Only(_)));
        if simple {
            let reads_actor = (lp.top & top_bit("actor")) != 0;
            let reads_lit = reads_actor && (lp.actor & lit_bit) != 0;
            let reads_inv = reads_actor && (lp.actor & inv_bit) != 0;
            let inv_keys: Rc<[String]> = match &lp.actor_inv {
                Keys::Only(keys) if reads_inv => Rc::from(keys.as_slice()),
                _ => Rc::from([]),
            };
            let widest = widest_light_cached(ctx, rev);
            GlowPlan::Simple { reads_lit, inv_keys, widest }
        } else {
            GlowPlan::General
        }
    };
    GLOW_PLAN.with(|c| *c.borrow_mut() = (rev, plan.clone()));
    plan
}

fn eval_glow(sc: &Scripts, id: u32, c: &living_rules::script::SkillCtx) -> f32 {
    let glow = sc.glow(c).unwrap_or_else(|e| {
        log::warn!("glow for {id}: {e}");
        0.0
    });
    if sc.gaze_enabled() { glow.min(sc.reach().glow_at(c.dark)) } else { glow }
}

fn base_glow_at(ctx: &ReducerContext, key: (i64, u64, u32, u32), w: &World, now: u64) -> f32 {
    if let Some(base) = GLOW_BASE.with(|b| {
        let b = b.borrow();
        (b.0 == key).then_some(b.1).flatten()
    }) {
        return base;
    }
    let sc = scripts(ctx);
    let c = living_rules::script::SkillCtx { night: night(ctx, w, now), dark: dark(ctx, w, now), ..Default::default() };
    let base = eval_glow(&sc, 0, &c);
    GLOW_BASE.with(|b| *b.borrow_mut() = (key, Some(base)));
    base
}

fn glow_of_opt(ctx: &ReducerContext, id: u32, known_at: Option<(f32, f32)>, w: &World, now: u64) -> f32 {
    let sc_rev = scripts_rev(ctx);
    let plan = glow_plan_cached(ctx, sc_rev);
    if matches!(plan, GlowPlan::Zero) {
        return 0.0;
    }
    let t = stamp(ctx);
    let key = (t, now, sc_rev, law_rev(ctx));
    if let Some(v) = HOT.with(|c| {
        let c = c.borrow();
        if c.0 != key {
            return None;
        }
        c.1.get(&id).and_then(|h| h.glow)
    }) {
        return v;
    }
    let v = match plan {
        GlowPlan::Zero => 0.0,
        GlowPlan::Simple { reads_lit, inv_keys, widest } => {
            let lit = if reads_lit && widest > 0.0 {
                known_at
                    .or_else(|| ctx.db.body().id().find(id).map(|b| pos(&b, now)))
                    .is_some_and(|at| lit_at_cached(ctx, at, sc_rev, widest))
            } else {
                false
            };
            let has_inv = inv_keys.iter().any(|k| inv_count_at(ctx, t, id as u64, k) > 0);
            if !lit && !has_inv {
                base_glow_at(ctx, key, w, now)
            } else {
                let sc = scripts(ctx);
                let mut c = living_rules::script::SkillCtx { night: night(ctx, w, now), dark: dark(ctx, w, now), ..Default::default() };
                c.actor.lit = lit;
                if has_inv {
                    c.actor.inv = inv_keys
                        .iter()
                        .filter_map(|k| {
                            let n = inv_count_at(ctx, t, id as u64, k);
                            (n > 0).then(|| (k.clone(), n))
                        })
                        .collect();
                }
                eval_glow(&sc, id, &c)
            }
        }
        GlowPlan::General => {
            let sc = scripts(ctx);
            let lp = sc.law_plan("glow");
            let c = crate::act::law_ctx(ctx, id, w, now, &lp);
            eval_glow(&sc, id, &c)
        }
    };
    HOT.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != key {
            *c = (key, HashMap::new());
        }
        c.1.entry(id).or_default().glow = Some(v);
    });
    v
}

/// Fast per-sweep reader for `sight.player_candidates` (a read-only candidate loop where no
/// structures or inventories change): caches the script's glow plan, base unlit glow, and the
/// last chunk's active light list in local fields so unlit torchless candidates avoid per-candidate
/// `scripts(ctx)`, `HOT`, `body`, and `chunk_lights` lookups while returning bit-identical values.
pub struct GlowReader {
    plan: GlowPlan,
    t: i64,
    now: u64,
    lit_now: u64,
    sc_rev: u32,
    law_rev: u32,
    lrev: u64,
    bodies_all_current: bool,
    base_glow: Option<f32>,
    last_chunk: u32,
    last_lights: Rc<Vec<(f32, f32, f32)>>,
}

impl GlowReader {
    pub fn new(ctx: &ReducerContext, now: u64) -> Self {
        let sc_rev = scripts_rev(ctx);
        let plan = glow_plan_cached(ctx, sc_rev);
        let t = stamp(ctx);
        let lit_now = now_ms(ctx);
        let law_rev = law_rev(ctx);
        let lrev = LIGHTS_REV.with(std::cell::Cell::get);
        let bodies_all_current = CHUNK_BODIES.with(|c| c.borrow().0 == (tx_seq(), now)) && WRITTEN.with(|w| w.borrow().is_empty());
        Self {
            plan,
            t,
            now,
            lit_now,
            sc_rev,
            law_rev,
            lrev,
            bodies_all_current,
            base_glow: None,
            last_chunk: u32::MAX,
            last_lights: Rc::new(Vec::new()),
        }
    }

    pub fn glow_of_at(&mut self, ctx: &ReducerContext, id: u32, at: (f32, f32), w: &World) -> f32 {
        match &self.plan {
            GlowPlan::Zero => 0.0,
            GlowPlan::Simple { reads_lit, inv_keys, widest } => {
                let widest = *widest;
                let current = self.bodies_all_current || cached_body_current(id, self.now);
                let lit = if *reads_lit && widest > 0.0 {
                    let pos_opt = if current {
                        Some(at)
                    } else {
                        ctx.db.body().id().find(id).map(|b| pos(&b, self.now))
                    };
                    if let Some(p) = pos_opt {
                        let max_side = living_rules::map::MAX_SIDE as f32;
                        if p.0 >= 0.0 && p.1 >= 0.0 && p.0 < max_side && p.1 < max_side {
                            let c = living_rules::map::chunk_of(p.0, p.1);
                            if c != self.last_chunk {
                                self.last_lights = chunk_lights_at(ctx, c, widest, self.lrev, self.sc_rev, self.t, self.lit_now);
                                self.last_chunk = c;
                            }
                            !self.last_lights.is_empty()
                                && self.last_lights.iter().any(|&(lx, ly, l)| {
                                    let d = dist(p, (lx, ly));
                                    d <= widest && d <= l
                                })
                        } else {
                            lit_at_cached(ctx, p, self.sc_rev, widest)
                        }
                    } else {
                        false
                    }
                } else {
                    false
                };
                let has_inv = inv_keys.iter().any(|k| inv_count_at(ctx, self.t, id as u64, k) > 0);
                if !lit && !has_inv {
                    if let Some(b) = self.base_glow {
                        b
                    } else {
                        let b = base_glow_at(ctx, (self.t, self.now, self.sc_rev, self.law_rev), w, self.now);
                        self.base_glow = Some(b);
                        b
                    }
                } else {
                    glow_of_opt(ctx, id, current.then_some(at), w, self.now)
                }
            }
            GlowPlan::General => glow_of_opt(ctx, id, None, w, self.now),
        }
    }
}

/// How far a creature is seen from now by a light on it (the `glow` law: a carried light, standing
/// in lamplight; 0 when the script has none, which costs nothing).
pub fn glow_of(ctx: &ReducerContext, id: u32, w: &World, now: u64) -> f32 {
    glow_of_opt(ctx, id, None, w, now)
}

/// [`glow_of`] when the caller already has `id`'s cached position `at` from `chunk_bodies`:
/// skips the `body` lookup for `actor.lit` whenever [`cached_body_current`] holds.
pub fn glow_of_at(ctx: &ReducerContext, id: u32, at: (f32, f32), w: &World, now: u64) -> f32 {
    let known = cached_body_current(id, now).then_some(at);
    glow_of_opt(ctx, id, known, w, now)
}

/// Active lights `(x, y, radius)` reachable from one chunk, valid while `rev` and `sc_rev` match,
/// `tag` is clean or matches this transaction, and `built_ms <= now < next_expiry`.
struct ChunkLit {
    rev: u64,
    sc_rev: u32,
    tag: i64,
    built_ms: u64,
    next_expiry: u64,
    lights: Rc<Vec<(f32, f32, f32)>>,
}

thread_local! {
    static LIGHTS_REV: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static LIGHTS_WROTE: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    /// Per-chunk active light lists (`BTreeMap`: no `RandomState`, see `CHUNK_FEW`).
    static CHUNK_LIT: RefCell<std::collections::BTreeMap<u32, ChunkLit>> = const { RefCell::new(std::collections::BTreeMap::new()) };
}

fn chunk_lights_at(ctx: &ReducerContext, chunk: u32, widest: f32, lrev: u64, srev: u32, t: i64, now: u64) -> Rc<Vec<(f32, f32, f32)>> {
    if let Some(lights) = CHUNK_LIT.with(|c| {
        c.borrow()
            .get(&chunk)
            .filter(|e| e.rev == lrev && e.sc_rev == srev && (e.tag == 0 || e.tag == t) && now >= e.built_ms && now < e.next_expiry)
            .map(|e| e.lights.clone())
    }) {
        return lights;
    }
    let sc = scripts(ctx);
    let (cx, cy) = living_rules::map::chunk_xy(chunk);
    let csize = living_rules::map::CHUNK;
    let x0 = (cx * csize) as f32;
    let x1 = ((cx + 1) * csize) as f32;
    let y0 = (cy * csize) as f32;
    let y1 = ((cy + 1) * csize) as f32;
    let max_c = living_rules::map::MAX_SIDE / csize - 1;
    let lo_x = ((x0 - widest).max(0.0) as u32 / csize).min(max_c);
    let hi_x = ((x1 + widest).max(0.0) as u32 / csize).min(max_c);
    let lo_y = ((y0 - widest).max(0.0) as u32 / csize).min(max_c);
    let hi_y = ((y1 + widest).max(0.0) as u32 / csize).min(max_c);
    let mut lights = Vec::new();
    let mut next_expiry = u64::MAX;
    for ny in lo_y..=hi_y {
        for nx in lo_x..=hi_x {
            let nb = living_rules::map::chunk_id(nx, ny);
            for s in chunk_few(ctx, nb, Few::Lights).iter() {
                let st = sc.structure(&s.kind);
                let l = st.light();
                if l <= 0.0 {
                    continue;
                }
                let dx = (x0 - s.x).max(0.0).max(s.x - x1);
                let dy = (y0 - s.y).max(0.0).max(s.y - y1);
                let bound = l + 0.05;
                if dx * dx + dy * dy > bound * bound {
                    continue;
                }
                if st.burns.is_some() {
                    if living_rules::fire::lit(s.lit_until_ms, now) {
                        next_expiry = next_expiry.min(s.lit_until_ms);
                        lights.push((s.x, s.y, l));
                    }
                } else {
                    lights.push((s.x, s.y, l));
                }
            }
        }
    }
    let lights = Rc::new(lights);
    let tag = if LIGHTS_WROTE.with(std::cell::Cell::get) == t { t } else { 0 };
    CHUNK_LIT.with(|c| {
        c.borrow_mut().insert(chunk, ChunkLit { rev: lrev, sc_rev: srev, tag, built_ms: now, next_expiry, lights: lights.clone() });
    });
    lights
}

/// Gather within the observer's reach or the world's glow, subject to the gaze ceiling.
/// The second result says whether each target's glow could affect its visibility.
pub fn gather_radius(ctx: &ReducerContext, senses: &living_rules::sight::Senses, keep: f32) -> (f32, bool) {
    let (glow, lit) = match senses.gaze {
        Some(gaze) => (gaze.glow, gaze.glow > 0.0),
        None => {
            let glow = scripts(ctx).reach().glow;
            (glow, glow > senses.sight)
        }
    };
    (senses.bound(senses.sight.max(glow) + keep), lit)
}

fn lit_at_cached(ctx: &ReducerContext, at: (f32, f32), srev: u32, widest: f32) -> bool {
    if widest <= 0.0 {
        return false;
    }
    let now = now_ms(ctx);
    let max_side = living_rules::map::MAX_SIDE as f32;
    if at.0 >= 0.0 && at.1 >= 0.0 && at.0 < max_side && at.1 < max_side {
        let lrev = LIGHTS_REV.with(std::cell::Cell::get);
        let lights = chunk_lights_at(ctx, living_rules::map::chunk_of(at.0, at.1), widest, lrev, srev, stamp(ctx), now);
        return !lights.is_empty()
            && lights.iter().any(|&(lx, ly, l)| {
                let d = dist(at, (lx, ly));
                d <= widest && d <= l
            });
    }
    let sc = scripts(ctx);
    chunks_around(at.0, at.1, widest).into_iter().any(|c| {
        chunk_few(ctx, c, Few::Lights).iter().any(|s| {
            let d = dist(at, (s.x, s.y));
            let t = sc.structure(&s.kind);
            let l = t.light();
            d <= widest && l > 0.0 && d <= l && (t.burns.is_none() || living_rules::fire::lit(s.lit_until_ms, now))
        })
    })
}

/// Whether a spot is in lamplight: within the light of a structure that gives it (its kind's
/// `lights`, or a fire's `burns.light`). A kind that `burns` gives light only while it is lit
/// (`lit_until_ms` ahead of now): a lamp out of oil is dark. False at once when no kind gives
/// light.
pub fn lit_at(ctx: &ReducerContext, at: (f32, f32)) -> bool {
    let srev = scripts_rev(ctx);
    let widest = widest_light_cached(ctx, srev);
    lit_at_cached(ctx, at, srev, widest)
}

/// How a creature moves now (the `motion` law): its run, flight and step aside as shares of its
/// walk, its turning and how far it keeps from others.
pub fn moves_of(ctx: &ReducerContext, id: u32, now: u64) -> living_rules::script::Moves {
    let w = world(ctx);
    hot(ctx, id, &w, now, "motion", |h| &mut h.moves, |sc, c| {
        sc.moves(c).unwrap_or_else(|e| {
            log::warn!("motion for {id}: {e}");
            living_rules::script::Moves { run: 1.0, flee: 1.0, aside: 1.0, turn_rate: 6.0, turn_slow: 1.0, separation: 0.0, separation_weight: 0.0, wander_turn: 1.2, wander_keep_s: 0.0, top: f32::INFINITY, charge: false }
        })
    })
}

/// A creature's short pools (the `pools` law: breath and focus), kept per state.
pub fn pools_of(ctx: &ReducerContext, id: u32, now: u64) -> living_rules::pools::Pools {
    let w = world(ctx);
    hot(ctx, id, &w, now, "pools", |h| &mut h.pools, |sc, c| {
        sc.pools(c).unwrap_or_else(|e| {
            log::warn!("pools for {id}: {e}");
            living_rules::pools::Pools::default()
        })
    })
}

/// Techniques a character knows, by their current names (a row a world kept from before a
/// rename reads as the new name until an install renames it, `rename_techniques`).
pub fn knows(ctx: &ReducerContext, id: u32) -> Vec<String> {
    ctx.db.know_how().actor().filter(id).map(|k| living_rules::catalog::technique_name(&k.technique).to_string()).collect()
}

/// Learn a technique (by its current name); false if already known.
pub fn learn(ctx: &ReducerContext, id: u32, technique: &str, source: &str, now: u64) -> bool {
    let technique = living_rules::catalog::technique_name(technique);
    if ctx.db.know_how().by_actor_technique().filter((id, technique)).next().is_some() {
        return false;
    }
    ctx.db.know_how().insert(KnowHow { id: 0, actor: id, technique: technique.into(), source: source.into(), since_ms: now });
    crate::perception::techniques_changed(ctx, Some(id));
    crate::perception::knowledge_changed(ctx, Some(id));
    true
}

// ---- spatial queries ------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct NearCreature {
    pub id: u32,
    pub kind: Rc<str>,
    pub pos: (f32, f32),
    pub dist: f32,
    /// Which way it faces at the instant (`facing_at`: where it looks, not where it goes).
    pub facing: f32,
}

/// A body in the per-tick chunk cache: id, kind, where it is and which way it faces then.
type CachedBody = (u32, Rc<str>, (f32, f32), f32);

thread_local! {
    /// Bodies per chunk at one instant, shared by every evaluation in the same tick.
    static CHUNK_BODIES: RefCell<((u64, u64), HashMap<u32, Rc<Vec<CachedBody>>>)> = RefCell::new(((0, 0), HashMap::new()));
}

thread_local! {
    /// Bodies written (`body_written`) since the chunk cache's instant began: their cached
    /// position may be older than their row, so [`cached_body_current`] says no for them.
    static WRITTEN: RefCell<HashSet<u32>> = RefCell::new(HashSet::new());
    /// Bumped on every `body_written` or `invalidate_bodies`, so same-tick callers can prove no
    /// body changed between two reads.
    static BODY_WRITES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn chunk_bodies(ctx: &ReducerContext, chunk: u32, now: u64) -> Rc<Vec<CachedBody>> {
    CHUNK_BODIES.with(|c| {
        let mut c = c.borrow_mut();
        let key = (tx_seq(), now);
        if c.0 != key {
            c.0 = key;
            c.1.clear();
            WRITTEN.with(|w| w.borrow_mut().clear());
        }
        if let Some(v) = c.1.get(&chunk) {
            return v.clone();
        }
        let v: Rc<Vec<_>> = Rc::new(ctx.db.body().chunk().filter(chunk).map(|b| (b.id, Rc::from(b.kind.as_str()), pos(&b, now), facing_at(&b, now))).collect());
        c.1.insert(chunk, v.clone());
        v
    })
}

/// Forget cached bodies (after a body is removed or moved to another chunk this instant).
pub fn invalidate_bodies() {
    CHUNK_BODIES.with(|c| c.borrow_mut().0 = (0, 0));
    BODY_WRITES.with(|s| s.set(s.get().wrapping_add(1)));
}

/// A body row was written: a position the chunk cache already holds for it may be older.
pub fn body_written(id: u32) {
    WRITTEN.with(|w| w.borrow_mut().insert(id));
    BODY_WRITES.with(|s| s.set(s.get().wrapping_add(1)));
}

/// Monotonic count of body writes and body-cache invalidations in this instance.
pub fn body_writes_seq() -> u64 {
    BODY_WRITES.with(std::cell::Cell::get)
}

/// Whether the position [`creatures_near`] gave for body `id` at `now` in this transaction is
/// exactly `pos(row, now)` of its row as it is now: true unless the row was written since the
/// cache's instant began (it then holds the same row it read).
pub fn cached_body_current(id: u32, now: u64) -> bool {
    CHUNK_BODIES.with(|c| c.borrow().0 == (tx_seq(), now)) && !WRITTEN.with(|w| w.borrow().contains(&id))
}

/// Whether any body in the current chunk cache may be stale relative to its DB row.
pub fn any_body_written(now: u64) -> bool {
    CHUNK_BODIES.with(|c| c.borrow().0 != (tx_seq(), now)) || WRITTEN.with(|w| !w.borrow().is_empty())
}

/// Every creature [`creatures_near`] gathers within `r` of `at`, in chunk order (not sorted), each
/// with the chunk it is filed under: a reader that gathers once for two radii keeps, for the
/// smaller one, those within it whose chunk `chunks_around` gives for it, which is exactly what
/// `creatures_near` would give at that radius (a body is filed under the chunk where its segment
/// began, so one near the edge of a chunk can stand in a neighbouring one).
pub fn creatures_near_filed(ctx: &ReducerContext, at: (f32, f32), r: f32, now: u64) -> Vec<(NearCreature, u32)> {
    let mut out = Vec::new();
    for c in chunks_around(at.0, at.1, r) {
        for (id, kind, p, h) in chunk_bodies(ctx, c, now).iter() {
            let d = dist(at, *p);
            if d <= r {
                out.push((NearCreature { id: *id, kind: kind.clone(), pos: *p, dist: d, facing: *h }, c));
            }
        }
    }
    out
}

pub fn creatures_near(ctx: &ReducerContext, at: (f32, f32), r: f32, now: u64) -> Vec<NearCreature> {
    let mut out = Vec::new();
    for c in chunks_around(at.0, at.1, r) {
        for (id, kind, p, h) in chunk_bodies(ctx, c, now).iter() {
            let d = dist(at, *p);
            if d <= r {
                out.push(NearCreature { id: *id, kind: kind.clone(), pos: *p, dist: d, facing: *h });
            }
        }
    }
    out.sort_by(|a, b| a.dist.total_cmp(&b.dist));
    out
}

thread_local! {
    /// What each body last smelled: when, from where, at what sight, and every creature of its
    /// scent kinds within the radius then (with its position then).
    static SMELLED: RefCell<HashMap<u32, (u64, (f32, f32), f32, Rc<Vec<NearCreature>>)>> = RefCell::new(HashMap::new());
}

/// A body that has moved this far since its last read smells afresh.
const SCENT_MOVE: f32 = 4.0;

/// Creatures body `who` of species `kind` smells beyond `sight` (within its scent radius, of
/// its scent kinds), nearest first; empty for a body without a scent. A fresh read sweeps the
/// per-tick chunk cache over every chunk within the radius (19x19 chunks at 150 tiles), so a
/// body reads afresh at most `scent_hz` times a second, or when it has moved `SCENT_MOVE`
/// tiles; in between, distances are taken from where it is now to where the creatures were.
pub fn smelled_near(ctx: &ReducerContext, who: u32, kind: &str, at: (f32, f32), sight: f32, now: u64) -> Vec<NearCreature> {
    let Some(scent) = scent_for(ctx, kind).filter(|s| s.radius > sight) else { return Vec::new() };
    let _t = span("scent.query");
    let every_ms = (1000.0 / laws(ctx).scent_hz) as u64;
    let kept = SMELLED.with(|m| {
        m.borrow().get(&who).filter(|(t, from, s, _)| now >= *t && now - *t < every_ms && dist(*from, at) < SCENT_MOVE && *s == sight).map(|e| e.3.clone())
    });
    let all = kept.unwrap_or_else(|| {
        let _t = span("scent.read");
        let mut all = Vec::new();
        for c in chunks_around(at.0, at.1, scent.radius) {
            for (id, k, p, h) in chunk_bodies(ctx, c, now).iter() {
                if *id != who && scent.kinds.iter().any(|x| **x == **k) && dist(at, *p) <= scent.radius + SCENT_MOVE {
                    all.push(NearCreature { id: *id, kind: k.clone(), pos: *p, dist: 0.0, facing: *h });
                }
            }
        }
        let all = Rc::new(all);
        SMELLED.with(|m| {
            let mut m = m.borrow_mut();
            if m.len() > 4096 {
                m.retain(|_, e| now.saturating_sub(e.0) < 10_000);
            }
            m.insert(who, (now, at, sight, all.clone()));
        });
        all
    });
    let mut out: Vec<NearCreature> = all
        .iter()
        .filter_map(|c| {
            let d = dist(at, c.pos);
            (d > sight && d <= scent.radius).then(|| NearCreature { dist: d, ..c.clone() })
        })
        .collect();
    out.sort_by(|a, b| a.dist.total_cmp(&b.dist));
    out
}

/// Values derived from rows that change rarely (resource nodes change on a gather, structures
/// on a build, a persona when the mind revises it), kept across transactions and dropped for a
/// key when its rows are written.
///
/// Every write goes through `invalidate` first (in the same transaction). Values loaded after
/// a write in the same transaction may include uncommitted changes, so they are tagged with
/// that transaction's timestamp and not trusted by any other transaction (a failed reducer
/// rolls its writes back; the next one reloads). Values loaded in a transaction that has
/// written nothing are committed state and stay valid until a later write to their key. Like
/// the map cache, this assumes the database runs its reducers one at a time in this module
/// instance.
struct WriteCache<V, K = u32> {
    rows: HashMap<K, (V, i64)>,
    /// Timestamp of the last transaction that wrote.
    wrote: i64,
}

impl<V: Clone, K: Copy + Eq + std::hash::Hash> WriteCache<V, K> {
    fn new() -> Self {
        Self { rows: HashMap::new(), wrote: 0 }
    }

    fn get(&mut self, t: i64, key: K, load: impl FnOnce() -> V) -> V {
        if let Some((v, tag)) = self.rows.get(&key) {
            if *tag == 0 || *tag == t {
                return v.clone();
            }
        }
        let v = load();
        let tag = if self.wrote == t { t } else { 0 };
        self.rows.insert(key, (v.clone(), tag));
        v
    }

    fn invalidate(&mut self, t: i64, key: Option<K>) {
        self.wrote = t;
        match key {
            Some(k) => {
                self.rows.remove(&k);
            }
            None => self.rows.clear(),
        }
    }
}

/// `BTreeMap`-backed rollback-safe write cache (no `HashMap` / `RandomState` advance, bounded
/// size so dead characters never grow memory without limit). Same rollback contract as
/// `WriteCache`: every write invalidates first in the same transaction; values loaded in a
/// transaction that wrote are tagged with `t` and reloaded by any later transaction.
pub(crate) struct OrderedWriteCache<K, V> {
    rows: std::collections::BTreeMap<K, (V, i64)>,
    wrote: i64,
    cap: usize,
}

impl<K: Ord + Copy, V: Clone> OrderedWriteCache<K, V> {
    pub(crate) const fn new(cap: usize) -> Self {
        Self { rows: std::collections::BTreeMap::new(), wrote: 0, cap }
    }

    pub(crate) fn get(&mut self, t: i64, key: K, load: impl FnOnce() -> V) -> V {
        if let Some((v, tag)) = self.rows.get(&key) {
            if *tag == 0 || *tag == t {
                return v.clone();
            }
        }
        let v = load();
        if self.rows.len() >= self.cap {
            self.rows.clear();
        }
        let tag = if self.wrote == t { t } else { 0 };
        self.rows.insert(key, (v.clone(), tag));
        v
    }

    pub(crate) fn invalidate(&mut self, t: i64, key: Option<K>) {
        self.wrote = t;
        match key {
            Some(k) => {
                self.rows.remove(&k);
            }
            None => self.rows.clear(),
        }
    }

    pub(crate) fn drop_entry(&mut self, key: &K) {
        self.rows.remove(key);
    }
}

/// Lightweight character fields read on hot onlooker scans (`fold::blow`), cached rollback-safely
/// across ticks so blows do not deserialize full `Character` rows for every nearby bystander.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CharBrief {
    pub kind: Rc<str>,
    pub instinct_only: bool,
    pub alive: bool,
    pub stage: u8,
}

thread_local! {
    static CHAR_BRIEF: RefCell<OrderedWriteCache<u32, Option<CharBrief>>> = const { RefCell::new(OrderedWriteCache::new(4096)) };
    /// Sorted character IDs currently running a `"sleep"` activity (`perceive::noise` fast path).
    static SLEEPING_ACTS: RefCell<OrderedWriteCache<(), Rc<Vec<u32>>>> = const { RefCell::new(OrderedWriteCache::new(4)) };
}

fn char_brief_fresh(ctx: &ReducerContext, id: u32) -> Option<CharBrief> {
    let db = ctx.database_identity();
    ctx.db.character().id().find(id).map(|ch| CharBrief {
        kind: Rc::from(ch.kind.as_str()),
        instinct_only: !ch.ai && ch.controller == db,
        alive: ch.alive,
        stage: ch.stage,
    })
}

pub fn char_brief(ctx: &ReducerContext, id: u32) -> Option<CharBrief> {
    let t = stamp(ctx);
    let v = CHAR_BRIEF.with(|c| c.borrow_mut().get(t, id, || char_brief_fresh(ctx, id)));
    if laws(ctx).regard_cache_check {
        let fresh = char_brief_fresh(ctx, id);
        let ok = v == fresh;
        note_cache_check(CacheKind::CharBrief, ok);
        if !ok {
            log::error!("tick cache check: CHAR_BRIEF(id={id}) cached {v:?} != fresh {fresh:?}");
        }
    }
    v
}

/// Call before/after inserting or updating a `character` row whose `kind`/`ai`/`controller`/`alive`/`stage` may change.
pub fn invalidate_char_brief(ctx: &ReducerContext, id: u32) {
    let t = stamp(ctx);
    CHAR_BRIEF.with(|c| c.borrow_mut().invalidate(t, Some(id)));
}

fn sleeping_acts_fresh(ctx: &ReducerContext) -> Vec<u32> {
    let mut ids: Vec<u32> = ctx.db.activity().iter().filter(|a| a.skill == "sleep").map(|a| a.id).collect();
    ids.sort_unstable();
    ids
}

/// Sorted character IDs currently running a `"sleep"` activity (rollback-safe cache).
pub fn sleeping_acts(ctx: &ReducerContext) -> Rc<Vec<u32>> {
    let t = stamp(ctx);
    let v = SLEEPING_ACTS.with(|c| c.borrow_mut().get(t, (), || Rc::new(sleeping_acts_fresh(ctx))));
    if laws(ctx).regard_cache_check {
        let fresh = sleeping_acts_fresh(ctx);
        let ok = *v == fresh;
        note_cache_check(CacheKind::SleepingActs, ok);
        if !ok {
            log::error!("tick cache check: SLEEPING_ACTS cached {v:?} != fresh {fresh:?}");
        }
    }
    v
}

/// Call whenever a `"sleep"` activity row is inserted, replaced, or deleted. Non-sleep activity
/// writes do not touch `SLEEPING_ACTS`, so player combat inputs never thrash its rollback tag.
pub fn invalidate_sleeping(ctx: &ReducerContext) {
    let t = stamp(ctx);
    SLEEPING_ACTS.with(|c| c.borrow_mut().invalidate(t, None));
}

/// A chunk's structures as cached: shared rows, so a list drawn from them (a scene's, a
/// filtered one) copies pointers, not rows.
pub type ChunkList = Rc<Vec<Rc<Structure>>>;

thread_local! {
    static CHUNK_RESOURCES: RefCell<WriteCache<Rc<Vec<ResourceNode>>>> = RefCell::new(WriteCache::new());
    static STRUCTURES_REVISION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static CHUNK_STRUCTURES: RefCell<WriteCache<ChunkList>> = RefCell::new(WriteCache::new());
    // A body's kind is fixed. Readability changes when an artifact moves, and these
    // entries are dropped with expired remains. As in the chunk cache, values read
    // after a write in this transaction are reloaded in the next transaction.
    static REMAINS_LABELS: RefCell<WriteCache<(Rc<str>, bool), u64>> = RefCell::new(WriteCache::new());
    /// Temperament a persona states (curiosity, sociability, nurture; 50 when not stated).
    static TRAITS: RefCell<WriteCache<[f32; 3]>> = RefCell::new(WriteCache::new());
}

/// The temperament traits the evaluator reads from a character's persona (cached).
pub fn traits_of(ctx: &ReducerContext, id: u32) -> [f32; 3] {
    let t = stamp(ctx);
    TRAITS.with(|c| {
        c.borrow_mut().get(t, id, || {
            let traits: serde_json::Value = ctx.db.persona().id().find(id).and_then(|p| serde_json::from_str(&p.traits).ok()).unwrap_or_default();
            let of = |k: &str| traits[k].as_f64().unwrap_or(50.0) as f32;
            [of("curiosity"), of("sociability"), of("nurture")]
        })
    })
}

/// Call before writing a persona.
pub fn invalidate_traits(ctx: &ReducerContext, id: u32) {
    let t = stamp(ctx);
    TRAITS.with(|c| c.borrow_mut().invalidate(t, Some(id)));
}

fn chunk_resources(ctx: &ReducerContext, chunk: u32) -> Rc<Vec<ResourceNode>> {
    let t = stamp(ctx);
    CHUNK_RESOURCES.with(|c| c.borrow_mut().get(t, chunk, || Rc::new(ctx.db.resource_node().chunk().filter(chunk).collect())))
}

pub(crate) fn chunk_structures(ctx: &ReducerContext, chunk: u32) -> ChunkList {
    let t = stamp(ctx);
    CHUNK_STRUCTURES.with(|c| c.borrow_mut().get(t, chunk, || Rc::new(ctx.db.structure().chunk().filter(chunk).map(Rc::new).collect())))
}

thread_local! {
    /// Per chunk, its structures that can warm or shelter (a roof, `warms`, a fire that `burns`):
    /// drawn from the chunk's cached list, and drawn again whenever that list is (the same `Rc`
    /// or a new one), so it is never staler than the list itself (docs/BATTLE_SCALE.md,
    /// battle-cheap path 3). Remains and the like are not in it.
    static CHUNK_WARMING: RefCell<std::collections::HashMap<u32, (ChunkList, ChunkList)>> = RefCell::new(std::collections::HashMap::new());
}

/// The structures of `chunk` that can warm or shelter, by the installed script's traits.
pub fn chunk_warming(ctx: &ReducerContext, chunk: u32) -> ChunkList {
    let all = chunk_structures(ctx, chunk);
    let rev = scripts_rev(ctx);
    if let Some(w) = CHUNK_WARMING.with(|c| c.borrow().get(&chunk).filter(|(src, _)| Rc::ptr_eq(src, &all)).map(|(_, w)| w.clone())).filter(|_| WARMING_REV.with(|r| r.get()) == rev) {
        return w;
    }
    let sc = scripts(ctx);
    let w: ChunkList = Rc::new(all.iter().filter(|s| { let t = sc.structure(&s.kind); t.roof || t.warms || t.burns.is_some() }).cloned().collect());
    CHUNK_WARMING.with(|c| {
        let mut c = c.borrow_mut();
        if WARMING_REV.with(|r| r.get()) != rev {
            c.clear();
            WARMING_REV.with(|r| r.set(rev));
        }
        c.insert(chunk, (all, w.clone()));
    });
    w
}

thread_local! {
    /// The script revision `CHUNK_WARMING` was drawn under (a kind's traits are the script's).
    static WARMING_REV: std::cell::Cell<u32> = const { std::cell::Cell::new(u32::MAX) };
}

/// Which of a chunk's structures a hot path reads (`chunk_of_kind`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Few {
    /// Kinds that give light (`StructureTraits::light`, lamplight for `lit_at`).
    Lights,
    /// Gates (`known::remember_gates`).
    Gates,
}

thread_local! {
    /// Per chunk, the few structures one hot path reads, drawn from the chunk's cached list and
    /// drawn again whenever that list is (the same `Rc` or a new one) or the script changes, as
    /// `CHUNK_WARMING` is. A battle leaves remains where people fall (one structure per death,
    /// kept 48 game hours in Cullet), so a walk of the whole list grew with every death
    /// (growth-fix, 2026-11-23: the 216 gate's 30-minute run).
    /// A `BTreeMap`, not a `HashMap`: std's `RandomState::new()` advances a per-thread key at each
    /// call, so one more `HashMap` made in an instance changes the hash order of every later one
    /// (det_compare found the module's `seen_stock` ids permuted by exactly that).
    static CHUNK_FEW: RefCell<(u32, std::collections::BTreeMap<(Few, u32), (ChunkList, ChunkList)>)> = const { RefCell::new((u32::MAX, std::collections::BTreeMap::new())) };
}

/// The structures of `chunk` that `which` reads, in the chunk list's order.
pub fn chunk_few(ctx: &ReducerContext, chunk: u32, which: Few) -> ChunkList {
    let all = chunk_structures(ctx, chunk);
    let rev = scripts_rev(ctx);
    if let Some(v) = CHUNK_FEW.with(|c| {
        let c = c.borrow();
        (c.0 == rev).then(|| c.1.get(&(which, chunk)).filter(|(src, _)| Rc::ptr_eq(src, &all)).map(|(_, v)| v.clone())).flatten()
    }) {
        return v;
    }
    let v: ChunkList = match which {
        Few::Lights => {
            let sc = scripts(ctx);
            Rc::new(all.iter().filter(|s| sc.structure(&s.kind).light() > 0.0).cloned().collect())
        }
        Few::Gates => Rc::new(all.iter().filter(|s| &*s.kind == "gate").cloned().collect()),
    };
    CHUNK_FEW.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != rev {
            c.1.clear();
            c.0 = rev;
        }
        c.1.insert((which, chunk), (all, v.clone()));
    });
    v
}

/// What a chunk's cached structure list holds, in brief: its highest id and the box round its
/// rows (`noticed`'s chunk-level pass, growth-fix-2). `None` for an empty chunk.
#[derive(Clone, Copy)]
pub struct ChunkBrief {
    pub max_id: u64,
    pub lo: (f32, f32),
    pub hi: (f32, f32),
}

impl ChunkBrief {
    /// The farthest distance from `at` to any point of the box.
    pub fn farthest(&self, at: (f32, f32)) -> f32 {
        let dx = (at.0 - self.lo.0).abs().max((self.hi.0 - at.0).abs());
        let dy = (at.1 - self.lo.1).abs().max((self.hi.1 - at.1).abs());
        (dx * dx + dy * dy).sqrt()
    }

    /// The nearest distance from `at` to any point of the box (0 when `at` lies inside it).
    pub fn nearest(&self, at: (f32, f32)) -> f32 {
        let dx = (self.lo.0 - at.0).max(0.0).max(at.0 - self.hi.0);
        let dy = (self.lo.1 - at.1).max(0.0).max(at.1 - self.hi.1);
        (dx * dx + dy * dy).sqrt()
    }
}

thread_local! {
    /// Per chunk, the brief of its cached list and its `(id, index)` pairs sorted by id, drawn
    /// again whenever the list is (a `BTreeMap`: no `RandomState`, see `CHUNK_FEW`).
    static CHUNK_BRIEF: RefCell<std::collections::BTreeMap<u32, (ChunkList, Option<ChunkBrief>, Rc<Vec<(u64, usize)>>)>> = const { RefCell::new(std::collections::BTreeMap::new()) };
}

/// `chunk`'s cached structures, their brief, and `(id, index)` sorted by `id` for binary-search
/// tail scans when only a few new structures were added since a resident's last look.
pub fn chunk_brief(ctx: &ReducerContext, chunk: u32) -> (ChunkList, Option<ChunkBrief>, Rc<Vec<(u64, usize)>>) {
    let all = chunk_structures(ctx, chunk);
    if let Some((b, by_id)) = CHUNK_BRIEF.with(|c| c.borrow().get(&chunk).filter(|(src, _, _)| Rc::ptr_eq(src, &all)).map(|(_, b, idx)| (*b, idx.clone()))) {
        return (all, b, by_id);
    }
    let b = all.iter().fold(None, |b: Option<ChunkBrief>, s| {
        Some(match b {
            None => ChunkBrief { max_id: s.id, lo: (s.x, s.y), hi: (s.x, s.y) },
            Some(b) => ChunkBrief { max_id: b.max_id.max(s.id), lo: (b.lo.0.min(s.x), b.lo.1.min(s.y)), hi: (b.hi.0.max(s.x), b.hi.1.max(s.y)) },
        })
    });
    let mut by_id: Vec<(u64, usize)> = all.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
    by_id.sort_unstable_by_key(|&(id, _)| id);
    let by_id = Rc::new(by_id);
    CHUNK_BRIEF.with(|c| c.borrow_mut().insert(chunk, (all.clone(), b, by_id.clone())));
    (all, b, by_id)
}

/// [`structures_near`] of only the structures `which` reads: the same rows in the same order
/// (nearest first, a stable sort of the chunks' order), without walking or copying the rest.
pub fn few_near(ctx: &ReducerContext, at: (f32, f32), r: f32, which: Few) -> Vec<(Rc<Structure>, f32)> {
    let mut out = Vec::new();
    for c in chunks_around(at.0, at.1, r) {
        for s in chunk_few(ctx, c, which).iter() {
            let d = dist(at, (s.x, s.y));
            if d <= r {
                out.push((s.clone(), d));
            }
        }
    }
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

/// Call before inserting (`None`: any chunk) or updating (`Some(chunk)`) a resource node.
pub fn invalidate_resources(ctx: &ReducerContext, chunk: Option<u32>) {
    let t = stamp(ctx);
    CHUNK_RESOURCES.with(|c| c.borrow_mut().invalidate(t, chunk));
}

pub(crate) fn structures_revision() -> u64 {
    STRUCTURES_REVISION.with(std::cell::Cell::get)
}

/// [`invalidate_structures`] for a write to one chunk's structures only (a body's remains made
/// or gone): the other chunks' cached lists stay (growth-fix-2; every death reloaded every
/// chunk's list, the battle's crowded ones included).
pub fn invalidate_structures_in(ctx: &ReducerContext, chunk: u32) {
    STRUCTURES_REVISION.with(|revision| revision.set(revision.get().wrapping_add(1)));
    let t = stamp(ctx);
    LIGHTS_REV.with(|r| r.set(r.get().wrapping_add(1)));
    LIGHTS_WROTE.with(|w| w.set(t));
    CHUNK_LIT.with(|c| {
        let mut c = c.borrow_mut();
        if !c.is_empty() {
            c.clear();
        }
    });
    CHUNK_STRUCTURES.with(|c| c.borrow_mut().invalidate(t, Some(chunk)));
}

/// Call before inserting a structure.
pub fn invalidate_structures(ctx: &ReducerContext) {
    STRUCTURES_REVISION.with(|revision| revision.set(revision.get().wrapping_add(1)));
    let t = stamp(ctx);
    LIGHTS_REV.with(|r| r.set(r.get().wrapping_add(1)));
    LIGHTS_WROTE.with(|w| w.set(t));
    CHUNK_LIT.with(|c| {
        let mut c = c.borrow_mut();
        if !c.is_empty() {
            c.clear();
        }
    });
    CHUNK_STRUCTURES.with(|c| c.borrow_mut().invalidate(t, None));
}

/// The group label and whether this body holds writing. Only a body's observer-independent
/// metadata is cached. Name recognition is read from the observer's own indexes.
pub(crate) fn remains_label(ctx: &ReducerContext, id: u64, owner: u32) -> (Rc<str>, bool) {
    REMAINS_LABELS.with(|cache| cache.borrow_mut().get(stamp(ctx), id, || {
        let kind = ctx.db.character().id().find(owner)
            .map(|c| Rc::from(c.kind))
            .unwrap_or_else(|| Rc::from("person"));
        let readable = ctx.db.artifact().holder().filter(STRUCTURE_BIT | id)
            .any(|artifact| matches!(artifact.kind.as_str(), "tablet" | "sign"));
        (kind, readable)
    }))
}

pub(crate) fn invalidate_remains_label(ctx: &ReducerContext, id: u64) {
    STRUCTURES_REVISION.with(|revision| revision.set(revision.get().wrapping_add(1)));
    REMAINS_LABELS.with(|cache| cache.borrow_mut().invalidate(stamp(ctx), Some(id)));
}

pub fn resources_near(ctx: &ReducerContext, at: (f32, f32), r: f32) -> Vec<(ResourceNode, f32)> {
    let mut out = Vec::new();
    for c in chunks_around(at.0, at.1, r) {
        for n in chunk_resources(ctx, c).iter() {
            let d = dist(at, (n.x, n.y));
            if d <= r {
                out.push((n.clone(), d));
            }
        }
    }
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

pub fn structures_near(ctx: &ReducerContext, at: (f32, f32), r: f32) -> Vec<(Rc<Structure>, f32)> {
    // Shared rows, not copies: a battle's remains put thousands in sight (growth-fix-2).
    let mut out = Vec::new();
    for c in chunks_around(at.0, at.1, r) {
        for s in chunk_structures(ctx, c).iter() {
            let d = dist(at, (s.x, s.y));
            if d <= r {
                out.push((s.clone(), d));
            }
        }
    }
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

/// Each structure within `r` of `at`, with its distance, read in place from the chunks' cached
/// lists, in the order `structures_near` gathers them before its (stable) sort by distance.
pub fn for_structures_near(ctx: &ReducerContext, at: (f32, f32), r: f32, mut f: impl FnMut(&Structure, f32)) {
    for c in chunks_around(at.0, at.1, r) {
        for s in chunk_structures(ctx, c).iter() {
            let d = dist(at, (s.x, s.y));
            if d <= r {
                f(s, d);
            }
        }
    }
}

pub fn name_of(ctx: &ReducerContext, id: u32) -> String {
    ctx.db.character().id().find(id).map(|c| c.name).unwrap_or_else(|| format!("#{id}"))
}

/// How `observer` refers to `id`: by name when it knows it, otherwise as a stranger or by
/// kind (`crate::perception::label`: the `perceived_of` law's projection).
pub fn label_for(ctx: &ReducerContext, observer: &Character, id: u32) -> String {
    crate::perception::label(ctx, observer, id, now_ms(ctx))
}

/// How `observer` refers to `id` without visual-distance `far` blur (for out-of-sight refusals
/// and dealings whose other party walked away).
pub fn known_label(ctx: &ReducerContext, observer: &Character, id: u32) -> String {
    crate::perception::label_known(ctx, observer, id)
}

/// The same, to begin a sentence with.
pub fn known_label_cap(ctx: &ReducerContext, observer: &Character, id: u32) -> String {
    capitalized(&known_label(ctx, observer, id))
}

/// Whose a structure is, as `observer` is told it (owner-known): the owner's name when the
/// world's `owner_shown` law says so (it knows the owner's name, `perception::knows_name`, the
/// shared answer; or the structure shows its owner, its kind's `shows_owner`), else `None`, and
/// the structure is just its kind.
///
/// Where the owner stands now never matters (house-owner-label, 2026-11-12): whether one can make
/// someone out (`perceived_of`'s `far`, Cullet's `known_within`) is about the person in sight,
/// never about their house. Before, a known neighbour's house read as "someone too far away to
/// make out"'s (or "a stranger"'s) whenever its owner was away from it (docs/IDEAS_AUDITS.md §2).
/// The client names owners the same way, from `my_known_names` (`living/game/src/looks.rs`).
pub fn owner_label(ctx: &ReducerContext, observer: &Character, owner: u32, kind: &str) -> Option<String> {
    if owner == 0 {
        return None;
    }
    let t = ctx.db.character().id().find(owner)?;
    let knows = owner == observer.id || crate::perception::knows_name(ctx, observer, &t);
    let sc = scripts(ctx);
    let shows = sc.structure(kind).shows_owner;
    if !sc.owner_shown(knows, shows, kind) {
        return None;
    }
    Some(t.name)
}

/// The same, to begin a sentence with.
pub fn label_cap(ctx: &ReducerContext, observer: &Character, id: u32) -> String {
    capitalized(&label_for(ctx, observer, id))
}

/// A label to begin a sentence with.
pub fn capitalized(l: &str) -> String {
    let mut c = l.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Name for the story feed: animals carry their species.
pub fn display(ctx: &ReducerContext, id: u32) -> String {
    match ctx.db.character().id().find(id) {
        Some(c) if c.kind != "person" => format!("{} the {}", c.name, c.kind),
        Some(c) => c.name,
        None => format!("#{id}"),
    }
}

thread_local! {
    static SPECIES: std::collections::BTreeMap<String, living_rules::species::Species> =
        living_rules::species::parse(&species_json()).expect("species.json");
}

/// The species profiles: `seeds/species.json` with the seed's `species` entries merged over
/// it. build.rs merges a compiled seed's; a runtime seed's are merged here, the same way.
pub fn species_json() -> String {
    if !crate::seed::is_runtime() {
        return include_str!(concat!(env!("OUT_DIR"), "/species.json")).to_string();
    }
    fn merge(base: &mut serde_json::Value, over: &serde_json::Value) {
        match (base, over) {
            (serde_json::Value::Object(b), serde_json::Value::Object(o)) => {
                for (k, v) in o {
                    merge(b.entry(k.clone()).or_insert(serde_json::Value::Null), v);
                }
            }
            (b, o) => *b = o.clone(),
        }
    }
    let mut species: serde_json::Value = serde_json::from_str(include_str!("../../seeds/species.json")).expect("species.json");
    let seed: serde_json::Value = serde_json::from_str(&crate::seed::active()).expect("seed json");
    if let Some(over) = seed.get("species") {
        merge(&mut species, over);
    }
    species.to_string()
}

pub fn species(kind: &str) -> Option<living_rules::species::Species> {
    SPECIES.with(|s| s.get(kind).cloned())
}

/// A species' scent, if it has one (without cloning the whole profile).
pub fn scent_of(kind: &str) -> Option<living_rules::species::Scent> {
    SPECIES.with(|s| s.get(kind).and_then(|sp| sp.scent.clone()))
}

/// A body's scent in this world: its species' (`scent_of`), except that under the
/// `perceived_private_on` law (perception parity) a person has none, whatever a seed's species
/// say: smell stays an animal's sense, and no player has a view of what it smells. The law is
/// read only for a person with a scent (none in the shipped species).
pub fn scent_for(ctx: &ReducerContext, kind: &str) -> Option<living_rules::species::Scent> {
    scent_of(kind).filter(|_| kind != "person" || !laws(ctx).perceived_private_on)
}

/// The people who have died in this world (`census`, what `stats.deaths` reports), made by one
/// walk of the table where the row is missing.
pub fn dead_people(ctx: &ReducerContext) -> u32 {
    match ctx.db.census().id().find(0) {
        Some(c) => c.dead_people,
        None => census_made(ctx),
    }
}

/// Count one more dead person (`act::die_unseen`, after the character's row says it is dead).
pub fn person_died(ctx: &ReducerContext) {
    match ctx.db.census().id().find(0) {
        Some(mut c) => {
            c.dead_people += 1;
            ctx.db.census().id().update(c);
        }
        // Made by the walk, which already counts this death.
        None => {
            census_made(ctx);
        }
    }
}

fn census_made(ctx: &ReducerContext) -> u32 {
    let n = ctx.db.character().alive().filter(false).filter(|c| c.kind == "person").count() as u32;
    ctx.db.census().insert(Census { id: 0, dead_people: n });
    n
}

pub fn chronicle(ctx: &ReducerContext, now: u64, kind: &str, a: u32, b: u32, at: (f32, f32), text: String) {
    let _detail = detail_span("common.chronicle");
    // The same event repeated within two minutes becomes one entry with a count: it is looked
    // for among the newest 40 entries of those two minutes.
    let laws = laws(ctx);
    let recent = if laws.chronicle_recent { chronicle_newest(ctx, now) } else { chronicle_newest_full(ctx, now) };
    if laws.chronicle_recent && laws.chronicle_recent_check {
        let full = chronicle_newest_full(ctx, now);
        diag(|| "chronicle_recent:checked", 1);
        if full.iter().map(|c| c.id).ne(recent.iter().map(|c| c.id)) {
            diag(|| "chronicle_recent:differed", 1);
            log::error!("chronicle_recent: newest {:?} differs from the full read's {:?}", recent.iter().map(|c| c.id).collect::<Vec<_>>(), full.iter().map(|c| c.id).collect::<Vec<_>>());
        }
    }
    for mut c in recent {
        let base = c.text.rsplit_once(" (×").map(|(b, _)| b.to_string()).unwrap_or_else(|| c.text.clone());
        if c.kind == kind && c.a == a && c.b == b && base == text {
            let n = c.text.rsplit_once(" (×").and_then(|(_, r)| r.trim_end_matches(')').parse::<u32>().ok()).unwrap_or(1) + 1;
            c.text = format!("{base} (×{n})");
            c.at_ms = now;
            ctx.db.chronicle().id().update(c);
            return;
        }
    }
    ctx.db.chronicle().insert(Chronicle { id: 0, at_ms: now, kind: kind.into(), a, b, x: at.0, y: at.1, text });
}

/// The chronicle's repeat check looks at this many of its newest entries.
const CHRONICLE_MATCHED: usize = 40;
/// It looks back this far.
const CHRONICLE_BACK_MS: u64 = 120_000;

/// The newest `CHRONICLE_MATCHED` entries of the last `CHRONICLE_BACK_MS`, newest first, read
/// whole: every row of the window (`chronicle_recent` off, and its check).
fn chronicle_newest_full(ctx: &ReducerContext, now: u64) -> Vec<Chronicle> {
    let all: Vec<Chronicle> = ctx.db.chronicle().at_ms().filter(now.saturating_sub(CHRONICLE_BACK_MS)..).collect();
    all.into_iter().rev().take(CHRONICLE_MATCHED).collect()
}

/// The same entries, read from the newest end (docs/BATTLE_SCALE.md, battle-exact-2 E): the last
/// second first, then 4 s, 16 s and the whole window, until the read holds `CHRONICLE_MATCHED`
/// entries from before this moment.
///
/// "Newest" is the order of the index range read inside this tick's transaction. In SpacetimeDB
/// 2.14.1 that read gives the rows written in this transaction (this tick's entries and repeats,
/// all at `now`) apart from the committed ones, not merged by `at_ms`; the full read's last 40
/// were found to include an older committed row where a narrow read held fewer than 40 committed
/// rows (verify-core `chronicle_recent`). Rows with `at_ms` before `now` are committed, and the
/// committed rows of a later start are the tail of the whole window's. So a narrow read holding at
/// least 40 of them has the whole read's last 40, whichever side this tick's rows come
/// (`chronicle_recent_check` compares them).
fn chronicle_newest(ctx: &ReducerContext, now: u64) -> Vec<Chronicle> {
    for back in [1_000, 4_000, 16_000] {
        let from = now.saturating_sub(back);
        if from <= now.saturating_sub(CHRONICLE_BACK_MS) {
            break;
        }
        let rows: Vec<Chronicle> = ctx.db.chronicle().at_ms().filter(from..).collect();
        if rows.iter().filter(|c| c.at_ms < now).count() >= CHRONICLE_MATCHED {
            diag(|| "chronicle_recent:narrow", 1);
            return rows.into_iter().rev().take(CHRONICLE_MATCHED).collect();
        }
    }
    diag(|| "chronicle_recent:whole", 1);
    chronicle_newest_full(ctx, now)
}

thread_local! {
    /// Bystanders' wakes (docs/BATTLE_SCALE.md, fix 3): when each was last woken by what it saw,
    /// and when a wake held back since is due.
    static BYSTANDER: RefCell<std::collections::HashMap<u32, (u64, Option<u64>)>> = RefCell::new(std::collections::HashMap::new());
}

/// Wake `id`, a bystander of what it just saw (not party to it): at once unless it was woken by
/// what it saw within `witness_wake_ms`, else when that window ends (`due_bystander_wakes`). A
/// party to the event is woken by `wake`, at once.
#[track_caller]
pub fn wake_bystander(ctx: &ReducerContext, id: u32, now: u64) {
    let l = laws(ctx);
    // The `fighter_bystander_wakes` law (on as shipped; docs/BATTLE_LAWS.md (c), COMBAT_PHASE.md
    // "Part B"): off, one on the combat cadence turns to it at its own next cadence evaluation.
    if !l.fighter_bystander_wakes && on_cadence(ctx, id, now) {
        diag(|| "wake:fighter_left_to_cadence", 1);
        return;
    }
    let ms = l.witness_wake_ms as u64;
    if ms == 0 {
        wake(ctx, id);
        return;
    }
    let now_wake = BYSTANDER.with(|b| {
        let mut b = b.borrow_mut();
        let e = b.entry(id).or_insert((0, None));
        if e.0 == 0 || now.saturating_sub(e.0) >= ms {
            *e = (now, None);
            true
        } else {
            e.1.get_or_insert(e.0 + ms);
            false
        }
    });
    if now_wake {
        wake(ctx, id);
    } else {
        diag(|| "wake:deferred", 1);
    }
}

/// The bystanders whose held-back wake is due: woken now (each tick, before the wakes), in id
/// order rotated by the tick (`tick` mod how many are due), so no one is always woken first.
pub fn due_bystander_wakes(ctx: &ReducerContext, now: u64, tick: u64) {
    let due: Vec<u32> = BYSTANDER.with(|b| {
        let mut b = b.borrow_mut();
        let mut out = Vec::new();
        b.retain(|id, (last, pending)| {
            if pending.is_some_and(|t| t <= now) {
                out.push(*id);
                *last = now;
                *pending = None;
            }
            pending.is_some() || now.saturating_sub(*last) < 60_000
        });
        out
    });
    // By id: the map's own order is the hasher's, which on wasm32 comes from memory addresses and
    // so differs between builds; the order of these wakes is the order the woken are evaluated in
    // this tick (docs/COMBAT_PHASE.md, "Step 3 results"). Those evaluated first act first, so the
    // start turns with the tick: in id order alone the lowest ids would always go first. The
    // turn depends on the tick count alone, the same in every build ("Wake order").
    let mut due = due;
    due.sort_unstable();
    let start = wake_rotation(tick, due.len());
    if laws(ctx).det_clock && !due.is_empty() {
        log::info!("det wakes tick={tick} due={due:?} start={start}");
    }
    due.rotate_left(start);
    let to_cadence = !laws(ctx).fighter_bystander_wakes;
    for id in due {
        if to_cadence && on_cadence(ctx, id, now) {
            diag(|| "wake:fighter_left_to_cadence", 1);
            continue;
        }
        diag(|| "wake:due", 1);
        wake(ctx, id);
    }
}

/// Whether `id` is on the combat cadence through at least the next cadence evaluation: in a fight
/// (`fast_until`) for another `combat_every_ticks` ticks' worth of time, so the cadence will
/// evaluate it (`tick`'s `tick.combat`).
fn on_cadence(ctx: &ReducerContext, id: u32, now: u64) -> bool {
    let ahead = laws(ctx).combat_every_ticks() * 1000 / 60 + 1;
    ctx.db.mind_state().id().find(id).is_some_and(|m| m.fast_until >= now + ahead)
}

/// Where tick `tick`'s delivery of `n` due wakes starts in their id order: `tick` mod `n`. A
/// build with `LIVING_DET_NOROTATE` set at compile time starts at 0 (id order, as before), the
/// control for the comparison that the rotation changes only the order (det_compare).
fn wake_rotation(tick: u64, n: usize) -> usize {
    if n < 2 || option_env!("LIVING_DET_NOROTATE").is_some() {
        return 0;
    }
    (tick % n as u64) as usize
}

/// Where tick `tick` starts a turn over `n` in id order: `tick` mod `n` (the players' sweeps,
/// `perception::sweep`).
pub fn tick_rotation(tick: u64, n: usize) -> usize {
    if n < 2 {
        return 0;
    }
    (tick % n as u64) as usize
}

/// While profiling, each wake is counted under where it was asked from (`wake@act.rs:1540`).
#[track_caller]
pub fn wake(ctx: &ReducerContext, id: u32) {
    diag(|| "wake", 1);
    let at = std::panic::Location::caller();
    diag(|| format!("wake@{}:{}", at.file().rsplit('/').next().unwrap_or(""), at.line()), 1);
    if ctx.db.wake().id().find(id).is_none() {
        ctx.db.wake().insert(Wake { id });
    }
}

/// Whether two routine names mean the same routine ("stay_safe" is "Stay safe").
pub fn same_routine(a: &str, b: &str) -> bool {
    living_rules::normalize::routine_name(a) == living_rules::normalize::routine_name(b)
}

/// A trap's catch: meat gathers in it over time (the rules say how often and how much it
/// holds). `built_ms` marks the last catch counted.
pub fn trap_catch(ctx: &ReducerContext, s: &Structure, now: u64) {
    let sc = scripts(ctx);
    let every = sc.trap_every_ms() as u64;
    if every == 0 {
        return;
    }
    let n = now.saturating_sub(s.built_ms) / every;
    if n == 0 {
        return;
    }
    let holds = sc.num_of("trap_holds", "meat", 3.0) as u32;
    let owner = crate::tables::STRUCTURE_BIT | s.id;
    let add = (n as u32).min(holds.saturating_sub(inv_count(ctx, owner, "meat")));
    if add > 0 {
        inv_add(ctx, owner, "meat", add);
    }
    let mut t = s.clone();
    t.built_ms += n * every;
    ctx.db.structure().id().update(t);
}

/// Every creature within `r` of `at` as [`creatures_near`] gathers them, in the order gathered
/// (chunk by chunk), not sorted: `creatures_near` is this, sorted by distance with a stable sort.
/// For a reader that wants only the nearest few (`perception::Sensing`, docs/COMBAT_PHASE.md step 3).
pub fn creatures_near_gathered(ctx: &ReducerContext, at: (f32, f32), r: f32, now: u64) -> Vec<NearCreature> {
    let chunks = chunks_around(at.0, at.1, r);
    let lists: Vec<Rc<Vec<CachedBody>>> = chunks.iter().map(|c| chunk_bodies(ctx, *c, now)).collect();
    let mut out = Vec::with_capacity(lists.iter().map(|l| l.len()).sum());
    for list in &lists {
        for (id, kind, p, h) in list.iter() {
            let d = dist(at, *p);
            if d <= r {
                out.push(NearCreature { id: *id, kind: kind.clone(), pos: *p, dist: d, facing: *h });
            }
        }
    }
    out
}

/// The key that orders a gathered creature as [`creatures_near`]'s stable sort by distance does:
/// its distance as `f32::total_cmp` orders it, then its place in the gathered order.
pub fn nearest_key(d: f32, i: usize) -> u64 {
    let b = d.to_bits() as i32;
    let t = b ^ ((((b >> 31) as u32) >> 1) as i32);
    ((((t as u32) ^ 0x8000_0000) as u64) << 32) | i as u64
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn no_uncached_script_laws_calls() {
        use std::{collections::BTreeMap, fs, path::Path};

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let allowed = BTreeMap::from([
            ("common.rs".to_owned(), 1), // laws: cache fill
            ("floor.rs".to_owned(), 1),  // check
            ("lib.rs".to_owned(), 6),    // init (1), install (4), set_world_law (1)
        ]);

        let mut found = BTreeMap::new();
        let mut dirs = vec![root.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if entry.file_type().unwrap().is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    let source = fs::read_to_string(&path).unwrap();
                    let production = source.split("#[cfg(test)]").next().unwrap_or("");
                    let count = production
                        .lines()
                        .map(|line| line.split("//").next().unwrap_or(""))
                        .filter(|line| {
                            [".laws()", ".laws_with(", ".law_names("]
                                .iter()
                                .any(|call| line.contains(call))
                        })
                        .count();
                    if count != 0 {
                        let relative = path.strip_prefix(&root).unwrap();
                        let name = relative
                            .iter()
                            .map(|part| part.to_str().unwrap())
                            .collect::<Vec<_>>()
                            .join("/");
                        found.insert(name, count);
                    }
                }
            }
        }

        assert_eq!(
            found, allowed,
            "Uncached script law call counts changed: use common::laws(ctx) instead."
        );
    }

    #[test]
    fn ordered_write_cache_reloads_after_dirty_tx_rollback() {
        let mut c: OrderedWriteCache<u32, u32> = OrderedWriteCache::new(4);
        // Clean tx 10: populates committed value 1.
        assert_eq!(c.get(10, 1, || 100), 100);
        // Tx 20 writes key 1, reads uncommitted value 200, then rolls back.
        c.invalidate(20, Some(1));
        assert_eq!(c.get(20, 1, || 200), 200);
        // Tx 20 same-tx read sees uncommitted 200.
        assert_eq!(c.get(20, 1, || panic!("same-tx should hit")), 200);
        // Tx 30 after rollback must reload committed 100, never keep 200.
        assert_eq!(c.get(30, 1, || 100), 100);
        // Tx 40 hits committed 100.
        assert_eq!(c.get(40, 1, || panic!("committed entry should hit")), 100);
    }

    #[test]
    fn sleeping_invalidation_handles_stale_dirty_tag_across_two_rollbacks() {
        let mut c: OrderedWriteCache<(), Rc<Vec<u32>>> = OrderedWriteCache::new(4);
        // Committed DB has [7] sleeping.
        assert_eq!(*c.get(10, (), || Rc::new(vec![7])), vec![7]);
        // Tx 20 ends 7's sleep, reads [], then rolls back (DB still has [7]).
        c.invalidate(20, None);
        assert!(c.get(20, (), || Rc::new(vec![])).is_empty());
        // Tx 30 ends 7's sleep BEFORE reading and rolls back too.
        c.invalidate(30, None);
        assert!(c.get(30, (), || Rc::new(vec![])).is_empty());
        // Tx 40 MUST reload committed [7], never persist [].
        assert_eq!(*c.get(40, (), || Rc::new(vec![7])), vec![7]);
    }

    #[test]
    fn invalidate_law_rev_clears_senses_plan_and_base() {
        SENSES_PLAN.with(|p| *p.borrow_mut() = (1, 2, SensesPlan::Simple { inv_keys: Rc::from([]), gaze: true }));
        SENSES_BASE.with(|b| {
            b.borrow_mut().insert((1, 2, false, 0, 1), living_rules::script::Senses::round(30.0, 20.0));
        });
        invalidate_law_rev();
        SENSES_PLAN.with(|p| {
            let p = p.borrow();
            assert_eq!(p.0, u32::MAX);
            assert_eq!(p.1, u32::MAX);
            assert!(matches!(p.2, SensesPlan::General));
        });
        SENSES_BASE.with(|b| assert!(b.borrow().is_empty()));
    }
}
