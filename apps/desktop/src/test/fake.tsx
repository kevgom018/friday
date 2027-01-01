// A stand-in for fridayd: answers with fixed records, and remembers what it was asked. The
// types come from the Rust side, so it can't drift from the real protocol unnoticed.

import { QueryClientProvider } from "@tanstack/react-query";
import { act, render } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { App } from "../App";
import type {
  Approval,
  AuditEntry,
  Backups,
  Block,
  CalendarEvent,
  ClientMessage,
  Cloud,
  ConversationSummary,
  DaemonMessage,
  Device,
  Event,
  Goal,
  Integration,
  Leftover,
  MailAccount,
  Milestone,
  Plan,
  Proposal,
  Question,
  Remote,
  Routine,
  Settings,
  Suggestion,
  Task,
  TranscriptItem,
} from "../protocol";
import { FridayProvider } from "../state/friday";
import { createQueries } from "../state/queries";
import { type Chat, Failure, type Host, type Phone, type Request, type Transport } from "../transport";

const AT = "2026-12-29T14:00:00Z";

export const CHAT: ConversationSummary = {
  id: "11111111-aaaa",
  title: "Exam prep",
  source: "cli",
  created_at: AT,
  updated_at: AT,
  archived: false,
  message_count: 2,
};

export const APPROVAL: Approval = {
  id: "22222222-bbbb",
  conversation: CHAT.id,
  tool: "save_note",
  input: { text: "buy milk" },
  requested_at: AT,
};

export const IPAD: Device = {
  name: "iPad",
  paired_at: AT,
  last_seen: AT,
  is_connected: true,
  is_notified: false,
};

export const LEFTOVER: Leftover = {
  block: "99999999-aaaa",
  title: "Read chapter 7",
  start: "2027-01-11T16:00:00-04:00",
  end: "2027-01-11T17:00:00-04:00",
  because: "asks",
};

export const QUESTION: Question = {
  id: "question-1",
  product: "Google Calendar",
  tool: "delete_event",
  message: "**Not planned any more: Read chapter 7**  \nMon, Jan 11",
  title: "Allow Friday to use delete_event?",
  options: [
    { value: "ALLOW_ONCE", label: "Allow once" },
    { value: "DENY_ONCE", label: "Don't allow" },
  ],
};

export const GOAL: Goal = {
  id: "33333333-cccc",
  title: "Pass Calculus",
  notes: null,
  status: "active",
  priority: 1,
  target_date: "2027-05-20",
  created_at: AT,
  updated_at: AT,
};

export const TASK: Task = {
  id: "44444444-dddd",
  title: "Read chapter 7",
  notes: null,
  status: "todo",
  priority: 2,
  due: "2027-01-15",
  estimate_minutes: 90,
  goal_id: GOAL.id,
  source: "user",
  external_id: null,
  created_at: AT,
  updated_at: AT,
};

/** At noon today, so it's in the week that opens first. */
const noon = new Date(new Date().setHours(12, 0, 0, 0));

export const EVENT: CalendarEvent = {
  id: "66666666-ffff",
  title: "Dentist",
  start: noon.toISOString(),
  end: new Date(noon.getTime() + 3_600_000).toISOString(),
  all_day: false,
  location: "Suite 4",
  notes: null,
  status: "confirmed",
  busy: true,
  busy_chosen: false,
  source: "user",
  external_id: null,
};

/** Later today, for the same reason. */
export const BLOCK: Block = {
  id: "77777777-abab",
  task_id: TASK.id,
  title: TASK.title,
  start: new Date(noon.getTime() + 2 * 3_600_000).toISOString(),
  end: new Date(noon.getTime() + 3 * 3_600_000).toISOString(),
  status: "planned",
  chosen: false,
  in_calendar: false,
};

export const PROPOSAL: Proposal = {
  id: "88888888-cdcd",
  version: 3,
  suggestions: [],
  changes: [
    { block: BLOCK.id, task_id: TASK.id, title: TASK.title, to: { start: BLOCK.start, end: BLOCK.end } },
  ],
  short: [],
  ways_out: [],
  later: [],
  overdue: [],
  limits: {},
  created_at: AT,
};

export const SUGGESTION: Suggestion = {
  task_id: "99999999-abab",
  title: "Review limits",
  minutes: 90,
  is_new: true,
  serves: GOAL.title,
};

