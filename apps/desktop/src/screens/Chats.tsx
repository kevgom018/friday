// Every conversation, from every client, next to the open one.

import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { Input, Menu, MenuItem, Popover, SearchField } from "react-aria-components";
import { ago, titleOf } from "../format";
import type { ConversationSummary } from "../protocol";
import { useChange, useFriday, useRead } from "../state/friday";
import { useLiveTurns } from "../state/live";
import { go } from "../state/route";
import { Icon } from "../ui/icons";
import { Action, Badge, Problem, ScreenHeader, Sheet, Toggle } from "../ui/parts";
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

/** A click opens the chat; a right-click offers what else can be done with it. */
function Row({ conversation, isOpen }: { conversation: ConversationSummary; isOpen: boolean }) {
  const { live } = useFriday();
  const turn = useLiveTurns(live)[conversation.id];
  const { error, send } = useChange();
  const [menuAt, setMenuAt] = useState<{ x: number; y: number; byKeyboard?: boolean }>();
  const [doing, setDoing] = useState<"renaming" | "deleting">();
  const link = useRef<HTMLAnchorElement>(null);
  const corner = useRef<HTMLSpanElement>(null);
  const title = titleOf(conversation, turn?.text);
  if (doing === "renaming") {
    return (
      <RowTitle
        conversation={conversation}
        onClose={(byKeyboard) => {
          setDoing(undefined);
          // The text box is gone, so the keyboard goes back to the row it was in.
          if (byKeyboard) requestAnimationFrame(() => link.current?.focus());
        }}
      />
    );
  }
  return (
    <>
      <a
        ref={link}
        href={`#/chats/${conversation.id}`}
        className={menuAt ? "chat-row chosen" : "chat-row"}
        aria-current={isOpen ? "page" : undefined}
        onContextMenu={(event) => {
          event.preventDefault();
          setMenuAt({ x: event.clientX, y: event.clientY });
        }}
        onKeyDown={(event) => {
          // The usual keys for this menu. macOS doesn't turn them into a right-click.
          if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
          event.preventDefault();
          const { left, bottom } = event.currentTarget.getBoundingClientRect();
          setMenuAt({ x: left + 12, y: bottom, byKeyboard: true });
        }}
      >
        <span className="chat-title">{title}</span>
        <span className="chat-meta mono">
          {turn && <Badge tone="live">working</Badge>}
          {conversation.archived && <Badge tone="idle">archived</Badge>}
          {ago(conversation.updated_at)}
        </span>
      </a>
      <Problem>{error}</Problem>
      {menuAt && (
        <>
          {/* A menu opens next to an element, so this one goes where the mouse is. */}
          <span ref={corner} className="menu-corner" style={{ left: menuAt.x, top: menuAt.y }} />
          <Popover
            className="popover small"
            triggerRef={corner}
            placement="bottom start"
            offset={2}
            isOpen
            onOpenChange={() => setMenuAt(undefined)}
          >
            <Menu
              className="menu"
              aria-label={title}
              autoFocus={menuAt.byKeyboard ? "first" : true}
              onClose={() => setMenuAt(undefined)}
            >
              <MenuItem className="menu-item" onAction={() => setDoing("renaming")}>
                Rename
              </MenuItem>
              <MenuItem
                className="menu-item"
                onAction={() =>
                  void send({
                    type: "archive_conversation",
                    conversation: conversation.id,
                    archived: !conversation.archived,
                  })
                }
              >
                {conversation.archived ? "Unarchive" : "Archive"}
              </MenuItem>
              <MenuItem className="menu-item danger" onAction={() => setDoing("deleting")}>
                Delete…
              </MenuItem>
            </Menu>
          </Popover>
        </>
      )}
      {doing === "deleting" && (
        <Delete id={conversation.id} title={title} onClose={() => setDoing(undefined)} />
      )}
    </>
  );
}

function Delete({ id, title, onClose }: { id: string; title: string; onClose: () => void }) {
  const { busy, error, send } = useChange();
  return (
    <Sheet title="Delete this chat?" onClose={onClose}>
      <p>
        <strong>{title}</strong> and everything said in it will be gone for good. What Friday did in it stays:
        tasks, events and notes, and the audit log.
      </p>
      <Problem>{error}</Problem>
      <footer>
        <Action onPress={onClose} autoFocus>
          Cancel
        </Action>
        <Action
          tone="danger"
          isDisabled={busy}
          onPress={async () => {
            if (await send({ type: "delete_conversation", conversation: id })) onClose();
          }}
        >
          Delete
        </Action>
      </footer>
    </Sheet>
  );
}

type RowTitleProps = { conversation: ConversationSummary; onClose: (byKeyboard: boolean) => void };

/** The title as a text box, in its place in the list. Enter or a click elsewhere saves. */
function RowTitle({ conversation, onClose }: RowTitleProps) {
  const queries = useQueryClient();
  const { busy, error, send } = useChange();
  const before = conversation.title ?? "";
  const [text, setText] = useState(before);
  const input = useRef<HTMLInputElement>(null);

  // Not `autoFocus`: nothing behind the menu can have the focus until the menu is gone, and
  // then it gives the focus back to whatever had it. A frame later, it's this one's turn.
  useEffect(() => {
    const frame = requestAnimationFrame(() => input.current?.focus());
    return () => cancelAnimationFrame(frame);
  }, []);

  const save = async (byKeyboard: boolean) => {
    if (busy) return;
    const title = text.trim();
    if (!title || title === before) return onClose(byKeyboard);
    if (!(await send({ type: "rename_conversation", conversation: conversation.id, title }))) return;
    // Otherwise the old title would show again for a moment.
    await queries.invalidateQueries({ queryKey: ["list_conversations"] });
    onClose(byKeyboard);
  };

  return (
    <form
      className="chat-row renaming"
      onSubmit={(event) => {
        event.preventDefault();
        void save(true);
      }}
    >
      <input
        ref={input}
        aria-label="Title"
        autoComplete="off"
        value={text}
        onChange={(event) => setText(event.target.value)}
        onFocus={(event) => event.target.select()}
        // A refused title has been explained by now, so leaving gives up on it.
        onBlur={() => (error ? onClose(false) : void save(false))}
        onKeyDown={(event) => event.key === "Escape" && !event.nativeEvent.isComposing && onClose(true)}
      />
      <Problem>{error}</Problem>
    </form>
  );
}
