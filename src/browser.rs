//! The built-in headless browser. Talks CDP straight to Chrome — no external CLI.
//! The barista says what to click ("the sign-in button"); Jev picks which element that is.
//! Uses system Chrome/Chromium if present, otherwise fetches one into ~/.espresso/browser on first use.
use headless_chrome::{protocol::cdp::Page::CaptureScreenshotFormatOption, Browser, FetcherOptions, LaunchOptions, Tab};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

static SESSION: Mutex<Option<(Browser, Arc<Tab>)>> = Mutex::new(None);

fn is_root() -> bool {
    std::process::Command::new("id").arg("-u").output().map(|o| o.stdout.starts_with(b"0")).unwrap_or(false)
}

fn launch() -> Result<(Browser, Arc<Tab>), String> {
    let path = std::env::var("ESPRESSO_CHROME").ok().map(Into::into).or_else(|| headless_chrome::browser::default_executable().ok());
    if path.is_none() {
        crate::ui::note("no Chrome found — fetching a headless Chromium (one-time)…");
    }
    let opts = LaunchOptions::default_builder()
        .headless(true)
        .sandbox(!is_root()) // Chrome refuses to sandbox as root
        .path(path)
        .idle_browser_timeout(Duration::from_secs(1800))
        .window_size(Some((1280, 900)))
        .fetcher_options(FetcherOptions::default().with_install_dir(Some(crate::config::home().join("browser"))))
        .build()
        .map_err(|e| e.to_string())?;
    let b = Browser::new(opts).map_err(|e| format!("browser launch failed: {e}"))?;
    let t = b.new_tab().map_err(|e| e.to_string())?;
    Ok((b, t))
}

fn tab() -> Result<Arc<Tab>, String> {
    let mut s = SESSION.lock().unwrap();
    if s.is_none() {
        *s = Some(launch()?);
    }
    Ok(s.as_ref().unwrap().1.clone())
}

/// Tags interactive elements with refs and returns a compact page view for the model.
const SNAPSHOT_JS: &str = r#"(() => {
  const sel = 'a[href],button,input,textarea,select,[role=button],[role=link],[role=tab],[role=checkbox],[contenteditable=true]';
  const out = []; let n = 0;
  document.querySelectorAll('[data-esp]').forEach(e => e.removeAttribute('data-esp'));
  for (const e of document.querySelectorAll(sel)) {
    const r = e.getBoundingClientRect();
    if (!r.width || !r.height || getComputedStyle(e).visibility === 'hidden') continue;
    e.setAttribute('data-esp', ++n);
    const label = (e.innerText || e.value || e.placeholder || e.getAttribute('aria-label') || e.title || e.name || '').trim().replace(/\s+/g,' ').slice(0,80);
    const type = e.type ? `[${e.type}]` : '';
    out.push(`[${n}] ${e.tagName.toLowerCase()}${type} ${label}${e.href ? ' -> ' + e.href : ''}`);
    if (n >= 150) break;
  }
  const text = document.body ? document.body.innerText.replace(/\n{3,}/g,'\n\n').slice(0, 6000) : '';
  return `title: ${document.title}\nurl: ${location.href}\n\n## elements\n${out.join('\n')}\n\n## text\n${text}`;
})()"#;

/// Re-tags interactive elements and returns them as JSON for Jev to choose from.
const ELEMENTS_JS: &str = r#"(() => {
  const sel = 'a[href],button,input,textarea,select,[role=button],[role=link],[role=tab],[role=checkbox],[contenteditable=true]';
  const els = []; let n = 0;
  document.querySelectorAll('[data-esp]').forEach(e => e.removeAttribute('data-esp'));
  for (const e of document.querySelectorAll(sel)) {
    const r = e.getBoundingClientRect();
    if (!r.width || !r.height || getComputedStyle(e).visibility === 'hidden') continue;
    e.setAttribute('data-esp', ++n);
    const label = (e.innerText || e.value || e.placeholder || e.getAttribute('aria-label') || e.title || e.name || '').trim().replace(/\s+/g,' ').slice(0,80);
    els.push([String(n), `${e.tagName.toLowerCase()}${e.type ? '[' + e.type + ']' : ''} ${label}`.trim()]);
    if (n >= 150) break;
  }
  return JSON.stringify({title: document.title, els});
})()"#;

/// Jev's element picker: (target description, page title, [(ref, description)]) → ref.
pub type Resolve<'a> = &'a dyn Fn(&str, &str, &[(String, String)]) -> Result<String, String>;

