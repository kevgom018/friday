// Every tool call Friday made, newest first. What the user does by hand isn't in it.

import { useInfiniteQuery } from "@tanstack/react-query";
import { useState } from "react";
import { titleOf, words } from "../format";
import type { AuditEntry, AuditOutcome } from "../protocol";
import { ask, useFriday, useRead } from "../state/friday";
import { ToolInput } from "../ui/Details";
import { Action, Badge, Choice, Empty, Problem, ScreenHeader } from "../ui/parts";

const PAGE = 50;
const ANY = "any";

const OUTCOMES = [
  { id: ANY, label: "Any outcome" },
  { id: "ok", label: "Done" },
  { id: "error", label: "Failed" },
  { id: "declined", label: "Declined" },
  { id: "unknown_tool", label: "Unknown tool" },
] as const satisfies { id: AuditOutcome | typeof ANY; label: string }[];

const TONES = { ok: "ok", error: "bad", declined: "warn", unknown_tool: "bad" } as const;

export function Audit() {
  const { transport } = useFriday();
  const [outcome, setOutcome] = useState<AuditOutcome | typeof ANY>(ANY);
  const [conversation, setConversation] = useState(ANY);
  const chats = useRead({ type: "list_conversations", limit: 50, include_archived: true }, "conversations");
  const filters = {
    limit: PAGE,
    outcome: outcome === ANY ? undefined : outcome,
    conversation: conversation === ANY ? undefined : conversation,
  };
  const { data, error, hasNextPage, fetchNextPage, isFetchingNextPage } = useInfiniteQuery({
    queryKey: ["list_audit", filters],
    queryFn: ({ pageParam }) =>
      ask(transport, { type: "list_audit", ...filters, before: pageParam }, "audit"),
    initialPageParam: undefined as number | undefined,
    getNextPageParam: (page) => (page.items.length < PAGE ? undefined : page.items.at(-1)?.id),
  });
  const entries = data?.pages.flatMap((page) => page.items) ?? [];
  const titles = new Map(chats.data?.items.map((chat) => [chat.id, titleOf(chat)]));
  const options = [
    { id: ANY, label: "Any conversation" },
    ...[...titles].map(([id, label]) => ({ id, label })),
  ];
  // Chosen from an entry that's older than the conversations listed here.
  if (conversation !== ANY && !titles.has(conversation)) {
    options.push({ id: conversation, label: conversation.slice(0, 8) });
  }
  const isFiltered = outcome !== ANY || conversation !== ANY;
  return (
    <section className="screen" aria-label="Audit">
      <ScreenHeader title="Audit">
        <Choice hideLabel label="Outcome" value={outcome} options={OUTCOMES} onChange={setOutcome} />
        <Choice
          hideLabel
          label="Conversation"
          value={conversation}
          options={options}
          onChange={setConversation}
        />
      </ScreenHeader>
      <div className="screen-body">
        <Problem>{error?.message}</Problem>
        {data && entries.length === 0 && (
          <Empty title={isFiltered ? "Nothing matches these filters" : "Nothing yet"}>
            Every tool Friday uses is written down here, with what it was asked to do and how it went. What
            you do by hand isn’t.
          </Empty>
        )}
        <ul className="audit">
          {entries.map((entry) => (
            <Entry
              key={entry.id}
              entry={entry}
              title={entry.conversation ? titles.get(entry.conversation) : undefined}
              onFilter={setConversation}
            />
          ))}
        </ul>
        {hasNextPage && (
          <Action isDisabled={isFetchingNextPage} onPress={() => fetchNextPage()}>
            Show older
          </Action>
        )}
      </div>
    </section>
  );
}

/** Friday's own programs by what the user calls them, and a device by its name. */
const CLIENTS: Record<string, string> = { app: "the app", cli: "the terminal" };
const client = (name: string) => CLIENTS[name] ?? name;

/** "Asked from the app, approved from iPhone". */
function who({ source, answered_by, outcome }: AuditEntry): string {
  const answered =
    answered_by && `${outcome === "declined" ? "declined" : "approved"} from ${client(answered_by)}`;
  const said = [source && `asked from ${client(source)}`, answered].filter(Boolean).join(", ");
  return said.charAt(0).toUpperCase() + said.slice(1);
}

function Entry({
  entry,
  title,
  onFilter,
}: {
  entry: AuditEntry;
  title?: string;
  onFilter: (conversation: string) => void;
}) {
  const { conversation } = entry;
  const outcome = OUTCOMES.find(({ id }) => id === entry.outcome)?.label ?? entry.outcome;
  const at = new Date(entry.at).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
  return (
    <li>
      <details>
        <summary>
          <time className="mono hint" dateTime={entry.at}>
            {at}
          </time>
          <span className="audit-tool">{words(entry.tool)}</span>
          <Badge tone={TONES[entry.outcome]}>{outcome.toLowerCase()}</Badge>
          <span className="mono hint">#{entry.id}</span>
        </summary>
        <ToolInput input={entry.input} />
        {entry.detail && <pre className="mono">{entry.detail}</pre>}
        {(entry.source || entry.answered_by) && <p className="hint">{who(entry)}</p>}
        {conversation && (
          <p className="audit-links">
            <a href={`#/chats/${conversation}`}>{title ?? "Open the conversation"}</a>
            <Action tone="quiet" onPress={() => onFilter(conversation)}>
              Only this conversation
            </Action>
          </p>
        )}
      </details>
    </li>
  );
}
