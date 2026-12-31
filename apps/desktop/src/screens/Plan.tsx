// The plan on the work board: what Friday proposes, and the user's answer. Nothing here is
// planned until they approve it.

import { useState } from "react";
import { Button, Dialog, DialogTrigger, Popover } from "react-aria-components";
import { isoDate, localDate, minutes, startOfDay, time } from "../format";
import type {
  DaemonMessage,
  Plan,
  PlanChange,
  PlanLimits,
  Proposal,
  Suggestion,
  TimeRange,
} from "../protocol";
import { useChange, useFriday, useRead } from "../state/friday";
import type { Request } from "../transport";
import { Icon } from "../ui/icons";
import { Action, Badge, Field, Problem } from "../ui/parts";

export const day = (date: Date) =>
  date.toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric" });

/** "4:00 PM – 5:30 PM" */
export const hours = ({ start, end }: TimeRange) => `${time(new Date(start))} – ${time(new Date(end))}`;

const length = ({ start, end }: TimeRange) => Math.round((Date.parse(end) - Date.parse(start)) / 60_000);

/** `YYYY-MM-DDTHH:MM`, local, as a form and the daemon want it. */
export function wallClock(iso: string): string {
  const date = new Date(iso);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${isoDate(date)}T${two(date.getHours())}:${two(date.getMinutes())}`;
}

type Conflict = Extract<DaemonMessage, { type: "conflict" }>;

/** What's at the time that the user wanted, and the free ones that they can pick instead. */
export function Taken({ taken, onPick }: { taken: Conflict; onPick: (start: string) => void }) {
  return (
    <div className="taken" role="alert">
      <p>
        {taken.with.join(" and ")} {taken.with.length === 1 ? "is" : "are"} at that time.{" "}
        {taken.free.length > 0 ? "Free instead:" : "No other time was found."}
      </p>
      {taken.free.map((free) => (
        <Action key={free.start} onPress={() => onPick(wallClock(free.start))}>
          {day(new Date(free.start))}, {time(new Date(free.start))}
        </Action>
      ))}
    </div>
  );
}

/** Another time for a block. When something is there already, it offers others. */
export function TimeForm({
  range,
  request,
}: {
  range: TimeRange;
  request: (time: { start?: string; minutes?: number }) => Request;
}) {
  const { transport } = useFriday();
  const { busy, error, run } = useChange();
  const [start, setStart] = useState(wallClock(range.start));
  const [long, setLong] = useState(String(length(range)));
  const [taken, setTaken] = useState<Conflict>();
  const send = (start: string) =>
    run(async () => {
      const reply = await transport.request(request({ start, minutes: Math.round(Number(long)) }));
      setTaken(reply.type === "conflict" ? reply : undefined);
    });
  return (
    <form
      className="time-form"
      onSubmit={(event) => {
        event.preventDefault();
        void send(start);
      }}
    >
      <Field label="Starts" type="datetime-local" value={start} onChange={setStart} />
      <Field label="Minutes" type="number" value={long} onChange={setLong} />
      <Action type="submit" isDisabled={busy || !start || !Number(long)}>
        Move
      </Action>
      {taken && (
        <Taken
          taken={taken}
          onPick={(start) => {
            setStart(start);
            void send(start);
          }}
        />
      )}
      <Problem>{error}</Problem>
    </form>
  );
}

export function PlanPanel() {
  const { data, error } = useRead({ type: "get_plan" }, "plan");
  const plan = data?.plan;
  if (error) return <Problem>{error.message}</Problem>;
  if (!plan) return null;
  return plan.proposal ? <Proposed plan={plan} proposal={plan.proposal} /> : <Planned plan={plan} />;
}

/** One line: what's next. The blocks themselves are in the schedule. */
function Planned({ plan }: { plan: Plan }) {
  const { busy, error, send } = useChange();
  const now = Date.now();
  const next = plan.blocks.find((block) => block.status === "planned" && Date.parse(block.end) > now);
  if (!next && !plan.can_undo) return null;
  return (
    <section className="plan-line" aria-label="Plan">
      <Icon name="schedule" />
      {next ? (
        <p>
          Next: <b>{next.title}</b>{" "}
          <span className="mono hint">
            {day(new Date(next.start))}, {hours(next)}
          </span>
        </p>
      ) : (
        <p className="hint">Nothing is planned.</p>
      )}
      <Problem>{error ?? (plan.calendar?.problem && `Google Calendar: ${plan.calendar.problem}`)}</Problem>
      {plan.can_undo && (
        <Action tone="quiet" isDisabled={busy} onPress={() => send({ type: "undo_plan" })}>
          Undo last plan
        </Action>
      )}
    </section>
  );
}

function Proposed({ plan, proposal }: { plan: Plan; proposal: Proposal }) {
  const { busy, error, send } = useChange();
  const days = new Map<number, PlanChange[]>();
  for (const change of proposal.changes) {
    const date = startOfDay(new Date((change.to ?? change.from)?.start ?? 0)).getTime();
    days.set(date, [...(days.get(date) ?? []), change]);
  }
  const answer = { plan: proposal.id, version: proposal.version };
  return (
    <section className="plan" aria-label="Plan">
      <header>
        <h2>Proposed plan</h2>
        <p className="hint">Nothing is planned until you approve it.</p>
      </header>
      {proposal.suggestions.length > 0 && (
        <section aria-label="Suggested tasks">
          <h3 className="hint">Added to the board if you approve</h3>
          <ul className="suggestions">
            {proposal.suggestions.map((suggestion) => (
              <li key={suggestion.task_id}>
                <Suggested suggestion={suggestion} answer={answer} />
              </li>
            ))}
          </ul>
        </section>
      )}
      <div className="plan-days">
        {[...days].map(([date, changes]) => (
          <section key={date} aria-label={day(new Date(date))}>
            <h3 className="mono">{day(new Date(date))}</h3>
            <ul>
              {changes.map((change) => (
                <li key={change.block}>
                  <Change change={change} answer={answer} />
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
      <Shortages proposal={proposal} />
      <ul className="hint plan-notes">
        {proposal.later.map((later) => (
          <li key={later.task_id}>
            {later.title}: preparing begins {day(localDate(later.from))}
          </li>
        ))}
        {proposal.overdue.map((title) => (
          <li key={title}>{title}: its deadline has passed, so it isn’t planned</li>
        ))}
        {plan.without_estimate > 0 && (
          <li>
            {plan.without_estimate === 1
              ? "1 task has no estimate"
              : `${plan.without_estimate} tasks have no estimate`}
            , so {plan.without_estimate === 1 ? "it isn’t" : "they aren’t"} planned
          </li>
        )}
      </ul>
      <Problem>{error}</Problem>
      <footer>
        <Action isDisabled={busy} onPress={() => send({ type: "decline_plan", ...answer })}>
          Decline
        </Action>
        <Action tone="primary" isDisabled={busy} onPress={() => send({ type: "approve_plan", ...answer })}>
          Approve plan
        </Action>
      </footer>
    </section>
  );
}

/** The version of the plan that's on screen. */
type Seen = { plan: string; version: number };

/** A task that isn't on the board yet, or how long one takes that is. */
function Suggested({ suggestion, answer }: { suggestion: Suggestion; answer: Seen }) {
  const { title, serves, is_new } = suggestion;
  return (
    <DialogTrigger>
      <Button className="event block">
        <b>{title}</b>
        <span className="mono">
          {minutes(suggestion.minutes)}
          {serves ? ` · for ${serves}` : is_new ? "" : " · estimate"}
        </span>
      </Button>
      <Popover className="popover">
        <Dialog className="event-details" aria-label={title}>
          <h3>{title}</h3>
          <SuggestionForm key={answer.version} suggestion={suggestion} answer={answer} />
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}

function SuggestionForm({ suggestion, answer }: { suggestion: Suggestion; answer: Seen }) {
  const { busy, error, send } = useChange();
  const [title, setTitle] = useState(suggestion.title);
  const [long, setLong] = useState(String(suggestion.minutes));
  const edit = { type: "edit_suggestion", ...answer, task: suggestion.task_id } as const;
  return (
    <form
      className="time-form titled"
      onSubmit={(event) => {
        event.preventDefault();
        void send({
          ...edit,
          title: title === suggestion.title ? undefined : title,
          minutes: Math.round(Number(long)),
        });
      }}
    >
      {suggestion.is_new && <Field label="Title" value={title} onChange={setTitle} />}
      <Field label="Minutes" type="number" value={long} onChange={setLong} />
      <Action type="submit" isDisabled={busy || !title.trim() || !Number(long)}>
        Change
      </Action>
      <Action isDisabled={busy} onPress={() => send(edit)}>
        Leave out
      </Action>
      <p className="hint">Friday then works out the times again. Those you picked stay.</p>
      <Problem>{error}</Problem>
    </form>
  );
}

/** Asks Friday for the tasks that something needs, which come as a proposed plan. */
export function Prepare({ item, label, onDone }: { item: string; label: string; onDone: () => void }) {
  const { busy, error, send } = useChange();
  return (
    <>
      <Action
        isDisabled={busy}
        onPress={async () => {
          if (await send({ type: "prepare", item })) onDone();
        }}
      >
        {busy ? "Friday is thinking…" : label}
      </Action>
      <Problem>{error}</Problem>
    </>
  );
}

function Change({ change, answer }: { change: PlanChange; answer: Seen }) {
  const { busy, error, send } = useChange();
  const range = change.to ?? change.from;
  if (!range) return null;
  const edit = { type: "edit_plan", ...answer, block: change.block } as const;
  return (
    <DialogTrigger>
      <Button className={`event block ${change.to ? "" : "cancelled"}`}>
        <b>{change.title}</b>
        <span className="mono">{hours(range)}</span>
        {!change.to && <Badge tone="warn">taken out</Badge>}
        {change.from && change.to && <Badge tone="idle">moved</Badge>}
      </Button>
      <Popover className="popover">
        <Dialog className="event-details" aria-label={change.title}>
          <h3>{change.title}</h3>
          <p className="mono">
            {day(new Date(range.start))} · {hours(range)}
          </p>
          {change.from && change.to && (
            <p className="hint">
              Now {day(new Date(change.from.start))}, {hours(change.from)}
            </p>
          )}
          {change.to && (
            // A new version of the plan starts the form over.
            <TimeForm key={answer.version} range={change.to} request={(time) => ({ ...edit, ...time })} />
          )}
          <Action isDisabled={busy} onPress={() => send(edit)}>
            Leave out
          </Action>
          <Problem>{error}</Problem>
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}

/** "Work up to 4 h a day" */
function wayOut({ daily_minutes, buffer_hours }: PlanLimits): string {
  const daily = daily_minutes !== undefined && `work up to ${minutes(daily_minutes)} a day`;
  const buffer =
    buffer_hours !== undefined &&
    (buffer_hours === 0 ? "finish right at the deadline" : `finish ${buffer_hours} h before the deadline`);
  const text = [daily, buffer].filter(Boolean).join(" and ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

function Shortages({ proposal }: { proposal: Proposal }) {
  const { busy, error, send } = useChange();
  if (proposal.short.length === 0) return null;
  return (
    <section className="shortages" aria-label="What doesn’t fit">
      {proposal.short.map((short) => (
        <p key={short.task_id}>
          There’s no time for <b>{minutes(short.minutes)}</b> of {short.title} before its deadline.
        </p>
      ))}
      {proposal.ways_out.map((limits) => (
        <Action key={wayOut(limits)} isDisabled={busy} onPress={() => send({ type: "make_plan", ...limits })}>
          {wayOut(limits)}
        </Action>
      ))}
      <p className="hint">
        {proposal.ways_out.length > 0 ? "Just for this plan. Or lower" : "Lower"} an estimate below, or drop
        something.
      </p>
      <Problem>{error}</Problem>
    </section>
  );
}
