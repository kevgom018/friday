//! Copies of the whole database, and how the last backup went.

use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::NaiveDate;
use friday_domain::Timestamp;
use friday_domain::backups::{BackupLog, BackupRecord};
use rusqlite::backup::Backup;
use rusqlite::{Connection, params};

use super::{Database, MIGRATIONS, read_optional};

/// What a backup leaves out. The plan's copy in Google Calendar has to be turned on again after
/// restoring, or an old plan would overwrite what's there now. Devices have to be paired again, or one
/// that was revoked since would be let in.
const LEFT_OUT: &str = "DELETE FROM plan_calendar; DELETE FROM push_subscriptions; DELETE FROM devices;
    UPDATE backup_state SET night = NULL, made_at = NULL, problem = NULL;";

/// The copy in the cloud may be newer than what's restored later, so the user is asked before anything
/// is sent.
const CLOUD_ASKS: &str = "DELETE FROM cloud_outbox; DELETE FROM cloud_batch; DELETE FROM cloud_sent;
    INSERT OR REPLACE INTO cloud_copy (only, state, why)
        SELECT 1, iif(state = 'off', 'off', 'asks'), iif(state = 'off', NULL, 'restored') FROM cloud_copy;";

/// The schema that the cloud copy came with.
pub(super) const CLOUD: i64 = 20;

/// Copies from before an upgrade that are kept.
const KEPT_COPIES: usize = 2;

/// What's in a copy, for the user to recognize it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counts {
    pub schema: usize,
    pub conversations: u32,
    pub tasks: u32,
    pub events: u32,
}

/// Copies everything, page by page, as one moment in time.
fn copy(from: &Connection, to: &mut Connection) -> Result<()> {
    let copying = Backup::new(from, to)?;
    copying.run_to_completion(c_int::MAX, Duration::from_millis(50), None)?;
    Ok(())
}

impl Database {
    /// The database as the bytes of a file, without what a backup leaves out. It only ever exists in
    /// memory.
    pub fn snapshot(&self) -> Result<Vec<u8>> {
        let mut memory = Connection::open_in_memory()?;
        copy(&self.db(), &mut memory)?;
        // SQLite may use a file of its own while it tidies up, and this isn't to be on the disk.
        memory.pragma_update(None, "temp_store", "MEMORY")?;
        // What's deleted would stay in the free pages without VACUUM.
        memory.execute_batch(&format!("{LEFT_OUT} {CLOUD_ASKS} VACUUM;"))?;
        Ok(memory.serialize("main")?.to_vec())
    }
}

/// Whether the cloud copy is in use in the database in this file, which nobody has open. An old one
/// doesn't know of it yet.
pub fn has_cloud_copy(path: &Path) -> Result<bool> {
    let conn = Connection::open(path).with_context(|| format!("could not open {}", path.display()))?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version < CLOUD {
        return Ok(false);
    }
    Ok(conn.query_row("SELECT state <> 'off' FROM cloud_copy", [], |row| row.get(0))?)
}

impl Database {
    /// This was restored on a computer that kept a cloud copy, though the backup knows nothing of it: the
    /// user decides what happens to it.
    pub fn ask_about_cloud(&self) -> Result<()> {
        let sql = "UPDATE cloud_copy SET state = 'asks', why = 'restored' WHERE state = 'off'";
        self.db().execute(sql, [])?;
        Ok(())
    }
}

/// Checks the bytes of a database from top to bottom, and that this Friday can use it.
pub fn inspect(database: &[u8]) -> Result<Counts> {
    let mut conn = Connection::open_in_memory()?;
    conn.deserialize_read_exact("main", database, database.len(), true)
        .context("it holds no database")?;
    let state: String = conn
        .query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))
        .context("its database is damaged")?;
    if state != "ok" {
        bail!("its database is damaged: {state}");
    }
    let schema: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let schema = schema as usize;
    if schema == 0 || schema > MIGRATIONS.len() {
        bail!(
            "it's from a newer Friday (schema {schema}, this one knows {}); update Friday first",
            MIGRATIONS.len()
        );
    }
    let count = |table: &str| conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row.get(0));
    Ok(Counts {
        schema,
        conversations: count("conversations")?,
        tasks: count("tasks")?,
        events: count("events")?,
    })
}

