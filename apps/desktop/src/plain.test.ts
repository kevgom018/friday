// The parts without a screen: dates, the week's layout, addresses, and live turns.

import { expect, test } from "vitest";
import { ago, due, isoDate, minutes } from "./format";
import type { CalendarEvent, Event, Routine } from "./protocol";
import { dragged, eventsOn, monday, place, routinesOn, timeAt } from "./screens/week";
import { LiveStore, reduce } from "./state/live";
import { parse } from "./state/route";

const NOW = new Date("2026-12-29T14:00:00-04:00");

const event = (start: string, end: string): CalendarEvent => ({
  id: start,
  title: "x",
  start,
  end,
  all_day: false,
  location: null,
  notes: null,
  status: "confirmed",
  busy: true,
  busy_chosen: false,
  source: "user",
  external_id: null,
});

const routine = (start_time: string, end_time: string, days: string[]): Routine => ({
  id: "r",
  title: "x",
  kind: "other",
  days,
  start_time,
  end_time,
  active: true,
  notes: null,
});

test("dates are local and read like a person wrote them", () => {
  // 11 pm here is already tomorrow in UTC.
  expect(isoDate(new Date("2026-12-29T23:00:00-04:00"))).toBe("2026-12-29");
  expect(due("2026-12-29", NOW)).toEqual({ label: "Today", late: false });
  expect(due("2026-12-28", NOW)).toEqual({ label: "Yesterday", late: true });
  expect(due("2027-01-20", NOW).label).toBe("Wed, Jan 20");
  expect(due("2027-12-20", NOW).label).toBe("Dec 20, 2027");
  expect(due("2026-12-29T13:00", NOW).late).toBe(true);
  expect(due("2026-12-30T09:00", NOW).label).toMatch(/^Tomorrow, 9:00/);
  expect(ago("2026-12-29T17:55:00Z", NOW)).toBe("5 min");
  expect(ago("2026-12-27T17:55:00Z", NOW)).toBe("Sun");
  expect([minutes(45), minutes(60), minutes(90)]).toEqual(["45 min", "1 h", "1 h 30 min"]);
});

test("dragging goes in quarters of an hour, and a block keeps its length unless an edge is dragged", () => {
  const at = (hour: number, minute = 0, day = 29) => new Date(2026, 11, day, hour, minute);
  const range = { start: at(9).toISOString(), end: at(10, 30).toISOString() };
  expect(timeAt(at(0), 0.5)).toEqual(at(12));
  expect(timeAt(at(0), -1)).toEqual(at(0));
  // Held at 9:40, let go at 14:07 the next day.
  expect(dragged(range, "all", at(9, 40), at(14, 7, 30))).toEqual({
    start: at(13, 30, 30),
    end: at(15, 0, 30),
  });
  expect(dragged(range, "all", at(9, 40), at(9, 44))).toEqual({ start: at(9), end: at(10, 30) });
  expect(dragged(range, "end", at(10, 30), at(11, 10))).toEqual({ start: at(9), end: at(11, 15) });
  expect(dragged(range, "end", at(10, 30), at(7))).toEqual({ start: at(9), end: at(9, 15) });
  expect(dragged(range, "start", at(9), at(8, 20))).toEqual({ start: at(8, 15), end: at(10, 30) });
  expect(dragged(range, "start", at(9), at(12))).toEqual({ start: at(10, 15), end: at(10, 30) });
});

test("a week starts on Monday", () => {
  expect(isoDate(monday(new Date(2026, 11, 29)))).toBe("2026-12-28");
  expect(isoDate(monday(new Date(2027, 0, 3)))).toBe("2026-12-28"); // a Sunday
});

test("events at the same time share the width, and later ones get it all", () => {
  const day = new Date(2026, 11, 29);
  const events = [
    event("2026-12-29T09:00-04:00", "2026-12-29T10:30-04:00"),
    event("2026-12-29T10:00-04:00", "2026-12-29T11:00-04:00"),
    event("2026-12-29T12:00-04:00", "2026-12-29T18:00-04:00"),
  ];
  expect(place(events, day).map(({ left, width, top, height }) => [left, width, top, height])).toEqual([
    [0, 50, 37.5, 6.25],
    [50, 50, expect.closeTo(41.67, 1), expect.closeTo(4.17, 1)],
    [0, 100, 50, 25],
  ]);
});

test("what goes past midnight shows on both days", () => {
  const party = event("2026-12-31T22:00-04:00", "2027-01-01T02:00-04:00");
  const [eve, day, after] = [31, 32, 33].map((date) => new Date(2026, 11, date)) as [Date, Date, Date];
  expect([eve, day, after].map((date) => eventsOn([party], date).length)).toEqual([1, 1, 0]);
  expect(place([party], day)[0]).toMatchObject({ top: 0, height: expect.closeTo(8.33, 1) });
  // Thursday night's sleep ends on Friday morning.
  const sleep = routine("23:00", "07:00", ["thu"]);
  expect(routinesOn([sleep], eve).map(({ top }) => top)).toEqual([expect.closeTo(95.8, 1)]);
  expect(routinesOn([sleep], day)).toMatchObject([{ top: 0, height: expect.closeTo(29.2, 1) }]);
  expect(routinesOn([sleep], after)).toEqual([]);
});

test("addresses", () => {
  expect(parse("#/work/new-task")).toEqual({ screen: "work", id: "new-task" });
  expect(parse("")).toEqual({ screen: "chats" });
  expect(parse("#/nonsense")).toEqual({ screen: "chats" });
});

test("a live turn is built from events, streamed or not", () => {
  const conversation = "c";
  const events: Event[] = [
    { kind: "turn_started", conversation, text: "hi", source: "cli" },
    { kind: "text_delta", conversation, text: "One mo" },
    { kind: "text_delta", conversation, text: "ment." },
    { kind: "text", conversation, text: "One moment." },
    { kind: "tool_started", conversation, name: "list_work", input: {} },
    { kind: "tool_finished", conversation, name: "list_work", ok: true },
    // A provider that can't stream sends only this.
    { kind: "text", conversation, text: "All done." },
  ];
  expect(events.reduce(reduce, {})[conversation]?.parts).toEqual([
    { kind: "text", text: "One moment.", whole: true },
    { kind: "tool", name: "list_work", input: {}, ok: true },
    { kind: "text", text: "All done.", whole: true },
  ]);
});

test("a finished turn doesn't take a newer one with it", () => {
  const store = new LiveStore();
  const started: Event = { kind: "turn_started", conversation: "c", text: "1", source: "app" };
  store.apply(started);
  const first = store.get().c;
  store.apply({ ...started, text: "2" });
  store.drop("c", first);
  expect(store.get().c?.text).toBe("2");
});
