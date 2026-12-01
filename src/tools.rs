use crate::{config, config::Config, jev, tiles, ui};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_OUT: usize = 30_000;

fn tool(name: &str, desc: &str, props: Value, req: &[&str]) -> Value {
    json!({"type":"function","function":{"name":name,"description":desc,
        "parameters":{"type":"object","properties":props,"required":req}}})
}

/// Always on — the Pi-style core.
pub const CORE: [&str; 5] = ["read", "write", "edit", "bash", "tool_search"];

/// Everything: core + the "other tools" Jev can pour in or the model can find via tool_search.
pub fn catalog() -> Vec<Value> {
    vec![
        tool("read", "Read a text file. Returns numbered lines.", json!({"path":{"type":"string"},"offset":{"type":"integer","description":"1-based start line"},"limit":{"type":"integer"}}), &["path"]),
        tool("write", "Create or overwrite a file with content. Creates parent dirs.", json!({"path":{"type":"string"},"content":{"type":"string"}}), &["path","content"]),
        tool("edit", "Replace an exact, unique string in a file.", json!({"path":{"type":"string"},"old":{"type":"string"},"new":{"type":"string"}}), &["path","old","new"]),
        tool("bash", "Run a shell command in the working directory. Output streams to the user's terminal pane.", json!({"command":{"type":"string"},"timeout":{"type":"integer","description":"seconds, default 300"}}), &["command"]),
        tool("tool_search", "Find and enable extra tools (and list matching skills) by keyword, e.g. 'browser', 'web', 'memory'.", json!({"query":{"type":"string"}}), &["query"]),
        tool("browse", "Hand a web task to Jev, who drives the built-in headless browser (navigate, click, type, read pages, screenshots) and reports back. Use for anything needing a real browser.", json!({"task":{"type":"string"}}), &["task"]),
        tool("fetch", "HTTP GET a URL and return the body as text (no JS). Faster than browse for plain pages/APIs.", json!({"url":{"type":"string"}}), &["url"]),
        tool("remember", "Save a durable fact about the user or project to memory for future sessions.", json!({"note":{"type":"string"}}), &["note"]),
        tool("skill", "Load the full text of a skill from the skills library by name.", json!({"name":{"type":"string"}}), &["name"]),
    ]
}

pub fn name(t: &Value) -> &str {
    t["function"]["name"].as_str().unwrap_or("")
}

pub fn defs(active: &BTreeSet<String>) -> Value {
    Value::Array(catalog().into_iter().filter(|t| active.contains(name(t))).collect())
}

fn clip(mut s: String) -> String {
    if s.len() > MAX_OUT {
        let cut = s.len() - MAX_OUT;
        let cut = (cut..s.len()).find(|i| s.is_char_boundary(*i)).unwrap_or(cut);
        s = format!("[…{cut} bytes clipped…]\n{}", &s[cut..]);
    }
    s
}

pub struct Ctx<'a> {
    pub cfg: &'a Config,
    pub active: &'a mut BTreeSet<String>,
}

pub fn exec(ctx: &mut Ctx, name: &str, a: &Value) -> String {
    let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
    let r: Result<String, String> = match name {
        "read" => std::fs::read_to_string(s("path")).map_err(|e| e.to_string()).map(|t| {
            let off = a["offset"].as_u64().unwrap_or(1).max(1) as usize;
            let lim = a["limit"].as_u64().unwrap_or(2000) as usize;
            t.lines().enumerate().skip(off - 1).take(lim).map(|(i, l)| format!("{:>5}\t{l}", i + 1)).collect::<Vec<_>>().join("\n")
        }),
        "write" => {
            let p = std::path::Path::new(a["path"].as_str().unwrap_or(""));
            if let Some(d) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                let _ = std::fs::create_dir_all(d);
            }
            std::fs::write(p, s("content")).map(|_| format!("wrote {} bytes to {}", s("content").len(), p.display())).map_err(|e| e.to_string())
        }
        "edit" => edit(&s("path"), &s("old"), &s("new")),
        "bash" => bash(ctx.cfg, &s("command"), a["timeout"].as_u64().unwrap_or(300)),
        "tool_search" => Ok(search(ctx.active, &s("query"))),
        "browse" => jev::browse(ctx.cfg, &s("task")),
        "fetch" => crate::llm::get(&s("url")).map(clip),
        "remember" => config::remember(&s("note")).map(|_| "remembered".into()).map_err(|e| e.to_string()),
        "skill" => config::library("skills").into_iter().find(|e| e.name == s("name")).map(|e| {
            let files = config::skill_files(&e);
            if files.is_empty() { e.body } else { format!("{}\n\n[skill files — read as needed]\n{}", e.body, files.join("\n")) }
        }).ok_or_else(|| format!("no skill named {}", s("name"))),
        _ => Err(format!("unknown tool {name}")),
    };
    match r {
        Ok(o) => clip(o),
        Err(e) => format!("error: {e}"),
    }
}

