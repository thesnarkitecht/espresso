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

#[derive(Clone, Copy)]
pub enum Who {
    Barista,
    Jev,
}

/// (model, key, base url) for the caller; Jev falls back to the barista's key/endpoint.
fn route(cfg: &Config, who: Who) -> (&str, &str, &str) {
    match who {
        Who::Barista => (&cfg.model, &cfg.api_key, &cfg.base_url),
        Who::Jev => (
            &cfg.jev_model,
            if cfg.jev_api_key.is_empty() { &cfg.api_key } else { &cfg.jev_api_key },
            if cfg.jev_base_url.is_empty() { &cfg.base_url } else { &cfg.jev_base_url },
        ),
    }
}

/// One OpenAI-compatible chat completion. Returns the assistant message object.
pub fn chat(cfg: &Config, who: Who, messages: &[Value], tools: Option<&Value>) -> Result<Value, String> {
    let (model, key, base) = route(cfg, who);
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
pub fn json(cfg: &Config, who: Who, system: &str, user: &str) -> Result<Value, String> {
    let msgs = [json!({"role":"system","content":system}), json!({"role":"user","content":user})];
    let m = chat(cfg, who, &msgs, None)?;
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
