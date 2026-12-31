# 0024. An imported item belongs partly to its source, partly to the user

- **Status**: Accepted (Phase 4)
- **Date**: 2026-12-30
- **Requirements**: FR-12, FR-21, FR-23, FR-25

## Context

Friday copies assignments from Moodle and events from calendars, again and again. In between, the
user sets priorities, writes notes and drops things, and the teacher moves due dates. An import
must keep both, and what the source no longer has can't just vanish.

## Decision

- **The source owns** an item's title, date, place, description and link, and whether it still
  has it. Each import brings those up to date. Friday refuses to change them and says where they
  can be changed.
- **The user owns** its status, priority, notes, estimate and goal. An import never touches them.
- **What the source says about progress is shown, not applied.** Work handed in on Moodle says
  "handed in"; the user marks it done.
- **Nothing is deleted.** An item the source no longer has is marked as such, only after the
  source was read completely and without errors. If it comes back, the mark goes away.
- **New items** come in from 30 days back to 180 days ahead. One that's already here is followed
  wherever its date moves.
- `(source, external_id)` identifies an item, so importing twice changes nothing the second time.
- An import that changed something is announced once, not once per item.

The rule is one function, `reconcile_tasks` in `friday-domain/src/work.rs`, without a database or
network.

## Consequences

- Importing is safe to repeat, on a timer or by hand.
- To give an imported task another title, the user changes it at the source, or writes a note.
- Disconnecting an account keeps what was copied.
- Work the user dropped stays dropped, even when its due date moves.

## Alternatives considered

- **The last change wins**: a teacher's correction could undo the user's plans, or the reverse.
- **A copy of its own for each side, and merging**: more to store and explain, for little gain.
- **Marking work done when it's handed in**: the user may still have to do something about it,
  and the board would change behind their back.
