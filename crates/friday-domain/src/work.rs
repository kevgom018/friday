//! The **work board**: the user's goals and the tasks that serve them, which decide what
//! Friday keeps working on. Nothing is deleted: goals and tasks are dropped, so every change
//! can be undone.

mod material;
mod milestones;
mod order;

use std::collections::{BTreeSet, HashMap};
use std::fmt;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::{NaiveDate, NaiveDateTime};

use crate::conversations::PrivateSources;
use crate::planning::{Suggestion, Target};
use crate::schedule::EventId;
use crate::shared::{Change, Timestamp, Title, aggregate, named_enum, typed_id};

pub use material::{Material, MaterialKind, Pick};
pub use milestones::{Milestone, Stage};
pub use order::{by_due, forget_places, on_board, place};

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

impl Default for Priority {
    fn default() -> Self {
        Self::NORMAL
    }
}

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
    pub fn day(self) -> NaiveDate {
        self.0
    }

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
    pub fn day(self) -> NaiveDate {
        match self {
            Self::Day(date) => date,
            Self::Time(time) => time.date(),
        }
    }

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
    /// The goal that this one is a milestone of.
    pub parent: Option<GoalId>,
    /// Whose private content it may hold: what a private conversation or a private item left in it.
    pub private: PrivateSources,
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
    pub parent: Change<GoalId>,
    /// Added to what it has.
    pub private: PrivateSources,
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
                parent: None,
                private: PrivateSources::default(),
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
        changes.parent.apply(&mut state.parent);
        state.private.add(&changes.private);
        state.updated_at = now;
    }
}

/// Where a task or event came from: typed in Friday, or imported from another system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// `user`, or the account it was imported from, such as `moodle`.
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

    pub fn is_imported(&self) -> bool {
        self.external_id.is_some()
    }

    /// An imported item is private content of the account it comes from.
    pub fn private(&self) -> PrivateSources {
        match self.is_imported() {
            true => PrivateSources::from(&self.source),
            false => PrivateSources::default(),
        }
    }
}

/// What the system a task was imported from says about it, besides its title and due date.
/// All of it belongs to that system (docs/decisions/0024-who-owns-imported-items.md).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceDetails {
    pub description: Option<String>,
    pub link: Option<String>,
    /// Already handed in there. The user still decides when it's done here.
    pub submitted: bool,
    /// No longer there. It's kept here, because the user may have worked on it.
    pub gone: bool,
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
    pub details: SourceDetails,
    /// The event it prepares for, whose start is its due date.
    pub event: Option<EventId>,
    /// Pages to consult, theory first.
    pub material: Vec<Material>,
    /// Whose private content it may hold: what a private conversation or a private item left in it.
    pub private: PrivateSources,
    /// Where the user put it among the tasks of its status, if they did.
    pub place: Option<u32>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

aggregate!(Task, TaskState);

impl TaskState {
    fn move_to(&mut self, status: TaskStatus) {
        if self.status != status {
            self.status = status;
            self.place = None;
        }
    }
}

/// A task as the system it comes from has it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedTask {
    /// Its kind and id there, such as `assign:123`.
    pub external_id: String,
    pub title: Title,
    pub due: Option<DueDate>,
    pub description: Option<String>,
    pub link: Option<String>,
    /// `None` when it couldn't be found out.
    pub submitted: Option<bool>,
}

/// Everything one system has to say about its tasks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskImport {
    pub tasks: Vec<ImportedTask>,
    /// The kinds (`assign`) of which `tasks` has every single one. Only for these does a missing
    /// task mean that it's gone.
    pub complete: BTreeSet<String>,
}

/// The days for which new items are imported. Those already here are kept up to date whenever
/// they're due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportWindow {
    pub from: NaiveDate,
    pub to: NaiveDate,
}

impl ImportWindow {
    pub fn includes(&self, day: NaiveDate) -> bool {
        (self.from..=self.to).contains(&day)
    }
}

