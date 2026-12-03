//! What a body controller observes and how it is encoded (docs/NEURAL_BODY.md §1,
//! docs/NEURAL_BODY_ROUND2.md §2).
//!
//! [`Observation`] is built only from the rows a player's client is delivered for its own character:
//! `my_body`, `my_fighter`, `my_vitals`, `my_readiness`, `my_inventory`, `seen_bodies`,
//! `seen_characters`, `seen_fighters`, `my_combat` and the public `skill_card`. The encoder reads
//! nothing else, and drops on purpose:
//! - creatures not in the delivered scene (`seen_bodies`): a fighter, a projection or a cue naming
//!   someone without a delivered body contributes no live features;
//! - other creatures' `vitals` or `own_fighter` rows: only `id == o.me` is read (defence in depth;
//!   `my_vitals` and `my_fighter` already deliver the character's own row only);
//! - other creatures' `release_ms` (a future time from the authority's schedule): only how long a
//!   visible move has been under way (`now - act_ms`) and what it is;
//! - raw identity: ids and names only match the delegated target, never enter the vector;
//! - feed rows addressed to another viewer (defence in depth; the view already filters them);
//! - raw item IDs: carried items from `my_inventory` are projected through a numeric stat table
//!   derived from `skills.rhai` `items()` (weapon damage/reach/windup, ranged readiness, ammo,
//!   food nutrition, armor/garment, fuel/utility) rather than one-hot item IDs.
//!
//! Round 2 encodes:
//! - `global`: fixed-length self + item-stat + cue + brief vector ([`GLOBAL_LEN`] = 68);
//! - `entities`: variable-length list of all perceived entities (`ENTITY_DIM` = 13 each), fed
//!   through a permutation-invariant shared per-entity MLP + max-pool in `RoleNet`;
//! - `mask`: [`ActionMask`] computed strictly from player-delivered `my_vitals`, `my_readiness`,
//!   `my_fighter` and `skill_card`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Nearest others encoded in the legacy flat vector (`encode()`).
pub const OTHERS: usize = 3;
/// Recent cues from the combat feed.
pub const CUES: usize = 4;
/// Skills in the delegated scope whose readiness and affordability are encoded.
pub const SKILLS: usize = 4;
/// Categorical skill head classes: `[none, slot_0, slot_1, slot_2, slot_3, release_block]`.
pub const SKILL_CLASSES: usize = 6;
/// A creature slot's legacy features (for flat capture summaries).
pub const SLOT: usize = 12;
/// A perceived entity's per-entity feature vector for the shared MLP + max-pool:
/// `[present, is_target, dx, dy, dist, vx, vy, facing_me, health, act, act_elapsed_s, at_me, age_s]`.
pub const ENTITY_DIM: usize = 13;
/// Numeric item-stat features projected from `my_inventory` + `skills.rhai` `items()`.
pub const ITEM_STATS: usize = 8;
/// Names of the item-stat features.
pub const ITEM_STAT_FIELDS: [&str; ITEM_STATS] = [
    "melee_dmg_norm",
    "melee_reach_norm",
    "melee_windup_norm",
    "ranged_ready",
    "ammo_norm",
    "food_nutrition_norm",
    "armor_garment",
    "utility_fuel_norm",
];
/// The character's own features: hp, vx, vy, own_act, own_release_rem_s, busy_rem_s,
/// stamina_frac, stamina_rate_norm, focus_frac, guard_active, guard_elapsed_s,
/// skill_ready_rem_s[SKILLS], skill_usable[SKILLS].
pub const OWN: usize = 11 + 2 * SKILLS;
/// Names of the character's own features, recorded in capture layout records.
pub const OWN_FIELDS: [&str; OWN] = [
    "hp_frac",
    "vx",
    "vy",
    "own_act",
    "own_release_rem_s",
    "busy_rem_s",
    "stamina_frac",
    "stamina_rate_norm",
    "focus_frac",
    "guard_active",
    "guard_elapsed_s",
    "skill0_ready_s",
    "skill1_ready_s",
    "skill2_ready_s",
    "skill3_ready_s",
    "skill0_usable",
    "skill1_usable",
    "skill2_usable",
    "skill3_usable",
];
/// A cue's features.
pub const CUE: usize = 6;
/// The brief's features: goal (3), stance (3), risk, style, present, then its traits (the
/// character's individuality; `living_rules::body::MAX_TRAITS`, zero-padded).
pub const BRIEF: usize = 9 + living_rules::body::MAX_TRAITS;
/// Fixed-length global vector (everything except the variable-size perceived entity set):
/// `OWN` (19) + `ITEM_STATS` (8) + `CUE * CUES` (24) + `BRIEF` (17) = 68.
pub const GLOBAL_LEN: usize = OWN + ITEM_STATS + CUE * CUES + BRIEF;
/// Legacy flat vector length (for flat capture records / backward-compatible inspection).
pub const LEN: usize = OWN + ITEM_STATS + SLOT * (1 + OTHERS) + CUE * CUES + BRIEF;
/// Distances are told in units of this many metres.
const METRES: f32 = 10.0;
/// Reference stamina refill rate (points/s) for normalizing `stamina_rate`.
const STAMINA_RATE_REF: f32 = 25.0;
/// Shipped `stamina_resume` threshold from `skills.rhai` (minimum stamina to start/resume a run).
pub const STAMINA_RESUME: f32 = 30.0;

/// One creature's body as delivered (`Moving`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct BodyRow {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub t_ms: u64,
    pub vx: f32,
    pub vy: f32,
    pub heading: f32,
}

