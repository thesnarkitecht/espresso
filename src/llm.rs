use crate::config::Config;
use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::Duration;

fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(600))
            .try_proxy_from_env(true)
            .build()
    })
}

/// One OpenAI-compatible chat completion. Returns the assistant message object.
pub fn chat(cfg: &Config, messages: &[Value], tools: Option<&Value>) -> Result<Value, String> {
    let (model, key, base) = (cfg.model.as_str(), cfg.api_key.as_str(), cfg.base_url.as_str());
    if key.is_empty() {
        return Err("no API key — run `espresso setup`".into());
    }
    // "a,b,c" = OpenRouter fallback chain; "openrouter/auto" lets OpenRouter decide per request
    let chain: Vec<&str> = model.split(',').map(str::trim).filter(|m| !m.is_empty()).collect();
    let mut body = json!({ "model": chain.first().copied().unwrap_or(model), "messages": messages });
    if chain.len() > 1 {
        body["models"] = json!(chain);
    }
    if let Some(t) = tools {
        body["tools"] = t.clone();
    }
    let url = format!("{}/chat/completions", base.trim_end_matches('/'));
    crate::tiles::log(&format!("→ {model} ({} msgs)", messages.len()));
    let mut last = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(2u64.pow(attempt)));
        }
        let res = agent()
            .post(&url)
            .set("Authorization", &format!("Bearer {key}"))
            .set("HTTP-Referer", "https://github.com/thesnarkitecht/espresso")
            .set("X-Title", "espresso")
            .send_json(&body);
        match res {
            Ok(r) => {
                let v: Value = r.into_json().map_err(|e| e.to_string())?;
                if let Some(e) = v.get("error") {
                    return Err(format!("{model}: {e}"));
                }
                if let Some(served) = v["model"].as_str().filter(|m| !chain.contains(m)) {
                    crate::tiles::log(&format!("← routed to {served}"));
                }
                let msg = &v["choices"][0]["message"];
                if msg.is_null() {
                    return Err(format!("{model}: empty response"));
                }
                // keep only what the API accepts back
                let mut out = json!({ "role": "assistant", "content": msg["content"].clone() });
                if msg["tool_calls"].as_array().is_some_and(|a| !a.is_empty()) {
                    out["tool_calls"] = msg["tool_calls"].clone();
                }
                return Ok(out);
            }
            // retry rate limits and server errors; everything else is final
            Err(ureq::Error::Status(code, r)) if code == 429 || code >= 500 => {
                last = format!("{model}: HTTP {code} {}", r.into_string().unwrap_or_default());
            }
            Err(ureq::Error::Status(code, r)) => {
                return Err(format!("{model}: HTTP {code} {}", r.into_string().unwrap_or_default()));
            }
            Err(e) => last = format!("{model}: {e}"),
        }
    }
    Err(last)
}

/// Ask a model for JSON; extracts the outermost {...} so chatty models still parse.
pub fn json(cfg: &Config, system: &str, user: &str) -> Result<Value, String> {
    let msgs = [json!({"role":"system","content":system}), json!({"role":"user","content":user})];
    let m = chat(cfg, &msgs, None)?;
    parse_json(m["content"].as_str().unwrap_or(""))
}

pub fn parse_json(s: &str) -> Result<Value, String> {
    let (a, b) = (s.find('{'), s.rfind('}'));
    match (a, b) {
        (Some(a), Some(b)) if b > a => serde_json::from_str(&s[a..=b]).map_err(|e| format!("bad JSON: {e}")),
        _ => Err(format!("no JSON in: {}", s.chars().take(200).collect::<String>())),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_wrapped_json() {
        let v = super::parse_json("sure!\n```json\n{\"safe\": true}\n```").unwrap();
        assert_eq!(v["safe"], true);
        assert!(super::parse_json("nope").is_err());
    }
}

/// Jev's key: its own, or the barista's when Jev is reached through the same endpoint (OpenRouter).
pub fn jev_key(cfg: &Config) -> &str {
    if cfg.jev_api_key.is_empty() && cfg.jev_base_url.trim_end_matches('/') == cfg.base_url.trim_end_matches('/') {
        &cfg.api_key
    } else {
        &cfg.jev_api_key
    }
}

/// System One: typed questions about `state` → answers keyed by question name.
pub fn systemone(cfg: &Config, state: &Value, questions: &Value) -> Result<Value, String> {
    let key = jev_key(cfg);
    if key.is_empty() {
        return Err("no TypeSafe key — run `espresso setup`".into());
    }
    let n = questions.as_object().map_or(0, |q| q.len());
    let url = format!("{}/systemone", cfg.jev_base_url.trim_end_matches('/'));
    let body = json!({"model": cfg.jev_model, "state": state, "questions": questions});
    let t = std::time::Instant::now();
    let mut last = String::new();
    for attempt in 0..2 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(800));
        }
        match agent().post(&url).timeout(Duration::from_secs(30)).set("Authorization", &format!("Bearer {key}")).send_json(&body) {
            Ok(r) => {
                let v: Value = r.into_json().map_err(|e| e.to_string())?;
                crate::tiles::log(&format!("jev ← {n} answers in {}ms ({} in tok)", t.elapsed().as_millis(), v["usage"]["input_tokens"]));
                return v.get("answers").filter(|a| a.is_object()).cloned().ok_or_else(|| format!("jev: no answers in {v}"));
            }
            Err(ureq::Error::Status(code, r)) if code == 429 || code >= 500 => last = format!("jev: HTTP {code} {}", r.into_string().unwrap_or_default()),
            Err(ureq::Error::Status(code, r)) => return Err(format!("jev: HTTP {code} {}", r.into_string().unwrap_or_default())),
            Err(e) => last = format!("jev: {e}"),
        }
    }
    Err(last)
}

/// OpenRouter's public model list: [{id, name, context_length, pricing{prompt, completion}}].
pub fn models(cfg: &Config) -> Result<Vec<Value>, String> {
    let url = format!("{}/models", cfg.base_url.trim_end_matches('/'));
    let v: Value = agent().get(&url).call().map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
    Ok(v["data"].as_array().cloned().unwrap_or_default())
}

/// Plain HTTP GET for the `fetch` tool.
pub fn get(url: &str) -> Result<String, String> {
    agent()
        .get(url)
        .set("User-Agent", "espresso")
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())
}
