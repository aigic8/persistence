mod clickup;
mod config;
mod db;
mod joke;
mod telegram;

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use chrono::{Datelike, Duration as ChronoDuration, TimeZone, Utc};
use reqwest::Client;
use tokio::sync::Mutex;

use clickup::{ClickUpClient, title_matches_project};
use config::Config;
use db::Database;
use joke::fetch_joke;
use telegram::TelegramBot;

const HELP_TEXT: &str = "Commands:
/addproject <name> - add a project and mark it active
/removeproject <name> - remove a project
/activate <name> - include a project in checks
/deactivate <name> - exclude a project from checks
/listprojects - show all projects and their state
/check - run the ClickUp check now

Project names must be a single word (no spaces).";

struct App {
    config: Config,
    db: Database,
    clickup: ClickUpClient,
    http: Client,
    bot: TelegramBot,
    check_lock: Mutex<()>,
}

impl App {
    async fn send(&self, text: &str) {
        if let Err(err) = self
            .bot
            .send_message(self.config.telegram_user_id, text)
            .await
        {
            eprintln!("Failed to send Telegram message: {err:#}");
        }
    }

    async fn send_db_error(&self, err: anyhow::Error) {
        eprintln!("Database error: {err:#}");
        self.send("Database error. Please check the bot logs.")
            .await;
    }

    async fn run_check(&self) {
        let _guard = self.check_lock.lock().await;

        if let Err(err) = self.run_check_inner().await {
            eprintln!("Scheduled check failed: {err:#}");
            self.send("Failed to check ClickUp tasks. Please check the bot logs.")
                .await;
        }
    }

    async fn run_check_inner(&self) -> Result<()> {
        let active_projects = self.db.active_projects()?;

        if active_projects.is_empty() {
            self.send("There are no active projects. Skipping the ClickUp check.")
                .await;
            return Ok(());
        }

        let titles = self.clickup.fetch_todo_task_titles().await?;
        let missing = active_projects
            .iter()
            .filter(|project| {
                !titles
                    .iter()
                    .any(|title| title_matches_project(title, project))
            })
            .collect::<Vec<_>>();

        if !missing.is_empty() {
            let mut message = String::from("Projects without an active task:\n");
            for project in missing {
                message.push_str(&format!("- {project}\n"));
            }
            self.send(message.trim_end()).await;
            return Ok(());
        }

        match fetch_joke(&self.http).await {
            Ok(joke) => {
                self.send(&format!(
                    "All active projects have an active task.\n\n{joke}"
                ))
                .await;
            }
            Err(err) => {
                eprintln!("Failed to fetch joke: {err:#}");
                self.send("All active projects have an active task.").await;
            }
        }

        Ok(())
    }

    async fn handle_update(&self, update: telegram::Update) {
        let Some(message) = update.message else {
            return;
        };
        let Some(from) = message.from.as_ref() else {
            return;
        };
        if from.id != self.config.telegram_user_id {
            return;
        }
        let Some(text) = message.text.as_deref() else {
            return;
        };

        self.handle_text(text).await;
    }

    async fn handle_text(&self, text: &str) {
        let text = text.trim();
        if !text.starts_with('/') {
            return;
        }

        let mut parts = text.splitn(2, |ch: char| ch.is_whitespace());
        let command_token = parts.next().unwrap_or_default();
        let arg = parts.next().unwrap_or_default().trim();
        let command = command_token
            .split('@')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();

        match command.as_str() {
            "/start" | "/help" => self.send(HELP_TEXT).await,
            "/addproject" => match parse_project_name(arg) {
                Ok(name) => match self.db.add(&name) {
                    Ok(true) => {
                        self.send(&format!("Added project `{name}` and marked it active."))
                            .await
                    }
                    Ok(false) => {
                        self.send(&format!("Project `{name}` already exists."))
                            .await
                    }
                    Err(err) => self.send_db_error(err).await,
                },
                Err(message) => self.send(&message).await,
            },
            "/removeproject" => match parse_project_name(arg) {
                Ok(name) => match self.db.remove(&name) {
                    Ok(true) => self.send(&format!("Removed project `{name}`.")).await,
                    Ok(false) => self.send(&format!("Project `{name}` not found.")).await,
                    Err(err) => self.send_db_error(err).await,
                },
                Err(message) => self.send(&message).await,
            },
            "/activate" => match parse_project_name(arg) {
                Ok(name) => match self.db.set_active(&name, true) {
                    Ok(true) => self.send(&format!("Activated project `{name}`.")).await,
                    Ok(false) => self.send(&format!("Project `{name}` not found.")).await,
                    Err(err) => self.send_db_error(err).await,
                },
                Err(message) => self.send(&message).await,
            },
            "/deactivate" => match parse_project_name(arg) {
                Ok(name) => match self.db.set_active(&name, false) {
                    Ok(true) => self.send(&format!("Deactivated project `{name}`.")).await,
                    Ok(false) => self.send(&format!("Project `{name}` not found.")).await,
                    Err(err) => self.send_db_error(err).await,
                },
                Err(message) => self.send(&message).await,
            },
            "/listprojects" => match self.db.list() {
                Ok(projects) => {
                    if projects.is_empty() {
                        self.send("No projects have been added yet.").await;
                    } else {
                        let mut message = String::from("Projects:\n");
                        for project in projects {
                            let state = if project.active { "active" } else { "inactive" };
                            message.push_str(&format!("- {} ({})\n", project.name, state));
                        }
                        self.send(message.trim_end()).await;
                    }
                }
                Err(err) => self.send_db_error(err).await,
            },
            "/check" => {
                if arg.is_empty() {
                    self.run_check().await;
                } else {
                    self.send("Usage: /check").await;
                }
            }
            _ => {
                self.send("Unknown command. Use /help to see available commands.")
                    .await
            }
        }
    }
}

