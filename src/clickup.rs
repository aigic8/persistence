use std::time::Duration;

use anyhow::{Context, Result, bail};
use reqwest::Client;
use serde::Deserialize;

const BASE_URL: &str = "https://api.clickup.com/api/v2";

#[derive(Clone)]
pub struct ClickUpClient {
    http: Client,
    api_key: String,
    workspace_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TeamsResponse {
    teams: Vec<Team>,
}

#[derive(Debug, Deserialize)]
struct Team {
    id: String,
    name: String,
}

#[derive(Debug, Deserialize)]
struct TasksResponse {
    tasks: Vec<Task>,
    last_page: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct Task {
    name: String,
    status: TaskStatus,
}

#[derive(Debug, Deserialize)]
struct TaskStatus {
    status: String,
}

impl ClickUpClient {
    pub fn new(api_key: String, workspace_name: Option<String>) -> Result<Self> {
        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .context("failed to build ClickUp HTTP client")?;

        Ok(Self {
            http,
            api_key,
            workspace_name,
        })
    }

    pub async fn fetch_todo_task_titles(&self) -> Result<Vec<String>> {
        let team_id = self.resolve_team_id().await?;
        let mut titles = Vec::new();

        for page in 0..500 {
            let url = format!(
                "{BASE_URL}/team/{team_id}/task?include_closed=false&subtasks=false&page={page}"
            );
            let response = self
                .http
                .get(&url)
                .header("Authorization", &self.api_key)
                .send()
                .await
                .context("ClickUp task request failed")?;

            let status = response.status();
            if !status.is_success() {
                let body = response.text().await.unwrap_or_default();
                bail!("ClickUp task request returned HTTP {status}: {body}");
            }

            let page: TasksResponse = response
                .json()
                .await
                .context("failed to parse ClickUp tasks response")?;

            if page.tasks.is_empty() {
                break;
            }

            for task in page.tasks {
                if is_todo_status(&task.status.status) {
                    titles.push(task.name);
                }
            }

            if page.last_page == Some(true) {
                break;
            }
        }

        Ok(titles)
    }

    async fn resolve_team_id(&self) -> Result<String> {
        let response = self
            .http
            .get(format!("{BASE_URL}/team"))
            .header("Authorization", &self.api_key)
            .send()
            .await
            .context("ClickUp workspace request failed")?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            bail!("ClickUp workspace request returned HTTP {status}: {body}");
        }

        let teams: TeamsResponse = response
            .json()
            .await
            .context("failed to parse ClickUp workspaces response")?;

        if teams.teams.is_empty() {
            bail!("no ClickUp workspaces were found for this API key");
        }

        if let Some(wanted) = &self.workspace_name {
            if let Some(team) = teams
                .teams
                .iter()
                .find(|team| team.name.eq_ignore_ascii_case(wanted))
            {
                return Ok(team.id.clone());
            }

            let available = teams
                .teams
                .iter()
                .map(|team| team.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            bail!("ClickUp workspace '{wanted}' was not found. Available workspaces: {available}");
        }

        if teams.teams.len() == 1 {
            return Ok(teams.teams[0].id.clone());
        }

        let available = teams
            .teams
            .iter()
            .map(|team| team.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        bail!(
            "multiple ClickUp workspaces were found. Set CLICK_UP_WORKSPACE_NAME to one of: {available}"
        );
    }
}

fn is_todo_status(status: &str) -> bool {
    let normalized = status.trim().to_lowercase();
    normalized == "to do" || normalized == "todo"
}

pub fn title_matches_project(title: &str, project: &str) -> bool {
    let title = title.to_lowercase();
    let project = project.to_lowercase();

    if project.is_empty() {
        return false;
    }

    let mut start = 0;
    while let Some(relative_index) = title[start..].find(&project) {
        let index = start + relative_index;
        let end = index + project.len();

        let before_ok = title[..index]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_word_char(ch));
        let after_ok = title[end..]
            .chars()
            .next()
            .is_none_or(|ch| !is_word_char(ch));

        if before_ok && after_ok {
            return true;
        }

        start = index
            + title[index..]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(1);
        if start > title.len() {
            break;
        }
    }

    false
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_case_insensitive_whole_words() {
        assert!(title_matches_project("Fix API login bug", "api"));
        assert!(title_matches_project("API", "api"));
        assert!(title_matches_project("Fix api-login bug", "api"));
        assert!(!title_matches_project("api2 cleanup", "api"));
    }

    #[test]
    fn rejects_partial_words() {
        assert!(!title_matches_project("apiary setup", "api"));
        assert!(!title_matches_project("MY_API_FAILURE", "api"));
        assert!(!title_matches_project("capitol", "api"));
        assert!(!title_matches_project("anything", ""));
    }

    #[test]
    fn todo_status_matching() {
        assert!(is_todo_status("to do"));
        assert!(is_todo_status("To Do"));
        assert!(is_todo_status("todo"));
        assert!(!is_todo_status("in progress"));
        assert!(!is_todo_status("complete"));
    }
}
