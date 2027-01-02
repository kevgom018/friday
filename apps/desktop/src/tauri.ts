// Transport and Host by way of the app's Rust side (src-tauri/src/commands.rs).

import { Channel, invoke } from "@tauri-apps/api/core";
import type { DaemonMessage, Event } from "./protocol";
import { Failure, type Host, type Transport, toFailure } from "./transport";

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
  subscribe: (onEvent, onLost) =>
    call("subscribe", {
      // `null` when fridayd is gone.
      onEvent: new Channel<Event | null>((event) =>
        event ? onEvent(event) : onLost(new Failure("not_running", "fridayd stopped")),
      ),
    }),
};

export const host: Host = {
  saveKey: (provider, key) => call("save_key", { provider, key }),
  removeKey: (provider) => call("remove_key", { provider }),
  beginSignIn: () => call("begin_sign_in"),
  finishSignIn: (pasted) => call("finish_sign_in", { pasted }),
  saveCalendarLink: (link) => call("save_calendar_link", { link }),
  hasClient: (account) => call("has_client", { account }),
  signIn: (account, client) => call("sign_in", { account, client }),
  cancelSignIn: () => call("cancel_sign_in"),
  savePassphrase: (passphrase, again) => call("save_passphrase", { passphrase, again }),
  cloudScript: (password, again) => call("cloud_script", { password, again }),
  cloudPassphrase: (passphrase) => call("cloud_passphrase", { passphrase }),
  openBackup: (file, passphrase) => call("open_backup", { file, passphrase }),
  restoreBackup: () => call("restore_backup"),
  closeBackup: () => call("close_backup"),
  startDaemon: () => call("start_daemon"),
  openLink: (url) => call("open_link", { url }),
};
