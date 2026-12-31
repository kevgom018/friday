// What this phone does for itself: getting its own access. The token is a cookie that no script can
// read, so there's nothing to keep here.

import { Failure, type Phone } from "../src/transport";

const isIos = "standalone" in navigator;

const PROBLEMS: Record<string, string> = {
  wrong: "That isn’t the code. Compare it with the one on your computer.",
  over: "That code doesn’t work any more. Get a new one on your computer.",
};

export const phone: Phone = {
  isInstalled:
    // Only iOS keeps the two apart.
    !isIos || (navigator as { standalone?: boolean }).standalone === true,
  async pair(code) {
    const answer = await fetch("/pair", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ code }),
    }).catch(() => undefined);
    if (answer?.ok) return;
    const why = answer?.status === 403 ? (await answer.json().catch(() => ({}))).problem : undefined;
    throw new Failure("failed", PROBLEMS[why] ?? "Friday’s computer can’t be reached. Try again.");
  },
};
