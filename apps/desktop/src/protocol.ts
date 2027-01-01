// Generated from crates/friday-protocol. Don't edit; run:
// FRIDAY_GENERATE=1 cargo test -p friday-protocol generated

export const PROTOCOL_VERSION = 3;

export type JsonValue = null | boolean | number | string | JsonValue[] | { [key: string]: JsonValue };

export type ActiveTurn = { 
/**
 * What the user said.
 */
text: string, source: string, };

export type Approval = { id: string, conversation: string, tool: string, input: JsonValue, 
/**
 * Why Friday has to ask.
 */
reason?: string, requested_at: string, };

export type AssistantState = "loading" | "ready" | "needs_setup";

export type AuditEntry = { id: number, at: string, conversation: string | null, tool: string, input: JsonValue, outcome: AuditOutcome, 
/**
 * The error, or the start of the output.
 */
detail: string | null, 
/**
 * Which client it was done for, when that's known.
 */
source?: string, 
/**
 * Which client the user said yes or no on, when Friday had to ask.
 */
answered_by?: string, };

export type AuditOutcome = "ok" | "error" | "declined" | "unknown_tool";

export type Backup = { 
/**
 * Its file.
 */
name: string, made_at: string, bytes: number, };

export type BackupChanges = { nightly?: boolean, 
/**
 * The whole path. An empty one goes back to the usual place.
 */
folder?: string, keep?: number, };

export type BackupStatus = { nightly: boolean, made_at?: string, problem?: string, };

export type Backups = { nightly: boolean, 
/**
 * Where they go. Missing when there's no usual place on this computer and none was chosen.
 */
folder?: string, 
/**
 * Whether the user chose that folder.
 */
is_chosen: boolean, keep: number, has_passphrase: boolean, 
/**
 * When the last one was made.
 */
made_at?: string, 
/**
 * Why the last try didn't work out.
 */
problem?: string, 
/**
 * Newest first.
 */
items: Array<Backup>, };

export type Block = { id: string, task_id: string, title: string, 
/**
 * Local time with UTC offset.
 */
start: string, end: string, status: BlockStatus, 
/**
 * The user chose this time, so planning leaves it alone.
 */
chosen: boolean, 
/**
 * It's in Google Calendar too, at this time.
 */
in_calendar: boolean, };

export type BlockStatus = "planned" | "done" | "missed" | "skipped" | "dropped";

export type CalendarEvent = { id: string, title: string, 
/**
 * Local time with UTC offset, e.g. `2027-01-15T09:00-04:00`.
 */
start: string, end: string, all_day: boolean, location: string | null, notes: string | null, status: EventStatus, 
/**
 * Whether it takes up the user's time, so that nothing is planned then.
 */
busy: boolean, 
/**
 * The user said so. Otherwise Friday decided, from how its calendar marks it.
 */
busy_chosen: boolean, source: string, external_id: string | null, 
/**
 * For an event from `source`, which owns its title, times, place and this.
 */
imported?: ImportedDetails, };

export type Cloud = { state: CloudState, 
/**
 * Why it asks, or can only be read here.
 */
why?: CloudWhy, 
/**
 * Since when it's in this state.
 */
since?: string, 
/**
 * Everything arrived once.
 */
is_whole: boolean, 
/**
 * Changes that are still to be sent.
 */
waiting: number, 
/**
 * The last time that nothing was left to send.
 */
arrived_at?: string, 
/**
 * Why it can't be sent now.
 */
problem?: string, 
/**
 * What the database there takes up, and may take up.
 */
bytes?: number, space: number, room: CloudRoom, has_connection: boolean, has_passphrase: boolean, 
/**
 * The file with what this computer had never sent when it took over again.
 */
set_aside?: string, };

export type CloudCompared = { 
/**
 * In the user's words, as in `CloudCount`.
 */
what: string, same: number, different: number, only_here: number, only_there: number, 
/**
 * Changed here, and still to be sent. That's no difference.
 */
waiting: number, };

export type CloudCount = { what: string, count: number, };

export type CloudFound = { 
/**
 * Missing if there's no copy yet.
 */
there?: CloudSummary, here: Array<CloudCount>, 
/**
 * What the user saw. Whoever replaces the copy sends it back, and it's refused if the copy has
 * changed since.
 */
seen: string, };

