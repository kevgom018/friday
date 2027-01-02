# Data model

Friday keeps its state in one SQLite database, `friday.db`, in the data folder
(`~/Library/Application Support/friday/` on macOS, `~/.local/share/friday/` on Linux,
or `$FRIDAY_DATA_DIR`). Code: `crates/friday-infrastructure/src/sqlite/`. Schema source
of truth: its `migrations/` folder. The rules about these records are in `friday-domain`.

Why SQLite: [ADR 0008](decisions/0008-sqlite-local-storage.md). It's the main copy; what the cloud copy has of it is in
[ADR 0047](decisions/0047-an-encrypted-copy-in-supabase.md).

## Entities

```mermaid
erDiagram
    conversations ||--o{ messages : contains
    conversations |o--o{ audit_log : "tool calls in"
    goals |o--o{ tasks : "served by"
    tasks ||--o{ blocks : "worked on in"
    blocks ||--o| block_copies : "copied as"
    conversations {
        text id PK
        text title
        int named
        text source
        int archived
        int context_start
        text private_sources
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
        text parent_id FK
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
        text description
        text link
        int submitted
        int gone
        text material "JSON"
        int place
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
        text description
        text link
        int gone
        text shown_as
        text availability
        text private_sources
        text calendar
    }
    integrations {
        text name PK
        int connected
        text last_refresh
        text problem
        int held_back
    }
    account_calendars {
        text integration PK, FK
        text id PK
        int place
        text name
        int chosen
        int busy_only
    }
    mail_account {
        text integration PK, FK
        text id
        text name
        int is_outlook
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
    blocks {
        text id PK
        text task_id FK
        text starts_at "UTC"
        text ends_at "UTC"
        text status
        int pinned
    }
    proposals {
        int number PK
        text id
        int revision
        text status
        int daily_minutes
        int buffer_hours
        text content "JSON"
        text suggestions "JSON"
        text needs "JSON"
        text decided_at
    }
    plan_calendar {
        text calendar_id "one row, while it's on"
        text problem
        text synced_at
    }
    plan_review {
        text night "one row"
        text reviewed_at
        int calls
        text problem
    }
    plan_known {
        text item PK
    }
    block_copies {
        text block_id PK, FK
        text entry_id
        text status
        text starts_at "UTC"
        text ends_at "UTC"
        text writing "JSON"
        text tried_at
        int ours "0 or 1"
        text removal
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

Every table except `messages`, `proposals` (only `created_at`), `plan_calendar`, `plan_review`, `plan_known`, `block_copies`, `mail_account`, `audit_log` and those of the cloud copy also has `created_at` and `updated_at`.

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

`private_sources` lists the services whose private content is or was in the conversation, such
as `gmail, moodle`. It only grows ([ADR 0023](decisions/0023-private-conversations.md)).

The **transcript** (`transcript` in `friday-core/src/convert.rs`) is what people see: user text, assistant text,
tool calls and results, with the runtime `<context>` block and opaque blocks left out.

### goals and tasks (the work board)

| Field | Goals | Tasks |
| --- | --- | --- |
| `status` | `active`, `paused`, `done`, `dropped` | `todo`, `in_progress`, `paused`, `done`, `dropped` |
| `priority` | 1 high, 2 normal (default), 3 low | same |
| date | `target_date`: local `YYYY-MM-DD` | `due`: local `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM` |
| other | `notes`, `parent_id` | `notes`, `estimate_minutes`, `goal_id`, `material` |

"Open" means `active`/`paused` goals and `todo`/`in_progress`/`paused` tasks. Lists put
open items first, then by due or target date, then priority. `place` is where the user put a task among those with
its status; it's empty while the task is where its date and priority put it, and after its status changes
([ADR 0037](decisions/0037-dragging-and-an-order-of-ones-own.md)).

A goal with a `parent_id` is a milestone of that goal, one level deep. `material` is a list of pages to consult
(`kind`, which is `theory` or `practice`, `title`, `link` and `why`), all found by a search
([ADR 0035](decisions/0035-milestones-and-material.md)).

Tasks have `source` (`user` or `moodle`) and `external_id`, the item's id in its source system,
such as `assign:7`. `(source, external_id)` is unique, so an import updates the same row each
time. Imported tasks also have `description`, `link`, `submitted` (the source says it's handed
in) and `gone` (the source no longer has it). Those, `title` and `due` belong to the source; the
rest is the user's ([ADR 0024](decisions/0024-who-owns-imported-items.md)).

`event_id` is the event that a task prepares for, such as an exam. The task is due when that begins,
also after it moved, and isn't planned once it's cancelled. A due date that the user sets clears it.

`private_sources`, also in events and routines, lists whose private content a record may hold besides
its own source's: what the conversation had read that saved it, or what it was suggested for
([ADR 0032](decisions/0032-records-stay-private.md)). It only grows.

### events and routines (the schedule)

Events are things at a fixed time. `starts_at` and `ends_at` are UTC instants
(`ends_at` after `starts_at`); all-day events start at local midnight. `status` is
`confirmed` or `cancelled`. Like tasks, events have `source` (`user`, `google` or `outlook`) and a unique
`(source, external_id)`.

Imported events also have `description`, `link` and `gone` (cancelled or removed in their
calendar). Those, the title, times and `location` belong to the calendar; `notes` and `status` are
the user's ([ADR 0024](decisions/0024-who-owns-imported-items.md)). Each occurrence of a repeating
event is a row of its own. All-day events are read as dates at every import, so they keep their day
when the computer's time zone changes. `calendar` is the id of the one of Google's calendars that the event is in, so
that switching that one off takes its events along. It's empty for other accounts, and until the first import after
version 15. Disconnecting Google deletes its events
([ADR 0039](decisions/0039-reading-google-calendar-over-mcp.md)); a task that was suggested for one stays, without
its `event_id`.

`shown_as` (`busy` or `free`) is how the event's calendar marks it, and `availability` the user's
own answer, if they gave one. Whether an event takes up the user's time follows from both: the
user's answer first; then a timed event does unless it's shown as free, and an all-day one
doesn't. Cancelled events never do (`CalendarEvent::availability` in `friday-domain`).

Routines are weekly commitments: `kind` (`sleep`, `class`, `work`, `exercise`, `meal`,
`study`, `other`), `days` (comma-separated `mon`…`sun`), and local `start_time` /
`end_time` as `HH:MM`. An end earlier than the start means it ends the next day (sleep
from 23:00 to 07:00). `active = 0` turns a routine off.

### blocks and proposals (the plan)

A block is time set aside for a task. `status`:

| Status | Meaning | Its time |
| --- | --- | --- |
| `planned` | To come, going on, or over and not answered yet | taken until it's over |
| `done` | The user did it | counts as work done |
| `missed` | Over, and nobody said it was done | planned again |
| `skipped` | Not then | planned again, but not at that time |
| `dropped` | Not needed after all | counts as work done |
| `removed` | Taken out by a plan the user approved, or undone | free |

`pinned` means that the user chose the time, so planning leaves it there. Minutes left to plan are
the task's estimate, minus blocks that are done or dropped, minus those still to come.

A proposal is what Friday suggested to change and what the user said: `open`, `approved`,
`declined`, `replaced` (a newer one came) or `undone`. At most one is open (a unique index says so).
`revision` goes up with every edit. `content` holds the changes (`block`, `task`, and `from` and `to`
as pairs of instants), what doesn't fit, ways out, and what's planned later. `suggestions` holds
the tasks that Friday suggests (`kind` and `target` say for which goal, event or task). They become rows
in `tasks`, with the same ids, in the transaction that approves the plan. `daily_minutes` and
`buffer_hours` were allowed for that plan only. `needs` lists what it answers, or once it's decided,
what it left open; Friday doesn't propose the same by herself again
([ADR 0031](decisions/0031-plans-are-proposals.md)).

### plan_calendar and block_copies

The plan's copy in Google Calendar ([ADR 0033](decisions/0033-the-plan-in-google-calendar.md)). `plan_calendar`
has a row only while that's on. In `block_copies`, `entry_id` is the event's id; it's empty from the moment
Friday begins to create the event until Google confirms it. `starts_at` and `ends_at` say when the event is,
as far as Friday knows: another time there means that the user moved it. `status` is `planned`, `retired` (the
event says that it isn't planned any more) or `deleted` (by the user, or by Friday once it was retired).

`ours` is 1 if Friday made the event, and not only found it: she never deletes others. `removal` says why a retired one
is still there: `asks` (Google has a question for the user), `kept` (they said no, or changed the event) or `refused`
(by Google). It's empty until Friday has tried ([ADR 0038](decisions/0038-friday-deletes-her-own-events.md)). Google's
questions are never saved.

### plan_review and plan_known

What Friday remembers from looking at the plan by herself ([ADR 0034](decisions/0034-planning-again.md)).
`plan_review` has one row: the last `night` (a local date), when that was, how often the model was asked since
(`calls`), and why the last try didn't work out. `plan_known` lists the exams and assignments she has looked at
(`event <id>`, `task <id>`), so she suggests something for each only once.

### audit_log

One row per tool call, per plan that's proposed, approved, declined or undone, and per change that Friday makes in
Google Calendar: when, in which conversation, which tool, its input (JSON),
`outcome` (`ok`, `error`, `declined`, `unknown_tool`) and `detail` (the error message,
or the first 500 characters of the output). For an integration's tool, `detail` only says how
long the output was, because it may be personal. `source` is the client or device that asked, and `answered_by` the one
where the user said yes or no; both are missing for what's from before migration 17, and when there's none. Rows are
never updated.

### integrations

One row per integration the user has ever connected. `connected` stays 1 while it's failing:
`problem` then says what's wrong, and `last_refresh` when it last answered. How to start one is
in `friday.toml`, and any key it needs is in the keychain, never here. `held_back` counts the events that Google has
and doesn't let Friday read any more.

`account_calendars` has Google's calendars, in the order it lists them, and which ones the user `chose`. One that's
`busy_only` doesn't say what its events are, so it can't be chosen. Disconnecting empties it.

`mail_account` has at most one row: the account in the Mac's Mail app that the user chose, by Mail's own `id`, and whether
it's what they call their Outlook mail. No email is stored. Disconnecting deletes it.

### backup_state

One row: the last night with a backup, when it was made, and why the last try didn't work. The backups themselves are
files in a folder that the user chooses ([ADR 0041](decisions/0041-encrypted-backups.md)), and `friday.toml` says which.

A backup has the whole database except how the plan is copied to Google Calendar, the paired devices and their notifications.

### devices

The devices that the user has paired ([ADR 0042](decisions/0042-paired-devices.md)): the name they gave it, which is unique
and signs what it does, when it was paired and when it was last here. `token_hash` is the SHA-256 of a random token that only the
device has. Taking away its access deletes the row, and so does not using it for 90 days.

### push_subscriptions

Where the notifications of a device go ([ADR 0044](decisions/0044-notifications.md)), one row for each that wants them. `address` is at
Apple's push service. `key` and `secret` are for encrypting, so that only the phone can read what's sent; they
can't open anything that Friday has. The row goes with its device, and when the push service says that the phone is gone.

### cloud_copy, cloud_outbox, cloud_batch and cloud_sent

The encrypted copy in the cloud ([ADR 0047](decisions/0047-an-encrypted-copy-in-supabase.md)). Off until the user turns it on.

- `cloud_copy` has one row: whether the copy is `off`, `on`, `asks` (waits for the user to decide) or `taken` (another computer has taken over), and how far it
  got.
- `cloud_outbox` lists the records that have to be sent, by table (`kind`) and primary key (`key`, a JSON array). Triggers fill it. A record that changes again
  gets a new `change` number, so nothing that happens during a send is forgotten.
- `cloud_batch` is the batch on its way, already encrypted.
- `cloud_sent` is what the copy has: each record's name there, and hashes of its contents and of its encrypted form.

Which tables are copied is in `COPIED` and `KEPT` in `sqlite/cloud.rs`. While the state is `taken`, the trigger `cloud_read_only` refuses every change to a copied table
([ADR 0048](decisions/0048-taking-over-on-another-computer.md)). `set_aside` is the file with what was never sent from here, after this computer took over again.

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
- On a computer that another one has taken over from, the state is `off` while a migration runs, in the same transaction. Otherwise the trigger would refuse it.
- Before the missing ones run, the database is copied to `friday.db.before-N`, `N` being the first version that it lacks. The last two
  copies are kept. To go back: stop the daemon, install the older Friday, and put the copy in the place of `friday.db`
  (without `friday.db-wal` and `friday.db-shm`). It has the devices of that day: revoke any that you had revoked since.
- A database newer than the code (a higher `user_version`) is refused with an error
  rather than opened, so an older Friday can't damage it.
- **A new table** has to be in `COPIED` or `KEPT` (`sqlite/cloud.rs`). A copied one needs its three triggers, in the same migration.
- **Making a table again** (a new one, `INSERT … SELECT`, `DROP`, `RENAME`) drops its triggers: create them again. The tests check both.
- Update this document in the same change.

| Version | File | Change |
| --- | --- | --- |
| 1 | `0001_initial.sql` | Conversations, messages, goals, tasks, events, routines, audit log. |
| 2 | `0002_conversation_names.sql` | `conversations.named`. Existing titles that aren't the first question count as the user's own. |
| 3 | `0003_integrations.sql` | `integrations`: which ones the user connected, when each last answered, and what's wrong. |
| 4 | `0004_private_conversations.sql` | `conversations.private_sources`. |
| 5 | `0005_imported_tasks.sql` | `tasks.description`, `link`, `submitted` and `gone`. |
| 6 | `0006_imported_events.sql` | `events.description`, `link` and `gone`. |
| 7 | `0007_event_availability.sql` | `events.shown_as` and `availability`. Events already here count as busy until the next import. |
| 8 | `0008_plan.sql` | `blocks` and `proposals`. |
| 9 | `0009_suggested_tasks.sql` | `tasks.event_id`, `proposals.suggestions`, and `private_sources` for goals, tasks, events and routines. |
| 10 | `0010_plan_calendar.sql` | `plan_calendar` and `block_copies`. |
| 11 | `0011_plan_review.sql` | `plan_review` and `plan_known`. |
| 12 | `0012_milestones_and_material.sql` | `goals.parent_id` and `tasks.material`. |
| 13 | `0013_task_places.sql` | `tasks.place`. |
| 14 | `0014_leftovers.sql` | `block_copies.ours` and `block_copies.removal`. |
| 15 | `0015_account_calendars.sql` | `account_calendars`, `integrations.held_back` and `events.calendar`. |
| 16 | `0016_backups.sql` | `backup_state`. |
| 17 | `0017_devices.sql` | `devices`, and `audit_log.source` and `answered_by`. |
| 18 | `0018_push_subscriptions.sql` | `push_subscriptions`. |
| 19 | `0019_mail_account.sql` | `mail_account`. |
| 20 | `0020_cloud_copy.sql` | `cloud_copy`, `cloud_outbox`, `cloud_batch`, `cloud_sent`, and the triggers on every copied table. |

## Planned

- **Phase 7**: long-term memory (facts and embeddings with sqlite-vec); full-text search
  (FTS5) for conversations if `LIKE` search gets slow.
