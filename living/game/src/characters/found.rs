//! Opt-in play-build switch (`LIVING_GAME_FOUND=<spec>`) that draws selected characters from the
//! char-found generator's packed mixes (`lookdev/found/<mix>.glb`), leaving `live::recipe_for`
//! and `looks.rs` untouched so stranger labels, `sex_seen`, chips and perception stay honest.
//!
//! Off by default (when `LIVING_GAME_FOUND` is unset or empty). Presentation only.
//!
//! Grammar (comma-separated):
//! - `me=<mix>` — the player's own character
//! - `residents=<n>` — the first `n` perceived residents in ascending entity-id order (stable for
//!   the session once chosen; each resident gets the mix matching its look type or life stage)
//! - `<entity id>=<mix>` — an explicit character id
//!
//! Valid mixes: `base`, `woman`, `man`, `elder`, `child`. Malformed entries or missing files warn
//! once and fall back to the normal recipe.

use super::{Colors, Proportions, Recipe};
use crate::lookdev::asset_root;
use bevy::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Mutex, OnceLock};

/// Where packed char-found mixes live under the asset folder (`<mix>.glb` + `<mix>.face.png`).
pub const DIR: &str = "lookdev/found";

/// The five char-found generator presets (`living/tools/blender/found/body.py`).
pub const MIXES: [&str; 5] = ["base", "woman", "man", "elder", "child"];

/// Authored height (m) of each char-found preset (`body.py` `PRESETS`).
pub fn mix_height(mix: &str) -> f32 {
    match mix {
        "base" => 1.80,
        "woman" => 1.67,
        "man" => 1.86,
        "elder" => 1.70,
        "child" => 1.20,
        _ => 1.75,
    }
}

/// Match a mix name to its canonical static slice, or `None` if unknown.
pub fn valid_mix(name: &str) -> Option<&'static str> {
    MIXES.iter().copied().find(|&m| m == name)
}

/// Asset-relative GLB path for a mix (`lookdev/found/<mix>.glb`).
pub fn file_for(mix: &str) -> String {
    format!("{DIR}/{mix}.glb")
}

/// Parsed `LIVING_GAME_FOUND` specification.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spec {
    /// Explicit mix for the player's own character (`me=<mix>`).
    pub me: Option<&'static str>,
    /// Number of residents to draw as found mixes (`residents=<n>`).
    pub residents: usize,
    /// Explicit `<entity id>=<mix>` overrides.
    pub ids: BTreeMap<u32, &'static str>,
}

impl Spec {
    /// Parse a `LIVING_GAME_FOUND` string, returning the valid entries and any diagnostic warnings
    /// for malformed tokens.
    pub fn parse(raw: &str) -> (Self, Vec<String>) {
        let mut spec = Self::default();
        let mut warnings = Vec::new();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return (spec, warnings);
        }
        for part in trimmed.split(',') {
            let tok = part.trim();
            if tok.is_empty() {
                warnings.push("found: empty entry in LIVING_GAME_FOUND; ignoring".to_string());
                continue;
            }
            let Some((k, v)) = tok.split_once('=') else {
                warnings.push(format!("found: malformed entry {tok:?} in LIVING_GAME_FOUND (expected key=value); ignoring"));
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "me" => match valid_mix(v) {
                    Some(m) => spec.me = Some(m),
                    None => warnings.push(format!("found: unknown mix {v:?} for me in LIVING_GAME_FOUND (expected one of: {}); ignoring", MIXES.join(", "))),
                },
                "residents" => match v.parse::<usize>() {
                    Ok(n) => spec.residents = n,
                    Err(_) => warnings.push(format!("found: invalid resident count {v:?} in LIVING_GAME_FOUND; ignoring")),
                },
                _ => match k.parse::<u32>() {
                    Ok(id) => match valid_mix(v) {
                        Some(m) => {
                            spec.ids.insert(id, m);
                        }
                        None => warnings.push(format!("found: unknown mix {v:?} for #{id} in LIVING_GAME_FOUND (expected one of: {}); ignoring", MIXES.join(", "))),
                    },
                    Err(_) => warnings.push(format!("found: unknown key {k:?} in LIVING_GAME_FOUND (expected me, residents, or an entity id); ignoring")),
                },
            }
        }
        (spec, warnings)
    }

    /// Whether any character can be matched by this specification.
    pub fn is_active(&self) -> bool {
        self.me.is_some() || self.residents > 0 || !self.ids.is_empty()
    }
}

