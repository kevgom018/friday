//! Copying the plan to Google Calendar, from end to end: a real database, and a pretend Google that
//! keeps what's written.

mod common;

use std::sync::Arc;

use chrono::{DateTime, TimeDelta, Utc};
use common::{NoEvents, Planner, at, error, span};
use friday_application::imports::ImportService;
use friday_application::planning::{Cleared, CopyService};
use friday_application::ports::{AccountItems, FoundItems, Question};
use friday_domain::Title;
use friday_domain::planning::{BlockEdit, BlockStatus};
use friday_domain::schedule::{Availability, EventImport, ImportedEvent, TimeSpan};
use friday_domain::work::ImportWindow;
use friday_infrastructure::accounts::Accounts;
use friday_infrastructure::accounts::google::GooglePlan;
use friday_infrastructure::secrets::MemorySecrets;
use friday_infrastructure::settings::TomlSettings;
use friday_testkit::{Deleting, FRIDAY, Script, fake_services};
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

/// Which events are there, by title.
fn titles(world: &World) -> Vec<String> {
    let mut titles: Vec<_> = world.google.agenda().shown().into_iter().map(|it| it.0).collect();
    titles.sort();
    titles
}

const MARKED: [&str; 2] = ["Not planned any more: Read", "Not planned any more: Write"];

impl World {
    /// The plan is taken back while Google does this with what Friday wants to delete.
    async fn undone(deleting: Deleting) -> Self {
        let world = Self::planned().await;
        world.copy.turn(true).await.unwrap();
        world.google.agenda().deleting = deleting;
        world.planner.plans.undo(None).await.unwrap();
        world.copy.sync().await.unwrap();
        world
    }

    fn deletions(&self) -> usize {
        let requests = self.google.google_requests();
        let is_deletion = |request: &&String| request.contains("/mcp/v1 ");
        requests.iter().filter(is_deletion).count()
    }

    async fn state(&self) -> (usize, usize) {
        let calendar = self.planner.view().await.calendar.unwrap();
        assert_eq!(calendar.problem, None);
        (calendar.leftovers, calendar.asking)
    }

    /// The user wants this one gone, and Google asks.
    async fn asked(&self, block: &str) -> (String, Question) {
        match self.copy.delete_leftover(block, None).await.unwrap() {
            Cleared::Asks { question, asked } => (question.to_string(), asked),
            _ => panic!("Google should ask"),
        }
    }
}

#[tokio::test]
async fn undoing_a_plan_deletes_what_was_written_and_planning_again_writes_it_again() {
    let world = World::undone(Deleting::Works).await;
    assert!(titles(&world).is_empty());
    assert_eq!(world.state().await, (0, 0));
    // Each was marked first, so that nothing that's half done looks planned.
    let events = world.google.agenda().events.clone();
    assert!(events.iter().all(|event| event["availability"] == "AVAILABILITY_FREE"));
    // The audit log has when it was, and not what it was about.
    use friday_domain::audit::{AuditLog, AuditQuery};
    let query = AuditQuery {
        limit: 50,
        ..Default::default()
    };
    let audit = AuditLog::list(&*world.planner.database, &query).await.unwrap();
    let deleted: Vec<_> = audit
        .iter()
        .filter(|entry| entry.record.tool == "delete_from_calendar")
        .collect();
    assert_eq!(deleted.len(), 2);
    assert!(deleted[0].record.detail().unwrap().contains("(60 min)"));
    assert!(!format!("{audit:?}").contains("Write"));

    world.copy.sync().await.unwrap();
    assert_eq!(world.deletions(), 2, "once each");
    let proposed = world.planner.make().await;
    world.planner.approve(&proposed).await.unwrap();
    world.copy.sync().await.unwrap();
    assert_eq!(titles(&world), ["Read", "Write"]);
    assert_eq!(world.planner.view().await.in_calendar.len(), 2);
}

#[tokio::test]
async fn skipping_a_block_and_taking_that_back_leaves_one_event() {
    let world = World::planned().await;
    world.copy.turn(true).await.unwrap();
    let block = world.planner.view().await.blocks[0].id.to_string();
    let edit = |edit| world.planner.plans.edit_block(&block, edit);
    edit(BlockEdit::Skip).await.unwrap();
    world.copy.sync().await.unwrap();
    assert_eq!(titles(&world).len(), 1);
    edit(BlockEdit::Restore).await.unwrap();
    world.copy.sync().await.unwrap();
    assert_eq!(titles(&world), ["Read", "Write"]);
}