/// What the character perceives of a creature (`SeenCharacter`): its kind, its life stage and its
/// health as the character can tell it (255: it cannot).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SeenRow {
    pub id: u32,
    pub kind: String,
    pub own: bool,
    pub band: u8,
    pub hp: f32,
    pub max_hp: f32,
}

/// A creature's visible fight move (`Fighter`). `release_ms` is carried as delivered and never
/// encoded for anyone but the character itself.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct FighterRow {
    pub id: u32,
    pub act: u8,
    pub act_ms: u64,
    pub release_ms: u64,
    pub until_ms: u64,
    pub target: u32,
}

/// A combat feed row (`CombatSeen`) addressed to `viewer`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CueRow {
    pub viewer: [u8; 32],
    pub at_ms: u64,
    pub kind: u8,
    pub actor: u32,
    pub target: u32,
    pub skill: u8,
    pub amount: f32,
}

/// A skill's card and its readiness for the character.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SkillRow {
    pub skill: String,
    pub code: u8,
    pub reach: f32,
    /// When it is ready again (0: ready).
    pub ready_ms: u64,
    /// Pool cost (`skill_card.cost`).
    pub cost: f32,
    /// Pool spent (`skill_card.pool`: `"stamina"` or `"focus"`).
    pub pool: String,
    /// How the skill is aimed (`skill_card.aim`: `"facing"` for a held guard, `"dash"`, ...).
    pub aim: String,
}

/// One row of the character's own inventory (`my_inventory`). Only `owner == o.me` is read.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct InventoryRow {
    pub owner: u64,
    pub item: String,
    pub qty: u32,
}

/// Numeric item properties from a world's `skills.rhai` `items()` / combat rules, allowing zero-shot
/// transfer to unseen item names without one-hot item IDs.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ItemDef {
    pub name: String,
    pub melee_dmg: f32,
    pub melee_reach: f32,
    pub melee_windup_s: f32,
    pub is_bow: bool,
    pub is_ammo: bool,
    pub food_nutrition: f32,
    pub armor_rating: f32,
    pub utility_fuel: f32,
}

/// Lookup shipped `skills.rhai` item stats by item name (with optional world overrides in `defs`).
pub fn item_stat_of(name: &str, defs: &[ItemDef]) -> ItemDef {
    if let Some(d) = defs.iter().find(|d| d.name == name) {
        return d.clone();
    }
    match name {
        // Weapons (`skills.rhai` `dmg_spear: 9.0`, `dmg_strike_spear: 8.0`, spear reach 2.3 m, windup 750 ms)
        "spear" => ItemDef { name: name.into(), melee_dmg: 9.0, melee_reach: 2.3, melee_windup_s: 0.75, ..Default::default() },
        "bow" => ItemDef { name: name.into(), is_bow: true, ..Default::default() },
        "arrow" => ItemDef { name: name.into(), is_ammo: true, ..Default::default() },
        // Foods (`skills.rhai` `items()` group: "food")
        "berries" => ItemDef { name: name.into(), food_nutrition: 15.0, ..Default::default() },
        "fish" | "meat" => ItemDef { name: name.into(), food_nutrition: 25.0, ..Default::default() },
        "cooked_fish" | "cooked_meat" => ItemDef { name: name.into(), food_nutrition: 40.0, ..Default::default() },
        "smoked_fish" | "smoked_meat" => ItemDef { name: name.into(), food_nutrition: 45.0, ..Default::default() },
        // Garments / armor
        "armor" => ItemDef { name: name.into(), armor_rating: 1.0, ..Default::default() },
        "cloak" => ItemDef { name: name.into(), armor_rating: 0.4, ..Default::default() },
        // Fuel & utility tools
        "wood" => ItemDef { name: name.into(), utility_fuel: 1.0, ..Default::default() },
        "salve" => ItemDef { name: name.into(), utility_fuel: 2.0, ..Default::default() },
        "torch" => ItemDef { name: name.into(), utility_fuel: 1.0, ..Default::default() },
        "axe" => ItemDef { name: name.into(), melee_dmg: 5.5, melee_reach: 1.8, melee_windup_s: 0.70, utility_fuel: 0.5, ..Default::default() },
        "pick" => ItemDef { name: name.into(), melee_dmg: 5.0, melee_reach: 1.8, melee_windup_s: 0.70, utility_fuel: 0.5, ..Default::default() },
        _ => ItemDef { name: name.into(), ..Default::default() },
    }
}

