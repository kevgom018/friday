// Where things go in the week view. Plain functions, so they're easy to test.

import { addDays, startOfDay } from "../format";
import type { CalendarEvent, Routine } from "../protocol";

const DAY_NAMES = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const MINUTES = 24 * 60;

export function monday(date: Date): Date {
  return addDays(date, -((date.getDay() + 6) % 7));
}

/** Events that touch a day; one past midnight is on both. */
export function eventsOn(events: CalendarEvent[], day: Date): CalendarEvent[] {
  const from = startOfDay(day).getTime();
  const to = addDays(day, 1).getTime();
  return events.filter((event) => Date.parse(event.start) < to && Date.parse(event.end) > from);
}

const percent = (minutes: number) => (minutes / MINUTES) * 100;

/** Minutes after midnight on `day`, by the clock on the wall and kept within the day. */
function minuteOf(date: Date, day: Date): number {
  if (date < day) return 0;
  if (date >= addDays(day, 1)) return MINUTES;
  return date.getHours() * 60 + date.getMinutes();
}

export type Placed = { event: CalendarEvent; top: number; height: number; left: number; width: number };

/** Positions in percent of the day. Events at the same time share the width. */
export function place(events: CalendarEvent[], day: Date): Placed[] {
  const spans = events
    .map((event) => {
      const start = minuteOf(new Date(event.start), day);
      // Even a very short event needs room for its title.
      const end = Math.min(MINUTES, Math.max(minuteOf(new Date(event.end), day), start + 25));
      return { event, start, end, column: 0 };
    })
    .sort((a, b) => a.start - b.start || b.end - a.end);
  const placed: Placed[] = [];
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
