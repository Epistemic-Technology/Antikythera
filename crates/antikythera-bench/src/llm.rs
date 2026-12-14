//! A language model as a player: one request per decision (stateless, so
//! a long game does not grow the context). A model id with a slash
//! (`anthropic/claude-sonnet-5.5`, `openai/gpt-6.2-sol`) is asked through
//! `OpenRouter`'s chat completions; any other id is asked through the
//! Anthropic Messages API.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

/// What one request cost.
#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub latency_ms: u64,
    /// What the request cost in USD, where the API reports it (`OpenRouter`).
    pub cost: f64,
}

/// A model's reply: the text it answered with, and its reasoning where
/// the API returns it apart from the answer.
#[derive(Clone, Debug, Default)]
pub struct Reply {
    pub text: String,
    pub thinking: String,
    pub usage: Usage,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Provider {
    Anthropic,
    OpenRouter,
}

pub struct Model {
    pub name: String,
    /// Reasoning effort (low, medium, high), or none: `output_config.effort`
    /// on the Messages API, `reasoning.effort` on `OpenRouter`.
    pub effort: Option<String>,
    pub max_tokens: u32,
    provider: Provider,
    /// Keeps one game's requests on one upstream provider, so its prompt
    /// cache stays warm (`OpenRouter`).
    session: String,
    /// The chat completions API's base URL: `OpenRouter`'s, or what
    /// `OPENROUTER_BASE_URL` names (any server that speaks the same API).
    base: String,
    client: reqwest::blocking::Client,
    key: String,
}

impl Model {
    pub fn new(name: &str, effort: Option<String>, max_tokens: u32) -> Result<Self> {
        let (provider, var) = if name.contains('/') {
            (Provider::OpenRouter, "OPENROUTER_API_KEY")
        } else {
            (Provider::Anthropic, "ANTHROPIC_API_KEY")
        };
        let key = std::env::var(var).with_context(|| format!("{var} is not set"))?;
        Self::with_key(name, effort, max_tokens, provider, key)
    }

    /// A model that is never asked: for rebuilding the prompts of a
    /// recorded game.
    pub fn offline(name: &str) -> Result<Self> {
        Self::with_key(name, None, 0, Provider::OpenRouter, String::new())
    }

