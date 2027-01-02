// The same screens on a paired phone: narrow, touched with fingers, and without a Host.

import { screen, waitFor, within } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { addDays, isoDate } from "./format";
import { APPROVAL, CHAT, FakeFriday, GOOGLE, MAIL, startOnPhone, WEATHER } from "./test/fake";
import { Failure } from "./transport";

const conversation = CHAT.id;
const composer = () => screen.findByRole<HTMLTextAreaElement>("textbox", { name: "Message to Friday" });
const gone = () => new Failure("unreachable", "The connection was lost.");

test("the list, a chat and a new one are a screen each, and back leads to the list", async () => {
  const { friday, user } = startOnPhone();
  expect(screen.queryByRole("textbox", { name: "Message to Friday" })).toBeNull();
  await user.click(await screen.findByRole("link", { name: /Exam prep/ }));
  await screen.findByText("When is the exam?");
  expect(screen.queryByRole("searchbox")).toBeNull();
  // It would open the keyboard over the conversation.
  expect(document.activeElement).not.toBe(await composer());
  await user.click(screen.getByRole("button", { name: "Back to the chats" }));
  await user.click(await screen.findByRole("button", { name: "New chat" }));
  // Enter starts a line there; there's a button to send.
  await user.type(await composer(), "What is due?{Enter}And when?");
  expect(friday.all("chat")).toHaveLength(0);
  await user.click(screen.getByRole("button", { name: "Send" }));
  expect(friday.all("chat")[0]?.text).toBe("What is due?\nAnd when?");
  await waitFor(() => expect(window.location.hash).toBe(`#/chats/${CHAT.id}`));
});

test("a chat is renamed, archived and deleted from its own menu", async () => {
  const { friday, user } = startOnPhone(undefined, `/chats/${CHAT.id}`);
  const choose = async (name: string) => {
    await user.click(await screen.findByRole("button", { name: "More" }));
    await user.click(await screen.findByRole("menuitem", { name }));
  };
  await choose("Archive");
  expect(friday.all("archive_conversation")).toHaveLength(1);
  await choose("Delete…");
  await user.click(await screen.findByRole("button", { name: "Delete" }));
  expect(friday.all("delete_conversation")).toEqual([{ type: "delete_conversation", conversation }]);
});

test("the bar at the bottom reaches every screen and says what waits", async () => {
  const friday = new FakeFriday();
  friday.approvals = [APPROVAL];
  const { user } = startOnPhone(friday);
  const bar = within(await screen.findByRole("navigation", { name: "Main" }));
  await user.click(await bar.findByRole("link", { name: /^Approvals.*1 waiting/ }));
  await user.click(await screen.findByRole("button", { name: "Approve" }));
  expect(friday.all("answer_approval")).toMatchObject([{ approval: APPROVAL.id, approve: true }]);
  for (const [link, name] of [
    ["Work", "Work board"],
    ["Schedule", "Schedule"],
    ["Settings", "Settings"],
  ] as const) {
    await user.click(bar.getByRole("link", { name: link }));
    await screen.findByRole("region", { name });
  }
  await user.click(await screen.findByRole("link", { name: "What Friday did" }));
  await screen.findByRole("region", { name: "Audit" });
});

test("nothing is offered that Friday would refuse a phone", async () => {
  const friday = new FakeFriday();
  const mail_account = { name: "School", is_outlook: true };
  friday.integrations = [
    WEATHER,
    { ...GOOGLE, state: "connected" },
    { ...MAIL, state: "connected", mail_account },
  ];
  const { user } = startOnPhone(friday, "/settings");
  await screen.findByText("Weather");
  const names = screen
    .getAllByRole("button")
    .map((button) => button.getAttribute("aria-label") ?? button.textContent);
  for (const name of names) expect(name).toMatch(/^(Refresh .*|Old events|.*Appearance)$/);
  for (const heading of ["Assistant", "Planning", "Keys", "Devices", "Backups", "Cloud copy"]) {
    expect(screen.queryByRole("heading", { name: heading })).toBeNull();
  }
  within(screen.getByRole("listitem", { name: "Mail on your Mac" })).getByText(/Reading School/);
  await user.click(screen.getByRole("button", { name: "Refresh Google" }));
  expect(friday.all("refresh_integration")).toHaveLength(1);
});

test("a device that isn't paired asks for the code, and carries on with it", async () => {
  const friday = new FakeFriday();
  friday.running = false;
  friday.why = new Failure("not_paired", "This device isn’t paired with Friday.");
  const { user } = startOnPhone(friday);
  const code = await screen.findByRole("textbox", { name: "Code" });
  await user.type(code, "zzzz-zzzz{Enter}");
  await screen.findByText("That isn’t the code.");
  await user.clear(code);
  await user.type(code, "abcd-efgh{Enter}");
  await screen.findByRole("link", { name: /Exam prep/ });
});

test("in the browser, it first says how to put it on the Home Screen", async () => {
  const friday = new FakeFriday();
  friday.running = false;
  friday.isInstalled = false;
  friday.why = new Failure("not_paired", "This device isn’t paired with Friday.");
  startOnPhone(friday);
  await screen.findByRole("heading", { name: "Put Friday on your Home Screen" });
  expect(screen.queryByRole("textbox", { name: "Code" })).toBeNull();
});

