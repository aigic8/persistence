use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{Context, Result};
use rusqlite::{Connection, params};

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub name: String,
    pub active: bool,
}

impl Database {
    pub fn open(path: &str) -> Result<Self> {
        let conn = if path == ":memory:" {
            Connection::open_in_memory().context("failed to open in-memory database")?
        } else {
            if let Some(parent) = Path::new(path).parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent).with_context(|| {
                        format!("failed to create database directory {}", parent.display())
                    })?;
                }
            }
            Connection::open(path).with_context(|| format!("failed to open database at {path}"))?
        };

        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS projects (
                name TEXT PRIMARY KEY COLLATE NOCASE,
                active INTEGER NOT NULL DEFAULT 1
            );",
        )?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn add(&self, name: &str) -> Result<bool> {
        let conn = self.lock();
        let inserted = conn.execute(
            "INSERT OR IGNORE INTO projects (name, active) VALUES (?1, 1)",
            params![name],
        )?;
        Ok(inserted > 0)
    }

    pub fn remove(&self, name: &str) -> Result<bool> {
        let conn = self.lock();
        let deleted = conn.execute("DELETE FROM projects WHERE name = ?1", params![name])?;
        Ok(deleted > 0)
    }

    pub fn set_active(&self, name: &str, active: bool) -> Result<bool> {
        let conn = self.lock();
        let updated = conn.execute(
            "UPDATE projects SET active = ?1 WHERE name = ?2",
            params![active as i64, name],
        )?;
        Ok(updated > 0)
    }

    pub fn list(&self) -> Result<Vec<Project>> {
        let conn = self.lock();
        let mut stmt =
            conn.prepare("SELECT name, active FROM projects ORDER BY name COLLATE NOCASE")?;
        let rows = stmt.query_map([], |row| {
            Ok(Project {
                name: row.get(0)?,
                active: row.get(1)?,
            })
        })?;
        let projects = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(projects)
    }

    pub fn active_projects(&self) -> Result<Vec<String>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare("SELECT name FROM projects WHERE active = 1 ORDER BY name COLLATE NOCASE")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let projects = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(projects)
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_list_activate_remove() {
        let db = Database::open(":memory:").unwrap();

        assert!(db.add("api").unwrap());
        assert!(!db.add("API").unwrap());

        assert_eq!(
            db.list().unwrap(),
            vec![Project {
                name: "api".to_string(),
                active: true,
            }]
        );
        assert_eq!(db.active_projects().unwrap(), vec!["api".to_string()]);

        assert!(db.set_active("Api", false).unwrap());
        assert!(db.active_projects().unwrap().is_empty());
        assert!(!db.set_active("missing", true).unwrap());

        assert!(db.remove("API").unwrap());
        assert!(!db.remove("api").unwrap());
        assert!(db.list().unwrap().is_empty());
    }
}
