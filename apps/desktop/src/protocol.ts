// Generated from crates/friday-protocol. Don't edit; run:
// FRIDAY_GENERATE=1 cargo test -p friday-protocol generated

export const PROTOCOL_VERSION = 3;

export type JsonValue = null | boolean | number | string | JsonValue[] | { [key: string]: JsonValue };

export type ActiveTurn = { 
/**
 * What the user said.
 */
text: string, source: string, };

export type Approval = { id: string, conversation: string, tool: string, input: JsonValue, requested_at: string, };

export type AssistantState = "loading" | "ready" | "needs_setup";

export type AuditEntry = { id: number, at: string, conversation: string | null, tool: string, input: JsonValue, outcome: AuditOutcome, 
/**
 * The error, or the start of the output.
 */
detail: string | null, };

export type AuditOutcome = "ok" | "error" | "declined" | "unknown_tool";

export type CalendarEvent = { id: string, title: string, 
/**
 * Local time with UTC offset, e.g. `2027-01-15T09:00-04:00`.
 */
start: string, end: string, all_day: boolean, location: string | null, notes: string | null, status: EventStatus, source: string, external_id: string | null, };

export type ConversationSummary = { id: string, 
/**
 * Set from the first message unless renamed; `None` until something is said.
 */
title: string | null, 
/**
 * The client that started it: `cli`, `app`, `voice`...
 */
source: string, created_at: string, updated_at: string, archived: boolean, message_count: number, };

export type EventStatus = "confirmed" | "cancelled";

export type Goal = { id: string, title: string, notes: string | null, status: GoalStatus, 
/**
 * 1 high, 2 normal, 3 low.
 */
priority: number, 
/**
 * Local date, `YYYY-MM-DD`.
 */
target_date: string | null, created_at: string, updated_at: string, };

export type GoalChanges = { id?: string, title?: string, notes?: string, status?: GoalStatus, priority?: number, target_date?: string, };

export type GoalStatus = "active" | "paused" | "done" | "dropped";

export type KeySource = "keychain" | "environment" | "none";

export type ProviderInfo = { name: string, model: string, };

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
exists: boolean, default_provider: string, providers: Array<ProviderInfo>, assistant_name: string, user_name: string | null, persona: string | null, };

export type SettingsChanges = { default_provider?: string, 
/**
 * New models, by provider.
 */
models: { [key in string]: string }, assistant_name?: string, user_name?: string, persona?: string, };

export type Task = { id: string, title: string, notes: string | null, status: TaskStatus, priority: number, 
/**
 * Local `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`.
 */
due: string | null, estimate_minutes: number | null, goal_id: string | null, source: string, external_id: string | null, created_at: string, updated_at: string, };

export type TaskChanges = { id?: string, title?: string, notes?: string, status?: TaskStatus, priority?: number, due?: string, 
/**
 * 0 clears it.
 */
estimate_minutes?: number, goal_id?: string, };

export type TaskStatus = "todo" | "in_progress" | "paused" | "done" | "dropped";

export type TranscriptItem = { "kind": "user", seq: number, at: string, text: string, } | { "kind": "assistant", seq: number, at: string, text: string, } | { "kind": "tool_call", seq: number, at: string, id: string, tool: string, input: JsonValue, } | { "kind": "tool_result", seq: number, at: string, tool_use_id: string, output: string, is_error: boolean, };

export type WorkItem = "goal" | "task";

