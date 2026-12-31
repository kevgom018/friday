//! Conversations and their messages.

use anyhow::{Context, Result};
use async_trait::async_trait;
use friday_domain::conversations::{
    Conversation, ConversationId, ConversationQuery, ConversationRepository, ConversationState, PrivateSources,
    StoredMessage,
};
use friday_domain::messages::{ContentBlock, Message, Role};
use friday_domain::work::Edit;
use friday_domain::{ClientSource, Timestamp};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{Database, read, timestamp};

const COLUMNS: &str = "c.id, c.title, c.source, c.created_at, c.updated_at, c.archived, c.context_start, c.named, \
     c.private_sources, \
     (SELECT COALESCE(MAX(seq) + 1, 0) FROM messages m WHERE m.conversation_id = c.id)";

fn conversation(row: &Row<'_>) -> rusqlite::Result<Conversation> {
    Ok(Conversation::restore(ConversationState {
        id: read(row.get(0)?, ConversationId::parse)?,
        title: row.get(1)?,
        source: ClientSource::new(row.get::<_, String>(2)?),
        created_at: timestamp(row.get(3)?)?,
        updated_at: timestamp(row.get(4)?)?,
        archived: row.get(5)?,
        context_start: row.get(6)?,
        named: row.get(7)?,
        private: PrivateSources::parse(&row.get::<_, String>(8)?),
        message_count: row.get(9)?,
    }))
}

fn find(db: &Connection, id: ConversationId) -> Result<Option<Conversation>> {
    let sql = format!("SELECT {COLUMNS} FROM conversations c WHERE c.id = ?1");
    Ok(db.query_row(&sql, [id.to_string()], conversation).optional()?)
}

#[async_trait]
impl ConversationRepository for Database {
    async fn add(&self, conversation: &Conversation) -> Result<()> {
        self.db().execute(
            "INSERT INTO conversations (id, title, source, created_at, updated_at, archived, context_start, named,
                                        private_sources)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                conversation.id.to_string(),
                conversation.title,
                conversation.source.as_str(),
                conversation.created_at.to_string(),
                conversation.updated_at.to_string(),
                conversation.archived,
                conversation.context_start,
                conversation.named,
                conversation.private.to_string(),
            ],
        )?;
        Ok(())
    }

    async fn find(&self, id: ConversationId) -> Result<Option<Conversation>> {
        find(&self.db(), id)
    }

    async fn ids_starting_with(&self, prefix: &str) -> Result<Vec<ConversationId>> {
        let ids = Database::ids_starting_with(self, "conversations", prefix)?;
        ids.iter().map(|id| ConversationId::parse(id)).collect()
    }

    async fn list(&self, query: &ConversationQuery) -> Result<Vec<Conversation>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM conversations c
             WHERE (?1 OR c.archived = 0)
               AND (?2 IS NULL OR c.title LIKE ?2 OR EXISTS (
                     SELECT 1 FROM messages m WHERE m.conversation_id = c.id AND m.content LIKE ?2))
             ORDER BY c.updated_at DESC, c.rowid DESC
             LIMIT ?3"
        );
        let search = query.search.as_ref().map(|text| format!("%{}%", text.trim()));
        let db = self.db();
        let mut statement = db.prepare(&sql)?;
        let rows = statement.query_map(params![query.include_archived, search, query.limit], conversation)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    async fn messages(&self, id: ConversationId, from: u32) -> Result<Vec<StoredMessage>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT seq, role, content, provider, created_at FROM messages
             WHERE conversation_id = ?1 AND seq >= ?2 ORDER BY seq",
        )?;
        let rows = statement.query_map(params![id.to_string(), from], |row| {
            Ok((
                row.get::<_, u32>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                timestamp(row.get(4)?)?,
            ))
        })?;
        let mut messages = Vec::new();
        for row in rows {
            let (seq, role, content, provider, created_at): (u32, String, String, Option<String>, Timestamp) = row?;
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

    async fn update(&self, id: ConversationId, edit: Edit<'_, Conversation>) -> Result<Option<Conversation>> {
        self.write(|tx| {
            let Some(mut conversation) = find(tx, id)? else {
                return Ok(None);
            };
            edit(&mut conversation)?;
            for stored in conversation.take_unsaved() {
                let role = match stored.message.role {
                    Role::User => "user",
                    Role::Assistant => "assistant",
                };
                tx.execute(
                    "INSERT INTO messages (conversation_id, seq, role, content, provider, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        id.to_string(),
                        stored.seq,
                        role,
                        serde_json::to_string(&stored.message.content)?,
                        stored.provider,
                        stored.created_at.to_string(),
                    ],
                )?;
            }
            tx.execute(
                "UPDATE conversations SET title = ?2, updated_at = ?3, archived = ?4, context_start = ?5, named = ?6,
                        private_sources = ?7
                 WHERE id = ?1",
                params![
                    id.to_string(),
                    conversation.title,
                    conversation.updated_at.to_string(),
                    conversation.archived,
                    conversation.context_start,
                    conversation.named,
                    conversation.private.to_string(),
                ],
            )?;
            Ok(Some(conversation))
        })
    }

    async fn delete(&self, id: ConversationId) -> Result<bool> {
        // The schema does the rest: messages go too, and audit entries stay without the link.
        let deleted = self
            .db()
            .execute("DELETE FROM conversations WHERE id = ?1", [id.to_string()])?;
        Ok(deleted > 0)
    }
}

#[cfg(test)]
mod tests {
    use friday_domain::audit::{AuditLog, AuditOutcome, AuditQuery, ToolRecord};

    use super::*;

