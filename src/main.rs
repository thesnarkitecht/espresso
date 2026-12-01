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
use std::sync::atomic::{AtomicBool, Ordering};

const VERSION: &str = env!("CARGO_PKG_VERSION");
static BUSY: AtomicBool = AtomicBool::new(false);

const CMDS: &[(&str, &str)] = &[
    ("/help", "what's on the menu"),
    ("/clear", "fresh cup"),
    ("/model", "show or set the barista"),
    ("/jev", "show or set jev's model"),
    ("/yolo", "toggle command vetting"),
    ("/skills", "list the skills library"),
    ("/memory", "what espresso remembers"),
    ("/logging", "show terminal · jev · logs panes"),
    ("/exit", "leave"),
];

/// Line-editor helper: grey inline hints and tab completion for slash commands.
struct Bar;
impl rustyline::completion::Completer for Bar {
    type Candidate = String;
    fn complete(&self, line: &str, pos: usize, _: &rustyline::Context<'_>) -> rustyline::Result<(usize, Vec<String>)> {
        let head = &line[..pos];
        if !head.starts_with('/') || head.contains(' ') {
            return Ok((pos, vec![]));
        }
        Ok((0, CMDS.iter().filter(|(c, _)| c.starts_with(head)).map(|(c, _)| format!("{c} ")).collect()))
    }
}
impl rustyline::hint::Hinter for Bar {
    type Hint = String;
    fn hint(&self, line: &str, pos: usize, _: &rustyline::Context<'_>) -> Option<String> {
        if pos < line.len() || !line.starts_with('/') || line.contains(' ') {
            return None;
        }
        CMDS.iter().find(|(c, _)| c.starts_with(line)).map(|(c, d)| format!("{}  {d}", &c[line.len()..]))
    }
}
impl rustyline::highlight::Highlighter for Bar {
    fn highlight_hint<'h>(&self, hint: &'h str) -> std::borrow::Cow<'h, str> {
        std::borrow::Cow::Owned(format!("\x1b[2m{hint}\x1b[0m"))
    }
}
impl rustyline::validate::Validator for Bar {}
impl rustyline::Helper for Bar {}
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
  espresso models [query]  browse OpenRouter models (ids, context, price)
  espresso update          update to the latest release

{}
  -m, --model <id>         barista model   (default anthropic/claude-sonnet-5.5)
                           openrouter/auto lets OpenRouter decide · a,b,c = fallbacks
  -j, --jev <id>           jev model       (default jev-latest, TypeSafe System One)
  -y, --yolo               skip jev's command vetting
      --no-tiles           plain output, no live panes

{}
  /logging  show terminal·jev·logs   /yolo     toggle vetting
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
        format!("{}   {}", ui::roast("  └─────┘"), ui::dim(&format!("{cwd} · {skills} skills"))),
    ]);
    let tip = |t: &str| format!("{} {}", ui::roast("›"), ui::dim(t));
    eprintln!("\n  {}   {}   {}   {}\n", ui::dim("try"), tip("fix the failing test"), tip("add a --json flag to export"), tip("/help"));
}

