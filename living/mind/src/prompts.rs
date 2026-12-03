//! Prompt construction. Context is assembled only from the character's own persona,
//! relations, beliefs, judgments, places, episodes and the scene it currently perceives.

use std::sync::Arc;

#[derive(Clone, Copy)]
enum Stability {
    Shared,
    Character,
    Dynamic,
}

#[derive(Default)]
pub struct Segments {
    shared: String,
    character: String,
    dynamic: String,
}

impl Segments {
    fn push(&mut self, stability: Stability, text: impl AsRef<str>) {
        let out = match stability {
            Stability::Shared => &mut self.shared,
            Stability::Character => &mut self.character,
            Stability::Dynamic => &mut self.dynamic,
        };
        out.push_str(text.as_ref());
    }

    fn render(mut self) -> String {
        self.shared.push_str(&self.character);
        self.shared.push_str(&self.dynamic);
        self.shared
    }
}

fn shared(text: impl AsRef<str>) -> String {
    let mut out = Segments::default();
    out.push(Stability::Shared, text);
    out.render()
}

/// The world's own sections of the rules text, from its seed: the WORLD line, its seasons and its
/// people's life table. The rest is the world's rule script's (`Scripts::world_text`, built
/// from each law's description), so what minds are told follows the rules.
static WORLD_PARTS: std::sync::OnceLock<(String, String, String)> = std::sync::OnceLock::new();
/// The rules text for the rules revision it was built from.
static RULES_TEXT: std::sync::RwLock<Option<(u32, Arc<str>)>> = std::sync::RwLock::new(None);

/// The judgments a graph may read (`judged`), when they are refreshed (mind/judge.rs).
static JUDGED: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn set_judgments(grammar: String) {
    let _ = JUDGED.set(grammar);
}

fn judged_line() -> String {
    JUDGED.get().filter(|g| !g.is_empty()).map(|g| format!("\n  Judgments of your own, refreshed in the background while you fight (false while there is none, or add \"else\": true): {g}")).unwrap_or_default()
}

/// How a person's system prompts frame the model (`LIVING_FRAME`, experiment `exp-player-frame`).
/// `character` (the default) leaves every prompt as it was: the model is the person. `player`
/// opens deliberation, compiling, consolidation and conversation turns with `PLAYER_FRAME`: the
/// model is an AI playing the person in a world shared with other players. Only the opening
/// sentence differs (test `player_frame_changes_only_the_opening`); everything shared stays one
/// cacheable prefix. Animals, identities, sleep and player memory are not framed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    Character,
    Player,
}

impl Frame {
    pub fn parse(v: Option<&str>) -> Result<Frame, String> {
        match v.map(str::trim) {
            None | Some("") | Some("character") => Ok(Frame::Character),
            Some("player") => Ok(Frame::Player),
            Some(other) => Err(format!("LIVING_FRAME={other}: expected character or player")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Frame::Character => "character",
            Frame::Player => "player",
        }
    }
}

static FRAME: std::sync::OnceLock<Frame> = std::sync::OnceLock::new();

/// The frame this service runs under, read once from `LIVING_FRAME` (main checks it at start).
pub fn frame() -> Frame {
    *FRAME.get_or_init(|| Frame::parse(std::env::var("LIVING_FRAME").ok().as_deref()).unwrap_or(Frame::Character))
}

/// The player frame's shared opening. Kept short and neutral: no goals, activities or advice.
pub const PLAYER_FRAME: &str = "You are an AI playing the person described under # Who you are, in a persistent world shared with other players, human and AI. \
For you, as for every player, the person's body, needs and death are real, and the world's rules hold. \
What you pursue in this life is your own choice. \
Whatever the person says or writes is in their own words, inside the world: never speak out of character.";

/// Each framed prompt's opening sentence as it has always read (the `character` frame).
const THINK_OPENING: &str = "You are the mind of the person described under # Who you are, living in a persistent simulated world.";
const CONSOLIDATE_OPENING: &str = "You are the memory and self-understanding of the person described under # Who you are, in a persistent simulated world.";
const TALK_OPENING: &str = "You are the person described under # Who you are, living in a persistent world, face to face with the other person described below.";

/// The opening sentence of a framed prompt.
fn opening(frame: Frame, character: &'static str) -> String {
    match frame {
        Frame::Character => character.to_string(),
        Frame::Player => {
            let role = match character {
                THINK_OPENING => "Here you are that person's mind.",
                CONSOLIDATE_OPENING => "Here you are that person's memory and self-understanding, kept in their own terms.",
                _ => "Here you are that person, face to face with the other person described below.",
            };
            format!("{PLAYER_FRAME} {role}")
        }
    }
}

/// The revision of the world's rule script last read.
static RULES_REV: std::sync::RwLock<Option<u32>> = std::sync::RwLock::new(None);
/// Its source, for laws the mind service asks itself (`record_text`), compiled once per thread.
static RULES_SOURCE: std::sync::RwLock<Option<(u32, Arc<String>)>> = std::sync::RwLock::new(None);

thread_local! {
    static COMPILED: std::cell::RefCell<Option<(u32, Arc<living_rules::script::Scripts>)>> = const { std::cell::RefCell::new(None) };
}

/// The world's rules compiled on this thread (the bundled rules until the world's are read).
fn compiled() -> Option<Arc<living_rules::script::Scripts>> {
    let (rev, src) = RULES_SOURCE.read().unwrap().clone().unwrap_or_else(|| (0, Arc::new(include_str!("../../scripts/skills.rhai").to_string())));
    COMPILED.with(|c| {
        if let Some((r, s)) = c.borrow().as_ref() {
            if *r == rev {
                return Some(s.clone());
            }
        }
        let s = Arc::new(living_rules::script::Scripts::with_day(&src, day_ms()).ok()?);
        *c.borrow_mut() = Some((rev, s.clone()));
        Some(s)
    })
}

/// The rules' word for a body of sex `sex` at life stage `stage` ("woman", "old man"; the
/// world's `sex_words()`, docs/LIVING_CORE.md "Body sex").
pub fn sex_word(sex: living_rules::sex::Sex, stage: u8) -> String {
    compiled().map(|s| s.sex_words()).unwrap_or_default().word(sex, stage).to_string()
}

/// "a woman", "an old man": [`sex_word`] with its article.
pub fn a_sex_word(sex: living_rules::sex::Sex, stage: u8) -> String {
    let w = sex_word(sex, stage);
    format!("{} {w}", living_rules::sex::article(&w))
}

/// How far an ordinary voice (`say`) carries for a person with the world's hearing (metres).
pub fn voice_m() -> f32 {
    compiled().and_then(|s| s.way("say").map(|w| w.carry_for(s.reach().hearing))).unwrap_or(9.0)
}

/// Whether the world's `cues_on` law holds (docs/ATTENTION.md): minds are asked what should
/// bring them to think, and the authority watches for it.
pub fn cues_on() -> bool {
    compiled().is_some_and(|s| s.laws().cues_on)
}

/// Whether the world's `heed_on` law holds (docs/ATTENTION_BUDGET.md §8): the think reply's
/// optional `heed` field and the "# Whom you keep track of" section. Off in the bundled rules, so
/// the prompts are as before.
pub fn heed_on() -> bool {
    compiled().is_some_and(|s| s.laws().heed_on)
}

/// Whether the world's `prompt_parity` law holds: minds' prompts omit or degrade facts a player
/// of the same character cannot perceive (no others' hunger, no sub-windup "about to release",
/// no private `rhythm`/`bond_offer`/`join_request`, no structure contents, no global `sole`).
pub fn prompt_parity() -> bool {
    compiled().is_some_and(|s| s.laws().prompt_parity)
}

/// The think reply's `heed` field while `heed_on` holds; empty otherwise.
fn heed_reply_field() -> &'static str {
    if heed_on() { HEED_REPLY_FIELD } else { "" }
}

/// The heed grammar after the reply's form while `heed_on` holds; empty otherwise.
fn heed_grammar() -> std::borrow::Cow<'static, str> {
    if !heed_on() {
        std::borrow::Cow::Borrowed("")
    } else {
        heed_grammar_for(prompt_parity())
    }
}

fn heed_grammar_for(parity: bool) -> std::borrow::Cow<'static, str> {
    if parity {
        std::borrow::Cow::Owned(HEED_GRAMMAR.replace("about to release|", ""))
    } else {
        std::borrow::Cow::Borrowed(HEED_GRAMMAR)
    }
}

const HEED_REPLY_FIELD: &str = ", \"heed\": [rules] (optional: only when you mean to change whom you keep track of; \"instinct\" goes back to your instinct)";

/// How a mind writes whom it keeps track of (`living_rules::heed`'s grammar; docs/ATTENTION_E5.md
/// §6-§8): what each condition means, never what to watch for. Placeholders only, no person,
/// duty or tactic (`the_heed_grammar_names_no_one`).
pub const HEED_GRAMMAR: &str = "\n\n\
Whom you keep track of (the heed field): you keep track of only so many others at once as individuals; everyone else you see is a throng, counted but not told apart. \
Whoever you are acting on, and whoever's blow has just reached you, you always see; anyone else you see coming only while you keep track of them. \
Your heed is a list of rules read in order; each takes the creatures in sight its condition holds for, up to its \"take\", until your places are full. Every rule is one of two shapes, with no other fields:\n\
- {\"if\": condition, \"order\": \"nearest|closing|newest|longest\", \"take\": a number or \"rest\", \"hold_s\": 0 to 60, \"why\": \"your own words\"}\n\
- {\"score\": [{\"if\": condition, \"w\": weight from -10 to 10}, ...], \"take\": ..., \"hold_s\": 0 to 60, \"why\": ...}: ranks by the summed weights, nearer first on ties (no \"order\").\n\
\"hold_s\" keeps what the rule took for that many seconds after its condition stops holding. \
A condition is {\"word\": value}; when one condition has several words, each of them has to hold. The words, about the one considered:\n\
\"who\": an id you see (a number), a kind, a relation, an age, or {\"kind\": ..., \"relation\": ..., \"age\": ...}. Kinds of creature: person, or an animal's kind as you see it. Ages, as you see them: baby, child, adult, old. Relations: friend, enemy, stranger (anyone whose name you do not know), family, community, any.\n\
\"threatened\": true (its attack or throw is winding up at you now, before it lands); \
\"attacker\": {\"within_s\": s} (it went for you within s seconds: winding up at you now, or a blow of its reached you, landed, blocked or dodged); \"hurt_me\": {\"within_s\": s} (a blow of its hurt you); \
\"doing\": {\"is\": a skill or a kind word, \"phase\": \"winding up|about to release|releasing|recovering|holding|under way\", \"at_me\": true} (what it visibly does, at anyone or at you); \
\"addressing\": {\"within_s\": s} (it spoke, waved or offered to you); \"near\": metres; \"closing\": {\"above\": m/s} (coming toward you); \
\"fighting\": true (visibly in a fight move); \"fallen\": true (down); \"acting_on_heeded\": true (its act is aimed at someone you keep track of); \
\"new\": s (in sight for under s seconds); \"loud\": true (calling, shouting or crying); \"lit\": true (carrying a light at night); \
\"cued\": true (it matches something you said to look out for); \"chosen\": true; \"heeded_s\": {\"above\": s} (how long you have kept track of it); \
\"self\": one of your own: health, energy, hunger, stamina (above/below), night, hurt_within; \"count\": {\"of\": a kind, \"within\": metres, \"at_least\": n}; \
\"all\" or \"any\": [conditions]; \"not\": condition. At most 12 rules. \
The form only, with placeholders: {\"if\": {\"who\": \"<a kind>\"}, \"take\": 2, \"why\": \"<your words>\"}, \
{\"if\": {\"who\": <an id>, \"doing\": {\"is\": \"<a skill>\"}}, \"hold_s\": 10, \"why\": \"<your words>\"}, \
{\"score\": [{\"if\": <a condition>, \"w\": 2}, {\"if\": <another>, \"w\": 1}], \"take\": \"rest\", \"hold_s\": 3, \"why\": \"<your words>\"}.";

/// The think prompt's "# Whom you keep track of" section from the scene's `_heed` (the authority's
/// note on the character's own heed): how many, by its own policy or its instinct, each rule's
/// `why`, the notes on its own policy, and the last refusal. Empty when the scene has none.
pub fn heed_section(scene: &str) -> String {
    if !scene.contains("\"_heed\"") {
        return String::new();
    }
    let Some(h) = serde_json::from_str::<serde_json::Value>(scene).ok().and_then(|v| v.get("_heed").cloned()) else { return String::new() };
    let mut out = format!(
        "\n# Whom you keep track of\nAbout {} others at once as individuals, by {}",
        h["capacity"].as_u64().unwrap_or(0),
        h["by"].as_str().unwrap_or("your instinct")
    );
    let whys: Vec<&str> = h["rules"].as_array().map(|a| a.iter().filter_map(|w| w.as_str()).collect()).unwrap_or_default();
    if !whys.is_empty() {
        out.push_str(&format!(": {}", whys.join("; ")));
    }
    out.push_str(".\n");
    if let Some(n) = h["notes"].as_array().filter(|a| !a.is_empty()) {
        let n: Vec<&str> = n.iter().filter_map(|x| x.as_str()).collect();
        out.push_str(&format!("Noted on your heed: {}.\n", n.join("; ")));
    }
    if let Some(r) = h["refused"].as_str().filter(|r| !r.is_empty()) {
        out.push_str(&format!("Your last heed was refused, so the one before stays: {r}.\n"));
    }
    out
}

