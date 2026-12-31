# 0037. Dragging does what the forms do, and the board can have an order of its own

- **Status**: Accepted (between Phases 5 and 10)
- **Date**: 2026-12-31
- **Requirements**: FR-41, FR-60, NFR-16, NFR-17

## Context

Moving a planned block or changing a task's status takes a menu or a form, and people expect to drag them. On the
board, tasks are sorted by due date and priority, and the user wants to change that by hand sometimes, without
losing the default. Phase 10 shows the same screens on an iPhone, so dragging has to work with a finger.

## Decision

**Dragging sends the same messages** as the menus and forms: `move_block`, `save_task` and `place_task`. Friday's
rules decide, not the screen. If a time is taken, the block goes back and the app shows the free ones.

**Everything can be done without dragging**, in the details of a block, the `⋯` menu and the form of a task. Those
are what the keyboard and screen readers use, so there isn't a second way for them to learn.

**The schedule follows the pointer itself** (`screens/drag.ts`). A block has to snap to quarters of an hour, change
its length by its edges and scroll the day, which the browser's drag and drop can't do. With a finger, a swipe
scrolls, and pressing for a moment takes hold.

**The board uses the browser's drag and drop**, through `useDrag` and `useDrop` of React Aria, which was there
already. Tauri has a handler of its own for dropped files, which on macOS keeps every drop from the page, so the
window has `dragDropEnabled: false`. Friday doesn't take files.

**An order of one's own is kept per column** (`tasks.place`). Putting one task somewhere keeps that whole column in
the order that the user sees. A task that arrives later goes where its due date says, before the first one that's
due after it. A task that gets another status loses its place, and goes where its date says in the new column.
**Sort by due date** forgets the places. The rule is in the domain (`work/order.rs`), so the CLI's board has the
same order.

## Consequences

- In a column with an order of its own, changing a due date doesn't move the task until the user sorts it again.
- Planning doesn't look at this order. It goes by deadline and priority, as before.
- Dropping a file on the window does nothing. If Friday takes files one day, the page has to handle them.

## Alternatives considered

- **Only the dragged task keeps a place**, tied to its neighbor: the others would still sort themselves, but the
  task would jump when that neighbor changes or leaves.
- **React Aria's lists with built-in dragging** (`GridList`): the board would become a grid for screen readers, and
  each card has a button and a menu inside.
- **A library for boards or calendars**: another dependency for two screens.
