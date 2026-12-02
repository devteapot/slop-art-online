//! Lenient front end for model-written behavior graphs. Accepts the flat forms taught to
//! models (`{"if": C, "then": N}`, `{"do": "gather", "target": T}`, `{"say": "hi"}`), the
//! nested canonical forms, and common slips (skills used as node keys, nulls, `and`/`or`,
//! `>`/`<`). Produces the canonical JSON the typed parser accepts, or an error naming the
//! exact path and the fix.

use crate::catalog;
use serde_json::{json, Map, Value};

use std::cell::RefCell;

thread_local! {
    static WARNINGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The body the graph is written for (while normalizing a species-specific graph).
    static BODY: RefCell<Option<crate::species::Species>> = const { RefCell::new(None) };
}

/// Words a reply copied from a format example instead of writing (`{"say": "text"}` from the
/// grammar's own line once made bodies say the word "text" aloud: docs/MODEL_COST.md,
/// sample `talk-00`).
pub fn placeholder_words(text: &str) -> bool {
    let t = text.trim().trim_matches(|c: char| matches!(c, '<' | '>' | '"' | '\'' | '“' | '”' | '.' | '…' | '[' | ']' | '(' | ')') || c.is_whitespace());
    t.is_empty() || matches!(t.to_lowercase().as_str(), "text" | "words" | "the words" | "your words" | "what you say" | "your words here" | "message")
}

/// A line as it is heard: the `#<id>` handles a mind is shown people by (`{someone=#3}`) are not
/// words anyone hears. `refer(id)` is how the speaker refers to that one (`common::label_for`:
/// a name it knows, else "a stranger", "a wolf"), or `None` when the id names no one, and the
/// text is then left as written.
///
/// - `Maud (#3)`: the aside goes (`Maud`);
/// - `the archer #9`: the noun already refers, and the id goes (`the archer`);
/// - otherwise the id is said as the speaker refers to them, pointing: `#9 strikes me` →
///   `that stranger strikes me` (`That stranger` to begin a sentence), `#3` → `Maud Marrow`.
///
/// r2e (docs/TRIALS.md): 3 of 68 lines carried an id, said by deliberations whose prompts name
/// everyone by one. Players, minds and graphs all speak through `speech::speak`, which applies it.
pub fn spoken_without_ids(text: &str, refer: impl Fn(u32) -> Option<String>) -> String {
    const DETERMINERS: [&str; 5] = ["the", "that", "this", "these", "those"];
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let starts_id = c == '#' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit()) && !(i > 0 && chars[i - 1].is_alphanumeric());
        if !starts_id {
            out.push(c);
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
        let digits: String = chars[i + 1..j].iter().collect();
        let followed_by_word = chars.get(j).is_some_and(|c| c.is_alphanumeric() || *c == '_');
        let Some(label) = digits.parse::<u32>().ok().filter(|_| !followed_by_word).and_then(&refer) else {
            out.extend(&chars[i..j]);
            i = j;
            continue;
        };
        // `(#3)`: an aside repeating whom the words already name.
        if out.ends_with('(') && chars.get(j) == Some(&')') {
            out.pop();
            while out.ends_with(' ') {
                out.pop();
            }
            i = j + 1;
            continue;
        }
        let before = out.trim_end_matches(' ');
        let words: Vec<&str> = before.rsplit(|c: char| c.is_whitespace()).take(2).collect();
        let is_det = |w: &str| DETERMINERS.contains(&w.to_lowercase().as_str());
        let is_noun = |w: &str| !w.is_empty() && w.chars().all(|c| c.is_alphabetic() || c == '\'' || c == '-');
        if out.ends_with(' ') && words.len() == 2 && is_noun(words[0]) && !is_det(words[0]) && is_det(words[1]) {
            // `the archer #9`: the id goes with the space before it.
            let keep = before.len();
            out.truncate(keep);
            i = j;
            continue;
        }
        // `the #9`: the determiner gives way to the speaker's own words for them.
        if out.ends_with(' ') && words.first().is_some_and(|w| is_det(w)) {
            let keep = before.len() - words[0].len();
            out.truncate(keep);
        }
        let pointing = if let Some(rest) = label.strip_prefix("a ").or_else(|| label.strip_prefix("an ")) {
            format!("that {rest}")
        } else if label.starts_with("someone") {
            "that one".to_string()
        } else {
            label
        };
        let opening = out.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '“' | '"' | '\'' | '‘' | '(' | '—' | '–'));
        let sentence_start = opening.is_empty() || opening.ends_with(['.', '!', '?']);
        out.push_str(&if sentence_start { capitalize(&pointing) } else { pointing });
        i = j;
    }
    out
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// A say node must carry words; a format placeholder is pruned with the reason, like any other
/// invalid branch, so the next deliberation is told instead of the body speaking it.
fn spoken(text: &str, path: &str) -> Result<(), String> {
    if placeholder_words(text) {
        return Err(format!("{path}.say: {text:?} is the format's placeholder, not words; write the words to say"));
    }
    Ok(())
}

/// Normalize for a particular body: skills it lacks, speech it cannot make and signals
/// outside its vocabulary are pruned like any other invalid branch.
pub fn graph_for(v: Value, body: &crate::species::Species) -> Result<(Value, Vec<String>), String> {
    BODY.with(|b| *b.borrow_mut() = Some(body.clone()));
    let r = graph(v);
    BODY.with(|b| *b.borrow_mut() = None);
    r
}

fn body_check(path: &str, skill: &str, item: Option<&str>) -> Result<(), String> {
    BODY.with(|b| {
        let b = b.borrow();
        let Some(sp) = b.as_ref() else { return Ok(()) };
        if skill == "say" && !sp.speaks {
            return Err(format!("{path}: you have no words; use {{\"do\": \"signal\", \"item\": one of {:?}}}", sp.signals.keys().collect::<Vec<_>>()));
        }
        if skill != "say" && !sp.allows(skill) {
            return Err(format!("{path}.do: your body cannot `{skill}`"));
        }
        if skill == "signal" {
            let i = item.unwrap_or_default();
            if !sp.signals.contains_key(i) {
                return Err(format!("{path}.do: unknown signal `{i}`; yours are {:?}", sp.signals.keys().collect::<Vec<_>>()));
            }
        }
        Ok(())
    })
}

/// Normalize a whole graph, pruning invalid children of composites. Returns the
/// canonical JSON and a description of every pruned branch.
pub fn graph(v: Value) -> Result<(Value, Vec<String>), String> {
    WARNINGS.with(|w| w.borrow_mut().clear());
    let r = node(v, "graph");
    let warnings = WARNINGS.with(|w| std::mem::take(&mut *w.borrow_mut()));
    r.map(|v| (v, warnings))
}

const NODES: &str = "first, seq, if, do, say, wait, think, routine, desires";
const WEIGHTS: &[&str] = &["base", "hunger", "tired", "hurt", "night", "day", "threatened", "alone", "company", "winter", "longing", "courted", "starving", "exhausted", "rain", "hailed", "commotion", "bedtime", "evening", "work_hours"];
const CONDS: &str = "hunger, energy, health, stamina, hour, threatened, has, sees, smells, near, count, health_of, doing, hurt_within, heard_within, hailed, night, bedtime, evening, work_hours, raining, moving, believes, judged, chance, all, any, not";

fn strip_nulls(m: Map<String, Value>) -> Map<String, Value> {
    m.into_iter().filter(|(_, v)| !v.is_null()).collect()
}

fn alias_node_key(k: &str) -> &str {
    match k {
        "sequence" | "steps" => "seq",
        "priority" | "selector" | "select" | "fallback" | "choose" => "first",
        "when" => "if",
        "action" => "do",
        "speak" => "say",
        "sleep_for" | "pause" => "wait",
        "reconsider" | "reflect" => "think",
        other => other,
    }
}

