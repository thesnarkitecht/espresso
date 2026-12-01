mod agent;
mod browser;
mod config;
mod jev;
mod llm;
mod tiles;
mod tools;
mod ui;

use config::Config;
use std::io::{IsTerminal, Read};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "thesnarkitecht/espresso";

fn help() {
    println!(
        "{}  {}

{}
  espresso                 open the bar (interactive)
  espresso \"task…\"         pull one shot and exit (also reads stdin)
  espresso setup           set barista + jev keys/models and starter files
  espresso doctor          check key, models and browser
  espresso skills          list the skills library
  espresso memory          show what espresso remembers
  espresso update          update to the latest release

{}
  -m, --model <id>         barista model   (default anthropic/claude-sonnet-5.5)
  -j, --jev <id>           jev model       (default google/gemini-3.8-flash)
  -y, --yolo               skip jev's command vetting
      --no-tiles           plain output, no live panes

{}
  /logging  toggle the logs pane     /yolo     toggle vetting
  /model    show or set the model    /jev      show or set jev's model
  /skills   list skills              /memory   show memory
  /clear    fresh cup                /exit     leave

{} ~/.espresso — config.json · memory.md · style.md · skills/<name>/SKILL.md · super-skills/<name>/SKILL.md",
        ui::bold("espresso"),
        ui::dim(VERSION),
        ui::roast("usage"),
        ui::roast("flags"),
        ui::roast("in the bar"),
        ui::roast("home")
    );
}

fn banner(cfg: &Config) {
    let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    let cwd = if !home.is_empty() && cwd.starts_with(&home) { cwd.replacen(&home, "~", 1) } else { cwd };
    let skills = config::library("skills").len();
    eprintln!();
    ui::steam(&[
        format!("{}   {} {}", ui::roast("  ┌─────┐"), ui::bold("espresso"), ui::dim(VERSION)),
        format!("{}   {} {}  {} {}", ui::roast("  │     │┐"), ui::dim("barista"), ui::crema(&cfg.model), ui::dim("jev"), ui::crema(&cfg.jev_model)),
        format!("{}   {}", ui::roast("  └─────┘"), ui::dim(&format!("{cwd} · {skills} skills · /help"))),
    ]);
    eprintln!();
}

fn main() {
    let mut cfg = Config::load();
    let mut words: Vec<String> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--help" | "help" => return help(),
            "-V" | "--version" | "version" => return println!("espresso {VERSION}"),
            "-y" | "--yolo" => cfg.yolo = true,
            "--no-tiles" => std::env::set_var("ESPRESSO_NO_TILES", "1"),
            "-m" | "--model" => cfg.model = args.next().unwrap_or(cfg.model),
            "-j" | "--jev" => cfg.jev_model = args.next().unwrap_or(cfg.jev_model),
            _ => words.push(a),
        }
    }
    match words.first().map(String::as_str) {
        Some("setup" | "init") if words.len() == 1 => return setup(),
        Some("update") if words.len() == 1 => return update(),
        Some("doctor") if words.len() == 1 => return doctor(&cfg),
        Some("skills") if words.len() == 1 => return list_skills(),
        Some("memory") if words.len() == 1 => return show_memory(),
        _ => {}
    }
    let mut prompt = words.join(" ");
    if !std::io::stdin().is_terminal() {
        let mut piped = String::new();
        let _ = std::io::stdin().read_to_string(&mut piped);
        if !piped.trim().is_empty() {
            prompt = if prompt.is_empty() { piped } else { format!("{prompt}\n\n{piped}") };
        }
    }
    if cfg.api_key.is_empty() {
        if !std::io::stdin().is_terminal() {
            ui::warn("no API key yet — run `espresso setup` (or set OPENROUTER_API_KEY)");
            std::process::exit(1);
        }
        ui::note("first pour — let's set you up.");
        setup();
        let yolo = cfg.yolo;
        cfg = Config { yolo, ..Config::load() };
        if cfg.api_key.is_empty() {
            std::process::exit(1);
        }
    }
    let mut s = agent::Session::new(cfg);
    if !prompt.trim().is_empty() {
        tiles::enable();
        s.run(&prompt);
        tiles::disable();
        return;
    }
    repl(s);
}

