//! Pins the exact JSON the work-board and schedule tools return. The model reads these
//! strings, so a refactor must not change them by accident.

use std::path::Path;
use std::sync::Arc;

use friday_application::planning::{PlanService, Records};
use friday_application::ports::{Clock, EventPublisher, SystemClock, ToolContext, ToolRegistry};
use friday_application::schedule::ScheduleService;
use friday_application::work::WorkService;
use friday_core::tools::register_record_tools;
use friday_domain::conversations::ConversationId;
use friday_domain::events::DomainEvent;
use friday_infrastructure::settings::TomlSettings;
use friday_infrastructure::sqlite::Database;
use serde_json::{Value, json};

struct NoEvents;

impl EventPublisher for NoEvents {
    fn publish(&self, _event: DomainEvent) {}
}

fn registry() -> ToolRegistry {
    let database = Arc::new(Database::open_in_memory().unwrap());
    let events: Arc<dyn EventPublisher> = Arc::new(NoEvents);
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let work = WorkService::new(database.clone(), database.clone(), events.clone(), clock.clone());
    let schedule = ScheduleService::new(database.clone(), database.clone(), events.clone(), clock.clone());
    // A path where there's nothing gives the default settings.
    let settings = TomlSettings::locate(Some(Path::new("/nowhere/friday.toml"))).unwrap();
    let records = Records {
        goals: database.clone(),
        tasks: database.clone(),
        calendar: database.clone(),
        routines: database.clone(),
        settings: Arc::new(settings),
        plans: database.clone(),
        audit: database,
    };
    let plans = PlanService::new(records, events, clock);
    let mut registry = ToolRegistry::new();
    register_record_tools(&mut registry, Arc::new(work), Arc::new(schedule), Arc::new(plans));
    registry
}

async fn call(tools: &ToolRegistry, name: &str, input: Value) -> Result<String, String> {
    let tool = tools.get(name).unwrap();
    let context = ToolContext::new(ConversationId::new());
    let output = tool.call(input, &context).await;
    output.map(|output| output.text).map_err(|err| format!("{err:#}"))
}

/// Replaces the parts that differ on every run.
fn stable(raw: &str) -> String {
    let value: Value = serde_json::from_str(raw).unwrap();
    let mut text = raw.to_string();
    for (field, placeholder) in [
        ("id", "ID"),
        ("created_at", "T"),
        ("updated_at", "T"),
        ("goal_id", "GOAL"),
    ] {
        if let Some(found) = value[field].as_str() {
            text = text.replace(found, placeholder);
        }
    }
    text
}

#[tokio::test]
async fn saved_records_keep_their_shape() {
    let tools = registry();
    let goal = call(
        &tools,
        "save_goal",
        json!({"title": " Pass Calculus II ", "target_date": "2027-05-20", "notes": "Hard"}),
    )
    .await
    .unwrap();
    assert_eq!(
        stable(&goal),
        r#"{"id":"ID","title":"Pass Calculus II","notes":"Hard","status":"active","priority":2,"target_date":"2027-05-20","created_at":"T","updated_at":"T"}"#
    );
    let goal: Value = serde_json::from_str(&goal).unwrap();

    let task = call(
        &tools,
        "save_task",
        json!({"title": "Review", "due": "2027-01-15 18:00", "estimate_minutes": 90, "goal_id": goal["id"], "priority": 1}),
    )
    .await
    .unwrap();
    assert_eq!(
        stable(&task),
        r#"{"id":"ID","title":"Review","notes":null,"status":"todo","priority":1,"due":"2027-01-15T18:00","estimate_minutes":90,"goal_id":"GOAL","source":"user","external_id":null,"created_at":"T","updated_at":"T"}"#
    );
    let id = serde_json::from_str::<Value>(&task).unwrap()["id"].clone();
    let cleared = call(
        &tools,
        "save_task",
        json!({"id": id, "due": "", "estimate_minutes": 0, "goal_id": "", "status": "in_progress"}),
    )
    .await
    .unwrap();
    assert_eq!(
        stable(&cleared),
        r#"{"id":"ID","title":"Review","notes":null,"status":"in_progress","priority":1,"due":null,"estimate_minutes":null,"goal_id":null,"source":"user","external_id":null,"created_at":"T","updated_at":"T"}"#
    );

    let event = call(
        &tools,
        "save_event",
        json!({"title": "Exam", "start": "2027-01-15T09:00:00Z", "location": "204"}),
    )
    .await
    .unwrap();
    let event: Value = serde_json::from_str(&event).unwrap();
    let keys: Vec<&String> = event.as_object().unwrap().keys().collect();
    assert_eq!(keys.len(), 12);
    assert_eq!((&event["busy"], &event["busy_chosen"]), (&json!(true), &json!(false)));
    assert_eq!(event["all_day"], false);
    assert_eq!(event["status"], "confirmed");
    assert_eq!(event["source"], "user");
    let instant = |field: &str| chrono::DateTime::parse_from_str(event[field].as_str().unwrap(), "%Y-%m-%dT%H:%M%:z");
    assert_eq!(instant("start").unwrap().timestamp(), 1_800_003_600);
    assert_eq!(instant("end").unwrap().timestamp(), 1_800_003_600 + 3600);

    let routine = call(
        &tools,
        "save_routine",
        json!({"title": "Sleep", "kind": "sleep", "days": ["Sunday", "mon"], "start_time": "23:00", "end_time": "7:00"}),
    )
    .await
    .unwrap();
    assert_eq!(
        stable(&routine),
        r#"{"id":"ID","title":"Sleep","kind":"sleep","days":["mon","sun"],"start_time":"23:00","end_time":"07:00","active":true,"notes":null}"#
    );
}

