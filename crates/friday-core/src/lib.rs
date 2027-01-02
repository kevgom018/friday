//! Friday, assembled. [`Friday`] wires the use cases to their adapters, and [`Connection`]
//! answers one client's protocol messages. The daemon serves connections over a socket; the
//! CLI's in-process mode uses one directly, so both behave the same.

mod connection;
mod convert;
mod events;
mod permissions;
mod requests;
mod status;
pub mod tools;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use friday_application::advice::AdviceService;
use friday_application::agent::Agent;
use friday_application::approvals::ApprovalService;
use friday_application::audit::AuditService;
use friday_application::backups::BackupService;
use friday_application::cloud::{CloudParts, CloudService};
use friday_application::conversations::ConversationService;
use friday_application::devices::DeviceService;
use friday_application::imports::ImportService;
use friday_application::integrations::{IntegrationService, Toolbox};
use friday_application::mail::MailService;
use friday_application::notifications::NotificationService;
use friday_application::planning::{CopyService, ModelSource, PlanService, Records};
use friday_application::ports::{Clock, EventPublisher, Models, Provider, SecretStore, SystemClock, ToolRegistry};
use friday_application::schedule::ScheduleService;
use friday_application::sent::SentMessages;
use friday_application::settings::SettingsService;
use friday_application::stand_in::WithStandIn;
use friday_application::titles::TitleService;
use friday_application::turns::TurnService;
use friday_application::web::{KnownAddresses, WebService};
use friday_application::work::WorkService;
use friday_domain::audit::AuditLog;
use friday_domain::settings::{SearchKind, Settings};
use friday_infrastructure::accounts::Accounts;
use friday_infrastructure::accounts::google::GooglePlan;
use friday_infrastructure::backups::{Files, FolderVault, restore};
use friday_infrastructure::cloud::{server::Server, vault::Keys};
use friday_infrastructure::devices::OsCredentials;
use friday_infrastructure::mcp::{Limits, McpHost};
use friday_infrastructure::push::WebPush;
use friday_infrastructure::secrets::{KeptSecrets, Keychain};
use friday_infrastructure::settings::TomlSettings;
use friday_infrastructure::sqlite::Database;
use friday_infrastructure::sqlite::arrival::Landing;
use friday_infrastructure::sqlite::cloud::Journal;
use friday_infrastructure::web::{HttpPageReader, Tavily};
use friday_infrastructure::{llm, paths, tools as system_tools};
use friday_protocol::{AssistantState, Event};
use tokio::sync::{Notify, broadcast};

use status::{Assistant, Loaded};

pub use connection::Connection;
pub use permissions::Caller;

/// How many events a slow subscriber may fall behind before it gets `lagged`.
const EVENT_BUFFER: usize = 1024;

pub struct Friday {
    conversations: ConversationService,
    work: Arc<WorkService>,
    schedule: Arc<ScheduleService>,
    plans: Arc<PlanService>,
    advice: AdviceService,
    plan_copy: Arc<CopyService>,
    /// Says that the plan may need another look.
    review: Arc<Notify>,
    /// What runs for as long as Friday does was started.
    is_running: AtomicBool,
    backups: Arc<BackupService>,
    cloud: Arc<CloudService>,
    devices: Arc<DeviceService>,
    notifications: Arc<NotificationService>,
    sent: SentMessages,
    files: Files,
    /// Says that Friday has to start again, to put a backup in place.
    restart: Notify,
    audit: AuditService,
    approvals: Arc<ApprovalService>,
    turns: TurnService,
    titles: TitleService,
    settings: SettingsService,
    integrations: Arc<IntegrationService>,
    toolbox: Arc<Toolbox>,
    secrets: Arc<dyn SecretStore>,
    known_addresses: Arc<KnownAddresses>,
    audit_log: Arc<dyn AuditLog>,
    clock: Arc<dyn Clock>,
    assistant: Assistant,
    events: broadcast::Sender<Event>,
}

impl Friday {
    /// Opens the user's database and settings. `config` overrides where `friday.toml` is.
    pub fn open(config: Option<&Path>) -> Result<Arc<Self>> {
        let database = Database::open(&paths::database_file()?)?;
        Self::new(
            database,
            TomlSettings::locate(config)?,
            Arc::new(KeptSecrets::new(Keychain::open())),
            Files::locate(config)?,
        )
    }

