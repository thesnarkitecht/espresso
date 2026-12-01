//! The loop:
//!   prompt ─▶ jev pours: memory · skills · tools · super skill ─▶ system prompt (+ style card) ─▶ barista
//!   barista writes success criteria ("shots")
//!   for each shot: pull it (tool calls, every command vetted by jev) ▶ taste it (review & fix,
//!   jev judges the evidence) ▶ next shot
//!   jev decides what's worth learning; the barista writes the skill down
use crate::config::{self, Config};
use crate::{jev, llm, tiles, tools, ui};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::Instant;

const STEP_LIMIT: usize = 40; // tool rounds per pull/taste
const TASTES: usize = 3; // review rounds per shot

pub struct Session {
    pub cfg: Config,
    history: Vec<Value>, // [0] is the system prompt, rebuilt per request
    trace: Vec<String>,
    calls: usize,
}

fn base_prompt() -> String {
    let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    let mut s = format!(
        "You are espresso, a terminal coding & automation agent. You work in {cwd} on {}.\n\
Be direct and concise. Act with tools rather than describing what you would do. Prefer small, verifiable steps; \
run code and tests to check your work. Use `edit` for surgical changes and `write` for new files. \
Every shell command is vetted by Jev, a decision model; risky ones need the user's yes, so prefer plain, \
project-local commands. If you need a capability you don't have, use `tool_search`.",
        std::env::consts::OS
    );
    for f in ["AGENTS.md", "ESPRESSO.md"] {
        if let Ok(t) = std::fs::read_to_string(f) {
            s.push_str(&format!("\n\n# Project notes ({f})\n{t}"));
        }
    }
    s
}

impl Session {
    pub fn new(cfg: Config) -> Session {
        Session { cfg, history: vec![json!({"role":"system","content":""})], trace: vec![], calls: 0 }
    }

    pub fn clear(&mut self) {
        self.history.truncate(1);
    }

