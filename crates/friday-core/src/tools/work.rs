//! Tools for Friday's own records: the work board (goals and tasks) and the schedule
//! (events and routines). They change only Friday's database, every change is undoable
//! (nothing is deleted) and every call is in the audit log, so they don't ask for
//! confirmation (docs/decisions/0006-confirm-external-side-effects.md).

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::{Duration, Local, NaiveTime, TimeZone, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::Tool;
use crate::llm::ToolSpec;
use crate::store::{EventChanges, GoalChanges, RoutineChanges, Store, TaskChanges, parse_local_datetime};

fn spec(name: &str, description: &str, properties: Value, required: &[&str]) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: description.into(),
        input_schema: json!({ "type": "object", "properties": properties, "required": required }),
    }
}

fn parse<T: DeserializeOwned>(input: Value) -> Result<T> {
    serde_json::from_value(input).context("invalid input")
}

fn id_property(kind: &str) -> Value {
    json!({ "type": "string", "description": format!("The {kind}'s id, to update it. Leave out to create a new {kind}.") })
}

const PRIORITY: &str = "1 high, 2 normal (default), 3 low.";
const CLEAR: &str = "An empty string clears it.";

pub struct ListWork {
    store: Arc<Store>,
}

impl ListWork {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }
}

#[derive(Deserialize)]
struct ListWorkInput {
    #[serde(default)]
    include_closed: bool,
}

#[async_trait]
impl Tool for ListWork {
    fn spec(&self) -> ToolSpec {
        spec(
            "list_work",
            "List the user's goals and tasks (the work board), with ids. Open items only unless \
             include_closed is true. Check this before adding a task or goal, to avoid duplicates.",
            json!({
                "include_closed": { "type": "boolean", "description": "Also list done and dropped items." }
            }),
            &[],
        )
    }

    async fn call(&self, input: Value) -> Result<String> {
        let input: ListWorkInput = parse(input)?;
        Ok(json!({
            "goals": self.store.list_goals(input.include_closed)?,
            "tasks": self.store.list_tasks(input.include_closed)?,
        })
        .to_string())
    }
}

pub struct SaveTask {
    store: Arc<Store>,
}

impl SaveTask {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }
}

#[async_trait]
impl Tool for SaveTask {
    fn spec(&self) -> ToolSpec {
        spec(
            "save_task",
            "Create a task, or update one by id (only the fields you give change). Mark work done \
             with status done; drop it with status dropped instead of deleting.",
            json!({
                "id": id_property("task"),
                "title": { "type": "string", "description": "Short and actionable. Required for a new task." },
                "notes": { "type": "string", "description": CLEAR },
                "status": { "type": "string", "enum": ["todo", "in_progress", "paused", "done", "dropped"] },
                "priority": { "type": "integer", "description": PRIORITY },
                "due": { "type": "string", "description": format!("Local YYYY-MM-DD or YYYY-MM-DDTHH:MM. {CLEAR}") },
                "estimate_minutes": { "type": "integer", "description": "Expected effort. 0 clears it." },
                "goal_id": { "type": "string", "description": format!("The goal this task serves. {CLEAR}") }
            }),
            &[],
        )
    }

    async fn call(&self, input: Value) -> Result<String> {
        let changes: TaskChanges = parse(input)?;
        Ok(serde_json::to_string(&self.store.save_task(changes)?)?)
    }
}

pub struct SaveGoal {
    store: Arc<Store>,
}

impl SaveGoal {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }
}

#[async_trait]
impl Tool for SaveGoal {
    fn spec(&self) -> ToolSpec {
        spec(
            "save_goal",
            "Create a goal (an outcome the user is working toward, such as passing a course), or \
             update one by id. Pause, finish or drop it with status.",
            json!({
                "id": id_property("goal"),
                "title": { "type": "string", "description": "Required for a new goal." },
                "notes": { "type": "string", "description": CLEAR },
                "status": { "type": "string", "enum": ["active", "paused", "done", "dropped"] },
                "priority": { "type": "integer", "description": PRIORITY },
                "target_date": { "type": "string", "description": format!("Local YYYY-MM-DD. {CLEAR}") }
            }),
            &[],
        )
    }

    async fn call(&self, input: Value) -> Result<String> {
        let changes: GoalChanges = parse(input)?;
        Ok(serde_json::to_string(&self.store.save_goal(changes)?)?)
    }
}

pub struct ListSchedule {
    store: Arc<Store>,
}

impl ListSchedule {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }
}

#[derive(Deserialize)]
struct ListScheduleInput {
    from: Option<String>,
    days: Option<u32>,
    #[serde(default)]
    include_cancelled: bool,
}

const MAX_SCHEDULE_DAYS: u32 = 62;

#[async_trait]
impl Tool for ListSchedule {
    fn spec(&self) -> ToolSpec {
        spec(
            "list_schedule",
            "List events in a date range plus the user's active weekly routines (sleep, classes, \
             gym...), with ids. Times are local with their UTC offset. Only events saved in \
             Friday so far; calendar sync comes later.",
            json!({
                "from": { "type": "string", "description": "Local YYYY-MM-DD (or date-time). Default: today." },
                "days": { "type": "integer", "description": "How many days to cover. Default 7, at most 62." },
                "include_cancelled": { "type": "boolean" }
            }),
            &[],
        )
    }

