//! The records messages carry. Tools return the same shapes to the model, so changing one
//! changes what the model sees too (`friday-core/tests/tool_json.rs` pins them).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A conversation as listed in history views.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ConversationSummary {
    pub id: String,
    /// Set from the first message unless renamed; `None` until something is said.
    pub title: Option<String>,
    /// The client that started it: `cli`, `app`, `voice`...
    pub source: String,
    pub created_at: String,
    pub updated_at: String,
    pub archived: bool,
    pub message_count: u32,
}

/// One line of a conversation as people see it: runtime context and provider-specific
/// blocks are left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TranscriptItem {
    User {
        seq: u32,
        at: String,
        text: String,
    },
    Assistant {
        seq: u32,
        at: String,
        text: String,
        /// The links in it that the user wrote or a search found. Any other may have been made
        /// up to carry data out, so a client shows where it goes before opening it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[cfg_attr(test, ts(optional, as = "Option<Vec<String>>"))]
        known_links: Vec<String>,
    },
    ToolCall {
        seq: u32,
        at: String,
        id: String,
        tool: String,
        input: Value,
    },
    ToolResult {
        seq: u32,
        at: String,
        tool_use_id: String,
        output: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    Active,
    Paused,
    Done,
    Dropped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Todo,
    InProgress,
    Paused,
    Done,
    Dropped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum EventStatus {
    Confirmed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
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
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Goal {
    pub id: String,
    pub title: String,
    pub notes: Option<String>,
    pub status: GoalStatus,
    /// 1 high, 2 normal, 3 low.
    pub priority: u8,
    /// Local date, `YYYY-MM-DD`.
    pub target_date: Option<String>,
    /// The goal that this one is a milestone of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub parent_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Creates (no `id`) or edits (with one). A missing field is left alone; an empty string
/// clears an optional one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(default)]
pub struct GoalChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub status: Option<GoalStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub priority: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub target_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub parent_id: Option<String>,
}

/// One that Friday suggests for a goal. Save it as a goal with that `parent_id` to keep it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Milestone {
    pub title: String,
    pub target_date: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum MaterialKind {
    Theory,
    Practice,
}

/// A page to consult for a task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Material {
    pub kind: MaterialKind,
    pub title: String,
    pub link: String,
    /// What it's good for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub why: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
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
    /// For a task from `source`, which owns its title, due date and this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub imported: Option<ImportedDetails>,
    /// Theory first. Missing when there's none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<Material>>"))]
    pub material: Vec<Material>,
    /// The user put it where it is on the board. Missing when its date and priority did.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
    pub placed: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// What the system a task or event comes from says about it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ImportedDetails {
    pub description: Option<String>,
    pub link: Option<String>,
    /// Handed in there. `status` stays the user's. Never for events.
    pub submitted: bool,
    /// Not there any more.
    pub gone: bool,
}

/// See [`GoalChanges`] for what missing and empty fields mean.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(default)]
pub struct TaskChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub status: Option<TaskStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub priority: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub due: Option<String>,
    /// 0 clears it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub estimate_minutes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub goal_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CalendarEvent {
    pub id: String,
    pub title: String,
    /// Local time with UTC offset, e.g. `2027-01-15T09:00-04:00`.
    pub start: String,
    pub end: String,
    pub all_day: bool,
    pub location: Option<String>,
    pub notes: Option<String>,
    pub status: EventStatus,
    /// Whether it takes up the user's time, so that nothing is planned then.
    #[serde(default)]
    pub busy: bool,
    /// The user said so. Otherwise Friday decided, from how its calendar marks it.
    #[serde(default)]
    pub busy_chosen: bool,
    pub source: String,
    pub external_id: Option<String>,
    /// For an event from `source`, which owns its title, times, place and this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub imported: Option<ImportedDetails>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(default)]
pub struct CalendarEventChanges {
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
    /// Whether it takes up the user's time.
    pub busy: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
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

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(default)]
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

/// When Friday plans the user's work, and what she proposes to change about it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Plan {
    /// In order of time.
    pub blocks: Vec<Block>,
    /// What's waiting for the user's answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub proposal: Option<Proposal>,
    /// The last approved plan can be taken back.
    pub can_undo: bool,
    /// Open tasks that can't be planned, because nobody said how long they take.
    pub without_estimate: u32,
    /// How copying it to Google Calendar goes. Missing while that's off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub calendar: Option<PlanCalendar>,
}

