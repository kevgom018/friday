//! The audit log: a record of every tool call Friday makes, for the desktop app and for
//! answering "what did you do?".

use anyhow::Result;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Store, enum_from_sql, enum_to_sql, now};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditOutcome {
    Ok,
    Error,
    /// The user said no when asked to confirm.
    Declined,
    /// The model asked for a tool that doesn't exist.
    UnknownTool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub id: i64,
    pub at: String,
    pub conversation_id: Option<String>,
    pub tool: String,
    pub input: Value,
    pub outcome: AuditOutcome,
    pub detail: Option<String>,
}

/// How much of a tool's output to keep in the log.
const DETAIL_CHARS: usize = 500;

impl Store {
    pub fn record_tool_call(
        &self,
        conversation_id: Option<&str>,
        tool: &str,
        input: &Value,
        outcome: AuditOutcome,
        detail: Option<&str>,
    ) -> Result<()> {
        let detail = detail.map(|text| text.chars().take(DETAIL_CHARS).collect::<String>());
        self.db().execute(
            "INSERT INTO audit_log (at, conversation_id, tool, input, outcome, detail)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                now(),
                conversation_id,
                tool,
                input.to_string(),
                enum_to_sql(&outcome),
                detail
            ],
        )?;
        Ok(())
    }

    /// Newest first.
    pub fn recent_tool_calls(&self, limit: u32) -> Result<Vec<AuditEntry>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT id, at, conversation_id, tool, input, outcome, detail FROM audit_log
             ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map([limit], |row| {
            let input: String = row.get(4)?;
            Ok(AuditEntry {
                id: row.get(0)?,
                at: row.get(1)?,
                conversation_id: row.get(2)?,
                tool: row.get(3)?,
                input: serde_json::from_str(&input).unwrap_or(Value::String(input)),
                outcome: enum_from_sql(row.get(5)?)?,
                detail: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn tool_calls_are_logged_newest_first() {
        let store = Store::open_in_memory().unwrap();
        let conversation = store.create_conversation("cli").unwrap().id;
        store
            .record_tool_call(
                Some(&conversation),
                "save_note",
                &json!({"text": "hi"}),
                AuditOutcome::Declined,
                None,
            )
            .unwrap();
        let long = "x".repeat(2000);
        store
            .record_tool_call(None, "read_notes", &json!({}), AuditOutcome::Ok, Some(&long))
            .unwrap();

        let entries = store.recent_tool_calls(10).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].tool, "read_notes");
        assert_eq!(entries[0].detail.as_ref().unwrap().len(), DETAIL_CHARS);
        assert_eq!(entries[1].outcome, AuditOutcome::Declined);
        assert_eq!(entries[1].input, json!({"text": "hi"}));
        assert_eq!(entries[1].conversation_id.as_deref(), Some(conversation.as_str()));
    }
}