fn parse_project_name(arg: &str) -> Result<String, String> {
    let name = arg.trim();

    if name.is_empty() {
        return Err(
            "Please provide a project name. Project names must be a single word.".to_string(),
        );
    }
    if name.chars().any(char::is_whitespace) {
        return Err("Project names must be a single word (no spaces).".to_string());
    }
    if name.chars().count() > 64 {
        return Err("Project names must be at most 64 characters long.".to_string());
    }

    Ok(name.to_string())
}

fn duration_until_next_0900_utc(now: chrono::DateTime<Utc>) -> Duration {
    let today_nine = Utc
        .with_ymd_and_hms(now.year(), now.month(), now.day(), 9, 0, 0)
        .single()
        .expect("09:00 UTC is always a valid time");
    let next = if now < today_nine {
        today_nine
    } else {
        today_nine + ChronoDuration::days(1)
    };

    (next - now)
        .to_std()
        .unwrap_or_else(|_| Duration::from_secs(1))
}

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();

    let config = Config::from_env()?;
    let db = Database::open(&config.database_path)?;
    let clickup = ClickUpClient::new(
        config.clickup_api_key.clone(),
        config.clickup_workspace_name.clone(),
    )?;
    let http = Client::builder().timeout(Duration::from_secs(20)).build()?;
    let bot = TelegramBot::new(config.telegram_bot_token.clone())?;

    let app = Arc::new(App {
        config,
        db,
        clickup,
        http,
        bot,
        check_lock: Mutex::new(()),
    });

    println!(
        "Persistence bot started. Database path: {}",
        app.config.database_path
    );

    {
        let app = Arc::clone(&app);
        tokio::spawn(async move {
            app.run_check().await;
        });
    }

    {
        let app = Arc::clone(&app);
        tokio::spawn(async move {
            loop {
                let delay = duration_until_next_0900_utc(Utc::now());
                println!("Next scheduled check in {} seconds", delay.as_secs());
                tokio::time::sleep(delay).await;
                app.run_check().await;
            }
        });
    }

    poll_telegram(app).await
}

async fn poll_telegram(app: Arc<App>) -> Result<()> {
    let mut offset = 0i64;

    loop {
        match app.bot.get_updates(offset, 30).await {
            Ok(updates) => {
                for update in updates {
                    offset = offset.max(update.update_id + 1);
                    app.handle_update(update).await;
                }
            }
            Err(err) => {
                eprintln!("Telegram polling error: {err:#}");
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_before_and_after_nine() {
        let before = Utc.with_ymd_and_hms(2026, 1, 1, 8, 30, 0).unwrap();
        assert_eq!(
            duration_until_next_0900_utc(before),
            Duration::from_secs(30 * 60)
        );

        let after = Utc.with_ymd_and_hms(2026, 1, 1, 9, 0, 0).unwrap();
        assert_eq!(
            duration_until_next_0900_utc(after),
            Duration::from_secs(24 * 60 * 60)
        );
    }

    #[test]
    fn project_names_are_single_words() {
        assert_eq!(parse_project_name("api").unwrap(), "api");
        assert!(parse_project_name("web app").is_err());
        assert!(parse_project_name("").is_err());
    }
}