pub fn node(v: Value, path: &str) -> Result<Value, String> {
    match v {
        Value::String(s) if catalog::skills().has(&s) => Ok(json!({"do": {"skill": s}})),
        Value::String(s) => Err(format!("{path}: expected a node object, got the string \"{s}\"; a node is one of {NODES}")),
        Value::Array(a) => node(json!({"first": a}), path),
        Value::Object(m) => {
            let m: Map<String, Value> = strip_nulls(m).into_iter().map(|(k, v)| (alias_node_key(&k).to_string(), v)).collect();
            if m.contains_key("if") {
                return if_node(m, path);
            }
            if m.contains_key("do") {
                return do_node(m, path);
            }
            for key in ["first", "seq"] {
                if let Some(v) = m.get(key) {
                    return composite(key, v.clone(), m.get("label").cloned(), path);
                }
            }
            if let Some(v) = m.get("say") {
                body_check(path, "say", None)?;
                let (text, to, way) = match v {
                    Value::String(s) => (s.clone(), m.get("to").cloned(), m.get("way").cloned()),
                    Value::Object(o) => (
                        o.get("text").and_then(|t| t.as_str()).unwrap_or_default().to_string(),
                        o.get("to").cloned().filter(|t| !t.is_null()).or_else(|| m.get("to").cloned()),
                        o.get("way").cloned().filter(|t| !t.is_null()).or_else(|| m.get("way").cloned()),
                    ),
                    _ => return Err(format!("{path}.say: expected text")),
                };
                spoken(&text, path)?;
                let mut out = json!({"say": {"text": text}});
                if let Some(to) = to {
                    out["say"]["to"] = target(to, &format!("{path}.say.to"))?;
                }
                way_of(&mut out, way, path)?;
                return Ok(out);
            }
            if let Some(v) = m.get("wait") {
                let secs = match v {
                    Value::Number(n) => n.as_f64().unwrap_or(3.0),
                    Value::String(s) => s.trim_end_matches('s').trim().parse().map_err(|_| format!("{path}.wait: expected seconds"))?,
                    Value::Object(o) => o.get("seconds").or_else(|| o.get("secs")).and_then(|x| x.as_f64()).ok_or_else(|| format!("{path}.wait: expected seconds"))?,
                    _ => return Err(format!("{path}.wait: expected seconds")),
                };
                return Ok(json!({"wait": secs.clamp(0.5, 120.0)}));
            }
            if let Some(v) = m.get("routine") {
                let name = match v {
                    Value::String(s) => s.trim().to_string(),
                    Value::Object(o) => o.get("name").and_then(|n| n.as_str()).unwrap_or_default().trim().to_string(),
                    _ => String::new(),
                };
                if name.is_empty() {
                    return Err(format!("{path}.routine: expected a routine name"));
                }
                return Ok(json!({"routine": name}));
            }
            if let Some(v) = m.get("desires").or_else(|| m.get("wants")) {
                return desires(v.clone(), path);
            }
            // A delegated leaf (docs/NEURAL_BODY.md §3(c)) passes as written, its target read as
            // any target: whether the world allows it is the authority's to say at install.
            if let Some(v) = m.get("delegate") {
                let mut d = v.clone();
                if let Some(t) = d.get("target").cloned().filter(|t| !t.is_null()) {
                    d["target"] = target(t, &format!("{path}.delegate.target"))?;
                }
                return Ok(json!({"delegate": d}));
            }
            if let Some(v) = m.get("think") {
                let reason = match v {
                    Value::String(s) => s.clone(),
                    Value::Object(o) => o.get("reason").and_then(|r| r.as_str()).unwrap_or("reconsider").to_string(),
                    _ => "reconsider".into(),
                };
                return Ok(json!({"think": reason}));
            }
            // A skill used directly as the node key: {"flee": {"target": "attacker"}}.
            if m.len() == 1 || m.keys().any(|k| catalog::skills().has(k)) {
                if let Some((k, v)) = m.iter().find(|(k, _)| catalog::skills().has(k)) {
                    let mut action = Map::new();
                    action.insert("skill".into(), json!(k));
                    match v {
                        Value::Object(o) => action.extend(o.clone()),
                        Value::String(s) if catalog::skills().get(k).is_some_and(|sp| sp.needs_item) => {
                            action.insert("item".into(), json!(s));
                        }
                        Value::String(_) | Value::Number(_) => {
                            action.insert("target".into(), v.clone());
                        }
                        _ => {}
                    }
                    for (ok, ov) in &m {
                        if ok != k {
                            action.entry(ok.clone()).or_insert(ov.clone());
                        }
                    }
                    return do_node(Map::from_iter([("do".to_string(), Value::Object(action))]), path);
                }
            }
            let keys: Vec<&String> = m.keys().collect();
            Err(format!(
                "{path}: unknown node {keys:?}; a node is one of {NODES} (skills go in do, e.g. {{\"do\": \"gather\", \"target\": {{\"nearest\": \"berry_bush\"}}}})"
            ))
        }
        other => Err(format!("{path}: expected a node object, got {other}")),
    }
}

fn composite(key: &str, v: Value, label: Option<Value>, path: &str) -> Result<Value, String> {
    let (children, label) = match v {
        Value::Array(a) => (a, label),
        Value::Object(o) => {
            let label = o.get("label").cloned().or(label);
            match o.get("children").cloned() {
                Some(Value::Array(a)) => (a, label),
                _ => return Err(format!("{path}.{key}: expected a list of child nodes")),
            }
        }
        _ => return Err(format!("{path}.{key}: expected a list of child nodes")),
    };
    let mut kept = Vec::new();
    let mut first_err = None;
    for (i, c) in children.into_iter().enumerate() {
        if c.as_object().map_or(false, |o| o.is_empty()) || c.as_array().map_or(false, |a| a.is_empty()) {
            continue;
        }
        match node(c, &format!("{path}.{key}[{i}]")) {
            Ok(n) => kept.push(n),
            Err(e) => {
                WARNINGS.with(|w| w.borrow_mut().push(format!("dropped {e}")));
                first_err.get_or_insert(e);
            }
        }
    }
    if kept.is_empty() {
        return Err(first_err.unwrap_or_else(|| format!("{path}.{key}: no valid children")));
    }
    if kept.len() > crate::graph::MAX_CHILDREN {
        WARNINGS.with(|w| w.borrow_mut().push(format!("dropped {path}.{key}[{}..]: at most {} children per composite", crate::graph::MAX_CHILDREN, crate::graph::MAX_CHILDREN)));
        kept.truncate(crate::graph::MAX_CHILDREN);
    }
    let children = kept;
    Ok(match label.and_then(|l| l.as_str().map(String::from)) {
        Some(l) => json!({key: {"label": l, "children": children}}),
        None => json!({key: children}),
    })
}

