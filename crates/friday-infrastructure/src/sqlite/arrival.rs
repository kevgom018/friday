//! Taking over from the cloud copy: its records become a database beside this computer's own, which the
//! next start moves in, like a backup that's restored (`backups/restore.rs`).

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use friday_application::cloud::{Arrival, CloudLanding, Opened};
use friday_domain::Timestamp;
use friday_domain::cloud::{CloudRecord, FILE, Record};
use rusqlite::types::Value as Sql;
use rusqlite::{Connection, params, params_from_iter};
use serde_json::Value;

use super::cloud::{COPIED, content, save};
use super::{MIGRATIONS, migrate};
use crate::backups::restore::{Cause, begin, cancel, make_ready};
use crate::backups::{Files, NOTES, SETTINGS};
use crate::cloud::place;
use crate::{files, settings};

const DATABASE: &str = "friday.db";

/// The folder where the next start looks.
pub struct Landing {
    files: Files,
}

impl Landing {
    pub fn new(files: Files) -> Self {
        Self { files }
    }
}

#[async_trait]
impl CloudLanding for Landing {
    async fn begin(&self, schema: u32) -> Result<Box<dyn Arrival>> {
        let migrations = MIGRATIONS
            .get(..schema as usize)
            .context("the cloud copy is from a newer Friday; update Friday on this computer first")?;
        let stage = begin(&self.files)?;
        let path = stage.join(DATABASE);
        files::create_private(&path)?;
        let conn = Connection::open(&path)?;
        // The records come in the order of their names there, so one may come before the one it belongs to.
        conn.pragma_update(None, "foreign_keys", false)?;
        conn.execute_batch("BEGIN")?;
        for sql in migrations {
            conn.execute_batch(sql)?;
        }
        conn.pragma_update(None, "user_version", i64::from(schema))?;
        // What a migration put in is in the copy too, as it became.
        for copied in COPIED {
            conn.execute(&format!("DELETE FROM {}", copied.table), [])?;
        }
        Ok(Box::new(Landed {
            files: self.files.clone(),
            stage,
            conn: Some(conn),
            is_ready: false,
        }))
    }
}

struct Landed {
    files: Files,
    stage: PathBuf,
    /// Closed before the next start needs the file.
    conn: Option<Connection>,
    is_ready: bool,
}

/// Half of one is of no use, and it isn't encrypted.
impl Drop for Landed {
    fn drop(&mut self) {
        if self.is_ready {
            return;
        }
        self.conn = None;
        if let Err(err) = cancel(&self.files) {
            tracing::warn!("{err:#}");
        }
    }
}

impl Landed {
    fn conn(&mut self) -> Result<&mut Connection> {
        self.conn.as_mut().context("the records were put away already")
    }

    fn write_file(&self, record: &Record) -> Result<()> {
        let [name] = <[String; 1]>::try_from(serde_json::from_str::<Vec<String>>(&record.key)?)
            .map_err(|_| anyhow::anyhow!("a file in the cloud copy has no name"))?;
        let text = record.row.get("text").and_then(Value::as_str);
        let text = text.context("a file in the cloud copy has no text")?;
        match name.as_str() {
            NOTES => files::write_private(&self.stage.join(NOTES), text.as_bytes())?,
            SETTINGS => {
                let here = std::fs::read_to_string(&self.files.settings).unwrap_or_default();
                let text = settings::with_cloud_from(text, &here);
                match text.and_then(|text| settings::parse(&text).map(|_| text)) {
                    Ok(text) => files::write_private(&self.stage.join(SETTINGS), text.as_bytes())?,
                    // As when a backup is restored: then this computer's stay.
                    Err(err) => tracing::warn!("the settings in the cloud copy can't be used here: {err:#}"),
                }
            }
            other => bail!("the cloud copy has a file that this Friday doesn't know ({other}); update Friday first"),
        }
        Ok(())
    }
}

fn insert(conn: &Connection, record: &Record) -> Result<()> {
    // Only names that are in this list get into the SQL.
    let copied = COPIED.iter().find(|copied| copied.table == record.kind);
    let table = copied
        .context("the cloud copy has records that this Friday doesn't know; update Friday first")?
        .table;
    let mut statement = conn.prepare_cached(&format!("SELECT name FROM pragma_table_info('{table}')"))?;
    let known = statement.query_map([], |row| row.get(0))?;
    let known: Vec<String> = known.collect::<rusqlite::Result<_>>()?;
    let mut values = Vec::new();
    for (column, value) in &record.row {
        if !known.contains(column) {
            bail!("the cloud copy's {table} have a column that this Friday doesn't know");
        }
        values.push(match value {
            Value::Null => Sql::Null,
            Value::String(text) => Sql::Text(text.clone()),
            Value::Number(number) => match number.as_i64() {
                Some(whole) => Sql::Integer(whole),
                None => Sql::Real(number.as_f64().context("a number in the cloud copy is too big")?),
            },
            _ => bail!("the cloud copy's {table} have something that can't be in a record"),
        });
    }
    let columns: Vec<_> = record.row.keys().map(String::as_str).collect();
    let places = vec!["?"; columns.len()].join(", ");
    let sql = format!("INSERT INTO {table} ({}) VALUES ({places})", columns.join(", "));
    conn.prepare_cached(&sql)?.execute(params_from_iter(values))?;
    Ok(())
}

#[async_trait]
impl Arrival for Landed {
    fn add(&mut self, opened: Opened) -> Result<()> {
        let Opened {
            record,
            name,
            number,
            sealed,
            bytes,
        } = opened;
        match record.kind.as_str() {
            FILE => self.write_file(&record)?,
            _ => insert(self.conn()?, &record)?,
        }
        // So that this computer goes on with the same copy, and sends only what changes.
        self.conn()?.execute(
            "INSERT INTO cloud_sent (name, kind, key, number, content, sealed, bytes) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![name, record.kind, record.key, number as i64, content(&record)?, sealed, bytes as i64],
        )?;
        Ok(())
    }

    async fn check(&mut self) -> Result<()> {
        let conn = self.conn()?;
        let lost = conn.prepare("PRAGMA foreign_key_check")?.exists([])?;
        if lost {
            bail!("the cloud copy's records don't fit together, so nothing was changed");
        }
        conn.execute_batch("COMMIT")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        migrate(conn)
    }

    async fn finish(mut self: Box<Self>, mut record: CloudRecord, now: Timestamp) -> Result<String> {
        let identity = record.identity.as_mut().context("the cloud copy has no writer")?;
        // It keeps its number on the disk when it's moved.
        identity.place = place::of(Some(&self.stage.join(DATABASE)))?;
        save(self.conn()?, &record)?;
        if let Some(conn) = self.conn.take() {
            conn.close().map_err(|(_, err)| err)?;
        }
        std::fs::File::open(self.stage.join(DATABASE))?.sync_all()?;
        let aside = make_ready(&self.files, Cause::TakeOver, now)?;
        self.is_ready = true;
        Ok(aside.display().to_string())
    }
}