export type CloudRoom = "plenty" | "filling" | "nearly_full" | "full";

export type CloudState = "off" | "on" | "asks" | "taken";

export type CloudStatus = { state: CloudState, waiting: number, arrived_at?: string, problem?: string, room: CloudRoom, };

export type CloudSummary = { changed_at?: string, 
/**
 * Missing if the passphrase of this computer doesn't open it.
 */
counts?: Array<CloudCount>, bytes: number, };

export type CloudUnsent = { 
/**
 * In the user's words, as in `CloudCount`.
 */
what: string, 
/**
 * What the user calls it. For messages, their chat.
 */
label?: string, is_deleted: boolean, count: number, };

export type CloudWhy = "restored" | "found" | "set_back" | "claimed" | "cloned";

export type ConversationSummary = { id: string, 
/**
 * Set from the first message unless renamed; `None` until something is said.
 */
title: string | null, 
/**
 * The client that started it: `cli`, `app`, `voice`...
 */
source: string, created_at: string, updated_at: string, archived: boolean, message_count: number, };

export type Device = { name: string, paired_at: string, last_seen: string, is_connected: boolean, 
/**
 * It gets a notification when an approval waits.
 */
is_notified: boolean, };

export type EventStatus = "confirmed" | "cancelled";

export type Goal = { id: string, title: string, notes: string | null, status: GoalStatus, 
/**
 * 1 high, 2 normal, 3 low.
 */
priority: number, 
/**
 * Local date, `YYYY-MM-DD`.
 */
target_date: string | null, 
/**
 * The goal that this one is a milestone of.
 */
parent_id?: string, created_at: string, updated_at: string, };

export type GoalChanges = { id?: string, title?: string, notes?: string, status?: GoalStatus, priority?: number, target_date?: string, parent_id?: string, };

export type GoalStatus = "active" | "paused" | "done" | "dropped";

export type ImportedDetails = { description: string | null, link: string | null, 
/**
 * Handed in there. `status` stays the user's. Never for events.
 */
submitted: boolean, 
/**
 * Not there any more.
 */
gone: boolean, };

export type Integration = { name: string, 
/**
 * The user signs in to it before connecting. The sign-in goes to the keychain, never here.
 */
account: boolean, state: IntegrationState, 
/**
 * What's wrong and what to do about it, when `state` is `failing`.
 */
problem: string | null, 
/**
 * The last time it answered.
 */
last_refresh: string | null, 
/**
 * How many tools it offers Friday now.
 */
tools: number, 
/**
 * The account's calendars, if the user can choose which ones Friday reads.
 */
calendars?: Array<AccountCalendar>, 
/**
 * How many events the account has but doesn't let Friday read any more. They stay as she last saw
 * them. Missing means none.
 */
held_back?: number, 
/**
 * Only for `mail`, once the user has chosen which account in the Mail app Friday reads.
 */
mail_account?: ChosenMailAccount, };

export type IntegrationState = "disconnected" | "connected" | "failing";

export type KeySource = "keychain" | "environment" | "none";

export type Material = { kind: MaterialKind, title: string, link: string, 
/**
 * What it's good for.
 */
why?: string, };

export type MaterialKind = "theory" | "practice";

export type Milestone = { title: string, target_date: string, };

export type Pairing = { name: string, 
/**
 * To type on the device. It works once.
 */
code: string, expires_at: string, 
/**
 * To open on the device.
 */
address: string, 
/**
 * The address as a QR code: rows of `1` for dark and `0` for light, without the margin.
 */
qr: Array<string>, };

export type Plan = { 
/**
 * In order of time.
 */
blocks: Array<Block>, 
/**
 * What's waiting for the user's answer.
 */
proposal?: Proposal, 
/**
 * The last approved plan can be taken back.
 */
can_undo: boolean, 
/**
 * Open tasks that can't be planned, because nobody said how long they take.
 */
without_estimate: number, 
/**
 * How copying it to Google Calendar goes. Missing while that's off.
 */
calendar?: PlanCalendar, };

export type Suggestion = { task_id: string, title: string, minutes: number, is_new: boolean, 
/**
 * The goal or event that a new one is for.
 */
serves?: string, };

export type PlanChange = { block: string, task_id: string, title: string, from?: TimeRange, to?: TimeRange, };

