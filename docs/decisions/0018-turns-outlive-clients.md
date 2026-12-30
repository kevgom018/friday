# 0018. A turn belongs to its conversation, not to the client that started it

- **Status**: Accepted (implemented in Phase 3)
- **Date**: 2026-12-29
- **Requirements**: FR-10, FR-13, NFR-7

## Context

Through protocol 2 a turn was tied to the connection that started it: only that client could
answer its confirmations, and closing it made the turn fail. With an app, a phone and voice
on the way, a question asked by voice has to be approvable on screen, and closing a window
shouldn't throw away work.

## Decision

- **A turn runs to the end even if the client that started it goes away.** It's saved, and
  the other clients see it.
- **Any client can stop a turn** (`cancel_turn`). A stopped turn saves nothing, as a failed
  one always has. A tool that already started finishes first and is in the audit log, so no
  side effect goes unrecorded.
- **An approval has its own id and any client can answer it.** The first answer counts;
  later ones get an error. The answer records which client it came from.
- **Approvals wait as long as it takes.** They live in memory: if `fridayd` stops, the turn
  is gone and nothing was saved, so there is nothing to restore.
- **`fridayd` starts without a working provider.** It reports `needs_setup`, and everything
  except chatting works, so the app has something to talk to while the user adds a key.

## Consequences

- Closing the terminal on "Allow? [y/N]" no longer declines. The request waits in
  `friday approvals` and in the app.
- A turn nobody watches can wait on an approval indefinitely, holding its conversation. It's
  visible as pending in every client.
- Phase 6 (voice) and Phase 10 (iPhone) need nothing more to route approvals.

## Alternatives considered

- **Cancel when the client leaves**: simpler, but a dropped connection (certain on a phone)
  would lose work.
- **Expire approvals after a while**: an arbitrary limit that would decline things the user
  meant to do. Can be added if forgotten approvals turn out to be a problem.
- **Save approvals in the database**: only useful if a half-finished turn could resume after
  a restart, which it can't.