export type ClientMessage = { "type": "chat", conversation?: string, text: string, source: string, } | { "type": "cancel_turn", conversation: string, } | { "type": "list_conversations", limit?: number, search?: string, include_archived: boolean, } | { "type": "get_conversation", conversation: string, } | { "type": "rename_conversation", conversation: string, title: string, } | { "type": "archive_conversation", conversation: string, archived: boolean, } | { "type": "delete_conversation", conversation: string, } | { "type": "list_approvals" } | { "type": "answer_approval", approval: string, approve: boolean, source: string, } | { "type": "list_work", include_closed: boolean, } | { "type": "save_goal" } & GoalChanges | { "type": "save_task" } & TaskChanges | { "type": "list_schedule", from?: string, days?: number, include_cancelled: boolean, } | { "type": "list_audit", limit?: number, before?: number, conversation?: string, outcome?: AuditOutcome, } | { "type": "get_settings" } | { "type": "update_settings" } & SettingsChanges | { "type": "init_config" } | { "type": "reload_credentials" } | { "type": "subscribe" } | { "type": "status" };

export type Event = { "kind": "turn_started", conversation: string, text: string, source: string, } | { "kind": "text_delta", conversation: string, text: string, } | { "kind": "text", conversation: string, text: string, } | { "kind": "tool_started", conversation: string, name: string, input: JsonValue, } | { "kind": "tool_finished", conversation: string, name: string, ok: boolean, } | { "kind": "confirm_requested", approval: Approval, } | { "kind": "approval_resolved", approval: string, conversation: string, approved?: boolean, by?: string, } | { "kind": "turn_finished", conversation: string, ok: boolean, 
/**
 * The user stopped it, so `ok` is false but nothing went wrong.
 */
stopped: boolean, error?: string, } | { "kind": "conversation_updated", conversation: ConversationSummary, } | { "kind": "conversation_deleted", conversation: string, } | { "kind": "work_updated", item: WorkItem, id: string, title: string, status: string, } | { "kind": "schedule_updated" } | { "kind": "settings_updated" } | { "kind": "status_updated", state: AssistantState, } | { "kind": "lagged", missed: number, };

export type DaemonMessage = { "type": "turn_started", conversation: string, } | { "type": "text_delta", text: string, } | { "type": "text", text: string, } | { "type": "tool_started", name: string, input: JsonValue, } | { "type": "tool_finished", name: string, ok: boolean, } | { "type": "confirm_request", approval: string, tool: string, input: JsonValue, } | { "type": "approval_resolved", approval: string, approved?: boolean, by?: string, } | { "type": "done", text: string, } | { "type": "cancelled" } | { "type": "rejected", message: string, } | { "type": "error", message: string, } | { "type": "status", state: AssistantState, 
/**
 * What's wrong, when `state` is `needs_setup`.
 */
problem?: string, provider: string, model: string, 
/**
 * Where the provider's key was found. Missing until the assistant has loaded.
 */
key?: KeySource, version: string, protocol: number, } | { "type": "conversations", items: Array<ConversationSummary>, } | { "type": "conversation", summary: ConversationSummary, transcript: Array<TranscriptItem>, 
/**
 * What Friday is answering right now. It isn't in the transcript until it's done.
 */
active_turn?: ActiveTurn, } | { "type": "approvals", items: Array<Approval>, } | { "type": "work", goals: Array<Goal>, tasks: Array<Task>, } | { "type": "goal", goal: Goal, } | { "type": "task", task: Task, } | { "type": "schedule", events: Array<CalendarEvent>, routines: Array<Routine>, } | { "type": "audit", items: Array<AuditEntry>, } | { "type": "settings", settings: Settings, } | { "type": "event", event: Event, } | { "type": "ok" };

/** Everything the user can do (docs/decisions/0017). `parity.test.tsx` needs an entry for each. */
export const CAPABILITIES = {
  Chat: ["chat"],
  AskOnce: ["chat"],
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
  ViewSchedule: ["list_schedule"],
  ViewAudit: ["list_audit"],
  ViewSettings: ["get_settings"],
  EditSettings: ["update_settings"],
  InitConfig: ["init_config"],
  SaveKey: ["reload_credentials"],
  RemoveKey: ["reload_credentials"],
  Status: ["status"],
  StartDaemon: [],
  Watch: ["subscribe"],
} as const satisfies Record<string, readonly ClientMessage["type"][]>;