fn copies_of(path: &Path) -> Result<Vec<(usize, PathBuf)>> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|name| name.to_str())) else {
        return Ok(Vec::new());
    };
    let mut copies = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let version = entry.file_name().to_str().and_then(|file| {
            let version = file.strip_prefix(name)?.strip_prefix(".before-")?;
            version.parse().ok()
        });
        copies.extend(version.map(|version| (version, entry.path())));
    }
    copies.sort_unstable();
    Ok(copies)
}

/// Copies the file before the schema changes, right beside it and with the same protection, and keeps
/// the last two. An upgrade that goes wrong then costs nothing.
pub(super) fn copy_before_upgrade(conn: &Connection, path: &Path) -> Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    // Nothing to lose yet, or nothing to do.
    if version == 0 || version as usize >= MIGRATIONS.len() {
        return Ok(());
    }
    let named = |ending: String| {
        let mut name = path.as_os_str().to_owned();
        name.push(ending);
        PathBuf::from(name)
    };
    let next = version as usize + 1;
    let (draft, copied) = (named(".before.part".into()), named(format!(".before-{next}")));
    let _ = std::fs::remove_file(&draft);
    crate::files::create_private(&draft)?;
    let mut to = Connection::open(&draft)?;
    copy(conn, &mut to)?;
    if version >= CLOUD {
        to.execute_batch(CLOUD_ASKS)?;
    }
    to.close().map_err(|(_, err)| err)?;
    std::fs::File::open(&draft)?.sync_all()?;
    std::fs::rename(&draft, &copied)?;
    tracing::info!("copied the database to {} before upgrading it", copied.display());
    let copies = copies_of(path)?;
    let too_many = copies.len().saturating_sub(KEPT_COPIES);
    for (_, old) in &copies[..too_many] {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

#[async_trait]
impl BackupLog for Database {
    async fn load(&self) -> Result<BackupRecord> {
        let sql = "SELECT night, made_at, problem FROM backup_state";
        let date = |text: &str| Ok(text.parse::<NaiveDate>()?);
        Ok(self.db().query_row(sql, [], |row| {
            Ok(BackupRecord {
                night: read_optional(row.get(0)?, date)?,
                made_at: read_optional(row.get(1)?, Timestamp::parse)?,
                problem: row.get(2)?,
            })
        })?)
    }

    async fn save(&self, record: &BackupRecord) -> Result<()> {
        self.db().execute(
            "UPDATE backup_state SET night = ?1, made_at = ?2, problem = ?3",
            params![
                record.night.map(|night| night.to_string()),
                record.made_at.map(|at| at.to_string()),
                record.problem,
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_snapshot_is_whole_and_leaves_out_the_calendar() {
        let dir = tempfile::tempdir().unwrap();
        let database = Database::open(&dir.path().join("friday.db")).unwrap();
        database
            .db()
            .execute_batch(
                "INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES ('a', 'Exam', 'cli', '', '');
                 INSERT INTO plan_calendar (only, calendar_id) VALUES (1, 'the-calendar-of-the-plan');",
            )
            .unwrap();
        let record = BackupRecord {
            night: Some(NaiveDate::from_ymd_opt(2027, 1, 11).unwrap()),
            made_at: Some(Timestamp::parse("2027-01-12T07:00:00Z").unwrap()),
            problem: Some("x".into()),
        };
        database.save(&record).await.unwrap();
        assert_eq!(database.load().await.unwrap(), record);

        let bytes = database.snapshot().unwrap();
        let counts = inspect(&bytes).unwrap();
        assert_eq!((counts.schema, counts.conversations), (MIGRATIONS.len(), 1));
        let has = |text: &str| bytes.windows(text.len()).any(|window| window == text.as_bytes());
        assert!(has("Exam") && !has("the-calendar-of-the-plan"));

        // It opens as a file too, and nothing changed in the original.
        let restored = dir.path().join("restored.db");
        std::fs::write(&restored, &bytes).unwrap();
        let restored = Database::open(&restored).unwrap();
        assert_eq!(restored.load().await.unwrap(), BackupRecord::default());
        assert_eq!(database.load().await.unwrap(), record);
    }

    #[test]
    fn a_snapshot_asks_before_it_touches_the_copy_in_the_cloud() {
        let database = Database::open_in_memory().unwrap();
        let restored = |database: &Database| -> (String, Option<String>, i64, i64) {
            let bytes = database.snapshot().unwrap();
            let mut conn = Connection::open_in_memory().unwrap();
            conn.deserialize_read_exact("main", bytes.as_slice(), bytes.len(), true)
                .unwrap();
            let sql = "SELECT state, why, writer IS NULL AND token IS NULL AND wrapped_key IS NULL,
                 (SELECT count(*) FROM cloud_outbox) + (SELECT count(*) FROM cloud_sent)
                     + (SELECT count(*) FROM cloud_batch) FROM cloud_copy";
            conn.query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
                .unwrap()
        };
        assert_eq!(restored(&database), ("off".into(), None, 1, 0));
        let fill = "UPDATE cloud_copy SET writer = 'w', token = 't', wrapped_key = x'00', state = 'on';
             INSERT INTO plan_known VALUES ('task a');
             INSERT INTO cloud_batch (name, kind, key) VALUES (x'00', 'tasks', '[]');
             INSERT INTO cloud_sent VALUES (x'00', 'tasks', '[]', 1, x'00', x'00', 1);";
        database.db().execute_batch(fill).unwrap();
        for state in ["on", "asks", "taken"] {
            let sql = "UPDATE cloud_copy SET state = ?1";
            database.db().execute(sql, [state]).unwrap();
            assert_eq!(
                restored(&database),
                ("asks".into(), Some("restored".into()), 1, 0),
                "{state}"
            );
        }
    }

    #[test]
    fn damaged_and_newer_databases_are_refused() {
        assert!(inspect(b"not a database").is_err());
        let database = Database::open_in_memory().unwrap();
        let mut bytes = database.snapshot().unwrap();
        // The pages after the first one, which has the header.
        bytes[4096..12288].fill(7);
        assert!(inspect(&bytes).is_err());
        let next = (MIGRATIONS.len() + 1) as i64;
        database.db().pragma_update(None, "user_version", next).unwrap();
        let newer = inspect(&database.snapshot().unwrap()).unwrap_err();
        assert!(newer.to_string().contains("newer Friday"), "{newer}");
    }

    #[test]
    fn an_upgrade_leaves_a_copy_of_the_database_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("friday.db");
        drop(Database::open(&path).unwrap());
        assert!(copies_of(&path).unwrap().is_empty(), "a new one has nothing to lose");

        let old = dir.path().join("old.db");
        let conn = Connection::open(&old).unwrap();
        for sql in &MIGRATIONS[..13] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 13).unwrap();
        drop(conn);
        for earlier in [
            "old.db.before-3",
            "old.db.before-12",
            "old.db.before-notes",
            "older.db.before-1",
        ] {
            std::fs::write(dir.path().join(earlier), "").unwrap();
        }
        drop(Database::open(&old).unwrap());
        let copies = copies_of(&old).unwrap();
        let versions: Vec<_> = copies.iter().map(|(version, _)| *version).collect();
        assert_eq!(versions, [12, 14], "the last two");
        assert!(dir.path().join("old.db.before-notes").exists());
        let copy = Connection::open(&copies[1].1).unwrap();
        let version: i64 = copy.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        assert_eq!(version, 13);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&copies[1].1).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
