//! The use case at the heart of Friday: say something in a conversation. Turns in one
//! conversation run one at a time; different conversations run in parallel. A turn belongs
//! to its conversation, not to the client that started it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, Result, bail};
use friday_domain::ClientSource;
use friday_domain::conversations::{ConversationId, ConversationRepository};
use friday_domain::events::DomainEvent;
use tokio_util::sync::CancellationToken;

use crate::agent::{Agent, Stopped, TurnObserver};
use crate::ports::{Clock, EventPublisher};

/// What a conversation is working on right now.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveTurn {
    pub text: String,
    pub source: ClientSource,
}

/// One per conversation that has seen a turn.
#[derive(Default)]
struct Lane {
    /// Held by the running turn, so the next one waits.
    busy: Arc<tokio::sync::Mutex<()>>,
    active: Option<ActiveTurn>,
    /// The running turn's token and those of turns waiting behind it.
    stops: Vec<(u64, CancellationToken)>,
    next_ticket: u64,
}

impl Lane {
    /// Joins the lane. The ticket is for leaving it.
    fn enter(&mut self, stop: CancellationToken) -> u64 {
        self.next_ticket += 1;
        self.stops.push((self.next_ticket, stop));
        self.next_ticket
    }
}

pub struct TurnService {
    conversations: Arc<dyn ConversationRepository>,
    events: Arc<dyn EventPublisher>,
    clock: Arc<dyn Clock>,
    lanes: Mutex<HashMap<ConversationId, Lane>>,
}

impl TurnService {
    pub fn new(
        conversations: Arc<dyn ConversationRepository>,
        events: Arc<dyn EventPublisher>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            conversations,
            events,
            clock,
            lanes: Mutex::new(HashMap::new()),
        }
    }

    fn lanes(&self) -> MutexGuard<'_, HashMap<ConversationId, Lane>> {
        self.lanes.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn active(&self, conversation: ConversationId) -> Option<ActiveTurn> {
        self.lanes().get(&conversation)?.active.clone()
    }

    /// Stops the conversation's running turn and any waiting behind it.
    pub fn stop(&self, conversation: ConversationId) -> Result<()> {
        let lanes = self.lanes();
        let stops = lanes.get(&conversation).map(|lane| &lane.stops[..]).unwrap_or_default();
        if stops.is_empty() {
            bail!("nothing is running in this conversation");
        }
        for (_, stop) in stops {
            stop.cancel();
        }
        Ok(())
    }

    /// Deletes a conversation for good. Not while Friday works in it: the turn would have
    /// nowhere to go, and the audit log would lose track of what it did.
    pub async fn delete_conversation(&self, id: ConversationId) -> Result<()> {
        let (_registered, _running) = {
            let mut lanes = self.lanes();
            if lanes.contains_key(&id) {
                bail!("Friday is working in this conversation; stop it first");
            }
            let lane = lanes.entry(id).or_default();
            // Holding the new lane keeps a turn from starting halfway through.
            let running = lane.busy.clone().try_lock_owned().context("the conversation is busy")?;
            let ticket = lane.enter(CancellationToken::new());
            (self.registered(id, ticket), running)
        };
        if !self.conversations.delete(id).await? {
            bail!("no conversation `{id}`");
        }
        self.events.publish(DomainEvent::ConversationDeleted(id));
        Ok(())
    }

    fn registered(&self, conversation: ConversationId, ticket: u64) -> Registered<'_> {
        Registered {
            service: self,
            conversation,
            ticket,
        }
    }

    /// Runs one turn and saves it. `started` is called when the turn's own work begins, after
    /// any earlier turn in the conversation is done. If it fails or is stopped, the
    /// conversation is left as it was.
    pub async fn run(
        &self,
        agent: &Agent,
        conversation: ConversationId,
        turn: ActiveTurn,
        observer: &dyn TurnObserver,
        started: impl FnOnce() + Send,
    ) -> Result<String> {
        let stop = CancellationToken::new();
        let (busy, ticket) = {
            let mut lanes = self.lanes();
            let lane = lanes.entry(conversation).or_default();
            (lane.busy.clone(), lane.enter(stop.clone()))
        };
        // Whatever happens below, the ticket is handed back.
        let _registered = self.registered(conversation, ticket);
        let _running = tokio::select! {
            running = busy.lock() => running,
            () = stop.cancelled() => bail!(Stopped),
        };
        let user_text = turn.text.clone();
        self.set_active(conversation, Some(turn));
        started();
        let result = self.run_alone(agent, conversation, &user_text, observer, &stop).await;
        self.set_active(conversation, None);
        result
    }

    fn set_active(&self, conversation: ConversationId, turn: Option<ActiveTurn>) {
        if let Some(lane) = self.lanes().get_mut(&conversation) {
            lane.active = turn;
        }
    }

    async fn run_alone(
        &self,
        agent: &Agent,
        id: ConversationId,
        user_text: &str,
        observer: &dyn TurnObserver,
        stop: &CancellationToken,
    ) -> Result<String> {
        let missing = || format!("no conversation `{id}`");
        // Loaded fresh every turn: another process (an in-process `friday`) may have added to it.
        let mut conversation = self.conversations.find(id).await?.with_context(missing)?;
        if conversation.context_length() > agent.history_messages() {
            // Restart the model's context rather than cut the history: editing a
            // conversation the model has thought about can break the provider's checks.
            // The stored transcript keeps everything (docs/decisions/0007).
            tracing::info!("a conversation reached its context limit; restarting the model's context");
            conversation = self
                .conversations
                .update(id, &mut |conversation| {
                    conversation.restart_context();
                    Ok(())
                })
                .await?
                .with_context(missing)?;
        }
        let context = self
            .conversations
            .messages(id, conversation.context_start)
            .await?
            .into_iter()
            .map(|stored| stored.message)
            .collect();
        let finished = agent.run(id, context, user_text, observer, stop).await?;
        let now = self.clock.now();
        let saved = self
            .conversations
            .update(id, &mut |conversation| {
                conversation.record_turn(&finished.messages, agent.provider().name(), now);
                Ok(())
            })
            .await?
            .with_context(missing)?;
        self.events.publish(DomainEvent::TurnRecorded(saved));
        Ok(finished.text)
    }
}

