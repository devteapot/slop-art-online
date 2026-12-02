//! Behavior graph: the reactive policy a mind installs and the authority evaluates.
//!
//! JSON shape (one key per node), for example:
//! `{"first":[{"if":{"cond":{"hunger":{"above":60}},"then":{"do":{"skill":"eat","item":"berries"}}}},
//!            {"do":{"skill":"gather","target":{"nearest":"berry_bush"}}}]}`

use serde::{Deserialize, Serialize};

/// A graph as a mind writes it (the top level or one routine) stays within these limits;
/// the compiled graph, with routines inlined, may be much larger.
pub const MAX_NODES: usize = 80;
pub const MAX_DEPTH: usize = 11;
/// Limits for a compiled graph (top level with its routines inlined).
pub const MAX_COMPILED_NODES: usize = 800;
pub const MAX_COMPILED_DEPTH: usize = 40;
/// How deep routines may call routines.
pub const MAX_ROUTINE_NESTING: usize = 4;
pub const MAX_CHILDREN: usize = 12;
pub const MAX_TEXT: usize = 400;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Node {
    /// Reactive priority: the first child that is not failing wins; re-checked every think.
    First(Composite),
    /// Steps in order, remembering progress; fails when a step fails.
    Seq(Composite),
    /// Continuous guard.
    If(Box<IfNode>),
    /// Perform a skill (walks into range first when needed).
    Do(Action),
    /// Speak once (throttled per node).
    Say(SayNode),
    /// Wait a number of seconds.
    Wait(f32),
    /// Ask the mind to reconsider (non-blocking, throttled per node).
    Think(String),
    /// Run one of the character's own routines (inlined when the graph is compiled).
    Routine(String),
    /// Weighted desires: each check, the strongest desire that can act now wins.
    Desires(Vec<Desire>),
    /// Hand this leaf's movement and combat inputs to the character's body controller while it
    /// is active (docs/NEURAL_BODY.md §3(c), "Built (pilot plumbing)"); the graph keeps
    /// everything else. Installed only in a world whose `body_delegate_on` law holds.
    Delegate(DelegateNode),
}

/// The goals a delegated leaf (and a body brief) may name: what the body is to pursue, never
/// how (docs/NEURAL_BODY.md §2). Mechanics, not seed content.
pub const DELEGATE_GOALS: &[&str] = &["engage", "hold", "withdraw"];
/// At most this many skills in a delegated leaf's scope.
pub const MAX_DELEGATE_SKILLS: usize = 8;

/// A delegated leaf: what the body controller is meant to do while the leaf runs, and the
/// scope of the delegation. It names no cue and no reaction: when to move or use a skill is
/// the controller's, within `skills` and through the player input path.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DelegateNode {
    /// One of [`DELEGATE_GOALS`].
    pub goal: String,
    /// Whom or where it is about (resolved by the character's own perception, as a `do`'s target).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
    /// The skills the body may use under it (combat skills on the skill bar); empty: movement only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    /// Entry: the leaf starts only while this holds (it fails otherwise, so a `first` tries the
    /// next branch). Not checked again once the leaf runs; `exit` ends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enter: Option<Cond>,
    /// Exit: the leaf is done (it succeeds) once this holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<Cond>,
}

/// One desire: what it is for, how strongly it is felt, and what it does.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Desire {
    pub want: String,
    #[serde(default)]
    pub weight: Weight,
    #[serde(rename = "do")]
    pub body: Box<Node>,
}

/// Strength of a desire: a base plus what makes it stronger or weaker (each signal is 0..1).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Weight {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub base: f32,
    /// Hunger (0 fed .. 1 starving).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub hunger: f32,
    /// Tiredness (0 rested .. 1 exhausted).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tired: f32,
    /// Hurt (0 whole .. 1 near death).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub hurt: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub night: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub day: f32,
    /// Seeing an attack coming, or being threatened.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub threatened: f32,
    /// No other person in sight.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub alone: f32,
    /// People in sight (0 none .. 1 five or more).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub company: f32,
    /// Winter.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub winter: f32,
    /// How long since this desire last acted (0 just now .. 1 an hour or more): variety.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub longing: f32,
    /// Someone in sight has just offered to start a family with me (0 or 1).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub courted: f32,
    /// The body is starving (hunger 90 or more: 0 or 1).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub starving: f32,
    /// The body is exhausted (energy 10 or less: 0 or 1).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub exhausted: f32,
    /// It is raining (0 or 1).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rain: f32,
    /// Someone has just greeted me (a wave or a nod at me within the last few seconds: 0 or 1).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub hailed: f32,
    /// A fight or a death within sight right now (0 or 1).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub commotion: f32,
    /// It is the body's own bedtime: between when it goes to bed and when it rises (its
    /// rhythm, a person's own; without one, the night). 0 or 1.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub bedtime: f32,
    /// It is the body's own evening: the hours before its bedtime it keeps for itself (its
    /// rhythm; without one, 18:00 to 22:00). 0 or 1.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub evening: f32,
    /// It is the body's own working hours (its rhythm's; with no set hours, any waking hour
    /// outside its evening). 0 or 1.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub work_hours: f32,
    /// The character's own stances (judgment value 0..1) by key.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub believes: std::collections::BTreeMap<String, f32>,
}

