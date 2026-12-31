# 0030. A failed turn keeps its progress

- **Status**: Accepted (Phase 4)
- **Date**: 2026-12-31
- **Requirements**: NFR-7, FR-1, FR-3

## Context

A turn's messages used to be saved only when it finished. That was simple while tools read
Friday's own records. Now a turn may search the web, read pages and ask the user for approvals, and
a free model can be too busy at the last step. All of that was thrown away, and asking again
started over: slower, using up the search allowance, and repeating what the tools had changed.

## Decision

- **A busy model is asked again first**, up to three times over about seven seconds, as Google
  recommends: 1, 2 and 4 seconds apart, or longer if the server says so. If it wants more than ten
  seconds, as when a free allowance is used up, the turn fails at once and says why. A reply that
  has begun is never asked for again.
- **When a turn fails, what it got done is saved**: the question, and everything up to the last
  tool results. Without any results nothing is saved, as before.
- **The same question again carries on** from there. The question isn't added twice and no finished
  tool runs again; the model gets the current time, since hours may have passed. Any other message
  is a new question, and the model sees what was found, so "go on" works too.
- **A conversation is unfinished when what the model sees ends with a tool's results.** Nothing else
  is stored, so there's no migration. Clients get the question as `unfinished`: the app shows
  **Carry on**, the CLI has `friday retry` and `/retry`.
- **Not kept**: a turn the user stopped, and a request that the model or its server turned down
  (a refusal, or HTTP 400, 413 or 422). Those would fail the same way each time. If it's turned down
  while carrying on, the model's context restarts, so the conversation can't get stuck.

## Consequences

- What was private stays private: the conversation is marked for what a failed turn read, too
  ([ADR 0023](0023-private-conversations.md)).
- Results can be old when the question is carried on with much later. The model knows both times and
  can look again.
- The context doesn't restart at its limit while a turn is unfinished; it does at the next one.
- A crash or restart of `fridayd` still loses the turn in flight.

## Alternatives considered

- **Saving after every step** would survive a crash too, but stopping a turn would then have to
  take messages out again, and messages are only ever added.
- **Keeping the progress in memory** is lost at a restart, and other clients couldn't show it.
- **Only asking again by itself**: a model can be busy for longer than anyone waits.
