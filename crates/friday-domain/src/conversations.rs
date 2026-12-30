//! **Conversations**: chat threads with Friday, from any client. Messages are only ever
//! added. A long conversation restarts what the model sees, but the transcript keeps
//! everything (docs/decisions/0007-restart-context-instead-of-trimming.md).

use anyhow::{Result, bail};
use async_trait::async_trait;

use crate::messages::{ContentBlock, Message, Role, is_runtime_context};
use crate::shared::{ClientSource, Timestamp, typed_id};
use crate::work::Edit;

typed_id!(ConversationId);

/// A message with its position and metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredMessage {
    pub seq: u32,
    pub message: Message,
    /// The provider that wrote an assistant message.
    pub provider: Option<String>,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conversation {
    state: ConversationState,
    /// Added since loading, for the repository to save.
    unsaved: Vec<StoredMessage>,
}

/// Everything about a conversation except its messages, which are loaded separately because
/// there can be many.
#[derive(Debug, Clone, PartialEq)]
pub struct ConversationState {
    pub id: ConversationId,
    /// Set from the first message unless renamed; `None` until something is said.
    pub title: Option<String>,
    pub source: ClientSource,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub archived: bool,
    pub message_count: u32,
    /// Messages before this one are no longer sent to the model.
    pub context_start: u32,
}

impl std::ops::Deref for Conversation {
    type Target = ConversationState;
    fn deref(&self) -> &ConversationState {
        &self.state
    }
}

impl Conversation {
    pub fn start(source: ClientSource, now: Timestamp) -> Self {
        Self::restore(ConversationState {
            id: ConversationId::new(),
            title: None,
            source,
            created_at: now,
            updated_at: now,
            archived: false,
            message_count: 0,
            context_start: 0,
        })
    }

    /// Rebuilds a saved conversation. Only repositories should call this.
    pub fn restore(state: ConversationState) -> Self {
        Self {
            state,
            unsaved: Vec::new(),
        }
    }

    pub fn rename(&mut self, title: &str, now: Timestamp) -> Result<()> {
        let title = title.trim();
        if title.is_empty() {
            bail!("the title is empty");
        }
        self.state.title = Some(title.to_string());
        self.state.updated_at = now;
        Ok(())
    }

    /// Hides it from, or returns it to, the default lists.
    pub fn set_archived(&mut self, archived: bool) {
        self.state.archived = archived;
    }

    /// Adds a finished turn. The first one also names the conversation.
    pub fn record_turn(&mut self, messages: &[Message], provider: &str, now: Timestamp) {
        for message in messages {
            self.unsaved.push(StoredMessage {
                seq: self.state.message_count,
                message: message.clone(),
                provider: (message.role == Role::Assistant).then(|| provider.to_string()),
                created_at: now,
            });
            self.state.message_count += 1;
        }
        if self.state.title.is_none() {
            self.state.title = title_from(messages);
        }
        self.state.updated_at = now;
    }

    /// How many messages the model still sees.
    pub fn context_length(&self) -> usize {
        (self.state.message_count - self.state.context_start) as usize
    }

    /// Stops sending the messages so far to the model, keeping them in the transcript.
    pub fn restart_context(&mut self) {
        self.state.context_start = self.state.message_count;
    }

    /// Hands the repository what it has to save.
    pub fn take_unsaved(&mut self) -> Vec<StoredMessage> {
        std::mem::take(&mut self.unsaved)
    }
}

/// A short title from the first thing the user said.
fn title_from(messages: &[Message]) -> Option<String> {
    const MAX: usize = 60;
    let text = messages
        .iter()
        .filter(|message| message.role == Role::User)
        .flat_map(|message| &message.content)
        .find_map(|block| match block {
            ContentBlock::Text { text } if !is_runtime_context(text) && !text.trim().is_empty() => Some(text),
            _ => None,
        })?;
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() <= MAX {
        return Some(words);
    }
    let cut: String = words.chars().take(MAX - 1).collect();
    Some(format!("{}…", cut.trim_end()))
}

#[derive(Debug, Clone)]
pub struct ConversationQuery {
    pub limit: u32,
    /// Matches titles and message text, case-insensitively.
    pub search: Option<String>,
    pub include_archived: bool,
}

impl Default for ConversationQuery {
    fn default() -> Self {
        Self {
            limit: 50,
            search: None,
            include_archived: false,
        }
    }
}

/// Where conversations are kept. Implemented by `friday-infrastructure`.
#[async_trait]
pub trait ConversationRepository: Send + Sync {
    async fn add(&self, conversation: &Conversation) -> Result<()>;
    async fn find(&self, id: ConversationId) -> Result<Option<Conversation>>;
    /// Up to two ids that start with `prefix`: enough to tell unique from ambiguous.
    async fn ids_starting_with(&self, prefix: &str) -> Result<Vec<ConversationId>>;
    /// Newest activity first.
    async fn list(&self, query: &ConversationQuery) -> Result<Vec<Conversation>>;
    /// Messages from number `from` on, in order.
    async fn messages(&self, id: ConversationId, from: u32) -> Result<Vec<StoredMessage>>;
    /// Loads, edits and saves (with any new messages) in one transaction. `None` if there's
    /// no such conversation.
    async fn update(&self, id: ConversationId, edit: Edit<'_, Conversation>) -> Result<Option<Conversation>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> ContentBlock {
        ContentBlock::Text { text: text.into() }
    }

    fn turn(question: &str) -> Vec<Message> {
        vec![
            Message::user(vec![text("<context>Local time: now</context>"), text(question)]),
            Message::assistant(vec![text("Sure.")]),
        ]
    }

    fn now() -> Timestamp {
        Timestamp::parse("2027-01-01T00:00:00Z").unwrap()
    }

    #[test]
    fn turns_number_messages_and_name_the_conversation() {
        let mut conversation = Conversation::start(ClientSource::new("cli"), now());
        conversation.record_turn(&turn("Plan my   week\nplease"), "gemini", now());
        conversation.record_turn(&turn("Thanks"), "gemini", now());
        assert_eq!(conversation.title.as_deref(), Some("Plan my week please"));
        let unsaved = conversation.take_unsaved();
        assert_eq!(unsaved.iter().map(|m| m.seq).collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!(unsaved[0].provider, None);
        assert_eq!(unsaved[1].provider.as_deref(), Some("gemini"));
        assert!(conversation.take_unsaved().is_empty());
    }

    #[test]
    fn long_titles_are_cut_and_renames_stick() {
        let mut conversation = Conversation::start(ClientSource::new("cli"), now());
        conversation.record_turn(&turn(&"word ".repeat(40)), "p", now());
        let title = conversation.title.clone().unwrap();
        assert!(title.chars().count() <= 60 && title.ends_with('…'));
        conversation.rename(" Exam ", now()).unwrap();
        conversation.record_turn(&turn("more"), "p", now());
        assert_eq!(conversation.title.as_deref(), Some("Exam"));
        assert!(conversation.rename("  ", now()).is_err());
    }

    #[test]
    fn restarting_the_context_keeps_the_count() {
        let mut conversation = Conversation::start(ClientSource::new("cli"), now());
        conversation.record_turn(&turn("one"), "p", now());
        conversation.restart_context();
        assert_eq!(conversation.context_length(), 0);
        conversation.record_turn(&turn("two"), "p", now());
        assert_eq!((conversation.context_length(), conversation.message_count), (2, 4));
    }
}
