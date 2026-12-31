//! The audit log.

use anyhow::Result;
use async_trait::async_trait;
use friday_domain::ClientSource;
use friday_domain::audit::{AuditEntry, AuditLog, AuditOutcome, AuditQuery, ToolRecord};
use friday_domain::conversations::ConversationId;
use rusqlite::params;
use serde_json::Value;

use super::{Database, read, read_optional, timestamp};

#[async_trait]
impl AuditLog for Database {
    async fn record(&self, record: &ToolRecord) -> Result<()> {
        self.db().execute(
            "INSERT INTO audit_log (at, conversation_id, tool, input, outcome, detail, source, answered_by)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                record.at.to_string(),
                record.conversation.map(|id| id.to_string()),
                record.tool,
                record.input.to_string(),
                record.outcome.as_str(),
                record.detail(),
                record.source.as_ref().map(ClientSource::as_str),
                record.answered_by.as_ref().map(ClientSource::as_str),
            ],
        )?;
        Ok(())
    }

    async fn list(&self, query: &AuditQuery) -> Result<Vec<AuditEntry>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT id, at, conversation_id, tool, input, outcome, detail, source, answered_by
             FROM audit_log
             WHERE (?1 IS NULL OR id < ?1)
               AND (?2 IS NULL OR conversation_id = ?2)
               AND (?3 IS NULL OR outcome = ?3)
             ORDER BY id DESC LIMIT ?4",
        )?;
        let filters = params![
            query.before,
            query.conversation.map(|id| id.to_string()),
            query.outcome.map(AuditOutcome::as_str),
            query.limit
        ];
        let rows = statement.query_map(filters, |row| {
            let input: String = row.get(4)?;
            let input = serde_json::from_str(&input).unwrap_or(Value::String(input));
            Ok(AuditEntry {
                id: row.get(0)?,
                record: ToolRecord::new(
                    timestamp(row.get(1)?)?,
                    read_optional(row.get(2)?, ConversationId::parse)?,
                    &row.get::<_, String>(3)?,
                    &input,
                    read(row.get(5)?, AuditOutcome::parse)?,
                    row.get::<_, Option<String>>(6)?.as_deref(),
                )
                .from(row.get::<_, Option<String>>(7)?.map(ClientSource::new))
                .answered_by(row.get::<_, Option<String>>(8)?.map(ClientSource::new)),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use friday_domain::conversations::{Conversation, ConversationRepository};
    use friday_domain::{ClientSource, Timestamp};
    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn entries_are_newest_first_filtered_and_paged() {
        let database = Database::open_in_memory().unwrap();
        let now = Timestamp::parse("2027-01-01T00:00:00Z").unwrap();
        let conversation = Conversation::start(ClientSource::new("cli"), now);
        ConversationRepository::add(&database, &conversation).await.unwrap();
        let long = "x".repeat(2000);
        for (id, tool, outcome, detail) in [
            (Some(conversation.id), "save_note", AuditOutcome::Declined, None),
            (None, "read_notes", AuditOutcome::Ok, Some(long.as_str())),
        ] {
            let record = ToolRecord::new(now, id, tool, &json!({"text": "hi"}), outcome, detail)
                .from(Some(ClientSource::new("cli")))
                .answered_by(id.map(|_| ClientSource::new("iPhone")));
            database.record(&record).await.unwrap();
        }
        let list = async |query: AuditQuery| AuditLog::list(&database, &query).await.unwrap();
        let all = AuditQuery {
            limit: 10,
            ..Default::default()
        };
        let entries = list(all.clone()).await;
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].record.tool, "read_notes");
        assert_eq!(entries[0].record.detail().unwrap().len(), 500);
        assert_eq!(entries[1].record.input, json!({"text": "hi"}));
        assert_eq!(entries[1].record.source, Some(ClientSource::new("cli")));
        assert_eq!(entries[1].record.answered_by, Some(ClientSource::new("iPhone")));
        assert_eq!(entries[0].record.answered_by, None);
        let older = AuditQuery {
            before: Some(entries[0].id),
            ..all.clone()
        };
        assert_eq!(list(older).await, entries[1..]);
        let declined = AuditQuery {
            outcome: Some(AuditOutcome::Declined),
            ..all.clone()
        };
        assert_eq!(list(declined).await, entries[1..]);
        let of_conversation = AuditQuery {
            conversation: Some(conversation.id),
            ..all
        };
        assert_eq!(list(of_conversation).await, entries[1..]);
    }
}