    fn with_key(
        name: &str,
        effort: Option<String>,
        max_tokens: u32,
        provider: Provider,
        key: String,
    ) -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(600))
            .build()?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        Ok(Model {
            name: name.to_string(),
            effort,
            max_tokens,
            provider,
            base: std::env::var("OPENROUTER_BASE_URL")
                .unwrap_or_else(|_| "https://openrouter.ai/api/v1".to_string())
                .trim_end_matches('/')
                .to_string(),
            session: format!("aky-{}-{nanos}", std::process::id()),
            client,
            key,
        })
    }

    /// Send a conversation (alternating user/assistant texts, user first)
    /// with a cached system prompt; return the reply and its usage. Rate
    /// limits, timeouts, and server errors are retried with backoff.
    pub fn ask(&self, system: &str, turns: &[String]) -> Result<Reply> {
        let messages: Vec<serde_json::Value> = turns
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let role = if i % 2 == 0 { "user" } else { "assistant" };
                serde_json::json!({"role": role, "content": t})
            })
            .collect();
        let start = Instant::now();
        let mut reply = match self.provider {
            Provider::Anthropic => self.ask_anthropic(system, &messages)?,
            Provider::OpenRouter => self.ask_openrouter(system, messages)?,
        };
        reply.usage.latency_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(reply)
    }

    /// POST `body` and return the parsed response, retrying what may pass.
    fn post(
        &self,
        api: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        let body = serde_json::to_string(body)?;
        for attempt in 0..5u32 {
            let mut req = self
                .client
                .post(url)
                .header("content-type", "application/json");
            for (k, v) in headers {
                req = req.header(*k, *v);
            }
            let last = attempt == 4;
            let resp = match req.body(body.clone()).send() {
                Ok(r) => r,
                Err(e) if !last && (e.is_timeout() || e.is_connect()) => {
                    std::thread::sleep(Duration::from_secs(5 << attempt));
                    continue;
                }
                Err(e) => return Err(e).with_context(|| format!("calling {api}")),
            };
            let status = resp.status();
            let text = resp.text()?;
            if status.is_success() {
                return serde_json::from_str(&text)
                    .with_context(|| format!("parsing the {api} response"));
            }
            let retry = matches!(status.as_u16(), 408 | 429) || status.is_server_error();
            if !retry || last {
                bail!("{api} returned {status}: {text}");
            }
            std::thread::sleep(Duration::from_secs(5 << attempt));
        }
        unreachable!("the last attempt returns")
    }

    fn ask_anthropic(&self, system: &str, messages: &[serde_json::Value]) -> Result<Reply> {
        let mut body = serde_json::json!({
            "model": self.name,
            "max_tokens": self.max_tokens,
            "system": [{"type": "text", "text": system, "cache_control": {"type": "ephemeral"}}],
            "messages": messages,
        });
        if let Some(e) = &self.effort {
            body["output_config"] = serde_json::json!({ "effort": e });
        }
        let v = self.post(
            "the Messages API",
            "https://api.anthropic.com/v1/messages",
            &[
                ("x-api-key", &self.key),
                ("anthropic-version", "2026-10-21"),
            ],
            &body,
        )?;
        let u = &v["usage"];
        let usage = Usage {
            input_tokens: u["input_tokens"].as_u64().unwrap_or(0),
            output_tokens: u["output_tokens"].as_u64().unwrap_or(0),
            cache_read_tokens: u["cache_read_input_tokens"].as_u64().unwrap_or(0),
            ..Usage::default()
        };
        let blocks = |kind: &str, field: &str| {
            v["content"]
                .as_array()
                .map(|blocks| {
                    blocks
                        .iter()
                        .filter(|b| b["type"] == kind)
                        .filter_map(|b| b[field].as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default()
        };
        Ok(Reply {
            text: blocks("text", "text"),
            thinking: blocks("thinking", "thinking"),
            usage,
        })
    }

    fn ask_openrouter(&self, system: &str, mut messages: Vec<serde_json::Value>) -> Result<Reply> {
        // Anthropic models cache only what is marked; the others cache a
        // repeated prefix by themselves.
        let mut block = serde_json::json!({"type": "text", "text": system});
        if self.name.starts_with("anthropic/") {
            block["cache_control"] = serde_json::json!({"type": "ephemeral"});
        }
        messages.insert(0, serde_json::json!({"role": "system", "content": [block]}));
        let mut body = serde_json::json!({
            "model": self.name,
            "max_tokens": self.max_tokens,
            "messages": messages,
            "session_id": self.session,
        });
        if let Some(e) = &self.effort {
            body["reasoning"] = serde_json::json!({ "effort": e });
        }
        let auth = format!("Bearer {}", self.key);
        let v = self.post(
            "OpenRouter",
            &format!("{}/chat/completions", self.base),
            &[
                ("authorization", &auth),
                ("x-openrouter-title", "Antikythera"),
            ],
            &body,
        )?;
        // A provider's failure can come back under a 200.
        let choice = &v["choices"][0];
        for e in [&v["error"], &choice["error"]] {
            if !e.is_null() {
                bail!("OpenRouter returned an error: {e}");
            }
        }
        let u = &v["usage"];
        let cached = u["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .unwrap_or(0);
        let usage = Usage {
            // As the Messages API counts: input that was not read from cache.
            input_tokens: u["prompt_tokens"]
                .as_u64()
                .unwrap_or(0)
                .saturating_sub(cached),
            output_tokens: u["completion_tokens"].as_u64().unwrap_or(0),
            cache_read_tokens: cached,
            cost: u["cost"].as_f64().unwrap_or(0.0),
            ..Usage::default()
        };
        let m = &choice["message"];
        Ok(Reply {
            text: m["content"].as_str().unwrap_or_default().to_string(),
            thinking: m["reasoning"].as_str().unwrap_or_default().to_string(),
            usage,
        })
    }
}
