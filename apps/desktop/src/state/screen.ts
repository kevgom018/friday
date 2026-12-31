// What kind of screen this is. The app on the computer is never narrow (its window has a smallest size).

import { useSyncExternalStore } from "react";

function useMedia(query: string): boolean {
  return useSyncExternalStore(
    (onChange) => {
      const media = window.matchMedia?.(query);
      media?.addEventListener("change", onChange);
      return () => media?.removeEventListener("change", onChange);
    },
    () => window.matchMedia?.(query).matches ?? false,
  );
}

/** One thing at a time, with the screens in a bar at the bottom. The same width is in styles.css. */
export const useIsNarrow = () => useMedia("(max-width: 700px)");

/** Fingers, and a keyboard that covers half the screen. */
export const useIsTouch = () => useMedia("(pointer: coarse)");
