//! What a character perceives (docs/PERCEPTION.md): the one sight rule, what an observer
//! perceives of another character, and what a human player's client may receive.
//!
//! - **The sight rule** ([`in_sight`]): within the observer's sight (the script's per-creature
//!   `senses` law: day, night, a torch; `common::sight_for`) and with a clear sight line (`Map::sight_clear`: walls, rock and
//!   shut gates hide). Players' perceived sets, minds' percepts and scenes, behaviour graphs and
//!   the combat feed all see by it.
//! - **What an observer perceives of a target** ([`project`]): the target's record through the
//!   script's `perceived_of(p)` law, which decides from what the observer knows and can do (a
//!   known name, its know-how, what a skill use such as `appraise` revealed) which fields it
//!   gets and how precisely: the name or a label, health as a band or exact. The law's answer
//!   depends only on a small input (`RegardIn`), so it is cached by that input and runs a few
//!   times per script revision. Minds' percepts and scenes and players' views use the same
//!   projection, so a mind and a player know the same things about the same target.
//! - **The perceived set.** Every [`SWEEP_MS`] the authority works out, for each living
//!   character a person controls, which creatures it sees. A creature already seen stays seen
//!   until it is the `keep_seen_m` law beyond sight, so one at the edge does not flicker. The answer
//!   is kept as `perceived` rows (private), written only when someone comes into or goes out of
//!   sight, and its projections as `projected` rows (private), written when a creature comes
//!   into sight and when its projection changes (whom the viewer knows, a reveal, a band).
//! - **The views.** `seen_*` return the rows of the perceived creatures and of the player's own
//!   living character (its body is part of the scene); `seen_characters` returns the
//!   projections, `seen_fighters` the moves with the projected band. `my_*` return the player's
//!   own state. Every view reads through point lookups only (`character.controller`,
//!   `perceived.viewer`, `projected.viewer`, primary keys, `*.actor`, `inventory.owner`,
//!   `experience.observer`): 2.14.1 records a point lookup as that key in the view's read set,
//!   but any range scan as a read of the whole table, which would re-run the view on every write.
//! - **The moving-body stream** is the narrow [`Motion`] row: what a client draws, without the
//!   path, the chunk or the kind (a creature's kind is on its projection).
//!
//! Spatial perception is enforced here, on the authority. The views are re-run by the server,
//! inside the transaction that wrote what they read, whenever a row they read changes, so the
//! cost grows with players × updates of what each perceives (measured in docs/PERCEPTION.md).

use crate::common::{self, pos, NearCreature};
use crate::tables::*;
use living_rules::map::Map;
use living_rules::combat::HealthSeen;
use living_rules::script::{Precision, Regard, RegardIn, Scripts};
use spacetimedb::rand::Rng;
use spacetimedb::{Identity, ReducerContext, SpacetimeType, Table, ViewContext};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// A multiplicative hash for the sweep's own maps of ids (docs/COMBAT_PHASE.md, step 2): the
/// default SipHash costs several times more per lookup, and the keys are not chosen by anyone.
/// Only for maps whose order of iteration decides no row's content (lookups, and loops whose
/// effects do not depend on order: at most the order of deletes).
#[derive(Default)]
pub(crate) struct IdHasher(u64);

impl std::hash::Hasher for IdHasher {
    fn finish(&self) -> u64 {
        // The product's high half folded into the low: the table picks buckets by the low bits.
        self.0 ^ (self.0 >> 32)
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0.rotate_left(5) ^ *b as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }
    fn write_u32(&mut self, v: u32) {
        self.0 = (self.0.rotate_left(5) ^ v as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }
}

type IdBuild = std::hash::BuildHasherDefault<IdHasher>;
type IdMap<K, V> = HashMap<K, V, IdBuild>;
type IdSet<K> = HashSet<K, IdBuild>;

/// How often each player's perceived set is worked out again (ms), staggered by character.
pub const SWEEP_MS: u64 = 200;

/// How many phases the sweeps fall in, [`SWEEP_MS`] / this apart. More spreads a crowd's sweeps
/// over more ticks; but players swept in one tick share its chunk-body cache, and each tick that
/// sweeps fills it afresh (cullet-sweep at 216 players: plan-test's sweep cost 44 ms/s in one
/// phase, 61 in four, 79 in one per tick; the largest tick's share 10, 5.3 and 3.5 ms).
const SWEEP_GROUPS: u64 = 12;

/// A body's current motion segment as clients draw it (see `Body`): from `(x, y)` facing
/// `heading` at `t_ms`, moving at velocity `(vx, vy)`, turning at `turn` rad/s for `turn_s`
/// seconds, until `next_ms` (the segment's end, when steering looks again; `u64::MAX` at
/// rest). `speed` is the cruising speed of the movement under way, which tells its gait
/// (a walk, or a run at the creature's `motion` law's `run` times a walk). About 52 B against the `body`
/// row's 70 B plus 16 B per path corner.
#[derive(SpacetimeType, Clone, Debug, PartialEq)]
pub struct Motion {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub t_ms: u64,
    pub vx: f32,
    pub vy: f32,
    pub heading: f32,
    pub turn: f32,
    pub turn_s: f32,
    pub next_ms: u64,
    pub speed: f32,
}

impl From<&Body> for Motion {
    fn from(b: &Body) -> Self {
        Self { id: b.id, x: b.x, y: b.y, t_ms: b.t_ms, vx: b.vx, vy: b.vy, heading: b.heading, turn: b.turn, turn_s: b.turn_s, next_ms: b.next_ms, speed: b.speed }
    }
}

/// A body's motion segment as clients receive it (`seen_bodies`, `my_body`): the travel
/// segment of [`Motion`] (where the legs go: `heading`, `turn`, `turn_s`) and the facing
/// segment (where the head and chest look) as an offset from the travel heading: `face_off`
/// radians at `t_ms`, turning at `face_turn` rad/s for the first `face_turn_s` seconds, then
/// held. Facing at time t is `steer::facing(heading_at(t), face_off, face_turn, face_turn_s,
/// t - t_ms)`, the function the authority's facing sight uses. 64 B. `Motion` itself stays as
/// it is: it is stored in `motion_seen`, and a column's type may not change in place
/// (automatic migrations), so the facing is appended there as its own columns.
#[derive(SpacetimeType, Clone, Debug, PartialEq)]
pub struct Moving {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub t_ms: u64,
    pub vx: f32,
    pub vy: f32,
    pub heading: f32,
    pub turn: f32,
    pub turn_s: f32,
    pub next_ms: u64,
    pub speed: f32,
    pub face_off: f32,
    pub face_turn: f32,
    pub face_turn_s: f32,
    /// Running now (`body.running`): the gait to draw, for any controller.
    pub running: bool,
}

/// A `Moving` without its id: the public motion copies' column (`seen_body_copy.seg`), whose row
/// names the creature in `body` (battle-views' slim row).
#[derive(SpacetimeType, Clone, Debug, PartialEq)]
pub struct Segment {
    pub x: f32,
    pub y: f32,
    pub t_ms: u64,
    pub vx: f32,
    pub vy: f32,
    pub heading: f32,
    pub turn: f32,
    pub turn_s: f32,
    pub next_ms: u64,
    pub speed: f32,
    pub face_off: f32,
    pub face_turn: f32,
    pub face_turn_s: f32,
    pub running: bool,
}

impl Segment {
    pub fn of(m: &Moving) -> Self {
        Self { x: m.x, y: m.y, t_ms: m.t_ms, vx: m.vx, vy: m.vy, heading: m.heading, turn: m.turn, turn_s: m.turn_s, next_ms: m.next_ms, speed: m.speed, face_off: m.face_off, face_turn: m.face_turn, face_turn_s: m.face_turn_s, running: m.running }
    }
    pub fn moving(&self, id: u32) -> Moving {
        Moving { id, x: self.x, y: self.y, t_ms: self.t_ms, vx: self.vx, vy: self.vy, heading: self.heading, turn: self.turn, turn_s: self.turn_s, next_ms: self.next_ms, speed: self.speed, face_off: self.face_off, face_turn: self.face_turn, face_turn_s: self.face_turn_s, running: self.running }
    }
}

impl From<&Body> for Moving {
    fn from(b: &Body) -> Self {
        Self { id: b.id, x: b.x, y: b.y, t_ms: b.t_ms, vx: b.vx, vy: b.vy, heading: b.heading, turn: b.turn, turn_s: b.turn_s, next_ms: b.next_ms, speed: b.speed, face_off: b.face_off, face_turn: b.face_turn, face_turn_s: b.face_turn_s, running: b.running }
    }
}

impl MotionSeen {
    pub fn of(id: u64, viewer: Identity, b: &Body) -> Self {
        Self { id, viewer, motion: Motion::from(b), face_off: b.face_off, face_turn: b.face_turn, face_turn_s: b.face_turn_s, running: b.running }
    }
    /// The row holding `m` (a public copy moved back, `frame::all_private`).
    pub fn with(id: u64, viewer: Identity, m: &Moving) -> Self {
        let mut row = Self { id, viewer, motion: Motion { id: 0, x: 0.0, y: 0.0, t_ms: 0, vx: 0.0, vy: 0.0, heading: 0.0, turn: 0.0, turn_s: 0.0, next_ms: 0, speed: 0.0 }, face_off: 0.0, face_turn: 0.0, face_turn_s: 0.0, running: false };
        row.set(m);
        row
    }
    pub fn moving(&self) -> Moving {
        let m = &self.motion;
        Moving { id: m.id, x: m.x, y: m.y, t_ms: m.t_ms, vx: m.vx, vy: m.vy, heading: m.heading, turn: m.turn, turn_s: m.turn_s, next_ms: m.next_ms, speed: m.speed, face_off: self.face_off, face_turn: self.face_turn, face_turn_s: self.face_turn_s, running: self.running }
    }
    /// Write `m` into this row (the motion and the facing columns).
    pub fn set(&mut self, m: &Moving) {
        self.motion = Motion { id: m.id, x: m.x, y: m.y, t_ms: m.t_ms, vx: m.vx, vy: m.vy, heading: m.heading, turn: m.turn, turn_s: m.turn_s, next_ms: m.next_ms, speed: m.speed };
        self.face_off = m.face_off;
        self.face_turn = m.face_turn;
        self.face_turn_s = m.face_turn_s;
        self.running = m.running;
    }
}

/// What a player perceives of a character in its scene (the `perceived_of` law's projection
/// of the character's record; its own character included). No controller, no home, no
/// parents: what anyone looking would see, and what this viewer knows.
#[derive(SpacetimeType, Clone, Debug, PartialEq)]
pub struct SeenCharacter {
    pub id: u32,
    /// The name when the viewer knows it, else empty.
    pub name: String,
    /// How the viewer refers to it: the name, or `a stranger`, `a child`, `a wolf`.
    pub label: String,
    pub kind: String,
    /// Life stage: 0 infant, 1 child, 2 adult, 3 elder.
    pub stage: u8,
    /// Build (`giants`, `small_folk`, or empty for the common one) and dress style, from the
    /// settlement the character lives in.
    pub folk: String,
    pub style: String,
    /// It is the viewer's own character.
    pub own: bool,
    /// Health band (4 unhurt … 0 barely standing; 255 not perceived), and exact health when
    /// the law grants it (else -1).
    pub band: u8,
    pub hp: f32,
    pub max_hp: f32,
    /// The line key of the person's look (`lk_` and 16 hex digits) for anyone the viewer sees,
    /// near or far, its own character included: the client draws the line its book holds under
    /// it. "" for animals and for a person with no look (a world from before looks).
    pub look: String,
}

/// A standing trade offer my living character is a party to (`my_offers`). `from` gives
/// `give_qty` `give_item` to `to` for `want_qty` `want_item`; both are character ids, which
/// the client names through `seen_characters` (no name here: the caller may not know it).
/// `incoming` is true when it is addressed to me (I may `accept` it toward `from`), false
/// when it is mine. It can be accepted until `until_ms` (world time, ms since the Unix epoch,
/// the clock of `experience.at_ms`); the row goes within a second after.
#[derive(SpacetimeType, Clone, Debug, PartialEq)]
pub struct MyOffer {
    pub id: u64,
    pub incoming: bool,
    pub from: u32,
    pub to: u32,
    pub give_item: String,
    pub give_qty: u32,
    pub want_item: String,
    pub want_qty: u32,
    pub at_ms: u64,
    pub until_ms: u64,
}

/// A family member of my living character (`my_kin`): its parents (`parent_a`/`parent_b`), its
/// children (`character.parent_a`/`parent_b`), and its partner (the other parent of its youngest
/// child, as `Target::Partner` and minds' scenes define it). Character ids and relation role only
/// (`"parent"`, `"child"`, or `"partner"`); names come from `my_known_names`, and nothing of an
/// unseen relative's health, position or whether they still live is exposed.
#[derive(SpacetimeType, Clone, Debug, PartialEq)]
pub struct MyKin {
    pub id: u32,
    pub relation: String,
}

/// A standing courting / family offer my living character is a party to (`my_bond_offers`).
/// `incoming` is true when addressed to me (`to == me`; I may `conceive` toward `from` to accept),
/// false when made by me (`from == me`). Character ids only (no names: the caller may not know
/// them; names come from `seen_characters` / `my_known_names`).
#[derive(SpacetimeType, Clone, Debug, PartialEq)]
pub struct MyBondOffer {
    pub id: u64,
    pub incoming: bool,
    pub from: u32,
    pub to: u32,
    pub at_ms: u64,
}

/// The community my living character belongs to (`my_community`), if any: its id, name,
/// founder, founded time, home coordinates, and when my character joined (`since_ms`).
#[derive(SpacetimeType, Clone, Debug, PartialEq)]
pub struct MyCommunity {
    pub id: u32,
    pub name: String,
    pub founder: u32,
    pub founded_ms: u64,
    pub home_x: f32,
    pub home_y: f32,
    pub since_ms: u64,
}

// ---- the one sight rule ------------------------------------------------------------------

/// The one sight rule: whether `observer`, its eye at `eye` and its body facing `heading`, sees
/// `at` (`dist` away), where creature `target` stands (0: a place, no light on it). Its own
/// senses now (the `senses` law: sight, and a field when the world's `fov_on` law is on), the
/// light on the target (the `glow` law, which shows it only within the field) and a clear sight
/// line, decided by `living_rules::sight::sees`, the function the game client calls too.
/// `kept`: the target is already seen (the keep margins on distance and angle). Players'
/// perceived sets, minds' percepts and scenes, behaviour graphs, witnesses, the combat feed and
/// a player's aimed act all see by this.
/// Whether `eye` (facing `heading`, with `senses`) sees `at` (`dist` away) when the target's glow
/// is in `[0.0, max_glow]`, asking `glow` only when unlit sight (`0.0`) says false and `max_glow`
/// says true. Calls `off_facing` at most once.
#[allow(clippy::too_many_arguments)]
fn sees_lazy_glow(
    map: &Map,
    eye: (f32, f32),
    heading: f32,
    at: (f32, f32),
    dist: f32,
    senses: &living_rules::sight::Senses,
    max_glow: f32,
    kept: Option<f32>,
    glow: impl FnOnce() -> f32,
) -> bool {
    let keep = kept.unwrap_or(0.0);
    let in_reach = match senses.field {
        None => {
            if dist <= senses.bound(senses.sight + keep) {
                true
            } else if max_glow > 0.0 && dist <= senses.bound(senses.sight.max(max_glow) + keep) {
                let g = glow();
                g > 0.0 && dist <= senses.bound(senses.sight.max(g) + keep)
            } else {
                false
            }
        }
        Some(f) => {
            if dist <= senses.bound(f.near_m.min(senses.sight) + keep) {
                true
            } else {
                let off = living_rules::sight::off_facing(eye, heading, at);
                if dist <= living_rules::sight::reach(senses, off, 0.0, kept) {
                    true
                } else if max_glow > 0.0 && dist <= living_rules::sight::reach(senses, off, max_glow, kept) {
                    let g = glow();
                    g > 0.0 && dist <= living_rules::sight::reach(senses, off, g, kept)
                } else {
                    false
                }
            }
        }
    };
    in_reach && map.sight_clear(eye, at)
}

#[allow(clippy::too_many_arguments)]
pub fn in_sight(ctx: &ReducerContext, map: &Map, observer: u32, eye: (f32, f32), heading: f32, target: u32, at: (f32, f32), dist: f32, w: &World, now: u64, kept: bool) -> bool {
    let senses = common::senses_of(ctx, observer, w, now);
    let max_glow = if target != 0 {
        senses.gaze.map_or_else(|| common::scripts(ctx).reach().glow, |g| g.glow)
    } else {
        0.0
    };
    let keep = kept.then(|| common::laws(ctx).keep_seen_m);
    sees_lazy_glow(map, eye, heading, at, dist, &senses, max_glow, keep, || common::glow_of(ctx, target, w, now))
}

/// Same as [`in_sight`] with `kept = false`, sharing `target`'s resolved glow across a loop of
/// observers (`target_glow` stays `None` until an observer whose gaze allows glow asks for it).
#[allow(clippy::too_many_arguments)]
pub fn in_sight_with_glow(
    ctx: &ReducerContext,
    map: &Map,
    observer: u32,
    eye: (f32, f32),
    heading: f32,
    target: u32,
    at: (f32, f32),
    dist: f32,
    w: &World,
    now: u64,
    target_glow: &mut Option<f32>,
) -> bool {
    let senses = common::senses_of(ctx, observer, w, now);
    let glow = if target != 0 && senses.gaze.is_none_or(|gaze| gaze.glow > 0.0) {
        *target_glow.get_or_insert_with(|| common::glow_of(ctx, target, w, now))
    } else {
        0.0
    };
    living_rules::sight::sees(map, eye, heading, at, dist, &senses, glow, None)
}

/// Same as [`in_sight_with_glow`] using a hoisted [`common::SensesReader`] across an onlooker loop.
#[allow(clippy::too_many_arguments)]
pub fn in_sight_with_readers(
    ctx: &ReducerContext,
    map: &Map,
    senses_reader: &common::SensesReader,
    observer: u32,
    eye: (f32, f32),
    heading: f32,
    target: u32,
    at: (f32, f32),
    dist: f32,
    w: &World,
    now: u64,
    target_glow: &mut Option<f32>,
) -> bool {
    let senses = senses_reader.senses_of(ctx, observer, w);
    let glow = if target != 0 && senses.gaze.is_none_or(|gaze| gaze.glow > 0.0) {
        *target_glow.get_or_insert_with(|| common::glow_of(ctx, target, w, now))
    } else {
        0.0
    };
    living_rules::sight::sees(map, eye, heading, at, dist, &senses, glow, None)
}

/// Whether character `observer` sees creature `target` where it stands now (its own sight, the
/// light on the target, a clear line). Itself it always sees; without either body, no.
pub fn sees_creature(ctx: &ReducerContext, observer: u32, target: u32, now: u64) -> bool {
    if observer == target {
        return true;
    }
    let (Some(eye), Some(t)) = (ctx.db.body().id().find(observer), ctx.db.body().id().find(target)) else { return false };
    let (e, at) = (pos(&eye, now), pos(&t, now));
    in_sight(ctx, &common::map(ctx), observer, e, common::facing_at(&eye, now), target, at, common::dist(e, at), &common::world(ctx), now, false)
}

/// Whether character `id`, its body `eye`, sees the place `at` now.
pub fn sees(ctx: &ReducerContext, id: u32, eye: &Body, at: (f32, f32), w: &World, map: &Map, now: u64) -> bool {
    let e = pos(eye, now);
    in_sight(ctx, map, id, e, common::facing_at(eye, now), 0, at, common::dist(e, at), w, now, false)
}

/// What character `id` at `at` sees now and what it hears but does not see, from one gather of
/// the creatures round it, nearest first, itself excluded. Seen: within its sight (`sight`, its
/// `senses` law's now) or the `glow` of a light on them (a carried torch, lamplight), within its
/// field when the world's law turns it on, with a clear line. Heard: only while it has a field,
/// within its hearing and not seen ([`heard`] for one that has no scene to share).
pub fn sensed(ctx: &ReducerContext, id: u32, at: (f32, f32), now: u64) -> (Vec<NearCreature>, Vec<NearCreature>) {
    Sensing::sorted(ctx, id, at, now).all(ctx, now)
}

/// What a body senses, worked out as far as it is asked (docs/BATTLE_SCALE.md, scene-lazy): every
/// creature within its gathering radius (or its hearing, while sight has a field), nearest first,
/// each tested by the sight rule only when a reader comes to it. `all` tests every one and gives
/// `sensed`'s lists; `first` and `by_id` test only as far as their answer needs, in the same
/// order and by the same test, so they give what `all`'s seen list would.
///
/// The candidates are put in order only as far as a reader goes (docs/COMBAT_PHASE.md, step 3): a
/// fighter's `first` usually stops at the nearest few of a crowd of 100–250. The order is the one
/// `common::creatures_near`'s stable sort by distance gives (`common::nearest_key`); [`sensed`]
/// (the `scene_lazy_check` reference) still sorts all at once.
pub struct Sensing {
    /// As gathered (`common::creatures_near_gathered`), itself left out; not sorted.
    cands: Vec<NearCreature>,
    /// Candidates nearest first, as far as asked (indices into `cands`).
    order: Vec<u32>,
    /// The rest, smallest `nearest_key` first; made at the first reader that goes past `order`.
    rest: Option<std::collections::BinaryHeap<std::cmp::Reverse<u64>>>,
    /// Per candidate: 0 not yet tested, 1 seen, 2 not seen.
    seen: Vec<u8>,
    at: (f32, f32),
    heading: f32,
    gather: f32,
    hearing: f32,
    max_glow: f32,
    senses: living_rules::script::Senses,
    map: Rc<Map>,
    w: World,
}

impl Sensing {
    pub fn new(ctx: &ReducerContext, id: u32, at: (f32, f32), now: u64) -> Sensing {
        Self::make(ctx, id, at, now, false)
    }

