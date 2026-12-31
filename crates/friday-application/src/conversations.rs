//! Use cases for conversations: list, read, rename and archive. Talking is in [`crate::turns`].

use std::sync::Arc;

use anyhow::{Context, Result};
use friday_domain::ClientSource;
use friday_domain::conversations::{
    Conversation, ConversationId, ConversationQuery, ConversationRepository, StoredMessage,
};
use friday_domain::events::DomainEvent;

use crate::ports::{Clock, EventPublisher};

/// Most conversations one request returns.
const MAX_LIMIT: u32 = 500;

pub struct ConversationService {
    conversations: Arc<dyn ConversationRepository>,
    events: Arc<dyn EventPublisher>,
    clock: Arc<dyn Clock>,
}

impl ConversationService {
    pub fn new(
        conversations: Arc<dyn ConversationRepository>,
        events: Arc<dyn EventPublisher>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            conversations,
            events,
            clock,
        }
    }

    /// Finds a conversation by its full id or a unique prefix of it.
    pub async fn resolve(&self, given: &str) -> Result<ConversationId> {
        let prefix = crate::prefix("conversation", given)?;
        let ids = self.conversations.ids_starting_with(&prefix).await?;
        crate::unique("conversation", given, &ids)
    }

    pub async fn list(&self, mut query: ConversationQuery) -> Result<Vec<Conversation>> {
        query.limit = query.limit.min(MAX_LIMIT);
        self.conversations.list(&query).await
    }

    /// Every conversation that something from `source` was read in, archived ones too.
    pub async fn with_content_of(&self, source: &str) -> Result<Vec<Conversation>> {
        let all = ConversationQuery {
            limit: u32::MAX,
            include_archived: true,
            ..Default::default()
        };
        let mut found = self.conversations.list(&all).await?;
        found.retain(|conversation| conversation.private.includes(source));
        Ok(found)
    }

    /// A conversation with everything said in it.
    pub async fn read(&self, given: &str) -> Result<(Conversation, Vec<StoredMessage>)> {
        let id = self.resolve(given).await?;
        let conversation = self.find(id).await?;
        Ok((conversation, self.conversations.messages(id, 0).await?))
    }

    pub async fn start(&self, source: ClientSource) -> Result<Conversation> {
        let conversation = Conversation::start(source, self.clock.now());
        self.conversations.add(&conversation).await?;
        self.events
            .publish(DomainEvent::ConversationStarted(conversation.clone()));
        Ok(conversation)
    }

    pub async fn rename(&self, given: &str, title: &str) -> Result<Conversation> {
        let now = self.clock.now();
        let renamed = self
            .update(given, |conversation| conversation.rename(title, now))
            .await?;
        self.events.publish(DomainEvent::ConversationRenamed(renamed.clone()));
        Ok(renamed)
    }

    pub async fn set_archived(&self, given: &str, archived: bool) -> Result<Conversation> {
        let changed = self
            .update(given, |conversation| {
                conversation.set_archived(archived);
                Ok(())
            })
            .await?;
        self.events.publish(if archived {
            DomainEvent::ConversationArchived(changed.clone())
        } else {
            DomainEvent::ConversationUnarchived(changed.clone())
        });
        Ok(changed)
    }

    async fn find(&self, id: ConversationId) -> Result<Conversation> {
        self.conversations
            .find(id)
            .await?
            .with_context(|| format!("no conversation `{id}`"))
    }

    async fn update(
        &self,
        given: &str,
        mut edit: impl FnMut(&mut Conversation) -> Result<()> + Send,
    ) -> Result<Conversation> {
        let id = self.resolve(given).await?;
        self.conversations
            .update(id, &mut edit)
            .await?
            .with_context(|| format!("no conversation `{id}`"))
    }
}
