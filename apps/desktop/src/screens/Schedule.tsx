// A week of events and planned blocks, with the routines the planner works around shaded behind
// them. Events and routines are made by telling Friday. Blocks can be dragged; what comes from
// elsewhere, and routines, stay where they are.

import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState } from "react";
import { Button, Dialog, DialogTrigger, Popover } from "react-aria-components";
import { addDays, isoDate, startOfDay, time, words } from "../format";
import type { Block, BlockStatus, CalendarEvent, DaemonMessage, Routine } from "../protocol";
import { useChange, useFriday, useRead } from "../state/friday";
import { go } from "../state/route";
import { useIsNarrow } from "../state/screen";
import { Action, Badge, Choice, IconAction, More, Problem, ScreenHeader, Toggle } from "../ui/parts";
import { useBlockDrag } from "./drag";
import { OldEventsNotice } from "./OldEvents";
import { hours, Prepare, Taken, TimeForm, wallClock } from "./Plan";
import { eventsOn, monday, type Part, place, routinesOn, type Span } from "./week";

const HOURS = Array.from({ length: 24 }, (_, hour) => hour);
const FIRST_HOUR_SHOWN = 7;

/** A week, or as many days as a phone has room for, beginning today. */
export function Schedule() {
  const isNarrow = useIsNarrow();
  const count = isNarrow ? 3 : 7;
  const now = () => (isNarrow ? startOfDay(new Date()) : monday(new Date()));
  const [start, setStart] = useState(now);
  const [cancelled, setCancelled] = useState(false);
  const { data, error } = useRead(
    { type: "list_schedule", from: isoDate(start), days: count, include_cancelled: cancelled },
    "schedule",
    { onReturn: true },
  );
  const days = useMemo(
    () => Array.from({ length: count }, (_, index) => addDays(start, index)),
    [start, count],
  );
  const events = data?.events ?? [];
  const planned = useRead({ type: "get_plan", from: isoDate(start), days: count }, "plan");
  const blocks = planned.data?.plan.blocks ?? [];
  const routines = data?.routines ?? [];
  const grid = useRef<HTMLDivElement>(null);
  const move = useMove();
  const drag = useBlockDrag(grid, days, move.to);
  const { moving } = drag;
  const shown = blocks.map((block) =>
    block.id === moving?.block.id
      ? { ...block, start: moving.start.toISOString(), end: moving.end.toISOString() }
      : block,
  );
  useEffect(() => {
    if (grid.current) grid.current.scrollTop = (grid.current.scrollHeight / 24) * FIRST_HOUR_SHOWN;
  }, []);
  const short = (date: Date) => date.toLocaleDateString(undefined, { month: "short", day: "numeric" });
  const shownDays = (
    <span className="mono" aria-live="polite">
      {short(start)} – {short(addDays(start, count - 1))}
    </span>
  );
  const span = isNarrow ? "days" : "week";
  return (
    <section className="screen" aria-label="Schedule">
      <ScreenHeader title={isNarrow ? shownDays : "Schedule"}>
        {!isNarrow && (
          <>
            <Toggle isSelected={cancelled} onChange={setCancelled}>
              Show cancelled
            </Toggle>
            {shownDays}
          </>
        )}
        <IconAction
          icon="previous"
          label={`Previous ${span}`}
          onPress={() => setStart(addDays(start, -count))}
        />
        <Action onPress={() => setStart(now())}>{isNarrow ? "Today" : "This week"}</Action>
        <IconAction icon="next" label={`Next ${span}`} onPress={() => setStart(addDays(start, count))} />
        {isNarrow && (
          <More
            items={[
              {
                label: cancelled ? "Hide cancelled" : "Show cancelled",
                onAction: () => setCancelled(!cancelled),
              },
            ]}
          />
        )}
      </ScreenHeader>
      <Problem>{error?.message ?? planned.error?.message ?? move.error}</Problem>
      <OldEventsNotice />
      {move.taken && (
        <div className="padded">
          <Taken taken={move.taken.conflict} onPick={move.pick} />
          <Action tone="quiet" onPress={move.forget}>
            Leave it where it was
          </Action>
        </div>
      )}
      {data && events.length === 0 && blocks.length === 0 && (
        <p className="hint padded">
          No events {isNarrow ? "these days" : "this week"}. Tell Friday about one in a chat: “dentist on
          Tuesday at 3”.
        </p>
      )}
      <div className={`week ${isNarrow ? "short" : ""} ${moving ? "dragging" : ""}`} ref={grid}>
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
            blocks={eventsOn(shown, day)}
            drag={drag}
            routines={routinesOn(routines, day)}
          />
        ))}
      </div>
    </section>
  );
}

