use anyhow::{Context, Result, bail};
use reqwest::Client;
use serde::Deserialize;

const JOKE_URL: &str = "https://icanhazdadjoke.com/";

#[derive(Debug, Deserialize)]
struct JokeResponse {
    joke: String,
}

pub async fn fetch_joke(http: &Client) -> Result<String> {
    let response = http
        .get(JOKE_URL)
        .header("Accept", "application/json")
        .header("User-Agent", "persistence-telegram-bot")
        .send()
        .await
        .context("joke request failed")?;

    let status = response.status();
    if !status.is_success() {
        bail!("joke request returned HTTP {status}");
    }

    let parsed: JokeResponse = response
        .json()
        .await
        .context("failed to parse joke response")?;
    let joke = parsed.joke.trim().to_string();

    if joke.is_empty() {
        bail!("joke response was empty");
    }

    Ok(joke)
}
