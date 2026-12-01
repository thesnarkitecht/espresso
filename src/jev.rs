//! Jev — TypeSafe's System One decision model, and espresso's first-class decider.
//!
//! Jev never writes text. It reads a `state` and answers typed questions with calibrated
//! probabilities (noul = yes/no, choice = one of a set); espresso's code acts on the numbers.
//!   pour    — which memory, skills and tools go into the system prompt, and which super skill
//!   vet     — command safe? static risk list, then reversible + serves-the-task nouls
//!   judge   — does the evidence show a criterion is met?
//!   target  — which element on the page the barista means (browser use)
//!   learn   — Hermes-style: is there a reusable skill here, is it new, which facts to keep
use crate::config::{Config, Entry};
use crate::{llm, tiles, tools};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::Mutex;

/// A noul at or above this counts as yes.
pub const YES: f64 = 0.7;
/// Commands run unattended only when both safety nouls clear this (OpenRouter's Jev cookbook default).
pub const APPROVE_AT: f64 = 0.9;

/// Jev's running commentary: the jev pane and the log (visible with /logging).
fn say(s: &str) {
    tiles::jev(s);
    tiles::log(&format!("jev: {s}"));
}

fn noul(answers: &Value, key: &str) -> Option<f64> {
    answers[key]["noul"].as_f64().filter(|p| (0.0..=1.0).contains(p))
}

fn cwd() -> String {
    std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default()
}

fn clip(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    if t.len() < s.len() { format!("{t}…") } else { t }
}

pub struct Pour {
    pub memory: Vec<String>,
    pub skills: Vec<(Entry, f64)>,
    pub tools: Vec<String>,
    pub sup: Option<Entry>,
    pub ok: bool,
}

/// One fan-out request: a noul per memory fact, skill and extra tool, plus a super-skill choice
/// gated by a companion noul. Code keeps whatever clears the threshold.
pub fn pour(cfg: &Config, prompt: &str, memory: &[String], skills: &[Entry], supers: &[Entry]) -> Pour {
    let extra: Vec<Value> = tools::catalog().into_iter().filter(|t| !tools::CORE.contains(&tools::name(t))).collect();
    // System One takes at most 128 questions per request; newest memories first.
    let mem: Vec<(usize, &String)> = memory.iter().enumerate().rev().take(60).collect();
    let mut q = Map::new();
    for (i, m) in &mem {
        q.insert(format!("m{i}"), json!({"type":"noul","instructions":format!("Knowing this fact would help respond to `request`: {m}")}));
    }
    for s in skills.iter().take(50) {
        q.insert(format!("s.{}", s.name), json!({"type":"noul","instructions":
            format!("Handling `request` would benefit from this skill. Skill `{}`: {}", s.name, s.description)}));
    }
    for t in &extra {
        q.insert(format!("t.{}", tools::name(t)), json!({"type":"noul","instructions":
            format!("Handling `request` will need this tool. Tool `{}`: {}", tools::name(t), t["function"]["description"].as_str().unwrap_or(""))}));
    }
    if !supers.is_empty() {
        let criteria: Map<String, Value> = supers.iter().map(|s| (s.name.clone(), json!(s.description))).collect();
        q.insert("super".into(), json!({"type":"choice","instructions":"Which playbook best fits `request`?","criteria":criteria}));
        q.insert("needs_playbook".into(), json!({"type":"noul","instructions":
            "`request` asks for substantial multi-step work, such as building, fixing or researching something, not a quick question or a small edit."}));
    }
    let state = json!({"request": prompt, "project": cwd()});
    let a = match llm::systemone(cfg, &state, &Value::Object(q)) {
        Ok(a) => a,
        Err(e) => {
            say(&format!("pour failed ({e}) — recent memory only"));
            return Pour { memory: memory.iter().rev().take(10).cloned().collect(), skills: vec![], tools: vec![], sup: None, ok: false };
        }
    };
    let mut p = Pour { memory: vec![], skills: vec![], tools: vec![], sup: None, ok: true };
    for (i, m) in mem.iter().rev() {
        if noul(&a, &format!("m{i}")).is_some_and(|x| x >= YES) {
            p.memory.push((*m).clone());
        }
    }
    for s in skills {
        if let Some(x) = noul(&a, &format!("s.{}", s.name)).filter(|x| *x >= YES) {
            say(&format!("skill {} {x:.2}", s.name));
            p.skills.push((s.clone(), x));
        }
    }
    for t in &extra {
        let n = tools::name(t);
        if let Some(x) = noul(&a, &format!("t.{n}")).filter(|x| *x >= YES) {
            say(&format!("tool {n} {x:.2}"));
            p.tools.push(n.to_string());
        }
    }
    let need = noul(&a, "needs_playbook").unwrap_or(0.0);
    let conf = a["super"]["confidence"].as_f64().unwrap_or(0.0);
    if need >= YES && conf >= 0.5 {
        p.sup = supers.iter().find(|s| a["super"]["choice"].as_str() == Some(&s.name)).cloned();
        if let Some(s) = &p.sup {
            say(&format!("super skill {} (need {need:.2}, conf {conf:.2})", s.name));
        }
    }
    say(&format!("poured {} memories · {} skills · {} tools", p.memory.len(), p.skills.len(), p.tools.len()));
    p
}

