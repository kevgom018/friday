//! Conversations and their messages.

use anyhow::{Context, Result, bail};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Store, new_id, now};
use crate::llm::{ContentBlock, Message, Role, is_runtime_context};

/// A conversation as listed in history views.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConversationSummary {
    pub id: String,
    /// Set from the first message unless renamed; `None` until something is said.
    pub title: Option<String>,
    /// The client that started it: `cli`, `app`, `voice`...
    pub source: String,
    pub created_at: String,
    pub updated_at: String,
    pub archived: bool,
    pub message_count: u32,
}

#[derive(Debug, Clone)]
pub struct ConversationQuery {
    pub limit: u32,
    /// Matches titles and message text, case-insensitively.
    pub search: Option<String>,
    pub include_archived: bool,
    pub source: Option<String>,
}

impl Default for ConversationQuery {
    fn default() -> Self {
        Self {
            limit: 50,
            search: None,
            include_archived: false,
            source: None,
        }
    }
}

/// A message as stored, with its position and metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredMessage {
    pub seq: u32,
    pub message: Message,
    pub provider: Option<String>,
    pub created_at: String,
}

/// One line of a conversation as people see it: runtime context and provider-specific
/// blocks are left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TranscriptItem {
    User {
        seq: u32,
        at: String,
        text: String,
    },
    Assistant {
        seq: u32,
        at: String,
        text: String,
    },
    ToolCall {
        seq: u32,
        at: String,
        id: String,
        tool: String,
        input: Value,
    },
    ToolResult {
        seq: u32,
        at: String,
        tool_use_id: String,
        output: String,
        is_error: bool,
    },
}

/// Flattens stored messages into what a chat view shows.
pub fn transcript(messages: &[StoredMessage]) -> Vec<TranscriptItem> {
    let mut items = Vec::new();
    for stored in messages {
        let (seq, at) = (stored.seq, stored.created_at.clone());
        for block in &stored.message.content {
            let item = match (block, stored.message.role) {
                (ContentBlock::Text { text }, _) if is_runtime_context(text) => continue,
                (ContentBlock::Text { text }, Role::User) => TranscriptItem::User {
                    seq,
                    at: at.clone(),
                    text: text.clone(),
                },
                (ContentBlock::Text { text }, Role::Assistant) => TranscriptItem::Assistant {
                    seq,
                    at: at.clone(),
                    text: text.clone(),
                },
                (ContentBlock::ToolUse { id, name, input }, _) => TranscriptItem::ToolCall {
                    seq,
                    at: at.clone(),
                    id: id.clone(),
                    tool: name.clone(),
                    input: input.clone(),
                },
                (
                    ContentBlock::ToolResult {
                        tool_use_id,
                        content,
                        is_error,
                    },
                    _,
                ) => TranscriptItem::ToolResult {
                    seq,
                    at: at.clone(),
                    tool_use_id: tool_use_id.clone(),
                    output: content.clone(),
                    is_error: *is_error,
                },
                (ContentBlock::Opaque(_), _) => continue,
            };
            items.push(item);
        }
    }
    items
}

const SUMMARY_COLUMNS: &str = "c.id, c.title, c.source, c.created_at, c.updated_at, c.archived, \
     (SELECT COUNT(*) FROM messages m WHERE m.conversation_id = c.id)";

fn summary(row: &Row<'_>) -> rusqlite::Result<ConversationSummary> {
    Ok(ConversationSummary {
        id: row.get(0)?,
        title: row.get(1)?,
        source: row.get(2)?,
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
        archived: row.get(5)?,
        message_count: row.get(6)?,
    })
}

/// A short title from the first thing the user said.
fn title_from(messages: &[Message]) -> Option<String> {
    let text = messages
        .iter()
        .filter(|message| message.role == Role::User)
        .flat_map(|message| &message.content)
        .find_map(|block| match block {
            ContentBlock::Text { text } if !is_runtime_context(text) && !text.trim().is_empty() => Some(text),
            _ => None,
        })?;
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    const MAX: usize = 60;
    if words.chars().count() <= MAX {
        Some(words)
    } else {
        Some(format!(
            "{}…",
            words.chars().take(MAX - 1).collect::<String>().trim_end()
        ))
    }
}

