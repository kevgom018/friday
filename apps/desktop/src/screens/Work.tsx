// The work board: what Friday keeps working on. Goals on the left, their tasks by status. A task can
// be dragged to another column, onto a goal, or up and down; the menus and forms do the same.

import { useRef, useState } from "react";
import {
  Button,
  Header,
  Menu,
  MenuItem,
  MenuSection,
  MenuTrigger,
  Popover,
  type Selection,
  useDrag,
  useDrop,
} from "react-aria-components";
import { due, isoDate, minutes, words } from "../format";
import type { Goal, GoalChanges, GoalStatus, Task, TaskChanges, TaskStatus } from "../protocol";
import { useChange, useFriday, useRead } from "../state/friday";
import { go } from "../state/route";
import { useIsNarrow } from "../state/screen";
import { Icon } from "../ui/icons";
import {
  Action,
  Badge,
  Choice,
  Empty,
  Field,
  IconAction,
  More,
  Problem,
  ScreenHeader,
  Sheet,
  Toggle,
} from "../ui/parts";
import { Milestones, StudyMaterial } from "./Advice";
import { PlanPanel, Prepare } from "./Plan";

const GOAL_STATUSES = [
  { id: "active", label: "Active" },
  { id: "paused", label: "Paused" },
  { id: "done", label: "Done" },
  { id: "dropped", label: "Dropped" },
] as const satisfies { id: GoalStatus; label: string }[];

const TASK_STATUSES = [
  { id: "in_progress", label: "In progress" },
  { id: "todo", label: "To do" },
  { id: "paused", label: "Paused" },
  { id: "done", label: "Done" },
  { id: "dropped", label: "Dropped" },
] as const satisfies { id: TaskStatus; label: string }[];

const PRIORITIES = [
  { id: "1", label: "High" },
  { id: "2", label: "Normal" },
  { id: "3", label: "Low" },
] as const;
type Priority = (typeof PRIORITIES)[number]["id"];

/** `#/work/new-task` opens the form, so ⌘K can too. */
export const NEW_TASK = "new-task";
export const NEW_GOAL = "new-goal";

type Editing = { kind: "goal"; goal?: Goal } | { kind: "task"; task?: Task };

