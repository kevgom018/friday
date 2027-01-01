import { useEffect, useState } from "react";
import { ago, time } from "./format";
import type { CloudStatus } from "./protocol";
import { Approvals } from "./screens/Approvals";
import { Audit } from "./screens/Audit";
import { Restored } from "./screens/Backups";
import { Chats } from "./screens/Chats";
import { Connecting, Offline } from "./screens/Offline";
import { Schedule } from "./screens/Schedule";
import { Settings } from "./screens/Settings";
import { Work } from "./screens/Work";
import { useAppearance } from "./state/appearance";
import { useFriday, useRead } from "./state/friday";
import { useLiveTurns } from "./state/live";
import { go, SCREENS, type Screen, useRoute } from "./state/route";
import { useIsNarrow } from "./state/screen";
import { useSidebar } from "./state/sidebar";
import { Icon } from "./ui/icons";
import { Palette, SCREEN_NAMES } from "./ui/Palette";
import { Action } from "./ui/parts";

export function App() {
  const { connection, phone } = useFriday();
  const [palette, setPalette] = useState(false);
  const [appearance, setAppearance] = useAppearance();
  const [hasSidebar, showSidebar] = useSidebar();
  const { screen, id } = useRoute();
  const isNarrow = useIsNarrow();

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.altKey || event.shiftKey) return;
      const digit = Number(event.key);
      const numbered = Number.isInteger(digit) ? SCREENS[digit - 1] : undefined;
      if (event.key === "k") setPalette((open) => !open);
      else if (event.key === "b") showSidebar((shown) => !shown);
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
  }, [showSidebar]);

  if (connection.state === "lost") return <Offline failure={connection.failure} />;
  if (connection.state === "connecting" && phone) return <Connecting />;
  // For the few milliseconds before the first answer, an empty window beats a flash of text.
  if (connection.state === "connecting")
    return <main className="offline" data-tauri-drag-region aria-busy="true" />;
  return (
    <div className={isNarrow ? "app narrow" : hasSidebar ? "app" : "app no-sidebar"}>
      {!isNarrow && (
        <>
          <SidebarButton isShown={hasSidebar} onPress={() => showSidebar(!hasSidebar)} />
          <Sidebar isShown={hasSidebar} current={screen} onSearch={() => setPalette(true)} />
        </>
      )}
      <main>
        {connection.state === "reconnecting" && (
          <p className="reconnecting" role="status">
            Reconnecting…
          </p>
        )}
        <UpdatedBanner />
        <SetupBanner />
        {screen === "chats" && <Chats id={id} />}
        {screen === "work" && <Work id={id} />}
        {screen === "schedule" && <Schedule />}
        {screen === "approvals" && <Approvals />}
        {screen === "audit" && <Audit />}
        {screen === "settings" && <Settings appearance={appearance} onAppearance={setAppearance} />}
      </main>
      {isNarrow && <Tabs current={screen} />}
      <Restored />
      {palette && <Palette onClose={() => setPalette(false)} />}
    </div>
  );
}

/** How many approvals wait for an answer. */
function useWaiting(): number {
  return useRead({ type: "list_approvals" }, "approvals").data?.items.length ?? 0;
}

/** Five is what fits under a thumb, so the audit log is in Settings. */
const TABS = [
  { screen: "chats", label: "Chats" },
  { screen: "work", label: "Work" },
  { screen: "schedule", label: "Schedule" },
  { screen: "approvals", label: "Approvals" },
  { screen: "settings", label: "Settings" },
] as const satisfies { screen: Screen; label: string }[];

/** The sidebar of a phone. */
function Tabs({ current }: { current: Screen }) {
  const waiting = useWaiting();
  const shown = current === "audit" ? "settings" : current;
  return (
    <nav className="tabs" aria-label="Main">
      {TABS.map(({ screen, label }) => (
        <a key={screen} href={`#/${screen}`} aria-current={screen === shown ? "page" : undefined}>
          <Icon name={screen} />
          {label}
          {screen === "approvals" && waiting > 0 && (
            <span className="count">
              <span aria-hidden="true">{waiting}</span>
              <span className="visually-hidden">, {waiting} waiting</span>
            </span>
          )}
        </a>
      ))}
    </nav>
  );
}

