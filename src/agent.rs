//! The loop:
//!   prompt ─▶ jev pours (memory · skills · tools) ┐
//!          └▶ jev picks a super skill ────────────┼▶ system prompt (+ style card) ▶ barista
//!   barista writes success criteria ("shots")
//!   for each shot: pull it (tool calls) ▶ taste it (review & fix) ▶ next shot
//!   jev distills the work into skills + memory
use crate::config::{self, Config};
use crate::{jev, llm, tiles, tools, ui};
use serde_json::{json, Value};
use std::collections::BTreeSet;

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
Shell commands are vetted by Jev, your helper; if one is blocked, find a safer route. \
If you need a capability you don't have, use `tool_search`.",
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
        self.trace.clear();
        self.calls = 0;
        tiles::log(&format!("request: {prompt}"));

        // ── Jev decides what's relevant (two decisions, in parallel) ──
        let memory = config::memory();
        let skills = config::library("skills");
        let supers = config::library("super-skills");
        let cfg = &self.cfg;
        let (pour, sup) = ui::brew("jev pouring context", || {
            std::thread::scope(|s| {
                let a = s.spawn(|| jev::pour(cfg, prompt, &memory, &skills));
                let b = s.spawn(|| jev::pick_super(cfg, prompt, &supers));
                (a.join().unwrap(), b.join().unwrap())
            })
        });

        // ── system prompt: base + style card + super skill + poured skills/memory ──
        let mut sys = base_prompt();
        let style = config::style_card();
        if !style.trim().is_empty() {
            sys.push_str(&format!("\n\n# Style card\n{style}"));
        }
        if let Some(s) = &sup {
            sys.push_str(&format!("\n\n# Super skill: {} (follow this playbook)\n{}", s.name, s.body));
        }
        for s in &pour.skills {
            let files = config::skill_files(s);
            sys.push_str(&format!("\n\n# Skill: {}\n{}", s.name, s.body));
            if !files.is_empty() {
                sys.push_str(&format!("\n(skill files: {})", files.join(", ")));
            }
        }
        if !pour.memory.is_empty() {
            sys.push_str("\n\n# Memory\n");
            sys.push_str(&pour.memory.iter().map(|m| format!("- {m}\n")).collect::<String>());
        }
        let others: Vec<&str> = skills.iter().filter(|s| !pour.skills.iter().any(|p| p.name == s.name)).map(|s| s.name.as_str()).collect();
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
        let mut board: Vec<(char, String)> = shots.iter().map(|s| ('○', s.clone())).collect();
        tiles::shots(board.clone());

        if shots.is_empty() {
            let out = self.pull(&mut active, None);
            self.finish(&out);
        } else {
            ui::step("shots", &format!("{} criteria", shots.len()));
            for (i, s) in shots.iter().enumerate() {
                eprintln!("  {} {}", ui::roast(&format!("◐ shot {}/{}", i + 1, shots.len())), ui::bold(s));
            }
            for (i, shot) in shots.iter().enumerate() {
                board[i].0 = '◐';
                tiles::shots(board.clone());
                eprintln!("\n{} {}", ui::roast(&format!("── shot {}/{}", i + 1, shots.len())), ui::crema(shot));
                self.history.push(json!({"role":"user","content":format!(
                    "Shot {}/{}: fully complete this criterion now using tool calls.\nCriterion: {shot}", i + 1, shots.len())}));
                let said = self.pull(&mut active, Some("pulling"));
                print_aside(&said);

                // ── review & fix bugs ──
                let mut passed = false;
                for round in 0..TASTES {
                    self.history.push(json!({"role":"user","content":format!(
                        "Taste test for shot {}: verify the criterion is actually met — run it, test it, read the result; don't assume. \
Fix any bugs you find. Then reply with a first line of exactly `VERDICT: PASS` or `VERDICT: FAIL — <why>`.\nCriterion: {shot}", i + 1)}));
                    let verdict = self.pull(&mut active, Some(if round == 0 { "tasting" } else { "re-tasting" }));
                    passed = verdict.trim_start().to_uppercase().starts_with("VERDICT: PASS");
                    print_aside(&verdict);
                    if passed {
                        break;
                    }
                }
                board[i].0 = if passed { '●' } else { '✗' };
                tiles::shots(board.clone());
                eprintln!("  {}", if passed { ui::green("● good shot") } else { ui::red("✗ still bitter — moving on") });
            }
            self.history.push(json!({"role":"user","content":"All shots pulled. Give the user a short, plain summary of what was done, anything that failed, and anything they need to do."}));
            let m = ui::brew("serving", || llm::chat(&self.cfg, llm::Who::Barista, &self.history, None));
            match m {
                Ok(m) => {
                    self.history.push(m.clone());
                    self.finish(m["content"].as_str().unwrap_or(""));
                }
                Err(e) => ui::warn(&e),
            }
        }

        // ── Hermes-style learning ──
        let trace = self.trace.join("\n");
        jev::distill(&self.cfg, prompt, &trace, &pour.skills, self.calls);
    }

    /// Ask for success criteria. Empty for chat / trivial questions.
    fn criteria(&mut self) -> Vec<String> {
        let ask = json!({"role":"user","content":
            "Before doing anything, define success criteria for my request: 1-5 concrete, verifiable outcomes, ordered. \
If it's just a question or chat that needs no work, return an empty list. Reply JSON only: {\"criteria\":[\"...\"]}"});
        let mut msgs = self.history.clone();
        msgs.push(ask);
        let r = ui::brew("defining shots", || llm::chat(&self.cfg, llm::Who::Barista, &msgs, None));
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
    fn pull(&mut self, active: &mut BTreeSet<String>, label: Option<&str>) -> String {
        for _ in 0..STEP_LIMIT {
            self.compact();
            let defs = tools::defs(active);
            let m = match ui::brew(label.unwrap_or("thinking"), || llm::chat(&self.cfg, llm::Who::Barista, &self.history, Some(&defs))) {
                Ok(m) => m,
                Err(e) => {
                    ui::warn(&e);
                    return String::new();
                }
            };
            self.history.push(m.clone());
            let text = m["content"].as_str().unwrap_or("").to_string();
            let Some(calls) = m["tool_calls"].as_array().filter(|c| !c.is_empty()) else { return text };
            if !text.trim().is_empty() {
                print_aside(&text);
            }
            for c in calls {
                let name = c["function"]["name"].as_str().unwrap_or("");
                let raw = c["function"]["arguments"].as_str().unwrap_or("{}");
                let args: Value = serde_json::from_str(raw).unwrap_or(json!({}));
                ui::step(name, &summary(name, &args));
                tiles::log(&format!("tool {name} {}", raw.chars().take(300).collect::<String>()));
                let out = tools::exec(&mut tools::Ctx { cfg: &self.cfg, active }, name, &args);
                if out.starts_with("error:") {
                    eprintln!("    {}", ui::red(&out.lines().next().unwrap_or("").chars().take(120).collect::<String>()));
                }
                self.calls += 1;
                self.trace.push(format!("{name}({}) → {}", raw.chars().take(200).collect::<String>(), out.chars().take(200).collect::<String>().replace('\n', " ")));
                self.history.push(json!({"role":"tool","tool_call_id":c["id"],"content":out}));
            }
        }
        ui::warn("step limit reached for this shot");
        String::new()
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

    fn finish(&self, text: &str) {
        if !text.trim().is_empty() {
            println!();
            ui::pour(text.trim());
            println!();
        }
    }
}

fn print_aside(text: &str) {
    for l in text.trim().lines().take(12) {
        eprintln!("  {}", ui::dim(l));
    }
}

fn summary(name: &str, a: &Value) -> String {
    let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
    match name {
        "bash" => s("command"),
        "read" | "write" | "edit" => s("path"),
        "browse" => s("task"),
        "fetch" => s("url"),
        "tool_search" => s("query"),
        "remember" => s("note"),
        "skill" => s("name"),
        _ => a.to_string(),
    }
}