test("a lost connection comes back without losing the place, or says that the Mac can't be reached", async () => {
  const { friday, user } = startOnPhone(undefined, `/chats/${CHAT.id}`);
  await user.type(await composer(), "Half a thought");
  await friday.lose(gone());
  // The screen, and what was being typed, stay.
  expect((await composer()).value).toBe("Half a thought");
  await waitFor(() => expect(friday.sent.filter(({ type }) => type === "subscribe")).toHaveLength(2));

  friday.running = false;
  friday.why = gone();
  await friday.lose(gone());
  await screen.findByRole("heading", { name: "Your Mac can’t be reached" });
  friday.running = true;
  await user.click(screen.getByRole("button", { name: "Try now" }));
  expect((await composer()).value).toBe("Half a thought");
});

test("a question that had arrived isn't given back to send again", async () => {
  const friday = new FakeFriday();
  const { user } = startOnPhone(friday, `/chats/${CHAT.id}`);
  const send = async (text: string) => {
    await user.type(await composer(), text);
    await user.click(screen.getByRole("button", { name: "Send" }));
  };
  await send("Move the exam");
  // Friday goes on without the phone, and finishes.
  friday.transcript = [
    ...friday.transcript,
    { kind: "user", seq: 3, at: CHAT.updated_at, text: "Move the exam" },
    { kind: "assistant", seq: 4, at: CHAT.updated_at, text: "It’s on Friday now." },
  ];
  await friday.lose(gone());
  await screen.findByText("It’s on Friday now.");
  expect((await composer()).value).toBe("");

  // This one didn't survive: Friday was stopped before she saved it.
  await send("And the lab?");
  await friday.lose(gone());
  await waitFor(async () => expect((await composer()).value).toBe("And the lab?"));
  expect(friday.all("chat")).toHaveLength(2);
});

test("links open in the browser", async () => {
  const friday = new FakeFriday();
  const link = "https://found.example/limits";
  friday.transcript = [
    { kind: "assistant", seq: 1, at: CHAT.updated_at, text: `[Limits](${link})`, known_links: [link] },
  ];
  const open = vi.spyOn(window, "open").mockReturnValue(null);
  const { user } = startOnPhone(friday, `/chats/${CHAT.id}`);
  await user.click(await screen.findByRole("link", { name: "Limits" }));
  expect(open).toHaveBeenCalledWith(link, "_blank", "noreferrer");
  open.mockRestore();
});

test("the board has its actions in a menu", async () => {
  const { friday, user } = startOnPhone(undefined, "/work");
  const choose = async (name: string) => {
    await user.click(await screen.findByRole("button", { name: "More" }));
    await user.click(await screen.findByRole("menuitem", { name }));
  };
  await choose("Plan my work");
  expect(friday.all("make_plan")).toHaveLength(1);
  await choose("Show closed");
  await waitFor(() => expect(friday.all("list_work").at(-1)?.include_closed).toBe(true));
  await choose("New goal");
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Cancel" }));
  await user.click(await screen.findByRole("button", { name: "New task" }));
  await screen.findByRole("dialog", { name: "New task" });
});

test("the schedule shows three days, from today", async () => {
  const { friday, user } = startOnPhone(undefined, "/schedule");
  const today = new Date();
  const asked = () => friday.all("list_schedule").at(-1);
  await waitFor(() => expect(asked()).toMatchObject({ from: isoDate(today), days: 3 }));
  await user.click(screen.getByRole("button", { name: "Next days" }));
  await waitFor(() => expect(asked()?.from).toBe(isoDate(addDays(today, 3))));
  const day = String(today.getDate());
  expect(screen.queryByRole("heading", { name: new RegExp(`\\b${day}$`) })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Today" }));
  await screen.findByRole("heading", { name: new RegExp(`\\b${day}$`) });
});

test("a page from before an update says so, and leaves reloading to the user", async () => {
  const friday = new FakeFriday();
  startOnPhone(friday);
  await screen.findByRole("link", { name: /Exam prep/ });
  expect(screen.queryByText("Friday was updated.")).toBeNull();
  friday.outdated = true;
  await friday.lose(gone());
  await screen.findByText("Friday was updated.");
  screen.getByRole("button", { name: "Reload" });
});

test("a page that Friday can't talk to any more has to be loaded again", async () => {
  const friday = new FakeFriday();
  friday.running = false;
  friday.why = new Failure("wrong_version", "This client speaks another version.");
  startOnPhone(friday);
  await screen.findByRole("heading", { name: "Friday was updated" });
  screen.getByRole("button", { name: "Reload" });
});

test("notifications are turned on where they'd be missed, and off in the settings", async () => {
  const { friday, user } = startOnPhone(undefined, "/approvals");
  await user.click(await screen.findByRole("button", { name: "Turn on notifications" }));
  await waitFor(() => expect(friday.notified).toBe("on"));
  await waitFor(() => expect(screen.queryByRole("button", { name: "Turn on notifications" })).toBeNull());
  window.location.hash = "/settings";
  const toggle = await screen.findByRole("switch", { name: /Tell me when Friday needs/ });
  await waitFor(() => expect(toggle).toHaveProperty("checked", true));
  await user.click(toggle);
  await waitFor(() => expect(friday.notified).toBe("off"));
});

test("a phone that can't have notifications says what to do", async () => {
  const friday = new FakeFriday();
  friday.notified = "refused";
  startOnPhone(friday, "/settings");
  await screen.findByText(/iOS doesn’t allow it/);
  friday.notified = "unsupported";
  await friday.lose(gone());
  window.dispatchEvent(new Event("visibilitychange"));
  await screen.findByText(/need iOS 18.4/);
});