export type PlanCalendar = { 
/**
 * Why the last try failed, and what to do about it. Friday tries again by herself.
 */
problem?: string, 
/**
 * When it last had everything that's planned.
 */
synced_at?: string, 
/**
 * How many events of blocks that aren't planned any more Friday couldn't delete by herself.
 */
leftovers: number, 
/**
 * How many of them Google has a question about, which the user hasn't answered.
 */
asking: number, };

export type AccountCalendar = { 
/**
 * For `choose_calendars`. Clients don't show it.
 */
id: string, name: string, 
/**
 * Whether Friday reads it.
 */
chosen: boolean, 
/**
 * It only says when somebody is busy, so it can't be chosen.
 */
busy_only: boolean, };

export type ChosenMailAccount = { 
/**
 * What the user calls it in Mail.
 */
name: string, 
/**
 * It's what they call their Outlook mail.
 */
is_outlook: boolean, };

export type MailAccount = { 
/**
 * For `choose_mail_account`. Clients don't show it.
 */
id: string, name: string, 
/**
 * Whether Friday reads it.
 */
chosen: boolean, 
/**
 * Whether it's the user's Outlook mail: what they said, or a guess until they choose it.
 */
is_outlook: boolean, };

export type Leftover = { 
/**
 * The id of its block.
 */
block: string, title: string, start: string, end: string, 
/**
 * Missing if Friday is about to delete it.
 */
because?: LeftoverReason, };

export type LeftoverReason = "asks" | "kept" | "refused";

export type Question = { id: string, 
/**
 * Who asks, such as "Google Calendar".
 */
product: string, 
/**
 * What Friday wants to use there.
 */
tool: string, 
/**
 * In Markdown.
 */
message: string, title: string, options: Array<QuestionOption>, };

export type QuestionOption = { 
/**
 * What to answer with.
 */
value: string, label: string, };

export type PlanLimits = { daily_minutes?: number, buffer_hours?: number, };

export type PlanReview = { 
/**
 * The last night that she did.
 */
reviewed_at?: string, 
/**
 * What didn't work out the last time. She tries again by herself.
 */
problem?: string, };

export type PlannedLater = { task_id: string, title: string, 
/**
 * Local `YYYY-MM-DD`.
 */
from: string, };

export type PlannerChanges = { study_hours?: string, 
/**
 * By weekday. An empty string makes the day like the others.
 */
days?: { [key in string]: string }, longest_block_minutes?: number, shortest_block_minutes?: number, break_minutes?: number, daily_minutes?: number, buffer_hours?: number, suggest?: boolean, };

export type PlannerSettings = { 
/**
 * Local `HH:MM-HH:MM`, or `off`.
 */
study_hours: string, 
/**
 * Weekdays that are different, such as `sat`.
 */
days: { [key in string]: string }, longest_block_minutes: number, shortest_block_minutes: number, break_minutes: number, daily_minutes: number, buffer_hours: number, 
/**
 * Whether Friday suggests by herself how to prepare for new exams and assignments.
 */
suggest: boolean, };

export type Proposal = { id: string, 
/**
 * Goes up with every edit. Approving names the version that the user saw.
 */
version: number, 
/**
 * Tasks and estimates that aren't on the board until the user approves the plan.
 */
suggestions: Array<Suggestion>, changes: Array<PlanChange>, 
/**
 * What there's no time for before its deadline.
 */
short: Array<Shortage>, 
/**
 * What would make everything fit. Any one of them does.
 */
ways_out: Array<PlanLimits>, 
/**
 * Too far away to plan yet.
 */
later: Array<PlannedLater>, 
/**
 * Titles of tasks whose deadline has passed.
 */
overdue: Array<string>, 
/**
 * What was allowed for this plan only.
 */
limits: PlanLimits, created_at: string, };

export type ProviderInfo = { name: string, model: string, 
/**
 * The models that take over when the daily allowance of the one before is used up. Missing
 * when this provider can't do that.
 */
fallback_models?: Array<string>, 
/**
 * Whether it runs on this computer. Only such a one can be the `offline_provider`.
 */
is_here: boolean, };

export type KeyUse = "model" | "search";

export type KeyInfo = { 
/**
 * What it's saved as, such as `gemini` or `tavily`.
 */
name: string, used_for: KeyUse, };

