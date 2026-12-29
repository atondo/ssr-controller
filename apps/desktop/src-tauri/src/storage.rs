use chrono::Utc;
use rusqlite::{params, Connection};
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Storage lock was poisoned")]
    Lock,
}

#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub id: i64,
    pub ts_utc: String,
    pub source: String,
    pub action: String,
    pub state: Option<i64>,
    pub pulse_ms: Option<i64>,
    pub watchdog_ms: Option<i64>,
    pub fault: Option<String>,
    pub raw_json: Option<String>,
}

pub struct Storage {
    connection: Mutex<Connection>,
}

impl Storage {
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        Self::from_connection(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(connection: Connection) -> Result<Self, StorageError> {
        let storage = Self {
            connection: Mutex::new(connection),
        };
        storage.initialize()?;
        Ok(storage)
    }

    fn initialize(&self) -> Result<(), StorageError> {
        let connection = self.connection.lock().map_err(|_| StorageError::Lock)?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts_utc TEXT NOT NULL,
                source TEXT NOT NULL,
                action TEXT NOT NULL,
                state INTEGER,
                pulse_ms INTEGER,
                watchdog_ms INTEGER,
                fault TEXT,
                raw_json TEXT
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );",
        )?;
        connection.execute(
            "INSERT INTO settings(key, value) VALUES ('watchdog_preference', '0') ON CONFLICT(key) DO NOTHING",
            (),
        )?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<String, StorageError> {
        self.connection
            .lock()
            .map_err(|_| StorageError::Lock)?
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(String::new()),
                other => Err(StorageError::from(other)),
            })
    }

    pub fn get_setting_optional(&self, key: &str) -> Result<Option<String>, StorageError> {
        self.connection
            .lock()
            .map_err(|_| StorageError::Lock)?
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(StorageError::from(other)),
            })
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.connection.lock().map_err(|_| StorageError::Lock)?.execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn log_transition(&self, action: &str) -> Result<(), StorageError> {
        if !matches!(action, "DISCONNECT" | "RECONNECT") {
            return Ok(());
        }
        self.insert_event("connection", action, None, None, None, None, None)
    }

    pub fn insert_event(
        &self,
        source: &str,
        action: &str,
        state: Option<i64>,
        pulse_ms: Option<i64>,
        watchdog_ms: Option<i64>,
        fault: Option<&str>,
        raw_json: Option<&str>,
    ) -> Result<(), StorageError> {
        self.connection.lock().map_err(|_| StorageError::Lock)?.execute(
            "INSERT INTO events(ts_utc, source, action, state, pulse_ms, watchdog_ms, fault, raw_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![Utc::now().to_rfc3339(), source, action, state, pulse_ms, watchdog_ms, fault, raw_json],
        )?;
        Ok(())
    }

    pub fn list_events(&self, limit: u32) -> Result<Vec<Event>, StorageError> {
        let connection = self.connection.lock().map_err(|_| StorageError::Lock)?;
        let mut statement = connection.prepare(
            "SELECT id, ts_utc, source, action, state, pulse_ms, watchdog_ms, fault, raw_json
             FROM events ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map([limit.min(1000)], |row| {
            Ok(Event {
                id: row.get(0)?,
                ts_utc: row.get(1)?,
                source: row.get(2)?,
                action: row.get(3)?,
                state: row.get(4)?,
                pulse_ms: row.get(5)?,
                watchdog_ms: row.get(6)?,
                fault: row.get(7)?,
                raw_json: row.get(8)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }

    pub fn list_settings(&self) -> Result<Vec<(String, String)>, StorageError> {
        let connection = self.connection.lock().map_err(|_| StorageError::Lock)?;
        let mut statement = connection.prepare("SELECT key, value FROM settings ORDER BY key")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }
}