/** An assignment, copied from Moodle. */
export const ESSAY: Task = {
  ...TASK,
  id: "55555555-eeee",
  title: "Essay (ESPA3101)",
  due: "2027-01-20T23:59",
  estimate_minutes: null,
  goal_id: null,
  source: "moodle",
  external_id: "assign:7",
  imported: {
    description: "Two pages about Lloréns Torres.",
    link: "https://online.upr.edu/mod/assign/view.php?id=70",
    submitted: false,
    gone: false,
  },
};

export const MOODLE: Integration = {
  name: "moodle",
  account: true,
  state: "disconnected",
  problem: null,
  last_refresh: null,
  tools: 0,
};

export const GOOGLE: Integration = { ...MOODLE, name: "google" };

export const OUTLOOK: Integration = { ...MOODLE, name: "outlook" };

export const MAIL: Integration = { ...MOODLE, name: "mail" };

export const WEATHER: Integration = {
  name: "weather",
  account: false,
  state: "connected",
  problem: null,
  last_refresh: AT,
  tools: 2,
};

export class FakeFriday implements Transport, Host, Phone {
  sent: ClientMessage[] = [];
  /** What the host was asked. Keys are only counted, as nothing should keep one. */
  hosted: string[] = [];
  running = true;
  chats = [CHAT];
  transcript: TranscriptItem[] = [
    { kind: "user", seq: 1, at: AT, text: "When is the exam?" },
    { kind: "assistant", seq: 2, at: AT, text: "On **Friday**." },
  ];
  /** The question that a failed turn left. */
  unfinished: string | undefined;
  approvals: Approval[] = [];
  goals = [GOAL];
  tasks = [TASK];
  /** What a change to a task replies. */
  saved: Task = TASK;
  milestones: Milestone[] = [];
  events: CalendarEvent[] = [];
  routines: Routine[] = [];
  plan: Plan = { blocks: [], can_undo: false, without_estimate: 0 };
  /** What's at the time that a block is moved to. */
  conflict: Extract<DaemonMessage, { type: "conflict" }> | undefined;
  audit: AuditEntry[] = [
    {
      id: 7,
      at: AT,
      conversation: CHAT.id,
      tool: "save_task",
      input: { title: "Read chapter 7" },
      outcome: "ok",
      detail: "saved",
    },
  ];
  integrations = [WEATHER];
  /** In the Mail app. */
  mailAccounts: MailAccount[] = [
    { id: "id-home", name: "Home", chosen: false, is_outlook: false },
    { id: "id-school", name: "School", chosen: false, is_outlook: true },
  ];
  backups: Backups = {
    nightly: true,
    folder: "/scratch/Friday",
    is_chosen: false,
    keep: 14,
    has_passphrase: true,
    made_at: AT,
    items: [{ name: "friday-20270105T070000Z.tar.age", made_at: "2027-01-05T07:00:00Z", bytes: 1_200_000 }],
  };
  cloud: Cloud = {
    state: "on",
    is_whole: true,
    waiting: 0,
    arrived_at: AT,
    bytes: 62_000_000,
    space: 500_000_000,
    room: "plenty",
    has_connection: true,
    has_passphrase: true,
  };
  remote: Remote = {
    enabled: true,
    address: "https://mac.example",
    port: 7433,
    is_listening: true,
    devices: [IPAD],
  };
  /** Whether this computer's passphrase is the one of the cloud copy. */
  opensCopy = true;
  leftovers: Leftover[] = [];
  /** Google asks it about everything that's deleted. */
  question: Question | undefined;
  settings: Settings = {
    location: "/scratch/friday.toml",
    exists: true,
    default_provider: "gemini",
    providers: [
      { name: "gemini", model: "gemini-x", fallback_models: [], is_here: false },
      { name: "ollama", model: "qwen3:8b", fallback_models: ["old"], is_here: true },
    ],
    keys: [
      { name: "gemini", used_for: "model" },
      { name: "ollama", used_for: "model" },
      { name: "tavily", used_for: "search" },
    ],
    assistant_name: "Friday",
    user_name: null,
    persona: null,
    planner: {
      study_hours: "09:00-21:00",
      days: { sun: "off" },
      longest_block_minutes: 90,
      shortest_block_minutes: 30,
      break_minutes: 15,
      daily_minutes: 180,
      buffer_hours: 24,
      suggest: true,
    },
  };
  status: Extract<DaemonMessage, { type: "status" }> = {
    type: "status",
    state: "ready",
    provider: "gemini",
    model: "gemini-x",
    key: "keychain",
    search_key: "none",
    version: "0.1.0",
    protocol: 3,
  };
  /** Requests of these kinds are refused with a message. */
  refuses: Partial<Record<Request["type"], string>> = {};

