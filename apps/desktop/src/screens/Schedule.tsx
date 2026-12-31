// A week of events and planned blocks, with the routines the planner works around shaded behind
// them. Events and routines are made by telling Friday.

import { useEffect, useMemo, useRef, useState } from "react";
import { Button, Dialog, DialogTrigger, Popover } from "react-aria-components";
import { addDays, isoDate, startOfDay, time, words } from "../format";
import type { Block, BlockStatus, CalendarEvent, Routine } from "../protocol";
import { useChange, useFriday, useRead } from "../state/friday";
import { go } from "../state/route";
import { Action, Badge, Choice, IconAction, Problem, ScreenHeader, Toggle } from "../ui/parts";
import { hours, Prepare, TimeForm } from "./Plan";
import { eventsOn, monday, place, routinesOn } from "./week";

const HOURS = Array.from({ length: 24 }, (_, hour) => hour);
const FIRST_HOUR_SHOWN = 7;

export function Schedule() {
  const [start, setStart] = useState(() => monday(new Date()));
  const [cancelled, setCancelled] = useState(false);
  const { data, error } = useRead(
    { type: "list_schedule", from: isoDate(start), days: 7, include_cancelled: cancelled },
    "schedule",
    { onReturn: true },
  );
  const days = useMemo(() => Array.from({ length: 7 }, (_, index) => addDays(start, index)), [start]);
  const events = data?.events ?? [];
  const planned = useRead({ type: "get_plan", from: isoDate(start), days: 7 }, "plan");
  const blocks = planned.data?.plan.blocks ?? [];
  const routines = data?.routines ?? [];
  const grid = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (grid.current) grid.current.scrollTop = (grid.current.scrollHeight / 24) * FIRST_HOUR_SHOWN;
  }, []);
  const short = (date: Date) => date.toLocaleDateString(undefined, { month: "short", day: "numeric" });
  return (
    <section className="screen" aria-label="Schedule">
      <ScreenHeader title="Schedule">
        <Toggle isSelected={cancelled} onChange={setCancelled}>
          Show cancelled
        </Toggle>
        <span className="mono" aria-live="polite">
          {short(start)} – {short(addDays(start, 6))}
        </span>
        <IconAction icon="previous" label="Previous week" onPress={() => setStart(addDays(start, -7))} />
        <Action onPress={() => setStart(monday(new Date()))}>This week</Action>
        <IconAction icon="next" label="Next week" onPress={() => setStart(addDays(start, 7))} />
      </ScreenHeader>
      <Problem>{error?.message ?? planned.error?.message}</Problem>
      {data && events.length === 0 && blocks.length === 0 && (
        <p className="hint padded">
          No events this week. Tell Friday about one in a chat: “dentist on Tuesday at 3”.
        </p>
      )}
      <div className="week" ref={grid}>
        <div className="hours" aria-hidden="true">
          <span />
          {HOURS.map((hour) => (
            <span key={hour} className="mono">
              {time(new Date(2000, 0, 1, hour)).replace(":00", "")}
            </span>
          ))}
        </div>
        {days.map((day) => (
          <Day
            key={day.getTime()}
            day={day}
            events={eventsOn(events, day)}
            blocks={eventsOn(blocks, day)}
            routines={routinesOn(routines, day)}
          />
        ))}
      </div>
    </section>
  );
}

function Day({
  day,
  events,
  blocks,
  routines,
}: {
  day: Date;
  events: CalendarEvent[];
  blocks: Block[];
  routines: ReturnType<typeof routinesOn>;
}) {
  const isToday = startOfDay(new Date()).getTime() === day.getTime();
  const name = day.toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric" });
  const allDay = events.filter((event) => event.all_day);
  return (
    <section className={`day ${isToday ? "today" : ""}`} aria-label={isToday ? `${name}, today` : name}>
      <header>
        <h2>
          {day.toLocaleDateString(undefined, { weekday: "short" })} <b className="mono">{day.getDate()}</b>
        </h2>
        <ul className="all-day">
          {allDay.map((event) => (
            <li key={event.id}>
              <EventButton event={event} />
            </li>
          ))}
        </ul>
      </header>
      <div className="day-hours">
        {routines.map(({ routine, top, height }) => (
          <RoutineBand
            key={`${routine.id}-${top}`}
            routine={routine}
            style={{ top: `${top}%`, height: `${height}%` }}
          />
        ))}
        <ul>
          {place([...events.filter((event) => !event.all_day), ...blocks], day).map(
            ({ event, top, height, left, width }) => (
              <li
                key={event.id}
                style={{ top: `${top}%`, height: `${height}%`, left: `${left}%`, width: `${width}%` }}
              >
                {"task_id" in event ? <BlockButton block={event} /> : <EventButton event={event} />}
              </li>
            ),
          )}
        </ul>
      </div>
    </section>
  );
}

