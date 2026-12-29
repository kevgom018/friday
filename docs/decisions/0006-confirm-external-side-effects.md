# 0006. Confirm external side effects; internal changes are reversible and audited

- **Status**: Accepted
- **Date**: 2026-12-21 (internal-change rule added 2026-12-28)
- **Requirements**: FR-10, FR-11, FR-12

## Context

An agent that can send email, book time and write files can do harm through a
misunderstanding or a prompt injection hidden in an email or web page. Asking before
everything makes Friday tiresome, though, especially for her own bookkeeping ("add that
as a task").

## Decision

- A tool that acts **outside Friday's own records** (sending, deleting, booking, paying,
  writing to external systems or files) returns `true` from `needs_confirmation()`; the
  agent asks the client before running it, and a decline goes back to the model as an
  error result.
- Tools that change **only Friday's records** (tasks, goals, events and routines in her
  database) don't ask, because:
  - nothing is deleted: tasks and goals are dropped, events cancelled, routines
    deactivated, conversations archived, so every change can be undone;
  - every tool call, with its input and outcome, goes into the audit log.
- `save_note` asks, as the first exercise of the confirmation flow.

## Consequences

- Day-to-day bookkeeping flows naturally in chat and by voice.
- External effects always need a human yes, which is the main defense against prompt
  injection once untrusted content arrives in Phase 4.
- The work board can collect mistakes, which the user fixes by chat or in the app; the
  audit log shows what happened.
- Each new tool needs a deliberate choice about which category it's in.

## Alternatives considered

- **Confirm everything**: safe but tedious, and unworkable by voice.
- **Confirm nothing**: unacceptable once Friday can send and book.
- **Per-tool user settings ("always allow")**: may come later, on top of these defaults.