/// Takes a turn off its lane when dropped, even if the turn panicked.
struct Registered<'a> {
    service: &'a TurnService,
    conversation: ConversationId,
    ticket: u64,
}

impl Drop for Registered<'_> {
    fn drop(&mut self) {
        let mut lanes = self.service.lanes();
        if let Some(lane) = lanes.get_mut(&self.conversation) {
            lane.stops.retain(|(ticket, _)| *ticket != self.ticket);
            if lane.stops.is_empty() {
                lanes.remove(&self.conversation);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use friday_domain::audit::AuditOutcome;
    use friday_domain::conversations::Conversation;
    use friday_domain::messages::ContentBlock;

    use super::*;
    use crate::agent::AgentEvent;
    use crate::testing::{World, call_echo, say};

    #[tokio::test]
    async fn runs_a_tool_and_answers() {
        let world = World::new(false);
        world.provider.script([call_echo("Let me check."), say("It says HI.")]);
        let said = world.turn("echo hi").await.unwrap();
        assert_eq!(said, "Let me check.\nIt says HI.");
        // user, assistant(tool_use), user(tool_result), assistant(answer)
        let messages = world.messages().await;
        assert_eq!(messages.len(), 4);
        assert_eq!(
            messages[2].message.content,
            vec![ContentBlock::ToolResult {
                tool_use_id: "t1".into(),
                content: "HI".into(),
                is_error: false
            }]
        );
        assert_eq!(messages[3].provider.as_deref(), Some("scripted"));
        // The second request carried the tool result.
        assert_eq!(world.provider.requests()[1].len(), 3);
        assert!(world.seen().contains(&AgentEvent::ToolFinished {
            name: "echo".into(),
            ok: true
        }));
        assert_eq!(world.conversation().await.title.as_deref(), Some("echo hi"));
        let audit = world.audit();
        assert_eq!(audit.len(), 1);
        assert_eq!((audit[0].tool.as_str(), audit[0].outcome), ("echo", AuditOutcome::Ok));
        assert_eq!(audit[0].detail(), Some("HI"));
        assert_eq!(audit[0].conversation, Some(world.id));
    }

    #[tokio::test]
    async fn declined_tools_do_not_run() {
        let world = World::new(true);
        world.provider.script([call_echo(""), say("Fine.")]);
        world.turn_answering("echo hi", false).await.unwrap();
        assert!(matches!(
            &world.messages().await[2].message.content[0],
            ContentBlock::ToolResult { is_error: true, content, .. } if content.contains("declined")
        ));
        assert!(
            !world
                .seen()
                .iter()
                .any(|event| matches!(event, AgentEvent::ToolStarted { .. }))
        );
        assert_eq!(world.audit()[0].outcome, AuditOutcome::Declined);
    }

    #[tokio::test]
    async fn approved_tools_run_and_say_who_approved() {
        let world = World::new(true);
        world.provider.script([call_echo(""), say("Done.")]);
        world.turn_answering("echo hi", true).await.unwrap();
        assert_eq!(world.audit()[0].outcome, AuditOutcome::Ok);
        assert!(world.seen().iter().any(|event| matches!(
            event,
            AgentEvent::ApprovalResolved { decision: Some(decision), .. } if decision.by.as_str() == "app"
        )));
    }

    #[tokio::test]
    async fn failed_turns_are_not_stored() {
        // The script runs out after the declined tool call, so the second request fails.
        let world = World::new(true);
        world.provider.script([call_echo("")]);
        assert!(world.turn_answering("echo hi", false).await.is_err());
        assert!(world.messages().await.is_empty());
        assert_eq!(world.conversation().await.title, None);
        // The declined call is still on record.
        assert_eq!(world.audit()[0].outcome, AuditOutcome::Declined);
    }

    #[tokio::test]
    async fn long_conversations_restart_the_context() {
        let world = World::with_history(3);
        world.provider.script([say("ok"), say("ok"), say("ok")]);
        for question in ["one", "two", "three"] {
            world.turn(question).await.unwrap();
        }
        // Turns one and two filled 4 messages (> 3), so turn three started fresh.
        assert_eq!(world.provider.requests()[2].len(), 1);
        let conversation = world.conversation().await;
        assert_eq!((conversation.message_count, conversation.context_length()), (6, 2));
    }

    #[tokio::test]
    async fn unknown_tools_get_an_error_result() {
        let world = World::new(false);
        let mut call = call_echo("");
        if let Some(ContentBlock::ToolUse { name, .. }) = call.content.last_mut() {
            *name = "nope".into();
        }
        world.provider.script([call, say("Sorry.")]);
        world.turn("do it").await.unwrap();
        assert!(matches!(
            &world.messages().await[2].message.content[0],
            ContentBlock::ToolResult { is_error: true, .. }
        ));
        assert_eq!(world.audit()[0].outcome, AuditOutcome::UnknownTool);
    }

    #[tokio::test]
    async fn a_stopped_turn_saves_nothing_and_withdraws_its_approval() {
        let world = World::new(true);
        world.provider.script([call_echo("")]);
        let (result, ()) = tokio::join!(world.turn("echo hi"), async {
            world.until_asked().await;
            assert_eq!(world.turns.active(world.id).unwrap().text, "echo hi");
            world.turns.stop(world.id).unwrap();
        });
        assert!(result.unwrap_err().is::<Stopped>());
        assert!(world.messages().await.is_empty());
        assert!(world.approvals.list().is_empty());
        assert!(world.audit().is_empty());
        assert!(world.turns.active(world.id).is_none());
        assert!(world.turns.stop(world.id).is_err());
    }

    #[tokio::test]
    async fn a_conversation_is_deleted_only_when_nothing_runs_in_it() {
        let world = World::new(true);
        world.provider.script([call_echo(""), say("Done.")]);
        let (result, ()) = tokio::join!(world.turn("echo hi"), async {
            world.until_asked().await;
            let refused = world.turns.delete_conversation(world.id).await.unwrap_err();
            assert!(refused.to_string().contains("stop it first"), "{refused}");
            let id = world.approvals.list()[0].id.to_string();
            world.approvals.answer(&id, true, ClientSource::new("app")).unwrap();
        });
        result.unwrap();
        world.turns.delete_conversation(world.id).await.unwrap();
        for gone in [
            world.turns.delete_conversation(world.id).await.unwrap_err(),
            world.turn("hello?").await.unwrap_err(),
        ] {
            assert!(gone.to_string().contains("no conversation"), "{gone}");
        }
    }

    #[tokio::test]
    async fn turns_in_one_conversation_take_turns() {
        let world = World::new(false);
        world.provider.script([say("1"), say("2")]);
        let (first, second) = tokio::join!(world.turn("one"), world.turn("two"));
        first.unwrap();
        second.unwrap();
        let _: Conversation = world.conversation().await;
        // The second request saw the first turn, so they didn't overlap.
        assert_eq!(world.provider.requests()[1].len(), 3);
    }
}
