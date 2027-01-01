// The interface's only way to Friday. The screens know this file and not Tauri, so the same
// screens can run elsewhere later by writing another Transport (docs/decisions/0019).

import type { ClientMessage, DaemonMessage, Event } from "./protocol";

/** What went wrong: the first three as `src-tauri/src/daemon.rs` reports them, the others only on a
 * phone. */
export type FailureKind = "not_running" | "wrong_version" | "failed" | "unreachable" | "not_paired";

export class Failure extends Error {
  readonly kind: FailureKind;
  constructor(kind: FailureKind, message: string) {
    super(message);
    this.kind = kind;
  }
}

/** Anything thrown, as a Failure. */
export function toFailure(thrown: unknown): Failure {
  if (thrown instanceof Failure) return thrown;
  if (typeof thrown === "object" && thrown !== null && "kind" in thrown && "message" in thrown) {
    return new Failure(thrown.kind as FailureKind, String(thrown.message));
  }
  return new Failure("failed", thrown instanceof Error ? thrown.message : String(thrown));
}

/** The messages that get one reply. */
export type Request = Exclude<ClientMessage, { type: "chat" } | { type: "subscribe" }>;
export type Chat = Extract<ClientMessage, { type: "chat" }>;

export interface Transport {
  request(message: Request): Promise<DaemonMessage>;
  /** Runs a turn; resolves when it's over. */
  chat(message: Chat, onMessage: (message: DaemonMessage) => void): Promise<void>;
  /** Resolves once events are flowing. After that, `onLost` says that the connection is gone, and why. */
  subscribe(onEvent: (event: Event) => void, onLost: (failure: Failure) => void): Promise<void>;
}

/** What only a paired device does for itself (docs/decisions/0043). The app on the computer has no
 * `Phone`, and a phone has no `Host`. */
export interface Phone {
  /** Whether it was opened from the Home Screen. A browser's tab has a pairing of its own. */
  isInstalled: boolean;
  /** Trades the code that the computer shows for this device's own access. */
  pair(code: string): Promise<void>;
  /** Whether Friday was updated after this page was opened. */
  isOutdated(): Promise<boolean>;
  notifications: Notifications;
}

export interface Notifications {
  /** `refused` by the user, in what iOS asked them or in its settings. */
  state(): Promise<"on" | "off" | "refused" | "unsupported">;
  /** Only right after a tap: iOS asks the user then. The first notification comes at once. */
  turnOn(): Promise<void>;
  turnOff(): Promise<void>;
}

/** What's in a backup that was opened. */
export type BackupSummary = {
  made_at: string;
  conversations: number;
  tasks: number;
  events: number;
  /** Without them, the current ones stay. */
  has_settings: boolean;
};

/** What only the computer Friday runs on can do. A client elsewhere won't have it. */
export interface Host {
  saveKey(provider: string, key: string): Promise<void>;
  /** Returns whether there was a key. */
  removeKey(provider: string): Promise<boolean>;
  /** Opens Moodle's own sign-in page in the browser. */
  beginSignIn(): Promise<void>;
  /** Saves what that page ended with in the keychain. Connecting comes after. */
  finishSignIn(pasted: string): Promise<void>;
  /** Saves the link to a calendar published in Outlook in the keychain. Connecting comes after. */
  saveCalendarLink(link: string): Promise<void>;
  /** Whether the keychain has the client the user created for this account. */
  hasClient(account: string): Promise<boolean>;
  /** Signs in to an account in the browser, and waits until the user has. */
  signIn(account: string, client: { id: string; secret: string | null } | null): Promise<void>;
  cancelSignIn(): Promise<void>;
  /** Saves what backups are encrypted with, typed twice, in the keychain. */
  savePassphrase(passphrase: string, again: string): Promise<void>;
  /** The script that prepares a Supabase project, with what tells whether this password, typed twice, is
   * right. */
  cloudScript(password: string, again: string): Promise<string>;
  /** Saves the passphrase of a cloud copy to take over. Without one, forgets it. */
  cloudPassphrase(passphrase?: string): Promise<void>;
  /** Opens a backup to look at: a file, or the name of one in the folder. Changes nothing. */
  openBackup(file: string, passphrase: string): Promise<BackupSummary>;
  /** Puts the opened one in place. Returns the folder with what was there before. */
  restoreBackup(): Promise<string>;
  closeBackup(): Promise<void>;
  startDaemon(): Promise<void>;
  openLink(url: string): Promise<void>;
}
