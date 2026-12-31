//! The use case at the heart of Friday: say something in a conversation. Turns in one
//! conversation run one at a time; different conversations run in parallel. A turn belongs
//! to its conversation, not to the client that started it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, Result, bail};
use friday_domain::ClientSource;
use friday_domain::assistant::TurnedDown;
use friday_domain::conversations::{ConversationId, ConversationRepository, PrivateSources, unfinished_question};
use friday_domain::events::DomainEvent;
use friday_domain::messages::Message;
use tokio_util::sync::CancellationToken;

use crate::agent::{Agent, Start, Stopped, Task, TurnObserver};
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
    /// any earlier turn in the conversation is done. If it's stopped, the conversation is left
    /// as it was. If it fails, what its tools found is saved, and asking the same again carries
    /// on from there (docs/decisions/0030-failed-turns-keep-their-progress.md).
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
        self.set_active(conversation, Some(turn.clone()));
        started();
        let result = self.run_alone(agent, conversation, &turn, observer, &stop).await;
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
        turn: &ActiveTurn,
        observer: &dyn TurnObserver,
        stop: &CancellationToken,
    ) -> Result<String> {
        let missing = || format!("no conversation `{id}`");
        // Loaded fresh every turn: another process (an in-process `friday`) may have added to it.
        let conversation = self.conversations.find(id).await?.with_context(missing)?;
        let stored = self.conversations.messages(id, conversation.context_start).await?;
        let mut context: Vec<_> = stored.into_iter().map(|stored| stored.message).collect();
        let unfinished = unfinished_question(&context);
        // An unfinished turn is finished first: restarting would throw away what it found.
        if unfinished.is_none() && conversation.context_length() > agent.history_messages() {
            // Restart the model's context rather than cut the history: editing a
            // conversation the model has thought about can break the provider's checks.
            // The stored transcript keeps everything (docs/decisions/0007).
            tracing::info!("a conversation reached its context limit; restarting the model's context");
            self.restart_context(id).await?;
            context.clear();
        }
        let task = match &unfinished {
            Some(question) if question == turn.text.trim() => Task::CarryOn,
            _ => Task::Answer(&turn.text),
        };
        let start = Start {
            conversation: id,
            source: turn.source.clone(),
            context,
            private: conversation.private.clone(),
            task,
        };
        let failed = match agent.run(start, observer, stop).await {
            Ok(outcome) => {
                self.record(agent, id, &outcome.turn.messages, &outcome.private).await?;
                return Ok(outcome.turn.text);
            }
            Err(failed) => failed,
        };
        // The user needs to know why the turn failed, even if this fails too.
        let kept = if !failed.progress.is_empty() {
            self.record(agent, id, &failed.progress, &failed.private).await
        } else if unfinished.is_some() && failed.error.is::<TurnedDown>() {
            // What was saved can't be sent, so it would be in the way of every later message.
            self.restart_context(id).await
        } else {
            Ok(())
        };
        if let Err(err) = kept {
            tracing::warn!("could not save what a failed turn got done: {err:#}");
        }
        Err(failed.error)
    }

    async fn restart_context(&self, id: ConversationId) -> Result<()> {
        self.conversations
            .update(id, &mut |conversation| {
                conversation.restart_context();
                Ok(())
            })
            .await?
            .with_context(|| format!("no conversation `{id}`"))?;
        Ok(())
    }

    async fn record(
        &self,
        agent: &Agent,
        id: ConversationId,
        messages: &[Message],
        private: &PrivateSources,
    ) -> Result<()> {
        let provider = agent.models().for_content(private).name();
        let now = self.clock.now();
        let saved = self
            .conversations
            .update(id, &mut |conversation| {
                conversation.record_turn(messages, provider, now);
                conversation.mark_private(private);
                Ok(())
            })
            .await?
            .with_context(|| format!("no conversation `{id}`"))?;
        self.events.publish(DomainEvent::TurnRecorded(saved));
        Ok(())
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
    use friday_domain::assistant::StopReason;
    use friday_domain::audit::AuditOutcome;
    use friday_domain::conversations::Conversation;
    use friday_domain::messages::ContentBlock;

    use super::*;
    use crate::agent::AgentEvent;
    use crate::testing::{World, call_echo, say};

    #[tokio::test]
    async fn private_content_moves_the_conversation_to_its_own_model() {
        let world = World::with_private_echo();
        world.provider.script([call_echo("Looking."), say("Public title")]);
        world
            .private_provider
            .script([say("It says HI."), say("Still here."), say("Private title")]);
        world.turn("what's in my mail").await.unwrap();
        // The usual model asked for the tool, but never saw the answer.
        assert_eq!(world.provider.requests().len(), 1);
        assert_eq!(world.conversation().await.private.to_string(), "mail");
        // Nor does it see anything later, not even to name the conversation.
        world.turn("and now?").await.unwrap();
        world.name().await.unwrap();
        assert_eq!(world.provider.requests().len(), 1);
        assert_eq!(world.conversation().await.title.as_deref(), Some("Private title"));
    }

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
    async fn a_turn_that_fails_before_doing_anything_leaves_no_trace() {
        let world = World::new(false);
        assert!(world.turn("echo hi").await.is_err()); // the script is empty
        assert!(world.messages().await.is_empty());
        assert_eq!(world.conversation().await.title, None);
    }

    #[tokio::test]
    async fn asking_again_carries_on_from_what_the_tools_found() {
        // The script runs out after the tool call, so the second request fails, twice.
        let world = World::new(false);
        world.provider.script([call_echo("Looking.")]);
        assert!(world.turn("echo hi").await.is_err());
        assert_eq!(world.messages().await.len(), 3);
        assert_eq!(world.conversation().await.title.as_deref(), Some("echo hi"));
        assert!(world.turn("echo hi").await.is_err());
        assert_eq!(world.messages().await.len(), 3);

        world.provider.script([say("It says HI.")]);
        assert_eq!(world.turn(" echo hi\n").await.unwrap(), "It says HI.");
        // The tool ran once, and its result went along. The question isn't there twice.
        assert_eq!(world.audit().len(), 1);
        let asked = world.provider.requests().pop().unwrap();
        assert!(asked[2].has_tool_results());
        assert_eq!(
            asked
                .iter()
                .filter(|message| message.text().contains("echo hi"))
                .count(),
            1
        );
        // Finished now, so the same words are a new question.
        world.provider.script([say("HI again.")]);
        world.turn("echo hi").await.unwrap();
        assert!(
            world
                .provider
                .requests()
                .pop()
                .unwrap()
                .last()
                .unwrap()
                .text()
                .contains("echo hi")
        );
    }

    #[tokio::test]
    async fn another_message_after_a_failure_still_sees_what_was_found() {
        // With a limit of 2 messages the context would restart, but not over an unfinished turn.
        let world = World::with_history(2);
        world.provider.script([call_echo("")]);
        assert!(world.turn("echo hi").await.is_err());
        world.provider.script([say("It says HI.")]);
        world.turn("go on").await.unwrap();
        let asked = world.provider.requests().pop().unwrap();
        assert_eq!(asked.len(), 4);
        assert!(asked[2].has_tool_results() && asked[3].text().contains("go on"));
    }

    #[tokio::test]
    async fn what_a_failed_turn_found_stays_private() {
        let world = World::with_private_echo();
        world.provider.script([call_echo("")]);
        assert!(world.turn("what's in my mail").await.is_err());
        assert_eq!(world.conversation().await.private.to_string(), "mail");
        world.private_provider.script([say("It says HI.")]);
        world.turn("what's in my mail").await.unwrap();
        assert_eq!(world.provider.requests().len(), 1);
    }

    #[tokio::test]
    async fn a_request_that_is_turned_down_never_blocks_the_conversation() {
        let refusal = || {
            let mut refusal = say("");
            refusal.stop_reason = StopReason::Refusal;
            refusal
        };
        let world = World::new(false);
        world.provider.script([call_echo(""), refusal()]);
        assert!(world.turn("echo hi").await.is_err());
        assert!(world.messages().await.is_empty());
        // Turned down only when carried on: the model starts afresh, and the transcript stays.
        world.provider.script([call_echo("")]);
        assert!(world.turn("echo hi").await.is_err());
        world.provider.script([refusal()]);
        assert!(world.turn("echo hi").await.is_err());
        assert_eq!(world.messages().await.len(), 3);
        world.provider.script([say("Hello.")]);
        world.turn("something else").await.unwrap();
        assert_eq!(world.provider.requests().pop().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn stopping_a_turn_that_carries_on_keeps_what_was_there() {
        let world = World::new(true);
        world.provider.script([call_echo("")]);
        assert!(world.turn_answering("echo hi", true).await.is_err());
        world.provider.script([call_echo("")]);
        let (result, ()) = tokio::join!(world.turn("echo hi"), async {
            world.until_asked().await;
            world.turns.stop(world.id).unwrap();
        });
        assert!(result.unwrap_err().is::<Stopped>());
        assert_eq!(world.messages().await.len(), 3);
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
