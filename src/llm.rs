use crate::config::Config;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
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

/// Token and cost totals for the current request (reset by the agent per request).
pub static TOK_IN: AtomicU64 = AtomicU64::new(0);
pub static TOK_OUT: AtomicU64 = AtomicU64::new(0);
static COST_MICRO: AtomicU64 = AtomicU64::new(0); // USD × 1e6
pub fn reset_usage() {
    for a in [&TOK_IN, &TOK_OUT, &COST_MICRO] {
        a.store(0, Ordering::Relaxed);
    }
}
pub fn cost() -> f64 {
    COST_MICRO.load(Ordering::Relaxed) as f64 / 1e6
}
fn add_usage(u: &Value) {
    TOK_IN.fetch_add(u["prompt_tokens"].as_u64().or(u["input_tokens"].as_u64()).unwrap_or(0), Ordering::Relaxed);
    TOK_OUT.fetch_add(u["completion_tokens"].as_u64().or(u["output_tokens"].as_u64()).unwrap_or(0), Ordering::Relaxed);
    COST_MICRO.fetch_add((u["cost"].as_f64().unwrap_or(0.0) * 1e6) as u64, Ordering::Relaxed);
}

/// One OpenAI-compatible chat completion. Returns the assistant message object.
pub fn chat(cfg: &Config, messages: &[Value], tools: Option<&Value>) -> Result<Value, String> {
    chat_stream(cfg, messages, tools, None)
}

/// Same, but streams: `on_text` gets content deltas as they arrive.
pub fn chat_stream(cfg: &Config, messages: &[Value], tools: Option<&Value>, mut on_text: Option<&mut dyn FnMut(&str)>) -> Result<Value, String> {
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
    body["usage"] = json!({"include": true}); // OpenRouter: report tokens + cost
    if on_text.is_some() {
        body["stream"] = json!(true);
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
            Ok(r) if on_text.is_some() && r.content_type() == "text/event-stream" => {
                return read_stream(r, model, on_text.as_mut().unwrap());
            }
            Ok(r) => {
                let v: Value = r.into_json().map_err(|e| e.to_string())?;
                if let Some(e) = v.get("error") {
                    return Err(format!("{model}: {e}"));
                }
                add_usage(&v["usage"]);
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
                if let (Some(f), Some(t)) = (on_text.as_mut(), msg["content"].as_str()) {
                    f(t); // server ignored stream: deliver it all at once
                }
                return Ok(out);
            }
            // retry rate limits and server errors; everything else is final
            Err(ureq::Error::Status(code, r)) if code == 429 || code >= 500 => {
                last = format!("{model}: HTTP {code} {}", r.into_string().unwrap_or_default());
            }
            Err(ureq::Error::Status(code, r)) => return Err(friendly(model, code, &r.into_string().unwrap_or_default())),
            Err(e) => last = format!("{model}: {e}"),
        }
    }
    Err(last)
}

/// API errors in words: what went wrong and what to do about it.
fn friendly(model: &str, code: u16, body: &str) -> String {
    let msg = serde_json::from_str::<Value>(body).ok().and_then(|v| v["error"]["message"].as_str().map(String::from)).unwrap_or_else(|| body.chars().take(200).collect());
    match code {
        401 | 403 => format!("the key was refused ({msg}) — run `espresso setup` to fix it"),
        402 => format!("out of credits on that key ({msg}) — top up at openrouter.ai/settings/credits"),
        404 | 400 if msg.to_lowercase().contains("model") => format!("{model} isn't available ({msg}) — try `espresso models {}`", model.split('/').next_back().unwrap_or(model)),
        _ => format!("{model}: HTTP {code} {msg}"),
    }
}

/// Reads an SSE chat stream: text deltas go to `on_text`, tool-call fragments are stitched by index.
fn read_stream(r: ureq::Response, model: &str, on_text: &mut dyn FnMut(&str)) -> Result<Value, String> {
    use std::io::BufRead;
    let mut text = String::new();
    let mut calls: Vec<Value> = Vec::new();
    for line in std::io::BufReader::new(r.into_reader()).lines() {
        let line = line.map_err(|e| format!("{model}: stream broke: {e}"))?;
        let Some(data) = line.strip_prefix("data: ") else { continue }; // ": comments" keep-alives
        if data.trim() == "[DONE]" {
            break;
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
        if let Some(e) = v.get("error") {
            return Err(format!("{model}: {e}"));
        }
        if v["usage"].is_object() {
            add_usage(&v["usage"]);
        }
        let d = &v["choices"][0]["delta"];
        if let Some(t) = d["content"].as_str().filter(|t| !t.is_empty()) {
            text.push_str(t);
            on_text(t);
        }
        for tc in d["tool_calls"].as_array().into_iter().flatten() {
            let i = tc["index"].as_u64().unwrap_or(0) as usize;
            while calls.len() <= i {
                calls.push(json!({"id":"","type":"function","function":{"name":"","arguments":""}}));
            }
            let c = &mut calls[i];
            if let Some(id) = tc["id"].as_str() {
                c["id"] = json!(id);
            }
            for k in ["name", "arguments"] {
                if let Some(p) = tc["function"][k].as_str() {
                    let cur = c["function"][k].as_str().unwrap_or("").to_string();
                    c["function"][k] = json!(cur + p);
                }
            }
        }
    }
    let mut out = json!({"role":"assistant","content": if text.is_empty() { Value::Null } else { json!(text) }});
    if !calls.is_empty() {
        out["tool_calls"] = json!(calls);
    }
    Ok(out)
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

    #[test]
    fn errors_say_what_to_do() {
        assert!(super::friendly("m", 401, r#"{"error":{"message":"No auth"}}"#).contains("espresso setup"));
        assert!(super::friendly("m", 402, "x").contains("credits"));
        assert!(super::friendly("a/bad", 400, r#"{"error":{"message":"bad model id"}}"#).contains("espresso models bad"));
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
                TOK_IN.fetch_add(v["usage"]["input_tokens"].as_u64().unwrap_or(0), Ordering::Relaxed);
                crate::tiles::log(&format!("jev ← {n} answers in {}ms ({} in tok)", t.elapsed().as_millis(), v["usage"]["input_tokens"]));
                return v.get("answers").filter(|a| a.is_object()).cloned().ok_or_else(|| format!("jev: no answers in {v}"));
            }
            Err(ureq::Error::Status(code, r)) if code == 429 || code >= 500 => last = format!("jev: HTTP {code} {}", r.into_string().unwrap_or_default()),
            Err(ureq::Error::Status(code, r)) => return Err(format!("jev: {}", friendly(&cfg.jev_model, code, &r.into_string().unwrap_or_default()))),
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