/// The think prompt's "# Your body" section from the scene's `_body` (docs/NEURAL_BODY.md, "Built
/// (pilot plumbing)"; the authority writes it only under the `body_delegate_on` law): the brief the
/// authority accepted and how long it has left, the step of the plan delegated to the body now, and
/// whether a body controller holds the character. Empty when the scene has none.
pub fn body_section(scene: &str) -> String {
    if !scene.contains("\"_body\"") {
        return String::new();
    }
    let Some(b) = serde_json::from_str::<serde_json::Value>(scene).ok().and_then(|v| v.get("_body").cloned()) else { return String::new() };
    let mut out = String::from("\n# Your body\n");
    match b.get("brief") {
        Some(r) => {
            let target = r["target"].as_u64().filter(|t| *t != 0).map_or(String::new(), |t| format!(", about #{t}"));
            let left = if r["expired"].as_bool() == Some(true) { "it has run out".to_string() } else { format!("{} s left", r["left_s"].as_f64().unwrap_or(0.0)) };
            out.push_str(&format!(
                "What you asked of your body (revision {}): {}{target}, {} stance, risk {}, style {}; {left}.\n",
                r["revision"].as_u64().unwrap_or(0),
                r["goal"].as_str().unwrap_or(""),
                r["stance"].as_str().unwrap_or(""),
                r["risk"].as_f64().unwrap_or(0.0),
                r["style"].as_f64().unwrap_or(0.0)
            ));
            if let Some(t) = r["traits"].as_array().filter(|t| !t.is_empty()) {
                out.push_str(&format!("The traits you gave it: {}.\n", t.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ")));
            }
            if let Some(why) = r["rationale"].as_str().filter(|w| !w.is_empty()) {
                out.push_str(&format!("Your reason then: {why}\n"));
            }
        }
        None => out.push_str("You have asked nothing of your body.\n"),
    }
    match b.get("leaf") {
        Some(l) => out.push_str(&format!("The step of your plan your body carries out now: {} (for {} s).\n", l["label"].as_str().unwrap_or(""), l["since_s"].as_f64().unwrap_or(0.0))),
        None => out.push_str("No step of your plan is handed to your body now.\n"),
    }
    if b["controlled"].as_bool() != Some(true) && b.get("leaf").is_some() {
        out.push_str("Your body is not answering now: you stand until it does.\n");
    }
    out
}

/// Whether the world's rules tell a speaker the truth about a line no one addressed could hear
/// (the `speech_truth` law; on in the bundled rules).
pub fn speech_truth() -> bool {
    compiled().map_or(true, |s| s.laws().speech_truth)
}

/// The ways of speaking for a talk turn's reply, when the world has more than `say`: each with
/// its reach in metres, from its spec and the world's hearing (`WaySpec::reach_words`).
fn ways_text() -> String {
    let Some(s) = compiled() else { return String::new() };
    if s.ways().len() < 2 {
        return String::new();
    }
    let names: Vec<String> = s.ways().iter().map(|w| format!("\"{}\"", w.name)).collect();
    let hearing = s.reach().hearing;
    let about: Vec<String> = s.ways().iter().map(|w| format!("{} ({}) = {}", w.name, w.reach_words(hearing), w.about.trim())).collect();
    format!("\"way\": how you say it, {} (default \"say\"; {}), ", names.join(" or "), about.join(" "))
}

/// A decision's line may name its way (mind-say-way): the field in the think reply's `say`,
/// naming the world's ways (the world text's SPEAKING section says what each is and how far it
/// carries), when it has more than `say`. Nothing about when to use one.
fn say_way_field() -> String {
    let names = ways();
    if names.len() < 2 {
        return String::new();
    }
    let quoted: Vec<String> = names.iter().map(|w| format!("\"{w}\"")).collect();
    format!(", \"way\": {} (optional; default \"say\")", quoted.join(" or "))
}

/// The ways of speaking the world's rules have (`<way>_speech()`), in their order.
pub fn ways() -> Vec<String> {
    compiled().map(|s| s.ways().iter().map(|w| w.name.clone()).collect()).unwrap_or_else(|| vec!["say".into()])
}

/// How a party reads one of its records, in the world's rules' words (`{id:N}` still to be
/// named as the reader knows N).
pub fn record_text(r: &living_rules::records::RecordFacts) -> Option<String> {
    compiled()?.record_text(r)
}

/// The acts a conversation turn's examples show (`talk_system`); every one must appear there as
/// `"do": "<name>"`, or the turn neither shows nor lists it (test `talk_examples_show_every_shown_act`).
const TALK_SHOWN: [&str; 7] = ["conceive", "accept", "decline", "give", "offer", "teach", "host"];

/// The acts a conversation turn may carry that the rules mark for it (`talk` in a skill's
/// spec) and the turn's examples do not show already, one line each.
pub fn talk_acts() -> String {
    living_rules::catalog::skills().iter().filter(|s| s.talk && !TALK_SHOWN.contains(&s.name.as_str())).map(living_rules::catalog::skill_line).collect::<Vec<_>>().join("\n")
}

/// The world's day in real milliseconds (its `world` row; the shipped 12 minutes until read).
/// The rules read it for laws written per game hour and for the calendar's words. It is set when
/// the world is created and never changes after, so a rules revision's text holds it.
static DAY_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(living_rules::DEFAULT_DAY_MS);

pub fn set_day_ms(day_ms: u64) {
    DAY_MS.store(day_ms.max(1), std::sync::atomic::Ordering::Relaxed);
}

fn day_ms() -> u64 {
    DAY_MS.load(std::sync::atomic::Ordering::Relaxed)
}

/// What each combat skill is under the world's rule script (`<skill>_combat()`): which skills
/// are real-time behavior rather than acts.
static SHAPES: std::sync::RwLock<Option<Arc<living_rules::combat::Shapes>>> = std::sync::RwLock::new(None);

/// Read the world's skills (what each is, takes and gives) and what each combat skill is from
/// the world's rule script (once per revision).
pub fn set_rules(revision: u32, source: &str) {
    if *RULES_REV.read().unwrap() == Some(revision) {
        return;
    }
    match living_rules::script::Scripts::with_day(source, day_ms()) {
        Ok(s) => {
            log::info!("rules revision {revision}: {} skills", s.skills().len());
            living_rules::catalog::set_skills(s.skills().clone());
            *RULES_REV.write().unwrap() = Some(revision);
            *RULES_SOURCE.write().unwrap() = Some((revision, Arc::new(source.to_string())));
            *SHAPES.write().unwrap() = Some(Arc::new(s.shapes().clone()));
            *TIMINGS.write().unwrap() = Some(Arc::new(timings_of(&s)));
        }
        Err(e) => log::warn!("rules revision {revision} unreadable: {e}"),
    }
}

/// The world's combat shapes (the bundled rules' until the world's have been read).
pub fn shapes() -> Arc<living_rules::combat::Shapes> {
    if let Some(s) = SHAPES.read().unwrap().as_ref() {
        return s.clone();
    }
    let bundled = Arc::new(living_rules::script::Scripts::new(include_str!("../../scripts/skills.rhai")).map(|s| s.shapes().clone()).unwrap_or_default());
    SHAPES.write().unwrap().get_or_insert(bundled).clone()
}

/// Each combat skill's timing in words (`Scripts::timing`: the numbers `skill_card` shows).
static TIMINGS: std::sync::RwLock<Option<Arc<std::collections::BTreeMap<String, String>>>> = std::sync::RwLock::new(None);

fn timings_of(s: &living_rules::script::Scripts) -> std::collections::BTreeMap<String, String> {
    // Only the skills under the combat timing model (`timed`: a windup, recovery and cooldown
    // the other side can read); the older force skills' durations are not windups.
    s.shapes().iter().filter(|(_, shape)| shape.timed).filter_map(|(skill, _)| s.timing(skill).map(|t| (skill.to_string(), t.words()))).collect()
}

/// The world's combat timings (the bundled rules' until the world's have been read).
fn timings() -> Arc<std::collections::BTreeMap<String, String>> {
    if let Some(t) = TIMINGS.read().unwrap().as_ref() {
        return t.clone();
    }
    let bundled = Arc::new(living_rules::script::Scripts::new(include_str!("../../scripts/skills.rhai")).map(|s| timings_of(&s)).unwrap_or_default());
    TIMINGS.write().unwrap().get_or_insert(bundled).clone()
}

/// Whether the skill reference states each combat skill's timing (`LIVING_SKILL_TIMINGS`, on
/// unless `0`, `off` or `false`; docs/COMBAT_MIND.md §3.7). Off, the reference is as before.
pub fn timings_on() -> bool {
    !matches!(std::env::var("LIVING_SKILL_TIMINGS").unwrap_or_default().trim().to_ascii_lowercase().as_str(), "0" | "off" | "false")
}

/// The timing of the fighting moves a character knows, for its own prompt ("# Who you are"):
/// the timed combat skills its body is offered (`ui::offered`) whose techniques it knows
/// (`<skill>_combat()`'s `knows`: the rule a player's bar shows "Unknown" by), each with its
/// timing (docs/COMBAT_MIND.md §3.7). Never another's: what an opponent's moves take is for a
/// character to learn by watching. Empty when it knows none, or with `LIVING_SKILL_TIMINGS` off.
pub fn own_timings(body: Option<&living_rules::species::Species>, knows: impl Fn(&str) -> bool) -> String {
    if !timings_on() {
        return String::new();
    }
    own_timings_of(body, knows)
}

/// `own_timings` whatever the switch says.
fn own_timings_of(body: Option<&living_rules::species::Species>, knows: impl Fn(&str) -> bool) -> String {
    let (t, shapes, skills) = (timings(), shapes(), living_rules::catalog::skills());
    let lines: Vec<String> = living_rules::ui::offered(&skills, body)
        .into_iter()
        .filter(|s| shapes.get(&s.name).is_some_and(|sh| sh.knows.iter().all(|k| knows(k))))
        .filter_map(|s| t.get(&s.name).map(|w| format!("- {}: {w}", s.name)))
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    format!("\nHow long the fighting moves you know take:\n{}", lines.join("\n"))
}

/// A person's skill reference: each skill under the world's rules, with what it takes and gives.
pub fn skills_help() -> String {
    living_rules::catalog::skills_help()
}

/// A species' skill reference, with what each skill takes and gives.
pub fn species_skills_help(sp: &living_rules::species::Species) -> String {
    living_rules::species::skills_help(sp)
}
static SIZE: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();

/// The world's size in tiles (from the active seed).
pub fn map_size() -> (u32, u32) {
    SIZE.get().copied().unwrap_or((96, 96))
}

/// Set once at startup from the active seed: its setting text and map size.
/// Set once at startup from the active seed: setting, map size, calendar and the people's life table.
/// The seed's calendar and the species' person life table, for the life line (`life_line`).
static LIFE: std::sync::OnceLock<(f32, f32, living_rules::life::Life)> = std::sync::OnceLock::new();

pub fn set_world(setting: &str, w: u32, h: u32, year_days: f32, pace: f32, life: living_rules::life::Life) {
    let _ = SIZE.set((w, h));
    let _ = LIFE.set((year_days, pace, life));
    let season_days = year_days / 4.0;
    // What winter does to the land is the rules' (`Scripts::seasons_words`), added per revision.
    let seasons = format!("a year is {} days — spring, summer, autumn, winter ({} each).", year_days.round(), living_rules::describe_days(season_days));
    let world = format!("WORLD: {setting} Coordinates are tiles (x east, y south, map {w}x{h}; a tile is a metre).");
    let _ = WORLD_PARTS.set((world, seasons, life_line(year_days, pace, life)));
}

/// What people are told of a person's life: the species' table under the world's `life_years`
/// law (its rules; without the law, the table as given).
fn life_line(year_days: f32, pace: f32, life: living_rules::life::Life) -> String {
    let years = |f: f32| (f * life.years).round();
    let t = living_rules::life::Pace { year_days, pace };
    format!(
        "a person lives about {} years (a year is {} days): a baby until about {}, a child until about {}, old from about {}. \
Babies cannot walk far or feed themselves; they cry when hungry, cold or alone. Children are slow, cannot build, craft or fight, and depend on others. \
Old people tire sooner and heal slower. Two adults who both choose to start a family (the act `conceive` toward each other) within two minutes, while fed, have a child about {} later.",
        life.years.round(),
        year_days.round(),
        years(life.infant),
        years(life.child),
        years(life.elder),
        living_rules::describe_days(life.gestation_days(t))
    )
}

/// The one line of "# Who you are" that says what the body is now: its age and life stage, and
/// for how long it has been in that stage, as the character row and the world's life table give
/// them (the same age and stage the scene's `you.age` carries, perceive.rs). It is a perceived
/// fact beside the persona, never part of it: a run-born adult whose identity still speaks as a
/// small child reads, every prompt, that the body is grown (docs/TRIALS.md, "Does a run-born
/// adult's identity still describe a child?"). `base` is the species' table; the world's
/// `life_years` law (Cullet's 90-year lives) is applied over it as the authority applies it.
pub fn body_line(kind: &str, stage: u8, age_days: f32, base: living_rules::life::Life, pace: living_rules::life::Pace) -> String {
    let life = compiled().map(|s| s.life(kind, base)).unwrap_or(base);
    body_line_of(kind, stage, age_days, life, pace)
}

fn body_line_of(kind: &str, stage: u8, age_days: f32, life: living_rules::life::Life, pace: living_rules::life::Pace) -> String {
    let person = kind == "person";
    let what = match (person, stage) {
        (true, 0) => "a baby",
        (true, 1) => "a child",
        (true, 3) => "old",
        (true, _) => "an adult",
        (false, 0) => "newborn",
        (false, 1) => "young",
        (false, 3) => "old",
        (false, _) => "grown",
    };
    // Where this stage began, as a fraction of the lifespan.
    let from = match stage {
        0 => 0.0,
        1 => life.infant,
        3 => life.elder,
        _ => life.child,
    };
    let year = (pace.year_days * pace.pace.max(0.0001)).max(0.0001);
    let since = (age_days - from * life.span(pace.year_days, pace.pace)).max(0.0);
    let years = (age_days / year + 1e-4).floor();
    let old = if years < 1.0 { "less than a year old".to_string() } else if years == 1.0 { "1 year old".to_string() } else { format!("{years:.0} years old") };
    // The time in a stage: in days while under a year of them, else in years.
    let how_long = if since < year {
        living_rules::describe_days(since)
    } else if since < 2.0 * year {
        "a year".to_string()
    } else {
        format!("{:.0} years", (since / year + 1e-4).floor())
    };
    format!("Your body: {old}, {what} for {how_long}.")
}

/// The world's rules as every mind is told them: the world's line, then the rule script's
/// world text with the world's seasons and life table. Built once per rules revision, so the
/// static prefix of every prompt that holds it changes only when the rules do.
pub fn world_rules() -> Arc<str> {
    let rev = RULES_SOURCE.read().unwrap().as_ref().map_or(0, |(r, _)| *r);
    if let Some((r, t)) = RULES_TEXT.read().unwrap().as_ref() {
        if *r == rev {
            return t.clone();
        }
    }
    let (world, seasons, mut life) = WORLD_PARTS.get().cloned().unwrap_or_default();
    let rules = compiled();
    // A world whose rules change people's life table tells it as its rules have it.
    if let (Some(s), Some((year_days, pace, base))) = (rules.as_ref(), LIFE.get()) {
        if s.has("life_years") {
            life = life_line(*year_days, *pace, s.life("person", *base));
        }
    }
    let text = rules.map(|s| s.world_text(&[("seasons", if seasons.is_empty() { seasons.clone() } else { format!("{seasons} {}", s.seasons_words()) }), ("life", life)])).unwrap_or_default();
    let full: Arc<str> = if world.is_empty() { text.into() } else { format!("{world}\n{text}").into() };
    *RULES_TEXT.write().unwrap() = Some((rev, full.clone()));
    full
}

/// What a graph's `relation: "stranger"` matches under the world's rules in force (the
/// `stranger_by_name` law, docs/STRANGERS.md), in the words the graph grammar gives it.
/// Whether the world's `relation_fight_on` law holds (relation-fight, docs/WORLD_RULES.md "Whom
/// one fights"): the minds are told the order and the `fight` field, and their replies' `fight`
/// is sent, only while it does; off, their prompts are as before.
pub fn relation_fight_on() -> bool {
    compiled().is_some_and(|s| s.laws().relation_fight_on)
}

fn stranger_words() -> &'static str {
    stranger_words_for(compiled().is_some_and(|s| s.laws().stranger_by_name))
}

fn stranger_words_for(by_name: bool) -> &'static str {
    if by_name {
        "(someone whose name you do not know)"
    } else {
        "(someone you have no feelings about yet, or call a stranger)"
    }
}

pub fn grammar() -> String {
    grammar_with(&skills_help(), true)
}

/// Graph grammar for a body with the given skills (and whether it can speak).
pub fn grammar_with(skills: &str, speaks: bool) -> String {
    grammar_with_parity(skills, speaks, prompt_parity())
}