export type Remote = { enabled: boolean, 
/**
 * What the devices open.
 */
address?: string, 
/**
 * Where `fridayd` listens on this computer. Something like Tailscale brings the devices there.
 */
port: number, is_listening: boolean, 
/**
 * Why it isn't listening although it's on.
 */
problem?: string, 
/**
 * In order of name.
 */
devices: Array<Device>, };

export type RemoteChanges = { enabled?: boolean, address?: string, port?: number, };

export type Routine = { id: string, title: string, kind: RoutineKind, 
/**
 * Lowercase three-letter days, e.g. `["mon", "wed", "fri"]`.
 */
days: Array<string>, 
/**
 * Local `HH:MM`. An end earlier than the start means it ends the next day.
 */
start_time: string, end_time: string, active: boolean, notes: string | null, };

export type RoutineKind = "sleep" | "class" | "work" | "exercise" | "meal" | "study" | "other";

export type Settings = { 
/**
 * Where the file is, or would be.
 */
location: string, 
/**
 * Without a file, these are the built-in defaults.
 */
exists: boolean, default_provider: string, 
/**
 * For conversations with private content in them. Missing means the default one.
 */
private_provider?: string, 
/**
 * Answers while the usual one can't be reached. Missing means that Friday waits for the internet.
 */
offline_provider?: string, providers: Array<ProviderInfo>, 
/**
 * The keys Friday can use. Never the keys themselves, nor whether they're saved.
 */
keys: Array<KeyInfo>, assistant_name: string, user_name: string | null, persona: string | null, planner: PlannerSettings, };

export type SettingsChanges = { default_provider?: string, private_provider?: string, offline_provider?: string, 
/**
 * New models, by provider.
 */
models: { [key in string]: string }, 
/**
 * New lists of the models that take over at the daily limit, by provider. An empty one
 * stops at the limit.
 */
fallback_models?: { [key in string]: Array<string> }, assistant_name?: string, user_name?: string, persona?: string, planner?: PlannerChanges, };

export type Shortage = { task_id: string, title: string, minutes: number, };

export type Task = { id: string, title: string, notes: string | null, status: TaskStatus, priority: number, 
/**
 * Local `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`.
 */
due: string | null, estimate_minutes: number | null, goal_id: string | null, source: string, external_id: string | null, 
/**
 * For a task from `source`, which owns its title, due date and this.
 */
imported?: ImportedDetails, 
/**
 * Theory first. Missing when there's none.
 */
material?: Array<Material>, 
/**
 * The user put it where it is on the board. Missing when its date and priority did.
 */
placed?: boolean, created_at: string, updated_at: string, };

export type TaskChanges = { id?: string, title?: string, notes?: string, status?: TaskStatus, priority?: number, due?: string, 
/**
 * 0 clears it.
 */
estimate_minutes?: number, goal_id?: string, };

export type TaskStatus = "todo" | "in_progress" | "paused" | "done" | "dropped";

export type TimeRange = { start: string, end: string, };

export type TranscriptItem = { "kind": "user", seq: number, at: string, text: string, } | { "kind": "assistant", seq: number, at: string, text: string, 
/**
 * The links in it that the user wrote or a search found. Any other may have been made
 * up to carry data out, so a client shows where it goes before opening it.
 */
known_links?: Array<string>, } | { "kind": "tool_call", seq: number, at: string, id: string, tool: string, input: JsonValue, } | { "kind": "tool_result", seq: number, at: string, tool_use_id: string, output: string, is_error: boolean, };

export type UsedUpModel = { model: string, 
/**
 * When it starts again.
 */
until: string, };

export type WorkItem = "goal" | "task";