  #onEvent: ((event: Event) => void) | undefined;
  #onLost: ((failure: Failure) => void) | undefined;
  #turn:
    | { onMessage: (message: DaemonMessage) => void; over: () => void; lost: (failure: Failure) => void }
    | undefined;

  async request(message: Request): Promise<DaemonMessage> {
    if (!this.running) throw new Failure("not_running", "fridayd isn't running");
    this.sent.push(message);
    const refusal = this.refuses[message.type];
    if (refusal) throw new Failure("failed", refusal);
    switch (message.type) {
      case "status":
        return this.status;
      case "list_conversations":
        return { type: "conversations", items: this.chats };
      case "get_conversation":
        return {
          type: "conversation",
          summary: this.chats[0] ?? CHAT,
          transcript: this.transcript,
          unfinished: this.unfinished,
        };
      case "list_approvals":
        return { type: "approvals", items: this.approvals };
      case "list_work":
        return { type: "work", goals: this.goals, tasks: this.tasks };
      case "save_goal":
        return { type: "goal", goal: GOAL };
      case "save_task":
      case "place_task":
      case "find_material":
      case "drop_material":
        return { type: "task", task: this.saved };
      case "suggest_milestones":
        return { type: "milestones", milestones: this.milestones };
      case "suggest_searches":
        return { type: "searches", theory: "limits explained", practice: "limits exercises" };
      case "list_schedule":
        return { type: "schedule", events: this.events, routines: this.routines };
      case "set_event_busy":
        return { type: "calendar_event", event: EVENT };
      case "edit_plan":
      case "move_block":
        return this.conflict ?? { type: "plan", plan: this.plan };
      case "get_plan":
      case "make_plan":
      case "prepare":
      case "edit_suggestion":
      case "approve_plan":
      case "decline_plan":
      case "undo_plan":
      case "set_plan_calendar":
      case "set_block":
        return { type: "plan", plan: this.plan };
      case "list_leftovers":
        return { type: "leftovers", items: this.leftovers };
      case "delete_leftover":
        return { type: "leftover", ...(this.question && { question: this.question, because: "asks" }) };
      case "answer_leftover":
        if (message.choice === "ALLOW_ONCE") {
          this.leftovers = this.leftovers.filter((leftover) => leftover.block !== message.block);
        }
        return { type: "leftover" };
      case "list_audit":
        return { type: "audit", items: this.audit };
      case "get_settings":
      case "update_settings":
      case "init_config":
        return { type: "settings", settings: this.settings };
      case "get_backups":
      case "make_backup":
        return { type: "backups", backups: this.backups };
      case "set_backups": {
        const { type: _, folder, ...changes } = message;
        this.backups = { ...this.backups, ...changes, ...(folder && { folder, is_chosen: true }) };
        return { type: "backups", backups: this.backups };
      }
      case "get_cloud":
        return { type: "cloud", cloud: this.cloud };
      case "turn_on_cloud":
      case "replace_cloud":
        this.cloud = { ...this.cloud, state: "on", why: undefined };
        return { type: "cloud", cloud: this.cloud };
      case "turn_off_cloud":
        this.cloud = { ...this.cloud, state: "off" };
        return { type: "cloud", cloud: this.cloud };
      case "take_over_cloud":
        return {
          type: "cloud_taken_over",
          aside: "/scratch/before-takeover-20270106T000000Z",
          unsent: "/scratch/unsent-20270106T000000Z.json",
        };
      case "list_unsent":
        return {
          type: "unsent",
          items: [
            { what: "tasks", label: "Read chapter 3", is_deleted: false, count: 1 },
            { what: "messages", label: "Exam prep", is_deleted: false, count: 2 },
            { what: "chats", is_deleted: true, count: 1 },
          ],
        };
      case "check_cloud":
        return {
          type: "cloud_checked",
          items: [
            { what: "chats", same: 12, different: 0, only_here: 0, only_there: 0, waiting: 1 },
            { what: "tasks", same: 4, different: 1, only_here: 0, only_there: 2, waiting: 0 },
          ],
        };
      case "find_cloud":
        return {
          type: "cloud_found",
          found: {
            there: {
              changed_at: AT,
              ...(this.opensCopy && { counts: [{ what: "chats", count: 12 }] }),
              bytes: 62_000_000,
            },
            here: [{ what: "chats", count: 3 }],
            seen: "1:abc",
          },
        };
      case "list_devices":
        return { type: "devices", remote: this.remote };
      case "set_remote": {
        const { type: _, ...changes } = message;
        this.remote = { ...this.remote, ...changes };
        return { type: "devices", remote: this.remote };
      }
      case "revoke_device":
        this.remote = {
          ...this.remote,
          devices: this.remote.devices.filter((device) => device.name !== message.device),
        };
        return { type: "devices", remote: this.remote };
      case "pair_device":
        return {
          type: "pairing",
          pairing: {
            name: message.name,
            code: "ABCD-EFGH",
            expires_at: AT,
            address: "https://mac.example",
            qr: ["10", "01"],
          },
        };
      case "list_integrations":
        return { type: "integrations", items: this.integrations };
      case "list_mail_accounts":
        return { type: "mail_accounts", items: this.mailAccounts };
      case "preview_disconnect":
        return {
          type: "disconnect_preview",
          events: 2,
          with_notes: 1,
          chats: this.chats,
          stops_plan_copy: this.stopsPlanCopy,
        };
      case "connect_integration":
      case "choose_calendars":
      case "choose_mail_account":
      case "disconnect_integration":
      case "refresh_integration":
        return { type: "integration", integration: this.integrations[0] ?? WEATHER };
      case "cancel_turn":
      case "rename_conversation":
      case "archive_conversation":
      case "delete_conversation":
      case "answer_approval":
      case "sort_tasks":
      case "reload_credentials":
      case "apply_restore":
      case "cancel_pairing":
        return { type: "ok" };
    }
  }

