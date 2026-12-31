// Shown instead of the app when there's no fridayd to talk to.

import { useChange, useFriday } from "../state/friday";
import type { Failure } from "../transport";
import { Action, Problem } from "../ui/parts";
import { Pairing } from "./Pairing";

export function Offline({ failure }: { failure: Failure }) {
  const { host, phone, retry } = useFriday();
  const { busy, error, run } = useChange();
  if (phone && failure.kind === "not_paired") return <Pairing phone={phone} />;
  if (phone && failure.kind === "unreachable") return <Unreachable onRetry={retry} />;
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

function Unreachable({ onRetry }: { onRetry: () => void }) {
  return (
    <main className="offline">
      <div className="offline-body">
        <span className="orb asleep" />
        <h1>Your Mac can’t be reached</h1>
        <p>Friday lives there. This connects by itself as soon as it can. If it doesn’t:</p>
        <ul className="steps">
          <li>Open Tailscale on this phone, and check that it’s connected.</li>
          <li>Check that the Mac is on, awake, online and signed in.</li>
          <li>On the Mac, Friday’s Settings → Devices says whether remote access works.</li>
        </ul>
        <Action onPress={onRetry}>Try now</Action>
      </div>
    </main>
  );
}
