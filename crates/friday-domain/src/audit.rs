//! The **audit log**: a permanent record of what Friday did, one entry per tool call. The
//! user's own edits aren't here.

use anyhow::Result;
use async_trait::async_trait;
use serde_json::Value;

use crate::conversations::ConversationId;
use crate::shared::{ClientSource, Timestamp, named_enum};

named_enum!(AuditOutcome {
    Ok = "ok",
    Error = "error",
    /// The user said no when asked to confirm.
    Declined = "declined",
    /// The model asked for a tool that doesn't exist.
    UnknownTool = "unknown_tool",
});

/// How much of a tool's output to keep.
const DETAIL_CHARS: usize = 500;

/// A tool call to record. Entries are never changed afterwards.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolRecord {
    pub at: Timestamp,
    pub conversation: Option<ConversationId>,
    pub tool: String,
    pub input: Value,
    pub outcome: AuditOutcome,
    detail: Option<String>,
    /// Which client it was done for. Missing if nobody asked, or if it isn't known.
    pub source: Option<ClientSource>,
    /// Which client the user said yes or no on, when Friday had to ask.
    pub answered_by: Option<ClientSource>,
}

impl ToolRecord {
    pub fn new(
        at: Timestamp,
        conversation: Option<ConversationId>,
        tool: &str,
        input: &Value,
        outcome: AuditOutcome,
        detail: Option<&str>,
    ) -> Self {
        Self {
            at,
            conversation,
            tool: tool.to_string(),
            input: input.clone(),
            outcome,
            detail: detail.map(|text| text.chars().take(DETAIL_CHARS).collect()),
            source: None,
            answered_by: None,
        }
    }

    pub fn from(self, source: Option<ClientSource>) -> Self {
        Self { source, ..self }
    }

    pub fn answered_by(self, answered_by: Option<ClientSource>) -> Self {
        Self { answered_by, ..self }
    }

    /// The error message, or the start of the output.
    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }
}

/// A saved record. Ids grow with time.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditEntry {
    pub id: i64,
    pub record: ToolRecord,
}

#[derive(Debug, Clone, Default)]
pub struct AuditQuery {
    pub limit: u32,
    /// Only entries older than this one, for the next page.
    pub before: Option<i64>,
    pub conversation: Option<ConversationId>,
    pub outcome: Option<AuditOutcome>,
}

#[async_trait]
pub trait AuditLog: Send + Sync {
    async fn record(&self, record: &ToolRecord) -> Result<()>;
    /// Newest first.
    async fn list(&self, query: &AuditQuery) -> Result<Vec<AuditEntry>>;
}