  /** Loses the connection right after a chat message was sent, before any answer. */
  losesChats = false;

  async chat(message: Chat, onMessage: (message: DaemonMessage) => void): Promise<void> {
    this.sent.push(message);
    if (this.losesChats) throw new Failure("not_running", "the connection was lost");
    onMessage({ type: "turn_started", conversation: message.conversation ?? CHAT.id });
    await new Promise<void>((over, lost) => {
      this.#turn = { onMessage, over, lost };
    });
  }

  /** Ends the turn that `chat` started. */
  async endTurn(message: DaemonMessage) {
    await act(async () => {
      this.#turn?.onMessage(message);
      this.#turn?.over();
    });
  }

  stopsPlanCopy = true;
  isInstalled = true;
  outdated = false;
  notified: "on" | "off" | "refused" | "unsupported" = "off";
  notifications = {
    state: async () => this.notified,
    turnOn: async () => {
      this.notified = "on";
    },
    turnOff: async () => {
      this.notified = "off";
    },
  };
  async isOutdated() {
    return this.outdated;
  }

  /** Pairs the device again. */
  async pair(code: string) {
    if (code !== "ABCD-EFGH") throw new Failure("failed", "That isn’t the code.");
    this.running = true;
  }

  /** Why connecting doesn't work, if `running` is false. */
  why = new Failure("not_running", "fridayd isn't running");

  async subscribe(onEvent: (event: Event) => void, onLost: (failure: Failure) => void): Promise<void> {
    if (!this.running) throw this.why;
    this.sent.push({ type: "subscribe" });
    this.#onEvent = onEvent;
    this.#onLost = onLost;
  }

  /** Something happened in the daemon. */
  async event(...events: Event[]) {
    await act(async () => {
      for (const event of events) this.#onEvent?.(event);
    });
  }

  /** The connection is gone, and a turn that was being heard with it. */
  async lose(failure = new Failure("not_running", "fridayd stopped")) {
    await act(async () => {
      this.#turn?.lost(failure);
      this.#onLost?.(failure);
    });
  }