    /// All the candidates sorted at once (`creatures_near`), as before step 3: `sensed`'s, the
    /// reference the lazy order is checked against.
    fn sorted(ctx: &ReducerContext, id: u32, at: (f32, f32), now: u64) -> Sensing {
        Self::make(ctx, id, at, now, true)
    }

    fn make(ctx: &ReducerContext, id: u32, at: (f32, f32), now: u64, sorted: bool) -> Sensing {
        let map = common::map(ctx);
        let w = common::world(ctx);
        let senses = common::senses_of(ctx, id, &w, now);
        let (gather, lit) = common::gather_radius(ctx, &senses, 0.0);
        let max_glow = if lit { senses.gaze.map_or_else(|| common::scripts(ctx).reach().glow, |g| g.glow) } else { 0.0 };
        // Facing matters only with a field (one body lookup then), and only then is anything heard.
        let field = senses.field.is_some();
        let heading = if field { ctx.db.body().id().find(id).map_or(0.0, |b| common::facing_at(&b, now)) } else { 0.0 };
        let hearing = if field { senses.hearing } else { 0.0 };
        let r = gather.max(hearing);
        let (cands, order): (Vec<NearCreature>, Vec<u32>) = if sorted {
            let cands: Vec<NearCreature> = common::creatures_near(ctx, at, r, now).into_iter().filter(|c| c.id != id).collect();
            let order = (0..cands.len() as u32).collect();
            (cands, order)
        } else {
            let mut cands = common::creatures_near_gathered(ctx, at, r, now);
            cands.retain(|c| c.id != id);
            (cands, Vec::new())
        };
        let seen = vec![0; cands.len()];
        Sensing { cands, order, rest: None, seen, at, heading, gather, hearing, max_glow, senses, map, w }
    }

    /// The `k`-th nearest candidate (an index into `cands`), ordering only as far as `k`.
    fn nth(&mut self, k: usize) -> Option<usize> {
        if k >= self.cands.len() {
            return None;
        }
        if self.order.len() <= k {
            let cands = &self.cands;
            let rest = self.rest.get_or_insert_with(|| cands.iter().enumerate().map(|(i, c)| std::cmp::Reverse(common::nearest_key(c.dist, i))).collect());
            while self.order.len() <= k {
                let std::cmp::Reverse(key) = rest.pop()?;
                self.order.push(key as u32);
            }
        }
        Some(self.order[k] as usize)
    }

    /// Every candidate in order (`nth` to the end; all at once when none was ordered yet).
    fn order_all(&mut self) {
        if self.order.len() == self.cands.len() {
            return;
        }
        if self.rest.is_none() && self.order.is_empty() {
            let mut keys: Vec<u64> = self.cands.iter().enumerate().map(|(i, c)| common::nearest_key(c.dist, i)).collect();
            keys.sort_unstable();
            self.order = keys.into_iter().map(|k| k as u32).collect();
            return;
        }
        let _ = self.nth(self.cands.len() - 1);
    }

    /// Whether candidate `i` is seen, tested once.
    fn sees(&mut self, ctx: &ReducerContext, i: usize, now: u64) -> bool {
        if self.seen[i] == 0 {
            let c = &self.cands[i];
            let s = c.dist <= self.gather
                && sees_lazy_glow(&self.map, self.at, self.heading, c.pos, c.dist, &self.senses, self.max_glow, None, || common::glow_of_at(ctx, c.id, c.pos, &self.w, now));
            common::diag(|| "scene:sight_tests", 1);
            self.seen[i] = if s { 1 } else { 2 };
        }
        self.seen[i] == 1
    }

    /// Everything sensed: the seen, nearest first, and the heard and not seen (within hearing).
    pub fn all(&mut self, ctx: &ReducerContext, now: u64) -> (Vec<NearCreature>, Vec<NearCreature>) {
        self.order_all();
        let (mut seen, mut heard) = (Vec::new(), Vec::new());
        for k in 0..self.order.len() {
            let i = self.order[k] as usize;
            if self.sees(ctx, i, now) {
                seen.push(self.cands[i].clone());
            } else if self.cands[i].dist <= self.hearing {
                heard.push(self.cands[i].clone());
            }
        }
        (seen, heard)
    }

    /// The nearest seen creature `pred` accepts: `all().0.into_iter().find(pred)`, testing sight
    /// only for those `pred` accepts, nearest first, until one is seen.
    pub fn first(&mut self, ctx: &ReducerContext, now: u64, mut pred: impl FnMut(&NearCreature) -> bool) -> Option<NearCreature> {
        let mut k = 0;
        while let Some(i) = self.nth(k) {
            if pred(&self.cands[i]) && self.sees(ctx, i, now) {
                return Some(self.cands[i].clone());
            }
            k += 1;
        }
        None
    }

    /// Creature `id` as sensed: `(it, true)` seen, `(it, false)` heard and not seen (within
    /// hearing while sight has a field), `None` neither: the list of `all` it is in. (A body is
    /// gathered once, so its place in the order does not matter here.)
    pub fn sensed_id(&mut self, ctx: &ReducerContext, now: u64, id: u32) -> Option<(NearCreature, bool)> {
        let i = self.cands.iter().position(|c| c.id == id)?;
        if self.sees(ctx, i, now) {
            Some((self.cands[i].clone(), true))
        } else {
            (self.cands[i].dist <= self.hearing).then(|| (self.cands[i].clone(), false))
        }
    }

    /// Creature `id` as seen, if it is: `all().0` holds it.
    pub fn by_id(&mut self, ctx: &ReducerContext, now: u64, id: u32) -> Option<NearCreature> {
        let i = self.cands.iter().position(|c| c.id == id)?;
        self.sees(ctx, i, now).then(|| self.cands[i].clone())
    }
}

/// What `id` at `at`, facing `heading`, hears but does not see now, when its senses have a
/// field (the `fov_on` law; without one, nothing is told as heard and everything stays as it
/// was): every creature within its hearing, all round, that is not in `seen`. Nearest first.
pub fn heard(ctx: &ReducerContext, id: u32, at: (f32, f32), seen: &HashSet<u32>, now: u64) -> Vec<NearCreature> {
    let w = common::world(ctx);
    let s = common::senses_of(ctx, id, &w, now);
    if s.field.is_none() || s.hearing <= 0.0 {
        return Vec::new();
    }
    common::creatures_near(ctx, at, s.hearing, now).into_iter().filter(|c| c.id != id && !seen.contains(&c.id)).collect()
}

/// How a heard creature is told: its kind as a listener can tell it (the script's `heard_as`
/// law: "person", "deer", "wolf", else "creature").
pub fn heard_kind(ctx: &ReducerContext, kind: &str) -> String {
    let sc = common::scripts(ctx);
    sc.heard_as(kind)
}

/// The largest sight anyone has now (for gathering onlookers before each one's own test): the
/// `senses` law's reach.
pub fn widest_sight(ctx: &ReducerContext, w: &World, now: u64) -> f32 {
    common::widest_sight(ctx, w, now)
}

// ---- what an observer perceives of a target (the `perceived_of` law) ----------------------

/// The projection of a target's record for one observer.
#[derive(Clone, Debug, PartialEq)]
pub struct Projection {
    pub name: String,
    pub label: String,
    pub kind: String,
    pub stage: u8,
    pub folk: String,
    pub style: String,
    pub band: u8,
    pub hp: f32,
    pub max_hp: f32,
    /// The line key of the target's look (`lk_…`; docs/LOOK.md): for anyone who sees a person,
    /// at any distance; "" for animals and people without a look.
    pub look: String,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum KindKey {
    Person,
    Deer,
    Wolf,
    Other(String),
}

impl KindKey {
    fn from_str(s: &str) -> Self {
        match s {
            "person" => Self::Person,
            "deer" => Self::Deer,
            "wolf" => Self::Wolf,
            _ => Self::Other(s.to_string()),
        }
    }