/// The active `LIVING_GAME_FOUND` specification, read once from the environment (`None` when unset
/// or inactive).
pub fn spec() -> Option<&'static Spec> {
    static SPEC: OnceLock<Option<Spec>> = OnceLock::new();
    SPEC.get_or_init(|| {
        let raw = std::env::var("LIVING_GAME_FOUND").ok()?;
        let (parsed, warnings) = Spec::parse(&raw);
        for w in warnings {
            warn_once(w);
        }
        if parsed.is_active() {
            info!("found: LIVING_GAME_FOUND={raw:?} active (me={:?}, residents={}, ids={:?})", parsed.me, parsed.residents, parsed.ids);
            Some(parsed)
        } else {
            None
        }
    })
    .as_ref()
}

/// Pick a char-found mix for a resident matched by `residents=<n>` from its look type (when the
/// look book has one) or its authority life stage.
pub fn mix_for_resident(type_kind: Option<&str>, stage: u8, slot: usize) -> &'static str {
    if let Some(kind) = type_kind {
        if kind.starts_with("child-") {
            return "child";
        }
        if kind.starts_with("elder-") {
            return "elder";
        }
        if kind.contains("-f-") {
            return "woman";
        }
        if kind.contains("-m-") {
            return "man";
        }
    }
    match stage {
        0 | 1 => "child",
        4 => "elder",
        _ => ["man", "woman", "elder", "child", "base"][slot % MIXES.len()],
    }
}

/// Per-session stable resident selection for `residents=<n>`.
#[derive(Default, Debug)]
pub struct Session {
    assigned: BTreeMap<u32, &'static str>,
}

impl Session {
    /// Whether fewer than `spec.residents` residents have been assigned so far.
    pub fn need_more(&self, spec: &Spec) -> bool {
        self.assigned.len() < spec.residents
    }

    /// Assign up to `spec.residents` residents from `candidates` `(id, type_kind, stage)` in
    /// ascending entity-id order, keeping earlier assignments stable across frames.
    pub fn select_residents(&mut self, spec: &Spec, candidates: &[(u32, Option<&str>, u8)]) {
        if self.assigned.len() >= spec.residents {
            return;
        }
        let mut sorted: Vec<(u32, Option<&str>, u8)> = candidates.to_vec();
        sorted.sort_unstable_by_key(|(id, _, _)| *id);
        for (id, type_kind, stage) in sorted {
            if self.assigned.len() >= spec.residents {
                break;
            }
            if spec.ids.contains_key(&id) || self.assigned.contains_key(&id) {
                continue;
            }
            let slot = self.assigned.len();
            let mix = mix_for_resident(type_kind, stage, slot);
            self.assigned.insert(id, mix);
        }
    }

    /// The mix assigned to a resident by `residents=<n>`, if any.
    pub fn assigned_mix(&self, id: u32) -> Option<&'static str> {
        self.assigned.get(&id).copied()
    }
}

fn found_recipe(mix: &'static str, height: f32) -> Recipe {
    Recipe {
        name: format!("found:{mix}"),
        base: file_for(mix),
        height,
        proportions: Proportions::default(),
        colors: Colors::default(),
        outfit: BTreeMap::new(),
        identity: BTreeMap::new(),
        person: None,
    }
}

