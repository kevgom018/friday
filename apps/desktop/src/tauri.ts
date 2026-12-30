// Transport and Host by way of the app's Rust side (src-tauri/src/commands.rs).

import { Channel, invoke } from "@tauri-apps/api/core";
import type { DaemonMessage, Event } from "./protocol";
import { type Host, type Transport, toFailure } from "./transport";

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (thrown) {
    throw toFailure(thrown);
  }
}

export const transport: Transport = {
  request: (message) => call<DaemonMessage>("request", { message }),
  chat: (message, onMessage) => call("chat", { message, onMessage: new Channel(onMessage) }),
  subscribe: (onEvent) => call("subscribe", { onEvent: new Channel<Event | null>(onEvent) }),
};

export const host: Host = {
  saveKey: (provider, key) => call("save_key", { provider, key }),
  removeKey: (provider) => call("remove_key", { provider }),
  startDaemon: () => call("start_daemon"),
  openLink: (url) => call("open_link", { url }),
};