    fn as_str(&self) -> &str {
        match self {
            Self::Person => "person",
            Self::Deer => "deer",
            Self::Wolf => "wolf",
            Self::Other(s) => s.as_str(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct RegardKey {
    observer_kind: KindKey,
    knows: Rc<Vec<String>>,
    target_kind: KindKey,
    known: bool,
    revealed: Rc<Vec<String>>,
    own: bool,
    night: bool,
    dist: u16,
}

thread_local! {
    /// The law's answers by input (its answer depends only on `RegardIn`), for the script
    /// they came from: a handful of distinct inputs cover a world, so the law runs a few times
    /// per script revision, not per observer and target. Stored in a `BTreeMap` keyed by
    /// `Rc`-shared slices and `KindKey` so cache hits allocate nothing.
    static REGARDS: RefCell<Option<(Rc<Scripts>, std::collections::BTreeMap<RegardKey, Regard>)>> = const { RefCell::new(None) };
    /// Shared empty string list for zero-alloc `knows`/`revealed` keys.
    static EMPTY_STRS: Rc<Vec<String>> = Rc::new(Vec::new());
    /// Shared empty id list for zero-alloc `acquaintances`/`coparents` entries.
    static EMPTY_U32S: Rc<Vec<u32>> = Rc::new(Vec::new());
    /// Build and dress by home position (settlements are static).
    static DRESS: RefCell<HashMap<(u32, u32), (String, String)>> = RefCell::new(HashMap::new());
    /// Cross-tick rollback-safe caches for the rare tables read by `knows_name`, `revealed` and
    /// `known_techniques` (`BTreeMap`: no `RandomState`). Bypassed when `laws.regard_cache` is off.
    static MEMBER_COMM: RefCell<common::OrderedWriteCache<u32, Option<u32>>> = const { RefCell::new(common::OrderedWriteCache::new(4096)) };
    static ACQUAINTANCES: RefCell<common::OrderedWriteCache<u32, Rc<Vec<u32>>>> = const { RefCell::new(common::OrderedWriteCache::new(4096)) };
    static COPARENTS: RefCell<common::OrderedWriteCache<u32, Rc<Vec<u32>>>> = const { RefCell::new(common::OrderedWriteCache::new(4096)) };
    static TECHNIQUES_CACHE: RefCell<common::OrderedWriteCache<u32, Rc<Vec<String>>>> = const { RefCell::new(common::OrderedWriteCache::new(4096)) };
    static REVEALS_CACHE: RefCell<common::OrderedWriteCache<u32, Rc<Vec<(u32, u64, String)>>>> = const { RefCell::new(common::OrderedWriteCache::new(4096)) };
}

pub fn membership_changed(ctx: &ReducerContext, member: Option<u32>) {
    let t = common::stamp(ctx);
    MEMBER_COMM.with(|c| c.borrow_mut().invalidate(t, member));
}

pub fn acquaintance_changed(ctx: &ReducerContext, observer: u32) {
    let t = common::stamp(ctx);
    ACQUAINTANCES.with(|c| c.borrow_mut().invalidate(t, Some(observer)));
}

pub fn coparents_changed(ctx: &ReducerContext, pa: u32, pb: u32) {
    if pa == 0 && pb == 0 {
        return;
    }
    let t = common::stamp(ctx);
    COPARENTS.with(|c| {
        let mut c = c.borrow_mut();
        if pa != 0 {
            c.invalidate(t, Some(pa));
        }
        if pb != 0 {
            c.invalidate(t, Some(pb));
        }
    });
}

pub fn techniques_changed(ctx: &ReducerContext, actor: Option<u32>) {
    let t = common::stamp(ctx);
    TECHNIQUES_CACHE.with(|c| c.borrow_mut().invalidate(t, actor));
}

pub fn reveal_changed(ctx: &ReducerContext, observer: Option<u32>) {
    let t = common::stamp(ctx);
    REVEALS_CACHE.with(|c| c.borrow_mut().invalidate(t, observer));
}

pub(crate) fn invalidate_regards() {
    REGARDS.with(|r| *r.borrow_mut() = None);
}

pub(crate) fn forget_cached(id: u32) {
    MEMBER_COMM.with(|c| c.borrow_mut().drop_entry(&id));
    ACQUAINTANCES.with(|c| c.borrow_mut().drop_entry(&id));
    COPARENTS.with(|c| c.borrow_mut().drop_entry(&id));
    TECHNIQUES_CACHE.with(|c| c.borrow_mut().drop_entry(&id));
    REVEALS_CACHE.with(|c| c.borrow_mut().drop_entry(&id));
}

/// Whose name `id` knows, or what it knows how to do, changed in this transaction (`None`:
/// anyone's may have: a community's members). Written to the `knowledge_epoch` row, so it holds
/// exactly when the change commits, whichever module instance ran it (docs/PERCEPTION.md,
/// "Module memory and rollback"); also bumps the transaction's shared answers.
pub fn knowledge_changed(ctx: &ReducerContext, id: Option<u32>) {
    answers_changed();
    bump_knowledge_epoch(ctx, id);
}

/// Record a committed knowledge-epoch bump without flushing unrelated entries in `ANSWERS`
/// (paired with [`answers_changed_for`] when only one dying character's rows change).
pub fn bump_knowledge_epoch(ctx: &ReducerContext, id: Option<u32>) {
    let key = id.unwrap_or(0);
    match ctx.db.knowledge_epoch().id().find(key) {
        Some(mut r) => {
            r.epoch += 1;
            ctx.db.knowledge_epoch().id().update(r);
        }
        None => {
            ctx.db.knowledge_epoch().insert(KnowledgeEpoch { id: key, epoch: 1 });
        }
    }
}

/// The knowledge epochs a viewer's rows depend on, as committed: everyone's (row 0) and its own.
fn knowledge_epoch(ctx: &ReducerContext, id: u32) -> (u64, u64) {
    let of = |k: u32| ctx.db.knowledge_epoch().id().find(k).map_or(0, |r| r.epoch);
    (of(0), of(id))
}

fn regard_of(sc: &Rc<Scripts>, input: RegardIn, check: bool) -> Regard {
    let key = RegardKey {
        observer_kind: KindKey::from_str(&input.observer_kind),
        knows: if input.knows.is_empty() { EMPTY_STRS.with(Rc::clone) } else { Rc::new(input.knows) },
        target_kind: KindKey::from_str(&input.target_kind),
        known: input.known,
        revealed: if input.revealed.is_empty() { EMPTY_STRS.with(Rc::clone) } else { Rc::new(input.revealed) },
        own: input.own,
        night: input.night,
        dist: input.dist,
    };
    regard_of_key(sc, key, check)
}

fn regard_of_key(sc: &Rc<Scripts>, key: RegardKey, check: bool) -> Regard {
    let build_input = |k: &RegardKey| RegardIn {
        observer_kind: k.observer_kind.as_str().to_string(),
        knows: (*k.knows).clone(),
        target_kind: k.target_kind.as_str().to_string(),
        known: k.known,
        revealed: (*k.revealed).clone(),
        own: k.own,
        night: k.night,
        dist: k.dist,
    };
    REGARDS.with(|r| {
        let mut r = r.borrow_mut();
        if r.as_ref().map_or(true, |(s, _)| !Rc::ptr_eq(s, sc)) {
            *r = Some((sc.clone(), std::collections::BTreeMap::new()));
        }
        let (_, map) = r.as_mut().unwrap();
        if let Some(v) = map.get(&key).copied() {
            if check {
                let fresh = sc.perceived_of(&build_input(&key));
                let ok = v == fresh;
                common::note_cache_check(common::CacheKind::Regards, ok);
                if !ok {
                    log::error!("tick cache check: REGARDS({key:?}) cached {v:?} != fresh {fresh:?}");
                }
            }
            return v;
        }
        let v = sc.perceived_of(&build_input(&key));
        if check {
            common::note_cache_check(common::CacheKind::Regards, true);
        }
        map.insert(key, v);
        v
    })
}

// ---- one answer per observer and target per transaction (docs/ATTENTION.md, "Cost") -------

thread_local! {
    /// What each observer makes of each target, computed once per transaction and shared by
    /// everyone who asks (cues, scene labels and first sights, graph filters, told lines):
    /// whether it knows the target's name, its own know-how (as the law reads it), and the
    /// `perceived_of` answer by distance and time. Valid for one transaction (`stamp`) and one
    /// generation (`answers_changed`, bumped by every write that can change an answer).
    static ANSWERS: RefCell<Answers> = RefCell::new(Answers::default());
    /// Bumped by every write that can change who knows whose name, what anyone knows how to do
    /// or what a skill use reveals: acquaintance, membership, know-how, reveal, a new character.
    static ANSWERS_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Generation bumps since the last report (`report_answers`).
    static ANSWERS_BUMPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[derive(Default)]
struct Answers {
    stamp: i64,
    generation: u64,
    known: HashMap<(u32, u32), bool>,
    techniques: HashMap<u32, Rc<Vec<String>>>,
    regard: HashMap<(u32, u32, u16, u64), Regard>,
    /// Lookups answered, answers computed, and (while `regard_cache_check` holds) answers
    /// compared with a fresh computation and those that differed, since the last report.
    hits: u64,
    computed: u64,
    compared: u64,
    differed: u64,
}

pub(crate) fn answers_generation() -> Option<u64> {
    (!marks_dropped()).then(|| ANSWERS_GEN.with(std::cell::Cell::get))
}

/// A write changed what some observer may make of some target (see `ANSWERS_GEN`).
pub fn answers_changed() {
    if marks_dropped() {
        return;
    }
    ANSWERS_GEN.with(|g| g.set(g.get() + 1));
    ANSWERS_BUMPS.with(|b| b.set(b.get() + 1));
}

/// Narrow invalidation when `id` dies: removes only cached entries involving `id` (as observer
/// or target) rather than flushing every other observer/target pair in this transaction.
pub fn answers_changed_for(id: u32) {
    if marks_dropped() {
        return;
    }
    ANSWERS.with(|a| {
        let mut a = a.borrow_mut();
        a.known.retain(|&(o, t), _| o != id && t != id);
        a.techniques.remove(&id);
        a.regard.retain(|&(o, t, _, _), _| o != id && t != id);
    });
}

/// The transaction's answers, cleared when the transaction or the generation changed; `None`
/// while the world's `regard_cache` law is off.
fn with_answers<R>(ctx: &ReducerContext, f: impl FnOnce(&mut Answers, bool) -> R) -> Option<R> {
    let laws = common::laws(ctx);
    if !laws.regard_cache {
        return None;
    }
    let (stamp, generation) = (common::stamp(ctx), ANSWERS_GEN.with(|g| g.get()));
    Some(ANSWERS.with(|a| {
        let mut a = a.borrow_mut();
        if a.stamp != stamp || a.generation != generation {
            a.stamp = stamp;
            a.generation = generation;
            a.known.clear();
            a.techniques.clear();
            a.regard.clear();
        }
        f(&mut a, laws.regard_cache_check)
    }))
}

/// One log line a second while profiling or checking: the cache's lookups and, while
/// `regard_cache_check` holds, how many answers differed from a fresh computation.
pub fn report_answers(ctx: &ReducerContext) {
    let check = common::laws(ctx).regard_cache_check;
    if !check && !common::profiling() {
        return;
    }
    let (h, c, n, d) = ANSWERS.with(|a| {
        let mut a = a.borrow_mut();
        let v = (a.hits, a.computed, a.compared, a.differed);
        (a.hits, a.computed, a.compared, a.differed) = (0, 0, 0, 0);
        v
    });
    let bumps = ANSWERS_BUMPS.with(|b| b.replace(0));
    if h + c > 0 {
        log::info!("regard answers: hits={h} computed={c} compared={n} differed={d} bumps={bumps}");
    }
}

/// Whether `observer` knows `target`'s name (see [`knows_name_fresh`]), cached rollback-safely
/// across transactions while `laws.regard_cache` is on.
pub fn knows_name(ctx: &ReducerContext, observer: &Character, target: &Character) -> bool {
    let key = (observer.id, target.id);
    let cached = with_answers(ctx, |a, check| match a.known.get(&key).copied() {
        Some(v) => {
            a.hits += 1;
            if check {
                a.compared += 1;
                if v != knows_name_fresh(ctx, observer, target) {
                    a.differed += 1;
                    log::error!("regard cache: knows_name({}, {}) cached {v} differs from a fresh answer", key.0, key.1);
                }
            }
            v
        }
        None => {
            a.computed += 1;
            let v = knows_name_cached(ctx, observer, target, check);
            if check {
                a.compared += 1;
                if v != knows_name_fresh(ctx, observer, target) {
                    a.differed += 1;
                    log::error!("regard cache: knows_name({}, {}) cached {v} differs from a fresh answer", key.0, key.1);
                }
            }
            a.known.insert(key, v);
            v
        }
    });
    cached.unwrap_or_else(|| knows_name_fresh(ctx, observer, target))
}

fn knows_name_cached(ctx: &ReducerContext, observer: &Character, target: &Character, check: bool) -> bool {
    let (o, t) = (observer.id, target.id);
    if o == t || observer.parent_a == t || observer.parent_b == t || target.parent_a == o || target.parent_b == o {
        return true;
    }
    let stamp = common::stamp(ctx);
    let acq_fresh = || {
        let mut v: Vec<u32> = ctx.db.acquaintance().observer().filter(o).map(|a| a.known).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let acq = ACQUAINTANCES.with(|c| {
        c.borrow_mut().get(stamp, o, || {
            let v = acq_fresh();
            if v.is_empty() { EMPTY_U32S.with(Rc::clone) } else { Rc::new(v) }
        })
    });
    if check {
        let fresh = acq_fresh();
        let ok = *acq == fresh;
        common::note_cache_check(common::CacheKind::Acquaintances, ok);
        if !ok {
            log::error!("tick cache check: ACQUAINTANCES(observer={o}) cached {acq:?} != fresh {fresh:?}");
        }
    }
    if acq.binary_search(&t).is_ok() {
        return true;
    }
    let comm_o = MEMBER_COMM.with(|c| c.borrow_mut().get(stamp, o, || ctx.db.membership().member().find(o).map(|m| m.community)));
    if check {
        let fresh = ctx.db.membership().member().find(o).map(|m| m.community);
        let ok = comm_o == fresh;
        common::note_cache_check(common::CacheKind::MemberComm, ok);
        if !ok {
            log::error!("tick cache check: MEMBER_COMM(member={o}) cached {comm_o:?} != fresh {fresh:?}");
        }
    }
    if let Some(a) = comm_o {
        let comm_t = MEMBER_COMM.with(|c| c.borrow_mut().get(stamp, t, || ctx.db.membership().member().find(t).map(|m| m.community)));
        if check {
            let fresh = ctx.db.membership().member().find(t).map(|m| m.community);
            let ok = comm_t == fresh;
            common::note_cache_check(common::CacheKind::MemberComm, ok);
            if !ok {
                log::error!("tick cache check: MEMBER_COMM(member={t}) cached {comm_t:?} != fresh {fresh:?}");
            }
        }
        if comm_t == Some(a) {
            return true;
        }
    }
    let coparents_fresh = || {
        let mut v: Vec<u32> = ctx.db.character().parent_a().filter(o).map(|ch| ch.parent_b).filter(|&p| p != 0).collect();
        v.extend(ctx.db.character().parent_b().filter(o).map(|ch| ch.parent_a).filter(|&p| p != 0));
        v.sort_unstable();
        v.dedup();
        v
    };
    let coparents = COPARENTS.with(|c| {
        c.borrow_mut().get(stamp, o, || {
            let v = coparents_fresh();
            if v.is_empty() { EMPTY_U32S.with(Rc::clone) } else { Rc::new(v) }
        })
    });
    if check {
        let fresh = coparents_fresh();
        let ok = *coparents == fresh;
        common::note_cache_check(common::CacheKind::Coparents, ok);
        if !ok {
            log::error!("tick cache check: COPARENTS(parent={o}) cached {coparents:?} != fresh {fresh:?}");
        }
    }
    coparents.binary_search(&t).is_ok()
}

/// Whether `observer` knows `target`'s name: itself, its parents, children and the parent of
/// its children, its community, someone its mind has feelings about (`relation`), or
/// someone who told it their name (`acquaintance`, which also keeps the names of its
/// community's dead: `remember_member`).
fn knows_name_fresh(ctx: &ReducerContext, observer: &Character, target: &Character) -> bool {
    let (o, t) = (observer.id, target.id);
    if o == t || observer.parent_a == t || observer.parent_b == t || target.parent_a == o || target.parent_b == o {
        return true;
    }
    // Told their name (an introduction). Having feelings about someone is not knowing their
    // name: a mind can feel for a stranger it only saw (docs/TOWN_LIFE.md, "Layer 2").
    if ctx.db.acquaintance().by_pair().filter((o, t)).next().is_some() {
        return true;
    }
    if let (Some(a), Some(b)) = (ctx.db.membership().member().find(o), ctx.db.membership().member().find(t)) {
        if a.community == b.community {
            return true;
        }
    }
    // The other parent of one's children.
    ctx.db.character().parent_a().filter(o).any(|c| c.parent_b == t) || ctx.db.character().parent_b().filter(o).any(|c| c.parent_a == t)
}

/// What a skill use still reveals to `observer` about `target` (sorted).
pub fn revealed(ctx: &ReducerContext, observer: u32, target: u32, now: u64) -> Vec<String> {
    if ctx.db.reveal().count() == 0 {
        return Vec::new();
    }
    let mut v: Vec<String> = ctx.db.reveal().observer().filter(observer).filter(|r| r.target == target && r.until_ms > now).map(|r| r.what).collect();
    v.sort();
    v.dedup();
    v
}

fn revealed_rc(ctx: &ReducerContext, observer: u32, target: u32, now: u64, cached: bool, check: bool) -> Rc<Vec<String>> {
    if ctx.db.reveal().count() == 0 {
        if check {
            let ok = ctx.db.reveal().observer().filter(observer).next().is_none();
            common::note_cache_check(common::CacheKind::Reveals, ok);
            if !ok {
                log::error!("tick cache check: REVEALS_CACHE(observer={observer}, target={target}) count()==0 but rows exist");
            }
        }
        return EMPTY_STRS.with(Rc::clone);
    }
    if !cached {
        let v = revealed(ctx, observer, target, now);
        return if v.is_empty() { EMPTY_STRS.with(Rc::clone) } else { Rc::new(v) };
    }
    let stamp = common::stamp(ctx);
    let rows = REVEALS_CACHE.with(|c| {
        c.borrow_mut().get(stamp, observer, || {
            Rc::new(ctx.db.reveal().observer().filter(observer).map(|r| (r.target, r.until_ms, r.what)).collect())
        })
    });
    let out = if rows.is_empty() {
        EMPTY_STRS.with(Rc::clone)
    } else {
        let mut v: Vec<String> = rows.iter().filter(|(t, u, _)| *t == target && *u > now).map(|(_, _, w)| w.clone()).collect();
        if v.is_empty() {
            EMPTY_STRS.with(Rc::clone)
        } else {
            v.sort();
            v.dedup();
            Rc::new(v)
        }
    };
    if check {
        let fresh = revealed(ctx, observer, target, now);
        let ok = *out == fresh;
        common::note_cache_check(common::CacheKind::Reveals, ok);
        if !ok {
            log::error!("tick cache check: REVEALS_CACHE(observer={observer}, target={target}) cached {out:?} != fresh {fresh:?}");
        }
    }
    out
}

/// The law's answer for `observer` looking at `target` now: once per transaction for each
/// observer, target, distance (as the law reads it) and time.
pub fn regard(ctx: &ReducerContext, observer: &Character, target: &Character, now: u64) -> Regard {
    let sc = common::scripts(ctx);
    let dist = regard_dist(ctx, &sc, observer.id, target.id, now);
    regard_with_dist_sc(ctx, &sc, observer, target, dist, now)
}

/// Same as [`regard`] when the caller already computed `dist` as [`regard_dist`] does (whole
/// metres rounded up, or 0 when `observer == target`, `!regard_reads_dist()`, or either body is
/// absent).
pub fn regard_with_dist(ctx: &ReducerContext, observer: &Character, target: &Character, dist: u16, now: u64) -> Regard {
    let sc = common::scripts(ctx);
    regard_with_dist_sc(ctx, &sc, observer, target, dist, now)
}

/// Same as [`regard_with_dist`] with `sc` and `is_night` hoisted across an onlooker loop (`WitnessCtx`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn regard_with_dist_hoisted(ctx: &ReducerContext, sc: &Rc<Scripts>, is_night: bool, observer: &Character, target: &Character, dist: u16, now: u64) -> Regard {
    let key = (observer.id, target.id, dist, now);
    let cached = with_answers(ctx, |a, check| a.regard.get(&key).copied().map(|v| {
        a.hits += 1;
        if check {
            a.compared += 1;
            if v != regard_fresh(ctx, observer, target, now) {
                a.differed += 1;
                log::error!("regard cache: regard({}, {}) cached {v:?} differs from a fresh answer", key.0, key.1);
            }
        }
        v
    }));
    if let Some(Some(v)) = cached {
        return v;
    }
    let use_cache = cached.is_some();
    let check = use_cache && common::laws(ctx).regard_cache_check;
    let knows = known_techniques_inner(ctx, observer.id, use_cache, check);
    let known = knows_name(ctx, observer, target);
    let v = regard_with_night(ctx, sc, is_night, observer, knows, target, now, dist, known, use_cache, check);
    with_answers(ctx, |a, check| {
        if check {
            a.compared += 1;
            if v != regard_fresh(ctx, observer, target, now) {
                a.differed += 1;
                log::error!("regard cache: regard({}, {}) computed {v:?} differs from a fresh answer", key.0, key.1);
            }
        }
        a.computed += 1;
        a.regard.insert(key, v);
    });
    v
}

fn regard_with_dist_sc(ctx: &ReducerContext, sc: &Rc<Scripts>, observer: &Character, target: &Character, dist: u16, now: u64) -> Regard {
    let key = (observer.id, target.id, dist, now);
    let cached = with_answers(ctx, |a, check| a.regard.get(&key).copied().map(|v| {
        a.hits += 1;
        if check {
            a.compared += 1;
            if v != regard_fresh(ctx, observer, target, now) {
                a.differed += 1;
                log::error!("regard cache: regard({}, {}) cached {v:?} differs from a fresh answer", key.0, key.1);
            }
        }
        v
    }));
    if let Some(Some(v)) = cached {
        return v;
    }
    let use_cache = cached.is_some();
    let check = use_cache && common::laws(ctx).regard_cache_check;
    let knows = known_techniques_inner(ctx, observer.id, use_cache, check);
    let w = common::world(ctx);
    let is_night = common::night(ctx, &w, now);
    let v = regard_with_night(ctx, sc, is_night, observer, knows, target, now, dist, knows_name(ctx, observer, target), use_cache, check);
    with_answers(ctx, |a, check| {
        if check {
            a.compared += 1;
            if v != regard_fresh(ctx, observer, target, now) {
                a.differed += 1;
                log::error!("regard cache: regard({}, {}) computed {v:?} differs from a fresh answer", key.0, key.1);
            }
        }
        a.computed += 1;
        a.regard.insert(key, v);
    });
    v
}

/// The law's answer computed afresh (no shared answers): what the cache must equal.
pub fn regard_fresh(ctx: &ReducerContext, observer: &Character, target: &Character, now: u64) -> Regard {
    let sc = common::scripts(ctx);
    let mut knows = common::knows(ctx, observer.id);
    knows.sort();
    let dist = regard_dist(ctx, &sc, observer.id, target.id, now);
    let w = common::world(ctx);
    let is_night = common::night(ctx, &w, now);
    regard_with_night(ctx, &sc, is_night, observer, Rc::new(knows), target, now, dist, knows_name_fresh(ctx, observer, target), false, false)
}

fn known_techniques(ctx: &ReducerContext, id: u32) -> Rc<Vec<String>> {
    let laws = common::laws(ctx);
    known_techniques_inner(ctx, id, laws.regard_cache, laws.regard_cache && laws.regard_cache_check)
}

/// What `observer` knows how to do, as the law receives it (sorted), cached rollback-safely across
/// transactions while `laws.regard_cache` is on.
fn known_techniques_inner(ctx: &ReducerContext, id: u32, use_cache: bool, check: bool) -> Rc<Vec<String>> {
    let fresh = || {
        let mut knows = common::knows(ctx, id);
        if knows.is_empty() {
            EMPTY_STRS.with(Rc::clone)
        } else {
            knows.sort();
            Rc::new(knows)
        }
    };
    if !use_cache {
        return fresh();
    }
    let stamp = common::stamp(ctx);
    let v = TECHNIQUES_CACHE.with(|c| c.borrow_mut().get(stamp, id, fresh));
    if check {
        let f = fresh();
        let ok = *v == *f;
        common::note_cache_check(common::CacheKind::Techniques, ok);
        if !ok {
            log::error!("tick cache check: TECHNIQUES_CACHE(actor={id}) cached {v:?} != fresh {f:?}");
        }
    }
    v
}

#[allow(clippy::too_many_arguments)]
fn regard_with_night(ctx: &ReducerContext, sc: &Rc<Scripts>, is_night: bool, observer: &Character, knows: Rc<Vec<String>>, target: &Character, now: u64, dist: u16, known: bool, use_cache: bool, check: bool) -> Regard {
    let rev = revealed_rc(ctx, observer.id, target.id, now, use_cache, check);
    let key = RegardKey {
        observer_kind: KindKey::from_str(&observer.kind),
        knows,
        target_kind: KindKey::from_str(&target.kind),
        known,
        revealed: rev,
        own: observer.id == target.id,
        night: is_night,
        dist,
    };
    regard_of_key(sc, key, check)
}

/// How far `target` is from `observer` for the `perceived_of` law, in whole metres rounded up;
/// 0 when the law does not read it (two body lookups otherwise).
fn regard_dist(ctx: &ReducerContext, sc: &Scripts, observer: u32, target: u32, now: u64) -> u16 {
    if observer == target || !sc.regard_reads_dist() {
        return 0;
    }
    match (ctx.db.body().id().find(observer), ctx.db.body().id().find(target)) {
        (Some(a), Some(b)) => common::dist(pos(&a, now), pos(&b, now)).ceil().clamp(0.0, u16::MAX as f32) as u16,
        _ => 0,
    }
}

/// How one refers to someone whose name one does not know.
pub fn stranger(kind: &str, stage: u8) -> String {
    if kind == "person" {
        return match stage {
            0 => "a baby",
            1 => "a child",
            3 => "an old stranger",
            _ => "a stranger",
        }
        .into();
    }
    let article = if kind.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" };
    format!("{article} {kind}")
}

/// How one refers to someone the law does not name: a person too far away to make out
/// (`Regard::far`) is "someone too far away to make out", whoever they are; otherwise as
/// [`stranger`]. An animal keeps its kind ("a wolf") at any distance.
pub fn unnamed(t: &Character, far: bool) -> String {
    if far && t.kind == "person" {
        living_rules::script::FAR_PERSON.into()
    } else {
        stranger(&t.kind, t.stage)
    }
}

/// Build and dress as seen: from the settlement round the character's home.
pub(crate) fn dress(ctx: &ReducerContext, c: &Character) -> (String, String) {
    let key = (c.home_x.to_bits(), c.home_y.to_bits());
    if let Some(d) = DRESS.with(|d| d.borrow().get(&key).cloned()) {
        return d;
    }
    let home = (c.home_x, c.home_y);
    let d = if home == (0.0, 0.0) {
        (String::new(), String::new())
    } else {
        ctx.db
            .settlement()
            .iter()
            .filter(|s| common::dist((s.x, s.y), home) <= s.radius_m * 1.15)
            .min_by(|a, b| common::dist((a.x, a.y), home).total_cmp(&common::dist((b.x, b.y), home)))
            .map(|s| (if s.kind == "giants" || s.kind == "small_folk" { s.kind.clone() } else { String::new() }, s.style.clone()))
            .unwrap_or_default()
    };
    DRESS.with(|m| m.borrow_mut().insert(key, d.clone()));
    d
}

/// What `observer` perceives of `target` now: its record through the `perceived_of` law.
pub fn project(ctx: &ReducerContext, observer: &Character, target: &Character, now: u64) -> Projection {
    project_as(ctx, regard(ctx, observer, target, now), target, now)
}

/// A projection's health fields under precision `precision`: the band (255 where the law hides
/// health), and exact health and its maximum where granted (-1 otherwise).
pub fn health_fields(seen: Option<HealthSeen>) -> (u8, f32, f32) {
    match seen {
        None => (255, -1.0, -1.0),
        Some(HealthSeen { band, exact: None }) => (band, -1.0, -1.0),
        Some(HealthSeen { band, exact: Some((hp, max)) }) => (band, hp.max(0.0).round(), max.round()),
    }
}

/// `target`'s projection under the law's answer `r` for this observer now.
fn project_as(ctx: &ReducerContext, r: Regard, target: &Character, now: u64) -> Projection {
    let (folk, style) = dress(ctx, target);
    let (band, hp, max_hp) = health_fields(health_as(ctx, r.health, target.id, now));
    let label = if r.name { target.name.clone() } else { unnamed(target, r.far) };
    // The look's key goes to whoever sees the person, made out or far (no stand-in); how much a
    // mind is told of it is `r.look` (`appearance`).
    let look = if target.kind == "person" { crate::look::line_of(ctx, target.id) } else { String::new() };
    Projection { name: if r.name { target.name.clone() } else { String::new() }, label, kind: target.kind.clone(), stage: target.stage, folk, style, band, hp, max_hp, look }
}

/// What `observer` can say of `target`'s look now (docs/LOOK.md §3): the line's words through
/// `living_rules::look::phrase`, as much as the `perceived_of` law's `look` grants (all of it
/// once made out; no sex, hair or beard beyond). "" for an animal or a person without a look.
/// For minds' scenes (the Spark's `appearance`); a player's client calls `phrase` on the same
/// words from its book.
#[allow(dead_code)] // the Spark's scene reads it (docs/LOOK.md §5)
pub fn appearance(ctx: &ReducerContext, observer: &Character, target: &Character, now: u64) -> String {
    let Some(l) = ctx.db.look().id().find(target.id) else { return String::new() };
    let Some(band) = living_rules::look::LookBand::from_code(l.band) else { return String::new() };
    living_rules::look::phrase(&(&l.words).into(), regard(ctx, observer, target, now).look, band)
}

/// How `observer` perceives `target`'s health now, as the `perceived_of` law grants it: the
/// band everyone sees, exact for oneself or while a reveal (`appraise`) is in force for this
/// observer, `None` where the law hides it. Every text that tells a mind or a player about
/// another's health goes through this (the projection, the scene, fight reports, graph
/// conditions), never through the target's `vitals`.
pub fn health_seen(ctx: &ReducerContext, observer: &Character, target: &Character, now: u64) -> Option<HealthSeen> {
    health_as(ctx, regard(ctx, observer, target, now).health, target.id, now)
}

fn health_as(ctx: &ReducerContext, precision: Precision, id: u32, now: u64) -> Option<HealthSeen> {
    let (hp, max_hp) = ctx.db.vitals().id().find(id).map(|v| (common::needs(&v, now).hp, v.max_hp)).unwrap_or((0.0, 0.0));
    let band = living_rules::combat::band(hp, max_hp);
    match precision {
        Precision::None => None,
        Precision::Band => Some(HealthSeen { band, exact: None }),
        Precision::Exact => Some(HealthSeen { band, exact: Some((hp, max_hp)) }),
    }
}

/// How `observer` refers to `id` (the projection's label).
pub fn label(ctx: &ReducerContext, observer: &Character, id: u32, now: u64) -> String {
    labels(ctx, observer, &[id], now).pop().unwrap_or_default()
}

/// How `observer` refers to `id` when `id` is not being seen at a distance (an out-of-sight
/// refusal, or a dealing's `tell` when the other party walked off): by name when known
/// (`knows_name`, or same non-person species), else as a stranger or by kind (`stranger`),
/// else "someone". Never applies the visual-distance `far` blur.
pub fn label_known(ctx: &ReducerContext, observer: &Character, id: u32) -> String {
    match ctx.db.character().id().find(id) {
        Some(t) if t.id == observer.id || knows_name(ctx, observer, &t) || (observer.kind != "person" && observer.kind == t.kind) => t.name,
        Some(t) => stranger(&t.kind, t.stage),
        None => "someone".into(),
    }
}

/// How `observer` refers to each of `ids`, its know-how read once.
pub fn labels(ctx: &ReducerContext, observer: &Character, ids: &[u32], now: u64) -> Vec<String> {
    ids.iter()
        .map(|id| match ctx.db.character().id().find(*id) {
            Some(t) => {
                let r = regard(ctx, observer, &t, now);
                if r.name {
                    t.name
                } else {
                    unnamed(&t, r.far)
                }
            }
            None => "someone".into(),
        })
        .collect()
}

impl Projection {
    fn into_row(self, viewer: Identity, body: u32, own: bool, id: u64) -> Projected {
        Projected { id, viewer, body, own, name: self.name, label: self.label, kind: self.kind, stage: self.stage, folk: self.folk, style: self.style, band: self.band, hp: self.hp, max_hp: self.max_hp, look: self.look }
    }

    fn same_as(&self, p: &Projected) -> bool {
        self.name == p.name && self.label == p.label && self.kind == p.kind && self.stage == p.stage && self.folk == p.folk && self.style == p.style && self.band == p.band && self.hp == p.hp && self.max_hp == p.max_hp && self.look == p.look
    }
}

// ---- what an observer perceives a target doing --------------------------------------------

/// How near the line of a mover's heading something must be to be what it walks toward: within
/// about 18° of it.
const TOWARD_COS: f32 = 0.95;

/// What a creature is perceived doing (a mind's scene, the first sight of someone): its
/// activity's label, which is what anyone sees of it ("goto → person"), except when its body is
/// moving under its controller's direct intent (`motion::GOAL_DIRECTION`: a player's movement
/// keys) and its activity is none or `wait`. Then the motion is what is seen ([`moving_label`]).
/// It reads the body and its steering, never who controls it, so the same body behaviour reads
/// the same whoever plays it (docs/PERCEPTION.md, "Activity derived from the body").
/// `observer` and `seen` (what it sees) are whom the walker can be heading toward. Point lookups
/// on `activity`, `steer` and `body` only; nothing is written.
pub fn doing_of(ctx: &ReducerContext, id: u32, observer: (u32, &str, (f32, f32)), seen: &[NearCreature], now: u64) -> Option<String> {
    let a = ctx.db.activity().id().find(id);
    if let Some(a) = a.as_ref().filter(|a| a.skill != "wait") {
        // Whom it is going to (a creature target): named as the observer perceives them
        // (first-sight-crowd, docs/PERCEPTION.md): "follow → Neve Calloway", "goto → a stranger",
        // "follow → you", or the far label; the activity's own label names only the kind.
        if a.target.class == 3 {
            if let Some((head, _)) = a.label.rsplit_once(" → ") {
                return Some(format!("{head} → {}", toward_label(ctx, observer.0, a.target.id as u32, now)));
            }
        }
        return Some(a.label.clone());
    }
    let st = ctx.db.steer().id().find(id).filter(|s| s.goal == crate::motion::GOAL_DIRECTION);
    let b = st.as_ref().and_then(|_| ctx.db.body().id().find(id)).filter(|b| b.vx != 0.0 || b.vy != 0.0);
    match (st, b) {
        (Some(st), Some(b)) => {
            let dt = now.min(b.next_ms).saturating_sub(b.t_ms) as f32 / 1000.0;
            let (x, y, heading) = living_rules::steer::pose(b.x, b.y, b.heading, b.vx.hypot(b.vy), b.turn, b.turn_s, dt);
            let among = std::iter::once((observer.0, observer.1, observer.2)).filter(|_| observer.0 != id).chain(seen.iter().filter(|c| c.id != id).map(|c| (c.id, &*c.kind, c.pos)));
            let run = st.flags & crate::motion::FLAG_RUN != 0;
            Some(match moving_ahead((x, y), heading, among) {
                Some((who, _)) => format!("{} → {}", if run { "run" } else { "walk" }, toward_label(ctx, observer.0, who, now)),
                None => moving_label(run, (x, y), heading, std::iter::empty()),
            })
        }
        _ => a.map(|a| a.label).or_else(|| held_doing(ctx, id)),
    }
}

/// The skill a body's `doing` row was held for between two uses of one continuous activity
/// (`town::hold`): what it is still seen doing while no activity runs (the caller found none).
fn held_doing(ctx: &ReducerContext, id: u32) -> Option<String> {
    let d = ctx.db.doing().id().find(id)?;
    common::scripts(ctx).shows().iter().find(|(_, s)| s.code == d.code).map(|(skill, _)| skill.to_string())
}

/// Whom someone is going to, as `observer` perceives them: "you", their label (a name it knows,
/// "a stranger", the far label), or the creature's kind for an animal.
fn toward_label(ctx: &ReducerContext, observer: u32, target: u32, now: u64) -> String {
    if target == observer {
        return "you".into();
    }
    match ctx.db.character().id().find(observer) {
        Some(o) => label(ctx, &o, target, now),
        None => "someone".into(),
    }
}

/// The nearest of `among` (id, kind, position) that a mover at `at` heading `heading` walks
/// toward (within about 18° of its line), if any.
pub fn moving_ahead<'a>(at: (f32, f32), heading: f32, among: impl IntoIterator<Item = (u32, &'a str, (f32, f32))>) -> Option<(u32, &'a str)> {
    let (hx, hy) = (heading.cos(), heading.sin());
    among
        .into_iter()
        .filter_map(|(id, kind, p)| {
            let (dx, dy) = (p.0 - at.0, p.1 - at.1);
            let d = dx.hypot(dy);
            (d > 0.3 && (dx * hx + dy * hy) / d >= TOWARD_COS).then_some((d, id, kind))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id, kind)| (id, kind))
}

/// What a creature is visibly doing and how far into it (docs/PERCEPTION.md, "What someone is
/// visibly doing"): read from the rows a player's client draws it from, its `fighter` row's move
/// (a combat move, by its timing) and else its `doing` row (a skill with an act card; a rest
/// taken indoors is not seen from the street). `target` is whom it is aimed at (0: nobody, or a
/// point) and `aim` the way a move faces (unit, or zero). Two point lookups; nothing is written.
/// Whoever calls it has already decided that the observer sees the creature.
#[derive(Clone, Debug, PartialEq)]
pub struct Visibly {
    pub skill: String,
    pub phase: living_rules::doing::Phase,
    pub target: u32,
    pub aim: (f32, f32),
    pub combat: bool,
}

pub fn visibly(ctx: &ReducerContext, sc: &Scripts, id: u32, now: u64) -> Option<Visibly> {
    use living_rules::doing;
    if let Some(f) = ctx.db.fighter().id().find(id).filter(|f| f.act != 0) {
        let skill = sc.shapes().name(f.act);
        if let Some(shape) = sc.shapes().get(skill) {
            let held = shape.aim == living_rules::combat::Aim::Facing;
            if let Some(phase) = doing::move_phase(f.act_ms, f.release_ms, f.until_ms, held, now) {
                return Some(Visibly { skill: skill.to_string(), phase, target: f.target, aim: (f.aim_x, f.aim_y), combat: true });
            }
        }
    }
    let d = ctx.db.doing().id().find(id).filter(|d| !d.indoors)?;
    // A row held between two uses of one continuous activity (`town::hold`: no activity runs)
    // is still under way past its end.
    let until = if d.until_ms <= now && ctx.db.activity().id().find(id).is_none() { 0 } else { d.until_ms };
    let phase = doing::act_phase(d.since_ms, until, now)?;
    let skill = sc.shows().iter().find(|(_, s)| s.code == d.code)?.0.to_string();
    Some(Visibly { skill, phase, target: d.target, aim: (0.0, 0.0), combat: false })
}

/// Whether `maker`, a creature `me` perceives standing at `at`, visibly threatens `me` (standing at
/// `me_at`) now: a hostile move of its still winding up and aimed at me (its target, or its drawn
/// aim, as `seen_fighters` shows a player), or a menace at me under way (weapon raised, closing
/// in: `act::threatened`, which has no row of its own and is told to its target). The
/// `perceived_threat_on` law's `threatened` (graph condition, desire weight, heed): the caller
/// passes only creatures in its scene, so an unseen attacker never counts.
pub fn threat_seen(ctx: &ReducerContext, sc: &Scripts, maker: u32, at: (f32, f32), me: u32, me_at: (f32, f32), now: u64) -> bool {
    use living_rules::doing::Phase;
    if let Some(v) = visibly(ctx, sc, maker, now) {
        if v.combat && matches!(v.phase, Phase::WindingUp | Phase::AboutToRelease) && sc.shapes().get(&v.skill).is_some_and(|s| s.hostile) && v.at(me, me_at, at) {
            return true;
        }
    }
    ctx.db.activity().id().find(maker).is_some_and(|a| a.victim == me && a.phase == 1 && a.ends_ms > now && sc.shapes().get(&a.skill).is_some_and(|s| s.menace))
}

impl Visibly {
    /// Whether it is aimed at `me` standing at `me_at`, the doer at `at`: at me as its target,
    /// or (a move aimed at a point) facing me within about 18°, as its drawn aim shows.
    pub fn at(&self, me: u32, me_at: (f32, f32), at: (f32, f32)) -> bool {
        if self.target != 0 {
            return self.target == me;
        }
        let (dx, dy) = (me_at.0 - at.0, me_at.1 - at.1);
        let d = dx.hypot(dy);
        (self.aim.0 != 0.0 || self.aim.1 != 0.0) && d > 0.01 && (dx * self.aim.0 + dy * self.aim.1) / d >= TOWARD_COS
    }

    /// Whether a graph's `is` names it: its skill, its label or a kind word (`living_rules::doing::is`).
    pub fn is(&self, sc: &Scripts, want: &str) -> bool {
        let shape = if self.combat { sc.shapes().get(&self.skill) } else { None };
        let kinds = living_rules::doing::kinds(shape, sc.shows().get(&self.skill));
        living_rules::doing::is(want, &self.skill, sc.ui(&self.skill).map(|u| u.label.as_str()), &kinds)
    }
}

/// The motion seen of a body moving with no activity of its own, in the style of an activity's
/// label: `walk` or `run` (the run input), then `→ <kind>` of the nearest creature its heading
/// points at, else the compass way it goes ("walk east").
pub fn moving_label<'a>(run: bool, at: (f32, f32), heading: f32, among: impl IntoIterator<Item = (&'a str, (f32, f32))>) -> String {
    let gait = if run { "run" } else { "walk" };
    let (hx, hy) = (heading.cos(), heading.sin());
    match moving_ahead(at, heading, among.into_iter().map(|(k, p)| (0, k, p))) {
        Some((_, kind)) => format!("{gait} → {kind}"),
        None => format!("{gait} {}", common::direction(at, (at.0 + 2.0 * hx, at.1 + 2.0 * hy))),
    }
}

#[cfg(test)]
mod doing_tests {
    use super::{moving_label, Visibly};
    use living_rules::doing::Phase;

