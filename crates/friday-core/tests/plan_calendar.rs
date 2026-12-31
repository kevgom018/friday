//! Copying the plan to Google Calendar, from end to end: a real database, and a pretend Google that
//! keeps what's written.

mod common;

use std::sync::Arc;

use chrono::{DateTime, TimeDelta, Utc};
use common::{NoEvents, Planner, at, error, span};
use friday_application::imports::ImportService;
use friday_application::planning::CopyService;
use friday_application::ports::{AccountItems, FoundItems};
use friday_domain::Title;
use friday_domain::planning::{BlockEdit, BlockStatus};
use friday_domain::schedule::{Availability, EventImport, ImportedEvent, TimeSpan};
use friday_domain::work::ImportWindow;
use friday_infrastructure::accounts::Accounts;
use friday_infrastructure::accounts::google::GooglePlan;
use friday_infrastructure::secrets::MemorySecrets;
use friday_infrastructure::settings::TomlSettings;
use friday_testkit::{FRIDAY, Script, fake_services};
use serde_json::{Value, json};

struct World {
    planner: Planner,
    google: Script,
    copy: Arc<CopyService>,
    _dir: tempfile::TempDir,
}

fn wire(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%S").to_string()
}

impl World {
    async fn new() -> Self {
        let planner = Planner::new();
        let google = Script::default();
        let port = fake_services(google.clone()).await;
        google.google(
            "/token",
            json!({"access_token": "a", "token_type": "Bearer", "expires_in": 3599}),
        );
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("friday.toml");
        std::fs::write(
            &config,
            format!("[google]\ntest_server = \"http://127.0.0.1:{port}/google\"\n"),
        )
        .unwrap();
        let secrets = Arc::new(MemorySecrets::default());
        let sign_in = json!({"client": {"id": "c", "secret": "s"}, "refresh_token": "r"});
        use friday_application::ports::SecretStore;
        secrets.set("google-plan", &sign_in.to_string()).unwrap();
        let settings = Arc::new(TomlSettings::locate(Some(&config)).unwrap());
        let copy = CopyService::new(
            planner.database.clone(),
            planner.database.clone(),
            Arc::new(GooglePlan::new(Accounts::new(secrets, settings))),
            planner.database.clone(),
            Arc::new(NoEvents),
            planner.clock.clone(),
            planner.plans.changed(),
        );
        Self {
            planner,
            google,
            copy: Arc::new(copy),
            _dir: dir,
        }
    }

    /// With two tasks planned and approved.
    async fn planned() -> Self {
        let world = Self::new().await;
        world.planner.task("Read", 60, "2027-01-15").await;
        world.planner.task("Write", 60, "2027-01-15").await;
        let proposed = world.planner.make().await;
        world.planner.approve(&proposed).await.unwrap();
        world
    }

    fn later(&self, minutes: i64) {
        let mut now = self.planner.clock.0.lock().unwrap();
        *now = friday_domain::Timestamp::new(now.instant() + TimeDelta::minutes(minutes));
    }

    fn changes(&self) -> usize {
        let is_change = |request: &&String| request.contains("create_event") || request.contains("update_event");
        self.google.google_requests().iter().filter(is_change).count()
    }
}

#[tokio::test]
async fn nothing_goes_there_before_the_user_turns_it_on_and_approves() {
    let world = World::new().await;
    world.planner.task("Read", 60, "2027-01-15").await;
    let proposed = world.planner.make().await;
    assert!(!world.copy.sync().await.unwrap());
    assert!(world.google.google_requests().is_empty());

    world.copy.turn(true).await.unwrap();
    assert_eq!(world.changes(), 0, "a proposal isn't a plan");
    world.planner.approve(&proposed).await.unwrap();
    world.copy.sync().await.unwrap();
    let view = world.planner.view().await;
    let block = &view.blocks[0];
    assert_eq!(
        world.google.agenda().shown(),
        [("Read".into(), wire(block.span.start()))]
    );
    assert!(view.in_calendar.contains(&block.id));
    let event = world.google.agenda().events[0].clone();
    assert_eq!(
        (&event["calendar"], &event["availability"]),
        (&json!(FRIDAY), &json!("AVAILABILITY_BUSY"))
    );

    for _ in 0..3 {
        world.copy.sync().await.unwrap();
        world.later(5);
    }
    assert_eq!(world.changes(), 1);
    // The audit log has what was written, and not what it's about.
    let audited = world.planner.audited().await;
    assert_eq!(
        audited,
        ["propose_plan", "copy_plan_on", "approve_plan", "write_to_calendar"]
    );
}

