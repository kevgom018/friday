//! **Conversations**: chat threads with Friday, from any client. Messages are only ever
//! added. A long conversation restarts what the model sees, but the transcript keeps
//! everything (docs/decisions/0007-restart-context-instead-of-trimming.md).

use std::collections::BTreeSet;
use std::fmt;

use anyhow::{Result, bail};
use async_trait::async_trait;

use crate::messages::{ContentBlock, Message, Role, is_runtime_context};
use crate::shared::{ClientSource, Timestamp, typed_id};
use crate::work::Edit;

typed_id!(ConversationId);

/// The services whose content is in a conversation, such as `gmail` or `moodle`. What comes
/// from them is private, and may have been written by someone who wants to trick the model.
/// So from then on, anything that could carry it elsewhere needs the user's yes
/// (docs/decisions/0023-private-conversations.md).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrivateSources(BTreeSet<String>);

impl PrivateSources {
    pub fn from(source: &str) -> Self {
        Self(BTreeSet::from([source.to_string()]))
    }

    /// Reads what `Display` wrote.
    pub fn parse(text: &str) -> Self {
        Self(
            text.split(", ")
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .collect(),
        )
    }

    pub fn add(&mut self, others: &Self) {
        self.0.extend(others.0.iter().cloned());
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn includes(&self, source: &str) -> bool {
        self.0.contains(source)
    }

    /// These, without `source`: what would be news to it.
    pub fn except(&self, source: &str) -> Self {
        Self(self.0.iter().filter(|name| *name != source).cloned().collect())
    }
}

impl fmt::Display for PrivateSources {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self.0.iter().map(String::as_str).collect();
        f.write_str(&names.join(", "))
    }
}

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
    /// The first question until the conversation is `named`; `None` until something is said.
    pub title: Option<String>,
    /// Whether the model or the user chose the title. Nobody but the user changes it then.
    pub named: bool,
    pub source: ClientSource,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub archived: bool,
    pub message_count: u32,
    /// Messages before this one are no longer sent to the model.
    pub context_start: u32,
    /// Whose content was ever in it. It only grows: a summary or an answer may still hold it.
    pub private: PrivateSources,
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
            named: false,
            source,
            created_at: now,
            updated_at: now,
            archived: false,
            message_count: 0,
            context_start: 0,
            private: PrivateSources::default(),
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
        self.state.named = true;
        self.state.updated_at = now;
        Ok(())
    }

    /// Takes the model's idea for a title, unless the conversation already has a chosen one
    /// or there's nothing usable in it. Returns whether it did. This isn't activity, so the
    /// conversation keeps its place in the lists.
    pub fn suggest_title(&mut self, suggestion: &str) -> bool {
        if self.state.named {
            return false;
        }
        let Some(title) = tidy_title(suggestion) else {
            return false;
        };
        self.state.title = Some(title);
        self.state.named = true;
        true
    }

    /// Hides it from, or returns it to, the default lists.
    pub fn set_archived(&mut self, archived: bool) {
        self.state.archived = archived;
    }

    /// Adds a finished turn, or what a failed one got done. The first question serves as the title until there's a better one.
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
            self.state.title = first_question(messages);
        }
        self.state.updated_at = now;
    }

    /// Remembers that content from these services is in it now.
    pub fn mark_private(&mut self, sources: &PrivateSources) {
        self.state.private.add(sources);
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

/// Longest title that isn't the user's own, in characters.
const MAX_TITLE: usize = 60;

/// What was said, without tool calls and the runtime context.
fn said(messages: &[Message]) -> impl Iterator<Item = (Role, &str)> {
    messages.iter().flat_map(|message| {
        message.content.iter().filter_map(|block| match block {
            ContentBlock::Text { text } if !is_runtime_context(text) && !text.trim().is_empty() => {
                Some((message.role, text.trim()))
            }
            _ => None,
        })
    })
}

fn first_question(messages: &[Message]) -> Option<String> {
    let (_, text) = said(messages).find(|(role, _)| *role == Role::User)?;
    Some(shorten(text, MAX_TITLE))
}

/// The question that Friday was still working on when its turn failed, if that's how these
/// messages end. A finished turn ends with her words. One that ends with a tool's results has no
/// answer, even if the model thought it was done.
pub fn unfinished_question<'a>(
    messages: impl IntoIterator<Item = &'a Message, IntoIter: DoubleEndedIterator>,
) -> Option<String> {
    let mut latest = messages.into_iter().rev();
    if !latest.next()?.has_tool_results() {
        return None;
    }
    let question = |message: &Message| {
        let (role, text) = said(std::slice::from_ref(message)).next()?;
        (role == Role::User).then(|| text.to_string())
    };
    latest.find_map(question)
}