fn desires(v: Value, path: &str) -> Result<Value, String> {
    let Value::Array(items) = v else { return Err(format!("{path}.desires: expected a list of desires")) };
    let mut kept = Vec::new();
    let mut first_err = None;
    for (i, d) in items.into_iter().enumerate() {
        let p = format!("{path}.desires[{i}]");
        let r = (|| -> Result<Value, String> {
            let Value::Object(o) = d else { return Err(format!("{p}: expected {{\"want\", \"weight\", \"do\"}}")) };
            let want = o.get("want").or_else(|| o.get("name")).or_else(|| o.get("label")).and_then(|w| w.as_str()).unwrap_or_default().trim().to_string();
            if want.is_empty() {
                return Err(format!("{p}: a desire needs a \"want\" (what it is for)"));
            }
            let mut weight = Map::new();
            match o.get("weight") {
                Some(Value::Number(n)) => {
                    weight.insert("base".into(), json!(n.as_f64().unwrap_or(0.5)));
                }
                Some(Value::Object(w)) => {
                    for (k, v) in w {
                        if k == "believes" {
                            if let Value::Object(b) = v {
                                let b: Map<String, Value> = b.iter().filter_map(|(k, v)| v.as_f64().map(|x| (k.clone(), json!(x)))).collect();
                                weight.insert("believes".into(), Value::Object(b));
                            }
                        } else if WEIGHTS.contains(&k.as_str()) {
                            if let Some(x) = v.as_f64() {
                                weight.insert(k.clone(), json!(x));
                            }
                        } else {
                            WARNINGS.with(|w| w.borrow_mut().push(format!("{p}.weight: ignored unknown signal `{k}` (signals are {})", WEIGHTS.join(", "))));
                        }
                    }
                }
                _ => {
                    weight.insert("base".into(), json!(0.5));
                }
            }
            let body = o.get("do").or_else(|| o.get("then")).or_else(|| o.get("node")).cloned().ok_or_else(|| format!("{p}: a desire needs \"do\" (a node)"))?;
            let body = match body {
                Value::String(s) if !catalog::skills().has(&s) => json!({"routine": s}),
                other => node(other, &format!("{p}.do"))?,
            };
            Ok(json!({"want": want, "weight": weight, "do": body}))
        })();
        match r {
            Ok(v) => kept.push(v),
            Err(e) => {
                WARNINGS.with(|w| w.borrow_mut().push(format!("dropped {e}")));
                first_err.get_or_insert(e);
            }
        }
    }
    if kept.is_empty() {
        return Err(first_err.unwrap_or_else(|| format!("{path}.desires: no valid desires")));
    }
    kept.truncate(crate::graph::MAX_CHILDREN);
    Ok(json!({"desires": kept}))
}

fn if_node(m: Map<String, Value>, path: &str) -> Result<Value, String> {
    let head = m.get("if").cloned().unwrap_or(Value::Null);
    // Nested canonical form: {"if": {"cond": C, "then": N, "else": N}}.
    let (c, then, otherwise) = match &head {
        Value::Object(o) if o.contains_key("then") || o.contains_key("cond") => {
            let o = strip_nulls(o.clone());
            (o.get("cond").cloned(), o.get("then").cloned().or_else(|| m.get("then").cloned()), o.get("else").cloned().or_else(|| m.get("else").cloned()))
        }
        _ => (Some(head.clone()), m.get("then").cloned(), m.get("else").cloned()),
    };
    let c = c.ok_or_else(|| format!("{path}.if: missing condition"))?;
    let then = then.ok_or_else(|| format!("{path}.if: missing \"then\" node"))?;
    let mut out = Map::new();
    out.insert("cond".into(), cond(c, &format!("{path}.if"))?);
    out.insert("then".into(), node(then, &format!("{path}.then"))?);
    if let Some(e) = otherwise.filter(|e| !e.is_null()) {
        out.insert("else".into(), node(e, &format!("{path}.else"))?);
    }
    Ok(json!({"if": out}))
}


/// A say's way of speaking (`"way": "whisper"`), lowercased; `say` (the default) is left out.
fn way_of(out: &mut Value, way: Option<Value>, path: &str) -> Result<(), String> {
    match way {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(w)) => {
            let w = w.trim().to_lowercase().replace([' ', '-'], "_");
            if w.is_empty() || w == "say" {
                return Ok(());
            }
            out["say"]["way"] = json!(w);
            Ok(())
        }
        Some(_) => Err(format!("{path}.say.way: the name of a way of speaking")),
    }
}

fn do_node(m: Map<String, Value>, path: &str) -> Result<Value, String> {
    let d = m.get("do").cloned().unwrap_or(Value::Null);
    let mut action = match d {
        Value::String(s) => Map::from_iter([("skill".to_string(), json!(s))]),
        Value::Object(o) => strip_nulls(o),
        _ => return Err(format!("{path}.do: expected a skill name or an object with \"skill\"")),
    };
    for (k, v) in &m {
        if k != "do" && !v.is_null() {
            action.entry(k.clone()).or_insert(v.clone());
        }
    }
    let mut out = Map::new();
    let skill = action.get("skill").and_then(|s| s.as_str()).map(|s| s.trim().to_lowercase().replace(' ', "_")).ok_or_else(|| format!("{path}.do: missing \"skill\""))?;
    match skill.as_str() {
        "think" | "reconsider" | "reflect" => {
            let reason = action.get("reason").or_else(|| action.get("text")).and_then(|r| r.as_str()).unwrap_or("reconsider my plan");
            return Ok(json!({"think": reason}));
        }
        "say" | "speak" | "talk" => {
            body_check(path, "say", None)?;
            let text = action.get("text").or_else(|| action.get("message")).and_then(|r| r.as_str()).ok_or_else(|| format!("{path}.do: say needs text"))?;
            spoken(text, path)?;
            let mut out = json!({"say": {"text": text}});
            if let Some(t) = action.get("to").or_else(|| action.get("target")).cloned() {
                out["say"]["to"] = target(t, &format!("{path}.say.to"))?;
            }
            way_of(&mut out, action.get("way").cloned(), path)?;
            return Ok(out);
        }
        _ => {}
    }
    let all = catalog::skills();
    let spec = all.get(&skill).ok_or_else(|| format!("{path}.do: unknown skill `{skill}`; skills are {}", all.names().collect::<Vec<_>>().join(", ")))?;
    out.insert("skill".into(), json!(skill));
    let item = action.get("item").or_else(|| action.get("what")).or_else(|| action.get("object")).or_else(|| action.get("kind")).cloned();
    // A blow does its full damage; there is no hurt or kill mode. A model or an older graph
    // that still says one is told the word was dropped.
    if !spec.needs_item {
        for key in ["item", "mode", "intent"] {
            if let Some(w) = action.get(key).and_then(|m| m.as_str()).filter(|w| force_word(w)) {
                WARNINGS.with(|ws| ws.borrow_mut().push(format!("{path}.do.{key}: dropped `{w}`: a blow does its full damage and kills at 0 health (there is no hurt or kill mode); to frighten without harm, threaten")));
            }
        }
    }
    if let Some(Value::String(i)) = item {
        if spec.needs_item {
            out.insert("item".into(), json!(match skill.as_str() {
                "signal" => i.trim().to_lowercase().replace(' ', "_"),
                "teach" => catalog::technique_name(&i.trim().to_lowercase().replace(' ', "_")).to_string(),
                _ => fix_item(&i),
            }));
        }
    }
    if spec.needs_item && !out.contains_key("item") {
        return Err(format!("{path}.do: skill `{skill}` needs an item"));
    }
    if let Some(q) = action.get("qty").or_else(|| action.get("amount")).or_else(|| action.get("count")).or_else(|| action.get("quantity")).or_else(|| action.get("seconds")) {
        if let Some(n) = q.as_f64() {
            out.insert("qty".into(), json!(n.max(0.0).round() as u64));
        }
    }
    if let Some(Value::String(t)) = action.get("text").or_else(|| action.get("words")).or_else(|| action.get("message")) {
        out.insert("text".into(), json!(t.chars().take(400).collect::<String>()));
    }
    // Running on the way: true or false (a word a model writes for it too).
    match action.get("run").or_else(|| action.get("running")).or_else(|| action.get("hurry")) {
        Some(Value::Bool(b)) => {
            out.insert("run".into(), json!(*b));
        }
        Some(Value::String(w)) => match w.trim().to_lowercase().as_str() {
            "true" | "yes" | "run" | "fast" => {
                out.insert("run".into(), json!(true));
            }
            "false" | "no" | "walk" => {
                out.insert("run".into(), json!(false));
            }
            _ => {}
        },
        _ => {}
    }
    if crate::steer::INTENTS.contains(&skill.as_str()) {
        spacing(&mut out, &action, &skill, path)?;
    }
    if skill == "rework" {
        let name =out.get("item").and_then(|i| i.as_str()).unwrap_or_default().to_string();
        let raw = action.get("item").or_else(|| action.get("what")).and_then(|i| i.as_str()).unwrap_or(&name);
        out.insert("item".into(), json!(routine_name(raw)));
        let text = if action.get("retire").and_then(|r| r.as_bool()) == Some(true) {
            "retire".to_string()
        } else {
            let g = action.get("graph").or_else(|| action.get("routine")).or_else(|| action.get("new")).cloned().ok_or_else(|| format!("{path}.do: rework needs the new version as \"graph\" (or \"retire\": true)"))?;
            node(g, &format!("{path}.do.graph"))?.to_string()
        };
        out.insert("text".into(), json!(text));
    }
    if let Some(Value::String(t)) = action.get("topic").or_else(|| action.get("technique")).or_else(|| action.get("about")) {
        out.insert("topic".into(), json!(catalog::technique_name(&t.trim().to_lowercase())));
    }
    if let Some(Value::String(w)) = action.get("want").or_else(|| action.get("for")).or_else(|| action.get("in_return")) {
        out.insert("want".into(), json!(fix_item(w)));
        let q = action.get("want_qty").or_else(|| action.get("for_qty")).and_then(|q| q.as_f64()).unwrap_or(1.0);
        out.insert("want_qty".into(), json!(q.max(1.0).round() as u64));
    }
    // What an answer (accept, decline) is about: the id of the trade offer, proposal or family
    // offer seen, for a skill whose spec reads it. Elsewhere the words are ignored, as before.
    for (key, alias) in [("offer", "offer_id"), ("record", "record_id"), ("bond", "bond_id")] {
        if !spec.args.iter().any(|a| a == key) {
            continue;
        }
        if let Some(v) = action.get(key).or_else(|| action.get(alias)).filter(|v| !v.is_null()) {
            let id = v.as_u64().or_else(|| v.as_f64().filter(|f| *f >= 0.0 && f.fract() == 0.0).map(|f| f as u64)).or_else(|| v.as_str().and_then(|s| s.trim().trim_start_matches('#').parse::<u64>().ok()));
            match id {
                Some(0) => {},
                Some(n) => {
                    out.insert(key.into(), json!(n));
                },
                _ => return Err(format!("{path}.do.{key}: the id of the {} you answer (a whole number from what you were asked)", match key { "offer" => "trade offer", "record" => "proposal", _ => "family offer" })),
            }
        }
    }
    if let Some(t) = action.get("target").or_else(|| action.get("to")).or_else(|| action.get("from")).cloned() {
        // Any skill may be aimed (read a sign, build a wall there, sleep in a shelter: the body
        // walks there first); only wandering and waiting ignore a target.
        if !matches!(skill.as_str(), "wander" | "wait") {
            out.insert("target".into(), target(t, &format!("{path}.do.target"))?);
        }
    }
    body_check(path, &skill, out.get("item").and_then(|i| i.as_str()))?;
    if spec.needs_target && !out.contains_key("target") {
        return Err(format!("{path}.do: skill `{skill}` needs a target"));
    }
    if let Some(i) = out.get("item").and_then(|i| i.as_str()).filter(|_| skill != "signal" && skill != "rework" && spec.needs_item) {
        let known = i == "food" || catalog::item(i).is_some() || catalog::is_structure(i) || catalog::TERRAIN_BUILDS.contains(&i) || catalog::technique(i).is_some() || spec.items.iter().any(|w| w == i);
        if !known {
            return Err(format!("{path}.do: unknown item `{i}`; items are food, {}", catalog::item_names().join(", ")));
        }
    }
    Ok(json!({"do": out}))
}

