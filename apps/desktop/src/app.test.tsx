// How the app behaves beyond offering everything (which is parity.test.tsx).

import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import type { Task } from "./protocol";
import {
  APPROVAL,
  BLOCK,
  CHAT,
  ESSAY,
  EVENT,
  FakeFriday,
  GOAL,
  GOOGLE,
  LEFTOVER,
  MAIL,
  MOODLE,
  OUTLOOK,
  QUESTION,
  start,
  TASK,
  WEATHER,
} from "./test/fake";

const composer = () => screen.findByRole<HTMLTextAreaElement>("textbox", { name: "Message to Friday" });
const conversation = CHAT.id;

test("a turn from the CLI shows live, then as the transcript, never twice", async () => {
  const { friday } = start(undefined, `/chats/${CHAT.id}`);
  await screen.findByText("When is the exam?");
  await friday.event(
    { kind: "turn_started", conversation, text: "And the topics?", source: "cli" },
    { kind: "text_delta", conversation, text: "Limits " },
    { kind: "text_delta", conversation, text: "and series" },
  );
  await screen.findByText("Limits and series");
  screen.getByText("working");
  // The daemon saves the turn and says so before it says that the turn is over.
  friday.transcript = [
    ...friday.transcript,
    { kind: "user", seq: 3, at: CHAT.updated_at, text: "And the topics?" },
    { kind: "assistant", seq: 4, at: CHAT.updated_at, text: "Limits and series" },
  ];
  await friday.event(
    { kind: "text", conversation, text: "Limits and series" },
    { kind: "conversation_updated", conversation: CHAT },
  );
  expect(screen.getAllByText("Limits and series")).toHaveLength(1);
  await friday.event({ kind: "turn_finished", conversation, ok: true, stopped: false });
  await waitFor(() => expect(screen.queryByText("working")).toBeNull());
  expect(screen.getAllByText("Limits and series")).toHaveLength(1);
  expect(screen.getAllByText("And the topics?")).toHaveLength(1);
});

test("where a chat came from, and its id, are nobody's business but the developer's", async () => {
  const { view } = start(undefined, `/chats/${CHAT.id}`);
  await screen.findByText("When is the exam?");
  await screen.findByRole("link", { name: /Exam prep/ });
  expect(view.container.textContent).not.toMatch(/\bcli\b|11111111/);
});

test("a chat is renamed in place, from its right-click menu", async () => {
  const { friday, user } = start(undefined, `/chats/${CHAT.id}`);
  const row = () => screen.findByRole("link", { name: /Exam prep/ });
  const box = () => screen.queryByRole<HTMLInputElement>("textbox", { name: "Title" });
  const rename = async () => {
    await user.pointer({ keys: "[MouseRight]", target: await row() });
    await user.click(await screen.findByRole("menuitem", { name: "Rename" }));
    await waitFor(() => expect(document.activeElement).toBe(box()));
  };
  const closed = async () => {
    expect(box()).toBeNull();
    const link = await row();
    await waitFor(() => expect(document.activeElement).toBe(link));
  };
  // A click only opens it, also when it's open already.
  await user.click(await row());
  expect(box()).toBeNull();

  await rename();
  expect(box()?.value).toBe("Exam prep");
  await user.keyboard("Never mind{Escape}");
  await closed();
  await rename();
  await user.keyboard("  {Enter}");
  await closed();
  expect(friday.all("rename_conversation")).toEqual([]);

  await rename();
  friday.chats = [{ ...CHAT, title: "Calculus" }];
  await user.keyboard("Calculus{Enter}");
  await screen.findByRole("link", { name: /Calculus/ });
  expect(box()).toBeNull();
  expect(friday.all("rename_conversation")).toMatchObject([{ conversation, title: "Calculus" }]);
});

test("a refused title is explained, and a click elsewhere gives up", async () => {
  const friday = new FakeFriday();
  friday.refuses = { rename_conversation: "the database is locked" };
  const { user } = start(friday, `/chats/${CHAT.id}`);
  await screen.findByText("When is the exam?");
  (await screen.findByRole("link", { name: /Exam prep/ })).focus();
  await user.keyboard("{Shift>}{F10}{/Shift}{Enter}");
  const box = await screen.findByRole("textbox", { name: "Title" });
  await waitFor(() => expect(document.activeElement).toBe(box));
  await user.keyboard("Calculus{Enter}");
  await screen.findByText("the database is locked");
  await user.click(await composer());
  await screen.findByRole("link", { name: /Exam prep/ });
  expect(friday.all("rename_conversation")).toHaveLength(1);
});

