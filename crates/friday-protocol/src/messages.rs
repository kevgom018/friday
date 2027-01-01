//! Every message, and the events subscribers receive.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::records::{
    ActiveTurn, Approval, AssistantState, AuditEntry, AuditOutcome, BackupChanges, BackupStatus, Backups, BlockStatus,
    CalendarEvent, Cloud, CloudCompared, CloudFound, CloudStatus, CloudUnsent, ConversationSummary, Goal, GoalChanges,
    Integration, KeySource, Leftover, LeftoverReason, MailAccount, Milestone, Pairing, Plan, PlanCalendar, PlanLimits,
    PlanReview, Question, Remote, RemoteChanges, Routine, Settings, SettingsChanges, Task, TaskChanges, TaskStatus,
    TimeRange, TranscriptItem, UsedUpModel, WorkItem,
};

/// Bumped when a message changes incompatibly. Clients check it when they connect.
pub const PROTOCOL_VERSION: u32 = 3;

fn default_source() -> String {
    "cli".into()
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// Say something. Without `conversation`, starts a new one recorded as from `source`.
    Chat {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        conversation: Option<String>,
        text: String,
        /// A paired device's is the name that the user gave it, whatever it says here.
        #[serde(default = "default_source")]
        source: String,
        /// Something random that's new for each message. If the same one arrives twice, because the
        /// client couldn't tell whether the first got through, the reply is `already_started`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        key: Option<String>,
    },
    /// Stop what Friday is doing in a conversation, whoever started it. Nothing is saved.
    CancelTurn {
        conversation: String,
    },
    /// Newest activity first.
    ListConversations {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        limit: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        search: Option<String>,
        #[serde(default)]
        include_archived: bool,
    },
    /// One conversation's transcript. `conversation` may be a unique id prefix.
    GetConversation {
        conversation: String,
    },
    RenameConversation {
        conversation: String,
        title: String,
    },
    ArchiveConversation {
        conversation: String,
        #[serde(default = "yes")]
        archived: bool,
    },
    /// Remove a conversation and its messages for good. Refused while a turn runs in it.
    DeleteConversation {
        conversation: String,
    },
    /// Everything waiting for a yes or no, oldest first.
    ListApprovals,
    /// Answer one, whichever client's turn it came from. The first answer counts.
    AnswerApproval {
        approval: String,
        approve: bool,
        #[serde(default = "default_source")]
        source: String,
    },
    /// The work board.
    ListWork {
        #[serde(default)]
        include_closed: bool,
    },
    SaveGoal(GoalChanges),
    SaveTask(TaskChanges),
    /// Put a task before another of the same status on the board, or last. Replies `task`.
    PlaceTask {
        task: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        before: Option<String>,
    },
    /// Put the tasks of this status back in order of due date and priority.
    SortTasks {
        status: TaskStatus,
    },
    /// Have Friday think of milestones for a goal. Nothing is saved; replies `milestones`.
    SuggestMilestones {
        goal: String,
    },
    /// Have Friday write what to search the web for, for a task. Nothing is searched; replies
    /// `searches`.
    SuggestSearches {
        task: String,
    },
    /// Search the web for exactly these words, which the user has to have seen, and keep the best
    /// pages with the task. Replies `task`.
    FindMaterial {
        task: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        theory: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        practice: Option<String>,
    },
    /// Take a page off a task.
    DropMaterial {
        task: String,
        link: String,
    },
    /// Events from `from` (default today) for `days` (default 7), and active routines.
    ListSchedule {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        days: Option<u32>,
        #[serde(default)]
        include_cancelled: bool,
    },
    /// Whether an event, by id or a unique prefix, takes up the user's time. Missing `busy` lets
    /// Friday decide again.
    SetEventBusy {
        event: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        busy: Option<bool>,
    },
    /// Blocks from `from` (default: a week ago), for `days` (default: all to come), and what's
    /// proposed.
    GetPlan {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        days: Option<u32>,
    },
    /// Work out a plan and propose it, in place of the one that's open.
    MakePlan(PlanLimits),
    /// Have the model suggest the tasks that lead to a goal or an event, or how long a task takes,
    /// and propose a plan with them. `item` is the id of one of those, or a unique prefix.
    Prepare {
        item: String,
    },
    /// Change a task that the open proposal suggests. Without `title` and `minutes`, it's left out.
    EditSuggestion {
        plan: String,
        version: u32,
        task: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        minutes: Option<u32>,
    },
    /// Change one block of the open proposal. Without `start` and `minutes`, it's left out. Like
    /// `move_block`, replies `conflict` when something else is at that time.
    EditPlan {
        plan: String,
        version: u32,
        block: String,
        /// Local `YYYY-MM-DDTHH:MM`, or RFC 3339.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        start: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        minutes: Option<u32>,
    },
    /// Make the changes in the proposal. `version` is the one that the user saw: if it's another
    /// by now, or its times aren't free any more, nothing happens.
    ApprovePlan {
        plan: String,
        version: u32,
    },
    DeclinePlan {
        plan: String,
        version: u32,
    },
    /// Take back the last plan that was approved, except for what the user changed since.
    UndoPlan,
    /// Copy the plan to the user's own "Friday" calendar in Google Calendar, or stop doing that.
    /// The client has signed in first. On again tries again at once.
    SetPlanCalendar {
        on: bool,
    },
    /// The events in Google Calendar of blocks that aren't planned any more.
    ListLeftovers,
    /// Delete one of them. Google may ask the user first.
    DeleteLeftover {
        block: String,
    },
    /// What the user said when Google asked. A client sends this only when the user picked it.
    AnswerLeftover {
        block: String,
        question: String,
        /// The `value` of one of the options. Missing if they closed the question: it can still be
        /// asked again.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        choice: Option<String>,
    },
    /// Say what became of a block. `planned` takes it back, and `missed` can't be said.
    SetBlock {
        block: String,
        status: BlockStatus,
    },
    /// Give a block another time, which planning leaves alone from then on.
    MoveBlock {
        block: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        start: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        minutes: Option<u32>,
    },
    /// Newest first. `before` is the id of the last entry already seen, for the next page.
    ListAudit {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        limit: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        before: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        conversation: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        outcome: Option<AuditOutcome>,
    },
    GetSettings,
    /// Edits `friday.toml` and applies it at once.
    UpdateSettings(SettingsChanges),
    /// Writes the annotated example `friday.toml`, unless there is one.
    InitConfig,
    /// A key in the keychain changed: read it again. The key itself never travels here, only its `name`. Without
    /// one, it may have been any of them.
    ReloadCredentials {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Those in `friday.toml`, connected or not.
    ListIntegrations,
    /// Start one and let Friday use its tools. Replies when it has answered, or failed.
    ConnectIntegration {
        name: String,
    },
    /// Read these calendars of an account and no others, and copy what's in them now. What came from
    /// the others goes. They're the ids in [`Integration::calendars`].
    ChooseCalendars {
        name: String,
        calendars: Vec<String>,
    },
    /// The accounts in this Mac's Mail app. Opens Mail if it's closed. The first time, macOS asks the user whether
    /// Friday may use it, and the reply waits for them. Replies `mail_accounts`.
    ListMailAccounts,
    /// Read this account of the Mail app and no other, and connect `mail`. Replies `integration`.
    ChooseMailAccount {
        /// The id in [`MailAccount::id`].
        account: String,
        /// It's what the user calls their Outlook mail.
        is_outlook: bool,
    },
    /// What disconnecting one deletes, to tell the user before they do it.
    PreviewDisconnect {
        name: String,
    },
    /// Stop one. Friday can't use it until it's connected again. What was copied from an account
    /// stays, except from Google, whose terms ask for it to go.
    DisconnectIntegration {
        name: String,
    },
    /// Start one again and ask what it offers now.
    RefreshIntegration {
        name: String,
    },
    /// How backing up is set, and the backups in the folder. Replies `backups`.
    GetBackups,
    /// Replies `backups`. Turning them on needs a passphrase in the keychain, which the client saves
    /// there itself.
    SetBackups(BackupChanges),
    /// Make one now. Replies `backups` once it's there and was read back.
    MakeBackup,
    /// Start again with the backup that a client on this computer has opened, shown to the user and put
    /// ready. Replies `ok` and closes every connection.
    ApplyRestore,
    /// How the encrypted copy in the cloud is doing, without asking the server. Replies `cloud`.
    GetCloud,
    /// Keep one from now on. Replies `cloud`, and sends in the background. If there's a copy that this
    /// computer didn't write, its `state` is `asks` and nothing is sent. The connection and the
    /// passphrase are in the keychain, where the client saves them itself.
    TurnOnCloud,
    /// Stop sending. Replies `cloud`. The copy stays as it is there, unless it's to be deleted.
    TurnOffCloud {
        #[serde(default)]
        delete: bool,
    },
    /// Look at the copy that's there and at what's here. Replies `cloud_found`.
    FindCloud,
    /// Download the whole copy and compare it with what's here. Replies `cloud_checked`, or an error if
    /// anything in it was changed. It takes as long as the download.
    CheckCloud,
    /// Download the copy that the user `seen`, and go on with it here. What's here is moved aside. Replies
    /// `cloud_taken_over` and closes every connection, as `apply_restore` does. No other computer can write
    /// to the copy after that.
    TakeOverCloud {
        seen: String,
    },
    /// What this computer hadn't sent when another one took over. Replies `unsent`.
    ListUnsent,
    /// Write a new copy of what's here, with a new key, in the place of the one that the user `seen`.
    /// Replies `cloud`. The old one stays until the new one is whole, unless it's to go first.
    ReplaceCloud {
        seen: String,
        #[serde(default)]
        delete_first: bool,
    },
    /// Whether devices can reach Friday, and which ones may. Replies `devices`.
    ListDevices,
    /// Invite a device. Replies `pairing`, with a code to type there within ten minutes. Another
    /// invitation takes its place.
    PairDevice {
        name: String,
    },
    /// Take the invitation back.
    CancelPairing,
    /// Take a device's access away and close its connections. Replies `devices`.
    RevokeDevice {
        device: String,
    },
    /// Turn remote access on or off, or change where. Replies `devices`.
    SetRemote(RemoteChanges),
    /// Turn this connection into a stream of `event` messages about all activity.
    Subscribe,
    Status,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DaemonMessage {
    /// The first reply to `chat`: which conversation the turn belongs to.
    TurnStarted {
        conversation: String,
    },
    /// The reply to a `chat` whose `key` was used before. Nothing was started.
    AlreadyStarted {
        conversation: String,
    },
    /// A piece of the `text` that will follow. Clients that don't show words as they arrive
    /// can ignore these, and providers that can't stream don't send any.
    TextDelta {
        text: String,
    },
    /// A whole block of text. It replaces the deltas since the last one.
    Text {
        text: String,
    },
    /// The usual model can't be reached, so `model` on this computer answers.
    StandIn {
        model: String,
        instead_of: String,
    },
    ToolStarted {
        name: String,
        input: Value,
    },
    ToolFinished {
        name: String,
        ok: bool,
    },
    /// Friday needs a yes or no. Answer with `answer_approval`, from any connection.
    ConfirmRequest {
        approval: String,
        tool: String,
        input: Value,
        /// Why Friday has to ask.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        reason: Option<String>,
    },
    /// Someone answered, or (`approved` missing) the turn was stopped.
    ApprovalResolved {
        approval: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        approved: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        by: Option<String>,
    },
    /// The turn is over and saved.
    Done {
        text: String,
    },
    /// The turn was stopped, and nothing was saved.
    Cancelled,
    /// A message sent during a turn wasn't accepted. The turn goes on.
    Rejected {
        message: String,
    },
    /// The request, or the turn, failed.
    Error {
        message: String,
    },
    Status {
        state: AssistantState,
        /// What's wrong, when `state` is `needs_setup`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        problem: Option<String>,
        provider: String,
        /// The one that answers now.
        model: String,
        /// Those that would answer first, if their daily allowance weren't used up.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[cfg_attr(test, ts(optional, as = "Option<Vec<UsedUpModel>>"))]
        used_up: Vec<UsedUpModel>,
        /// The usual model, if it couldn't be reached the last time. Then `model` is the one on this computer
        /// that answers instead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        unreachable: Option<String>,
        /// Where the provider's key was found. Missing until the assistant has loaded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        key: Option<KeySource>,
        /// Where the key for searching the web was found, once the assistant has loaded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        search_key: Option<KeySource>,
        /// How looking at the plan by herself goes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        planning: Option<PlanReview>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        backup: Option<BackupStatus>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        cloud: Option<CloudStatus>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        remote: Option<Remote>,
        version: String,
        protocol: u32,
    },
    Conversations {
        items: Vec<ConversationSummary>,
    },
    Conversation {
        summary: ConversationSummary,
        transcript: Vec<TranscriptItem>,
        /// The question that a failed turn left without an answer. The transcript ends with what
        /// Friday found for it, and sending the same text again carries on from there.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        unfinished: Option<String>,
        /// What Friday is answering right now. It isn't in the transcript until it's done.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        active_turn: Option<ActiveTurn>,
    },
    Approvals {
        items: Vec<Approval>,
    },
    Work {
        goals: Vec<Goal>,
        tasks: Vec<Task>,
    },
    Goal {
        goal: Goal,
    },
    Task {
        task: Task,
    },
    Milestones {
        milestones: Vec<Milestone>,
    },
    /// Either can be missing. The user may change them.
    Searches {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        theory: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        practice: Option<String>,
    },
    Schedule {
        events: Vec<CalendarEvent>,
        routines: Vec<Routine>,
    },
    CalendarEvent {
        event: CalendarEvent,
    },
    /// The reply to every message about the plan.
    Plan {
        plan: Plan,
    },
    /// Something is at that time already, so nothing changed.
    Conflict {
        with: Vec<String>,
        /// Other times that are free, the closest first.
        free: Vec<TimeRange>,
    },
    Leftovers {
        items: Vec<Leftover>,
    },
    /// What came of deleting one. With neither, it's gone.
    Leftover {
        /// Nothing happened yet: Google wants to know this first.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        question: Option<Question>,
        /// Why it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        because: Option<LeftoverReason>,
    },
    Audit {
        items: Vec<AuditEntry>,
    },
    Settings {
        settings: Settings,
    },
    Integrations {
        items: Vec<Integration>,
    },
    Integration {
        integration: Integration,
        /// After refreshing Google: how the plan's calendar there went, if the plan is copied to it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        plan_calendar: Option<PlanCalendar>,
    },
    MailAccounts {
        items: Vec<MailAccount>,
    },
    Backups {
        backups: Backups,
    },
    Cloud {
        cloud: Cloud,
    },
    CloudFound {
        found: CloudFound,
    },
    /// Friday starts again now, with the records of the copy.
    CloudTakenOver {
        /// The folder with what was here before.
        aside: String,
        /// The file with what was never sent from here. Friday doesn't delete it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        unsent: Option<String>,
    },
    Unsent {
        items: Vec<CloudUnsent>,
    },
    CloudChecked {
        items: Vec<CloudCompared>,
    },
    Devices {
        remote: Remote,
    },
    Pairing {
        pairing: Pairing,
    },
    /// Nothing at all for what keeps what was copied from it.
    DisconnectPreview {
        /// Events copied from it, which are deleted.
        events: u32,
        /// How many of them have notes that the user wrote. Those go too.
        with_notes: u32,
        /// The chats that something from it was read in, which stay until the user deletes them.
        chats: Vec<ConversationSummary>,
        /// The plan is copied to a calendar there, and that probably stops too: the account takes back
        /// everything that it allowed Friday.
        #[serde(default)]
        stops_plan_copy: bool,
    },
    Event {
        event: Event,
    },
    Ok,
}

/// Something that happened in the daemon, sent to every subscriber.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    TurnStarted {
        conversation: String,
        text: String,
        source: String,
    },
    TextDelta {
        conversation: String,
        text: String,
    },
    Text {
        conversation: String,
        text: String,
    },
    /// The usual model can't be reached, so `model` on this computer answers.
    StandIn {
        conversation: String,
        model: String,
        instead_of: String,
    },
    ToolStarted {
        conversation: String,
        name: String,
        input: Value,
    },
    ToolFinished {
        conversation: String,
        name: String,
        ok: bool,
    },
    /// Friday is waiting for a yes or no, from any client.
    ConfirmRequested {
        approval: Approval,
    },
    /// `approved` is missing when the turn was stopped instead.
    ApprovalResolved {
        approval: String,
        conversation: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        approved: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        by: Option<String>,
    },
    TurnFinished {
        conversation: String,
        ok: bool,
        /// The user stopped it, so `ok` is false but nothing went wrong.
        #[serde(default)]
        stopped: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        error: Option<String>,
    },
    /// Created, renamed, archived, or new messages saved: refresh it in lists.
    ConversationUpdated {
        conversation: ConversationSummary,
    },
    ConversationDeleted {
        conversation: String,
    },
    /// A goal or task was saved, by any client or by Friday.
    WorkUpdated {
        item: WorkItem,
        id: String,
        title: String,
        status: String,
    },
    /// An account's tasks were copied, and some are new or different.
    WorkImported,
    /// An event or routine was saved.
    ScheduleUpdated,
    /// The plan's blocks, or what's proposed.
    PlanUpdated,
    SettingsUpdated,
    /// One was made, or couldn't be, or how they're made changed.
    BackupsUpdated,
    /// The cloud copy was turned on or off, caught up, fell behind, or another computer took over.
    CloudUpdated,
    /// One was paired, revoked, came or went, or remote access changed.
    DevicesUpdated,
    /// Connected, disconnected, refreshed or failing.
    IntegrationUpdated {
        integration: Integration,
    },
    /// What `status` reports changed, such as the assistant finishing loading.
    StatusUpdated {
        state: AssistantState,
    },
    /// This subscriber fell behind and missed events; refetch what it shows.
    Lagged {
        missed: u64,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wire_shape_is_tagged() {
        let wire = serde_json::to_value(DaemonMessage::ConfirmRequest {
            approval: "a1".into(),
            tool: "save_note".into(),
            input: json!({}),
            reason: None,
        })
        .unwrap();
        assert_eq!(
            wire,
            json!({"type": "confirm_request", "approval": "a1", "tool": "save_note", "input": {}})
        );
    }

    #[test]
    fn optional_fields_have_defaults() {
        let chat: ClientMessage = serde_json::from_value(json!({"type": "chat", "text": "hi"})).unwrap();
        assert_eq!(
            chat,
            ClientMessage::Chat {
                conversation: None,
                text: "hi".into(),
                source: "cli".into(),
                key: None,
            }
        );
        let archive: ClientMessage =
            serde_json::from_value(json!({"type": "archive_conversation", "conversation": "ab12"})).unwrap();
        assert!(matches!(
            archive,
            ClientMessage::ArchiveConversation { archived: true, .. }
        ));
        let list: ClientMessage = serde_json::from_value(json!({"type": "list_conversations"})).unwrap();
        assert!(matches!(list, ClientMessage::ListConversations { limit: None, .. }));
    }

    #[test]
    fn events_nest_inside_event_messages() {
        let wire = serde_json::to_value(DaemonMessage::Event {
            event: Event::TurnFinished {
                conversation: "c1".into(),
                ok: true,
                stopped: false,
                error: None,
            },
        })
        .unwrap();
        assert_eq!(
            wire,
            json!({"type": "event", "event": {"kind": "turn_finished", "conversation": "c1", "ok": true, "stopped": false}})
        );
    }

    #[test]
    fn edits_are_flat_and_leave_out_what_does_not_change() {
        let edit = ClientMessage::SaveTask(TaskChanges {
            id: Some("ab12".into()),
            due: Some(String::new()),
            ..Default::default()
        });
        let wire = json!({"type": "save_task", "id": "ab12", "due": ""});
        assert_eq!(serde_json::to_value(&edit).unwrap(), wire);
        assert_eq!(serde_json::from_value::<ClientMessage>(wire).unwrap(), edit);
    }
}