/// Metres written as a number or as words a model writes for one ("4", "4 m", "4.5m").
fn metres(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| {
        let s = v.as_str()?.trim().to_lowercase();
        let s = s.trim_end_matches("metres").trim_end_matches("meters").trim_end_matches("tiles").trim_end_matches('m').trim();
        s.parse::<f64>().ok()
    })
}

/// A movement intent's distances (`steer::Spacing`): `keep_distance` a band (`min`, `max`, or
/// `range: [min, max]`), `circle` a `radius` and a `side` (left or right as one faces it),
/// `close_in`, `follow` and `back_off` a `distance`. Checked by the rules' own check, which says
/// what to write instead.
fn spacing(out: &mut Map<String, Value>, action: &Map<String, Value>, skill: &str, path: &str) -> Result<(), String> {
    let get = |keys: &[&str]| keys.iter().find_map(|k| action.get(*k).filter(|v| !v.is_null()));
    let num = |keys: &[&str], name: &str| -> Result<Option<f32>, String> {
        match get(keys) {
            None => Ok(None),
            Some(v) => metres(v).map(|m| Some(m as f32)).ok_or_else(|| format!("{path}.do.{name}: metres, as a number")),
        }
    };
    let mut s = crate::steer::Spacing::default();
    match skill {
        "keep_distance" => {
            if let Some(Value::Array(r)) = get(&["range", "band", "between"]) {
                if r.len() == 2 {
                    s.min = metres(&r[0]).map(|m| m as f32);
                    s.max = metres(&r[1]).map(|m| m as f32);
                }
            }
            s.min = num(&["min", "min_m", "near", "at_least"], "min")?.or(s.min);
            s.max = num(&["max", "max_m", "far", "at_most"], "max")?.or(s.max);
        }
        "circle" => {
            s.radius = num(&["radius", "r", "distance", "dist"], "radius")?;
            s.side = match get(&["side", "direction", "dir"]) {
                None => None,
                Some(Value::String(w)) => Some(crate::steer::side_of(w).ok_or_else(|| format!("{path}.do.side: \"left\" or \"right\" (as you face it), not {w:?}"))?),
                Some(v) => match v.as_f64() {
                    Some(n) if n != 0.0 => Some(n.signum() as f32),
                    _ => return Err(format!("{path}.do.side: \"left\" or \"right\" (as you face it)")),
                },
            };
        }
        _ => s.distance = num(&["distance", "dist", "keep", "gap", "metres", "meters"], "distance")?,
    }
    s.apart = num(&["apart", "apart_m", "spread", "keep_apart"], "apart")?;
    s.check(skill).map_err(|e| format!("{path}.do: {e}"))?;
    for (k, v) in [("min", s.min), ("max", s.max), ("radius", s.radius), ("side", s.side), ("distance", s.distance), ("apart", s.apart)] {
        if let Some(v) = v {
            // Kept to the centimetre, as written (an f32 widened as is reads 0.800000011920929).
            out.insert(k.into(), json!((v as f64 * 100.0).round() / 100.0));
        }
    }
    Ok(())
}

/// Whether a word says how hard a blow is meant to be ("hurt", "beat", "kill", "to kill"...).
/// Blows have no such mode; normalization drops these words and says so.
pub fn force_word(m: &str) -> bool {
    let m = m.trim().to_lowercase();
    let m = m.strip_prefix("to ").unwrap_or(&m);
    matches!(m, "hurt" | "beat" | "wound" | "subdue" | "harm" | "injure" | "punish" | "defend" | "nonlethal" | "non-lethal" | "kill" | "slay" | "death" | "lethal" | "murder" | "hunt")
}

/// Map loose item names onto the catalog (`raw meat` → `meat`, `Cooked Fish` → `cooked_fish`).
/// A routine's name as kept: trimmed, lower case, words apart ("Stay_Safe" → "stay safe").
pub fn routine_name(n: &str) -> String {
    n.trim().to_lowercase().replace('_', " ").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect()
}

pub fn fix_item(i: &str) -> String {
    let mut s = i.trim().to_lowercase().replace([' ', '-'], "_");
    if let Some(rest) = s.strip_prefix("raw_") {
        s = rest.to_string();
    }
    match s.as_str() {
        "berry" => "berries".into(),
        "fibre" | "reed" | "reeds" => "fiber".into(),
        "stones" | "rock" | "rocks" => "stone".into(),
        "logs" | "log" | "timber" => "wood".into(),
        "any_food" | "meal" => "food".into(),
        _ => s,
    }
}