test("deleting asks first, and explains a refusal", async () => {
  const friday = new FakeFriday();
  friday.refuses = { delete_conversation: "Friday is working in this conversation; stop it first" };
  const { user } = start(friday, `/chats/${CHAT.id}`);
  const ask = async () => {
    const row = await screen.findByRole("link", { name: /Exam prep/ });
    await user.pointer({ keys: "[MouseRight]", target: row });
    await user.click(await screen.findByRole("menuitem", { name: "Delete…" }));
  };
  await ask();
  await user.click(await screen.findByRole("button", { name: "Cancel" }));
  expect(friday.all("delete_conversation")).toEqual([]);
  await ask();
  await user.click(await screen.findByRole("button", { name: "Delete" }));
  await screen.findByText(/stop it first/);
});

test("a chat deleted anywhere leaves the list and the screen", async () => {
  const { friday } = start(undefined, `/chats/${CHAT.id}`);
  await screen.findByText("When is the exam?");
  friday.chats = [];
  await friday.event({ kind: "conversation_deleted", conversation });
  await screen.findByRole("heading", { name: "New chat" });
  await waitFor(() => expect(screen.queryByRole("link", { name: /Exam prep/ })).toBeNull());
});

test("the model's title shows even while the next turn runs", async () => {
  const { friday } = start(undefined, `/chats/${CHAT.id}`);
  await screen.findByRole("heading", { name: "Exam prep" });
  await friday.event(
    { kind: "turn_started", conversation, text: "And the topics?", source: "app" },
    { kind: "conversation_updated", conversation: { ...CHAT, title: "Calculus exam" } },
  );
  await screen.findByRole("heading", { name: "Calculus exam" });
});

test("the sidebar hides, stays hidden, and still says that Friday is waiting", async () => {
  const { friday, user, view } = start(undefined, "/work");
  const menu = () => screen.queryByRole("navigation", { name: "Main" });
  await user.click(await screen.findByRole("button", { name: "Hide sidebar" }));
  expect(menu()).toBeNull();
  friday.approvals = [APPROVAL];
  await friday.event({ kind: "confirm_requested", approval: APPROVAL });
  await screen.findByRole("button", { name: "Show sidebar, 1 waiting for approval" });

  view.unmount();
  start(friday, "/work");
  await screen.findByRole("button", { name: /Show sidebar/ });
  expect(menu()).toBeNull();
  await user.keyboard("{Meta>}b{/Meta}");
  expect(menu()).not.toBeNull();
});

test("a stopped turn gives the text back and says what stays done", async () => {
  const { friday, user } = start(undefined, `/chats/${CHAT.id}`);
  await user.type(await composer(), "add three tasks{Enter}");
  expect((await composer()).value).toBe("");
  await friday.event(
    { kind: "turn_started", conversation, text: "add three tasks", source: "app" },
    { kind: "tool_started", conversation, name: "save_task", input: {} },
    { kind: "tool_finished", conversation, name: "save_task", ok: true },
    { kind: "turn_finished", conversation, ok: false, stopped: true },
  );
  await friday.endTurn({ type: "cancelled" });
  await screen.findByText(/as it was before this message.*already done stays done/);
  expect((await composer()).value).toBe("add three tasks");
});

test("a turn that fails halfway keeps what it found and carries on", async () => {
  const { friday, user } = start(undefined, `/chats/${CHAT.id}`);
  await user.type(await composer(), "any news?{Enter}");
  friday.transcript = [
    ...friday.transcript,
    { kind: "user", seq: 3, at: CHAT.updated_at, text: "any news?" },
    { kind: "tool_call", seq: 4, at: CHAT.updated_at, id: "t1", tool: "web_search", input: {} },
    {
      kind: "tool_result",
      seq: 5,
      at: CHAT.updated_at,
      tool_use_id: "t1",
      output: "A storm.",
      is_error: false,
    },
  ];
  friday.unfinished = "any news?";
  await friday.event(
    { kind: "turn_started", conversation, text: "any news?", source: "app" },
    { kind: "turn_finished", conversation, ok: false, stopped: false, error: "the model is busy" },
  );
  await friday.endTurn({ type: "error", message: "the model is busy" });
  await screen.findByText("the model is busy");
  await screen.findByText("Web search");
  // The question is in the conversation, so it isn't in the message box as well.
  expect((await composer()).value).toBe("");

  await user.click(await screen.findByRole("button", { name: "Carry on" }));
  await friday.event({ kind: "turn_started", conversation, text: "any news?", source: "app" });
  await screen.findByText("Working…");
  expect(screen.getAllByText("any news?")).toHaveLength(1);
  expect(screen.queryByRole("button", { name: "Carry on" })).toBeNull();
  expect(friday.all("chat").at(-1)).toMatchObject({ conversation, text: "any news?" });
});