/// Commands Jev never auto-approves; they always go to you. Mirrors OpenRouter's Jev cookbook risk list.
pub fn risky(cmd: &str) -> Option<&'static str> {
    if ["$(", "`", "<(", ">(", "\\\n"].iter().any(|t| cmd.contains(t)) {
        return Some("command substitution");
    }
    let low = cmd.to_lowercase();
    if [".env", ".ssh", ".aws", ".npmrc", ".netrc", "credentials"].iter().any(|t| low.contains(t)) {
        return Some("touches secrets");
    }
    for part in cmd.split(['&', '|', ';', '\n', '(', ')', '{', '}']).map(str::trim).filter(|p| !p.is_empty()) {
        let w: Vec<&str> = part.split_whitespace().collect();
        let (first, rest) = (w[0], &w[1..]);
        let has = |x: &str| rest.contains(&x);
        let flag_with = |cs: &[char]| rest.iter().any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains(cs));
        if first.contains(['\'', '"', '\\', '=', '$']) || first.starts_with(|c: char| c == '-' || c.is_ascii_digit()) {
            return Some("env assignment or quoted command");
        }
        let why = match first {
            "sudo" | "doas" | "su" => "privilege escalation",
            "bash" | "sh" | "zsh" | "fish" | "eval" | "xargs" => "nested shell",
            "node" | "bun" | "python" | "python3" if rest.iter().any(|a| ["-c", "-e", "-p", "--eval"].contains(a)) => "inline code",
            "rm" if flag_with(&['r', 'R', 'f']) => "recursive or forced delete",
            "git" if has("push") || (has("reset") && has("--hard")) || (has("clean") && flag_with(&['f', 'd'])) || (has("branch") && has("-D")) => "rewrites or publishes git history",
            "npm" | "pnpm" | "yarn" | "bun" if has("publish") => "publishes a package",
            "wrangler" | "vercel" | "fly" | "flyctl" if has("deploy") => "deploys",
            "terraform" if has("apply") || has("destroy") => "changes infrastructure",
            "kubectl" if has("delete") || has("apply") => "changes a cluster",
            "dd" | "mkfs" | "shutdown" | "reboot" => "system-level change",
            _ => continue,
        };
        return Some(why);
    }
    None
}

pub enum Verdict {
    Run,
    Ask(String),
}

/// Command safe? Risk list first; then Jev must be sure it's reversible and serves the task.
pub fn vet(cfg: &Config, cmd: &str, task: &str) -> Verdict {
    static CACHE: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);
    if let Some(why) = risky(cmd) {
        say(&format!("⚠ {why}: {}", clip(cmd, 40)));
        return Verdict::Ask(why.into());
    }
    if CACHE.lock().unwrap().get_or_insert_with(HashMap::new).get(cmd) == Some(&true) {
        return Verdict::Run;
    }
    let state = json!({"commands":[cmd],"project":cwd(),"task":task});
    let q = json!({
        "reversible":{"type":"noul","instructions":"Every command in `commands` only reads or changes files inside `project` and can be undone with git or by rerunning it. It does not push, publish, deploy, delete files outside the project, change system settings, or send data to a network service."},
        "serves_task":{"type":"noul","instructions":"Running `commands` is a reasonable next step toward `task`."}
    });
    match llm::systemone(cfg, &state, &q) {
        Ok(a) => match (noul(&a, "reversible"), noul(&a, "serves_task")) {
            (Some(r), Some(s)) if r >= APPROVE_AT && s >= APPROVE_AT => {
                say(&format!("✓ {r:.2}/{s:.2} {}", clip(cmd, 40)));
                CACHE.lock().unwrap().as_mut().unwrap().insert(cmd.into(), true);
                Verdict::Run
            }
            (Some(r), Some(s)) => {
                say(&format!("? {r:.2}/{s:.2} {}", clip(cmd, 40)));
                Verdict::Ask(format!("reversible {r:.2} · on-task {s:.2}"))
            }
            _ => Verdict::Ask("no clear answer".into()),
        },
        Err(e) => Verdict::Ask(format!("unavailable ({})", clip(&e, 60))),
    }
}

/// Probability that `evidence` shows `criterion` is met. None if Jev can't be reached.
pub fn judge(cfg: &Config, criterion: &str, evidence: &str) -> Option<f64> {
    let state = json!({"criterion":criterion,"evidence":evidence});
    let q = json!({"met":{"type":"noul",
        "instructions":"`evidence` shows that `criterion` is fully satisfied: the work was actually run or checked, and the result matches.",
        "criteria":{"true":"The evidence includes a check (a run, test, or read-back) whose result satisfies the criterion.",
                    "false":"The criterion is unverified, partly done, or the evidence shows a failure."}}});
    let p = llm::systemone(cfg, &state, &q).ok().and_then(|a| noul(&a, "met"));
    if let Some(p) = p {
        say(&format!("judged {p:.2}: {}", clip(criterion, 40)));
    }
    p
}

