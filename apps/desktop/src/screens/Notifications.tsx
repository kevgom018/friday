import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useChange, useFriday } from "../state/friday";
import { Action, Problem, Toggle } from "../ui/parts";

const KEY = ["notifications"];

/** Whether this phone is told when Friday needs the user. Only a phone has this (docs/decisions/0044). */
function useNotifications() {
  const { phone, connection } = useFriday();
  const queries = useQueryClient();
  const { busy, error, run } = useChange();
  const notifications = phone?.notifications;
  // The user may have been in iOS's settings.
  const { data: state, error: unknown } = useQuery({
    queryKey: KEY,
    queryFn: () => notifications?.state() ?? "unsupported",
    enabled: notifications !== undefined && connection.state === "connected",
    refetchOnWindowFocus: "always",
  });
  const change = async (on: boolean) => {
    await run(async () => (on ? notifications?.turnOn() : notifications?.turnOff()));
    await queries.invalidateQueries({ queryKey: KEY });
  };
  return { state, busy, error: error ?? unknown?.message, change };
}

export function Notifications() {
  const { state, busy, error, change } = useNotifications();
  return (
    <section className="panel" aria-labelledby="notifications">
      <h2 id="notifications">Notifications</h2>
      {state === "unsupported" ? (
        <p className="hint">
          They need iOS 18.4 or later, and Friday opened from the Home Screen. Approvals wait for you either
          way.
        </p>
      ) : (
        <>
          <Toggle
            isSelected={state === "on"}
            isDisabled={busy || (state !== "on" && state !== "off")}
            onChange={(on) => void change(on)}
          >
            Tell me when Friday needs an approval
          </Toggle>
          <p className="hint">
            {state === "refused"
              ? "iOS doesn’t allow it. Turn on notifications for Friday in the iPhone’s Settings → Notifications."
              : "It comes if you haven’t answered after a moment, and doesn’t say what it’s about."}
          </p>
        </>
      )}
      <Problem>{error}</Problem>
    </section>
  );
}

/** Where the user would miss them. */
export function NotificationsOffer() {
  const { state, busy, error, change } = useNotifications();
  if (state !== "off") return null;
  return (
    <div className="offer">
      <p>Friday can tell you on this phone when something waits here.</p>
      <Action isDisabled={busy} onPress={() => void change(true)}>
        Turn on notifications
      </Action>
      <Problem>{error}</Problem>
    </div>
  );
}
