// How the app behaves beyond offering everything (which is parity.test.tsx).

import { screen, waitFor } from "@testing-library/react";
import { expect, test } from "vitest";
import { APPROVAL, CHAT, FakeFriday, start, TASK } from "./test/fake";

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
  screen.getByText("from cli");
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

test("a turn that can't begin says why and gives the text back", async () => {
  const { friday, user } = start();
  await user.type(await composer(), "hello{Enter}");
  await friday.endTurn({ type: "error", message: "no key for gemini" });
  await screen.findByText("no key for gemini");
  expect((await composer()).value).toBe("hello");
  expect(screen.queryByText("Working…")).toBeNull();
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

test("losing the daemon says so, and coming back loads everything again", async () => {
  const { friday } = start(undefined, "/work");
  await screen.findByRole("button", { name: "Read chapter 7" });
  friday.running = false;
  await friday.event(null);
  await screen.findByRole("heading", { name: "Friday isn’t running" });
  friday.running = true;
  friday.tasks = [{ ...TASK, title: "Added meanwhile" }];
  await screen.findByRole("button", { name: "Added meanwhile" }, { timeout: 4000 });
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
      text: "![map](https://evil.example/x.png) <img src=x onerror=alert(1)> [site](https://example.com) [bad](javascript:alert(1))",
    },
  ];
  const { user, view } = start(friday, `/chats/${CHAT.id}`);
  await user.click(await screen.findByRole("link", { name: "site" }));
  expect(friday.hosted).toEqual(["open https://example.com"]);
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
