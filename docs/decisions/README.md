# Architecture decision records

Each record (ADR) captures one significant decision: the situation, what was decided,
what it costs, and what else was considered. They explain *why* Friday is built the way
it is, so a decision isn't re-argued without new information and isn't reversed by
accident.

## Rules

- One decision per file: `NNNN-short-title.md`, numbered in order. Copy
  [the template](#template).
- **Status**: `Proposed` (under discussion), `Accepted` (in force), `Superseded by NNNN`
  (replaced; keep the file), or `Deprecated` (no longer relevant).
- Records are not rewritten after acceptance. To change a decision, write a new record
  that supersedes the old one, and update the old one's status line only.
- "Accepted" means agreed, not necessarily built: the record says which phase
  implements it.

## Index

| # | Decision | Status |
| --- | --- | --- |
| [0001](0001-rust.md) | Rust for the whole core | Accepted |
| [0002](0002-daemon-and-thin-clients.md) | A daemon plus thin clients over a local socket | Accepted |
| [0003](0003-provider-abstraction.md) | One provider trait, two adapters, neutral messages with opaque passthrough | Accepted |
| [0004](0004-gemini-free-tier-default.md) | Gemini API free tier as the default model | Accepted (supersedes the Claude default) |
| [0005](0005-secrets-in-os-keychain.md) | Secrets only in the OS keychain | Accepted |
| [0006](0006-confirm-external-side-effects.md) | Confirm external side effects; internal changes are reversible and audited | Accepted; how a tool asks is in 0021 |
| [0007](0007-restart-context-instead-of-trimming.md) | Restart the model context instead of trimming history | Accepted |
| [0008](0008-sqlite-local-storage.md) | One local SQLite database | Accepted; 0047 adds a copy elsewhere |
| [0009](0009-integrations-as-mcp-servers.md) | Integrations as MCP servers | Accepted (Phase 4) |
| [0010](0010-planner-llm-estimates-code-schedules.md) | Planner: the model estimates, code schedules | Accepted (Phase 5) |
| [0011](0011-desktop-app-tauri-typescript.md) | Desktop app in Tauri with TypeScript | Accepted (Phase 3) |
| [0012](0012-local-speech.md) | Local speech only | Accepted (Phase 6) |
| [0013](0013-moodle-via-mobile-web-service-token.md) | Moodle through its mobile web-service token | Accepted (Phase 4); sign-in replaced by 0025 |
| [0014](0014-remote-access-over-private-network.md) | Remote access: one always-on daemon, reached over a private network | Accepted (Phase 10) |
| [0015](0015-supabase-postgres-storage.md) | Move storage to Supabase Postgres | Superseded by 0047 |
| [0016](0016-domain-driven-design.md) | Domain-Driven Design, in layers | Accepted (Phase 3) |
| [0017](0017-cli-and-app-parity.md) | The CLI and the app can always do the same things | Accepted (Phase 3) |
| [0018](0018-turns-outlive-clients.md) | A turn belongs to its conversation, not to the client that started it | Accepted (Phase 3) |
| [0019](0019-app-interface-react.md) | The app's interface: React behind a transport | Accepted (Phase 3) |
| [0020](0020-separate-search-service.md) | Web search through a separate search service | Accepted (Phase 4) |
| [0021](0021-permission-per-call.md) | Permission is decided per call, and a server's word counts only if you trust it | Accepted (Phase 4) |
| [0022](0022-web-access-built-in.md) | Web access is built in, and opens strangers' addresses only after asking | Accepted (Phase 4) |
| [0023](0023-private-conversations.md) | A conversation with private content in it stays private | Accepted (Phase 4) |
| [0024](0024-who-owns-imported-items.md) | An imported item belongs partly to its source, partly to the user | Accepted (Phase 4) |
| [0025](0025-moodle-sign-in.md) | Accounts: signing in to Moodle, and keeping the sign-in away from everything else | Accepted (Phase 4) |
| [0026](0026-google-sign-in.md) | Google through a client of the user's own | Accepted (Phase 4) |
| [0027](0027-mail-hides-sign-ins.md) | Mail is read when asked, and sign-in codes are hidden | Accepted (Phase 4) |
| [0028](0028-outlook-two-ways.md) | Outlook through a published link or Microsoft Graph | Accepted (Phase 4) |
| [0029](0029-links-show-where-they-go.md) | Links in answers show where they go | Accepted (Phase 4) |
| [0030](0030-failed-turns-keep-their-progress.md) | A failed turn keeps its progress | Accepted (Phase 4) |
| [0031](0031-plans-are-proposals.md) | A plan is a proposal, and only the user can approve one | Accepted (Phase 5) |
| [0032](0032-records-stay-private.md) | Records remember whose private content is in them | Accepted (Phase 5) |
| [0033](0033-the-plan-in-google-calendar.md) | The plan is copied to a Google calendar of its own, through Google's server for AI agents | Accepted (Phase 5) |
| [0034](0034-planning-again.md) | Friday plans again by herself, and only ever proposes | Accepted (Phase 5) |
| [0035](0035-milestones-and-material.md) | Milestones are goals, and study material is links that a search found | Accepted (Phase 5) |
| [0036](0036-the-next-model-at-the-daily-limit.md) | The next model takes over at the daily limit | Accepted |
| [0037](0037-dragging-and-an-order-of-ones-own.md) | Dragging does what the forms do, and the board can have an order of its own | Accepted |
| [0038](0038-friday-deletes-her-own-events.md) | Friday deletes the events she made, and Google's questions go to the user | Accepted |
| [0039](0039-reading-google-calendar-over-mcp.md) | Google Calendar is read through Google's MCP server, and the user chooses the calendars | Accepted |
| [0040](0040-reading-gmail-over-mcp.md) | Gmail is read through Google's MCP server, and Friday says what's missing | Accepted |
| [0041](0041-encrypted-backups.md) | Backups are ordinary encrypted files, and restoring happens before Friday starts | Accepted |
| [0042](0042-paired-devices.md) | A paired device signs in with a cookie, and the daemon decides what it may do | Accepted |
| [0043](0043-web-app-for-the-iphone.md) | The iPhone gets a web app, made from the desktop app's screens | Accepted |
| [0044](0044-notifications.md) | A notification says only that Friday needs the user | Accepted |
| [0045](0045-signed-programs-on-macos.md) | On macOS the installer signs Friday with the user's own certificate | Accepted |
| [0046](0046-mail-through-the-mac.md) | Mail that Friday can't reach herself comes through Apple's Mail app | Accepted |
| [0047](0047-an-encrypted-copy-in-supabase.md) | SQLite stays the main copy, and Supabase gets an encrypted one | Accepted (Phase 11) |
| [0048](0048-taking-over-on-another-computer.md) | Another computer takes over with the whole copy, and the old one only reads | Accepted (Phase 11) |
| [0049](0049-a-local-model-without-internet.md) | A model on this computer answers while the usual one can't be reached | Accepted (Phase 11) |

## Template

```markdown
# NNNN. Title

- **Status**: Proposed | Accepted | Superseded by NNNN | Deprecated
- **Date**: YYYY-MM-DD
- **Requirements**: FR-*, NFR-* (from ../requirements.md)

## Context

The situation and the forces at play. What problem needs deciding, and why now?

## Decision

What we will do, stated plainly.

## Consequences

What becomes easier, what becomes harder, what we must now do or watch.

## Alternatives considered

Each option and why it lost.
```
