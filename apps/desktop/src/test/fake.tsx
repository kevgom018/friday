// A stand-in for fridayd: answers with fixed records, and remembers what it was asked. The
// types come from the Rust side, so it can't drift from the real protocol unnoticed.

import { QueryClientProvider } from "@tanstack/react-query";
import { act, render } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { App } from "../App";
import type {
  Approval,
  AuditEntry,
  CalendarEvent,
  ClientMessage,
  ConversationSummary,
  DaemonMessage,
  Event,
  Goal,
  Routine,
  Settings,
  Task,
  TranscriptItem,
} from "../protocol";
import { FridayProvider } from "../state/friday";
import { createQueries } from "../state/queries";
import { type Chat, Failure, type Host, type Request, type Transport } from "../transport";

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

export class FakeFriday implements Transport, Host {
  sent: ClientMessage[] = [];
  /** What the host was asked. Keys are only counted, as nothing should keep one. */
  hosted: string[] = [];
  running = true;
  chats = [CHAT];
  transcript: TranscriptItem[] = [
    { kind: "user", seq: 1, at: AT, text: "When is the exam?" },
    { kind: "assistant", seq: 2, at: AT, text: "On **Friday**." },
  ];
  approvals: Approval[] = [];
  goals = [GOAL];
  tasks = [TASK];
  events: CalendarEvent[] = [];
  routines: Routine[] = [];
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
  settings: Settings = {
    location: "/scratch/friday.toml",
    exists: true,
    default_provider: "gemini",
    providers: [
      { name: "gemini", model: "gemini-x" },
      { name: "ollama", model: "qwen3:8b" },
    ],
    assistant_name: "Friday",
    user_name: null,
    persona: null,
  };
  status: Extract<DaemonMessage, { type: "status" }> = {
    type: "status",
    state: "ready",
    provider: "gemini",
    model: "gemini-x",
    key: "keychain",
    version: "0.1.0",
    protocol: 3,
  };
  /** Requests of these kinds are refused with a message. */
  refuses: Partial<Record<Request["type"], string>> = {};

  #onEvent: ((event: Event | null) => void) | undefined;
  #turn: { onMessage: (message: DaemonMessage) => void; over: () => void } | undefined;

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
        return { type: "conversation", summary: this.chats[0] ?? CHAT, transcript: this.transcript };
      case "list_approvals":
        return { type: "approvals", items: this.approvals };
      case "list_work":
        return { type: "work", goals: this.goals, tasks: this.tasks };
      case "save_goal":
        return { type: "goal", goal: GOAL };
      case "save_task":
        return { type: "task", task: TASK };
      case "list_schedule":
        return { type: "schedule", events: this.events, routines: this.routines };
      case "list_audit":
        return { type: "audit", items: this.audit };
      case "get_settings":
      case "update_settings":
      case "init_config":
        return { type: "settings", settings: this.settings };
      case "cancel_turn":
      case "rename_conversation":
      case "archive_conversation":
      case "delete_conversation":
      case "answer_approval":
      case "reload_credentials":
        return { type: "ok" };
    }
  }

  async chat(message: Chat, onMessage: (message: DaemonMessage) => void): Promise<void> {
    this.sent.push(message);
    onMessage({ type: "turn_started", conversation: message.conversation ?? CHAT.id });
    await new Promise<void>((over) => {
      this.#turn = { onMessage, over };
    });
  }

  /** Ends the turn that `chat` started. */
  async endTurn(message: DaemonMessage) {
    await act(async () => {
      this.#turn?.onMessage(message);
      this.#turn?.over();
    });
  }

  async subscribe(onEvent: (event: Event | null) => void): Promise<void> {
    if (!this.running) throw new Failure("not_running", "fridayd isn't running");
    this.sent.push({ type: "subscribe" });
    this.#onEvent = onEvent;
  }

  /** Something happened in the daemon. `null`: it's gone. */
  async event(...events: (Event | null)[]) {
    await act(async () => {
      for (const event of events) this.#onEvent?.(event);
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

export function start(friday = new FakeFriday(), at = "/chats") {
  window.location.hash = at;
  const user = userEvent.setup();
  const view = render(
    <QueryClientProvider client={createQueries()}>
      <FridayProvider transport={friday} host={friday}>
        <App />
      </FridayProvider>
    </QueryClientProvider>,
  );
  return { friday, user, view };
}
