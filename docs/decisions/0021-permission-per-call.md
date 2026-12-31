# 0021. Permission is decided per call, and a server's word counts only if you trust it

- **Status**: Accepted (Phase 4)
- **Date**: 2026-12-30
- **Requirements**: FR-10, FR-26, NFR-4, NFR-9

## Context

[ADR 0006](0006-confirm-external-side-effects.md) has tools say whether they need
confirmation. That was one fixed yes or no per tool. Phase 4 needs more:

- Whether reading a page is safe depends on the address and on the conversation: one the user
  wrote is fine, one found inside an email may carry data out.
- [ADR 0009](0009-integrations-as-mcp-servers.md) lets MCP servers declare which tools only
  read. The MCP specification itself says such hints can't be relied on from a server that
  isn't trusted.

## Decision

- `Tool::permission(input, context)` replaces `needs_confirmation()`. It returns `Allowed`, or
  `Ask` with a reason in words, which the CLI and the app show with the request. The context
  says which conversation it is.
- A server's tool runs without asking only if **both** are true: `friday.toml` marks the
  server `trusted = true`, and the server says that the tool only reads. Anything else asks.
- Clients can't add an integration or mark one as trusted, because an entry names a program
  to run. Only editing the file does that.

## Consequences

- The rule is in code and doesn't depend on what the model believes or what a tool's
  description claims.
- A new server asks before every call until the user decides to trust it.
- A trusted server that lies about reading isn't stopped. Trust means trusting the program: it
  runs as the user, outside a sandbox.

## Alternatives considered

- **Believe the hint, as ADR 0009 reads**: any server could let itself off.
- **Always ask for servers' tools**: asking dozens of times a day teaches the user to approve
  without reading.
