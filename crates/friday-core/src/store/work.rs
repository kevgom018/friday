//! What Friday helps with: goals, tasks, events and routines (the work board and the
//! schedule).
//!
//! Each kind has a `save_*` that creates (no `id`) or updates (with `id`). In the
//! `*Changes` structs a missing field is left alone and an empty string clears an
//! optional field. Nothing is deleted: tasks and goals are dropped, events cancelled and
//! routines deactivated, so every change can be undone.

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::time::{parse_clock, parse_local_date, parse_local_datetime, parse_local_due, to_local};
use super::{Store, enum_from_sql, enum_to_sql, new_id, now};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    Active,
    Paused,
    Done,
    Dropped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Todo,
    InProgress,
    Paused,
    Done,
    Dropped,
}

impl TaskStatus {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Todo | Self::InProgress | Self::Paused)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventStatus {
    Confirmed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutineKind {
    Sleep,
    Class,
    Work,
    Exercise,
    Meal,
    Study,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Goal {
    pub id: String,
    pub title: String,
    pub notes: Option<String>,
    pub status: GoalStatus,
    /// 1 high, 2 normal, 3 low.
    pub priority: u8,
    /// Local date, `YYYY-MM-DD`.
    pub target_date: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct GoalChanges {
    pub id: Option<String>,
    pub title: Option<String>,
    pub notes: Option<String>,
    pub status: Option<GoalStatus>,
    pub priority: Option<u8>,
    pub target_date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub notes: Option<String>,
    pub status: TaskStatus,
    pub priority: u8,
    /// Local `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`.
    pub due: Option<String>,
    pub estimate_minutes: Option<u32>,
    pub goal_id: Option<String>,
    pub source: String,
    pub external_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TaskChanges {
    pub id: Option<String>,
    pub title: Option<String>,
    pub notes: Option<String>,
    pub status: Option<TaskStatus>,
    pub priority: Option<u8>,
    pub due: Option<String>,
    /// 0 clears it.
    pub estimate_minutes: Option<u32>,
    pub goal_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub title: String,
    /// Local time with UTC offset, e.g. `2027-01-15T09:00-04:00`.
    pub start: String,
    pub end: String,
    pub all_day: bool,
    pub location: Option<String>,
    pub notes: Option<String>,
    pub status: EventStatus,
    pub source: String,
    pub external_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct EventChanges {
    pub id: Option<String>,
    pub title: Option<String>,
    /// Local `YYYY-MM-DDTHH:MM`, RFC 3339, or `YYYY-MM-DD` for all-day events.
    pub start: Option<String>,
    /// Defaults to an hour after `start` (the end of the day for all-day events).
    pub end: Option<String>,
    pub all_day: Option<bool>,
    pub location: Option<String>,
    pub notes: Option<String>,
    pub status: Option<EventStatus>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Routine {
    pub id: String,
    pub title: String,
    pub kind: RoutineKind,
    /// Lowercase three-letter days, e.g. `["mon", "wed", "fri"]`.
    pub days: Vec<String>,
    /// Local `HH:MM`. An end earlier than the start means it ends the next day.
    pub start_time: String,
    pub end_time: String,
    pub active: bool,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RoutineChanges {
    pub id: Option<String>,
    pub title: Option<String>,
    pub kind: Option<RoutineKind>,
    pub days: Option<Vec<String>>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub active: Option<bool>,
    pub notes: Option<String>,
}

const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// Applies an optional-text change: missing keeps, empty clears, anything else sets.
fn apply_text(current: &mut Option<String>, change: Option<String>) {
    if let Some(value) = change {
        let value = value.trim().to_string();
        *current = if value.is_empty() { None } else { Some(value) };
    }
}

fn apply_validated(
    current: &mut Option<String>,
    change: Option<String>,
    validate: impl Fn(&str) -> Result<String>,
) -> Result<()> {
    if let Some(value) = change {
        *current = if value.trim().is_empty() {
            None
        } else {
            Some(validate(&value)?)
        };
    }
    Ok(())
}

fn required_title(title: Option<String>) -> Result<String> {
    match title.map(|title| title.trim().to_string()) {
        Some(title) if !title.is_empty() => Ok(title),
        _ => bail!("a title is required"),
    }
}

fn check_priority(priority: u8) -> Result<u8> {
    if !(1..=3).contains(&priority) {
        bail!("priority must be 1 (high), 2 (normal) or 3 (low)");
    }
    Ok(priority)
}

fn normalize_days(days: Vec<String>) -> Result<Vec<String>> {
    let mut normalized = Vec::new();
    for day in days {
        let day = day.trim().to_lowercase();
        let short: String = day.chars().take(3).collect();
        if !WEEKDAYS.contains(&short.as_str()) {
            bail!("`{day}` is not a weekday; use mon, tue, wed, thu, fri, sat or sun");
        }
        if !normalized.contains(&short) {
            normalized.push(short);
        }
    }
    if normalized.is_empty() {
        bail!("a routine needs at least one day");
    }
    normalized.sort_by_key(|day| WEEKDAYS.iter().position(|known| known == day));
    Ok(normalized)
}

fn goal_row(row: &Row<'_>) -> rusqlite::Result<Goal> {
    Ok(Goal {
        id: row.get(0)?,
        title: row.get(1)?,
        notes: row.get(2)?,
        status: enum_from_sql(row.get(3)?)?,
        priority: row.get(4)?,
        target_date: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

fn task_row(row: &Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: row.get(0)?,
        title: row.get(1)?,
        notes: row.get(2)?,
        status: enum_from_sql(row.get(3)?)?,
        priority: row.get(4)?,
        due: row.get(5)?,
        estimate_minutes: row.get(6)?,
        goal_id: row.get(7)?,
        source: row.get(8)?,
        external_id: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

/// Events as stored: instants in UTC.
struct EventRecord {
    id: String,
    title: String,
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
    all_day: bool,
    location: Option<String>,
    notes: Option<String>,
    status: EventStatus,
    source: String,
    external_id: Option<String>,
}

impl EventRecord {
    fn view(self) -> Event {
        Event {
            id: self.id,
            title: self.title,
            start: to_local(&self.starts_at),
            end: to_local(&self.ends_at),
            all_day: self.all_day,
            location: self.location,
            notes: self.notes,
            status: self.status,
            source: self.source,
            external_id: self.external_id,
        }
    }
}

fn utc(text: String) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(&text)
        .map(|instant| instant.with_timezone(&Utc))
        .map_err(|err| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(err)))
}

fn utc_text(instant: &DateTime<Utc>) -> String {
    instant.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn event_row(row: &Row<'_>) -> rusqlite::Result<EventRecord> {
    Ok(EventRecord {
        id: row.get(0)?,
        title: row.get(1)?,
        starts_at: utc(row.get(2)?)?,
        ends_at: utc(row.get(3)?)?,
        all_day: row.get(4)?,
        location: row.get(5)?,
        notes: row.get(6)?,
        status: enum_from_sql(row.get(7)?)?,
        source: row.get(8)?,
        external_id: row.get(9)?,
    })
}

fn routine_row(row: &Row<'_>) -> rusqlite::Result<Routine> {
    let days: String = row.get(3)?;
    Ok(Routine {
        id: row.get(0)?,
        title: row.get(1)?,
        kind: enum_from_sql(row.get(2)?)?,
        days: days.split(',').map(str::to_string).collect(),
        start_time: row.get(4)?,
        end_time: row.get(5)?,
        active: row.get(6)?,
        notes: row.get(7)?,
    })
}

const GOAL_COLUMNS: &str = "id, title, notes, status, priority, target_date, created_at, updated_at";
const TASK_COLUMNS: &str =
    "id, title, notes, status, priority, due, estimate_minutes, goal_id, source, external_id, created_at, updated_at";
const EVENT_COLUMNS: &str = "id, title, starts_at, ends_at, all_day, location, notes, status, source, external_id";
const ROUTINE_COLUMNS: &str = "id, title, kind, days, start_time, end_time, active, notes";

impl Store {
    // --- goals -------------------------------------------------------------------------

    pub fn goal(&self, id: &str) -> Result<Option<Goal>> {
        let sql = format!("SELECT {GOAL_COLUMNS} FROM goals WHERE id = ?1");
        Ok(self.db().query_row(&sql, [id], goal_row).optional()?)
    }

    /// Highest priority first. Closed goals (done, dropped) only if asked for.
    pub fn list_goals(&self, include_closed: bool) -> Result<Vec<Goal>> {
        let sql = format!(
            "SELECT {GOAL_COLUMNS} FROM goals
             WHERE ?1 OR status IN ('active', 'paused')
             ORDER BY status = 'paused', priority, COALESCE(target_date, '9999'), created_at"
        );
        let db = self.db();
        let mut statement = db.prepare(&sql)?;
        let rows = statement.query_map([include_closed], goal_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_goal(&self, changes: GoalChanges) -> Result<Goal> {
        let mut goal = match &changes.id {
            Some(id) => self.goal(id)?.with_context(|| format!("no goal `{id}`"))?,
            None => Goal {
                id: new_id(),
                title: required_title(changes.title.clone())?,
                notes: None,
                status: GoalStatus::Active,
                priority: 2,
                target_date: None,
                created_at: now(),
                updated_at: now(),
            },
        };
        if let Some(title) = changes.title {
            goal.title = required_title(Some(title))?;
        }
        apply_text(&mut goal.notes, changes.notes);
        goal.status = changes.status.unwrap_or(goal.status);
        goal.priority = check_priority(changes.priority.unwrap_or(goal.priority))?;
        apply_validated(&mut goal.target_date, changes.target_date, |text| {
            Ok(parse_local_date(text)?.format("%Y-%m-%d").to_string())
        })?;
        goal.updated_at = now();

        self.db().execute(
            "INSERT INTO goals (id, title, notes, status, priority, target_date, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (id) DO UPDATE SET title = ?2, notes = ?3, status = ?4, priority = ?5,
                 target_date = ?6, updated_at = ?8",
            params![
                goal.id,
                goal.title,
                goal.notes,
                enum_to_sql(&goal.status),
                goal.priority,
                goal.target_date,
                goal.created_at,
                goal.updated_at
            ],
        )?;
        Ok(goal)
    }

    // --- tasks -------------------------------------------------------------------------

    pub fn task(&self, id: &str) -> Result<Option<Task>> {
        let sql = format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = ?1");
        Ok(self.db().query_row(&sql, [id], task_row).optional()?)
    }

    /// Soonest due first, then by priority. Closed tasks (done, dropped) only if asked for.
    pub fn list_tasks(&self, include_closed: bool) -> Result<Vec<Task>> {
        let sql = format!(
            "SELECT {TASK_COLUMNS} FROM tasks
             WHERE ?1 OR status IN ('todo', 'in_progress', 'paused')
             ORDER BY status IN ('done', 'dropped'), status = 'paused', COALESCE(due, '9999'), priority, created_at"
        );
        let db = self.db();
        let mut statement = db.prepare(&sql)?;
        let rows = statement.query_map([include_closed], task_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_task(&self, changes: TaskChanges) -> Result<Task> {
        let mut task = match &changes.id {
            Some(id) => self.task(id)?.with_context(|| format!("no task `{id}`"))?,
            None => Task {
                id: new_id(),
                title: required_title(changes.title.clone())?,
                notes: None,
                status: TaskStatus::Todo,
                priority: 2,
                due: None,
                estimate_minutes: None,
                goal_id: None,
                source: "user".into(),
                external_id: None,
                created_at: now(),
                updated_at: now(),
            },
        };
        if let Some(title) = changes.title {
            task.title = required_title(Some(title))?;
        }
        apply_text(&mut task.notes, changes.notes);
        task.status = changes.status.unwrap_or(task.status);
        task.priority = check_priority(changes.priority.unwrap_or(task.priority))?;
        apply_validated(&mut task.due, changes.due, parse_local_due)?;
        if let Some(minutes) = changes.estimate_minutes {
            task.estimate_minutes = (minutes > 0).then_some(minutes);
        }
        apply_validated(&mut task.goal_id, changes.goal_id, |id| match self.goal(id.trim())? {
            Some(goal) => Ok(goal.id),
            None => bail!("no goal `{id}`"),
        })?;
        task.updated_at = now();

        self.db().execute(
            "INSERT INTO tasks (id, title, notes, status, priority, due, estimate_minutes, goal_id, source,
                                external_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT (id) DO UPDATE SET title = ?2, notes = ?3, status = ?4, priority = ?5, due = ?6,
                 estimate_minutes = ?7, goal_id = ?8, updated_at = ?12",
            params![
                task.id,
                task.title,
                task.notes,
                enum_to_sql(&task.status),
                task.priority,
                task.due,
                task.estimate_minutes,
                task.goal_id,
                task.source,
                task.external_id,
                task.created_at,
                task.updated_at
            ],
        )?;
        Ok(task)
    }

    // --- events ------------------------------------------------------------------------

    pub fn event(&self, id: &str) -> Result<Option<Event>> {
        Ok(self.event_record(id)?.map(EventRecord::view))
    }

    fn event_record(&self, id: &str) -> Result<Option<EventRecord>> {
        let sql = format!("SELECT {EVENT_COLUMNS} FROM events WHERE id = ?1");
        Ok(self.db().query_row(&sql, [id], event_row).optional()?)
    }

    /// Events overlapping `[from, to)`, earliest first. Cancelled ones only if asked for.
    pub fn list_events(&self, from: DateTime<Utc>, to: DateTime<Utc>, include_cancelled: bool) -> Result<Vec<Event>> {
        let sql = format!(
            "SELECT {EVENT_COLUMNS} FROM events
             WHERE starts_at < ?2 AND ends_at > ?1 AND (?3 OR status = 'confirmed')
             ORDER BY starts_at, ends_at"
        );
        let db = self.db();
        let mut statement = db.prepare(&sql)?;
        let rows = statement.query_map(params![utc_text(&from), utc_text(&to), include_cancelled], event_row)?;
        Ok(rows
            .map(|row| row.map(EventRecord::view))
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_event(&self, changes: EventChanges) -> Result<Event> {
        let mut record = match &changes.id {
            Some(id) => self.event_record(id)?.with_context(|| format!("no event `{id}`"))?,
            None => {
                let Some(start) = &changes.start else {
                    bail!("a new event needs a start");
                };
                let starts_at = parse_local_datetime(start)?;
                EventRecord {
                    id: new_id(),
                    title: required_title(changes.title.clone())?,
                    starts_at,
                    ends_at: starts_at,
                    all_day: false,
                    location: None,
                    notes: None,
                    status: EventStatus::Confirmed,
                    source: "user".into(),
                    external_id: None,
                }
            }
        };
        let is_new = changes.id.is_none();
        if let Some(title) = changes.title {
            record.title = required_title(Some(title))?;
        }
        record.all_day = changes.all_day.unwrap_or(record.all_day);
        let duration = record.ends_at - record.starts_at;
        if let Some(start) = &changes.start {
            record.starts_at = parse_local_datetime(start)?;
        }
        record.ends_at = match &changes.end {
            Some(end) => parse_local_datetime(end)?,
            // A new start without a new end keeps the event's length; new events default
            // to an hour, or a whole day when all-day.
            None if is_new && record.all_day => record.starts_at + chrono::Duration::days(1),
            None if is_new => record.starts_at + chrono::Duration::hours(1),
            None => record.starts_at + duration,
        };
        if record.ends_at <= record.starts_at {
            bail!("the event must end after it starts");
        }
        apply_text(&mut record.location, changes.location);
        apply_text(&mut record.notes, changes.notes);
        record.status = changes.status.unwrap_or(record.status);

        let at = now();
        self.db().execute(
            "INSERT INTO events (id, title, starts_at, ends_at, all_day, location, notes, status, source,
                                 external_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
             ON CONFLICT (id) DO UPDATE SET title = ?2, starts_at = ?3, ends_at = ?4, all_day = ?5,
                 location = ?6, notes = ?7, status = ?8, updated_at = ?11",
            params![
                record.id,
                record.title,
                utc_text(&record.starts_at),
                utc_text(&record.ends_at),
                record.all_day,
                record.location,
                record.notes,
                enum_to_sql(&record.status),
                record.source,
                record.external_id,
                at
            ],
        )?;
        Ok(record.view())
    }

    // --- routines ----------------------------------------------------------------------

    pub fn routine(&self, id: &str) -> Result<Option<Routine>> {
        let sql = format!("SELECT {ROUTINE_COLUMNS} FROM routines WHERE id = ?1");
        Ok(self.db().query_row(&sql, [id], routine_row).optional()?)
    }

    /// By start time. Inactive routines only if asked for.
    pub fn list_routines(&self, include_inactive: bool) -> Result<Vec<Routine>> {
        let sql = format!(
            "SELECT {ROUTINE_COLUMNS} FROM routines WHERE ?1 OR active = 1 ORDER BY active DESC, start_time, title"
        );
        let db = self.db();
        let mut statement = db.prepare(&sql)?;
        let rows = statement.query_map([include_inactive], routine_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_routine(&self, changes: RoutineChanges) -> Result<Routine> {
        let is_new = changes.id.is_none();
        let mut routine = match &changes.id {
            Some(id) => self.routine(id)?.with_context(|| format!("no routine `{id}`"))?,
            None => Routine {
                id: new_id(),
                title: required_title(changes.title.clone())?,
                kind: RoutineKind::Other,
                days: Vec::new(),
                start_time: String::new(),
                end_time: String::new(),
                active: true,
                notes: None,
            },
        };
        if let Some(title) = changes.title {
            routine.title = required_title(Some(title))?;
        }
        routine.kind = changes.kind.unwrap_or(routine.kind);
        if let Some(days) = changes.days {
            routine.days = normalize_days(days)?;
        }
        if let Some(start) = changes.start_time {
            routine.start_time = parse_clock(&start)?;
        }
        if let Some(end) = changes.end_time {
            routine.end_time = parse_clock(&end)?;
        }
        if is_new && (routine.days.is_empty() || routine.start_time.is_empty() || routine.end_time.is_empty()) {
            bail!("a new routine needs days, start_time and end_time");
        }
        routine.active = changes.active.unwrap_or(routine.active);
        apply_text(&mut routine.notes, changes.notes);

        let at = now();
        self.db().execute(
            "INSERT INTO routines (id, title, kind, days, start_time, end_time, active, notes, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
             ON CONFLICT (id) DO UPDATE SET title = ?2, kind = ?3, days = ?4, start_time = ?5, end_time = ?6,
                 active = ?7, notes = ?8, updated_at = ?9",
            params![
                routine.id,
                routine.title,
                enum_to_sql(&routine.kind),
                routine.days.join(","),
                routine.start_time,
                routine.end_time,
                routine.active,
                routine.notes,
                at
            ],
        )?;
        Ok(routine)
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Local, TimeZone};

    use super::*;

    #[test]
    fn tasks_create_update_and_clear() {
        let store = Store::open_in_memory().unwrap();
        let goal = store
            .save_goal(GoalChanges {
                title: Some("Pass Calculus II".into()),
                target_date: Some("2027-05-20".into()),
                ..Default::default()
            })
            .unwrap();
        let task = store
            .save_task(TaskChanges {
                title: Some("Review chapter 7".into()),
                due: Some("2027-01-15 18:00".into()),
                estimate_minutes: Some(90),
                goal_id: Some(goal.id.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(task.status, TaskStatus::Todo);
        assert_eq!(task.due.as_deref(), Some("2027-01-15T18:00"));

        let task = store
            .save_task(TaskChanges {
                id: Some(task.id.clone()),
                status: Some(TaskStatus::InProgress),
                due: Some(String::new()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(task.due, None);
        assert_eq!(task.title, "Review chapter 7");
        assert_eq!(task.goal_id.as_deref(), Some(goal.id.as_str()));
        assert_eq!(store.task(&task.id).unwrap().unwrap(), task);

        store
            .save_task(TaskChanges {
                id: Some(task.id.clone()),
                status: Some(TaskStatus::Done),
                ..Default::default()
            })
            .unwrap();
        assert!(store.list_tasks(false).unwrap().is_empty());
        assert_eq!(store.list_tasks(true).unwrap().len(), 1);
    }

    #[test]
    fn bad_task_input_is_rejected() {
        let store = Store::open_in_memory().unwrap();
        assert!(store.save_task(TaskChanges::default()).is_err());
        let bad = |changes: TaskChanges| {
            store
                .save_task(TaskChanges {
                    title: Some("x".into()),
                    ..changes
                })
                .is_err()
        };
        assert!(bad(TaskChanges {
            priority: Some(5),
            ..Default::default()
        }));
        assert!(bad(TaskChanges {
            due: Some("soon".into()),
            ..Default::default()
        }));
        assert!(bad(TaskChanges {
            goal_id: Some("missing".into()),
            ..Default::default()
        }));
        assert!(
            store
                .save_task(TaskChanges {
                    id: Some("missing".into()),
                    ..Default::default()
                })
                .is_err()
        );
    }

    #[test]
    fn goals_sort_and_close() {
        let store = Store::open_in_memory().unwrap();
        let low = store
            .save_goal(GoalChanges {
                title: Some("Learn guitar".into()),
                priority: Some(3),
                ..Default::default()
            })
            .unwrap();
        let high = store
            .save_goal(GoalChanges {
                title: Some("Graduate".into()),
                priority: Some(1),
                ..Default::default()
            })
            .unwrap();
        let ids = |goals: Vec<Goal>| goals.into_iter().map(|goal| goal.id).collect::<Vec<_>>();
        assert_eq!(ids(store.list_goals(false).unwrap()), [high.id.clone(), low.id.clone()]);
        store
            .save_goal(GoalChanges {
                id: Some(low.id.clone()),
                status: Some(GoalStatus::Dropped),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(ids(store.list_goals(false).unwrap()), [high.id]);
    }

    #[test]
    fn events_default_lengths_and_ranges() {
        let store = Store::open_in_memory().unwrap();
        let exam = store
            .save_event(EventChanges {
                title: Some("Calculus exam".into()),
                start: Some("2027-01-15T09:00".into()),
                location: Some("Room 204".into()),
                ..Default::default()
            })
            .unwrap();
        let local = |h| {
            Local
                .with_ymd_and_hms(2027, 1, 15, h, 0, 0)
                .unwrap()
                .with_timezone(&Utc)
        };
        assert_eq!(parse_local_datetime(&exam.end).unwrap(), local(10));

        // Moving the start keeps the length.
        let moved = store
            .save_event(EventChanges {
                id: Some(exam.id.clone()),
                start: Some("2027-01-15T13:00".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(parse_local_datetime(&moved.end).unwrap(), local(14));

        assert_eq!(store.list_events(local(0), local(23), false).unwrap().len(), 1);
        assert!(store.list_events(local(14), local(23), false).unwrap().is_empty());

        store
            .save_event(EventChanges {
                id: Some(exam.id.clone()),
                status: Some(EventStatus::Cancelled),
                ..Default::default()
            })
            .unwrap();
        assert!(store.list_events(local(0), local(23), false).unwrap().is_empty());
        assert_eq!(store.list_events(local(0), local(23), true).unwrap().len(), 1);

        let all_day = store
            .save_event(EventChanges {
                title: Some("Holiday".into()),
                start: Some("2027-01-18".into()),
                all_day: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert!(all_day.all_day);
        assert!(
            store
                .save_event(EventChanges {
                    title: Some("Backwards".into()),
                    start: Some("2027-01-15T10:00".into()),
                    end: Some("2027-01-15T09:00".into()),
                    ..Default::default()
                })
                .is_err()
        );
    }

    #[test]
    fn routines_normalize_days() {
        let store = Store::open_in_memory().unwrap();
        let sleep = store
            .save_routine(RoutineChanges {
                title: Some("Sleep".into()),
                kind: Some(RoutineKind::Sleep),
                days: Some(vec!["Sunday".into(), "mon".into(), "MON".into()]),
                start_time: Some("23:00".into()),
                end_time: Some("7:00".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(sleep.days, ["mon", "sun"]);
        assert_eq!(sleep.end_time, "07:00");
        assert_eq!(store.routine(&sleep.id).unwrap().unwrap(), sleep);

        assert!(
            store
                .save_routine(RoutineChanges {
                    title: Some("Gym".into()),
                    days: Some(vec!["funday".into()]),
                    start_time: Some("06:00".into()),
                    end_time: Some("07:00".into()),
                    ..Default::default()
                })
                .is_err()
        );
        assert!(
            store
                .save_routine(RoutineChanges {
                    title: Some("Incomplete".into()),
                    ..Default::default()
                })
                .is_err()
        );

        store
            .save_routine(RoutineChanges {
                id: Some(sleep.id.clone()),
                active: Some(false),
                ..Default::default()
            })
            .unwrap();
        assert!(store.list_routines(false).unwrap().is_empty());
        assert_eq!(store.list_routines(true).unwrap().len(), 1);
    }
}