/// Project the character's own inventory rows into [`ITEM_STATS`] bounded numeric features.
/// Ignores any inventory row whose `owner != o.me` (defence in depth).
pub fn encode_item_stats(o: &Observation) -> [f32; ITEM_STATS] {
    // Bare-handed baseline (`blow_person: 4.0`, bare reach 1.6 m, bare heavy windup 650 ms).
    let mut best_dmg = 4.0f32;
    let mut best_reach = 1.6f32;
    let mut best_windup = 0.65f32;
    let mut has_bow = false;
    let mut ammo = 0.0f32;
    let mut food = 0.0f32;
    let mut armor = 0.0f32;
    let mut utility = 0.0f32;

    for row in &o.inventory {
        if row.owner != o.me as u64 || row.qty == 0 {
            continue;
        }
        let d = item_stat_of(&row.item, &o.item_defs);
        if d.melee_dmg > best_dmg || (d.melee_dmg == best_dmg && d.melee_reach > best_reach) {
            best_dmg = d.melee_dmg;
            best_reach = d.melee_reach.max(best_reach);
            if d.melee_windup_s > 0.0 {
                best_windup = d.melee_windup_s;
            }
        }
        if d.is_bow {
            has_bow = true;
        }
        if d.is_ammo {
            ammo += row.qty as f32;
        }
        if d.food_nutrition > 0.0 {
            food += d.food_nutrition * row.qty as f32;
        }
        if d.armor_rating > armor {
            armor = d.armor_rating;
        }
        if d.utility_fuel > 0.0 {
            utility += d.utility_fuel * row.qty as f32;
        }
    }

    [
        (best_dmg / 15.0).clamp(0.0, 2.0),
        (best_reach / 3.0).clamp(0.0, 2.0),
        best_windup.clamp(0.0, 2.0),
        if has_bow && ammo >= 1.0 { 1.0 } else { 0.0 },
        (ammo / 30.0).clamp(0.0, 1.0),
        (food / 100.0).clamp(0.0, 1.0),
        armor.clamp(0.0, 1.0),
        (utility / 10.0).clamp(0.0, 1.0),
    ]
}

/// The character's own vitals as delivered (`my_vitals`). Only the row with `id == o.me` is read.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct VitalsRow {
    pub id: u32,
    pub hp: f32,
    pub max_hp: f32,
    pub stamina: f32,
    pub stamina_max: f32,
    pub stamina_rate: f32,
    pub stamina_from_ms: u64,
    pub focus: f32,
    pub focus_max: f32,
    pub focus_rate: f32,
    pub focus_from_ms: u64,
    pub at_ms: u64,
}

impl VitalsRow {
    /// Projected stamina at `now_ms`, using the shared `living_rules::pools::level` formula.
    pub fn stamina_at(&self, now_ms: u64) -> f32 {
        living_rules::pools::level(self.stamina, self.stamina_rate, self.stamina_from_ms, self.at_ms, self.stamina_max, now_ms)
    }

    /// Projected focus at `now_ms`, using the shared `living_rules::pools::level` formula.
    pub fn focus_at(&self, now_ms: u64) -> f32 {
        living_rules::pools::level(self.focus, self.focus_rate, self.focus_from_ms, self.at_ms, self.focus_max, now_ms)
    }

    /// Effective stamina change rate (points/s) active at `now_ms`: negative while draining,
    /// positive once past the post-spend delay and below cap, zero while paused in delay or full/empty.
    pub fn effective_stamina_rate(&self, now_ms: u64) -> f32 {
        let cur = self.stamina_at(now_ms);
        if self.stamina_rate < 0.0 && cur > 0.0 {
            self.stamina_rate
        } else if self.stamina_rate > 0.0 && now_ms >= self.at_ms.max(self.stamina_from_ms) && cur < self.stamina_max {
            self.stamina_rate
        } else {
            0.0
        }
    }
}

/// The brief as the controller reads it: typed values only (no rationale).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct BriefView {
    pub revision: u32,
    pub goal: String,
    pub target: u32,
    pub stance: String,
    pub risk: f32,
    pub style: f32,
    /// The individuality the role's shared net is conditioned on (at most `MAX_TRAITS`).
    pub traits: Vec<f32>,
    pub expires_ms: u64,
}

/// The delegated leaf as the controller reads it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SlotView {
    pub revision: u32,
    pub node: u16,
    pub goal: String,
    pub target: u32,
    pub skills: Vec<String>,
}

/// Player-equivalent action mask derived strictly from `my_vitals`, `my_readiness`, `my_fighter`
/// and `skill_card` (never from hidden or other-creature state).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionMask {
    /// `[none, slot_0, slot_1, slot_2, slot_3, release_block]`.
    pub skill_allowed: [bool; SKILL_CLASSES],
    /// True when stamina >= `stamina_resume` (or vitals absent), false when too low to start/resume running.
    pub run_allowed: bool,
}

impl Default for ActionMask {
    fn default() -> Self {
        Self {
            skill_allowed: [true, true, true, true, true, true],
            run_allowed: true,
        }
    }
}

impl ActionMask {
    /// Compute the strict player-equivalent action mask from `o` and `slot`.
    pub fn from_obs(o: &Observation, slot: &SlotView) -> Self {
        let own_vitals = o.vitals.iter().find(|v| v.id == o.me);
        let stamina_now = own_vitals.map(|v| v.stamina_at(o.now_ms));
        let focus_now = own_vitals.map(|v| v.focus_at(o.now_ms));
        let own = o.own_fighter.as_ref().filter(|f| f.id == o.me && f.act != 0 && f.until_ms > o.now_ms);
        let is_guard = own.is_some_and(|f| o.skills.iter().any(|k| k.code == f.act && k.aim == "facing"));

        let mut skill_allowed = [false; SKILL_CLASSES];
        skill_allowed[0] = true; // "none" is always legal
        for i in 0..SKILLS {
            let Some(skill_name) = slot.skills.get(i) else {
                continue;
            };
            let Some(k) = o.skills.iter().find(|r| &r.skill == skill_name) else {
                continue;
            };
            let ready = k.ready_ms <= o.now_ms;
            let not_busy = o.busy_until <= o.now_ms || k.aim == "dash";
            let affordable = match (own_vitals, k.pool.as_str()) {
                (Some(_), "focus") => focus_now.unwrap_or(0.0) >= k.cost,
                (Some(_), _) => stamina_now.unwrap_or(0.0) >= k.cost,
                (None, _) => true,
            };
            // Don't re-press a held guard (`block`) while already actively guarding.
            let not_redundant_guard = !(k.aim == "facing" && is_guard);
            skill_allowed[1 + i] = ready && not_busy && affordable && not_redundant_guard;
        }
        // `release_block` is legal only while actively holding guard and "block" is in scope.
        skill_allowed[5] = is_guard && slot.skills.iter().any(|s| s == "block");

        let run_allowed = stamina_now.is_none_or(|s| s >= STAMINA_RESUME);
        Self { skill_allowed, run_allowed }
    }
}