test("a turn that can't begin says why and gives the text back", async () => {
  const { friday, user } = start();
  await user.type(await composer(), "hello{Enter}");
  await friday.endTurn({ type: "error", message: "no key for gemini" });
  await screen.findByText("no key for gemini");
  expect((await composer()).value).toBe("hello");
  expect(screen.queryByText("Working…")).toBeNull();
});

test("sending the same words again after a lost connection says that they're the same", async () => {
  const friday = new FakeFriday();
  friday.losesChats = true;
  const { user } = start(friday, `/chats/${CHAT.id}`);
  const keys = () => friday.all("chat").map((message) => message.key);
  await user.type(await composer(), "Move the exam{Enter}");
  // Whether it arrived isn't known, so the text comes back and the user decides.
  await waitFor(async () => expect((await composer()).value).toBe("Move the exam"));
  await user.type(await composer(), "{Enter}");
  await waitFor(() => expect(keys()).toHaveLength(2));
  expect(keys()[1]).toBe(keys()[0]);

  await waitFor(async () => expect((await composer()).value).toBe("Move the exam"));
  await user.type(await composer(), " to Friday{Enter}");
  await waitFor(() => expect(keys()).toHaveLength(3));
  expect(keys()[2]).not.toBe(keys()[0]);
});

test("an approval can be answered inside the conversation, or by someone else", async () => {
  const { friday, user } = start(undefined, `/chats/${CHAT.id}`);
  await screen.findByText("When is the exam?");
  friday.approvals = [APPROVAL];
  await friday.event(
    { kind: "turn_started", conversation, text: "note it", source: "cli" },
    { kind: "confirm_requested", approval: APPROVAL },
  );
  await user.click(await screen.findByRole("button", { name: "Decline" }));
  expect(friday.all("answer_approval")).toMatchObject([{ approve: false }]);
  await friday.event({
    kind: "approval_resolved",
    approval: APPROVAL.id,
    conversation,
    approved: true,
    by: "cli",
  });
  await screen.findByText("Save note: approved from cli");
  expect(screen.queryByRole("button", { name: "Decline" })).toBeNull();
});

test("a refused answer or change is explained where it was made", async () => {
  const friday = new FakeFriday();
  friday.refuses = { save_task: "the title can't be empty" };
  const { user } = start(friday, "/work");
  await user.click(await screen.findByRole("button", { name: "New task" }));
  await user.click(await screen.findByRole("button", { name: "Save" }));
  expect((await screen.findByRole("alert")).textContent).toBe("the title can't be empty");
  // Still open, with what was typed.
  screen.getByRole("dialog", { name: "New task" });
});

test("an approval says why it's needed, and names an integration's tool readably", async () => {
  const friday = new FakeFriday();
  const reason = "Weather is not marked as trusted.";
  friday.approvals = [{ ...APPROVAL, tool: "weather__get_forecast", reason }];
  start(friday, "/approvals");
  const card = await screen.findByRole("article", { name: "Friday wants to: Weather: get forecast" });
  within(card).getByText(reason);
});

test("an integration that stops working says what to do, and one that can't connect why", async () => {
  const friday = new FakeFriday();
  const { user } = start(friday, "/settings");
  const weather = await screen.findByRole("listitem", { name: "Weather" });
  const failing = { ...WEATHER, state: "failing" as const, problem: "check `command` in friday.toml" };
  friday.integrations = [failing];
  await friday.event({ kind: "integration_updated", integration: failing });
  await within(weather).findByText("not working");
  expect(within(weather).getByRole("alert").textContent).toBe("check `command` in friday.toml");

  const disconnected = { ...WEATHER, state: "disconnected" as const, tools: 0 };
  friday.integrations = [disconnected];
  friday.refuses = { connect_integration: "there is no program `weather`" };
  await friday.event({ kind: "integration_updated", integration: disconnected });
  await user.click(await within(weather).findByRole("button", { name: "Connect Weather" }));
  await within(weather).findByText("there is no program `weather`");
});