#[tokio::test]
async fn when_google_asks_the_question_waits_for_the_user() {
    let world = World::undone(Deleting::Asks).await;
    assert_eq!(titles(&world), MARKED);
    assert_eq!(world.state().await, (2, 2));
    assert_eq!(world.deletions(), 1, "one question shows that Google asks");
    world.later(60);
    world.copy.sync().await.unwrap();
    assert_eq!(world.deletions(), 1, "and it isn't asked over and over");

    let waiting = world.copy.leftovers().await.unwrap();
    let block = |index: usize| waiting[index].leftover.block.id.to_string();
    let (first, second) = (block(0), block(1));
    // Google's own words and options, whatever they are.
    let (question, asked) = world.asked(&first).await;
    assert_eq!(
        (asked.product.as_str(), asked.tool.as_str()),
        ("Google Calendar", "delete_event")
    );
    assert!(asked.message.contains(&waiting[0].title));
    assert_eq!(asked.title, "Allow Friday to use delete_event?");
    let options: Vec<_> = asked
        .options
        .iter()
        .map(|it| (it.value.as_str(), it.label.as_str()))
        .collect();
    assert_eq!(options, [("ALLOW_ONCE", "Allow once"), ("DENY_ONCE", "Don't allow")]);

    // An answer that Google didn't offer, or to another question, goes nowhere.
    let before = world.deletions();
    assert!(
        world
            .copy
            .answer(&first, &question, Some("ALLOW_TOOL_ALWAYS"), None)
            .await
            .is_err()
    );
    assert!(
        world
            .copy
            .answer(&second, &question, Some("ALLOW_ONCE"), None)
            .await
            .is_err()
    );
    let (newer, _) = world.asked(&first).await;
    assert!(
        world
            .copy
            .answer(&first, &question, Some("ALLOW_ONCE"), None)
            .await
            .is_err()
    );
    assert_eq!(world.deletions(), before + 1);

    let answer = world
        .copy
        .answer(&first, &newer, Some("ALLOW_ONCE"), None)
        .await
        .unwrap();
    assert!(matches!(answer, Cleared::Gone));
    assert_eq!(world.state().await, (1, 1));
    // It was good for one time.
    assert!(
        world
            .copy
            .answer(&first, &newer, Some("ALLOW_ONCE"), None)
            .await
            .is_err()
    );

    // Closing it leaves the question open.
    let (question, _) = world.asked(&second).await;
    world.copy.answer(&second, &question, None, None).await.unwrap();
    assert_eq!(world.state().await, (1, 1));
    assert_eq!(titles(&world).len(), 1);

    // Saying no is an answer, and it can still be cleaned up later.
    let (question, _) = world.asked(&second).await;
    let answer = world
        .copy
        .answer(&second, &question, Some("DENY_ONCE"), None)
        .await
        .unwrap();
    assert!(matches!(answer, Cleared::Kept));
    assert_eq!(world.state().await, (1, 0));
    world.copy.sync().await.unwrap();
    assert_eq!(titles(&world).len(), 1);
    let (question, _) = world.asked(&second).await;
    world
        .copy
        .answer(&second, &question, Some("ALLOW_ONCE"), None)
        .await
        .unwrap();
    assert_eq!(world.state().await, (0, 0));
    assert!(titles(&world).is_empty());
}

#[tokio::test]
async fn an_answer_that_comes_after_a_change_deletes_nothing() {
    let world = World::planned().await;
    world.copy.turn(true).await.unwrap();
    world.google.agenda().deleting = Deleting::Asks;
    let edit = async |block: &str, edit| {
        world.planner.plans.edit_block(block, edit).await.unwrap();
        world.copy.sync().await.unwrap();
    };
    for block in world.planner.view().await.blocks {
        edit(&block.id.to_string(), BlockEdit::Skip).await;
    }
    let waiting = world.copy.leftovers().await.unwrap();
    let [first, second] = [0, 1].map(|index| waiting[index].leftover.clone());
    let (theirs, again) = (first.block.id.to_string(), second.block.id.to_string());
    let (question, _) = world.asked(&theirs).await;
    let (other, _) = world.asked(&again).await;

    // Meanwhile, the user makes one their own in Google Calendar, and wants the other back here.
    for event in &mut world.google.agenda().events {
        if event["id"] == json!(first.entry) {
            event["summary"] = json!("Dinner");
        }
    }
    edit(&again, BlockEdit::Restore).await;
    for (block, question) in [(&theirs, question), (&again, other)] {
        let before = titles(&world);
        world
            .copy
            .answer(block, &question, Some("ALLOW_ONCE"), None)
            .await
            .unwrap();
        assert_eq!(titles(&world), before);
    }
    assert_eq!(titles(&world).len(), 2);
    assert_eq!(world.planner.view().await.in_calendar.len(), 1);

    // Without the calendar, there's nothing to answer about.
    let (question, _) = {
        world.google.agenda().events.iter_mut().for_each(|event| {
            if event["summary"] == "Dinner" {
                event["summary"] = json!("Not planned any more: Dinner");
            }
        });
        world.asked(&theirs).await
    };
    world.copy.turn(false).await.unwrap();
    assert!(
        world
            .copy
            .answer(&theirs, &question, Some("ALLOW_ONCE"), None)
            .await
            .is_err()
    );
    assert_eq!(titles(&world).len(), 2);
}

