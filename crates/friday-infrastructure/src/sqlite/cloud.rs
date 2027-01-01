//! What goes to the encrypted copy in the cloud, and what stays on this computer
//! (docs/decisions/0047-an-encrypted-copy-in-supabase.md).
//!
//! Migration 20 has three triggers for each copied table. They note which record changed in
//! `cloud_outbox`, in the same transaction, whoever makes the change: the daemon, the CLI on its own, a
//! cascade, or a migration. A table that's added later needs a place in one of the two lists here, and
//! triggers of its own if it's copied. The tests below fail until it has them.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use friday_application::cloud::{Batch, CloudLog, Comparison, Contents, Unsent};
use friday_domain::Timestamp;
use friday_domain::cloud::{
    CloudRecord, CloudState, CopyId, Counts, DataKey, FILE, Head, Identity, Record, Token, Why, WriterId,
};
use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};
use serde_json::{Map, Value, json};

use super::{Database, MIGRATIONS, read, read_optional};
use crate::backups::{Files, NOTES, SETTINGS};
use crate::cloud::place;
use crate::cloud::seal::{Sealer, hash};
use crate::files::{sync_folder, write_private};

/// A table whose records are copied.
pub struct Copied {
    pub table: &'static str,
    /// The primary key, which names a record.
    pub key: &'static [&'static str],
    /// Columns that only mean something on this computer.
    pub left_out: &'static [&'static str],
    /// Which of its records, if not all.
    pub only: Option<&'static str>,
}

const fn whole(table: &'static str, key: &'static [&'static str]) -> Copied {
    Copied {
        table,
        key,
        left_out: &[],
        only: None,
    }
}

pub const COPIED: &[Copied] = &[
    whole("conversations", &["id"]),
    whole("messages", &["conversation_id", "seq"]),
    whole("goals", &["id"]),
    whole("tasks", &["id"]),
    whole("events", &["id"]),
    whole("routines", &["id"]),
    whole("blocks", &["id"]),
    whole("proposals", &["number"]),
    whole("plan_review", &["only"]),
    whole("plan_known", &["item"]),
    whole("audit_log", &["id"]),
    Copied {
        table: "integrations",
        key: &["name"],
        // How reading it went from here. They'd be sent every half an hour, too.
        left_out: &["last_refresh", "problem"],
        // Mail reads the Mail app of this computer.
        only: Some("name <> 'mail'"),
    },
    whole("account_calendars", &["integration", "id"]),
];

/// Tables that stay here, and why.
pub const KEPT: &[(&str, &str)] = &[
    ("mail_account", "an account in this computer's Mail app"),
    ("devices", "a device is paired with one computer"),
    ("push_subscriptions", "belongs to a device that's paired here"),
    ("backup_state", "how the backups of this computer went"),
    ("plan_calendar", "only one computer may write to the calendar"),
    ("block_copies", "goes with plan_calendar"),
    ("cloud_copy", "the copy itself"),
    ("cloud_outbox", "the copy itself"),
    ("cloud_batch", "the copy itself"),
    ("cloud_sent", "the copy itself"),
];

/// A journal of what has to be sent, in the same file as the records, and the records themselves.
pub struct Journal {
    database: Arc<Database>,
    files: Files,
}

/// How many records go in one batch, and about how many bytes.
const MOST_RECORDS: usize = 500;
const MOST_BYTES: usize = 1_000_000;

impl Copied {
    /// Its records, as `kind` and `key` are in the outbox.
    fn keys(&self) -> String {
        let only = self.only.unwrap_or("TRUE");
        let key = self.key.join(", ");
        format!("SELECT '{0}', json_array({key}) FROM {0} WHERE {only}", self.table)
    }

    /// What's in a record now. `None` if it's gone, or stays here.
    fn read(&self, db: &Connection, key: &str) -> Result<Option<Map<String, Value>>> {
        let found: Vec<Value> = serde_json::from_str(key)?;
        let found = found.into_iter().map(|value| match value {
            Value::String(text) => Ok(Sql::Text(text)),
            Value::Number(number) => Ok(Sql::Integer(number.as_i64().context("a key isn't a whole number")?)),
            other => bail!("`{other}` is no key"),
        });
        let found: Vec<Sql> = found.collect::<Result<_>>()?;
        let place: Vec<_> = self.key.iter().map(|column| format!("{column} = ?")).collect();
        let only = self.only.unwrap_or("TRUE");
        let sql = format!("SELECT * FROM {} WHERE {} AND {only}", self.table, place.join(" AND "));
        let mut statement = db.prepare_cached(&sql)?;
        let names: Vec<String> = statement.column_names().map(str::to_string).collect();
        let mut rows = statement.query(params_from_iter(found))?;
        let Some(row) = rows.next()? else { return Ok(None) };
        let mut record = Map::new();
        for (index, name) in names.into_iter().enumerate() {
            if self.left_out.contains(&name.as_str()) {
                continue;
            }
            let value = match row.get_ref(index)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(number) => number.into(),
                ValueRef::Real(number) => number.into(),
                ValueRef::Text(text) => std::str::from_utf8(text)?.into(),
                ValueRef::Blob(_) => bail!("{}.{name} holds bytes, which can't be copied", self.table),
            };
            record.insert(name, value);
        }
        Ok(Some(record))
    }
}

