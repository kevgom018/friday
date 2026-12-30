// Every conversation, from every client, next to the open one.

import { useEffect, useState } from "react";
import { Input, SearchField } from "react-aria-components";
import { ago, titleOf } from "../format";
import type { ConversationSummary } from "../protocol";
import { useFriday, useRead } from "../state/friday";
import { useLiveTurns } from "../state/live";
import { go } from "../state/route";
import { Icon } from "../ui/icons";
import { Badge, Problem, ScreenHeader, Toggle } from "../ui/parts";
import { Conversation, NewChat } from "./Conversation";

/** The value, once it has stopped changing: no search per keystroke. */
function useSettled(value: string, ms = 150): string {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), ms);
    return () => clearTimeout(timer);
  }, [value, ms]);
  return settled;
}

const PAGE = 50;

export function Chats({ id }: { id?: string }) {
  const [typed, setTyped] = useState("");
  const [archived, setArchived] = useState(false);
  const [limit, setLimit] = useState(PAGE);
  const search = useSettled(typed.trim());
  const { data, error } = useRead(
    { type: "list_conversations", limit, search: search || undefined, include_archived: archived },
    "conversations",
  );
  return (
    <div className="chats">
      <aside className="chat-list" aria-label="Conversations">
        <ScreenHeader title="Chats">
          <button type="button" className="action primary" onClick={() => go("chats")}>
            <Icon name="plus" />
            New chat
          </button>
        </ScreenHeader>
        <SearchField className="search" aria-label="Search conversations" value={typed} onChange={setTyped}>
          <Icon name="search" />
          <Input placeholder="Search" />
        </SearchField>
        <Problem>{error?.message}</Problem>
        <nav aria-label="All conversations">
          <ul>
            {data?.items.map((conversation) => (
              <li key={conversation.id}>
                <Row conversation={conversation} isOpen={conversation.id === id} />
              </li>
            ))}
          </ul>
          {data?.items.length === 0 && (
            <p className="hint padded">
              {search ? `Nothing matches “${search}”.` : "Your conversations will be listed here."}
            </p>
          )}
          {data && data.items.length >= limit && (
            <button type="button" className="action quiet" onClick={() => setLimit(limit + PAGE)}>
              Show more
            </button>
          )}
        </nav>
        <div className="list-footer">
          <Toggle isSelected={archived} onChange={setArchived}>
            Show archived
          </Toggle>
        </div>
      </aside>
      {id ? <Conversation key={id} id={id} /> : <NewChat />}
    </div>
  );
}

function Row({ conversation, isOpen }: { conversation: ConversationSummary; isOpen: boolean }) {
  const { live } = useFriday();
  const turn = useLiveTurns(live)[conversation.id];
  return (
    <a href={`#/chats/${conversation.id}`} className="chat-row" aria-current={isOpen ? "page" : undefined}>
      <span className="chat-title">{titleOf(conversation, turn?.text)}</span>
      <span className="chat-meta mono">
        {turn && <Badge tone="live">working</Badge>}
        {conversation.archived && <Badge tone="idle">archived</Badge>}
        {ago(conversation.updated_at)} · {conversation.source}
      </span>
    </a>
  );
}
