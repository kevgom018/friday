# 0039. Google Calendar is read through Google's MCP server, and the user chooses the calendars

- **Status**: Accepted (between Phases 5 and 10). Not tried on a real account yet
- **Date**: 2026-12-31
- **Requirements**: FR-23, NFR-4, NFR-5, NFR-9, NFR-17
- **Changes**: [ADR 0026](0026-google-sign-in.md), which read the calendar through Google's direct API, and for
  Google also [ADR 0024](0024-who-owns-imported-items.md), which kept imported items after disconnecting

## Context

Google's [terms for AI tools](https://workspace.google.com/terms/ai-tools) say that a program driven by an AI agent
has to use Google's MCP servers. The terms don't have a date; Google's page about
[quotas](https://developers.google.com/workspace/guides/quota-usage-tiers) says February 1, 2027. The terms also
don't allow keeping what was read after the user disconnects.

The calendar server isn't the direct API with another address:

- `list_calendars` gives only names. It doesn't say which calendars the user keeps visible, which is their main one,
  or what they may do with them. Only `list_events` says the last.
- Repeating events probably come as separate occurrences with the same ids as before. Google's page suggests it
  (`recurringEventId`, `originalStartTime`) and doesn't promise it.
- In an account of a school or a company, a person has to approve reading what somebody outside it owns, unless the
  administrator changed that. On the address for programs that can't ask, `/mcp/v1self`, lists leave those events out.
  **Nothing in the calendar's answer says so.**

Imported events hold the user's notes, and events that are gone free up time for the planner, so "missing from the
answer" can't simply mean "deleted" any more.

## Decision

**Reading goes to `/mcp/v1self`**, with the read-only permissions and in the process of its own that
[ADR 0026](0026-google-sign-in.md) describes. Friday's code calls `list_calendars`, `list_events` and `get_event`, and
no model sees them or Google's other tools.

**The user chooses the calendars**, in the app and the CLI. The first time, Friday reads all of them once and goes on
with the main one (theirs, and with an email address as its id) and those that already have events here, so an
update changes nothing. New calendars start switched off. The events of one that's switched off leave the schedule.

**A missing event is asked for by its id before it counts as gone.** One question is enough for a repeating event. If
Google says that a person has to approve it, the event is **held back**: it stays as Friday last saw it, and she says
how many there are. If Google can't say, it stays too, until the next time. An event found at another time is
followed. Friday asks about 40 at most at once, and doesn't ask again for six hours about one that's held back.

**Answers that would make events look gone aren't believed**: an empty list of calendars, or a repeating event
without its dates, stops the import with a message.

**Disconnecting Google deletes what was copied from it**: the events with the user's notes on them, and the list of
calendars. The user is told first how much that is. Chats in which Friday read something from Google stay, because
they are the user's own words too; they're listed there, for the user to delete. Moodle and Outlook keep their items,
as before.

**`fridayd check-google`** compares what the new way gives with what's here, in numbers only, without changing
anything ([operations.md](../operations.md#check-google-first)).

## Consequences

- An event that Google held back from the start is never seen, and Friday can't know. The app says that it can
  happen. Only the user's own check, or their administrator, can tell.
- Hidden calendars don't appear by themselves, and the choice is Friday's own: ticking one in Google Calendar changes
  nothing here.
- Disconnecting and connecting again loses the user's notes on Google's events.
- Google counts requests: 5,000 a day for a project. An import takes one for the list and one for every page of 250
  events of each chosen calendar.

## Alternatives considered

- **Reading every calendar**: hidden ones (other people's, holidays) would fill the schedule and block planning.
- **The address with questions (`/mcp/v1`)** for reading: Google would ask in the middle of an import that nobody is
  watching, and answering for the user is out of the question.
- **Believing the list**: simple, but one change in what Google holds back would empty the user's schedule.
- **Keeping the direct API**: against Google's terms.