/// Structured observation encoding for `RoleNet` v2: fixed global vector + variable-length
/// perceived entity set + player-equivalent action mask.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EncodedObs {
    pub global: Vec<f32>,
    pub entities: Vec<[f32; ENTITY_DIM]>,
    pub mask: ActionMask,
}

/// One decision's inputs, from the delivered rows only.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Observation {
    /// The authority time the newest delivered row speaks of (the decision's clock).
    pub now_ms: u64,
    pub me: u32,
    pub viewer: [u8; 32],
    pub body: Option<BodyRow>,
    pub own_fighter: Option<FighterRow>,
    /// Delivered `my_vitals` rows (only `id == me` is ever read).
    pub vitals: Vec<VitalsRow>,
    /// Delivered `my_inventory` rows (only `owner == me` is ever read).
    pub inventory: Vec<InventoryRow>,
    /// Optional world-script item stat overrides (`skills.rhai` `items()`).
    pub item_defs: Vec<ItemDef>,
    pub busy_until: u64,
    pub others: Vec<BodyRow>,
    pub seen: Vec<SeenRow>,
    pub fighters: Vec<FighterRow>,
    pub cues: Vec<CueRow>,
    pub skills: Vec<SkillRow>,
}

impl Observation {
    /// Where a delivered body is at `now` (its segment's start plus its velocity since).
    pub fn at(b: &BodyRow, now: u64) -> (f32, f32) {
        let dt = now.saturating_sub(b.t_ms) as f32 / 1000.0;
        (b.x + b.vx * dt, b.y + b.vy * dt)
    }

    /// The character's own place now.
    pub fn here(&self) -> Option<(f32, f32)> {
        self.body.as_ref().map(|b| Self::at(b, self.now_ms))
    }

    /// A delivered creature's body (only the scene: someone not delivered is not there).
    pub fn other(&self, id: u32) -> Option<&BodyRow> {
        self.others.iter().find(|b| b.id == id && id != self.me)
    }
}

fn one_hot(out: &mut Vec<f32>, words: &[&str], w: &str) {
    for x in words {
        out.push(if *x == w { 1.0 } else { 0.0 });
    }
}

fn sanitize(v: &mut [f32]) {
    for x in v.iter_mut() {
        if !x.is_finite() {
            *x = 0.0;
        }
    }
}

/// Encode one perceived entity into [`ENTITY_DIM`] features for the shared per-entity MLP.
fn entity_vec(
    o: &Observation,
    here: (f32, f32),
    b: &BodyRow,
    is_target: bool,
    seen: &HashMap<u32, &SeenRow>,
    fighters: &HashMap<u32, &FighterRow>,
) -> [f32; ENTITY_DIM] {
    let at = Observation::at(b, o.now_ms);
    let (dx, dy) = (at.0 - here.0, at.1 - here.1);
    let dist = dx.hypot(dy).max(1e-3);
    let facing_me = (b.heading.cos() * -dx + b.heading.sin() * -dy) / dist;
    let health = seen
        .get(&b.id)
        .filter(|s| s.band != 255 && s.max_hp > 0.0)
        .map_or(-1.0, |s| (s.hp / s.max_hp).clamp(0.0, 1.0));
    let f = fighters.get(&b.id).filter(|f| f.act != 0 && f.until_ms > o.now_ms);
    let mut e = [
        1.0,
        if is_target { 1.0 } else { 0.0 },
        dx / METRES,
        dy / METRES,
        dist / METRES,
        b.vx / METRES,
        b.vy / METRES,
        facing_me,
        health,
        f.map_or(0.0, |f| f.act as f32 / 16.0),
        // How long its visible move has been under way: never when it will be released.
        f.map_or(0.0, |f| o.now_ms.saturating_sub(f.act_ms) as f32 / 1000.0),
        f.map_or(0.0, |f| if f.target == o.me { 1.0 } else { 0.0 }),
        (o.now_ms.saturating_sub(b.t_ms) as f32 / 1000.0).min(10.0),
    ];
    sanitize(&mut e);
    e
}

