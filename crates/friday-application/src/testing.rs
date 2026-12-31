//! In-memory stand-ins for the ports, so use cases are tested without a database or model.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use async_trait::async_trait;
use friday_domain::approvals::Permission;
use friday_domain::assistant::{StopReason, Usage};
use friday_domain::audit::{AuditEntry, AuditLog, AuditQuery, ToolRecord};
use friday_domain::conversations::{
    Conversation, ConversationId, ConversationQuery, ConversationRepository, PrivateSources, StoredMessage,
};
use friday_domain::events::DomainEvent;
use friday_domain::messages::{ContentBlock, Message};
use friday_domain::planning::{Plan, PlanRepository};
use friday_domain::schedule::{CalendarEvent, EventId, EventRepository, TimeSpan};
use friday_domain::settings::AssistantSettings;
use friday_domain::work::{Edit, Reconcile};
use friday_domain::{ClientSource, Timestamp};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::agent::{Agent, AgentEvent, TurnObserver};
use crate::approvals::ApprovalService;
use crate::integrations::Toolbox;
use crate::ports::{
    ChatRequest, ChatResponse, Clock, EventPublisher, Models, Provider, SystemClock, Tool, ToolContext, ToolOutput,
    ToolRegistry, ToolSpec,
};
use crate::titles::TitleService;
use crate::turns::{ActiveTurn, TurnService};

#[derive(Default)]
struct MemoryConversations(Mutex<HashMap<ConversationId, (Conversation, Vec<StoredMessage>)>>);

#[async_trait]
impl ConversationRepository for MemoryConversations {
    async fn add(&self, conversation: &Conversation) -> Result<()> {
        self.0
            .lock()
            .unwrap()
            .insert(conversation.id, (conversation.clone(), vec![]));
        Ok(())
    }
    async fn find(&self, id: ConversationId) -> Result<Option<Conversation>> {
        Ok(self.0.lock().unwrap().get(&id).map(|(found, _)| found.clone()))
    }
    async fn ids_starting_with(&self, _prefix: &str) -> Result<Vec<ConversationId>> {
        unimplemented!()
    }
    async fn list(&self, _query: &ConversationQuery) -> Result<Vec<Conversation>> {
        unimplemented!()
    }
    async fn messages(&self, id: ConversationId, from: u32) -> Result<Vec<StoredMessage>> {
        let all = self.0.lock().unwrap();
        Ok(all[&id].1.iter().filter(|m| m.seq >= from).cloned().collect())
    }
    async fn update(&self, id: ConversationId, edit: Edit<'_, Conversation>) -> Result<Option<Conversation>> {
        let mut all = self.0.lock().unwrap();
        let Some((conversation, messages)) = all.get_mut(&id) else {
            return Ok(None);
        };
        edit(conversation)?;
        messages.extend(conversation.take_unsaved());
        Ok(Some(conversation.clone()))
    }
    async fn delete(&self, id: ConversationId) -> Result<bool> {
        Ok(self.0.lock().unwrap().remove(&id).is_some())
    }
}

#[derive(Default)]
struct MemoryAudit(Mutex<Vec<ToolRecord>>);

#[async_trait]
impl AuditLog for MemoryAudit {
    async fn record(&self, record: &ToolRecord) -> Result<()> {
        self.0.lock().unwrap().push(record.clone());
        Ok(())
    }
    async fn list(&self, _query: &AuditQuery) -> Result<Vec<AuditEntry>> {
        unimplemented!()
    }
}

/// A calendar that nothing is ever written in.
pub struct NoCalendar;