/// Everything that's copied, as it's in the outbox.
fn all_keys() -> String {
    let keys: Vec<_> = COPIED.iter().map(Copied::keys).collect();
    keys.join(" UNION ALL ")
}

fn outbox_is_everything(tx: &Connection) -> Result<()> {
    tx.execute("DELETE FROM cloud_outbox", [])?;
    // One table after the other, so that what's sent first is what others need.
    for copied in COPIED {
        tx.execute(&format!("INSERT INTO cloud_outbox (kind, key) {}", copied.keys()), [])?;
    }
    Ok(())
}

/// By which Friday knows whether a record has changed.
pub fn content(record: &Record) -> Result<[u8; 32]> {
    Ok(hash(&serde_json::to_vec(record)?))
}

/// A change that's still to be sent.
struct Change {
    /// Its place in the outbox. Files aren't in there: they're compared each time.
    number: Option<i64>,
    kind: String,
    key: String,
    /// Missing if it's gone.
    record: Option<Record>,
}

fn file_key(name: &str) -> String {
    Value::from(vec![name]).to_string()
}

impl Journal {
    pub fn new(database: Arc<Database>, files: Files) -> Self {
        Self { database, files }
    }

    fn file(&self, name: &str) -> PathBuf {
        match name {
            SETTINGS => self.files.settings.clone(),
            _ => self.files.data.join(name),
        }
    }

    fn read_file(&self, name: &str) -> Result<Option<Record>> {
        let path = self.file(name);
        let text = match std::fs::read_to_string(&path) {
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            text => text.with_context(|| format!("could not read {}", path.display()))?,
        };
        Ok(Some(Record {
            kind: FILE.into(),
            key: file_key(name),
            row: Map::from_iter([("text".to_string(), text.into())]),
        }))
    }

    /// The files that changed since they were last sent, with what's in them now.
    fn changed_files(&self, db: &Connection) -> Result<Vec<Change>> {
        let mut changes = Vec::new();
        for name in [NOTES, SETTINGS] {
            let (record, key) = (self.read_file(name)?, file_key(name));
            let now = record.as_ref().map(content).transpose()?;
            if now != sent_content(db, FILE, &key)? {
                changes.push(Change {
                    number: None,
                    kind: FILE.into(),
                    key,
                    record,
                });
            }
        }
        Ok(changes)
    }

    /// Everything that's still to be sent, in order, as it is now.
    fn left(&self, db: &Connection) -> Result<Vec<Change>> {
        let mut statement = db.prepare("SELECT change, kind, key FROM cloud_outbox ORDER BY change")?;
        let noted = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        let noted: Vec<(i64, String, String)> = noted.collect::<rusqlite::Result<_>>()?;
        let mut left = Vec::new();
        for (number, kind, key) in noted {
            let copied = COPIED.iter().find(|copied| copied.table == kind);
            let row = copied.map(|copied| copied.read(db, &key)).transpose()?.flatten();
            let record = row.map(|row| Record {
                kind: kind.clone(),
                key: key.clone(),
                row,
            });
            left.push(Change {
                number: Some(number),
                kind,
                key,
                record,
            });
        }
        left.extend(self.changed_files(db)?);
        Ok(left)
    }

    fn prepare(&self, tx: &Transaction<'_>, key: &DataKey, shrink: bool, now: Timestamp) -> Result<Option<Batch>> {
        let record = load(tx)?;
        let identity = record.identity.context("the cloud copy was never begun")?;
        let sealer = Sealer::new(key, identity.copy);
        let (number, token) = (record.number + 1, Token::new());
        let mut writing = Writing::default();

        for change in self.changed_files(tx)? {
            if !shrink || change.record.is_none() {
                writing.add(tx, &sealer, number, change)?;
            }
        }
        let mut statement = tx.prepare("SELECT change, kind, key FROM cloud_outbox ORDER BY change")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            if writing.count >= MOST_RECORDS || writing.bytes >= MOST_BYTES {
                break;
            }
            let (kind, key): (String, String) = (row.get(1)?, row.get(2)?);
            let copied = COPIED.iter().find(|copied| copied.table == kind);
            let copied = copied.with_context(|| format!("there's no table {kind} to copy"))?;
            let row_now = copied.read(tx, &key)?;
            if shrink && row_now.is_some() {
                continue;
            }
            let record = row_now.map(|now| Record {
                kind: kind.clone(),
                key: key.clone(),
                row: now,
            });
            let change = Change {
                number: Some(row.get(0)?),
                kind,
                key,
                record,
            };
            writing.add(tx, &sealer, number, change)?;
        }
        if writing.count == 0 {
            return Ok(None);
        }