    pub fn run(&mut self, prompt: &str) {
        let started = Instant::now();
        llm::reset_usage();
        ui::new_request();
        ui::CANCEL.store(false, std::sync::atomic::Ordering::Relaxed);
        ui::context("");
        self.trace.clear();
        self.calls = 0;
        tiles::log(&format!("request: {prompt}"));

        // ── Jev pours the context ──
        let memory = config::memory();
        let skills = config::library("skills");
        let supers = config::library("super-skills");
        let cfg = &self.cfg;
        let pour = ui::brew("jev is pouring", || jev::pour(cfg, prompt, &memory, &skills, &supers));
        show_pour(&pour);
        if ui::cancelled() {
            return stopped();
        }

        // ── system prompt: base + style card + super skill + poured skills/memory ──
        let mut sys = base_prompt();
        let style = config::style_card();
        if !style.trim().is_empty() {
            sys.push_str(&format!("\n\n# Style card\n{style}"));
        }
        if let Some(s) = &pour.sup {
            sys.push_str(&format!("\n\n# Super skill: {} (follow this playbook)\n{}", s.name, s.body));
        }
        for (s, _) in &pour.skills {
            sys.push_str(&format!("\n\n# Skill: {}\n{}", s.name, s.body));
            let files = config::skill_files(s);
            if !files.is_empty() {
                sys.push_str(&format!("\n(skill files: {})", files.join(", ")));
            }
        }
        if !pour.memory.is_empty() {
            sys.push_str("\n\n# Memory\n");
            sys.push_str(&pour.memory.iter().map(|m| format!("- {m}\n")).collect::<String>());
        }
        let others: Vec<&str> = skills.iter().filter(|s| !pour.skills.iter().any(|(p, _)| p.name == s.name)).map(|s| s.name.as_str()).collect();
        if !others.is_empty() {
            sys.push_str(&format!("\n\nOther skills exist ({}); load one with the `skill` tool if it becomes relevant.", others.join(", ")));
        }
        self.history[0] = json!({"role":"system","content":sys});

        let mut active: BTreeSet<String> = tools::CORE.iter().map(|s| s.to_string()).collect();
        active.extend(pour.tools.iter().cloned());
        if !skills.is_empty() {
            active.insert("skill".into());
        }
        self.history.push(json!({"role":"user","content":prompt}));

        // ── success criteria ──
        let shots = self.criteria();
        let mut good = 0;
        if shots.is_empty() {
            self.pull(&mut active, prompt, "thinking", ui::Voice::Answer);
        } else {
            eprintln!("\n  {}", ui::bold(&ui::roast(&format!("{} shot{}", shots.len(), if shots.len() == 1 { "" } else { "s" }))));
            for s in &shots {
                eprintln!("  {} {}", ui::dim("○"), s);
            }
            for (i, shot) in shots.iter().enumerate() {
                if ui::cancelled() {
                    return stopped();
                }
                ui::context(&format!("shot {}/{}", i + 1, shots.len()));
                let t0 = Instant::now();
                let mark = self.trace.len();
                eprintln!("\n  {} {}", ui::roast(&format!("◐ {}/{}", i + 1, shots.len())), ui::bold(&ui::crema(shot)));
                self.history.push(json!({"role":"user","content":format!(
                    "Shot {}/{}: fully complete this criterion now using tool calls.\nCriterion: {shot}", i + 1, shots.len())}));
                self.pull(&mut active, shot, "pulling the shot", ui::Voice::Aside);

                // ── review & fix bugs; Jev judges the evidence ──
                let mut verdict: (bool, Option<f64>) = (false, None);
                let mut note = String::new();
                for round in 0..TASTES {
                    if ui::cancelled() {
                        return stopped();
                    }
                    self.history.push(json!({"role":"user","content":format!(
                        "Taste test for shot {}: verify the criterion is actually met — run it, test it, read the result; don't assume. \
Fix any bugs you find. Then reply with what you checked and a final line `VERDICT: PASS` or `VERDICT: FAIL — <why>`.{note}\nCriterion: {shot}", i + 1)}));
                    let said = self.pull(&mut active, shot, if round == 0 { "tasting" } else { "re-tasting" }, ui::Voice::Aside);
                    let evidence = format!("{}\n\nreviewer said:\n{said}", self.trace[mark..].join("\n"));
                    let llm_pass = said.to_uppercase().contains("VERDICT: PASS");
                    let p = ui::brew("jev is judging", || jev::judge(&self.cfg, shot, &evidence));
                    verdict = (p.map_or(llm_pass, |p| p >= jev::YES), p);
                    if verdict.0 {
                        break;
                    }
                    note = format!("\nJev judged the last check as not convincing ({}). Show real evidence this time.", p.map(|p| format!("{p:.2}")).unwrap_or("?".into()));
                }
                let score = verdict.1.map(|p| format!(" · jev {p:.2}")).unwrap_or_default();
                if verdict.0 {
                    good += 1;
                    eprintln!("  {}{}", ui::green("● good shot"), ui::dim(&format!("{score} · {}", ui::secs(t0.elapsed()))));
                } else {
                    eprintln!("  {}{}", ui::red("✗ still bitter"), ui::dim(&format!("{score} · {} · moving on", ui::secs(t0.elapsed()))));
                }
            }
            ui::context("");
            if ui::cancelled() {
                return stopped();
            }
            self.history.push(json!({"role":"user","content":"All shots pulled. Give the user a short, plain summary of what was done, anything that failed, and anything they need to do."}));
            let mut out = ui::Stream::new(ui::Voice::Answer);
            let r = ui::brew("serving", || llm::chat_stream(&self.cfg, &self.history, None, Some(&mut |t: &str| out.push(t))));
            out.finish();
            match r {
                Ok(m) => self.history.push(m),
                Err(e) => ui::warn(&e),
            }
        }

        self.learn(prompt, &skills);
        let tally = if shots.is_empty() { String::new() } else { format!("{good}/{} shots · ", shots.len()) };
        eprintln!("  {}\n", ui::dim(&format!("─ {tally}{} tool calls · {}{}", self.calls, ui::secs(started.elapsed()), usage())));
    }

    /// Ask for success criteria. Empty for chat / trivial questions.
    fn criteria(&mut self) -> Vec<String> {
        let ask = json!({"role":"user","content":
            "Before doing anything, define success criteria for my request: 1-5 concrete, verifiable outcomes, ordered. \
If it's just a question or chat that needs no work, return an empty list. Reply JSON only: {\"criteria\":[\"...\"]}"});
        let mut msgs = self.history.clone();
        msgs.push(ask);
        let r = ui::brew("defining the shots", || llm::chat(&self.cfg, &msgs, None));
        let list: Vec<String> = match r.map(|m| llm::parse_json(m["content"].as_str().unwrap_or(""))) {
            Ok(Ok(v)) => v["criteria"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).take(5).collect(),
            Ok(Err(e)) | Err(e) => {
                tiles::log(&format!("criteria failed: {e}"));
                vec![]
            }
        };
        if !list.is_empty() {
            let plan: String = list.iter().enumerate().map(|(i, c)| format!("{}. {c}\n", i + 1)).collect();
            self.history.push(json!({"role":"assistant","content":format!("Success criteria:\n{plan}")}));
        }
        list
    }