#[tokio::test]
async fn error_messages_keep_teaching_the_model() {
    let tools = registry();
    for (tool, input, expected) in [
        ("save_task", json!({}), "a title is required"),
        (
            "save_task",
            json!({"title": "x", "priority": 5}),
            "priority must be 1 (high), 2 (normal) or 3 (low)",
        ),
        (
            "save_task",
            json!({"title": "x", "due": "soon"}),
            "`soon` is not a due date; use YYYY-MM-DD or YYYY-MM-DDTHH:MM (local time)",
        ),
        (
            "save_task",
            json!({"title": "x", "goal_id": "missing"}),
            "no goal `missing`",
        ),
        ("save_task", json!({"id": "missing"}), "no task `missing`"),
        (
            "save_goal",
            json!({"title": "x", "target_date": "May"}),
            "`May` is not a date; use YYYY-MM-DD",
        ),
        ("save_event", json!({"title": "x"}), "a new event needs a start"),
        (
            "save_event",
            json!({"title": "x", "start": "2027-01-15T10:00", "end": "2027-01-15T09:00"}),
            "the event must end after it starts",
        ),
        (
            "save_routine",
            json!({"title": "x"}),
            "a new routine needs days, start_time and end_time",
        ),
        (
            "save_routine",
            json!({"title": "x", "days": ["funday"]}),
            "`funday` is not a weekday; use mon, tue, wed, thu, fri, sat or sun",
        ),
        ("list_schedule", json!({"days": 0}), "days must be between 1 and 62"),
    ] {
        assert_eq!(call(&tools, tool, input).await.unwrap_err(), expected, "{tool}");
    }
}

#[tokio::test]
async fn saved_records_come_back_in_lists() {
    let tools = registry();
    let list = async |name: &str, input: Value| -> Value {
        serde_json::from_str(&call(&tools, name, input).await.unwrap()).unwrap()
    };
    let task = json!({"title": "Read chapter 3", "due": "2027-02-01", "priority": 1});
    call(&tools, "save_task", task).await.unwrap();
    let board = list("list_work", json!({})).await;
    assert_eq!(board["tasks"][0]["priority"], 1);
    assert_eq!(board["goals"], json!([]));

    let exam = json!({"title": "Exam", "start": "2027-03-10T09:00"});
    call(&tools, "save_event", exam).await.unwrap();
    let schedule = list("list_schedule", json!({"from": "2027-03-08", "days": 7})).await;
    assert_eq!(schedule["events"][0]["title"], "Exam");
    let later = list("list_schedule", json!({"from": "2027-03-11"})).await;
    assert_eq!(later["events"], json!([]));
}
