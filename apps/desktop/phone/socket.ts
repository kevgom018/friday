// Transport over the one WebSocket that a phone has (docs/ipc-protocol.md, "From a paired device").
// Every request, turn and subscription gets a lane of it, which does what a connection of its own does
// on the computer.

import { type DaemonMessage, type Event, PROTOCOL_VERSION } from "../src/protocol";
import { type Chat, Failure, type Request, type Transport } from "../src/transport";

/** The computer allows a few more. */
const MOST_LANES = 28;
/** For an answer to "are you there?". Over a slow network it takes a second or two. */
const PATIENCE_MS = 10_000;
/** After it was in the pocket, a dead connection should be noticed sooner. */
const PROBE_PATIENCE_MS = 4_000;
/** Silent for this long, the connection is tried out. */
const SILENCE_MS = 25_000;

/** Why the computer closed the connection. */
const REVOKED = 4001;
const TURNED_OFF = 4002;

type Lane = { onMessage: (message: DaemonMessage) => void; onLost: (failure: Failure) => void };

const unreachable = () =>
  new Failure(
    "unreachable",
    "The connection was lost, so this may have been done or not. Look before you do it again.",
  );
const notPaired = () => new Failure("not_paired", "This device isn’t paired with Friday.");

export class SocketTransport implements Transport {
  #socket: WebSocket | undefined;
  #lanes = new Map<number, Lane>();
  #free: number[] = [];
  #next = 1;
  /** Requests that wait for a lane. */
  #waiting: (() => void)[] = [];
  #heard = 0;

  constructor() {
    // iOS stops the page when it's not in front, and often doesn't say that the connection died.
    document.addEventListener("visibilitychange", () => this.#probe());
    window.addEventListener("online", () => this.#probe());
    setInterval(() => {
      if (Date.now() - this.#heard > SILENCE_MS) this.#probe();
    }, SILENCE_MS / 2);
  }

  async request(message: Request): Promise<DaemonMessage> {
    const reply = await this.#ask(message);
    if (reply.type === "error") throw new Failure("failed", reply.message);
    return reply;
  }

  async chat(message: Chat, onMessage: (message: DaemonMessage) => void): Promise<void> {
    const lane = await this.#take();
    await new Promise<void>((resolve, reject) => {
      this.#send(lane, message, {
        onMessage: (message) => {
          onMessage(message);
          if (!["done", "cancelled", "already_started", "error"].includes(message.type)) return;
          this.#release(lane);
          resolve();
        },
        onLost: reject,
      });
    });
  }

  async subscribe(onEvent: (event: Event) => void, onLost: (failure: Failure) => void): Promise<void> {
    await this.#connect();
    const lane = await this.#take();
    await new Promise<void>((resolve, reject) => {
      let isOn = false;
      this.#send(
        lane,
        { type: "subscribe" },
        {
          onMessage: (message) => {
            if (message.type === "event") return onEvent(message.event);
            if (message.type !== "ok")
              return reject(new Failure("failed", "Friday can’t send what happens."));
            isOn = true;
            resolve();
          },
          onLost: (failure) => (isOn ? onLost(failure) : reject(failure)),
        },
      );
    });
  }

  /** Whether the computer is there and still knows this device, and then the WebSocket. A page isn't told
   * why a WebSocket was refused, so it has to ask first. */
  async #connect() {
    this.#hangUp();
    const answer = await fetch("/session", {
      cache: "no-store",
      signal: AbortSignal.timeout(PATIENCE_MS),
    }).catch(() => undefined);
    if (answer?.status === 401) throw notPaired();
    // Tailscale answers with an error page when fridayd doesn't run.
    const session = answer?.ok ? await answer.json().catch(() => undefined) : undefined;
    if (!session) throw new Failure("unreachable", "Friday’s computer can’t be reached.");
    if (session.protocol !== PROTOCOL_VERSION) {
      throw new Failure("wrong_version", "This page and Friday are from different versions.");
    }
    const socket = new WebSocket(`${location.origin.replace("http", "ws")}/ws`);
    await new Promise<void>((resolve, reject) => {
      const tooLong = setTimeout(() => socket.close(), PATIENCE_MS);
      socket.onopen = () => {
        clearTimeout(tooLong);
        resolve();
      };
      socket.onclose = () => {
        clearTimeout(tooLong);
        reject(new Failure("unreachable", "Friday’s computer can’t be reached."));
      };
    });
    this.#socket = socket;
    this.#heard = Date.now();
    socket.onmessage = ({ data }) => {
      this.#heard = Date.now();
      const { lane, message } = JSON.parse(data);
      this.#lanes.get(lane)?.onMessage(message);
    };
    socket.onclose = ({ code }) => {
      if (code === REVOKED) this.#lose(notPaired());
      else if (code === TURNED_OFF) this.#lose(new Failure("unreachable", "Remote access was turned off."));
      else this.#lose(unreachable());
    };
  }

  async #ask(message: Request): Promise<DaemonMessage> {
    const lane = await this.#take();
    return new Promise((resolve, reject) => {
      this.#send(lane, message, {
        onMessage: (reply) => {
          this.#release(lane);
          resolve(reply);
        },
        onLost: reject,
      });
    });
  }

  /** Asks for something small, to find out whether anybody is still there. */
  #probe() {
    const socket = this.#socket;
    if (!socket || document.visibilityState !== "visible") return;
    const tooLong = setTimeout(() => {
      if (this.#socket === socket) this.#lose(unreachable());
    }, PROBE_PATIENCE_MS);
    const over = () => clearTimeout(tooLong);
    this.#ask({ type: "status" }).then(over, over);
  }

  #send(lane: number, message: Request | Chat | { type: "subscribe" }, handlers: Lane) {
    if (this.#socket?.readyState !== WebSocket.OPEN) {
      // It never left, so there's no doubt about it.
      return handlers.onLost(
        new Failure("unreachable", "There’s no connection to Friday. Nothing was sent."),
      );
    }
    this.#lanes.set(lane, handlers);
    this.#socket.send(JSON.stringify({ lane, message }));
  }

  async #take(): Promise<number> {
    for (;;) {
      const lane = this.#free.pop() ?? (this.#next <= MOST_LANES ? this.#next++ : undefined);
      if (lane !== undefined) return lane;
      await new Promise<void>((resolve) => this.#waiting.push(resolve));
    }
  }

  /** The lane stays open there, for the next one who needs it. */
  #release(lane: number) {
    this.#lanes.delete(lane);
    this.#free.push(lane);
    this.#waiting.shift()?.();
  }

  #lose(failure: Failure) {
    const lost = [...this.#lanes.values()];
    this.#hangUp();
    for (const lane of lost) lane.onLost(failure);
  }

  /** Forgets the connection, without telling those who used it. */
  #hangUp() {
    const socket = this.#socket;
    this.#socket = undefined;
    if (socket) {
      socket.onclose = null;
      socket.onmessage = null;
      socket.close();
    }
    this.#lanes.clear();
    this.#free = [];
    this.#next = 1;
    for (const go of this.#waiting.splice(0)) go();
  }
}
