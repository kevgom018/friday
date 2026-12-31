//! The tools that call use cases: the web ones (`web.rs`), the user's mail (`mail.rs`), and those
//! for Friday's own records: the work board (goals and tasks) and the schedule (events and
//! routines). Each turns the model's JSON into a use case, the same one the CLI and the app call. They change only Friday's database, every change is undoable (nothing
//! is deleted) and every call is in the audit log, so they don't ask for confirmation
//! (docs/decisions/0006-confirm-external-side-effects.md).

mod mail;
mod plan;
mod web;

use std::sync::Arc;

use anyhow::{Context, Result};
use async_trait::async_trait;
use friday_application::planning::{Conflict, PlanService};
use friday_application::ports::{Tool, ToolContext, ToolOutput, ToolRegistry, ToolSpec};
use friday_application::schedule::ScheduleService;
use friday_application::work::WorkService;
use friday_domain::conversations::PrivateSources;
use friday_protocol::{CalendarEvent, CalendarEventChanges, ImportedDetails, Task};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::convert;

pub use mail::register_mail_tools;
pub use web::register_web_tools;

/// Adds the work-board, schedule and planning tools.
pub fn register_record_tools(
    registry: &mut ToolRegistry,
    work: Arc<WorkService>,
    schedule: Arc<ScheduleService>,
    plans: Arc<PlanService>,
) {
    registry.register(ListWork(work.clone()));
    registry.register(SaveTask(work.clone()));
    registry.register(SaveGoal(work));
    registry.register(ListSchedule(schedule.clone()));
    registry.register(SaveEvent {
        schedule: schedule.clone(),
        plans: plans.clone(),
    });
    registry.register(SaveRoutine(schedule));
    plan::register_plan_tools(registry, plans);
}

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

/// How much of an imported item's description to put in a list. Its link has the rest.
const DESCRIPTION_IN_LIST: usize = 300;

/// An answer with records in it. `private` says whose private content each one holds.
fn records(text: String, private: impl Iterator<Item = PrivateSources>, summary: String) -> ToolOutput {
    let mut all = PrivateSources::default();
    private.for_each(|private| all.add(&private));
    ToolOutput {
        summary: (!all.is_empty()).then_some(summary),
        private: all,
        ..text.into()
    }
}

/// A taken time, as an answer that the model can act on. Any other error stays one.
fn conflict(err: anyhow::Error) -> Result<ToolOutput> {
    let conflict = err.downcast::<Conflict>()?;
    let output = records(
        format!("Not saved: {conflict}. Ask the user which time they want, or whether to save it anyway."),
        [conflict.private.clone()].into_iter(),
        "something else is at that time".into(),
    );
    Ok(ToolOutput {
        is_error: true,
        ..output
    })
}

fn shorter(mut task: Task) -> Task {
    shorten(&mut task.imported);
    task
}

fn shorter_event(mut event: CalendarEvent) -> CalendarEvent {
    shorten(&mut event.imported);
    event
}

fn shorten(imported: &mut Option<ImportedDetails>) {
    if let Some(text) = imported.as_mut().and_then(|imported| imported.description.as_mut())
        && let Some((end, _)) = text.char_indices().nth(DESCRIPTION_IN_LIST)
    {
        text.truncate(end);
        text.push('…');
    }
}

const PRIORITY: &str = "1 high, 2 normal (default), 3 low.";
const CLEAR: &str = "An empty string clears it.";

struct ListWork(Arc<WorkService>);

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
             include_closed is true. Check this before adding a task or goal, to avoid duplicates. \
             Tasks with `imported` come from the account in `source`, such as Moodle: `submitted` means \
             handed in there, and `gone` that it's no longer there.",
            json!({
                "include_closed": { "type": "boolean", "description": "Also list done and dropped items." }
            }),
            &[],
        )
    }

    async fn call(&self, input: Value, _context: &ToolContext) -> Result<ToolOutput> {
        let input: ListWorkInput = parse(input)?;
        let board = self.0.board(input.include_closed).await?;
        let text = json!({
            "goals": board.goals.iter().map(convert::goal).collect::<Vec<_>>(),
            "tasks": board.tasks.iter().map(convert::task).map(shorter).collect::<Vec<_>>(),
        });
        let summary = format!("{} goals and {} tasks", board.goals.len(), board.tasks.len());
        let goals = board.goals.iter().map(|goal| goal.private.clone());
        let private = board.tasks.iter().map(|task| task.private()).chain(goals);
        Ok(records(text.to_string(), private, summary))
    }
}

struct SaveTask(Arc<WorkService>);