export function Work({ id }: { id?: string }) {
  const isNarrow = useIsNarrow();
  const [closed, setClosed] = useState(false);
  const [open, setOpen] = useState<Editing>();
  const { data, error } = useRead({ type: "list_work", include_closed: closed }, "work");
  const change = useChange();
  const goals = data?.goals ?? [];
  const tasks = data?.tasks ?? [];
  const editing: Editing | undefined =
    id === NEW_TASK ? { kind: "task" } : id === NEW_GOAL ? { kind: "goal" } : open;
  const close = () => {
    setOpen(undefined);
    if (id) go("work");
  };
  const shown = closed ? TASK_STATUSES : TASK_STATUSES.slice(0, 3);
  // While it lasts, the drag itself doesn't say what is being dragged.
  const [dragging, setDragging] = useState<Task>();
  const save = (id: string, changes: TaskChanges) => change.send({ type: "save_task", id, ...changes });
  const placeBefore = (task: Task, before?: Task) =>
    change.send({ type: "place_task", task: task.id, before: before?.id });
  const plan = () => void change.send({ type: "make_plan" });
  const newGoal = () => setOpen({ kind: "goal" });
  const newTask = () => setOpen({ kind: "task" });
  return (
    <section className="screen" aria-label="Work board">
      <ScreenHeader title="Work board">
        {isNarrow ? (
          <>
            <IconAction icon="plus" label="New task" onPress={newTask} />
            <More
              items={[
                { label: "Plan my work", onAction: plan },
                { label: "New goal", onAction: newGoal },
                { label: closed ? "Hide closed" : "Show closed", onAction: () => setClosed(!closed) },
              ]}
            />
          </>
        ) : (
          <>
            <Toggle isSelected={closed} onChange={setClosed}>
              Show closed
            </Toggle>
            <Action icon="schedule" isDisabled={change.busy} onPress={plan}>
              Plan my work
            </Action>
            <Action icon="plus" onPress={newGoal}>
              New goal
            </Action>
            <Action tone="primary" icon="plus" onPress={newTask}>
              New task
            </Action>
          </>
        )}
      </ScreenHeader>
      <Problem>{error?.message ?? change.error}</Problem>
      <PlanPanel />
      {data && goals.length === 0 && tasks.length === 0 ? (
        <Empty title="The board is clear">
          Add a goal and the tasks that lead to it, or tell Friday in a chat: “I have a Calculus exam on May
          20”.
        </Empty>
      ) : (
        <div className="board">
          <Column title="Goals" count={goals.length}>
            {withMilestones(goals).map(({ goal, isBelow }) => (
              <Card
                key={goal.id}
                isBelow={isBelow}
                onDropTask={
                  dragging && isOpen(goal.status) && dragging.goal_id !== goal.id
                    ? () => save(dragging.id, { goal_id: goal.id })
                    : undefined
                }
                title={goal.title}
                priority={goal.priority}
                status={goal.status}
                statuses={GOAL_STATUSES}
                showStatus
                onOpen={() => setOpen({ kind: "goal", goal })}
                onChange={(changes) => change.send({ type: "save_goal", id: goal.id, ...changes })}
              >
                {goal.target_date && <Due text={goal.target_date} isOpen={isOpen(goal.status)} />}
                <span>{openTasks(tasks, goal)}</span>
              </Card>
            ))}
          </Column>
          {shown.map(({ id: status, label }) => {
            const here = tasks.filter((task) => task.status === status);
            return (
              <Column
                key={status}
                title={label}
                count={here.length}
                onSort={
                  here.some((task) => task.placed)
                    ? () => change.send({ type: "sort_tasks", status })
                    : undefined
                }
                onDropTask={
                  dragging && (dragging.status !== status || here.at(-1)?.id !== dragging.id)
                    ? () =>
                        dragging.status === status ? placeBefore(dragging) : save(dragging.id, { status })
                    : undefined
                }
              >
                {here.map((task, index) => (
                  <Card
                    key={task.id}
                    onDrag={(isDragging) => setDragging(isDragging ? task : undefined)}
                    onDropBeside={
                      dragging?.status === status && dragging.id !== task.id
                        ? (side) => {
                            const others = here.filter((it) => it.id !== dragging.id);
                            const at = others.indexOf(task) + (side === "below" ? 1 : 0);
                            void placeBefore(dragging, others[at]);
                          }
                        : undefined
                    }
                    onUp={index > 0 ? () => placeBefore(task, here[index - 1]) : undefined}
                    onDown={index < here.length - 1 ? () => placeBefore(task, here[index + 2]) : undefined}
                    title={task.title}
                    priority={task.priority}
                    status={task.status}
                    statuses={TASK_STATUSES}
                    onOpen={() => setOpen({ kind: "task", task })}
                    onChange={(changes) => save(task.id, changes)}
                  >
                    {task.due && <Due text={task.due} isOpen={isOpen(task.status)} />}
                    {task.estimate_minutes !== null && <span>{minutes(task.estimate_minutes)}</span>}
                    {task.goal_id && <span>{goals.find((goal) => goal.id === task.goal_id)?.title}</span>}
                    {task.material && <span>{count(task.material.length, "page")}</span>}
                    {task.imported && <Source task={task} />}
                  </Card>
                ))}
              </Column>
            );
          })}
        </div>
      )}
      {editing?.kind === "goal" && <GoalForm goal={editing.goal} goals={goals} onClose={close} />}
      {editing?.kind === "task" && <TaskForm task={editing.task} goals={goals} onClose={close} />}
    </section>
  );
}

/** Each goal followed by its milestones. One whose goal is closed, and not shown, stands alone. */
function withMilestones(goals: Goal[]): { goal: Goal; isBelow: boolean }[] {
  const shown = new Set(goals.map((goal) => goal.id));
  const top = goals.filter((goal) => !(goal.parent_id && shown.has(goal.parent_id)));
  return top.flatMap((goal) => [
    { goal, isBelow: false },
    ...goals.filter((it) => it.parent_id === goal.id).map((goal) => ({ goal, isBelow: true })),
  ]);
}

const isOpen = (status: GoalStatus | TaskStatus) => status !== "done" && status !== "dropped";

const count = (many: number, what: string) => `${many} ${what}${many === 1 ? "" : "s"}`;

const openTasks = (tasks: Task[], goal: Goal) =>
  count(tasks.filter((task) => task.goal_id === goal.id && isOpen(task.status)).length, "open task");

function Due({ text, isOpen }: { text: string; isOpen: boolean }) {
  const { label, late } = due(text);
  return late && isOpen ? <Badge tone="bad">late · {label}</Badge> : <span>{label}</span>;
}