        let (counts, fingerprint) = describe(tx, &sealer)?;
        let head = sealer.seal_head(&Head {
            number,
            token: token.to_string(),
            writer: identity.writer.to_string(),
            at: now.to_string(),
            schema: identity.schema,
            friday: env!("CARGO_PKG_VERSION").into(),
            counts,
            fingerprint,
        })?;
        tx.execute(
            "UPDATE cloud_copy SET next_token = ?1, next_head = ?2",
            params![token.to_string(), head],
        )?;
        stored_batch(tx)
    }
}

/// What the user would recognize a record by.
fn label(db: &Connection, change: &Change) -> Result<Option<String>> {
    if change.kind == FILE {
        return Ok(serde_json::from_str::<Vec<String>>(&change.key)?.pop());
    }
    if change.kind == "messages" {
        let conversation = serde_json::from_str::<Vec<Value>>(&change.key)?;
        let conversation = conversation.first().and_then(Value::as_str).unwrap_or_default();
        let sql = "SELECT title FROM conversations WHERE id = ?1";
        let title: Option<Option<String>> = db.query_row(sql, [conversation], |row| row.get(0)).optional()?;
        return Ok(title.flatten());
    }
    let named = |record: &Record| {
        let name = ["title", "name"].iter().find_map(|column| record.row.get(*column));
        name.and_then(Value::as_str).map(str::to_string)
    };
    Ok(change.record.as_ref().and_then(named))
}

/// How many of each kind the copy will have, and the fingerprint of all of it.
fn describe(db: &Connection, sealer: &Sealer) -> Result<(Counts, String)> {
    let mut counts = Counts::new();
    let mut all = sealer.fingerprint();
    let mut statement = db.prepare("SELECT name, number, sealed, kind FROM cloud_sent ORDER BY name")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let (name, sealed): ([u8; 32], [u8; 32]) = (row.get(0)?, row.get(2)?);
        all.add(&name, row.get::<_, i64>(1)? as u64, &sealed);
        *counts.entry(row.get(3)?).or_default() += 1;
    }
    Ok((counts, all.finish()))
}

fn sent_content(db: &Connection, kind: &str, key: &str) -> Result<Option<[u8; 32]>> {
    let sql = "SELECT content FROM cloud_sent WHERE kind = ?1 AND key = ?2";
    Ok(db.query_row(sql, [kind, key], |row| row.get(0)).optional()?)
}

/// A batch while it's put together.
#[derive(Default)]
struct Writing {
    count: usize,
    bytes: usize,
}

impl Writing {
    /// Takes a change out of the outbox, and into the batch if the copy doesn't have it yet.
    fn add(&mut self, tx: &Transaction<'_>, sealer: &Sealer, number: u64, change: Change) -> Result<()> {
        let Change { kind, key, record, .. } = change;
        if let Some(number) = change.number {
            tx.execute("DELETE FROM cloud_outbox WHERE change = ?1", [number])?;
        }
        let now = record.as_ref().map(content).transpose()?;
        if now == sent_content(tx, &kind, &key)? {
            return Ok(());
        }
        let name = sealer.name(&kind, &key);
        let sealed = record.map(|record| sealer.seal(&record, number)).transpose()?;
        let sealed = sealed.map(|(_, sealed)| sealed);
        match (&sealed, now) {
            (Some(sealed), Some(now)) => tx.execute(
                "INSERT INTO cloud_sent (name, kind, key, number, content, sealed, bytes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (name) DO UPDATE SET number = excluded.number, content = excluded.content,
                     sealed = excluded.sealed, bytes = excluded.bytes",
                params![name, kind, key, number as i64, now, hash(sealed), sealed.len() as i64],
            )?,
            _ => tx.execute("DELETE FROM cloud_sent WHERE name = ?1", [name])?,
        };
        self.count += 1;
        self.bytes += sealed.as_ref().map_or(0, Vec::len);
        tx.execute(
            "INSERT INTO cloud_batch (name, kind, key, sealed) VALUES (?1, ?2, ?3, ?4)",
            params![name, kind, key, sealed],
        )?;
        Ok(())
    }
}