/// Compute the overridden spawn recipe for character `id` under `spec` and `session`, or `None`
/// to keep the normal recipe (unmatched, or missing GLB on disk).
pub fn override_recipe(
    spec: &Spec,
    session: &Session,
    id: u32,
    mine: bool,
    recipe: &Recipe,
    exists: impl Fn(&str) -> bool,
    mut warn: impl FnMut(String),
) -> Option<Recipe> {
    let (mix, keep_line_height) = if mine {
        let mix = spec.me.or_else(|| spec.ids.get(&id).copied())?;
        (mix, false)
    } else if let Some(&mix) = spec.ids.get(&id) {
        (mix, false)
    } else if let Some(mix) = session.assigned_mix(id) {
        (mix, true)
    } else {
        return None;
    };
    let path = file_for(mix);
    if !exists(&path) {
        warn(format!("found: {path} is not on disk; #{id} falls back to normal recipe"));
        return None;
    }
    let height = if keep_line_height && recipe.height > 0.0 { recipe.height } else { mix_height(mix) };
    Some(found_recipe(mix, height))
}

fn file_exists(file: &str) -> bool {
    std::path::Path::new(&asset_root()).join(file).exists()
}

fn warn_once(msg: String) {
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    if SEEN.get_or_init(Default::default).lock().unwrap().insert(msg.clone()) {
        warn!("{msg}");
    }
}

/// Runtime entry point at spawn and look redraw: returns the swapped char-found recipe when
/// `LIVING_GAME_FOUND` matches `id` and its GLB exists on disk, else `None`.
pub fn apply(session: &Session, id: u32, mine: bool, recipe: &Recipe) -> Option<Recipe> {
    let spec = spec()?;
    override_recipe(spec, session, id, mine, recipe, file_exists, warn_once)
}

/// Found recipes to prewarm under the loading cover for `spec`, filtered to files present on disk.
pub fn prewarm_recipes_with(spec: &Spec, exists: impl Fn(&str) -> bool) -> Vec<Recipe> {
    let mut mixes: BTreeSet<&'static str> = BTreeSet::new();
    if let Some(m) = spec.me {
        mixes.insert(m);
    }
    for &m in spec.ids.values() {
        mixes.insert(m);
    }
    if spec.residents > 0 {
        for &m in &MIXES {
            mixes.insert(m);
        }
    }
    mixes
        .into_iter()
        .filter(|m| exists(&file_for(m)))
        .map(|m| found_recipe(m, mix_height(m)))
        .collect()
}

