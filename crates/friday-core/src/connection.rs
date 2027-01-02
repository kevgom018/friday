//! One client's connection: what it may send when, and what it gets back. It knows nothing
//! about sockets, so the daemon and the CLI's in-process mode share it.
//!
//! A turn belongs to its conversation, not to the connection that started it: if the client
//! goes away, the turn finishes and is saved (docs/decisions/0018-turns-outlive-clients.md).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Result;
use friday_application::agent::{AgentEvent, Stopped, TurnObserver};
use friday_application::sent::Place;
use friday_application::turns::ActiveTurn;
use friday_domain::conversations::ConversationId;
use friday_domain::models::StandIn;
use friday_protocol::{ClientMessage, DaemonMessage, Event};
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;

use crate::permissions::{Caller, changes_something};
use crate::{Friday, convert, requests};

/// How long the first turn may wait for integrations that are still starting.
const INTEGRATIONS_PATIENCE: Duration = Duration::from_secs(3);

/// A turn this connection started.
struct OwnTurn {
    conversation: ConversationId,
    running: Arc<AtomicBool>,
}

pub struct Connection {
    friday: Arc<Friday>,
    caller: Caller,
    out: mpsc::UnboundedSender<DaemonMessage>,
    turn: Option<OwnTurn>,
    subscription: Option<JoinHandle<()>>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(subscription) = &self.subscription {
            subscription.abort();
        }
    }
}

impl Connection {
    /// A new connection of `caller`, and the messages it will send there.
    pub fn open(friday: Arc<Friday>, caller: Caller) -> (Self, mpsc::UnboundedReceiver<DaemonMessage>) {
        let (out, messages) = mpsc::unbounded_channel();
        let connection = Self {
            friday,
            caller,
            out,
            turn: None,
            subscription: None,
        };
        (connection, messages)
    }

    fn send(&self, message: DaemonMessage) {
        // An error only means the client is gone.
        let _ = self.out.send(message);
    }

    fn send_error(&self, message: impl Into<String>) {
        self.send(DaemonMessage::Error {
            message: message.into(),
        });
    }

    /// The client sent something that isn't a message.
    pub fn malformed(&self, why: &str) {
        let message = format!("not a message fridayd understands: {why}");
        self.send(match self.running_turn() {
            Some(_) => DaemonMessage::Rejected { message },
            None => DaemonMessage::Error { message },
        });
    }

    fn running_turn(&self) -> Option<ConversationId> {
        let turn = self.turn.as_ref()?;
        turn.running.load(Ordering::SeqCst).then_some(turn.conversation)
    }

    /// Handles one message. Replies arrive on the receiver from [`Connection::open`].
    pub async fn handle(&mut self, message: ClientMessage) {
        if self.caller.is_gone() {
            return;
        }
        if !self.caller.may_send(&message) {
            let message = "this can only be done on the computer that Friday runs on".to_string();
            return self.send(match self.running_turn() {
                Some(_) => DaemonMessage::Rejected { message },
                None => DaemonMessage::Error { message },
            });
        }
        // The records are protected by the database itself. This says it in words, and covers what isn't a record.
        if changes_something(&message) && !self.friday.may_write().await {
            let message = "another computer has taken over, so Friday only reads here; `friday cloud` says more".into();
            return self.send(match self.running_turn() {
                Some(_) => DaemonMessage::Rejected { message },
                None => DaemonMessage::Error { message },
            });
        }
        if self.subscription.is_some() {
            return self.send_error("this connection is subscribed to events; open another for requests");
        }
        if let Some(conversation) = self.running_turn() {
            return self.during_turn(conversation, message).await;
        }
        match message {
            ClientMessage::Chat {
                conversation,
                text,
                source,
                key,
            } => {
                let turn = ActiveTurn {
                    text,
                    source: self.caller.signs(source),
                };
                if let Err(err) = self.chat(conversation, turn, key).await {
                    self.send_error(format!("{err:#}"));
                }
            }
            ClientMessage::Subscribe => self.subscribe(),
            request => match requests::answer(&self.friday, &self.caller, request).await {
                Ok(reply) => self.send(reply),
                Err(err) => self.send_error(format!("{err:#}")),
            },
        }
    }

