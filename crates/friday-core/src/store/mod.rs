//! Friday's persistent state in one SQLite file (`paths::database_file()`): conversations,
//! tasks, goals, events, routines and the audit log.
//!
//! The schema lives in `migrations/`, applied in order and tracked with SQLite's
//! `user_version`. Calls are synchronous and short; one connection behind a mutex is
//! plenty for one user. The daemon and an in-process CLI can share the file safely
//! (WAL mode, busy timeout). See docs/data-model.md.

mod audit;
mod conversations;
mod time;
mod work;

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use anyhow::{Context, Result, bail};
use rusqlite::Connection;
use serde::Serialize;
use serde::de::DeserializeOwned;

pub use audit::{AuditEntry, AuditOutcome};
pub use conversations::{ConversationQuery, ConversationSummary, StoredMessage, TranscriptItem, transcript};
pub use time::{parse_local_date, parse_local_datetime, parse_local_due, to_local};
pub use work::{
    Event, EventChanges, EventStatus, Goal, GoalChanges, GoalStatus, Routine, RoutineChanges, RoutineKind, Task,
    TaskChanges, TaskStatus,
};

/// Migrations in order; the database's `user_version` is how many have been applied.
const MIGRATIONS: &[&str] = &[include_str!("migrations/0001_initial.sql")];

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    /// Opens (creating if needed) the database at `path` and brings its schema up to date.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
        }
        let conn = Connection::open(path).with_context(|| format!("could not open {}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::init(conn).with_context(|| format!("could not prepare {}", path.display()))
    }

    /// A throwaway database, for tests.
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&mut conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves SQLite itself consistent, so carry on.
        self.conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn schema_version(&self) -> Result<usize> {
        let version: i64 = self.db().query_row("PRAGMA user_version", [], |row| row.get(0))?;
        Ok(version as usize)
    }
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let applied: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let applied = applied as usize;
    if applied > MIGRATIONS.len() {
        bail!(
            "the database is from a newer Friday (schema {applied}, this build knows {}); update Friday",
            MIGRATIONS.len()
        );
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(applied) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)
            .with_context(|| format!("migration {} failed", index + 1))?;
        tx.pragma_update(None, "user_version", (index + 1) as i64)?;
        tx.commit()?;
        tracing::info!("database schema upgraded to version {}", index + 1);
    }
    Ok(())
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// The snake_case name serde gives a unit enum variant, as stored in TEXT columns.
fn enum_to_sql<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(text)) => text,
        _ => unreachable!("only used with unit enums"),
    }
}

fn enum_from_sql<T: DeserializeOwned>(text: String) -> rusqlite::Result<T> {
    serde_json::from_value(serde_json::Value::String(text.clone())).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            format!("unknown value `{text}`").into(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_apply_once() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.schema_version().unwrap(), MIGRATIONS.len());
        // Running them again is a no-op.
        migrate(&mut store.db()).unwrap();
        assert_eq!(store.schema_version().unwrap(), MIGRATIONS.len());
    }

    #[test]
    fn file_database_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("friday.db");
        let id = Store::open(&path).unwrap().create_conversation("cli").unwrap().id;
        let store = Store::open(&path).unwrap();
        assert!(store.conversation(&id).unwrap().is_some());
    }

    #[test]
    fn newer_databases_are_refused() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", (MIGRATIONS.len() + 1) as i64)
            .unwrap();
        assert!(migrate(&mut conn).is_err());
    }
}
