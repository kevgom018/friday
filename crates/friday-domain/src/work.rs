//! The **work board**: the user's goals and the tasks that serve them, which decide what
//! Friday keeps working on. Nothing is deleted: goals and tasks are dropped, so every change
//! can be undone.

use std::fmt;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::{NaiveDate, NaiveDateTime};

use crate::shared::{Change, Timestamp, Title, aggregate, named_enum, typed_id};

typed_id!(GoalId);
typed_id!(TaskId);

named_enum!(GoalStatus {
    Active = "active",
    Paused = "paused",
    Done = "done",
    Dropped = "dropped",
});

named_enum!(TaskStatus {
    Todo = "todo",
    InProgress = "in_progress",
    Paused = "paused",
    Done = "done",
    Dropped = "dropped",
});

impl TaskStatus {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Todo | Self::InProgress | Self::Paused)
    }
}

impl GoalStatus {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Active | Self::Paused)
    }
}

/// 1 high, 2 normal, 3 low.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Priority(u8);

impl Priority {
    pub const HIGH: Self = Self(1);
    pub const NORMAL: Self = Self(2);
    pub const LOW: Self = Self(3);

    pub fn new(value: u8) -> Result<Self> {
        if !(1..=3).contains(&value) {
            bail!("priority must be 1 (high), 2 (normal) or 3 (low)");
        }
        Ok(Self(value))
    }

    pub fn value(self) -> u8 {
        self.0
    }
}

/// A calendar date with no time zone: "May 20" is May 20 wherever the user is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TargetDate(NaiveDate);

impl TargetDate {
    pub fn parse(text: &str) -> Result<Self> {
        Ok(Self(parse_date(text)?))
    }
}

impl fmt::Display for TargetDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.format("%Y-%m-%d"))
    }
}

/// When a task is due: a day, or a day and time, in the user's local calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DueDate {
    Day(NaiveDate),
    Time(NaiveDateTime),
}

impl DueDate {
    /// `YYYY-MM-DD`, or a local `YYYY-MM-DDTHH:MM`.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if let Ok(date) = parse_date(text) {
            return Ok(Self::Day(date));
        }
        match parse_naive_datetime(text) {
            Some(time) => Ok(Self::Time(time)),
            None => bail!("`{text}` is not a due date; use YYYY-MM-DD or YYYY-MM-DDTHH:MM (local time)"),
        }
    }
}

impl fmt::Display for DueDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Day(date) => write!(f, "{}", date.format("%Y-%m-%d")),
            Self::Time(time) => write!(f, "{}", time.format("%Y-%m-%dT%H:%M")),
        }
    }
}

pub fn parse_date(text: &str) -> Result<NaiveDate> {
    match NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d") {
        Ok(date) => Ok(date),
        Err(_) => bail!("`{text}` is not a date; use YYYY-MM-DD"),
    }
}

/// A date and time with no zone, `T` or a space between them, seconds optional.
pub fn parse_naive_datetime(text: &str) -> Option<NaiveDateTime> {
    [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ]
    .iter()
    .find_map(|format| NaiveDateTime::parse_from_str(text, format).ok())
}

/// Expected effort: at least a minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Estimate(u32);

impl Estimate {
    /// `None` for zero, which means "no estimate".
    pub fn from_minutes(minutes: u32) -> Option<Self> {
        (minutes > 0).then_some(Self(minutes))
    }

    pub fn minutes(self) -> u32 {
        self.0
    }
}

/// An outcome the user is working toward, such as "pass Calculus II".
#[derive(Debug, Clone, PartialEq)]
pub struct Goal {
    state: GoalState,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GoalState {
    pub id: GoalId,
    pub title: Title,
    pub notes: Option<String>,
    pub status: GoalStatus,
    pub priority: Priority,
    pub target_date: Option<TargetDate>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

aggregate!(Goal, GoalState);

#[derive(Debug, Clone, Default)]
pub struct GoalChanges {
    pub title: Option<Title>,
    pub notes: Change<String>,
    pub status: Option<GoalStatus>,
    pub priority: Option<Priority>,
    pub target_date: Change<TargetDate>,
}

impl Goal {
    pub fn create(mut changes: GoalChanges, now: Timestamp) -> Result<Self> {
        let mut goal = Self {
            state: GoalState {
                id: GoalId::new(),
                title: changes.title.take().context("a title is required")?,
                notes: None,
                status: GoalStatus::Active,
                priority: Priority::NORMAL,
                target_date: None,
                created_at: now,
                updated_at: now,
            },
        };
        goal.edit(changes, now);
        Ok(goal)
    }

    pub fn edit(&mut self, changes: GoalChanges, now: Timestamp) {
        let state = &mut self.state;
        if let Some(title) = changes.title {
            state.title = title;
        }
        changes.notes.apply(&mut state.notes);
        state.status = changes.status.unwrap_or(state.status);
        state.priority = changes.priority.unwrap_or(state.priority);
        changes.target_date.apply(&mut state.target_date);
        state.updated_at = now;
    }
}

/// Where a task came from: typed in Friday, or imported from another system (Phase 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// `user`, later `moodle` and others.
    pub source: String,
    /// The item's id in that system.
    pub external_id: Option<String>,
}

impl Origin {
    pub fn user() -> Self {
        Self {
            source: "user".into(),
            external_id: None,
        }
    }
}

/// A concrete piece of work, optionally toward a goal.
#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    state: TaskState,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskState {
    pub id: TaskId,
    pub title: Title,
    pub notes: Option<String>,
    pub status: TaskStatus,
    pub priority: Priority,
    pub due: Option<DueDate>,
    pub estimate: Option<Estimate>,
    pub goal: Option<GoalId>,
    pub origin: Origin,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

aggregate!(Task, TaskState);

#[derive(Debug, Clone, Default)]
pub struct TaskChanges {
    pub title: Option<Title>,
    pub notes: Change<String>,
    pub status: Option<TaskStatus>,
    pub priority: Option<Priority>,
    pub due: Change<DueDate>,
    pub estimate: Change<Estimate>,
    pub goal: Change<GoalId>,
}

impl Task {
    pub fn create(mut changes: TaskChanges, now: Timestamp) -> Result<Self> {
        let mut task = Self {
            state: TaskState {
                id: TaskId::new(),
                title: changes.title.take().context("a title is required")?,
                notes: None,
                status: TaskStatus::Todo,
                priority: Priority::NORMAL,
                due: None,
                estimate: None,
                goal: None,
                origin: Origin::user(),
                created_at: now,
                updated_at: now,
            },
        };
        task.edit(changes, now);
        Ok(task)
    }