#[async_trait]
impl EventRepository for NoCalendar {
    async fn add(&self, _event: &CalendarEvent, _now: Timestamp) -> Result<()> {
        Ok(())
    }
    async fn find(&self, _id: EventId) -> Result<Option<CalendarEvent>> {
        Ok(None)
    }
    async fn ids_starting_with(&self, _prefix: &str) -> Result<Vec<EventId>> {
        Ok(Vec::new())
    }
    async fn list(&self, _window: TimeSpan, _include_cancelled: bool) -> Result<Vec<CalendarEvent>> {
        Ok(Vec::new())
    }
    async fn update(&self, _: EventId, _: Timestamp, _: Edit<'_, CalendarEvent>) -> Result<Option<CalendarEvent>> {
        Ok(None)
    }
    async fn import(&self, _source: &str, _now: Timestamp, reconcile: Reconcile<'_, CalendarEvent>) -> Result<usize> {
        Ok(reconcile(Vec::new()).len())
    }
    async fn imported(&self, _source: &str) -> Result<Vec<CalendarEvent>> {
        Ok(Vec::new())
    }
    async fn forget(&self, _source: &str) -> Result<usize> {
        Ok(0)
    }
}

pub struct NoPlan;

#[async_trait]
impl PlanRepository for NoPlan {
    async fn load(&self) -> Result<Plan> {
        Ok(Plan::default())
    }
    async fn update(&self, _now: Timestamp, edit: Edit<'_, Plan>) -> Result<Plan> {
        let mut plan = Plan::default();
        edit(&mut plan)?;
        Ok(plan)
    }
}

pub struct NoEvents;

impl EventPublisher for NoEvents {
    fn publish(&self, _event: DomainEvent) {}
}

/// Replays scripted responses and records each request's messages.
#[derive(Default)]
pub struct ScriptedProvider {
    responses: Mutex<VecDeque<ChatResponse>>,
    requests: Mutex<Vec<Vec<Message>>>,
}

impl ScriptedProvider {
    pub fn script(&self, responses: impl IntoIterator<Item = ChatResponse>) {
        self.responses.lock().unwrap().extend(responses);
    }
    pub fn requests(&self) -> Vec<Vec<Message>> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl Provider for ScriptedProvider {
    fn name(&self) -> &str {
        "scripted"
    }
    fn model(&self) -> String {
        "test".into()
    }
    async fn chat(&self, request: ChatRequest<'_>) -> Result<ChatResponse> {
        self.requests.lock().unwrap().push(request.messages.to_vec());
        tokio::task::yield_now().await; // give an overlapping turn the chance to overlap
        match self.responses.lock().unwrap().pop_front() {
            Some(response) => Ok(response),
            None => bail!("script ran out"),
        }
    }
}

pub fn say(text: &str) -> ChatResponse {
    ChatResponse {
        content: vec![ContentBlock::Text { text: text.into() }],
        stop_reason: StopReason::EndTurn,
        usage: Usage::default(),
    }
}

/// Says `text`, then calls `echo` with "hi".
pub fn call_echo(text: &str) -> ChatResponse {
    let call = ContentBlock::ToolUse {
        id: "t1".into(),
        name: "echo".into(),
        input: json!({"text": "hi"}),
    };
    ChatResponse {
        content: vec![ContentBlock::Text { text: text.into() }, call],
        stop_reason: StopReason::ToolUse,
        usage: Usage::default(),
    }
}

/// Its answers count as private when they come from a service.
pub struct Echo {
    pub confirm: bool,
    pub private: PrivateSources,
}

#[async_trait]
impl Tool for Echo {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "echo".into(),
            description: "Echo".into(),
            input_schema: json!({"type": "object"}),
        }
    }
    fn permission(&self, input: &Value, _context: &ToolContext) -> Permission {
        match self.confirm {
            true => Permission::Ask(format!("It says {}.", input["text"])),
            false => Permission::Allowed,
        }
    }
    async fn call(&self, input: Value, _context: &ToolContext) -> Result<ToolOutput> {
        Ok(ToolOutput {
            private: self.private.clone(),
            ..input["text"].as_str().unwrap_or_default().to_uppercase().into()
        })
    }
}

#[derive(Default)]
struct Recorder {
    events: Mutex<Vec<AgentEvent>>,
    asked: Notify,
}