    #[test]
    fn a_move_is_at_me_by_its_target_or_its_drawn_aim() {
        let v = |target, aim| Visibly { skill: "strike".into(), phase: Phase::WindingUp, target, aim, combat: true };
        // Aimed at me by id, wherever it faces; at someone else, never at me.
        assert!(v(7, (0.0, 0.0)).at(7, (5.0, 0.0), (0.0, 0.0)));
        assert!(!v(8, (1.0, 0.0)).at(7, (5.0, 0.0), (0.0, 0.0)));
        // At a point: facing me within about 18° is at me; off to the side or away is not.
        assert!(v(0, (1.0, 0.0)).at(7, (5.0, 1.0), (0.0, 0.0)));
        assert!(!v(0, (1.0, 0.0)).at(7, (5.0, 3.0), (0.0, 0.0)));
        assert!(!v(0, (-1.0, 0.0)).at(7, (5.0, 0.0), (0.0, 0.0)));
        // No aim (an act at nobody) is at nobody.
        assert!(!v(0, (0.0, 0.0)).at(7, (5.0, 0.0), (0.0, 0.0)));
    }

    #[test]
    fn a_walker_heading_at_someone_walks_toward_them() {
        // Heading east (+x) at a person 6 m ahead, a wolf off to the side.
        let l = moving_label(false, (0.0, 0.0), 0.0, [("wolf", (3.0, 4.0)), ("person", (6.0, 0.5))]);
        assert_eq!(l, "walk → person");
        // The nearest of those ahead.
        assert_eq!(moving_label(true, (0.0, 0.0), 0.0, [("person", (9.0, 0.0)), ("deer", (4.0, 0.2))]), "run → deer");
    }

    #[test]
    fn a_walker_heading_at_no_one_goes_a_compass_way() {
        // +y is south; someone behind or well off the line is not what it walks toward.
        let l = moving_label(false, (0.0, 0.0), std::f32::consts::FRAC_PI_2, [("person", (0.0, -5.0)), ("person", (4.0, 4.0))]);
        assert_eq!(l, "walk south");
        assert_eq!(moving_label(true, (10.0, 10.0), std::f32::consts::PI, []), "run west");
    }

