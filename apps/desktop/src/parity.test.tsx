// The app's half of the promise that the CLI and the app can do the same things
// (docs/decisions/0017). The capabilities come from Rust. One without an entry in WAYS
// doesn't typecheck, and here each one is really done in the app, by its visible names, and
// must send the messages that the capability says it sends.

import { screen, waitFor, within } from "@testing-library/react";
import { expect, test } from "vitest";
import { CAPABILITIES, type Material } from "./protocol";
import {
  APPROVAL,
  BLOCK,
  CHAT,
  ESSAY,
  EVENT,
  FakeFriday,
  GOAL,
  GOOGLE,
  IPAD,
  LEFTOVER,
  MAIL,
  MOODLE,
  PROPOSAL,
  QUESTION,
  SUGGESTION,
  start,
  TASK,
  WEATHER,
} from "./test/fake";

const PAGE: Material = {
  kind: "theory",
  title: "Limits, with drawings",
  link: "https://found.example/limits",
  why: "short and clear",
};

type App = ReturnType<typeof start>;
type Way = {
  at: string;
  /** Changes what Friday has before the app opens. */
  given?: (friday: FakeFriday) => void;
  /** Does it, and checks what it can beyond the messages. */
  do: (app: App) => Promise<unknown>;
};

const button = (name: string | RegExp) => screen.findByRole("button", { name });
const field = (name: string | RegExp) => screen.findByRole("textbox", { name });

/** Picks from a drop-down list. */
async function pick({ user }: App, label: RegExp, option: string) {
  await user.click(await button(label));
  await user.click(await screen.findByRole("option", { name: option }));
}