/// The element selector for an action: an explicit `ref`, or a `target` Jev resolves.
fn element(t: &Tab, a: &Value, resolve: Resolve) -> Result<String, String> {
    if !a["ref"].is_null() {
        return Ok(by_ref(&a["ref"]));
    }
    let target = a["target"].as_str().ok_or("click/type need a `target` description or a `ref`")?;
    let v: Value = serde_json::from_str(&eval(t, ELEMENTS_JS)?).map_err(s)?;
    let els: Vec<(String, String)> = v["els"].as_array().into_iter().flatten().filter_map(|e| Some((e[0].as_str()?.to_string(), e[1].as_str()?.to_string()))).collect();
    let r = resolve(target, v["title"].as_str().unwrap_or(""), &els)?;
    Ok(by_ref(&json!(r)))
}

fn eval(t: &Tab, js: &str) -> Result<String, String> {
    let r = t.evaluate(js, true).map_err(|e| e.to_string())?;
    Ok(match r.value {
        Some(Value::String(s)) => s,
        Some(v) => v.to_string(),
        None => "undefined".into(),
    })
}

fn by_ref(r: &Value) -> String {
    let id = r.as_u64().map(|n| n.to_string()).or_else(|| r.as_str().map(|s| s.trim_start_matches('@').to_string())).unwrap_or_default();
    format!("[data-esp=\"{id}\"]")
}

/// Execute one browser action. `a` is the tool-call args.
pub fn act(a: &Value, resolve: Resolve) -> Result<String, String> {
    let action = a["action"].as_str().unwrap_or("snapshot");
    if action == "close" {
        *SESSION.lock().unwrap() = None;
        return Ok("closed".into());
    }
    let t = tab()?;
    match action {
        "open" => {
            let mut url = a["url"].as_str().ok_or("open needs url")?.to_string();
            if !url.contains("://") && !["data:", "about:", "file:", "javascript:"].iter().any(|p| url.starts_with(p)) {
                url = format!("https://{url}");
            }
            t.navigate_to(&url).map_err(s)?;
            t.wait_until_navigated().map_err(s)?;
        }
        "click" => {
            t.find_element(&element(&t, a, resolve)?).map_err(s)?.click().map_err(s)?;
            std::thread::sleep(Duration::from_millis(800));
        }
        "type" => {
            let el = t.find_element(&element(&t, a, resolve)?).map_err(s)?;
            el.click().map_err(s)?;
            // clear existing value first so "type" means "set"
            let _ = el.call_js_fn("function(){ if ('value' in this) this.value=''; }", vec![], false);
            el.type_into(a["text"].as_str().unwrap_or("")).map_err(s)?;
            if a["submit"].as_bool().unwrap_or(false) {
                t.press_key("Enter").map_err(s)?;
                std::thread::sleep(Duration::from_millis(1500));
            }
        }
        "key" => {
            t.press_key(a["key"].as_str().unwrap_or("Enter")).map_err(s)?;
            std::thread::sleep(Duration::from_millis(800));
        }
        "scroll" => {
            eval(&t, "window.scrollBy(0, window.innerHeight * 0.9)")?;
        }
        "back" => {
            eval(&t, "history.back()")?;
            std::thread::sleep(Duration::from_millis(1200));
        }
        "eval" => return eval(&t, a["js"].as_str().unwrap_or("")),
        "screenshot" => {
            let png = t.capture_screenshot(CaptureScreenshotFormatOption::Png, None, None, true).map_err(s)?;
            let path = a["path"].as_str().unwrap_or("screenshot.png");
            std::fs::write(path, png).map_err(|x| x.to_string())?;
            return Ok(format!("saved {path}"));
        }
        "snapshot" => {}
        other => return Err(format!("unknown action {other}")),
    }
    eval(&t, SNAPSHOT_JS)
}

fn s<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[cfg(test)]
mod tests {
    /// Runs only where a Chrome is available: ESPRESSO_CHROME=/path cargo test
    #[test]
    fn opens_types_and_clicks() {
        if std::env::var_os("ESPRESSO_CHROME").is_none() {
            return;
        }
        let page = "data:text/html,<input id=q placeholder=search><button onclick=\"document.title='got '+q.value\">go</button>";
        // stand-in for Jev: pick the element whose description contains the target's first word
        let pick = |target: &str, _: &str, els: &[(String, String)]| -> Result<String, String> {
            let w = target.split_whitespace().next().unwrap_or("");
            els.iter().find(|(_, d)| d.contains(w)).map(|(r, _)| r.clone()).ok_or("none".into())
        };
        let snap = super::act(&serde_json::json!({"action":"open","url":page}), &pick).unwrap();
        assert!(snap.contains("[1] input[text] search"), "{snap}");
        super::act(&serde_json::json!({"action":"type","target":"search box","text":"crema"}), &pick).unwrap();
        let after = super::act(&serde_json::json!({"action":"click","target":"go button"}), &pick).unwrap();
        assert!(after.contains("title: got crema"), "{after}");
        super::act(&serde_json::json!({"action":"close"}), &pick).unwrap();
    }
}