/// The plan's copy in Google Calendar.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PlanCalendar {
    /// Why the last try failed, and what to do about it. Friday tries again by herself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub problem: Option<String>,
    /// When it last had everything that's planned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub synced_at: Option<String>,
    /// How many events of blocks that aren't planned any more Friday couldn't delete by herself.
    #[serde(default)]
    pub leftovers: u32,
    /// How many of them Google has a question about, which the user hasn't answered.
    #[serde(default)]
    pub asking: u32,
}

/// The event of a block that isn't planned any more, which is still in Google Calendar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Leftover {
    /// The id of its block.
    pub block: String,
    pub title: String,
    pub start: String,
    pub end: String,
    /// Missing if Friday is about to delete it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub because: Option<LeftoverReason>,
}

/// Why it's still there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum LeftoverReason {
    /// Google wants the user's word first.
    Asks,
    /// The user said no, or changed the event.
    Kept,
    /// Google doesn't let Friday delete it.
    Refused,
}

/// What Google wants to know before Friday may go on. Clients show it as it is, with a button for
/// each option, and never choose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Question {
    pub id: String,
    /// Who asks, such as "Google Calendar".
    pub product: String,
    /// What Friday wants to use there.
    pub tool: String,
    /// In Markdown.
    pub message: String,
    pub title: String,
    pub options: Vec<QuestionOption>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct QuestionOption {
    /// What to answer with.
    pub value: String,
    pub label: String,
}

/// Friday looks at the plan every night, and when something arrives or is missed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PlanReview {
    /// The last night that she did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub reviewed_at: Option<String>,
    /// What didn't work out the last time. She tries again by herself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub problem: Option<String>,
}

/// Time set aside for a task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Block {
    pub id: String,
    pub task_id: String,
    pub title: String,
    /// Local time with UTC offset.
    pub start: String,
    pub end: String,
    pub status: BlockStatus,
    /// The user chose this time, so planning leaves it alone.
    pub chosen: bool,
    /// It's in Google Calendar too, at this time.
    #[serde(default)]
    pub in_calendar: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum BlockStatus {
    Planned,
    Done,
    /// Its time passed, and nobody said it was done.
    Missed,
    /// Not then: its work gets another time.
    Skipped,
    /// Its work isn't needed after all.
    Dropped,
}

/// A plan that Friday made. Nothing in it happens until the user approves it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Proposal {
    pub id: String,
    /// Goes up with every edit. Approving names the version that the user saw.
    pub version: u32,
    /// Tasks and estimates that aren't on the board until the user approves the plan.
    #[serde(default)]
    pub suggestions: Vec<Suggestion>,
    pub changes: Vec<PlanChange>,
    /// What there's no time for before its deadline.
    pub short: Vec<Shortage>,
    /// What would make everything fit. Any one of them does.
    pub ways_out: Vec<PlanLimits>,
    /// Too far away to plan yet.
    pub later: Vec<PlannedLater>,
    /// Titles of tasks whose deadline has passed.
    pub overdue: Vec<String>,
    /// What was allowed for this plan only.
    pub limits: PlanLimits,
    pub created_at: String,
}

/// A new task, or how long one takes that's on the board already.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Suggestion {
    pub task_id: String,
    pub title: String,
    pub minutes: u32,
    pub is_new: bool,
    /// The goal or event that a new one is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub serves: Option<String>,
}

