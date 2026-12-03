//! Deterministic stepping, a diagnostic (the `det_clock` law, off in play; docs/COMBAT_PHASE.md,
//! "Step 3 results"). With it on, a tick's clock is the last tick's plus 1/60 s, its random draws
//! come from a generator seeded from the tick number ([`crate::seed::Creating`]), and housekeeping
//! runs inside every 60th tick instead of on its own wall-clock schedule. Two copies of one world
//! (the same server volume copied while paused) then step alike on one build, and a difference
//! between two builds shows as a difference in a tick's table hashes, which each tick logs
//! (`det tick …`). Nothing here runs with the law off.
//!
//! **Ids.** SpacetimeDB 2.14.1 skips an auto-increment sequence ahead to its next block of 4,096
//! at random, about once in 4,096 values (`should_simulate_sequence_reallocation` in its
//! datastore, seeded from the operating system each time a database is loaded), so the same rows
//! get other ids on two servers. The hashes therefore name each auto-increment row by its rank
//! among its table's rows (the order ids are given in, which a skip keeps), and the references to
//! such ids that the battle writes are renamed the same way: far handles in text and in
//! experiences, structures (remains) in inventories, rot and familiarity, lines heard, missiles'
//! uses, and typed ids in deliberation scenes. One rule depends on an id's value: an experience's insert checks its observer's window
//! when `id % 32 == 0` (`perceive::percept`); under the law it checks on every 32nd insert instead
//! ([`window_due`]), the same cadence without the server's skips.

use crate::attention::{applied_gaze, attention};
use crate::floor::genesis;
use crate::records::{record, record_clock, record_party};
use crate::tables::*;
use living_rules::script::FAR_HANDLE_BASE;
use serde_json::Value;
use spacetimedb::{ReducerContext, Table};
use std::collections::HashMap;

/// The seed of the tick draws (any constant: both copies use the same).
pub const SEED: u64 = 0xDE7_C10C_u64;

/// The time of tick `t + 1`, `t` being the clock's last tick: the last tick's time plus 1/60 s,
/// in whole milliseconds by the tick count (16 or 17 ms a tick, 1,000 ms every 60).
pub fn next_ms(last_ms: u64, t: u64) -> u64 {
    last_ms + ((t + 1) * 1000 / 60 - t * 1000 / 60)
}

thread_local! {
    /// Experiences inserted under the law since this module instance began (`window_due`).
    static INSERTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Whether an experience's insert checks its observer's window: `id % 32 == 0` in play; under the
/// `det_clock` law every 32nd insert (both copies start from a fresh module instance).
pub fn window_due(ctx: &ReducerContext, id: u64) -> bool {
    if !crate::common::laws(ctx).det_clock {
        return id % 32 == 0;
    }
    INSERTS.with(|n| {
        let k = n.get() + 1;
        n.set(k);
        k % 32 == 0
    })
}

/// FNV-1a over bytes, with a final mix (so the sum below of rows that differ in one byte differs well).
fn row_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h
}