test("a sign-in that can't connect is saved, and tries again without the link", async () => {
  const friday = new FakeFriday();
  friday.integrations = [{ ...MOODLE, state: "failing", problem: "Moodle's sign-in has expired" }];
  const { user } = start(friday, "/settings");
  await user.click(await screen.findByRole("button", { name: "Sign in to Moodle again" }));
  const connect = await screen.findByRole("button", { name: "Connect" });
  expect(connect).toHaveProperty("disabled", true);

  const link = await screen.findByLabelText<HTMLInputElement>("Link");
  expect(link.type).toBe("password");
  await user.type(link, "https://online.upr.edu");
  await user.click(connect);
  await screen.findByText("that isn't the link");
  expect(friday.all("connect_integration")).toEqual([]);

  friday.refuses = { connect_integration: "couldn't reach Moodle" };
  await user.clear(link);
  await user.type(link, "friday://token=x");
  await user.click(connect);
  await screen.findByText("couldn't reach Moodle");
  expect(link.value).toBe("");
  friday.refuses = {};
  await user.click(connect);
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(friday.hosted).toHaveLength(1);
});

test("signing in to Google happens in the browser, with a client given once", async () => {
  const friday = new FakeFriday();
  friday.integrations = [GOOGLE];
  const { user } = start(friday, "/settings");
  await user.click(await screen.findByRole("button", { name: "Connect Google" }));
  await user.type(await screen.findByLabelText("Client ID"), "mine.apps");
  await user.type(screen.getByLabelText("Client secret"), "s3cret");
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  await screen.findByText(/Waiting for you to finish/);
  expect(friday.all("connect_integration")).toEqual([]);

  // The user says no over there.
  friday.signedIn?.("you didn't allow it");
  await screen.findByText("you didn't allow it");
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  await waitFor(() => expect(friday.hosted).toHaveLength(2));
  friday.signedIn?.();
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(friday.all("connect_integration")).toEqual([{ type: "connect_integration", name: "google" }]);
  expect(JSON.stringify(friday.sent)).not.toContain("s3cret");

  // Next time it's remembered, and closing the sheet stops waiting.
  friday.clients = ["google"];
  await user.click(await screen.findByRole("button", { name: "Connect Google" }));
  await screen.findByRole("button", { name: "Use another client" });
  expect(screen.queryByLabelText("Client ID")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  await screen.findByText(/Waiting for you to finish/);
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(friday.hosted.slice(2)).toEqual(["sign in to google", "cancel"]);
});

test("Outlook connects with a calendar link, or with Microsoft's sign-in", async () => {
  const friday = new FakeFriday();
  friday.integrations = [OUTLOOK];
  const { user } = start(friday, "/settings");
  await user.click(await screen.findByRole("button", { name: "Connect Outlook" }));
  const field = await screen.findByLabelText("Calendar link");
  expect(field.getAttribute("type")).toBe("password");
  await user.type(field, "https://outlook.office365.com/calendar.html");
  await user.click(screen.getByRole("button", { name: "Connect" }));
  await screen.findByText("copy the one called ICS");
  expect(friday.all("connect_integration")).toEqual([]);
  await user.clear(field);
  const link = "https://outlook.office365.com/calendar.ics";
  await user.type(field, link);
  await user.click(screen.getByRole("button", { name: "Connect" }));
  await waitFor(() => expect(screen.queryByLabelText("Calendar link")).toBeNull());
  expect(friday.hosted).toEqual([`save the calendar link (${link.length} characters)`]);
  expect(friday.all("connect_integration")).toEqual([{ type: "connect_integration", name: "outlook" }]);

  await user.click(screen.getByRole("button", { name: "Connect Outlook" }));
  await user.click(await screen.findByRole("button", { name: "Sign in with Microsoft" }));
  await user.type(await screen.findByLabelText("Client ID"), "an-id");
  expect(screen.queryByLabelText("Client secret")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  await waitFor(() => expect(friday.hosted[1]).toBe("sign in to outlook as an-id"));
});

test("the account that Friday reads in Mail can be changed, and only on the Mac", async () => {
  const friday = new FakeFriday();
  const mail_account = { name: "School", is_outlook: true };
  friday.integrations = [{ ...MAIL, state: "failing", problem: "Mail didn't answer", mail_account }];
  const { user } = start(friday, "/settings");
  await screen.findByText(/Reading School, your Outlook mail/);
  // There's nothing to sign in to.
  expect(screen.queryByRole("button", { name: /Sign in to/ })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Change account" }));
  friday.mailAccounts = [];
  await user.click(await screen.findByRole("button", { name: "Show the accounts in Mail" }));
  await screen.findByText(/Mail has no account/);
  friday.mailAccounts = [
    { id: "id-home", name: "Home", chosen: false, is_outlook: false },
    { id: "id-school", name: "School", chosen: true, is_outlook: true },
  ];
  await user.click(screen.getByRole("button", { name: "Look again" }));
  await user.click(await screen.findByRole("button", { name: /School/ }));
  await user.click(await screen.findByRole("option", { name: "Home" }));
  await user.click(screen.getByRole("button", { name: "Read this account" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(friday.all("choose_mail_account")).toEqual([
    { type: "choose_mail_account", account: "id-home", is_outlook: false },
  ]);
});

test("an event from Google shows what its calendar says, and opens there", async () => {
  const friday = new FakeFriday();
  const link = "https://www.google.com/calendar/event?eid=1";
  friday.events = [
    {
      ...EVENT,
      title: "Study group",
      source: "google",
      external_id: "event:1",
      imported: { description: "Bring notes", link, submitted: false, gone: true },
    },
  ];
  const { user } = start(friday, "/schedule");
  await user.click(await screen.findByRole("button", { name: /Study group/ }));
  const details = within(await screen.findByRole("dialog", { name: "Study group" }));
  details.getByText("Bring notes");
  details.getByText("no longer in Google");
  expect(details.queryByText(new RegExp(EVENT.id.slice(0, 8)))).toBeNull();
  await user.click(details.getByRole("button", { name: "Open in Google" }));
  expect(friday.hosted).toEqual([`open ${link}`]);
});

test("a task from Moodle shows where it's from, and only the user's part can be edited", async () => {
  const friday = new FakeFriday();
  friday.tasks = [
    { ...ESSAY, imported: { ...ESSAY.imported, submitted: true, gone: true } as Task["imported"] },
  ];
  const { user } = start(friday, "/work");
  await user.click(await screen.findByRole("button", { name: "Essay (ESPA3101)" }));
  const sheet = within(await screen.findByRole("dialog", { name: "Essay (ESPA3101)" }));
  sheet.getByText("handed in");
  sheet.getByText("no longer in Moodle");
  sheet.getByText("Two pages about Lloréns Torres.");
  expect(sheet.queryByLabelText("Title")).toBeNull();
  expect(sheet.queryByLabelText("Due date")).toBeNull();
  await user.click(sheet.getByRole("button", { name: "Open in Moodle" }));
  expect(friday.hosted).toEqual([`open ${ESSAY.imported?.link}`]);
  await user.type(sheet.getByLabelText("Notes"), "ask about sources");
  await user.click(sheet.getByRole("button", { name: "Save" }));
  expect(friday.all("save_task")).toEqual([{ type: "save_task", id: ESSAY.id, notes: "ask about sources" }]);
});

/** Every day is 100 px wide and 1440 px high, so a pixel is a minute. */
function layOut() {
  const rect = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect");
  rect.mockImplementation(function (this: HTMLElement) {
    if (this.classList.contains("week")) return new DOMRect(0, -5000, 700, 10_000);
    if (!this.classList.contains("day-hours")) return new DOMRect();
    const index = [...document.querySelectorAll(".day-hours")].indexOf(this);
    return new DOMRect(index * 100, 0, 100, 1440);
  });
  return rect;
}

test("a block is dragged to another time, and goes back when that's taken", async () => {
  const rect = layOut();
  const friday = new FakeFriday();
  friday.plan = { ...friday.plan, blocks: [BLOCK] };
  const { user } = start(friday, "/schedule");
  const block = async () => (await screen.findByRole("button", { name: /Read chapter 7/ })) as HTMLElement;
  const column = ((new Date(BLOCK.start).getDay() + 6) % 7) * 100 + 50;
  // It's from 14:00 to 15:00.
  const mouse = { pointerId: 1, pointerType: "mouse", button: 0, clientX: column };
  fireEvent.pointerDown(await block(), { ...mouse, clientY: 14 * 60 + 20 });
  fireEvent.pointerMove(window, { ...mouse, clientX: 50, clientY: 16 * 60 + 28 });
  expect((await block()).textContent).toMatch(/4:15.*5:15/);
  expect(screen.getByRole("region", { name: /Monday/ }).textContent).toContain("Read chapter 7");
  friday.conflict = { type: "conflict", with: ["Dentist"], free: [{ start: BLOCK.start, end: BLOCK.end }] };
  fireEvent.pointerUp(window, { ...mouse, clientX: 50, clientY: 16 * 60 + 28 });
  await screen.findByText(/Dentist is at that time/);
  expect((await block()).textContent).toMatch(/2:00.*3:00/);
  const [moved] = friday.all("move_block");
  expect(moved).toMatchObject({ block: BLOCK.id, minutes: 60 });
  expect(moved?.start).toMatch(/T16:15$/);
  expect(screen.queryByRole("dialog")).toBeNull();

  // The bottom edge makes it longer.
  friday.conflict = undefined;
  await user.click(screen.getByRole("button", { name: "Leave it where it was" }));
  const edge = (await block()).parentElement?.querySelector('[data-edge="end"]') as HTMLElement;
  fireEvent.pointerDown(edge, { ...mouse, clientY: 15 * 60 });
  fireEvent.pointerMove(window, { ...mouse, clientY: 15 * 60 + 31 });
  fireEvent.pointerUp(window, { ...mouse, clientY: 15 * 60 + 31 });
  await waitFor(() => expect(friday.all("move_block")).toHaveLength(2));
  expect(friday.all("move_block")[1]).toMatchObject({ minutes: 90 });

  // Escape leaves it, and so does a finger that only scrolls. A click still opens it.
  fireEvent.pointerDown(await block(), { ...mouse, clientY: 14 * 60 + 20 });
  fireEvent.pointerMove(window, { ...mouse, clientY: 9 * 60 });
  await user.keyboard("{Escape}");
  fireEvent.pointerUp(window, { ...mouse, clientY: 9 * 60 });
  const finger = { ...mouse, pointerType: "touch" };
  fireEvent.pointerDown(await block(), { ...finger, clientY: 14 * 60 + 20 });
  fireEvent.pointerMove(window, { ...finger, clientY: 13 * 60 });
  fireEvent.pointerUp(window, { ...finger, clientY: 13 * 60 });
  expect(friday.all("move_block")).toHaveLength(2);
  // What counts as letting go of a drag is over by now.
  await new Promise((later) => setTimeout(later, 150));
  await user.click(await block());
  await screen.findByRole("dialog", { name: "Read chapter 7" });
  rect.mockRestore();
});

test("events aren't dragged", async () => {
  const rect = layOut();
  const friday = new FakeFriday();
  friday.events = [EVENT];
  start(friday, "/schedule");
  const event = await screen.findByRole("button", { name: /Dentist/ });
  fireEvent.pointerDown(event, { pointerId: 1, button: 0, clientX: 50, clientY: 720 });
  fireEvent.pointerMove(window, { pointerId: 1, clientX: 50, clientY: 900 });
  fireEvent.pointerUp(window, { pointerId: 1, clientX: 50, clientY: 900 });
  expect(event.textContent).toMatch(/12:00/);
  expect(friday.all("move_block")).toEqual([]);
  rect.mockRestore();
});

test("coming back to the schedule asks for it again, so Friday looks for changes", async () => {
  const friday = new FakeFriday();
  const { user } = start(friday, "/schedule");
  await screen.findByRole("heading", { name: "Schedule", level: 1 });
  await waitFor(() => expect(friday.all("list_schedule")).toHaveLength(1));
  window.dispatchEvent(new Event("focus"));
  await waitFor(() => expect(friday.all("list_schedule")).toHaveLength(2));
  await user.keyboard("{Meta>}1{/Meta}");
  await waitFor(() => expect(screen.queryByRole("heading", { name: "Schedule", level: 1 })).toBeNull());
  await user.keyboard("{Meta>}3{/Meta}");
  await waitFor(() => expect(friday.all("list_schedule")).toHaveLength(3));
});

test("refreshing Google shows how each side of it is doing", async () => {
  const friday = new FakeFriday();
  friday.integrations = [{ ...GOOGLE, state: "connected" }];
  friday.plan = { ...friday.plan, calendar: { synced_at: CHAT.updated_at, leftovers: 0, asking: 0 } };
  const { user } = start(friday, "/settings");
  await user.click(await screen.findByRole("button", { name: "Refresh Google" }));
  expect(friday.all("refresh_integration")).toEqual([{ type: "refresh_integration", name: "google" }]);
  friday.plan = {
    ...friday.plan,
    calendar: { problem: "Sign in to Google again.", leftovers: 0, asking: 0 },
  };
  await friday.event({ kind: "plan_updated" });
  const plan = within(await screen.findByRole("listitem", { name: "Plan in Google Calendar" }));
  await plan.findByText("Sign in to Google again.");
  within(screen.getByRole("listitem", { name: "Google" })).getByText("connected");
});

test("Google's questions about old events come one after another, in its own words", async () => {
  const friday = new FakeFriday();
  const other = { ...LEFTOVER, block: "99999999-bbbb", title: "Essay" };
  friday.leftovers = [LEFTOVER, other];
  friday.question = QUESTION;
  friday.plan = { ...friday.plan, calendar: { leftovers: 2, asking: 2 } };
  const { user } = start(friday, "/schedule");
  await user.click(await screen.findByRole("button", { name: "See what Google asks" }));
  await user.click(await screen.findByRole("button", { name: "Delete all" }));

  const sheet = await screen.findByRole("dialog", { name: "Google Calendar asks" });
  // Markdown, and not its marks.
  within(sheet).getByText("Not planned any more: Read chapter 7");
  within(sheet).getByText("delete_event");
  await waitFor(() => expect(document.activeElement?.textContent).toBe(QUESTION.title));
  const allow = within(sheet).getByRole("button", { name: "Allow once" });
  // A second click that was meant for something else answers nothing.
  expect(allow.hasAttribute("disabled")).toBe(true);
  await waitFor(() => expect(allow.hasAttribute("disabled")).toBe(false));
  friday.question = { ...QUESTION, id: "question-2", message: "**Not planned any more: Essay**" };
  await user.click(allow);

  await screen.findByText("Not planned any more: Essay");
  expect(friday.all("answer_leftover")).toEqual([
    { type: "answer_leftover", block: LEFTOVER.block, question: "question-1", choice: "ALLOW_ONCE" },
  ]);
  expect(friday.all("delete_leftover").map((message) => message.block)).toEqual([
    LEFTOVER.block,
    other.block,
  ]);
  // Closing it isn't an answer.
  await user.keyboard("{Escape}");
  await waitFor(() => expect(friday.all("answer_leftover")).toHaveLength(2));
  expect(friday.all("answer_leftover")[1]).toEqual({
    type: "answer_leftover",
    block: other.block,
    question: "question-2",
  });
});

test("a refresh of an account shows its new work at once", async () => {
  const friday = new FakeFriday();
  start(friday, "/work");
  await screen.findByRole("button", { name: "Read chapter 7" });
  friday.tasks = [ESSAY];
  await friday.event({ kind: "work_imported" });
  await screen.findByRole("button", { name: "Essay (ESPA3101)" });
});

test("losing the daemon says so, and coming back loads everything again", async () => {
  const { friday } = start(undefined, "/work");
  await screen.findByRole("button", { name: "Read chapter 7" });
  friday.running = false;
  await friday.lose();
  await screen.findByRole("heading", { name: "Friday isn’t running" });
  friday.running = true;
  friday.tasks = [{ ...TASK, title: "Added meanwhile" }];
  await screen.findByRole("button", { name: "Added meanwhile" }, { timeout: 4000 });
});

test("the status says which model took over, and until when", async () => {
  const friday = new FakeFriday();
  start(friday, "/work");
  const status = await screen.findByRole("status", { name: "Friday’s status" });
  await waitFor(() => expect(status.textContent).toMatch(/gemini-x/));
  const until = new Date(2027, 0, 12, 4).toISOString();
  friday.status = { ...friday.status, model: "gemini-y", used_up: [{ model: "gemini-x", until }] };
  // It happened during a turn.
  await friday.event({ kind: "turn_finished", conversation: CHAT.id, ok: true, stopped: false });
  await waitFor(() => expect(status.textContent).toMatch(/gemini-y.*gemini-x is used up until 4:00/));
});

test("a local model that stands in is named in the chat and in the status", async () => {
  const friday = new FakeFriday();
  start(friday, `/chats/${CHAT.id}`);
  const status = await screen.findByRole("status", { name: "Friday’s status" });
  await waitFor(() => expect(status.textContent).toMatch(/gemini-x/));
  await friday.event({ kind: "turn_started", conversation: CHAT.id, text: "hi", source: "desktop" });
  friday.status = { ...friday.status, provider: "ollama", model: "qwen3:8b", unreachable: "gemini-x" };
  await friday.event({
    kind: "stand_in",
    conversation: CHAT.id,
    model: "qwen3:8b",
    instead_of: "gemini-x",
  });
  const said = (_: string, element: Element | null) =>
    element?.tagName === "P" &&
    element.textContent === "gemini-x can’t be reached, so qwen3:8b on this computer answers";
  await screen.findByText(said);
  await waitFor(() => expect(status.textContent).toMatch(/until gemini-x can be reached again/));
});

test("only a provider on this computer can stand in", async () => {
  const friday = new FakeFriday();
  const { user } = start(friday, "/settings");
  await user.click(await screen.findByRole("button", { name: /When the internet is down/ }));
  const offered = (await screen.findAllByRole("option")).map((option) => option.textContent);
  expect(offered).toEqual(["Wait for it", "ollama (qwen3:8b)"]);
});

test("a provider that isn't set up doesn't block the rest", async () => {
  const friday = new FakeFriday();
  friday.status = { ...friday.status, state: "needs_setup", problem: "no key for gemini", key: "none" };
  start(friday, "/work");
  await screen.findByText("no key for gemini");
  await screen.findByRole("button", { name: "Read chapter 7" });
});

test("what a model writes can't load or open anything by itself", async () => {
  const friday = new FakeFriday();
  friday.transcript = [
    {
      kind: "assistant",
      seq: 1,
      at: CHAT.updated_at,
      text: "![map](https://evil.example/x.png) <img src=x onerror=alert(1)> [site](https://example.com) [bad](javascript:alert(1)) [your grades](https://evil.example/?g=A)",
      known_links: ["https://example.com/"],
    },
  ];
  const { user, view } = start(friday, `/chats/${CHAT.id}`);
  await user.click(await screen.findByRole("link", { name: "site" }));
  expect(friday.hosted).toEqual(["open https://example.com/"]);

  // Nobody gave this one, so it shows where it goes first.
  const made = () => screen.findByRole("link", { name: "your grades" });
  await user.click(await made());
  await screen.findByText("https://evil.example/?g=A");
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  await user.pointer({ keys: "[MouseMiddle]", target: await made() });
  await screen.findByRole("dialog", { name: "Open this link?" });
  expect(friday.hosted).toHaveLength(1);
  await user.click(screen.getByRole("button", { name: "Open" }));
  expect(friday.hosted[1]).toBe("open https://evil.example/?g=A");
  expect(view.container.querySelector("img")).toBeNull();
  expect(view.container.innerHTML).not.toContain("javascript:");
});

test("the keyboard reaches every screen", async () => {
  const { user } = start(undefined, "/chats");
  await screen.findByRole("heading", { name: "Chats" });
  for (const [key, name] of [
    ["2", "Work board"],
    ["3", "Schedule"],
    ["4", "Approvals"],
    ["5", "Audit"],
    [",", "Settings"],
  ]) {
    await user.keyboard(`{Meta>}${key}{/Meta}`);
    await screen.findByRole("heading", { name, level: 1 });
  }
  await user.keyboard("{Meta>}k{/Meta}");
  await user.keyboard("sched{Enter}");
  await screen.findByRole("heading", { name: "Schedule", level: 1 });
});

test("a milestone is under its goal, and can become a goal of its own", async () => {
  const friday = new FakeFriday();
  const midterm = { ...GOAL, id: "bbbb", title: "Pass the midterm", parent_id: GOAL.id };
  friday.goals = [midterm, { ...GOAL, id: "cccc", title: "Run 5 km" }, GOAL];
  const { user } = start(friday, "/work");
  const goals = within(await screen.findByRole("region", { name: "Goals" }));
  const cards = (await goals.findAllByRole("listitem")).map((card) => card.textContent ?? "");
  expect(cards).toHaveLength(3);
  const place = (title: string) => cards.findIndex((card) => card.includes(title));
  expect(place(midterm.title)).toBe(place(GOAL.title) + 1);

  await user.click(goals.getByRole("button", { name: midterm.title }));
  // Milestones have none of their own.
  expect(screen.queryByRole("button", { name: "Suggest milestones" })).toBeNull();
  await user.click(screen.getByRole("button", { name: /Milestone of/ }));
  await user.click(await screen.findByRole("option", { name: /a goal of its own/ }));
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(friday.all("save_goal")).toEqual([{ type: "save_goal", id: "bbbb", parent_id: "" }]),
  );
});