function RoutineBand({ routine, style }: { routine: Routine; style: React.CSSProperties }) {
  return (
    <div className="routine" style={style}>
      <span className="mono">{routine.title}</span>
      <span className="visually-hidden">
        , routine, {routine.start_time} to {routine.end_time}
      </span>
    </div>
  );
}

const BUSY = [
  { id: "auto", label: "Decide by itself" },
  { id: "yes", label: "Busy" },
  { id: "no", label: "Free" },
] as const;

/** Whether Friday plans around it. */
function TakesTime({ event }: { event: CalendarEvent }) {
  const { error, send } = useChange();
  const now = event.busy ? "Friday plans around this." : "Friday may plan work during this.";
  return (
    <>
      <Choice
        label="Your time"
        value={event.busy_chosen ? (event.busy ? "yes" : "no") : "auto"}
        options={BUSY}
        onChange={(choice) =>
          send({
            type: "set_event_busy",
            event: event.id,
            busy: choice === "auto" ? undefined : choice === "yes",
          })
        }
      />
      <p className="hint">{now}</p>
      <Problem>{error}</Problem>
    </>
  );
}

function EventButton({ event }: { event: CalendarEvent }) {
  const start = new Date(event.start);
  const end = new Date(event.end);
  const { imported } = event;
  const isCancelled = event.status === "cancelled" || imported?.gone === true;
  const link = imported?.link;
  const { host } = useFriday();
  const { error, run } = useChange();
  const when = event.all_day ? "All day" : `${time(start)} – ${time(end)}`;
  return (
    <DialogTrigger>
      <Button className={`event ${isCancelled ? "cancelled" : ""}`}>
        <b>{event.title}</b>
        <span className="mono">{when}</span>
        {isCancelled && <span className="visually-hidden">cancelled</span>}
      </Button>
      <Popover className="popover">
        <Dialog className="event-details" aria-label={event.title}>
          <h3>{event.title}</h3>
          <p className="mono">
            {start.toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric" })} ·{" "}
            {when}
          </p>
          {event.status === "cancelled" && <Badge tone="bad">cancelled</Badge>}
          {imported?.gone && <Badge tone="warn">no longer in {words(event.source)}</Badge>}
          {event.location && <p>{event.location}</p>}
          {event.notes && <p>{event.notes}</p>}
          {imported?.description && <p className="description">{imported.description}</p>}
          {imported && <p className="mono hint">{words(event.source)}</p>}
          {!isCancelled && <TakesTime event={event} />}
          {!isCancelled && start.getTime() > Date.now() && (
            // The plan that it proposes is on the work board.
            <Prepare item={event.id} label="Prepare for this" onDone={() => go("work")} />
          )}
          {link && host && (
            <Action onPress={() => run(() => host.openLink(link))}>Open in {words(event.source)}</Action>
          )}
          <Problem>{error}</Problem>
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}

const ANSWERS = [
  { status: "done", label: "Done" },
  { status: "skipped", label: "Skip" },
  { status: "dropped", label: "Not needed" },
  { status: "planned", label: "Take that back" },
] as const satisfies { status: BlockStatus; label: string }[];

const SAID: Record<BlockStatus, string | undefined> = {
  planned: undefined,
  done: "done",
  missed: "missed",
  skipped: "skipped",
  dropped: "not needed",
};

/** Planned work. The user says here what became of it, or moves it. */
function BlockButton({ block }: { block: Block }) {
  const { busy, error, send } = useChange();
  const said = SAID[block.status];
  const isOff = block.status === "skipped" || block.status === "dropped";
  return (
    <DialogTrigger>
      <Button className={`event block ${isOff ? "cancelled" : ""} ${block.status}`}>
        <b>{block.title}</b>
        <span className="mono">{hours(block)}</span>
        {said && <span className="visually-hidden">{said}</span>}
      </Button>
      <Popover className="popover">
        <Dialog className="event-details" aria-label={block.title}>
          <h3>{block.title}</h3>
          <p className="mono">{hours(block)}</p>
          {said && <Badge tone={block.status === "done" ? "ok" : "idle"}>{said}</Badge>}
          <div className="answers">
            {ANSWERS.filter(
              ({ status }) => (status === "planned") === (said !== undefined && said !== "missed"),
            ).map(({ status, label }) => (
              <Action
                key={status}
                tone={status === "done" ? "primary" : undefined}
                isDisabled={busy}
                onPress={() => send({ type: "set_block", block: block.id, status })}
              >
                {label}
              </Action>
            ))}
          </div>
          {block.status !== "done" && (
            <TimeForm
              key={block.start}
              range={block}
              request={(time) => ({ type: "move_block", block: block.id, ...time })}
            />
          )}
          <p className="hint">
            {block.chosen ? "You chose this time, so Friday leaves it there." : "Planned by Friday."}
            {block.in_calendar && " It’s in Google Calendar too."}
          </p>
          <Problem>{error}</Problem>
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}