/// The sorted ids of each auto-increment table, for ranks.
struct Ranks(HashMap<&'static str, Vec<u64>>);

impl Ranks {
    /// An id's rank among its table's ids; one no longer in the table, its place among them
    /// marked (bit 40) so it never equals a present row's rank.
    fn of(&self, table: &str, id: u64) -> u64 {
        let v = &self.0[table];
        match v.binary_search(&id) {
            Ok(i) => i as u64,
            Err(i) => (1 << 40) | i as u64,
        }
    }

    /// A far handle's number (`FAR_HANDLE_BASE + id`) by its rank.
    fn far(&self, n: u32) -> u32 {
        if n >= FAR_HANDLE_BASE {
            FAR_HANDLE_BASE.saturating_add((self.of("far_handle", (n - FAR_HANDLE_BASE) as u64) & 0x0fff_ffff) as u32)
        } else {
            n
        }
    }

    /// Far handles written into text ("(#1000004143)": `#` and ten digits from `FAR_HANDLE_BASE`)
    /// by rank, in place (the same length, so the row's encoding keeps its shape).
    fn text(&self, bytes: &mut [u8]) {
        let mut i = 0;
        while i + 11 <= bytes.len() {
            if bytes[i] == b'#' && bytes[i + 1..i + 11].iter().all(u8::is_ascii_digit) && bytes.get(i + 11).map_or(true, |b| !b.is_ascii_digit()) {
                let n: u64 = std::str::from_utf8(&bytes[i + 1..i + 11]).unwrap().parse().unwrap();
                if n >= FAR_HANDLE_BASE as u64 && n < u32::MAX as u64 {
                    let r = self.far(n as u32);
                    bytes[i + 1..i + 11].copy_from_slice(format!("{r:010}").as_bytes());
                }
                i += 11;
            } else {
                i += 1;
            }
        }
    }

    /// Deliberation's JSON carries ids in several namespaces. Rank them where the
    /// scene builder provides the type, since unrelated tables may allocate the same number.
    fn scene(&self, source: &str) -> Option<String> {
        let mut scene: Value = serde_json::from_str(source).ok()?;
        let character = |id| self.of("character", id);
        if let Some(you) = scene.get_mut("you") {
            rank_field(you, "id", character);
        }
        for key in ["creatures", living_rules::species::SMELLED] {
            if let Some(rows) = scene.get_mut(key).and_then(Value::as_array_mut) {
                for row in rows {
                    rank_field(row, "id", |id| {
                        if (FAR_HANDLE_BASE as u64..=u32::MAX as u64).contains(&id) {
                            self.far(id as u32) as u64
                        } else {
                            character(id)
                        }
                    });
                    if let Some(visibly) = row.get_mut("visibly") {
                        rank_field(visibly, "at", character);
                    }
                }
            }
        }
        for (key, table) in [("structures", "structure"), ("resources", "resource_node")] {
            if let Some(rows) = scene.get_mut(key).and_then(Value::as_array_mut) {
                for row in rows {
                    let row = if table == "resource_node" {
                        let Some(nearest) = row.get_mut("nearest") else { continue };
                        nearest
                    } else {
                        row
                    };
                    rank_field(row, "id", |id| self.of(table, id));
                }
            }
        }
        for (key, party) in [("asked of you", "from"), ("you are waiting on", "to")] {
            if let Some(rows) = scene.get_mut("you").and_then(|you| you.get_mut(key)).and_then(Value::as_array_mut) {
                for row in rows {
                    rank_field(row, party, character);
                    rank_field(row, "offer", |id| self.of("trade_offer", id));
                    rank_field(row, "bond", |id| self.of("bond_offer", id));
                }
            }
        }
        if let Some(words) = scene.get_mut(living_rules::script::speech::EARSHOT) {
            if let Some(source) = words.as_str() {
                *words = replace_ids(source, "(#", &[")"], |id| {
                    if (FAR_HANDLE_BASE as u64..=u32::MAX as u64).contains(&id) {
                        Some(format!("far_handle:{}", self.of("far_handle", id - FAR_HANDLE_BASE as u64)))
                    } else {
                        Some(format!("character:{}", character(id)))
                    }
                }).into();
            }
        }
        if let Some(acts) = scene.pointer_mut("/you/decided, not yet done").and_then(Value::as_array_mut) {
            for act in acts {
                if let Some(source) = act.as_str() {
                    *act = replace_ids(source, " → #", &[""], |id| {
                        let (table, rank) = self.target_rank(id)?;
                        Some(format!("{table}:{rank}"))
                    }).into();
                }
            }
        }
        Some(scene.to_string())
    }

    // Queued target descriptions erase the type. Follow brain::resolve's namespace
    // priority for extant ids and leave unresolvable numbers alone.
    fn target_rank(&self, id: u64) -> Option<(&'static str, u64)> {
        if (FAR_HANDLE_BASE as u64..=u32::MAX as u64).contains(&id) {
            return Some(("far_handle", self.of("far_handle", id - FAR_HANDLE_BASE as u64)));
        }
        ["character", "structure", "resource_node"].into_iter().find_map(|table| {
            self.0[table].binary_search(&id).ok().map(|rank| (table, rank as u64))
        })
    }

    fn reason(&self, source: &str) -> String {
        let character = |id| Some(self.of("character", id).to_string());
        let target = |id| self.target_rank(id).map(|(table, rank)| format!("{table}:{rank}"));
        source.split('\n').map(|line| {
            // These are authority-generated sentences. Leave other prose and its numbers alone.
            let line = replace_ids(line, "(offer ", &["), or let it pass."], |id| {
                Some(self.of("trade_offer", id).to_string())
            });
            let line = replace_ids(&line, "(bond ", &["); choose conceive"], |id| {
                Some(self.of("bond_offer", id).to_string())
            });
            let line = replace_ids(&line, "(#", &[") asks to start a family with you;", ") asks to start a family with you (bond "], character);
            if line.starts_with("You long for a child with ") || line.starts_with("You long for another child with ") {
                replace_ids(&line, "(#", &[")."], character)
            } else if line.starts_with("What you had decided did not work out: ") {
                let line = replace_ids(&line, " → #", &[":"], target);
                let line = replace_ids(&line, "no #", &[" in sight"], target);
                replace_ids(&line, "#", &[" is dead: their remains lie in sight"], character)
            } else {
                line
            }
        }).collect::<Vec<_>>().join("\n")
    }

    /// A structure's owner key (`STRUCTURE_BIT | id`) or familiarity key (`FAM_STRUCTURE | id`)
    /// by the structure's rank.
    fn structure_key(&self, key: u64, bit: u64) -> u64 {
        if key & (7 << 40) == bit {
            bit | (self.of("structure", key & ((1 << 40) - 1)) & ((1 << 40) - 1))
        } else {
            key
        }
    }
}

fn rank_field(row: &mut Value, key: &str, rank: impl Fn(u64) -> u64) {
    if let Some(field) = row.get_mut(key) {
        if let Some(id) = field.as_u64() {
            *field = rank(id).into();
        }
    }
}

fn replace_ids(source: &str, prefix: &str, suffixes: &[&str], rank: impl Fn(u64) -> Option<String>) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some((before, after)) = rest.split_once(prefix) {
        out.push_str(before);
        out.push_str(prefix);
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        let (number, tail) = after.split_at(digits);
        let matches = suffixes.iter().any(|suffix| if suffix.is_empty() { tail.is_empty() } else { tail.starts_with(suffix) });
        if let Some(replacement) = matches.then(|| number.parse().ok().and_then(&rank)).flatten() {
            out.push_str(&replacement);
        } else {
            out.push_str(number);
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// A table's rows as a multiset: the wrapping sum of the rows' hashes and the row count. The
/// order rows are stored in does not count (the same rows in another order hash the same).
fn table_hash<T: spacetimedb::Serialize>(ranks: &Ranks, rows: impl Iterator<Item = T>) -> (u64, u32) {
    let mut sum = 0u64;
    let mut n = 0u32;
    let mut bytes = Vec::with_capacity(256);
    for r in rows {
        bytes.clear();
        spacetimedb::spacetimedb_lib::bsatn::to_writer(&mut bytes, &r).expect("a row serializes");
        if bytes.contains(&b'#') {
            ranks.text(&mut bytes);
        }
        sum = sum.wrapping_add(row_hash(&bytes));
        n += 1;
    }
    (sum, n)
}

macro_rules! sorted_ids {
    ($ctx:expr, $m:expr; $($t:ident),* $(,)?) => {
        $( $m.insert(stringify!($t), { let mut v: Vec<u64> = $ctx.db.$t().iter().map(|r| r.id as u64).collect(); v.sort_unstable(); v }); )*
    };
}

macro_rules! hash_plain {
    ($ctx:expr, $ranks:expr, $out:expr; $($t:ident),* $(,)?) => {
        $( $out.push((stringify!($t), table_hash($ranks, $ctx.db.$t().iter()))); )*
    };
}

macro_rules! hash_ranked {
    ($ctx:expr, $ranks:expr, $out:expr; $($t:ident),* $(,)?) => {
        $( $out.push((stringify!($t), table_hash($ranks, $ctx.db.$t().iter().map(|mut r| { r.id = $ranks.of(stringify!($t), r.id as u64) as _; r })))); )*
    };
}

/// Log this tick's hash of every table that the world's state lives in. Left out: the clock and
/// stats rows (they hold wall-clock gaps), the scheduled timers, the installed script and the
/// static land (they never change in a run), connections and the event tables (never stored).
pub fn trace(ctx: &ReducerContext, tick: u64) {
    let mut m = HashMap::new();
    sorted_ids!(ctx, m;
        acquaintance, act_queue, artifact, audience, belief, bond_offer, character, chronicle, combat_seen,
        community, cue, expecting, experience, familiar, far_handle, fight_seen, ground_edit, guest,
        heard_asleep, inventory, join_request, judged, judgment, know_how, known_ground, law_change,
        look_line, membership, missile, perceived, place, practice, projected, record_party, record,
        relation, remembered, reveal, routine, seen_stock, seen_structures, sex_seen,
        skill_use, structure, thought, trade_offer,
    );
    let mut rnodes: Vec<crate::tables::ResourceNode> = ctx.db.resource_node().iter().collect();
    rnodes.sort_unstable_by_key(|n| n.id);
    m.insert("resource_node", rnodes.iter().map(|n| n.id).collect());
    let ranks = Ranks(m);
    let r = &ranks;
    let mut out: Vec<(&str, (u64, u32))> = Vec::with_capacity(128);
    hash_plain!(ctx, r, out;
        world, look, sex, background, world_law, law_override, law_revision,
        cover_law, cover_ground, land_plan, settlement, body, steer, walk_route, vitals,
        brain, mind_state, wake, infant_cry, speech_card, slumber,
    );
    out.push(("lot", table_hash(r, ctx.db.lot().iter().map(|mut l| {
        if l.structure != 0 {
            l.structure = r.of("structure", l.structure);
        }
        l
    }))));
    out.push(("gate", table_hash(r, ctx.db.gate().iter().map(|mut g| {
        g.id = r.of("structure", g.id);
        if g.community != 0 {
            g.community = r.of("community", g.community as u64) as u32;
        }
        g
    }))));
    out.push(("routine_stat", table_hash(r, ctx.db.routine_stat().iter().map(|mut rs| {
        rs.id = r.of("routine", rs.id);
        rs
    }))));
    out.push(("activity", table_hash(r, ctx.db.activity().iter().map(|mut a| {
        match a.target.class {
            1 if a.target.id != 0 => a.target.id = r.of("resource_node", a.target.id),
            2 if a.target.id != 0 => a.target.id = r.of("structure", a.target.id),
            3 if a.target.id != 0 => a.target.id = r.of("character", a.target.id),
            4 if a.target.id != 0 => a.target.id = r.of("place", a.target.id),
            5 if a.target.id != 0 => a.target.id = r.of("artifact", a.target.id),
            _ => {}
        }
        if a.offer != 0 {
            a.offer = r.of("trade_offer", a.offer);
        }
        if a.record != 0 {
            a.record = r.of("record", a.record);
        }
        a
    }))));
    out.push(("deliberation", table_hash(r, ctx.db.deliberation().iter().map(|mut d| {
        d.actor = r.of("character", d.actor as u64) as u32;
        d.reason = r.reason(&d.reason);
        if let Some(scene) = r.scene(&d.scene) {
            d.scene = scene;
        }
        d
    }))));
    hash_plain!(ctx, r, out;
        persona, standing,
        rearing, genome, pasture, skill_card, fighter, readiness, character_senses, character_earshot,
        weather, skill_code, act_card, doing, heard, knowledge_epoch, hear_salt,
        fighter_seen, player, motion_seen, doing_seen, motion_near, fighter_near, doing_near,
        seen_body_copy, copy_state, rhythm, attention, applied_gaze, record_clock,
        genesis, fast_ask, mind_cursor,
    );
    out.push(("last_look", table_hash(r, ctx.db.last_look().iter().map(|mut l| {
        if l.max_structure != 0 {
            l.max_structure = r.of("structure", l.max_structure);
        }
        l
    }))));
    hash_ranked!(ctx, r, out;
        acquaintance, act_queue, audience, belief, bond_offer, character, chronicle, combat_seen,
        community, cue, expecting, ground_edit, guest, heard_asleep, join_request, judged, judgment,
        know_how, known_ground, law_change, look_line, place, practice,
        record, relation, remembered, reveal, routine,
        sex_seen, skill_use, thought, trade_offer, far_handle, fight_seen,
    );
    out.push(("artifact", table_hash(r, ctx.db.artifact().iter().map(|mut a| {
        a.id = r.of("artifact", a.id);
        a.holder = r.structure_key(a.holder, STRUCTURE_BIT);
        a
    }))));
    out.push(("membership", table_hash(r, ctx.db.membership().iter().map(|mut m| {
        m.id = r.of("membership", m.id);
        m.community = r.of("community", m.community as u64) as u32;
        m
    }))));
    out.push(("record_party", table_hash(r, ctx.db.record_party().iter().map(|mut p| {
        p.id = r.of("record_party", p.id);
        p.record = r.of("record", p.record);
        if p.party >= living_rules::records::COMMUNITY {
            let cid = p.party - living_rules::records::COMMUNITY;
            p.party = living_rules::records::COMMUNITY + r.of("community", cid);
        }
        p
    }))));
    out.push(("seen_stock", table_hash(r, ctx.db.seen_stock().iter().map(|mut s| {
        s.id = r.of("seen_stock", s.id);
        for n in &mut s.nodes {
            *n = r.of("resource_node", *n);
        }
        s
    }))));
    out.push(("seen_structures", table_hash(r, ctx.db.seen_structures().iter().map(|mut s| {
        s.id = r.of("seen_structures", s.id);
        let mut merged: Vec<u64> = Vec::with_capacity(s.ranges.len());
        for pair in s.ranges.chunks_exact(2) {
            let lo = r.of("structure", pair[0]);
            let hi = r.of("structure", pair[1]);
            if let Some(prev_hi) = merged.last_mut() {
                if *prev_hi + 1 >= lo {
                    *prev_hi = (*prev_hi).max(hi);
                    continue;
                }
            }
            merged.push(lo);
            merged.push(hi);
        }
        s.ranges = merged;
        s
    }))));
    out.push(("experience", table_hash(r, ctx.db.experience().iter().map(|mut e| {
        e.id = r.of("experience", e.id);
        e.subject = r.far(e.subject);
        e.object = r.far(e.object);
        e
    }))));
    out.push(("structure", table_hash(r, ctx.db.structure().iter().map(|mut s| {
        s.id = r.of("structure", s.id);
        s
    }))));
    out.push(("inventory", table_hash(r, ctx.db.inventory().iter().map(|mut i| {
        i.id = r.of("inventory", i.id);
        i.owner = r.structure_key(i.owner, STRUCTURE_BIT);
        i
    }))));
    // Written only under `perceived_holds_on`: hashed once it has rows, so a trace with the law
    // off is the trace before the table.
    if ctx.db.seen_store().count() > 0 {
        out.push(("seen_store", table_hash(r, ctx.db.seen_store().iter().map(|mut x| {
            x.id = 0;
            x.actor = r.of("character", x.actor as u64) as u32;
            x.structure = r.of("structure", x.structure);
            x
        }))));
    }
    out.push(("rot", table_hash(r, ctx.db.rot().iter().map(|mut x| {
        x.structure = r.of("structure", x.structure);
        x
    }))));
    out.push(("familiar", table_hash(r, ctx.db.familiar().iter().map(|mut f| {
        f.id = r.of("familiar", f.id);
        f.thing = r.structure_key(f.thing, FAM_STRUCTURE);
        f
    }))));
    out.push(("line_heard", table_hash(r, ctx.db.line_heard().iter().map(|mut l| {
        l.line = r.of("experience", l.line);
        l
    }))));
    out.push(("missile", table_hash(r, ctx.db.missile().iter().map(|mut x| {
        x.id = r.of("missile", x.id);
        x.use_id = r.of("skill_use", x.use_id);
        x
    }))));
    out.push(("resource_node", table_hash(r, rnodes.into_iter().enumerate().map(|(idx, mut n)| {
        n.id = idx as u64;
        if n.pool != 0 {
            n.pool = r.of("resource_node", n.pool);
        }
        n
    }))));
    // Players' rows (det_compare with players). A sweep inserts a viewer's `perceived` and
    // `projected` rows in a hash set's order, which a module instance's history decides, so two
    // copies give the same rows other ids, and other ranks. These tables, and the rows that name
    // their ids (the mirror of projections by `projected` id; act outcomes and released lines by
    // `experience` id, whose deletes follow the same lines), are hashed by content with the id
    // columns left out; their row counts stay in the hash. (The gaps between their ids cannot be
    // compared: 2.14.1's random sequence skips put them anywhere, which ranks absorb only when
    // the order of inserts is the same.)
    out.push(("perceived", table_hash(r, ctx.db.perceived().iter().map(|mut x| {
        x.id = 0;
        x
    }))));
    out.push(("projected", table_hash(r, ctx.db.projected().iter().map(|mut x| {
        x.id = 0;
        x
    }))));
    out.push(("act_outcome", table_hash(r, ctx.db.act_outcome().iter().map(|mut x| {
        x.id = 0;
        x
    }))));
    out.push(("line_seen", table_hash(r, ctx.db.line_seen().iter().map(|mut l| {
        l.id = 0;
        l.line.id = 0;
        l.line.subject = r.far(l.line.subject);
        l.line.object = r.far(l.line.object);
        l
    }))));
    out.push(("seen_character_copy", table_hash(r, ctx.db.seen_character_copy().iter().map(|mut c| {
        c.id = 0;
        c
    }))));
    let all = out.iter().fold(0u64, |a, (_, (h, _))| a.rotate_left(5) ^ h);
    let tables: Vec<String> = out.iter().map(|(t, (h, n))| format!("{t}={h:016x}/{n}")).collect();
    let line = format!("det tick {tick} all={all:016x} {}", tables.join(" "));
    #[cfg(all(feature = "native-step", not(target_arch = "wasm32")))]
    LAST_TRACE.with(|c| *c.borrow_mut() = Some(line.clone()));
    log::info!("{line}");
}

#[cfg(all(feature = "native-step", not(target_arch = "wasm32")))]
thread_local! {
    static LAST_TRACE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

#[cfg(all(feature = "native-step", not(target_arch = "wasm32")))]
pub fn take_last_trace() -> Option<String> {
    LAST_TRACE.with(|c| c.borrow_mut().take())
}

#[cfg(all(feature = "native-step", not(target_arch = "wasm32")))]
pub(crate) fn reset_caches() {
    INSERTS.with(|c| c.set(0));
    PERTURBED.with(|c| c.set(false));
    LAST_TRACE.with(|c| *c.borrow_mut() = None);
}

thread_local! {
    static PERTURBED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A control for the comparison, compiled in only when `LIVING_DET_PERTURB` is set at build time
/// (a number): that many extra hashers are made at the first tick under the law, which moves the
/// keys of every hash map made after them (std's `RandomState` counts up from per-instance keys).
/// A build so perturbed must still compare identical with its unperturbed self: nothing the world
/// does may depend on a hash map's order.
pub fn perturb() {
    if let Some(n) = option_env!("LIVING_DET_PERTURB").and_then(|v| v.parse::<u32>().ok()) {
        if !PERTURBED.with(|p| p.replace(true)) {
            for _ in 0..n {
                std::hint::black_box(std::collections::hash_map::RandomState::new());
            }
            log::info!("det: {n} hashers made at the first tick (LIVING_DET_PERTURB)");
        }
    }
}

/// Pause the world at the end of tick `tick` when the `det_stop` law names it (or an earlier one).
pub fn stop_at(ctx: &ReducerContext, tick: u64, stop: f32) {
    if stop > 0.0 && tick >= stop as u64 {
        if let Some(mut w) = ctx.db.world().id().find(0) {
            w.paused = true;
            ctx.db.world().id().update(w);
            crate::common::invalidate_world();
            log::info!("det tick {tick}: paused (det_stop {stop})");
        }
    }
}

// ---- diagnostic input staging & host-vs-wasm32 float probe (native-stepping prototype) --------

/// Stage one diagnostic input to execute at `det_now_ms` inside tick `tick` when `det_clock` holds.
/// Admin only.
#[spacetimedb::reducer]
pub fn det_stage_input(ctx: &ReducerContext, tick: u64, seq: u32, actor: u32, kind: String, payload: String) -> Result<(), String> {
    let w = crate::common::world(ctx);
    if ctx.sender() != w.admin {
        return Err("admin only".into());
    }
    ctx.db.det_input().insert(DetInput { id: 0, tick, seq, actor, kind, payload });
    Ok(())
}

/// Stage a JSON array of `{tick, seq, actor, kind, payload}` diagnostic inputs in one call.
#[spacetimedb::reducer]
pub fn det_stage_batch(ctx: &ReducerContext, batch_json: String) -> Result<(), String> {
    let w = crate::common::world(ctx);
    if ctx.sender() != w.admin {
        return Err("admin only".into());
    }
    #[derive(serde::Deserialize)]
    struct Item {
        tick: u64,
        #[serde(default)]
        seq: u32,
        #[serde(default)]
        actor: u32,
        kind: String,
        #[serde(default)]
        payload: String,
    }
    let items: Vec<Item> = serde_json::from_str(&batch_json).map_err(|e| format!("det_stage_batch: {e}"))?;
    for it in items {
        ctx.db.det_input().insert(DetInput { id: 0, tick: it.tick, seq: it.seq, actor: it.actor, kind: it.kind, payload: it.payload });
    }
    Ok(())
}

/// Apply all staged `det_input` rows due at `next_tick`, deleting each row as it runs.
/// Called inside `tick` ONLY when `det_clock` holds (with `det_now_ms` and `Creating::start` active).
pub(crate) fn apply_staged(ctx: &ReducerContext, next_tick: u64, now: u64) {
    let mut rows: Vec<DetInput> = ctx.db.det_input().tick().filter(next_tick).collect();
    if rows.is_empty() {
        return;
    }
    rows.sort_unstable_by_key(|r| (r.seq, r.id));
    for r in rows {
        ctx.db.det_input().id().delete(r.id);
        let res = apply_one(ctx, &r, now);
        if let Err(e) = res {
            log::warn!("det_input tick={next_tick} seq={} kind={} actor={}: {e}", r.seq, r.kind, r.actor);
        }
    }
}

fn find_actor_by_name(ctx: &ReducerContext, name: &str) -> Option<u32> {
    let mut matches: Vec<u32> = ctx.db.character().iter().filter(|c| c.alive && c.name == name).map(|c| c.id).collect();
    matches.sort_unstable();
    matches.last().copied()
}

fn apply_one(ctx: &ReducerContext, r: &DetInput, now: u64) -> Result<(), String> {
    let v: Value = if r.payload.is_empty() { Value::Null } else { serde_json::from_str(&r.payload).unwrap_or(Value::Null) };
    let resolve_actor = |a: u32| -> Result<u32, String> {
        if a != 0 {
            return Ok(a);
        }
        find_actor_by_name(ctx, "Wren").ok_or_else(|| "no living Wren for actor=0".into())
    };
    let resolve_target = |t: u32, subject: u32| -> u32 {
        if t != 0 {
            return t;
        }
        if v.get("target_foe").and_then(Value::as_bool).unwrap_or(false) {
            // The delegated slot's target is the arena foe.
            ctx.db.body_slot().actor().find(subject).map_or(0, |s| s.target)
        } else {
            0
        }
    };
    match r.kind.as_str() {
        "arena_heavy_setup" => {
            let delegate = v.get("delegate").and_then(Value::as_bool).unwrap_or(true);
            let w = crate::common::world(ctx);
            let map = crate::common::map(ctx);
            let arrive = crate::island::arrival(ctx);
            let arrive_at = map.nearest_walkable(arrive.0, arrive.1).ok_or("no room at arrival")?;
            let subject = crate::seed::spawn_creature(ctx, "Wren", "person", w.admin, true, arrive_at, now);
            // Match living/trials/arena-heavy.json: place subject at arrival + (-60, 0), foe nearest arrival at subject + (6, 0).
            let s_pos = crate::free_spot(ctx, subject, (arrive.0 - 60.0, arrive.1), false, None, now)?;
            crate::motion::place(ctx, subject, s_pos, now)?;
            let mut people: Vec<(f32, u32)> = ctx.db.character().kind().filter("person")
                .filter(|c| c.alive && c.stage == 2 && c.id != subject)
                .filter_map(|c| {
                    let b = ctx.db.body().id().find(c.id)?;
                    let dx = b.x - arrive.0;
                    let dy = b.y - arrive.1;
                    Some((dx * dx + dy * dy, c.id))
                })
                .collect();
            people.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let foe = people.first().map(|x| x.1).ok_or("no living adult foe")?;
            let sat = ctx.db.body().id().find(subject).map(|b| (b.x, b.y)).unwrap_or(s_pos);
            let f_pos = crate::free_spot(ctx, foe, (sat.0 + 6.0, sat.1), false, None, now)?;
            crate::motion::place(ctx, foe, f_pos, now)?;
            for (item, qty) in [("bow", 1u32), ("arrow", 30), ("berries", 4), ("spear", 1)] {
                crate::common::inv_add(ctx, subject as u64, item, qty);
            }
            crate::common::inv_add(ctx, foe as u64, "spear", 1);
            for t in ["fire", "fire_bolt", "wound_tending"] {
                crate::common::learn(ctx, subject, t, "granted", now);
            }
            crate::common::learn(ctx, foe, "wound_tending", "granted", now);
            let foe_graph = format!(
                r#"{{"first":[{{"seq":[{{"do":{{"skill":"attack","target":{{"id":{subject}}}}}}},{{"if":{{"cond":{{"health":{{"below":70}}}},"then":{{"first":[{{"seq":[{{"do":{{"skill":"heal","target":"self"}}}},{{"first":[{{"if":{{"cond":{{"chance":0.5}},"then":{{"wait":1.5}}}}}},{{"wait":2.5}}]}}]}},{{"first":[{{"if":{{"cond":{{"chance":0.5}},"then":{{"wait":2}}}}}},{{"wait":3}}]}}]}},"else":{{"first":[{{"if":{{"cond":{{"chance":0.5}},"then":{{"wait":2}}}}}},{{"wait":3}}]}}}}}}]}}]}}"#
            );
            crate::mind::set_graph(ctx, foe, &foe_graph, "arena-heavy", "det", now)?;
            if delegate {
                let subj_graph = format!(
                    r#"{{"first":[{{"delegate":{{"goal":"engage","target":{{"id":{foe}}},"skills":["strike","dodge","block"],"exit":{{"health":{{"below":15.0}}}}}}}},{{"do":{{"skill":"flee","target":{{"id":{foe}}},"run":true}}}}]}}"#
                );
                crate::mind::set_graph(ctx, subject, &subj_graph, "arena-heavy-body", "det", now)?;
                let body_id = spacetimedb::Identity::from_claims("det-body", "wren");
                crate::delegation::open_actor(ctx, subject, body_id, w.admin, now)?;
            }
            let sb = ctx.db.body().id().find(subject).unwrap();
            let fb = ctx.db.body().id().find(foe).unwrap();
            log::info!("det arena_heavy_setup subject={subject} foe={foe} sx={:.3} sy={:.3} fx={:.3} fy={:.3} delegate={delegate}", sb.x, sb.y, fb.x, fb.y);
            Ok(())
        }
        "human_move" => {
            let actor = resolve_actor(r.actor)?;
            let (me, driver) = crate::delegation::input_for_actor(ctx, actor, None, now)?;
            let dx = v["dx"].as_f64().unwrap_or(0.0) as f32;
            let dy = v["dy"].as_f64().unwrap_or(0.0) as f32;
            let run = v["run"].as_bool().unwrap_or(false);
            crate::human_move_as(ctx, me.id, driver, dx, dy, run, now)
        }
        "human_face" => {
            let actor = resolve_actor(r.actor)?;
            let (me, _) = crate::delegation::input_for_actor(ctx, actor, None, now)?;
            let (dx, dy) = if v.get("aim_foe").and_then(Value::as_bool).unwrap_or(false) {
                let foe = ctx.db.body_slot().actor().find(me.id).map_or(0, |s| s.target);
                match (ctx.db.body().id().find(me.id), ctx.db.body().id().find(foe)) {
                    (Some(a), Some(b)) => {
                        let pa = crate::common::pos(&a, now);
                        let pb = crate::common::pos(&b, now);
                        (pb.0 - pa.0, pb.1 - pa.1)
                    }
                    _ => (1.0, 0.0),
                }
            } else {
                (v["dx"].as_f64().unwrap_or(0.0) as f32, v["dy"].as_f64().unwrap_or(0.0) as f32)
            };
            crate::human_face_as(ctx, me.id, dx, dy, now)
        }
        "use_skill" => {
            let actor = resolve_actor(r.actor)?;
            let skill = v["skill"].as_str().ok_or("missing skill")?.to_string();
            let (me, driver) = crate::delegation::input_for_actor(ctx, actor, Some(&skill), now)?;
            let target = resolve_target(v["target"].as_u64().unwrap_or(0) as u32, me.id);
            let (x, y) = if v.get("aim_foe").and_then(Value::as_bool).unwrap_or(false) && target != 0 {
                ctx.db.body().id().find(target).map(|b| crate::common::pos(&b, now)).unwrap_or((0.0, 0.0))
            } else if v.get("rel").and_then(Value::as_bool).unwrap_or(false) {
                let here = ctx.db.body().id().find(me.id).map(|b| crate::common::pos(&b, now)).unwrap_or((0.0, 0.0));
                (here.0 + v["dx"].as_f64().unwrap_or(0.0) as f32, here.1 + v["dy"].as_f64().unwrap_or(0.0) as f32)
            } else {
                (v["x"].as_f64().unwrap_or(0.0) as f32, v["y"].as_f64().unwrap_or(0.0) as f32)
            };
            crate::combat::use_skill_as(ctx, me.id, driver, skill, target, x, y, now)
        }
        "release_skill" => {
            let actor = resolve_actor(r.actor)?;
            let (me, _) = crate::delegation::input_for_actor(ctx, actor, None, now)?;
            let skill = v["skill"].as_str().ok_or("missing skill")?;
            crate::combat::release_skill_as(ctx, me.id, skill, now)
        }
        "body_beat" => {
            let actor = resolve_actor(r.actor)?;
            crate::delegation::beat_actor(ctx, actor, now)
        }
        "set_behavior" => {
            let actor = resolve_actor(r.actor)?;
            crate::mind::set_graph(ctx, actor, &r.payload, "det", "det", now).map(|_| ())
        }
        other => Err(format!("unknown det_input kind `{other}`")),
    }
}

/// Explicit host-vs-wasm32 floating-point parity probe over `living_rules::steer` and `living_rules::sight`.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct FloatProbeReport {
    pub steer_hash: String,
    pub sight_hash: String,
    pub ops: std::collections::BTreeMap<String, String>,
    pub samples: std::collections::BTreeMap<String, Vec<String>>,
}

fn fnv_u32(h: &mut u64, x: u32) {
    for b in x.to_le_bytes() {
        *h ^= b as u64;
        *h = h.wrapping_mul(0x0100_0000_01b3);
    }
}

fn fnv_f32(h: &mut u64, x: f32) {
    fnv_u32(h, x.to_bits());
}

/// Run the deterministic float probe over `steer` and `sight`, returning exact bit-level hashes
/// and sample `f32::to_bits()` hex values for every sub-operation.
pub fn run_float_probe() -> FloatProbeReport {
    use living_rules::map::{Map, Terrain};
    use living_rules::sight::{self, Field, Senses};
    use living_rules::steer::{self, Tuning, Want};

    let mut map = Map::from_chunks(32, 32, std::iter::empty());
    for y in 0..32i32 {
        for x in 0..32i32 {
            let t = if x == 0 || y == 0 || x == 31 || y == 31 {
                Terrain::Water
            } else if (x == 16 && (8..24).contains(&y) && y != 16) || (x == 10 && y == 10) || (x == 22 && y == 20) {
                Terrain::Rock
            } else if y == 16 && (4..28).contains(&x) {
                Terrain::Road
            } else {
                Terrain::Grass
            };
            map.set(x, y, t);
        }
    }
    let tuning = Tuning::default();
    let mut ops = std::collections::BTreeMap::new();
    let mut samples = std::collections::BTreeMap::new();
    let mut push = |name: &str, h: u64, samp: Vec<u32>| {
        ops.insert(name.to_string(), format!("{h:016x}"));
        samples.insert(name.to_string(), samp.into_iter().map(|b| format!("{b:08x}")).collect());
    };

    // 1. steer::arc
    let mut h_arc = 0xcbf2_9ce4_8422_2325u64;
    let mut s_arc = Vec::new();
    for i in 0..200u32 {
        let f = i as f32;
        let heading = -3.1 + f * 0.0317;
        let speed = 1.5 + (i % 7) as f32 * 0.65;
        let turn = if i % 5 == 0 { 0.0 } else { -2.4 + (i % 13) as f32 * 0.41 };
        let dt = 0.016666668 * ((i % 19) + 1) as f32;
        let (x, y, h) = steer::arc(12.3 + f * 0.05, 14.7 - f * 0.03, heading, speed, turn, dt);
        fnv_f32(&mut h_arc, x);
        fnv_f32(&mut h_arc, y);
        fnv_f32(&mut h_arc, h);
        if i < 6 {
            s_arc.extend([x.to_bits(), y.to_bits(), h.to_bits()]);
        }
    }
    push("steer.arc", h_arc, s_arc);

    // 2. steer::pose
    let mut h_pose = 0xcbf2_9ce4_8422_2325u64;
    let mut s_pose = Vec::new();
    for i in 0..200u32 {
        let f = i as f32;
        let heading = -2.9 + f * 0.0293;
        let speed = 2.1 + (i % 5) as f32 * 0.45;
        let turn = -1.9 + (i % 11) as f32 * 0.37;
        let turn_s = 0.05 + (i % 9) as f32 * 0.07;
        let dt = 0.02 + (i % 15) as f32 * 0.06;
        let (x, y, h) = steer::pose(8.1 + f * 0.02, 9.4 + f * 0.01, heading, speed, turn, turn_s, dt);
        fnv_f32(&mut h_pose, x);
        fnv_f32(&mut h_pose, y);
        fnv_f32(&mut h_pose, h);
        if i < 6 {
            s_pose.extend([x.to_bits(), y.to_bits(), h.to_bits()]);
        }
    }
    push("steer.pose", h_pose, s_pose);

    // 3. steer::plan
    let mut h_plan = 0xcbf2_9ce4_8422_2325u64;
    let mut s_plan = Vec::new();
    for i in 0..100u32 {
        let f = i as f32;
        let p = (4.5 + (i % 11) as f32 * 0.85, 5.2 + (i / 11) as f32 * 1.9);
        let heading = -3.0 + f * 0.061;
        let dir = -2.7 + f * 0.057;
        let want = Want { dir, speed: 3.2 + (i % 4) as f32 * 0.7, agile: i % 7 == 0, max_dt: 1.5 };
        let seg = steer::plan(&map, p, heading, 2.5, want, &tuning);
        fnv_f32(&mut h_plan, seg.speed);
        fnv_f32(&mut h_plan, seg.turn);
        fnv_f32(&mut h_plan, seg.turn_s);
        fnv_f32(&mut h_plan, seg.dur);
        if i < 6 {
            s_plan.extend([seg.speed.to_bits(), seg.turn.to_bits(), seg.turn_s.to_bits(), seg.dur.to_bits()]);
        }
    }
    push("steer.plan", h_plan, s_plan);

    use living_rules::det::Det;
    // 4. steer::flee_way
    let mut h_flee = 0xcbf2_9ce4_8422_2325u64;
    let mut s_flee = Vec::new();
    for i in 0..48u32 {
        let f = i as f32;
        let p = (6.5 + (i % 6) as f32 * 1.4, 6.5 + (i / 6) as f32 * 2.1);
        let threat = (p.0 + 3.5 * (f * 0.37).d_cos(), p.1 + 3.5 * (f * 0.37).d_sin());
        let out = steer::flee_way(&map, p, threat, -2.5 + f * 0.11, 8.0, 10.0, 0.35);
        let bits = out.map_or(0xFFFF_FFFF, f32::to_bits);
        fnv_u32(&mut h_flee, bits);
        if i < 12 {
            s_flee.push(bits);
        }
    }
    push("steer.flee_way", h_flee, s_flee);

    // 5. steer::apart_way + orbit_way + band_way
    let mut h_aux = 0xcbf2_9ce4_8422_2325u64;
    let mut s_aux = Vec::new();
    for i in 0..100u32 {
        let f = i as f32;
        let me = (10.0 + f * 0.07, 12.0 - f * 0.05);
        let at = (14.3, 15.1);
        let mates = [(me.0 + 0.7, me.1 - 0.5), (me.0 - 0.4, me.1 + 0.9)];
        let push_v = steer::apart_push(me, &mates, 1.5);
        let aw = steer::apart_way(me, at, Some(-1.2 + f * 0.03), push_v).map_or(0xFFFF_FFFF, f32::to_bits);
        let ow = steer::orbit_way(me, at, 3.0, if i % 2 == 0 { 1.0 } else { -1.0 }).to_bits();
        let bw = steer::band_way(me, at, 2.0, 5.0, (i % 3) as i8 - 1).map_or(0xFFFF_FFFF, |(w, _)| w.to_bits());
        fnv_f32(&mut h_aux, push_v.0);
        fnv_f32(&mut h_aux, push_v.1);
        fnv_u32(&mut h_aux, aw);
        fnv_u32(&mut h_aux, ow);
        fnv_u32(&mut h_aux, bw);
        if i < 6 {
            s_aux.extend([push_v.0.to_bits(), aw, ow, bw]);
        }
    }
    push("steer.aux", h_aux, s_aux);

    // 6. sight::off_facing + compass8
    let mut h_bear = 0xcbf2_9ce4_8422_2325u64;
    let mut s_bear = Vec::new();
    for i in 0..200u32 {
        let f = i as f32;
        let eye = (10.2 + f * 0.04, 11.7 - f * 0.03);
        let at = (16.5 - f * 0.02, 13.1 + f * 0.05);
        let heading = -3.05 + f * 0.031;
        let off = sight::off_facing(eye, heading, at);
        let comp = sight::compass8(eye, at) as u32;
        fnv_f32(&mut h_bear, off);
        fnv_u32(&mut h_bear, comp);
        if i < 12 {
            s_bear.extend([off.to_bits(), comp]);
        }
    }
    push("sight.bearing", h_bear, s_bear);

    // 7. sight::heard_point
    let mut h_heard = 0xcbf2_9ce4_8422_2325u64;
    let mut s_heard = Vec::new();
    for i in 0..200u32 {
        let f = i as f32;
        let from = (8.3 + f * 0.03, 9.1 + f * 0.02);
        let to = (from.0 + (f * 0.23).d_cos() * (1.0 + (i % 17) as f32 * 0.7), from.1 + (f * 0.23).d_sin() * (1.0 + (i % 17) as f32 * 0.7));
        let hp = sight::heard_point(from, to, 3.0, 8.0, 14.0);
        fnv_f32(&mut h_heard, hp.0);
        fnv_f32(&mut h_heard, hp.1);
        if i < 6 {
            s_heard.extend([hp.0.to_bits(), hp.1.to_bits()]);
        }
    }
    push("sight.heard_point", h_heard, s_heard);

    // 8. sight::sees + reach
    let mut h_sees = 0xcbf2_9ce4_8422_2325u64;
    let mut s_sees = Vec::new();
    let senses = Senses {
        sight: 14.0,
        hearing: 12.0,
        field: Some(Field { focal_deg: 60.0, side_deg: 110.0, side_share: 0.6, near_m: 3.0, margin_deg: 5.0 }),
        gaze: None,
    };
    for i in 0..200u32 {
        let f = i as f32;
        let eye = (12.5, 12.5);
        let heading = -3.1 + f * 0.0314;
        let ang = -3.0 + f * 0.047;
        let dist = 1.5 + (i % 19) as f32 * 0.75;
        let at = (eye.0 + dist * ang.d_cos(), eye.1 + dist * ang.d_sin());
        let kept = (i % 3 == 0).then_some(1.5);
        let off = sight::off_facing(eye, heading, at);
        let r = sight::reach(&senses, off, if i % 5 == 0 { 8.0 } else { 0.0 }, kept);
        let vis = sight::sees(&map, eye, heading, at, dist, &senses, 0.0, kept) as u32;
        fnv_f32(&mut h_sees, r);
        fnv_u32(&mut h_sees, vis);
        if i < 8 {
            s_sees.extend([r.to_bits(), vis]);
        }
    }
    push("sight.sees", h_sees, s_sees);

    let steer_all = [h_arc, h_pose, h_plan, h_flee, h_aux].into_iter().fold(0u64, |a, x| a.rotate_left(7) ^ x);
    let sight_all = [h_bear, h_heard, h_sees].into_iter().fold(0u64, |a, x| a.rotate_left(7) ^ x);
    FloatProbeReport {
        steer_hash: format!("{steer_all:016x}"),
        sight_hash: format!("{sight_all:016x}"),
        ops,
        samples,
    }
}

/// Admin diagnostic reducer: run [`run_float_probe`] inside the WASM module and log its JSON report.
#[spacetimedb::reducer]
pub fn det_float_probe(ctx: &ReducerContext) -> Result<(), String> {
    let w = crate::common::world(ctx);
    if ctx.sender() != w.admin {
        return Err("admin only".into());
    }
    let report = run_float_probe();
    log::info!("det float_probe {}", serde_json::to_string(&report).unwrap_or_default());
    Ok(())
}