pub fn target(v: Value, path: &str) -> Result<Value, String> {
    Ok(match v {
        // An id written as a string ("12", "#12"), as some models write it.
        Value::String(s) if reply_id(&Value::String(s.clone())).is_some() => json!({"id": reply_id(&Value::String(s.clone()))}),
        Value::String(s) => {
            let l = s.trim().to_lowercase();
            match l.as_str() {
                "self" | "me" | "myself" => json!("self"),
                "attacker" | "speaker" | "home" | "wander" | "parent" | "suitor" | "partner" | "hailer" | "commotion" | "sound" => json!(l),
                "greeter" => json!("hailer"),
                _ if catalog::kind_class(&l).is_some() => json!({"nearest": l}),
                _ => json!({"named": s.trim()}),
            }
        }
        Value::Number(n) => json!({"id": n}),
        Value::Array(a) if a.len() == 2 && a.iter().all(|x| x.is_number()) => json!({"at": a}),
        Value::Object(o) => {
            let o = strip_nulls(o);
            let filter = |n: &Value| -> Result<Value, String> {
                let f = match n {
                    Value::Object(f) => {
                        let f = strip_nulls(f.clone());
                        let mut out = Map::new();
                        for k in ["kind", "relation", "mine", "holds"] {
                            if let Some(v) = f.get(k) {
                                out.insert(k.into(), v.clone());
                            }
                        }
                        Value::Object(out)
                    }
                    other => other.clone(),
                };
                let kind = f.as_str().or_else(|| f.get("kind").and_then(|k| k.as_str())).unwrap_or_default();
                if catalog::kind_class(kind).is_none() {
                    return Err(format!("{path}: unknown kind `{kind}`"));
                }
                if let Some(item) = f.get("holds") {
                    if !item.as_str().is_some_and(|i| catalog::item(i).is_some()) {
                        return Err(format!("{path}: `holds` names no item: {item}"));
                    }
                }
                Ok(f)
            };
            if let Some(n) = o.get("nearest") {
                return Ok(json!({"nearest": filter(n)?}));
            }
            if o.contains_key("kind") {
                return Ok(json!({"nearest": filter(&Value::Object(o.clone()))?}));
            }
            if let Some(n) = o.get("name").or_else(|| o.get("named")) {
                return Ok(json!({"named": n}));
            }
            if let Some(i) = o.get("id") {
                return Ok(json!({"id": reply_id(i).map(Value::from).unwrap_or_else(|| i.clone())}));
            }
            if let Some(p) = o.get("place") {
                return Ok(json!({"place": p}));
            }
            if let Some(a) = o.get("at") {
                return Ok(json!({"at": a}));
            }
            if let (Some(x), Some(y)) = (o.get("x"), o.get("y")) {
                return Ok(json!({"at": [x, y]}));
            }
            return Err(format!("{path}: unknown target {:?}; use \"self\", \"attacker\", \"speaker\", \"suitor\", \"partner\", \"hailer\", \"commotion\", \"sound\", \"home\", {{\"nearest\": kind}}, {{\"id\": n}}, {{\"named\": name}}, {{\"place\": name}} or {{\"at\": [x, y]}}", o.keys().collect::<Vec<_>>()));
        }
        other => return Err(format!("{path}: invalid target {other}")),
    })
}

fn cmp(v: Value, path: &str, name: &str) -> Result<Value, String> {
    match v {
        Value::Object(o) => {
            let mut out = Map::new();
            for (k, x) in strip_nulls(o) {
                let key = match k.as_str() {
                    "above" | ">" | ">=" | "gt" | "gte" | "min" | "over" | "more_than" => "above",
                    "below" | "<" | "<=" | "lt" | "lte" | "max" | "under" | "less_than" => "below",
                    other => return Err(format!("{path}.{name}: use {{\"above\": n}} or {{\"below\": n}}, not `{other}`")),
                };
                out.insert(key.into(), x);
            }
            Ok(Value::Object(out))
        }
        _ => Err(format!("{path}.{name}: use {{\"{name}\": {{\"above\": n}}}} or {{\"below\": n}}")),
    }
}

