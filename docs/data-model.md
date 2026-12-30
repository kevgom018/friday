# Data model

Friday keeps its state in one SQLite database, `friday.db`, in the data folder
(`~/Library/Application Support/friday/` on macOS, `~/.local/share/friday/` on Linux,
or `$FRIDAY_DATA_DIR`). Code: `crates/friday-infrastructure/src/sqlite/`. Schema source
of truth: its `migrations/` folder. The rules about these records are in `friday-domain`.

Why SQLite: [ADR 0008](decisions/0008-sqlite-local-storage.md).

## Entities

```mermaid
erDiagram
    conversations ||--o{ messages : contains
    conversations |o--o{ audit_log : "tool calls in"
    goals |o--o{ tasks : "served by"
    conversations {
        text id PK
        text title
        int named
        text source
        int archived
        int context_start
    }
    messages {
        text conversation_id FK
        int seq
        text role
        text content "JSON blocks"
        text provider
    }
    goals {
        text id PK
        text title
        text status
        int priority
        text target_date
    }
    tasks {
        text id PK
        text title
        text status
        int priority
        text due
        int estimate_minutes
        text goal_id FK
        text source
        text external_id
    }
    events {
        text id PK
        text title
        text starts_at "UTC"
        text ends_at "UTC"
        int all_day
        text status
        text source
        text external_id
    }
    routines {
        text id PK
        text title
        text kind
        text days
        text start_time
        text end_time
        int active
    }
    audit_log {
        int id PK
        text conversation_id FK
        text tool
        text input "JSON"
        text outcome
        text detail
    }
```

Every table except `messages` and `audit_log` also has `created_at` and `updated_at`.

### conversations and messages

A conversation is one chat thread from any client. `source` records which client
started it (`cli`, `app`, `voice`); clients don't have to show it. `title` is the first user
message (60 characters at most) until `named` is 1, which means that the model or the user
chose the title. Only the user can change it then. `archived` hides it from default lists.
Deleting a conversation deletes its messages (`ON DELETE CASCADE`); its audit entries stay,
with an empty `conversation_id`.

Messages are numbered by `seq` from 0 within their conversation. `content` is the JSON
array of content blocks of `friday_domain::messages::Message`: text, tool calls, tool results,
and opaque provider blocks (thinking, thought signatures) kept verbatim. `provider`
records which provider wrote an assistant message. Messages are append-only.

`context_start` is the first `seq` still sent to the model. When a conversation grows
past `history_messages`, it moves to the end, so the model starts fresh while the
transcript keeps everything ([ADR 0007](decisions/0007-restart-context-instead-of-trimming.md)).

The **transcript** (`transcript` in `friday-core/src/convert.rs`) is what people see: user text, assistant text,
tool calls and results, with the runtime `<context>` block and opaque blocks left out.

### goals and tasks (the work board)

| Field | Goals | Tasks |
| --- | --- | --- |
| `status` | `active`, `paused`, `done`, `dropped` | `todo`, `in_progress`, `paused`, `done`, `dropped` |
| `priority` | 1 high, 2 normal (default), 3 low | same |
| date | `target_date`: local `YYYY-MM-DD` | `due`: local `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM` |
| other | `notes` | `notes`, `estimate_minutes`, `goal_id` |

"Open" means `active`/`paused` goals and `todo`/`in_progress`/`paused` tasks. Lists put
open items first, then by due or target date, then priority.

Tasks have `source` (`user` now; `moodle` and others in Phase 4) and `external_id`, the
item's id in its source system. `(source, external_id)` is unique, so an import can
update the same row each time.

### events and routines (the schedule)

Events are things at a fixed time. `starts_at` and `ends_at` are UTC instants
(`ends_at` after `starts_at`); all-day events start at local midnight. `status` is
`confirmed` or `cancelled`. Like tasks, events have `source` (`user`, later `google`,
`outlook`, `moodle`) and a unique `(source, external_id)`.

Routines are weekly commitments: `kind` (`sleep`, `class`, `work`, `exercise`, `meal`,
`study`, `other`), `days` (comma-separated `mon`…`sun`), and local `start_time` /
`end_time` as `HH:MM`. An end earlier than the start means it ends the next day (sleep
from 23:00 to 07:00). `active = 0` turns a routine off.

### audit_log

One row per tool call: when, in which conversation, which tool, its input (JSON),
`outcome` (`ok`, `error`, `declined`, `unknown_tool`) and `detail` (the error message,
or the first 500 characters of the output). Rows are never updated.

## Conventions

| Topic | Rule |
| --- | --- |
| **Ids** | Random UUID v4, stored as lowercase text. Random (not time-ordered) so short prefixes are unique; the CLI accepts any unique prefix. |
| **Timestamps** | `created_at`, `updated_at`, `at`: RFC 3339 UTC with seconds (`2026-12-28T04:25:45Z`). |
| **Instants vs. dates** | Events are instants (UTC). Due dates, target dates and routine times are calendar values in the user's local time zone, because "due Friday" means Friday wherever you are. |
| **What tools return** | Event times as local time with offset (`2027-01-15T09:00-04:00`), which the tools also accept back. |
| **Enums** | Stored as snake_case text, checked by `CHECK` constraints and mapped to the domain's enums. |
| **No deletes** | Goals and tasks are `dropped`, events `cancelled`, routines deactivated, conversations archived. Only an explicit future "delete" feature may remove rows ([ADR 0006](decisions/0006-confirm-external-side-effects.md)). |
| **Partial updates** | In `save_*`, a missing field is unchanged and an empty string clears an optional field. |

## Connection settings

`Database::open` sets `journal_mode = WAL` (readers don't block the writer, crash-safe),
`foreign_keys = ON`, a 5-second busy timeout, and file mode `0600`. The daemon and an
in-process CLI can use the database at the same time.

## Migrations

- Each schema change is a new file in `crates/friday-infrastructure/src/sqlite/migrations/`,
  named `NNNN_description.sql`, appended to `MIGRATIONS` in `sqlite/mod.rs`.
- SQLite's `PRAGMA user_version` stores how many migrations have run. On open, the
  missing ones run in order, each in its own transaction.
- **Never edit a migration that has shipped.** Fix forward with a new one.
- A database newer than the code (a higher `user_version`) is refused with an error
  rather than opened, so an older Friday can't damage it.
- Update this document in the same change.

| Version | File | Change |
| --- | --- | --- |
| 1 | `0001_initial.sql` | Conversations, messages, goals, tasks, events, routines, audit log. |
| 2 | `0002_conversation_names.sql` | `conversations.named`. Existing titles that aren't the first question count as the user's own. |

## Planned

- **Phase 3**: no schema change expected; the app reads through the daemon.
- **Phase 4**: integration sync state (per-source cursors, last sync time); imported
  tasks and events use `source` and `external_id`.
- **Phase 5**: planned study blocks (linking tasks to calendar events) and plan
  proposals awaiting approval.
- **Phase 7**: long-term memory (facts and embeddings with sqlite-vec); full-text search
  (FTS5) for conversations if `LIKE` search gets slow.
- **Phase 10**: a `devices` table for paired remote devices (name, token hash, created,
  last seen, revoked).
- **Phase 11**: a PostgreSQL migration set beside the SQLite one, with the same numbers
  and an equivalent schema ([ADR 0015](decisions/0015-supabase-postgres-storage.md)).
