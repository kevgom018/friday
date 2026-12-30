// The few icons the app needs, drawn on a 20×20 grid. Always next to a label, or inside a
// button that has one, so screen readers skip them.

const PATHS = {
  chats: "M4 4.5h12a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1H9l-4 3v-3H4a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1Z",
  work: "M3.5 4h3.7v12H3.5zM8.6 4h3.7v7.5H8.6zM13.7 4h2.8v9.5h-2.8z",
  schedule: "M4 5h12v11H4zM4 8.5h12M7 3v3.5M13 3v3.5",
  approvals: "M10 3 4 5.2v4.3c0 3.7 2.5 6.2 6 7.5 3.5-1.3 6-3.8 6-7.5V5.2ZM7.4 10l1.9 1.9 3.4-3.6",
  audit: "M5 4.5h10M5 8.2h10M5 11.9h6.5M5 15.6h4",
  settings: "M3.5 6.5h7M14.5 6.5h2M3.5 13.5h2M9.5 13.5h7M12.5 4.5v4M7.5 11.5v4",
  plus: "M10 4.5v11M4.5 10h11",
  search: "M9 14A5 5 0 1 0 9 4a5 5 0 0 0 0 10ZM12.7 12.7 16.5 16.5",
  send: "M10 16V4.5M5 9.2l5-4.9 5 4.9",
  stop: "M6 6h8v8H6z",
  more: "M4.9 10h.2M9.9 10h.2M14.9 10h.2",
  check: "m4.5 10.5 3.7 3.7 7.3-8",
  previous: "m12 5-5 5 5 5",
  next: "m8 5 5 5-5 5",
  down: "m5.5 8 4.5 4.5L14.5 8",
  tool: "m5 6 3.5 4L5 14M10 14h5",
  sidebar: "M4 4.5h12a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1ZM8 4.5v11",
  close: "m5.5 5.5 9 9M14.5 5.5l-9 9",
} as const;

export type IconName = keyof typeof PATHS;

export function Icon({ name }: { name: IconName }) {
  return (
    <svg className="icon" viewBox="0 0 20 20" aria-hidden="true" data-icon={name}>
      <path d={PATHS[name]} />
    </svg>
  );
}