/// Compares what's here from `source` with what it has now, and returns the tasks to save: new
/// ones, and those that changed. Doing it twice changes nothing the second time. Tasks are never
/// deleted, and what belongs to the user (status, priority, notes, estimate, goal) is never
/// touched.
pub fn reconcile_tasks(
    source: &str,
    here: Vec<Task>,
    import: &TaskImport,
    window: ImportWindow,
    now: Timestamp,
) -> Vec<Task> {
    let mut here: HashMap<String, Task> = here
        .into_iter()
        .filter_map(|task| Some((task.origin.external_id.clone()?, task)))
        .collect();
    let mut changed = Vec::new();
    let mut seen = BTreeSet::new();
    for item in &import.tasks {
        if !seen.insert(&item.external_id) {
            continue;
        }
        match here.remove(&item.external_id) {
            Some(mut task) => {
                if task.follow(item, now) {
                    changed.push(task);
                }
            }
            None if item.due.is_some_and(|due| window.includes(due.day())) => {
                changed.push(Task::import(source, item, now));
            }
            None => {}
        }
    }
    for (external_id, mut task) in here {
        let kind = external_id.split(':').next().unwrap_or_default();
        if import.complete.contains(kind) && task.lose(now) {
            changed.push(task);
        }
    }
    changed
}

#[derive(Debug, Clone, Default)]
pub struct TaskChanges {
    pub title: Option<Title>,
    pub notes: Change<String>,
    pub status: Option<TaskStatus>,
    pub priority: Option<Priority>,
    pub due: Change<DueDate>,
    pub estimate: Change<Estimate>,
    pub goal: Change<GoalId>,
    /// Added to what it has.
    pub private: PrivateSources,
}

impl Task {
    /// Whose private content is in it.
    pub fn private(&self) -> PrivateSources {
        let mut private = self.origin.private();
        private.add(&self.state.private);
        private
    }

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
                details: SourceDetails::default(),
                event: None,
                material: Vec::new(),
                private: PrivateSources::default(),
                place: None,
                created_at: now,
                updated_at: now,
            },
        };
        task.edit(changes, now)?;
        Ok(task)
    }

    /// A task that Friday suggested and the user approved. `None` when the suggestion is an
    /// estimate for one that's there.
    pub fn suggested(suggestion: &Suggestion, now: Timestamp) -> Option<Self> {
        let new = suggestion.new.clone()?;
        let (goal, event) = match suggestion.target {
            Target::Goal(goal) => (Some(goal), None),
            Target::Event(event) => (None, Some(event)),
            Target::Task(_) => (None, None),
        };
        Some(Self {
            state: TaskState {
                id: suggestion.task,
                title: new.title,
                notes: None,
                status: TaskStatus::Todo,
                priority: new.priority,
                due: new.due,
                estimate: suggestion.estimated(),
                goal,
                origin: Origin::user(),
                details: SourceDetails::default(),
                event,
                material: Vec::new(),
                private: new.private,
                place: None,
                created_at: now,
                updated_at: now,
            },
        })
    }

    /// Takes over an estimate that the user approved.
    pub fn accept(&mut self, suggestion: &Suggestion, now: Timestamp) {
        if self.state.estimate.is_none() {
            self.state.estimate = suggestion.estimated();
            self.state.updated_at = now;
        }
    }

    /// Undoes a suggestion that was approved, unless the user has changed the task since.
    pub fn take_back(&mut self, suggestion: &Suggestion, now: Timestamp) {
        let state = &mut self.state;
        match suggestion.new {
            Some(_) if state.created_at == state.updated_at => state.move_to(TaskStatus::Dropped),
            None if state.estimate == suggestion.estimated() => state.estimate = None,
            _ => return,
        }
        state.updated_at = now;
    }

    /// Due when the event that it prepares for begins. Returns whether that's news.
    pub fn follow_event(&mut self, begins: DueDate) -> bool {
        let state = &mut self.state;
        let news = state.event.is_some() && state.due != Some(begins);
        if news {
            // `updated_at` stays: the user changed nothing, so undoing the plan still takes the
            // task back.
            state.due = Some(begins);
        }
        news
    }

    fn import(source: &str, item: &ImportedTask, now: Timestamp) -> Self {
        Self {
            state: TaskState {
                id: TaskId::new(),
                title: item.title.clone(),
                notes: None,
                status: TaskStatus::Todo,
                priority: Priority::NORMAL,
                due: item.due,
                estimate: None,
                goal: None,
                origin: Origin {
                    source: source.to_string(),
                    external_id: Some(item.external_id.clone()),
                },
                details: SourceDetails {
                    description: item.description.clone(),
                    link: item.link.clone(),
                    submitted: item.submitted.unwrap_or_default(),
                    gone: false,
                },
                event: None,
                material: Vec::new(),
                private: PrivateSources::default(),
                place: None,
                created_at: now,
                updated_at: now,
            },
        }
    }

    /// Takes over what its source says now. Returns whether anything changed.
    fn follow(&mut self, item: &ImportedTask, now: Timestamp) -> bool {
        let state = &mut self.state;
        let details = SourceDetails {
            description: item.description.clone(),
            link: item.link.clone(),
            submitted: item.submitted.unwrap_or(state.details.submitted),
            gone: false,
        };
        let same = state.title == item.title && state.due == item.due && state.details == details;
        if !same {
            state.title = item.title.clone();
            state.due = item.due;
            state.details = details;
            state.updated_at = now;
        }
        !same
    }

    /// Its source doesn't have it any more. Returns whether that's news.
    fn lose(&mut self, now: Timestamp) -> bool {
        let news = !self.state.details.gone;
        if news {
            self.state.details.gone = true;
            self.state.updated_at = now;
        }
        news
    }

    /// Changes what the changes say. An imported task's title and due date belong to its source:
    /// the next import would undo a change made here.
    pub fn edit(&mut self, changes: TaskChanges, now: Timestamp) -> Result<()> {
        let state = &mut self.state;
        if state.origin.is_imported() {
            let mut due = state.due;
            changes.due.clone().apply(&mut due);
            if due != state.due || changes.title.as_ref().is_some_and(|title| *title != state.title) {
                bail!(
                    "this task comes from {0}, so its title and due date can only be changed there; its status, \
                     priority, notes, estimate and goal can be changed here",
                    state.origin.source
                );
            }
        }
        if let Some(title) = changes.title {
            state.title = title;
        }
        changes.notes.apply(&mut state.notes);
        state.move_to(changes.status.unwrap_or(state.status));
        state.priority = changes.priority.unwrap_or(state.priority);
        let due = state.due;
        changes.due.apply(&mut state.due);
        if state.due != due {
            // The user's own date. It doesn't follow the event any more.
            state.event = None;
        }
        changes.estimate.apply(&mut state.estimate);
        changes.goal.apply(&mut state.goal);
        state.private.add(&changes.private);
        state.updated_at = now;
        Ok(())
    }
}