type Conflict = Extract<DaemonMessage, { type: "conflict" }>;

/** Asks Friday to put a block where it was dropped. If something is there, it goes back, and she says
 * what's free. */
function useMove() {
  const { transport } = useFriday();
  const queries = useQueryClient();
  const { error, run } = useChange();
  const [taken, setTaken] = useState<{ block: Block; minutes: number; conflict: Conflict }>();
  const send = (block: Block, start: string, minutes: number) =>
    run(async () => {
      setTaken(undefined);
      const reply = await transport.request({ type: "move_block", block: block.id, start, minutes });
      if (reply.type === "conflict") setTaken({ block, minutes, conflict: reply });
      // Waits for the new plan, or the block would jump back for a moment.
      else await queries.invalidateQueries({ queryKey: ["get_plan"] });
    });
  return {
    error,
    taken,
    to: (block: Block, { start, end }: Span) =>
      send(block, wallClock(start.toISOString()), Math.round((end.getTime() - start.getTime()) / 60_000)),
    pick: (start: string) => {
      if (taken) void send(taken.block, start, taken.minutes);
    },
    forget: () => setTaken(undefined),
  };
}

type Drag = ReturnType<typeof useBlockDrag>;

/** What's over can't be moved, only recorded. */
const isMovable = ({ status }: Block) => status === "planned" || status === "missed";

function Day({
  day,
  events,
  blocks,
  drag,
  routines,
}: {
  day: Date;
  events: CalendarEvent[];
  blocks: Block[];
  drag: Drag;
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
            ({ event, top, height, left, width }) => {
              const style = {
                top: `${top}%`,
                height: `${height}%`,
                left: `${left}%`,
                width: `${width}%`,
              };
              return "task_id" in event ? (
                <BlockItem key={event.id} block={event} drag={drag} style={style} />
              ) : (
                <li key={event.id} style={style}>
                  <EventButton event={event} />
                </li>
              );
            },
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
  const { openLink } = useFriday();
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
          {link && <Action onPress={() => run(() => openLink(link))}>Open in {words(event.source)}</Action>}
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

/** A block that can be dragged, by its middle or by an edge. The form in its details does the same. */
function BlockItem({ block, drag, style }: { block: Block; drag: Drag; style: React.CSSProperties }) {
  const isMoving = drag.moving?.block.id === block.id;
  const begin = (event: React.PointerEvent) => {
    const edge = (event.target as HTMLElement).dataset.edge as Part | undefined;
    if (isMovable(block)) drag.begin(event, block, edge ?? "all");
  };
  return (
    // The button inside keeps the pointer to itself, so this has to see it first.
    <li
      className={isMovable(block) ? `movable ${isMoving ? "moving" : ""}` : ""}
      style={style}
      onPointerDownCapture={begin}
    >
      <BlockButton block={block} wasDragged={drag.wasDragged} />
      {isMovable(block) && (
        <>
          <span className="edge start" data-edge="start" />
          <span className="edge end" data-edge="end" />
        </>
      )}
    </li>
  );
}

/** Planned work. The user says here what became of it, or moves it. */
function BlockButton({ block, wasDragged }: { block: Block; wasDragged: Drag["wasDragged"] }) {
  const [isOpen, setOpen] = useState(false);
  const { busy, error, send } = useChange();
  const said = SAID[block.status];
  const isOff = block.status === "skipped" || block.status === "dropped";
  return (
    <DialogTrigger isOpen={isOpen} onOpenChange={(open) => setOpen(open && !wasDragged.current)}>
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
