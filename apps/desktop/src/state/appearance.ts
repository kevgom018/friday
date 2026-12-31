// Dark, light, or whatever the system uses. Remembered on this computer only.

import { useEffect, useState } from "react";

export const APPEARANCES = ["dark", "light", "system"] as const;
export type Appearance = (typeof APPEARANCES)[number];

const KEY = "friday.appearance";

function saved(): Appearance {
  return APPEARANCES.find((appearance) => appearance === localStorage.getItem(KEY)) ?? "dark";
}

function show(appearance: Appearance) {
  const page = document.documentElement;
  page.dataset.appearance = appearance;
  // A phone paints its own bar in this color.
  const bar = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]');
  if (bar) bar.content = getComputedStyle(page).getPropertyValue("--bg");
}

/** Before the first paint, so the window never flashes the wrong color. */
export const showSavedAppearance = () => show(saved());

export function useAppearance() {
  const [appearance, setAppearance] = useState(saved);
  useEffect(() => {
    localStorage.setItem(KEY, appearance);
    show(appearance);
  }, [appearance]);
  return [appearance, setAppearance] as const;
}
