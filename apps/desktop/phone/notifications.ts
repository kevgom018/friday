// Asking iOS for notifications, and telling Friday where to send them. The push service is given by the
// phone's maker. A notification in WebKit's "declarative" form is shown without any code of ours, so
// the service worker has nothing to do with it.

import { Failure, type Notifications } from "../src/transport";

/** `window.pushManager` is newer than TypeScript's list of what browsers have. In a tab of Safari on
 * iOS there's no `Notification`. */
const manager = "Notification" in window ? (window as { pushManager?: PushManager }).pushManager : undefined;

type Offer = { key: string; address: string | null };

async function call(method: "GET" | "PUT" | "DELETE", body?: unknown): Promise<unknown> {
  const answer = await fetch("/push", {
    method,
    headers: { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  }).catch(() => undefined);
  const said = await answer?.json().catch(() => undefined);
  if (answer?.ok) return said;
  throw new Failure("failed", said?.problem ?? "Friday’s computer can’t be reached. Try again.");
}

const offer = async () => (await call("GET")) as Offer;

const text = (bytes: ArrayBuffer | null | undefined) =>
  btoa(String.fromCharCode(...new Uint8Array(bytes ?? new ArrayBuffer())))
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replaceAll("=", "");

export const notifications: Notifications = {
  async state() {
    if (!manager) return "unsupported";
    if (Notification.permission === "denied") return "refused";
    const [{ key, address }, subscription] = await Promise.all([offer(), manager.getSubscription()]);
    const isOn =
      Notification.permission === "granted" &&
      subscription?.endpoint === address &&
      text(subscription?.options.applicationServerKey) === key;
    return isOn ? "on" : "off";
  },
  async turnOn() {
    if (!manager) throw new Failure("failed", "This phone doesn’t have what this needs.");
    // First, because iOS asks only right after a tap.
    if ((await Notification.requestPermission()) !== "granted")
      throw new Failure("failed", "iOS doesn’t allow it. You can change that in Settings → Notifications.");
    const { key } = await offer();
    // An old one may be for another key.
    await (await manager.getSubscription())?.unsubscribe();
    const subscription = await manager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
    const { endpoint, keys } = subscription.toJSON();
    try {
      await call("PUT", { endpoint, keys });
    } catch (problem) {
      await subscription.unsubscribe();
      throw problem;
    }
  },
  async turnOff() {
    await call("DELETE");
    await (await manager?.getSubscription())?.unsubscribe();
  },
};