    pub fn edit(&mut self, changes: TaskChanges, now: Timestamp) {
        let state = &mut self.state;
        if let Some(title) = changes.title {
            state.title = title;
        }
        changes.notes.apply(&mut state.notes);
        state.status = changes.status.unwrap_or(state.status);
        state.priority = changes.priority.unwrap_or(state.priority);
        changes.due.apply(&mut state.due);
        changes.estimate.apply(&mut state.estimate);
        changes.goal.apply(&mut state.goal);
        state.updated_at = now;
    }
}

/// Changes one aggregate inside a transaction. See [`TaskRepository::update`].
pub type Edit<'a, T> = &'a mut (dyn FnMut(&mut T) -> Result<()> + Send);

/// Where goals are kept. Implemented by `friday-infrastructure`.
#[async_trait]
pub trait GoalRepository: Send + Sync {
    async fn add(&self, goal: &Goal) -> Result<()>;
    async fn find(&self, id: GoalId) -> Result<Option<Goal>>;
    /// Up to two ids that start with `prefix`: enough to tell unique from ambiguous.
    async fn ids_starting_with(&self, prefix: &str) -> Result<Vec<GoalId>>;
    /// Active first, then by priority and target date. Closed goals only if asked for.
    async fn list(&self, include_closed: bool) -> Result<Vec<Goal>>;
    /// Loads, edits and saves in one transaction. `None` if there's no such goal.
    async fn update(&self, id: GoalId, edit: Edit<'_, Goal>) -> Result<Option<Goal>>;
}

/// Where tasks are kept.
#[async_trait]
pub trait TaskRepository: Send + Sync {
    async fn add(&self, task: &Task) -> Result<()>;
    async fn find(&self, id: TaskId) -> Result<Option<Task>>;
    async fn ids_starting_with(&self, prefix: &str) -> Result<Vec<TaskId>>;
    /// Open first, soonest due first, then by priority. Closed tasks only if asked for.
    async fn list(&self, include_closed: bool) -> Result<Vec<Task>>;
    /// Loads, edits and saves in one transaction, so two clients editing different fields
    /// of the same task can't undo each other. `None` if there's no such task.
    async fn update(&self, id: TaskId, edit: Edit<'_, Task>) -> Result<Option<Task>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: u32) -> Timestamp {
        Timestamp::parse(&format!("2027-01-01T00:00:{second:02}Z")).unwrap()
    }

    #[test]
    fn a_new_task_needs_a_title_and_gets_defaults() {
        assert!(Task::create(TaskChanges::default(), at(0)).is_err());
        let task = Task::create(
            TaskChanges {
                title: Some(Title::new("Read").unwrap()),
                priority: Some(Priority::HIGH),
                ..Default::default()
            },
            at(0),
        )
        .unwrap();
        assert_eq!(task.status, TaskStatus::Todo);
        assert_eq!(task.priority, Priority::HIGH);
        assert_eq!(task.origin, Origin::user());
    }

    #[test]
    fn edits_keep_clear_and_set() {
        let mut task = Task::create(
            TaskChanges {
                title: Some(Title::new("Read").unwrap()),
                due: Change::Set(DueDate::parse("2027-01-15").unwrap()),
                notes: Change::Set("chapter 3".into()),
                ..Default::default()
            },
            at(0),
        )
        .unwrap();
        task.edit(
            TaskChanges {
                due: Change::Clear,
                status: Some(TaskStatus::Paused),
                ..Default::default()
            },
            at(5),
        );
        assert_eq!(task.due, None);
        assert_eq!(task.notes.as_deref(), Some("chapter 3"));
        assert!(task.status.is_open());
        assert_eq!((task.created_at, task.updated_at), (at(0), at(5)));
    }

    #[test]
    fn value_objects_reject_bad_values() {
        assert!(Priority::new(0).is_err() && Priority::new(4).is_err());
        assert_eq!(
            DueDate::parse("2027-01-15 23:59").unwrap().to_string(),
            "2027-01-15T23:59"
        );
        assert_eq!(DueDate::parse("2027-01-15").unwrap().to_string(), "2027-01-15");
        assert!(DueDate::parse("tomorrow").is_err());
        assert_eq!(Estimate::from_minutes(0), None);
        assert!(TaskStatus::parse("todo").is_ok() && TaskStatus::parse("later").is_err());
    }
}
