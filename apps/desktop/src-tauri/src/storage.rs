use chrono::Utc;
use rusqlite::{params, Connection};
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

const MAX_STORED_EVENTS: i64 = 10_000;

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
    pub device_id: Option<String>,
}

pub struct RoomObservation {
    pub device_id: String,
    pub ssr: u8,
    pub rssi: Option<i16>,
    pub hops: Option<u8>,
    pub online: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Room {
    pub device_id: String,
    pub device_name: String,
    pub desired_ssr: i64,
    pub reported_ssr: Option<i64>,
    pub rssi: Option<i64>,
    pub hops: Option<i64>,
    pub online: bool,
    pub last_seen_utc: Option<String>,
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
        connection.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA busy_timeout=5000;
             PRAGMA journal_size_limit=67108864;",
        )?;
        let storage = Self {
            connection: Mutex::new(connection),
        };
        storage.initialize()?;
        storage.prune_events(MAX_STORED_EVENTS)?;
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
                raw_json TEXT,
                device_id TEXT
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS rooms (
                device_id TEXT PRIMARY KEY,
                device_name TEXT NOT NULL,
                desired_ssr INTEGER NOT NULL DEFAULT 0,
                reported_ssr INTEGER,
                rssi INTEGER,
                hops INTEGER,
                online INTEGER NOT NULL DEFAULT 0,
                last_seen_utc TEXT
            );",
        )?;
        let events_has_device_id = table_has_column(&connection, "events", "device_id")?;
        if !events_has_device_id {
            connection.execute("ALTER TABLE events ADD COLUMN device_id TEXT", ())?;
        }
        connection.execute_batch(
            "INSERT INTO settings(key, value) VALUES ('watchdog_preference', '0') ON CONFLICT(key) DO NOTHING;
             INSERT INTO settings(key, value) VALUES ('status_interval_ms', '5000') ON CONFLICT(key) DO NOTHING;",
        )?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn journal_mode_for_test(&self) -> Result<String, StorageError> {
        Ok(self
            .connection
            .lock()
            .map_err(|_| StorageError::Lock)?
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))?)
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
        self.insert_event("connection", action, None, None, None, None, None, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn insert_event(
        &self,
        source: &str,
        action: &str,
        state: Option<i64>,
        pulse_ms: Option<i64>,
        watchdog_ms: Option<i64>,
        fault: Option<&str>,
        raw_json: Option<&str>,
        device_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.connection.lock().map_err(|_| StorageError::Lock)?.execute(
            "INSERT INTO events(ts_utc, source, action, state, pulse_ms, watchdog_ms, fault, raw_json, device_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![Utc::now().to_rfc3339(), source, action, state, pulse_ms, watchdog_ms, fault, raw_json, device_id],
        )?;
        Ok(())
    }

    pub fn prune_events(&self, keep: i64) -> Result<usize, StorageError> {
        let keep = keep.max(0);
        Ok(self
            .connection
            .lock()
            .map_err(|_| StorageError::Lock)?
            .execute(
                "DELETE FROM events WHERE id <= (
                     SELECT id FROM events ORDER BY id DESC LIMIT 1 OFFSET ?1
                 )",
                [keep],
            )?)
    }

    pub fn list_events(&self, limit: u32) -> Result<Vec<Event>, StorageError> {
        let connection = self.connection.lock().map_err(|_| StorageError::Lock)?;
        let mut statement = connection.prepare(
            "SELECT id, ts_utc, source, action, state, pulse_ms, watchdog_ms, fault, raw_json, device_id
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
                device_id: row.get(9)?,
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

    pub fn list_rooms(&self) -> Result<Vec<Room>, StorageError> {
        let connection = self.connection.lock().map_err(|_| StorageError::Lock)?;
        let mut statement = connection.prepare(
            "SELECT device_id, device_name, desired_ssr, reported_ssr, rssi, hops, online, last_seen_utc
             FROM rooms ORDER BY device_name, device_id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(Room {
                device_id: row.get(0)?,
                device_name: row.get(1)?,
                desired_ssr: row.get(2)?,
                reported_ssr: row.get(3)?,
                rssi: row.get(4)?,
                hops: row.get(5)?,
                online: row.get::<_, i64>(6)? != 0,
                last_seen_utc: row.get(7)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }

    pub fn rename_room(&self, device_id: &str, device_name: &str) -> Result<(), StorageError> {
        self.connection
            .lock()
            .map_err(|_| StorageError::Lock)?
            .execute(
                "UPDATE rooms SET device_name = ?2 WHERE device_id = ?1",
                params![device_id, device_name],
            )?;
        Ok(())
    }

    pub fn set_desired_state(
        &self,
        device_id: &str,
        desired_state: u8,
    ) -> Result<(), StorageError> {
        self.connection
            .lock()
            .map_err(|_| StorageError::Lock)?
            .execute(
                "INSERT INTO rooms(device_id, device_name, desired_ssr) VALUES (?1, ?1, ?2)
             ON CONFLICT(device_id) DO UPDATE SET desired_ssr = excluded.desired_ssr",
                params![device_id, i64::from(desired_state)],
            )?;
        Ok(())
    }

    pub fn get_room(&self, device_id: &str) -> Result<Option<Room>, StorageError> {
        self.connection.lock().map_err(|_| StorageError::Lock)?.query_row(
            "SELECT device_id, device_name, desired_ssr, reported_ssr, rssi, hops, online, last_seen_utc
             FROM rooms WHERE device_id = ?1", [device_id], |row| {
                Ok(Room {
                    device_id: row.get(0)?, device_name: row.get(1)?, desired_ssr: row.get(2)?,
                    reported_ssr: row.get(3)?, rssi: row.get(4)?, hops: row.get(5)?,
                    online: row.get::<_, i64>(6)? != 0, last_seen_utc: row.get(7)?,
                })
            }).optional().map_err(StorageError::from)
    }

    pub fn update_room_observation(
        &self,
        device_id: &str,
        ssr: u8,
        rssi: Option<i16>,
        hops: Option<u8>,
        online: bool,
    ) -> Result<(), StorageError> {
        self.connection.lock().map_err(|_| StorageError::Lock)?.execute(
            "INSERT INTO rooms(device_id, device_name, desired_ssr, reported_ssr, rssi, hops, online, last_seen_utc)
             VALUES (?1, ?1, ?2, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(device_id) DO UPDATE SET reported_ssr = excluded.reported_ssr,
             rssi = excluded.rssi, hops = excluded.hops, online = excluded.online,
             last_seen_utc = excluded.last_seen_utc",
            params![device_id, i64::from(ssr), rssi, hops, online as i64, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn set_room_online(&self, device_id: &str, online: bool) -> Result<(), StorageError> {
        self.connection
            .lock()
            .map_err(|_| StorageError::Lock)?
            .execute(
                "INSERT INTO rooms(device_id, device_name, desired_ssr, online)
                 VALUES (?1, ?1, 0, ?2)
                 ON CONFLICT(device_id) DO UPDATE SET online = excluded.online",
                params![device_id, online as i64],
            )?;
        Ok(())
    }

    pub fn replace_rooms(&self, rooms: &[RoomObservation]) -> Result<(), StorageError> {
        let mut connection = self.connection.lock().map_err(|_| StorageError::Lock)?;
        let transaction = connection.transaction()?;
        transaction.execute(
            "CREATE TEMP TABLE IF NOT EXISTS incoming_rooms(device_id TEXT PRIMARY KEY)",
            (),
        )?;
        transaction.execute("DELETE FROM incoming_rooms", ())?;
        for room in rooms {
            transaction.execute(
                "INSERT INTO incoming_rooms(device_id) VALUES (?1)",
                [&room.device_id],
            )?;
            transaction.execute(
                "INSERT INTO rooms(device_id, device_name, desired_ssr, reported_ssr, rssi, hops, online, last_seen_utc)
                 VALUES (?1, ?1, ?2, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(device_id) DO UPDATE SET reported_ssr = excluded.reported_ssr,
                 rssi = excluded.rssi, hops = excluded.hops, online = excluded.online,
                 last_seen_utc = excluded.last_seen_utc",
                params![room.device_id, i64::from(room.ssr), room.rssi, room.hops, room.online as i64, Utc::now().to_rfc3339()],
            )?;
        }
        transaction.execute(
            "UPDATE rooms SET online = 0 WHERE device_id NOT IN (SELECT device_id FROM incoming_rooms)",
            (),
        )?;
        transaction.commit()?;
        Ok(())
    }
}

fn table_has_column(
    connection: &Connection,
    table: &str,
    column: &str,
) -> Result<bool, rusqlite::Error> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let columns = statement.query_map([], |row| row.get::<_, String>(1))?;
    for name in columns {
        if name? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

trait OptionalRow<T> {
    fn optional(self) -> Result<Option<T>, rusqlite::Error>;
}

impl<T> OptionalRow<T> for Result<T, rusqlite::Error> {
    fn optional(self) -> Result<Option<T>, rusqlite::Error> {
        match self {
            Ok(value) => Ok(Some(value)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(error) => Err(error),
        }
    }
}