export type ClientMessage = { "type": "chat", conversation?: string, text: string, 
/**
 * A paired device's is the name that the user gave it, whatever it says here.
 */
source: string, 
/**
 * Something random that's new for each message. If the same one arrives twice, because the
 * client couldn't tell whether the first got through, the reply is `already_started`.
 */
key?: string, } | { "type": "cancel_turn", conversation: string, } | { "type": "list_conversations", limit?: number, search?: string, include_archived: boolean, } | { "type": "get_conversation", conversation: string, } | { "type": "rename_conversation", conversation: string, title: string, } | { "type": "archive_conversation", conversation: string, archived: boolean, } | { "type": "delete_conversation", conversation: string, } | { "type": "list_approvals" } | { "type": "answer_approval", approval: string, approve: boolean, source: string, } | { "type": "list_work", include_closed: boolean, } | { "type": "save_goal" } & GoalChanges | { "type": "save_task" } & TaskChanges | { "type": "place_task", task: string, before?: string, } | { "type": "sort_tasks", status: TaskStatus, } | { "type": "suggest_milestones", goal: string, } | { "type": "suggest_searches", task: string, } | { "type": "find_material", task: string, theory?: string, practice?: string, } | { "type": "drop_material", task: string, link: string, } | { "type": "list_schedule", from?: string, days?: number, include_cancelled: boolean, } | { "type": "set_event_busy", event: string, busy?: boolean, } | { "type": "get_plan", from?: string, days?: number, } | { "type": "make_plan" } & PlanLimits | { "type": "prepare", item: string, } | { "type": "edit_suggestion", plan: string, version: number, task: string, title?: string, minutes?: number, } | { "type": "edit_plan", plan: string, version: number, block: string, 
/**
 * Local `YYYY-MM-DDTHH:MM`, or RFC 3339.
 */
start?: string, minutes?: number, } | { "type": "approve_plan", plan: string, version: number, } | { "type": "decline_plan", plan: string, version: number, } | { "type": "undo_plan" } | { "type": "set_plan_calendar", on: boolean, } | { "type": "list_leftovers" } | { "type": "delete_leftover", block: string, } | { "type": "answer_leftover", block: string, question: string, 
/**
 * The `value` of one of the options. Missing if they closed the question: it can still be
 * asked again.
 */
choice?: string, } | { "type": "set_block", block: string, status: BlockStatus, } | { "type": "move_block", block: string, start?: string, minutes?: number, } | { "type": "list_audit", limit?: number, before?: number, conversation?: string, outcome?: AuditOutcome, } | { "type": "get_settings" } | { "type": "update_settings" } & SettingsChanges | { "type": "init_config" } | { "type": "reload_credentials", name?: string | null, } | { "type": "list_integrations" } | { "type": "connect_integration", name: string, } | { "type": "choose_calendars", name: string, calendars: Array<string>, } | { "type": "list_mail_accounts" } | { "type": "choose_mail_account", 
/**
 * The id in [`MailAccount::id`].
 */
account: string, 
/**
 * It's what the user calls their Outlook mail.
 */
is_outlook: boolean, } | { "type": "preview_disconnect", name: string, } | { "type": "disconnect_integration", name: string, } | { "type": "refresh_integration", name: string, } | { "type": "get_backups" } | { "type": "set_backups" } & BackupChanges | { "type": "make_backup" } | { "type": "apply_restore" } | { "type": "get_cloud" } | { "type": "turn_on_cloud" } | { "type": "turn_off_cloud", delete: boolean, } | { "type": "find_cloud" } | { "type": "check_cloud" } | { "type": "take_over_cloud", seen: string, } | { "type": "list_unsent" } | { "type": "replace_cloud", seen: string, delete_first: boolean, } | { "type": "list_devices" } | { "type": "pair_device", name: string, } | { "type": "cancel_pairing" } | { "type": "revoke_device", device: string, } | { "type": "set_remote" } & RemoteChanges | { "type": "subscribe" } | { "type": "status" };

export type Event = { "kind": "turn_started", conversation: string, text: string, source: string, } | { "kind": "text_delta", conversation: string, text: string, } | { "kind": "text", conversation: string, text: string, } | { "kind": "stand_in", conversation: string, model: string, instead_of: string, } | { "kind": "tool_started", conversation: string, name: string, input: JsonValue, } | { "kind": "tool_finished", conversation: string, name: string, ok: boolean, } | { "kind": "confirm_requested", approval: Approval, } | { "kind": "approval_resolved", approval: string, conversation: string, approved?: boolean, by?: string, } | { "kind": "turn_finished", conversation: string, ok: boolean, 
/**
 * The user stopped it, so `ok` is false but nothing went wrong.
 */
stopped: boolean, error?: string, } | { "kind": "conversation_updated", conversation: ConversationSummary, } | { "kind": "conversation_deleted", conversation: string, } | { "kind": "work_updated", item: WorkItem, id: string, title: string, status: string, } | { "kind": "work_imported" } | { "kind": "schedule_updated" } | { "kind": "plan_updated" } | { "kind": "settings_updated" } | { "kind": "backups_updated" } | { "kind": "cloud_updated" } | { "kind": "devices_updated" } | { "kind": "integration_updated", integration: Integration, } | { "kind": "status_updated", state: AssistantState, } | { "kind": "lagged", missed: number, };

