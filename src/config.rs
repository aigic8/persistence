use anyhow::{Context, Result};

#[derive(Clone)]
pub struct Config {
    pub clickup_api_key: String,
    pub telegram_bot_token: String,
    pub telegram_user_id: i64,
    pub clickup_workspace_name: Option<String>,
    pub database_path: String,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let clickup_api_key = required_var("CLICK_UP_API_KEY")?;
        let telegram_bot_token = required_var("TELEGRAM_BOT_TOKEN")?;
        let telegram_user_id = required_var("TELEGRAM_USER_ID")?
            .parse::<i64>()
            .context("TELEGRAM_USER_ID must be an integer")?;

        let clickup_workspace_name = optional_var("CLICK_UP_WORKSPACE_NAME")
            .or_else(|| optional_var("CLICKUP_WORKSPACE_NAME"));

        let database_path =
            optional_var("DATABASE_PATH").unwrap_or_else(|| "persistence.db".to_string());

        Ok(Self {
            clickup_api_key,
            telegram_bot_token,
            telegram_user_id,
            clickup_workspace_name,
            database_path,
        })
    }
}

fn required_var(name: &str) -> Result<String> {
    optional_var(name).with_context(|| format!("missing required environment variable {name}"))
}

fn optional_var(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}