#[tokio::test]
async fn lost_answers_never_lead_to_a_second_copy() {
    let world = World::planned().await;
    world.google.agenda().lose_answers = 2;
    world.copy.turn(true).await.unwrap();
    let problem = |view: friday_application::planning::PlanView| view.calendar.unwrap().problem;
    assert!(problem(world.planner.view().await).is_some());
    for _ in 0..4 {
        let _ = world.copy.sync().await;
        world.later(3);
    }
    world.copy.sync().await.unwrap();
    assert_eq!(world.google.agenda().events.len(), 2);
    let view = world.planner.view().await;
    assert_eq!(view.in_calendar.len(), 2);
    assert_eq!(problem(view), None);
}

#[tokio::test]
async fn what_the_user_does_in_google_calendar_counts() {
    let world = World::planned().await;
    world.copy.turn(true).await.unwrap();
    let blocks = world.planner.view().await.blocks;
    {
        let mut agenda = world.google.agenda();
        let to = span(14, 19, 20);
        agenda.events[0]["start"] = json!({"dateTime": to.start().to_rfc3339()});
        agenda.events[0]["end"] = json!({"dateTime": to.end().to_rfc3339()});
        agenda.events[0]["summary"] = json!("My own words");
        agenda.events[1]["status"] = json!("cancelled");
    }
    world.later(30);
    let before = world.changes();
    world.copy.sync().await.unwrap();
    assert_eq!(world.changes(), before, "nothing is put back");
    let by_task = |view: &friday_application::planning::PlanView, block: usize| {
        *view.blocks.iter().find(|it| it.id == blocks[block].id).unwrap()
    };
    let view = world.planner.view().await;
    // The first event is that of whichever block was written first.
    let note = world.google.agenda().events[0]["description"]
        .as_str()
        .unwrap()
        .to_string();
    let first = usize::from(!note.contains(&blocks[0].id.to_string()));
    let moved = by_task(&view, first);
    assert_eq!((moved.span, moved.pinned), (span(14, 19, 20), true));
    assert_eq!(by_task(&view, 1 - first).status, BlockStatus::Skipped);

    // Moving it in Friday moves it there, and leaves the title that the user wrote.
    let time = friday_application::planning::NewTime {
        start: Some("2027-01-13T15:00".into()),
        minutes: None,
    };
    world
        .planner
        .plans
        .move_block(&moved.id.to_string(), &time)
        .await
        .unwrap();
    world.copy.sync().await.unwrap();
    assert_eq!(
        world.google.agenda().shown(),
        [("My own words".into(), wire(at(13, 15)))]
    );
}

