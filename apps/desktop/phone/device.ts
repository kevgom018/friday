// What this phone does for itself: getting its own access. The token is a cookie that no script can
// read, so there's nothing to keep here.

import { Failure, type Phone } from "../src/transport";
import { notifications } from "./notifications";

const isIos = "standalone" in navigator;

const PROBLEMS: Record<string, string> = {
  wrong: "That isn’t the code. Compare it with the one on your computer.",
  over: "That code doesn’t work any more. Get a new one on your computer.",
};

/** The files that a page is made of. Their names change with their contents. */
const partsOf = (html: string) => (html.match(/\/assets\/[\w.-]+/g) ?? []).sort().join();

/** As it was opened. */
const parts = partsOf(document.head.innerHTML + document.body.innerHTML);

export const phone: Phone = {
  notifications,
  isInstalled:
    // Only iOS keeps the two apart.
    !isIos || (navigator as { standalone?: boolean }).standalone === true,
  async isOutdated() {
    const now = await fetch("/", { cache: "no-store" }).catch(() => undefined);
    return now?.ok === true && partsOf(await now.text()) !== parts;
  },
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
