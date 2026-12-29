# 0015. Move storage to Supabase Postgres

- **Status**: Accepted (Phase 11); supersedes [0008](0008-sqlite-local-storage.md) from Phase 11
- **Date**: 2026-12-29
- **Requirements**: FR-62, FR-63, FR-64, NFR-4, NFR-8, NFR-15

## Context

Friday keeps everything in one SQLite file on the machine that runs the daemon
([ADR 0008](0008-sqlite-local-storage.md)). With remote access
([ADR 0014](0014-remote-access-over-private-network.md)) every device shares that one
daemon, but the data still lives on one Mac. The owner wants:

- chats and records that persist when the daemon moves off the Mac to another machine;
- no data loss if the Mac is lost, stolen or broken;
- later, several machines sharing one memory (Phase 9).

Supabase offers a hosted PostgreSQL database with a free plan. As of December 2026 the
Free plan gives 500 MB per project, **has no automatic backups**, and pauses a project
after a week of low activity; Pro ($25/month) adds daily backups and never pauses.

## Decision

- **`Store` becomes an interface with two backends**: SQLite (today's code) and
  PostgreSQL. The rest of Friday calls the same methods whichever is in use.
- **Supabase Postgres becomes the main store** once Phase 11 lands, chosen in
  `friday.toml`. SQLite remains for tests, development, and a fully local mode.
- **Only the daemon connects to the database**, over TLS, with a dedicated database
  role. The connection string is a secret in the OS keychain
  ([ADR 0005](0005-secrets-in-os-keychain.md)), never in `friday.toml`.
- **Supabase's public APIs are shut off for Friday's tables**: row-level security is
  enabled on every table with no policies, so the project's public and authenticated
  API keys can read nothing. Clients never talk to Supabase directly.
- **Same schema, two migration sets**: each schema change gets a SQLite and a Postgres
  migration with the same number; tests run against both in CI.
- **One command moves the data** (`friday storage migrate --to postgres`, and back),
  copying everything and checking row counts before switching.
- **Friday keeps its own backups** (FR-62) whatever the plan: the Free plan has none,
  and a backup independent of the provider protects against account problems too.

## Consequences

- Data outlives any one machine; moving the daemon means pointing a new one at the same
  database.
- Personal data (chats, email summaries, grades) is stored with a third party, which
  NFR-4 now allows only because the owner chose it. Supabase encrypts at rest, but its
  infrastructure can read the data. Whether to encrypt message content before it leaves
  the daemon is an open question for Phase 11; it would make server-side search harder.
- Every database call becomes a network round trip (tens of milliseconds instead of
  microseconds), and the store must become asynchronous. Fine at one user's scale;
  turn handling must not hold locks across those calls.
- Without internet the daemon can't reach its memory. Phase 11 decides whether a
  local fallback is needed (for example a read-only local copy).
- Two SQL dialects to maintain; the schema must stay within what both support.
- Long-term memory (Phase 7) can use pgvector, which Supabase supports, instead of
  sqlite-vec; vector search must also sit behind the `Store` interface.
- On the Free plan, an idle project pauses after a week. The daemon's own activity
  should prevent that, but a paused project is an outage until resumed.

## Alternatives considered

- **Stay on SQLite with backups**: simplest and private, and protects against losing
  the Mac, but several daemons can't share one file and moving the daemon is a manual
  restore. Backups are adopted anyway as the Phase 10 safety net.
- **SQLite replicated to object storage (Litestream)**: continuous, cheap off-machine
  copies of the SQLite file; still one writer, so it doesn't serve several machines.
- **libSQL / Turso**: SQLite-compatible with cloud sync and local replicas, which would
  keep one dialect and work offline; a younger ecosystem, and the owner prefers
  Supabase.
- **Self-hosted PostgreSQL on a home server**: private, but it's another machine to
  keep running and back up, and it shares the Mac's single point of failure (the home).