fn edit(path: &str, old: &str, new: &str) -> Result<String, String> {
    let t = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    match t.matches(old).count() {
        0 => Err("old string not found".into()),
        1 => std::fs::write(path, t.replacen(old, new, 1)).map(|_| format!("edited {path}")).map_err(|e| e.to_string()),
        n => Err(format!("old string matches {n} times — add context to make it unique")),
    }
}

fn search(active: &mut BTreeSet<String>, q: &str) -> String {
    let words: Vec<String> = q.to_lowercase().split_whitespace().map(String::from).collect();
    let hit = |hay: &str| {
        let h = hay.to_lowercase();
        words.iter().any(|w| h.contains(w.as_str()))
    };
    let mut out = Vec::new();
    for t in catalog() {
        let n = name(&t).to_string();
        if hit(&format!("{n} {}", t["function"]["description"])) {
            out.push(format!("tool {n}: {} (enabled)", t["function"]["description"].as_str().unwrap_or("")));
            active.insert(n);
        }
    }
    for e in config::library("skills") {
        if hit(&format!("{} {}", e.name, e.description)) {
            out.push(format!("skill {}: {} (load with the `skill` tool)", e.name, e.description));
            active.insert("skill".into());
        }
    }
    if out.is_empty() {
        "nothing matched".into()
    } else {
        out.join("\n")
    }
}

/// Runs a shell command after Jev vets it, streaming output into the terminal tile.
pub fn bash(cfg: &Config, cmd: &str, timeout: u64) -> Result<String, String> {
    if !cfg.yolo {
        let (safe, why) = jev::vet(cfg, cmd);
        if !safe && !ui::confirm(&format!("jev flagged `{cmd}` — {why}. run it?")) {
            return Err(format!("blocked by jev: {why}. Find a safer approach or ask the user."));
        }
    }
    tiles::term_start(cmd);
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let mut readers = Vec::new();
    for pipe in [child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>), child.stderr.take().map(|p| Box::new(p) as _)].into_iter().flatten() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        }));
    }
    drop(tx);
    let start = Instant::now();
    let mut out = String::new();
    let mut killed = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                tiles::term_line(&line);
                out.push_str(&line);
                out.push('\n');
                if out.len() > MAX_OUT * 4 {
                    out = clip(out);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(_) => {}
        }
        if !killed && start.elapsed().as_secs() > timeout {
            let _ = child.kill();
            killed = true;
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    for r in readers {
        let _ = r.join();
    }
    let code = status.code().map(|c| c.to_string()).unwrap_or("signal".into());
    tiles::term_line(&format!("── exit {code}"));
    if killed {
        out.push_str(&format!("\n[killed after {timeout}s]"));
    }
    Ok(format!("{out}[exit {code}]"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edit_requires_unique_match() {
        let p = std::env::temp_dir().join(format!("esp-edit-{}", std::process::id()));
        std::fs::write(&p, "a b a").unwrap();
        let ps = p.to_str().unwrap();
        assert!(edit(ps, "a", "x").is_err());
        assert!(edit(ps, "b", "y").is_ok());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "a y a");
    }
    #[test]
    fn search_enables_tools() {
        let mut a = BTreeSet::new();
        assert!(search(&mut a, "browser").contains("browse"));
        assert!(a.contains("browse"));
    }
    #[test]
    fn bash_runs_with_yolo() {
        let cfg = Config { api_key: String::new(), base_url: String::new(), model: String::new(), jev_model: String::new(), jev_api_key: String::new(), jev_base_url: String::new(), yolo: true };
        let o = bash(&cfg, "echo hi; echo err >&2; exit 3", 10).unwrap();
        assert!(o.contains("hi") && o.contains("err") && o.contains("[exit 3]"));
    }
}