fn is_zero(x: &f32) -> bool {
    *x == 0.0
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Composite {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub children: Vec<Node>,
}

impl<'de> Deserialize<'de> for Composite {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            List(Vec<Node>),
            Full {
                #[serde(default)]
                label: Option<String>,
                children: Vec<Node>,
            },
        }
        Ok(match Repr::deserialize(d)? {
            Repr::List(children) => Composite { label: None, children },
            Repr::Full { label, children } => Composite { label, children },
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct IfNode {
    pub cond: Cond,
    pub then: Node,
    #[serde(default, rename = "else", skip_serializing_if = "Option::is_none")]
    pub otherwise: Option<Node>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SayNode {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Target>,
    /// The way of speaking (`<way>_speech()` in the script); none is `say`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub way: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub skill: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
    /// Item for eat/give/store/take, or structure/tool kind for build/craft.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qty: Option<u32>,
    /// Words to write (tablets and signs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// A technique a written text describes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// For trade offers: what is wanted in return.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub want: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub want_qty: Option<u32>,
    /// What an answer to someone (accept, decline) is about: the trade offer (its
    /// `trade_offer` id), the proposal (its record id) or the family offer (its `bond_offer`
    /// id, for `decline`) the one answering saw. Without any, the rules pick what stands
    /// with that person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bond: Option<u64>,
    /// Run instead of walk on the way (goto, follow, the approach to a target), at the cost of
    /// breath, while it lasts (`pools(a)`). A flight runs unless this says false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<bool>,
    /// The distances of a movement intent (`steer::Spacing`): a band (`keep_distance`), a
    /// circle's radius and side (`circle`, +1 left as one faces it), how near or how far
    /// (`close_in`, `follow`, `back_off`), in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance: Option<f32>,
    /// `keep_distance`, `close_in`, `circle`: how far to keep from others of one's own kind
    /// one sees while holding it (`steer::Spacing::apart`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apart: Option<f32>,
}

impl Action {
    /// The distances a movement intent names.
    pub fn spacing(&self) -> crate::steer::Spacing {
        crate::steer::Spacing { min: self.min, max: self.max, radius: self.radius, side: self.side, distance: self.distance, apart: self.apart }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Cmp {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub below: Option<f32>,
}

impl Cmp {
    pub fn test(&self, v: f32) -> bool {
        self.above.map_or(true, |a| v > a) && self.below.map_or(true, |b| v < b)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Cond {
    Hunger(Cmp),
    Energy(Cmp),
    Health(Cmp),
    /// Breath now (0 to its cap; `pools` law).
    Stamina(Cmp),
    Has(HasCond),
    Sees(Target),
    Near(NearCond),
    /// A creature is within the body's scent (its species smells that kind), seen or not.
    Smells(Target),
    /// Hurt within the last N seconds.
    HurtWithin(f32),
    /// Heard speech within the last N seconds.
    HeardWithin(f32),
    Night(bool),
    /// It is my own bedtime (my rhythm's hours between going to bed and rising).
    Bedtime(bool),
    /// It is my own evening (the hours before my bedtime).
    Evening(bool),
    /// It is my own working hours (my rhythm's; with no set hours, waking and not my evening).
    WorkHours(bool),
    /// It is raining (the world's weather, which falls everywhere at once).
    Raining(bool),
    /// Someone greeted me (a gesture made at me, such as a wave or a nod) within the last N
    /// seconds. Answering my own greeting does not count: that closes it.
    Hailed(f32),
    /// My body is walking or running right now (false: standing).
    Moving(bool),
    /// Hour of the day (0..24), e.g. `{"hour": {"above": 6, "below": 12}}`.
    Hour(Cmp),
    /// Someone's attack or throw aimed at me is winding up right now, or someone is
    /// threatening me.
    Threatened(bool),
    /// How many creatures of a kind (and relation) are in sight within a distance.
    Count(CountCond),
    /// How healthy a creature in sight is, as a percentage of its full health.
    HealthOf(HealthOfCond),
    /// Someone in sight is visibly doing something, and how far into it: what their body shows,
    /// as a player sees it drawn (`living_rules::doing`), e.g. `{"doing": {"who": "person",
    /// "is": "hostile", "phase": "about to release", "at_me": true}}`.
    Doing(DoingCond),
    /// A judgment the mind maintains from its beliefs.
    Believes(Believes),
    /// A typed judgment of the character's own that its mind refreshes in the background (a
    /// yes probability, a choice or a score), read from the cache: never waited on. While
    /// there is none, or it has expired, the condition is its `else` (the fallback branch).
    Judged(Judged),
    /// Whether a skill could go ahead now by the world's rules (the same check it passes when
    /// it starts), e.g. `{"can": {"do": "eat", "item": "food"}}`; its target must be in sight.
    Can(Action),
    Chance(f32),
    All(Vec<Cond>),
    Any(Vec<Cond>),
    Not(Box<Cond>),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HasCond {
    pub item: String,
    #[serde(default = "one")]
    pub at_least: u32,
}

fn one() -> u32 {
    1
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CountCond {
    pub of: Filter,
    /// How far to count; none counts everyone in sight (the creature's own `senses`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_least: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_most: Option<u32>,
}

/// `{"doing": {"who": "person", "is": "hostile", "phase": "winding up", "at_me": true, "within": 4}}`:
/// holds while some creature in sight that fits `who` (a kind, or a kind and a relation;
/// anyone by default) is visibly doing what `is` names (a skill's name, its label, or a kind
/// word such as `hostile`, `melee`, `missile`, `guard`, `dash`, `gesture`, `work`), in `phase`
/// (`living_rules::doing::Phase`), aimed at me (`at_me`), within `within` m. Every field is
/// optional: `{"doing": {}}` holds while anyone in sight is visibly doing anything.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct DoingCond {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who: Option<Filter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// It is aimed at me: at me as its target, or its aim points at me.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_me: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HealthOfCond {
    pub target: Target,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub below: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NearCond {
    pub target: Target,
    #[serde(default = "near_default")]
    pub within: f32,
}

fn near_default() -> f32 {
    3.0
}

/// `{"judged": {"q": "fight_risk", "above": 0.7, "else": false}}`: compares the cached value
/// (a probability, or a score's expected level); `{"judged": {"q": "stranger", "is": "hostile"}}`
/// holds while the cached choice is `hostile`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Judged {
    pub q: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub below: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is: Option<String>,
    /// The condition's value while no fresh judgment exists.
    #[serde(default, rename = "else", skip_serializing_if = "std::ops::Not::not")]
    pub otherwise: bool,
}

impl Judged {
    /// The condition against a fresh cached judgment (`None`: none, or expired).
    pub fn test(&self, cached: Option<(f32, &str)>) -> bool {
        let Some((value, choice)) = cached else { return self.otherwise };
        self.is.as_ref().map_or(true, |c| c.eq_ignore_ascii_case(choice)) && self.above.map_or(true, |a| value > a) && self.below.map_or(true, |b| value < b)
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Believes {
    pub key: String,
    pub above: f32,
}

impl<'de> Deserialize<'de> for Believes {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Key(String),
            Full {
                key: String,
                #[serde(default)]
                above: Option<f32>,
            },
        }
        Ok(match Repr::deserialize(d)? {
            Repr::Key(key) => Believes { key, above: 0.5 },
            Repr::Full { key, above } => Believes { key, above: above.unwrap_or(0.5) },
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    #[serde(rename = "self")]
    Me,
    /// Whoever most recently hurt me.
    Attacker,
    /// Whoever most recently spoke to me.
    Speaker,
    /// My place named "home", else where I started.
    Home,
    /// A random reachable spot nearby.
    Wander,
    /// My mother or father, when in sight.
    Parent,
    /// Whoever has just offered to start a family with me, when in sight.
    Suitor,
    /// The other parent of my youngest child, when in sight.
    Partner,
    /// Whoever most recently greeted me (a wave or a nod at me), when in sight.
    Hailer,
    /// Where a fight or a death is happening within sight (a point).
    Commotion,
    /// Toward the nearest thing I hear and cannot see (a point in its direction; only while
    /// sight depends on facing, the `fov_on` law). Who or what it is is not known.
    Sound,
    Nearest(Filter),
    /// A perceived character by name.
    Named(String),
    /// A perceived character by id.
    Id(u32),
    /// One of my remembered named places.
    Place(String),
    At([f32; 2]),
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Filter {
    /// Resource, structure or creature kind (`berry_bush`, `campfire`, `person`, `deer`...).
    pub kind: String,
    /// For creatures: `friend`, `enemy`, `stranger`, `family` or `any`.
    pub relation: Option<String>,
    /// For structures: only ones I built.
    pub mine: bool,
    /// For structures: only ones holding at least one of this item (`remains` with meat left,
    /// a `storage` with berries).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holds: Option<String>,
}

impl<'de> Deserialize<'de> for Filter {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Kind(String),
            Full {
                kind: String,
                #[serde(default)]
                relation: Option<String>,
                #[serde(default)]
                mine: bool,
                #[serde(default)]
                holds: Option<String>,
            },
        }
        Ok(match Repr::deserialize(d)? {
            Repr::Kind(kind) => Filter { kind, relation: None, mine: false, holds: None },
            Repr::Full { kind, relation, mine, holds } => Filter { kind, relation, mine, holds },
        })
    }
}

/// The routine a mind's current intention runs as, and the desire that weighs it.
pub const PLAN_ROUTINE: &str = "current plan";
pub const PLAN_WANT: &str = "the plan";

/// A top level of desires with the current plan weighed among them (replacing an earlier
/// plan desire). `None` when the top level is not desires (a flat graph has no weights).
pub fn with_plan(top: &Node, weight: Weight) -> Option<Node> {
    let Node::Desires(ds) = top else { return None };
    let mut ds: Vec<Desire> = ds.iter().filter(|d| !matches!(&*d.body, Node::Routine(r) if r.eq_ignore_ascii_case(PLAN_ROUTINE))).cloned().collect();
    ds.insert(0, Desire { want: PLAN_WANT.into(), weight, body: Box::new(Node::Routine(PLAN_ROUTINE.into())) });
    Some(Node::Desires(ds))
}

/// A validated graph with preorder node ids (root = 0).
#[derive(Clone, Debug)]
pub struct Graph {
    pub root: Node,
    pub nodes: usize,
}

pub fn parse(json: &str) -> Result<Graph, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("graph json: {e}"))?;
    from_value(v)
}

pub fn from_value(v: serde_json::Value) -> Result<Graph, String> {
    from_value_lenient(v).map(|(g, _)| g)
}

/// Parse a model-written graph for a particular body (see `normalize::graph_for`).
pub fn from_value_for(v: serde_json::Value, body: &crate::species::Species) -> Result<(Graph, Vec<String>), String> {
    let (v, warnings) = crate::normalize::graph_for(v, body)?;
    let root: Node = serde_json::from_value(v).map_err(|e| format!("graph: {e}"))?;
    Ok((validate(root)?, warnings))
}

/// Routine names a graph calls.
pub fn routines_called(root: &Node) -> Vec<String> {
    preorder(root).into_iter().filter_map(|n| if let Node::Routine(r) = n { Some(r.clone()) } else { None }).collect()
}

/// Inline routine calls (`lookup` gives a routine's graph by name) into one graph. Each call
/// becomes a `first` labeled `routine:<name>` so actions can be attributed to their routine;
/// a routine that does not exist (or nests too deep) becomes a request to think about it.
pub fn expand(root: &Node, lookup: &dyn Fn(&str) -> Option<Node>) -> Node {
    fn go(n: &Node, lookup: &dyn Fn(&str) -> Option<Node>, stack: &mut Vec<String>) -> Node {
        match n {
            Node::Routine(name) => {
                // A routine that cannot run says so once in a while and fails, so whatever
                // comes next (the next desire, the next branch) acts instead of standing idle.
                let broken = |why: String| {
                    let never = Node::If(Box::new(IfNode { cond: Cond::Not(Box::new(Cond::Chance(1.0))), then: Node::Wait(1.0), otherwise: None }));
                    Node::Seq(Composite { label: None, children: vec![Node::Think(why), never] })
                };
                let body = if stack.len() >= MAX_ROUTINE_NESTING || stack.contains(name) {
                    broken(format!("my routine \"{name}\" calls itself or nests too deep: it cannot run"))
                } else {
                    match lookup(name) {
                        Some(g) => {
                            stack.push(name.clone());
                            let b = go(&g, lookup, stack);
                            stack.pop();
                            b
                        }
                        None => broken(format!("my top level calls the routine \"{name}\", which I don't have (retired or never made): make it, or change what calls it")),
                    }
                };
                Node::First(Composite { label: Some(format!("routine:{name}")), children: vec![body] })
            }
            Node::First(c) => Node::First(Composite { label: c.label.clone(), children: c.children.iter().map(|x| go(x, lookup, stack)).collect() }),
            Node::Seq(c) => Node::Seq(Composite { label: c.label.clone(), children: c.children.iter().map(|x| go(x, lookup, stack)).collect() }),
            Node::If(i) => Node::If(Box::new(IfNode { cond: i.cond.clone(), then: go(&i.then, lookup, stack), otherwise: i.otherwise.as_ref().map(|e| go(e, lookup, stack)) })),
            Node::Desires(ds) => Node::Desires(ds.iter().map(|d| Desire { want: d.want.clone(), weight: d.weight.clone(), body: Box::new(go(&d.body, lookup, stack)) }).collect()),
            other => other.clone(),
        }
    }
    go(root, lookup, &mut Vec::new())
}

/// Validate a compiled graph (top level with routines inlined) against the larger limits.
pub fn validate_compiled(root: Node) -> Result<Graph, String> {
    let mut count = 0;
    check_with(&root, 1, &mut count, MAX_COMPILED_NODES, MAX_COMPILED_DEPTH)?;
    Ok(Graph { root, nodes: count })
}

/// Skills used anywhere in a graph (for authority-side body checks).
pub fn skills_used(root: &Node) -> Vec<String> {
    preorder(root)
        .into_iter()
        .filter_map(|n| match n {
            Node::Do(a) => Some(vec![a.skill.clone()]),
            Node::Say(_) => Some(vec!["say".into()]),
            Node::Delegate(d) => Some(d.skills.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Whether a graph holds a delegated leaf (`Node::Delegate`).
pub fn delegates(root: &Node) -> bool {
    preorder(root).into_iter().any(|n| matches!(n, Node::Delegate(_)))
}

/// Parse a model-written graph, pruning invalid branches; returns what was pruned.
pub fn from_value_lenient(v: serde_json::Value) -> Result<(Graph, Vec<String>), String> {
    let (v, warnings) = crate::normalize::graph(v)?;
    let root: Node = serde_json::from_value(v).map_err(|e| format!("graph: {e}"))?;
    Ok((validate(root)?, warnings))
}

pub fn validate(root: Node) -> Result<Graph, String> {
    let mut count = 0;
    check(&root, 1, &mut count)?;
    Ok(Graph { root, nodes: count })
}

fn check(n: &Node, depth: usize, count: &mut usize) -> Result<(), String> {
    check_with(n, depth, count, MAX_NODES, MAX_DEPTH)
}

fn check_with(n: &Node, depth: usize, count: &mut usize, max_nodes: usize, max_depth: usize) -> Result<(), String> {
    let check = |n: &Node, depth: usize, count: &mut usize| check_with(n, depth, count, max_nodes, max_depth);
    *count += 1;
    if *count > max_nodes {
        return Err(format!("graph has more than {max_nodes} nodes"));
    }
    if depth > max_depth {
        return Err(format!("graph deeper than {max_depth}"));
    }
    match n {
        Node::First(c) | Node::Seq(c) => {
            if c.children.is_empty() || c.children.len() > MAX_CHILDREN {
                return Err(format!("composite needs 1..={MAX_CHILDREN} children"));
            }
            for ch in &c.children {
                check(ch, depth + 1, count)?;
            }
        }
        Node::If(i) => {
            check_cond(&i.cond, 0)?;
            check(&i.then, depth + 1, count)?;
            if let Some(e) = &i.otherwise {
                check(e, depth + 1, count)?;
            }
        }
        Node::Do(a) => {
            let all = crate::catalog::skills();
            match all.get(&a.skill) {
                Some(spec) => {
                    if spec.needs_target && a.target.is_none() {
                        return Err(format!("skill `{}` needs a target", a.skill));
                    }
                    if spec.needs_item && a.item.is_none() {
                        return Err(format!("skill `{}` needs an item", a.skill));
                    }
                }
                None if all.open => {}
                None => return Err(format!("unknown skill `{}`", a.skill)),
            }
            if a.skill == "write" && a.text.as_deref().map_or(true, |t| t.trim().is_empty() || t.len() > MAX_TEXT) {
                return Err("write needs text of 1..400 bytes".into());
            }
            if let Some(t) = &a.target {
                check_target(t)?;
            }
        }
        Node::Say(s) => {
            if s.text.trim().is_empty() || s.text.len() > MAX_TEXT {
                return Err("say text must be 1..400 bytes".into());
            }
            if let Some(w) = &s.way {
                if w.is_empty() || w.len() > 32 || !w.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                    return Err("say way must be the name of a way of speaking".into());
                }
            }
            if let Some(t) = &s.to {
                check_target(t)?;
            }
        }
        Node::Wait(s) => {
            if !(0.5..=120.0).contains(s) {
                return Err("wait must be 0.5..=120 seconds".into());
            }
        }
        Node::Think(r) => {
            if r.trim().is_empty() || r.len() > MAX_TEXT {
                return Err("think reason must be 1..400 bytes".into());
            }
        }
        Node::Routine(name) => {
            if name.trim().is_empty() || name.len() > 60 {
                return Err("a routine name is 1..60 bytes".into());
            }
        }
        Node::Delegate(d) => {
            if !DELEGATE_GOALS.contains(&d.goal.as_str()) {
                return Err(format!("delegate goal `{}` is not one of {}", d.goal, DELEGATE_GOALS.join(", ")));
            }
            if d.skills.len() > MAX_DELEGATE_SKILLS {
                return Err(format!("a delegate names at most {MAX_DELEGATE_SKILLS} skills"));
            }
            for (i, k) in d.skills.iter().enumerate() {
                if k.is_empty() || k.len() > 32 || !k.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                    return Err("a delegate's skills are skill names".into());
                }
                if d.skills[..i].contains(k) {
                    return Err(format!("a delegate names `{k}` twice"));
                }
            }
            if let Some(t) = &d.target {
                check_target(t)?;
            }
            for c in [&d.enter, &d.exit].into_iter().flatten() {
                check_cond(c, 0)?;
            }
        }
        Node::Desires(ds) => {
            if ds.is_empty() || ds.len() > MAX_CHILDREN {
                return Err(format!("desires needs 1..={MAX_CHILDREN} entries"));
            }
            for d in ds {
                if d.want.trim().is_empty() || d.want.len() > 60 {
                    return Err("a desire's want is 1..60 bytes".into());
                }
                check(&d.body, depth + 1, count)?;
            }
        }
    }
    Ok(())
}

fn check_cond(c: &Cond, depth: usize) -> Result<(), String> {
    if depth > 6 {
        return Err("condition nested too deeply".into());
    }
    match c {
        Cond::All(v) | Cond::Any(v) => {
            if v.is_empty() || v.len() > 8 {
                return Err("all/any need 1..=8 conditions".into());
            }
            for x in v {
                check_cond(x, depth + 1)?;
            }
        }
        Cond::Not(x) => check_cond(x, depth + 1)?,
        Cond::Sees(t) | Cond::Smells(t) => check_target(t)?,
        Cond::Near(n) => check_target(&n.target)?,
        Cond::HealthOf(h) => {
            check_target(&h.target)?;
            if h.above.is_none() && h.below.is_none() {
                return Err("health_of needs above or below".into());
            }
        }
        Cond::Count(c) => {
            if c.at_least.is_none() && c.at_most.is_none() {
                return Err("count needs at_least or at_most".into());
            }
        }
        Cond::Doing(d) => {
            if let Some(p) = &d.phase {
                if crate::doing::Phase::parse(p).is_none() {
                    let words: Vec<&str> = crate::doing::Phase::ALL.iter().map(|p| p.word()).collect();
                    return Err(format!("doing: unknown phase `{p}`; phases are {}", words.join(", ")));
                }
            }
            if d.is.as_ref().is_some_and(|s| s.trim().is_empty() || s.len() > 40) {
                return Err("doing: `is` is 1..40 bytes".into());
            }
            if d.within.is_some_and(|w| !(w > 0.0)) {
                return Err("doing: within must be above 0".into());
            }
        }
        Cond::Has(h) => {
            if h.item != "food" && crate::catalog::item(&h.item).is_none() {
                return Err(format!("unknown item `{}`", h.item));
            }
        }
        Cond::Hailed(s) => {
            if !(0.5..=600.0).contains(s) {
                return Err("hailed must be 0.5..=600 seconds".into());
            }
        }
        Cond::Hunger(c) | Cond::Energy(c) | Cond::Health(c) | Cond::Stamina(c) | Cond::Hour(c) => {
            if c.above.is_none() && c.below.is_none() {
                return Err("comparison needs above or below".into());
            }
        }
        Cond::Chance(p) => {
            if !(0.0..=1.0).contains(p) {
                return Err("chance must be within 0..=1".into());
            }
        }
        Cond::Believes(b) => {
            if b.key.is_empty() || b.key.len() > 64 {
                return Err("judgment key must be 1..=64 bytes".into());
            }
        }
        Cond::Judged(j) => {
            if j.q.is_empty() || j.q.len() > 64 {
                return Err("judged q must be 1..=64 bytes".into());
            }
            if j.above.is_none() && j.below.is_none() && j.is.is_none() {
                return Err("judged needs above, below or is".into());
            }
        }
        _ => {}
    }
    Ok(())
}

fn check_target(t: &Target) -> Result<(), String> {
    if let Target::Nearest(f) = t {
        if crate::catalog::kind_class(&f.kind).is_none() {
            return Err(format!("unknown kind `{}`", f.kind));
        }
        if let Some(r) = &f.relation {
            // friend|enemy|stranger|family have broad meanings; any other word matches the
            // label a person gave that relationship (e.g. "partner", "ally", "rival").
            if r.trim().is_empty() || r.len() > 32 {
                return Err(format!("unknown relation `{r}`"));
            }
        }
    }
    Ok(())
}

impl Graph {
    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.root).unwrap_or_default()
    }
}

/// Visit nodes in preorder with their ids.
pub fn preorder<'a>(root: &'a Node) -> Vec<&'a Node> {
    fn go<'a>(n: &'a Node, out: &mut Vec<&'a Node>) {
        out.push(n);
        match n {
            Node::First(c) | Node::Seq(c) => c.children.iter().for_each(|ch| go(ch, out)),
            Node::If(i) => {
                go(&i.then, out);
                if let Some(e) = &i.otherwise {
                    go(e, out);
                }
            }
            Node::Desires(ds) => ds.iter().for_each(|d| go(&d.body, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    go(root, &mut out);
    out
}

/// One-line description of a node (without children), used by prompts and the observer.
pub fn describe(n: &Node) -> String {
    match n {
        Node::First(c) => format!("first{}", label(c)),
        Node::Seq(c) => format!("seq{}", label(c)),
        Node::If(i) => format!("if {}", describe_cond(&i.cond)),
        Node::Do(a) => {
            let mut s = a.skill.clone();
            if let Some(i) = &a.item {
                s.push(' ');
                s.push_str(i);
            }
            if let Some(q) = a.qty {
                s.push_str(&format!(" x{q}"));
            }
            match (a.min, a.max) {
                (Some(n), Some(f)) => s.push_str(&format!(" {n}–{f} m")),
                (Some(n), None) => s.push_str(&format!(" at least {n} m")),
                (None, Some(f)) => s.push_str(&format!(" within {f} m")),
                _ => {}
            }
            if let Some(r) = a.radius {
                s.push_str(&format!(" at {r} m"));
            }
            if let Some(side) = a.side {
                s.push_str(if side < 0.0 { " to the right" } else { " to the left" });
            }
            if let Some(d) = a.distance {
                s.push_str(&format!(" {d} m"));
            }
            if let Some(t) = &a.target {
                s.push_str(" → ");
                s.push_str(&describe_target(t));
            }
            s
        }
        Node::Say(s) => match s.way.as_deref() {
            None | Some("say") => format!("say \"{}\"", s.text),
            Some(w) => format!("{w} \"{}\"", s.text),
        },
        Node::Wait(w) => format!("wait {w}s"),
        Node::Think(r) => format!("think: {r}"),
        Node::Routine(r) => format!("routine: {r}"),
        Node::Desires(ds) => format!("desires: {}", ds.iter().map(|d| format!("{} [{}]", d.want, describe_weight(&d.weight))).collect::<Vec<_>>().join("; ")),
        Node::Delegate(d) => {
            let mut s = format!("delegate to the body: {}", d.goal);
            if let Some(t) = &d.target {
                s.push_str(" → ");
                s.push_str(&describe_target(t));
            }
            s.push_str(&if d.skills.is_empty() { " (movement only)".to_string() } else { format!(" (with {})", d.skills.join(", ")) });
            if let Some(c) = &d.enter {
                s.push_str(&format!(" when {}", describe_cond(c)));
            }
            if let Some(c) = &d.exit {
                s.push_str(&format!(" until {}", describe_cond(c)));
            }
            s
        }
    }
}

/// A desire's weight in words, e.g. "0.2 + hunger×1.5 + night×0.4".
pub fn describe_weight(w: &Weight) -> String {
    let mut parts = vec![format!("{}", w.base)];
    for (k, v) in [("hunger", w.hunger), ("tired", w.tired), ("hurt", w.hurt), ("night", w.night), ("day", w.day), ("threatened", w.threatened), ("alone", w.alone), ("company", w.company), ("winter", w.winter), ("longing", w.longing), ("courted", w.courted), ("starving", w.starving), ("exhausted", w.exhausted), ("rain", w.rain), ("hailed", w.hailed), ("commotion", w.commotion), ("bedtime", w.bedtime), ("evening", w.evening), ("work_hours", w.work_hours)] {
        if v != 0.0 {
            parts.push(format!("{k}×{v}"));
        }
    }
    for (k, v) in &w.believes {
        parts.push(format!("believes {k}×{v}"));
    }
    parts.join(" + ")
}

fn label(c: &Composite) -> String {
    c.label.as_ref().map(|l| format!(" [{l}]")).unwrap_or_default()
}

pub fn describe_target(t: &Target) -> String {
    match t {
        Target::Me => "self".into(),
        Target::Attacker => "attacker".into(),
        Target::Speaker => "speaker".into(),
        Target::Home => "home".into(),
        Target::Wander => "somewhere nearby".into(),
        Target::Parent => "parent".into(),
        Target::Suitor => "suitor".into(),
        Target::Partner => "partner".into(),
        Target::Hailer => "whoever greeted me".into(),
        Target::Commotion => "the commotion".into(),
        Target::Sound => "the sound".into(),
        Target::Nearest(f) => {
            let mut s = format!("nearest {}", f.kind);
            if let Some(r) = &f.relation {
                s.push_str(&format!(" ({r})"));
            }
            if f.mine {
                s.push_str(" (mine)");
            }
            s
        }
        Target::Named(n) => n.clone(),
        Target::Id(i) => format!("#{i}"),
        Target::Place(p) => format!("place \"{p}\""),
        Target::At([x, y]) => format!("({x:.0},{y:.0})"),
    }
}

pub fn describe_cond(c: &Cond) -> String {
    let cmp = |name: &str, c: &Cmp| {
        let mut s = name.to_string();
        if let Some(a) = c.above {
            s.push_str(&format!(" > {a}"));
        }
        if let Some(b) = c.below {
            s.push_str(&format!(" < {b}"));
        }
        s
    };
    match c {
        Cond::Hunger(x) => cmp("hunger", x),
        Cond::Energy(x) => cmp("energy", x),
        Cond::Health(x) => cmp("health", x),
        Cond::Stamina(x) => cmp("stamina", x),
        Cond::Has(h) => format!("has {} {}", h.at_least, h.item),
        Cond::Sees(t) => format!("sees {}", describe_target(t)),
        Cond::Smells(t) => format!("smells {}", describe_target(t)),
        Cond::Near(n) => format!("within {} of {}", n.within, describe_target(&n.target)),
        Cond::HurtWithin(s) => format!("hurt in last {s}s"),
        Cond::HeardWithin(s) => format!("heard speech in last {s}s"),
        Cond::Hour(x) => cmp("hour", x),
        Cond::Threatened(true) => "an attack or threat is coming at me".into(),
        Cond::Threatened(false) => "no attack or threat coming at me".into(),
        Cond::Count(c) => {
            let who = match &c.of.relation {
                Some(r) => format!("{} ({r})", c.of.kind),
                None => c.of.kind.clone(),
            };
            let n = match (c.at_least, c.at_most) {
                (Some(a), Some(b)) => format!("{a} to {b}"),
                (Some(a), None) => format!("at least {a}"),
                (None, Some(b)) => format!("at most {b}"),
                _ => "any".into(),
            };
            match c.within {
                Some(w) => format!("{n} {who} within {w}"),
                None => format!("{n} {who} in sight"),
            }
        }
        Cond::Doing(d) => {
            let mut s = match &d.who {
                Some(f) => match &f.relation {
                    Some(r) => format!("{} ({r})", f.kind),
                    None => f.kind.clone(),
                },
                None => "someone".into(),
            };
            s.push_str(" in sight is ");
            match (&d.is, &d.phase) {
                (Some(i), Some(p)) => s.push_str(&format!("{p}: {i}")),
                (Some(i), None) => s.push_str(&format!("doing {i}")),
                (None, Some(p)) => s.push_str(p),
                (None, None) => s.push_str("visibly doing something"),
            }
            match d.at_me {
                Some(true) => s.push_str(" at me"),
                Some(false) => s.push_str(" not at me"),
                None => {}
            }
            if let Some(w) = d.within {
                s.push_str(&format!(" within {w}"));
            }
            s
        }
        Cond::HealthOf(h) => {
            let mut s = format!("health of {}", describe_target(&h.target));
            if let Some(a) = h.above {
                s.push_str(&format!(" > {a}%"));
            }
            if let Some(b) = h.below {
                s.push_str(&format!(" < {b}%"));
            }
            s
        }
        Cond::Night(true) => "night".into(),
        Cond::Night(false) => "day".into(),
        Cond::Bedtime(true) => "my bedtime".into(),
        Cond::Bedtime(false) => "not my bedtime".into(),
        Cond::Evening(true) => "my evening".into(),
        Cond::Evening(false) => "not my evening".into(),
        Cond::WorkHours(true) => "my working hours".into(),
        Cond::WorkHours(false) => "not my working hours".into(),
        Cond::Raining(true) => "raining".into(),
        Cond::Raining(false) => "not raining".into(),
        Cond::Hailed(s) => format!("greeted in last {s}s"),
        Cond::Moving(true) => "moving".into(),
        Cond::Moving(false) => "standing".into(),
        Cond::Believes(b) => format!("believes {} > {}", b.key, b.above),
        Cond::Judged(j) => {
            let mut s = format!("judged {}", j.q);
            if let Some(c) = &j.is {
                s.push_str(&format!(" is {c}"));
            }
            if let Some(a) = j.above {
                s.push_str(&format!(" > {a}"));
            }
            if let Some(b) = j.below {
                s.push_str(&format!(" < {b}"));
            }
            s.push_str(if j.otherwise { " (else yes)" } else { " (else no)" });
            s
        }
        Cond::Can(a) => format!("can {}", describe(&Node::Do(a.clone())).trim_start_matches("do ")),
        Cond::Chance(p) => format!("chance {p}"),
        Cond::All(v) => v.iter().map(describe_cond).collect::<Vec<_>>().join(" and "),
        Cond::Any(v) => format!("({})", v.iter().map(describe_cond).collect::<Vec<_>>().join(" or ")),
        Cond::Not(x) => format!("not {}", describe_cond(x)),
    }
}

/// Indented outline with node ids, e.g. for prompts: `3  do gather → nearest berry_bush`.
pub fn outline(root: &Node) -> String {
    fn go(n: &Node, depth: usize, id: &mut usize, out: &mut String) {
        out.push_str(&format!("{:>2} {}{}\n", *id, "  ".repeat(depth), describe(n)));
        *id += 1;
        match n {
            Node::First(c) | Node::Seq(c) => c.children.iter().for_each(|ch| go(ch, depth + 1, id, out)),
            Node::If(i) => {
                go(&i.then, depth + 1, id, out);
                if let Some(e) = &i.otherwise {
                    out.push_str(&format!("   {}else\n", "  ".repeat(depth)));
                    go(e, depth + 1, id, out);
                }
            }
            Node::Desires(ds) => {
                for d in ds {
                    out.push_str(&format!("   {}want \"{}\" ({})\n", "  ".repeat(depth + 1), d.want, describe_weight(&d.weight)));
                    go(&d.body, depth + 2, id, out);
                }
            }
            _ => {}
        }
    }
    let mut out = String::new();
    let mut id = 0;
    go(root, 0, &mut id, &mut out);
    out
}

// ---- labelled branches ----------------------------------------------------------------

/// Replace the branch labelled `label` in a graph (as JSON) with `node`, keeping the rest: a
/// mind's patch ("adapt how you fight mid-fight"), the fast lane's `combat` branch
/// (docs/FAST_LANE.md). A graph wrapped in the `reflexes` branch is patched inside it. Not found,
/// the new branch goes first, ahead of the existing behaviour.
pub fn patch_branch(graph: serde_json::Value, label: &str, node: serde_json::Value) -> serde_json::Value {
    use serde_json::{json, Value};
    let inner = match &graph["first"] {
        Value::Object(o) if o.get("label").and_then(|l| l.as_str()) == Some("reflexes") => o["children"].as_array().and_then(|c| c.last()).cloned().unwrap_or(json!({"wait": 3})),
        _ => graph,
    };
    let labeled = label_node(node, label);
    fn replace(v: &mut Value, label: &str, with: &Value) -> bool {
        match v {
            Value::Object(o) => {
                for key in ["first", "seq"] {
                    if let Some(Value::Object(c)) = o.get(key) {
                        if c.get("label").and_then(|l| l.as_str()) == Some(label) {
                            *v = with.clone();
                            return true;
                        }
                    }
                }
                o.values_mut().any(|x| replace(x, label, with))
            }
            Value::Array(a) => a.iter_mut().any(|x| replace(x, label, with)),
            _ => false,
        }
    }
    let mut inner = inner;
    if replace(&mut inner, label, &labeled) {
        return inner;
    }
    // Not found: the new branch takes priority over the existing behavior.
    match inner.get("first") {
        Some(Value::Array(children)) => {
            let mut c = vec![labeled];
            c.extend(children.iter().cloned());
            json!({"first": c})
        }
        Some(Value::Object(o)) => {
            let mut c = vec![labeled];
            c.extend(o.get("children").and_then(|x| x.as_array()).cloned().unwrap_or_default());
            json!({"first": {"label": o.get("label").cloned().unwrap_or(json!("plan")), "children": c}})
        }
        _ => json!({"first": [labeled, inner]}),
    }
}

/// Ensure a patched branch carries its label (wrapping non-composite nodes).
pub fn label_node(node: serde_json::Value, label: &str) -> serde_json::Value {
    use serde_json::{json, Value};
    for key in ["first", "seq"] {
        match node.get(key) {
            Some(Value::Array(children)) => return json!({key: {"label": label, "children": children}}),
            Some(Value::Object(o)) => {
                let mut o = o.clone();
                o.insert("label".into(), json!(label));
                return json!({key: o});
            }
            _ => {}
        }
    }
    json!({"first": {"label": label, "children": [node]}})
}

/// The branch labelled `label` in a graph (as JSON), as the node that carries the label.
pub fn branch_of(graph: &serde_json::Value, label: &str) -> Option<serde_json::Value> {
    use serde_json::Value;
    match graph {
        Value::Object(o) => {
            for key in ["first", "seq"] {
                if let Some(Value::Object(c)) = o.get(key) {
                    if c.get("label").and_then(|l| l.as_str()) == Some(label) {
                        return Some(graph.clone());
                    }
                }
            }
            o.values().find_map(|x| branch_of(x, label))
        }
        Value::Array(a) => a.iter().find_map(|x| branch_of(x, label)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_delegated_leaf_parses_validates_and_describes_its_scope() {
        // docs/NEURAL_BODY.md §3(c): target, goal, entry and exit, skill scope; no cue or reaction.
        let g = from_value(serde_json::json!({"first": [
            {"delegate": {"goal": "engage", "target": {"nearest": {"kind": "person", "relation": "enemy"}}, "skills": ["strike", "dodge"],
                          "enter": {"sees": {"nearest": "person"}}, "exit": {"health": {"below": 30}}}},
            {"do": {"skill": "wander"}}]})).unwrap();
        assert!(delegates(&g.root));
        let text = outline(&g.root);
        assert!(text.contains("delegate to the body: engage") && text.contains("(with strike, dodge)") && text.contains("until"), "{text}");
        assert_eq!(skills_used(&g.root), vec!["strike", "dodge", "wander"]);
        // A leaf: it holds no node of its own, so preorder ids stay one per node.
        assert_eq!(g.nodes, 3);
        // Movement only, no target: valid.
        assert!(from_value(serde_json::json!({"delegate": {"goal": "withdraw"}})).is_ok());
        // Refused: an unknown goal, an unknown field (a cue-to-action recipe has no place), a skill
        // named twice, too many skills.
        assert!(from_value(serde_json::json!({"delegate": {"goal": "dance"}})).unwrap_err().contains("goal"));
        assert!(from_value(serde_json::json!({"delegate": {"goal": "engage", "on_windup": "dodge"}})).is_err());
        assert!(from_value(serde_json::json!({"delegate": {"goal": "engage", "skills": ["strike", "strike"]}})).unwrap_err().contains("twice"));
        let many: Vec<String> = (0..9).map(|i| format!("s{}", char::from(b'a' + i))).collect();
        assert!(from_value(serde_json::json!({"delegate": {"goal": "engage", "skills": many}})).is_err());
        // A graph without one does not delegate.
        assert!(!delegates(&from_value(serde_json::json!({"do": {"skill": "wander"}})).unwrap().root));
    }

    #[test]
    fn judged_reads_a_cached_value_or_its_fallback() {
        let g = from_value(serde_json::json!({"first": [
            {"if": {"cond": {"judged": {"q": "fight_risk", "above": 0.7}}, "then": {"do": {"skill": "flee", "target": "attacker"}}}},
            {"if": {"cond": {"judged": {"q": "stranger", "is": "hostile", "else": true}}, "then": {"do": {"skill": "wait"}}}},
            {"do": {"skill": "wander"}}]})).unwrap();
        let text = outline(&g.root);
        assert!(text.contains("judged fight_risk > 0.7 (else no)") && text.contains("judged stranger is hostile (else yes)"), "{text}");
        let j = |v: serde_json::Value| serde_json::from_value::<Judged>(v).unwrap();
        let risk = j(serde_json::json!({"q": "fight_risk", "above": 0.7}));
        assert!(risk.test(Some((0.9, ""))) && !risk.test(Some((0.4, ""))) && !risk.test(None), "no judgment: the fallback (false)");
        let hostile = j(serde_json::json!({"q": "stranger", "is": "hostile", "else": true}));
        assert!(hostile.test(Some((0.8, "Hostile"))) && !hostile.test(Some((0.8, "friendly"))) && hostile.test(None));
        assert!(from_value(serde_json::json!({"if": {"cond": {"judged": {"q": "x"}}, "then": {"wait": 1}}})).is_err(), "a comparison is required");
        let (lenient, _) = from_value_lenient(serde_json::json!({"if": {"judged": {"question": "fight_risk", "above": 0.6, "fallback": true}}, "then": {"do": "flee", "target": "attacker"}})).unwrap();
        assert!(outline(&lenient.root).contains("judged fight_risk > 0.6 (else yes)"));
    }
    use super::*;

    #[test]
    fn parses_compact_and_labeled_forms() {
        let g = parse(
            r#"{"first":{"label":"daily life","children":[
                {"if":{"cond":{"all":[{"hunger":{"above":60}},{"has":{"item":"berries"}}]},"then":{"do":{"skill":"eat","item":"berries"}}}},
                {"if":{"cond":{"believes":"wolves_hunt_at_night"},"then":{"do":{"skill":"goto","target":"home"}}}},
                {"seq":[{"do":{"skill":"gather","target":{"nearest":"berry_bush"}}},{"say":{"text":"Found food!","to":{"nearest":{"kind":"person","relation":"friend"}}}},{"wait":2}]},
                {"think":"nothing left to do"}
            ]}}"#,
        )
        .unwrap();
        assert_eq!(g.nodes, 10);
        assert!(outline(&g.root).contains("believes wolves_hunt_at_night > 0.5"));
        let back = parse(&g.to_json()).unwrap();
        assert_eq!(back.root, g.root);
    }

    #[test]
    fn seed_instincts_are_valid() {
        let all: serde_json::Value = serde_json::from_str(include_str!("../../seeds/instincts.json")).unwrap();
        for (kind, g) in all.as_object().unwrap() {
            from_value(g.clone()).unwrap_or_else(|e| panic!("{kind}: {e}"));
        }
    }

    #[test]
    fn rejects_unknown_skill_and_missing_target() {
        assert!(parse(r#"{"do":{"skill":"teleport"}}"#).unwrap_err().contains("unknown skill"));
        assert!(parse(r#"{"do":{"skill":"gather"}}"#).unwrap_err().contains("needs a target"));
        assert!(parse(r#"{"do":{"skill":"gather","target":{"nearest":"unicorn"}}}"#).is_err());
    }
}

#[cfg(test)]
mod repertoire_tests {
    use super::*;

    #[test]
    fn desires_and_routines_parse_expand_and_validate() {
        let top = from_value(serde_json::json!({"desires": [
            {"want": "eat", "weight": {"base": 0.1, "hunger": 1.5}, "do": {"routine": "find food"}},
            {"want": "company", "weight": 0.4, "do": "visit friends"},
            {"want": "rest", "weight": {"tired": 1.2, "night": 0.5, "mood": 3}, "do": {"do": "sleep"}}
        ]}))
        .unwrap();
        let routines = |name: &str| -> Option<Node> {
            match name {
                "find food" => Some(from_value(serde_json::json!({"first": [{"if": {"has": {"item": "food"}}, "then": {"do": "eat", "item": "food"}}, {"routine": "gather berries"}]})).unwrap().root),
                "gather berries" => Some(from_value(serde_json::json!({"do": "gather", "target": {"nearest": "berry_bush"}})).unwrap().root),
                _ => None,
            }
        };
        let g = validate_compiled(expand(&top.root, &routines)).unwrap();
        let out = outline(&g.root);
        assert!(out.contains("routine:find food") && out.contains("routine:gather berries"), "{out}");
        assert!(out.contains("routine:visit friends") && out.contains("which I don't have"), "{out}");
        assert!(out.contains("hunger×1.5"), "{out}");
        assert_eq!(routines_called(&top.root), vec!["find food", "visit friends"]);
    }
}

#[cfg(test)]
mod seed_repertoire_tests {
    use super::*;

    #[test]
    fn a_plan_is_weighed_among_desires() {
        let top = parse(r#"{"desires": [{"want": "food", "weight": {"hunger": 1.5}, "do": {"routine": "eat"}}]}"#).unwrap().root;
        let once = with_plan(&top, Weight { base: 0.6, ..Default::default() }).unwrap();
        let twice = with_plan(&once, Weight { base: 0.3, ..Default::default() }).unwrap();
        let Node::Desires(ds) = twice else { panic!() };
        assert_eq!(ds.len(), 2);
        assert_eq!(ds[0].weight.base, 0.3);
        assert!(with_plan(&Node::Wait(1.0), Weight::default()).is_none());
        // The mind sends it back through the lenient parser: it must survive unchanged.
        let v = serde_json::to_value(&once).unwrap();
        let (g, pruned) = from_value_lenient(v).unwrap();
        assert!(pruned.is_empty(), "{pruned:?}");
        assert_eq!(g.root, once);
    }

    /// The island's own starting ways (docs/TOWN_LIFE.md): every routine fits a person's body
    /// with nothing pruned, and each occupation's compiled top level (the repertoire's common
    /// routines, overridden by the seed's) stays within the compiled limits.
    #[test]
    fn island_ways_are_valid() {
        let seed: serde_json::Value = serde_json::from_str(include_str!("../../seeds/island.json")).unwrap();
        let r: serde_json::Value = serde_json::from_str(include_str!("../../seeds/repertoire.json")).unwrap();
        let person = crate::species::parse(include_str!("../../seeds/species.json")).unwrap().remove("person").unwrap();
        let ways = &seed["ways"];
        let mut common = r["common"].as_object().unwrap().clone();
        for (k, g) in ways["common"].as_object().unwrap() {
            common.insert(k.clone(), g.clone());
        }
        let mut routines = std::collections::HashMap::new();
        for (name, g) in &common {
            let (g, pruned) = from_value_for(g.clone(), &person).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(pruned.is_empty(), "{name}: {pruned:?}");
            routines.insert(name.clone(), g.root);
        }
        let top = ways["top"].to_string();
        for (occ, o) in ways["occupations"].as_object().unwrap() {
            let (g, pruned) = from_value_for(o["graph"].clone(), &person).unwrap_or_else(|e| panic!("{occ}: {e}"));
            assert!(pruned.is_empty(), "{occ}: {pruned:?}");
            let work = o["routine"].as_str().unwrap().to_string();
            let mut mine = routines.clone();
            mine.insert(work.clone(), g.root);
            let t = parse(&top.replace("\"WORK\"", &serde_json::to_string(&work).unwrap())).unwrap();
            for called in routines_called(&t.root) {
                assert!(mine.contains_key(&called), "{occ}: missing routine {called}");
            }
            validate_compiled(expand(&t.root, &|n: &str| mine.get(n).cloned())).unwrap_or_else(|e| panic!("{occ}: {e}"));
        }
        // Every occupation the seed's settlements draw has a workplace and starting ways.
        for set in ["towns", "villages"] {
            for t in seed[set].as_array().unwrap() {
                for occ in t["occupations"].as_object().unwrap().keys() {
                    assert!(seed["town_life"]["work"].get(occ).is_some(), "{occ} has no workplace");
                    assert!(ways["occupations"].get(occ).is_some(), "{occ} has no starting ways");
                }
            }
        }
    }

    #[test]
    fn seed_repertoire_is_valid() {
        let r: serde_json::Value = serde_json::from_str(include_str!("../../seeds/repertoire.json")).unwrap();
        for (name, g) in r["common"].as_object().unwrap() {
            from_value(g.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let person = crate::species::parse(include_str!("../../seeds/species.json")).unwrap().remove("person").unwrap();
        for set in ["occupations", "makers"] {
            for (occ, o) in r[set].as_object().unwrap() {
                let (_, pruned) = from_value_for(o["graph"].clone(), &person).unwrap_or_else(|e| panic!("{set} {occ}: {e}"));
                assert!(pruned.is_empty(), "{set} {occ}: {pruned:?}");
            }
        }
        let top = serde_json::to_string(&r["top"]).unwrap().replace("WORK", "fishing");
        parse(&top).unwrap();
        // Animal ways: every routine within the species' body and size, and the desires compile.
        let species = crate::species::parse(include_str!("../../seeds/species.json")).unwrap();
        for (kind, ways) in r["species"].as_object().unwrap() {
            let sp = species.get(kind).unwrap();
            let mut routines = std::collections::HashMap::new();
            for (name, g) in ways["routines"].as_object().unwrap() {
                let (g, pruned) = from_value_for(g.clone(), sp).unwrap_or_else(|e| panic!("{kind} {name}: {e}"));
                assert!(pruned.is_empty(), "{kind} {name}: {pruned:?}");
                routines.insert(name.clone(), g.root);
            }
            let top = parse(&ways["top"].to_string()).unwrap();
            for called in routines_called(&top.root) {
                assert!(routines.contains_key(&called), "{kind}: missing routine {called}");
            }
            validate_compiled(expand(&top.root, &|n: &str| routines.get(n).cloned())).unwrap_or_else(|e| panic!("{kind}: {e}"));
        }
    }
}

/// The wolves' spacing reflex (docs/PACK_MIND.md, decision 1; the `pack_reflex` law): a graph
/// (an instinct, or a routine of the species' ways) in which every attack on the nearest person
/// or deer, guarded or not, in either form (`{"do": {"skill": "attack", ...}}` or `{"do":
/// "attack", ...}`), becomes two weighted desires: "keep apart from mates" (1.2), which acts while
/// another wolf is within [`REFLEX_MATE_M`] and the prey within [`REFLEX_PREY_M`], holding
/// [`REFLEX_BAND`] from the nearest prey at a run and [`REFLEX_APART_M`] from other wolves one
/// sees; and the hunt as it was (1). It names a kind, as the hunt already does, never one
/// creature or a role, and it is an ordinary part of the graph, which the wolf's mind may change.
pub fn with_pack_reflex(graph: &serde_json::Value) -> serde_json::Value {
    use serde_json::{json, Value};
    fn keep_apart(prey: &str) -> Value {
        json!({"want": "keep apart from mates", "weight": {"base": 1.2}, "do": {"if": {
            "cond": {"all": [{"near": {"target": {"nearest": "wolf"}, "within": REFLEX_MATE_M}}, {"near": {"target": {"nearest": prey}, "within": REFLEX_PREY_M}}]},
            "then": {"do": {"skill": "keep_distance", "target": {"nearest": prey}, "min": REFLEX_BAND.0, "max": REFLEX_BAND.1, "run": true, "apart": REFLEX_APART_M}}}}})
    }
    /// The prey of a hunt step: `{"do": {"skill": "attack", "target": {"nearest": K}}}` or
    /// `{"do": "attack", "target": {"nearest": K}}`, K a person or a deer.
    fn hunt(o: &serde_json::Map<String, Value>) -> Option<String> {
        let d = o.get("do")?;
        let (skill, target) = match d {
            Value::Object(a) => (a.get("skill")?.as_str()?, a.get("target")?),
            Value::String(k) => (k.as_str(), o.get("target")?),
            _ => return None,
        };
        let prey = target.get("nearest")?.as_str()?;
        (skill == "attack" && matches!(prey, "person" | "deer")).then(|| prey.to_string())
    }
    fn walk(n: &Value) -> Value {
        match n {
            Value::Object(o) => match hunt(o) {
                Some(prey) => json!({"desires": [keep_apart(&prey), {"want": "hunt", "weight": {"base": 1.0}, "do": n}]}),
                None => Value::Object(o.iter().map(|(k, v)| (k.clone(), walk(v))).collect()),
            },
            Value::Array(a) => Value::Array(a.iter().map(walk).collect()),
            v => v.clone(),
        }
    }
    walk(graph)
}

/// How near another wolf must be for the reflex to act (m).
pub const REFLEX_MATE_M: f32 = 3.0;
/// How near the prey must be (m).
pub const REFLEX_PREY_M: f32 = 6.0;
/// The band held from the prey (m).
pub const REFLEX_BAND: (f32, f32) = (3.0, 5.0);
/// How far it keeps from other wolves it sees (`apart`, m).
pub const REFLEX_APART_M: f32 = 4.0;

/// Whether a starting instinct named `name` (instincts.json) is a grown wolf's, which the
/// reflex applies to (`wolf`, `wolf_bold`; not a pup's `wolf_young`).
pub fn reflex_applies(name: &str) -> bool {
    name == "wolf" || (name.starts_with("wolf_") && name != "wolf_young")
}

#[cfg(test)]
mod pack_reflex_tests {
    use super::*;

    #[test]
    fn the_reflex_sits_beside_every_hunt_and_the_graph_still_parses() {
        let all: serde_json::Value = serde_json::from_str(include_str!("../../seeds/instincts.json")).unwrap();
        for name in ["wolf", "wolf_bold"] {
            let g = with_pack_reflex(&all[name]);
            let text = g.to_string();
            parse(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
            // One reflex per hunt, guarded or bare: two each (people and deer).
            assert_eq!(text.matches("keep apart from mates").count(), 2, "{name}");
            assert!(text.contains("\"apart\":4.0") || text.contains("\"apart\":4"), "{text}");
        }
        // A pup's instinct and a person's are left as they are.
        assert!(!reflex_applies("wolf_young") && !reflex_applies("person") && reflex_applies("wolf") && reflex_applies("wolf_bold"));
        assert_eq!(with_pack_reflex(&all["person"]).to_string().matches("keep apart").count(), 0);
        // The species' ways (repertoire.json): the shorthand form, in the `hunt` routine.
        let rep: serde_json::Value = serde_json::from_str(include_str!("../../seeds/repertoire.json")).unwrap();
        let hunt = with_pack_reflex(&rep["species"]["wolf"]["routines"]["hunt"]);
        assert_eq!(hunt.to_string().matches("keep apart from mates").count(), 2, "{hunt}");
        parse(&hunt.to_string()).unwrap();
        // An attack on whoever hurt it is not a hunt: left as it is.
        let safe = with_pack_reflex(&rep["species"]["wolf"]["routines"]["stay safe"]);
        assert_eq!(safe, rep["species"]["wolf"]["routines"]["stay safe"]);
    }
}
