# 0007. Restart the model context instead of trimming history

- **Status**: Accepted
- **Date**: 2026-12-21 (transcript preservation added 2026-12-28)
- **Requirements**: FR-3, FR-5

## Context

Conversations can grow beyond what is sensible to send to a model on every request.
The usual fix, dropping the oldest messages, edits a conversation the model has already
reasoned about. Some providers check that replayed reasoning (Claude's thinking blocks)
belongs to an unedited conversation and reject or degrade requests that fail the check.
Trimming also prevents prompt caching from reusing earlier parts of the conversation.

## Decision

Messages are append-only. When the messages sent to the model exceed
`history_messages` (default 200), the model context restarts: the conversation's
`context_start` moves to the end, and the next request starts fresh. The stored
transcript keeps every message, so people still see the whole conversation.

## Consequences

- Requests are never edited history, so provider checks and caching keep working.
- After a restart, the model has forgotten the earlier part of the conversation. Facts
  that must survive belong in Friday's records (tasks, goals, events, routines) and,
  from Phase 7, long-term memory.
- The restart is abrupt. A summary carried into the new context could soften it later.

## Alternatives considered

- **Sliding window** (drop the oldest messages): breaks provider checks and caching.
- **Summarize and replace**: also an edit, and costs a model call.
- **Never limit**: requests get slower and costlier until they fail.