    fn now() -> Timestamp {
        Timestamp::parse("2027-01-01T00:00:00Z").unwrap()
    }

    async fn saved(database: &Database, question: &str, answer: &str) -> ConversationId {
        let conversation = Conversation::start(ClientSource::new("cli"), now());
        ConversationRepository::add(database, &conversation).await.unwrap();
        record(database, conversation.id, question, answer).await;
        conversation.id
    }

    async fn record(database: &Database, id: ConversationId, question: &str, answer: &str) {
        let text = |text: &str| ContentBlock::Text { text: text.into() };
        let turn = [
            Message::user(vec![text("<context>Local time: now</context>"), text(question)]),
            Message::assistant(vec![text(answer)]),
        ];
        let edit = &mut |conversation: &mut Conversation| {
            conversation.record_turn(&turn, "gemini", now());
            Ok(())
        };
        assert!(database.update(id, edit).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn turns_are_saved_and_the_context_restarts() {
        let database = Database::open_in_memory().unwrap();
        let id = saved(&database, "one", "1").await;
        let restart = &mut |conversation: &mut Conversation| {
            conversation.restart_context();
            Ok(())
        };
        database.update(id, restart).await.unwrap();
        record(&database, id, "two", "2").await;
        let name = &mut |conversation: &mut Conversation| {
            conversation.suggest_title("Counting");
            conversation.mark_private(&PrivateSources::from("moodle"));
            Ok(())
        };
        database.update(id, name).await.unwrap();

        let conversation = ConversationRepository::find(&database, id).await.unwrap().unwrap();
        assert_eq!(
            (conversation.title.as_deref(), conversation.named),
            (Some("Counting"), true)
        );
        assert_eq!((conversation.message_count, conversation.context_start), (4, 2));
        assert_eq!(conversation.private.to_string(), "moodle");
        let messages = database.messages(id, 0).await.unwrap();
        assert_eq!(messages.iter().map(|m| m.seq).collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!(messages[0].provider, None);
        assert_eq!(messages[1].provider.as_deref(), Some("gemini"));
        assert_eq!(database.messages(id, 2).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn listing_searching_and_archiving() {
        let database = Database::open_in_memory().unwrap();
        let exam = saved(&database, "Calculus exam on Friday", "Let's plan.").await;
        let other = saved(&database, "Hi", "Hello!").await;
        let ids = async |query: ConversationQuery| {
            let found = ConversationRepository::list(&database, &query).await.unwrap();
            found.iter().map(|c| c.id).collect::<Vec<_>>()
        };
        let search = |text: &str| ConversationQuery {
            search: Some(text.into()),
            ..Default::default()
        };
        assert_eq!(ids(ConversationQuery::default()).await, [other, exam]);
        assert_eq!(ids(search("calculus")).await, [exam]);
        // Message text matches too, not only titles.
        assert_eq!(ids(search("Hello")).await, [other]);

        let archive = &mut |conversation: &mut Conversation| {
            conversation.set_archived(true);
            Ok(())
        };
        database.update(exam, archive).await.unwrap();
        assert_eq!(ids(ConversationQuery::default()).await, [other]);
        let all = ConversationQuery {
            include_archived: true,
            ..Default::default()
        };
        assert_eq!(ids(all).await.len(), 2);
    }

    #[tokio::test]
    async fn deleting_takes_the_messages_but_not_the_audit_log() {
        let database = Database::open_in_memory().unwrap();
        let id = saved(&database, "Hi", "Hello!").await;
        let other = saved(&database, "Stay", "Sure.").await;
        let input = serde_json::json!({});
        let record = ToolRecord::new(now(), Some(id), "save_note", &input, AuditOutcome::Ok, None);
        AuditLog::record(&database, &record).await.unwrap();

        assert!(ConversationRepository::delete(&database, id).await.unwrap());
        assert!(!ConversationRepository::delete(&database, id).await.unwrap());
        assert!(database.messages(id, 0).await.unwrap().is_empty());
        assert_eq!(database.messages(other, 0).await.unwrap().len(), 2);
        let query = AuditQuery {
            limit: 10,
            before: None,
            conversation: None,
            outcome: None,
        };
        let audit = AuditLog::list(&database, &query).await.unwrap();
        assert_eq!((audit.len(), audit[0].record.conversation), (1, None));
    }

    #[tokio::test]
    async fn prefixes_match_literally() {
        let database = Database::open_in_memory().unwrap();
        let id = saved(&database, "Hi", "Hello!").await;
        let matches = async |prefix: &str| {
            ConversationRepository::ids_starting_with(&database, prefix)
                .await
                .unwrap()
        };
        assert_eq!(matches(&id.to_string()[..8]).await, [id]);
        assert!(matches("%").await.is_empty());
        assert!(matches("zzzz").await.is_empty());
    }

    #[tokio::test]
    async fn a_failed_edit_rolls_back() {
        let database = Database::open_in_memory().unwrap();
        let id = saved(&database, "Hi", "Hello!").await;
        let failing = &mut |conversation: &mut Conversation| {
            conversation.set_archived(true);
            anyhow::bail!("no")
        };
        assert!(database.update(id, failing).await.is_err());
        let conversation = ConversationRepository::find(&database, id).await.unwrap().unwrap();
        assert!(!conversation.archived);
    }

    #[tokio::test]
    async fn file_database_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("friday.db");
        let id = saved(&Database::open(&path).unwrap(), "Hi", "Hello!").await;
        let reopened = Database::open(&path).unwrap();
        assert!(ConversationRepository::find(&reopened, id).await.unwrap().is_some());
    }
}
