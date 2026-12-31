// Where things go in the week view. Plain functions, so they're easy to test.

import { addDays, startOfDay } from "../format";
import type { Routine, TimeRange } from "../protocol";

const DAY_NAMES = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const MINUTES = 24 * 60;

export function monday(date: Date): Date {
  return addDays(date, -((date.getDay() + 6) % 7));
}

/** Events that touch a day; one past midnight is on both. */
export function eventsOn<T extends TimeRange>(events: T[], day: Date): T[] {
  const from = startOfDay(day).getTime();
  const to = addDays(day, 1).getTime();
  return events.filter((event) => Date.parse(event.start) < to && Date.parse(event.end) > from);
}

export type Span = { start: Date; end: Date };
/** What the user took hold of. */
export type Part = "all" | "start" | "end";

const STEP = 15;
const STEP_MS = STEP * 60_000;

/** The time at this share of a day's height, by the clock on the wall. */
export function timeAt(day: Date, share: number): Date {
  const minutes = Math.min(1, Math.max(0, share)) * MINUTES;
  return new Date(day.getFullYear(), day.getMonth(), day.getDate(), 0, Math.floor(minutes));
}

function snap(ms: number): Date {
  const date = new Date(ms);
  date.setMinutes(Math.round(date.getMinutes() / STEP) * STEP, 0, 0);
  return date;
}

/** Where something goes when the user drags it, or one of its edges, from one time to another. In
 * quarters of an hour, and never shorter than one. */
export function dragged(range: TimeRange, part: Part, from: Date, to: Date): Span {
  const [start, end] = [Date.parse(range.start), Date.parse(range.end)];
  const by = to.getTime() - from.getTime();
  if (part === "start") {
    return { start: new Date(Math.min(snap(start + by).getTime(), end - STEP_MS)), end: new Date(end) };
  }
  if (part === "end") {
    return { start: new Date(start), end: new Date(Math.max(snap(end + by).getTime(), start + STEP_MS)) };
  }
  const moved = snap(start + by);
  return { start: moved, end: new Date(moved.getTime() + (end - start)) };
}

const percent = (minutes: number) => (minutes / MINUTES) * 100;

/** Minutes after midnight on `day`, by the clock on the wall and kept within the day. */
function minuteOf(date: Date, day: Date): number {
  if (date < day) return 0;
  if (date >= addDays(day, 1)) return MINUTES;
  return date.getHours() * 60 + date.getMinutes();
}

export type Placed<T> = { event: T; top: number; height: number; left: number; width: number };

/** Positions in percent of the day. Events at the same time share the width. */
export function place<T extends TimeRange>(events: T[], day: Date): Placed<T>[] {
  const spans = events
    .map((event) => {
      const start = minuteOf(new Date(event.start), day);
      // Even a very short event needs room for its title.
      const end = Math.min(MINUTES, Math.max(minuteOf(new Date(event.end), day), start + 25));
      return { event, start, end, column: 0 };
    })
    .sort((a, b) => a.start - b.start || b.end - a.end);
  const placed: Placed<T>[] = [];
  let group: typeof spans = [];
  let groupEnd = 0;
  const finish = () => {
    const columns = Math.max(0, ...group.map((span) => span.column)) + 1;
    for (const { event, start, end, column } of group) {
      placed.push({
        event,
        top: percent(start),
        height: percent(end - start),
        left: (column / columns) * 100,
        width: 100 / columns,
      });
    }
    group = [];
  };
  for (const span of spans) {
    if (span.start >= groupEnd) finish();
    const taken = new Set(group.filter((other) => other.end > span.start).map((other) => other.column));
    while (taken.has(span.column)) span.column += 1;
    group.push(span);
    groupEnd = Math.max(group.length === 1 ? 0 : groupEnd, span.end);
  }
  finish();
  return placed;
}

const clock = (text: string) => {
  const [hours = 0, minutes = 0] = text.split(":").map(Number);
  return hours * 60 + minutes;
};

/** Routines on a day. One that ends the next day (sleep) shows its two parts. */
export function routinesOn(routines: Routine[], day: Date) {
  const today = DAY_NAMES[day.getDay()] ?? "";
  const yesterday = DAY_NAMES[(day.getDay() + 6) % 7] ?? "";
  return routines.flatMap((routine) => {
    const start = clock(routine.start_time);
    const end = clock(routine.end_time);
    const band = (from: number, to: number) => ({ routine, top: percent(from), height: percent(to - from) });
    if (end > start) return routine.days.includes(today) ? [band(start, end)] : [];
    const parts = [];
    if (routine.days.includes(yesterday) && end > 0) parts.push(band(0, end));
    if (routine.days.includes(today)) parts.push(band(start, MINUTES));
    return parts;
  });
}