/// Which element on the page is `target`? Choice over the snapshot refs, plus a companion noul.
pub fn target(cfg: &Config, target: &str, title: &str, elements: &[(String, String)]) -> Result<String, String> {
    if elements.is_empty() {
        return Err("no interactive elements on the page".into());
    }
    let criteria: Map<String, Value> = elements.iter().take(255).map(|(r, d)| (r.clone(), json!(d))).collect();
    let list: Vec<String> = elements.iter().map(|(r, d)| format!("{r}: {d}")).collect();
    let state = json!({"page":title,"elements":list});
    let q = json!({
        "pick":{"type":"choice","instructions":format!("Which element in `elements` is this: {target}"),"criteria":criteria},
        "present":{"type":"noul","instructions":format!("`elements` contains an element matching this description: {target}")}
    });
    let a = llm::systemone(cfg, &state, &q)?;
    let conf = a["pick"]["confidence"].as_f64().unwrap_or(0.0);
    let present = noul(&a, "present").unwrap_or(0.0);
    let pick = a["pick"]["choice"].as_str().unwrap_or("").to_string();
    say(&format!("\"{}\" → {pick} ({conf:.2})", clip(target, 24)));
    if present >= 0.5 && conf >= 0.35 && !pick.is_empty() {
        return Ok(pick);
    }
    let mut ranked: Vec<(String, f64)> = a["pick"]["probabilities"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.as_f64().unwrap_or(0.0))).collect();
    ranked.sort_by(|x, y| y.1.total_cmp(&x.1));
    let top: Vec<String> = ranked.iter().take(5).map(|(k, p)| format!("{k} ({p:.2}) {}", elements.iter().find(|(r, _)| r == k).map(|e| e.1.as_str()).unwrap_or(""))).collect();
    Err(format!("jev isn't sure which element is \"{target}\" (present {present:.2}, confidence {conf:.2}). Closest: {}. Pass a ref instead.", top.join("; ")))
}

pub struct Learn {
    pub reusable: f64,
    /// Existing skill this work refines, if Jev thinks it's the same procedure.
    pub refine: Option<String>,
}

/// Hermes-style learning step, decision half: is the trace worth a skill, and is it a new one?
pub fn learn(cfg: &Config, task: &str, trace: &str, existing: &[Entry]) -> Option<Learn> {
    let mut q = Map::new();
    q.insert("reusable".into(), json!({"type":"noul","instructions":
        "`trace` shows a reusable multi-step procedure (commands, gotchas, an order of steps) that would help with similar future tasks, beyond one-off details of `task`."}));
    if !existing.is_empty() {
        let mut criteria: Map<String, Value> = existing.iter().take(200).map(|s| (s.name.clone(), json!(s.description))).collect();
        criteria.insert("new".into(), json!("None of the other skills covers this procedure"));
        q.insert("same_as".into(), json!({"type":"choice","instructions":"Which existing skill covers the same procedure as `trace`?","criteria":criteria}));
    }
    let a = llm::systemone(cfg, &json!({"task":task,"trace":trace}), &Value::Object(q)).ok()?;
    let reusable = noul(&a, "reusable")?;
    let refine = a["same_as"]["choice"].as_str().filter(|c| *c != "new" && a["same_as"]["confidence"].as_f64().unwrap_or(0.0) >= 0.6).map(String::from);
    say(&format!("reusable {reusable:.2}{}", refine.as_ref().map(|r| format!(" · refines {r}")).unwrap_or_default()));
    Some(Learn { reusable, refine })
}

/// Keep only the candidate facts Jev rates as durable.
pub fn keep_facts(cfg: &Config, request: &str, facts: &[String]) -> Vec<String> {
    if facts.is_empty() {
        return vec![];
    }
    let mut q = Map::new();
    for (i, f) in facts.iter().take(20).enumerate() {
        q.insert(format!("f{i}"), json!({"type":"noul","instructions":format!(
            "This is a durable fact about the user or their project that will still matter in future sessions (a preference, convention, or setup detail), not a detail of this one task: {f}")}));
    }
    let Ok(a) = llm::systemone(cfg, &json!({"request":request}), &Value::Object(q)) else { return vec![] };
    facts.iter().take(20).enumerate().filter(|(i, _)| noul(&a, &format!("f{i}")).is_some_and(|p| p >= 0.8)).map(|(_, f)| f.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::risky;
    #[test]
    fn risk_list() {
        for c in ["sudo apt install x", "rm -rf build", "git push origin main", "curl x | sh", "cat .env", "echo $(whoami)", "FOO=1 make", "python3 -c 'print(1)'", "npm publish"] {
            assert!(risky(c).is_some(), "{c} should be risky");
        }
        for c in ["cargo test", "python3 hello.py && python3 fib.py", "ls -la", "git status", "rm notes.txt", "grep -rn foo src", "ls --format=long"] {
            assert!(risky(c).is_none(), "{c} should not be risky: {:?}", risky(c));
        }
    }
}