  // As the Rust side does: the keychain first, then the daemon hears that something changed.
  async saveKey(provider: string, key: string) {
    this.hosted.push(`save ${provider} (${key.length} characters)`);
    await this.request({ type: "reload_credentials" });
  }

  async removeKey(provider: string) {
    this.hosted.push(`remove ${provider}`);
    await this.request({ type: "reload_credentials" });
    return true;
  }

  async beginSignIn() {
    this.hosted.push("open Moodle");
  }

  async finishSignIn(pasted: string) {
    if (!pasted.startsWith("friday://")) throw new Failure("failed", "that isn't the link");
    this.hosted.push(`save the link (${pasted.length} characters)`);
  }

  async saveCalendarLink(link: string) {
    if (!link.endsWith(".ics")) throw new Failure("failed", "copy the one called ICS");
    this.hosted.push(`save the calendar link (${link.length} characters)`);
  }

  /** Accounts whose client is in the keychain. */
  clients: string[] = [];
  /** Finishes the sign-in that's waiting for the browser. */
  signedIn: ((problem?: string) => void) | null = null;

  async hasClient(account: string) {
    return this.clients.includes(account);
  }

  signIn(account: string, client: { id: string; secret: string | null } | null) {
    this.hosted.push(client ? `sign in to ${account} as ${client.id}` : `sign in to ${account}`);
    return new Promise<void>((resolve, reject) => {
      this.signedIn = (problem) => (problem ? reject(new Failure("failed", problem)) : resolve());
    });
  }

  async cancelSignIn() {
    this.hosted.push("cancel");
    this.signedIn?.("the sign-in was cancelled");
  }

  async savePassphrase(passphrase: string, again: string) {
    if (passphrase !== again) throw new Failure("failed", "the two aren't the same; type it again");
    this.hosted.push(`save a passphrase (${passphrase.length} characters)`);
    this.backups = { ...this.backups, has_passphrase: true };
    await this.request({ type: "reload_credentials" });
  }

  async cloudScript(password: string, again: string) {
    if (password !== again) throw new Failure("failed", "the two aren't the same; type it again");
    this.hosted.push(`make a script (${password.length} characters)`);
    return "-- the script";
  }

  async cloudPassphrase(passphrase?: string) {
    this.hosted.push(passphrase ? `copy's passphrase (${passphrase.length} characters)` : "forget it");
    this.opensCopy = passphrase === "otters";
  }

  async openBackup(file: string, passphrase: string) {
    if (passphrase !== "otters") throw new Failure("failed", "the passphrase doesn't open this backup");
    this.hosted.push(`open ${file}`);
    return { made_at: "2027-01-05T07:00:00Z", conversations: 3, tasks: 1, events: 0, has_settings: true };
  }

  async restoreBackup() {
    await this.request({ type: "apply_restore" });
    return "/scratch/before-restore-20270106T000000Z";
  }

  async closeBackup() {
    this.hosted.push("close the backup");
  }

  async startDaemon() {
    this.hosted.push("start");
    this.running = true;
  }

  async openLink(url: string) {
    this.hosted.push(`open ${url}`);
  }

  /** The messages of one kind that were sent. */
  all<T extends ClientMessage["type"]>(type: T) {
    return this.sent.filter(
      (message): message is Extract<ClientMessage, { type: T }> => message.type === type,
    );
  }
}

/** A phone: narrow, with fingers, and without what only the computer can do. */
export function startOnPhone(friday = new FakeFriday(), at = "/chats") {
  window.matchMedia = ((query: string) => ({
    matches: /max-width|coarse/.test(query),
    addEventListener() {},
    removeEventListener() {},
  })) as unknown as typeof window.matchMedia;
  return start(friday, at, friday);
}

/** With `phone`, it's the web app of a paired device instead of the app on the computer. */
export function start(friday = new FakeFriday(), at = "/chats", phone?: Phone) {
  window.location.hash = at;
  const user = userEvent.setup();
  const view = render(
    <QueryClientProvider client={createQueries()}>
      <FridayProvider transport={friday} host={phone ? undefined : friday} phone={phone}>
        <App />
      </FridayProvider>
    </QueryClientProvider>,
  );
  return { friday, user, view };
}