/// A block that's added (no `from`), moved, or taken out (no `to`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PlanChange {
    pub block: String,
    pub task_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub from: Option<TimeRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub to: Option<TimeRange>,
}

/// Local times with their UTC offset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TimeRange {
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Shortage {
    pub task_id: String,
    pub title: String,
    pub minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PlannedLater {
    pub task_id: String,
    pub title: String,
    /// Local `YYYY-MM-DD`.
    pub from: String,
}

/// In place of the user's preferences, for one plan. What's missing stays as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(default)]
pub struct PlanLimits {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub daily_minutes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub buffer_hours: Option<u32>,
}

/// A turn that's running now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ActiveTurn {
    /// What the user said.
    pub text: String,
    pub source: String,
}

/// A tool waiting for a yes or no.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Approval {
    pub id: String,
    pub conversation: String,
    pub tool: String,
    pub input: Value,
    /// Why Friday has to ask.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub reason: Option<String>,
    pub requested_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum AuditOutcome {
    Ok,
    Error,
    Declined,
    UnknownTool,
}

/// One tool call Friday made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AuditEntry {
    pub id: i64,
    pub at: String,
    pub conversation: Option<String>,
    pub tool: String,
    pub input: Value,
    pub outcome: AuditOutcome,
    /// The error, or the start of the output.
    pub detail: Option<String>,
    /// Which client it was done for, when that's known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub source: Option<String>,
    /// Which client the user said yes or no on, when Friday had to ask.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub answered_by: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WorkItem {
    Goal,
    Task,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum IntegrationState {
    Disconnected,
    Connected,
    /// Connected, but it didn't answer the last time.
    Failing,
}

/// An outside service Friday can use: an account of the user's, or one of those in
/// `friday.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Integration {
    pub name: String,
    /// The user signs in to it before connecting. The sign-in goes to the keychain, never here.
    #[serde(default)]
    pub account: bool,
    pub state: IntegrationState,
    /// What's wrong and what to do about it, when `state` is `failing`.
    pub problem: Option<String>,
    /// The last time it answered.
    pub last_refresh: Option<String>,
    /// How many tools it offers Friday now.
    pub tools: u32,
    /// The account's calendars, if the user can choose which ones Friday reads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<AccountCalendar>>"))]
    pub calendars: Vec<AccountCalendar>,
    /// How many events the account has but doesn't let Friday read any more. They stay as she last saw
    /// them. Missing means none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub held_back: Option<u32>,
    /// Only for `mail`, once the user has chosen which account in the Mail app Friday reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub mail_account: Option<ChosenMailAccount>,
}

/// The account in the Mail app that Friday reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ChosenMailAccount {
    /// What the user calls it in Mail.
    pub name: String,
    /// It's what they call their Outlook mail.
    pub is_outlook: bool,
}

/// An account in this Mac's Mail app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct MailAccount {
    /// For `choose_mail_account`. Clients don't show it.
    pub id: String,
    pub name: String,
    /// Whether Friday reads it.
    pub chosen: bool,
    /// Whether it's the user's Outlook mail: what they said, or a guess until they choose it.
    pub is_outlook: bool,
}

/// One of the calendars in an account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AccountCalendar {
    /// For `choose_calendars`. Clients don't show it.
    pub id: String,
    pub name: String,
    /// Whether Friday reads it.
    pub chosen: bool,
    /// It only says when somebody is busy, so it can't be chosen.
    pub busy_only: bool,
}

/// Whether Friday can answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum AssistantState {
    Loading,
    Ready,
    /// Something is missing, such as a key. Everything except chatting works.
    NeedsSetup,
}

/// Where a key was found. Never the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum KeySource {
    Keychain,
    Environment,
    None,
}

