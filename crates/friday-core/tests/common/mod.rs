//! A planner on a real database, with a clock that tests set.
#![allow(dead_code)] // each test file uses its own part

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::{Local, NaiveDate, TimeZone};
use friday_application::planning::{ModelSource, PlanService, PlanView, Records};
use friday_application::ports::{ChatRequest, ChatResponse, Clock, EventPublisher, Models, Provider};
use friday_application::schedule::ScheduleService;
use friday_application::work::WorkService;
use friday_domain::assistant::{StopReason, Usage};
use friday_domain::audit::{AuditLog, AuditQuery};
use friday_domain::events::DomainEvent;
use friday_domain::messages::ContentBlock;
use friday_domain::planning::Limits;
use friday_domain::schedule::{CalendarEventChanges, TimeSpan};
use friday_domain::work::{DueDate, Estimate, TaskChanges};
use friday_domain::{Change, Timestamp, Title};
use friday_infrastructure::settings::TomlSettings;
use friday_infrastructure::sqlite::Database;

pub struct NoEvents;

impl EventPublisher for NoEvents {
    fn publish(&self, _event: DomainEvent) {}
}

pub struct FakeClock(pub Mutex<Timestamp>);

impl Clock for FakeClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

/// January 2027, on this computer's clock. The 11th is a Monday.
pub fn at(day: u32, hour: u32) -> chrono::DateTime<chrono::Utc> {
    let day = NaiveDate::from_ymd_opt(2027, 1, day).unwrap();
    let local = Local.from_local_datetime(&day.and_hms_opt(hour, 0, 0).unwrap());
    local.unwrap().to_utc()
}

pub fn span(day: u32, from: u32, to: u32) -> TimeSpan {
    TimeSpan::new(at(day, from), at(day, to)).unwrap()
}

pub struct Planner {
    pub clock: Arc<FakeClock>,
    pub database: Arc<Database>,
    pub work: Arc<WorkService>,
    pub schedule: Arc<ScheduleService>,
    pub plans: Arc<PlanService>,
}

impl Planner {
    pub fn new() -> Self {
        // A path where there's nothing gives the default settings: 09:00 to 21:00.
        Self::with_settings(Path::new("/nowhere/friday.toml"))
    }

    pub fn with_settings(path: &Path) -> Self {
        let database = Arc::new(Database::open_in_memory().unwrap());
        let events: Arc<dyn EventPublisher> = Arc::new(NoEvents);
        let clock = Arc::new(FakeClock(Mutex::new(Timestamp::new(at(11, 8)))));
        let records = Records {
            goals: database.clone(),
            tasks: database.clone(),
            calendar: database.clone(),
            routines: database.clone(),
            settings: Arc::new(TomlSettings::locate(Some(path)).unwrap()),
            plans: database.clone(),
            audit: database.clone(),
        };
        Self {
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
            plans: Arc::new(PlanService::new(records, events, clock.clone())),
            clock,
            database,
        }
    }

    pub fn go_to(&self, day: u32, hour: u32) {
        *self.clock.0.lock().unwrap() = Timestamp::new(at(day, hour));
    }

    pub async fn task(&self, title: &str, minutes: u32, due: &str) {
        let changes = TaskChanges {
            title: Some(Title::new(title).unwrap()),
            estimate: Change::Set(Estimate::from_minutes(minutes).unwrap()),
            due: Change::Set(DueDate::parse(due).unwrap()),
            ..Default::default()
        };
        self.work.create_task(changes).await.unwrap();
    }

    pub async fn event(&self, title: &str, span: TimeSpan) {
        let changes = CalendarEventChanges {
            title: Some(Title::new(title).unwrap()),
            start: Some(span.start()),
            end: Some(span.end()),
            ..Default::default()
        };
        self.schedule.create_event(changes).await.unwrap();
    }

    pub async fn make(&self) -> PlanView {
        self.plans.make(Limits::default()).await.unwrap()
    }

    pub async fn approve(&self, view: &PlanView) -> Result<PlanView> {
        let open = view.proposal.as_ref().unwrap();
        self.plans.approve(&open.id.to_string(), open.revision, None).await
    }

    pub async fn view(&self) -> PlanView {
        self.plans.view(None, None).await.unwrap()
    }

    pub async fn audited(&self) -> Vec<String> {
        let query = AuditQuery {
            limit: 50,
            ..Default::default()
        };
        let mut tools: Vec<_> = self
            .database
            .list(&query)
            .await
            .unwrap()
            .into_iter()
            .map(|entry| entry.record.tool)
            .collect();
        tools.reverse();
        tools
    }
}

pub fn error<T>(result: Result<T>) -> String {
    format!("{:#}", result.err().expect("an error"))
}

/// A model that always says the same, and remembers what it was asked.
pub struct Model {
    pub says: String,
    pub asked: Mutex<Vec<String>>,
    /// As if there's no connection.
    pub is_away: AtomicBool,
}

impl Model {
    pub fn times_asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

#[async_trait]
impl Provider for Model {
    fn name(&self) -> &str {
        "fake"
    }

    fn model(&self) -> String {
        "fake".into()
    }

    async fn chat(&self, request: ChatRequest<'_>) -> Result<ChatResponse> {
        assert!(request.tools.is_empty(), "it only gets to say something");
        self.asked.lock().unwrap().push(request.messages[0].text());
        if self.is_away.load(Ordering::SeqCst) {
            bail!("no connection");
        }
        Ok(ChatResponse {
            content: vec![ContentBlock::Text {
                text: self.says.clone(),
            }],
            stop_reason: StopReason::EndTurn,
            usage: Usage::default(),
        })
    }
}

pub fn model(says: serde_json::Value) -> (Arc<Model>, Models) {
    let model = Arc::new(Model {
        says: format!("Sure!\n{says}"),
        asked: Mutex::default(),
        is_away: AtomicBool::new(false),
    });
    let models = Models {
        usual: model.clone(),
        private: None,
    };
    (model, models)
}

pub struct Source(pub Models);

#[async_trait]
impl ModelSource for Source {
    async fn models(&self) -> Result<Models> {
        Ok(self.0.clone())
    }
}