const WAYS: Record<keyof typeof CAPABILITIES, Way> = {
  Chat: {
    at: "/work",
    do: async ({ user, friday }) => {
      await user.keyboard("{Meta>}n{/Meta}");
      await user.type(await field("Message to Friday"), "plan my week{Enter}");
      await friday.event({ kind: "text_delta", conversation: CHAT.id, text: "Let me see" });
      await screen.findByText("Let me see");
      expect(friday.all("chat")).toEqual([
        { type: "chat", text: "plan my week", source: "app", key: expect.any(String) },
      ]);
    },
  },
  AskOnce: {
    at: "/work",
    do: async ({ user, friday }) => {
      await user.keyboard("{Meta>}k{/Meta}");
      await user.keyboard("what is due?");
      await user.click(await screen.findByRole("menuitem", { name: "Ask Friday: what is due?" }));
      expect(friday.all("chat")[0]?.text).toBe("what is due?");
    },
  },
  RetryTurn: {
    at: "/chats",
    given: (friday) => {
      friday.unfinished = "When is the exam?";
    },
    do: async ({ user, friday }) => {
      await user.click(await screen.findByRole("link", { name: /Exam prep/ }));
      await user.click(await button("Carry on"));
      expect(friday.all("chat")).toMatchObject([{ conversation: CHAT.id, text: "When is the exam?" }]);
    },
  },
  StopTurn: {
    at: `/chats/${CHAT.id}`,
    do: async ({ user, friday }) => {
      await screen.findByText("When is the exam?");
      await friday.event({ kind: "turn_started", conversation: CHAT.id, text: "hi", source: "cli" });
      await user.click(await button("Stop"));
    },
  },
  ListConversations: {
    at: "/chats",
    do: async ({ user, friday }) => {
      await screen.findByRole("link", { name: /Exam prep/ });
      await user.type(await screen.findByRole("searchbox", { name: "Search conversations" }), "exam");
      await user.click(await screen.findByRole("switch", { name: "Show archived" }));
      await waitFor(() =>
        expect(friday.all("list_conversations")).toContainEqual(
          expect.objectContaining({ search: "exam", include_archived: true }),
        ),
      );
    },
  },
  ReadConversation: {
    at: "/chats",
    do: async ({ user }) => {
      await user.click(await screen.findByRole("link", { name: /Exam prep/ }));
      await screen.findByText("When is the exam?");
    },
  },
  ContinueConversation: {
    at: "/chats",
    do: async ({ user, friday }) => {
      await user.click(await screen.findByRole("link", { name: /Exam prep/ }));
      await user.type(await field("Message to Friday"), "and where?{Enter}");
      expect(friday.all("chat")[0]).toMatchObject({ conversation: CHAT.id, text: "and where?" });
    },
  },
  RenameConversation: {
    at: `/chats/${CHAT.id}`,
    do: async ({ user, friday }) => {
      await screen.findByText("When is the exam?");
      await user.click(await button("Rename"));
      const title = await field("Title");
      await user.clear(title);
      await user.type(title, "Calculus{Enter}");
      expect(friday.all("rename_conversation")[0]?.title).toBe("Calculus");
    },
  },
  ArchiveConversation: {
    at: `/chats/${CHAT.id}`,
    do: async ({ user, friday }) => {
      await screen.findByText("When is the exam?");
      await user.click(await button("Archive"));
      expect(friday.all("archive_conversation")[0]?.archived).toBe(true);
      // And back.
      friday.chats = [{ ...CHAT, archived: true }];
      await friday.event({ kind: "conversation_updated", conversation: { ...CHAT, archived: true } });
      await user.click(await button("Unarchive"));
      expect(friday.all("archive_conversation")[1]?.archived).toBe(false);
    },
  },
  DeleteConversation: {
    at: "/chats",
    do: async ({ user, friday }) => {
      const row = await screen.findByRole("link", { name: /Exam prep/ });
      await user.pointer({ keys: "[MouseRight]", target: row });
      await user.click(await screen.findByRole("menuitem", { name: "Delete…" }));
      await user.click(await button("Delete"));
      expect(friday.all("delete_conversation")).toMatchObject([{ conversation: CHAT.id }]);
    },
  },
  ListApprovals: {
    at: "/work",
    given: (friday) => {
      friday.approvals = [APPROVAL];
    },
    do: async ({ user }) => {
      await user.click(await screen.findByRole("link", { name: /Approvals.*1 waiting/ }));
      await screen.findByText("buy milk");
    },
  },
  AnswerApproval: {
    at: "/approvals",
    given: (friday) => {
      friday.approvals = [APPROVAL];
    },
    do: async ({ user, friday }) => {
      await user.click(await button("Approve"));
      await user.click(await button("Decline"));
      const answer = { type: "answer_approval", approval: APPROVAL.id, source: "app" };
      expect(friday.all("answer_approval")).toEqual([
        { ...answer, approve: true },
        { ...answer, approve: false },
      ]);
    },
  },
  ViewWork: {
    at: "/work",
    do: async ({ user, friday }) => {
      await button("Read chapter 7");
      await user.click(await screen.findByRole("switch", { name: "Show closed" }));
      await screen.findByRole("region", { name: "Dropped" });
      expect(friday.all("list_work").at(-1)?.include_closed).toBe(true);
    },
  },
  CreateGoal: {
    at: "/work",
    do: async (app) => {
      await app.user.click(await button("New goal"));
      await app.user.type(await field("Title"), "Run 10 km");
      await pick(app, /Status/, "Paused");
      await pick(app, /Priority/, "High");
      await app.user.type(screen.getByLabelText("Target date"), "2027-06-01");
      await app.user.type(await field("Notes"), "slowly");
      await app.user.click(await button("Save"));
      expect(app.friday.all("save_goal")).toEqual([
        {
          type: "save_goal",
          title: "Run 10 km",
          status: "paused",
          priority: 1,
          target_date: "2027-06-01",
          notes: "slowly",
        },
      ]);
    },
  },
  EditGoal: {
    at: "/work",
    do: async (app) => {
      await app.user.click(await button("Change Pass Calculus"));
      await app.user.click(await screen.findByRole("menuitemradio", { name: "Paused" }));
      await app.user.click(await button("Pass Calculus"));
      await app.user.clear(await screen.findByLabelText("Target date"));
      await app.user.click(await button("Save"));
      expect(app.friday.all("save_goal")).toEqual([
        { type: "save_goal", id: GOAL.id, status: "paused" },
        { type: "save_goal", id: GOAL.id, target_date: "" },
      ]);
    },
  },
  CreateTask: {
    at: "/work",
    do: async (app) => {
      await app.user.click(await button("New task"));
      await app.user.type(await field("Title"), "Buy a calculator");
      await pick(app, /Status/, "In progress");
      await pick(app, /Priority/, "Low");
      await app.user.type(screen.getByLabelText("Minutes"), "20");
      await app.user.type(screen.getByLabelText("Due date"), "2027-01-10");
      await app.user.type(screen.getByLabelText("Due time"), "18:00");
      await pick(app, /Goal/, GOAL.title);
      await app.user.type(await field("Notes"), "scientific");
      await app.user.click(await button("Save"));
      expect(app.friday.all("save_task")).toEqual([
        {
          type: "save_task",
          title: "Buy a calculator",
          status: "in_progress",
          priority: 3,
          estimate_minutes: 20,
          due: "2027-01-10T18:00",
          goal_id: GOAL.id,
          notes: "scientific",
        },
      ]);
    },
  },
  EditTask: {
    at: "/work",
    do: async (app) => {
      await app.user.click(await button("Change Read chapter 7"));
      await app.user.click(await screen.findByRole("menuitemradio", { name: "Dropped" }));
      await app.user.click(await button("Change Read chapter 7"));
      await app.user.click(await screen.findByRole("menuitemradio", { name: "High" }));
      await app.user.click(await button("Read chapter 7"));
      await app.user.type(await field("Title"), "!");
      await pick(app, /Goal/, "None");
      await app.user.click(await button("Save"));
      expect(app.friday.all("save_task")).toEqual([
        { type: "save_task", id: TASK.id, status: "dropped" },
        { type: "save_task", id: TASK.id, priority: 1 },
        { type: "save_task", id: TASK.id, title: "Read chapter 7!", goal_id: "" },
      ]);
    },
  },
  ArrangeTasks: {
    at: "/work",
    given: (friday) => {
      friday.tasks = [TASK, { ...ESSAY, placed: true }];
    },
    do: async ({ user, friday }) => {
      await user.click(await button(`Change ${ESSAY.title}`));
      await user.click(await screen.findByRole("menuitem", { name: "Move up" }));
      await user.click(await button("Change Read chapter 7"));
      await user.click(await screen.findByRole("menuitem", { name: "Move down" }));
      expect(friday.all("place_task")).toEqual([
        { type: "place_task", task: ESSAY.id, before: TASK.id },
        { type: "place_task", task: TASK.id, before: undefined },
      ]);
      await user.click(await button("Sort To do by due date"));
      expect(friday.all("sort_tasks")).toEqual([{ type: "sort_tasks", status: "todo" }]);
    },
  },
  ViewSchedule: {
    at: "/schedule",
    do: async ({ user, friday }) => {
      await user.click(await button("Next week"));
      await user.click(await button("Previous week"));
      await user.click(await screen.findByRole("switch", { name: "Show cancelled" }));
      await waitFor(() => expect(friday.all("list_schedule").at(-1)?.include_cancelled).toBe(true));
      const [first, second] = friday.all("list_schedule");
      expect(first?.from).not.toBe(second?.from);
    },
  },
  SetEventBusy: {
    at: "/schedule",
    given: (friday) => {
      friday.events = [EVENT];
    },
    do: async (app) => {
      await app.user.click(await button(/Dentist/));
      await screen.findByText("Friday plans around this.");
      await pick(app, /Your time/, "Free");
      expect(app.friday.all("set_event_busy")).toEqual([
        { type: "set_event_busy", event: EVENT.id, busy: false },
      ]);
    },
  },
  ViewPlan: {
    at: "/work",
    given: (friday) => {
      // The plan only has what isn't over yet. Past midnight it would be in the schedule twice, once a day.
      const end = new Date(new Date().setHours(23, 59, 59)).toISOString();
      friday.plan = { ...friday.plan, blocks: [{ ...BLOCK, end }] };
    },
    do: async ({ user }) => {
      expect((await screen.findByRole("region", { name: "Plan" })).textContent).toContain("Read chapter 7");
      await user.click(screen.getByRole("link", { name: /Schedule/ }));
      await button(/Read chapter 7/);
    },
  },
  MakePlan: {
    at: "/work",
    given: (friday) => {
      const short = [{ task_id: TASK.id, title: TASK.title, minutes: 60 }];
      const ways_out = [{ daily_minutes: 240 }, { buffer_hours: 6 }];
      friday.plan = { ...friday.plan, proposal: { ...PROPOSAL, short, ways_out } };
    },
    do: async ({ user, friday }) => {
      await user.click(await button("Plan my work"));
      await user.click(await button("Work up to 4 h a day"));
      await user.click(await button("Finish 6 h before the deadline"));
      expect(friday.all("make_plan")).toEqual([
        { type: "make_plan" },
        { type: "make_plan", daily_minutes: 240 },
        { type: "make_plan", buffer_hours: 6 },
      ]);
    },
  },
  PrepareWork: {
    at: "/work",
    given: (friday) => {
      friday.goals = [GOAL];
      friday.tasks = [{ ...TASK, estimate_minutes: null }];
      const start = new Date(Date.now() + 60_000);
      friday.events = [{ ...EVENT, start: start.toISOString(), end: start.toISOString() }];
    },
    do: async ({ user, friday }) => {
      await user.click(await button(GOAL.title));
      await user.click(await button("Suggest tasks"));
      await user.click(await button(TASK.title));
      await user.click(await button("Suggest an estimate"));
      await user.click(screen.getByRole("link", { name: "Schedule" }));
      await user.click(await button(new RegExp(EVENT.title)));
      await user.click(await button("Prepare for this"));
      // Where the proposal is.
      await screen.findByRole("region", { name: "Work board" });
      expect(friday.all("prepare").map(({ item }) => item)).toEqual([GOAL.id, TASK.id, EVENT.id]);
    },
  },
  SuggestMilestones: {
    at: "/work",
    given: (friday) => {
      friday.goals = [GOAL];
      friday.milestones = [
        { title: "Pass the midterm", target_date: "2027-03-10" },
        { title: "Buy a yacht", target_date: "2027-04-10" },
      ];
    },
    do: async ({ user, friday }) => {
      await user.click(await button(GOAL.title));
      await user.click(await button("Suggest milestones"));
      await user.click(await screen.findByRole("switch", { name: /Buy a yacht/ }));
      expect(friday.all("save_goal")).toEqual([]);
      await user.click(await button("Add 1 milestone"));
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      const kept = { title: "Pass the midterm", target_date: "2027-03-10", parent_id: GOAL.id };
      expect(friday.all("save_goal")).toEqual([{ type: "save_goal", ...kept }]);
    },
  },
  FindMaterial: {
    at: "/work",
    given: (friday) => {
      friday.saved = { ...TASK, material: [PAGE] };
    },
    do: async ({ user, friday }) => {
      await user.click(await button(TASK.title));
      await user.click(await button("Find study material"));
      await user.clear(await field("To practice"));
      expect(friday.all("find_material")).toEqual([]);
      await user.click(await button("Search the web"));
      await user.click(await button(PAGE.title));
      expect(friday.all("find_material")).toEqual([
        { type: "find_material", task: TASK.id, theory: "limits explained", practice: "" },
      ]);
      expect(friday.hosted).toEqual([`open ${PAGE.link}`]);
    },
  },
  DropMaterial: {
    at: "/work",
    given: (friday) => {
      friday.tasks = [{ ...TASK, material: [PAGE] }];
    },
    do: async ({ user, friday }) => {
      await user.click(await button(TASK.title));
      await user.click(await button(`Remove ${PAGE.title}`));
      await waitFor(() => expect(screen.queryByText(PAGE.title)).toBeNull());
      expect(friday.all("drop_material")).toEqual([
        { type: "drop_material", task: TASK.id, link: PAGE.link },
      ]);
    },
  },
  EditSuggestion: {
    at: "/work",
    given: (friday) => {
      friday.plan = { ...friday.plan, proposal: { ...PROPOSAL, suggestions: [SUGGESTION] } };
    },
    do: async ({ user, friday }) => {
      await user.click(await button(/Review limits/));
      const dialog = within(await screen.findByRole("dialog", { name: "Review limits" }));
      await user.clear(dialog.getByLabelText("Minutes"));
      await user.type(dialog.getByLabelText("Minutes"), "60");
      await user.click(dialog.getByRole("button", { name: "Change" }));
      await user.click(dialog.getByRole("button", { name: "Leave out" }));
      const task = { type: "edit_suggestion", plan: PROPOSAL.id, version: 3, task: SUGGESTION.task_id };
      expect(friday.all("edit_suggestion")).toEqual([{ ...task, minutes: 60 }, task]);
    },
  },
  EditPlan: {
    at: "/work",
    given: (friday) => {
      friday.plan = { ...friday.plan, proposal: PROPOSAL };
    },
    do: async ({ user, friday }) => {
      const plan = within(await screen.findByRole("region", { name: "Plan" }));
      await user.click(plan.getByRole("button", { name: /Read chapter 7/ }));
      await user.clear(await screen.findByLabelText("Starts"));
      await user.type(screen.getByLabelText("Starts"), "2027-01-15T16:00");
      await user.clear(screen.getByLabelText("Minutes"));
      await user.type(screen.getByLabelText("Minutes"), "45");
      await user.click(await button("Move"));
      await user.click(await button("Leave out"));
      const block = { type: "edit_plan", plan: PROPOSAL.id, version: 3, block: BLOCK.id };
      expect(friday.all("edit_plan")).toEqual([{ ...block, start: "2027-01-15T16:00", minutes: 45 }, block]);
    },
  },
  AnswerPlan: {
    at: "/work",
    given: (friday) => {
      friday.plan = { ...friday.plan, proposal: PROPOSAL };
    },
    do: async ({ user, friday }) => {
      await user.click(await button("Approve plan"));
      await user.click(await button("Decline"));
      // The version on screen, and no other.
      expect(friday.all("approve_plan")).toEqual([{ type: "approve_plan", plan: PROPOSAL.id, version: 3 }]);
    },
  },
  UndoPlan: {
    at: "/work",
    given: (friday) => {
      friday.plan = { ...friday.plan, can_undo: true };
    },
    do: async ({ user }) => user.click(await button("Undo last plan")),
  },
  CopyPlan: {
    at: "/settings",
    given: (friday) => {
      friday.clients = ["google-plan"];
    },
    do: async ({ user, friday }) => {
      await user.click(await button("Write the plan to Google Calendar"));
      await user.click(await button("Sign in"));
      expect(friday.hosted).toEqual(["sign in to google-plan"]);
      expect(friday.all("set_plan_calendar")).toEqual([]);
      friday.plan = {
        ...friday.plan,
        calendar: { synced_at: new Date().toISOString(), leftovers: 0, asking: 0 },
      };
      friday.signedIn?.();
      await waitFor(() => expect(friday.all("set_plan_calendar")).toHaveLength(1));
      await friday.event({ kind: "plan_updated" });
      await user.click(await button("Stop writing the plan"));
      expect(friday.all("set_plan_calendar").map((message) => message.on)).toEqual([true, false]);
    },
  },
  ClearCalendar: {
    at: "/settings",
    given: (friday) => {
      friday.leftovers = [LEFTOVER];
      friday.question = QUESTION;
      friday.plan = { ...friday.plan, calendar: { leftovers: 1, asking: 1 } };
    },
    do: async ({ user, friday }) => {
      await user.click(await button("Old events"));
      await user.click(await button(/^Delete Read chapter 7/));
      const allow = await button("Allow once");
      await waitFor(() => expect(allow.hasAttribute("disabled")).toBe(false));
      await user.click(allow);
      await waitFor(() => expect(friday.all("answer_leftover")).toHaveLength(1));
    },
  },
  SetBlock: {
    at: "/schedule",
    given: (friday) => {
      friday.plan = {
        ...friday.plan,
        blocks: [BLOCK, { ...BLOCK, id: "other", title: "Essay", status: "done" }],
      };
    },
    do: async ({ user, friday }) => {
      await user.click(await button(/Read chapter 7/));
      for (const answer of ["Done", "Skip", "Not needed"]) await user.click(await button(answer));
      await user.keyboard("{Escape}");
      await user.click(await button(/Essay/));
      await user.click(await button("Take that back"));
      expect(friday.all("set_block").map((message) => message.status)).toEqual([
        "done",
        "skipped",
        "dropped",
        "planned",
      ]);
    },
  },
  MoveBlock: {
    at: "/schedule",
    given: (friday) => {
      friday.plan = { ...friday.plan, blocks: [BLOCK] };
      const free = [{ start: "2027-01-15T18:00", end: "2027-01-15T19:00" }];
      friday.conflict = { type: "conflict", with: ["Dentist"], free };
    },
    do: async ({ user, friday }) => {
      await user.click(await button(/Read chapter 7/));
      await user.clear(await screen.findByLabelText("Starts"));
      await user.type(screen.getByLabelText("Starts"), "2027-01-15T16:00");
      await user.click(await button("Move"));
      const taken = await screen.findByText(/Dentist is at that time/);
      friday.conflict = undefined;
      await user.click(within(taken.parentElement as HTMLElement).getByRole("button"));
      const move = { type: "move_block", block: BLOCK.id, minutes: 60 };
      await waitFor(() =>
        expect(friday.all("move_block")).toEqual([
          { ...move, start: "2027-01-15T16:00" },
          { ...move, start: "2027-01-15T18:00" },
        ]),
      );
    },
  },
  ViewAudit: {
    at: "/audit",
    given: (friday) => {
      const entry = friday.audit[0];
      if (entry) friday.audit = Array.from({ length: 50 }, (_, index) => ({ ...entry, id: 90 - index }));
    },
    do: async (app) => {
      await app.user.click(await button("Show older"));
      expect(app.friday.all("list_audit").at(-1)?.before).toBe(41);
      await pick(app, /Outcome/, "Declined");
      await pick(app, /Conversation/, "Exam prep");
      await waitFor(() =>
        expect(app.friday.all("list_audit").at(-1)).toMatchObject({
          outcome: "declined",
          conversation: CHAT.id,
        }),
      );
    },
  },
  ViewSettings: {
    at: "/settings",
    do: () => screen.findByText("/scratch/friday.toml"),
  },
  EditSettings: {
    at: "/settings",
    do: async (app) => {
      await pick(app, /Provider/, "ollama");
      const model = await field("Model");
      await app.user.clear(model);
      await app.user.type(model, "llama");
      const then = await field("After its daily limit");
      await app.user.clear(then);
      await app.user.type(then, "llama-2, llama-3");
      await pick(app, /For private content/, "ollama");
      await pick(app, /When the internet is down/, "ollama (qwen3:8b)");
      await app.user.type(await field("What it calls you"), "boss");
      await app.user.type(await field("Persona"), "Dry humor");
      await app.user.type(await field(/Assistant.s name/), "!");
      const form = screen.getByRole("region", { name: "Assistant" });
      await app.user.click(within(form).getByRole("button", { name: "Save" }));
      expect(app.friday.all("update_settings")).toEqual([
        {
          type: "update_settings",
          default_provider: "ollama",
          private_provider: "ollama",
          offline_provider: "ollama",
          models: { ollama: "llama" },
          fallback_models: { ollama: ["llama-2", "llama-3"] },
          assistant_name: "Friday!",
          user_name: "boss",
          persona: "Dry humor",
        },
      ]);

      const planning = within(screen.getByRole("region", { name: "Planning" }));
      const retype = async (label: string, text: string) => {
        await app.user.clear(planning.getByLabelText(label));
        if (text) await app.user.type(planning.getByLabelText(label), text);
      };
      await retype("Study hours", "16:00-22:00");
      await retype("Saturday", "10:00-14:00");
      await retype("Sunday", "");
      await retype("Longest block (minutes)", "60");
      await retype("Shortest block (minutes)", "20");
      await retype("Break between blocks (minutes)", "10");
      await retype("Most work in a day (minutes)", "240");
      await retype("Done before a deadline (hours)", "12");
      await app.user.click(planning.getByRole("switch", { name: /^Suggest how to prepare/ }));
      await app.user.click(planning.getByRole("button", { name: "Save" }));
      expect(app.friday.all("update_settings")[1]).toEqual({
        type: "update_settings",
        models: {},
        planner: {
          study_hours: "16:00-22:00",
          days: { sat: "10:00-14:00", sun: "" },
          longest_block_minutes: 60,
          shortest_block_minutes: 20,
          break_minutes: 10,
          daily_minutes: 240,
          buffer_hours: 12,
          suggest: false,
        },
      });
    },
  },
  InitConfig: {
    at: "/settings",
    given: (friday) => {
      friday.settings = { ...friday.settings, exists: false };
    },
    do: async ({ user }) => user.click(await button("Create friday.toml")),
  },
  SaveKey: {
    at: "/settings",
    do: async ({ user, friday }) => {
      const key = await screen.findByLabelText<HTMLInputElement>("Key for gemini");
      expect(key.type).toBe("password");
      await user.type(key, "not-a-key{Enter}");
      await screen.findByText("Saved in the keychain.");
      expect(friday.hosted).toEqual(["save gemini (9 characters)"]);
      expect(key.value).toBe("");
      await user.type(await screen.findByLabelText("Key for tavily"), "another{Enter}");
      await waitFor(() => expect(friday.hosted).toContain("save tavily (7 characters)"));
    },
  },
  RemoveKey: {
    at: "/settings",
    do: async ({ user, friday }) => {
      await user.click(await button("Remove the key for gemini"));
      await screen.findByText("Removed.");
      expect(friday.hosted).toEqual(["remove gemini"]);
    },
  },
  ViewIntegrations: {
    at: "/settings",
    do: async () => {
      const weather = await screen.findByRole("listitem", { name: "Weather" });
      expect(weather.textContent).toMatch(/connected.*2 tools · last refresh/);
    },
  },
  SignIn: {
    at: "/settings",
    given: (friday) => {
      friday.integrations = [MOODLE];
    },
    do: async ({ user, friday }) => {
      await user.click(await button("Connect Moodle"));
      await user.click(await button("Open Moodle"));
      const link = "friday://token=c2VjcmV0";
      await user.type(await screen.findByLabelText("Link"), link);
      await user.click(await button("Connect"));
      expect(friday.hosted).toEqual(["open Moodle", `save the link (${link.length} characters)`]);
      expect(friday.all("connect_integration")).toEqual([{ type: "connect_integration", name: "moodle" }]);
      // What signs in never goes to the daemon.
      expect(JSON.stringify(friday.sent)).not.toContain("c2VjcmV0");
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    },
  },
  ConnectIntegration: {
    at: "/settings",
    given: (friday) => {
      friday.integrations = [{ ...WEATHER, state: "disconnected", tools: 0 }];
    },
    do: async ({ user, friday }) => {
      await user.click(await button("Connect Weather"));
      expect(friday.all("connect_integration")).toEqual([{ type: "connect_integration", name: "weather" }]);
    },
  },
  DisconnectIntegration: {
    at: "/settings",
    given: (friday) => {
      friday.integrations = [{ ...GOOGLE, state: "connected" }];
    },
    do: async ({ user, friday }) => {
      await user.click(await button("Disconnect Google"));
      const sheet = within(await screen.findByRole("dialog", { name: "Disconnect Google?" }));
      await sheet.findByText(/The 2 events .* with your notes on one of them/);
      await sheet.findByText(/the copy of your plan there probably stops/);
      expect(friday.all("disconnect_integration")).toEqual([]);
      await user.click(sheet.getByRole("button", { name: "Disconnect" }));
      expect(friday.all("disconnect_integration")).toEqual([
        { type: "disconnect_integration", name: "google" },
      ]);
    },
  },
  ChooseCalendars: {
    at: "/settings",
    given: (friday) => {
      const calendars = [
        { id: "me", name: "Ana", chosen: true, busy_only: false },
        { id: "classes", name: "Classes", chosen: false, busy_only: false },
        { id: "boss", name: "Boss", chosen: false, busy_only: true },
      ];
      friday.integrations = [{ ...GOOGLE, state: "connected", calendars, held_back: 2 }];
    },
    do: async ({ user, friday }) => {
      const google = within(await screen.findByRole("listitem", { name: "Google" }));
      google.getByText("Reading 1 of 3 calendars.");
      google.getByText(/no longer lets programs like Friday read 2 events/);
      await user.click(google.getByRole("button", { name: "Choose calendars" }));
      const sheet = within(await screen.findByRole("dialog", { name: "Calendars in Google" }));
      expect(sheet.queryByRole("switch", { name: "Boss" })).toBeNull();
      await user.click(sheet.getByRole("switch", { name: "Classes" }));
      await user.click(sheet.getByRole("switch", { name: "Ana" }));
      sheet.getByText(/leave the Schedule/);
      await user.click(sheet.getByRole("button", { name: "Save" }));
      expect(friday.all("choose_calendars")).toEqual([
        { type: "choose_calendars", name: "google", calendars: ["classes"] },
      ]);
    },
  },
  ChooseMailAccount: {
    at: "/settings",
    given: (friday) => {
      friday.integrations = [MAIL];
    },
    do: async ({ user, friday }) => {
      await user.click(await button("Connect Mail on this Mac"));
      expect(friday.all("list_mail_accounts")).toEqual([]);
      await user.click(await button("Show the accounts in Mail"));
      // The likely one is offered first.
      const outlook = await screen.findByRole("switch", { name: "This is my Outlook mail" });
      expect((outlook as HTMLInputElement).checked).toBe(true);
      screen.getByRole("button", { name: /School/ });
      expect(document.body.textContent).not.toContain("id-school");
      await user.click(await button("Read this account"));
      expect(friday.all("choose_mail_account")).toEqual([
        { type: "choose_mail_account", account: "id-school", is_outlook: true },
      ]);
    },
  },
  RefreshIntegration: {
    at: "/settings",
    do: async ({ user }) => user.click(await button("Refresh Weather")),
  },
  ViewBackups: {
    at: "/settings",
    given: (friday) => {
      friday.backups.problem = "the disk isn't there";
    },
    do: async () => {
      const list = await screen.findByRole("list", { name: "Backups" });
      expect(list.textContent).toMatch(/2027.*1\.2 MB/);
      screen.getByText("The last backup didn’t work: the disk isn't there");
    },
  },
  MakeBackup: {
    at: "/settings",
    do: async ({ user }) => user.click(await button("Back up now")),
  },
  SetBackups: {
    at: "/settings",
    do: async ({ user, friday }) => {
      await user.click(await screen.findByRole("switch", { name: "Back up every night" }));
      await user.type(await field(/^Folder/), "~/Safe");
      const panel = within(await screen.findByRole("region", { name: "Backups" }));
      await user.click(panel.getByRole("button", { name: "Save" }));
      expect(friday.all("set_backups")).toEqual([
        { type: "set_backups", nightly: false },
        { type: "set_backups", folder: "~/Safe" },
      ]);
    },
  },
  SetPassphrase: {
    at: "/settings",
    given: (friday) => {
      friday.backups = { ...friday.backups, nightly: false, has_passphrase: false };
    },
    do: async ({ user, friday }) => {
      // Without one, turning backups on asks for it first.
      await user.click(await screen.findByRole("switch", { name: "Back up every night" }));
      const sheet = within(await screen.findByRole("dialog", { name: "Passphrase for your backups" }));
      sheet.getByText(/Keep it somewhere else too/);
      const first = sheet.getByLabelText<HTMLInputElement>("Passphrase");
      expect(first.type).toBe("password");
      await user.type(first, "seven lazy otters");
      const second = sheet.getByLabelText("The same again");
      await user.type(second, "seven lazy ottrs{Enter}");
      await sheet.findByText(/aren't the same/);
      await user.clear(second);
      await user.type(second, "seven lazy otters{Enter}");
      await waitFor(() => expect(friday.hosted).toEqual(["save a passphrase (17 characters)"]));
      await waitFor(() =>
        expect(friday.all("set_backups")).toEqual([{ type: "set_backups", nightly: true }]),
      );
    },
  },
  RestoreBackup: {
    at: "/settings",
    do: async ({ user, friday }) => {
      await user.click(await button(/^Restore the backup from/));
      await user.type(await screen.findByLabelText("The backup’s passphrase"), "otters{Enter}");
      const sheet = within(await screen.findByRole("dialog", { name: "Restore this backup?" }));
      sheet.getByText(/3 conversations, 1 task and 0 events/);
      expect(friday.all("apply_restore")).toEqual([]);
      await user.click(sheet.getByRole("button", { name: "Restore" }));
      // Friday starts again, and then the app says where the old files are.
      await friday.lose();
      await screen.findByRole("dialog", { name: "Restored" }, { timeout: 4000 });
      screen.getByText("/scratch/before-restore-20270106T000000Z");
    },
  },
  ViewCloud: {
    at: "/settings",
    given: (friday) => {
      friday.cloud = {
        ...friday.cloud,
        waiting: 3,
        problem: "Supabase can't be reached",
        room: "nearly_full",
      };
    },
    do: async () => {
      const panel = within(await screen.findByRole("region", { name: "Cloud copy" }));
      await panel.findByText(/3 changes still to send.*62 of 500 MB/);
      panel.getByText(/It has to wait: Supabase can't be reached\. Nothing is lost/);
      panel.getByText(/It’s nearly full/);
    },
  },
  SetUpCloud: {
    at: "/settings",
    given: (friday) => {
      friday.cloud = { ...friday.cloud, state: "off", has_connection: false };
    },
    do: async ({ user, friday }) => {
      // Without a connection, turning it on asks for one first.
      await user.click(await screen.findByRole("switch", { name: "Keep a copy in the cloud" }));
      const sheet = within(await screen.findByRole("dialog", { name: "Set up the cloud copy" }));
      await user.type(sheet.getByLabelText("Password for the role"), "abcdefgh12345678");
      await user.type(sheet.getByLabelText("The password again"), "abcdefgh12345678{Enter}");
      expect((await sheet.findByLabelText<HTMLTextAreaElement>("Script")).value).toBe("-- the script");
      await user.click(sheet.getByRole("button", { name: "Copy the script" }));
      expect(await navigator.clipboard.readText()).toBe("-- the script");
      const connection = sheet.getByLabelText<HTMLInputElement>("Connection");
      expect(connection.type).toBe("password");
      await user.type(connection, "postgresql://x{Enter}");
      await waitFor(() =>
        expect(friday.hosted).toEqual(["make a script (16 characters)", "save supabase (14 characters)"]),
      );
      await waitFor(() => expect(friday.all("turn_on_cloud")).toHaveLength(1));
    },
  },
  TurnOnCloud: {
    at: "/settings",
    given: (friday) => {
      friday.cloud = { ...friday.cloud, state: "off" };
    },
    do: async ({ user }) =>
      user.click(await screen.findByRole("switch", { name: "Keep a copy in the cloud" })),
  },
  TurnOffCloud: {
    at: "/settings",
    do: async ({ user, friday }) => {
      await user.click(await button("Delete the copy"));
      const sheet = within(await screen.findByRole("dialog", { name: "Delete the cloud copy?" }));
      expect(friday.all("turn_off_cloud")).toEqual([]);
      await user.click(sheet.getByRole("button", { name: "Delete the copy" }));
      await waitFor(() =>
        expect(friday.all("turn_off_cloud")).toEqual([{ type: "turn_off_cloud", delete: true }]),
      );
    },
  },
  CheckCloud: {
    at: "/settings",
    do: async ({ user }) => {
      await user.click(await button("Check the copy"));
      const sheet = within(await screen.findByRole("dialog", { name: "Check the cloud copy" }));
      await user.click(sheet.getByRole("button", { name: "Download and check" }));
      await sheet.findByText("12 the same, 1 still to be sent");
      sheet.getByText("4 the same, 1 different, 2 only in the cloud");
      sheet.getByText(/doesn’t have exactly what’s here/);
    },
  },
  ReplaceCloud: {
    at: "/settings",
    given: (friday) => {
      friday.cloud = { ...friday.cloud, state: "asks", why: "found" };
    },
    do: async ({ user, friday }) => {
      await screen.findByText(/There’s a copy already that this computer didn’t write/);
      await user.click(await button("Compare both"));
      await user.click(await button("Look at both"));
      const sheet = within(await screen.findByRole("dialog", { name: "Replace the cloud copy?" }));
      sheet.getByText(/12 chats, last changed/);
      sheet.getByText("3 chats");
      await user.click(sheet.getByRole("switch", { name: /Delete the old one first/ }));
      sheet.getByText(/you only have your backups/);
      await user.click(sheet.getByRole("button", { name: "Write the new copy" }));
      await waitFor(() =>
        expect(friday.all("replace_cloud")).toEqual([
          { type: "replace_cloud", seen: "1:abc", delete_first: true },
        ]),
      );
    },
  },
  TakeOverCloud: {
    at: "/settings",
    given: (friday) => {
      friday.cloud = { ...friday.cloud, state: "off", has_connection: false, has_passphrase: false };
      friday.opensCopy = false;
    },
    do: async ({ user, friday }) => {
      await user.click(await button("Take over from another computer"));
      const sheet = within(await screen.findByRole("dialog", { name: "Take over from the cloud copy" }));
      await user.type(sheet.getByLabelText("Connection"), "postgresql://x");
      await user.type(sheet.getByLabelText("The copy’s passphrase"), "lions{Enter}");
      await sheet.findByText(/doesn’t open the copy/);
      await user.clear(sheet.getByLabelText("The copy’s passphrase"));
      await user.type(sheet.getByLabelText("The copy’s passphrase"), "otters{Enter}");
      await sheet.findByText(/12 chats, last changed/);
      expect(friday.all("take_over_cloud")).toEqual([]);
      await user.click(sheet.getByRole("button", { name: "Take over" }));
      await waitFor(() =>
        expect(friday.all("take_over_cloud")).toEqual([{ type: "take_over_cloud", seen: "1:abc" }]),
      );
      await friday.lose();
      await screen.findByRole("dialog", { name: "This computer has taken over" }, { timeout: 4000 });
      screen.getByText("/scratch/before-takeover-20270106T000000Z");
      screen.getByText("/scratch/unsent-20270106T000000Z.json");
    },
  },
  ViewUnsent: {
    at: "/settings",
    given: (friday) => {
      friday.cloud = { ...friday.cloud, state: "taken", why: "claimed", waiting: 4 };
    },
    do: async ({ user }) => {
      await screen.findByText(/Another computer has taken over, so Friday only reads here/);
      await user.click(await button("What wasn’t sent"));
      const list = await screen.findByRole("list", { name: "What wasn’t sent" });
      expect(list.textContent).toMatch(
        /tasks: Read chapter 3.*messages: Exam prep \(2\).*chats, deleted here/,
      );
    },
  },
  ViewDevices: {
    at: "/settings",
    given: (friday) => {
      friday.remote.problem = "port 7433 is taken";
    },
    do: async () => {
      const list = await screen.findByRole("list", { name: "Devices" });
      expect(list.textContent).toMatch(/iPad.*connected/);
      screen.getByText("Your devices can’t reach Friday: port 7433 is taken");
    },
  },
  SetRemote: {
    at: "/settings",
    do: async ({ user, friday }) => {
      const panel = within(await screen.findByRole("region", { name: "Devices" }));
      await user.click(await panel.findByRole("switch", { name: "Let my devices reach Friday" }));
      const address = panel.getByRole("textbox", { name: /^Address/ });
      await user.clear(address);
      await user.type(address, "https://other.example");
      await user.click(panel.getByRole("button", { name: "Save" }));
      expect(friday.all("set_remote")).toEqual([
        { type: "set_remote", enabled: false },
        { type: "set_remote", address: "https://other.example" },
      ]);
    },
  },
  PairDevice: {
    at: "/settings",
    do: async ({ user, friday }) => {
      const invite = async () => {
        await user.click(await button("Pair a device"));
        await user.click(await button("Show the code"));
        await screen.findByText("ABCD-EFGH");
      };
      await invite();
      screen.getByRole("img", { name: "The address, to scan" });
      await user.click(await button("Cancel"));
      expect(friday.all("cancel_pairing")).toHaveLength(1);
      // It says so by itself once the phone has it.
      await invite();
      friday.remote = {
        ...friday.remote,
        devices: [...friday.remote.devices, { ...IPAD, name: "iPhone" }],
      };
      await friday.event({ kind: "devices_updated" });
      const sheet = within(await screen.findByRole("dialog", { name: "iPhone is paired" }));
      await user.click(sheet.getByRole("button", { name: "Done" }));
      expect(friday.all("cancel_pairing")).toHaveLength(1);
    },
  },
  RevokeDevice: {
    at: "/settings",
    do: async ({ user, friday }) => {
      await user.click(await button("Revoke iPad"));
      const sheet = within(await screen.findByRole("dialog", { name: "Take away iPad’s access?" }));
      expect(friday.all("revoke_device")).toEqual([]);
      await user.click(sheet.getByRole("button", { name: "Revoke" }));
      expect(friday.all("revoke_device")).toEqual([{ type: "revoke_device", device: "iPad" }]);
    },
  },
  Status: {
    at: "/work",
    given: (friday) => {
      friday.status = { ...friday.status, planning: { reviewed_at: "2027-01-05T07:00:00.000Z" } };
    },
    do: async () => {
      const status = await screen.findByRole("status", { name: "Friday’s status" });
      expect(status.textContent).toMatch(/Ready.*gemini-x.*Plan checked/);
    },
  },
  StartDaemon: {
    at: "/work",
    given: (friday) => {
      friday.running = false;
    },
    do: async ({ user, friday }) => {
      await user.click(await button("Start Friday"));
      expect(friday.hosted).toEqual(["start"]);
      // It connects by itself.
      await screen.findByRole("heading", { name: "Work board" }, { timeout: 4000 });
    },
  },
  Watch: {
    at: "/work",
    do: async ({ friday }) => {
      await button("Read chapter 7");
      friday.tasks = [{ ...TASK, title: "Read chapter 8" }];
      await friday.event({
        kind: "work_updated",
        item: "task",
        id: TASK.id,
        title: "Read chapter 8",
        status: "todo",
      });
      await button("Read chapter 8");
    },
  },
};

test.each(Object.entries(WAYS))("%s", async (id, way) => {
  const friday = new FakeFriday();
  way.given?.(friday);
  await way.do(start(friday, way.at));
  const kinds = new Set(friday.sent.map((message) => message.type));
  for (const message of CAPABILITIES[id as keyof typeof CAPABILITIES]) {
    expect(kinds, `${id} should send ${message}`).toContain(message);
  }
});