#[async_trait]
impl Tool for SaveTask {
    fn spec(&self) -> ToolSpec {
        spec(
            "save_task",
            "Create a task, or update one by id (only the fields you give change). Mark work done \
             with status done; drop it with status dropped instead of deleting. The title and due date of an \
             imported task can only be changed where it comes from.",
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

    async fn call(&self, input: Value, context: &ToolContext) -> Result<ToolOutput> {
        let task = convert::save_task(&self.0, parse(input)?, &context.private).await?;
        let private = self.0.private_in_task(&task.id).await?;
        let text = serde_json::to_string(&shorter(task))?;
        Ok(records(text, [private].into_iter(), "saved a task".into()))
    }
}

struct SaveGoal(Arc<WorkService>);

#[async_trait]
impl Tool for SaveGoal {
    fn spec(&self) -> ToolSpec {
        spec(
            "save_goal",
            "Create a goal (an outcome the user is working toward, such as passing a course), or \
             update one by id. Pause, finish or drop it with status. A milestone is a goal with a \
             parent_id: suggest some first, and save those the user picks.",
            json!({
                "id": id_property("goal"),
                "title": { "type": "string", "description": "Required for a new goal." },
                "notes": { "type": "string", "description": CLEAR },
                "status": { "type": "string", "enum": ["active", "paused", "done", "dropped"] },
                "priority": { "type": "integer", "description": PRIORITY },
                "target_date": { "type": "string", "description": format!("Local YYYY-MM-DD. {CLEAR}") },
                "parent_id": {
                    "type": "string",
                    "description": format!("The goal that this one is a milestone of. {CLEAR}")
                }
            }),
            &[],
        )
    }

    async fn call(&self, input: Value, context: &ToolContext) -> Result<ToolOutput> {
        let goal = convert::save_goal(&self.0, parse(input)?, &context.private).await?;
        let private = self.0.private_in_goal(&goal.id).await?;
        let text = serde_json::to_string(&goal)?;
        Ok(records(text, [private].into_iter(), "saved a goal".into()))
    }
}

struct ListSchedule(Arc<ScheduleService>);

#[derive(Deserialize)]
struct ListScheduleInput {
    from: Option<String>,
    days: Option<u32>,
    #[serde(default)]
    include_cancelled: bool,
}

#[async_trait]
impl Tool for ListSchedule {
    fn spec(&self) -> ToolSpec {
        spec(
            "list_schedule",
            "List events in a date range plus the user's active weekly routines (sleep, classes, \
             gym...), with ids. Times are local with their UTC offset. Events with `imported` were \
             copied from the calendar in `source`, such as Google; `gone` means cancelled or removed \
             there. `busy` says whether an event takes up the user's time. Work that's due is in list_work, \
             not here.",
            json!({
                "from": { "type": "string", "description": "Local YYYY-MM-DD (or date-time). Default: today." },
                "days": { "type": "integer", "description": "How many days to cover. Default 7, at most 62." },
                "include_cancelled": { "type": "boolean" }
            }),
            &[],
        )
    }

    async fn call(&self, input: Value, _context: &ToolContext) -> Result<ToolOutput> {
        let input: ListScheduleInput = parse(input)?;
        let schedule = self
            .0
            .list(input.from.as_deref(), input.days, input.include_cancelled)
            .await?;
        let events = &schedule.events;
        let text = json!({
            "events": events.iter().map(convert::event).map(shorter_event).collect::<Vec<_>>(),
            "routines": schedule.routines.iter().map(convert::routine).collect::<Vec<_>>(),
        });
        let summary = format!("{} events and {} routines", events.len(), schedule.routines.len());
        let routines = schedule.routines.iter().map(|routine| routine.private.clone());
        let private = events.iter().map(|event| event.private()).chain(routines);
        Ok(records(text.to_string(), private, summary))
    }
}

struct SaveEvent {
    schedule: Arc<ScheduleService>,
    plans: Arc<PlanService>,
}

#[derive(Deserialize)]
struct SaveEventInput {
    /// The user knows that something else is at that time.
    #[serde(default)]
    overlap_ok: bool,
    #[serde(flatten)]
    changes: CalendarEventChanges,
}

#[async_trait]
impl Tool for SaveEvent {
    fn spec(&self) -> ToolSpec {
        spec(
            "save_event",
            "Create an event in Friday's own schedule (an exam, appointment or one-off commitment), \
             or update one by id. Cancel with status cancelled. This does not touch the user's \
             external calendars, so an imported event's title, time and place can't be changed. Nothing is \
             planned during an event that's busy. When something else is at that time, nothing is saved \
             and you get what it is and other times: ask the user how to go on.",
            json!({
                "id": id_property("event"),
                "title": { "type": "string", "description": "Required for a new event." },
                "start": { "type": "string", "description": "Local YYYY-MM-DDTHH:MM, or YYYY-MM-DD for all-day. Required for a new event." },
                "end": { "type": "string", "description": "Default: an hour after start (a day for all-day)." },
                "all_day": { "type": "boolean" },
                "location": { "type": "string", "description": CLEAR },
                "notes": { "type": "string", "description": CLEAR },
                "status": { "type": "string", "enum": ["confirmed", "cancelled"] },
                "busy": { "type": "boolean", "description": "Whether it takes up the user's time. Leave out unless the user says." },
                "overlap_ok": { "type": "boolean", "description": "Save it although something else is at that time. Only after the user said so." }
            }),
            &[],
        )
    }

    async fn call(&self, input: Value, context: &ToolContext) -> Result<ToolOutput> {
        let SaveEventInput { overlap_ok, changes } = parse(input)?;
        let plans = (!overlap_ok).then_some(self.plans.as_ref());
        let event = match convert::save_event(&self.schedule, plans, changes, &context.private).await {
            Ok(event) => event,
            Err(err) => return conflict(err),
        };
        let private = self.schedule.private_in_event(&event.id).await?;
        let text = serde_json::to_string(&shorter_event(event))?;
        Ok(records(text, [private].into_iter(), "saved an event".into()))
    }
}

struct SaveRoutine(Arc<ScheduleService>);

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

    async fn call(&self, input: Value, context: &ToolContext) -> Result<ToolOutput> {
        let routine = convert::save_routine(&self.0, parse(input)?, &context.private).await?;
        Ok(records(
            serde_json::to_string(&routine)?,
            [context.private.clone()].into_iter(),
            "saved a routine".into(),
        ))
    }
}