    async fn call(&self, input: Value) -> Result<String> {
        let input: ListScheduleInput = parse(input)?;
        let from = match &input.from {
            Some(from) => parse_local_datetime(from)?,
            None => {
                let midnight = Local::now().date_naive().and_time(NaiveTime::MIN);
                match Local.from_local_datetime(&midnight).earliest() {
                    Some(local) => local.with_timezone(&Utc),
                    None => Utc::now(),
                }
            }
        };
        let days = input.days.unwrap_or(7);
        if days == 0 || days > MAX_SCHEDULE_DAYS {
            bail!("days must be between 1 and {MAX_SCHEDULE_DAYS}");
        }
        let to = from + Duration::days(i64::from(days));
        Ok(json!({
            "events": self.store.list_events(from, to, input.include_cancelled)?,
            "routines": self.store.list_routines(false)?,
        })
        .to_string())
    }
}

pub struct SaveEvent {
    store: Arc<Store>,
}

impl SaveEvent {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }
}

#[async_trait]
impl Tool for SaveEvent {
    fn spec(&self) -> ToolSpec {
        spec(
            "save_event",
            "Create an event in Friday's own schedule (an exam, appointment or one-off commitment), \
             or update one by id. Cancel with status cancelled. This does not touch the user's \
             external calendars.",
            json!({
                "id": id_property("event"),
                "title": { "type": "string", "description": "Required for a new event." },
                "start": { "type": "string", "description": "Local YYYY-MM-DDTHH:MM, or YYYY-MM-DD for all-day. Required for a new event." },
                "end": { "type": "string", "description": "Default: an hour after start (a day for all-day)." },
                "all_day": { "type": "boolean" },
                "location": { "type": "string", "description": CLEAR },
                "notes": { "type": "string", "description": CLEAR },
                "status": { "type": "string", "enum": ["confirmed", "cancelled"] }
            }),
            &[],
        )
    }

    async fn call(&self, input: Value) -> Result<String> {
        let changes: EventChanges = parse(input)?;
        Ok(serde_json::to_string(&self.store.save_event(changes)?)?)
    }
}

pub struct SaveRoutine {
    store: Arc<Store>,
}

impl SaveRoutine {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }
}

#[async_trait]
impl Tool for SaveRoutine {
    fn spec(&self) -> ToolSpec {
        spec(
            "save_routine",
            "Create a weekly routine the planner must respect (sleep, classes, work, gym, meals), \
             or update one by id. Turn it off with active false.",
            json!({
                "id": id_property("routine"),
                "title": { "type": "string", "description": "Required for a new routine." },
                "kind": { "type": "string", "enum": ["sleep", "class", "work", "exercise", "meal", "study", "other"] },
                "days": {
                    "type": "array",
                    "items": { "type": "string", "enum": ["mon", "tue", "wed", "thu", "fri", "sat", "sun"] },
                    "description": "Required for a new routine."
                },
                "start_time": { "type": "string", "description": "Local HH:MM, 24-hour. Required for a new routine." },
                "end_time": { "type": "string", "description": "Local HH:MM. Earlier than start_time means it ends the next day." },
                "active": { "type": "boolean" },
                "notes": { "type": "string", "description": CLEAR }
            }),
            &[],
        )
    }

    async fn call(&self, input: Value) -> Result<String> {
        let changes: RoutineChanges = parse(input)?;
        Ok(serde_json::to_string(&self.store.save_routine(changes)?)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Arc<Store> {
        Arc::new(Store::open_in_memory().unwrap())
    }

    #[tokio::test]
    async fn tasks_round_trip_through_the_tools() {
        let store = store();
        let saved: Value = serde_json::from_str(
            &SaveTask::new(store.clone())
                .call(json!({"title": "Read chapter 3", "due": "2027-02-01", "priority": 1}))
                .await
                .unwrap(),
        )
        .unwrap();
        let listed: Value = serde_json::from_str(&ListWork::new(store).call(json!({})).await.unwrap()).unwrap();
        assert_eq!(listed["tasks"][0]["id"], saved["id"]);
        assert_eq!(listed["tasks"][0]["priority"], 1);
        assert_eq!(listed["goals"], json!([]));
    }

    #[tokio::test]
    async fn bad_input_becomes_an_error_for_the_model() {
        let store = store();
        assert!(
            SaveTask::new(store.clone())
                .call(json!({"status": "nope"}))
                .await
                .is_err()
        );
        assert!(
            SaveRoutine::new(store.clone())
                .call(json!({"title": "Gym"}))
                .await
                .is_err()
        );
        assert!(ListSchedule::new(store).call(json!({"days": 0})).await.is_err());
    }

    #[tokio::test]
    async fn schedule_lists_events_and_routines() {
        let store = store();
        SaveEvent::new(store.clone())
            .call(json!({"title": "Exam", "start": "2027-03-10T09:00"}))
            .await
            .unwrap();
        SaveRoutine::new(store.clone())
            .call(
                json!({"title": "Sleep", "kind": "sleep", "days": ["mon"], "start_time": "23:00", "end_time": "07:00"}),
            )
            .await
            .unwrap();
        let schedule: Value = serde_json::from_str(
            &ListSchedule::new(store.clone())
                .call(json!({"from": "2027-03-08", "days": 7}))
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(schedule["events"][0]["title"], "Exam");
        assert_eq!(schedule["routines"][0]["title"], "Sleep");

        let later: Value = serde_json::from_str(
            &ListSchedule::new(store)
                .call(json!({"from": "2027-03-11", "days": 7}))
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(later["events"], json!([]));
    }
}
