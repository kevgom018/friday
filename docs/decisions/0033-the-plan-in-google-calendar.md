# 0033. The plan is copied to a Google calendar of its own, through Google's server for AI agents

- **Status**: Accepted (Phase 5). Off by default. [ADR 0038](0038-friday-deletes-her-own-events.md) changes the
  part about deleting
- **Date**: 2026-12-31
- **Requirements**: FR-14, FR-32, NFR-4

## Context

A plan is more useful in the calendar that the user looks at all day. That's the first thing Friday writes
outside her own records, so it has to be narrow, safe to repeat, and easy to take back.

- The Outlook calendar comes from a published link, which can't be written to.
- Google's [terms for AI tools](https://workspace.google.com/terms/ai-tools), from February 1, 2027, want
  programs driven by an AI agent to use Google's own MCP servers.
- Google's calendar server has two addresses. One can ask a person to confirm a change, and can delete
  events. The other (`/mcp/v1self`) is for programs that can't show such a question, and deletes nothing.
- Google has no permission for one calendar only: `calendar.events` covers them all.
- Creating an event there isn't safe to repeat, and takes no id of the caller's.

## Decision

**One calendar.** The user makes a calendar called "Friday" by hand. Friday looks for exactly one with that
name, that the user owns and that isn't the account's own, keeps its id, and writes nowhere else.

**Off until the user turns it on**, in Settings → Connections or with `friday plan calendar on`. Turning it on
is the consent for the titles of planned tasks to go to their own Google account. The plan always lives in
Friday's schedule, with or without the copy.

**A sign-in of its own** (`google-plan` in the keychain), from a client of its own that Google knows is an AI
agent's. The servers that read accounts never get a token that can write, and stay as they are
([ADR 0026](0026-google-sign-in.md)).

**Google's limited address.** Friday can't delete events, ever. When a block is taken out, its event says
"Not planned any more: …" and shows the time as free. If Google still wants a person to confirm something,
Friday says so and doesn't do it. She never answers for the user.

**No model is involved.** Which blocks exist was approved by the user, and what to write follows from them in
the domain (`planning/copy.rs`). No tool of the model's reaches the calendar.

**Writing twice gives one event.** Each event's description names its block. Before creating one, Friday
saves that she's about to. If the answer gets lost, she waits two minutes, looks for that name, and only
writes again if it isn't there.

**The user's changes there count.** Before writing, Friday looks at what's there. An event that the user moved
moves its block, and planning leaves it alone from then on. One that they deleted means that the block is
skipped. A title they changed stays.

**Copies don't come back as events.** The import leaves out what has the id of a copy, or names a block that
exists. Someone else's event can't hide that way, because it would need the id of a real block.

## Consequences

- The audit log has each write, with its time and without its title.
- The calendar is up to date moments after a change in Friday, and within half an hour after one in Google.
  Since 2026-12-31 also when the user refreshes Google, or looks at the plan or the schedule.
- Events that aren't planned any more pile up until the user deletes them.
- The user sets up a second client, and Google's page says more than Friday does with it. The app explains that.
- Turning it off forgets the sign-in here, but doesn't take the permission back at Google: that could end the
  sign-in that reads. The user can do it in their Google account.
- An event that the user copies by hand keeps the block's name in its description, so the import leaves it out too.

## Alternatives considered

- **The Calendar API directly**, with ids chosen by Friday, which would be safe to repeat by itself. It's what
  Google's terms rule out from February on.
- **The address that can delete**: events would disappear cleanly, but Friday would have to pass on Google's
  questions, and could delete.
- **The user's main calendar**: a mistake there costs more, and it would be harder to clean up.
- **A server in a process of its own**, like the accounts that are read: that keeps what strangers wrote away
  from the daemon. Here Friday only reads times, ids and her own notes, and writes what the user approved.