/// The user moves a block in Google Calendar, and comes back to Friday.
#[tokio::test]
async fn looking_at_the_plan_looks_at_the_calendar_too_but_not_all_the_time() {
    let world = World::planned().await;
    world.copy.turn(true).await.unwrap();
    let copy = world.copy.clone();
    let running = tokio::spawn(async move { copy.keep_up_to_date().await });
    let move_to = |hour| {
        let to = span(14, hour, hour + 1);
        let mut agenda = world.google.agenda();
        agenda.events[0]["start"] = json!({"dateTime": to.start().to_rfc3339()});
        agenda.events[0]["end"] = json!({"dateTime": to.end().to_rfc3339()});
    };
    let is_at = async |hour| {
        let blocks = world.planner.view().await.blocks;
        blocks.iter().any(|block| block.span == span(14, hour, hour + 1))
    };
    let settle = || tokio::time::sleep(std::time::Duration::from_millis(800));
    settle().await;

    world.later(2);
    move_to(19);
    world.copy.look_soon();
    for _ in 0..100 {
        if is_at(19).await {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(is_at(19).await);

    settle().await;
    let asked = world.google.google_requests().len();
    move_to(17);
    for _ in 0..5 {
        world.copy.look_soon();
    }
    settle().await;
    assert_eq!(world.google.google_requests().len(), asked, "it looked a moment ago");
    world.later(2);
    world.copy.look_soon();
    settle().await;
    assert!(is_at(17).await);
    running.abort();
}

#[tokio::test]
async fn undoing_a_plan_marks_what_was_written() {
    let world = World::planned().await;
    world.copy.turn(true).await.unwrap();
    world.planner.plans.undo().await.unwrap();
    world.copy.sync().await.unwrap();
    let agenda = world.google.agenda();
    assert_eq!(agenda.events.len(), 2);
    for event in &agenda.events {
        assert!(event["summary"].as_str().unwrap().starts_with("Not planned any more: "));
        assert_eq!(event["availability"], "AVAILABILITY_FREE");
    }
}

#[tokio::test]
async fn off_and_on_again_writes_nothing_twice() {
    let world = World::planned().await;
    world.copy.turn(true).await.unwrap();
    let block = world.planner.view().await.blocks[0].id.to_string();
    world.copy.turn(false).await.unwrap();
    assert!(world.planner.view().await.calendar.is_none());
    world.planner.plans.edit_block(&block, BlockEdit::Skip).await.unwrap();
    let before = world.changes();
    assert!(!world.copy.sync().await.unwrap());
    assert_eq!(world.changes(), before);
    // The sign-in is forgotten too.
    assert!(error(world.copy.turn(true).await).contains("friday plan calendar on"));
}

#[tokio::test]
async fn google_can_refuse_and_friday_never_confirms_for_the_user() {
    let world = World::planned().await;
    world.google.agenda().confirm = true;
    world.copy.turn(true).await.unwrap();
    let problem = world.planner.view().await.calendar.unwrap().problem.unwrap();
    assert!(problem.contains("confirm this change yourself"), "{problem}");
    assert!(world.google.agenda().events.is_empty());

    world.google.agenda().refuse_sign_in = true;
    world.later(5);
    let problem = error(world.copy.sync().await);
    assert!(problem.contains("friday plan calendar on"), "{problem}");
    assert_eq!(world.planner.view().await.blocks.len(), 2, "the plan itself is fine");
}

#[tokio::test]
async fn friday_only_writes_to_a_calendar_that_the_user_made_for_her() {
    let world = World::planned().await;
    world
        .google
        .agenda()
        .calendars
        .retain(|calendar| calendar["id"] != FRIDAY);
    // One is the account's own, and the other is somebody else's.
    assert!(error(world.copy.turn(true).await).contains("no calendar called"));
    let own = |id: &str| json!({"id": id, "summary": "friday", "accessRole": "owner"});
    let more: Vec<Value> = ["a@group.calendar.google.com", "b@group.calendar.google.com"]
        .map(own)
        .into();
    world.google.agenda().calendars.extend(more);
    assert!(error(world.copy.turn(true).await).contains("2 calendars"));
    assert_eq!(world.changes(), 0);
    assert!(world.planner.view().await.calendar.is_none());
}

struct Google(Vec<ImportedEvent>);

#[async_trait::async_trait]
impl AccountItems for Google {
    async fn fetch(&self, _window: ImportWindow) -> anyhow::Result<FoundItems> {
        Ok(FoundItems {
            events: EventImport {
                events: self.0.clone(),
                complete: true,
            },
            ..Default::default()
        })
    }
}

#[tokio::test]
async fn copies_that_come_back_with_the_users_calendar_arent_events() {
    let world = World::planned().await;
    world.copy.turn(true).await.unwrap();
    // The reader puts what kind of thing it is before Google's id.
    let seen = |event: &Value| ImportedEvent {
        external_id: format!("event:{}", event["id"].as_str().unwrap()),
        title: Title::new(event["summary"].as_str().unwrap()).unwrap(),
        span: span(12, 10, 11),
        all_day: false,
        location: None,
        description: event["description"].as_str().map(str::to_string),
        link: None,
        availability: Availability::Busy,
    };
    let mut events: Vec<_> = world.google.agenda().events.iter().map(seen).collect();
    // The user can write over the note, and anyone can write something like it.
    events[0].description = None;
    let mut meeting = events[1].clone();
    meeting.external_id = "event:m1".into();
    meeting.description = Some("friday-block-00000000-0000-4000-8000-000000000000".into());
    events.push(meeting);
    let import = ImportService::new(
        world.planner.database.clone(),
        world.planner.database.clone(),
        world.planner.database.clone(),
        Arc::new(NoEvents),
        world.planner.clock.clone(),
    );
    import
        .import(friday_domain::integrations::Account::Google, &Google(events))
        .await
        .unwrap();
    use friday_domain::schedule::EventRepository;
    let window = TimeSpan::new(at(1, 0), at(30, 0)).unwrap();
    let here = world.planner.database.list(window, true).await.unwrap();
    assert_eq!(here.len(), 1);
    assert_eq!(here[0].origin.external_id.as_deref(), Some("event:m1"));
}
