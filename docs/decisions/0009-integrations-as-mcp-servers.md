# 0009. Integrations as MCP servers

- **Status**: Accepted (implemented in Phase 4)
- **Date**: 2026-12-21
- **Requirements**: FR-23, FR-24, FR-25, FR-26, NFR-9

## Context

Friday will read Gmail, Google Calendar, UPR Outlook (Microsoft Graph) and Moodle, and
the owner will add more sources over time. Each has its own authentication, API and
failure modes. The Model Context Protocol (MCP) is a standard way to expose tools to a
model, with a Rust SDK (`rmcp`) and many existing servers.

## Decision

Each integration runs as an MCP server; `friday-core` gets an MCP client that registers
the servers' tools in the tool registry alongside built-in tools. Servers can be ones
we write (Moodle) or existing ones where they're trustworthy. Imported items land in
Friday's tables with their `source` and `external_id`.

## Consequences

- New integrations don't touch the core; a broken integration doesn't crash the daemon.
- Existing MCP servers can be reused.
- Tools from MCP servers still go through confirmation rules
  ([0006](0006-confirm-external-side-effects.md)); servers must declare which tools
  have side effects, or Friday treats them as needing confirmation.
- More processes to manage, and an MCP client to maintain.

## Alternatives considered

- **Integrations compiled into the core**: simplest at first, but every source becomes
  core code and a core release.
- **A custom plugin ABI** (dynamic libraries): fragile in Rust and non-standard.
