pub mod accounts_repo;
pub mod messages_repo;
pub mod network_repo;
pub mod schema;
pub mod search_repo;

#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{CoreError, CoreResult};
use crate::models::AppSettings;

const APP_SETTINGS_KEY: &str = "app_settings";

/// Thread-safe handle around the SQLite connection.
///
/// Designed for low memory footprint (~16 MB page cache cap, WAL mode, single shared connection).
#[derive(Clone)]
pub struct DbHandle {
    conn: Arc<Mutex<Connection>>,
}

impl std::fmt::Debug for DbHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbHandle").finish()
    }
}

impl DbHandle {
    /// Opens a file-backed SQLite database, creates parent directories if necessary,
    /// applies PRAGMAs, and runs idempotent migrations.
    pub fn open(path: impl AsRef<Path>) -> CoreResult<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let mut conn = Connection::open(path)?;
        schema::migrate(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Opens an in-memory SQLite database with full PRAGMAs and migrations (for unit tests).
    pub fn open_in_memory() -> CoreResult<Self> {
        let mut conn = Connection::open_in_memory()?;
        schema::migrate(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Executes a closure with an exclusive lock on the underlying SQLite connection.
    pub fn with_conn<F, R>(&self, f: F) -> CoreResult<R>
    where
        F: FnOnce(&Connection) -> CoreResult<R>,
    {
        let guard = self
            .conn
            .lock()
            .map_err(|_| CoreError::Other("数据库连接锁已损坏".into()))?;
        f(&guard)
    }

    /// Executes a closure inside an atomic SQLite transaction.
    pub fn with_tx<F, R>(&self, f: F) -> CoreResult<R>
    where
        F: FnOnce(&rusqlite::Transaction<'_>) -> CoreResult<R>,
    {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| CoreError::Other("数据库连接锁已损坏".into()))?;
        let tx = guard.transaction()?;
        let result = f(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    /// Re-runs migration runner (useful for testing idempotency).
    pub fn run_migrations(&self) -> CoreResult<i64> {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| CoreError::Other("数据库连接锁已损坏".into()))?;
        schema::migrate(&mut guard)
    }

    pub fn schema_version(&self) -> CoreResult<i64> {
        self.with_conn(|conn| {
            let v: i64 = conn.query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_meta",
                [],
                |row| row.get(0),
            )?;
            Ok(v)
        })
    }

    // ========================================================================
    // app_settings repository methods
    // ========================================================================

    pub fn get_setting_raw(&self, key: &str) -> CoreResult<Option<String>> {
        self.with_conn(|conn| {
            let val = conn
                .query_row(
                    "SELECT value_json FROM app_settings WHERE key = ?1",
                    params![key],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            Ok(val)
        })
    }

    pub fn set_setting_raw(&self, key: &str, value_json: &str) -> CoreResult<()> {
        let now = Utc::now().timestamp();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO app_settings (key, value_json, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET
                   value_json = excluded.value_json,
                   updated_at = excluded.updated_at",
                params![key, value_json, now],
            )?;
            Ok(())
        })
    }

    pub fn delete_setting_raw(&self, key: &str) -> CoreResult<()> {
        self.with_conn(|conn| {
            conn.execute("DELETE FROM app_settings WHERE key = ?1", params![key])?;
            Ok(())
        })
    }

    pub fn get_app_settings(&self) -> CoreResult<AppSettings> {
        match self.get_setting_raw(APP_SETTINGS_KEY)? {
            Some(json) => Ok(serde_json::from_str(&json)?),
            None => Ok(AppSettings::default()),
        }
    }

    pub fn save_app_settings(&self, settings: &AppSettings) -> CoreResult<AppSettings> {
        let json = serde_json::to_string(settings)?;
        self.set_setting_raw(APP_SETTINGS_KEY, &json)?;
        Ok(settings.clone())
    }
}
