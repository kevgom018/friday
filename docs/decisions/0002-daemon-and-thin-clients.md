# 0002. A daemon plus thin clients over a local socket

- **Status**: Accepted
- **Date**: 2026-12-21
- **Requirements**: FR-4, FR-13, FR-41, FR-42, NFR-3, NFR-6

## Context

Friday has several faces: a CLI, a desktop app, voice, later other machines. They must
share one conversation history and one set of records, approvals raised in one must be
answerable in another, and background work (re-planning, reminders) must happen with no
window open.

## Decision

One long-running process, `fridayd`, owns the agent, the database and background work.
Clients are thin and talk to it over a Unix domain socket with newline-delimited JSON
messages ([ipc-protocol.md](../ipc-protocol.md)). The socket is mode `0600`. It starts
at login through launchd (macOS) or a systemd user service (Linux).

The CLI can also run the same agent in its own process when the daemon isn't running,
on the same database, which helps development.

## Consequences

- Every client sees the same conversations and records; adding a client means speaking
  the protocol, not reimplementing the agent.
- A broadcast event stream lets the desktop app show turns started anywhere.
- Access control comes from the OS: only the user's account can open the socket.
- The protocol is a contract: changes need versioning and documentation.
- Two writers are possible (daemon and in-process CLI). SQLite WAL mode handles it, and
  the daemon reloads a conversation at the start of each turn.
- Windows needs a different transport (named pipes) later.

## Alternatives considered

- **Each client embeds the agent**: no shared live state, no background work, no
  cross-client approvals.
- **HTTP on localhost**: easy for web UIs, but any local process or web page could try
  to reach it, so it needs authentication; a `0600` socket gets that for free. A network
  transport comes back in Phase 9 for multiple machines.
- **gRPC**: more tooling and schema than a personal, single-machine protocol needs today.
