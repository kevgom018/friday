// Dates and times the way the user's computer writes them.

const MINUTE = 60_000;
const DAY = 86_400_000;

/** Midnight at the start of a day, local time. */
export function startOfDay(date: Date): Date {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate());
}

export function addDays(date: Date, days: number): Date {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate() + days);
}

/** `YYYY-MM-DD`, local. (`toISOString` would give the day in London.) */
export function isoDate(date: Date): string {
  const two = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
}

/** Reads `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM` as local time. */
export function localDate(text: string): Date {
  return new Date(text.length === 10 ? `${text}T00:00` : text);
}

export function time(date: Date): string {
  return date.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
}

/** "just now", "5 min", "14:30", "Tue", "Dec 3". */
export function ago(iso: string, now = new Date()): string {
  const date = new Date(iso);
  const passed = now.getTime() - date.getTime();
  if (passed < MINUTE) return "just now";
  if (passed < 60 * MINUTE) return `${Math.floor(passed / MINUTE)} min`;
  if (startOfDay(date).getTime() === startOfDay(now).getTime()) return time(date);
  if (passed < 6 * DAY) return date.toLocaleDateString(undefined, { weekday: "short" });
  const sameYear = date.getFullYear() === now.getFullYear();
  return date.toLocaleDateString(undefined, {
    month: "short",
    day: "numeric",
    year: sameYear ? undefined : "numeric",
  });
}

/** "Today", "Tomorrow", "Fri, Jan 15", with the time if there is one. */
export function due(text: string, now = new Date()): { label: string; late: boolean } {
  const date = localDate(text);
  const hasTime = text.length > 10;
  // Rounded: a day is 23 or 25 hours long when the clocks change.
  const days = Math.round((startOfDay(date).getTime() - startOfDay(now).getTime()) / DAY);
  const names: Record<number, string> = { [-1]: "Yesterday", 0: "Today", 1: "Tomorrow" };
  // Half a year away or more, the day of the week says little and the year a lot.
  const far = Math.abs(days) > 180;
  const parts = far ? ({ year: "numeric" } as const) : ({ weekday: "short" } as const);
  const day = names[days] ?? date.toLocaleDateString(undefined, { ...parts, month: "short", day: "numeric" });
  return {
    label: hasTime ? `${day}, ${time(date)}` : day,
    late: hasTime ? date.getTime() < now.getTime() : days < 0,
  };
}

export function minutes(total: number): string {
  const hours = Math.floor(total / 60);
  const rest = total % 60;
  return [hours && `${hours} h`, rest && `${rest} min`].filter(Boolean).join(" ") || "0 min";
}

/** A conversation has no title until its first turn is saved, and soon after that the model names
 * it. Until then, the question that's being answered says best what it's about. */
export function titleOf(summary: { title: string | null }, asked?: string): string {
  return summary.title ?? (asked || "(empty)");
}

/** `save_task` → "Save task", and an integration's `weather__get_forecast` → "Weather: get forecast". */
export function words(name: string): string {
  const spaced = name.replace("__", ": ").replaceAll("_", " ");
  return spaced.charAt(0).toUpperCase() + spaced.slice(1);
}