pub fn cond(v: Value, path: &str) -> Result<Value, String> {
    match v {
        Value::Array(a) => cond(json!({"all": a}), path),
        Value::Object(o) => {
            let o = strip_nulls(o);
            if o.len() > 1 {
                // Several conditions side by side mean all of them.
                let parts: Result<Vec<Value>, String> = o.into_iter().map(|(k, v)| cond(json!({k: v}), path)).collect();
                return Ok(json!({"all": parts?}));
            }
            let Some((k, v)) = o.into_iter().next() else { return Err(format!("{path}: empty condition")) };
            let key = match k.as_str() {
                "and" => "all",
                "or" => "any",
                "hp" => "health",
                "hurt" | "attacked_within" => "hurt_within",
                "heard" => "heard_within",
                "greeted" | "greeted_within" | "hailed_within" => "hailed",
                "rain" | "is_raining" => "raining",
                "is_night" => "night",
                "belief" | "judgment" => "believes",
                "see" | "can_see" => "sees",
                "smell" | "can_smell" | "scents" => "smells",
                "have" | "holding" => "has",
                other => other,
            }
            .to_string();
            let p = format!("{path}.{key}");
            Ok(match key.as_str() {
                "all" | "any" => {
                    let list = match v {
                        Value::Array(a) => a,
                        other => vec![other],
                    };
                    let parts: Result<Vec<Value>, String> = list.into_iter().enumerate().map(|(i, c)| cond(c, &format!("{p}[{i}]"))).collect();
                    json!({key: parts?})
                }
                "not" => {
                    let inner = match v {
                        Value::Array(mut a) if a.len() == 1 => a.remove(0),
                        other => other,
                    };
                    json!({"not": cond(inner, &p)?})
                }
                "hour" | "time" | "time_of_day" => {
                    let c = cmp(v, path, "hour")?;
                    json!({"hour": c})
                }
                "hunger" | "energy" | "health" | "stamina" => {
                    let c = cmp(v, path, &key)?;
                    json!({key: c})
                }
                "sees" => json!({"sees": target(v, &p)?}),
                "smells" => json!({"smells": target(v, &p)?}),
                "near" => {
                    let mut o = match v {
                        Value::Object(o) => strip_nulls(o),
                        other => Map::from_iter([("target".to_string(), other)]),
                    };
                    let t = o.remove("target").or_else(|| o.remove("kind").map(|k| json!({"nearest": k}))).ok_or_else(|| format!("{p}: missing target"))?;
                    let within = o.get("within").or_else(|| o.get("distance")).or_else(|| o.get("radius")).and_then(|w| w.as_f64()).unwrap_or(3.0);
                    json!({"near": {"target": target(t, &p)?, "within": within}})
                }
                "has" => match v {
                    Value::String(s) if fix_item(&s) != "food" && catalog::item(&fix_item(&s)).is_none() => return Err(format!("{p}: `{s}` is not something you can carry")),
                    Value::String(s) => json!({"has": {"item": fix_item(&s)}}),
                    Value::Object(o) => {
                        let o = strip_nulls(o);
                        let item = o.get("item").and_then(|i| i.as_str()).map(fix_item).ok_or_else(|| format!("{p}: missing item"))?;
                        if item != "food" && catalog::item(&item).is_none() {
                            return Err(format!("{p}: `{item}` is not something you can carry"));
                        }
                        let n = o.get("at_least").or_else(|| o.get("count")).or_else(|| o.get("qty")).or_else(|| o.get("min")).and_then(|n| n.as_u64()).unwrap_or(1);
                        json!({"has": {"item": item, "at_least": n}})
                    }
                    _ => return Err(format!("{p}: expected {{\"item\": name, \"at_least\": n}}")),
                },
                "believes" => match v {
                    Value::String(s) => json!({"believes": s}),
                    Value::Object(o) => {
                        let o = strip_nulls(o);
                        let key = o.get("key").or_else(|| o.get("judgment")).cloned().ok_or_else(|| format!("{p}: missing key"))?;
                        let above = o.get("above").or_else(|| o.get("value")).cloned().unwrap_or(json!(0.5));
                        json!({"believes": {"key": key, "above": above}})
                    }
                    _ => return Err(format!("{p}: expected a judgment key")),
                },
                "judged" => match v {
                    Value::String(q) => json!({"judged": {"q": q, "above": 0.5}}),
                    Value::Object(o) => {
                        let mut o = strip_nulls(o);
                        if let Some(q) = o.remove("question").or_else(|| o.remove("id")).or_else(|| o.remove("key")) {
                            o.entry("q").or_insert(q);
                        }
                        if let Some(f) = o.remove("fallback").or_else(|| o.remove("otherwise")) {
                            o.entry("else").or_insert(f);
                        }
                        json!({"judged": o})
                    }
                    _ => return Err(format!("{p}: expected {{\"q\": judgment, \"above\": p}}")),
                },
                "hurt_within" | "heard_within" | "hailed" | "chance" => {
                    let n = match &v {
                        Value::Bool(true) => if key == "chance" { 0.5 } else { 20.0 },
                        other => other.as_f64().or_else(|| other.get("seconds").and_then(|x| x.as_f64())).ok_or_else(|| format!("{p}: expected a number"))?,
                    };
                    json!({key: n})
                }
                "within" => return cond(json!({"near": v}), path),
                "can" | "able" | "can_do" => {
                    let inner = match v {
                        Value::String(s) => json!({"do": s}),
                        Value::Object(o) if o.contains_key("do") || o.contains_key("skill") && o.len() == 1 => Value::Object(o),
                        Value::Object(o) => json!({"do": Value::Object(o)}),
                        _ => return Err(format!("{p}: expected {{\"do\": skill, ...}}")),
                    };
                    let n = node(inner, &p)?;
                    let a = n.get("do").cloned().ok_or_else(|| format!("{p}: expected a single skill"))?;
                    json!({"can": a})
                }
                "count" | "number_of" | "how_many" => {
                    let Value::Object(o) = v else { return Err(format!("{p}: expected {{\"of\": kind, \"within\": n, \"at_least\": n}}")) };
                    let o = strip_nulls(o);
                    let kind = o.get("of").or_else(|| o.get("kind")).cloned().ok_or_else(|| format!("{p}: missing of"))?;
                    let of = match (kind, o.get("relation")) {
                        (Value::String(k), Some(r)) => json!({"kind": k.to_lowercase(), "relation": r}),
                        (Value::String(k), None) => json!(k.to_lowercase()),
                        (other, _) => other,
                    };
                    let num = |k: &str| o.get(k).and_then(|x| x.as_u64());
                    let mut c = json!({"of": of});
                    if let Some(w) = o.get("within").and_then(|w| w.as_f64()) {
                        c["within"] = json!(w);
                    }
                    if let Some(a) = num("at_least").or_else(|| num("min")) {
                        c["at_least"] = json!(a);
                    }
                    if let Some(b) = num("at_most").or_else(|| num("max")) {
                        c["at_most"] = json!(b);
                    }
                    json!({"count": c})
                }
                "health_of" | "target_health" | "their_health" => {
                    let Value::Object(o) = v else { return Err(format!("{p}: expected {{\"target\": T, \"below\": 40}}")) };
                    let o = strip_nulls(o);
                    let t = o.get("target").cloned().ok_or_else(|| format!("{p}: missing target"))?;
                    let mut c = json!({"target": target(t, &p)?});
                    for k in ["above", "below"] {
                        if let Some(x) = o.get(k).and_then(|x| x.as_f64()) {
                            c[k] = json!(x);
                        }
                    }
                    json!({"health_of": c})
                }
                "doing" | "is_doing" | "visibly" => {
                    let o = match v {
                        Value::String(x) => {
                            let mut m = Map::new();
                            m.insert("is".into(), json!(x));
                            m
                        }
                        Value::Object(o) => strip_nulls(o),
                        Value::Bool(true) => Map::new(),
                        _ => return Err(format!("{p}: expected {{\"who\": kind, \"is\": skill or kind, \"phase\": phase, \"at_me\": true}}")),
                    };
                    let mut c = Map::new();
                    for (k, x) in o {
                        let key = match k.as_str() {
                            "who" | "of" | "kind" => "who",
                            "is" | "act" | "skill" | "what" | "move" => "is",
                            "phase" | "stage" => "phase",
                            "at_me" | "aimed_at_me" | "at_you" => "at_me",
                            "within" | "range" | "distance" => "within",
                            "at" | "target" if x.as_str().is_some_and(|t| matches!(t, "me" | "self" | "you")) => {
                                c.insert("at_me".into(), json!(true));
                                continue;
                            }
                            other => return Err(format!("{p}: unknown field `{other}`; use who, is, phase, at_me, within")),
                        };
                        let x = match (key, x) {
                            ("who", Value::String(w)) => json!(w.to_lowercase()),
                            ("who", Value::Object(mut w)) if w.contains_key("nearest") => w.remove("nearest").unwrap_or(Value::Null),
                            ("phase", Value::String(ph)) => json!(ph.to_lowercase().replace('_', " ")),
                            (_, other) => other,
                        };
                        c.insert(key.into(), x);
                    }
                    json!({"doing": c})
                }
                "night" => json!({"night": v.as_bool().unwrap_or(true)}),
                "bedtime" => json!({"bedtime": v.as_bool().unwrap_or(true)}),
                "evening" => json!({"evening": v.as_bool().unwrap_or(true)}),
                "work_hours" => json!({"work_hours": v.as_bool().unwrap_or(true)}),
                "raining" => json!({"raining": v.as_bool().unwrap_or(true)}),
                "moving" | "walking" => json!({"moving": v.as_bool().unwrap_or(true)}),
                "standing" | "still" => json!({"moving": !v.as_bool().unwrap_or(true)}),
                "threatened" | "under_attack" | "incoming_attack" => json!({"threatened": v.as_bool().unwrap_or(true)}),
                "day" => json!({"night": !v.as_bool().unwrap_or(true)}),
                other => return Err(format!("{path}: unknown condition `{other}`; conditions are {CONDS}")),
            })
        }
        other => Err(format!("{path}: expected a condition object, got {other}")),
    }
}