/// What clients may see of `friday.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Settings {
    /// Where the file is, or would be.
    pub location: String,
    /// Without a file, these are the built-in defaults.
    pub exists: bool,
    pub default_provider: String,
    /// For conversations with private content in them. Missing means the default one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub private_provider: Option<String>,
    /// Answers while the usual one can't be reached. Missing means that Friday waits for the internet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub offline_provider: Option<String>,
    pub providers: Vec<ProviderInfo>,
    /// The keys Friday can use. Never the keys themselves, nor whether they're saved.
    #[serde(default)]
    pub keys: Vec<KeyInfo>,
    pub assistant_name: String,
    pub user_name: Option<String>,
    pub persona: Option<String>,
    #[serde(default)]
    pub planner: PlannerSettings,
}

/// When and how the user likes to work.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PlannerSettings {
    /// Local `HH:MM-HH:MM`, or `off`.
    pub study_hours: String,
    /// Weekdays that are different, such as `sat`.
    pub days: BTreeMap<String, String>,
    pub longest_block_minutes: u32,
    pub shortest_block_minutes: u32,
    pub break_minutes: u32,
    pub daily_minutes: u32,
    pub buffer_hours: u32,
    /// Whether Friday suggests by herself how to prepare for new exams and assignments.
    #[serde(default)]
    pub suggest: bool,
}

/// What's missing is left alone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct PlannerChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub study_hours: Option<String>,
    /// By weekday. An empty string makes the day like the others.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<BTreeMap<String, String>>"))]
    pub days: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub longest_block_minutes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub shortest_block_minutes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub break_minutes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub daily_minutes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub buffer_hours: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub suggest: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ProviderInfo {
    pub name: String,
    pub model: String,
    /// The models that take over when the daily allowance of the one before is used up. Missing
    /// when this provider can't do that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub fallback_models: Option<Vec<String>>,
    /// Whether it runs on this computer. Only such a one can be the `offline_provider`.
    #[serde(default)]
    pub is_here: bool,
}

/// A model whose daily allowance is used up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct UsedUpModel {
    pub model: String,
    /// When it starts again.
    pub until: String,
}

/// What a key is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum KeyUse {
    Model,
    Search,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct KeyInfo {
    /// What it's saved as, such as `gemini` or `tavily`.
    pub name: String,
    pub used_for: KeyUse,
}

/// A missing field is left alone; an empty string clears `private_provider`, `offline_provider`,
/// `user_name` and `persona`. A provider's address isn't here on purpose: changing it could send a key elsewhere.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct SettingsChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub default_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub private_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub offline_provider: Option<String>,
    /// New models, by provider.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, String>,
    /// New lists of the models that take over at the daily limit, by provider. An empty one
    /// stops at the limit.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<BTreeMap<String, Vec<String>>>"))]
    pub fallback_models: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub assistant_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub user_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub persona: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub planner: Option<PlannerChanges>,
}

/// How backing up is set, and what there is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Backups {
    pub nightly: bool,
    /// Where they go. Missing when there's no usual place on this computer and none was chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub folder: Option<String>,
    /// Whether the user chose that folder.
    pub is_chosen: bool,
    pub keep: u32,
    pub has_passphrase: bool,
    /// When the last one was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub made_at: Option<String>,
    /// Why the last try didn't work out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub problem: Option<String>,
    /// Newest first.
    pub items: Vec<Backup>,
}

/// A backup in the folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Backup {
    /// Its file.
    pub name: String,
    pub made_at: String,
    pub bytes: u64,
}

/// The short version, in `status`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct BackupStatus {
    pub nightly: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub made_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub problem: Option<String>,
}

/// A missing field is left alone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct BackupChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub nightly: Option<bool>,
    /// The whole path. An empty one goes back to the usual place.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub keep: Option<u32>,
}