/** Where an imported task comes from, and what's to know about it there. */
function Source({ task: { source, imported } }: { task: Task }) {
  return (
    <>
      <span>{words(source)}</span>
      {imported?.submitted && <Badge tone="ok">handed in</Badge>}
      {imported?.gone && <Badge tone="warn">no longer in {words(source)}</Badge>}
    </>
  );
}

/** The part of an imported task that can only be changed where it comes from. */
function FromSource({ task }: { task: Task }) {
  const { openLink } = useFriday();
  const { error, run } = useChange();
  const link = task.imported?.link;
  return (
    <div className="from-source">
      <p className="card-meta mono">
        {task.due && <span>{due(task.due).label}</span>}
        <Source task={task} />
      </p>
      {task.imported?.description && <p className="description">{task.imported.description}</p>}
      <p className="hint">
        The title, date and description come from {words(task.source)} and change there. The rest is yours.
      </p>
      {link && <Action onPress={() => run(() => openLink(link))}>Open in {words(task.source)}</Action>}
      <Problem>{error}</Problem>
    </div>
  );
}

/** What's dragged on this screen, so that nothing from outside counts. */
const TASK = "application/x-friday-task";

/** Takes a dragged task while there's something to do with it. The innermost one that does gets it. */
function useTaskDrop(
  ref: React.RefObject<HTMLElement | null>,
  onDrop: ((y: number) => void) | undefined,
  onMove?: (y: number) => void,
) {
  return useDrop({
    ref,
    isDisabled: !onDrop,
    getDropOperation: (types) => (types.has(TASK) ? "move" : "cancel"),
    onDropMove: ({ y }) => onMove?.(y),
    onDrop: ({ y }) => onDrop?.(y),
  });
}

type ColumnProps = {
  title: string;
  count: number;
  /** Puts it back in order. Only when it's in one of the user's own. */
  onSort?: () => void;
  onDropTask?: () => void;
  children: React.ReactNode;
};

function Column({ title, count, onSort, onDropTask, children }: ColumnProps) {
  const ref = useRef<HTMLElement>(null);
  const { dropProps, isDropTarget } = useTaskDrop(ref, onDropTask);
  return (
    <section
      {...dropProps}
      ref={ref}
      className={`column ${isDropTarget ? "drop-target" : ""}`}
      aria-label={title}
    >
      <h2>
        {title} <span className="mono hint">{count}</span>
        {onSort && (
          <Action tone="quiet" aria-label={`Sort ${title} by due date`} onPress={onSort}>
            Sort by due date
          </Action>
        )}
      </h2>
      <ul>{children}</ul>
      {count === 0 && <p className="hint padded">None</p>}
    </section>
  );
}

type CardProps<S extends string> = {
  title: string;
  priority: number;
  status: S;
  statuses: readonly { id: S; label: string }[];
  showStatus?: boolean;
  /** A milestone, under its goal. */
  isBelow?: boolean;
  onOpen: () => void;
  onChange: (changes: { status?: S; priority?: number }) => void;
  /** Only tasks are dragged. */
  onDrag?: (isDragging: boolean) => void;
  /** A task was dropped on this one, which is a goal. */
  onDropTask?: () => void;
  /** Another task of the same column was dropped above or below this one. */
  onDropBeside?: (side: Side) => void;
  onUp?: () => void;
  onDown?: () => void;
  children: React.ReactNode;
};

type Side = "above" | "below";

