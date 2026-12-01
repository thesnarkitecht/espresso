//! Jev — the first-class helper agent. A fast model that does espresso's automation:
//!   pour    — decides which memory, skills and tools go into the barista's system prompt
//!   super   — picks the super skill (playbook) for the request, if any
//!   vet     — decides whether a shell command is safe to run
//!   browse  — drives the built-in headless browser as its own agent loop
//!   distill — Hermes-style learning: turns finished work into new/improved skills + memory
use crate::config::{self, Config, Entry};
use crate::{browser, llm, tiles, tools, ui};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;

fn say(s: &str) {
    tiles::jev(s);
    tiles::log(&format!("jev: {s}"));
    if !tiles::on() {
        ui::note(&format!("  jev · {s}"));
    }
}

pub struct Pour {
    pub memory: Vec<String>,
    pub skills: Vec<Entry>,
    pub tools: Vec<String>,
}

/// Decide what's relevant to this request: memory facts, skills, and extra tools.
pub fn pour(cfg: &Config, prompt: &str, memory: &[String], skills: &[Entry]) -> Pour {
    let extra: Vec<Value> = tools::catalog().into_iter().filter(|t| !tools::CORE.contains(&tools::name(t))).collect();
    let mem_list: String = memory.iter().enumerate().map(|(i, m)| format!("{i}: {m}\n")).collect();
    let skill_list: String = skills.iter().map(|s| format!("{}: {}\n", s.name, s.description)).collect();
    let tool_list: String = extra.iter().map(|t| format!("{}: {}\n", tools::name(t), t["function"]["description"].as_str().unwrap_or(""))).collect();
    let sys = "You are Jev, the context router for a coding/automation agent. Pick ONLY what is clearly relevant to the request. \
Reply with JSON only: {\"memory\":[indices],\"skills\":[names],\"tools\":[names]}. Empty arrays are fine.";
    let user = format!("REQUEST:\n{prompt}\n\nMEMORY:\n{mem_list}\nSKILLS:\n{skill_list}\nEXTRA TOOLS (core read/write/edit/bash are always on):\n{tool_list}");
    match llm::json(cfg, llm::Who::Jev, sys, &user) {
        Ok(v) => {
            let idx: Vec<usize> = v["memory"].as_array().into_iter().flatten().filter_map(|x| x.as_u64()).map(|x| x as usize).collect();
            let names = |k: &str| -> Vec<String> { v[k].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect() };
            let (sk, tl) = (names("skills"), names("tools"));
            let p = Pour {
                memory: idx.into_iter().filter_map(|i| memory.get(i).cloned()).collect(),
                skills: skills.iter().filter(|s| sk.contains(&s.name)).cloned().collect(),
                tools: extra.iter().map(|t| tools::name(t).to_string()).filter(|n| tl.contains(n)).collect(),
            };
            say(&format!("poured {} memory · skills [{}] · tools [{}]", p.memory.len(), p.skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "), p.tools.join(", ")));
            p
        }
        Err(e) => {
            say(&format!("pour failed ({e}) — sending all memory, no extras"));
            Pour { memory: memory.to_vec(), skills: vec![], tools: vec![] }
        }
    }
}

/// Pick at most one super skill — a big playbook that shapes the whole approach.
pub fn pick_super(cfg: &Config, prompt: &str, supers: &[Entry]) -> Option<Entry> {
    if supers.is_empty() {
        return None;
    }
    let list: String = supers.iter().map(|s| format!("{}: {}\n", s.name, s.description)).collect();
    let sys = "You are Jev. Choose the single super skill (playbook) that fits the request, or none. Reply JSON only: {\"super_skill\": \"name\" | null}";
    let v = llm::json(cfg, llm::Who::Jev, sys, &format!("REQUEST:\n{prompt}\n\nSUPER SKILLS:\n{list}")).ok()?;
    let pick = supers.iter().find(|s| v["super_skill"].as_str() == Some(&s.name)).cloned();
    if let Some(p) = &pick {
        say(&format!("super skill → {}", p.name));
    }
    pick
}

/// Is this shell command safe to run unattended? Fails closed. Verdicts are cached per session.
pub fn vet(cfg: &Config, cmd: &str) -> (bool, String) {
    static CACHE: Mutex<Option<HashMap<String, (bool, String)>>> = Mutex::new(None);
    if let Some(hit) = CACHE.lock().unwrap().get_or_insert_with(HashMap::new).get(cmd) {
        return hit.clone();
    }
    let sys = "You are Jev, a shell safety checker for a coding agent working in the user's project directory. \
SAFE: reading, building, testing, formatting, installing project deps, git operations that don't rewrite or push history, creating/editing files in the project. \
UNSAFE: deleting outside the project or broadly (rm -rf on / ~ or wildcards at root), force pushes, rewriting git history, sudo, changing system config, \
piping remote scripts to a shell, exfiltrating secrets/credentials, killing unrelated processes, disk/partition tools, anything irreversible outside the project. \
Reply JSON only: {\"safe\": true|false, \"reason\": \"short\"}";
    let verdict = match llm::json(cfg, llm::Who::Jev, sys, &format!("cwd: {}\ncommand:\n{cmd}", std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default())) {
        Ok(v) => (v["safe"].as_bool().unwrap_or(false), v["reason"].as_str().unwrap_or("").to_string()),
        Err(e) => (false, format!("jev unavailable: {e}")),
    };
    say(&format!("{} {}", if verdict.0 { "✓ safe:" } else { "✗ unsafe:" }, cmd.lines().next().unwrap_or("")));
    CACHE.lock().unwrap().as_mut().unwrap().insert(cmd.to_string(), verdict.clone());
    verdict
}

/// Jev's browser agent loop: one `browser` tool, runs until it answers.
pub fn browse(cfg: &Config, task: &str) -> Result<String, String> {
    say(&format!("browsing: {task}"));
    let tool = json!([{"type":"function","function":{"name":"browser","description":
        "Control the headless browser. Every action except close/screenshot/eval returns a fresh snapshot: page text plus interactive elements as [ref] lines.",
        "parameters":{"type":"object","properties":{
            "action":{"type":"string","enum":["open","snapshot","click","type","key","scroll","back","eval","screenshot","close"]},
            "url":{"type":"string"},"ref":{"type":"integer","description":"element ref from the latest snapshot"},
            "text":{"type":"string"},"submit":{"type":"boolean","description":"press Enter after typing"},
            "key":{"type":"string"},"js":{"type":"string"},"path":{"type":"string"}},"required":["action"]}}}]);
    let mut msgs = vec![
        json!({"role":"system","content":"You are Jev, a browser-use agent. Complete the task with the browser tool. Refs change after every navigation, so use the latest snapshot. \
When finished, reply with a concise report of what you found or did (include exact data the requester needs). Do not enter passwords or payment details."}),
        json!({"role":"user","content":task}),
    ];
    for _ in 0..30 {
        let m = ui::brew("jev browsing", || llm::chat(cfg, llm::Who::Jev, &msgs, Some(&tool)))?;
        msgs.push(m.clone());
        let Some(calls) = m["tool_calls"].as_array().filter(|c| !c.is_empty()) else {
            return Ok(m["content"].as_str().unwrap_or("").to_string());
        };
        for c in calls {
            let args: Value = serde_json::from_str(c["function"]["arguments"].as_str().unwrap_or("{}")).unwrap_or(json!({}));
            let label = format!("{} {}", args["action"].as_str().unwrap_or(""), args["url"].as_str().or(args["text"].as_str()).map(String::from).or(args["ref"].as_u64().map(|r| format!("@{r}"))).unwrap_or_default());
            say(&format!("🌐 {label}"));
            let out = browser::act(&args).unwrap_or_else(|e| format!("error: {e}"));
            msgs.push(json!({"role":"tool","tool_call_id":c["id"],"content":out}));
        }
    }
    Err("jev hit the browsing step limit".into())
}

/// Hermes-style learning loop: after real work, Jev may write a new skill, improve a used one, and save memory.
pub fn distill(cfg: &Config, task: &str, trace: &str, used: &[Entry], tool_calls: usize) {
    if tool_calls < 4 {
        return; // too small to learn from
    }
    let used_list: String = used.iter().map(|s| format!("### {}\n{}\n", s.name, s.body)).collect();
    let existing: String = config::library("skills").iter().map(|s| format!("{}: {}\n", s.name, s.description)).collect();
    let sys = "You are Jev, curator of a skills library (procedural memory) for a coding agent. \
Given a finished task and its trace, decide if there is a REUSABLE procedure worth saving (non-obvious steps, gotchas, commands that worked). \
Do not save one-off trivia. If a skill that was used turned out wrong or incomplete, return an improved full version under the same name. \
Also extract durable facts about the user/project worth remembering. \
Skill body is markdown; its FIRST line must be a one-line description. Names are kebab-case. \
Reply JSON only: {\"skills\":[{\"name\":\"..\",\"body\":\"..\"}],\"memory\":[\"fact\"]}";
    let user = format!("TASK:\n{task}\n\nTRACE:\n{trace}\n\nSKILLS USED:\n{used_list}\nEXISTING SKILLS:\n{existing}");
    let Ok(v) = ui::brew("jev distilling", || llm::json(cfg, llm::Who::Jev, sys, &user)) else { return };
    for s in v["skills"].as_array().into_iter().flatten() {
        let (Some(name), Some(body)) = (s["name"].as_str(), s["body"].as_str()) else { continue };
        let desc = body.lines().next().unwrap_or("").trim_start_matches('#').trim();
        let doc = if body.starts_with("---") { body.to_string() } else { format!("---\nname: {name}\ndescription: {desc}\n---\n\n{body}\n") };
        if let Ok((name, existed)) = config::save_skill(name, &doc) {
            let verb = if existed { "refined" } else { "learned" };
            say(&format!("{verb} skill: {name}"));
            ui::step("jev", &format!("{verb} skill {name}"));
        }
    }
    let known = config::memory();
    for m in v["memory"].as_array().into_iter().flatten().filter_map(|m| m.as_str()) {
        if !known.iter().any(|k| k == m) && config::remember(m).is_ok() {
            say(&format!("remembered: {m}"));
        }
    }
}