    /// Tool-calling loop until the model answers without tools. Returns its final text.
    fn pull(&mut self, active: &mut BTreeSet<String>, task: &str, label: &str, voice: ui::Voice) -> String {
        for _ in 0..STEP_LIMIT {
            if ui::cancelled() {
                return String::new();
            }
            self.compact();
            let defs = tools::defs(active);
            let mut out = ui::Stream::new(voice);
            let r = ui::brew(label, || llm::chat_stream(&self.cfg, &self.history, Some(&defs), Some(&mut |t: &str| out.push(t))));
            out.finish();
            let m = match r {
                Ok(m) => m,
                Err(e) => {
                    ui::warn(&e);
                    return String::new();
                }
            };
            self.history.push(m.clone());
            let text = m["content"].as_str().unwrap_or("").to_string();
            let Some(calls) = m["tool_calls"].as_array().filter(|c| !c.is_empty()) else { return text };
            for c in calls {
                let name = c["function"]["name"].as_str().unwrap_or("");
                let raw = c["function"]["arguments"].as_str().unwrap_or("{}");
                let args: Value = serde_json::from_str(raw).unwrap_or(json!({}));
                tiles::log(&format!("tool {name} {}", raw.chars().take(300).collect::<String>()));
                let out = match self.gate(name, &args, task) {
                    Err(blocked) => {
                        eprintln!("    {} {} {}", ui::red("⊘"), ui::crema(&format!("{name:<6}")), ui::dim("not run"));
                        format!("error: {blocked}")
                    }
                    Ok(()) => {
                        let cfg = &self.cfg;
                        ui::step(name, &summary(name, &args), || tools::exec(&mut tools::Ctx { cfg, active }, name, &args), |out, ok| note(name, &args, out, ok))
                    }
                };
                self.calls += 1;
                self.trace.push(format!("{name}({}) → {}", raw.chars().take(200).collect::<String>(), out.chars().take(300).collect::<String>().replace('\n', " ")));
                self.history.push(json!({"role":"tool","tool_call_id":c["id"],"content":out}));
            }
        }
        ui::warn("step limit reached for this shot");
        String::new()
    }

    /// Command safe? yes → run. Otherwise you decide (refused when nobody's at the keyboard).
    fn gate(&self, name: &str, args: &Value, task: &str) -> Result<(), String> {
        if name != "bash" || self.cfg.yolo {
            return Ok(());
        }
        let cmd = args["command"].as_str().unwrap_or("");
        match ui::brew("jev is vetting", || jev::vet(&self.cfg, cmd, task)) {
            jev::Verdict::Run => Ok(()),
            jev::Verdict::Ask(why) => {
                eprintln!("    {} {}", ui::badge("jev"), ui::dim(&format!("wants your eyes on this · {why}")));
                eprintln!("      {}", ui::crema(&ui::cut(cmd, 200)));
                if ui::confirm("run it?") {
                    Ok(())
                } else {
                    Err(format!("not run — jev flagged it ({why}) and the user did not approve. Find a safer approach or ask the user."))
                }
            }
        }
    }

    /// Hermes-style learning: Jev decides if there's a skill here (and whether it's new); the barista writes it.
    fn learn(&mut self, task: &str, skills: &[config::Entry]) {
        if self.calls < 4 {
            return;
        }
        let trace = self.trace.join("\n");
        let cfg = &self.cfg;
        let Some(l) = ui::brew("jev is tasting the work", || jev::learn(cfg, task, &trace, skills)) else { return };
        let write_skill = l.reusable >= jev::YES;
        let refine = l.refine.as_ref().and_then(|r| skills.iter().find(|s| &s.name == r));
        let mut ask = format!("TASK:\n{task}\n\nTRACE:\n{trace}\n\n");
        if let Some(r) = refine {
            ask.push_str(&format!("EXISTING SKILL `{}` (improve it; keep what still holds):\n{}\n\n", r.name, r.body));
        }
        let sys = if write_skill {
            "You maintain a skills library for a coding agent. Write the reusable procedure from this work as a skill: \
markdown, first line a one-sentence description, then concise numbered steps with the exact commands and gotchas. \
Also list durable facts about the user or project worth remembering (may be empty). \
Reply JSON only: {\"skill\":{\"name\":\"kebab-case\",\"body\":\"...\"},\"facts\":[\"...\"]}"
        } else {
            "List durable facts about the user or project from this work worth remembering in future sessions (preferences, conventions, setup). \
Often there are none. Reply JSON only: {\"facts\":[\"...\"]}"
        };
        let Ok(v) = ui::brew("writing it down", || llm::json(cfg, sys, &ask)) else { return };
        if write_skill {
            let name = refine.map(|r| r.name.clone()).or_else(|| v["skill"]["name"].as_str().map(String::from));
            if let (Some(name), Some(body)) = (name, v["skill"]["body"].as_str()) {
                let desc = body.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim_start_matches('#').trim();
                let doc = if body.starts_with("---") { body.to_string() } else { format!("---\nname: {name}\ndescription: {desc}\n---\n\n{body}\n") };
                if let Ok((name, existed)) = config::save_skill(&name, &doc) {
                    let verb = if existed { "refined" } else { "learned" };
                    ui::jev(&format!("{verb} skill {} · reusable {:.2}", ui::crema(&name), l.reusable));
                }
            }
        }
        let known = config::memory();
        let fresh: Vec<String> = v["facts"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).filter(|f| !known.contains(f)).collect();
        let keep = jev::keep_facts(cfg, task, &fresh);
        for f in &keep {
            let _ = config::remember(f);
        }
        if !keep.is_empty() {
            ui::jev(&format!("remembered {}", ui::cut(&keep.join(" · "), 90)));
        }
    }