/// Encode `own` (`OWN` floats), `item_stats` (`ITEM_STATS` floats), `cues` (`CUES * CUE`), and
/// `brief` (`BRIEF` floats) into `global` (`GLOBAL_LEN` floats), plus all perceived entities and
/// the player-equivalent [`ActionMask`].
pub fn encode_structured(o: &Observation, brief: Option<&BriefView>, slot: &SlotView) -> EncodedObs {
    let mut global = Vec::with_capacity(GLOBAL_LEN);
    let delivered: HashMap<u32, &BodyRow> = o.others.iter().filter(|b| b.id != o.me).map(|b| (b.id, b)).collect();
    let seen: HashMap<u32, &SeenRow> = o.seen.iter().filter(|s| delivered.contains_key(&s.id) || s.id == o.me).map(|s| (s.id, s)).collect();
    let fighters: HashMap<u32, &FighterRow> = o.fighters.iter().filter(|f| delivered.contains_key(&f.id)).map(|f| (f.id, f)).collect();

    // 1. Own features (`OWN` = 19)
    let own_vitals = o.vitals.iter().find(|v| v.id == o.me);
    let own_seen = o.seen.iter().find(|s| s.id == o.me);
    let hp_frac = own_vitals
        .filter(|v| v.max_hp > 0.0)
        .map(|v| (v.hp / v.max_hp).clamp(0.0, 1.0))
        .or_else(|| own_seen.filter(|s| s.max_hp > 0.0).map(|s| (s.hp / s.max_hp).clamp(0.0, 1.0)))
        .unwrap_or(-1.0);
    global.push(hp_frac);
    global.push(o.body.as_ref().map_or(0.0, |b| b.vx / METRES));
    global.push(o.body.as_ref().map_or(0.0, |b| b.vy / METRES));
    let own = o.own_fighter.as_ref().filter(|f| f.id == o.me && f.act != 0 && f.until_ms > o.now_ms);
    let is_guard = own.is_some_and(|f| o.skills.iter().any(|k| k.code == f.act && k.aim == "facing"));
    global.push(own.map_or(0.0, |f| f.act as f32 / 16.0));
    global.push(if is_guard { 0.0 } else { own.map_or(0.0, |f| f.release_ms.saturating_sub(o.now_ms) as f32 / 1000.0) });
    global.push(o.busy_until.saturating_sub(o.now_ms) as f32 / 1000.0);
    let stamina_now = own_vitals.map(|v| v.stamina_at(o.now_ms));
    let focus_now = own_vitals.map(|v| v.focus_at(o.now_ms));
    global.push(own_vitals.filter(|v| v.stamina_max > 0.0).map_or(-1.0, |v| (stamina_now.unwrap_or(0.0) / v.stamina_max).clamp(0.0, 1.0)));
    global.push(own_vitals.map_or(0.0, |v| (v.effective_stamina_rate(o.now_ms) / STAMINA_RATE_REF).clamp(-1.0, 1.0)));
    global.push(own_vitals.filter(|v| v.focus_max > 0.0).map_or(-1.0, |v| (focus_now.unwrap_or(0.0) / v.focus_max).clamp(0.0, 1.0)));
    global.push(if is_guard { 1.0 } else { 0.0 });
    global.push(if is_guard { own.map_or(0.0, |f| (o.now_ms.saturating_sub(f.act_ms) as f32 / 1000.0).min(10.0)) } else { 0.0 });
    for i in 0..SKILLS {
        let k = slot.skills.get(i).and_then(|s| o.skills.iter().find(|r| &r.skill == s));
        global.push(k.map_or(-1.0, |k| k.ready_ms.saturating_sub(o.now_ms) as f32 / 1000.0));
    }
    for i in 0..SKILLS {
        let k = slot.skills.get(i).and_then(|s| o.skills.iter().find(|r| &r.skill == s));
        let usable = k.map_or(-1.0, |k| {
            let ready = k.ready_ms <= o.now_ms;
            let not_busy = o.busy_until <= o.now_ms || k.aim == "dash";
            let affordable = match (own_vitals, k.pool.as_str()) {
                (Some(_), "focus") => focus_now.unwrap_or(0.0) >= k.cost,
                (Some(_), _) => stamina_now.unwrap_or(0.0) >= k.cost,
                (None, _) => true,
            };
            if ready && not_busy && affordable { 1.0 } else { 0.0 }
        });
        global.push(usable);
    }

    // 2. Item stat table features (`ITEM_STATS` = 8, from `my_inventory` only)
    global.extend_from_slice(&encode_item_stats(o));

    // 3. Recent cues addressed to me (`CUES * CUE` = 24)
    let mut cues: Vec<&CueRow> = o.cues.iter().filter(|c| c.viewer == o.viewer && c.at_ms <= o.now_ms).collect();
    cues.sort_by_key(|c| std::cmp::Reverse(c.at_ms));
    for i in 0..CUES {
        match cues.get(i) {
            Some(c) => {
                global.push(1.0);
                global.push(c.kind as f32 / 16.0);
                global.push(if c.actor == o.me { 1.0 } else if c.target == o.me { -1.0 } else { 0.0 });
                global.push(c.skill as f32 / 16.0);
                global.push(c.amount.clamp(-100.0, 100.0) / 100.0);
                global.push((o.now_ms - c.at_ms) as f32 / 1000.0);
            }
            None => global.extend(std::iter::repeat_n(0.0, CUE)),
        }
    }

    // 4. The brief's typed values (`BRIEF` = 17; an expired brief is none)
    let b = brief.filter(|b| !b.goal.is_empty() && b.expires_ms > o.now_ms);
    one_hot(&mut global, living_rules::graph::DELEGATE_GOALS, b.map_or(slot.goal.as_str(), |b| b.goal.as_str()));
    one_hot(&mut global, living_rules::body::STANCES, b.map_or("", |b| b.stance.as_str()));
    global.push(b.map_or(0.5, |b| b.risk));
    global.push(b.map_or(0.5, |b| b.style));
    global.push(if b.is_some() { 1.0 } else { 0.0 });
    for i in 0..living_rules::body::MAX_TRAITS {
        global.push(b.and_then(|b| b.traits.get(i).copied()).unwrap_or(0.0).clamp(-1.0, 1.0));
    }
    debug_assert_eq!(global.len(), GLOBAL_LEN);
    sanitize(&mut global);

    // 5. All delivered perceived entities (unbounded crowd size; order-invariant after max-pool)
    let target = if slot.target != 0 { slot.target } else { brief.map_or(0, |b| b.target) };
    let mut entities = Vec::with_capacity(o.others.len());
    if let Some(here) = o.here() {
        for other in &o.others {
            if other.id == o.me {
                continue;
            }
            entities.push(entity_vec(o, here, other, other.id == target, &seen, &fighters));
        }
    }

    let mask = ActionMask::from_obs(o, slot);
    EncodedObs { global, entities, mask }
}