/// Runtime entry point for `loading::prewarm`: empty when `LIVING_GAME_FOUND` is unset.
pub fn prewarm_recipes() -> Vec<Recipe> {
    match spec() {
        Some(s) => prewarm_recipes_with(s, file_exists),
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_recipe(height: f32) -> Recipe {
        Recipe {
            name: "lk_test".into(),
            base: "lookdev/vroid-Sendagaya_Shino.glb".into(),
            height,
            proportions: Proportions { build: 1.15, ..Proportions::default() },
            colors: Colors { hair: Some("#222222".into()), ..Colors::default() },
            outfit: BTreeMap::from([("head".into(), "cap".into())]),
            identity: BTreeMap::from([("jaw_width".into(), 0.4)]),
            person: None,
        }
    }

    #[test]
    fn parse_valid_specs_and_whitespace() {
        let (empty, w) = Spec::parse("");
        assert!(!empty.is_active());
        assert!(w.is_empty());

        let (s, w) = Spec::parse(" me = woman , residents = 3 , 42 = elder , 7 = child ");
        assert!(w.is_empty(), "unexpected warnings: {w:?}");
        assert_eq!(s.me, Some("woman"));
        assert_eq!(s.residents, 3);
        assert_eq!(s.ids.get(&42), Some(&"elder"));
        assert_eq!(s.ids.get(&7), Some(&"child"));
        assert_eq!(s.ids.len(), 2);
        assert!(s.is_active());

        // All five mixes are accepted.
        for mix in MIXES {
            let (one, w) = Spec::parse(&format!("me={mix}"));
            assert!(w.is_empty());
            assert_eq!(one.me, Some(mix));
        }
    }

    #[test]
    fn parse_malformed_entries_warns_and_keeps_valid_ones() {
        let (s, w) = Spec::parse("bogus,me=goblin,residents=-2,12=dragon,foo=man,,me=man,9=base");
        assert_eq!(w.len(), 6, "warnings: {w:?}");
        assert_eq!(s.me, Some("man"));
        assert_eq!(s.residents, 0);
        assert_eq!(s.ids.get(&9), Some(&"base"));
        assert_eq!(s.ids.len(), 1);

        let (bad, w) = Spec::parse("totally_broken");
        assert!(!bad.is_active());
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn residents_selects_in_stable_ascending_id_order() {
        let (spec, _) = Spec::parse("me=woman,residents=3,5=elder");
        let mut session = Session::default();
        // Unsorted candidates; #5 is already explicit so it doesn't consume a resident slot.
        session.select_residents(
            &spec,
            &[
                (20, Some("adult-m-a"), 3),
                (5, Some("elder-f-a"), 4),
                (12, Some("child-u-b"), 1),
                (18, Some("elder-m-c"), 4),
                (14, Some("adult-f-a"), 3),
            ],
        );
        assert!(!session.need_more(&spec));
        assert_eq!(session.assigned_mix(12), Some("child"));
        assert_eq!(session.assigned_mix(14), Some("woman"));
        assert_eq!(session.assigned_mix(18), Some("elder"));
        assert_eq!(session.assigned_mix(20), None);
        assert_eq!(session.assigned_mix(5), None);

        // A lower id arriving later does not displace already chosen residents.
        session.select_residents(&spec, &[(1, Some("adult-m-b"), 3)]);
        assert_eq!(session.assigned_mix(1), None);
        assert_eq!(session.assigned_mix(12), Some("child"));
    }

    #[test]
    fn override_swaps_recipe_with_default_proportions_and_colors() {
        let (spec, _) = Spec::parse("me=woman,residents=2,99=man");
        let mut session = Session::default();
        session.select_residents(&spec, &[(10, Some("elder-m-a"), 4), (11, None, 3)]);

        let normal = dummy_recipe(1.63);
        let mut warns = Vec::new();

        // Player uses me=woman with mix height, default proportions/colors, person=None.
        let r_me = override_recipe(&spec, &session, 1, true, &normal, |_| true, |w| warns.push(w)).unwrap();
        assert_eq!(r_me.base, "lookdev/found/woman.glb");
        assert_eq!(r_me.height, mix_height("woman"));
        assert_eq!(r_me.proportions, Proportions::default());
        assert_eq!(r_me.colors, Colors::default());
        assert!(r_me.outfit.is_empty());
        assert!(r_me.identity.is_empty());
        assert!(r_me.person.is_none());

        // Matched resident keeps the line's height (1.63 m).
        let r_res = override_recipe(&spec, &session, 10, false, &normal, |_| true, |w| warns.push(w)).unwrap();
        assert_eq!(r_res.base, "lookdev/found/elder.glb");
        assert_eq!(r_res.height, 1.63);

        // Explicit entity id override uses mix height.
        let r_id = override_recipe(&spec, &session, 99, false, &normal, |_| true, |w| warns.push(w)).unwrap();
        assert_eq!(r_id.base, "lookdev/found/man.glb");
        assert_eq!(r_id.height, mix_height("man"));

        // Unmatched resident stays None.
        assert!(override_recipe(&spec, &session, 50, false, &normal, |_| true, |w| warns.push(w)).is_none());
        assert!(warns.is_empty());
    }

    #[test]
    fn missing_file_warns_and_falls_back_to_normal_recipe() {
        let (spec, _) = Spec::parse("me=woman");
        let session = Session::default();
        let normal = dummy_recipe(1.70);
        let mut warns = Vec::new();
        let out = override_recipe(&spec, &session, 1, true, &normal, |_| false, |w| warns.push(w));
        assert!(out.is_none());
        assert_eq!(warns.len(), 1);
        assert!(warns[0].contains("lookdev/found/woman.glb"), "{}", warns[0]);
    }

    #[test]
    fn prewarm_recipes_lists_only_existing_referenced_mixes() {
        let (spec, _) = Spec::parse("me=woman,7=child");
        let got = prewarm_recipes_with(&spec, |p| p.ends_with("woman.glb"));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].base, "lookdev/found/woman.glb");

        let (res_spec, _) = Spec::parse("residents=2");
        let all = prewarm_recipes_with(&res_spec, |_| true);
        assert_eq!(all.len(), MIXES.len());
    }
}