impl Store {
    pub fn create_conversation(&self, source: &str) -> Result<ConversationSummary> {
        let id = new_id();
        let at = now();
        self.db().execute(
            "INSERT INTO conversations (id, source, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![id, source, at],
        )?;
        self.conversation(&id)?.context("the new conversation disappeared")
    }

    pub fn conversation(&self, id: &str) -> Result<Option<ConversationSummary>> {
        let sql = format!("SELECT {SUMMARY_COLUMNS} FROM conversations c WHERE c.id = ?1");
        Ok(self.db().query_row(&sql, [id], summary).optional()?)
    }

    /// Finds a conversation by its full id or a unique prefix of it (as `friday history` shows).
    pub fn resolve_conversation(&self, id_or_prefix: &str) -> Result<String> {
        let prefix = id_or_prefix.trim().to_lowercase();
        if prefix.is_empty() {
            bail!("no conversation id given");
        }
        let db = self.db();
        let mut statement = db.prepare("SELECT id FROM conversations WHERE id LIKE ?1 || '%' ESCAPE '\\' LIMIT 2")?;
        let escaped = prefix.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let ids: Vec<String> = statement
            .query_map([escaped], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        match ids.as_slice() {
            [id] => Ok(id.clone()),
            [] => bail!("no conversation matches `{id_or_prefix}`"),
            _ => bail!("`{id_or_prefix}` matches more than one conversation; give more of the id"),
        }
    }

    /// The most recently active, unarchived conversation, optionally from one source.
    pub fn latest_conversation(&self, source: Option<&str>) -> Result<Option<ConversationSummary>> {
        let query = ConversationQuery {
            limit: 1,
            source: source.map(str::to_string),
            ..Default::default()
        };
        Ok(self.list_conversations(&query)?.into_iter().next())
    }

    /// Newest activity first.
    pub fn list_conversations(&self, query: &ConversationQuery) -> Result<Vec<ConversationSummary>> {
        let sql = format!(
            "SELECT {SUMMARY_COLUMNS} FROM conversations c
             WHERE (?1 OR c.archived = 0)
               AND (?2 IS NULL OR c.source = ?2)
               AND (?3 IS NULL OR c.title LIKE ?3 OR EXISTS (
                     SELECT 1 FROM messages m WHERE m.conversation_id = c.id AND m.content LIKE ?3))
             ORDER BY c.updated_at DESC, c.rowid DESC
             LIMIT ?4"
        );
        let search = query.search.as_ref().map(|text| format!("%{}%", text.trim()));
        let db = self.db();
        let mut statement = db.prepare(&sql)?;
        let rows = statement.query_map(
            params![query.include_archived, query.source, search, query.limit],
            summary,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn rename_conversation(&self, id: &str, title: &str) -> Result<()> {
        let title = title.trim();
        if title.is_empty() {
            bail!("the title is empty");
        }
        let changed = self.db().execute(
            "UPDATE conversations SET title = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, title, now()],
        )?;
        ensure_found(changed, id)
    }

    pub fn set_archived(&self, id: &str, archived: bool) -> Result<()> {
        let changed = self.db().execute(
            "UPDATE conversations SET archived = ?2 WHERE id = ?1",
            params![id, archived],
        )?;
        ensure_found(changed, id)
    }

    /// Every message, for transcripts.
    pub fn messages(&self, id: &str) -> Result<Vec<StoredMessage>> {
        self.messages_from(id, 0)
    }

    /// The messages the model still sees: those from `context_start` on.
    pub fn context_messages(&self, id: &str) -> Result<Vec<Message>> {
        let start: u32 = self
            .db()
            .query_row("SELECT context_start FROM conversations WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?
            .with_context(|| format!("no conversation `{id}`"))?;
        Ok(self
            .messages_from(id, start)?
            .into_iter()
            .map(|stored| stored.message)
            .collect())
    }

    fn messages_from(&self, id: &str, start: u32) -> Result<Vec<StoredMessage>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT seq, role, content, provider, created_at FROM messages
             WHERE conversation_id = ?1 AND seq >= ?2 ORDER BY seq",
        )?;
        let rows = statement.query_map(params![id, start], |row| {
            Ok((
                row.get::<_, u32>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        let mut messages = Vec::new();
        for row in rows {
            let (seq, role, content, provider, created_at) = row?;
            let role = match role.as_str() {
                "user" => Role::User,
                _ => Role::Assistant,
            };
            let content: Vec<ContentBlock> =
                serde_json::from_str(&content).with_context(|| format!("message {seq} of `{id}` is corrupt"))?;
            messages.push(StoredMessage {
                seq,
                message: Message { role, content },
                provider,
                created_at,
            });
        }
        Ok(messages)
    }

    /// Adds a finished turn's messages. Assistant messages record which provider wrote them.
    pub fn append_messages(&self, id: &str, messages: &[Message], provider: &str) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let (next, title): (u32, Option<String>) = tx
            .query_row(
                "SELECT (SELECT COALESCE(MAX(seq) + 1, 0) FROM messages WHERE conversation_id = ?1), title
                 FROM conversations WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .with_context(|| format!("no conversation `{id}`"))?;
        let at = now();
        for (offset, message) in messages.iter().enumerate() {
            let (role, provider) = match message.role {
                Role::User => ("user", None),
                Role::Assistant => ("assistant", Some(provider)),
            };
            tx.execute(
                "INSERT INTO messages (conversation_id, seq, role, content, provider, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    id,
                    next + offset as u32,
                    role,
                    serde_json::to_string(&message.content)?,
                    provider,
                    at
                ],
            )?;
        }
        let title = title.or_else(|| title_from(messages));
        tx.execute(
            "UPDATE conversations SET updated_at = ?2, title = ?3 WHERE id = ?1",
            params![id, at, title],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Stops sending the messages so far to the model, keeping them in the transcript.
    pub fn restart_context(&self, id: &str) -> Result<()> {
        let changed = self.db().execute(
            "UPDATE conversations
             SET context_start = (SELECT COALESCE(MAX(seq) + 1, 0) FROM messages WHERE conversation_id = ?1)
             WHERE id = ?1",
            [id],
        )?;
        ensure_found(changed, id)
    }
}

fn ensure_found(changed: usize, id: &str) -> Result<()> {
    if changed == 0 {
        bail!("no conversation `{id}`");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn text(text: &str) -> ContentBlock {
        ContentBlock::Text { text: text.into() }
    }

    fn turn(question: &str, answer: &str) -> Vec<Message> {
        vec![
            Message::user(vec![text("<context>Local time: now</context>"), text(question)]),
            Message::assistant(vec![text(answer)]),
        ]
    }

    #[test]
    fn turns_are_saved_and_titled() {
        let store = Store::open_in_memory().unwrap();
        let id = store.create_conversation("cli").unwrap().id;
        assert_eq!(store.conversation(&id).unwrap().unwrap().title, None);

        store
            .append_messages(&id, &turn("Plan my   week\nplease", "Sure."), "gemini")
            .unwrap();
        store
            .append_messages(&id, &turn("Thanks", "Anytime."), "gemini")
            .unwrap();

        let summary = store.conversation(&id).unwrap().unwrap();
        assert_eq!(summary.title.as_deref(), Some("Plan my week please"));
        assert_eq!(summary.message_count, 4);
        let messages = store.messages(&id).unwrap();
        assert_eq!(messages.iter().map(|m| m.seq).collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!(messages[1].provider.as_deref(), Some("gemini"));
        assert_eq!(messages[0].provider, None);
        assert_eq!(store.context_messages(&id).unwrap().len(), 4);
    }

    #[test]
    fn restarting_the_context_keeps_the_transcript() {
        let store = Store::open_in_memory().unwrap();
        let id = store.create_conversation("cli").unwrap().id;
        store.append_messages(&id, &turn("one", "1"), "p").unwrap();
        store.restart_context(&id).unwrap();
        store.append_messages(&id, &turn("two", "2"), "p").unwrap();

        assert_eq!(store.messages(&id).unwrap().len(), 4);
        let context = store.context_messages(&id).unwrap();
        assert_eq!(context.len(), 2);
        assert_eq!(context[1].content, vec![text("2")]);
    }

    #[test]
    fn listing_searching_and_archiving() {
        let store = Store::open_in_memory().unwrap();
        let exam = store.create_conversation("cli").unwrap().id;
        store
            .append_messages(&exam, &turn("Calculus exam on Friday", "Let's plan."), "p")
            .unwrap();
        let other = store.create_conversation("app").unwrap().id;
        store.append_messages(&other, &turn("Hi", "Hello!"), "p").unwrap();

        let all = store.list_conversations(&ConversationQuery::default()).unwrap();
        assert_eq!(all.len(), 2);
        let found = store
            .list_conversations(&ConversationQuery {
                search: Some("calculus".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(found.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), [exam.as_str()]);
        // Message text matches too, not only titles.
        let found = store
            .list_conversations(&ConversationQuery {
                search: Some("Hello".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(store.latest_conversation(Some("cli")).unwrap().unwrap().id, exam);

        store.set_archived(&exam, true).unwrap();
        assert_eq!(
            store.list_conversations(&ConversationQuery::default()).unwrap().len(),
            1
        );
        let with_archived = ConversationQuery {
            include_archived: true,
            ..Default::default()
        };
        assert_eq!(store.list_conversations(&with_archived).unwrap().len(), 2);

        store.rename_conversation(&other, "Greetings").unwrap();
        assert_eq!(
            store.conversation(&other).unwrap().unwrap().title.as_deref(),
            Some("Greetings")
        );
        assert!(store.rename_conversation("missing", "x").is_err());
    }

    #[test]
    fn ids_resolve_from_prefixes() {
        let store = Store::open_in_memory().unwrap();
        let id = store.create_conversation("cli").unwrap().id;
        assert_eq!(store.resolve_conversation(&id[..8]).unwrap(), id);
        assert_eq!(store.resolve_conversation(&id.to_uppercase()).unwrap(), id);
        assert!(store.resolve_conversation("zzzz").is_err());
        assert!(store.resolve_conversation("%").is_err());
    }

    #[test]
    fn transcripts_hide_runtime_details() {
        let stored = |seq, message| StoredMessage {
            seq,
            message,
            provider: None,
            created_at: "t".into(),
        };
        let messages = vec![
            stored(
                0,
                Message::user(vec![text("<context>Local time: now</context>"), text("Time?")]),
            ),
            stored(
                1,
                Message::assistant(vec![
                    ContentBlock::Opaque(json!({"type": "thinking"})),
                    ContentBlock::ToolUse {
                        id: "t1".into(),
                        name: "get_current_time".into(),
                        input: json!({}),
                    },
                ]),
            ),
            stored(
                2,
                Message::user(vec![ContentBlock::ToolResult {
                    tool_use_id: "t1".into(),
                    content: "10:00".into(),
                    is_error: false,
                }]),
            ),
            stored(3, Message::assistant(vec![text("It's 10.")])),
        ];
        let items = transcript(&messages);
        assert_eq!(items.len(), 4);
        assert!(matches!(&items[0], TranscriptItem::User { text, .. } if text == "Time?"));
        assert!(matches!(&items[1], TranscriptItem::ToolCall { tool, .. } if tool == "get_current_time"));
        assert!(matches!(&items[2], TranscriptItem::ToolResult { output, .. } if output == "10:00"));
        assert!(matches!(&items[3], TranscriptItem::Assistant { text, .. } if text == "It's 10."));
    }
}
