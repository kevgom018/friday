# 0008. One local SQLite database

- **Status**: Accepted. [0047](0047-an-encrypted-copy-in-supabase.md) adds an encrypted copy elsewhere
- **Date**: 2026-12-28
- **Requirements**: FR-3, FR-11, FR-20, FR-22, NFR-4, NFR-8

## Context

Friday must store conversations, the work board, the schedule and an audit log
durably, on the user's machine. The original concept (`idea.adoc`) imagined a relational
database configurable as local PostgreSQL or a cloud service (Supabase), and a separate
vector database for long-term memory.

## Decision

Use one SQLite file, `friday.db`, in the data folder, through `rusqlite` with SQLite
compiled into the binary (`bundled`). Schema changes are numbered SQL migrations tracked
with `PRAGMA user_version` ([data-model.md](../data-model.md)). WAL mode, foreign keys
and a busy timeout are on; the file is mode `0600`. Long-term memory (Phase 7) will use
the sqlite-vec extension in the same file.

## Consequences

- Nothing to install or run; backups are one file; works offline.
- Transactions make each turn and each change atomic (NFR-7, NFR-8).
- Fine for one user and moderate concurrency (the daemon plus an in-process CLI).
- Several machines (Phase 9) will need sync or a shared server; that's revisited then,
  possibly with PostgreSQL behind the same `Store` interface.
- Synchronous calls behind a mutex block a runtime thread briefly; fine at this scale.

## Alternatives considered

- **PostgreSQL (local or Supabase)**: a server to install and run, or data off the
  machine, for no benefit at one user's scale.
- **Plain files (JSON, Markdown)**: no transactions, queries or concurrency control.
- **An embedded key-value store (sled, redb)**: no SQL; listing, searching and joining
  would be hand-written.