impl TurnObserver for Recorder {
    fn event(&self, event: AgentEvent) {
        if matches!(event, AgentEvent::ApprovalRequested(_)) {
            self.asked.notify_one();
        }
        self.events.lock().unwrap().push(event);
    }
}

/// One conversation with a scripted model and an `echo` tool.
pub struct World {
    pub id: ConversationId,
    pub provider: Arc<ScriptedProvider>,
    /// The model for private conversations, in a world that has one.
    pub private_provider: Arc<ScriptedProvider>,
    pub turns: TurnService,
    pub approvals: Arc<ApprovalService>,
    agent: Agent,
    conversations: Arc<MemoryConversations>,
    audit: Arc<MemoryAudit>,
    recorder: Recorder,
}

impl World {
    pub fn new(confirm: bool) -> Self {
        let private = PrivateSources::default();
        Self::build(Echo { confirm, private }, 200)
    }

    pub fn with_history(history_messages: usize) -> Self {
        let private = PrivateSources::default();
        Self::build(
            Echo {
                confirm: false,
                private,
            },
            history_messages,
        )
    }

    /// One where `echo` returns private content, and private conversations have their own model.
    pub fn with_private_echo() -> Self {
        let private = PrivateSources::from("mail");
        Self::build(
            Echo {
                confirm: false,
                private,
            },
            200,
        )
    }

    fn build(echo: Echo, history_messages: usize) -> Self {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let conversations = Arc::new(MemoryConversations::default());
        let conversation = Conversation::start(ClientSource::new("cli"), clock.now());
        let id = conversation.id;
        conversations.0.lock().unwrap().insert(id, (conversation, vec![]));
        let provider = Arc::new(ScriptedProvider::default());
        let private_provider = Arc::new(ScriptedProvider::default());
        let models = Models {
            usual: provider.clone(),
            private: Some(private_provider.clone()),
        };
        let approvals = Arc::new(ApprovalService::new(clock.clone()));
        let audit = Arc::new(MemoryAudit::default());
        let mut tools = ToolRegistry::new();
        tools.register(echo);
        let settings = AssistantSettings {
            history_messages,
            ..Default::default()
        };
        Self {
            id,
            agent: Agent::new(
                models,
                tools,
                Arc::new(Toolbox::default()),
                settings,
                approvals.clone(),
                audit.clone(),
                clock.clone(),
            ),
            turns: TurnService::new(conversations.clone(), Arc::new(NoEvents), clock),
            provider,
            private_provider,
            approvals,
            conversations,
            audit,
            recorder: Recorder::default(),
        }
    }

    pub async fn turn(&self, text: &str) -> Result<String> {
        let turn = ActiveTurn {
            text: text.into(),
            source: ClientSource::new("cli"),
        };
        self.turns.run(&self.agent, self.id, turn, &self.recorder, || {}).await
    }

    pub async fn name(&self) -> Result<()> {
        TitleService::new(self.conversations.clone(), Arc::new(NoEvents))
            .name(self.agent.models(), self.id)
            .await
    }

    /// Runs a turn while another client answers its approval.
    pub async fn turn_answering(&self, text: &str, approve: bool) -> Result<String> {
        let (result, ()) = tokio::join!(self.turn(text), async {
            self.until_asked().await;
            let id = self.approvals.list()[0].id.to_string();
            self.approvals.answer(&id, approve, ClientSource::new("app")).unwrap();
        });
        result
    }

    pub async fn until_asked(&self) {
        self.recorder.asked.notified().await;
    }

    pub fn seen(&self) -> Vec<AgentEvent> {
        self.recorder.events.lock().unwrap().clone()
    }

    pub fn audit(&self) -> Vec<ToolRecord> {
        self.audit.0.lock().unwrap().clone()
    }

    pub async fn conversation(&self) -> Conversation {
        self.conversations.find(self.id).await.unwrap().unwrap()
    }

    pub async fn messages(&self) -> Vec<StoredMessage> {
        self.conversations.messages(self.id, 0).await.unwrap()
    }
}
