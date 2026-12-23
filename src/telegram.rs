use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use reqwest::Client;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const API_BASE: &str = "https://api.telegram.org";
const MAX_MESSAGE_CHARS: usize = 4000;

#[derive(Clone)]
pub struct TelegramBot {
    http: Client,
    token: String,
}

#[derive(Debug, Deserialize)]
pub struct Update {
    pub update_id: i64,
    pub message: Option<Message>,
}

#[derive(Debug, Deserialize)]
pub struct Message {
    pub from: Option<User>,
    pub text: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct User {
    pub id: i64,
}

#[derive(Debug, Deserialize)]
struct ApiResponse<T> {
    ok: bool,
    result: Option<T>,
    description: Option<String>,
}

impl TelegramBot {
    pub fn new(token: String) -> Result<Self> {
        let http = Client::builder()
            .timeout(Duration::from_secs(45))
            .build()
            .context("failed to build Telegram HTTP client")?;

        Ok(Self { http, token })
    }

    pub async fn get_updates(&self, offset: i64, timeout_secs: u64) -> Result<Vec<Update>> {
        let params = json!({
            "offset": offset,
            "timeout": timeout_secs,
            "allowed_updates": ["message"],
        });
        self.request("getUpdates", &params).await
    }

    pub async fn send_message(&self, chat_id: i64, text: &str) -> Result<()> {
        for chunk in split_message(text) {
            let params = json!({
                "chat_id": chat_id,
                "text": chunk,
            });
            self.request::<Value>("sendMessage", &params).await?;
        }
        Ok(())
    }

    async fn request<T: DeserializeOwned>(&self, method: &str, params: &Value) -> Result<T> {
        let url = format!("{API_BASE}/bot{}/{method}", self.token);
        let response = self
            .http
            .post(&url)
            .json(params)
            .send()
            .await
            .map_err(|err| {
                let kind = if err.is_timeout() {
                    "timeout"
                } else if err.is_connect() {
                    "connection error"
                } else {
                    "request error"
                };
                anyhow!("Telegram {method} request failed: {kind}")
            })?;

        let status = response.status();
        let body = response
            .text()
            .await
            .context("failed to read Telegram response body")?;

        if !status.is_success() {
            bail!("Telegram {method} returned HTTP {status}: {body}");
        }

        let parsed: ApiResponse<T> = serde_json::from_str(&body)
            .with_context(|| format!("invalid Telegram {method} response"))?;

        if !parsed.ok {
            bail!(
                "Telegram {method} error: {}",
                parsed
                    .description
                    .unwrap_or_else(|| "unknown error".to_string())
            );
        }

        parsed
            .result
            .ok_or_else(|| anyhow!("Telegram {method} response missing result"))
    }
}

fn split_message(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }

    if text.chars().count() <= MAX_MESSAGE_CHARS {
        return vec![text.to_string()];
    }

    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut count = 0;

    for ch in text.chars() {
        if count >= MAX_MESSAGE_CHARS {
            chunks.push(std::mem::take(&mut current));
            count = 0;
        }
        current.push(ch);
        count += 1;
    }

    if !current.is_empty() {
        chunks.push(current);
    }

    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_long_messages() {
        let text = "a".repeat(MAX_MESSAGE_CHARS + 5);
        let chunks = split_message(&text);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].chars().count(), MAX_MESSAGE_CHARS);
        assert_eq!(chunks[1].chars().count(), 5);
    }

    #[test]
    fn empty_message_has_no_chunks() {
        assert!(split_message("").is_empty());
    }
}
