# 0025. Accounts: signing in to Moodle, and keeping the sign-in away from everything else

- **Status**: Accepted (Phase 4). Replaces how [0013](0013-moodle-via-mobile-web-service-token.md)
  gets the token.
- **Date**: 2026-12-30
- **Requirements**: FR-25, NFR-5, NFR-9

## Context

[ADR 0013](0013-moodle-via-mobile-web-service-token.md) uses the token of Moodle's mobile app, and
suggested copying it from the Moodle profile. In Moodle's source (4.5 and current), that page
shows only the token's name and a way to reset it. An integration is a program of its own
([ADR 0009](0009-integrations-as-mcp-servers.md)), so the token also has to reach that program
without showing up in its arguments, in a file or in a log.

## Decision

**Signing in** works as in Moodle's mobile app. The client opens the site's own page in the
browser, where the user signs in through UPR. The page ends with a `friday://token=...` link. The
user copies it into Friday, which checks that it belongs to this sign-in and puts the token in the
keychain. The client does this, so the token never crosses the socket. A bare token is also
accepted, for sites that show it.

**The servers are Friday's own**: `fridayd serve-account moodle`, a hidden command of the program
that's already installed. The daemon reads the keychain and sends the token as the first message
on the server's standard input, which no other program can see.

**Accounts are part of Friday**, unlike the programs in `friday.toml`. Their names are reserved,
their tools need no confirmation, because we wrote them and they only read, and their items are
copied to the board and the schedule.

**Only reading**: the Moodle token could also submit work. The server has a fixed list of
functions that only read, and nothing else can be called through it.

## Consequences

- Friday never sees the password, and MFA works as usual.
- Copying a link is a step more than signing in to other apps. Nothing has to be registered with
  the system for `friday://`, and it works the same from the CLI.
- The token lasts until Moodle ends it (12 weeks by default). Friday then says to sign in again.
- A crash while reading Moodle stays in its own process.

## Alternatives considered

- **Registering `friday://` with the system**: one step less, but any program can claim the same
  scheme and receive the token.
- **The token in an environment variable**: other programs of the same user can read those.
- **Letting the server read the keychain**: macOS would ask about each program, and a server for
  one account could read the others' keys.
- **Somebody else's Moodle MCP server**: it would hold a token that can also hand in work.
