//! The SQLite database (`paths::database_file()`), which implements every repository.
//!
//! The schema lives in `migrations/`, applied in order and tracked with SQLite's
//! `user_version`. One connection behind a mutex is plenty for one user. The daemon and an
//! in-process CLI can share the file safely (WAL mode, busy timeout). See docs/data-model.md.
//!
//! This is the only main copy. With the cloud copy on, triggers note what changed here, and
//! Friday sends it encrypted to Supabase in the background; she never reads or writes there to answer
//! (docs/decisions/0047-an-encrypted-copy-in-supabase.md). See `cloud.rs`.
//!
//! The repository traits are `async`, as all of Friday's ports are. These methods don't wait for
//! anything: each call is short and never holds the lock across an `.await`.

pub mod arrival;
mod audit;
pub mod backups;
pub mod cloud;
mod conversations;
mod devices;
mod integrations;
mod notifications;
mod plan;
mod schedule;
mod work;

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use anyhow::{Context, Result, bail};
use friday_domain::conversations::PrivateSources;
use friday_domain::{Timestamp, Title};
use rusqlite::{Connection, Transaction, TransactionBehavior};

/// Migrations in order; the database's `user_version` is how many have been applied.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_initial.sql"),
    include_str!("migrations/0002_conversation_names.sql"),
    include_str!("migrations/0003_integrations.sql"),
    include_str!("migrations/0004_private_conversations.sql"),
    include_str!("migrations/0005_imported_tasks.sql"),
    include_str!("migrations/0006_imported_events.sql"),
    include_str!("migrations/0007_event_availability.sql"),
    include_str!("migrations/0008_plan.sql"),
    include_str!("migrations/0009_suggested_tasks.sql"),
    include_str!("migrations/0010_plan_calendar.sql"),
    include_str!("migrations/0011_plan_review.sql"),
    include_str!("migrations/0012_milestones_and_material.sql"),
    include_str!("migrations/0013_task_places.sql"),
    include_str!("migrations/0014_leftovers.sql"),
    include_str!("migrations/0015_account_calendars.sql"),
    include_str!("migrations/0016_backups.sql"),
    include_str!("migrations/0017_devices.sql"),
    include_str!("migrations/0018_push_subscriptions.sql"),
    include_str!("migrations/0019_mail_account.sql"),
    include_str!("migrations/0020_cloud_copy.sql"),
];

pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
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
        backups::copy_before_upgrade(&conn, path).with_context(|| {
            format!(
                "could not copy {} before upgrading it, so nothing was changed",
                path.display()
            )
        })?;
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

    /// Runs `work` in a transaction that takes the write lock first, so what it reads can't
    /// change before it writes, even from another process. An error rolls it back.
    fn write<T>(&self, work: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = work(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    /// Up to two ids in `table` that start with `prefix`.
    fn ids_starting_with(&self, table: &'static str, prefix: &str) -> Result<Vec<String>> {
        let db = self.db();
        let mut statement = db.prepare(&format!(
            "SELECT id FROM {table} WHERE id LIKE ?1 || '%' ESCAPE '\\' LIMIT 2"
        ))?;
        let escaped = prefix.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let ids = statement.query_map([escaped], |row| row.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// Calls this after each change that was saved through this connection. It may not use the database.
    pub fn on_commit(&self, tell: impl Fn() + Send + 'static) -> Result<()> {
        let hook = move || {
            tell();
            // `true` would undo the change.
            false
        };
        let mut db = self.db();
        Ok(db.commit_hook(Some(hook))?)
    }

    pub fn schema_version(&self) -> Result<usize> {
        let version: i64 = self.db().query_row("PRAGMA user_version", [], |row| row.get(0))?;
        Ok(version as usize)
    }
}

fn migrate(conn: &mut Connection) -> Result<()> {
    migrate_to(conn, MIGRATIONS)
}

fn migrate_to(conn: &mut Connection, migrations: &[&str]) -> Result<()> {
    let applied: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let applied = applied as usize;
    if applied > migrations.len() {
        bail!(
            "the database is from a newer Friday (schema {applied}, this build knows {}); update Friday",
            migrations.len()
        );
    }
    for (index, sql) in migrations.iter().enumerate().skip(applied) {
        let tx = conn.transaction()?;
        // After another computer took over, nothing copied may change here. An update of the database has
        // to, and it's no change of the user's, so it isn't noted either.
        let is_read_only = index >= backups::CLOUD as usize
            && tx.query_row("SELECT state = 'taken' FROM cloud_copy", [], |row| row.get(0))?;
        if is_read_only {
            tx.execute("UPDATE cloud_copy SET state = 'off'", [])?;
        }
        tx.execute_batch(sql)
            .with_context(|| format!("migration {} failed", index + 1))?;
        if is_read_only {
            tx.execute("UPDATE cloud_copy SET state = 'taken'", [])?;
        }
        tx.pragma_update(None, "user_version", (index + 1) as i64)?;
        tx.commit()?;
        tracing::info!("database schema upgraded to version {}", index + 1);
    }
    Ok(())
}

/// Turns a column's text into a domain value, inside a `rusqlite` row mapper.
fn read<T>(text: String, parse: impl FnOnce(&str) -> Result<T>) -> rusqlite::Result<T> {
    parse(&text).map_err(|err| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, err.into()))
}

fn read_optional<T>(text: Option<String>, parse: impl FnOnce(&str) -> Result<T>) -> rusqlite::Result<Option<T>> {
    text.map(|text| read(text, parse)).transpose()
}

fn timestamp(text: String) -> rusqlite::Result<Timestamp> {
    read(text, Timestamp::parse)
}

fn private(text: String) -> PrivateSources {
    PrivateSources::parse(&text)
}

fn title(text: String) -> rusqlite::Result<Title> {
    read(text, Title::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_apply_once() {
        let database = Database::open_in_memory().unwrap();
        assert_eq!(database.schema_version().unwrap(), MIGRATIONS.len());
        // Running them again is a no-op.
        migrate(&mut database.db()).unwrap();
        assert_eq!(database.schema_version().unwrap(), MIGRATIONS.len());
    }

    #[test]
    fn a_read_only_database_can_still_be_upgraded() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn.execute_batch(
            "INSERT INTO goals (id, title, created_at, updated_at) VALUES ('g', 'Pass', '', '');
             UPDATE cloud_copy SET state = 'taken';",
        )
        .unwrap();
        let change = "UPDATE goals SET title = 'Pass!'";
        assert!(conn.execute(change, []).is_err());
        let next: Vec<_> = MIGRATIONS.iter().copied().chain([change]).collect();
        migrate_to(&mut conn, &next).unwrap();
        let (title, state, noted): (String, String, i64) = conn
            .query_row(
                "SELECT title, (SELECT state FROM cloud_copy), (SELECT count(*) FROM cloud_outbox) FROM goals",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!((title.as_str(), state.as_str(), noted), ("Pass!", "taken", 0));
    }

    #[test]
    fn events_from_before_friday_could_delete_count_as_hers() {
        let mut conn = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..13] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 13).unwrap();
        conn.pragma_update(None, "foreign_keys", false).unwrap();
        conn.execute_batch(
            "INSERT INTO block_copies (block_id, entry_id, status, starts_at, ends_at, tried_at)
             VALUES ('a', 'event1', 'retired', '', '', ''), ('b', NULL, 'planned', '', '', '');",
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        let ours = |block: &str| -> (bool, Option<String>) {
            let sql = "SELECT ours, removal FROM block_copies WHERE block_id = ?1";
            conn.query_row(sql, [block], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
        };
        assert_eq!(ours("a"), (true, None));
        assert_eq!(ours("b"), (false, None));
    }

    #[test]
    fn older_conversations_keep_titles_the_user_chose() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        let long = "word ".repeat(40);
        let cut = format!("{}…", long[..59].trim_end());
        for (id, title, question) in [
            ("question", "Plan my week", "Plan my week"),
            ("cut", cut.as_str(), long.as_str()),
            ("renamed", "Exam", "Plan my week"),
        ] {
            let content = serde_json::json!([
                {"type": "text", "text": "<context>Local time: now</context>"},
                {"type": "text", "text": question},
            ]);
            conn.execute(
                "INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES (?1, ?2, 'cli', '', '')",
                [id, title],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO messages (conversation_id, seq, role, content, created_at) VALUES (?1, 0, 'user', ?2, '')",
                [id, &content.to_string()],
            )
            .unwrap();
        }
        migrate(&mut conn).unwrap();
        let mut named = conn.prepare("SELECT id FROM conversations WHERE named = 1").unwrap();
        let named: Vec<String> = named
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(named, ["renamed"]);
    }

    #[test]
    fn newer_databases_are_refused() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", (MIGRATIONS.len() + 1) as i64)
            .unwrap();
        assert!(migrate(&mut conn).is_err());
    }
}
