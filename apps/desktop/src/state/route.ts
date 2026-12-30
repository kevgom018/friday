// Which screen is open, kept in the address (`#/chats/<id>`) so a reload stays put.

import { useSyncExternalStore } from "react";

export const SCREENS = ["chats", "work", "schedule", "approvals", "audit", "settings"] as const;
export type Screen = (typeof SCREENS)[number];
export type Route = { screen: Screen; id?: string };

export function parse(hash: string): Route {
  const [name, id] = hash.replace(/^#\/?/, "").split("/");
  const screen = SCREENS.find((screen) => screen === name) ?? "chats";
  return id ? { screen, id } : { screen };
}

export function go(screen: Screen, id?: string) {
  window.location.hash = id ? `/${screen}/${id}` : `/${screen}`;
}

function listen(listener: () => void) {
  window.addEventListener("hashchange", listener);
  return () => window.removeEventListener("hashchange", listener);
}

export function useRoute(): Route {
  return parse(useSyncExternalStore(listen, () => window.location.hash));
}