#[tokio::test]
async fn what_google_doesnt_let_friday_delete_stays_marked() {
    let world = World::undone(Deleting::Blocked).await;
    assert_eq!(titles(&world), MARKED);
    assert_eq!(world.state().await, (2, 0));
    let tried = world.deletions();
    world.copy.sync().await.unwrap();
    assert_eq!(world.deletions(), tried, "she doesn't insist");
    let block = world.copy.leftovers().await.unwrap()[0].leftover.block.id.to_string();
    assert!(matches!(
        world.copy.delete_leftover(&block, None).await.unwrap(),
        Cleared::Refused
    ));
    // Google changes its mind.
    world.google.agenda().deleting = Deleting::Works;
    assert!(matches!(
        world.copy.delete_leftover(&block, None).await.unwrap(),
        Cleared::Gone
    ));
    assert_eq!(world.state().await, (1, 0));
}

#[tokio::test]
async fn only_events_that_are_still_as_friday_left_them_are_deleted() {
    let world = World::undone(Deleting::Asks).await;
    let waiting = world.copy.leftovers().await.unwrap();
    let change = |field: &str, value: Value| {
        let mut agenda = world.google.agenda();
        agenda.deleting = Deleting::Works;
        let entry = &waiting[0].leftover.entry;
        let event = agenda
            .events
            .iter_mut()
            .find(|event| event["id"] == json!(entry))
            .unwrap();
        std::mem::replace(&mut event[field], value)
    };
    let block = waiting[0].leftover.block.id.to_string();
    let other = friday_domain::planning::copy_note(waiting[1].leftover.block.id);
    for (field, value) in [
        ("description", json!("My notes")),
        ("description", json!(other)),
        ("summary", json!("Dinner")),
        ("attendees", json!([{"email": "ana@example.com"}])),
        ("recurrence", json!(["RRULE:FREQ=DAILY"])),
    ] {
        let before = change(field, value.clone());
        let cleared = world.copy.delete_leftover(&block, None).await.unwrap();
        assert!(matches!(cleared, Cleared::Kept), "{field}: {value}");
        change(field, if before.is_null() { json!([]) } else { before });
    }
    assert_eq!(titles(&world), MARKED);
    // A copy that the user made of it stays, note and all.
    let mut twin = world.google.agenda().events[0].clone();
    twin["id"] = json!("theirs");
    world.google.agenda().events.push(twin);
    for one in &waiting {
        let block = one.leftover.block.id.to_string();
        assert!(matches!(
            world.copy.delete_leftover(&block, None).await.unwrap(),
            Cleared::Gone
        ));
    }
    world.copy.sync().await.unwrap();
    assert_eq!(titles(&world).len(), 1);
}

#[tokio::test]
async fn a_deletion_whose_answer_got_lost_is_found_out() {
    let world = World::undone(Deleting::Asks).await;
    // Google deleted them, and Friday never heard.
    for event in &mut world.google.agenda().events {
        event["status"] = json!("cancelled");
    }
    world.copy.sync().await.unwrap();
    assert_eq!(world.state().await, (0, 0));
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
    assert!(problem.contains("confirm this yourself"), "{problem}");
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
    async fn fetch(&self, _window: ImportWindow, _calendars: Option<&[String]>) -> anyhow::Result<FoundItems> {
        Ok(FoundItems {
            events: EventImport {
                events: self.0.clone(),
                complete: true,
                ..Default::default()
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
        calendar: None,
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
    let google = friday_domain::integrations::Account::Google.integration();
    import
        .import(
            &mut friday_domain::integrations::Integration::new(google),
            &Google(events),
        )
        .await
        .unwrap();
    use friday_domain::schedule::EventRepository;
    let window = TimeSpan::new(at(1, 0), at(30, 0)).unwrap();
    let here = world.planner.database.list(window, true).await.unwrap();
    assert_eq!(here.len(), 1);
    assert_eq!(here[0].origin.external_id.as_deref(), Some("event:m1"));
}
