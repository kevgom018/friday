//! Friday, assembled. [`Friday`] wires the use cases to their adapters, and [`Connection`]
//! answers one client's protocol messages. The daemon serves connections over a socket; the
//! CLI's in-process mode uses one directly, so both behave the same.

mod connection;
mod convert;
mod events;
mod requests;
mod status;
pub mod tools;

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use friday_application::agent::Agent;
use friday_application::approvals::ApprovalService;
use friday_application::audit::AuditService;
use friday_application::conversations::ConversationService;
use friday_application::ports::{Clock, EventPublisher, SystemClock, ToolRegistry};
use friday_application::schedule::ScheduleService;
use friday_application::settings::SettingsService;
use friday_application::titles::TitleService;
use friday_application::turns::TurnService;
use friday_application::work::WorkService;
use friday_domain::audit::AuditLog;
use friday_infrastructure::settings::TomlSettings;
use friday_infrastructure::sqlite::Database;
use friday_infrastructure::{llm, paths, tools as system_tools};
use friday_protocol::{AssistantState, Event};
use tokio::sync::broadcast;

use status::Assistant;

pub use connection::Connection;

/// How many events a slow subscriber may fall behind before it gets `lagged`.
const EVENT_BUFFER: usize = 1024;

pub struct Friday {
    conversations: ConversationService,
    work: Arc<WorkService>,
    schedule: Arc<ScheduleService>,
    audit: AuditService,
    approvals: Arc<ApprovalService>,
    turns: TurnService,
    titles: TitleService,
    settings: SettingsService,
    audit_log: Arc<dyn AuditLog>,
    clock: Arc<dyn Clock>,
    assistant: Assistant,
    events: broadcast::Sender<Event>,
}

impl Friday {
    /// Opens the user's database and settings. `config` overrides where `friday.toml` is.
    pub fn open(config: Option<&Path>) -> Result<Arc<Self>> {
        let database = Database::open(&paths::database_file()?)?;
        Ok(Self::new(database, TomlSettings::locate(config)?))
    }

    pub fn new(database: Database, settings: TomlSettings) -> Arc<Self> {
        let database = Arc::new(database);
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let (sender, _) = broadcast::channel(EVENT_BUFFER);
        let events: Arc<dyn EventPublisher> = Arc::new(events::Broadcast(sender.clone()));
        Arc::new(Self {
            conversations: ConversationService::new(database.clone(), events.clone(), clock.clone()),
            work: Arc::new(WorkService::new(
                database.clone(),
                database.clone(),
                events.clone(),
                clock.clone(),
            )),
            schedule: Arc::new(ScheduleService::new(
                database.clone(),
                database.clone(),
                events.clone(),
                clock.clone(),
            )),
            audit: AuditService::new(database.clone()),
            approvals: Arc::new(ApprovalService::new(clock.clone())),
            turns: TurnService::new(database.clone(), events.clone(), clock.clone()),
            titles: TitleService::new(database.clone(), events.clone()),
            settings: SettingsService::new(Arc::new(settings), events),
            audit_log: database,
            clock,
            assistant: Assistant::default(),
            events: sender,
        })
    }

    /// The assistant, loading it if needed. A failed load is tried again next time, since
    /// the user may have fixed the cause.
    pub async fn agent(&self) -> Result<Arc<Agent>> {
        let _loading = self.assistant.loading().await;
        loop {
            if let Some(agent) = self.assistant.ready() {
                return Ok(agent);
            }
            let generation = self.assistant.generation();
            self.publish(Event::StatusUpdated {
                state: AssistantState::Loading,
            });
            let loaded = self.build_agent().await.map(Arc::new);
            if self.assistant.set(generation, &loaded) {
                self.publish(Event::StatusUpdated {
                    state: self.status().await.state,
                });
                return loaded;
            }
        }
    }

    /// Loads the assistant without making anyone wait. macOS may take as long as the user
    /// does to answer "allow access to this key?".
    pub fn load_in_background(self: &Arc<Self>) {
        let friday = self.clone();
        tokio::spawn(async move {
            tracing::info!("loading the model provider (macOS may ask to allow reading its key: choose Always Allow)");
            match friday.agent().await {
                Ok(agent) => tracing::info!("provider: {} ({})", agent.provider().name(), agent.provider().model()),
                Err(err) => tracing::warn!("Friday can't answer yet: {err:#}"),
            }
        });
    }

    /// Settings or a key changed. Turns already running finish with what they started with.
    fn reload(self: &Arc<Self>) {
        self.assistant.forget();
        self.load_in_background();
    }

    fn publish(&self, event: Event) {
        // An error only means nobody is subscribed.
        let _ = self.events.send(event);
    }

    async fn build_agent(&self) -> Result<Agent> {
        let settings = self.settings.load().await?;
        let name = settings.default_provider.clone();
        let provider = settings.provider(&name)?.clone();
        // Reading a key can block while macOS asks the user, so it gets its own thread.
        let provider = tokio::task::spawn_blocking(move || llm::build_provider(&name, &provider)).await??;
        let mut registry = ToolRegistry::new();
        system_tools::register_builtins(&mut registry, paths::data_dir()?);
        tools::register_record_tools(&mut registry, self.work.clone(), self.schedule.clone());
        Ok(Agent::new(
            provider,
            registry,
            settings.assistant,
            self.approvals.clone(),
            self.audit_log.clone(),
            self.clock.clone(),
        ))
    }
}