/// Changes one aggregate inside a transaction. See [`TaskRepository::update`].
pub type Edit<'a, T> = &'a mut (dyn FnMut(&mut T) -> Result<()> + Send);

/// Given what's here from one source, says what to save. See [`TaskRepository::import`].
pub type Reconcile<'a, T> = &'a mut (dyn FnMut(Vec<T>) -> Vec<T> + Send);

/// Given every task, says which to save, or why not. See [`TaskRepository::arrange`].
pub type Arrange<'a> = &'a mut (dyn FnMut(Vec<Task>) -> Result<Vec<Task>> + Send);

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
    /// In the order of [`by_due`]. Closed tasks only if asked for.
    async fn list(&self, include_closed: bool) -> Result<Vec<Task>>;
    /// Loads, edits and saves in one transaction, so two clients editing different fields
    /// of the same task can't undo each other. `None` if there's no such task.
    async fn update(&self, id: TaskId, edit: Edit<'_, Task>) -> Result<Option<Task>>;
    /// Hands every task from `source` to `reconcile` and saves those it returns, in one
    /// transaction, so an edit made meanwhile isn't lost. Returns how many were saved.
    async fn import(&self, source: &str, reconcile: Reconcile<'_, Task>) -> Result<usize>;
    /// Hands over every task, closed ones too, and saves those that come back, in one transaction.
    async fn arrange(&self, arrange: Arrange<'_>) -> Result<()>;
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
        )
        .unwrap();
        assert_eq!(task.due, None);
        assert_eq!(task.notes.as_deref(), Some("chapter 3"));
        assert!(task.status.is_open());
        assert_eq!((task.created_at, task.updated_at), (at(0), at(5)));
    }

    const WINDOW: fn() -> ImportWindow = || ImportWindow {
        from: parse_date("2027-01-01").unwrap(),
        to: parse_date("2027-06-30").unwrap(),
    };

    fn essay(due: &str) -> ImportedTask {
        ImportedTask {
            external_id: "assign:7".into(),
            title: Title::new("Essay").unwrap(),
            due: Some(DueDate::parse(due).unwrap()),
            description: Some("Two pages".into()),
            link: None,
            submitted: Some(false),
        }
    }

    fn all(tasks: &[ImportedTask]) -> TaskImport {
        TaskImport {
            tasks: tasks.to_vec(),
            complete: BTreeSet::from(["assign".into()]),
        }
    }

    #[test]
    fn importing_again_creates_nothing_and_keeps_what_the_user_changed() {
        let first = reconcile_tasks("moodle", vec![], &all(&[essay("2027-02-01T23:59")]), WINDOW(), at(0));
        let [mut task] = <[Task; 1]>::try_from(first).unwrap();
        assert_eq!(task.origin.source, "moodle");
        let again = all(&[essay("2027-02-01T23:59"), essay("2027-02-01T23:59")]);
        assert_eq!(
            reconcile_tasks("moodle", vec![task.clone()], &again, WINDOW(), at(1)),
            []
        );

        let mine = TaskChanges {
            status: Some(TaskStatus::Dropped),
            priority: Some(Priority::HIGH),
            notes: Change::Set("ask Ana".into()),
            estimate: Change::Set(Estimate::from_minutes(90).unwrap()),
            ..Default::default()
        };
        task.edit(mine, at(2)).unwrap();
        // Moved past the window, and still followed.
        let mut moved = essay("2027-09-01T12:00");
        moved.submitted = None;
        let updated = reconcile_tasks("moodle", vec![task.clone()], &all(&[moved]), WINDOW(), at(3));
        let [updated] = <[Task; 1]>::try_from(updated).unwrap();
        assert_eq!(updated.due.unwrap().to_string(), "2027-09-01T12:00");
        assert_eq!(updated.id, task.id);
        assert_eq!(
            (updated.status, updated.priority, &updated.notes, updated.estimate),
            (task.status, task.priority, &task.notes, task.estimate)
        );
    }

    #[test]
    fn a_task_removed_at_its_source_is_marked_and_kept() {
        let task = reconcile_tasks("moodle", vec![], &all(&[essay("2027-02-01")]), WINDOW(), at(0)).remove(0);
        // A list that isn't complete says nothing about what's missing from it.
        let partial = TaskImport::default();
        assert_eq!(
            reconcile_tasks("moodle", vec![task.clone()], &partial, WINDOW(), at(1)),
            []
        );
        let lost = reconcile_tasks("moodle", vec![task], &all(&[]), WINDOW(), at(1)).remove(0);
        assert!(lost.details.gone && lost.status == TaskStatus::Todo);
        assert_eq!(
            reconcile_tasks("moodle", vec![lost.clone()], &all(&[]), WINDOW(), at(2)),
            []
        );
        let back = reconcile_tasks("moodle", vec![lost], &all(&[essay("2027-02-01")]), WINDOW(), at(3)).remove(0);
        assert!(!back.details.gone);
    }

    #[test]
    fn only_items_in_the_window_become_tasks() {
        let mut undated = essay("2027-02-01");
        undated.due = None;
        for outside in [essay("2026-12-31T23:59"), essay("2027-07-01"), undated] {
            assert_eq!(reconcile_tasks("moodle", vec![], &all(&[outside]), WINDOW(), at(0)), []);
        }
    }

    #[test]
    fn what_belongs_to_the_source_is_changed_there() {
        let mut task = reconcile_tasks("moodle", vec![], &all(&[essay("2027-02-01")]), WINDOW(), at(0)).remove(0);
        let title = |text: &str| TaskChanges {
            title: Some(Title::new(text).unwrap()),
            status: Some(TaskStatus::Done),
            ..Default::default()
        };
        let err = task.edit(title("My essay"), at(1)).unwrap_err().to_string();
        assert!(err.contains("moodle") && err.contains("changed there"), "{err}");
        assert_eq!(task.status, TaskStatus::Todo, "nothing else changed either");
        let undated = TaskChanges {
            due: Change::Clear,
            ..Default::default()
        };
        assert!(task.edit(undated, at(1)).is_err());
        // Saying the same again isn't a change.
        task.edit(title("Essay"), at(1)).unwrap();
        assert_eq!(task.status, TaskStatus::Done);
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
