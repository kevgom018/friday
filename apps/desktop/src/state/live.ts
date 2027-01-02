// Turns that are running right now, in any conversation and from any client, built from the
// daemon's events. A finished turn is read from the transcript instead.

import { useSyncExternalStore } from "react";
import type { Approval, Event, JsonValue } from "../protocol";

export type Part =
  | { kind: "text"; text: string; whole: boolean }
  | { kind: "tool"; name: string; input: JsonValue; ok?: boolean }
  | { kind: "stand_in"; model: string; insteadOf: string }
  | { kind: "approval"; approval: Approval; answer?: { approved?: boolean; by?: string } };

export type LiveTurn = { text: string; source: string; parts: Part[] };

export type LiveTurns = Readonly<Record<string, LiveTurn>>;

/** Adds to a turn. One already going when the app started has no question or client here; the
 * conversation's `active_turn` has them. */
function grow(turns: LiveTurns, conversation: string, change: (parts: Part[]) => Part[]): LiveTurns {
  const turn = turns[conversation] ?? { text: "", source: "", parts: [] };
  return { ...turns, [conversation]: { ...turn, parts: change(turn.parts) } };
}

/** Changes the last part that `matches`. */
function replaceLast(parts: Part[], matches: (part: Part) => boolean, change: (part: Part) => Part): Part[] {
  const index = parts.findLastIndex(matches);
  return index < 0 ? parts : parts.map((part, at) => (at === index ? change(part) : part));
}

/** What the running turns look like after an event. A pure function: same input, same output. */
export function reduce(turns: LiveTurns, event: Event): LiveTurns {
  switch (event.kind) {
    case "turn_started":
      return { ...turns, [event.conversation]: { text: event.text, source: event.source, parts: [] } };
    case "text_delta":
      return grow(turns, event.conversation, (parts) => {
        const last = parts.at(-1);
        return last?.kind === "text" && !last.whole
          ? [...parts.slice(0, -1), { ...last, text: last.text + event.text }]
          : [...parts, { kind: "text", text: event.text, whole: false }];
      });
    case "text":
      // The whole text of what the deltas were building, or of a reply that wasn't streamed.
      return grow(turns, event.conversation, (parts) => {
        const last = parts.at(-1);
        const before = last?.kind === "text" && !last.whole ? parts.slice(0, -1) : parts;
        return [...before, { kind: "text", text: event.text, whole: true }];
      });
    case "stand_in":
      return grow(turns, event.conversation, (parts) => [
        ...parts,
        { kind: "stand_in", model: event.model, insteadOf: event.instead_of },
      ]);
    case "tool_started":
      return grow(turns, event.conversation, (parts) => [
        ...parts,
        { kind: "tool", name: event.name, input: event.input },
      ]);
    case "tool_finished":
      return grow(turns, event.conversation, (parts) =>
        replaceLast(
          parts,
          (part) => part.kind === "tool" && part.name === event.name && part.ok === undefined,
          (part) => ({ ...part, ok: event.ok }) as Part,
        ),
      );
    case "confirm_requested":
      return grow(turns, event.approval.conversation, (parts) => [
        ...parts,
        { kind: "approval", approval: event.approval },
      ]);
    case "approval_resolved":
      return grow(turns, event.conversation, (parts) =>
        replaceLast(
          parts,
          (part) => part.kind === "approval" && part.approval.id === event.approval,
          (part) => ({ ...part, answer: { approved: event.approved, by: event.by } }) as Part,
        ),
      );
    default:
      return turns;
  }
}

/** Holds the running turns and tells React when they change. */
export class LiveStore {
  #turns: LiveTurns = {};
  #listeners = new Set<() => void>();

  readonly get = () => this.#turns;

  readonly listen = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  #set(turns: LiveTurns) {
    if (turns === this.#turns) return;
    this.#turns = turns;
    for (const listener of this.#listeners) listener();
  }

  apply(event: Event) {
    this.#set(reduce(this.#turns, event));
  }

  /** Drops a turn, but not a newer one that has taken its place. */
  drop(conversation: string, turn: LiveTurn | undefined) {
    if (!turn || this.#turns[conversation] !== turn) return;
    const { [conversation]: _, ...rest } = this.#turns;
    this.#set(rest);
  }

  clear() {
    this.#set({});
  }
}

export function useLiveTurns(store: LiveStore): LiveTurns {
  return useSyncExternalStore(store.listen, store.get);
}