    #[test]
    fn sees_lazy_glow_matches_sees_and_skips_unneeded_glow() {
        use living_rules::map::{Map, Terrain};
        use living_rules::sight::{Field, Gaze, GazeBand, Senses};
        let map = Map {
            w: 128,
            h: 128,
            tiles: vec![Terrain::Grass as u8; 128 * 128],
            blocked: Default::default(),
            cover: None,
            opaque: Default::default(),
            nav: Default::default(),
        };
        let field = Field { focal_deg: 70.0, side_deg: 110.0, side_share: 1.0 / 3.0, near_m: 2.0, margin_deg: 10.0 };
        let gaze = Gaze { band: GazeBand::Middle, ceiling: 48.0, ground: 24.0, glow: 48.0 };
        let sense_variants = [
            (Senses::round(14.0, 12.0), 48.0f32),
            (Senses { sight: 14.0, hearing: 12.0, field: Some(field), gaze: None }, 48.0),
            (Senses { sight: 14.0, hearing: 12.0, field: Some(field), gaze: Some(gaze) }, 48.0),
            (Senses { sight: 32.0, hearing: 12.0, field: Some(field), gaze: Some(gaze) }, 48.0),
            (Senses { sight: 14.0, hearing: 12.0, field: Some(field), gaze: Some(Gaze { glow: 0.0, ..gaze }) }, 0.0),
        ];
        let eye = (64.0f32, 64.0f32);
        let heading = 0.4f32;
        let mut skipped = 0usize;
        let mut asked = 0usize;
        for (senses, max_glow) in sense_variants {
            for kept in [None, Some(2.0f32)] {
                for deg_step in 0..36 {
                    let ang = heading + (deg_step as f32 * 10.0).to_radians();
                    for dist in [1.0f32, 3.0, 8.0, 14.0, 15.5, 28.0, 35.0, 48.0, 50.0] {
                        let at = (eye.0 + dist * ang.cos(), eye.1 + dist * ang.sin());
                        for g in [0.0f32, 10.0, 28.0, 48.0] {
                            let actual_glow = g.min(max_glow);
                            let mut called = false;
                            let lazy = super::sees_lazy_glow(&map, eye, heading, at, dist, &senses, max_glow, kept, || {
                                called = true;
                                actual_glow
                            });
                            let direct = living_rules::sight::sees(&map, eye, heading, at, dist, &senses, actual_glow, kept);
                            assert_eq!(lazy, direct, "mismatch senses={senses:?} kept={kept:?} deg={} dist={dist} g={actual_glow}", deg_step * 10);
                            if called { asked += 1; } else { skipped += 1; }
                        }
                    }
                }
            }
        }
        assert!(skipped > asked, "expected lazy glow to skip majority of candidates (skipped={skipped}, asked={asked})");
    }
}

// ---- the perceived set ---------------------------------------------------------------------

thread_local! {
    /// When each player's character was last swept (module cache; a fresh instance sweeps
    /// everyone once, staggered).
    static LAST: RefCell<HashMap<u32, u64>> = RefCell::new(HashMap::new());
    /// (b) battle law `crowd_sweep_n`: how many each player saw at its last sweep (module memory;
    /// a fresh instance sweeps at the ordinary period until it knows).
    static SEEN_N: RefCell<HashMap<u32, usize>> = RefCell::new(HashMap::new());
    /// The knowledge epochs each player's rows were last projected at, and the targets a
    /// reveal held for it then.
    static PROJECTED: RefCell<HashMap<u32, ((u64, u64), HashSet<u32>)>> = RefCell::new(HashMap::new());
}

/// What a tick's sweeps hand to its frames (`frame::deliver`): the players swept, and every
/// health reading the sweeps made this tick (`Shared.health`: `common::needs(&v, now).hp` and
/// `max_hp` at this `now`, or none for a body without `vitals`). A local value of the one tick
/// call, never kept across calls.
pub struct Swept {
    pub ids: Vec<u32>,
    pub health: HashMap<u32, Option<(f32, f32)>>,
}

/// Sweep the players whose turn it is (every tick, numbered `tick`; each player every
/// [`SWEEP_MS`]). Returns the players swept, whose sweeps share the step with frames
/// (`frame::deliver`), and the sweeps' health readings.
pub fn sweep(ctx: &ReducerContext, now: u64, tick: u64) -> Swept {
    // What the sweep keeps across ticks was worked out from rows as this instance saw them in
    // its last tick. `tick` is the committed clock's tick plus one, so it follows that tick only
    // if that tick committed and no other ran since. A tick rolled back (its number comes again)
    // or run by another instance (a gap) leaves memory that committed rows may contradict: it
    // goes, and every viewer is projected afresh (docs/PERCEPTION.md, "Module memory and
    // rollback"). The old path's epochs go with it, and frames compare whole scenes.
    let last = SWEPT_TICK.with(|t| t.replace(tick));
    if last.wrapping_add(1) != tick {
        KEPT.with(|k| k.borrow_mut().clear());
        PROJECTED.with(|p| p.borrow_mut().clear());
        HEARD_KEPT.with(|k| k.borrow_mut().clear());
        VITALS_KEPT.with(|k| k.borrow_mut().clear());
        crate::frame::all_full();
        if last != 0 {
            log::info!("sweep kept: cleared at tick {tick} (this instance's last sweep was at tick {last})");
        }
    }
    // Stage marks of those no longer alive go (rarely: once a second).
    if tick % 60 == 0 {
        CHANGED.with(|c| c.borrow_mut().retain(|id, _| ctx.db.character().id().find(*id).is_some_and(|c| c.alive)));
    }
    // Heed for players off: every `seen_throng` row goes, in this tick (nothing read while none
    // can exist).
    crate::throng::off_tick(ctx);
    // The people's characters and live body controller sessions (docs/NEURAL_BODY.md).
    let humans = crate::combat::viewers(ctx);
    if humans.is_empty() {
        return Swept { ids: Vec::new(), health: HashMap::new() };
    }
    let crowd_n = common::laws(ctx).crowd_sweep_n;
    let due: Vec<(u32, Identity)> = LAST.with(|l| {
        let mut l = l.borrow_mut();
        let ids: HashSet<u32> = humans.iter().map(|(h, _)| *h).collect();
        l.retain(|id, _| ids.contains(id));
        PROJECTED.with(|p| p.borrow_mut().retain(|id, _| ids.contains(id)));
        KEPT.with(|k| k.borrow_mut().retain(|id, _| ids.contains(id)));
        HEARD_KEPT.with(|k| k.borrow_mut().retain(|id, _| ids.contains(id)));
        let who: HashSet<Identity> = humans.iter().map(|(_, w)| *w).collect();
        TOUCHED.with(|t| t.borrow_mut().retain(|w, _| who.contains(w)));
        humans
            .into_iter()
            .filter(|(id, _)| {
                // A character first seen by this instance starts on its own phase.
                let last = *l.entry(*id).or_insert_with(|| turn_before(*id, now));
                // (b) `crowd_sweep_n`: in a crowd larger than n, the period grows with it (at most 3x).
                let period = match crowd_n {
                    n if n > 0.0 => {
                        let seen = SEEN_N.with(|s| s.borrow().get(id).copied().unwrap_or(0)) as f32;
                        (SWEEP_MS as f32 * (seen / n).clamp(1.0, 3.0)) as u64
                    }
                    _ => SWEEP_MS,
                };
                if now.saturating_sub(last) >= period {
                    // It keeps its own phase: its turn is a whole number of periods after the
                    // last. Taking `now` would put everyone due in a late tick on one phase, and
                    // then their sweeps would land in one tick ever after.
                    l.insert(*id, last + (now - last) / period * period);
                    true
                } else {
                    false
                }
            })
            .collect()
    });
    if due.is_empty() {
        return Swept { ids: Vec::new(), health: HashMap::new() };
    }
    // The order the due players are swept in, which decides whose writes come first within the
    // tick (row ids, shared memos): by id, starting at `tick` mod how many are due, so no one is
    // always first (growth-fix-2; the bystander wakes' rule). `humans()` comes from a std
    // `HashMap`, whose order on wasm32 follows memory addresses and so differed between runs
    // and builds.
    let mut due = due;
    due.sort_unstable_by_key(|(id, _)| *id);
    let start = common::tick_rotation(tick, due.len());
    due.rotate_left(start);
    let w = common::world(ctx);
    let map = common::map(ctx);
    // The memos pay only when two or more viewers sweep in the tick (a lone sweep would fill them
    // for no one).
    let laws = common::laws(ctx);
    let mut shared = Shared { check: laws.regard_cache_check, memo: due.len() > 1, keep: laws.sweep_keep_memory, keep_check: laws.sweep_keep_check, tick, ..Shared::default() };
    let mut swept = Vec::with_capacity(due.len());
    for (id, viewer) in due {
        // While profiling with detail: each viewer's sweep whole (docs/COMBAT_PHASE.md).
        let _detail = common::detail_span("sweep.one");
        crate::latency::nav(ctx, id, "player_sweep", tick, format_args!(""));
        sweep_one(ctx, id, viewer, &w, &map, now, Some(&mut shared));
        swept.push(id);
    }
    common::diag(|| "sweep:viewers", swept.len() as u64);
    Swept { ids: swept, health: shared.health.into_iter().collect() }
}

/// The latest moment at or before `now` on character `id`'s phase: each player's turns fall
/// [`SWEEP_MS`] apart on one of [`SWEEP_GROUPS`] phases, by id, so sweeps spread over that many
/// ticks whenever the players joined.
fn turn_before(id: u32, now: u64) -> u64 {
    let phase = (id as u64).wrapping_mul(37) % SWEEP_GROUPS * SWEEP_MS / SWEEP_GROUPS;
    now - (now + SWEEP_MS - phase) % SWEEP_MS
}

/// Work out a body controller session's perceived set now, as `sweep_now` does for a player
/// (docs/NEURAL_BODY.md): its first frame has what its character perceives. No lines are staged for
/// it (a body controller reads perceptions, not the character's lines).
pub fn sweep_viewer_now(ctx: &ReducerContext, id: u32, viewer: Identity, now: u64) {
    crate::combat::clear_feed(ctx, viewer);
    LAST.with(|l| l.borrow_mut().insert(id, turn_before(id, now)));
    PROJECTED.with(|p| p.borrow_mut().remove(&id));
    KEPT.with(|k| k.borrow_mut().remove(&id));
    sweep_one(ctx, id, viewer, &common::world(ctx), &common::map(ctx), now, None);
}

/// Work out one player's perceived set now (also right after a join or a return).
pub fn sweep_now(ctx: &ReducerContext, id: u32, viewer: Identity, now: u64) {
    crate::frame::catch_up_lines(ctx, id);
    crate::combat::clear_feed(ctx, viewer);
    // Its next turn stays on its phase: players who join together are not swept together.
    LAST.with(|l| l.borrow_mut().insert(id, turn_before(id, now)));
    PROJECTED.with(|p| p.borrow_mut().remove(&id));
    // Outside the tick: nothing is kept from it, and the next sweep projects every row afresh.
    KEPT.with(|k| k.borrow_mut().remove(&id));
    sweep_one(ctx, id, viewer, &common::world(ctx), &common::map(ctx), now, None);
}

/// What one tick's sweeps share (docs/COMBAT_PHASE.md, step 2): each creature's health, read
/// once, and each projection, worked out once per target and answer of the law. A projection is
/// a function of the target's record, its health, its look and the law's answer alone
/// (`project_as`), and no sweep writes any of those, so every viewer gets from it what working
/// it out afresh gives. Lives for one tick's sweeps, in the tick's own call.
#[derive(Default)]
struct Shared {
    health: IdMap<u32, Option<(f32, f32)>>,
    projections: IdMap<(u32, Regard), Projection>,
    /// Characters' records, read once (no sweep writes one).
    characters: IdMap<u32, Option<Rc<Character>>>,
    /// `regard_cache_check`: each projection given from the memo is compared with a fresh one.
    check: bool,
    /// Projections and records are kept for the next viewer (more than one sweeps this tick).
    memo: bool,
    /// The `sweep_keep_memory` law (a diagnostic, off in play): heard rows and health readings
    /// are kept in module memory across ticks (`HEARD_KEPT`, `VITALS_KEPT`); `keep_check`
    /// (`sweep_keep_check`) compares each kept value with the table.
    keep: bool,
    keep_check: bool,
    tick: u64,
}

/// `target`'s projection under the law's answer `r` now: from the tick's memo when there is one
/// (`Shared`), else worked out.
fn project_shared(ctx: &ReducerContext, shared: Option<&mut Shared>, r: Regard, target: &Character, now: u64) -> Projection {
    let Some(sh) = shared.filter(|sh| sh.memo) else { return project_as(ctx, r, target, now) };
    if let Some(p) = sh.projections.get(&(target.id, r)) {
        exact_count(3, 1);
        if sh.check {
            exact_count(4, 1);
            let fresh = project_as(ctx, r, target, now);
            if fresh != *p {
                exact_count(5, 1);
                log::error!("sweep exact: #{}'s projection under {r:?} from the memo {p:?} differs from a fresh one {fresh:?}", target.id);
            }
        }
        return p.clone();
    }
    let p = project_as(ctx, r, target, now);
    sh.projections.insert((target.id, r), p.clone());
    p
}

impl Shared {
    fn character(&mut self, ctx: &ReducerContext, id: u32) -> Option<Rc<Character>> {
        if !self.memo {
            return ctx.db.character().id().find(id).map(Rc::new);
        }
        self.characters.entry(id).or_insert_with(|| ctx.db.character().id().find(id).map(Rc::new)).clone()
    }
}

/// One player's sweep. `shared` is what the tick's sweeps share, when the sweep may keep what it
/// worked out (`KEPT`, in the tick); `None` outside the tick.
fn sweep_one(ctx: &ReducerContext, id: u32, viewer: Identity, w: &World, map: &Map, now: u64, mut shared: Option<&mut Shared>) {
    let setup = common::detail_span("sweep.setup");
    let Some(b) = ctx.db.body().id().find(id) else { return };
    let Some(me) = ctx.db.character().id().find(id) else { return };
    let here = pos(&b, now);
    let heading = common::facing_at(&b, now);
    let senses = common::senses_of(ctx, id, w, now);
    let sight = senses.sight;
    let rows: Vec<Perceived> = ctx.db.perceived().viewer().filter(viewer).collect();
    let had: IdSet<u32> = rows.iter().map(|p| p.body).collect();
    let mut seen: HashSet<u32> = HashSet::new();
    let scheduled = shared.is_some();
    // How far each one seen is, from the chunk cache (`kept_sweep` checks it is current).
    let mut near: HashMap<u32, f32> = HashMap::new();
    let keep = common::laws(ctx).keep_seen_m;
    // Gathered within the viewer's sight, or the farthest glow when the world's laws light
    // people (a carried torch, lamplight); each is then seen by the one sight rule: its reach
    // in that direction (the field, when the world's law gives one), the light on it, and a
    // clear line. A creature already seen keeps the margins (`keep_seen_m`, the field's angle).
    let (gather, lit) = common::gather_radius(ctx, &senses, keep);
    let max_glow = if lit { senses.gaze.map_or_else(|| common::scripts(ctx).reach().glow, |g| g.glow) } else { 0.0 };
    drop(setup);
    let sight_span = common::detail_span("sight.player_candidates");
    let mut candidates = 0u64;
    // One gather serves sight and hearing (docs/COMBAT_PHASE.md, step 2), within the larger of
    // the two reaches. Each keeps exactly what a gather of its own would have given: within its
    // reach and filed under a chunk its own reach covers (`creatures_near_filed`). What is heard
    // is told only while the senses have a field (`heard`).
    let hearing_r = if senses.field.is_some() && senses.hearing > 0.0 { senses.hearing } else { 0.0 };
    let reach = gather.max(hearing_r);
    let gathering = common::detail_span("sight.gather");
    let crowd = common::creatures_near_filed(ctx, here, reach, now);
    let sight_chunks = (gather < reach).then(|| living_rules::map::chunks_around(here.0, here.1, gather));
    drop(gathering);
    let mut glow_reader = (max_glow > 0.0).then(|| common::GlowReader::new(ctx, now));
    for (c, chunk) in &crowd {
        if c.id == id || c.dist > gather || sight_chunks.as_ref().is_some_and(|k| !k.contains(chunk)) {
            continue;
        }
        candidates += 1;
        let kept = had.contains(&c.id).then_some(keep);
        if sees_lazy_glow(map, here, heading, c.pos, c.dist, &senses, max_glow, kept, || {
            glow_reader.as_mut().map_or(0.0, |g| g.glow_of_at(ctx, c.id, c.pos, w))
        }) {
            seen.insert(c.id);
            near.insert(c.id, c.dist);
        }
    }
    drop(sight_span);
    // (a) battle law `far_cap` (docs/BATTLE_LAWS.md): at most this many seen, whoever is engaged
    // with the player first, then the nearest; the rest are neither seen nor heard this sweep.
    // Under heed for players (`heed_players`), heed's split in its place, never both
    // (docs/ATTENTION_BUDGET.md, "Player-side interface"): the individuals are the seen set (so
    // `perceived`, the copies, the scene and its cues, the projections follow them), the throng
    // is counted in `seen_throng` and, like the capped, not heard.
    let mut capped: HashSet<u32> = HashSet::new();
    let cap = common::laws(ctx).far_cap as usize;
    let heeding = crate::heed::applies(ctx, id);
    // The throng, and whether the heed pass ran at this sweep (its cells are worked out then).
    let mut heeded: Option<(Vec<NearCreature>, bool)> = None;
    if heeding {
        let _heed = common::detail_span("sweep.heed");
        let mut in_sight: Vec<NearCreature> = crowd.iter().filter(|(c, _)| seen.contains(&c.id)).map(|(c, _)| c.clone()).collect();
        in_sight.sort_by(|a, b| a.dist.total_cmp(&b.dist).then(a.id.cmp(&b.id)));
        let before = crate::heed::last_pass(id);
        let (_individuals, thr) = crate::heed::split(ctx, &me, here, in_sight, now);
        for c in &thr {
            seen.remove(&c.id);
            near.remove(&c.id);
            capped.insert(c.id);
        }
        heeded = Some((thr, crate::heed::last_pass(id) != before));
    } else if cap > 0 && seen.len() > cap {
        let engaged = crate::frame::engaged_with(id);
        let keep_engaged = seen.iter().filter(|b| engaged.contains(b)).count();
        let mut rest: Vec<(f32, u32)> = seen.iter().filter(|b| !engaged.contains(b)).map(|b| (near.get(b).copied().unwrap_or(f32::MAX), *b)).collect();
        rest.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        for (_, b) in rest.into_iter().skip(cap.saturating_sub(keep_engaged)) {
            seen.remove(&b);
            near.remove(&b);
            capped.insert(b);
        }
        common::diag(|| "far_cap:dropped", capped.len() as u64);
    }
    SEEN_N.with(|s| s.borrow_mut().insert(id, seen.len()));
    common::diag(|| "sweep:candidates", candidates);
    common::diag(|| "sweep:seen", seen.len() as u64);
    if scheduled && senses.gaze.is_some() {
        let _detail = common::detail_span("sweep.attention");
        crate::attention::project(ctx, id, &senses, now);
    }
    let hearing = common::detail_span("sweep.hear");
    let now_heard: Vec<NearCreature> = if hearing_r > 0.0 {
        let hear_chunks = (hearing_r < reach).then(|| living_rules::map::chunks_around(here.0, here.1, hearing_r));
        let mut v: Vec<NearCreature> = crowd
            .iter()
            .filter(|(c, chunk)| c.id != id && c.dist <= hearing_r && !seen.contains(&c.id) && !capped.contains(&c.id) && hear_chunks.as_ref().is_none_or(|k| k.contains(chunk)))
            .map(|(c, _)| c.clone())
            .collect();
        v.sort_by(|a, b| a.dist.total_cmp(&b.dist));
        v
    } else {
        Vec::new()
    };
    if common::laws(ctx).regard_cache_check {
        check_gather(ctx, id, here, gather, &crowd, sight_chunks.as_deref(), &seen, &now_heard, now);
    }
    let keep = shared.as_deref().map(|sh| (sh.keep, sh.keep_check));
    hear(ctx, id, viewer, here, &seen, now_heard, keep, now);
    drop(hearing);
    // What it remembers of resources here (talk-places): the look a mind takes at its noticing.
    crate::stock::look(ctx, &me, here, || sight, now);
    if common::laws(ctx).perceived_holds_on {
        crate::stores::look(ctx, me.id, here, now);
    }
    let sight_rows = common::detail_span("sweep.rows");
    let rows_out = common::detail_span("rows.out");
    for p in &rows {
        if !seen.contains(&p.body) {
            ctx.db.perceived().id().delete(p.id);
            crate::frame::drop_copies(ctx, id, viewer, p.body);
        }
    }
    drop(rows_out);
    let entered: Vec<u32> = seen.iter().filter(|b| !had.contains(b)).copied().collect();
    // (In any order: each goes, whatever the order.)
    let gone_from_sight: Vec<u32> = had.iter().filter(|b| !seen.contains(b)).copied().collect();
    common::diag(|| "visible:add", entered.len() as u64);
    common::diag(|| "visible:drop", gone_from_sight.len() as u64);
    let left = !gone_from_sight.is_empty();
    let rows_in = common::detail_span("rows.in");
    for body in &entered {
        ctx.db.perceived().insert(Perceived { id: 0, viewer, body: *body, since_ms: now });
        // How it moves, as it is now; frames keep it current (`frame.rs`).
        if let Some(b) = ctx.db.body().id().find(*body) {
            crate::frame::new_motion(ctx, id, viewer, &b);
        }
    }
    drop(rows_in);
    drop(sight_rows);
    let scene = common::detail_span("sweep.scene");
    crate::frame::scene(ctx, id, viewer, &seen, &near, now);
    drop(scene);
    match heeded {
        Some((throng, passed)) => {
            crate::frame::set_throng(id, capped.into_iter().collect());
            crate::throng::show(ctx, id, viewer, here, &throng, passed, now);
        }
        None => crate::frame::clear_throng(id),
    }
    // The projections, kept or afresh, to the end of the sweep.
    let _projecting = common::detail_span("sweep.project");
    // The projections follow: a row per creature in the scene (itself included), projected
    // when it comes into sight, and again only when an input of the law changed: whom the
    // viewer knows (its knowledge epoch, or this instance has not projected it yet), a reveal
    // that holds or has just stopped holding, and its own row (exact health). Band changes
    // reach the rows through `health_moved`.
    let epoch = knowledge_epoch(ctx, id);
    let revealing: HashSet<u32> = ctx.db.reveal().observer().filter(id).filter(|r| r.until_ms > now).map(|r| r.target).collect();
    let (all, mut again) = PROJECTED.with(|p| {
        let mut p = p.borrow_mut();
        match p.insert(id, (epoch, revealing.clone())) {
            Some((e, old)) if e == epoch => (false, old.union(&revealing).copied().collect::<HashSet<u32>>()),
            _ => (true, HashSet::new()),
        }
    });
    let touched = TOUCHED.with(|t| t.borrow_mut().remove(&viewer)).unwrap_or_default();
    // A law that reads how far the target is (names only within a distance) may answer
    // otherwise as anyone moves. In the tick, with shared answers on, each row is projected
    // again only when something it was projected from has changed (`kept_sweep`); otherwise
    // every row is projected again, and written only if it changed.
    let dist_law = common::scripts(ctx).regard_reads_dist();
    if dist_law && common::laws(ctx).regard_cache {
        if let Some(shared) = shared.as_deref_mut() {
            let sight = Sight { here, near: &near, seen: &seen, entered: &entered, gone: &gone_from_sight, revealing: &revealing, touched: &touched };
            kept_sweep(ctx, &me, viewer, w, &sight, shared, now);
            return;
        }
    }
    // Rows written by this path were not kept: the next kept sweep starts afresh.
    KEPT.with(|k| k.borrow_mut().remove(&id));
    let all = all || dist_law;
    // The viewer's own row (its exact health drifting between blows) is projected again about
    // once a second; blows reach it at once through `health_moved`.
    let own_due = (now / SWEEP_MS) % 5 == id as u64 % 5;
    // Nothing came or went and no input changed: only that row.
    if !all && again.is_empty() && entered.is_empty() && !left {
        if own_due {
            if let Some(p) = ctx.db.projected().body().filter(id).find(|p| p.own && p.viewer == viewer) {
                let pr = project_shared(ctx, shared, regard(ctx, &me, &me, now), &me, now);
                if !pr.same_as(&p) {
                    proj_update(ctx, pr.into_row(viewer, id, true, p.id));
                }
                return;
            }
        } else {
            return;
        }
    }
    if own_due {
        again.insert(id);
    }
    seen.insert(id);
    let mut have: HashSet<u32> = HashSet::new();
    for p in ctx.db.projected().viewer().filter(viewer).collect::<Vec<_>>() {
        if !seen.contains(&p.body) || p.own != (p.body == id) || !have.insert(p.body) {
            proj_delete(ctx, p.id);
            continue;
        }
        if all || again.contains(&p.body) {
            let Some(t) = ctx.db.character().id().find(p.body) else { continue };
            let pr = project_shared(ctx, shared.as_deref_mut(), regard(ctx, &me, &t, now), &t, now);
            if !pr.same_as(&p) {
                proj_update(ctx, pr.into_row(viewer, p.body, p.own, p.id));
            }
        }
    }
    // Each newcomer's band as the projection just written grants it (`show_fighter` would read
    // that row and the health back).
    let mut bands: IdMap<u32, u8> = IdMap::default();
    for body in seen.difference(&have) {
        let Some(t) = ctx.db.character().id().find(*body) else { continue };
        let pr = project_shared(ctx, shared.as_deref_mut(), regard(ctx, &me, &t, now), &t, now);
        bands.insert(*body, pr.band);
        proj_insert(ctx, pr.into_row(viewer, *body, *body == id, 0));
    }
    // The move of each newcomer that has fought, with the band its projection grants.
    for body in &entered {
        let near = crate::frame::is_near(id, *body);
        crate::frame::show_fighter(ctx, id, viewer, *body, near, true, now, bands.get(body).copied());
        crate::frame::show_doing(ctx, id, viewer, *body, near);
    }
}

// ---- the `memory_test` law: proving that nothing kept in memory outlives a failed step ----

thread_local! {
    /// The `memory_test` law's value as the last tick read it (`set_memory_test`).
    static MEMORY_TEST: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// What the `memory_test` law asks (a diagnostic, 0 in play; docs/PERCEPTION.md, "Module memory
/// and rollback"): 1 the tick fails after its sweep, 2 it panics there, 3 `place_at` fails after
/// moving the body, 4 `kill` fails after the death, 5 `join` fails after its sweep, 6 the marks
/// kept in module memory (`answers_changed`, a row touched, a stage) are dropped, as if their
/// reducer had run in another instance.
pub fn memory_test(ctx: &ReducerContext) -> u8 {
    let v = common::laws(ctx).memory_test.round().clamp(0.0, 9.0) as u8;
    MEMORY_TEST.with(|m| m.set(v));
    v
}

fn marks_dropped() -> bool {
    MEMORY_TEST.with(|m| m.get()) == 6
}

/// The reducer fails here when the `memory_test` law names `step`, after what it did so far.
pub fn fail_for_test(ctx: &ReducerContext, step: u8, what: &str) -> Result<(), String> {
    if memory_test(ctx) == step {
        log::warn!("memory_test {step}: {what} fails on purpose (its writes roll back; module memory does not)");
        return Err(format!("memory_test {step}: {what} fails on purpose"));
    }
    Ok(())
}

// ---- what a sweep keeps across ticks, for a law that reads distance ------------------------
//
// A row is the projection of its target as of the viewer's last sweep. Under a `perceived_of`
// that reads `p.dist` (Cullet's `known_within`), the old sweep projected every row again at
// every sweep, nearly always to the same result. The sweep now keeps, per viewer and target, what
// the row was projected from, and projects it again only when one of those has changed:
//
// - **The law's input** (`RegardIn`): the viewer's know-how, the script and the night are the
//   viewer's own (checked each sweep); whether it knows the target's name is kept while no write
//   that can change it happened (`answers_changed`, the knowledge epochs) and asked again after
//   one; what a reveal shows is not kept (a target with a reveal held now or at the last sweep is
//   projected again, as on every world); the distance is kept as the law's band round it: the
//   run of whole metres over which the law gives the same answer for the rest of the input
//   (`law_band_of`).
// - **The target**: its health as the row shows it, read again each sweep (once per creature per
//   tick); its stage, through `character_changed`. Name, kind and home are fixed at creation, and
//   a look change rewrites every row in place (`look::reproject`).
// - **The row itself**: a write from elsewhere (`health_moved`, a frame's band) marks it
//   (`row_touched`), and it is projected again.
//
// So each row equals what projecting it afresh gives at every sweep, as before: the
// `regard_cache_check` law compares every row with a fresh projection after each kept sweep and
// counts any difference (`sweep kept: … differed=N`). This memory only spares work: empty (a new
// instance, a tick not seen, `sweep_now`), the next sweep projects every row afresh.

thread_local! {
    /// The law's answers by distance, whole metres from 0, for each input without it (`dist` 0),
    /// for the script they came from: the law's bands. Filled from `regard_of` 16 m beyond the
    /// farthest asked, so a band ends at a cut of the law or at the last metre filled.
    static BANDS: RefCell<Option<(Rc<Scripts>, HashMap<RegardIn, Vec<Regard>>)>> = const { RefCell::new(None) };
    /// What each player's rows were projected from, by its character (`kept_sweep`).
    static KEPT: RefCell<HashMap<u32, Viewing>> = RefCell::new(HashMap::new());
    /// The tick of this instance's last sweep: a gap clears `KEPT`.
    static SWEPT_TICK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Rows written outside the sweep since the viewer's last sweep, by viewer.
    static TOUCHED: RefCell<HashMap<Identity, HashSet<u32>>> = RefCell::new(HashMap::new());
    /// When each character's projected record last changed (its stage), on `MARKS`' count.
    static CHANGED: RefCell<HashMap<u32, u64>> = RefCell::new(HashMap::new());
    static MARKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Rows kept, rows projected again, sweeps that projected every row, and (while
    /// `regard_cache_check` holds) rows compared with a fresh projection and those that
    /// differed, since the last report.
    static KEPT_COUNTS: std::cell::Cell<[u64; 5]> = const { std::cell::Cell::new([0; 5]) };
}

struct Viewing {
    who: Identity,
    script: Rc<Scripts>,
    night: bool,
    /// The committed knowledge epochs (`knowledge_epoch`: everyone's, its own) it was projected at.
    epoch: (u64, u64),
    knows: Rc<Vec<String>>,
    revealing: HashSet<u32>,
    rows: IdMap<u32, Kept>,
    /// Sweeps since every row was projected afresh: at [`KEPT_REFRESH_SWEEPS`] it is again.
    sweeps: u32,
}

/// Every this many sweeps (about 30 s at [`SWEEP_MS`]) a viewer's rows are all projected afresh
/// whatever was kept, staggered by id: a bound on how long anything a mark should have told the
/// sweep, and did not reach it, can stand (a mark in another instance's memory).
const KEPT_REFRESH_SWEEPS: u32 = 150;

/// What one row was projected from.
#[derive(Clone, Copy)]
struct Kept {
    /// The law's band round the distance it was projected at (whole metres, inclusive).
    lo: u16,
    hi: u16,
    known: bool,
    precision: Precision,
    health: (u8, f32, f32),
    mark: u64,
}

/// What the sweep saw of one viewer this time.
struct Sight<'a> {
    here: (f32, f32),
    near: &'a HashMap<u32, f32>,
    seen: &'a HashSet<u32>,
    entered: &'a [u32],
    gone: &'a [u32],
    revealing: &'a HashSet<u32>,
    touched: &'a HashSet<u32>,
}

/// Character `id`'s projected record changed (its stage): rows of it are projected again.
pub fn character_changed(id: u32) {
    if marks_dropped() {
        return;
    }
    let n = MARKS.with(|m| {
        m.set(m.get() + 1);
        m.get()
    });
    CHANGED.with(|c| c.borrow_mut().insert(id, n));
}

/// `viewer`'s row of `body` was written outside the sweep.
fn row_touched(viewer: Identity, body: u32) {
    if marks_dropped() {
        return;
    }
    TOUCHED.with(|t| t.borrow_mut().entry(viewer).or_default().insert(body));
}

/// A frame wrote `viewer`'s row of `body` (its band).
pub fn row_written(viewer: Identity, body: u32) {
    row_touched(viewer, body);
}

fn count(i: usize, n: u64) {
    KEPT_COUNTS.with(|c| {
        let mut v = c.get();
        v[i] += n;
        c.set(v);
    });
}

/// One log line a second while profiling or checking: what the kept sweeps did.
pub fn report_kept(ctx: &ReducerContext) {
    let [kept, again, full, compared, differed] = KEPT_COUNTS.with(|c| c.replace([0; 5]));
    let [checked, sight_differed, heard_differed, memo, memo_compared, memo_differed] = EXACT_COUNTS.with(|c| c.replace([0; 6]));
    let [k_heard, k_heard_read, k_heard_compared, k_heard_differed, k_health, k_health_read, k_health_compared, k_health_differed, k_band_differed] = KEEP_COUNTS.with(|c| c.replace([0; 9]));
    let laws = common::laws(ctx);
    if !laws.regard_cache_check && !laws.sweep_keep_check && !common::profiling() {
        return;
    }
    // Which module instance this is: the stamp of the first report it made (a trap replaces the
    // instance, and its memory, in 2.14.1).
    let born = INSTANCE_BORN.with(|b| *b.get_or_init(|| common::stamp(ctx)));
    if kept + again > 0 {
        log::info!("sweep kept: kept={kept} projected={again} full={full} compared={compared} differed={differed} instance={born}");
    }
    if k_heard + k_heard_read + k_health + k_health_read > 0 {
        log::info!("sweep keep: heard_kept={k_heard} heard_read={k_heard_read} heard_compared={k_heard_compared} heard_differed={k_heard_differed} health_kept={k_health} health_read={k_health_read} health_compared={k_health_compared} health_differed={k_health_differed} health_band_differed={k_band_differed} instance={born}");
    }
    if checked + memo > 0 {
        log::info!("sweep exact: gathers_checked={checked} sight_differed={sight_differed} heard_differed={heard_differed} memo={memo} memo_compared={memo_compared} memo_differed={memo_differed}");
    }
}

thread_local! {
    static INSTANCE_BORN: std::cell::OnceCell<i64> = const { std::cell::OnceCell::new() };
}

/// The law's answer for `input` (its `dist` ignored) at `d` whole metres, and its band round `d`.
fn law_band_of(sc: &Rc<Scripts>, input: &RegardIn, d: u16, check: bool) -> (Regard, u16, u16) {
    BANDS.with(|b| {
        let mut b = b.borrow_mut();
        if b.as_ref().map_or(true, |(s, _)| !Rc::ptr_eq(s, sc)) {
            *b = Some((sc.clone(), HashMap::new()));
        }
        let map = &mut b.as_mut().unwrap().1;
        // Its key is the input at distance 0, cloned only the first time it is asked.
        let zeroed;
        let key = if input.dist == 0 {
            input
        } else {
            zeroed = RegardIn { dist: 0, ..input.clone() };
            &zeroed
        };
        if !map.contains_key(key) {
            map.insert(key.clone(), Vec::new());
        }
        let answers = map.get_mut(key).unwrap();
        let want = ((d as usize / 16 + 2) * 16).min(u16::MAX as usize + 1);
        while answers.len() < want {
            let m = answers.len() as u16;
            answers.push(regard_of(sc, RegardIn { dist: m, ..key.clone() }, check));
        }
        let (lo, hi) = living_rules::sight::law_band(answers, d as usize);
        (answers[d as usize], lo as u16, hi as u16)
    })
}

/// How far `body` is from the viewer at `here` for the law, as `regard_dist` works it out: from
/// the chunk cache's position when that is the row's (`cached_body_current`), from the row otherwise.
fn dist_for_law(ctx: &ReducerContext, here: (f32, f32), body: u32, near: Option<f32>, now: u64) -> u16 {
    let d = match near {
        Some(d) if common::cached_body_current(body, now) => d,
        _ => match {
            common::diag(|| "sweep:dist_read", 1);
            ctx.db.body().id().find(body)
        } {
            Some(b) => common::dist(here, pos(&b, now)),
            None => return 0,
        },
    };
    d.ceil().clamp(0.0, u16::MAX as f32) as u16
}

/// A creature's health now, once per tick for every viewer. Under the `sweep_keep_memory` law
/// (a diagnostic) from its vitals row as a sweep last read it, within [`VITALS_KEEP_TICKS`] and
/// unless `health_moved` marked it since: inexact (see `VITALS_KEPT`).
fn health_now(ctx: &ReducerContext, shared: &mut Shared, id: u32, now: u64) -> Option<(f32, f32)> {
    let (keep, check, tick) = (shared.keep, shared.keep_check, shared.tick);
    *shared.health.entry(id).or_insert_with(|| {
        if keep {
            let kept = VITALS_KEPT.with(|k| k.borrow().get(&id).filter(|(at, _)| tick.saturating_sub(*at) < VITALS_KEEP_TICKS).map(|(_, v)| v.clone()));
            if let Some(v) = kept {
                keep_count(4, 1);
                let hp = v.as_ref().map(|v| (common::needs(v, now).hp, v.max_hp));
                if check {
                    keep_count(6, 1);
                    let fresh = ctx.db.vitals().id().find(id).map(|v| (common::needs(&v, now).hp, v.max_hp));
                    let band = |h: Option<(f32, f32)>| h.map(|(hp, max)| living_rules::combat::band(hp, max));
                    if fresh.map(|(a, b)| (a.to_bits(), b.to_bits())) != hp.map(|(a, b)| (a.to_bits(), b.to_bits())) {
                        keep_count(7, 1);
                    }
                    if band(fresh) != band(hp) {
                        keep_count(8, 1);
                    }
                }
                return hp;
            }
        }
        common::diag(|| "sweep:health_read", 1);
        let v = ctx.db.vitals().id().find(id);
        let hp = v.as_ref().map(|v| (common::needs(v, now).hp, v.max_hp));
        if keep {
            keep_count(5, 1);
            VITALS_KEPT.with(|k| k.borrow_mut().insert(id, (tick, v)));
        }
        hp
    })
}

/// `health_as` from a health reading.
fn health_from(precision: Precision, hp: Option<(f32, f32)>) -> (u8, f32, f32) {
    let (hp, max_hp) = hp.unwrap_or((0.0, 0.0));
    let band = living_rules::combat::band(hp, max_hp);
    health_fields(match precision {
        Precision::None => None,
        Precision::Band => Some(HealthSeen { band, exact: None }),
        Precision::Exact => Some(HealthSeen { band, exact: Some((hp, max_hp)) }),
    })
}

/// The sweep of one player's projections under a law that reads distance (see above).
fn kept_sweep(ctx: &ReducerContext, me: &Character, viewer: Identity, w: &World, s: &Sight, shared: &mut Shared, now: u64) {
    let id = me.id;
    let sc = common::scripts(ctx);
    let night = common::night(ctx, w, now);
    let epoch = knowledge_epoch(ctx, id);
    let had = KEPT.with(|k| k.borrow_mut().remove(&id));
    // Due for its periodic full projection: its count starts again from 0. A viewer kept for the
    // first time starts at an offset by id, so a crowd's refreshes spread over the period.
    let refresh = had.as_ref().is_some_and(|v| v.sweeps >= KEPT_REFRESH_SWEEPS);
    let mut kept = had.filter(|v| v.who == viewer && Rc::ptr_eq(&v.script, &sc) && v.night == night && !refresh);
    // After a committed write that can change whom it knows or what it knows how to do (its
    // `knowledge_epoch` row, or row 0 for a community's members): its know-how again, and
    // whether it knows each target's name.
    let mut ask_known = false;
    if let Some(v) = kept.as_mut() {
        if v.epoch != epoch {
            let knows = known_techniques(ctx, id);
            if *knows != *v.knows {
                kept = None;
            } else {
                ask_known = true;
            }
        }
    }
    let full = kept.is_none();
    let start = if refresh { 0 } else { id % KEPT_REFRESH_SWEEPS };
    let mut v = kept.unwrap_or_else(|| Viewing { who: viewer, script: sc.clone(), night, epoch, knows: known_techniques(ctx, id), revealing: HashSet::new(), rows: IdMap::default(), sweeps: start });
    v.sweeps += 1;
    v.epoch = epoch;
    let dist = |body: u32| if body == id { 0 } else { dist_for_law(ctx, s.here, body, s.near.get(&body).copied(), now) };
    let mut again: Vec<u32> = Vec::new();
    let testing = common::detail_span("project.test");
    if full {
        count(2, 1);
        // Every row afresh: the rows not of what is seen now go, and each seen gets one.
        v.rows.clear();
        let mut have: HashSet<u32> = HashSet::new();
        for p in ctx.db.projected().viewer().filter(viewer).collect::<Vec<_>>() {
            if !(p.body == id || s.seen.contains(&p.body)) || p.own != (p.body == id) || !have.insert(p.body) {
                proj_delete(ctx, p.id);
            }
        }
        again.extend(s.seen.iter().copied());
        again.push(id);
    } else {
        for body in s.gone {
            v.rows.remove(body);
            for p in ctx.db.projected().by_viewer_body().filter((viewer, *body)).map(|p| p.id).collect::<Vec<_>>() {
                proj_delete(ctx, p);
            }
        }
        let fresh: IdSet<u32> = s.entered.iter().copied().collect();
        let mut held = 0;
        for body in s.seen.iter().copied().chain(std::iter::once(id)) {
            let changed = match v.rows.get(&body) {
                _ if fresh.contains(&body) => true,
                None => true,
                Some(k) => {
                    s.revealing.contains(&body)
                        || v.revealing.contains(&body)
                        || s.touched.contains(&body)
                        || CHANGED.with(|c| c.borrow().get(&body).is_some_and(|m| *m > k.mark))
                        || !(k.lo..=k.hi).contains(&dist(body))
                        || (ask_known && shared.character(ctx, body).map_or(true, |t| knows_name(ctx, me, &t) != k.known))
                        // Where the law hides health its fields are the same whatever it is:
                        // no need to read it.
                        || (k.precision != Precision::None && health_from(k.precision, health_now(ctx, shared, body, now)) != k.health)
                }
            };
            if changed {
                again.push(body);
            } else {
                held += 1;
            }
        }
        count(0, held);
    }
    drop(testing);
    count(1, again.len() as u64);
    v.revealing = s.revealing.clone();
    let knows = v.knows.clone();
    // Projected first, then written: a projection reads none of the rows the writes touch
    // (`projected`, its mirror), so the order of writes and their ids are as before.
    let law = common::detail_span("project.regard");
    // The law's input for each target (`RegardIn`, its distance apart) is the viewer's own kind,
    // know-how and night, the target's kind, whether the viewer knows its name, whether it is
    // the viewer, and what a reveal shows of it. A target no reveal holds for (`revealing`, read
    // this sweep) has nothing revealed, so its input is one of a few this sweep, built once each;
    // the law's answer and band at each whole metre are then asked once per input.
    let mut inputs: Vec<RegardIn> = Vec::new();
    let mut answers: IdMap<(usize, u16), (Regard, u16, u16)> = IdMap::default();
    let mut regards: Vec<(Rc<Character>, Regard, u16, u16, bool)> = Vec::with_capacity(again.len());
    let check_regard = common::laws(ctx).regard_cache_check;
    for body in again {
        let Some(t) = shared.character(ctx, body) else {
            v.rows.remove(&body);
            continue;
        };
        let known = knows_name(ctx, me, &t);
        let own = t.id == id;
        let d = dist(body);
        let (r, lo, hi) = if s.revealing.contains(&t.id) {
            let input = RegardIn { observer_kind: me.kind.clone(), knows: knows.to_vec(), target_kind: t.kind.clone(), known, revealed: revealed(ctx, id, t.id, now), own, night, dist: 0 };
            law_band_of(&sc, &input, d, check_regard)
        } else {
            let i = match inputs.iter().position(|x| x.target_kind == t.kind && x.known == known && x.own == own) {
                Some(i) => i,
                None => {
                    inputs.push(RegardIn { observer_kind: me.kind.clone(), knows: knows.to_vec(), target_kind: t.kind.clone(), known, revealed: Vec::new(), own, night, dist: 0 });
                    inputs.len() - 1
                }
            };
            *answers.entry((i, d)).or_insert_with(|| law_band_of(&sc, &inputs[i], d, check_regard))
        };
        regards.push((t, r, lo, hi, known));
    }
    drop(law);
    let as_span = common::detail_span("project.as");
    let mark = MARKS.with(|m| m.get());
    let mut projected: Vec<(u32, Projection)> = Vec::with_capacity(regards.len());
    for (t, r, lo, hi, known) in regards {
        let pr = project_shared(ctx, Some(shared), r, &t, now);
        v.rows.insert(t.id, Kept { lo, hi, known, precision: r.health, health: (pr.band, pr.hp, pr.max_hp), mark });
        projected.push((t.id, pr));
    }
    drop(as_span);
    let writing = common::detail_span("project.write");
    // Each body's band as the projection written here grants it, for `show_fighter` below.
    let mut bands: IdMap<u32, u8> = IdMap::default();
    for (body, pr) in projected {
        let own = body == id;
        bands.insert(body, pr.band);
        let rows: Vec<Projected> = ctx.db.projected().by_viewer_body().filter((viewer, body)).collect();
        match rows.as_slice() {
            [p] if p.own == own => {
                if !pr.same_as(p) {
                    common::diag(|| "project:update", 1);
                    proj_update(ctx, pr.into_row(viewer, body, own, p.id));
                } else {
                    common::diag(|| "project:same", 1);
                }
            }
            _ => {
                for p in &rows {
                    proj_delete(ctx, p.id);
                }
                common::diag(|| "project:insert", 1);
                proj_insert(ctx, pr.into_row(viewer, body, own, 0));
            }
        }
    }
    drop(writing);
    // The move of each newcomer that has fought, with the band its projection grants.
    let showing = common::detail_span("project.show");
    for body in s.entered {
        let near = crate::frame::is_near(id, *body);
        crate::frame::show_fighter(ctx, id, viewer, *body, near, true, now, bands.get(body).copied());
        crate::frame::show_doing(ctx, id, viewer, *body, near);
    }
    drop(showing);
    if common::laws(ctx).regard_cache_check {
        check_rows(ctx, me, viewer, s.seen, now);
    }
    KEPT.with(|k| k.borrow_mut().insert(id, v));
}

/// Every row of `viewer` against a fresh projection (`project`, the law asked afresh): one row
/// for each seen and for itself, each what projecting it now gives.
fn check_rows(ctx: &ReducerContext, me: &Character, viewer: Identity, seen: &HashSet<u32>, now: u64) {
    let rows: Vec<Projected> = ctx.db.projected().viewer().filter(viewer).collect();
    let mut differed = 0;
    let bodies: HashSet<u32> = rows.iter().map(|p| p.body).collect();
    if rows.len() != seen.len() + 1 || bodies.len() != rows.len() || !bodies.contains(&me.id) || !seen.iter().all(|b| bodies.contains(b)) {
        differed += 1;
        log::error!("sweep kept: #{}'s rows are of {} bodies ({} rows), not the {} seen and itself", me.id, bodies.len(), rows.len(), seen.len());
    }
    for p in &rows {
        let Some(t) = ctx.db.character().id().find(p.body) else { continue };
        let fresh = project(ctx, me, &t, now);
        if !fresh.same_as(p) || p.own != (p.body == me.id) {
            differed += 1;
            log::error!("sweep kept: #{}'s row of #{} {p:?} differs from a fresh projection {fresh:?}", me.id, p.body);
        }
    }
    count(3, rows.len() as u64);
    count(4, differed);
}

thread_local! {
    /// While `regard_cache_check` holds, since the last report: sweeps whose one gather was
    /// compared with the two it replaces, and those that differed for sight or for hearing;
    /// projections given from the tick's memo, those compared with a fresh one and those that
    /// differed.
    static EXACT_COUNTS: std::cell::Cell<[u64; 6]> = const { std::cell::Cell::new([0; 6]) };
}

fn exact_count(i: usize, n: u64) {
    EXACT_COUNTS.with(|c| {
        let mut v = c.get();
        v[i] += n;
        c.set(v);
    });
}

/// The sweep's one gather against the two it replaces (`creatures_near` within the sight
/// gather, and `heard`): the same creatures, at the same places and distances, for each.
#[allow(clippy::too_many_arguments)]
fn check_gather(ctx: &ReducerContext, id: u32, here: (f32, f32), gather: f32, crowd: &[(NearCreature, u32)], sight_chunks: Option<&[u32]>, seen: &HashSet<u32>, now_heard: &[NearCreature], now: u64) {
    let key = |c: &NearCreature| (c.id, c.pos.0.to_bits(), c.pos.1.to_bits(), c.dist.to_bits(), c.kind.to_string());
    let sorted = |mut v: Vec<(u32, u32, u32, u32, String)>| {
        v.sort();
        v
    };
    let old_sight = sorted(common::creatures_near(ctx, here, gather, now).iter().filter(|c| c.id != id).map(key).collect());
    let new_sight = sorted(crowd.iter().filter(|(c, chunk)| c.id != id && c.dist <= gather && sight_chunks.is_none_or(|k| k.contains(chunk))).map(|(c, _)| key(c)).collect());
    let old_heard: Vec<_> = heard(ctx, id, here, seen, now).iter().map(key).collect();
    let new_heard: Vec<_> = now_heard.iter().map(key).collect();
    exact_count(0, 1);
    if old_sight != new_sight {
        exact_count(1, 1);
        log::error!("sweep exact: #{id}'s sight gather differs: {} against {} creatures", new_sight.len(), old_sight.len());
    }
    // Nearest first in both; creatures at exactly the same distance may come in either order.
    if sorted(old_heard.clone()) != sorted(new_heard.clone()) {
        exact_count(2, 1);
        log::error!("sweep exact: #{id}'s heard differs: {new_heard:?} against {old_heard:?}");
    }
}

// ---- heard, not seen -----------------------------------------------------------------------

/// How long a heard key's salt epoch lasts: a sound that starts in another epoch gets a key
/// that cannot be matched with an earlier one of the same creature (ms).
const HEAR_EPOCH_MS: u64 = 240_000;

thread_local! {
    /// When each (listener, target) was last heard (module memory; a fresh instance starts each
    /// row's linger at its first sweep).
    static HEARD_LAST: RefCell<IdMap<(u32, u32), u64>> = RefCell::new(IdMap::default());
}

// ---- the `sweep_keep_memory` law: heard rows and health kept across ticks (a diagnostic) ----
//
// docs/COMBAT_PHASE.md, "Next: tick body and module memory". Off in play. SpacetimeDB does not
// promise that module memory lasts from one reducer call to the next (docs: reducers, "Global and
// Static Variables Are Undefined Behavior"); in 2.14.1 one instance usually runs them in turn,
// and a trap replaces it. As with `KEPT`, what is kept here only stands in for a read:
// - it goes whole when this instance's sweeps skip or repeat a tick (`sweep`: a tick rolled back,
//   or run by another instance), and for a viewer outside the tick (`sweep_now`, `forget`);
// - a viewer's heard rows are written only by its own sweep (`hear`) and `forget`, so the kept
//   list is the table's while the instance is the only writer; it is read afresh every
//   [`KEPT_REFRESH_SWEEPS`] sweeps all the same;
// - a vitals row is written in many places (needs settled at evaluations, breath, eating); only
//   `health_moved` (a blow, a heal, a band that moved) marks it, so a kept row can be stale until
//   it is read again, at most [`VITALS_KEEP_TICKS`] ticks later. That is the imprecision the
//   `sweep_keep_check` law counts (`sweep keep: … health_differed=…`).

thread_local! {
    /// Each listener's heard rows as its last scheduled sweep left them, with its viewer and the
    /// sweeps since they were read from the table.
    static HEARD_KEPT: RefCell<IdMap<u32, (Identity, u32, Vec<Heard>)>> = RefCell::new(IdMap::default());
    /// Each creature's vitals row as a sweep last read it, with the tick it was read in.
    static VITALS_KEPT: RefCell<IdMap<u32, (u64, Option<Vitals>)>> = RefCell::new(IdMap::default());
    /// Heard lists from memory, read, compared, differing; health from memory, read, compared,
    /// differing (bits), differing in band.
    static KEEP_COUNTS: std::cell::Cell<[u64; 9]> = const { std::cell::Cell::new([0; 9]) };
}

/// Ticks a kept vitals row stands for a read (one second at 60 Hz).
const VITALS_KEEP_TICKS: u64 = 60;

fn keep_count(i: usize, n: u64) {
    KEEP_COUNTS.with(|c| {
        let mut v = c.get();
        v[i] += n;
        c.set(v);
    });
}

fn hear_salt(ctx: &ReducerContext) -> u64 {
    if let Some(s) = ctx.db.hear_salt().id().find(0) {
        return s.salt;
    }
    // Under the `det_clock` diagnostic the salt is a constant, so two copies of a world key their
    // `heard` rows alike (det_compare with players); in play it is drawn, secret, as before.
    let salt: u64 = if common::laws(ctx).det_clock { crate::det::SEED ^ 0x4EA2_5A17 } else { ctx.rng().gen() };
    ctx.db.hear_salt().insert(HearSalt { id: 0, salt });
    salt
}

/// A listener's key for a sound: from the listener, the target and the secret salt of the epoch
/// it began in. Not the character id, and not derivable from it without the salt.
fn heard_key(salt: u64, listener: u32, target: u32, now: u64) -> u64 {
    let mut x = salt ^ ((listener as u64) << 32 | target as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (now / HEAR_EPOCH_MS).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    // splitmix64's finalizer.
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// What a player hears but does not see, kept in its `heard` rows (the `heard_sounds` view):
/// written when a sound starts or its bearing or band changes; gone when the creature comes into
/// sight, or `heard_linger_s` after it was last heard. Nothing while its senses have no field.
/// `now_heard`: what it hears and does not see now, nearest first (`heard`, from the sweep's
/// gather).
/// `keep`: in the tick, whether the `sweep_keep_memory` and `sweep_keep_check` laws hold (`None`
/// outside the tick: nothing is kept).
#[allow(clippy::too_many_arguments)]
fn hear(ctx: &ReducerContext, id: u32, viewer: Identity, here: (f32, f32), seen: &HashSet<u32>, now_heard: Vec<NearCreature>, keep: Option<(bool, bool)>, now: u64) {
    let reading = common::detail_span("hear.read");
    let (keep, check) = keep.unwrap_or((false, false));
    // Under `sweep_keep_memory`: its rows as its last sweep left them, unless due to be read afresh
    // (staggered by id, as `KEPT`).
    let kept = HEARD_KEPT.with(|k| k.borrow_mut().remove(&id)).filter(|(who, sweeps, _)| keep && *who == viewer && *sweeps < KEPT_REFRESH_SWEEPS);
    let sweeps = kept.as_ref().map_or(id % KEPT_REFRESH_SWEEPS, |(_, n, _)| n + 1);
    let rows: Vec<Heard> = match kept {
        Some((_, _, rows)) => {
            keep_count(0, 1);
            if check {
                keep_count(2, 1);
                let mut table: Vec<Heard> = ctx.db.heard().viewer().filter(viewer).collect();
                let mut mine = rows.clone();
                table.sort_by_key(|r| r.key);
                mine.sort_by_key(|r| r.key);
                if table != mine {
                    keep_count(3, 1);
                }
            }
            rows
        }
        None => {
            if keep {
                keep_count(1, 1);
            }
            ctx.db.heard().viewer().filter(viewer).collect()
        }
    };
    drop(reading);
    common::diag(|| "hear:now", now_heard.len() as u64);
    common::diag(|| "hear:rows", rows.len() as u64);
    if now_heard.is_empty() && rows.is_empty() {
        if keep {
            HEARD_KEPT.with(|k| k.borrow_mut().insert(id, (viewer, sweeps, Vec::new())));
        }
        return;
    }
    // What its rows are after this sweep's writes (kept under `sweep_keep_memory`).
    let mut after: Vec<Heard> = Vec::new();
    let laws = common::laws(ctx);
    let linger = (laws.heard_linger_s * 1000.0) as u64;
    let mut current: IdSet<u32> = IdSet::default();
    let mut salt = None;
    // Its rows by target: the first of its rows for each (as a search of `rows` in order finds).
    let mut by_target: IdMap<u32, &Heard> = IdMap::with_capacity_and_hasher(rows.len(), IdBuild::default());
    for r in rows.iter().filter(|r| r.listener == id) {
        by_target.entry(r.target).or_insert(r);
    }
    for c in &now_heard {
        current.insert(c.id);
        HEARD_LAST.with(|h| h.borrow_mut().insert((id, c.id), now));
        let bearing = living_rules::sight::compass8(here, c.pos);
        let band = living_rules::sight::heard_band(c.dist, laws.heard_near_m, laws.heard_close_m);
        match by_target.get(&c.id).copied() {
            Some(r) if r.bearing == bearing && r.band == band => {}
            Some(r) => {
                common::diag(|| "hear:update", 1);
                // A kept row the table no longer holds (memory that missed a write) is not updated.
                if !keep || ctx.db.heard().key().find(r.key).is_some() {
                    ctx.db.heard().key().update(Heard { bearing, band, ..r.clone() });
                }
                if keep {
                    after.push(Heard { bearing, band, ..r.clone() });
                }
            }
            None => {
                let salt = *salt.get_or_insert_with(|| hear_salt(ctx));
                let key = heard_key(salt, id, c.id, now);
                match ctx.db.heard().key().find(key) {
                    None => {
                        common::diag(|| "hear:insert", 1);
                        let row = ctx.db.heard().insert(Heard { key, viewer, listener: id, target: c.id, kind: heard_kind(ctx, &c.kind), bearing, band, since_ms: now });
                        if keep {
                            after.push(row);
                        }
                    }
                    Some(row) if keep => after.push(row),
                    Some(_) => {}
                }
            }
        }
    }
    let mut gone: IdSet<u64> = IdSet::default();
    for r in rows.iter().filter(|r| !current.contains(&r.target)) {
        let last = HEARD_LAST.with(|h| *h.borrow_mut().entry((id, r.target)).or_insert(now));
        if r.listener != id || seen.contains(&r.target) || now.saturating_sub(last) >= linger {
            common::diag(|| "hear:delete", 1);
            ctx.db.heard().key().delete(r.key);
            HEARD_LAST.with(|h| h.borrow_mut().remove(&(id, r.target)));
            if keep {
                gone.insert(r.key);
            }
        }
    }
    if keep {
        // Its rows now: those it had and did not rewrite or delete, then those written.
        let written: IdSet<u64> = after.iter().map(|r| r.key).collect();
        let mut now_rows: Vec<Heard> = rows.into_iter().filter(|r| !gone.contains(&r.key) && !written.contains(&r.key)).collect();
        now_rows.extend(after);
        HEARD_KEPT.with(|k| k.borrow_mut().insert(id, (viewer, sweeps, now_rows)));
    }
}

/// A creature's health moved (a blow, a heal, the 1 Hz band follow-up): the players who
/// perceive it see its band follow, and exact health where the law grants it: its own player
/// at once, the others at their next frame (`frame.rs`).
pub fn health_moved(ctx: &ReducerContext, id: u32, now: u64) {
    crate::frame::hurt(id);
    VITALS_KEPT.with(|k| k.borrow_mut().remove(&id));
    let rows: Vec<Projected> = ctx.db.projected().body().filter(id).filter(|p| p.own).collect();
    if rows.is_empty() {
        return;
    }
    let Some(v) = ctx.db.vitals().id().find(id) else { return };
    let hp = common::needs(&v, now).hp;
    let band = living_rules::combat::band(hp, v.max_hp);
    for mut p in rows {
        let exact = if p.hp >= 0.0 { hp.max(0.0).round() } else { p.hp };
        let b = if p.band == 255 { 255 } else { band };
        if b != p.band || exact != p.hp {
            p.band = b;
            p.hp = exact;
            row_touched(p.viewer, p.body);
            proj_update(ctx, p);
        }
    }
}

/// Contact under heed for players (`heed::contact`, in the blow's own transaction): `body`, which
/// player character `id` (its player `viewer`) sees, joins its `perceived` set now if it is not
/// there, with its motion copy, its projection and its fighter and doing copies, as a sweep's
/// newcomer gets them; its scene holds it, so cues follow it at once. Its next sweep keeps it
/// (contact forces it for `heed_contact_s`).
pub fn admit(ctx: &ReducerContext, id: u32, viewer: Identity, body: u32, now: u64) {
    if body == id || crate::heed::perceives(ctx, viewer, body) {
        return;
    }
    let (Some(me), Some(t), Some(b)) = (ctx.db.character().id().find(id), ctx.db.character().id().find(body), ctx.db.body().id().find(body)) else { return };
    common::diag(|| "heed:contact_admit", 1);
    ctx.db.perceived().insert(Perceived { id: 0, viewer, body, since_ms: now });
    crate::frame::new_motion(ctx, id, viewer, &b);
    crate::frame::join_scene(id, body);
    let mut band = None;
    if ctx.db.projected().by_viewer_body().filter((viewer, body)).next().is_none() {
        let pr = project_as(ctx, regard(ctx, &me, &t, now), &t, now);
        band = Some(pr.band);
        proj_insert(ctx, pr.into_row(viewer, body, false, 0));
    }
    // Written outside the sweep: its kept projection is looked at again at the next.
    row_touched(viewer, body);
    let near = crate::frame::is_near(id, body);
    crate::frame::show_fighter(ctx, id, viewer, body, near, true, now, band);
    crate::frame::show_doing(ctx, id, viewer, body, near);
}

/// A player's character died: it perceives nothing any more.
pub fn forget(ctx: &ReducerContext, id: u32, viewer: Identity) {
    crate::frame::forget(ctx, id);
    crate::throng::clear(ctx, id, viewer);
    ctx.db.heed_choice().actor().delete(id);
    if ctx.db.perceived().count() > 0 {
        ctx.db.perceived().viewer().delete(viewer);
    }
    if ctx.db.motion_seen().count() > 0 {
        ctx.db.motion_seen().viewer().delete(viewer);
    }
    if ctx.db.fighter_seen().count() > 0 {
        ctx.db.fighter_seen().viewer().delete(viewer);
    }
    if ctx.db.doing_seen().count() > 0 {
        ctx.db.doing_seen().viewer().delete(viewer);
    }
    if ctx.db.motion_near().count() > 0 {
        ctx.db.motion_near().viewer().delete(viewer);
    }
    if ctx.db.seen_body_copy().count() > 0 {
        ctx.db.seen_body_copy().viewer().delete(viewer);
    }
    if ctx.db.fighter_near().count() > 0 {
        ctx.db.fighter_near().viewer().delete(viewer);
    }
    if ctx.db.seen_fighter_copy().count() > 0 {
        ctx.db.seen_fighter_copy().viewer().delete(viewer);
    }
    if ctx.db.doing_near().count() > 0 {
        ctx.db.doing_near().viewer().delete(viewer);
    }
    if ctx.db.projected().count() > 0 {
        ctx.db.projected().viewer().delete(viewer);
    }
    if ctx.db.seen_character_copy().count() > 0 {
        ctx.db.seen_character_copy().viewer().delete(viewer);
    }
    if ctx.db.heard().count() > 0 {
        ctx.db.heard().viewer().delete(viewer);
    }
    HEARD_LAST.with(|h| h.borrow_mut().retain(|(l, _), _| *l != id));
    HEARD_KEPT.with(|k| k.borrow_mut().remove(&id));
    KEPT.with(|k| k.borrow_mut().remove(&id));
    TOUCHED.with(|t| t.borrow_mut().remove(&viewer));
}

/// A character is no longer seen by anyone (it died): its rows in others' sets go, its motion
/// in the same update (a body leaves `seen_bodies` with its death's feed row).
pub fn gone(ctx: &ReducerContext, id: u32) {
    // What the frames keep of it in memory goes too.
    crate::frame::creature_gone(id);
    // Their look goes with them (docs/LOOK.md §4).
    ctx.db.look().id().delete(id);
    // What it remembered of others' bodies goes with it (sex-1).
    crate::sex::forget(ctx, id);
    let rows: Vec<Projected> = ctx.db.projected().body().filter(id).collect();
    if rows.is_empty() {
        return;
    }
    let has_mirror = ctx.db.seen_character_copy().count() > 0;
    for p in rows {
        if let Some(viewer) = crate::combat::viewer_id_by_identity(ctx, p.viewer) {
            crate::frame::drop_copies(ctx, viewer, p.viewer, id);
        }
        row_touched(p.viewer, id);
        ctx.db.projected().id().delete(p.id);
        if has_mirror {
            ctx.db.seen_character_copy().id().delete(p.id);
        }
    }
}

/// Reveals that ended are dropped (once a second; an index range of the ended ones).
pub fn expire(ctx: &ReducerContext, now: u64) {
    if ctx.db.reveal().count() == 0 {
        return;
    }
    let mut expired = false;
    for id in ctx.db.reveal().until_ms().filter(..=now).map(|r| r.id).collect::<Vec<_>>() {
        ctx.db.reveal().id().delete(id);
        answers_changed();
        expired = true;
    }
    if expired {
        reveal_changed(ctx, None);
    }
}

/// `observer` learns `known`'s name (they told it). True when it is news.
pub fn introduce(ctx: &ReducerContext, observer: u32, known: u32, now: u64) -> bool {
    if observer == known || ctx.db.acquaintance().by_pair().filter((observer, known)).next().is_some() {
        return false;
    }
    ctx.db.acquaintance().insert(Acquaintance { id: 0, observer, known, since_ms: now });
    acquaintance_changed(ctx, observer);
    knowledge_changed(ctx, Some(observer));
    true
}

/// `dead` dies a member of `community`: the others knew their name through it (`knows_name`
/// reads living membership, which goes with the dead), so they keep it as an acquaintance and
/// still name them in the death percept, at the remains and in memory. Call it before the
/// membership row goes. One row per other member, gone when that member dies (`forget_dead`).
pub fn remember_member(ctx: &ReducerContext, dead: u32, community: u32, now: u64) {
    for m in ctx.db.membership().community().filter(community).map(|m| m.member).collect::<Vec<_>>() {
        if m != dead && ctx.db.acquaintance().by_pair().filter((m, dead)).next().is_none() {
            ctx.db.acquaintance().insert(Acquaintance { id: 0, observer: m, known: dead, since_ms: now });
            acquaintance_changed(ctx, m);
            bump_knowledge_epoch(ctx, Some(m));
        }
    }
}

/// A skill use reveals `what` of `target` to `observer` for `secs` seconds.
pub fn reveal(ctx: &ReducerContext, observer: u32, target: u32, what: &str, secs: f32, now: u64) {
    let until_ms = now + (secs.max(0.0) * 1000.0) as u64;
    match ctx.db.reveal().observer().filter(observer).find(|r| r.target == target && r.what == what) {
        Some(mut r) => {
            r.until_ms = r.until_ms.max(until_ms);
            ctx.db.reveal().id().update(r);
            reveal_changed(ctx, Some(observer));
            answers_changed();
        }
        None => {
            ctx.db.reveal().insert(Reveal { id: 0, observer, target, what: what.into(), until_ms });
            reveal_changed(ctx, Some(observer));
            answers_changed();
        }
    }
}

// ---- views --------------------------------------------------------------------------------

/// The character this connection's person plays now, or the one that died last until they
/// join again (`player`). Not a character the world's minds hold while its person is away
/// (`ai`), and not minds' characters: a mind service's identity reads the tables themselves.
/// A person with no `player` row yet (a world from before the table) is found by the old
/// walk over every character it controlled, until its next reducer call writes the row.
pub(crate) fn current(ctx: &ViewContext) -> Option<Character> {
    let me = ctx.sender();
    match ctx.db.player().identity().find(me) {
        Some(p) => ctx.db.character().id().find(p.character).filter(|c| c.controller == me && !c.ai),
        None => match ctx.db.body_session().identity().find(me).filter(|s| s.live) {
            // A live body controller session perceives as its character (docs/NEURAL_BODY.md):
            // the same views a player reads answer it with that character.
            Some(s) => ctx.db.character().id().find(s.actor).filter(|c| c.ai && c.controller == s.controller),
            None => ctx.db.character().controller().filter(me).filter(|c| !c.ai).max_by_key(|c| (c.alive, c.id)),
        },
    }
}

/// The current character while it lives.
pub(crate) fn living(ctx: &ViewContext) -> Option<Character> {
    current(ctx).filter(|c| c.alive)
}

/// The caller's living character for a player reducer (`player`; a person with no row yet is
/// found by the old walk, and the row is written).
pub fn player_character(ctx: &ReducerContext) -> Option<Character> {
    let me = ctx.sender();
    if let Some(p) = ctx.db.player().identity().find(me) {
        return ctx.db.character().id().find(p.character).filter(|c| c.alive && !c.ai && c.controller == me);
    }
    let c = ctx.db.character().controller().filter(me).find(|c| c.alive && !c.ai)?;
    set_player(ctx, me, c.id);
    Some(c)
}

/// `who` plays `character` now.
pub fn set_player(ctx: &ReducerContext, who: Identity, character: u32) {
    let row = Player { identity: who, character };
    if let Some(old) = ctx.db.player().identity().find(who) {
        // The character played before: its outcome rows and its staged and shown lines have no
        // reader any more (`my_experience` shows this person's new character from here on).
        if old.character != character {
            crate::outcomes::forget(ctx, old.character);
            crate::frame::forget_lines(ctx, old.character);
        }
        ctx.db.player().identity().update(row);
    } else {
        ctx.db.player().insert(row);
    }
    // The lines `my_experience` shows this person may now be another character's.
    crate::frame::lines_resync(ctx, who, current_of(ctx, who).map(|c| c.id));
}

/// `current` for a reducer: the character `my_experience` and the other `my_*` views show
/// person `who` now (the same reads, in the same order).
pub fn current_of(ctx: &ReducerContext, who: Identity) -> Option<Character> {
    match ctx.db.player().identity().find(who) {
        Some(p) => ctx.db.character().id().find(p.character).filter(|c| c.controller == who && !c.ai),
        None => ctx.db.character().controller().filter(who).filter(|c| !c.ai).max_by_key(|c| (c.alive, c.id)),
    }
}

/// What I perceive of each creature in my scene, mine included (the projections).
fn projections(ctx: &ViewContext) -> impl Iterator<Item = Projected> + '_ {
    ctx.db.projected().viewer().filter(ctx.sender())
}

/// How the bodies in my scene move (the narrow stream): the others, as my last frame showed
/// them (`motion_seen`, `frame.rs`). My own body is `my_body`, so my own moves and steering
/// re-run one row, not my whole scene.
/// Someone my character knows by name (`my_known_names`; owner-known, 2026-11-12).
#[derive(SpacetimeType, Clone, Debug, PartialEq)]
pub struct KnownName {
    pub id: u32,
    pub name: String,
}

// Shared by the player view and mind scenes. The two SpacetimeDB contexts expose
// different database handles, but use the same indexes and name recognition rules.
macro_rules! known_name_ids {
    ($ctx:ident, $me:ident, $set:expr) => {{
        let mut ids = $set;
        ids.insert($me.id);
        for p in [$me.parent_a, $me.parent_b] {
            if p != 0 {
                ids.insert(p);
            }
        }
        for child in $ctx.db.character().parent_a().filter($me.id).chain($ctx.db.character().parent_b().filter($me.id)) {
            ids.insert(child.id);
            for other in [child.parent_a, child.parent_b] {
                if other != 0 {
                    ids.insert(other);
                }
            }
        }
        ids.extend($ctx.db.acquaintance().observer().filter($me.id).map(|a| a.known));
        if let Some(m) = $ctx.db.membership().member().find($me.id) {
            ids.extend($ctx.db.membership().community().filter(m.community).map(|x| x.member));
        }
        ids
    }};
}

pub(crate) fn known_name_ids(ctx: &ReducerContext, me: &Character) -> std::collections::HashSet<u32> {
    known_name_ids!(ctx, me, std::collections::HashSet::new())
}

/// Whom my current character knows by name, with the name: itself, its parents, its children and
/// their other parent, its community, and whoever told it their name (`acquaintance`, which also
/// keeps the names of its community's dead). The same sources as `knows_name`, read by index. A
/// client names a structure's owner from it under the world's `owner_shown` law ("Agnes
/// Fenner's house" to one who knows her, else "a house"), as the authority tells minds.
#[spacetimedb::view(accessor = my_known_names, public, primary_key = id)]
pub fn my_known_names(ctx: &ViewContext) -> Vec<KnownName> {
    let Some(me) = current(ctx) else { return Vec::new() };
    let ids = known_name_ids!(ctx, me, std::collections::BTreeSet::new());
    ids.into_iter().filter_map(|i| ctx.db.character().id().find(i).map(|c| KnownName { id: c.id, name: c.name })).collect()
}

#[spacetimedb::view(accessor = seen_bodies, public, primary_key = id)]
pub fn seen_bodies(ctx: &ViewContext) -> Vec<Moving> {
    // A viewer's copies are all public (`motion_tables_on`) or all private (`frame.rs`).
    let public: Vec<Moving> = ctx.db.seen_body_copy().viewer().filter(ctx.sender()).map(|c| c.seg.moving(c.body)).collect();
    if !public.is_empty() {
        return public;
    }
    let far = ctx.db.motion_seen().viewer().filter(ctx.sender()).map(|m| m.moving());
    far.chain(ctx.db.motion_near().viewer().filter(ctx.sender()).map(|m| m.copy.moving())).collect()
}

// The two tiers of `seen_bodies`, `seen_fighters` and `seen_doing` (frame-views, docs/PERCEPTION.md
// "Cues and tiers"): each reads one table's `viewer` key (the near tier `*_near`, the far tier the
// old `*_seen` copies), so a write to a far copy re-runs only the far view and a write to a near
// copy only the near one. Their union is the untiered view's rows, which reads both. The near tier's copies follow at most every `frame::NEAR_COPY_MS`; a
// client that also reads the cue event tables shows each near creature's cue until its next row.

/// The others within `frame::NEAR_M` of me at my last sweep, as `seen_bodies` shows them.
#[spacetimedb::view(accessor = seen_bodies_near, public, primary_key = id)]
pub fn seen_bodies_near(ctx: &ViewContext) -> Vec<Moving> {
    let public: Vec<Moving> = ctx.db.seen_body_copy().viewer_near().filter((ctx.sender(), true)).map(|c| c.seg.moving(c.body)).collect();
    if !public.is_empty() {
        return public;
    }
    ctx.db.motion_near().viewer().filter(ctx.sender()).map(|m| m.copy.moving()).collect()
}

/// The rest of the others I perceive, as `seen_bodies` shows them.
#[spacetimedb::view(accessor = seen_bodies_far, public, primary_key = id)]
pub fn seen_bodies_far(ctx: &ViewContext) -> Vec<Moving> {
    let public: Vec<Moving> = ctx.db.seen_body_copy().viewer_near().filter((ctx.sender(), false)).map(|c| c.seg.moving(c.body)).collect();
    if !public.is_empty() {
        return public;
    }
    ctx.db.motion_seen().viewer().filter(ctx.sender()).map(|m| m.moving()).collect()
}

/// How my own living character's body moves, as it is.
#[spacetimedb::view(accessor = my_body, public, primary_key = id)]
pub fn my_body(ctx: &ViewContext) -> Vec<Moving> {
    living(ctx).and_then(|c| ctx.db.body().id().find(c.id)).map(|b| Moving::from(&b)).into_iter().collect()
}

/// What I perceive of the creatures in my scene, mine included: their records through the
/// `perceived_of` law (name or label, kind, stage, build and dress, health as I can tell it).
/// It reads only my `projected` rows, so it re-runs when what I perceive of someone changes.
#[spacetimedb::view(accessor = seen_characters, public, primary_key = id)]
pub fn seen_characters(ctx: &ViewContext) -> Vec<SeenCharacter> {
    projections(ctx)
        .map(|p| seen_of(&p))
        .collect()
}

/// How the fighters in my scene look: the move under way, and the health band as I perceive
/// it (the projection's; 255 when not perceived), as my last frame showed them (`fighter_seen`,
/// `frame.rs`). Mine is `my_fighter`.
#[spacetimedb::view(accessor = seen_fighters, public, primary_key = id)]
pub fn seen_fighters(ctx: &ViewContext) -> Vec<Fighter> {
    // A viewer's fighter copies are all public (`fighter_tables_on`) or all private (`frame.rs`).
    let public: Vec<Fighter> = ctx.db.seen_fighter_copy().viewer().filter(ctx.sender()).map(|c| c.fighter).collect();
    if !public.is_empty() {
        return public;
    }
    let far = ctx.db.fighter_seen().viewer().filter(ctx.sender()).map(|f| f.fighter);
    far.chain(ctx.db.fighter_near().viewer().filter(ctx.sender()).map(|f| f.copy.fighter)).collect()
}

/// The near tier of `seen_fighters` (see `seen_bodies_near`).
#[spacetimedb::view(accessor = seen_fighters_near, public, primary_key = id)]
pub fn seen_fighters_near(ctx: &ViewContext) -> Vec<Fighter> {
    let public: Vec<Fighter> = ctx.db.seen_fighter_copy().viewer_near().filter((ctx.sender(), true)).map(|c| c.fighter).collect();
    if !public.is_empty() {
        return public;
    }
    ctx.db.fighter_near().viewer().filter(ctx.sender()).map(|f| f.copy.fighter).collect()
}

/// The far tier of `seen_fighters`.
#[spacetimedb::view(accessor = seen_fighters_far, public, primary_key = id)]
pub fn seen_fighters_far(ctx: &ViewContext) -> Vec<Fighter> {
    let public: Vec<Fighter> = ctx.db.seen_fighter_copy().viewer_near().filter((ctx.sender(), false)).map(|c| c.fighter).collect();
    if !public.is_empty() {
        return public;
    }
    ctx.db.fighter_seen().viewer().filter(ctx.sender()).map(|f| f.fighter).collect()
}

/// My own living character's move under way and health band, as they are.
#[spacetimedb::view(accessor = my_fighter, public, primary_key = id)]
pub fn my_fighter(ctx: &ViewContext) -> Vec<Fighter> {
    living(ctx).and_then(|c| ctx.db.fighter().id().find(c.id)).into_iter().collect()
}

/// What the creatures in my scene are visibly doing, as my last frame showed them
/// (`doing_seen`, `frame.rs`). Mine is `my_doing`.
#[spacetimedb::view(accessor = seen_doing, public, primary_key = id)]
pub fn seen_doing(ctx: &ViewContext) -> Vec<Doing> {
    let far = ctx.db.doing_seen().viewer().filter(ctx.sender()).map(|d| d.doing);
    far.chain(ctx.db.doing_near().viewer().filter(ctx.sender()).map(|d| d.copy.doing)).collect()
}

/// The near tier of `seen_doing` (see `seen_bodies_near`).
#[spacetimedb::view(accessor = seen_doing_near, public, primary_key = id)]
pub fn seen_doing_near(ctx: &ViewContext) -> Vec<Doing> {
    ctx.db.doing_near().viewer().filter(ctx.sender()).map(|d| d.copy.doing).collect()
}

/// The far tier of `seen_doing`.
#[spacetimedb::view(accessor = seen_doing_far, public, primary_key = id)]
pub fn seen_doing_far(ctx: &ViewContext) -> Vec<Doing> {
    ctx.db.doing_seen().viewer().filter(ctx.sender()).map(|d| d.doing).collect()
}

/// What my own living character is visibly doing, as it is.
#[spacetimedb::view(accessor = my_doing, public, primary_key = id)]
pub fn my_doing(ctx: &ViewContext) -> Vec<Doing> {
    living(ctx).and_then(|c| ctx.db.doing().id().find(c.id)).into_iter().collect()
}

/// What a player hears but cannot see (a row of `heard_sounds`): what it sounds like, one of
/// eight compass ways, how far as a band, and a key that stays the same while the sound lasts.
/// Never who it is.
#[derive(SpacetimeType, Clone, Debug, PartialEq)]
pub struct HeardSound {
    /// Stable while the sound lasts; derived from the listener, the creature and a secret salt
    /// that rotates every few minutes, so it names no one.
    pub key: u64,
    /// "person", "deer", "wolf" or "creature".
    pub kind: String,
    /// 0 north, then clockwise: 1 north-east … 7 north-west.
    pub bearing: u8,
    /// 0 near (within `heard_near_m`), 1 close (`heard_close_m`), 2 far (out to hearing).
    pub band: u8,
}

/// What my character hears and does not see now (only while the world's `fov_on` law gives
/// sight a field). Reads only my `heard` rows.
#[spacetimedb::view(accessor = heard_sounds, public, primary_key = key)]
pub fn heard_sounds(ctx: &ViewContext) -> Vec<HeardSound> {
    ctx.db.heard().viewer().filter(ctx.sender()).map(|h| HeardSound { key: h.key, kind: h.kind, bearing: h.bearing, band: h.band }).collect()
}

/// My current character, alive, or the one that died last until I join again (the death
/// screen). Not every character I ever had.
#[spacetimedb::view(accessor = my_characters, public, primary_key = id)]
pub fn my_characters(ctx: &ViewContext) -> Vec<Character> {
    current(ctx).into_iter().collect()
}

/// My living character's exact needs and health.
#[spacetimedb::view(accessor = my_vitals, public, primary_key = id)]
pub fn my_vitals(ctx: &ViewContext) -> Vec<Vitals> {
    living(ctx).and_then(|c| ctx.db.vitals().id().find(c.id)).into_iter().collect()
}

/// What my living character senses now: how far it sees and hears, and how its sight narrows
/// away from facing (the `senses` law with all its facts; `character_senses`). One point
/// lookup; it re-runs only when a value changes (nightfall, dawn, a torch), not every tick.
#[spacetimedb::view(accessor = my_senses, public, primary_key = id)]
pub fn my_senses(ctx: &ViewContext) -> Vec<CharacterSenses> {
    living(ctx).and_then(|c| ctx.db.character_senses().id().find(c.id)).into_iter().collect()
}

/// The grass of the map chunks round my living character (perception parity: how grazed a
/// chunk is can be seen, and a graph's `nearest grass` reads it within its sight): the `pasture`
/// rows of every chunk within its sight (`character_senses`; 16 m without a row) of where its
/// body is, the chunks a graph's search from there reads. A chunk without a row was never grazed:
/// it holds `pasture_per_tile` per grass or forest tile the map shows. A client reckons the grass
/// left now as the authority does (`common::pasture_now`): `amount`, plus `max / pasture_per_tile
/// × pasture_regen` (the laws in force) per minute of growing time since `at_ms`
/// (`living_rules::growing_ms`), at most `max`; under 1, grazed bare. Point lookups only (at
/// most 49 under Cullet's 48 m day sight); it re-runs when my body, my senses or one of those
/// rows changes.
#[spacetimedb::view(accessor = seen_pasture, public, primary_key = chunk)]
pub fn seen_pasture(ctx: &ViewContext) -> Vec<Pasture> {
    let Some(c) = living(ctx) else { return Vec::new() };
    let Some(b) = ctx.db.body().id().find(c.id) else { return Vec::new() };
    let sight = ctx.db.character_senses().id().find(c.id).map_or(living_rules::map::CHUNK as f32, |s| s.sight);
    living_rules::map::chunks_around(b.x, b.y, sight).into_iter().filter_map(|k| ctx.db.pasture().chunk().find(k)).collect()
}

/// Whom a line I said now would reach, at each way of speaking (`character_earshot`): the
/// people my living character perceives, and the same in words. One point lookup; it re-runs
/// when the row changes (someone steps into or out of a way's reach, a label changes), at most
/// every `frame::EARSHOT_MS`.
#[spacetimedb::view(accessor = my_earshot, public, primary_key = id)]
pub fn my_earshot(ctx: &ViewContext) -> Vec<CharacterEarshot> {
    living(ctx).and_then(|c| ctx.db.character_earshot().id().find(c.id)).into_iter().collect()
}

/// How my acts and my death came out lately, in codes (`act_outcome`, one row per line of
/// `my_experience` that tells one, keyed by its id): of my living character, or of the one that
/// died last until I join again (the death screen). One btree point read by character.
#[spacetimedb::view(accessor = my_act_outcomes, public, primary_key = id)]
pub fn my_act_outcomes(ctx: &ViewContext) -> Vec<ActOutcome> {
    current(ctx).map(|c| ctx.db.act_outcome().observer().filter(c.id).collect()).unwrap_or_default()
}

/// What reached my character's senses lately: the newest `frame::LINES_SHOWN` lines of my
/// living character, released at its frames (`line_seen`, `frame.rs`), or, while none lives,
/// of the one that died last (the death screen). Not every dead character's: a player who
/// dies often would re-read all of their windows at each line.
#[spacetimedb::view(accessor = my_experience, public, primary_key = id)]
pub fn my_experience(ctx: &ViewContext) -> Vec<Experience> {
    current(ctx).map(|c| ctx.db.line_seen().by_observer_shown().filter((c.id, true)).map(|l| l.line).collect()).unwrap_or_default()
}

/// The places my living characters know.
#[spacetimedb::view(accessor = my_places, public, primary_key = id)]
pub fn my_places(ctx: &ViewContext) -> Vec<Place> {
    living(ctx).map(|c| ctx.db.place().actor().filter(c.id).collect()).unwrap_or_default()
}

/// What my living characters saw inside stores (perception parity, `perceived_holds_on`; empty
/// while the law is off): one point read by actor.
#[spacetimedb::view(accessor = my_seen_stores, public, primary_key = id)]
pub fn my_seen_stores(ctx: &ViewContext) -> Vec<SeenStore> {
    living(ctx).map(|c| ctx.db.seen_store().actor().filter(c.id).collect()).unwrap_or_default()
}

/// What my living characters carry.
#[spacetimedb::view(accessor = my_inventory, public, primary_key = id)]
pub fn my_inventory(ctx: &ViewContext) -> Vec<Inventory> {
    living(ctx).map(|c| ctx.db.inventory().owner().filter(c.id as u64).collect()).unwrap_or_default()
}

/// What my living characters know how to do.
#[spacetimedb::view(accessor = my_know_how, public, primary_key = id)]
pub fn my_know_how(ctx: &ViewContext) -> Vec<KnowHow> {
    living(ctx).map(|c| ctx.db.know_how().actor().filter(c.id).collect()).unwrap_or_default()
}

/// The trade offers addressed to my living character, and the one it has made (a character
/// has at most one standing offer). Two point reads on `trade_offer` (`to`, `from`), so it
/// re-runs only when an offer to or from me is written or goes.
#[spacetimedb::view(accessor = my_offers, public, primary_key = id)]
pub fn my_offers(ctx: &ViewContext) -> Vec<MyOffer> {
    let Some(c) = living(ctx) else { return Vec::new() };
    let row = |o: TradeOffer, incoming: bool| MyOffer {
        id: o.id,
        incoming,
        from: o.from,
        to: o.to,
        give_item: o.give_item,
        give_qty: o.give_qty,
        want_item: o.want_item,
        want_qty: o.want_qty,
        at_ms: o.at_ms,
        until_ms: o.until_ms,
    };
    let to_me = ctx.db.trade_offer().to().filter(c.id).map(|o| row(o, true));
    let mine = ctx.db.trade_offer().from().filter(c.id).filter(|o| o.to != c.id).map(|o| row(o, false));
    to_me.chain(mine).collect()
}

/// My living character's own family: parents, children, and partner (the other parent of its
/// youngest child). Indexed reads on `player`, `character` (PK, `parent_a`, `parent_b`); no
/// whole-table scan.
#[spacetimedb::view(accessor = my_kin, public, primary_key = id)]
pub fn my_kin(ctx: &ViewContext) -> Vec<MyKin> {
    let Some(me) = living(ctx) else { return Vec::new() };
    let mut kin: std::collections::BTreeMap<u32, &'static str> = std::collections::BTreeMap::new();
    let mut children: Vec<Character> = Vec::new();
    let mut seen_children: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
    for c in ctx.db.character().parent_a().filter(me.id).chain(ctx.db.character().parent_b().filter(me.id)) {
        if c.id != me.id && seen_children.insert(c.id) {
            children.push(c);
        }
    }
    if let Some(youngest) = children.iter().max_by_key(|c| (c.born_ms, c.id)) {
        let other = if youngest.parent_a == me.id { youngest.parent_b } else { youngest.parent_a };
        if other != 0 && other != me.id {
            kin.insert(other, "partner");
        }
    }
    for p in [me.parent_a, me.parent_b] {
        if p != 0 && p != me.id {
            kin.insert(p, "parent");
        }
    }
    for c in children {
        kin.insert(c.id, "child");
    }
    kin.into_iter().map(|(id, relation)| MyKin { id, relation: relation.into() }).collect()
}

/// Standing courting / family offers addressed to my living character (`incoming: true`) and
/// the one it has made (`incoming: false`). Two indexed reads on `bond_offer` (`to`, `from`).
#[spacetimedb::view(accessor = my_bond_offers, public, primary_key = id)]
pub fn my_bond_offers(ctx: &ViewContext) -> Vec<MyBondOffer> {
    let Some(c) = living(ctx) else { return Vec::new() };
    let row = |o: BondOffer, incoming: bool| MyBondOffer {
        id: o.id,
        incoming,
        from: o.from,
        to: o.to,
        at_ms: o.at_ms,
    };
    let to_me = ctx.db.bond_offer().to().filter(c.id).map(|o| row(o, true));
    let mine = ctx.db.bond_offer().from().filter(c.id).filter(|o| o.to != c.id).map(|o| row(o, false));
    to_me.chain(mine).collect()
}

/// My living character's own community membership, if any. Indexed point reads on `membership`
/// (`member`, unique) and `community` (`id`, primary key); no whole-table scan.
#[spacetimedb::view(accessor = my_community, public, primary_key = id)]
pub fn my_community(ctx: &ViewContext) -> Vec<MyCommunity> {
    let Some(c) = living(ctx) else { return Vec::new() };
    let Some(m) = ctx.db.membership().member().find(c.id) else { return Vec::new() };
    let Some(com) = ctx.db.community().id().find(m.community) else { return Vec::new() };
    vec![MyCommunity {
        id: com.id,
        name: com.name,
        founder: com.founder,
        founded_ms: com.founded_ms,
        home_x: com.home_x,
        home_y: com.home_y,
        since_ms: m.since_ms,
    }]
}


// ---- battle-views addendum 2: the projections mirrored into `seen_character_copy` ----------
//
// `projected` stays the authority's own state; these three are its only writers, and each also
// writes the viewer's mirror row when that viewer's mirror is whole (`mirrored`). A viewer's mirror
// is filled whole at its frame once the `characters_table_on` law is on (`fill_mirror`), and every
// mirror row goes in the one tick that sees the law off (`drop_mirrors`).

/// What `seen_characters` returns for a projected row.
pub fn seen_of(p: &Projected) -> SeenCharacter {
    SeenCharacter { id: p.body, name: p.name.clone(), label: p.label.clone(), kind: p.kind.clone(), stage: p.stage, folk: p.folk.clone(), style: p.style.clone(), own: p.own, band: p.band, hp: p.hp, max_hp: p.max_hp, look: p.look.clone() }
}

/// Whether viewer `who`'s mirror is whole (`copy_state`, written with the fill and the drop, so
/// a step that rolls back takes it back with them).
pub fn mirrored(ctx: &ReducerContext, who: Identity) -> bool {
    crate::frame::copy_state(ctx, who).mirrored
}

fn mirror_put(ctx: &ReducerContext, p: &Projected) {
    if !mirrored(ctx, p.viewer) {
        return;
    }
    let row = SeenCharacterCopy { id: p.id, viewer: p.viewer, row: seen_of(p) };
    if ctx.db.seen_character_copy().id().find(p.id).is_some() {
        ctx.db.seen_character_copy().id().update(row);
    } else {
        ctx.db.seen_character_copy().insert(row);
    }
}

/// Insert a projected row (and its mirror row). Returns it with its id.
pub fn proj_insert(ctx: &ReducerContext, p: Projected) -> Projected {
    let p = ctx.db.projected().insert(p);
    mirror_put(ctx, &p);
    p
}

/// Update a projected row (and its mirror row).
pub fn proj_update(ctx: &ReducerContext, p: Projected) {
    mirror_put(ctx, &p);
    ctx.db.projected().id().update(p);
}

/// Delete a projected row (and its mirror row, wherever the viewer's mirror stands).
pub fn proj_delete(ctx: &ReducerContext, id: u64) {
    ctx.db.projected().id().delete(id);
    ctx.db.seen_character_copy().id().delete(id);
}

/// Fill viewer `who`'s mirror from its projected rows, whole, in this transaction. Returns how many.
pub fn fill_mirror(ctx: &ReducerContext, who: Identity) -> usize {
    let rows: Vec<Projected> = ctx.db.projected().viewer().filter(who).collect();
    for p in &rows {
        ctx.db.seen_character_copy().id().delete(p.id);
        ctx.db.seen_character_copy().insert(SeenCharacterCopy { id: p.id, viewer: who, row: seen_of(p) });
    }
    crate::frame::set_copy_state(ctx, CopyState { mirrored: true, ..crate::frame::copy_state(ctx, who) });
    rows.len()
}

/// The kill switch of the `characters_table_on` law: every mirror row goes in this transaction.
pub fn drop_mirrors(ctx: &ReducerContext) -> usize {
    let ids: Vec<u64> = ctx.db.seen_character_copy().iter().map(|r| r.id).collect();
    for id in &ids {
        ctx.db.seen_character_copy().id().delete(*id);
    }
    for s in ctx.db.copy_state().iter().filter(|s| s.mirrored).collect::<Vec<_>>() {
        crate::frame::set_copy_state(ctx, CopyState { mirrored: false, ..s });
    }
    ids.len()
}
