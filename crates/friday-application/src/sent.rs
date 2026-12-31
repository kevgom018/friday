//! Messages that were sent already. A phone that loses its connection right after sending can't tell
//! whether the message arrived. So it gives each one a key, and asking again with the same key never
//! starts a second turn.

use std::collections::VecDeque;

use anyhow::Result;
use friday_domain::ClientSource;
use friday_domain::conversations::ConversationId;
use tokio::sync::Mutex;

/// A key is only of use for the minutes after a message was sent.
const REMEMBERED: usize = 200;
const LONGEST_KEY: usize = 64;

struct Sent {
    source: ClientSource,
    key: String,
    conversation: ConversationId,
}

#[derive(Default)]
pub struct SentMessages(Mutex<VecDeque<Sent>>);

/// Where a message belongs.
#[derive(Debug, PartialEq, Eq)]
pub enum Place {
    /// It's new.
    New(ConversationId),
    /// It was sent before, to this conversation.
    Again(ConversationId),
}

impl SentMessages {
    /// Finds the conversation for a message, with `find` if it's new. Two that arrive at once wait for
    /// each other.
    pub async fn place(
        &self,
        source: &ClientSource,
        key: Option<String>,
        find: impl Future<Output = Result<ConversationId>>,
    ) -> Result<Place> {
        let Some(key) = key.filter(|key| (1..=LONGEST_KEY).contains(&key.len())) else {
            return Ok(Place::New(find.await?));
        };
        let mut sent = self.0.lock().await;
        if let Some(before) = sent.iter().find(|sent| sent.key == key && sent.source == *source) {
            return Ok(Place::Again(before.conversation));
        }
        let conversation = find.await?;
        if sent.len() == REMEMBERED {
            sent.pop_front();
        }
        sent.push_back(Sent {
            source: source.clone(),
            key,
            conversation,
        });
        Ok(Place::New(conversation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_key_counts_once_for_each_client() {
        let sent = SentMessages::default();
        let (phone, app) = (ClientSource::new("iPhone"), ClientSource::new("app"));
        let (first, second) = (ConversationId::new(), ConversationId::new());
        let key = || Some("k".to_string());
        assert_eq!(
            sent.place(&phone, key(), async { Ok(first) }).await.unwrap(),
            Place::New(first)
        );
        assert_eq!(
            sent.place(&phone, key(), async { Ok(second) }).await.unwrap(),
            Place::Again(first)
        );
        assert_eq!(
            sent.place(&app, key(), async { Ok(second) }).await.unwrap(),
            Place::New(second)
        );
        assert_eq!(
            sent.place(&phone, None, async { Ok(second) }).await.unwrap(),
            Place::New(second)
        );
        let failed = sent
            .place(&phone, Some("l".into()), async { anyhow::bail!("no such chat") })
            .await;
        assert!(failed.is_err());
        assert_eq!(
            sent.place(&phone, Some("l".into()), async { Ok(second) })
                .await
                .unwrap(),
            Place::New(second)
        );
    }
}
