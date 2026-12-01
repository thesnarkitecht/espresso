use serde_json::{json, Value};
use std::{env, fs, path::PathBuf};

pub struct Config {
    pub api_key: String,
    pub base_url: String,
    /// The main model ("barista") that does the work.
    pub model: String,
    /// Jev: TypeSafe's System One decision model (typed questions in, probabilities out).
    pub jev_model: String,
    /// TypeSafe key (or empty to reuse the barista's key when Jev goes through OpenRouter).
    pub jev_api_key: String,
    /// https://api.typesafe.ai/v1 (direct) or https://openrouter.ai/api/v1 (model ~typesafe/jev-latest).
    pub jev_base_url: String,
    pub yolo: bool,
}

pub const TYPESAFE: &str = "https://api.typesafe.ai/v1";
pub const OPENROUTER: &str = "https://openrouter.ai/api/v1";

pub fn home() -> PathBuf {
    match env::var("ESPRESSO_HOME") {
        Ok(h) => PathBuf::from(h),
        Err(_) => PathBuf::from(env::var("HOME").unwrap_or_else(|_| ".".into())).join(".espresso"),
    }
}

pub fn file() -> PathBuf {
    home().join("config.json")
}

impl Config {
    pub fn load() -> Config {
        let v: Value = fs::read_to_string(file())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(json!({}));
        let get = |key: &str, var: &str, default: &str| {
            env::var(var)
                .ok()
                .or_else(|| v[key].as_str().map(String::from))
                .unwrap_or_else(|| default.into())
        };
        Config {
            api_key: get("api_key", "OPENROUTER_API_KEY", ""),
            base_url: get("base_url", "ESPRESSO_BASE_URL", OPENROUTER),
            model: get("model", "ESPRESSO_MODEL", "anthropic/claude-sonnet-5.5"),
            jev_model: get("jev_model", "ESPRESSO_JEV_MODEL", "jev-latest"),
            jev_api_key: get("jev_api_key", "TYPESAFE_API_KEY", ""),
            jev_base_url: get("jev_base_url", "ESPRESSO_JEV_BASE_URL", TYPESAFE),
            yolo: v["yolo"].as_bool().unwrap_or(false),
        }
    }
}

/// A skill (or super skill): a folder holding SKILL.md plus any supporting files.
#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub description: String,
    pub body: String,
    pub dir: PathBuf,
}

/// `description:` from frontmatter, else the first non-empty line.
fn describe(body: &str) -> String {
    if let Some(d) = body.lines().take_while(|_| body.starts_with("---")).find_map(|l| l.strip_prefix("description:")) {
        return d.trim().trim_matches('"').to_string();
    }
    let mut lines = body.lines();
    if body.starts_with("---") {
        lines.next();
        for l in lines.by_ref() {
            if l.trim() == "---" {
                break;
            }
        }
    }
    lines.map(|l| l.trim().trim_start_matches('#').trim()).find(|l| !l.is_empty()).unwrap_or("").to_string()
}

/// Default skills baked into the binary; anything in ~/.espresso or ./.espresso with the same name overrides them.
const BUNDLED: &[(&str, &str, &str)] = &[
    ("skills", "browser-automation", include_str!("../skills/browser-automation/SKILL.md")),
    ("skills", "code-review", include_str!("../skills/code-review/SKILL.md")),
    ("skills", "debugging", include_str!("../skills/debugging/SKILL.md")),
    ("skills", "git-commit", include_str!("../skills/git-commit/SKILL.md")),
    ("skills", "onboarding", include_str!("../skills/onboarding/SKILL.md")),
    ("skills", "refactor", include_str!("../skills/refactor/SKILL.md")),
    ("skills", "testing", include_str!("../skills/testing/SKILL.md")),
    ("skills", "web-research", include_str!("../skills/web-research/SKILL.md")),
    ("super-skills", "deep-research", include_str!("../super-skills/deep-research/SKILL.md")),
    ("super-skills", "fix-it", include_str!("../super-skills/fix-it/SKILL.md")),
    ("super-skills", "ship-it", include_str!("../super-skills/ship-it/SKILL.md")),
];

/// Bundled defaults, then `<root>/<dir>/<name>/SKILL.md` from ~/.espresso, then ./.espresso. Later wins.
pub fn library(dir: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = BUNDLED
        .iter()
        .filter(|(d, _, _)| *d == dir)
        .map(|(_, n, b)| Entry { name: n.to_string(), description: describe(b), body: b.to_string(), dir: PathBuf::new() })
        .collect();
    for root in [home(), PathBuf::from(".espresso")] {
        let Ok(rd) = fs::read_dir(root.join(dir)) else { continue };
        let mut dirs: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for d in dirs {
            let Ok(body) = fs::read_to_string(d.join("SKILL.md")) else { continue };
            let name = d.file_name().unwrap().to_string_lossy().to_string();
            out.retain(|e| e.name != name);
            out.push(Entry { name, description: describe(&body), body, dir: d });
        }
    }
    out
}

/// Supporting files inside a skill folder (besides SKILL.md), for the model to read on demand.
pub fn skill_files(e: &Entry) -> Vec<String> {
    let mut v = Vec::new();
    if e.dir.as_os_str().is_empty() {
        return vec![]; // bundled
    }
    let mut stack = vec![e.dir.clone()];
    while let Some(d) = stack.pop() {
        for f in fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = f.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.file_name().is_some_and(|n| n != "SKILL.md") {
                v.push(p.display().to_string());
            }
        }
    }
    v.sort();
    v
}

/// Writes a skill folder. Name is sanitized to kebab-case.
pub fn save_skill(name: &str, body: &str) -> std::io::Result<(String, bool)> {
    let name: String = name.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    if name.is_empty() {
        return Err(std::io::Error::other("empty skill name"));
    }
    let d = home().join("skills").join(&name);
    let existed = d.join("SKILL.md").exists();
    fs::create_dir_all(&d)?;
    fs::write(d.join("SKILL.md"), body)?;
    Ok((name, existed))
}

/// Memory: one fact per `- ` line in ~/.espresso/memory.md.
pub fn memory() -> Vec<String> {
    fs::read_to_string(home().join("memory.md"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("- ").map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn remember(note: &str) -> std::io::Result<()> {
    use std::io::Write;
    fs::create_dir_all(home())?;
    let mut f = fs::OpenOptions::new().create(true).append(true).open(home().join("memory.md"))?;
    writeln!(f, "- {}", note.replace('\n', " "))
}

/// The style card: house voice/persona for the barista.
pub fn style_card() -> String {
    fs::read_to_string(".espresso/style.md")
        .or_else(|_| fs::read_to_string(home().join("style.md")))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn describes_frontmatter_and_plain() {
        assert_eq!(super::describe("---\nname: x\ndescription: Do the thing\n---\nbody"), "Do the thing");
        assert_eq!(super::describe("---\nname: x\n---\n\n# Deploy to fly\nsteps"), "Deploy to fly");
        assert_eq!(super::describe("\n# Title\n"), "Title");
    }
}