    /// While its turn runs, a client may only answer approvals or stop it. The turn's own
    /// messages (`approval_resolved`, `cancelled`) say that it worked, so only a refusal gets
    /// a reply.
    async fn during_turn(&self, conversation: ConversationId, message: ClientMessage) {
        let refused = match message {
            ClientMessage::AnswerApproval { .. } => requests::answer(&self.friday, &self.caller, message)
                .await
                .err()
                .map(|err| format!("{err:#}")),
            ClientMessage::CancelTurn { conversation: given } if conversation.to_string().starts_with(&given) => {
                self.friday.turns.stop(conversation).err().map(|err| format!("{err:#}"))
            }
            _ => Some("a turn is running on this connection; use another one for other requests".into()),
        };
        if let Some(message) = refused {
            self.send(DaemonMessage::Rejected { message });
        }
    }

    fn subscribe(&mut self) {
        // Listen before saying `ok`, so nothing that happens after `ok` is missed.
        let mut events = self.friday.events.subscribe();
        self.send(DaemonMessage::Ok);
        let (out, caller) = (self.out.clone(), self.caller.clone());
        self.subscription = Some(tokio::spawn(async move {
            loop {
                let event = match events.recv().await {
                    Ok(event) => event,
                    Err(broadcast::error::RecvError::Lagged(missed)) => Event::Lagged { missed },
                    Err(broadcast::error::RecvError::Closed) => return,
                };
                if caller.may_see(&event) && out.send(DaemonMessage::Event { event }).is_err() {
                    return;
                }
            }
        }));
    }

    /// Starts a turn as its own task and returns at once; the turn reports as it goes.
    async fn chat(&mut self, conversation: Option<String>, turn: ActiveTurn, key: Option<String>) -> Result<()> {
        let friday = self.friday.clone();
        let find = async {
            match conversation {
                Some(given) => friday.conversations.resolve(&given).await,
                None => Ok(friday.conversations.start(turn.source.clone()).await?.id),
            }
        };
        let id = match friday.sent.place(&turn.source, key, find).await? {
            Place::New(id) => id,
            Place::Again(id) => {
                self.send(DaemonMessage::AlreadyStarted {
                    conversation: id.to_string(),
                });
                return Ok(());
            }
        };
        self.send(DaemonMessage::TurnStarted {
            conversation: id.to_string(),
        });
        let running = Arc::new(AtomicBool::new(true));
        self.turn = Some(OwnTurn {
            conversation: id,
            running: running.clone(),
        });
        let relay = Relay {
            conversation: id.to_string(),
            starter: self.out.clone(),
            everyone: friday.events.clone(),
            began: AtomicBool::new(false),
        };
        tokio::spawn(async move {
            let result = run_turn(&friday, id, turn, &relay).await;
            let answered = result.is_ok();
            let (reply, stopped, error) = match result {
                Ok(text) => (DaemonMessage::Done { text }, false, None),
                Err(err) if err.is::<Stopped>() => (DaemonMessage::Cancelled, true, None),
                Err(err) => {
                    let message = format!("{err:#}");
                    let reply = DaemonMessage::Error {
                        message: message.clone(),
                    };
                    (reply, false, Some(message))
                }
            };
            // One that never began (no key, or stopped while waiting for another turn) is news
            // only to its starter. Subscribers would take it for the end of the other turn.
            if relay.began.load(Ordering::SeqCst) {
                relay.publish(Event::TurnFinished {
                    conversation: relay.conversation.clone(),
                    ok: !stopped && error.is_none(),
                    stopped,
                    error,
                });
            }
            // Before the last message, so the client can send its next request right after it.
            running.store(false, Ordering::SeqCst);
            let _ = relay.starter.send(reply);
            // Only now, so nobody waits for a title.
            if answered && let Err(err) = name(&friday, id).await {
                tracing::warn!("could not name a conversation; trying again after its next turn: {err:#}");
            }
        });
        Ok(())
    }
}