/// The batch that's on its way, exactly as it was made.
fn stored_batch(db: &Connection) -> Result<Option<Batch>> {
    let sql = "SELECT token, next_token, next_head, number FROM cloud_copy WHERE next_token IS NOT NULL";
    let found = db.query_row(sql, [], |row| {
        Ok(Batch {
            last: read(row.get(0)?, Token::parse)?,
            token: read(row.get(1)?, Token::parse)?,
            head: row.get(2)?,
            number: row.get::<_, i64>(3)? as u64 + 1,
            records: Vec::new(),
        })
    });
    let Some(mut batch) = found.optional()? else {
        return Ok(None);
    };
    let mut statement = db.prepare("SELECT name, sealed FROM cloud_batch ORDER BY name")?;
    let records = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    batch.records = records.collect::<rusqlite::Result<_>>()?;
    Ok(Some(batch))
}

fn load(db: &Connection) -> Result<CloudRecord> {
    let sql = "SELECT state, why, since, copy, is_whole, schema, writer, epoch, place, number, token, next_token,
             wrapped_key, passphrase_mark, arrived_at, looked_at, bytes, problem, set_aside
         FROM cloud_copy";
    let record = db.query_row(sql, [], |row| {
        let copy: Option<String> = row.get(3)?;
        let identity = match copy {
            None => None,
            Some(copy) => Some(Identity {
                copy: read(copy, CopyId::parse)?,
                schema: row.get(5)?,
                writer: read(row.get(6)?, WriterId::parse)?,
                epoch: row.get::<_, i64>(7)? as u64,
                place: row.get(8)?,
                token: read(row.get(10)?, Token::parse)?,
                next: read_optional(row.get(11)?, Token::parse)?,
                wrapped_key: row.get(12)?,
                passphrase_mark: row.get(13)?,
            }),
        };
        let problem: Option<String> = row.get(17)?;
        Ok(CloudRecord {
            state: read(row.get(0)?, CloudState::parse)?,
            why: read_optional(row.get(1)?, Why::parse)?,
            since: read_optional(row.get(2)?, Timestamp::parse)?,
            identity,
            is_whole: row.get(4)?,
            number: row.get::<_, i64>(9)? as u64,
            arrived_at: read_optional(row.get(14)?, Timestamp::parse)?,
            looked_at: read_optional(row.get(15)?, Timestamp::parse)?,
            bytes: row.get::<_, Option<i64>>(16)?.map(|bytes| bytes as u64),
            problem: problem.and_then(|text| serde_json::from_str(&text).ok()),
            set_aside: row.get(18)?,
        })
    });
    record.context("could not read how the cloud copy is doing")
}

/// Everything but the batch on its way: its token and its head belong to `cloud_batch`.
pub(super) fn save(db: &Connection, record: &CloudRecord) -> Result<()> {
    let identity = record.identity.as_ref();
    let problem = record.problem.as_ref().map(serde_json::to_string).transpose()?;
    let text = |at: Option<Timestamp>| at.map(|at| at.to_string());
    db.execute(
        "UPDATE cloud_copy SET state = ?1, why = ?2, since = ?3, copy = ?4, is_whole = ?5, schema = ?6, writer = ?7,
             epoch = ?8, place = ?9, number = ?10, token = ?11, wrapped_key = ?12, passphrase_mark = ?13,
             arrived_at = ?14, looked_at = ?15, bytes = ?16, problem = ?17, set_aside = ?18",
        params![
            record.state.as_str(),
            record.why.map(Why::as_str),
            text(record.since),
            identity.map(|identity| identity.copy.to_string()),
            record.is_whole,
            identity.map(|identity| identity.schema),
            identity.map(|identity| identity.writer.to_string()),
            identity.map(|identity| identity.epoch as i64),
            identity.map(|identity| &identity.place),
            record.number as i64,
            identity.map(|identity| identity.token.to_string()),
            identity.map(|identity| &identity.wrapped_key),
            identity.map(|identity| &identity.passphrase_mark),
            text(record.arrived_at),
            text(record.looked_at),
            record.bytes.map(|bytes| bytes as i64),
            problem,
            record.set_aside,
        ],
    )?;
    Ok(())
}

const NO_BATCH: &str = "DELETE FROM cloud_batch; UPDATE cloud_copy SET next_token = NULL, next_head = NULL;";

#[async_trait]
impl CloudLog for Journal {
    async fn load(&self) -> Result<CloudRecord> {
        load(&self.database.db())
    }

    async fn save(&self, record: &CloudRecord) -> Result<()> {
        save(&self.database.db(), record)?;
        if record.identity.is_none() {
            // There's no copy that it could belong to.
            let sql = "DELETE FROM cloud_outbox; DELETE FROM cloud_sent;";
            self.database.db().execute_batch(&format!("{sql} {NO_BATCH}"))?;
        }
        Ok(())
    }