/// An id in a model's reply (a character, an experience): an integer, or one written as a
/// string, `"392903"` or `"#392903"`, as some models write them (GLM Flash does in most of its
/// memories: docs/MODEL_COST.md, Part 2). Anything else (`"215713-216671"`, `"Wren"`, a
/// negative or fractional number) is not an id.
pub fn reply_id(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64().or_else(|| n.as_f64().filter(|f| *f >= 0.0 && f.fract() == 0.0 && *f < 9.0e15).map(|f| f as u64)),
        Value::String(s) => {
            let t = s.trim();
            let t = t.strip_prefix('#').unwrap_or(t);
            (!t.is_empty() && t.len() <= 19 && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse().ok()).flatten()
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{reply_id, target};
    use crate::graph::{from_value, outline};
    use serde_json::json;

    #[test]
    fn situational_conditions_normalize() {
        let g = from_value(json!({"first": [
            {"if": {"count": {"kind": "person", "relation": "friend", "min": 3}, "health_of": {"target": {"nearest": "wolf"}, "below": 40}},
             "then": {"do": "attack", "target": {"nearest": "wolf"}}},
            {"if": {"count": {"of": "wolf", "at_most": 1}}, "then": {"do": "wander"}}
        ]})).unwrap();
        let o = outline(&g.root);
        assert!(o.contains("at least 3 person (friend)"), "{o}");
        assert!(o.contains("health of nearest wolf < 40%"), "{o}");
        assert!(o.contains("at most 1 wolf"), "{o}");
    }

    #[test]
    fn doing_reads_what_someone_visibly_does() {
        let g = from_value(json!({"first": [
            {"if": {"doing": {"who": "Person", "act": "hostile", "phase": "about_to_release", "at": "me"}},
             "then": {"do": "dodge"}},
            {"if": {"doing": "wave"}, "then": {"do": "wave", "target": "hailer"}}
        ]}))
        .unwrap();
        let o = outline(&g.root);
        assert!(o.contains("person in sight is about to release: hostile at me"), "{o}");
        assert!(o.contains("someone in sight is doing wave"), "{o}");
        let bad = from_value(json!({"if": {"doing": {"phase": "charging"}}, "then": {"do": "dodge"}}));
        assert!(bad.unwrap_err().contains("unknown phase"));
    }

    #[test]
    fn smells_is_a_condition_apart_from_sight() {
        let g = from_value(json!({"first": [
            {"if": {"smell": "wolf"}, "then": {"do": "flee", "target": {"nearest": "wolf"}}},
            {"if": {"smells": {"nearest": {"kind": "deer"}}, "sees": {"nearest": "deer"}}, "then": {"do": "attack", "target": {"nearest": "deer"}}}
        ]}))
        .unwrap();
        let o = outline(&g.root);
        assert!(o.contains("smells nearest wolf"), "{o}");
        assert!(o.contains("sees nearest deer and smells nearest deer"), "{o}");
        let c: crate::graph::Cond = serde_json::from_value(json!({"smells": {"nearest": "deer"}})).unwrap();
        assert!(matches!(c, crate::graph::Cond::Smells(_)));
    }

    #[test]
    fn accepts_flat_and_slipped_forms() {
        let g = from_value(json!({"first": [
            {"if": {"hurt_within": 6}, "then": {"flee": {"target": "attacker"}}, "else": null},
            {"if": {"cond": {"near": {"target": {"nearest": {"kind": "wolf"}}, "within": 5}}, "then": {"flee": {"target": {"nearest": {"kind": "wolf"}}}}, "else": null}},
            {"if": {"hunger": {">": 55}, "has": "food"}, "then": {"do": "eat", "item": "food", "target": "self"}},
            {"if": {"and": [{"night": true}, {"not": [{"near": {"target": "home", "within": 2}}]}]}, "then": {"do": {"skill": "goto", "target": "home"}}},
            {"seq": [{"do": "gather", "target": "berry_bush"}, {"say": "Found berries!", "to": 6}, {"wait": {"seconds": 3}}, "wander"]}
        ]}))
        .unwrap();
        let o = outline(&g.root);
        assert!(o.contains("flee → attacker"), "{o}");
        assert!(o.contains("has 1 food and hunger > 55"), "{o}");
        assert!(o.contains("gather → nearest berry_bush"), "{o}");
    }

    #[test]
    fn prunes_bad_branches_and_reports_them() {
        let (g, w) = crate::graph::from_value_lenient(json!({"first": [
            {"if": {"hunger": {"above": 50}}, "then": {"teleport": {}}},
            {"do": "eat", "item": "raw meat"},
            {"do": "think", "reason": "what next"},
            {}
        ]})).unwrap();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("graph.first[0].then"), "{w:?}");
        let o = outline(&g.root);
        assert!(o.contains("eat meat") && o.contains("think: what next"), "{o}");
    }

    #[test]
    fn bodies_limit_what_graphs_can_do() {
        let species = crate::species::parse(include_str!("../../seeds/species.json")).unwrap();
        let wolf = &species["wolf"];
        let (g, pruned) = crate::graph::from_value_for(json!({"first": [
            {"say": "hello"},
            {"do": "build", "item": "campfire"},
            {"do": "signal", "item": "moo"},
            {"do": "signal", "item": "howl"},
            {"do": "attack", "target": {"nearest": "deer"}}
        ]}), wolf).unwrap();
        assert_eq!(pruned.len(), 3, "{pruned:?}");
        assert!(pruned[0].contains("no words"));
        let o = outline(&g.root);
        assert!(o.contains("signal howl") && o.contains("attack"), "{o}");
        assert!(crate::species::skills_help(wolf).contains("signal"));
        assert!(!crate::species::skills_help(wolf).contains("build"));
    }

    #[test]
    fn placeholder_speech_is_pruned_with_its_reason() {
        // aske-coast-1792435287, Fen's graph: `{"say": "text", "to": 49}` copied from the grammar
        // line, and three people heard Fen say “text”.
        let (g, pruned) = crate::graph::from_value_lenient(json!({"first": [
            {"if": {"near": {"target": {"id": 49}, "within": 1.5}}, "then": {"seq": [{"say": "text", "to": 49}, {"wait": 2}]}},
            {"do": "say", "text": "<the words>"},
            {"say": {"text": "Your words", "to": 3}},
            {"say": "Mira, Hild, I'm coming with food.", "to": 51},
            {"do": "wander"}
        ]}))
        .unwrap();
        assert_eq!(pruned.len(), 3, "{pruned:?}");
        assert!(pruned.iter().all(|p| p.contains("placeholder")), "{pruned:?}");
        let o = outline(&g.root);
        assert!(o.contains("Mira, Hild") && !o.contains("\"text\""), "{o}");
        assert!(!super::placeholder_words("Text me when you are back") && super::placeholder_words(" “text”. "));
    }

    #[test]
    fn skills_can_be_conditions() {
        let (g, _) = super::graph(json!({"if": {"can": {"do": "eat", "item": "food"}}, "then": {"do": "eat", "item": "food"}, "else": {"do": "rest"}})).unwrap();
        let g = crate::graph::from_value_lenient(g).unwrap().0;
        assert!(crate::graph::outline(&g.root).contains("can eat food"), "{}", crate::graph::outline(&g.root));
        assert!(super::graph(json!({"if": {"can": {"do": "gather"}}, "then": {"do": "rest"}})).is_err(), "gather needs a target");
    }

    #[test]
    fn rework_carries_its_new_version() {
        let a = crate::acts::parse(json!({"do": "rework", "item": "Watch_The_Fire", "graph": {"first": [{"do": "rest"}]}}), None, &Default::default()).unwrap();
        assert_eq!(a.item.as_deref(), Some("watch the fire"));
        assert!(a.text.as_deref().unwrap().contains("rest"));
        let r = crate::acts::parse(json!({"do": "rework", "item": "explore", "retire": true}), None, &Default::default()).unwrap();
        assert_eq!(r.text.as_deref(), Some("retire"));
        assert!(crate::acts::parse(json!({"do": "rework", "item": "explore"}), None, &Default::default()).is_err());
    }

    #[test]
    fn force_words_on_a_blow_are_dropped_and_said() {
        let (v, warnings) = super::graph(json!({"first": [
            {"do": "attack", "target": "attacker", "item": "hurt"},
            {"do": "attack", "target": {"nearest": "wolf"}, "mode": "to kill"},
            {"do": "strike", "target": "attacker", "item": "kill"},
            {"do": "attack", "target": "attacker", "item": "spear"},
            {"do": "threaten", "target": {"named": "Grim"}},
            {"do": "yield", "target": "attacker"},
            {"do": "yield"}
        ]}))
        .unwrap();
        let g = from_value(v).unwrap();
        let o = outline(&g.root);
        assert!(!o.contains("hurt") && !o.contains("kill"), "no mode survives: {o}");
        assert!(o.contains("  attack → attacker") && o.contains("attack → nearest wolf") && o.contains("strike → attacker"), "{o}");
        assert_eq!(warnings.iter().filter(|w| w.contains("there is no hurt or kill mode")).count(), 3, "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("dropped `to kill`")), "{warnings:?}");
        assert!(o.contains("threaten → Grim") && o.contains("yield → attacker"), "{o}");
        let a = crate::acts::parse(json!({"do": "threaten", "target": {"id": 4}}), None, &Default::default()).unwrap();
        assert_eq!(a.skill, "threaten");
        assert!(crate::acts::parse(json!({"do": "yield"}), None, &Default::default()).is_ok());
    }

    #[test]
    fn a_structure_selector_may_ask_what_it_holds() {
        let g = from_value(json!({"if": {"sees": {"nearest": {"kind": "remains", "holds": "meat"}}}, "then": {"do": "take", "target": {"nearest": {"kind": "remains", "holds": "meat"}}, "item": "meat"}})).unwrap();
        let text = serde_json::to_string(&g.root).unwrap();
        assert!(text.contains(r#""holds":"meat""#), "{text}");
        let e = from_value(json!({"do": "take", "target": {"nearest": {"kind": "remains", "holds": "gold"}}, "item": "meat"})).unwrap_err();
        assert!(e.contains("`holds` names no item"), "{e}");
        // Without `holds` a selector serializes as before.
        let plain = serde_json::to_string(&from_value(json!({"do": "take", "target": {"nearest": "remains"}, "item": "meat"})).unwrap().root).unwrap();
        assert!(!plain.contains("holds"), "{plain}");
    }

    #[test]
    fn errors_name_the_path() {
        let e = from_value(json!({"if": {"hunger": {"above": 50}}, "then": {"teleport": {}}})).unwrap_err();
        assert!(e.contains("graph.then"), "{e}");
        let e = from_value(json!({"if": {"mood": "sad"}, "then": {"do": "rest"}})).unwrap_err();
        assert!(e.contains("unknown condition `mood`"), "{e}");
    }

    #[test]
    fn ids_written_as_strings_are_ids() {
        for (v, want) in [(json!(392903), Some(392903)), (json!("392903"), Some(392903)), (json!(" #392903 "), Some(392903)), (json!(12.0), Some(12)),
                          (json!("215713-216671"), None), (json!("Wren"), None), (json!(-3), None), (json!(1.5), None), (json!(""), None), (json!(null), None)] {
            assert_eq!(reply_id(&v), want, "{v}");
        }
        // A graph's target given as a string id is the creature with that id.
        assert_eq!(target(json!("#12"), "t").unwrap(), json!({"id": 12}));
        assert_eq!(target(json!({"id": "12"}), "t").unwrap(), json!({"id": 12}));
    }

    /// The movement intents' forms: flat, with their distances, words for metres and sides, and
    /// truthful refusals naming the fix.
    #[test]
    fn movement_intents_take_their_distances() {
        let leaf = |v: serde_json::Value| -> Result<crate::graph::Action, String> {
            match from_value(v)?.root {
                crate::graph::Node::Do(a) => Ok(a),
                n => Err(format!("not a leaf: {n:?}")),
            }
        };
        let a = leaf(json!({"do": "keep_distance", "target": {"nearest": "wolf"}, "min": 3, "max": 6, "run": true})).unwrap();
        assert_eq!((a.min, a.max, a.run), (Some(3.0), Some(6.0), Some(true)));
        assert_eq!(crate::graph::describe(&crate::graph::Node::Do(a.clone())), "keep_distance 3–6 m → nearest wolf");
        let a = leaf(json!({"do": "keep_distance", "target": "wolf", "range": ["2 m", 5.5]})).unwrap();
        assert_eq!((a.min, a.max), (Some(2.0), Some(5.5)));
        let a = leaf(json!({"do": "circle", "target": {"named": "Grim"}, "radius": 4, "direction": "clockwise", "seconds": 8})).unwrap();
        assert_eq!((a.radius, a.side, a.qty), (Some(4.0), Some(-1.0), Some(8)));
        let a = leaf(json!({"do": "circle", "target": "wolf"})).unwrap();
        assert_eq!((a.radius, a.side), (None, None), "as far as one is, to the left");
        let a = leaf(json!({"do": "back_off", "from": "wolf", "distance": "6m"})).unwrap();
        assert_eq!(a.distance, Some(6.0));
        assert!(a.target.is_some(), "`from` names what to back away from");
        let a = leaf(json!({"do": "close_in", "target": "wolf", "distance": 1.5, "run": "yes"})).unwrap();
        assert_eq!((a.distance, a.run), (Some(1.5), Some(true)));
        let a = leaf(json!({"do": "follow", "target": "deer", "distance": 5})).unwrap();
        assert_eq!(a.distance, Some(5.0));
        // Canonical JSON round-trips through the typed parser (what an authority stores).
        let canon = serde_json::to_string(&crate::graph::Node::Do(a.clone())).unwrap();
        assert!(canon.contains("\"distance\":5.0"), "{canon}");
        // Refusals say what to write instead.
        let err = leaf(json!({"do": "keep_distance", "target": "wolf", "min": 6, "max": 3})).unwrap_err();
        assert!(err.contains("`min` (6) is beyond `max` (3)"), "{err}");
        let err = leaf(json!({"do": "circle", "target": "wolf", "side": "up"})).unwrap_err();
        assert!(err.contains("\"left\" or \"right\""), "{err}");
        let err = leaf(json!({"do": "circle", "target": "wolf", "radius": 0.2})).unwrap_err();
        assert!(err.contains("at least 0.8"), "{err}");
        let err = leaf(json!({"do": "back_off", "target": "wolf", "distance": "far"})).unwrap_err();
        assert!(err.contains("metres, as a number"), "{err}");
        let err = leaf(json!({"do": "keep_distance", "target": "wolf", "max": 90})).unwrap_err();
        assert!(err.contains("metres from 0 to 40"), "{err}");
        assert!(leaf(json!({"do": "keep_distance"})).unwrap_err().contains("needs a target"));
    }

    /// The 0-spoken-ids guard (`arena_report.py`'s `spoken_with_id`): the three lines r2e's minds
    /// said with an id (docs/TRIALS.md, r2e "Ids"), and the forms around them.
    #[test]
    fn spoken_lines_carry_no_ids() {
        use super::spoken_without_ids;
        let refer = |id: u32| match id {
            9 | 3 => Some("a stranger".to_string()),
            75 => Some("an old stranger".to_string()),
            12 => Some("Maud Marrow".to_string()),
            40 => Some("someone too far away to make out".to_string()),
            _ => None,
        };
        let cases = [
            // r2e heavy r1, 145 s and 179 s; kiter r4.
            (
                "That one, #9, set on me twice on the road without a word — you all saw it. I gave back blow for blow and no more. I'm Wren, new off the water: is there work at this inn, and a roof for the night for someone who pays their way?",
                "That one, that stranger, set on me twice on the road without a word — you all saw it. I gave back blow for blow and no more. I'm Wren, new off the water: is there work at this inn, and a roof for the night for someone who pays their way?",
            ),
            (
                "There, you all see it — #9 strikes me a fourth time, unprovoked! Stand with me or stand clear!",
                "There, you all see it — that stranger strikes me a fourth time, unprovoked! Stand with me or stand clear!",
            ),
            (
                "If anyone hears me — I'm Wren, wounded at your gate by the archer #9. I'm taking my bow from the hall and coming inside the walls. Watch the road.",
                "If anyone hears me — I'm Wren, wounded at your gate by the archer. I'm taking my bow from the hall and coming inside the walls. Watch the road.",
            ),
            ("#3 hit me! Stop him!", "That stranger hit me! Stop him!"),
            ("Help! #75 is down.", "Help! That old stranger is down."),
            ("Maud Marrow (#12), wait for me.", "Maud Marrow, wait for me."),
            ("Tell #12 I came.", "Tell Maud Marrow I came."),
            ("Watch the #3, he bites.", "Watch that stranger, he bites."),
            ("Who is #40 over there?", "Who is that one over there?"),
            // Not a person's id, or not an id: left as written.
            ("You're my #1 customer and room #7b is yours.", "You're my #1 customer and room #7b is yours."),
            ("Bring berries#9 now", "Bring berries#9 now"),
        ];
        for (said, heard) in cases {
            let out = spoken_without_ids(said, refer);
            assert_eq!(out, heard, "{said}");
        }
        // Whatever the line, no handle of someone the speaker can refer to is left in it.
        for (said, _) in &cases[..9] {
            let out = spoken_without_ids(said, refer);
            assert!(!out.contains("#9") && !out.contains("#3") && !out.contains("#75") && !out.contains("#12") && !out.contains("#40"), "{out}");
        }
    }
}
