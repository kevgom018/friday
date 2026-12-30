// Whether the sidebar is shown. Remembered on this computer only.

import { useEffect, useState } from "react";

const KEY = "friday.sidebar";

export function useSidebar() {
  const [isShown, setShown] = useState(() => localStorage.getItem(KEY) !== "hidden");
  useEffect(() => localStorage.setItem(KEY, isShown ? "shown" : "hidden"), [isShown]);
  return [isShown, setShown] as const;
}
