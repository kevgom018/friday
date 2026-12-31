// Events in Google Calendar whose blocks aren't planned any more. Friday deletes them by herself,
// unless Google wants the user's word. Then Google's question is shown here as it came, with its own
// options, and only a press of one of them answers it (docs/decisions/0038).

import { useEffect, useRef, useState } from "react";
import type { Leftover, LeftoverReason, PlanCalendar, Question } from "../protocol";
import { ask, useChange, useFriday, useRead } from "../state/friday";
import type { Request } from "../transport";
import { Markdown } from "../ui/Markdown";
import { Action, Problem, Sheet } from "../ui/parts";
import { day, hours } from "./Plan";

const WHY: Record<LeftoverReason, string> = {
  asks: "Google wants to ask you first",
  kept: "you kept it",
  refused: "Google didn’t let Friday delete it",
};

/** So that a second press, meant for the last question, doesn't answer one that nobody has read. */
const TIME_TO_READ_MS = 400;

/** Only while Google is waiting for the user. What they kept isn't worth a line everywhere. */
export function OldEventsNotice() {
  const { data } = useRead({ type: "get_plan" }, "plan");
  const [open, setOpen] = useState(false);
  const asking = data?.plan.calendar?.asking ?? 0;
  if (!asking && !open) return null;
  return (
    <div className="padded notice-line">
      <p>
        {asking === 1
          ? "Google wants to ask you before Friday deletes an event that isn’t planned any more."
          : `Google wants to ask you before Friday deletes ${asking} events that aren’t planned any more.`}
      </p>
      <Action onPress={() => setOpen(true)}>See what Google asks</Action>
      {open && <OldEvents onClose={() => setOpen(false)} />}
    </div>
  );
}

/** For Settings, where those that the user kept can be cleaned up too. */
export function OldEventsLine({ calendar }: { calendar: PlanCalendar }) {
  const [open, setOpen] = useState(false);
  const { leftovers } = calendar;
  if (!leftovers && !open) return null;
  return (
    <div className="notice-line">
      <p className="hint">
        {leftovers === 1
          ? "1 event that isn’t planned any more is still there."
          : `${leftovers} events that aren’t planned any more are still there.`}
      </p>
      <Action onPress={() => setOpen(true)}>Old events</Action>
      {open && <OldEvents onClose={() => setOpen(false)} />}
    </div>
  );
}

type Asked = { item: Leftover; question: Question; rest: Leftover[] };

function OldEvents({ onClose }: { onClose: () => void }) {
  const { transport } = useFriday();
  const { data, error: unread } = useRead({ type: "list_leftovers" }, "leftovers", { onReturn: true });
  const { busy, error, run, send } = useChange();
  const [asked, setAsked] = useState<Asked>();
  const items = data?.items ?? [];

  /** Deletes them one after another, for as long as Google doesn't ask. */
  const clear = (queue: Leftover[], first?: Request) =>
    run(async () => {
      let answer = first;
      for (const [index, item] of queue.entries()) {
        const request: Request = answer ?? { type: "delete_leftover", block: item.block };
        answer = undefined;
        const { question } = await ask(transport, request, "leftover");
        if (question) return setAsked({ item, question, rest: queue.slice(index + 1) });
      }
      setAsked(undefined);
    });
  const answer = ({ item, question, rest }: Asked, choice: string) =>
    clear([item, ...rest], { type: "answer_leftover", block: item.block, question: question.id, choice });
  const close = () => {
    // Google hears that it was closed, and Friday can ask it again another time.
    if (asked && !busy) {
      void send({ type: "answer_leftover", block: asked.item.block, question: asked.question.id });
    }
    onClose();
  };

  return (
    <Sheet title={asked ? `${asked.question.product} asks` : "Old events"} onClose={close}>
      {asked ? (
        <Asking
          key={asked.question.id}
          question={asked.question}
          left={asked.rest.length}
          busy={busy}
          onAnswer={(choice) => answer(asked, choice)}
        />
      ) : (
        <>
          <p className="hint">
            {items.length > 0
              ? "These were planned, and aren’t any more. They’re still in your Friday calendar."
              : data && "There’s nothing left to clean up."}
          </p>
          <ul className="old-events">
            {items.map((item) => (
              <li key={item.block}>
                <span>
                  {item.title}{" "}
                  <span className="hint">
                    {day(new Date(item.start))}, {hours(item)}
                    {item.because && ` · ${WHY[item.because]}`}
                  </span>
                </span>
                <Action
                  tone="quiet"
                  isDisabled={busy}
                  aria-label={`Delete ${item.title}, ${day(new Date(item.start))}`}
                  onPress={() => clear([item])}
                >
                  Delete
                </Action>
              </li>
            ))}
          </ul>
        </>
      )}
      <Problem>{error ?? unread?.message}</Problem>
      {!asked && (
        <footer>
          <Action onPress={close}>Close</Action>
          {items.length > 1 && (
            <Action tone="primary" isDisabled={busy} onPress={() => clear(items)}>
              {busy ? "Deleting…" : "Delete all"}
            </Action>
          )}
        </footer>
      )}
    </Sheet>
  );
}

type AskingProps = { question: Question; left: number; busy: boolean; onAnswer: (choice: string) => void };

function Asking({ question, left, busy, onAnswer }: AskingProps) {
  const title = useRef<HTMLHeadingElement>(null);
  const [ready, setReady] = useState(false);
  useEffect(() => {
    // Screen readers begin with the question, and Enter doesn't answer by accident.
    title.current?.focus();
    const timer = setTimeout(() => setReady(true), TIME_TO_READ_MS);
    return () => clearTimeout(timer);
  }, []);
  return (
    <div className="question">
      <p className="mono hint">{question.tool}</p>
      <Markdown text={question.message} />
      <h3 ref={title} tabIndex={-1}>
        {question.title}
      </h3>
      {left > 0 && <p className="hint">{left === 1 ? "1 more after this." : `${left} more after this.`}</p>}
      <footer>
        {question.options.map((option) => (
          <Action key={option.value} isDisabled={busy || !ready} onPress={() => onAnswer(option.value)}>
            {option.label}
          </Action>
        ))}
      </footer>
    </div>
  );
}
