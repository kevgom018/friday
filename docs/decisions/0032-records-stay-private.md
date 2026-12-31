# 0032. Records remember whose private content is in them

- **Status**: Accepted (Phase 5)
- **Date**: 2026-12-31
- **Requirements**: FR-30, NFR-4

## Context

A conversation that has read private content is private for good
([ADR 0023](0023-private-conversations.md)). What it *saved* wasn't. A task made from an email ("Reply to
Ana about her diagnosis") looked like the user's own words, so another conversation could read it,
search the web for it, and send it to the usual provider without asking.

The planner makes this common: Friday now makes tasks out of exams and assignments, which are
imported content, and a model writes their titles.

## Decision

- Goals, tasks, events and routines have **private sources of their own**. A record's private content is
  that, plus the account it was imported from.
- A tool that saves a record adds the sources of its conversation. What the user types in a form or on
  the command line adds nothing.
- A suggested task inherits the sources of what it was suggested for, and of everything the model saw
  while suggesting it.
- Whoever reads a record gets its sources, so a conversation that lists the board becomes as private as
  what's on it. A model that suggests steps is chosen by the same rule (`private_provider`).
- Like a conversation's, a record's sources only grow.

## Consequences

- Private content can't get out through the work board or the schedule.
- More conversations ask before searching the web. Once an account is connected, listing the board did
  that already.
- What was saved before this has no mark. Nobody can say any more where it came from.

## Alternatives considered

- **Marking everything on the board as private**: simpler, and then asking what's due would make every
  conversation private, even without any account.
- **Linking a record to its conversation**: conversations can be deleted, and the mark has to outlive them.