/// How a conversation began: enough to see what it's about, however long it became.
pub fn opening(messages: &[Message]) -> String {
    const MAX_PARTS: usize = 6;
    const MAX_PART: usize = 1000;
    said(messages)
        .take(MAX_PARTS)
        .map(|(role, text)| {
            let who = match role {
                Role::User => "User",
                Role::Assistant => "Assistant",
            };
            format!("{who}: {}", shorten(text, MAX_PART))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Models like to decorate: `**Title: "Exam prep."**` is just Exam prep.
fn tidy_title(suggestion: &str) -> Option<String> {
    let decoration = ['*', '"', '“', '”', '`', ' '];
    let line = suggestion.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = line.trim_start_matches('#').trim_matches(decoration);
    let line = line.strip_prefix("Title:").unwrap_or(line);
    let line = line.trim_matches(decoration).trim_end_matches('.').trim();
    (!line.is_empty()).then(|| shorten(line, MAX_TITLE))
}

/// On one line, and at most `max` characters long.
fn shorten(text: &str, max: usize) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() <= max {
        return words;
    }
    let cut: String = words.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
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
    /// Removes it and its messages for good. Returns whether it was there.
    async fn delete(&self, id: ConversationId) -> Result<bool>;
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
    fn the_models_title_replaces_the_question_but_never_a_chosen_one() {
        let mut conversation = Conversation::start(ClientSource::new("cli"), now());
        conversation.record_turn(&turn("when is my exam"), "p", now());
        assert!(!conversation.named);
        assert!(!conversation.suggest_title(" \n\"\" "));
        assert_eq!(conversation.title.as_deref(), Some("when is my exam"));
        assert!(conversation.suggest_title("\n**Title: \"Exam date.\"**\nIt fits."));
        assert_eq!(conversation.title.as_deref(), Some("Exam date"));
        assert!(!conversation.suggest_title("Another"));

        let mut renamed = Conversation::start(ClientSource::new("cli"), now());
        renamed.record_turn(&turn("when is my exam"), "p", now());
        renamed.rename("Mine", now()).unwrap();
        assert!(!renamed.suggest_title("Exam date"));
        assert_eq!(renamed.title.as_deref(), Some("Mine"));
    }

    #[test]
    fn titles_keep_what_belongs_to_them() {
        assert_eq!(tidy_title("# Learning C#").as_deref(), Some("Learning C#"));
        let long = tidy_title(&"word ".repeat(40)).unwrap();
        assert!(long.chars().count() <= 60 && long.ends_with('…'));
    }

    #[test]
    fn the_opening_is_what_was_said_first() {
        let messages: Vec<_> = (0..9).flat_map(|_| turn("Plan\nmy week")).collect();
        let opening = opening(&messages);
        assert!(
            opening.starts_with("User: Plan my week\nAssistant: Sure.\n"),
            "{opening}"
        );
        assert_eq!(opening.lines().count(), 6);
    }

    #[test]
    fn a_question_is_unfinished_while_only_tools_have_answered() {
        let results = Message::user(vec![ContentBlock::ToolResult {
            tool_use_id: "t1".into(),
            content: "HI".into(),
            is_error: false,
        }]);
        let mut messages = [turn("One?"), turn(" Two? ")].concat();
        assert_eq!(unfinished_question(&messages), None);
        messages.push(results.clone());
        assert_eq!(unfinished_question(&messages).as_deref(), Some("Two?"));
        // Carried on, and it failed again.
        messages.push(Message::user(vec![text("<context>Local time: later</context>")]));
        messages.push(results);
        assert_eq!(unfinished_question(&messages).as_deref(), Some("Two?"));
        messages.push(Message::assistant(vec![text("Done.")]));
        assert_eq!(unfinished_question(&messages), None);
        assert_eq!(unfinished_question(&[]), None);
    }

    #[test]
    fn a_conversation_never_forgets_its_private_sources() {
        let mut conversation = Conversation::start(ClientSource::new("cli"), now());
        assert!(conversation.private.is_empty());
        conversation.mark_private(&PrivateSources::from("moodle"));
        conversation.mark_private(&PrivateSources::from("gmail"));
        conversation.mark_private(&PrivateSources::default());
        conversation.restart_context();
        assert_eq!(conversation.private.to_string(), "gmail, moodle");
        assert_eq!(PrivateSources::parse("gmail, moodle"), conversation.private);
        assert_eq!(PrivateSources::parse(""), PrivateSources::default());
        assert_eq!(conversation.private.except("moodle").to_string(), "gmail");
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