    pub fn new(
        database: Database,
        settings: TomlSettings,
        secrets: Arc<dyn SecretStore>,
        files: Files,
    ) -> Result<Arc<Self>> {
        let database = Arc::new(database);
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let (sender, _) = broadcast::channel(EVENT_BUFFER);
        let review: Arc<Notify> = Arc::default();
        let events: Arc<dyn EventPublisher> = Arc::new(events::Broadcast {
            sender: sender.clone(),
            review: review.clone(),
        });
        let settings = Arc::new(settings);
        let toolbox = Arc::new(Toolbox::default());
        let plans = Arc::new(PlanService::new(
            Records {
                goals: database.clone(),
                tasks: database.clone(),
                calendar: database.clone(),
                routines: database.clone(),
                settings: settings.clone(),
                plans: database.clone(),
                audit: database.clone(),
            },
            events.clone(),
            clock.clone(),
        ));
        let work = Arc::new(WorkService::new(
            database.clone(),
            database.clone(),
            events.clone(),
            clock.clone(),
        ));
        let devices = Arc::new(DeviceService::new(
            database.clone(),
            settings.clone(),
            Arc::new(OsCredentials),
            events.clone(),
            clock.clone(),
        ));
        let approvals = Arc::new(ApprovalService::new(clock.clone()));
        let changed: Arc<Notify> = Arc::default();
        {
            let changed = changed.clone();
            database.on_commit(move || changed.notify_one())?;
        }
        let cloud = CloudParts {
            log: Arc::new(Journal::new(database.clone(), files.clone())),
            landing: Arc::new(Landing::new(files.clone())),
            vault: Arc::new(Keys::new(secrets.clone(), settings.clone())),
            server: Arc::new(Server::new(secrets.clone())),
            settings: settings.clone(),
            events: events.clone(),
            clock: clock.clone(),
        };
        Ok(Arc::new(Self {
            conversations: ConversationService::new(database.clone(), events.clone(), clock.clone()),
            advice: AdviceService::new(
                work.clone(),
                database.clone(),
                database.clone(),
                database.clone(),
                events.clone(),
                clock.clone(),
            ),
            work,
            schedule: Arc::new(ScheduleService::new(
                database.clone(),
                database.clone(),
                events.clone(),
                clock.clone(),
            )),
            plan_copy: Arc::new(CopyService::new(
                database.clone(),
                database.clone(),
                Arc::new(GooglePlan::new(Accounts::new(secrets.clone(), settings.clone()))),
                database.clone(),
                events.clone(),
                clock.clone(),
                plans.changed(),
            )),
            plans,
            review,
            is_running: AtomicBool::default(),
            backups: Arc::new(BackupService::new(
                Arc::new(FolderVault::new(database.clone(), files.clone(), secrets.clone())),
                settings.clone(),
                database.clone(),
                events.clone(),
                clock.clone(),
            )),
            cloud: Arc::new(CloudService::new(cloud, changed)),
            notifications: Arc::new(NotificationService::new(
                database.clone(),
                Arc::new(WebPush::new(secrets.clone(), clock.clone())?),
                devices.clone(),
                approvals.clone(),
                events.clone(),
            )),
            devices,
            sent: SentMessages::default(),
            files,
            restart: Notify::new(),
            audit: AuditService::new(database.clone()),
            approvals,
            turns: TurnService::new(database.clone(), events.clone(), clock.clone()),
            titles: TitleService::new(database.clone(), events.clone()),
            integrations: Arc::new(IntegrationService::new(
                database.clone(),
                settings.clone(),
                Arc::new(McpHost::new(
                    Accounts::new(secrets.clone(), settings.clone()),
                    Limits::default(),
                )),
                toolbox.clone(),
                ImportService::new(
                    database.clone(),
                    database.clone(),
                    database.clone(),
                    events.clone(),
                    clock.clone(),
                ),
                events.clone(),
                clock.clone(),
            )),
            toolbox,
            secrets,
            known_addresses: Arc::default(),
            settings: SettingsService::new(settings, events),
            audit_log: database,
            clock,
            assistant: Assistant::default(),
            events: sender,
        }))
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
            let loaded = self.build_agent().await;
            if self.assistant.set(generation, &loaded) {
                self.publish(Event::StatusUpdated {
                    state: self.status().await.state,
                });
                return loaded.map(|loaded| loaded.agent);
            }
        }
    }

    /// The web, once the assistant has loaded.
    fn web(&self) -> Result<Arc<WebService>> {
        self.assistant
            .web()
            .context("the settings have just changed; try again in a moment")
    }

    /// Loads the assistant without making anyone wait. macOS may take as long as the user
    /// does to answer "allow access to this key?".
    pub fn load_in_background(self: &Arc<Self>) {
        let friday = self.clone();
        tokio::spawn(async move {
            if friday.may_write().await {
                friday.start_what_runs_by_itself();
            }
        });
        let friday = self.clone();
        tokio::spawn(async move {
            tracing::info!("loading the model provider (macOS may ask to allow reading its key: choose Always Allow)");
            match friday.agent().await {
                Ok(agent) => tracing::info!(
                    "provider: {} ({})",
                    agent.models().usual.name(),
                    agent.models().usual.model()
                ),
                Err(err) => tracing::warn!("Friday can't answer yet: {err:#}"),
            }
        });
    }

    /// Imports, the plan's copy in Google Calendar, backups and the nightly review. None of it is for a computer
    /// that another one has taken over from, and a start is the one place where that's decided: when it
    /// happens later, the daemon starts again.
    fn start_what_runs_by_itself(self: &Arc<Self>) {
        self.integrations.start();
        if self.is_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let copy = self.plan_copy.clone();
        tokio::spawn(async move { copy.keep_up_to_date().await });
        let backups = self.backups.clone();
        tokio::spawn(async move { backups.keep_backing_up().await });
        let friday = self.clone();
        tokio::spawn(async move { friday.plans.keep_reviewing(friday.as_ref(), &friday.review).await });
    }

    /// Whether another computer has taken over is known to the copy. If even that can't be read, nothing
    /// should be written.
    async fn may_write(&self) -> bool {
        self.cloud.may_write().await.unwrap_or_else(|err| {
            tracing::error!("{err:#}");
            false
        })
    }

    /// Sends what changed to the cloud copy, for as long as Friday runs. Only the daemon does. Once another
    /// computer takes over, Friday starts again to only read.
    pub async fn keep_cloud_copy(&self) {
        self.cloud.keep_up_to_date().await;
        tracing::warn!("another computer has taken over from the cloud copy; from now on, Friday only reads here");
        self.restart.notify_one();
    }

    /// Asks whoever runs Friday to start her again, which puts the backup in place.
    fn apply_restore(&self) -> Result<()> {
        if !restore::is_ready(&self.files) {
            bail!("no backup is ready to be restored");
        }
        self.restart.notify_one();
        Ok(())
    }

    /// For whoever lets devices in.
    pub fn devices(&self) -> &Arc<DeviceService> {
        &self.devices
    }

    pub fn notifications(&self) -> &Arc<NotificationService> {
        &self.notifications
    }

    /// Returns when Friday has to be started again.
    pub async fn restart_needed(&self) {
        self.restart.notified().await;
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

    async fn build_agent(&self) -> Result<Loaded> {
        let settings = self.settings.load().await?;
        let (usual_models, models, search) = {
            // Reading a key can block while macOS asks the user, so it gets its own thread.
            let (settings, secrets, clock) = (settings.clone(), self.secrets.clone(), self.clock.clone());
            tokio::task::spawn_blocking(move || adapters(&settings, secrets.as_ref(), &clock)).await??
        };
        let search_key = search.key_source();
        let web = Arc::new(WebService::new(
            Arc::new(search),
            Arc::new(HttpPageReader::new()?),
            self.known_addresses.clone(),
        ));
        let mut registry = ToolRegistry::new();
        system_tools::register_builtins(&mut registry, paths::data_dir()?);
        tools::register_record_tools(
            &mut registry,
            self.work.clone(),
            self.schedule.clone(),
            self.plans.clone(),
        );
        tools::register_web_tools(&mut registry, web.clone());
        tools::register_mail_tools(&mut registry, Arc::new(MailService::new(self.toolbox.clone())));
        let agent = Agent::new(
            models,
            registry,
            self.toolbox.clone(),
            settings.assistant,
            self.approvals.clone(),
            self.audit_log.clone(),
            self.clock.clone(),
        );
        Ok(Loaded {
            agent: Arc::new(agent),
            usual_models,
            web,
            search_key,
        })
    }
}