fn repl(mut s: agent::Session) {
    banner(&s.cfg);
    let mut rl = match rustyline::DefaultEditor::new() {
        Ok(r) => r,
        Err(e) => return ui::warn(&e.to_string()),
    };
    let hist = config::home().join("history");
    let _ = rl.load_history(&hist);
    loop {
        tiles::enable(); // re-fits after resizes
        let line = match rl.readline("☕ › ") {
            Ok(l) => l,
            Err(rustyline::error::ReadlineError::Interrupted) => continue,
            Err(_) => break,
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let _ = rl.add_history_entry(line);
        let _ = std::fs::create_dir_all(config::home());
        let _ = rl.save_history(&hist);
        let (cmd, arg) = line.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((line, ""));
        match cmd {
            "/exit" | "/quit" | "/q" => break,
            "/help" => help(),
            "/clear" => {
                s.clear();
                ui::note("fresh cup.");
            }
            "/logging" | "/logs" => {
                if !tiles::on() {
                    ui::note("tiles are off (small or non-tty terminal) — logs are in ~/.espresso/espresso.log");
                } else {
                    let v = tiles::toggle_logs();
                    ui::note(if v { "logs pane open." } else { "logs pane closed." });
                }
            }
            "/yolo" => {
                s.cfg.yolo = !s.cfg.yolo;
                ui::note(if s.cfg.yolo { "yolo: jev stops vetting commands." } else { "jev is vetting commands again." });
            }
            "/model" if arg.is_empty() => ui::note(&format!("barista: {}", s.cfg.model)),
            "/model" => {
                s.cfg.model = arg.into();
                ui::note(&format!("barista → {arg}"));
            }
            "/jev" if arg.is_empty() => ui::note(&format!("jev: {}", s.cfg.jev_model)),
            "/jev" => {
                s.cfg.jev_model = arg.into();
                ui::note(&format!("jev → {arg}"));
            }
            "/skills" => list_skills(),
            "/memory" => show_memory(),
            c if c.starts_with('/') => ui::warn(&format!("unknown command {c} — try /help")),
            _ => s.run(line),
        }
    }
    tiles::disable();
}

fn list_skills() {
    for (dir, label) in [("super-skills", "super skills"), ("skills", "skills")] {
        let l = config::library(dir);
        eprintln!("{} {}", ui::roast(label), ui::dim(&format!("({})", l.len())));
        for e in l {
            eprintln!("  {} {}", ui::crema(&e.name), ui::dim(&e.description));
        }
    }
}

fn show_memory() {
    let m = config::memory();
    if m.is_empty() {
        ui::note("nothing remembered yet.");
    }
    for x in m {
        eprintln!("  {} {x}", ui::roast("•"));
    }
}

fn ask(q: &str, current: &str, secret: bool) -> String {
    let shown = if current.is_empty() {
        String::new()
    } else if secret {
        format!(" [{}…{}]", &current[..current.len().min(6)], &current[current.len().saturating_sub(4)..])
    } else {
        format!(" [{current}]")
    };
    eprint!("  {} {q}{} ", ui::roast("?"), ui::dim(&shown));
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
    s.trim().to_string()
}

/// Interactive setup. Only two things are required: the barista's key and Jev's key (which can be the same).
fn setup() {
    let home = config::home();
    let _ = std::fs::create_dir_all(&home);
    let path = config::file();
    let mut v: serde_json::Value = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(serde_json::json!({}));
    let cur = Config::load();
    eprintln!("\n{}  {}\n", ui::bold("espresso setup"), ui::dim("enter keeps the [current] value · keys from openrouter.ai/keys"));
    let mut set = |k: &str, val: String| {
        if !val.is_empty() {
            v[k] = val.into();
        }
    };
    eprintln!("{}", ui::roast("barista — does the work"));
    set("api_key", ask("API key:", &cur.api_key, true));
    set("model", ask("model:", &cur.model, false));
    eprintln!("{}", ui::roast("jev — routes context, vets commands, browses, learns skills"));
    let jk = ask("API key (enter = same as barista):", &cur.jev_api_key, true);
    set("jev_api_key", jk);
    set("jev_model", ask("model:", &cur.jev_model, false));
    if v["api_key"].as_str().unwrap_or("").is_empty() {
        return ui::warn("a barista API key is required.");
    }
    if let Err(e) = std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap()) {
        return ui::warn(&e.to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    let starter = |p: std::path::PathBuf, body: &str| {
        if !p.exists() {
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            let _ = std::fs::write(p, body);
        }
    };
    starter(home.join("style.md"), "Talk like a calm senior engineer: short sentences, no fluff, no emojis. Show results, not plans.\n");
    starter(
        home.join("super-skills/ship-it/SKILL.md"),
        "---\nname: ship-it\ndescription: Building a new app, CLI or feature end-to-end and getting it running\n---\n\n# Ship it\n1. Read what exists before writing anything.\n2. Get the smallest working version running first, then iterate.\n3. Add one test per non-trivial piece of logic and run it.\n4. Leave a README section explaining how to run it.\n",
    );
    starter(
        home.join("skills/git-commit/SKILL.md"),
        "---\nname: git-commit\ndescription: Writing good git commits for the user's changes\n---\n\n# Git commit\n- `git status` and `git diff --stat` first.\n- Imperative subject under 60 chars; body says why.\n- Never commit secrets (.env, keys).\n",
    );
    eprintln!("\n  {} saved {}", ui::green("✓"), path.display());
    eprintln!("  {} run {} to check the keys, {} to open the bar\n", ui::green("✓"), ui::bold("espresso doctor"), ui::bold("espresso"));
}

fn doctor(cfg: &Config) {
    let ok = |b: bool, s: &str| eprintln!("  {} {s}", if b { ui::green("✓") } else { ui::red("✗") });
    ok(!cfg.api_key.is_empty(), "barista key");
    ok(true, if cfg.jev_api_key.is_empty() { "jev key (sharing barista's)" } else { "jev key" });
    if !cfg.api_key.is_empty() {
        for (who, w, m) in [("barista", llm::Who::Barista, &cfg.model), ("jev", llm::Who::Jev, &cfg.jev_model)] {
            let r = llm::chat(cfg, w, &[serde_json::json!({"role":"user","content":"Reply with: ok"})], None);
            ok(r.is_ok(), &format!("{who} {m} {}", r.err().unwrap_or_default()));
        }
    }
    let chrome = std::env::var("ESPRESSO_CHROME").ok().map(Into::into).or_else(|| headless_chrome::browser::default_executable().ok());
    match chrome {
        Some(p) => ok(true, &format!("browser {}", p.display())),
        None => eprintln!("  {} browser: none installed — jev will fetch Chromium on first browse", ui::crema("~")),
    }
    ok(true, &format!("home {}", config::home().display()));
    ok(true, &format!("{} skills · {} super skills · {} memories", config::library("skills").len(), config::library("super-skills").len(), config::memory().len()));
}

fn update() {
    let exe = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.display().to_string())).unwrap_or_default();
    eprintln!("{} refilling from github.com/{REPO}…", ui::roast("☕"));
    let script = format!("curl -fsSL https://raw.githubusercontent.com/{REPO}/main/install.sh | ESPRESSO_INSTALL_DIR='{exe}' sh");
    match std::process::Command::new("sh").arg("-c").arg(script).status() {
        Ok(s) if s.success() => {}
        _ => {
            ui::warn("update failed");
            std::process::exit(1);
        }
    }
}