async fn name(friday: &Friday, id: ConversationId) -> Result<()> {
    let agent = friday.agent().await?;
    friday.titles.name(agent.models(), id).await
}

async fn run_turn(friday: &Friday, id: ConversationId, turn: ActiveTurn, relay: &Relay) -> Result<String> {
    let agent = friday.agent().await?;
    // Right after starting, give the integrations a moment, but never wait for a slow one.
    friday.integrations.ready(INTEGRATIONS_PATIENCE).await;
    let started = Event::TurnStarted {
        conversation: id.to_string(),
        text: turn.text.clone(),
        source: turn.source.to_string(),
    };
    friday
        .turns
        .run(&agent, id, turn, relay, || {
            relay.began.store(true, Ordering::SeqCst);
            relay.publish(started);
        })
        .await
}

/// Reports a turn to the client that started it and to every subscriber.
struct Relay {
    conversation: String,
    starter: mpsc::UnboundedSender<DaemonMessage>,
    everyone: broadcast::Sender<Event>,
    /// Whether subscribers were told about this turn.
    began: AtomicBool,
}

impl Relay {
    fn publish(&self, event: Event) {
        let _ = self.everyone.send(event);
    }
}

impl TurnObserver for Relay {
    fn event(&self, event: AgentEvent) {
        let conversation = self.conversation.clone();
        let (message, event) = match event {
            AgentEvent::TextDelta(text) => (
                DaemonMessage::TextDelta { text: text.clone() },
                Event::TextDelta { conversation, text },
            ),
            AgentEvent::Text(text) => (
                DaemonMessage::Text { text: text.clone() },
                Event::Text { conversation, text },
            ),
            AgentEvent::StandIn(StandIn { model, instead_of, .. }) => (
                DaemonMessage::StandIn {
                    model: model.clone(),
                    instead_of: instead_of.clone(),
                },
                Event::StandIn {
                    conversation,
                    model,
                    instead_of,
                },
            ),
            AgentEvent::ToolStarted { name, input } => (
                DaemonMessage::ToolStarted {
                    name: name.clone(),
                    input: input.clone(),
                },
                Event::ToolStarted {
                    conversation,
                    name,
                    input,
                },
            ),
            AgentEvent::ToolFinished { name, ok } => (
                DaemonMessage::ToolFinished { name: name.clone(), ok },
                Event::ToolFinished { conversation, name, ok },
            ),
            AgentEvent::ApprovalRequested(approval) => (
                DaemonMessage::ConfirmRequest {
                    approval: approval.id.to_string(),
                    tool: approval.tool.clone(),
                    input: approval.input.clone(),
                    reason: Some(approval.reason.clone()),
                },
                Event::ConfirmRequested {
                    approval: convert::approval(&approval),
                },
            ),
            AgentEvent::ApprovalResolved { approval, decision } => {
                let approved = decision.as_ref().map(|decision| decision.approved);
                let by = decision.map(|decision| decision.by.to_string());
                (
                    DaemonMessage::ApprovalResolved {
                        approval: approval.id.to_string(),
                        approved,
                        by: by.clone(),
                    },
                    Event::ApprovalResolved {
                        approval: approval.id.to_string(),
                        conversation,
                        approved,
                        by,
                    },
                )
            }
            AgentEvent::Usage(usage) => {
                tracing::debug!(input = usage.input_tokens, output = usage.output_tokens, "usage");
                return;
            }
        };
        self.publish(event);
        let _ = self.starter.send(message);
    }
}