function Card<S extends string>({
  title,
  priority,
  status,
  statuses,
  showStatus,
  isBelow,
  onOpen,
  onChange,
  onDrag,
  onDropTask,
  onDropBeside,
  onUp,
  onDown,
  children,
}: CardProps<S>) {
  const chosen = (selection: Selection) => (selection === "all" ? undefined : [...selection][0]);
  const ref = useRef<HTMLLIElement>(null);
  const [side, setSide] = useState<Side>("above");
  const sideAt = (y: number): Side => (y > (ref.current?.offsetHeight ?? 0) / 2 ? "below" : "above");
  const { dragProps, isDragging } = useDrag({
    isDisabled: !onDrag,
    // The menu does the same with the keyboard, so there's no second way to explain.
    hasDragButton: true,
    getItems: () => [{ [TASK]: title }],
    getAllowedDropOperations: () => ["move"],
    onDragStart: () => onDrag?.(true),
    onDragEnd: () => onDrag?.(false),
  });
  const drop = onDropTask ?? (onDropBeside && ((y: number) => onDropBeside(sideAt(y))));
  const { dropProps, isDropTarget } = useTaskDrop(ref, drop, (y) => setSide(sideAt(y)));
  const target = isDropTarget ? (onDropBeside ? `drop-${side}` : "drop-target") : "";
  return (
    <li
      {...(onDrag ? dragProps : {})}
      {...dropProps}
      ref={ref}
      className={`card priority-${priority} ${isBelow ? "below" : ""} ${isDragging ? "dragged" : ""} ${target}`}
    >
      <Button className="card-title" onPress={onOpen}>
        {title}
      </Button>
      <MenuTrigger>
        <Button className="icon-action" aria-label={`Change ${title}`}>
          <Icon name="more" />
        </Button>
        <Popover className="popover">
          <Menu className="menu">
            <MenuSection
              selectionMode="single"
              disallowEmptySelection
              selectedKeys={[status]}
              onSelectionChange={(selection) => onChange({ status: chosen(selection) as S })}
            >
              <Header>Status</Header>
              {statuses.map(({ id, label }) => (
                <MenuItem key={id} id={id} className="menu-item">
                  {label}
                </MenuItem>
              ))}
            </MenuSection>
            <MenuSection
              selectionMode="single"
              disallowEmptySelection
              selectedKeys={[String(priority)]}
              onSelectionChange={(selection) => onChange({ priority: Number(chosen(selection)) })}
            >
              <Header>Priority</Header>
              {PRIORITIES.map(({ id, label }) => (
                <MenuItem key={id} id={id} className="menu-item">
                  {label}
                </MenuItem>
              ))}
            </MenuSection>
            {(onUp || onDown) && (
              <MenuSection>
                <Header>Order</Header>
                {onUp && (
                  <MenuItem className="menu-item" onAction={onUp}>
                    Move up
                  </MenuItem>
                )}
                {onDown && (
                  <MenuItem className="menu-item" onAction={onDown}>
                    Move down
                  </MenuItem>
                )}
              </MenuSection>
            )}
          </Menu>
        </Popover>
      </MenuTrigger>
      <p className="card-meta mono">
        {showStatus && status !== "active" && <Badge tone="idle">{status}</Badge>}
        {priority === 1 && <Badge tone="warn">high</Badge>}
        {priority === 3 && <Badge tone="idle">low</Badge>}
        {children}
      </p>
    </li>
  );
}

/** Only what's different from before, so an edit made elsewhere meanwhile isn't undone. */
function changed<T extends object>(before: T, after: T): Partial<T> {
  const entries = Object.entries(after).filter(([name, value]) => before[name as keyof T] !== value);
  return Object.fromEntries(entries) as Partial<T>;
}

function FormFooter({ busy, error, onClose }: { busy: boolean; error?: string; onClose: () => void }) {
  return (
    <>
      <Problem>{error}</Problem>
      <footer>
        <Action onPress={onClose}>Cancel</Action>
        <Action tone="primary" type="submit" isDisabled={busy}>
          Save
        </Action>
      </footer>
    </>
  );
}

const NO_GOAL = "none";

function GoalForm({ goal, goals, onClose }: { goal?: Goal; goals: Goal[]; onClose: () => void }) {
  const before = {
    title: goal?.title ?? "",
    status: goal?.status ?? "active",
    priority: goal?.priority ?? 2,
    target_date: goal?.target_date ?? "",
    parent_id: goal?.parent_id ?? "",
    notes: goal?.notes ?? "",
  } satisfies GoalChanges;
  const [form, setForm] = useState<typeof before>(before);
  const { busy, error, send } = useChange();
  const set = (changes: Partial<typeof before>) => setForm({ ...form, ...changes });
  const hasMilestones = goals.some((other) => other.parent_id === goal?.id && goal);
  const above = [
    { id: NO_GOAL, label: "Nothing, it’s a goal of its own" },
    ...goals
      .filter((it) => it.id !== goal?.id && !it.parent_id)
      .map(({ id, title }) => ({ id, label: title })),
  ];
  // A closed goal isn't in the list, and must not look like none.
  if (form.parent_id && !above.some(({ id }) => id === form.parent_id)) {
    above.push({ id: form.parent_id, label: "(a closed goal)" });
  }
  return (
    <Sheet title={goal ? "Edit goal" : "New goal"} onClose={onClose}>
      <form
        onSubmit={async (event) => {
          event.preventDefault();
          if (await send({ type: "save_goal", id: goal?.id, ...changed(before, form) })) onClose();
        }}
      >
        <Field label="Title" value={form.title} onChange={(title) => set({ title })} autoFocus />
        <div className="field-row">
          <Choice
            label="Status"
            value={form.status}
            options={GOAL_STATUSES}
            onChange={(status) => set({ status })}
          />
          <Choice
            label="Priority"
            value={String(form.priority) as Priority}
            options={PRIORITIES}
            onChange={(priority) => set({ priority: Number(priority) })}
          />
          <Field
            label="Target date"
            type="date"
            value={form.target_date}
            onChange={(target_date) => set({ target_date })}
          />
        </div>
        {!hasMilestones && above.length > 1 && (
          <Choice
            label="Milestone of"
            value={form.parent_id || NO_GOAL}
            options={above}
            onChange={(parent) => set({ parent_id: parent === NO_GOAL ? "" : parent })}
          />
        )}
        <Field label="Notes" long value={form.notes} onChange={(notes) => set({ notes })} />
        {goal?.status === "active" && !goal.parent_id && <Milestones goal={goal} onDone={onClose} />}
        {goal?.status === "active" && <Prepare item={goal.id} label="Suggest tasks" onDone={onClose} />}
        <FormFooter busy={busy} error={error} onClose={onClose} />
      </form>
    </Sheet>
  );
}

