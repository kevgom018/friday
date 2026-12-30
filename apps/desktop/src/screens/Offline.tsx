// Shown instead of the app when there's no fridayd to talk to.

import { useChange, useFriday } from "../state/friday";
import type { Failure } from "../transport";
import { Action, Problem } from "../ui/parts";

export function Offline({ failure }: { failure: Failure }) {
  const { host } = useFriday();
  const { busy, error, run } = useChange();
  const isStopped = failure.kind === "not_running";
  return (
    <main className="offline" data-tauri-drag-region>
      <div className="offline-body">
        <span className="orb asleep" />
        <h1>{isStopped ? "Friday isn’t running" : "Friday can’t connect"}</h1>
        {isStopped ? (
          <p>
            <code>fridayd</code> is the program that does the thinking and keeps your data. This window
            connects by itself as soon as it’s up.
          </p>
        ) : (
          <p>{failure.message}</p>
        )}
        {isStopped && host && (
          <Action tone="primary" isDisabled={busy} onPress={() => run(() => host.startDaemon())}>
            {busy ? "Starting…" : "Start Friday"}
          </Action>
        )}
        <Problem>{error}</Problem>
      </div>
    </main>
  );
}
