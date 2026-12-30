import { useEffect, useState } from "react";
import { Approvals } from "./screens/Approvals";
import { Audit } from "./screens/Audit";
import { Chats } from "./screens/Chats";
import { Offline } from "./screens/Offline";
import { Schedule } from "./screens/Schedule";
import { Settings } from "./screens/Settings";
import { Work } from "./screens/Work";
import { useAppearance } from "./state/appearance";
import { useFriday, useRead } from "./state/friday";
import { useLiveTurns } from "./state/live";
import { go, SCREENS, type Screen, useRoute } from "./state/route";
import { Icon } from "./ui/icons";
import { Palette, SCREEN_NAMES } from "./ui/Palette";

export function App() {
  const { connection } = useFriday();
  const [palette, setPalette] = useState(false);
  const [appearance, setAppearance] = useAppearance();
  const { screen, id } = useRoute();
  const isConnected = connection.state === "connected";

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.altKey || event.shiftKey) return;
      const digit = Number(event.key);
      const numbered = Number.isInteger(digit) ? SCREENS[digit - 1] : undefined;
      if (event.key === "k") setPalette((open) => !open);
      else if (event.key === "n") {
        setPalette(false);
        go("chats");
      } else if (event.key === ",") go("settings");
      else if (numbered) go(numbered);
      else return;
      event.preventDefault();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  if (connection.state === "lost") return <Offline failure={connection.failure} />;
  // For the few milliseconds before the first answer, an empty window beats a flash of text.
  if (!isConnected) return <main className="offline" data-tauri-drag-region aria-busy="true" />;
  return (
    <div className="app">
      <Sidebar current={screen} onSearch={() => setPalette(true)} />
      <main>
        <SetupBanner />
        {screen === "chats" && <Chats id={id} />}
        {screen === "work" && <Work id={id} />}
        {screen === "schedule" && <Schedule />}
        {screen === "approvals" && <Approvals />}
        {screen === "audit" && <Audit />}
        {screen === "settings" && <Settings appearance={appearance} onAppearance={setAppearance} />}
      </main>
      {palette && <Palette onClose={() => setPalette(false)} />}
    </div>
  );
}

function Sidebar({ current, onSearch }: { current: Screen; onSearch: () => void }) {
  const { live } = useFriday();
  const running = Object.keys(useLiveTurns(live)).length;
  const waiting = useRead({ type: "list_approvals" }, "approvals").data?.items.length ?? 0;
  return (
    <aside className="sidebar" data-tauri-drag-region>
      <p className="wordmark" data-tauri-drag-region>
        <span className={`orb ${running ? "busy" : ""}`} />
        Friday
      </p>
      <button type="button" className="search-button" onClick={onSearch}>
        <Icon name="search" />
        Go to or ask
        <kbd>⌘K</kbd>
      </button>
      <nav aria-label="Main">
        {SCREENS.map((screen) => (
          <a key={screen} href={`#/${screen}`} aria-current={screen === current ? "page" : undefined}>
            <Icon name={screen} />
            {SCREEN_NAMES[screen]}
            {screen === "approvals" && waiting > 0 && (
              <span className="count">
                <span aria-hidden="true">{waiting}</span>
                <span className="visually-hidden">, {waiting} waiting</span>
              </span>
            )}
          </a>
        ))}
      </nav>
      <StatusLine />
    </aside>
  );
}

const STATES = { ready: "Ready", loading: "Starting…", needs_setup: "Needs setup" } as const;

function StatusLine() {
  const { data } = useRead({ type: "status" }, "status");
  if (!data) return null;
  return (
    <section className="status" role="status" aria-label="Friday’s status">
      <p>
        <span className={`dot ${data.state}`} />
        {STATES[data.state]}
      </p>
      <p className="mono hint" title={`${data.provider}, ${data.model}`}>
        {data.model}
      </p>
      <p className="mono hint">
        {data.provider} · fridayd {data.version}
      </p>
    </section>
  );
}

/** Without a working provider the rest of the app still works, so this doesn't block it. */
function SetupBanner() {
  const { data } = useRead({ type: "status" }, "status");
  if (data?.state !== "needs_setup") return null;
  return (
    <div className="banner" role="alert">
      <p>
        <strong>Friday can’t answer yet.</strong> {data.problem}
      </p>
      <a href="#/settings">Open Settings</a>
    </div>
  );
}