export type DaemonMessage = { "type": "turn_started", conversation: string, } | { "type": "already_started", conversation: string, } | { "type": "text_delta", text: string, } | { "type": "text", text: string, } | { "type": "stand_in", model: string, instead_of: string, } | { "type": "tool_started", name: string, input: JsonValue, } | { "type": "tool_finished", name: string, ok: boolean, } | { "type": "confirm_request", approval: string, tool: string, input: JsonValue, 
/**
 * Why Friday has to ask.
 */
reason?: string, } | { "type": "approval_resolved", approval: string, approved?: boolean, by?: string, } | { "type": "done", text: string, } | { "type": "cancelled" } | { "type": "rejected", message: string, } | { "type": "error", message: string, } | { "type": "status", state: AssistantState, 
/**
 * What's wrong, when `state` is `needs_setup`.
 */
problem?: string, provider: string, 
/**
 * The one that answers now.
 */
model: string, 
/**
 * Those that would answer first, if their daily allowance weren't used up.
 */
used_up?: Array<UsedUpModel>, 
/**
 * The usual model, if it couldn't be reached the last time. Then `model` is the one on this computer
 * that answers instead.
 */
unreachable?: string, 
/**
 * Where the provider's key was found. Missing until the assistant has loaded.
 */
key?: KeySource, 
/**
 * Where the key for searching the web was found, once the assistant has loaded.
 */
search_key?: KeySource, 
/**
 * How looking at the plan by herself goes.
 */
planning?: PlanReview, backup?: BackupStatus, cloud?: CloudStatus, remote?: Remote, version: string, protocol: number, } | { "type": "conversations", items: Array<ConversationSummary>, } | { "type": "conversation", summary: ConversationSummary, transcript: Array<TranscriptItem>, 
/**
 * The question that a failed turn left without an answer. The transcript ends with what
 * Friday found for it, and sending the same text again carries on from there.
 */
unfinished?: string, 
/**
 * What Friday is answering right now. It isn't in the transcript until it's done.
 */
active_turn?: ActiveTurn, } | { "type": "approvals", items: Array<Approval>, } | { "type": "work", goals: Array<Goal>, tasks: Array<Task>, } | { "type": "goal", goal: Goal, } | { "type": "task", task: Task, } | { "type": "milestones", milestones: Array<Milestone>, } | { "type": "searches", theory?: string, practice?: string, } | { "type": "schedule", events: Array<CalendarEvent>, routines: Array<Routine>, } | { "type": "calendar_event", event: CalendarEvent, } | { "type": "plan", plan: Plan, } | { "type": "conflict", with: Array<string>, 
/**
 * Other times that are free, the closest first.
 */
free: Array<TimeRange>, } | { "type": "leftovers", items: Array<Leftover>, } | { "type": "leftover", 
/**
 * Nothing happened yet: Google wants to know this first.
 */
question?: Question, 
/**
 * Why it stays.
 */
because?: LeftoverReason, } | { "type": "audit", items: Array<AuditEntry>, } | { "type": "settings", settings: Settings, } | { "type": "integrations", items: Array<Integration>, } | { "type": "integration", integration: Integration, 
/**
 * After refreshing Google: how the plan's calendar there went, if the plan is copied to it.
 */
plan_calendar?: PlanCalendar, } | { "type": "mail_accounts", items: Array<MailAccount>, } | { "type": "backups", backups: Backups, } | { "type": "cloud", cloud: Cloud, } | { "type": "cloud_found", found: CloudFound, } | { "type": "cloud_taken_over", 
/**
 * The folder with what was here before.
 */
aside: string, 
/**
 * The file with what was never sent from here. Friday doesn't delete it.
 */
unsent?: string, } | { "type": "unsent", items: Array<CloudUnsent>, } | { "type": "cloud_checked", items: Array<CloudCompared>, } | { "type": "devices", remote: Remote, } | { "type": "pairing", pairing: Pairing, } | { "type": "disconnect_preview", 
/**
 * Events copied from it, which are deleted.
 */
events: number, 
/**
 * How many of them have notes that the user wrote. Those go too.
 */
with_notes: number, 
/**
 * The chats that something from it was read in, which stay until the user deletes them.
 */
chats: Array<ConversationSummary>, 
/**
 * The plan is copied to a calendar there, and that probably stops too: the account takes back
 * everything that it allowed Friday.
 */
stops_plan_copy: boolean, } | { "type": "event", event: Event, } | { "type": "ok" };