fn main() {
    // Ctrl-C while brewing stops the request; again (or when idle) leaves, terminal restored.
    let r = ctrlc::set_handler(|| {
        if BUSY.load(Ordering::Relaxed) && !ui::CANCEL.swap(true, Ordering::Relaxed) {
            return;
        }
        tiles::disable();
        eprintln!("\n{}", ui::dim("  see you next cup."));
        std::process::exit(130);
    });
    if let Err(e) = r {
        tiles::log(&format!("ctrl-c handler not installed: {e}"));
    }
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
        Some("models") => return list_models(&cfg, &words[1..].join(" ")),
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
    let mut rl = match rustyline::Editor::<Bar, rustyline::history::DefaultHistory>::new() {
        Ok(r) => r,
        Err(e) => return ui::warn(&e.to_string()),
    };
    rl.set_helper(Some(Bar));
    let hist = config::home().join("history");
    let _ = rl.load_history(&hist);
    let color = std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let prompt = if color { "\x1b[38;5;130m☕ ›\x1b[0m " } else { "☕ › " };
    let more = if color { "\x1b[38;5;94m  …\x1b[0m " } else { "  … " };
    let mut pending: Vec<String> = Vec::new();
    loop {
        tiles::enable(); // re-fits after resizes
        if pending.is_empty() {
            tiles::hint(&hint(&s.cfg));
        }
        tiles::input_begin();
        let read = rl.readline(if pending.is_empty() { prompt } else { more });
        tiles::input_end();
        let line = match read {
            Ok(l) => l,
            Err(rustyline::error::ReadlineError::Interrupted) => {
                pending.clear(); // ctrl-c drops a half-written message
                continue;
            }
            Err(_) => break,
        };
        // a trailing `\` holds the line and keeps going; the message is sent on a line without one
        if let Some(part) = line.strip_suffix('\\') {
            pending.push(part.to_string());
            tiles::hint(&format!("{} line{} so far · finish without \\ to send", pending.len(), if pending.len() == 1 { "" } else { "s" }));
            continue;
        }
        pending.push(line);
        let joined = std::mem::take(&mut pending).join("\n");
        let line = joined.trim();
        if line.is_empty() {
            continue;
        }
        if !tiles::on() && std::io::stderr().is_terminal() {
            eprint!("\x1b[1A\x1b[2K"); // replace the raw prompt line with the styled one
        }
        if !line.starts_with('/') {
            ui::user_msg(line);
        }
        let _ = rl.add_history_entry(line);
        let _ = std::fs::create_dir_all(config::home());
        let _ = rl.save_history(&hist);
        let (cmd, arg) = line.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((line, ""));
        match cmd {
            "/exit" | "/quit" | "/q" => break,
            "/help" => {
                eprintln!();
                for (c, d) in CMDS {
                    eprintln!("  {} {}", ui::crema(&format!("{c:<10}")), ui::dim(d));
                }
                eprintln!("  {} {}", ui::crema(&format!("{:<10}", "line \\")), ui::dim("keep typing on the next line"));
                eprintln!("  {} {}\n", ui::crema(&format!("{:<10}", "ctrl-c")), ui::dim("stop the current request (twice to leave)"));
            }
            "/clear" => {
                s.clear();
                tiles::clear();
                ui::note("fresh cup.");
            }
            "/logging" | "/logs" => {
                if !tiles::on() {
                    ui::note("no room for panes here — the log is at ~/.espresso/espresso.log");
                } else {
                    let v = tiles::toggle_panes();
                    ui::note(if v { "panes in: terminal · jev · logs  (/logging again to hide)" } else { "panes out." });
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
            _ => {
                BUSY.store(true, Ordering::Relaxed);
                ui::keys_begin();
                tiles::busy(true);
                s.run(line);
                tiles::busy(false);
                ui::keys_end();
                BUSY.store(false, Ordering::Relaxed);
            }
        }
    }
    tiles::disable();
}

fn hint(cfg: &Config) -> String {
    let short = |m: &str| m.rsplit('/').next().unwrap_or(m).to_string();
    let cwd = std::env::current_dir().ok();
    let dir = cwd.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    // walk up to the repo root for .git/HEAD
    let branch = cwd
        .iter()
        .flat_map(|p| p.ancestors())
        .find_map(|p| std::fs::read_to_string(p.join(".git/HEAD")).ok())
        .map(|h| h.trim().strip_prefix("ref: refs/heads/").unwrap_or(&h.trim()[..h.trim().len().min(7)]).to_string());
    format!(
        "{dir}{} · barista {} · jev {}{} · \\⏎ new line · /help",
        branch.map(|b| format!(" ⎇ {b}")).unwrap_or_default(),
        short(&cfg.model),
        short(&cfg.jev_model),
        if cfg.yolo { " · yolo" } else { "" }
    )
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
    eprintln!("\n  {}  {}\n", ui::bold("espresso setup"), ui::dim("enter keeps the [current] value"));
    fn set(v: &mut serde_json::Value, k: &str, val: String) {
        if !val.is_empty() {
            v[k] = val.into();
        }
    }
    eprintln!("  {} {}", ui::badge("1"), ui::roast("barista — the LLM that does the work (OpenRouter · openrouter.ai/keys)"));
    set(&mut v, "api_key", ask("OpenRouter key:", &cur.api_key, true));
    set(&mut v, "model", pick_model(&cur, &cur.model, BARISTA_PICKS));
    eprintln!("\n  {} {}", ui::badge("2"), ui::roast("jev — TypeSafe's System One decision model: routes context, vets commands, judges, learns"));
    eprintln!("    {} {} {}", ui::green("1"), ui::crema("TypeSafe directly"), ui::dim("key from console.typesafe.ai (default)"));
    eprintln!("    {} {} {}", ui::roast("2"), ui::crema("through OpenRouter"), ui::dim("reuses the key above"));
    let via_or = cur.jev_base_url.trim_end_matches('/') == config::OPENROUTER;
    let pick = ask("jev via:", if via_or { "2" } else { "1" }, false);
    let via_or = if pick.is_empty() { via_or } else { pick == "2" };
    if via_or {
        v["jev_base_url"] = config::OPENROUTER.into();
        v["jev_api_key"] = "".into();
        let m = ask("jev model:", if cur.jev_model.starts_with("~typesafe/") || cur.jev_model.starts_with("typesafe/") { &cur.jev_model } else { "~typesafe/jev-latest" }, false);
        v["jev_model"] = if m.is_empty() { if cur.jev_model.contains("typesafe/") { cur.jev_model.clone() } else { "~typesafe/jev-latest".into() } } else { m }.into();
    } else {
        v["jev_base_url"] = config::TYPESAFE.into();
        set(&mut v, "jev_api_key", ask("TypeSafe key:", &cur.jev_api_key, true));
        let m = ask("jev model (jev-latest, or pin e.g. jev-1.14.0):", if cur.jev_model.contains("typesafe/") { "jev-latest" } else { &cur.jev_model }, false);
        v["jev_model"] = if m.is_empty() { if cur.jev_model.contains("typesafe/") { "jev-latest".into() } else { cur.jev_model.clone() } } else { m }.into();
        if v["jev_api_key"].as_str().unwrap_or("").is_empty() && std::env::var("TYPESAFE_API_KEY").is_err() {
            ui::warn("no TypeSafe key yet — jev will be skipped until you add one (espresso setup)");
        }
    }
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
    eprintln!("\n  {} saved {}", ui::green("✓"), path.display());
    eprintln!("  {} run {} to check the keys, {} to open the bar\n", ui::green("✓"), ui::bold("espresso doctor"), ui::bold("espresso"));
}

const BARISTA_PICKS: &[(&str, &str)] = &[
    ("anthropic/claude-sonnet-5.5", "strong all-round coder (default)"),
    ("typesafe/jev-router", "decision model: Jev picks the model + effort per request"),
    ("openrouter/auto", "OpenRouter's auto router picks per request"),
    ("anthropic/claude-opus-5.5", "strongest, pricier"),
    ("openai/gpt-5.5", "OpenAI flagship"),
    ("moonshotai/kimi-k3", "open-weights, cheap"),
    ("deepseek/deepseek-v4-pro", "open-weights, cheap"),
];

/// Number from the menu, a model id (checked against OpenRouter), "a,b" fallbacks, or enter to keep.
fn pick_model(cfg: &Config, current: &str, picks: &[(&str, &str)]) -> String {
    for (i, (id, why)) in picks.iter().enumerate() {
        let mark = if *id == current { ui::green("●") } else { ui::dim("○") };
        eprintln!("    {mark} {} {:<30} {}", ui::roast(&format!("{}", i + 1)), ui::crema(id), ui::dim(why));
    }
    let catalog: Vec<String> = llm::models(cfg).unwrap_or_default().iter().filter_map(|m| m["id"].as_str().map(String::from)).collect();
    loop {
        let a = ask("model (number, id, a,b fallbacks, or enter to keep):", current, false);
        if a.is_empty() {
            return a;
        }
        if let Ok(n) = a.parse::<usize>() {
            if let Some((id, _)) = picks.get(n.wrapping_sub(1)) {
                return id.to_string();
            }
            continue;
        }
        let unknown: Vec<&str> = a.split(',').map(str::trim).filter(|m| !catalog.is_empty() && !catalog.iter().any(|c| c == m)).collect();
        if unknown.is_empty() {
            return a;
        }
        let q = unknown[0].to_lowercase();
        let near: Vec<&String> = catalog.iter().filter(|c| c.contains(&q) || q.split('/').next_back().is_some_and(|t| c.contains(t))).take(6).collect();
        ui::warn(&format!("{} isn't an OpenRouter model id", unknown[0]));
        if !near.is_empty() {
            eprintln!("    {} {}", ui::dim("did you mean:"), near.iter().map(|s| ui::crema(s)).collect::<Vec<_>>().join("  "));
        }
    }
}

fn list_models(cfg: &Config, query: &str) {
    let all = match llm::models(cfg) {
        Ok(m) => m,
        Err(e) => return ui::warn(&e),
    };
    let q = query.to_lowercase();
    let per_m = |v: &serde_json::Value| v.as_str().and_then(|s| s.parse::<f64>().ok()).map(|p| format!("${:.2}", p * 1e6)).unwrap_or("-".into());
    let mut n = 0;
    for m in all.iter().filter(|m| q.split_whitespace().all(|w| m["id"].as_str().unwrap_or("").to_lowercase().contains(w))) {
        eprintln!(
            "  {:<48} {:>8} ctx  {:>8} in  {:>8} out",
            ui::crema(m["id"].as_str().unwrap_or("")),
            m["context_length"].as_u64().map(|c| format!("{}k", c / 1000)).unwrap_or_default(),
            per_m(&m["pricing"]["prompt"]),
            per_m(&m["pricing"]["completion"])
        );
        n += 1;
    }
    eprintln!("{}", ui::dim(&format!("{n} models · prices per 1M tokens · use any id with -m, /model, or espresso setup")));
}

fn doctor(cfg: &Config) {
    let ok = |b: bool, s: &str| eprintln!("  {} {s}", if b { ui::green("✓") } else { ui::red("✗") });
    ok(!cfg.api_key.is_empty(), "barista key");
    ok(!llm::jev_key(cfg).is_empty(), "jev key");
    if !cfg.api_key.is_empty() {
        let r = llm::chat(cfg, &[serde_json::json!({"role":"user","content":"Reply with: ok"})], None);
        ok(r.is_ok(), &format!("barista {} {}", cfg.model, r.err().unwrap_or_default()));
    }
    {
        let t = std::time::Instant::now();
        let r = llm::systemone(cfg, &serde_json::json!("espresso is a coffee drink."), &serde_json::json!({"q":{"type":"noul","instructions":"`state` is about coffee."}}));
        match r {
            Ok(a) => ok(true, &format!("jev {} via {} · noul {} in {}", cfg.jev_model, cfg.jev_base_url, a["q"]["noul"], ui::secs(t.elapsed()))),
            Err(e) => ok(false, &format!("jev {} via {} {e}", cfg.jev_model, cfg.jev_base_url)),
        }
    }
    let chrome = std::env::var("ESPRESSO_CHROME").ok().map(Into::into).or_else(|| headless_chrome::browser::default_executable().ok());
    match chrome {
        Some(p) => ok(true, &format!("browser {}", p.display())),
        None => eprintln!("  {} browser: none installed — espresso fetches Chromium on first use", ui::crema("~")),
    }
    ok(true, &format!("home {}", config::home().display()));
    ok(true, &format!("{} skills · {} super skills · {} memories", config::library("skills").len(), config::library("super-skills").len(), config::memory().len()));
}

fn update() {
    let exe = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.display().to_string())).unwrap_or_default();
    eprintln!("{} refilling espresso…", ui::roast("☕"));
    let script = format!(
        "(curl -fsSL https://raw.githubusercontent.com/{REPO}/main/install.sh 2>/dev/null || curl -fsSL https://git.snarkitecht.coffee/{REPO}/raw/branch/main/install.sh) | ESPRESSO_INSTALL_DIR='{exe}' sh"
    );
    match std::process::Command::new("sh").arg("-c").arg(script).status() {
        Ok(s) if s.success() => {}
        _ => {
            ui::warn("update failed");
            std::process::exit(1);
        }
    }
}
