import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Button, Menu, MenuItem, MenuTrigger, Popover, TextArea, TextField } from "react-aria-components";
import { titleOf, words } from "../format";
import type { JsonValue, TranscriptItem } from "../protocol";
import { NEW_CHAT, useChange, useFriday, useRead } from "../state/friday";
import { type LiveTurn, type Part, useLiveTurns } from "../state/live";
import { go } from "../state/route";
import { useIsNarrow, useIsTouch } from "../state/screen";
import { ApprovalCard } from "../ui/ApprovalCard";
import { ToolInput } from "../ui/Details";
import { Icon } from "../ui/icons";
import { Markdown } from "../ui/Markdown";
import { Action, Badge, Field, IconAction, Problem, ScreenHeader, Sheet } from "../ui/parts";

/** Back to the list, where that's a screen of its own. */
function useBack() {
  return useIsNarrow() ? { label: "Back to the chats", onPress: () => go("chats") } : undefined;
}

export function NewChat() {
  const { say } = useFriday();
  return (
    <section className="conversation" aria-label="New chat">
      <ScreenHeader title="New chat" back={useBack()} />
      <div className="welcome">
        <h2>What’s on your mind?</h2>
        <p>
          Ask about your day, plan something, or add tasks and events by saying so. Friday asks before doing
          anything outside its own records.
        </p>
      </div>
      <Composer place={NEW_CHAT} onSend={(text) => say(text, undefined, (id) => go("chats", id))} />
    </section>
  );
}

export function Conversation({ id }: { id: string }) {
  const { live, say, notices } = useFriday();
  const { data, error } = useRead({ type: "get_conversation", conversation: id }, "conversation");
  const { send, error: changeError } = useChange();
  const [doing, setDoing] = useState<"renaming" | "deleting">();
  const back = useBack();
  const running = useLiveTurns(live)[id];
  const active = data?.active_turn;
  // Opened halfway through a turn, the daemon knows its question and the events don't.
  const turn: LiveTurn | undefined =
    active && !running?.source ? { ...active, parts: running?.parts ?? [] } : running;
  const notice = notices[id];
  const unfinished = data?.unfinished;
  const bottom = useFollow();

  if (error && !data) {
    return (
      <section className="conversation">
        <ScreenHeader title="Chats" back={back} />
        <Problem>{error.message}</Problem>
      </section>
    );
  }
  const summary = data?.summary;
  const title = summary ? titleOf(summary, turn?.text) : "";
  const rename = () => setDoing("renaming");
  const archive = () =>
    void send({ type: "archive_conversation", conversation: id, archived: !summary?.archived });
  const archiveLabel = summary?.archived ? "Unarchive" : "Archive";
  return (
    <section className="conversation" aria-label={title || "Conversation"}>
      <ScreenHeader title={title} back={back}>
        {back ? (
          // A phone has no right-click for the list, so all of it is here.
          <MenuTrigger>
            <Button className="icon-action" aria-label="More">
              <Icon name="more" />
            </Button>
            <Popover className="popover small">
              <Menu className="menu">
                <MenuItem className="menu-item" onAction={rename}>
                  Rename
                </MenuItem>
                <MenuItem className="menu-item" onAction={archive}>
                  {archiveLabel}
                </MenuItem>
                <MenuItem className="menu-item danger" onAction={() => setDoing("deleting")}>
                  Delete…
                </MenuItem>
              </Menu>
            </Popover>
          </MenuTrigger>
        ) : (
          <>
            <Action tone="quiet" onPress={rename}>
              Rename
            </Action>
            <Action tone="quiet" onPress={archive}>
              {archiveLabel}
            </Action>
          </>
        )}
      </ScreenHeader>
      <Problem>{changeError}</Problem>
      <div className="transcript" ref={bottom} role="log" aria-label="Messages" aria-busy={Boolean(turn)}>
        <div className="messages">
          <Transcript items={data?.transcript ?? []} />
          {turn && <Live turn={turn} carriesOn={turn.text.trim() === unfinished} />}
          {notice && (
            <p className={`notice ${notice.tone}`} role="status">
              {notice.message}
            </p>
          )}
          {unfinished && !turn && (
            <div className="unfinished">
              <p className="hint">Friday didn’t finish answering. What she found so far is saved.</p>
              <Action onPress={() => say(unfinished, id)}>Carry on</Action>
            </div>
          )}
        </div>
      </div>
      <Composer
        place={id}
        onSend={(text) => say(text, id)}
        onStop={turn && (() => send({ type: "cancel_turn", conversation: id }))}
      />
      {doing === "renaming" && (
        <Rename id={id} title={summary?.title ?? ""} onClose={() => setDoing(undefined)} />
      )}
      {doing === "deleting" && <DeleteChat id={id} title={title} onClose={() => setDoing(undefined)} />}
    </section>
  );
}

/** Keeps the newest message in view, unless the user has scrolled up to read. */
function useFollow() {
  const ref = useRef<HTMLDivElement>(null);
  const follows = useRef(true);
  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    const onScroll = () => {
      follows.current = element.scrollHeight - element.scrollTop - element.clientHeight < 60;
    };
    element.addEventListener("scroll", onScroll, { passive: true });
    return () => element.removeEventListener("scroll", onScroll);
  }, []);
  // After every render, because any of them may have made the conversation longer.
  useLayoutEffect(() => {
    if (follows.current && ref.current) ref.current.scrollTop = ref.current.scrollHeight;
  });
  return ref;
}

