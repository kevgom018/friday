// The one connection of a phone, against a pretend server.

import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { type DaemonMessage, PROTOCOL_VERSION } from "../src/protocol";
import { SocketTransport } from "./socket";

type Frame = { lane: number; message: { type: string } };

/** The computer's end of a WebSocket. */
class Server {
  static latest: Server;
  static readonly OPEN = 1;
  readyState = 1;
  onopen?: () => void;
  onclose?: ((event: { code: number }) => void) | null;
  onmessage?: ((event: { data: string }) => void) | null;
  got: Frame[] = [];
  /** Doesn't answer any more, as when the phone comes out of a tunnel. */
  isDead = false;

  constructor(readonly url: string) {
    Server.latest = this;
    queueMicrotask(() => this.onopen?.());
  }
  send(data: string) {
    const frame: Frame = JSON.parse(data);
    this.got.push(frame);
    if (frame.message.type === "subscribe") this.say(frame.lane, { type: "ok" });
  }
  say(lane: number, message: DaemonMessage) {
    if (!this.isDead) this.onmessage?.({ data: JSON.stringify({ lane, message }) });
  }
  /** Answers everything that was asked, last first. */
  answer(type: string, reply: DaemonMessage) {
    for (const { lane, message } of this.got.splice(0).reverse())
      if (message.type === type) this.say(lane, reply);
  }
  close() {
    this.readyState = 3;
  }
  hangUp(code: number) {
    this.close();
    this.onclose?.({ code });
  }
}

let session: { status: number; protocol?: number };
let transport: SocketTransport;
const lost = vi.fn();
const heard = vi.fn();
const connect = () => transport.subscribe(heard, lost);

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("WebSocket", Server);
  vi.stubGlobal("fetch", async () => {
    if (session.status === 0) throw new TypeError("Load failed");
    return Response.json({ device: "iPhone", protocol: session.protocol }, { status: session.status });
  });
  session = { status: 200, protocol: PROTOCOL_VERSION };
  transport = new SocketTransport();
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

test("answers find who asked, and lanes are used again", async () => {
  await connect();
  const server = Server.latest;
  expect(server.url).toBe("ws://localhost:3000/ws");
  const work = transport.request({ type: "list_approvals" });
  const settings = transport.request({ type: "get_settings" });
  await vi.advanceTimersByTimeAsync(0);
  const lanes = server.got.slice(1).map(({ lane }) => lane);
  expect(new Set(lanes).size).toBe(2);
  server.say(lanes[1] ?? 0, { type: "error", message: "no" });
  server.say(lanes[0] ?? 0, { type: "approvals", items: [] });
  await expect(settings).rejects.toMatchObject({ kind: "failed", message: "no" });
  await expect(work).resolves.toEqual({ type: "approvals", items: [] });
  server.say(server.got[0]?.lane ?? 0, { type: "event", event: { kind: "plan_updated" } });
  expect(heard).toHaveBeenCalledWith({ kind: "plan_updated" });

  // Many at once wait for a lane instead of opening more than the computer allows.
  server.got = [];
  const many = Promise.all(Array.from({ length: 80 }, () => transport.request({ type: "list_approvals" })));
  for (let round = 0; round < 4; round++) {
    await vi.advanceTimersByTimeAsync(0);
    for (const { lane } of server.got) expect(lane).toBeLessThanOrEqual(28);
    server.answer("list_approvals", { type: "approvals", items: [] });
  }
  await expect(many).resolves.toHaveLength(80);
});

test("why it doesn't connect is told apart", async () => {
  session = { status: 401 };
  await expect(connect()).rejects.toMatchObject({ kind: "not_paired" });
  for (const status of [0, 502, 503]) {
    session = { status: status };
    await expect(connect()).rejects.toMatchObject({ kind: "unreachable" });
  }
  session = { status: 200, protocol: PROTOCOL_VERSION + 1 };
  await expect(connect()).rejects.toMatchObject({ kind: "wrong_version" });
});

test("whoever waits hears that the connection was lost, and why", async () => {
  await connect();
  const asked = transport.request({ type: "list_approvals" });
  const chat = transport.chat({ type: "chat", text: "hi", source: "app" }, () => {});
  const both = Promise.allSettled([asked, chat]);
  await vi.advanceTimersByTimeAsync(0);
  Server.latest.hangUp(1006);
  expect((await both).map((it) => it.status === "rejected" && it.reason.kind)).toEqual([
    "unreachable",
    "unreachable",
  ]);
  expect(lost).toHaveBeenCalledTimes(1);
  await expect(transport.request({ type: "status" })).rejects.toMatchObject({ kind: "unreachable" });

  await connect();
  Server.latest.hangUp(4001);
  expect(lost).toHaveBeenLastCalledWith(expect.objectContaining({ kind: "not_paired" }));
});

test("a connection that died quietly is found out", async () => {
  await connect();
  // As long as somebody answers, nothing happens.
  await vi.advanceTimersByTimeAsync(30_000);
  Server.latest.answer("status", { type: "error", message: "whatever" });
  await vi.advanceTimersByTimeAsync(10_000);
  expect(lost).not.toHaveBeenCalled();

  Server.latest.isDead = true;
  document.dispatchEvent(new Event("visibilitychange"));
  await vi.advanceTimersByTimeAsync(5_000);
  expect(lost).toHaveBeenCalledWith(expect.objectContaining({ kind: "unreachable" }));
});
