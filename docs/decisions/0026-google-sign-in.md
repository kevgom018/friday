# 0026. Google through a client of the user's own

- **Status**: Accepted (Phase 4). [ADR 0039](0039-reading-google-calendar-over-mcp.md) changes how the calendar is
  read, and what disconnecting deletes; [ADR 0040](0040-reading-gmail-over-mcp.md), how mail is read
- **Date**: 2026-12-30
- **Requirements**: FR-23, FR-24, NFR-5, NFR-9

## Context

Google lets a program read someone's calendar and mail only through a registered *client*, with
OAuth. Reading Gmail is a restricted permission: a client that strangers use has to pass
Google's verification. While a project is in "testing", sign-ins end after seven days.

## Decision

- **The user creates the client**, in Google Cloud's
  [Personal mode](https://support.google.com/cloud/answer/15549945): only their own account can
  use it, it needs no verification, and sign-ins don't end after seven days.
- **Signing in** follows the rules for programs on a computer (RFC 8252): the browser opens
  Google's page and comes back to an address on this computer that exists only for that moment. PKCE
  and a random `state` tie the answer to the question.
- **Friday asks for three permissions, all read-only**: the list of calendars, their events, and
  mail (`calendar.calendarlist.readonly`, `calendar.events.readonly`, `gmail.readonly`).
- **The keychain keeps** the client (`google-client`) and the sign-in (`google`). Google's server
  process gets only an access token, which lasts about an hour; it's started again with a new one
  shortly before that.
- **Every import reads the whole window** instead of only what changed since the last one.
  Google writes out each occurrence of a repeating event, so moved and cancelled ones need no rules of ours.
- **Disconnecting** also tells Google to forget Friday. The client stays, for next time.

## Consequences

- Nobody stands between the user and Google, and nobody else can use the client.
- The user spends some minutes in Google Cloud once ([operations.md](../operations.md#connect-google)).
- Reading everything costs a few requests every half hour, far under Google's limits, and there's
  no state to lose.
- All-day events are read as dates each time, so they stay on their day after travelling to
  another time zone.
- An event that moves more than 180 days ahead looks removed until it's within reach again.

## Alternatives considered

- **A client that comes with Friday**: it would need Google's verification, and its secret would
  be in the program.
- **An app password and IMAP**: it can also send and delete.
- **Google's sync tokens**: fewer bytes, but they expire, can't be combined with a time window,
  and every special case would be ours.