/** Everything the user can do (docs/decisions/0017). `parity.test.tsx` needs an entry for each. */
export const CAPABILITIES = {
  Chat: ["chat"],
  AskOnce: ["chat"],
  RetryTurn: ["get_conversation", "list_conversations", "chat"],
  StopTurn: ["cancel_turn"],
  ListConversations: ["list_conversations"],
  ReadConversation: ["get_conversation"],
  ContinueConversation: ["get_conversation", "list_conversations", "chat"],
  RenameConversation: ["rename_conversation"],
  ArchiveConversation: ["archive_conversation"],
  DeleteConversation: ["delete_conversation"],
  ListApprovals: ["list_approvals"],
  AnswerApproval: ["answer_approval"],
  ViewWork: ["list_work"],
  CreateGoal: ["save_goal"],
  EditGoal: ["save_goal"],
  CreateTask: ["save_task"],
  EditTask: ["save_task"],
  ArrangeTasks: ["place_task", "sort_tasks"],
  ViewSchedule: ["list_schedule"],
  SetEventBusy: ["set_event_busy"],
  ViewPlan: ["get_plan"],
  MakePlan: ["make_plan"],
  PrepareWork: ["prepare"],
  SuggestMilestones: ["suggest_milestones", "save_goal"],
  FindMaterial: ["suggest_searches", "find_material"],
  DropMaterial: ["drop_material"],
  EditSuggestion: ["get_plan", "edit_suggestion"],
  EditPlan: ["get_plan", "edit_plan"],
  AnswerPlan: ["approve_plan", "decline_plan"],
  UndoPlan: ["undo_plan"],
  CopyPlan: ["set_plan_calendar"],
  ClearCalendar: ["list_leftovers", "delete_leftover", "answer_leftover"],
  SetBlock: ["set_block"],
  MoveBlock: ["move_block"],
  ViewAudit: ["list_audit"],
  ViewSettings: ["get_settings"],
  EditSettings: ["update_settings"],
  InitConfig: ["init_config"],
  SaveKey: ["reload_credentials"],
  RemoveKey: ["reload_credentials"],
  ViewIntegrations: ["list_integrations"],
  SignIn: ["connect_integration"],
  ConnectIntegration: ["connect_integration"],
  DisconnectIntegration: ["preview_disconnect", "disconnect_integration"],
  ChooseCalendars: ["list_integrations", "choose_calendars"],
  ChooseMailAccount: ["list_mail_accounts", "choose_mail_account"],
  RefreshIntegration: ["refresh_integration"],
  ViewBackups: ["get_backups"],
  MakeBackup: ["make_backup"],
  SetBackups: ["set_backups"],
  SetPassphrase: ["reload_credentials"],
  RestoreBackup: ["apply_restore"],
  ViewCloud: ["get_cloud"],
  SetUpCloud: ["reload_credentials"],
  TurnOnCloud: ["turn_on_cloud"],
  TurnOffCloud: ["turn_off_cloud"],
  CheckCloud: ["check_cloud"],
  ReplaceCloud: ["find_cloud", "replace_cloud"],
  TakeOverCloud: ["find_cloud", "take_over_cloud"],
  ViewUnsent: ["list_unsent"],
  ViewDevices: ["list_devices"],
  SetRemote: ["set_remote"],
  PairDevice: ["pair_device", "cancel_pairing"],
  RevokeDevice: ["revoke_device"],
  Status: ["status"],
  StartDaemon: [],
  Watch: ["subscribe"],
} as const satisfies Record<string, readonly ClientMessage["type"][]>;