function TaskForm({ task, goals, onClose }: { task?: Task; goals: Goal[]; onClose: () => void }) {
  const before = {
    title: task?.title ?? "",
    status: task?.status ?? "todo",
    priority: task?.priority ?? 2,
    due: task?.due ?? "",
    estimate_minutes: task?.estimate_minutes ?? 0,
    goal_id: task?.goal_id ?? "",
    notes: task?.notes ?? "",
  } satisfies TaskChanges;
  const [form, setForm] = useState<typeof before>(before);
  const { busy, error, send } = useChange();
  const set = (changes: Partial<typeof before>) => setForm({ ...form, ...changes });
  const [day = "", hour = ""] = form.due.split("T");
  const options = [
    { id: NO_GOAL, label: "None" },
    ...goals.map((goal) => ({ id: goal.id, label: goal.title })),
  ];
  // A closed goal isn't in the list, and must not look like "None".
  if (form.goal_id && !goals.some((goal) => goal.id === form.goal_id)) {
    options.push({ id: form.goal_id, label: "(a closed goal)" });
  }
  return (
    <Sheet title={task?.imported ? task.title : task ? "Edit task" : "New task"} onClose={onClose}>
      <form
        onSubmit={async (event) => {
          event.preventDefault();
          if (await send({ type: "save_task", id: task?.id, ...changed(before, form) })) onClose();
        }}
      >
        {task?.imported ? (
          <FromSource task={task} />
        ) : (
          <Field label="Title" value={form.title} onChange={(title) => set({ title })} autoFocus />
        )}
        <div className="field-row">
          <Choice
            label="Status"
            value={form.status}
            options={TASK_STATUSES}
            onChange={(status) => set({ status })}
          />
          <Choice
            label="Priority"
            value={String(form.priority) as Priority}
            options={PRIORITIES}
            onChange={(priority) => set({ priority: Number(priority) })}
          />
          <Field
            label="Minutes"
            type="number"
            value={form.estimate_minutes ? String(form.estimate_minutes) : ""}
            onChange={(text) => set({ estimate_minutes: Math.max(0, Math.round(Number(text))) })}
          />
        </div>
        <div className="field-row">
          {!task?.imported && (
            <>
              <Field
                label="Due date"
                type="date"
                value={day}
                onChange={(day) => set({ due: day && hour ? `${day}T${hour}` : day })}
              />
              <Field
                label="Due time"
                type="time"
                value={hour}
                onChange={(hour) => set({ due: hour ? `${day || isoDate(new Date())}T${hour}` : day })}
              />
            </>
          )}
          <Choice
            label="Goal"
            value={form.goal_id || NO_GOAL}
            options={options}
            onChange={(goal) => set({ goal_id: goal === NO_GOAL ? "" : goal })}
          />
        </div>
        <Field label="Notes" long value={form.notes} onChange={(notes) => set({ notes })} />
        {task && isOpen(task.status) && task.estimate_minutes === null && (
          <Prepare item={task.id} label="Suggest an estimate" onDone={onClose} />
        )}
        {task && (isOpen(task.status) || task.material) && <StudyMaterial task={task} />}
        <FormFooter busy={busy} error={error} onClose={onClose} />
      </form>
    </Sheet>
  );
}