    async fn place(&self) -> Result<String> {
        let path = self.database.db().path().map(PathBuf::from);
        tokio::task::spawn_blocking(move || place::of(path.as_deref())).await?
    }

    fn schema(&self) -> u32 {
        MIGRATIONS.len() as u32
    }

    async fn counts(&self) -> Result<Counts> {
        let db = self.database.db();
        let mut counts = Counts::new();
        for copied in COPIED {
            let only = copied.only.unwrap_or("TRUE");
            let sql = format!("SELECT count(*) FROM {} WHERE {only}", copied.table);
            let count: i64 = db.query_row(&sql, [], |row| row.get(0))?;
            if count > 0 {
                counts.insert(copied.table.into(), count as u64);
            }
        }
        Ok(counts)
    }

    async fn begin(&self, identity: &Identity, now: Timestamp) -> Result<()> {
        self.database.write(|tx| {
            let mut record = load(tx)?;
            record.enter(CloudState::On, None, now);
            record.identity = Some(identity.clone());
            (record.is_whole, record.number, record.arrived_at) = (false, 0, None);
            save(tx, &record)?;
            tx.execute_batch(&format!("DELETE FROM cloud_sent; {NO_BATCH}"))?;
            outbox_is_everything(tx)
        })
    }

    async fn resume(&self, now: Timestamp) -> Result<()> {
        self.database.write(|tx| {
            let mut record = load(tx)?;
            record.enter(CloudState::On, None, now);
            save(tx, &record)?;
            outbox_is_everything(tx)?;
            // And what has gone since.
            tx.execute(
                "INSERT OR IGNORE INTO cloud_outbox (kind, key) SELECT kind, key FROM cloud_sent WHERE kind <> ?1",
                [FILE],
            )?;
            Ok(())
        })
    }

    async fn waiting(&self) -> Result<u64> {
        let db = self.database.db();
        let (state, noted): (String, i64) = db.query_row(
            "SELECT state, (SELECT count(*) FROM cloud_outbox) + (SELECT count(*) FROM cloud_batch) FROM cloud_copy",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let files = match state.as_str() {
            "on" | "taken" => self.changed_files(&db)?.len(),
            _ => 0,
        };
        Ok(noted as u64 + files as u64)
    }

    async fn next_batch(&self, key: &DataKey, shrink: bool, now: Timestamp) -> Result<Option<Batch>> {
        self.database.write(|tx| match stored_batch(tx)? {
            Some(batch) => Ok(Some(batch)),
            None => self.prepare(tx, key, shrink, now),
        })
    }

    async fn arrived(&self, token: Token, now: Timestamp) -> Result<()> {
        self.database.write(|tx| {
            let changed = tx.execute(
                "UPDATE cloud_copy SET number = number + 1, token = next_token, looked_at = ?2 WHERE next_token = ?1",
                [token.to_string(), now.to_string()],
            )?;
            // It said so before.
            if changed == 1 {
                tx.execute_batch(NO_BATCH)?;
            }
            Ok(())
        })
    }

    async fn retire(&self, why: Why, now: Timestamp) -> Result<()> {
        self.database.write(|tx| {
            // Nothing could be noted after that.
            tx.execute(
                "INSERT OR IGNORE INTO cloud_outbox (kind, key) SELECT kind, key FROM cloud_batch WHERE kind <> ?1",
                [FILE],
            )?;
            let files = "DELETE FROM cloud_sent WHERE kind = ?1 AND name IN (SELECT name FROM cloud_batch)";
            tx.execute(files, [FILE])?;
            tx.execute_batch(NO_BATCH)?;
            let mut record = load(tx)?;
            record.enter(CloudState::Taken, Some(why), now);
            save(tx, &record)
        })
    }

    async fn compare(&self, mut there: Contents) -> Result<Comparison> {
        let db = self.database.db();
        let mut waiting = HashSet::new();
        let mut statement = db.prepare("SELECT kind, key FROM cloud_outbox UNION SELECT kind, key FROM cloud_batch")?;
        for entry in statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))? {
            waiting.insert(entry?);
        }
        for change in self.changed_files(&db)? {
            waiting.insert((change.kind, change.key));
        }

