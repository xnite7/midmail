//! Tiny Anthropic Messages API client for the ✨ helpers. Needs `anthropic_api_key` in config.toml.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

pub const DEFAULT_MODEL: &str = "claude-haiku-5-5";

pub fn request_body(model: &str, system: &str, user: &str) -> Value {
    json!({
        "model": model,
        "max_tokens": 700,
        "system": system,
        "messages": [{"role": "user", "content": user}],
    })
}

pub fn parse_reply(v: &Value) -> Result<String> {
    if let Some(msg) = v.pointer("/error/message").and_then(|m| m.as_str()) {
        return Err(anyhow!("{msg}"));
    }
    let text: String = v["content"].as_array().map(|a| a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("")).unwrap_or_default();
    if text.trim().is_empty() { Err(anyhow!("empty answer")) } else { Ok(text.trim().to_string()) }
}

pub async fn ask(http: &reqwest::Client, key: &str, model: &str, system: &str, user: &str) -> Result<String> {
    if key.trim().is_empty() {
        return Err(anyhow!("Add anthropic_api_key to config.toml to use ✨ helpers"));
    }
    let v: Value = http
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", key.trim())
        .header("anthropic-version", "2023-06-01")
        .json(&request_body(model, system, user))
        .send()
        .await?
        .json()
        .await?;
    parse_reply(&v)
}

pub const SUMMARY_SYSTEM: &str = "Summarize the email in ONE short sentence (max 18 words). No preamble.";
pub const REPLY_SYSTEM: &str = "Write a short, friendly, casual reply to this email from the recipient's side. Plain text, no subject line, no signature. Match the language of the email.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_and_reply() {
        let b = request_body("m", "s", "u");
        assert_eq!(b["messages"][0]["content"], "u");
        let ok = json!({"content":[{"type":"text","text":" Hello "}]});
        assert_eq!(parse_reply(&ok).unwrap(), "Hello");
        let bad = json!({"error":{"message":"bad key"}});
        assert_eq!(parse_reply(&bad).unwrap_err().to_string(), "bad key");
    }
}