    /// Keep context lean: shrink old tool outputs once the transcript gets big.
    fn compact(&mut self) {
        let size: usize = self.history.iter().map(|m| m["content"].as_str().map_or(0, str::len)).sum();
        if size < 300_000 {
            return;
        }
        let keep = self.history.len().saturating_sub(16);
        for m in self.history[1..keep].iter_mut() {
            if m["role"] == "tool" && m["content"].as_str().is_some_and(|c| c.len() > 400) {
                let head: String = m["content"].as_str().unwrap().chars().take(300).collect();
                m["content"] = json!(format!("{head}\n[…trimmed to save context…]"));
            }
        }
        tiles::log("compacted old tool output");
    }
}

fn stopped() {
    ui::context("");
    eprintln!("\n  {} {}\n", ui::red("■"), ui::dim("stopped — what's done is done; ask again to pick it back up"));
}

/// What Jev poured, as one chat line.
fn show_pour(p: &jev::Pour) {
    if !p.ok {
        ui::jev("couldn't reach jev — brewing with recent memory only");
        return;
    }
    let sep = ui::dim(" · ");
    let mut bits = Vec::new();
    if let Some(s) = &p.sup {
        bits.push(format!("playbook {}", ui::crema(&s.name)));
    }
    if !p.skills.is_empty() {
        bits.push(format!("skills {}", p.skills.iter().map(|(s, _)| ui::crema(&s.name)).collect::<Vec<_>>().join(", ")));
    }
    if !p.tools.is_empty() {
        bits.push(format!("tools {}", p.tools.iter().map(|t| ui::crema(t)).collect::<Vec<_>>().join(", ")));
    }
    if !p.memory.is_empty() {
        bits.push(format!("{} memor{}", p.memory.len(), if p.memory.len() == 1 { "y" } else { "ies" }));
    }
    let text = if bits.is_empty() { ui::dim("nothing extra to pour") } else { bits.join(&sep) };
    eprintln!("  {} {text}", ui::badge("jev"));
}

/// " · 12.4k tok · $0.031" for this request, when the endpoint reports it.
fn usage() -> String {
    let t = llm::TOK_IN.load(std::sync::atomic::Ordering::Relaxed) + llm::TOK_OUT.load(std::sync::atomic::Ordering::Relaxed);
    let tok = if t == 0 { String::new() } else if t < 1000 { format!(" · {t} tok") } else { format!(" · {:.1}k tok", t as f64 / 1000.0) };
    let c = llm::cost();
    tok + &if c > 0.0 { format!(" · ${c:.3}") } else { String::new() }
}

/// The short result shown after a tool line: what changed, or why it failed.
fn note(name: &str, a: &Value, out: &str, ok: bool) -> String {
    let lines = |k: &str| a[k].as_str().map_or(0, |s| s.lines().count());
    if !ok {
        return match name {
            "bash" => out.rsplit("[exit ").next().map(|c| format!("exit {}", c.trim_end_matches(']'))).unwrap_or_default(),
            _ => out.strip_prefix("error: ").unwrap_or(out).lines().next().map(|l| cut(l, 60)).unwrap_or_default(),
        };
    }
    match name {
        "edit" => format!("+{} −{}", lines("new"), lines("old")),
        "write" => format!("+{} lines", lines("content")),
        "read" => format!("{} lines", out.lines().count()),
        "browser" => out.lines().next().and_then(|l| l.strip_prefix("title: ")).map(|t| cut(t, 40)).unwrap_or_default(),
        "fetch" => format!("{} KB", out.len() / 1024),
        _ => String::new(),
    }
}

fn cut(s: &str, n: usize) -> String {
    ui::cut(s, n)
}

fn summary(name: &str, a: &Value) -> String {
    let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
    match name {
        "bash" => s("command"),
        "read" | "write" | "edit" => s("path"),
        "browser" => [s("action"), s("url"), s("target"), a["ref"].as_u64().map(|r| format!("@{r}")).unwrap_or_default(), s("text")]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        "fetch" => s("url"),
        "tool_search" => s("query"),
        "remember" => s("note"),
        "skill" => s("name"),
        _ => a.to_string(),
    }
}
