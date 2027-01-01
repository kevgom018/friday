// The app's connection to Friday, shared by every screen.

import { type QueryClient, useQuery, useQueryClient } from "@tanstack/react-query";
import { createContext, type ReactNode, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { DaemonMessage, Event } from "../protocol";
import { Failure, type Host, type Phone, type Request, type Transport, toFailure } from "../transport";
import { LiveStore } from "./live";
import { go, parse } from "./route";

export type Connection =
  | { state: "connecting" }
  | { state: "connected" }
  /** A phone loses it every time it's locked, so what's on the screen stays while it comes back. */
  | { state: "reconnecting" }
  | { state: "lost"; failure: Failure };

/** How a turn ended badly, shown until the next one there. */
export type Notice = { tone: "info" | "error"; message: string };

/** Where the draft of a chat that doesn't exist yet is kept. Also its address on a phone, where the
 * list has a screen of its own. */
export const NEW_CHAT = "new";

/** How this client signs its turns and approvals. */
export const SOURCE = "app";

/** What took the place of Friday's records. */
export interface Restored {
  from: "backup" | "cloud";
  folder: string;
  /** The file with what this computer had never sent to the cloud copy. */
  unsent?: string;
}

type Friday = {
  transport: Transport;
  /** Only on the computer that Friday runs on. */
  host: Host | undefined;
  /** Only on a paired device. */
  phone: Phone | undefined;
  live: LiveStore;
  connection: Connection;
  /** Tries to connect now instead of in a moment. */
  retry(): void;
  /** Opens a page in the browser. */
  openLink(url: string): Promise<void>;
  /** By conversation. */
  notices: Readonly<Record<string, Notice>>;
  /** What's typed but not sent, by conversation. */
  drafts: Readonly<Record<string, string>>;
  setDraft(conversation: string, text: string): void;
  /** Where what was there before went, until the user has read it. */
  restored: Restored | undefined;
  setRestored(restored: Restored | undefined): void;
  /** Runs a turn. `opened` gets the conversation as soon as it's known. */
  say(text: string, conversation?: string, opened?: (conversation: string) => void): Promise<void>;
};

const Context = createContext<Friday | null>(null);

export function useFriday(): Friday {
  const friday = useContext(Context);
  if (!friday) throw new Error("useFriday needs a FridayProvider above it");
  return friday;
}

type Reply<T extends DaemonMessage["type"]> = Extract<DaemonMessage, { type: T }>;

/** Sends a request and checks that the reply is of the kind it should be. */
export async function ask<T extends DaemonMessage["type"]>(
  transport: Transport,
  message: Request,
  expected: T,
): Promise<Reply<T>> {
  const reply = await transport.request(message);
  if (reply.type !== expected) throw new Failure("failed", `unexpected reply: ${reply.type}`);
  return reply as Reply<T>;
}

type ReadOptions = {
  /** Also asks when the screen opens or the user comes back to the window. Friday takes it as a sign to
   * look for changes made elsewhere, which then arrive as events. */
  onReturn?: boolean;
};

/** Reads something from Friday and keeps it fresh: events make it load again (`refresh`). */
export function useRead<T extends DaemonMessage["type"]>(
  message: Request,
  expected: T,
  { onReturn = false }: ReadOptions = {},
) {
  const { transport } = useFriday();
  const { type, ...rest } = message;
  const read = useQuery({
    refetchOnMount: onReturn ? "always" : true,
    queryKey: [type, rest],
    queryFn: () => ask(transport, message, expected),
    // Keeps showing the old list while a new search or week loads.
    placeholderData: type === "get_conversation" ? undefined : (previous) => previous,
  });
  const { refetch } = read;
  useEffect(() => {
    if (!onReturn) return;
    const again = () => void refetch();
    window.addEventListener("focus", again);
    return () => window.removeEventListener("focus", again);
  }, [onReturn, refetch]);
  return read;
}

/** Sends a change, and remembers whether it's under way and what went wrong. */
export function useChange() {
  const { transport } = useFriday();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  /** Runs `work`; returns whether it succeeded. */
  const run = async (work: () => Promise<unknown>): Promise<boolean> => {
    setBusy(true);
    setError(undefined);
    try {
      await work();
      return true;
    } catch (thrown) {
      setError(toFailure(thrown).message);
      return false;
    } finally {
      setBusy(false);
    }
  };
  return { busy, error, run, send: (message: Request) => run(() => transport.request(message)) };
}

const conversationKey = (conversation: string) => ["get_conversation", { conversation }];

/** Loads again what an event made out of date. */
function refresh(queries: QueryClient, live: LiveStore, event: Event) {
  const stale = (...types: Request["type"][]) => {
    for (const type of types) void queries.invalidateQueries({ queryKey: [type] });
  };
  switch (event.kind) {
    case "confirm_requested":
    case "approval_resolved":
      return stale("list_approvals");
    case "tool_finished":
      return stale("list_audit");
    case "turn_finished":
      // Another model may have taken over during it.
      return stale("list_conversations", "list_audit", "list_approvals", "status");
    case "conversation_updated":
      // While a turn is shown live, its transcript waits for `turn_finished`, or the turn
      // would be on screen twice. A new title doesn't have to wait.
      if (live.get()[event.conversation.id]) {
        queries.setQueryData<Reply<"conversation">>(
          conversationKey(event.conversation.id),
          (shown) => shown && { ...shown, summary: event.conversation },
        );
      } else {
        void queries.invalidateQueries({ queryKey: conversationKey(event.conversation.id) });
      }
      return stale("list_conversations");
    case "conversation_deleted":
      // If it's the open one, there's nothing left to show.
      if (parse(window.location.hash).id === event.conversation) go("chats");
      return stale("list_conversations", "list_audit");
    case "work_updated":
    case "work_imported":
      return stale("list_work", "get_plan");
    case "plan_updated":
      return stale("get_plan", "list_leftovers", "status", "list_audit");
    case "schedule_updated":
      return stale("list_schedule");
    case "settings_updated":
      return stale("get_settings", "get_backups", "status", "list_integrations");
    case "backups_updated":
      return stale("get_backups", "status");
    case "cloud_updated":
      return stale("get_cloud", "status");
    case "devices_updated":
      return stale("list_devices", "status");
    case "integration_updated":
      return stale("list_integrations");
    case "stand_in":
    case "status_updated":
      return stale("status");
    case "lagged":
      void queries.invalidateQueries();
  }
}

const RETRY_MS = 1500;

type ProviderProps = { transport: Transport; host?: Host; phone?: Phone; children: ReactNode };

/** `record` with `key` set, or without it when there's no value. */
function put<T>(record: Record<string, T>, key: string, value: T | undefined): Record<string, T> {
  const { [key]: _, ...rest } = record;
  return value === undefined ? rest : { ...rest, [key]: value };
}

export function FridayProvider({ transport, host, phone, children }: ProviderProps) {
  const queries = useQueryClient();
  const [live] = useState(() => new LiveStore());
  const [connection, setConnection] = useState<Connection>({ state: "connecting" });
  const [notices, setNotices] = useState<Record<string, Notice>>({});
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [restored, setRestored] = useState<Restored>();
  /** Messages that may have arrived or not, because the connection was lost. The same text sent again
   * from the same place gets the same key, so that Friday doesn't answer it twice. */
  const unanswered = useRef<Record<string, { text: string; key: string }>>({});
  const retry = useRef(() => {});
  /** Turns whose connection was lost, to look up once there's another. */
  const reconnected = useRef<(() => void)[]>([]);
  const connections = useRef(0);

  // Stay subscribed for as long as the app is open.
  useEffect(() => {
    let closed = false;
    let isConnecting = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const notice = (conversation: string, notice?: Notice) =>
      setNotices((notices) => put(notices, conversation, notice));

    const finish = async ({ conversation, error, stopped }: Extract<Event, { kind: "turn_finished" }>) => {
      const turn = live.get()[conversation];
      if (stopped) {
        // Stopping takes the turn out of the conversation, but can't take back what was done.
        const did = turn?.parts.some((part) => part.kind === "tool" && part.ok);
        const kept = did ? " What Friday had already done stays done; Audit lists it." : "";
        notice(conversation, {
          tone: "info",
          message: `Stopped. The conversation is as it was before this message.${kept}`,
        });
      } else if (error) {
        notice(conversation, { tone: "error", message: error });
      }
      // The transcript takes over from the live turn, without a gap in between.
      await queries.invalidateQueries({ queryKey: conversationKey(conversation) });
      live.drop(conversation, turn);
    };

    const lost = (failure: Failure) => {
      if (closed) return;
      live.clear();
      setConnection({ state: "lost", failure });
      // Without a new pairing, asking again changes nothing.
      if (failure.kind !== "not_paired") timer = setTimeout(connect, RETRY_MS);
    };
    /** After a working connection. The first try to get it back comes at once. */
    const dropped = (failure: Failure) => {
      if (closed) return;
      if (failure.kind !== "unreachable") return lost(failure);
      setConnection({ state: "reconnecting" });
      void connect();
    };

    const onEvent = (event: Event) => {
      if (closed) return;
      if (event.kind === "turn_started") notice(event.conversation);
      if (event.kind === "conversation_deleted") {
        notice(event.conversation);
        setDrafts((drafts) => put(drafts, event.conversation, undefined));
      }
      // Events were missed, so what the live turns show may be wrong.
      if (event.kind === "lagged") live.clear();
      live.apply(event);
      if (event.kind === "turn_finished") void finish(event);
      refresh(queries, live, event);
    };

    async function connect() {
      if (closed || isConnecting) return;
      clearTimeout(timer);
      timer = undefined;
      isConnecting = true;
      try {
        await transport.subscribe(onEvent, dropped);
        if (closed) return;
        // What the live turns show misses what happened meanwhile.
        live.clear();
        setConnection({ state: "connected" });
        // Anything may have happened while there was no connection.
        void queries.invalidateQueries();
        connections.current += 1;
        for (const go of reconnected.current.splice(0)) go();
      } catch (thrown) {
        lost(toFailure(thrown));
      } finally {
        isConnecting = false;
      }
    }

    // Coming back to it is the best moment to try again.
    const onVisible = () => {
      if (document.visibilityState === "visible" && timer !== undefined) void connect();
    };
    document.addEventListener("visibilitychange", onVisible);
    retry.current = () => void connect();
    void connect();
    return () => {
      closed = true;
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [transport, queries, live]);

  const friday = useMemo<Friday>(() => {
    const setDraft = (conversation: string, text: string) =>
      setDrafts((drafts) => put(drafts, conversation, text || undefined));

    /** The question that a failed turn left without an answer. Shows what's new, too. */
    const unfinished = async (conversation: string) => {
      try {
        const now = await ask(transport, { type: "get_conversation", conversation }, "conversation");
        queries.setQueryData(conversationKey(conversation), now);
        return now.unfinished;
      } catch {
        return undefined; // no connection, so nothing is known to be saved
      }
    };

    /** After a connection was lost during a turn that had begun: whether Friday has the question. She
     * goes on without the client, so it's only gone if she stopped too. */
    const hasArrived = async (conversation: string, text: string, connection: number) => {
      if (connections.current === connection) {
        await new Promise<void>((resolve) => reconnected.current.push(resolve));
      }
      try {
        const now = await ask(transport, { type: "get_conversation", conversation }, "conversation");
        const said = now.transcript.findLast((item) => item.kind === "user")?.text;
        return Boolean(now.active_turn) || said?.trim() === text.trim();
      } catch {
        return true; // it did begin, and asking twice would be worse
      }
    };

    const openLink: Friday["openLink"] = async (url) => {
      if (host) return host.openLink(url);
      window.open(url, "_blank", "noreferrer");
    };

    const say: Friday["say"] = async (text, conversation, opened) => {
      const from = conversation ?? NEW_CHAT;
      const unsure = unanswered.current[from];
      const key = unsure?.text === text ? unsure.key : crypto.randomUUID();
      const connection = connections.current;
      let id = conversation;
      let heard = false;
      let failure: string | undefined;
      let stopped = false;
      try {
        await transport.chat({ type: "chat", conversation, text, source: SOURCE, key }, (message) => {
          heard = true;
          if (message.type === "turn_started") {
            id = message.conversation;
            // Show it at once: the event waits until the model provider has loaded.
            if (!live.get()[id]) live.apply({ kind: "turn_started", conversation: id, text, source: SOURCE });
            opened?.(id);
          }
          if (message.type === "already_started") {
            // It did arrive the first time. What came of it is in the conversation, or arrives as events.
            id = message.conversation;
            void queries.invalidateQueries({ queryKey: conversationKey(id) });
            opened?.(id);
          }
          if (message.type === "error") failure = message.message;
          if (message.type === "cancelled") stopped = true;
        });
      } catch (thrown) {
        const why = toFailure(thrown);
        failure = why.message;
        if (why.kind === "unreachable" && heard && id && (await hasArrived(id, text, connection))) {
          failure = undefined;
        }
      }
      unanswered.current = put(unanswered.current, from, heard ? undefined : { text, key });
      if (failure === undefined && !stopped) return;
      const place = id ?? NEW_CHAT;
      // Unless the question is in the transcript, to carry on with, it goes back where the user
      // wrote it.
      if (!id || (await unfinished(id)) !== text.trim()) {
        setDrafts((drafts) => (drafts[place] ? drafts : put(drafts, place, text)));
      }
      if (failure !== undefined) {
        const message = failure;
        setNotices((notices) => put(notices, place, { tone: "error", message }));
        // A turn that never began has no event that ends it.
        if (id) live.drop(id, live.get()[id]);
      }
    };
    return {
      transport,
      host,
      phone,
      live,
      connection,
      retry: () => retry.current(),
      openLink,
      notices,
      drafts,
      setDraft,
      restored,
      setRestored,
      say,
    };
  }, [transport, queries, host, phone, live, connection, notices, drafts, restored]);

  return <Context value={friday}>{children}</Context>;
}