/// Whether devices such as the user's phone can reach Friday, and which ones may.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Remote {
    pub enabled: bool,
    /// What the devices open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub address: Option<String>,
    /// Where `fridayd` listens on this computer. Something like Tailscale brings the devices there.
    pub port: u16,
    pub is_listening: bool,
    /// Why it isn't listening although it's on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub problem: Option<String>,
    /// In order of name.
    pub devices: Vec<Device>,
}

/// A device that was paired. Its name is what it's known by.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Device {
    pub name: String,
    pub paired_at: String,
    pub last_seen: String,
    pub is_connected: bool,
    /// It gets a notification when an approval waits.
    #[serde(default)]
    pub is_notified: bool,
}

/// An invitation for one device.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Pairing {
    pub name: String,
    /// To type on the device. It works once.
    pub code: String,
    pub expires_at: String,
    /// To open on the device.
    pub address: String,
    /// The address as a QR code: rows of `1` for dark and `0` for light, without the margin.
    pub qr: Vec<String>,
}

/// So that the code can't end up in a log.
impl std::fmt::Debug for Pairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pairing")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// A missing field is left alone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct RemoteChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub port: Option<u16>,
}

/// How the encrypted copy in the cloud is doing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Cloud {
    pub state: CloudState,
    /// Why it asks, or can only be read here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub why: Option<CloudWhy>,
    /// Since when it's in this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub since: Option<String>,
    /// Everything arrived once.
    pub is_whole: bool,
    /// Changes that are still to be sent.
    pub waiting: u64,
    /// The last time that nothing was left to send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub arrived_at: Option<String>,
    /// Why it can't be sent now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub problem: Option<String>,
    /// What the database there takes up, and may take up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub bytes: Option<u64>,
    pub space: u64,
    pub room: CloudRoom,
    pub has_connection: bool,
    pub has_passphrase: bool,
    /// The file with what this computer had never sent when it took over again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub set_aside: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CloudState {
    Off,
    On,
    /// Nothing is sent until the user decides.
    Asks,
    /// Another computer has taken over, and this one only reads.
    Taken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CloudWhy {
    /// A backup was restored here, and the copy may be newer.
    Restored,
    /// There was a copy already when this computer wanted to begin one.
    Found,
    /// The server has an older copy than it had, or none.
    SetBack,
    /// Another computer took over.
    Claimed,
    /// This folder is a clone of another computer's.
    Cloned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CloudRoom {
    Plenty,
    Filling,
    NearlyFull,
    /// Nothing more is sent.
    Full,
}

/// The short version, in `status`. A device only gets it when there's something to know.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CloudStatus {
    pub state: CloudState,
    pub waiting: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub arrived_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub problem: Option<String>,
    pub room: CloudRoom,
}

/// So many of something, in the user's words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CloudCount {
    pub what: String,
    pub count: u64,
}

/// Changes of one sort that were never sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CloudUnsent {
    /// In the user's words, as in `CloudCount`.
    pub what: String,
    /// What the user calls it. For messages, their chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub label: Option<String>,
    pub is_deleted: bool,
    pub count: u64,
}

/// How the records of one sort compare, here and in the cloud copy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CloudCompared {
    /// In the user's words, as in `CloudCount`.
    pub what: String,
    pub same: u64,
    pub different: u64,
    pub only_here: u64,
    pub only_there: u64,
    /// Changed here, and still to be sent. That's no difference.
    pub waiting: u64,
}

impl CloudCompared {
    pub fn matches(&self) -> bool {
        self.different + self.only_here + self.only_there == 0
    }
}

/// The copy that's there beside what's here, before the user decides which one to keep.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CloudFound {
    /// Missing if there's no copy yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub there: Option<CloudSummary>,
    pub here: Vec<CloudCount>,
    /// What the user saw. Whoever replaces the copy sends it back, and it's refused if the copy has
    /// changed since.
    pub seen: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CloudSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub changed_at: Option<String>,
    /// Missing if the passphrase of this computer doesn't open it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub counts: Option<Vec<CloudCount>>,
    pub bytes: u64,
}