/// A creature slot in the legacy flat encoding (`SLOT` = 12 floats).
fn creature(out: &mut Vec<f32>, o: &Observation, b: Option<&BodyRow>, seen: &HashMap<u32, &SeenRow>, fighters: &HashMap<u32, &FighterRow>) {
    let start = out.len();
    let (Some(b), Some(here)) = (b, o.here()) else {
        out.extend(std::iter::repeat_n(0.0, SLOT));
        return;
    };
    let e = entity_vec(o, here, b, false, seen, fighters);
    out.push(e[0]);
    out.extend_from_slice(&e[2..]);
    debug_assert_eq!(out.len() - start, SLOT);
}

/// The observation as a flat fixed-length vector ([`LEN`] values, all finite) for capture logs
/// and inspection. `RoleNet` uses [`encode_structured`] directly (permutation-invariant max-pool).
pub fn encode(o: &Observation, brief: Option<&BriefView>, slot: &SlotView) -> Vec<f32> {
    let s = encode_structured(o, brief, slot);
    let mut out = Vec::with_capacity(LEN);
    out.extend_from_slice(&s.global[..OWN + ITEM_STATS]);
    let delivered: HashMap<u32, &BodyRow> = o.others.iter().filter(|b| b.id != o.me).map(|b| (b.id, b)).collect();
    let seen: HashMap<u32, &SeenRow> = o.seen.iter().filter(|s| delivered.contains_key(&s.id) || s.id == o.me).map(|s| (s.id, s)).collect();
    let fighters: HashMap<u32, &FighterRow> = o.fighters.iter().filter(|f| delivered.contains_key(&f.id)).map(|f| (f.id, f)).collect();
    let target = if slot.target != 0 { slot.target } else { brief.map_or(0, |b| b.target) };
    creature(&mut out, o, delivered.get(&target).copied(), &seen, &fighters);
    let mut rest: Vec<&BodyRow> = o.others.iter().filter(|b| b.id != o.me && b.id != target).collect();
    if let Some(here) = o.here() {
        rest.sort_by(|a, b| {
            let (pa, pb) = (Observation::at(a, o.now_ms), Observation::at(b, o.now_ms));
            (pa.0 - here.0).hypot(pa.1 - here.1).total_cmp(&(pb.0 - here.0).hypot(pb.1 - here.1))
        });
    }
    for i in 0..OTHERS {
        creature(&mut out, o, rest.get(i).copied(), &seen, &fighters);
    }
    out.extend_from_slice(&s.global[OWN + ITEM_STATS..]);
    debug_assert_eq!(out.len(), LEN);
    sanitize(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: u32 = 7;
    const VIEWER: [u8; 32] = [1; 32];

    fn base() -> Observation {
        Observation {
            now_ms: 10_000,
            me: ME,
            viewer: VIEWER,
            body: Some(BodyRow { id: ME, x: 10.0, y: 10.0, t_ms: 9_900, ..Default::default() }),
            own_fighter: None,
            vitals: vec![VitalsRow {
                id: ME,
                hp: 80.0,
                max_hp: 100.0,
                stamina: 60.0,
                stamina_max: 100.0,
                stamina_rate: 25.0,
                stamina_from_ms: 9_600,
                focus: 90.0,
                focus_max: 100.0,
                focus_rate: 3.0,
                focus_from_ms: 9_800,
                at_ms: 9_600,
            }],
            inventory: vec![
                InventoryRow { owner: ME as u64, item: "spear".into(), qty: 1 },
                InventoryRow { owner: ME as u64, item: "bow".into(), qty: 1 },
                InventoryRow { owner: ME as u64, item: "arrow".into(), qty: 15 },
                InventoryRow { owner: ME as u64, item: "berries".into(), qty: 4 },
            ],
            item_defs: vec![],
            busy_until: 0,
            others: vec![BodyRow { id: 21, x: 12.0, y: 10.0, t_ms: 9_950, heading: std::f32::consts::PI, ..Default::default() }, BodyRow { id: 30, x: 20.0, y: 4.0, t_ms: 9_900, ..Default::default() }],
            seen: vec![
                SeenRow { id: ME, kind: "person".into(), own: true, band: 0, hp: 80.0, max_hp: 100.0 },
                SeenRow { id: 21, kind: "person".into(), own: false, band: 1, hp: 60.0, max_hp: 100.0 },
                SeenRow { id: 30, kind: "person".into(), own: false, band: 255, hp: 0.0, max_hp: 0.0 },
            ],
            fighters: vec![FighterRow { id: 21, act: 3, act_ms: 9_700, release_ms: 10_450, until_ms: 11_000, target: ME }],
            cues: vec![CueRow { viewer: VIEWER, at_ms: 9_700, kind: 1, actor: 21, target: ME, skill: 3, amount: 0.0 }],
            skills: vec![
                SkillRow { skill: "strike".into(), code: 1, reach: 1.6, ready_ms: 0, cost: 20.0, pool: "stamina".into(), aim: "creature".into() },
                SkillRow { skill: "dodge".into(), code: 2, reach: 0.0, ready_ms: 0, cost: 20.0, pool: "stamina".into(), aim: "dash".into() },
                SkillRow { skill: "block".into(), code: 4, reach: 0.0, ready_ms: 0, cost: 5.0, pool: "stamina".into(), aim: "facing".into() },
            ],
        }
    }

    fn slot() -> SlotView {
        SlotView { revision: 3, node: 2, goal: "engage".into(), target: 21, skills: vec!["strike".into(), "dodge".into(), "block".into()] }
    }

    #[test]
    fn the_vector_has_its_fixed_length_and_finite_values() {
        let v = encode(&base(), None, &slot());
        assert_eq!(v.len(), LEN);
        assert!(v.iter().all(|x| x.is_finite()));
        let t = &v[OWN + ITEM_STATS..OWN + ITEM_STATS + SLOT];
        assert_eq!(t[0], 1.0);
        assert!((t[9] - 0.3).abs() < 1e-4, "elapsed {}", t[9]);
        assert_eq!(t[10], 1.0);
        let s = encode_structured(&base(), None, &slot());
        assert_eq!(s.global.len(), GLOBAL_LEN);
        assert_eq!(s.entities.len(), 2);
        assert_eq!(s.entities[0][1], 1.0); // target
        assert_eq!(s.entities[1][1], 0.0); // non-target
    }

    #[test]
    fn another_creatures_release_time_never_reaches_the_vector() {
        let a = encode_structured(&base(), None, &slot());
        let mut o = base();
        o.fighters[0].release_ms = 99_999;
        assert_eq!(a, encode_structured(&o, None, &slot()));
        o.fighters[0].release_ms = 10_001;
        assert_eq!(a, encode_structured(&o, None, &slot()));
    }

    #[test]
    fn someone_not_delivered_in_the_scene_contributes_nothing() {
        let a = encode_structured(&base(), None, &slot());
        let mut o = base();
        o.fighters.push(FighterRow { id: 44, act: 3, act_ms: 9_900, release_ms: 10_200, until_ms: 12_000, target: ME });
        o.seen.push(SeenRow { id: 44, kind: "person".into(), own: false, band: 0, hp: 5.0, max_hp: 100.0 });
        assert_eq!(a, encode_structured(&o, None, &slot()));
        let hidden = SlotView { target: 44, ..slot() };
        let s = encode_structured(&o, None, &hidden);
        assert!(s.entities.iter().all(|e| e[1] == 0.0), "hidden target must not appear");
    }

    #[test]
    fn another_creatures_vitals_inventory_and_fighter_never_reach_the_vector() {
        let a = encode_structured(&base(), None, &slot());
        let mut o = base();
        o.vitals.push(VitalsRow {
            id: 21,
            hp: 1.0,
            max_hp: 100.0,
            stamina: 0.0,
            stamina_max: 100.0,
            stamina_rate: -4.0,
            stamina_from_ms: 9_000,
            focus: 0.0,
            focus_max: 100.0,
            focus_rate: 0.0,
            focus_from_ms: 9_000,
            at_ms: 9_000,
        });
        o.vitals.push(VitalsRow { id: 44, hp: 50.0, max_hp: 50.0, stamina: 10.0, stamina_max: 100.0, at_ms: 9_900, ..Default::default() });
        o.inventory.push(InventoryRow { owner: 21, item: "armor".into(), qty: 5 });
        o.inventory.push(InventoryRow { owner: 44, item: "salve".into(), qty: 9 });
        o.own_fighter = Some(FighterRow { id: 21, act: 4, act_ms: 9_500, release_ms: 17_500, until_ms: 17_500, target: 0 });
        assert_eq!(a, encode_structured(&o, None, &slot()));

        // Held guard never encodes `release_ms`.
        let mut g_short = base();
        g_short.vitals[0].stamina = 15.0;
        g_short.vitals[0].stamina_rate = -4.0;
        g_short.vitals[0].at_ms = 9_500;
        g_short.vitals[0].stamina_from_ms = 9_500;
        g_short.own_fighter = Some(FighterRow { id: ME, act: 4, act_ms: 9_500, release_ms: 10_300, until_ms: 10_300, target: 0 });
        let mut g_long = g_short.clone();
        g_long.own_fighter.as_mut().unwrap().release_ms = 17_500;
        g_long.own_fighter.as_mut().unwrap().until_ms = 17_500;
        let vs = encode_structured(&g_short, None, &slot());
        let vl = encode_structured(&g_long, None, &slot());
        assert_eq!(vs, vl, "held guard must not depend on release_ms ceiling");
        assert!((vs.global[6] - 0.13).abs() < 1e-4, "stamina_frac {}", vs.global[6]);
        assert!((vs.global[7] - (-4.0 / 25.0)).abs() < 1e-4, "stamina_rate_norm {}", vs.global[7]);
        assert_eq!(vs.global[4], 0.0, "held guard release_rem must be 0");
        assert_eq!(vs.global[9], 1.0, "guard_active");
        assert!((vs.global[10] - 0.5).abs() < 1e-4, "guard_elapsed_s {}", vs.global[10]);
        assert_eq!(vs.global[15], 0.0, "strike unusable at 13 stamina");
        assert_eq!(vs.global[17], 1.0, "block usable at 13 stamina");
    }

    #[test]
    fn item_stat_table_projects_numerics_and_transfers_to_unseen_items() {
        let mut spear_obs = base();
        spear_obs.inventory = vec![InventoryRow { owner: ME as u64, item: "spear".into(), qty: 1 }];
        let mut unseen_obs = base();
        unseen_obs.inventory = vec![InventoryRow { owner: ME as u64, item: "halberd".into(), qty: 1 }];
        unseen_obs.item_defs = vec![ItemDef {
            name: "halberd".into(),
            melee_dmg: 9.0,
            melee_reach: 2.3,
            melee_windup_s: 0.75,
            ..Default::default()
        }];
        assert_eq!(
            encode_item_stats(&spear_obs),
            encode_item_stats(&unseen_obs),
            "unseen item with identical stats must encode bit-identically (no one-hot IDs)"
        );
        let mut empty_obs = base();
        empty_obs.inventory.clear();
        let st_empty = encode_item_stats(&empty_obs);
        let st_spear = encode_item_stats(&spear_obs);
        assert!(st_spear[0] > st_empty[0] && st_spear[1] > st_empty[1]);
        let st_base = encode_item_stats(&base());
        assert_eq!(st_base[3], 1.0, "bow+arrows -> ranged_ready");
        assert!((st_base[4] - 0.5).abs() < 1e-5, "15/30 arrows");
        assert!((st_base[5] - 0.6).abs() < 1e-5, "4*15/100 berries");
    }

    #[test]
    fn action_mask_uses_only_player_delivered_rows_and_blocks_impossible_actions() {
        // Normal rested state: strike, dodge, block allowed; slot 3 out of scope -> false;
        // release_block when !guard_active -> false; run allowed (stamina 70 >= 30).
        let o = base();
        let m = ActionMask::from_obs(&o, &slot());
        assert_eq!(m.skill_allowed, [true, true, true, true, false, false]);
        assert!(m.run_allowed);

        // Low stamina (12.0 < 20.0 strike/dodge, >= 5.0 block, < 30.0 run):
        let mut low = base();
        low.vitals[0].stamina = 12.0;
        low.vitals[0].stamina_rate = 0.0;
        let ml = ActionMask::from_obs(&low, &slot());
        assert_eq!(ml.skill_allowed, [true, false, false, true, false, false]);
        assert!(!ml.run_allowed);

        // Holding guard at 12 stamina: block re-press masked false, release_block allowed!
        low.own_fighter = Some(FighterRow { id: ME, act: 4, act_ms: 9_800, release_ms: 17_800, until_ms: 17_800, target: 0 });
        let mg = ActionMask::from_obs(&low, &slot());
        assert_eq!(mg.skill_allowed, [true, false, false, false, false, true]);

        // Below 5 stamina and not guarding: all skills except none masked false!
        let mut dry = base();
        dry.vitals[0].stamina = 3.0;
        dry.vitals[0].stamina_rate = 0.0;
        let md = ActionMask::from_obs(&dry, &slot());
        assert_eq!(md.skill_allowed, [true, false, false, false, false, false]);
        assert!(!md.run_allowed);

        // Busy in recovery: strike/block masked false, dash (dodge) still allowed if affordable.
        let mut busy = base();
        busy.busy_until = 10_300;
        let mb = ActionMask::from_obs(&busy, &slot());
        assert_eq!(mb.skill_allowed, [true, false, true, false, false, false]);

        // Another creature's vitals/fighter never change my ActionMask!
        let mut polluted = dry.clone();
        polluted.vitals.push(VitalsRow { id: 21, hp: 100.0, max_hp: 100.0, stamina: 100.0, stamina_max: 100.0, at_ms: 10_000, ..Default::default() });
        polluted.own_fighter = Some(FighterRow { id: 21, act: 4, act_ms: 9_800, release_ms: 17_800, until_ms: 17_800, target: 0 });
        assert_eq!(md, ActionMask::from_obs(&polluted, &slot()));
    }

    #[test]
    fn rows_for_another_viewer_are_dropped() {
        let a = encode_structured(&base(), None, &slot());
        let mut o = base();
        o.cues.push(CueRow { viewer: [9; 32], at_ms: 9_990, kind: 2, actor: 30, target: 21, skill: 1, amount: 12.0 });
        assert_eq!(a, encode_structured(&o, None, &slot()));
    }

    #[test]
    fn identities_are_not_features() {
        let a = encode_structured(&base(), None, &slot());
        let mut o = base();
        let map = |id: u32| match id {
            21 => 1021,
            30 => 1030,
            x => x,
        };
        for b in o.others.iter_mut() {
            b.id = map(b.id);
        }
        for s in o.seen.iter_mut() {
            s.id = map(s.id);
        }
        for f in o.fighters.iter_mut() {
            f.id = map(f.id);
        }
        for c in o.cues.iter_mut() {
            c.actor = map(c.actor);
        }
        assert_eq!(a, encode_structured(&o, None, &SlotView { target: 1021, ..slot() }));
    }

    #[test]
    fn the_brief_conditions_by_typed_values_and_an_expired_one_is_none() {
        let b = BriefView { revision: 2, goal: "withdraw".into(), target: 0, stance: "guarded".into(), risk: 0.2, style: 0.9, traits: vec![0.5, -1.0], expires_ms: 20_000 };
        let with = encode_structured(&base(), Some(&b), &slot());
        let tail = &with.global[GLOBAL_LEN - BRIEF..];
        assert_eq!(tail, &[0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.2, 0.9, 1.0, 0.5, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let expired = BriefView { expires_ms: 9_000, ..b };
        assert_eq!(encode_structured(&base(), Some(&expired), &slot()), encode_structured(&base(), None, &slot()));
    }
}