#[async_trait]
impl ModelSource for Friday {
    async fn models(&self) -> Result<Models> {
        // Suggestions can wait for the usual models, so a local one isn't kept busy with them.
        self.agent().await?;
        self.assistant
            .usual_models()
            .context("the settings have just changed; try again")
    }
}

/// The adapters that need keys: the models, the same ones with a local model that stands in for them, and the
/// search.
fn adapters(
    settings: &Settings,
    secrets: &dyn SecretStore,
    clock: &Arc<dyn Clock>,
) -> Result<(Models, Models, Tavily)> {
    let provider = |name: &str| llm::build_provider(name, settings.provider(name)?, secrets);
    let private = settings.private_provider.as_ref();
    let models = Models {
        usual: provider(&settings.default_provider)?,
        private: private.map(|name| provider(name)).transpose()?,
    };
    let with_local = match &settings.offline_provider {
        None => models.clone(),
        Some(local) => {
            let stand_in = llm::build_local(local, settings.provider(local)?, secrets)?;
            let aided = |provider: &Arc<dyn Provider>| -> Arc<dyn Provider> {
                match provider.name() == local {
                    true => stand_in.clone(),
                    false => Arc::new(WithStandIn::new(provider.clone(), stand_in.clone(), clock.clone())),
                }
            };
            Models {
                usual: aided(&models.usual),
                private: models.private.as_ref().map(aided),
            }
        }
    };
    let search = match settings.search.kind {
        SearchKind::Tavily => Tavily::new(&settings.search, secrets)?,
    };
    Ok((models, with_local, search))
}