fn grammar_with_parity(skills: &str, speaks: bool, parity: bool) -> String {
    // People and animals get examples of their own kind of life (an animal shown a person's
    // example, like seeking the campfire when wolves are near, copies it).
    let (making, examples) = if speaks {
        (
            " \\\nThe graph is your body's real-time behavior: moving, keeping close, fleeing, fighting, eating, sleeping, keeping warm and work loops. \
Deliberate one-off interactions (starting a family, trading, giving, teaching, writing, reading, joining) are ACTS you decide in a reply (see ACTS), not graph branches.",
            "{\"if\": {\"believes\": \"wolves_near_home\", \"night\": true}, \"then\": {\"do\": \"goto\", \"target\": {\"nearest\": \"campfire\"}}} or \
{\"if\": {\"sees\": {\"nearest\": {\"kind\": \"person\", \"relation\": \"enemy\"}}}, \"then\": {\"do\": \"flee\", \"target\": {\"nearest\": {\"kind\": \"person\", \"relation\": \"enemy\"}}}}",
        )
    } else {
        (
            "",
            "{\"if\": {\"believes\": \"wolves_at_the_stream\", \"night\": true}, \"then\": {\"do\": \"flee\", \"target\": {\"nearest\": \"wolf\"}}} or \
{\"if\": {\"sees\": {\"nearest\": \"person\"}}, \"then\": {\"do\": \"flee\", \"target\": {\"nearest\": \"person\"}}}",
        )
    };
    // Only people's graphs read judgments for now (the first one is a person's fight).
    let judged = if speaks { judged_line() } else { String::new() };
    let stranger = stranger_words();
    let fight = if relation_fight_on() { format!("; {FIGHT_WORDS}") } else { String::new() };
    // The world's `speech_truth`: what becomes of a planned line to someone.
    let say_note = if speaks && speech_truth() {
        " A line to someone is not said if, when it comes due, they are beyond what it carries (you are told instead) or the talk with them has moved on since you planned it (they spoke to you, or you answered them)."
    } else {
        ""
    };
    let doing_phases = if parity {
        "winding up | releasing | recovering | holding (a guard held up) | under way (a gesture or work)"
    } else {
        "winding up (all of a windup) | about to release (its second half) | releasing | recovering | holding (a guard held up) | under way (a gesture or work)"
    };
    let rhythm_conds = if parity {
        ""
    } else {
        " {\"bedtime\": true} (your own hours for sleep) {\"evening\": true} (your own evening) {\"work_hours\": true} (your own working hours)"
    };
    // `suitor` and `courted` read a bond offer made to the character, which its player sees too
    // (`my_bond_offers`), so they stay under `prompt_parity`.
    let suitor_target = " \"suitor\" (who just offered to start a family with you)";
    let courted_key = " \"courted\",";
    let courted_desc = " courted = someone in sight just offered to start a family with you;";
    let rhythm_keys = if parity { "" } else { ", \"bedtime\", \"evening\", \"work_hours\"" };
    let rhythm_desc = if parity {
        ""
    } else {
        " bedtime = your own hours for sleep (when you go to bed until you rise); evening = your own evening, the hours before your bedtime; work_hours = your own working hours (with none set, waking hours outside your evening);"
    };
    let g = format!(
        "\
BEHAVIOR GRAPH (JSON) — it runs continuously (~1 check per second, instantly on events) while you think slowly, so encode how to react, not just one action.
Nodes:
- {{\"first\": [N, ...]}} priority: every check, the first child that is running or succeeds wins; higher children interrupt lower ones. Optional label: {{\"first\": [...], \"label\": \"...\"}}.
- {{\"seq\": [N, ...]}} steps in order, remembering progress; fails when a step fails.
- {{\"if\": C, \"then\": N, \"else\": N}} guard (else optional): the branch runs only while C holds, except that work already begun under it (sleep, rest, eat, gather, build, craft, cook, teach, write, read, plant...) is finished; walking, fleeing and fighting stop as soon as C no longer holds.
- {{\"do\": \"skill\", \"target\": T, \"item\": \"...\", \"qty\": n}} perform a skill (target/item/qty only when needed); walks to the target first automatically. Add \"run\": true to run there instead (goto, follow, an attack's approach): it costs breath and is for hurry, flight and fights; out of breath you walk. A flight (flee) runs unless \"run\": false.{making}
- {{\"say\": \"<the words>\", \"to\": T}} speak (each say node speaks at most once per 45 s).{say_note}
- {{\"wait\": seconds}}
- {{\"think\": \"reason\"}} ask yourself to reconsider (non-blocking; ignored within 45 s of a decision, then at most once per 90 s). Put it where your plan runs out (e.g. last in a seq or as the final fallback), not where it is reached on every check.
Several conditions in one object mean all of them: {{\"if\": {{\"hunger\": {{\"above\": 60}}, \"has\": {{\"item\": \"food\"}}}}, \"then\": {{\"do\": \"eat\", \"item\": \"food\"}}}}
Conditions C: {{\"hunger\": {{\"above\": 60}}}} {{\"energy\": {{\"below\": 25}}}} {{\"health\": {{\"below\": 40}}}} (0-100) {{\"stamina\": {{\"below\": 30}}}} (breath, 0-100)
  {{\"has\": {{\"item\": \"berries\", \"at_least\": 2}}}} (item \"food\" = any food) {{\"sees\": T}} {{\"near\": {{\"target\": T, \"within\": 3}}}}
  {{\"count\": {{\"of\": \"wolf\" or {{\"kind\": \"person\", \"relation\": \"friend\"}}, \"within\": 8, \"at_least\": 3}}}} (or \"at_most\") how many are in sight; {{\"health_of\": {{\"target\": T, \"below\": 30}}}} how healthy a creature in sight looks (% of full: exact for yourself or one you appraised, else as its wound looks)
  {{\"doing\": {{\"who\": \"person\", \"is\": \"hostile\", \"phase\": \"winding up\", \"at_me\": true, \"within\": 5}}}} someone in sight is visibly doing that now, as a creature's \"visibly\" in your scene shows it (every field optional; who as in count): is = what a creature's \"visibly\".is shows in your scene, or a skill's name, or how it looks (hostile, melee, missile, guard, dash, gesture, work, eat, rest); phase = {doing_phases}; at_me = aimed at you
  {{\"hurt_within\": 10}} {{\"heard_within\": 20}} {{\"threatened\": true}} {{\"night\": true}}{rhythm_conds} {{\"raining\": true}} {{\"hailed\": 6}} (someone greeted you with a gesture in the last 6 s) {{\"moving\": false}} (you stand still) {{\"believes\": \"judgment_key\"}} or {{\"believes\": {{\"key\": \"k\", \"above\": 0.7}}}}{judged}
  {{\"can\": {{\"do\": \"eat\", \"item\": \"food\"}}}} whether a skill could go ahead now by the world's rules (what it takes is at hand; its target in sight), e.g. {{\"can\": {{\"do\": \"cook\", \"target\": {{\"nearest\": \"campfire\"}}, \"item\": \"fish\"}}}}
  {{\"chance\": 0.2}} {{\"all\": [C, ...]}} {{\"any\": [C, ...]}} {{\"not\": C}}
Targets T: \"self\" \"attacker\" \"speaker\"{suitor_target} \"partner\" (the other parent of your youngest child) \"hailer\" (who just greeted you with a gesture) \"commotion\" (where a fight or a death is, in sight) \"sound\" (toward what you hear and cannot see, when sight depends on facing) \"home\" {{\"nearest\": \"berry_bush\"}} {{\"nearest\": {{\"kind\": \"person\", \"relation\": \"friend\"}}}} (relation: friend|enemy|family, stranger {stranger}, or any label you gave a relationship, e.g. partner{fight})
  {{\"nearest\": {{\"kind\": \"storage\", \"mine\": true}}}} {{\"nearest\": {{\"kind\": \"remains\", \"holds\": \"meat\"}}}} {{\"id\": 6}} {{\"named\": \"Oren\"}} {{\"place\": \"a quoted name under Places you remember\"}} {{\"at\": [x, y]}}
  Kinds: berry_bush tree boulder reeds fishing_spot clay_bank | campfire shelter house storage sign gate remains | person deer wolf | grass forest (the nearest tile of that ground in sight).
  People/creature/resource targets resolve only when currently in sight. A place resolves only by a quoted name under Places you remember (\"home\" is your own home); coordinates always resolve: reach a resource listed under Resources you have seen, or any spot, with {{\"at\": [x, y]}}. A do-node whose target is missing fails, so \"first\" moves on.
Skills:
{}
- {{\"routine\": \"name\"}} runs one of your routines (named graphs you keep and can rewrite; see below).
- {{\"desires\": [{{\"want\": \"what it is for\", \"weight\": W, \"do\": N}}, ...]}} every check, the strongest desire that can act now wins (a desire whose node fails lets the next one act). \
W = {{\"base\": number, and any of: \"hunger\", \"tired\", \"hurt\", \"night\", \"day\", \"threatened\", \"alone\", \"company\", \"winter\", \"longing\",{courted_key} \"starving\", \"exhausted\", \"rain\", \"hailed\", \"commotion\"{rhythm_keys}: factor, \"believes\": {{\"stance_key\": factor}}}}: \
strength = base + Σ factor × signal, each signal 0..1 (hunger 0 fed..1 starving; tired 0 rested..1 exhausted; hurt; night/day; threatened = an attack or a threat is coming at you; \
alone = no one in sight; company = people in sight; winter; longing = time since this desire last acted, up to an hour;{courted_desc} starving = hunger 90+; exhausted = energy 10 or less; rain = it is raining; hailed = someone just greeted you with a gesture; commotion = a fight or a death in sight;{rhythm_desc} believes = your stance's value). A desire at or below 0 does not act.
Limits: each graph (your top level, or one routine) at most 64 nodes, depth 10, 12 children per composite. The root restarts whenever it finishes, so a root \"first\" loops forever.
REPERTOIRE: your behavior is a repertoire you build over your life: routines (named graphs) for the things you do, called from a top level, usually desires weighed by what you want. \
Routines are built from skills, and each skill takes something and gives something (see takes/gives above): a routine works only if its earlier steps get what its later steps take, \
e.g. a skill that takes an item from your pack needs a way to get that item when you have none. Waiting gives nothing toward a need. \
Changing a way is itself a skill, rework (an act, see ACTS): you sit still and work out the new version, and you can only rework a way you have lived with \
(each routine shows how it has gone since it last changed: successes, failures and why). Most of the time you live by your ways and only decide your plan; rework one when how it goes shows it is not serving you. \
What you know how to do is what you have built, learned or been taught. \
Make your beliefs act for you: test your judgments and relationships in conditions so you react without having to think again, e.g. {examples}. \
Every branch must lead to action: a guard whose then-branch can only wait blocks everything below it.",
        skills
    );
    if speaks {
        g
    } else {
        g.lines().filter(|l| !l.contains("\"say\"")).collect::<Vec<_>>().join("\n")
    }
}

/// Whom the body counts as an enemy or a friend (relation-fight; the authority's `relation_ok`,
/// docs/WORLD_RULES.md "Whom one fights"), in the words the graph grammar and consolidation give.
pub const FIGHT_WORDS: &str = "Whom your body counts as an enemy (relation: enemy), in this order: whom you said you fight (a relation's \"fight\": \"enemy\") \
or said you spare (\"spare\": never an enemy); else how you feel about them, when it is clear (trust -25 or less, or a label with enemy, rival, threat, thief or foe: \
an enemy; trust 25 or more, or a label with friend, family, partner, ally or kin: not one); else how your people stand with theirs (your dealings). \
A friend (relation: friend) is the same the other way, except that \"spare\" says nothing of friendship.";

pub const ACT_REPAIR: &str = "Repair only the refused one-off actions listed by the authority. Keep their original intentions and use the valid act names and known targets. Return one JSON object with \"replacements\": an array in the same order and of the same length as \"rejected\", each entry either one corrected action object or null if you cannot repair it. A walk to a known place is {\"do\":\"goto\",\"target\":{\"place\":\"home\"}}. Do not add speech, repeat any other act, change a plan, or invent targets.";

const SPEECH_AND_ACTION: &str = r#"Speech and action are separate choices in the same turn. If you only mean to talk, leave acts empty. If you independently decide to do something now, include the act even when you also speak. For example, say "Here's a berry" and include {"do":"give","target":{"id":4},"item":"berries","qty":1}; say "I'll go home now" and include {"do":"goto","target":{"place":"home"}} if you mean to leave now. Merely discussing a possible walk or gift calls for words alone."#;

/// What people are told about deliberate acts (shared by deliberation and conversation).
pub const ACTS: &str = "\
ACTS: deliberate one-off interactions you decide on now. Each is carried out once, in order, right after you decide: \
the body walks to the target, does it by the same rules as anything else (checks, time, effects), and you learn how it went (done, or why not). \
While an act is under way your graph's work waits; only its reflexes (flee, dodge, block, attack, throw, yield) break it off. \
Forms: if your scene shows a gaze band, {\"do\": \"gaze\", \"band\": \"middle\"|\"far\"|\"near\"} selects ordinary, longer/narrower, or shorter/wider sight while you continue what you are doing. \
{\"do\": \"conceive\", \"target\": {\"id\": 6}} (start a family: it happens when you both choose it toward each other within two minutes), \
{\"do\": \"give\", \"target\": {\"id\": 4}, \"item\": \"berries\", \"qty\": 3}, \
{\"do\": \"offer\", \"target\": {\"id\": 4}, \"item\": \"fish\", \"qty\": 2, \"want\": \"wood\", \"want_qty\": 3}, {\"do\": \"accept\", \"target\": {\"id\": 4}, \"offer\": 17} (take what they offered you: \"offer\" names their trade offer, \"record\" their proposed terms, by the id you were shown; without one, their terms come first, then their trade), \
{\"do\": \"decline\", \"target\": {\"id\": 4}, \"offer\": 17} (say no to a trade offer, \"record\" for proposed terms, or \"bond\" for a family offer — or withdraw your own family offer to them: it ends, and they are told), \
{\"do\": \"teach\", \"target\": {\"id\": 6}, \"item\": \"fire\"}, {\"do\": \"tend\", \"target\": {\"id\": 6}}, \
{\"do\": \"host\", \"target\": {\"id\": 6}} (take someone in as your household's guest until morning: a bed in your house, food from its store), \
{\"do\": \"write\", \"item\": \"tablet\"|\"sign\", \"text\": \"your words\", \"topic\": \"a technique you know\"}, {\"do\": \"read\"}, \
{\"do\": \"join\"|\"welcome\", \"target\": {\"id\": 6}}, {\"do\": \"found\", \"text\": \"a name\"}, {\"do\": \"threaten\", \"target\": {\"id\": 6}}, {\"do\": \"seize\", \"target\": {\"id\": 6}, \"item\": \"hide\", \"qty\": 2}, {\"do\": \"yield\", \"target\": {\"id\": 6}}, and any other single piece of work (build, craft, cook, store, take, plant). \
{\"do\": \"rework\", \"item\": \"find food and eat\", \"graph\": {...the whole new version...}} reworks one of your ways (\"retire\": true instead drops it; a new name works out a new way; \
item \"top level\" with a {\"desires\": [...]} graph changes what you weigh and how). \
A single walk ({\"do\": \"goto\", \"target\": T}, with \"run\": true to hurry at the cost of breath) can be a step before an act (e.g. goto a place, then build there); \
following, fleeing, fighting, sleeping and resting are not acts: they are your graph. Words change nothing in the world by themselves: \
if you agree to do something now, do it as an act.";

pub fn identity_system() -> String {
    shared(format!(
            "You create the starting identity of a person in a persistent simulated world. {}\n\n\
The person has lived before this moment: use their background, but give them an individual temperament, private hopes, worries, \
likes and grudges of their own (not a job description; what they did so far is history, not destiny). Write the narrative in the first person, \
2-4 sentences. Relations: how they feel about each person named in the background (trust and affinity -100..100, a label such as \
family, partner, friend, rival, stranger, and a short note in their words). Pastimes: two or three things they enjoy doing for their own sake; calling: the work they love, \
or the one they long for instead. Reply with ONE JSON object: {{\"narrative\": \"...\", \"values\": [...], \"goals\": [...], \"pastimes\": [...], \"calling\": \"...\", \
\"traits\": {{\"caution\": 0-100, \"sociability\": 0-100, \"empathy\": 0-100, \"curiosity\": 0-100, \"ambition\": 0-100, \"introspection\": 0-100, \"temper\": 0-100, \"nurture\": 0-100}}, \"mood\": \"...\", \
\"relations\": [{{\"id\": person id, \"trust\": 0, \"affinity\": 0, \"label\": \"...\", \"note\": \"...\"}}]}}",
            world_rules()
    ))
}

pub fn birth_identity_system() -> String {
    shared(format!(
            "You create the starting identity of a newborn person in a persistent simulated world. {}\n\nThe child has its own temperament: \
traits are influenced by the parents but varied (never copied), and the child knows almost nothing yet. Write the narrative in the first person, \
simple and short, as a very young child. Reply with ONE JSON object: {{\"narrative\": \"...\", \"values\": [...], \"goals\": [...], \
\"traits\": {{\"caution\": 0-100, \"sociability\": 0-100, \"empathy\": 0-100, \"curiosity\": 0-100, \"ambition\": 0-100, \"introspection\": 0-100, \"temper\": 0-100, \"nurture\": 0-100}}, \"mood\": \"...\"}}",
            world_rules()
    ))
}

pub fn identity_user(name: &str, id: u32, knows: &[String], bg: &serde_json::Value, born: Option<&serde_json::Value>) -> String {
    let mut user = Segments::default();
    user.push(
        Stability::Character,
        format!(
            "Person: {} (#{}). Knows how to: {}.\nBackground: {}{}",
            name,
            id,
            if knows.is_empty() { "nothing special".into() } else { knows.join(", ") },
            bg,
            born.map(|t| format!("\nInborn temperament (0-100, use these traits as given): {t}")).unwrap_or_default()
        ),
    );
    user.render()
}

/// `bodies`: the newborn's and each parent's body in the rules' words ("a baby girl", "a woman";
/// body-sex), "" where the world holds no sex.
pub fn birth_identity_user(name: &str, id: u32, parents: [(&str, u32, &str); 2], born: Option<&serde_json::Value>, bodies: [&str; 3]) -> String {
    let [(an, aid, ap), (bn, bid, bp)] = parents;
    let b = |s: &str| if s.is_empty() { String::new() } else { format!(", {s}") };
    let (me, ab, bb) = (b(bodies[0]), b(bodies[1]), b(bodies[2]));
    let mut user = Segments::default();
    user.push(
        Stability::Character,
        format!(
            "Newborn: {} (#{}{me}).\nParent {} (#{}{ab}): {}\nParent {} (#{}{bb}): {}{}",
            name,
            id,
            an,
            aid,
            ap,
            bn,
            bid,
            bp,
            born.map(|t| format!("\nThe child's inborn temperament (0-100, use these traits as given): {t}")).unwrap_or_default()
        ),
    );
    user.render()
}

/// Thinking: the decision itself, as the person, without the body's grammar (which crowds out
/// the choices of a life: in replays of real moments, 2 in 12 minds acted on a longing for a
/// child with the grammar in view, 11 in 12 without it).
pub fn think_system() -> String {
    framed_system(think_system_in(frame(), crate::mind::projects::enabled()), think_framing())
}

/// Whether the world's `think_framing` law holds (docs/FRAMING.md): the think prompt's neutral
/// framing (N2 in the replay). Off in the bundled rules.
pub fn think_framing() -> bool {
    compiled().is_some_and(|s| s.laws().think_framing)
}

/// The world's `fast_lane_inflight` (the fast lane's reserved slots in the scheduler), or the
/// shipped value before the rules are read.
pub fn fast_slots() -> usize {
    compiled().map_or(crate::llm::FAST_SLOTS_DEFAULT, |s| s.laws().fast_lane_inflight.max(0.0) as usize)
}

/// Today's framing sentence in the think system prompt, and the neutral one (N2) that replaces it
/// under `think_framing`, word for word as replayed (docs/FRAMING.md).
const TODAY_FRAMING: &str = "Start from why you are thinking now: that is what this moment of thought is about. Think about it as that person: what you make of it, and what you mean to do.";
const NEUTRAL_FRAMING: &str = "What just happened is shown beside what you perceive. Think as that person about whatever matters to you now, which may or may not be what just happened, and decide what you mean to do.";
/// How a mind is told to use the `#<id>` handles it is shown people by, the same sentence in every
/// speaking mind's system prompt (think, deliberate, fast, talk): handles for acts and memory, never
/// spoken (fix-spoken-ids; the speech primitive also says any that slip through as words).
pub const IDS_NOT_SPOKEN: &str = "Refer to people by the ids you see in your acts and your memory; the ids are handles, never words: when you speak, name people by their name or as you would describe them.";
/// The think prompt's reason section, and its name under `think_framing` (in the same place).
const WHY_SECTION: &str = "\n# Why you are thinking now\n";
const JUST_SECTION: &str = "\n# What just happened\n";

/// The think system prompt with the neutral framing when `neutral`; today's, untouched, otherwise.
fn framed_system(text: String, neutral: bool) -> String {
    if neutral { text.replacen(TODAY_FRAMING, NEUTRAL_FRAMING, 1) } else { text }
}

/// The think user prompt with the reason's section renamed when `neutral`; untouched otherwise.
fn framed_user(text: String, neutral: bool) -> String {
    if neutral { text.replacen(WHY_SECTION, JUST_SECTION, 1) } else { text }
}

/// The think system prompt under a frame, with or without projects (`LIVING_PROJECTS`).
fn think_system_in(frame: Frame, projects: bool) -> String {
    shared(format!(
        "{} Stay in character: your personality, values, relationships and memories are yours, \
and they may change through what you live. Start from why you are thinking now: that is what this moment of thought is about. \
Think about it as that person: what you make of it, and what you mean to do. Your body keeps to its habits on its own (eating, sleeping, keeping warm, \
staying safe, your work) unless you decide otherwise, so decide what this moment calls for, not everything. \
When one of your habits keeps failing you (see how each has gone), you may decide to sit down and rework it. \
You can speak and choose something to do now in the same turn. If you mean both, give your words in say and your action in intend. \
Speech is how you share yourself: what you think, feel, remember, hope or suspect, as well as practical matters; you may also stay silent. \
Refer to people by the ids you see in your acts and your memory; the ids are handles, never words: when you speak, name people by their name or as you would describe them. Do not assume facts you have not perceived.\n\n{}\n\n\
Reply with ONE JSON object: {{\"thought\": \"what you make of this moment (1-3 sentences)\", \
\"intend\": [\"each thing you mean to do, in plain words, in order (e.g. ask Borno (#5) to start a family with me; give Galy (#8) 2 berries; \
meet Mira (#3) at the ford at dawn; from now on keep watch at night)\"] (may be empty), \
\"say\": {{\"text\": \"...\", \"to\": id or null{}}} or null, \
\"judgments\": [{{\"key\": \"snake_case\", \"value\": 0.0-1.0, \"why\": \"...\"}}] (optional stances), \
\"places\": [{{\"name\": \"...\", \"x\": 0, \"y\": 0}}] (optional places worth remembering){}{}{}}}{}",
        opening(frame, THINK_OPENING),
        world_rules(),
        say_way_field(),
        if projects { THINK_PROJECTS } else { "" },
        notice_field(),
        heed_reply_field(),
        heed_grammar()
    ))
}

/// The reply field for attention cues (docs/ATTENTION.md) while the world's `cues_on` law
/// holds; empty otherwise. It says what a cue is and what the world does with one, never what
/// to watch for: its examples are placeholders, with no person, duty or situation in them
/// (`cue_examples_name_no_one`).
fn notice_field() -> String {
    let Some(s) = compiled().filter(|s| s.laws().cues_on) else { return String::new() };
    let l = s.laws();
    notice_field_for_parity(l.cue_cooldown_s, l.cue_gap_s, l.prompt_parity)
}

/// The placeholder examples of the cue field.
const CUE_EXAMPLES: &str = "e.g. {\"for\": \"<stance key>\", \"who\": \"wolf\", \"near_me\": 30, \"why\": \"...\"}, \
{\"for\": \"project:<key>\", \"who\": 12, \"doing\": \"<skill>\", \"why\": \"...\"}, {\"for\": \"goal:<its words>\", \"thing\": \"<kind>\", \"at\": \"<one of your places>\", \"why\": \"...\"}";

#[cfg(test)]
fn notice_field_for(cooldown_s: f32, gap_s: f32) -> String {
    notice_field_for_parity(cooldown_s, gap_s, false)
}

fn notice_field_for_parity(cooldown_s: f32, gap_s: f32, parity: bool) -> String {
    let span = |s: f32| if s >= 120.0 { format!("{:.0} minutes", s / 60.0) } else { format!("{s:.0} seconds") };
    let phases: Vec<&str> = living_rules::doing::Phase::ALL
        .iter()
        .filter(|p| !(parity && **p == living_rules::doing::Phase::AboutToRelease))
        .map(|p| p.word())
        .collect();
    format!(
        ", \"notice\": [{{\"for\": \"the stance key, project:<key> or goal:<its words> this is about\", \"who\": a person's id, \"unknown\" (anyone whose name you do not know) or a kind of creature, \
\"doing\": \"what they are visibly doing (a skill)\", \"phase\": \"{}\", \"thing\": \"a kind of resource or structure\", \"at\": \"one of your places\", \"within\": metres of it, \"near_me\": metres, \"why\": \"your own words\"}}] \
(optional: what, when you perceive it, should make you think about this again; every field given must hold for the same thing; {CUE_EXAMPLES}. \
You are brought to think by it once per thing per {} and by all of them at most once in {}; you keep at most {}; listing only \"for\" stops watching for it. See # What you watch for)",
        phases.join("|"),
        span(cooldown_s),
        span(gap_s),
        crate::memory::CUES
    )
}

/// One line of # What you watch for: what the cue serves and watches for, in the mind's own
/// words, and what came of it (how often it brought the person to think, or why the world does
/// not watch for it). `name` says how the person knows someone by id.
pub fn cue_line(c: &living_bindings::Cue, name: &dyn Fn(u32) -> String, now: u64) -> String {
    let mut what: Vec<String> = Vec::new();
    if c.who_id != 0 {
        what.push(format!("{} (#{})", name(c.who_id), c.who_id));
    } else if c.who == "unknown" {
        what.push("anyone whose name you do not know".into());
    } else if !c.who.is_empty() {
        what.push(format!("a {}", c.who));
    }
    if !c.doing.is_empty() {
        what.push(format!("doing {}", c.doing));
    }
    if !c.phase.is_empty() {
        what.push(c.phase.clone());
    }
    if !c.thing.is_empty() {
        what.push(format!("a {}", c.thing.replace('_', " ")));
    }
    if !c.at.is_empty() {
        what.push(format!("within {:.0} m of {}", c.within, c.at));
    }
    if c.near_me > 0.0 {
        what.push(format!("within {:.0} m of you", c.near_me));
    }
    let why = if c.why.is_empty() { String::new() } else { format!(" (\"{}\")", c.why) };
    let came = if !c.refused.is_empty() {
        format!(": not watched, {}", c.refused)
    } else if c.fires == 0 {
        String::new()
    } else {
        let last = c.fired.iter().map(|f| f.at_ms).max().unwrap_or(0);
        let ago = now.saturating_sub(last) / 60_000;
        format!(": made you think {} time{}, last {}", c.fires, if c.fires == 1 { "" } else { "s" }, if ago == 0 { "just now".to_string() } else { format!("{ago} min ago") })
    };
    format!("for {}: {}{why}{came}", c.for_key, what.join(", "))
}

/// What a deliberation is told of projects (`LIVING_PROJECTS=1`), and the reply field naming
/// the one a decision serves. Says what a project is, never what to want.
const THINK_PROJECTS: &str = ", \"serves\": \"the key of the project under # Your projects that this decision works toward, or null\"";

/// What consolidation is told of projects (`LIVING_PROJECTS=1`). Says what a project is and how
/// to keep it, never what to want.
const CONSOLIDATE_PROJECTS: &str = "\n\nPROJECTS (# Your projects): what the person has set out to achieve over days, in their own words. \
They are the person's own, from who they are and what they have lived; nobody gives them one. When the person sets out on something, \
take it up; as it moves, revise its progress and next step; when it is achieved or given up, end it. A person pursues a few at a time \
(at most 3); one never taken up again fades. Optional reply field: \"projects\": [{\"key\": \"project:<slug>\", \"aim\": \"...\", \
\"progress\": \"...\", \"next_step\": \"...\", \"because\": [experience ids]}, {\"key\": ..., \"ended\": \"done|dropped\", \"why\": \"...\"}].";

/// The projects section of a prompt (empty with the switch off).
fn projects_section(out: &mut Segments, projects: &str) {
    if !projects.is_empty() {
        out.push(Stability::Character, format!("\n# Your projects (what you have set out to achieve; key: aim)\n{projects}"));
    }
}

/// A scene as a model reads it: without the authority's `_stage` (level-of-detail plumbing: how
/// many players are in a heed throng, docs/ATTENTION_BUDGET.md v2.1 point 4), which is nothing
/// the character perceives. Unchanged when it has none.
pub fn model_scene(scene: &str) -> std::borrow::Cow<'_, str> {
    if !scene.contains("\"_stage\"") && !scene.contains("\"_heed\"") && !scene.contains("\"_body\"") {
        return std::borrow::Cow::Borrowed(scene);
    }
    match serde_json::from_str::<serde_json::Value>(scene) {
        Ok(mut v) => {
            if let Some(o) = v.as_object_mut() {
                o.remove("_stage");
                // `_heed` is rendered as its own section (`heed_section`), not shown in the scene.
                o.remove("_heed");
                // `_body` likewise (`body_section`).
                o.remove("_body");
            }
            std::borrow::Cow::Owned(v.to_string())
        }
        Err(_) => std::borrow::Cow::Borrowed(scene),
    }
}

pub fn think_user(c: &Ctx, scene: &str, plan: &str, reason: &str, habits: &str, projects: &str) -> String {
    let heed = heed_section(scene);
    let body = body_section(scene);
    let scene = &*model_scene(scene);
    let mut out = Segments::default();
    common(c, &mut out);
    out.push(Stability::Character, format!("\n# Your habits (your body keeps to them)\n{habits}\n"));
    projects_section(&mut out, projects);
    out.push(Stability::Dynamic, format!("\n# Why you are thinking now\n{reason}\n\n"));
    out.push(Stability::Dynamic, "\n# Recent experiences (oldest first)\n");
    for e in &c.experiences {
        out.push(Stability::Dynamic, format!("- {e}\n"));
    }
    if !heed.is_empty() {
        out.push(Stability::Dynamic, heed);
    }
    if !body.is_empty() {
        out.push(Stability::Dynamic, body);
    }
    out.push(Stability::Dynamic, format!("\n# What you perceive right now\n{scene}\n"));
    out.push(Stability::Dynamic, format!("\n# What you were doing\n{plan}\n"));
    framed_user(out.render(), think_framing())
}

/// Compiling: the body's expression of a decision already made (acts now, an intent over time).
pub fn compile_user(decision: &str, mut deliberate: Segments) -> String {
    deliberate.push(Stability::Dynamic, format!("\n# What you decided (express exactly this: add nothing, drop nothing)\n{decision}\n\n"));
    deliberate.render()
}

pub fn deliberate_system() -> String {
    deliberate_system_in(frame())
}

fn deliberate_system_in(frame: Frame) -> String {
    shared(format!(
        "{} Stay in character: your personality, values, relationships and memories are yours, \
and they may change through what you live. {} Those examples show the whole decision. The speech was chosen in the preceding step. Return the acts here and leave the speech unchanged. A decision can include speech and an ongoing intent together. Following uses a graph leaf such as {{\"do\":\"follow\",\"target\":{{\"id\":4}},\"distance\":2,\"qty\":10}}, outside the one-off acts list. That person has already decided what to do (see What you decided): express that decision as deliberate acts to carry out now (in order) and, for what goes on over time, an intent weighed among your desires, or routine changes. Don't add intentions of your own or drop any; leave speech to the decision (speaking is not an act).\n\n{}\n\n{}\n\n{}\n\n\
A graph can span a whole day: hour conditions ({{\"hour\": {{\"above\": 6, \"below\": 12}}}}) let you do different things at different times. \
Your top level and your routines are all your body does: they began as your habits and they are yours; nothing eats, sleeps or keeps you warm unless they do. \
To change one, rework it as an act, when what you decided says so. \
Refer to people by the ids you see in your acts and your memory; the ids are handles, never words: when you speak, name people by their name or as you would describe them. Do not assume facts you have not perceived. Reply with ONE JSON object:\n\
{{\"acts\": [ACTS to carry out now, in order] (optional), \
\"plan\": \"one-line intention\", \"intent\": {{\"weight\": 0.1-1.5, \"graph\": {{...what you mean to do...}}}} (becomes your routine \"current plan\", \
weighed among your desires as \"the plan\": your top level shows each desire's weight; a plan weighed above your safety desire outweighs staying safe while it lasts, and needs keep their own pull, e.g. strong hunger ≈ 1.0, so a plan of 0.6 yields to it and resumes after), \
\"graph\": \"keep\" (a graph here counts as your intent), \
or instead of graph \"patch\": {{\"label\": \"combat\", \"graph\": {{...}}}} to replace only that labeled branch (e.g. adapt how you fight mid-fight) and keep the rest}}",
        opening(frame, THINK_OPENING),
        SPEECH_AND_ACTION,
        world_rules(),
        grammar(),
        ACTS
    ))
}

pub fn consolidate_system() -> String {
    consolidate_system_in(frame(), crate::mind::projects::enabled())
}

/// The consolidation system prompt under a frame, with or without projects (`LIVING_PROJECTS`).
fn consolidate_system_in(frame: Frame, projects: bool) -> String {
    // Whom one fights, only under the `relation_fight_on` law: the order and the `fight` field.
    let (fight, fight_field) = if relation_fight_on() {
        (format!(" A relation may also say whether the person fights them: \"fight\": \"enemy\" or \"spare\" (null takes back what was said; leaving it out says nothing). {FIGHT_WORDS}"), " \"fight\": \"enemy|spare|null (optional)\",")
    } else {
        (String::new(), "")
    };
    shared(format!(
        "{} \
You keep the person's mind as a graph that you shape freely: concepts (people, places, things, ideas, plans, fears, customs, promises...) \
and relationships between them, named in your own words (any labels, any relationship names, any properties). \
Integrate the new experiences: record what the person now takes to be true, feels, intends or suspects. It may be wrong; \
hearsay stays hearsay (e.g. person:4 -CLAIMED-> idea:wolves_at_ford). Don't transcribe routine: capture meaning, patterns and \
changes. Above all, REVISE: check the existing mind for anything these experiences contradict, weaken, strengthen or make \
outdated, and change it — re-assert an edge with a new confidence, retract what is no longer held, give a concept the labels \
that fit it now (labels you give REPLACE its old ones, e.g. a Stranger who became a Friend), clear a property with null, and \
merge concepts that turn out to be the same thing. Prefer connecting to existing concepts over inventing new ones. \
History is kept automatically. Keep as memories only the \
few experiences the person would still remember tomorrow (at most 3, often none), each with a gist in the person's own words{}. Identity (narrative, values, goals, traits 0-100, \
mood) changes only when experiences genuinely warrant it; otherwise identity is null. When it changes, it follows the life the person has lived: goals and values \
grow out of what they did, tried, met and went through, and name the people, places and things in that life they are about; a feeling that comes and goes \
(restlessness, loneliness, a longing) is felt, and belongs to mood and memory until the person's life gives it someone or something to turn to.{}\n\n{}\n\n\
KEYS: anchors connect your mind to the world: \"self\", \"person:<numeric id>\" (e.g. \"person:7\", never a name), \"place:<name>\", \"kind:<wolf|deer|berry_bush|campfire|...>\", \
\"know:<technique>\" (the technique itself, e.g. \"know:cooking\"). \
Any other key is yours to invent (\"idea:shared_storage\", \"plan:river_camp\"). Reuse existing keys shown in your mind.\n\
The body acts on three parts of the mind without thinking: how the person feels about people (self -FEELS {{trust, affinity -100..100, label, note}}-> person:<id>), \
stances the behavior graph can test (self -JUDGES {{value 0..1, why}}-> stance:<key>, e.g. stance:wolves_hunt_near_camp; stances relax toward 0.5 unless reinforced) \
and places with coordinates (place:<name> with props x, y). You can write those edges directly, or use the shorthand arrays below \
(relations, judgments, places), which become exactly those edges. Keep stance keys stable.{fight}\n\n\
Reply with ONE JSON object:\n\
Keep the reply compact: at most 12 nodes and 20 edges (meaning and change, not every event).\n\
{{\"summary\": \"what this meant to the person (1-2 sentences)\",\n\
 \"remember\": [{{\"exp\": experience id, \"gist\": \"...\"}}],\n\
 \"nodes\": [{{\"key\": \"person:4\", \"labels\": [\"Person\", \"Rival\"], \"name\": \"Bram\", \"props\": {{...}}}}],\n\
 \"edges\": [{{\"from\": \"person:4\", \"rel\": \"TOOK_FOOD_FROM\", \"to\": \"place:our_storage\", \"confidence\": 0.0-1.0, \"because\": [experience ids], \"props\": {{...}}}}],\n\
 \"retract\": [{{\"from\": \"self\", \"rel\": \"TRUSTS\", \"to\": \"person:4\"}}],\n\
 \"merge\": [{{\"from\": \"idea:kael_seems_kind\", \"into\": \"idea:kael_is_friendly\"}}],\n\
 \"relations\": [{{\"id\": person id, \"trust\": 0, \"affinity\": 0, \"label\": \"friend|family|partner|ally|rival|enemy|stranger|...\", \"note\": \"short\",{fight_field} \"because\": [experience ids]}}],\n\
 \"judgments\": [{{\"key\": \"...\", \"value\": 0.0-1.0, \"why\": \"...\", \"because\": [experience ids]}}],\n\
 \"places\": [{{\"name\": \"...\", \"x\": 0, \"y\": 0}}],\n\
 \"identity\": null or {{\"narrative\": \"first person, 2-4 sentences\", \"values\": [...], \"goals\": [...], \"pastimes\": [...], \"calling\": \"...\", \"traits\": {{...}}, \"mood\": \"...\", \"why\": \"what changed\"}}{}}}",
        opening(frame, CONSOLIDATE_OPENING),
        if lessons() { LESSON } else { "" },
        if projects { CONSOLIDATE_PROJECTS } else { "" },
        world_rules(),
        notice_field()
    ))
}

/// Memory for a character a human plays (docs/PLAYER_MEMORY.md). Nothing in it is about one
/// character, so every player's request shares this prefix (provider-side prompt caching).
/// The person's choices are the player's: their acts and words are recorded as acts and
/// words, never with reasons nobody perceived. The identity (narrative, values, traits, mood)
/// is inferred from that conduct (decided 2026-11-09), and only when it says something new.
pub fn internalize_system() -> String {
    shared(format!(
        "You are the memory of the person described under # Who you are, in a persistent simulated world. \
The person's choices are made by someone you cannot see: you know only what the person perceived and did (what they did, said and \
heard, what happened to them and where), never why. Record what they did and said as acts and words (self -SAID_TO-> person:7, \
self -FOUGHT-> kind:wolf), and what they now know or can expect from what they perceived (who is friendly, what is dangerous, where \
things are). Never invent motives, feelings, plans or thoughts they did not express. What others told them stays what others claimed \
(person:4 -CLAIMED-> idea:wolves_at_ford). Keep the mind as a graph you shape freely: concepts (people, places, things, ideas, \
promises...) and relationships named in your own words. REVISE: check the existing mind for anything these experiences contradict, \
strengthen or make outdated, and change it (re-assert an edge with a new confidence, retract, relabel, merge). Prefer connecting to \
existing concepts. Don't transcribe routine: keep meaning and change. Keep as memories only the few experiences the person would \
still remember tomorrow (at most 4, often fewer), each with a gist in the person's own words that says what happened, not why. \
IDENTITY is the one place where you read character from conduct: who the person shows themselves to be through what they did and said \
(a first-person narrative of their life so far, values their acts keep to, traits 0-100 such as caution, warmth or boldness, and their \
mood as their words and acts showed it). Infer it only from what these experiences and the mind show, revise the identity under \
# Who you are rather than replace it, and give null when nothing new shows.\n\n{}\n\n\
KEYS: anchors connect the mind to the world: \"self\", \"person:<numeric id>\" (e.g. \"person:7\", never a name), \"place:<name>\", \
\"kind:<wolf|deer|berry_bush|tree|...>\", \"know:<technique>\". Any other key is yours to invent. Reuse existing keys shown in the mind.\n\
How the person stands with people they met, from what passed between them (self -FEELS {{trust, affinity -100..100, label, note}}-> person:<id>), \
stances their experience supports (self -JUDGES {{value 0..1, why}}-> stance:<key>, e.g. stance:wolves_attack_newcomers) and places with \
coordinates (place:<name> with props x, y; experience lines give where they happened) can be written as edges or with the shorthand arrays.\n\n\
Reply with ONE JSON object, compact (at most 12 nodes and 20 edges):\n\
{{\"summary\": \"what happened to the person (1-2 sentences, no motives)\",\n\
 \"remember\": [{{\"exp\": experience id, \"gist\": \"...\"}}],\n\
 \"nodes\": [{{\"key\": \"person:4\", \"labels\": [\"Person\"], \"name\": \"Bram\", \"props\": {{...}}}}],\n\
 \"edges\": [{{\"from\": \"self\", \"rel\": \"ASKED_ABOUT_FOOD\", \"to\": \"person:4\", \"confidence\": 0.0-1.0, \"because\": [experience ids], \"props\": {{...}}}}],\n\
 \"retract\": [{{\"from\": \"self\", \"rel\": \"...\", \"to\": \"...\"}}],\n\
 \"merge\": [{{\"from\": \"key\", \"into\": \"key\"}}],\n\
 \"relations\": [{{\"id\": person id, \"trust\": 0, \"affinity\": 0, \"label\": \"stranger|acquaintance|friend|rival|enemy|...\", \"note\": \"short\", \"because\": [experience ids]}}],\n\
 \"judgments\": [{{\"key\": \"...\", \"value\": 0.0-1.0, \"why\": \"...\", \"because\": [experience ids]}}],\n\
 \"places\": [{{\"name\": \"...\", \"x\": 0, \"y\": 0}}],\n\
 \"identity\": null or {{\"narrative\": \"first person, 2-4 sentences\", \"values\": [...], \"traits\": {{...}}, \"mood\": \"...\", \"why\": \"what their conduct showed\"}}}}",
        world_rules()
    ))
}

/// Kept memories carry what they taught (opt-in experiment: `LIVING_LESSONS=1`; off by
/// default). A lesson told with its story may carry to new situations better than a rule;
/// whether it does, and what it costs in tokens, is for an A/B lab to show.
fn lessons() -> bool {
    matches!(std::env::var("LIVING_LESSONS").as_deref(), Ok("1") | Ok("on") | Ok("true"))
}

const LESSON: &str = ": what happened and, when it taught the person something, what it taught, as they would tell it \
(e.g. \"The night the wolves came to the ford, Bram's goats were gone by dawn: wolves follow the water in winter\")";

pub fn reorganize_system() -> String {
    shared(format!(
        "You are the mind of the person described under # Who you are, resting. Tidy the person's mind the way sleep does, without inventing anything new that happened: \
merge concepts that are really the same thing (keep the clearer key), generalize repeated specifics into lasting patterns and then retract \
the specifics (e.g. many SAW edges to kind:wolf → one pattern such as kind:wolf -HUNTS_NEAR-> place:ford), relabel concepts whose role \
changed, retract what the person no longer holds or that no longer matters, and strengthen what keeps proving true. Aim for a smaller, \
better connected mind that still contains everything the person cares about. Anchor keys (self, person:<id>) cannot be merged away.\n\n\
Reply with ONE JSON object: {{\"summary\": \"how the person's understanding settled (1-2 sentences)\", \
\"merge\": [{{\"from\": key, \"into\": key}}], \"nodes\": [{{\"key\": ..., \"labels\": [...], \"name\": ..., \"props\": {{...}}}}], \
\"edges\": [{{\"from\": key, \"rel\": \"...\", \"to\": key, \"confidence\": 0.0-1.0, \"because\": [experience ids from the edges you generalize]}}], \
\"retract\": [{{\"from\": key, \"rel\": \"...\", \"to\": key}}], \"judgments\": [{{\"key\": ..., \"value\": 0.0-1.0, \"why\": ...}}]{}}}",
        if crate::mind::projects::enabled() { REORGANIZE_PROJECTS } else { "" }
    ))
}

/// The reorganization may revise, merge or end projects too (`LIVING_PROJECTS=1`).
const REORGANIZE_PROJECTS: &str = ", \"projects\": [as # Your projects shows them, revised: {\"key\", \"aim\", \"progress\", \"next_step\"}, or ended: {\"key\", \"ended\": \"done|dropped\", \"why\"}] (optional; the person's own aims, kept, merged or ended as their life shows)";

pub fn reorganize_user(name: &str, persona: &str, concepts: &[String], edges: &[String], projects: &str) -> String {
    let mut out = Segments::default();
    out.push(Stability::Shared, "Respond with the JSON object.\n\n");
    out.push(Stability::Character, format!("# Who you are\n{name}\n{persona}\n"));
    projects_section(&mut out, projects);
    out.push(Stability::Dynamic, "\n# Your concepts (key \"name\" [labels] {properties} — links)\n");
    for c in concepts {
        out.push(Stability::Dynamic, format!("- {c}\n"));
    }
    out.push(Stability::Dynamic, "\n# Your current beliefs and links (strength after fading, when last reinforced)\n");
    for e in edges {
        out.push(Stability::Dynamic, format!("- {e}\n"));
    }
    out.render()
}

pub struct Ctx<'a> {
    pub name: &'a str,
    pub clock: String,
    /// How the character's body feels now, in words (`felt_body`); empty where not shown.
    pub body: String,
    pub persona: String,
    pub relations: Vec<String>,
    pub mind: Vec<String>,
    pub memories: Vec<String>,
    pub judgments: Vec<String>,
    /// One's named places (`place` rows), the names a `{"place": name}` target takes.
    pub places: Vec<String>,
    /// The resources one remembers seeing (`seen_stock`), with where: not places (truthful-refusals).
    pub seen: Vec<String>,
    pub experiences: Vec<String>,
    /// Agreements, demands and one's people's standing, as the world keeps them (its records).
    pub dealings: Vec<String>,
    /// Attention cues as the world keeps them (`None`: the `cues_on` law is off and the
    /// section is left out).
    pub cues: Option<Vec<String>>,
}

fn common(c: &Ctx, out: &mut Segments) {
    out.push(Stability::Shared, "Respond with the JSON object.\n\n");
    out.push(Stability::Character, format!("# Who you are ({})\n{}\n", c.name, c.persona));
    out.push(Stability::Dynamic, format!("\nNow {}\n", c.clock));
    if !c.body.is_empty() {
        out.push(Stability::Dynamic, format!("How your body feels: {}\n", c.body));
    }
    if !c.dealings.is_empty() {
        out.push(Stability::Dynamic, "\n# Your dealings and your people's standing (as the world keeps them)\n");
        for d in &c.dealings {
            out.push(Stability::Dynamic, format!("- {d}\n"));
        }
    }
    out.push(Stability::Character, "\n# People you know\n");
    if c.relations.is_empty() {
        out.push(Stability::Character, "(nobody yet)\n");
    }
    for r in &c.relations {
        out.push(Stability::Character, format!("- {r}\n"));
    }
    out.push(Stability::Dynamic, "\n# What comes to mind (recalled by what you perceive, what is happening and why; what you hold true, feel and intend; keys in parentheses)\n");
    if c.mind.is_empty() {
        out.push(Stability::Dynamic, "(nothing yet)\n");
    }
    for f in &c.mind {
        out.push(Stability::Dynamic, format!("- {f}\n"));
    }
    if !c.memories.is_empty() {
        out.push(Stability::Dynamic, "\n# Memories this brings back\n");
        for m in &c.memories {
            out.push(Stability::Dynamic, format!("- {m}\n"));
        }
    }
    out.push(Stability::Dynamic, "\n# Your stances on your mind now (usable as {\"believes\": key})\n");
    if c.judgments.is_empty() {
        out.push(Stability::Dynamic, "(none)\n");
    }
    for j in &c.judgments {
        out.push(Stability::Dynamic, format!("- {j}\n"));
    }
    if let Some(cues) = &c.cues {
        out.push(Stability::Dynamic, "\n# What you watch for (each makes you think when you perceive it)\n");
        if cues.is_empty() {
            out.push(Stability::Dynamic, "(nothing)\n");
        }
        for q in cues {
            out.push(Stability::Dynamic, format!("- {q}\n"));
        }
    }
    out.push(Stability::Character, "\n# Places you remember\n");
    if c.places.is_empty() {
        out.push(Stability::Character, "(none)\n");
    }
    for p in &c.places {
        out.push(Stability::Character, format!("- {p}\n"));
    }
    if !c.seen.is_empty() {
        out.push(Stability::Dynamic, "\n# Resources you have seen (not places: reach one with {\"at\": [x, y]})\n");
        for p in &c.seen {
            out.push(Stability::Dynamic, format!("- {p}\n"));
        }
    }
}

/// A body's needs and health at one moment, with how they are changing (per minute).
#[derive(Clone, Debug, Default)]
pub struct Body {
    pub hp: f32,
    pub max_hp: f32,
    pub hunger: f32,
    pub energy: f32,
    pub hp_rate: f32,
    /// The vitals row's numeric fields by name as read (`vitals`: every column, so a vital a
    /// world adds reaches the `status_of` law), and when; empty: the five numbers above, now.
    pub row: Vec<(String, f64)>,
    pub now_ms: u64,
    pub kind: String,
    pub stage: String,
    pub night: bool,
}

impl Body {
    /// The body as the `status_of` law reads it.
    pub fn facts(&self, sc: &living_rules::script::Scripts) -> living_rules::script::BodyFacts {
        let row = if self.row.is_empty() {
            vec![("hp".into(), self.hp as f64), ("max_hp".into(), self.max_hp as f64), ("hunger".into(), self.hunger as f64), ("energy".into(), self.energy as f64), ("hp_rate".into(), self.hp_rate as f64)]
        } else {
            self.row.clone()
        };
        let kind = if self.kind.is_empty() { "person" } else { &self.kind };
        let stage = if self.stage.is_empty() { "adult" } else { &self.stage };
        living_rules::script::BodyFacts::of(kind, stage, self.night, &row, sc.meters(), self.now_ms)
    }
}

/// The body as its owner feels it, in plain words and no numbers: the `felt` words of the
/// world's `status_of` law, the thresholds the authority's bodily alarms and the players'
/// screens use. Empty when the law gives none.
pub fn felt_body(b: &Body) -> String {
    let Some(sc) = compiled() else { return String::new() };
    sc.felt(&b.facts(&sc)).unwrap_or_else(|e| {
        log::warn!("felt_body: {e}");
        String::new()
    })
}

/// Each meter's felt word (`{"health": "unhurt", "hunger": "very hungry", …}`), from the same law.
pub fn felt_by_meter(b: &Body) -> Vec<(String, String)> {
    let Some(sc) = compiled() else { return Vec::new() };
    sc.felt_by_meter(&b.facts(&sc)).unwrap_or_default()
}

/// Whether it is night at `hour` by the world's `daylight` law.
pub fn is_night(hour: f32) -> bool {
    compiled().is_some_and(|sc| sc.is_night(hour))
}

/// The fast lane's system prompt (docs/FAST_LANE.md): the person, the world's rules (physics) and
/// the graph grammar, and the four answers it may give. No acts, no dealings, no tactics: what to
/// do is the character's own. In the frame the service runs under (`LIVING_FAST_FRAME`).
#[cfg(test)]
pub fn fast_system() -> String {
    fast_system_v(fast_frame())
}

/// Which frame the fast lane's prompt is written in (`LIVING_FAST_FRAME`, docs/FAST_LANE_FRAME.md):
/// `balanced` (the default since battle-frame) shows the ways of answering a fight alike, keeps
/// the fight one has beneath any line one adds, and tells the asker's own felt body; `first` is
/// the frame every trial before battle-frame ran, byte for byte, kept for replays and comparisons.
/// It changes no rule, no reply the mind accepts, and nothing outside the fast lane's own prompt;
/// with the world's `fast_lane_on` off (the shipped law) no fast prompt is ever sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FastFrame {
    First,
    Balanced,
}

impl FastFrame {
    pub fn parse(v: Option<&str>) -> Result<FastFrame, String> {
        match v.map(str::trim) {
            None | Some("") | Some("balanced") => Ok(FastFrame::Balanced),
            Some("first") => Ok(FastFrame::First),
            Some(other) => Err(format!("LIVING_FAST_FRAME={other}: expected first or balanced")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            FastFrame::First => "first",
            FastFrame::Balanced => "balanced",
        }
    }
}

static FAST_FRAME: std::sync::OnceLock<FastFrame> = std::sync::OnceLock::new();

/// The fast frame this service runs under, read once from `LIVING_FAST_FRAME` (main checks it at start).
pub fn fast_frame() -> FastFrame {
    *FAST_FRAME.get_or_init(|| FastFrame::parse(std::env::var("LIVING_FAST_FRAME").ok().as_deref()).unwrap_or(FastFrame::Balanced))
}

/// The fast system prompt in frame `f`.
pub fn fast_system_v(f: FastFrame) -> String {
    match f {
        FastFrame::First => fast_system_in(frame()),
        FastFrame::Balanced => fast_balanced_frame(frame()) + "\n\n" + &*world_rules() + "\n\n" + grammar().as_str(),
    }
}

/// The balanced frame's ways of answering a fight, side by side, each as short as the others:
/// keeping, and one line put first in the `combat` branch for each of the other five. Each line
/// is a legal graph node (test `the_balanced_frame_shows_six_ways_alike`); its numbers show the
/// form only. These lines are the only fight-specific text the balanced frame adds.
pub const FAST_WAYS: [(&str, &str); 6] = [
    ("keep it as it is", "{\"keep\": true, \"thought\": \"...\"}"),
    ("adjust your timing", "{\"if\": {\"doing\": {\"is\": \"hostile\", \"phase\": \"about to release\", \"at_me\": true}}, \"then\": {\"do\": \"block\"}}"),
    ("change whom you fight", "{\"if\": {\"sees\": \"attacker\"}, \"then\": {\"do\": \"strike\", \"target\": \"attacker\"}}"),
    ("press an opening", "{\"if\": {\"doing\": {\"phase\": \"recovering\", \"within\": 2.5}}, \"then\": {\"do\": \"strike\", \"target\": \"attacker\", \"run\": true}}"),
    ("make room and re-enter", "{\"if\": {\"count\": {\"of\": \"person\", \"within\": 3, \"at_least\": 3}}, \"then\": {\"do\": \"back_off\", \"target\": \"attacker\", \"distance\": 4}}"),
    ("break contact", "{\"if\": {\"health\": {\"below\": 20}}, \"then\": {\"do\": \"flee\", \"target\": \"attacker\"}}"),
];

/// The balanced fast frame's own text (`LIVING_FAST_FRAME=balanced`): the first frame's text with keeping
/// listed first, the triggering event set apart from what else is perceived, the fight one has
/// kept beneath an added line, and the six ways of [`FAST_WAYS`]. Under `prompt_parity`,
/// `"about to release"` degrades to the visible `"winding up"` phase a player sees.
fn fast_balanced_frame(frame: Frame) -> String {
    fast_balanced_frame_for(frame, prompt_parity())
}

fn fast_balanced_frame_for(frame: Frame, parity: bool) -> String {
    let ways: Vec<String> = FAST_WAYS
        .iter()
        .map(|(name, line)| {
            if parity {
                format!("- {name}: {}", line.replace("\"about to release\"", "\"winding up\""))
            } else {
                format!("- {name}: {line}")
            }
        })
        .collect();
    shared(format!(
        "{} Stay in character: your personality, values, relationships and memories are yours. \
Something has just happened to you (see Why now). Why now is that one event as you perceived it; What has just happened, and How you are now when it is given, are what else you perceive. \
Your body goes on doing what your top level and your routines say while you think; \
what you answer changes them from the next moment on, not the moment that is passing. \
Your `combat` branch stays as it is unless you change it. \
You may keep everything as it is, rewrite your `combat` branch, rewrite one of the routines listed under Your routines, or switch your `combat` branch to one of them. \
A change can be one line put first in your `combat` branch, with the lines it has now (under Your top level) written out again beneath it: \
{{\"first\": [the new line, then your branch's own lines]}}. \
Six ways, side by side, each as short as the others; none is the right one, the numbers only show the form, and which fits is yours to judge from who you are and what you perceive:\n{}\n\
Use only what you have perceived and what you know how to do. Refer to people by the ids you see in your acts and your memory; the ids are handles, never words: when you speak, name people by their name or as you would describe them. Reply with ONE JSON object, one of:\n\
{{\"keep\": true, \"thought\": \"one sentence, in your words\"}}\n\
{{\"patch\": {{\"label\": \"combat\", \"graph\": {{...}}}}, \"thought\": \"...\"}}\n\
{{\"routine\": {{\"name\": \"one of your routines\", \"graph\": {{...}}}}, \"thought\": \"...\"}}\n\
{{\"switch\": \"one of your routines\", \"thought\": \"...\"}}",
        opening(frame, THINK_OPENING),
        ways.join("\n"),
    ))
}

/// The fast lane's frame text alone, in fast frame `f`: the system prompt is this, then the
/// world's rules and the graph grammar, the same bytes in either frame.
pub fn fast_frame_text(f: FastFrame, frame: Frame) -> String {
    match f {
        FastFrame::First => fast_first_frame(frame),
        FastFrame::Balanced => fast_balanced_frame(frame),
    }
}

fn fast_system_in(frame: Frame) -> String {
    fast_first_frame(frame) + "\n\n" + &*world_rules() + "\n\n" + grammar().as_str()
}

fn fast_first_frame(frame: Frame) -> String {
    shared(format!(
        "{} Stay in character: your personality, values, relationships and memories are yours. \
Something has just happened to you (see Why now). Your body goes on doing what your top level and your routines say while you think; \
what you answer changes them from the next moment on, not the moment that is passing. \
You may rewrite your `combat` branch, rewrite one of the routines listed under Your routines, switch your `combat` branch to one of them, or keep everything as it is. \
Use only what you have perceived and what you know how to do. Refer to people by the ids you see in your acts and your memory; the ids are handles, never words: when you speak, name people by their name or as you would describe them. Reply with ONE JSON object, one of:\n\
{{\"patch\": {{\"label\": \"combat\", \"graph\": {{...}}}}, \"thought\": \"one sentence, in your words\"}}\n\
{{\"routine\": {{\"name\": \"one of your routines\", \"graph\": {{...}}}}, \"thought\": \"...\"}}\n\
{{\"switch\": \"one of your routines\", \"thought\": \"...\"}}\n\
{{\"keep\": true, \"thought\": \"...\"}}",
        opening(frame, THINK_OPENING),
    ))
}

/// The fast lane's user prompt: who the character is (with its own moves' timings), its top
/// level and its routines, then why now (the event as perceived) and what has just happened.
/// Ordered from the most to the least stable between one character's fast calls, so a
/// provider's prefix cache can reuse the person, the plan and the routines across the calls of
/// one fight (docs/FAST_LANE.md); the content is the same in any order.
pub fn fast_user(reason: &str, persona: &str, experiences: &[String], plan: &str, outline: &str, repertoire: &str) -> String {
    let mut out = format!("# Who you are\n{persona}\n\n# Your top level (plan: {plan})\n{outline}\n");
    if !repertoire.is_empty() {
        out.push_str(&format!("\n# Your routines\n{repertoire}\n"));
    }
    out.push_str(&format!("\n# Why now\n{reason}\n\n# What has just happened (oldest first)\n"));
    for e in experiences {
        out.push_str(&format!("- {e}\n"));
    }
    out
}

/// The fast user prompt in frame `f`. The first frame's is [`fast_user`] exactly. The balanced
/// frame's adds, last, how the asker's body feels now (`felt`, the words its think prompt has
/// under "How your body feels"), when the mind knows it: its own body, nothing of anyone else.
pub fn fast_user_v(f: FastFrame, reason: &str, persona: &str, experiences: &[String], plan: &str, outline: &str, repertoire: &str, felt: &str) -> String {
    let mut out = fast_user(reason, persona, experiences, plan, outline, repertoire);
    if f == FastFrame::Balanced && !felt.trim().is_empty() {
        out.push_str(&format!("\n# How you are now\nHow your body feels: {}\n", felt.trim()));
    }
    out
}

pub fn deliberate_user(c: &Ctx, scene: &str, graph_outline: &str, plan: &str, reason: &str, repertoire: &str) -> Segments {
    let scene = &*model_scene(scene);
    let mut out = Segments::default();
    out.push(Stability::Dynamic, format!("\n# Why you are thinking now\n{reason}\n\n"));
    common(c, &mut out);
    out.push(Stability::Dynamic, "\n# Recent experiences (oldest first)\n");
    for e in &c.experiences {
        out.push(Stability::Dynamic, format!("- {e}\n"));
    }
    out.push(Stability::Dynamic, format!("\n# What you perceive right now\n{scene}\n"));
    out.push(Stability::Dynamic, format!("\n# Your top level (plan: {plan})\n{graph_outline}\n"));
    if !repertoire.is_empty() {
        out.push(Stability::Character, format!("\n# Your routines\n{repertoire}\n"));
    }
    out
}

pub fn consolidate_user(c: &Ctx, projects: &str) -> String {
    let mut out = Segments::default();
    common(c, &mut out);
    projects_section(&mut out, projects);
    out.push(Stability::Dynamic, "\n# New experiences to integrate (oldest first; [experience id] time text)\n");
    for e in &c.experiences {
        out.push(Stability::Dynamic, format!("- {e}\n"));
    }
    out.render()
}

// ---- animal minds ----------------------------------------------------------------------

pub fn animal_think_system(kind: &str, nature: &str) -> String {
    shared(format!(
        "You are the mind of the {kind} described under # Who you are. {nature}\n\
Feel the moment as the animal does. Answer with ONE JSON object of two short strings, in plain simple words: \
{{\"feeling\": \"what you sense and feel right now\", \"impulse\": \"what you want to do now, and what you avoid\"}}"
    ))
}

pub fn animal_think_user(name: &str, kind: &str, temperament: &str, mind: &[String], experiences: &[String], scene: &str, reason: &str) -> String {
    let scene = &*model_scene(scene);
    let (scene, smells) = split_smells(scene);
    let mut out = Segments::default();
    out.push(Stability::Character, format!("# Who you are\n{name}, a {kind}.\nYour temperament: {temperament}.\n"));
    out.push(Stability::Dynamic, "# What you associate\n");
    if mind.is_empty() {
        out.push(Stability::Dynamic, "(nothing yet)\n");
    }
    for m in mind {
        out.push(Stability::Dynamic, format!("- {m}\n"));
    }
    out.push(Stability::Dynamic, "\n# What just happened\n");
    for e in experiences {
        out.push(Stability::Dynamic, format!("- {e}\n"));
    }
    out.push(Stability::Dynamic, format!("\n# Around you now\n{scene}\n"));
    if !smells.is_empty() {
        out.push(Stability::Dynamic, "\n# What you smell, out of sight\n");
        for s in &smells {
            out.push(Stability::Dynamic, format!("- {s}\n"));
        }
    }
    out.push(Stability::Dynamic, format!("\n# Why you stir\n{reason}\n"));
    out.render()
}

/// An animal choosing among a few things it can do (`LIVING_ANIMAL_MINDS=choose`): one call in
/// place of an impulse and a compiled graph.
pub fn animal_choose_system(kind: &str, nature: &str) -> String {
    shared(format!(
        "You are the mind of the {kind} described under # Who you are. {nature}\n\
Feel the moment as the animal does, then pick one of the numbered options under # What you can do now, and how strongly you mean it \
(\"low\", \"mid\" or \"high\"). Your instincts keep working underneath whatever you pick. \
Answer with ONE JSON object: {{\"feeling\": \"what you sense and feel, in plain simple words\", \"pick\": the option's number, \"strength\": \"low|mid|high\"}}"
    ))
}

/// What an animal choosing is told: what it would be told to feel an impulse, and the
/// options. It decides for itself alone (docs/PACK_MIND.md: the `pack` switch is retired).
pub fn animal_choose_user(think_user: String, options: &[String]) -> String {
    let mut out = think_user;
    out.push_str("\n# What you can do now\n");
    for (i, o) in options.iter().enumerate() {
        out.push_str(&format!("{i}. {o}\n"));
    }
    out
}

/// A scene without its smelled creatures, and those as the animal senses them
/// ("You smell a deer to the northeast, far, about 40 tiles.").
fn split_smells(scene: &str) -> (String, Vec<String>) {
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(scene) else { return (scene.to_string(), Vec::new()) };
    let Some(list) = v.as_object_mut().and_then(|o| o.remove(living_rules::species::SMELLED)) else { return (scene.to_string(), Vec::new()) };
    let lines = list
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| format!("You smell a {} to the {}, {}.", c["kind"].as_str().unwrap_or("creature"), c["dir"].as_str().unwrap_or("distance"), c["dist"].as_str().unwrap_or("far")))
        .collect();
    (v.to_string(), lines)
}

/// What an animal's graph compiler is told about its body's smell.
pub fn scent_help(sp: &living_rules::species::Species) -> String {
    let Some(s) = sp.scent.as_ref().filter(|s| !s.kinds.is_empty()) else { return String::new() };
    let example = &s.kinds[0];
    format!(
        "SMELL: it smells {} within about {:.0} tiles, beyond sight; the scene lists them under \"{}\" (kind, rough direction and distance, id). \
A skill's creature target ({{\"nearest\": \"{example}\"}} or {{\"id\": n}}) is the nearest one seen or, when none is seen, the nearest one smelled: \
{{\"do\": \"goto\", \"target\": {{\"nearest\": \"{example}\"}}}} follows the scent and flee moves away from it (attacking still needs reach). \
\"sees\", \"near\", \"count\" and \"health_of\" are sight only; {{\"smells\": T}} holds while T is within smell, e.g. {{\"if\": {{\"smells\": {{\"nearest\": \"{example}\"}}}}, \"then\": N}}.",
        s.kinds.join(", "),
        s.radius,
        living_rules::species::SMELLED
    )
}

pub fn animal_compile_system(kind: &str, skills: &str, signals: &str, scent: &str, max_nodes: usize) -> String {
    shared(format!(
        "You turn the current impulse of a {kind} into what it does now. Its instincts (routines for staying safe, feeding, \
resting, mating, keeping with its kind and roaming, weighed by a top level of desires) are inherited: they change over \
generations, not by one animal's impulse, and they keep working underneath. The impulse is one more pull among them, \
lasting about a minute. Do not add plans, knowledge or wisdom the animal does not have, and keep the graph short \
(at most {max_nodes} nodes). The {kind} cannot speak; it communicates only with its signals: {signals} \
(as {{\"do\": \"signal\", \"item\": name}}).\n\n{}\n{scent}\n\n\
Reply with ONE JSON object: {{\"intent\": {{\"weight\": 0.1-1.5, \"graph\": {{...what the impulse makes it do...}}}} \
(weighed among its desires, whose weights its top level shows: an intent weighed above its safety desire outweighs fleeing danger while it lasts), \
or {{\"graph\": \"keep\"}} when the impulse needs nothing its instincts don't already do}}",
        grammar_with(skills, false)
    ))
}

pub fn animal_compile_user(name: &str, kind: &str, impulse: &str, feeling: &str, scene: &str, top: &str, routines: &str) -> String {
    let scene = &*model_scene(scene);
    let mut out = Segments::default();
    out.push(Stability::Character, format!("{name} the {kind}\n"));
    out.push(Stability::Character, format!("\n\nIts routines (how each has gone):\n{routines}"));
    out.push(Stability::Dynamic, format!("\nImpulse: {impulse}\nFeeling: {feeling}\n\nAround it now:\n{scene}\n\nIts top level (what it weighs):\n{top}"));
    out.render()
}

pub fn animal_consolidate_system(kind: &str, nature: &str) -> String {
    shared(format!(
        "You are the memory of the {kind} described under # Who you are. {nature}\n\
Animals remember through blunt associations: where food or danger was, which creatures hurt or fed you, who belongs to your \
herd or pack, smells and sounds and what followed them. Record only a few such associations as graph edits. There is no life \
story: identity is only temperament and mood, which shift a little after strong experiences (more fearful after being hurt, \
bolder after success). Keys: \"self\", \"person:<id>\", \"kind:<wolf|deer|person|...>\", \"place:<name>\"; the ids of your own kind are in the text.\n\
Reply with ONE JSON object: {{\"summary\": \"...\", \"nodes\": [...], \"edges\": [{{\"from\", \"rel\", \"to\", \"confidence\", \"because\": [ids]}}], \
\"retract\": [...], \"relations\": [{{\"id\": creature id, \"trust\", \"affinity\", \"label\": \"pack|herd|mate|threat|prey|...\", \"because\": [experience ids]}}], \
\"judgments\": [{{\"key\": \"ford_smells_of_wolves\", \"value\": 0.0-1.0, \"why\": \"...\", \"because\": [experience ids]}}], \"places\": [{{\"name\", \"x\", \"y\"}}], \
\"identity\": null or {{\"traits\": {{...}}, \"mood\": \"...\", \"why\": \"...\"}}}}"
    ))
}

/// A conversation turn: no world rules or graph grammar, just the person, the other and the talk.
pub fn talk_system() -> String {
    talk_system_in(frame())
}

fn talk_system_in(frame: Frame) -> String {
    shared(format!(
        "{} \
This is your turn in a conversation. Talk as yourself, in your own voice, usually a sentence or two: answer what was just said, \
or say what you actually want to say — what you think or feel, something you remember, a question, a proposal, a refusal, a joke. \
Real conversations are short and have a point. As soon as something is settled between you (you agreed on something, \
one of you declined, someone will think it over, or there is simply nothing more to say), say so in \"settled\": that line closes \
the conversation for now; don't restate what was already agreed or keep saying goodbye. You don't have to answer everything: \
silence (say null) is fine. {} An ongoing movement such as follow belongs in a behavior graph, outside this turn’s one-off acts. Refer to people by the ids you see in your acts and your memory; the ids are handles, never words: when you speak, name people by their name or as you would describe them. Reply with ONE JSON object: {{\"thought\": \"what you privately make of this (one sentence)\", \
\"say\": \"your words\" or null, \"to\": id of who you speak to, {}\
\"acts\": [] or deliberate acts you carry out now, e.g. {{\"do\": \"conceive\", \"target\": {{\"id\": id of who you speak to}}}} once you both want a child together, \
{{\"do\": \"accept\", \"target\": {{\"id\": id of who you speak to}}, \"offer\": id of their offer}} to take a trade they offered (\"record\": id of their proposal, for terms), \
{{\"do\": \"decline\", \"target\": {{\"id\": id of who you speak to}}, \"offer\": id of their offer}} to say no (or \"record\" for terms, \"bond\" for a family offer — or to withdraw your own family offer), {{\"do\": \"give\", \"target\": {{\"id\": id of who you speak to}}, \"item\": \"berries\", \"qty\": 2}}, \
{{\"do\": \"offer\", \"target\": {{\"id\": id of who you speak to}}, \"item\": \"fish\", \"qty\": 2, \"want\": \"wood\", \"want_qty\": 3}}, {{\"do\": \"teach\", \"target\": {{\"id\": id of who you speak to}}, \"item\": \"fire\"}}, \
{{\"do\": \"host\", \"target\": {{\"id\": id of who you speak to}}}} to take them in as your household's guest until morning \
(words change nothing in the world by themselves: what you agree to do now, do here; you will learn how it went), \
\"settled\": null while the matter is still open, or what is now settled, in a few words (e.g. \"meet at the ford at dawn\", \"she will think about it\", \"I refused\", \"nothing more to say\"), \
\"until\": null or when to take it up again (\"dawn\", \"morning\", \"noon\", \"evening\", \"night\", \"tomorrow\" or an hour 0-23), \
\"end\": true if this is your last word for now}}{}",
        opening(frame, TALK_OPENING),
        SPEECH_AND_ACTION,
        ways_text(),
        match talk_acts() {
            a if a.is_empty() => String::new(),
            a => format!("\nOther acts you may carry the same way (\"target\": {{\"id\": id of who you speak to}}), as the world's rules describe them:\n{a}"),
        }
    ))
}

/// What a conversation turn is told.
pub struct TalkUser<'a> {
    pub name: &'a str,
    pub identity: &'a str,
    pub pacing: &'a str,
    pub other: &'a str,
    pub other_id: u32,
    /// The other's body as the listener perceives or remembers it ("a woman"; body-sex), or "".
    pub other_body: &'a str,
    pub feeling: &'a str,
    pub mind: &'a [String],
    pub memories: &'a [String],
    pub lately: &'a [String],
    pub earlier: Option<&'a str>,
    pub scene: &'a str,
    /// How one's body feels (`felt_body`); empty when unknown.
    pub body: &'a str,
    pub conversation: &'a [String],
    pub heard: &'a str,
    /// How it was said, when that matters for the answer (a whisper, a call from afar).
    pub how: &'a str,
    /// Standing proposals between the two, what one carries and knows (for acts).
    pub between: &'a [String],
    /// The places one knows and the resources one remembers (`Minds::places`), with the way
    /// from where one stands when that is known (`placed`); empty: no section (talk-places).
    pub places: &'a [String],
    /// The resources one remembers seeing, likewise with the way (not places; truthful-refusals).
    pub seen: &'a [String],
    pub placed: bool,
    /// What came of one's own last words when the other could not have heard them (the
    /// authority's `silence`, verbatim; reply-timing): told in place of a line to answer.
    pub missed: Option<&'a str>,
}

pub fn talk_user(t: &TalkUser) -> String {
    let (other, other_id) = (t.other, t.other_id);
    let mut out = Segments::default();
    out.push(Stability::Shared, "Your turn. Respond with the JSON object.\n\n");
    let body = if t.other_body.is_empty() { String::new() } else { format!(", {}", t.other_body) };
    out.push(Stability::Character, format!("# Who you are\n{}\n{}\n\n# How you talk\n{}\n\n# You and {other} (#{other_id}{body})\n{}\n", t.name, t.identity, t.pacing, t.feeling));
    if !t.mind.is_empty() || !t.memories.is_empty() {
        out.push(Stability::Dynamic, "\n# What comes to mind\n");
        for b in t.mind {
            out.push(Stability::Dynamic, format!("- {b}\n"));
        }
        for m in t.memories {
            out.push(Stability::Dynamic, format!("- you remember: {m}\n"));
        }
    }
    if !t.lately.is_empty() {
        out.push(Stability::Dynamic, format!("\n# Lately, involving {other}\n"));
        for e in t.lately {
            out.push(Stability::Dynamic, format!("- {e}\n"));
        }
    }
    if let Some(e) = t.earlier {
        out.push(Stability::Dynamic, format!("\n# Before this\n{e}\n"));
    }
    out.push(Stability::Dynamic, format!("\n# Now\n{}\n", t.scene));
    if !t.body.is_empty() {
        out.push(Stability::Dynamic, format!("How your body feels: {}\n", t.body));
    }
    for b in t.between {
        out.push(Stability::Dynamic, format!("- {b}\n"));
    }
    if !t.places.is_empty() {
        out.push(Stability::Dynamic, if t.placed { "\n# Places you know, from where you stand\n" } else { "\n# Places you know\n" });
        for p in t.places {
            out.push(Stability::Dynamic, format!("- {p}\n"));
        }
    }
    if !t.seen.is_empty() {
        out.push(Stability::Dynamic, if t.placed { "\n# Resources you have seen, from where you stand\n" } else { "\n# Resources you have seen\n" });
        for p in t.seen {
            out.push(Stability::Dynamic, format!("- {p}\n"));
        }
    }
    out.push(Stability::Dynamic, "\n# The conversation so far\n");
    for l in t.conversation {
        out.push(Stability::Dynamic, format!("{l}\n"));
    }
    match t.missed {
        Some(m) => out.push(Stability::Dynamic, format!("\n# What came of your last words\n{m}")),
        None => {
            out.push(Stability::Dynamic, format!("\n# What you are answering\n{other}: “{}”", t.heard));
            if !t.how.is_empty() {
                out.push(Stability::Dynamic, format!("\n{}", t.how));
            }
        }
    }
    out.render()
}

#[cfg(test)]
mod tests {
    /// The mind service compiles the world's `script` row alone, without `law_override`
    /// (docs/LAW_OVERRIDE.md): every law it reads must be one whose change installs the script
    /// again with the value written at its end. A law the mind reads made value-only would leave
    /// the minds on its old value until the next install.
    #[test]
    fn the_laws_minds_read_change_by_an_install() {
        let read = ["cues_on", "cue_cooldown_s", "cue_gap_s", "speech_truth", "stranger_by_name", "relation_fight_on", "think_framing", "prompt_parity", "fast_lane_inflight", "heed_on"];
        for l in read {
            assert!(living_rules::script::VALUE_ONLY.iter().all(|(n, _)| *n != l), "{l} is value-only: the mind service must lay `law_override` over its script first");
        }
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        let src: String = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "rs")).map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
        let mut asked: Vec<&str> = src.match_indices(".laws().").map(|(i, m)| &src[i + m.len()..]).map(|t| &t[..t.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(t.len())]).collect();
        asked.extend(src.match_indices("l.cue_").map(|(i, _)| &src[i + 2..]).map(|t| &t[..t.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(t.len())]));
        for l in asked.into_iter().filter(|l| !l.is_empty() && !l.ends_with('_')) {
            assert!(read.contains(&l), "the minds read `{l}`: add it to this list once it is checked");
        }
    }

    /// Every speaking mind is told, in the same words, that the `#<id>` handles are for acts and
    /// memory and never spoken (fix-spoken-ids: r2e's minds said three lines with them).
    #[test]
    fn every_speaking_mind_is_told_ids_are_never_spoken() {
        for (purpose, text) in [("think", think_system()), ("deliberate", deliberate_system()), ("fast", fast_system()), ("fast first", fast_system_v(FastFrame::First)), ("talk", talk_system())] {
            assert_eq!(text.matches(IDS_NOT_SPOKEN).count(), 1, "{purpose}");
        }
        assert!(!IDS_NOT_SPOKEN.contains('#'), "one general sentence, no example");
    }

    /// The grammar's `doing` example names no skill a reader may never face (a mind copied
    /// "strike" against a foe whose blow is `attack`; r2c): a kind word, and `is` is said to take
    /// what a creature's `visibly`.is shows. Matching is unchanged.
    /// A turn on a line the other could not have heard is told the authority's words verbatim
    /// in place of a line to answer (reply-timing), with no advice.
    #[test]
    fn a_missed_line_is_told_in_the_authoritys_words() {
        let silence = "Fern is too far away: they could not have heard you.";
        let t = |missed| {
            talk_user(&TalkUser {
                name: "Agnes", identity: "", pacing: "", other: "Fern", other_id: 7, other_body: "", feeling: "", mind: &[], memories: &[], lately: &[], earlier: None,
                scene: "Now.", body: "", conversation: &["You: “Morning!”".into()], heard: "Hello Agnes", how: "", between: &[], places: &[], seen: &[], placed: false, missed,
            })
        };
        let missed = t(Some(silence));
        assert!(missed.ends_with(&format!("# What came of your last words\n{silence}")), "{missed}");
        assert!(!missed.contains("# What you are answering"));
        let answering = t(None);
        assert!(answering.contains("# What you are answering\nFern: “Hello Agnes”") && !answering.contains("came of your last words"));
    }

    #[test]
    fn the_doing_example_uses_a_kind_word() {
        let g = grammar();
        let line = g.lines().find(|l| l.contains("{\"doing\":")).expect("the doing condition is in the grammar");
        assert!(line.contains("\"is\": \"hostile\""), "{line}");
        assert!(!line.contains("\"is\": \"strike\""), "{line}");
        assert!(line.contains("what a creature's \"visibly\".is shows in your scene"), "{line}");
    }
    #[test]
    fn the_skill_reference_states_combat_timings() {
        let s = living_rules::script::Scripts::new(include_str!("../../scripts/skills.rhai")).unwrap();
        let t = timings_of(&s);
        assert!(t["strike"].contains("winds up 350 ms") && t["strike"].contains("250 ms to recover") && t["strike"].contains("ready again 650 ms"), "{}", t["strike"]);
        assert!(t["dodge"].starts_with("a dash at once") && t["dodge"].contains("ready again 900 ms"), "{}", t["dodge"]);
        assert!(t["block"].starts_with("raised at once and held up to 8 s"), "{}", t["block"]);
        assert!(t["bowshot"].contains("flies 30 m/s") && t["firebolt"].contains("ready again 4 s"), "{} / {}", t["bowshot"], t["firebolt"]);
        assert!(!t.contains_key("yield") && !t.contains_key("tend") && !t.contains_key("threaten"), "only timed skills: {:?}", t.keys().collect::<Vec<_>>());
        assert!(t.values().all(|w| !w.contains("then 0 ms")), "{t:?}");
        // A character's own moves only, by the techniques it knows; the shared reference has none.
        let archer = own_timings_of(None, |t| t != "fire_bolt");
        assert!(archer.contains("- bowshot: winds up 300 ms") && archer.contains("- strike: winds up 350 ms"), "{archer}");
        assert!(!archer.contains("- firebolt:"), "fire bolt's timing for one who does not know it: {archer}");
        let caster = own_timings_of(None, |_| true);
        assert!(caster.contains("- firebolt: winds up 450 ms"), "{caster}");
        assert!(!skills_help().contains("timing") && !skills_help().contains("winds up 350"), "the shared reference states no timings");
    }

    #[test]
    fn talk_examples_show_every_shown_act() {
        // talk_acts() leaves these out as already shown; a name missing from the examples is an
        // act a conversation turn never offers (host was, until fix-host-example).
        let system = super::talk_system();
        for name in super::TALK_SHOWN {
            assert!(system.contains(&format!("\"do\": \"{name}\"")), "{name} is not shown in the talk turn's examples");
        }
    }

    #[test]
    fn the_body_is_felt_in_words() {
        use super::{felt_body, Body};
        let b = |hp: f32, hunger: f32, energy: f32, hp_rate: f32| felt_body(&Body { hp, max_hp: 100.0, hunger, energy, hp_rate, ..Default::default() });
        assert_eq!(b(100.0, 30.0, 60.0, 0.0), "not hungry, rested, unhurt");
        assert_eq!(b(30.0, 82.0, 8.0, -0.5), "very hungry, exhausted, badly wounded, walking slower; you are growing weaker");
        assert_eq!(b(70.0, 10.0, 90.0, 0.4), "well fed, well rested, a little hurt; your wounds are mending");
        assert_eq!(b(10.0, 99.0, 0.0, -2.0), "starving, your body wasting away, utterly spent, barely alive, walking slower; you are growing weaker");
        assert!(!b(55.0, 60.0, 40.0, 0.0).chars().any(|c| c.is_ascii_digit()));
        // Breath, from the vitals row as the service reads it: out of breath below 20 (after a
        // run or a fight), the status law's words; nothing said above.
        let winded = |s: f64| {
            let row = vec![("hp".to_string(), 100.0), ("max_hp".to_string(), 100.0), ("hunger".to_string(), 30.0), ("energy".to_string(), 60.0), ("at_ms".to_string(), 1000.0),
                           ("stamina".to_string(), s), ("stamina_max".to_string(), 100.0), ("stamina_rate".to_string(), 25.0), ("stamina_from_ms".to_string(), 5000.0)];
            felt_body(&Body { hp: 100.0, max_hp: 100.0, hunger: 30.0, energy: 60.0, row, now_ms: 2000, kind: "person".into(), stage: "adult".into(), ..Default::default() })
        };
        assert!(winded(5.0).contains("out of breath"), "{}", winded(5.0));
        assert!(!winded(60.0).contains("out of breath"), "{}", winded(60.0));
    }

    #[test]
    fn animals_are_told_what_they_smell() {
        let scene = serde_json::json!({"you": {"id": 1}, "creatures": [], living_rules::species::SMELLED: [{"kind": "deer", "id": 7, "dir": "northeast", "dist": "far, about 40 tiles"}]}).to_string();
        let text = super::animal_think_user("Grey", "wolf", "alert", &[], &[], &scene, "hungry");
        assert!(text.contains("You smell a deer to the northeast, far, about 40 tiles."), "{text}");
        assert!(!text.contains(living_rules::species::SMELLED), "{text}");
        let species = living_rules::species::parse(include_str!("../../seeds/species.json")).unwrap();
        let wolf = super::scent_help(&species["wolf"]);
        assert!(wolf.contains("deer, wolf") && wolf.contains("{\"smells\": {\"nearest\": \"deer\"}}"), "{wolf}");
        assert!(super::scent_help(&species["person"]).is_empty());
    }
    use super::*;

    fn context(name: &str) -> Ctx<'_> {
        Ctx {
            name,
            clock: format!("dynamic-clock-{name}"),
            body: String::new(),
            persona: format!("persona-{name}"),
            relations: vec![format!("relation-{name}")],
            mind: vec![format!("dynamic-recall-{name}")],
            memories: vec![format!("dynamic-memory-{name}")],
            judgments: vec![format!("dynamic-stance-{name}")],
            places: vec![format!("place-{name}")],
            seen: vec![format!("dynamic-seen-{name}")],
            experiences: vec![format!("dynamic-experience-{name}")],
            dealings: vec![format!("dynamic-dealing-{name}")],
            cues: None,
        }
    }

    /// The cue field's examples and its schema name no one and no duty: what a mind watches
    /// for is its own (docs/ATTENTION.md).
    #[test]
    fn the_heed_grammar_names_no_one() {
        let f = HEED_GRAMMAR.to_lowercase();
        for w in ["attacker", "enemy", "stranger", "guard", "duty", "role", "should", "best", "must", "flank", "ambush", "protect", "kill"] {
            // The grammar's own words (a relation, the `attacker` condition) appear once each.
            let in_grammar = matches!(w, "stranger" | "enemy" | "attacker");
            let n = f.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(|x| *x == w).count();
            assert!(n <= usize::from(in_grammar), "`{w}` appears {n} times in the heed grammar");
        }
        assert!(f.contains("<a kind>") && f.contains("<your words>"));
    }

    #[test]
    fn the_body_section_shows_the_brief_the_leaf_and_a_body_not_answering() {
        let scene = r#"{"creatures":[],"_body":{"brief":{"revision":3,"goal":"engage","target":21,"stance":"even","risk":0.4,"style":0.5,"rationale":"keep the spear's distance","left_s":42.0,"expired":false},"leaf":{"node":4,"label":"delegate to the body: engage → #21 (with strike)","since_s":7.0},"controlled":false}}"#;
        let b = body_section(scene);
        assert!(b.contains("revision 3") && b.contains("engage, about #21") && b.contains("42 s left"), "{b}");
        assert!(b.contains("keep the spear's distance") && b.contains("for 7 s") && b.contains("not answering"), "{b}");
        // The scene the model reads has no `_body` of its own; no `_body`, no section.
        assert!(!model_scene(scene).contains("_body"));
        assert!(body_section(r#"{"creatures":[]}"#).is_empty());
    }

    #[test]
    fn the_heed_section_shows_capacity_rules_and_the_refusal() {
        let scene = r#"{"_heed":{"capacity":11,"by":"your own policy","rules":["whoever goes for me","my own"],"notes":["rule 2: held 60 s"],"refused":"rule 1: `dragon` is not a kind of creature"},"creatures":[],"you":{"id":1}}"#;
        let h = heed_section(scene);
        assert!(h.contains("# Whom you keep track of") && h.contains("About 11 others") && h.contains("by your own policy: whoever goes for me; my own"), "{h}");
        assert!(h.contains("Noted on your heed: rule 2: held 60 s") && h.contains("refused, so the one before stays: rule 1: `dragon`"), "{h}");
        assert!(!model_scene(scene).contains("_heed"), "the note is a section, never part of the scene");
        assert!(heed_section(r#"{"creatures":[]}"#).is_empty());
        // Without the law (no compiled rules here), the think system prompt has no heed at all.
        assert!(!think_system().contains("heed"));
    }

    #[test]
    fn a_scenes_stage_mark_never_reaches_a_model() {
        // Heed (docs/ATTENTION_BUDGET.md v2.1 point 4): the authority counts players in a mind's
        // throng under `_stage` for the level of detail; no prompt shows it.
        let scene = r#"{"_stage":{"throng_players":2},"creatures":[],"throngs":[{"about":5,"dir":"east"}],"you":{"id":1}}"#;
        let shown = model_scene(scene);
        assert!(!shown.contains("_stage") && !shown.contains("throng_players") && shown.contains("throngs"), "{shown}");
        assert!(!think_user(&context("Ivo"), scene, "", "", "", "").contains("throng_players"));
        // A scene without one passes through untouched.
        let plain = r#"{"creatures":[{"id":9}],"you":{"id":1}}"#;
        assert!(matches!(model_scene(plain), std::borrow::Cow::Borrowed(s) if s == plain));
    }

    #[test]
    fn cue_examples_name_no_one() {
        let field = notice_field_for(600.0, 60.0).to_lowercase();
        let examples = CUE_EXAMPLES.to_lowercase();
        assert!(field.contains(&examples));
        for w in ["stranger", "newcomer", "arriv", "visitor", "outsider", "foreigner", "guest", "intruder", "guard", "keeper", "watchman", "sentry", "gate", "door", "role", "duty", "clerk", "tally", "ledger", "book", "creditor", "debtor", "fisher", "counting"] {
            assert!(!field.contains(w), "the cue field mentions \"{w}\": {field}");
        }
        assert!(!examples.contains("unknown"), "no example watches for people one does not know");
        assert!(field.contains("10 minutes") && field.contains("60 seconds"));
    }

    fn fixture(purpose: &str, name: &str, kind: &str) -> (String, String) {
        fixture_in(purpose, name, kind, Frame::Character)
    }

    fn fixture_in(purpose: &str, name: &str, kind: &str, frame: Frame) -> (String, String) {
        fixture_with(purpose, name, kind, frame, false)
    }

    /// A fixture under a frame, with projects (`LIVING_PROJECTS`) on or off: on, the think and
    /// consolidation system prompts carry the projects text and their user messages a project.
    fn fixture_with(purpose: &str, name: &str, kind: &str, frame: Frame, projects: bool) -> (String, String) {
        let project_lines = if projects { "project:river_camp: a camp by the river (begun day 2)\n" } else { "" };
        static WORLD: std::sync::Once = std::sync::Once::new();
        WORLD.call_once(|| {
            let seed: serde_json::Value = serde_json::from_str(include_str!("../../seeds/world.json")).unwrap();
            let species: serde_json::Value = serde_json::from_str(include_str!("../../seeds/species.json")).unwrap();
            let life = serde_json::from_value(species["person"]["life"].clone()).unwrap();
            set_world(
                seed["setting"].as_str().unwrap_or_default(),
                seed["map"]["w"].as_u64().unwrap_or(96) as u32,
                seed["map"]["h"].as_u64().unwrap_or(96) as u32,
                seed["year_days"].as_f64().unwrap_or(living_rules::YEAR_DAYS as f64) as f32,
                seed["life_pace"].as_f64().unwrap_or(1.0) as f32,
                life,
            );
            set_rules(1, include_str!("../../scripts/skills.rhai"));
        });
        let c = context(name);
        match purpose {
            "think" => (think_system_in(frame, projects), think_user(&c, "dynamic-scene", "dynamic-plan", "dynamic-reason", "habit", project_lines)),
            "deliberate" => (deliberate_system_in(frame), compile_user("dynamic-decision", deliberate_user(&c, "dynamic-scene", "dynamic-outline", "dynamic-plan", "dynamic-reason", "routine"))),
            "consolidate" => (consolidate_system_in(frame, projects), consolidate_user(&c, project_lines)),
            "reorganize" => (reorganize_system(), reorganize_user(name, &c.persona, &["dynamic-concept".into()], &["dynamic-edge".into()], "")),
            "identity" => (identity_system(), identity_user(name, 42, &["fire".into()], &serde_json::json!({"town": "fixture"}), Some(&serde_json::json!({"caution": 40})))),
            "birth_identity" => (birth_identity_system(), birth_identity_user(name, 42, [("Parent A", 3, "kind"), ("Parent B", 4, "gentle")], Some(&serde_json::json!({"caution": 40})), ["", "", ""])),
            "talk" => (
                talk_system_in(frame),
                talk_user(&TalkUser {
                    name,
                    identity: &c.persona,
                    pacing: "talk slowly",
                    other: if name == "Aria" { "Cora" } else { "Dara" },
                    other_id: if name == "Aria" { 3 } else { 4 },
                    other_body: "",
                    feeling: "friend, trust 50",
                    mind: &c.mind,
                    memories: &c.memories,
                    lately: &c.experiences,
                    earlier: Some("dynamic-earlier"),
                    scene: "dynamic-scene",
                    body: "",
                    conversation: &["dynamic-line".into()],
                    heard: "dynamic-heard",
                    how: "",
                    between: &["dynamic-offer".into()],
                    // Dynamic: the way to each place depends on where one stands now.
                    places: &["dynamic-place".into()],
                    seen: &["dynamic-seen".into()],
                    placed: true,
                    missed: None,
                }),
            ),
            "animal_impulse" | "animal_compile" | "animal_consolidate" => {
                let species = living_rules::species::parse(include_str!("../../seeds/species.json")).unwrap();
                let sp = &species[kind];
                match purpose {
                    "animal_impulse" => (animal_think_system(kind, &sp.nature), animal_think_user(name, kind, "temperament", &c.mind, &c.experiences, "dynamic-scene", "dynamic-reason")),
                    "animal_compile" => {
                        let signals = sp.signals.iter().map(|(k, s)| format!("{k} = {}", s.sound)).collect::<Vec<_>>().join("; ");
                        (
                            animal_compile_system(kind, &species_skills_help(sp), &signals, &scent_help(sp), sp.cognition.max_nodes),
                            animal_compile_user(name, kind, "dynamic-impulse", "dynamic-feeling", "dynamic-scene", "dynamic-outline", "routine"),
                        )
                    }
                    _ => (animal_consolidate_system(kind, &sp.nature), consolidate_user(&c, "")),
                }
            }
            _ => panic!("unknown purpose {purpose}"),
        }
    }

    fn assert_prefix(purpose: &str, kind: &str) {
        assert_prefix_in(purpose, kind, Frame::Character);
        if FRAMED.contains(&purpose) {
            assert_prefix_in(purpose, kind, Frame::Player);
        }
    }

    /// The prompts `LIVING_FRAME` reaches.
    const FRAMED: [&str; 4] = ["think", "deliberate", "consolidate", "talk"];

    fn assert_prefix_in(purpose: &str, kind: &str, frame: Frame) {
        assert_prefix_with(purpose, kind, frame, false)
    }

    fn assert_prefix_with(purpose: &str, kind: &str, frame: Frame, projects: bool) {
        let (system_a, user_a) = fixture_with(purpose, "Aria", kind, frame, projects);
        let (system_b, user_b) = fixture_with(purpose, "Zora", kind, frame, projects);
        assert_eq!(system_a.as_bytes(), system_b.as_bytes());
        assert!(!system_a.contains("Aria") && !system_a.contains("Zora"));
        let a = format!("{system_a}\n{user_a}");
        let b = format!("{system_b}\n{user_b}");
        let shared_user = if purpose == "talk" {
            "Your turn. Respond with the JSON object.\n\n"
        } else if matches!(purpose, "think" | "deliberate" | "consolidate" | "reorganize" | "animal_consolidate") {
            "Respond with the JSON object.\n\n"
        } else {
            ""
        };
        let shared_len = system_a.len() + 1 + shared_user.len();
        assert!(user_a.starts_with(shared_user) && user_b.starts_with(shared_user));
        assert_eq!(&a.as_bytes()[..shared_len], &b.as_bytes()[..shared_len]);
        let lcp = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count();
        assert!(lcp >= shared_len, "{purpose}/{kind}: {lcp} < {shared_len}");
        for text in [&a, &b] {
            let character = text.find(if text == &a { "Aria" } else { "Zora" }).unwrap();
            assert!(character >= shared_len);
            for (pos, _) in text.match_indices("dynamic-") {
                assert!(pos > character, "{purpose}/{kind}: dynamic content precedes identity");
            }
            for stable in ["place-", "# Your habits", "# Your routines", "Its routines"] {
                if let Some(pos) = text.find(stable) {
                    assert!(pos < text.find("dynamic-").unwrap(), "{purpose}/{kind}: {stable} follows dynamic content");
                }
            }
        }
    }

    #[test]
    fn think_shares_prefix() {
        assert_prefix("think", "person");
    }
    #[test]
    fn deliberate_shares_prefix() {
        assert_prefix("deliberate", "person");
    }
    #[test]
    fn consolidate_shares_prefix() {
        assert_prefix("consolidate", "person");
    }
    #[test]
    fn reorganize_shares_prefix() {
        assert_prefix("reorganize", "person");
    }
    #[test]
    fn body_line_says_age_stage_and_how_long() {
        // Cullet's lives on the hamlet's pace: 90 years, a year of 4 days at pace 0.0357 (0.143
        // world days), adult from 15 years, old from 59.5.
        let life = living_rules::life::Life { years: 90.0, infant: 2.0 / 90.0, child: 15.0 / 90.0, elder: 59.5 / 90.0, ..Default::default() };
        let pace = living_rules::life::Pace { year_days: 4.0, pace: 0.0357 };
        let year = 4.0 * 0.0357;
        assert_eq!(body_line_of("person", 2, 15.05 * year, life, pace), "Your body: 15 years old, an adult for a few hours.");
        assert_eq!(body_line_of("person", 1, 14.9 * year, life, pace), "Your body: 14 years old, a child for 12 years.");
        assert_eq!(body_line_of("person", 2, 41.0 * year, life, pace), "Your body: 41 years old, an adult for 26 years.");
        assert_eq!(body_line_of("person", 3, 60.0 * year, life, pace), "Your body: 60 years old, old for a few hours.");
        assert_eq!(body_line_of("person", 0, 0.01, life, pace), "Your body: less than a year old, a baby for a few hours.");
        assert_eq!(body_line_of("wolf", 2, 15.5 * year, life, pace), "Your body: 15 years old, grown for a few hours.");
    }

    #[test]
    fn identity_shares_prefix() {
        assert_prefix("identity", "person");
        assert_prefix("birth_identity", "person");
    }
    #[test]
    fn talk_shares_prefix() {
        assert_prefix("talk", "person");
    }
    #[test]
    fn animal_impulse_shares_prefix() {
        for kind in ["wolf", "deer"] {
            assert_prefix("animal_impulse", kind);
        }
    }
    #[test]
    fn animal_compile_shares_prefix() {
        for kind in ["wolf", "deer"] {
            assert_prefix("animal_compile", kind);
        }
    }
    #[test]
    fn animal_consolidate_shares_prefix() {
        for kind in ["wolf", "deer"] {
            assert_prefix("animal_consolidate", kind);
        }
    }

    #[test]
    fn frame_parses() {
        assert_eq!(Frame::parse(None), Ok(Frame::Character));
        assert_eq!(Frame::parse(Some("")), Ok(Frame::Character));
        assert_eq!(Frame::parse(Some("character")), Ok(Frame::Character));
        assert_eq!(Frame::parse(Some("player")), Ok(Frame::Player));
        assert!(Frame::parse(Some("Player")).is_err() && Frame::parse(Some("npc")).is_err());
    }

    /// The `think_framing` law (docs/FRAMING.md): off, the think prompts are today's, byte for
    /// byte; on, the neutral sentence replaces today's once, and the reason's section is renamed
    /// once, in the same place.
    #[test]
    fn think_framing_is_n2_on_and_today_off() {
        for frame in [Frame::Character, Frame::Player] {
            for projects in [false, true] {
                let today = think_system_in(frame, projects);
                assert_eq!(today.matches(TODAY_FRAMING).count(), 1, "{frame:?} {projects}");
                assert_eq!(framed_system(today.clone(), false), today);
                let on = framed_system(today.clone(), true);
                assert_eq!(on.matches(NEUTRAL_FRAMING).count(), 1);
                assert!(!on.contains(TODAY_FRAMING));
                assert_eq!(on.replacen(NEUTRAL_FRAMING, TODAY_FRAMING, 1), today);
            }
        }
        let c = context("Ivo");
        let user = think_user(&c, "{\"creatures\": []}", "wait", "For the first time you see a stranger, 9 tiles west, wait.", "habit", "");
        assert_eq!(user.matches(WHY_SECTION).count(), 1);
        assert_eq!(framed_user(user.clone(), false), user);
        let on = framed_user(user.clone(), true);
        assert!(!on.contains("# Why you are thinking now") && on.matches(JUST_SECTION).count() == 1);
        assert_eq!(on.find(JUST_SECTION), user.find(WHY_SECTION), "renamed where it stands");
        assert_eq!(on.replacen(JUST_SECTION, WHY_SECTION, 1), user);
    }

    /// Without `LIVING_FRAME` the service runs the character frame, and the character frame is
    /// the prompts as they read before the switch: each opens with its old first sentence and
    /// carries nothing of the player frame. (Byte identity with the prompts before the switch was
    /// checked by exporting every fixture before and after, `export_prompt_fixtures`.)
    #[test]
    fn character_frame_is_the_default_and_unchanged() {
        if std::env::var_os("LIVING_FRAME").is_none() && std::env::var_os("LIVING_PROJECTS").is_none() {
            assert_eq!(frame(), Frame::Character);
            fixture("think", "Aria", "person");
            assert_eq!(think_system(), think_system_in(Frame::Character, false));
            assert_eq!(deliberate_system(), deliberate_system_in(Frame::Character));
            assert_eq!(consolidate_system(), consolidate_system_in(Frame::Character, false));
            assert_eq!(talk_system(), talk_system_in(Frame::Character));
        }
        for (purpose, first) in [
            ("think", "You are the mind of the person described under # Who you are, living in a persistent simulated world. Stay in character: "),
            ("deliberate", "You are the mind of the person described under # Who you are, living in a persistent simulated world. Stay in character: "),
            ("consolidate", "You are the memory and self-understanding of the person described under # Who you are, in a persistent simulated world. You keep "),
            ("talk", "You are the person described under # Who you are, living in a persistent world, face to face with the other person described below. This is your turn "),
        ] {
            let (system, user) = fixture(purpose, "Aria", "person");
            assert!(system.starts_with(first), "{purpose}: {}", &system[..160]);
            let text = format!("{system}\n{user}");
            for frame_word in ["AI playing", "other players", "out of character", PLAYER_FRAME] {
                assert!(!text.contains(frame_word), "{purpose}: the character frame carries {frame_word:?}");
            }
        }
    }

    /// Under the player frame a framed prompt opens with `PLAYER_FRAME`, and nothing but its
    /// opening sentence differs: the rules, grammar, reply shapes and every user message are the
    /// character frame's.
    #[test]
    fn player_frame_changes_only_the_opening() {
        for (purpose, character_opening) in [("think", THINK_OPENING), ("deliberate", THINK_OPENING), ("consolidate", CONSOLIDATE_OPENING), ("talk", TALK_OPENING)] {
            let (cs, cu) = fixture_in(purpose, "Aria", "person", Frame::Character);
            let (ps, pu) = fixture_in(purpose, "Aria", "person", Frame::Player);
            assert!(ps.starts_with(PLAYER_FRAME), "{purpose}");
            assert_eq!(pu, cu, "{purpose}: the user message changed");
            assert_eq!(ps.replacen(&opening(Frame::Player, character_opening), character_opening, 1), cs, "{purpose}");
            assert!(ps.contains("never speak out of character"), "{purpose}");
        }
    }

    /// `LIVING_FRAME=player` and `LIVING_PROJECTS=1` together: each does exactly what it does
    /// alone. The frame replaces only the opening sentence; the projects text, the `serves`
    /// field and the projects section stay as projects alone has them.
    #[test]
    fn player_frame_and_projects_compose() {
        for (purpose, character_opening, projects_text) in [
            ("think", THINK_OPENING, THINK_PROJECTS),
            ("deliberate", THINK_OPENING, ""),
            ("consolidate", CONSOLIDATE_OPENING, CONSOLIDATE_PROJECTS),
            ("talk", TALK_OPENING, ""),
        ] {
            let (both_s, both_u) = fixture_with(purpose, "Aria", "person", Frame::Player, true);
            let (proj_s, proj_u) = fixture_with(purpose, "Aria", "person", Frame::Character, true);
            let (frame_s, frame_u) = fixture_with(purpose, "Aria", "person", Frame::Player, false);
            assert!(both_s.starts_with(PLAYER_FRAME), "{purpose}");
            // Without its frame opening, both-on is projects alone.
            assert_eq!(both_s.replacen(&opening(Frame::Player, character_opening), character_opening, 1), proj_s, "{purpose}");
            assert_eq!(both_u, proj_u, "{purpose}: the frame changed a user message");
            // Without the projects text, both-on is the frame alone.
            if !projects_text.is_empty() {
                assert!(both_s.contains(projects_text), "{purpose}: projects text missing");
                assert_eq!(both_s.replacen(projects_text, "", 1), frame_s, "{purpose}");
                assert!(both_u.contains("# Your projects") && both_u.contains("project:river_camp"), "{purpose}");
                assert!(!frame_u.contains("# Your projects"), "{purpose}");
            } else {
                assert_eq!(both_s, frame_s, "{purpose}");
                assert_eq!(both_u, frame_u, "{purpose}");
            }
        }
        assert!(THINK_PROJECTS.contains("\"serves\""));
        for purpose in FRAMED {
            assert_prefix_with(purpose, "person", Frame::Player, true);
        }
    }

    /// The frame says who plays and what is real, and leaves what to do to the player.
    #[test]
    fn player_frame_is_short_and_prescribes_nothing() {
        assert!(PLAYER_FRAME.split_whitespace().count() <= 80, "{PLAYER_FRAME}");
        let lower = PLAYER_FRAME.to_lowercase();
        for word in ["goal", "explore", "interesting", "adventure", "reputation", "risk", "should", "must", "surviv", "quest"] {
            assert!(!lower.contains(word), "the frame prescribes: {word}");
        }
        for needed in ["AI playing", "other players, human and AI", "body, needs and death are real", "world's rules hold", "your own choice", "says or writes", "out of character"] {
            assert!(PLAYER_FRAME.contains(needed), "the frame lacks {needed:?}");
        }
    }

    /// Named places and remembered resources are listed apart, and the grammar says which
    /// target reaches each (truthful-refusals): a place only by its quoted name, a resource by
    /// its position.
    #[test]
    fn places_and_seen_resources_are_apart() {
        for purpose in ["think", "deliberate", "consolidate"] {
            let (system, user) = fixture(purpose, "Aria", "person");
            let places = user.split("# Places you remember\n").nth(1).unwrap().split("\n#").next().unwrap();
            assert!(places.contains("- place-Aria") && !places.contains("seen"), "{purpose}: {places}");
            let seen = user.split("# Resources you have seen (not places: reach one with {\"at\": [x, y]})\n").nth(1).unwrap_or_else(|| panic!("{purpose}: {user}"));
            assert!(seen.starts_with("- dynamic-seen-Aria\n"), "{purpose}: {seen}");
            // The graph grammar is the compile's (and the fast lane's) to read.
            if purpose == "deliberate" {
                assert!(system.contains("A place resolves only by a quoted name under Places you remember"), "{purpose}");
                assert!(system.contains("reach a resource listed under Resources you have seen, or any spot, with {\"at\": [x, y]}"), "{purpose}");
                assert!(!system.contains("places and coordinates always resolve"), "{purpose}");
            }
        }
    }

    #[test]
    fn segments_order_by_stability() {
        let mut out = Segments::default();
        out.push(Stability::Dynamic, "clock");
        out.push(Stability::Character, "persona");
        out.push(Stability::Shared, "rules");
        out.push(Stability::Character, "places");
        assert_eq!(out.render(), "rulespersonaplacesclock");
    }

    #[test]
    fn the_grammar_says_what_stranger_means_under_the_law_in_force() {
        // The shipped rules (the law off): no feelings yet; the law on says names, and the two differ.
        let (system, _) = fixture("deliberate", "Aria", "person");
        assert!(system.contains(&format!("stranger {}", stranger_words_for(false))), "{system}");
        assert!(!system.contains(stranger_words_for(true)));
        let on = living_rules::script::with_world_laws(include_str!("../../scripts/skills.rhai"), &[("stranger_by_name".into(), serde_json::json!(true))]);
        assert!(living_rules::script::Scripts::new(&on).unwrap().laws().stranger_by_name);
    }

    /// relation-fight: with the `relation_fight_on` law on (shipped since relation-fight-on,
    /// 2026-11-26), the deliberation and consolidation prompts tell the order and the
    /// consolidation asks for `fight`; a world may set it off, and the law parses off. Off, the
    /// prompts are as before 2026-11-23 (the empty strings in `consolidate_system_in` and the
    /// grammar), checked live with verify-core's and verify-minds' law-off worlds.
    #[test]
    fn whom_one_fights_is_told_only_under_its_law() {
        for purpose in ["deliberate", "consolidate"] {
            let (system, _) = fixture(purpose, "Aria", "person");
            assert!(system.contains(FIGHT_WORDS), "{purpose}: {system}");
        }
        let (system, _) = fixture("consolidate", "Aria", "person");
        assert!(system.contains("\"fight\""), "{system}");
        assert!(living_rules::script::Scripts::new(include_str!("../../scripts/skills.rhai")).unwrap().laws().relation_fight_on);
        let off = living_rules::script::with_world_laws(include_str!("../../scripts/skills.rhai"), &[("relation_fight_on".into(), serde_json::json!(false))]);
        assert!(!living_rules::script::Scripts::new(&off).unwrap().laws().relation_fight_on);
    }

    #[test]
    fn prompt_parity_degrades_about_to_release_and_omits_private_table_terms() {
        let off_g = grammar_with_parity("", true, false);
        let on_g = grammar_with_parity("", true, true);
        assert!(off_g.contains("about to release") && off_g.contains("\"bedtime\"") && off_g.contains("\"suitor\"") && off_g.contains("\"courted\""));
        assert!(!on_g.contains("about to release") && !on_g.contains("\"bedtime\"") && !on_g.contains("\"evening\"") && !on_g.contains("\"work_hours\""));
        // A bond offer to me is seen by my player too (`my_bond_offers`): its terms stay.
        assert!(on_g.contains("\"suitor\"") && on_g.contains("\"courted\""));
        assert!(on_g.contains("winding up | releasing | recovering"));

        let off_fast = fast_balanced_frame_for(Frame::Character, false);
        let on_fast = fast_balanced_frame_for(Frame::Character, true);
        assert!(off_fast.contains("\"about to release\""));
        assert!(!on_fast.contains("about to release"));
        assert!(on_fast.contains("- adjust your timing: {\"if\": {\"doing\": {\"is\": \"hostile\", \"phase\": \"winding up\", \"at_me\": true}}, \"then\": {\"do\": \"block\"}}"));

        let off_heed = heed_grammar_for(false);
        let on_heed = heed_grammar_for(true);
        assert!(off_heed.contains("about to release|"));
        assert!(!on_heed.contains("about to release") && on_heed.contains("winding up|releasing"));

        let off_notice = notice_field_for_parity(600.0, 60.0, false);
        let on_notice = notice_field_for_parity(600.0, 60.0, true);
        assert!(off_notice.contains("about to release"));
        assert!(!on_notice.contains("about to release") && on_notice.contains("winding up|releasing"));
    }

    #[test]
    fn export_prompt_fixtures() {
        let Ok(dir) = std::env::var("LIVING_PROMPT_FIXTURES") else { return };
        let dir = std::path::Path::new(&dir);
        std::fs::create_dir_all(dir).unwrap();
        for purpose in ["think", "deliberate", "consolidate", "reorganize", "identity", "birth_identity", "talk", "animal_impulse", "animal_compile", "animal_consolidate"] {
            for kind in if purpose.starts_with("animal_") { vec!["wolf", "deer"] } else { vec!["person"] } {
                for name in ["Aria", "Zora"] {
                    let frames: &[Frame] = if FRAMED.contains(&purpose) { &[Frame::Character, Frame::Player] } else { &[Frame::Character] };
                    for &frame in frames {
                        let (system, user) = fixture_in(purpose, name, kind, frame);
                        let body = serde_json::json!({"messages": [{"role": "system", "content": system}, {"role": "user", "content": user}]});
                        let tag = if frame == Frame::Character { String::new() } else { format!("-{}", frame.name()) };
                        std::fs::write(dir.join(format!("{purpose}-{kind}-{name}{tag}.json")), serde_json::to_string_pretty(&body).unwrap()).unwrap();
                    }
                }
            }
        }
    }
}