        let mut result = Comparison::new();
        let mut compare = |kind: String, key: String, here: Option<[u8; 32]>| {
            let compared = result.entry(kind.clone()).or_default();
            let entry = (kind, key);
            let there = there.remove(&entry);
            match (here, there) {
                _ if waiting.contains(&entry) => compared.waiting += 1,
                (Some(here), Some(there)) if here == there => compared.same += 1,
                (Some(_), Some(_)) => compared.different += 1,
                (Some(_), None) => compared.only_here += 1,
                (None, _) => compared.only_there += 1,
            }
        };
        let mut statement = db.prepare(&all_keys())?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let (kind, key): (String, String) = (row.get(0)?, row.get(1)?);
            let copied = COPIED.iter().find(|copied| copied.table == kind);
            let now = copied.context("an unknown table")?.read(&db, &key)?;
            let now = now.map(|row| Record {
                kind: kind.clone(),
                key: key.clone(),
                row,
            });
            compare(kind, key, now.as_ref().map(content).transpose()?);
        }
        for name in [NOTES, SETTINGS] {
            if let Some(record) = self.read_file(name)? {
                let now = content(&record)?;
                compare(record.kind, record.key, Some(now));
            }
        }
        // What's left isn't here.
        for (kind, key) in there.into_keys() {
            let compared = result.entry(kind.clone()).or_default();
            match waiting.contains(&(kind, key)) {
                true => compared.waiting += 1,
                false => compared.only_there += 1,
            }
        }
        Ok(result)
    }

    async fn unsent(&self) -> Result<Vec<Unsent>> {
        let db = self.database.db();
        let mut found: Vec<Unsent> = Vec::new();
        for change in self.left(&db)? {
            let (label, is_deleted) = (label(&db, &change)?, change.record.is_none());
            let same =
                |one: &&mut Unsent| one.kind == change.kind && one.label == label && one.is_deleted == is_deleted;
            match found.iter_mut().find(same) {
                Some(one) => one.count += 1,
                None => found.push(Unsent {
                    kind: change.kind,
                    label,
                    is_deleted,
                    count: 1,
                }),
            }
        }
        Ok(found)
    }

    async fn set_aside(&self, now: Timestamp) -> Result<String> {
        let left = self.left(&self.database.db())?;
        let changes = left.into_iter().map(|change| match change.record {
            Some(record) => json!({"kind": change.kind, "key": change.key, "saved": record.row}),
            None => json!({"kind": change.kind, "key": change.key, "deleted": true}),
        });
        let text = json!({
            "about": "What this computer hadn't sent to Friday's cloud copy when another one took over. Friday \
                doesn't read or delete this file. It isn't encrypted.",
            "written_at": now.to_string(),
            "changes": changes.collect::<Vec<_>>(),
        });
        let name = format!("unsent-{}.json", now.instant().format("%Y%m%dT%H%M%S%3fZ"));
        let path = self.files.data.join(name);
        write_private(&path, &serde_json::to_vec_pretty(&text)?)
            .with_context(|| format!("could not write {}", path.display()))?;
        sync_folder(&self.files.data)?;
        Ok(path.display().to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::*;

    fn names(db: &Connection, sql: &str) -> BTreeSet<String> {
        let mut statement = db.prepare(sql).unwrap();
        let rows = statement.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn outbox(db: &Connection) -> Vec<(String, String)> {
        let mut statement = db
            .prepare("SELECT kind, key FROM cloud_outbox ORDER BY change")
            .unwrap();
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn be(db: &Connection, state: &str) {
        db.execute("UPDATE cloud_copy SET state = ?1", [state]).unwrap();
        db.execute("DELETE FROM cloud_outbox", []).unwrap();
    }

    fn entry(kind: &str, key: &str) -> (String, String) {
        (kind.into(), key.into())
    }

    #[test]
    fn every_table_is_copied_or_kept_on_purpose() {
        let database = Database::open_in_memory().unwrap();
        let db = database.db();
        let all = names(
            &db,
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        );
        let copied = COPIED.iter().map(|copied| copied.table);
        let decided: Vec<_> = copied.chain(KEPT.iter().map(|(table, _)| *table)).collect();
        let listed: BTreeSet<String> = decided.iter().map(|table| table.to_string()).collect();
        assert_eq!(listed.len(), decided.len(), "a table is listed twice");
        assert_eq!(all, listed, "say in sqlite/cloud.rs whether a new table is copied");
    }

    #[test]
    fn every_kind_has_words_for_the_user() {
        let copied = COPIED.iter().map(|copied| copied.table).chain([FILE]);
        let words = friday_domain::cloud::WORDS.iter().map(|(kind, _)| *kind);
        assert_eq!(copied.collect::<BTreeSet<_>>(), words.collect::<BTreeSet<_>>());
    }

    #[test]
    fn the_lists_say_what_the_tables_are_like() {
        let database = Database::open_in_memory().unwrap();
        let db = database.db();
        for copied in COPIED {
            let table = copied.table;
            let key = format!("SELECT name FROM pragma_table_info('{table}') WHERE pk > 0");
            let key = names(&db, &key);
            let listed: BTreeSet<String> = copied.key.iter().map(|column| column.to_string()).collect();
            assert_eq!(key, listed, "the primary key of {table}");
            // They become JSON, which has no bytes.
            let bytes = format!("SELECT name FROM pragma_table_info('{table}') WHERE type NOT IN ('TEXT', 'INTEGER')");
            assert_eq!(names(&db, &bytes), BTreeSet::new(), "{table}");
            // What isn't copied has to be able to be missing.
            let optional = format!("SELECT name FROM pragma_table_info('{table}') WHERE \"notnull\" = 0");
            let optional = names(&db, &optional);
            assert!(copied.left_out.iter().all(|column| optional.contains(*column)));
        }
    }

    /// What the triggers of a table have to be, from the list.
    fn trigger(copied: &Copied, verb: &str, rows: &[&str]) -> String {
        let table = copied.table;
        let keys: Vec<_> = rows
            .iter()
            .map(|row| {
                let columns: Vec<_> = copied.key.iter().map(|column| format!("{row}.{column}")).collect();
                format!("json_array({})", columns.join(", "))
            })
            .collect();
        let only = copied.only.map(|only| format!(" AND {}.{only}", rows.last().unwrap()));
        let entries: Vec<_> = keys.iter().map(|key| format!("SELECT '{table}', {key}")).collect();
        format!(
            "CREATE TRIGGER cloud_{table}_{verb} AFTER {} ON {table}
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken'){}
BEGIN
    DELETE FROM cloud_outbox WHERE kind = '{table}' AND key IN ({});
    INSERT INTO cloud_outbox (kind, key) {};
END",
            verb.to_uppercase(),
            only.unwrap_or_default(),
            keys.join(", "),
            entries.join(" UNION "),
        )
    }

    /// A migration that makes a table again, as SQLite sometimes needs, drops its triggers without a word.
    #[test]
    fn every_copied_table_has_its_triggers_after_all_migrations() {
        let database = Database::open_in_memory().unwrap();
        let db = database.db();
        let mut expected = BTreeSet::from(["cloud_read_only".to_string()]);
        for copied in COPIED {
            for (verb, rows) in [
                ("insert", &["NEW"][..]),
                ("update", &["OLD", "NEW"]),
                ("delete", &["OLD"]),
            ] {
                let name = format!("cloud_{}_{verb}", copied.table);
                let sql: Option<String> = db
                    .query_row(
                        "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?1",
                        [&name],
                        |row| row.get(0),
                    )
                    .ok();
                assert_eq!(sql, Some(trigger(copied, verb, rows)), "{name}");
                expected.insert(name);
            }
        }
        assert_eq!(
            names(&db, "SELECT name FROM sqlite_master WHERE type = 'trigger'"),
            expected
        );
    }

    /// The words after this one in `text`, each time that it comes, in lower case.
    fn after<'a>(text: &'a str, phrase: &'a str) -> impl Iterator<Item = String> + 'a {
        text.split(phrase).skip(1).map(|rest| {
            let rest = rest.trim_start();
            let end = rest.find(|c: char| !c.is_ascii_lowercase() && c != '_');
            rest[..end.unwrap_or(rest.len())].to_string()
        })
    }

    /// The tables that some SQL replaces rows in.
    fn replaced(text: &str) -> Vec<String> {
        let words: Vec<_> = text.split_whitespace().collect();
        let text = words.join(" ").to_lowercase();
        let found = after(&text, "replace into ").chain(after(&text, "update or replace "));
        found.collect()
    }

    fn sources(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path
                    .file_name()
                    .is_none_or(|name| name != "target" && name != "node_modules")
                {
                    sources(&path, found);
                }
            } else if path.extension().is_some_and(|ending| ending == "rs" || ending == "sql") {
                found.push(path);
            }
        }
    }

    /// `INSERT OR REPLACE` deletes the row that's in the way without running its delete trigger, so the
    /// copy would keep it. An upsert (`ON CONFLICT … DO UPDATE`) doesn't.
    #[test]
    fn nothing_replaces_rows_of_a_copied_table() {
        assert_eq!(
            replaced("INSERT OR\n  REPLACE INTO tasks (id) …; update or replace goals SET"),
            ["tasks", "goals"]
        );
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        sources(&workspace.join("crates"), &mut files);
        sources(&workspace.join("apps/desktop/src-tauri"), &mut files);
        assert!(files.len() > 100, "the code wasn't found");
        let mut all = Vec::new();
        for file in files {
            // This one has examples.
            if file.ends_with("sqlite/cloud.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap();
            for table in replaced(&text) {
                let is_copied = COPIED.iter().any(|copied| copied.table == table);
                assert!(!is_copied, "{} replaces rows of {table}", file.display());
                all.push(table);
            }
            let rule = text.to_lowercase().contains("on conflict replace");
            assert!(!rule, "{} has a table that replaces rows", file.display());
        }
        all.sort();
        assert_eq!(
            all,
            ["cloud_copy", "push_subscriptions"],
            "those that are known, so the search works"
        );
    }

    #[test]
    fn a_change_is_noted_with_what_it_takes_along() {
        let database = Database::open_in_memory().unwrap();
        let mut db = database.db();
        let conversation = "INSERT INTO conversations (id, title, source, created_at, updated_at)
             VALUES ('c', 'Exam', 'cli', '', '');
             INSERT INTO messages (conversation_id, seq, role, content, created_at) VALUES ('c', 0, 'user', '[]', '');
             INSERT INTO audit_log (at, conversation_id, tool, input, outcome) VALUES ('', 'c', 'x', '{}', 'ok');";
        db.execute_batch(conversation).unwrap();
        assert_eq!(outbox(&db), [], "it costs nothing while it's off");

        be(&db, "on");
        db.execute_batch("UPDATE conversations SET title = 'a'; UPDATE conversations SET title = 'b';")
            .unwrap();
        assert_eq!(outbox(&db), [entry("conversations", r#"["c"]"#)], "once, however often");
        let change = |db: &Connection| -> i64 {
            db.query_row("SELECT max(change) FROM cloud_outbox", [], |row| row.get(0))
                .unwrap()
        };
        let first = change(&db);
        db.execute("UPDATE conversations SET title = 'c'", []).unwrap();
        assert!(change(&db) > first, "a change during a send is another change");

        be(&db, "on");
        db.execute("DELETE FROM conversations", []).unwrap();
        let mut gone = outbox(&db);
        gone.sort();
        assert_eq!(
            gone,
            [
                entry("audit_log", "[1]"),
                entry("conversations", r#"["c"]"#),
                entry("messages", r#"["c",0]"#),
            ],
            "its messages went with it, and the log lost its link"
        );

        be(&db, "on");
        let tx = db.transaction().unwrap();
        tx.execute("INSERT OR IGNORE INTO plan_known (item) VALUES ('task a')", [])
            .unwrap();
        drop(tx);
        assert_eq!(outbox(&db), [], "what's rolled back never happened");

        // A new key is another record, and the old one is gone.
        db.execute_batch("INSERT INTO plan_known VALUES ('task a'); DELETE FROM cloud_outbox;")
            .unwrap();
        db.execute("UPDATE plan_known SET item = 'task b'", []).unwrap();
        assert_eq!(
            outbox(&db),
            [
                entry("plan_known", r#"["task a"]"#),
                entry("plan_known", r#"["task b"]"#)
            ]
        );

        be(&db, "on");
        db.execute_batch(
            "INSERT INTO integrations (name, connected) VALUES ('mail', 1), ('google', 1);
             INSERT INTO mail_account (integration, id, name, is_outlook) VALUES ('mail', 'x', 'x', 0);
             DELETE FROM integrations WHERE name = 'mail';",
        )
        .unwrap();
        assert_eq!(outbox(&db), [entry("integrations", r#"["google"]"#)], "mail stays here");
    }

    #[test]
    fn once_another_computer_has_taken_over_nothing_copied_can_change() {
        let database = Database::open_in_memory().unwrap();
        let db = database.db();
        let fill = "INSERT INTO goals (id, title, created_at, updated_at) VALUES ('g', 'Pass', '', '');
             INSERT INTO plan_known VALUES ('task a');";
        db.execute_batch(fill).unwrap();
        be(&db, "taken");
        for change in [
            "UPDATE goals SET title = 'x'",
            "DELETE FROM goals",
            "INSERT INTO goals (id, title, created_at, updated_at) VALUES ('h', 'x', '', '')",
            "INSERT OR IGNORE INTO plan_known VALUES ('task b')",
            "INSERT INTO plan_review (only, calls) VALUES (1, 1) ON CONFLICT (only) DO UPDATE SET calls = 1",
        ] {
            let refused = db.execute(change, []).unwrap_err().to_string();
            assert!(
                refused.contains("another computer has taken over"),
                "{change}: {refused}"
            );
        }
        let left: (String, i64, i64) = db
            .query_row(
                "SELECT (SELECT title FROM goals), (SELECT count(*) FROM plan_known), (SELECT calls FROM plan_review)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(left, ("Pass".into(), 1, 0));
        // What belongs to this computer still can.
        db.execute("UPDATE backup_state SET problem = 'x'", []).unwrap();
    }
}