function Transcript({ items }: { items: TranscriptItem[] }) {
  const results = new Map(
    items.flatMap((item) => (item.kind === "tool_result" ? [[item.tool_use_id, item] as const] : [])),
  );
  return items.map((item, index) => {
    // A message can hold several tool calls, so `seq` alone isn't unique. Items are only
    // ever added at the end, so the position is.
    const key = `${item.seq}-${index}`;
    switch (item.kind) {
      case "user":
        return <Said key={key} text={item.text} />;
      case "assistant":
        return <Markdown key={key} text={item.text} knownLinks={item.known_links} />;
      case "tool_call": {
        const result = results.get(item.id);
        return (
          <Tool
            key={key}
            name={item.tool}
            input={item.input}
            ok={result && !result.is_error}
            output={result?.output}
          />
        );
      }
      default:
        return null; // a tool's result is shown with its call
    }
  });
}

function Said({ text }: { text: string }) {
  return (
    <div className="said">
      <span className="visually-hidden">You said:</span>
      {text}
    </div>
  );
}

function Tool({
  name,
  input,
  ok,
  output,
}: {
  name: string;
  input: JsonValue;
  ok?: boolean;
  output?: string;
}) {
  return (
    <details className="tool">
      <summary>
        <Icon name="tool" />
        <span className="mono">{words(name)}</span>
        {ok === undefined ? (
          <Badge tone="live">working</Badge>
        ) : (
          <Badge tone={ok ? "ok" : "bad"}>{ok ? "done" : "failed"}</Badge>
        )}
      </summary>
      <ToolInput input={input} />
      {output && <pre className="mono">{output}</pre>}
    </details>
  );
}

/** `carriesOn`: with a question that's in the transcript already. */
function Live({ turn, carriesOn }: { turn: LiveTurn; carriesOn: boolean }) {
  const last = turn.parts.at(-1);
  const isWriting = last?.kind === "text" && !last.whole;
  const isAsking = last?.kind === "approval" && !last.answer;
  return (
    <div className="live">
      {!carriesOn && <Said text={turn.text} />}
      {turn.parts.map((part, index) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: parts are only added at the end
        <LivePart key={index} part={part} />
      ))}
      {!isWriting && !isAsking && (
        <p className="thinking" role="status">
          <span className="pulse" />
          Working…
        </p>
      )}
    </div>
  );
}

function LivePart({ part }: { part: Part }) {
  switch (part.kind) {
    case "text":
      return (
        <div className={part.whole ? undefined : "writing"}>
          <Markdown text={part.text} />
        </div>
      );
    case "tool":
      return <Tool name={part.name} input={part.input} ok={part.ok} />;
    case "approval": {
      if (!part.answer) return <ApprovalCard approval={part.approval} />;
      const { approved, by } = part.answer;
      const answer = approved === undefined ? "no longer needed" : approved ? "approved" : "declined";
      return (
        <p className="hint mono">
          {words(part.approval.tool)}: {answer}
          {by && ` from ${by}`}
        </p>
      );
    }
  }
}

function Composer({
  place,
  onSend,
  onStop,
}: {
  place: string;
  onSend: (text: string) => void;
  /** Given while a turn runs. */
  onStop?: () => void;
}) {
  const { drafts, setDraft, notices } = useFriday();
  const isTouch = useIsTouch();
  const draft = drafts[place] ?? "";
  const notice = place === NEW_CHAT ? notices[NEW_CHAT] : undefined;
  const send = () => {
    const text = draft.trim();
    if (!text || onStop) return;
    setDraft(place, "");
    onSend(text);
  };
  return (
    <div className="composer-area">
      {notice && <Problem>{notice.message}</Problem>}
      <div className="composer">
        <TextField
          aria-label="Message to Friday"
          value={draft}
          onChange={(text) => setDraft(place, text)}
          // It would open the keyboard over what there is to read.
          autoFocus={!isTouch}
        >
          <TextArea
            rows={1}
            placeholder="Message Friday"
            onKeyDown={(event) => {
              // While composing (accents, Japanese), Enter picks a word rather than sending.
              // On a phone, it's the only way to start a new line, and there's a button to send.
              if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing || isTouch) return;
              event.preventDefault();
              send();
            }}
          />
        </TextField>
        {onStop ? (
          <Action icon="stop" onPress={onStop}>
            Stop
          </Action>
        ) : (
          <IconAction icon="send" label="Send" isDisabled={!draft.trim()} onPress={send} />
        )}
      </div>
      {!isTouch && <p className="hint mono">Enter sends · Shift+Enter starts a line · ⌘K finds anything</p>}
    </div>
  );
}

function Rename({ id, title, onClose }: { id: string; title: string; onClose: () => void }) {
  const [text, setText] = useState(title);
  const { busy, error, send } = useChange();
  return (
    <Sheet title="Rename conversation" onClose={onClose}>
      <form
        onSubmit={async (event) => {
          event.preventDefault();
          if (await send({ type: "rename_conversation", conversation: id, title: text })) onClose();
        }}
      >
        <Field label="Title" value={text} onChange={setText} autoFocus />
        <Problem>{error}</Problem>
        <footer>
          <Action onPress={onClose}>Cancel</Action>
          <Action tone="primary" type="submit" isDisabled={busy}>
            Rename
          </Action>
        </footer>
      </form>
    </Sheet>
  );
}

export function DeleteChat({ id, title, onClose }: { id: string; title: string; onClose: () => void }) {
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