/** Stays in the same place, beside the window's own buttons, whether the sidebar shows or not. */
function SidebarButton({ isShown, onPress }: { isShown: boolean; onPress: () => void }) {
  // Friday may be waiting for the user, so hiding the sidebar must not hide that.
  const waiting = useWaiting();
  const isNeeded = !isShown && waiting > 0;
  const label = isShown ? "Hide sidebar" : "Show sidebar";
  return (
    <button
      type="button"
      className="icon-action sidebar-button"
      aria-label={isNeeded ? `${label}, ${waiting} waiting for approval` : label}
      aria-expanded={isShown}
      title={`${label} (⌘B)`}
      onClick={onPress}
    >
      <Icon name="sidebar" />
      {isNeeded && <span className="count">{waiting}</span>}
    </button>
  );
}

type SidebarProps = { isShown: boolean; current: Screen; onSearch: () => void };

function Sidebar({ isShown, current, onSearch }: SidebarProps) {
  const { live } = useFriday();
  const running = Object.keys(useLiveTurns(live)).length;
  const waiting = useWaiting();
  return (
    // Hidden, it's still there so that it can slide, but nothing can reach it.
    <aside className="sidebar" inert={!isShown} aria-hidden={!isShown} data-tauri-drag-region>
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

/** Only when there's something to know. A phone is told even less. */
function CloudLine({ cloud }: { cloud: CloudStatus }) {
  const { state, waiting, problem, room } = cloud;
  const isBehind = waiting > 0 && (problem !== undefined || room === "full");
  const isNearlyFull = room === "nearly_full" || room === "full";
  const line =
    state === "taken"
      ? "Another computer has taken over: you can only look here"
      : state === "asks"
        ? "The cloud copy waits for your decision"
        : state === "off"
          ? undefined
          : isBehind
            ? "The cloud copy is behind"
            : problem
              ? "The cloud copy can’t be reached"
              : isNearlyFull
                ? "The cloud copy is nearly full"
                : undefined;
  return line ? (
    <p className="hint" title={problem}>
      {line}
    </p>
  ) : null;
}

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
      {data.unreachable && (
        <p className="hint">
          On this computer, until <span className="mono">{data.unreachable}</span> can be reached again
        </p>
      )}
      {data.used_up?.map(({ model, until }) => (
        <p className="hint used-up" key={model}>
          <span className="mono">{model}</span> is used up until {time(new Date(until))}
        </p>
      ))}
      {data.planning?.reviewed_at && (
        <p className="hint">
          Plan checked <time dateTime={data.planning.reviewed_at}>{ago(data.planning.reviewed_at)}</time>
        </p>
      )}
      {data.backup?.problem && (
        <p className="hint" title={data.backup.problem}>
          The last backup didn’t work
        </p>
      )}
      {data.backup?.nightly && data.backup.made_at && (
        <p className="hint">
          Backed up <time dateTime={data.backup.made_at}>{ago(data.backup.made_at)}</time>
        </p>
      )}
      {data.cloud && <CloudLine cloud={data.cloud} />}
      {data.planning?.problem && (
        <p className="hint" title={data.planning.problem}>
          Suggestions are waiting for the model
        </p>
      )}
    </section>
  );
}

/** An old page may lack what's new, so it says so. It doesn't reload by itself: the user may be typing. */
function UpdatedBanner() {
  const { connection, phone } = useFriday();
  const [isOutdated, setOutdated] = useState(false);
  useEffect(() => {
    // Friday can only have been updated while there was no connection. Each one is a new object, so
    // that this also sees one that was back at once.
    if (connection.state === "connected") phone?.isOutdated().then(setOutdated, () => {});
  }, [connection, phone]);
  if (!isOutdated) return null;
  return (
    <div className="banner" role="status">
      <p>Friday was updated.</p>
      <Action onPress={() => window.location.reload()}>Reload</Action>
    </div>
  );
}

/** Without a working provider the rest of the app still works, so this doesn't block it. */
function SetupBanner() {
  const { host } = useFriday();
  const { data } = useRead({ type: "status" }, "status");
  if (data?.state !== "needs_setup") return null;
  return (
    <div className="banner" role="alert">
      <p>
        <strong>Friday can’t answer yet.</strong> {data.problem}
      </p>
      {host && <a href="#/settings">Open Settings</a>}
    </div>
  );
}
